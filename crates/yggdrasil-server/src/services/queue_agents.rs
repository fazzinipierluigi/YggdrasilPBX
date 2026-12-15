//! Operatori delle code: entrata, uscita e pausa dal pannello, dalla REST e
//! dalla TUI attraverso il context di controllo `ygg-queue`, stato dal vivo,
//! e allineamento periodico fra Asterisk e la copia in MongoDB.
//!
//! **Chi decide.** Lo stato è di Asterisk (membri persistenti e AstDB);
//! MongoDB ne tiene una copia per il ripristino. La chiave
//! `ygg/{slug}/qpause/{coda}/{interno}` è scritta a ogni entrata e uscita
//! (`*45` e `ygg-queue`): se c'è, Asterisk conosce quell'operatore e la copia
//! lo segue; solo se manca (prima installazione, ripristino) la copia rimette
//! l'operatore in coda. Così chi è uscito dal telefono non rientra mai da
//! solo.

use super::ServiceError;
use super::astdb::{AstDb, AstDbError, QueueOp};
use crate::tenant::{AppState, TenantContext};
use mongodb::Database;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use utoipa::ToSchema;
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_telephony::queue::{self as domain, Queue, QueueAgentCopy};

/// Ogni quanto AstDB si ricopia in MongoDB (cambi fatti dal telefono).
pub const STATE_SYNC_PERIOD: Duration = Duration::from_secs(30);

/// Stati del telefono che vogliono dire «al telefono» (nomi di
/// `EXTENSION_STATE`).
const IN_CALL_STATES: [&str; 6] = [
    "INUSE",
    "BUSY",
    "ONHOLD",
    "RINGING",
    "RINGINUSE",
    "HOLDINUSE",
];

/// Un operatore della coda, fisso o autorizzato, come appare dal vivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AgentLive {
    pub extension: String,
    pub logged_in: bool,
    pub paused: bool,
    pub in_call: bool,
    pub static_member: bool,
}

/// Stato dal vivo della coda: operatori e chiamate in attesa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct QueueLive {
    pub agents: Vec<AgentLive>,
    pub waiting: u32,
}

fn unavailable() -> ServiceError {
    ServiceError::Unavailable {
        message: "Asterisk non raggiungibile".to_string(),
    }
}

fn astdb_error(error: AstDbError) -> ServiceError {
    tracing::warn!("controllo delle code non riuscito: {error}");
    unavailable()
}

fn backend(state: &AppState) -> Result<&dyn AstDb, ServiceError> {
    state.hotdesk.backend.as_deref().ok_or_else(unavailable)
}

