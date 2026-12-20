//! Ponte SOCKS5 locale per MongoDB (§11.3 della spec dei database).
//!
//! Il driver di MongoDB apre da sé le sue connessioni (monitoraggio, pool)
//! verso gli host della stringa, ognuno in connessione diretta: per farle
//! passare tutte dal controllo della §11.1 il client di una corsa parla
//! solo con questo ponte (`ClientOptions::socks5_proxy`). Il ponte:
//!
//! - ascolta solo su `127.0.0.1`, porta effimera, ed è uno per il server,
//!   creato al primo uso ([`Bridge::get_or_start`]); un cliente che non
//!   viene dal loopback si chiude subito;
//! - vuole utente e password (RFC 1929) **casuali per corsa** (32 byte
//!   ciascuno): senza, o con quelli di una corsa finita, rifiuta;
//! - per ogni `CONNECT host:porta` (il driver manda il nome, non un indirizzo
//!   risolto) controlla che la coppia sia coperta dal permesso della corsa
//!   (`not_granted`), risolve il nome **una volta** e ricalcola ammissione e
//!   piano TLS di ogni indirizzo come [`resolve_checked`] e
//!   [`CheckedTarget::tls_plan`] (`blocked`, `insecure`): MongoDB del
//!   centralino escluso, insieme non risolto chiuso per difetto, reti private
//!   e locali solo se la piattaforma le ammette;
//! - apre il TCP solo verso l'indirizzo controllato e copia i byte contando
//!   quelli ricevuti con il [`WireBudget`] della corsa (4 MiB per
//!   operazione, §11.4); in chiaro legge anche l'header di ogni risposta e
//!   chiude prima che il driver riservi un buffer oltre il conto;
//! - tiene al più `MAX_PENDING_HANDSHAKES` saluti in corso insieme.
//!
//! Il ponte non dà privilegi a un processo locale che lo trovasse: con le
//! credenziali di una corsa ammette solo ciò che il permesso del tenant già
//! ammette (Ruling 4). Il rifiuto di un `CONNECT` resta nella corsa
//! ([`BridgeTicket::refusal`]): un'operazione che fallisce perché nessun
//! membro ammesso risponde riceve quel codice. Nel log solo codici: mai
//! host, credenziali né indirizzi.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use rand::RngCore;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use yggdrasil_heimdall::limits::DB_CONNECT_TIMEOUT_S;
use zeroize::Zeroizing;

use super::connect::{
    CheckedTarget, ConnectCtx, CountedStream, DbCode, WireBudget, open_stream, resolve_checked,
    same_host,
};
use super::uri::TlsWant;

/// Tempo per il saluto SOCKS5 e la richiesta del cliente.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// Tunnel aperti insieme per una corsa, al più: un client ne usa uno per
/// membro per il monitoraggio più quelli delle operazioni.
const MAX_TUNNELS_PER_RUN: usize = 32;
/// Byte casuali di utente e password.
const SECRET_BYTES: usize = 32;
/// Saluti in corso insieme (prima delle credenziali), per tutto il ponte:
/// oltre, la connessione si chiude subito.
const MAX_PENDING_HANDSHAKES: usize = 64;
/// Messaggio del protocollo di MongoDB più grande che il ponte lascia
/// passare dal server al driver in chiaro (il tetto predefinito del
/// driver, 48 MiB); il conto dei byte dell'operazione è comunque più
/// stretto.
const MAX_WIRE_MESSAGE: u64 = 48 * 1024 * 1024;
/// L'header di un messaggio del protocollo di MongoDB.
const WIRE_HEADER: u64 = 16;

/// Risposte della §6 della RFC 1928.
const REP_OK: u8 = 0x00;
const REP_FAILURE: u8 = 0x01;
const REP_NOT_ALLOWED: u8 = 0x02;
const REP_REFUSED: u8 = 0x05;
const REP_COMMAND: u8 = 0x07;
const REP_ADDRESS: u8 = 0x08;

