//! Riconciliazione di `yggdrasil-calls` a ogni `Connected` (spec §8.4),
//! dopo `GET /channels` e `GET /bridges`. Tocca solo ciò che nessuna
//! sessione viva possiede (le sessioni vive rileggono da sole i loro
//! canali):
//! - bridge `ygg-call-*` vuoto (o solo con canali spariti): distrutto;
//! - bridge `ygg-call-*` con un canale solo: si chiudono il canale e il
//!   bridge. Eccezione: se il canale è chi chiama ancora senza risposta
//!   (la gamba è uscita prima di rispondere mentre il server era giù), si
//!   distrugge il bridge e lo si tratta come chi aspetta un esito (§6.4:
//!   «completa chi aspetta un esito»);
//! - chi chiama in `yggdrasil-calls` (`dial`) senza bridge e senza gamba:
//!   con un esito in `SHARED(YGG_SC_RESULT)` lo si applica come al passo 10
//!   del §6.2, altrimenti `continue` senza `YGG_SC_HANDLED` (ripiego);
//! - bridge con due canali vivi: si ricostruisce la sessione `Talking` e la
//!   si registra nel [`CallRegistry`].

use super::runner::{LINKEDID_VAR, continue_caller, describe, result_var, status};
use super::session::{
    CallSession, DIAL_ARG, DIALSTATUS_VAR, LEG_ARG, bridge_id, leg_id, parse_result,
};
use super::{CallHandle, CallRegistry, CallSessions};
use crate::call_services::ServicesAri;
use std::collections::{HashMap, HashSet};
use yggdrasil_ari::{AriChannel, AriError};
use yggdrasil_telephony::config_gen::{CALLS_APP, DIAL_CAUSE_VAR, SC_HANDLED_VAR};

/// Cosa ha fatto una riconciliazione.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallsReconcileReport {
    /// Bridge con un canale solo, chiusi con il canale.
    pub lonely_closed: usize,
    /// Bridge vuoti distrutti.
    pub empty_destroyed: usize,
    /// Chi chiama riportato nel dialplan con l'esito della gamba.
    pub results_applied: usize,
    /// Chi chiama riportato nel dialplan senza esito (ripiego).
    pub fallbacks: usize,
    /// Sessioni `Talking` ricostruite.
    pub rebuilt: usize,
}

/// Argomenti di `Stasis()` di un canale in `yggdrasil-calls`: tipo
/// (`dial` o `leg`) e slug.
fn calls_args(channel: &AriChannel) -> Option<(&str, &str)> {
    let dialplan = channel.dialplan.as_ref()?;
    if dialplan.app_name != "Stasis" {
        return None;
    }
    let mut parts = dialplan.app_data.split(',');
    if parts.next()? != CALLS_APP {
        return None;
    }
    let kind = parts.next()?;
    let slug = parts.next()?;
    (parts.next().is_none() && !slug.is_empty()).then_some((kind, slug))
}

/// Slug dal nome della gamba `Local/{uid}@tenant-{slug}-sys_dleg-…`.
fn slug_of_leg_name(name: &str) -> Option<&str> {
    let rest = name.split_once("@tenant-")?.1;
    let slug = &rest[..rest.rfind("-sys_dleg")?];
    (!slug.is_empty()).then_some(slug)
}

/// Riconcilia (vedi il commento del modulo); un errore solo se Asterisk
/// non risponde a `GET /channels` o `GET /bridges`.
pub async fn reconcile(
    ari: &dyn ServicesAri,
    registry: &CallRegistry,
    sessions: &CallSessions,
) -> Result<CallsReconcileReport, AriError> {
    let channels = ari.channels().await?;
    let bridges = ari.bridges().await?;
    let by_id: HashMap<&str, &AriChannel> = channels.iter().map(|c| (c.id.as_str(), c)).collect();
    let prefix = bridge_id("");
    let mut report = CallsReconcileReport::default();
    let mut bridged: HashSet<&str> = HashSet::new();
    for bridge in &bridges {
        let Some(uniqueid) = bridge.id.strip_prefix(prefix.as_str()) else {
            continue;
        };
        bridged.extend(bridge.channels.iter().map(String::as_str));
        if sessions.is_live(&bridge.id) || bridge.channels.iter().any(|c| sessions.is_live(c)) {
            continue;
        }
        let alive: Vec<&AriChannel> = bridge
            .channels
            .iter()
            .filter_map(|c| by_id.get(c.as_str()).copied())
            .collect();
        match alive.as_slice() {
            [] => {
                tracing::info!("chiamate: bridge {} vuoto; distrutto", bridge.id);
                destroy(ari, &bridge.id).await;
                report.empty_destroyed += 1;
            }
            [only]
                if only.id == uniqueid
                    && only.state != "Up"
                    && calls_args(only).is_some_and(|(kind, _)| kind == DIAL_ARG) =>
            {
                tracing::info!(
                    "chiamate: {} solo nel bridge senza risposta; esito della gamba",
                    only.id
                );
                destroy(ari, &bridge.id).await;
                settle(ari, &only.id, &mut report).await;
            }
            [only] => {
                tracing::info!(
                    "chiamate: {} solo nel bridge {}; chiusi",
                    only.id,
                    bridge.id
                );
                if let Err(error) = ari.hangup(&only.id).await {
                    tracing::warn!("chiamate: chiusura di {}: {}", only.id, describe(error));
                }
                destroy(ari, &bridge.id).await;
                report.lonely_closed += 1;
            }
            _ => {
                rebuild(ari, registry, sessions, uniqueid, &alive).await;
                report.rebuilt += 1;
            }
        }
    }
    for channel in &channels {
        if !calls_args(channel).is_some_and(|(kind, _)| kind == DIAL_ARG) {
            continue;
        }
        if bridged.contains(channel.id.as_str())
            || by_id.contains_key(leg_id(&channel.id).as_str())
            || sessions.is_live(&channel.id)
        {
            continue;
        }
        tracing::info!("chiamate: {} in attesa senza sessione", channel.id);
        settle(ari, &channel.id, &mut report).await;
    }
    Ok(report)
}

