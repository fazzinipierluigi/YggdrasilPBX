//! `ServerScripts`, la porta [`yggdrasil_heimdall::ports::ScriptPort`] del
//! server (Fase 5, pezzo 4a, spec `2026-12-17-phase5-muspell-js-design.md`
//! §9, §14.3, §14.4, §15, §19, §27, ADR-0008).
//!
//! Per ogni passo `script`:
//!
//! 1. legge lo script **al momento del passo** (codice e permessi correnti);
//! 2. senza isolamento confermato dalla sonda fallisce subito con `sandbox`,
//!    senza avviare processi (fail closed, §10.6);
//! 3. attende un posto del limitatore dentro il tempo del passo (§18);
//! 4. avvia `muspell run` (un processo per passo, gruppo proprio) dal task
//!    della sessione, cioè da un worker di tokio: `PR_SET_PDEATHSIG` è legato
//!    al thread che crea il processo, che con `spawn_blocking` potrebbe finire
//!    prima della corsa;
//! 5. scrive `init` e non scrive altro finché `ready` non conferma Landlock
//!    (ABI ≥ 1), seccomp e `no_new_privs`;
//! 6. media `http` ([`crate::scripts::mediate`]) ed `exec` (pezzo 4b,
//!    [`crate::scripts::exec`]: conteggio, `stdin`, nome, stato del record
//!    per la coppia della corsa, argomenti, sonda, controlli sul file, tempo,
//!    limitatore, `muspell exec`), raccoglie `log`; maschera righe, errori e
//!    `vars` con ogni credenziale risolta nella corsa;
//! 7. si ferma poco prima del tempo del passo: oltre, uccide il gruppo
//!    (`http` blocca `muspell` in lettura, fuori dall'interruzione di QuickJS
//!    e da `RLIMIT_CPU`) e restituisce `timeout` **con** il registro.
//!
//! Ogni via d'uscita uccide il gruppo: il tempo del passo qui, la caduta del
//! futuro (tempo complessivo, riaggancio) e il panico del task con il `Drop`
//! di [`ScriptChild`]. Nel log solo tenant, id e revisione dello script,
//! esito, durata, numero di richieste e di `exec`; di stderr di `muspell`
//! solo la misura a `debug` (al più 16 KiB letti), mai il testo. Di un `exec` mai argomenti, `stdin`
//! né uscite, né nel log né nel registro (solo i byte di `stdout`).
//!
//! Script Python (pezzo 5, spec `2026-12-19-phase5-python-design.md` §11.5,
//! §15, Ruling P10): `init.language` viene dallo script letto al passo. Una
//! crescita della memoria che RustPython fa con `realloc` in un percorso
//! non fallibile esaurisce il tetto dell'allocatore e `muspell` finisce con
//! SIGABRT e «memory allocation of N bytes failed» su stderr: per uno
//! script Python quella morte è `memory`. Lo script sceglie cosa scrivere
//! su stderr, quindi può solo dare un'etichetta diversa alla propria
//! morte per SIGABRT; per JavaScript SIGABRT resta `script`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::exec_rules::request_sha256;
use yggdrasil_heimdall::limits::{
    MAX_EXEC_STDIN, MAX_LOGGED_DB_OPS, MAX_SCRIPT_EXEC_PER_RUN, MAX_SCRIPT_HTTP_REQUESTS,
    MAX_SCRIPT_LOG_CHARS, MAX_SCRIPT_LOG_LINES, MAX_SCRIPT_RESULT_BYTES, SCRIPT_EXIT_GRACE_MS,
};
use yggdrasil_heimdall::ports::{ScriptFailure, ScriptOutcome, ScriptPort, ScriptRun, SecretPort};
use yggdrasil_heimdall::runs::{
    ScriptErrorRecord, ScriptExecRecord, ScriptLogRecord, ScriptRecord,
};
use yggdrasil_heimdall::scripts::{Script, find_script};
use yggdrasil_sandbox::client::{ClientError, ExitInfo, ScriptChild};
use yggdrasil_sandbox::frame::FrameError;
use yggdrasil_sandbox::proto::{
    ChildMsg, DbReplyError, ErrorKind, ExecResponse, Init, LogLevel, Mode, PROTOCOL_VERSION,
    ReplyError, ServerMsg,
};
use yggdrasil_wire::scripts::Language as ScriptLanguage;

