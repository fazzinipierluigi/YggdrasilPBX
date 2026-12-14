//! Casella vocale dell'interno, coda degli avvisi email e tipi dei segreti
//! (PIN) condivisi con le conferenze. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §1 e §2.
//!
//! Una casella è un documento di `voicemail_boxes` con `_id` uguale al
//! numero dell'interno. Il PIN è un [`Secret`]: si salva nel database del
//! tenant, non esce mai da `Debug`, dalle viste per REST e pannello
//! ([`VoicemailBoxView`]) né dai log; si scrive in chiaro solo in
//! `voicemail.conf`.

use crate::error::TelephonyError;
use crate::references::Ref;
use crate::validation::validate_identifier;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub use crate::settings::SystemLanguage as Language;

pub const VOICEMAIL_BOXES_COLLECTION: &str = "voicemail_boxes";
pub const VOICEMAIL_NOTIFICATIONS_COLLECTION: &str = "voicemail_notifications";
/// Hash dell'ultimo PIN scritto in `voicemail.conf` per casella (Ruling 8):
/// documenti `{ _id: interno, hash }`.
pub const VOICEMAIL_WRITTEN_PINS_COLLECTION: &str = "voicemail_written_pins";

/// Durata massima di un messaggio, in secondi.
pub const MAX_SECONDS_RANGE: RangeInclusive<u32> = 10..=600;
/// Messaggi che una casella tiene al massimo.
pub const MAX_MESSAGES_RANGE: RangeInclusive<u32> = 1..=1000;
/// Cifre di un PIN.
pub const PIN_DIGITS: RangeInclusive<usize> = 4..=10;

fn default_attach() -> bool {
    true
}

fn default_max_seconds() -> u32 {
    180
}

fn default_max_messages() -> u32 {
    100
}

/// Segreto salvato nel database del tenant (PIN di una casella o di una
/// sala): serializza il valore verso MongoDB, ma `Debug` stampa `***` e le
/// viste per REST e pannello non lo portano mai.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: &str) -> Self {
        Self(value.to_string())
    }

    /// Il valore in chiaro: solo per confronto e per `voicemail.conf`.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// Valore di un segreto in un modulo di modifica: «imposta» il nuovo valore
/// oppure «lascia com'è».
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretInput {
    Set(String),
    Keep,
}

impl fmt::Debug for SecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecretInput::Set(_) => f.write_str("Set(***)"),
            SecretInput::Keep => f.write_str("Keep"),
        }
    }
}

impl SecretInput {
    /// Il segreto che risulta: `Set` lo sostituisce, `Keep` tiene `current`,
    /// `None` (campo vuoto) lo toglie.
    pub fn merge(input: Option<SecretInput>, current: Option<&Secret>) -> Option<Secret> {
        match input {
            Some(SecretInput::Set(value)) => Some(Secret(value)),
            Some(SecretInput::Keep) => current.cloned(),
            None => None,
        }
    }
}

/// `true` per un PIN di 4-10 cifre.
pub fn pin_valid(pin: &str) -> bool {
    PIN_DIGITS.contains(&pin.len()) && pin.chars().all(|c| c.is_ascii_digit())
}

/// Cifre minime di un PIN cambiato dal telefono: `minpassword` di
/// `voicemail.conf`.
pub const PHONE_PIN_MIN_DIGITS: usize = 4;

/// `true` per un PIN che `app_voicemail` può aver scritto al cambio dal
/// telefono: solo cifre, almeno [`PHONE_PIN_MIN_DIGITS`]. Più lungo di 10
/// cifre è ammesso (Ruling 7): il limite di 10 vale per pannello, REST e TUI
/// ([`pin_valid`]).
pub fn phone_pin_valid(pin: &str) -> bool {
    pin.len() >= PHONE_PIN_MIN_DIGITS && pin.chars().all(|c| c.is_ascii_digit())
}

/// Il valore non compare nel messaggio: è un segreto.
pub(crate) fn validate_secret_pin(pin: &Secret, what: &str) -> Result<(), TelephonyError> {
    if pin_valid(pin.expose()) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "{what}: da {} a {} cifre",
            PIN_DIGITS.start(),
            PIN_DIGITS.end()
        )))
    }
}

/// Saluto della destinazione `voicemail`: i comandi `u`, `b` e `s` di
/// `VoiceMail()`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Greeting {
    /// «Non disponibile» (`u`).
    #[default]
    Unavailable,
    /// «Occupato» (`b`).
    Busy,
    /// Nessun saluto, solo il bip (`s`).
    None,
}

