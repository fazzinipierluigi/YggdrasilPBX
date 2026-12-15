//! Prove di invarianza del Task 11 (tipi condivisi in `yggdrasil-wire`):
//! `Timestamp` scrive le date come `bson::DateTime`, la REST v1 accetta un
//! MAC con spazi ai bordi, e lo schema OpenAPI servito si confronta con il
//! dump di riferimento preso sul codice di partenza (task W2-W6).

use crate::config_v1::{config_fixture, send};

use axum::http::{Request, StatusCode};
use mongodb::bson;
use serde_json::json;
use std::path::PathBuf;
use tower::ServiceExt;
use yggdrasil_wire::Timestamp;

/// Dump dello schema OpenAPI sul commit base del Task 11 (27c3531), scritto
/// da `write_openapi_reference`. Relativo alla radice del workspace.
pub const OPENAPI_REFERENCE: &str = "target/tmp/openapi-before.json";

/// Percorso assoluto di [`OPENAPI_REFERENCE`].
pub fn openapi_reference_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(OPENAPI_REFERENCE)
}

/// Schema servito da `/api/v1/openapi.json`, normalizzato con
/// `serde_json::to_string_pretty`. Nessun accesso a MongoDB: lo stato ha
/// un indirizzo che non risponde e la rotta non lo legge.
pub async fn openapi_dump() -> String {
    let state = yggdrasil_server::AppState::for_tests(
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
            .await
            .unwrap(),
    );
    let response = yggdrasil_server::api_v1::router(state)
        .oneshot(
            Request::builder()
                .uri("/api/v1/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 24)
        .await
        .unwrap();
    let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    serde_json::to_string_pretty(&document).unwrap()
}

/// Scrive il dump di riferimento. Da lanciare sul commit base del Task 11
/// (`--run-ignored only`): i task W2-W6 confrontano con questo file.
#[tokio::test]
#[ignore = "si lancia a mano sul codice di partenza"]
async fn write_openapi_reference() {
    let path = openapi_reference_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, openapi_dump().await).unwrap();
}

/// Stesso testo di `bson::DateTime::try_to_rfc3339_string`, con e senza
/// millisecondi, prima del 1970 e all'ultimo millisecondo del 9999.
#[test]
fn timestamp_matches_bson() {
    for ms in [
        0,
        1_700_000_000_000,
        1_700_000_000_123,
        1_700_000_000_120,
        1_700_000_000_100,
        -1_000,
        -1,
        253_402_300_799_999,
    ] {
        let expected = format!(
            "\"{}\"",
            bson::DateTime::from_millis(ms)
                .try_to_rfc3339_string()
                .unwrap()
        );
        let text = serde_json::to_string(&Timestamp(ms)).unwrap();
        assert_eq!(text, expected, "{ms}");
        assert_eq!(
            serde_json::from_str::<Timestamp>(&text).unwrap(),
            Timestamp(ms),
            "{ms}"
        );
    }
    assert_eq!(serde_json::to_string(&None::<Timestamp>).unwrap(), "null");
    // Dove bson non sa scrivere la data, nemmeno `Timestamp`.
    for ms in [253_402_300_800_000, i64::MIN, i64::MAX] {
        assert!(
            bson::DateTime::from_millis(ms)
                .try_to_rfc3339_string()
                .is_err(),
            "{ms}"
        );
        assert!(serde_json::to_string(&Timestamp(ms)).is_err(), "{ms}");
    }
}

/// Un MAC scritto da un utente con spazi ai bordi è accettato dalla REST
/// (decisione 8 della spec: l'unico cambio ammesso, il più permissivo).
#[tokio::test]
async fn rest_mac_with_spaces_is_accepted() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let body = json!({
        "mac": " 80:5e:c0:aa:16:01 ",
        "vendor": "yealink",
        "model": "T54W",
        "extension": null,
        "label": "Reception",
    });
    let reply = send(&router, "POST", "/api/v1/phones", &admin, Some(body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["mac"], "80:5e:c0:aa:16:01", "{}", reply.body);
}
