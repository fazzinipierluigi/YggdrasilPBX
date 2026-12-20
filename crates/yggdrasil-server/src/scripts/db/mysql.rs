//! MySQL e MariaDB negli script (§11.3, §17, §18.1 della spec dei database).
//!
//! - **Indirizzo letterale**: `mysql_async` apre il socket da sé, quindi
//!   riceve solo un indirizzo già controllato da [`resolve_checked`]
//!   (`ip_or_hostname` con l'IP e `resolved_ips` con lo stesso IP: nessuna
//!   risoluzione del driver) e il nome vero per il TLS con
//!   `with_danger_tls_hostname_override`. Gli indirizzi controllati si
//!   provano nell'ordine.
//! - **Mai il socket Unix**: `prefer_socket(false)` su ogni connessione
//!   (altrimenti il driver legge `@@socket` dal server e si riconnette al
//!   percorso annunciato, fuori dal controllo della §11.1); `socket` e
//!   `prefer_socket` sono rifiutati fra le opzioni della stringa (§12.2).
//! - **Tetto dei pacchetti** (§11.4): il contatore dei byte non si può
//!   mettere (il socket è del driver); al suo posto
//!   `max_allowed_packet(Some(MAX_DB_WIRE_BYTES))`: il decodificatore
//!   rifiuta ogni pacchetto oltre 4 MiB (`network`, connessione chiusa).
//!   Limite noto (§33): il tetto è per pacchetto (una riga), non per
//!   operazione; il totale resta affidato a `max_rows + 1` (anche sul server
//!   con `sql_select_limit`), al tetto dei byte della risposta e al tempo.
//! - **TLS** (il piano viene solo da [`TlsPlan`], Task 6): radici
//!   `webpki-roots` integrate nel driver (non quelle del sistema), più la
//!   radice di prova della `DestinationPolicy` nei test. `VerifyCa` (catena
//!   senza nome): il salto del nome di `mysql_async` 0.37.1
//!   (`with_danger_skip_domain_validation`) non funziona con rustls 0.23.45
//!   (cerca `NotValidForName` nel testo dell'errore, che ora è
//!   `NotValidForNameContext` con un altro testo). Qui una sonda apre una
//!   sessione TLS verso lo stesso indirizzo controllato, legge il
//!   certificato presentato e ne prende un nome (DNS, o IP); la connessione
//!   vera verifica catena **e** quel nome con le radici del driver. Un
//!   certificato diverso nella connessione vera vale solo se firmato da una
//!   radice fidata per quel nome: mai più largo di `verify-ca`.
//! - **Utente** sempre quello della stringa: senza, `invalid_secret` (mai il
//!   predefinito del driver).
//! - Sessione in UTC (`SET time_zone = '+00:00'`). `query` comincia solo
//!   con una parola di lettura (`SELECT`, `WITH`, `SHOW`, `DESCRIBE`/`DESC`,
//!   `EXPLAIN`, `TABLE`, `VALUES`; niente `CALL`, niente commenti
//!   eseguibili), prima di aprire la connessione. Poi sola lettura imposta
//!   dal motore: `SET SESSION TRANSACTION READ ONLY`, `START TRANSACTION
//!   READ ONLY` con un `SAVEPOINT` casuale → enunciato → controllo che la
//!   sessione sia ancora in sola lettura e che il segnaposto ci sia →
//!   sempre `ROLLBACK`, mai `COMMIT`. Una funzione chiamata da una `SELECT`
//!   non può chiudere la transazione (MySQL lo vieta nelle funzioni e nei
//!   trigger). Limite noto: `SELECT … INTO OUTFILE`/`DUMPFILE` scrive file
//!   sul server se l'utente ha il privilegio `FILE` (come per gli altri
//!   motori, l'utente della stringa va creato con i soli permessi
//!   necessari). Per la sessione il tempo massimo del motore
//!   (`max_execution_time` di MySQL, solo `SELECT`; `max_statement_time` di
//!   MariaDB), `sql_select_limit` a `max_rows + 1` e `completion_type = 0`.
//! - `execute` e `batch`: rifiutati prima di aprire la connessione il
//!   controllo delle transazioni, `autocommit`, `completion_type`, i
//!   commenti eseguibili e ogni enunciato che non comincia con una parola
//!   (lexer come quello di MySQL per spazi e commenti). Limite noto: una
//!   procedura (`CALL`) dentro un `batch` che fa `COMMIT` conferma gli
//!   enunciati precedenti; il segnaposto lo rileva, il resto non parte, la
//!   connessione si chiude e il `batch` fallisce con l'indice, ma
//!   l'atomicità di quei passi è persa (sono comunque nell'audit).
//! - `verify-ca`: la sonda interrompe un handshake dopo il TLS. MySQL e
//!   MariaDB contano gli handshake interrotti per host
//!   (`max_connect_errors`) e una connessione riuscita azzera il conto: con
//!   una password sbagliata ripetuta molte volte il database può bloccare
//!   l'indirizzo del centralino. Limite noto.
//! - **Tempo scaduto o caduta**: la connessione si chiude e, se
//!   un'operazione era partita e non è finita, un task a parte manda
//!   `KILL QUERY <id>` su una seconda connessione verso lo stesso indirizzo
//!   controllato, con le stesse opzioni.
//! - Nessun file locale: nessun gestore di `LOAD DATA LOCAL` (il driver
//!   rifiuta la richiesta del server).
//!
//! Nessun testo del driver esce di qui: solo codici, il messaggio del
//! server per `database` e testi nostri per `invalid_request` e
//! `unsupported_type`.

