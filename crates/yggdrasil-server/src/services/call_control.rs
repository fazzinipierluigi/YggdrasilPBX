//! Comandi sulle chiamate (Fase 4, pezzo 5, spec §7.2, §8 e §9): click-to-call,
//! riaggancio, attesa e ripresa, trasferimento cieco e assistito, elenco e
//! dettaglio delle chiamate controllabili. Gli handler della v1 sono sottili
//! sopra queste funzioni; l'esecuzione è della sessione di `yggdrasil-calls`
//! ([`crate::calls`]), raggiunta con la coda [`CallControlLink`].
//!
//! Regole:
//! - **Ambito** ([`CallScope`], [`scope_of`]): `All` per la sessione e le
//!   applicazioni col livello della rotta; `Only(interno)` per un token
//!   personale (pezzo 10, il proprio interno) e per il pezzo 11.
//! - **Interno per conto di cui si agisce** ([`effective_extension`]):
//!   - con `All`, il corpo lo indica: obbligatorio per click-to-call, attesa,
//!     ripresa e trasferimento (422 su `extension` se manca); il riaggancio,
//!     il completamento e l'annullamento non hanno corpo e passano `None`
//!     (il riaggancio passa sempre, completamento e annullamento agiscono per
//!     chi ha aperto la consultazione);
//!   - con `Only(n)` vale sempre `n`, anche per riaggancio, completamento e
//!     annullamento: un `extension` diverso è 403 `extension_not_allowed`, e
//!     la sessione rifiuta con `not_a_party` se `n` non è una parte (per il
//!     riaggancio diventa 404: la chiamata non è fra quelle di `n`).
//! - **Validazione** prima di ogni invio: `to` con [`valid_target`]
//!   (`^\+?[0-9*#]{1,32}$`), l'interno del click-to-call e di chi
//!   trasferisce con i context del §6.2 (numero identificatore di sole
//!   cifre, non postazione, endpoint non chiuso), l'interno degli altri
//!   comandi esistente nel tenant.
//! - **Esito**: coda assente o risposta oltre [`REPLY_TIMEOUT`] → 503
//!   `call_control_unavailable`; `id` non registrato → 409
//!   `call_not_controllable` se l'istantanea degli eventi del tenant lo
//!   conosce, altrimenti 404; gli altri rifiuti con i `code` della spec
//!   §9.5.
//! - **Limiti del click-to-call** ([`PendingClickToCalls`]): uno in corso di
//!   avvio per interno, dieci per tenant, finché la destinazione non
//!   risponde o la chiamata non finisce.
//! - **Audit** (§9.6): ogni comando riuscito scrive `calls.*` con l'attore,
//!   l'`id` della chiamata, l'interno e il modo del trasferimento; mai `to`.
//!   Una risposta arrivata dopo il 503 scrive la voce lo stesso.
//!
//! Log: solo `id`, slug, interni e codici; mai `to` né CallerID.

use super::ServiceError;
use super::audit;
use super::page::{Page, PageRequest};
use crate::api_v1::V1Caller;
use crate::calls::{
    CallControlLink, CallHandle, CallOrigin, CallRegistry, Command, CommandError, ControlMessage,
    ControlRequest, ControlState, OriginateRequest, REPLY_TIMEOUT, REQUEST_TTL, TransferMode,
};
use crate::tenant::{AppState, TenantContext};
use axum::http::StatusCode;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::cdr::number::{mask_number, normalize};
use yggdrasil_telephony::extension::{find_extension, is_numeric_number};
use yggdrasil_telephony::sip_tls::Encryption;
use yggdrasil_telephony::validation::validate_identifier;

/// Lunghezza massima di `to` senza il `+` iniziale.
pub const MAX_TARGET_DIGITS: usize = 32;
/// Click-to-call in corso di avvio per interno (spec §7.2).
pub const PENDING_PER_EXTENSION: usize = 1;
/// Click-to-call in corso di avvio per tenant (spec §7.2).
pub const PENDING_PER_TENANT: usize = 10;

/// Su quali interni può agire chi chiama (spec §9.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallScope {
    /// Tutti gli interni del tenant.
    All,
    /// Solo l'interno indicato (token personale, Web CTI).
    Only(String),
}

/// Perché un chiamante non ha l'ambito che serve (spec Fase 4, pezzo 10,
/// §10): le rotte lo traducono con `From<ScopeDenied> for ApiError`. Lo usa
/// anche `services::presence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeDenied {
    /// Manca il permesso: 403 `forbidden`.
    Forbidden,
    /// Un token personale senza interno legato: 403 `extension_required`.
    ExtensionRequired,
}

/// Ambito di un chiamante della v1 su una rotta che chiede `CallControl:
/// needed` (pezzo 10, spec §10.1). Sessione e applicazione: `All` col
/// livello, altrimenti `Forbidden`. Token personale: `Forbidden` sotto il
/// livello effettivo, `ExtensionRequired` senza interno legato all'utente,
/// altrimenti `Only` sul proprio interno (comandi, elenco e dettaglio). Un
/// token personale con `WebCti: Scrittura` ha lo stesso ambito a ogni
/// livello della rotta anche senza `CallControl` (pezzo 11, spec §15).
pub fn scope_of(caller: &V1Caller, needed: Level) -> Result<CallScope, ScopeDenied> {
    let web_cti =
        matches!(caller, V1Caller::Personal(_)) && caller.permits(Module::WebCti, Level::Scrittura);
    if !caller.permits(Module::CallControl, needed) && !web_cti {
        return Err(ScopeDenied::Forbidden);
    }
    match caller {
        V1Caller::Personal(personal) => personal
            .extension
            .clone()
            .map(CallScope::Only)
            .ok_or(ScopeDenied::ExtensionRequired),
        V1Caller::Session { .. } | V1Caller::Application(_) => Ok(CallScope::All),
    }
}