impl Greeting {
    /// Il comando di `VoiceMail(casella@context,comando)`.
    pub fn flag(self) -> &'static str {
        match self {
            Greeting::Unavailable => "u",
            Greeting::Busy => "b",
            Greeting::None => "s",
        }
    }
}

/// Casella vocale di un interno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicemailBox {
    /// Numero dell'interno.
    #[serde(rename = "_id")]
    pub extension: String,
    pub enabled: bool,
    /// Obbligatorio (4-10 cifre) se la casella è attiva.
    pub pin: Secret,
    /// Indirizzo per l'avviso.
    #[serde(default)]
    pub email: Option<String>,
    /// Allega l'audio all'avviso.
    #[serde(default = "default_attach")]
    pub attach: bool,
    /// Cancella il messaggio a invio riuscito con l'audio allegato.
    #[serde(default)]
    pub delete_after_email: bool,
    /// Lingua dei prompt; assente: quella del tenant.
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(default = "default_max_seconds")]
    pub max_seconds: u32,
    #[serde(default = "default_max_messages")]
    pub max_messages: u32,
    /// Dal telefono dell'interno (`*97`) non chiede il PIN.
    #[serde(default)]
    pub skip_pin_on_own_phone: bool,
    /// Da quando la casella ha un indirizzo per l'avviso: i messaggi più
    /// vecchi non si avvisano (erano già nello spool). Lo decide
    /// [`set_box`], non chi salva; assente in una casella con email salvata
    /// prima che esistesse: lo fissa la prima scansione degli avvisi
    /// ([`init_email_since`]).
    #[serde(default)]
    pub email_since: Option<DateTime>,
}

impl VoicemailBox {
    /// Casella spenta, senza PIN, con i valori predefiniti.
    pub fn new(extension: &str) -> Self {
        Self {
            extension: extension.to_string(),
            enabled: false,
            pin: Secret::default(),
            email: None,
            attach: default_attach(),
            delete_after_email: false,
            language: None,
            max_seconds: default_max_seconds(),
            max_messages: default_max_messages(),
            skip_pin_on_own_phone: false,
            email_since: None,
        }
    }
}

/// Casella come la vedono REST e pannello: senza PIN, solo se c'è.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct VoicemailBoxView {
    pub extension: String,
    pub enabled: bool,
    pub pin_set: bool,
    pub email: Option<String>,
    pub attach: bool,
    pub delete_after_email: bool,
    pub language: Option<Language>,
    pub max_seconds: u32,
    pub max_messages: u32,
    pub skip_pin_on_own_phone: bool,
}

impl From<&VoicemailBox> for VoicemailBoxView {
    fn from(mailbox: &VoicemailBox) -> Self {
        Self {
            extension: mailbox.extension.clone(),
            enabled: mailbox.enabled,
            pin_set: !mailbox.pin.is_empty(),
            email: mailbox.email.clone(),
            attach: mailbox.attach,
            delete_after_email: mailbox.delete_after_email,
            language: mailbox.language,
            max_seconds: mailbox.max_seconds,
            max_messages: mailbox.max_messages,
            skip_pin_on_own_phone: mailbox.skip_pin_on_own_phone,
        }
    }
}

/// Un solo indirizzo, senza spazi, a capo né caratteri di controllo (finisce
/// in un'intestazione dell'email).
fn validate_email(email: &str) -> Result<(), TelephonyError> {
    let valid = email.len() <= 254
        && email
            .chars()
            .all(|c| !c.is_control() && !c.is_whitespace() && c != ',' && c != ';')
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        });
    if valid {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(
            "indirizzo email non valido".to_string(),
        ))
    }
}

fn range_error(what: &str, value: u32, range: &RangeInclusive<u32>) -> TelephonyError {
    TelephonyError::InvalidValue(format!(
        "{what} {value}: da {} a {}",
        range.start(),
        range.end()
    ))
}

/// Regole della casella, senza guardare il database: PIN valido se attiva
/// (se spenta può mancare), durata, messaggi ed email.
pub fn box_validation(mailbox: &VoicemailBox) -> Result<(), TelephonyError> {
    if mailbox.enabled || !mailbox.pin.is_empty() {
        validate_secret_pin(&mailbox.pin, "PIN della casella vocale")?;
    }
    box_fields_validation(mailbox)
}

