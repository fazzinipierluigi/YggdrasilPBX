//! Prova delle forme di connessione dei driver dei database (Fase 5, pezzo 6,
//! spec §11.3 e §11.4, Ruling P2 del piano). Test permanenti scritti sui
//! driver nudi, non sul codice del server: se un aggiornamento di un driver
//! rompe un'ipotesi su cui poggia la connessione controllata, questi test lo
//! dicono prima del resto.
//!
//! - PostgreSQL: flusso TCP nostro consegnato a `Config::connect_raw`;
//!   annullamento con `cancel_query_raw` su un secondo flusso nostro.
//! - MySQL: indirizzo IP letterale più nome TLS imposto: il certificato si
//!   verifica sul nome, non sull'indirizzo; `max_allowed_packet` del client
//!   fa da tetto ai pacchetti ricevuti.
//! - SQL Server: flusso TCP nostro consegnato a `tiberius::Client::connect`.
//! - MongoDB: ogni connessione del driver, anche verso il membro del replica
//!   set annunciato dal server e non elencato nell'URI, passa dal proxy SOCKS5.
//! - Contatore di byte: un involucro del flusso chiude la connessione oltre
//!   una soglia.
//!
//! Le istanze vengono dal pool `packaging/dev/db-pool.sh`
//! (`yggdrasil_testkit::db`): senza docker questi test falliscono.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::compat::TokioAsyncWriteCompatExt;
use yggdrasil_testkit::db::{DbServer, TLS_NAME, TestEngine};

/// Indirizzo dell'istanza, già «controllato»: i driver ricevono questo e mai
/// un nome da risolvere.
fn checked_addr(server: &DbServer) -> SocketAddr {
    let ip = server
        .host()
        .parse()
        .expect("il pool espone un IP letterale");
    SocketAddr::new(ip, server.port())
}

fn pg_config(server: &DbServer) -> tokio_postgres::Config {
    let mut config = tokio_postgres::Config::new();
    config
        .user(server.user())
        .password(server.password())
        .dbname(server.database())
        // Nome dell'host per TLS e per i messaggi: non viene mai risolto con
        // `connect_raw`.
        .host("db.example.invalid");
    config
}

#[tokio::test]
async fn pg_connect_raw_over_our_stream() {
    let server = DbServer::get(TestEngine::Postgres);
    let stream = TcpStream::connect(checked_addr(&server))
        .await
        .expect("TCP verso PostgreSQL");
    let (client, connection) = pg_config(&server)
        .connect_raw(stream, tokio_postgres::NoTls)
        .await
        .expect("connect_raw sul flusso nostro");
    let task = tokio::spawn(connection);
    let row = client
        .query_one("SELECT 1::int4", &[])
        .await
        .expect("SELECT 1");
    assert_eq!(row.get::<_, i32>(0), 1);
    drop(client);
    let _ = task.await;
}

#[tokio::test]
async fn pg_cancel_query_raw_stops_sleep() {
    let server = DbServer::get(TestEngine::Postgres);
    let addr = checked_addr(&server);
    let stream = TcpStream::connect(addr)
        .await
        .expect("TCP verso PostgreSQL");
    let (client, connection) = pg_config(&server)
        .connect_raw(stream, tokio_postgres::NoTls)
        .await
        .expect("connect_raw");
    tokio::spawn(connection);
    let token = client.cancel_token();
    let marker = format!("ygg_cancel_{}", server.database());
    let sleeper = tokio::spawn({
        let sql = format!("SELECT pg_sleep(30) /* {marker} */");
        async move { client.simple_query(&sql).await }
    });

    // Connessione di controllo per guardare `pg_stat_activity`.
    let watch_stream = TcpStream::connect(addr).await.expect("TCP di controllo");
    let (watch, watch_conn) = pg_config(&server)
        .connect_raw(watch_stream, tokio_postgres::NoTls)
        .await
        .expect("connessione di controllo");
    tokio::spawn(watch_conn);
    let running = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE state = 'active' \
         AND query LIKE '%{marker}%' AND pid <> pg_backend_pid()"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let n: i64 = watch
            .query_one(&running, &[])
            .await
            .expect("attività")
            .get(0);
        if n == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "pg_sleep mai partita");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let cancel_stream = TcpStream::connect(addr)
        .await
        .expect("secondo flusso nostro");
    let cancelled_at = Instant::now();
    token
        .cancel_query_raw(cancel_stream, tokio_postgres::NoTls)
        .await
        .expect("cancel_query_raw");
    loop {
        let n: i64 = watch
            .query_one(&running, &[])
            .await
            .expect("attività")
            .get(0);
        if n == 0 {
            break;
        }
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(1),
            "pg_sleep ancora attiva dopo 1 s dall'annullamento"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let outcome = sleeper.await.expect("attesa della query");
    let err = outcome.expect_err("la query annullata deve fallire");
    assert_eq!(
        err.code(),
        Some(&tokio_postgres::error::SqlState::QUERY_CANCELED)
    );
}

