//! Approvazioni delle richieste `exec` per la piattaforma (pezzo 4b, spec
//! §16.3, piano P2, P9, P10, P19): elenco per stato, dettaglio con il codice
//! completo e i nove controlli, `approve` con le impronte, `refuse`,
//! `revoke`, i tre 409 (`program_invalid`, `superseded`, `not_pending`) e
//! l'audit della piattaforma. Con MongoDB: sotto `flock`.

use crate::users_service::{Fx, actor, add_user, fixture};

use mongodb::bson::{doc, oid::ObjectId};
use serde_json::json;
use sha2::{Digest, Sha256};
use yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS;
use yggdrasil_heimdall::scripts::SCRIPTS_COLLECTION;
use yggdrasil_server::platform_auth::PlatformAdminId;
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::script_approvals as approvals;
use yggdrasil_server::services::scripts::{self, ScriptInput};
use yggdrasil_server::services::security::PlatformCtx;
use yggdrasil_server::services::{ServiceError, platform_audit};
use yggdrasil_wire::scripts::{ApprovalStatus, FileCheckName};

const CODE: &str = "function main(vars) { return null; }";

struct Ax {
    fx: Fx,
    admin: Actor,
    ctx: PlatformCtx,
}

async fn ax() -> Ax {
    let fx = fixture().await;
    yggdrasil_db::apply_pending(&fx.state.mongo.control(), &SANDBOX_MIGRATIONS)
        .await
        .unwrap();
    let id = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &id).await;
    Ax {
        fx,
        admin,
        ctx: PlatformCtx {
            admin: PlatformAdminId("root-1".to_string()),
            ip: None,
        },
    }
}

fn page() -> PageRequest {
    PageRequest {
        limit: 50,
        after: None,
    }
}

impl Ax {
    /// Uno script con una richiesta `prog` su `path`; restituisce l'id
    /// dello script.
    async fn script(&self, name: &str, path: &str) -> String {
        let input: ScriptInput = serde_json::from_value(json!({
            "name": name, "code": CODE,
            "exec": [{"name": "prog", "path": path,
                      "args": [{"literal": "--varco"}], "reason": "apre il varco"}]
        }))
        .unwrap();
        scripts::create(&self.fx.state, &self.fx.tenant, &self.admin, input, false)
            .await
            .unwrap()
            .id
    }

    async fn pending(&self) -> Vec<yggdrasil_wire::scripts::ExecApprovalView> {
        approvals::list(&self.fx.state, ApprovalStatus::Pending, page())
            .await
            .unwrap()
            .items
    }

    async fn only(&self) -> String {
        let items = self.pending().await;
        assert_eq!(items.len(), 1, "{items:?}");
        items[0].id.clone()
    }
}

fn hex_of(path: &str) -> String {
    let bytes = std::fs::read(path).unwrap();
    Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn conflict_field(error: ServiceError) -> &'static str {
    match error {
        ServiceError::Conflict { field, .. } => field,
        other => panic!("atteso Conflict, trovato {other:?}"),
    }
}

