//! Esportazione CSV del registro chiamate (Fase 2, pezzo 6, Task 6):
//! `GET /{tenant}/cdr/export`. MongoDB è reale.

use crate::common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::services::audit::{AUDIT_COLLECTION, AuditEntry};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::cdr::record::{
    CDR_COLLECTION, CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step,
};
use yggdrasil_telephony::cdr::store::insert_record;

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
    tenant: TenantContext,
}

async fn add_tenant(state: &AppState, slug: &str) -> TenantContext {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    TenantContext { slug, db }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: HotDesk::new(None),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir,
        asterisk_data_dir: dir.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let tenant = add_tenant(&state, "acme").await;
    Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
        tenant,
    }
}

fn app(state: &AppState) -> Router {
    Router::new().merge(yggdrasil_server::cdr::rest::router(state.clone()))
}

/// Cookie di un utente con i soli permessi `grants`.
async fn cookie_for(
    state: &AppState,
    slug: &str,
    user: &str,
    grants: &[(Module, Level)],
) -> String {
    let tenant = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&tenant);
    let role = format!("role-{user}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &tenant, user, vec![role])
        .await
        .unwrap();
    common::ensure_user(&db, user).await;
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ),
    );
    use axum::response::IntoResponse;
    jar.into_response()
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn request(uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

async fn audit(f: &Fixture) -> Vec<AuditEntry> {
    f.tenant
        .db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

fn party(kind: PartyKind, number: &str, name: &str) -> Party {
    Party {
        kind,
        number: number.to_string(),
        name: Some(name.to_string()),
        e164: matches!(kind, PartyKind::External).then(|| number.to_string()),
        country: matches!(kind, PartyKind::External).then(|| "IT".to_string()),
        contact: None,
    }
}

fn record(id: &str, started_ms: i64, direction: Direction, caller: Party) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: Some(DateTime::from_millis(started_ms + 4_000)),
        ended_at: DateTime::from_millis(started_ms + 60_000),
        total_ms: 60_000,
        talk_ms: 56_000,
        direction,
        caller,
        callee: party(PartyKind::Extension, "201", "Anna"),
        outcome: OutcomeKind::Answered,
        answered_by: Some("201".to_string()),
        incomplete: false,
        steps: vec![Step {
            offset_ms: 0,
            kind: "ivr".to_string(),
            subject: "Principale".to_string(),
            subject_kind: PartyKind::TenantNumber,
            outcome: None,
            duration_ms: None,
            detail: None,
            from: None,
            name: None,
        }],
        search_numbers: vec!["+393331234567".to_string()],
        search_extensions: vec!["201".to_string()],
    }
}

/// 2026-06-15 10:00 UTC.
const JUNE_15: i64 = 1_781_517_600_000;

