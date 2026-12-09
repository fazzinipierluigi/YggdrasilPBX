//! Task che collegano gli eventi ARI al bus degli eventi.
//!
//! [`fan_out`] è la diramazione: ogni evento in ingresso va, nello stesso
//! ordine, a ogni uscita (la prima è il registro chiamate, che lo riceve per
//! primo). Le uscite sono canali senza limite: una fonte lenta (gli eventi in
//! tempo reale con le loro letture del database) non rallenta le altre.
//!
//! [`run_call_events`] fa girare l'inseguitore delle chiamate, risolve i
//! segnali uno alla volta (al più [`RESOLVE_TIMEOUT`] ciascuno: oltre,
//! l'evento si perde con un `error!`), li pubblica e tiene aggiornata
//! l'istantanea delle chiamate aperte. `Connected`/`Disconnected` dicono al
//! bus se ARI è raggiungibile.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tracing::error;
use yggdrasil_ari::CallEvent;
use yggdrasil_db::{MongoContext, list_tenant_slugs};

use super::bus::EventBus;
use super::calls::{CallSignal, CallTracker, SignalKind};
use super::resolve::{ResolvedCall, resolve};

/// Tempo massimo per risolvere un evento.
pub const RESOLVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Manda ogni evento a tutte le uscite, nell'ordine, finché l'ingresso non
/// si chiude o `shutdown` non si completa; allo spegnimento inoltra anche
/// gli eventi già in coda. Un'uscita chiusa non ferma le altre.
pub async fn fan_out(
    mut events: UnboundedReceiver<CallEvent>,
    outputs: Vec<UnboundedSender<CallEvent>>,
    shutdown: impl Future<Output = ()>,
) {
    let send = |event: CallEvent| {
        if let Some((last, rest)) = outputs.split_last() {
            for output in rest {
                let _ = output.send(event.clone());
            }
            let _ = last.send(event);
        }
    };
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => {
                while let Ok(event) = events.try_recv() {
                    send(event);
                }
                break;
            }
            received = events.recv() => {
                let Some(event) = received else { break };
                send(event);
            }
        }
    }
}

/// Eventi del ciclo di vita delle chiamate: inseguitore, risoluzione con
/// MongoDB, pubblicazione sul bus.
pub async fn run_call_events(
    mongo: Arc<MongoContext>,
    bus: EventBus,
    events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    let resolver = move |signal: CallSignal| {
        let mongo = mongo.clone();
        async move {
            let linkedid = signal.call.linkedid.clone();
            let Ok(slugs) = list_tenant_slugs(&mongo).await else {
                error!(
                    linkedid,
                    "eventi delle chiamate: elenco dei tenant non letto, evento perso"
                );
                return None;
            };
            resolve(&mongo, &slugs, signal).await
        }
    };
    run_call_events_with(bus, events, shutdown, resolver, RESOLVE_TIMEOUT).await;
}

/// Come [`run_call_events`], con la risoluzione e il suo tempo massimo come
/// parametri (per le prove).
pub async fn run_call_events_with<R, F>(
    bus: EventBus,
    mut events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
    resolver: R,
    timeout: Duration,
) where
    R: Fn(CallSignal) -> F,
    F: Future<Output = Option<ResolvedCall>>,
{
    let mut tracker = CallTracker::default();
    // Chiamate nell'istantanea: `linkedid` → tenant.
    let mut open: HashMap<String, String> = HashMap::new();
    tokio::pin!(shutdown);
    loop {
        let event = tokio::select! {
            () = &mut shutdown => break,
            received = events.recv() => match received {
                Some(event) => event,
                None => break,
            },
        };
        let process = handle(&bus, &mut tracker, &mut open, event, &resolver, timeout);
        tokio::select! {
            () = &mut shutdown => break,
            () = process => {}
        }
    }
}

async fn handle<R, F>(
    bus: &EventBus,
    tracker: &mut CallTracker,
    open: &mut HashMap<String, String>,
    event: CallEvent,
    resolver: &R,
    timeout: Duration,
) where
    R: Fn(CallSignal) -> F,
    F: Future<Output = Option<ResolvedCall>>,
{
    let available = match &event {
        CallEvent::Connected { .. } => Some(true),
        CallEvent::Disconnected => Some(false),
        CallEvent::Event { .. } => None,
    };
    let signals = tracker.apply(event);
    if let Some(available) = available {
        bus.set_available(available);
    }
    // Consultazioni unite a un'altra chiamata: escono dall'istantanea.
    for key in tracker.take_merged() {
        if let Some(tenant) = open.remove(&key) {
            bus.remove_open_call(&tenant, &key);
        }
    }
    for signal in signals {
        let linkedid = signal.call.linkedid.clone();
        let ended = signal.kind == SignalKind::Ended;
        match tokio::time::timeout(timeout, resolver(signal)).await {
            Ok(Some(resolved)) => {
                bus.publish(resolved.event);
                if resolved.ended {
                    open.remove(&resolved.call_id);
                    bus.remove_open_call(&resolved.tenant, &resolved.call_id);
                } else {
                    open.insert(resolved.call_id.clone(), resolved.tenant.clone());
                    bus.set_open_call(
                        &resolved.tenant,
                        &resolved.call_id,
                        resolved.open_full,
                        resolved.open_masked,
                    );
                }
                continue;
            }
            Ok(None) => {}
            Err(_) => error!(
                linkedid,
                "eventi delle chiamate: risoluzione oltre il tempo massimo, evento perso"
            ),
        }
        // Evento perso: una chiamata conclusa esce comunque dall'istantanea.
        if ended && let Some(tenant) = open.remove(&linkedid) {
            bus.remove_open_call(&tenant, &linkedid);
        }
    }
}