async fn destroy(ari: &dyn ServicesAri, bridge: &str) {
    match ari.destroy_bridge(bridge).await {
        Err(error) if status(&error) != Some(404) => {
            tracing::warn!("chiamate: distruzione di {bridge}: {}", describe(error));
        }
        _ => {}
    }
}

/// Chi chiama aspetta un esito: lo si applica se c'è, altrimenti ripiego.
async fn settle(ari: &dyn ServicesAri, channel: &str, report: &mut CallsReconcileReport) {
    let raw = ari.get_variable(channel, &result_var()).await;
    let result = raw.ok().flatten().as_deref().and_then(parse_result);
    match result {
        Some((dial_status, cause)) => {
            tracing::info!("chiamate: esito {dial_status} ({cause}) applicato a {channel}");
            for (name, value) in [
                (DIALSTATUS_VAR, dial_status.as_str()),
                (DIAL_CAUSE_VAR, cause.as_str()),
                (SC_HANDLED_VAR, "1"),
            ] {
                if let Err(error) = ari.set_variable(channel, name, value).await {
                    tracing::warn!("chiamate: {name} su {channel}: {}", describe(error));
                }
            }
            report.results_applied += 1;
        }
        None => {
            tracing::info!("chiamate: {channel} senza esito; ripiego");
            report.fallbacks += 1;
        }
    }
    continue_caller(ari, channel).await;
}

/// Bridge con due canali vivi: sessione `Talking` ricostruita.
async fn rebuild(
    ari: &dyn ServicesAri,
    registry: &CallRegistry,
    sessions: &CallSessions,
    uniqueid: &str,
    alive: &[&AriChannel],
) {
    let leg_name = leg_id(uniqueid);
    let Some(caller) = alive
        .iter()
        .find(|c| c.id == uniqueid)
        .or_else(|| alive.iter().find(|c| c.id != leg_name))
    else {
        return;
    };
    let Some(leg) = alive
        .iter()
        .find(|c| c.id == leg_name)
        .or_else(|| alive.iter().find(|c| c.id != caller.id))
    else {
        return;
    };
    let slug = alive
        .iter()
        .find_map(|c| {
            calls_args(c)
                .filter(|(kind, _)| *kind == DIAL_ARG || *kind == LEG_ARG)
                .map(|(_, slug)| slug)
        })
        .or_else(|| slug_of_leg_name(&leg.name))
        .unwrap_or_default()
        .to_string();
    let linkedid = match caller.linkedid() {
        Some(linkedid) => linkedid.to_string(),
        None => ari
            .get_variable(&caller.id, LINKEDID_VAR)
            .await
            .ok()
            .flatten()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| uniqueid.to_string()),
    };
    tracing::info!(
        "chiamate: sessione di {} ricostruita (tenant {slug}, linkedid {linkedid})",
        bridge_id(uniqueid)
    );
    registry.register(CallHandle {
        tenant: slug.clone(),
        linkedid,
        bridge_id: bridge_id(uniqueid),
        caller_channel: caller.id.clone(),
        leg_channel: leg.id.clone(),
        answered: true,
    });
    sessions.resume(CallSession::resumed(&caller.id, uniqueid, &slug, &leg.id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leg_name_slug() {
        assert_eq!(
            slug_of_leg_name("Local/1.2@tenant-acme-100-sys_dleg-00000001;1"),
            Some("acme-100")
        );
        assert_eq!(slug_of_leg_name("PJSIP/acme-100-00000001"), None);
    }
}
