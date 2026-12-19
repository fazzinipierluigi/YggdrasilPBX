//! Servizio degli instradamenti dinamici (Fase 5, pezzo 3, Task 5; spec
//! §13-§16) con MongoDB: CRUD con audit, `open_ends` nelle risposte, le tre
//! righe del 422, `Vault: Scrittura` per gli `auth`, registro mascherato e
//! filtro `fallback`, riferimenti ai segreti. Sotto `flock`.

use crate::users_service::{Fx, actor, add_user, fixture};

use mongodb::bson::{DateTime, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_heimdall::runs::{
    FlowRef, FlowRun, HttpRecord, RunOutcome, StepRecord, StepResult, VarRecord, start_run,
};
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::dynamic_routes::{
    self, DynamicRouteDetail, DynamicRouteInput, DynamicRoutePatchInput,
};
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::vault::{self, NewVaultSecret};
use yggdrasil_server::services::{FlowSecretReferences, ServiceError, audit};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_vault::{SecretKind, VAULT_MIGRATIONS, Vault};
use yggdrasil_wire::destination::{Destination, DestinationKind};
use yggdrasil_wire::flow::Step;
use zeroize::Zeroizing;

const LONG: &str = "abcdefghij0123456789";
const NAME: &str = "f5c_moroso";

struct Rx {
    fx: Fx,
    state: AppState,
    admin: Actor,
    _data: tempfile::TempDir,
}

async fn rfx() -> Rx {
    let fx = fixture().await;
    yggdrasil_db::apply_pending(&fx.tenant.db, &VAULT_MIGRATIONS)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        ..fx.state.clone()
    }
    .with_secret_references(std::sync::Arc::new(FlowSecretReferences));
    let id = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &id).await;
    Rx {
        fx,
        state,
        admin,
        _data: data,
    }
}

impl Rx {
    fn tenant(&self) -> &TenantContext {
        &self.fx.tenant
    }

    async fn secret(&self, name: &str, kind: SecretKind) -> String {
        vault::create(
            &self.state,
            self.tenant(),
            &self.admin,
            NewVaultSecret {
                name: name.to_string(),
                description: String::new(),
                kind,
                username: (kind == SecretKind::Basic).then(|| "utente".to_string()),
                // Un segreto `database` vuole una stringa di connessione
                // valida (pezzo 6, §12.4).
                value: Zeroizing::new(if kind == SecretKind::Database {
                    "postgres://crm:pw@db.example.com/crm".to_string()
                } else {
                    LONG.to_string()
                }),
            },
        )
        .await
        .unwrap()
        .id
    }

    async fn create(
        &self,
        name: &str,
        steps: Value,
        may_use_secrets: bool,
    ) -> Result<DynamicRouteDetail, ServiceError> {
        dynamic_routes::create(
            &self.state,
            self.tenant(),
            &self.admin,
            input(name, steps),
            may_use_secrets,
        )
        .await
    }

    async fn patch(
        &self,
        id: &str,
        patch: DynamicRoutePatchInput,
        may_use_secrets: bool,
    ) -> Result<DynamicRouteDetail, ServiceError> {
        dynamic_routes::update(
            &self.state,
            self.tenant(),
            &self.admin,
            id,
            patch,
            may_use_secrets,
        )
        .await
    }
}

fn steps_of(value: Value) -> Vec<Step> {
    serde_json::from_value(value).unwrap()
}

fn hangup_destination() -> Destination {
    Destination::new(DestinationKind::Hangup, "")
}

fn input(name: &str, steps: Value) -> DynamicRouteInput {
    DynamicRouteInput {
        name: name.to_string(),
        description: String::new(),
        enabled: true,
        fallback: hangup_destination(),
        external_class: None,
        limits: None,
        steps: steps_of(steps),
    }
}

fn page() -> PageRequest {
    PageRequest {
        limit: 50,
        after: None,
    }
}

fn http_with(secret_id: &str, mode: &str) -> Value {
    json!({"type": "http", "method": "GET", "url": "https://example.com/x",
           "auth": {"secret_id": secret_id, "mode": mode}})
}

