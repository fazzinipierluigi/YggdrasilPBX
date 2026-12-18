//! Grafo dei riferimenti fra gli elementi del tenant: chi usa un elemento
//! (blocca la cancellazione con `InUse`), i giri chiusi fra le destinazioni
//! (rifiutati in scrittura con `Cycle`), le catene di instradamenti dinamici
//! (oltre [`MAX_DYNAMIC_CHAIN`], `ChainTooLong`) e lo spazio dei numeri interni
//! condiviso da interni, code, IVR, ring group, gruppi di paging e lotti di
//! parcheggio (con i loro slot) e sale di conferenza.
//!
//! I nodi del percorso di una chiamata sono IVR, ring group, code (le loro
//! uscite) e interni con un follow-me (i suoi passi finali, vedi
//! [`crate::follow_me`]); un audio, `hangup` ed `external` chiudono il
//! percorso, come un interno senza follow-me. Per i giri contano solo i
//! passi automatici ([`StepKind`]): quelli scelti da chi chiama con i tasti
//! si fermano quando smette di premere.
//!
//! I membri di un ring group e gli operatori di una coda (fissi o
//! autorizzati) non sono riferimenti che bloccano: un interno si cancella e
//! la generazione lo salta.

use crate::error::TelephonyError;
use crate::ivr::{IVRS_COLLECTION, Ivr, list_ivrs};
use crate::ring_group::{RING_GROUPS_COLLECTION, RingGroup, list_ring_groups};
use crate::route::{
    Destination, DestinationKind, InboundRoute, OutboundRoute, list_inbound_routes,
    list_outbound_routes,
};
use mongodb::Database;
use mongodb::bson::doc;
use mongodb::bson::oid::ObjectId;
use std::collections::{HashMap, HashSet};
use std::fmt;
use yggdrasil_heimdall::limits::MAX_DYNAMIC_CHAIN;

/// Elemento del tenant che può citare o essere citato. Il testo
/// ([`fmt::Display`]) è `"{tipo} {nome}"` con il tipo in snake_case
/// (`"ivr menu"`, `"ring_group vendite"`): è quello di `InUse` e `Cycle`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ref {
    Sound(String),
    Ivr(String),
    RingGroup(String),
    ParkingLot(String),
    PageGroup(String),
    SecretaryFilter(String),
    Queue(String),
    Extension(String),
    /// Casella vocale dell'interno (destinazione `voicemail`).
    Voicemail(String),
    /// Attuatore, per numero.
    Actuator(String),
    /// Instradamento dinamico, per nome.
    DynamicRoute(String),
    /// Sala di conferenza, per numero.
    Conference(String),
    Class(String),
    Schedule(String),
    InboundRoute(String),
    OutboundRoute(String),
    /// Telefono dell'inventario, per MAC come si mostra (`80:5e:c0:aa:16:01`):
    /// blocca la cancellazione del suo interno.
    Phone(String),
    /// Script del tenant (collezione `scripts` di heimdall), per `_id`:
    /// citato dai passi `script` di attuatori e instradamenti dinamici, ne
    /// blocca la cancellazione ([`script_users`]). Il testo porta l'id
    /// esadecimale (`script 6761a1b2…`): il nome lo aggiunge chi lo mostra.
    Script(ObjectId),
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, name) = match self {
            Ref::Script(id) => return write!(f, "script {id}"),
            Ref::Sound(name) => ("sound", name),
            Ref::Ivr(name) => ("ivr", name),
            Ref::RingGroup(name) => ("ring_group", name),
            Ref::ParkingLot(name) => ("parking_lot", name),
            Ref::PageGroup(name) => ("page_group", name),
            Ref::SecretaryFilter(name) => ("secretary_filter", name),
            Ref::Queue(name) => ("queue", name),
            Ref::Extension(name) => ("extension", name),
            Ref::Voicemail(name) => ("voicemail", name),
            Ref::Conference(name) => ("conference", name),
            Ref::Actuator(number) => ("actuator", number),
            Ref::DynamicRoute(name) => ("dynamic_route", name),
            Ref::Class(name) => ("class", name),
            Ref::Schedule(name) => ("schedule", name),
            Ref::InboundRoute(name) => ("inbound_route", name),
            Ref::OutboundRoute(name) => ("outbound_route", name),
            Ref::Phone(mac) => ("phone", mac),
        };
        write!(f, "{kind} {name}")
    }
}

