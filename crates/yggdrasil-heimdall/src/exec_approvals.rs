//! Approvazioni delle richieste `exec` nel database di controllo (Fase 5,
//! pezzo 4b, spec §16.2 e §21, piano P1): forma del documento, nome della
//! collezione e migrazione degli indici.
//!
//! Il tenant non ha nessuna via di scrittura su questo database: solo il
//! servizio della piattaforma cambia lo stato in `approved`, `refused` o
//! `revoked`. Il codice sta in heimdall (che conosce già MongoDB) ma
//! l'owner della migrazione è `"yggdrasil-sandbox"`: il crate sandbox è
//! linkato da `muspell` e deve restare senza MongoDB (P1). Le funzioni di
//! raccolta (P9) stanno qui sotto.

use crate::exec_rules::request_sha256;
use crate::runs::{INDEX_NOT_FOUND, NAMESPACE_NOT_FOUND};
use crate::scripts::Script;
use futures::TryStreamExt;
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::{FindOptions, IndexOptions};
use mongodb::{Collection, Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep, is_duplicate_key_error};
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

/// Esito di [`sync_requests`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncOutcome {
    /// Nomi delle richieste create o tornate `pending`.
    pub requested: Vec<String>,
}

fn approvals(control: &Database) -> Collection<ExecApproval> {
    control.collection::<ExecApproval>(SCRIPT_EXEC_APPROVALS)
}

fn status_text(status: ApprovalStatus) -> &'static str {
    match status {
        ApprovalStatus::Pending => "pending",
        ApprovalStatus::Approved => "approved",
        ApprovalStatus::Refused => "refused",
        ApprovalStatus::Revoked => "revoked",
        ApprovalStatus::Superseded => "superseded",
        ApprovalStatus::Withdrawn => "withdrawn",
    }
}

fn bson_error(error: mongodb::bson::ser::Error) -> DbError {
    DbError::Connection(mongodb::error::Error::from(error))
}

