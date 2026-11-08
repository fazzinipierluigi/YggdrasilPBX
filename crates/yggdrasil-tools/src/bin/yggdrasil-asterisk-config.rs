//! `yggdrasil-asterisk-config`: genera la configurazione minima di Asterisk
//! con lo stesso codice del supervisor. Serve allo smoke test della build:
//! la configurazione provata è quella reale, non una copia scritta a mano.
//!
//!   yggdrasil-asterisk-config --data-dir <dir> --config-dir <dir> \
//!       --version <v> --ari-port <porta> --ari-username <u> --ari-password <p>

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, generate_minimal_config};

const USAGE: &str = "uso: yggdrasil-asterisk-config --data-dir <dir> --config-dir <dir> --version <v> --ari-port <porta> --ari-username <utente> --ari-password <password>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options: HashMap<String, String> = HashMap::new();
    for pair in args.chunks(2) {
        let [name, value] = pair else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        options.insert(name.clone(), value.clone());
    }
    let get = |name: &str| options.get(name).cloned();

    let (Some(data_dir), Some(config_dir), Some(version), Some(port), Some(user), Some(password)) = (
        get("--data-dir"),
        get("--config-dir"),
        get("--version"),
        get("--ari-port"),
        get("--ari-username"),
        get("--ari-password"),
    ) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Ok(ari_port) = port.parse::<u16>() else {
        eprintln!("--ari-port deve essere un numero di porta valido");
        return ExitCode::from(2);
    };

    let config = SupervisorConfig {
        data_dir: PathBuf::from(data_dir),
        config_dir: PathBuf::from(config_dir),
        // Non usati da `generate_minimal_config`: valori di comodo.
        download_url: String::new(),
        public_keys: Vec::new(),
        version,
        ari_port,
        // Lo smoke test non usa l'AMI: porta standard e le credenziali di ARI
        // solo per un `manager.conf` valido (un'installazione ha credenziali
        // AMI proprie, vedi `load_config`).
        ami_port: yggdrasil_asterisk_supervisor::DEFAULT_AMI_PORT,
        ami_username: user.clone(),
        ami_password: password.clone(),
        ari_username: user,
        ari_password: password,
        health_check_interval: Duration::from_secs(5),
        max_consecutive_health_check_failures: 3,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            multiplier: 2.0,
        },
        log_file: None,
    };

    match generate_minimal_config(&config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("errore: {error}");
            ExitCode::FAILURE
        }
    }
}
