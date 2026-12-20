//! Fixture comune dei test v1 della configurazione del tenant (Fase 4, pezzo
//! 7a, Ruling P8 e P1 del preflight): stato con la cartella della
//! configurazione, tenant `acme` e `beta`, sessioni, applicazioni con le loro
//! voci e il token, richieste JSON alla v1, voci d'audit e conteggio delle
//! notifiche di reload. La usano i file `api_v1_*` nuovi del pezzo (Task 2-7);
//! i file esistenti restano con le loro fixture.
//!
//! Sta in `common/` ma si dichiara in `main.rs` con `#[path]`: `common/mod.rs`
//! è incluso anche dal binario `ui_server_fn_access`, che non ha i moduli di
//! `it` da cui questa fixture prende `fixture`, `cookie_of` e
//! `app_with_token`.

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_users::cookie_of;
use crate::users_service::{Fx, add_user, fixture};

use axum::Router;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::audit::{self, AuditEntry};
use yggdrasil_server::{AppState, TenantContext};

/// Stato con MongoDB del pool e la cartella della configurazione, `acme`
/// (con ruoli, utenti e telefonia migrati, da `users_service::fixture`) e
/// `beta` (attivo, stesse migrazioni).
pub(crate) struct ConfigFx {
    pub fx: Fx,
    pub beta: TenantContext,
}

impl ConfigFx {
    pub(crate) fn state(&self) -> &AppState {
        &self.fx.state
    }

    pub(crate) fn acme(&self) -> &TenantContext {
        &self.fx.tenant
    }

    /// Router della v1 sullo stato di adesso: va ricostruito dopo aver
    /// cambiato lo stato (per esempio `state.hotdesk.backend` con un AstDB
    /// finto).
    pub(crate) fn router(&self) -> Router {
        yggdrasil_server::api_v1::router(self.fx.state.clone())
    }

    /// Router della v1 come `router`, con lo strato di `ClientAddr` (`x-test-ip`,
    /// come in `firmware_api`): le scritture della piattaforma lo vogliono. Un
    /// valore in `x-test-ip` diverso da [`TEST_IP`] si manda con `send_raw`;
    /// senza l'intestazione il client manca e la scrittura è 403. La variante
    /// senza strato è `router`.
    pub(crate) fn router_with_client(&self) -> Router {
        with_client_layer(self.router())
    }

    /// Cookie di un nuovo amministratore della piattaforma (nome utente
    /// diverso a ogni chiamata), da dare come `Auth::Cookie` alle rotte
    /// `/api/v1/platform/…` e alle rotte interne `/platform/…` del pannello.
    pub(crate) async fn platform_cookie(&self) -> String {
        self.platform_admin().await.1
    }

    /// Come `platform_cookie`, con l'id dell'amministratore (l'attore
    /// dell'audit della piattaforma).
    pub(crate) async fn platform_admin(&self) -> (String, String) {
        let control = self.fx.state.mongo.control();
        let username = format!("piattaforma-{}", uuid::Uuid::new_v4().simple());
        let admin = create_platform_admin(&control, "Root", &username, None, "password123")
            .await
            .unwrap();
        let session = create_session(
            &control,
            PLATFORM_SESSIONS_COLLECTION,
            &admin.admin_id,
            Duration::from_secs(3600),
        )
        .await
        .unwrap();
        let jar = SignedCookieJar::new(self.fx.state.key.clone()).add(Cookie::new(
            PLATFORM_SESSION_COOKIE_NAME.to_string(),
            session.token,
        ));
        let cookie = jar
            .into_response()
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap()
            .to_string();
        (admin.admin_id, cookie)
    }

    /// Sessione di un nuovo utente di `acme` con i ruoli `roles`.
    pub(crate) async fn session(&self, username: &str, roles: &[&str]) -> Auth {
        let id = add_user(&self.fx, username, roles).await;
        Auth::Cookie(cookie_of(&self.fx, &id).await)
    }

