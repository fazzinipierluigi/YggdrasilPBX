use std::os::unix::fs::PermissionsExt;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, generate_minimal_config};

fn test_config(config_dir: std::path::PathBuf) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: config_dir.parent().unwrap().to_path_buf(),
        config_dir,
        download_url: "http://example.invalid/artifact.tar.gz".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port: 8088,
        ari_username: "svc-ari".to_string(),
        ari_password: "changeme".to_string(),
        ami_port: 5038,
        ami_username: "svc-ami".to_string(),
        ami_password: "changeme-ami".to_string(),
        health_check_interval: std::time::Duration::from_secs(5),
        max_consecutive_health_check_failures: 3,
        restart_backoff: BackoffConfig {
            initial_delay: std::time::Duration::from_secs(1),
            max_delay: std::time::Duration::from_secs(30),
            multiplier: 2.0,
        },
        log_file: None,
    }
}

#[test]
fn writes_all_expected_files() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    assert!(config_dir.join("asterisk.conf").is_file());
    assert!(config_dir.join("http.conf").is_file());
    assert!(config_dir.join("ari.conf").is_file());
}

#[test]
fn ari_conf_contains_configured_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("ari.conf")).unwrap();
    assert!(
        content.lines().any(|line| line == "[svc-ari]"),
        "la sezione utente di ari.conf deve essere [svc-ari]: {content}"
    );
    assert!(content.contains("password = changeme"));
}

#[test]
fn ari_conf_requests_linkedid_channelvar() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("ari.conf")).unwrap();
    assert!(
        content
            .lines()
            .any(|line| line == "channelvars = CHANNEL(linkedid)"),
        "[general] di ari.conf deve chiedere CHANNEL(linkedid): {content}"
    );
}

#[test]
fn http_conf_binds_the_configured_ari_port() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("http.conf")).unwrap();
    assert!(content.contains("8088"));
}

#[test]
fn ari_conf_is_not_readable_by_group_or_other() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let mode = std::fs::metadata(config_dir.join("ari.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o077,
        0,
        "ari.conf deve essere leggibile solo dal proprietario, mode={mode:o}"
    );

    let dir_mode = std::fs::metadata(&config_dir).unwrap().permissions().mode();
    assert_eq!(
        dir_mode & 0o077,
        0,
        "config_dir deve essere accessibile solo dal proprietario, mode={dir_mode:o}"
    );
}

#[test]
fn generating_twice_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();
    generate_minimal_config(&config).unwrap();

    assert!(config_dir.join("ari.conf").is_file());
}

#[test]
fn module_directory_points_into_the_installed_version() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("asterisk.conf")).unwrap();
    let expected = format!(
        "astmoddir => {}",
        tmp.path()
            .join("versions")
            .join("asterisk")
            .join("22.0.1")
            .join("modules")
            .display()
    );
    assert!(
        content.lines().any(|line| line == expected),
        "atteso `{expected}` in asterisk.conf:\n{content}"
    );
    assert!(
        !content.contains("/usr/lib/asterisk/modules"),
        "astmoddir non deve più puntare ai moduli di sistema"
    );
}

#[test]
fn modules_conf_enables_autoload() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("modules.conf")).unwrap();
    assert!(content.lines().any(|line| line == "[modules]"));
    assert!(content.lines().any(|line| line == "autoload = yes"));
}

#[test]
fn working_directories_are_created() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let var = tmp.path().join("asterisk-var");
    for dir in [
        var.clone(),
        var.join("spool"),
        var.join("run"),
        var.join("log"),
    ] {
        assert!(
            dir.is_dir(),
            "directory di lavoro mancante: {}",
            dir.display()
        );
    }
}

#[test]
fn working_directories_are_private_even_if_they_already_existed() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    let var = tmp.path().join("asterisk-var");
    for dir in [
        var.clone(),
        var.join("spool"),
        var.join("run"),
        var.join("log"),
    ] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    generate_minimal_config(&config).unwrap();

    for dir in [
        var.clone(),
        var.join("spool"),
        var.join("run"),
        var.join("log"),
    ] {
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode,
            0o700,
            "la directory di lavoro {} deve essere 0700, mode={mode:o}",
            dir.display()
        );
    }
}

