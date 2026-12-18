use serde::Deserialize;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tracing::level_filters::LevelFilter;
use yggdrasil_telephony::security::Cidr;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Mode {
    DirectHttp,
    DirectTls {
        https_port: u16,
        cert_path: PathBuf,
        key_path: PathBuf,
    },
    BehindProxy,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TenantRouting {
    Segment,
    Domain,
}

#[derive(Debug, Clone, Deserialize)]
struct ServerSection {
    #[serde(flatten)]
    mode: Mode,
    bind_addr: IpAddr,
    http_port: u16,
    domain: Option<String>,
    tenant_routing: TenantRouting,
    /// Proxy di cui ci si fida per `X-Forwarded-For` e `X-Forwarded-Proto`
    /// (CIDR). Solo in `behind_proxy`; se manca vale [`DEFAULT_TRUSTED_PROXIES`].
    trusted_proxies: Option<Vec<String>>,
}

/// Proxy fidati se `trusted_proxies` manca in `behind_proxy`: il proxy locale.
pub const DEFAULT_TRUSTED_PROXIES: [&str; 2] = ["127.0.0.1/32", "::1/128"];

#[derive(Debug, Clone, Deserialize)]
struct LoggingSection {
    path: PathBuf,
    #[serde(default = "default_log_level")]
    level: String,
}

fn default_log_level() -> String {
    "info".to_string()
}

/// Valori della release di Asterisk che il wizard di setup copia in
/// `platform_config`. Servono solo al wizard: a regime la fonte di verità è
/// `platform_config` su MongoDB, e modificare questa sezione dopo il setup non
/// ha effetto.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AsteriskRelease {
    pub download_url: String,
    pub version: String,
    pub public_keys: Vec<String>,
}

/// Sezione opzionale `[tui]`: canale locale della console di
/// amministrazione.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TuiSection {
    socket: Option<PathBuf>,
}

/// Sezione opzionale `[sip_tls]`: da dove viene il certificato del SIP su
/// TLS. Non accende il TLS: l'uso sta in `platform_config/sip_tls`. Entrambi i
/// percorsi o nessuno (un campo mancante è un errore di parsing).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SipTlsSection {
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
}

/// Sezione opzionale `[scripts]` (Fase 5, pezzo 4a): dove sta `muspell`.
/// Senza percorso si usa `muspell` accanto all'eseguibile del servizio
/// (`/proc/self/exe` risolto). Nessuna chiave per eseguire gli script senza
/// isolamento (ADR-0008): una chiave sconosciuta è un errore.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScriptsConfig {
    pub muspell: Option<PathBuf>,
}

/// Socket del canale locale della TUI se `[tui] socket` manca.
pub const DEFAULT_TUI_SOCKET: &str = "/run/yggdrasil/tui.sock";

#[derive(Debug, Clone, Deserialize)]
struct RawConfig {
    server: ServerSection,
    logging: LoggingSection,
    asterisk: Option<AsteriskRelease>,
    tui: Option<TuiSection>,
    sip_tls: Option<SipTlsSection>,
    scripts: Option<ScriptsConfig>,
}

/// Configurazione validata del layer HTTP/TLS. `tenant_routing = "domain"`
/// non può mai comparire qui: `load_config` lo rifiuta prima di costruire
/// questo tipo.
#[derive(Debug, Clone)]
pub struct Config {
    pub mode: Mode,
    pub bind_addr: IpAddr,
    pub http_port: u16,
    pub domain: Option<String>,
    pub logging: LoggingConfig,
    pub asterisk_release: Option<AsteriskRelease>,
    /// Socket Unix del canale locale della TUI (`[tui] socket`, predefinito
    /// [`DEFAULT_TUI_SOCKET`]).
    pub tui_socket: PathBuf,
    /// Proxy fidati per gli header `X-Forwarded-*`: in `behind_proxy` la
    /// lista di `[server] trusted_proxies` (predefinito loopback), negli altri
    /// modi vuota.
    pub trusted_proxies: Vec<Cidr>,
    /// `[sip_tls]`: fonte del certificato del SIP su TLS, se presente.
    pub sip_tls: Option<SipTlsSection>,
    /// `[scripts]`: percorso di `muspell`, se diverso da quello accanto
    /// all'eseguibile.
    pub scripts: ScriptsConfig,
}

impl Config {
    /// `true` se il pannello ascolta su `port` (`http_port`, o `https_port`
    /// in `direct_tls`): all'avvio ARI non può usarla.
    pub fn port_in_use(&self, port: u16) -> bool {
        port == self.http_port
            || matches!(&self.mode, Mode::DirectTls { https_port, .. } if *https_port == port)
    }
}

/// Configurazione validata del layer di logging — vedi `crate::logging`.
#[derive(Debug, Clone)]
pub struct LoggingConfig {
    pub path: PathBuf,
    pub level: LevelFilter,
}

/// Nome del file di log di Asterisk, accanto al log del servizio.
const ASTERISK_LOG_FILE: &str = "asterisk.log";

/// Percorso del log di Asterisk: `asterisk.log` nella directory di
/// `logging.path`. Dipende dal solo `config.toml`.
pub fn asterisk_log_path(logging: &LoggingConfig) -> PathBuf {
    // `load_config` accetta solo percorsi assoluti, quindi anche questo lo è.
    logging
        .path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join(ASTERISK_LOG_FILE)
}

