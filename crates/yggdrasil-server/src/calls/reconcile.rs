//! Riconciliazione di `yggdrasil-calls` a ogni `Connected` (spec §8.4),
//! dopo `GET /channels` e `GET /bridges`. Tocca solo ciò che nessuna
//! sessione viva possiede (le sessioni vive rileggono da sole i loro
//! canali):
//! - bridge `ygg-call-*` vuoto (o solo con canali spariti): distrutto;
//! - bridge `ygg-call-*` con un canale solo: si chiudono il canale e il
//!   bridge. Eccezione: se il canale è chi chiama (la gamba è uscita mentre
//!   il server era giù), si distrugge il bridge e lo si tratta come chi
//!   aspetta un esito (§6.4: «completa chi aspetta un esito»), anche se è
//!   già `Up` (risposto dal dialplan prima del `Dial`: DID con annuncio,
//!   IVR);
//! - chi chiama in `yggdrasil-calls` (`dial`) senza bridge e senza gamba:
//!   con un esito in `SHARED(YGG_SC_RESULT)` lo si applica come al passo 10
//!   del §6.2, altrimenti `continue` senza `YGG_SC_HANDLED` (ripiego);
//! - bridge con due canali vivi: si ricostruisce la sessione. Se il `;1`
//!   della gamba (`ygg-leg-{uniqueid}`) è `Up`, o se al suo posto c'è un
//!   canale entrato con un trasferimento, la chiamata era risposta: sessione
//!   `Talking`, registrata nel [`CallRegistry`]. Altrimenti la gamba squilla
//!   ancora: sessione `Ringing`, non registrata, che alla mancata risposta
//!   dà l'esito a chi chiama;
//!   Un `;1` ancora `Down` (creato e mai chiamato) non squilla: si chiudono
//!   gamba e bridge e chi chiama riceve l'esito o il ripiego;
//! - `;1` di una gamba (in Stasis con `leg,{slug}`) fuori da ogni bridge e
//!   senza sessione: chiuso. Mai il `;2` (`ygg-leg-{uid}-2`), che è la
//!   chiamata verso i destinatari.
//!
//! Esito `ANSWER` (la gamba aveva risposto e la conversazione è finita):
//! chi chiama viene chiuso, come fa la sessione `Talking` e come il `Dial()`
//! classico senza `g`; un `continue` richiamerebbe il membro successivo di
//! un ring group o di un filtro in ordine.
//!
//! Prima di ogni `continue` si ricontrolla che nessuna sessione possieda
//! il canale (uno `StasisStart` arrivato durante la riconciliazione).
//!
//! Comandi (spec §11.3 del pezzo 5), prima dei bridge principali:
//! - bridge d'attesa `ygg-hold-{u}` con il suo `ygg-call-{u}` vivo: musica
//!   fermata, i canali tornano nel principale (marcatore `api_resume` con
//!   `party` vuoto: dopo un riavvio nessuno ricorda chi aveva messo in
//!   attesa) e il bridge d'attesa si distrugge;
//! - bridge d'attesa senza il principale: se ne chiudono i canali e lo si
//!   distrugge; lo stesso per un canale che non rientra nel principale;
//! - poi un `ygg-call-*` con più di due canali (consultazione interrotta):
//!   si chiudono le consultazioni `ygg-cns-*` e restano i due lati;
//! - `ygg-cns-*` vale come `ygg-leg-*` (risposta se `Up`; il `;2`, `-2`, non
//!   si chiude mai); un click-to-call che squilla ancora non si ricostruisce
//!   (niente esito da dare al `;1` d'anello): `;1` d'anello, gamba e bridge
//!   si chiudono;
//! - `;1` d'anello `ygg-c2c-*` in Stasis senza bridge e senza sessione: si
//!   chiude (la chiamata verso la destinazione non è mai partita).
//!
//! Le sessioni ricostruite si registrano (`answered` come la gamba) e sono
//! senza attesa e senza consultazione.

