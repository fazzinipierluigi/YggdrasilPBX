//! Rotte v1 del portafoglio credenziali (Fase 5, pezzo 1, Task 3; spec §7,
//! §11, §12): creazione, letture, modifica, sostituzione del valore e
//! cancellazione con i loro codici, il valore che non esce mai da nessuna
//! risposta né dall'audit, il 503 senza chiave e l'inventario che nessuna
//! rotta, funzione del pannello o canale della TUI risolve un segreto.
//! Con MongoDB: sotto `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, capture_logs, config_fixture, send, send_raw};
use crate::users_service::add_role;

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::openapi;
use yggdrasil_vault::{Vault, keyfile};

const LONG: &str = "abcdefghij0123456789";

struct Env {
    cfx: ConfigFx,
    state: AppState,
    router: Router,
    admin: Auth,
    admin_id: String,
    data: tempfile::TempDir,
}

/// `acme` con un portafoglio senza chiave in una cartella dati temporanea e
/// un amministratore (`tenant-admin`, con `Vault: Scrittura`).
async fn env() -> Env {
    let cfx = config_fixture().await;
    yggdrasil_db::apply_pending(&cfx.acme().db, &yggdrasil_vault::VAULT_MIGRATIONS)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        ..cfx.state().clone()
    };
    let router = yggdrasil_server::api_v1::router(state.clone());
    let (admin_id, admin) = cfx.admin().await;
    Env {
        cfx,
        state,
        router,
        admin,
        admin_id,
        data,
    }
}

impl Env {
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send(&self.router, method, uri, &self.admin, body).await
    }

    /// Segreto `token` creato dall'API (201).
    async fn secret(&self, name: &str, value: &str) -> Value {
        let reply = self
            .call(
                "POST",
                "/api/v1/vault/secrets",
                Some(json!({"name": name, "kind": "token", "value": value})),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body
    }
}

