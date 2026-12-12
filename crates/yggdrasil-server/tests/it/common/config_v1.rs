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
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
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
