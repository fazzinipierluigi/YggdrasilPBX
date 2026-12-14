//! Impostazioni del tenant nella v1 (Fase 4, pezzo 7a, spec §14): servizio e rotte, Task 6 del
//! piano. Fixture comune: `crate::config_v1`.

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, Reply, config_fixture, send};

use axum::http::StatusCode;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::services::cdr::{self as cdr, SettingsPatch};
use yggdrasil_telephony::settings::{
    SmtpSecurity, SmtpSettings, get_settings, get_tenant_smtp, set_tenant_smtp,
};
use yggdrasil_telephony::voicemail::Secret;

// --- Aiuti ---

const PASSWORD: &str = "parola-smtp-segretissima-73";
const SMTP_USER: &str = "centralino-smtp-utente";

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

/// Server SMTP del tenant scritto col dominio (Ruling P10).
async fn smtp(cfx: &ConfigFx, host: &str, port: u16) {
    set_tenant_smtp(
        &cfx.acme().db,
        &SmtpSettings {
            host: host.to_string(),
            port,
            security: SmtpSecurity::None,
            user: SMTP_USER.to_string(),
            password: Secret::new(PASSWORD),
            from: "centralino@acme.test".to_string(),
        },
    )
    .await
    .unwrap();
}

fn smtp_body(host: &str, port: u16, password: Option<&str>) -> Value {
    let mut body = json!({
        "host": host,
        "port": port,
        "security": "none",
        "user": SMTP_USER,
        "from": "centralino@acme.test",
    });
    if let Some(password) = password {
        body["password"] = json!(password);
    }
    body
}

/// Server SMTP finto che rifiuta subito con un testo riservato nel saluto.
const SERVER_TEXT: &str = "testo-riservato-del-server";

async fn rejecting_smtp() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let _ = socket
                .write_all(format!("554 5.7.1 {SERVER_TEXT}\r\n").as_bytes())
                .await;
            let _ = socket.shutdown().await;
        }
    });
    port
}

/// Le 8 rotte: metodo, percorso, corpo valido e se basta `Cdr: Lettura`.
fn matrix() -> Vec<(&'static str, &'static str, Option<Value>, bool)> {
    vec![
        ("GET", "/api/v1/settings", None, true),
        (
            "PATCH",
            "/api/v1/settings",
            Some(json!({"mask_external_names": false})),
            false,
        ),
        ("GET", "/api/v1/settings/smtp", None, true),
        (
            "PUT",
            "/api/v1/settings/smtp",
            Some(smtp_body("127.0.0.1", 2525, Some(PASSWORD))),
            false,
        ),
        ("POST", "/api/v1/settings/smtp/test", None, false),
        ("GET", "/api/v1/settings/email-template", None, true),
        (
            "PUT",
            "/api/v1/settings/email-template",
            Some(json!({"subject": "Avviso {mailbox}", "body": "Messaggio da {caller}"})),
            false,
        ),
        ("DELETE", "/api/v1/settings/smtp", None, false),
    ]
}

// --- Permessi ---

#[tokio::test]
async fn permissions_matrix() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    smtp(&cfx, "127.0.0.1", 1).await;
    let stranger = cfx
        .app("estraneo", &[(Module::Extensions, Level::Scrittura)])
        .await;
    let lister = cfx.app("elenco", &[(Module::Cdr, Level::Elenco)]).await;
    let reader = cfx.app("lettore", &[(Module::Cdr, Level::Lettura)]).await;
    let writer = cfx
        .app("scrittore", &[(Module::Cdr, Level::Scrittura)])
        .await;
    for (method, uri, body, read) in matrix() {
        let reply = send(&router, method, uri, &Auth::None, body.clone()).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        for app in [&stranger, &lister] {
            let reply = send(&router, method, uri, &app.auth, body.clone()).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        }
        let reply = send(&router, method, uri, &reader.auth, body.clone()).await;
        if read {
            expect(&reply, StatusCode::OK, &format!("{method} {uri} lettore"));
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        }
        let reply = send(&router, method, uri, &writer.auth, body).await;
        let wanted = if method == "DELETE" {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::OK
        };
        expect(&reply, wanted, &format!("{method} {uri} scrittore"));
    }
}

// --- Impostazioni generali ---

