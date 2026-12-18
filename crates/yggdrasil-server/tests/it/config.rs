use std::io::Write;
use yggdrasil_server::{Mode, ServerConfigError, load_config};
use yggdrasil_telephony::security::Cidr;

fn write_temp_config(contents: &str) -> tempfile::TempPath {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(contents.as_bytes()).unwrap();
    file.into_temp_path()
}

#[test]
fn parses_direct_http_mode() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let config = load_config(&path).unwrap();

    assert!(matches!(config.mode, Mode::DirectHttp));
    assert_eq!(config.http_port, 8080);
}

#[test]
fn parses_direct_tls_mode_with_all_required_fields() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 8080
https_port = 8443
cert_path = "/etc/yggdrasil/tls/fullchain.pem"
key_path = "/etc/yggdrasil/tls/privkey.pem"
domain = "pbx.azienda.com"
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let config = load_config(&path).unwrap();

    match config.mode {
        Mode::DirectTls {
            https_port,
            cert_path,
            key_path,
        } => {
            assert_eq!(https_port, 8443);
            assert_eq!(
                cert_path.to_str().unwrap(),
                "/etc/yggdrasil/tls/fullchain.pem"
            );
            assert_eq!(key_path.to_str().unwrap(), "/etc/yggdrasil/tls/privkey.pem");
        }
        other => panic!("expected DirectTls, got {other:?}"),
    }
    assert_eq!(config.domain.as_deref(), Some("pbx.azienda.com"));
}

#[test]
fn parses_behind_proxy_mode() {
    let path = write_temp_config(
        r#"
[server]
mode = "behind_proxy"
bind_addr = "0.0.0.0"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let config = load_config(&path).unwrap();

    assert!(matches!(config.mode, Mode::BehindProxy));
}

#[test]
fn direct_tls_missing_https_port_fails_to_parse() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 8080
cert_path = "/tmp/cert.pem"
key_path = "/tmp/key.pem"
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TomlParse { .. }));
}

#[test]
fn rejects_tenant_routing_domain() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "domain"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(
        err,
        ServerConfigError::TenantRoutingNotImplemented
    ));
}

#[test]
fn rejects_matching_http_and_https_ports_in_direct_tls() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 8443
https_port = 8443
cert_path = "/tmp/cert.pem"
key_path = "/tmp/key.pem"
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(
        err,
        ServerConfigError::PortConflict { port: 8443 }
    ));
}

#[test]
fn rejects_invalid_bind_addr() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "not-an-ip"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TomlParse { .. }));
}

#[test]
fn missing_config_file_gives_a_clear_error_not_a_panic() {
    let err = load_config(std::path::Path::new("/nonexistent/path/config.toml")).unwrap_err();

    match err {
        ServerConfigError::Io { path, .. } => {
            assert_eq!(
                path,
                std::path::PathBuf::from("/nonexistent/path/config.toml")
            );
        }
        other => panic!("expected Io error, got {other:?}"),
    }
}

#[test]
fn parses_logging_section_with_explicit_level() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
level = "debug"
"#,
    );

    let config = load_config(&path).unwrap();

    assert_eq!(
        config.logging.path,
        std::path::PathBuf::from("/var/log/yggdrasil/yggdrasil.log")
    );
    assert_eq!(
        config.logging.level,
        tracing::level_filters::LevelFilter::DEBUG
    );
}

#[test]
fn logging_level_defaults_to_info_when_omitted() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let config = load_config(&path).unwrap();

    assert_eq!(
        config.logging.level,
        tracing::level_filters::LevelFilter::INFO
    );
}

#[test]
fn rejects_unrecognized_logging_level() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
level = "verbose"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(
        err,
        ServerConfigError::InvalidLogLevel { level } if level == "verbose"
    ));
}

#[test]
fn missing_logging_section_fails_to_parse() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TomlParse { .. }));
}

const BASE_CONFIG: &str = r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#;

/// Base64 standard di 32 byte a zero: forma valida di una chiave pubblica.
const VALID_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

#[test]
fn config_without_asterisk_section_has_no_release() {
    let path = write_temp_config(BASE_CONFIG);

    let config = load_config(&path).unwrap();

    assert!(config.asterisk_release.is_none());
}

