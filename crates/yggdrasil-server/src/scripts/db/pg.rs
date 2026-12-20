//! PostgreSQL negli script (§11.3, §17, §18.1 della spec dei database).
//!
//! - **Flusso nostro**: il TCP lo apre [`connect::open_stream`] verso un
//!   indirizzo controllato, avvolto nel contatore dei byte ricevuti, e
//!   arriva a `Config::connect_raw`: il driver non risolve né apre nulla.
//!   L'annullamento allo scadere del tempo usa `cancel_query_raw` con un
//!   secondo flusso aperto allo stesso modo, verso gli stessi indirizzi.
//! - **TLS** (P9): adattatore `TlsConnect` sopra `tokio-rustls` con le
//!   radici del sistema (come i webhook) più la radice di prova della
//!   `DestinationPolicy`; il nome per SNI e verifica è l'host della stringa.
//!   La modalità la decide [`TlsPlan`] (Task 6): verifica completa,
//!   `VerifyCa` (catena senza nome, solo verso un interno o locale ammesso),
//!   senza verifica, «se offerto», in chiaro. Il TLS non si sceglie qui.
//! - **Utente** sempre quello della stringa: senza, `invalid_secret` (mai il
//!   predefinito del driver, che è l'utente del sistema).
//! - Sessione in UTC; `query` solo con le parole di lettura in testa, in una
//!   transazione `READ ONLY` che finisce sempre con `ROLLBACK`, con un
//!   portale che si ferma a `max_rows + 1` righe; parametri convertiti nei
//!   tipi preparati dal server (§17.3).
//!
//! Nessun testo del driver esce di qui: solo codici, il messaggio del
//! server per `database` e testi nostri per `invalid_request` e
//! `unsupported_type`.

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::future::BoxFuture;
use postgres_types::private::BytesMut;
use postgres_types::{FromSql, IsNull, Kind, ToSql, Type, to_sql_checked};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::task::JoinHandle;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{ChannelBinding, NoTls, TlsConnect, TlsStream};
use tokio_postgres::{CancelToken, Client, Row};
use yggdrasil_sandbox::proto::DbRequest;

use super::DbFail;
use super::connect::{CheckedTarget, ConnectCtx, DbCode, TlsPlan, WireBudget, open_stream};
use super::uri::DbUri;
use super::value::{
    self, ColType, Column, Decimal, DecimalSign, base10000_text, binary_json, column_names,
    date_text, datetime_text, datetime_tz_text, float_json, float32_json, int_json, time_text,
};
use crate::webhooks::net::DestinationPolicy;

/// Tempo massimo per mandare un annullamento dopo un tempo scaduto.
const CANCEL_WAIT: Duration = Duration::from_secs(1);

// ------------------------------------------------- controllo transazioni ----

/// Il testo dopo il rumore che il lexer di PostgreSQL scarta prima della
/// prima parola dell'enunciato:
/// - spazi (anche quelli Unicode, che il server leggerebbe come parte di un
///   identificatore: qui si saltano, quindi il controllo è più severo);
/// - `;` in testa (la grammatica scarta gli enunciati vuoti);
/// - commenti `-- …` fino a `\n` **o** `\r` (`non_newline [^\n\r]`);
/// - commenti `/* … */` annidati;
/// - parentesi aperte (`(COMMIT` per il server è un errore di sintassi: qui
///   rifiutato, più severo).
///
/// Ogni altro byte in testa (BOM, `\`, cifre, `$`) per il server comincia
/// un identificatore o un errore, mai una parola chiave: qui la parola è
/// vuota, quindi non è un verbo di controllo, e il server la rifiuta.
fn skip_noise(mut sql: &str) -> &str {
    loop {
        let trimmed = sql.trim_start_matches(|c: char| c.is_whitespace() || c == '(' || c == ';');
        if let Some(rest) = trimmed.strip_prefix("--") {
            sql = rest.find(['\n', '\r']).map_or("", |end| &rest[end..]);
        } else if trimmed.starts_with("/*") {
            sql = after_block_comment(trimmed);
        } else {
            return trimmed;
        }
    }
}

/// Il testo dopo il commento `/* … */` in testa a `text`, con i commenti
/// annidati; vuoto se il commento non si chiude.
fn after_block_comment(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = 0;
    while at + 1 < bytes.len() {
        match (bytes[at], bytes[at + 1]) {
            (b'/', b'*') => {
                depth += 1;
                at += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return &text[at..];
                }
            }
            _ => at += 1,
        }
    }
    ""
}

/// La prima parola (lettere ASCII e `_`) dopo il rumore, in maiuscolo, e
/// il resto del testo.
fn next_word(sql: &str) -> (String, &str) {
    let text = skip_noise(sql);
    let end = text
        .find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
        .unwrap_or(text.len());
    (text[..end].to_ascii_uppercase(), &text[end..])
}

/// Gli enunciati di controllo delle transazioni, rifiutati in `execute` e
/// in `batch` prima di arrivare al server (le transazioni interattive sono
/// fuori dalla spec, §18.1): `BEGIN`, `START`, `COMMIT`, `END`, `ROLLBACK`,
/// `ABORT`, `SAVEPOINT`, `RELEASE`, `PREPARE TRANSACTION` (`COMMIT
/// PREPARED` e `ROLLBACK PREPARED` cominciano con un verbo già vietato),
/// `SET TRANSACTION`, `SET SESSION CHARACTERISTICS`.
pub(crate) fn is_transaction_control(sql: &str) -> bool {
    let (first, rest) = next_word(sql);
    match first.as_str() {
        "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "ABORT" | "SAVEPOINT" | "RELEASE" => {
            true
        }
        "PREPARE" => next_word(rest).0 == "TRANSACTION",
        "SET" => {
            let (second, rest) = next_word(rest);
            second == "TRANSACTION"
                || (second == "SESSION" && next_word(rest).0 == "CHARACTERISTICS")
        }
        _ => false,
    }
}

