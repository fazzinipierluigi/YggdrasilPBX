//! Orchestrazione condivisa server HTTP/TLS + supervisore Asterisk: avvia
//! entrambi i sottosistemi sotto un unico `CancellationToken` tramite
//! `tokio::try_join!`, così che il fallimento fatale di uno fermi anche
//! l'altro. Accanto a loro, con lo stesso token, gira il client degli eventi
//! ARI ([`yggdrasil_ari::run_events`]) che pubblica le chiamate attive: non
//! fallisce mai (i suoi errori sono solo log e riconnessioni con backoff),
//! quindi non ferma il servizio. Gli stessi eventi, su un canale senza limite,
//! vanno al registro chiamate ([`crate::cdr::writer::run_cdr`]), che
//! ricostruisce le chiamate concluse e le salva; neanche lui fallisce mai.
//! Prima del registro gli eventi passano dalle postazioni condivise
//! ([`crate::services::hotdesk::run_hotdesk_events`]): gli eventi
//! `YggHotDesk` aggiornano lo specchio di AstDB in MongoDB, e a ogni
//! connessione ad ARI lo specchio si riallinea da AstDB via AMI.
//! Con lo stesso token gira anche il canale
//! locale della TUI ([`crate::tui_channel`]), che non ferma mai il servizio:
//! se non può creare il socket lo segnala nel log e il resto continua. Vedi
//! `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-wiring-design.md` e
//! `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.

use crate::config::Config;
use crate::run;
use axum::Router;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use yggdrasil_asterisk_supervisor::SupervisorConfig;

/// Nome dell'applicazione Stasis con cui il client degli eventi si iscrive.
const ARI_APP: &str = "yggdrasil";

/// Client AMI con porta e credenziali di `platform_config`, le stesse che il
/// supervisore scrive in `manager.conf`. Non finiscono nei log.
pub fn ami_client(config: &SupervisorConfig) -> yggdrasil_ami::AmiClient {
    yggdrasil_ami::AmiClient::new(
        format!("127.0.0.1:{}", config.ami_port),
        config.ami_username.clone(),
        config.ami_password.clone(),
    )
}

// Un parametro per sottosistema/canale, come per le funzioni di dominio di
// `yggdrasil-telephony`: raggrupparli in una struct non aggiunge chiarezza.
#[allow(clippy::too_many_arguments)]
pub async fn run_with_asterisk(
    http_config: Config,
    app: Router,
    asterisk_config: SupervisorConfig,
    asterisk_binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    asterisk_reload: std::sync::Arc<tokio::sync::Notify>,
    asterisk_status: tokio::sync::watch::Sender<yggdrasil_asterisk_supervisor::AsteriskStatus>,
    active_calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
    asterisk_control: tokio::sync::watch::Receiver<yggdrasil_asterisk_supervisor::AsteriskDesired>,
    mongo: std::sync::Arc<yggdrasil_db::MongoContext>,
    local_channel: Option<crate::tui_channel::LocalChannel>,
    hotdesk_lock: crate::services::hotdesk::HotDeskLock,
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

    // Credenziali e porta ARI di `platform_config`, le stesse del supervisor
    // (che scrive `ari.conf` e `http.conf`); copiate prima che
    // `asterisk_config` venga mosso. Non finiscono nei log.
    let ari_client = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{}/ari", asterisk_config.ari_port),
        asterisk_config.ari_username.clone(),
        asterisk_config.ari_password.clone(),
    );
    let events_url = format!("ws://127.0.0.1:{}/ari/events", asterisk_config.ari_port);
    let ami = ami_client(&asterisk_config);
    // Gli eventi ARI passano prima dalle postazioni condivise (specchio di
    // AstDB, riallineamento a ogni connessione) e poi, invariati, al
    // registro chiamate.
    let (call_events_tx, hotdesk_rx) = tokio::sync::mpsc::unbounded_channel();
    let (cdr_tx, call_events_rx) = tokio::sync::mpsc::unbounded_channel();
    let events_cancel = cancel.clone();
    let events_fut = async move {
        yggdrasil_ari::run_events(
            ari_client,
            events_url,
            ARI_APP.to_string(),
            active_calls,
            Some(call_events_tx),
            async move { events_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    let hotdesk_cancel = cancel.clone();
    let hotdesk_mongo = mongo.clone();
    let hotdesk_fut = async move {
        crate::services::hotdesk::run_hotdesk_events(
            hotdesk_mongo,
            Some(ami),
            hotdesk_lock,
            hotdesk_rx,
            cdr_tx,
            async move { hotdesk_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    let cdr_cancel = cancel.clone();
    let cdr_fut = async move {
        crate::cdr::writer::run_cdr(mongo, call_events_rx, async move {
            cdr_cancel.cancelled().await
        })
        .await;
        Ok::<(), String>(())
    };

    let asterisk_cancel = cancel.clone();
    let asterisk_fut = async move {
        yggdrasil_asterisk_supervisor::run(
            asterisk_config,
            asterisk_binary_override,
            async move { asterisk_cancel.cancelled().await },
            asterisk_reload,
            asterisk_status,
            asterisk_control,
        )
        .await
        .map_err(|error| format!("errore supervisore Asterisk: {error}"))
    };

    let tui_cancel = cancel.clone();
    let tui_fut = async move {
        if let Some(channel) = local_channel {
            crate::tui_channel::serve_local_channel(
                channel.path,
                channel.state,
                yggdrasil_tui::ServiceMode::Normal,
                channel.logs,
                async move { tui_cancel.cancelled().await },
            )
            .await;
        }
        Ok::<(), String>(())
    };

    tokio::try_join!(
        http_fut,
        asterisk_fut,
        events_fut,
        hotdesk_fut,
        cdr_fut,
        tui_fut
    )?;
    Ok(())
}
