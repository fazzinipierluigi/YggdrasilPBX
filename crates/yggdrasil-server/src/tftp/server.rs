//! Ascolto UDP e trasferimenti del server TFTP in sola lettura (spec §8).
//!
//! Il socket d'ascolto riceve solo le richieste; ogni trasferimento ha un
//! socket suo (il TID del server, RFC 1350). La decisione su che cosa servire
//! è la stessa dell'HTTP ([`crate::provisioning::fetch::decide`], canale
//! `Tftp`): qui si traduce nelle risposte della tabella del §8.3.

use super::ListenerStatus;
use super::TftpShared;
use super::proto::{
    Action, ERR_ACCESS, ERR_NOT_FOUND, ERR_UNDEFINED, ERR_UNKNOWN_TID, Event, MAX_REQUEST, Options,
    Packet, Sender, check_mode, encode, negotiate, parse,
};
use crate::provisioning::fetch::{
    Asked, Channel, Decision, FirmwareFile, Refusal, apply_refusal, decide, record_secure_refused,
    record_served,
};
use crate::tenant::AppState;
use mongodb::bson::DateTime;
use std::borrow::Cow;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::UdpSocket;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::provisioning::is_valid_file_name;
use yggdrasil_telephony::provisioning::tftp::split_tftp_name;
use yggdrasil_telephony::security::{Verdict, canonical_ip, verdict};

/// Trasferimenti insieme dallo stesso IP, al massimo (spec §8.2).
pub const MAX_PER_IP: usize = 4;
/// Durata massima di un trasferimento (spec §8.4).
pub const MAX_DURATION: Duration = Duration::from_secs(30 * 60);
/// File con MAC e file comuni, al massimo, in memoria (spec §8.4).
pub const MAX_MEMORY_FILE: usize = 1024 * 1024;

/// L'IP è nella zona fidata (o è loopback). Gli host dei trunk non contano:
/// nessun IP implicito (spec §8.2).
pub fn is_trusted(state: &AppState, ip: IpAddr) -> bool {
    let snapshot = state.security.snapshot();
    let banned = snapshot.web_bans.contains(&ip);
    verdict(ip, &snapshot.networks, &[], banned) == Verdict::Trusted
}

/// Nome del file per i log: mai il token (`***/<file>`).
pub fn masked_name(file: &str) -> String {
    if is_valid_file_name(file) {
        format!("***/{file}")
    } else {
        "***/<nome non valido>".to_string()
    }
}

/// Trasferimenti in corso per IP; il permesso rilascia al drop.
#[derive(Clone, Default)]
struct PerIp(Arc<Mutex<HashMap<IpAddr, usize>>>);

struct IpSlot {
    map: PerIp,
    ip: IpAddr,
}

