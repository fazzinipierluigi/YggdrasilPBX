use crate::{
    config::SupervisorConfig,
    config::{next_delay, security_log_path},
    control::AsteriskDesired,
    error::SupervisorError,
    install::ensure_installed,
    log_file::{LOG_MAX_BYTES, create_private_if_missing, rotate_if_oversized},
    status::{AsteriskState, AsteriskStatus, ReloadOutcome},
};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::sync::{Notify, watch};
use yggdrasil_ari::{AriClient, AriError};

/// Moduli ricaricati via ARI dopo una rigenerazione della configurazione, in
/// quest'ordine: endpoint e trunk, dialplan, musica d'attesa (le classi dei
/// tenant, che le code citano), code, caselle vocali (`voicemail.conf`).
const RELOAD_MODULES: [&str; 5] = [
    "res_pjsip.so",
    "pbx_config.so",
    "res_musiconhold.so",
    "app_queue.so",
    "app_voicemail.so",
];

/// Attesa massima, dopo un reload fallito, perché un processo che sta
/// terminando da solo risulti terminato: la connessione ARI si chiude un
/// istante prima che lo stato d'uscita sia disponibile.
const EXIT_GRACE: Duration = Duration::from_millis(200);

/// Finestra, dalla prima notifica, in cui le notifiche ravvicinate (per
/// esempio una raffica di modifiche CRUD) si accorpano in un solo reload.
const RELOAD_COALESCE_WINDOW: Duration = Duration::from_millis(500);

/// Secondi Unix correnti; 0 se l'orologio è precedente all'epoca.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Pubblica una transizione. `send_modify` non fallisce se nessun ricevitore
/// è in ascolto (a differenza di `send`).
fn publish(status: &watch::Sender<AsteriskStatus>, update: impl FnOnce(&mut AsteriskStatus)) {
    status.send_modify(update);
}

/// Registra un riavvio (crash, health check fallito o reload).
fn publish_restart(status: &watch::Sender<AsteriskStatus>) {
    publish(status, |current| {
        current.state = AsteriskState::Restarting;
        current.restarts = current.restarts.saturating_add(1);
        current.last_restart_unix = Some(unix_now());
    });
}

/// Consuma le notifiche di reload arrivate entro [`RELOAD_COALESCE_WINDOW`]:
/// la raffica produce un solo reload. Una notifica successiva alla finestra
/// resta in sospeso nel `Notify` e produce un nuovo reload.
async fn coalesce_reload_notifications(reload: &Notify) {
    let deadline = tokio::time::Instant::now() + RELOAD_COALESCE_WINDOW;
    while tokio::time::timeout_at(deadline, reload.notified())
        .await
        .is_ok()
    {}
}

/// Ricarica i [`RELOAD_MODULES`] in ordine; si ferma al primo errore e
/// riporta il modulo che è fallito. Nessun nuovo tentativo: anche un 409 di
/// Asterisk (reload già in corso o modulo che non lo supporta) è un errore e
/// porta al ripiego sul riavvio.
async fn reload_modules(ari: &AriClient) -> Result<(), (&'static str, AriError)> {
    for module in RELOAD_MODULES {
        ari.reload_module(module)
            .await
            .map_err(|error| (module, error))?;
    }
    Ok(())
}

/// Come si esce dal ciclo di supervisione di un processo.
enum Exit {
    /// Crash o health check fallito: riavvio dopo il backoff.
    Backoff,
    /// Reload fallito: riavvio immediato.
    Immediate,
    /// Arresto su comando dell'operatore.
    Operator,
}

/// Attende un cambiamento del comando dell'operatore e ne ritorna il valore.
/// Se il mittente è stato lasciato cadere non ci saranno altri comandi: il
/// futuro resta in attesa per sempre e il supervisore segue l'ultimo valore.
async fn desired_changed(
    control: &mut watch::Receiver<AsteriskDesired>,
    closed: &mut bool,
) -> AsteriskDesired {
    if !*closed {
        if control.changed().await.is_ok() {
            return *control.borrow_and_update();
        }
        *closed = true;
    }
    std::future::pending().await
}