async fn find_queue(tenant: &TenantContext, number: &str) -> Result<Queue, ServiceError> {
    domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

fn invalid_agent(message: String) -> ServiceError {
    ServiceError::Invalid {
        field: "extension",
        message,
    }
}

/// Lo stato della coda: prima i fissi, poi gli autorizzati, poi chi è in
/// coda senza essere più in configurazione.
pub async fn live(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<QueueLive, ServiceError> {
    let queue = find_queue(tenant, number).await?;
    let read = backend(state)?
        .queue_read(tenant.slug.as_str(), number)
        .await
        .map_err(astdb_error)?;
    let by_extension: BTreeMap<&str, _> = read
        .members
        .iter()
        .map(|member| (member.extension.as_str(), member))
        .collect();
    let mut seen = BTreeSet::new();
    let mut agents = Vec::new();
    let configured = queue.members.iter().chain(&queue.dynamic_agents);
    let others = read.members.iter().map(|member| &member.extension);
    for extension in configured.chain(others) {
        if !seen.insert(extension.as_str()) {
            continue;
        }
        let member = by_extension.get(extension.as_str());
        agents.push(AgentLive {
            extension: extension.clone(),
            logged_in: member.is_some(),
            paused: member.is_some_and(|member| member.paused),
            in_call: member.is_some_and(|member| IN_CALL_STATES.contains(&member.state.as_str())),
            static_member: queue.members.contains(extension),
        });
    }
    Ok(QueueLive {
        agents,
        waiting: read.waiting,
    })
}

/// Fa entrare un operatore autorizzato. Già dentro: nessun cambiamento.
pub async fn login(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    extension: &str,
) -> Result<(), ServiceError> {
    let queue = find_queue(tenant, number).await?;
    if !queue.dynamic_agents.iter().any(|agent| agent == extension) {
        return Err(invalid_agent(format!(
            "l'interno {extension} non è autorizzato a entrare nella coda {number}"
        )));
    }
    let result = backend(state)?
        .queue_op(QueueOp::Add, tenant.slug.as_str(), number, extension)
        .await
        .map_err(astdb_error)?;
    match result.as_str() {
        "ADDED" => save_copy(tenant, number, extension, false).await,
        "MEMBERALREADY" => Ok(()),
        other => Err(rejected(other)),
    }
}

/// Fa uscire un operatore. Un operatore fisso non esce: va tolto dalla
/// configurazione della coda.
pub async fn logout(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    extension: &str,
) -> Result<(), ServiceError> {
    let queue = find_queue(tenant, number).await?;
    if queue.members.iter().any(|member| member == extension) {
        return Err(invalid_agent(format!(
            "l'interno {extension} è un operatore fisso della coda {number}"
        )));
    }
    let result = backend(state)?
        .queue_op(QueueOp::Remove, tenant.slug.as_str(), number, extension)
        .await
        .map_err(astdb_error)?;
    match result.as_str() {
        "REMOVED" | "NOTINQUEUE" => remove_copy(tenant, number, extension).await,
        other => Err(rejected(other)),
    }
}

pub async fn pause(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    extension: &str,
) -> Result<(), ServiceError> {
    set_paused(state, tenant, number, extension, true).await
}

pub async fn resume(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    extension: &str,
) -> Result<(), ServiceError> {
    set_paused(state, tenant, number, extension, false).await
}

async fn set_paused(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    extension: &str,
    paused: bool,
) -> Result<(), ServiceError> {
    let queue = find_queue(tenant, number).await?;
    let fixed = queue.members.iter().any(|member| member == extension);
    if !fixed && !queue.dynamic_agents.iter().any(|agent| agent == extension) {
        return Err(invalid_agent(format!(
            "l'interno {extension} non è un operatore della coda {number}"
        )));
    }
    let op = if paused {
        QueueOp::Pause
    } else {
        QueueOp::Resume
    };
    let result = backend(state)?
        .queue_op(op, tenant.slug.as_str(), number, extension)
        .await
        .map_err(astdb_error)?;
    match result.as_str() {
        "PAUSED" | "UNPAUSED" if fixed => Ok(()),
        "PAUSED" | "UNPAUSED" => save_copy(tenant, number, extension, paused).await,
        "NOTFOUND" => Err(invalid_agent(format!(
            "l'interno {extension} non è entrato nella coda {number}"
        ))),
        other => Err(rejected(other)),
    }
}

/// Esito inatteso di Asterisk (per esempio la coda non ancora caricata).
fn rejected(result: &str) -> ServiceError {
    tracing::warn!("azione sulla coda rifiutata da Asterisk: {result}");
    unavailable()
}

async fn save_copy(
    tenant: &TenantContext,
    queue: &str,
    extension: &str,
    paused: bool,
) -> Result<(), ServiceError> {
    domain::save_queue_agent_copy(
        &tenant.db,
        &QueueAgentCopy {
            queue: queue.to_string(),
            extension: extension.to_string(),
            paused,
        },
    )
    .await
    .map_err(ServiceError::internal)
}

async fn remove_copy(
    tenant: &TenantContext,
    queue: &str,
    extension: &str,
) -> Result<(), ServiceError> {
    domain::remove_queue_agent_copy(&tenant.db, queue, extension)
        .await
        .map(|_| ())
        .map_err(ServiceError::internal)
}

/// Dopo una modifica della coda: chi non è più autorizzato né fisso esce
/// subito, altrimenti resterebbe in coda senza `*45` per uscire. Se Asterisk
/// non risponde lo fa il prossimo allineamento ([`sync_tenant`]).
pub(crate) async fn remove_revoked(
    state: &AppState,
    tenant: &TenantContext,
    before: &Queue,
    after: &Queue,
) {
    let revoked = before
        .dynamic_agents
        .iter()
        .filter(|agent| !after.dynamic_agents.contains(agent) && !after.members.contains(agent));
    for agent in revoked {
        if let Some(astdb) = state.hotdesk.backend.as_deref()
            && let Err(error) = astdb
                .queue_op(QueueOp::Remove, tenant.slug.as_str(), &after.number, agent)
                .await
        {
            tracing::warn!(
                "tenant {}: operatore {agent} non tolto dalla coda {}: {error}",
                tenant.slug.as_str(),
                after.number
            );
        }
        if let Err(error) = remove_copy(tenant, &after.number, agent).await {
            tracing::warn!("copia dell'operatore {agent} non tolta: {error:?}");
        }
    }
}

/// Dopo la cancellazione di un interno: esce subito dalle code in cui era
/// autorizzato. Se Asterisk non risponde lo fa il prossimo allineamento.
pub(crate) async fn remove_deleted(
    state: &AppState,
    tenant: &TenantContext,
    extension: &str,
    queues: &[String],
) {
    let Some(astdb) = state.hotdesk.backend.as_deref() else {
        return;
    };
    for queue in queues {
        if let Err(error) = astdb
            .queue_op(QueueOp::Remove, tenant.slug.as_str(), queue, extension)
            .await
        {
            tracing::warn!(
                "tenant {}: interno cancellato {extension} non tolto dalla coda {queue}: {error}",
                tenant.slug.as_str()
            );
        }
    }
}

/// Errore di un allineamento: Asterisk o MongoDB.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Asterisk(#[from] AstDbError),
    #[error(transparent)]
    Domain(#[from] yggdrasil_telephony::TelephonyError),
}

/// Allinea una coda (vedi la nota del modulo). Una coda che Asterisk non ha
/// caricato non si tocca: il suo elenco vuoto non dice nulla.
async fn sync_queue(
    db: &Database,
    slug: &str,
    astdb: &dyn AstDb,
    queue: &Queue,
    copies: &[&QueueAgentCopy],
) -> Result<(), SyncError> {
    let number = queue.number.as_str();
    let read = astdb.queue_read(slug, number).await?;
    if !read.exists {
        return Ok(());
    }
    let pause_family = yggdrasil_telephony::astdb::family_qpause(slug, number);
    let known: BTreeSet<String> = astdb
        .tree(&pause_family)
        .await?
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    let in_config = |extension: &str| {
        queue.members.iter().any(|member| member == extension)
            || queue.dynamic_agents.iter().any(|agent| agent == extension)
    };

    let mut live = BTreeSet::new();
    for member in &read.members {
        let extension = member.extension.as_str();
        if !in_config(extension) {
            // Un `Remove` fallito non ferma il resto della coda: ci riprova
            // il prossimo giro.
            if let Err(error) = astdb
                .queue_op(QueueOp::Remove, slug, number, extension)
                .await
            {
                tracing::warn!(
                    "tenant {slug}: operatore {extension} non tolto dalla coda {number}: {error}"
                );
            }
            domain::remove_queue_agent_copy(db, number, extension).await?;
            continue;
        }
        live.insert(extension);
        if queue.members.iter().any(|fixed| fixed == extension) {
            continue;
        }
        let stored = copies.iter().find(|copy| copy.extension == extension);
        if stored.is_none_or(|copy| copy.paused != member.paused) {
            domain::save_queue_agent_copy(
                db,
                &QueueAgentCopy {
                    queue: number.to_string(),
                    extension: extension.to_string(),
                    paused: member.paused,
                },
            )
            .await?;
        }
    }

    for copy in copies {
        let extension = copy.extension.as_str();
        if live.contains(extension) {
            continue;
        }
        let authorized = queue.dynamic_agents.iter().any(|agent| agent == extension);
        if !authorized || known.contains(extension) {
            // Asterisk lo conosce e non è in coda: è uscito.
            domain::remove_queue_agent_copy(db, number, extension).await?;
            continue;
        }
        astdb
            .queue_op(QueueOp::Add, slug, number, extension)
            .await?;
        if copy.paused {
            astdb
                .queue_op(QueueOp::Pause, slug, number, extension)
                .await?;
        }
    }

    // Pausa di chi non è più in configurazione (un fisso tolto): non deve
    // valere se un giorno torna.
    for key in &known {
        if !in_config(key) {
            astdb.del(&pause_family, key).await?;
        }
    }
    Ok(())
}

/// Toglie da Asterisk lo stato di una coda cancellata, perché una coda nuova
/// con lo stesso numero non lo erediti: gli operatori dinamici (con
/// `persistentmembers` tornerebbero dentro) e le pause. Con Asterisk
/// irraggiungibile resta quello che non si è potuto togliere, con un `warn`.
pub(crate) async fn forget_queue(astdb: &dyn AstDb, slug: &str, queue: &Queue) {
    let number = queue.number.as_str();
    match astdb.queue_read(slug, number).await {
        Ok(read) if read.exists => {
            for member in &read.members {
                let extension = member.extension.as_str();
                if queue.members.iter().any(|fixed| fixed == extension) {
                    continue;
                }
                if let Err(error) = astdb
                    .queue_op(QueueOp::Remove, slug, number, extension)
                    .await
                {
                    tracing::warn!(
                        "tenant {slug}: operatore {extension} non tolto dalla coda {number}: {error}"
                    );
                }
            }
        }
        Ok(_) => {}
        Err(error) => tracing::warn!("tenant {slug}: coda {number} non letta: {error}"),
    }
    // Dopo i `Remove`, che scrivono la chiave della pausa.
    let family = yggdrasil_telephony::astdb::family_qpause(slug, number);
    match astdb.tree(&family).await {
        Ok(keys) => {
            for (key, _) in keys {
                if let Err(error) = astdb.del(&family, &key).await {
                    tracing::warn!("tenant {slug}: pausa {number}/{key} non tolta: {error}");
                }
            }
        }
        Err(error) => tracing::warn!("tenant {slug}: pause della coda {number} non lette: {error}"),
    }
}

/// Allinea follow-me, filtri segretaria e operatori del tenant fra AstDB e la copia in MongoDB:
/// semina AstDB dove la chiave manca, altrimenti la copia segue AstDB.
pub async fn sync_tenant(db: &Database, slug: &str, astdb: &dyn AstDb) -> Result<(), SyncError> {
    // Un follow-me che fallisce non ferma le code: l'errore si riporta alla fine.
    let mut first_error = super::follow_me::sync_tenant(db, slug, astdb).await.err();
    if let Some(error) = &first_error {
        tracing::warn!("tenant {slug}: follow-me non allineati: {error}");
    }
    // Come il follow-me: un filtro che fallisce non ferma le code.
    if let Err(error) = super::secretary::sync_tenant(db, slug, astdb).await {
        tracing::warn!("tenant {slug}: filtri segretaria non allineati: {error}");
        first_error.get_or_insert(error);
    }
    let copies = domain::list_queue_agent_copies(db).await?;
    for queue in domain::list_queues(db).await? {
        let own: Vec<&QueueAgentCopy> = copies
            .iter()
            .filter(|copy| copy.queue == queue.number)
            .collect();
        // Una coda che fallisce non ferma le altre.
        if let Err(error) = sync_queue(db, slug, astdb, &queue, &own).await {
            tracing::warn!(
                "tenant {slug}: coda {} non allineata: {error}",
                queue.number
            );
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Allinea tutti i tenant attivi.
async fn sync_all(mongo: &MongoContext, astdb: &dyn AstDb) {
    let tenants = match yggdrasil_db::list_active_tenants(mongo).await {
        Ok(tenants) => tenants,
        Err(error) => {
            tracing::warn!("allineamento di code e follow-me: tenant non letti: {error}");
            return;
        }
    };
    for tenant in tenants {
        let Ok(slug) = TenantSlug::parse(&tenant.slug) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        if let Err(error) = sync_tenant(&db, slug.as_str(), astdb).await {
            // Con Asterisk fermo succede a ogni giro: non è un errore.
            tracing::debug!("tenant {}: allineamento rimandato: {error}", slug.as_str());
        }
    }
}

/// Allinea a ogni richiesta (`HotDesk::state_sync`: connessione ad ARI e
/// generazione) e ogni [`STATE_SYNC_PERIOD`], fino a `shutdown`. Un solo
/// giro alla volta: le richieste ravvicinate si fondono.
pub async fn run_state_sync(
    mongo: Arc<MongoContext>,
    hotdesk: super::astdb::HotDesk,
    shutdown: impl std::future::Future<Output = ()>,
) {
    let Some(astdb) = hotdesk.backend.clone() else {
        return;
    };
    let mut periodic = tokio::time::interval(STATE_SYNC_PERIOD);
    periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => return,
            () = hotdesk.state_sync.notified() => {}
            _ = periodic.tick() => {}
        }
        tokio::select! {
            () = &mut shutdown => return,
            () = sync_all(&mongo, astdb.as_ref()) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IN_CALL_STATES;

    /// I nomi sono quelli di `EXTENSION_STATE` di Asterisk.
    #[test]
    fn ringing_and_held_phones_count_as_in_call() {
        for state in [
            "INUSE",
            "BUSY",
            "ONHOLD",
            "RINGING",
            "RINGINUSE",
            "HOLDINUSE",
        ] {
            assert!(IN_CALL_STATES.contains(&state), "{state}");
        }
        for state in ["NOT_INUSE", "UNAVAILABLE", "INVALID", "UNKNOWN", "RING"] {
            assert!(!IN_CALL_STATES.contains(&state), "{state}");
        }
    }
}