impl PerIp {
    fn take(&self, ip: IpAddr) -> Option<IpSlot> {
        let mut map = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = map.entry(ip).or_insert(0);
        if *count >= MAX_PER_IP {
            return None;
        }
        *count += 1;
        Some(IpSlot {
            map: self.clone(),
            ip,
        })
    }
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut map = self
            .map
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = map.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// Manda un ERROR da un socket nuovo (il TID del server) e non aspetta
/// altro.
async fn reject(shared: &TftpShared, peer: SocketAddr, code: u16, message: &str) {
    match UdpSocket::bind(SocketAddr::new(shared.bind_addr, 0)).await {
        Ok(socket) => {
            let _ = socket
                .send_to(&encode(&Packet::error(code, message)), peer)
                .await;
        }
        Err(error) => tracing::warn!("TFTP: socket per l'errore non aperto: {error}"),
    }
}

/// Serve il TFTP sulla porta `port` finché `cancel` non è cancellato. Con
/// `Err` il bind è fallito o l'ascolto è caduto: [`super::run`] riprova dopo
/// `TftpShared::retry`. Alla cancellazione chiude il socket e i
/// trasferimenti in corso.
pub async fn serve(state: AppState, port: u16, cancel: CancellationToken) -> std::io::Result<()> {
    let shared = state.tftp.clone();
    let socket = UdpSocket::bind(SocketAddr::new(shared.bind_addr, port)).await?;
    shared.set_status(ListenerStatus {
        listening: true,
        error: None,
        since: Some(DateTime::now()),
        port,
    });
    tracing::info!("TFTP in ascolto sulla porta {port}");
    let per_ip = PerIp::default();
    let mut buf = [0u8; 1024];
    loop {
        let (len, from) = tokio::select! {
            () = cancel.cancelled() => return Ok(()),
            received = socket.recv_from(&mut buf) => match received {
                Ok(received) => received,
                Err(error) if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionRefused
                ) => continue,
                Err(error) => return Err(error),
            },
        };
        let ip = canonical_ip(from.ip());
        // 1. Non fidato: nessuna risposta e nessuno stato.
        if !is_trusted(&state, ip) {
            shared.refused_untrusted.fetch_add(1, Ordering::Relaxed);
            tracing::debug!("TFTP: datagramma da {ip} fuori dalla zona fidata, ignorato");
            continue;
        }
        // 2. Troppo lungo, malformato o non è una richiesta.
        if len > MAX_REQUEST {
            continue;
        }
        let Ok(packet) = parse(&buf[..len]) else {
            continue;
        };
        let (name, mode, options) = match packet {
            Packet::Rrq {
                name,
                mode,
                options,
            } => (name, mode, options),
            // 3. Scrittura: mai.
            Packet::Wrq { .. } => {
                reject(&shared, from, ERR_ACCESS, "Access violation").await;
                continue;
            }
            _ => continue,
        };
        // 4. Tetti dei trasferimenti.
        let permit = shared.transfers.clone().try_acquire_owned().ok();
        let slot = per_ip.take(ip);
        let (Some(permit), Some(slot)) = (permit, slot) else {
            reject(&shared, from, ERR_UNDEFINED, "Server busy, retry").await;
            continue;
        };
        // 5. Parte il trasferimento.
        let request = Request {
            peer: from,
            name,
            mode,
            options,
        };
        let state = state.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            let _held = (permit, slot);
            tokio::select! {
                () = cancel.cancelled() => {}
                finished = tokio::time::timeout(MAX_DURATION, handle(&state, request)) => {
                    if finished.is_err() {
                        tracing::debug!("TFTP: trasferimento oltre la durata massima, chiuso");
                    }
                }
            }
        });
    }
}

struct Request {
    peer: SocketAddr,
    name: String,
    mode: String,
    options: Options,
}

/// Dati da mandare: in memoria o dal disco.
enum Source {
    Memory { bytes: Vec<u8>, pos: usize },
    File(tokio::fs::File),
}

