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
//! `YggHotDesk` aggiornano lo specchio di AstDB in MongoDB, le risposte di
//! `ygg-astdb` tornano al client di AstDB, e a ogni connessione ad ARI lo
//! specchio si riallinea da AstDB. Dopo le postazioni una diramazione
//! ([`crate::events::pipeline::fan_out`]) manda ogni evento prima al registro
//! chiamate e poi agli eventi in tempo reale delle chiamate
//! ([`crate::events::pipeline::run_call_events`], in un task a sé: un loro
//! guasto non tocca il registro) e allo stato degli interni
//! ([`crate::events::pipeline::run_extension_states`], anch'esso in un task
//! a sé, con gli endpoint letti da ARI e il `watch` delle chiamate attive)
//! e alla presenza ([`crate::services::presence::run_presence_events`]: gli
//! `YggDnd` del dialplan aggiornano la copia del non disturbare, e a ogni
//! connessione ad ARI la presenza si riallinea da AstDB).
//! La diramazione non ascolta lo spegnimento: si ferma quando le postazioni
//! escono, dopo aver inoltrato gli ultimi eventi. Con lo stesso token girano
//! l'allineamento di follow-me e operatori fra AstDB e MongoDB
//! ([`crate::services::queue_agents::run_state_sync`]) e l'applicazione ARI
//! che registra gli audio dal telefono ([`crate::sound_recorder`]), con
//! accanto quella dei servizi di chiamata ([`crate::call_services`]:
//! parcheggio e riconciliazione dopo ogni riconnessione) e quella delle
//! chiamate degli interni in Stasis ([`crate::calls`], `yggdrasil-calls`).
//! Con lo stesso token girano gli avvisi email dei messaggi vocali
//! ([`crate::voicemail::notify::run_voicemail_notifier`]): osservano lo spool
//! sotto la cartella dati di Asterisk e non fermano mai il servizio (MongoDB
//! o SMTP giù sono solo log).
//! Ogni ora la pulizia delle registrazioni scadute
//! ([`crate::recordings::run_recording_purge`]) cancella file e metadati,
//! più i file non raccolti rimasti negli spool di Asterisk; anche lei non
//! ferma mai il servizio.
//! Con lo stesso token gira anche il canale
//! locale della TUI ([`crate::tui_channel`]), che non ferma mai il servizio:
//! se non può creare il socket lo segnala nel log e il resto continua. Vedi
//! `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-wiring-design.md` e
//! `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.

use crate::config::Config;
use crate::run_with_plain_tls;
use axum::Router;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use yggdrasil_asterisk_supervisor::SupervisorConfig;