#[test]
fn config_with_asterisk_section_exposes_the_release() {
    let path = write_temp_config(&format!(
        "{BASE_CONFIG}\n[asterisk]\ndownload_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"{VALID_KEY}\"]\n"
    ));

    let release = load_config(&path).unwrap().asterisk_release.unwrap();

    assert_eq!(release.download_url, "https://esempio/a.tar.gz");
    assert_eq!(release.version, "22.11.0");
    assert_eq!(release.public_keys, vec![VALID_KEY.to_string()]);
}

#[test]
fn asterisk_section_missing_a_field_fails_to_parse() {
    let path = write_temp_config(&format!(
        "{BASE_CONFIG}\n[asterisk]\ndownload_url = \"https://esempio/a.tar.gz\"\npublic_keys = [\"{VALID_KEY}\"]\n"
    ));

    assert!(matches!(
        load_config(&path),
        Err(ServerConfigError::TomlParse { .. })
    ));
}

#[test]
fn asterisk_section_with_unknown_key_fails_to_parse() {
    // Un refuso (per esempio `public_key` al posto di `public_keys`) non deve
    // passare in silenzio: la sezione completa più una chiave sconosciuta.
    let path = write_temp_config(&format!(
        "{BASE_CONFIG}\n[asterisk]\ndownload_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"{VALID_KEY}\"]\nchiave_sconosciuta = \"x\"\n"
    ));

    assert!(matches!(
        load_config(&path),
        Err(ServerConfigError::TomlParse { .. })
    ));
}

#[test]
fn asterisk_section_with_invalid_values_is_rejected() {
    for section in [
        format!("download_url = \"\"\nversion = \"22.11.0\"\npublic_keys = [\"{VALID_KEY}\"]"),
        format!("download_url = \"https://esempio/a.tar.gz\"\nversion = \"\"\npublic_keys = [\"{VALID_KEY}\"]"),
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = []".to_string(),
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"non-base64!\"]".to_string(),
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"AAAA\"]".to_string(),
        // 32 byte in base64 corretto ma non una chiave ed25519 valida (y = 2 non è sulla curva).
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"AgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"]".to_string(),
    ] {
        let path = write_temp_config(&format!("{BASE_CONFIG}\n[asterisk]\n{section}\n"));

        assert!(
            matches!(
                load_config(&path),
                Err(ServerConfigError::InvalidAsteriskRelease { .. })
            ),
            "sezione accettata per errore:\n{section}"
        );
    }
}

#[test]
fn rejects_a_relative_logging_path() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "log/yggdrasil.log"
"#,
    );

    let error = load_config(&path).unwrap_err();

    assert!(matches!(error, ServerConfigError::RelativeLogPath { .. }));
    assert!(error.to_string().contains("percorso assoluto"), "{error}");
}

#[test]
fn tui_socket_defaults_to_run_yggdrasil() {
    let path = write_temp_config(BASE_CONFIG);

    let config = load_config(&path).unwrap();

    assert_eq!(
        config.tui_socket,
        std::path::PathBuf::from("/run/yggdrasil/tui.sock")
    );
}

#[test]
fn tui_socket_from_the_tui_section() {
    let path = write_temp_config(&format!(
        "{BASE_CONFIG}\n[tui]\nsocket = \"/tmp/x/tui.sock\"\n"
    ));

    let config = load_config(&path).unwrap();

    assert_eq!(
        config.tui_socket,
        std::path::PathBuf::from("/tmp/x/tui.sock")
    );
}

/// Porte del pannello: `http_port` sempre, `https_port` in `direct_tls`.
/// All'avvio il server rifiuta un ARI sulla stessa porta.
#[test]
fn port_in_use_covers_http_and_https_ports() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 5038
https_port = 8443
cert_path = "/etc/yggdrasil/tls/fullchain.pem"
key_path = "/etc/yggdrasil/tls/privkey.pem"
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );
    let config = load_config(&path).unwrap();

    assert!(config.port_in_use(5038));
    assert!(config.port_in_use(8443));
    assert!(!config.port_in_use(5039));
}

fn behind_proxy_config(extra: &str) -> tempfile::TempPath {
    write_temp_config(&format!(
        r#"
[server]
mode = "behind_proxy"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"
{extra}

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#
    ))
}