impl Ref {
    /// Nodo del percorso di una chiamata (può portare altrove).
    fn is_call_step(&self) -> bool {
        matches!(
            self,
            Ref::Ivr(_)
                | Ref::RingGroup(_)
                | Ref::Queue(_)
                | Ref::Extension(_)
                | Ref::Actuator(_)
                | Ref::DynamicRoute(_)
        )
    }
}

/// L'elemento a cui porta una destinazione, se è un elemento del tenant (non
/// per `hangup`, `external` e `voicemail_main`).
pub fn target_of(destination: &Destination) -> Option<Ref> {
    let name = destination.number.clone();
    match destination.kind {
        DestinationKind::Extension => Some(Ref::Extension(name)),
        DestinationKind::Queue => Some(Ref::Queue(name)),
        DestinationKind::Ivr => Some(Ref::Ivr(name)),
        DestinationKind::RingGroup => Some(Ref::RingGroup(name)),
        DestinationKind::Sound => Some(Ref::Sound(name)),
        DestinationKind::Voicemail => Some(Ref::Voicemail(name)),
        DestinationKind::Conference => Some(Ref::Conference(name)),
        DestinationKind::Actuator => Some(Ref::Actuator(name)),
        DestinationKind::DynamicRoute => Some(Ref::DynamicRoute(name)),
        DestinationKind::Hangup | DestinationKind::External | DestinationKind::VoicemailMain => {
            None
        }
    }
}

fn inbound_references(route: &InboundRoute) -> Vec<Ref> {
    route
        .destinations()
        .filter_map(target_of)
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
    collect_uses(db, target, false).await
}

/// Come [`uses`]; con `skip_inbound` le rotte in entrata non si leggono
/// nemmeno (chi le elenca già per nome, come i blocchi delle destinazioni,
/// le scarta). Le collezioni si leggono insieme.
async fn collect_uses(
    db: &Database,
    target: &Ref,
    skip_inbound: bool,
) -> Result<Vec<Ref>, TelephonyError> {
    if matches!(target, Ref::InboundRoute(_) | Ref::OutboundRoute(_)) {
        return Ok(Vec::new());
    }
    let inbound = async {
        if skip_inbound {
            Ok(Vec::new())
        } else {
            list_inbound_routes(db).await
        }
    };
    let mut holders: Vec<(Ref, Vec<Ref>)> = Vec::new();
    let inbound = if matches!(target, Ref::Schedule(_)) {
        let (schedules, outbound, inbound) = futures::try_join!(
            crate::schedule::list_schedules(db),
            list_outbound_routes(db),
            inbound
        )?;
        for schedule in schedules {
            let references = schedule
                .rules
                .iter()
                .filter_map(|rule| rule.schedule_ref.clone().map(Ref::Schedule))
                .collect();
            holders.push((Ref::Schedule(schedule.name), references));
        }
        for route in outbound {
            let references = outbound_references(&route);
            holders.push((Ref::OutboundRoute(route.name), references));
        }
        inbound
    } else {
        let (
            extensions,
            queues,
            ivrs,
            ring_groups,
            lots,
            page_groups,
            filters,
            actuators,
            dynamic_routes,
            inbound,
        ) = futures::try_join!(
            crate::extension::list_extensions(db),
            crate::queue::list_queues(db),
            list_ivrs(db),
            list_ring_groups(db),
            crate::parking::list_lots(db),
            crate::page_group::list_page_groups(db),
            crate::secretary_filter::list_filters(db),
            crate::actuator::list_actuators(db),
            crate::dynamic_route::list_dynamic_routes(db),
            inbound
        )?;
        for extension in extensions {
            let references = extension.references();
            holders.push((Ref::Extension(extension.number), references));
        }
        for queue in queues {
            let references = queue.references();
            holders.push((Ref::Queue(queue.number), references));
        }
        for ivr in ivrs {
            let references = ivr.references();
            holders.push((Ref::Ivr(ivr.name), references));
        }
        for group in ring_groups {
            let references = group.references();
            holders.push((Ref::RingGroup(group.name), references));
        }
        for lot in lots {
            let references = lot.references();
            holders.push((Ref::ParkingLot(lot.name), references));
        }
        for group in page_groups {
            let references = group.references();
            holders.push((Ref::PageGroup(group.name), references));
        }
        for filter in filters {
            let references = filter.references();
            holders.push((Ref::SecretaryFilter(filter.extension), references));
        }
        for actuator in actuators {
            let references = actuator.references();
            holders.push((Ref::Actuator(actuator.number), references));
        }
        for route in dynamic_routes {
            let references = route.references();
            holders.push((Ref::DynamicRoute(route.name), references));
        }
        inbound
    };
    for route in inbound {
        let references = inbound_references(&route);
        holders.push((Ref::InboundRoute(route.name), references));
    }
    let mut users: Vec<Ref> = holders
        .into_iter()
        .filter(|(holder, references)| holder != target && references.contains(target))
        .map(|(holder, _)| holder)
        .collect();
    users.sort_by_cached_key(ToString::to_string);
    users.dedup();
    Ok(users)
}