/// `to` è un numero componibile: `^\+?[0-9*#]{1,32}$` (spec §7.2). È la
/// prima difesa: il valore finisce in `Local/{to}@…`.
pub fn valid_target(to: &str) -> bool {
    let digits = to.strip_prefix('+').unwrap_or(to);
    (1..=MAX_TARGET_DIGITS).contains(&digits.len())
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'*' || b == b'#')
}

/// Consultazione in corso, vista dalla v1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsultationView {
    /// Destinazione, mascherata se esterna e i numeri non sono visibili.
    pub to: String,
    pub answered: bool,
}

/// Una chiamata controllabile (spec §9.4).
#[derive(Debug, Clone, PartialEq)]
pub struct ControlledCallView {
    pub id: String,
    pub origin: CallOrigin,
    pub state: ControlState,
    pub held_by: Option<String>,
    /// Solo in `consulting`.
    pub consultation: Option<ConsultationView>,
    /// La chiamata come la vede l'istantanea degli eventi (vista piena o
    /// mascherata); `None` se l'istantanea non la conosce ancora.
    pub call: Option<Value>,
}

/// Click-to-call in corso di avvio, per i limiti del §7.2. Una voce nasce
/// prima dell'invio (così due richieste insieme non passano entrambe) e
/// prende l'`id` alla risposta; si toglie quando la chiamata non è più nel
/// registro o la destinazione ha risposto, o subito se l'avvio fallisce.
#[derive(Clone, Default)]
pub struct PendingClickToCalls(Arc<Mutex<PendingState>>);

#[derive(Default)]
struct PendingState {
    next: u64,
    entries: Vec<PendingEntry>,
}

struct PendingEntry {
    key: u64,
    tenant: String,
    extension: String,
    /// `None` finché la sessione non ha risposto.
    id: Option<String>,
}

impl PendingClickToCalls {
    fn lock(&self) -> std::sync::MutexGuard<'_, PendingState> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Riserva un posto per un click-to-call di `extension`, o il rifiuto.
    fn reserve(
        &self,
        registry: &CallRegistry,
        tenant: &str,
        extension: &str,
    ) -> Result<u64, ServiceError> {
        let mut state = self.lock();
        state.entries.retain(|entry| match &entry.id {
            None => true,
            Some(id) => registry
                .find(&entry.tenant, id)
                .is_some_and(|call| !call.answered),
        });
        let own = state
            .entries
            .iter()
            .filter(|entry| entry.tenant == tenant && entry.extension == extension)
            .count();
        if own >= PENDING_PER_EXTENSION {
            return Err(refused(CommandRefusal::ClickToCallPending));
        }
        // Anche i click-to-call registrati che questo processo non ha
        // avviato (per esempio dopo una riconnessione).
        let mut ids: Vec<&str> = state
            .entries
            .iter()
            .filter(|entry| entry.tenant == tenant)
            .map(|entry| entry.id.as_deref().unwrap_or(""))
            .collect();
        let registered = registry.calls_of(tenant);
        for call in &registered {
            if call.origin == CallOrigin::ClickToCall
                && !call.answered
                && !ids.contains(&call.linkedid.as_str())
            {
                ids.push(&call.linkedid);
            }
        }
        if ids.len() >= PENDING_PER_TENANT {
            return Err(refused(CommandRefusal::TooManyPending));
        }
        state.next += 1;
        let key = state.next;
        state.entries.push(PendingEntry {
            key,
            tenant: tenant.to_string(),
            extension: extension.to_string(),
            id: None,
        });
        Ok(key)
    }

    fn confirm(&self, key: u64, id: &str) {
        if let Some(entry) = self.lock().entries.iter_mut().find(|e| e.key == key) {
            entry.id = Some(id.to_string());
        }
    }

    fn release(&self, key: u64) {
        self.lock().entries.retain(|entry| entry.key != key);
    }
}

/// Rifiuti del servizio che non vengono dalla sessione.
#[derive(Debug, Clone, Copy)]
enum CommandRefusal {
    ExtensionNotAllowed,
    NotControllable,
    ClickToCallPending,
    TooManyPending,
}

fn refused(refusal: CommandRefusal) -> ServiceError {
    let (status, code, message) = match refusal {
        CommandRefusal::ExtensionNotAllowed => (
            StatusCode::FORBIDDEN,
            "extension_not_allowed",
            "Puoi agire solo per il tuo interno.",
        ),
        CommandRefusal::NotControllable => (
            StatusCode::CONFLICT,
            "call_not_controllable",
            "La chiamata non passa dal server: non si può comandare.",
        ),
        CommandRefusal::ClickToCallPending => (
            StatusCode::CONFLICT,
            "click_to_call_pending",
            "L'interno ha già un click-to-call in corso di avvio.",
        ),
        CommandRefusal::TooManyPending => (
            StatusCode::CONFLICT,
            "too_many_pending",
            "Troppi click-to-call in corso di avvio nel tenant: riprova fra poco.",
        ),
    };
    ServiceError::CallRefused {
        status,
        code,
        message: message.to_string(),
    }
}

