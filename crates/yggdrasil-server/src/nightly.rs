//! Rigenerazione notturna della configurazione di Asterisk: ogni giorno alle
//! 03:00 ora del server sposta in avanti l'orizzonte delle date espanse degli
//! orari (`config_gen::SCHEDULE_HORIZON_DAYS`), che altrimenti
//! resterebbe quello dell'ultima modifica. All'avvio la configurazione si
//! rigenera già in `main`; qui gira un solo task, che rigenera una volta per
//! notte con lo stesso percorso delle modifiche (`regenerate_and_reload`, la
//! generazione è comunque serializzata nel processo) e si ferma con lo
//! spegnimento del servizio. Nello stesso giro si puliscono le esportazioni
//! della rubrica dalla TUI ([`prune_contact_exports`]).

use crate::contacts::exports::{CONTACTS_EXPORT_DIR, EXPORT_RETENTION, prune};
use crate::services::regenerate_and_reload;
use crate::tenant::AppState;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan, Zoned};
use std::path::Path;

/// Ora del giorno, nel fuso del server, della rigenerazione notturna.
pub const NIGHTLY_HOUR: i8 = 3;

/// Attesa massima fra due controlli dell'orologio: un orologio spostato o
/// una sospensione del sistema ritardano la rigenerazione al più di tanto.
const CHECK_EVERY: SignedDuration = SignedDuration::from_hours(1);

/// Le prime [`NIGHTLY_HOUR`]:00 dopo `now`, nel fuso di `now`. Se quell'ora
/// cade in un salto dell'ora legale vale l'istante subito dopo il salto.
pub fn next_run(now: &Zoned) -> Zoned {
    let at = |date: Date| {
        date.at(NIGHTLY_HOUR, 0, 0, 0)
            .to_zoned(now.time_zone().clone())
            .ok()
    };
    at(now.date())
        .filter(|run| run > now)
        .or_else(|| now.date().tomorrow().ok().and_then(at))
        .unwrap_or_else(|| now.saturating_add(24.hours()))
}

/// Rigenera ogni notte alle [`NIGHTLY_HOUR`]:00 finché il servizio non si
/// spegne. Un errore della generazione resta nel log e non ferma il task.
pub async fn run(state: AppState) {
    loop {
        let next = next_run(&Zoned::now()).timestamp();
        loop {
            let left = next.duration_since(Timestamp::now());
            if left <= SignedDuration::ZERO {
                break;
            }
            let wait = std::time::Duration::try_from(left.min(CHECK_EVERY))
                .unwrap_or(std::time::Duration::from_secs(60));
            tokio::select! {
                () = state.shutdown.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
            }
        }
        // Prima della rigenerazione: un legame tolto dalla pulizia dei
        // contatti personali arriva alla configurazione di stanotte.
        crate::services::personal_contacts::purge_orphans_all(&state).await;
        tracing::info!("rigenerazione notturna della configurazione di Asterisk");
        // L'errore è già nel log.
        let _ = regenerate_and_reload(&state).await;
        prune_contact_exports(&state, Path::new(CONTACTS_EXPORT_DIR)).await;
    }
}

/// Cancella sotto `base` le esportazioni della rubrica più vecchie di 7
/// giorni e le cartelle dei tenant che non ci sono più. Senza l'elenco dei
/// tenant non si tocca nulla; gli errori restano nel log.
pub async fn prune_contact_exports(state: &AppState, base: &Path) {
    let live = match yggdrasil_db::list_tenant_slugs(&state.mongo).await {
        Ok(live) => live,
        Err(error) => {
            tracing::warn!("pulizia delle esportazioni della rubrica saltata: {error}");
            return;
        }
    };
    let base = base.to_path_buf();
    let pruned = tokio::task::spawn_blocking(move || {
        prune(&base, &live, std::time::SystemTime::now(), EXPORT_RETENTION)
    })
    .await;
    match pruned {
        Ok(Ok(report)) if report.files + report.tenants > 0 => tracing::info!(
            "esportazioni della rubrica cancellate: {} file scaduti, {} cartelle di tenant non più presenti",
            report.files,
            report.tenants
        ),
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            tracing::warn!("pulizia delle esportazioni della rubrica non riuscita: {error}");
        }
        Err(error) => {
            tracing::warn!("pulizia delle esportazioni della rubrica interrotta: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{next_run, run};
    use jiff::Zoned;

    /// Stato senza MongoDB raggiungibile: il driver si collega solo alla
    /// prima operazione, e il task in attesa non ne fa.
    async fn state() -> crate::tenant::AppState {
        let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
            .await
            .unwrap();
        crate::tenant::AppState {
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

    /// Il task in attesa della notte si ferma subito quando lo stato viene
    /// spento.
    #[tokio::test]
    async fn the_task_stops_with_the_shutdown_token() {
        let state = state().await;
        let token = state.shutdown.clone();
        let task = tokio::spawn(run(state));
        tokio::task::yield_now().await;
        assert!(!task.is_finished());
        token.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(5), task)
            .await
            .expect("il task non si è fermato")
            .unwrap();
    }

    fn at(text: &str) -> Zoned {
        text.parse().unwrap()
    }

    #[test]
    fn next_run_is_the_next_three_oclock() {
        assert_eq!(
            next_run(&at("2026-11-10T01:30:00+01:00[Europe/Rome]")),
            at("2026-11-10T03:00:00+01:00[Europe/Rome]")
        );
        assert_eq!(
            next_run(&at("2026-11-10T03:00:00+01:00[Europe/Rome]")),
            at("2026-11-11T03:00:00+01:00[Europe/Rome]")
        );
        assert_eq!(
            next_run(&at("2026-12-31T22:00:00+01:00[Europe/Rome]")),
            at("2027-01-01T03:00:00+01:00[Europe/Rome]")
        );
        // Giorni del cambio d'ora: le 03:00 esistono una volta sola.
        assert_eq!(
            next_run(&at("2026-03-29T01:59:00+01:00[Europe/Rome]")),
            at("2026-03-29T03:00:00+02:00[Europe/Rome]")
        );
        assert_eq!(
            next_run(&at("2026-10-25T02:30:00+01:00[Europe/Rome]")),
            at("2026-10-25T03:00:00+01:00[Europe/Rome]")
        );
        // Un altro fuso: l'ora è quella del server, qualunque sia.
        assert_eq!(
            next_run(&at("2027-03-14T01:00:00-05:00[America/New_York]")),
            at("2027-03-14T03:00:00-04:00[America/New_York]")
        );
    }
}
