//! Servizio sottile della Web CTI, la pagina «Il mio telefono» dell'utente
//! (Fase 4, pezzo 11, spec §9): i tipi che restituisce a server function e
//! rotte interne e le funzioni che compongono i servizi di oggi (controllo
//! delle chiamate, presenza, storico, segreteria, rubriche). Le regole
//! restano in quei servizi; qui solo l'interno dell'utente, l'ambito
//! `Only(<interno>)` e la forma dei dati.
//!
//! L'interno non è mai un argomento di chi chiama: viene dal legame
//! utente-interno ([`own_extension`]), letto in ogni richiesta. I numeri e i
//! nomi delle proprie chiamate, dei propri messaggi e del proprio storico
//! sono sempre in chiaro (spec §9.4). Nei log solo slug, `user_id` e codici.

use super::call_control::{self, CallScope, ControlledCallView, in_snapshot};
use super::page::{Page, PageRequest};
use super::{ServiceError, cdr, contacts, personal_contacts, presence, voicemail};
use crate::calls::ControlState;
use crate::events::model::ExtensionStateData;
use crate::services::presence::PresenceView;
use crate::tenant::{AppState, TenantContext};
use crate::voicemail::spool::Folder;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::Value;
use yggdrasil_acl::Level;
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party};
use yggdrasil_telephony::cdr::store::CdrFilter;
use yggdrasil_telephony::contacts::Contact;
use yggdrasil_telephony::extension::{
    EXTENSIONS_COLLECTION, WebRtcDevice, find_extension, web_device_active,
};
use yggdrasil_telephony::provisioning::directory::store::load_directory_settings;
use yggdrasil_telephony::voicemail as voicemail_domain;

/// Connessioni WebSocket aperte al più per utente (chiave `cti:<user_id>`
/// nel contatore del bus).
pub const MAX_WS_PER_USER: usize = 5;
/// Chiamate per pagina dello storico.
pub const HISTORY_LIMIT: u64 = 25;
/// Contatti per pagina.
pub const CONTACTS_LIMIT: u64 = 50;
/// Caratteri al più della ricerca (storico e contatti).
pub const MAX_SEARCH: usize = 40;
/// Caratteri al più di un id di chiamata o di messaggio.
const MAX_ID: usize = 64;
/// Millisecondi di un giorno.
const DAY_MS: i64 = 86_400_000;

/// L'interno legato all'utente della sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnExtension {
    pub number: String,
    pub name: String,
    /// Quando l'interno è stato legato all'utente: lo storico personale parte
    /// da qui.
    pub linked_at: Option<DateTime>,
    /// Postazione condivisa (spec 12 §8.2: niente browser).
    pub hot_desk: bool,
    /// Il telefono nel browser com'è in MongoDB; `None` se manca o non si
    /// legge. Vale solo con [`OwnExtension::browser_enabled`].
    pub webrtc: Option<WebRtcDevice>,
    /// «Reti ammesse» dell'interno (vuote: da qualsiasi indirizzo): il proxy
    /// SIP del telefono nel browser le applica all'IP del client (spec 12
    /// §11.2 punto 9).
    pub allowed_networks: Vec<String>,
}

impl OwnExtension {
    /// Il telefono nel browser è acceso e utilizzabile: la regola di
    /// `web_active` (spec 12 §9.3) sui campi proiettati.
    pub fn browser_enabled(&self) -> bool {
        web_device_active(&self.number, self.hot_desk, self.webrtc.as_ref())
    }
}

/// Verso di una chiamata rispetto al proprio interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtiDirection {
    In,
    Out,
}

/// Stato di una chiamata in corso, per il proprio interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtiCallState {
    Ringing,
    Talking,
    Held,
    Consulting,
    Transferring,
}

/// L'altra parte di una chiamata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiParty {
    /// `extension`, `external` o `tenant_number`.
    pub kind: String,
    pub number: Option<String>,
    pub name: Option<String>,
}

/// Consultazione aperta dal proprio interno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiConsultation {
    pub to: String,
    pub answered: bool,
}

/// Una chiamata in corso del proprio interno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiCall {
    pub id: String,
    pub direction: CtiDirection,
    pub other: CtiParty,
    pub state: CtiCallState,
    /// L'attesa è stata messa dal proprio interno.
    pub held_by_me: bool,
    pub consultation: Option<CtiConsultation>,
    pub started_at: DateTime,
    pub answered_at: Option<DateTime>,
    /// La chiamata passa dal controllo del centralino e si può comandare.
    pub controllable: bool,
}

