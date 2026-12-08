//! Stato di registrazione degli endpoint (`services::registration::states`)
//! letto da un ARI finto: online/offline, ARI giù o con credenziali errate
//! (`Unavailable`), isolamento fra tenant.

use axum::Router;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use std::collections::HashMap;
use tokio::net::TcpListener;
use yggdrasil_ari::AriClient;
use yggdrasil_server::AppState;
use yggdrasil_server::services::registration::{Registration, RegistrationStates, states};

async fn state(ari: Option<AriClient>) -> AppState {
    let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

async fn fake_ari(body: serde_json::Value, status: StatusCode) -> String {
    let app = Router::new().route(
        "/ari/endpoints/PJSIP",
        axum::routing::get(move || {
            let body = body.clone();
            async move {
                if status == StatusCode::OK {
                    axum::Json(body).into_response()
                } else {
                    status.into_response()
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/ari")
}

fn endpoint(resource: &str, state: &str) -> serde_json::Value {
    serde_json::json!({
        "technology": "PJSIP", "resource": resource, "state": state, "channel_ids": []
    })
}

#[tokio::test]
async fn online_and_offline_endpoints_of_the_tenant() {
    let url = fake_ari(
        serde_json::json!([
            endpoint("acme-100", "online"),
            endpoint("acme-101", "offline"),
            endpoint("acme-trunk1", "unknown"),
        ]),
        StatusCode::OK,
    )
    .await;
    let state = state(Some(AriClient::new(url, "u", "p"))).await;

    let expected = HashMap::from([
        ("100".to_string(), Registration::Online),
        ("101".to_string(), Registration::Offline),
        ("trunk1".to_string(), Registration::Unknown),
    ]);
    assert_eq!(
        states(&state, "acme").await,
        RegistrationStates::Known(expected)
    );
}

#[tokio::test]
async fn other_tenants_endpoints_are_not_visible() {
    let url = fake_ari(
        serde_json::json!([
            endpoint("acme-100", "online"),
            // Slug che contiene quello richiesto: non è di `acme`.
            endpoint("acme-two-100", "online"),
            endpoint("acme-two-200", "online"),
            endpoint("beta-300", "online"),
            // Senza trattino: nessun tenant.
            endpoint("acmex", "online"),
            endpoint("acme", "online"),
        ]),
        StatusCode::OK,
    )
    .await;
    let state = state(Some(AriClient::new(url, "u", "p"))).await;

    assert_eq!(
        states(&state, "acme").await,
        RegistrationStates::Known(HashMap::from([("100".to_string(), Registration::Online)]))
    );
    assert_eq!(
        states(&state, "acme-two").await,
        RegistrationStates::Known(HashMap::from([
            ("100".to_string(), Registration::Online),
            ("200".to_string(), Registration::Online),
        ]))
    );
    assert_eq!(
        states(&state, "gamma").await,
        RegistrationStates::Known(HashMap::new())
    );
}

#[tokio::test]
async fn ari_down_is_unavailable() {
    // Porta chiusa: connessione rifiutata.
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap()
    };
    let state = state(Some(AriClient::new(
        format!("http://{closed}/ari"),
        "u",
        "p",
    )))
    .await;
    assert_eq!(
        states(&state, "acme").await,
        RegistrationStates::Unavailable
    );
}

#[tokio::test]
async fn ari_errors_are_unavailable() {
    for status in [StatusCode::UNAUTHORIZED, StatusCode::INTERNAL_SERVER_ERROR] {
        let url = fake_ari(serde_json::json!([]), status).await;
        let state = state(Some(AriClient::new(url, "u", "p"))).await;
        assert_eq!(
            states(&state, "acme").await,
            RegistrationStates::Unavailable,
            "{status}"
        );
    }
}

#[tokio::test]
async fn no_ari_client_is_unavailable() {
    let state = state(None).await;
    assert_eq!(
        states(&state, "acme").await,
        RegistrationStates::Unavailable
    );
}
