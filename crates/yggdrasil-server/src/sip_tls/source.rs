//! Fonte della coppia certificato-chiave (spec §8.1), risolta all'avvio.

use std::path::PathBuf;
use std::time::SystemTime;

use crate::config::{Config, Mode};

/// Da dove viene la coppia. Non cambia senza riavvio del servizio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourcePaths {
    /// Coppia del pannello (`direct_tls`).
    Panel { cert: PathBuf, key: PathBuf },
    /// Sezione `[sip_tls]` di `config.toml`.
    Dedicated { cert: PathBuf, key: PathBuf },
}

/// `mtime` e dimensione dei due file sorgente: se non cambiano non si rilegge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStamp {
    pub cert: (SystemTime, u64),
    pub key: (SystemTime, u64),
}

/// La sezione `[sip_tls]` batte il certificato del pannello; senza nessuno dei
/// due (anche in `behind_proxy`) non c'è fonte.
pub fn resolve_source(config: &Config) -> Option<SourcePaths> {
    if let Some(section) = &config.sip_tls {
        return Some(SourcePaths::Dedicated {
            cert: section.cert_path.clone(),
            key: section.key_path.clone(),
        });
    }
    match &config.mode {
        Mode::DirectTls {
            cert_path,
            key_path,
            ..
        } => Some(SourcePaths::Panel {
            cert: cert_path.clone(),
            key: key_path.clone(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SipTlsSection;

    fn config(mode: Mode, sip_tls: Option<SipTlsSection>) -> Config {
        Config {
            mode,
            bind_addr: "127.0.0.1".parse().unwrap(),
            http_port: 8080,
            domain: None,
            logging: crate::config::LoggingConfig {
                path: "/tmp/x.log".into(),
                level: tracing::level_filters::LevelFilter::INFO,
            },
            asterisk_release: None,
            tui_socket: "/nonexistent/tui.sock".into(),
            trusted_proxies: Vec::new(),
            sip_tls,
            scripts: Default::default(),
        }
    }

    fn section() -> SipTlsSection {
        SipTlsSection {
            cert_path: "/etc/sip/full.pem".into(),
            key_path: "/etc/sip/key.pem".into(),
        }
    }

    fn direct_tls() -> Mode {
        Mode::DirectTls {
            https_port: 8443,
            cert_path: "/etc/panel/c.pem".into(),
            key_path: "/etc/panel/k.pem".into(),
        }
    }

    #[test]
    fn resolve_source_order() {
        // La sezione dedicata batte il pannello.
        assert!(matches!(
            resolve_source(&config(direct_tls(), Some(section()))),
            Some(SourcePaths::Dedicated { cert, .. }) if cert.as_os_str() == "/etc/sip/full.pem"
        ));
        assert!(matches!(
            resolve_source(&config(direct_tls(), None)),
            Some(SourcePaths::Panel { cert, .. }) if cert.as_os_str() == "/etc/panel/c.pem"
        ));
        assert!(matches!(
            resolve_source(&config(Mode::BehindProxy, Some(section()))),
            Some(SourcePaths::Dedicated { .. })
        ));
        // `behind_proxy` e `direct_http` senza sezione: nessuna fonte.
        assert_eq!(resolve_source(&config(Mode::BehindProxy, None)), None);
        assert_eq!(resolve_source(&config(Mode::DirectHttp, None)), None);
    }
}