fn install_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn mysql_opts(server: &DbServer, tls_name: &str) -> mysql_async::Opts {
    let ssl = mysql_async::SslOpts::default()
        .with_root_certs(vec![server.ca_pem().into()])
        .with_disable_built_in_roots(true)
        .with_danger_tls_hostname_override(Some(tls_name.to_owned()));
    mysql_async::OptsBuilder::default()
        // IP letterale: il driver non risolve nulla.
        .ip_or_hostname(server.host())
        .tcp_port(server.port())
        .user(Some(server.user()))
        .pass(Some(server.password()))
        .db_name(Some(server.database()))
        // Obbligatorio (Task 8): con il valore predefinito `true`, verso il
        // loopback il driver si riconnette al socket Unix annunciato dal
        // server, fuori dal controllo degli indirizzi (§11.1, §3, §11.5).
        .prefer_socket(false)
        .ssl_opts(ssl)
        .into()
}

#[tokio::test]
async fn mysql_literal_ip_with_tls_name() {
    use mysql_async::prelude::Queryable;
    install_provider();
    let server = DbServer::get(TestEngine::Mysql);

    let mut conn = mysql_async::Conn::new(mysql_opts(&server, TLS_NAME))
        .await
        .expect("connessione con IP letterale e nome TLS giusto");
    let cipher: Option<(String, String)> = conn
        .query_first("SHOW SESSION STATUS LIKE 'Ssl_cipher'")
        .await
        .expect("stato TLS della sessione");
    let (_, cipher) = cipher.expect("riga Ssl_cipher");
    assert!(!cipher.is_empty(), "la sessione non è cifrata");
    let one: Option<i64> = conn.query_first("SELECT 1").await.expect("SELECT 1");
    assert_eq!(one, Some(1));
    conn.disconnect().await.expect("chiusura");

    // Stesso indirizzo, nome sbagliato: il certificato non vale, l'handshake
    // fallisce. L'errore deve essere quello di rustls sul certificato, non
    // un errore qualsiasi (una connessione rifiutata farebbe passare il test).
    let wrong = mysql_async::Conn::new(mysql_opts(&server, "wrong.yggdrasil.test")).await;
    match wrong {
        Ok(_) => panic!("handshake riuscito con un nome TLS sbagliato"),
        Err(e) => assert!(
            rejects_certificate_name(&e),
            "atteso il rifiuto del certificato per il nome, ricevuto: {e:?}"
        ),
    }
}

/// Vero se nella catena dell'errore c'è il rifiuto di rustls di un
/// certificato che non vale per il nome. `mysql_async` lo consegna come
/// `IoError::Io` (l'errore di `tokio-rustls` contiene quello di rustls) o come
/// `IoError::Tls`; `io::Error::source` salta l'errore interno, quindi si
/// guarda anche `get_ref`.
fn rejects_certificate_name(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut next = Some(err);
    while let Some(e) = next {
        if let Some(rustls::Error::InvalidCertificate(cert)) = e.downcast_ref::<rustls::Error>() {
            return matches!(
                cert,
                rustls::CertificateError::NotValidForName
                    | rustls::CertificateError::NotValidForNameContext { .. }
            );
        }
        if let Some(inner) = e.downcast_ref::<io::Error>().and_then(io::Error::get_ref)
            && rejects_certificate_name(inner)
        {
            return true;
        }
        next = e.source();
    }
    false
}

#[tokio::test]
async fn mysql_max_allowed_packet_caps_rows() {
    use mysql_async::prelude::Queryable;
    install_provider();
    let server = DbServer::get(TestEngine::Mysql);
    let opts = mysql_async::OptsBuilder::from_opts(mysql_opts(&server, TLS_NAME))
        // Il minimo ammesso dal driver è 1024; un pacchetto ricevuto oltre il
        // tetto fa fallire il decodificatore.
        .max_allowed_packet(Some(64 * 1024));
    let mut conn = mysql_async::Conn::new(opts).await.expect("connessione");
    let small: Option<String> = conn
        .query_first("SELECT REPEAT('x', 1000)")
        .await
        .expect("riga piccola");
    assert_eq!(small.map(|s| s.len()), Some(1000));
    let big: Result<Option<String>, _> = conn.query_first("SELECT REPEAT('x', 1000000)").await;
    assert!(big.is_err(), "riga da 1 MB letta oltre il tetto di 64 KiB");
}