/// Testo (`"ivr menu"`) di chi usa `target` (IVR, ring group, code con le
/// loro uscite, interni con i passi del follow-me), in ordine: le rotte in
/// entrata sono escluse perché i chiamanti le elencano già per nome.
pub async fn destination_users(db: &Database, target: &Ref) -> Result<Vec<String>, TelephonyError> {
    Ok(collect_uses(db, target, true)
        .await?
        .iter()
        .map(ToString::to_string)
        .collect())
}

/// Chi usa lo script `id` con un passo `script` (anche dentro `if` e
/// `on_error`): `actuator <numero> <nome>` e `dynamic_route <nome>`, in
/// ordine e senza ripetizioni. Vuoto se nessuno lo cita: allora lo script si
/// può cancellare (altrimenti 409 `in_use` con questi `users`).
pub async fn script_users(db: &Database, id: &ObjectId) -> Result<Vec<String>, TelephonyError> {
    let target = Ref::Script(*id);
    let (actuators, routes) = futures::try_join!(
        crate::actuator::list_actuators(db),
        crate::dynamic_route::list_dynamic_routes(db)
    )?;
    let mut users: Vec<String> = actuators
        .into_iter()
        .filter(|actuator| actuator.references().contains(&target))
        .map(|actuator| format!("{} {}", Ref::Actuator(actuator.number), actuator.name))
        .chain(
            routes
                .into_iter()
                .filter(|route| route.references().contains(&target))
                .map(|route| Ref::DynamicRoute(route.name).to_string()),
        )
        .collect();
    users.sort();
    users.dedup();
    Ok(users)
}

/// Come nasce un passo del percorso di una chiamata da un nodo a una
/// destinazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// Senza che chi chiama faccia nulla: «nessuna scelta» dell'IVR,
    /// «nessuno risponde» del ring group, le uscite delle code, i passi
    /// finali del follow-me. Un giro fatto solo di questi passi gira
    /// per sempre: è rifiutato.
    Automatic,
    /// Scelto da chi chiama con i tasti: le opzioni dell'IVR e «non valida»
    /// (che nasce da tasti premuti). Un giro che li attraversa si ferma
    /// quando chi chiama smette di premere («torna al menu principale»): è
    /// ammesso.
    CallerChoice,
}

impl StepKind {
    /// Il passo conta per i giri chiusi.
    pub fn closes_loops(self) -> bool {
        self == StepKind::Automatic
    }
}

/// Passo del percorso di una chiamata: da un nodo a una destinazione.
pub type CallStep<'a> = (StepKind, &'a Destination);