#[tokio::test]
async fn get_has_general_fields_only() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let reply = send(&cfx.router(), "GET", "/api/v1/settings", &admin, None).await;
    expect(&reply, StatusCode::OK, "GET");
    let mut keys: Vec<&str> = reply
        .body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "cdr_default_path_view",
            "cdr_retention_months",
            "default_country",
            "language",
            "mask_external_names",
            "timezone",
        ]
    );
    assert_eq!(reply.body["timezone"], "Europe/Rome");
    assert_eq!(reply.body["language"], "it");
    assert_eq!(reply.body["default_country"], "IT");
    assert_eq!(reply.body["cdr_retention_months"], 3);
    assert_eq!(reply.body["mask_external_names"], true);
    assert_eq!(reply.body["cdr_default_path_view"], "timeline");
}

#[tokio::test]
async fn patch_timezone_reloads_once() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    // Fuso e lingua nella stessa richiesta: una rigenerazione sola.
    let counter = ReloadCounter::start(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"timezone": "europe/london", "language": "en"})),
    )
    .await;
    expect(&reply, StatusCode::OK, "PATCH");
    assert_eq!(counter.settled().await, 1);
    drop(counter);
    assert_eq!(reply.body["timezone"], "Europe/London");
    assert_eq!(reply.body["language"], "en");
    // Gli assenti restano.
    assert_eq!(reply.body["default_country"], "IT");
    assert_eq!(reply.body["mask_external_names"], true);
    assert!(reply.body.get("recording_retention_days").is_none());
    let stored = get_settings(&cfx.acme().db).await.unwrap();
    assert_eq!(stored.timezone, "Europe/London");
    assert_eq!(stored.cdr_retention_months, 3);

    // Il servizio: solo la lingua, una rigenerazione.
    let counter = ReloadCounter::start(cfx.state()).await;
    crate::config_v1::expect_regeneration(cfx.state());
    let settings = cdr::settings_patch(
        cfx.state(),
        cfx.acme(),
        SettingsPatch {
            language: Some(yggdrasil_telephony::settings::SystemLanguage::It),
            ..SettingsPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(
        settings.language,
        yggdrasil_telephony::settings::SystemLanguage::It
    );
    assert_eq!(settings.timezone, "Europe/London");
}

#[tokio::test]
async fn patch_country_no_reload() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let counter = ReloadCounter::start(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({
            "default_country": "fr",
            "cdr_retention_months": 12,
            "mask_external_names": false,
            "cdr_default_path_view": "table",
        })),
    )
    .await;
    expect(&reply, StatusCode::OK, "PATCH");
    assert_eq!(counter.settled().await, 0);
    drop(counter);
    assert_eq!(reply.body["default_country"], "FR");
    assert_eq!(reply.body["cdr_retention_months"], 12);
    assert_eq!(reply.body["mask_external_names"], false);
    assert_eq!(reply.body["cdr_default_path_view"], "table");
    assert_eq!(reply.body["timezone"], "Europe/Rome");
    let stored = get_settings(&cfx.acme().db).await.unwrap();
    assert_eq!(stored.default_country, "FR");
    assert_eq!(stored.cdr_retention_months, 12);
    // Lo stesso fuso di prima non rigenera.
    let counter = ReloadCounter::start(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"timezone": "Europe/Rome"})),
    )
    .await;
    expect(&reply, StatusCode::OK, "PATCH stesso fuso");
    assert_eq!(counter.settled().await, 0);
}

#[tokio::test]
async fn patch_validates_before_writing() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let before = get_settings(&cfx.acme().db).await.unwrap();
    let counter = ReloadCounter::start(cfx.state()).await;
    // Fuso buono e Paese sbagliato: 422 su `default_country`, fuso invariato.
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"timezone": "Europe/London", "default_country": "ZZZ"})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "Paese");
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("default_country"));
    // Lingua buona e conservazione fuori intervallo: il campo del corpo.
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"language": "en", "cdr_retention_months": 0})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "conservazione");
    assert_eq!(reply.field(), Some("cdr_retention_months"));
    // Paese buono e fuso sconosciuto.
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"default_country": "FR", "timezone": "Marte/Olympus"})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "fuso");
    assert_eq!(reply.field(), Some("timezone"));
    // Valori fuori dal tipo, `{}`, campi sconosciuti o delle registrazioni.
    for (body, field) in [
        (json!({"language": "de"}), Some("language")),
        (
            json!({"cdr_retention_months": 300}),
            Some("cdr_retention_months"),
        ),
        (
            json!({"cdr_default_path_view": "x"}),
            Some("cdr_default_path_view"),
        ),
        (json!({}), Some("body")),
        (json!({"timezone": "Europe/London", "colore": "blu"}), None),
        (json!({"recording_retention_days": 30}), None),
    ] {
        let reply = send(
            &router,
            "PATCH",
            "/api/v1/settings",
            &admin,
            Some(body.clone()),
        )
        .await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, &body.to_string());
        assert_eq!(reply.code(), "validation", "{body}");
        if field.is_some() {
            assert_eq!(reply.field(), field, "{body}");
        }
    }
    assert_eq!(counter.settled().await, 0);
    assert_eq!(get_settings(&cfx.acme().db).await.unwrap(), before);
    assert!(cfx.audit("settings.update").await.is_empty());
}