#[tokio::test]
async fn mssql_connect_over_our_stream() {
    install_provider();
    let server = DbServer::get(TestEngine::Mssql);
    let mut config = tiberius::Config::new();
    // Nome per TLS e per il login: mai risolto, il flusso è già aperto.
    config.host("db.example.invalid");
    config.port(server.port());
    config.database(server.database());
    config.authentication(tiberius::AuthMethod::sql_server(
        server.user(),
        server.password(),
    ));
    // Certificato autofirmato del container: qui si prova la forma del
    // flusso, non la verifica TLS.
    config.trust_cert();
    let stream = TcpStream::connect(checked_addr(&server))
        .await
        .expect("TCP verso SQL Server");
    stream.set_nodelay(true).expect("nodelay");
    let mut client = tiberius::Client::connect(config, stream.compat_write())
        .await
        .expect("Client::connect sul flusso nostro");
    let row = client
        .query("SELECT CAST(1 AS int)", &[])
        .await
        .expect("SELECT 1")
        .into_row()
        .await
        .expect("riga")
        .expect("una riga");
    assert_eq!(row.get::<i32, _>(0), Some(1));
}

/// Voce del registro del proxy per credenziali rifiutate.
const REFUSED: &str = "credenziali rifiutate";

/// Proxy SOCKS5 di prova (RFC 1928, autenticazione RFC 1929): accetta solo
/// `user`/`pass`, annota ogni `CONNECT host:porta` (e ogni rifiuto delle
/// credenziali, con la voce `REFUSED`) e inoltra i byte.
async fn socks5_proxy(user: &'static str, pass: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("ascolto del proxy");
    let port = listener.local_addr().expect("porta del proxy").port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                return;
            };
            let log = log.clone();
            tokio::spawn(async move {
                let _ = socks5_session(client, user, pass, log).await;
            });
        }
    });
    (port, seen)
}

async fn socks5_session(
    mut client: TcpStream,
    user: &str,
    pass: &str,
    log: Arc<Mutex<Vec<String>>>,
) -> io::Result<()> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "SOCKS5 non valido");
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    let mut methods = vec![0u8; head[1] as usize];
    client.read_exact(&mut methods).await?;
    if head[0] != 5 || !methods.contains(&2) {
        client.write_all(&[5, 0xff]).await?;
        return Err(bad());
    }
    client.write_all(&[5, 2]).await?;
    // Utente e password.
    let mut ver = [0u8; 2];
    client.read_exact(&mut ver).await?;
    let mut got_user = vec![0u8; ver[1] as usize];
    client.read_exact(&mut got_user).await?;
    let mut plen = [0u8; 1];
    client.read_exact(&mut plen).await?;
    let mut got_pass = vec![0u8; plen[0] as usize];
    client.read_exact(&mut got_pass).await?;
    if got_user != user.as_bytes() || got_pass != pass.as_bytes() {
        log.lock()
            .expect("registro del proxy")
            .push(REFUSED.to_owned());
        client.write_all(&[1, 1]).await?;
        return Err(bad());
    }
    client.write_all(&[1, 0]).await?;
    // Richiesta.
    let mut req = [0u8; 4];
    client.read_exact(&mut req).await?;
    if req[1] != 1 {
        return Err(bad());
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            client.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut n = [0u8; 1];
            client.read_exact(&mut n).await?;
            let mut name = vec![0u8; n[0] as usize];
            client.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| bad())?
        }
        4 => {
            let mut a = [0u8; 16];
            client.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => return Err(bad()),
    };
    let mut p = [0u8; 2];
    client.read_exact(&mut p).await?;
    let port = u16::from_be_bytes(p);
    log.lock()
        .expect("registro del proxy")
        .push(format!("{host}:{port}"));
    // Il proxy risolve (in prova: il primo IPv4) e apre lui la connessione.
    let target = tokio::net::lookup_host((host.as_str(), port))
        .await?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(bad)?;
    let mut upstream = TcpStream::connect(target).await?;
    client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