/// Come [`box_validation`] per una casella il cui PIN è già salvato (forse
/// cambiato dal telefono): il PIN segue [`phone_pin_valid`].
pub fn stored_box_validation(mailbox: &VoicemailBox) -> Result<(), TelephonyError> {
    if (mailbox.enabled || !mailbox.pin.is_empty()) && !phone_pin_valid(mailbox.pin.expose()) {
        return Err(TelephonyError::InvalidValue(format!(
            "PIN della casella vocale: almeno {PHONE_PIN_MIN_DIGITS} cifre"
        )));
    }
    box_fields_validation(mailbox)
}

/// Le regole della casella tranne il PIN.
fn box_fields_validation(mailbox: &VoicemailBox) -> Result<(), TelephonyError> {
    validate_identifier(&mailbox.extension)?;
    if !MAX_SECONDS_RANGE.contains(&mailbox.max_seconds) {
        return Err(range_error(
            "durata massima (secondi)",
            mailbox.max_seconds,
            &MAX_SECONDS_RANGE,
        ));
    }
    if !MAX_MESSAGES_RANGE.contains(&mailbox.max_messages) {
        return Err(range_error(
            "messaggi massimi",
            mailbox.max_messages,
            &MAX_MESSAGES_RANGE,
        ));
    }
    if let Some(email) = &mailbox.email {
        validate_email(email)?;
    }
    Ok(())
}

fn boxes(db: &Database) -> mongodb::Collection<VoicemailBox> {
    db.collection::<VoicemailBox>(VOICEMAIL_BOXES_COLLECTION)
}

pub async fn get_box(
    db: &Database,
    extension: &str,
) -> Result<Option<VoicemailBox>, TelephonyError> {
    Ok(boxes(db).find_one(doc! { "_id": extension }).await?)
}

/// Caselle per numero di interno.
pub async fn list_boxes(db: &Database) -> Result<Vec<VoicemailBox>, TelephonyError> {
    let mut cursor = boxes(db).find(doc! {}).sort(doc! { "_id": 1 }).await?;
    let mut result = Vec::new();
    while let Some(mailbox) = cursor.try_next().await? {
        result.push(mailbox);
    }
    Ok(result)
}

/// Crea o sostituisce la casella dell'interno. `NotFound` se l'interno non
/// esiste; `InvalidValue` per numeri non fatti di sole cifre (da telefono si
/// digitano cifre) e per i valori fuori regola ([`box_validation`]); `InUse`
/// se la spegne mentre una destinazione `voicemail` la cita.
///
/// Un PIN uguale a quello salvato («lascia com'è») non si controlla di nuovo
/// con le regole del pannello: può essere un PIN cambiato dal telefono più
/// lungo di 10 cifre ([`stored_box_validation`]).
///
/// `email_since` non viene da chi salva: senza email è assente, con un'email
/// nuova (prima non c'era) è adesso, altrimenti resta quello salvato.
pub async fn set_box(db: &Database, mailbox: &VoicemailBox) -> Result<(), TelephonyError> {
    let current = get_box(db, &mailbox.extension).await?;
    let unchanged_pin = !mailbox.pin.is_empty()
        && current
            .as_ref()
            .is_some_and(|current| current.pin == mailbox.pin);
    if unchanged_pin {
        stored_box_validation(mailbox)?;
    } else {
        box_validation(mailbox)?;
    }
    if !crate::extension::is_numeric_number(&mailbox.extension) {
        return Err(TelephonyError::InvalidValue(
            "casella vocale: solo per interni con un numero di sole cifre".to_string(),
        ));
    }
    if crate::extension::find_extension(db, &mailbox.extension)
        .await?
        .is_none()
    {
        return Err(TelephonyError::NotFound(format!(
            "l'interno '{}' non esiste",
            mailbox.extension
        )));
    }
    if !mailbox.enabled {
        let users =
            crate::references::destination_users(db, &Ref::Voicemail(mailbox.extension.clone()))
                .await?;
        if !users.is_empty() {
            return Err(TelephonyError::InUse(users));
        }
    }
    let email_since = match (&mailbox.email, &current) {
        (None, _) => None,
        (Some(_), Some(current)) if current.email.is_some() => current.email_since,
        (Some(_), _) => Some(DateTime::now()),
    };
    let stored = VoicemailBox {
        email_since,
        ..mailbox.clone()
    };
    boxes(db)
        .replace_one(doc! { "_id": &mailbox.extension }, &stored)
        .upsert(true)
        .await?;
    Ok(())
}

/// Fissa `email_since` a `at` se la casella non lo ha ancora (casella con
/// email salvata prima che il campo esistesse). `true` se l'ha fissato.
pub async fn init_email_since(
    db: &Database,
    extension: &str,
    at: DateTime,
) -> Result<bool, TelephonyError> {
    let result = boxes(db)
        .update_one(
            doc! { "_id": extension, "email_since": null },
            doc! { "$set": { "email_since": at } },
        )
        .await?;
    Ok(result.modified_count > 0)
}

