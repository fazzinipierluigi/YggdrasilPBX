use axum::Router;
use std::path::PathBuf;
use std::process::ExitCode;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use yggdrasil_asterisk_supervisor::load_config as load_asterisk_config;
use yggdrasil_server::{load_config, run_with_asterisk};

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

/// Righe di log mostrate da `--logs` quando manca `--lines`.
const DEFAULT_LOG_LINES: usize = 50;

/// Argomenti di `yggdrasil tui` (dopo la parola `tui`).
fn parse_tui_args(args: &[String]) -> Result<(PathBuf, yggdrasil_tui::CliMode), String> {
    use yggdrasil_tui::{CliMode, LogKind};
    let mut config = PathBuf::from("/etc/yggdrasil/config.toml");
    let mut raw = false;
    let mut kind: Option<LogKind> = None;
    let mut lines: Option<usize> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" => {
                config = PathBuf::from(iter.next().ok_or("--config richiede un percorso")?);
            }
            "--raw" => raw = true,
            "--logs" => {
                kind = Some(match iter.next().map(String::as_str) {
                    Some("yggdrasil") => LogKind::Yggdrasil,
                    Some("asterisk") => LogKind::Asterisk,
                    _ => return Err("--logs richiede yggdrasil oppure asterisk".to_string()),
                });
            }
            "--lines" => {
                let value = iter.next().ok_or("--lines richiede un numero")?;
                lines = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("--lines richiede un numero intero maggiore di zero")?,
                );
            }
            other => return Err(format!("argomento sconosciuto: {other}")),
        }
    }
    let mode = match (raw, kind, lines) {
        (true, Some(_), _) => return Err("--raw e --logs non si combinano".to_string()),
        (true, None, Some(_)) | (false, None, Some(_)) => {
            return Err("--lines si usa solo con --logs".to_string());
        }
        (true, None, None) => CliMode::Raw,
        (false, Some(kind), lines) => CliMode::Logs {
            kind,
            lines: lines.unwrap_or(DEFAULT_LOG_LINES),
        },
        (false, None, None) => CliMode::Interactive,
    };
    Ok((config, mode))
}

/// Codice d'uscita e messaggio di `yggdrasil tui` quando `config.toml` non si
/// legge. Senza permesso (`/etc/yggdrasil` è `0750 root:yggdrasil`) vale come
/// il socket non accessibile: codice 3 e invito a usare `sudo`.
fn tui_config_failure(
    path: &std::path::Path,
    error: &yggdrasil_server::ServerConfigError,
    sudo_command: &str,
) -> (u8, String) {
    if let yggdrasil_server::ServerConfigError::Io { source, .. } = error
        && source.kind() == std::io::ErrorKind::PermissionDenied
    {
        return (3, yggdrasil_tui::denied_text(sudo_command));
    }
    (
        1,
        format!("Errore di configurazione ({}): {error}", path.display()),
    )
}

/// `yggdrasil tui`: legge solo `config.toml`, non apre log né database.
async fn tui_main(args: &[String]) -> ExitCode {
    let (config_path, mode) = match parse_tui_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            eprintln!(
                "Uso: yggdrasil tui [--config PERCORSO] [--raw | --logs yggdrasil|asterisk [--lines N]]"
            );
            return ExitCode::from(64);
        }
    };
    // Il comando da suggerire con sudo: quello lanciato, argv[0] compreso
    // (il binario installato non è nel PATH).
    let argv: Vec<String> = std::env::args().collect();
    let sudo_command = yggdrasil_tui::sudo_command(&argv);
    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            let (code, message) = tui_config_failure(&config_path, &error, &sudo_command);
            eprintln!("{message}");
            return ExitCode::from(code);
        }
    };
    let openrc_logs = ["openrc.out.log", "openrc.err.log"]
        .iter()
        .map(|name| PathBuf::from("/var/log/yggdrasil").join(name))
        .filter(|path| path.exists())
        .collect();
    let options = yggdrasil_tui::TuiOptions {
        socket: config.tui_socket.clone(),
        logs: yggdrasil_tui::LogPaths {
            yggdrasil: config.logging.path.clone(),
            asterisk: yggdrasil_server::asterisk_log_path(&config.logging),
        },
        openrc_logs,
        sudo_command,
    };
    yggdrasil_tui::run(options, mode).await
}

/// Argomenti di `yggdrasil check-security` (dopo la parola `check-security`).
fn parse_check_security_args(args: &[String]) -> Result<PathBuf, String> {
    let mut config = PathBuf::from("/etc/yggdrasil/config.toml");
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" => {
                config = PathBuf::from(iter.next().ok_or("--config richiede un percorso")?);
            }
            other => return Err(format!("argomento sconosciuto: {other}")),
        }
    }
    Ok(config)
}

