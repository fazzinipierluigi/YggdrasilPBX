//! Registro delle esecuzioni (spec §14): collezione `flow_runs` del tenant,
//! comune ai due domini (`flow.kind`), scritta da heimdall. Qui le forme dei
//! documenti, le migrazioni (indici e TTL) e la scrittura: un documento
//! `running` all'inizio, un solo aggiornamento alla fine.

use crate::engine::RunEnd;
use crate::limits::{MAX_LOGGED_BODY, MAX_LOGGED_SCRIPT_TEXT, MAX_LOGGED_VAR, MAX_RUN_STEPS};
use futures::TryStreamExt;
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{self, Bson, DateTime, Document, doc};
use mongodb::options::{FindOptions, IndexOptions};
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::time::Duration;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::scripts::Language;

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

/// Tipo di flusso (Ruling P1 del piano del pezzo 3): un solo posto per i
/// due nomi, quello del registro, delle collezioni e della v1
/// ([`FlowKind::as_str`]) e quello corto, primo argomento di `Stasis()`
/// ([`FlowKind::stasis_arg`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlowKind {
    Actuator,
    DynamicRoute,
}

impl FlowKind {
    /// `flow.kind` del registro: `actuator`, `dynamic_route`.
    pub fn as_str(self) -> &'static str {
        match self {
            FlowKind::Actuator => "actuator",
            FlowKind::DynamicRoute => "dynamic_route",
        }
    }

    /// Primo argomento di `Stasis()`: `actuator`, `route`.
    pub fn stasis_arg(self) -> &'static str {
        match self {
            FlowKind::Actuator => "actuator",
            FlowKind::DynamicRoute => "route",
        }
    }

    /// Il tipo dal primo argomento di `Stasis()`; `None` per ogni altro
    /// valore.
    pub fn from_stasis_arg(arg: &str) -> Option<FlowKind> {
        [FlowKind::Actuator, FlowKind::DynamicRoute]
            .into_iter()
            .find(|kind| kind.stasis_arg() == arg)
    }
}

/// Il flusso eseguito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRef {
    /// [`FlowKind::as_str`]: `actuator` o `dynamic_route`.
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
    /// Solo per un passo `script` (spec degli script, §19): campo nuovo
    /// facoltativo, nessuna migrazione.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<ScriptRecord>,
}

/// Una richiesta HTTP di uno script. `url` senza query né frammento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptHttpRecord {
    pub method: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub status: Option<u16>,
    /// Codice di `HttpError` se la richiesta è fallita.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub bytes: Option<u32>,
    pub duration_ms: i64,
    /// Nome del permesso di credenziale usato.
    #[serde(default)]
    pub credential: Option<String>,
}

/// Un programma lanciato da uno script (pezzo 4b): mai stdout né stderr,
/// solo i byte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptExecRecord {
    pub name: String,
    #[serde(default)]
    pub exit: Option<i32>,
    #[serde(default)]
    pub signal: Option<i32>,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub stdout_bytes: u32,
    pub duration_ms: i64,
    /// Codice di `ExecError` se la richiesta è stata rifiutata o è fallita
    /// (`not_granted`, `pending`, `exec_missing`, …; P17).
    #[serde(default)]
    pub error: Option<String>,
}

/// Una riga di `log` dello script, già mascherata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptLogRecord {
    pub level: String,
    pub text: String,
}

/// L'errore dello script: `kind` (`exception`, `memory`, `interrupted`,
/// `invalid_result`, `sandbox`, …), messaggio mascherato, riga.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptErrorRecord {
    pub kind: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
}

