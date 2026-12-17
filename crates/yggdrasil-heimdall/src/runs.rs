//! Registro delle esecuzioni (spec §14): collezione `flow_runs` del tenant,
//! comune ai due domini (`flow.kind`), scritta da heimdall. Qui le forme dei
//! documenti e le migrazioni (indici e TTL); la scrittura arriva con il
//! motore (Task 5).

use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};
use yggdrasil_wire::destination::Destination;

pub const FLOW_RUNS_COLLECTION: &str = "flow_runs";

/// Conservazione del registro: 7 giorni su `started_at`.
const RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Indice dell'elenco di un attuatore, dal più recente (nome predefinito).
const LIST_INDEX: &str = "flow.kind_1_flow.id_1_started_at_-1__id_-1";
const TTL_INDEX: &str = "started_at_1";

/// Esito di un'esecuzione. `completed` = arrivo in fondo alla sequenza,
/// `hangup` = passo `hangup` esplicito (Ruling P8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Running,
    Completed,
    Hangup,
    Goto,
    CallerHangup,
    Failed,
    TimedOut,
    Rejected,
    Interrupted,
}

/// Esito di un passo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepResult {
    Ok,
    Error,
    /// Errore preso dal ramo `on_error`.
    HandledError,
    Cancelled,
}

/// Il flusso eseguito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRef {
    /// `actuator` (dal pezzo 3 anche `route`).
    pub kind: String,
    pub id: ObjectId,
    pub number: String,
    pub name: String,
}

/// Errore che ha chiuso l'esecuzione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunError {
    pub code: String,
    /// Percorso del passo; vuoto se l'errore non è di un passo.
    pub step: String,
}

/// La richiesta HTTP di un passo. `request_body` è `None` se il passo usa
/// una credenziale; `response_body` ha il segreto sostituito da `***`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRecord {
    pub method: String,
    /// Solo origine e percorso: mai la query.
    pub url: String,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub bytes: Option<u32>,
    #[serde(default)]
    pub request_body: Option<String>,
    #[serde(default)]
    pub response_body: Option<String>,
}

/// Una variabile dopo un passo, valore troncato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VarRecord {
    pub name: String,
    pub value: String,
}

/// Un passo eseguito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    /// `2.then.0`.
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub started_ms: i64,
    pub duration_ms: i64,
    pub result: StepResult,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub http: Option<HttpRecord>,
    /// `then` o `else`, solo per un `if`.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub condition_results: Vec<bool>,
    #[serde(default)]
    pub vars: Vec<VarRecord>,
}

/// Il documento di `flow_runs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRun {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub flow: FlowRef,
    pub call_id: String,
    pub caller_number: String,
    pub dialed: String,
    pub started_at: DateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    pub outcome: RunOutcome,
    /// Solo per l'esito `goto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<Destination>,
    /// Solo per l'esito `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RunError>,
    #[serde(default)]
    pub steps: Vec<StepRecord>,
}

const NAMESPACE_NOT_FOUND: i32 = 26;
const INDEX_NOT_FOUND: i32 = 27;

fn indexes_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let runs = db.collection::<Document>(FLOW_RUNS_COLLECTION);
        runs.create_index(
            IndexModel::builder()
                .keys(doc! { "flow.kind": 1, "flow.id": 1, "started_at": -1, "_id": -1 })
                .options(IndexOptions::builder().name(LIST_INDEX.to_string()).build())
                .build(),
        )
        .await?;
        runs.create_index(
            IndexModel::builder()
                .keys(doc! { "started_at": 1 })
                .options(
                    IndexOptions::builder()
                        .name(TTL_INDEX.to_string())
                        .expire_after(RETENTION)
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
fn indexes_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let runs = db.collection::<Document>(FLOW_RUNS_COLLECTION);
        for name in [LIST_INDEX, TTL_INDEX] {
            match runs.drop_index(name).await {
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

pub const HEIMDALL_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-heimdall",
    steps: &[MigrationStep {
        version: 1,
        description: "registro delle esecuzioni: indici e TTL di flow_runs",
        up: indexes_up,
        down: indexes_down,
    }],
};

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson;

    #[test]
    fn run_outcome_serde_names() {
        for (outcome, name) in [
            (RunOutcome::Running, "running"),
            (RunOutcome::Completed, "completed"),
            (RunOutcome::Hangup, "hangup"),
            (RunOutcome::Goto, "goto"),
            (RunOutcome::CallerHangup, "caller_hangup"),
            (RunOutcome::Failed, "failed"),
            (RunOutcome::TimedOut, "timed_out"),
            (RunOutcome::Rejected, "rejected"),
            (RunOutcome::Interrupted, "interrupted"),
        ] {
            assert_eq!(
                serde_json::to_string(&outcome).unwrap(),
                format!("\"{name}\"")
            );
            assert_eq!(
                bson::to_bson(&outcome).unwrap(),
                bson::Bson::String(name.into())
            );
            let back: RunOutcome = serde_json::from_str(&format!("\"{name}\"")).unwrap();
            assert_eq!(back, outcome);
        }
        for (result, name) in [
            (StepResult::Ok, "ok"),
            (StepResult::Error, "error"),
            (StepResult::HandledError, "handled_error"),
            (StepResult::Cancelled, "cancelled"),
        ] {
            assert_eq!(
                serde_json::to_string(&result).unwrap(),
                format!("\"{name}\"")
            );
        }
    }

    /// Il documento di §14 va su BSON e torna uguale; i campi facoltativi
    /// assenti non si scrivono.
    #[test]
    fn flow_run_document_roundtrip() {
        let run = FlowRun {
            id: ObjectId::new(),
            flow: FlowRef {
                kind: "actuator".into(),
                id: ObjectId::new(),
                number: "600".into(),
                name: "Cancello".into(),
            },
            call_id: "1700000000.1".into(),
            caller_number: "201".into(),
            dialed: "600".into(),
            started_at: DateTime::from_millis(1_700_000_000_000),
            ended_at: None,
            duration_ms: None,
            outcome: RunOutcome::Running,
            destination: None,
            error: None,
            steps: vec![StepRecord {
                path: "0".into(),
                kind: "http".into(),
                started_ms: 3,
                duration_ms: 120,
                result: StepResult::Ok,
                error: None,
                http: Some(HttpRecord {
                    method: "GET".into(),
                    url: "https://a.example/x".into(),
                    status: Some(200),
                    bytes: Some(12),
                    request_body: None,
                    response_body: Some("***".into()),
                }),
                branch: None,
                condition_results: vec![],
                vars: vec![VarRecord {
                    name: "stato".into(),
                    value: "open".into(),
                }],
            }],
        };
        let document = bson::to_document(&run).unwrap();
        assert!(!document.contains_key("ended_at"));
        assert!(!document.contains_key("destination"));
        assert!(!document.contains_key("error"));
        let first = document.get_array("steps").unwrap()[0]
            .as_document()
            .unwrap();
        assert_eq!(first.get_str("type").unwrap(), "http");
        let back: FlowRun = bson::from_document(document).unwrap();
        assert_eq!(back, run);
    }

    #[test]
    fn migration_set_shape() {
        assert_eq!(HEIMDALL_MIGRATIONS.owner, "yggdrasil-heimdall");
        assert_eq!(HEIMDALL_MIGRATIONS.steps.len(), 1);
        assert_eq!(HEIMDALL_MIGRATIONS.steps[0].version, 1);
    }
}
