//! Test di integrazione della raccolta delle approvazioni exec (Task 2).
//! Un solo binario di test per `yggdrasil-heimdall` (MongoDB del pool).

use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{MongoContext, apply_pending, rollback_to};
use yggdrasil_heimdall::exec_approvals::{
    APPROVALS_STATUS_INDEX, APPROVALS_UNIQUE_INDEX, ExecApproval, SANDBOX_MIGRATIONS,
    SCRIPT_EXEC_APPROVALS, approved_records, count_pending, get_approval, list_approvals,
    status_for, sync_requests, transition, withdraw_script,
};
use yggdrasil_heimdall::exec_rules::request_sha256;
use yggdrasil_heimdall::scripts::Script;
use yggdrasil_wire::scripts::{ApprovalStatus, ApprovedProgram, ArgRule, ExecGrant, Language};

const TENANT: &str = "acme";

struct Fixture {
    control: Database,
    // Dopo il client: il lucchetto dell'istanza si libera per ultimo.
    _ctx: MongoContext,
    _lease: yggdrasil_testkit::MongoLease,
}

async fn fixture() -> Fixture {
    let lease = yggdrasil_testkit::mongo().await;
    let ctx = MongoContext::connect(lease.uri()).await.unwrap();
    let control = ctx.control();
    apply_pending(&control, &SANDBOX_MIGRATIONS).await.unwrap();
    Fixture {
        control,
        _ctx: ctx,
        _lease: lease,
    }
}

fn grant(name: &str, path: &str) -> ExecGrant {
    ExecGrant {
        name: name.to_string(),
        path: path.to_string(),
        args: vec![ArgRule::Literal("--varco".to_string())],
        read_paths: vec![],
        reason: "Serve al cancello.".to_string(),
    }
}

fn script(id: ObjectId, code_sha: &str, exec: Vec<ExecGrant>) -> Script {
    Script {
        id,
        name: "cancello".to_string(),
        description: String::new(),
        language: Language::Javascript,
        code: String::new(),
        code_sha256: code_sha.to_string(),
        revision: 1,
        network: vec![],
        credentials: vec![],
        exec,
        databases: vec![],
        unchecked: false,
        created_at: DateTime::now(),
        updated_at: DateTime::now(),
        updated_by: "t".to_string(),
    }
}

async fn all(control: &Database) -> Vec<ExecApproval> {
    control
        .collection::<ExecApproval>(SCRIPT_EXEC_APPROVALS)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

async fn status_of(
    control: &Database,
    id: &ObjectId,
    name: &str,
    code: &str,
    request: &ExecGrant,
) -> Option<ApprovalStatus> {
    status_for(control, TENANT, id, name, code, &request_sha256(request))
        .await
        .unwrap()
        .map(|record| record.status)
}

fn program() -> ApprovedProgram {
    ApprovedProgram {
        canonical_path: "/usr/local/bin/p".to_string(),
        sha256_at_approval: "ab".repeat(32),
        size: 10,
        owner_uid: 0,
        mode: 0o755,
        interpreter: None,
        loader: None,
    }
}

#[tokio::test]
async fn sync_creates_pending_once() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let current = script(id, "c1", vec![grant("apri", "/usr/bin/a")]);
    let first = sync_requests(&fx.control, TENANT, &current, "mario")
        .await
        .unwrap();
    assert_eq!(first.requested, ["apri"]);
    let second = sync_requests(&fx.control, TENANT, &current, "mario")
        .await
        .unwrap();
    assert!(second.requested.is_empty());
    let records = all(&fx.control).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, ApprovalStatus::Pending);
    assert_eq!(records[0].requested_by, "mario");
    assert_eq!(records[0].script_name, "cancello");
    assert_eq!(count_pending(&fx.control).await.unwrap(), 1);
}

#[tokio::test]
async fn code_change_supersedes_pending_keeps_approved() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    let chiudi = grant("chiudi", "/usr/bin/c");
    let v1 = script(id, "c1", vec![apri.clone(), chiudi.clone()]);
    sync_requests(&fx.control, TENANT, &v1, "u").await.unwrap();
    let record = status_for(
        &fx.control,
        TENANT,
        &id,
        "apri",
        "c1",
        &request_sha256(&apri),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        transition(
            &fx.control,
            &record.id,
            ApprovalStatus::Pending,
            ApprovalStatus::Approved,
            "admin",
            None,
            Some(program()),
        )
        .await
        .unwrap()
    );
    let v2 = script(id, "c2", vec![apri.clone(), chiudi.clone()]);
    let outcome = sync_requests(&fx.control, TENANT, &v2, "u").await.unwrap();
    assert_eq!(outcome.requested.len(), 2);
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Approved)
    );
    assert_eq!(
        status_of(&fx.control, &id, "chiudi", "c1", &chiudi).await,
        Some(ApprovalStatus::Superseded)
    );
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c2", &apri).await,
        Some(ApprovalStatus::Pending)
    );
}