/// Il rifiuto della sessione (o del dispatcher) come errore del servizio.
fn command_error(error: CommandError) -> ServiceError {
    let message = match error {
        CommandError::NotFound => return ServiceError::NotFound,
        CommandError::NotAnswered => "La chiamata non ha ancora risposto.",
        CommandError::NotAParty => "L'interno non è una parte della chiamata.",
        CommandError::AlreadyHeld => "La chiamata è già in attesa dall'altra parte.",
        CommandError::NotHeld => "La chiamata non è in attesa.",
        CommandError::TransferInProgress => "Un trasferimento è già in corso.",
        CommandError::NoTransfer => "Nessun trasferimento in corso.",
        CommandError::Unavailable => {
            "Il controllo delle chiamate non è disponibile: riprova fra poco."
        }
    };
    let status = if error == CommandError::Unavailable {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::CONFLICT
    };
    ServiceError::CallRefused {
        status,
        code: error.code(),
        message: message.to_string(),
    }
}

fn unavailable() -> ServiceError {
    command_error(CommandError::Unavailable)
}

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

/// Interno per conto di cui si agisce (vedi il commento del modulo):
/// `required` per click-to-call, attesa, ripresa e trasferimento.
pub fn effective_extension(
    scope: &CallScope,
    extension: Option<&str>,
    required: bool,
) -> Result<Option<String>, ServiceError> {
    match (scope, extension) {
        (CallScope::Only(own), Some(given)) if given != own => {
            Err(refused(CommandRefusal::ExtensionNotAllowed))
        }
        (CallScope::Only(own), _) => Ok(Some(own.clone())),
        (CallScope::All, Some(given)) => Ok(Some(given.to_string())),
        (CallScope::All, None) if required => Err(invalid("extension", "Indica l'interno.")),
        (CallScope::All, None) => Ok(None),
    }
}

/// Messaggio del 422 su `extension` di un click-to-call.
const NOT_USABLE_C2C: &str = "L'interno non esiste o non può avviare un click-to-call.";
/// Messaggio del 422 su `extension` di un trasferimento.
const NOT_USABLE_TRANSFER: &str = "L'interno non esiste o non può trasferire una chiamata.";

/// L'interno del click-to-call, o di chi trasferisce, ha i context dei
/// comandi (§6.2): numero identificatore di sole cifre (le parti di una
/// chiamata lo sono sempre), non postazione, endpoint non chiuso.
/// Altrimenti 422 su `extension` con `message`.
async fn check_caller_extension(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    message: &str,
) -> Result<(), ServiceError> {
    if validate_identifier(number).is_err() || !is_numeric_number(number) {
        return Err(invalid("extension", message));
    }
    let Some(extension) = find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
    else {
        return Err(invalid("extension", message));
    };
    if extension.hot_desk || !is_numeric_number(&extension.number) {
        return Err(invalid("extension", message));
    }
    if extension.encryption == Encryption::Obbligatoria
        && !super::extensions::tls_available(state).await?
    {
        return Err(invalid("extension", message));
    }
    Ok(())
}

/// L'interno di un comando esiste nel tenant.
async fn check_command_extension(tenant: &TenantContext, number: &str) -> Result<(), ServiceError> {
    const UNKNOWN: &str = "L'interno non esiste.";
    if validate_identifier(number).is_err() {
        return Err(invalid("extension", UNKNOWN));
    }
    find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .map(|_| ())
        .ok_or_else(|| invalid("extension", UNKNOWN))
}

fn link(state: &AppState) -> Result<CallControlLink, ServiceError> {
    state.services.call_control().ok_or_else(unavailable)
}

/// Le chiamate aperte dell'istantanea degli eventi del tenant: (`full`,
/// `masked`).
fn snapshot_calls(state: &AppState, tenant: &str) -> Vec<(Value, Value)> {
    state.services.events().snapshot(tenant).calls
}

fn snapshot_call<'a>(calls: &'a [(Value, Value)], id: &str) -> Option<&'a (Value, Value)> {
    calls
        .iter()
        .find(|(full, _)| full.get("id").and_then(Value::as_str) == Some(id))
}

/// La chiamata registrata del tenant, o il rifiuto: 409
/// `call_not_controllable` se l'istantanea degli eventi la conosce, 404
/// altrimenti. Con `Only(n)` il 409 vale solo per le chiamate di cui `n` è
/// parte nell'istantanea: le altre sono 404, la loro esistenza non trapela.
fn registered(
    state: &AppState,
    tenant: &str,
    scope: &CallScope,
    id: &str,
) -> Result<CallHandle, ServiceError> {
    if let Some(call) = state.services.calls().find(tenant, id) {
        return Ok(call);
    }
    let snapshot = snapshot_calls(state, tenant);
    let visible = snapshot_call(&snapshot, id).is_some_and(|(full, _)| match scope {
        CallScope::All => true,
        CallScope::Only(own) => in_snapshot(full, own),
    });
    if visible {
        Err(refused(CommandRefusal::NotControllable))
    } else {
        Err(ServiceError::NotFound)
    }
}