/// Cancella la casella (con l'interno). `InUse` se una destinazione
/// `voicemail` la cita; `false` se non c'è. I messaggi non si toccano: li
/// sposta chi gestisce lo spool.
pub async fn delete_box(db: &Database, extension: &str) -> Result<bool, TelephonyError> {
    let users =
        crate::references::destination_users(db, &Ref::Voicemail(extension.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(users));
    }
    let result = boxes(db).delete_one(doc! { "_id": extension }).await?;
    Ok(result.deleted_count > 0)
}

/// Aggiorna il solo PIN: lo usa chi riporta nel database il PIN cambiato
/// dal telefono (letto da `voicemail.conf`), quindi con le regole di
/// [`phone_pin_valid`]. `false` se la casella non c'è.
pub async fn set_box_pin(
    db: &Database,
    extension: &str,
    pin: &str,
) -> Result<bool, TelephonyError> {
    if !phone_pin_valid(pin) {
        return Err(TelephonyError::InvalidValue(format!(
            "PIN della casella vocale: almeno {PHONE_PIN_MIN_DIGITS} cifre"
        )));
    }
    let result = boxes(db)
        .update_one(doc! { "_id": extension }, doc! { "$set": { "pin": pin } })
        .await?;
    Ok(result.matched_count > 0)
}

/// Hash (SHA-256, esadecimale minuscolo) del PIN `pin` scritto in
/// `voicemail.conf` per la casella `extension`: dice se il PIN nel file è
/// ancora quello scritto dalla generazione o se lo ha cambiato il telefono.
pub fn written_pin_hash(extension: &str, pin: &str) -> String {
    let mut hasher = Sha256::new();
    for part in [extension, pin] {
        hasher.update(part.as_bytes());
        hasher.update([0x1f]);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WrittenPin {
    #[serde(rename = "_id")]
    extension: String,
    hash: String,
}

fn written_pins(db: &Database) -> mongodb::Collection<WrittenPin> {
    db.collection::<WrittenPin>(VOICEMAIL_WRITTEN_PINS_COLLECTION)
}

/// Hash dell'ultimo PIN scritto, per casella ([`written_pin_hash`]).
pub async fn written_pin_hashes(
    db: &Database,
) -> Result<std::collections::BTreeMap<String, String>, TelephonyError> {
    let mut cursor = written_pins(db).find(doc! {}).await?;
    let mut result = std::collections::BTreeMap::new();
    while let Some(written) = cursor.try_next().await? {
        result.insert(written.extension, written.hash);
    }
    Ok(result)
}

/// Registra l'hash dell'ultimo PIN scritto per la casella `extension`.
pub async fn set_written_pin_hash(
    db: &Database,
    extension: &str,
    hash: &str,
) -> Result<(), TelephonyError> {
    written_pins(db)
        .replace_one(
            doc! { "_id": extension },
            WrittenPin {
                extension: extension.to_string(),
                hash: hash.to_string(),
            },
        )
        .upsert(true)
        .await?;
    Ok(())
}

/// Chiave di un messaggio: SHA-256 (esadecimale minuscolo) di casella,
/// `origtime`, `callerid` e durata, i campi del file `.txt` che non cambiano
/// quando `msgNNNN` si rinumera. È sia la chiave idempotente dell'avviso
/// email sia l'id del messaggio per REST e pannello.
pub fn message_key(box_number: &str, origtime: i64, callerid: &str, duration_s: u32) -> String {
    let mut hasher = Sha256::new();
    // Separatore di unità: nessun campo lo contiene, quindi i campi non si
    // confondono fra loro.
    for part in [
        box_number,
        &origtime.to_string(),
        callerid,
        &duration_s.to_string(),
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0x1f]);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Metadati del messaggio che servono all'avviso. Il chiamante non compare
/// in `Debug`: i log non lo portano mai.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageMeta {
    pub origtime: i64,
    pub callerid: String,
    pub duration_s: u32,
}

impl fmt::Debug for MessageMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageMeta")
            .field("origtime", &self.origtime)
            .field("callerid", &"***")
            .field("duration_s", &self.duration_s)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationStatus {
    /// Da spedire (o da ritentare a `next_at`).
    Pending,
    Sent,
    /// Finiti i ritentativi.
    Failed,
    /// Nessun server SMTP, né del tenant né della piattaforma: non si
    /// ritenta.
    NotConfigured,
}

/// Avviso email di un messaggio nuovo, nella coda persistente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicemailNotification {
    /// [`message_key`]: indice unico, un avviso per messaggio.
    pub key: String,
    pub mailbox: String,
    pub meta: MessageMeta,
    pub status: NotificationStatus,
    /// Tentativi già fatti.
    pub attempt: u32,
    /// Da quando è dovuto.
    pub next_at: DateTime,
    pub created_at: DateTime,
}

