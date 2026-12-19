//! Esecuzione di un programma approvato dal server (Fase 5, pezzo 4b, spec
//! §16.4-§16.5, piano P5, P14-P16): avvio di `muspell exec` con i file
//! controllati (`dev` e `ino`), raccolta delle uscite con i tetti di 64 KiB e
//! 16 KiB, uccisione del gruppo del lanciatore a ogni via d'uscita.
//!
//! - [`ExecApprovalSource`]: lo stato del record di approvazione per la
//!   coppia (codice, richiesta) della corsa; in produzione
//!   [`ControlApprovals`] sul database di controllo, nei test un finto (mai
//!   un interruttore nel codice di produzione).
//! - [`authorize`]: `stdin`, nome nello script, stato del record, argomenti.
//! - [`launch`]: `muspell exec`, `ready` controllato come per `run`, poi
//!   l'uscita grezza del programma.
//!
//! Mai nel log, nell'audit o nel registro: argomenti, `stdin`, `stdout`,
//! `stderr` del programma.

use std::path::Path;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use yggdrasil_heimdall::exec_approvals::status_for;
use yggdrasil_heimdall::exec_rules::compile_rules;
use yggdrasil_heimdall::limits::{MAX_EXEC_STDERR, MAX_EXEC_STDIN, MAX_EXEC_STDOUT};
use yggdrasil_heimdall::scripts::Script;
use yggdrasil_sandbox::client::ScriptChild;
use yggdrasil_sandbox::proto::{
    ChildMsg, ErrorKind, ExecResponse, ExecSpec, Init, InterpreterRef, Language, Mode,
    PROTOCOL_VERSION, ServerMsg,
};
use yggdrasil_wire::scripts::{ApprovalStatus, ExecGrant, FileCheckName};

use crate::scripts::program::LaunchPlan;
use crate::scripts::sandbox::child_limits;

/// L'`exec` finisce questo tempo prima della corsa, così lo script riceve
/// `exec_reply` e può ancora restituire (P14).
pub const EXEC_MARGIN: Duration = Duration::from_millis(250);
/// Sotto questo tempo rimasto l'`exec` non parte: `timeout` (P14).
pub const MIN_EXEC_TIME: Duration = Duration::from_millis(100);
/// Attesa massima di un posto del limitatore, poi `limit` (P14).
pub const LIMITER_WAIT: Duration = Duration::from_secs(1);
/// Cornici `log` del lanciatore ammesse prima di `ready` (i `read_paths`
/// saltati): oltre è un protocollo violato.
const MAX_LAUNCHER_LOGS: usize = 16;
/// Caratteri di una riga `log` del lanciatore nel log di `debug`.
const MAX_LAUNCHER_LOG_CHARS: usize = 200;

/// Dove `ServerScripts` legge lo stato delle approvazioni `exec`.
pub trait ExecApprovalSource: Send + Sync {
    /// Lo stato del record per (tenant, script, nome, codice, richiesta);
    /// `Ok(None)` senza record, `Err` se la lettura fallisce (dettaglio già
    /// nel log).
    fn status<'a>(
        &'a self,
        tenant: &'a str,
        script_id: &'a str,
        exec_name: &'a str,
        code_sha256: &'a str,
        request_sha256: &'a str,
    ) -> BoxFuture<'a, Result<Option<ApprovalStatus>, ()>>;
}

/// Le approvazioni nel database di controllo (`script_exec_approvals`).
pub struct ControlApprovals {
    pub control: Database,
}

impl ExecApprovalSource for ControlApprovals {
    fn status<'a>(
        &'a self,
        tenant: &'a str,
        script_id: &'a str,
        exec_name: &'a str,
        code_sha256: &'a str,
        request_sha256: &'a str,
    ) -> BoxFuture<'a, Result<Option<ApprovalStatus>, ()>> {
        Box::pin(async move {
            let Ok(script_id) = ObjectId::parse_str(script_id) else {
                return Ok(None);
            };
            match status_for(
                &self.control,
                tenant,
                &script_id,
                exec_name,
                code_sha256,
                request_sha256,
            )
            .await
            {
                Ok(record) => Ok(record.map(|record| record.status)),
                Err(error) => {
                    tracing::warn!(tenant, "script: stato dell'approvazione exec non letto");
                    tracing::debug!(tenant, "script: lettura dell'approvazione exec: {error}");
                    Err(())
                }
            }
        })
    }
}

