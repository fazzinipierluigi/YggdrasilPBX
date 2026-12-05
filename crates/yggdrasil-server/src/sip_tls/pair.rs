//! Coppia certificato-chiave e sua validazione (spec §8.2). Stub: Task 6.

use mongodb::bson::DateTime;
use yggdrasil_telephony::sip_tls::CertSource;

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

/// Valida la coppia all'istante `now`. Stub: rifiuta sempre (Task 6).
pub fn validate(_pair: &SipTlsPair, _now: DateTime) -> Result<ActiveCertInfo, PairError> {
    Err(PairError("validazione non ancora implementata".into()))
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