/// `extension` è una parte della chiamata secondo l'istantanea degli eventi
/// (chi chiama, chi è chiamato, chi ha risposto, chi l'ha ricevuta da un
/// trasferimento: `transferred_in`) o l'ha messa in attesa (`held_by` del
/// registro). Chi l'ha lasciata trasferendola (`transferred_out`) non lo è
/// più, anche se il registro conserva ancora il suo `held_by` (per esempio
/// un trasferimento con consultazione completato con l'originale in attesa).
fn is_party(handle: &CallHandle, full: Option<&Value>, extension: &str) -> bool {
    let transferred_out = full
        .and_then(|call| call.get("transferred_out"))
        .and_then(Value::as_array)
        .is_some_and(|out| out.iter().any(|n| n.as_str() == Some(extension)));
    if transferred_out {
        return false;
    }
    handle.held_by.as_deref() == Some(extension)
        || full.is_some_and(|call| in_snapshot(call, extension))
}

/// `extension` è chi chiama, chi è chiamato o chi ha risposto nella vista
/// `call` dell'istantanea degli eventi (solo la visibilità: chi ha messo in
/// attesa lo dice il registro dei comandi, non questa vista), oppure ha
/// ricevuto la chiamata da un trasferimento (`transferred_in`); in ogni caso
/// non l'ha lasciata trasferendola (`transferred_out`). Dopo un
/// trasferimento chi chiama e chi è chiamato restano quelli dello storico.
pub(crate) fn in_snapshot(call: &Value, extension: &str) -> bool {
    let is_extension = |party: &Value| {
        party.get("kind").and_then(Value::as_str) == Some("extension")
            && party.get("number").and_then(Value::as_str) == Some(extension)
    };
    let transferred_out = call
        .get("transferred_out")
        .and_then(Value::as_array)
        .is_some_and(|out| out.iter().any(|n| n.as_str() == Some(extension)));
    if transferred_out {
        return false;
    }
    let transferred_in = call
        .get("transferred_in")
        .and_then(Value::as_array)
        .is_some_and(|joined| joined.iter().any(|n| n.as_str() == Some(extension)));
    transferred_in
        || call.get("caller").is_some_and(is_extension)
        || call.get("callee").is_some_and(is_extension)
        || call.get("answered_by").and_then(Value::as_str) == Some(extension)
}

/// Censura dei numeri delle viste, come nello storico (spec §9.4): senza
/// `PersonalData: Lettura` un numero che non è un interno del tenant è
/// mascherato. Il Paese predefinito si legge una volta sola.
struct Censor {
    /// `None`: i numeri sono visibili.
    country: Option<String>,
}

impl Censor {
    async fn new(
        state: &AppState,
        tenant: &TenantContext,
        numbers_visible: bool,
    ) -> Result<Self, ServiceError> {
        let country = if numbers_visible {
            None
        } else {
            Some(
                super::cdr::settings_get(state, tenant)
                    .await?
                    .default_country,
            )
        };
        Ok(Self { country })
    }

    fn numbers_visible(&self) -> bool {
        self.country.is_none()
    }

    /// `to` in chiaro se i numeri sono visibili o se è un interno del
    /// tenant; altrimenti mascherato come nello storico.
    async fn shown(&self, tenant: &TenantContext, to: String) -> Result<String, ServiceError> {
        let Some(country) = &self.country else {
            return Ok(to);
        };
        let extension = validate_identifier(&to).is_ok()
            && find_extension(&tenant.db, &to)
                .await
                .map_err(ServiceError::internal)?
                .is_some();
        if extension {
            Ok(to)
        } else {
            Ok(mask_number(&normalize(&to, country)))
        }
    }
}

/// La chiamata come la vede chi chiama.
async fn view(
    tenant: &TenantContext,
    handle: CallHandle,
    snapshot: &[(Value, Value)],
    censor: &Censor,
) -> Result<ControlledCallView, ServiceError> {
    let call = snapshot_call(snapshot, &handle.linkedid).map(|(full, masked)| {
        if censor.numbers_visible() {
            full.clone()
        } else {
            masked.clone()
        }
    });
    let consultation = match handle.consultation {
        Some((to, answered)) if handle.state == ControlState::Consulting => {
            let to = censor.shown(tenant, to).await?;
            Some(ConsultationView { to, answered })
        }
        _ => None,
    };
    Ok(ControlledCallView {
        id: handle.linkedid,
        origin: handle.origin,
        state: handle.state,
        held_by: handle.held_by,
        consultation,
        call,
    })
}

/// Voce d'audit di un comando riuscito: `id`, interno e modo; mai `to`.
async fn record(
    tenant: &TenantContext,
    actor: &str,
    action: &str,
    id: &str,
    extension: Option<&str>,
    mode: Option<TransferMode>,
    late: bool,
) {
    let mut subject = format!("{id} interno {}", extension.unwrap_or("-"));
    if let Some(mode) = mode {
        subject.push_str(&format!(" modo {}", mode.as_str()));
    }
    if late {
        subject.push_str(" (risposta dopo il 503)");
    }
    if let Err(error) = audit::record(&tenant.db, actor, action, &subject).await {
        tracing::warn!(
            "audit del tenant non scritto ({action}, chiamata {id}, attore {actor}): {error:?}"
        );
    }
}