#[tokio::test]
async fn return_to_superseded_pair_is_pending_again() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c2", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Superseded)
    );
    let back = sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    assert_eq!(back.requested, ["apri"]);
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Pending)
    );
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c2", &apri).await,
        Some(ApprovalStatus::Superseded)
    );
    assert_eq!(all(&fx.control).await.len(), 2);
}

#[tokio::test]
async fn refused_and_revoked_stay() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    let chiudi = grant("chiudi", "/usr/bin/c");
    let current = script(id, "c1", vec![apri.clone(), chiudi.clone()]);
    sync_requests(&fx.control, TENANT, &current, "u")
        .await
        .unwrap();
    for (name, request, to) in [
        ("apri", &apri, ApprovalStatus::Refused),
        ("chiudi", &chiudi, ApprovalStatus::Approved),
    ] {
        let record = status_for(
            &fx.control,
            TENANT,
            &id,
            name,
            "c1",
            &request_sha256(request),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            transition(
                &fx.control,
                &record.id,
                ApprovalStatus::Pending,
                to,
                "admin",
                Some("nota".to_string()),
                None,
            )
            .await
            .unwrap()
        );
        if to == ApprovalStatus::Approved {
            assert!(
                transition(
                    &fx.control,
                    &record.id,
                    ApprovalStatus::Approved,
                    ApprovalStatus::Revoked,
                    "admin",
                    None,
                    None,
                )
                .await
                .unwrap()
            );
        }
    }
    let again = sync_requests(&fx.control, TENANT, &current, "u")
        .await
        .unwrap();
    assert!(again.requested.is_empty());
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Refused)
    );
    assert_eq!(
        status_of(&fx.control, &id, "chiudi", "c1", &chiudi).await,
        Some(ApprovalStatus::Revoked)
    );
}

#[tokio::test]
async fn removed_request_is_withdrawn() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    let chiudi = grant("chiudi", "/usr/bin/c");
    sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone(), chiudi.clone()]),
        "u",
    )
    .await
    .unwrap();
    let record = status_for(
        &fx.control,
        TENANT,
        &id,
        "apri",
        "c1",
        &request_sha256(&apri),
    )
    .await
    .unwrap()
    .unwrap();
    transition(
        &fx.control,
        &record.id,
        ApprovalStatus::Pending,
        ApprovalStatus::Approved,
        "admin",
        None,
        Some(program()),
    )
    .await
    .unwrap();
    sync_requests(&fx.control, TENANT, &script(id, "c1", vec![]), "u")
        .await
        .unwrap();
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Withdrawn)
    );
    assert_eq!(
        status_of(&fx.control, &id, "chiudi", "c1", &chiudi).await,
        Some(ApprovalStatus::Withdrawn)
    );
    // Rimessa: torna in attesa.
    let back = sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    assert_eq!(back.requested, ["apri"]);
}