#[tokio::test]
async fn list_filters_by_status() {
    let ax = ax().await;
    ax.script("uno", "/usr/bin/echo").await;
    ax.script("due", "/usr/bin/true").await;
    assert_eq!(approvals::count_pending(&ax.fx.state).await.unwrap(), 2);
    let items = ax.pending().await;
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|view| view.tenant == "acme"));
    assert!(items.iter().all(|view| view.program.is_none()));
    // Pagina a cursore.
    let first = approvals::list(
        &ax.fx.state,
        ApprovalStatus::Pending,
        PageRequest {
            limit: 1,
            after: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(first.items.len(), 1);
    let cursor = first.next_after.clone().unwrap();
    let second = approvals::list(
        &ax.fx.state,
        ApprovalStatus::Pending,
        PageRequest {
            limit: 1,
            after: Some(cursor),
        },
    )
    .await
    .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_ne!(first.items[0].id, second.items[0].id);
    assert!(second.next_after.is_none());
    let bad = approvals::list(
        &ax.fx.state,
        ApprovalStatus::Pending,
        PageRequest {
            limit: 1,
            after: Some("zzz".to_string()),
        },
    )
    .await;
    assert!(matches!(
        bad,
        Err(ServiceError::Invalid {
            field: "cursor",
            ..
        })
    ));

    let id = items[0].id.clone();
    approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap();
    assert_eq!(approvals::count_pending(&ax.fx.state).await.unwrap(), 1);
    let approved = approvals::list(&ax.fx.state, ApprovalStatus::Approved, page())
        .await
        .unwrap();
    assert_eq!(approved.items.len(), 1);
    assert_eq!(approved.items[0].id, id);
    let refused = approvals::list(&ax.fx.state, ApprovalStatus::Refused, page())
        .await
        .unwrap();
    assert!(refused.items.is_empty());
}

#[tokio::test]
async fn detail_shows_code_and_checks() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    let detail = approvals::get(&ax.fx.state, &id).await.unwrap();
    assert_eq!(detail.code.as_deref(), Some(CODE));
    assert!(detail.code_current);
    assert_eq!(detail.approval.status, ApprovalStatus::Pending);
    assert_eq!(detail.checks.len(), 9);
    assert!(
        detail.checks.iter().all(|check| check.ok),
        "{:?}",
        detail.checks
    );
    assert_eq!(detail.checks[0].name, FileCheckName::AllowedDir);
    let current = detail.current.expect("impronta attuale");
    assert_eq!(current.sha256, hex_of("/usr/bin/echo"));
    assert!(current.canonical_path.ends_with("/echo"));

    let missing = approvals::get(&ax.fx.state, &ObjectId::new().to_hex()).await;
    assert!(matches!(missing, Err(ServiceError::NotFound)));
    let bad = approvals::get(&ax.fx.state, "non-un-id").await;
    assert!(matches!(bad, Err(ServiceError::NotFound)));
}

#[tokio::test]
async fn detail_without_current_code_hides_it_and_supersedes() {
    let ax = ax().await;
    let script = ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    change_code_behind_the_back(&ax, &script).await;
    let detail = approvals::get(&ax.fx.state, &id).await.unwrap();
    assert_eq!(detail.code, None);
    assert!(!detail.code_current);
    assert_eq!(detail.approval.status, ApprovalStatus::Superseded);
    // Una seconda lettura lo trova ancora `superseded`.
    let again = approvals::get(&ax.fx.state, &id).await.unwrap();
    assert_eq!(again.approval.status, ApprovalStatus::Superseded);
}

async fn change_code_behind_the_back(ax: &Ax, script: &str) {
    let new_code = "function main(vars) { return { vars: {} }; }";
    let result = ax
        .fx
        .tenant
        .db
        .collection::<mongodb::bson::Document>(SCRIPTS_COLLECTION)
        .update_one(
            doc! { "_id": ObjectId::parse_str(script).unwrap() },
            doc! { "$set": {
                "code": new_code,
                "code_sha256": yggdrasil_heimdall::scripts::code_sha256(new_code),
            } },
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
}

#[tokio::test]
async fn approve_writes_program_with_hashes() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    let view = approvals::approve(&ax.fx.state, &ax.ctx, &id, Some("ok".to_string()))
        .await
        .unwrap();
    assert_eq!(view.status, ApprovalStatus::Approved);
    assert_eq!(view.decided_by.as_deref(), Some("root-1"));
    assert!(view.decided_at.is_some());
    assert_eq!(view.note.as_deref(), Some("ok"));
    let program = view.program.expect("programma registrato");
    assert_eq!(program.sha256_at_approval, hex_of("/usr/bin/echo"));
    assert_eq!(program.owner_uid, 0);
    assert!(program.size > 0);
    assert!(program.canonical_path.ends_with("/echo"));
    // L'impronta è informativa: il dettaglio la mostra accanto alla attuale.
    let detail = approvals::get(&ax.fx.state, &id).await.unwrap();
    assert_eq!(
        detail.approval.program.unwrap().sha256_at_approval,
        detail.current.unwrap().sha256
    );
}

