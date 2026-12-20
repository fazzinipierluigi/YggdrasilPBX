//! Stringa di connessione di un segreto `database` (§12 della spec dei
//! database): il server la legge solo con questo parser e costruisce la
//! configurazione del driver campo per campo; la stringa non arriva mai al
//! driver così com'è (Ruling 6).
//!
//! Forma: `<schema>://[utente[:password]@]host[:porta][,host[:porta]…][/database][?opzioni]`,
//! con utente, password, database e valori delle opzioni percent-encoded.
//! Un solo host, salvo MongoDB (al più 10); IPv6 tra parentesi quadre.
//! Ogni opzione non in tabella (§12.2), o con un valore non in tabella,
//! rende la stringa non valida: niente opzioni ignorate in silenzio.
//!
//! Il parser è scritto qui sopra `percent-encoding` (già dipendenza del
//! server) e non sopra `url`: `url` non è una dipendenza diretta del server
//! (il `Cargo.lock` lo cambia solo il Task 1) e non legge più host separati
//! da virgole come quelli di MongoDB.
//!
//! Riservatezza: [`UriError::message`] non ripete mai il valore (al più il
//! nome di un'opzione, se è un nome d'opzione noto); il `Debug` di [`DbUri`]
//! non scrive utente, password, host, database né valori delle opzioni.

use std::net::{IpAddr, Ipv6Addr};

use percent_encoding::percent_decode_str;
use yggdrasil_wire::scripts::DbEngine;
use zeroize::Zeroizing;

/// Host di MongoDB in una stringa, al più (§12.1).
pub const MAX_MONGO_HOSTS: usize = 10;

/// Caratteri di un valore libero di un'opzione (`application_name`,
/// `authSource`, `replicaSet`, `appName`), al più.
const MAX_FREE_VALUE_CHARS: usize = 128;

/// Caratteri del nome del database, al più.
const MAX_DATABASE_CHARS: usize = 128;

/// TLS chiesto dalla stringa, nella forma comune dei quattro motori. La
/// modalità effettiva la decide la connessione con la classe
/// dell'indirizzo (§12.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsWant {
    /// In chiaro (`sslmode=disable`, `ssl-mode=disabled`, `encrypt=false`,
    /// `tls=false`).
    Disable,
    /// TLS se il server lo offre (`prefer`, `preferred`).
    Prefer,
    /// TLS senza verifica del certificato (`require`, `required`,
    /// `trust_server_certificate=true`, `tlsAllowInvalidCertificates=true`).
    Require,
    /// TLS con verifica della catena ma non del nome (`verify-ca`,
    /// `verify_ca`).
    VerifyCa,
    /// TLS con verifica di certificato e nome.
    VerifyFull,
}

/// Una stringa di connessione letta. `Debug` scritto a mano: mai utente,
/// password, host, database né valori delle opzioni.
pub struct DbUri {
    pub engine: DbEngine,
    /// Host in minuscolo (nome DNS) o IP nella forma canonica, con la
    /// porta (quella predefinita del motore se la stringa non la dice).
    pub hosts: Vec<(String, u16)>,
    pub username: Option<String>,
    pub password: Option<Zeroizing<String>>,
    pub database: Option<String>,
    pub tls: TlsWant,
    /// Opzioni ammesse, decodificate, nell'ordine della stringa.
    pub options: Vec<(String, String)>,
}

impl std::fmt::Debug for DbUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.options.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("DbUri")
            .field("engine", &self.engine)
            .field("hosts", &self.hosts.len())
            .field("username", &self.username.as_ref().map(|_| "***"))
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("database", &self.database.as_ref().map(|_| "***"))
            .field("tls", &self.tls)
            .field("options", &names)
            .finish()
    }
}

impl DbUri {
    /// Il valore di un'opzione, se la stringa la porta.
    pub fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Perché una stringa non è valida. Nessuna variante porta il valore: al
/// più il nome di un'opzione, e solo se è un nome d'opzione noto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UriError {
    /// Schema assente o non fra quelli della §12.1.
    Scheme,
    /// `mongodb+srv://` (la risoluzione SRV e TXT porta host e opzioni
    /// scelti dal DNS).
    Srv,
    /// Percent-encoding non valido o testo non UTF-8.
    Encoding,
    /// Nessun host (socket Unix predefinito del driver).
    HostMissing,
    /// Un percorso di socket Unix al posto dell'host.
    UnixSocket,
    /// Host non valido (né nome DNS né IP, `instance` di SQL Server con
    /// `\`, caratteri non ammessi).
    HostInvalid,
    /// Un IPv4 in forma corta, intera, esadecimale o ottale ([`numeric_host`]).
    NumericHost,
    PortInvalid,
    /// Più host dove il motore ne ammette uno, o più di 10 per MongoDB.
    TooManyHosts,
    /// MongoDB senza database nel percorso.
    DatabaseMissing,
    DatabaseInvalid,
    /// Frammento (`#…`) nella stringa.
    Fragment,
    /// Opzione non in tabella; il nome se è un nome d'opzione noto.
    OptionNotAllowed(Option<String>),
    /// Valore non in tabella per l'opzione (il nome sì, il valore no).
    OptionValue(String),
    OptionRepeated(String),
    /// `directConnection=true` con più host.
    DirectConnection,
}

