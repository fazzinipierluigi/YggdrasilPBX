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
//! - Un record il cui canale è di una sessione viva resta a lei.
//! - Paging in corso: chiuso. La sessione dell'annuncio lo chiude da sé con
//!   [`SessionEvent::Reconnected`]; un bridge di paging ([`PAGE_BRIDGE_PREFIX`])
//!   il cui canale di chi chiama non è di una sessione viva (un `yggdrasil`
//!   precedente) è distrutto, e i suoi canali vanno con gli altri canali
//!   dell'applicazione senza sessione (chi chiama all'occupato, i telefoni
//!   chiusi: non hanno un ramo di riserva). Una sessione apre l'annuncio
//!   legata al canale di chi chiama prima di creare il bridge, quindi un
//!   annuncio che si sta costruendo non si tocca.
//! - Sale di conferenza ([`super::conference::reconcile_tenant`]): bridge e
//!   canali restano; le sessioni di `conference_sessions` con il canale vivo
//!   nel bridge della sala senza sessione in memoria sono riprese, le altre
//!   tolte, e i bridge di sala senza stato in memoria distrutti.
//! - All'avvio (`startup`) gli stati BLF di tutti gli slot sono riscritti:
//!   `INUSE` solo per gli slot con un record rimasto.

use super::conference;
use super::paging::PAGE_BRIDGE_PREFIX;
use super::parking::{Target, conversation, free_blf, parked, renew_limit, reserved, set_blf};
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
    /// Bridge di paging senza sessione distrutti.
    pub pages: usize,
    /// Partecipanti di conferenza ripresi da una sessione nuova.
    pub conference_adopted: usize,
    /// Sessioni di conferenza tolte.
    pub conference_removed: usize,
    /// Bridge di conferenza senza sala distrutti.
    pub conference_bridges: usize,
}

/// Canale fermo in `Stasis(yggdrasil-services,…)`.
fn in_services_app(channel: &yggdrasil_ari::AriChannel) -> bool {
    channel.dialplan.as_ref().is_some_and(|dialplan| {
        dialplan.app_name.eq_ignore_ascii_case("Stasis")
            && dialplan.app_data.split(',').next() == Some(SERVICES_APP)
    })
}

