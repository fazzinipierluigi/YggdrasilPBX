use crate::config::{Config, Mode, ServerConfigError};
use crate::proxy::client_addr_layer;
use crate::redirect::redirect_router;
use crate::tls::load_tls_config;
use axum::Router;
use axum::middleware;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub async fn run(
    config: Config,
    app: Router,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), ServerConfigError> {
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    tokio::spawn(async move {
        shutdown.await;
        cancel_for_task.cancel();
    });

    // Gli header `X-Forwarded-*` valgono solo dietro un proxy fidato; negli
    // altri modi l'elenco è vuoto e `ClientAddr` è sempre il peer TCP.
    let trusted = Arc::new(match config.mode {
        Mode::BehindProxy => config.trusted_proxies.clone(),
        Mode::DirectHttp | Mode::DirectTls { .. } => Vec::new(),
    });
    let app = app.layer(middleware::from_fn_with_state(trusted, client_addr_layer));

    match config.mode {
        Mode::DirectHttp | Mode::BehindProxy => {
            run_plain(config.bind_addr, config.http_port, app, cancel).await
        }
        Mode::DirectTls {
            https_port,
            cert_path,
            key_path,
        } => {
            run_direct_tls(
                config.bind_addr,
                config.http_port,
                https_port,
                &cert_path,
                &key_path,
                app,
                cancel,
            )
            .await
        }
    }
}

async fn run_plain(
    bind_addr: IpAddr,
    port: u16,
    app: Router,
    cancel: CancellationToken,
) -> Result<(), ServerConfigError> {
    let addr = SocketAddr::new(bind_addr, port);
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|source| ServerConfigError::Bind { addr, source })?;

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move { cancel.cancelled().await })
    .await
    .map_err(|source| ServerConfigError::Bind { addr, source })
}

async fn run_direct_tls(
    bind_addr: IpAddr,
    http_port: u16,
    https_port: u16,
    cert_path: &Path,
    key_path: &Path,
    app: Router,
    cancel: CancellationToken,
) -> Result<(), ServerConfigError> {
    let tls_config = load_tls_config(cert_path, key_path).await?;

    let handle = axum_server::Handle::new();
    let handle_for_task = handle.clone();
    let cancel_for_handle = cancel.clone();
    tokio::spawn(async move {
        cancel_for_handle.cancelled().await;
        handle_for_task.graceful_shutdown(Some(Duration::from_secs(10)));
    });

    let https_addr = SocketAddr::new(bind_addr, https_port);
    let http_addr = SocketAddr::new(bind_addr, http_port);

    let https_fut = async {
        axum_server::bind_rustls(https_addr, tls_config)
            .handle(handle)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .map_err(|source| ServerConfigError::Bind {
                addr: https_addr,
                source,
            })
    };

    let http_fut = async {
        let listener =
            TcpListener::bind(http_addr)
                .await
                .map_err(|source| ServerConfigError::Bind {
                    addr: http_addr,
                    source,
                })?;
        axum::serve(listener, redirect_router().into_make_service())
            .with_graceful_shutdown(async move { cancel.cancelled().await })
            .await
            .map_err(|source| ServerConfigError::Bind {
                addr: http_addr,
                source,
            })
    };

    let (https_result, http_result) = tokio::try_join!(https_fut, http_fut)?;
    let _ = (https_result, http_result);
    Ok(())
}
