//! Scrittore del registro chiamate: collega il collettore
//! ([`Collector`]) all'archivio MongoDB del tenant.
//!
//! [`run_cdr`] legge gli eventi ARI, li passa al collettore e manda le
//! chiamate concluse a un task scrittore (canale da 1024) che le trasforma in
//! record ([`to_record`]) e le salva nel database del tenant. Non restituisce
//! mai errori: un errore di scrittura è un `error!` senza numeri né nomi
//! (solo slug e `linkedid`) e il record si perde. Un panico nell'elaborazione
//! di un record perde solo quel record; uno scrittore terminato è segnalato
//! con un `error!` e riavviato. Lo scrittore elabora più chiamate insieme:
//! l'attesa dei file registrati di una non ferma le altre.
//!
//! Allo spegnimento il collettore chiude le chiamate aperte come
//! interrotte e tutto lo svuotamento (invii compresi) sta entro
//! [`DRAIN_TIMEOUT`].

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use mongodb::bson::DateTime;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::task::{JoinHandle, JoinSet};
use tracing::{debug, error};
use yggdrasil_ari::{CallEvent, tenant_of};
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::cdr::number::{NormalizedNumber, normalize};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::contacts::{ContactStore, caller_label, lookup_keys};
use yggdrasil_telephony::extension::list_extensions;
use yggdrasil_telephony::queue::list_queues;
use yggdrasil_telephony::route::{list_inbound_routes, list_outbound_routes};
use yggdrasil_telephony::settings::get_settings;
use yggdrasil_telephony::trunk::list_trunks;

use super::collector::{Collector, CompletedCall, RawStep};
use crate::recordings::{RecordingPaths, store_call_recordings};

/// Capienza della coda fra collettore e scrittore.
const WRITER_QUEUE: usize = 1024;
/// Tempo massimo per svuotare la coda allo spegnimento.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// Chiamate elaborate insieme al massimo dallo scrittore.
const WRITER_CONCURRENCY: usize = 32;

/// Esegue collettore e scrittore finché `shutdown` non si completa o il
/// canale degli eventi si chiude; poi chiude le chiamate aperte e svuota la
/// coda di scrittura.
pub async fn run_cdr(
    mongo: Arc<MongoContext>,
    events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    run_cdr_with_recordings(mongo, events, None, shutdown).await;
}

/// Come [`run_cdr`], salvando anche i metadati delle registrazioni delle
/// chiamate concluse (con `paths`: dove stanno i file).
pub async fn run_cdr_with_recordings(
    mongo: Arc<MongoContext>,
    events: UnboundedReceiver<CallEvent>,
    recordings: Option<RecordingPaths>,
    shutdown: impl Future<Output = ()>,
) {
    let process = move |call: CompletedCall| {
        let mongo = mongo.clone();
        let recordings = recordings.clone();
        async move { store_call(&mongo, recordings.as_ref(), call).await }
    };
    run_with(events, shutdown, process, DRAIN_TIMEOUT).await;
}