use crate::scripts::db::audit::DbAuditSink;
use crate::scripts::db::connect::{ConnectCtx, DbCode};
use crate::scripts::db::{DbMediator, DbRunContext};
use crate::scripts::exec::{
    EXEC_MARGIN, ExecApprovalSource, ExecCode, LIMITER_WAIT, MIN_EXEC_TIME, authorize, check_name,
    launch,
};
use crate::scripts::mediate::{HttpAsk, Mediator};
use crate::scripts::program::verify_program;
use crate::scripts::sandbox::child_limits;
use crate::scripts::{ScriptsShared, child_language};
use crate::webhooks::WebhooksShared;

/// La corsa si ferma questo tempo prima della scadenza del passo, così il
/// registro arriva al motore prima che il motore lasci cadere il futuro.
const STOP_MARGIN: Duration = Duration::from_millis(100);
/// Byte di stderr di `muspell` letti dopo un fallimento (P10 e misura).
const STDERR_CAP: usize = 16 * 1024;
/// Tempo massimo per leggere stderr dopo la fine del processo.
const STDERR_WAIT: Duration = Duration::from_millis(200);
/// Caratteri del messaggio d'errore dello script nel registro.
const MAX_ERROR_CHARS: usize = 512;
/// Caratteri del nome di una richiesta `exec` nel registro.
const MAX_EXEC_NAME_CHARS: usize = 64;
/// Inizio della riga che l'allocatore di Rust scrive prima di `abort`
/// quando un'allocazione non fallibile non riesce (P10).
const ALLOC_FAILED: &str = "memory allocation of ";

/// Dove `ServerScripts` legge gli script del tenant.
pub trait ScriptSource: Send + Sync {
    /// Lo script con id esadecimale `id`; `Ok(None)` se non c'è (o l'id non
    /// è valido), `Err` se la lettura fallisce (dettaglio già nel log).
    fn find<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<Script>, ()>>;
}

/// Gli script nel database del tenant.
pub struct TenantScripts {
    pub db: Database,
}

impl ScriptSource for TenantScripts {
    fn find<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<Script>, ()>> {
        Box::pin(async move {
            let Ok(id) = ObjectId::parse_str(id) else {
                return Ok(None);
            };
            find_script(&self.db, &id).await.map_err(|error| {
                tracing::debug!("script: lettura dello script non riuscita: {error}");
            })
        })
    }
}

/// La porta degli script di un tenant (vedi il commento del modulo).
pub struct ServerScripts {
    pub tenant: String,
    pub scripts: ScriptsShared,
    pub source: Arc<dyn ScriptSource>,
    pub secrets: Arc<dyn SecretPort>,
    pub webhooks: WebhooksShared,
    /// Stato delle approvazioni `exec` (pezzo 4b).
    pub approvals: Arc<dyn ExecApprovalSource>,
    /// Fuso IANA del tenant, già validato: `TZ` dei programmi (P18).
    pub timezone: String,
    /// Audit delle scritture sui database degli script (pezzo 6, §21).
    pub audit: Arc<dyn DbAuditSink>,
}

impl ScriptPort for ServerScripts {
    fn run(
        &self,
        request: ScriptRun,
        timeout: Duration,
    ) -> BoxFuture<'_, Result<ScriptOutcome, ScriptFailure>> {
        Box::pin(self.execute(request, timeout))
    }
}

/// Conteggi del log di fine passo: richieste HTTP, operazioni `db` e
/// scritture.
#[derive(Default)]
struct Counts {
    requests: usize,
    db: usize,
    db_writes: usize,
}

