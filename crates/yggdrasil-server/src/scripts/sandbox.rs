//! Sonda dell'isolamento (spec degli script, §10.5, §10.6, Ruling P6 e P7).
//!
//! `muspell probe` applica il profilo `run` e prova a aprire i percorsi
//! scritti in `init.code` (la chiave maestra del portafoglio, se c'è, e
//! `/etc/passwd`): Landlock deve rifiutarli con `EACCES`. Poi manda `ready`
//! e tenta `socket`: seccomp deve ucciderlo con SIGSYS. La sonda riesce solo
//! con `ready` (ABI di Landlock ≥ 1, seccomp e `no_new_privs`), tutte le
//! `open` rifiutate con `EACCES` e la morte per SIGSYS; ogni altro esito è
//! «isolamento non disponibile» con il motivo.
//!
//! Lo stato vive in memoria ([`SandboxState`]): nasce «non ancora
//! verificato» (quindi non disponibile) e cambia solo con l'esito di una
//! sonda. Nessuna chiave, variabile o feature lo dichiara disponibile in
//! altro modo (fail closed, §31.1). La sonda gira all'avvio in background,
//! ogni 6 ore e a ogni `check-security`.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use yggdrasil_heimdall::limits::{
    MAX_SCRIPT_DB_OPS, MAX_SCRIPT_EXEC_PER_RUN, MAX_SCRIPT_HTTP_REQUESTS, MAX_SCRIPT_LOG_LINES,
    SCRIPT_HEAP_MB, SCRIPT_STACK_KB,
};
use yggdrasil_sandbox::client::ScriptChild;
use yggdrasil_sandbox::proto::{
    ChildLimits, ChildMsg, ErrorKind, Init, Language, Mode, PROTOCOL_VERSION, ServerMsg,
};

/// Ogni quanto si ripete la sonda.
pub const PROBE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Tempo massimo di una sonda (avvio, `ready`, morte per SIGSYS).
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Il file che chiunque può leggere senza Landlock: il suo rifiuto prova
/// Landlock anche dove la chiave maestra non c'è ancora.
const PASSWD: &str = "/etc/passwd";
/// Byte di stderr della sonda tenuti per il log di `debug`.
const STDERR_CAP: usize = 16 * 1024;

const NOT_CHECKED: &str = "sonda dell'isolamento non ancora eseguita";
const MISSING: &str = "muspell mancante o non eseguibile";

/// Esito dell'ultima sonda. `reason` è un testo nostro, senza dettagli del
/// kernel (quelli vanno nel log a `debug`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxStatus {
    pub available: bool,
    /// ABI di Landlock confermata dalla sonda.
    pub abi: Option<u8>,
    /// Perché gli script non possono girare.
    pub reason: Option<String>,
    /// Quando è finita la sonda; `None` prima della prima.
    pub checked_at: Option<jiff::Timestamp>,
}

impl SandboxStatus {
    /// Prima di ogni sonda: non disponibile.
    pub fn not_checked() -> Self {
        Self {
            available: false,
            abi: None,
            reason: Some(NOT_CHECKED.to_string()),
            checked_at: None,
        }
    }

    fn failed(reason: &str) -> Self {
        Self {
            available: false,
            abi: None,
            reason: Some(reason.to_string()),
            checked_at: Some(jiff::Timestamp::now()),
        }
    }

    fn ok(abi: u8) -> Self {
        Self {
            available: true,
            abi: Some(abi),
            reason: None,
            checked_at: Some(jiff::Timestamp::now()),
        }
    }
}

/// Dove sta `muspell`: il percorso di `[scripts] muspell` o, senza, il file
/// `muspell` accanto all'eseguibile del servizio (`/proc/self/exe` risolto,
/// quindi la cartella della versione dietro `current/`). Vuoto se
/// l'eseguibile non si trova: la sonda dirà «mancante».
pub fn resolve_muspell(configured: Option<&Path>) -> PathBuf {
    if let Some(path) = configured {
        return path.to_path_buf();
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("muspell")))
        .unwrap_or_default()
}