/// Ciclo di [`run_cdr`] con l'elaborazione di ogni chiamata conclusa
/// (`process`) e il tempo di svuotamento come parametri.
///
/// Lo scrittore non muore per un record: ognuno è elaborato in un task a
/// sé, e un panico perde solo quel record (`error!` con il solo
/// `linkedid`). Se lo scrittore finisse comunque, un `error!` lo segnala e
/// ne parte un altro. Allo spegnimento tutto (eventi rimasti, chiamate
/// aperte chiuse come interrotte, coda) sta dentro `drain_timeout`: con
/// MongoDB bloccato e la coda piena lo spegnimento non aspetta oltre.
async fn run_with<P, F>(
    mut events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
    process: P,
    drain_timeout: Duration,
) where
    P: Fn(CompletedCall) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    let (mut calls_tx, mut writer) = spawn_writer(process.clone());
    let mut collector = Collector::new();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            () = &mut shutdown => break,
            _ = &mut writer => {
                error!("registro chiamate: scrittore terminato in modo inatteso, riavviato");
                (calls_tx, writer) = spawn_writer(process.clone());
            }
            received = events.recv() => {
                let Some(event) = received else { break };
                for call in collector.apply(event) {
                    if let Err(mpsc::error::SendError(call)) = calls_tx.send(call).await {
                        error!("registro chiamate: scrittore terminato in modo inatteso, riavviato");
                        (calls_tx, writer) = spawn_writer(process.clone());
                        let _ = calls_tx.send(call).await;
                    }
                }
            }
        }
    }

    let flush = async {
        // Eventi già in coda quando arriva lo spegnimento.
        while let Ok(event) = events.try_recv() {
            for call in collector.apply(event) {
                let _ = calls_tx.send(call).await;
            }
        }
        for call in collector.shutdown() {
            let _ = calls_tx.send(call).await;
        }
        drop(calls_tx);
        let _ = (&mut writer).await;
    };
    if tokio::time::timeout(drain_timeout, flush).await.is_err() {
        error!("registro chiamate: coda di scrittura non svuotata in tempo, record persi");
        writer.abort();
    }
}

/// Avvia un task scrittore con la sua coda.
fn spawn_writer<P, F>(process: P) -> (mpsc::Sender<CompletedCall>, JoinHandle<()>)
where
    P: Fn(CompletedCall) -> F + Send + Sync + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    let (calls_tx, calls_rx) = mpsc::channel::<CompletedCall>(WRITER_QUEUE);
    (calls_tx, tokio::spawn(write_calls(calls_rx, process)))
}

/// Task scrittore: finché il canale non si chiude, elabora fino a
/// [`WRITER_CONCURRENCY`] chiamate insieme, poi aspetta le ultime. Una
/// chiamata con le registrazioni aspetta che i file smettano di crescere:
/// in serie, allo spegnimento, avrebbe fatto scadere [`DRAIN_TIMEOUT`]
/// prima di scrivere i record delle altre chiamate. Ogni record gira in un
/// task a sé: un panico (per esempio in un parser di terzi su un CallerID
/// ostile) perde quel record, non lo scrittore. Se lo scrittore viene
/// interrotto, i task in corso si interrompono con lui.
async fn write_calls<P, F>(mut calls: mpsc::Receiver<CompletedCall>, process: P)
where
    P: Fn(CompletedCall) -> F,
    F: Future<Output = ()> + Send + 'static,
{
    let mut running: JoinSet<()> = JoinSet::new();
    let mut linkedids: HashMap<tokio::task::Id, String> = HashMap::new();
    loop {
        if running.len() >= WRITER_CONCURRENCY {
            if let Some(done) = running.join_next_with_id().await {
                finished(done, &mut linkedids);
            }
            continue;
        }
        tokio::select! {
            Some(done) = running.join_next_with_id(), if !running.is_empty() => {
                finished(done, &mut linkedids);
            }
            received = calls.recv() => {
                let Some(call) = received else { break };
                let linkedid = call.linkedid.clone();
                let task = running.spawn(process(call));
                linkedids.insert(task.id(), linkedid);
            }
        }
    }
    while let Some(done) = running.join_next_with_id().await {
        finished(done, &mut linkedids);
    }
}

/// Fine di un task di [`write_calls`]: un panico è un `error!` con il solo
/// `linkedid`.
fn finished(
    done: Result<(tokio::task::Id, ()), tokio::task::JoinError>,
    linkedids: &mut HashMap<tokio::task::Id, String>,
) {
    match done {
        Ok((id, ())) => {
            linkedids.remove(&id);
        }
        Err(join_error) => {
            let linkedid = linkedids.remove(&join_error.id()).unwrap_or_default();
            error!(
                linkedid,
                "registro chiamate: errore interno nella scrittura, record perso"
            );
        }
    }
}