/// [`is_transaction_control`] per `execute` e per ogni enunciato di
/// `batch` (con l'indice), prima dell'apertura e dell'audit.
pub(crate) fn refuse_transaction_control_in(req: &DbRequest) -> Result<(), DbFail> {
    match req {
        DbRequest::Execute { sql, .. } => refuse_transaction_control(sql),
        DbRequest::Batch { statements } => {
            for (index, statement) in statements.iter().enumerate() {
                refuse_transaction_control(&statement.sql).map_err(|mut fail| {
                    fail.index = u32::try_from(index).ok();
                    fail
                })?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Solo per i test della difesa a valle del `batch`: salta il controllo
/// della prima parola, così un enunciato di controllo arriva al server.
#[cfg(feature = "test-fixtures")]
static BYPASS_KEYWORD_CHECK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Solo per i test (nextest: un processo per test): vedi
/// [`BYPASS_KEYWORD_CHECK`].
#[cfg(feature = "test-fixtures")]
pub fn bypass_transaction_keyword_check(on: bool) {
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

fn refuse_transaction_control(sql: &str) -> Result<(), DbFail> {
    if !keyword_check_bypassed() && is_transaction_control(sql) {
        Err(DbFail::invalid(
            "controllo delle transazioni non ammesso: usa batch".to_string(),
        ))
    } else {
        Ok(())
    }
}

/// Le parole con cui può cominciare l'enunciato di `query` (Ruling del
/// Task 8 I1, come MySQL e SQL Server). `CALL`, `DO`, `NOTIFY`, `LISTEN`,
/// `SET`, `RESET`, `DISCARD`, `COPY`, `LOCK`, `PREPARE`, `EXECUTE` e ogni
/// altra parola restano fuori.
///
/// `EXPLAIN ANALYZE` esegue l'enunciato spiegato: non si rifiuta, perché
/// gira come ogni lettura nella transazione `READ ONLY` che finisce sempre
/// con `ROLLBACK` (una scrittura → `read_only`, ogni altro effetto
/// transazionale si annulla).
const READ_WORDS: [&str; 6] = ["SELECT", "WITH", "TABLE", "VALUES", "SHOW", "EXPLAIN"];
/// Messaggio di `invalid_request` per una `query` che non è una lettura.
const NOT_A_READ: &str = "query ammette solo letture (SELECT, WITH, TABLE, VALUES, SHOW, EXPLAIN): per scrivere usa db.execute";

/// L'enunciato di `query` (§18.1): la prima parola dopo il rumore di
/// [`skip_noise`] è una di [`READ_WORDS`], altrimenti `invalid_request`
/// prima dell'apertura e dell'audit. Una parola attaccata a un numero in
/// testa (`1CALL`) dà la parola vuota, quindi è rifiutata; il server non
/// comincia mai un enunciato con un numero.
pub(crate) fn check_query(sql: &str) -> Result<(), DbFail> {
    if keyword_check_bypassed() || READ_WORDS.contains(&next_word(sql).0.as_str()) {
        Ok(())
    } else {
        Err(DbFail::invalid(NOT_A_READ.to_string()))
    }
}

// ------------------------------------------------------------------ TLS ----

/// Handshake TLS non riuscito (certificato, nome, protocollo).
#[derive(Debug)]
pub(crate) struct TlsFail;

impl fmt::Display for TlsFail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("handshake TLS non riuscito")
    }
}

impl std::error::Error for TlsFail {}

/// Radici del sistema, lette una volta per processo (le stesse del
/// verificatore della piattaforma dei webhook su Linux).
fn system_roots() -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let mut store = RootCertStore::empty();
            let found = rustls_native_certs::load_native_certs();
            let (added, ignored) = store.add_parsable_certificates(found.certs);
            tracing::debug!(added, ignored, "database: radici TLS del sistema lette");
            Arc::new(store)
        })
        .clone()
}