/// I codici di `ExecError` (§16.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecCode {
    NotGranted,
    Pending,
    Refused,
    Revoked,
    Args,
    ExecMissing,
    Limit,
    Timeout,
    Sandbox,
}

impl ExecCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ExecCode::NotGranted => "not_granted",
            ExecCode::Pending => "pending",
            ExecCode::Refused => "refused",
            ExecCode::Revoked => "revoked",
            ExecCode::Args => "args",
            ExecCode::ExecMissing => "exec_missing",
            ExecCode::Limit => "limit",
            ExecCode::Timeout => "timeout",
            ExecCode::Sandbox => "sandbox",
        }
    }
}

/// Il nome v1 di un controllo sul file, per il log.
pub fn check_name(check: FileCheckName) -> &'static str {
    match check {
        FileCheckName::AllowedDir => "allowed_dir",
        FileCheckName::RegularFile => "regular_file",
        FileCheckName::OwnerRoot => "owner_root",
        FileCheckName::NotWritable => "not_writable",
        FileCheckName::Ancestors => "ancestors",
        FileCheckName::Format => "format",
        FileCheckName::Interpreter => "interpreter",
        FileCheckName::Loader => "loader",
        FileCheckName::ReadPaths => "read_paths",
    }
}

/// I controlli di una richiesta `exec` che non toccano i file, in ordine:
/// `stdin` al più 16 KiB (`limit`); nome fra le richieste dello script della
/// corsa (`not_granted`); stato del record della coppia della corsa
/// (`approved`, altrimenti il codice omonimo; `superseded`, `withdrawn` o
/// nessun record → `not_granted`); argomenti conformi alle regole (`args`).
pub fn authorize<'s>(
    script: &'s Script,
    grant: &str,
    args: &[String],
    stdin_len: usize,
    status: Option<ApprovalStatus>,
) -> Result<&'s ExecGrant, ExecCode> {
    if stdin_len > MAX_EXEC_STDIN {
        return Err(ExecCode::Limit);
    }
    let Some(request) = script.exec.iter().find(|request| request.name == grant) else {
        return Err(ExecCode::NotGranted);
    };
    match status {
        Some(ApprovalStatus::Approved) => {}
        Some(ApprovalStatus::Pending) => return Err(ExecCode::Pending),
        Some(ApprovalStatus::Refused) => return Err(ExecCode::Refused),
        Some(ApprovalStatus::Revoked) => return Err(ExecCode::Revoked),
        Some(ApprovalStatus::Superseded | ApprovalStatus::Withdrawn) | None => {
            return Err(ExecCode::NotGranted);
        }
    }
    // Regole che non compilano (non dovrebbe accadere: il salvataggio le
    // controlla): nessun argomento è ammesso.
    let rules = compile_rules(&request.args).map_err(|_| ExecCode::Args)?;
    if !rules.matches(args) {
        return Err(ExecCode::Args);
    }
    Ok(request)
}