/// Task avviato con `tokio::spawn` e interrotto se chi lo aspetta viene
/// lasciato (per esempio quando un altro ramo del `try_join!` fallisce).
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl AbortOnDrop {
    async fn join(mut self) -> Result<(), tokio::task::JoinError> {
        (&mut self.0).await
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Nome dell'applicazione Stasis con cui il client degli eventi si iscrive.
const ARI_APP: &str = "yggdrasil";

// Un parametro per sottosistema/canale, come per le funzioni di dominio di
// `yggdrasil-telephony`: raggrupparli in una struct non aggiunge chiarezza.
#[allow(clippy::too_many_arguments)]
pub async fn run_with_asterisk(
    http_config: Config,
    app: Router,
    plain_app: Router,
    asterisk_config: SupervisorConfig,
    asterisk_binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    asterisk_reload: std::sync::Arc<tokio::sync::Notify>,
    asterisk_status: tokio::sync::watch::Sender<yggdrasil_asterisk_supervisor::AsteriskStatus>,
    active_calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
    asterisk_control: tokio::sync::watch::Receiver<yggdrasil_asterisk_supervisor::AsteriskDesired>,
    mongo: std::sync::Arc<yggdrasil_db::MongoContext>,
    local_channel: Option<crate::tui_channel::LocalChannel>,
    hotdesk: crate::services::astdb::HotDesk,
    services: crate::call_services::ServicesShared,
    https_tls: Option<axum_server::tls_rustls::RustlsConfig>,
    vault: yggdrasil_vault::Vault,
    scripts: crate::scripts::ScriptsShared,
) -> Result<(), String> {
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    tokio::spawn(async move {
        shutdown.await;
        cancel_for_task.cancel();
    });

    let http_cancel = cancel.clone();
    let http_fut = async move {
        run_with_plain_tls(http_config, app, plain_app, https_tls, async move {
            http_cancel.cancelled().await
        })
        .await
        .map_err(|error| format!("errore server HTTP: {error}"))
    };

    // Credenziali e porta ARI di `platform_config`, le stesse del supervisor
    // (che scrive `ari.conf` e `http.conf`); copiate prima che
    // `asterisk_config` venga mosso. Non finiscono nei log. Un solo client
    // (e un solo pool di connessioni HTTP) e un solo indirizzo degli eventi,
    // clonati per ogni consumatore.
    let ari_client = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{}/ari", asterisk_config.ari_port),
        asterisk_config.ari_username.clone(),
        asterisk_config.ari_password.clone(),
    );
    let events_url = format!("ws://127.0.0.1:{}/ari/events", asterisk_config.ari_port);
    // Gli eventi ARI passano prima dalle postazioni condivise (specchio di
    // AstDB, riallineamento a ogni connessione) e poi, invariati, alla
    // diramazione: prima al registro chiamate, poi agli eventi in tempo
    // reale. Le uscite della diramazione portano `Arc<CallEvent>`: un evento
    // non si copia per ciascuna.
    let (call_events_tx, hotdesk_rx) = tokio::sync::mpsc::unbounded_channel();
    let (fan_tx, fan_rx) = tokio::sync::mpsc::unbounded_channel();
    let (cdr_tx, call_events_rx) =
        tokio::sync::mpsc::unbounded_channel::<std::sync::Arc<yggdrasil_ari::CallEvent>>();
    let (live_calls_tx, live_calls_rx) = tokio::sync::mpsc::unbounded_channel();
    let (extensions_tx, extensions_rx) = tokio::sync::mpsc::unbounded_channel();
    let (presence_tx, presence_rx) = tokio::sync::mpsc::unbounded_channel();
    let extensions_calls = active_calls.subscribe();
    let extensions_client = ari_client.clone();
    let events_cancel = cancel.clone();
    let events_client = ari_client.clone();
    let events_fut_url = events_url.clone();
    let events_fut = async move {
        yggdrasil_ari::run_events(
            events_client,
            events_fut_url,
            ARI_APP.to_string(),
            active_calls,
            Some(call_events_tx),
            async move { events_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    let sync_cancel = cancel.clone();
    let sync_mongo = mongo.clone();
    let sync_hotdesk = hotdesk.clone();
    let state_sync_fut = async move {
        crate::services::queue_agents::run_state_sync(sync_mongo, sync_hotdesk, async move {
            sync_cancel.cancelled().await
        })
        .await;
        Ok::<(), String>(())
    };

    let recorder_cancel = cancel.clone();
    let recorder_client = ari_client.clone();
    let recorder_url = events_url.clone();
    let recorder_context = crate::sound_recorder::RecorderContext {
        mongo: mongo.clone(),
        config_dir: asterisk_config.config_dir.clone(),
        data_dir: asterisk_config.data_dir.clone(),
        reload: asterisk_reload.clone(),
    };
    let recorder_fut = async move {
        crate::sound_recorder::run_recorder(
            recorder_client,
            recorder_url,
            recorder_context,
            async move { recorder_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    let services_cancel = cancel.clone();
    let services_client = ari_client.clone();
    let services_url = events_url.clone();
    // Stesso registro delle sale e stesso collegamento dello stato HTTP: i
    // comandi del pannello agiscono sulle sale vive.
    let services_context =
        crate::call_services::ServicesContext::with_shared(mongo.clone(), &services)
            .with_data_dir(&asterisk_config.data_dir);
    let services_fut = async move {
        crate::call_services::run_call_services(
            services_client,
            services_url,
            services_context,
            async move { services_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    // Attuatori in Stasis (ADR-0007), accanto ai servizi: stessa politica di
    // rete dei webhook (reti aperte comprese) e lo stesso portafoglio.
    let flows_cancel = cancel.clone();
    let flows_client = ari_client.clone();
    let flows_url = events_url.clone();
    let flows_context =
        crate::flows::FlowsContext::new(mongo.clone(), services.webhooks().clone(), vault)
            .with_data_dir(&asterisk_config.data_dir)
            .with_scripts(scripts);
    let flows_fut = async move {
        crate::flows::run_flows(flows_client, flows_url, flows_context, async move {
            flows_cancel.cancelled().await
        })
        .await;
        Ok::<(), String>(())
    };

    // Chiamate degli interni in Stasis (ADR-0005), accanto ai servizi: stesso
    // modello di riconnessione e registro delle chiamate di `services`.
    let calls_cancel = cancel.clone();
    let calls_client = ari_client;
    let calls_url = events_url;
    let calls_mongo = mongo.clone();
    let calls_registry = services.calls().clone();
    let calls_astdb = hotdesk.backend.clone();
    // Coda dei comandi sulle chiamate (click-to-call, attesa,
    // trasferimenti): la v1 la trova in `ServicesShared::call_control`.
    let (control_tx, control_rx) = tokio::sync::mpsc::unbounded_channel();
    services.attach_call_control(Some(crate::calls::CallControlLink::new(control_tx)));
    let calls_fut = async move {
        crate::calls::run_calls_app(
            calls_client,
            calls_url,
            calls_mongo,
            calls_registry,
            calls_astdb,
            control_rx,
            ARI_APP.to_string(),
            async move { calls_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    // Presenza: gli `YggDnd` del dialplan (anche le risposte già consegnate
    // al client di AstDB) aggiornano la copia in MongoDB, e a ogni
    // connessione ad ARI la presenza si riallinea da AstDB.
    let presence_cancel = cancel.clone();
    let presence_task = crate::services::presence::run_presence_events(
        mongo.clone(),
        hotdesk.clone(),
        services.events().clone(),
        presence_rx,
        async move { presence_cancel.cancelled().await },
    );
    let presence_fut = async move {
        if AbortOnDrop(tokio::spawn(presence_task))
            .join()
            .await
            .is_err()
        {
            tracing::error!("presenza: errore interno, eventi fermati");
        }
        Ok::<(), String>(())
    };

    let hotdesk_cancel = cancel.clone();
    let hotdesk_mongo = mongo.clone();
    let hotdesk_fut = async move {
        crate::services::hotdesk::run_hotdesk_events(
            hotdesk_mongo,
            hotdesk,
            hotdesk_rx,
            fan_tx,
            async move { hotdesk_cancel.cancelled().await },
        )
        .await;
        Ok::<(), String>(())
    };

    // Finisce quando le postazioni chiudono `fan_tx`, dopo gli ultimi
    // eventi: il registro chiamate li riceve tutti.
    let fan_fut = async move {
        crate::events::pipeline::fan_out(
            fan_rx,
            vec![cdr_tx, live_calls_tx, extensions_tx, presence_tx],
        )
        .await;
        Ok::<(), String>(())
    };

    // Eventi delle chiamate in un task a sé: un loro panico non ferma il
    // servizio né il registro chiamate.
    let live_calls_cancel = cancel.clone();
    let live_calls_task = crate::events::pipeline::run_call_events(
        mongo.clone(),
        services.events().clone(),
        live_calls_rx,
        async move { live_calls_cancel.cancelled().await },
    );
    let live_calls_fut = async move {
        if AbortOnDrop(tokio::spawn(live_calls_task))
            .join()
            .await
            .is_err()
        {
            tracing::error!("eventi delle chiamate: errore interno, eventi fermati");
        }
        Ok::<(), String>(())
    };

    // Stato degli interni, anch'esso in un task a sé.
    let extensions_cancel = cancel.clone();
    let extensions_task = crate::events::pipeline::run_extension_states(
        mongo.clone(),
        services.events().clone(),
        std::sync::Arc::new(extensions_client),
        extensions_calls,
        extensions_rx,
        async move { extensions_cancel.cancelled().await },
    );
    let extensions_fut = async move {
        if AbortOnDrop(tokio::spawn(extensions_task))
            .join()
            .await
            .is_err()
        {
            tracing::error!("stato degli interni: errore interno, eventi fermati");
        }
        Ok::<(), String>(())
    };

    let notifier_cancel = cancel.clone();
    let notifier_mongo = mongo.clone();
    let notifier_spool =
        yggdrasil_asterisk_supervisor::voicemail_spool_dir(&asterisk_config.data_dir);
    let notifier_fut = async move {
        crate::voicemail::notify::run_voicemail_notifier(
            notifier_mongo,
            notifier_spool,
            crate::voicemail::notify::NotifierConfig::default(),
            notifier_cancel,
        )
        .await;
        Ok::<(), String>(())
    };

    let cdr_cancel = cancel.clone();
    let recording_paths =
        crate::recordings::RecordingPaths::from_data_dir(&asterisk_config.data_dir);
    let purge_cancel = cancel.clone();
    let purge_mongo = mongo.clone();
    let purge_paths = recording_paths.clone();
    let purge_fut = async move {
        crate::recordings::run_recording_purge(purge_mongo, purge_paths, async move {
            purge_cancel.cancelled().await
        })
        .await;
        Ok::<(), String>(())
    };
    let cdr_fut = async move {
        crate::cdr::writer::run_cdr_with_recordings(
            mongo,
            call_events_rx,
            Some(recording_paths),
            async move { cdr_cancel.cancelled().await },
        )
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
        fan_fut,
        cdr_fut,
        live_calls_fut,
        extensions_fut,
        presence_fut,
        tui_fut,
        state_sync_fut,
        recorder_fut,
        services_fut,
        flows_fut,
        calls_fut,
        notifier_fut,
        purge_fut
    )?;
    Ok(())
}