impl UriError {
    /// Il testo del 422 (`field: "value"`) e del registro: mai il valore.
    pub fn message(&self) -> String {
        match self {
            UriError::Scheme => "schema non supportato: postgres://, postgresql://, mysql://, \
                                 mariadb://, mssql://, sqlserver:// o mongodb://"
                .to_owned(),
            UriError::Srv => {
                "mongodb+srv:// non è supportato: elenca gli host con mongodb://".to_owned()
            }
            UriError::Encoding => "codifica percentuale non valida".to_owned(),
            UriError::HostMissing => "host mancante".to_owned(),
            UriError::UnixSocket => "i socket Unix non sono ammessi: indica un host".to_owned(),
            UriError::HostInvalid => {
                "host non valido: un nome DNS o un indirizzo IP (IPv6 tra parentesi quadre)"
                    .to_owned()
            }
            UriError::NumericHost => {
                "indirizzo IPv4 in forma abbreviata o numerica: scrivilo come a.b.c.d".to_owned()
            }
            UriError::PortInvalid => "porta non valida".to_owned(),
            UriError::TooManyHosts => {
                format!("un solo host, salvo MongoDB (al più {MAX_MONGO_HOSTS})")
            }
            UriError::DatabaseMissing => "MongoDB richiede il database nel percorso".to_owned(),
            UriError::DatabaseInvalid => "nome del database non valido".to_owned(),
            UriError::Fragment => "frammento («#») non ammesso".to_owned(),
            UriError::OptionNotAllowed(Some(name)) => format!("opzione non ammessa: `{name}`"),
            UriError::OptionNotAllowed(None) => "opzione non ammessa".to_owned(),
            UriError::OptionValue(name) => format!("valore non ammesso per l'opzione `{name}`"),
            UriError::OptionRepeated(name) => format!("opzione ripetuta: `{name}`"),
            UriError::DirectConnection => "directConnection=true vuole un solo host".to_owned(),
        }
    }
}

impl std::fmt::Display for UriError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for UriError {}

/// Il motore di uno schema della §12.1 (maiuscole ignorate).
fn engine_of(scheme: &str) -> Option<DbEngine> {
    let scheme = scheme.to_ascii_lowercase();
    match scheme.as_str() {
        "postgres" | "postgresql" => Some(DbEngine::Postgres),
        "mysql" | "mariadb" => Some(DbEngine::Mysql),
        "mssql" | "sqlserver" => Some(DbEngine::Mssql),
        "mongodb" => Some(DbEngine::Mongodb),
        _ => None,
    }
}

/// Come [`decode`], per la password: i byte decodificati stanno in un
/// buffer azzerato alla caduta, con la capacità del testo (nessuna
/// riallocazione che lasci copie), e il testo finale in `Zeroizing`.
fn decode_secret(text: &str) -> Result<Zeroizing<String>, UriError> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(text.len()));
    bytes.extend(percent_decode_str(text));
    std::str::from_utf8(&bytes)
        .map(|decoded| Zeroizing::new(decoded.to_owned()))
        .map_err(|_| UriError::Encoding)
}

fn decode(text: &str) -> Result<String, UriError> {
    percent_decode_str(text)
        .decode_utf8()
        .map(|decoded| decoded.into_owned())
        .map_err(|_| UriError::Encoding)
}

/// Un host che `inet_aton`/`getaddrinfo` leggerebbero come un IPv4 ma che
/// non è un IP nella forma canonica: forme corte (`127.1`), un intero solo
/// (`2130706433`), esadecimale (`0x7f.0.0.1`), ottale (`0177.0.0.1`). La
/// regola è quella di WHATWG «termina con un numero»: l'ultima etichetta è
/// tutta di cifre o comincia con `0x`. Un host così non passa mai per nome
/// DNS (il risolutore lo leggerebbe come un IP diverso da quello che il
/// controllo vede): si rifiuta, qui e nei permessi di rete degli script.
pub fn numeric_host(host: &str) -> bool {
    if host.parse::<IpAddr>().is_ok() {
        return false;
    }
    let last = host
        .strip_suffix('.')
        .unwrap_or(host)
        .rsplit('.')
        .next()
        .unwrap_or_default();
    let lower = last.to_ascii_lowercase();
    (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit())) || lower.starts_with("0x")
}

/// Un nome DNS in minuscolo senza punto finale (le stesse regole dei
/// permessi di rete degli script).
fn valid_dns_name(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

fn parse_port(text: &str) -> Result<u16, UriError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(UriError::PortInvalid);
    }
    text.parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or(UriError::PortInvalid)
}

