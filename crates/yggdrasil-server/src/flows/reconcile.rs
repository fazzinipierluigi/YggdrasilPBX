//! Riconciliazione dei flussi (attuatori e instradamenti dinamici) con
//! Asterisk (spec degli attuatori §7.3, §14; spec del pezzo 3 §10), a ogni
//! connessione del WebSocket, come `call_services::reconcile`:
//!
//! - un canale legato a una sessione ma sparito da Asterisk: la sessione
//!   riceve l'`End` perso durante la caduta;
//! - un canale fermo in `Stasis(yggdrasil-heimdall,…)` senza sessione (server
//!   riavviato a metà sequenza): `TIMEOUT(absolute)=0` e `continue` verso
//!   `err` del suo context;
//! - le esecuzioni `running` senza sessione in questo processo diventano
//!   `interrupted`, in ogni tenant.
//!
//! All'avvio del server l'ultimo passo gira anche da solo, prima del primo
//! evento ([`interrupt_until_done`]).

use super::session::leave_in_place;
use super::{FlowsContext, Sessions};
use crate::call_services::ServicesAri;
use crate::calls_common::retry_with_backoff;
use mongodb::bson::oid::ObjectId;
use std::collections::HashSet;
use std::time::Duration;
use yggdrasil_ari::{AriChannel, StasisEvent};
use yggdrasil_db::TenantSlug;
use yggdrasil_heimdall::runs::{FlowFilter, FlowKind, interrupt_running, interrupt_to_fallback};
use yggdrasil_telephony::config_gen_actuators::FLOWS_APP;
use yggdrasil_telephony::dynamic_route::find_dynamic_route;

/// Quanto ha fatto una riconciliazione.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Canali spariti durante la caduta, segnalati alle loro sessioni.
    pub ended: usize,
    /// Canali dell'applicazione senza sessione mandati a `err`.
    pub orphans: usize,
    /// Esecuzioni segnate `interrupted`.
    pub interrupted: u64,
}

/// Attesa prima di toccare un canale dell'applicazione senza sessione: lo
/// `Start` di un canale appena entrato può essere ancora in coda.
const ORPHAN_GRACE: Duration = Duration::from_millis(500);

/// Canale fermo in `Stasis(yggdrasil-heimdall,…)`.
fn in_flows_app(channel: &AriChannel) -> bool {
    channel.dialplan.as_ref().is_some_and(|dialplan| {
        dialplan.app_name.eq_ignore_ascii_case("Stasis")
            && dialplan.app_data.split(',').next() == Some(FLOWS_APP)
    })
}

/// Riconcilia (vedi il commento del modulo). L'errore (ARI o MongoDB) è un
/// testo nostro; chi chiama riprova. Tutti i passi sono ripetibili.
pub async fn reconcile(
    context: &FlowsContext,
    ari: &dyn ServicesAri,
    sessions: &Sessions,
) -> Result<ReconcileReport, String> {
    let mut report = ReconcileReport::default();
    let before = sessions.channels();
    let channels = ari
        .channels()
        .await
        .map_err(|error| format!("canali non letti: {}", error.without_url()))?;
    let live: HashSet<&str> = channels.iter().map(|channel| channel.id.as_str()).collect();
    for channel in before {
        if !live.contains(channel.as_str()) {
            sessions.send(
                &channel,
                StasisEvent::End {
                    channel: channel.clone(),
                },
            );
            sessions.unbind(&channel);
            report.ended += 1;
        }
    }

    let orphans: Vec<&AriChannel> = channels
        .iter()
        .filter(|channel| in_flows_app(channel) && !sessions.is_live(&channel.id))
        .collect();
    if !orphans.is_empty() {
        tokio::time::sleep(ORPHAN_GRACE).await;
    }
    for channel in orphans {
        if sessions.is_live(&channel.id) {
            continue;
        }
        // Il canale è nell'exten `s` del context del suo flusso: `err` sta
        // nello stesso context (controllato con `DIALPLAN_EXISTS`); per un
        // instradamento è il ripiego.
        let context_name = channel
            .dialplan
            .as_ref()
            .map(|dialplan| dialplan.context.as_str());
        if leave_in_place(ari, &channel.id, context_name).await {
            record_route_fallback(context, channel).await;
        }
        report.orphans += 1;
    }

    report.interrupted = interrupt_all(context).await?;
    Ok(report)
}

