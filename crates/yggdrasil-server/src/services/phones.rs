//! Telefoni e provisioning del tenant, e impostazioni di piattaforma del
//! provisioning (Fase 3, pezzo 1, spec §10, §11 e §14). Lo usano la REST
//! (`provisioning::rest`), le pagine e la TUI.
//!
//! Il chiamante ha già verificato il permesso del modulo `Phones` (o
//! l'accesso di piattaforma) e passa chi è: `user` è l'id dell'utente del
//! tenant per l'audit. Le scritture riuscite vanno nell'audit; se l'audit
//! non si scrive resta un `warn` e la modifica vale comunque, come per la
//! sicurezza di piattaforma.
//!
//! Il token e la password SIP non escono mai da qui, salvo l'URL con il
//! token per chi ha `Phones: Scrittura` ([`settings`] con `can_write`).
//! Dopo ogni operazione che cambia i token o la piattaforma l'indice del
//! provisioning si aggiorna subito ([`refresh_tenant`], `set_platform`):
//! un token nuovo fuori dall'indice darebbe 404 ai telefoni e conterebbe
//! come scansione. L'aggiornamento viene dopo il salvataggio e l'audit; se
//! non riesce resta un `warn` e il giro dei 60 s ricostruisce l'indice.

use super::{ServiceError, audit, non_empty, platform_audit};
use crate::provisioning::profile::{
    FirmwareContext, PhoneFileError, TenantNames, apply_template, custom_part_file,
    render_phone_file,
};
use crate::provisioning::render::RenderFailure;
use crate::provisioning::{BuiltProfile, KeysOrigin, SIP_PORT, build_profile, refresh_tenant};
use crate::services::security::PlatformCtx;
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize, Serializer};
use utoipa::ToSchema;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::custom::{
    TemplateError, TemplateMode, check_source, sample_profile,
};
use yggdrasil_telephony::provisioning::dhcp::{DhcpHint, TftpTarget, dhcp_guide};
use yggdrasil_telephony::provisioning::directory::store::{
    self as directory_store, load_directory_settings, validate_directory_settings,
};
use yggdrasil_telephony::provisioning::directory::{
    DirectoryLinks, DirectoryList, DirectorySettings, LastDirectory,
};
use yggdrasil_telephony::provisioning::file_templates::{self as file_store, FileTemplate};
use yggdrasil_telephony::provisioning::{
    self as prov, DeviceKind, EffectiveSettings, ExtraLine, FetchScheme, FilePart, FirmwareChoice,
    FirmwareSource, FirmwareStatus, FirmwareWarning, Key, KeyTemplate, KeyWarning, LastFetch,
    MODELS, Mac, ModelInfo, Phone, PhoneInput, PhoneOverrides, PhoneProfile, PlatformProvisioning,
    ProvLanguage, ProvisioningSettings, RefusedFetch, RefusedReason, RequestedFile, ResolvedKey,
    Ringtone, SettingsInput, TimeFormat, Transport, Vendor, check_phone_transport, effective,
    effective_settings, find_model, firmware_from_user_agent, firmware_status, key_context,
    masked_profile, model_from_user_agent, parse_file_name, provisioning_url, template_id,
    validate_keys, validate_version, vendor_hint,
};
use yggdrasil_telephony::security::Cidr;
use yggdrasil_telephony::sip_tls::{Srtp, load_sip_tls};

// Servizi `patch*` della v1 (pezzo 8a, spec §24): moduli figli, così vedono i
// privati di questo; ognuno lo scrive un task diverso.
mod phone_patch;
mod platform_patch;
mod settings_patch;
pub use phone_patch::*;
pub use platform_patch::*;
pub use settings_patch::*;

/// Token mascherato nell'URL mostrato senza `Phones: Scrittura`.
pub const MASKED_TOKEN: &str = "********";

/// Soggetto dell'audit delle impostazioni del tenant.
pub const SETTINGS_SUBJECT: &str = "impostazioni";
/// Soggetto dell'audit di una rotazione con il periodo di grazia.
pub const ROTATE_GRACE_SUBJECT: &str = "grazia 7 giorni";
/// Soggetto dell'audit di una rotazione immediata.
pub const ROTATE_IMMEDIATE_SUBJECT: &str = "immediata";

// ------------------------------------------------------------- tipi ----

/// Data in RFC 3339 nel JSON (REST e canale della TUI).
fn date<S: Serializer>(at: &Option<DateTime>, s: S) -> Result<S::Ok, S::Error> {
    match at.and_then(|at| at.try_to_rfc3339_string().ok()) {
        Some(text) => s.serialize_some(&text),
        None => s.serialize_none(),
    }
}

/// Riga dell'elenco dei telefoni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PhoneRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub vendor: Vendor,
    pub model: String,
    pub extension: Option<String>,
    pub label: Option<String>,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub last_fetch_at: Option<DateTime>,
    pub last_fetch_ip: Option<String>,
    pub last_fetch_scheme: Option<FetchScheme>,
    /// Ultimo scaricamento della directory (pezzo 8).
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub last_directory_at: Option<DateTime>,
}

/// Avviso della pagina del telefono. Quelli del pezzo 1 sono stringhe nel
/// JSON; quelli dei tasti ([`KeyWarning`]) oggetti con `type`, posizione e
/// motivo (`tasto_orfano`, `linea_senza_interno`, `modulo_non_montato`,
/// `codice_coda_senza_code`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub enum PhoneWarning {
    /// La piattaforma non ha configurato il provisioning (o manca l'host SIP).
    #[serde(rename = "provisioning_spento")]
    ProvisioningOff,
    /// L'ultimo scaricamento è arrivato in HTTP in chiaro.
    #[serde(rename = "scaricato_in_http")]
    FetchedOverHttp,
    /// L'ultimo scaricamento viene da un IP fuori dalle «Reti ammesse»
    /// dell'interno: il telefono non potrà registrarsi.
    #[serde(rename = "fuori_reti_ammesse")]
    OutsideAllowedNetworks,
    /// Il telefono non ha ancora scaricato la configurazione.
    #[serde(rename = "mai_scaricato")]
    NeverFetched,
    /// Il file personalizzato del modello non funziona per questo telefono:
    /// riceve il file generato (spec §8.7). Il messaggio non c'è: chi ha
    /// solo `Lettura` non vede la sorgente.
    #[serde(rename = "file_personalizzato_non_valido")]
    TemplateInvalid,
    /// Il file del telefono (con TLS o SRTP) è stato rifiutato in HTTP in
    /// chiaro e non c'è uno scaricamento HTTPS più recente (spec §11).
    #[serde(rename = "cifrato_rifiutato_in_chiaro")]
    SecureConfigRefused,
    /// Nessun SAN del certificato attivo copre l'host SIP di una linea
    /// `tls`: il telefono rifiuterà il server (spec §10.3).
    #[serde(rename = "certificato_non_copre_host")]
    CertificateHostMismatch,
    /// L'ultimo scaricamento della directory era tagliato dal limite
    /// (pezzo 8, spec §11).
    #[serde(rename = "rubrica_tagliata")]
    DirectoryTruncated,
    /// Directory accesa e configurazione scaricata dopo l'accensione, ma
    /// la directory mai: formato non supportato dal firmware o URL bloccato.
    #[serde(rename = "rubrica_mai_scaricata")]
    DirectoryNeverFetched,
    /// Un tasto saltato (o un codice di coda senza code) nella risoluzione.
    #[serde(untagged)]
    Key(KeyWarning),
    /// La versione desiderata del firmware non è nella libreria
    /// (`{"type": "firmware_mancante", "version": …}`).
    #[serde(untagged)]
    Firmware(FirmwareWarning),
}

/// File personalizzato del modello del telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileTemplateKind {
    None,
    Extra,
    Replace,
}

impl From<TemplateMode> for FileTemplateKind {
    fn from(mode: TemplateMode) -> Self {
        match mode {
            TemplateMode::Extra => FileTemplateKind::Extra,
            TemplateMode::Replace => FileTemplateKind::Replace,
        }
    }
}

/// Firmware del telefono (spec §9.5): versione desiderata e sua origine,
/// versione letta dallo User-Agent dell'ultimo scaricamento, stato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FirmwareDetail {
    pub desired: Option<String>,
    pub source: FirmwareSource,
    pub current: Option<String>,
    pub status: FirmwareStatus,
}

/// Da dove vengono i tasti del telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum KeysSource {
    /// Il modello dei tasti del tenant.
    Template,
    /// I tasti propri del telefono.
    Custom,
    /// Nessun tasto gestito: il file non ne scrive.
    None,
}

impl From<KeysOrigin> for KeysSource {
    fn from(origin: KeysOrigin) -> Self {
        match origin {
            KeysOrigin::Template => KeysSource::Template,
            KeysOrigin::Custom => KeysSource::Custom,
            KeysOrigin::None => KeysSource::None,
        }
    }
}

/// Modulo di espansione di un modello del catalogo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ExpansionRow {
    pub name: String,
    pub keys: u16,
    pub max_modules: u8,
}

/// Modello del catalogo (`GET /{slug}/phones/models`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ModelRow {
    pub vendor: Vendor,
    pub model: String,
    pub kind: DeviceKind,
    pub lines: u8,
    pub keys: u16,
    /// Posizioni (1…`line_keys`) che accettano un tasto «linea».
    pub line_keys: u16,
    pub expansion: Option<ExpansionRow>,
}

/// I tasti seguono il modello del tenant o sono propri del telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum KeysMode {
    Inherit,
    Custom,
}

/// Tasto risolto come lo scrive il file.
pub type ResolvedKeyRow = ResolvedKey;

/// Tasti del telefono: quelli salvati (del modello del tenant con
/// `inherit`, propri con `custom`), quelli che il file scrive e gli avvisi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PhoneKeysView {
    pub mode: KeysMode,
    pub keys: Vec<Key>,
    pub effective: Vec<ResolvedKeyRow>,
    pub warnings: Vec<KeyWarning>,
}

/// Corpo di `PUT /{slug}/phones/{mac}/keys`: `{"mode": "inherit"}` o
/// `{"mode": "custom", "keys": [...]}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct KeysInput {
    pub mode: KeysMode,
    #[serde(default)]
    pub keys: Option<Vec<Key>>,
}

/// Modello dei tasti del tenant nell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TemplateRow {
    pub vendor: Vendor,
    pub model: String,
    /// Tasti configurati.
    pub keys: usize,
    /// Telefoni di quel modello che seguono il modello (`inherit`).
    pub phones: usize,
}

