//! Riconciliazione dei servizi di chiamata con Asterisk, a ogni connessione
//! del WebSocket dell'applicazione (spec §2). Alla riapertura Asterisk non
//! ripete gli `StasisStart` (prova d): lo stato si legge con `GET /channels`
//! e `GET /bridges` e si confronta con i record di `parked_calls` e con le
//! sessioni in memoria.
//!
//! - Un canale legato a una sessione ma sparito da Asterisk: la sessione
//!   riceve un `End` (perso durante la caduta) e fa la sua uscita.
//! - Chiamata parcheggiata (o slot prenotato) con il canale vivo: resta, il
//!   limite assoluto di Asterisk è rinnovato e, senza sessione, ne riparte una
//!   con la scadenza del record (già passata: subito l'uscita di timeout).
//!   Con il canale sparito il record si toglie.
//! - Conversazione ripresa: con il bridge ancora vivo e almeno due canali è
//!   **lasciata intatta** (un `Local` dopo un REFER è una parte valida) e, se
//!   serve, adottata da una sessione nuova; altrimenti si chiude e lo slot si
//!   libera.
//! - Canale dell'applicazione (`Stasis(yggdrasil-services,…)`) senza sessione
//!   né record: al ramo di riserva del suo servizio ([`super::to_fallback`]).
//! - All'avvio (`startup`) gli stati BLF di tutti gli slot sono riscritti:
//!   `INUSE` solo per gli slot con un record rimasto.

use super::parking::{Target, conversation, parked, renew_limit, reserved, set_blf};
use super::{ServicesAri, ServicesContext, Session, SessionEvent, Sessions, internal, to_fallback};
use crate::services::ServiceError;
use mongodb::bson::DateTime;
use std::collections::HashSet;
use std::sync::Arc;
use yggdrasil_ari::StasisEvent;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::config_gen::SERVICES_APP;
use yggdrasil_telephony::parking::{ParkState, list_lots, list_parked, release_slot};

/// Quanto ha fatto una riconciliazione.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Canali spariti durante la caduta, segnalati alle loro sessioni.
    pub ended: usize,
    /// Parcheggi ritrovati con la scadenza ancora da raggiungere.
    pub resumed: usize,
    /// Parcheggi ritrovati già scaduti: all'uscita di timeout.
    pub expired: usize,
    /// Conversazioni riprese lasciate intatte.
    pub connected: usize,
    /// Record tolti (canale o bridge spariti).
    pub removed: usize,
    /// Canali dell'applicazione senza sessione mandati alla riserva.
    pub fallback: usize,
}

/// Canale fermo in `Stasis(yggdrasil-services,…)`.
fn in_services_app(channel: &yggdrasil_ari::AriChannel) -> bool {
    channel.dialplan.as_ref().is_some_and(|dialplan| {
        dialplan.app_name.eq_ignore_ascii_case("Stasis")
            && dialplan.app_data.split(',').next() == Some(SERVICES_APP)
    })
}

