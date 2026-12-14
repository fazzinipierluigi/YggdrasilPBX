use crate::error::TelephonyError;
use crate::sip_tls::{Encryption, TrunkTransport};
use crate::validation::{
    validate_caller_id, validate_config_value, validate_host, validate_name, validate_number_prefix,
};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use yggdrasil_db::{MongoContext, TenantSlug, is_duplicate_key_error};

pub const TRUNKS_COLLECTION: &str = "trunks";

/// Come il provider riconosce il PBX (e viceversa).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    /// Listino inserito a mano; vuoto (o assente nei documenti di prima
    /// della Fase 2) se il trunk non ne ha.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tariff: Vec<TariffLine>,
    /// Limite facoltativo di chiamate contemporanee, entrata e uscita
    /// insieme ([`MAX_CHANNELS_RANGE`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_channels: Option<u32>,
    /// «Accetta numeri non miei»: sulle uscite esterne rinviate (IVR, ring
    /// group, follow-me) presenta il numero di chi chiama davvero; altrimenti
    /// quello dell'interno o della rotta. Predefinito `false`, scritto sui
    /// trunk esistenti dalla migrazione 7.
    #[serde(default)]
    pub accepts_foreign_cli: bool,
    /// Trasporto verso l'operatore. Assente nei documenti precedenti: `udp`.
    #[serde(default)]
    pub transport: TrunkTransport,
    /// Cifratura verso l'operatore; `preferita` e `obbligatoria` chiedono
    /// `transport = tls`. Assente: `nessuna`.
    #[serde(default)]
    pub encryption: Encryption,
    pub created_at: DateTime,
}

/// Riga del listino di un trunk: costo delle chiamate verso i numeri che
/// cominciano con `prefix`. Gli importi sono interi in decimillesimi della
/// valuta (nessuna valuta gestita: si confrontano solo fra loro).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TariffLine {
    /// Solo cifre, confrontato col numero così come esce verso il trunk.
    pub prefix: String,
    /// Prezzo al minuto.
    pub per_minute: u32,
    /// Scatto alla risposta.
    pub setup: u32,
}

/// Importo massimo di una riga del listino (1000 unità della valuta).
pub const MAX_TARIFF_AMOUNT: u32 = 10_000_000;
/// Limite di chiamate contemporanee ammesso per un trunk.
pub const MAX_CHANNELS_RANGE: std::ops::RangeInclusive<u32> = 1..=1000;

fn validate_tariff(tariff: &[TariffLine]) -> Result<(), TelephonyError> {
    for (index, line) in tariff.iter().enumerate() {
        validate_number_prefix(&line.prefix)?;
        if tariff[..index]
            .iter()
            .any(|other| other.prefix == line.prefix)
        {
            return Err(TelephonyError::InvalidValue(format!(
                "prefisso '{}' ripetuto nel listino",
                line.prefix
            )));
        }
        for (label, amount) in [
            ("prezzo al minuto", line.per_minute),
            ("scatto", line.setup),
        ] {
            if amount > MAX_TARIFF_AMOUNT {
                return Err(TelephonyError::InvalidValue(format!(
                    "{label} {amount} per il prefisso '{}': al massimo {MAX_TARIFF_AMOUNT}",
                    line.prefix
                )));
            }
        }
    }
    Ok(())
}

/// Sostituisce il listino del trunk (vuoto: nessun listino). `false` se il
/// trunk non esiste.
pub async fn set_trunk_tariff(
    db: &Database,
    name: &str,
    tariff: &[TariffLine],
) -> Result<bool, TelephonyError> {
    validate_tariff(tariff)?;
    let tariff = mongodb::bson::to_bson(tariff).map_err(|error| {
        TelephonyError::InvalidValue(format!("listino non serializzabile: {error}"))
    })?;
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(doc! { "_id": name }, doc! { "$set": { "tariff": tariff } })
        .await?;
    Ok(result.matched_count > 0)
}

/// Imposta (1-1000) o toglie (`None`) il limite di chiamate contemporanee
/// del trunk, in entrata e in uscita insieme. `false` se il trunk non
/// esiste.
pub async fn set_trunk_limit(
    db: &Database,
    name: &str,
    limit: Option<u32>,
) -> Result<bool, TelephonyError> {
    let update = match limit {
        Some(limit) if !MAX_CHANNELS_RANGE.contains(&limit) => {
            return Err(TelephonyError::InvalidValue(format!(
                "limite di canali {limit}: da {} a {}",
                MAX_CHANNELS_RANGE.start(),
                MAX_CHANNELS_RANGE.end()
            )));
        }
        Some(limit) => doc! { "$set": { "max_channels": i64::from(limit) } },
        None => doc! { "$unset": { "max_channels": "" } },
    };
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(doc! { "_id": name }, update)
        .await?;
    Ok(result.matched_count > 0)
}