/// Modello dei tasti del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TemplateView {
    pub vendor: Vendor,
    pub model: String,
    pub keys: Vec<Key>,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub updated_at: Option<DateTime>,
}

/// Ultimo scaricamento come lo mostra il dettaglio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FetchView {
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub at: Option<DateTime>,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    pub scheme: FetchScheme,
}

/// Ultima richiesta rifiutata: fuori dalle reti del tenant (`reason`
/// assente) o configurazione cifrata in HTTP in chiaro
/// (`secure_config_over_http`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RefusedView {
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub at: Option<DateTime>,
    pub ip: String,
    pub reason: Option<RefusedReason>,
}

/// SRTP di una linea come nel JSON (`off`, `optional`, `mandatory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SrtpView {
    Off,
    Optional,
    Mandatory,
}

impl From<Srtp> for SrtpView {
    fn from(srtp: Srtp) -> Self {
        match srtp {
            Srtp::Off => SrtpView::Off,
            Srtp::Optional => SrtpView::Optional,
            Srtp::Mandatory => SrtpView::Mandatory,
        }
    }
}

/// Linea con un interno come la scrive il file del telefono: trasporto,
/// porta e SRTP effettivi (spec §10.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct LineView {
    pub line: u8,
    pub extension: String,
    pub transport: Transport,
    pub port: u16,
    pub srtp: SrtpView,
}

/// Ultimo scaricamento della directory come lo mostra il dettaglio (pezzo
/// 8): mai il testo cercato, nomi o numeri; mai `last_personal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DirectoryFetchView {
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub at: Option<DateTime>,
    pub ip: String,
    /// `yealink`, `snom_tbook`, `snom_minibrowser`, `grandstream`, `fanvil`,
    /// `poly`, `json`.
    pub format: String,
    pub scheme: FetchScheme,
    /// Voci degli elenchi interni e rubrica.
    pub entries: u32,
    pub truncated: bool,
    pub search: bool,
    pub unchanged: bool,
}

/// Un URL della directory servito al telefono, con il token a `<token>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DirectoryUrlView {
    /// Nome del file (`yealink-rubrica.xml`, `directory.json`…).
    pub name: String,
    pub url: String,
}

/// Directory del telefono: i formati che riceve (spec §13.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PhoneDirectoryView {
    pub formats: Vec<DirectoryUrlView>,
}

fn last_directory_view(last: Option<LastDirectory>) -> Option<DirectoryFetchView> {
    last.map(|d| DirectoryFetchView {
        at: Some(d.at),
        ip: d.ip,
        format: d.format,
        scheme: d.scheme,
        entries: d.entries,
        truncated: d.truncated,
        search: d.search,
        unchanged: d.unchanged,
    })
}

/// URL della directory del profilo, già mascherati: elenchi, tbook Snom,
/// URL unico del produttore (o menu Snom) e JSON.
fn directory_urls(vendor: Vendor, links: &DirectoryLinks) -> Vec<DirectoryUrlView> {
    let mut urls: Vec<String> = links.lists.iter().map(|(_, url)| url.clone()).collect();
    if vendor == Vendor::Snom {
        urls.push(format!("{}/snom-tbook.xml", links.dir_url()));
    }
    urls.extend(links.single.clone());
    urls.push(links.json_url.clone());
    urls.into_iter()
        .map(|url| DirectoryUrlView {
            name: url.rsplit('/').next().unwrap_or_default().to_string(),
            url,
        })
        .collect()
}

fn last_fetch_view(fetch: Option<LastFetch>) -> Option<FetchView> {
    fetch.map(|f| FetchView {
        at: Some(f.at),
        ip: f.ip,
        file: f.file,
        user_agent: f.user_agent,
        scheme: f.scheme,
    })
}

fn refused_view(refused: Option<RefusedFetch>) -> Option<RefusedView> {
    refused.map(|r| RefusedView {
        at: Some(r.at),
        ip: r.ip,
        reason: r.reason,
    })
}

/// Dettaglio del telefono: la riga, il trasporto, l'ultimo scaricamento
/// completo, l'ultimo rifiuto per le reti del tenant e gli avvisi (in
/// quest'ordine: spento, HTTP, reti ammesse, mai scaricato, poi quelli dei
/// tasti); linee in più, moduli, override, impostazioni effettive e origine
/// dei tasti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhoneDetail {
    pub phone: PhoneRow,
    pub transport: Transport,
    pub last_fetch: Option<FetchView>,
    pub last_refused: Option<RefusedView>,
    pub warnings: Vec<PhoneWarning>,
    /// Linee con un interno, la linea 1 per prima, con trasporto, porta e
    /// SRTP effettivi.
    pub lines: Vec<LineView>,
    pub extra_lines: Vec<ExtraLine>,
    pub expansion_modules: u8,
    pub overrides: PhoneOverrides,
    /// Impostazioni che il file scrive: override, poi tenant, poi predefinito.
    pub effective: EffectiveSettings,
    pub keys_source: KeysSource,
    /// File personalizzato del modello (`none`, `extra`, `replace`).
    pub file_template: FileTemplateKind,
    pub firmware: FirmwareDetail,
    /// Ultimo scaricamento della directory (pezzo 8); mai `last_personal`.
    pub last_directory: Option<DirectoryFetchView>,
    /// Formati della directory serviti al telefono; `None` con la directory
    /// spenta (e per Gigaset).
    pub directory: Option<PhoneDirectoryView>,
}

/// Impostazioni del provisioning del tenant come le vede la pagina.
/// `Debug` è scritto a mano: mai il token nei log (spec §4 e §9.6).
#[derive(Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ProvisioningView {
    /// `<public_url>/_prov/<token>/`, con il token a [`MASKED_TOKEN`] senza
    /// `Phones: Scrittura`; `None` con il provisioning spento.
    pub url: Option<String>,
    pub url_masked: bool,
    /// `tftp://<sip_host effettivo>:<porta>/<token>/`, con il token mascherato
    /// come `url`; `None` con il TFTP spento o il provisioning spento.
    pub tftp_url: Option<String>,
    /// Guida DHCP (spec §11) con gli stessi URL, mascherati come `url`;
    /// vuota con il provisioning spento.
    pub dhcp: Vec<DhcpHint>,
    pub enabled: bool,
    /// Fine della validità del token precedente, se è ancora valido.
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub previous_until: Option<DateTime>,
    /// Host SIP del tenant (prevale su quello di piattaforma).
    pub sip_host: Option<String>,
    pub resync_min: u32,
    pub language: ProvLanguage,
    pub networks: Vec<String>,
    /// Fuso dei telefoni; `None`: quello del tenant.
    pub timezone: Option<String>,
    /// `None`: il file non scrive il formato dell'ora.
    pub time_format: Option<TimeFormat>,
    pub ringtone: Ringtone,
}

/// URL TFTP senza il percorso (`tftp://host:porta/***/`), per i `Debug`.
fn mask_tftp_url(url: &str) -> String {
    match url
        .split_once("://")
        .map(|(scheme, rest)| (scheme, rest.split('/').next()))
    {
        Some((scheme, Some(authority))) => format!("{scheme}://{authority}/***/"),
        _ => "***".to_string(),
    }
}

impl std::fmt::Debug for ProvisioningView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisioningView")
            .field("url", &self.url.as_deref().map(prov::mask_url))
            .field("url_masked", &self.url_masked)
            .field("tftp_url", &self.tftp_url.as_deref().map(mask_tftp_url))
            .field(
                "dhcp",
                &self.dhcp.iter().map(|h| h.option).collect::<Vec<_>>(),
            )
            .field("enabled", &self.enabled)
            .field("previous_until", &self.previous_until)
            .field("sip_host", &self.sip_host)
            .field("resync_min", &self.resync_min)
            .field("language", &self.language)
            .field("networks", &self.networks)
            .field("timezone", &self.timezone)
            .field("time_format", &self.time_format)
            .field("ringtone", &self.ringtone)
            .finish()
    }
}

/// Telefono sconosciuto, con i suggerimenti per il form «Aggiungi».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct UnknownRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    /// Dal nome del file chiesto (o dal modello dello User-Agent): un
    /// suggerimento, non una prova.
    pub vendor_hint: Option<Vendor>,
    pub model_hint: Option<String>,
    pub ip: String,
    pub user_agent: String,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub first_seen: Option<DateTime>,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub last_seen: Option<DateTime>,
    pub count: u32,
}

fn row(phone: &Phone) -> PhoneRow {
    PhoneRow {
        mac: phone.mac.display(),
        vendor: phone.vendor,
        model: phone.model.clone(),
        extension: phone.extension.clone(),
        label: phone.label.clone(),
        last_fetch_at: phone.last_fetch.as_ref().map(|f| f.at),
        last_fetch_ip: phone.last_fetch.as_ref().map(|f| f.ip.clone()),
        last_fetch_scheme: phone.last_fetch.as_ref().map(|f| f.scheme),
        last_directory_at: phone.last_directory.as_ref().map(|d| d.at),
    }
}

// ------------------------------------------------------------ errori ----

fn internal(error: TelephonyError) -> ServiceError {
    ServiceError::internal(error)
}

/// MAC del percorso: uno non valido non indica nessun telefono (404).
fn path_mac(mac: &str) -> Result<Mac, ServiceError> {
    Mac::parse(mac).map_err(|_| ServiceError::NotFound)
}

/// Controlli di forma dell'input, con il campo responsabile.
fn validate_input(input: &PhoneInput) -> Result<Mac, ServiceError> {
    let invalid = |field, error: TelephonyError| ServiceError::Invalid {
        field,
        message: match error {
            TelephonyError::InvalidValue(message) => message,
            other => other.to_string(),
        },
    };
    let mac = Mac::parse(&input.mac).map_err(|error| invalid("mac", error))?;
    let Some(model) = find_model(input.vendor, &input.model) else {
        return Err(input
            .validate()
            .err()
            .map_or(ServiceError::Internal, |error| invalid("model", error)));
    };
    // Un campo alla volta, per dire quale è sbagliato.
    PhoneInput {
        expansion_modules: None,
        ..input.clone()
    }
    .validate_lines(model)
    .map_err(|error| invalid("extra_lines", error))?;
    PhoneInput {
        extra_lines: None,
        ..input.clone()
    }
    .validate_lines(model)
    .map_err(|error| invalid("expansion_modules", error))?;
    if let Some(overrides) = &input.overrides {
        overrides
            .validate()
            .map_err(|error| invalid("overrides", error))?;
    }
    input.validate().map_err(|error| invalid("label", error))?;
    Ok(mac)
}