// --- SMTP ---

#[tokio::test]
async fn smtp_get_404_when_missing() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    for method in ["GET", "DELETE"] {
        let reply = send(&router, method, "/api/v1/settings/smtp", &admin, None).await;
        expect(&reply, StatusCode::NOT_FOUND, method);
        assert_eq!(reply.code(), "not_found");
    }
    smtp(&cfx, "smtp.acme.test", 587).await;
    let reply = send(&router, "GET", "/api/v1/settings/smtp", &admin, None).await;
    expect(&reply, StatusCode::OK, "GET");
    assert_eq!(
        reply.body,
        json!({
            "host": "smtp.acme.test",
            "port": 587,
            "security": "none",
            "user": SMTP_USER,
            "password_set": true,
            "from": "centralino@acme.test",
        })
    );
}

#[tokio::test]
async fn smtp_put_keeps_password() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/settings/smtp";
    let reply = send(
        &router,
        "PUT",
        uri,
        &admin,
        Some(smtp_body("smtp.acme.test", 587, Some(PASSWORD))),
    )
    .await;
    expect(&reply, StatusCode::OK, "PUT");
    assert_eq!(reply.body["password_set"], true);
    assert!(reply.body.get("password").is_none());
    // Senza password, stesso server e utente: resta quella salvata.
    let mut body = smtp_body("smtp.acme.test", 587, None);
    body["from"] = json!("avvisi@acme.test");
    let reply = send(&router, "PUT", uri, &admin, Some(body)).await;
    expect(&reply, StatusCode::OK, "PUT senza password");
    assert_eq!(reply.body["password_set"], true);
    assert_eq!(reply.body["from"], "avvisi@acme.test");
    let stored = get_tenant_smtp(&cfx.acme().db).await.unwrap().unwrap();
    assert_eq!(stored.password.expose(), PASSWORD);
    // Host cambiato senza password: 422 del servizio, nulla cambia.
    let reply = send(
        &router,
        "PUT",
        uri,
        &admin,
        Some(smtp_body("smtp.altro.test", 587, None)),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "host cambiato");
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("password"));
    let stored = get_tenant_smtp(&cfx.acme().db).await.unwrap().unwrap();
    assert_eq!(stored.host, "smtp.acme.test");
    assert_eq!(stored.password.expose(), PASSWORD);
    // Password vuota: nessuna password.
    let reply = send(
        &router,
        "PUT",
        uri,
        &admin,
        Some(smtp_body("smtp.altro.test", 587, Some(""))),
    )
    .await;
    expect(&reply, StatusCode::OK, "password vuota");
    assert_eq!(reply.body["password_set"], false);
    // Campi sconosciuti e porta fuori dal tipo.
    let mut body = smtp_body("smtp.acme.test", 587, None);
    body["tls"] = json!(true);
    let reply = send(&router, "PUT", uri, &admin, Some(body)).await;
    expect(
        &reply,
        StatusCode::UNPROCESSABLE_ENTITY,
        "campo sconosciuto",
    );
    assert_eq!(reply.code(), "validation");
    let mut body = smtp_body("smtp.acme.test", 587, None);
    body["port"] = json!(70000);
    let reply = send(&router, "PUT", uri, &admin, Some(body)).await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "porta");
    assert_eq!(reply.field(), Some("port"));
}