use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mysql_async::consts::{ColumnFlags, ColumnType, StatusFlags};
use mysql_async::prelude::Queryable;
use mysql_async::{Column as MyColumn, Opts, OptsBuilder, Params, SslOpts, Statement};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use serde_json::{Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yggdrasil_heimdall::limits::{DB_CONNECT_TIMEOUT_S, MAX_DB_WIRE_BYTES};

use super::DbFail;
use super::connect::{CheckedTarget, ConnectCtx, DbCode, TlsPlan, open_stream};
use super::uri::DbUri;
use super::value::{
    self, ColType, Column, binary_json, column_names, date_text, float_json, float32_json,
    int_json, time_text,
};
use crate::webhooks::net::DestinationPolicy;

/// Tempo massimo per l'annullamento (`KILL QUERY`) dopo un tempo scaduto.
const CANCEL_WAIT: Duration = Duration::from_secs(2);
/// Tempo massimo per chiudere con garbo la connessione: oltre, il socket
/// si chiude e basta.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// Il tempo del motore supera di poco quello dell'operazione: scade prima
/// il nostro (risposta `timeout`), il motore ferma comunque l'enunciato.
const SERVER_MARGIN: Duration = Duration::from_millis(250);
/// Collazione binaria: una colonna di testo con questo insieme di caratteri
/// è un binario.
const BINARY_CHARSET: u16 = 63;
/// Errori del motore per l'autenticazione: 1045 accesso negato, 1044
/// database negato all'utente, 1698 senza password, 1862 password scaduta.
const AUTH_ERRORS: [u16; 4] = [1045, 1044, 1698, 1862];
/// Scrittura in una transazione di sola lettura (SQLSTATE 25006).
const READ_ONLY_ERROR: u16 = 1792;
/// Tempo del motore finito: 3024 di MySQL, 1969 di MariaDB, 1317 enunciato
/// interrotto (`KILL QUERY`).
const TIMEOUT_ERRORS: [u16; 3] = [3024, 1969, 1317];
/// `SAVEPOINT does not exist`: il segnaposto della transazione non c'è più.
const SAVEPOINT_MISSING: u16 = 1305;
/// Messaggio di `invalid_request` per i parametri con nome.
const NAMED_PARAMS: &str = "parametri con nome (:nome) non ammessi: usa ?";

// -------------------------------------------------------------- errori ----

/// Un errore del driver come codice (§20.1): mai il suo testo, salvo il
/// messaggio del server per `database`.
fn fail_of(error: &mysql_async::Error) -> DbFail {
    match error {
        mysql_async::Error::Server(server) => {
            let code = if AUTH_ERRORS.contains(&server.code) {
                DbCode::Auth
            } else if server.code == READ_ONLY_ERROR {
                DbCode::ReadOnly
            } else if TIMEOUT_ERRORS.contains(&server.code) {
                DbCode::Timeout
            } else {
                return DbFail {
                    code: DbCode::Database,
                    message: Some(server.message.clone()),
                    sqlstate: Some(server.state.clone()),
                    index: None,
                };
            };
            DbFail::code(code)
        }
        mysql_async::Error::Io(mysql_async::IoError::Tls(_)) => DbFail::code(DbCode::Tls),
        mysql_async::Error::Io(mysql_async::IoError::Io(io)) if is_tls_io(io) => {
            DbFail::code(DbCode::Tls)
        }
        mysql_async::Error::Driver(mysql_async::DriverError::NoClientSslFlagFromServer) => {
            DbFail::code(DbCode::Tls)
        }
        // Il driver legge `:nome` come parametro con nome e lo riscrive in
        // `?`: con parametri posizionali l'esecuzione fallisce qui.
        mysql_async::Error::Driver(
            mysql_async::DriverError::Params(_) | mysql_async::DriverError::MixedParams,
        ) => DbFail::invalid(NAMED_PARAMS.to_string()),
        mysql_async::Error::Driver(mysql_async::DriverError::StmtParamsMismatch {
            required,
            supplied,
        }) => DbFail::invalid(format!(
            "numero di parametri sbagliato: attesi {required}, dati {supplied}"
        )),
        _ => DbFail::code(DbCode::Network),
    }
}

/// Un errore di I/O che porta un errore di rustls (handshake, certificato,
/// nome): `tls`, non `network`.
fn is_tls_io(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<rustls::Error>())
}

/// Errore di I/O prima di parlare con il server (indirizzo che non
/// risponde): si prova il prossimo indirizzo controllato.
fn is_unreachable(error: &mysql_async::Error) -> bool {
    matches!(
        error,
        mysql_async::Error::Io(mysql_async::IoError::Io(io)) if !is_tls_io(io)
    )
}

// ------------------------------------------------------------------ TLS ----

/// Accetta ogni certificato e lo conserva (sonda di `VerifyCa`): la
/// verifica vera la fa la connessione seguente, con il nome letto qui.
#[derive(Debug)]
struct Capture {
    provider: Arc<CryptoProvider>,
    seen: Mutex<Option<Vec<u8>>>,
}

impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(end_entity.as_ref().to_vec());
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Un nome per cui il certificato `der` è valido: il primo nome DNS (un
/// jolly `*.x` diventa `verify-ca.x`), altrimenti il primo IP. `None` se il
/// certificato non ne porta (il nome comune non conta per rustls).
fn certificate_name(der: &[u8]) -> Option<String> {
    use x509_parser::extensions::GeneralName;
    let (_, cert) = x509_parser::parse_x509_certificate(der).ok()?;
    let san = cert.subject_alternative_name().ok()??;
    let names = &san.value.general_names;
    let dns = names.iter().find_map(|name| match name {
        GeneralName::DNSName(dns) if !dns.is_empty() => Some(match dns.strip_prefix("*.") {
            Some(rest) => format!("verify-ca.{rest}"),
            None => (*dns).to_string(),
        }),
        _ => None,
    });
    dns.or_else(|| {
        names.iter().find_map(|name| match name {
            GeneralName::IPAddress(bytes) => match bytes.len() {
                4 => <[u8; 4]>::try_from(*bytes)
                    .ok()
                    .map(|b| std::net::Ipv4Addr::from(b).to_string()),
                16 => <[u8; 16]>::try_from(*bytes)
                    .ok()
                    .map(|b| std::net::Ipv6Addr::from(b).to_string()),
                _ => None,
            },
            _ => None,
        })
    })
}

/// Sonda di `VerifyCa`: saluto del server, richiesta TLS del protocollo di
/// MySQL, handshake senza verifica, nome dal certificato presentato.
async fn presented_name(target: &CheckedTarget, deadline: Instant) -> Result<String, DbCode> {
    const CLIENT_LONG_PASSWORD: u32 = 0x0000_0001;
    const CLIENT_PROTOCOL_41: u32 = 0x0000_0200;
    const CLIENT_SSL: u32 = 0x0000_0800;
    const CLIENT_SECURE_CONNECTION: u32 = 0x0000_8000;
    const MAX_GREETING: usize = 16 * 1024;
    let attempt = async {
        let mut stream = open_stream(target, deadline).await?;
        let mut header = [0u8; 4];
        stream
            .read_exact(&mut header)
            .await
            .map_err(|_| DbCode::Network)?;
        let len =
            usize::from(header[0]) | (usize::from(header[1]) << 8) | (usize::from(header[2]) << 16);
        if len == 0 || len > MAX_GREETING {
            return Err(DbCode::Network);
        }
        let mut greeting = vec![0u8; len];
        stream
            .read_exact(&mut greeting)
            .await
            .map_err(|_| DbCode::Network)?;
        // Versione 10, versione del server fino al NUL, id (4), dati di
        // autenticazione (8), riempitivo (1), capacità basse (2).
        if greeting.first() != Some(&10) {
            return Err(DbCode::Network);
        }
        let nul = greeting
            .iter()
            .skip(1)
            .position(|b| *b == 0)
            .ok_or(DbCode::Network)?;
        let at = 1 + nul + 1 + 4 + 8 + 1;
        let caps = greeting.get(at..at + 2).ok_or(DbCode::Network)?;
        if u16::from_le_bytes([caps[0], caps[1]]) & 0x0800 == 0 {
            // Il server non offre TLS: `verify_ca` non si può fare.
            return Err(DbCode::Tls);
        }
        let mut request = vec![32u8, 0, 0, 1];
        let flags =
            CLIENT_LONG_PASSWORD | CLIENT_PROTOCOL_41 | CLIENT_SSL | CLIENT_SECURE_CONNECTION;
        request.extend_from_slice(&flags.to_le_bytes());
        request.extend_from_slice(&(16u32 * 1024 * 1024).to_le_bytes());
        request.push(45); // utf8mb4_general_ci
        request.extend_from_slice(&[0u8; 23]);
        stream
            .write_all(&request)
            .await
            .map_err(|_| DbCode::Network)?;
        let provider = provider();
        let capture = Arc::new(Capture {
            provider: provider.clone(),
            seen: Mutex::new(None),
        });
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| DbCode::Tls)?
            .dangerous()
            .with_custom_certificate_verifier(capture.clone())
            .with_no_client_auth();
        let sni = ServerName::try_from(target.host().to_string()).map_err(|_| DbCode::Tls)?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(sni, stream)
            .await
            .map_err(|_| DbCode::Tls)?;
        drop(tls);
        let der = capture
            .seen
            .lock()
            .ok()
            .and_then(|seen| seen.clone())
            .ok_or(DbCode::Tls)?;
        certificate_name(&der).ok_or(DbCode::Tls)
    };
    tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), attempt)
        .await
        .map_err(|_| DbCode::Timeout)?
}