/// Un'operazione `db` di uno script (pezzo 6, spec
/// `2026-12-19-phase5-db-design.md` §22): mai i valori dei parametri, mai
/// righe o documenti. `sql` (testo mascherato, o il filtro di MongoDB in
/// Extended JSON) e `message` si scrivono e si mostrano solo con
/// `PersonalData: Lettura`. `Debug` scritto a mano: senza `sql` né
/// `message`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDbRecord {
    /// Nome del permesso di database.
    pub grant: String,
    /// `postgres`, `mysql`, `mssql`, `mongodb`.
    pub engine: String,
    /// `query`, `execute`, `batch`, `find`, `count`, `insert`, `update`,
    /// `delete`.
    pub op: String,
    /// Prima parola dell'SQL in maiuscolo (verbi di `batch` uniti da `+`), o
    /// la collezione per MongoDB. Il `Debug` lo mostra (anche la collezione,
    /// che `DbRequest` nasconde): è il riassunto dell'operazione, come nel
    /// soggetto dell'audit, e non contiene dati delle righe.
    #[serde(default)]
    pub verb: String,
    /// 12 caratteri esadecimali dell'impronta del testo (o del filtro e della
    /// modifica), come nell'audit.
    #[serde(default)]
    pub sha: String,
    /// Testo mascherato, al più [`crate::limits::MAX_LOGGED_DB_SQL`] byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    /// Numero dei parametri.
    #[serde(default)]
    pub params: u32,
    /// Righe o documenti restituiti (`query`, `find`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u32>,
    /// Righe o documenti toccati (scritture).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affected: Option<i64>,
    /// Esito di `count`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(default)]
    pub truncated: bool,
    /// Byte della risposta allo script.
    #[serde(default)]
    pub bytes: u32,
    pub duration_ms: i64,
    /// Codice di `DbError` se l'operazione è fallita.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Messaggio mascherato del database, solo con `PersonalData`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl fmt::Debug for ScriptDbRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptDbRecord")
            .field("grant", &self.grant)
            .field("engine", &self.engine)
            .field("op", &self.op)
            .field("verb", &self.verb)
            .field("sha", &self.sha)
            .field("sql", &self.sql.is_some())
            .field("params", &self.params)
            .field("rows", &self.rows)
            .field("affected", &self.affected)
            .field("count", &self.count)
            .field("truncated", &self.truncated)
            .field("bytes", &self.bytes)
            .field("duration_ms", &self.duration_ms)
            .field("error", &self.error)
            .field("message", &self.message.is_some())
            .finish()
    }
}

/// La voce `script` di un passo (§19): nome e revisione al momento della
/// corsa, impronta corta del codice, richieste, programmi, operazioni sui
/// database, log ed errore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRecord {
    pub id: String,
    pub name: String,
    pub revision: u32,
    #[serde(default)]
    pub language: Language,
    /// Primi 12 caratteri esadecimali di `code_sha256`.
    pub sha: String,
    #[serde(default)]
    pub http: Vec<ScriptHttpRecord>,
    #[serde(default)]
    pub exec: Vec<ScriptExecRecord>,
    #[serde(default)]
    pub logs: Vec<ScriptLogRecord>,
    #[serde(default)]
    pub error: Option<ScriptErrorRecord>,
    /// Operazioni sui database (pezzo 6, §22): campo nuovo facoltativo,
    /// nessuna migrazione; al più [`crate::limits::MAX_LOGGED_DB_OPS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub db: Vec<ScriptDbRecord>,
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
    /// La destinazione dell'esito `goto` o, con [`FlowRun::fallback`], il
    /// ripiego letto all'ammissione.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<Destination>,
    /// Solo per l'esito `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RunError>,
    #[serde(default)]
    pub steps: Vec<StepRecord>,
    /// Vero quando la chiamata è uscita da `err` di un instradamento
    /// dinamico, cioè verso il ripiego; assente nei documenti del pezzo 2.
    #[serde(default)]
    pub fallback: bool,
}

/// Al più `max` byte di `text`, su un confine di carattere.
pub(crate) fn truncate_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn to_b<T: Serialize>(value: &T) -> Result<Bson, DbError> {
    bson::to_bson(value).map_err(|error| DbError::from(mongodb::error::Error::from(error)))
}

fn runs(db: &Database) -> mongodb::Collection<FlowRun> {
    db.collection::<FlowRun>(FLOW_RUNS_COLLECTION)
}

/// Scrive il documento all'inizio dell'esecuzione (esito `running`).
pub async fn start_run(db: &Database, run: &FlowRun) -> Result<ObjectId, DbError> {
    runs(db).insert_one(run).await?;
    Ok(run.id)
}

/// Segno di un testo tagliato dal tetto del registro dei passi `script`.
const TRUNCATED: &str = "…";

/// Tiene al più `budget` byte di `text` (tetto condiviso dalla corsa): oltre,
/// taglia su un confine di carattere e aggiunge [`TRUNCATED`]; a tetto
/// esaurito resta il solo segno.
fn spend(text: &mut String, budget: &mut usize) {
    if text.len() <= *budget {
        *budget -= text.len();
        return;
    }
    let keep = truncate_bytes(text, budget.saturating_sub(TRUNCATED.len())).len();
    text.truncate(keep);
    text.push_str(TRUNCATED);
    *budget = 0;
}

