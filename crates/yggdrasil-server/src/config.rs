use serde::Deserialize;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tracing::level_filters::LevelFilter;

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
}

#[derive(Debug, Clone, Deserialize)]
struct LoggingSection {
    path: PathBuf,
    #[serde(default = "default_log_level")]
    level: String,
}

fn default_log_level() -> String {
    "info".to_string()
}

#[derive(Debug, Clone, Deserialize)]
struct RawConfig {
    server: ServerSection,
    logging: LoggingSection,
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
}

/// Configurazione validata del layer di logging — vedi `crate::logging`.
#[derive(Debug, Clone)]
pub struct LoggingConfig {
    pub path: PathBuf,
    pub level: LevelFilter,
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

    #[error("bind fallito su {addr}: {source}")]
    Bind {
        addr: std::net::SocketAddr,
        #[source]
        source: std::io::Error,
    },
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

    let log_level = raw.logging.level.parse::<LevelFilter>().map_err(|_| {
        ServerConfigError::InvalidLogLevel {
            level: raw.logging.level.clone(),
        }
    })?;

    Ok(Config {
        mode: raw.server.mode,
        bind_addr: raw.server.bind_addr,
        http_port: raw.server.http_port,
        domain: raw.server.domain,
        logging: LoggingConfig {
            path: raw.logging.path,
            level: log_level,
        },
    })
}