/// Errori dell'archivio in scrittura di un telefono. `invalid_field` è il
/// campo di un `InvalidValue`: `mac` alla creazione, `model` alla modifica
/// (quello che non ci sta più nel modello: linee, moduli, tasti propri).
fn write_error(error: TelephonyError, invalid_field: &'static str) -> ServiceError {
    match error {
        // L'interno citato non esiste.
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "extension",
            message,
        },
        // L'interno ha già tutti i telefoni che può avere.
        TelephonyError::ExtensionFull(message) => ServiceError::Conflict {
            field: "extension",
            message,
        },
        // Il MAC è già nell'inventario.
        TelephonyError::Conflict(message) => ServiceError::Conflict {
            field: "mac",
            message,
        },
        TelephonyError::InvalidValue(message) => ServiceError::Invalid {
            field: invalid_field,
            message,
        },
        other => internal(other),
    }
}

/// Aggiorna subito l'indice dei token del tenant dopo una modifica già
/// salvata. Un errore non annulla la modifica e non arriva al chiamante: resta
/// un `warn` e il giro di [`crate::provisioning::index::REFRESH_EVERY`]
/// ricostruisce comunque l'indice.
async fn refresh_index(state: &AppState, tenant: &TenantContext) {
    if let Err(error) = refresh_tenant(state, tenant.slug.as_str()).await {
        tracing::warn!(
            "indice del provisioning del tenant {} non aggiornato: {error:?}",
            tenant.slug.as_str()
        );
    }
}

/// Audit del tenant dopo una modifica già applicata.
async fn record(tenant: &TenantContext, user: &str, action: &str, subject: &str) {
    if let Err(error) = audit::record(&tenant.db, user, action, subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, utente {user}): {error:?}");
    }
}

/// Input senza campi vuoti: interno ed etichetta vuoti valgono `None`.
fn cleaned(mut input: PhoneInput) -> PhoneInput {
    input.extension = non_empty(input.extension.map(|e| e.trim().to_string()));
    input
}

// ---------------------------------------------------------- telefoni ----

/// Tutti i telefoni del tenant, per MAC.
pub async fn list(state: &AppState, tenant: &TenantContext) -> Result<Vec<PhoneRow>, ServiceError> {
    let _ = state;
    Ok(prov::list_phones(&tenant.db)
        .await
        .map_err(internal)?
        .iter()
        .map(row)
        .collect())
}

/// Telefoni assegnati all'interno `number` (pagina dell'interno).
pub async fn phones_of_extension(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Vec<PhoneRow>, ServiceError> {
    let _ = state;
    Ok(prov::phones_of_extension(&tenant.db, number)
        .await
        .map_err(internal)?
        .iter()
        .map(row)
        .collect())
}

/// Impostazioni del tenant; alla prima lettura le crea e mette subito il
/// token nell'indice.
async fn tenant_settings(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<ProvisioningSettings, ServiceError> {
    if let Some(settings) = prov::peek_settings(&tenant.db).await.map_err(internal)? {
        return Ok(settings);
    }
    let settings = prov::load_settings(&tenant.db).await.map_err(internal)?;
    refresh_index(state, tenant).await;
    Ok(settings)
}

/// `ip` fuori da tutte le reti (una rete illeggibile non ammette nessuno).
fn outside(networks: &[String], ip: &str) -> bool {
    let Ok(ip) = ip.parse::<std::net::IpAddr>() else {
        return true;
    };
    !networks
        .iter()
        .filter_map(|network| Cidr::parse(network).ok())
        .any(|network| network.contains(ip))
}

/// Modello del catalogo del telefono: fuori catalogo è un errore interno
/// (l'archivio lo impedisce).
fn model_of(phone: &Phone) -> Result<&'static ModelInfo, ServiceError> {
    find_model(phone.vendor, &phone.model).ok_or_else(|| {
        ServiceError::internal(format!(
            "il telefono {} ha un modello fuori catalogo",
            phone.mac.display()
        ))
    })
}

/// Profilo del telefono come lo genererebbe la rotta pubblica. Con il
/// provisioning spento l'URL e l'host SIP mancanti restano vuoti.
async fn profile(
    state: &AppState,
    tenant: &TenantContext,
    phone: &Phone,
    settings: &ProvisioningSettings,
) -> Result<BuiltProfile, ServiceError> {
    let firmware = firmware_context(state, tenant).await?;
    profile_with(state, tenant, &firmware, phone, settings).await
}

/// Scelte dei firmware del tenant, predefiniti e libreria.
async fn firmware_context(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<FirmwareContext, ServiceError> {
    FirmwareContext::load(&state.mongo.control(), &tenant.db)
        .await
        .map_err(internal)
}

/// URL pubblico e host SIP del tenant; con il provisioning spento quelli
/// che ci sono (o vuoti).
fn addresses(state: &AppState, settings: &ProvisioningSettings) -> (String, String) {
    let platform = state.provisioning.platform();
    match effective(&platform, settings) {
        Some(on) => (on.public_url, on.sip_host),
        None => (
            platform.public_url.clone().unwrap_or_default(),
            settings
                .sip_host
                .clone()
                .or(platform.sip_host.clone())
                .unwrap_or_default(),
        ),
    }
}

async fn profile_with(
    state: &AppState,
    tenant: &TenantContext,
    firmware: &FirmwareContext,
    phone: &Phone,
    settings: &ProvisioningSettings,
) -> Result<BuiltProfile, ServiceError> {
    let model = model_of(phone)?;
    let (public_url, sip_host) = addresses(state, settings);
    build_profile(
        &tenant.db,
        firmware,
        phone,
        model,
        &sip_host,
        provisioning_url(&public_url, &settings.token),
        settings,
    )
    .await
    .map_err(internal)
}

/// Nome del tenant per la variabile `tenant.name` dei template (lo slug se
/// il documento non si legge).
async fn tenant_name(state: &AppState, tenant: &TenantContext) -> Result<String, ServiceError> {
    Ok(yggdrasil_db::get_tenant(&state.mongo, &tenant.slug)
        .await
        .map_err(ServiceError::internal)?
        .map_or_else(|| tenant.slug.as_str().to_string(), |t| t.display_name))
}

/// Il file con MAC che il file personalizzato modifica.
fn custom_part(vendor: Vendor) -> FilePart {
    if vendor == Vendor::Poly {
        FilePart::PolyPhone
    } else {
        FilePart::Main
    }
}

async fn detail(
    state: &AppState,
    tenant: &TenantContext,
    phone: Phone,
) -> Result<PhoneDetail, ServiceError> {
    let settings = tenant_settings(state, tenant).await?;
    let mut warnings = Vec::new();
    if effective(&state.provisioning.platform(), &settings).is_none() {
        warnings.push(PhoneWarning::ProvisioningOff);
    }
    if let Some(fetch) = &phone.last_fetch {
        if fetch.scheme == FetchScheme::Http {
            warnings.push(PhoneWarning::FetchedOverHttp);
        }
        if let Some(number) = &phone.extension
            && let Some(extension) = find_extension(&tenant.db, number).await.map_err(internal)?
            && !extension.allowed_networks.is_empty()
            && outside(&extension.allowed_networks, &fetch.ip)
        {
            warnings.push(PhoneWarning::OutsideAllowedNetworks);
        }
    } else {
        warnings.push(PhoneWarning::NeverFetched);
    }
    let built = profile(state, tenant, &phone, &settings).await?;
    if secure_refused_pending(&phone) {
        warnings.push(PhoneWarning::SecureConfigRefused);
    }
    if built.profile.any_tls() {
        let tls = load_sip_tls(&state.mongo.control())
            .await
            .map_err(internal)?;
        if let Some(active) = tls.active.filter(|_| tls.enabled)
            && !built.profile.sip_host.is_empty()
            && !crate::sip_tls::pair::cert_covers_host(&active.sans, &built.profile.sip_host)
        {
            warnings.push(PhoneWarning::CertificateHostMismatch);
        }
    }
    // Directory (pezzo 8, spec §11).
    let directory_settings = load_directory_settings(&tenant.db)
        .await
        .map_err(internal)?;
    if directory_settings.enabled {
        if phone.last_directory.as_ref().is_some_and(|d| d.truncated) {
            warnings.push(PhoneWarning::DirectoryTruncated);
        }
        let fetched_since = phone.last_fetch.as_ref().is_some_and(|fetch| {
            directory_settings
                .updated_at
                .is_none_or(|enabled| fetch.at > enabled)
        });
        if phone.last_directory.is_none() && built.profile.directory.is_some() && fetched_since {
            warnings.push(PhoneWarning::DirectoryNeverFetched);
        }
    }
    let directory = masked_profile(&built.profile)
        .directory
        .map(|links| PhoneDirectoryView {
            formats: directory_urls(phone.vendor, &links),
        });
    warnings.extend(built.warnings.iter().cloned().map(PhoneWarning::Key));
    let lines = built
        .profile
        .accounts
        .iter()
        .map(|line| LineView {
            line: line.line,
            extension: line.account.number.clone(),
            transport: line.transport,
            port: line.server_port(built.profile.sip_port),
            srtp: line.srtp.into(),
        })
        .collect();

    // File personalizzato: l'avviso viene da `last_error`, scritto dalla
    // rotta pubblica quando il telefono scarica il file e tolto dal primo
    // scaricamento riuscito. Nessun rendering qui (revisione finale, I2):
    // `last_error` tiene un solo MAC, l'ultimo telefono che ha fallito.
    let model = built.profile.model;
    let template = file_store::get_file_template(&tenant.db, model.vendor, model.model)
        .await
        .map_err(internal)?;
    let file_template = template
        .as_ref()
        .map_or(FileTemplateKind::None, |t| t.mode.into());
    if template
        .as_ref()
        .and_then(|t| t.last_error.as_ref())
        .is_some_and(|failure| failure.mac == phone.mac.as_str())
    {
        warnings.push(PhoneWarning::TemplateInvalid);
    }

    // Firmware: desiderato (anche se manca dalla libreria), letto dallo
    // User-Agent dell'ultimo scaricamento, stato.
    let desired = match (&built.profile.firmware, &built.firmware_warning) {
        (Some(firmware), _) => Some(firmware.version.clone()),
        (None, Some(FirmwareWarning::Missing { version })) => Some(version.clone()),
        (None, None) => None,
    };
    let current = phone
        .last_fetch
        .as_ref()
        .and_then(|fetch| firmware_from_user_agent(model.vendor, &fetch.user_agent));
    let firmware = FirmwareDetail {
        status: firmware_status(desired.as_deref(), current.as_deref()),
        desired,
        source: built.firmware_source,
        current,
    };
    if let Some(warning) = built.firmware_warning.clone() {
        warnings.push(PhoneWarning::Firmware(warning));
    }
    Ok(PhoneDetail {
        phone: row(&phone),
        transport: phone.transport,
        last_fetch: last_fetch_view(phone.last_fetch),
        last_refused: refused_view(phone.last_refused),
        warnings,
        lines,
        extra_lines: phone.extra_lines,
        expansion_modules: phone.expansion_modules,
        overrides: phone.overrides,
        effective: built.profile.settings,
        keys_source: built.keys_origin.into(),
        file_template,
        firmware,
        last_directory: last_directory_view(phone.last_directory),
        directory,
    })
}

/// L'ultimo rifiuto è della configurazione cifrata in chiaro e nessuno
/// scaricamento HTTPS è venuto dopo.
fn secure_refused_pending(phone: &Phone) -> bool {
    let Some(refused) = &phone.last_refused else {
        return false;
    };
    matches!(
        refused.reason,
        Some(RefusedReason::SecureConfigOverHttp | RefusedReason::SecureConfigOverTftp)
    ) && !phone
        .last_fetch
        .as_ref()
        .is_some_and(|fetch| fetch.scheme == FetchScheme::Https && fetch.at > refused.at)
}

/// Regole del SIP cifrato sul telefono (spec §10.1): trasporto `tls` con il
/// TLS della piattaforma acceso; `tls` o una linea su un interno cifrato
/// solo con un modello con `secure_sip`. Un trasporto `tls` già salvato
/// resta anche con il TLS spento (si modifica il resto del telefono). Le
/// linee in più assenti nell'input sono quelle salvate. 422 sul campo
/// `transport`.
async fn check_secure_sip(
    state: &AppState,
    tenant: &TenantContext,
    input: &PhoneInput,
    saved: Option<&Phone>,
) -> Result<(), ServiceError> {
    let Some(model) = find_model(input.vendor, &input.model) else {
        return Ok(());
    };
    let extra: Vec<String> = match &input.extra_lines {
        Some(lines) => lines.iter().map(|l| l.extension.clone()).collect(),
        None => saved
            .map(|phone| {
                phone
                    .extra_lines
                    .iter()
                    .map(|l| l.extension.clone())
                    .collect()
            })
            .unwrap_or_default(),
    };
    let mut encryptions = Vec::new();
    for number in input.extension.iter().chain(extra.iter()) {
        if let Some(extension) = find_extension(&tenant.db, number).await.map_err(internal)? {
            encryptions.push(extension.encryption);
        }
    }
    let kept = saved.is_some_and(|phone| phone.transport == input.transport);
    let tls_enabled = if input.transport == Transport::Tls && !kept {
        super::extensions::tls_available(state).await?
    } else {
        true
    };
    check_phone_transport(model, input.transport, &encryptions, tls_enabled).map_err(|error| {
        match error {
            TelephonyError::InvalidValue(message) => ServiceError::Invalid {
                field: "transport",
                message,
            },
            other => internal(other),
        }
    })
}

async fn find(tenant: &TenantContext, mac: &Mac) -> Result<Phone, ServiceError> {
    prov::find_phone(&tenant.db, mac)
        .await
        .map_err(internal)?
        .ok_or(ServiceError::NotFound)
}

/// Dettaglio del telefono `mac` (in qualunque forma). `NotFound` se non c'è.
pub async fn get(
    state: &AppState,
    tenant: &TenantContext,
    mac: &str,
) -> Result<PhoneDetail, ServiceError> {
    let mac = path_mac(mac)?;
    let phone = find(tenant, &mac).await?;
    detail(state, tenant, phone).await
}

/// Aggiunge un telefono. `Invalid` (422) per MAC, modello o etichetta;
/// `ReferenceMissing` (422) se l'interno non esiste; `Conflict` (409) se il
/// MAC è già nell'inventario o l'interno è pieno.
pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    input: PhoneInput,
) -> Result<PhoneDetail, ServiceError> {
    let input = cleaned(input);
    validate_input(&input)?;
    check_secure_sip(state, tenant, &input, None).await?;
    let phone = prov::create_phone(&tenant.db, &input)
        .await
        .map_err(|error| write_error(error, "mac"))?;
    record(tenant, user, audit::PHONE_CREATE, &phone.mac.display()).await;
    detail(state, tenant, phone).await
}

/// Sostituisce produttore, modello, interno, trasporto ed etichetta del
/// telefono `mac`. Il MAC non cambia: uno diverso nell'input è `Invalid`.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    mac: &str,
    input: PhoneInput,
) -> Result<PhoneDetail, ServiceError> {
    let mac = path_mac(mac)?;
    let saved = find(tenant, &mac).await?;
    let input = cleaned(input);
    if validate_input(&input)? != mac {
        return Err(ServiceError::Invalid {
            field: "mac",
            message: "il MAC non si cambia".to_string(),
        });
    }
    check_secure_sip(state, tenant, &input, Some(&saved)).await?;
    let phone = match prov::update_phone(&tenant.db, &mac, &input).await {
        Ok(phone) => phone,
        // Sparito fra la lettura e la scrittura.
        Err(TelephonyError::NotFound(_))
            if prov::find_phone(&tenant.db, &mac)
                .await
                .map_err(internal)?
                .is_none() =>
        {
            return Err(ServiceError::NotFound);
        }
        Err(error) => return Err(write_error(error, "model")),
    };
    record(tenant, user, audit::PHONE_UPDATE, &phone.mac.display()).await;
    detail(state, tenant, phone).await
}