/// Il tetto di [`MAX_LOGGED_SCRIPT_TEXT`] sui passi `script`, in ordine:
/// messaggio d'errore, URL, righe di `log`. A tetto esaurito le righe in più
/// diventano una sola riga che dice quante sono.
fn clamp_script(script: &mut ScriptRecord, budget: &mut usize) {
    if let Some(message) = script.error.as_mut().and_then(|e| e.message.as_mut()) {
        spend(message, budget);
    }
    for url in script.http.iter_mut().filter_map(|h| h.url.as_mut()) {
        spend(url, budget);
    }
    for entry in &mut script.db {
        for text in [entry.sql.as_mut(), entry.message.as_mut()]
            .into_iter()
            .flatten()
        {
            spend(text, budget);
        }
    }
    let mut kept = 0;
    for line in &mut script.logs {
        if *budget == 0 {
            break;
        }
        spend(&mut line.text, budget);
        kept += 1;
    }
    let dropped = script.logs.len() - kept;
    if dropped > 0 {
        script.logs.truncate(kept);
        script.logs.push(ScriptLogRecord {
            level: "warn".into(),
            text: format!("{TRUNCATED} {dropped} righe omesse (limite del registro)"),
        });
    }
}

/// Applica i limiti del registro: 200 voci, corpi a 4 KiB, valori delle
/// variabili a 256 caratteri, testo dei passi `script` a 1 MiB per corsa.
/// I segreti sono già mascherati dal motore.
fn clamp_steps(mut steps: Vec<StepRecord>) -> Vec<StepRecord> {
    steps.truncate(MAX_RUN_STEPS);
    let mut script_budget = MAX_LOGGED_SCRIPT_TEXT;
    for step in &mut steps {
        if let Some(http) = &mut step.http {
            for body in [&mut http.request_body, &mut http.response_body]
                .into_iter()
                .flatten()
            {
                let cut = truncate_bytes(body, MAX_LOGGED_BODY).len();
                body.truncate(cut);
            }
        }
        for var in &mut step.vars {
            if let Some((index, _)) = var.value.char_indices().nth(MAX_LOGGED_VAR) {
                var.value.truncate(index);
            }
        }
        if let Some(script) = &mut step.script {
            clamp_script(script, &mut script_budget);
        }
    }
    steps
}

/// Chiude l'esecuzione con un solo aggiornamento. Un documento sparito (TTL)
/// non è un errore.
///
/// `fallback` è il ripiego dell'instradamento dinamico quando la chiamata è
/// uscita da `err` (spec del pezzo 3, §10.3, Ruling P6): il documento
/// riceve `fallback: true` e il ripiego in `destination`.
pub async fn finish_run(
    db: &Database,
    id: ObjectId,
    end: &RunEnd,
    steps: Vec<StepRecord>,
    ended_at: DateTime,
    fallback: Option<&Destination>,
) -> Result<(), DbError> {
    let collection = db.collection::<Document>(FLOW_RUNS_COLLECTION);
    let Some(started) = collection
        .find_one(doc! { "_id": id })
        .projection(doc! { "started_at": 1 })
        .await?
    else {
        return Ok(());
    };
    let started_at = started.get_datetime("started_at").copied().ok();
    let (outcome, destination, error) = match end {
        RunEnd::Completed => (RunOutcome::Completed, None, None),
        RunEnd::Hangup => (RunOutcome::Hangup, None, None),
        RunEnd::Goto { destination, .. } => (RunOutcome::Goto, Some(destination), None),
        RunEnd::CallerHangup => (RunOutcome::CallerHangup, None, None),
        RunEnd::TimedOut => (RunOutcome::TimedOut, None, None),
        RunEnd::Failed { code, path } => (
            RunOutcome::Failed,
            None,
            Some(RunError {
                code: code.as_str().to_string(),
                step: path.clone(),
            }),
        ),
    };
    let mut set = doc! {
        "outcome": to_b(&outcome)?,
        "ended_at": ended_at,
        "steps": to_b(&clamp_steps(steps))?,
    };
    if let Some(started_at) = started_at {
        set.insert(
            "duration_ms",
            ended_at.timestamp_millis() - started_at.timestamp_millis(),
        );
    }
    if let Some(fallback) = fallback {
        set.insert("fallback", true);
        set.insert("destination", to_b(fallback)?);
    } else if let Some(destination) = destination {
        set.insert("destination", to_b(destination)?);
    }
    if let Some(error) = error {
        set.insert("error", to_b(&error)?);
    }
    collection
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await?;
    Ok(())
}