/// Imposta l'opzione «accetta numeri non miei». `false` se il trunk non
/// esiste.
pub async fn set_trunk_foreign_cli(
    db: &Database,
    name: &str,
    accepts: bool,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "accepts_foreign_cli": accepts } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Costo `(prezzo al minuto, scatto)` di una chiamata verso `number` (il
/// numero come esce verso il trunk, dopo `strip`/`prepend`; un `+` in testa
/// non conta) secondo la riga col prefisso più lungo. Senza listino o
/// senza una riga che corrisponde: `(0, 0)`.
pub fn trunk_cost(trunk: &Trunk, number: &str) -> (u32, u32) {
    let digits = number.strip_prefix('+').unwrap_or(number);
    trunk
        .tariff
        .iter()
        .filter(|line| digits.starts_with(&line.prefix))
        .max_by_key(|line| line.prefix.len())
        .map_or((0, 0), |line| (line.per_minute, line.setup))
}

/// Trunk del gruppo dal più economico per `number` ([`trunk_cost`]: prezzo
/// al minuto, poi scatto), a parità nell'ordine dell'elenco. La strategia
/// del gruppo non conta. I trunk del gruppo che non sono in `trunks` (per
/// esempio cancellati o non utilizzabili) sono tolti.
pub fn order_by_cost(
    group: &crate::route::TrunkGroup,
    trunks: &[Trunk],
    number: &str,
) -> Vec<String> {
    let mut found: Vec<(&String, (u32, u32))> = group
        .trunks
        .iter()
        .filter_map(|name| {
            trunks
                .iter()
                .find(|trunk| &trunk.name == name)
                .map(|trunk| (name, trunk_cost(trunk, number)))
        })
        .collect();
    // Ordinamento stabile: a parità resta l'ordine dell'elenco.
    found.sort_by_key(|(_, cost)| *cost);
    found.into_iter().map(|(name, _)| name.clone()).collect()
}

/// Campi del trunk introdotti in Fase 1. `TrunkOptions::default()` è il
/// trunk di Fase 0: registrazione, nessun CallerID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrunkOptions {
    pub auth_mode: TrunkAuthMode,
    pub caller_id: Option<String>,
}

/// Regole del TLS di un trunk (spec §12): `tls` chiede il TLS della
/// piattaforma acceso; `preferita` e `obbligatoria` chiedono il trasporto
/// `tls`.
pub fn check_trunk_tls(
    transport: TrunkTransport,
    encryption: Encryption,
    tls_enabled: bool,
) -> Result<(), TelephonyError> {
    if transport == TrunkTransport::Tls && !tls_enabled {
        return Err(TelephonyError::InvalidValue(
            crate::extension::ENCRYPTION_OFF_MESSAGE.to_string(),
        ));
    }
    if encryption.requires_tls() && transport != TrunkTransport::Tls {
        return Err(TelephonyError::InvalidValue(
            "La cifratura del trunk richiede il trasporto TLS".to_string(),
        ));
    }
    Ok(())
}

/// Porta proposta dal pannello per il trasporto scelto.
pub fn proposed_port(transport: TrunkTransport) -> u16 {
    match transport {
        TrunkTransport::Udp => 5060,
        TrunkTransport::Tls => crate::sip_tls::SIP_TLS_PORT,
    }
}

/// Imposta trasporto e cifratura del trunk; `None` tiene il valore salvato
/// (la regola vale sul risultato). `false` se il trunk non esiste.
pub async fn set_trunk_tls(
    db: &Database,
    name: &str,
    transport: Option<TrunkTransport>,
    encryption: Option<Encryption>,
    tls_enabled: bool,
) -> Result<bool, TelephonyError> {
    let Some(current) = find_trunk(db, name).await? else {
        return Ok(false);
    };
    let transport = transport.unwrap_or(current.transport);
    let encryption = encryption.unwrap_or(current.encryption);
    // Con il TLS spento si lascia tenere il valore già salvato.
    if transport != current.transport || encryption != current.encryption {
        check_trunk_tls(transport, encryption, tls_enabled)?;
    }
    let to_bson =
        |error: mongodb::bson::ser::Error| TelephonyError::InvalidValue(error.to_string());
    let set = doc! {
        "transport": mongodb::bson::to_bson(&transport).map_err(to_bson)?,
        "encryption": mongodb::bson::to_bson(&encryption).map_err(to_bson)?,
    };
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(doc! { "_id": name }, doc! { "$set": set })
        .await?;
    Ok(result.matched_count > 0)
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
    validate_name(name)?;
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
        tariff: Vec::new(),
        max_channels: None,
        accepts_foreign_cli: false,
        transport: TrunkTransport::Udp,
        encryption: Encryption::Nessuna,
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
        // Ordine stabile: la generazione della configurazione non dipende
        // dall\'ordine naturale di MongoDB (che un ripristino cambia).
        .sort(doc! { "_id": 1 })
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
    let auth_mode = current.auth_mode;
    write_update(db, &current, set, host, port, auth_mode).await?;
    Ok(true)
}