#[tokio::test]
async fn create_get_update_delete_with_audit() {
    let rx = rfx().await;
    let created = rx
        .create(NAME, json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    assert_eq!(created.name, NAME);
    assert_eq!(created.limits.total_s, 120);
    assert_eq!(created.fallback, hangup_destination());
    assert!(created.problems.is_empty());
    assert!(created.open_ends.is_empty());

    let got = dynamic_routes::get(&rx.state, rx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got.steps.len(), 1);
    let by_name = dynamic_routes::get_by_name(&rx.state, rx.tenant(), NAME)
        .await
        .unwrap();
    assert_eq!(by_name.id, created.id);
    assert!(matches!(
        dynamic_routes::get_by_name(&rx.state, rx.tenant(), "altro").await,
        Err(ServiceError::NotFound)
    ));

    let listed = dynamic_routes::list(
        &rx.state,
        rx.tenant(),
        page(),
        Some("MOROSO".into()),
        Some(true),
        true,
    )
    .await
    .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].step_count, 1);
    assert_eq!(listed.items[0].last_outcome, None);
    let none = dynamic_routes::list(&rx.state, rx.tenant(), page(), None, Some(false), true)
        .await
        .unwrap();
    assert!(none.items.is_empty());

    let updated = rx
        .patch(
            &created.id,
            DynamicRoutePatchInput {
                description: Some("morosi al recupero crediti".into()),
                steps: Some(steps_of(json!([
                    {"type": "wait", "seconds": 1},
                    {"type": "hangup"}
                ]))),
                ..Default::default()
            },
            true,
        )
        .await
        .unwrap();
    assert_eq!(updated.steps.len(), 2);
    assert_eq!(updated.name, NAME);

    dynamic_routes::delete(&rx.state, rx.tenant(), &rx.admin, &created.id)
        .await
        .unwrap();
    assert!(matches!(
        dynamic_routes::get(&rx.state, rx.tenant(), &created.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        dynamic_routes::delete(&rx.state, rx.tenant(), &rx.admin, &created.id).await,
        Err(ServiceError::NotFound)
    ));

    let entries = audit::list(&rx.tenant().db).await.unwrap();
    let find = |action: &str| {
        entries
            .iter()
            .find(|entry| entry.action == action)
            .unwrap_or_else(|| panic!("{action} assente"))
    };
    assert_eq!(find("dynamic_route.create").subject, NAME);
    let update = find("dynamic_route.update");
    assert_eq!(update.subject, format!("{NAME}: description, passi"));
    assert!(!update.subject.contains("wait"));
    assert_eq!(find("dynamic_route.delete").subject, NAME);
}

