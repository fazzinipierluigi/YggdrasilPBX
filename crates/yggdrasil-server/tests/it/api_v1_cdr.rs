//! Storico chiamate nella v1 (`/api/v1/cdr`, spec Fase 4 §11.3): permessi
//! per rotta (200, 401, 403), cursore su `started_at` e `_id`, filtri con
//! istanti RFC 3339 (`to` escluso), dettaglio con il percorso e senza i
//! campi di ricerca, censura per sessione e applicazione (ricerca,
//! dettaglio, CSV), ricerca per numero che non fa da oracolo, esportazione
//! in streaming con audit e limite, isolamento dei tenant. Convertiti dai
//! casi della REST di prima (`cdr_export_api`); in coda la rotta interna del
//! pannello `GET /{tenant}/cdr/export`, con le date `AAAA-MM-GG` di prima.
//! Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_users::{cookie_of, signed};
use crate::common;
use crate::users_service::{Fx, add_role, add_user, fixture};

use axum::Router;
use axum::http::{HeaderMap, Request, StatusCode, header};
use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use serde_json::Value;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::TenantContext;
use yggdrasil_server::services::audit::{AUDIT_COLLECTION, AuditEntry};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::cdr::record::{
    CDR_COLLECTION, CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step,
};
use yggdrasil_telephony::cdr::store::insert_record;

