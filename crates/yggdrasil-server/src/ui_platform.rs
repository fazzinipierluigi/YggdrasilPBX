//! Backend delle server function della pagina della piattaforma "Trunk IP"
//! (`yggdrasil_ui::server::platform_trunks`): sessione di piattaforma, poi
//! lo strato di servizio [`crate::services::platform_trunks`].
//!
//! Le operazioni passano host e porta mostrati dalla pagina (`*_as_seen`):
//! un trunk che il tenant ha cambiato nel frattempo di regola non viene
//! toccato e la pagina dice "Il trunk è stato modificato dal tenant". Solo
//! l'approvazione è condizionata nel database (host, porta e modo nel
//! filtro dell'aggiornamento); un rifiuto o una revoca in corsa con una
//! modifica del tenant lo lascia rifiutato, che è la direzione sicura (il
//! tenant chiede di nuovo l'approvazione). I trunk che occupano l'host
//! (tenant e nome) sono mostrati solo qui.

use crate::services::ServiceError;
use crate::services::platform_trunks::{self as service, PlatformIpTrunk, Seen};
use crate::ui_manage::{Entity, app_state, fail, redirect_to, rejected_field, require_platform};
use yggdrasil_telephony::trunk::{TrunkApproval, TrunkSnapshot};
use yggdrasil_ui::server::{
    INVALID_PORT, IpApproval, ManageFuture, PlatformTrunkRow, PlatformTrunkTarget,
};

fn approval_to_ui(approval: TrunkApproval) -> IpApproval {
    match approval {
        TrunkApproval::Pending => IpApproval::Pending,
        TrunkApproval::Approved => IpApproval::Approved,
        TrunkApproval::Rejected => IpApproval::Rejected,
    }
}

/// Porta dal campo nascosto del modulo.
fn port_of(target: &PlatformTrunkTarget) -> Result<u16, yggdrasil_ui::server::ManageError> {
    target
        .port
        .trim()
        .parse::<u16>()
        .map_err(|_| rejected_field("port", INVALID_PORT))
}

/// Testo vuoto: nessun motivo.
fn reason_of(reason: String) -> Option<String> {
    (!reason.trim().is_empty()).then_some(reason)
}

/// Dopo l'operazione la pagina si ricarica con l'avviso dell'esito. Tenant
/// e nome sono quelli di un trunk appena trovato dallo strato di servizio:
/// sicuri nell'URL (la pagina li mostra comunque solo se validi).
fn back_to_list(outcome: &str, target: &PlatformTrunkTarget) {
    redirect_to(&format!(
        "/platform/admin/trunks?esito={outcome}&tenant={}&trunk={}",
        target.tenant, target.name
    ));
}

fn row(snapshot: &TrunkSnapshot, trunk: PlatformIpTrunk) -> Result<PlatformTrunkRow, ServiceError> {
    let holders = if trunk.approval == TrunkApproval::Approved {
        Vec::new()
    } else {
        service::approval_conflicts_in(snapshot, &trunk.tenant, &trunk.name, &trunk.host)?
            .into_iter()
            .map(|holder| format!("{}/{}", holder.tenant, holder.name))
            .collect()
    };
    Ok(PlatformTrunkRow {
        tenant: trunk.tenant,
        name: trunk.name,
        display_name: trunk.display_name,
        host: trunk.host,
        port: trunk.port,
        approval: approval_to_ui(trunk.approval),
        reason: trunk.reason,
        created_unix: trunk.created_at,
        holders,
    })
}

pub fn platform_ip_trunks() -> ManageFuture<Vec<PlatformTrunkRow>> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        // Una sola lettura dei trunk di tutti i tenant: elenco e conflitti
        // d'host di ogni trunk in attesa vengono dalla stessa istantanea.
        let snapshot = service::trunks_snapshot(&state)
            .await
            .map_err(|error| fail(error, Entity::PlatformTrunk))?;
        service::ip_trunks_of(&snapshot)
            .into_iter()
            .map(|trunk| row(&snapshot, trunk).map_err(|error| fail(error, Entity::PlatformTrunk)))
            .collect()
    })
}

pub fn platform_trunk_approve(target: PlatformTrunkTarget) -> ManageFuture<()> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let port = port_of(&target)?;
        let seen = Seen {
            host: &target.host,
            port,
        };
        service::approve_as_seen(&state, &target.tenant, &target.name, seen)
            .await
            .map_err(|error| fail(error, Entity::PlatformTrunk))?;
        back_to_list("approvato", &target);
        Ok(())
    })
}

pub fn platform_trunk_reject(target: PlatformTrunkTarget, reason: String) -> ManageFuture<()> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let port = port_of(&target)?;
        let seen = Seen {
            host: &target.host,
            port,
        };
        service::reject_as_seen(
            &state,
            &target.tenant,
            &target.name,
            seen,
            reason_of(reason),
        )
        .await
        .map_err(|error| fail(error, Entity::PlatformTrunk))?;
        back_to_list("rifiutato", &target);
        Ok(())
    })
}

pub fn platform_trunk_revoke(target: PlatformTrunkTarget, reason: String) -> ManageFuture<()> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let port = port_of(&target)?;
        let seen = Seen {
            host: &target.host,
            port,
        };
        service::revoke_as_seen(
            &state,
            &target.tenant,
            &target.name,
            seen,
            reason_of(reason),
        )
        .await
        .map_err(|error| fail(error, Entity::PlatformTrunk))?;
        back_to_list("revocato", &target);
        Ok(())
    })
}
