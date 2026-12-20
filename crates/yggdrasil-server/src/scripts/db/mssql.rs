//! SQL Server negli script (§11.3, §17, §18.1 della spec dei database).
//!
//! - **Flusso nostro**: il TCP lo apre [`connect::open_stream`] verso un
//!   indirizzo controllato, avvolto nel contatore dei byte ricevuti, e
//!   arriva a `tiberius::Client::connect` (con `compat_write()`): il driver
//!   non risolve né apre nulla. La `Config` si costruisce campo per campo
//!   (mai `from_ado_string`/`from_jdbc_string`), utente e password sempre
//!   dalla stringa (senza utente → `invalid_secret`), mai `instance_name`,
//!   `client_name` e `application_name` fissi (`yggdrasil`).
//! - **Reindirizzamento** (`Routing { host, port }`, Azure SQL): seguito
//!   **una volta** solo se il nuovo host è coperto dal permesso e dalla rete
//!   dello script ([`routed_uri`]) e passa [`resolve_checked`]; altrimenti
//!   `not_granted` (o il codice del controllo). Un secondo reindirizzamento
//!   → `not_granted`.
//! - **TLS**: `tiberius` non accetta un `ClientConfig` (P9, prova dei
//!   driver): radici del sistema (`rustls-native-certs`, come i webhook) più
//!   la radice di prova della `DestinationPolicy` nei test
//!   (`trust_cert_ca_bundle`), nome per SNI e verifica dalla stringa
//!   (`hostname_in_certificate`). Mai `trust_cert()`, che salta catena e
//!   nome. Quindi ogni piano con TLS è `EncryptionLevel::Required` con la
//!   verifica completa: `TlsPlan::Verify`; `VerifyCa` e `Prefer` (che la
//!   stringa di SQL Server non produce mai, §12.2) e `NoVerify`
//!   (`trust_server_certificate=true` verso un interno ammesso) verificano
//!   anch'essi catena e nome, più stretti della stringa e mai più larghi.
//!   Limite noto: un SQL Server di LAN con un certificato autofirmato non si
//!   raggiunge con `trust_server_certificate=true` (`tls`); resta
//!   `encrypt=false`. `TlsPlan::Disable` (solo verso un interno ammesso, mai
//!   verso un pubblico: [`TlsPlan`] dà `insecure` prima) è
//!   `EncryptionLevel::NotSupported`: nessun TLS, nemmeno per il login
//!   (`Off` cifrerebbe il login verificando il certificato); se il server
//!   impone la cifratura il driver passa al TLS con la verifica completa.
//! - **`query`** (§18.1): solo `SELECT` o `WITH` in testa, e in tutto il
//!   testo nessuna parola di controllo delle transazioni, `EXEC`, `BEGIN` né
//!   altre parole con effetti fuori transazione ([`check_query`]); poi
//!   `SET XACT_ABORT ON; BEGIN TRANSACTION` → enunciato → **sempre
//!   `ROLLBACK`**. La transazione si fissa (`@@TRANCOUNT` e
//!   `CURRENT_TRANSACTION_ID()` prima e dopo): un enunciato che la chiude o
//!   la cambia → chiusura e `invalid_request`. Un secondo insieme di
//!   risultati → `invalid_request` (dentro la transazione annullata).
//!   Lettura ferma a `max_rows + 1` righe: il resto si annulla sul server
//!   (attention) prima del `ROLLBACK`.
//! - **`execute` e `batch`**: nessuna parola di controllo delle transazioni
//!   in tutto il testo; `batch` comincia solo con `INSERT`, `UPDATE`,
//!   `DELETE`, `MERGE`, `WITH` o `SELECT` e non porta `EXEC` (una procedura
//!   potrebbe chiudere la transazione del `batch`). Dopo `execute`
//!   `@@TRANCOUNT` deve essere 0; dopo ogni enunciato del `batch` la
//!   transazione deve essere la stessa: altrimenti `ROLLBACK`, chiusura,
//!   `invalid_request`. Limite noto: un `SAVE TRANSACTION` con il suo
//!   `ROLLBACK` parziale non cambia né conto né id; le parole che servono
//!   sono rifiutate, quindi resta una difesa in profondità.
//! - **Parole** (lexer, fail closed): la parola in testa salta solo spazio,
//!   `\t`, `\n`, `\r`, `;` (enunciati vuoti, come `GO` lato client),
//!   commenti `/* */` annidati (non chiusi → rifiuto) e commenti `--` fino a
//!   `\n`; un commento `--` con un `\r` prima del `\n` è ambiguo (non si sa
//!   dove il server lo chiude) e si rifiuta. Le parole vietate si cercano
//!   nel testo intero **senza** saltare commenti né stringhe: ogni sequenza
//!   ASCII di lettere, cifre e `_` è una parola, ogni altro carattere la
//!   separa. Le parole vietate sono riservate in T-SQL: fuori da stringhe e
//!   commenti non hanno altri usi; dentro una stringa o un commento il
//!   rifiuto è un falso positivo voluto (i valori passano come parametri
//!   `@P1`). `GO` (comando dei client, non T-SQL) è vietato.
//! - **Tempo scaduto o caduta**: la connessione si chiude sempre con un
//!   task a parte che manda l'attention (`cancel_query`: il server ferma il
//!   lotto) e chiude il flusso; la chiusura della sessione annulla ogni
//!   transazione aperta. `XACT_ABORT ON` annulla la transazione anche a un
//!   errore o a un'attention.
//! - Sessione: SQL Server non ha un fuso di sessione; `datetimeoffset`
//!   arriva in UTC con `Z`, `datetime`/`datetime2` senza fuso.
//!
//! Nessun testo del driver esce di qui: solo codici, il messaggio del
//! server per `database` (il numero d'errore come `sqlstate`) e testi
//! nostri per `invalid_request` e `unsupported_type`.

use std::borrow::Cow;
use std::fmt;
use std::time::{Duration, Instant};

use futures::TryStreamExt;
use serde_json::{Map, Value};
use tiberius::{
    AuthMethod, Client, ColumnData, ColumnType, Config, EncryptionLevel, Query, QueryItem,
};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};
use yggdrasil_heimdall::limits::DB_CONNECT_TIMEOUT_S;
use yggdrasil_wire::scripts::{DatabaseGrant, NetworkGrant};

use super::DbFail;
use super::connect::{
    CheckedTarget, ConnectCtx, CountedStream, DbCode, TlsPlan, WireBudget, open_stream,
    resolve_checked,
};
use super::uri::DbUri;
use super::value::{
    self, ColType, Column, binary_json, column_names, date_text, float_json, float32_json,
    int_json, time_text,
};
use crate::services::scripts::db_hosts_covered;

/// Tempo massimo per l'attention e la chiusura dopo un tempo scaduto o la
/// caduta della corsa.
const CANCEL_WAIT: Duration = Duration::from_secs(2);
/// Tempo per scartare il resto di una risposta letta in parte.
const DRAIN_WAIT: Duration = Duration::from_secs(1);
/// Nome del client e dell'applicazione nel login (mai l'host della
/// macchina, predefinito del driver).
const CLIENT_NAME: &str = "yggdrasil";
/// Errori del motore per l'autenticazione: 18456 login fallito, 18452
/// login non fidato, 18486 conto bloccato, 18487 e 18488 password scaduta
/// o da cambiare, 4060 database della stringa non aperto per l'utente.
/// 18470 conto disabilitato, 18457 e 18458 nome o password non validi.
const AUTH_ERRORS: [u32; 9] = [18456, 18452, 18486, 18487, 18488, 4060, 18470, 18457, 18458];
/// «Transaction count after EXECUTE indicates a mismatching number of
/// BEGIN and COMMIT statements»: l'enunciato ha aperto o chiuso una
/// transazione.
const TRAN_COUNT_CHANGED: u32 = 266;

