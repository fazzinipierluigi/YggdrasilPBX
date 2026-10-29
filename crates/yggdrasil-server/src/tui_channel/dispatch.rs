//! Esecuzione di una `Op` con le funzioni dei backend della UI web, nel
//! contesto di Leptos sintetico.
//!
//! Le funzioni `ui_*` leggono lo stato dell'app e i cookie dal contesto di
//! Leptos: qui ogni chiamata ha un `Owner` nuovo con `AppState`, i backend e
//! le `Parts` di una richiesta `POST /tui/<op>` con l'intestazione `Cookie`
//! della sessione (firmata come la manda il browser). Il percorso non è
//! `/api/…`: nessuno stato HTTP viene impostato e le `ResponseOptions`
//! messe nel contesto (per i redirect dopo un'operazione riuscita) vengono
//! scartate. Senza `Host` nessun server SIP proposto nelle credenziali.

use super::session::Auth;
use crate::tenant::AppState;
use crate::ui::STATUS_BACKEND;
use crate::ui_manage::MANAGE_BACKEND;
use axum::http::{HeaderValue, Method, Request, header};
use leptos::prelude::provide_context;
use leptos::reactive::computed::ScopedFuture;
use leptos::reactive::owner::Owner;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_asterisk_supervisor::AsteriskDesired;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::{ACCESS_DENIED, SERVICE_UNAVAILABLE};

/// Nome dell'operazione nel protocollo (`extension_create`…): per il log e
/// per il percorso della richiesta sintetica. Mai gli argomenti.
pub(super) fn op_name(op: &Op) -> String {
    serde_json::to_value(op)
        .ok()
        .and_then(|value| value.get("op").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "op".to_string())
}

/// Operazione della piattaforma (le altre sono del tenant della sessione).
fn platform_op(op: &Op) -> bool {
    matches!(
        op,
        Op::PlatformSystemStatus
            | Op::AsteriskStart
            | Op::AsteriskStop
            | Op::PlatformActiveCalls
            | Op::PlatformDashboardCounts
            | Op::PlatformIpTrunks
            | Op::PlatformTrunkApprove { .. }
            | Op::PlatformTrunkReject { .. }
            | Op::PlatformTrunkRevoke { .. }
    )
}

/// Esegue `op` per la sessione `auth`. Un'operazione della piattaforma con
/// una sessione di tenant, o viceversa, è `ACCESS_DENIED` senza chiamare
/// nulla; il resto dei controlli lo fanno le funzioni della web.
pub(super) async fn call(state: &AppState, auth: &Auth, op: Op) -> Result<Value, ManageError> {
    let tenant = auth.tenant().map(str::to_string);
    if platform_op(&op) == tenant.is_some() {
        return Err(ManageError::general(ACCESS_DENIED));
    }
    let parts = synthetic_parts(&op_name(&op), auth.cookie())?;
    let owner = Owner::new();
    let future = owner.with(|| {
        provide_context(state.clone());
        provide_context(MANAGE_BACKEND);
        provide_context(STATUS_BACKEND);
        provide_context(parts);
        provide_context(leptos_axum::ResponseOptions::default());
        ScopedFuture::new_untracked(run(op, tenant.unwrap_or_default()))
    });
    let result = future.await;
    drop(owner);
    result
}

