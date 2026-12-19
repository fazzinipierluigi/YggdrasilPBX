//! Registro delle esecuzioni su un MongoDB del pool di test (spec §14).

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures::TryStreamExt;
use futures::future::BoxFuture;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::json;
use std::collections::HashSet;
use std::time::Duration;
use yggdrasil_db::{MongoContext, TenantSlug, apply_pending, rollback_to};
use yggdrasil_heimdall::HEIMDALL_MIGRATIONS;
use yggdrasil_heimdall::compile::{Mode, compile};
use yggdrasil_heimdall::engine::{RunEnd, RunInput, run};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::http::{HttpReply, PreparedRequest};
use yggdrasil_heimdall::ports::{
    CallError, CallPort, HttpPort, ScriptFailure, ScriptOutcome, ScriptPort, ScriptRun, SecretPort,
};
use yggdrasil_heimdall::runs::{
    FLOW_RUNS_COLLECTION, FlowFilter, FlowRef, FlowRun, HttpRecord, RunOutcome, StepRecord,
    StepResult, VarRecord, finish_run, get_run, interrupt_running, list_runs, start_run,
};
use yggdrasil_heimdall::vars::Predefined;
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::flow::Step;

const SECRET_ID: &str = "6760a1b2c3d4e5f607182930";

struct Fixture {
    db: Database,
    // Dopo il client: il lucchetto dell'istanza si libera per ultimo.
    _ctx: MongoContext,
    _lease: yggdrasil_testkit::MongoLease,
}

async fn fixture() -> Fixture {
    let lease = yggdrasil_testkit::mongo().await;
    let ctx = MongoContext::connect(lease.uri()).await.unwrap();
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    Fixture {
        db,
        _ctx: ctx,
        _lease: lease,
    }
}

struct Call;

impl CallPort for Call {
    fn answer(&self) -> BoxFuture<'_, Result<(), CallError>> {
        Box::pin(async { Ok(()) })
    }
    fn play(&self, _: &str, _: bool) -> BoxFuture<'_, Result<Option<char>, CallError>> {
        Box::pin(async { Ok(None) })
    }
    fn next_digit(&self, _: Duration) -> BoxFuture<'_, Result<Option<char>, CallError>> {
        Box::pin(async { Ok(None) })
    }
    fn hung_up(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::pending())
    }
}

struct Echo(String);

impl HttpPort for Echo {
    fn send(
        &self,
        _: PreparedRequest,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, StepErrorCode>> {
        let body = self.0.clone().into_bytes();
        Box::pin(async move { Ok(HttpReply { status: 200, body }) })
    }
}

struct Secrets;

impl SecretPort for Secrets {
    fn resolve<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async {
            Ok(SecretValue {
                kind: SecretKind::Basic,
                username: Some("mario".into()),
                value: "hunter2".to_string().into(),
            })
        })
    }
}

/// Nessuno script in questi test: la porta non viene mai chiamata.
struct NoScripts;

impl ScriptPort for NoScripts {
    fn run(
        &self,
        _: ScriptRun,
        _: Duration,
    ) -> BoxFuture<'_, Result<ScriptOutcome, ScriptFailure>> {
        Box::pin(async { unreachable!("nessun passo script nei test del registro") })
    }
}

fn flow_ref(id: ObjectId) -> FlowRef {
    FlowRef {
        kind: "actuator".into(),
        id,
        number: "600".into(),
        name: "Cancello".into(),
    }
}

/// Il filtro di un attuatore.
fn actuator(id: ObjectId) -> FlowFilter<'static> {
    FlowFilter {
        kind: "actuator",
        id,
    }
}

fn run_doc(flow: ObjectId, at_ms: i64, outcome: RunOutcome) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: flow_ref(flow),
        call_id: "c1".into(),
        caller_number: "201".into(),
        dialed: "600".into(),
        started_at: DateTime::from_millis(at_ms),
        ended_at: None,
        duration_ms: None,
        outcome,
        destination: None,
        error: None,
        steps: vec![],
        fallback: false,
    }
}

