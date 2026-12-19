//! MongoDB del centralino (§11.5 della spec dei database): gli indirizzi e
//! le porte del MongoDB che il server stesso usa, ricavati dall'URI
//! (`MONGODB_URI`), risolti e tenuti in [`ScriptsShared::own_mongo`]. Ogni
//! connessione di uno script verso una di queste coppie è `blocked`,
//! qualunque ammissione ci sia; la lista della piattaforma rifiuta al
//! salvataggio una voce che ne comprende una.
//!
//! L'URI porta di norma utente e password: non finisce mai nel log, neanche
//! in parte. Nel log a livello `debug` vanno solo il numero degli host e
//! l'esito; un URI che non si legge lascia l'insieme com'era.

use std::net::IpAddr;
use std::sync::{Arc, PoisonError};

use mongodb::options::{ClientOptions, ServerAddress};

use crate::scripts::ScriptsShared;
use crate::webhooks::net::DestinationPolicy;

/// Porta predefinita di MongoDB, se l'URI non la dice.
pub const DEFAULT_PORT: u16 = 27017;

/// Ogni quanto si ricalcola l'insieme (§11.5): un nome che cambia indirizzo
/// vale al giro successivo.
pub const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Host e porte dell'URI, nell'ordine dell'URI. `mongodb+srv://` passa dal
/// driver, che risolve il record SRV. Un socket Unix non conta: nessuno
/// script raggiunge un socket Unix. Un URI che non si legge dà l'elenco
/// vuoto; il motivo va nel log a `debug` senza l'URI.
async fn hosts(uri: &str) -> Option<Vec<(String, u16)>> {
    match ClientOptions::parse(uri).await {
        Ok(options) => Some(
            options
                .hosts
                .into_iter()
                .filter_map(|address| match address {
                    ServerAddress::Tcp { host, port } => Some((host, port.unwrap_or(DEFAULT_PORT))),
                    _ => None,
                })
                .collect(),
        ),
        Err(_) => {
            // Il testo del driver può citare l'URI: non va nel log.
            tracing::debug!("MongoDB del centralino: URI non letto, insieme invariato");
            None
        }
    }
}

/// Indirizzi di un host: un IP letterale (anche fra parentesi quadre) com'è,
/// un nome dal risolutore della politica dei test se c'è, altrimenti dal
/// sistema. Un nome non risolto non dà indirizzi.
async fn resolve(host: &str, port: u16, policy: &DestinationPolicy) -> Vec<IpAddr> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return vec![ip];
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    if let Some(lookup) = &policy.lookup
        && let Some(found) = lookup(bare)
    {
        return found;
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    let _ = policy;
    match tokio::net::lookup_host((bare, port)).await {
        Ok(found) => found.map(|addr| addr.ip()).collect(),
        Err(_) => {
            tracing::debug!("MongoDB del centralino: un host non risolto");
            Vec::new()
        }
    }
}

/// Le coppie (indirizzo, porta) del MongoDB del centralino, senza doppioni.
/// Vuoto se l'URI non si legge o nessun host si risolve.
pub async fn addresses(uri: &str, policy: &DestinationPolicy) -> Vec<(IpAddr, u16)> {
    let Some(hosts) = hosts(uri).await else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for (host, port) in hosts {
        for ip in resolve(&host, port, policy).await {
            let ip = yggdrasil_telephony::security::canonical_ip(ip);
            if !pairs.contains(&(ip, port)) {
                pairs.push((ip, port));
            }
        }
    }
    pairs
}

/// Ricalcola l'insieme e lo sostituisce in `shared`. Un URI che non si legge
/// o nessun indirizzo risolto lasciano l'insieme di prima: un guasto
/// temporaneo del risolutore non riapre il MongoDB del centralino.
pub async fn refresh(shared: &ScriptsShared, uri: &str, policy: &DestinationPolicy) {
    let pairs = addresses(uri, policy).await;
    if pairs.is_empty() {
        tracing::debug!("MongoDB del centralino: nessun indirizzo, insieme invariato");
        return;
    }
    tracing::debug!(
        indirizzi = pairs.len(),
        "MongoDB del centralino: insieme ricalcolato"
    );
    *shared
        .own_mongo
        .write()
        .unwrap_or_else(PoisonError::into_inner) = Arc::new(pairs);
}

/// L'insieme corrente.
pub fn current(shared: &ScriptsShared) -> Arc<Vec<(IpAddr, u16)>> {
    shared
        .own_mongo
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::sync::Mutex;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for Buffer {
        type Writer = Self;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    fn policy() -> DestinationPolicy {
        DestinationPolicy {
            lookup: Some(Arc::new(|host: &str| match host {
                "mongo-a.test" => Some(vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))]),
                "mongo-b.test" => Some(vec![
                    IpAddr::V4(Ipv4Addr::new(10, 0, 0, 6)),
                    IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 6)),
                ]),
                _ => Some(Vec::new()),
            })),
            ..DestinationPolicy::default()
        }
    }

    #[tokio::test]
    async fn own_mongo_from_uri() {
        let buffer = Buffer::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(buffer.clone())
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        // Più host, porta predefinita, nomi dal risolutore dei test, IP
        // letterali (anche IPv6 fra parentesi) e un doppione tolto.
        let uri = "mongodb://yggdrasil:Segreto-Marcatore@mongo-a.test,mongo-b.test:27018,\
                   127.0.0.1,[::1]:27019,mongo-a.test/yggdrasil?replicaSet=rs0&authSource=admin";
        let pairs = addresses(uri, &policy()).await;
        assert_eq!(
            pairs,
            vec![
                (IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), 27017),
                (IpAddr::V4(Ipv4Addr::new(10, 0, 0, 6)), 27018),
                (
                    IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 6)),
                    27018
                ),
                (IpAddr::V4(Ipv4Addr::LOCALHOST), 27017),
                (IpAddr::V6(Ipv6Addr::LOCALHOST), 27019),
            ]
        );

        // `refresh` sostituisce l'insieme; un URI illeggibile o senza
        // indirizzi lo lascia com'era.
        let shared = ScriptsShared::default();
        assert!(current(&shared).is_empty());
        refresh(&shared, uri, &policy()).await;
        assert_eq!(*current(&shared), pairs);
        refresh(
            &shared,
            "mongodb://utente:Segreto-Marcatore@nessuno.test/x",
            &policy(),
        )
        .await;
        assert_eq!(*current(&shared), pairs);
        refresh(&shared, "boh://utente:Segreto-Marcatore@x", &policy()).await;
        assert_eq!(*current(&shared), pairs);

        // L'URI e le credenziali non finiscono mai nel log.
        let log = String::from_utf8_lossy(
            &buffer
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        )
        .to_string();
        assert!(log.contains("MongoDB del centralino"), "{log}");
        for secret in ["Segreto-Marcatore", "yggdrasil:", "utente", "mongo-a.test"] {
            assert!(!log.contains(secret), "{secret} nel log: {log}");
        }
    }
}