fn provider() -> Arc<CryptoProvider> {
    CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// Il TLS del driver per un piano: `None` in chiaro. `name` è il nome per
/// SNI e verifica.
fn ssl_opts(plan: TlsPlan, name: &str, policy: &DestinationPolicy) -> Option<SslOpts> {
    let base = SslOpts::default().with_danger_tls_hostname_override(Some(name.to_string()));
    let base = match plan {
        TlsPlan::Disable => return None,
        TlsPlan::Verify | TlsPlan::VerifyCa => base,
        TlsPlan::NoVerify | TlsPlan::Prefer => base.with_danger_accept_invalid_certs(true),
    };
    #[cfg(any(test, feature = "test-fixtures"))]
    if let Some(pem) = &policy.extra_root_pem {
        return Some(base.with_root_certs(vec![pem.to_vec().into()]));
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    let _ = policy;
    Some(base)
}

/// Le opzioni del driver verso un indirizzo controllato, campo per campo.
fn opts_for(addr: SocketAddr, user: &str, uri: &DbUri, ssl: Option<SslOpts>) -> Opts {
    OptsBuilder::default()
        .ip_or_hostname(addr.ip().to_string())
        .resolved_ips(Some(vec![addr.ip()]))
        .tcp_port(addr.port())
        .user(Some(user))
        .pass(uri.password.as_ref().map(|p| p.as_str()))
        .db_name(uri.database.as_deref().filter(|d| !d.is_empty()))
        // Mai il socket Unix annunciato dal server (nota vincolante del
        // Task 1): sempre e solo l'indirizzo controllato.
        .prefer_socket(false)
        // Tetto di ogni pacchetto ricevuto (§11.4).
        .max_allowed_packet(Some(MAX_DB_WIRE_BYTES))
        .ssl_opts(ssl)
        .into()
}

// ---------------------------------------------------------------- valori ----

/// Tipo della colonna (§17.1): `tinyint(1)` resta intero, `BIT(1)` è un
/// booleano, `TIMESTAMP` ha il fuso (la sessione è in UTC), i testi con la
/// collazione binaria sono binari.
fn col_type(column: &MyColumn) -> ColType {
    use ColumnType::*;
    let binary = column.character_set() == BINARY_CHARSET;
    match column.column_type() {
        MYSQL_TYPE_BIT if column.column_length() == 1 => ColType::Bool,
        MYSQL_TYPE_BIT | MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_INT24
        | MYSQL_TYPE_LONG | MYSQL_TYPE_LONGLONG | MYSQL_TYPE_YEAR => ColType::Int,
        MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => ColType::Float,
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => ColType::Decimal,
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => ColType::Date,
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => ColType::Time,
        MYSQL_TYPE_DATETIME | MYSQL_TYPE_DATETIME2 => ColType::Datetime,
        MYSQL_TYPE_TIMESTAMP | MYSQL_TYPE_TIMESTAMP2 => ColType::DatetimeTz,
        MYSQL_TYPE_JSON => ColType::Json,
        MYSQL_TYPE_ENUM | MYSQL_TYPE_SET => ColType::Text,
        MYSQL_TYPE_VARCHAR
        | MYSQL_TYPE_VAR_STRING
        | MYSQL_TYPE_STRING
        | MYSQL_TYPE_TINY_BLOB
        | MYSQL_TYPE_MEDIUM_BLOB
        | MYSQL_TYPE_LONG_BLOB
        | MYSQL_TYPE_BLOB => {
            let flags = column.flags();
            if flags.intersects(ColumnFlags::ENUM_FLAG | ColumnFlags::SET_FLAG) || !binary {
                ColType::Text
            } else {
                ColType::Binary
            }
        }
        _ => ColType::Other,
    }
}

/// Un `TIME` di MySQL: ore oltre 24 e segno (`-838:59:59`).
fn time_value(
    negative: bool,
    days: u32,
    hours: u8,
    minutes: u8,
    seconds: u8,
    micros: u32,
) -> String {
    let total = u64::from(days) * 24 + u64::from(hours);
    let sign = if negative { "-" } else { "" };
    if total < 24 {
        let text = time_text(u8::try_from(total).unwrap_or(0), minutes, seconds, micros);
        return format!("{sign}{text}");
    }
    let base = format!("{sign}{total:02}:{minutes:02}:{seconds:02}");
    if micros == 0 {
        base
    } else {
        format!("{base}.{micros:06}")
    }
}

fn utf8(bytes: Vec<u8>) -> Result<String, ()> {
    String::from_utf8(bytes).map_err(|_| ())
}

/// Un valore non nullo (§17.1); `Err` per un tipo non convertibile.
fn decode(ty: ColType, value: mysql_async::Value) -> Result<Value, ()> {
    use mysql_async::Value as V;
    Ok(match (ty, value) {
        (_, V::NULL) => Value::Null,
        (ColType::Bool, V::Bytes(bytes)) => Value::Bool(bytes.iter().any(|b| *b != 0)),
        (ColType::Bool, V::Int(n)) => Value::Bool(n != 0),
        (ColType::Bool, V::UInt(n)) => Value::Bool(n != 0),
        (ColType::Int, V::Int(n)) => int_json(i128::from(n)),
        (ColType::Int, V::UInt(n)) => int_json(i128::from(n)),
        // `BIT(n)`: intero senza segno in big-endian.
        (ColType::Int, V::Bytes(bytes)) if bytes.len() <= 8 => {
            let n = bytes.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
            int_json(i128::from(n))
        }
        (ColType::Float, V::Float(f)) => float32_json(f),
        (ColType::Float, V::Double(f)) => float_json(f),
        (ColType::Decimal, V::Bytes(bytes)) => Value::String(utf8(bytes)?),
        (ColType::Text, V::Bytes(bytes)) => Value::String(utf8(bytes)?),
        (ColType::Binary, V::Bytes(bytes)) => binary_json(&bytes),
        (ColType::Json, V::Bytes(bytes)) => serde_json::from_slice(&bytes).map_err(|_| ())?,
        (ColType::Date, V::Date(y, m, d, ..)) => Value::String(date_text(i32::from(y), m, d)),
        (ColType::Datetime, V::Date(y, m, d, h, i, s, us)) => Value::String(format!(
            "{}T{}",
            date_text(i32::from(y), m, d),
            time_text(h, i, s, us)
        )),
        (ColType::DatetimeTz, V::Date(y, m, d, h, i, s, us)) => Value::String(format!(
            "{}T{}Z",
            date_text(i32::from(y), m, d),
            time_text(h, i, s, us)
        )),
        (ColType::Time, V::Time(neg, days, h, i, s, us)) => {
            Value::String(time_value(neg, days, h, i, s, us))
        }
        // Un numero in una colonna di tipo generico: vale il valore.
        (_, V::Int(n)) => int_json(i128::from(n)),
        (_, V::UInt(n)) => int_json(i128::from(n)),
        (_, V::Double(f)) => float_json(f),
        _ => return Err(()),
    })
}

fn columns_of(columns: &[MyColumn]) -> Result<Vec<Column>, DbFail> {
    let raw: Vec<Option<String>> = columns
        .iter()
        .map(|c| Some(c.name_str().into_owned()))
        .collect();
    let names =
        column_names(&raw).map_err(|_| DbFail::invalid(value::DUPLICATE_COLUMNS.to_string()))?;
    Ok(names
        .into_iter()
        .zip(columns)
        .map(|(name, column)| Column {
            name,
            ty: col_type(column),
        })
        .collect())
}

fn row_json(row: mysql_async::Row, columns: &[Column]) -> Result<Map<String, Value>, DbFail> {
    let mut out = Map::new();
    // `unwrap_raw` e non `unwrap`, che va in panico su una colonna già
    // presa: qui nessuna lo è, e una assente diventa un errore di rete.
    for (column, value) in columns.iter().zip(row.unwrap_raw()) {
        let value = value.ok_or(DbFail::code(DbCode::Network))?;
        let value = decode(column.ty, value).map_err(|()| DbFail {
            code: DbCode::UnsupportedType,
            message: Some(format!(
                "tipo non convertibile nella colonna {}",
                column.name
            )),
            sqlstate: None,
            index: None,
        })?;
        out.insert(column.name.clone(), value);
    }
    Ok(out)
}

// ------------------------------------------------------------ parametri ----

/// Parametri pronti per il driver (§17.3). `Debug` senza i valori.
pub(crate) struct MyParams(Params);

impl fmt::Debug for MyParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MyParams(***)")
    }
}