/// Le esecuzioni `running` senza sessione diventano `interrupted` (avvio del
/// server, riconnessione). Restituisce quante.
///
/// `keep` è l'istantanea delle esecuzioni vive e `cutoff` l'istante preso
/// **prima** dell'istantanea: un'esecuzione cominciata dopo (sessione nata
/// fra l'istantanea e questo aggiornamento) non è nell'istantanea ma ha
/// `started_at >= cutoff`, e resta `running`.
pub async fn interrupt_running(
    db: &Database,
    keep: &HashSet<ObjectId>,
    cutoff: DateTime,
) -> Result<u64, DbError> {
    let keep: Vec<ObjectId> = keep.iter().copied().collect();
    let result = db
        .collection::<Document>(FLOW_RUNS_COLLECTION)
        .update_many(
            doc! {
                "outcome": "running",
                "_id": { "$nin": keep },
                "started_at": { "$lt": cutoff },
            },
            doc! { "$set": { "outcome": "interrupted", "ended_at": DateTime::now() } },
        )
        .await?;
    Ok(result.modified_count)
}

/// L'esecuzione del flusso `flow` sul canale `call_id`, rimasta senza
/// sessione e uscita da `err` di un instradamento dinamico con la
/// riconciliazione, diventa `interrupted` con `fallback: true` e il ripiego
/// (spec del pezzo 3, §10.3). Può essere ancora `running` o già
/// `interrupted` (all'avvio [`interrupt_running`] gira prima della
/// riconciliazione); `ended_at` già scritto resta. Dice se ce n'era una.
pub async fn interrupt_to_fallback(
    db: &Database,
    flow: FlowFilter<'_>,
    call_id: &str,
    fallback: &Destination,
) -> Result<bool, DbError> {
    let result = db
        .collection::<Document>(FLOW_RUNS_COLLECTION)
        .update_many(
            doc! {
                "outcome": { "$in": ["running", "interrupted"] },
                "call_id": call_id,
                "flow.kind": flow.kind,
                "flow.id": flow.id,
            },
            doc! {
                "$set": {
                    "outcome": "interrupted",
                    "fallback": true,
                    "destination": to_b(fallback)?,
                },
                "$min": { "ended_at": DateTime::now() },
            },
        )
        .await?;
    Ok(result.modified_count > 0)
}

/// Il flusso di cui si elencano le esecuzioni.
#[derive(Debug, Clone, Copy)]
pub struct FlowFilter<'a> {
    pub kind: &'a str,
    pub id: ObjectId,
}

/// Esecuzioni di un flusso, dalla più recente, senza `steps`. `cursor` è
/// `(started_at, _id)` dell'ultima riga della pagina precedente.
/// `fallback` filtra le esecuzioni uscite (o no) dal ripiego di un
/// instradamento dinamico (Ruling P7); un documento senza il campo conta
/// come `false`.
pub async fn list_runs(
    db: &Database,
    flow: FlowFilter<'_>,
    outcome: Option<RunOutcome>,
    since: Option<DateTime>,
    fallback: Option<bool>,
    cursor: Option<(DateTime, ObjectId)>,
    limit: i64,
) -> Result<Vec<FlowRun>, DbError> {
    let mut filter = doc! { "flow.kind": flow.kind, "flow.id": flow.id };
    if let Some(outcome) = outcome {
        filter.insert("outcome", to_b(&outcome)?);
    }
    match fallback {
        Some(true) => {
            filter.insert("fallback", true);
        }
        Some(false) => {
            filter.insert("fallback", doc! { "$ne": true });
        }
        None => {}
    }
    let mut and: Vec<Document> = Vec::new();
    if let Some(since) = since {
        and.push(doc! { "started_at": { "$gte": since } });
    }
    if let Some((at, id)) = cursor {
        and.push(doc! { "$or": [
            { "started_at": { "$lt": at } },
            { "started_at": at, "_id": { "$lt": id } },
        ] });
    }
    if !and.is_empty() {
        filter.insert(
            "$and",
            and.into_iter().map(Bson::Document).collect::<Vec<_>>(),
        );
    }
    let options = FindOptions::builder()
        .sort(doc! { "started_at": -1, "_id": -1 })
        .projection(doc! { "steps": 0 })
        .limit(limit)
        .build();
    let cursor = runs(db).find(filter).with_options(options).await?;
    Ok(cursor.try_collect().await?)
}