fn synthetic_parts(
    name: &str,
    cookie: &HeaderValue,
) -> Result<axum::http::request::Parts, ManageError> {
    Request::builder()
        .method(Method::POST)
        .uri(format!("/tui/{name}"))
        .header(header::COOKIE, cookie.clone())
        .body(())
        .map(|request| request.into_parts().0)
        .map_err(|error| {
            tracing::error!("richiesta sintetica del canale locale non costruita: {error}");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
}

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    result.and_then(|value| {
        serde_json::to_value(value).map_err(|_| {
            tracing::error!("risposta del canale locale non serializzabile");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
    })
}

/// Avvio o arresto di Asterisk: sessione di piattaforma (come
/// `require_platform` delle server function), poi il comando al
/// supervisore. Senza supervisore (ricevitore caduto) il valore resta
/// comunque scritto: non è un errore dell'operatore.
async fn asterisk(desired: AsteriskDesired) -> Result<Value, ManageError> {
    crate::ui_manage::require_platform().await?;
    let state = crate::ui_manage::app_state()?;
    state.asterisk_control.send_replace(desired);
    tracing::info!("canale locale della TUI: Asterisk {desired:?} richiesto dall'operatore");
    Ok(Value::Null)
}

/// Stessa funzione della web per ogni `Op`, con il tenant della sessione
/// (`t`) per quelle del tenant.
async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let m = MANAGE_BACKEND;
    let s = STATUS_BACKEND;
    match op {
        Op::TenantSystemStatus => json((s.tenant_system_status)(t).await.map_err(Into::into)),
        Op::PlatformSystemStatus => json((s.platform_system_status)().await.map_err(Into::into)),
        Op::AsteriskStart => asterisk(AsteriskDesired::Running).await,
        Op::AsteriskStop => asterisk(AsteriskDesired::Stopped).await,
        Op::ExtensionsList => json((m.extensions_list)(t).await),
        Op::ExtensionGet { number } => json((m.extension_get)(t, number).await),
        Op::ExtensionBlockers { number } => json((m.extension_blockers)(t, number).await),
        Op::ExtensionCreate { input } => json((m.extension_create)(t, input).await),
        Op::ExtensionUpdate { input } => json((m.extension_update)(t, input).await),
        Op::ExtensionDelete { number } => json((m.extension_delete)(t, number).await),
        Op::ExtensionRegeneratePassword { number } => {
            json((m.extension_regenerate_password)(t, number).await)
        }
        Op::QueuesList => json((m.queues_list)(t).await),
        Op::QueueGet { number } => json((m.queue_get)(t, number).await),
        Op::QueueBlockers { number } => json((m.queue_blockers)(t, number).await),
        Op::QueueMemberOptions => json((m.queue_member_options)(t).await),
        Op::QueueCreate { input } => json((m.queue_create)(t, input).await),
        Op::QueueUpdate { input } => json((m.queue_update)(t, input).await),
        Op::QueueDelete { number } => json((m.queue_delete)(t, number).await),
        Op::TrunksList => json((m.trunks_list)(t).await),
        Op::TrunkGet { name } => json((m.trunk_get)(t, name).await),
        Op::TrunkBlockers { name } => json((m.trunk_blockers)(t, name).await),
        Op::TrunkCreate { input } => json((m.trunk_create)(t, input).await),
        Op::TrunkUpdate { input } => json((m.trunk_update)(t, input).await),
        Op::TrunkDelete { name } => json((m.trunk_delete)(t, name).await),
        Op::TrunkRequestApproval { name } => json((m.trunk_request_approval)(t, name).await),
        Op::OutboundRoutesList => json((m.outbound_routes_list)(t).await),
        Op::OutboundRouteGet { name } => json((m.outbound_route_get)(t, name).await),
        Op::OutboundRouteOptions => json((m.outbound_route_options)(t).await),
        Op::OutboundRouteCreate { input } => json((m.outbound_route_create)(t, input).await),
        Op::OutboundRouteUpdate { input } => json((m.outbound_route_update)(t, input).await),
        Op::OutboundRouteDelete { name } => json((m.outbound_route_delete)(t, name).await),
        Op::OutboundRouteMove { name, direction } => {
            json((m.outbound_route_move)(t, name, direction).await)
        }
        Op::InboundRoutesList => json((m.inbound_routes_list)(t).await),
        Op::InboundRouteGet { name } => json((m.inbound_route_get)(t, name).await),
        Op::InboundRouteOptions => json((m.inbound_route_options)(t).await),
        Op::InboundRouteCreate { input } => json((m.inbound_route_create)(t, input).await),
        Op::InboundRouteUpdate { input } => json((m.inbound_route_update)(t, input).await),
        Op::InboundRouteDelete { name } => json((m.inbound_route_delete)(t, name).await),
        Op::ActiveCallsList => json((m.active_calls_list)(t).await),
        Op::PlatformActiveCalls => json((m.platform_active_calls)().await),
        Op::TenantDashboardCounts => json((m.tenant_dashboard_counts)(t).await),
        Op::PlatformDashboardCounts => json((m.platform_dashboard_counts)().await),
        Op::PlatformIpTrunks => json((m.platform_ip_trunks)().await),
        Op::PlatformTrunkApprove { target } => json((m.platform_trunk_approve)(target).await),
        Op::PlatformTrunkReject { target, reason } => {
            json((m.platform_trunk_reject)(target, reason).await)
        }
        Op::PlatformTrunkRevoke { target, reason } => {
            json((m.platform_trunk_revoke)(target, reason).await)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_the_wire_names() {
        assert_eq!(op_name(&Op::ExtensionsList), "extensions_list");
        assert_eq!(
            op_name(&Op::ExtensionGet { number: "1".into() }),
            "extension_get"
        );
        assert_eq!(op_name(&Op::AsteriskStop), "asterisk_stop");
    }

    #[test]
    fn platform_ops_are_classified() {
        assert!(platform_op(&Op::AsteriskStart));
        assert!(platform_op(&Op::PlatformIpTrunks));
        assert!(!platform_op(&Op::TenantSystemStatus));
        assert!(!platform_op(&Op::ExtensionsList));
    }
}