/// Toglie il telefono: dalla richiesta successiva il suo file è 404.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    mac: &str,
) -> Result<(), ServiceError> {
    let _ = state;
    let mac = path_mac(mac)?;
    if !prov::delete_phone(&tenant.db, &mac)
        .await
        .map_err(internal)?
    {
        return Err(ServiceError::NotFound);
    }
    record(tenant, user, audit::PHONE_DELETE, &mac.display()).await;
    Ok(())
}

/// Anteprima del file del telefono con la password di ogni linea a
/// `********` e il token a `<token>` (per Poly il file `<mac>-yggdrasil.cfg`).
/// Con il provisioning spento l'URL e l'host SIP mancanti restano vuoti.
/// Con `include_template` (solo per chi ha `Phones: Scrittura`) il file
/// personalizzato del modello è applicato; senza, il file generato (il
/// template può contenere segreti scritti a mano: spec §10, Ruling 14).
/// `RenderBusy` (503) se il rendering è occupato.
pub async fn preview(
    state: &AppState,
    tenant: &TenantContext,
    mac: &str,
    include_template: bool,
) -> Result<String, ServiceError> {
    let mac = path_mac(mac)?;
    let phone = find(tenant, &mac).await?;
    let settings = tenant_settings(state, tenant).await?;
    let built = profile(state, tenant, &phone, &settings).await?;
    // Il profilo si maschera prima del rendering (spec §8.8): il template
    // vede solo i valori mascherati.
    let masked = BuiltProfile {
        profile: masked_profile(&built.profile),
        ..built
    };
    if !include_template {
        let file = custom_part_file(&masked.profile);
        return Ok(String::from_utf8_lossy(&file.body).into_owned());
    }
    let name = tenant_name(state, tenant).await?;
    let names = TenantNames {
        slug: tenant.slug.as_str(),
        name: &name,
    };
    let rendered = render_phone_file(
        &state.provisioning,
        &tenant.db,
        &masked,
        custom_part(masked.profile.model.vendor),
        names,
    )
    .await
    .map_err(phone_file_error)?;
    Ok(String::from_utf8_lossy(&rendered.file.body).into_owned())
}

fn phone_file_error(error: PhoneFileError) -> ServiceError {
    match error {
        PhoneFileError::Busy => ServiceError::RenderBusy,
        PhoneFileError::Store(error) => internal(error),
    }
}

fn render_error(error: RenderFailure) -> Result<TemplateError, ServiceError> {
    match error {
        RenderFailure::Template(error) => Ok(error),
        RenderFailure::Busy => Err(ServiceError::RenderBusy),
    }
}

// ----------------------------------------------------- catalogo e tasti ----

/// Il catalogo dei modelli, nell'ordine del dominio.
pub fn models() -> Vec<ModelRow> {
    MODELS
        .iter()
        .map(|m| ModelRow {
            vendor: m.vendor,
            model: m.model.to_string(),
            kind: m.kind,
            lines: m.lines,
            keys: m.keys,
            line_keys: m.line_keys,
            expansion: m.expansion.map(|e| ExpansionRow {
                name: e.name.to_string(),
                keys: e.keys,
                max_modules: e.max_modules,
            }),
        })
        .collect()
}

/// Tasti del telefono `mac`. `NotFound` se non c'è.
pub async fn keys(
    state: &AppState,
    tenant: &TenantContext,
    mac: &str,
) -> Result<PhoneKeysView, ServiceError> {
    let mac = path_mac(mac)?;
    let phone = find(tenant, &mac).await?;
    keys_view(state, tenant, &phone).await
}

async fn keys_view(
    state: &AppState,
    tenant: &TenantContext,
    phone: &Phone,
) -> Result<PhoneKeysView, ServiceError> {
    let model = model_of(phone)?;
    let (saved, _) = crate::provisioning::profile::saved_keys(&tenant.db, phone, model)
        .await
        .map_err(internal)?;
    let settings = tenant_settings(state, tenant).await?;
    let built = profile(state, tenant, phone, &settings).await?;
    Ok(PhoneKeysView {
        mode: if phone.keys.is_some() {
            KeysMode::Custom
        } else {
            KeysMode::Inherit
        },
        keys: saved.unwrap_or_default(),
        effective: built.profile.keys.unwrap_or_default(),
        warnings: built.warnings,
    })
}