/// `muspell` è un file eseguibile.
pub fn muspell_present(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Limiti passati al figlio, uguali per sonda e corsa.
pub(crate) fn child_limits() -> ChildLimits {
    ChildLimits {
        heap_mb: SCRIPT_HEAP_MB,
        stack_kb: SCRIPT_STACK_KB,
        max_http: u32::try_from(MAX_SCRIPT_HTTP_REQUESTS).unwrap_or(u32::MAX),
        // Il server conta di nuovo ogni messaggio `exec` (P17).
        max_exec: u32::try_from(MAX_SCRIPT_EXEC_PER_RUN).unwrap_or(u32::MAX),
        max_log_lines: u32::try_from(MAX_SCRIPT_LOG_LINES).unwrap_or(u32::MAX),
        // Anche le operazioni `db` il server le conta di nuovo (§15.3).
        max_db: u32::try_from(MAX_SCRIPT_DB_OPS).unwrap_or(u32::MAX),
    }
}

struct Inner {
    muspell: PathBuf,
    master_key: PathBuf,
    status: RwLock<SandboxStatus>,
    /// Una sonda alla volta.
    probing: tokio::sync::Mutex<()>,
    /// Segnalato quando l'isolamento passa da disponibile a non
    /// disponibile: il ciclo periodico riparte dai ritentativi brevi.
    lost: tokio::sync::Notify,
}

/// Stato dell'isolamento condiviso da passi, controllo 19 e v1.
#[derive(Clone)]
pub struct SandboxState {
    inner: Arc<Inner>,
}

impl Default for SandboxState {
    /// Nessun `muspell` e nessuna sonda: non disponibile.
    fn default() -> Self {
        Self::new(PathBuf::new(), PathBuf::new())
    }
}

impl SandboxState {
    /// Stato «non ancora verificato» per `muspell`; la sonda prova anche
    /// `master_key` (il file della chiave maestra del portafoglio).
    pub fn new(muspell: PathBuf, master_key: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                muspell,
                master_key,
                status: RwLock::new(SandboxStatus::not_checked()),
                probing: tokio::sync::Mutex::new(()),
                lost: tokio::sync::Notify::new(),
            }),
        }
    }

    /// Il programma avviato per sonde e corse.
    pub fn muspell(&self) -> &Path {
        &self.inner.muspell
    }

    /// Esito dell'ultima sonda.
    pub fn status(&self) -> SandboxStatus {
        self.inner
            .status
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Esegue la sonda ora e ne conserva l'esito. Un cambio di stato va nel
    /// log (`info` se disponibile, `warn` se no).
    pub async fn probe_now(&self) -> SandboxStatus {
        let _one = self.inner.probing.lock().await;
        let status = probe(&self.inner.muspell, &self.inner.master_key).await;
        let previous = std::mem::replace(
            &mut *self
                .inner
                .status
                .write()
                .unwrap_or_else(PoisonError::into_inner),
            status.clone(),
        );
        if previous.available && !status.available {
            self.inner.lost.notify_one();
        }
        if previous.available != status.available || previous.reason != status.reason {
            match (&status.abi, &status.reason) {
                (Some(abi), _) if status.available => {
                    tracing::info!("script: isolamento disponibile (Landlock ABI {abi})");
                }
                (_, reason) => tracing::warn!(
                    "script: isolamento non disponibile, gli script non girano: {}",
                    reason.as_deref().unwrap_or_default()
                ),
            }
        }
        status
    }

    /// La sonda subito, in background (non ferma l'avvio, spec degli
    /// script §10.5), poi a [`next_probe_delay`], fino a `shutdown`. Fino a
    /// una sonda riuscita gli script non girano.
    pub async fn run_periodic(self, shutdown: CancellationToken) {
        self.periodic(shutdown, true).await;
    }

    /// Il ciclo di [`Self::run_periodic`]; senza `probe_first` parte
    /// dall'attesa dopo una sonda riuscita.
    async fn periodic(self, shutdown: CancellationToken, probe_first: bool) {
        let mut failures = 0u32;
        let mut probe_next = probe_first;
        loop {
            if probe_next {
                let status = tokio::select! {
                    () = shutdown.cancelled() => return,
                    status = self.probe_now() => status,
                };
                failures = if status.available {
                    0
                } else {
                    failures.saturating_add(1)
                };
            }
            probe_next = true;
            // Una sonda fallita fuori dal ciclo (controllo di sicurezza)
            // dopo una riuscita: si ritenta dopo 1, 5 e 30 minuti, non
            // dopo 6 ore. Una notifica lasciata dalla sonda del ciclo
            // stesso porta allo stesso conteggio.
            loop {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(next_probe_delay(failures)) => break,
                    () = self.inner.lost.notified() => failures = 1,
                }
            }
        }
    }
}

