use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use yggdrasil_tui::service::detect_init_in;
use yggdrasil_tui::{InitSystem, ServiceAction, service_command};

#[test]
fn systemd_commands() {
    assert_eq!(
        service_command(InitSystem::Systemd, ServiceAction::Start),
        ["systemctl", "start", "yggdrasil"]
    );
    assert_eq!(
        service_command(InitSystem::Systemd, ServiceAction::Stop),
        ["systemctl", "stop", "yggdrasil"]
    );
}

#[test]
fn openrc_commands() {
    assert_eq!(
        service_command(InitSystem::OpenRc, ServiceAction::Start),
        ["rc-service", "yggdrasil", "start"]
    );
    assert_eq!(
        service_command(InitSystem::OpenRc, ServiceAction::Stop),
        ["rc-service", "yggdrasil", "stop"]
    );
}

fn executable(dir: &Path, name: &str) {
    let path = dir.join(name);
    fs::write(&path, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn detects_systemd_only_with_runtime_dir_and_systemctl() {
    let bin = tempfile::tempdir().unwrap();
    let run = tempfile::tempdir().unwrap();
    let systemd_dir = run.path().join("systemd-system");
    fs::create_dir(&systemd_dir).unwrap();
    let path = bin.path().to_str().unwrap();
    let none = run.path().join("assente");

    // Né comando né directory.
    assert_eq!(detect_init_in(path, &systemd_dir, &none, &none), None);
    executable(bin.path(), "systemctl");
    assert_eq!(
        detect_init_in(path, &systemd_dir, &none, &none),
        Some(InitSystem::Systemd)
    );
    // systemctl presente ma systemd non è l'init in esecuzione.
    assert_eq!(detect_init_in(path, &none, &none, &none), None);
}

#[test]
fn detects_openrc_with_rc_service_and_run_dir_or_binary() {
    let bin = tempfile::tempdir().unwrap();
    let run = tempfile::tempdir().unwrap();
    let none = run.path().join("assente");
    let path = bin.path().to_str().unwrap();

    executable(bin.path(), "rc-service");
    assert_eq!(detect_init_in(path, &none, &none, &none), None);
    assert_eq!(
        detect_init_in(path, &none, run.path(), &none),
        Some(InitSystem::OpenRc)
    );
    assert_eq!(
        detect_init_in(path, &none, &none, run.path()),
        Some(InitSystem::OpenRc)
    );
}

#[test]
fn systemd_wins_when_both_are_present() {
    let bin = tempfile::tempdir().unwrap();
    let run = tempfile::tempdir().unwrap();
    executable(bin.path(), "systemctl");
    executable(bin.path(), "rc-service");
    assert_eq!(
        detect_init_in(
            bin.path().to_str().unwrap(),
            run.path(),
            run.path(),
            run.path()
        ),
        Some(InitSystem::Systemd)
    );
}

#[test]
fn non_executable_file_is_not_a_command() {
    let bin = tempfile::tempdir().unwrap();
    let run = tempfile::tempdir().unwrap();
    fs::write(bin.path().join("systemctl"), "").unwrap();
    assert_eq!(
        detect_init_in(
            bin.path().to_str().unwrap(),
            run.path(),
            run.path(),
            run.path()
        ),
        None
    );
}
