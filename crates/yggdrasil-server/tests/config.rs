use std::io::Write;
use yggdrasil_server::{Mode, ServerConfigError, load_config};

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