#[test]
fn asterisk_conf_directories_section_is_not_a_template() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("asterisk.conf")).unwrap();
    assert!(
        content.lines().any(|line| line == "[directories]"),
        "la sezione deve essere [directories], non un template: Asterisk ignora [directories](!):\n{content}"
    );
    assert!(!content.contains("(!)"));
}

#[test]
fn data_directory_points_into_the_installed_version() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("asterisk.conf")).unwrap();
    let expected = format!(
        "astdatadir => {}",
        tmp.path()
            .join("versions")
            .join("asterisk")
            .join("22.0.1")
            .join("data")
            .display()
    );
    assert!(
        content.lines().any(|line| line == expected),
        "atteso `{expected}` in asterisk.conf (documentazione XML e rest-api di ARI \
         vivono nel tarball, non nella directory di lavoro):\n{content}"
    );
}

#[test]
fn logger_conf_points_at_the_configured_log_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().join("etc"));
    config.log_file = Some(std::path::PathBuf::from("/var/log/yggdrasil/asterisk.log"));

    generate_minimal_config(&config).unwrap();

    let logger = std::fs::read_to_string(config.config_dir.join("logger.conf")).unwrap();
    assert!(logger.contains("[logfiles]"), "{logger}");
    assert!(
        logger.contains("/var/log/yggdrasil/asterisk.log => notice,warning,error,verbose"),
        "{logger}"
    );
}

#[test]
fn no_logger_conf_without_a_log_file() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().join("etc"));

    generate_minimal_config(&config).unwrap();

    assert!(!config.config_dir.join("logger.conf").exists());
}

/// `manager.conf`: AMI solo in loopback sulla porta configurata, un solo
/// utente con le credenziali configurate, accettato solo da 127.0.0.1, con
/// il solo permesso `system` in scrittura (le azioni DB) e nessun permesso
/// in lettura: le risposte alle azioni arrivano comunque, gli eventi no.
#[test]
fn manager_conf_enables_a_loopback_only_ami_with_minimal_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("manager.conf")).unwrap();
    let lines: Vec<&str> = content
        .lines()
        .filter(|line| !line.starts_with(';') && !line.trim().is_empty())
        .collect();
    assert_eq!(
        lines,
        vec![
            "[general]",
            "enabled = yes",
            "webenabled = no",
            "bindaddr = 127.0.0.1",
            "port = 5038",
            "displayconnects = no",
            "[svc-ami]",
            "secret = changeme-ami",
            "deny = 0.0.0.0/0.0.0.0",
            "permit = 127.0.0.1/255.255.255.255",
            "write = system",
        ],
        "{content}"
    );

    let mode = std::fs::metadata(config_dir.join("manager.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o077,
        0,
        "manager.conf deve essere leggibile solo dal proprietario, mode={mode:o}"
    );
}

/// Credenziali AMI che spezzerebbero `manager.conf` (sezione, commento, a
/// capo) non vengono scritte.
#[test]
fn manager_conf_refuses_credentials_that_break_the_file() {
    for (username, password) in [
        ("svc]ami", "ok"),
        ("svc[ami", "ok"),
        ("svc;ami", "ok"),
        ("svc\nami", "ok"),
        ("", "ok"),
        ("svc-ami", "pass;word"),
        ("svc-ami", "pass\r\nwrite = all"),
        ("svc-ami", "pass]"),
        ("svc-ami", ""),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("etc");
        let mut config = test_config(config_dir.clone());
        config.ami_username = username.to_string();
        config.ami_password = password.to_string();

        assert!(
            generate_minimal_config(&config).is_err(),
            "{username:?} {password:?}"
        );
        assert!(
            !config_dir.join("manager.conf").exists(),
            "{username:?} {password:?}"
        );
    }
}
