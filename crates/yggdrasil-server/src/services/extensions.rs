//! Interni: elenco, lettura, creazione, modifica, cancellazione,
//! rigenerazione della password SIP, campi avanzati (classe di servizio,
//! dispositivi, cellulare, postazione condivisa) e PIN di accesso alle
//! postazioni, cifratura (SIP su TLS e SRTP, spec §7.3 e §9.4), telefono
//! nel browser (WebRTC, spec 12 §8).

use super::{ServiceError, audit, delete_unless_in_use, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{
    self as domain, Extension, MAX_DEVICES_RANGE, MobileForward, MobileMode, WEBRTC_NOT_ALLOWED,
};
use yggdrasil_telephony::recording::ExtensionRecordMode;
use yggdrasil_telephony::route::DestinationKind;
use yggdrasil_telephony::sip_tls::{Encryption, load_sip_tls};

/// Interno come appare in elenco e in dettaglio: mai la password SIP, mai
/// il PIN né il suo hash (solo se è impostato).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExtensionInfo {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub outbound_caller_id: Option<String>,
    pub class_of_service: Option<String>,
    pub max_devices: u8,
    /// Cellulare (numero unico); assente: nessuno.
    pub mobile_number: Option<String>,
    /// Secondi prima che squilli il cellulare; assente: insieme ai telefoni
    /// (o nessun cellulare). Stessi nomi dei campi del form delle opzioni.
    pub mobile_delay: Option<u8>,
    pub hot_desk: bool,
    /// Può registrare gli audio dal telefono (`*77`).
    pub can_record_sounds: bool,
    /// Quali chiamate dell'interno si registrano per regola.
    pub record_mode: ExtensionRecordMode,
    /// Può avviare e fermare la registrazione con `*1`.
    pub record_on_demand: bool,
    /// Reti da cui l'interno può registrarsi; vuoto: da qualsiasi indirizzo.
    pub allowed_networks: Vec<String>,
    pub has_pin: bool,
    /// Solo per le postazioni: l'interno che la occupa (specchio di AstDB).
    pub occupant: Option<String>,
    /// Cifratura del tratto fra telefono e PBX (`nessuna`, `preferita`,
    /// `obbligatoria`).
    pub encryption: Encryption,
    /// Telefono nel browser acceso (spec 12 §8.1): mai la sua password.
    pub webrtc: bool,
}

impl From<Extension> for ExtensionInfo {
    fn from(extension: Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            outbound_caller_id: extension.outbound_caller_id,
            class_of_service: extension.class_of_service,
            max_devices: extension.max_devices,
            mobile_delay: extension
                .mobile
                .as_ref()
                .and_then(|mobile| match mobile.mode {
                    MobileMode::Together => None,
                    MobileMode::After { seconds } => Some(seconds),
                }),
            mobile_number: extension.mobile.map(|mobile| mobile.number),
            hot_desk: extension.hot_desk,
            can_record_sounds: extension.can_record_sounds,
            record_mode: extension.record_mode,
            record_on_demand: extension.record_on_demand,
            allowed_networks: extension.allowed_networks,
            has_pin: extension.pin_hash.is_some(),
            occupant: extension.occupant,
            encryption: extension.encryption,
            webrtc: extension.webrtc.is_some(),
        }
    }
}

/// Campi avanzati di un interno, sostituiti tutti insieme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionOptions {
    /// Assente: tutte le rotte.
    pub class_of_service: Option<String>,
    pub max_devices: u8,
    pub mobile: Option<MobileForward>,
    pub hot_desk: bool,
    /// Permesso di registrare gli audio con `*77`; assente: resta com'è.
    pub can_record_sounds: Option<bool>,
    /// Regola di registrazione dell'interno; assente: resta com'è.
    pub record_mode: Option<ExtensionRecordMode>,
    /// Permesso di registrare a richiesta con `*1`; assente: resta com'è.
    pub record_on_demand: Option<bool>,
    /// Reti da cui l'interno può registrarsi (CIDR, al massimo 20); vuoto:
    /// da qualsiasi indirizzo. Assente: resta com'è.
    pub allowed_networks: Option<Vec<String>>,
}

/// Interno appena creato o con la password appena rigenerata: è l'unica
/// occasione in cui la password SIP esce dal server. `Debug` la oscura, così
/// non finisce nei log per sbaglio.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct CreatedExtension {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
    pub outbound_caller_id: Option<String>,
}

impl std::fmt::Debug for CreatedExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedExtension")
            .field("number", &self.number)
            .field("display_name", &self.display_name)
            .field("sip_username", &self.sip_username)
            .field("sip_password", &"<oscurata>")
            .field("outbound_caller_id", &self.outbound_caller_id)
            .finish()
    }
}