/// Copre sia gli errori di configurazione (lettura file, parsing, validazione
/// incrociata) sia gli errori di avvio del server (bind di una porta) — vedi
/// Task 6, che riusa questo stesso tipo per gli errori di bind.
#[derive(Debug, Error)]
pub enum ServerConfigError {
    #[error("errore di I/O su {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("errore di parsing in {path}: {source}")]
    TomlParse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error(
        "porta {port}: http_port e https_port non possono essere uguali in modalità direct_tls"
    )]
    PortConflict { port: u16 },

    #[error("tenant_routing = \"domain\" non è ancora implementato, usa \"segment\"")]
    TenantRoutingNotImplemented,

    #[error("livello di log non valido \"{level}\": usa trace, debug, info, warn, error o off")]
    InvalidLogLevel { level: String },

    #[error("impossibile caricare cert/key TLS (cert: {cert_path}, key: {key_path}): {source}")]
    TlsLoad {
        cert_path: PathBuf,
        key_path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("sezione [asterisk] non valida: {reason}")]
    InvalidAsteriskRelease { reason: String },

    #[error("[logging] path deve essere un percorso assoluto: \"{path}\"")]
    RelativeLogPath { path: PathBuf },

    #[error("[server] trusted_proxies è ammesso solo in modalità behind_proxy")]
    TrustedProxiesOutsideProxyMode,

    #[error("[server] trusted_proxies: «{value}» non è una rete valida (esempio: 10.0.0.0/8)")]
    InvalidTrustedProxy { value: String },

    #[error("bind fallito su {addr}: {source}")]
    Bind {
        addr: std::net::SocketAddr,
        #[source]
        source: std::io::Error,
    },
}

fn validate_asterisk_release(release: &AsteriskRelease) -> Result<(), ServerConfigError> {
    let invalid = |reason: String| ServerConfigError::InvalidAsteriskRelease { reason };
    if release.download_url.trim().is_empty() {
        return Err(invalid("download_url è vuoto".to_string()));
    }
    if release.version.trim().is_empty() {
        return Err(invalid("version è vuoto".to_string()));
    }
    if release.public_keys.is_empty() {
        return Err(invalid("public_keys è vuoto".to_string()));
    }
    // Stessa funzione che il supervisor applica a `platform_config`: una chiave
    // accettata qui è una chiave con cui il servizio riparte.
    for (index, encoded) in release.public_keys.iter().enumerate() {
        yggdrasil_asterisk_supervisor::validate_public_key(encoded)
            .map_err(|error| invalid(format!("public_keys[{index}]: {error}")))?;
    }
    Ok(())
}

pub fn load_config(path: &Path) -> Result<Config, ServerConfigError> {
    let contents = std::fs::read_to_string(path).map_err(|source| ServerConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    let raw: RawConfig =
        toml::from_str(&contents).map_err(|source| ServerConfigError::TomlParse {
            path: path.to_path_buf(),
            source,
        })?;

    if raw.server.tenant_routing == TenantRouting::Domain {
        return Err(ServerConfigError::TenantRoutingNotImplemented);
    }

    if let Mode::DirectTls { https_port, .. } = &raw.server.mode
        && *https_port == raw.server.http_port
    {
        return Err(ServerConfigError::PortConflict {
            port: raw.server.http_port,
        });
    }

    if !raw.logging.path.is_absolute() {
        return Err(ServerConfigError::RelativeLogPath {
            path: raw.logging.path,
        });
    }

    let log_level = raw.logging.level.parse::<LevelFilter>().map_err(|_| {
        ServerConfigError::InvalidLogLevel {
            level: raw.logging.level.clone(),
        }
    })?;

    if let Some(release) = &raw.asterisk {
        validate_asterisk_release(release)?;
    }

    let trusted_proxies = match (&raw.server.mode, &raw.server.trusted_proxies) {
        (Mode::BehindProxy, Some(list)) => parse_trusted_proxies(list.iter().map(String::as_str))?,
        (Mode::BehindProxy, None) => parse_trusted_proxies(DEFAULT_TRUSTED_PROXIES)?,
        (_, Some(_)) => return Err(ServerConfigError::TrustedProxiesOutsideProxyMode),
        (_, None) => Vec::new(),
    };

    Ok(Config {
        mode: raw.server.mode,
        bind_addr: raw.server.bind_addr,
        http_port: raw.server.http_port,
        domain: raw.server.domain,
        logging: LoggingConfig {
            path: raw.logging.path,
            level: log_level,
        },
        asterisk_release: raw.asterisk,
        tui_socket: raw
            .tui
            .and_then(|tui| tui.socket)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_TUI_SOCKET)),
        trusted_proxies,
        sip_tls: raw.sip_tls,
        scripts: raw.scripts.unwrap_or_default(),
    })
}

fn parse_trusted_proxies<'a>(
    values: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<Cidr>, ServerConfigError> {
    values
        .into_iter()
        .map(|value| {
            Cidr::parse(value.trim()).map_err(|_| ServerConfigError::InvalidTrustedProxy {
                value: value.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asterisk_log_sits_next_to_the_service_log() {
        let logging = LoggingConfig {
            path: PathBuf::from("/var/log/yggdrasil/yggdrasil.log"),
            level: LevelFilter::INFO,
        };
        assert_eq!(
            asterisk_log_path(&logging),
            PathBuf::from("/var/log/yggdrasil/asterisk.log")
        );
    }
}