/// Nodi raggiunti dai passi che contano per i giri.
fn loop_steps<'a>(steps: impl IntoIterator<Item = CallStep<'a>>) -> Vec<Ref> {
    steps
        .into_iter()
        .filter(|(kind, _)| kind.closes_loops())
        .filter_map(|(_, destination)| target_of(destination))
        .filter(Ref::is_call_step)
        .collect()
}

/// Passi automatici di ogni nodo del percorso salvato.
async fn call_steps(db: &Database) -> Result<HashMap<Ref, Vec<Ref>>, TelephonyError> {
    let mut graph = HashMap::new();
    for ivr in list_ivrs(db).await? {
        let next = loop_steps(ivr.steps());
        graph.insert(Ref::Ivr(ivr.name), next);
    }
    for group in list_ring_groups(db).await? {
        let next = loop_steps(group.steps());
        graph.insert(Ref::RingGroup(group.name), next);
    }
    for queue in crate::queue::list_queues(db).await? {
        let next = loop_steps(queue.steps());
        graph.insert(Ref::Queue(queue.number), next);
    }
    for actuator in crate::actuator::list_actuators(db).await? {
        let next = loop_steps(actuator.steps());
        graph.insert(Ref::Actuator(actuator.number), next);
    }
    for route in crate::dynamic_route::list_dynamic_routes(db).await? {
        let next = loop_steps(route.steps());
        graph.insert(Ref::DynamicRoute(route.name), next);
    }
    for extension in crate::extension::list_extensions(db).await? {
        if let Some(follow_me) = &extension.follow_me {
            let next = loop_steps(follow_me.steps());
            graph.insert(Ref::Extension(extension.number), next);
        }
    }
    Ok(graph)
}

