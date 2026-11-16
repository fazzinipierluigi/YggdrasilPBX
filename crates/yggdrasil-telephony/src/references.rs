//! Grafo dei riferimenti fra gli elementi del tenant: chi usa un elemento
//! (blocca la cancellazione con `InUse`), i giri chiusi fra le destinazioni
//! (rifiutati in scrittura con `Cycle`) e lo spazio dei numeri interni
//! condiviso da interni, code, IVR e ring group.
//!
//! I nodi del percorso di una chiamata sono, per ora, IVR e ring group: un
//! interno, una coda, un audio, `hangup` ed `external` chiudono il percorso.
//! Code e follow-me entrano nel grafo con il Task 4.

use crate::error::TelephonyError;
use crate::ivr::{IVRS_COLLECTION, Ivr, list_ivrs};
use crate::ring_group::{RING_GROUPS_COLLECTION, RingGroup, list_ring_groups};
use crate::route::{
    Destination, InboundRoute, OutboundRoute, list_inbound_routes, list_outbound_routes,
};
use mongodb::Database;
use mongodb::bson::doc;
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Elemento del tenant che può citare o essere citato. Il testo
/// ([`fmt::Display`]) è `"{tipo} {nome}"` con il tipo in snake_case
/// (`"ivr menu"`, `"ring_group vendite"`): è quello di `InUse` e `Cycle`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ref {
    Sound(String),
    Ivr(String),
    RingGroup(String),
    Queue(String),
    Extension(String),
    Class(String),
    Schedule(String),
    InboundRoute(String),
    OutboundRoute(String),
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, name) = match self {
            Ref::Sound(name) => ("sound", name),
            Ref::Ivr(name) => ("ivr", name),
            Ref::RingGroup(name) => ("ring_group", name),
            Ref::Queue(name) => ("queue", name),
            Ref::Extension(name) => ("extension", name),
            Ref::Class(name) => ("class", name),
            Ref::Schedule(name) => ("schedule", name),
            Ref::InboundRoute(name) => ("inbound_route", name),
            Ref::OutboundRoute(name) => ("outbound_route", name),
        };
        write!(f, "{kind} {name}")
    }
}

impl Ref {
    /// Nodo del percorso di una chiamata (può portare altrove).
    fn is_call_step(&self) -> bool {
        matches!(self, Ref::Ivr(_) | Ref::RingGroup(_))
    }
}

fn inbound_references(route: &InboundRoute) -> Vec<Ref> {
    route
        .destinations()
        .filter_map(Destination::target)
        .chain(
            route
                .rules
                .iter()
                .map(|rule| Ref::Schedule(rule.schedule.clone())),
        )
        .chain(route.external_class.iter().cloned().map(Ref::Class))
        .collect()
}

fn outbound_references(route: &OutboundRoute) -> Vec<Ref> {
    route
        .rules
        .iter()
        .filter_map(|rule| rule.conditions.schedule.clone().map(Ref::Schedule))
        .collect()
}

/// Chi cita `target`, in ordine alfabetico del testo e senza ripetizioni
/// (`target` escluso).
/// Le classi delle condizioni delle rotte in uscita non contano: una classe
/// cancellata lì è saltata dalla generazione.
pub async fn uses(db: &Database, target: &Ref) -> Result<Vec<Ref>, TelephonyError> {
    let mut holders: Vec<(Ref, Vec<Ref>)> = Vec::new();
    match target {
        Ref::InboundRoute(_) | Ref::OutboundRoute(_) => return Ok(Vec::new()),
        Ref::Schedule(_) => {
            for schedule in crate::schedule::list_schedules(db).await? {
                let references = schedule
                    .rules
                    .iter()
                    .filter_map(|rule| rule.schedule_ref.clone().map(Ref::Schedule))
                    .collect();
                holders.push((Ref::Schedule(schedule.name), references));
            }
            for route in list_outbound_routes(db).await? {
                holders.push((
                    Ref::OutboundRoute(route.name.clone()),
                    outbound_references(&route),
                ));
            }
        }
        Ref::Class(_) => {
            for extension in crate::extension::list_extensions(db).await? {
                let references = extension.class_of_service.map(Ref::Class);
                holders.push((
                    Ref::Extension(extension.number),
                    references.into_iter().collect(),
                ));
            }
        }
        _ => {}
    }
    if !matches!(target, Ref::Schedule(_)) {
        for ivr in list_ivrs(db).await? {
            holders.push((Ref::Ivr(ivr.name.clone()), ivr.references()));
        }
        for group in list_ring_groups(db).await? {
            holders.push((Ref::RingGroup(group.name.clone()), group.references()));
        }
    }
    for route in list_inbound_routes(db).await? {
        holders.push((
            Ref::InboundRoute(route.name.clone()),
            inbound_references(&route),
        ));
    }
    let mut users: Vec<Ref> = holders
        .into_iter()
        .filter(|(holder, references)| holder != target && references.contains(target))
        .map(|(holder, _)| holder)
        .collect();
    users.sort_by_key(ToString::to_string);
    users.dedup();
    Ok(users)
}