#[tokio::test]
async fn duplicate_name_is_conflict() {
    let rx = rfx().await;
    rx.create(NAME, json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    let error = rx
        .create(NAME, json!([{"type": "hangup"}]), true)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Conflict { field: "name", .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn open_ends_in_response() {
    let rx = rfx().await;
    let created = rx
        .create(
            NAME,
            json!([
                {"type": "if", "match": "all",
                 "conditions": [{"var": "caller.number", "op": "exists"}],
                 "then": [{"type": "hangup"}]}
            ]),
            true,
        )
        .await
        .unwrap();
    assert_eq!(created.open_ends, vec!["0.else".to_string()]);
    let got = dynamic_routes::get(&rx.state, rx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got.open_ends, vec!["0.else".to_string()]);
    let updated = rx
        .patch(
            &created.id,
            DynamicRoutePatchInput {
                steps: Some(steps_of(json!([{"type": "wait", "seconds": 1}]))),
                ..Default::default()
            },
            true,
        )
        .await
        .unwrap();
    assert_eq!(updated.open_ends, vec![String::new()]);
}

#[tokio::test]
async fn rows_merge_three_layers() {
    let rx = rfx().await;
    let database = rx.secret("db", SecretKind::Database).await;
    let error = rx
        .create(
            NAME,
            json!([
                {"type": "wait", "seconds": 0},
                {"type": "play", "sound": "manca"},
                http_with(&database, "bearer"),
            ]),
            true,
        )
        .await
        .unwrap_err();
    let ServiceError::StepsInvalid { rows } = error else {
        panic!("attesa StepsInvalid: {error:?}");
    };
    let paths: Vec<&str> = rows.iter().map(|row| row.path.as_str()).collect();
    assert_eq!(rows.len(), 3, "{paths:?}");
    assert!(
        paths.iter().any(|path| path.starts_with("steps.0")),
        "{paths:?}"
    );
    assert!(paths.contains(&"steps.1.sound"), "{paths:?}");
    assert!(paths.contains(&"steps.2.auth.secret_id"), "{paths:?}");
    assert!(rows.iter().all(|row| !row.message.contains(LONG)));
}

#[tokio::test]
async fn fallback_and_name_errors_have_their_field() {
    let rx = rfx().await;
    let mut bad = input(NAME, json!([{"type": "hangup"}]));
    bad.fallback = Destination::new(DestinationKind::Extension, "999");
    let error = dynamic_routes::create(&rx.state, rx.tenant(), &rx.admin, bad, true)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "fallback",
                ..
            }
        ),
        "{error:?}"
    );
    let error = rx
        .create("a-b", json!([{"type": "hangup"}]), true)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Invalid { field: "name", .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn auth_requires_vault_write() {
    let rx = rfx().await;
    let token = rx.secret("tk", SecretKind::Token).await;
    let error = rx
        .create(NAME, json!([http_with(&token, "bearer")]), false)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Forbidden), "{error:?}");
    let created = rx
        .create(NAME, json!([{"type": "hangup"}]), false)
        .await
        .unwrap();
    // `PATCH` dei passi che aggiunge un `auth`: 403.
    let error = rx
        .patch(
            &created.id,
            DynamicRoutePatchInput {
                steps: Some(steps_of(json!([http_with(&token, "bearer")]))),
                ..Default::default()
            },
            false,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Forbidden), "{error:?}");
    // Con `Vault: Scrittura` passa.
    rx.patch(
        &created.id,
        DynamicRoutePatchInput {
            steps: Some(steps_of(json!([http_with(&token, "bearer")]))),
            ..Default::default()
        },
        true,
    )
    .await
    .unwrap();
    // `PATCH` senza `steps`: nessun controllo, anche se i passi salvati
    // hanno un `auth`.
    rx.patch(
        &created.id,
        DynamicRoutePatchInput {
            description: Some("senza passi".into()),
            ..Default::default()
        },
        false,
    )
    .await
    .unwrap();
}

fn run_doc(route: &DynamicRouteDetail, started: i64, fallback: bool) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "dynamic_route".to_string(),
            id: ObjectId::parse_str(&route.id).unwrap(),
            number: String::new(),
            name: route.name.clone(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "0612000700".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: Some(DateTime::from_millis(started + 500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Completed,
        destination: fallback.then(hangup_destination),
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::Ok,
            error: None,
            http: Some(HttpRecord {
                method: "GET".to_string(),
                url: "https://example.com/crm/+393331234567".to_string(),
                status: Some(200),
                bytes: Some(12),
                request_body: Some("corpo-della-richiesta".to_string()),
                response_body: Some("corpo-della-risposta".to_string()),
            }),
            branch: None,
            condition_results: Vec::new(),
            vars: vec![VarRecord {
                name: "caller.number".to_string(),
                value: "+393331234567".to_string(),
            }],
            script: None,
        }],
        fallback,
    }
}

