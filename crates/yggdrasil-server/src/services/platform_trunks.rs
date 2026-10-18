//! Trunk autenticati per IP visti dalla piattaforma: elenco di tutti i
//! tenant, approvazione, rifiuto e revoca. Un trunk `ip` prende le chiamate
//! che arrivano dal suo host, e l'host lo sceglie il tenant: per questo nasce
//! in attesa (e ci torna se il tenant ne cambia host, porta o modo) e solo
//! gli approvati entrano nella configurazione di Asterisk (vedi
//! `yggdrasil_telephony::config_gen`).
//!
//! Il chiamante ha già verificato l'accesso di piattaforma
//! (`PlatformSession`): qui il tenant è un parametro, non quello della
//! richiesta. Ogni cambio rigenera la configurazione e notifica il reload.

use super::trunks::host_holders;
use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::AppState;
use serde::Serialize;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::trunk::{
    HostScope, Trunk, TrunkApproval, TrunkAuthMode, approve_trunk, find_trunk, list_trunks,
    reject_trunk,
};

/// Lunghezza massima (in caratteri) del motivo di un rifiuto.
pub const MAX_REASON_CHARS: usize = 500;

/// Trunk `ip` di un tenant come lo vede la piattaforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformIpTrunk {
    pub tenant: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Un trunk `ip` senza il campo (scritto prima della migrazione v2 di
    /// telefonia) è in attesa.
    pub approval: TrunkApproval,
    /// Motivo del rifiuto, se dato.
    pub reason: Option<String>,
    /// Creazione, in secondi Unix.
    pub created_at: i64,
}

/// Tutti i trunk `ip` della piattaforma (tenant attivi e sospesi), ordinati
/// per tenant e nome. I trunk con registrazione non hanno approvazione e
/// non compaiono.
pub async fn list_ip_trunks(state: &AppState) -> Result<Vec<PlatformIpTrunk>, ServiceError> {
    let slugs = yggdrasil_db::list_tenant_slugs(&state.mongo)
        .await
        .map_err(ServiceError::internal)?;
    let mut result = Vec::new();
    for slug in slugs {
        let parsed = TenantSlug::parse(&slug).map_err(ServiceError::internal)?;
        let trunks = list_trunks(&state.mongo.tenant(&parsed))
            .await
            .map_err(ServiceError::internal)?;
        result.extend(
            trunks
                .into_iter()
                .filter(|trunk| trunk.auth_mode == TrunkAuthMode::Ip)
                .map(|trunk| PlatformIpTrunk {
                    tenant: slug.clone(),
                    name: trunk.name,
                    host: trunk.host,
                    port: trunk.port,
                    approval: trunk.approval.unwrap_or(TrunkApproval::Pending),
                    reason: trunk.rejection_reason,
                    created_at: trunk.created_at.timestamp_millis().div_euclid(1000),
                }),
        );
    }
    result.sort_by(|a, b| (&a.tenant, &a.name).cmp(&(&b.tenant, &b.name)));
    Ok(result)
}

/// Trunk `ip` `name` del tenant `tenant`: `NotFound` se lo slug non è
/// valido, se il trunk non esiste o se è con registrazione.
async fn ip_trunk(
    state: &AppState,
    tenant: &str,
    name: &str,
) -> Result<(TenantSlug, Trunk), ServiceError> {
    let slug = TenantSlug::parse(tenant).map_err(|_| ServiceError::NotFound)?;
    let trunk = find_trunk(&state.mongo.tenant(&slug), name)
        .await
        .map_err(ServiceError::internal)?
        .filter(|trunk| trunk.auth_mode == TrunkAuthMode::Ip)
        .ok_or(ServiceError::NotFound)?;
    Ok((slug, trunk))
}

/// Approva il trunk: 409 `HostHeld`, con i trunk che lo occupano, se un
/// altro trunk vivo della piattaforma (`ip` approvato o con registrazione,
/// di qualunque tenant) usa lo stesso host; quelli in attesa o rifiutati non
/// contano. L'approvazione vale per l'host e la porta controllati: se il
/// tenant li ha cambiati nel frattempo (o ha cancellato il trunk) il trunk
/// resta com'è e la risposta è `Modified` (l'elenco va riletto).
pub async fn approve(state: &AppState, tenant: &str, name: &str) -> Result<(), ServiceError> {
    let (slug, trunk) = ip_trunk(state, tenant, name).await?;
    let by = host_holders(
        state,
        &slug,
        name,
        &trunk.host,
        TrunkAuthMode::Ip,
        HostScope::Approval,
    )
    .await?;
    if !by.is_empty() {
        return Err(ServiceError::HostHeld { by });
    }
    let approved = approve_trunk(&state.mongo.tenant(&slug), name, &trunk.host, trunk.port)
        .await
        .map_err(ServiceError::internal)?;
    if !approved {
        return Err(ServiceError::Modified);
    }
    regenerate_and_reload(state).await
}

/// Rifiuta il trunk (in attesa o già approvato), con un motivo facoltativo:
/// vuoto equivale ad assente, oltre [`MAX_REASON_CHARS`] caratteri è
/// `Invalid` sul campo `reason`.
pub async fn reject(
    state: &AppState,
    tenant: &str,
    name: &str,
    reason: Option<String>,
) -> Result<(), ServiceError> {
    let reason = non_empty(reason.map(|reason| reason.trim().to_string()));
    if let Some(reason) = &reason
        && reason.chars().count() > MAX_REASON_CHARS
    {
        return Err(ServiceError::Invalid {
            field: "reason",
            message: format!("il motivo supera i {MAX_REASON_CHARS} caratteri"),
        });
    }
    let (slug, _) = ip_trunk(state, tenant, name).await?;
    set_rejected(state, &slug, name, reason.as_deref()).await
}

/// Revoca l'approvazione: il trunk torna rifiutato (senza motivo) ed esce
/// dalla configurazione. `Invalid` sul campo `approval` se il trunk non è
/// approvato.
pub async fn revoke(state: &AppState, tenant: &str, name: &str) -> Result<(), ServiceError> {
    let (slug, trunk) = ip_trunk(state, tenant, name).await?;
    if trunk.approval != Some(TrunkApproval::Approved) {
        return Err(ServiceError::Invalid {
            field: "approval",
            message: "il trunk non è approvato".to_string(),
        });
    }
    set_rejected(state, &slug, name, None).await
}

async fn set_rejected(
    state: &AppState,
    slug: &TenantSlug,
    name: &str,
    reason: Option<&str>,
) -> Result<(), ServiceError> {
    let rejected = reject_trunk(&state.mongo.tenant(slug), name, reason)
        .await
        .map_err(ServiceError::internal)?;
    if !rejected {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