/// `from` è in `BODY_FIELDS` (ruling del Task 1, I1): senza, il 422 di un
/// corpo senza mittente avrebbe `field: "body"`.
#[tokio::test]
async fn smtp_put_without_from_names_the_field() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let mut body = smtp_body("smtp.acme.test", 587, Some(PASSWORD));
    body.as_object_mut().unwrap().remove("from");
    let reply = send(
        &cfx.router(),
        "PUT",
        "/api/v1/settings/smtp",
        &admin,
        Some(body),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "senza from");
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("from"));
    // Un mittente che il dominio rifiuta: 422 su `from` dal servizio.
    let mut body = smtp_body("smtp.acme.test", 587, Some(PASSWORD));
    body["from"] = json!("non-un-indirizzo");
    let reply = send(
        &cfx.router(),
        "PUT",
        "/api/v1/settings/smtp",
        &admin,
        Some(body),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "from rifiutato");
    assert_eq!(reply.field(), Some("from"));
    assert!(get_tenant_smtp(&cfx.acme().db).await.unwrap().is_none());
}

#[tokio::test]
async fn smtp_delete_204() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    smtp(&cfx, "smtp.acme.test", 587).await;
    let reply = send(&router, "DELETE", "/api/v1/settings/smtp", &admin, None).await;
    expect(&reply, StatusCode::NO_CONTENT, "DELETE");
    assert!(get_tenant_smtp(&cfx.acme().db).await.unwrap().is_none());
    let reply = send(&router, "GET", "/api/v1/settings/smtp", &admin, None).await;
    expect(&reply, StatusCode::NOT_FOUND, "GET dopo DELETE");
    let entries = cfx.audit("settings.smtp_delete").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, admin_id);
    assert_eq!(entries[0].subject, "smtp.acme.test");
}

#[tokio::test]
async fn smtp_test_shape() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/settings/smtp/test";
    // Nessun server: non spedita, con il motivo.
    let reply = send(&router, "POST", uri, &admin, None).await;
    expect(&reply, StatusCode::OK, "senza server");
    assert_eq!(reply.body["sent"], false);
    assert!(reply.body["error"].is_string());
    // Server che rifiuta: tipo e codice, mai il testo del server.
    let port = rejecting_smtp().await;
    smtp(&cfx, "127.0.0.1", port).await;
    let reply = send(&router, "POST", uri, &admin, None).await;
    expect(&reply, StatusCode::OK, "server che rifiuta");
    let mut keys: Vec<&str> = reply
        .body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["error", "sent"]);
    assert_eq!(reply.body["sent"], false);
    let error = reply.body["error"].as_str().unwrap();
    assert!(!error.is_empty());
    assert!(!error.contains(SERVER_TEXT), "{error}");
    let entries = cfx.audit("settings.smtp_test").await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].subject, "127.0.0.1");
}

/// Prova SMTP nella v1: per ogni guasto (nessun server, porta chiusa,
/// rifiuto con codice SMTP) `error` è sempre lo stesso messaggio generico,
/// così la prova non fa da sonda di porte e banner della rete interna.
#[tokio::test]
async fn smtp_test_error_is_generic() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/settings/smtp/test";
    let generic = yggdrasil_server::api_v1::settings::SMTP_TEST_FAILED;
    let reply = send(&router, "POST", uri, &admin, None).await;
    expect(&reply, StatusCode::OK, "senza server");
    assert_eq!(reply.body["sent"], false);
    assert_eq!(reply.body["error"], generic, "senza server");
    // Porta chiusa: connessione rifiutata.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    smtp(&cfx, "127.0.0.1", closed).await;
    let reply = send(&router, "POST", uri, &admin, None).await;
    expect(&reply, StatusCode::OK, "porta chiusa");
    assert_eq!(reply.body["sent"], false);
    assert_eq!(reply.body["error"], generic, "porta chiusa");
    // Server che rifiuta con un codice SMTP.
    let port = rejecting_smtp().await;
    smtp(&cfx, "127.0.0.1", port).await;
    let reply = send(&router, "POST", uri, &admin, None).await;
    expect(&reply, StatusCode::OK, "server che rifiuta");
    assert_eq!(reply.body["sent"], false);
    assert_eq!(reply.body["error"], generic, "server che rifiuta");
}

// --- Modello dell'email ---