/// Un valore JSON come parametro (§17.3): `null`, booleano, intero entro
/// ±(2⁵³ − 1) a 64 bit, altro numero `double`, testo, oggetto o lista come
/// testo JSON. Il motore converte verso il tipo della colonna.
fn param_of(value: &Value) -> mysql_async::Value {
    use mysql_async::Value as V;
    match value {
        Value::Null => V::NULL,
        Value::Bool(b) => V::Int(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) if i128::from(i).abs() <= value::MAX_SAFE_INT => V::Int(i),
            _ => V::Double(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => V::Bytes(text.as_bytes().to_vec()),
        other => V::Bytes(other.to_string().into_bytes()),
    }
}

/// I parametri della richiesta per l'enunciato preparato: numero diverso →
/// `invalid_request`.
fn params_for(statement: &Statement, params: &[Value]) -> Result<MyParams, DbFail> {
    let wanted = usize::from(statement.num_params());
    if wanted != params.len() {
        return Err(DbFail::invalid(format!(
            "numero di parametri sbagliato: attesi {wanted}, dati {}",
            params.len()
        )));
    }
    if params.is_empty() {
        return Ok(MyParams(Params::Empty));
    }
    Ok(MyParams(Params::Positional(
        params.iter().map(param_of).collect(),
    )))
}

// ------------------------------------------------------------ transazioni ----

/// Messaggio di `invalid_request` per il controllo delle transazioni.
const TRANSACTION_CONTROL: &str =
    "controllo delle transazioni non ammesso: per più scritture insieme usa db.batch";
/// Messaggio di `invalid_request` per i commenti eseguibili.
const EXECUTABLE_COMMENT: &str = "commenti eseguibili (/*! */) non ammessi";

/// Messaggio di `invalid_request` per un enunciato che non comincia con una
/// parola.
const UNRECOGNIZED: &str = "enunciato non riconosciuto: deve cominciare con una parola chiave";
/// Le parole con cui può cominciare l'enunciato di `query`.
const READ_WORDS: [&str; 8] = [
    "SELECT", "WITH", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "TABLE", "VALUES",
];
/// Messaggio di `invalid_request` per una `query` che non è una lettura.
const NOT_A_READ: &str = "query ammette solo letture (SELECT, WITH, SHOW, DESCRIBE, EXPLAIN, \
                          TABLE, VALUES): per scrivere usa db.execute";

/// Solo per i test della difesa a valle: salta il controllo delle parole
/// (non quello dei commenti eseguibili), così un enunciato rifiutato arriva
/// al server.
#[cfg(feature = "test-fixtures")]
static BYPASS_KEYWORD_CHECK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Solo per i test (nextest: un processo per test): vedi
/// [`BYPASS_KEYWORD_CHECK`].
#[cfg(feature = "test-fixtures")]
pub fn bypass_mysql_keyword_check(on: bool) {
    BYPASS_KEYWORD_CHECK.store(on, std::sync::atomic::Ordering::SeqCst);
}

fn keyword_check_bypassed() -> bool {
    #[cfg(feature = "test-fixtures")]
    {
        BYPASS_KEYWORD_CHECK.load(std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(feature = "test-fixtures"))]
    {
        false
    }
}

/// Spazio per il lexer di MySQL (`my_isspace`): spazio, `\t`, `\n`, `\v`,
/// `\f`, `\r`.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Le prime `n` parole dell'enunciato in maiuscolo, saltando spazi (come il
/// lexer di MySQL), `;` (enunciati vuoti) e commenti (`#`, `/* */` e `--`
/// seguito da uno spazio o da un carattere di controllo; quelli di riga
/// finiscono solo a `\n`). Una parola è una sequenza di lettere, cifre,
/// `_`, `@` e `.`; altro carattere ferma la lettura (e i chiamanti
/// rifiutano un enunciato senza parole).
fn leading_words(sql: &str, n: usize) -> Vec<String> {
    let bytes = sql.as_bytes();
    let mut at = 0;
    let mut words = Vec::new();
    while at < bytes.len() && words.len() < n {
        let rest = &bytes[at..];
        if is_space(rest[0]) || rest[0] == b';' {
            // Spazi ed enunciati vuoti prima della parola (`;COMMIT`).
            at += 1;
        } else if rest.starts_with(b"/*") {
            at = sql[at + 2..]
                .find("*/")
                .map_or(bytes.len(), |end| at + 2 + end + 2);
        } else if rest[0] == b'#'
            || (rest.starts_with(b"--")
                && rest
                    .get(2)
                    .is_none_or(|b| is_space(*b) || b.is_ascii_control()))
        {
            // Il commento di riga finisce solo a `\n` (o alla fine), come
            // in `MY_LEX_COMMENT`: un `\r` resta dentro il commento.
            at = sql[at..].find('\n').map_or(bytes.len(), |end| at + end + 1);
        } else {
            let len = rest
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'@' | b'.'))
                .count();
            if len == 0 {
                break;
            }
            words.push(sql[at..at + len].to_ascii_uppercase());
            at += len;
        }
    }
    words
}

