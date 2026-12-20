//! MongoDB del centralino (§11.5 della spec dei database): gli indirizzi e
//! le porte del MongoDB che il server stesso usa, ricavati dall'URI
//! (`MONGODB_URI`), risolti e tenuti in [`ScriptsShared::own_mongo`]. Ogni
//! connessione di uno script verso una di queste coppie è `blocked`,
//! qualunque ammissione ci sia; la lista della piattaforma rifiuta al
//! salvataggio una voce che ne comprende una.
//!
//! Chiuso per difetto: finché l'insieme non è stato risolto almeno una
//! volta ([`ScriptsShared::own_mongo_resolved`]), [`check`] risponde
//! [`OwnMongoCheck::Unknown`] e chi decide (la lista della piattaforma,
//! l'ammissione dei database) rifiuta ogni indirizzo non pubblico.
//!
//! Gli indirizzi stanno in forma normale ([`normalize_ip`]): un IPv6 che
//! contiene un IPv4 (mappato, compatibile, SIIT, NAT64, 6to4) diventa
//! l'IPv4, così il confronto non si aggira cambiando forma.
//!
//! L'URI porta di norma utente e password: non finisce mai nel log, neanche
//! in parte. Nel log a livello `debug` vanno solo il numero degli host e
//! l'esito; un URI che non si legge lascia l'insieme com'era.

use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use mongodb::options::{ClientOptions, ServerAddress};

use crate::scripts::ScriptsShared;
use crate::webhooks::net::{DestinationPolicy, embedded_v4};

/// Porta predefinita di MongoDB, se l'URI non la dice.
pub const DEFAULT_PORT: u16 = 27017;

/// Indirizzo con cui conta un MongoDB del centralino raggiunto per socket
/// Unix: lo stesso host, sulla porta predefinita.
const LOCAL_FOR_SOCKET: &str = "127.0.0.1";

/// Ogni quanto si ricalcola l'insieme già risolto (§11.5): un nome che
/// cambia indirizzo vale al giro successivo.
pub const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

/// Ogni quanto si riprova finché l'insieme non è mai stato risolto.
pub const RETRY_UNRESOLVED_EVERY: Duration = Duration::from_secs(10);

/// Tempo massimo di un ricalcolo (lettura dell'URI con l'eventuale SRV e
/// risoluzione dei nomi): un risolutore appeso non ferma l'avvio né lo
/// spegnimento.
pub const REFRESH_TIMEOUT: Duration = Duration::from_secs(10);

/// Esito del confronto di una destinazione con il MongoDB del centralino.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnMongoCheck {
    /// L'insieme non è mai stato risolto: un indirizzo non pubblico va
    /// rifiutato (chiuso per difetto).
    Unknown,
    /// La coppia è del MongoDB del centralino: sempre `blocked`.
    Own,
    /// La coppia non è del MongoDB del centralino.
    Clear,
}

/// Forma normale di un indirizzo per i confronti: l'IPv4 contenuto in un
/// IPv6 (mappato, compatibile, SIIT, NAT64, 6to4), altrimenti com'è. `::` e
/// `::1` restano IPv6: sono l'indirizzo nullo e il loopback, non IPv4
/// compatibili.
pub fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) if v6 == Ipv6Addr::UNSPECIFIED || v6 == Ipv6Addr::LOCALHOST => ip,
        IpAddr::V6(v6) => embedded_v4(v6).map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