/// Salva i tasti del telefono: `inherit` torna al modello del tenant,
/// `custom` salva i tasti dati. `KeyErrors` (422) con gli errori per
/// posizione; `Invalid` (422, campo `keys`) se `custom` non ha tasti.
pub async fn set_keys(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    mac: &str,
    input: KeysInput,
) -> Result<PhoneKeysView, ServiceError> {
    let mac = path_mac(mac)?;
    let phone = find(tenant, &mac).await?;
    let model = model_of(&phone)?;
    let (keys, subject) = match input.mode {
        KeysMode::Inherit => (None, "modello"),
        KeysMode::Custom => {
            let keys = input.keys.ok_or_else(|| ServiceError::Invalid {
                field: "keys",
                message: "con «custom» servono i tasti (anche un elenco vuoto)".to_string(),
            })?;
            let ctx = key_context(&tenant.db).await.map_err(internal)?;
            let keys = validate_keys(model, phone.expansion_modules, &keys, &ctx)
                .map_err(ServiceError::KeyErrors)?;
            (Some(keys), "propri")
        }
    };
    let phone = match prov::set_phone_keys(&tenant.db, &mac, keys).await {
        Ok(phone) => phone,
        Err(TelephonyError::NotFound(_)) => return Err(ServiceError::NotFound),
        // Cambiato fra la validazione e il salvataggio (interno o slot spariti).
        Err(TelephonyError::InvalidValue(message)) => {
            return Err(ServiceError::Invalid {
                field: "keys",
                message,
            });
        }
        Err(error) => return Err(internal(error)),
    };
    record(
        tenant,
        user,
        audit::PHONE_KEYS,
        &format!("{} {subject}", mac.display()),
    )
    .await;
    keys_view(state, tenant, &phone).await
}

/// Modello del catalogo per i segmenti `{vendor}/{model}` del percorso
/// (produttore come nel JSON).
fn catalog_model(vendor: &str, model: &str) -> Option<&'static ModelInfo> {
    MODELS
        .iter()
        .find(|m| m.model == model && template_id(m.vendor, m.model) == format!("{vendor}/{model}"))
}

fn template_view(model: &ModelInfo, template: KeyTemplate) -> TemplateView {
    TemplateView {
        vendor: model.vendor,
        model: model.model.to_string(),
        keys: template.keys,
        updated_at: Some(template.updated_at),
    }
}

/// Modelli dei tasti del tenant, con i telefoni che li seguono.
pub async fn templates(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<TemplateRow>, ServiceError> {
    let _ = state;
    let phones = prov::list_phones(&tenant.db).await.map_err(internal)?;
    Ok(prov::list_templates(&tenant.db)
        .await
        .map_err(internal)?
        .into_iter()
        .filter_map(|template| {
            let model = MODELS
                .iter()
                .find(|m| template_id(m.vendor, m.model) == template.id)?;
            Some(TemplateRow {
                vendor: model.vendor,
                model: model.model.to_string(),
                keys: template.keys.len(),
                phones: phones
                    .iter()
                    .filter(|p| {
                        p.vendor == model.vendor && p.model == model.model && p.keys.is_none()
                    })
                    .count(),
            })
        })
        .collect())
}

/// Modello dei tasti di `vendor/model`; `None` se il tenant non ne ha uno o
/// il modello non è nel catalogo.
pub async fn template(
    state: &AppState,
    tenant: &TenantContext,
    vendor: &str,
    model: &str,
) -> Result<Option<TemplateView>, ServiceError> {
    let _ = state;
    let Some(info) = catalog_model(vendor, model) else {
        return Ok(None);
    };
    Ok(prov::get_template(&tenant.db, info.vendor, info.model)
        .await
        .map_err(internal)?
        .map(|template| template_view(info, template)))
}

/// Crea o sostituisce il modello dei tasti. `Invalid` (422, campo `model`)
/// per un modello fuori catalogo o una base DECT; `KeyErrors` (422) per i
/// tasti, validati con tutti i moduli del modello.
pub async fn put_template(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    vendor: &str,
    model: &str,
    keys: Vec<Key>,
) -> Result<TemplateView, ServiceError> {
    let _ = state;
    let Some(info) = catalog_model(vendor, model) else {
        return Err(ServiceError::Invalid {
            field: "model",
            message: "modello non in catalogo".to_string(),
        });
    };
    if info.kind == DeviceKind::DectBase {
        return Err(ServiceError::Invalid {
            field: "model",
            message: format!(
                "il {} è una base DECT: non ha tasti programmabili",
                info.model
            ),
        });
    }
    let ctx = key_context(&tenant.db).await.map_err(internal)?;
    let max_modules = info.expansion.map_or(0, |e| e.max_modules);
    let keys = validate_keys(info, max_modules, &keys, &ctx).map_err(ServiceError::KeyErrors)?;
    let saved = match prov::put_template(&tenant.db, info, keys, DateTime::now()).await {
        Ok(saved) => saved,
        Err(TelephonyError::InvalidValue(message)) => {
            return Err(ServiceError::Invalid {
                field: "keys",
                message,
            });
        }
        Err(error) => return Err(internal(error)),
    };
    record(
        tenant,
        user,
        audit::PHONE_TEMPLATE_SET,
        &template_id(info.vendor, info.model),
    )
    .await;
    Ok(template_view(info, saved))
}

/// Cancella il modello dei tasti: i telefoni `inherit` di quel modello
/// tornano senza tasti gestiti. `NotFound` se non c'era.
pub async fn delete_template(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    vendor: &str,
    model: &str,
) -> Result<(), ServiceError> {
    let _ = state;
    let info = catalog_model(vendor, model).ok_or(ServiceError::NotFound)?;
    if !prov::delete_template(&tenant.db, info.vendor, info.model)
        .await
        .map_err(internal)?
    {
        return Err(ServiceError::NotFound);
    }
    record(
        tenant,
        user,
        audit::PHONE_TEMPLATE_DELETE,
        &template_id(info.vendor, info.model),
    )
    .await;
    Ok(())
}

// ----------------------------------------- file personalizzati ----

/// Telefoni veri provati al salvataggio di un file personalizzato, al
/// massimo (spec §8.6, punto 5).
pub const MAX_TEMPLATE_PHONES: usize = 50;

/// Avviso per le «Aggiunte» di Fanvil e Poly (Task 1, V7).
pub const EXTRA_REPEAT_WARNING: &str = "Fanvil e Poly non ammettono di ripetere una chiave già \
     scritta nel file: per cambiarla usa «File intero»";

/// Riga dell'elenco dei file personalizzati: mai la sorgente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FileTemplateRow {
    pub vendor: Vendor,
    pub model: String,
    pub mode: TemplateMode,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub updated_at: Option<DateTime>,
    /// C'è un errore di rendering su un telefono vero (`last_error`).
    pub error: bool,
    /// Telefoni del tenant di quel modello.
    pub phones: usize,
}

/// Ultimo errore di rendering su un telefono vero, già ripulito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TemplateFailureView {
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub at: Option<DateTime>,
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub message: String,
}

/// File personalizzato con la sorgente (solo con `Phones: Scrittura`).
/// `Debug` scritto a mano: la sorgente può contenere segreti.
#[derive(Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FileTemplateView {
    pub vendor: Vendor,
    pub model: String,
    pub mode: TemplateMode,
    pub source: String,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub updated_at: Option<DateTime>,
    pub last_error: Option<TemplateFailureView>,
}

impl std::fmt::Debug for FileTemplateView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileTemplateView")
            .field("vendor", &self.vendor)
            .field("model", &self.model)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("updated_at", &self.updated_at)
            .field("last_error", &self.last_error)
            .finish()
    }
}

/// Corpo di `PUT /{slug}/phone-files/{vendor}/{model}`. `Debug` a mano:
/// mai la sorgente.
#[derive(Clone, Deserialize, ToSchema)]
pub struct FileTemplateInput {
    pub mode: TemplateMode,
    pub source: String,
}

impl std::fmt::Debug for FileTemplateInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileTemplateInput")
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .finish()
    }
}

/// File personalizzato salvato e gli avvisi (telefoni veri per cui non
/// funziona, «Aggiunte» di Fanvil e Poly).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SavedTemplate {
    pub template: FileTemplateView,
    pub warnings: Vec<String>,
}

/// Anteprima di un file personalizzato non salvato: il file come lo
/// riceverebbe il telefono, con password e token mascherati; con un errore
/// il file generato e gli errori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TemplatePreview {
    pub text: String,
    pub errors: Vec<TemplateError>,
    pub warnings: Vec<String>,
}

fn failure_view(failure: file_store::TemplateFailure) -> TemplateFailureView {
    TemplateFailureView {
        at: Some(failure.at),
        mac: Mac::parse(&failure.mac).map_or(failure.mac, |mac| mac.display()),
        message: failure.message,
    }
}

fn file_template_view(model: &ModelInfo, template: FileTemplate) -> FileTemplateView {
    FileTemplateView {
        vendor: model.vendor,
        model: model.model.to_string(),
        mode: template.mode,
        source: template.source,
        updated_at: Some(template.updated_at),
        last_error: template.last_error.map(failure_view),
    }
}

/// Modello del catalogo del percorso; fuori catalogo `Invalid` (422).
fn file_model(vendor: &str, model: &str) -> Result<&'static ModelInfo, ServiceError> {
    catalog_model(vendor, model).ok_or_else(|| ServiceError::Invalid {
        field: "model",
        message: "modello non in catalogo".to_string(),
    })
}

/// `yealink/T54W` (soggetto dell'audit, chiave delle scelte).
fn model_key(model: &ModelInfo) -> String {
    template_id(model.vendor, model.model)
}

fn mode_name(mode: TemplateMode) -> &'static str {
    match mode {
        TemplateMode::Extra => "extra",
        TemplateMode::Replace => "replace",
    }
}

fn extra_warnings(model: &ModelInfo, mode: TemplateMode) -> Vec<String> {
    let repeats = matches!(model.vendor, Vendor::Fanvil | Vendor::Poly);
    if repeats && mode == TemplateMode::Extra {
        vec![EXTRA_REPEAT_WARNING.to_string()]
    } else {
        Vec::new()
    }
}

/// Profilo d'esempio del modello con gli indirizzi e le impostazioni del
/// tenant (spec §8.6, punto 3).
async fn sample(
    state: &AppState,
    tenant: &TenantContext,
    model: &'static ModelInfo,
) -> Result<PhoneProfile, ServiceError> {
    let settings = tenant_settings(state, tenant).await?;
    let (public_url, sip_host) = addresses(state, &settings);
    let timezone = yggdrasil_telephony::settings::get_settings(&tenant.db)
        .await
        .map_err(internal)?
        .timezone;
    let mac = Mac::parse("000000000001").map_err(internal)?;
    let provisioning_url = provisioning_url(&public_url, &settings.token);
    // Directory (spec §12.4): con la directory accesa il campione ha gli URL
    // degli elenchi accesi nel tenant, come un telefono vero; spenta, `none`.
    let directory_settings = load_directory_settings(&tenant.db)
        .await
        .map_err(internal)?;
    let directory = if directory_settings.enabled {
        let lists: Vec<DirectoryList> = DirectoryList::ALL
            .into_iter()
            .filter(|list| directory_settings.list_enabled(*list))
            .collect();
        DirectoryLinks::for_vendor(
            model.vendor,
            &provisioning_url,
            &mac,
            &lists,
            directory_settings.refresh_min,
        )
    } else {
        None
    };
    let base = PhoneProfile {
        mac,
        model,
        accounts: Vec::new(),
        sip_host,
        sip_port: SIP_PORT,
        provisioning_url,
        settings: effective_settings(&timezone, &settings, &PhoneOverrides::default()),
        resync_min: settings.resync_min,
        keys: None,
        expansion_modules: 0,
        firmware: None,
        secure_provisioned: false,
        directory,
    };
    Ok(sample_profile(model, &base))
}