/// Un enunciato di `execute` o `batch` che controlla le transazioni (fuori
/// da questo pezzo: nessuna transazione interattiva, §16.5) o porta un
/// commento eseguibile (`/*! */`, `/*M! */`: testo che il motore esegue e
/// che qui non si vedrebbe) → `invalid_request`.
pub(crate) fn check_statement(sql: &str) -> Result<(), DbFail> {
    let lower = refuse_executable(sql)?;
    if keyword_check_bypassed() {
        return Ok(());
    }
    let words = leading_words(sql, 3);
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    let control = match word(0) {
        // Primo carattere sconosciuto: fail closed.
        "" => return Err(DbFail::invalid(UNRECOGNIZED.to_string())),
        "BEGIN" | "START" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "XA" | "LOCK"
        | "UNLOCK" => true,
        "SET" => {
            word(1) == "TRANSACTION"
                || (matches!(word(1), "SESSION" | "GLOBAL" | "LOCAL")
                    && word(2) == "TRANSACTION")
                // `SET STATEMENT … FOR <enunciato>` di MariaDB.
                || word(1) == "STATEMENT"
                || lower.contains("autocommit")
                // `completion_type` cambia il significato del `COMMIT`.
                || lower.contains("completion_type")
        }
        _ => false,
    };
    if control {
        return Err(DbFail::invalid(TRANSACTION_CONTROL.to_string()));
    }
    Ok(())
}

/// Un commento eseguibile (`/*! */`, `/*M! */`) ovunque nel testo →
/// `invalid_request`; altrimenti il testo in minuscolo.
fn refuse_executable(sql: &str) -> Result<String, DbFail> {
    let lower = sql.to_ascii_lowercase();
    if lower.contains("/*!") || lower.contains("/*m!") {
        return Err(DbFail::invalid(EXECUTABLE_COMMENT.to_string()));
    }
    Ok(lower)
}

/// L'enunciato di `query` (§18.1): comincia con una parola di lettura
/// ([`READ_WORDS`]), niente commenti eseguibili. `CALL` e ogni altra parola
/// → `invalid_request`: una procedura può chiudere la transazione in sola
/// lettura e aprirne una in scrittura.
pub(crate) fn check_query(sql: &str) -> Result<(), DbFail> {
    refuse_executable(sql)?;
    if keyword_check_bypassed() {
        return Ok(());
    }
    let words = leading_words(sql, 1);
    if words
        .first()
        .is_some_and(|word| READ_WORDS.contains(&word.as_str()))
    {
        Ok(())
    } else {
        Err(DbFail::invalid(NOT_A_READ.to_string()))
    }
}

/// [`check_statement`] per ogni enunciato di un `batch`, con l'indice: si
/// chiama anche prima dell'audit, così un `batch` rifiutato non lascia voci.
pub(crate) fn check_batch(statements: &[(&str, &[Value])]) -> Result<(), DbFail> {
    for (index, (sql, _)) in statements.iter().enumerate() {
        check_statement(sql).map_err(|mut fail| {
            fail.index = u32::try_from(index).ok();
            fail
        })?;
    }
    Ok(())
}

/// Un segnaposto casuale per `SAVEPOINT`.
fn new_marker() -> String {
    format!("ygg_{:016x}", rand::random::<u64>())
}

/// Ancora la transazione con il segnaposto `marker`? Se un enunciato (una
/// procedura) l'ha chiusa, il segnaposto non c'è più (1305); un altro
/// errore è un errore.
async fn same_transaction(conn: &mut mysql_async::Conn, marker: &str) -> Result<bool, DbFail> {
    match conn
        .query_drop(format!("RELEASE SAVEPOINT {marker}; SAVEPOINT {marker}"))
        .await
    {
        Ok(()) => Ok(true),
        Err(mysql_async::Error::Server(error)) if error.code == SAVEPOINT_MISSING => Ok(false),
        Err(error) => Err(fail_of(&error)),
    }
}

/// Come è finita un'operazione con una transazione.
enum Ended {
    /// Errore ordinario (transazione già annullata).
    Fail(DbFail),
    /// La transazione dell'operazione non è più quella aperta da noi
    /// (indice dell'enunciato del `batch`, se c'è).
    Broken(Option<u32>),
}

/// Il server dice che una transazione è aperta (stato dell'ultimo `OK`).
fn in_transaction(conn: &mysql_async::Conn) -> bool {
    conn.last_ok_packet().is_some_and(|ok| {
        ok.status_flags()
            .contains(StatusFlags::SERVER_STATUS_IN_TRANS)
    })
}

// ------------------------------------------------------------ connessione ----

/// Il risultato di `query` prima della maschera.
pub(crate) struct QueryOut {
    pub columns: Vec<Column>,
    pub rows: Vec<Map<String, Value>>,
    pub truncated: bool,
}

/// Una connessione a MySQL o MariaDB di una corsa.
pub(crate) struct MyConn {
    conn: Option<mysql_async::Conn>,
    /// Le opzioni della connessione riuscita (indirizzo controllato, TLS):
    /// servono all'annullamento. Contengono la password: mai in `Debug`.
    opts: Opts,
    id: u32,
    mariadb: bool,
    /// Un'operazione è partita e non è finita (futuro caduto a metà): alla
    /// chiusura si annulla sul server. Si azzera quando la risposta del
    /// server è arrivata (anche d'errore), mai prima.
    in_flight: bool,
}

impl fmt::Debug for MyConn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MyConn")
            .field("open", &self.conn.is_some())
            .field("mariadb", &self.mariadb)
            .field("in_flight", &self.in_flight)
            .finish_non_exhaustive()
    }
}

/// Una connessione del driver verso un indirizzo, entro `until`.
async fn connect_one(opts: Opts, until: Instant) -> Result<mysql_async::Conn, ConnectFail> {
    match tokio::time::timeout_at(
        tokio::time::Instant::from_std(until),
        mysql_async::Conn::new(opts),
    )
    .await
    {
        Ok(Ok(conn)) => Ok(conn),
        Ok(Err(error)) => Err(ConnectFail::Driver(error)),
        Err(_) => Err(ConnectFail::Timeout),
    }
}

enum ConnectFail {
    Driver(mysql_async::Error),
    Timeout,
}

