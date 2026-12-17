//! Nessun valore sensibile nei log del motore (Task 6, §21): un'esecuzione
//! completa con un segreto e un numero di prova riconoscibili, log catturato
//! a `trace`.

use crate::config_v1::capture_logs;
use crate::flows_app::{harness_with, test_webhooks, until};

use axum::Router;
use axum::extract::Request;
use axum::http::header;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, doc};
use serde_json::json;
use std::net::{Ipv4Addr, SocketAddr};
use yggdrasil_vault::crypto::MasterKey;
use yggdrasil_vault::store::StoredValue;
use yggdrasil_vault::{SecretDoc, SecretKind, VAULT_SECRETS_COLLECTION, Vault};

const SECRET_MARK: &str = "SEGRETO-MARCATORE-7f3a9c";
const NUMBER_MARK: &str = "3990001122";

/// Risponde con l'intestazione `Authorization` ricevuta: il segreto
/// riflesso.
async fn echo(request: Request) -> String {
    let auth = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    format!("{{\"eco\":\"{auth}\"}}")
}

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

#[tokio::test]
async fn never_logs_secret_or_number() {
    let logs = capture_logs();
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::without_key(dir.path());
    vault.install_key(MasterKey::generate());
    let h = harness_with(test_webhooks(true), Some(vault.clone())).await;

    let secret_id = ObjectId::new();
    let sealed = vault
        .seal("acme", &secret_id.to_hex(), SECRET_MARK.as_bytes())
        .unwrap();
    let now = DateTime::now();
    h.db.collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
        .insert_one(SecretDoc {
            id: secret_id,
            name: "crm".into(),
            name_lower: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value: StoredValue::from_sealed(&sealed),
            value_hint: "…9c".into(),
            value_updated_at: now,
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();

    let addr = serve(Router::new().fallback(echo)).await;
    let id = h
        .actuator(
            "600",
            true,
            json!([
                { "type": "http", "method": "POST",
                  "url": format!("http://echo.test:{}/eco?da={{{{caller.number}}}}", addr.port()),
                  "headers": [{ "name": "X-Chiamante", "value": "{{caller.number}}" }],
                  "auth": { "secret_id": secret_id.to_hex(), "mode": "bearer" },
                  "body": { "kind": "json", "template": "{\"da\":\"{{caller.number}}\"}" },
                  "status_var": "codice",
                  "extract": [{ "var": "eco", "pointer": "/eco" }] },
                { "type": "set", "var": "chi", "value": "{{caller.number}} {{eco}}" },
                { "type": "hangup" }
            ]),
        )
        .await;
    h.ari.set_var("c1", "CALLERID(num)", NUMBER_MARK);
    h.ari.set_var("c1", "CALLERID(dnid)", NUMBER_MARK);
    h.call("c1", &id);
    until("esito hangup", || async { h.count("hangup").await == 1 }).await;
    let run = h.runs(doc! {}).await.remove(0);
    let first = run.get_array("steps").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(first.get_str("result").unwrap(), "ok", "{run:?}");
    let http = first.get_document("http").unwrap();
    assert!(
        http.get("request_body")
            .is_none_or(|b| b.as_null().is_some())
    );
    assert!(!http.get_str("response_body").unwrap().contains(SECRET_MARK));

    // La riga `info` di fine esecuzione arriva dopo la scrittura del registro.
    until("riga di fine esecuzione", || async {
        logs.text().contains("attuatore: esecuzione finita")
    })
    .await;
    let text = logs.text();
    let line = text
        .lines()
        .find(|line| line.contains("attuatore: esecuzione finita") && line.contains(&id.to_hex()))
        .unwrap_or_else(|| panic!("riga di fine esecuzione assente"));
    assert!(line.contains("INFO"), "{line}");
    assert!(line.contains("acme"), "{line}");
    assert!(line.contains("hangup"), "{line}");
    assert!(!text.contains(SECRET_MARK), "segreto nel log");
    assert!(!text.contains(NUMBER_MARK), "numero nel log");
}