/// Aspetta la risposta della sessione al più [`REPLY_TIMEOUT`]. Oltre,
/// `Err(None)`: il ricevitore resta a chi chiama per la risposta tardiva.
async fn reply_within<T>(
    reply: &mut oneshot::Receiver<Result<T, CommandError>>,
) -> Result<T, Option<CommandError>> {
    match tokio::time::timeout(REPLY_TIMEOUT, reply).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(error))) => Err(Some(error)),
        Ok(Err(_)) => Err(Some(CommandError::Unavailable)),
        Err(_) => Err(None),
    }
}

/// Click-to-call dell'interno `extension` verso `to` (spec §7): 202 con la
/// chiamata appena registrata.
pub async fn click_to_call(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    extension: Option<&str>,
    to: &str,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let extension = effective_extension(scope, extension, true)?.unwrap_or_default();
    if !valid_target(to) {
        return Err(invalid(
            "to",
            "Il numero può avere solo cifre, «*» e «#» (al più 32), con un «+» iniziale.",
        ));
    }
    check_caller_extension(state, tenant, &extension, NOT_USABLE_C2C).await?;
    let link = link(state)?;
    let slug = tenant.slug.as_str();
    let pending = state.services.click_to_calls();
    let key = pending.reserve(state.services.calls(), slug, &extension)?;
    let (reply, mut receiver) = oneshot::channel();
    let request = OriginateRequest {
        tenant: slug.to_string(),
        extension: extension.clone(),
        to: to.to_string(),
        deadline: tokio::time::Instant::now() + REQUEST_TTL,
        reply,
    };
    if let Err(error) = link.send(ControlMessage::Originate(request)) {
        pending.release(key);
        return Err(command_error(error));
    }
    let id = match reply_within(&mut receiver).await {
        Ok(id) => id,
        Err(Some(error)) => {
            pending.release(key);
            return Err(command_error(error));
        }
        Err(None) => {
            tracing::info!(
                "comandi: click-to-call dell'interno {extension} senza risposta in tempo"
            );
            let (tenant, actor, pending) = (tenant.clone(), actor.to_string(), pending.clone());
            tokio::spawn(async move {
                match receiver.await {
                    Ok(Ok(id)) => {
                        pending.confirm(key, &id);
                        record(
                            &tenant,
                            &actor,
                            audit::CALLS_CLICK_TO_CALL,
                            &id,
                            Some(&extension),
                            None,
                            true,
                        )
                        .await;
                    }
                    _ => pending.release(key),
                }
            });
            return Err(unavailable());
        }
    };
    pending.confirm(key, &id);
    record(
        tenant,
        actor,
        audit::CALLS_CLICK_TO_CALL,
        &id,
        Some(&extension),
        None,
        false,
    )
    .await;
    let handle = state
        .services
        .calls()
        .find(slug, &id)
        .unwrap_or_else(|| CallHandle {
            tenant: slug.to_string(),
            linkedid: id.clone(),
            bridge_id: String::new(),
            caller_channel: id.clone(),
            leg_channel: String::new(),
            answered: false,
            origin: CallOrigin::ClickToCall,
            state: ControlState::Ringing,
            held_by: None,
            consultation: None,
        });
    let snapshot = snapshot_calls(state, slug);
    let censor = Censor::new(state, tenant, numbers_visible).await?;
    view(tenant, handle, &snapshot, &censor).await
}

/// Un comando su una chiamata registrata.
struct Request<'a> {
    id: &'a str,
    command: Command,
    action: &'static str,
    /// L'interno è obbligatorio con l'ambito `All`.
    requires_extension: bool,
}

async fn run_command(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    extension: Option<&str>,
    request: Request<'_>,
    numbers_visible: bool,
) -> Result<Option<ControlledCallView>, ServiceError> {
    let Request {
        id,
        command,
        action,
        requires_extension,
    } = request;
    let extension = effective_extension(scope, extension, requires_extension)?;
    let mode = match &command {
        Command::Transfer { to, mode } => {
            if !valid_target(to) {
                return Err(invalid(
                    "to",
                    "Il numero può avere solo cifre, «*» e «#» (al più 32), con un «+» iniziale.",
                ));
            }
            Some(*mode)
        }
        _ => None,
    };
    // Chi trasferisce apre una consultazione nel context dei comandi del
    // suo interno: le stesse regole del click-to-call.
    match (extension.as_deref(), mode) {
        (Some(number), Some(_)) => {
            check_caller_extension(state, tenant, number, NOT_USABLE_TRANSFER).await?;
        }
        (Some(number), None) => check_command_extension(tenant, number).await?,
        (None, _) => {}
    }
    let link = link(state)?;
    let slug = tenant.slug.as_str();
    let before = registered(state, slug, scope, id)?;
    let hangup = command == Command::Hangup;
    // Completamento e annullamento agiscono per chi ha aperto la
    // consultazione: è l'interno che va nell'audit.
    let audited = match command {
        Command::Complete | Command::Cancel => before.held_by.clone().or(extension.clone()),
        _ => extension.clone(),
    };
    let (reply, mut receiver) = oneshot::channel();
    link.send(ControlMessage::Command(ControlRequest {
        tenant: slug.to_string(),
        call_id: id.to_string(),
        extension: extension.clone(),
        command,
        deadline: tokio::time::Instant::now() + REQUEST_TTL,
        reply,
    }))
    .map_err(command_error)?;
    match reply_within(&mut receiver).await {
        Ok(()) => {}
        Err(Some(CommandError::NotAParty)) if hangup && matches!(scope, CallScope::Only(_)) => {
            return Err(ServiceError::NotFound);
        }
        Err(Some(error)) => return Err(command_error(error)),
        Err(None) => {
            tracing::info!("comandi: {action} su {id} senza risposta in tempo");
            let (tenant, actor, id) = (tenant.clone(), actor.to_string(), id.to_string());
            tokio::spawn(async move {
                if let Ok(Ok(())) = receiver.await {
                    record(&tenant, &actor, action, &id, audited.as_deref(), mode, true).await;
                }
            });
            return Err(unavailable());
        }
    }
    record(tenant, actor, action, id, audited.as_deref(), mode, false).await;
    if hangup {
        return Ok(None);
    }
    let handle = state.services.calls().find(slug, id).unwrap_or(before);
    let snapshot = snapshot_calls(state, slug);
    let censor = Censor::new(state, tenant, numbers_visible).await?;
    view(tenant, handle, &snapshot, &censor).await.map(Some)
}

