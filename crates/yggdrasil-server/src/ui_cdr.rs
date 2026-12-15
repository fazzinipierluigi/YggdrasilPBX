//! Backend delle server function del registro chiamate e delle impostazioni
//! del tenant (`yggdrasil_ui::server::cdr`): permessi, filtri dal modulo
//! (date nel fuso di sistema), record già censurati dallo strato di servizio
//! ([`crate::services::cdr`]) convertiti nelle righe della UI.

use crate::services::cdr::{self as service, CdrResult};
use crate::tenant::TenantContext;
use crate::ui_manage::{Entity, TenantGuard, fail, rejected_field, tenant_guard};
use mongodb::bson::DateTime;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_auth::{PathView, cdr_path_view, clear_cdr_path_view, set_cdr_path_view};
use yggdrasil_telephony::cdr::country::{countries, country_name};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::CdrFilter;
use yggdrasil_telephony::settings::{DefaultPathView, TenantSettings};
use yggdrasil_ui::server::{
    self as ui, CdrPage, CdrPartyRow, CdrQuery, CdrRow, CdrStepRow, CdrViewSettings, ManageError,
    ManageFuture, PathViewChoice, TenantSettingsForm, direction_label, outcome_label,
};

pub const CDR_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Cdr,
    level: Level::Lettura,
};

pub const CDR_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Cdr,
    level: Level::Scrittura,
};

/// Numeri esterni completi e ricerca per numero esterno.
pub const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

pub(crate) const DIRECTIONS: [Direction; 3] =
    [Direction::Inbound, Direction::Outbound, Direction::Internal];
pub(crate) const OUTCOMES: [OutcomeKind; 6] = [
    OutcomeKind::Answered,
    OutcomeKind::NoAnswer,
    OutcomeKind::Busy,
    OutcomeKind::LostInQueue,
    OutcomeKind::Failed,
    OutcomeKind::Interrupted,
];

pub fn cdr_search(tenant: String, query: CdrQuery) -> ManageFuture<CdrPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        let user_id = guard.user_id().to_string();
        let (state, context) = (&guard.state, &guard.ctx);
        let numbers_visible = guard.allowed(PERSONAL_DATA_LETTURA);
        let contacts_visible = guard.allowed(crate::ui_contacts::CONTACTS_LETTURA);
        let filter = filter(&query)?;
        let user_choice = user_view(context, &user_id).await?;
        let CdrResult {
            records,
            has_more,
            settings,
        } = service::search(state, context, filter, query.page, numbers_visible)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        let view = CdrViewSettings {
            tenant_default: tenant_view(settings.cdr_default_path_view),
            user_choice,
        }
        .effective();
        let timezone = jiff::tz::TimeZone::system();
        Ok(CdrPage {
            rows: records
                .into_iter()
                .map(|record| row(record, &timezone, contacts_visible))
                .collect(),
            page: query.page,
            has_more,
            view,
            numbers_visible,
        })
    })
}

/// Scelta della vista dell'utente (`None`: segue il tenant).
async fn user_view(
    context: &TenantContext,
    user_id: &str,
) -> Result<Option<PathViewChoice>, ManageError> {
    let view = cdr_path_view(&context.db, user_id).await.map_err(|error| {
        tracing::error!("lettura della vista del percorso: {error}");
        ManageError::general(ui::SERVICE_UNAVAILABLE)
    })?;
    Ok(view.map(|view| match view {
        PathView::Timeline => PathViewChoice::Timeline,
        PathView::Table => PathViewChoice::Table,
    }))
}

fn tenant_view(view: DefaultPathView) -> PathViewChoice {
    match view {
        DefaultPathView::Timeline => PathViewChoice::Timeline,
        DefaultPathView::Table => PathViewChoice::Table,
    }
}

/// Esito del salvataggio della scelta dell'utente (`false`: utente sparito).
fn saved_choice(outcome: Result<bool, yggdrasil_auth::AuthError>) -> Result<(), ManageError> {
    match outcome {
        Ok(true) => Ok(()),
        Ok(false) => Err(ManageError::general(ui::NOT_FOUND)),
        Err(error) => {
            tracing::error!("salvataggio della vista del percorso: {error}");
            Err(ManageError::general(ui::SERVICE_UNAVAILABLE))
        }
    }
}

pub fn cdr_set_view(tenant: String, view: PathViewChoice) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        let user_id = guard.user_id().to_string();
        let TenantGuard { ctx: context, .. } = guard;
        let view = match view {
            PathViewChoice::Timeline => PathView::Timeline,
            PathViewChoice::Table => PathView::Table,
        };
        saved_choice(set_cdr_path_view(&context.db, &user_id, view).await)
    })
}