#[test]
fn trusted_proxies_outside_behind_proxy_is_a_config_error() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"
trusted_proxies = ["10.0.0.0/8"]

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let error = load_config(&path).unwrap_err();

    assert!(matches!(
        error,
        ServerConfigError::TrustedProxiesOutsideProxyMode
    ));
}

#[test]
fn trusted_proxies_default_is_loopback() {
    let config = load_config(&behind_proxy_config("")).unwrap();

    assert_eq!(
        config.trusted_proxies,
        vec![
            Cidr::parse("127.0.0.1/32").unwrap(),
            Cidr::parse("::1/128").unwrap()
        ]
    );
}

#[test]
fn trusted_proxies_accepts_a_custom_list() {
    let config = load_config(&behind_proxy_config(
        r#"trusted_proxies = ["10.0.0.0/8", "192.0.2.7"]"#,
    ))
    .unwrap();

    assert_eq!(
        config.trusted_proxies,
        vec![
            Cidr::parse("10.0.0.0/8").unwrap(),
            Cidr::parse("192.0.2.7/32").unwrap()
        ]
    );
}

#[test]
fn trusted_proxies_with_a_bad_entry_is_a_config_error() {
    let error = load_config(&behind_proxy_config(
        r#"trusted_proxies = ["non-una-rete"]"#,
    ))
    .unwrap_err();

    assert!(matches!(
        error,
        ServerConfigError::InvalidTrustedProxy { value } if value == "non-una-rete"
    ));
}

#[test]
fn trusted_proxies_is_empty_outside_behind_proxy() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    assert!(load_config(&path).unwrap().trusted_proxies.is_empty());
}

fn config_with_tail(tail: &str) -> tempfile::TempPath {
    write_temp_config(&format!(
        r#"
[server]
mode = "behind_proxy"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"

{tail}
"#
    ))
}

#[test]
fn config_sip_tls_needs_both_paths() {
    let ok = load_config(&config_with_tail(
        "[sip_tls]\ncert_path = \"/etc/sip/full.pem\"\nkey_path = \"/etc/sip/key.pem\"",
    ))
    .unwrap();
    let section = ok.sip_tls.unwrap();
    assert_eq!(
        section.cert_path,
        std::path::PathBuf::from("/etc/sip/full.pem")
    );
    assert_eq!(
        section.key_path,
        std::path::PathBuf::from("/etc/sip/key.pem")
    );
    assert!(
        load_config(&config_with_tail(""))
            .unwrap()
            .sip_tls
            .is_none()
    );
    for only in [
        "[sip_tls]\ncert_path = \"/etc/sip/full.pem\"",
        "[sip_tls]\nkey_path = \"/etc/sip/key.pem\"",
    ] {
        let error = load_config(&config_with_tail(only)).unwrap_err();
        assert!(
            matches!(error, ServerConfigError::TomlParse { .. }),
            "{error}"
        );
    }
}

#[test]
fn config_sip_tls_unknown_field_is_error() {
    let error = load_config(&config_with_tail(
        "[sip_tls]\ncert_path = \"/a\"\nkey_path = \"/b\"\nport = 5061",
    ))
    .unwrap_err();
    assert!(
        matches!(error, ServerConfigError::TomlParse { .. }),
        "{error}"
    );
}

/// `[scripts]` è facoltativa (spec degli script, Valori): senza, nessun
/// percorso di `muspell` (si cerca accanto all'eseguibile); con `muspell`
/// il percorso; una chiave sconosciuta (per esempio un modo per saltare
/// l'isolamento) è un errore.
#[test]
fn config_scripts_section_optional() {
    let base = r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#;
    let config = load_config(&write_temp_config(base)).unwrap();
    assert_eq!(config.scripts.muspell, None);

    let with = format!("{base}\n[scripts]\nmuspell = \"/opt/yggdrasil/muspell\"\n");
    let config = load_config(&write_temp_config(&with)).unwrap();
    assert_eq!(
        config.scripts.muspell.as_deref(),
        Some(std::path::Path::new("/opt/yggdrasil/muspell"))
    );

    let empty = format!("{base}\n[scripts]\n");
    let config = load_config(&write_temp_config(&empty)).unwrap();
    assert_eq!(config.scripts.muspell, None);

    let unknown = format!("{base}\n[scripts]\nunsandboxed = true\n");
    assert!(matches!(
        load_config(&write_temp_config(&unknown)),
        Err(ServerConfigError::TomlParse { .. })
    ));
}
