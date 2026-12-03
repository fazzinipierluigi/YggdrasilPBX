//! Pianificatore dei backup (§6.3 della spec): come `nightly.rs`, un task
//! che dorme fino alla prossima `ora` locale (al massimo un'ora per volta,
//! così rilegge le impostazioni) e si ferma con lo spegnimento del servizio.
//!
//! Cambio d'ora: l'ora si converte con la disambiguazione `compatible` di
//! `jiff` (ora inesistente: l'istante dopo il salto; ora doppia: la prima).
//! Un backup pianificato non riparte nella stessa giornata locale di uno già
//! riuscito.

use std::path::Path;
use std::sync::Arc;

use jiff::civil::{Date, Time};
use jiff::{SignedDuration, Timestamp, ToSpan, Zoned};
use tokio_util::sync::CancellationToken;
use yggdrasil_db::MongoContext;

use super::archive::is_valid_name;
use super::manifest::BackupKind;
use super::ops::{BackupCtx, BackupError, BackupShared, run_backup};
use super::settings::{self, Outcome};

/// Attesa massima fra due controlli: le impostazioni si rileggono almeno
/// ogni minuto (attivare i backup o cambiare l'ora vale subito), e un
/// orologio spostato ritarda il backup al più di tanto.
const CHECK_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// Attesa fra due tentativi di costruire il contesto dei backup.
const RETRY_CONTEXT: SignedDuration = SignedDuration::from_secs(60);
/// Utente dell'audit dei backup pianificati.
pub const SCHEDULER_USER: &str = "pianificatore";

/// Il primo istante dopo `now` in cui l'orologio locale (fuso di `now`)
/// segna `ora`, con la disambiguazione `compatible`.
pub fn next_run(now: &Zoned, ora: Time) -> Zoned {
    let at = |date: Date| {
        now.time_zone()
            .to_ambiguous_zoned(date.to_datetime(ora))
            .compatible()
            .ok()
    };
    at(now.date())
        .filter(|run| run > now)
        .or_else(|| now.date().tomorrow().ok().and_then(at))
        .unwrap_or_else(|| now.saturating_add(24.hours()))
}

/// Come [`next_run`], ma salta la giornata locale in cui c'è già un backup
/// pianificato riuscito (`last_success`).
pub fn next_due(now: &Zoned, ora: Time, last_success: Option<Timestamp>) -> Zoned {
    let run = next_run(now, ora);
    let done_that_day = last_success
        .map(|at| at.to_zoned(now.time_zone().clone()).date() == run.date())
        .unwrap_or(false);
    if done_that_day {
        // Dalla fine di quella giornata: la prossima `ora` è il giorno dopo.
        let end = run
            .date()
            .tomorrow()
            .ok()
            .and_then(|d| d.to_zoned(now.time_zone().clone()).ok());
        match end {
            Some(midnight) => next_run(&midnight.saturating_sub(1.nanosecond()), ora),
            None => run.saturating_add(24.hours()),
        }
    } else {
        run
    }
}

/// Istante dell'ultimo backup pianificato riuscito: il più recente fra
/// l'esito registrato (se di un pianificato) e i file pianificati nella
/// cartella (l'ora UTC è nel nome).
pub fn last_scheduled_success(dir: &Path, outcome: Option<&Outcome>) -> Option<Timestamp> {
    let from_outcome = outcome
        .filter(|o| {
            o.riuscito
                && o.file
                    .as_deref()
                    .is_some_and(|f| f.ends_with("-pianificato.yggbak"))
        })
        .map(|o| o.at);
    let from_files = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| is_valid_name(name) && name.ends_with("-pianificato.yggbak"))
        .filter_map(|name| timestamp_of(&name))
        .max();
    from_outcome.max(from_files)
}

/// C'è almeno un backup valido nella cartella? Cartella assente o illeggibile:
/// no. Non crea nulla.
pub fn dir_has_backups(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .any(|name| is_valid_name(&name))
}

/// Istante UTC scritto nel nome di un backup valido.
pub fn timestamp_of(name: &str) -> Option<Timestamp> {
    let stamp = name.strip_prefix("yggdrasil-")?.get(..15)?;
    let civil = jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", stamp).ok()?;
    civil
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()
        .map(|z| z.timestamp())
}