/// Record di una chiamata conclusa, scritto nel database del suo tenant.
async fn store_call(
    mongo: &MongoContext,
    recordings: Option<&RecordingPaths>,
    mut call: CompletedCall,
) {
    let raw_recordings = std::mem::take(&mut call.recordings);
    let linkedid = call.linkedid.clone();
    let slugs = match list_tenant_slugs(mongo).await {
        Ok(slugs) => slugs,
        Err(_) => {
            error!(
                linkedid,
                "registro chiamate: elenco dei tenant non letto, record perso"
            );
            return;
        }
    };
    let Some((slug, mut record)) = to_record(mongo, &slugs, call).await else {
        return;
    };
    if let Some(paths) = recordings {
        let call_start_ms = record.started_at.timestamp_millis();
        crate::recordings::expand_on_demand_steps_async(
            &mut record.steps,
            call_start_ms,
            &paths.monitor,
            &raw_recordings,
        )
        .await;
    }
    let db = mongo.tenant(&slug);
    if insert_record(&db, &record).await.is_err() {
        error!(
            tenant = slug.as_str(),
            linkedid, "registro chiamate: scrittura del record fallita, record perso"
        );
    }
    // Le registrazioni si salvano anche se il record non è entrato: il file
    // esiste comunque e la pulizia deve vederlo.
    if let Some(paths) = recordings {
        store_call_recordings(&db, slug.as_str(), paths, &record, &raw_recordings).await;
    }
}

