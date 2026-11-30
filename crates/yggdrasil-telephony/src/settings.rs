//! Impostazioni del tenant (registro chiamate, fuso orario, lingua dei
//! messaggi di sistema): un solo documento `_id: "tenant"`. Nella stessa
//! collezione, documenti a parte per il server SMTP (`_id: "smtp"`) e il
//! modello dell'email degli avvisi (`_id: "email_template"`): restano fuori
//! da [`TenantSettings`], così la password SMTP non segue mai le impostazioni
//! verso REST e pannello. Il server SMTP della piattaforma è il documento
//! `_id: "smtp"` di `platform_config` nel database di controllo.

use crate::cdr::country::is_known_country;
use crate::cdr::store::set_retention;
use crate::error::TelephonyError;
use crate::voicemail::Secret;
use mongodb::Database;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

pub const SETTINGS_COLLECTION: &str = "tenant_settings";
const SETTINGS_ID: &str = "tenant";

/// Mesi di conservazione ammessi.
pub const RETENTION_RANGE: RangeInclusive<u8> = 1..=60;

/// Vista del percorso del registro chiamate predefinita del tenant (quella
/// degli utenti che non ne hanno scelta una). Stessi valori salvati di
/// `yggdrasil_auth::PathView`, da cui questo crate non dipende.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefaultPathView {
    /// Linea del tempo (predefinita).
    #[default]
    Timeline,
    /// Tabella dei passaggi.
    Table,
}

/// Lingua dei messaggi di sistema (core sounds di Asterisk) per le chiamate
/// del tenant: è il codice della cartella `sounds/{lingua}` del tarball di
/// Asterisk. Una lingua sconosciuta nel documento è un errore di lettura.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemLanguage {
    /// Italiano (predefinita).
    #[default]
    It,
    /// Inglese.
    En,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TenantSettings {
    pub cdr_retention_months: u8,
    pub mask_external_names: bool,
    /// ISO 3166-1 alpha-2 maiuscolo.
    pub default_country: String,
    /// Assente nei documenti salvati prima che esistesse: linea del tempo.
    #[serde(default)]
    pub cdr_default_path_view: DefaultPathView,
    /// Fuso orario IANA in cui si valutano gli orari. Assente nei documenti
    /// salvati prima che esistesse: [`DEFAULT_TIMEZONE`].
    #[serde(default = "default_timezone")]
    pub timezone: String,
    /// Assente nei documenti salvati prima che esistesse: italiano.
    #[serde(default)]
    pub language: SystemLanguage,
    /// Giorni di conservazione delle registrazioni (1-3650). Assente nei
    /// documenti salvati prima che esistesse: 30.
    #[serde(default = "default_recording_retention_days")]
    pub recording_retention_days: u16,
    /// Audio dell'avviso di registrazione, dalla libreria del tenant; assente:
    /// un bip.
    #[serde(default)]
    pub recording_announce_sound: Option<String>,
}

fn default_recording_retention_days() -> u16 {
    crate::recording::DEFAULT_RETENTION_DAYS
}

/// Fuso orario dei tenant esistenti e nuovi.
pub const DEFAULT_TIMEZONE: &str = "Europe/Rome";

fn default_timezone() -> String {
    DEFAULT_TIMEZONE.to_string()
}