/// Fine della conversazione con `muspell`.
enum End {
    Result {
        vars: BTreeMap<String, String>,
        destination: Option<String>,
    },
    /// `error` dello script (già nel registro).
    Failed(StepErrorCode),
    /// Cornice oltre 1 MiB: processo ucciso, `script`.
    TooLarge,
    /// Messaggio fuori protocollo: processo ucciso, `sandbox` con `warn`.
    Protocol(&'static str),
    /// Flusso chiuso o interrotto: l'esito lo dice l'uscita del processo.
    Broken,
}

impl ServerScripts {
    // Il tipo dell'errore è quello della porta del motore (Ruling P5).
    #[allow(clippy::result_large_err)]
    async fn execute(
        &self,
        request: ScriptRun,
        timeout: Duration,
    ) -> Result<ScriptOutcome, ScriptFailure> {
        let started = Instant::now();
        let stop_at = started + timeout.saturating_sub(STOP_MARGIN);
        let mut record = ScriptRecord {
            id: request.script_id.clone(),
            name: String::new(),
            revision: 0,
            // Segnaposto: sostituito dal linguaggio dello script appena letto.
            language: ScriptLanguage::Javascript,
            sha: String::new(),
            http: Vec::new(),
            exec: Vec::new(),
            logs: Vec::new(),
            error: None,
            db: Vec::new(),
        };
        let mut counts = Counts::default();
        let result = self
            .attempt(&request, stop_at, &mut record, &mut counts)
            .await;
        let outcome = match &result {
            Ok(_) => "ok",
            Err(code) => code.as_str(),
        };
        tracing::info!(
            tenant = %self.tenant,
            script = %request.script_id,
            revision = record.revision,
            outcome,
            duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            requests = counts.requests,
            exec = record.exec.len(),
            db = counts.db,
            db_writes = counts.db_writes,
            "script: passo eseguito"
        );
        match result {
            Ok((vars, destination)) => Ok(ScriptOutcome {
                vars,
                destination,
                record,
            }),
            Err(code) => Err(ScriptFailure { code, record }),
        }
    }

