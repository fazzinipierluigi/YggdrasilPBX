//! Risoluzione periodica degli host dei trunk: gli IP risolti sono zone
//! implicite fidate, e un cambio rigenera l'ACL SIP.

use super::rebuild_snapshot;
use crate::services::ServiceError;
use crate::tenant::AppState;
use mongodb::bson::DateTime;
use std::net::IpAddr;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::config_gen::{
    ResolvedHosts, approved_trunk_hosts, known_trunk_hosts, resolve_trunk_hosts,
};
use yggdrasil_telephony::security::{BanRule, active_bans, canonical_ip, lift_ban};

/// Ogni quanto si risolvono di nuovo gli host.
pub const INTERVAL: Duration = Duration::from_secs(600);

/// Applica una risoluzione: se gli IP o i nomi non risolti sono cambiati
/// aggiorna lo stato osservato, toglie i blocchi automatici attivi sugli IP
/// risolti e ricostruisce l'istantanea. Con `regenerate` chiede anche la
/// rigenerazione dell'ACL (se gli IP, o i blocchi tolti, la cambiano).
/// `true` se qualcosa è cambiato.
pub async fn refresh_trunk_ips(
    state: &AppState,
    resolved: ResolvedHosts,
    regenerate: bool,
) -> Result<bool, ServiceError> {
    let ips: Vec<IpAddr> = resolved.ips.iter().map(|ip| canonical_ip(*ip)).collect();
    let mut unresolved = resolved.unresolved;
    unresolved.sort();
    let current = state.security.runtime();
    let ips_changed = current.trunk_ips != ips;
    if !ips_changed && current.unresolved_trunks == unresolved {
        return Ok(false);
    }
    let mut lifted = 0;
    if !ips.is_empty() {
        let control = state.mongo.control();
        let now = DateTime::now();
        let active = active_bans(&control, now)
            .await
            .map_err(ServiceError::internal)?;
        for ban in active.iter().filter(|ban| ban.rule != BanRule::Manual) {
            let Ok(ip) = ban.ip.parse::<IpAddr>() else {
                continue;
            };
            if ips.contains(&canonical_ip(ip))
                && lift_ban(&control, ban.id, now)
                    .await
                    .map_err(ServiceError::internal)?
                    .is_some()
            {
                lifted += 1;
                tracing::info!("blocco automatico tolto: {} è un host di trunk", ban.ip);
            }
        }
    }
    // Lo stato osservato cambia solo dopo le query riuscite: se
    // l'istantanea non si ricostruisce lo si rimette com'era, e il giro dopo
    // ritrova la differenza e riprova.
    state.security.update_runtime(|runtime| {
        runtime.trunk_ips = ips.clone();
        runtime.unresolved_trunks = unresolved.clone();
    });
    if regenerate && (ips_changed || lifted > 0) {
        state.security.acl_refresh.request();
    }
    if let Err(error) = rebuild_snapshot(state).await {
        state.security.update_runtime(|runtime| {
            runtime.trunk_ips = current.trunk_ips.clone();
            runtime.unresolved_trunks = current.unresolved_trunks.clone();
        });
        return Err(error);
    }
    Ok(true)
}

/// Risolve una volta gli host dei trunk e ne ricorda gli IP, prima della
/// prima generazione: la generazione non fa DNS e usa questi. Un errore si
/// scrive nel log; gli host restano allora fuori fino al primo giro di
/// [`run_trunk_dns`].
pub async fn prime_trunk_hosts(state: &AppState) {
    match approved_trunk_hosts(&state.mongo).await {
        Ok(hosts) => {
            resolve_trunk_hosts(&hosts).await;
        }
        Err(error) => tracing::warn!("host dei trunk non leggibili all'avvio: {error}"),
    }
}

/// Prima di una generazione dovuta a un trunk approvato, modificato, rifiutato
/// o cancellato (gli IP dei trunk usciti lasciano le zone implicite): se un
/// host è un nome che non si conosce ancora, lo risolve subito (fuori da
/// `GENERATE_LOCK`, che la generazione prende dopo), così la cache e lo stato
/// osservato hanno già i suoi IP e un trunk nuovo con «solo fidate» non
/// aspetta il giro dei 10 minuti. Un errore è un `warn`: la generazione segue
/// comunque, con gli IP già noti.
pub async fn resolve_before_generation(state: &AppState) {
    let hosts = match approved_trunk_hosts(&state.mongo).await {
        Ok(hosts) => hosts,
        Err(error) => {
            tracing::warn!("host dei trunk non leggibili: {error}");
            return;
        }
    };
    let known = known_trunk_hosts(&hosts);
    let resolved = if known.unresolved.is_empty() {
        known
    } else {
        resolve_trunk_hosts(&hosts).await
    };
    // La rigenerazione la fa il chiamante, subito dopo.
    if let Err(error) = refresh_trunk_ips(state, resolved, false).await {
        tracing::warn!("aggiornamento degli IP dei trunk fallito: {error:?}");
    }
}

/// Ogni 10 minuti (e subito alla partenza) risolve gli host dei trunk
/// approvati. La risoluzione sta fuori dal lock della generazione.
pub async fn run_trunk_dns(state: AppState, cancel: CancellationToken) {
    let mut first = true;
    loop {
        match approved_trunk_hosts(&state.mongo).await {
            Ok(hosts) => {
                let resolved = resolve_trunk_hosts(&hosts).await;
                // Alla partenza la generazione ha appena usato gli stessi IP.
                if let Err(error) = refresh_trunk_ips(&state, resolved, !first).await {
                    tracing::warn!("aggiornamento degli IP dei trunk fallito: {error:?}");
                }
                first = false;
            }
            Err(error) => tracing::warn!("host dei trunk non leggibili: {error}"),
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(INTERVAL) => {}
        }
    }
}
