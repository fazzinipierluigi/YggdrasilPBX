//! Pacchetti TFTP (RFC 1350, 2347-2349) e macchina a stati del mittente
//! (spec §8.3 e §8.4). Tutto puro: nessun socket, nessun orologio; il
//! trasferimento vero sta in [`super::server`].

use std::time::Duration;

/// Codici di ERROR usati dal server.
pub const ERR_UNDEFINED: u16 = 0;
pub const ERR_NOT_FOUND: u16 = 1;
pub const ERR_ACCESS: u16 = 2;
pub const ERR_UNKNOWN_TID: u16 = 5;

/// Massimo di un datagramma di richiesta (RFC 1350 §5: 2+2+...).
pub const MAX_REQUEST: usize = 512;
/// Blocco predefinito.
pub const DEFAULT_BLKSIZE: usize = 512;
/// Tetto della risposta a `blksize` (spec §8.3: sta in un MTU Ethernet).
pub const MAX_BLKSIZE: usize = 1428;
/// Estremi di `blksize` accettati (RFC 2348).
pub const MIN_REQUEST_BLKSIZE: usize = 8;
pub const MAX_REQUEST_BLKSIZE: usize = 65_464;
/// Attesa predefinita fra due ritrasmissioni.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);
/// Ritrasmissioni al massimo prima di abbandonare.
pub const MAX_RETRIES: u32 = 5;

/// Coppie nome-valore delle opzioni (nomi in minuscolo).
pub type Options = Vec<(String, String)>;

/// Un datagramma TFTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Packet {
    Rrq {
        name: String,
        mode: String,
        options: Options,
    },
    Wrq {
        name: String,
        mode: String,
        options: Options,
    },
    Data {
        block: u16,
        bytes: Vec<u8>,
    },
    Ack {
        block: u16,
    },
    Error {
        code: u16,
        message: String,
    },
    Oack {
        options: Options,
    },
}

impl Packet {
    pub fn error(code: u16, message: &str) -> Self {
        Self::Error {
            code,
            message: message.to_string(),
        }
    }
}

/// Datagramma da scartare in silenzio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoError {
    /// Più corto del minimo o oltre il tetto del suo tipo.
    Length,
    /// Opcode che non esiste.
    Opcode,
    /// Campi mancanti, senza NUL finale, vuoti o non UTF-8.
    Malformed,
}

impl std::fmt::Display for ProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Length => "lunghezza non valida",
            Self::Opcode => "opcode sconosciuto",
            Self::Malformed => "pacchetto malformato",
        })
    }
}

impl std::error::Error for ProtoError {}

fn text(bytes: &[u8]) -> Result<&str, ProtoError> {
    std::str::from_utf8(bytes).map_err(|_| ProtoError::Malformed)
}

/// Campi separati da NUL, l'ultimo terminato da NUL.
fn fields(rest: &[u8]) -> Result<Vec<&str>, ProtoError> {
    let (last, body) = rest.split_last().ok_or(ProtoError::Malformed)?;
    if *last != 0 {
        return Err(ProtoError::Malformed);
    }
    body.split(|b| *b == 0).map(text).collect()
}

fn pairs(fields: &[&str]) -> Result<Options, ProtoError> {
    if !fields.len().is_multiple_of(2) {
        return Err(ProtoError::Malformed);
    }
    Ok(fields
        .chunks(2)
        .map(|pair| (pair[0].to_ascii_lowercase(), pair[1].to_string()))
        .collect())
}