/// Attesa prima della prossima sonda dopo `failures` fallimenti di fila:
/// 1, 5 e 30 minuti, poi la cadenza normale di [`PROBE_INTERVAL`].
pub fn next_probe_delay(failures: u32) -> Duration {
    match failures {
        1 => Duration::from_secs(60),
        2 => Duration::from_secs(5 * 60),
        3 => Duration::from_secs(30 * 60),
        _ => PROBE_INTERVAL,
    }
}

/// Una sonda di `muspell` (vedi il commento del modulo).
pub async fn probe(muspell: &Path, master_key: &Path) -> SandboxStatus {
    if !muspell_present(muspell) {
        return SandboxStatus::failed(MISSING);
    }
    // Solo percorsi che esistono: un `ENOENT` non direbbe nulla di Landlock.
    let paths: Vec<String> = [master_key, Path::new(PASSWD)]
        .into_iter()
        .filter(|path| !path.as_os_str().is_empty() && path.exists())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let mut child = match ScriptChild::spawn(muspell, Mode::Probe) {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!("script: sonda non avviata: {error}");
            return SandboxStatus::failed(MISSING);
        }
    };
    let outcome = tokio::time::timeout(PROBE_TIMEOUT, dialogue(&mut child, &paths)).await;
    let status = match outcome {
        Ok(Ok(abi)) => SandboxStatus::ok(abi),
        Ok(Err(reason)) => SandboxStatus::failed(reason),
        Err(_) => SandboxStatus::failed("la sonda dell'isolamento non ha risposto in tempo"),
    };
    child.kill_group();
    if !status.available
        && let Ok(stderr) =
            tokio::time::timeout(PROBE_TIMEOUT, child.read_stderr_capped(STDERR_CAP)).await
        && !stderr.is_empty()
    {
        tracing::debug!("script: stderr della sonda: {stderr}");
    }
    status
}