/// Il grafo dei passi automatici salvato, con i passi di `from` sostituiti
/// da `steps`.
async fn graph_with(
    db: &Database,
    from: &Ref,
    steps: &[CallStep<'_>],
) -> Result<HashMap<Ref, Vec<Ref>>, TelephonyError> {
    let mut graph = call_steps(db).await?;
    graph.insert(from.clone(), loop_steps(steps.iter().copied()));
    Ok(graph)
}

/// Percorso da `from` di nuovo a `from` nel grafo, seguendo i passi in
/// ordine: `[from, …, from]`, il primo trovato. `None` senza giro.
fn find_cycle(graph: &HashMap<Ref, Vec<Ref>>, from: &Ref) -> Option<Vec<Ref>> {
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
    let mut path = vec![from.clone()];
    walk(from, from, graph, &mut path, &mut HashSet::new()).then_some(path)
}

/// Percorso da `from` di nuovo a `from` se i suoi passi diventano `steps`
/// (gli altri nodi restano quelli salvati), seguendo solo i passi
/// [`StepKind::Automatic`]: `[from, …, from]`, il primo trovato nell'ordine
/// dei passi. `None` senza giro.
pub async fn would_cycle(
    db: &Database,
    from: Ref,
    steps: &[CallStep<'_>],
) -> Result<Option<Vec<Ref>>, TelephonyError> {
    let graph = graph_with(db, &from, steps).await?;
    Ok(find_cycle(&graph, &from))
}

/// Peso di un nodo nella catena: 1 per un instradamento dinamico.
fn chain_weight(node: &Ref) -> usize {
    usize::from(matches!(node, Ref::DynamicRoute(_)))
}

/// Il cammino che, partendo da `node` lungo `edges`, attraversa più
/// instradamenti dinamici: `(conteggio, cammino da node in poi)`. `memo`
/// tiene i risultati già calcolati; `stack` i nodi in visita, così un giro
/// rimasto nei dati (documenti modificati a mano) non fa ricorsione
/// infinita: l'arco che chiude il giro non si segue.
fn longest_chain(
    node: &Ref,
    edges: &HashMap<Ref, Vec<Ref>>,
    memo: &mut HashMap<Ref, (usize, Vec<Ref>)>,
    stack: &mut HashSet<Ref>,
) -> (usize, Vec<Ref>) {
    if let Some(found) = memo.get(node) {
        return found.clone();
    }
    stack.insert(node.clone());
    let mut best: (usize, Vec<Ref>) = (0, Vec::new());
    for next in edges.get(node).into_iter().flatten() {
        if stack.contains(next) {
            continue;
        }
        let candidate = longest_chain(next, edges, memo, stack);
        if candidate.0 > best.0 {
            best = candidate;
        }
    }
    stack.remove(node);
    let mut path = vec![node.clone()];
    path.extend(best.1);
    let result = (best.0 + chain_weight(node), path);
    memo.insert(node.clone(), result.clone());
    result
}

/// Il cammino di passi automatici attraverso `from` con più instradamenti
/// dinamici, dal primo nodo all'ultimo, con il loro numero. Visita in
/// profondità con memo dei massimi in avanti (da `from`) e all'indietro
/// (fino a `from`): un cammino nuovo nasce solo dai passi cambiati di `from`.
fn chain_through(graph: &HashMap<Ref, Vec<Ref>>, from: &Ref) -> (usize, Vec<Ref>) {
    let mut reverse: HashMap<Ref, Vec<Ref>> = HashMap::new();
    for (node, next) in graph {
        for step in next {
            reverse.entry(step.clone()).or_default().push(node.clone());
        }
    }
    // Ordine stabile dei predecessori: a parità vince il primo per testo.
    for previous in reverse.values_mut() {
        previous.sort_by_cached_key(ToString::to_string);
        previous.dedup();
    }
    let (forward, after) = longest_chain(from, graph, &mut HashMap::new(), &mut HashSet::new());
    let (backward, before) =
        longest_chain(from, &reverse, &mut HashMap::new(), &mut HashSet::new());
    let mut path: Vec<Ref> = before.into_iter().rev().collect();
    path.extend(after.into_iter().skip(1));
    (forward + backward - chain_weight(from), path)
}

/// Controllo di chi scrive un nodo del percorso (`from`, con i passi nuovi
/// `steps`): prima il giro (`Cycle`, come [`would_cycle`]), poi la catena:
/// più di [`MAX_DYNAMIC_CHAIN`] instradamenti dinamici su un cammino di
/// passi automatici che attraversa `from` → `ChainTooLong` con il cammino.
/// Lo chiamano tutti gli scrittori di un nodo (IVR, ring group, code,
/// follow-me, attuatori, instradamenti): anche un nodo in mezzo può
/// allungare una catena.
pub async fn check_call_graph(
    db: &Database,
    from: Ref,
    steps: &[CallStep<'_>],
) -> Result<(), TelephonyError> {
    let graph = graph_with(db, &from, steps).await?;
    if let Some(path) = find_cycle(&graph, &from) {
        return Err(TelephonyError::Cycle(
            path.iter().map(ToString::to_string).collect(),
        ));
    }
    let (count, path) = chain_through(&graph, &from);
    if count > MAX_DYNAMIC_CHAIN {
        return Err(TelephonyError::ChainTooLong(
            path.iter().map(ToString::to_string).collect(),
        ));
    }
    Ok(())
}

/// Chi ha il numero interno `number`: un interno, una coda, un IVR o un
/// ring group, un gruppo di paging, una sala di conferenza, un attuatore, un lotto di
/// parcheggio o uno dei suoi slot (tutti nello
/// stesso context del dialplan).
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
    if let Some(group) = db
        .collection::<crate::page_group::PageGroup>(crate::page_group::PAGE_GROUPS_COLLECTION)
        .find_one(doc! { "number": number })
        .await?
    {
        return Ok(Some(Ref::PageGroup(group.name)));
    }
    if crate::conference::find_room(db, number).await?.is_some() {
        return Ok(Some(Ref::Conference(number.to_string())));
    }
    if crate::actuator::find_actuator_by_number(db, number)
        .await?
        .is_some()
    {
        return Ok(Some(Ref::Actuator(number.to_string())));
    }
    // Numero del lotto o di uno dei suoi slot.
    let slot = number.parse::<u32>().ok();
    for lot in crate::parking::list_lots(db).await? {
        if lot.number == number || slot.is_some_and(|slot| lot.contains_slot(slot)) {
            return Ok(Some(Ref::ParkingLot(lot.name)));
        }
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
