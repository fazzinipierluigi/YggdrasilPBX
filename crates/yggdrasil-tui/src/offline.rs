//! Modalità non interattive: `--logs` (log dal disco) e `--raw` (pipe verso
//! il canale locale).

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::logtail::tail_lines;
use crate::protocol::{
    ClientMsg, LogKind, LogPaths, PEER_DENIED, PROTOCOL_VERSION, ServerMsg, write_frame,
};

/// Silenzio massimo del servizio con risposte ancora attese.
const RAW_SILENCE: Duration = Duration::from_secs(10);

/// Stampa le ultime `lines` righe del log; 1 se manca o non è leggibile.
pub fn run_logs(
    logs: &LogPaths,
    kind: LogKind,
    lines: usize,
    out: &mut impl Write,
    err: &mut impl Write,
) -> ExitCode {
    let path = match kind {
        LogKind::Yggdrasil => &logs.yggdrasil,
        LogKind::Asterisk => &logs.asterisk,
    };
    match tail_lines(path, lines) {
        Ok(Some(found)) => {
            let written = found
                .iter()
                .try_for_each(|line| writeln!(out, "{line}"))
                .and_then(|()| out.flush());
            match written {
                Ok(()) => ExitCode::SUCCESS,
                // Pipe chiusa a valle (per esempio `| head`): non è un errore.
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
                Err(error) => {
                    let _ = writeln!(err, "Errore di scrittura: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Ok(None) => {
            let _ = writeln!(err, "Log non ancora presente: {}", path.display());
            ExitCode::from(1)
        }
        Err(error) => {
            let _ = writeln!(err, "Impossibile leggere {}: {error}", path.display());
            ExitCode::from(1)
        }
    }
}

/// Chiave del messaggio (`{"Chiave":{...}}`) e, se c'e', il suo `id`; serve
/// solo a contare le risposte attese, le righe passano senza modifiche.
fn tag_of(line: &[u8]) -> Option<(String, Option<u64>)> {
    let value: serde_json::Value = serde_json::from_slice(line).ok()?;
    let (key, inner) = value.as_object()?.iter().next()?;
    Some((key.clone(), inner.get("id").and_then(|id| id.as_u64())))
}

/// Invia a `tx` ogni riga non vuota (senza `\n`) fino a fine flusso.
fn spawn_lines<R>(mut reader: R, tx: mpsc::Sender<Vec<u8>>)
where
    R: AsyncBufRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    while matches!(line.last(), Some(b'\n' | b'\r')) {
                        line.pop();
                    }
                    if !line.is_empty() && tx.send(line).await.is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// Testo del permesso negato (socket non accessibile o utente rifiutato dal
/// servizio).
fn denied_on_socket(socket: &Path, sudo_command: &str) -> String {
    format!(
        "Permesso negato sul socket {}: serve root o l'utente yggdrasil: {sudo_command}",
        socket.display()
    )
}

/// La riga è il `Bye` con cui il servizio rifiuta l'utente.
fn peer_denied(line: &[u8]) -> bool {
    matches!(
        serde_json::from_slice::<ServerMsg>(line),
        Ok(ServerMsg::Bye { message }) if message == PEER_DENIED
    )
}

async fn emit<W: AsyncWrite + Unpin>(out: &mut W, line: &[u8]) -> io::Result<()> {
    out.write_all(line).await?;
    out.write_all(b"\n").await?;
    out.flush().await
}

/// Handshake, poi copia le righe di `stdin` verso il socket e quelle del
/// socket verso `stdout`, senza riserializzarle. Finisce a fine `stdin` con
/// tutte le `Call` risposte, o alla chiusura del servizio. Codici: 2 servizio
/// non raggiungibile, 3 permesso negato, 1 altri errori.
pub async fn run_raw<R, W>(
    socket: &Path,
    stdin: R,
    stdout: &mut W,
    err: &mut impl Write,
    sudo_command: &str,
) -> ExitCode
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let stream = match UnixStream::connect(socket).await {
        Ok(stream) => stream,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let _ = writeln!(err, "{}", denied_on_socket(socket, sudo_command));
            return ExitCode::from(3);
        }
        Err(_) => {
            let _ = writeln!(
                err,
                "Servizio non raggiungibile: nessuno ascolta su {}",
                socket.display()
            );
            return ExitCode::from(2);
        }
    };
    let (read, mut write) = stream.into_split();
    let hello = ClientMsg::Hello {
        version: PROTOCOL_VERSION,
    };
    if write_frame(&mut write, &hello).await.is_err() {
        let _ = writeln!(err, "Servizio non raggiungibile: connessione chiusa");
        return ExitCode::from(2);
    }

    let mut socket_reader = BufReader::new(read);
    let mut first = Vec::new();
    match timeout(RAW_SILENCE, socket_reader.read_until(b'\n', &mut first)).await {
        Ok(Ok(n)) if n > 0 => {}
        _ => {
            let _ = writeln!(
                err,
                "Servizio non raggiungibile: nessuna risposta all'handshake"
            );
            return ExitCode::from(2);
        }
    }
    while matches!(first.last(), Some(b'\n' | b'\r')) {
        first.pop();
    }
    if peer_denied(&first) {
        let _ = writeln!(err, "{}", denied_on_socket(socket, sudo_command));
        return ExitCode::from(3);
    }
    if emit(stdout, &first).await.is_err() {
        return ExitCode::from(1);
    }
    let accepted =
        serde_json::from_slice::<serde_json::Value>(&first).is_ok_and(|v| v.get("Hello").is_some());
    if !accepted {
        let _ = writeln!(err, "Il servizio ha rifiutato la connessione");
        return ExitCode::from(1);
    }

    let (stdin_tx, mut stdin_rx) = mpsc::channel(16);
    spawn_lines(BufReader::new(stdin), stdin_tx);
    let (socket_tx, mut socket_rx) = mpsc::channel(16);
    spawn_lines(socket_reader, socket_tx);

    // Risposte attese: id delle `Call` e numero di `Login` senza esito.
    let mut pending: HashSet<u64> = HashSet::new();
    let mut logins: usize = 0;
    let mut stdin_open = true;
    loop {
        if !stdin_open && pending.is_empty() && logins == 0 {
            return ExitCode::SUCCESS;
        }
        // Il silenzio conta solo quando si attendono le ultime risposte.
        let socket_wait = if stdin_open {
            Duration::from_secs(365 * 24 * 3600)
        } else {
            RAW_SILENCE
        };
        tokio::select! {
            line = stdin_rx.recv(), if stdin_open => match line {
                Some(line) => {
                    match tag_of(&line) {
                        Some((tag, Some(id))) if tag == "Call" => {
                            pending.insert(id);
                        }
                        Some((tag, _)) if tag == "Login" => logins += 1,
                        _ => {}
                    }
                    let sent = write.write_all(&line).await.is_ok()
                        && write.write_all(b"\n").await.is_ok()
                        && write.flush().await.is_ok();
                    if !sent {
                        let _ = writeln!(err, "Connessione al servizio chiusa");
                        return ExitCode::from(1);
                    }
                }
                None => stdin_open = false,
            },
            line = timeout(socket_wait, socket_rx.recv()) => match line {
                Ok(Some(line)) => {
                    match tag_of(&line) {
                        Some((tag, Some(id))) if tag == "Reply" => {
                            pending.remove(&id);
                        }
                        Some((tag, _)) if tag == "LoginOk" || tag == "LoginFailed" => {
                            logins = logins.saturating_sub(1);
                        }
                        _ => {}
                    }
                    if emit(stdout, &line).await.is_err() {
                        return ExitCode::from(1);
                    }
                }
                Ok(None) => {
                    // Servizio chiuso: se non si attende altro, è una fine regolare.
                    return if pending.is_empty() && logins == 0 {
                        ExitCode::SUCCESS
                    } else {
                        let _ = writeln!(err, "Il servizio ha chiuso la connessione");
                        ExitCode::from(1)
                    };
                }
                Err(_) => {
                    let _ = writeln!(err, "Nessuna risposta dal servizio entro 10 secondi");
                    return ExitCode::from(1);
                }
            },
        }
    }
}