/// Scrive la modifica di `current` (letto prima) con i cambi
/// dell'approvazione. La scrittura vale solo se host, porta e modo sono
/// ancora quelli letti: altrimenti l'approvazione calcolata qui sarebbe
/// sbagliata (per esempio un host cambiato da un'altra richiesta e appena
/// approvato resterebbe approvato con i valori di questa) ed è
/// `TelephonyError::Modified`, come se il trunk fosse sparito nel frattempo.
async fn write_update(
    db: &Database,
    current: &Trunk,
    set: Document,
    host: &str,
    port: u16,
    auth_mode: TrunkAuthMode,
) -> Result<(), TelephonyError> {
    let stored_mode = match current.auth_mode {
        // Un documento anteriore alla migrazione v1 non ha il campo.
        TrunkAuthMode::Registration => doc! { "$in": ["registration", null] },
        TrunkAuthMode::Ip => doc! { "$eq": "ip" },
    };
    let filter = doc! {
        "_id": &current.name,
        "host": &current.host,
        "port": current.port as i32,
        "auth_mode": stored_mode,
    };
    let update = update_with_approval(set, current, host, port, auth_mode);
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(filter, update)
        .await?;
    if result.matched_count == 0 {
        return Err(TelephonyError::Modified);
    }
    Ok(())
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
    let Some(current) = find_trunk(db, name).await? else {
        // Prima la validazione, come se il trunk esistesse.
        checked_credentials(host, username, password, options)?;
        return Ok(false);
    };
    update_trunk_with_options_from(
        db,
        &current,
        display_name,
        host,
        port,
        username,
        password,
        options,
    )
    .await?;
    Ok(true)
}