/// 2026-06-15 10:00 UTC.
const JUNE_15: i64 = 1_781_517_600_000;
const HOUR: i64 = 3_600_000;

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
    fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
    fn field(&self) -> String {
        self.json()["error"]["field"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
    fn ids(&self) -> Vec<String> {
        self.json()["items"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect()
    }
}

async fn send(router: &Router, uri: &str, headers: &[(header::HeaderName, String)]) -> Reply {
    let mut request = Request::builder().method("GET").uri(uri);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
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
        text: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

fn v1(fx: &Fx) -> Router {
    yggdrasil_server::api_v1::router(fx.state.clone())
}

fn with_cookie(cookie: &str) -> Vec<(header::HeaderName, String)> {
    vec![(header::COOKIE, cookie.to_string())]
}

fn with_bearer(token: &str) -> Vec<(header::HeaderName, String)> {
    vec![(header::AUTHORIZATION, format!("Bearer {token}"))]
}

/// Cookie v1 di un utente di `acme` con i soli permessi `grants`.
async fn user_with(fx: &Fx, name: &str, grants: &[(Module, Level)]) -> String {
    let role = format!("ruolo-{name}");
    add_role(fx, &role, 10, grants).await;
    let id = add_user(fx, name, &[role.as_str()]).await;
    cookie_of(fx, &id).await
}

async fn audit(tenant: &TenantContext) -> Vec<AuditEntry> {
    tenant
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

fn external() -> Party {
    party(PartyKind::External, "+393331234567", "Rossi")
}

async fn insert(fx: &Fx, record: CdrRecord) {
    insert_record(&fx.tenant.db, &record).await.unwrap();
}

/// Un tenant in più, con le migrazioni della telefonia e dei ruoli.
async fn add_tenant(fx: &Fx, slug: &str) -> TenantContext {
    fx.state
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
    let db = fx.state.mongo.tenant(&slug);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    TenantContext { slug, db }
}

/// Cookie v1 di un utente del tenant `tenant` con i permessi `grants`.
async fn cookie_in(
    fx: &Fx,
    tenant: &TenantContext,
    user: &str,
    grants: &[(Module, Level)],
) -> String {
    let role = format!("role-{user}");
    tenant
        .db
        .collection::<Role>("roles")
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
    assign_roles(&fx.state.mongo, &tenant.slug, user, vec![role])
        .await
        .unwrap();
    common::ensure_user(&tenant.db, user).await;
    let session = yggdrasil_auth::session::create_session(
        &tenant.db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed(
        fx,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        yggdrasil_auth::session::session_cookie_value(&tenant.slug, &session.token),
    )
}

#[tokio::test]
async fn cdr_200_401_403_per_route() {
    let fx = fixture().await;
    insert(&fx, record("1.1", JUNE_15, Direction::Inbound, external())).await;
    let router = v1(&fx);
    let without = user_with(&fx, "senza", &[(Module::PersonalData, Level::Lettura)]).await;
    let elenco = user_with(&fx, "elenco", &[(Module::Cdr, Level::Elenco)]).await;
    let lettura = user_with(&fx, "lettura", &[(Module::Cdr, Level::Lettura)]).await;
    let (_, _, app_none) =
        app_with_token(&fx, "Altro", &[(Module::Contacts, Level::Lettura)]).await;
    let (_, _, app_cdr) = app_with_token(&fx, "Report", &[(Module::Cdr, Level::Lettura)]).await;

    for uri in ["/api/v1/cdr", "/api/v1/cdr/1.1", "/api/v1/cdr/export"] {
        let reply = send(&router, uri, &[]).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(reply.code(), "unauthenticated", "{uri}");
        for (who, headers) in [
            ("senza Cdr", with_cookie(&without)),
            ("Cdr: Elenco", with_cookie(&elenco)),
            ("app senza Cdr", with_bearer(&app_none)),
        ] {
            let reply = send(&router, uri, &headers).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri} {who}");
            assert_eq!(reply.code(), "forbidden", "{uri} {who}");
        }
        for (who, headers) in [
            ("Cdr: Lettura", with_cookie(&lettura)),
            ("app con Cdr", with_bearer(&app_cdr)),
        ] {
            let reply = send(&router, uri, &headers).await;
            assert_eq!(reply.status, StatusCode::OK, "{uri} {who}: {}", reply.text);
        }
    }
    // Nessuna esportazione rifiutata finisce nell'audit: solo le due riuscite.
    let exports = audit(&fx.tenant)
        .await
        .into_iter()
        .filter(|entry| entry.action == "cdr.export")
        .count();
    assert_eq!(exports, 2);

    // Ogni rotta dichiara `Cdr: Lettura`.
    for route in [
        "GET /api/v1/cdr",
        "GET /api/v1/cdr/{id}",
        "GET /api/v1/cdr/export",
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, Module::Cdr, "{route}");
        assert_eq!(declaration.level, Level::Lettura, "{route}");
    }
}

#[tokio::test]
async fn cdr_cursor_walks_all_records() {
    let fx = fixture().await;
    // Due record con lo stesso istante: l'ordine scende anche sull'`_id`.
    for (id, at) in [
        ("a", JUNE_15),
        ("b", JUNE_15 + HOUR),
        ("c", JUNE_15 + HOUR),
        ("d", JUNE_15 + 2 * HOUR),
        ("e", JUNE_15 + 3 * HOUR),
    ] {
        insert(&fx, record(id, at, Direction::Inbound, external())).await;
    }
    let cookie = user_with(&fx, "lettore", &[(Module::Cdr, Level::Lettura)]).await;
    let router = v1(&fx);
    let mut seen = Vec::new();
    let mut uri = "/api/v1/cdr?limit=2".to_string();
    let mut pages = 0;
    loop {
        let reply = send(&router, &uri, &with_cookie(&cookie)).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        pages += 1;
        seen.extend(reply.ids());
        match reply.json()["next_cursor"].as_str() {
            Some(cursor) => uri = format!("/api/v1/cdr?limit=2&cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(seen, vec!["e", "d", "c", "b", "a"]);
    assert_eq!(pages, 3);

    let reply = send(&router, "/api/v1/cdr?cursor=@@", &with_cookie(&cookie)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.text);
    assert_eq!(
        (reply.code(), reply.field()),
        ("validation".into(), "cursor".into())
    );
    // Una chiave leggibile ma non dello storico.
    let bad = yggdrasil_server::api_v1::Cursor::encode("senza-separatore");
    let reply = send(
        &router,
        &format!("/api/v1/cdr?cursor={bad}"),
        &with_cookie(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.text);
    assert_eq!(reply.field(), "cursor");
    let reply = send(&router, "/api/v1/cdr?limit=0", &with_cookie(&cookie)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.field(), "limit");
}

#[tokio::test]
async fn cdr_rfc3339_filters() {
    let fx = fixture().await;
    insert(
        &fx,
        record("prima", JUNE_15 - HOUR, Direction::Inbound, external()),
    )
    .await;
    insert(
        &fx,
        record("inizio", JUNE_15, Direction::Inbound, external()),
    )
    .await;
    insert(
        &fx,
        record("mezzo", JUNE_15 + HOUR, Direction::Outbound, external()),
    )
    .await;
    let mut busy = record("fine", JUNE_15 + 2 * HOUR, Direction::Inbound, external());
    busy.outcome = OutcomeKind::Busy;
    insert(&fx, busy).await;
    let cookie = user_with(&fx, "lettore", &[(Module::Cdr, Level::Lettura)]).await;
    let router = v1(&fx);
    let get = |uri: String| {
        let router = router.clone();
        let cookie = cookie.clone();
        async move { send(&router, &uri, &with_cookie(&cookie)).await }
    };

    // `from` compreso, `to` escluso.
    let reply = get("/api/v1/cdr?from=2026-06-15T10:00:00Z&to=2026-06-15T12:00:00Z".into()).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.ids(), vec!["mezzo", "inizio"]);
    // Lo stesso istante con un altro fuso.
    let reply =
        get("/api/v1/cdr?from=2026-06-15T12:00:00%2B02:00&to=2026-06-15T14:00:00%2B02:00".into())
            .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.ids(), vec!["mezzo", "inizio"]);
    // Direzione ed esito.
    let reply = get("/api/v1/cdr?direction=outbound".into()).await;
    assert_eq!(reply.ids(), vec!["mezzo"]);
    let reply = get("/api/v1/cdr?outcome=busy".into()).await;
    assert_eq!(reply.ids(), vec!["fine"]);
    let reply = get("/api/v1/cdr?direction=inbound&outcome=answered".into()).await;
    assert_eq!(reply.ids(), vec!["inizio", "prima"]);

    // Una data senza ora non è un istante RFC 3339: 400 sul campo.
    for (query, field) in [
        ("from=2026-12-01", "from"),
        ("to=2026-12-01", "to"),
        ("from=2026-06-15T10:00:00", "from"),
        ("to=ieri", "to"),
        ("direction=entrata", "direction"),
        ("outcome=perso", "outcome"),
    ] {
        for path in ["/api/v1/cdr", "/api/v1/cdr/export"] {
            let reply = get(format!("{path}?{query}")).await;
            assert_eq!(
                reply.status,
                StatusCode::BAD_REQUEST,
                "{path}?{query}: {}",
                reply.text
            );
            assert_eq!(reply.code(), "validation", "{path}?{query}");
            assert_eq!(reply.field(), field, "{path}?{query}");
        }
    }
    // L'esportazione usa gli stessi filtri.
    let reply = get(
        "/api/v1/cdr/export?from=2026-06-15T10:00:00Z&to=2026-06-15T12:00:00Z&direction=inbound"
            .into(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.text.matches("\r\n").count(), 2, "{}", reply.text);
}

#[tokio::test]
async fn cdr_detail_has_steps_and_no_search_fields() {
    let fx = fixture().await;
    insert(&fx, record("1.1", JUNE_15, Direction::Inbound, external())).await;
    let cookie = user_with(
        &fx,
        "privacy",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let router = v1(&fx);

    let list = send(&router, "/api/v1/cdr", &with_cookie(&cookie)).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    let item = &list.json()["items"][0];
    assert_eq!(item["id"], "1.1");
    assert!(item.get("steps").is_none(), "{item}");

    let detail = send(&router, "/api/v1/cdr/1.1", &with_cookie(&cookie)).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.text);
    let body = detail.json();
    assert_eq!(body["steps"][0]["kind"], "ivr");
    assert_eq!(body["steps"][0]["subject"], "Principale");
    assert_eq!(body["steps"][0]["subject_kind"], "tenant_number");

    for value in [item, &body] {
        assert!(value.get("search_numbers").is_none(), "{value}");
        assert!(value.get("search_extensions").is_none(), "{value}");
        assert!(value.get("_id").is_none(), "{value}");
        assert_eq!(value["started_at"], "2026-06-15T10:00:00Z");
        assert_eq!(value["answered_at"], "2026-06-15T10:00:04Z");
        assert_eq!(value["ended_at"], "2026-06-15T10:01:00Z");
        assert_eq!(value["total_ms"], 60_000);
        assert_eq!(value["talk_ms"], 56_000);
        assert_eq!(value["direction"], "inbound");
        assert_eq!(value["outcome"], "answered");
        assert_eq!(value["answered_by"], "201");
        assert_eq!(value["incomplete"], false);
        assert_eq!(value["caller"]["kind"], "external");
        assert_eq!(value["caller"]["number"], "+39 3331234567");
        assert_eq!(value["caller"]["e164"], "+393331234567");
        assert_eq!(value["callee"]["number"], "201");
        assert_eq!(value["callee"]["name"], "Anna");
    }

    let missing = send(&router, "/api/v1/cdr/non-esiste", &with_cookie(&cookie)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.code(), "not_found");
}

/// Un'applicazione con `Cdr: Lettura` senza `PersonalData` vede i numeri
/// esterni mascherati nella ricerca, nel dettaglio e nel CSV; con
/// `PersonalData: Lettura` completi.
#[tokio::test]
async fn app_without_personal_data_sees_masked_cdr() {
    let fx = fixture().await;
    let mut hostile = record(
        "1.1",
        JUNE_15,
        Direction::Inbound,
        party(
            PartyKind::External,
            "+393331234567",
            "=HYPERLINK(\"http://x\")",
        ),
    );
    hostile.steps.push(Step {
        offset_ms: 1_000,
        kind: "ivr".to_string(),
        subject: "Principale".to_string(),
        subject_kind: PartyKind::TenantNumber,
        outcome: None,
        duration_ms: None,
        detail: Some("numero +393339876543".to_string()),
        from: None,
        name: None,
    });
    insert(&fx, hostile).await;
    let router = v1(&fx);
    let (_, _, masked) = app_with_token(&fx, "Report", &[(Module::Cdr, Level::Lettura)]).await;
    let (_, _, full) = app_with_token(
        &fx,
        "Privacy",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;

    let list = send(&router, "/api/v1/cdr", &with_bearer(&masked)).await;
    let detail = send(&router, "/api/v1/cdr/1.1", &with_bearer(&masked)).await;
    let csv = send(&router, "/api/v1/cdr/export", &with_bearer(&masked)).await;
    for reply in [&list, &detail, &csv] {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        assert!(!reply.text.contains("3331234567"), "{}", reply.text);
        assert!(!reply.text.contains("3339876543"), "{}", reply.text);
        assert!(!reply.text.contains("HYPERLINK"), "{}", reply.text);
    }
    assert_eq!(
        list.json()["items"][0]["caller"]["number"],
        "+39 333 ••• •567"
    );
    assert_eq!(list.json()["items"][0]["caller"]["e164"], Value::Null);
    assert_eq!(detail.json()["caller"]["number"], "+39 333 ••• •567");
    assert!(csv.text.starts_with('\u{feff}'), "{}", csv.text);
    assert!(csv.text.contains("'+39 333 ••• •567"), "{}", csv.text);
    assert!(
        csv.text.contains("IVR Principale → interno 201"),
        "{}",
        csv.text
    );
    assert_eq!(
        csv.headers.get(header::CONTENT_TYPE).unwrap(),
        "text/csv; charset=utf-8"
    );

    let list = send(&router, "/api/v1/cdr", &with_bearer(&full)).await;
    assert_eq!(
        list.json()["items"][0]["caller"]["number"],
        "+39 3331234567"
    );
    let detail = send(&router, "/api/v1/cdr/1.1", &with_bearer(&full)).await;
    assert!(detail.text.contains("3339876543"), "{}", detail.text);
    let csv = send(&router, "/api/v1/cdr/export", &with_bearer(&full)).await;
    assert!(csv.text.contains("'+39 3331234567"), "{}", csv.text);
    // Il nome ostile, completo, resta neutralizzato.
    assert!(
        csv.text.contains("\"'=HYPERLINK(\"\"http://x\"\")\""),
        "{}",
        csv.text
    );
}

/// Senza `PersonalData` la ricerca per numero guarda solo gli interni: un
/// numero esterno non trova nulla, quindi non dice se ha chiamato.
#[tokio::test]
async fn cdr_number_search_is_not_an_oracle() {
    let fx = fixture().await;
    insert(&fx, record("1.1", JUNE_15, Direction::Inbound, external())).await;
    let router = v1(&fx);
    let (_, _, masked) = app_with_token(&fx, "Report", &[(Module::Cdr, Level::Lettura)]).await;
    let (_, _, full) = app_with_token(
        &fx,
        "Privacy",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    for number in ["3331234567", "%2B393331234567", "567"] {
        for path in ["/api/v1/cdr", "/api/v1/cdr/export"] {
            let reply = send(
                &router,
                &format!("{path}?number={number}"),
                &with_bearer(&masked),
            )
            .await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
            if path == "/api/v1/cdr" {
                assert!(reply.ids().is_empty(), "{number}: {}", reply.text);
            } else {
                assert_eq!(
                    reply.text.matches("\r\n").count(),
                    1,
                    "{number}: {}",
                    reply.text
                );
            }
        }
    }
    // L'interno si trova.
    let reply = send(&router, "/api/v1/cdr?number=201", &with_bearer(&masked)).await;
    assert_eq!(reply.ids(), vec!["1.1"]);
    // Con i dati personali anche il numero esterno.
    let reply = send(
        &router,
        "/api/v1/cdr?number=3331234567",
        &with_bearer(&full),
    )
    .await;
    assert_eq!(reply.ids(), vec!["1.1"]);
}

#[tokio::test]
async fn cdr_export_audit_actor_is_application() {
    let fx = fixture().await;
    insert(&fx, record("1.1", JUNE_15, Direction::Inbound, external())).await;
    let router = v1(&fx);
    let (app_id, _, token) = app_with_token(&fx, "Report", &[(Module::Cdr, Level::Lettura)]).await;
    let reply = send(
        &router,
        "/api/v1/cdr/export?number=201",
        &with_bearer(&token),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let entries: Vec<_> = audit(&fx.tenant)
        .await
        .into_iter()
        .filter(|entry| entry.action == "cdr.export")
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, format!("applicazione:{app_id}"));
    assert!(
        entries[0].subject.contains("righe=1"),
        "{}",
        entries[0].subject
    );
    assert!(
        entries[0].subject.contains("numero=sì"),
        "{}",
        entries[0].subject
    );
    assert!(
        !entries[0].subject.contains("201"),
        "{}",
        entries[0].subject
    );
    // Le ricerche non scrivono audit.
    send(&router, "/api/v1/cdr", &with_bearer(&token)).await;
    send(&router, "/api/v1/cdr/1.1", &with_bearer(&token)).await;
    assert_eq!(
        audit(&fx.tenant)
            .await
            .iter()
            .filter(|e| e.action.starts_with("cdr."))
            .count(),
        1
    );
}

#[tokio::test]
async fn cdr_export_over_limit_422() {
    let fx = fixture().await;
    let template = record("x", JUNE_15, Direction::Inbound, external());
    let collection = fx.tenant.db.collection::<CdrRecord>(CDR_COLLECTION);
    for chunk in 0..11 {
        let batch: Vec<CdrRecord> = (0..10_000)
            .map(|i| CdrRecord {
                id: format!("bulk-{chunk}-{i}"),
                ..template.clone()
            })
            .collect();
        collection.insert_many(batch).await.unwrap();
    }
    let cookie = user_with(&fx, "u", &[(Module::Cdr, Level::Lettura)]).await;
    let router = v1(&fx);
    let reply = send(&router, "/api/v1/cdr/export", &with_cookie(&cookie)).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text
    );
    assert_eq!(reply.code(), "validation");
    assert!(
        reply.text.contains("restringere i filtri"),
        "{}",
        reply.text
    );
    assert!(reply.headers.get(header::CONTENT_DISPOSITION).is_none());
    assert!(audit(&fx.tenant).await.is_empty());
    // Un filtro che restringe passa.
    let reply = send(
        &router,
        "/api/v1/cdr/export?direction=outbound",
        &with_cookie(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[tokio::test]
async fn export_is_audited_with_filters_and_rows() {
    let fx = fixture().await;
    for (index, direction) in [Direction::Inbound, Direction::Outbound, Direction::Inbound]
        .into_iter()
        .enumerate()
    {
        insert(
            &fx,
            record(
                &format!("c{index}"),
                JUNE_15 + index as i64 * 1000,
                direction,
                external(),
            ),
        )
        .await;
    }
    let role = "ruolo-auditor";
    add_role(&fx, role, 10, &[(Module::Cdr, Level::Lettura)]).await;
    let auditor = add_user(&fx, "auditor", &[role]).await;
    let cookie = cookie_of(&fx, &auditor).await;
    let router = v1(&fx);
    let reply = send(
        &router,
        "/api/v1/cdr/export?from=2026-06-15T00:00:00Z&to=2026-06-16T00:00:00Z&direction=inbound",
        &with_cookie(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(
        reply.headers.get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"registro-chiamate-acme-2026-06-15-2026-06-16.csv\""
    );
    // Intestazione e due chiamate in entrata.
    assert_eq!(reply.text.matches("\r\n").count(), 3, "{}", reply.text);
    let entries = audit(&fx.tenant).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, auditor);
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
    assert!(
        entries[0].subject.contains("numero=no"),
        "{}",
        entries[0].subject
    );
    // Senza date il nome del file lo dice.
    let reply = send(&router, "/api/v1/cdr/export", &with_cookie(&cookie)).await;
    assert_eq!(
        reply.headers.get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"registro-chiamate-acme-tutto.csv\""
    );
    // Parametri non validi: 400, nessuna nuova voce di audit.
    let reply = send(
        &router,
        "/api/v1/cdr/export?from=ieri",
        &with_cookie(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(audit(&fx.tenant).await.len(), 2);
    // Il filtro per numero c'è nell'audit, il numero cercato no.
    let reply = send(
        &router,
        "/api/v1/cdr/export?number=3331234567",
        &with_cookie(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let entries = audit(&fx.tenant).await;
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

/// Il tenant viene dalla credenziale: un altro tenant chiesto con
/// `Yggdrasil-Tenant` è 403, e l'utente di un altro tenant vede ed esporta
/// solo i propri record, con l'audit nel proprio database.
#[tokio::test]
async fn cdr_tenant_isolation() {
    let fx = fixture().await;
    let other = add_tenant(&fx, "other").await;
    insert(&fx, record("1.1", JUNE_15, Direction::Inbound, external())).await;
    let router = v1(&fx);
    let acme = user_with(&fx, "u", &[(Module::Cdr, Level::Lettura)]).await;
    for (wanted, uri) in [("ghost", "/api/v1/cdr/export"), ("other", "/api/v1/cdr")] {
        let mut headers = with_cookie(&acme);
        headers.push((
            header::HeaderName::from_static("yggdrasil-tenant"),
            wanted.to_string(),
        ));
        let reply = send(&router, uri, &headers).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{wanted}");
        assert_eq!(reply.code(), "tenant_mismatch", "{wanted}");
    }
    let outsider = cookie_in(
        &fx,
        &other,
        "o",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let reply = send(&router, "/api/v1/cdr", &with_cookie(&outsider)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert!(reply.ids().is_empty());
    let reply = send(&router, "/api/v1/cdr/1.1", &with_cookie(&outsider)).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = send(&router, "/api/v1/cdr/export", &with_cookie(&outsider)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.text.matches("\r\n").count(), 1, "{}", reply.text);
    assert!(!reply.text.contains("3331234567"));
    assert_eq!(audit(&other).await.len(), 1);
    assert!(audit(&fx.tenant).await.is_empty());
}

/// La rotta interna del pannello resta com'era: cookie, date `AAAA-MM-GG`
/// comprese, 422 con il campo, nome del file con le date.
#[tokio::test]
async fn panel_export_keeps_day_filters() {
    let fx = fixture().await;
    for (index, direction) in [Direction::Inbound, Direction::Outbound, Direction::Inbound]
        .into_iter()
        .enumerate()
    {
        insert(
            &fx,
            record(
                &format!("c{index}"),
                JUNE_15 + index as i64 * 1000,
                direction,
                external(),
            ),
        )
        .await;
    }
    let cookie = user_with(&fx, "auditor", &[(Module::Cdr, Level::Lettura)]).await;
    let without = user_with(&fx, "nessuno", &[(Module::PersonalData, Level::Lettura)]).await;
    let router = yggdrasil_server::panel_files::router(fx.state.clone());
    let reply = send(
        &router,
        "/acme/cdr/export?from=2026-06-15&to=2026-06-15&direction=inbound",
        &with_cookie(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(
        reply.headers.get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"registro-chiamate-acme-2026-06-15-2026-06-15.csv\""
    );
    assert_eq!(reply.text.matches("\r\n").count(), 3, "{}", reply.text);
    assert!(reply.text.contains("'+39 333 ••• •567"), "{}", reply.text);
    let reply = send(&router, "/acme/cdr/export?from=ieri", &with_cookie(&cookie)).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = send(&router, "/acme/cdr/export", &with_cookie(&without)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = send(&router, "/acme/cdr/export", &[]).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(audit(&fx.tenant).await.len(), 1);
}