impl Source {
    /// Fino a `size` byte; meno solo alla fine.
    async fn read_block(&mut self, size: usize) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Memory { bytes, pos } => {
                let end = (*pos + size).min(bytes.len());
                let block = bytes[*pos..end].to_vec();
                *pos = end;
                Ok(block)
            }
            Self::File(file) => {
                let mut block = Vec::with_capacity(size);
                file.take(size as u64).read_to_end(&mut block).await?;
                Ok(block)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// ACK dell'ultimo blocco ricevuto.
    Completed,
    Abandoned,
}

/// Un trasferimento dall'RRQ alla fine.
async fn handle(state: &AppState, request: Request) {
    let Request {
        peer,
        name,
        mode,
        options,
    } = request;
    let socket = match UdpSocket::bind(SocketAddr::new(state.tftp.bind_addr, 0)).await {
        Ok(socket) => socket,
        Err(error) => {
            tracing::error!("TFTP: socket del trasferimento non aperto: {error}");
            return;
        }
    };
    let fail = |code: u16, message: &'static str| {
        let socket = &socket;
        async move {
            let _ = socket
                .send_to(&encode(&Packet::error(code, message)), peer)
                .await;
        }
    };
    if let Err(packet) = check_mode(&mode) {
        let _ = socket.send_to(&encode(&packet), peer).await;
        return;
    }
    let Some((token, file)) = split_tftp_name(&name) else {
        tracing::debug!("TFTP: nome di forma non valida da {}", peer.ip());
        fail(ERR_NOT_FOUND, "File not found").await;
        return;
    };
    let file: Cow<str> = file;
    let masked = masked_name(&file);
    let ip = canonical_ip(peer.ip());
    let asked = Asked {
        ip,
        // Il filtro d'ingresso ha già lasciato passare solo IP fidati.
        trusted: true,
        channel: Channel::Tftp,
        token,
        file: &file,
        user_agent: "",
    };
    let (outcome, fetch) = match decide(state, &asked).await {
        Decision::Serve(generated, fetch) => {
            if generated.body.len() > MAX_MEMORY_FILE {
                tracing::error!("TFTP {masked}: file oltre 1 MiB, non servito");
                fail(ERR_UNDEFINED, "Server error").await;
                return;
            }
            let len = generated.body.len() as u64;
            let source = Source::Memory {
                bytes: generated.body,
                pos: 0,
            };
            (
                send_file(state, &socket, peer, source, len, &options, &masked).await,
                fetch,
            )
        }
        Decision::Firmware(firmware) => (
            send_firmware(state, &socket, &asked, peer, firmware, &options, &masked).await,
            None,
        ),
        Decision::Refuse(refusal) => {
            apply_refusal(state, &asked, refusal).await;
            fail(ERR_NOT_FOUND, "File not found").await;
            tracing::debug!("TFTP {masked} da {ip}: file non trovato");
            return;
        }
        Decision::SecureRefused { db, mac } => {
            record_secure_refused(&db, &mac, &asked).await;
            tracing::warn!(
                "TFTP: configurazione cifrata del telefono {} (tenant {}) rifiutata su canale in chiaro, richiesta da {ip}",
                mac.display(),
                db.name()
            );
            fail(ERR_ACCESS, "Access violation").await;
            return;
        }
        Decision::Busy => {
            fail(ERR_UNDEFINED, "Server busy, retry").await;
            return;
        }
        // La directory non passa mai dal TFTP (`decide` la rifiuta prima):
        // per sicurezza, come un file che non c'è.
        Decision::Directory(_) | Decision::Throttled(_) => {
            fail(ERR_NOT_FOUND, "File not found").await;
            return;
        }
        Decision::Failed => {
            fail(ERR_UNDEFINED, "Server error").await;
            return;
        }
    };
    match outcome {
        Outcome::Completed => {
            tracing::debug!("TFTP {masked} da {ip}: trasferimento completato");
            if let Some(fetch) = fetch {
                record_served(&fetch, &masked).await;
            }
        }
        Outcome::Abandoned => tracing::debug!("TFTP {masked} da {ip}: trasferimento interrotto"),
    }
}

/// Firmware in streaming dal disco, con il permesso condiviso con l'HTTP
/// tenuto fino alla fine.
async fn send_firmware(
    state: &AppState,
    socket: &UdpSocket,
    asked: &Asked<'_>,
    peer: SocketAddr,
    firmware: FirmwareFile,
    options: &Options,
    masked: &str,
) -> Outcome {
    let FirmwareFile { entry, path } = firmware;
    let busy = async {
        let _ = socket
            .send_to(
                &encode(&Packet::error(ERR_UNDEFINED, "Server busy, retry")),
                peer,
            )
            .await;
        Outcome::Abandoned
    };
    let Ok(permit): Result<OwnedSemaphorePermit, _> =
        state.provisioning.downloads.clone().try_acquire_owned()
    else {
        return busy.await;
    };
    let opened = match tokio::fs::File::open(&path).await {
        Ok(file) => file.metadata().await.map(|meta| (file, meta.len())),
        Err(error) => Err(error),
    };
    let (file, len) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            drop(permit);
            tracing::error!(
                "firmware {} {} (sha256:{}): file non leggibile nella libreria: {error}",
                format!("{:?}", entry.vendor).to_lowercase(),
                entry.version,
                entry.short_id
            );
            apply_refusal(state, asked, Refusal::not_found()).await;
            let _ = socket
                .send_to(
                    &encode(&Packet::error(ERR_NOT_FOUND, "File not found")),
                    peer,
                )
                .await;
            return Outcome::Abandoned;
        }
    };
    tracing::info!(
        "firmware {} {} scaricato da {} via TFTP",
        format!("{:?}", entry.vendor).to_lowercase(),
        entry.version,
        asked.ip
    );
    let outcome = send_file(
        state,
        socket,
        peer,
        Source::File(file),
        len,
        options,
        masked,
    )
    .await;
    drop(permit);
    outcome
}