/// Le radici per una connessione: quelle del sistema più la radice di prova
/// della politica dei test.
fn roots(policy: &DestinationPolicy) -> Arc<RootCertStore> {
    #[cfg(any(test, feature = "test-fixtures"))]
    if let Some(pem) = &policy.extra_root_pem {
        use rustls::pki_types::pem::PemObject;
        let mut store = (*system_roots()).clone();
        for cert in CertificateDer::pem_slice_iter(pem).flatten() {
            let _ = store.add(cert);
        }
        return Arc::new(store);
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    let _ = policy;
    system_roots()
}

fn provider() -> Arc<CryptoProvider> {
    CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// `VerifyCa`: la catena con le radici, senza il nome. Il verificatore di
/// rustls controlla prima la catena (firma, date, uso) e poi il nome: un
/// errore di solo nome vuol dire catena valida.
#[derive(Debug)]
struct ChainOnly(Arc<WebPkiServerVerifier>);

impl ServerCertVerifier for ChainOnly {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self
            .0
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
        {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

/// `require` e `prefer` verso un interno o locale ammesso: certificato non
/// verificato (§12.3), firme dell'handshake verificate.
#[derive(Debug)]
struct NoCertCheck(Arc<CryptoProvider>);

impl ServerCertVerifier for NoCertCheck {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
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
            &self.0.signature_verification_algorithms,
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
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Il `ClientConfig` di un piano con TLS; `None` per `Disable`.
fn client_config(
    plan: TlsPlan,
    policy: &DestinationPolicy,
) -> Result<Option<Arc<ClientConfig>>, DbCode> {
    let provider = provider();
    let verifier: Arc<dyn ServerCertVerifier> = match plan {
        TlsPlan::Disable => return Ok(None),
        TlsPlan::Verify | TlsPlan::VerifyCa => {
            let webpki =
                WebPkiServerVerifier::builder_with_provider(roots(policy), provider.clone())
                    .build()
                    .map_err(|_| DbCode::Tls)?;
            if plan == TlsPlan::Verify {
                webpki
            } else {
                Arc::new(ChainOnly(webpki))
            }
        }
        TlsPlan::NoVerify | TlsPlan::Prefer => Arc::new(NoCertCheck(provider.clone())),
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| DbCode::Tls)?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(Some(Arc::new(config)))
}

/// Il connettore TLS di una connessione: configurazione e nome dell'host
/// della stringa.
#[derive(Clone)]
pub(crate) struct PgTls {
    connector: tokio_rustls::TlsConnector,
    name: ServerName<'static>,
}

impl<S> TlsConnect<S> for PgTls
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = PgTlsStream<S>;
    type Error = TlsFail;
    type Future = BoxFuture<'static, Result<PgTlsStream<S>, TlsFail>>;

    fn connect(self, stream: S) -> Self::Future {
        Box::pin(async move {
            self.connector
                .connect(self.name, stream)
                .await
                .map(PgTlsStream)
                .map_err(|_| TlsFail)
        })
    }
}

/// Flusso TLS verso PostgreSQL.
pub(crate) struct PgTlsStream<S>(tokio_rustls::client::TlsStream<S>);

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for PgTlsStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for PgTlsStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> TlsStream for PgTlsStream<S> {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

/// TLS di una connessione: `None` in chiaro.
fn pg_tls(
    plan: TlsPlan,
    target: &CheckedTarget,
    policy: &DestinationPolicy,
) -> Result<(SslMode, Option<PgTls>), DbCode> {
    let mode = match plan {
        TlsPlan::Disable => SslMode::Disable,
        TlsPlan::Prefer => SslMode::Prefer,
        TlsPlan::Verify | TlsPlan::VerifyCa | TlsPlan::NoVerify => SslMode::Require,
    };
    let Some(config) = client_config(plan, policy)? else {
        return Ok((mode, None));
    };
    let name = ServerName::try_from(target.host().to_string()).map_err(|_| DbCode::Tls)?;
    Ok((
        mode,
        Some(PgTls {
            connector: tokio_rustls::TlsConnector::from(config),
            name,
        }),
    ))
}

// -------------------------------------------------------------- errori ----

/// Un errore del driver come codice (§20.1): mai il suo testo, salvo il
/// messaggio del server per `database`.
fn fail_of(error: &tokio_postgres::Error, budget: &WireBudget) -> DbFail {
    if budget.exceeded() {
        return DbFail::code(DbCode::Network);
    }
    if let Some(db) = error.as_db_error() {
        let state = db.code().code();
        let code = if state.starts_with("28") {
            DbCode::Auth
        } else if state == "25006" {
            DbCode::ReadOnly
        } else if state == "57014" {
            DbCode::Timeout
        } else if state.starts_with("08") {
            DbCode::Network
        } else if state == "42601" && db.message().contains("multiple commands") {
            // Più enunciati in un'operazione (§20.1): forma della richiesta.
            return DbFail::invalid("un solo enunciato per operazione".to_string());
        } else {
            return DbFail {
                code: DbCode::Database,
                message: Some(db.message().to_string()),
                sqlstate: Some(state.to_string()),
                index: None,
            };
        };
        return DbFail::code(code);
    }
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        if inner.is::<TlsFail>() {
            return DbFail::code(DbCode::Tls);
        }
        source = inner.source();
    }
    DbFail::code(DbCode::Network)
}

// ------------------------------------------------------------ parametri ----

/// Un parametro già convertito nel tipo preparato dal server (§17.3).
/// `Debug` senza il valore.
enum PgParam {
    Null,
    Bool(bool),
    I16(i16),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Numeric(Decimal),
    NumericNaN,
    /// Testo, anche per i tipi enumerati, `xml` e `unknown`: la forma
    /// binaria è il testo UTF-8.
    Text(String),
    Json(Value),
    Uuid(uuid::Uuid),
    Date(jiff::civil::Date),
    Time(jiff::civil::Time),
    Timestamp(jiff::civil::DateTime),
    TimestampTz(jiff::Timestamp),
}

impl fmt::Debug for PgParam {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PgParam(***)")
    }
}

type SqlResult = Result<IsNull, Box<dyn std::error::Error + Sync + Send>>;

fn numeric_bytes(decimal: &Decimal, out: &mut BytesMut) {
    let (weight, digits, scale) = decimal.base10000();
    let zero = digits.is_empty();
    let count = i16::try_from(digits.len()).unwrap_or(i16::MAX);
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&weight.to_be_bytes());
    let sign: u16 = if decimal.negative && !zero { 0x4000 } else { 0 };
    out.extend_from_slice(&sign.to_be_bytes());
    out.extend_from_slice(&scale.to_be_bytes());
    for digit in digits {
        out.extend_from_slice(&digit.to_be_bytes());
    }
}

impl ToSql for PgParam {
    fn to_sql(&self, ty: &Type, out: &mut BytesMut) -> SqlResult {
        match self {
            PgParam::Null => Ok(IsNull::Yes),
            PgParam::Bool(v) => v.to_sql(ty, out),
            PgParam::I16(v) => v.to_sql(ty, out),
            PgParam::I32(v) => v.to_sql(ty, out),
            PgParam::I64(v) => v.to_sql(ty, out),
            PgParam::F32(v) => v.to_sql(ty, out),
            PgParam::F64(v) => v.to_sql(ty, out),
            PgParam::Numeric(v) => {
                numeric_bytes(v, out);
                Ok(IsNull::No)
            }
            PgParam::NumericNaN => {
                for half in [0i16, 0] {
                    out.extend_from_slice(&half.to_be_bytes());
                }
                out.extend_from_slice(&0xC000u16.to_be_bytes());
                out.extend_from_slice(&0u16.to_be_bytes());
                Ok(IsNull::No)
            }
            PgParam::Text(v) => {
                out.extend_from_slice(v.as_bytes());
                Ok(IsNull::No)
            }
            PgParam::Json(v) => v.to_sql(ty, out),
            PgParam::Uuid(v) => v.to_sql(ty, out),
            PgParam::Date(v) => v.to_sql(ty, out),
            PgParam::Time(v) => v.to_sql(ty, out),
            PgParam::Timestamp(v) => v.to_sql(ty, out),
            PgParam::TimestampTz(v) => v.to_sql(ty, out),
        }
    }

    // Il tipo l'ha già scelto la conversione sul tipo preparato.
    fn accepts(_ty: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

/// Il tipo di base: un dominio vale il suo tipo sottostante.
fn base_type(ty: &Type) -> &Type {
    match ty.kind() {
        Kind::Domain(inner) => base_type(inner),
        _ => ty,
    }
}

fn is_text_type(ty: &Type) -> bool {
    [
        Type::TEXT,
        Type::VARCHAR,
        Type::BPCHAR,
        Type::NAME,
        Type::XML,
        Type::UNKNOWN,
    ]
    .contains(ty)
        || matches!(ty.kind(), Kind::Enum(_))
        || ty.name() == "citext"
}

/// Un intero JSON (numero senza parte frazionaria o testo di un intero).
fn integer_of(value: &Value) -> Option<i128> {
    match value {
        Value::Number(n) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
            .or_else(|| {
                n.as_f64()
                    .filter(|f| f.fract() == 0.0 && f.abs() < 9.0e18)
                    .map(|f| f as i128)
            }),
        Value::String(text) => text.trim().parse::<i128>().ok(),
        _ => None,
    }
}

fn float_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => match text.trim() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            other => other.parse::<f64>().ok().filter(|f| f.is_finite()),
        },
        _ => None,
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Converte un valore JSON nel tipo preparato `ty` (§17.3); `None` se non si
/// può.
fn convert(value: &Value, ty: &Type) -> Option<PgParam> {
    if value.is_null() {
        return Some(PgParam::Null);
    }
    let ty = base_type(ty);
    let string = value.as_str();
    Some(if *ty == Type::BOOL {
        PgParam::Bool(value.as_bool()?)
    } else if *ty == Type::INT2 {
        PgParam::I16(i16::try_from(integer_of(value)?).ok()?)
    } else if *ty == Type::INT4 {
        PgParam::I32(i32::try_from(integer_of(value)?).ok()?)
    } else if *ty == Type::INT8 {
        PgParam::I64(i64::try_from(integer_of(value)?).ok()?)
    } else if *ty == Type::FLOAT4 {
        PgParam::F32(float_of(value)? as f32)
    } else if *ty == Type::FLOAT8 {
        PgParam::F64(float_of(value)?)
    } else if *ty == Type::NUMERIC {
        let text = match value {
            Value::Number(n) => n.to_string(),
            Value::String(text) => text.trim().to_string(),
            _ => return None,
        };
        if text == "NaN" {
            PgParam::NumericNaN
        } else {
            PgParam::Numeric(Decimal::parse(&text)?)
        }
    } else if *ty == Type::JSON || *ty == Type::JSONB {
        PgParam::Json(value.clone())
    } else if *ty == Type::UUID {
        PgParam::Uuid(uuid::Uuid::parse_str(string?.trim()).ok()?)
    } else if *ty == Type::DATE {
        PgParam::Date(string?.trim().parse().ok()?)
    } else if *ty == Type::TIME {
        PgParam::Time(string?.trim().parse().ok()?)
    } else if *ty == Type::TIMESTAMP {
        PgParam::Timestamp(string?.trim().parse().ok()?)
    } else if *ty == Type::TIMESTAMPTZ {
        PgParam::TimestampTz(string?.trim().parse().ok()?)
    } else if is_text_type(ty) {
        PgParam::Text(text_of(value))
    } else {
        return None;
    })
}

/// I parametri della richiesta nei tipi dell'enunciato preparato: numero
/// diverso o conversione impossibile → `invalid_request` con la posizione.
fn convert_params(types: &[Type], params: &[Value]) -> Result<Vec<PgParam>, DbFail> {
    if types.len() != params.len() {
        return Err(DbFail::invalid(format!(
            "numero di parametri sbagliato: attesi {}, dati {}",
            types.len(),
            params.len()
        )));
    }
    types
        .iter()
        .zip(params)
        .enumerate()
        .map(|(index, (ty, value))| {
            convert(value, ty).ok_or_else(|| {
                DbFail::invalid(format!(
                    "parametro {} non convertibile nel tipo {}",
                    index + 1,
                    base_type(ty).name()
                ))
            })
        })
        .collect()
}

// ---------------------------------------------------------------- valori ----

/// I byte di una colonna così come arrivano, per qualunque tipo.
struct Raw<'a>(&'a [u8]);

impl<'a> FromSql<'a> for Raw<'a> {
    fn from_sql(
        _ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Raw(raw))
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

/// Tipo della colonna (§17.1).
fn col_type(ty: &Type) -> ColType {
    let ty = base_type(ty);
    let table: [(Type, ColType); 21] = [
        (Type::BOOL, ColType::Bool),
        (Type::INT2, ColType::Int),
        (Type::INT4, ColType::Int),
        (Type::INT8, ColType::Int),
        (Type::OID, ColType::Int),
        (Type::FLOAT4, ColType::Float),
        (Type::FLOAT8, ColType::Float),
        (Type::NUMERIC, ColType::Decimal),
        (Type::MONEY, ColType::Decimal),
        (Type::CHAR, ColType::Text),
        (Type::UUID, ColType::Uuid),
        (Type::DATE, ColType::Date),
        (Type::TIME, ColType::Time),
        (Type::TIMESTAMP, ColType::Datetime),
        (Type::TIMESTAMPTZ, ColType::DatetimeTz),
        (Type::JSON, ColType::Json),
        (Type::JSONB, ColType::Json),
        (Type::BYTEA, ColType::Binary),
        (Type::TEXT, ColType::Text),
        (Type::VARCHAR, ColType::Text),
        (Type::BPCHAR, ColType::Text),
    ];
    if let Some((_, col)) = table.iter().find(|(known, _)| known == ty) {
        return *col;
    }
    if is_text_type(ty) {
        return ColType::Text;
    }
    match ty.kind() {
        Kind::Array(_) => ColType::Array,
        _ => ColType::Other,
    }
}

type Decoded = Result<Value, ()>;

fn from<'a, T: FromSql<'a>>(ty: &Type, raw: &'a [u8]) -> Result<T, ()> {
    T::from_sql(ty, raw).map_err(|_| ())
}

/// Testo esatto di un `numeric` in forma binaria.
fn numeric_text(raw: &[u8]) -> Result<String, ()> {
    let word = |at: usize| -> Result<[u8; 2], ()> {
        raw.get(at..at + 2)
            .and_then(|b| <[u8; 2]>::try_from(b).ok())
            .ok_or(())
    };
    let count = usize::try_from(i16::from_be_bytes(word(0)?)).map_err(|_| ())?;
    let weight = i16::from_be_bytes(word(2)?);
    let sign = match u16::from_be_bytes(word(4)?) {
        0x0000 => DecimalSign::Positive,
        0x4000 => DecimalSign::Negative,
        0xC000 => DecimalSign::NaN,
        0xD000 => DecimalSign::Infinity,
        0xF000 => DecimalSign::NegInfinity,
        _ => return Err(()),
    };
    let scale = u16::from_be_bytes(word(6)?);
    let digits = (0..count)
        .map(|i| word(8 + 2 * i).map(i16::from_be_bytes))
        .collect::<Result<Vec<_>, ()>>()?;
    Ok(base10000_text(sign, weight, scale, &digits))
}

/// Un `money`: centesimi (scala 2, come `lc_monetary` dei database di norma).
fn money_text(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

fn time_of(t: jiff::civil::Time) -> String {
    time_text(
        t.hour() as u8,
        t.minute() as u8,
        t.second() as u8,
        u32::try_from(t.subsec_nanosecond() / 1000).unwrap_or(0),
    )
}

fn date_of(d: jiff::civil::Date) -> String {
    date_text(i32::from(d.year()), d.month() as u8, d.day() as u8)
}

/// Un valore non nullo di tipo `ty` (§17.1); `Err` per un tipo non
/// convertibile.
fn decode(ty: &Type, raw: &[u8]) -> Decoded {
    let ty = base_type(ty);
    let value = match col_type(ty) {
        ColType::Bool => Value::Bool(from(ty, raw)?),
        ColType::Int => {
            if *ty == Type::INT2 {
                int_json(i128::from(from::<i16>(ty, raw)?))
            } else if *ty == Type::INT4 {
                int_json(i128::from(from::<i32>(ty, raw)?))
            } else if *ty == Type::OID {
                int_json(i128::from(from::<u32>(ty, raw)?))
            } else {
                int_json(i128::from(from::<i64>(ty, raw)?))
            }
        }
        ColType::Float => {
            if *ty == Type::FLOAT4 {
                float32_json(from(ty, raw)?)
            } else {
                float_json(from(ty, raw)?)
            }
        }
        ColType::Decimal => {
            if *ty == Type::MONEY {
                let cents = i64::from_be_bytes(<[u8; 8]>::try_from(raw).map_err(|_| ())?);
                Value::String(money_text(cents))
            } else {
                Value::String(numeric_text(raw)?)
            }
        }
        ColType::Text => {
            if *ty == Type::CHAR {
                let byte = *raw.first().ok_or(())?;
                Value::String(char::from(byte).to_string())
            } else {
                Value::String(String::from_utf8(raw.to_vec()).map_err(|_| ())?)
            }
        }
        ColType::Uuid => Value::String(from::<uuid::Uuid>(ty, raw)?.to_string()),
        ColType::Date if raw == i32::MAX.to_be_bytes() => Value::String("infinity".into()),
        ColType::Date if raw == i32::MIN.to_be_bytes() => Value::String("-infinity".into()),
        ColType::Datetime | ColType::DatetimeTz if raw == i64::MAX.to_be_bytes() => {
            Value::String("infinity".into())
        }
        ColType::Datetime | ColType::DatetimeTz if raw == i64::MIN.to_be_bytes() => {
            Value::String("-infinity".into())
        }
        ColType::Date => Value::String(date_of(from(ty, raw)?)),
        ColType::Time => Value::String(time_of(from(ty, raw)?)),
        ColType::Datetime => {
            let dt: jiff::civil::DateTime = from(ty, raw)?;
            Value::String(datetime_text(&date_of(dt.date()), &time_of(dt.time())))
        }
        ColType::DatetimeTz => {
            let at: jiff::Timestamp = from(ty, raw)?;
            let micros = at.as_microsecond();
            Value::String(datetime_tz_text(micros).ok_or(())?)
        }
        ColType::Json => from::<Value>(ty, raw)?,
        ColType::Binary => binary_json(raw),
        ColType::Array => match ty.kind() {
            Kind::Array(element) => decode_array(element, raw)?,
            _ => return Err(()),
        },
        ColType::Other => return Err(()),
    };
    Ok(value)
}

/// Lettore dei byte di un array.
struct Cursor<'a> {
    raw: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], ()> {
        let end = self.at.checked_add(len).ok_or(())?;
        let bytes = self.raw.get(self.at..end).ok_or(())?;
        self.at = end;
        Ok(bytes)
    }

    fn int(&mut self) -> Result<i32, ()> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes(
            <[u8; 4]>::try_from(bytes).map_err(|_| ())?,
        ))
    }
}