async fn dialogue(child: &mut ScriptChild, paths: &[String]) -> Result<u8, &'static str> {
    let init = ServerMsg::Init(Init {
        v: PROTOCOL_VERSION,
        mode: Mode::Probe,
        // Segnaposto: la sonda non ha codice né linguaggio, il campo non conta.
        language: Language::Javascript,
        code: paths.join("\n"),
        vars: BTreeMap::new(),
        deadline_ms: u64::try_from(PROBE_TIMEOUT.as_millis()).unwrap_or(u64::MAX),
        limits: child_limits(),
        outputs: Vec::new(),
        destinations: Vec::new(),
        http_grants: Vec::new(),
        exec_grants: Vec::new(),
        db_grants: Vec::new(),
        exec: None,
    });
    if child.send(&init).await.is_err() {
        return Err("muspell non ha accettato il messaggio iniziale");
    }
    let abi = match child.recv().await {
        Ok(ChildMsg::Ready {
            landlock_abi,
            seccomp,
            no_new_privs,
            probe: Some(opens),
        }) => {
            if landlock_abi < 1 {
                return Err("Landlock non attivo nel kernel");
            }
            if !seccomp {
                return Err("seccomp non disponibile nel kernel");
            }
            if !no_new_privs {
                return Err("no_new_privs non attivo");
            }
            let same = opens.len() == paths.len()
                && opens
                    .iter()
                    .zip(paths)
                    .all(|(open, path)| open.path == *path);
            if !same {
                return Err("risposta della sonda non valida");
            }
            if opens.iter().any(|open| open.errno != libc::EACCES) {
                return Err("Landlock non nega l'accesso ai file");
            }
            landlock_abi
        }
        Ok(ChildMsg::Error {
            kind: ErrorKind::Sandbox,
            message,
            ..
        }) => {
            tracing::debug!("script: isolamento non applicato dalla sonda: {message}");
            return Err(
                "Landlock o seccomp non disponibili (serve un kernel ≥ 5.13 con landlock fra gli LSM attivi)",
            );
        }
        Ok(_) => return Err("risposta della sonda non valida"),
        Err(_) => return Err("muspell non ha confermato l'isolamento"),
    };
    let exit = child.wait_exit(PROBE_TIMEOUT).await;
    if exit.signal != Some(libc::SIGSYS) {
        return Err("seccomp non ha fermato la chiamata vietata");
    }
    Ok(abi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_unavailable() {
        let state = SandboxState::default();
        let status = state.status();
        assert!(!status.available);
        assert_eq!(status.reason.as_deref(), Some(NOT_CHECKED));
    }

    #[tokio::test]
    async fn missing_binary_is_unavailable() {
        let state = SandboxState::new(PathBuf::from("/nonexistent/muspell"), PathBuf::new());
        let status = state.probe_now().await;
        assert!(!status.available);
        assert_eq!(status.reason.as_deref(), Some(MISSING));
        assert!(status.checked_at.is_some());
    }

    #[test]
    fn failed_probe_retries_sooner_then_settles() {
        let minutes = |m: u64| Duration::from_secs(m * 60);
        assert_eq!(next_probe_delay(0), PROBE_INTERVAL);
        assert_eq!(next_probe_delay(1), minutes(1));
        assert_eq!(next_probe_delay(2), minutes(5));
        assert_eq!(next_probe_delay(3), minutes(30));
        assert_eq!(next_probe_delay(4), PROBE_INTERVAL);
        assert_eq!(next_probe_delay(u32::MAX), PROBE_INTERVAL);
    }

    #[tokio::test]
    async fn periodic_probes_first_and_stays_closed() {
        let state = SandboxState::new(PathBuf::from("/nonexistent/muspell"), PathBuf::new());
        let shutdown = CancellationToken::new();
        let task = tokio::spawn(state.clone().run_periodic(shutdown.clone()));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while state.status().checked_at.is_none() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let status = state.status();
        assert!(status.checked_at.is_some(), "nessuna sonda in background");
        assert!(!status.available);
        shutdown.cancel();
        assert!(
            tokio::time::timeout(Duration::from_secs(5), task)
                .await
                .is_ok()
        );
    }

    /// Una sonda fallita fuori dal ciclo (per esempio da `check-security`)
    /// dopo una riuscita fa ripartire i ritentativi a 1 minuto, invece di
    /// lasciare gli script spenti fino alla sonda delle 6 ore.
    #[tokio::test(start_paused = true)]
    async fn outside_failure_restarts_retries() {
        let state = SandboxState::new(PathBuf::from("/nonexistent/muspell"), PathBuf::new());
        let sentinel = SandboxStatus::ok(9);
        let set = |status: &SandboxStatus| {
            *state
                .inner
                .status
                .write()
                .unwrap_or_else(PoisonError::into_inner) = status.clone();
        };
        // Il ciclo ha appena visto una sonda riuscita e dorme 6 ore.
        set(&sentinel);
        let shutdown = CancellationToken::new();
        let task = tokio::spawn(state.clone().periodic(shutdown.clone(), false));
        tokio::task::yield_now().await;
        // Il controllo di sicurezza fa una sonda che fallisce.
        let failed = state.probe_now().await;
        assert!(!failed.available);
        // Il segnaposto mostra se il ciclo ha sondato di nuovo.
        set(&sentinel);
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(state.status(), sentinel, "sonda prima del primo ritardo");
        tokio::time::sleep(Duration::from_secs(31)).await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        let status = state.status();
        assert!(!status.available, "nessun ritentativo entro 1 minuto");
        assert_eq!(status.reason.as_deref(), Some(MISSING));
        shutdown.cancel();
        assert!(task.await.is_ok());
    }

    #[test]
    fn configured_path_wins() {
        assert_eq!(
            resolve_muspell(Some(Path::new("/opt/m"))),
            PathBuf::from("/opt/m")
        );
        assert!(resolve_muspell(None).ends_with("muspell"));
    }
}
