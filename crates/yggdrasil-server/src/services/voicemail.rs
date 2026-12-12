//! Caselle vocali del tenant per REST, pannello e TUI: configurazione della
//! casella di un interno (PIN solo in scrittura), elenco delle caselle con i
//! contatori, messaggi con il chiamante mascherato senza `PersonalData`,
//! ascolto e download con audit, spostamento fra «nuovi» e «vecchi» e
//! cancellazione. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §1, §3 e §6.
//!
//! Una riga dell'elenco dei messaggi è cartella, indice (`msgNNNN`) e `id`:
//! due messaggi con la stessa chiave hanno lo stesso `id` (Ruling 10), quindi
//! ogni azione su una riga controlla che a quell'indice ci sia ancora
//! quell'`id`, altrimenti `Modified` (409). Lo spool è sincrono: qui si
//! passa sempre da `spawn_blocking`. Nessun log riporta il chiamante, il PIN
//! o l'indirizzo email.

use super::audit;
use super::cdr::shown_number;
use super::{ServiceError, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use crate::voicemail::notify::audio_content_type;
use crate::voicemail::spool::{self, Folder, Greetings, Mailbox, SpoolError, VmMessage};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::extension::{
    Extension, VoicemailFallbacks, find_extension, set_voicemail_fallbacks,
};
use yggdrasil_telephony::settings;
use yggdrasil_telephony::voicemail::{
    self as domain, Language, Secret, SecretInput, VoicemailBox, VoicemailBoxView,
};

/// Campi della casella in un salvataggio. Il salvataggio sostituisce la
/// casella: un campo assente prende il valore predefinito, tranne il PIN,
/// che assente (o `keep`) resta quello salvato. Le opzioni dell'interno
/// (`on_no_answer`, `on_busy`, `on_unavailable`, `ring_seconds`) sono
/// accese, con 20 s di squillo, se assenti.
#[derive(Debug, Clone, Deserialize)]
pub struct BoxInput {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub pin: Option<SecretInput>,
    /// Vuota o assente: nessun avviso email.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub attach: Option<bool>,
    #[serde(default)]
    pub delete_after_email: bool,
    /// Assente: la lingua del tenant.
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(default)]
    pub max_seconds: Option<u32>,
    #[serde(default)]
    pub max_messages: Option<u32>,
    #[serde(default)]
    pub skip_pin_on_own_phone: bool,
    /// Quando la chiamata all'interno va nella casella e dopo quanti secondi.
    #[serde(flatten)]
    pub fallbacks: VoicemailFallbacks,
}

/// La casella dell'interno come la vedono REST, pannello e TUI: i campi
/// senza PIN (solo `pin_set`), i saluti registrati e i contatori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoxStatus {
    #[serde(flatten)]
    pub mailbox: VoicemailBoxView,
    /// Le opzioni dell'interno: quando la chiamata va nella casella.
    #[serde(flatten)]
    pub fallbacks: VoicemailFallbacks,
    pub greetings: Greetings,
    /// Messaggi «nuovi» (INBOX).
    pub new: usize,
    /// Messaggi «vecchi» (Old).
    pub old: usize,
}

/// Una casella nell'elenco delle caselle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoxSummary {
    pub extension: String,
    pub enabled: bool,
    pub new: usize,
    pub old: usize,
}

/// Un messaggio nell'elenco. La riga si indica con `folder`, `index` e `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageRow {
    pub id: String,
    pub folder: Folder,
    pub index: u32,
    /// Numero di chi ha chiamato: un interno com'è, un numero esterno
    /// completo con `PersonalData: Lettura` e censurato senza. `None` se il
    /// messaggio non lo porta.
    pub caller: Option<String>,
    /// Nome di chi ha chiamato: per un numero esterno solo con
    /// `PersonalData: Lettura`.
    pub caller_name: Option<String>,
    /// Ricezione, in millisecondi Unix.
    pub received_ms: i64,
    pub duration_s: u32,
}

/// Una riga dell'elenco dei messaggi su cui agire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRef {
    pub folder: Folder,
    pub index: u32,
    pub id: String,
}

/// Ascolto (nel lettore) o download (come allegato): cambia solo la voce di
/// audit e la risposta REST.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioUse {
    Listen,
    Download,
}

/// Audio di un messaggio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageAudio {
    pub data: Vec<u8>,
    pub content_type: &'static str,
    /// Nome per il download: casella e indice, mai il chiamante.
    pub filename: String,
}