type MsStream = Compat<CountedStream<TcpStream>>;

// -------------------------------------------------------------- errori ----

/// Un errore del driver come codice (§20.1): mai il suo testo, salvo il
/// messaggio del server per `database` (con il numero d'errore come
/// `sqlstate`). Oltre il tetto dei byte ricevuti: `network`.
fn fail_of(error: &tiberius::error::Error, budget: &WireBudget) -> DbFail {
    use tiberius::error::Error as E;
    if budget.exceeded() {
        return DbFail::code(DbCode::Network);
    }
    match error {
        // 266: il numero di transazioni dopo l'enunciato è cambiato (un
        // `BEGIN TRAN` o un `COMMIT` dentro `sp_executesql`).
        E::Server(token) if token.code() == TRAN_COUNT_CHANGED => {
            DbFail::invalid(TRANSACTION_CHANGED.to_string())
        }
        E::Server(token) if AUTH_ERRORS.contains(&token.code()) => DbFail::code(DbCode::Auth),
        E::Server(token) => DbFail {
            code: DbCode::Database,
            message: Some(token.message().to_string()),
            sqlstate: Some(token.code().to_string()),
            index: None,
        },
        E::Tls(_) => DbFail::code(DbCode::Tls),
        // Il server non accetta il livello di cifratura chiesto (TLS
        // richiesto e non offerto): un problema di TLS, non di rete.
        E::Protocol(text) if text.contains("encryption level") => DbFail::code(DbCode::Tls),
        E::Conversion(_) | E::Encoding(_) | E::Utf8 | E::Utf16 => DbFail {
            code: DbCode::UnsupportedType,
            message: Some("valore non convertibile dal database".to_string()),
            sqlstate: None,
            index: None,
        },
        _ => DbFail::code(DbCode::Network),
    }
}

// ------------------------------------------------------------- parole ----

/// Messaggio di `invalid_request` per il controllo delle transazioni.
const TRANSACTION_CONTROL: &str =
    "controllo delle transazioni non ammesso: per più scritture insieme usa db.batch";
/// Messaggio di `invalid_request` per una `query` che non è una lettura.
const NOT_A_READ: &str = "query ammette solo letture (SELECT, WITH) senza EXEC, BEGIN né \
                          controllo delle transazioni: per scrivere usa db.execute";
/// Messaggio di `invalid_request` per un enunciato di `batch` non ammesso.
const NOT_A_BATCH_WRITE: &str = "batch ammette solo INSERT, UPDATE, DELETE, MERGE, WITH e \
                                 SELECT, senza EXEC";
/// Messaggio di `invalid_request` per un enunciato senza parola iniziale
/// riconoscibile.
const UNRECOGNIZED: &str = "enunciato non riconosciuto: deve cominciare con una parola chiave";
/// Messaggio di `invalid_request` per una transazione chiusa o cambiata da
/// un enunciato.
const TRANSACTION_CHANGED: &str =
    "transazione chiusa o cambiata da un enunciato: annullata e connessione chiusa";

/// Parole vietate ovunque in `execute`, `batch` e `query`: il controllo
/// delle transazioni (`COMMIT`, `ROLLBACK`, `SAVE TRAN`, `BEGIN TRAN`,
/// `BEGIN DISTRIBUTED`, `SET TRANSACTION`, `SET XACT_ABORT`, `SET
/// IMPLICIT_TRANSACTIONS`) e `GO` (separatore dei client, non T-SQL).
const TRANSACTION_WORDS: [&str; 9] = [
    "COMMIT",
    "ROLLBACK",
    "SAVE",
    "TRAN",
    "TRANSACTION",
    "DISTRIBUTED",
    "XACT_ABORT",
    "IMPLICIT_TRANSACTIONS",
    "GO",
];
/// Parole vietate in più in `query`: SQL dinamico e procedure (`EXEC`), i
/// blocchi `BEGIN`, le istruzioni con effetti fuori transazione o verso
/// altri server, e (difesa in profondità: il `ROLLBACK` non basta se un
/// aggiramento chiude la transazione) le scritture, il DDL, i permessi,
/// `SELECT … INTO`, `USE` e `SET` (stato della sessione).
const QUERY_WORDS: [&str; 31] = [
    "INSERT",
    "UPDATE",
    "UPDATETEXT",
    "WRITETEXT",
    "READTEXT",
    "DELETE",
    "MERGE",
    "TRUNCATE",
    "CREATE",
    "ALTER",
    "DROP",
    "GRANT",
    "REVOKE",
    "DENY",
    "INTO",
    "USE",
    "SET",
    "BEGIN",
    "EXEC",
    "EXECUTE",
    "KILL",
    "SHUTDOWN",
    "DBCC",
    "RECONFIGURE",
    "BACKUP",
    "RESTORE",
    "CHECKPOINT",
    "BULK",
    "OPENROWSET",
    "OPENDATASOURCE",
    "OPENQUERY",
];
/// Parole vietate in più nei `batch`: una procedura o il SQL dinamico
/// potrebbero chiudere la transazione del `batch`.
const BATCH_WORDS: [&str; 2] = ["EXEC", "EXECUTE"];
/// Le parole con cui può cominciare l'enunciato di `query`.
const READ_WORDS: [&str; 2] = ["SELECT", "WITH"];
/// Le parole con cui può cominciare un enunciato di `batch` (un nome di
/// procedura in testa la eseguirebbe senza `EXEC`).
const BATCH_LEADING: [&str; 6] = ["INSERT", "UPDATE", "DELETE", "MERGE", "WITH", "SELECT"];

/// Solo per i test della difesa a valle: salta il controllo delle parole,
/// così un enunciato rifiutato arriva al server.
#[cfg(feature = "test-fixtures")]
static BYPASS_KEYWORD_CHECK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Solo per i test (nextest: un processo per test): vedi
/// [`BYPASS_KEYWORD_CHECK`].
#[cfg(feature = "test-fixtures")]
pub fn bypass_mssql_keyword_check(on: bool) {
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

/// Un pezzo del testo per il controllo delle parole.
#[derive(Debug, PartialEq)]
enum Token {
    /// Sequenza ASCII di lettere, cifre e `_` che comincia con una lettera
    /// o `_`, in maiuscolo: una parola (o un identificatore) intera.
    Word(String),
    /// Sequenza di lettere, cifre e `_` dentro un letterale numerico
    /// (comincia con una cifra; `.` e il segno dell'esponente la
    /// continuano e la dividono), in maiuscolo. Il lexer di T-SQL chiude il
    /// numero al primo carattere che non lo continua e comincia lì una
    /// parola nuova (`1COMMIT` è `1` più `COMMIT`, `0x1ROLLBACK` è `0x1`
    /// più `ROLLBACK`, `1e1KILL` è `1e1` più `KILL`): una parola vietata
    /// alla fine del pezzo si rifiuta, dovunque il server chiuda il numero.
    Glued(String),
}

/// I pezzi del testo intero: ogni carattere fuori da lettere, cifre e `_`
/// ASCII (anche dentro stringhe, commenti e identificatori fra parentesi)
/// separa, salvo `.` e il segno dell'esponente dentro un numero. Più
/// severo del lexer: nessuna parola si nasconde in un commento, in un
/// carattere che il server leggerebbe come spazio o dietro un numero.
fn tokens(sql: &str) -> Vec<Token> {
    let bytes = sql.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !word(bytes[at]) {
            at += 1;
            continue;
        }
        let start = at;
        if bytes[at].is_ascii_digit() {
            while at < bytes.len() {
                let b = bytes[at];
                let sign =
                    matches!(b, b'+' | b'-') && at > start && matches!(bytes[at - 1], b'e' | b'E');
                if word(b) || b == b'.' || sign {
                    at += 1;
                } else {
                    break;
                }
            }
            found.extend(
                sql[start..at]
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|piece| !piece.is_empty())
                    .map(|piece| Token::Glued(piece.to_ascii_uppercase())),
            );
        } else {
            while at < bytes.len() && word(bytes[at]) {
                at += 1;
            }
            found.push(Token::Word(sql[start..at].to_ascii_uppercase()));
        }
    }
    found
}

