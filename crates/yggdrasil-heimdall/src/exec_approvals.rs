//! Approvazioni delle richieste `exec` nel database di controllo (Fase 5,
//! pezzo 4b, spec §16.2 e §21, piano P1): forma del documento, nome della
//! collezione e migrazione degli indici.
//!
//! Il tenant non ha nessuna via di scrittura su questo database: solo il
//! servizio della piattaforma cambia lo stato in `approved`, `refused` o
//! `revoked`. Il codice sta in heimdall (che conosce già MongoDB) ma
//! l'owner della migrazione è `"yggdrasil-sandbox"`: il crate sandbox è
//! linkato da `muspell` e deve restare senza MongoDB (P1). Le funzioni di
//! raccolta arrivano nel Task 2.

use crate::runs::{INDEX_NOT_FOUND, NAMESPACE_NOT_FOUND};
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};
use yggdrasil_wire::scripts::{ApprovalStatus, ApprovedProgram, ExecGrant};

pub const SCRIPT_EXEC_APPROVALS: &str = "script_exec_approvals";
/// Indice unico su (`tenant`, `script_id`, `exec_name`, `code_sha256`,
/// `request_sha256`).
pub const APPROVALS_UNIQUE_INDEX: &str = "approval_pair_unique";
/// Indice su `status`.
pub const APPROVALS_STATUS_INDEX: &str = "approval_status";

/// Il documento di `script_exec_approvals` (§16.2, con il `program` del
/// piano P3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecApproval {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub tenant: String,
    pub script_id: String,
    pub script_name: String,
    pub exec_name: String,
    pub revision: u32,
    pub code_sha256: String,
    pub request_sha256: String,
    pub request: ExecGrant,
    pub status: ApprovalStatus,
    #[serde(default)]
    pub program: Option<ApprovedProgram>,
    pub requested_at: DateTime,
    pub requested_by: String,
    #[serde(default)]
    pub decided_at: Option<DateTime>,
    #[serde(default)]
    pub decided_by: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

fn approvals_indexes_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let approvals = db.collection::<Document>(SCRIPT_EXEC_APPROVALS);
        approvals
            .create_index(
                IndexModel::builder()
                    .keys(mongodb::bson::doc! {
                        "tenant": 1,
                        "script_id": 1,
                        "exec_name": 1,
                        "code_sha256": 1,
                        "request_sha256": 1,
                    })
                    .options(
                        IndexOptions::builder()
                            .name(APPROVALS_UNIQUE_INDEX.to_string())
                            .unique(true)
                            .build(),
                    )
                    .build(),
            )
            .await?;
        approvals
            .create_index(
                IndexModel::builder()
                    .keys(mongodb::bson::doc! { "status": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(APPROVALS_STATUS_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie i due indici; i documenti restano. Un indice o una collezione che
/// non ci sono non sono un errore.
fn approvals_indexes_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let approvals = db.collection::<Document>(SCRIPT_EXEC_APPROVALS);
        for name in [APPROVALS_UNIQUE_INDEX, APPROVALS_STATUS_INDEX] {
            match approvals.drop_index(name).await {
                Ok(()) => {}
                Err(error)
                    if matches!(
                        error.kind.as_ref(),
                        mongodb::error::ErrorKind::Command(command)
                            if command.code == NAMESPACE_NOT_FOUND
                                || command.code == INDEX_NOT_FOUND
                    ) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    })
}

/// Migrazioni del database di controllo per le approvazioni exec (§21).
pub const SANDBOX_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-sandbox",
    steps: &[MigrationStep {
        version: 1,
        description: "approvazioni exec: indice unico (tenant, script_id, exec_name, code_sha256, request_sha256) e indice su status",
        up: approvals_indexes_up,
        down: approvals_indexes_down,
    }],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_migration_shape() {
        assert_eq!(SANDBOX_MIGRATIONS.owner, "yggdrasil-sandbox");
        assert_eq!(SANDBOX_MIGRATIONS.steps.len(), 1);
        assert_eq!(SANDBOX_MIGRATIONS.steps[0].version, 1);
        assert_eq!(SCRIPT_EXEC_APPROVALS, "script_exec_approvals");
    }
}