/// Attesa prima di mandare alla riserva un canale dell'applicazione senza
/// sessione: la riconciliazione gira accanto al dispatcher, e lo `Start` di
/// un canale appena entrato può essere ancora in coda.
const FALLBACK_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// Riconcilia (vedi il commento del modulo). Ogni tenant e il passo dei canali
/// senza sessione vanno avanti anche se un altro fallisce; l'esito è un
/// errore se almeno uno è fallito (`Unavailable`: Asterisk non risponde,
/// `Internal`: MongoDB), e il chiamante riprova. Tutti i passi sono
/// ripetibili. Un record il cui canale è di una sessione viva non si tocca:
/// lo gestisce la sessione (per esempio una ripresa che sta creando il
/// bridge).
pub async fn reconcile(
    context: &ServicesContext,
    ari: &Arc<dyn ServicesAri>,
    sessions: &Sessions,
    startup: bool,
) -> Result<ReconcileReport, ServiceError> {
    let unavailable = |error: yggdrasil_ari::AriError| ServiceError::Unavailable {
        message: error.to_string(),
    };
    // Solo le sessioni già aperte prima di `GET /channels` possono avere
    // perso il canale: una aperta dopo (la riconciliazione gira accanto al
    // dispatcher) ha un canale che l'istantanea non contiene ancora.
    let before = sessions.channels();
    let channels = ari.channels().await.map_err(unavailable)?;
    let bridges = ari.bridges().await.map_err(unavailable)?;
    let live: HashSet<&str> = channels.iter().map(|channel| channel.id.as_str()).collect();
    let mut report = ReconcileReport::default();
    let mut failure: Option<ServiceError> = None;

    for channel in before {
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

    match yggdrasil_db::list_tenant_slugs(&context.mongo).await {
        Ok(slugs) => {
            let world = World {
                context,
                ari,
                sessions,
                live: &live,
                bridges: &bridges,
                startup,
            };
            for slug in slugs {
                let Ok(slug) = TenantSlug::parse(&slug) else {
                    continue;
                };
                if let Err(error) = world.tenant(&slug, &mut report).await {
                    tracing::warn!(
                        "servizi di chiamata: tenant {} non riconciliato: {error:?}",
                        slug.as_str()
                    );
                    failure = Some(error);
                }
                match conference::reconcile_tenant(context, ari, sessions, &live, &bridges, &slug)
                    .await
                {
                    Ok(rooms) => {
                        report.conference_adopted += rooms.adopted;
                        report.conference_removed += rooms.removed;
                        report.conference_bridges += rooms.bridges;
                    }
                    Err(error) => {
                        tracing::warn!(
                            "servizi di chiamata: sale del tenant {} non riconciliate: {error:?}",
                            slug.as_str()
                        );
                        failure = Some(error);
                    }
                }
            }
        }
        Err(error) => failure = Some(internal(error)),
    }

    for bridge in &bridges {
        let Some(caller) = bridge.id.strip_prefix(PAGE_BRIDGE_PREFIX) else {
            continue;
        };
        if sessions.get(caller).is_none() {
            match ari.destroy_bridge(&bridge.id).await {
                Ok(()) => report.pages += 1,
                Err(error) => failure = Some(unavailable(error)),
            }
        }
    }

    let orphans: Vec<&str> = channels
        .iter()
        .filter(|channel| in_services_app(channel) && sessions.get(&channel.id).is_none())
        .map(|channel| channel.id.as_str())
        .collect();
    if !orphans.is_empty() {
        tokio::time::sleep(FALLBACK_GRACE).await;
        match ari.channels().await {
            Ok(now) => {
                for channel in orphans {
                    if now.iter().any(|live| live.id == channel) && sessions.get(channel).is_none()
                    {
                        to_fallback(ari.as_ref(), channel).await;
                        report.fallback += 1;
                    }
                }
            }
            Err(error) => failure = Some(unavailable(error)),
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(report),
    }
}

/// Quello che la riconciliazione di un tenant legge e usa.
struct World<'w> {
    context: &'w ServicesContext,
    ari: &'w Arc<dyn ServicesAri>,
    sessions: &'w Sessions,
    live: &'w HashSet<&'w str>,
    bridges: &'w [yggdrasil_ari::AriBridge],
    startup: bool,
}

impl World<'_> {
    fn open(&self, channel: &str) -> Session {
        Session::open(
            channel,
            self.ari.clone(),
            self.context.clone(),
            self.sessions.clone(),
        )
    }

    fn owned(&self, channel: &str) -> bool {
        self.sessions.get(channel).is_some()
    }

    async fn tenant(
        &self,
        slug: &TenantSlug,
        report: &mut ReconcileReport,
    ) -> Result<(), ServiceError> {
        let ari = self.ari.as_ref();
        let db = self.context.mongo.tenant(slug);
        let lots = list_lots(&db).await.map_err(internal)?;
        let calls = list_parked(&db, None).await.map_err(internal)?;
        let mut kept: HashSet<(String, u32)> = HashSet::new();
        let mut failure = None;
        for call in calls {
            let key = (call.lot.clone(), call.slot);
            let live = self.live.contains(call.channel.as_str());
            let Some(lot) = lots.iter().find(|lot| lot.name == call.lot).cloned() else {
                if self.owned(&call.channel) {
                    continue;
                }
                // Lotto sparito (scritto a mano): nessuna uscita del lotto.
                match release_slot(&db, &call.lot, call.slot, &call.channel).await {
                    Ok(true) => report.removed += 1,
                    Ok(false) => {}
                    Err(error) => failure = Some(internal(error)),
                }
                if live {
                    to_fallback(ari, &call.channel).await;
                }
                continue;
            };
            let target = Target {
                slug: slug.clone(),
                db: db.clone(),
                lot,
            };
            match call.state {
                ParkState::Reserved | ParkState::Parked => {
                    let owned = self.owned(&call.channel);
                    if !live && !owned {
                        match release_slot(&db, &call.lot, call.slot, &call.channel).await {
                            Ok(true) => {
                                free_blf(ari, &target, call.slot).await;
                                report.removed += 1;
                            }
                            Ok(false) => {}
                            Err(error) => failure = Some(internal(error)),
                        }
                        continue;
                    }
                    kept.insert(key);
                    if call.state == ParkState::Reserved {
                        if !owned {
                            tokio::spawn(reserved(
                                self.open(&call.channel),
                                target,
                                call.slot,
                                None,
                            ));
                        }
                        report.resumed += 1;
                        continue;
                    }
                    if call.deadline <= DateTime::now() {
                        report.expired += 1;
                    } else {
                        report.resumed += 1;
                        if live {
                            renew_limit(ari, &call.channel, call.deadline).await;
                        }
                    }
                    if !owned {
                        tokio::spawn(parked(
                            self.open(&call.channel),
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
                        .and_then(|id| self.bridges.iter().find(|bridge| bridge.id == id));
                    let parties: Vec<String> = bridge
                        .map(|bridge| {
                            bridge
                                .channels
                                .iter()
                                .filter(|channel| self.live.contains(channel.as_str()))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    // Una sessione viva (anche una ripresa che sta ancora
                    // creando il bridge) possiede la conversazione.
                    if self.owned(&call.channel) || parties.iter().any(|party| self.owned(party)) {
                        kept.insert(key);
                        report.connected += 1;
                        continue;
                    }
                    if let Some(bridge) = bridge
                        && parties.len() >= 2
                    {
                        kept.insert(key);
                        report.connected += 1;
                        let session = self.open(&parties[0]);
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
                        continue;
                    }
                    // Conversazione finita durante la caduta.
                    for party in &parties {
                        let _ = ari.hangup(party).await;
                    }
                    if let Some(id) = &call.bridge {
                        let _ = ari.destroy_bridge(id).await;
                    }
                    match release_slot(&db, &call.lot, call.slot, &call.channel).await {
                        Ok(true) => {
                            free_blf(ari, &target, call.slot).await;
                            report.removed += 1;
                        }
                        Ok(false) => {}
                        Err(error) => failure = Some(internal(error)),
                    }
                }
            }
        }
        if self.startup {
            for lot in &lots {
                if lot.slot_count == 0 {
                    continue;
                }
                for slot in lot.slots() {
                    let in_use = kept.contains(&(lot.name.clone(), slot));
                    set_blf(ari, slug, slot, in_use).await;
                }
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}
