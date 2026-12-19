//! Lato server: avvio di `muspell`, cornici asincrone e uccisione del gruppo
//! (§9.1 della spec).
//!
//! [`ScriptChild`] avvia il processo con ambiente vuoto (solo
//! `LANG=C.UTF-8`), cartella `/`, stdin/stdout/stderr in pipe, un gruppo di
//! processi nuovo e `kill_on_drop`; alla caduta uccide **il gruppo**
//! (`kill(-pgid, SIGKILL)`), così nessuna via d'uscita del server lascia
//! processi vivi.
//!
//! Nota per chi lo usa: `muspell` imposta `PR_SET_PDEATHSIG`, che scatta alla
//! morte del **thread** che ha creato il processo. Va avviato da un thread
//! che vive quanto il server (i worker di tokio), non da `spawn_blocking`.

use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use crate::frame::{self, FrameError};
use crate::proto::{ChildMsg, Mode, ServerMsg};

/// Errore di dialogo con il processo. Il testo è nostro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error("scrittura verso il processo non riuscita")]
    Write,
    #[error("flusso del processo non disponibile")]
    NoPipe,
}

/// Come è finito il processo: codice d'uscita o segnale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// Uscita grezza di un programma del modo `exec` (P16): byte entro il
/// tetto, `truncated` se uno dei due flussi l'ha superato, `timed_out` se
/// il gruppo è stato ucciso alla scadenza.
#[derive(Clone, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub truncated: bool,
    pub exit: ExitInfo,
    pub timed_out: bool,
}

/// Solo le misure: le uscite del programma non vanno mai nei log.
impl std::fmt::Debug for ExecOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExecOutput")
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .field("truncated", &self.truncated)
            .field("exit", &self.exit)
            .field("timed_out", &self.timed_out)
            .finish()
    }
}

/// Legge `reader` fino alla chiusura: tiene al più `cap` byte in `buf` e
/// scarta il resto (il programma non resta bloccato sulla pipe), segnando
/// `truncated` appena scarta qualcosa. Un errore di lettura vale come
/// chiusura.
async fn drain_capped<R: AsyncRead + Unpin>(
    reader: Option<&mut R>,
    buf: &mut Vec<u8>,
    cap: usize,
    truncated: &mut bool,
) {
    let Some(reader) = reader else {
        return;
    };
    let mut chunk = [0u8; 8192];
    loop {
        let n = match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let keep = n.min(cap.saturating_sub(buf.len()));
        buf.extend_from_slice(&chunk[..keep]);
        if keep < n {
            *truncated = true;
        }
    }
}

/// Intervallo dei controlli sulla fine del capo in [`ScriptChild::wait_exit`]
/// e [`ScriptChild::collect_exec`].
const LEADER_POLL: Duration = Duration::from_millis(5);

/// `true` se il processo `pid` (figlio nostro) è finito, senza raccoglierlo.
/// Un errore di `waitid` (nessun figlio con quel pid) vale come finito.
fn leader_exited_now(pid: u32) -> bool {
    let id: libc::id_t = pid;
    // SAFETY: `siginfo_t` è una struttura C: tutti zero è un valore valido.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` è valida per la scrittura; WNOWAIT lascia il processo
    // raccoglibile, WNOHANG non blocca.
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        )
    };
    if rc != 0 {
        return true;
    }
    // SAFETY: dopo un `waitid` riuscito `si_pid` è letto dal campo del
    // figlio; 0 se nessun figlio è cambiato di stato.
    let child = unsafe { info.si_pid() };
    child != 0
}

fn exit_info(status: &std::process::ExitStatus) -> ExitInfo {
    ExitInfo {
        code: status.code(),
        signal: status.signal(),
    }
}

/// Un processo `muspell` con il suo gruppo.
pub struct ScriptChild {
    child: Child,
    pgid: Option<i32>,
    /// Vero dopo che `wait_exit` ha raccolto il processo: da lì il numero
    /// del gruppo può essere riusato e `kill(-pgid)` non si manda più.
    reaped: bool,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
}

impl ScriptChild {
    /// Avvia `muspell <modo>`: nient'altro in `argv` (niente dati nei `ps`).
    pub fn spawn(muspell: &Path, mode: Mode) -> io::Result<ScriptChild> {
        Self::spawn_program(muspell, &[mode.as_arg()])
    }

