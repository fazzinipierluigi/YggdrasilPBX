//! Coppia certificato-chiave e sua validazione (spec §8.2).
//!
//! Una coppia si installa solo se i due file si leggono (al massimo 1 MiB
//! ciascuno) e sono PEM, il foglio è un X.509 valido, la chiave corrisponde
//! alla sua chiave pubblica, l'ora sta fra `not_before` e `not_after` e il
//! foglio ha almeno un SAN DNS o IP. I messaggi d'errore sono in italiano e
//! non portano mai il contenuto dei file.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use mongodb::bson::DateTime;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use x509_parser::extensions::GeneralName;
use yggdrasil_telephony::sip_tls::CertSource;

/// Dimensione massima di ciascuno dei due file sorgente.
pub const MAX_PEM_BYTES: usize = 1024 * 1024;

/// PEM letti dalla sorgente. Mai la chiave nei log.
pub struct SipTlsPair {
    pub cert_pem: String,
    pub key_pem: String,
}

impl std::fmt::Debug for SipTlsPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SipTlsPair")
            .field("cert_pem", &format!("<{} byte>", self.cert_pem.len()))
            .field("key_pem", &"********")
            .finish()
    }
}

/// Dati del foglio, letti dalla validazione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveCertInfo {
    pub fingerprint: String,
    pub short: String,
    pub subject: String,
    pub issuer: String,
    pub sans: Vec<String>,
    pub not_before: DateTime,
    pub not_after: DateTime,
}

/// Coppia rifiutata, con un messaggio italiano senza contenuto dei file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PairError(pub String);

impl PairError {
    fn new(message: impl Into<String>) -> Self {
        PairError(message.into())
    }
}

/// Motivo di un errore di lettura, senza percorsi né contenuti.
fn io_reason(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => "non esiste",
        std::io::ErrorKind::PermissionDenied => "permesso negato",
        _ => "errore di lettura",
    }
}