/// Un giro del pianificatore: esegue il backup se un'`ora` è caduta fra
/// `checked` (il controllo precedente) e adesso; restituisce l'attesa fino
/// al prossimo controllo e aggiorna `checked`.
async fn tick(ctx: &BackupCtx, checked: &mut Zoned) -> SignedDuration {
    let now = Zoned::now();
    let (settings, state) = match settings::load(&ctx.mongo.control()).await {
        Ok(loaded) => loaded,
        Err(error) => {
            tracing::warn!("impostazioni dei backup non lette: {error}");
            return CHECK_EVERY;
        }
    };
    let Some(ora) = settings.time().filter(|_| settings.pianificato) else {
        *checked = now;
        return CHECK_EVERY;
    };
    let last = last_scheduled_success(&ctx.dir, state.ultimo_esito.as_ref());
    let due = next_due(checked, ora, last);
    if due.timestamp() <= now.timestamp() {
        tracing::info!("backup pianificato");
        match run_backup(ctx, BackupKind::Scheduled).await {
            Ok(done) => {
                tracing::info!(file = %done.name, dimensione = done.size, "backup pianificato riuscito");
                // Audit come per il backup manuale, con il pianificatore
                // come utente e senza IP.
                if let Err(error) = crate::services::platform_audit::record(
                    &ctx.mongo.control(),
                    SCHEDULER_USER,
                    crate::services::platform_audit::BACKUP_RUN,
                    &done.name,
                    None,
                )
                .await
                {
                    tracing::warn!("audit del backup pianificato non scritto: {error:?}");
                }
            }
            Err(BackupError::Busy) => {
                tracing::warn!("backup pianificato saltato: backup o ripristino già in corso")
            }
            Err(error) => tracing::error!("backup pianificato fallito: {error}"),
        }
        *checked = now;
        return SignedDuration::ZERO;
    }
    *checked = now;
    due.timestamp()
        .duration_since(Timestamp::now())
        .min(CHECK_EVERY)
        .max(SignedDuration::from_secs(1))
}