/// Panoramica della pagina (spec §9.1).
#[derive(Debug, Clone, PartialEq)]
pub struct CtiOverview {
    pub extension: Option<OwnExtension>,
    /// Stato dal bus degli eventi.
    pub state: Option<ExtensionStateData>,
    /// Il bus è raggiungibile e lo stato è aggiornato.
    pub available: bool,
    pub presence: Option<PresenceView>,
    pub calls: Vec<CtiCall>,
    /// Messaggi nuovi in segreteria; 0 senza casella.
    pub voicemail_new: u32,
    /// Il telefono nel browser dell'interno legato è acceso e utilizzabile
    /// ([`OwnExtension::browser_enabled`]); `false` senza interno.
    pub browser_enabled: bool,
}

/// Argomento di un avviso `changed` del WebSocket (§10.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Topic {
    Calls,
    Extension,
    Presence,
}

impl Topic {
    /// Nome nel messaggio `changed`.
    pub fn as_str(self) -> &'static str {
        match self {
            Topic::Calls => "calls",
            Topic::Extension => "extension",
            Topic::Presence => "presence",
        }
    }
}

/// Periodo dello storico.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Days7,
    Days30,
    Days90,
    All,
}

impl Period {
    /// `7d`, `30d`, `90d` o `all`; altro: `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "7d" => Some(Period::Days7),
            "30d" => Some(Period::Days30),
            "90d" => Some(Period::Days90),
            "all" => Some(Period::All),
            _ => None,
        }
    }
}

/// Fonte dei contatti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactSource {
    /// Rubrica aziendale.
    Shared,
    /// Contatti personali dell'utente.
    Personal,
}

impl ContactSource {
    /// `shared` o `personal`; altro: `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "shared" => Some(ContactSource::Shared),
            "personal" => Some(ContactSource::Personal),
            _ => None,
        }
    }
}

/// Filtri dello storico personale, già convalidati.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryQuery {
    pub period: Period,
    pub direction: Option<Direction>,
    pub outcome: Option<OutcomeKind>,
    pub search: String,
    /// Cursore opaco di `search_page`.
    pub after: Option<String>,
}

/// Una chiamata dello storico personale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiHistoryRow {
    pub id: String,
    pub started_at: DateTime,
    pub direction_for_me: CtiDirection,
    pub other: CtiParty,
    pub outcome: OutcomeKind,
    pub talk_s: u32,
    /// Il numero per «Richiama»; `None`: non componibile.
    pub dialable: Option<String>,
}

/// Un messaggio della propria segreteria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiMessage {
    pub id: String,
    pub new: bool,
    pub caller: Option<CtiParty>,
    /// Ricevuto (millisecondi Unix).
    pub received_ms: i64,
    pub duration_s: u32,
    pub dialable: Option<String>,
}

/// La propria segreteria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiVoicemail {
    /// Casella assente o spenta: `false`, senza errore.
    pub enabled: bool,
    pub messages: Vec<CtiMessage>,
}

/// Una pagina di contatti.
#[derive(Debug, Clone, PartialEq)]
pub struct CtiContacts {
    /// `false`: la rubrica aziendale non è pubblicata sui telefoni.
    pub available: bool,
    pub items: Vec<Contact>,
    pub next_after: Option<String>,
}

// ---------------------------------------------------------------------------
// Funzioni pure
// ---------------------------------------------------------------------------

/// Il numero digitato com'è dal telefono, ripulito (spec §11.2) con
/// [`yggdrasil_ui::cti::dialable`], la stessa funzione del browser (spec 12
/// §15.4); se il risultato non è componibile, `Invalid` su `to`. Nessuna
/// traduzione di prefissi.
pub fn dialable(raw: &str) -> Result<String, ServiceError> {
    yggdrasil_ui::cti::dialable(raw).ok_or_else(|| ServiceError::Invalid {
        field: "to",
        message: yggdrasil_ui::cti::ERR_INVALID_NUMBER.to_string(),
    })
}