/// Applica il template al file del telefono di `profile`. `RenderBusy`
/// (503) se il rendering è occupato: non è un errore del template.
async fn try_template(
    state: &AppState,
    names: TenantNames<'_>,
    profile: &PhoneProfile,
    label: Option<&str>,
    input: &FileTemplateInput,
) -> Result<
    (
        prov::GeneratedFile,
        Result<prov::GeneratedFile, TemplateError>,
    ),
    ServiceError,
> {
    let generated = custom_part_file(profile);
    let result = match apply_template(
        &state.provisioning,
        profile,
        label,
        &generated,
        input.mode,
        &input.source,
        names,
    )
    .await
    {
        Ok(file) => Ok(file),
        Err(error) => Err(render_error(error)?),
    };
    Ok((generated, result))
}

/// File personalizzati del tenant, senza sorgente.
pub async fn file_templates(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<FileTemplateRow>, ServiceError> {
    let _ = state;
    let phones = prov::list_phones(&tenant.db).await.map_err(internal)?;
    Ok(file_store::list_file_templates(&tenant.db)
        .await
        .map_err(internal)?
        .into_iter()
        .filter_map(|template| {
            let model = MODELS.iter().find(|m| model_key(m) == template.id)?;
            Some(FileTemplateRow {
                vendor: model.vendor,
                model: model.model.to_string(),
                mode: template.mode,
                updated_at: Some(template.updated_at),
                error: template.last_error.is_some(),
                phones: phones
                    .iter()
                    .filter(|p| p.vendor == model.vendor && p.model == model.model)
                    .count(),
            })
        })
        .collect())
}

/// File personalizzato di `vendor/model` con la sorgente; `None` se non
/// c'è o il modello è fuori catalogo.
pub async fn file_template(
    state: &AppState,
    tenant: &TenantContext,
    vendor: &str,
    model: &str,
) -> Result<Option<FileTemplateView>, ServiceError> {
    let _ = state;
    let Some(info) = catalog_model(vendor, model) else {
        return Ok(None);
    };
    Ok(
        file_store::get_file_template(&tenant.db, info.vendor, info.model)
            .await
            .map_err(internal)?
            .map(|template| file_template_view(info, template)),
    )
}

/// Valida e salva il file personalizzato (spec §8.6): sorgente, rendering
/// con il profilo d'esempio nel processo figlio, forma dell'uscita; poi i
/// telefoni veri del modello (al massimo [`MAX_TEMPLATE_PHONES`]), che
/// danno solo avvisi. `TemplateErrors` (422) con la riga; `Invalid` (422)
/// per un modello fuori catalogo. Audit `phone_file.set` senza la sorgente.
pub async fn put_file_template(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    vendor: &str,
    model: &str,
    input: FileTemplateInput,
) -> Result<SavedTemplate, ServiceError> {
    let info = file_model(vendor, model)?;
    check_source(&input.source).map_err(|error| ServiceError::TemplateErrors(vec![error]))?;
    let name = tenant_name(state, tenant).await?;
    let names = TenantNames {
        slug: tenant.slug.as_str(),
        name: &name,
    };
    let example = sample(state, tenant, info).await?;
    if let (_, Err(error)) = try_template(state, names, &example, None, &input).await? {
        return Err(ServiceError::TemplateErrors(vec![error]));
    }

    let mut warnings = extra_warnings(info, input.mode);
    let settings = tenant_settings(state, tenant).await?;
    let firmware = firmware_context(state, tenant).await?;
    let phones: Vec<Phone> = prov::list_phones(&tenant.db)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|p| p.vendor == info.vendor && p.model == info.model)
        .take(MAX_TEMPLATE_PHONES)
        .collect();
    for phone in &phones {
        let built = profile_with(state, tenant, &firmware, phone, &settings).await?;
        let label = built.label.clone();
        if let (_, Err(error)) =
            try_template(state, names, &built.profile, label.as_deref(), &input).await?
        {
            warnings.push(format!(
                "Il template non funziona per il telefono {}: {error}",
                phone.mac.display()
            ));
        }
    }

    let saved = match file_store::put_file_template(
        &tenant.db,
        info,
        input.mode,
        &input.source,
        user,
        DateTime::now(),
    )
    .await
    {
        Ok(saved) => saved,
        Err(TelephonyError::InvalidValue(message)) => {
            return Err(ServiceError::TemplateErrors(vec![TemplateError {
                line: None,
                message,
            }]));
        }
        Err(error) => return Err(internal(error)),
    };
    record(
        tenant,
        user,
        audit::PHONE_FILE_SET,
        &format!("{} {}", model_key(info), mode_name(input.mode)),
    )
    .await;
    Ok(SavedTemplate {
        template: file_template_view(info, saved),
        warnings,
    })
}

/// Toglie il file personalizzato: dalla richiesta successiva i telefoni
/// ricevono il file generato (spec §8.9). `NotFound` se non c'era.
pub async fn delete_file_template(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    vendor: &str,
    model: &str,
) -> Result<(), ServiceError> {
    let _ = state;
    let info = catalog_model(vendor, model).ok_or(ServiceError::NotFound)?;
    if !file_store::delete_file_template(&tenant.db, info.vendor, info.model)
        .await
        .map_err(internal)?
    {
        return Err(ServiceError::NotFound);
    }
    record(tenant, user, audit::PHONE_FILE_DELETE, &model_key(info)).await;
    Ok(())
}

/// Anteprima di un file personalizzato non salvato (spec §8.8) per il
/// profilo d'esempio o per il telefono `mac` (dello stesso modello): il
/// profilo si maschera prima del rendering. Gli errori del template sono
/// nella risposta, non un 422. `NotFound` se il telefono non c'è,
/// `Invalid` se è di un altro modello.
pub async fn preview_file_template(
    state: &AppState,
    tenant: &TenantContext,
    vendor: &str,
    model: &str,
    input: FileTemplateInput,
    mac: Option<Mac>,
) -> Result<TemplatePreview, ServiceError> {
    let info = file_model(vendor, model)?;
    let (profile, label) = match &mac {
        Some(mac) => {
            let phone = find(tenant, mac).await?;
            if phone.vendor != info.vendor || phone.model != info.model {
                return Err(ServiceError::Invalid {
                    field: "mac",
                    message: format!("il telefono {} non è un {}", mac.display(), info.model),
                });
            }
            let settings = tenant_settings(state, tenant).await?;
            let built = profile(state, tenant, &phone, &settings).await?;
            (built.profile, built.label)
        }
        None => (sample(state, tenant, info).await?, None),
    };
    let masked = masked_profile(&profile);
    let warnings = extra_warnings(info, input.mode);
    if let Err(error) = check_source(&input.source) {
        let text = String::from_utf8_lossy(&custom_part_file(&masked).body).into_owned();
        return Ok(TemplatePreview {
            text,
            errors: vec![error],
            warnings,
        });
    }
    let name = tenant_name(state, tenant).await?;
    let names = TenantNames {
        slug: tenant.slug.as_str(),
        name: &name,
    };
    let (generated, result) = try_template(state, names, &masked, label.as_deref(), &input).await?;
    Ok(match result {
        Ok(file) => TemplatePreview {
            text: String::from_utf8_lossy(&file.body).into_owned(),
            errors: Vec::new(),
            warnings,
        },
        Err(error) => TemplatePreview {
            text: String::from_utf8_lossy(&generated.body).into_owned(),
            errors: vec![error],
            warnings,
        },
    })
}

// ----------------------------------------------------------- firmware ----

/// Scelta del tenant per un modello come la mostra e la riceve la REST:
/// `{"type": "platform"}` (nessuna scelta), `{"type": "off"}`,
/// `{"type": "version", "version": …}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareChoiceInput {
    Platform,
    Off,
    Version { version: String },
}

impl From<Option<&FirmwareChoice>> for FirmwareChoiceInput {
    fn from(choice: Option<&FirmwareChoice>) -> Self {
        match choice {
            None => FirmwareChoiceInput::Platform,
            Some(FirmwareChoice::Off) => FirmwareChoiceInput::Off,
            Some(FirmwareChoice::Version { version }) => FirmwareChoiceInput::Version {
                version: version.clone(),
            },
        }
    }
}

/// Firmware di un modello per il tenant (`GET /{slug}/firmware`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FirmwareRow {
    pub vendor: Vendor,
    pub model: String,
    pub platform_default: Option<String>,
    pub choice: FirmwareChoiceInput,
    /// Versione effettiva; `None`: nessun firmware.
    pub effective: Option<String>,
    pub source: FirmwareSource,
    /// La versione desiderata non è nella libreria.
    pub warning: Option<FirmwareWarning>,
    /// Versioni della libreria per il modello.
    pub available: Vec<String>,
    /// Telefoni del tenant di quel modello.
    pub phones: usize,
    /// Telefoni con una versione letta diversa da quella effettiva.
    pub outdated: usize,
}

fn firmware_row(model: &ModelInfo, firmware: &FirmwareContext, phones: &[Phone]) -> FirmwareRow {
    let key = model_key(model);
    let (entry, source, warning) = firmware.effective(model);
    let effective = entry.map(|entry| entry.version.clone());
    let phones: Vec<&Phone> = phones
        .iter()
        .filter(|p| p.vendor == model.vendor && p.model == model.model)
        .collect();
    let outdated = phones
        .iter()
        .filter(|p| {
            let current = p
                .last_fetch
                .as_ref()
                .and_then(|fetch| firmware_from_user_agent(model.vendor, &fetch.user_agent));
            effective.is_some()
                && firmware_status(effective.as_deref(), current.as_deref())
                    == FirmwareStatus::DaAggiornare
        })
        .count();
    FirmwareRow {
        vendor: model.vendor,
        model: model.model.to_string(),
        platform_default: firmware.defaults.defaults.get(&key).cloned(),
        choice: firmware.choices.choices.get(&key).into(),
        effective,
        source,
        warning,
        available: firmware
            .library
            .iter()
            .filter(|e| e.vendor == model.vendor && e.models.iter().any(|m| m == model.model))
            .map(|e| e.version.clone())
            .collect(),
        phones: phones.len(),
        outdated,
    }
}