/// L'ambiente del programma (§16.5, P18): niente altro.
fn program_env(tz: &str) -> Vec<(String, String)> {
    [
        ("PATH", "/usr/bin:/bin"),
        ("LANG", "C.UTF-8"),
        ("HOME", "/nonexistent"),
        ("TZ", tz),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .collect()
}

/// Avvia `muspell exec` con il piano dei controlli e raccoglie l'uscita
/// entro `deadline` (P14): oltre, il gruppo muore e il risultato ha
/// `timed_out`. Il lanciatore deve confermare `ready` (Landlock ABI ≥ 1,
/// seccomp, `no_new_privs`) prima che lo stdout valga come uscita del
/// programma; l'esito si decide dalle cornici, mai dal codice d'uscita del
/// lanciatore.
pub async fn launch(
    muspell: &Path,
    plan: LaunchPlan,
    args: Vec<String>,
    stdin: String,
    tz: &str,
    deadline: Instant,
) -> Result<ExecResponse, ExecCode> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining < MIN_EXEC_TIME {
        return Err(ExecCode::Timeout);
    }
    let mut child = ScriptChild::spawn(muspell, Mode::Exec).map_err(|error| {
        tracing::debug!("script: muspell exec non avviato: {error}");
        ExecCode::Sandbox
    })?;
    let spec = ExecSpec {
        argv0: plan.argv0,
        exec: plan.exec,
        interpreter: plan
            .interpreter
            .map(|(file, arg)| InterpreterRef { file, arg }),
        script: plan.script,
        loader: plan.loader,
        args,
        env: program_env(tz),
        stdin,
        read_paths: plan.read_paths,
    };
    let init = ServerMsg::Init(Init {
        v: PROTOCOL_VERSION,
        mode: Mode::Exec,
        // Segnaposto: il lanciatore non esegue codice di script, il campo non conta.
        language: Language::Javascript,
        code: String::new(),
        vars: Default::default(),
        deadline_ms: u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
        limits: child_limits(),
        outputs: Vec::new(),
        destinations: Vec::new(),
        http_grants: Vec::new(),
        exec_grants: Vec::new(),
        db_grants: Vec::new(),
        exec: Some(spec),
    });
    let handshake = tokio::time::timeout_at(deadline.into(), handshake(&mut child, &init)).await;
    let failure = match handshake {
        Ok(Ok(())) => None,
        Ok(Err(code)) => Some(code),
        Err(_) => Some(ExecCode::Timeout),
    };
    if let Some(code) = failure {
        child.kill_group();
        child.wait_exit(Duration::ZERO).await;
        return Err(code);
    }
    let output = child
        .collect_exec(MAX_EXEC_STDOUT, MAX_EXEC_STDERR, deadline)
        .await;
    let (stdout, stdout_cut) = capped_text(&output.stdout, MAX_EXEC_STDOUT);
    let (stderr, stderr_cut) = capped_text(&output.stderr, MAX_EXEC_STDERR);
    Ok(ExecResponse {
        exit: output.exit.code,
        signal: output.exit.signal,
        stdout,
        stderr,
        timed_out: output.timed_out,
        truncated: output.truncated || stdout_cut || stderr_cut,
    })
}

/// `init`, poi zero o più `log` del lanciatore (solo a `debug`, mai nel
/// registro dello script), poi `ready` completo.
async fn handshake(child: &mut ScriptChild, init: &ServerMsg) -> Result<(), ExecCode> {
    if child.send(init).await.is_err() {
        return Err(ExecCode::Sandbox);
    }
    let mut logs = 0usize;
    loop {
        match child.recv().await {
            Ok(ChildMsg::Ready {
                landlock_abi,
                seccomp: true,
                no_new_privs: true,
                probe: None,
            }) if landlock_abi >= 1 => return Ok(()),
            Ok(ChildMsg::Log { text, .. }) if logs < MAX_LAUNCHER_LOGS => {
                logs += 1;
                let text: String = text.chars().take(MAX_LAUNCHER_LOG_CHARS).collect();
                tracing::debug!("script: lanciatore exec: {text}");
            }
            Ok(ChildMsg::Error {
                kind: ErrorKind::ExecMissing,
                ..
            }) => return Err(ExecCode::ExecMissing),
            Ok(ChildMsg::Error {
                kind: ErrorKind::Sandbox,
                ..
            }) => return Err(ExecCode::Sandbox),
            Ok(_) => {
                tracing::warn!("script: lanciatore exec fuori protocollo prima di ready");
                return Err(ExecCode::Sandbox);
            }
            Err(error) => {
                tracing::debug!("script: lanciatore exec interrotto prima di ready: {error}");
                return Err(ExecCode::Sandbox);
            }
        }
    }
}

/// Testo di un flusso (P16): byte non UTF-8 come U+FFFD, poi al più `cap`
/// byte tagliati al confine di carattere; `true` se ha tagliato.
fn capped_text(bytes: &[u8], cap: usize) -> (String, bool) {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= cap {
        return (text.into_owned(), false);
    }
    let mut end = cap;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_text_cuts_at_char_boundary() {
        assert_eq!(capped_text(b"ciao", 4), ("ciao".to_string(), false));
        let (text, cut) = capped_text(&[0xff; 4], 7);
        assert!(cut);
        assert_eq!(text, "\u{fffd}\u{fffd}");
        let (text, cut) = capped_text("aè".as_bytes(), 2);
        assert_eq!((text.as_str(), cut), ("a", true));
    }
}