/// `id` di una chiamata o di un messaggio: `^[0-9A-Za-z._-]{1,64}$`. Un id
/// che non lo è non arriva mai ai servizi né al disco.
pub fn valid_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A quale argomento di `changed` appartiene un evento del tenant, per la
/// connessione del proprio interno `own` (spec §10.4); `None`: nessuno.
/// `data` è la busta `full`. `known_call`: l'id della chiamata è già stato
/// avvisato alla connessione (così arrivano anche il `call.ended` e il
/// passaggio di mano di un trasferimento, quando `own` non è più una
/// parte); `held_by_me`: il registro dice che `own` ha messo in attesa.
pub fn topic_of(
    kind: &str,
    data: &Value,
    own: &str,
    known_call: bool,
    held_by_me: bool,
) -> Option<Topic> {
    let own_extension = || data.get("extension").and_then(Value::as_str) == Some(own);
    if kind.starts_with("call.") {
        let mine = data.get("call").is_some_and(|call| in_snapshot(call, own));
        return (mine || known_call || held_by_me).then_some(Topic::Calls);
    }
    match kind {
        "extension.state" if own_extension() => Some(Topic::Extension),
        "presence.changed" if own_extension() => Some(Topic::Presence),
        _ => None,
    }
}

/// Da quando parte lo storico: il più recente fra «adesso meno il periodo»
/// e il momento del legame. `All` senza legame: dall'inizio (`None`).
pub fn history_from(
    period: Period,
    linked_at: Option<DateTime>,
    now: DateTime,
) -> Option<DateTime> {
    let days = match period {
        Period::Days7 => 7,
        Period::Days30 => 30,
        Period::Days90 => 90,
        Period::All => return linked_at,
    };
    let start = DateTime::from_millis(now.timestamp_millis().saturating_sub(days * DAY_MS));
    Some(linked_at.map_or(start, |linked| start.max(linked)))
}

// ---------------------------------------------------------------------------
// Conversioni
// ---------------------------------------------------------------------------

fn party_of(party: &Party) -> CtiParty {
    let non_empty = |value: &str| (!value.trim().is_empty()).then(|| value.to_string());
    CtiParty {
        kind: serde_json::to_value(party.kind)
            .ok()
            .and_then(|kind| kind.as_str().map(str::to_string))
            .unwrap_or_default(),
        number: non_empty(&party.number),
        name: party.name.as_deref().and_then(non_empty),
    }
}

/// Una parte della chiamata come l'istantanea la serializza.
fn party_of_json(party: Option<&Value>) -> CtiParty {
    let text = |key: &str| {
        party
            .and_then(|party| party.get(key))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    };
    CtiParty {
        kind: text("kind").unwrap_or_else(|| "external".to_string()),
        number: text("number"),
        name: text("name"),
    }
}

fn is_own_party(party: Option<&Value>, own: &str) -> bool {
    party.is_some_and(|party| {
        party.get("kind").and_then(Value::as_str) == Some("extension")
            && party.get("number").and_then(Value::as_str) == Some(own)
    })
}

fn date_of(call: &Value, key: &str) -> Option<DateTime> {
    call.get(key)
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_rfc3339_str(text).ok())
}

/// Gli interni di un elenco `transferred_out`/`transferred_in`
/// dell'istantanea (vuoto se il campo manca, come nei payload vecchi).
fn transfer_list<'a>(call: &'a Value, key: &str) -> Vec<&'a str> {
    call.get(key)
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Verso e altra parte di una chiamata dell'istantanea, dal proprio
/// interno: se `own` chiama il verso è in uscita, altrimenti in entrata.
/// L'altra parte è chi è davvero in linea con `own` (spec §8.5): dopo un
/// trasferimento chi chiama e chi è chiamato restano quelli dello storico,
/// quindi conta prima l'ultimo interno entrato da un trasferimento
/// (`transferred_in`), poi chi chiama o è chiamato; in ogni caso né `own` né
/// chi è uscito trasferendo (`transferred_out`). Senza candidati (per esempio
/// un trasferimento verso un numero esterno) resta la regola di prima.
fn sides(call: &Value, own: &str) -> (CtiDirection, CtiParty) {
    let own_calls = is_own_party(call.get("caller"), own);
    let direction = if own_calls {
        CtiDirection::Out
    } else {
        CtiDirection::In
    };
    let fallback = || {
        if own_calls {
            party_of_json(call.get("callee"))
        } else {
            party_of_json(call.get("caller"))
        }
    };
    let gone = transfer_list(call, "transferred_out");
    let joined = transfer_list(call, "transferred_in");
    if gone.is_empty() && joined.is_empty() {
        return (direction, fallback());
    }
    let present = |number: &str| number != own && !gone.contains(&number);
    let from_transfer = joined
        .iter()
        .rev()
        .find(|number| present(number))
        .map(|number| CtiParty {
            kind: "extension".to_string(),
            number: Some((*number).to_string()),
            name: None,
        });
    let from_history = || {
        ["caller", "callee"]
            .into_iter()
            .filter_map(|key| call.get(key))
            .find(|party| {
                let extension = party.get("kind").and_then(Value::as_str) == Some("extension");
                let number = party.get("number").and_then(Value::as_str).unwrap_or("");
                !extension || present(number)
            })
            .map(|party| party_of_json(Some(party)))
    };
    let other = from_transfer.or_else(from_history).unwrap_or_else(fallback);
    (direction, other)
}