/// Un array di PostgreSQL in forma binaria: dimensioni annidate come liste.
fn decode_array(element: &Type, raw: &[u8]) -> Decoded {
    let mut cursor = Cursor { raw, at: 0 };
    let dims = usize::try_from(cursor.int()?).map_err(|_| ())?;
    let _has_null = cursor.int()?;
    let _oid = cursor.int()?;
    if dims > 6 {
        return Err(());
    }
    let mut lengths = Vec::with_capacity(dims);
    for _ in 0..dims {
        lengths.push(usize::try_from(cursor.int()?).map_err(|_| ())?);
        let _lower = cursor.int()?;
    }
    // Dimensioni scelte dal server: prodotto controllato, e ogni elemento
    // occupa almeno i 4 byte della sua lunghezza (M2 della revisione).
    let total: usize = if dims == 0 {
        0
    } else {
        lengths
            .iter()
            .try_fold(1usize, |acc, &n| acc.checked_mul(n))
            .ok_or(())?
    };
    if total > raw.len() / 4 {
        return Err(());
    }
    let mut items = Vec::with_capacity(total.min(raw.len()));
    for _ in 0..total {
        let len = cursor.int()?;
        if len < 0 {
            items.push(Value::Null);
            continue;
        }
        let bytes = cursor.take(usize::try_from(len).map_err(|_| ())?)?;
        items.push(decode(element, bytes)?);
    }
    // Dall'ultima dimensione alla prima: liste annidate.
    for &length in lengths.iter().skip(1).rev() {
        if length == 0 {
            break;
        }
        items = items
            .chunks(length)
            .map(|chunk| Value::Array(chunk.to_vec()))
            .collect();
    }
    Ok(Value::Array(items))
}