impl MyConn {
    /// Apre la connessione verso gli indirizzi controllati, nell'ordine:
    /// utente e password della stringa, TLS del piano, sessione in UTC.
    /// Connessione e autenticazione entro `min(3 s, deadline)` per
    /// indirizzo (il driver non separa il TCP dall'handshake).
    pub(crate) async fn open(
        target: &CheckedTarget,
        uri: &DbUri,
        plan: TlsPlan,
        ctx: &ConnectCtx,
        deadline: Instant,
    ) -> Result<MyConn, DbFail> {
        let Some(user) = uri.username.as_deref().filter(|u| !u.is_empty()) else {
            return Err(DbFail::code(DbCode::InvalidSecret));
        };
        let name = match plan {
            TlsPlan::VerifyCa => presented_name(target, deadline).await?,
            _ => target.host().to_string(),
        };
        let ssl = ssl_opts(plan, &name, &ctx.policy);
        if ssl.is_some() && CryptoProvider::get_default().is_none() {
            // Il driver usa il provider di processo (`ClientConfig::builder`):
            // senza, andrebbe in panico. È lo stesso che installa il server.
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        }
        let mut outcome = DbFail::code(DbCode::Blocked);
        for addr in target.addrs() {
            let until = deadline.min(Instant::now() + Duration::from_secs(DB_CONNECT_TIMEOUT_S));
            let opts = opts_for(*addr, user, uri, ssl.clone());
            let attempt = match connect_one(opts.clone(), until).await {
                // «Se offerto»: il server non parla TLS, si riprova in chiaro.
                Err(ConnectFail::Driver(mysql_async::Error::Driver(
                    mysql_async::DriverError::NoClientSslFlagFromServer,
                ))) if plan == TlsPlan::Prefer => {
                    let plain = opts_for(*addr, user, uri, None);
                    connect_one(plain.clone(), until)
                        .await
                        .map(|conn| (conn, plain))
                }
                other => other.map(|conn| (conn, opts)),
            };
            match attempt {
                Ok((conn, opts)) => return MyConn::session(conn, opts).await,
                Err(ConnectFail::Timeout) => return Err(DbFail::code(DbCode::Timeout)),
                Err(ConnectFail::Driver(error)) if is_unreachable(&error) => {
                    tracing::debug!("database: connessione non riuscita");
                    outcome = DbFail::code(DbCode::Network);
                }
                Err(ConnectFail::Driver(error)) => return Err(fail_of(&error)),
            }
        }
        Err(outcome)
    }

    async fn session(mut conn: mysql_async::Conn, opts: Opts) -> Result<MyConn, DbFail> {
        let setup = async {
            conn.query_drop("SET time_zone = '+00:00'").await?;
            conn.query_first::<String, _>("SELECT @@version").await
        };
        match setup.await {
            Ok(version) => Ok(MyConn {
                id: conn.id(),
                conn: Some(conn),
                opts,
                mariadb: version.is_some_and(|v| v.contains("MariaDB")),
                in_flight: false,
            }),
            Err(error) => {
                let fail = fail_of(&error);
                drop(conn);
                Err(fail)
            }
        }
    }

    /// Le impostazioni di sessione di un'operazione: sola lettura o lettura
    /// e scrittura, tempo del motore, righe al più (solo `query`).
    fn session_sql(&self, read_only: bool, until: Instant, rows: Option<usize>) -> String {
        let time = until.saturating_duration_since(Instant::now()) + SERVER_MARGIN;
        let mode = if read_only { "READ ONLY" } else { "READ WRITE" };
        let limit = if self.mariadb {
            format!("max_statement_time = {:.3}", time.as_secs_f64())
        } else {
            format!("max_execution_time = {}", time.as_millis())
        };
        let rows = rows.map_or_else(
            || "sql_select_limit = DEFAULT".to_string(),
            |n| format!("sql_select_limit = {n}"),
        );
        format!(
            "SET SESSION TRANSACTION {mode}; \
             SET SESSION {limit}, SESSION {rows}, SESSION completion_type = 0"
        )
    }

    /// `query` (§18.1): solo le parole di lettura ([`check_query`]);
    /// sessione e transazione in sola lettura con un segnaposto, enunciato
    /// preparato, lettura fino a `max_rows + 1` righe, controllo del
    /// segnaposto e sempre `ROLLBACK`, mai `COMMIT`: ciò che un enunciato
    /// riuscisse a scrivere nella transazione si annulla. Segnaposto sparito
    /// (transazione chiusa e riaperta) → chiusura e `read_only`.
    /// `max_bytes` è il tetto della risposta: oltre, `too_large`.
    pub(crate) async fn query(
        &mut self,
        sql: &str,
        params: &[Value],
        max_rows: usize,
        max_bytes: usize,
        until: Instant,
    ) -> Result<QueryOut, DbFail> {
        check_query(sql)?;
        let marker = new_marker();
        let session = format!(
            "{}; START TRANSACTION READ ONLY; SAVEPOINT {marker}",
            self.session_sql(true, until, Some(max_rows + 1))
        );
        let mariadb = self.mariadb;
        let conn = self.conn.as_mut().ok_or(DbFail::code(DbCode::Network))?;
        self.in_flight = true;
        let outcome = async {
            conn.query_drop(session)
                .await
                .map_err(|e| Ended::Fail(fail_of(&e)))?;
            let result = read_rows(conn, sql, params, max_rows, max_bytes, mariadb).await;
            let same = match &result {
                Ok(_) => same_transaction(conn, &marker).await,
                Err(_) => Ok(true),
            };
            conn.query_drop("ROLLBACK")
                .await
                .map_err(|e| Ended::Fail(fail_of(&e)))?;
            if !same.map_err(Ended::Fail)? {
                return Err(Ended::Broken(None));
            }
            result.map_err(Ended::Fail)
        }
        .await;
        // Risposta arrivata, anche se d'errore: nulla da annullare.
        self.in_flight = false;
        match outcome {
            Ok(out) => Ok(out),
            Err(Ended::Fail(fail)) => Err(fail),
            Err(Ended::Broken(_)) => {
                tracing::warn!("database: una query ha chiuso la transazione in sola lettura");
                self.close();
                Err(DbFail::code(DbCode::ReadOnly))
            }
        }
    }

    /// Enunciato preparato (sessione in lettura e scrittura) con i
    /// parametri, pronto da eseguire dopo l'audit. Un controllo delle
    /// transazioni → `invalid_request` prima di mandare un byte.
    pub(crate) async fn prepare(
        &mut self,
        sql: &str,
        params: &[Value],
        until: Instant,
    ) -> Result<(Statement, MyParams), DbFail> {
        check_statement(sql)?;
        let session = self.session_sql(false, until, None);
        let conn = self.conn.as_mut().ok_or(DbFail::code(DbCode::Network))?;
        self.in_flight = true;
        let result = async {
            conn.query_drop(session).await.map_err(|e| fail_of(&e))?;
            let statement = conn.prep(sql).await.map_err(|e| fail_of(&e))?;
            let converted = params_for(&statement, params)?;
            Ok((statement, converted))
        }
        .await;
        self.in_flight = false;
        result
    }