/// La prima parola dell'enunciato in maiuscolo, saltando spazio, `\t`,
/// `\n`, `\r`, `;`, commenti `/* */` annidati e `--` fino a `\n`. `None`
/// (fail closed) per un commento a blocco non chiuso, per un commento di
/// riga con un `\r` prima del suo `\n` (dove il server lo chiuda non è
/// certo), per un testo vuoto o per un altro primo carattere.
fn leading_word(sql: &str) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if matches!(rest[0], b' ' | b'\t' | b'\n' | b'\r' | b';') {
            at += 1;
        } else if rest.starts_with(b"--") {
            let end = rest.iter().position(|b| *b == b'\n')?;
            if rest[..end].contains(&b'\r') {
                return None;
            }
            at += end + 1;
        } else if rest.starts_with(b"/*") {
            let mut depth = 0usize;
            let mut i = 0;
            loop {
                if rest.get(i..i + 2) == Some(b"/*") {
                    depth += 1;
                    i += 2;
                } else if rest.get(i..i + 2) == Some(b"*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else if i >= rest.len() {
                    return None;
                } else {
                    i += 1;
                }
            }
            at += i;
        } else {
            let len = rest
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                .count();
            if len == 0 || !rest[0].is_ascii_alphabetic() {
                return None;
            }
            return Some(sql[at..at + len].to_ascii_uppercase());
        }
    }
    None
}

fn has_any(sql: &str, lists: &[&[&str]]) -> bool {
    let words = || lists.iter().flat_map(|list| list.iter());
    tokens(sql).iter().any(|token| match token {
        Token::Word(word) => words().any(|w| w == word),
        Token::Glued(piece) => words().any(|w| piece.ends_with(w)),
    })
}

/// L'enunciato di `query` (§18.1): comincia con `SELECT` o `WITH` e non
/// porta in nessun punto le parole vietate ([`TRANSACTION_WORDS`],
/// [`QUERY_WORDS`]) → altrimenti `invalid_request`.
pub(crate) fn check_query(sql: &str) -> Result<(), DbFail> {
    if keyword_check_bypassed() {
        return Ok(());
    }
    let read = leading_word(sql).is_some_and(|word| READ_WORDS.contains(&word.as_str()));
    if !read || has_any(sql, &[&TRANSACTION_WORDS, &QUERY_WORDS]) {
        return Err(DbFail::invalid(NOT_A_READ.to_string()));
    }
    Ok(())
}

/// L'enunciato di `execute`: una parola in testa e nessuna parola di
/// controllo delle transazioni in tutto il testo.
pub(crate) fn check_statement(sql: &str) -> Result<(), DbFail> {
    if keyword_check_bypassed() {
        return Ok(());
    }
    if has_any(sql, &[&TRANSACTION_WORDS]) {
        return Err(DbFail::invalid(TRANSACTION_CONTROL.to_string()));
    }
    if leading_word(sql).is_none() {
        return Err(DbFail::invalid(UNRECOGNIZED.to_string()));
    }
    Ok(())
}