#[tokio::test]
async fn crud_and_codes() {
    let env = env().await;

    // Creazione: 201 con Location, mai il valore.
    let reply = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(
                json!({"name": "CRM", "description": "Chiave del CRM", "kind": "token",
                "value": LONG}),
            ),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    assert_eq!(
        reply.headers.get("location").unwrap().to_str().unwrap(),
        format!("/api/v1/vault/secrets/{id}")
    );
    assert_eq!(reply.body["name"], "CRM");
    assert_eq!(reply.body["kind"], "token");
    assert_eq!(reply.body["value_set"], true);
    assert_eq!(reply.body["value_hint"], "6789");
    assert!(reply.body.get("value").is_none());

    // Tipo `basic` con utente.
    let basic = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(
                json!({"name": "Fatture", "kind": "basic", "username": "mario",
                "value": "password-lunga-abc"}),
            ),
        )
        .await;
    assert_eq!(basic.status, StatusCode::CREATED, "{}", basic.body);
    assert_eq!(basic.body["username"], "mario");

    // Elenco (senza `decryptable` né `used_by`) e filtri.
    let list = env.call("GET", "/api/v1/vault/secrets", None).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.body["items"].as_array().unwrap().len(), 2);
    assert!(list.body["items"][0].get("decryptable").is_none());
    let by_kind = env
        .call("GET", "/api/v1/vault/secrets?kind=basic", None)
        .await;
    assert_eq!(by_kind.body["items"].as_array().unwrap().len(), 1);
    let by_text = env.call("GET", "/api/v1/vault/secrets?q=crm", None).await;
    assert_eq!(by_text.body["items"].as_array().unwrap().len(), 1);
    let paged = env.call("GET", "/api/v1/vault/secrets?limit=1", None).await;
    assert!(paged.body["next_cursor"].is_string());
    let bad_limit = env.call("GET", "/api/v1/vault/secrets?limit=0", None).await;
    assert_eq!(bad_limit.status, StatusCode::BAD_REQUEST);
    let bad_kind = env
        .call("GET", "/api/v1/vault/secrets?kind=altro", None)
        .await;
    assert_eq!(bad_kind.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_kind.field(), Some("kind"));

    // Dettaglio: `decryptable` e `used_by`.
    let detail = env
        .call("GET", &format!("/api/v1/vault/secrets/{id}"), None)
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_eq!(detail.body["decryptable"], true);
    assert_eq!(detail.body["used_by"], json!([]));
    assert!(detail.body.get("value").is_none());

    // Modifica.
    let patched = env
        .call(
            "PATCH",
            &format!("/api/v1/vault/secrets/{id}"),
            Some(json!({"name": "CRM aziendale"})),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
    assert_eq!(patched.body["name"], "CRM aziendale");
    // Il valore e il tipo non si cambiano da qui: 422.
    for body in [
        json!({"value": "nuovo-valore"}),
        json!({"kind": "basic"}),
        json!({}),
    ] {
        let reply = env
            .call("PATCH", &format!("/api/v1/vault/secrets/{id}"), Some(body))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            reply.body
        );
        assert_eq!(reply.code(), "validation");
    }

    // Nome duplicato (maiuscole ignorate): 409 `conflict`.
    let duplicate = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(json!({"name": "fatture", "kind": "token", "value": "x"})),
        )
        .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.body);
    assert_eq!(duplicate.code(), "conflict");
    let rename_duplicate = env
        .call(
            "PATCH",
            &format!("/api/v1/vault/secrets/{id}"),
            Some(json!({"name": "FATTURE"})),
        )
        .await;
    assert_eq!(rename_duplicate.status, StatusCode::CONFLICT);

    // Tipo sconosciuto: 422 su `kind`, con testo nostro.
    let unknown_kind = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(json!({"name": "Nuovo", "kind": "ssh", "value": "x"})),
        )
        .await;
    assert_eq!(unknown_kind.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown_kind.field(), Some("kind"));
    let message = unknown_kind.body["error"]["message"].as_str().unwrap();
    assert!(message.contains("token"), "{message}");
    assert!(!message.contains("ssh"), "{message}");
    // Utente con un tipo diverso da `basic`: 422 su `username`.
    let wrong_user = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(json!({"name": "Nuovo", "kind": "token", "username": "x", "value": "x"})),
        )
        .await;
    assert_eq!(wrong_user.field(), Some("username"));
    // Campo sconosciuto: 422.
    let extra = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(json!({"name": "N", "kind": "token", "value": "x", "extra": 1})),
        )
        .await;
    assert_eq!(extra.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Sostituzione del valore.
    let replaced = env
        .call(
            "PUT",
            &format!("/api/v1/vault/secrets/{id}/value"),
            Some(json!({"value": "altro-valore-molto-lungo-wxyz"})),
        )
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.body);
    assert_eq!(replaced.body["value_hint"], "wxyz");
    let empty = env
        .call(
            "PUT",
            &format!("/api/v1/vault/secrets/{id}/value"),
            Some(json!({"value": ""})),
        )
        .await;
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(empty.field(), Some("value"));

    // Id sconosciuto o malformato: 404.
    for uri in [
        "/api/v1/vault/secrets/0123456789abcdef01234567",
        "/api/v1/vault/secrets/non-un-id",
    ] {
        assert_eq!(
            env.call("GET", uri, None).await.status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            env.call("PATCH", uri, Some(json!({"name": "X"})))
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            env.call("PUT", &format!("{uri}/value"), Some(json!({"value": "x"})))
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            env.call("DELETE", uri, None).await.status,
            StatusCode::NOT_FOUND
        );
    }

    // Cancellazione: 204, poi 404.
    let deleted = env
        .call("DELETE", &format!("/api/v1/vault/secrets/{id}"), None)
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let gone = env
        .call("GET", &format!("/api/v1/vault/secrets/{id}"), None)
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);

    // Senza il modulo: 403 su tutte; con `Vault: Elenco` si elenca ma non si
    // crea né si legge il dettaglio.
    add_role(
        &env.cfx.fx,
        "senza-vault",
        20,
        &[(Module::Stato, Level::Lettura)],
    )
    .await;
    let none = env.cfx.session("senza-modulo", &["senza-vault"]).await;
    let uri_one = format!(
        "/api/v1/vault/secrets/{}",
        basic.body["id"].as_str().unwrap()
    );
    for (method, uri, body) in [
        ("GET", "/api/v1/vault/secrets".to_string(), None),
        (
            "POST",
            "/api/v1/vault/secrets".to_string(),
            Some(json!({"name": "A", "kind": "token", "value": "x"})),
        ),
        ("GET", uri_one.clone(), None),
        ("PATCH", uri_one.clone(), Some(json!({"name": "B"}))),
        (
            "PUT",
            format!("{uri_one}/value"),
            Some(json!({"value": "x"})),
        ),
        ("DELETE", uri_one.clone(), None),
    ] {
        let reply = send(&env.router, method, &uri, &none, body).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    add_role(
        &env.cfx.fx,
        "elenco-vault",
        20,
        &[(Module::Vault, Level::Elenco)],
    )
    .await;
    let viewer = env.cfx.session("viewer", &["elenco-vault"]).await;
    let listed = send(&env.router, "GET", "/api/v1/vault/secrets", &viewer, None).await;
    assert_eq!(listed.status, StatusCode::OK);
    let create = send(
        &env.router,
        "POST",
        "/api/v1/vault/secrets",
        &viewer,
        Some(json!({"name": "C", "kind": "token", "value": "x"})),
    )
    .await;
    assert_eq!(create.status, StatusCode::FORBIDDEN);
    let read = send(&env.router, "GET", &uri_one, &viewer, None).await;
    assert_eq!(read.status, StatusCode::FORBIDDEN);

    // Un'applicazione con `Vault: Scrittura` scrive, con il suo nome
    // nell'audit.
    let app = env
        .cfx
        .app("integrazione", &[(Module::Vault, Level::Scrittura)])
        .await;
    let created = send(
        &env.router,
        "POST",
        "/api/v1/vault/secrets",
        &app.auth,
        Some(json!({"name": "Da app", "kind": "token", "value": "x"})),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let audit = env.cfx.audit("vault.secret.create").await;
    assert!(
        audit.iter().any(|entry| entry.user == app.actor),
        "{audit:?}"
    );
    assert!(audit.iter().any(|entry| entry.user == env.admin_id));
}

#[tokio::test]
async fn value_never_leaves() {
    let logs = capture_logs();
    let env = env().await;
    // Marcatore casuale, lungo abbastanza da lasciare un `value_hint`.
    let marker = format!("MARK-{}-fine", uuid::Uuid::new_v4().simple());
    let mut bodies: Vec<String> = Vec::new();
    let mut keep = |reply: &Reply| bodies.push(reply.body.to_string());

    let created = env
        .call(
            "POST",
            "/api/v1/vault/secrets",
            Some(json!({"name": "Segreto", "kind": "token", "value": marker})),
        )
        .await;
    keep(&created);
    let id = created.body["id"].as_str().unwrap().to_string();
    let one = format!("/api/v1/vault/secrets/{id}");
    let marker2 = format!("SECOND-{}-fine", uuid::Uuid::new_v4().simple());
    let steps: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/api/v1/vault/secrets".into(), None),
        ("GET", one.clone(), None),
        ("PATCH", one.clone(), Some(json!({"description": "d"}))),
        // Un campo che non c'è, con il marcatore nel corpo.
        ("PATCH", one.clone(), Some(json!({"value": marker}))),
        (
            "PUT",
            format!("{one}/value"),
            Some(json!({"value": marker2})),
        ),
        ("GET", one.clone(), None),
        // Valore troppo lungo (8193 byte) che contiene il marcatore.
        (
            "PUT",
            format!("{one}/value"),
            Some(json!({"value": format!("{marker}{}", "x".repeat(8193 - marker.len()))})),
        ),
        // Valore con un carattere di controllo.
        (
            "PUT",
            format!("{one}/value"),
            Some(json!({"value": format!("{marker}\u{7}")})),
        ),
        // Creazioni respinte che portano il marcatore.
        (
            "POST",
            "/api/v1/vault/secrets".into(),
            Some(json!({"name": "Segreto", "kind": "token", "value": marker})),
        ),
        (
            "POST",
            "/api/v1/vault/secrets".into(),
            Some(json!({"name": "Altro", "kind": "ssh", "value": marker})),
        ),
        (
            "POST",
            "/api/v1/vault/secrets".into(),
            Some(json!({"name": "Altro", "kind": "token", "value": marker, "extra": 1})),
        ),
        (
            "POST",
            "/api/v1/vault/secrets".into(),
            Some(json!({"name": "Altro", "kind": "token", "value": 12})),
        ),
        (
            "POST",
            "/api/v1/vault/secrets".into(),
            Some(json!({"name": "Altro", "kind": "token", "username": "u", "value": marker})),
        ),
        ("DELETE", one.clone(), None),
    ];
    for (method, uri, body) in steps {
        let reply = env.call(method, &uri, body).await;
        keep(&reply);
    }
    // Corpo malformato (JSON troncato) che porta il marcatore.
    for (method, uri) in [
        ("POST", "/api/v1/vault/secrets".to_string()),
        ("PUT", format!("{one}/value")),
    ] {
        let raw = format!("{{\"value\": \"{marker}");
        let reply = send_raw(&env.router, method, &uri, &env.admin, &[], Some(raw)).await;
        keep(&reply);
    }
    for body in &bodies {
        assert!(!body.contains(&marker), "{body}");
        assert!(!body.contains(&marker2), "{body}");
        assert!(!body.contains("\"value\":"), "{body}");
    }
    // Nemmeno il giornale del servizio, anche con errori di validazione e
    // corpi malformati: la cattura funziona (c'è il messaggio della
    // creazione) e il marcatore non c'è.
    let text = logs.text();
    assert!(
        text.contains("credenziale creata: tenant acme"),
        "la cattura dei log non vede i messaggi del servizio"
    );
    for secret in [&marker, &marker2] {
        assert!(!text.contains(secret.as_str()), "il log contiene il valore");
    }
    // Nemmeno l'audit.
    let audit = format!("{:?}", env.cfx.audit_all().await);
    assert!(!audit.contains(&marker), "{audit}");
    assert!(!audit.contains(&marker2), "{audit}");
    // `Debug` dei corpi con il valore lo nasconde.
    let debug = format!(
        "{:?} {:?}",
        yggdrasil_server::api_v1::vault::VaultSecretValueBody {
            value: marker.clone()
        },
        yggdrasil_server::api_v1::vault::NewVaultSecretBody {
            name: "n".into(),
            description: None,
            kind: "token".into(),
            username: None,
            value: marker.clone(),
        }
    );
    assert!(!debug.contains(&marker), "{debug}");
    // Lo schema OpenAPI dichiara `value` in sola scrittura.
    let spec = serde_json::to_value(openapi()).unwrap();
    assert_eq!(
        spec["components"]["schemas"]["VaultSecretValueBody"]["properties"]["value"]["writeOnly"],
        true
    );
    assert_eq!(
        spec["components"]["schemas"]["NewVaultSecretBody"]["properties"]["value"]["writeOnly"],
        true
    );
    for name in ["VaultSecretBody", "VaultSecretDetailBody"] {
        assert!(
            spec["components"]["schemas"][name]["properties"]
                .get("value")
                .is_none(),
            "{name}"
        );
    }
    assert!(
        spec["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tag| tag["name"] == "vault" && tag["description"].is_string())
    );
}

#[tokio::test]
async fn vault_unavailable_is_503() {
    let env = env().await;
    let created = env.secret("Chiave", LONG).await;
    let id = created["id"].as_str().unwrap().to_string();
    // La chiave sparisce e il server riparte senza.
    std::fs::remove_file(keyfile::key_path(env.data.path())).unwrap();
    let state = AppState {
        vault: Vault::load(env.data.path()).unwrap(),
        ..env.state.clone()
    };
    let router = yggdrasil_server::api_v1::router(state);

    let create = send(
        &router,
        "POST",
        "/api/v1/vault/secrets",
        &env.admin,
        Some(json!({"name": "Nuovo", "kind": "token", "value": "x"})),
    )
    .await;
    assert_eq!(
        create.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        create.body
    );
    assert_eq!(create.code(), "vault_unavailable");
    let put = send(
        &router,
        "PUT",
        &format!("/api/v1/vault/secrets/{id}/value"),
        &env.admin,
        Some(json!({"value": "x"})),
    )
    .await;
    assert_eq!(put.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(put.code(), "vault_unavailable");
    // Le letture e la cancellazione restano; il dettaglio dice non decifrabile.
    let detail = send(
        &router,
        "GET",
        &format!("/api/v1/vault/secrets/{id}"),
        &env.admin,
        None,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK);
    assert_eq!(detail.body["decryptable"], false);
    // La chiave non si è rigenerata.
    assert!(!keyfile::key_path(env.data.path()).exists());
}

/// Nessuna rotta v1, funzione del pannello o canale della TUI risolve un
/// segreto: il valore esce solo dal servizio che lo usa (inventario semplice
/// sul sorgente, spec §7.3).
#[test]
fn no_ui_route_calls_resolve() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut stack = vec![root.join("api_v1"), root.join("tui_channel")];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).unwrap() {
                stack.push(entry.unwrap().path());
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    for entry in std::fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("ui_") && name.ends_with(".rs") {
            files.push(path);
        }
    }
    assert!(
        files.len() > 20,
        "inventario troppo piccolo: {}",
        files.len()
    );
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        // Senza spazi né a capo: cattura anche la catena spezzata da rustfmt.
        let compact: String = source.split_whitespace().collect();
        for needle in ["Vault::resolve(", "vault.resolve(", ".vault.resolve("] {
            assert!(
                !compact.contains(needle),
                "{} chiama `{needle}`",
                file.display()
            );
        }
    }
}