impl Default for TenantSettings {
    fn default() -> Self {
        Self {
            cdr_retention_months: 3,
            mask_external_names: true,
            default_country: "IT".to_string(),
            cdr_default_path_view: DefaultPathView::Timeline,
            timezone: default_timezone(),
            language: SystemLanguage::It,
            recording_retention_days: default_recording_retention_days(),
            recording_announce_sound: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredSettings {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    settings: TenantSettings,
}

/// Impostazioni del tenant; i valori predefiniti se il documento manca.
pub async fn get_settings(db: &Database) -> Result<TenantSettings, TelephonyError> {
    let stored = db
        .collection::<StoredSettings>(SETTINGS_COLLECTION)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await?;
    Ok(stored.map(|s| s.settings).unwrap_or_default())
}

/// Nome IANA canonico del fuso (`europe/rome` diventa `Europe/Rome`):
/// la ricerca di `jiff` ignora le maiuscole, Asterisk no. Rifiuta i fusi
/// sconosciuti e quelli senza nome IANA (`Etc/Unknown`, fusi fissi).
pub fn canonical_timezone(name: &str) -> Result<String, TelephonyError> {
    jiff::tz::TimeZone::get(name)
        .ok()
        .and_then(|zone| zone.iana_name().map(str::to_string))
        .filter(|canonical| canonical != "Etc/Unknown")
        .ok_or_else(|| TelephonyError::InvalidValue(format!("fuso orario sconosciuto: '{name}'")))
}

/// Valida, salva e applica la nuova conservazione all'indice TTL.
pub async fn update_settings(
    db: &Database,
    settings: &TenantSettings,
) -> Result<(), TelephonyError> {
    if !RETENTION_RANGE.contains(&settings.cdr_retention_months) {
        return Err(TelephonyError::InvalidValue(format!(
            "conservazione fuori intervallo ({}-{} mesi)",
            RETENTION_RANGE.start(),
            RETENTION_RANGE.end()
        )));
    }
    if !crate::recording::retention_days_valid(settings.recording_retention_days) {
        return Err(TelephonyError::InvalidValue(format!(
            "conservazione delle registrazioni fuori intervallo ({}-{} giorni)",
            crate::recording::RETENTION_DAYS_RANGE.start(),
            crate::recording::RETENTION_DAYS_RANGE.end()
        )));
    }
    if !is_known_country(&settings.default_country) {
        return Err(TelephonyError::InvalidValue(
            "Paese predefinito sconosciuto".to_string(),
        ));
    }
    let timezone = canonical_timezone(&settings.timezone)?;
    let stored = StoredSettings {
        id: SETTINGS_ID.to_string(),
        settings: TenantSettings {
            timezone,
            ..settings.clone()
        },
    };
    db.collection::<StoredSettings>(SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": SETTINGS_ID }, &stored)
        .upsert(true)
        .await?;
    set_retention(db, settings.cdr_retention_months).await
}

/// Documento del server SMTP del tenant, in [`SETTINGS_COLLECTION`].
const SMTP_ID: &str = "smtp";
/// Documento del modello dell'email del tenant, in [`SETTINGS_COLLECTION`].
const EMAIL_TEMPLATE_ID: &str = "email_template";
/// Collezione della configurazione della piattaforma (database di
/// controllo): il server SMTP della piattaforma è il documento `_id: "smtp"`.
pub const PLATFORM_CONFIG_COLLECTION: &str = "platform_config";

/// Sicurezza della connessione SMTP.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SmtpSecurity {
    /// Connessione in chiaro promossa con `STARTTLS`, obbligatorio
    /// (predefinita).
    #[default]
    StartTls,
    /// TLS dalla connessione (di solito porta 465).
    Tls,
    /// Nessuna cifratura.
    None,
}

/// Server SMTP che spedisce gli avvisi dei messaggi vocali: del tenant o
/// della piattaforma. La password è un [`Secret`]: non compare in `Debug`,
/// nei log né in REST.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: SmtpSecurity,
    /// Vuoto: nessuna autenticazione.
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: Secret,
    /// Indirizzo del mittente.
    pub from: String,
}

/// Regole del server SMTP: host senza spazi, porta diversa da 0, mittente
/// con una sola `@` e senza caratteri di controllo.
pub fn smtp_validation(settings: &SmtpSettings) -> Result<(), TelephonyError> {
    let host_ok = !settings.host.is_empty()
        && settings.host.len() <= 253
        && settings
            .host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    if !host_ok {
        return Err(TelephonyError::InvalidValue(
            "server SMTP: host non valido".to_string(),
        ));
    }
    if settings.port == 0 {
        return Err(TelephonyError::InvalidValue(
            "server SMTP: porta non valida".to_string(),
        ));
    }
    let from_ok = settings.from.len() <= 254
        && !settings
            .from
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        && settings
            .from
            .split_once('@')
            .is_some_and(|(local, domain)| {
                !local.is_empty() && !domain.is_empty() && !domain.contains('@')
            });
    if !from_ok {
        return Err(TelephonyError::InvalidValue(
            "server SMTP: mittente non valido".to_string(),
        ));
    }
    if settings.user.chars().any(char::is_control) {
        return Err(TelephonyError::InvalidValue(
            "server SMTP: utente non valido".to_string(),
        ));
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct StoredSmtp {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    settings: SmtpSettings,
}

async fn get_smtp_in(
    db: &Database,
    collection: &str,
) -> Result<Option<SmtpSettings>, TelephonyError> {
    let stored = db
        .collection::<StoredSmtp>(collection)
        .find_one(doc! { "_id": SMTP_ID })
        .await?;
    Ok(stored.map(|s| s.settings))
}

async fn set_smtp_in(
    db: &Database,
    collection: &str,
    settings: &SmtpSettings,
) -> Result<(), TelephonyError> {
    smtp_validation(settings)?;
    let stored = StoredSmtp {
        id: SMTP_ID.to_string(),
        settings: settings.clone(),
    };
    db.collection::<StoredSmtp>(collection)
        .replace_one(doc! { "_id": SMTP_ID }, &stored)
        .upsert(true)
        .await?;
    Ok(())
}

async fn clear_smtp_in(db: &Database, collection: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<StoredSmtp>(collection)
        .delete_one(doc! { "_id": SMTP_ID })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Server SMTP del tenant, se c'è.
pub async fn get_tenant_smtp(db: &Database) -> Result<Option<SmtpSettings>, TelephonyError> {
    get_smtp_in(db, SETTINGS_COLLECTION).await
}

/// Valida ([`smtp_validation`]) e salva il server SMTP del tenant.
pub async fn set_tenant_smtp(db: &Database, settings: &SmtpSettings) -> Result<(), TelephonyError> {
    set_smtp_in(db, SETTINGS_COLLECTION, settings).await
}

/// Toglie il server SMTP del tenant: si userà quello della piattaforma.
/// `false` se non c'era.
pub async fn clear_tenant_smtp(db: &Database) -> Result<bool, TelephonyError> {
    clear_smtp_in(db, SETTINGS_COLLECTION).await
}

/// Server SMTP della piattaforma, se c'è. `control` è il database di
/// controllo.
pub async fn get_platform_smtp(control: &Database) -> Result<Option<SmtpSettings>, TelephonyError> {
    get_smtp_in(control, PLATFORM_CONFIG_COLLECTION).await
}

/// Valida e salva il server SMTP della piattaforma.
pub async fn set_platform_smtp(
    control: &Database,
    settings: &SmtpSettings,
) -> Result<(), TelephonyError> {
    set_smtp_in(control, PLATFORM_CONFIG_COLLECTION, settings).await
}

/// Toglie il server SMTP della piattaforma. `false` se non c'era.
pub async fn clear_platform_smtp(control: &Database) -> Result<bool, TelephonyError> {
    clear_smtp_in(control, PLATFORM_CONFIG_COLLECTION).await
}

/// Modello dell'email di avviso di un messaggio vocale, per tenant. Oggetto
/// e corpo accettano i segnaposti `{mailbox}`, `{caller}`, `{duration}` e
/// `{date}` ([`render_template`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailTemplate {
    pub subject: String,
    pub body: String,
}

/// Oggetto del modello predefinito.
pub const DEFAULT_EMAIL_SUBJECT: &str = "Nuovo messaggio vocale nella casella {mailbox}";
/// Corpo del modello predefinito.
pub const DEFAULT_EMAIL_BODY: &str = "Hai un nuovo messaggio vocale nella casella {mailbox}.\n\
\n\
Chiamante: {caller}\n\
Durata: {duration}\n\
Ricevuto il: {date}\n\
\n\
Il messaggio resta nella casella: puoi ascoltarlo dal telefono o dal pannello.\n";

impl Default for EmailTemplate {
    /// Il modello predefinito, in italiano.
    fn default() -> Self {
        Self {
            subject: DEFAULT_EMAIL_SUBJECT.to_string(),
            body: DEFAULT_EMAIL_BODY.to_string(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredTemplate {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    template: EmailTemplate,
}

/// Modello dell'email del tenant; il predefinito se non ne ha salvato uno.
pub async fn get_email_template(db: &Database) -> Result<EmailTemplate, TelephonyError> {
    let stored = db
        .collection::<StoredTemplate>(SETTINGS_COLLECTION)
        .find_one(doc! { "_id": EMAIL_TEMPLATE_ID })
        .await?;
    Ok(stored.map(|s| s.template).unwrap_or_default())
}

/// Salva il modello dell'email del tenant. L'oggetto non può essere vuoto.
pub async fn set_email_template(
    db: &Database,
    template: &EmailTemplate,
) -> Result<(), TelephonyError> {
    if template.subject.trim().is_empty() {
        return Err(TelephonyError::InvalidValue(
            "modello dell'email: oggetto vuoto".to_string(),
        ));
    }
    let stored = StoredTemplate {
        id: EMAIL_TEMPLATE_ID.to_string(),
        template: template.clone(),
    };
    db.collection::<StoredTemplate>(SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": EMAIL_TEMPLATE_ID }, &stored)
        .upsert(true)
        .await?;
    Ok(())
}

/// Valori dei segnaposti di un avviso. Il chiamante non compare in `Debug`.
#[derive(Clone, PartialEq)]
pub struct EmailMeta {
    /// Numero della casella (`{mailbox}`).
    pub mailbox: String,
    /// `callerid` del messaggio (`{caller}`).
    pub caller: String,
    /// Durata in secondi (`{duration}`, scritta `m:ss`).
    pub duration_s: u32,
    /// Ora di arrivo nel fuso del tenant (`{date}`, scritta `GG/MM/AAAA hh:mm`).
    pub received: jiff::Zoned,
}

impl std::fmt::Debug for EmailMeta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailMeta")
            .field("mailbox", &"***")
            .field("caller", &"***")
            .field("duration_s", &self.duration_s)
            .field("received", &self.received)
            .finish()
    }
}

/// Sostituisce i segnaposti in un solo passaggio: un valore che contiene a
/// sua volta un segnaposto (un chiamante che si chiama `{date}`) resta com'è.
/// Un segnaposto sconosciuto resta nel testo.
fn fill(text: &str, values: &[(&str, &str)]) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let tail = &rest[start..];
        for (name, value) in values {
            if let Some(after) = tail.strip_prefix(name) {
                result.push_str(value);
                rest = after;
                continue 'outer;
            }
        }
        result.push('{');
        rest = &tail[1..];
    }
    result.push_str(rest);
    result
}

/// Oggetto e corpo dell'avviso dal modello. Nell'oggetto i caratteri di
/// controllo (a capo compresi) diventano spazi: finisce in un'intestazione.
pub fn render_template(template: &EmailTemplate, meta: &EmailMeta) -> (String, String) {
    let duration = format!("{}:{:02}", meta.duration_s / 60, meta.duration_s % 60);
    let date = meta.received.strftime("%d/%m/%Y %H:%M").to_string();
    let values = [
        ("{mailbox}", meta.mailbox.as_str()),
        ("{caller}", meta.caller.as_str()),
        ("{duration}", duration.as_str()),
        ("{date}", date.as_str()),
    ];
    let subject = fill(&template.subject, &values)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    (subject, fill(&template.body, &values))
}
