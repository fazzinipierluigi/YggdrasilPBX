//! Connessione controllata dei database degli script (§11.1, §11.2, §11.4
//! della spec dei database, Task 6 del piano): una sola risoluzione, tutti
//! gli indirizzi controllati, connessione solo verso un indirizzo
//! controllato, tempo di connessione di 3 s, contatore dei byte ricevuti.
//! Nessuna connessione verso Internet: i nomi li risolve la politica dei
//! test e gli ascoltatori sono sul loopback, ammesso dalla lista dei
//! database della piattaforma.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use yggdrasil_server::scripts::db::ScriptDbNetwork;
use yggdrasil_server::scripts::db::connect::{
    ConnectCtx, DbAdmission, DbCode, HostAddrs, open_stream, resolve_checked,
};
use yggdrasil_server::webhooks::net::{DestinationPolicy, OpenNetwork};
use yggdrasil_telephony::security::Cidr;

type Lookup = Arc<dyn Fn(&str) -> Option<Vec<IpAddr>> + Send + Sync>;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

/// Voce della lista dei database: `network` con le porte, per tutti.
fn db_net(network: &str, ports: &[u16]) -> ScriptDbNetwork {
    ScriptDbNetwork {
        network: Cidr::parse(network).unwrap(),
        ports: ports.to_vec(),
        tenants: None,
    }
}

/// Contesto di prova: MongoDB del centralino risolto su una coppia che non
/// c'entra, nessuna rete dei webhook, indirizzi dell'host noti.
fn ctx(db_networks: Vec<ScriptDbNetwork>, lookup: Option<Lookup>) -> ConnectCtx {
    ctx_own(db_networks, lookup, vec![(ip("10.200.0.1"), 27017)], true)
}

/// Come [`ctx`], con il MongoDB del centralino dato.
fn ctx_own(
    db_networks: Vec<ScriptDbNetwork>,
    lookup: Option<Lookup>,
    own_mongo: Vec<(IpAddr, u16)>,
    resolved: bool,
) -> ConnectCtx {
    let host = HostAddrs::fixture(
        Some(vec![
            Cidr::parse("127.0.0.0/8").unwrap(),
            Cidr::parse("192.168.77.10").unwrap(),
        ]),
        Some(vec![Cidr::parse("::1").unwrap()]),
    );
    ConnectCtx::fixture(
        "acme",
        Vec::<OpenNetwork>::new(),
        db_networks,
        own_mongo,
        resolved,
        host,
        DestinationPolicy {
            lookup,
            ..DestinationPolicy::default()
        },
    )
}

/// Risolutore che conta le chiamate e risponde per turno: la prima
/// risposta, poi la seconda per sempre (un DNS che cambia idea).
fn rebinding(
    host: &'static str,
    first: Vec<IpAddr>,
    then: Vec<IpAddr>,
) -> (Lookup, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let lookup: Lookup = Arc::new(move |name| {
        if name != host {
            return Some(Vec::new());
        }
        let n = counter.fetch_add(1, Ordering::SeqCst);
        Some(if n == 0 { first.clone() } else { then.clone() })
    });
    (lookup, calls)
}

fn deadline(secs: u64) -> Instant {
    Instant::now() + Duration::from_secs(secs)
}

