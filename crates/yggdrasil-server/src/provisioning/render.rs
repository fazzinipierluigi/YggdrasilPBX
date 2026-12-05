//! Rendering dei file personalizzati nel processo figlio
//! `yggdrasil render-template` (spec §8.2, Task 1 V3): il figlio si limita da
//! solo con `setrlimit` (`RLIMIT_AS` = `VmSize` + 128 MiB, 256 MiB se
//! `/proc` non si legge; `RLIMIT_CPU` 2 s), legge un [`RenderRequest`] da
//! stdin e scrive il risultato su stdout. Non avvia tokio, non apre MongoDB,
//! non legge la configurazione: `main` lo chiama da un `fn main` sincrono
//! prima di costruire il runtime.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yggdrasil_telephony::provisioning::custom::{
    self, LIMITS_MESSAGE, RenderRequest, TemplateError,
};

use super::ProvisioningShared;

/// Ingresso del figlio al massimo 4 MiB.
pub const MAX_INPUT: usize = 4 * 1024 * 1024;
/// Il figlio viene ucciso dopo 3 secondi; un rendering aspetta il permesso
/// al massimo altrettanto.
pub const RENDER_TIMEOUT: Duration = Duration::from_secs(3);
/// Tutti i permessi occupati per più di [`RENDER_TIMEOUT`].
pub const BUSY_MESSAGE: &str = "troppi rendering in corso, riprova fra poco";

/// Rendering non riuscito: per il template o per il servizio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderFailure {
    /// Errore del template (sorgente, limiti superati, uscita del figlio):
    /// la rotta pubblica serve il file generato e scrive `last_error`.
    Template(TemplateError),
    /// Il servizio non può rendere adesso: tutti i permessi occupati per più
    /// di [`RENDER_TIMEOUT`], o il processo figlio non si avvia. Non è colpa
    /// del template: la rotta pubblica risponde 503 con `Retry-After`, mai
    /// il file generato, e non scrive `last_error` (revisione finale, I3).
    Busy,
}

impl From<TemplateError> for RenderFailure {
    fn from(error: TemplateError) -> Self {
        RenderFailure::Template(error)
    }
}

/// Spazio virtuale concesso al figlio oltre quello che ha all'ingresso.
const ADDRESS_HEADROOM: u64 = 128 * 1024 * 1024;
/// Spazio virtuale se `/proc/self/status` non si legge.
const ADDRESS_FALLBACK: u64 = 256 * 1024 * 1024;
/// Secondi di CPU del figlio (limite morbido e duro uguali).
const CPU_SECONDS: u64 = 2;
/// Risposta letta al massimo: 1 MiB di uscita diventa al più 6 MiB di JSON
/// (`\u00XX` per ogni byte di controllo).
const MAX_REPLY: u64 = 8 * 1024 * 1024;

/// Risposta del figlio su stdout: `{"ok": testo}` o
/// `{"error": {"line": …, "message": …}}`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Reply {
    Ok(String),
    Error(TemplateError),
}

fn error(message: &str) -> TemplateError {
    TemplateError {
        line: None,
        message: message.to_string(),
    }
}

fn limits() -> TemplateError {
    error(LIMITS_MESSAGE)
}

/// `VmSize` di `/proc/self/status`, in byte.
fn vm_size() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmSize:"))?;
    let kib: u64 = line["VmSize:".len()..]
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()?;
    kib.checked_mul(1024)
}

/// Limite morbido e duro uguali, mai sopra il duro che il processo ha già
/// (alzarlo non è permesso senza privilegi).
fn limit(resource: Resource, value: u64) -> rustix::io::Result<()> {
    let value = getrlimit(resource)
        .maximum
        .map_or(value, |hard| value.min(hard));
    setrlimit(
        resource,
        Rlimit {
            current: Some(value),
            maximum: Some(value),
        },
    )
}

fn limit_self() -> rustix::io::Result<()> {
    let address = vm_size().map_or(ADDRESS_FALLBACK, |size| {
        size.saturating_add(ADDRESS_HEADROOM)
    });
    limit(Resource::As, address)?;
    limit(Resource::Cpu, CPU_SECONDS)?;
    // Nessun core dump: conterrebbe password e token del tenant.
    limit(Resource::Core, 0)
}

fn read_request() -> Result<RenderRequest, TemplateError> {
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_INPUT as u64 + 1)
        .read_to_end(&mut input)
        .map_err(|_| error("richiesta di rendering illeggibile"))?;
    if input.len() > MAX_INPUT {
        return Err(error("richiesta di rendering oltre 4 MiB"));
    }
    serde_json::from_slice(&input).map_err(|_| error("richiesta di rendering non valida"))
}