/// Host e porte dell'URI, nell'ordine dell'URI. `mongodb+srv://` passa dal
/// driver, che risolve il record SRV. Un socket Unix vale `127.0.0.1` sulla
/// porta predefinita: `mongod` ascolta di norma anche su TCP sul loopback, e
/// la regola «ogni indirizzo dell'host» della connessione controllata chiude
/// quella porta su tutto il loopback e sugli IP dell'host. `None` se l'URI
/// non si legge; il motivo va nel log a `debug` senza l'URI.
async fn hosts(uri: &str) -> Option<Vec<(String, u16)>> {
    match ClientOptions::parse(uri).await {
        Ok(options) => Some(
            options
                .hosts
                .into_iter()
                .map(|address| match address {
                    ServerAddress::Tcp { host, port } => (host, port.unwrap_or(DEFAULT_PORT)),
                    _ => (LOCAL_FOR_SOCKET.to_string(), DEFAULT_PORT),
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

/// Esito di un calcolo: le coppie trovate, quanti host ha l'URI e se tutti
/// si sono risolti.
struct Resolution {
    pairs: Vec<(IpAddr, u16)>,
    hosts: usize,
    complete: bool,
}

async fn resolution(uri: &str, policy: &DestinationPolicy) -> Option<Resolution> {
    let hosts = hosts(uri).await?;
    let mut pairs = Vec::new();
    let mut complete = true;
    for (host, port) in &hosts {
        let found = resolve(host, *port, policy).await;
        if found.is_empty() {
            complete = false;
        }
        for ip in found {
            let ip = normalize_ip(ip);
            if !pairs.contains(&(ip, *port)) {
                pairs.push((ip, *port));
            }
        }
    }
    Some(Resolution {
        pairs,
        hosts: hosts.len(),
        complete,
    })
}

/// Le coppie (indirizzo, porta) del MongoDB del centralino, in forma
/// normale e senza doppioni. Vuoto se l'URI non si legge o nessun host si
/// risolve.
pub async fn addresses(uri: &str, policy: &DestinationPolicy) -> Vec<(IpAddr, u16)> {
    resolution(uri, policy)
        .await
        .map(|found| found.pairs)
        .unwrap_or_default()
}

/// Ricalcola l'insieme in `shared` e risponde se l'insieme è risolto.
///
/// - URI illeggibile o nessun host TCP risolto: l'insieme resta com'era (un
///   guasto del risolutore non riapre il MongoDB del centralino);
/// - qualche host non risolto: l'insieme nuovo si unisce a quello di prima,
///   così le coppie dell'host mancante restano bloccate; se l'insieme non è
///   mai stato risolto resta non risolto (le coppie trovate si salvano ma
///   gli altri indirizzi non pubblici restano chiusi) e si riprova ogni 10
///   secondi finché tutti gli host si risolvono;
/// - tutti risolti: l'insieme si sostituisce;
/// - socket Unix: vale `127.0.0.1` sulla porta predefinita (vedi `hosts`).
pub async fn refresh(shared: &ScriptsShared, uri: &str, policy: &DestinationPolicy) -> bool {
    let Some(found) = resolution(uri, policy).await else {
        return resolved(shared);
    };
    if found.pairs.is_empty() && found.hosts > 0 {
        tracing::debug!("MongoDB del centralino: nessun indirizzo, insieme invariato");
        return resolved(shared);
    }
    let mut pairs = found.pairs;
    if !found.complete {
        for pair in current(shared).iter() {
            if !pairs.contains(pair) {
                pairs.push(*pair);
            }
        }
    }
    tracing::debug!(
        indirizzi = pairs.len(),
        completo = found.complete,
        "MongoDB del centralino: insieme ricalcolato"
    );
    if !found.complete && !resolved(shared) {
        // Prima risoluzione parziale: un host mancante potrebbe essere in
        // una rete ammessa, quindi l'insieme non si segna risolto.
        store(shared, pairs);
        return false;
    }
    set(shared, pairs);
    true
}

/// Sostituisce l'insieme (in forma normale) senza toccare il segno di
/// risolto.
fn store(shared: &ScriptsShared, pairs: Vec<(IpAddr, u16)>) {
    let mut normal: Vec<(IpAddr, u16)> = Vec::with_capacity(pairs.len());
    for (ip, port) in pairs {
        let pair = (normalize_ip(ip), port);
        if !normal.contains(&pair) {
            normal.push(pair);
        }
    }
    *shared
        .own_mongo
        .write()
        .unwrap_or_else(PoisonError::into_inner) = Arc::new(normal);
}

/// Sostituisce l'insieme (in forma normale) e lo segna risolto. Lo usano
/// [`refresh`] e i test.
pub fn set(shared: &ScriptsShared, pairs: Vec<(IpAddr, u16)>) {
    store(shared, pairs);
    shared.own_mongo_resolved.store(true, Ordering::Release);
}

/// L'insieme è stato risolto almeno una volta.
pub fn resolved(shared: &ScriptsShared) -> bool {
    shared.own_mongo_resolved.load(Ordering::Acquire)
}

/// L'insieme corrente (vuoto anche se mai risolto: vedi [`resolved`]).
pub fn current(shared: &ScriptsShared) -> Arc<Vec<(IpAddr, u16)>> {
    shared
        .own_mongo
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Confronta una destinazione con il MongoDB del centralino, con
/// l'indirizzo in forma normale. Per l'ammissione dei database (Task 6):
/// `Own` → `blocked` sempre; `Unknown` → `blocked` per ogni indirizzo non
/// pubblico, comprese le reti aperte ai webhook.
///
/// Una coppia già nota è `Own` anche con l'insieme non ancora risolto (una
/// prima risoluzione parziale salva le coppie trovate).
pub fn check(shared: &ScriptsShared, ip: IpAddr, port: u16) -> OwnMongoCheck {
    let ip = normalize_ip(ip);
    if current(shared).contains(&(ip, port)) {
        OwnMongoCheck::Own
    } else if !resolved(shared) {
        OwnMongoCheck::Unknown
    } else {
        OwnMongoCheck::Clear
    }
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

        // Mai risolto: `Unknown` per ogni indirizzo; un URI illeggibile o
        // senza indirizzi non lo risolve.
        let shared = ScriptsShared::default();
        assert!(!resolved(&shared));
        assert!(current(&shared).is_empty());
        let local = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5));
        assert_eq!(check(&shared, local, 27017), OwnMongoCheck::Unknown);
        assert!(
            !refresh(
                &shared,
                "mongodb://utente:Segreto-Marcatore@nessuno.test/x",
                &policy()
            )
            .await
        );
        assert!(!refresh(&shared, "boh://utente:Segreto-Marcatore@x", &policy()).await);
        assert_eq!(check(&shared, local, 27017), OwnMongoCheck::Unknown);

        // `refresh` sostituisce l'insieme e lo segna risolto; un URI
        // illeggibile o senza indirizzi lo lascia com'era.
        assert!(refresh(&shared, uri, &policy()).await);
        assert_eq!(*current(&shared), pairs);
        assert_eq!(check(&shared, local, 27017), OwnMongoCheck::Own);
        assert_eq!(check(&shared, local, 27018), OwnMongoCheck::Clear);
        assert!(
            refresh(
                &shared,
                "mongodb://utente:Segreto-Marcatore@nessuno.test/x",
                &policy(),
            )
            .await
        );
        assert_eq!(*current(&shared), pairs);
        assert!(refresh(&shared, "boh://utente:Segreto-Marcatore@x", &policy()).await);
        assert_eq!(*current(&shared), pairs);

        // Un host non risolto: le coppie di prima restano, unite alle nuove.
        assert!(
            refresh(
                &shared,
                "mongodb://utente:Segreto-Marcatore@nessuno.test,10.1.1.1:27020/x",
                &policy(),
            )
            .await
        );
        let merged = current(&shared);
        assert!(merged.contains(&(IpAddr::V4(Ipv4Addr::new(10, 1, 1, 1)), 27020)));
        for pair in &pairs {
            assert!(merged.contains(pair), "{pair:?}");
        }
        // Tutti risolti: l'insieme si sostituisce.
        assert!(refresh(&shared, "mongodb://10.1.1.1:27020/x", &policy()).await);
        assert_eq!(
            *current(&shared),
            vec![(IpAddr::V4(Ipv4Addr::new(10, 1, 1, 1)), 27020)]
        );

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

    #[tokio::test]
    async fn first_partial_resolution_stays_unresolved() {
        // Al primo giro un host non si risolve: le coppie trovate si
        // salvano (e sono `Own`), ma l'insieme resta non risolto, quindi
        // ogni altro indirizzo è `Unknown` (chiuso per i non pubblici).
        let shared = ScriptsShared::default();
        let found = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5));
        let other = IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9));
        let partial = "mongodb://utente:Segreto-Marcatore@mongo-a.test,nessuno.test/x";
        assert!(!refresh(&shared, partial, &policy()).await);
        assert!(!resolved(&shared));
        assert_eq!(*current(&shared), vec![(found, 27017)]);
        assert_eq!(check(&shared, found, 27017), OwnMongoCheck::Own);
        assert_eq!(check(&shared, other, 27017), OwnMongoCheck::Unknown);
        // Il giro dopo, ancora parziale: sempre non risolto.
        assert!(!refresh(&shared, partial, &policy()).await);
        assert!(!resolved(&shared));
        // Tutti risolti: l'insieme si sostituisce e si segna risolto.
        assert!(refresh(&shared, "mongodb://mongo-a.test/x", &policy()).await);
        assert!(resolved(&shared));
        assert_eq!(check(&shared, found, 27017), OwnMongoCheck::Own);
        assert_eq!(check(&shared, other, 27017), OwnMongoCheck::Clear);
        // Una volta risolto, un giro parziale unisce e resta risolto.
        assert!(refresh(&shared, partial, &policy()).await);
        assert!(resolved(&shared));
    }

    #[tokio::test]
    async fn unix_socket_counts_as_local_default_port() {
        // MongoDB del centralino per socket Unix: conta come
        // 127.0.0.1:27017, così la connessione controllata chiude la 27017
        // su ogni indirizzo dell'host (`mongod` ascolta di norma anche sul
        // loopback in TCP).
        let uri = "mongodb://%2Ftmp%2Fmongodb-27017.sock/yggdrasil";
        assert_eq!(
            addresses(uri, &policy()).await,
            vec![(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT)]
        );
        let shared = ScriptsShared::default();
        assert!(refresh(&shared, uri, &policy()).await);
        assert_eq!(
            check(&shared, IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT),
            OwnMongoCheck::Own
        );
        // Socket e host TCP insieme: entrambi.
        let mixed = "mongodb://%2Ftmp%2Fmongodb-27017.sock,mongo-a.test:27018/yggdrasil";
        assert_eq!(
            addresses(mixed, &policy()).await,
            vec![
                (IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT),
                (IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), 27018),
            ]
        );
    }

    #[test]
    fn embedded_ipv4_is_normalized() {
        let v4 = IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9));
        for form in [
            "::ffff:10.9.9.9",
            "::10.9.9.9",
            "::ffff:0:10.9.9.9",
            "64:ff9b::10.9.9.9",
            "2002:a09:909::1",
        ] {
            let ip: IpAddr = form.parse().unwrap_or_else(|_| panic!("{form}"));
            assert_eq!(normalize_ip(ip), v4, "{form}");
        }
        assert_eq!(
            normalize_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        );
        assert_eq!(
            normalize_ip(IpAddr::V6(Ipv6Addr::UNSPECIFIED)),
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        );
        let fd: IpAddr = "fd00::6".parse().unwrap_or_else(|_| panic!("fd00::6"));
        assert_eq!(normalize_ip(fd), fd);

        // `set` e `check` confrontano la forma normale.
        let shared = ScriptsShared::default();
        set(
            &shared,
            vec![("::ffff:10.9.9.9".parse().unwrap_or(v4), 27017)],
        );
        assert_eq!(*current(&shared), vec![(v4, 27017)]);
        for form in [
            "10.9.9.9",
            "::10.9.9.9",
            "64:ff9b::a09:909",
            "2002:a09:909::",
        ] {
            let ip: IpAddr = form.parse().unwrap_or_else(|_| panic!("{form}"));
            assert_eq!(check(&shared, ip, 27017), OwnMongoCheck::Own, "{form}");
        }
    }
}