/// Il posto del ponte nello stato condiviso degli script: vuoto fino al
/// primo uso.
pub type BridgeSlot = Arc<tokio::sync::Mutex<Option<Arc<Bridge>>>>;

/// Quello che una corsa può raggiungere dal ponte: le coppie host e porta
/// coperte dal permesso (host del permesso di database con lo schema
/// `mongodb` nella rete dello script), il TLS chiesto dalla stringa, il
/// contesto dell'ammissione e il conto dei byte ricevuti.
pub struct BridgeRun {
    pub hosts: Vec<(String, u16)>,
    pub tls: TlsWant,
    pub ctx: ConnectCtx,
    pub budget: WireBudget,
}

impl fmt::Debug for BridgeRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BridgeRun")
            .field("hosts", &self.hosts.len())
            .field("tls", &self.tls)
            .field("ctx", &self.ctx)
            .finish_non_exhaustive()
    }
}

/// Una corsa registrata: password, permesso, revoca, ultimo rifiuto, tunnel
/// aperti.
struct Entry {
    password: Zeroizing<String>,
    run: BridgeRun,
    cancel: CancellationToken,
    refusal: Mutex<Option<DbCode>>,
    tunnels: AtomicUsize,
}

impl Entry {
    fn refuse(&self, code: DbCode) {
        *crate::util::lock_unpoisoned(&self.refusal) = Some(code);
    }
}

struct Inner {
    runs: Mutex<HashMap<String, Arc<Entry>>>,
    /// Richieste `CONNECT` ricevute con credenziali valide, da sempre.
    connects: AtomicUsize,
    handshakes: Arc<Semaphore>,
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            runs: Mutex::new(HashMap::new()),
            connects: AtomicUsize::new(0),
            handshakes: Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES)),
        }
    }
}

/// L'ascoltatore unico del ponte.
pub struct Bridge {
    addr: SocketAddr,
    inner: Arc<Inner>,
    task: JoinHandle<()>,
}

impl fmt::Debug for Bridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bridge")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Testo casuale di `SECRET_BYTES` byte, in esadecimale.
fn random_text() -> Zeroizing<String> {
    let mut bytes = Zeroizing::new([0u8; SECRET_BYTES]);
    rand::rngs::OsRng.fill_bytes(bytes.as_mut());
    let mut text = Zeroizing::new(String::with_capacity(SECRET_BYTES * 2));
    for byte in bytes.iter() {
        text.push(char::from(HEX[usize::from(byte >> 4)]));
        text.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    text
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// Confronto a tempo costante (la lunghezza non è un segreto: è fissa).
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Bridge {
    /// Il ponte dello stato condiviso; al primo uso (o se l'ascoltatore si è
    /// fermato) si apre su `127.0.0.1` a una porta effimera. Ascoltatore non
    /// aperto → `network`.
    pub async fn get_or_start(slot: &BridgeSlot) -> Result<Arc<Bridge>, DbCode> {
        let mut guard = slot.lock().await;
        if let Some(bridge) = guard.as_ref()
            && !bridge.task.is_finished()
        {
            return Ok(bridge.clone());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| DbCode::Network)?;
        let addr = listener.local_addr().map_err(|_| DbCode::Network)?;
        let inner = Arc::new(Inner::default());
        let task = tokio::spawn(accept_loop(listener, inner.clone()));
        let bridge = Arc::new(Bridge { addr, inner, task });
        *guard = Some(bridge.clone());
        Ok(bridge)
    }

    /// L'indirizzo dell'ascoltatore (sempre `127.0.0.1`).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Richieste `CONNECT` ricevute con credenziali valide da quando il
    /// ponte è aperto, accettate o rifiutate.
    pub fn connects(&self) -> usize {
        self.inner.connects.load(Ordering::Relaxed)
    }

    /// Registra una corsa: utente e password casuali, validi finché il
    /// biglietto vive.
    pub fn register(&self, run: BridgeRun) -> BridgeTicket {
        let username = random_text();
        let password = random_text();
        let entry = Arc::new(Entry {
            password: password.clone(),
            run,
            cancel: CancellationToken::new(),
            refusal: Mutex::new(None),
            tunnels: AtomicUsize::new(0),
        });
        crate::util::lock_unpoisoned(&self.inner.runs).insert((*username).clone(), entry.clone());
        BridgeTicket {
            username,
            password,
            entry,
            inner: Arc::downgrade(&self.inner),
        }
    }
}

/// Le credenziali di una corsa. Alla caduta le credenziali non valgono più e
/// ogni tunnel della corsa si chiude. `Debug` senza credenziali.
pub struct BridgeTicket {
    pub username: Zeroizing<String>,
    pub password: Zeroizing<String>,
    entry: Arc<Entry>,
    inner: Weak<Inner>,
}

impl fmt::Debug for BridgeTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BridgeTicket").finish_non_exhaustive()
    }
}