    /// La corsa: `Ok` con le variabili (già mascherate) e la destinazione,
    /// `Err` con il codice del passo e `record.error` già scritto.
    async fn attempt(
        &self,
        request: &ScriptRun,
        stop_at: Instant,
        record: &mut ScriptRecord,
        counts: &mut Counts,
    ) -> Result<(BTreeMap<String, String>, Option<String>), StepErrorCode> {
        let script = match self.source.find(&request.script_id).await {
            Ok(Some(script)) => script,
            Ok(None) => {
                return Err(fail(record, StepErrorCode::Script, "missing", None, None));
            }
            Err(()) => {
                return Err(fail(
                    record,
                    StepErrorCode::Script,
                    "unavailable",
                    None,
                    None,
                ));
            }
        };
        record.name = script.name.clone();
        record.revision = script.revision;
        record.language = script.language;
        record.sha = script.code_sha256.chars().take(12).collect();

        // Fail closed: senza una sonda riuscita nessun processo.
        if !self.scripts.sandbox.status().available {
            return Err(fail(record, StepErrorCode::Sandbox, "sandbox", None, None));
        }
        let Some(_permit) = self.scripts.limiter.acquire(&self.tenant, stop_at).await else {
            return Err(fail(record, StepErrorCode::Timeout, "timeout", None, None));
        };
        let mut child = match ScriptChild::spawn(self.scripts.sandbox.muspell(), Mode::Run) {
            Ok(child) => child,
            Err(error) => {
                tracing::debug!(tenant = %self.tenant, "script: muspell non avviato: {error}");
                return Err(fail(record, StepErrorCode::Sandbox, "sandbox", None, None));
            }
        };

        let mut mediator =
            Mediator::new(&self.webhooks, &self.tenant, &script, self.secrets.as_ref());
        let mut execs = ExecContext {
            ports: self,
            script_id: script.id.to_hex(),
            stop_at,
            sent: 0,
        };
        let mut dbs = DbMediator::new(DbRunContext {
            tenant: self.tenant.clone(),
            script_id: script.id.to_hex(),
            script_name: script.name.clone(),
            grants: script.databases.clone(),
            network: script.network.clone(),
            secrets: self.secrets.clone(),
            deadline: stop_at,
            origin: request.origin.clone(),
            audit: self.audit.clone(),
            connect: ConnectCtx::current(&self.tenant, &self.webhooks, &self.scripts),
            bridge: self.scripts.db_bridge.clone(),
        });
        let end = tokio::time::timeout_at(
            tokio::time::Instant::from_std(stop_at),
            converse(
                &mut child,
                &mut mediator,
                &mut execs,
                &mut dbs,
                &script,
                request,
                stop_at,
                record,
            ),
        )
        .await;
        counts.requests = mediator.sent();
        counts.db = dbs.ops();
        counts.db_writes = dbs.writes();
        // Ogni attesa dopo l'ultimo messaggio resta entro `stop_at`: il motore
        // lascia cadere il futuro allo scadere del passo, e il risultato con
        // lui. Oltre, `wait_exit` uccide il gruppo e raccoglie il processo.
        let grace = || {
            Duration::from_millis(SCRIPT_EXIT_GRACE_MS)
                .min(stop_at.saturating_duration_since(Instant::now()))
        };
        // Lo stderr si legge una volta sola (P10 o misura nel log).
        let mut stderr: Option<String> = None;
        let result = match end {
            Err(_) => {
                if let Some(entry) = mediator.interrupted()
                    && record.http.len() < MAX_SCRIPT_HTTP_REQUESTS
                {
                    record.http.push(entry);
                }
                if let Some(entry) = dbs.interrupted(&mediator)
                    && record.db.len() < MAX_LOGGED_DB_OPS
                {
                    record.db.push(entry);
                }
                // Connessioni chiuse e operazione in corso annullata sul
                // server prima di rispondere.
                drop(dbs);
                child.kill_group();
                child.wait_exit(Duration::ZERO).await;
                Err(fail(record, StepErrorCode::Timeout, "timeout", None, None))
            }
            Ok(End::TooLarge) => {
                child.kill_group();
                child.wait_exit(grace()).await;
                let message = Some("messaggio troppo grande".to_string());
                Err(fail(
                    record,
                    StepErrorCode::Script,
                    "protocol",
                    message,
                    None,
                ))
            }
            Ok(End::Protocol(what)) => {
                child.kill_group();
                child.wait_exit(grace()).await;
                self.warn(&request.script_id, what);
                Err(fail(record, StepErrorCode::Sandbox, "sandbox", None, None))
            }
            Ok(End::Broken) => {
                let exit = child.wait_exit(grace()).await;
                // P10: solo per Python e solo per SIGABRT si legge stderr
                // prima di decidere.
                let alloc_failed = if script.language == ScriptLanguage::Python
                    && exit.signal == Some(libc::SIGABRT)
                {
                    let text = read_stderr(&mut child, stop_at).await;
                    let failed = text.as_deref().is_some_and(allocation_failed);
                    stderr = text;
                    failed
                } else {
                    false
                };
                if alloc_failed {
                    Err(fail(record, StepErrorCode::Memory, "memory", None, None))
                } else {
                    Err(self.exit_failure(&request.script_id, exit, record))
                }
            }
            Ok(End::Failed(code)) => {
                let exit = child.wait_exit(grace()).await;
                if exit.signal == Some(libc::SIGSYS) {
                    Err(self.exit_failure(&request.script_id, exit, record))
                } else {
                    Err(code)
                }
            }
            Ok(End::Result { vars, destination }) => {
                let exit = child.wait_exit(grace()).await;
                if exit.signal == Some(libc::SIGSYS) {
                    Err(self.exit_failure(&request.script_id, exit, record))
                } else {
                    accept(request, vars, destination, &mediator, record)
                }
            }
        };
        // Lo stderr serve solo a capire un fallimento, e mai oltre `stop_at`.
        if result.is_err() && stderr.is_none() {
            stderr = read_stderr(&mut child, stop_at).await;
        }
        // Nel log solo l'esito e la misura: lo script sceglie cosa scrivere
        // su stderr e ci può mettere le variabili della chiamata.
        if result.is_err()
            && let Some(stderr) = stderr
            && !stderr.is_empty()
        {
            tracing::debug!(
                tenant = %self.tenant,
                script = %request.script_id,
                outcome = record.error.as_ref().map_or("", |error| error.kind.as_str()),
                stderr_bytes = stderr.len(),
                "script: stderr di muspell non registrato"
            );
        }
        result
    }

