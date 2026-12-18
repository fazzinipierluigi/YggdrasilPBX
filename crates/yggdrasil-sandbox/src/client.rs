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
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
    /// rimasto nel gruppo. Ripetibile; nessun effetto dopo che `wait_exit`
    /// ha raccolto il processo.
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

    /// Attende l'uscita al più per `limit`; poi uccide il gruppo e attende
    /// la fine.
    pub async fn wait_exit(&mut self, limit: Duration) -> ExitInfo {
        let status = match tokio::time::timeout(limit, self.child.wait()).await {
            Ok(status) => status,
            Err(_) => {
                self.kill_group();
                self.child.wait().await
            }
        };
        if status.is_ok() {
            self.reaped = true;
        }
        match status {
            Ok(status) => ExitInfo {
                code: status.code(),
                signal: status.signal(),
            },
            Err(_) => ExitInfo {
                code: None,
                signal: None,
            },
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
    use std::time::Instant;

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

    /// Dopo che `wait_exit` ha raccolto il processo, il numero del gruppo
    /// può essere riusato: `Drop` non deve più mandare `kill(-pgid)`. Il
    /// `sleep` rimasto nel gruppo (tenuto vivo apposta) lo dimostra.
    #[tokio::test]
    async fn drop_after_reap_does_not_kill_the_group() {
        let mut child = sh("sleep 30 & exit 0");
        let pgid = child.pgid().unwrap();
        let info = child.wait_exit(Duration::from_secs(5)).await;
        assert_eq!(info.code, Some(0));
        let started = Instant::now();
        while live_members(pgid).is_empty() && started.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(live_members(pgid).len(), 1, "sleep non avviato");
        drop(child);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let survivors = live_members(pgid);
        // Pulizia: il gruppo esiste ancora (il `sleep` lo tiene), il numero
        // non è stato riusato.
        // SAFETY: segnale al gruppo creato da questo test.
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
        assert_eq!(
            survivors.len(),
            1,
            "Drop ha ucciso il gruppo dopo la raccolta"
        );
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
}