/// Nomi e tipi delle colonne di un enunciato; PostgreSQL chiama
/// `?column?` una colonna senza nome.
fn columns_of(statement: &tokio_postgres::Statement) -> Result<(Vec<Column>, Vec<Type>), DbFail> {
    let raw: Vec<Option<String>> = statement
        .columns()
        .iter()
        .map(|c| (c.name() != "?column?").then(|| c.name().to_string()))
        .collect();
    let names =
        column_names(&raw).map_err(|_| DbFail::invalid(value::DUPLICATE_COLUMNS.to_string()))?;
    let types: Vec<Type> = statement
        .columns()
        .iter()
        .map(|c| c.type_().clone())
        .collect();
    let columns = names
        .into_iter()
        .zip(&types)
        .map(|(name, ty)| Column {
            name,
            ty: col_type(ty),
        })
        .collect();
    Ok((columns, types))
}

fn row_json(row: &Row, columns: &[Column], types: &[Type]) -> Result<Map<String, Value>, DbFail> {
    let mut out = Map::new();
    for (index, (column, ty)) in columns.iter().zip(types).enumerate() {
        let raw: Option<Raw<'_>> = row
            .try_get(index)
            .map_err(|_| DbFail::code(DbCode::Network))?;
        let value = match raw {
            None => Value::Null,
            Some(Raw(bytes)) => decode(ty, bytes).map_err(|()| DbFail {
                code: DbCode::UnsupportedType,
                message: Some(format!(
                    "tipo non convertibile nella colonna {}",
                    column.name
                )),
                sqlstate: None,
                index: None,
            })?,
        };
        out.insert(column.name.clone(), value);
    }
    Ok(out)
}

// ------------------------------------------------------------ connessione ----

/// Il risultato di `query` prima della maschera.
pub(crate) struct QueryOut {
    pub columns: Vec<Column>,
    pub rows: Vec<Map<String, Value>>,
    pub truncated: bool,
}

/// Id della transazione e segno del `batch` (impostato in un giro solo):
/// legge `txid_current()` e il segno precedente, poi imposta il segno
/// `next` con `set_config(…, true)` (come `SET LOCAL`: sparisce con la
/// transazione e con un `ROLLBACK TO` a un punto di salvataggio
/// precedente).
async fn batch_mark(
    tx: &tokio_postgres::Transaction<'_>,
    next: usize,
) -> Result<(Option<String>, Option<String>), tokio_postgres::Error> {
    let messages = tx
        .simple_query(&format!(
            "SELECT txid_current()::text, current_setting('yggdrasil.batch', true); \
             SELECT set_config('yggdrasil.batch', '{next}', true)"
        ))
        .await?;
    let first = messages.iter().find_map(|m| match m {
        tokio_postgres::SimpleQueryMessage::Row(row) => Some((
            row.get(0).map(str::to_string),
            row.get(1).filter(|v| !v.is_empty()).map(str::to_string),
        )),
        _ => None,
    });
    Ok(first.unwrap_or((None, None)))
}

/// Una connessione a PostgreSQL di una corsa.
pub(crate) struct PgConn {
    client: Client,
    task: JoinHandle<()>,
    cancel: CancelToken,
    target: CheckedTarget,
    tls: Option<PgTls>,
    budget: WireBudget,
    /// Un'operazione è in corso: alla caduta si annulla sul server.
    busy: bool,
    /// Chiusa da [`PgConn::close`]: nessun altro giro sul server.
    closed: bool,
}

impl fmt::Debug for PgConn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgConn")
            .field("tls", &self.tls.is_some())
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