/// Un host della lista, con la porta.
fn parse_host(spec: &str, default_port: u16) -> Result<(String, u16), UriError> {
    if spec.is_empty() {
        return Err(UriError::HostMissing);
    }
    let (host, port) = if let Some(inner) = spec.strip_prefix('[') {
        let (address, after) = inner.split_once(']').ok_or(UriError::HostInvalid)?;
        let ip: Ipv6Addr = address.parse().map_err(|_| UriError::HostInvalid)?;
        let port = match after {
            "" => default_port,
            other => parse_port(other.strip_prefix(':').ok_or(UriError::HostInvalid)?)?,
        };
        (
            yggdrasil_telephony::security::canonical_ip(IpAddr::V6(ip)).to_string(),
            port,
        )
    } else {
        let (name, port) = match spec.split_once(':') {
            Some((name, port)) => (name, parse_port(port)?),
            None => (spec, default_port),
        };
        let name = decode(name)?;
        if name.contains('/') {
            return Err(UriError::UnixSocket);
        }
        if name.is_empty() {
            return Err(UriError::HostMissing);
        }
        let name = name.to_ascii_lowercase();
        let host = match name.parse::<IpAddr>() {
            Ok(ip) => yggdrasil_telephony::security::canonical_ip(ip).to_string(),
            Err(_) if numeric_host(&name) => return Err(UriError::NumericHost),
            Err(_) if valid_dns_name(&name) => name,
            Err(_) => return Err(UriError::HostInvalid),
        };
        (host, port)
    };
    Ok((host, port))
}

/// Un valore libero: 1-128 caratteri, nessun carattere di controllo.
fn free_value(value: &str) -> bool {
    let count = value.chars().count();
    (1..=MAX_FREE_VALUE_CHARS).contains(&count) && !value.chars().any(char::is_control)
}

const BOOLS: &[&str] = &["true", "false"];

/// Valori ammessi di un'opzione del motore: `Some(None)` per un valore
/// libero, `Some(Some(lista))` per uno della lista, `None` se l'opzione non
/// è in tabella (§12.2).
fn allowed(engine: DbEngine, name: &str) -> Option<Option<&'static [&'static str]>> {
    let values: Option<&'static [&'static str]> = match (engine, name) {
        (DbEngine::Postgres, "sslmode") => {
            Some(&["disable", "prefer", "require", "verify-ca", "verify-full"])
        }
        (DbEngine::Postgres, "application_name") => None,
        (DbEngine::Mysql, "ssl-mode") => Some(&[
            "disabled",
            "preferred",
            "required",
            "verify_ca",
            "verify_identity",
        ]),
        (DbEngine::Mssql, "encrypt" | "trust_server_certificate") => Some(BOOLS),
        (DbEngine::Mongodb, "tls" | "tlsAllowInvalidCertificates" | "directConnection") => {
            Some(BOOLS)
        }
        (DbEngine::Mongodb, "authMechanism") => Some(&["SCRAM-SHA-1", "SCRAM-SHA-256"]),
        (DbEngine::Mongodb, "readPreference") => Some(&[
            "primary",
            "primaryPreferred",
            "secondary",
            "secondaryPreferred",
            "nearest",
        ]),
        (DbEngine::Mongodb, "authSource" | "replicaSet" | "appName") => None,
        _ => return None,
    };
    Some(values)
}

/// Nomi di opzioni noti ai driver dei quattro motori (ammessi o no): solo
/// questi si ripetono nel messaggio di un'opzione rifiutata, così un pezzo
/// della stringa che non è un nome d'opzione (una password incollata male)
/// non finisce nel 422. Maiuscole ignorate.
const KNOWN_OPTIONS: &[&str] = &[
    // PostgreSQL (libpq).
    "sslmode",
    "application_name",
    "host",
    "hostaddr",
    "port",
    "dbname",
    "user",
    "password",
    "passfile",
    "connect_timeout",
    "options",
    "sslcert",
    "sslkey",
    "sslrootcert",
    "sslcrl",
    "sslpassword",
    "sslnegotiation",
    "target_session_attrs",
    "channel_binding",
    "gssencmode",
    "krbsrvname",
    "load_balance_hosts",
    "keepalives",
    // MySQL e MariaDB.
    "ssl-mode",
    "prefer_socket",
    "socket",
    "pool_min",
    "pool_max",
    "compression",
    "tcp_keepalive",
    "tcp_nodelay",
    "stmt_cache_size",
    "require_ssl",
    "verify_ca",
    "verify_identity",
    "built_in_roots",
    "max_allowed_packet",
    "wait_timeout",
    // SQL Server.
    "encrypt",
    "trust_server_certificate",
    "trust_cert",
    "instance",
    "integrated_security",
    "trustservercertificate",
    "applicationintent",
    // MongoDB.
    "tls",
    "ssl",
    "tlsAllowInvalidCertificates",
    "tlsAllowInvalidHostnames",
    "tlsInsecure",
    "tlsCAFile",
    "tlsCertificateKeyFile",
    "tlsCertificateKeyFilePassword",
    "authSource",
    "authMechanism",
    "authMechanismProperties",
    "replicaSet",
    "directConnection",
    "readPreference",
    "readPreferenceTags",
    "appName",
    "proxyHost",
    "proxyPort",
    "proxyUsername",
    "proxyPassword",
    "connectTimeoutMS",
    "socketTimeoutMS",
    "serverSelectionTimeoutMS",
    "maxPoolSize",
    "minPoolSize",
    "w",
    "journal",
    "retryWrites",
    "retryReads",
    "compressors",
    "loadBalanced",
    "srvMaxHosts",
    "srvServiceName",
];