    fn spawn_program(program: &Path, args: &[&str]) -> io::Result<ScriptChild> {
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .env("LANG", "C.UTF-8")
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        // `process_group(0)`: il gruppo ha lo stesso numero del processo.
        let pgid = child.id().and_then(|id| i32::try_from(id).ok());
        Ok(ScriptChild {
            stdin: child.stdin.take(),
            stdout: child.stdout.take(),
            stderr: child.stderr.take(),
            child,
            pgid,
            reaped: false,
        })
    }

    /// Gruppo del processo (uguale al suo pid).
    pub fn pgid(&self) -> Option<i32> {
        self.pgid
    }

    /// Scrive un messaggio in una cornice su stdin.
    pub async fn send(&mut self, msg: &ServerMsg) -> Result<(), ClientError> {
        let bytes = frame::encode(msg)?;
        let stdin = self.stdin.as_mut().ok_or(ClientError::NoPipe)?;
        stdin
            .write_all(&bytes)
            .await
            .map_err(|_| ClientError::Write)?;
        stdin.flush().await.map_err(|_| ClientError::Write)
    }

    /// Legge il prossimo messaggio da stdout.
    pub async fn recv(&mut self) -> Result<ChildMsg, ClientError> {
        let stdout = self.stdout.as_mut().ok_or(ClientError::NoPipe)?;
        let json = frame::read_async(stdout).await?;
        Ok(frame::decode(&json)?)
    }

    /// `kill(-pgid, SIGKILL)`: uccide il processo e ogni suo discendente
    /// rimasto nel gruppo. Ripetibile; nessun effetto dopo che `wait_exit` o
    /// `collect_exec` hanno raccolto il processo (lo fanno sempre dopo aver
    /// ucciso il gruppo).
    pub fn kill_group(&mut self) {
        if self.reaped {
            return;
        }
        if let Some(pgid) = self.pgid.filter(|pgid| *pgid > 1) {
            // SAFETY: segnale al solo gruppo creato per questo processo
            // (`pgid` > 1: mai il gruppo del chiamante né tutti i processi).
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
    }

    /// Attende l'uscita al più per `limit`; poi uccide **sempre** il gruppo
    /// e solo dopo raccoglie il processo: un discendente rimasto nel gruppo
    /// non sopravvive al capo uscito da solo.
    pub async fn wait_exit(&mut self, limit: Duration) -> ExitInfo {
        let until = tokio::time::Instant::now() + limit;
        self.leader_exited(until).await;
        self.kill_group();
        self.reap().await
    }

    /// Attende la fine del capo **senza raccoglierlo**, al più fino a
    /// `until`: `true` se è finito. Finché il capo è uno zombie non raccolto
    /// il numero del gruppo non si riusa, quindi `kill(-pgid)` dopo è sicuro.
    /// `waitid(P_PID, …, WEXITED | WNOWAIT | WNOHANG)` a intervalli brevi.
    async fn leader_exited(&self, until: tokio::time::Instant) -> bool {
        let Some(pid) = self.child.id() else {
            return true;
        };
        loop {
            if leader_exited_now(pid) {
                return true;
            }
            let now = tokio::time::Instant::now();
            if now >= until {
                return false;
            }
            tokio::time::sleep_until(until.min(now + LEADER_POLL)).await;
        }
    }

    /// Raccoglie il processo (dopo `kill_group`) e segna `reaped`.
    async fn reap(&mut self) -> ExitInfo {
        match self.child.wait().await {
            Ok(status) => {
                self.reaped = true;
                exit_info(&status)
            }
            Err(_) => ExitInfo {
                code: None,
                signal: None,
            },
        }
    }

    /// Raccoglie l'uscita di un programma del modo `exec` (dopo `ready`):
    /// legge stdout e stderr in parallelo fino alla chiusura di entrambi,
    /// tiene al più `stdout_cap`/`stderr_cap` byte e scarta il resto, poi
    /// attende la fine del capo senza raccoglierlo, uccide il gruppo (anche i
    /// discendenti staccati) e solo allora lo raccoglie. Alla scadenza
    /// (`deadline`) dà `timed_out`. Chiude prima la pipe dei messaggi del server.
    pub async fn collect_exec(
        &mut self,
        stdout_cap: usize,
        stderr_cap: usize,
        deadline: Instant,
    ) -> ExecOutput {
        let deadline = tokio::time::Instant::from_std(deadline);
        self.stdin = None;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut out_cut = false;
        let mut err_cut = false;
        let read_both = async {
            tokio::join!(
                drain_capped(self.stdout.as_mut(), &mut stdout, stdout_cap, &mut out_cut),
                drain_capped(self.stderr.as_mut(), &mut stderr, stderr_cap, &mut err_cut),
            )
        };
        // Alla scadenza la lettura si ferma: quanto letto resta nei buffer.
        let mut timed_out = tokio::time::timeout_at(deadline, read_both).await.is_err();
        let truncated = out_cut || err_cut;
        self.stdout = None;
        self.stderr = None;
        if !timed_out && !self.leader_exited(deadline).await {
            timed_out = true;
        }
        // Sempre prima della raccolta: anche un discendente staccato (pipe
        // chiuse, capo uscito) muore con il gruppo.
        self.kill_group();
        let exit = self.reap().await;
        ExecOutput {
            stdout,
            stderr,
            truncated,
            exit,
            timed_out,
        }
    }

    /// Legge stderr fino alla chiusura o fino a `cap` byte, poi lo
    /// abbandona. Da chiamare dopo la fine (o l'uccisione) del processo: un
    /// figlio vivo che tiene stderr aperto la fa attendere.
    pub async fn read_stderr_capped(&mut self, cap: usize) -> String {
        let Some(stderr) = self.stderr.take() else {
            return String::new();
        };
        let mut buf = Vec::new();
        let limit = u64::try_from(cap).unwrap_or(u64::MAX);
        // Un errore di lettura tiene quanto letto fin lì.
        let _ = stderr.take(limit).read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).into_owned()
    }
}