impl From<Extension> for CreatedExtension {
    fn from(extension: Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            sip_password: extension.sip_password,
            outbound_caller_id: extension.outbound_caller_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewExtension {
    pub number: String,
    pub display_name: String,
    /// Facoltativo; vuoto equivale ad assente.
    pub outbound_caller_id: Option<String>,
}

/// Modifica di un interno. Il numero (e quindi lo username SIP) non cambia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionChanges {
    pub display_name: String,
    /// Assente: invariato; vuoto: tolto; altrimenti sostituito.
    pub outbound_caller_id: Option<String>,
}

/// Il SIP su TLS della piattaforma è acceso: la disponibilità della
/// cifratura per i form (web e TUI) e lo stato con cui si applicano le
/// regole della spec §9.4, §10.1 e §12.
pub async fn tls_available(state: &AppState) -> Result<bool, ServiceError> {
    load_sip_tls(&state.mongo.control())
        .await
        .map(|config| config.enabled)
        .map_err(ServiceError::internal)
}

/// Regola della cifratura violata: 422 sul campo `encryption` con il
/// messaggio del dominio.
fn encryption_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::InvalidValue(message) => ServiceError::Invalid {
            field: "encryption",
            message,
        },
        error => ServiceError::internal(error),
    }
}

pub async fn list_extensions(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<ExtensionInfo>, ServiceError> {
    let extensions = domain::list_extensions(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(extensions.into_iter().map(ExtensionInfo::from).collect())
}

/// L'utente legato a un interno, con i soli campi minimi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkedUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

/// Gli utenti che si possono legare a un interno, per `username`.
pub async fn linkable_users(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<yggdrasil_telephony::contacts::LinkableUser>, ServiceError> {
    yggdrasil_telephony::contacts::linkable_users(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

/// L'utente legato all'interno `number`, se c'è ed esiste ancora. Con
/// l'interno inesistente: `NotFound`.
pub async fn linked_user(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Option<LinkedUser>, ServiceError> {
    use mongodb::bson::{Document, doc};
    if domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .is_none()
    {
        return Err(ServiceError::NotFound);
    }
    let Some(id) = yggdrasil_telephony::contacts::linked_user(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
    else {
        return Ok(None);
    };
    let user = tenant
        .db
        .collection::<Document>("users")
        .find_one(doc! { "_id": &id })
        .projection(doc! { "username": 1, "display_name": 1 })
        .await
        .map_err(ServiceError::internal)?;
    Ok(user.map(|user| LinkedUser {
        username: user.get_str("username").unwrap_or_default().to_string(),
        display_name: user.get_str("display_name").unwrap_or_default().to_string(),
        id,
    }))
}

/// Lega (`Some`) o scollega (`None`) l'utente dell'interno `number`;
/// `actor` è l'utente dell'amministratore, per l'audit. Rigenera e ricarica
/// la configurazione (il nome del chiamante dipende dal legame).
///
/// Errori: interno inesistente `NotFound`; utente inesistente o postazione
/// condivisa `Invalid` su `user_id`; utente già legato altrove `Conflict`
/// con l'interno nel messaggio; interno già legato a un altro utente
/// `Conflict`, senza audit né rigenerazione (il legame resta). Un errore del database è `Internal`: il suo
/// testo resta nel log.
pub async fn set_user_link(
    state: &AppState,
    tenant: &TenantContext,
    actor: &str,
    number: &str,
    user_id: Option<&str>,
) -> Result<(), ServiceError> {
    use yggdrasil_telephony::contacts::LinkError;
    yggdrasil_telephony::contacts::link_user(&tenant.db, number, user_id)
        .await
        .map_err(|error| match error {
            LinkError::UnknownExtension => ServiceError::NotFound,
            error @ (LinkError::UnknownUser | LinkError::HotDesk) => ServiceError::Invalid {
                field: "user_id",
                message: error.to_string(),
            },
            error @ (LinkError::AlreadyLinked { .. } | LinkError::ExtensionTaken) => {
                ServiceError::Conflict {
                    field: "user_id",
                    message: error.to_string(),
                }
            }
            LinkError::Other(message) => ServiceError::internal(message),
        })?;
    let (action, subject) = match user_id {
        Some(user_id) => (audit::EXTENSION_USER_LINK, format!("{number} → {user_id}")),
        None => (audit::EXTENSION_USER_UNLINK, number.to_string()),
    };
    if let Err(error) = audit::record(&tenant.db, actor, action, &subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, utente {actor}): {error:?}");
    }
    // Il titolare dell'interno è cambiato (e con lui, se acceso, la
    // credenziale del telefono nel browser): chi tiene connessioni o sessioni
    // per l'interno le rilegge (Ruling P5 del pezzo 12a).
    state
        .services
        .events()
        .credentials_changed(tenant.slug.as_str());
    regenerate_and_reload(state).await
}

pub async fn get_extension(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<ExtensionInfo, ServiceError> {
    domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .map(ExtensionInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_extension(
    state: &AppState,
    tenant: &TenantContext,
    input: NewExtension,
) -> Result<CreatedExtension, ServiceError> {
    create_extension_with_encryption(state, tenant, input, None).await
}

/// [`create_extension`] con la cifratura (`None`: `nessuna`). La regola
/// della spec §9.4 si controlla prima di creare: un 422 non lascia un
/// interno a metà (un interno nuovo non ha telefoni).
pub async fn create_extension_with_encryption(
    state: &AppState,
    tenant: &TenantContext,
    input: NewExtension,
    encryption: Option<Encryption>,
) -> Result<CreatedExtension, ServiceError> {
    create_extension_full(state, tenant, input, encryption, false).await
}

/// [`create_extension_with_encryption`] con il telefono nel browser
/// (`webrtc`, spec 12 §8): un numero non di sole cifre è 422 sul campo
/// `webrtc` prima di creare. Acceso, la password del browser nasce con
/// l'interno e la configurazione si rigenera una volta sola.
pub async fn create_extension_full(
    state: &AppState,
    tenant: &TenantContext,
    input: NewExtension,
    encryption: Option<Encryption>,
    webrtc: bool,
) -> Result<CreatedExtension, ServiceError> {
    if webrtc && !domain::is_numeric_number(&input.number) {
        return Err(webrtc_not_allowed());
    }
    if let Some(encryption) = encryption
        && encryption.requires_tls()
    {
        domain::check_encryption(encryption, tls_available(state).await?, &[])
            .map_err(encryption_error)?;
    }
    let caller_id = non_empty(input.outbound_caller_id);
    // Il dominio valida il numero (`InvalidIdentifier`) e poi il CallerID
    // (`InvalidValue`): il tipo d'errore dice il campo.
    let extension = domain::create_extension_with_caller_id(
        &tenant.db,
        &input.number,
        &input.display_name,
        tenant.slug.as_str(),
        caller_id.as_deref(),
    )
    .await
    .map_err(|error| match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        TelephonyError::InvalidValue(_) => {
            ServiceError::from_validation(error, "outbound_caller_id", true)
        }
        error => ServiceError::from_validation(error, "number", true),
    })?;
    // L'interno esiste già: si rigenera anche se la cifratura non si scrive
    // (TLS spento nel frattempo), così Asterisk e l'archivio restano uguali.
    let mut written = apply_encryption(state, tenant, &extension.number, encryption).await;
    if written.is_ok() && webrtc {
        written = apply_webrtc(state, tenant, &extension.number, true)
            .await
            .map(|_| ());
    }
    super::hotdesk::forget_number(state, tenant, &extension.number).await;
    super::presence::forget_number(state, tenant, &extension.number).await;
    let reloaded = regenerate_and_reload(state).await;
    written?;
    reloaded?;
    Ok(CreatedExtension::from(extension))
}

pub async fn update_extension(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: ExtensionChanges,
) -> Result<(), ServiceError> {
    update_extension_with_encryption(state, tenant, number, changes, None).await
}

/// [`update_extension`] con la cifratura: `None` tiene il valore salvato.
/// Prima si controlla la cifratura (senza scrivere), poi si scrivono nome
/// e CallerID, la cifratura per ultima: un 422 o un 400 lasciano la
/// cifratura salvata com'era. Dopo una scrittura riuscita la configurazione
/// si rigenera anche se la cifratura poi non si scrive, così archivio e
/// Asterisk non divergono.
pub async fn update_extension_with_encryption(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: ExtensionChanges,
    encryption: Option<Encryption>,
) -> Result<(), ServiceError> {
    check_encryption_change(state, tenant, number, encryption).await?;
    apply_changes(tenant, number, changes).await?;
    let written = apply_encryption(state, tenant, number, encryption).await;
    let reloaded = regenerate_and_reload(state).await;
    written?;
    reloaded
}

/// Le regole della cifratura (spec §9.4) senza scrivere: TLS della
/// piattaforma e modelli dei telefoni dell'interno. `NotFound` se l'interno
/// non esiste; `None` o lo stesso valore salvato passano.
pub(crate) async fn check_encryption_change(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    encryption: Option<Encryption>,
) -> Result<(), ServiceError> {
    let Some(encryption) = encryption else {
        return Ok(());
    };
    let current = domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    if current.encryption == encryption || !encryption.requires_tls() {
        return Ok(());
    }
    let without: Vec<_> =
        yggdrasil_telephony::provisioning::phones_of_extension(&tenant.db, number)
            .await
            .map_err(ServiceError::internal)?
            .into_iter()
            .filter(|phone| {
                !yggdrasil_telephony::provisioning::find_model(phone.vendor, &phone.model)
                    .is_some_and(|model| model.secure_sip)
            })
            .map(|phone| phone.mac)
            .collect();
    domain::check_encryption(encryption, tls_available(state).await?, &without)
        .map_err(encryption_error)
}

/// Imposta la cifratura dell'interno (`None` tiene il valore salvato) e
/// rigenera la configurazione: i file dei telefoni dell'interno seguono
/// alla richiesta successiva. 422 sul campo `encryption` con il TLS della
/// piattaforma spento o con un telefono dell'interno di un modello senza
/// SIP cifrato (spec §9.4); `NotFound` se l'interno non esiste.
pub async fn set_encryption(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    encryption: Option<Encryption>,
) -> Result<(), ServiceError> {
    if encryption.is_none() {
        domain::find_extension(&tenant.db, number)
            .await
            .map_err(ServiceError::internal)?
            .ok_or(ServiceError::NotFound)?;
        return Ok(());
    }
    apply_encryption(state, tenant, number, encryption).await?;
    regenerate_and_reload(state).await
}

/// [`set_encryption`] senza rigenerare la configurazione; `None` non fa
/// nulla. È l'unico punto da cui la cifratura di un interno si scrive.
pub(crate) async fn apply_encryption(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    encryption: Option<Encryption>,
) -> Result<(), ServiceError> {
    if encryption.is_none() {
        return Ok(());
    }
    let tls_enabled = tls_available(state).await?;
    let found = domain::set_extension_encryption(&tenant.db, number, encryption, tls_enabled)
        .await
        .map_err(encryption_error)?;
    if !found {
        return Err(ServiceError::NotFound);
    }
    Ok(())
}

/// [`update_extension`] senza rigenerare la configurazione (chi la chiama
/// la rigenera alla fine).
pub(crate) async fn apply_changes(
    tenant: &TenantContext,
    number: &str,
    changes: ExtensionChanges,
) -> Result<(), ServiceError> {
    // Il CallerID si scrive per primo: se non è valido o l'interno non
    // esiste il nome resta com'era.
    if let Some(caller_id) = changes.outbound_caller_id {
        let caller_id = non_empty(Some(caller_id));
        let found = domain::set_outbound_caller_id(&tenant.db, number, caller_id.as_deref())
            .await
            .map_err(|error| ServiceError::from_validation(error, "outbound_caller_id", true))?;
        if !found {
            return Err(ServiceError::NotFound);
        }
    }
    let updated = domain::update_extension(&tenant.db, number, &changes.display_name)
        .await
        .map_err(ServiceError::internal)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    Ok(())
}

/// `InUse` con le rotte in entrata, gli IVR e i ring group che hanno
/// l'interno come destinazione ([`super::destination_blockers`]). Prima
/// della cancellazione l'interno esce da ogni postazione (e, se è una
/// postazione, la libera) in AstDB e nello specchio: con Asterisk irraggiungibile `Unavailable` e nulla è cancellato.
pub async fn delete_extension(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), ServiceError> {
    let extension = domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let by = super::destination_blockers(&tenant.db, DestinationKind::Extension, number)
        .await
        .map_err(ServiceError::internal)?;
    if !by.is_empty() {
        return Err(ServiceError::InUse { by });
    }
    super::hotdesk::release_extension(state, tenant, &extension).await?;
    let agent_of: Vec<String> = yggdrasil_telephony::queue::list_queues(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .filter(|queue| queue.dynamic_agents.iter().any(|agent| agent == number))
        .map(|queue| queue.number)
        .collect();
    let deleted = delete_unless_in_use(
        || domain::delete_extension(&tenant.db, number),
        || super::destination_blockers(&tenant.db, DestinationKind::Extension, number),
    )
    .await?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    // Il telefono nel browser (o il titolare) sparisce con l'interno: il
    // proxy SIP chiude la connessione entro 5 s invece di aspettare la
    // rilettura periodica (spec §11.8).
    if extension.webrtc.is_some() || extension.user_id.is_some() {
        state
            .services
            .events()
            .credentials_changed(tenant.slug.as_str());
    }
    super::queue_agents::remove_deleted(state, tenant, number, &agent_of).await;
    super::follow_me::forget(state, tenant, number).await;
    super::presence::forget(state, tenant, number).await;
    let reloaded = regenerate_and_reload(state).await;
    // Dopo il reload: la casella non esiste più per Asterisk e si stringe la
    // finestra in cui un messaggio nuovo ricreerebbe `{interno}/INBOX`.
    archive_voicemail_box(state, tenant, number).await;
    reloaded
}

/// Sposta i messaggi della casella dell'interno in `deleted/` dello spool
/// del tenant. Va chiamata solo a cancellazione nel database riuscita: un
/// fallimento è nel log (senza numeri) e non annulla la cancellazione.
async fn archive_voicemail_box(state: &AppState, tenant: &TenantContext, number: &str) {
    let root = yggdrasil_asterisk_supervisor::voicemail_spool_dir(&state.asterisk_data_dir);
    let (slug, number) = (tenant.slug.as_str().to_string(), number.to_string());
    let outcome = tokio::task::spawn_blocking(move || {
        let mailbox = crate::voicemail::spool::Mailbox::new(&root, &slug, &number)?;
        crate::voicemail::spool::archive_box(&mailbox)
    })
    .await;
    match outcome {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(
            tenant = tenant.slug.as_str(),
            "archiviazione della casella vocale dell'interno cancellato non riuscita: {error}"
        ),
        Err(error) => tracing::warn!(
            tenant = tenant.slug.as_str(),
            "archiviazione della casella vocale interrotta: {error}"
        ),
    }
}

/// Nomi delle rotte in entrata, poi IVR e ring group, che hanno l'interno
/// come destinazione (e ne bloccano la cancellazione), per la conferma
/// della UI. Essere membro di una coda o di un ring group non blocca.
pub async fn extension_references(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Vec<String>, ServiceError> {
    super::destination_blockers(&tenant.db, DestinationKind::Extension, number)
        .await
        .map_err(ServiceError::internal)
}

/// Nuova password SIP per l'interno; username, nome e CallerID invariati.
/// Con il telefono nel browser acceso si rigenera anche la sua password
/// (spec 12 §8.3; il browser non la conosce, nulla da riconfigurare).
/// La configurazione è rigenerata: il telefono va riconfigurato.
pub async fn regenerate_sip_password(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<CreatedExtension, ServiceError> {
    let extension = domain::regenerate_sip_password(&tenant.db, number)
        .await
        .map_err(|error| match error {
            TelephonyError::NotFound(_) => ServiceError::NotFound,
            error => ServiceError::internal(error),
        })?;
    regenerate_and_reload(state).await?;
    Ok(CreatedExtension::from(extension))
}

/// Errore di formato di un campo avanzato: 400 come gli altri valori non
/// validi degli interni.
fn malformed(field: &'static str, error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::InvalidIdentifier(message) | TelephonyError::InvalidValue(message) => {
            ServiceError::Malformed { field, message }
        }
        error => ServiceError::internal(error),
    }
}

/// Sostituisce classe di servizio, dispositivi, cellulare e postazione
/// condivisa. Ogni valore è controllato con il suo campo prima di scrivere;
/// se l'interno smette di essere una postazione (o lo diventa) l'occupazione
/// è liberata prima in AstDB (serve Asterisk, se il tenant ha postazioni).
pub async fn set_options(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    options: ExtensionOptions,
) -> Result<(), ServiceError> {
    apply_options(state, tenant, number, options).await?;
    regenerate_and_reload(state).await
}

/// Valori delle opzioni controllati da [`check_options`]: la classe (vuota
/// = nessuna) e le reti ammesse normalizzate.
struct CheckedOptions {
    class: Option<String>,
    allowed_networks: Option<Vec<String>>,
}

/// Le regole delle opzioni dell'interno `current` (formato, dispositivi,
/// cellulare, postazione, classe esistente) senza scrivere né toccare
/// AstDB: ogni valore con il suo campo.
/// `webrtc_on` è lo stato del telefono nel browser dopo la modifica: con il
/// browser acceso la postazione è 422 sul campo `webrtc` (spec 12 §8.2).
async fn check_options(
    tenant: &TenantContext,
    current: &Extension,
    options: &ExtensionOptions,
    webrtc_on: bool,
) -> Result<CheckedOptions, ServiceError> {
    // Le reti ammesse si validano (e si normalizzano) prima di scrivere.
    let allowed_networks = match &options.allowed_networks {
        Some(networks) => Some(
            yggdrasil_telephony::security::validate_allowed_networks(networks)
                .map_err(|error| malformed("allowed_networks", error))?
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        ),
        None => None,
    };
    let class = non_empty(options.class_of_service.clone());
    if let Some(class) = &class {
        yggdrasil_telephony::validation::validate_name(class)
            .map_err(|error| malformed("class_of_service", error))?;
    }
    if !MAX_DEVICES_RANGE.contains(&options.max_devices) {
        return Err(ServiceError::Malformed {
            field: "max_devices",
            message: format!(
                "dispositivi: da {} a {}",
                MAX_DEVICES_RANGE.start(),
                MAX_DEVICES_RANGE.end()
            ),
        });
    }
    if let Some(mobile) = &options.mobile {
        yggdrasil_telephony::validation::validate_mobile_number(&mobile.number)
            .map_err(|error| malformed("mobile_number", error))?;
        // Il «dopo» è diventato un follow-me (migrazione 8): un valore che
        // c'era nel pezzo 1, rifiutato con un errore del chiamante (422).
        if let MobileMode::After { .. } = mobile.mode {
            return Err(ServiceError::Invalid {
                field: "mobile_delay",
                // Lo stesso testo del pannello e della TUI.
                message: yggdrasil_ui::server::INVALID_MOBILE_DELAY.to_string(),
            });
        }
    }
    // Le regole della postazione (PIN, cellulare, dispositivi) sul risultato,
    // prima di toccare AstDB.
    let mut candidate = current.clone();
    candidate.class_of_service = class.clone();
    candidate.max_devices = options.max_devices;
    candidate.mobile = options.mobile.clone();
    candidate.hot_desk = options.hot_desk;
    domain::validate_extension_options(&candidate).map_err(|error| malformed("hot_desk", error))?;
    check_webrtc(&candidate, webrtc_on)?;
    if let Some(class) = &class
        && yggdrasil_telephony::class_of_service::find_class_of_service(&tenant.db, class)
            .await
            .map_err(ServiceError::internal)?
            .is_none()
    {
        return Err(ServiceError::ReferenceMissing {
            field: "class_of_service",
            message: format!("la classe di servizio '{class}' non esiste"),
        });
    }
    Ok(CheckedOptions {
        class,
        allowed_networks,
    })
}

/// [`set_options`] senza rigenerare la configurazione (chi la chiama la
/// rigenera alla fine).
pub(crate) async fn apply_options(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    options: ExtensionOptions,
) -> Result<(), ServiceError> {
    let current = domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let CheckedOptions {
        class,
        allowed_networks,
    } = check_options(tenant, &current, &options, current.webrtc.is_some()).await?;
    if current.hot_desk != options.hot_desk {
        super::hotdesk::release_extension(state, tenant, &current).await?;
    }
    let updated = domain::set_extension_options(
        &tenant.db,
        number,
        class.as_deref(),
        options.max_devices,
        options.mobile.as_ref(),
        options.hot_desk,
    )
    .await
    .map_err(|error| match error {
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "class_of_service",
            message,
        },
        TelephonyError::Modified => ServiceError::Modified,
        // Meno telefoni registrabili di quelli già assegnati (409).
        TelephonyError::ExtensionFull(message) => ServiceError::Conflict {
            field: "max_devices",
            message,
        },
        error => malformed("hot_desk", error),
    })?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    // Un interno che diventa postazione perde la presenza (spec della
    // presenza, §11.1); una postazione che torna interno perde la spia del
    // non disturbare di chi la occupava, che `clear` rimette a libera.
    if current.hot_desk != options.hot_desk {
        super::presence::forget(state, tenant, number).await;
        // Il ruolo nuovo è scritto: il tracciatore degli interni rilegge
        // ora (stato e presenza nell'istantanea). L'avviso di
        // `release_extension` arriva prima della scrittura e legge ancora il
        // ruolo vecchio.
        state.services.events().desks_changed(tenant.slug.as_str());
    }
    if let Some(allowed) = options.can_record_sounds
        && allowed != current.can_record_sounds
        && !domain::set_can_record_sounds(&tenant.db, number, allowed)
            .await
            .map_err(ServiceError::internal)?
    {
        return Err(ServiceError::NotFound);
    }
    if (options.record_mode.is_some() || options.record_on_demand.is_some())
        && !domain::set_extension_record(
            &tenant.db,
            number,
            options.record_mode,
            options.record_on_demand,
        )
        .await
        .map_err(ServiceError::internal)?
    {
        return Err(ServiceError::NotFound);
    }
    if let Some(networks) = &allowed_networks
        && !domain::set_allowed_networks(&tenant.db, number, networks)
            .await
            .map_err(ServiceError::internal)?
    {
        return Err(ServiceError::NotFound);
    }
    Ok(())
}

/// Modifica parziale di un interno (v1, spec 7a §7.3): ogni campo assente
/// resta com'è; nei campi a doppia opzione `Some(None)` toglie il valore.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionPatch {
    pub display_name: Option<String>,
    pub outbound_caller_id: Option<Option<String>>,
    pub encryption: Option<Encryption>,
    pub class_of_service: Option<Option<String>>,
    pub max_devices: Option<u8>,
    pub mobile_number: Option<Option<String>>,
    pub hot_desk: Option<bool>,
    pub can_record_sounds: Option<bool>,
    pub record_mode: Option<ExtensionRecordMode>,
    pub record_on_demand: Option<bool>,
    pub allowed_networks: Option<Vec<String>>,
    /// Telefono nel browser (spec 12 §8): `true` lo accende, `false` lo
    /// spegne.
    pub webrtc: Option<bool>,
}

impl ExtensionPatch {
    /// Nessun campo presente.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Tocca almeno uno dei campi delle opzioni.
    fn touches_options(&self) -> bool {
        self.class_of_service.is_some()
            || self.max_devices.is_some()
            || self.mobile_number.is_some()
            || self.hot_desk.is_some()
            || self.can_record_sounds.is_some()
            || self.record_mode.is_some()
            || self.record_on_demand.is_some()
            || self.allowed_networks.is_some()
    }

    /// Le opzioni complete: i campi assenti dall'interno `current`.
    fn options(&self, current: &Extension) -> ExtensionOptions {
        ExtensionOptions {
            class_of_service: self
                .class_of_service
                .clone()
                .unwrap_or_else(|| current.class_of_service.clone()),
            max_devices: self.max_devices.unwrap_or(current.max_devices),
            mobile: match &self.mobile_number {
                None => current.mobile.clone(),
                Some(None) => None,
                // Il cellulare squilla sempre insieme ai telefoni: il «dopo»
                // è il follow-me (migrazione 8).
                Some(Some(number)) => Some(MobileForward {
                    number: number.clone(),
                    mode: MobileMode::Together,
                }),
            },
            hot_desk: self.hot_desk.unwrap_or(current.hot_desk),
            can_record_sounds: self.can_record_sounds,
            record_mode: self.record_mode,
            record_on_demand: self.record_on_demand,
            allowed_networks: self.allowed_networks.clone(),
        }
    }
}

/// Modifica parziale dell'interno `number` (v1): legge l'interno, unisce i
/// campi presenti, valida nome, CallerID, cifratura e opzioni **prima** di
/// scrivere, poi scrive con le funzioni del pannello (le opzioni con
/// [`apply_options`], così presenza, postazioni e specchi seguono come dal
/// pannello) e rigenera una volta sola. Un errore di validazione non scrive
/// nulla e non rigenera; un `patch` vuoto restituisce l'interno com'è.
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    patch: ExtensionPatch,
) -> Result<ExtensionInfo, ServiceError> {
    let current = domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    if patch.is_empty() {
        return Ok(ExtensionInfo::from(current));
    }
    // Validazione completa, senza scrivere.
    if let Some(Some(caller_id)) = &patch.outbound_caller_id
        && !caller_id.is_empty()
    {
        yggdrasil_telephony::validation::validate_caller_id(caller_id)
            .map_err(|error| ServiceError::from_validation(error, "outbound_caller_id", true))?;
    }
    check_encryption_change(state, tenant, number, patch.encryption).await?;
    // Le regole del browser valgono sullo stato risultante (Ruling P8):
    // `{hot_desk: true, webrtc: false}` insieme passa.
    let webrtc_on = patch.webrtc.unwrap_or(current.webrtc.is_some());
    let options = if patch.touches_options() {
        let options = patch.options(&current);
        check_options(tenant, &current, &options, webrtc_on).await?;
        Some(options)
    } else {
        if patch.webrtc == Some(true) {
            check_webrtc(&current, true)?;
        }
        None
    };
    let changes = (patch.display_name.is_some() || patch.outbound_caller_id.is_some()).then(|| {
        ExtensionChanges {
            display_name: patch
                .display_name
                .clone()
                .unwrap_or_else(|| current.display_name.clone()),
            // Vuoto: tolto (regola di `apply_changes`).
            outbound_caller_id: patch
                .outbound_caller_id
                .clone()
                .map(Option::unwrap_or_default),
        }
    });
    // Scrittura: prima le opzioni, poi nome e CallerID, la cifratura per
    // ultima. Dal primo passo che può scrivere si rigenera comunque, anche se
    // fallisce a metà (le opzioni possono liberare la postazione su AstDB e
    // poi fallire sui telefoni assegnati), come in
    // `update_extension_with_encryption`.
    let mut wrote = false;
    let written = write_patch(
        state,
        tenant,
        number,
        PatchWrites {
            options,
            changes,
            encryption: patch.encryption,
            webrtc: patch.webrtc,
        },
        &mut wrote,
    )
    .await;
    if !wrote {
        written?;
        return get_extension(state, tenant, number).await;
    }
    let reloaded = regenerate_and_reload(state).await;
    written?;
    reloaded?;
    get_extension(state, tenant, number).await
}

/// Le scritture di un [`patch`] già validato.
struct PatchWrites {
    options: Option<ExtensionOptions>,
    changes: Option<ExtensionChanges>,
    encryption: Option<Encryption>,
    webrtc: Option<bool>,
}

/// Le scritture di [`patch`], già validate; `wrote` diventa vero prima di
/// ogni passo che può scrivere: un passo che scrive e poi fallisce (per
/// esempio `apply_options`, che libera la postazione su AstDB e poi trova i
/// dispositivi sotto i telefoni assegnati) rigenera lo stesso. Il browser si
/// spegne prima delle opzioni e si accende dopo: la postazione che arriva
/// con lo spegnimento passa il controllo di `apply_options`.
async fn write_patch(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    writes: PatchWrites,
    wrote: &mut bool,
) -> Result<(), ServiceError> {
    let PatchWrites {
        options,
        changes,
        encryption,
        webrtc,
    } = writes;
    if webrtc == Some(false) {
        *wrote = true;
        apply_webrtc(state, tenant, number, false).await?;
    }
    if let Some(options) = options {
        *wrote = true;
        apply_options(state, tenant, number, options).await?;
    }
    if let Some(changes) = changes {
        *wrote = true;
        apply_changes(tenant, number, changes).await?;
    }
    if encryption.is_some() {
        *wrote = true;
        apply_encryption(state, tenant, number, encryption).await?;
    }
    if webrtc == Some(true) {
        *wrote = true;
        apply_webrtc(state, tenant, number, true).await?;
    }
    Ok(())
}

/// 422 sul campo `webrtc` con il testo della spec 12 (§8.2, §20).
fn webrtc_not_allowed() -> ServiceError {
    ServiceError::Invalid {
        field: "webrtc",
        message: WEBRTC_NOT_ALLOWED.to_string(),
    }
}

/// La regola del telefono nel browser sull'interno `candidate` (com'è dopo
/// la modifica): acceso (`webrtc_on`) solo con un numero di sole cifre e
/// fuori dalle postazioni (spec 12 §8.2).
fn check_webrtc(candidate: &Extension, webrtc_on: bool) -> Result<(), ServiceError> {
    if webrtc_on && !domain::web_allowed(candidate) {
        return Err(webrtc_not_allowed());
    }
    Ok(())
}

/// Le regole del telefono nel browser per un modulo (pannello, TUI) senza
/// scrivere: `hot_desk` e `webrtc` sono i valori del modulo (`None`: resta
/// il salvato). `NotFound` se l'interno non esiste.
pub(crate) async fn check_webrtc_change(
    tenant: &TenantContext,
    number: &str,
    hot_desk: Option<bool>,
    webrtc: Option<bool>,
) -> Result<(), ServiceError> {
    let mut candidate = domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let webrtc_on = webrtc.unwrap_or(candidate.webrtc.is_some());
    if let Some(hot_desk) = hot_desk {
        candidate.hot_desk = hot_desk;
    }
    check_webrtc(&candidate, webrtc_on)
}

/// Accende o spegne il telefono nel browser dell'interno senza rigenerare la
/// configurazione (chi la chiama la rigenera alla fine). Restituisce se il
/// campo è cambiato; a ogni cambio avvisa chi tiene credenziali o
/// connessioni del tenant (`credentials_changed`, Ruling del piano 3).
/// 422 sul campo `webrtc` se l'interno non lo può avere, `NotFound` se non
/// esiste.
pub(crate) async fn apply_webrtc(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    enabled: bool,
) -> Result<bool, ServiceError> {
    let changed = domain::set_webrtc(&tenant.db, number, enabled)
        .await
        .map_err(|error| match error {
            TelephonyError::InvalidValue(_) => webrtc_not_allowed(),
            error => ServiceError::internal(error),
        })?
        .ok_or(ServiceError::NotFound)?;
    if changed {
        state
            .services
            .events()
            .credentials_changed(tenant.slug.as_str());
    }
    Ok(changed)
}

/// Imposta il PIN di accesso alle postazioni: si conserva solo l'hash, il
/// PIN non compare in nessun messaggio né log. Numero con lettere, PIN non
/// valido o postazione: `Malformed` (400), anche se l'interno non esiste.
pub async fn set_pin(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    pin: &str,
) -> Result<(), ServiceError> {
    let found = domain::set_extension_pin(&tenant.db, tenant.slug.as_str(), number, pin)
        .await
        .map_err(|error| match error {
            TelephonyError::Conflict(message) => ServiceError::Malformed {
                field: "pin",
                message,
            },
            error => malformed("pin", error),
        })?;
    if !found {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Toglie il PIN: l'interno non può più entrare in una postazione dal
/// telefono (dal pannello sì).
pub async fn clear_pin(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), ServiceError> {
    let found = domain::clear_extension_pin(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?;
    if !found {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_extension_debug_hides_the_password() {
        let created = CreatedExtension {
            number: "100".to_string(),
            display_name: "Reception".to_string(),
            sip_username: "acme-100".to_string(),
            sip_password: "segreto-sip".to_string(),
            outbound_caller_id: None,
        };
        let debug = format!("{created:?}");
        assert!(!debug.contains("segreto-sip"), "{debug}");
        assert!(debug.contains("acme-100"), "{debug}");
    }
}
