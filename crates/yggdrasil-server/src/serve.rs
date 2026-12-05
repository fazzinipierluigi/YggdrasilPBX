use crate::config::{Config, Mode, ServerConfigError};
use crate::proxy::{ClientInfoConfig, client_addr_layer};
use crate::redirect::plain_listener_fallback;
use crate::tls::load_tls_config;
use axum::Router;
use axum::middleware;
use axum_server::tls_rustls::RustlsConfig;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::security::Cidr;

/// Come [`run_with_plain`] senza rotte sul listener HTTP di `direct_tls`.
pub async fn run(
    config: Config,
    app: Router,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), ServerConfigError> {
    run_with_plain(config, app, Router::new(), shutdown).await
}

/// Avvia i listener della modalità configurata.
///
/// `plain_app` vale solo in `direct_tls`: sono le rotte servite anche sul
/// listener HTTP (per esempio `/_prov/`), con `ClientAddr` e schema `Http`;
/// il resto riceve il 301 verso HTTPS. In `direct_http` e `behind_proxy` c'è
/// un solo listener e `app` contiene già tutte le rotte, quindi `plain_app`
/// non si usa.
pub async fn run_with_plain(
    config: Config,
    app: Router,
    plain_app: Router,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), ServerConfigError> {
    run_with_plain_tls(config, app, plain_app, None, shutdown).await
}

/// Come [`run_with_plain`], con il `RustlsConfig` del listener HTTPS di
/// `direct_tls` già caricato: è lo stesso oggetto tenuto in
/// `SipTlsShared::https`, così il controllo del certificato lo ricarica
/// (`reload_from_pem_file`) e le connessioni nuove vedono la coppia nuova.
/// Con `None` lo carica dai percorsi di `config`.
pub async fn run_with_plain_tls(
    config: Config,
    app: Router,
    plain_app: Router,
    https: Option<RustlsConfig>,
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
    let trusted_proxies = match config.mode {
        Mode::BehindProxy => config.trusted_proxies.clone(),
        Mode::DirectHttp | Mode::DirectTls { .. } => Vec::new(),
    };

    match config.mode {
        Mode::DirectHttp | Mode::BehindProxy => {
            let app = with_client_info(app, trusted_proxies, false);
            run_plain(config.bind_addr, config.http_port, app, cancel).await
        }
        Mode::DirectTls {
            https_port,
            cert_path,
            key_path,
        } => {
            // Il listener HTTPS cifra da sé: schema `Https`. Il listener HTTP
            // serve `plain_app` con schema `Http`, rifiuta con 403 ogni altro
            // `/_prov` (niente token in un `Location`) e reindirizza il resto.
            let app = with_client_info(app, Vec::new(), true);
            let plain_app = with_client_info(
                plain_app.fallback(plain_listener_fallback),
                Vec::new(),
                false,
            );
            let tls_config = match https {
                Some(tls_config) => tls_config,
                None => load_tls_config(&cert_path, &key_path).await?,
            };
            run_direct_tls(
                config.bind_addr,
                config.http_port,
                https_port,
                tls_config,
                app,
                plain_app,
                cancel,
            )
            .await
        }
    }
}

fn with_client_info(app: Router, trusted_proxies: Vec<Cidr>, tls_listener: bool) -> Router {
    let config = Arc::new(ClientInfoConfig {
        trusted_proxies,
        tls_listener,
    });
    app.layer(middleware::from_fn_with_state(config, client_addr_layer))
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

// Indirizzi, porte, certificato e i due router dei due listener: una struct
// solo per raggrupparli non aggiunge chiarezza.
async fn run_direct_tls(
    bind_addr: IpAddr,
    http_port: u16,
    https_port: u16,
    tls_config: RustlsConfig,
    app: Router,
    plain_app: Router,
    cancel: CancellationToken,
) -> Result<(), ServerConfigError> {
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
        axum::serve(
            listener,
            plain_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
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