/// Un modello entra nell'elenco se ha firmware nella libreria, un
/// predefinito o una scelta del tenant. Fanvil mai (Task 1, V6).
fn has_firmware(model: &ModelInfo, firmware: &FirmwareContext) -> bool {
    let key = model_key(model);
    model.vendor != Vendor::Fanvil
        && (firmware.choices.choices.contains_key(&key)
            || firmware.defaults.defaults.contains_key(&key)
            || firmware
                .library
                .iter()
                .any(|e| e.vendor == model.vendor && e.models.iter().any(|m| m == model.model)))
}

/// Firmware dei modelli del tenant, nell'ordine del catalogo.
pub async fn firmware(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<FirmwareRow>, ServiceError> {
    let firmware = firmware_context(state, tenant).await?;
    let phones = prov::list_phones(&tenant.db).await.map_err(internal)?;
    Ok(MODELS
        .iter()
        .filter(|model| has_firmware(model, &firmware))
        .map(|model| firmware_row(model, &firmware, &phones))
        .collect())
}

/// Scelta del firmware di un modello. `Invalid` (422) per un modello fuori
/// catalogo, per Fanvil (nessun firmware dal provisioning) e per una
/// versione che non è nella libreria per quel modello. Audit
/// `firmware.choice`.
pub async fn set_firmware_choice(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    vendor: &str,
    model: &str,
    input: FirmwareChoiceInput,
) -> Result<FirmwareRow, ServiceError> {
    let info = file_model(vendor, model)?;
    if info.vendor == Vendor::Fanvil {
        return Err(ServiceError::Invalid {
            field: "vendor",
            message: "Fanvil: aggiornamento dalla pagina web del telefono".to_string(),
        });
    }
    let firmware = firmware_context(state, tenant).await?;
    let (choice, target) = match input {
        FirmwareChoiceInput::Platform => (None, "piattaforma".to_string()),
        FirmwareChoiceInput::Off => (Some(FirmwareChoice::Off), "nessuno".to_string()),
        FirmwareChoiceInput::Version { version } => {
            validate_version(&version).map_err(|error| ServiceError::Invalid {
                field: "version",
                message: error.message,
            })?;
            let present = firmware.library.iter().any(|e| {
                e.vendor == info.vendor
                    && e.version == version
                    && e.models.iter().any(|m| m == info.model)
            });
            if !present {
                return Err(ServiceError::Invalid {
                    field: "version",
                    message: format!(
                        "la versione {version} non è nella libreria per il {}",
                        info.model
                    ),
                });
            }
            (
                Some(FirmwareChoice::Version {
                    version: version.clone(),
                }),
                version,
            )
        }
    };
    let choices = match file_store::set_firmware_choice(&tenant.db, info, choice).await {
        Ok(choices) => choices,
        Err(TelephonyError::InvalidValue(message)) => {
            return Err(ServiceError::Invalid {
                field: "version",
                message,
            });
        }
        Err(error) => return Err(internal(error)),
    };
    record(
        tenant,
        user,
        audit::FIRMWARE_CHOICE,
        &format!("{} → {target}", model_key(info)),
    )
    .await;
    let firmware = FirmwareContext {
        choices,
        ..firmware
    };
    let phones = prov::list_phones(&tenant.db).await.map_err(internal)?;
    Ok(firmware_row(info, &firmware, &phones))
}

// ------------------------------------------------------- impostazioni ----

fn view(state: &AppState, settings: &ProvisioningSettings, can_write: bool) -> ProvisioningView {
    let on = effective(&state.provisioning.platform(), settings);
    let token = if can_write {
        settings.token.as_str()
    } else {
        MASKED_TOKEN
    };
    let url = on
        .as_ref()
        .map(|on| provisioning_url(&on.public_url, token));
    // Il TFTP è della piattaforma: spento da lei o con il provisioning
    // spento non c'è nessun URL.
    let tftp = on.as_ref().and_then(|on| {
        let config = state.tftp.config.borrow();
        config.enabled.then(|| TftpTarget {
            host: on.sip_host.clone(),
            port: config.port,
            token_path: format!("{token}/"),
        })
    });
    let tftp_url = tftp
        .as_ref()
        .map(|t| format!("tftp://{}:{}/{}", t.host, t.port, t.token_path));
    let dhcp = url
        .as_deref()
        .map(|url| dhcp_guide(url, tftp.as_ref()))
        .unwrap_or_default();
    let now = DateTime::now();
    ProvisioningView {
        url,
        url_masked: !can_write,
        tftp_url,
        dhcp,
        enabled: on.is_some(),
        previous_until: settings
            .previous_token
            .as_ref()
            .and(settings.previous_until)
            .filter(|until| *until > now),
        sip_host: settings.sip_host.clone(),
        resync_min: settings.resync_min,
        language: settings.language,
        networks: settings.networks.clone(),
        timezone: settings.timezone.clone(),
        time_format: settings.time_format,
        ringtone: settings.ringtone,
    }
}

/// Impostazioni del provisioning del tenant; senza `can_write`
/// (`Phones: Scrittura`) l'URL ha il token mascherato.
pub async fn settings(
    state: &AppState,
    tenant: &TenantContext,
    can_write: bool,
) -> Result<ProvisioningView, ServiceError> {
    let settings = tenant_settings(state, tenant).await?;
    Ok(view(state, &settings, can_write))
}

/// Salva host SIP, risincronizzazione, lingua e reti; il token resta.
/// `Invalid` con il campo per un valore fuori dai limiti.
pub async fn save_settings(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    input: SettingsInput,
) -> Result<ProvisioningView, ServiceError> {
    let input = SettingsInput {
        sip_host: non_empty(input.sip_host.map(|h| h.trim().to_string())),
        networks: input
            .networks
            .into_iter()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect(),
        ..input
    };
    input.check().map_err(|error| ServiceError::Invalid {
        field: error.field,
        message: error.message,
    })?;
    let saved = prov::save_settings(&tenant.db, &input)
        .await
        .map_err(internal)?;
    // Prima l'audit, poi l'indice: la modifica è già salvata, e un indice
    // non aggiornato non deve lasciarla senza traccia né farla sembrare fallita.
    record(tenant, user, audit::PROVISIONING_SETTINGS, SETTINGS_SUBJECT).await;
    refresh_index(state, tenant).await;
    Ok(view(state, &saved, true))
}

// -------------------------------------------- directory per i telefoni ----

/// Token negli URL d'esempio della directory senza `Phones: Scrittura`.
pub const DIRECTORY_MASKED_TOKEN: &str = "<token>";
/// MAC negli URL d'esempio della directory.
pub const DIRECTORY_MAC_PLACEHOLDER: &str = "<mac>";

/// URL d'esempio di un formato della directory; `vendor` `None`: il JSON,
/// servito a tutti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DirectoryFormatExample {
    pub vendor: Option<Vendor>,
    pub url: String,
}

/// Impostazioni della directory per i telefoni come le vedono REST,
/// pannello e TUI (spec §10.1 e §13.1). `Debug` a mano: mai il token.
#[derive(Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DirectorySettingsView {
    pub enabled: bool,
    pub extensions: bool,
    pub shared: bool,
    pub personal: bool,
    pub max_entries: u32,
    pub refresh_min: u32,
    pub outside_prefix: String,
    #[serde(serialize_with = "date")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub updated_at: Option<DateTime>,
    pub updated_by: Option<String>,
    /// URL d'esempio del JSON, con il token solo per `Phones: Scrittura`
    /// (altrimenti [`DIRECTORY_MASKED_TOKEN`]); `None` con il provisioning
    /// spento.
    pub json_url_example: Option<String>,
    pub url_masked: bool,
    /// URL d'esempio per produttore (vuoto con il provisioning spento):
    /// Fanvil compreso, che l'amministratore digita nel telefono.
    pub formats: Vec<DirectoryFormatExample>,
    /// URL pubblico in HTTP: i contatti personali non arrivano (spec §8.3).
    pub plain_http: bool,
}

impl std::fmt::Debug for DirectorySettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectorySettingsView")
            .field("enabled", &self.enabled)
            .field("extensions", &self.extensions)
            .field("shared", &self.shared)
            .field("personal", &self.personal)
            .field("max_entries", &self.max_entries)
            .field("refresh_min", &self.refresh_min)
            .field("outside_prefix", &self.outside_prefix)
            .field("updated_at", &self.updated_at)
            .field("updated_by", &self.updated_by)
            .field(
                "json_url_example",
                &self.json_url_example.as_deref().map(prov::mask_url),
            )
            .field("url_masked", &self.url_masked)
            .field("formats", &self.formats.len())
            .field("plain_http", &self.plain_http)
            .finish()
    }
}

/// Corpo del salvataggio: i campi di spec §10.1; un campo assente prende
/// il predefinito (sostituzione dell'intero documento).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(default)]
pub struct DirectorySettingsInput {
    pub enabled: bool,
    pub extensions: bool,
    pub shared: bool,
    pub personal: bool,
    pub max_entries: u32,
    pub refresh_min: u32,
    pub outside_prefix: String,
}

impl Default for DirectorySettingsInput {
    fn default() -> Self {
        let d = DirectorySettings::default();
        Self {
            enabled: d.enabled,
            extensions: d.extensions,
            shared: d.shared,
            personal: d.personal,
            max_entries: d.max_entries,
            refresh_min: d.refresh_min,
            outside_prefix: d.outside_prefix,
        }
    }
}

impl DirectorySettingsInput {
    fn into_settings(self) -> DirectorySettings {
        DirectorySettings {
            enabled: self.enabled,
            extensions: self.extensions,
            shared: self.shared,
            personal: self.personal,
            max_entries: self.max_entries,
            refresh_min: self.refresh_min,
            outside_prefix: self.outside_prefix.trim().to_string(),
            updated_at: None,
            updated_by: None,
        }
    }
}