/// Come `update_trunk_with_options`, a partire da `current` già letto:
/// `TelephonyError::Modified` se nel frattempo host, porta o modo del trunk
/// sono cambiati o il trunk è sparito. Esposta per provare questa corsa.
#[allow(clippy::too_many_arguments)]
pub async fn update_trunk_with_options_from(
    db: &Database,
    current: &Trunk,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    options: &TrunkOptions,
) -> Result<(), TelephonyError> {
    let (username, password) = checked_credentials(host, username, password, options)?;
    let set = doc! {
        "display_name": display_name,
        "host": host,
        "port": port as i32,
        "username": username,
        "password": password,
        "auth_mode": options.auth_mode.as_storage_str(),
        "caller_id": options.caller_id.as_deref(),
    };
    write_update(db, current, set, host, port, options.auth_mode).await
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

/// Richiesta del tenant di riesaminare un trunk `ip` rifiutato: torna in
/// attesa, motivo tolto. `false` se il trunk non esiste, non è `ip` o non è
/// rifiutato.
pub async fn request_trunk_approval(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(
            doc! {
                "_id": name,
                "auth_mode": TrunkAuthMode::Ip.as_storage_str(),
                "approval": TrunkApproval::Rejected.as_storage_str(),
            },
            doc! {
                "$set": { "approval": TrunkApproval::Pending.as_storage_str() },
                "$unset": { "rejection_reason": "" },
            },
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

/// Chi controlla l'host di un trunk (vedi [`ensure_host_available`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostScope {
    /// Creazione o modifica da parte del tenant.
    TenantWrite,
    /// Approvazione di un trunk `ip` da parte della piattaforma.
    Approval,
}

/// Trunk che occupa l'host chiesto. Solo per la piattaforma: verso il
/// tenant non va mostrato (non deve sapere chi usa un host).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostHolder {
    pub tenant: String,
    pub name: String,
    pub auth_mode: TrunkAuthMode,
}

/// Messaggio di host occupato verso il tenant: non nomina né il tenant né
/// il trunk che usano l'host.
pub fn host_unavailable_message(host: &str) -> String {
    format!("l'host '{host}' è già usato da un altro trunk e uno dei due è autenticato per IP")
}

/// Trunk che impediscono al trunk `name` del tenant `tenant` (modo
/// `auth_mode`) di usare `host`; vuoto se l'host è libero. Gli host si
/// confrontano come nella generazione (`config_gen::host_key`: IP in forma
/// canonica, nomi in minuscolo) e c'è conflitto solo se uno dei due trunk è
/// `ip`: due trunk con registrazione sullo stesso provider restano ammessi.
///
/// Un trunk è *vivo* se entra nella configurazione: `ip` approvato o con
/// registrazione (di tenant in qualunque stato). Secondo `scope`:
/// - `TenantWrite`, nello stesso tenant: ogni altro trunk, in qualunque
///   stato (come prima dell'approvazione);
/// - `TenantWrite`, fra tenant, modo `ip`: nessun controllo, il trunk nasce
///   in attesa e il conflitto emerge all'approvazione (così un trunk in
///   attesa o rifiutato di un tenant non blocca l'host agli altri);
/// - `TenantWrite`, fra tenant, modo registrazione: solo i trunk `ip`
///   approvati;
/// - `Approval`: ogni trunk vivo di qualunque tenant, escluso il trunk
///   stesso; in attesa e rifiutati ignorati.
///
/// Controllo e scrittura non sono atomici: due richieste concorrenti
/// possono ancora creare due trunk vivi sullo stesso host (la generazione lo
/// gestisce comunque, senza `identify`).
pub async fn ensure_host_available(
    mongo: &MongoContext,
    tenant: &TenantSlug,
    name: &str,
    host: &str,
    auth_mode: TrunkAuthMode,
    scope: HostScope,
) -> Result<Vec<HostHolder>, TelephonyError> {
    // Un trunk `ip` scritto dal tenant si confronta solo col suo tenant:
    // gli altri non si leggono.
    let only_own = scope == HostScope::TenantWrite && auth_mode == TrunkAuthMode::Ip;
    let mut snapshot = TrunkSnapshot::new();
    for slug in yggdrasil_db::list_tenant_slugs(mongo).await? {
        let slug = TenantSlug::parse(&slug)?;
        if only_own && slug != *tenant {
            continue;
        }
        let trunks = list_trunks(&mongo.tenant(&slug)).await?;
        snapshot.insert(slug, trunks);
    }
    Ok(host_holders(
        &snapshot, tenant, name, host, auth_mode, scope,
    ))
}

/// Trunk di ogni tenant, letti una volta (per esempio per l'elenco dei
/// trunk `ip` della piattaforma, dove si controllano molti host).
pub type TrunkSnapshot = HashMap<TenantSlug, Vec<Trunk>>;

/// L'istantanea dei trunk di tutti i tenant registrati (qualunque stato).
pub async fn trunk_snapshot(mongo: &MongoContext) -> Result<TrunkSnapshot, TelephonyError> {
    let mut snapshot = TrunkSnapshot::new();
    for slug in yggdrasil_db::list_tenant_slugs(mongo).await? {
        let slug = TenantSlug::parse(&slug)?;
        let trunks = list_trunks(&mongo.tenant(&slug)).await?;
        snapshot.insert(slug, trunks);
    }
    Ok(snapshot)
}

/// Le regole di [`ensure_host_available`] su un'istantanea già letta: i
/// trunk che impediscono al trunk `name` del tenant `tenant` di usare
/// `host`, in ordine di tenant (slug) e di trunk come nell'istantanea.
pub fn host_holders(
    snapshot: &TrunkSnapshot,
    tenant: &TenantSlug,
    name: &str,
    host: &str,
    auth_mode: TrunkAuthMode,
    scope: HostScope,
) -> Vec<HostHolder> {
    let key = crate::config_gen::host_key(host);
    let mut slugs: Vec<&TenantSlug> = snapshot.keys().collect();
    slugs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let mut holders = Vec::new();
    for slug in slugs {
        let same_tenant = slug == tenant;
        if scope == HostScope::TenantWrite && !same_tenant && auth_mode == TrunkAuthMode::Ip {
            continue;
        }
        for other in snapshot.get(slug).into_iter().flatten() {
            if same_tenant && other.name == name {
                continue;
            }
            let either_ip = auth_mode == TrunkAuthMode::Ip || other.auth_mode == TrunkAuthMode::Ip;
            if !either_ip || crate::config_gen::host_key(&other.host) != key {
                continue;
            }
            let approved_ip = other.auth_mode == TrunkAuthMode::Ip
                && other.approval == Some(TrunkApproval::Approved);
            let live = other.auth_mode == TrunkAuthMode::Registration || approved_ip;
            let counts = match scope {
                HostScope::TenantWrite if same_tenant => true,
                HostScope::TenantWrite => approved_ip,
                HostScope::Approval => live,
            };
            if counts {
                holders.push(HostHolder {
                    tenant: slug.as_str().to_string(),
                    name: other.name.clone(),
                    auth_mode: other.auth_mode,
                });
            }
        }
    }
    holders
}