#[tokio::test]
async fn withdraw_script_marks_all() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let other = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    let chiudi = grant("chiudi", "/usr/bin/c");
    sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone(), chiudi.clone()]),
        "u",
    )
    .await
    .unwrap();
    sync_requests(
        &fx.control,
        TENANT,
        &script(other, "c1", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    let record = status_for(
        &fx.control,
        TENANT,
        &id,
        "apri",
        "c1",
        &request_sha256(&apri),
    )
    .await
    .unwrap()
    .unwrap();
    transition(
        &fx.control,
        &record.id,
        ApprovalStatus::Pending,
        ApprovalStatus::Approved,
        "admin",
        None,
        Some(program()),
    )
    .await
    .unwrap();
    assert_eq!(withdraw_script(&fx.control, TENANT, &id).await.unwrap(), 2);
    assert_eq!(withdraw_script(&fx.control, TENANT, &id).await.unwrap(), 0);
    assert_eq!(
        status_of(&fx.control, &id, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Withdrawn)
    );
    assert_eq!(
        status_of(&fx.control, &other, "apri", "c1", &apri).await,
        Some(ApprovalStatus::Pending)
    );
    assert!(approved_records(&fx.control).await.unwrap().is_empty());
}

#[tokio::test]
async fn transition_only_from_expected() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    let record = status_for(
        &fx.control,
        TENANT,
        &id,
        "apri",
        "c1",
        &request_sha256(&apri),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        transition(
            &fx.control,
            &record.id,
            ApprovalStatus::Pending,
            ApprovalStatus::Approved,
            "admin",
            Some("ok".to_string()),
            Some(program()),
        )
        .await
        .unwrap()
    );
    assert!(
        !transition(
            &fx.control,
            &record.id,
            ApprovalStatus::Pending,
            ApprovalStatus::Approved,
            "altro",
            None,
            Some(program()),
        )
        .await
        .unwrap()
    );
    let stored = get_approval(&fx.control, &record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, ApprovalStatus::Approved);
    assert_eq!(stored.decided_by.as_deref(), Some("admin"));
    assert_eq!(stored.note.as_deref(), Some("ok"));
    assert_eq!(stored.program, Some(program()));
    assert!(stored.decided_at.is_some());
    assert_eq!(approved_records(&fx.control).await.unwrap().len(), 1);
    assert!(
        list_approvals(&fx.control, ApprovalStatus::Pending, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let listed = list_approvals(&fx.control, ApprovalStatus::Approved, None, 10)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(
        list_approvals(&fx.control, ApprovalStatus::Approved, Some(record.id), 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        get_approval(&fx.control, &ObjectId::new())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn unique_index_rejects_duplicate_pair() {
    let fx = fixture().await;
    let id = ObjectId::new();
    let apri = grant("apri", "/usr/bin/a");
    sync_requests(
        &fx.control,
        TENANT,
        &script(id, "c1", vec![apri.clone()]),
        "u",
    )
    .await
    .unwrap();
    let record = all(&fx.control).await.remove(0);
    let duplicate = ExecApproval {
        id: ObjectId::new(),
        ..record
    };
    let error = fx
        .control
        .collection::<ExecApproval>(SCRIPT_EXEC_APPROVALS)
        .insert_one(&duplicate)
        .await
        .unwrap_err();
    assert!(yggdrasil_db::is_duplicate_key_error(&error));
}

#[tokio::test]
async fn sandbox_migration_on_existing_control_db() {
    let lease = yggdrasil_testkit::mongo().await;
    let ctx = MongoContext::connect(lease.uri()).await.unwrap();
    let control = ctx.control();
    // Un'installazione esistente: altre migrazioni già applicate (stand-in
    // con gli owner di sicurezza e firmware: telephony dipende da heimdall)
    // e documenti in altre collezioni.
    for (owner, owner_name) in [("yggdrasil-security", 1_u32), ("yggdrasil-firmware", 1)] {
        control
            .collection::<Document>("_schema_migrations")
            .insert_one(doc! {
                "_id": format!("{owner}:{owner_name}"),
                "owner": owner,
                "version": owner_name as i64,
                "description": "esistente",
                "applied_at": DateTime::now(),
            })
            .await
            .unwrap();
    }
    control
        .collection::<Document>("bans")
        .insert_one(doc! { "ip": "10.0.0.1" })
        .await
        .unwrap();
    assert_eq!(
        apply_pending(&control, &SANDBOX_MIGRATIONS).await.unwrap(),
        [1]
    );
    assert!(
        apply_pending(&control, &SANDBOX_MIGRATIONS)
            .await
            .unwrap()
            .is_empty()
    );
    let ours = control
        .collection::<Document>("_schema_migrations")
        .count_documents(doc! { "owner": "yggdrasil-sandbox" })
        .await
        .unwrap();
    assert_eq!(ours, 1);
    assert!(
        control
            .collection::<Document>("_schema_migrations")
            .find_one(doc! { "_id": "yggdrasil-sandbox:1" })
            .await
            .unwrap()
            .is_some()
    );
    let names = |control: Database| async move {
        control
            .collection::<Document>(SCRIPT_EXEC_APPROVALS)
            .list_index_names()
            .await
            .unwrap()
    };
    let up = names(control.clone()).await;
    assert!(up.contains(&APPROVALS_UNIQUE_INDEX.to_string()));
    assert!(up.contains(&APPROVALS_STATUS_INDEX.to_string()));
    assert_eq!(up.len(), 3, "{up:?}");
    rollback_to(&control, &SANDBOX_MIGRATIONS, 0).await.unwrap();
    let down = names(control.clone()).await;
    assert_eq!(down, ["_id_"]);
    assert_eq!(
        control
            .collection::<Document>("_schema_migrations")
            .count_documents(doc! {})
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        control
            .collection::<Document>("bans")
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
}