fn directory_view(
    state: &AppState,
    settings: &ProvisioningSettings,
    directory: DirectorySettings,
    can_write: bool,
) -> DirectorySettingsView {
    let on = effective(&state.provisioning.platform(), settings);
    let token = if can_write {
        settings.token.as_str()
    } else {
        DIRECTORY_MASKED_TOKEN
    };
    let base = on.as_ref().map(|on| {
        provisioning_url(&on.public_url, token)
            .trim_end_matches('/')
            .to_string()
    });
    let mac = DIRECTORY_MAC_PLACEHOLDER;
    let mut formats = Vec::new();
    if let Some(base) = &base {
        let dir = format!("{base}/dir/{mac}");
        let example = |vendor: Option<Vendor>, url: String| DirectoryFormatExample { vendor, url };
        for list in DirectoryList::ALL
            .into_iter()
            .filter(|list| directory.list_enabled(*list))
        {
            formats.push(example(
                Some(Vendor::Yealink),
                format!("{dir}/yealink-{}.xml", list.as_str()),
            ));
        }
        formats.push(example(Some(Vendor::Snom), format!("{dir}/snom-menu.xml")));
        formats.push(example(Some(Vendor::Snom), format!("{dir}/snom-tbook.xml")));
        formats.push(example(
            Some(Vendor::Grandstream),
            format!("{dir}/phonebook.xml"),
        ));
        formats.push(example(Some(Vendor::Fanvil), format!("{dir}/fanvil.xml")));
        formats.push(example(
            Some(Vendor::Poly),
            format!("{base}/{mac}-directory.xml"),
        ));
        formats.push(example(None, format!("{dir}/directory.json")));
    }
    DirectorySettingsView {
        enabled: directory.enabled,
        extensions: directory.extensions,
        shared: directory.shared,
        personal: directory.personal,
        max_entries: directory.max_entries,
        refresh_min: directory.refresh_min,
        outside_prefix: directory.outside_prefix,
        updated_at: directory.updated_at,
        updated_by: directory.updated_by,
        json_url_example: base.map(|base| format!("{base}/dir/{mac}/directory.json")),
        url_masked: !can_write,
        formats,
        plain_http: on.is_some_and(|on| on.public_url.starts_with("http://")),
    }
}

/// Impostazioni della directory per i telefoni; senza `can_write`
/// (`Phones: Scrittura`) gli URL d'esempio hanno il token mascherato.
pub async fn directory_settings(
    state: &AppState,
    tenant: &TenantContext,
    can_write: bool,
) -> Result<DirectorySettingsView, ServiceError> {
    let settings = tenant_settings(state, tenant).await?;
    let directory = load_directory_settings(&tenant.db)
        .await
        .map_err(internal)?;
    Ok(directory_view(state, &settings, directory, can_write))
}

/// Oggetto dell'audit: `attiva` o `spenta` e i campi cambiati.
fn directory_subject(old: &DirectorySettings, new: &DirectorySettings) -> String {
    let status = if new.enabled { "attiva" } else { "spenta" };
    let changed: Vec<&str> = [
        ("enabled", old.enabled != new.enabled),
        ("extensions", old.extensions != new.extensions),
        ("shared", old.shared != new.shared),
        ("personal", old.personal != new.personal),
        ("max_entries", old.max_entries != new.max_entries),
        ("refresh_min", old.refresh_min != new.refresh_min),
        ("outside_prefix", old.outside_prefix != new.outside_prefix),
    ]
    .into_iter()
    .filter_map(|(name, differs)| differs.then_some(name))
    .collect();
    if changed.is_empty() {
        status.to_string()
    } else {
        format!("{status}: {}", changed.join(", "))
    }
}

/// Salva le impostazioni della directory (sostituzione dei campi); `Invalid`
/// con il campo per un valore fuori dai limiti o con tutti gli elenchi
/// spenti a directory accesa. Audit `provisioning.directory.set`.
pub async fn save_directory_settings(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    input: DirectorySettingsInput,
) -> Result<DirectorySettingsView, ServiceError> {
    let new = input.into_settings();
    validate_directory_settings(&new).map_err(|error| ServiceError::Invalid {
        field: error.field,
        message: error.message,
    })?;
    let old = load_directory_settings(&tenant.db)
        .await
        .map_err(internal)?;
    directory_store::save_directory_settings(&tenant.db, &new, user)
        .await
        .map_err(internal)?;
    record(
        tenant,
        user,
        audit::PROVISIONING_DIRECTORY_SET,
        &directory_subject(&old, &new),
    )
    .await;
    directory_settings(state, tenant, true).await
}

/// Token nuovo. Senza `immediate` il vecchio vale ancora 7 giorni. Risponde
/// con l'URL nuovo (solo chi ha `Phones: Scrittura` può ruotare).
pub async fn rotate(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    immediate: bool,
) -> Result<ProvisioningView, ServiceError> {
    let rotated = match prov::rotate_token(&tenant.db, immediate, DateTime::now()).await {
        Ok(settings) => settings,
        Err(TelephonyError::Modified) => return Err(ServiceError::Modified),
        Err(error) => return Err(internal(error)),
    };
    let subject = if immediate {
        ROTATE_IMMEDIATE_SUBJECT
    } else {
        ROTATE_GRACE_SUBJECT
    };
    // Prima l'audit, poi l'indice (vedi `save_settings`).
    record(tenant, user, audit::PROVISIONING_TOKEN_ROTATE, subject).await;
    refresh_index(state, tenant).await;
    Ok(view(state, &rotated, true))
}

/// Telefoni sconosciuti, dal più recente.
pub async fn unknown(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<UnknownRow>, ServiceError> {
    let _ = state;
    Ok(prov::list_unknown(&tenant.db)
        .await
        .map_err(internal)?
        .into_iter()
        .map(|u| {
            // Produttori possibili secondo il nome; vuoto: il nome non dice nulla.
            let candidates: &[Vendor] = match parse_file_name(&u.file) {
                Some(RequestedFile::MacFile { candidates, .. }) => candidates,
                Some(RequestedFile::Common { model } | RequestedFile::FirmwareStatus { model }) => {
                    std::slice::from_ref(&model.vendor)
                }
                Some(RequestedFile::Directory { format, .. }) => match format.vendor() {
                    Some(Vendor::Poly) => &[Vendor::Poly],
                    _ => &[],
                },
                Some(RequestedFile::Firmware { .. }) | None => &[],
            };
            let model = model_from_user_agent(&u.user_agent)
                .filter(|info| candidates.is_empty() || candidates.contains(&info.vendor));
            UnknownRow {
                mac: u.mac.display(),
                vendor_hint: vendor_hint(&u.file).or(model.map(|info| info.vendor)),
                model_hint: model.map(|info| info.model.to_string()),
                ip: u.ip,
                user_agent: u.user_agent,
                first_seen: Some(u.first_seen),
                last_seen: Some(u.last_seen),
                count: u.count,
            }
        })
        .collect())
}

/// Toglie un telefono sconosciuto. `NotFound` se non c'è.
pub async fn delete_unknown(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    mac: &str,
) -> Result<(), ServiceError> {
    let _ = state;
    let mac = path_mac(mac)?;
    if !prov::delete_unknown(&tenant.db, &mac)
        .await
        .map_err(internal)?
    {
        return Err(ServiceError::NotFound);
    }
    record(
        tenant,
        user,
        audit::PROVISIONING_UNKNOWN_DELETE,
        &mac.display(),
    )
    .await;
    Ok(())
}

// --------------------------------------------------------- piattaforma ----

/// Impostazioni di piattaforma (§7.4); il predefinito se mancano.
pub async fn platform(state: &AppState) -> Result<PlatformProvisioning, ServiceError> {
    prov::load_platform(&state.mongo.control())
        .await
        .map_err(internal)
}

fn invalid_platform(field: &'static str, error: TelephonyError) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: match error {
            TelephonyError::InvalidValue(message) => message,
            other => other.to_string(),
        },
    }
}

/// Valida e salva le impostazioni di piattaforma, le mette subito in
/// memoria e scrive l'audit con i nomi dei campi cambiati. Niente controllo
/// anti-chiusura: non tocca l'accesso al pannello.
pub async fn save_platform(
    state: &AppState,
    ctx: &PlatformCtx,
    input: PlatformProvisioning,
) -> Result<(), ServiceError> {
    let input = PlatformProvisioning {
        public_url: non_empty(input.public_url.map(|u| u.trim().to_string())),
        sip_host: non_empty(input.sip_host.map(|h| h.trim().to_string())),
        allow_plain_http: input.allow_plain_http,
    };
    // Un campo alla volta, per dire quale è sbagliato.
    PlatformProvisioning {
        sip_host: None,
        ..input.clone()
    }
    .validate()
    .map_err(|error| invalid_platform("public_url", error))?;
    PlatformProvisioning {
        public_url: None,
        ..input.clone()
    }
    .validate()
    .map_err(|error| invalid_platform("sip_host", error))?;

    let current = platform(state).await?;
    let changed: Vec<&str> = [
        ("public_url", current.public_url != input.public_url),
        ("sip_host", current.sip_host != input.sip_host),
        (
            "allow_plain_http",
            current.allow_plain_http != input.allow_plain_http,
        ),
    ]
    .into_iter()
    .filter(|(_, changed)| *changed)
    .map(|(name, _)| name)
    .collect();
    // Salvataggio e copia in memoria sotto `refresh_lock`: una ricostruzione
    // dell'indice che ha letto il documento vecchio non può sovrascriverla.
    {
        let _refresh = state.provisioning.refresh_lock.lock().await;
        prov::save_platform(&state.mongo.control(), &input)
            .await
            .map_err(|error| match error {
                error @ TelephonyError::InvalidValue(_) => invalid_platform("public_url", error),
                other => internal(other),
            })?;
        state.provisioning.set_platform(input);
    }
    if changed.is_empty() {
        return Ok(());
    }
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        platform_audit::PROVISIONING_SETTINGS_SET,
        &changed.join(", "),
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto (provisioning, utente {}): {error:?}",
            ctx.admin.0
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provisioning_view_debug_never_shows_the_token() {
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let view = ProvisioningView {
            url: Some(format!("https://pbx.example.com/_prov/{token}/")),
            url_masked: false,
            tftp_url: Some(format!("tftp://sip.example.com:6969/{token}/")),
            dhcp: Vec::new(),
            enabled: true,
            previous_until: None,
            sip_host: Some("sip.example.com".to_string()),
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec!["10.0.0.0/8".to_string()],
            timezone: Some("Europe/Rome".to_string()),
            time_format: Some(TimeFormat::H24),
            ringtone: Ringtone::Ring2,
        };
        let debug = format!("{view:?}");
        assert!(!debug.contains(token), "{debug}");
        assert!(
            debug.contains("https://pbx.example.com/_prov/***/"),
            "{debug}"
        );
        assert!(debug.contains("sip.example.com"), "{debug}");
        assert!(
            debug.contains("tftp://sip.example.com:6969/***/"),
            "{debug}"
        );
    }
}