#[tokio::test]
async fn approve_with_failed_check_is_program_invalid() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/yggdrasil-non-esiste").await;
    let id = ax.only().await;
    let error = approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap_err();
    let ServiceError::Conflict { field, message } = &error else {
        panic!("atteso Conflict, trovato {error:?}");
    };
    assert_eq!(*field, "program_invalid");
    assert!(message.contains("regular_file"), "{message}");
    // Il record resta in attesa.
    assert_eq!(ax.pending().await.len(), 1);
    let detail = approvals::get(&ax.fx.state, &id).await.unwrap();
    assert!(detail.checks.iter().any(|check| !check.ok));
    assert!(detail.current.is_none());
}

#[tokio::test]
async fn approve_after_code_change_is_superseded() {
    let ax = ax().await;
    let script = ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    // Il codice cambia fra il dettaglio e `approve`.
    change_code_behind_the_back(&ax, &script).await;
    let error = approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap_err();
    assert_eq!(conflict_field(error), "superseded");
    let view = approvals::list(&ax.fx.state, ApprovalStatus::Superseded, page())
        .await
        .unwrap();
    assert_eq!(view.items.len(), 1);
    assert_eq!(view.items[0].id, id);
    assert!(ax.pending().await.is_empty());
    // Anche la richiesta cambiata (stesso codice) la supera.
    let script = ax.script("altro", "/usr/bin/echo").await;
    let id = ax.only().await;
    ax.fx
        .tenant
        .db
        .collection::<mongodb::bson::Document>(SCRIPTS_COLLECTION)
        .update_one(
            doc! { "_id": ObjectId::parse_str(&script).unwrap() },
            doc! { "$set": { "exec.0.args": [{"literal": "--altro"}] } },
        )
        .await
        .unwrap();
    let error = approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap_err();
    assert_eq!(conflict_field(error), "superseded");
}

#[tokio::test]
async fn refuse_requires_note() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    for note in ["", "   ", &"x".repeat(501)] {
        let error = approvals::refuse(&ax.fx.state, &ax.ctx, &id, note.to_string())
            .await
            .unwrap_err();
        assert!(
            matches!(error, ServiceError::Invalid { field: "note", .. }),
            "{error:?}"
        );
    }
    assert_eq!(ax.pending().await.len(), 1);
    let view = approvals::refuse(&ax.fx.state, &ax.ctx, &id, "non serve".to_string())
        .await
        .unwrap();
    assert_eq!(view.status, ApprovalStatus::Refused);
    assert_eq!(view.note.as_deref(), Some("non serve"));
    assert!(view.program.is_none());
    // Il tenant ne vede la nota nel dettaglio dello script.
    let script = scripts::list(
        &ax.fx.state,
        &ax.fx.tenant,
        yggdrasil_server::services::page::PageRequest {
            limit: 10,
            after: None,
        },
        None,
    )
    .await
    .unwrap();
    let detail = scripts::get(&ax.fx.state, &ax.fx.tenant, &script.items[0].id)
        .await
        .unwrap();
    assert_eq!(detail.exec[0].note.as_deref(), Some("non serve"));
}

