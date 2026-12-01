//! `security.log` di Asterisk: parser delle righe e lettore in coda.
//!
//! L'`AccountID` serve solo a contare gli account distinti: diventa subito un
//! hash in memoria e non si salva né si registra mai.

use super::SecurityShared;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::SeekFrom;
use std::net::IpAddr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::security::canonical_ip;

/// Intervallo fra due letture del file.
const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Byte letti al massimo a ogni giro.
const READ_CHUNK: usize = 4 * 1024 * 1024;
/// Valore di `AccountID` quando Asterisk non conosce l'account.
const UNKNOWN_ACCOUNT: &str = "<unknown>";
/// `ACLName` delle «Reti ammesse» di un interno (prova del Task 1).
const ENDPOINT_ACL_NAME: &str = "not_match_endpoint_acl";

/// Tipo di evento di sicurezza che interessa al rilevamento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecEventKind {
    /// Password sbagliata (`ChallengeResponseFailed` con un account noto, o
    /// `InvalidPassword`).
    BadPassword,
    /// Account inesistente (`InvalidAccountID`).
    UnknownAccount,
    /// `FailedACL` dell'ACL globale: non conta.
    FailedAclGlobal,
    /// `FailedACL` delle «Reti ammesse» di un interno: conta come password.
    FailedAclEndpoint,
    /// Autenticazione riuscita.
    SuccessfulAuth,
}

/// Evento letto dal log: nessun testo dell'account, solo il suo hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecEvent {
    pub kind: SecEventKind,
    pub ip: IpAddr,
    pub account_hash: u64,
}

/// Valore del campo `key="…"` della riga. Il campo deve iniziare dopo uno
/// spazio o una virgola, così `AccountID` non combacia dentro un altro nome.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=\"");
    let mut from = 0;
    while let Some(found) = line[from..].find(&needle) {
        let start = from + found;
        let boundary = start == 0 || matches!(line.as_bytes()[start - 1], b' ' | b',');
        let value_start = start + needle.len();
        if boundary {
            let rest = &line[value_start..];
            return rest.find('"').map(|end| &rest[..end]);
        }
        from = value_start;
    }
    None
}

/// IP di `RemoteAddress` (`IPV4/UDP/1.2.3.4/5060`, `IPV6/TCP/fd00::4/5060`),
/// senza porta, in forma canonica.
fn remote_ip(address: &str) -> Option<IpAddr> {
    let mut parts = address.split('/');
    let family = parts.next()?;
    if !family.eq_ignore_ascii_case("IPV4") && !family.eq_ignore_ascii_case("IPV6") {
        return None;
    }
    let _transport = parts.next()?;
    let host = parts.next()?;
    let _port = parts.next()?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.parse::<IpAddr>().ok().map(canonical_ip)
}

fn hash_account(account: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    account.hash(&mut hasher);
    hasher.finish()
}

/// Interpreta una riga di `security.log`. `None` per le righe che non sono
/// eventi di interesse (sfide, righe di avvio, `ChallengeResponseFailed` con
/// `AccountID="<unknown>"`, formati sconosciuti).
pub fn parse_security_line(line: &str) -> Option<SecEvent> {
    let event = field(line, "SecurityEvent")?;
    let account = field(line, "AccountID").unwrap_or("");
    let ip = remote_ip(field(line, "RemoteAddress")?)?;
    let kind = match event {
        "SuccessfulAuth" => SecEventKind::SuccessfulAuth,
        "InvalidAccountID" => SecEventKind::UnknownAccount,
        // Per un account inesistente e per le «Reti ammesse» Asterisk sfida
        // con un endpoint artificiale e scrive anche questo evento con
        // `<unknown>`: l'evento vero è già stato scritto prima.
        "ChallengeResponseFailed" if account == UNKNOWN_ACCOUNT => return None,
        "ChallengeResponseFailed" | "InvalidPassword" => SecEventKind::BadPassword,
        "FailedACL" => match field(line, "ACLName") {
            // L'ACL globale non scrive eventi (prova del Task 1): se mai
            // arrivasse, ha un nome diverso da quello degli interni.
            Some(name) if name != ENDPOINT_ACL_NAME => SecEventKind::FailedAclGlobal,
            _ => SecEventKind::FailedAclEndpoint,
        },
        _ => return None,
    };
    Some(SecEvent {
        kind,
        ip,
        account_hash: hash_account(account),
    })
}

// ----------------------------------------------------------- lettore ----

/// Posizione di lettura: inode del file e byte già consumati (sempre a fine
/// riga).
#[derive(Debug, Clone)]
struct Cursor {
    inode: u64,
    offset: u64,
    /// Primi byte del file all'ultima lettura: se cambiano a parità di inode,
    /// il file è stato svuotato e riscritto (anche oltre l'offset vecchio).
    head: Vec<u8>,
}

/// Byte iniziali che identificano il contenuto di un file.
const HEAD_LEN: usize = 256;

/// Primi byte del file (al massimo [`HEAD_LEN`]).
async fn read_head(path: &Path) -> Vec<u8> {
    let mut buffer = Vec::new();
    if let Ok(file) = tokio::fs::File::open(path).await {
        let _ = file.take(HEAD_LEN as u64).read_to_end(&mut buffer).await;
    }
    buffer
}