    /// Sessione di un nuovo amministratore di `acme` (`tenant-admin`, senza
    /// i dati personali) e il suo id utente, che è l'attore dell'audit.
    pub(crate) async fn admin(&self) -> (String, Auth) {
        let username = format!("amministratore-{}", uuid::Uuid::new_v4().simple());
        let id = add_user(&self.fx, &username, &["tenant-admin"]).await;
        let auth = Auth::Cookie(cookie_of(&self.fx, &id).await);
        (id, auth)
    }

    /// Applicazione di `acme` con le voci `grants` e un suo token.
    pub(crate) async fn app(&self, name: &str, grants: &[(Module, Level)]) -> App {
        let (id, _, token) = app_with_token(&self.fx, name, grants).await;
        App {
            actor: audit::application_actor(&id),
            id,
            auth: Auth::Bearer(token),
        }
    }

    /// Voci d'audit di `acme` con l'azione `action`, dalla più vecchia.
    pub(crate) async fn audit(&self, action: &str) -> Vec<AuditEntry> {
        audit::list(&self.fx.tenant.db)
            .await
            .unwrap()
            .into_iter()
            .filter(|entry| entry.action == action)
            .collect()
    }

    /// Tutte le voci d'audit di `acme`, per cercare un segreto ovunque.
    pub(crate) async fn audit_all(&self) -> Vec<AuditEntry> {
        audit::list(&self.fx.tenant.db).await.unwrap()
    }
}

/// Indirizzo del client che `with_client_layer` mette in `ClientAddr` quando la
/// richiesta non porta un suo `x-test-ip`.
pub(crate) const TEST_IP: &str = "127.0.0.1";

/// `router` con lo strato di `ClientAddr` dei test: l'IP è quello di
/// `x-test-ip` (come in `firmware_api`), assente l'intestazione nessun
/// `ClientAddr`, come senza lo strato di `run`. Vale per ogni router, v1,
/// pannello o completo.
pub(crate) fn with_client_layer(router: Router) -> Router {
    router.layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            let client = request
                .headers()
                .get("x-test-ip")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<std::net::IpAddr>().ok());
            if let Some(client) = client {
                request
                    .extensions_mut()
                    .insert(yggdrasil_server::ClientAddr(client));
            }
            next.run(request).await
        },
    ))
}

/// Log del processo di prova, per cercarci i segreti che non devono esserci.
#[derive(Clone, Default)]
pub(crate) struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl LogCapture {
    /// Tutto ciò che il processo ha scritto nel log finora.
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Sottoscrittore globale del processo di prova (livello `TRACE`, senza
/// colori), installato una volta sola: raccoglie anche i compiti avviati dal
/// router. Si chiama all'inizio di ogni test che cerca un segreto nel log;
/// più chiamate danno lo stesso `LogCapture`.
pub(crate) fn capture_logs() -> LogCapture {
    static CAPTURE: OnceLock<LogCapture> = OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = LogCapture::default();
            let writer = capture.clone();
            // Lo stesso filtro dei driver del server (`main.rs`).
            use tracing_subscriber::Layer as _;
            use tracing_subscriber::layer::SubscriberExt as _;
            let subscriber = tracing_subscriber::registry().with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(move || writer.clone())
                    .with_filter(tracing::level_filters::LevelFilter::TRACE)
                    .with_filter(yggdrasil_server::logging::without_driver_text()),
            );
            tracing::subscriber::set_global_default(subscriber)
                .expect("un solo subscriber globale per processo di prova");
            capture
        })
        .clone()
}

/// `acme` e `beta` pronti.
pub(crate) async fn config_fixture() -> ConfigFx {
    let fx = fixture().await;
    let slug = TenantSlug::parse("beta").unwrap();
    fx.state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "beta".to_string(),
            display_name: "beta".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = fx.state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &yggdrasil_auth::user::USER_MIGRATIONS)
        .await
        .unwrap();
    ConfigFx {
        fx,
        beta: TenantContext { slug, db },
    }
}