    /// `execute` di un enunciato già preparato (l'audit è già scritto).
    /// Una transazione rimasta aperta (una procedura che la apre) si
    /// annulla, la connessione si chiude e la risposta è `invalid_request`.
    pub(crate) async fn execute(
        &mut self,
        statement: &Statement,
        params: MyParams,
    ) -> Result<u64, DbFail> {
        let conn = self.conn.as_mut().ok_or(DbFail::code(DbCode::Network))?;
        self.in_flight = true;
        let result = conn.exec_drop(statement, params.0).await;
        self.in_flight = false;
        result.map_err(|e| fail_of(&e))?;
        let affected = conn.affected_rows();
        if in_transaction(conn) {
            return Err(self.left_open().await);
        }
        Ok(affected)
    }

    /// `batch` (§16.5): una transazione, `ROLLBACK` al primo errore con
    /// l'indice dell'enunciato. I controlli delle transazioni si rifiutano
    /// tutti prima di mandare un byte; dopo ogni enunciato un segnaposto
    /// controlla che la transazione sia ancora la stessa.
    pub(crate) async fn batch(
        &mut self,
        statements: &[(&str, &[Value])],
        until: Instant,
    ) -> Result<Vec<u64>, DbFail> {
        check_batch(statements)?;
        // Segnaposto della transazione del `batch`: se un enunciato (una
        // procedura) la chiude e ne apre un'altra, il segnaposto non c'è più.
        let marker = new_marker();
        let session = format!(
            "{}; START TRANSACTION; SAVEPOINT {marker}",
            self.session_sql(false, until, None)
        );
        let conn = self.conn.as_mut().ok_or(DbFail::code(DbCode::Network))?;
        self.in_flight = true;
        let outcome = async {
            conn.query_drop(session)
                .await
                .map_err(|e| Ended::Fail(fail_of(&e)))?;
            let mut affected = Vec::with_capacity(statements.len());
            for (index, (sql, params)) in statements.iter().enumerate() {
                let index = u32::try_from(index).ok();
                let step = async {
                    let statement = conn.prep(*sql).await.map_err(|e| fail_of(&e))?;
                    let converted = params_for(&statement, params)?;
                    conn.exec_drop(&statement, converted.0)
                        .await
                        .map_err(|e| fail_of(&e))?;
                    Ok::<u64, DbFail>(conn.affected_rows())
                };
                match step.await {
                    Ok(n) => affected.push(n),
                    Err(mut fail) => {
                        fail.index = index;
                        conn.query_drop("ROLLBACK")
                            .await
                            .map_err(|e| Ended::Fail(fail_of(&e)))?;
                        return Err(Ended::Fail(fail));
                    }
                }
                // Ancora la stessa transazione? Altrimenti l'atomicità è
                // rotta: annullamento, chiusura, `batch` fallito.
                let same = in_transaction(conn)
                    && same_transaction(conn, &marker).await.map_err(Ended::Fail)?;
                if !same {
                    return Err(Ended::Broken(index));
                }
            }
            conn.query_drop("COMMIT")
                .await
                .map_err(|e| Ended::Fail(fail_of(&e)))?;
            if in_transaction(conn) {
                return Err(Ended::Broken(None));
            }
            Ok(affected)
        }
        .await;
        // Risposta arrivata, anche se d'errore: nulla da annullare.
        self.in_flight = false;
        match outcome {
            Ok(affected) => Ok(affected),
            Err(Ended::Fail(fail)) => Err(fail),
            Err(Ended::Broken(index)) => {
                let mut fail = self.left_open().await;
                fail.index = index;
                Err(fail)
            }
        }
    }

    /// Dopo una scrittura che ha lasciato aperta una transazione, o un
    /// enunciato di `batch` che ha chiuso quella del `batch`: `ROLLBACK`,
    /// chiusura (la prossima operazione riapre, contata) e
    /// `invalid_request`.
    async fn left_open(&mut self) -> DbFail {
        tracing::warn!("database: una scrittura ha lasciato aperta una transazione");
        if let Some(conn) = self.conn.as_mut() {
            let _ = conn.query_drop("ROLLBACK").await;
        }
        self.close();
        DbFail::invalid(TRANSACTION_CONTROL.to_string())
    }

    /// La connessione è aperta (non chiusa dopo una transazione rimasta
    /// aperta).
    pub(crate) fn is_open(&self) -> bool {
        self.conn.is_some()
    }

    /// Chiude la connessione. Se un'operazione era partita e non è finita
    /// (tempo scaduto, corsa caduta), un task a parte manda `KILL QUERY` su
    /// una seconda connessione con le stesse opzioni (stesso indirizzo
    /// controllato, stesso TLS), al più [`CANCEL_WAIT`]; la connessione si
    /// chiude con `COM_QUIT` al più in [`CLOSE_WAIT`], poi il socket cade.
    pub(crate) fn close(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            // Senza runtime il socket cade con la connessione.
            return;
        };
        if self.in_flight {
            self.in_flight = false;
            runtime.spawn(kill_query(self.opts.clone(), self.id));
        }
        runtime.spawn(async move {
            let _ = tokio::time::timeout(CLOSE_WAIT, conn.disconnect()).await;
        });
    }
}

impl Drop for MyConn {
    fn drop(&mut self) {
        self.close();
    }
}

/// Legge il primo insieme di risultati fino a `max_rows + 1` righe; un
/// secondo insieme con colonne → `invalid_request` (§20.1). Prima della
/// fine controlla che la sessione sia ancora in sola lettura.
async fn read_rows(
    conn: &mut mysql_async::Conn,
    sql: &str,
    params: &[Value],
    max_rows: usize,
    max_bytes: usize,
    mariadb: bool,
) -> Result<QueryOut, DbFail> {
    let statement = conn.prep(sql).await.map_err(|e| fail_of(&e))?;
    let columns = columns_of(&statement.columns())?;
    let converted = params_for(&statement, params)?;
    let mut result = conn
        .exec_iter(&statement, converted.0)
        .await
        .map_err(|e| fail_of(&e))?;
    // I tipi veri sono quelli del risultato: quelli della preparazione non
    // conoscono i segnaposto (`SELECT ? AS x`).
    let columns = match result.columns() {
        Some(actual) if !actual.is_empty() => columns_of(&actual)?,
        _ => columns,
    };
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut bytes = 0usize;
    let mut ended = false;
    while let Some(row) = result.next().await.map_err(|e| fail_of(&e))? {
        if rows.len() == max_rows {
            truncated = true;
            break;
        }
        let object = row_json(row, &columns)?;
        bytes += serde_json::to_vec(&object).map_or(0, |v| v.len());
        if bytes > max_bytes {
            return Err(DbFail::code(DbCode::TooLarge));
        }
        rows.push(object);
    }
    if !truncated {
        ended = true;
    }
    let second = ended && !result.is_empty() && !result.columns_ref().is_empty();
    result.drop_result().await.map_err(|e| fail_of(&e))?;
    if second {
        return Err(DbFail::invalid(
            "più insiemi di risultati: query ne restituisce uno".to_string(),
        ));
    }
    // Una procedura che ha rimesso la sessione in lettura e scrittura: la
    // sola lettura non vale più (§18.1).
    let variable = if mariadb {
        "SELECT @@session.tx_read_only"
    } else {
        "SELECT @@session.transaction_read_only"
    };
    let read_only: Option<i64> = conn.query_first(variable).await.map_err(|e| fail_of(&e))?;
    if read_only != Some(1) {
        tracing::warn!("database: sessione uscita dalla sola lettura durante una query");
        return Err(DbFail::code(DbCode::ReadOnly));
    }
    Ok(QueryOut {
        columns,
        rows,
        truncated,
    })
}