/// Trasforma una chiamata conclusa nel record da salvare. `None` se la
/// chiamata non è di un tenant noto o se il database del tenant non si legge
/// (errore registrato senza dati personali).
pub async fn to_record(
    mongo: &MongoContext,
    slugs: &[String],
    call: CompletedCall,
) -> Option<(TenantSlug, CdrRecord)> {
    let Some(slug_text) = call
        .channels
        .iter()
        .find_map(|channel| tenant_of(&channel.name, slugs))
        .or_else(|| {
            call.channels
                .iter()
                .find_map(|channel| c2c_tenant_of(&channel.name, slugs))
        })
    else {
        debug!(linkedid = call.linkedid, "chiamata senza tenant: scartata");
        return None;
    };
    let slug = TenantSlug::parse(&slug_text).ok()?;
    let db = mongo.tenant(&slug);
    let read = tokio::try_join!(
        list_extensions(&db),
        get_settings(&db),
        list_queues(&db),
        list_inbound_routes(&db),
        list_outbound_routes(&db),
        list_trunks(&db),
    );
    let Ok((extensions, settings, queues, inbound_routes, outbound_routes, trunks)) = read else {
        error!(
            tenant = slug.as_str(),
            linkedid = call.linkedid,
            "registro chiamate: dati del tenant non letti, record perso"
        );
        return None;
    };
    let names: HashMap<&str, &str> = extensions
        .iter()
        .map(|e| (e.number.as_str(), e.display_name.as_str()))
        .collect();
    let queue_names: HashMap<&str, &str> = queues
        .iter()
        .map(|q| (q.number.as_str(), q.display_name.as_str()))
        .collect();
    let country = settings.default_country.as_str();

    // Numeri propri del tenant: code, DID delle rotte in entrata, CallerID
    // di rotte, trunk e interni; confrontati anche in forma E.164.
    let own: Vec<&str> = queues
        .iter()
        .map(|q| q.number.as_str())
        .chain(
            inbound_routes
                .iter()
                .map(|r| r.did.as_str())
                .filter(|did| *did != "any"),
        )
        .chain(
            outbound_routes
                .iter()
                .filter_map(|r| r.caller_id.as_deref()),
        )
        .chain(trunks.iter().filter_map(|t| t.caller_id.as_deref()))
        .chain(
            extensions
                .iter()
                .filter_map(|e| e.outbound_caller_id.as_deref()),
        )
        .collect();
    let mut tenant_numbers: HashSet<String> = HashSet::new();
    for number in own {
        tenant_numbers.insert(number.to_string());
        if let Some(e164) = normalize(number, country).e164 {
            tenant_numbers.insert(e164);
        }
    }
    let is_tenant_number = |number: &str| {
        tenant_numbers.contains(number)
            || normalize(number, country)
                .e164
                .is_some_and(|e164| tenant_numbers.contains(&e164))
    };

    let non_empty = |text: &str| (!text.is_empty()).then(|| text.to_string());
    let external = |number: &str, name: &str| {
        let normalized = normalize(number, country);
        party_external(normalized, non_empty(name))
    };
    let extension = |number: &str| Party {
        kind: PartyKind::Extension,
        number: number.to_string(),
        name: names.get(number).map(|name| name.to_string()),
        e164: None,
        country: None,
        contact: None,
    };
    let tenant_number = |number: &str, name: &str| Party {
        kind: PartyKind::TenantNumber,
        number: number.to_string(),
        name: non_empty(name),
        e164: None,
        country: None,
        contact: None,
    };
    // Natura di una parte dagli interni veri del tenant, non dalla
    // direzione (stimata male per le chiamate viste solo dall'istantanea):
    // un numero fuori dagli interni non è mai un interno; un numero che non
    // è del tenant è esterno.
    let classify = |number: &str, name: &str| {
        if names.contains_key(number) {
            extension(number)
        } else if is_tenant_number(number) {
            tenant_number(number, name)
        } else {
            external(number, name)
        }
    };

    let (mut caller, mut callee) = match call.direction {
        // Il chiamante arriva dal trunk: sempre esterno. Il chiamato è il
        // DID su cui il provider ha chiamato il trunk del tenant.
        Direction::Inbound => (
            external(&call.caller_number, &call.caller_name),
            tenant_number(&call.callee_number, &call.callee_name),
        ),
        // Il chiamato è il numero mandato al trunk: sempre esterno.
        Direction::Outbound => (
            classify(&call.caller_number, &call.caller_name),
            external(&call.callee_number, &call.callee_name),
        ),
        Direction::Internal => (
            classify(&call.caller_number, &call.caller_name),
            classify(&call.callee_number, &call.callee_name),
        ),
    };

    // Rubrica condivisa (spec §11): il nome di una parte esterna viene dal
    // contatto cercato qui, anche con `caller_name = mai`; senza contatto
    // resta quello del canale alla prima apparizione (il provider), mai
    // quello messo dopo dalla subroutine del nome.
    let contacts = ContactStore::shared(&db);
    for party in [&mut caller, &mut callee] {
        with_contact(&contacts, country, party, slug.as_str(), &call.linkedid).await;
    }

    let steps: Vec<Step> = call
        .steps
        .iter()
        .map(|step| to_step(step, call.started_ms, &names, &queue_names))
        .collect();

    let mut search_numbers = Vec::new();
    for party in [&caller, &callee] {
        if party.kind == PartyKind::External {
            push_unique(&mut search_numbers, &party.number);
            if let Some(e164) = &party.e164 {
                push_unique(&mut search_numbers, e164);
            }
        }
    }
    // Solo interni veri del tenant: la ricerca per interno è permessa a chi
    // non vede i numeri e non deve fare da oracolo.
    let mut search_extensions = Vec::new();
    let mut push_extension = |number: &str| {
        if names.contains_key(number) {
            push_unique(&mut search_extensions, number);
        }
    };
    for party in [&caller, &callee] {
        if party.kind == PartyKind::Extension {
            push_extension(&party.number);
        }
    }
    let answered_by = call
        .answered_by
        .filter(|answered| names.contains_key(answered.as_str()));
    if let Some(answered_by) = &answered_by {
        push_extension(answered_by);
    }
    for step in &steps {
        if step.subject_kind == PartyKind::Extension {
            push_extension(&step.subject);
        }
        if let Some(from) = &step.from {
            push_extension(from);
        }
    }

    let record = CdrRecord {
        id: call.linkedid,
        started_at: DateTime::from_millis(call.started_ms),
        answered_at: call.answered_ms.map(DateTime::from_millis),
        ended_at: DateTime::from_millis(call.ended_ms),
        total_ms: (call.ended_ms - call.started_ms).max(0),
        talk_ms: call
            .answered_ms
            .map_or(0, |answered| (call.ended_ms - answered).max(0)),
        direction: call.direction,
        caller,
        callee,
        outcome: call.outcome,
        answered_by,
        incomplete: call.incomplete,
        steps,
        search_numbers,
        search_extensions,
    };
    Some((slug, record))
}