/// Riaggancio (spec §8.1): chiude la chiamata intera.
pub async fn hangup(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    id: &str,
) -> Result<(), ServiceError> {
    let request = Request {
        id,
        command: Command::Hangup,
        action: audit::CALLS_HANGUP,
        requires_extension: false,
    };
    run_command(state, tenant, actor, scope, None, request, false)
        .await
        .map(|_| ())
}

/// Il risultato di un comando che non chiude la chiamata.
fn after(view: Option<ControlledCallView>) -> Result<ControlledCallView, ServiceError> {
    view.ok_or_else(|| ServiceError::internal("vista assente dopo un comando"))
}

/// Attesa per conto di `extension` (spec §8.2).
pub async fn hold(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    extension: Option<&str>,
    id: &str,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let request = Request {
        id,
        command: Command::Hold,
        action: audit::CALLS_HOLD,
        requires_extension: true,
    };
    after(
        run_command(
            state,
            tenant,
            actor,
            scope,
            extension,
            request,
            numbers_visible,
        )
        .await?,
    )
}

/// Ripresa per conto di `extension` (spec §8.2).
pub async fn resume(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    extension: Option<&str>,
    id: &str,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let request = Request {
        id,
        command: Command::Resume,
        action: audit::CALLS_RESUME,
        requires_extension: true,
    };
    after(
        run_command(
            state,
            tenant,
            actor,
            scope,
            extension,
            request,
            numbers_visible,
        )
        .await?,
    )
}

/// Trasferimento cieco o assistito per conto di `extension` verso `to`
/// (spec §8.3 e §8.4).
#[allow(clippy::too_many_arguments)]
pub async fn transfer(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    extension: Option<&str>,
    id: &str,
    to: &str,
    mode: TransferMode,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let request = Request {
        id,
        command: Command::Transfer {
            to: to.to_string(),
            mode,
        },
        action: audit::CALLS_TRANSFER,
        requires_extension: true,
    };
    after(
        run_command(
            state,
            tenant,
            actor,
            scope,
            extension,
            request,
            numbers_visible,
        )
        .await?,
    )
}

/// Completamento del trasferimento assistito (spec §8.4), per conto di chi
/// ha aperto la consultazione.
pub async fn complete(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    id: &str,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let request = Request {
        id,
        command: Command::Complete,
        action: audit::CALLS_TRANSFER_COMPLETE,
        requires_extension: false,
    };
    after(run_command(state, tenant, actor, scope, None, request, numbers_visible).await?)
}

/// Annullamento del trasferimento assistito (spec §8.4), per conto di chi
/// ha aperto la consultazione.
pub async fn cancel(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    scope: &CallScope,
    id: &str,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let request = Request {
        id,
        command: Command::Cancel,
        action: audit::CALLS_TRANSFER_CANCEL,
        requires_extension: false,
    };
    after(run_command(state, tenant, actor, scope, None, request, numbers_visible).await?)
}

/// Le chiamate controllabili del tenant (con `Only`, solo quelle di cui
/// l'interno è parte), a cursore sull'`id`.
pub async fn list(
    state: &AppState,
    tenant: &TenantContext,
    scope: &CallScope,
    numbers_visible: bool,
    page: &PageRequest,
) -> Result<Page<ControlledCallView>, ServiceError> {
    let slug = tenant.slug.as_str();
    let snapshot = snapshot_calls(state, slug);
    let calls: Vec<CallHandle> = state
        .services
        .calls()
        .calls_of(slug)
        .into_iter()
        .filter(|call| match scope {
            CallScope::All => true,
            CallScope::Only(own) => is_party(
                call,
                snapshot_call(&snapshot, &call.linkedid).map(|(full, _)| full),
                own,
            ),
        })
        .collect();
    let found = super::active_calls::page_by_channel(calls, |call| call.linkedid.as_str(), page);
    let censor = Censor::new(state, tenant, numbers_visible).await?;
    let mut items = Vec::with_capacity(found.items.len());
    for call in found.items {
        items.push(view(tenant, call, &snapshot, &censor).await?);
    }
    Ok(Page {
        items,
        next_after: found.next_after,
    })
}