#[tokio::test]
async fn db_connect_uses_checked_address_on_rebinding() {
    // Pubblico al controllo, loopback dopo: si controlla e si tiene solo la
    // prima risposta, il risolutore non si chiama più.
    let public = ip("93.184.216.34");
    let (lookup, calls) = rebinding("db.example.com", vec![public], vec![ip("127.0.0.1")]);
    let context = ctx(vec![db_net("127.0.0.0/8", &[5432])], Some(lookup));
    let target = resolve_checked("db.example.com", 5432, &context)
        .await
        .unwrap();
    assert_eq!(target.addrs(), &[SocketAddr::new(public, 5432)]);
    assert_eq!(target.admissions(), &[DbAdmission::Public]);
    assert_eq!(target.host(), "db.example.com");
    assert_eq!(target.port(), 5432);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Loopback ammesso al controllo (dove ascolta il database di prova),
    // un altro loopback non ammesso dopo: la connessione va all'indirizzo
    // controllato e il risolutore resta a una chiamata.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (lookup, calls) = rebinding("db.lan.test", vec![ip("127.0.0.1")], vec![ip("127.0.0.2")]);
    let context = ctx(vec![db_net("127.0.0.1/32", &[port])], Some(lookup));
    let target = resolve_checked("db.lan.test", port, &context)
        .await
        .unwrap();
    assert_eq!(target.admissions(), &[DbAdmission::Plain]);
    let accept = tokio::spawn(async move { listener.accept().await.unwrap().1 });
    let mut stream = open_stream(&target, deadline(5)).await.unwrap();
    let peer = accept.await.unwrap();
    assert_eq!(
        stream.get_ref().peer_addr().unwrap(),
        SocketAddr::new(ip("127.0.0.1"), port)
    );
    assert_eq!(peer.ip(), ip("127.0.0.1"));
    stream.shutdown().await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Un host numerico in forma corta non passa mai dal risolutore.
    let (lookup, calls) = rebinding("127.1", vec![ip("127.0.0.1")], vec![]);
    let context = ctx(vec![db_net("127.0.0.0/8", &[port])], Some(lookup));
    for host in ["127.1", "2130706433", "0x7f.0.0.1", "0177.0.0.1"] {
        assert_eq!(
            resolve_checked(host, port, &context).await.unwrap_err(),
            DbCode::Blocked,
            "{host}"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn db_connect_blocks_mixed_answers() {
    let lookup: Lookup = Arc::new(|name| match name {
        // Pubblico più un interno non aperto.
        "mixed.test" => Some(vec![ip("93.184.216.34"), ip("10.0.0.5")]),
        // Pubblico più il loopback ammesso: misto pubblico e interno.
        "half.test" => Some(vec![ip("93.184.216.34"), ip("127.0.0.1")]),
        // Pubblico più il MongoDB del centralino.
        "own.test" => Some(vec![ip("93.184.216.34"), ip("10.200.0.1")]),
        // Pubblico più l'IPv4 del MongoDB del centralino in forma IPv6.
        "own6.test" => Some(vec![ip("93.184.216.34"), ip("::ffff:10.200.0.1")]),
        // Pubblico più un IP di rete locale dell'host.
        "lan.test" => Some(vec![ip("93.184.216.34"), ip("192.168.77.10")]),
        _ => Some(Vec::new()),
    });
    let nets = || {
        vec![
            db_net("127.0.0.0/8", &[27017, 5432]),
            db_net("10.200.0.0/16", &[27017]),
            db_net("192.168.77.0/24", &[27017]),
        ]
    };
    let context = ctx(nets(), Some(lookup.clone()));
    assert_eq!(
        resolve_checked("mixed.test", 5432, &context)
            .await
            .unwrap_err(),
        DbCode::Blocked
    );
    // Tutti ammessi: il misto pubblico e interno passa dal controllo; la
    // decisione TLS lo tratta da pubblico.
    let target = resolve_checked("half.test", 5432, &context).await.unwrap();
    assert_eq!(
        target.admissions(),
        &[DbAdmission::Public, DbAdmission::Plain]
    );
    for host in ["own.test", "own6.test"] {
        assert_eq!(
            resolve_checked(host, 27017, &context).await.unwrap_err(),
            DbCode::Blocked,
            "{host}"
        );
    }
    // Il MongoDB del centralino qui è su un altro host: l'IP di rete locale
    // di questo host sulla stessa porta resta ammesso dalla lista.
    assert!(resolve_checked("lan.test", 27017, &context).await.is_ok());

    // MongoDB del centralino sul loopback: la sua porta è chiusa su ogni
    // indirizzo dell'host (tutto il loopback e gli IP di rete locale), non
    // su un altro host della stessa rete.
    let local = ctx_own(
        nets(),
        Some(lookup.clone()),
        vec![(ip("127.0.0.1"), 27017)],
        true,
    );
    for host in [
        "lan.test",
        "half.test",
        "127.0.0.2",
        "[::1]",
        "192.168.77.10",
    ] {
        assert_eq!(
            resolve_checked(host, 27017, &local).await.unwrap_err(),
            DbCode::Blocked,
            "{host}"
        );
    }
    assert!(
        resolve_checked("192.168.77.11", 27017, &local)
            .await
            .is_ok()
    );
    assert!(resolve_checked("127.0.0.2", 5432, &local).await.is_ok());
    // Nome non risolto: `network`.
    assert_eq!(
        resolve_checked("nessuno.test", 5432, &context)
            .await
            .unwrap_err(),
        DbCode::Network
    );
    // IP letterali, anche fra parentesi quadre.
    assert_eq!(
        resolve_checked("[::1]", 27017, &context).await.unwrap_err(),
        DbCode::Blocked
    );
    assert_eq!(
        resolve_checked("127.0.0.9", 6000, &context)
            .await
            .unwrap_err(),
        DbCode::Blocked
    );
    let target = resolve_checked("127.0.0.9", 5432, &context).await.unwrap();
    assert_eq!(
        target.addrs(),
        &[SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 9)),
            5432
        )]
    );

    // MongoDB del centralino mai risolto: nessun indirizzo non pubblico.
    let unknown = ctx_own(nets(), Some(lookup), Vec::new(), false);
    assert_eq!(
        resolve_checked("127.0.0.9", 5432, &unknown)
            .await
            .unwrap_err(),
        DbCode::Blocked
    );
}