/// Esegue una sequenza con auth `basic` contro un server che riflette il
/// segreto, la scrive nel registro e rilegge il documento.
async fn logged_run(fx: &Fixture, body: String, with_body: bool) -> FlowRun {
    let steps: Vec<Step> = serde_json::from_value(json!([
        {"type": "http", "method": "POST", "url": "https://h.example/x",
         "auth": {"secret_id": SECRET_ID, "mode": "basic"},
         "body": {"kind": "text", "content_type": "text/plain",
                  "template": if with_body { "ciao hunter2" } else { "x" }}}
    ]))
    .unwrap();
    let flow = flow_ref(ObjectId::new());
    let input = RunInput {
        flow: flow.clone(),
        run_id: ObjectId::new(),
        compiled: compile(&steps, Mode::Actuator).unwrap(),
        total: Duration::from_secs(30),
        predefined: Predefined {
            caller_number: "201".into(),
            caller_name: String::new(),
            caller_extension: String::new(),
            dialed: "600".into(),
            call_id: "c1".into(),
            flow_kind: "actuator".into(),
            flow_name: "Cancello".into(),
            flow_number: "600".into(),
            tenant_slug: "acme".into(),
            now: "2026-12-20T10:00:00[Europe/Rome]".parse().unwrap(),
        },
        needs_answer: false,
    };
    let (end, records) = run(input, &Call, &Echo(body), &Secrets, &NoScripts).await;
    assert_eq!(end, RunEnd::Completed);
    let mut doc = run_doc(flow.id, 1_700_000_000_000, RunOutcome::Running);
    doc.flow = flow;
    let id = start_run(&fx.db, &doc).await.unwrap();
    finish_run(
        &fx.db,
        id,
        &end,
        records,
        DateTime::from_millis(1_700_000_001_000),
        None,
    )
    .await
    .unwrap();
    get_run(&fx.db, actuator(doc.flow.id), id)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn run_log_masks_secret_plain_and_base64() {
    let fx = fixture().await;
    let b64 = STANDARD.encode("mario:hunter2");
    let stored = logged_run(&fx, format!("a hunter2 b {b64} c"), true).await;
    assert_eq!(stored.outcome, RunOutcome::Completed);
    assert_eq!(stored.duration_ms, Some(1000));
    let http = stored.steps[0].http.as_ref().unwrap();
    assert_eq!(http.response_body.as_deref(), Some("a *** b *** c"));
    let raw = format!("{stored:?}");
    assert!(!raw.contains("hunter2") && !raw.contains(&b64));
}

#[tokio::test]
async fn request_body_null_with_auth() {
    let fx = fixture().await;
    let stored = logged_run(&fx, "ok".into(), true).await;
    let http = stored.steps[0].http.as_ref().unwrap();
    assert_eq!(http.request_body, None);
    assert_eq!(http.bytes, Some(2));
}

#[tokio::test]
async fn truncations() {
    let fx = fixture().await;
    let flow = ObjectId::new();
    let run = run_doc(flow, 1_700_000_000_000, RunOutcome::Running);
    let id = start_run(&fx.db, &run).await.unwrap();
    let step = StepRecord {
        path: "0".into(),
        kind: "http".into(),
        started_ms: 0,
        duration_ms: 1,
        result: StepResult::Ok,
        error: None,
        http: Some(HttpRecord {
            method: "GET".into(),
            url: "https://h.example/x".into(),
            status: Some(200),
            bytes: Some(1),
            request_body: Some("è".repeat(5000)),
            response_body: Some("a".repeat(10_000)),
        }),
        branch: None,
        condition_results: vec![],
        vars: vec![VarRecord {
            name: "v".into(),
            value: "ù".repeat(1000),
        }],
        script: None,
    };
    finish_run(
        &fx.db,
        id,
        &RunEnd::Completed,
        vec![step; 250],
        DateTime::from_millis(1_700_000_002_000),
        None,
    )
    .await
    .unwrap();
    let stored = get_run(&fx.db, actuator(flow), id).await.unwrap().unwrap();
    assert_eq!(stored.steps.len(), 200);
    let http = stored.steps[0].http.as_ref().unwrap();
    assert_eq!(http.request_body.as_ref().unwrap().len(), 4096);
    assert_eq!(http.response_body.as_ref().unwrap().len(), 4096);
    assert_eq!(stored.steps[0].vars[0].value.chars().count(), 256);
}

#[tokio::test]
async fn interrupt_running_keeps_live() {
    let fx = fixture().await;
    let flow = ObjectId::new();
    let live = run_doc(flow, 1, RunOutcome::Running);
    let dead = run_doc(flow, 2, RunOutcome::Running);
    let done = run_doc(flow, 3, RunOutcome::Completed);
    for r in [&live, &dead, &done] {
        start_run(&fx.db, r).await.unwrap();
    }
    let keep: HashSet<ObjectId> = [live.id].into();
    assert_eq!(
        interrupt_running(&fx.db, &keep, DateTime::from_millis(10_000))
            .await
            .unwrap(),
        1
    );
    let outcome = |id| {
        let db = fx.db.clone();
        async move {
            get_run(&db, actuator(flow), id)
                .await
                .unwrap()
                .unwrap()
                .outcome
        }
    };
    assert_eq!(outcome(live.id).await, RunOutcome::Running);
    assert_eq!(outcome(dead.id).await, RunOutcome::Interrupted);
    assert_eq!(outcome(done.id).await, RunOutcome::Completed);
}

/// Un'esecuzione cominciata dopo l'istante di taglio (sessione nata dopo
/// l'istantanea delle esecuzioni vive) resta `running`.
#[tokio::test]
async fn interrupt_running_spares_runs_after_cutoff() {
    let fx = fixture().await;
    let flow = ObjectId::new();
    let old = run_doc(flow, 1_000, RunOutcome::Running);
    let fresh = run_doc(flow, 5_000, RunOutcome::Running);
    for r in [&old, &fresh] {
        start_run(&fx.db, r).await.unwrap();
    }
    let cutoff = DateTime::from_millis(2_500);
    assert_eq!(
        interrupt_running(&fx.db, &HashSet::new(), cutoff)
            .await
            .unwrap(),
        1
    );
    let outcome = |id| {
        let db = fx.db.clone();
        async move {
            get_run(&db, actuator(flow), id)
                .await
                .unwrap()
                .unwrap()
                .outcome
        }
    };
    assert_eq!(outcome(old.id).await, RunOutcome::Interrupted);
    assert_eq!(outcome(fresh.id).await, RunOutcome::Running);
}

#[tokio::test]
async fn list_and_get_by_flow() {
    let fx = fixture().await;
    let (a, b) = (ObjectId::new(), ObjectId::new());
    let mut ids = Vec::new();
    for at in 1..=5 {
        let outcome = if at % 2 == 0 {
            RunOutcome::Failed
        } else {
            RunOutcome::Completed
        };
        let r = run_doc(a, at * 1000, outcome);
        ids.push(r.id);
        start_run(&fx.db, &r).await.unwrap();
    }
    start_run(&fx.db, &run_doc(b, 9000, RunOutcome::Completed))
        .await
        .unwrap();
    let flow = FlowFilter {
        kind: "actuator",
        id: a,
    };
    let all = list_runs(&fx.db, flow, None, None, None, None, 10)
        .await
        .unwrap();
    let order: Vec<_> = all.iter().map(|r| r.id).collect();
    assert_eq!(order, ids.iter().rev().copied().collect::<Vec<_>>());
    let failed = list_runs(&fx.db, flow, Some(RunOutcome::Failed), None, None, None, 10)
        .await
        .unwrap();
    assert_eq!(failed.len(), 2);
    let since = list_runs(
        &fx.db,
        flow,
        None,
        Some(DateTime::from_millis(4000)),
        None,
        None,
        10,
    )
    .await
    .unwrap();
    assert_eq!(since.len(), 2);
    let page1 = list_runs(&fx.db, flow, None, None, None, None, 2)
        .await
        .unwrap();
    let last = page1.last().unwrap();
    let page2 = list_runs(
        &fx.db,
        flow,
        None,
        None,
        None,
        Some((last.started_at, last.id)),
        2,
    )
    .await
    .unwrap();
    assert_eq!(
        page2.iter().map(|r| r.id).collect::<Vec<_>>(),
        [ids[2], ids[1]]
    );
    assert!(
        get_run(&fx.db, actuator(a), ids[0])
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        get_run(&fx.db, actuator(b), ids[0])
            .await
            .unwrap()
            .is_none()
    );
    // Stesso id di flusso ma altro tipo (le rotte dinamiche del pezzo 3
    // condividono `flow_runs`): non si legge.
    let route = FlowFilter {
        kind: "route",
        id: a,
    };
    assert!(get_run(&fx.db, route, ids[0]).await.unwrap().is_none());
}

/// Versione 1: `down` toglie i due indici e i documenti restano; di nuovo
/// su li rimette.
#[tokio::test]
async fn migration_down_drops_indexes() {
    let fx = fixture().await;
    apply_pending(&fx.db, &HEIMDALL_MIGRATIONS).await.unwrap();
    start_run(
        &fx.db,
        &run_doc(ObjectId::new(), 1000, RunOutcome::Completed),
    )
    .await
    .unwrap();
    let names = || async {
        let indexes: Vec<mongodb::IndexModel> = fx
            .db
            .collection::<Document>(FLOW_RUNS_COLLECTION)
            .list_indexes()
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let mut names: Vec<String> = indexes
            .into_iter()
            .filter_map(|index| index.options.and_then(|options| options.name))
            .collect();
        names.sort();
        names
    };
    let up = vec![
        "_id_".to_string(),
        "flow.kind_1_flow.id_1_started_at_-1__id_-1".to_string(),
        "started_at_1".to_string(),
    ];
    assert_eq!(names().await, up);

    rollback_to(&fx.db, &HEIMDALL_MIGRATIONS, 0).await.unwrap();
    assert_eq!(names().await, vec!["_id_".to_string()]);
    assert_eq!(
        fx.db
            .collection::<Document>(FLOW_RUNS_COLLECTION)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );

    apply_pending(&fx.db, &HEIMDALL_MIGRATIONS).await.unwrap();
    assert_eq!(names().await, up);
}

#[tokio::test]
async fn ttl_index_present() {
    let fx = fixture().await;
    apply_pending(&fx.db, &HEIMDALL_MIGRATIONS).await.unwrap();
    let indexes: Vec<mongodb::IndexModel> = fx
        .db
        .collection::<Document>(FLOW_RUNS_COLLECTION)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let named = |name: &str| {
        indexes
            .iter()
            .find(|i| i.options.as_ref().and_then(|o| o.name.as_deref()) == Some(name))
    };
    let list = named("flow.kind_1_flow.id_1_started_at_-1__id_-1").unwrap();
    assert_eq!(
        list.keys,
        doc! { "flow.kind": 1, "flow.id": 1, "started_at": -1, "_id": -1 }
    );
    let ttl = named("started_at_1").unwrap();
    assert_eq!(
        ttl.options.as_ref().unwrap().expire_after,
        Some(Duration::from_secs(7 * 24 * 3600))
    );
}