/// Manda `source` (`len` byte) al `peer`: OACK solo se il RRQ ha opzioni
/// riconosciute, poi i blocchi con ritrasmissioni (spec §8.4).
async fn send_file(
    state: &AppState,
    socket: &UdpSocket,
    peer: SocketAddr,
    mut source: Source,
    len: u64,
    options: &Options,
    masked: &str,
) -> Outcome {
    let (negotiated, oack) = negotiate(options, len);
    let mut sender = Sender::new(negotiated.blksize);
    let mut last: Vec<u8>;
    match sender.begin(oack.is_some()) {
        Action::SendNext { block } => {
            match next_block(&mut source, &mut sender, block, negotiated.blksize, masked).await {
                Some(bytes) => last = bytes,
                None => return Outcome::Abandoned,
            }
        }
        _ => last = oack.as_ref().map(encode).unwrap_or_default(),
    }
    if socket.send_to(&last, peer).await.is_err() {
        return Outcome::Abandoned;
    }
    let mut deadline = Instant::now() + negotiated.timeout;
    let mut buf = [0u8; 1024];
    loop {
        let event = match tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
            Err(_) => Event::Timeout,
            Ok(Err(error)) => {
                tracing::debug!("TFTP {masked}: lettura dal socket del trasferimento: {error}");
                return Outcome::Abandoned;
            }
            Ok(Ok((n, from))) => {
                if from != peer {
                    // TID sbagliato: ERROR 5 solo a un mittente fidato; da un
                    // IP non fidato nessuna risposta (spec §8.2).
                    if is_trusted(state, canonical_ip(from.ip())) {
                        let _ = socket
                            .send_to(
                                &encode(&Packet::error(ERR_UNKNOWN_TID, "Unknown transfer ID")),
                                from,
                            )
                            .await;
                    } else {
                        state.tftp.refused_untrusted.fetch_add(1, Ordering::Relaxed);
                    }
                    continue;
                }
                match parse(&buf[..n]) {
                    Ok(Packet::Ack { block }) => Event::Ack(block),
                    Ok(Packet::Error { .. }) => return Outcome::Abandoned,
                    _ => continue,
                }
            }
        };
        match sender.on_event(event) {
            Action::SendNext { block } => {
                let Some(bytes) =
                    next_block(&mut source, &mut sender, block, negotiated.blksize, masked).await
                else {
                    return Outcome::Abandoned;
                };
                last = bytes;
                if socket.send_to(&last, peer).await.is_err() {
                    return Outcome::Abandoned;
                }
                deadline = Instant::now() + negotiated.timeout;
            }
            Action::Resend => {
                if socket.send_to(&last, peer).await.is_err() {
                    return Outcome::Abandoned;
                }
                deadline = Instant::now() + negotiated.timeout;
            }
            Action::Wait => {}
            Action::Finished => return Outcome::Completed,
            Action::GiveUp => return Outcome::Abandoned,
        }
    }
}

/// Legge il blocco `block` e lo codifica; un errore di lettura chiude il
/// trasferimento (`None`).
async fn next_block(
    source: &mut Source,
    sender: &mut Sender,
    block: u16,
    blksize: usize,
    masked: &str,
) -> Option<Vec<u8>> {
    match source.read_block(blksize).await {
        Ok(bytes) => {
            sender.sent(block, bytes.len());
            Some(encode(&Packet::Data { block, bytes }))
        }
        Err(error) => {
            tracing::error!("TFTP {masked}: lettura del file non riuscita: {error}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_name_hides_the_token_and_bad_names() {
        assert_eq!(masked_name("805ec0aa1601.cfg"), "***/805ec0aa1601.cfg");
        assert_eq!(masked_name("a\nb"), "***/<nome non valido>");
    }

    #[test]
    fn per_ip_limit_releases_on_drop() {
        let map = PerIp::default();
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        let slots: Vec<_> = (0..MAX_PER_IP).map(|_| map.take(ip).unwrap()).collect();
        assert!(map.take(ip).is_none());
        assert!(map.take("192.0.2.2".parse().unwrap()).is_some());
        drop(slots);
        assert!(map.take(ip).is_some());
    }
}