/// Quanto aspettare MongoDB prima di dichiararlo irraggiungibile.
const CHECK_MONGO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// `yggdrasil check-security`: stampa i controlli dell'hardening. Codice
/// d'uscita 0 senza errori, 1 con almeno un errore, 2 se la configurazione
/// non si legge o MongoDB non risponde, 64 per argomenti errati.
async fn check_security_main(args: &[String]) -> ExitCode {
    use yggdrasil_server::security::check;
    let config_path = match parse_check_security_args(args) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("{message}");
            eprintln!("Uso: yggdrasil check-security [--config PERCORSO]");
            return ExitCode::from(64);
        }
    };
    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "Errore di configurazione ({}): {error}",
                config_path.display()
            );
            return ExitCode::from(2);
        }
    };
    check::set_config_path(config_path.clone());
    let uri = check::mongodb_uri(std::env::var("MONGODB_URI").ok(), &config_path);
    let mongo = match yggdrasil_db::MongoContext::connect(&uri).await {
        Ok(mongo) => mongo,
        Err(error) => {
            eprintln!(
                "MongoDB non raggiungibile ({}): {error}",
                redact_mongo_uri(&uri)
            );
            return ExitCode::from(2);
        }
    };
    if let Err(error) = mongo.ping(CHECK_MONGO_TIMEOUT).await {
        eprintln!(
            "MongoDB non raggiungibile ({}): {error}",
            redact_mongo_uri(&uri)
        );
        return ExitCode::from(2);
    }
    let input = check::gather_cli(&config, &mongo).await;
    let results = check::run_checks(&input);
    print!("{}", check::render_report(&results));
    ExitCode::from(check::exit_code(&results))
}

fn placeholder_app(state: yggdrasil_server::AppState) -> Router {
    let tenant_public = Router::new()
        .route(
            "/login",
            axum::routing::post(yggdrasil_server::login::tenant_login),
        )
        .route(
            "/logout",
            axum::routing::post(yggdrasil_server::login::tenant_logout),
        );
    let tenant_routes = yggdrasil_server::mount_with_tenant_prefix(tenant_public).layer(
        axum::middleware::from_fn_with_state(state.clone(), yggdrasil_server::resolve_tenant),
    );

    let platform_routes = Router::new()
        .route(
            "/platform/login",
            axum::routing::post(yggdrasil_server::platform_auth::platform_login),
        )
        .route(
            "/platform/logout",
            axum::routing::post(yggdrasil_server::platform_auth::platform_logout),
        );

    // `extensions::router`/`trunks::router`/`queues::router`/`call_routes::router`/
    // `active_calls::router` chiamano
    // ciascuno `.with_state(state)` internamente e ritornano quindi
    // `Router<()>` già risolto. `tenant_routes`/`platform_routes` sono
    // invece ancora `Router<AppState>` a questo punto: per poterli
    // mergere con i router di dominio bisogna prima risolvere anche loro
    // in `Router<()>` con un `.with_state()` intermedio, poi mergere tutti
    // i pezzi (ormai omogenei in `Router<()>`) tra loro.
    let tenant_and_platform_routes = Router::new()
        .merge(tenant_routes)
        .merge(platform_routes)
        .with_state(state.clone());

    // `/healthz` è montato alla radice, fuori dal layer `resolve_tenant`:
    // la liveness non deve dipendere da MongoDB né dal tenant di default.
    // Così anche la UI web (asset e pagine renderizzate da Leptos).
    tenant_and_platform_routes
        .merge(yggdrasil_server::health_router())
        .merge(yggdrasil_server::extensions::router(state.clone()))
        .merge(yggdrasil_server::trunks::router(state.clone()))
        .merge(yggdrasil_server::queues::router(state.clone()))
        .merge(yggdrasil_server::call_routes::router(state.clone()))
        .merge(yggdrasil_server::classes::router(state.clone()))
        .merge(yggdrasil_server::schedules::router(state.clone()))
        .merge(yggdrasil_server::settings::router(state.clone()))
        .merge(yggdrasil_server::sounds::router(state.clone()))
        .merge(yggdrasil_server::ivrs::router(state.clone()))
        .merge(yggdrasil_server::ring_groups::router(state.clone()))
        .merge(yggdrasil_server::parking::router(state.clone()))
        .merge(yggdrasil_server::paging::router(state.clone()))
        .merge(yggdrasil_server::voicemail::rest::router(state.clone()))
        .merge(yggdrasil_server::conferences::router(state.clone()))
        .merge(yggdrasil_server::active_calls::router(state.clone()))
        .merge(yggdrasil_server::cdr::rest::router(state.clone()))
        .merge(yggdrasil_server::recordings::rest::router(state.clone()))
        .merge(yggdrasil_server::security::rest::router(state.clone()))
        .merge(yggdrasil_server::backup::rest::router(state.clone()))
        .merge(yggdrasil_server::provisioning::rest::router(state.clone()))
        .merge(yggdrasil_server::sip_tls::rest::router(state.clone()))
        .merge(yggdrasil_server::contacts::rest::router(state.clone()))
        .merge(yggdrasil_server::personal::rest::router(state.clone()))
        // Rotta pubblica dei telefoni: anche lei sotto il firewall.
        .merge(yggdrasil_server::provisioning::router(state.clone()))
        .merge(yggdrasil_server::ui::router(state.clone()))
        // Il firewall sta dentro lo strato di `ClientAddr` (aggiunto da
        // `run`, quindi più esterno): vede l'IP del client e rifiuta prima
        // dell'autenticazione e di qualunque handler.
        .layer(axum::middleware::from_fn_with_state(
            state,
            yggdrasil_server::security::http_firewall,
        ))
}