pub fn cdr_clear_view(tenant: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        let user_id = guard.user_id().to_string();
        let TenantGuard { ctx: context, .. } = guard;
        saved_choice(clear_cdr_path_view(&context.db, &user_id).await)
    })
}

pub fn cdr_view_settings(tenant: String) -> ManageFuture<CdrViewSettings> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        let user_id = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let settings = service::settings_get(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        Ok(CdrViewSettings {
            tenant_default: tenant_view(settings.cdr_default_path_view),
            user_choice: user_view(&context, &user_id).await?,
        })
    })
}

pub fn cdr_set_default_view(tenant: String, view: PathViewChoice) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        let view = match view {
            PathViewChoice::Timeline => DefaultPathView::Timeline,
            PathViewChoice::Table => DefaultPathView::Table,
        };
        service::set_default_path_view(&state, &context, view)
            .await
            .map_err(|error| fail(error, Entity::Settings))
    })
}

pub fn tenant_settings_get(tenant: String) -> ManageFuture<TenantSettingsForm> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        let settings = service::settings_get(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        let mut countries: Vec<(String, String)> = countries()
            .iter()
            .map(|(code, name)| (code.to_string(), name.to_string()))
            .collect();
        countries.sort_by(|a, b| a.1.cmp(&b.1));
        Ok(TenantSettingsForm {
            retention_months: settings.cdr_retention_months,
            mask_external_names: settings.mask_external_names,
            default_country: settings.default_country,
            countries,
        })
    })
}

pub fn tenant_settings_update(tenant: String, form: TenantSettingsForm) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        // La vista predefinita, il fuso orario e la lingua non sono nel
        // modulo (usato anche dalla TUI): restano quelli salvati.
        let current = service::settings_get(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        let settings = TenantSettings {
            cdr_retention_months: form.retention_months,
            mask_external_names: form.mask_external_names,
            default_country: form.default_country,
            cdr_default_path_view: current.cdr_default_path_view,
            timezone: current.timezone,
            language: current.language,
            recording_retention_days: current.recording_retention_days,
            recording_announce_sound: current.recording_announce_sound,
        };
        service::settings_update(&state, &context, settings)
            .await
            .map_err(|error| fail(error, Entity::Settings))
    })
}

pub fn tenant_timezone_get(tenant: String) -> ManageFuture<String> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        Ok(service::settings_get(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Settings))?
            .timezone)
    })
}

pub fn tenant_timezone_set(tenant: String, timezone: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        service::set_timezone(&state, &context, timezone.trim())
            .await
            .map_err(|error| fail(error, Entity::Settings))
    })
}

/// Filtro del servizio dai campi del modulo. Il Paese predefinito e il
/// permesso sui numeri esterni li mette lo strato di servizio.
fn filter(query: &CdrQuery) -> Result<CdrFilter, ManageError> {
    cdr_filter(
        &query.number,
        &query.from,
        &query.to,
        &query.direction,
        &query.outcome,
    )
    .map_err(|field| match field {
        "from" | "to" => rejected_field(field, ui::INVALID_DATE),
        _ => rejected_field(field, ui::INVALID_VALUE),
    })
}

/// Filtro dello storico dai campi del pannello (ricerca ed esportazione);
/// l'errore è il campo non valido (`from`, `to`, `direction`, `outcome`).
/// Il Paese predefinito e il permesso sui numeri li mette il servizio.
pub(crate) fn cdr_filter(
    number: &str,
    from: &str,
    to: &str,
    direction: &str,
    outcome: &str,
) -> Result<CdrFilter, &'static str> {
    let number = number.trim();
    let from = day_start(from, false).map_err(|()| "from")?;
    let to = day_start(to, true).map_err(|()| "to")?;
    let direction =
        choice(direction, &DIRECTIONS, |d| d.as_storage_str()).map_err(|()| "direction")?;
    let outcome = choice(outcome, &OUTCOMES, |o| o.as_storage_str()).map_err(|()| "outcome")?;
    Ok(CdrFilter {
        number: (!number.is_empty()).then(|| number.to_string()),
        numbers_allowed: false,
        default_country: String::new(),
        from,
        to,
        direction,
        outcome,
        extension: None,
    })
}