/// Con Asterisk fermo dall'operatore: consuma le notifiche di reload (la
/// configurazione rigenerata verrà letta all'avvio) finché arriva `Running`.
/// Ritorna `false` se `shutdown` si è completato prima. All'avvio scarta il
/// reload eventualmente in sospeso: il nuovo processo legge già la
/// configurazione aggiornata.
async fn wait_for_start(
    control: &mut watch::Receiver<AsteriskDesired>,
    closed: &mut bool,
    reload: &Notify,
    shutdown: &mut (impl std::future::Future<Output = ()> + Unpin),
) -> bool {
    loop {
        tokio::select! {
            _ = &mut *shutdown => return false,
            desired = desired_changed(control, closed) => {
                if desired == AsteriskDesired::Running {
                    let _ = tokio::time::timeout(Duration::ZERO, reload.notified()).await;
                    return true;
                }
            }
            _ = reload.notified() => {
                tracing::info!("configurazione rigenerata: Asterisk la caricherà all'avvio");
            }
        }
    }
}

/// Se il log di Asterisk, o il suo `security.log`, supera il limite lo
/// ruota (copia e svuota sul posto: nessun riavvio né riapertura).
/// Operazione locale e rapida.
async fn rotate_log(log_file: Option<&Path>) {
    let Some(path) = log_file else { return };
    for log in [path.to_path_buf(), security_log_path(path)] {
        if let Err(error) = rotate_if_oversized(&log, LOG_MAX_BYTES).await {
            tracing::warn!(
                "rotazione del log {} di Asterisk non riuscita: {error}",
                log.display()
            );
        }
    }
}

/// Crea `security.log` vuoto con modo 0600 se manca: Asterisk lo creerebbe
/// 0644 e, se esiste già, lo apre in append conservando il modo.
async fn prepare_security_log(log_file: Option<&Path>) {
    let Some(path) = log_file else { return };
    let log = security_log_path(path);
    if let Err(error) = create_private_if_missing(&log).await {
        tracing::warn!("creazione di {} non riuscita: {error}", log.display());
    }
}

fn spawn_asterisk(binary: &Path, config: &SupervisorConfig) -> Result<Child, SupervisorError> {
    let child = Command::new(binary)
        .arg("-C")
        .arg(config.config_dir.join("asterisk.conf"))
        .arg("-f")
        .kill_on_drop(true)
        .spawn()?;
    Ok(child)
}

/// Esegue il ciclo di vita completo: assicura l'installazione, avvia il
/// processo e lo supervisiona (health check + restart con backoff) finché
/// `shutdown` non si completa. Ascolta anche `reload`: quando notificato
/// (dopo una modifica CRUD della configurazione), accorpa le notifiche
/// arrivate entro 500 ms e ricarica via ARI `res_pjsip.so`, `pbx_config.so`
/// e `app_queue.so`, senza riavviare il processo (le chiamate in corso
/// restano in piedi). Se un reload fallisce (o ARI non risponde) registra un
/// `warn` e ripiega sul riavvio immediato del processo, senza applicare il
/// backoff (riservato ai crash reali) — vedi la distinzione `should_backoff`
/// più sotto. Un reload notificato durante il backoff lo interrompe: il
/// processo, già terminato, riparte subito, una sola volta.
///
/// Ogni reload tentato incrementa `reloads` e registra `last_reload` (ora ed
/// esito) nello stato pubblicato.
///
/// `binary_override`: se `Some(path)`, salta del tutto `ensure_installed`
/// (e quindi qualunque download) e lancia direttamente `path` — usato dai
/// test per puntare al binario `fake_asterisk`. Se `None` (uso reale),
/// chiama `ensure_installed` e lancia l'eseguibile `asterisk` installato.
///
/// `status`: a ogni transizione pubblica un [`AsteriskStatus`] (Installing,
/// Starting, Running, Restarting) e, all'uscita da `run` per qualunque
/// motivo, Stopped. Nessun errore se nessuno è in ascolto.
///
/// `control`: comando dell'operatore. `Stopped` uccide il processo (anche
/// durante il backoff) e pubblica `StoppedByOperator`: nessun rilancio, e le
/// notifiche di reload si consumano senza effetto. `Running` riavvia subito,
/// senza backoff. Durante l'installazione il comando vale a installazione
/// finita. Se il mittente viene lasciato cadere vale l'ultimo valore.
///
/// Se `config.log_file` è impostato, il log di Asterisk viene tenuto entro
/// due file da 10 MiB: controllo prima di ogni avvio e a ogni health check;
/// oltre il limite il file viene copiato in `<nome>.1` e svuotato sul posto
/// (Asterisk scrive in append, non serve riaprirlo).
pub async fn run(
    config: SupervisorConfig,
    binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()>,
    reload: std::sync::Arc<tokio::sync::Notify>,
    status: watch::Sender<AsteriskStatus>,
    control: watch::Receiver<AsteriskDesired>,
) -> Result<(), SupervisorError> {
    let result = run_supervised(config, binary_override, shutdown, reload, &status, control).await;
    publish(&status, |current| current.state = AsteriskState::Stopped);
    result
}