/// Legge un datagramma. Le richieste e i pacchetti di controllo oltre
/// [`MAX_REQUEST`] byte sono rifiutati; i DATA arrivano fino al blocco
/// massimo.
pub fn parse(data: &[u8]) -> Result<Packet, ProtoError> {
    if data.len() < 4 {
        return Err(ProtoError::Length);
    }
    let opcode = u16::from_be_bytes([data[0], data[1]]);
    let rest = &data[2..];
    if opcode != 3 && data.len() > MAX_REQUEST {
        return Err(ProtoError::Length);
    }
    match opcode {
        1 | 2 => {
            let fields = fields(rest)?;
            if fields.len() < 2 || fields[0].is_empty() {
                return Err(ProtoError::Malformed);
            }
            let name = fields[0].to_string();
            let mode = fields[1].to_ascii_lowercase();
            let options = pairs(&fields[2..])?;
            Ok(if opcode == 1 {
                Packet::Rrq {
                    name,
                    mode,
                    options,
                }
            } else {
                Packet::Wrq {
                    name,
                    mode,
                    options,
                }
            })
        }
        3 => {
            if data.len() > 4 + MAX_REQUEST_BLKSIZE {
                return Err(ProtoError::Length);
            }
            Ok(Packet::Data {
                block: u16::from_be_bytes([data[2], data[3]]),
                bytes: data[4..].to_vec(),
            })
        }
        4 => {
            if data.len() != 4 {
                return Err(ProtoError::Length);
            }
            Ok(Packet::Ack {
                block: u16::from_be_bytes([data[2], data[3]]),
            })
        }
        5 => {
            let code = u16::from_be_bytes([data[2], data[3]]);
            let message = &data[4..];
            let message = message.strip_suffix(&[0]).unwrap_or(message);
            Ok(Packet::Error {
                code,
                message: String::from_utf8_lossy(message).into_owned(),
            })
        }
        6 => Ok(Packet::Oack {
            options: pairs(&fields(rest)?)?,
        }),
        _ => Err(ProtoError::Opcode),
    }
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(text.as_bytes());
    out.push(0);
}

fn put_request(out: &mut Vec<u8>, name: &str, mode: &str, options: &Options) {
    put_text(out, name);
    put_text(out, mode);
    for (key, value) in options {
        put_text(out, key);
        put_text(out, value);
    }
}

/// Scrive un pacchetto.
pub fn encode(packet: &Packet) -> Vec<u8> {
    let mut out = Vec::new();
    match packet {
        Packet::Rrq {
            name,
            mode,
            options,
        } => {
            out.extend_from_slice(&1u16.to_be_bytes());
            put_request(&mut out, name, mode, options);
        }
        Packet::Wrq {
            name,
            mode,
            options,
        } => {
            out.extend_from_slice(&2u16.to_be_bytes());
            put_request(&mut out, name, mode, options);
        }
        Packet::Data { block, bytes } => {
            out.extend_from_slice(&3u16.to_be_bytes());
            out.extend_from_slice(&block.to_be_bytes());
            out.extend_from_slice(bytes);
        }
        Packet::Ack { block } => {
            out.extend_from_slice(&4u16.to_be_bytes());
            out.extend_from_slice(&block.to_be_bytes());
        }
        Packet::Error { code, message } => {
            out.extend_from_slice(&5u16.to_be_bytes());
            out.extend_from_slice(&code.to_be_bytes());
            put_text(&mut out, message);
        }
        Packet::Oack { options } => {
            out.extend_from_slice(&6u16.to_be_bytes());
            for (key, value) in options {
                put_text(&mut out, key);
                put_text(&mut out, value);
            }
        }
    }
    out
}

/// `octet` e `netascii` (servito come `octet`, senza conversione: lo chiede
/// `tftp-hpa` di default); ogni altro modo è un ERROR 0.
pub fn check_mode(mode: &str) -> Result<(), Packet> {
    if mode.eq_ignore_ascii_case("octet") || mode.eq_ignore_ascii_case("netascii") {
        Ok(())
    } else {
        Err(Packet::error(ERR_UNDEFINED, "Unsupported mode"))
    }
}

/// Parametri del trasferimento dopo la negoziazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Negotiated {
    pub blksize: usize,
    /// Dimensione annunciata (solo se il client ha chiesto `tsize`).
    pub tsize: Option<u64>,
    pub timeout: Duration,
}