    /// Il processo è finito senza un messaggio finale valido.
    fn exit_failure(
        &self,
        script_id: &str,
        exit: ExitInfo,
        record: &mut ScriptRecord,
    ) -> StepErrorCode {
        match exit.signal {
            Some(libc::SIGSYS) => {
                self.warn(
                    script_id,
                    "processo ucciso da seccomp (SIGSYS), violazione dell'isolamento",
                );
                fail(record, StepErrorCode::Sandbox, "sandbox", None, None)
            }
            // `RLIMIT_CPU` (morbido SIGXCPU, rigido SIGKILL).
            Some(libc::SIGXCPU | libc::SIGKILL) => {
                fail(record, StepErrorCode::Timeout, "timeout", None, None)
            }
            _ => fail(
                record,
                StepErrorCode::Script,
                "crash",
                Some("processo dello script terminato senza esito".to_string()),
                None,
            ),
        }
    }

    fn warn(&self, script_id: &str, what: &str) {
        tracing::warn!(tenant = %self.tenant, script = %script_id, "script: {what}");
    }
}

/// Al più [`STDERR_CAP`] byte di stderr di `muspell`, attesi al più
/// [`STDERR_WAIT`] e mai oltre `stop_at`; `None` se il tempo scade.
async fn read_stderr(child: &mut ScriptChild, stop_at: Instant) -> Option<String> {
    let wait = STDERR_WAIT.min(stop_at.saturating_duration_since(Instant::now()));
    tokio::time::timeout(wait, child.read_stderr_capped(STDERR_CAP))
        .await
        .ok()
}

/// Lo stderr di un `muspell` morto per SIGABRT dice che il tetto
/// dell'allocatore è finito: una riga comincia con [`ALLOC_FAILED`] (gli
/// avvisi di Python scritti prima dell'abort la precedono).
fn allocation_failed(stderr: &str) -> bool {
    stderr.lines().any(|line| line.starts_with(ALLOC_FAILED))
}

/// Scrive l'errore nel registro e restituisce il codice.
fn fail(
    record: &mut ScriptRecord,
    code: StepErrorCode,
    kind: &str,
    message: Option<String>,
    line: Option<u32>,
) -> StepErrorCode {
    record.error = Some(ScriptErrorRecord {
        kind: kind.to_string(),
        message,
        line,
    });
    code
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Il risultato dello script, controllato di nuovo (il figlio non è
/// fidato): variabili solo fra gli `outputs`, al più 4 KiB ciascuna,
/// destinazione fra quelle del passo; valori mascherati.
fn accept(
    request: &ScriptRun,
    vars: BTreeMap<String, String>,
    destination: Option<String>,
    mediator: &Mediator<'_>,
    record: &mut ScriptRecord,
) -> Result<(BTreeMap<String, String>, Option<String>), StepErrorCode> {
    let vars_ok = vars.iter().all(|(name, value)| {
        request.outputs.contains(name) && value.len() <= MAX_SCRIPT_RESULT_BYTES
    });
    let destination_ok = destination
        .as_ref()
        .is_none_or(|key| request.destinations.contains(key));
    if !vars_ok || !destination_ok {
        let message = Some("risultato non valido".to_string());
        return Err(fail(
            record,
            StepErrorCode::Script,
            "invalid_result",
            message,
            None,
        ));
    }
    let vars = vars
        .into_iter()
        .map(|(name, value)| {
            let masked = mediator.mask(&value);
            (name, masked)
        })
        .collect();
    Ok((vars, destination))
}

/// `init`, `ready`, poi i messaggi dello script fino a quello finale.
// Un argomento per ognuno dei mediatori della corsa (rete, `exec`, database)
// più lo stato del passo: raggrupparli non toglie nulla.
#[allow(clippy::too_many_arguments)]
async fn converse(
    child: &mut ScriptChild,
    mediator: &mut Mediator<'_>,
    execs: &mut ExecContext<'_>,
    dbs: &mut DbMediator,
    script: &Script,
    request: &ScriptRun,
    stop_at: Instant,
    record: &mut ScriptRecord,
) -> End {
    let remaining = stop_at.saturating_duration_since(Instant::now());
    let init = ServerMsg::Init(Init {
        v: PROTOCOL_VERSION,
        mode: Mode::Run,
        language: child_language(script.language),
        code: script.code.clone(),
        vars: request.vars.clone(),
        deadline_ms: u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
        limits: child_limits(),
        outputs: request.outputs.clone(),
        destinations: request.destinations.clone(),
        http_grants: script.credentials.iter().map(|c| c.name.clone()).collect(),
        exec_grants: script.exec.iter().map(|e| e.name.clone()).collect(),
        db_grants: script.databases.iter().map(|d| d.name.clone()).collect(),
        exec: None,
    });
    if child.send(&init).await.is_err() {
        return End::Broken;
    }
    // Niente risposte prima di un `ready` completo.
    match child.recv().await {
        Ok(ChildMsg::Ready {
            landlock_abi,
            seccomp: true,
            no_new_privs: true,
            probe: None,
        }) if landlock_abi >= 1 => {}
        Ok(ChildMsg::Error {
            kind: ErrorKind::Sandbox,
            ..
        }) => {
            // Il testo di `muspell` (Landlock, seccomp) non va nel registro.
            fail(record, StepErrorCode::Sandbox, "sandbox", None, None);
            return End::Failed(StepErrorCode::Sandbox);
        }
        Ok(_) => return End::Protocol("protocollo violato: ready mancante o incompleto"),
        Err(error) => return broken(error),
    }
    loop {
        let message = match child.recv().await {
            Ok(message) => message,
            Err(error) => return broken(error),
        };
        match message {
            ChildMsg::Http {
                id,
                method,
                url,
                headers,
                body,
                credential,
                timeout_ms,
            } => {
                let remaining = stop_at.saturating_duration_since(Instant::now());
                let ask = HttpAsk {
                    method,
                    url,
                    headers,
                    body,
                    credential,
                    timeout_ms,
                };
                let (reply, entry) = mediator.request(ask, remaining).await;
                if record.http.len() < MAX_SCRIPT_HTTP_REQUESTS {
                    record.http.push(entry);
                }
                let (ok, err) = match reply {
                    Ok(response) => (Some(response), None),
                    Err(code) => (None, Some(code)),
                };
                let sent = child
                    .send(&ServerMsg::HttpReply {
                        id,
                        ok,
                        err: err.map(|code| ReplyError {
                            code: code.to_string(),
                        }),
                    })
                    .await;
                match sent {
                    Ok(()) => {}
                    // La risposta mascherata e serializzata supera 1 MiB.
                    Err(ClientError::Frame(FrameError::TooLarge)) => {
                        if let Some(last) = record.http.last_mut() {
                            last.status = None;
                            last.error = Some("too_large".to_string());
                        }
                        let reply = ServerMsg::HttpReply {
                            id,
                            ok: None,
                            err: Some(ReplyError {
                                code: "too_large".to_string(),
                            }),
                        };
                        if child.send(&reply).await.is_err() {
                            return End::Broken;
                        }
                    }
                    Err(_) => return End::Broken,
                }
            }
            ChildMsg::Exec {
                id,
                grant,
                args,
                stdin,
            } => {
                let started = Instant::now();
                let reply = execs.exec(script, &grant, args, stdin).await;
                let mut entry = ScriptExecRecord {
                    name: truncate_chars(&grant, MAX_EXEC_NAME_CHARS),
                    exit: None,
                    signal: None,
                    timed_out: false,
                    stdout_bytes: 0,
                    duration_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
                    error: None,
                };
                let (ok, err) = match reply {
                    Ok(response) => {
                        entry.exit = response.exit;
                        entry.signal = response.signal;
                        entry.timed_out = response.timed_out;
                        entry.stdout_bytes =
                            u32::try_from(response.stdout.len()).unwrap_or(u32::MAX);
                        (Some(response), None)
                    }
                    Err(code) => {
                        entry.error = Some(code.as_str().to_string());
                        (None, Some(code))
                    }
                };
                if record.exec.len() < MAX_SCRIPT_EXEC_PER_RUN {
                    record.exec.push(entry);
                }
                let sent = child
                    .send(&ServerMsg::ExecReply {
                        id,
                        ok,
                        err: err.map(|code| ReplyError {
                            code: code.as_str().to_string(),
                        }),
                    })
                    .await;
                match sent {
                    Ok(()) => {}
                    // Non accade con i tetti di 64 KiB e 16 KiB (al più ×6 in
                    // JSON); in ogni caso lo script riceve `limit`.
                    Err(ClientError::Frame(FrameError::TooLarge)) => {
                        if let Some(last) = record.exec.last_mut() {
                            last.error = Some(ExecCode::Limit.as_str().to_string());
                        }
                        let reply = ServerMsg::ExecReply {
                            id,
                            ok: None,
                            err: Some(ReplyError {
                                code: ExecCode::Limit.as_str().to_string(),
                            }),
                        };
                        if child.send(&reply).await.is_err() {
                            return End::Broken;
                        }
                    }
                    Err(_) => return End::Broken,
                }
            }
            // Database degli script (pezzo 6): il `DbMediator` conta le
            // operazioni (oltre `max_db` → `limit`), controlla permesso e
            // limiti, scrive l'audit prima delle scritture e maschera.
            ChildMsg::Db {
                id,
                grant,
                timeout_ms,
                req,
            } => {
                let (reply, entry) = dbs.handle(&grant, timeout_ms, req, mediator).await;
                if record.db.len() < MAX_LOGGED_DB_OPS {
                    record.db.push(entry);
                }
                let (ok, err) = match reply {
                    Ok(value) => (Some(value), None),
                    Err(error) => (None, Some(error)),
                };
                match child.send(&ServerMsg::DbReply { id, ok, err }).await {
                    Ok(()) => {}
                    // La risposta serializzata supera 1 MiB: `too_large`
                    // (i limiti della §19 la tengono comunque sotto).
                    Err(ClientError::Frame(FrameError::TooLarge)) => {
                        if let Some(last) = record.db.last_mut() {
                            last.error = Some(DbCode::TooLarge.as_str().to_string());
                            last.rows = None;
                            last.bytes = 0;
                        }
                        let reply = ServerMsg::DbReply {
                            id,
                            ok: None,
                            err: Some(DbReplyError {
                                code: DbCode::TooLarge.as_str().to_string(),
                                message: None,
                                sqlstate: None,
                                index: None,
                            }),
                        };
                        if child.send(&reply).await.is_err() {
                            return End::Broken;
                        }
                    }
                    Err(_) => return End::Broken,
                }
            }
            ChildMsg::Log { level, text } => {
                if record.logs.len() < MAX_SCRIPT_LOG_LINES {
                    let level = match level {
                        LogLevel::Info => "info",
                        LogLevel::Warn => "warn",
                    };
                    record.logs.push(ScriptLogRecord {
                        level: level.to_string(),
                        text: truncate_chars(&mediator.mask_text(&text), MAX_SCRIPT_LOG_CHARS),
                    });
                }
            }
            ChildMsg::Result { vars, destination } => {
                return End::Result { vars, destination };
            }
            ChildMsg::Error {
                kind,
                message,
                line,
                ..
            } => {
                let (code, name) = match kind {
                    ErrorKind::Exception => (StepErrorCode::Script, "exception"),
                    ErrorKind::InvalidResult => (StepErrorCode::Script, "invalid_result"),
                    ErrorKind::Syntax => (StepErrorCode::Script, "syntax"),
                    ErrorKind::Memory => (StepErrorCode::Memory, "memory"),
                    ErrorKind::Interrupted => (StepErrorCode::Timeout, "interrupted"),
                    ErrorKind::Sandbox => (StepErrorCode::Sandbox, "sandbox"),
                    // Solo il lanciatore `muspell exec` lo manda, e lì
                    // diventa `ExecError` `exec_missing` ([`launch`]): da
                    // `muspell run` è un protocollo violato.
                    ErrorKind::ExecMissing => {
                        return End::Protocol("protocollo violato: exec_missing da muspell run");
                    }
                };
                let hidden = matches!(kind, ErrorKind::Sandbox);
                let message = (!hidden)
                    .then(|| truncate_chars(&mediator.mask_text(&message), MAX_ERROR_CHARS));
                fail(record, code, name, message, line);
                return End::Failed(code);
            }
            ChildMsg::Ready { .. } | ChildMsg::Checked(_) => {
                return End::Protocol("protocollo violato: messaggio fuori sequenza");
            }
        }
    }
}

/// Quello che serve agli `exec` di una corsa: la porta (tenant, stato degli
/// script, approvazioni, fuso), lo script letto all'inizio del passo (P15),
/// la fine della corsa e il conteggio dei messaggi (P17).
struct ExecContext<'a> {
    ports: &'a ServerScripts,
    script_id: String,
    stop_at: Instant,
    sent: usize,
}

impl ExecContext<'_> {
    /// Un messaggio `exec`, nell'ordine dei controlli: conteggio (P17),
    /// `stdin`, nome, stato del record per la coppia della corsa (P15),
    /// argomenti, sonda, controlli sul file (P4), tempo e limitatore (P14),
    /// poi `muspell exec`.
    async fn exec(
        &mut self,
        script: &Script,
        grant: &str,
        args: Vec<String>,
        stdin: Option<String>,
    ) -> Result<ExecResponse, ExecCode> {
        let ports = self.ports;
        let tenant = ports.tenant.as_str();
        self.sent += 1;
        if self.sent > MAX_SCRIPT_EXEC_PER_RUN {
            return Err(ExecCode::Limit);
        }
        let stdin = stdin.unwrap_or_default();
        // Lo stato si legge solo per un nome dello script e uno `stdin` nei
        // limiti: gli altri casi falliscono comunque in `authorize`.
        let status = match script.exec.iter().find(|request| request.name == grant) {
            Some(request) if stdin.len() <= MAX_EXEC_STDIN => ports
                .approvals
                .status(
                    tenant,
                    &self.script_id,
                    grant,
                    &script.code_sha256,
                    &request_sha256(request),
                )
                .await
                // Lettura fallita: nessuna approvazione confermata.
                .unwrap_or(None),
            _ => None,
        };
        let request = authorize(script, grant, &args, stdin.len(), status)?;
        // Fail closed: senza una sonda riuscita nessun lanciatore.
        if !ports.scripts.sandbox.status().available {
            return Err(ExecCode::Sandbox);
        }
        let plan = verify_program(request).await.map_err(|check| {
            tracing::warn!(
                tenant,
                script = %self.script_id,
                exec = %request.name,
                check = check_name(check),
                "script: exec non avviato, programma non conforme (exec_missing)"
            );
            ExecCode::ExecMissing
        })?;
        let deadline = self
            .stop_at
            .checked_sub(EXEC_MARGIN)
            .unwrap_or(self.stop_at);
        let now = Instant::now();
        if deadline.saturating_duration_since(now) < MIN_EXEC_TIME {
            return Err(ExecCode::Timeout);
        }
        let wait_until = deadline.min(now + LIMITER_WAIT);
        let Some(_permit) = ports.scripts.limiter.acquire(tenant, wait_until).await else {
            return Err(ExecCode::Limit);
        };
        let result = launch(
            ports.scripts.sandbox.muspell(),
            plan,
            args,
            stdin,
            &ports.timezone,
            deadline,
        )
        .await;
        if matches!(result, Err(ExecCode::ExecMissing)) {
            tracing::warn!(
                tenant,
                script = %self.script_id,
                exec = %request.name,
                "script: exec non avviato, file del programma cambiato dopo il controllo (exec_missing)"
            );
        }
        result
    }
}

fn broken(error: ClientError) -> End {
    match error {
        ClientError::Frame(FrameError::TooLarge) => End::TooLarge,
        ClientError::Frame(FrameError::Json) => {
            End::Protocol("protocollo violato: messaggio non valido")
        }
        ClientError::Frame(FrameError::Truncated) | ClientError::Write | ClientError::NoPipe => {
            End::Broken
        }
    }
}