/// Come [`run_security_log_reader`], con l'intervallo di lettura a scelta
/// (i test lo accorciano).
pub async fn run_security_log_reader_every(
    path: PathBuf,
    tx: mpsc::Sender<SecEvent>,
    shared: SecurityShared,
    cancel: CancellationToken,
    interval: Duration,
) {
    let rotated = rotated_path(&path);
    // Un file che c'è già alla partenza si legge dalla fine; uno che compare
    // dopo è nuovo e si legge da capo.
    let mut cursor = match tokio::fs::metadata(&path).await {
        Ok(meta) => Some(Cursor {
            inode: meta.ino(),
            offset: meta.len(),
            head: read_head(&path).await,
        }),
        Err(_) => None,
    };
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(interval) => {}
        }
        match poll(&path, &rotated, &mut cursor, &tx).await {
            Poll::Read => shared.mark_security_log_read(),
            Poll::Waiting => {}
            Poll::Closed => return,
        }
    }
}

/// Lettore in coda di `path`: polling di 1 s, partenza dalla fine, attesa di
/// un file mancante, rotazione per copia e svuotamento (legge il resto di
/// `<path>.1` e riparte da 0) o per nuovo inode (riparte da 0). Aggiorna
/// `security_log_read_at` a ogni lettura riuscita.
pub async fn run_security_log_reader(
    path: PathBuf,
    tx: mpsc::Sender<SecEvent>,
    shared: SecurityShared,
    cancel: CancellationToken,
) {
    run_security_log_reader_every(path, tx, shared, cancel, POLL_INTERVAL).await;
}

fn rotated_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

enum Poll {
    Read,
    Waiting,
    Closed,
}

async fn poll(
    path: &Path,
    rotated: &Path,
    cursor: &mut Option<Cursor>,
    tx: &mpsc::Sender<SecEvent>,
) -> Poll {
    let meta = match tokio::fs::metadata(path).await {
        Ok(meta) => meta,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("security.log non leggibile: {error}");
            }
            return Poll::Waiting;
        }
    };
    let mut current = match cursor.clone() {
        Some(current) => current,
        // File comparso dopo la partenza: tutto il contenuto è nuovo.
        None => Cursor {
            inode: meta.ino(),
            offset: 0,
            head: Vec::new(),
        },
    };
    let head = read_head(path).await;
    let rewritten = current.inode == meta.ino()
        && !current.head.is_empty()
        && !head.starts_with(&current.head)
        && !current.head.starts_with(&head);
    if current.inode != meta.ino() {
        // Rotazione per rinomina: il vecchio file ora è `<path>.1`.
        if drain_old(rotated, Some(current.inode), current.offset, tx)
            .await
            .is_none()
        {
            return Poll::Closed;
        }
        current = Cursor {
            inode: meta.ino(),
            offset: 0,
            head: Vec::new(),
        };
    } else if meta.len() < current.offset || rewritten {
        // Rotazione per copia e svuotamento: il vecchio contenuto è in
        // `<path>.1`, un file nuovo; si legge il resto dall'offset salvato.
        if drain_old(rotated, None, current.offset, tx).await.is_none() {
            return Poll::Closed;
        }
        current.offset = 0;
        current.head = Vec::new();
    }
    let Some(consumed) = read_new(path, current.offset, tx).await else {
        return Poll::Closed;
    };
    current.offset += consumed;
    // Il contenuto iniziale può essere cresciuto: si tiene il più lungo.
    if current.head.len() < HEAD_LEN {
        current.head = read_head(path).await;
    }
    *cursor = Some(current);
    Poll::Read
}

/// Legge il resto del file ruotato dall'offset salvato. Con `inode` il file
/// deve essere quello che si leggeva. `None` se il ricevitore è chiuso.
async fn drain_old(
    rotated: &Path,
    inode: Option<u64>,
    offset: u64,
    tx: &mpsc::Sender<SecEvent>,
) -> Option<()> {
    let Ok(meta) = tokio::fs::metadata(rotated).await else {
        return Some(());
    };
    if inode.is_some_and(|inode| inode != meta.ino()) || meta.len() <= offset {
        return Some(());
    }
    // Il resto può superare un blocco di lettura: si legge fino in fondo.
    let mut offset = offset;
    loop {
        let consumed = read_new(rotated, offset, tx).await?;
        if consumed == 0 {
            return Some(());
        }
        offset += consumed;
    }
}

/// Legge da `offset` fino alla fine del file (al massimo [`READ_CHUNK`]) e
/// inoltra gli eventi delle righe complete. Restituisce i byte consumati;
/// `None` se il ricevitore è chiuso.
async fn read_new(path: &Path, offset: u64, tx: &mpsc::Sender<SecEvent>) -> Option<u64> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(_) => return Some(0),
    };
    if file.seek(SeekFrom::Start(offset)).await.is_err() {
        return Some(0);
    }
    let mut buffer = Vec::new();
    if let Err(error) = file.take(READ_CHUNK as u64).read_to_end(&mut buffer).await {
        tracing::warn!("lettura di security.log fallita: {error}");
        return Some(0);
    }
    let complete = match buffer.iter().rposition(|byte| *byte == b'\n') {
        Some(last) => last + 1,
        // Nessuna riga completa in un blocco intero: non è una riga di
        // Asterisk, si scarta per non restare fermi.
        None if buffer.len() >= READ_CHUNK => buffer.len(),
        None => return Some(0),
    };
    for line in buffer[..complete].split(|byte| *byte == b'\n') {
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        if let Some(event) = parse_security_line(text)
            && tx.send(event).await.is_err()
        {
            return None;
        }
    }
    Some(complete as u64)
}
