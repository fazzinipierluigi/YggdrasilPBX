//! Avvio e arresto del servizio Yggdrasil tramite l'init del sistema.

use std::env;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitSystem {
    Systemd,
    OpenRc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
}

/// `true` se `dir/name` è un file eseguibile (come `in_path` di `install.sh`).
fn in_path(path_var: &str, name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path_var.split(':').filter(|d| !d.is_empty()).any(|dir| {
        std::fs::metadata(Path::new(dir).join(name))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// Stessa regola di `packaging/install.sh`, con i percorsi dell'init
/// parametrici: systemd se `systemd_dir` esiste e `systemctl` è nel `PATH`;
/// altrimenti OpenRC se `rc-service` è nel `PATH` e c'è `run_openrc` o
/// `sbin_openrc`.
pub fn detect_init_in(
    path_var: &str,
    systemd_dir: &Path,
    run_openrc: &Path,
    sbin_openrc: &Path,
) -> Option<InitSystem> {
    if systemd_dir.is_dir() && in_path(path_var, "systemctl") {
        Some(InitSystem::Systemd)
    } else if in_path(path_var, "rc-service") && (run_openrc.exists() || sbin_openrc.exists()) {
        Some(InitSystem::OpenRc)
    } else {
        None
    }
}

pub fn detect_init() -> Option<InitSystem> {
    let path_var = env::var("PATH").unwrap_or_default();
    detect_init_in(
        &path_var,
        Path::new("/run/systemd/system"),
        Path::new("/run/openrc"),
        Path::new("/sbin/openrc"),
    )
}

/// `true` se il processo gira con euid 0.
pub fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

/// Comando (programma e argomenti) da eseguire; senza root lo si mostra con
/// `sudo` davanti.
pub fn service_command(init: InitSystem, action: ServiceAction) -> Vec<String> {
    let verb = match action {
        ServiceAction::Start => "start",
        ServiceAction::Stop => "stop",
    };
    let parts: [&str; 3] = match init {
        InitSystem::Systemd => ["systemctl", verb, "yggdrasil"],
        InitSystem::OpenRc => ["rc-service", "yggdrasil", verb],
    };
    parts.iter().map(|p| (*p).to_string()).collect()
}

/// Esegue il comando e attende la fine; `Err` porta un messaggio in italiano.
/// L'output del comando è catturato, non scritto sul terminale della TUI.
pub fn run_service(init: InitSystem, action: ServiceAction) -> Result<(), String> {
    let command = service_command(init, action);
    let (program, args) = command
        .split_first()
        .ok_or_else(|| "Comando del servizio vuoto".to_string())?;
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("Impossibile eseguire {}: {error}", command.join(" ")))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail.trim();
    let status = output.status.code().map_or_else(
        || "terminato da un segnale".to_string(),
        |c| format!("codice {c}"),
    );
    if detail.is_empty() {
        Err(format!("{} non riuscito ({status})", command.join(" ")))
    } else {
        Err(format!(
            "{} non riuscito ({status}): {detail}",
            command.join(" ")
        ))
    }
}