#[tokio::test]
async fn runs_masked_without_personal_data() {
    let rx = rfx().await;
    let route = rx
        .create(NAME, json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    let with_fallback = run_doc(&route, 1_700_000_001_000, true);
    let plain = run_doc(&route, 1_700_000_002_000, false);
    for run in [&with_fallback, &plain] {
        start_run(&rx.tenant().db, run).await.unwrap();
    }

    let runs = |fallback: Option<bool>, personal_data: bool| {
        dynamic_routes::runs(
            &rx.state,
            rx.tenant(),
            &route.id,
            page(),
            None,
            None,
            fallback,
            personal_data,
        )
    };
    let masked = runs(None, false).await.unwrap();
    assert_eq!(masked.items.len(), 2);
    let caller = masked.items[0].caller_number.clone().unwrap();
    assert!(!caller.contains("1234567"), "{caller}");
    let only_fallback = runs(Some(true), false).await.unwrap();
    assert_eq!(only_fallback.items.len(), 1);
    assert!(only_fallback.items[0].fallback);
    assert_eq!(only_fallback.items[0].id, with_fallback.id.to_hex());
    let without = runs(Some(false), false).await.unwrap();
    assert_eq!(without.items.len(), 1);
    assert_eq!(without.items[0].id, plain.id.to_hex());

    let detail = dynamic_routes::run(
        &rx.state,
        rx.tenant(),
        &route.id,
        &with_fallback.id.to_hex(),
        false,
    )
    .await
    .unwrap();
    assert!(detail.summary.fallback);
    assert_eq!(detail.destination, Some(hangup_destination()));
    let http = detail.steps[0].http.as_ref().unwrap();
    assert_eq!(http.url, None);
    assert_eq!(http.request_body, None);
    assert_eq!(http.response_body, None);
    assert_eq!(detail.steps[0].vars[0].value, None);

    let full = dynamic_routes::run(
        &rx.state,
        rx.tenant(),
        &route.id,
        &with_fallback.id.to_hex(),
        true,
    )
    .await
    .unwrap();
    assert_eq!(full.summary.caller_number.as_deref(), Some("+393331234567"));
    assert_eq!(
        full.steps[0].http.as_ref().unwrap().url.as_deref(),
        Some("https://example.com/crm/+393331234567")
    );

    // Il registro sta sotto l'instradamento: un id altrui è 404.
    let other = ObjectId::new().to_hex();
    assert!(matches!(
        dynamic_routes::run(
            &rx.state,
            rx.tenant(),
            &other,
            &with_fallback.id.to_hex(),
            true
        )
        .await,
        Err(ServiceError::NotFound)
    ));
    let listed = dynamic_routes::list(&rx.state, rx.tenant(), page(), None, None, true)
        .await
        .unwrap();
    assert_eq!(listed.items[0].last_outcome.as_deref(), Some("completed"));
}

#[tokio::test]
async fn secret_in_use_lists_dynamic_route() {
    let rx = rfx().await;
    let token = rx.secret("tk", SecretKind::Token).await;
    let created = rx
        .create(NAME, json!([http_with(&token, "bearer")]), true)
        .await
        .unwrap();
    let detail = vault::get(&rx.state, rx.tenant(), &token).await.unwrap();
    assert_eq!(detail.used_by.len(), 1);
    assert_eq!(detail.used_by[0].kind, "dynamic_route");
    assert_eq!(detail.used_by[0].id, created.id);
    assert_eq!(detail.used_by[0].name, NAME);

    let error = vault::delete(&rx.state, rx.tenant(), &rx.admin, &token)
        .await
        .unwrap_err();
    let ServiceError::SecretInUse { references } = &error else {
        panic!("attesa SecretInUse: {error:?}");
    };
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].kind, "dynamic_route");

    rx.patch(
        &created.id,
        DynamicRoutePatchInput {
            steps: Some(steps_of(json!([{"type": "hangup"}]))),
            ..Default::default()
        },
        true,
    )
    .await
    .unwrap();
    vault::delete(&rx.state, rx.tenant(), &rx.admin, &token)
        .await
        .unwrap();
}

#[tokio::test]
async fn chain_too_long_and_cycle() {
    let rx = rfx().await;
    let goto_route = |name: &str| json!([{"type": "goto", "destination": {"kind": "dynamic_route", "number": name}}]);
    let a = rx
        .create("a", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    rx.create("b", goto_route("a"), true).await.unwrap();
    rx.create("c", goto_route("b"), true).await.unwrap();
    let error = rx.create("d", goto_route("c"), true).await.unwrap_err();
    let ServiceError::ChainTooLong { path } = &error else {
        panic!("atteso ChainTooLong: {error:?}");
    };
    assert!(path.contains(&"dynamic_route d".to_string()), "{path:?}");
    // A che ripiega su sé stesso: giro.
    let error = rx
        .patch(
            &a.id,
            DynamicRoutePatchInput {
                fallback: Some(Destination::new(DestinationKind::DynamicRoute, "a")),
                ..Default::default()
            },
            true,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Conflict { field: "cycle", .. }),
        "{error:?}"
    );
}