/// Riconcilia (vedi il commento del modulo). `Unavailable` se Asterisk non
/// risponde, `Internal` se MongoDB non risponde: nulla è stato tolto.
pub async fn reconcile(
    context: &ServicesContext,
    ari: &Arc<dyn ServicesAri>,
    sessions: &Sessions,
    startup: bool,
) -> Result<ReconcileReport, ServiceError> {
    let unavailable = |error: yggdrasil_ari::AriError| ServiceError::Unavailable {
        message: error.to_string(),
    };
    let channels = ari.channels().await.map_err(unavailable)?;
    let bridges = ari.bridges().await.map_err(unavailable)?;
    let live: HashSet<&str> = channels.iter().map(|channel| channel.id.as_str()).collect();
    let mut report = ReconcileReport::default();

    for channel in sessions.channels() {
        if !live.contains(channel.as_str()) {
            sessions.send(
                &channel,
                SessionEvent::Stasis(StasisEvent::End {
                    channel: channel.clone(),
                }),
            );
            sessions.unbind(&channel);
            report.ended += 1;
        }
    }

    let slugs = yggdrasil_db::list_tenant_slugs(&context.mongo)
        .await
        .map_err(internal)?;
    for slug in slugs {
        let Ok(slug) = TenantSlug::parse(&slug) else {
            continue;
        };
        let db = context.mongo.tenant(&slug);
        let lots = list_lots(&db).await.map_err(internal)?;
        let calls = list_parked(&db, None).await.map_err(internal)?;
        let mut kept: HashSet<(String, u32)> = HashSet::new();
        for call in calls {
            let Some(lot) = lots.iter().find(|lot| lot.name == call.lot).cloned() else {
                // Lotto sparito (scritto a mano): nessuna uscita del lotto.
                if release_slot(&db, &call.lot, call.slot, &call.channel)
                    .await
                    .map_err(internal)?
                {
                    report.removed += 1;
                }
                if live.contains(call.channel.as_str()) && sessions.get(&call.channel).is_none() {
                    to_fallback(ari.as_ref(), &call.channel).await;
                }
                continue;
            };
            let target = Target {
                slug: slug.clone(),
                db: db.clone(),
                lot,
            };
            let open = |channel: &str| {
                Session::open(channel, ari.clone(), context.clone(), sessions.clone())
            };
            match call.state {
                ParkState::Reserved | ParkState::Parked => {
                    if !live.contains(call.channel.as_str()) {
                        if release_slot(&db, &call.lot, call.slot, &call.channel)
                            .await
                            .map_err(internal)?
                        {
                            set_blf(ari.as_ref(), &slug, call.slot, false).await;
                            report.removed += 1;
                        }
                        continue;
                    }
                    kept.insert((call.lot.clone(), call.slot));
                    if call.state == ParkState::Reserved {
                        if sessions.get(&call.channel).is_none() {
                            let session = open(&call.channel);
                            tokio::spawn(reserved(session, target, call.slot, None));
                        }
                        report.resumed += 1;
                        continue;
                    }
                    if call.deadline <= DateTime::now() {
                        report.expired += 1;
                    } else {
                        report.resumed += 1;
                        renew_limit(ari.as_ref(), &call).await;
                    }
                    if sessions.get(&call.channel).is_none() {
                        let session = open(&call.channel);
                        tokio::spawn(parked(
                            session,
                            target,
                            call.slot,
                            call.channel.clone(),
                            call.deadline,
                        ));
                    }
                }
                ParkState::Connected => {
                    let bridge = call
                        .bridge
                        .as_deref()
                        .and_then(|id| bridges.iter().find(|bridge| bridge.id == id));
                    let parties: Vec<String> = bridge
                        .map(|bridge| {
                            bridge
                                .channels
                                .iter()
                                .filter(|channel| live.contains(channel.as_str()))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some(bridge) = bridge
                        && parties.len() >= 2
                    {
                        kept.insert((call.lot.clone(), call.slot));
                        report.connected += 1;
                        if parties.iter().all(|party| sessions.get(party).is_none()) {
                            let session = open(&parties[0]);
                            for party in &parties[1..] {
                                session.bind(party);
                            }
                            tokio::spawn(conversation(
                                session,
                                target,
                                call.slot,
                                bridge.id.clone(),
                                parties,
                                call.channel.clone(),
                            ));
                        }
                        continue;
                    }
                    // Conversazione finita durante la caduta.
                    for party in &parties {
                        let _ = ari.hangup(party).await;
                    }
                    if let Some(id) = &call.bridge {
                        let _ = ari.destroy_bridge(id).await;
                    }
                    if release_slot(&db, &call.lot, call.slot, &call.channel)
                        .await
                        .map_err(internal)?
                    {
                        set_blf(ari.as_ref(), &slug, call.slot, false).await;
                        report.removed += 1;
                    }
                }
            }
        }
        if startup {
            for lot in &lots {
                if lot.slot_count == 0 {
                    continue;
                }
                for slot in lot.slots() {
                    let in_use = kept.contains(&(lot.name.clone(), slot));
                    set_blf(ari.as_ref(), &slug, slot, in_use).await;
                }
            }
        }
    }

    for channel in &channels {
        if in_services_app(channel) && sessions.get(&channel.id).is_none() {
            to_fallback(ari.as_ref(), &channel.id).await;
            report.fallback += 1;
        }
    }
    Ok(report)
}
