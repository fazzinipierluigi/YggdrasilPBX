use std::os::unix::fs::PermissionsExt;
use yggdrasil_asterisk_supervisor::{
    BackoffConfig, SupervisorConfig, TENANT_MOH_CONF, VOICEMAIL_CONF, generate_minimal_config,
    sounds_base_dir,
};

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
fn logger_conf_enables_the_security_channel() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().join("etc"));
    config.log_file = Some(std::path::PathBuf::from("/var/log/yggdrasil/asterisk.log"));

    generate_minimal_config(&config).unwrap();

    let logger = std::fs::read_to_string(config.config_dir.join("logger.conf")).unwrap();
    assert!(
        logger.contains("/var/log/yggdrasil/security.log => [json]security\n"),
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

/// AMI spento in modo esplicito: senza `manager.conf` Asterisk 22 lo tiene
/// già spento, ma un file rimasto da una prova (o scritto a mano) lo
/// riaccenderebbe. Il supervisore scrive sempre `enabled = no`.
#[test]
fn manager_conf_disables_ami() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("manager.conf"),
        "[general]\nenabled = yes\nport = 5038\n\n[intruso]\nsecret = x\nwrite = all\n",
    )
    .unwrap();
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("manager.conf")).unwrap();
    let lines: Vec<&str> = content
        .lines()
        .filter(|line| !line.starts_with(';') && !line.trim().is_empty())
        .collect();
    assert_eq!(lines, vec!["[general]", "enabled = no"], "{content}");
}

/// Righe significative di `musiconhold.conf` (senza commenti né righe vuote).
fn musiconhold_lines(config_dir: &std::path::Path) -> Vec<String> {
    let content = std::fs::read_to_string(config_dir.join("musiconhold.conf")).unwrap();
    content
        .lines()
        .filter(|line| !line.starts_with(';') && !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// La classe `default` suona la musica d'attesa di sistema, che sta nel
/// tarball (`<astdatadir>/moh`); le classi dei tenant arrivano dal file
/// generato dalla telefonia, incluso solo se c'è.
#[test]
fn musiconhold_conf_has_default_class_on_system_files_and_includes_tenant_classes() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let moh_dir = tmp
        .path()
        .join("versions")
        .join("asterisk")
        .join("22.0.1")
        .join("data")
        .join("moh");
    let lines = musiconhold_lines(&config_dir);
    assert_eq!(
        lines,
        vec![
            "[default]".to_string(),
            "mode = files".to_string(),
            format!("directory = {}", moh_dir.display()),
            format!("#tryinclude {TENANT_MOH_CONF}"),
        ],
    );
    assert_eq!(TENANT_MOH_CONF, "musiconhold-tenants.conf");
}

/// Gli audio dei tenant stanno fuori dalla cartella della versione di
/// Asterisk, che sparisce a ogni aggiornamento.
#[test]
fn sounds_base_dir_is_persistent_outside_versions() {
    let data_dir = std::path::Path::new("/var/lib/yggdrasil/asterisk");
    let base = sounds_base_dir(data_dir);
    assert_eq!(base, data_dir.join("sounds"));
    assert!(!base.starts_with(data_dir.join("versions")));
}

#[test]
fn sounds_base_dir_is_created_and_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().join("etc"));
    let base = sounds_base_dir(&config.data_dir);
    std::fs::create_dir_all(base.join("acme")).unwrap();
    std::fs::write(base.join("acme").join("benvenuto.wav"), b"RIFF").unwrap();

    generate_minimal_config(&config).unwrap();
    generate_minimal_config(&config).unwrap();

    assert!(base.is_dir());
    assert_eq!(
        std::fs::read(base.join("acme").join("benvenuto.wav")).unwrap(),
        b"RIFF"
    );
}

/// Le registrazioni ARI di `*77` scrivono in `spool/recording`, che Asterisk
/// non crea da sé.
#[test]
fn the_recording_spool_exists() {
    let dir = tempfile::tempdir().unwrap();
    let config = test_config(dir.path().join("config"));
    generate_minimal_config(&config).unwrap();
    assert!(dir.path().join("asterisk-var/spool/recording").is_dir());
}

/// Le registrazioni delle chiamate e i tratti del tasto in chiamata: solo
/// il proprietario, anche se Asterisk le aveva già create con 0755.
#[test]
fn the_recording_directories_are_private() {
    let dir = tempfile::tempdir().unwrap();
    let config = test_config(dir.path().join("config"));
    let monitor = dir.path().join("asterisk-var/spool/monitor");
    std::fs::create_dir_all(&monitor).unwrap();
    std::fs::set_permissions(&monitor, std::fs::Permissions::from_mode(0o755)).unwrap();
    generate_minimal_config(&config).unwrap();
    for path in [monitor, dir.path().join("asterisk-var/recordings")] {
        let meta = std::fs::metadata(&path).unwrap();
        assert!(meta.is_dir(), "{}", path.display());
        assert_eq!(
            meta.permissions().mode() & 0o777,
            0o700,
            "{}",
            path.display()
        );
    }
}

/// `features.conf` porta il tasto di registrazione `*1`.
#[test]
fn features_conf_maps_the_recording_key() {
    let dir = tempfile::tempdir().unwrap();
    let config = test_config(dir.path().join("config"));
    generate_minimal_config(&config).unwrap();
    let text = std::fs::read_to_string(
        dir.path()
            .join("config")
            .join(yggdrasil_asterisk_supervisor::FEATURES_CONF),
    )
    .unwrap();
    assert_eq!(text, yggdrasil_asterisk_supervisor::FEATURES_CONF_TEXT);
    assert!(text.contains("[featuremap]\nautomixmon => *1\n"), "{text}");
    assert!(
        text.contains("ygg_recdeny => *1,self,Playback,beeperr\n"),
        "{text}"
    );
}

/// `voicemail.conf` nasce con permessi 0640 e senza caselle, e non sostituisce
/// mai quello generato dalla telefonia (con i PIN).
#[test]
fn voicemail_conf_is_written_only_if_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();
    let path = config_dir.join(VOICEMAIL_CONF);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
    let content = std::fs::read_to_string(&path).unwrap();
    assert!(content.contains("[general]"), "{content}");
    assert!(content.contains("pollmailboxes = yes"), "{content}");
    assert!(content.contains("minpassword = 4"), "{content}");
    assert!(!content.contains("externpassnotify"), "{content}");
    assert!(!content.contains("=>"), "{content}");

    std::fs::write(&path, "[tenant-acme]\n100 => 4711,Mario\n").unwrap();
    generate_minimal_config(&config).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[tenant-acme]\n100 => 4711,Mario\n"
    );
}
