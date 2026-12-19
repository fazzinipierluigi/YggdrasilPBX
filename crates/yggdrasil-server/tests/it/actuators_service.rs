//! Servizio degli attuatori (Fase 5, pezzo 2, Task 7) con MongoDB: CRUD con
//! audit, le tre righe del 422 (heimdall, telephony, segreti), `Vault:
//! Elenco`, segnalazioni dei segreti spariti, registro mascherato e
//! riferimenti ai segreti. Sotto `flock`.

use crate::users_service::{Fx, actor, add_user, fixture};

use mongodb::bson::{DateTime, doc, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_heimdall::runs::{
    FlowRef, FlowRun, HttpRecord, RunOutcome, StepRecord, StepResult, VarRecord, start_run,
};
use yggdrasil_server::services::FlowSecretReferences;
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::actuators::{self, ActuatorInput, ActuatorPatchInput};
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::vault::{self, NewVaultSecret};
use yggdrasil_server::services::{ServiceError, audit};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_vault::{SecretKind, VAULT_MIGRATIONS, Vault};
use yggdrasil_wire::flow::Step;
use zeroize::Zeroizing;

const LONG: &str = "abcdefghij0123456789";

struct Ax {
    fx: Fx,
    state: AppState,
    admin: Actor,
    _data: tempfile::TempDir,
}

async fn afx() -> Ax {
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
    Ax {
        fx,
        state,
        admin,
        _data: data,
    }
}

impl Ax {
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

    async fn sound(&self, name: &str) {
        create_sound(
            &self.tenant().db,
            name,
            None,
            SoundOrigin::Uploaded,
            0,
            None,
        )
        .await
        .unwrap();
    }

    async fn create(
        &self,
        number: &str,
        name: &str,
        steps: Value,
        may_use_secrets: bool,
    ) -> Result<actuators::ActuatorDetail, ServiceError> {
        actuators::create(
            &self.state,
            self.tenant(),
            &self.admin,
            input(number, name, steps),
            may_use_secrets,
        )
        .await
    }
}

fn steps_of(value: Value) -> Vec<Step> {
    serde_json::from_value(value).unwrap()
}

fn input(number: &str, name: &str, steps: Value) -> ActuatorInput {
    ActuatorInput {
        number: number.to_string(),
        name: name.to_string(),
        description: String::new(),
        enabled: true,
        allowed_extensions: Vec::new(),
        external_class: None,
        error_sound: None,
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
    let ax = afx().await;
    let created = ax
        .create("600", "Cancello", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    assert_eq!(created.number, "600");
    assert_eq!(created.limits.total_s, 120);
    assert!(created.problems.is_empty());

    let got = actuators::get(&ax.state, ax.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got.steps.len(), 1);

    let listed = actuators::list(
        &ax.state,
        ax.tenant(),
        page(),
        Some("canc".into()),
        Some(true),
    )
    .await
    .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].steps_count, 1);
    assert_eq!(listed.items[0].last_outcome, None);
    let none = actuators::list(&ax.state, ax.tenant(), page(), None, Some(false))
        .await
        .unwrap();
    assert!(none.items.is_empty());

    let updated = actuators::update(
        &ax.state,
        ax.tenant(),
        &ax.admin,
        &created.id,
        ActuatorPatchInput {
            description: Some("apre il cancello".into()),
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

    actuators::delete(&ax.state, ax.tenant(), &ax.admin, &created.id)
        .await
        .unwrap();
    assert!(matches!(
        actuators::get(&ax.state, ax.tenant(), &created.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        actuators::delete(&ax.state, ax.tenant(), &ax.admin, &created.id).await,
        Err(ServiceError::NotFound)
    ));

    let entries = audit::list(&ax.tenant().db).await.unwrap();
    let created_entry = entries
        .iter()
        .find(|entry| entry.action == "actuator.create")
        .unwrap();
    assert_eq!(created_entry.subject, "600 Cancello");
    let update_entry = entries
        .iter()
        .find(|entry| entry.action == "actuator.update")
        .unwrap();
    assert_eq!(update_entry.subject, "600 Cancello: description, passi");
    assert!(!update_entry.subject.contains("wait"));
    let deleted = entries
        .iter()
        .find(|entry| entry.action == "actuator.delete")
        .unwrap();
    assert_eq!(deleted.subject, "600 Cancello");
}

#[tokio::test]
async fn duplicate_name_and_number_are_conflicts() {
    let ax = afx().await;
    ax.create("600", "Cancello", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    let same_name = ax
        .create("601", "CANCELLO", json!([{"type": "hangup"}]), true)
        .await
        .unwrap_err();
    assert!(matches!(
        same_name,
        ServiceError::Conflict { field: "name", .. }
    ));
    let same_number = ax
        .create("600", "Altro", json!([{"type": "hangup"}]), true)
        .await
        .unwrap_err();
    assert!(matches!(
        same_number,
        ServiceError::Conflict {
            field: "number",
            ..
        }
    ));
}

#[tokio::test]
async fn rows_merge_three_layers() {
    let ax = afx().await;
    let database = ax.secret("db", SecretKind::Database).await;
    let error = ax
        .create(
            "600",
            "Cancello",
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
    // Nessuna riga porta il nome o il valore della credenziale.
    assert!(rows.iter().all(|row| !row.message.contains(LONG)));
}

#[tokio::test]
async fn secret_compatibility_rows() {
    let ax = afx().await;
    let token = ax.secret("tk", SecretKind::Token).await;
    let basic = ax.secret("bs", SecretKind::Basic).await;
    let missing = ObjectId::new().to_hex();
    // Compatibili: basic con basic, il resto con token.
    ax.create(
        "600",
        "Ok",
        json!([http_with(&basic, "basic"), http_with(&token, "bearer")]),
        true,
    )
    .await
    .unwrap();
    for (id, mode) in [(&token, "basic"), (&basic, "bearer"), (&missing, "bearer")] {
        let error = ax
            .create("601", "Ko", json!([http_with(id, mode)]), true)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, ServiceError::StepsInvalid { rows }
                if rows.len() == 1 && rows[0].path == "steps.0.auth.secret_id"),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn secret_requires_vault_list() {
    let ax = afx().await;
    let token = ax.secret("tk", SecretKind::Token).await;
    let error = ax
        .create(
            "600",
            "Cancello",
            json!([http_with(&token, "bearer")]),
            false,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Forbidden), "{error:?}");
    let created = ax
        .create(
            "600",
            "Cancello",
            json!([http_with(&token, "bearer")]),
            true,
        )
        .await
        .unwrap();
    // PATCH senza `steps`: nessun controllo.
    actuators::update(
        &ax.state,
        ax.tenant(),
        &ax.admin,
        &created.id,
        ActuatorPatchInput {
            name: Some("Cancello nord".into()),
            ..Default::default()
        },
        false,
    )
    .await
    .unwrap();
    // Con `steps` e un `auth`: 403.
    let error = actuators::update(
        &ax.state,
        ax.tenant(),
        &ax.admin,
        &created.id,
        ActuatorPatchInput {
            steps: Some(steps_of(json!([http_with(&token, "bearer")]))),
            ..Default::default()
        },
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::Forbidden), "{error:?}");
}

#[tokio::test]
async fn problems_with_secret_deleted_from_mongo() {
    let ax = afx().await;
    let token = ax.secret("tk", SecretKind::Token).await;
    let created = ax
        .create(
            "600",
            "Cancello",
            json!([http_with(&token, "bearer")]),
            true,
        )
        .await
        .unwrap();
    assert!(created.problems.is_empty());
    ax.tenant()
        .db
        .collection::<mongodb::bson::Document>(yggdrasil_vault::VAULT_SECRETS_COLLECTION)
        .delete_one(doc! { "_id": ObjectId::parse_str(&token).unwrap() })
        .await
        .unwrap();
    let got = actuators::get(&ax.state, ax.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got.problems.len(), 1);
    assert!(got.problems[0].contains("Passo 0"), "{:?}", got.problems);
    assert!(!got.problems[0].contains(&token));
}

fn run_doc(actuator: &actuators::ActuatorDetail, started: i64, outcome: RunOutcome) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "actuator".to_string(),
            id: ObjectId::parse_str(&actuator.id).unwrap(),
            number: actuator.number.clone(),
            name: actuator.name.clone(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "600".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: Some(DateTime::from_millis(started + 500)),
        duration_ms: Some(500),
        outcome,
        destination: None,
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::Ok,
            error: None,
            http: Some(HttpRecord {
                method: "POST".to_string(),
                url: "https://example.com/verifica/+393331234567".to_string(),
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
        fallback: false,
    }
}

#[tokio::test]
async fn runs_masked_without_personal_data() {
    let ax = afx().await;
    let actuator = ax
        .create("600", "Cancello", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    let run = run_doc(&actuator, 1_700_000_000_000, RunOutcome::Completed);
    start_run(&ax.tenant().db, &run).await.unwrap();

    let masked = actuators::runs(
        &ax.state,
        ax.tenant(),
        &actuator.id,
        page(),
        None,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(masked.items.len(), 1);
    let caller = masked.items[0].caller_number.clone().unwrap();
    assert_ne!(caller, "+393331234567");
    assert!(!caller.contains("1234567"), "{caller}");
    assert_eq!(masked.items[0].dialed.as_deref(), Some("600"));

    let detail = actuators::run(
        &ax.state,
        ax.tenant(),
        &actuator.id,
        &run.id.to_hex(),
        false,
    )
    .await
    .unwrap();
    let step = &detail.steps[0];
    let http = step.http.as_ref().unwrap();
    assert_eq!(http.request_body, None);
    assert_eq!(http.response_body, None);
    // Il percorso dell'URL può portare valori di variabili (numero, PIN,
    // token): come i corpi, solo con `PersonalData`.
    assert_eq!(http.url, None);
    assert_eq!(http.method, "POST");
    assert_eq!(http.status, Some(200));
    assert_eq!(step.vars[0].value, None);
    assert_ne!(
        detail.summary.caller_number.as_deref(),
        Some("+393331234567")
    );

    let full = actuators::run(&ax.state, ax.tenant(), &actuator.id, &run.id.to_hex(), true)
        .await
        .unwrap();
    assert_eq!(full.summary.caller_number.as_deref(), Some("+393331234567"));
    let http = full.steps[0].http.as_ref().unwrap();
    assert_eq!(http.request_body.as_deref(), Some("corpo-della-richiesta"));
    assert_eq!(
        http.url.as_deref(),
        Some("https://example.com/verifica/+393331234567")
    );
    assert_eq!(
        full.steps[0].vars[0].value.as_deref(),
        Some("+393331234567")
    );

    // Il registro sta sotto l'attuatore: un id altrui è 404.
    let other = ObjectId::new().to_hex();
    assert!(matches!(
        actuators::run(&ax.state, ax.tenant(), &other, &run.id.to_hex(), true).await,
        Err(ServiceError::NotFound)
    ));
    // L'elenco riporta l'esito dell'ultima esecuzione.
    let listed = actuators::list(&ax.state, ax.tenant(), page(), None, None)
        .await
        .unwrap();
    assert_eq!(listed.items[0].last_outcome.as_deref(), Some("completed"));
}

/// Un attuatore cancellato: il suo registro non si legge più, né l'elenco
/// né la singola esecuzione (404, come `runs`).
#[tokio::test]
async fn run_of_deleted_actuator_is_not_found() {
    let ax = afx().await;
    let actuator = ax
        .create("600", "Cancello", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    let run = run_doc(&actuator, 1_700_000_000_000, RunOutcome::Completed);
    start_run(&ax.tenant().db, &run).await.unwrap();
    actuators::delete(&ax.state, ax.tenant(), &ax.admin, &actuator.id)
        .await
        .unwrap();
    assert!(matches!(
        actuators::run(&ax.state, ax.tenant(), &actuator.id, &run.id.to_hex(), true).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        actuators::runs(
            &ax.state,
            ax.tenant(),
            &actuator.id,
            page(),
            None,
            None,
            true
        )
        .await,
        Err(ServiceError::NotFound)
    ));
}

#[tokio::test]
async fn runs_cursor_and_filters() {
    let ax = afx().await;
    let actuator = ax
        .create("600", "Cancello", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    for (at, outcome) in [
        (1_700_000_001_000, RunOutcome::Completed),
        (1_700_000_002_000, RunOutcome::Failed),
        (1_700_000_003_000, RunOutcome::Completed),
    ] {
        start_run(&ax.tenant().db, &run_doc(&actuator, at, outcome))
            .await
            .unwrap();
    }
    let first = actuators::runs(
        &ax.state,
        ax.tenant(),
        &actuator.id,
        PageRequest {
            limit: 2,
            after: None,
        },
        None,
        None,
        true,
    )
    .await
    .unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(first.next_after.is_some());
    let second = actuators::runs(
        &ax.state,
        ax.tenant(),
        &actuator.id,
        PageRequest {
            limit: 2,
            after: first.next_after.clone(),
        },
        None,
        None,
        true,
    )
    .await
    .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.next_after, None);
    let failed = actuators::runs(
        &ax.state,
        ax.tenant(),
        &actuator.id,
        page(),
        Some(RunOutcome::Failed),
        None,
        true,
    )
    .await
    .unwrap();
    assert_eq!(failed.items.len(), 1);
    let since = actuators::runs(
        &ax.state,
        ax.tenant(),
        &actuator.id,
        page(),
        None,
        Some(DateTime::from_millis(1_700_000_002_000)),
        true,
    )
    .await
    .unwrap();
    assert_eq!(since.items.len(), 2);
}

#[tokio::test]
async fn secret_in_use_lists_actuator() {
    let ax = afx().await;
    let token = ax.secret("tk", SecretKind::Token).await;
    let created = ax
        .create(
            "600",
            "Cancello",
            json!([http_with(&token, "bearer")]),
            true,
        )
        .await
        .unwrap();
    let detail = vault::get(&ax.state, ax.tenant(), &token).await.unwrap();
    assert_eq!(detail.used_by.len(), 1);
    assert_eq!(detail.used_by[0].kind, "actuator");
    assert_eq!(detail.used_by[0].id, created.id);
    assert_eq!(detail.used_by[0].name, "600 Cancello");

    let error = vault::delete(&ax.state, ax.tenant(), &ax.admin, &token)
        .await
        .unwrap_err();
    let ServiceError::SecretInUse { references } = &error else {
        panic!("attesa SecretInUse: {error:?}");
    };
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].kind, "actuator");
    assert_eq!(references[0].name, "600 Cancello");

    // Tolto il passo, il segreto si cancella.
    actuators::update(
        &ax.state,
        ax.tenant(),
        &ax.admin,
        &created.id,
        ActuatorPatchInput {
            steps: Some(steps_of(json!([{"type": "hangup"}]))),
            ..Default::default()
        },
        true,
    )
    .await
    .unwrap();
    vault::delete(&ax.state, ax.tenant(), &ax.admin, &token)
        .await
        .unwrap();
}

#[tokio::test]
async fn limit_reached_and_cycle() {
    let ax = afx().await;
    ax.sound("ok").await;
    let a = ax
        .create("600", "A", json!([{"type": "hangup"}]), true)
        .await
        .unwrap();
    let b = ax
        .create(
            "601",
            "B",
            json!([{"type": "goto", "destination": {"kind": "actuator", "number": "600"}}]),
            true,
        )
        .await
        .unwrap();
    assert_eq!(b.steps.len(), 1);
    let error = actuators::update(
        &ax.state,
        ax.tenant(),
        &ax.admin,
        &a.id,
        ActuatorPatchInput {
            steps: Some(steps_of(json!([
                {"type": "goto", "destination": {"kind": "actuator", "number": "601"}}
            ]))),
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
    // Cancellare 600 mentre 601 lo cita è `in_use`.
    let error = actuators::delete(&ax.state, ax.tenant(), &ax.admin, &a.id)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::InUse { .. }), "{error:?}");
}