fn notifications(db: &Database) -> mongodb::Collection<VoicemailNotification> {
    db.collection::<VoicemailNotification>(VOICEMAIL_NOTIFICATIONS_COLLECTION)
}

/// Accoda l'avviso, dovuto subito. `true` se è nuovo, `false` se la chiave
/// c'era già (spedito, in coda o fallito: un messaggio non si avvisa due
/// volte, nemmeno dopo un riavvio).
pub async fn enqueue_notification(
    db: &Database,
    key: &str,
    mailbox: &str,
    meta: &MessageMeta,
) -> Result<bool, TelephonyError> {
    let now = DateTime::now();
    let notification = VoicemailNotification {
        key: key.to_string(),
        mailbox: mailbox.to_string(),
        meta: meta.clone(),
        status: NotificationStatus::Pending,
        attempt: 0,
        next_at: now,
        created_at: now,
    };
    match notifications(db).insert_one(notification).await {
        Ok(_) => Ok(true),
        Err(error) if is_duplicate_key_error(&error) => Ok(false),
        Err(error) => Err(TelephonyError::Db(error)),
    }
}

/// Le chiavi di `keys` che hanno già un avviso (in coda, spedito, fallito o
/// «non configurato»), con un solo `find {$in}`.
pub async fn notified_keys(
    db: &Database,
    keys: &[String],
) -> Result<std::collections::HashSet<String>, TelephonyError> {
    let mut found = std::collections::HashSet::new();
    if keys.is_empty() {
        return Ok(found);
    }
    let mut cursor = db
        .collection::<mongodb::bson::Document>(VOICEMAIL_NOTIFICATIONS_COLLECTION)
        .find(doc! { "key": { "$in": keys } })
        .projection(doc! { "_id": 0, "key": 1 })
        .await?;
    while let Some(row) = cursor.try_next().await? {
        if let Ok(key) = row.get_str("key") {
            found.insert(key.to_string());
        }
    }
    Ok(found)
}

/// Avvisi da spedire a `now`, dal più vecchio.
pub async fn due_notifications(
    db: &Database,
    now: DateTime,
) -> Result<Vec<VoicemailNotification>, TelephonyError> {
    let mut cursor = notifications(db)
        .find(doc! { "status": "pending", "next_at": { "$lte": now } })
        .sort(doc! { "next_at": 1, "key": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(notification) = cursor.try_next().await? {
        result.push(notification);
    }
    Ok(result)
}

async fn set_notification(
    db: &Database,
    key: &str,
    set: mongodb::bson::Document,
) -> Result<bool, TelephonyError> {
    let result = notifications(db)
        .update_one(doc! { "key": key }, doc! { "$set": set })
        .await?;
    Ok(result.matched_count > 0)
}

/// Invio riuscito. `false` se l'avviso non c'è.
pub async fn mark_sent(db: &Database, key: &str) -> Result<bool, TelephonyError> {
    set_notification(db, key, doc! { "status": "sent" }).await
}

/// Invio fallito: ritenta a `next_at`; `attempt` è il numero di tentativi
/// fatti.
pub async fn mark_retry(
    db: &Database,
    key: &str,
    attempt: u32,
    next_at: DateTime,
) -> Result<bool, TelephonyError> {
    set_notification(
        db,
        key,
        doc! { "status": "pending", "attempt": i64::from(attempt), "next_at": next_at },
    )
    .await
}

/// Ritentativi finiti: resta in archivio, visibile nel pannello.
pub async fn mark_failed(db: &Database, key: &str) -> Result<bool, TelephonyError> {
    set_notification(db, key, doc! { "status": "failed" }).await
}

/// Nessun server SMTP per il tenant: l'avviso resta «non configurato» e
/// non si ritenta.
pub async fn mark_not_configured(db: &Database, key: &str) -> Result<bool, TelephonyError> {
    set_notification(db, key, doc! { "status": "not_configured" }).await
}

/// L'avviso con la chiave `key`, se c'è.
pub async fn get_notification(
    db: &Database,
    key: &str,
) -> Result<Option<VoicemailNotification>, TelephonyError> {
    Ok(notifications(db).find_one(doc! { "key": key }).await?)
}