/// Rimuove eventuali credenziali incorporate in una connection string Mongo
/// (`mongodb://utente:password@host/...`) prima di loggarla — un carattere
/// `@` letterale in utente/password deve essere percent-encoded per essere
/// valido in un URI Mongo, quindi il primo `@` dopo lo schema è sempre il
/// separatore tra credenziali e host, mai parte della password stessa.
fn redact_mongo_uri(uri: &str) -> String {
    let Some(scheme_end) = uri.find("://") else {
        return uri.to_string();
    };
    let after_scheme = scheme_end + 3;
    let Some(at_offset) = uri[after_scheme..].find('@') else {
        return uri.to_string();
    };
    format!(
        "{}***@{}",
        &uri[..after_scheme],
        &uri[after_scheme + at_offset + 1..]
    )
}

/// Log dei comandi `backup` e `restore` su stderr: stdout resta per i
/// risultati (`backup chiave` stampa solo l'identità).
fn init_cli_logging() {
    let (layer, _handle) = yggdrasil_server::logging::build_bootstrap_layer();
    tracing_subscriber::registry().with(layer).init();
}

/// `main` sincrono: il processo figlio `render-template` non deve avviare i
/// thread di tokio né leggere la configurazione (spec §8.2, Task 1 V3); gli
/// altri sottocomandi e il servizio girano nel runtime come prima.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("render-template") {
        return yggdrasil_server::provisioning::render::child_main();
    }
    match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(async_main(args)),
        Err(error) => {
            eprintln!("impossibile avviare il runtime: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn async_main(args: Vec<String>) -> ExitCode {
    if args.first().map(String::as_str) == Some("tui") {
        return tui_main(&args[1..]).await;
    }
    if args.first().map(String::as_str) == Some("check-security") {
        return check_security_main(&args[1..]).await;
    }
    if args.first().map(String::as_str) == Some("backup") {
        init_cli_logging();
        return ExitCode::from(yggdrasil_server::backup::cli::backup_main(&args[1..]).await);
    }
    if args.first().map(String::as_str) == Some("restore") {
        init_cli_logging();
        return ExitCode::from(yggdrasil_server::backup::cli::restore_main(&args[1..]).await);
    }
    service_main().await;
    ExitCode::SUCCESS
}

async fn service_main() {
    let (bootstrap_layer, logging_handle) = yggdrasil_server::logging::build_bootstrap_layer();
    tracing_subscriber::registry().with(bootstrap_layer).init();

    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(
                "errore di configurazione ({}): {error}",
                config_path.display()
            );
            std::process::exit(1);
        }
    };

    let log_writer =
        match yggdrasil_server::logging::ReopenableFileWriter::open(&config.logging.path) {
            Ok(writer) => writer,
            Err(error) => {
                tracing::error!(
                    "errore nell'apertura del file di log ({}): {error}",
                    config.logging.path.display()
                );
                std::process::exit(1);
            }
        };
    // Se questo fallisse (solo se lo stato del layer di bootstrap non
    // esistesse più — non può accadere, il subscriber globale vive per
    // tutta la durata del processo), il layer di bootstrap su stderr resta
    // comunque attivo e funzionante: `tracing::error!` continua a scrivere
    // lì, senza bisogno di un `eprintln!` di fallback.
    if let Err(error) = logging_handle.switch_to_file(log_writer.clone(), config.logging.level) {
        tracing::error!("impossibile attivare il logging su file, si resta su stderr: {error}");
    }
    yggdrasil_server::logging::spawn_sighup_reopen_task(log_writer);

    let mongo_uri =
        std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://localhost:27017/".to_string());
    let mongo = match yggdrasil_db::MongoContext::connect(&mongo_uri).await {
        Ok(mongo) => mongo,
        Err(error) => {
            tracing::error!(
                "errore di connessione MongoDB ({}): {error}",
                redact_mongo_uri(&mongo_uri)
            );
            std::process::exit(1);
        }
    };

    let platform_bootstrapped =
        match yggdrasil_auth::bootstrap::is_platform_bootstrapped(&mongo).await {
            Ok(bootstrapped) => bootstrapped,
            Err(error) => {
                tracing::error!(
                    "errore nella verifica dello stato di bootstrap della piattaforma: {error}"
                );
                std::process::exit(1);
            }
        };

    let session_key = match std::env::var("YGGDRASIL_SESSION_KEY") {
        Ok(value) => {
            use base64::Engine;
            match base64::engine::general_purpose::STANDARD.decode(&value) {
                Ok(bytes) => match axum_extra::extract::cookie::Key::try_from(bytes.as_slice()) {
                    Ok(key) => key,
                    Err(_) => {
                        tracing::error!(
                            "YGGDRASIL_SESSION_KEY non valida: deve decodificare in almeno 64 byte"
                        );
                        std::process::exit(1);
                    }
                },
                Err(error) => {
                    tracing::error!("YGGDRASIL_SESSION_KEY non è base64 valido: {error}");
                    std::process::exit(1);
                }
            }
        }
        Err(_) => {
            tracing::error!("variabile d'ambiente YGGDRASIL_SESSION_KEY mancante");
            std::process::exit(1);
        }
    };

    let shutdown_token = tokio_util::sync::CancellationToken::new();
    let asterisk_reload = std::sync::Arc::new(tokio::sync::Notify::new());

    // Registrazione fail-closed: senza SIGINT/SIGTERM il servizio non potrebbe
    // essere fermato in modo ordinato, quindi si rifiuta di partire.
    let shutdown_signal = match yggdrasil_server::shutdown_signal() {
        Ok(signal) => signal,
        Err(error) => {
            tracing::error!(
                "impossibile registrare i segnali di shutdown (SIGINT/SIGTERM): {error}"
            );
            std::process::exit(1);
        }
    };

    // Canale di stato del supervisore di Asterisk. In setup mode Asterisk non
    // gira: il ricevitore resta allo stato iniziale (`Starting`) e il mittente
    // viene lasciato cadere.
    let (asterisk_status_tx, asterisk_status_rx) = yggdrasil_asterisk_supervisor::status_channel();
    // Comando dell'operatore su Asterisk: in setup mode il ricevitore viene
    // lasciato cadere (nessun supervisore da comandare).
    let (asterisk_control_tx, asterisk_control_rx) =
        yggdrasil_asterisk_supervisor::control_channel();
    // Chiamate attive (eventi ARI): stessa logica, in setup mode restano
    // `Unavailable` perché il mittente viene lasciato cadere.
    let (active_calls_tx, active_calls_rx) =
        tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);

    // File di log mostrati dalla TUI: dal solo `config.toml`.
    let tui_logs = yggdrasil_tui::LogPaths {
        yggdrasil: config.logging.path.clone(),
        asterisk: yggdrasil_server::asterisk_log_path(&config.logging),
    };

    if !platform_bootstrapped {
        // Nessun supervisore in setup mode: il ricevitore cade subito.
        drop(asterisk_control_rx);
        let release = config.asterisk_release.clone();
        let state = yggdrasil_server::AppState {
            contacts_lookup: Default::default(),
            mongo: std::sync::Arc::new(mongo),
            key: session_key,
            shutdown: shutdown_token.clone(),
            asterisk_reload: asterisk_reload.clone(),
            asterisk_status: asterisk_status_rx.clone(),
            active_calls: active_calls_rx.clone(),
            ari: None,
            hotdesk: Default::default(),
            services: Default::default(),
            security: yggdrasil_server::security::SecurityShared::new(
                config.trusted_proxies.clone(),
            ),
            backup: Default::default(),
            // Placeholder legittimo: in setup mode nessuna rotta di dominio
            // Extensions/Trunks/Queues è raggiungibile, il valore non verrà
            // mai letto.
            asterisk_config_dir: std::path::PathBuf::new(),
            asterisk_data_dir: std::path::PathBuf::new(),
            asterisk_control: asterisk_control_tx.clone(),
            sip_tls: Default::default(),
            provisioning: Default::default(),
            tftp: Default::default(),
        };

        // Canale locale della TUI: in setup mode dice `Setup` e rifiuta il
        // login; si ferma con lo stesso token (anche a setup completato).
        let tui_token = shutdown_token.clone();
        let tui_channel = tokio::spawn(yggdrasil_server::tui_channel::serve_local_channel(
            config.tui_socket.clone(),
            state.clone(),
            yggdrasil_tui::ServiceMode::Setup,
            tui_logs,
            async move { tui_token.cancelled().await },
        ));

        let setup_router = yggdrasil_server::setup::setup_app(state, release.clone());

        let signal_token = shutdown_token.clone();
        tokio::spawn(async move {
            shutdown_signal.await;
            signal_token.cancel();
        });
        let channel_token = shutdown_token.clone();
        let shutdown = async move { shutdown_token.cancelled().await };
        let served = yggdrasil_server::run(config, setup_router, shutdown).await;
        // Ferma il canale (anche se il server HTTP è fallito) e aspetta che
        // rimuova il socket.
        channel_token.cancel();
        if let Err(error) = tui_channel.await {
            tracing::error!("canale locale della TUI terminato in modo anomalo: {error}");
        }
        if let Err(error) = served {
            tracing::error!("errore del servizio (setup mode): {error}");
            std::process::exit(1);
        }
        if release.is_some() {
            tracing::info!(
                "Setup completato. Riavvia il servizio per attivare tutti i sottosistemi."
            );
        } else {
            tracing::info!(
                "Setup completato. PRIMA di riavviare: aggiorna manualmente in MongoDB \
                 (collezione platform_config, _id: asterisk) i campi download_url, public_keys \
                 e version con valori reali — sono placeholder e il servizio non si avvierà \
                 correttamente finché non li correggi. Poi riavvia il servizio per attivare \
                 tutti i sottosistemi."
            );
        }
        return;
    }

    // Migrazioni dei tenant (seed ACL) su ogni tenant registrato, attivo o
    // sospeso: un tenant a metà migrazione non va servito, quindi un errore
    // ferma l'avvio.
    match yggdrasil_server::migrate_tenants(&mongo).await {
        Ok(count) => tracing::info!("migrazioni dei tenant verificate su {count} tenant"),
        Err(error) => {
            tracing::error!("errore nelle migrazioni dei tenant all'avvio: {error}");
            std::process::exit(1);
        }
    }
    // Indici di sicurezza del database di controllo (blocchi e audit di
    // piattaforma): senza, un blocco scaduto non verrebbe mai tolto.
    if let Err(error) = yggdrasil_db::apply_pending(
        &mongo.control(),
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    {
        tracing::error!("errore nelle migrazioni della sicurezza all'avvio: {error}");
        std::process::exit(1);
    }
    // Indici della libreria dei firmware.
    if let Err(error) = yggdrasil_db::apply_pending(
        &mongo.control(),
        &yggdrasil_telephony::provisioning::FIRMWARE_MIGRATIONS,
    )
    .await
    {
        tracing::error!("errore nelle migrazioni dei firmware all'avvio: {error}");
        std::process::exit(1);
    }
    // Indice TTL del registro chiamate allineato alla conservazione salvata
    // (un cambio interrotto può averlo lasciato assente); mai bloccante.
    yggdrasil_server::reconcile_cdr_retention(&mongo).await;

    let asterisk_config = match load_asterisk_config(&mongo.control()).await {
        Ok(mut supervisor_config) => {
            supervisor_config.log_file = Some(yggdrasil_server::asterisk_log_path(&config.logging));
            supervisor_config
        }
        Err(error) => {
            tracing::error!("errore di configurazione Asterisk: {error}");
            std::process::exit(1);
        }
    };

    // ARI ascolta su 127.0.0.1: una porta uguale a quella del pannello
    // farebbe fallire uno dei due bind.
    if config.port_in_use(asterisk_config.ari_port) {
        tracing::error!(
            "platform_config: ari_port {} coincide con una porta del pannello (config.toml)",
            asterisk_config.ari_port
        );
        std::process::exit(1);
    }

    let state = yggdrasil_server::AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo),
        key: session_key,
        shutdown: shutdown_token.clone(),
        asterisk_reload: asterisk_reload.clone(),
        asterisk_status: asterisk_status_rx,
        active_calls: active_calls_rx,
        // Stesse credenziali e porta di `run_events` (lifecycle.rs); non
        // finiscono nei log.
        ari: Some(yggdrasil_ari::AriClient::new(
            format!("http://127.0.0.1:{}/ari", asterisk_config.ari_port),
            asterisk_config.ari_username.clone(),
            asterisk_config.ari_password.clone(),
        )),
        // AstDB via ARI (`ygg-astdb`): stesse credenziali; le risposte
        // arrivano dal flusso degli eventi di `run_with_asterisk`.
        hotdesk: yggdrasil_server::services::astdb::HotDesk::new(Some(std::sync::Arc::new(
            yggdrasil_ari::AstDbClient::new(yggdrasil_ari::AriClient::new(
                format!("http://127.0.0.1:{}/ari", asterisk_config.ari_port),
                asterisk_config.ari_username.clone(),
                asterisk_config.ari_password.clone(),
            )),
        ))),
        services: Default::default(),
        security: yggdrasil_server::security::SecurityShared::new(config.trusted_proxies.clone()),
        backup: Default::default(),
        asterisk_config_dir: asterisk_config.config_dir.clone(),
        asterisk_data_dir: asterisk_config.data_dir.clone(),
        asterisk_control: asterisk_control_tx,
        sip_tls: std::sync::Arc::new(yggdrasil_server::sip_tls::SipTlsShared::new(
            yggdrasil_server::sip_tls::resolve_source(&config),
        )),
        provisioning: Default::default(),
        tftp: Default::default(),
    };

    // Dati e legami dei contatti personali di utenti che non esistono più,
    // dopo le migrazioni e prima della generazione della configurazione.
    yggdrasil_server::services::personal_contacts::purge_orphans_all(&state).await;

    // Istantanea iniziale del firewall HTTP, prima di servire: se non si
    // legge, meglio non partire che servire senza blocchi.
    if let Err(error) = yggdrasil_server::security::rebuild_snapshot(&state).await {
        tracing::error!("impossibile costruire l'istantanea del firewall all'avvio: {error:?}");
        std::process::exit(1);
    }
    // Listener HTTPS di `direct_tls`: lo stesso `RustlsConfig` serve il
    // pannello e sta in `SipTlsShared`, così il controllo del certificato lo
    // ricarica con la coppia nuova.
    let https_tls = match &config.mode {
        yggdrasil_server::Mode::DirectTls {
            cert_path,
            key_path,
            ..
        } => match yggdrasil_server::tls::load_tls_config(cert_path, key_path).await {
            Ok(tls_config) => {
                state.sip_tls.set_https(tls_config.clone());
                Some(tls_config)
            }
            Err(error) => {
                tracing::error!("certificato del pannello non caricato: {error}");
                std::process::exit(1);
            }
        },
        _ => None,
    };
    // Caricamenti di firmware interrotti da un arresto: mai bloccante.
    yggdrasil_server::provisioning::firmware_files::clean_partial(&state.provisioning.firmware_dir)
        .await;
    // Indice dei token del provisioning e impostazioni di piattaforma, dopo
    // le migrazioni: senza, nessun telefono riceverebbe il suo file.
    if let Err(error) = yggdrasil_server::provisioning::rebuild_index(&state).await {
        tracing::error!("impossibile costruire l'indice del provisioning all'avvio: {error:?}");
        std::process::exit(1);
    }

    if let Err(error) = yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config) {
        tracing::error!(
            "errore nella generazione della configurazione bootstrap Asterisk: {error}"
        );
        std::process::exit(1);
    }
    // Gli IP degli host dei trunk si risolvono qui, fuori dal lucchetto della
    // generazione, che usa solo quelli già noti.
    yggdrasil_server::security::prime_trunk_hosts(&state).await;
    // Prima di rigenerare: se il servizio è rimasto fermo oltre l'orizzonte
    // degli orari, lo dice il log.
    yggdrasil_telephony::config_gen::warn_if_horizon_expired(
        &asterisk_config.config_dir,
        jiff::Timestamp::now(),
    );
    if let Err(error) = yggdrasil_telephony::config_gen::generate_config(
        &state.mongo,
        &asterisk_config.config_dir,
        &asterisk_config.data_dir,
    )
    .await
    {
        tracing::error!("errore nella generazione della configurazione telefonia: {error}");
        std::process::exit(1);
    }
    // Controllo dell'hardening: un `error!` per ogni errore e un `warn!` per
    // il proxy remoto senza `trusted_proxies` (`startup_findings`), senza
    // fermare l'avvio. Gira dopo la generazione dei file di Asterisk, così vede quelli
    // veri (http.conf, manager.conf, ari.conf, pjsip.conf). Il rilevatore e Asterisk non sono ancora partiti, quindi si
    // ignora lo stato osservato (i controlli che ne dipendono diventano avvisi).
    yggdrasil_server::security::check::set_config_path(config_path.clone());
    yggdrasil_server::security::check::set_config(config.clone());
    {
        use yggdrasil_server::security::check::{
            CheckLevel, gather_in_process, run_checks, startup_findings,
        };
        let mut input = gather_in_process(&state, &config).await;
        input.runtime = None;
        let results = run_checks(&input);
        for check in startup_findings(&results) {
            if check.level == CheckLevel::Error {
                tracing::error!(
                    "controllo di sicurezza {}: {}: {}",
                    check.id,
                    check.title,
                    check.remedy
                );
            } else {
                tracing::warn!(
                    "controllo di sicurezza {}: {}: {}",
                    check.id,
                    check.title,
                    check.remedy
                );
            }
        }
    }
    // Stato osservato per `yggdrasil check-security`: subito e ogni minuto.
    let runtime_writer = tokio::spawn(yggdrasil_server::security::run_runtime_writer(
        state.clone(),
    ));

    // Ogni notte alle 03:00 la rigenerazione sposta l'orizzonte degli orari;
    // il task non blocca l'avvio e si ferma con `shutdown_token`.
    let nightly = tokio::spawn(yggdrasil_server::nightly::run(state.clone()));
    // Backup pianificati, con lo stesso spegnimento.
    let backup_scheduler = tokio::spawn(yggdrasil_server::backup::schedule::run_backup_scheduler(
        state.backup.clone(),
        state.mongo.clone(),
        shutdown_token.clone(),
    ));
    // L'indice dei token si ricostruisce ogni minuto (ripristini, altri
    // processi), fino allo spegnimento.
    let provisioning_index = tokio::spawn(yggdrasil_server::provisioning::run_index_refresh(
        state.clone(),
    ));
    // Listener interno del nome del chiamante: apre `127.0.0.1` solo qui, in
    // modo normale con Asterisk configurato (non in modalità setup).
    let contacts_lookup = tokio::spawn(yggdrasil_server::contacts::lookup::run(
        state.clone(),
        shutdown_token.clone(),
    ));
    // Certificato del SIP cifrato: controllo all'avvio e ogni 10 minuti.
    let sip_tls_watch =
        yggdrasil_server::sip_tls::watch::spawn(state.clone(), shutdown_token.clone());
    // TFTP integrato: ascolta solo con il documento acceso (spento di
    // default) e si ferma con `shutdown_token`.
    let tftp_listener = tokio::spawn(yggdrasil_server::tftp::run(
        state.clone(),
        shutdown_token.clone(),
    ));
    // I PIN delle caselle cambiati dal telefono tornano nel database.
    let voicemail_watch = tokio::spawn(yggdrasil_server::voicemail_watch::run(state.clone()));
    // Rilevamento delle intrusioni e blocchi. Il lettore di `security.log`
    // parte solo qui, in modo normale con Asterisk configurato.
    let security_tasks = yggdrasil_server::security::spawn_security_tasks(
        &state,
        asterisk_config
            .log_file
            .as_deref()
            .map(yggdrasil_asterisk_supervisor::security_log_path),
    );
    // Il segnale cancella anche `shutdown_token` (cioè `state.shutdown`): i
    // task che lo guardano, come quello notturno, si fermano con il servizio.
    let signal_token = shutdown_token.clone();
    let shutdown = async move {
        shutdown_signal.await;
        signal_token.cancel();
    };

    let local_channel = yggdrasil_server::tui_channel::LocalChannel {
        path: config.tui_socket.clone(),
        state: state.clone(),
        logs: tui_logs,
    };

    let cdr_mongo = state.mongo.clone();
    let hotdesk = state.hotdesk.clone();
    let services = state.services.clone();
    // Rotte del listener HTTP in `direct_tls`: il provisioning, con lo stesso
    // firewall del listener HTTPS.
    let plain_app = yggdrasil_server::provisioning::plain_app(state.clone());
    let served = run_with_asterisk(
        config,
        placeholder_app(state),
        plain_app,
        asterisk_config,
        None,
        shutdown,
        asterisk_reload,
        asterisk_status_tx,
        active_calls_tx,
        asterisk_control_rx,
        cdr_mongo,
        Some(local_channel),
        hotdesk,
        services,
        https_tls,
    )
    .await;
    // Anche se il servizio è fallito: il task notturno si ferma e una
    // generazione in corso finisce (sotto il lock della generazione) prima
    // dell'uscita, senza lasciare file a metà.
    shutdown_token.cancel();
    if let Err(error) = nightly.await {
        tracing::error!("rigenerazione notturna terminata in modo anomalo: {error}");
    }
    if let Err(error) = backup_scheduler.await {
        tracing::error!("pianificatore dei backup terminato in modo anomalo: {error}");
    }
    if let Err(error) = provisioning_index.await {
        tracing::error!(
            "aggiornamento dell'indice del provisioning terminato in modo anomalo: {error}"
        );
    }
    if let Err(error) = contacts_lookup.await {
        tracing::error!("listener del nome del chiamante terminato in modo anomalo: {error}");
    }
    if let Err(error) = sip_tls_watch.await {
        tracing::error!(
            "controllo del certificato del SIP cifrato terminato in modo anomalo: {error}"
        );
    }
    if let Err(error) = tftp_listener.await {
        tracing::error!("listener del TFTP terminato in modo anomalo: {error}");
    }
    if let Err(error) = voicemail_watch.await {
        tracing::error!("osservatore di voicemail.conf terminato in modo anomalo: {error}");
    }
    for task in security_tasks {
        if let Err(error) = task.await {
            tracing::error!("task della sicurezza terminato in modo anomalo: {error}");
        }
    }
    if let Err(error) = runtime_writer.await {
        tracing::error!("scrittura di security_runtime terminata in modo anomalo: {error}");
    }
    if let Err(error) = served {
        tracing::error!("errore del servizio: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_tui_args, placeholder_app, redact_mongo_uri, tui_config_failure};
    use axum::http::StatusCode;
    use std::path::PathBuf;
    use tower::ServiceExt;
    use yggdrasil_server::setup::setup_app;
    use yggdrasil_tui::{CliMode, LogKind};

    /// Stato senza MongoDB raggiungibile: il driver si collega solo alla
    /// prima operazione, e le richieste di questi test non ne fanno.
    async fn state_without_mongo() -> yggdrasil_server::AppState {
        let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
            .await
            .unwrap();
        yggdrasil_server::AppState {
            contacts_lookup: Default::default(),
            mongo: std::sync::Arc::new(mongo),
            key: axum_extra::extract::cookie::Key::generate(),
            shutdown: tokio_util::sync::CancellationToken::new(),
            asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
            asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
            active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
            ari: None,
            hotdesk: Default::default(),
            services: Default::default(),
            security: Default::default(),
            backup: Default::default(),
            asterisk_config_dir: std::env::temp_dir(),
            asterisk_data_dir: std::env::temp_dir(),
            asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
            sip_tls: Default::default(),
            provisioning: Default::default(),
            tftp: Default::default(),
        }
    }

    /// `placeholder_app` come la serve `run`, che aggiunge lo strato di
    /// `ClientAddr`: qui il client è il loopback (sempre ammesso). Senza
    /// `ClientAddr` il firewall rifiuta.
    fn test_app(state: yggdrasil_server::AppState) -> axum::Router {
        placeholder_app(state).layer(axum::middleware::from_fn(
            |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                request
                    .extensions_mut()
                    .insert(yggdrasil_server::ClientAddr(std::net::IpAddr::from([
                        127, 0, 0, 1,
                    ])));
                next.run(request).await
            },
        ))
    }

    async fn get(router: axum::Router, uri: &str) -> axum::response::Response {
        let request = axum::http::Request::builder()
            .uri(uri)
            .body(axum::body::Body::empty())
            .unwrap();
        router.oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn placeholder_app_serves_the_ui() {
        let app = test_app(state_without_mongo().await);

        // Pagina pubblica (login del tenant); `/` non è più una pagina.
        let home = get(app.clone(), "/acme/login").await;
        assert_eq!(home.status(), StatusCode::OK);
        let css = get(app.clone(), "/pkg/yggdrasil.css").await;
        assert_eq!(css.status(), StatusCode::OK);
        let font = get(app, "/fonts/InterVariable.woff2").await;
        assert_eq!(font.status(), StatusCode::OK);
    }

    async fn body_text(response: axum::response::Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        String::from_utf8_lossy(&bytes).to_string()
    }

    /// La guardia della UI sopravvive alla composizione con le altre rotte
    /// (per esempio `POST /{tenant}/login` sullo stesso percorso di
    /// `GET /{tenant}/login`). Nessuna richiesta tocca MongoDB.
    #[tokio::test]
    async fn placeholder_app_keeps_the_ui_guard() {
        let app = test_app(state_without_mongo().await);

        let dashboard = get(app.clone(), "/acme/").await;
        assert_eq!(dashboard.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            dashboard
                .headers()
                .get(axum::http::header::LOCATION)
                .unwrap(),
            "/acme/login"
        );

        for uri in ["/acme", "/%61cme/", "/acme/sconosciuta"] {
            let response = get(app.clone(), uri).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
            assert!(
                body_text(response).await.contains("Pagina non trovata"),
                "{uri}"
            );
        }

        let post = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/acme/")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert!(!body_text(post).await.contains("Dashboard"));

        let login = get(app, "/acme/login").await;
        assert_eq!(login.status(), StatusCode::OK);
    }

    /// I POST di login esistenti, sullo stesso percorso delle pagine di
    /// login, arrivano ancora ai loro handler e non alla guardia (che
    /// risponderebbe 405). MongoDB irraggiungibile con timeout di 300 ms:
    /// gli handler rispondono 500, la guardia non lo farebbe mai.
    #[tokio::test]
    async fn login_posts_bypass_the_ui_guard() {
        let mongo = yggdrasil_db::MongoContext::connect(
            "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=300",
        )
        .await
        .unwrap();
        let mut state = state_without_mongo().await;
        state.mongo = std::sync::Arc::new(mongo);
        let app = test_app(state);

        for uri in ["/acme/login", "/platform/login"] {
            let response = app
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("content-type", "application/x-www-form-urlencoded")
                        .body(axum::body::Body::from("username=a&password=b"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::INTERNAL_SERVER_ERROR,
                "{uri}"
            );
        }
    }

    /// In modalità normale i POST storici dei passi del wizard non esistono:
    /// 404, senza toccare MongoDB né fermare il servizio.
    #[tokio::test]
    async fn wizard_step_posts_are_not_found_in_normal_mode() {
        let state = state_without_mongo().await;
        let shutdown = state.shutdown.clone();
        let app = test_app(state);
        for uri in ["/setup/platform-admin", "/setup/tenant", "/setup/config"] {
            let response = app
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("content-type", "application/x-www-form-urlencoded")
                        .body(axum::body::Body::from(
                            "display_name=a&username=a&password=password123",
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        assert!(!shutdown.is_cancelled());
    }

    #[tokio::test]
    async fn setup_app_serves_ui_assets_but_not_ui_pages() {
        let app = setup_app(state_without_mongo().await, None);

        let css = get(app.clone(), "/pkg/yggdrasil.css").await;
        assert_eq!(css.status(), StatusCode::OK);
        let home = get(app, "/").await;
        assert_eq!(home.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(
            home.headers().get(axum::http::header::LOCATION).unwrap(),
            "/setup"
        );
    }

    #[test]
    fn check_security_takes_config_and_rejects_the_rest() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(
            super::parse_check_security_args(&args(&[])).unwrap(),
            PathBuf::from("/etc/yggdrasil/config.toml")
        );
        assert_eq!(
            super::parse_check_security_args(&args(&["--config", "/tmp/c.toml"])).unwrap(),
            PathBuf::from("/tmp/c.toml")
        );
        assert!(super::parse_check_security_args(&args(&["--config"])).is_err());
        assert!(super::parse_check_security_args(&args(&["--raw"])).is_err());
    }

    #[test]
    fn redacts_credentials_from_a_mongo_uri() {
        assert_eq!(
            redact_mongo_uri("mongodb://utente:segreto@host:27017/db"),
            "mongodb://***@host:27017/db"
        );
    }

    #[test]
    fn leaves_a_credential_free_uri_untouched() {
        assert_eq!(
            redact_mongo_uri("mongodb://localhost:27017/"),
            "mongodb://localhost:27017/"
        );
    }

    fn tui(args: &[&str]) -> Result<(PathBuf, CliMode), String> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        parse_tui_args(&args)
    }

    #[test]
    fn tui_defaults_to_interactive_with_the_default_config() {
        assert_eq!(
            tui(&[]),
            Ok((
                PathBuf::from("/etc/yggdrasil/config.toml"),
                CliMode::Interactive
            ))
        );
    }

    #[test]
    fn tui_accepts_config_raw_and_logs() {
        assert_eq!(
            tui(&["--config", "/tmp/c.toml", "--raw"]),
            Ok((PathBuf::from("/tmp/c.toml"), CliMode::Raw))
        );
        assert_eq!(
            tui(&["--logs", "asterisk", "--lines", "50"]).map(|p| p.1),
            Ok(CliMode::Logs {
                kind: LogKind::Asterisk,
                lines: 50
            })
        );
        assert_eq!(
            tui(&["--logs", "yggdrasil"]).map(|p| p.1),
            Ok(CliMode::Logs {
                kind: LogKind::Yggdrasil,
                lines: 50
            })
        );
    }

    #[test]
    fn tui_rejects_bad_arguments() {
        for args in [
            &["--raw", "--logs", "yggdrasil"][..],
            &["--logs"],
            &["--logs", "altro"],
            &["--lines", "5"],
            &["--raw", "--lines", "5"],
            &["--logs", "yggdrasil", "--lines", "0"],
            &["--logs", "yggdrasil", "--lines", "x"],
            &["--lines"],
            &["--config"],
            &["--boh"],
        ] {
            assert!(tui(args).is_err(), "{args:?}");
        }
    }

    /// Utente senza permesso di leggere `config.toml` (`/etc/yggdrasil` è
    /// `0750 root:yggdrasil`): stesso codice e stesso invito a `sudo` del
    /// socket non accessibile, non un errore di configurazione.
    #[test]
    fn tui_unreadable_config_asks_for_sudo_with_code_3() {
        let error = yggdrasil_server::ServerConfigError::Io {
            path: PathBuf::from("/etc/yggdrasil/config.toml"),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        };
        let (code, message) = tui_config_failure(
            std::path::Path::new("/etc/yggdrasil/config.toml"),
            &error,
            "sudo /var/lib/yggdrasil/current/yggdrasil tui",
        );
        assert_eq!(code, 3);
        assert_eq!(
            message,
            "Serve root o l'utente yggdrasil: sudo /var/lib/yggdrasil/current/yggdrasil tui"
        );
    }

    #[test]
    fn tui_other_config_errors_keep_code_1() {
        let error = yggdrasil_server::ServerConfigError::Io {
            path: PathBuf::from("/etc/yggdrasil/config.toml"),
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        };
        let (code, message) = tui_config_failure(
            std::path::Path::new("/etc/yggdrasil/config.toml"),
            &error,
            "sudo yggdrasil tui",
        );
        assert_eq!(code, 1);
        assert!(
            message.starts_with("Errore di configurazione (/etc/yggdrasil/config.toml): "),
            "{message}"
        );
    }
}