/// Campo del modulo responsabile di un valore non valido della casella.
fn box_field(message: &str) -> &'static str {
    if message.starts_with("PIN") {
        "pin"
    } else if message.starts_with("durata") {
        "max_seconds"
    } else if message.starts_with("messaggi") {
        "max_messages"
    } else if message.contains("email") {
        "email"
    } else if message.starts_with("squillo") {
        "ring_seconds"
    } else {
        "enabled"
    }
}

fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::NotFound(_) => ServiceError::NotFound,
        TelephonyError::InvalidValue(message) | TelephonyError::InvalidIdentifier(message) => {
            ServiceError::Invalid {
                field: box_field(&message),
                message,
            }
        }
        error => ServiceError::from_validation(error, "enabled", false),
    }
}

fn spool_error(error: SpoolError) -> ServiceError {
    match error {
        SpoolError::Busy => ServiceError::Unavailable {
            message: "casella occupata da Asterisk: riprova fra poco".to_string(),
        },
        SpoolError::InvalidName => ServiceError::NotFound,
        SpoolError::Io(error) => ServiceError::internal(format!("spool delle caselle: {error}")),
    }
}

/// Esegue un'operazione sincrona dello spool fuori dal runtime.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, SpoolError> + Send + 'static,
) -> Result<T, ServiceError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ServiceError::internal)?
        .map_err(spool_error)
}