/// Negozia le opzioni di un RRQ (spec §8.3): l'OACK esiste solo se c'è
/// almeno un'opzione riconosciuta e valida, e contiene solo quelle, nell'ordine
/// ricevuto. `blksize` 8-65464 risponde `min(x, 1428)`; `tsize` risponde con
/// la dimensione del file; `timeout` 1-10 s; ogni altra opzione cade.
pub fn negotiate(options: &Options, file_len: u64) -> (Negotiated, Option<Packet>) {
    let mut negotiated = Negotiated {
        blksize: DEFAULT_BLKSIZE,
        tsize: None,
        timeout: DEFAULT_TIMEOUT,
    };
    let mut reply = Options::new();
    for (key, value) in options {
        if reply.iter().any(|(seen, _)| seen == key) {
            continue;
        }
        match key.as_str() {
            "blksize" => {
                if let Ok(asked) = value.parse::<usize>()
                    && (MIN_REQUEST_BLKSIZE..=MAX_REQUEST_BLKSIZE).contains(&asked)
                {
                    negotiated.blksize = asked.min(MAX_BLKSIZE);
                    reply.push((key.clone(), negotiated.blksize.to_string()));
                }
            }
            "tsize" => {
                negotiated.tsize = Some(file_len);
                reply.push((key.clone(), file_len.to_string()));
            }
            "timeout" => {
                if let Ok(seconds) = value.parse::<u64>()
                    && (1..=10).contains(&seconds)
                {
                    negotiated.timeout = Duration::from_secs(seconds);
                    reply.push((key.clone(), seconds.to_string()));
                }
            }
            _ => {}
        }
    }
    let oack = (!reply.is_empty()).then_some(Packet::Oack { options: reply });
    (negotiated, oack)
}

/// Evento che muove il mittente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Ack(u16),
    /// Il tempo di attesa è scaduto senza ACK.
    Timeout,
}

/// Che cosa deve fare chi guida il mittente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Leggere il blocco successivo e mandarlo (poi [`Sender::sent`]).
    SendNext { block: u16 },
    /// Rimandare l'ultimo pacchetto.
    Resend,
    /// Niente: ACK vecchio o duplicato.
    Wait,
    /// Ricevuto l'ACK dell'ultimo blocco.
    Finished,
    /// Troppe ritrasmissioni: abbandono silenzioso.
    GiveUp,
}

/// Macchina a stati del mittente di un RRQ: tiene il blocco in attesa di ACK,
/// i tentativi e se l'ultimo blocco (più corto di `blksize`, anche vuoto) è
/// già partito. Il numero di blocco è a 16 bit con rollover a 0 dopo 65535.
#[derive(Debug, Clone)]
pub struct Sender {
    blksize: usize,
    /// Blocco in attesa di ACK (0 = l'OACK).
    pending: u16,
    /// Lunghezza dell'ultimo DATA mandato; `None` finché c'è solo l'OACK.
    last_len: Option<usize>,
    retries: u32,
}

impl Sender {
    /// Mittente nuovo; il blocco 0 in attesa è l'OACK, se c'è.
    pub fn new(blksize: usize) -> Self {
        Self {
            blksize,
            pending: 0,
            last_len: None,
            retries: 0,
        }
    }

    /// Prima azione: senza OACK parte il blocco 1.
    pub fn begin(&self, oack: bool) -> Action {
        if oack {
            Action::Wait
        } else {
            Action::SendNext { block: 1 }
        }
    }

    /// Chi guida ha mandato il DATA `block` di `len` byte.
    pub fn sent(&mut self, block: u16, len: usize) {
        self.pending = block;
        self.last_len = Some(len);
        self.retries = 0;
    }

