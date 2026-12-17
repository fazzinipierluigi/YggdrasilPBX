//! Riconciliazione degli attuatori con Asterisk (spec §7.3, §14), a ogni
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
use std::collections::HashSet;
use std::time::Duration;
use yggdrasil_ari::{AriChannel, StasisEvent};
use yggdrasil_db::TenantSlug;
use yggdrasil_heimdall::runs::interrupt_running;
use yggdrasil_telephony::config_gen_actuators::{ERR_EXTEN, FLOWS_APP};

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
        // Il canale è nell'exten `s` del context dell'attuatore: `err` sta
        // nello stesso context.
        let context_name = channel
            .dialplan
            .as_ref()
            .map(|dialplan| dialplan.context.as_str())
            .unwrap_or_default();
        if context_name.starts_with("tenant-") {
            reset_and_continue(ari, &channel.id, context_name).await;
        } else {
            leave_in_place(ari, &channel.id).await;
        }
        report.orphans += 1;
    }

    report.interrupted = interrupt_all(context).await?;
    Ok(report)
}

async fn reset_and_continue(ari: &dyn ServicesAri, channel: &str, context: &str) {
    if let Err(error) = ari.set_variable(channel, "TIMEOUT(absolute)", "0").await {
        tracing::debug!(
            "attuatori: rete di sicurezza non azzerata: {}",
            error.without_url()
        );
    }
    if let Err(error) = ari
        .continue_in_dialplan(channel, context, ERR_EXTEN, 1)
        .await
    {
        tracing::warn!(
            "attuatori: canale senza sessione non mandato a err ({}); chiuso",
            error.without_url()
        );
        if let Err(error) = ari.hangup(channel).await {
            tracing::debug!("attuatori: riaggancio: {}", error.without_url());
        }
    }
}

/// In ogni tenant le esecuzioni `running` che nessuna sessione di questo
/// processo tiene diventano `interrupted`. Ogni tenant va avanti anche se un
/// altro fallisce; l'esito è un errore se almeno uno è fallito.
pub async fn interrupt_all(context: &FlowsContext) -> Result<u64, String> {
    let slugs = yggdrasil_db::list_tenant_slugs(&context.mongo)
        .await
        .map_err(|error| format!("tenant non letti: {error}"))?;
    let keep = context.live().snapshot();
    let mut total = 0;
    let mut failed = false;
    for slug in slugs {
        let Ok(slug) = TenantSlug::parse(&slug) else {
            continue;
        };
        match interrupt_running(&context.mongo.tenant(&slug), &keep).await {
            Ok(count) => total += count,
            Err(error) => {
                tracing::warn!(
                    "attuatori: esecuzioni interrotte del tenant {} non segnate: {error}",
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
                    tracing::warn!("attuatori: {error}; nuovo tentativo");
                    None
                }
            }
        },
    )
    .await;
    if count > 0 {
        tracing::info!(
            count,
            "attuatori: esecuzioni di un avvio precedente interrotte"
        );
    }
}