/// Applicazione di prova: id, attore dell'audit (`applicazione:<id>`) e
/// credenziale.
pub(crate) struct App {
    pub id: String,
    pub actor: String,
    pub auth: Auth,
}

/// Credenziale di una richiesta.
#[derive(Clone)]
pub(crate) enum Auth {
    None,
    Cookie(String),
    Bearer(String),
}

/// Risposta di una richiesta alla v1; il corpo è `null` se non è JSON (per
/// esempio un 204).
pub(crate) struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    /// `error.code`, o `""`.
    pub(crate) fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    /// `error.field`, se c'è.
    pub(crate) fn field(&self) -> Option<&str> {
        self.body["error"]["field"].as_str()
    }

    /// `error.users` (solo `in_use`), vuoto se assente.
    pub(crate) fn users(&self) -> Vec<String> {
        self.body["error"]["users"]
            .as_array()
            .map(|users| {
                users
                    .iter()
                    .filter_map(|user| user.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Richiesta con il corpo JSON facoltativo.
pub(crate) async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    auth: &Auth,
    body: Option<Value>,
) -> Reply {
    send_raw(
        router,
        method,
        uri,
        auth,
        &[],
        body.map(|body| body.to_string()),
    )
    .await
}

/// Come [`send`], con intestazioni in più (per esempio
/// `Yggdrasil-Tenant`) e il corpo così com'è (anche JSON rotto).
pub(crate) async fn send_raw(
    router: &Router,
    method: &str,
    uri: &str,
    auth: &Auth,
    headers: &[(&str, &str)],
    body: Option<String>,
) -> Reply {
    let mut request = Request::builder().method(method).uri(uri);
    match auth {
        Auth::None => {}
        Auth::Cookie(cookie) => request = request.header(header::COOKIE, cookie),
        Auth::Bearer(token) => {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        }
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from(body)
        }
        None => axum::body::Body::empty(),
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Reply {
        status,
        headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

/// Attesa oltre la quale una notifica di reload non arriva più: le
/// scritture notificano prima di rispondere, questo è solo un margine.
const RELOAD_WAIT: Duration = Duration::from_millis(200);

/// Toglie un file generato (`queues.conf`): la prossima generazione lo
/// riscrive e notifica il reload. Il reload parte solo se un file cambia
/// (revisione del codice, T-01): così una prova vede che la generazione c'è
/// stata anche quando la scrittura non cambia la configurazione.
pub(crate) fn expect_regeneration(state: &AppState) {
    let _ = std::fs::remove_file(state.asterisk_config_dir.join("queues.conf"));
}

/// C'è stata almeno una notifica di reload (consumata qui). «Nessuna
/// notifica» si prova con questa; «una notifica sola» con
/// [`ReloadCounter`], perché `Notify` tiene al più un permesso e due
/// notifiche di fila qui sembrano una.
pub(crate) async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(RELOAD_WAIT, state.asterisk_reload.notified())
        .await
        .is_ok()
}

/// Conta le notifiche di reload dal momento in cui parte (Ruling P1): un
/// compito resta in ascolto su `asterisk_reload` e conta ogni risveglio. Una
/// seconda notifica arrivata mentre il compito non ascolta resta come
/// permesso di `Notify` e si conta al giro dopo: il contatore distingue
/// zero, una e più di una rigenerazione.
pub(crate) struct ReloadCounter {
    count: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl ReloadCounter {
    /// Scarta una notifica rimasta dalla preparazione del test, poi si mette
    /// in ascolto prima di tornare.
    pub(crate) async fn start(state: &AppState) -> Self {
        let _ =
            tokio::time::timeout(Duration::from_millis(10), state.asterisk_reload.notified()).await;
        let count = Arc::new(AtomicUsize::new(0));
        let notify = state.asterisk_reload.clone();
        let counted = count.clone();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let mut ready = Some(ready_tx);
            loop {
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if let Some(ready) = ready.take() {
                    let _ = ready.send(());
                }
                notified.await;
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        let _ = ready_rx.await;
        Self { count, task }
    }

    /// Notifiche contate dopo un margine per quelle ancora in volo.
    pub(crate) async fn settled(&self) -> usize {
        tokio::time::sleep(RELOAD_WAIT).await;
        self.count.load(Ordering::SeqCst)
    }
}

impl Drop for ReloadCounter {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// La fixture stessa: due tenant, credenziali, richieste, audit e
/// contatore (che deve vedere due notifiche di fila come due).
#[tokio::test]
async fn config_fixture_works() {
    let cfx = config_fixture().await;
    assert_eq!(cfx.acme().slug.as_str(), "acme");
    assert_eq!(cfx.beta.slug.as_str(), "beta");
    let router = cfx.router();

    let (admin_id, admin) = cfx.admin().await;
    let reply = send(&router, "GET", "/api/v1/users?limit=1", &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let viewer = cfx.session("senza-moduli", &[]).await;
    let reply = send(&router, "GET", "/api/v1/users", &viewer, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");
    assert_eq!(reply.field(), None);
    assert!(reply.users().is_empty());
    let reply = send(&router, "GET", "/api/v1/users", &Auth::None, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(reply.headers.contains_key(header::WWW_AUTHENTICATE));

    let app = cfx.app("prova", &[(Module::Contacts, Level::Elenco)]).await;
    assert_eq!(app.actor, format!("applicazione:{}", app.id));
    let reply = send(&router, "GET", "/api/v1/contacts", &app.auth, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = send_raw(
        &router,
        "GET",
        "/api/v1/contacts",
        &app.auth,
        &[("Yggdrasil-Tenant", "beta")],
        None,
    )
    .await;
    assert_eq!(reply.code(), "tenant_mismatch");

    audit::record(&cfx.acme().db, &admin_id, "prova.azione", "soggetto")
        .await
        .unwrap();
    let entries = cfx.audit("prova.azione").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, admin_id);
    assert!(!cfx.audit_all().await.is_empty());

    // Contatore: una notifica lasciata prima della partenza non conta,
    // nessuna notifica è 0, due di fila sono 2.
    cfx.state().asterisk_reload.notify_one();
    let counter = ReloadCounter::start(cfx.state()).await;
    assert_eq!(counter.settled().await, 0);
    cfx.state().asterisk_reload.notify_one();
    cfx.state().asterisk_reload.notify_one();
    assert_eq!(counter.settled().await, 2);
    drop(counter);
    assert!(!reload_notified(cfx.state()).await);
    cfx.state().asterisk_reload.notify_one();
    assert!(reload_notified(cfx.state()).await);
}

/// Gli aiuti della piattaforma: il cookie vale per le rotte della
/// piattaforma, lo strato di `ClientAddr` c'è solo se la richiesta porta
/// `x-test-ip`, il log si cattura una volta sola.
#[tokio::test]
async fn platform_helpers_work() {
    let capture = capture_logs();
    let again = capture_logs();
    tracing::info!("riga di prova del log catturato");
    assert!(capture.text().contains("riga di prova del log catturato"));
    assert!(again.text().contains("riga di prova del log catturato"));

    let cfx = config_fixture().await;
    let (admin_id, cookie) = cfx.platform_admin().await;
    assert!(!admin_id.is_empty());
    let auth = Auth::Cookie(cookie);
    let uri = "/api/v1/platform/tenants/acme/roles";
    let reply = send(&cfx.router(), "GET", uri, &auth, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let second = cfx.platform_cookie().await;
    assert_ne!(second, "");
    // Una richiesta con `x-test-ip` passa dallo strato, una senza no: il
    // router con lo strato lascia comunque passare le letture.
    let client = cfx.router_with_client();
    let reply = send_raw(&client, "GET", uri, &auth, &[("x-test-ip", TEST_IP)], None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = send(&client, "GET", uri, &auth, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}