/// Legge un file sorgente: al massimo [`MAX_PEM_BYTES`], testo UTF-8.
fn read_limited(path: &Path, what: &str) -> Result<String, PairError> {
    let unreadable = |error: std::io::Error| {
        PairError(format!(
            "Il file {what} non si legge ({})",
            io_reason(&error)
        ))
    };
    let file = std::fs::File::open(path).map_err(unreadable)?;
    let mut bytes = Vec::new();
    file.take(MAX_PEM_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() > MAX_PEM_BYTES {
        return Err(PairError(format!("Il file {what} supera 1 MiB")));
    }
    String::from_utf8(bytes).map_err(|_| PairError(format!("Il file {what} non è un PEM")))
}

/// Legge la coppia dai due file sorgente.
pub fn read_pair(cert: &Path, key: &Path) -> Result<SipTlsPair, PairError> {
    Ok(SipTlsPair {
        cert_pem: read_limited(cert, "del certificato")?,
        key_pem: read_limited(key, "della chiave")?,
    })
}

/// Data leggibile per i messaggi (`2026-12-05 20:42 UTC`).
pub fn display_date(at: DateTime) -> String {
    jiff::Timestamp::from_millisecond(at.timestamp_millis())
        .map(|ts| ts.strftime("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|_| "data non valida".to_string())
}

/// SHA-256 del DER, esadecimale minuscolo.
fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn ip_from_bytes(bytes: &[u8]) -> Option<IpAddr> {
    if let Ok(v4) = <[u8; 4]>::try_from(bytes) {
        return Some(IpAddr::V4(Ipv4Addr::from(v4)));
    }
    <[u8; 16]>::try_from(bytes)
        .ok()
        .map(|v6| IpAddr::V6(Ipv6Addr::from(v6)))
}

/// Valida la coppia all'istante `now` (spec §8.2).
pub fn validate(pair: &SipTlsPair, now: DateTime) -> Result<ActiveCertInfo, PairError> {
    if pair.cert_pem.len() > MAX_PEM_BYTES {
        return Err(PairError::new("Il file del certificato supera 1 MiB"));
    }
    if pair.key_pem.len() > MAX_PEM_BYTES {
        return Err(PairError::new("Il file della chiave supera 1 MiB"));
    }
    // 1. PEM: il foglio per primo, la catena dopo (facoltativa).
    let chain: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(pair.cert_pem.as_bytes())
            .collect::<Result<_, _>>()
            .map_err(|_| PairError::new("Il certificato non è un PEM valido"))?;
    let Some(leaf) = chain.first() else {
        return Err(PairError::new(
            "Nessun certificato PEM nel file del certificato",
        ));
    };
    let key = PrivateKeyDer::from_pem_slice(pair.key_pem.as_bytes()).map_err(|_| {
        PairError::new("La chiave non è un PEM valido (PKCS#8, RSA o EC senza password)")
    })?;

    // 2. Il foglio si legge.
    let (_, cert) = x509_parser::parse_x509_certificate(leaf.as_ref())
        .map_err(|_| PairError::new("Il certificato non è un X.509 valido"))?;

    // 3. La chiave è quella del foglio. `keys_match` rifiuta anche una
    //    chiave che non sa dare la sua chiave pubblica
    //    (`InconsistentKeys::Unknown`), che `CertifiedKey::from_der` da solo
    //    lascerebbe passare (prova del Task 1, V13).
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let signing = provider
        .key_provider
        .load_private_key(key)
        .map_err(|_| PairError::new("La chiave non è supportata (RSA, ECDSA o Ed25519)"))?;
    rustls::sign::CertifiedKey::new(chain.clone(), signing)
        .keys_match()
        .map_err(|_| PairError::new("La chiave non corrisponde al certificato"))?;

    // 4. Date.
    let validity = cert.validity();
    let not_before = DateTime::from_millis(validity.not_before.timestamp().saturating_mul(1000));
    let not_after = DateTime::from_millis(validity.not_after.timestamp().saturating_mul(1000));
    if now < not_before {
        return Err(PairError(format!(
            "Certificato non ancora valido: vale dal {}",
            display_date(not_before)
        )));
    }
    if now >= not_after {
        return Err(PairError(format!(
            "Certificato scaduto il {}",
            display_date(not_after)
        )));
    }

    // 5. Almeno un SAN DNS o IP: i telefoni non guardano il CN.
    let mut sans = Vec::new();
    if let Ok(Some(extension)) = cert.subject_alternative_name() {
        for name in &extension.value.general_names {
            match name {
                GeneralName::DNSName(dns) => sans.push((*dns).to_string()),
                GeneralName::IPAddress(bytes) => {
                    if let Some(ip) = ip_from_bytes(bytes) {
                        sans.push(ip.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    if sans.is_empty() {
        return Err(PairError::new(
            "Il certificato non ha nomi DNS o IP (SAN): i telefoni non guardano il CN",
        ));
    }

    let fingerprint = fingerprint(leaf.as_ref());
    let short = fingerprint[..16].to_string();
    Ok(ActiveCertInfo {
        short,
        fingerprint,
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        sans,
        not_before,
        not_after,
    })
}

/// Un SAN del certificato copre `host` (spec §10.3), unica regola per
/// l'avviso del telefono e per il controllo 16 di `check-security`: un nome con un SAN DNS
/// uguale o con il carattere jolly sull'etichetta più a sinistra
/// (`*.example.it` copre `sip.example.it`, non `example.it` né
/// `a.b.example.it`); un IP solo con un SAN IP uguale. I SAN possono avere
/// il prefisso `DNS:` o `IP:` (o `IP Address:`); senza prefisso un valore
/// che si legge come IP è un SAN IP. Maiuscole e il punto finale non
/// contano. Un host vuoto non è coperto.
pub fn cert_covers_host(sans: &[String], host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    let host_ip = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .ok();
    sans.iter().any(|san| {
        let (kind, value) = san_parts(san);
        let value_ip = value.parse::<std::net::IpAddr>().ok();
        match (host_ip, kind) {
            (Some(ip), SanKind::Ip | SanKind::Unknown) => value_ip == Some(ip),
            (Some(_), SanKind::Dns) => false,
            (None, SanKind::Ip) => false,
            (None, SanKind::Dns | SanKind::Unknown) => {
                value_ip.is_none() && dns_matches(&value, &host)
            }
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SanKind {
    Dns,
    Ip,
    Unknown,
}

/// Tipo e valore (minuscolo, senza punto finale) di un SAN.
fn san_parts(san: &str) -> (SanKind, String) {
    let san = san.trim();
    let lower = san.to_ascii_lowercase();
    let (kind, rest) = if let Some(rest) = lower.strip_prefix("dns:") {
        (SanKind::Dns, rest)
    } else if let Some(rest) = lower.strip_prefix("ip address:") {
        (SanKind::Ip, rest)
    } else if let Some(rest) = lower.strip_prefix("ip:") {
        (SanKind::Ip, rest)
    } else {
        (SanKind::Unknown, lower.as_str())
    };
    (kind, rest.trim().trim_end_matches('.').to_string())
}

fn dns_matches(pattern: &str, host: &str) -> bool {
    if pattern == host {
        return true;
    }
    match pattern.strip_prefix("*.") {
        Some(suffix) if !suffix.is_empty() => host
            .split_once('.')
            .is_some_and(|(label, rest)| !label.is_empty() && rest == suffix),
        _ => false,
    }
}

/// Origine della coppia installata, per `ActiveCert::source`.
pub fn cert_source(source: &super::SourcePaths) -> CertSource {
    match source {
        super::SourcePaths::Panel { .. } => CertSource::Panel,
        super::SourcePaths::Dedicated { .. } => CertSource::Dedicated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{CertificateParams, DnType, KeyPair};

    fn now() -> DateTime {
        DateTime::now()
    }

    /// Imposta la validità da mezzanotte UTC di `from_days` giorni da oggi a
    /// quella di `to_days`.
    fn set_validity(params: &mut CertificateParams, from_days: i64, to_days: i64) {
        let ymd = |days: i64| {
            let date = jiff::Timestamp::now()
                .checked_add(jiff::SignedDuration::from_hours(24 * days))
                .unwrap()
                .to_zoned(jiff::tz::TimeZone::UTC)
                .date();
            rcgen::date_time_ymd(
                i32::from(date.year()),
                u8::try_from(date.month()).unwrap(),
                u8::try_from(date.day()).unwrap(),
            )
        };
        params.not_before = ymd(from_days);
        params.not_after = ymd(to_days);
    }

    /// Coppia firmata da sé con i SAN dati.
    fn pair_with(sans: &[&str], from_days: i64, to_days: i64) -> SipTlsPair {
        let mut params =
            CertificateParams::new(sans.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        params
            .distinguished_name
            .push(DnType::CommonName, "pbx.example");
        set_validity(&mut params, from_days, to_days);
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        SipTlsPair {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        }
    }

    fn valid_pair() -> SipTlsPair {
        pair_with(&["pbx.example", "192.0.2.10"], -1, 90)
    }

    #[test]
    fn valid_pair_is_accepted() {
        let pair = valid_pair();
        let info = validate(&pair, now()).unwrap();
        assert_eq!(info.fingerprint.len(), 64);
        assert_eq!(info.short.len(), 16);
        assert!(info.fingerprint.starts_with(&info.short));
        assert!(
            info.fingerprint
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        );
        assert_eq!(info.sans, ["pbx.example", "192.0.2.10"]);
        assert!(info.subject.contains("pbx.example"), "{}", info.subject);
        assert!(info.not_before < now() && now() < info.not_after);
        // Stessa coppia, stessa impronta.
        assert_eq!(validate(&pair, now()).unwrap(), info);
    }

    #[test]
    fn bad_pairs_are_rejected() {
        let good = valid_pair();
        let other = valid_pair();
        let truncated = SipTlsPair {
            cert_pem: good.cert_pem[..good.cert_pem.len() / 2].to_string(),
            key_pem: good.key_pem.clone(),
        };
        let cases: Vec<(&str, SipTlsPair, &str)> = vec![
            (
                "chiave di un altro certificato",
                SipTlsPair {
                    cert_pem: good.cert_pem.clone(),
                    key_pem: other.key_pem.clone(),
                },
                "La chiave non corrisponde al certificato",
            ),
            (
                "scaduto",
                pair_with(&["pbx.example"], -30, -1),
                "Certificato scaduto il ",
            ),
            (
                "non ancora valido",
                pair_with(&["pbx.example"], 2, 30),
                "Certificato non ancora valido",
            ),
            ("senza SAN", pair_with(&[], -1, 30), "non ha nomi DNS o IP"),
            ("PEM troncato", truncated, "PEM"),
            (
                "oltre 1 MiB",
                SipTlsPair {
                    cert_pem: format!("{}{}", good.cert_pem, "x".repeat(MAX_PEM_BYTES)),
                    key_pem: good.key_pem.clone(),
                },
                "supera 1 MiB",
            ),
            (
                "chiave mancante",
                SipTlsPair {
                    cert_pem: good.cert_pem.clone(),
                    key_pem: String::new(),
                },
                "La chiave non è un PEM valido",
            ),
            (
                "certificato vuoto",
                SipTlsPair {
                    cert_pem: String::new(),
                    key_pem: good.key_pem.clone(),
                },
                "Nessun certificato PEM",
            ),
        ];
        // Un pezzo della chiave e del certificato: mai nei messaggi.
        let key_line = good.key_pem.lines().nth(1).unwrap().to_string();
        let cert_line = good.cert_pem.lines().nth(1).unwrap().to_string();
        for (name, pair, expected) in cases {
            let error = validate(&pair, now()).expect_err(name);
            assert!(error.0.contains(expected), "{name}: {}", error.0);
            for secret in [key_line.as_str(), cert_line.as_str(), "PRIVATE", "BEGIN"] {
                assert!(!error.0.contains(secret), "{name}: {}", error.0);
            }
        }
    }

    #[test]
    fn read_pair_limits_and_messages() {
        let dir = tempfile::tempdir().unwrap();
        let good = valid_pair();
        let cert = dir.path().join("c.pem");
        let key = dir.path().join("k.pem");
        std::fs::write(&cert, &good.cert_pem).unwrap();
        std::fs::write(&key, &good.key_pem).unwrap();
        let read = read_pair(&cert, &key).unwrap();
        assert_eq!(read.cert_pem, good.cert_pem);
        let missing = read_pair(&dir.path().join("nessuno"), &key).unwrap_err();
        assert_eq!(
            missing.0,
            "Il file del certificato non si legge (non esiste)"
        );
        std::fs::write(&key, vec![b'a'; MAX_PEM_BYTES + 1]).unwrap();
        assert_eq!(
            read_pair(&cert, &key).unwrap_err().0,
            "Il file della chiave supera 1 MiB"
        );
    }

    #[test]
    fn cert_covers_host_rules() {
        let sans = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(cert_covers_host(
            &sans(&["sip.example.it"]),
            "SIP.example.it."
        ));
        assert!(cert_covers_host(
            &sans(&["DNS:*.example.it"]),
            "sip.example.it"
        ));
        assert!(!cert_covers_host(&sans(&["*.example.it"]), "example.it"));
        assert!(!cert_covers_host(
            &sans(&["*.example.it"]),
            "a.b.example.it"
        ));
        assert!(!cert_covers_host(
            &sans(&["altro.example.it"]),
            "sip.example.it"
        ));
        // Un IP solo come SAN IP.
        assert!(cert_covers_host(&sans(&["IP:192.0.2.1"]), "192.0.2.1"));
        assert!(cert_covers_host(&sans(&["192.0.2.1"]), "192.0.2.1"));
        assert!(!cert_covers_host(&sans(&["DNS:192.0.2.1"]), "192.0.2.1"));
        assert!(!cert_covers_host(
            &sans(&["IP:192.0.2.1"]),
            "sip.example.it"
        ));
        assert!(cert_covers_host(
            &sans(&["IP Address:2001:db8::1"]),
            "[2001:db8::1]"
        ));
        assert!(!cert_covers_host(&sans(&["sip.example.it"]), ""));
    }

    #[test]
    fn cert_covers_host_with_stored_sans() {
        // I SAN come li salva `read_pair`: DNS senza prefisso, IP in forma canonica.
        let sans = vec![
            "pbx.example".to_string(),
            "*.voip.example".to_string(),
            "192.0.2.10".to_string(),
            "2001:db8::1".to_string(),
        ];
        assert!(cert_covers_host(&sans, "PBX.example"));
        assert!(cert_covers_host(&sans, "a.voip.example"));
        assert!(!cert_covers_host(&sans, "a.b.voip.example"));
        assert!(!cert_covers_host(&sans, "voip.example"));
        assert!(!cert_covers_host(&sans, "other.example"));
        assert!(!cert_covers_host(&sans, ""));
        assert!(cert_covers_host(&sans, "192.0.2.10"));
        assert!(cert_covers_host(&sans, "[2001:db8::1]"));
        assert!(cert_covers_host(&sans, "2001:DB8:0::1"));
        assert!(!cert_covers_host(&sans, "192.0.2.11"));
        // Un IP non è mai coperto da un SAN DNS, né da un jolly.
        assert!(!cert_covers_host(&["*.0.2.10".to_string()], "192.0.2.10"));
        assert!(!cert_covers_host(
            &["DNS:192.0.2.10".to_string()],
            "192.0.2.10"
        ));
    }

    #[test]
    fn sip_tls_pair_debug_hides_key() {
        let pair = SipTlsPair {
            cert_pem: "CERT".into(),
            key_pem: "-----BEGIN PRIVATE KEY-----segretissima".into(),
        };
        for text in [format!("{pair:?}"), format!("{pair:#?}")] {
            assert!(!text.contains("segretissima"), "{text}");
            assert!(!text.contains("PRIVATE"), "{text}");
        }
    }
}