impl PgConn {
    /// Apre la connessione sul flusso controllato: utente e password della
    /// stringa, TLS del piano, sessione in UTC.
    pub(crate) async fn open(
        target: &CheckedTarget,
        uri: &DbUri,
        plan: TlsPlan,
        ctx: &ConnectCtx,
        deadline: Instant,
    ) -> Result<PgConn, DbFail> {
        let Some(user) = uri.username.as_deref().filter(|u| !u.is_empty()) else {
            return Err(DbFail::code(DbCode::InvalidSecret));
        };
        let (mode, tls) = pg_tls(plan, target, &ctx.policy).map_err(DbFail::code)?;
        let mut config = tokio_postgres::Config::new();
        config.user(user).ssl_mode(mode);
        if let Some(password) = &uri.password {
            // Limite noto del driver: `Config` copia la password in un
            // `Vec<u8>` che non si azzera; la `Config` cade subito dopo
            // l'apertura.
            config.password(password.as_bytes());
        }
        if let Some(database) = uri.database.as_deref().filter(|d| !d.is_empty()) {
            config.dbname(database);
        }
        if let Some(name) = uri.option("application_name") {
            config.application_name(name);
        }
        let stream = open_stream(target, deadline).await.map_err(DbFail::code)?;
        let budget = stream.budget();
        let (client, task) = match &tls {
            Some(tls) => {
                let (client, connection) = config
                    .connect_raw(stream, tls.clone())
                    .await
                    .map_err(|e| fail_of(&e, &budget))?;
                (
                    client,
                    tokio::spawn(async move {
                        let _ = connection.await;
                    }),
                )
            }
            None => {
                let (client, connection) = config
                    .connect_raw(stream, NoTls)
                    .await
                    .map_err(|e| fail_of(&e, &budget))?;
                (
                    client,
                    tokio::spawn(async move {
                        let _ = connection.await;
                    }),
                )
            }
        };
        let cancel = client.cancel_token();
        let mut conn = PgConn {
            client,
            task,
            cancel,
            target: target.clone(),
            tls,
            budget,
            busy: false,
            closed: false,
        };
        conn.busy = true;
        let session = conn.client.batch_execute("SET TIME ZONE 'UTC'").await;
        conn.busy = false;
        session.map_err(|e| fail_of(&e, &conn.budget))?;
        Ok(conn)
    }

    /// Il contatore dei byte ricevuti, da riazzerare a ogni operazione.
    pub(crate) fn budget(&self) -> &WireBudget {
        &self.budget
    }

    /// `query` (§18.1): solo le parole di lettura ([`check_query`]),
    /// transazione `READ ONLY`, enunciato preparato, parametri convertiti,
    /// portale fermato a `max_rows + 1` righe e sempre `ROLLBACK`, mai
    /// `COMMIT`: `NOTIFY`, `pg_notify`, `set_config` e `SET ROLE` ammessi in
    /// sola lettura non escono dalla transazione.
    /// `max_bytes` è il tetto della risposta: oltre, `too_large` senza
    /// leggere il resto.
    pub(crate) async fn query(
        &mut self,
        sql: &str,
        params: &[Value],
        max_rows: usize,
        max_bytes: usize,
    ) -> Result<QueryOut, DbFail> {
        check_query(sql)?;
        self.busy = true;
        let result = self.query_inner(sql, params, max_rows, max_bytes).await;
        self.busy = false;
        result
    }

    async fn query_inner(
        &mut self,
        sql: &str,
        params: &[Value],
        max_rows: usize,
        max_bytes: usize,
    ) -> Result<QueryOut, DbFail> {
        let budget = self.budget.clone();
        let pg = |e: tokio_postgres::Error| fail_of(&e, &budget);
        let tx = self
            .client
            .build_transaction()
            .read_only(true)
            .start()
            .await
            .map_err(pg)?;
        let statement = tx.prepare(sql).await.map_err(pg)?;
        let (columns, types) = columns_of(&statement)?;
        let converted = convert_params(statement.params(), params)?;
        let portal = tx
            .bind_raw(&statement, converted.iter())
            .await
            .map_err(pg)?;
        let fetch = i32::try_from(max_rows + 1).unwrap_or(i32::MAX);
        let stream = tx.query_portal_raw(&portal, fetch).await.map_err(pg)?;
        futures::pin_mut!(stream);
        let mut rows = Vec::new();
        let mut truncated = false;
        let mut bytes = 0usize;
        while let Some(row) = stream.next().await {
            let row = row.map_err(pg)?;
            if rows.len() == max_rows {
                truncated = true;
                break;
            }
            let object = row_json(&row, &columns, &types)?;
            bytes += serde_json::to_vec(&object).map_or(0, |v| v.len());
            if bytes > max_bytes {
                return Err(DbFail::code(DbCode::TooLarge));
            }
            rows.push(object);
        }
        tx.rollback().await.map_err(pg)?;
        Ok(QueryOut {
            columns,
            rows,
            truncated,
        })
    }

    /// Enunciato preparato con i parametri convertiti, pronto da eseguire.
    pub(crate) async fn prepare(
        &mut self,
        sql: &str,
        params: &[Value],
    ) -> Result<(tokio_postgres::Statement, PgParamList), DbFail> {
        refuse_transaction_control(sql)?;
        let budget = self.budget.clone();
        self.busy = true;
        let statement = self.client.prepare(sql).await;
        self.busy = false;
        let statement = statement.map_err(|e| fail_of(&e, &budget))?;
        let converted = convert_params(statement.params(), params)?;
        Ok((statement, PgParamList(converted)))
    }

    /// `execute` di un enunciato già preparato (l'audit è già scritto).
    pub(crate) async fn execute(
        &mut self,
        statement: &tokio_postgres::Statement,
        params: &PgParamList,
    ) -> Result<u64, DbFail> {
        self.busy = true;
        let result = self.client.execute_raw(statement, params.0.iter()).await;
        self.busy = false;
        let affected = result.map_err(|e| fail_of(&e, &self.budget));
        self.ensure_no_transaction(&affected).await?;
        affected
    }

    /// `batch` (§16.5): una transazione, `ROLLBACK` al primo errore con
    /// l'indice dell'enunciato.
    pub(crate) async fn batch(
        &mut self,
        statements: &[(&str, &[Value])],
    ) -> Result<Vec<u64>, DbFail> {
        // Il mediatore rifiuta già il controllo delle transazioni; qui di
        // nuovo, per ogni chiamante.
        for (index, (sql, _)) in statements.iter().enumerate() {
            refuse_transaction_control(sql).map_err(|mut fail| {
                fail.index = u32::try_from(index).ok();
                fail
            })?;
        }
        self.busy = true;
        let result = self.batch_inner(statements).await;
        self.busy = false;
        self.ensure_no_transaction(&result).await?;
        result
    }

    /// Difesa in profondità dopo ogni scrittura: la sessione non deve
    /// restare in un blocco di transazione. Il driver non espone lo stato di
    /// `ReadyForQuery`: fuori da un blocco ogni enunciato è il primo della
    /// sua transazione e `now()` coincide con `statement_timestamp()`. Un
    /// blocco aperto (o abortito: 25P02) → `ROLLBACK`, connessione chiusa,
    /// `invalid_request`. Se è il controllo a fallire per rete, TLS o tempo,
    /// connessione chiusa e quel codice. Dopo un errore di rete, TLS o tempo
    /// dell'operazione la connessione si chiude comunque e quell'errore
    /// resta; dopo una chiusura nostra (batch) non c'è altro da controllare.
    async fn ensure_no_transaction<T>(
        &mut self,
        outcome: &Result<T, DbFail>,
    ) -> Result<(), DbFail> {
        if let Err(fail) = outcome
            && matches!(fail.code, DbCode::Network | DbCode::Tls | DbCode::Timeout)
        {
            return Ok(());
        }
        if self.closed {
            return Ok(());
        }
        self.busy = true;
        let checked = self
            .client
            .simple_query("SELECT now() <> statement_timestamp()")
            .await;
        self.busy = false;
        let open = match checked {
            Ok(messages) => messages.iter().any(|m| match m {
                tokio_postgres::SimpleQueryMessage::Row(row) => row.get(0) != Some("f"),
                _ => false,
            }),
            Err(error) => {
                let fail = fail_of(&error, &self.budget);
                if matches!(fail.code, DbCode::Network | DbCode::Tls | DbCode::Timeout) {
                    self.close();
                    return Err(fail);
                }
                // Blocco abortito (25P02) o altro errore del server: la
                // sessione non è pulita.
                true
            }
        };
        if !open {
            return Ok(());
        }
        let _ = self.client.batch_execute("ROLLBACK").await;
        self.close();
        Err(DbFail::invalid(
            "transazione lasciata aperta: annullata e connessione chiusa".to_string(),
        ))
    }