impl BridgeTicket {
    /// L'ultimo `CONNECT` rifiutato della corsa: `not_granted`, `blocked` o
    /// `insecure`.
    pub fn refusal(&self) -> Option<DbCode> {
        *crate::util::lock_unpoisoned(&self.entry.refusal)
    }

    /// Operazione nuova: il rifiuto si dimentica.
    pub fn clear_refusal(&self) {
        *crate::util::lock_unpoisoned(&self.entry.refusal) = None;
    }

    /// Il conto dei byte ricevuti della corsa.
    pub fn budget(&self) -> &WireBudget {
        &self.entry.run.budget
    }

    /// Tunnel aperti in questo momento.
    pub fn tunnels(&self) -> usize {
        self.entry.tunnels.load(Ordering::Relaxed)
    }
}

impl Drop for BridgeTicket {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            let mut runs = crate::util::lock_unpoisoned(&inner.runs);
            if runs
                .get(self.username.as_str())
                .is_some_and(|entry| Arc::ptr_eq(entry, &self.entry))
            {
                runs.remove(self.username.as_str());
            }
        }
        self.entry.cancel.cancel();
    }
}

async fn accept_loop(listener: TcpListener, inner: Arc<Inner>) {
    loop {
        let (socket, peer) = match listener.accept().await {
            Ok(pair) => pair,
            Err(_) => {
                // Descrittori finiti o simili: si riprova poco dopo.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        if !peer.ip().is_loopback() {
            drop(socket);
            continue;
        }
        // Troppi saluti in corso: chiusa subito, senza un compito.
        let Ok(permit) = inner.handshakes.clone().try_acquire_owned() else {
            drop(socket);
            continue;
        };
        let inner = inner.clone();
        tokio::spawn(async move {
            serve(socket, &inner, permit).await;
        });
    }
}

/// Saluto con utente e password (RFC 1928 §3, RFC 1929): la corsa delle
/// credenziali, o `None` (risposta di rifiuto già mandata).
async fn authenticate(socket: &mut TcpStream, inner: &Inner) -> Option<Arc<Entry>> {
    let mut head = [0u8; 2];
    socket.read_exact(&mut head).await.ok()?;
    if head[0] != 5 {
        return None;
    }
    let mut methods = vec![0u8; usize::from(head[1])];
    socket.read_exact(&mut methods).await.ok()?;
    if !methods.contains(&0x02) {
        let _ = socket.write_all(&[5, 0xff]).await;
        return None;
    }
    socket.write_all(&[5, 0x02]).await.ok()?;
    let mut version = [0u8; 2];
    socket.read_exact(&mut version).await.ok()?;
    if version[0] != 1 {
        return None;
    }
    let mut username = Zeroizing::new(vec![0u8; usize::from(version[1])]);
    socket.read_exact(&mut username).await.ok()?;
    let mut length = [0u8; 1];
    socket.read_exact(&mut length).await.ok()?;
    let mut password = Zeroizing::new(vec![0u8; usize::from(length[0])]);
    socket.read_exact(&mut password).await.ok()?;
    let found = std::str::from_utf8(&username).ok().and_then(|name| {
        crate::util::lock_unpoisoned(&inner.runs)
            .get(name)
            .cloned()
            .filter(|entry| {
                same_secret(entry.password.as_bytes(), &password) && !entry.cancel.is_cancelled()
            })
    });
    match found {
        Some(entry) => {
            socket.write_all(&[1, 0]).await.ok()?;
            Some(entry)
        }
        None => {
            tracing::debug!("ponte dei database: credenziali rifiutate");
            let _ = socket.write_all(&[1, 1]).await;
            None
        }
    }
}

/// La richiesta (RFC 1928 §4): host (nome in minuscolo o IP) e porta; un
/// comando diverso da `CONNECT` o un tipo d'indirizzo ignoto → il codice di
/// risposta.
async fn read_request(socket: &mut TcpStream) -> Option<Result<(String, u16), u8>> {
    let mut head = [0u8; 4];
    socket.read_exact(&mut head).await.ok()?;
    // Versione 5 e byte riservato a zero.
    if head[0] != 5 || head[2] != 0 {
        return None;
    }
    let host = match head[3] {
        1 => {
            let mut octets = [0u8; 4];
            socket.read_exact(&mut octets).await.ok()?;
            IpAddr::from(octets).to_string()
        }
        3 => {
            let mut length = [0u8; 1];
            socket.read_exact(&mut length).await.ok()?;
            let mut name = vec![0u8; usize::from(length[0])];
            socket.read_exact(&mut name).await.ok()?;
            match String::from_utf8(name) {
                Ok(name) => name.to_ascii_lowercase(),
                Err(_) => return Some(Err(REP_ADDRESS)),
            }
        }
        4 => {
            let mut octets = [0u8; 16];
            socket.read_exact(&mut octets).await.ok()?;
            IpAddr::from(octets).to_string()
        }
        _ => return Some(Err(REP_ADDRESS)),
    };
    let mut port = [0u8; 2];
    socket.read_exact(&mut port).await.ok()?;
    if head[1] != 1 {
        return Some(Err(REP_COMMAND));
    }
    Some(Ok((host, u16::from_be_bytes(port))))
}

async fn reply(socket: &mut TcpStream, code: u8) -> bool {
    socket
        .write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .is_ok()
}

/// Il controllo di un `CONNECT` (§11.1, §11.2, §12.3): coppia coperta dal
/// permesso, una risoluzione, ogni indirizzo ammesso, piano TLS possibile.
async fn check(entry: &Entry, host: &str, port: u16) -> Result<CheckedTarget, DbCode> {
    let run = &entry.run;
    if !run
        .hosts
        .iter()
        .any(|(granted, granted_port)| *granted_port == port && same_host(granted, host))
    {
        return Err(DbCode::NotGranted);
    }
    let target = resolve_checked(host, port, &run.ctx).await?;
    target.tls_plan(run.tls)?;
    Ok(target)
}

/// Una connessione al ponte: saluto, richiesta, controllo (con il posto
/// fra i saluti in corso), tunnel contato.
async fn serve(mut socket: TcpStream, inner: &Inner, permit: tokio::sync::OwnedSemaphorePermit) {
    let Ok(Some(entry)) = tokio::time::timeout(HANDSHAKE, authenticate(&mut socket, inner)).await
    else {
        return;
    };
    let (host, port) = match tokio::time::timeout(HANDSHAKE, read_request(&mut socket)).await {
        Ok(Some(Ok(pair))) => pair,
        Ok(Some(Err(code))) => {
            reply(&mut socket, code).await;
            return;
        }
        _ => return,
    };
    inner.connects.fetch_add(1, Ordering::Relaxed);
    let target = match check(&entry, &host, port).await {
        Ok(target) => target,
        Err(code) => {
            tracing::debug!(
                code = code.as_str(),
                "ponte dei database: CONNECT rifiutato"
            );
            entry.refuse(code);
            reply(&mut socket, REP_NOT_ALLOWED).await;
            return;
        }
    };
    if entry.cancel.is_cancelled() {
        reply(&mut socket, REP_NOT_ALLOWED).await;
        return;
    }
    drop(permit);
    if entry.tunnels.fetch_add(1, Ordering::Relaxed) >= MAX_TUNNELS_PER_RUN {
        entry.tunnels.fetch_sub(1, Ordering::Relaxed);
        reply(&mut socket, REP_FAILURE).await;
        return;
    }
    tunnel(socket, &entry, &target).await;
    entry.tunnels.fetch_sub(1, Ordering::Relaxed);
}

async fn tunnel(mut socket: TcpStream, entry: &Entry, target: &CheckedTarget) {
    let deadline = Instant::now() + Duration::from_secs(DB_CONNECT_TIMEOUT_S);
    let remote = match open_stream(target, deadline).await {
        Ok(stream) => stream.into_inner(),
        Err(_) => {
            reply(&mut socket, REP_REFUSED).await;
            return;
        }
    };
    if !reply(&mut socket, REP_OK).await {
        return;
    }
    let mut remote = CountedStream::new(remote, entry.run.budget.clone());
    let budget = &entry.run.budget;
    let copy = async {
        if entry.run.tls == TlsWant::Disable {
            // In chiaro: le risposte messaggio per messaggio, con la
            // lunghezza controllata prima che il driver la veda.
            let (mut from_remote, mut to_remote) = tokio::io::split(remote);
            let (mut from_client, mut to_client) = socket.split();
            tokio::select! {
                _ = tokio::io::copy(&mut from_client, &mut to_remote) => {}
                () = replies(&mut from_remote, &mut to_client, budget) => {}
            }
        } else {
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut remote).await;
        }
    };
    tokio::select! {
        biased;
        () = entry.cancel.cancelled() => {}
        () = copy => {}
    }
}