#[tokio::test]
async fn revoke_only_approved() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    let error = approvals::revoke(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap_err();
    assert_eq!(conflict_field(error), "not_pending");
    approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap();
    let view = approvals::revoke(&ax.fx.state, &ax.ctx, &id, Some("fine".to_string()))
        .await
        .unwrap();
    assert_eq!(view.status, ApprovalStatus::Revoked);
    assert_eq!(view.note.as_deref(), Some("fine"));
    let again = approvals::revoke(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap_err();
    assert_eq!(conflict_field(again), "not_pending");
    let refuse = approvals::refuse(&ax.fx.state, &ax.ctx, &id, "no".to_string())
        .await
        .unwrap_err();
    assert_eq!(conflict_field(refuse), "not_pending");
}

#[tokio::test]
async fn double_approve_is_not_pending() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap();
    let error = approvals::approve(&ax.fx.state, &ax.ctx, &id, None)
        .await
        .unwrap_err();
    assert_eq!(conflict_field(error), "not_pending");
    let missing = approvals::approve(&ax.fx.state, &ax.ctx, &ObjectId::new().to_hex(), None).await;
    assert!(matches!(missing, Err(ServiceError::NotFound)));
}

#[tokio::test]
async fn audit_names_and_subject() {
    let ax = ax().await;
    ax.script("apri", "/usr/bin/echo").await;
    ax.script("chiudi", "/usr/bin/true").await;
    let items = ax.pending().await;
    let (a, b) = (items[0].id.clone(), items[1].id.clone());
    approvals::approve(&ax.fx.state, &ax.ctx, &a, Some("ok".to_string()))
        .await
        .unwrap();
    approvals::revoke(&ax.fx.state, &ax.ctx, &a, None)
        .await
        .unwrap();
    approvals::refuse(&ax.fx.state, &ax.ctx, &b, "no".to_string())
        .await
        .unwrap();
    let entries = platform_audit::list(&ax.fx.state.mongo.control())
        .await
        .unwrap();
    let find = |action: &str| -> Vec<(String, String)> {
        entries
            .iter()
            .filter(|entry| entry.action == action)
            .map(|entry| (entry.user.clone(), entry.subject.clone()))
            .collect()
    };
    let names: Vec<&str> = items.iter().map(|view| view.script_name.as_str()).collect();
    assert_eq!(
        find("script_exec.approve"),
        vec![("root-1".to_string(), format!("acme {} prog", names[0]))]
    );
    assert_eq!(
        find("script_exec.revoke"),
        vec![("root-1".to_string(), format!("acme {} prog", names[0]))]
    );
    assert_eq!(
        find("script_exec.refuse"),
        vec![("root-1".to_string(), format!("acme {} prog", names[1]))]
    );
    let dump = format!("{entries:?}");
    for secret in ["/usr/bin", "--varco", "\"ok\"", CODE] {
        assert!(!dump.contains(secret), "{secret} in {dump}");
    }
}

#[tokio::test]
async fn approve_after_tenant_patch_is_superseded() {
    let ax = ax().await;
    let script = ax.script("apri", "/usr/bin/echo").await;
    let id = ax.only().await;
    let detail = approvals::get(&ax.fx.state, &id).await.unwrap();
    assert!(detail.code_current);
    // Il tenant salva un codice nuovo dal servizio, fra dettaglio e decisione.
    let patch: scripts::ScriptPatchInput =
        serde_json::from_value(json!({"code": "function main(vars) { return null; } // 2"}))
            .unwrap();
    scripts::update(
        &ax.fx.state,
        &ax.fx.tenant,
        &ax.admin,
        &script,
        patch,
        false,
    )
    .await
    .unwrap();
    for refuse in [false, true] {
        let error = if refuse {
            approvals::refuse(&ax.fx.state, &ax.ctx, &id, "no".to_string()).await
        } else {
            approvals::approve(&ax.fx.state, &ax.ctx, &id, None).await
        }
        .unwrap_err();
        assert_eq!(conflict_field(error), "superseded");
    }
    let superseded = approvals::list(&ax.fx.state, ApprovalStatus::Superseded, page())
        .await
        .unwrap();
    assert_eq!(superseded.items.len(), 1);
    assert_eq!(superseded.items[0].id, id);
}