#[tokio::test]
async fn db_connect_timeout_is_3_s() {
    // Coda d'accettazione piena: il SYN seguente resta senza risposta e la
    // connessione resta appesa.
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(0).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut held = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_millis(300), TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => held.push(stream),
            Ok(Err(error)) => panic!("{error}"),
            Err(_) => break,
        }
        assert!(held.len() < 64, "la coda non si riempie");
    }

    let context = ctx(vec![db_net("127.0.0.0/8", &[addr.port()])], None);
    let target = resolve_checked("127.0.0.1", addr.port(), &context)
        .await
        .unwrap();

    // Tempo dell'operazione largo: vale il tempo di connessione, 3 s.
    let started = Instant::now();
    let error = open_stream(&target, deadline(30)).await.unwrap_err();
    let elapsed = started.elapsed();
    assert_eq!(error, DbCode::Timeout);
    assert!(
        elapsed >= Duration::from_millis(2900) && elapsed < Duration::from_millis(4500),
        "{elapsed:?}"
    );

    // Tempo dell'operazione più corto: vale quello.
    let started = Instant::now();
    let error = open_stream(&target, Instant::now() + Duration::from_millis(400))
        .await
        .unwrap_err();
    assert_eq!(error, DbCode::Timeout);
    assert!(started.elapsed() < Duration::from_millis(1500));

    // Tempo già scaduto: nessun tentativo.
    let error = open_stream(&target, Instant::now()).await.unwrap_err();
    assert_eq!(error, DbCode::Timeout);
    drop(held);
    drop(listener);
}

#[tokio::test]
async fn db_wire_counter_closes_stream_over_limit() {
    // Un «database» che manda 5 MiB tutti insieme.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let chunk = vec![0x5a_u8; 64 * 1024];
        for _ in 0..80 {
            if socket.write_all(&chunk).await.is_err() {
                return;
            }
        }
        let _ = socket.flush().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let context = ctx(vec![db_net("127.0.0.0/8", &[port])], None);
    let target = resolve_checked("127.0.0.1", port, &context).await.unwrap();
    let mut stream = open_stream(&target, deadline(5)).await.unwrap();
    let budget = stream.budget();

    let mut received = 0_usize;
    let mut buffer = vec![0_u8; 32 * 1024];
    let error = loop {
        match stream.read(&mut buffer).await {
            Ok(0) => panic!("flusso finito prima del limite ({received} byte)"),
            Ok(n) => received += n,
            Err(error) => break error,
        }
    };
    assert!(received <= 4 * 1024 * 1024, "{received}");
    assert!(received > 3 * 1024 * 1024, "{received}");
    assert!(budget.exceeded());
    assert!(!error.to_string().is_empty());

    // Chiuso per sempre: anche dopo il riazzeramento dell'operazione nuova
    // il flusso non legge né scrive più.
    budget.reset();
    assert!(stream.read(&mut buffer).await.is_err());
    assert!(stream.write_all(b"SELECT 1").await.is_err());
    assert!(budget.exceeded());
}
