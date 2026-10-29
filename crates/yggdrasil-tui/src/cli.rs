//! Punto d'ingresso di `yggdrasil tui`.

use std::path::PathBuf;
use std::process::ExitCode;

use crate::offline::{run_logs, run_raw};
use crate::protocol::{LogKind, LogPaths};

/// Modalità richiesta dalla riga di comando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliMode {
    Interactive,
    Raw,
    Logs { kind: LogKind, lines: usize },
}

#[derive(Debug, Clone)]
pub struct TuiOptions {
    pub socket: PathBuf,
    pub logs: LogPaths,
    /// Log di OpenRC esistenti (`openrc.out.log`, `openrc.err.log`).
    pub openrc_logs: Vec<PathBuf>,
}

pub async fn run(options: TuiOptions, mode: CliMode) -> ExitCode {
    match mode {
        CliMode::Logs { kind, lines } => run_logs(
            &options.logs,
            kind,
            lines,
            &mut std::io::stdout().lock(),
            &mut std::io::stderr().lock(),
        ),
        CliMode::Raw => {
            run_raw(
                &options.socket,
                tokio::io::stdin(),
                &mut tokio::io::stdout(),
                &mut std::io::stderr().lock(),
            )
            .await
        }
        CliMode::Interactive => {
            // Le schermate arrivano con il task 5.
            eprintln!("Interfaccia interattiva non ancora disponibile");
            ExitCode::from(1)
        }
    }
}