/// Ciclo degli stati a ogni salvataggio dello script (P9): crea `pending`
/// per le coppie correnti assenti, riporta a `pending` quelle `superseded` o
/// `withdrawn`, porta a `superseded` i `pending` di coppie non più correnti
/// e a `withdrawn` `pending` e `approved` dei nomi tolti. Idempotente.
pub async fn sync_requests(
    control: &Database,
    tenant: &str,
    script: &Script,
    by: &str,
) -> Result<SyncOutcome, DbError> {
    let collection = approvals(control);
    let script_id = script.id.to_hex();
    let mut requested = Vec::new();
    for grant in &script.exec {
        let request_sha = request_sha256(grant);
        let pair = doc! {
            "tenant": tenant,
            "script_id": &script_id,
            "exec_name": &grant.name,
            "code_sha256": &script.code_sha256,
            "request_sha256": &request_sha,
        };
        match collection.find_one(pair.clone()).await? {
            None => {
                let record = ExecApproval {
                    id: ObjectId::new(),
                    tenant: tenant.to_string(),
                    script_id: script_id.clone(),
                    script_name: script.name.clone(),
                    exec_name: grant.name.clone(),
                    revision: script.revision,
                    code_sha256: script.code_sha256.clone(),
                    request_sha256: request_sha.clone(),
                    request: grant.clone(),
                    status: ApprovalStatus::Pending,
                    program: None,
                    requested_at: DateTime::now(),
                    requested_by: by.to_string(),
                    decided_at: None,
                    decided_by: None,
                    note: None,
                };
                match collection.insert_one(&record).await {
                    Ok(_) => requested.push(grant.name.clone()),
                    // Un salvataggio concorrente l'ha creata: va bene.
                    Err(error) if is_duplicate_key_error(&error) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Some(existing)
                if matches!(
                    existing.status,
                    ApprovalStatus::Superseded | ApprovalStatus::Withdrawn
                ) =>
            {
                let request = mongodb::bson::to_bson(grant).map_err(bson_error)?;
                let result = collection
                    .update_one(
                        doc! {
                            "_id": existing.id,
                            "status": { "$in": ["superseded", "withdrawn"] },
                        },
                        doc! {
                            "$set": {
                                "status": "pending",
                                "script_name": &script.name,
                                "revision": script.revision as i64,
                                "request": request,
                                "requested_at": DateTime::now(),
                                "requested_by": by,
                            },
                            "$unset": {
                                "program": "",
                                "decided_at": "",
                                "decided_by": "",
                                "note": "",
                            },
                        },
                    )
                    .await?;
                if result.modified_count == 1 {
                    requested.push(grant.name.clone());
                }
            }
            Some(_) => {}
        }
        // I `pending` dello stesso nome con un'altra coppia non sono più correnti.
        collection
            .update_many(
                doc! {
                    "tenant": tenant,
                    "script_id": &script_id,
                    "exec_name": &grant.name,
                    "status": "pending",
                    "$or": [
                        { "code_sha256": { "$ne": &script.code_sha256 } },
                        { "request_sha256": { "$ne": &request_sha } },
                    ],
                },
                doc! { "$set": { "status": "superseded" } },
            )
            .await?;
    }
    let names: Vec<&str> = script
        .exec
        .iter()
        .map(|grant| grant.name.as_str())
        .collect();
    collection
        .update_many(
            doc! {
                "tenant": tenant,
                "script_id": &script_id,
                "status": { "$in": ["pending", "approved"] },
                "exec_name": { "$nin": names },
            },
            doc! { "$set": { "status": "withdrawn" } },
        )
        .await?;
    Ok(SyncOutcome { requested })
}

/// Cancellazione dello script: `pending` e `approved` diventano
/// `withdrawn`. Torna il numero di record cambiati.
pub async fn withdraw_script(
    control: &Database,
    tenant: &str,
    script_id: &ObjectId,
) -> Result<u64, DbError> {
    let result = approvals(control)
        .update_many(
            doc! {
                "tenant": tenant,
                "script_id": script_id.to_hex(),
                "status": { "$in": ["pending", "approved"] },
            },
            doc! { "$set": { "status": "withdrawn" } },
        )
        .await?;
    Ok(result.modified_count)
}

/// Il record della coppia (codice, richiesta) di un nome, se c'è.
pub async fn status_for(
    control: &Database,
    tenant: &str,
    script_id: &ObjectId,
    exec_name: &str,
    code_sha256: &str,
    request_sha256: &str,
) -> Result<Option<ExecApproval>, DbError> {
    Ok(approvals(control)
        .find_one(doc! {
            "tenant": tenant,
            "script_id": script_id.to_hex(),
            "exec_name": exec_name,
            "code_sha256": code_sha256,
            "request_sha256": request_sha256,
        })
        .await?)
}

/// Un'approvazione, per `_id` crescente, a cursore.
pub async fn list_approvals(
    control: &Database,
    status: ApprovalStatus,
    after: Option<ObjectId>,
    limit: i64,
) -> Result<Vec<ExecApproval>, DbError> {
    let mut filter = doc! { "status": status_text(status) };
    if let Some(after) = after {
        filter.insert("_id", doc! { "$gt": after });
    }
    let options = FindOptions::builder()
        .sort(doc! { "_id": 1 })
        .limit(limit)
        .build();
    Ok(approvals(control)
        .find(filter)
        .with_options(options)
        .await?
        .try_collect()
        .await?)
}

/// Quante approvazioni attendono la piattaforma.
pub async fn count_pending(control: &Database) -> Result<u64, DbError> {
    Ok(approvals(control)
        .count_documents(doc! { "status": "pending" })
        .await?)
}

pub async fn get_approval(
    control: &Database,
    id: &ObjectId,
) -> Result<Option<ExecApproval>, DbError> {
    Ok(approvals(control).find_one(doc! { "_id": id }).await?)
}

/// Cambia lo stato solo se è ancora `from` (filtro `{_id, status: from}`):
/// `false` se nessun documento corrisponde (un'altra decisione ha vinto).
pub async fn transition(
    control: &Database,
    id: &ObjectId,
    from: ApprovalStatus,
    to: ApprovalStatus,
    by: &str,
    note: Option<String>,
    program: Option<ApprovedProgram>,
) -> Result<bool, DbError> {
    let mut set = doc! {
        "status": status_text(to),
        "decided_at": DateTime::now(),
        "decided_by": by,
    };
    if let Some(note) = note {
        set.insert("note", note);
    }
    if let Some(program) = program {
        set.insert(
            "program",
            mongodb::bson::to_bson(&program).map_err(bson_error)?,
        );
    }
    let result = approvals(control)
        .update_one(
            doc! { "_id": id, "status": status_text(from) },
            doc! { "$set": set },
        )
        .await?;
    Ok(result.modified_count == 1)
}

/// Tutti i record `approved`, per il controllo 19.
pub async fn approved_records(control: &Database) -> Result<Vec<ExecApproval>, DbError> {
    Ok(approvals(control)
        .find(doc! { "status": "approved" })
        .await?
        .try_collect()
        .await?)
}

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