/// Ogni enunciato di `batch`, con l'indice: le regole di
/// [`check_statement`], più la parola in testa fra [`BATCH_LEADING`] e
/// niente `EXEC`. Si chiama anche prima dell'audit.
pub(crate) fn check_batch<'a>(statements: impl Iterator<Item = &'a str>) -> Result<(), DbFail> {
    for (index, sql) in statements.enumerate() {
        let checked = check_statement(sql).and_then(|()| {
            if keyword_check_bypassed() {
                return Ok(());
            }
            let leading =
                leading_word(sql).is_some_and(|word| BATCH_LEADING.contains(&word.as_str()));
            if !leading || has_any(sql, &[&BATCH_WORDS]) {
                return Err(DbFail::invalid(NOT_A_BATCH_WRITE.to_string()));
            }
            Ok(())
        });
        checked.map_err(|mut fail| {
            fail.index = u32::try_from(index).ok();
            fail
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------- reindirizzo ----

/// La stringa verso cui un `Routing { host, port }` reindirizza, se il
/// nuovo host è coperto dal permesso (`hosts`) e dalla rete dello script
/// con lo schema del motore; altrimenti `not_granted`. Un host vuoto, con
/// un'istanza (`\`), una porta 0 o caratteri fuori da un nome DNS o da un
/// IP → `not_granted`. Il controllo degli indirizzi viene dopo
/// ([`resolve_checked`]).
pub(crate) fn routed_uri(
    uri: &DbUri,
    host: &str,
    port: u16,
    grant: &DatabaseGrant,
    network: &[NetworkGrant],
) -> Result<DbUri, DbCode> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let valid = !host.is_empty()
        && port != 0
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    if !valid {
        return Err(DbCode::NotGranted);
    }
    let routed = DbUri {
        engine: uri.engine,
        hosts: vec![(host, port)],
        username: uri.username.clone(),
        password: uri.password.clone(),
        database: uri.database.clone(),
        tls: uri.tls,
        options: uri.options.clone(),
    };
    if db_hosts_covered(grant, &routed, network) {
        Ok(routed)
    } else {
        Err(DbCode::NotGranted)
    }
}

// ---------------------------------------------------------------- valori ----

/// Tipo della colonna (§17.1).
fn col_type(ty: ColumnType) -> ColType {
    use ColumnType::*;
    match ty {
        Bit | Bitn => ColType::Bool,
        Int1 | Int2 | Int4 | Int8 | Intn => ColType::Int,
        Float4 | Float8 | Floatn => ColType::Float,
        Money | Money4 | Decimaln | Numericn => ColType::Decimal,
        Guid => ColType::Uuid,
        Daten => ColType::Date,
        Timen => ColType::Time,
        Datetime | Datetime4 | Datetimen | Datetime2 => ColType::Datetime,
        DatetimeOffsetn => ColType::DatetimeTz,
        BigVarChar | BigChar | NVarchar | NChar | Text | NText | Xml => ColType::Text,
        BigVarBin | BigBinary | Image => ColType::Binary,
        Null | Udt | SSVariant => ColType::Other,
    }
}

/// Un decimale esatto da intero scalato: `1230` con scala 2 → `"12.30"`.
fn numeric_text(value: i128, scale: u8) -> String {
    let digits = value.unsigned_abs().to_string();
    let sign = if value < 0 { "-" } else { "" };
    let scale = usize::from(scale);
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (int, frac) = padded.split_at(padded.len() - scale);
    format!("{sign}{int}.{frac}")
}

/// Il massimo intero scalato di `money` che torna esatto dal `f64` del
/// driver: 2⁵⁰ (errore di `n / 10⁴ · 10⁴` al più |n| · 2⁻⁵² ≤ 0,25).
const MONEY_EXACT: f64 = 1_125_899_906_842_624.0;

/// `money` e `smallmoney` con le loro 4 cifre decimali (§17.1, testo
/// esatto). Il driver li consegna come `f64` (intero scalato / 10⁴):
/// esatti fino a ±2⁵⁰ / 10⁴ (circa 112 miliardi), oltre `Err`
/// (`unsupported_type` con il nome della colonna: leggere
/// `CAST(col AS decimal(19,4))`), mai un valore alterato.
fn money_text(v: f64) -> Result<String, ()> {
    if !v.is_finite() {
        return Err(());
    }
    let scaled = (v * 1e4).round();
    if scaled.abs() > MONEY_EXACT {
        return Err(());
    }
    Ok(numeric_text(scaled as i128, 4))
}

/// La data `days` giorni dopo `base`.
fn date_after(base: jiff::civil::Date, days: i64) -> Result<jiff::civil::Date, ()> {
    base.checked_add(jiff::SignedDuration::from_hours(days.saturating_mul(24)))
        .map_err(|_| ())
}

fn date_of(d: jiff::civil::Date) -> String {
    date_text(i32::from(d.year()), d.month() as u8, d.day() as u8)
}

/// Un `time` di SQL Server: `increments` unità di 10⁻ˢᶜᵃˡᵃ secondi dalla
/// mezzanotte, in microsecondi (la settima cifra si tronca).
fn time_of(increments: u64, scale: u8) -> Result<String, ()> {
    if scale > 7 {
        return Err(());
    }
    let micros = if scale <= 6 {
        increments
            .checked_mul(10u64.pow(u32::from(6 - scale)))
            .ok_or(())?
    } else {
        increments / 10
    };
    let seconds = micros / 1_000_000;
    if seconds >= 86_400 {
        return Err(());
    }
    Ok(time_text(
        u8::try_from(seconds / 3600).map_err(|_| ())?,
        u8::try_from(seconds / 60 % 60).map_err(|_| ())?,
        u8::try_from(seconds % 60).map_err(|_| ())?,
        u32::try_from(micros % 1_000_000).map_err(|_| ())?,
    ))
}

fn epoch_0001() -> jiff::civil::Date {
    jiff::civil::date(1, 1, 1)
}

fn epoch_1900() -> jiff::civil::Date {
    jiff::civil::date(1900, 1, 1)
}

/// Un valore (§17.1); `Err` per un tipo non convertibile.
fn decode(ty: ColType, data: &ColumnData<'static>) -> Result<Value, ()> {
    use ColumnData as D;
    Ok(match data {
        D::U8(Some(n)) => int_json(i128::from(*n)),
        D::I16(Some(n)) => int_json(i128::from(*n)),
        D::I32(Some(n)) => int_json(i128::from(*n)),
        D::I64(Some(n)) => int_json(i128::from(*n)),
        D::F32(Some(f)) => float32_json(*f),
        D::F64(Some(f)) if ty == ColType::Decimal => Value::String(money_text(*f)?),
        D::F64(Some(f)) => float_json(*f),
        D::Bit(Some(b)) => Value::Bool(*b),
        D::String(Some(text)) => Value::String(text.to_string()),
        D::Guid(Some(uuid)) => Value::String(uuid.to_string().to_ascii_lowercase()),
        // Un tipo definito dall'utente (geometrie, `hierarchyid`) arriva
        // come binario: non convertibile.
        D::Binary(Some(_)) if ty == ColType::Other => return Err(()),
        D::Binary(Some(bytes)) => binary_json(bytes),
        D::Numeric(Some(n)) => Value::String(numeric_text(n.value(), n.scale())),
        D::Xml(Some(xml)) => Value::String(xml.to_string()),
        D::DateTime(Some(dt)) => {
            let date = date_after(epoch_1900(), i64::from(dt.days()))?;
            // 1/300 di secondo, arrotondato al microsecondo.
            let micros = (u64::from(dt.seconds_fragments()) * 10_000 + 1) / 3;
            let increments = micros.min(86_399_999_999);
            Value::String(format!("{}T{}", date_of(date), time_of(increments, 6)?))
        }
        D::SmallDateTime(Some(dt)) => {
            // Giorni dal 1900 e minuti dalla mezzanotte.
            let date = date_after(epoch_1900(), i64::from(dt.days()))?;
            let seconds = u64::from(dt.seconds_fragments()) * 60;
            Value::String(format!("{}T{}", date_of(date), time_of(seconds, 0)?))
        }
        D::Time(Some(t)) => Value::String(time_of(t.increments(), t.scale())?),
        D::Date(Some(d)) => Value::String(date_of(date_after(epoch_0001(), i64::from(d.days()))?)),
        D::DateTime2(Some(dt)) => {
            let date = date_after(epoch_0001(), i64::from(dt.date().days()))?;
            let time = time_of(dt.time().increments(), dt.time().scale())?;
            Value::String(format!("{}T{time}", date_of(date)))
        }
        // La parte `datetime2` di un `datetimeoffset` è già in UTC (TDS).
        D::DateTimeOffset(Some(dto)) => {
            let dt = dto.datetime2();
            let date = date_after(epoch_0001(), i64::from(dt.date().days()))?;
            let time = time_of(dt.time().increments(), dt.time().scale())?;
            Value::String(format!("{}T{time}Z", date_of(date)))
        }
        _ => Value::Null,
    })
}

fn columns_of(columns: &[tiberius::Column]) -> Result<Vec<Column>, DbFail> {
    let raw: Vec<Option<String>> = columns.iter().map(|c| Some(c.name().to_string())).collect();
    let names =
        column_names(&raw).map_err(|_| DbFail::invalid(value::DUPLICATE_COLUMNS.to_string()))?;
    Ok(names
        .into_iter()
        .zip(columns)
        .map(|(name, column)| Column {
            name,
            ty: col_type(column.column_type()),
        })
        .collect())
}

fn row_json(row: &tiberius::Row, columns: &[Column]) -> Result<Map<String, Value>, DbFail> {
    let mut out = Map::new();
    for (column, (_, data)) in columns.iter().zip(row.cells()) {
        let value = decode(column.ty, data).map_err(|()| DbFail {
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

/// Un valore JSON come parametro (§17.3): `null` (testo nullo, il motore
/// lo converte), booleano come `bit`, intero entro ±(2⁵³ − 1) a 64 bit,
/// altro numero `float`, testo `nvarchar`, oggetto o lista come testo JSON.
fn param_of(value: &Value) -> ColumnData<'static> {
    match value {
        Value::Null => ColumnData::String(None),
        Value::Bool(b) => ColumnData::Bit(Some(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) if i128::from(i).abs() <= value::MAX_SAFE_INT => ColumnData::I64(Some(i)),
            _ => ColumnData::F64(Some(n.as_f64().unwrap_or(f64::NAN))),
        },
        Value::String(text) => ColumnData::String(Some(Cow::Owned(text.clone()))),
        other => ColumnData::String(Some(Cow::Owned(other.to_string()))),
    }
}

fn query_of<'a>(sql: &'a str, params: &[Value]) -> Query<'a> {
    let mut query = Query::new(sql);
    for param in params {
        query.bind(param_of(param));
    }
    query
}

// ------------------------------------------------------------ connessione ----

/// Il risultato di `query` prima della maschera.
pub(crate) struct QueryOut {
    pub columns: Vec<Column>,
    pub rows: Vec<Map<String, Value>>,
    pub truncated: bool,
}

/// Il livello di cifratura di un piano (vedi il doc del modulo).
fn encryption_of(plan: TlsPlan) -> EncryptionLevel {
    match plan {
        TlsPlan::Disable => EncryptionLevel::NotSupported,
        TlsPlan::Verify | TlsPlan::VerifyCa | TlsPlan::NoVerify | TlsPlan::Prefer => {
            EncryptionLevel::Required
        }
    }
}

/// La `Config` del driver campo per campo: nome dalla stringa per il login
/// e per il certificato, utente e password della stringa, radici del
/// sistema (più quella di prova nei test), mai `trust_cert`.
fn config_for(
    target: &CheckedTarget,
    user: &str,
    uri: &DbUri,
    plan: TlsPlan,
    ctx: &ConnectCtx,
) -> Config {
    let mut config = Config::new();
    config.host(target.host());
    config.port(target.port());
    if let Some(database) = uri.database.as_deref().filter(|d| !d.is_empty()) {
        config.database(database);
    }
    config.application_name(CLIENT_NAME);
    config.client_name(CLIENT_NAME);
    // Limite noto del driver: `AuthMethod` copia la password in un testo
    // che non si azzera; la `Config` cade subito dopo l'apertura.
    let password = uri.password.as_ref().map_or("", |p| p.as_str());
    config.authentication(AuthMethod::sql_server(user, password));
    config.encryption(encryption_of(plan));
    config.hostname_in_certificate(target.host());
    // I tempi li governa il mediatore (operazione e passo).
    config.handshake_timeout(None);
    config.command_timeout(None);
    #[cfg(any(test, feature = "test-fixtures"))]
    if let Some(pem) = &ctx.policy.extra_root_pem {
        config.trust_cert_ca_bundle(pem.to_vec());
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    let _ = ctx;
    config
}

/// Il permesso e la rete dello script, per decidere un reindirizzamento.
pub(crate) struct RouteScope<'a> {
    pub grant: &'a DatabaseGrant,
    pub network: &'a [NetworkGrant],
}

/// Una connessione a SQL Server di una corsa.
pub(crate) struct MsConn {
    client: Option<Box<Client<MsStream>>>,
    budget: WireBudget,
}

impl fmt::Debug for MsConn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MsConn")
            .field("open", &self.client.is_some())
            .finish_non_exhaustive()
    }
}

/// Come è finito un tentativo di apertura.
enum Attempt {
    Open(MsConn),
    Routed(String, u16),
}

/// Il conto di `@@TRANCOUNT` e l'id della transazione corrente (0 fuori da
/// una transazione), dall'ultima riga del lotto `sql`.
async fn tran_state(
    client: &mut Client<MsStream>,
    sql: &str,
    budget: &WireBudget,
) -> Result<(i64, i64), DbFail> {
    let fail = |e: tiberius::error::Error| fail_of(&e, budget);
    let row = client
        .simple_query(sql)
        .await
        .map_err(fail)?
        .into_row()
        .await
        .map_err(fail)?
        .ok_or(DbFail::code(DbCode::Network))?;
    let count = row.try_get::<i32, _>(0).map_err(fail)?.map_or(0, i64::from);
    let id = row.try_get::<i64, _>(1).map_err(fail)?.unwrap_or(0);
    Ok((count, id))
}

/// `@@TRANCOUNT` e `CURRENT_TRANSACTION_ID()`.
const TRAN_STATE: &str = "SELECT @@TRANCOUNT, CAST(CURRENT_TRANSACTION_ID() AS bigint)";
/// Impostazioni di ogni operazione: errore → transazione annullata e lotto
/// interrotto; niente transazioni implicite.
const SESSION: &str = "SET XACT_ABORT ON; SET IMPLICIT_TRANSACTIONS OFF";

/// Esegue un lotto nostro e ne scarta i risultati.
async fn run(client: &mut Client<MsStream>, sql: &str, budget: &WireBudget) -> Result<(), DbFail> {
    client
        .simple_query(sql)
        .await
        .map_err(|e| fail_of(&e, budget))?
        .into_results()
        .await
        .map_err(|e| fail_of(&e, budget))?;
    Ok(())
}

impl MsConn {
    /// Apre la connessione sul flusso controllato: utente e password della
    /// stringa, TLS del piano. Connessione, TLS e login entro
    /// `min(3 s, deadline)`. Un reindirizzamento si segue una volta sola,
    /// solo verso un host coperto da `scope` e controllato.
    pub(crate) async fn open(
        target: &CheckedTarget,
        uri: &DbUri,
        plan: TlsPlan,
        ctx: &ConnectCtx,
        deadline: Instant,
        scope: RouteScope<'_>,
    ) -> Result<MsConn, DbFail> {
        let Some(user) = uri.username.as_deref().filter(|u| !u.is_empty()) else {
            return Err(DbFail::code(DbCode::InvalidSecret));
        };
        match Self::attempt(target, user, uri, plan, ctx, deadline).await? {
            Attempt::Open(conn) => Ok(conn),
            Attempt::Routed(host, port) => {
                tracing::debug!("database: reindirizzamento di SQL Server");
                let routed = routed_uri(uri, &host, port, scope.grant, scope.network)?;
                let (host, port) = routed.hosts.first().cloned().ok_or(DbCode::NotGranted)?;
                let target = resolve_checked(&host, port, ctx).await?;
                let plan = target.tls_plan(routed.tls)?;
                match Self::attempt(&target, user, &routed, plan, ctx, deadline).await? {
                    Attempt::Open(conn) => Ok(conn),
                    Attempt::Routed(..) => Err(DbFail::code(DbCode::NotGranted)),
                }
            }
        }
    }

    async fn attempt(
        target: &CheckedTarget,
        user: &str,
        uri: &DbUri,
        plan: TlsPlan,
        ctx: &ConnectCtx,
        deadline: Instant,
    ) -> Result<Attempt, DbFail> {
        let until = deadline.min(Instant::now() + Duration::from_secs(DB_CONNECT_TIMEOUT_S));
        let config = config_for(target, user, uri, plan, ctx);
        let stream = open_stream(target, until).await.map_err(DbFail::code)?;
        let budget = stream.budget();
        let connected = tokio::time::timeout_at(
            tokio::time::Instant::from_std(until),
            Client::connect(config, stream.compat_write()),
        )
        .await
        .map_err(|_| DbFail::code(DbCode::Timeout))?;
        let client = match connected {
            Ok(client) => client,
            Err(tiberius::error::Error::Routing { host, port }) => {
                return Ok(Attempt::Routed(host, port));
            }
            Err(error) => return Err(fail_of(&error, &budget)),
        };
        Ok(Attempt::Open(MsConn {
            client: Some(Box::new(client)),
            budget,
        }))
    }

    /// Il contatore dei byte ricevuti, da riazzerare a ogni operazione.
    pub(crate) fn budget(&self) -> &WireBudget {
        &self.budget
    }

    /// La connessione è aperta (non chiusa dopo una transazione rotta).
    pub(crate) fn is_open(&self) -> bool {
        self.client.is_some()
    }

    fn parts(&mut self) -> Result<(&mut Client<MsStream>, WireBudget), DbFail> {
        let budget = self.budget.clone();
        let client = self.client.as_mut().ok_or(DbFail::code(DbCode::Network))?;
        Ok((client, budget))
    }

    /// `query` (§18.1): parole di lettura ([`check_query`]), `SET
    /// XACT_ABORT ON; BEGIN TRANSACTION` con la transazione fissata,
    /// lettura fino a `max_rows + 1` righe, controllo della transazione e
    /// sempre `ROLLBACK`. `max_bytes` è il tetto della risposta: oltre,
    /// `too_large`.
    pub(crate) async fn query(
        &mut self,
        sql: &str,
        params: &[Value],
        max_rows: usize,
        max_bytes: usize,
    ) -> Result<QueryOut, DbFail> {
        check_query(sql)?;
        let (client, budget) = self.parts()?;
        let begin = format!("{SESSION}; BEGIN TRANSACTION; {TRAN_STATE}");
        let pinned = match tran_state(client, &begin, &budget).await {
            Ok(state) => state,
            Err(fail) => return Err(self.after_failure(fail).await),
        };
        let (read, clean) = read_rows(client, sql, params, max_rows, max_bytes, &budget).await;
        if !clean {
            // Resto della risposta non scartato in tempo: la connessione si
            // chiude (attention e chiusura della sessione, che annulla la
            // transazione); le righe lette valgono.
            self.close();
            return read;
        }
        if let Err(fail) = &read
            && matches!(fail.code, DbCode::Network | DbCode::Tls | DbCode::Timeout)
        {
            self.close();
            return read;
        }
        // Difesa in profondità: prima del `ROLLBACK` la transazione dev'essere
        // ancora quella fissata, anche dopo un errore del server.
        let outcome = async {
            let state = tran_state(client, TRAN_STATE, &budget).await?;
            run(client, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION", &budget).await?;
            Ok::<(i64, i64), DbFail>(state)
        }
        .await
        .map(|state| (state == pinned && pinned.0 == 1, state));
        match (outcome, read) {
            (Ok((true, _)), Err(fail)) => Err(self.after_failure(fail).await),
            (Ok((true, _)), ok) => ok,
            // Errore ordinario con `XACT_ABORT ON`: il server ha già
            // annullato la transazione (conto 0), niente di pendente; la
            // connessione resta aperta come per gli altri motori (§19).
            (Ok((false, (0, _))), Err(fail))
                if fail.message.as_deref() != Some(TRANSACTION_CHANGED) =>
            {
                Err(self.after_failure(fail).await)
            }
            (Ok((false, _)), read) => {
                // Transazione cambiata o ancora aperta: la connessione si
                // chiude (fail closed); dopo un errore vale quello del server.
                self.close();
                match read {
                    Err(fail) => Err(fail),
                    Ok(_) => {
                        tracing::warn!(
                            "database: una query ha chiuso o cambiato la sua transazione"
                        );
                        Err(DbFail::invalid(TRANSACTION_CHANGED.to_string()))
                    }
                }
            }
            (Err(fail), read) => {
                // Controllo o annullamento non riuscito: la connessione si
                // chiude e la chiusura della sessione annulla la transazione.
                self.close();
                Err(read.err().unwrap_or(fail))
            }
        }
    }

    /// Prima di `execute` (e dell'audit): parole controllate, sessione
    /// impostata e nessuna transazione aperta.
    pub(crate) async fn prepare(&mut self, sql: &str) -> Result<(), DbFail> {
        check_statement(sql)?;
        let (client, budget) = self.parts()?;
        let state = tran_state(client, &format!("{SESSION}; {TRAN_STATE}"), &budget).await;
        match state {
            Ok((0, _)) => Ok(()),
            Ok(_) => Err(self.left_open().await),
            Err(fail) => Err(self.after_failure(fail).await),
        }
    }

    /// `execute` (l'audit è già scritto): righe toccate di tutti gli
    /// enunciati. Una transazione rimasta aperta → `ROLLBACK`, chiusura,
    /// `invalid_request`.
    pub(crate) async fn execute(&mut self, sql: &str, params: &[Value]) -> Result<u64, DbFail> {
        let (client, budget) = self.parts()?;
        let result = query_of(sql, params)
            .execute(client)
            .await
            .map(|r| r.total())
            .map_err(|e| fail_of(&e, &budget));
        if let Err(fail) = &result
            && matches!(fail.code, DbCode::Network | DbCode::Tls | DbCode::Timeout)
        {
            self.close();
            return result;
        }
        match tran_state(client, TRAN_STATE, &budget).await {
            Ok((0, _)) => match result {
                Err(fail) => Err(self.after_failure(fail).await),
                ok => ok,
            },
            Ok(_) => Err(self.left_open().await),
            Err(fail) => Err(self.after_failure(fail).await),
        }
    }

    /// `batch` (§16.5): una transazione fissata, `ROLLBACK` al primo errore
    /// con l'indice dell'enunciato; dopo ogni enunciato la transazione deve
    /// essere la stessa, altrimenti `ROLLBACK`, chiusura e
    /// `invalid_request`.
    pub(crate) async fn batch(
        &mut self,
        statements: &[(&str, &[Value])],
    ) -> Result<Vec<u64>, DbFail> {
        check_batch(statements.iter().map(|(sql, _)| *sql))?;
        let (client, budget) = self.parts()?;
        let begin = format!("{SESSION}; BEGIN TRANSACTION; {TRAN_STATE}");
        let outcome = async {
            let pinned = tran_state(client, &begin, &budget)
                .await
                .map_err(Ended::Fail)?;
            if pinned.0 != 1 {
                return Err(Ended::Broken(None));
            }
            let mut affected = Vec::with_capacity(statements.len());
            for (index, (sql, params)) in statements.iter().enumerate() {
                let index = u32::try_from(index).ok();
                match query_of(sql, params).execute(client).await {
                    Ok(result) => affected.push(result.total()),
                    Err(error) => {
                        let mut fail = fail_of(&error, &budget);
                        fail.index = index;
                        if !matches!(fail.code, DbCode::Network | DbCode::Tls) {
                            run(client, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION", &budget)
                                .await
                                .map_err(Ended::Fail)?;
                        }
                        return Err(Ended::Fail(fail));
                    }
                }
                if tran_state(client, TRAN_STATE, &budget)
                    .await
                    .map_err(Ended::Fail)?
                    != pinned
                {
                    return Err(Ended::Broken(index));
                }
            }
            run(client, "COMMIT TRANSACTION", &budget)
                .await
                .map_err(Ended::Fail)?;
            if tran_state(client, TRAN_STATE, &budget)
                .await
                .map_err(Ended::Fail)?
                .0
                != 0
            {
                return Err(Ended::Broken(None));
            }
            Ok(affected)
        }
        .await;
        match outcome {
            Ok(affected) => Ok(affected),
            Err(Ended::Fail(fail)) => Err(self.after_failure(fail).await),
            Err(Ended::Broken(index)) => {
                let mut fail = self.left_open().await;
                fail.message = Some(TRANSACTION_CHANGED.to_string());
                fail.index = index;
                Err(fail)
            }
        }
    }

    /// Dopo un errore di rete, TLS o tempo, o una transazione cambiata da
    /// un enunciato (266), la connessione si chiude; gli altri errori la
    /// lasciano aperta.
    async fn after_failure(&mut self, fail: DbFail) -> DbFail {
        let changed = fail.message.as_deref() == Some(TRANSACTION_CHANGED);
        if changed {
            tracing::warn!("database: un enunciato ha aperto o chiuso una transazione");
            if let Ok((client, budget)) = self.parts() {
                let _ = run(client, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION", &budget).await;
            }
        }
        if changed || matches!(fail.code, DbCode::Network | DbCode::Tls | DbCode::Timeout) {
            self.close();
        }
        fail
    }

    /// Una transazione rimasta aperta o cambiata: `ROLLBACK`, chiusura (la
    /// prossima operazione riapre, contata) e `invalid_request`.
    async fn left_open(&mut self) -> DbFail {
        tracing::warn!("database: una scrittura ha lasciato aperta o cambiato una transazione");
        if let Ok((client, budget)) = self.parts() {
            let _ = run(client, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION", &budget).await;
        }
        self.close();
        DbFail::invalid(TRANSACTION_CONTROL.to_string())
    }

    /// Chiude la connessione, sempre con l'annullamento sul server: un task
    /// a parte manda l'attention (il server ferma il lotto in corso, se
    /// c'è) e chiude il flusso, al più in [`CANCEL_WAIT`]; la chiusura della
    /// sessione annulla ogni transazione aperta.
    pub(crate) fn close(&mut self) {
        let Some(mut client) = self.client.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            // Senza runtime il flusso cade con il client.
            return;
        };
        runtime.spawn(async move {
            let attempt = async {
                let _ = client.cancel_query().await;
                let _ = client.close().await;
            };
            if tokio::time::timeout(CANCEL_WAIT, attempt).await.is_err() {
                tracing::debug!("database: annullamento non mandato in tempo");
            }
        });
    }
}

impl Drop for MsConn {
    fn drop(&mut self) {
        self.close();
    }
}

/// Come è finito un `batch`.
enum Ended {
    Fail(DbFail),
    Broken(Option<u32>),
}

/// Legge il primo insieme di risultati fino a `max_rows + 1` righe; un
/// secondo insieme → `invalid_request` (§16.2). Il secondo valore dice se
/// la connessione è pulita: dopo un'uscita anticipata il resto della
/// risposta si scarta (contato dal tetto del filo) al più per
/// [`DRAIN_WAIT`]; se non basta, o la lettura si rompe, va chiusa.
async fn read_rows(
    client: &mut Client<MsStream>,
    sql: &str,
    params: &[Value],
    max_rows: usize,
    max_bytes: usize,
    budget: &WireBudget,
) -> (Result<QueryOut, DbFail>, bool) {
    let mut stream = match query_of(sql, params).query(client).await {
        Ok(stream) => stream,
        Err(error) => return (Err(fail_of(&error, budget)), true),
    };
    let read = first_result(&mut stream, max_rows, max_bytes, budget).await;
    let clean = match &read {
        // Errore del flusso: il driver ha già finito o la connessione è
        // rotta (`after_failure` decide dal codice).
        Err((_, Read::Broken)) => true,
        Ok((_, Read::Done)) => true,
        _ => {
            // `cancel_query` dopo una lettura interrotta a metà pacchetto
            // non si risincronizza: si scarta il resto, poi si annulla.
            let drain = async {
                while stream.try_next().await?.is_some() {}
                Ok::<(), tiberius::error::Error>(())
            };
            matches!(tokio::time::timeout(DRAIN_WAIT, drain).await, Ok(Ok(())))
        }
    };
    (read.map(|(out, _)| out).map_err(|(fail, _)| fail), clean)
}

/// Dove si è fermata la lettura del primo insieme.
enum Read {
    /// Fine della risposta.
    Done,
    /// Prima della fine (resto da scartare).
    Early,
    /// Flusso rotto o errore del server.
    Broken,
}

/// Il primo insieme di risultati di [`read_rows`].
async fn first_result(
    stream: &mut tiberius::QueryStream<'_>,
    max_rows: usize,
    max_bytes: usize,
    budget: &WireBudget,
) -> Result<(QueryOut, Read), (DbFail, Read)> {
    let mut columns: Option<Vec<Column>> = None;
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut bytes = 0usize;
    loop {
        let item = match stream.try_next().await {
            Ok(Some(item)) => item,
            Ok(None) => break,
            Err(error) => return Err((fail_of(&error, budget), Read::Broken)),
        };
        match item {
            QueryItem::Metadata(meta) if columns.is_none() && meta.result_index() == 0 => {
                match columns_of(meta.columns()) {
                    Ok(found) => columns = Some(found),
                    Err(error) => return Err((error, Read::Early)),
                }
            }
            QueryItem::Metadata(_) => {
                return Err((
                    DbFail::invalid(
                        "più insiemi di risultati: query ne restituisce uno".to_string(),
                    ),
                    Read::Early,
                ));
            }
            QueryItem::Row(row) => {
                let Some(found) = columns.as_ref() else {
                    return Err((DbFail::code(DbCode::Network), Read::Broken));
                };
                if rows.len() == max_rows {
                    truncated = true;
                    break;
                }
                let object = row_json(&row, found).map_err(|error| (error, Read::Early))?;
                bytes += serde_json::to_vec(&object).map_or(0, |v| v.len());
                if bytes > max_bytes {
                    return Err((DbFail::code(DbCode::TooLarge), Read::Early));
                }
                rows.push(object);
            }
        }
    }
    let read = if truncated { Read::Early } else { Read::Done };
    Ok((
        QueryOut {
            columns: columns.unwrap_or_default(),
            rows,
            truncated,
        },
        read,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use yggdrasil_wire::scripts::Scheme;

    #[test]
    fn query_accepts_only_reads() {
        for sql in [
            "SELECT 1",
            "  with x AS (SELECT 1 AS a) SELECT * FROM x",
            "/* a /* b */ c */ -- riga\nselect 1",
            ";;\r\n\tSELECT @@TRANCOUNT",
            "SELECT 1; WAITFOR DELAY '00:00:01'",
            // Parole intere che contengono parole vietate.
            "SELECT commit_date, begin_at, transactions, t1commit, x2kill FROM t",
            "SELECT 1e5, 0x1F, 1.5, .5, $1, 12 AS n",
        ] {
            assert!(check_query(sql).is_ok(), "{sql:?}");
        }
        for sql in [
            "--x\rSELECT 1\nEXEC sp_x",
            "--x\rINSERT INTO t VALUES (1)\nSELECT 1",
            "-- x\r\nSELECT 1",
            "EXEC sp_who",
            "sp_who",
            "SELECT 1; EXEC('COMMIT')",
            "SELECT 1 EXECUTE sp_x",
            "SELECT 1; COMMIT",
            "SELECT 1\nROLLBACK",
            "SELECT 1; BEGIN TRAN",
            "SELECT 1; SAVE TRANSACTION a",
            "SELECT 1; SET XACT_ABORT OFF",
            "SELECT 1; SET IMPLICIT_TRANSACTIONS ON",
            "SELECT 1\nGO\nINSERT INTO t VALUES (1)",
            "GO",
            "SELECT 1 /* COMMIT */",
            "SELECT 'commit'",
            "SELECT 1;\u{a0}COMMIT",
            "SELECT 1;COMMIT\u{a0}",
            "SELECT 1; KILL 52",
            "SELECT * FROM OPENROWSET('x', 'y', 'z')",
            "/* non chiuso SELECT 1",
            "/* a /* b */ SELECT 1",
            "\u{a0}SELECT 1",
            "\x0BSELECT 1",
            "(SELECT 1)",
            "INSERT INTO t VALUES (1)",
            "",
            // Scritture, DDL, permessi e stato della sessione (§18.1, difesa
            // in profondità).
            "SELECT 1 AS a; INSERT INTO t VALUES (1)",
            "SELECT a INTO t2 FROM t",
            "SELECT 1; UPDATE t SET a = 1",
            "SELECT 1; DELETE FROM t",
            "SELECT 1; MERGE t USING s ON 1 = 1 WHEN MATCHED THEN DELETE;",
            "SELECT 1; TRUNCATE TABLE t",
            "SELECT 1; CREATE TABLE x (a int)",
            "SELECT 1; DROP TABLE t",
            "SELECT 1; ALTER TABLE t ADD b int",
            "SELECT 1; GRANT SELECT ON t TO u",
            "SELECT 1; USE master",
            "SELECT 1; SET LANGUAGE us_english",
            // Parola vietata attaccata a un numero: il lexer chiude il
            // numero e comincia una parola nuova.
            "SELECT 1COMMIT",
            "SELECT 1COMMIT INSERT INTO t VALUES (9)",
            "SELECT 0x1ROLLBACK DELETE FROM t",
            "SELECT 1KILL 52",
            "SELECT 1e1COMMIT",
            "SELECT 1e+1COMMIT",
            "SELECT 1.e5COMMIT",
            "SELECT $1COMMIT",
            "SELECT .5COMMIT",
            "SELECT 1.5SHUTDOWN",
            "SELECT 1CHECKPOINT",
            "SELECT 1BEGIN TRAN",
        ] {
            let fail = check_query(sql).unwrap_err();
            assert_eq!(fail.code, DbCode::InvalidRequest, "{sql:?}");
            assert_eq!(fail.message.as_deref(), Some(NOT_A_READ), "{sql:?}");
        }
    }

    #[test]
    fn transaction_control_is_refused() {
        for sql in [
            "COMMIT",
            "  begin tran",
            "BEGIN DISTRIBUTED TRANSACTION",
            "/* nota */ ROLLBACK",
            "UPDATE t SET a = 1 COMMIT",
            "UPDATE t SET a = 1;COMMIT",
            "INSERT INTO t VALUES (1)\r\nROLLBACK",
            "SAVE TRAN a",
            "SET XACT_ABORT OFF",
            "SET IMPLICIT_TRANSACTIONS ON",
            "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
            "EXEC('COM' + 'MIT')\nCOMMIT",
            "--x\rCOMMIT\nUPDATE t SET a = 1",
            "UPDATE t SET a = 1\nGO",
            "UPDATE t SET a = 1COMMIT",
            "INSERT INTO t VALUES (0x1ROLLBACK)",
            "UPDATE t SET a = 1e1COMMIT",
            "UPDATE t SET a = $1COMMIT",
            "UPDATE t SET a = .5COMMIT",
            "UPDATE t SET a = 1SAVE TRAN s",
        ] {
            let fail = check_statement(sql).unwrap_err();
            assert_eq!(
                fail.message.as_deref(),
                Some(TRANSACTION_CONTROL),
                "{sql:?}"
            );
        }
        for sql in [
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 'x'",
            "EXEC p",
            "BEGIN TRY INSERT INTO t VALUES (1) END TRY BEGIN CATCH END CATCH",
            "WAITFOR DELAY '00:00:10'",
            "SELECT @@TRANCOUNT",
        ] {
            assert!(check_statement(sql).is_ok(), "{sql:?}");
        }
        for sql in [
            "",
            ";",
            "--x\rUPDATE t SET a = 1",
            "\u{a0}UPDATE t SET a = 1",
        ] {
            let fail = check_statement(sql).unwrap_err();
            assert_eq!(fail.message.as_deref(), Some(UNRECOGNIZED), "{sql:?}");
        }
    }

    #[test]
    fn batch_accepts_only_plain_writes() {
        assert!(
            check_batch(["INSERT INTO t VALUES (1)", "update t set a = 2", "DELETE t"].into_iter())
                .is_ok()
        );
        for (statements, index, message) in [
            (
                vec!["INSERT INTO t VALUES (1)", "EXEC p"],
                1,
                NOT_A_BATCH_WRITE,
            ),
            (vec!["p_scrivi"], 0, NOT_A_BATCH_WRITE),
            (vec!["INSERT INTO t EXECUTE p"], 0, NOT_A_BATCH_WRITE),
            (
                vec![
                    "INSERT INTO t VALUES (1)",
                    "INSERT INTO t VALUES (2) COMMIT",
                ],
                1,
                TRANSACTION_CONTROL,
            ),
            (
                vec!["--x\rCOMMIT\nINSERT INTO t VALUES (1)"],
                0,
                TRANSACTION_CONTROL,
            ),
            (
                vec!["--x\rEXEC p\nINSERT INTO t VALUES (1)"],
                0,
                UNRECOGNIZED,
            ),
            (
                vec!["DELETE t", "UPDATE t SET a = 1COMMIT"],
                1,
                TRANSACTION_CONTROL,
            ),
            (
                vec!["INSERT INTO t VALUES (0x1EXEC p)"],
                0,
                NOT_A_BATCH_WRITE,
            ),
            (
                vec!["DELETE t", "--x\rINSERT INTO t VALUES (1)"],
                1,
                UNRECOGNIZED,
            ),
        ] {
            let fail = check_batch(statements.clone().into_iter()).unwrap_err();
            assert_eq!(fail.index, Some(index), "{statements:?}");
            assert_eq!(fail.message.as_deref(), Some(message), "{statements:?}");
        }
    }

    #[test]
    fn values_follow_the_spec() {
        assert_eq!(numeric_text(1230, 2), "12.30");
        assert_eq!(numeric_text(-5, 3), "-0.005");
        assert_eq!(numeric_text(42, 0), "42");
        assert_eq!(money_text(12.3).unwrap(), "12.3000");
        assert_eq!(money_text(-0.0001).unwrap(), "-0.0001");
        // Come il driver: intero scalato in `f64` / 10⁴. Esatto fino a 2⁵⁰,
        // oltre errore (mai un valore alterato).
        let driver = |n: i64| n as f64 / 1e4;
        let mut n: i64 = 1;
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..200_000 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            for m in [n, (seed >> 14) as i64, -((seed >> 14) as i64)] {
                assert_eq!(
                    money_text(driver(m)).unwrap(),
                    numeric_text(i128::from(m), 4),
                    "{m}"
                );
            }
            n = (n * 3 + 7) % (1 << 50);
        }
        assert_eq!(
            money_text(driver(1 << 50)).unwrap(),
            numeric_text(1 << 50, 4)
        );
        assert!(money_text(driver((1 << 50) + 1)).is_err());
        assert!(money_text(driver(-(1 << 50) - 1)).is_err());
        assert!(money_text(driver(i64::MAX)).is_err());
        assert!(money_text(driver(i64::MIN)).is_err());
        assert_eq!(time_of(372_000_000, 4).unwrap(), "10:20:00");
        assert_eq!(time_of(123_456_789, 7).unwrap(), "00:00:12.345678");
        assert!(time_of(864_000_000_000, 7).is_err());
        assert_eq!(
            param_of(&json!(9_007_199_254_740_993_i64)),
            ColumnData::F64(Some(9_007_199_254_740_992.0))
        );
        assert_eq!(param_of(&json!(true)), ColumnData::Bit(Some(true)));
        assert_eq!(param_of(&json!(null)), ColumnData::String(None));
        assert_eq!(
            param_of(&json!({ "a": 1 })),
            ColumnData::String(Some(Cow::Owned(r#"{"a":1}"#.to_string())))
        );
        assert_eq!(
            encryption_of(TlsPlan::Disable),
            EncryptionLevel::NotSupported
        );
        for plan in [
            TlsPlan::Verify,
            TlsPlan::VerifyCa,
            TlsPlan::NoVerify,
            TlsPlan::Prefer,
        ] {
            assert_eq!(encryption_of(plan), EncryptionLevel::Required);
        }
    }

    /// Test di unità della decisione sul reindirizzamento (`Routing` di
    /// Azure SQL): un server di prova che reindirizza non è praticabile con
    /// l'immagine del pool.
    #[test]
    fn mssql_routing_not_granted() {
        let uri = super::super::uri::parse("mssql://sa:pw@sql.example.com/vendite").unwrap();
        let grant = DatabaseGrant {
            name: "crm".to_string(),
            secret_id: "x".to_string(),
            hosts: vec![
                "sql.example.com".to_string(),
                "replica.example.com".to_string(),
            ],
        };
        let rule = |host: &str, scheme: Scheme, port: Option<u16>| NetworkGrant {
            host: host.to_string(),
            scheme,
            port,
        };
        let network = vec![
            rule("sql.example.com", Scheme::Mssql, None),
            rule("replica.example.com", Scheme::Mssql, Some(11000)),
            rule("altro.example.com", Scheme::Mssql, None),
            rule("web.example.com", Scheme::Https, None),
        ];
        let routed = routed_uri(&uri, "Replica.Example.com.", 11000, &grant, &network).unwrap();
        assert_eq!(
            routed.hosts,
            vec![("replica.example.com".to_string(), 11000)]
        );
        assert_eq!(routed.username.as_deref(), Some("sa"));
        for (host, port) in [
            // Fuori dal permesso del database (ma nella rete).
            ("altro.example.com", 1433),
            // Porta diversa da quella della regola.
            ("replica.example.com", 1433),
            ("web.example.com", 1433),
            ("evil.example.net", 1433),
            ("replica.example.com\\SQLEXPRESS", 1433),
            ("", 1433),
            ("replica.example.com", 0),
        ] {
            assert_eq!(
                routed_uri(&uri, host, port, &grant, &network).unwrap_err(),
                DbCode::NotGranted,
                "{host}:{port}"
            );
        }
    }
}