/// Il nome di un'opzione si ripete nel messaggio solo se è fra
/// [`KNOWN_OPTIONS`].
fn known_name(name: &str) -> bool {
    KNOWN_OPTIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name))
}

fn parse_options(engine: DbEngine, query: &str) -> Result<Vec<(String, String)>, UriError> {
    let mut options: Vec<(String, String)> = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (raw_name, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        let name = decode(raw_name)?;
        let Some(values) = allowed(engine, &name) else {
            return Err(UriError::OptionNotAllowed(
                known_name(&name).then_some(name),
            ));
        };
        let value = decode(raw_value)?;
        let ok = match values {
            Some(list) => list.contains(&value.as_str()),
            None => free_value(&value),
        };
        if !ok {
            return Err(UriError::OptionValue(name));
        }
        if options.iter().any(|(seen, _)| *seen == name) {
            return Err(UriError::OptionRepeated(name));
        }
        options.push((name, value));
    }
    Ok(options)
}

fn option<'a>(options: &'a [(String, String)], name: &str) -> Option<&'a str> {
    options
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// TLS chiesto dalla stringa (§12.2, §12.3). Predefiniti: `prefer` per
/// PostgreSQL e MySQL (come i driver), `encrypt=true` con verifica per SQL
/// Server, in chiaro per MongoDB salvo `tls=true` o
/// `tlsAllowInvalidCertificates`.
fn tls_of(engine: DbEngine, options: &[(String, String)]) -> TlsWant {
    match engine {
        DbEngine::Postgres => match option(options, "sslmode") {
            Some("disable") => TlsWant::Disable,
            Some("require") => TlsWant::Require,
            Some("verify-ca") => TlsWant::VerifyCa,
            Some("verify-full") => TlsWant::VerifyFull,
            _ => TlsWant::Prefer,
        },
        DbEngine::Mysql => match option(options, "ssl-mode") {
            Some("disabled") => TlsWant::Disable,
            Some("required") => TlsWant::Require,
            Some("verify_ca") => TlsWant::VerifyCa,
            Some("verify_identity") => TlsWant::VerifyFull,
            _ => TlsWant::Prefer,
        },
        DbEngine::Mssql => {
            let encrypt = option(options, "encrypt") != Some("false");
            let trust = option(options, "trust_server_certificate") == Some("true");
            match (encrypt, trust) {
                (false, _) => TlsWant::Disable,
                (true, true) => TlsWant::Require,
                (true, false) => TlsWant::VerifyFull,
            }
        }
        DbEngine::Mongodb => {
            let invalid = option(options, "tlsAllowInvalidCertificates");
            let tls = match option(options, "tls") {
                Some(value) => value == "true",
                None => invalid.is_some(),
            };
            match (tls, invalid) {
                (false, _) => TlsWant::Disable,
                (true, Some("true")) => TlsWant::Require,
                (true, _) => TlsWant::VerifyFull,
            }
        }
    }
}