#[tokio::test]
async fn email_template_roundtrip() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let uri = "/api/v1/settings/email-template";
    let reply = send(&router, "GET", uri, &admin, None).await;
    expect(&reply, StatusCode::OK, "GET predefinito");
    assert_eq!(
        reply.body["subject"],
        yggdrasil_telephony::settings::DEFAULT_EMAIL_SUBJECT
    );
    let template = json!({"subject": "Messaggio in {mailbox}", "body": "Da {caller}, {duration}."});
    let counter = ReloadCounter::start(cfx.state()).await;
    let reply = send(&router, "PUT", uri, &admin, Some(template.clone())).await;
    expect(&reply, StatusCode::OK, "PUT");
    assert_eq!(counter.settled().await, 0);
    drop(counter);
    assert_eq!(reply.body, template);
    let reply = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(reply.body, template);
    // Oggetto vuoto, corpo mancante, campo sconosciuto: nulla cambia.
    for (body, field) in [
        (json!({"subject": " ", "body": "x"}), Some("subject")),
        (json!({"subject": "x"}), Some("body")),
        (json!({"subject": "x", "body": "y", "html": true}), None),
    ] {
        let reply = send(&router, "PUT", uri, &admin, Some(body.clone())).await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, &body.to_string());
        assert_eq!(reply.code(), "validation", "{body}");
        if field.is_some() {
            assert_eq!(reply.field(), field, "{body}");
        }
    }
    let reply = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(reply.body, template);
    let entries = cfx.audit("settings.email_template").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, admin_id);
}

// --- Segreti ---

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn secrets_never_leak() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    // Globale: raccoglie anche i compiti avviati dal router (nextest dà un
    // processo a ogni test).
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");

    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let app = cfx.app("smtp", &[(Module::Cdr, Level::Scrittura)]).await;
    let port = rejecting_smtp().await;
    let uri = "/api/v1/settings/smtp";
    let mut replies = Vec::new();
    replies.push(
        send(
            &router,
            "PUT",
            uri,
            &admin,
            Some(smtp_body("127.0.0.1", port, Some(PASSWORD))),
        )
        .await,
    );
    replies.push(send(&router, "GET", uri, &app.auth, None).await);
    replies.push(
        send(
            &router,
            "PUT",
            uri,
            &app.auth,
            Some(smtp_body("127.0.0.1", port, None)),
        )
        .await,
    );
    // Host cambiato senza password: il rifiuto non ripete la password.
    replies.push(
        send(
            &router,
            "PUT",
            uri,
            &app.auth,
            Some(smtp_body("smtp.altro.test", port, None)),
        )
        .await,
    );
    // Corpo rotto con la password dentro: l'errore non la ripete.
    let mut broken = smtp_body("127.0.0.1", port, Some(PASSWORD));
    broken["port"] = json!(PASSWORD);
    replies.push(send(&router, "PUT", uri, &admin, Some(broken)).await);
    replies.push(send(&router, "POST", "/api/v1/settings/smtp/test", &admin, None).await);
    replies.push(send(&router, "DELETE", uri, &admin, None).await);
    for reply in &replies {
        let text = reply.body.to_string();
        assert!(
            !text.contains(PASSWORD),
            "risposta {}: {text}",
            reply.status
        );
    }
    assert_eq!(replies[0].body["password_set"], true);
    for entry in cfx.audit_all().await {
        let text = format!("{} {} {}", entry.user, entry.action, entry.subject);
        assert!(!text.contains(PASSWORD), "audit: {text}");
        assert!(!text.contains(SMTP_USER), "audit: {text}");
    }
    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.contains(PASSWORD), "log: {logs}");
}

// --- Audit ---

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("impostazioni", &[(Module::Cdr, Level::Scrittura)])
        .await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"default_country": "FR", "mask_external_names": false})),
    )
    .await;
    expect(&reply, StatusCode::OK, "PATCH");
    let reply = send(
        &router,
        "PUT",
        "/api/v1/settings/smtp",
        &app.auth,
        Some(smtp_body("smtp.acme.test", 587, Some(PASSWORD))),
    )
    .await;
    expect(&reply, StatusCode::OK, "PUT smtp");
    let update = cfx.audit("settings.update").await;
    assert_eq!(update.len(), 1);
    assert_eq!(update[0].user, admin_id);
    assert_eq!(update[0].subject, "default_country, mask_external_names");
    let stored = cfx.audit("settings.smtp").await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].user, app.actor);
    assert_eq!(stored[0].subject, "smtp.acme.test");
    // Un errore non scrive voci.
    let reply = send(
        &router,
        "PUT",
        "/api/v1/settings/smtp",
        &app.auth,
        Some(smtp_body("smtp.altro.test", 587, None)),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "PUT rifiutato");
    assert_eq!(cfx.audit("settings.smtp").await.len(), 1);
}