/// Tenant di un click-to-call senza canali PJSIP (numero senza strada: la
/// gamba d'anello chiude prima di chiamare l'interno), dal context della
/// gamba `Local/{A}@tenant-{slug}-sys_c2cring-…;n`; lo slug fra quelli noti.
fn c2c_tenant_of(name: &str, slugs: &[String]) -> Option<String> {
    let (_, rest) = name.strip_prefix("Local/")?.split_once('@')?;
    let (context, _) = rest.rsplit_once('-')?;
    let slug = context
        .strip_prefix("tenant-")?
        .strip_suffix("-sys_c2cring")?;
    slugs.iter().find(|known| known.as_str() == slug).cloned()
}

/// Nome e id del contatto della rubrica condivisa per una parte esterna:
/// la regola dei duplicati di `caller_label`, l'id del contatto più vecchio
/// fra quelli trovati. Senza contatto, o con la rubrica illeggibile (errore
/// nel log senza numeri né nomi), la parte resta com'è.
async fn with_contact(
    contacts: &ContactStore,
    country: &str,
    party: &mut Party,
    slug: &str,
    linkedid: &str,
) {
    if party.kind != PartyKind::External {
        return;
    }
    let keys = lookup_keys(&party.number, country);
    if keys.is_empty() {
        return;
    }
    match contacts.find_by_keys(&keys).await {
        Ok(matches) => {
            if let (Some(label), Some(first)) = (caller_label(&matches), matches.first()) {
                party.name = Some(label);
                party.contact = Some(first.id.to_hex());
            }
        }
        Err(_) => error!(
            tenant = slug,
            linkedid, "registro chiamate: rubrica non letta, resta il nome del canale"
        ),
    }
}

fn party_external(number: NormalizedNumber, name: Option<String>) -> Party {
    Party {
        kind: PartyKind::External,
        number: number.raw,
        name,
        e164: number.e164,
        country: number.country,
        contact: None,
    }
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|existing| existing == value) {
        list.push(value.to_string());
    }
}