    async fn batch_inner(&mut self, statements: &[(&str, &[Value])]) -> Result<Vec<u64>, DbFail> {
        let budget = self.budget.clone();
        let pg = |e: tokio_postgres::Error| fail_of(&e, &budget);
        let tx = self.client.transaction().await.map_err(pg)?;
        // La transazione del `batch` fissata: id e segno (`SET LOCAL`).
        let pinned = batch_mark(&tx, 0).await.map_err(pg)?;
        let mut affected = Vec::with_capacity(statements.len());
        let mut broken = false;
        for (index, (sql, params)) in statements.iter().enumerate() {
            let at = |mut fail: DbFail| {
                fail.index = u32::try_from(index).ok();
                fail
            };
            let statement = tx.prepare(sql).await.map_err(pg).map_err(at)?;
            let converted = convert_params(statement.params(), params).map_err(at)?;
            let n = tx
                .execute_raw(&statement, converted.iter())
                .await
                .map_err(pg)
                .map_err(at)?;
            affected.push(n);
            // Difesa a valle del controllo della prima parola: stessa
            // transazione (un `COMMIT`/`ROLLBACK` ne apre un'altra) e segno
            // dell'enunciato precedente (un `ROLLBACK TO` lo riporta
            // indietro).
            let mark = batch_mark(&tx, index + 1).await.map_err(pg)?;
            if mark != (pinned.0.clone(), Some(index.to_string())) {
                broken = true;
                break;
            }
        }
        if broken {
            // `ROLLBACK` in coda alla caduta di `tx`, poi chiusura: nessun
            // esito parziale.
            drop(tx);
            let _ = self.client.batch_execute("ROLLBACK").await;
            self.busy = false;
            self.close();
            return Err(DbFail::invalid(
                "transazione del batch chiusa o cambiata da un enunciato: annullata e \
                 connessione chiusa"
                    .to_string(),
            ));
        }
        tx.commit().await.map_err(pg)?;
        Ok(affected)
    }

    /// Chiusa da [`PgConn::close`]?
    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// Chiude la connessione: se un'operazione era in corso la annulla sul
    /// server in un task a parte (`cancel_query_raw` su un secondo flusso
    /// verso gli stessi indirizzi controllati, al più [`CANCEL_WAIT`]: né la
    /// caduta né il tempo scaduto possono attendere), poi ferma il task della
    /// connessione, che chiude il flusso.
    pub(crate) fn close(&mut self) {
        self.closed = true;
        if self.busy
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(cancel_on(
                self.cancel.clone(),
                self.target.clone(),
                self.tls.clone(),
            ));
            self.busy = false;
        }
        self.task.abort();
    }
}

impl Drop for PgConn {
    fn drop(&mut self) {
        self.close();
    }
}

/// Parametri convertiti di un enunciato.
pub(crate) struct PgParamList(Vec<PgParam>);

