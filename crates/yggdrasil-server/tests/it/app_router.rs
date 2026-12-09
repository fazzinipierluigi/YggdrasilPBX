//! Router completo dell'applicazione ([`yggdrasil_server::app_router`]),
//! come lo serve `yggdrasil`: due router che dichiarano la stessa rotta
//! mandano axum in panic al `merge`, e nessun test di un singolo router lo
//! vede. Qui i contatti personali, lo storico e le chiamate attive della v1
//! (`/api/v1/me/contacts`, `/api/v1/cdr`, `/api/v1/calls/active`), le rotte
//! interne del pannello (`/{t}/me/contacts/export`, `/import`,
//! `/{t}/cdr/export`) e le pagine (`/{t}/admin/me/contacts`) convivono, e la
//! REST di prima non c'è più. Con MongoDB: sotto `flock`.

use crate::common;

use axum::Router;
use axum::http::{Request, StatusCode, header};
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_db::{TenantDocument, TenantStatus};
use yggdrasil_server::{AppState, ClientAddr};

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    }
}

/// Il router come lo serve `run`, che aggiunge lo strato di `ClientAddr`:
/// qui il client è il loopback, sempre ammesso dal firewall.
fn app(state: AppState) -> Router {
    yggdrasil_server::app_router(state).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            request
                .extensions_mut()
                .insert(ClientAddr(std::net::IpAddr::from([127, 0, 0, 1])));
            next.run(request).await
        },
    ))
}

async fn get(app: &Router, uri: &str, accept: &str) -> axum::response::Response {
    let request = Request::builder()
        .uri(uri)
        .header(header::ACCEPT, accept)
        .body(axum::body::Body::empty())
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn full_router_serves_personal_contacts_v1_panel_files_and_pages() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let state = state(&mongo, dir.path()).await;
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let app = app(state);

    // v1 e rotte interne del pannello: senza sessione 401, non la pagina.
    for uri in [
        "/api/v1/me/contacts",
        "/api/v1/me/contacts/abc",
        "/api/v1/contacts",
        "/api/v1/cdr",
        "/api/v1/cdr/abc",
        "/api/v1/cdr/export",
        "/api/v1/calls/active",
        "/api/v1/platform/calls/active",
        "/acme/me/contacts/export",
        "/acme/contacts/export",
        "/acme/cdr/export",
    ] {
        let response = get(&app, uri, "application/json").await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }

    // La REST di prima è tolta: nessuna risposta dei suoi gestori.
    for uri in [
        "/acme/me",
        "/acme/me/contacts",
        "/acme/me/contacts/abc",
        "/acme/contacts",
        "/acme/contacts/settings",
        "/acme/calls/active",
        "/platform/calls/active",
    ] {
        let response = get(&app, uri, "application/json").await;
        assert_ne!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
        assert_ne!(response.status(), StatusCode::OK, "{uri}");
    }

    // Pagine: senza sessione al login del tenant.
    for uri in [
        "/acme/admin/me/contacts",
        "/acme/admin/me/contacts/new",
        "/acme/admin/me/contacts/abc",
    ] {
        let response = get(&app, uri, "text/html").await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(
            response.headers().get(header::LOCATION).unwrap(),
            "/acme/login",
            "{uri}"
        );
    }
}