#[tokio::test]
async fn export_masks_numbers_and_names_without_personal_data() {
    let f = fixture().await;
    let app = app(&f.state);
    insert_record(
        &f.tenant.db,
        &record(
            "1.1",
            JUNE_15,
            Direction::Inbound,
            party(
                PartyKind::External,
                "+393331234567",
                "=HYPERLINK(\"http://x\")",
            ),
        ),
    )
    .await
    .unwrap();
    let plain = cookie_for(&f.state, "acme", "plain", &[(Module::Cdr, Level::Lettura)]).await;
    let (status, headers, body) = send(&app, request("/acme/cdr/export", &plain)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "text/csv; charset=utf-8"
    );
    assert!(body.starts_with('\u{feff}'));
    assert!(!body.contains("3331234567"), "{body}");
    assert!(!body.contains("HYPERLINK"), "{body}");
    assert!(body.contains("'+39 333 ••• •567"), "{body}");
    assert!(body.contains("IVR Principale → interno 201"), "{body}");

    let personal = cookie_for(
        &f.state,
        "acme",
        "personal",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let (_, _, body) = send(&app, request("/acme/cdr/export", &personal)).await;
    assert!(body.contains("'+39 3331234567"), "{body}");
    // Il nome ostile, completo, resta neutralizzato.
    assert!(body.contains("\"'=HYPERLINK(\"\"http://x\"\")\""), "{body}");
}

#[tokio::test]
async fn export_over_limit_is_rejected_before_streaming() {
    let f = fixture().await;
    let app = app(&f.state);
    let template = record(
        "x",
        JUNE_15,
        Direction::Inbound,
        party(PartyKind::External, "+393331234567", "Rossi"),
    );
    let collection = f.tenant.db.collection::<CdrRecord>(CDR_COLLECTION);
    for chunk in 0..11 {
        let batch: Vec<CdrRecord> = (0..10_000)
            .map(|i| CdrRecord {
                id: format!("bulk-{chunk}-{i}"),
                ..template.clone()
            })
            .collect();
        collection.insert_many(batch).await.unwrap();
    }
    let cookie = cookie_for(&f.state, "acme", "u", &[(Module::Cdr, Level::Lettura)]).await;
    let (status, headers, body) = send(&app, request("/acme/cdr/export", &cookie)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("restringere i filtri"), "{body}");
    assert!(headers.get(header::CONTENT_DISPOSITION).is_none());
    assert!(audit(&f).await.is_empty());
    // Un filtro che restringe passa.
    let (status, _, _) = send(
        &app,
        request("/acme/cdr/export?direction=outbound", &cookie),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn export_is_audited_with_filters_and_rows() {
    let f = fixture().await;
    let app = app(&f.state);
    for (index, direction) in [Direction::Inbound, Direction::Outbound, Direction::Inbound]
        .into_iter()
        .enumerate()
    {
        insert_record(
            &f.tenant.db,
            &record(
                &format!("c{index}"),
                JUNE_15 + index as i64 * 1000,
                direction,
                party(PartyKind::External, "+393331234567", "Rossi"),
            ),
        )
        .await
        .unwrap();
    }
    let cookie = cookie_for(
        &f.state,
        "acme",
        "auditor",
        &[(Module::Cdr, Level::Lettura)],
    )
    .await;
    let (status, headers, body) = send(
        &app,
        request(
            "/acme/cdr/export?from=2026-06-15&to=2026-06-15&direction=inbound",
            &cookie,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        headers.get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"registro-chiamate-acme-2026-06-15-2026-06-15.csv\""
    );
    // Intestazione e due chiamate in entrata.
    assert_eq!(body.matches("\r\n").count(), 3, "{body}");
    let entries = audit(&f).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, "auditor");
    assert_eq!(entries[0].action, "cdr.export");
    assert!(
        entries[0].subject.contains("righe=2"),
        "{}",
        entries[0].subject
    );
    assert!(
        entries[0].subject.contains("direzione=inbound"),
        "{}",
        entries[0].subject
    );
    assert!(!entries[0].subject.contains("3331234567"));
    // Senza date il nome del file lo dice.
    let (_, headers, _) = send(&app, request("/acme/cdr/export", &cookie)).await;
    assert_eq!(
        headers.get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"registro-chiamate-acme-tutto.csv\""
    );
    // Parametri non validi: 422, nessuna nuova voce di audit.
    let (status, _, _) = send(&app, request("/acme/cdr/export?from=ieri", &cookie)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(audit(&f).await.len(), 2);
    // Il filtro per numero c'è nell'audit, il numero cercato no.
    assert!(
        entries[0].subject.contains("numero=no"),
        "{}",
        entries[0].subject
    );
    let (status, _, body) =
        send(&app, request("/acme/cdr/export?number=3331234567", &cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries = audit(&f).await;
    assert_eq!(entries.len(), 3);
    let searched: Vec<_> = entries
        .iter()
        .filter(|entry| entry.subject.contains("numero=sì"))
        .collect();
    assert_eq!(searched.len(), 1, "{entries:?}");
    for entry in &entries {
        assert!(!entry.subject.contains("333"), "{}", entry.subject);
    }
}

#[tokio::test]
async fn export_needs_cdr_read() {
    let f = fixture().await;
    let app = app(&f.state);
    let without = cookie_for(
        &f.state,
        "acme",
        "nobody",
        &[(Module::PersonalData, Level::Lettura)],
    )
    .await;
    let (status, _, _) = send(&app, request("/acme/cdr/export", &without)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = send(
        &app,
        Request::builder()
            .uri("/acme/cdr/export")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(audit(&f).await.is_empty());
}

#[tokio::test]
async fn export_cross_tenant_is_404() {
    let f = fixture().await;
    let other = add_tenant(&f.state, "other").await;
    let app = app(&f.state);
    insert_record(
        &f.tenant.db,
        &record(
            "1.1",
            JUNE_15,
            Direction::Inbound,
            party(PartyKind::External, "+393331234567", "Rossi"),
        ),
    )
    .await
    .unwrap();
    // Tenant che non esiste.
    let acme = cookie_for(&f.state, "acme", "u", &[(Module::Cdr, Level::Lettura)]).await;
    let (status, _, _) = send(&app, request("/ghost/cdr/export", &acme)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // La sessione di acme non vale su un altro tenant.
    let (status, _, _) = send(&app, request("/other/cdr/export", &acme)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Un utente dell'altro tenant esporta solo i propri record: nessuno.
    let outsider = cookie_for(
        &f.state,
        "other",
        "o",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let (status, _, body) = send(&app, request("/other/cdr/export", &outsider)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.matches("\r\n").count(), 1, "{body}");
    assert!(!body.contains("3331234567"));
    let entries: Vec<AuditEntry> = other
        .db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert!(audit(&f).await.is_empty());
}