/// Valore vuoto: nessun filtro; altrimenti uno dei valori ammessi.
pub(crate) fn choice<T: Copy>(
    value: &str,
    allowed: &[T],
    key: fn(T) -> &'static str,
) -> Result<Option<T>, ()> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    allowed
        .iter()
        .copied()
        .find(|item| key(*item) == value)
        .map(Some)
        .ok_or(())
}

/// Inizio del giorno `AAAA-MM-GG` nel fuso di sistema (del giorno dopo se
/// `following`, per un limite superiore esclusivo che comprende il giorno).
pub(crate) fn day_start(value: &str, following: bool) -> Result<Option<DateTime>, ()> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let mut date: jiff::civil::Date = value.parse().map_err(|_| ())?;
    if following {
        date = date.tomorrow().map_err(|_| ())?;
    }
    let start = date
        .to_zoned(jiff::tz::TimeZone::system())
        .and_then(|zoned| zoned.start_of_day())
        .map_err(|_| ())?;
    Ok(Some(DateTime::from_millis(
        start.timestamp().as_millisecond(),
    )))
}

/// Ora locale `AAAA-MM-GG hh:mm:ss` di un istante.
fn local_time(at: DateTime, timezone: &jiff::tz::TimeZone) -> String {
    match jiff::Timestamp::from_millisecond(at.timestamp_millis()) {
        Ok(timestamp) => timestamp
            .to_zoned(timezone.clone())
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string(),
        Err(_) => String::new(),
    }
}

/// Riga della UI da un record già censurato dallo strato di servizio.
fn row(record: CdrRecord, timezone: &jiff::tz::TimeZone, contacts_visible: bool) -> CdrRow {
    let country = [&record.caller, &record.callee]
        .into_iter()
        .filter(|party| party.kind == PartyKind::External)
        .find_map(|party| party.country.clone())
        .and_then(|code| country_name(&code).map(|name| (code, name.to_string())));
    CdrRow {
        id: record.id,
        started: local_time(record.started_at, timezone),
        caller: party(record.caller, contacts_visible),
        callee: party(record.callee, contacts_visible),
        country,
        talk_ms: record.talk_ms,
        total_ms: record.total_ms,
        direction: direction_label(record.direction.as_storage_str()),
        outcome: outcome_label(record.outcome.as_storage_str()),
        answered_by: record.answered_by,
        incomplete: record.incomplete,
        steps: record.steps.into_iter().map(step).collect(),
    }
}

/// Il link al contatto solo con `Contacts: Lettura` (spec §11): senza, l'id
/// non lascia il server.
fn party(party: Party, contacts_visible: bool) -> CdrPartyRow {
    CdrPartyRow {
        external: party.kind == PartyKind::External,
        number: party.number,
        name: party.name,
        contact: party.contact.filter(|_| contacts_visible),
    }
}

fn step(step: Step) -> CdrStepRow {
    CdrStepRow {
        offset_ms: step.offset_ms,
        external: step.subject_kind == PartyKind::External,
        kind: step.kind,
        subject: step.subject,
        outcome: step.outcome,
        duration_ms: step.duration_ms,
        detail: step.detail,
        from: step.from,
        name: step.name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_whole_and_the_end_is_included() {
        let from = day_start("2026-10-30", false).unwrap().unwrap();
        let to = day_start("2026-10-30", true).unwrap().unwrap();
        let hours = (to.timestamp_millis() - from.timestamp_millis()) / 3_600_000;
        // 23 o 25 nei giorni del cambio d'ora.
        assert!((23..=25).contains(&hours), "{hours}");
        assert_eq!(day_start(" ", false), Ok(None));
        assert_eq!(day_start("30/10/2026", false), Err(()));
        assert_eq!(day_start("2026-02-30", true), Err(()));
    }

    #[test]
    fn filter_values_are_the_stored_ones() {
        assert_eq!(
            choice("busy", &OUTCOMES, |o| o.as_storage_str()),
            Ok(Some(OutcomeKind::Busy))
        );
        assert_eq!(choice("", &DIRECTIONS, |d| d.as_storage_str()), Ok(None));
        assert_eq!(
            choice("Entrata", &DIRECTIONS, |d| d.as_storage_str()),
            Err(())
        );
        // Le etichette della UI coprono ogni valore salvato.
        for direction in DIRECTIONS {
            assert_ne!(
                direction_label(direction.as_storage_str()),
                direction.as_storage_str()
            );
        }
        for outcome in OUTCOMES {
            assert_ne!(
                outcome_label(outcome.as_storage_str()),
                outcome.as_storage_str()
            );
        }
    }
}