use super::runner::{LINKEDID_VAR, continue_caller, describe, marker_vars, status};
use super::session::{
    ANSWER_STATUS, ANSWERED_RESULT, C2C_ARG, C2C_PREFIX, CallSession, ControlState, DIAL_ARG,
    DIALSTATUS_VAR, LEG_ARG, PARTY_VAR, RESULT_VAR, bridge_id, dial_cause, hold_bridge_id, leg_id,
    parse_result,
};
use super::{CallHandle, CallOrigin, CallRegistry, CallSessions};
use crate::call_services::ServicesAri;
use std::collections::{HashMap, HashSet};
use yggdrasil_ari::{AriBridge, AriChannel, AriError};
use yggdrasil_telephony::config_gen::{
    CALLS_APP, DIAL_CAUSE_VAR, MARKER_API_RESUME, SC_HANDLED_VAR, STEP_EVENT,
};
use yggdrasil_telephony::context_names::{self, ContextKind, DIAL_LEG_APP};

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
    /// Sessioni `Talking` ricostruite (chiamate risposte).
    pub rebuilt: usize,
    /// Sessioni `Ringing` ricostruite (gamba che squilla ancora).
    pub rebuilt_ringing: usize,
    /// Gambe fuori da ogni bridge e senza sessione, chiuse.
    pub orphan_legs_closed: usize,
    /// Chi chiama chiuso perché la gamba aveva già risposto (`ANSWER`).
    pub answered_closed: usize,
    /// Gambe mai chiamate (`Down`) chiuse con il loro bridge.
    pub idle_legs_closed: usize,
    /// Canali riportati dal bridge d'attesa nel principale.
    pub held_resumed: usize,
    /// Canali chiusi in un bridge d'attesa senza principale.
    pub hold_orphans_closed: usize,
    /// Consultazioni interrotte chiuse.
    pub consults_closed: usize,
    /// `;1` d'anello senza bridge chiusi, e click-to-call in squillo chiusi.
    pub click_to_calls_closed: usize,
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

/// Slug dal nome della gamba `Local/{uid}@tenant-{slug}-sys_dleg-…`
/// ([`context_names::parse`], anche con il context accorciato).
fn slug_of_leg_name(name: &str) -> Option<&str> {
    let (_, rest) = name.split_once('@')?;
    let (context, _) = rest.rsplit_once('-')?;
    match context_names::parse(context)? {
        ContextKind::App { slug, app, .. } if app == DIAL_LEG_APP => Some(slug),
        _ => None,
    }
}