async fn run_supervised(
    config: SupervisorConfig,
    binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()>,
    reload: std::sync::Arc<tokio::sync::Notify>,
    status: &watch::Sender<AsteriskStatus>,
    mut control: watch::Receiver<AsteriskDesired>,
) -> Result<(), SupervisorError> {
    // NOTA DI CORREZIONE rispetto al brief: la firma dichiarata nel brief
    // vincola `shutdown` con `+ Unpin`. Il test previsto dallo Step 1 (invariato
    // qui) passa però un blocco `async move { ... }` letterale come argomento,
    // e i blocchi async generati dal compilatore non implementano `Unpin` in
    // Rust stabile (verificato con una riproduzione minima): il codice del
    // brief, preso alla lettera, non compila. La correzione tecnicamente
    // corretta è rilassare il vincolo — accettare qualunque `Future<Output =
    // ()>` — e fissare (`pin`) `shutdown` internamente con `tokio::pin!`,
    // ottenendo un handle `Pin<&mut F>` che è sempre `Future + Unpin` a
    // prescindere da `F`, riutilizzabile con `&mut shutdown` in `select!`
    // esattamente come nel brief. Questo mantiene l'API pubblica più
    // permissiva (accetta anche future non-`Unpin`, incluso un blocco async
    // letterale) senza richiedere alcuna modifica al test.
    tokio::pin!(shutdown);

    // NOTA: generate_minimal_config NON viene più chiamata qui — è
    // responsabilità del chiamante (main.rs) generare la configurazione
    // (bootstrap + telefonia) PRIMA di invocare questa funzione. Vedi
    // Task 9 del piano.
    let binary = match binary_override {
        Some(path) => path,
        // L'installazione può durare minuti (download fino a 300 s): lo
        // shutdown deve poterla interrompere, altrimenti uno stop del
        // servizio resta bloccato finché il download non finisce. Il
        // processo Asterisk non è ancora partito: nessun kill da fare.
        None => {
            publish(status, |current| current.state = AsteriskState::Installing);
            tokio::select! {
            _ = &mut shutdown => return Ok(()),
            installed = ensure_installed(&config) => installed?.join("asterisk"),
            }
        }
    };

    // NOTA DI CORREZIONE rispetto al brief: `backoff` è dichiarato QUI, fuori
    // dal loop esterno, e non reinizializzato a ogni riavvio del processo.
    // Il brief originale lo dichiarava dentro il loop esterno (subito prima
    // di `should_restart`), il che azzerava l'escalation esponenziale a ogni
    // singolo restart: il valore calcolato da `next_delay` all'iterazione
    // precedente veniva scartato, e il backoff sarebbe rimasto sempre a
    // `initial_delay`, rendendo inerte il meccanismo di backoff esponenziale
    // richiesto dallo spec. Dichiarandolo qui, invece, l'escalation persiste
    // correttamente tra un crash e l'altro fino al cap (`max_delay`); non
    // viene mai resettato automaticamente dopo un periodo di stabilità,
    // comportamento non richiesto dal piano e non testato.
    let mut backoff = config.restart_backoff.initial_delay;
    let mut control_closed = false;

    loop {
        if *control.borrow_and_update() == AsteriskDesired::Stopped {
            publish(status, |current| {
                current.state = AsteriskState::StoppedByOperator;
                current.last_health_ok = None;
            });
            if !wait_for_start(&mut control, &mut control_closed, &reload, &mut shutdown).await {
                return Ok(());
            }
            // Riparte da un backoff nuovo: l'avvio è voluto dall'operatore.
            backoff = config.restart_backoff.initial_delay;
            continue;
        }

        rotate_log(config.log_file.as_deref()).await;
        prepare_security_log(config.log_file.as_deref()).await;
        let mut child = spawn_asterisk(&binary, &config)?;
        publish(status, |current| current.state = AsteriskState::Starting);
        let ari = AriClient::new(
            format!("http://127.0.0.1:{}/ari", config.ari_port),
            config.ari_username.clone(),
            config.ari_password.clone(),
        );

        // `consecutive_failures` resta dichiarato dentro il loop esterno: si
        // resetta a ogni nuovo processo avviato, comportamento corretto e
        // voluto (i fallimenti di un processo precedente non devono contare
        // contro il nuovo processo appena riavviato).
        let mut consecutive_failures = 0u32;

        // Scadenza persistente dell'health check, per processo: un `sleep`
        // ricreato a ogni giro del `select!` ripartirebbe da zero dopo ogni
        // reload, e reload più frequenti dell'intervallo rimanderebbero
        // all'infinito health check e rilevamento dei crash. Il primo tick
        // arriva dopo un intervallo, come prima.
        let mut health_check = tokio::time::interval_at(
            tokio::time::Instant::now() + config.health_check_interval,
            config.health_check_interval,
        );
        health_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        // `should_backoff` (rinominata da `should_restart`): prima significava
        // "il processo va riavviato" (sempre vero se si esce dal loop interno
        // senza `return`), ora distingue ESPLICITAMENTE se il riavvio deve
        // anche attendere il backoff (`true`, crash reale o health-check
        // fallito) oppure no (`false`, reload via ARI fallito). In entrambi i
        // casi il loop esterno riparte comunque (nessun `return` fuori dal
        // ramo shutdown) — solo l'attesa del backoff è condizionale. Un reload
        // via ARI riuscito non esce dal loop interno: il processo resta vivo.
        let exit = loop {
            tokio::select! {
                _ = &mut shutdown => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Ok(());
                }
                desired = desired_changed(&mut control, &mut control_closed) => {
                    if desired == AsteriskDesired::Stopped {
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        break Exit::Operator;
                    }
                }
                _ = reload.notified() => {
                    // Reload della configurazione rigenerata: via ARI, senza
                    // riavvio. Lo shutdown resta ascoltato durante la finestra
                    // di accorpamento e le richieste ARI.
                    let outcome = tokio::select! {
                        _ = &mut shutdown => {
                            let _ = child.start_kill();
                            let _ = child.wait().await;
                            return Ok(());
                        }
                        outcome = async {
                            coalesce_reload_notifications(&reload).await;
                            // Da qui le notifiche restano per il reload
                            // seguente: chi scrive i file vede quale reload
                            // li leggerà (`reloads_started`).
                            publish(status, |current| {
                                current.reloads_started = current.reloads_started.saturating_add(1);
                            });
                            reload_modules(&ari).await
                        } => outcome,
                    };
                    let ok = outcome.is_ok();
                    publish(status, |current| {
                        current.reloads = current.reloads.saturating_add(1);
                        current.last_reload = Some(ReloadOutcome { at_unix: unix_now(), ok });
                    });
                    if outcome.is_err() {
                        // Il processo è terminato durante la finestra o le
                        // richieste ARI: è un crash vero, con il backoff.
                        let exited = match child.try_wait()? {
                            Some(_) => true,
                            None => tokio::time::timeout(EXIT_GRACE, child.wait())
                                .await
                                .is_ok(),
                        };
                        if exited {
                            tracing::warn!("Asterisk è terminato durante il reload della configurazione");
                            publish_restart(status);
                            break Exit::Backoff;
                        }
                    }
                    if let Err((module, error)) = outcome {
                        // Ripiego: riavvio immediato, `should_backoff = false`
                        // — NON deve attendere il backoff, che resta
                        // riservato ai crash reali.
                        tracing::warn!(
                            "reload via ARI di {module} fallito ({error}): riavvio di Asterisk, le chiamate in corso cadono"
                        );
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        publish_restart(status);
                        break Exit::Immediate;
                    }
                }
                _ = health_check.tick() => {
                    if child.try_wait()?.is_some() {
                        publish_restart(status);
                        break Exit::Backoff;
                    }
                    rotate_log(config.log_file.as_deref()).await;
                    match ari.ping().await {
                        Ok(_) => {
                            consecutive_failures = 0;
                            publish(status, |current| {
                                current.state = AsteriskState::Running;
                                current.last_health_ok = Some(true);
                            });
                        }
                        Err(_) => {
                            consecutive_failures += 1;
                            publish(status, |current| current.last_health_ok = Some(false));
                            if consecutive_failures >= config.max_consecutive_health_check_failures {
                                let _ = child.start_kill();
                                let _ = child.wait().await;
                                publish_restart(status);
                                break Exit::Backoff;
                            }
                        }
                    }
                }
            }
        };

        match exit {
            Exit::Immediate => {}
            Exit::Operator => {
                backoff = config.restart_backoff.initial_delay;
            }
            Exit::Backoff => {
                let deadline = tokio::time::Instant::now() + backoff;
                let mut stopped_by_operator = false;
                loop {
                    tokio::select! {
                        _ = &mut shutdown => {
                            // Il processo è già terminato (crash o health-check): nessun kill da fare.
                            return Ok(());
                        }
                        _ = reload.notified() => {
                            // Reload volontario durante il backoff: la configurazione
                            // è appena stata rigenerata, quindi si riparte subito.
                            // Il permesso del `Notify` viene consumato qui: senza
                            // questo ramo resterebbe in sospeso e farebbe riavviare
                            // una seconda volta il processo appena rilanciato.
                            break;
                        }
                        desired = desired_changed(&mut control, &mut control_closed) => {
                            if desired == AsteriskDesired::Stopped {
                                stopped_by_operator = true;
                                break;
                            }
                        }
                        _ = tokio::time::sleep_until(deadline) => break,
                    }
                }
                if stopped_by_operator {
                    // Niente processo da uccidere: l'inizio del giro pubblica
                    // `StoppedByOperator` e attende il comando di avvio.
                    backoff = config.restart_backoff.initial_delay;
                } else {
                    // L'escalation resta anche se il backoff è stato
                    // interrotto: il crash è avvenuto.
                    backoff = next_delay(backoff, &config.restart_backoff);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn security_log_is_rotated_like_asterisk_log() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("asterisk.log");
        let security = tmp.path().join("security.log");
        for path in [&log, &security] {
            let file = tokio::fs::File::create(path).await.unwrap();
            file.set_len(LOG_MAX_BYTES + 1).await.unwrap();
        }

        rotate_log(Some(&log)).await;

        for path in [&log, &security] {
            assert_eq!(tokio::fs::metadata(path).await.unwrap().len(), 0);
        }
        let previous = tokio::fs::metadata(tmp.path().join("security.log.1"))
            .await
            .unwrap();
        assert_eq!(previous.len(), LOG_MAX_BYTES + 1);
        assert!(tmp.path().join("asterisk.log.1").exists());
    }

    #[tokio::test]
    async fn security_log_is_created_private_and_left_alone_when_present() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("asterisk.log");
        let security = tmp.path().join("security.log");

        prepare_security_log(Some(&log)).await;
        let mode = std::fs::metadata(&security).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        std::fs::write(&security, "riga\n").unwrap();
        std::fs::set_permissions(&security, std::fs::Permissions::from_mode(0o640)).unwrap();
        prepare_security_log(Some(&log)).await;
        assert_eq!(std::fs::read_to_string(&security).unwrap(), "riga\n");
        let mode = std::fs::metadata(&security).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }
}