fn spool_box(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Mailbox, ServiceError> {
    let root = yggdrasil_asterisk_supervisor::voicemail_spool_dir(&state.asterisk_data_dir);
    Mailbox::new(&root, tenant.slug.as_str(), number).map_err(spool_error)
}

async fn require_extension(
    tenant: &TenantContext,
    number: &str,
) -> Result<Extension, ServiceError> {
    find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// `(nuovi, vecchi)` della casella.
fn counts(messages: &[VmMessage]) -> (usize, usize) {
    let new = messages
        .iter()
        .filter(|message| message.folder == Folder::Inbox)
        .count();
    (new, messages.len() - new)
}

/// La casella dell'interno `number`; la casella spenta predefinita se non è
/// mai stata configurata. `NotFound` se l'interno non esiste.
pub async fn get_box(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<BoxStatus, ServiceError> {
    let extension = require_extension(tenant, number).await?;
    let mailbox = domain::get_box(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .unwrap_or_else(|| VoicemailBox::new(number));
    let (greetings, messages) = match spool_box(state, tenant, number) {
        Ok(spool_box) => {
            blocking(move || Ok((spool::greetings(&spool_box)?, spool::list(&spool_box)?))).await?
        }
        // Un interno con un numero che non può essere una cartella (non
        // solo cifre) non ha casella nello spool.
        Err(ServiceError::NotFound) => (Greetings::default(), Vec::new()),
        Err(error) => return Err(error),
    };
    let (new, old) = counts(&messages);
    Ok(BoxStatus {
        mailbox: VoicemailBoxView::from(&mailbox),
        fallbacks: extension.voicemail_fallbacks(),
        greetings,
        new,
        old,
    })
}

/// Salva la casella dell'interno `number` e le sue opzioni (vedi
/// [`BoxInput`]) e rigenera la configurazione. `NotFound` se l'interno non
/// esiste; `Invalid` per valori fuori regola; `InUse` se la spegne mentre
/// una destinazione la cita.
pub async fn set_box(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    input: BoxInput,
) -> Result<BoxStatus, ServiceError> {
    require_extension(tenant, number).await?;
    // Prima di scrivere: uno squillo fuori regola non salva nemmeno la
    // casella.
    input.fallbacks.validate().map_err(write_error)?;
    let current = domain::get_box(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?;
    let pin = match input.pin {
        Some(SecretInput::Set(value)) => Secret::new(&value),
        Some(SecretInput::Keep) | None => current
            .as_ref()
            .map(|current| current.pin.clone())
            .unwrap_or_default(),
    };
    let defaults = VoicemailBox::new(number);
    let mailbox = VoicemailBox {
        extension: number.to_string(),
        enabled: input.enabled,
        pin,
        email: input
            .email
            .map(|email| email.trim().to_string())
            .filter(|email| !email.is_empty()),
        attach: input.attach.unwrap_or(defaults.attach),
        delete_after_email: input.delete_after_email,
        language: input.language,
        max_seconds: input.max_seconds.unwrap_or(defaults.max_seconds),
        max_messages: input.max_messages.unwrap_or(defaults.max_messages),
        skip_pin_on_own_phone: input.skip_pin_on_own_phone,
        // Lo decide `set_box` del dominio.
        email_since: None,
    };
    domain::set_box(&tenant.db, &mailbox)
        .await
        .map_err(write_error)?;
    if !set_voicemail_fallbacks(&tenant.db, number, &input.fallbacks)
        .await
        .map_err(write_error)?
    {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    get_box(state, tenant, number).await
}

/// Modifica parziale della casella (API v1, Fase 4, pezzo 7b, spec §13): un
/// campo assente resta com'è; per `pin`, `email` e `language` `Some(None)`
/// toglie il valore (nessun PIN, nessun avviso, lingua del tenant). Niente
/// `Debug` derivato: il PIN non deve finire in un log.
#[derive(Clone, Default)]
pub struct BoxPatch {
    pub enabled: Option<bool>,
    pub pin: Option<Option<String>>,
    pub email: Option<Option<String>>,
    pub attach: Option<bool>,
    pub delete_after_email: Option<bool>,
    pub language: Option<Option<Language>>,
    pub max_seconds: Option<u32>,
    pub max_messages: Option<u32>,
    pub skip_pin_on_own_phone: Option<bool>,
    pub on_no_answer: Option<bool>,
    pub on_busy: Option<bool>,
    pub on_unavailable: Option<bool>,
    pub ring_seconds: Option<u32>,
}

impl std::fmt::Debug for BoxPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pin = self
            .pin
            .as_ref()
            .map(|pin| if pin.is_some() { "***" } else { "null" });
        f.debug_struct("BoxPatch")
            .field("enabled", &self.enabled)
            .field("pin", &pin)
            .field("email", &self.email.as_ref().map(|email| email.is_some()))
            .field("attach", &self.attach)
            .field("delete_after_email", &self.delete_after_email)
            .field("language", &self.language)
            .field("max_seconds", &self.max_seconds)
            .field("max_messages", &self.max_messages)
            .field("skip_pin_on_own_phone", &self.skip_pin_on_own_phone)
            .field("on_no_answer", &self.on_no_answer)
            .field("on_busy", &self.on_busy)
            .field("on_unavailable", &self.on_unavailable)
            .field("ring_seconds", &self.ring_seconds)
            .finish()
    }
}

impl BoxPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.pin.is_none()
            && self.email.is_none()
            && self.attach.is_none()
            && self.delete_after_email.is_none()
            && self.language.is_none()
            && self.max_seconds.is_none()
            && self.max_messages.is_none()
            && self.skip_pin_on_own_phone.is_none()
            && self.on_no_answer.is_none()
            && self.on_busy.is_none()
            && self.on_unavailable.is_none()
            && self.ring_seconds.is_none()
    }
}

/// Modifica parziale della casella dell'interno `number` e delle sue
/// opzioni (vedi [`BoxPatch`]): legge la casella (o quella spenta
/// predefinita), unisce, valida tutto prima di scrivere, scrive casella e
/// opzioni e rigenera una volta. `NotFound` se l'interno non esiste;
/// `Invalid` sul campo per un valore fuori regola, senza aver scritto
/// nulla; `InUse` se la spegne mentre una destinazione la cita.
pub async fn patch_box(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    patch: BoxPatch,
) -> Result<BoxStatus, ServiceError> {
    let extension = require_extension(tenant, number).await?;
    let current = domain::get_box(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .unwrap_or_else(|| VoicemailBox::new(number));
    let mut mailbox = current.clone();
    if let Some(enabled) = patch.enabled {
        mailbox.enabled = enabled;
    }
    if let Some(pin) = patch.pin {
        mailbox.pin = pin.map(|pin| Secret::new(&pin)).unwrap_or_default();
    }
    if let Some(email) = patch.email {
        mailbox.email = email
            .map(|email| email.trim().to_string())
            .filter(|email| !email.is_empty());
    }
    if let Some(attach) = patch.attach {
        mailbox.attach = attach;
    }
    if let Some(delete_after_email) = patch.delete_after_email {
        mailbox.delete_after_email = delete_after_email;
    }
    if let Some(language) = patch.language {
        mailbox.language = language;
    }
    if let Some(max_seconds) = patch.max_seconds {
        mailbox.max_seconds = max_seconds;
    }
    if let Some(max_messages) = patch.max_messages {
        mailbox.max_messages = max_messages;
    }
    if let Some(skip) = patch.skip_pin_on_own_phone {
        mailbox.skip_pin_on_own_phone = skip;
    }
    let mut fallbacks = extension.voicemail_fallbacks();
    if let Some(value) = patch.on_no_answer {
        fallbacks.on_no_answer = value;
    }
    if let Some(value) = patch.on_busy {
        fallbacks.on_busy = value;
    }
    if let Some(value) = patch.on_unavailable {
        fallbacks.on_unavailable = value;
    }
    if let Some(value) = patch.ring_seconds {
        fallbacks.ring_seconds = value;
    }
    // Tutto prima della prima scrittura, con le stesse regole di
    // `domain::set_box`: un PIN rimasto quello salvato segue le regole del
    // telefono.
    let unchanged_pin = !mailbox.pin.is_empty() && mailbox.pin == current.pin;
    if unchanged_pin {
        domain::stored_box_validation(&mailbox).map_err(write_error)?;
    } else {
        domain::box_validation(&mailbox).map_err(write_error)?;
    }
    fallbacks.validate().map_err(write_error)?;
    domain::set_box(&tenant.db, &mailbox)
        .await
        .map_err(write_error)?;
    if !set_voicemail_fallbacks(&tenant.db, number, &fallbacks)
        .await
        .map_err(write_error)?
    {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    get_box(state, tenant, number).await
}

/// Le caselle configurate, per interno, con i contatori dei messaggi.
pub async fn list_boxes(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<BoxSummary>, ServiceError> {
    let boxes = domain::list_boxes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    let mut result = Vec::with_capacity(boxes.len());
    for mailbox in boxes {
        let (new, old) = match spool_box(state, tenant, &mailbox.extension) {
            Ok(spool_box) => counts(&blocking(move || spool::list(&spool_box)).await?),
            Err(_) => (0, 0),
        };
        result.push(BoxSummary {
            extension: mailbox.extension,
            enabled: mailbox.enabled,
            new,
            old,
        });
    }
    Ok(result)
}

/// La casella configurata dell'interno `number` nello spool; `NotFound` se
/// l'interno non ha una casella.
async fn configured_box(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Mailbox, ServiceError> {
    domain::get_box(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    spool_box(state, tenant, number)
}

/// `callerid` di `app_voicemail` (`"Nome" <numero>`, `<numero>`, `numero`
/// o solo un nome) diviso in numero e nome.
fn split_callerid(callerid: &str) -> (Option<String>, Option<String>) {
    let callerid = callerid.trim();
    let non_empty = |value: &str| {
        let value = value.trim().trim_matches('"').trim();
        (!value.is_empty()).then(|| value.to_string())
    };
    if let Some(open) = callerid.rfind('<')
        && let Some(close) = callerid[open..].find('>')
    {
        let number = non_empty(&callerid[open + 1..open + close]);
        let name = non_empty(&callerid[..open]);
        return (number, name);
    }
    let is_number = !callerid.is_empty()
        && callerid
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#'));
    if is_number {
        (Some(callerid.to_string()), None)
    } else {
        (None, non_empty(callerid))
    }
}

/// I messaggi della casella dell'interno `number`: prima i nuovi, poi i
/// vecchi. `numbers_visible`: l'utente ha `PersonalData: Lettura`.
pub async fn messages(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    numbers_visible: bool,
) -> Result<Vec<MessageRow>, ServiceError> {
    let spool_box = configured_box(state, tenant, number).await?;
    let messages = blocking(move || spool::list(&spool_box)).await?;
    let country = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .default_country;
    let mut rows = Vec::with_capacity(messages.len());
    for message in messages {
        let (caller, name) = split_callerid(&message.caller);
        let internal = match &caller {
            Some(caller) => find_extension(&tenant.db, caller)
                .await
                .map_err(ServiceError::internal)?
                .is_some(),
            None => false,
        };
        let (caller, caller_name) = if internal {
            (caller, name)
        } else {
            (
                caller.map(|caller| shown_number(&normalize(&caller, &country), numbers_visible)),
                name.filter(|_| numbers_visible),
            )
        };
        rows.push(MessageRow {
            id: message.id,
            folder: message.folder,
            index: message.index,
            caller,
            caller_name,
            received_ms: message.origtime.timestamp_millis(),
            duration_s: message.duration_s,
        });
    }
    Ok(rows)
}

/// La riga del messaggio `id` della casella dell'interno `number` (API v1,
/// spec §13): la prima copia nelle due cartelle, come lo spool (prima i
/// nuovi, poi i vecchi, per indice). `NotFound` se l'interno non ha una
/// casella o il messaggio non c'è. Le azioni sulla riga danno `Modified` se
/// nel frattempo è cambiata.
pub async fn locate(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    id: &str,
) -> Result<MessageRef, ServiceError> {
    let spool_box = configured_box(state, tenant, number).await?;
    let messages = blocking(move || spool::list(&spool_box)).await?;
    messages
        .into_iter()
        .find(|message| message.id == id)
        .map(|message| MessageRef {
            folder: message.folder,
            index: message.index,
            id: message.id,
        })
        .ok_or(ServiceError::NotFound)
}

/// L'audio della riga `message` della casella `number`, con la voce di
/// audit (utente `user`, casella; mai il chiamante) scritta prima di
/// restituirlo. `Modified` se la riga non è più quella. Il permesso
/// `PersonalData` lo controlla chi chiama.
pub async fn audio(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    message: MessageRef,
    user: &str,
    usage: AudioUse,
) -> Result<MessageAudio, ServiceError> {
    let spool_box = configured_box(state, tenant, number).await?;
    let MessageRef { folder, index, id } = message;
    let found = blocking(move || {
        let Some(path) = spool::audio_at(&spool_box, folder, index, &id)? else {
            return Ok(None);
        };
        match std::fs::read(&path) {
            Ok(data) => Ok(Some((path, data))),
            // Rinumerato fra la ricerca e la lettura: la riga non c'è più.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    })
    .await?;
    let Some((path, data)) = found else {
        return Err(ServiceError::Modified);
    };
    let action = match usage {
        AudioUse::Listen => audit::VOICEMAIL_LISTEN,
        AudioUse::Download => audit::VOICEMAIL_DOWNLOAD,
    };
    audit::record(&tenant.db, user, action, number).await?;
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("wav")
        .to_ascii_lowercase();
    Ok(MessageAudio {
        content_type: audio_content_type(&path),
        data,
        filename: format!("messaggio-{number}-{}.{extension}", index + 1),
    })
}

/// Sposta la riga `message` nella cartella `target` («segna letto» è
/// `Old`). `Modified` se la riga non è più quella.
pub async fn move_message(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    message: MessageRef,
    target: Folder,
) -> Result<(), ServiceError> {
    let spool_box = configured_box(state, tenant, number).await?;
    let MessageRef { folder, index, id } = message;
    let moved = blocking(move || spool::move_at(&spool_box, folder, index, &id, target)).await?;
    if moved {
        Ok(())
    } else {
        Err(ServiceError::Modified)
    }
}

/// Cancella la riga `message`. `Modified` se la riga non è più quella.
pub async fn delete_message(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    message: MessageRef,
) -> Result<(), ServiceError> {
    let spool_box = configured_box(state, tenant, number).await?;
    let MessageRef { folder, index, id } = message;
    let deleted = blocking(move || spool::delete_at(&spool_box, folder, index, &id)).await?;
    if deleted {
        Ok(())
    } else {
        Err(ServiceError::Modified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callerid_is_split_into_number_and_name() {
        let some = |value: &str| Some(value.to_string());
        assert_eq!(
            split_callerid("\"Rossi\" <3331234567>"),
            (some("3331234567"), some("Rossi"))
        );
        assert_eq!(split_callerid("<102>"), (some("102"), None));
        assert_eq!(
            split_callerid("+390612345678"),
            (some("+390612345678"), None)
        );
        assert_eq!(split_callerid("Sconosciuto"), (None, some("Sconosciuto")));
        assert_eq!(split_callerid(""), (None, None));
        assert_eq!(split_callerid("\"\" <>"), (None, None));
    }

    #[test]
    fn box_errors_name_their_field() {
        assert_eq!(
            box_field("PIN della casella vocale: da 4 a 10 cifre"),
            "pin"
        );
        assert_eq!(
            box_field("durata massima (secondi) 5: da 10 a 600"),
            "max_seconds"
        );
        assert_eq!(box_field("messaggi massimi 0: da 1 a 1000"), "max_messages");
        assert_eq!(box_field("indirizzo email non valido"), "email");
    }
}
