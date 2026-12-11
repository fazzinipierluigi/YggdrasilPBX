//! Rotte in uscita e in entrata: elenco, lettura, creazione, modifica,
//! cancellazione e riordino delle rotte in uscita; regole ordinate delle
//! rotte (sostituzione e riordino). Per le rotte ogni valore non valido è
//! 422 (`Invalid`), anche un identificatore, come nelle API di Fase 1.

use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use utoipa::ToSchema;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::recording::RecordOption;
use yggdrasil_telephony::route::{
    self as domain, Destination, InboundRoute, InboundRule, MoveDirection, OutboundRoute,
    OutboundRule, TrunkGroup, validate_destination, validate_strip,
};
use yggdrasil_telephony::validation::{
    validate_caller_id, validate_did, validate_name, validate_pattern, validate_prepend,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct OutboundRouteInfo {
    pub name: String,
    pub priority: u32,
    pub pattern: String,
    pub strip: u8,
    pub prepend: String,
    /// Primo trunk del gruppo «altrimenti»: per ora REST, pannello e TUI
    /// vedono e modificano solo quello.
    pub trunk: String,
    pub caller_id: Option<String>,
    /// Regole in ordine di valutazione: vince la prima che corrisponde.
    pub rules: Vec<OutboundRule>,
    /// Gruppo «altrimenti» intero (`trunk` ne è il primo).
    pub fallback: TrunkGroup,
    /// Registrazione delle chiamate della rotta.
    pub record: RecordOption,
}

impl From<OutboundRoute> for OutboundRouteInfo {
    fn from(route: OutboundRoute) -> Self {
        Self {
            name: route.name,
            priority: route.priority,
            pattern: route.pattern,
            strip: route.strip,
            prepend: route.prepend,
            trunk: route.fallback.trunks.first().cloned().unwrap_or_default(),
            caller_id: route.caller_id,
            rules: route.rules,
            fallback: route.fallback,
            record: route.record,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct InboundRouteInfo {
    pub name: String,
    pub trunk: String,
    pub did: String,
    /// Destinazione «altrimenti».
    pub destination: Destination,
    /// Regole in ordine di valutazione: vince la prima che corrisponde.
    pub rules: Vec<InboundRule>,
    /// Classe per le uscite esterne: obbligatoria con una destinazione
    /// `external`.
    pub external_class: Option<String>,
    /// Registrazione delle chiamate della rotta.
    pub record: RecordOption,
}

impl From<InboundRoute> for InboundRouteInfo {
    fn from(route: InboundRoute) -> Self {
        Self {
            name: route.name,
            trunk: route.trunk,
            did: route.did,
            destination: route.destination,
            rules: route.rules,
            external_class: route.external_class,
            record: route.record,
        }
    }
}

/// Nuova rotta in uscita; `caller_id` vuoto equivale ad assente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOutboundRoute {
    pub name: String,
    pub priority: u32,
    pub pattern: String,
    pub strip: u8,
    pub prepend: String,
    pub trunk: String,
    pub caller_id: Option<String>,
}

/// Modifica di una rotta in uscita (il nome non cambia); `caller_id` vuoto
/// o assente toglie il CallerID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundRouteChanges {
    pub priority: u32,
    pub pattern: String,
    pub strip: u8,
    pub prepend: String,
    pub trunk: String,
    pub caller_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInboundRoute {
    pub name: String,
    pub trunk: String,
    /// Numero esatto oppure `any`.
    pub did: String,
    pub destination: Destination,
    /// Classe per le uscite esterne; vuota equivale ad assente.
    pub external_class: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundRouteChanges {
    pub trunk: String,
    pub did: String,
    pub destination: Destination,
}

/// Modifica parziale di una rotta in uscita (API v1): un campo assente
/// resta quello salvato; `caller_id` `Some(None)` (o vuoto) toglie il
/// CallerID. `trunk` sostituisce solo il primo trunk del gruppo
/// «altrimenti», come [`update_outbound_route`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutboundRoutePatch {
    pub priority: Option<u32>,
    pub pattern: Option<String>,
    pub strip: Option<u8>,
    pub prepend: Option<String>,
    pub trunk: Option<String>,
    pub caller_id: Option<Option<String>>,
}

/// Modifica parziale di una rotta in entrata (API v1): un campo assente
/// resta quello salvato; `destination` si sostituisce intera;
/// `external_class` `Some(None)` (o vuota) toglie la classe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboundRoutePatch {
    pub trunk: Option<String>,
    pub did: Option<String>,
    pub destination: Option<Destination>,
    pub external_class: Option<Option<String>>,
}

/// Valore non valido del campo `field` (422).
fn at(field: &'static str) -> impl Fn(TelephonyError) -> ServiceError {
    move |error| ServiceError::from_validation(error, field, false)
}

/// Campi di una rotta in uscita nello stesso ordine del dominio
/// (`validate_outbound` in `yggdrasil-telephony/src/route.rs`, dopo il nome):
/// va cambiato in entrambi.
fn check_outbound(
    pattern: &str,
    strip: u8,
    prepend: &str,
    caller_id: Option<&str>,
) -> Result<(), ServiceError> {
    validate_pattern(pattern).map_err(at("pattern"))?;
    validate_strip(strip).map_err(at("strip"))?;
    validate_prepend(prepend).map_err(at("prepend"))?;
    if let Some(caller_id) = caller_id {
        validate_caller_id(caller_id).map_err(at("caller_id"))?;
    }
    Ok(())
}

/// Campi di una rotta in entrata nello stesso ordine del dominio
/// (`check_inbound` in `yggdrasil-telephony/src/route.rs`, dopo il nome): va
/// cambiato in entrambi.
fn check_inbound(did: &str, destination: &Destination) -> Result<(), ServiceError> {
    validate_did(did).map_err(at("did"))?;
    validate_destination(destination).map_err(at("destination_number"))?;
    Ok(())
}

/// Errore di scrittura del dominio dopo i controlli di formato, escluso il
/// duplicato (vedi [`duplicate`]). Un riferimento mancante è del trunk se
/// il trunk non esiste, altrimenti della destinazione.
async fn write_error(tenant: &TenantContext, error: TelephonyError, trunk: &str) -> ServiceError {
    match error {
        TelephonyError::NotFound(message) => {
            let field = match yggdrasil_telephony::trunk::find_trunk(&tenant.db, trunk).await {
                Ok(Some(_)) => "destination_number",
                Ok(None) => "trunk",
                Err(error) => return ServiceError::internal(error),
            };
            ServiceError::ReferenceMissing { field, message }
        }
        error @ TelephonyError::ExternalClassRequired => {
            ServiceError::from_validation(error, "external_class", false)
        }
        error @ TelephonyError::Cycle(_) => {
            ServiceError::from_validation(error, "destination_number", false)
        }
        error => ServiceError::from_validation(error, "name", false),
    }
}

/// Duplicato in creazione: del nome se una rotta con quel nome esiste già,
/// altrimenti di `unique` (la priorità o il DID sul trunk).
fn duplicate(name_taken: bool, unique: &'static str) -> ServiceError {
    ServiceError::Duplicate {
        field: if name_taken { "name" } else { unique },
    }
}

// --- Rotte in uscita ---

/// In ordine di priorità crescente (ordine di valutazione).
pub async fn list_outbound_routes(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<OutboundRouteInfo>, ServiceError> {
    let routes = domain::list_outbound_routes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(routes.into_iter().map(OutboundRouteInfo::from).collect())
}

pub async fn get_outbound_route(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<OutboundRouteInfo, ServiceError> {
    domain::find_outbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .map(OutboundRouteInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_outbound_route(
    state: &AppState,
    tenant: &TenantContext,
    input: NewOutboundRoute,
) -> Result<OutboundRouteInfo, ServiceError> {
    let caller_id = non_empty(input.caller_id);
    validate_name(&input.name).map_err(at("name"))?;
    check_outbound(
        &input.pattern,
        input.strip,
        &input.prepend,
        caller_id.as_deref(),
    )?;
    let result = domain::create_outbound_route(
        &tenant.db,
        &input.name,
        input.priority,
        &input.pattern,
        input.strip,
        &input.prepend,
        &TrunkGroup::single(&input.trunk),
        caller_id.as_deref(),
    )
    .await;
    let route = match result {
        Ok(route) => route,
        Err(TelephonyError::AlreadyExists) => {
            return Err(duplicate(
                outbound_exists(tenant, &input.name).await?,
                "priority",
            ));
        }
        Err(error) => return Err(write_error(tenant, error, &input.trunk).await),
    };
    regenerate_and_reload(state).await?;
    Ok(OutboundRouteInfo::from(route))
}

pub async fn update_outbound_route(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: OutboundRouteChanges,
) -> Result<(), ServiceError> {
    // Il dominio restituisce `NotFound` anche per il trunk mancante:
    // l'esistenza della rotta si controlla prima, così una rotta
    // inesistente è `NotFound` e un riferimento mancante `ReferenceMissing`.
    let Some(current) = domain::find_outbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
    else {
        return Err(ServiceError::NotFound);
    };
    let caller_id = non_empty(changes.caller_id);
    check_outbound(
        &changes.pattern,
        changes.strip,
        &changes.prepend,
        caller_id.as_deref(),
    )?;
    let result = domain::update_outbound_route(
        &tenant.db,
        name,
        changes.priority,
        &changes.pattern,
        changes.strip,
        &changes.prepend,
        // Qui si modifica solo il primo trunk di «altrimenti»: gli altri e la
        // strategia restano quelli letti.
        &current.fallback.with_first(&changes.trunk),
        caller_id.as_deref(),
    )
    .await;
    let updated = match result {
        Ok(updated) => updated,
        Err(TelephonyError::AlreadyExists) => return Err(duplicate(false, "priority")),
        Err(error) => return Err(write_error(tenant, error, &changes.trunk).await),
    };
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Modifica parziale (API v1): unisce `patch` alla rotta salvata e passa da
/// [`update_outbound_route`], che controlla tutti i campi (formato, trunk,
/// priorità) prima dell'unica scrittura e rigenera una volta. Restituisce
/// la rotta riletta.
pub async fn patch_outbound(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    patch: OutboundRoutePatch,
) -> Result<OutboundRouteInfo, ServiceError> {
    let current = get_outbound_route(state, tenant, name).await?;
    let changes = OutboundRouteChanges {
        priority: patch.priority.unwrap_or(current.priority),
        pattern: patch.pattern.unwrap_or(current.pattern),
        strip: patch.strip.unwrap_or(current.strip),
        prepend: patch.prepend.unwrap_or(current.prepend),
        trunk: patch.trunk.unwrap_or(current.trunk),
        caller_id: patch.caller_id.unwrap_or(current.caller_id),
    };
    update_outbound_route(state, tenant, name, changes).await?;
    get_outbound_route(state, tenant, name).await
}

pub async fn delete_outbound_route(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = domain::delete_outbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Sposta la rotta di un posto nell'ordine di valutazione scambiando la
/// priorità con la vicina; già in cima o in fondo non cambia nulla.
pub async fn move_outbound_route(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    direction: MoveDirection,
) -> Result<(), ServiceError> {
    domain::move_outbound_route(&tenant.db, name, direction)
        .await
        .map_err(move_error)?;
    regenerate_and_reload(state).await
}

/// Esito di un riordino fallito: la rotta sparita è `NotFound`; nessuna
/// priorità libera (`Conflict`) o una priorità presa nel frattempo da
/// un'altra scrittura (`AlreadyExists`) vogliono dire che l'elenco è
/// cambiato, da rileggere (`Modified`, 409); il resto è interno.
fn move_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::NotFound(_) => ServiceError::NotFound,
        TelephonyError::Conflict(_) | TelephonyError::AlreadyExists => ServiceError::Modified,
        error => ServiceError::internal(error),
    }
}

async fn outbound_exists(tenant: &TenantContext, name: &str) -> Result<bool, ServiceError> {
    Ok(domain::find_outbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some())
}

// --- Rotte in entrata ---

/// Ordinate per trunk e DID.
pub async fn list_inbound_routes(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<InboundRouteInfo>, ServiceError> {
    let routes = domain::list_inbound_routes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(routes.into_iter().map(InboundRouteInfo::from).collect())
}

pub async fn get_inbound_route(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<InboundRouteInfo, ServiceError> {
    domain::find_inbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .map(InboundRouteInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_inbound_route(
    state: &AppState,
    tenant: &TenantContext,
    input: NewInboundRoute,
) -> Result<InboundRouteInfo, ServiceError> {
    validate_name(&input.name).map_err(at("name"))?;
    check_inbound(&input.did, &input.destination)?;
    let external_class = non_empty(input.external_class);
    let result = domain::create_inbound_route_with_class(
        &tenant.db,
        &input.name,
        &input.trunk,
        &input.did,
        &input.destination,
        external_class.as_deref(),
    )
    .await;
    let route = match result {
        Ok(route) => route,
        Err(TelephonyError::AlreadyExists) => {
            return Err(duplicate(inbound_exists(tenant, &input.name).await?, "did"));
        }
        Err(error) => return Err(write_error(tenant, error, &input.trunk).await),
    };
    regenerate_and_reload(state).await?;
    Ok(InboundRouteInfo::from(route))
}

pub async fn update_inbound_route(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: InboundRouteChanges,
) -> Result<(), ServiceError> {
    // Come per le rotte in uscita: `NotFound` per la rotta,
    // `ReferenceMissing` per i riferimenti.
    if !inbound_exists(tenant, name).await? {
        return Err(ServiceError::NotFound);
    }
    check_inbound(&changes.did, &changes.destination)?;
    let result = domain::update_inbound_route(
        &tenant.db,
        name,
        &changes.trunk,
        &changes.did,
        &changes.destination,
    )
    .await;
    let updated = match result {
        Ok(updated) => updated,
        Err(TelephonyError::AlreadyExists) => return Err(duplicate(false, "did")),
        Err(error) => return Err(write_error(tenant, error, &changes.trunk).await),
    };
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Modifica la rotta e la sua classe per le uscite esterne in una sola
/// scrittura: se è rifiutata, classe e rotta restano quelle di prima.
pub async fn update_inbound_route_with_class(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: InboundRouteChanges,
    external_class: Option<String>,
) -> Result<(), ServiceError> {
    if !inbound_exists(tenant, name).await? {
        return Err(ServiceError::NotFound);
    }
    check_inbound(&changes.did, &changes.destination)?;
    let external_class = non_empty(external_class);
    check_external_class(tenant, external_class.as_deref()).await?;
    let result = domain::update_inbound_route_with_class(
        &tenant.db,
        name,
        &changes.trunk,
        &changes.did,
        &changes.destination,
        external_class.as_deref(),
    )
    .await;
    let updated = match result {
        Ok(updated) => updated,
        Err(TelephonyError::AlreadyExists) => return Err(duplicate(false, "did")),
        Err(error) => return Err(write_error(tenant, error, &changes.trunk).await),
    };
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Modifica parziale (API v1): unisce `patch` alla rotta salvata e passa da
/// [`update_inbound_route_with_class`]: formato, trunk, destinazione,
/// regole e classe per le uscite esterne sono controllati prima dell'unica
/// scrittura, e la rigenerazione è una sola. Restituisce la rotta riletta.
pub async fn patch_inbound(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    patch: InboundRoutePatch,
) -> Result<InboundRouteInfo, ServiceError> {
    let current = get_inbound_route(state, tenant, name).await?;
    let changes = InboundRouteChanges {
        trunk: patch.trunk.unwrap_or(current.trunk),
        did: patch.did.unwrap_or(current.did),
        destination: patch.destination.unwrap_or(current.destination),
    };
    let external_class = patch.external_class.unwrap_or(current.external_class);
    update_inbound_route_with_class(state, tenant, name, changes, external_class).await?;
    get_inbound_route(state, tenant, name).await
}

/// La classe per le uscite esterne `class`, se c'è, esiste: altrimenti
/// `ReferenceMissing` su `external_class` (422). Va chiamata prima della
/// scrittura, così l'errore è della classe e non della destinazione.
pub async fn check_external_class(
    tenant: &TenantContext,
    class: Option<&str>,
) -> Result<(), ServiceError> {
    let Some(class) = class else {
        return Ok(());
    };
    let known = yggdrasil_telephony::class_of_service::find_class_of_service(&tenant.db, class)
        .await
        .map_err(ServiceError::internal)?;
    if known.is_none() {
        return Err(ServiceError::ReferenceMissing {
            field: "external_class",
            message: format!("la classe di servizio '{class}' non esiste"),
        });
    }
    Ok(())
}

/// Nome dell'audio dell'avviso senza spazi ai lati; vuoto: nessun audio (il
/// tenant usa il suo, o il bip).
fn clean_record(mut record: RecordOption) -> RecordOption {
    record.announce_sound = non_empty(record.announce_sound.map(|sound| sound.trim().to_string()));
    record
}

/// Cambia l'opzione «Registra» della rotta in entrata. Le altre impostazioni
/// della rotta restano quelle salvate.
pub async fn set_inbound_record(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    record: RecordOption,
) -> Result<(), ServiceError> {
    let updated = domain::set_inbound_record(&tenant.db, name, &clean_record(record))
        .await
        .map_err(ServiceError::internal)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Cambia l'opzione «Registra» della rotta in uscita. Le altre impostazioni
/// della rotta restano quelle salvate.
pub async fn set_outbound_record(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    record: RecordOption,
) -> Result<(), ServiceError> {
    let updated = domain::set_outbound_record(&tenant.db, name, &clean_record(record))
        .await
        .map_err(ServiceError::internal)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

pub async fn delete_inbound_route(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = domain::delete_inbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Imposta (o toglie, vuota o `None`) la classe per le uscite esterne della
/// rotta in entrata. Toglierla con una destinazione `external` è `Invalid`;
/// una classe inesistente `ReferenceMissing`.
pub async fn set_inbound_external_class(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    external_class: Option<String>,
) -> Result<(), ServiceError> {
    let external_class = non_empty(external_class);
    let updated = domain::set_inbound_external_class(&tenant.db, name, external_class.as_deref())
        .await
        .map_err(|error| match error {
            TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
                field: "external_class",
                message,
            },
            error => ServiceError::from_validation(error, "external_class", false),
        })?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Rotta in uscita da cui una chiamata rinviata fuori è rifiutata: il trunk
/// non accetta numeri non suoi e manca un CallerID di ripiego (Ruling 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RefusedIdentity {
    pub route: String,
    pub trunk: String,
}

/// Le rotte in uscita che rifiutano le chiamate rinviate fuori, per
/// l'avviso del pannello.
pub async fn refused_identities(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<RefusedIdentity>, ServiceError> {
    let routes = domain::list_outbound_routes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    let trunks = yggdrasil_telephony::trunk::list_trunks(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(
        yggdrasil_telephony::config_gen::refused_external_identities(&routes, &trunks)
            .into_iter()
            .map(|(route, trunk)| RefusedIdentity { route, trunk })
            .collect(),
    )
}

async fn inbound_exists(tenant: &TenantContext, name: &str) -> Result<bool, ServiceError> {
    Ok(domain::find_inbound_route(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some())
}

// --- Regole delle rotte ---

/// Errore di scrittura delle regole: formato e numero di regole sono
/// `Invalid`, un riferimento inesistente (orario, destinazione, classe,
/// interno, trunk) `ReferenceMissing`, tutti sul campo `rules` (422).
fn rules_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "rules",
            message,
        },
        error => ServiceError::from_validation(error, "rules", false),
    }
}

/// Esito di un riordino delle regole fallito: un elenco che non è una
/// permutazione esatta delle regole salvate è `Invalid` (422, con il
/// messaggio del dominio); regole cambiate fra la lettura e la scrittura,
/// per esempio da un riordino concorrente, `Modified` (409, da rileggere).
fn reorder_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::Modified => ServiceError::Modified,
        error => ServiceError::from_validation(error, "rules", false),
    }
}

/// Sostituisce le regole della rotta in entrata (l'ultima scrittura vince);
/// la destinazione «altrimenti» non cambia.
pub async fn set_inbound_rules(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    rules: &[InboundRule],
) -> Result<(), ServiceError> {
    // Prima l'esistenza: una rotta inesistente è 404 anche con regole non
    // valide.
    if !inbound_exists(tenant, name).await? {
        return Err(ServiceError::NotFound);
    }
    let updated = domain::set_inbound_rules(&tenant.db, name, rules)
        .await
        .map_err(rules_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Riordina le regole della rotta in entrata: `rules` contiene esattamente
/// le regole salvate in un altro ordine. La scrittura è condizionata alle
/// regole lette dal dominio: due riordini concorrenti non si mescolano mai,
/// quello che arriva dopo l'altro riceve `Modified`.
pub async fn reorder_inbound_rules(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    rules: &[InboundRule],
) -> Result<(), ServiceError> {
    let reordered = domain::reorder_inbound_rules(&tenant.db, name, rules)
        .await
        .map_err(reorder_error)?;
    if !reordered {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Sostituisce le regole della rotta in uscita (l'ultima scrittura vince);
/// il gruppo «altrimenti» non cambia.
pub async fn set_outbound_rules(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    rules: &[OutboundRule],
) -> Result<(), ServiceError> {
    if !outbound_exists(tenant, name).await? {
        return Err(ServiceError::NotFound);
    }
    let updated = domain::set_outbound_rules(&tenant.db, name, rules)
        .await
        .map_err(rules_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Sostituisce il gruppo «altrimenti» intero della rotta in uscita (trunk
/// e strategia; l'ultima scrittura vince). Gruppo vuoto, con più di 20
/// trunk o con un trunk ripetuto: `Invalid`; trunk inesistente:
/// `ReferenceMissing`; entrambi sul campo `fallback` (422).
///
/// Lo stesso dato lo scrive anche [`update_outbound_route`] con `trunk`:
/// lì sostituisce solo il primo trunk del gruppo appena letto
/// ([`TrunkGroup::with_first`]: gli altri e la strategia restano, un
/// doppione del nuovo primo è tolto). Le due scritture non si mescolano
/// dentro un documento, ma fra due scritture concorrenti vince l'ultima.
pub async fn set_outbound_fallback(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    fallback: &TrunkGroup,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: una rotta inesistente è 404 anche con un gruppo
    // non valido.
    if !outbound_exists(tenant, name).await? {
        return Err(ServiceError::NotFound);
    }
    let updated = domain::set_outbound_fallback(&tenant.db, name, fallback)
        .await
        .map_err(|error| match error {
            TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
                field: "fallback",
                message,
            },
            error => ServiceError::from_validation(error, "fallback", false),
        })?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Riordina le regole della rotta in uscita, come
/// [`reorder_inbound_rules`].
pub async fn reorder_outbound_rules(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    rules: &[OutboundRule],
) -> Result<(), ServiceError> {
    let reordered = domain::reorder_outbound_rules(&tenant.db, name, rules)
        .await
        .map_err(reorder_error)?;
    if !reordered {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un riordino in conflitto (nessuna priorità libera, o una priorità
    /// presa nel frattempo) è un conflitto da ricaricare, non un errore
    /// interno.
    #[test]
    fn a_conflicting_move_asks_to_reload() {
        assert_eq!(
            move_error(TelephonyError::Conflict(
                "nessuna priorità libera".to_string()
            )),
            ServiceError::Modified
        );
        assert_eq!(
            move_error(TelephonyError::AlreadyExists),
            ServiceError::Modified
        );
        assert_eq!(
            move_error(TelephonyError::NotFound("x".to_string())),
            ServiceError::NotFound
        );
    }

    /// Un riordino delle regole superato da un altro è da rileggere (409);
    /// un elenco che non è una permutazione è un valore non valido (422).
    #[test]
    fn a_stale_rule_reorder_asks_to_reload() {
        assert_eq!(
            reorder_error(TelephonyError::Modified),
            ServiceError::Modified
        );
        assert_eq!(
            reorder_error(TelephonyError::InvalidValue(
                domain::NOT_A_PERMUTATION.to_string()
            )),
            ServiceError::Invalid {
                field: "rules",
                message: domain::NOT_A_PERMUTATION.to_string()
            }
        );
    }
}