/// L'orfano di un instradamento dinamico (`Stasis(yggdrasil-heimdall,route,
/// {slug},{id})`) è arrivato a `err`: la sua esecuzione `running` diventa
/// `interrupted` con `fallback: true` e il ripiego dell'instradamento (spec
/// del pezzo 3, §10.3). Gli altri orfani li chiude [`interrupt_all`] senza
/// ripiego. Un errore si registra e basta: il canale è già al ripiego.
async fn record_route_fallback(context: &FlowsContext, channel: &AriChannel) {
    let Some(dialplan) = channel.dialplan.as_ref() else {
        return;
    };
    let args: Vec<&str> = dialplan.app_data.split(',').skip(1).collect();
    let [arg, slug, id] = args.as_slice() else {
        return;
    };
    if FlowKind::from_stasis_arg(arg) != Some(FlowKind::DynamicRoute) {
        return;
    }
    let (Ok(slug), Ok(id)) = (TenantSlug::parse(slug), ObjectId::parse_str(id)) else {
        return;
    };
    let db = context.mongo.tenant(&slug);
    let route = match find_dynamic_route(&db, &id).await {
        Ok(Some(route)) => route,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("flussi: instradamento dinamico dell'orfano non letto: {error}");
            return;
        }
    };
    let flow = FlowFilter {
        kind: FlowKind::DynamicRoute.as_str(),
        id,
    };
    if let Err(error) = interrupt_to_fallback(&db, flow, &channel.id, &route.fallback).await {
        tracing::warn!(
            tenant = slug.as_str(),
            "flussi: ripiego dell'orfano non registrato: {error}"
        );
    }
}

/// In ogni tenant le esecuzioni `running` che nessuna sessione di questo
/// processo tiene diventano `interrupted`. Ogni tenant va avanti anche se un
/// altro fallisce; l'esito è un errore se almeno uno è fallito.
pub async fn interrupt_all(context: &FlowsContext) -> Result<u64, String> {
    let slugs = yggdrasil_db::list_tenant_slugs(&context.mongo)
        .await
        .map_err(|error| format!("tenant non letti: {error}"))?;
    // Prima l'istante, poi l'istantanea: una sessione nata dopo
    // l'istantanea ha `started_at` dopo il taglio e non si tocca.
    let cutoff = mongodb::bson::DateTime::now();
    let keep = context.live().snapshot();
    let mut total = 0;
    let mut failed = false;
    for slug in slugs {
        let Ok(slug) = TenantSlug::parse(&slug) else {
            continue;
        };
        match interrupt_running(&context.mongo.tenant(&slug), &keep, cutoff).await {
            Ok(count) => total += count,
            Err(error) => {
                tracing::warn!(
                    "flussi: esecuzioni interrotte del tenant {} non segnate: {error}",
                    slug.as_str()
                );
                failed = true;
            }
        }
    }
    if failed {
        return Err("registro delle esecuzioni non aggiornato in tutti i tenant".to_string());
    }
    Ok(total)
}

/// All'avvio: [`interrupt_all`] finché non riesce.
pub async fn interrupt_until_done(context: FlowsContext) {
    let live_context = &context;
    let count = retry_with_backoff(
        Duration::from_secs(1),
        Duration::from_secs(30),
        || async move {
            match interrupt_all(live_context).await {
                Ok(count) => Some(count),
                Err(error) => {
                    tracing::warn!("flussi: {error}; nuovo tentativo");
                    None
                }
            }
        },
    )
    .await;
    if count > 0 {
        tracing::info!(
            count,
            "flussi: esecuzioni di un avvio precedente interrotte"
        );
    }
}