fn cti_call(view: ControlledCallView, own: &str) -> CtiCall {
    let call = view.call.unwrap_or(Value::Null);
    let (direction, other) = sides(&call, own);
    let held_by_me = view.held_by.as_deref() == Some(own);
    let state = match view.state {
        ControlState::Ringing => CtiCallState::Ringing,
        ControlState::Talking if view.held_by.is_some() => CtiCallState::Held,
        ControlState::Talking => CtiCallState::Talking,
        ControlState::Consulting => CtiCallState::Consulting,
        ControlState::Transferring => CtiCallState::Transferring,
    };
    CtiCall {
        id: view.id,
        direction,
        other,
        state,
        held_by_me,
        consultation: view.consultation.map(|consultation| CtiConsultation {
            to: consultation.to,
            answered: consultation.answered,
        }),
        started_at: date_of(&call, "started_at").unwrap_or_else(DateTime::now),
        answered_at: date_of(&call, "answered_at"),
        controllable: true,
    }
}

/// Una chiamata dell'istantanea che il controllo non conosce (per esempio la
/// seconda gamba di un ripiego `Dial()`): si vede, non si comanda.
fn snapshot_only_call(call: &Value, id: &str, own: &str) -> CtiCall {
    let (direction, other) = sides(call, own);
    let answered_at = date_of(call, "answered_at");
    CtiCall {
        id: id.to_string(),
        direction,
        other,
        state: if answered_at.is_some() {
            CtiCallState::Talking
        } else {
            CtiCallState::Ringing
        },
        held_by_me: false,
        consultation: None,
        started_at: date_of(call, "started_at").unwrap_or_else(DateTime::now),
        answered_at,
        controllable: false,
    }
}

// ---------------------------------------------------------------------------
// Servizio
// ---------------------------------------------------------------------------

