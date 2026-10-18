use crate::error::TelephonyError;
use crate::validation::{
    validate_caller_id, validate_config_value, validate_host, validate_identifier,
};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, is_duplicate_key_error};

pub const TRUNKS_COLLECTION: &str = "trunks";

/// Come il provider riconosce il PBX (e viceversa).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrunkAuthMode {
    /// Registrazione con username e password (comportamento di Fase 0).
    #[default]
    Registration,
    /// Nessuna registrazione né credenziali: il provider è riconosciuto
    /// dall'indirizzo `host`.
    Ip,
}

impl TrunkAuthMode {
    /// Valore memorizzato su MongoDB, identico a quello di serde (vedi
    /// `QueueStrategy::as_storage_str`).
    pub fn as_storage_str(self) -> &'static str {
        match self {
            TrunkAuthMode::Registration => "registration",
            TrunkAuthMode::Ip => "ip",
        }
    }
}

/// Stato dell'approvazione di un trunk `ip` da parte della piattaforma: un
/// trunk riconosciuto dall'indirizzo prende le chiamate di quell'host, e
/// l'host lo sceglie il tenant. Solo i trunk `Approved` entrano nella
/// configurazione generata (`config_gen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrunkApproval {
    /// Creato o con host, porta o modo cambiati: in attesa della piattaforma.
    Pending,
    Approved,
    /// Rifiutato o revocato dalla piattaforma, con un motivo facoltativo.
    Rejected,
}

impl TrunkApproval {
    /// Valore memorizzato su MongoDB, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            TrunkApproval::Pending => "pending",
            TrunkApproval::Approved => "approved",
            TrunkApproval::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trunk {
    #[serde(rename = "_id")]
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    /// Vuoto con `TrunkAuthMode::Ip`.
    pub username: String,
    /// Vuota con `TrunkAuthMode::Ip`.
    pub password: String,
    /// Assente nei documenti creati prima della Fase 1 → `Registration`
    /// (la migrazione v1 di telefonia scrive comunque il campo).
    #[serde(default)]
    pub auth_mode: TrunkAuthMode,
    /// Numero presentato di default sulle chiamate in uscita dal trunk.
    #[serde(default)]
    pub caller_id: Option<String>,
    /// Approvazione della piattaforma: `Some` per i trunk `Ip`, `None` (campo
    /// assente) per quelli con registrazione. Un trunk `ip` senza il campo
    /// (scritto prima della migrazione v2) non è approvato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<TrunkApproval>,
    /// Motivo del rifiuto, se la piattaforma l'ha dato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
    pub created_at: DateTime,
}

/// Campi del trunk introdotti in Fase 1. `TrunkOptions::default()` è il
/// trunk di Fase 0: registrazione, nessun CallerID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrunkOptions {
    pub auth_mode: TrunkAuthMode,
    pub caller_id: Option<String>,
}

/// Host di un trunk secondo la modalità: un nome o un IP singolo
/// (`validate_host`); con `Ip` solo un IP letterale. Un trunk `ip` è
/// riconosciuto dall'indirizzo da cui arrivano le richieste: con un nome il
/// controllo degli host condivisi (`ensure_host_available`, testuale) si
/// aggirerebbe con due nomi che risolvono allo stesso IP. Usato anche dalla
/// generazione per i documenti scritti direttamente in MongoDB.
pub fn validate_trunk_host(host: &str, auth_mode: TrunkAuthMode) -> Result<(), TelephonyError> {
    validate_host(host)?;
    if auth_mode == TrunkAuthMode::Ip && host.parse::<std::net::IpAddr>().is_err() {
        return Err(TelephonyError::InvalidIdentifier(format!(
            "host '{}': un trunk autenticato per IP richiede un indirizzo IP, non un nome",
            host.escape_debug()
        )));
    }
    Ok(())
}