#[tokio::test]
async fn mongo_socks5_sees_every_member() {
    use mongodb::bson::doc;
    use mongodb::options::{ClientOptions, Socks5Proxy};
    let server = DbServer::get(TestEngine::Mongo);
    let (proxy_port, seen) = socks5_proxy("corsa", "segreto-di-prova").await;

    // L'URI elenca solo l'IP letterale; il replica set annuncia il membro
    // come `localhost:<porta>`: il driver lo scopre da sé.
    let mut options = ClientOptions::parse(server.admin_uri()).await.expect("URI");
    options.server_selection_timeout = Some(Duration::from_secs(10));
    options.socks5_proxy = Some(
        Socks5Proxy::builder()
            .host("127.0.0.1".to_owned())
            .port(proxy_port)
            .authentication(("corsa".to_owned(), "segreto-di-prova".to_owned()))
            .build(),
    );
    let client = mongodb::Client::with_options(options).expect("client");
    let coll = client
        .database(server.database())
        .collection::<mongodb::bson::Document>("prova");
    coll.insert_one(doc! { "n": 1 })
        .await
        .expect("scrittura sul primario");
    let n = coll.count_documents(doc! {}).await.expect("conteggio");
    assert_eq!(n, 1);
    client.shutdown().await;

    let seen_before = seen.lock().expect("registro del proxy").clone();
    let seed = format!("{}:{}", server.host(), server.port());
    let member = format!("localhost:{}", server.port());
    assert!(
        seen_before.contains(&seed),
        "seme non passato dal proxy: {seen_before:?}"
    );
    assert!(
        seen_before.contains(&member),
        "membro annunciato non passato dal proxy: {seen_before:?}"
    );

    // Senza le credenziali giuste il proxy rifiuta e il driver non arriva.
    let mut options = ClientOptions::parse(server.admin_uri()).await.expect("URI");
    options.server_selection_timeout = Some(Duration::from_secs(2));
    options.socks5_proxy = Some(
        Socks5Proxy::builder()
            .host("127.0.0.1".to_owned())
            .port(proxy_port)
            .authentication(("corsa".to_owned(), "sbagliata".to_owned()))
            .build(),
    );
    let client = mongodb::Client::with_options(options).expect("client");
    let refused = client
        .database(server.database())
        .run_command(doc! { "ping": 1 })
        .await;
    // Il fallimento deve venire dal rifiuto del proxy: il driver non trova
    // un server (selezione scaduta), il proxy ha annotato il rifiuto e
    // nessun `CONNECT` nuovo.
    match refused {
        Ok(_) => panic!("proxy attraversato senza le credenziali"),
        Err(e) => assert!(
            matches!(*e.kind, mongodb::error::ErrorKind::ServerSelection { .. }),
            "atteso un errore di selezione del server, ricevuto: {e:?}"
        ),
    }
    let after = seen.lock().expect("registro del proxy").clone();
    assert!(
        after.iter().any(|entry| entry == REFUSED),
        "il proxy non ha rifiutato le credenziali: {after:?}"
    );
    let connects = |log: &[String]| log.iter().filter(|e| *e != REFUSED).count();
    assert_eq!(
        connects(&after),
        connects(&seen_before),
        "CONNECT passato con le credenziali sbagliate: {after:?}"
    );
}

/// Involucro di prova del contatore di byte (§11.4): conta i byte ricevuti e
/// oltre `limit` chiude il flusso con un errore.
struct CountingStream<S> {
    inner: S,
    received: usize,
    limit: usize,
}

impl<S: AsyncRead + Unpin> AsyncRead for CountingStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.received > self.limit {
            return Poll::Ready(Err(io::Error::other("oltre il tetto di byte")));
        }
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            let read = buf.filled().len() - before;
            self.received += read;
            if self.received > self.limit {
                return Poll::Ready(Err(io::Error::other("oltre il tetto di byte")));
            }
        }
        polled
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for CountingStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[tokio::test]
async fn wire_counter_closes_stream() {
    let server = DbServer::get(TestEngine::Postgres);
    let stream = TcpStream::connect(checked_addr(&server))
        .await
        .expect("TCP verso PostgreSQL");
    let counted = CountingStream {
        inner: stream,
        received: 0,
        limit: 256 * 1024,
    };
    let (client, connection) = pg_config(&server)
        .connect_raw(counted, tokio_postgres::NoTls)
        .await
        .expect("connect_raw sul flusso contato");
    let task = tokio::spawn(connection);
    let small = client
        .query_one("SELECT repeat('x', 1000)", &[])
        .await
        .expect("risposta sotto il tetto");
    assert_eq!(small.get::<_, String>(0).len(), 1000);
    let big = client.query_one("SELECT repeat('x', 4000000)", &[]).await;
    assert!(
        big.is_err(),
        "risposta da 4 MB letta oltre il tetto di 256 KiB"
    );
    // La connessione è chiusa: anche la richiesta seguente fallisce.
    assert!(client.query_one("SELECT 1::int4", &[]).await.is_err());
    let ended = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("connessione chiusa");
    assert!(
        matches!(ended, Ok(Err(_))),
        "la connessione deve finire in errore"
    );
}