/// L'interno legato all'utente, col momento del legame; `None` senza
/// legame. Letto a ogni richiesta (spec §7).
pub async fn own_extension(
    ctx: &TenantContext,
    user_id: &str,
) -> Result<Option<OwnExtension>, ServiceError> {
    let found = ctx
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .find_one(doc! { "user_id": user_id })
        .projection(doc! {
            "display_name": 1,
            "user_linked_at": 1,
            "hot_desk": 1,
            "webrtc": 1,
            "allowed_networks": 1,
        })
        .await
        .map_err(ServiceError::internal)?;
    Ok(found.map(|found| OwnExtension {
        number: found.get_str("_id").unwrap_or_default().to_string(),
        name: found
            .get_str("display_name")
            .unwrap_or_default()
            .to_string(),
        linked_at: found.get_datetime("user_linked_at").ok().copied(),
        hot_desk: found.get_bool("hot_desk").unwrap_or(false),
        webrtc: found
            .get_document("webrtc")
            .ok()
            .and_then(|device| mongodb::bson::from_document(device.clone()).ok()),
        allowed_networks: found
            .get_array("allowed_networks")
            .map(|networks| {
                networks
                    .iter()
                    .filter_map(|network| network.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    }))
}

/// La casella dell'interno è attiva.
async fn box_enabled(ctx: &TenantContext, own: &str) -> Result<bool, ServiceError> {
    Ok(voicemail_domain::get_box(&ctx.db, own)
        .await
        .map_err(ServiceError::internal)?
        .is_some_and(|mailbox| mailbox.enabled))
}

/// Messaggi nuovi della propria casella; 0 se manca o è spenta.
async fn new_messages(
    state: &AppState,
    ctx: &TenantContext,
    own: &str,
) -> Result<u32, ServiceError> {
    if !box_enabled(ctx, own).await? {
        return Ok(0);
    }
    let rows = voicemail::messages(state, ctx, own, true).await?;
    let new = rows
        .iter()
        .filter(|row| row.folder == Folder::Inbox)
        .count();
    Ok(u32::try_from(new).unwrap_or(u32::MAX))
}

/// La panoramica della pagina. Senza interno legato: `extension: None` e il
/// resto vuoto.
pub async fn overview(
    state: &AppState,
    ctx: &TenantContext,
    user_id: &str,
) -> Result<CtiOverview, ServiceError> {
    let Some(extension) = own_extension(ctx, user_id).await? else {
        return Ok(CtiOverview {
            extension: None,
            state: None,
            available: false,
            presence: None,
            calls: Vec::new(),
            voicemail_new: 0,
            browser_enabled: false,
        });
    };
    let own = extension.number.as_str();
    let slug = ctx.slug.as_str();
    let events = state.services.events();
    let presence = presence::get(
        state,
        ctx,
        &presence::PresenceScope::Only(own.to_string()),
        own,
    )
    .await?;
    Ok(CtiOverview {
        state: events.extension_state(slug, own),
        available: events.snapshot(slug).available,
        presence: Some(presence),
        calls: own_calls(state, ctx, own).await?,
        voicemail_new: new_messages(state, ctx, own).await?,
        browser_enabled: extension.browser_enabled(),
        extension: Some(extension),
    })
}

/// Le chiamate in corso del proprio interno (spec §9.3), per inizio: quelle
/// del controllo del centralino (`controllable`) più quelle dell'istantanea
/// con l'interno fra le parti che il controllo non conosce.
pub async fn own_calls(
    state: &AppState,
    ctx: &TenantContext,
    own: &str,
) -> Result<Vec<CtiCall>, ServiceError> {
    let scope = CallScope::Only(own.to_string());
    let mut calls = Vec::new();
    let mut after = None;
    loop {
        let page = call_control::list(
            state,
            ctx,
            &scope,
            true,
            &PageRequest {
                limit: crate::api_v1::MAX_LIMIT,
                after: after.take(),
            },
        )
        .await?;
        calls.extend(page.items.into_iter().map(|view| cti_call(view, own)));
        match page.next_after {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    for (full, _) in state.services.events().snapshot(ctx.slug.as_str()).calls {
        let Some(id) = full.get("id").and_then(Value::as_str) else {
            continue;
        };
        if in_snapshot(&full, own) && !calls.iter().any(|call| call.id == id) {
            calls.push(snapshot_only_call(&full, id, own));
        }
    }
    calls.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
    Ok(calls)
}

fn history_row(record: CdrRecord, own: &str) -> CtiHistoryRow {
    let mine = record.caller.kind == yggdrasil_telephony::cdr::record::PartyKind::Extension
        && record.caller.number == own;
    let (direction_for_me, other) = if mine {
        (CtiDirection::Out, &record.callee)
    } else {
        (CtiDirection::In, &record.caller)
    };
    let number = other.e164.as_deref().unwrap_or(&other.number);
    CtiHistoryRow {
        dialable: dialable(number).ok(),
        other: party_of(other),
        direction_for_me,
        id: record.id,
        started_at: record.started_at,
        outcome: record.outcome,
        talk_s: u32::try_from(record.talk_ms.max(0) / 1000).unwrap_or(u32::MAX),
    }
}

/// Lo storico del proprio interno dal momento del legame (spec §13): solo le
/// chiamate che lo coinvolgono, anche quelle di gruppo e coda che l'hanno
/// fatto squillare; il filtro sull'interno non si allarga con la ricerca.
pub async fn history(
    state: &AppState,
    ctx: &TenantContext,
    own: &OwnExtension,
    query: HistoryQuery,
) -> Result<Page<CtiHistoryRow>, ServiceError> {
    let search = query.search.trim();
    let filter = CdrFilter {
        number: (!search.is_empty()).then(|| search.to_string()),
        numbers_allowed: true,
        default_country: String::new(),
        from: history_from(query.period, own.linked_at, DateTime::now()),
        to: None,
        direction: query.direction,
        outcome: query.outcome,
        extension: Some(own.number.clone()),
    };
    let page = cdr::search_page(
        state,
        ctx,
        filter,
        PageRequest {
            limit: HISTORY_LIMIT as u32,
            after: query.after,
        },
        true,
    )
    .await?;
    Ok(Page {
        items: page
            .items
            .into_iter()
            .map(|record| history_row(record, &own.number))
            .collect(),
        next_after: page.next_after,
    })
}

/// La propria segreteria: i nuovi prima. Casella assente o spenta:
/// `enabled: false`, senza errore.
pub async fn voicemail_view(
    state: &AppState,
    ctx: &TenantContext,
    own: &str,
) -> Result<CtiVoicemail, ServiceError> {
    if !box_enabled(ctx, own).await? {
        return Ok(CtiVoicemail {
            enabled: false,
            messages: Vec::new(),
        });
    }
    let rows = voicemail::messages(state, ctx, own, true).await?;
    let mut messages = Vec::with_capacity(rows.len());
    for row in rows {
        let caller = match row.caller {
            Some(number) => {
                let internal = find_extension(&ctx.db, &number)
                    .await
                    .map_err(ServiceError::internal)?
                    .is_some();
                Some((number, internal))
            }
            None => None,
        };
        messages.push(CtiMessage {
            dialable: caller
                .as_ref()
                .and_then(|(number, _)| dialable(number).ok()),
            caller: match (caller, row.caller_name) {
                (Some((number, internal)), name) => Some(CtiParty {
                    kind: if internal { "extension" } else { "external" }.to_string(),
                    number: Some(number),
                    name,
                }),
                (None, Some(name)) => Some(CtiParty {
                    kind: "external".to_string(),
                    number: None,
                    name: Some(name),
                }),
                (None, None) => None,
            },
            new: row.folder == Folder::Inbox,
            id: row.id,
            received_ms: row.received_ms,
            duration_s: row.duration_s,
        });
    }
    Ok(CtiVoicemail {
        enabled: true,
        messages,
    })
}

/// Segna letto (`read`) o di nuovo nuovo un proprio messaggio. Id
/// malformato (senza leggere il disco) o assente dalla propria casella:
/// `NotFound`; riga cambiata nel frattempo: `Modified`.
pub async fn voicemail_mark(
    state: &AppState,
    ctx: &TenantContext,
    own: &str,
    id: &str,
    read: bool,
) -> Result<(), ServiceError> {
    if !valid_id(id) {
        return Err(ServiceError::NotFound);
    }
    let message = voicemail::locate(state, ctx, own, id).await?;
    let target = if read { Folder::Old } else { Folder::Inbox };
    voicemail::move_message(state, ctx, own, message, target).await
}

/// Cancella un proprio messaggio (stesse regole di [`voicemail_mark`]).
pub async fn voicemail_delete(
    state: &AppState,
    ctx: &TenantContext,
    own: &str,
    id: &str,
) -> Result<(), ServiceError> {
    if !valid_id(id) {
        return Err(ServiceError::NotFound);
    }
    let message = voicemail::locate(state, ctx, own, id).await?;
    voicemail::delete_message(state, ctx, own, message).await
}

/// Una pagina di contatti. `Shared`: la rubrica aziendale è disponibile con
/// `Contacts >= Elenco` o se la directory dei telefoni è accesa e la
/// pubblica (`enabled && shared`); altrimenti nessuna lettura. `Personal`:
/// sempre disponibile, solo i contatti dell'utente della sessione.
pub async fn contacts(
    state: &AppState,
    ctx: &TenantContext,
    user_id: &str,
    contacts_level: Level,
    source: ContactSource,
    search: &str,
    after: Option<String>,
) -> Result<CtiContacts, ServiceError> {
    let page = PageRequest {
        limit: CONTACTS_LIMIT as u32,
        after,
    };
    let found: Page<Contact> = match source {
        ContactSource::Shared => {
            let published = contacts_level >= Level::Elenco || {
                let settings = load_directory_settings(&ctx.db)
                    .await
                    .map_err(ServiceError::internal)?;
                settings.enabled && settings.shared
            };
            if !published {
                return Ok(CtiContacts {
                    available: false,
                    items: Vec::new(),
                    next_after: None,
                });
            }
            contacts::list_page(state, ctx, contacts_level, search, page).await?
        }
        ContactSource::Personal => {
            personal_contacts::list_page(state, ctx, user_id, search, page).await?
        }
    };
    Ok(CtiContacts {
        available: true,
        items: found.items,
        next_after: found.next_after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn topics_have_wire_names() {
        assert_eq!(Topic::Calls.as_str(), "calls");
        assert_eq!(Topic::Extension.as_str(), "extension");
        assert_eq!(Topic::Presence.as_str(), "presence");
    }

    #[test]
    fn period_and_source_parse_only_known_values() {
        assert_eq!(Period::parse("7d"), Some(Period::Days7));
        assert_eq!(Period::parse("30d"), Some(Period::Days30));
        assert_eq!(Period::parse("90d"), Some(Period::Days90));
        assert_eq!(Period::parse("all"), Some(Period::All));
        assert_eq!(Period::parse(""), None);
        assert_eq!(Period::parse("1y"), None);
        assert_eq!(ContactSource::parse("shared"), Some(ContactSource::Shared));
        assert_eq!(
            ContactSource::parse("personal"),
            Some(ContactSource::Personal)
        );
        assert_eq!(ContactSource::parse("Shared"), None);
        assert_eq!(ContactSource::parse(""), None);
    }

    fn invalid_to(raw: &str) -> bool {
        matches!(
            dialable(raw),
            Err(ServiceError::Invalid { field: "to", .. })
        )
    }

    #[test]
    fn dialable_cleans_and_validates() {
        assert_eq!(dialable(" 06 1234-5678 ").unwrap(), "0612345678");
        assert_eq!(dialable("(+39) 06.12/34").unwrap(), "+39061234");
        assert_eq!(dialable("*76#").unwrap(), "*76#");
        assert_eq!(dialable(&"1".repeat(32)).unwrap(), "1".repeat(32));
        assert!(invalid_to(&"1".repeat(33)));
        assert!(invalid_to("12ab"));
        assert!(invalid_to(""));
        assert!(invalid_to("   "));
        assert!(invalid_to("+"));
        assert!(invalid_to("06+12"));
    }

    /// Spec 12 §15.4: il browser pulisce i numeri con la stessa funzione
    /// del server; le due strade concordano e il risultato è componibile.
    #[test]
    fn dialable_same_as_ui() {
        let long = "1".repeat(32);
        let too_long = "1".repeat(33);
        for raw in [
            " 06 1234-5678 ",
            "06.12/34",
            "(+39) 06 1234",
            "+39 333 1234567",
            "*76",
            "*76#",
            long.as_str(),
            too_long.as_str(),
            "12ab",
            "",
            "   ",
            "+",
            "06+12",
        ] {
            let server = dialable(raw).ok();
            let ui = yggdrasil_ui::cti::dialable(raw);
            assert_eq!(server, ui, "{raw:?}");
            if let Some(number) = &ui {
                assert!(call_control::valid_target(number), "{raw:?}");
            } else {
                assert!(invalid_to(raw), "{raw:?}");
            }
        }
    }

    #[test]
    fn valid_id_bounds() {
        assert!(valid_id(&"a".repeat(64)));
        assert!(!valid_id(&"a".repeat(65)));
        assert!(valid_id("1795506737.1"));
        assert!(valid_id("ygg-c2c_0001"));
        assert!(!valid_id("../x"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(""));
        assert!(!valid_id("è"));
    }

    /// Dopo un trasferimento l'altra parte è chi è davvero in linea, non chi
    /// è uscito trasferendo (spec §8.5): 212 chiama 213 e trasferisce 213 a
    /// 214, come nella prova f4m.
    #[test]
    fn sides_after_transfer_show_who_is_on_the_line() {
        let extension = |n: &str| json!({"kind": "extension", "number": n});
        let other = |call: &Value, own: &str| sides(call, own).1.number;
        let plain = json!({
            "caller": extension("212"),
            "callee": extension("213"),
            "answered_by": "213",
        });
        assert_eq!(sides(&plain, "212").0, CtiDirection::Out);
        assert_eq!(other(&plain, "212").as_deref(), Some("213"));
        assert_eq!(sides(&plain, "213").0, CtiDirection::In);
        assert_eq!(other(&plain, "213").as_deref(), Some("212"));

        let mut handed = plain.clone();
        handed["transferred_out"] = json!(["212"]);
        handed["transferred_in"] = json!(["214"]);
        // Chi era chiamato vede la destinazione del trasferimento.
        let (direction, party) = sides(&handed, "213");
        assert_eq!(direction, CtiDirection::In);
        assert_eq!(party.kind, "extension");
        assert_eq!(party.number.as_deref(), Some("214"));
        // La destinazione vede chi le è stato passato, non chi ha trasferito.
        assert_eq!(sides(&handed, "214").0, CtiDirection::In);
        assert_eq!(other(&handed, "214").as_deref(), Some("213"));

        // 214 la passa a sua volta a 215: 213 vede 215, 215 vede 213.
        let mut again = handed.clone();
        again["transferred_out"] = json!(["212", "214"]);
        again["transferred_in"] = json!(["215"]);
        assert_eq!(other(&again, "213").as_deref(), Some("215"));
        assert_eq!(other(&again, "215").as_deref(), Some("213"));

        // Chi è chiamato trasferisce chi chiama: chi chiama vede la
        // destinazione e resta in uscita.
        let mut back = plain.clone();
        back["transferred_out"] = json!(["213"]);
        back["transferred_in"] = json!(["214"]);
        assert_eq!(sides(&back, "212").0, CtiDirection::Out);
        assert_eq!(other(&back, "212").as_deref(), Some("214"));
        assert_eq!(other(&back, "214").as_deref(), Some("212"));

        // Un chiamante esterno trasferito resta l'altra parte per chi riceve.
        let mut external = handed.clone();
        external["caller"] = json!({"kind": "external", "number": "0612345678"});
        external["transferred_out"] = json!(["213"]);
        let party = sides(&external, "214").1;
        assert_eq!(party.kind, "external");
        assert_eq!(party.number.as_deref(), Some("0612345678"));
    }

    fn call_data(caller: &str, callee: &str, answered_by: Option<&str>) -> Value {
        json!({"call": {
            "id": "c1",
            "caller": {"kind": "extension", "number": caller},
            "callee": {"kind": "extension", "number": callee},
            "answered_by": answered_by,
        }})
    }

    #[test]
    fn topic_of_rules() {
        let calls = Some(Topic::Calls);
        // Proprio come chi chiama, come chiamato e come chi risponde.
        assert_eq!(
            topic_of(
                "call.ringing",
                &call_data("101", "102", None),
                "101",
                false,
                false
            ),
            calls
        );
        assert_eq!(
            topic_of(
                "call.ringing",
                &call_data("102", "101", None),
                "101",
                false,
                false
            ),
            calls
        );
        let by = json!({"call": {"id": "c1", "caller": {"kind": "external", "number": "0612"},
            "callee": {"kind": "tenant_number", "number": "600"}, "answered_by": "101"}});
        assert_eq!(topic_of("call.answered", &by, "101", false, false), calls);
        // Messa in attesa dal proprio interno.
        assert_eq!(
            topic_of(
                "call.held",
                &call_data("102", "103", None),
                "101",
                false,
                true
            ),
            calls
        );
        // Chiamata fra altri.
        assert_eq!(
            topic_of(
                "call.ringing",
                &call_data("102", "103", None),
                "101",
                false,
                false
            ),
            None
        );
        // Un interno esterno con lo stesso numero non è il proprio.
        let external = json!({"call": {"caller": {"kind": "external", "number": "101"},
            "callee": {"kind": "extension", "number": "102"}}});
        assert_eq!(
            topic_of("call.ringing", &external, "101", false, false),
            None
        );
        // Stato e presenza: solo il proprio interno.
        let own = json!({"extension": "101"});
        let other = json!({"extension": "102"});
        assert_eq!(
            topic_of("extension.state", &own, "101", false, false),
            Some(Topic::Extension)
        );
        assert_eq!(
            topic_of("extension.state", &other, "101", false, false),
            None
        );
        assert_eq!(
            topic_of("presence.changed", &own, "101", false, false),
            Some(Topic::Presence)
        );
        assert_eq!(
            topic_of("presence.changed", &other, "101", false, false),
            None
        );
        // Altro.
        assert_eq!(
            topic_of("credential.changed", &own, "101", false, false),
            None
        );
        assert_eq!(topic_of("boh", &own, "101", true, true), None);
    }

    /// Review Focus 3: dopo un trasferimento l'interno non è più una parte,
    /// ma finché la chiamata è fra quelle avvisate arrivano anche i passaggi
    /// successivi e il `call.ended`.
    #[test]
    fn topic_follows_known_call_until_ended() {
        let moved = call_data("102", "103", Some("103"));
        assert_eq!(
            topic_of("call.transferred", &moved, "101", false, false),
            None
        );
        for kind in ["call.transferred", "call.answered", "call.ended"] {
            assert_eq!(
                topic_of(kind, &moved, "101", true, false),
                Some(Topic::Calls),
                "{kind}"
            );
        }
    }

    #[test]
    fn history_from_rules() {
        let now = DateTime::from_millis(1_000 * DAY_MS);
        let ms = |days: i64| DateTime::from_millis(now.timestamp_millis() - days * DAY_MS);
        // Senza legame: adesso meno il periodo.
        assert_eq!(history_from(Period::Days7, None, now), Some(ms(7)));
        assert_eq!(history_from(Period::Days30, None, now), Some(ms(30)));
        assert_eq!(history_from(Period::Days90, None, now), Some(ms(90)));
        // Legame dentro il periodo: parte dal legame.
        assert_eq!(history_from(Period::Days30, Some(ms(3)), now), Some(ms(3)));
        // Legame prima del periodo: vale il periodo.
        assert_eq!(history_from(Period::Days7, Some(ms(40)), now), Some(ms(7)));
        // Tutto: dal legame, o dall'inizio.
        assert_eq!(history_from(Period::All, Some(ms(40)), now), Some(ms(40)));
        assert_eq!(history_from(Period::All, None, now), None);
    }
}