/// Valida i campi scritti in `pjsip.conf` e restituisce le credenziali da
/// memorizzare: con `Ip` stringhe vuote, qualunque cosa sia stata passata.
///
/// L'ordine dei controlli (host, CallerID, username, password, dopo il nome)
/// è ripetuto in `yggdrasil-server/src/services/trunks.rs` (`check_fields`)
/// per attribuire l'errore al campo: va cambiato in entrambi.
fn checked_credentials(
    host: &str,
    username: &str,
    password: &str,
    options: &TrunkOptions,
) -> Result<(String, String), TelephonyError> {
    validate_trunk_host(host, options.auth_mode)?;
    if let Some(caller_id) = &options.caller_id {
        validate_caller_id(caller_id)?;
    }
    match options.auth_mode {
        TrunkAuthMode::Registration => {
            validate_config_value(username)?;
            validate_config_value(password)?;
            Ok((username.to_string(), password.to_string()))
        }
        TrunkAuthMode::Ip => Ok((String::new(), String::new())),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn create_trunk(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<Trunk, TelephonyError> {
    create_trunk_with_options(
        db,
        name,
        display_name,
        host,
        port,
        username,
        password,
        &TrunkOptions::default(),
    )
    .await
}

/// Come `create_trunk`, con modalità di autenticazione e CallerID.
#[allow(clippy::too_many_arguments)]
pub async fn create_trunk_with_options(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    options: &TrunkOptions,
) -> Result<Trunk, TelephonyError> {
    validate_identifier(name)?;
    let (username, password) = checked_credentials(host, username, password, options)?;
    let trunk = Trunk {
        name: name.to_string(),
        display_name: display_name.to_string(),
        host: host.to_string(),
        port,
        username,
        password,
        auth_mode: options.auth_mode,
        caller_id: options.caller_id.clone(),
        approval: (options.auth_mode == TrunkAuthMode::Ip).then_some(TrunkApproval::Pending),
        rejection_reason: None,
        created_at: DateTime::now(),
    };
    db.collection::<Trunk>(TRUNKS_COLLECTION)
        .insert_one(trunk.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(trunk)
}

pub async fn find_trunk(db: &Database, name: &str) -> Result<Option<Trunk>, TelephonyError> {
    Ok(db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

pub async fn list_trunks(db: &Database) -> Result<Vec<Trunk>, TelephonyError> {
    let mut cursor = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .find(doc! {})
        .await?;
    let mut result = Vec::new();
    while let Some(trunk) = cursor.try_next().await? {
        result.push(trunk);
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub async fn update_trunk(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<bool, TelephonyError> {
    validate_host(host)?;
    validate_config_value(username)?;
    validate_config_value(password)?;
    let Some(current) = find_trunk(db, name).await? else {
        return Ok(false);
    };
    let set = doc! {
        "display_name": display_name,
        "host": host,
        "port": port as i32,
        "username": username,
        "password": password,
    };
    let update = update_with_approval(set, &current, host, port, current.auth_mode);
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(doc! { "_id": name }, update)
        .await?;
    Ok(result.matched_count > 0)
}

/// Documento di modifica di `current` con i campi `set`, verso `host`,
/// `port` e `auth_mode`, con i cambi dell'approvazione:
/// - verso registrazione: approvazione e motivo tolti;
/// - un trunk `ip` con host, porta o modo cambiati (o senza approvazione):
///   di nuovo in attesa, motivo tolto, perché la piattaforma ha approvato
///   un altro indirizzo;
/// - altrimenti (solo nome, CallerID, credenziali): invariata.
fn update_with_approval(
    mut set: Document,
    current: &Trunk,
    host: &str,
    port: u16,
    auth_mode: TrunkAuthMode,
) -> Document {
    match auth_mode {
        TrunkAuthMode::Registration => doc! {
            "$set": set,
            "$unset": { "approval": "", "rejection_reason": "" },
        },
        TrunkAuthMode::Ip => {
            let changed = current.auth_mode != TrunkAuthMode::Ip
                || current.host != host
                || current.port != port
                || current.approval.is_none();
            if changed {
                set.insert("approval", TrunkApproval::Pending.as_storage_str());
                doc! { "$set": set, "$unset": { "rejection_reason": "" } }
            } else {
                doc! { "$set": set }
            }
        }
    }
}

/// Come `update_trunk`, sostituendo anche modalità di autenticazione e
/// CallerID. `update_trunk` invece non tocca i campi di Fase 1.
#[allow(clippy::too_many_arguments)]
pub async fn update_trunk_with_options(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    options: &TrunkOptions,
) -> Result<bool, TelephonyError> {
    let (username, password) = checked_credentials(host, username, password, options)?;
    let Some(current) = find_trunk(db, name).await? else {
        return Ok(false);
    };
    let set = doc! {
        "display_name": display_name,
        "host": host,
        "port": port as i32,
        "username": username,
        "password": password,
        "auth_mode": options.auth_mode.as_storage_str(),
        "caller_id": options.caller_id.as_deref(),
    };
    let update = update_with_approval(set, &current, host, port, options.auth_mode);
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(doc! { "_id": name }, update)
        .await?;
    Ok(result.matched_count > 0)
}

/// Approva il trunk `ip` `name` se ha ancora `host` e `port`, quelli su cui
/// la piattaforma ha controllato l'unicità dell'host; toglie il motivo di un
/// rifiuto precedente. `false` se il trunk non esiste, non è `ip` o è
/// cambiato nel frattempo.
pub async fn approve_trunk(
    db: &Database,
    name: &str,
    host: &str,
    port: u16,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(
            doc! {
                "_id": name,
                "auth_mode": TrunkAuthMode::Ip.as_storage_str(),
                "host": host,
                "port": port as i32,
            },
            doc! {
                "$set": { "approval": TrunkApproval::Approved.as_storage_str() },
                "$unset": { "rejection_reason": "" },
            },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Rifiuta (o revoca) il trunk `ip` `name`, con un motivo facoltativo.
/// `false` se il trunk non esiste o non è `ip`.
pub async fn reject_trunk(
    db: &Database,
    name: &str,
    reason: Option<&str>,
) -> Result<bool, TelephonyError> {
    let update = match reason {
        Some(reason) => doc! { "$set": {
            "approval": TrunkApproval::Rejected.as_storage_str(),
            "rejection_reason": reason,
        } },
        None => doc! {
            "$set": { "approval": TrunkApproval::Rejected.as_storage_str() },
            "$unset": { "rejection_reason": "" },
        },
    };
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(
            doc! { "_id": name, "auth_mode": TrunkAuthMode::Ip.as_storage_str() },
            update,
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Cancella il trunk. `Conflict` se una rotta (in uscita o in entrata) lo
/// usa: la configurazione generata la farebbe puntare a un endpoint
/// inesistente.
pub async fn delete_trunk(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    if crate::route::trunk_in_use(db, name).await? {
        return Err(TelephonyError::Conflict(format!(
            "il trunk '{name}' è usato da una o più rotte"
        )));
    }
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Verifica che `host` possa essere usato dal trunk `name` del tenant
/// `tenant`: `Conflict` se un altro trunk della piattaforma (di qualunque
/// tenant, attivo o sospeso) ha lo stesso host e uno dei due è `Ip`. Gli
/// host si confrontano come nella generazione (`config_gen::host_key`: IP
/// in forma canonica, nomi in minuscolo); per un host condiviso la
/// generazione non scriverebbe la `identify` e il trunk per IP non
/// riconoscerebbe le chiamate in entrata. Due trunk con registrazione sullo
/// stesso provider restano ammessi.
///
/// Contano i trunk in ogni stato di approvazione (anche in attesa o
/// rifiutati). Il messaggio di `Conflict` arriva al tenant: non nomina il
/// tenant né il trunk che usano l'host.
///
/// Controllo e scrittura non sono atomici: due richieste concorrenti
/// possono ancora creare due trunk sullo stesso host (la generazione lo
/// gestisce comunque, senza `identify`).
pub async fn ensure_host_available(
    mongo: &MongoContext,
    tenant: &TenantSlug,
    name: &str,
    host: &str,
    auth_mode: TrunkAuthMode,
) -> Result<(), TelephonyError> {
    let key = crate::config_gen::host_key(host);
    let mut tenants = mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .find(doc! {})
        .await?;
    while let Some(document) = tenants.try_next().await? {
        let slug = TenantSlug::parse(&document.slug)?;
        for other in list_trunks(&mongo.tenant(&slug)).await? {
            if slug == *tenant && other.name == name {
                continue;
            }
            let either_ip = auth_mode == TrunkAuthMode::Ip || other.auth_mode == TrunkAuthMode::Ip;
            if either_ip && crate::config_gen::host_key(&other.host) == key {
                return Err(TelephonyError::Conflict(format!(
                    "l'host '{host}' è già usato da un altro trunk e uno dei due è autenticato per IP"
                )));
            }
        }
    }
    Ok(())
}