/// Passi successivi di ogni nodo del percorso salvato.
async fn call_steps(db: &Database) -> Result<HashMap<Ref, Vec<Ref>>, TelephonyError> {
    fn steps<'a>(destinations: impl Iterator<Item = &'a Destination>) -> Vec<Ref> {
        destinations
            .filter_map(Destination::target)
            .filter(Ref::is_call_step)
            .collect()
    }
    let mut graph = HashMap::new();
    for ivr in list_ivrs(db).await? {
        let next = steps(ivr.destinations());
        graph.insert(Ref::Ivr(ivr.name), next);
    }
    for group in list_ring_groups(db).await? {
        let next = steps(std::iter::once(&group.no_answer));
        graph.insert(Ref::RingGroup(group.name), next);
    }
    Ok(graph)
}

/// Percorso da `from` di nuovo a `from` se le sue destinazioni diventano
/// `to` (le altre restano quelle salvate): `[from, …, from]`, il primo
/// trovato seguendo le destinazioni nell'ordine. `None` senza giro.
pub async fn would_cycle(
    db: &Database,
    from: Ref,
    to: &[Destination],
) -> Result<Option<Vec<Ref>>, TelephonyError> {
    fn walk(
        current: &Ref,
        start: &Ref,
        graph: &HashMap<Ref, Vec<Ref>>,
        path: &mut Vec<Ref>,
        visited: &mut HashSet<Ref>,
    ) -> bool {
        let Some(next) = graph.get(current) else {
            return false;
        };
        for step in next {
            if step == start {
                path.push(step.clone());
                return true;
            }
            if visited.insert(step.clone()) {
                path.push(step.clone());
                if walk(step, start, graph, path, visited) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let mut graph = call_steps(db).await?;
    let next = to
        .iter()
        .filter_map(Destination::target)
        .filter(Ref::is_call_step)
        .collect();
    graph.insert(from.clone(), next);
    let mut path = vec![from.clone()];
    let found = walk(&from, &from, &graph, &mut path, &mut HashSet::new());
    Ok(found.then_some(path))
}

/// `Cycle` con il percorso se [`would_cycle`] ne trova uno.
pub(crate) async fn reject_cycle(
    db: &Database,
    from: Ref,
    to: &[Destination],
) -> Result<(), TelephonyError> {
    match would_cycle(db, from, to).await? {
        Some(path) => Err(TelephonyError::Cycle(
            path.iter().map(ToString::to_string).collect(),
        )),
        None => Ok(()),
    }
}

/// Chi ha il numero interno `number`: un interno, una coda, un IVR o un
/// ring group (tutti nello stesso context del dialplan).
pub async fn number_taken(db: &Database, number: &str) -> Result<Option<Ref>, TelephonyError> {
    if crate::extension::find_extension(db, number)
        .await?
        .is_some()
    {
        return Ok(Some(Ref::Extension(number.to_string())));
    }
    if crate::queue::find_queue(db, number).await?.is_some() {
        return Ok(Some(Ref::Queue(number.to_string())));
    }
    if let Some(ivr) = db
        .collection::<Ivr>(IVRS_COLLECTION)
        .find_one(doc! { "number": number })
        .await?
    {
        return Ok(Some(Ref::Ivr(ivr.name)));
    }
    if let Some(group) = db
        .collection::<RingGroup>(RING_GROUPS_COLLECTION)
        .find_one(doc! { "number": number })
        .await?
    {
        return Ok(Some(Ref::RingGroup(group.name)));
    }
    Ok(None)
}

/// `AlreadyExists` se il numero è di un elemento diverso da `owner`.
pub(crate) async fn ensure_number_free(
    db: &Database,
    number: &str,
    owner: &Ref,
) -> Result<(), TelephonyError> {
    match number_taken(db, number).await? {
        Some(holder) if &holder != owner => Err(TelephonyError::AlreadyExists),
        _ => Ok(()),
    }
}