// --- Isolamento fra tenant ---

/// SMTP e impostazioni di `beta` non si vedono né si toccano con le
/// credenziali di `acme`: `GET` dà i valori di `acme` (SMTP 404), `PATCH` e
/// `DELETE` cambiano solo `acme`, la prova non usa il server di `beta`.
#[tokio::test]
async fn other_tenant_untouched() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let beta = &cfx.beta;
    set_tenant_smtp(
        &beta.db,
        &SmtpSettings {
            host: "smtp.beta.test".to_string(),
            port: 2525,
            security: SmtpSecurity::None,
            user: SMTP_USER.to_string(),
            password: Secret::new(PASSWORD),
            from: "centralino@beta.test".to_string(),
        },
    )
    .await
    .unwrap();
    cdr::settings_patch(
        cfx.state(),
        beta,
        SettingsPatch {
            timezone: Some("Europe/London".to_string()),
            default_country: Some("FR".to_string()),
            cdr_retention_months: Some(12),
            ..SettingsPatch::default()
        },
    )
    .await
    .unwrap();
    let smtp_before = get_tenant_smtp(&beta.db).await.unwrap().unwrap();
    let settings_before = get_settings(&beta.db).await.unwrap();

    let reply = send(&router, "GET", "/api/v1/settings", &admin, None).await;
    expect(&reply, StatusCode::OK, "GET");
    assert_eq!(reply.body["timezone"], "Europe/Rome");
    assert_eq!(reply.body["default_country"], "IT");
    assert_eq!(reply.body["cdr_retention_months"], 3);
    let reply = send(&router, "GET", "/api/v1/settings/smtp", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(reply.code(), "not_found");
    assert!(!reply.body.to_string().contains("beta"), "{}", reply.body);
    let reply = send(&router, "DELETE", "/api/v1/settings/smtp", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(reply.code(), "not_found");
    let reply = send(&router, "POST", "/api/v1/settings/smtp/test", &admin, None).await;
    expect(&reply, StatusCode::OK, "prova");
    assert_eq!(reply.body["sent"], false);
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        &admin,
        Some(json!({"default_country": "DE", "cdr_retention_months": 6})),
    )
    .await;
    expect(&reply, StatusCode::OK, "PATCH");
    assert_eq!(reply.body["default_country"], "DE");
    assert_eq!(reply.body["timezone"], "Europe/Rome");

    assert_eq!(
        get_tenant_smtp(&beta.db).await.unwrap().unwrap(),
        smtp_before
    );
    assert_eq!(get_settings(&beta.db).await.unwrap(), settings_before);
    assert_eq!(settings_before.default_country, "FR");
    assert_eq!(
        get_settings(&cfx.acme().db).await.unwrap().default_country,
        "DE"
    );
}

// --- OpenAPI ---

#[tokio::test]
async fn openapi_lists_settings_routes() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _, _) in matrix() {
        let operation = &document["paths"][uri][method.to_lowercase()];
        assert!(operation.is_object(), "{method} {uri} assente");
        let responses = operation["responses"].as_object().unwrap();
        for status in ["401", "403", "429"] {
            assert!(
                responses.contains_key(status),
                "{method} {uri} senza {status}"
            );
        }
    }
    assert!(document["paths"]["/api/v1/settings/recordings"].is_object());
    let schemas = &document["components"]["schemas"];
    for name in [
        "Settings",
        "SettingsPatchBody",
        "SmtpInfo",
        "SmtpBody",
        "SmtpTestResult",
        "EmailTemplateInfo",
        "EmailTemplateBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    let properties = schemas["Settings"]["properties"].as_object().unwrap();
    assert_eq!(properties.len(), 6);
    assert!(properties.keys().all(|key| !key.starts_with("recording_")));
    assert_eq!(
        schemas["SmtpBody"]["properties"]["password"]["writeOnly"],
        true
    );
    assert!(schemas["SmtpInfo"]["properties"].get("password").is_none());
    // Gli schemi d'archivio non entrano nel documento.
    assert!(schemas.get("TenantSettings").is_none());
    assert!(schemas.get("SmtpSettings").is_none());
}
