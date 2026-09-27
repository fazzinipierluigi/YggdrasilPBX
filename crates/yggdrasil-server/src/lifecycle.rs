//! Orchestrazione condivisa server HTTP/TLS + supervisore Asterisk: avvia
//! entrambi i sottosistemi sotto un unico `CancellationToken` tramite
//! `tokio::try_join!`, così che il fallimento fatale di uno fermi anche
//! l'altro. Vedi
//! `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-wiring-design.md`.

use crate::config::Config;
use crate::run;
use axum::Router;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use yggdrasil_asterisk_supervisor::SupervisorConfig;

pub async fn run_with_asterisk(
    http_config: Config,
    app: Router,
    asterisk_config: SupervisorConfig,
    asterisk_binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    asterisk_reload: std::sync::Arc<tokio::sync::Notify>,
) -> Result<(), String> {
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    tokio::spawn(async move {
        shutdown.await;
        cancel_for_task.cancel();
    });

    let http_cancel = cancel.clone();
    let http_fut = async move {
        run(
            http_config,
            app,
            async move { http_cancel.cancelled().await },
        )
        .await
        .map_err(|error| format!("errore server HTTP: {error}"))
    };

    let asterisk_cancel = cancel.clone();
    let asterisk_fut = async move {
        // `supervisor::run` non genera più la configurazione internamente:
        // è responsabilità del chiamante farlo prima di invocarla (vedi
        // Task 9 del piano per la generazione completa bootstrap +
        // telefonia; qui ripristiniamo solo il comportamento precedente
        // generando la configurazione minima bootstrap).
        yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).map_err(
            |error| format!("errore nella generazione della configurazione Asterisk: {error}"),
        )?;
        yggdrasil_asterisk_supervisor::run(
            asterisk_config,
            asterisk_binary_override,
            async move { asterisk_cancel.cancelled().await },
            asterisk_reload,
        )
        .await
        .map_err(|error| format!("errore supervisore Asterisk: {error}"))
    };

    tokio::try_join!(http_fut, asterisk_fut)?;
    Ok(())
}