/// Riconcilia (vedi il commento del modulo); un errore solo se Asterisk
/// non risponde a `GET /channels` o `GET /bridges`.
pub async fn reconcile(
    ari: &dyn ServicesAri,
    registry: &CallRegistry,
    sessions: &CallSessions,
) -> Result<CallsReconcileReport, AriError> {
    let channels = ari.channels().await?;
    let mut bridges = ari.bridges().await?;
    let by_id: HashMap<&str, &AriChannel> = channels.iter().map(|c| (c.id.as_str(), c)).collect();
    let prefix = bridge_id("");
    let mut report = CallsReconcileReport::default();
    let mut bridged: HashSet<String> = HashSet::new();
    let events_app = sessions.shared().events_app.clone();
    settle_holds(
        ari,
        sessions,
        &events_app,
        &by_id,
        &mut bridges,
        &mut bridged,
        &mut report,
    )
    .await;
    for bridge in &bridges {
        let Some(uniqueid) = bridge.id.strip_prefix(prefix.as_str()) else {
            continue;
        };
        bridged.extend(bridge.channels.iter().cloned());
        if sessions.is_live(&bridge.id) || bridge.channels.iter().any(|c| sessions.is_live(c)) {
            continue;
        }
        let mut alive: Vec<&AriChannel> = bridge
            .channels
            .iter()
            .filter_map(|c| by_id.get(c.as_str()).copied())
            .collect();
        if alive.len() > 2 {
            // Consultazione interrotta: si chiude e restano i due lati.
            let consults: Vec<&AriChannel> = alive
                .iter()
                .copied()
                .filter(|c| is_consult(&c.id, uniqueid))
                .collect();
            for consult in consults {
                tracing::info!(
                    "chiamate: consultazione {} interrotta in {}; chiusa",
                    consult.id,
                    bridge.id
                );
                if let Err(error) = ari.hangup(&consult.id).await {
                    tracing::warn!("chiamate: chiusura di {}: {}", consult.id, describe(error));
                }
                report.consults_closed += 1;
                alive.retain(|c| c.id != consult.id);
            }
        }
        match alive.as_slice() {
            [] => {
                tracing::info!("chiamate: bridge {} vuoto; distrutto", bridge.id);
                destroy(ari, &bridge.id).await;
                report.empty_destroyed += 1;
            }
            // Il `;1` d'anello di un click-to-call non aspetta esiti: si
            // chiude come ogni canale rimasto solo.
            [only] if only.id == uniqueid && !uniqueid.starts_with(C2C_PREFIX) => {
                tracing::info!(
                    "chiamate: {} solo nel bridge {}; esito della gamba",
                    only.id,
                    bridge.id
                );
                destroy(ari, &bridge.id).await;
                settle(ari, sessions, &only.id, &mut report).await;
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
            _ => match rebuild(ari, registry, sessions, uniqueid, &alive).await {
                Some(Rebuilt::Talking) => report.rebuilt += 1,
                Some(Rebuilt::Ringing) => report.rebuilt_ringing += 1,
                Some(Rebuilt::IdleLeg(caller)) => {
                    destroy(ari, &bridge.id).await;
                    report.idle_legs_closed += 1;
                    settle(ari, sessions, &caller, &mut report).await;
                }
                Some(Rebuilt::Closed) => {
                    destroy(ari, &bridge.id).await;
                    report.click_to_calls_closed += 1;
                }
                None => {}
            },
        }
    }
    for channel in &channels {
        // `;1` d'anello che ha risposto mentre il server era giù: la
        // chiamata verso la destinazione non è mai partita.
        let ring = calls_args(channel).is_some_and(|(kind, _)| kind == C2C_ARG);
        if !ring
            || channel.id.ends_with("-2")
            || bridged.contains(&channel.id)
            || sessions.is_live(&channel.id)
        {
            continue;
        }
        tracing::info!(
            "chiamate: click-to-call {} senza bridge; chiuso",
            channel.id
        );
        if let Err(error) = ari.hangup(&channel.id).await {
            tracing::warn!("chiamate: chiusura di {}: {}", channel.id, describe(error));
        }
        report.click_to_calls_closed += 1;
    }
    for channel in &channels {
        if !calls_args(channel).is_some_and(|(kind, _)| kind == DIAL_ARG) {
            continue;
        }
        if bridged.contains(&channel.id)
            || by_id.contains_key(leg_id(&channel.id).as_str())
            || sessions.is_live(&channel.id)
        {
            continue;
        }
        tracing::info!("chiamate: {} in attesa senza sessione", channel.id);
        settle(ari, sessions, &channel.id, &mut report).await;
    }
    for channel in &channels {
        // Solo il `;1` in Stasis come gamba: il `;2` (`ygg-leg-{uid}-2`) non
        // sta mai in un bridge né in una sessione ed è la chiamata viva.
        let leg_in_stasis = calls_args(channel).is_some_and(|(kind, _)| kind == LEG_ARG);
        if !leg_in_stasis
            || channel.id.ends_with("-2")
            || bridged.contains(&channel.id)
            || sessions.is_live(&channel.id)
        {
            continue;
        }
        tracing::info!("chiamate: gamba {} fuori dai bridge; chiusa", channel.id);
        if let Err(error) = ari.hangup(&channel.id).await {
            tracing::warn!("chiamate: chiusura di {}: {}", channel.id, describe(error));
        }
        report.orphan_legs_closed += 1;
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
/// Nulla se intanto una sessione ha preso il canale.
async fn settle(
    ari: &dyn ServicesAri,
    sessions: &CallSessions,
    channel: &str,
    report: &mut CallsReconcileReport,
) {
    if sessions.is_live(channel) {
        return;
    }
    let raw = ari.get_variable(channel, RESULT_VAR).await;
    let result = raw.ok().flatten().as_deref().and_then(parse_result);
    match result {
        Some((dial_status, _)) if dial_status == ANSWER_STATUS => {
            tracing::info!("chiamate: {channel} aveva già parlato (ANSWER); chiuso");
            if let Err(error) = ari.hangup(channel).await {
                tracing::warn!("chiamate: chiusura di {channel}: {}", describe(error));
            }
            report.answered_closed += 1;
            return;
        }
        Some((dial_status, cause)) => {
            tracing::info!("chiamate: esito {dial_status} ({cause}) applicato a {channel}");
            let cause = dial_cause(&cause);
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
    if sessions.is_live(channel) {
        tracing::info!("chiamate: {channel} preso da una sessione; nessun continue");
        return;
    }
    continue_caller(ari, channel).await;
}

/// Esito di [`rebuild`].
enum Rebuilt {
    /// Chiamata risposta: sessione `Talking`, registrata.
    Talking,
    /// La gamba squilla ancora: sessione `Ringing`.
    Ringing,
    /// Gamba creata e mai chiamata (`Down`), già chiusa; resta da chiudere
    /// il bridge e da dare l'esito a chi chiama (l'id).
    IdleLeg(String),
    /// Click-to-call non ancora risposto dalla destinazione: `;1` d'anello e
    /// gamba chiusi; resta il bridge.
    Closed,
}

/// `id` è una consultazione (`;1`) della chiamata `uniqueid`.
fn is_consult(id: &str, uniqueid: &str) -> bool {
    id.strip_prefix(&format!("ygg-cns-{uniqueid}-"))
        .is_some_and(|j| !j.is_empty() && j.bytes().all(|b| b.is_ascii_digit()))
}

/// Bridge d'attesa (spec §11.3): i canali tornano nel bridge principale
/// vivo, oppure si chiudono se il principale non c'è; il bridge d'attesa si
/// distrugge. Il bridge principale nella copia di `bridges` riceve i canali
/// riportati, così il passo seguente li conta.
async fn settle_holds(
    ari: &dyn ServicesAri,
    sessions: &CallSessions,
    events_app: &str,
    by_id: &HashMap<&str, &AriChannel>,
    bridges: &mut [AriBridge],
    bridged: &mut HashSet<String>,
    report: &mut CallsReconcileReport,
) {
    let prefix = hold_bridge_id("");
    let holds: Vec<(String, String, Vec<String>)> = bridges
        .iter()
        .filter_map(|bridge| {
            let uniqueid = bridge.id.strip_prefix(prefix.as_str())?;
            Some((
                bridge.id.clone(),
                uniqueid.to_string(),
                bridge.channels.clone(),
            ))
        })
        .collect();
    for (hold, uniqueid, members) in holds {
        bridged.extend(members.iter().cloned());
        let main = bridge_id(&uniqueid);
        if sessions.is_live(&hold)
            || sessions.is_live(&main)
            || members.iter().any(|c| sessions.is_live(c))
        {
            continue;
        }
        let alive: Vec<String> = members
            .into_iter()
            .filter(|c| by_id.contains_key(c.as_str()))
            .collect();
        let main_index = bridges.iter().position(|bridge| bridge.id == main);
        if let Some(index) = main_index
            && !alive.is_empty()
        {
            // V3: la musica si ferma prima che il bridge si svuoti.
            match ari.stop_bridge_moh(&hold).await {
                Err(error) if !matches!(status(&error), Some(404 | 409)) => {
                    tracing::warn!("chiamate: musica di {hold}: {}", describe(error));
                }
                _ => {}
            }
            for channel in alive {
                tracing::info!("chiamate: {channel} torna da {hold} in {main}");
                if let Err(error) = ari.remove_from_bridge(&hold, &channel).await
                    && !matches!(status(&error), Some(404 | 422))
                {
                    tracing::warn!(
                        "chiamate: uscita di {channel} da {hold}: {}",
                        describe(error)
                    );
                }
                if let Err(error) = ari.add_to_bridge(&main, &channel, None, false).await {
                    // Il bridge d'attesa sta per sparire: meglio chiuso che
                    // isolato fuori da ogni bridge.
                    tracing::warn!(
                        "chiamate: ritorno di {channel} in {main}: {}; chiuso",
                        describe(error)
                    );
                    if let Err(error) = ari.hangup(&channel).await {
                        tracing::warn!("chiamate: chiusura di {channel}: {}", describe(error));
                    }
                    report.hold_orphans_closed += 1;
                    continue;
                }
                let variables = marker_vars(MARKER_API_RESUME, &[(PARTY_VAR, String::new())], &[]);
                if let Err(error) = ari
                    .user_event(STEP_EVENT, events_app, &channel, &variables)
                    .await
                {
                    tracing::warn!(
                        "chiamate: marcatore {MARKER_API_RESUME} su {channel}: {}",
                        describe(error)
                    );
                }
                if let Some(bridge) = bridges.get_mut(index) {
                    bridge.channels.push(channel);
                }
                report.held_resumed += 1;
            }
        } else {
            for channel in alive {
                tracing::info!("chiamate: {channel} in {hold} senza {main}; chiuso");
                if let Err(error) = ari.hangup(&channel).await {
                    tracing::warn!("chiamate: chiusura di {channel}: {}", describe(error));
                }
                report.hold_orphans_closed += 1;
            }
        }
        destroy(ari, &hold).await;
    }
}

/// Bridge con due canali vivi: sessione ricostruita, o gamba mai chiamata
/// chiusa; `None` se i canali non bastano.
async fn rebuild(
    ari: &dyn ServicesAri,
    registry: &CallRegistry,
    sessions: &CallSessions,
    uniqueid: &str,
    alive: &[&AriChannel],
) -> Option<Rebuilt> {
    let leg_name = leg_id(uniqueid);
    // Un `;1` del server al posto della gamba: la gamba stessa o una
    // consultazione (che si tratta come la gamba).
    let server_leg = |id: &str| id == leg_name || is_consult(id, uniqueid);
    // Chi chiama: il canale originale, o un canale fuori dal server; dopo
    // un trasferimento fatto da chi chiama (gamba e consultazione, nessun
    // canale fuori dal server) la consultazione, con la gamba di fronte.
    let caller = alive
        .iter()
        .find(|c| c.id == uniqueid)
        .or_else(|| alive.iter().find(|c| !server_leg(&c.id)))
        .or_else(|| alive.iter().find(|c| c.id != leg_name))?;
    let leg = alive
        .iter()
        .find(|c| c.id == leg_name)
        .or_else(|| {
            alive
                .iter()
                .find(|c| c.id != caller.id && server_leg(&c.id))
        })
        .or_else(|| alive.iter().find(|c| c.id != caller.id))?;
    let slug = alive
        .iter()
        .find_map(|c| {
            calls_args(c)
                .filter(|(kind, _)| *kind == DIAL_ARG || *kind == LEG_ARG || *kind == C2C_ARG)
                .map(|(_, slug)| slug)
        })
        .or_else(|| slug_of_leg_name(&leg.name))
        .unwrap_or_default()
        .to_string();
    let click_to_call = uniqueid.starts_with(C2C_PREFIX);
    let linkedid = if click_to_call {
        uniqueid.to_string()
    } else {
        match caller.linkedid() {
            Some(linkedid) => linkedid.to_string(),
            None => ari
                .get_variable(&caller.id, LINKEDID_VAR)
                .await
                .ok()
                .flatten()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| uniqueid.to_string()),
        }
    };
    // Il `;1` del server non `Up` vuol dire squillo in corso; un canale
    // diverso al posto della gamba è entrato con un trasferimento, che
    // avviene solo dopo la risposta.
    let answered = !server_leg(&leg.id) || leg.state == "Up";
    if click_to_call && !answered {
        tracing::info!(
            "chiamate: click-to-call {uniqueid} senza risposta della destinazione; chiuso"
        );
        for channel in [&caller.id, &leg.id] {
            if let Err(error) = ari.hangup(channel).await {
                tracing::warn!("chiamate: chiusura di {channel}: {}", describe(error));
            }
        }
        return Some(Rebuilt::Closed);
    }
    if server_leg(&leg.id) && leg.state == "Down" {
        tracing::info!("chiamate: gamba {} mai chiamata; chiusa", leg.id);
        if let Err(error) = ari.hangup(&leg.id).await {
            tracing::warn!("chiamate: chiusura di {}: {}", leg.id, describe(error));
        }
        return Some(Rebuilt::IdleLeg(caller.id.clone()));
    }
    tracing::info!(
        "chiamate: sessione di {} ricostruita (tenant {slug}, linkedid {linkedid}, risposta {answered})",
        bridge_id(uniqueid)
    );
    let handle = CallHandle {
        tenant: slug.clone(),
        linkedid,
        bridge_id: bridge_id(uniqueid),
        caller_channel: caller.id.clone(),
        leg_channel: leg.id.clone(),
        answered,
        origin: if click_to_call {
            CallOrigin::ClickToCall
        } else {
            CallOrigin::Phone
        },
        state: if answered {
            ControlState::Talking
        } else {
            ControlState::Ringing
        },
        held_by: None,
        consultation: None,
    };
    if !answered {
        // Registrata già in squillo, come la chiamata originale (spec §8).
        registry.register(handle);
        sessions.resume(CallSession::resumed(
            &caller.id, uniqueid, &slug, &leg.id, false,
        ));
        return Some(Rebuilt::Ringing);
    }
    // Come alla risposta (`answered_result`): un esito `ANSWER` per la fine
    // senza esito della gamba. Un errore non cambia nulla. Il `;1` d'anello
    // non ha un dialplan da riprendere, né una consultazione che fa da chi
    // chiama (il trasferito è uscito): non è in un `Dial`.
    if !click_to_call
        && !is_consult(&caller.id, uniqueid)
        && let Err(error) = ari
            .set_variable(&caller.id, RESULT_VAR, ANSWERED_RESULT)
            .await
    {
        tracing::warn!(
            "chiamate: esito ANSWER su {}: {}",
            caller.id,
            describe(error)
        );
    }
    registry.register(handle);
    sessions.resume(CallSession::resumed(
        &caller.id, uniqueid, &slug, &leg.id, true,
    ));
    Some(Rebuilt::Talking)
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
