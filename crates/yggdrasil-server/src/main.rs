use axum::{Router, routing::get};
use std::path::PathBuf;
use yggdrasil_server::{load_config, run};

fn config_path_from_args() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config"
            && let Some(path) = args.next()
        {
            return PathBuf::from(path);
        }
    }
    PathBuf::from("/etc/yggdrasil/config.toml")
}

fn placeholder_app() -> Router {
    // Nessuna rotta applicativa reale: il routing per-tenant e l'integrazione
    // con yggdrasil-acl/yggdrasil-db arrivano in un pezzo successivo (vedi
    // docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md,
    // sezione "Fuori scope").
    Router::new().route("/healthz", get(|| async { "ok" }))
}

#[tokio::main]
async fn main() {
    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "errore di configurazione ({}): {error}",
                config_path.display()
            );
            std::process::exit(1);
        }
    };

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run(config, placeholder_app(), shutdown).await {
        eprintln!("errore del server: {error}");
        std::process::exit(1);
    }
}