/// Legge una stringa di connessione (§12). L'errore non porta mai il
/// valore.
pub fn parse(value: &str) -> Result<DbUri, UriError> {
    let (scheme, rest) = value.split_once("://").ok_or(UriError::Scheme)?;
    if scheme.eq_ignore_ascii_case("mongodb+srv") {
        return Err(UriError::Srv);
    }
    let engine = engine_of(scheme).ok_or(UriError::Scheme)?;
    if rest.contains('#') {
        return Err(UriError::Fragment);
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let (path, query) = match tail.split_once('?') {
        Some((path, query)) => (path, query),
        None => (tail, ""),
    };

    let (userinfo, hostlist) = match authority.rsplit_once('@') {
        Some((userinfo, hostlist)) => (Some(userinfo), hostlist),
        None => (None, authority),
    };
    let (username, password) = match userinfo {
        None => (None, None),
        Some(info) => {
            let (user, pass) = match info.split_once(':') {
                Some((user, pass)) => (user, Some(pass)),
                None => (info, None),
            };
            let user = decode(user)?;
            let pass = pass.map(decode_secret).transpose()?;
            (
                (!user.is_empty()).then_some(user),
                pass.filter(|pass| !pass.is_empty()),
            )
        }
    };

    if hostlist.is_empty() {
        return Err(UriError::HostMissing);
    }
    let specs: Vec<&str> = hostlist.split(',').collect();
    let max_hosts = if engine == DbEngine::Mongodb {
        MAX_MONGO_HOSTS
    } else {
        1
    };
    if specs.len() > max_hosts {
        return Err(UriError::TooManyHosts);
    }
    let default_port = engine.scheme().default_port();
    let hosts = specs
        .into_iter()
        .map(|spec| parse_host(spec, default_port))
        .collect::<Result<Vec<_>, _>>()?;

    let database = match path.strip_prefix('/') {
        None | Some("") => None,
        Some(raw) => {
            let name = decode(raw)?;
            // MongoDB rifiuta altri caratteri nel nome e più di 64 byte: si
            // dice al salvataggio, non alla prima corsa.
            let mongo_bad = engine == DbEngine::Mongodb
                && (name.len() > 64 || name.chars().any(|c| "/\\. \"$*<>:|?".contains(c)));
            let bad = name.contains('/')
                || name.chars().any(char::is_control)
                || name.chars().count() > MAX_DATABASE_CHARS
                || mongo_bad;
            if bad {
                return Err(UriError::DatabaseInvalid);
            }
            Some(name)
        }
    };
    if engine == DbEngine::Mongodb && database.is_none() {
        return Err(UriError::DatabaseMissing);
    }

    let options = parse_options(engine, query)?;
    if option(&options, "directConnection") == Some("true") && hosts.len() > 1 {
        return Err(UriError::DirectConnection);
    }
    let tls = tls_of(engine, &options);
    Ok(DbUri {
        engine,
        hosts,
        username,
        password,
        database,
        tls,
        options,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(value: &str) -> DbUri {
        match parse(value) {
            Ok(uri) => uri,
            Err(error) => panic!("{value}: {}", error.message()),
        }
    }

    fn err(value: &str) -> UriError {
        match parse(value) {
            Ok(uri) => panic!("{value}: atteso un errore, letto {uri:?}"),
            Err(error) => error,
        }
    }

    #[test]
    fn uri_schemes_and_aliases() {
        for (scheme, engine, port) in [
            ("postgres", DbEngine::Postgres, 5432),
            ("postgresql", DbEngine::Postgres, 5432),
            ("POSTGRES", DbEngine::Postgres, 5432),
            ("mysql", DbEngine::Mysql, 3306),
            ("mariadb", DbEngine::Mysql, 3306),
            ("mssql", DbEngine::Mssql, 1433),
            ("sqlserver", DbEngine::Mssql, 1433),
            ("mongodb", DbEngine::Mongodb, 27017),
        ] {
            let uri = ok(&format!("{scheme}://db.example.com/crm"));
            assert_eq!(uri.engine, engine, "{scheme}");
            assert_eq!(uri.hosts, vec![("db.example.com".to_owned(), port)]);
            assert_eq!(uri.database.as_deref(), Some("crm"));
        }
        for bad in [
            "redis://db.example.com/0",
            "http://db.example.com/",
            "db.example.com/crm",
            "postgres:/db.example.com/crm",
            "",
        ] {
            assert_eq!(err(bad), UriError::Scheme, "{bad}");
        }
    }

    #[test]
    fn uri_default_and_explicit_ports() {
        assert_eq!(
            ok("postgres://db.example.com:6543/crm").hosts,
            vec![("db.example.com".to_owned(), 6543)]
        );
        assert_eq!(
            ok("mysql://10.0.0.5/gestionale").hosts,
            vec![("10.0.0.5".to_owned(), 3306)]
        );
        for bad in [
            "postgres://db.example.com:0/crm",
            "postgres://db.example.com:65536/crm",
            "postgres://db.example.com:x/crm",
            "postgres://db.example.com:/crm",
            "postgres://db.example.com:+5/crm",
        ] {
            assert_eq!(err(bad), UriError::PortInvalid, "{bad}");
        }
    }

    #[test]
    fn uri_ipv6_in_brackets() {
        assert_eq!(
            ok("postgres://[2001:DB8::1]:5433/crm").hosts,
            vec![("2001:db8::1".to_owned(), 5433)]
        );
        assert_eq!(
            ok("mssql://[::1]/vendite").hosts,
            vec![("::1".to_owned(), 1433)]
        );
        // Un IPv4 mappato in IPv6 si legge come l'IPv4.
        assert_eq!(
            ok("mysql://[::ffff:10.0.0.5]/x").hosts,
            vec![("10.0.0.5".to_owned(), 3306)]
        );
        for bad in [
            "postgres://2001:db8::1/crm",
            "postgres://[2001:db8::1/crm",
            "postgres://[db.example.com]/crm",
            "postgres://[2001:db8::1]x/crm",
        ] {
            assert!(
                matches!(err(bad), UriError::HostInvalid | UriError::PortInvalid),
                "{bad}"
            );
        }
    }

    #[test]
    fn uri_user_and_password_percent_encoded() {
        let uri = ok("postgres://cr%40m:p%40ss%3Aw%2Fo@db.example.com/crm");
        assert_eq!(uri.username.as_deref(), Some("cr@m"));
        assert_eq!(uri.password.as_ref().map(|p| p.as_str()), Some("p@ss:w/o"));
        // Senza password, senza utente.
        let uri = ok("mysql://solo@db.example.com/x");
        assert_eq!(uri.username.as_deref(), Some("solo"));
        assert!(uri.password.is_none());
        let uri = ok("mysql://db.example.com/x");
        assert!(uri.username.is_none() && uri.password.is_none());
        // UTF-8 non valido.
        assert_eq!(
            err("postgres://u:%FF@db.example.com/crm"),
            UriError::Encoding
        );
        // Host in maiuscolo: il DNS non distingue, si legge in minuscolo.
        assert_eq!(
            ok("postgres://DB.Example.com/crm").hosts[0].0,
            "db.example.com"
        );
    }

    #[test]
    fn uri_numeric_hosts_refused() {
        for host in [
            "127.1",
            "2130706433",
            "0x7f.0.0.1",
            "0177.0.0.1",
            "0X7F000001",
            "2852039166",
            "db.example.123",
        ] {
            assert_eq!(
                err(&format!("mysql://u:pw@{host}/x")),
                UriError::NumericHost,
                "{host}"
            );
            assert!(numeric_host(host), "{host}");
        }
        // Le forme canoniche restano IP, i nomi con cifre restano nomi.
        assert_eq!(ok("mysql://127.0.0.1/x").hosts[0].0, "127.0.0.1");
        assert_eq!(
            ok("mysql://db1.example.com/x").hosts[0].0,
            "db1.example.com"
        );
        assert_eq!(ok("mysql://1e100.net/x").hosts[0].0, "1e100.net");
        assert!(!numeric_host("::1"));
        assert!(!numeric_host("10.0.0.5"));
    }

    #[test]
    fn uri_database_rules() {
        assert_eq!(ok("postgres://db.example.com").database, None);
        assert_eq!(ok("postgres://db.example.com/").database, None);
        assert_eq!(
            ok("postgres://db.example.com/my%20db").database.as_deref(),
            Some("my db")
        );
        assert_eq!(
            err("postgres://db.example.com/a/b"),
            UriError::DatabaseInvalid
        );
        // MongoDB vuole il database.
        assert_eq!(err("mongodb://m1.example.com"), UriError::DatabaseMissing);
        // I caratteri che MongoDB rifiuta nel nome del database.
        for bad in ["a.b", "a%20b", "a$b", "a%22b", "a*b", "a:b", "a%3Fb"] {
            assert_eq!(
                err(&format!("mongodb://m1.example.com/{bad}")),
                UriError::DatabaseInvalid,
                "{bad}"
            );
        }
        assert_eq!(
            err(&format!("mongodb://m1.example.com/{}", "d".repeat(65))),
            UriError::DatabaseInvalid
        );
        ok("mongodb://m1.example.com/crm_2");
        assert_eq!(err("mongodb://m1.example.com/"), UriError::DatabaseMissing);
        assert_eq!(
            err("mongodb://m1.example.com/?tls=true"),
            UriError::DatabaseMissing
        );
    }

    #[test]
    fn uri_host_counts() {
        let hosts: Vec<String> = (1..=10).map(|n| format!("m{n}.example.com")).collect();
        let uri = ok(&format!(
            "mongodb://app:pw@{}/crm?replicaSet=rs0",
            hosts.join(",")
        ));
        assert_eq!(uri.hosts.len(), 10);
        assert_eq!(uri.hosts[9], ("m10.example.com".to_owned(), 27017));
        let eleven = format!("mongodb://{},m11.example.com/crm", hosts.join(","));
        assert_eq!(err(&eleven), UriError::TooManyHosts);
        for scheme in ["postgres", "mysql", "mssql"] {
            assert_eq!(
                err(&format!("{scheme}://a.example.com,b.example.com/x")),
                UriError::TooManyHosts,
                "{scheme}"
            );
        }
        // `directConnection=true` vuole un solo host.
        assert_eq!(
            err("mongodb://a.example.com,b.example.com/x?directConnection=true"),
            UriError::DirectConnection
        );
        ok("mongodb://a.example.com/x?directConnection=true");
    }

    #[test]
    fn uri_every_allowed_option_and_one_refused_per_engine() {
        let pg = ok("postgres://db.example.com/crm?sslmode=verify-full&application_name=yggdrasil");
        assert_eq!(pg.option("sslmode"), Some("verify-full"));
        assert_eq!(pg.option("application_name"), Some("yggdrasil"));
        for mode in ["disable", "prefer", "require", "verify-ca", "verify-full"] {
            ok(&format!("postgres://db.example.com/crm?sslmode={mode}"));
        }
        for mode in [
            "disabled",
            "preferred",
            "required",
            "verify_ca",
            "verify_identity",
        ] {
            ok(&format!("mysql://db.example.com/x?ssl-mode={mode}"));
        }
        for a in ["true", "false"] {
            for b in ["true", "false"] {
                ok(&format!(
                    "mssql://db.example.com/x?encrypt={a}&trust_server_certificate={b}"
                ));
            }
        }
        let mongo = ok(
            "mongodb://m1.example.com/crm?tls=true&tlsAllowInvalidCertificates=false\
                        &authSource=admin&authMechanism=SCRAM-SHA-256&replicaSet=rs0\
                        &directConnection=false&readPreference=secondaryPreferred&appName=ygg",
        );
        assert_eq!(mongo.options.len(), 8);
        ok("mongodb://m1.example.com/crm?authMechanism=SCRAM-SHA-1");
        for pref in [
            "primary",
            "primaryPreferred",
            "secondary",
            "secondaryPreferred",
            "nearest",
        ] {
            ok(&format!(
                "mongodb://m1.example.com/crm?readPreference={pref}"
            ));
        }
        for (value, name) in [
            (
                "postgres://db.example.com/crm?connect_timeout=5",
                "connect_timeout",
            ),
            ("mysql://db.example.com/x?sslmode=disable", "sslmode"),
            ("mssql://db.example.com/x?ssl-mode=required", "ssl-mode"),
            ("mongodb://m1.example.com/crm?tlsCAFile=x", "tlsCAFile"),
            // Le stesse opzioni con il nome di un altro motore.
            ("postgres://db.example.com/crm?encrypt=true", "encrypt"),
            // Il nome di MongoDB distingue le maiuscole.
            ("mongodb://m1.example.com/crm?TLS=true", "TLS"),
        ] {
            assert_eq!(
                err(value),
                UriError::OptionNotAllowed(Some(name.to_owned())),
                "{value}"
            );
        }
        assert_eq!(
            err("postgres://db.example.com/crm?sslmode=require&sslmode=disable"),
            UriError::OptionRepeated("sslmode".to_owned())
        );
    }

    #[test]
    fn uri_value_not_in_table() {
        for (value, name) in [
            ("postgres://db.example.com/crm?sslmode=allow", "sslmode"),
            ("postgres://db.example.com/crm?sslmode=", "sslmode"),
            ("postgres://db.example.com/crm?sslmode", "sslmode"),
            (
                "mysql://db.example.com/x?ssl-mode=VERIFY_IDENTITY",
                "ssl-mode",
            ),
            ("mssql://db.example.com/x?encrypt=yes", "encrypt"),
            (
                "mssql://db.example.com/x?trust_server_certificate=1",
                "trust_server_certificate",
            ),
            ("mongodb://m1.example.com/crm?tls=si", "tls"),
            (
                "mongodb://m1.example.com/crm?authMechanism=PLAIN",
                "authMechanism",
            ),
            (
                "mongodb://m1.example.com/crm?authMechanism=MONGODB-X509",
                "authMechanism",
            ),
            (
                "mongodb://m1.example.com/crm?readPreference=any",
                "readPreference",
            ),
            (
                "mongodb://m1.example.com/crm?directConnection=1",
                "directConnection",
            ),
            ("mongodb://m1.example.com/crm?appName=", "appName"),
        ] {
            assert_eq!(
                err(value),
                UriError::OptionValue(name.to_owned()),
                "{value}"
            );
        }
        let long = "a".repeat(MAX_FREE_VALUE_CHARS + 1);
        assert_eq!(
            err(&format!(
                "postgres://db.example.com/crm?application_name={long}"
            )),
            UriError::OptionValue("application_name".to_owned())
        );
    }

    #[test]
    fn uri_refused_forms() {
        assert_eq!(err("mongodb+srv://cluster.example.com/crm"), UriError::Srv);
        assert_eq!(err("MONGODB+SRV://cluster.example.com/crm"), UriError::Srv);
        // `hostaddr` e `host` di PostgreSQL (anche `host=a,b`).
        for value in [
            "postgres://db.example.com/crm?hostaddr=10.0.0.5",
            "postgres://db.example.com/crm?host=a,b",
            "postgres://db.example.com/crm?host=%2Fvar%2Frun%2Fpostgresql",
            "postgres:///crm?host=a.example.com",
        ] {
            assert!(
                matches!(
                    err(value),
                    UriError::OptionNotAllowed(_) | UriError::HostMissing
                ),
                "{value}"
            );
        }
        // `instance` di SQL Server, nell'host o come opzione.
        assert_eq!(
            err("mssql://sql.example.com\\SQLEXPRESS/vendite"),
            UriError::HostInvalid
        );
        assert_eq!(
            err("mssql://sql.example.com%5CSQLEXPRESS/vendite"),
            UriError::HostInvalid
        );
        assert_eq!(
            err("mssql://sql.example.com/vendite?instance=SQLEXPRESS"),
            UriError::OptionNotAllowed(Some("instance".to_owned()))
        );
        // Socket Unix: host mancante (socket predefinito) o percorso.
        assert_eq!(err("postgres:///crm"), UriError::HostMissing);
        assert_eq!(err("postgres://u:pw@/crm"), UriError::HostMissing);
        assert_eq!(
            err("postgres://%2Fvar%2Frun%2Fpostgresql/crm"),
            UriError::UnixSocket
        );
        assert_eq!(
            err("mongodb://%2Ftmp%2Fmongodb-27017.sock/crm"),
            UriError::UnixSocket
        );
        // MySQL: `prefer_socket` e `socket` (il driver seguirebbe il socket
        // annunciato dal server, nota vincolante del Task 1).
        for name in ["prefer_socket", "socket"] {
            assert_eq!(
                err(&format!("mysql://db.example.com/x?{name}=true")),
                UriError::OptionNotAllowed(Some(name.to_owned())),
                "{name}"
            );
        }
        // SQL Server: stringhe ADO e JDBC, `trust_cert`.
        assert_eq!(
            err("server=tcp:sql.example.com,1433;TrustServerCertificate=true"),
            UriError::Scheme
        );
        assert_eq!(
            err("jdbc:sqlserver://sql.example.com:1433;databaseName=x"),
            UriError::Scheme
        );
        assert_eq!(
            err("mssql://sql.example.com/x?trust_cert=true"),
            UriError::OptionNotAllowed(Some("trust_cert".to_owned()))
        );
        // Caratteri jolly, frammento, host vuoto in una lista.
        assert_eq!(err("postgres://*.example.com/crm"), UriError::HostInvalid);
        assert_eq!(err("postgres://db.example.com/crm#x"), UriError::Fragment);
        assert_eq!(err("mongodb://a.example.com,/crm"), UriError::HostMissing);
    }

    #[test]
    fn uri_tls_wants() {
        let tls = |value: &str| ok(value).tls;
        assert_eq!(tls("postgres://h.example.com/x"), TlsWant::Prefer);
        assert_eq!(
            tls("postgres://h.example.com/x?sslmode=disable"),
            TlsWant::Disable
        );
        assert_eq!(
            tls("postgres://h.example.com/x?sslmode=require"),
            TlsWant::Require
        );
        assert_eq!(
            tls("postgres://h.example.com/x?sslmode=verify-ca"),
            TlsWant::VerifyCa
        );
        assert_eq!(
            tls("postgres://h.example.com/x?sslmode=verify-full"),
            TlsWant::VerifyFull
        );
        assert_eq!(tls("mysql://h.example.com/x"), TlsWant::Prefer);
        assert_eq!(
            tls("mysql://h.example.com/x?ssl-mode=disabled"),
            TlsWant::Disable
        );
        assert_eq!(
            tls("mysql://h.example.com/x?ssl-mode=required"),
            TlsWant::Require
        );
        assert_eq!(
            tls("mysql://h.example.com/x?ssl-mode=verify_ca"),
            TlsWant::VerifyCa
        );
        assert_eq!(
            tls("mysql://h.example.com/x?ssl-mode=verify_identity"),
            TlsWant::VerifyFull
        );
        assert_eq!(tls("mssql://h.example.com/x"), TlsWant::VerifyFull);
        assert_eq!(
            tls("mssql://h.example.com/x?encrypt=false"),
            TlsWant::Disable
        );
        assert_eq!(
            tls("mssql://h.example.com/x?trust_server_certificate=true"),
            TlsWant::Require
        );
        assert_eq!(tls("mongodb://h.example.com/x"), TlsWant::Disable);
        assert_eq!(
            tls("mongodb://h.example.com/x?tls=true"),
            TlsWant::VerifyFull
        );
        assert_eq!(
            tls("mongodb://h.example.com/x?tls=true&tlsAllowInvalidCertificates=true"),
            TlsWant::Require
        );
        assert_eq!(
            tls("mongodb://h.example.com/x?tlsAllowInvalidCertificates=true"),
            TlsWant::Require
        );
        assert_eq!(
            tls("mongodb://h.example.com/x?tls=false&tlsAllowInvalidCertificates=true"),
            TlsWant::Disable
        );
    }

    #[test]
    fn uri_error_never_contains_value() {
        const MARK: &str = "PASSWORD-MARCATORE-91c4";
        let user = "UTENTE-MARCATORE-5e2a";
        let host = "host-marcatore-77d0.example.com";
        let bad = [
            format!("redis://{user}:{MARK}@{host}/0"),
            format!("mongodb+srv://{user}:{MARK}@{host}/crm"),
            format!("postgres://{user}:{MARK}@{host}:99999/crm"),
            format!("postgres://{user}:{MARK}@{host}/crm?sslmode={MARK}"),
            format!("postgres://{user}:{MARK}@{host}/crm?{MARK}=1"),
            format!("postgres://{user}:{MARK}@{host},{host}/crm"),
            format!("postgres://{user}:{MARK}@{host}/crm#{MARK}"),
            format!("mongodb://{user}:{MARK}@{host}"),
            format!("mongodb://{user}:{MARK}@%2F{MARK}/crm"),
            format!("postgres://{user}:{MARK}%FF@{host}/crm"),
            format!("postgres://{user}:{MARK}@[{MARK}]/crm"),
            format!("postgres://{user}:{MARK}@{host}/a/{MARK}"),
            // Password con «/» non codificata: si spezza l'autorità.
            format!("postgres://{user}:{MARK}/x@{host}/crm"),
        ];
        for value in &bad {
            let error = err(value);
            for text in [error.message(), error.to_string(), format!("{error:?}")] {
                assert!(!text.contains(MARK), "{text}");
                assert!(!text.contains(user), "{text}");
                assert!(!text.contains("marcatore"), "{text}");
            }
        }
        // Il `Debug` di una stringa valida non porta utente, password, host
        // né database.
        let uri = ok(&format!(
            "postgres://{user}:{MARK}@{host}/db-{MARK}?application_name={MARK}"
        ));
        let debug = format!("{uri:?}");
        assert!(!debug.contains(MARK), "{debug}");
        assert!(!debug.contains(user), "{debug}");
        assert!(!debug.contains("marcatore"), "{debug}");
        assert!(debug.contains("application_name"), "{debug}");
    }
}