async fn cancel_on(token: CancelToken, target: CheckedTarget, tls: Option<PgTls>) {
    let attempt = async {
        let stream = open_stream(&target, Instant::now() + CANCEL_WAIT)
            .await
            .ok()?;
        match tls {
            Some(tls) => token.cancel_query_raw(stream, tls).await.ok(),
            None => token.cancel_query_raw(stream, NoTls).await.ok(),
        }
    };
    if tokio::time::timeout(CANCEL_WAIT, attempt).await.is_err() {
        tracing::debug!("database: annullamento non mandato in tempo");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn numeric_raw(text: &str) -> Vec<u8> {
        let mut out = BytesMut::new();
        numeric_bytes(&Decimal::parse(text).unwrap(), &mut out);
        out.to_vec()
    }

    #[test]
    fn numeric_binary_roundtrip() {
        for text in ["12.30", "-0.0005", "0", "123456789.000001", "10000"] {
            assert_eq!(numeric_text(&numeric_raw(text)).unwrap(), text, "{text}");
        }
    }

    #[test]
    fn params_follow_prepared_types() {
        assert!(matches!(
            convert(&json!("2026-12-19"), &Type::DATE),
            Some(PgParam::Date(_))
        ));
        assert!(matches!(
            convert(&json!(12.5), &Type::NUMERIC),
            Some(PgParam::Numeric(_))
        ));
        assert!(matches!(
            convert(&json!({ "a": 1 }), &Type::JSONB),
            Some(PgParam::Json(_))
        ));
        assert!(matches!(
            convert(&json!(null), &Type::INT4),
            Some(PgParam::Null)
        ));
        assert!(convert(&json!("non una data"), &Type::DATE).is_none());
        assert!(convert(&json!(1.5), &Type::INT4).is_none());
        assert!(convert(&json!(70000), &Type::INT2).is_none());
        assert!(convert(&json!("aGVsbG8="), &Type::BYTEA).is_none());
        let fail = convert_params(&[Type::INT4, Type::DATE], &[json!(1), json!("x")]).unwrap_err();
        assert_eq!(fail.code, DbCode::InvalidRequest);
        assert_eq!(
            fail.message.as_deref(),
            Some("parametro 2 non convertibile nel tipo date")
        );
        let fail = convert_params(&[Type::INT4], &[]).unwrap_err();
        assert_eq!(fail.code, DbCode::InvalidRequest);
    }

    #[test]
    fn transaction_control_is_recognised() {
        for sql in [
            "BEGIN",
            "begin",
            "  Begin work",
            "START TRANSACTION",
            "commit",
            "END",
            "rollback",
            "ABORT",
            "savepoint s",
            "RELEASE SAVEPOINT s",
            "PREPARE TRANSACTION 'x'",
            "prepare /* c */ transaction 'x'",
            "COMMIT PREPARED 'x'",
            "ROLLBACK PREPARED 'x'",
            "SET TRANSACTION READ WRITE",
            "set session characteristics as transaction read write",
            "-- nota\nBEGIN",
            "/* a /* b */ c */ COMMIT",
            "((begin",
            "/*x*/set/*y*/transaction isolation level serializable",
            "\t\nCoMmIt;",
            ";COMMIT",
            ";;  commit",
            "; ;ROLLBACK",
            "-- x\rROLLBACK",
            "--\r\nROLLBACK",
            "-- x\r\n;BEGIN",
        ] {
            assert!(is_transaction_control(sql), "{sql}");
        }
        for sql in [
            "UPDATE t SET id = 1",
            "/* BEGIN */ UPDATE t SET id = 1",
            "/* a /* BEGIN */ */ SELECT 1",
            "-- BEGIN\nINSERT INTO t VALUES (1)",
            "PREPARE p AS SELECT 1",
            "SET search_path = public",
            "SET SESSION search_path = public",
            "beginning",
            "",
            "/* aperto",
        ] {
            assert!(!is_transaction_control(sql), "{sql}");
        }
    }

    #[test]
    fn query_accepts_only_reads() {
        for sql in [
            "SELECT 1",
            "select 1",
            "/* x */ SELECT 1",
            "-- nota\rSELECT 1",
            "(SELECT 1)",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "TABLE t",
            "VALUES (1)",
            "SHOW search_path",
            "EXPLAIN SELECT 1",
            "EXPLAIN ANALYZE SELECT 1",
            "EXPLAIN (ANALYZE, FORMAT JSON) SELECT 1",
            ";SELECT 1",
        ] {
            assert!(check_query(sql).is_ok(), "{sql:?}");
        }
        for sql in [
            "CALL p()",
            "DO $$ BEGIN END $$",
            "NOTIFY c",
            "LISTEN c",
            "SET ROLE x",
            "RESET ROLE",
            "DISCARD ALL",
            "COPY t TO STDOUT",
            "LOCK t",
            "PREPARE p AS SELECT 1",
            "EXECUTE p",
            "INSERT INTO t VALUES (1)",
            "COMMIT",
            "BEGIN",
            "",
            "/* aperto SELECT 1",
            "-- SELECT 1",
            // Parole attaccate a un numero: in testa la parola è vuota; in
            // coda il numero non cambia la parola letta.
            "1SELECT 1",
            "0x1 SELECT 1",
            "CALL1 p()",
            "$$SELECT 1",
        ] {
            let fail = check_query(sql).unwrap_err();
            assert_eq!(fail.code, DbCode::InvalidRequest, "{sql:?}");
            assert_eq!(fail.message.as_deref(), Some(NOT_A_READ), "{sql:?}");
        }
    }

    /// Fuzz leggero a tabella: ogni rumore che il lexer di PostgreSQL scarta
    /// in testa (spazi, `;`, commenti a riga chiusi da `\n` o `\r`, commenti
    /// a blocco annidati), combinato con ogni verbo in ogni grafia, è
    /// rifiutato. E ogni forma non rifiutata non comincia, per il server,
    /// con un verbo di controllo.
    #[test]
    fn transaction_control_survives_server_noise() {
        let noise = [
            "",
            " ",
            "\t",
            "\n",
            "\r",
            "\r\n",
            "\x0b",
            "\x0c",
            ";",
            "; ;",
            ";\n;",
            "--x\n",
            "--x\r",
            "--\r\n",
            "-- ; COMMIT\n",
            "/**/",
            "/*/ */",
            "/* /* */ */",
            "/* -- */",
            ";--x\r/*a*/;",
            " ( ",
        ];
        let verbs = [
            "begin",
            "start transaction",
            "commit",
            "end",
            "rollback",
            "abort",
            "savepoint s",
            "release s",
            "prepare transaction 'x'",
            "commit prepared 'x'",
            "rollback prepared 'x'",
            "set transaction read write",
            "set session characteristics as transaction read write",
        ];
        for prefix in noise {
            for verb in verbs {
                let title: String = verb
                    .split(' ')
                    .map(|w| {
                        let mut c = w.chars();
                        c.next()
                            .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                for form in [verb.to_string(), verb.to_ascii_uppercase(), title] {
                    let sql = format!("{prefix}{form}");
                    assert!(is_transaction_control(&sql), "{sql:?}");
                    let sql = format!("{prefix}{form};");
                    assert!(is_transaction_control(&sql), "{sql:?}");
                }
            }
        }
        // Non rifiutati: per il server la prima parola non è un verbo di
        // controllo (o la forma è un errore di sintassi).
        for (sql, server) in [
            ("\u{feff}BEGIN", "identificatore «\u{feff}begin»: errore"),
            ("\\COMMIT", "carattere non valido: errore"),
            ("1COMMIT", "numero seguito da parola: errore"),
            ("$1 COMMIT", "parametro: errore"),
            ("\"COMMIT\"", "identificatore citato: errore"),
            ("/* COMMIT", "commento non chiuso: errore"),
            ("/* a /* b */ COMMIT", "commento non chiuso: errore"),
            ("-- COMMIT", "solo commento: enunciato vuoto"),
            (
                "-- x\u{2028}COMMIT",
                "commento fino a \\n o \\r: tutto commento",
            ),
            (
                "WITH x AS (SELECT 1) COMMIT",
                "WITH solo prima di DML: errore",
            ),
            (
                "PREPARE p AS SELECT 1",
                "PREPARE di un enunciato, non di una transazione",
            ),
            ("SET SESSION search_path = public", "parametro di sessione"),
            ("COMMITTED", "identificatore"),
            ("BEGINNING", "identificatore"),
            (
                "CALL p()",
                "procedura: COMMIT dentro solo fuori da un blocco",
            ),
            ("DO $$BEGIN NULL; END$$", "blocco anonimo"),
        ] {
            assert!(!is_transaction_control(sql), "{sql:?}: {server}");
        }
    }

    #[test]
    fn array_binary_decoding() {
        // int4[] = {1,NULL,3}
        let mut raw = Vec::new();
        for word in [1i32, 1, 23, 3, 1] {
            raw.extend_from_slice(&word.to_be_bytes());
        }
        for item in [Some(1i32), None, Some(3)] {
            match item {
                Some(v) => {
                    raw.extend_from_slice(&4i32.to_be_bytes());
                    raw.extend_from_slice(&v.to_be_bytes());
                }
                None => raw.extend_from_slice(&(-1i32).to_be_bytes()),
            }
        }
        assert_eq!(
            decode(&Type::INT4_ARRAY, &raw).unwrap(),
            json!([1, null, 3])
        );
        assert_eq!(money_text(-1230), "-12.30");

        // Dimensioni ostili: prodotto oltre `usize` o più elementi dei byte
        // ricevuti → errore, mai panico né allocazioni enormi.
        let mut hostile = Vec::new();
        for word in [6i32, 0, 23] {
            hostile.extend_from_slice(&word.to_be_bytes());
        }
        for _ in 0..6 {
            hostile.extend_from_slice(&i32::MAX.to_be_bytes());
            hostile.extend_from_slice(&1i32.to_be_bytes());
        }
        assert!(decode(&Type::INT4_ARRAY, &hostile).is_err());
        let mut short = Vec::new();
        for word in [1i32, 0, 23, 1000, 1] {
            short.extend_from_slice(&word.to_be_bytes());
        }
        assert!(decode(&Type::INT4_ARRAY, &short).is_err());
    }
}