impl Drop for ScriptChild {
    fn drop(&mut self) {
        self.kill_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Checked;

    fn sh(script: &str) -> ScriptChild {
        ScriptChild::spawn_program(Path::new("/bin/sh"), &["-c", script]).unwrap()
    }

    /// Pid vivi (non zombie) del gruppo, da `/proc/<pid>/stat`.
    fn live_members(pgid: i32) -> Vec<i32> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir("/proc").unwrap().flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
                continue;
            };
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
                continue;
            };
            let Some(rest) = stat.rsplit_once(')').map(|(_, r)| r) else {
                continue;
            };
            let fields: Vec<&str> = rest.split_whitespace().collect();
            // Dopo il nome: stato, ppid, pgrp.
            if fields.len() > 2 && fields[0] != "Z" && fields[2] == pgid.to_string() {
                out.push(pid);
            }
        }
        out
    }

    #[tokio::test]
    async fn drop_kills_whole_group() {
        let child = sh("sleep 30 & sleep 30");
        let pgid = child.pgid().unwrap();
        let started = Instant::now();
        while live_members(pgid).len() < 2 && started.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(live_members(pgid).len() >= 2, "gruppo non avviato");
        drop(child);
        let started = Instant::now();
        while !live_members(pgid).is_empty() && started.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(live_members(pgid), Vec::<i32>::new());
    }

    /// Il capo esce lasciando un figlio nel gruppo: `wait_exit` uccide il
    /// gruppo prima di raccogliere il capo (finché il capo è uno zombie il
    /// numero del gruppo non si riusa), poi `Drop` non manda più segnali.
    #[tokio::test]
    async fn wait_exit_kills_the_group_before_reaping() {
        let mut child = sh("sleep 30 & exit 0");
        let pgid = child.pgid().unwrap();
        let info = child.wait_exit(Duration::from_secs(5)).await;
        assert_eq!(info.code, Some(0));
        let started = Instant::now();
        while !live_members(pgid).is_empty() && started.elapsed() < Duration::from_secs(1) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(live_members(pgid), Vec::<i32>::new());
        drop(child);
    }

    /// Un figlio staccato (pipe chiuse, capo uscito) non sopravvive a
    /// `collect_exec`, che non scade e riporta l'uscita del capo.
    #[tokio::test]
    async fn collect_exec_kills_detached_children() {
        let mut child = sh("sleep 30 >/dev/null 2>&1 </dev/null & echo ok; exit 5");
        let pgid = child.pgid().unwrap();
        let started = Instant::now();
        let out = child
            .collect_exec(64 * 1024, 16 * 1024, started + Duration::from_secs(10))
            .await;
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!out.timed_out);
        assert_eq!(out.stdout, b"ok\n");
        assert_eq!(out.exit.code, Some(5));
        let started = Instant::now();
        while !live_members(pgid).is_empty() && started.elapsed() < Duration::from_secs(1) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(live_members(pgid), Vec::<i32>::new());
    }

    #[tokio::test]
    async fn stderr_capped_at_16_kib() {
        let mut child = sh("head -c 100000 /dev/zero | tr '\\0' x >&2");
        let text = child.read_stderr_capped(16 * 1024).await;
        assert_eq!(text.len(), 16 * 1024);
        assert!(text.bytes().all(|b| b == b'x'));
    }

    #[tokio::test]
    async fn environment_is_empty_but_lang_and_cwd_is_root() {
        let mut child = ScriptChild::spawn_program(Path::new("/usr/bin/env"), &[]).unwrap();
        let mut out = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .await
            .unwrap();
        assert_eq!(out, "LANG=C.UTF-8\n");
        let mut child = sh("pwd");
        let mut out = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .await
            .unwrap();
        assert_eq!(out, "/\n");
    }

    #[tokio::test]
    async fn recv_reads_frames_from_the_child() {
        // 15 byte: {"t":"checked"}
        let mut child = sh(r#"printf '\000\000\000\017{"t":"checked"}\000\000\000\002{}'"#);
        assert_eq!(child.recv().await, Ok(ChildMsg::Checked(Checked {})));
        assert_eq!(
            child.recv().await,
            Err(ClientError::Frame(FrameError::Json))
        );
        assert_eq!(
            child.recv().await,
            Err(ClientError::Frame(FrameError::Truncated))
        );
    }

    #[tokio::test]
    async fn wait_exit_reports_code_or_kills_after_the_limit() {
        let mut child = sh("exit 3");
        let info = child.wait_exit(Duration::from_secs(5)).await;
        assert_eq!(
            info,
            ExitInfo {
                code: Some(3),
                signal: None
            }
        );
        let mut child = sh("sleep 30");
        let started = Instant::now();
        let info = child.wait_exit(Duration::from_millis(100)).await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(
            info,
            ExitInfo {
                code: None,
                signal: Some(libc::SIGKILL)
            }
        );
    }

    #[tokio::test]
    async fn collect_exec_caps_and_drains() {
        let mut child =
            sh("head -c 1048576 /dev/zero | tr '\\0' o; head -c 102400 /dev/zero | tr '\\0' e >&2");
        let started = Instant::now();
        let out = child
            .collect_exec(64 * 1024, 16 * 1024, started + Duration::from_secs(10))
            .await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(out.stdout.len(), 64 * 1024);
        assert!(out.stdout.iter().all(|b| *b == b'o'));
        assert_eq!(out.stderr.len(), 16 * 1024);
        assert!(out.stderr.iter().all(|b| *b == b'e'));
        assert!(out.truncated);
        assert!(!out.timed_out);
        assert_eq!(
            out.exit,
            ExitInfo {
                code: Some(0),
                signal: None
            }
        );
        // Sotto il tetto: niente `truncated`.
        let mut child = sh("printf ciao; printf male >&2; exit 4");
        let out = child
            .collect_exec(
                64 * 1024,
                16 * 1024,
                Instant::now() + Duration::from_secs(10),
            )
            .await;
        assert_eq!(
            (out.stdout.as_slice(), out.stderr.as_slice()),
            (&b"ciao"[..], &b"male"[..])
        );
        assert!(!out.truncated && !out.timed_out);
        assert_eq!(out.exit.code, Some(4));
    }

    #[tokio::test]
    async fn collect_exec_kills_at_deadline() {
        let mut child = sh("printf prima; sleep 30 & sleep 30");
        let pgid = child.pgid().unwrap();
        let started = Instant::now();
        let out = child
            .collect_exec(64 * 1024, 16 * 1024, started + Duration::from_millis(300))
            .await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(out.timed_out);
        assert_eq!(out.stdout, b"prima");
        assert_eq!(out.exit.signal, Some(libc::SIGKILL));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(live_members(pgid), Vec::<i32>::new());
    }

    /// Il programma chiude le pipe ma resta vivo: la scadenza lo uccide.
    #[tokio::test]
    async fn collect_exec_kills_when_pipes_close_early() {
        let mut child = sh("exec >&- 2>&-; sleep 30");
        let started = Instant::now();
        let out = child
            .collect_exec(64 * 1024, 16 * 1024, started + Duration::from_millis(300))
            .await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(out.timed_out);
        assert_eq!(out.exit.signal, Some(libc::SIGKILL));
    }
}
