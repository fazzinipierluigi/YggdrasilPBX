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
use crate::provisioning::refresh_tenant;
use crate::services::security::PlatformCtx;
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use serde::{Serialize, Serializer};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::{
    self as prov, Account, FetchScheme, LastFetch, LineAccount, Mac, Phone, PhoneInput,
    PhoneProfile, PlatformProvisioning, ProvLanguage, ProvisioningSettings, RefusedFetch,
    RequestedFile, SettingsInput, Transport, Vendor, effective, effective_settings, find_model,
    model_from_user_agent, parse_file_name, provisioning_url, vendor_hint,
};
use yggdrasil_telephony::security::Cidr;
use yggdrasil_telephony::settings::get_settings;

/// Porta SIP dei telefoni: fissa.
const SIP_PORT: u16 = 5060;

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhoneRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub vendor: Vendor,
    pub model: String,
    pub extension: Option<String>,
    pub label: Option<String>,
    #[serde(serialize_with = "date")]
    pub last_fetch_at: Option<DateTime>,
    pub last_fetch_ip: Option<String>,
    pub last_fetch_scheme: Option<FetchScheme>,
}

/// Avviso della pagina del telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
}

/// Ultimo scaricamento come lo mostra il dettaglio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FetchView {
    #[serde(serialize_with = "date")]
    pub at: Option<DateTime>,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    pub scheme: FetchScheme,
}

/// Ultima richiesta rifiutata perché fuori dalle reti del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefusedView {
    #[serde(serialize_with = "date")]
    pub at: Option<DateTime>,
    pub ip: String,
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
    })
}

/// Dettaglio del telefono: la riga, il trasporto, l'ultimo scaricamento
/// completo, l'ultimo rifiuto per le reti del tenant e gli avvisi (in
/// quest'ordine: spento, HTTP, reti ammesse, mai scaricato).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhoneDetail {
    pub phone: PhoneRow,
    pub transport: Transport,
    pub last_fetch: Option<FetchView>,
    pub last_refused: Option<RefusedView>,
    pub warnings: Vec<PhoneWarning>,
}

/// Impostazioni del provisioning del tenant come le vede la pagina.
/// `Debug` è scritto a mano: mai il token nei log (spec §4 e §9.6).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ProvisioningView {
    /// `<public_url>/_prov/<token>/`, con il token a [`MASKED_TOKEN`] senza
    /// `Phones: Scrittura`; `None` con il provisioning spento.
    pub url: Option<String>,
    pub url_masked: bool,
    pub enabled: bool,
    /// Fine della validità del token precedente, se è ancora valido.
    #[serde(serialize_with = "date")]
    pub previous_until: Option<DateTime>,
    /// Host SIP del tenant (prevale su quello di piattaforma).
    pub sip_host: Option<String>,
    pub resync_min: u32,
    pub language: ProvLanguage,
    pub networks: Vec<String>,
}

impl std::fmt::Debug for ProvisioningView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisioningView")
            .field("url", &self.url.as_deref().map(prov::mask_url))
            .field("url_masked", &self.url_masked)
            .field("enabled", &self.enabled)
            .field("previous_until", &self.previous_until)
            .field("sip_host", &self.sip_host)
            .field("resync_min", &self.resync_min)
            .field("language", &self.language)
            .field("networks", &self.networks)
            .finish()
    }
}

/// Telefono sconosciuto, con i suggerimenti per il form «Aggiungi».
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    pub first_seen: Option<DateTime>,
    #[serde(serialize_with = "date")]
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
    if find_model(input.vendor, &input.model).is_none() {
        return Err(input
            .validate()
            .err()
            .map_or(ServiceError::Internal, |error| invalid("model", error)));
    }
    input.validate().map_err(|error| invalid("label", error))?;
    Ok(mac)
}

/// Errori dell'archivio in scrittura di un telefono.
fn write_error(error: TelephonyError) -> ServiceError {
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
            field: "mac",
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
    Ok(PhoneDetail {
        phone: row(&phone),
        transport: phone.transport,
        last_fetch: last_fetch_view(phone.last_fetch),
        last_refused: refused_view(phone.last_refused),
        warnings,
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
    let phone = prov::create_phone(&tenant.db, &input)
        .await
        .map_err(write_error)?;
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
    find(tenant, &mac).await?;
    let input = cleaned(input);
    if validate_input(&input)? != mac {
        return Err(ServiceError::Invalid {
            field: "mac",
            message: "il MAC non si cambia".to_string(),
        });
    }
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
        Err(error) => return Err(write_error(error)),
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

/// Anteprima del file del telefono con la password a `********` e il token
/// a `<token>`. Con il provisioning spento l'URL e l'host SIP mancanti
/// restano vuoti.
pub async fn preview(
    state: &AppState,
    tenant: &TenantContext,
    mac: &str,
) -> Result<String, ServiceError> {
    let mac = path_mac(mac)?;
    let phone = find(tenant, &mac).await?;
    let settings = tenant_settings(state, tenant).await?;
    let platform = state.provisioning.platform();
    let model = find_model(phone.vendor, &phone.model).ok_or_else(|| {
        ServiceError::internal(format!(
            "il telefono {} ha un modello fuori catalogo",
            phone.mac.display()
        ))
    })?;
    let (public_url, sip_host) = match effective(&platform, &settings) {
        Some(on) => (on.public_url, on.sip_host),
        None => (
            platform.public_url.clone().unwrap_or_default(),
            settings
                .sip_host
                .clone()
                .or(platform.sip_host.clone())
                .unwrap_or_default(),
        ),
    };
    // Solo la linea 1 e nessun tasto: linee in più e tasti arrivano con il Task 11.
    let account = match &phone.extension {
        Some(number) => find_extension(&tenant.db, number)
            .await
            .map_err(internal)?
            .map(|extension| LineAccount {
                line: 1,
                account: Account {
                    number: extension.number,
                    display_name: extension.display_name,
                    sip_username: extension.sip_username,
                    sip_password: extension.sip_password,
                },
                transport: phone.transport,
            }),
        None => None,
    };
    let timezone = get_settings(&tenant.db).await.map_err(internal)?.timezone;
    let profile = PhoneProfile {
        mac: phone.mac,
        model,
        accounts: account.into_iter().collect(),
        sip_host,
        sip_port: SIP_PORT,
        provisioning_url: provisioning_url(&public_url, &settings.token),
        settings: effective_settings(&timezone, &settings, &phone.overrides),
        resync_min: settings.resync_min,
        keys: None,
        expansion_modules: phone.expansion_modules,
    };
    Ok(prov::preview(&profile))
}

// ------------------------------------------------------- impostazioni ----

fn view(state: &AppState, settings: &ProvisioningSettings, can_write: bool) -> ProvisioningView {
    let on = effective(&state.provisioning.platform(), settings);
    let url = on.as_ref().map(|on| {
        let token = if can_write {
            settings.token.as_str()
        } else {
            MASKED_TOKEN
        };
        provisioning_url(&on.public_url, token)
    });
    let now = DateTime::now();
    ProvisioningView {
        url,
        url_masked: !can_write,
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
                Some(RequestedFile::Common { model }) => std::slice::from_ref(&model.vendor),
                None => &[],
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
            enabled: true,
            previous_until: None,
            sip_host: Some("sip.example.com".to_string()),
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec!["10.0.0.0/8".to_string()],
        };
        let debug = format!("{view:?}");
        assert!(!debug.contains(token), "{debug}");
        assert!(
            debug.contains("https://pbx.example.com/_prov/***/"),
            "{debug}"
        );
        assert!(debug.contains("sip.example.com"), "{debug}");
    }
}