/// Una esecuzione di un flusso (tipo e id, come [`list_runs`]), con i passi.
pub async fn get_run(
    db: &Database,
    flow: FlowFilter<'_>,
    run_id: ObjectId,
) -> Result<Option<FlowRun>, DbError> {
    Ok(runs(db)
        .find_one(doc! { "_id": run_id, "flow.kind": flow.kind, "flow.id": flow.id })
        .await?)
}

pub(crate) const NAMESPACE_NOT_FOUND: i32 = 26;
pub(crate) const INDEX_NOT_FOUND: i32 = 27;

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
    steps: &[
        MigrationStep {
            version: 1,
            description: "registro delle esecuzioni: indici e TTL di flow_runs",
            up: indexes_up,
            down: indexes_down,
        },
        MigrationStep {
            version: 2,
            description: "script: indice unico di scripts",
            up: crate::scripts::scripts_index_up,
            down: crate::scripts::scripts_index_down,
        },
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson;

    /// Un passo `script` al massimo dei suoi limiti: 50 righe da 500
    /// caratteri di 4 byte, 10 URL da 2048 caratteri, messaggio d'errore.
    fn fat_script_step(index: usize) -> StepRecord {
        let wide = "\u{1f600}".repeat(500);
        StepRecord {
            path: index.to_string(),
            kind: "script".into(),
            started_ms: 0,
            duration_ms: 1,
            result: StepResult::Error,
            error: Some("script".into()),
            http: None,
            branch: None,
            condition_results: Vec::new(),
            vars: Vec::new(),
            script: Some(ScriptRecord {
                id: "id".into(),
                name: "s".into(),
                revision: 1,
                language: Language::Javascript,
                sha: "abc".into(),
                http: (0..10)
                    .map(|_| ScriptHttpRecord {
                        method: "GET".into(),
                        url: Some(format!("https://h.example/{}", "p".repeat(2030))),
                        status: Some(200),
                        error: None,
                        bytes: Some(1),
                        duration_ms: 1,
                        credential: None,
                    })
                    .collect(),
                exec: Vec::new(),
                logs: (0..50)
                    .map(|_| ScriptLogRecord {
                        level: "info".into(),
                        text: wide.clone(),
                    })
                    .collect(),
                error: Some(ScriptErrorRecord {
                    kind: "exception".into(),
                    message: Some(wide.clone()),
                    line: Some(1),
                }),
                db: Vec::new(),
            }),
        }
    }

    /// 200 passi `script` pieni restano ben sotto i 16 MiB di BSON: oltre
    /// il tetto per corsa i testi si tagliano con il segno `…` e le righe
    /// in più lasciano una riga che dice quante sono.
    #[test]
    fn script_records_capped_per_run() {
        let steps: Vec<StepRecord> = (0..MAX_RUN_STEPS).map(fat_script_step).collect();
        let clamped = clamp_steps(steps);
        let size = bson::to_vec(&doc! { "steps": to_b(&clamped).unwrap() })
            .unwrap()
            .len();
        assert!(size < 4 * 1024 * 1024, "registro di {size} byte");
        // Il primo passo resta intero.
        assert_eq!(clamped[0], fat_script_step(0));
        // L'ultimo è tagliato, con i segni.
        let last = clamped[MAX_RUN_STEPS - 1].script.as_ref().unwrap();
        assert!(last.logs.len() <= 1);
        assert!(last.logs.iter().all(|line| line.text.contains("omesse")));
        assert!(
            last.http
                .iter()
                .all(|http| http.url.as_deref() == Some(TRUNCATED))
        );
        let message = last.error.as_ref().unwrap().message.as_deref().unwrap();
        assert_eq!(message, TRUNCATED);
        // Da qualche parte un testo è stato tagliato a metà, con il segno.
        assert!(clamped.iter().any(|step| {
            step.script.as_ref().is_some_and(|script| {
                script
                    .logs
                    .iter()
                    .any(|line| line.text.ends_with(TRUNCATED) && line.text.len() > TRUNCATED.len())
            })
        }));
    }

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
    fn script_record_language_defaults_javascript() {
        let document = doc! { "id": "x", "name": "s", "revision": 1, "sha": "abc" };
        let record: ScriptRecord = bson::from_document(document).unwrap();
        assert_eq!(record.language, Language::Javascript);
        let python =
            doc! { "id": "x", "name": "s", "revision": 1, "language": "python", "sha": "abc" };
        let record: ScriptRecord = bson::from_document(python).unwrap();
        assert_eq!(record.language, Language::Python);
    }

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
            fallback: false,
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
                script: None,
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

    /// I due nomi di un tipo di flusso (Ruling 1 della spec del pezzo 3, P1
    /// del piano): quello del registro e quello corto di `Stasis()`.
    #[test]
    fn flow_kind_names() {
        assert_eq!(FlowKind::Actuator.as_str(), "actuator");
        assert_eq!(FlowKind::DynamicRoute.as_str(), "dynamic_route");
        assert_eq!(FlowKind::Actuator.stasis_arg(), "actuator");
        assert_eq!(FlowKind::DynamicRoute.stasis_arg(), "route");
        assert_eq!(
            FlowKind::from_stasis_arg("route"),
            Some(FlowKind::DynamicRoute)
        );
        assert_eq!(
            FlowKind::from_stasis_arg("actuator"),
            Some(FlowKind::Actuator)
        );
        assert_eq!(FlowKind::from_stasis_arg("dynamic_route"), None);
        assert_eq!(FlowKind::from_stasis_arg(""), None);
    }

    /// Un documento del pezzo 2, senza `fallback`, si legge con `false`.
    #[test]
    fn flow_run_fallback_defaults_false() {
        let mut document = bson::to_document(&FlowRun {
            id: ObjectId::new(),
            flow: FlowRef {
                kind: FlowKind::Actuator.as_str().into(),
                id: ObjectId::new(),
                number: "600".into(),
                name: "Cancello".into(),
            },
            call_id: "1.1".into(),
            caller_number: "201".into(),
            dialed: "600".into(),
            started_at: DateTime::from_millis(1_700_000_000_000),
            ended_at: None,
            duration_ms: None,
            outcome: RunOutcome::Completed,
            destination: None,
            error: None,
            steps: vec![],
            fallback: true,
        })
        .unwrap();
        assert_eq!(document.get_bool("fallback"), Ok(true));
        document.remove("fallback");
        let back: FlowRun = bson::from_document(document).unwrap();
        assert!(!back.fallback);
    }

    #[test]
    fn migration_set_shape() {
        assert_eq!(HEIMDALL_MIGRATIONS.owner, "yggdrasil-heimdall");
        assert_eq!(HEIMDALL_MIGRATIONS.steps.len(), 2);
        assert_eq!(HEIMDALL_MIGRATIONS.steps[0].version, 1);
        assert_eq!(HEIMDALL_MIGRATIONS.steps[1].version, 2);
        assert_eq!(
            HEIMDALL_MIGRATIONS.steps[1].description,
            "script: indice unico di scripts"
        );
    }

    fn step(script: Option<ScriptRecord>) -> StepRecord {
        StepRecord {
            path: "0".into(),
            kind: "script".into(),
            started_ms: 0,
            duration_ms: 12,
            result: StepResult::Ok,
            error: None,
            http: None,
            branch: None,
            condition_results: vec![],
            vars: vec![],
            script,
        }
    }

    /// Un passo scritto prima del pezzo 4 (senza `script`) si legge con
    /// `None`; la voce `script` del §19 va su BSON e torna uguale.
    #[test]
    fn step_record_script_defaults_none() {
        let mut document = bson::to_document(&step(None)).unwrap();
        document.remove("script");
        let back: StepRecord = bson::from_document(document).unwrap();
        assert_eq!(back.script, None);

        let record = ScriptRecord {
            id: "6761a1b2c3d4e5f607182931".into(),
            name: "crm_moroso".into(),
            revision: 4,
            language: Language::Javascript,
            sha: "0123456789ab".into(),
            http: vec![ScriptHttpRecord {
                method: "GET".into(),
                url: Some("https://crm.example.com/clienti".into()),
                status: Some(200),
                error: None,
                bytes: Some(321),
                duration_ms: 40,
                credential: Some("crm".into()),
            }],
            exec: vec![ScriptExecRecord {
                name: "cancello".into(),
                exit: Some(0),
                signal: None,
                timed_out: false,
                stdout_bytes: 3,
                duration_ms: 8,
                error: None,
            }],
            logs: vec![ScriptLogRecord {
                level: "info".into(),
                text: "trovato".into(),
            }],
            error: Some(ScriptErrorRecord {
                kind: "exception".into(),
                message: Some("x is not defined".into()),
                line: Some(3),
            }),
            db: vec![db_record()],
        };
        let document = bson::to_document(&step(Some(record.clone()))).unwrap();
        let script = document.get_document("script").unwrap();
        assert_eq!(script.get_str("sha").unwrap(), "0123456789ab");
        let back: StepRecord = bson::from_document(document).unwrap();
        assert_eq!(back.script, Some(record));
    }

    /// Un `exec` scritto prima del pezzo 4b (senza `error`) si legge con
    /// `None`; il codice dell'errore va su BSON e torna uguale (P17).
    #[test]
    fn exec_record_error_defaults_none() {
        let record = ScriptExecRecord {
            name: "cancello".into(),
            exit: None,
            signal: None,
            timed_out: false,
            stdout_bytes: 0,
            duration_ms: 1,
            error: Some("pending".into()),
        };
        let mut document = bson::to_document(&record).unwrap();
        assert_eq!(document.get_str("error"), Ok("pending"));
        let back: ScriptExecRecord = bson::from_document(document.clone()).unwrap();
        assert_eq!(back, record);
        document.remove("error");
        let old: ScriptExecRecord = bson::from_document(document).unwrap();
        assert_eq!(old.error, None);
    }

    fn db_record() -> ScriptDbRecord {
        ScriptDbRecord {
            grant: "crm".into(),
            engine: "postgres".into(),
            op: "execute".into(),
            verb: "UPDATE".into(),
            sha: "0123456789ab".into(),
            sql: Some("UPDATE clienti SET scaduto = $1 WHERE telefono = '0612000800'".into()),
            params: 1,
            rows: None,
            affected: Some(3),
            count: None,
            truncated: false,
            bytes: 40,
            duration_ms: 12,
            error: Some("database".into()),
            message: Some("violazione su 0612000800".into()),
        }
    }

    /// Un registro scritto prima del pezzo 6 (senza `db`) si legge con la
    /// lista vuota, e una lista vuota non si scrive.
    #[test]
    fn script_record_db_defaults_empty() {
        let document = doc! { "id": "x", "name": "s", "revision": 1, "sha": "abc" };
        let record: ScriptRecord = bson::from_document(document).unwrap();
        assert!(record.db.is_empty());
        let written = bson::to_document(&record).unwrap();
        assert!(!written.contains_key("db"), "{written}");
        let mut with_db = record;
        with_db.db = vec![db_record()];
        let written = bson::to_document(&with_db).unwrap();
        let entry = written.get_array("db").unwrap()[0].as_document().unwrap();
        assert_eq!(entry.get_str("verb"), Ok("UPDATE"));
        assert_eq!(entry.get_i64("affected"), Ok(3));
        assert!(!entry.contains_key("rows") && !entry.contains_key("count"));
        let back: ScriptRecord = bson::from_document(written).unwrap();
        assert_eq!(back, with_db);
        // Una voce minima (solo i campi obbligatori) si legge.
        let entry: ScriptDbRecord = bson::from_document(
            doc! { "grant": "crm", "engine": "mongodb", "op": "find", "duration_ms": 1_i64 },
        )
        .unwrap();
        assert_eq!(entry.sql, None);
        assert!(!entry.truncated);
    }

    #[test]
    fn script_db_record_debug_hides_sql() {
        let text = format!("{:?}", db_record());
        for hidden in ["clienti", "0612000800", "violazione", "SET scaduto"] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
        assert!(text.contains("UPDATE") && text.contains("crm"), "{text}");
        let record = ScriptRecord {
            id: "x".into(),
            name: "s".into(),
            revision: 1,
            language: Language::Javascript,
            sha: "abc".into(),
            http: vec![],
            exec: vec![],
            logs: vec![],
            error: None,
            db: vec![db_record()],
        };
        let text = format!("{record:?}");
        assert!(!text.contains("0612000800"), "{text}");
    }
}