/// Esegue i backup pianificati finché `shutdown` non viene cancellato. Un
/// errore resta nel log (e nell'esito) e non ferma il task. Se il contesto
/// non si costruisce (primo avvio, prima del setup) si riprova a ogni giro,
/// ogni [`RETRY_CONTEXT`]: dopo il setup i backup partono senza riavvio.
pub async fn run_backup_scheduler(
    backup: BackupShared,
    mongo: Arc<MongoContext>,
    shutdown: CancellationToken,
) {
    let mut checked = Zoned::now();
    let mut reported = false;
    loop {
        // Impostazioni prima del contesto: da spenti non si crea né la
        // cartella né la chiave (i backup interni sono opzionali).
        match settings::load(&mongo.control()).await {
            Ok((settings, _)) if !settings.pianificato => {
                checked = Zoned::now();
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
                }
                continue;
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("impostazioni dei backup non lette: {error}");
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
                }
                continue;
            }
        }
        let wait = match backup.ctx(&mongo).await {
            Ok(ctx) => {
                if reported {
                    tracing::info!("backup disponibili");
                    reported = false;
                }
                tick(&ctx, &mut checked).await
            }
            Err(error) => {
                // Una volta sola nel log, non a ogni tentativo.
                if !reported {
                    tracing::warn!("backup non ancora disponibili, si riprova: {error}");
                    reported = true;
                }
                RETRY_CONTEXT
            }
        };
        let wait =
            std::time::Duration::try_from(wait).unwrap_or(std::time::Duration::from_secs(60));
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Zoned {
        text.parse().unwrap()
    }

    fn ora(text: &str) -> Time {
        text.parse().unwrap()
    }

    #[test]
    fn dir_has_backups_ignores_missing_dir_and_foreign_files() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!dir_has_backups(&tmp.path().join("assente")));
        assert!(!dir_has_backups(tmp.path()));
        std::fs::write(tmp.path().join("note.txt"), b"x").unwrap();
        assert!(!dir_has_backups(tmp.path()));
        std::fs::write(
            tmp.path().join("yggdrasil-20251202-023000-manuale.yggbak"),
            b"x",
        )
        .unwrap();
        assert!(dir_has_backups(tmp.path()));
    }

    #[test]
    fn next_run_on_spring_forward_day_runs_once_after_the_gap() {
        // 2026-03-29, Europe/Rome: dalle 02:00 si passa alle 03:00.
        let first = next_run(&at("2026-03-29T01:00:00+01:00[Europe/Rome]"), ora("02:30"));
        assert_eq!(first, at("2026-03-29T03:30:00+02:00[Europe/Rome]"));
        let second = next_run(&first, ora("02:30"));
        assert_eq!(second, at("2026-03-30T02:30:00+02:00[Europe/Rome]"));
        // Dopo il salto, ma prima dell'istante corrispondente: lo stesso.
        assert_eq!(
            next_run(&at("2026-03-29T03:10:00+02:00[Europe/Rome]"), ora("02:30")),
            first
        );
    }

    #[test]
    fn next_run_on_fall_back_day_runs_once() {
        // 2026-10-25, Europe/Rome: le 02:30 esistono due volte.
        let first = next_run(&at("2026-10-25T01:00:00+02:00[Europe/Rome]"), ora("02:30"));
        assert_eq!(first, at("2026-10-25T02:30:00+02:00[Europe/Rome]"));
        let tomorrow = at("2026-10-26T02:30:00+01:00[Europe/Rome]");
        assert_eq!(next_run(&first, ora("02:30")), tomorrow);
        // Alla seconda 02:30 (un'ora dopo) non si riparte.
        assert_eq!(
            next_run(&at("2026-10-25T02:30:00+01:00[Europe/Rome]"), ora("02:30")),
            tomorrow
        );
        assert_eq!(
            next_due(
                &at("2026-10-25T02:10:00+01:00[Europe/Rome]"),
                ora("02:30"),
                Some(first.timestamp())
            ),
            tomorrow
        );
    }

    #[test]
    fn next_run_after_todays_success_is_tomorrow() {
        let now = at("2026-12-02T10:00:00+01:00[Europe/Rome]");
        let success = at("2026-12-02T02:30:05+01:00[Europe/Rome]").timestamp();
        // L'ora spostata al pomeriggio dopo il backup di stanotte.
        assert_eq!(
            next_due(&now, ora("14:00"), Some(success)),
            at("2026-12-03T14:00:00+01:00[Europe/Rome]")
        );
        // Senza un backup riuscito oggi: oggi stesso.
        assert_eq!(
            next_due(&now, ora("14:00"), None),
            at("2026-12-02T14:00:00+01:00[Europe/Rome]")
        );
        let yesterday = at("2026-12-01T02:30:00+01:00[Europe/Rome]").timestamp();
        assert_eq!(
            next_due(&now, ora("14:00"), Some(yesterday)),
            at("2026-12-02T14:00:00+01:00[Europe/Rome]")
        );
    }

    #[test]
    fn last_success_comes_from_outcome_and_file_names() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(last_scheduled_success(dir.path(), None), None);
        std::fs::write(
            dir.path()
                .join("yggdrasil-20261201-013000-pianificato.yggbak"),
            b"x",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("yggdrasil-20261202-013000-manuale.yggbak"),
            b"x",
        )
        .unwrap();
        let from_file: Timestamp = "2026-12-01T01:30:00Z".parse().unwrap();
        assert_eq!(last_scheduled_success(dir.path(), None), Some(from_file));
        let outcome = Outcome {
            at: "2026-12-02T01:30:00Z".parse().unwrap(),
            riuscito: true,
            durata_ms: 10,
            dimensione: Some(1),
            file: Some("yggdrasil-20261202-013000-pianificato.yggbak".into()),
            errore: None,
        };
        assert_eq!(
            last_scheduled_success(dir.path(), Some(&outcome)),
            Some(outcome.at)
        );
        let failed = Outcome {
            riuscito: false,
            ..outcome
        };
        assert_eq!(
            last_scheduled_success(dir.path(), Some(&failed)),
            Some(from_file)
        );
    }
}