    pub fn on_event(&mut self, event: Event) -> Action {
        match event {
            Event::Ack(block) if block == self.pending => {
                self.retries = 0;
                match self.last_len {
                    Some(len) if len < self.blksize => Action::Finished,
                    _ => Action::SendNext {
                        block: self.pending.wrapping_add(1),
                    },
                }
            }
            // ACK duplicato o in ritardo: nessuna ritrasmissione.
            Event::Ack(_) => Action::Wait,
            Event::Timeout => {
                self.retries += 1;
                if self.retries > MAX_RETRIES {
                    Action::GiveUp
                } else {
                    Action::Resend
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(pairs: &[(&str, &str)]) -> Options {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn parse_and_encode_round_trip() {
        let packets = [
            Packet::Rrq {
                name: "tok/805ec0aa1601.cfg".into(),
                mode: "octet".into(),
                options: Vec::new(),
            },
            Packet::Wrq {
                name: "x".into(),
                mode: "octet".into(),
                options: Vec::new(),
            },
            Packet::Data {
                block: 7,
                bytes: vec![1, 2, 3],
            },
            Packet::Data {
                block: 65535,
                bytes: Vec::new(),
            },
            Packet::Ack { block: 0 },
            Packet::error(ERR_NOT_FOUND, "File not found"),
            Packet::Oack {
                options: opts(&[("blksize", "1428"), ("tsize", "10")]),
            },
        ];
        for packet in packets {
            assert_eq!(parse(&encode(&packet)).unwrap(), packet);
        }
    }

    #[test]
    fn rrq_with_options() {
        let mut raw = vec![0, 1];
        raw.extend_from_slice(b"tok/a.cfg\0OCTET\0TSize\x000\0blksize\x001024\0");
        let Packet::Rrq {
            name,
            mode,
            options,
        } = parse(&raw).unwrap()
        else {
            panic!("atteso RRQ");
        };
        assert_eq!(name, "tok/a.cfg");
        assert_eq!(mode, "octet");
        assert_eq!(options, opts(&[("tsize", "0"), ("blksize", "1024")]));
    }

    #[test]
    fn oversized_or_malformed_is_rejected() {
        assert_eq!(parse(&[]), Err(ProtoError::Length));
        assert_eq!(parse(&[0, 1]), Err(ProtoError::Length));
        assert_eq!(parse(&[0, 9, 0, 0]), Err(ProtoError::Opcode));
        // Senza NUL finale, senza modo, con opzione senza valore, nome vuoto.
        assert_eq!(parse(b"\0\x01a\0octet"), Err(ProtoError::Malformed));
        assert_eq!(
            parse(b"\0\x01a\0\0"),
            Ok(Packet::Rrq {
                name: "a".into(),
                mode: String::new(),
                options: Vec::new()
            })
        );
        assert_eq!(parse(b"\0\x01a\0"), Err(ProtoError::Malformed));
        assert_eq!(parse(b"\0\x01a\0octet\0x\0"), Err(ProtoError::Malformed));
        assert_eq!(parse(b"\0\x01\0octet\0"), Err(ProtoError::Malformed));
        assert_eq!(parse(b"\0\x01\xff\0octet\0"), Err(ProtoError::Malformed));
        let mut long = vec![0, 1];
        long.extend(std::iter::repeat_n(b'a', 600));
        long.extend_from_slice(b"\0octet\0");
        assert_eq!(parse(&long), Err(ProtoError::Length));
        assert_eq!(parse(&[0, 4, 0, 1, 9]), Err(ProtoError::Length));
    }

    #[test]
    fn oack_only_echoes_received_options() {
        // Nessuna opzione (tftp-hpa): nessun OACK.
        let (neg, oack) = negotiate(&Vec::new(), 100);
        assert_eq!(oack, None);
        assert_eq!(neg.blksize, 512);
        assert_eq!(neg.timeout, DEFAULT_TIMEOUT);
        // Solo tsize=0 (busybox): OACK con la dimensione e nient'altro.
        let (neg, oack) = negotiate(&opts(&[("tsize", "0")]), 1234);
        assert_eq!(neg.tsize, Some(1234));
        assert_eq!(neg.blksize, 512);
        assert_eq!(
            oack,
            Some(Packet::Oack {
                options: opts(&[("tsize", "1234")])
            })
        );
        // Opzione sconosciuta tolta; windowsize ignorata.
        let (_, oack) = negotiate(&opts(&[("windowsize", "8"), ("foo", "1")]), 5);
        assert_eq!(oack, None);
        let (_, oack) = negotiate(&opts(&[("foo", "1"), ("timeout", "3")]), 5);
        assert_eq!(
            oack,
            Some(Packet::Oack {
                options: opts(&[("timeout", "3")])
            })
        );
        // Curl: le tre opzioni.
        let (neg, oack) = negotiate(
            &opts(&[("tsize", "0"), ("blksize", "512"), ("timeout", "6")]),
            9,
        );
        assert_eq!(neg.timeout, Duration::from_secs(6));
        assert_eq!(
            oack,
            Some(Packet::Oack {
                options: opts(&[("tsize", "9"), ("blksize", "512"), ("timeout", "6")])
            })
        );
        // Fuori intervallo: tolta.
        let (neg, oack) = negotiate(&opts(&[("timeout", "0"), ("blksize", "4")]), 9);
        assert_eq!(oack, None);
        assert_eq!((neg.blksize, neg.timeout), (512, DEFAULT_TIMEOUT));
    }

    #[test]
    fn negotiate_clamps_blksize() {
        let (neg, oack) = negotiate(&opts(&[("blksize", "65464")]), 0);
        assert_eq!(neg.blksize, 1428);
        assert_eq!(
            oack,
            Some(Packet::Oack {
                options: opts(&[("blksize", "1428")])
            })
        );
        assert_eq!(negotiate(&opts(&[("blksize", "8")]), 0).0.blksize, 8);
        assert_eq!(negotiate(&opts(&[("blksize", "1024")]), 0).0.blksize, 1024);
        assert_eq!(negotiate(&opts(&[("blksize", "65465")]), 0).1, None);
        assert_eq!(negotiate(&opts(&[("blksize", "7")]), 0).1, None);
        assert_eq!(negotiate(&opts(&[("blksize", "abc")]), 0).1, None);
    }

    #[test]
    fn netascii_is_octet() {
        assert!(check_mode("netascii").is_ok());
        assert!(check_mode("NetASCII").is_ok());
        assert!(check_mode("octet").is_ok());
    }

    #[test]
    fn unsupported_mode_is_error_0() {
        assert_eq!(
            check_mode("mail"),
            Err(Packet::error(ERR_UNDEFINED, "Unsupported mode"))
        );
    }

    /// Manda i blocchi di `lens` byte e restituisce i numeri di blocco
    /// partiti.
    fn drive(sender: &mut Sender, lens: &[usize]) -> Vec<u16> {
        let mut sent = Vec::new();
        let mut action = sender.begin(false);
        let mut lens = lens.iter();
        while let Action::SendNext { block } = action {
            let len = *lens.next().unwrap();
            sender.sent(block, len);
            sent.push(block);
            action = sender.on_event(Event::Ack(block));
        }
        assert_eq!(action, Action::Finished);
        sent
    }

    #[test]
    fn sender_rollover_after_65535() {
        let mut sender = Sender::new(512);
        let mut lens = vec![512; 65_536];
        lens.push(10);
        let sent = drive(&mut sender, &lens);
        assert_eq!(sent.len(), 65_537);
        assert_eq!(sent[65_534], 65_535);
        assert_eq!(sent[65_535], 0);
        assert_eq!(sent[65_536], 1);
    }

    #[test]
    fn duplicate_ack_does_not_retransmit() {
        let mut sender = Sender::new(512);
        assert_eq!(sender.begin(false), Action::SendNext { block: 1 });
        sender.sent(1, 512);
        assert_eq!(
            sender.on_event(Event::Ack(1)),
            Action::SendNext { block: 2 }
        );
        sender.sent(2, 512);
        // ACK 1 duplicato: niente.
        assert_eq!(sender.on_event(Event::Ack(1)), Action::Wait);
        assert_eq!(sender.on_event(Event::Ack(1)), Action::Wait);
        assert_eq!(sender.on_event(Event::Ack(9)), Action::Wait);
        assert_eq!(
            sender.on_event(Event::Ack(2)),
            Action::SendNext { block: 3 }
        );
    }

    #[test]
    fn oack_waits_for_ack_0() {
        let mut sender = Sender::new(512);
        assert_eq!(sender.begin(true), Action::Wait);
        assert_eq!(sender.on_event(Event::Ack(1)), Action::Wait);
        assert_eq!(
            sender.on_event(Event::Ack(0)),
            Action::SendNext { block: 1 }
        );
    }

    #[test]
    fn retries_then_gives_up() {
        let mut sender = Sender::new(512);
        sender.sent(1, 512);
        for _ in 0..MAX_RETRIES {
            assert_eq!(sender.on_event(Event::Timeout), Action::Resend);
        }
        assert_eq!(sender.on_event(Event::Timeout), Action::GiveUp);
        // Un ACK azzera i tentativi.
        let mut sender = Sender::new(512);
        sender.sent(1, 512);
        for _ in 0..MAX_RETRIES {
            sender.on_event(Event::Timeout);
        }
        sender.on_event(Event::Ack(1));
        sender.sent(2, 512);
        assert_eq!(sender.on_event(Event::Timeout), Action::Resend);
    }

    #[test]
    fn last_block_empty_on_exact_multiple_and_empty_file() {
        // 1024 byte a 512: due blocchi pieni e uno vuoto.
        let mut sender = Sender::new(512);
        assert_eq!(drive(&mut sender, &[512, 512, 0]), vec![1, 2, 3]);
        // File vuoto: un solo blocco vuoto.
        let mut sender = Sender::new(512);
        assert_eq!(drive(&mut sender, &[0]), vec![1]);
        // Blocco finale corto.
        let mut sender = Sender::new(512);
        assert_eq!(drive(&mut sender, &[512, 3]), vec![1, 2]);
    }
}