/// `KILL QUERY <id>` su una connessione nuova con le stesse opzioni.
async fn kill_query(opts: Opts, id: u32) {
    let attempt = async {
        let mut conn = mysql_async::Conn::new(opts).await.ok()?;
        let _ = conn.query_drop(format!("KILL QUERY {id}")).await;
        let _ = conn.disconnect().await;
        Some(())
    };
    if tokio::time::timeout(CANCEL_WAIT, attempt).await.is_err() {
        tracing::debug!("database: annullamento non mandato in tempo");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn params_follow_the_spec() {
        use mysql_async::Value as V;
        assert_eq!(param_of(&json!(null)), V::NULL);
        assert_eq!(param_of(&json!(true)), V::Int(1));
        assert_eq!(
            param_of(&json!(9_007_199_254_740_991_i64)),
            V::Int(9_007_199_254_740_991)
        );
        assert_eq!(
            param_of(&json!(9_007_199_254_740_993_i64)),
            V::Double(9_007_199_254_740_992.0)
        );
        assert_eq!(param_of(&json!(1.5)), V::Double(1.5));
        assert_eq!(param_of(&json!("x")), V::Bytes(b"x".to_vec()));
        assert_eq!(
            param_of(&json!({ "a": 1 })),
            V::Bytes(br#"{"a":1}"#.to_vec())
        );
        assert_eq!(format!("{:?}", MyParams(Params::Empty)), "MyParams(***)");
    }

    #[test]
    fn transaction_control_is_refused() {
        for sql in [
            "BEGIN",
            "  start transaction",
            "/* nota */ COMMIT",
            "-- riga\nROLLBACK",
            "# riga\nSAVEPOINT a",
            "RELEASE SAVEPOINT a",
            "XA START 'x'",
            "SET TRANSACTION READ WRITE",
            "set session transaction read write",
            "SET autocommit = 0",
            "SET @@session.autocommit = 0",
            "LOCK TABLES t WRITE",
            "UNLOCK TABLES",
            "SET STATEMENT max_statement_time=1 FOR COMMIT",
            ";COMMIT",
            " ; ;begin",
            "#\rINSERT\nCOMMIT",
            "-- \rINSERT\nBEGIN",
            "\x0BCOMMIT",
            "\x0C\tBEGIN",
            "--\x01x\nCOMMIT",
            "--\x7F\nCOMMIT",
            "SET completion_type = 1",
        ] {
            let fail = check_statement(sql).unwrap_err();
            assert_eq!(fail.code, DbCode::InvalidRequest, "{sql}");
            assert_eq!(fail.message.as_deref(), Some(TRANSACTION_CONTROL), "{sql}");
        }
        for sql in [
            "/*!COMMIT*/",
            "INSERT INTO t /*!50000 VALUES (1) */",
            "/*M! COMMIT */",
        ] {
            let fail = check_statement(sql).unwrap_err();
            assert_eq!(fail.message.as_deref(), Some(EXECUTABLE_COMMENT), "{sql}");
        }
        for sql in [
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 'BEGIN'",
            "SET @x = 1",
            "CALL p()",
            "/* COMMIT */ DELETE FROM t",
        ] {
            assert!(check_statement(sql).is_ok(), "{sql}");
        }
        // Per il server `\r` non chiude il commento di riga: tutto commento.
        for sql in [
            "--1\nDELETE FROM t",
            "\u{a0}COMMIT",
            "",
            "(SELECT 1)",
            "-- x\rROLLBACK",
            "#x\rCOMMIT",
        ] {
            let fail = check_statement(sql).unwrap_err();
            assert_eq!(fail.message.as_deref(), Some(UNRECOGNIZED), "{sql:?}");
        }
        assert_eq!(
            leading_words("/* a */ -- b\n# c\n set  Session x", 3),
            ["SET", "SESSION", "X"]
        );
    }

    #[test]
    fn query_accepts_only_reads() {
        for sql in [
            "SELECT 1",
            "  with x AS (SELECT 1) SELECT * FROM x",
            "SHOW TABLES",
            "describe t",
            "DESC t",
            "EXPLAIN SELECT 1",
            "TABLE t",
            "VALUES ROW(1)",
            "/* nota */ -- x\n\x0Bselect 1",
        ] {
            assert!(check_query(sql).is_ok(), "{sql:?}");
        }
        for sql in [
            "CALL p()",
            "INSERT INTO t VALUES (1)",
            "SET SESSION TRANSACTION READ WRITE",
            "KILL 1",
            "DO 1",
            "(SELECT 1)",
            "",
            "\x0BCALL p()",
            "--\x01\nCALL p()",
            "#\rSELECT\nCALL p()",
            "-- \rSELECT\nCALL p()",
        ] {
            let fail = check_query(sql).unwrap_err();
            assert_eq!(fail.message.as_deref(), Some(NOT_A_READ), "{sql:?}");
        }
        for sql in ["SELECT /*!50000 1 */", "/*M! CALL p() */ SELECT 1"] {
            let fail = check_query(sql).unwrap_err();
            assert_eq!(fail.message.as_deref(), Some(EXECUTABLE_COMMENT), "{sql:?}");
        }
    }

    #[test]
    fn time_beyond_a_day() {
        assert_eq!(time_value(false, 0, 10, 20, 30, 0), "10:20:30");
        assert_eq!(time_value(true, 34, 22, 59, 59, 0), "-838:59:59");
        assert_eq!(time_value(false, 1, 0, 0, 0, 5), "24:00:00.000005");
    }

    #[test]
    fn opts_never_use_the_server_socket() {
        let uri =
            super::super::uri::parse("mysql://crm:pw@db.example.com:3307/gestionale").unwrap();
        let addr: SocketAddr = "203.0.113.7:3307".parse().unwrap();
        let ssl = ssl_opts(
            TlsPlan::Verify,
            "db.example.com",
            &DestinationPolicy::default(),
        );
        let opts = opts_for(addr, "crm", &uri, ssl);
        assert!(!opts.prefer_socket());
        assert!(opts.socket().is_none());
        assert_eq!(opts.max_allowed_packet(), Some(MAX_DB_WIRE_BYTES));
        assert_eq!(opts.ip_or_hostname(), "203.0.113.7");
        assert_eq!(opts.tcp_port(), 3307);
        assert_eq!(opts.user(), Some("crm"));
        assert_eq!(opts.db_name(), Some("gestionale"));
        let tls = opts.ssl_opts().unwrap();
        assert_eq!(tls.tls_hostname_override(), Some("db.example.com"));
        assert!(!tls.accept_invalid_certs());
        assert!(!tls.skip_domain_validation());
    }
}