/// Un soggetto è un numero se ha solo cifre (con un `+` iniziale ammesso).
fn is_numeric(subject: &str) -> bool {
    let digits = subject.strip_prefix('+').unwrap_or(subject);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Passaggio del record. Per i `transfer` la stima `subject_external` del
/// collettore si corregge con gli interni del tenant: un interno non è
/// esterno, ogni altro numero sì.
fn to_step(
    step: &RawStep,
    started_ms: i64,
    names: &HashMap<&str, &str>,
    queues: &HashMap<&str, &str>,
) -> Step {
    let is_extension = names.contains_key(step.subject.as_str());
    let external = if step.kind == "transfer" {
        !is_extension && is_numeric(&step.subject)
    } else {
        step.subject_external
    };
    let subject_kind = if external {
        PartyKind::External
    } else if is_extension {
        PartyKind::Extension
    } else {
        PartyKind::TenantNumber
    };
    // Il nome che il dialplan non può scrivere (`Sant'Anna`) arriva vuoto:
    // lo dà la coda del tenant.
    let queue_name = || {
        queues
            .get(step.subject.as_str())
            .map(|name| name.to_string())
    };
    let name = match step.kind.as_str() {
        "queue_enter" | "queue_leave" => step.name.clone().or_else(queue_name),
        _ => step.name.clone(),
    };
    let subject = if step.kind == "hop_limit" && step.detail.as_deref() == Some("queue") {
        queue_name().unwrap_or_else(|| step.subject.clone())
    } else {
        step.subject.clone()
    };
    Step {
        offset_ms: step.at_ms - started_ms,
        kind: step.kind.clone(),
        subject,
        subject_kind,
        outcome: step.outcome.clone(),
        duration_ms: step.duration_ms,
        detail: step
            .detail
            .as_deref()
            .map(|detail| named_destination(&step.kind, detail, queues)),
        from: step.from.clone(),
        name,
    }
}

/// Nei passaggi delle applicazioni la destinazione `coda 600` si legge con
/// il nome della coda; una coda sparita resta con il numero. Gli orari
/// mantengono il formato di prima.
fn named_destination(kind: &str, detail: &str, queues: &HashMap<&str, &str>) -> String {
    if matches!(kind, "ivr" | "ring_group" | "queue_leave" | "follow_me")
        && let Some(name) = detail
            .strip_prefix("coda ")
            .and_then(|number| queues.get(number))
    {
        return format!("coda {name}");
    }
    detail.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use yggdrasil_ari::parse_call_event;

    use super::*;

    fn raw(kind: &str, detail: &str) -> RawStep {
        RawStep {
            at_ms: 5,
            kind: kind.to_string(),
            subject: "menu".to_string(),
            subject_external: false,
            outcome: None,
            duration_ms: None,
            detail: Some(detail.to_string()),
            from: None,
            name: None,
        }
    }

    /// Il click-to-call senza telefoni ha il tenant dalla gamba d'anello,
    /// solo con lo slug intero fra quelli noti.
    #[test]
    fn c2c_ring_leg_gives_the_tenant() {
        let slugs = vec!["acme".to_string(), "acme-due".to_string()];
        for (name, expected) in [
            ("Local/100@tenant-acme-sys_c2cring-0000002e;1", Some("acme")),
            (
                "Local/100@tenant-acme-due-sys_c2cring-0000002e;2",
                Some("acme-due"),
            ),
            ("Local/100@tenant-altro-sys_c2cring-0000002e;1", None),
            ("Local/100@tenant-acme-sys_dleg-0000002e;1", None),
            ("Local/100@tenant-acme-sys_cmdas_100-0000002e;1", None),
            ("PJSIP/acme-100-0000002e", None),
        ] {
            assert_eq!(c2c_tenant_of(name, &slugs).as_deref(), expected, "{name}");
        }
    }

    /// La destinazione verso una coda si legge con il suo nome; gli orari
    /// restano nel formato di prima, una coda sparita con il numero.
    #[test]
    fn queue_destinations_show_the_queue_name() {
        let names = HashMap::new();
        let queues = HashMap::from([("600", "Vendite")]);
        let detail = |kind: &str, text: &str| {
            to_step(&raw(kind, text), 0, &names, &queues)
                .detail
                .unwrap()
        };
        for kind in ["ivr", "ring_group", "queue_leave", "follow_me"] {
            assert_eq!(detail(kind, "coda 600"), "coda Vendite", "{kind}");
        }
        assert_eq!(detail("ivr", "coda 601"), "coda 601");
        assert_eq!(detail("ivr", "interno 600"), "interno 600");
        assert_eq!(detail("schedule", "coda 600"), "coda 600");
    }

    /// Il nome che il dialplan non può scrivere viene dalla coda.
    #[test]
    fn queue_steps_take_the_name_from_the_tenant() {
        let names = HashMap::new();
        let queues = HashMap::from([("600", "Sant'Anna, Italia")]);
        for kind in ["queue_enter", "queue_leave"] {
            let step = RawStep {
                subject: "600".to_string(),
                ..raw(kind, "riaggancio")
            };
            assert_eq!(
                to_step(&step, 0, &names, &queues).name.as_deref(),
                Some("Sant'Anna, Italia"),
                "{kind}"
            );
        }
        let hop = RawStep {
            subject: "600".to_string(),
            ..raw("hop_limit", "queue")
        };
        assert_eq!(
            to_step(&hop, 0, &names, &queues).subject,
            "Sant'Anna, Italia"
        );
        let other = RawStep {
            subject: "600".to_string(),
            ..raw("hop_limit", "ivr")
        };
        assert_eq!(to_step(&other, 0, &names, &queues).subject, "600");
    }

    /// `ChannelCreated` di una chiamata interna a sé, con `linkedid` = `id`.
    fn created(id: &str) -> CallEvent {
        let line = format!(
            r#"{{"type":"ChannelCreated","timestamp":"2026-10-30T09:00:00.000+0100","channel":{{"id":"{id}","name":"PJSIP/acme-100-{id}","state":"Ring","caller":{{"name":"","number":"100"}},"connected":{{"name":"","number":""}},"dialplan":{{"context":"tenant-acme","exten":"101","priority":1}},"creationtime":"2026-10-30T09:00:00.000+0100","channelvars":{{"CHANNEL(linkedid)":"{id}"}}}}}}"#
        );
        parse_call_event(&line).expect("evento di prova")
    }

    fn channel_of(events: Vec<CallEvent>) -> UnboundedReceiver<CallEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        for event in events {
            tx.send(event).unwrap();
        }
        rx
    }

    /// Fix I4 (review finale): un record che manda in panico l'elaborazione
    /// si perde da solo; lo scrittore resta vivo e scrive gli altri.
    #[tokio::test]
    async fn a_panicking_record_does_not_stop_the_writer() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let seen = written.clone();
        let process = move |call: CompletedCall| {
            let seen = seen.clone();
            async move {
                assert!(call.linkedid != "2.boom", "panico di prova");
                seen.lock().unwrap().push(call.linkedid);
            }
        };
        let events = channel_of(vec![created("1.a"), created("2.boom"), created("3.c")]);
        run_with(events, std::future::ready(()), process, DRAIN_TIMEOUT).await;
        let mut written = written.lock().unwrap().clone();
        written.sort();
        assert_eq!(written, ["1.a", "3.c"]);
    }

    /// I-1 (revisione finale di Fase 2): le chiamate che aspettano i loro
    /// file registrati non si mettono in fila. Otto chiamate da 300 ms
    /// l'una non sommano 2,4 s, neppure allo spegnimento.
    #[tokio::test]
    async fn slow_calls_do_not_wait_for_each_other() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let seen = written.clone();
        let process = move |call: CompletedCall| {
            let seen = seen.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                seen.lock().unwrap().push(call.linkedid);
            }
        };
        let events = channel_of((0..8).map(|n| created(&format!("{n}.x"))).collect());
        let started = std::time::Instant::now();
        run_with(events, std::future::ready(()), process, DRAIN_TIMEOUT).await;
        let elapsed = started.elapsed();
        assert_eq!(written.lock().unwrap().len(), 8);
        assert!(
            elapsed < Duration::from_millis(8 * 300),
            "le chiamate si sono aspettate: {elapsed:?}"
        );
    }

    /// Fix I4/T5 (review finale): con lo scrittore bloccato (MongoDB che
    /// non risponde) e la coda piena, lo spegnimento finisce comunque entro
    /// il tempo di svuotamento.
    #[tokio::test]
    async fn shutdown_respects_the_drain_timeout_with_a_full_queue() {
        let process = |_: CompletedCall| std::future::pending::<()>();
        let events = channel_of(
            (0..WRITER_QUEUE + 100)
                .map(|n| created(&format!("{n}.x")))
                .collect(),
        );
        let finished = tokio::time::timeout(
            Duration::from_secs(10),
            run_with(
                events,
                std::future::ready(()),
                process,
                Duration::from_millis(200),
            ),
        )
        .await;
        assert!(
            finished.is_ok(),
            "spegnimento oltre il tempo di svuotamento"
        );
    }
}