/// Una chiamata controllabile del tenant.
pub async fn get(
    state: &AppState,
    tenant: &TenantContext,
    scope: &CallScope,
    id: &str,
    numbers_visible: bool,
) -> Result<ControlledCallView, ServiceError> {
    let slug = tenant.slug.as_str();
    let call = registered(state, slug, scope, id)?;
    let snapshot = snapshot_calls(state, slug);
    if let CallScope::Only(own) = scope
        && !is_party(
            &call,
            snapshot_call(&snapshot, id).map(|(full, _)| full),
            own,
        )
    {
        return Err(ServiceError::NotFound);
    }
    let censor = Censor::new(state, tenant, numbers_visible).await?;
    view(tenant, call, &snapshot, &censor).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn targets() {
        for ok in ["0612345678", "+390612345678", "*97", "#1", &"1".repeat(32)] {
            assert!(valid_target(ok), "{ok}");
        }
        for bad in [
            "",
            "+",
            &"1".repeat(33),
            "06 12",
            "06,12",
            "06&12",
            "06(1)",
            "abc",
            "06@x",
            "0+6",
            "++06",
        ] {
            assert!(!valid_target(bad), "{bad}");
        }
    }

    /// Chi ha trasferito resta chi chiama nella vista (come nello storico)
    /// ma non è più una parte: né visibilità né comandi con `Only`.
    #[test]
    fn transferer_is_not_in_snapshot() {
        let extension = |n: &str| serde_json::json!({"kind": "extension", "number": n});
        let call = serde_json::json!({
            "id": "ygg-c2c-1",
            "caller": extension("212"),
            "callee": extension("213"),
            "answered_by": "212",
            "transferred_out": ["212"],
        });
        assert!(!in_snapshot(&call, "212"));
        assert!(in_snapshot(&call, "213"));
        assert!(!in_snapshot(&call, "214"));
        // Chi riceve il trasferimento diventa una parte.
        let mut handed = call.clone();
        handed["transferred_in"] = serde_json::json!(["214"]);
        assert!(in_snapshot(&handed, "214"));
        assert!(!in_snapshot(&handed, "212"));
        assert!(!in_snapshot(&handed, "215"));
        // Senza trasferimenti (o con un campo assente) le regole di prima.
        let mut before = call.clone();
        before["transferred_out"] = serde_json::json!([]);
        assert!(in_snapshot(&before, "212"));
        before.as_object_mut().unwrap().remove("transferred_out");
        assert!(in_snapshot(&before, "212"));
    }

    /// Chi ha messo in attesa e poi ha trasferito (per esempio completando
    /// un trasferimento con consultazione con l'originale ancora in attesa)
    /// non è più una parte, anche se il registro conserva `held_by`: vince
    /// `transferred_out`. Senza trasferimento `held_by` basta.
    #[test]
    fn transferer_holding_is_not_a_party() {
        let extension = |n: &str| serde_json::json!({"kind": "extension", "number": n});
        let handle = CallHandle {
            tenant: "acme".to_string(),
            linkedid: "ygg-c2c-1".to_string(),
            bridge_id: String::new(),
            caller_channel: String::new(),
            leg_channel: String::new(),
            answered: true,
            origin: CallOrigin::ClickToCall,
            state: ControlState::Talking,
            held_by: Some("212".to_string()),
            consultation: None,
        };
        let mut call = serde_json::json!({
            "id": "ygg-c2c-1",
            "caller": extension("215"),
            "callee": extension("213"),
            "answered_by": "213",
        });
        // In attesa da 212, che non è né chi chiama né chi è chiamato.
        assert!(is_party(&handle, Some(&call), "212"));
        assert!(is_party(&handle, None, "212"));
        call["transferred_out"] = serde_json::json!(["212"]);
        call["transferred_in"] = serde_json::json!(["214"]);
        assert!(!is_party(&handle, Some(&call), "212"));
        assert!(is_party(&handle, Some(&call), "213"));
        assert!(is_party(&handle, Some(&call), "214"));
    }

    #[test]
    fn extension_by_scope() {
        let only = CallScope::Only("101".to_string());
        assert_eq!(
            effective_extension(&only, None, true).unwrap().as_deref(),
            Some("101")
        );
        assert_eq!(
            effective_extension(&only, Some("101"), true)
                .unwrap()
                .as_deref(),
            Some("101")
        );
        assert!(matches!(
            effective_extension(&only, Some("102"), true),
            Err(ServiceError::CallRefused {
                code: "extension_not_allowed",
                ..
            })
        ));
        assert!(matches!(
            effective_extension(&CallScope::All, None, true),
            Err(ServiceError::Invalid {
                field: "extension",
                ..
            })
        ));
        assert_eq!(
            effective_extension(&CallScope::All, None, false).unwrap(),
            None
        );
    }

    /// Token personale con i livelli propri `own`, `grants` `None` (tutti i
    /// permessi dell'utente) e l'interno legato `extension`.
    pub(crate) fn personal(own: &[(Module, Level)], extension: Option<&str>) -> V1Caller {
        V1Caller::Personal(crate::services::personal_tokens::PersonalPrincipal {
            user_id: "u1".to_string(),
            username: "mario".to_string(),
            token_id: "0123456789abcdef".to_string(),
            prefix: "yggp_acme_0123456789abcdef".to_string(),
            expires_at: mongodb::bson::DateTime::now(),
            grants: None,
            own: own.iter().copied().collect(),
            me_access: true,
            extension: extension.map(str::to_string),
        })
    }

    /// Sessione del pannello senza ruoli: col breakglass `Scrittura`
    /// ovunque, altrimenti `Nessuno`.
    pub(crate) fn session(elevated: bool) -> V1Caller {
        V1Caller::Session {
            principal: crate::auth::TenantPrincipal {
                user_id: "u1".to_string(),
                roles: Vec::new(),
                elevated,
                must_change_password: false,
            },
            token: "sessione".to_string(),
        }
    }

    /// Applicazione con le voci `grants`.
    pub(crate) fn application(grants: &[(Module, Level)]) -> V1Caller {
        V1Caller::Application(crate::services::applications::AppPrincipal {
            app_id: "a".to_string(),
            app_name: "App".to_string(),
            token_id: "t".to_string(),
            prefix: "yggt_acme_t".to_string(),
            expires_at: None,
            grants: grants
                .iter()
                .map(|(module, level)| yggdrasil_acl::GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
    }

    /// Token personale (pezzo 10, spec §10.1): `Only` sul proprio interno
    /// col livello della rotta, `ExtensionRequired` senza interno legato,
    /// `Forbidden` sotto il livello. Sessione e applicazione restano `All`.
    #[test]
    fn call_scope_for_personal() {
        let writer = [(Module::CallControl, Level::Scrittura)];
        let own = personal(&writer, Some("101"));
        for needed in [Level::Elenco, Level::Lettura, Level::Scrittura] {
            assert_eq!(
                scope_of(&own, needed),
                Ok(CallScope::Only("101".to_string())),
                "{needed:?}"
            );
        }
        assert_eq!(
            scope_of(&personal(&writer, None), Level::Scrittura),
            Err(ScopeDenied::ExtensionRequired)
        );
        let lister = personal(&[(Module::CallControl, Level::Elenco)], Some("101"));
        assert_eq!(
            scope_of(&lister, Level::Elenco),
            Ok(CallScope::Only("101".to_string()))
        );
        assert_eq!(
            scope_of(&lister, Level::Scrittura),
            Err(ScopeDenied::Forbidden)
        );
        // Senza il livello il 403 è `forbidden`, anche senza interno.
        assert_eq!(
            scope_of(&personal(&[], None), Level::Elenco),
            Err(ScopeDenied::Forbidden)
        );

        assert_eq!(
            scope_of(&session(true), Level::Scrittura),
            Ok(CallScope::All)
        );
        assert_eq!(
            scope_of(&session(false), Level::Elenco),
            Err(ScopeDenied::Forbidden)
        );
        let app = application(&[(Module::CallControl, Level::Lettura)]);
        assert_eq!(scope_of(&app, Level::Elenco), Ok(CallScope::All));
        assert_eq!(scope_of(&app, Level::Lettura), Ok(CallScope::All));
        assert_eq!(
            scope_of(&app, Level::Scrittura),
            Err(ScopeDenied::Forbidden)
        );
    }

    /// `WebCti: Scrittura` (pezzo 11, spec §15): un token personale con solo
    /// questo permesso agisce sul proprio interno a ogni livello della rotta;
    /// con `Lettura` o senza non apre nulla; sessione e applicazione non lo
    /// usano.
    #[test]
    fn call_scope_web_cti_for_personal() {
        let web = [(Module::WebCti, Level::Scrittura)];
        let own = personal(&web, Some("101"));
        for needed in [Level::Elenco, Level::Lettura, Level::Scrittura] {
            assert_eq!(
                scope_of(&own, needed),
                Ok(CallScope::Only("101".to_string())),
                "{needed:?}"
            );
        }
        assert_eq!(
            scope_of(&personal(&web, None), Level::Scrittura),
            Err(ScopeDenied::ExtensionRequired)
        );
        let reader = personal(&[(Module::WebCti, Level::Lettura)], Some("101"));
        assert_eq!(
            scope_of(&reader, Level::Scrittura),
            Err(ScopeDenied::Forbidden)
        );
        assert_eq!(
            scope_of(&reader, Level::Elenco),
            Err(ScopeDenied::Forbidden)
        );
        // Sessione e applicazione: `WebCti` da solo non apre le chiamate.
        assert_eq!(
            scope_of(&session(false), Level::Scrittura),
            Err(ScopeDenied::Forbidden)
        );
        let app = application(&[(Module::WebCti, Level::Scrittura)]);
        assert_eq!(scope_of(&app, Level::Elenco), Err(ScopeDenied::Forbidden));
        // `CallControl` senza `WebCti`: invariato.
        let writer = personal(&[(Module::CallControl, Level::Scrittura)], Some("101"));
        assert_eq!(
            scope_of(&writer, Level::Scrittura),
            Ok(CallScope::Only("101".to_string()))
        );
    }
}