/// Le risposte del server in chiaro verso il driver, un messaggio alla
/// volta: un header che annuncia più di [`MAX_WIRE_MESSAGE`] o più di
/// quanto resta nel conto dell'operazione chiude il conto (quindi ogni
/// tunnel della corsa) **prima** di arrivare al driver. Il driver riserva
/// il buffer di un messaggio dalla lunghezza dell'header, con un tetto che
/// sceglie il server (`maxMessageSizeBytes`, fino a 2 GiB): così non
/// riserva mai più del conto (§11.4). Con il TLS il ponte non vede gli
/// header (vedi la §11.4 della spec, rischio residuo).
async fn replies<R, W>(remote: &mut R, client: &mut W, budget: &WireBudget)
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    loop {
        let mut header = [0u8; 16];
        if remote.read_exact(&mut header).await.is_err() {
            return;
        }
        let length = i32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let body = match u64::try_from(length) {
            Ok(length)
                if (WIRE_HEADER..=MAX_WIRE_MESSAGE).contains(&length)
                    && length - WIRE_HEADER <= budget.remaining() =>
            {
                length - WIRE_HEADER
            }
            _ => {
                tracing::debug!("ponte dei database: messaggio di MongoDB oltre il conto");
                budget.trip();
                return;
            }
        };
        if client.write_all(&header).await.is_err() {
            return;
        }
        let mut rest = (&mut *remote).take(body);
        match tokio::io::copy(&mut rest, client).await {
            Ok(copied) if copied == body => {}
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_random_hex_of_32_bytes() {
        let a = random_text();
        let b = random_text();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(*a, *b);
    }

    #[test]
    fn hosts_compare_by_ip_or_name() {
        assert!(same_host("127.0.0.1", "::ffff:127.0.0.1"));
        assert!(same_host("M1.Example.com", "m1.example.com"));
        assert!(!same_host("127.0.0.1", "localhost"));
        assert!(same_secret(b"abc", b"abc"));
        assert!(!same_secret(b"abc", b"abd"));
        assert!(!same_secret(b"abc", b"abcd"));
    }
}