/// Ingresso del sottocomando nascosto `render-template`: prima i limiti,
/// poi l'ingresso. Esce con 0 anche per un errore del template (è nel
/// JSON); un'uscita diversa da 0 o un segnale il servizio li legge come
/// limiti superati.
pub fn child_main() -> ExitCode {
    let reply = match limit_self() {
        Err(_) => Reply::Error(error("impossibile limitare il processo di rendering")),
        Ok(()) => match read_request().and_then(|req| custom::render(&req)) {
            Ok(text) => Reply::Ok(text),
            Err(error) => Reply::Error(error),
        },
    };
    let mut stdout = std::io::stdout().lock();
    let written = serde_json::to_writer(&mut stdout, &reply).is_ok() && stdout.flush().is_ok();
    if written {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Il binario del servizio per il processo figlio. `/proc/self/exe` resta
/// valido anche dopo un aggiornamento sul posto (il binario sostituito sul
/// disco): `current_exe()` darebbe `… (deleted)`, un percorso che non
/// esiste, o il binario nuovo con un protocollo forse diverso. Senza
/// `/proc`, `current_exe()`.
fn own_binary() -> std::io::Result<PathBuf> {
    let proc_exe = Path::new("/proc/self/exe");
    if proc_exe.exists() {
        Ok(proc_exe.to_path_buf())
    } else {
        std::env::current_exe()
    }
}

/// Rende `req` in un processo figlio, al massimo [`super::MAX_RENDERS`]
/// insieme (oltre, attesa di [`RENDER_TIMEOUT`] e poi
/// [`RenderFailure::Busy`]), ucciso dopo [`RENDER_TIMEOUT`]. Figlio non
/// avviato → `Busy`; uscita anomala, segnale o scadenza →
/// [`LIMITS_MESSAGE`].
pub async fn render_in_child(
    shared: &ProvisioningShared,
    req: &RenderRequest,
) -> Result<String, RenderFailure> {
    let Ok(Ok(_permit)) =
        tokio::time::timeout(RENDER_TIMEOUT, shared.renders.clone().acquire_owned()).await
    else {
        return Err(RenderFailure::Busy);
    };
    let input = serde_json::to_vec(req).map_err(|_| error("richiesta di rendering non valida"))?;
    if input.len() > MAX_INPUT {
        return Err(error("richiesta di rendering oltre 4 MiB").into());
    }
    let binary = match &shared.render_binary {
        Some(path) => path.clone(),
        None => own_binary().map_err(|e| {
            tracing::warn!(error = %e, "rendering del template: binario non trovato");
            RenderFailure::Busy
        })?,
    };
    let mut child = tokio::process::Command::new(&binary)
        .arg("render-template")
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            tracing::warn!(error = %e, "rendering del template: processo figlio non avviato");
            RenderFailure::Busy
        })?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let exchange = async {
        let write = async {
            if let Some(mut stdin) = stdin {
                // Un figlio che smette di leggere (ingresso rifiutato) chiude
                // la pipe: la risposta dice il perché.
                let _ = stdin.write_all(&input).await;
            }
        };
        let read = async {
            let mut out = Vec::new();
            if let Some(stdout) = stdout {
                stdout.take(MAX_REPLY).read_to_end(&mut out).await?;
            }
            Ok::<_, std::io::Error>(out)
        };
        let ((), out) = tokio::join!(write, read);
        let status = child.wait().await?;
        Ok::<_, std::io::Error>((status, out?))
    };
    // Alla scadenza `child` cade e `kill_on_drop` lo uccide.
    let outcome = match tokio::time::timeout(RENDER_TIMEOUT, exchange).await {
        Ok(Ok((status, out))) if status.success() => match serde_json::from_slice::<Reply>(&out) {
            Ok(Reply::Ok(text)) => Ok(text),
            Ok(Reply::Error(error)) => Err(error),
            Err(_) => {
                tracing::warn!("rendering del template: risposta del figlio non valida");
                Err(limits())
            }
        },
        Ok(Ok((status, _))) => {
            tracing::warn!(%status, "rendering del template: uscita anomala del figlio");
            Err(limits())
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "rendering del template: comunicazione con il figlio");
            Err(limits())
        }
        Err(_) => {
            tracing::warn!("rendering del template: tempo scaduto, figlio ucciso");
            Err(limits())
        }
    };
    outcome.map_err(RenderFailure::Template)
}
