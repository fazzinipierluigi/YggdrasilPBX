//! Backend delle server function di parcheggio, paging e filtro segretaria
//! (`yggdrasil_ui::server::call_services`): controllo d'accesso sul tenant
//! dell'argomento, poi i servizi delle API REST (`services::parking`,
//! `services::paging`, `services::secretary`). Qui si traducono solo i
//! moduli e gli errori.

use crate::services::cdr::shown_number;
use crate::services::{
    ServiceError, classes, extensions as extension_service, paging, parking, secretary,
};
use crate::tenant::TenantContext;
use crate::ui_call_apps::{app_error, choices, from_form, non_empty, parse_payload, to_form};
use crate::ui_cdr::PERSONAL_DATA_LETTURA;
use crate::ui_extensions::{EXTENSIONS_ELENCO, EXTENSIONS_SCRITTURA};
use crate::ui_manage::{
    Entity, also_allowed, fail, redirect_to, rejected_field, tenant_call, with_status,
};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::page_group::{AutoAnswer, PageGroup, PageMode};
use yggdrasil_telephony::parking::{ParkState, ParkTimeout, ParkingLot};
use yggdrasil_telephony::secretary_filter::{FilterExit, FilterStrategy, SecretaryFilter};
use yggdrasil_ui::call_apps::{
    count_label, filter_form_errors, lot_form_errors, page_form_errors, page_mode_label,
    slot_range_label,
};
use yggdrasil_ui::server::{
    self as ui, CallAppRow, CallServicesBackend, DestinationChoices, DestinationOption,
    ManageError, ManageFuture, PageGroupChoices, PageGroupForm, ParkingLiveView, ParkingLotForm,
    ParkingSlotRow, RuleDestination, SecretaryFilterForm, SecretaryFilterView,
};

const fn permission(module: Module, level: Level) -> RequiredPermission {
    RequiredPermission { module, level }
}

pub const PARKING_ELENCO: RequiredPermission = permission(Module::Parking, Level::Elenco);
pub const PARKING_SCRITTURA: RequiredPermission = permission(Module::Parking, Level::Scrittura);
pub const PAGING_ELENCO: RequiredPermission = permission(Module::Paging, Level::Elenco);
pub const PAGING_SCRITTURA: RequiredPermission = permission(Module::Paging, Level::Scrittura);

pub const BACKEND: CallServicesBackend = CallServicesBackend {
    parking_lots_list,
    parking_lot_get,
    parking_lot_options,
    parking_lot_save,
    parking_lot_delete,
    parking_live,
    page_groups_list,
    page_group_get,
    page_group_options,
    page_group_save,
    page_group_delete,
    secretary_filter_get,
    secretary_filter_save,
    secretary_filter_clear,
    secretary_filter_set_active,
};

/// Errore dei servizi: gli slot occupati per nome (`slot 704` → `704`),
/// Asterisk giù con il messaggio del filtro, il resto come per le altre
/// applicazioni di chiamata.
fn service_error(error: ServiceError, field: &'static str) -> ManageError {
    let status = error.status();
    match &error {
        ServiceError::InUse { by } => {
            let slots: Option<Vec<&str>> =
                by.iter().map(|name| name.strip_prefix("slot ")).collect();
            match slots {
                Some(slots) => with_status(
                    status,
                    ManageError::with_params(None, ui::SLOTS_IN_USE, &slots),
                ),
                None => app_error(error, field),
            }
        }
        ServiceError::Unavailable { .. } => {
            with_status(status, ManageError::general(ui::FILTER_ASTERISK_DOWN))
        }
        _ => app_error(error, field),
    }
}

/// Il primo errore di validazione condivisa, sul suo campo.
fn first_rejected(errors: Vec<(&'static str, &'static str)>) -> Result<(), ManageError> {
    match errors.first() {
        Some((field, message)) => Err(rejected_field(field, message)),
        None => Ok(()),
    }
}

fn hangup() -> RuleDestination {
    RuleDestination {
        kind: "hangup".to_string(),
        number: String::new(),
        priority: None,
    }
}

// --- Parcheggio ------------------------------------------------------------

fn lot_form(lot: &ParkingLot) -> ParkingLotForm {
    let (return_to_parker, on_timeout) = match &lot.on_timeout {
        ParkTimeout::ReturnToParker => (true, hangup()),
        ParkTimeout::Destination(destination) => (false, to_form(destination)),
    };
    ParkingLotForm {
        name: lot.name.clone(),
        number: lot.number.clone(),
        first_slot: lot.first_slot,
        slot_count: u32::from(lot.slot_count),
        timeout_s: lot.timeout_s,
        return_to_parker,
        on_timeout,
        fallback: to_form(&lot.fallback),
        music_class: lot.music_class.clone().unwrap_or_default(),
        announce_slot: lot.announce_slot,
    }
}

fn parking_lots_list(tenant: String) -> ManageFuture<Vec<CallAppRow>> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PARKING_ELENCO).await?;
        let lots = parking::list(&state, &context)
            .await
            .map_err(|error| service_error(error, "name"))?;
        Ok(lots
            .into_iter()
            .map(|lot| CallAppRow {
                summary: format!(
                    "Slot {} · timeout {} s",
                    slot_range_label(lot.first_slot, u32::from(lot.slot_count)),
                    lot.timeout_s
                ),
                number: lot.number,
                name: lot.name,
            })
            .collect())
    })
}

fn parking_lot_get(tenant: String, name: String) -> ManageFuture<Option<ParkingLotForm>> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PARKING_ELENCO).await?;
        match parking::get(&state, &context, &name).await {
            Ok(lot) => Ok(Some(lot_form(&lot))),
            Err(ServiceError::NotFound) => Ok(None),
            Err(error) => Err(service_error(error, "name")),
        }
    })
}

fn parking_lot_options(tenant: String) -> ManageFuture<DestinationChoices> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PARKING_SCRITTURA).await?;
        choices(&state, &context).await
    })
}

fn lot_input(form: ParkingLotForm) -> Result<(String, parking::ParkingLotInput), ManageError> {
    first_rejected(lot_form_errors(
        form.first_slot,
        form.slot_count,
        form.timeout_s,
    ))?;
    let slot_count = u8::try_from(form.slot_count)
        .map_err(|_| rejected_field("slot_count", ui::INVALID_SLOT_COUNT))?;
    let on_timeout = if form.return_to_parker {
        ParkTimeout::ReturnToParker
    } else {
        ParkTimeout::Destination(from_form(&form.on_timeout, "on_timeout")?)
    };
    let input = parking::ParkingLotInput {
        number: form.number.trim().to_string(),
        first_slot: form.first_slot,
        slot_count,
        timeout_s: Some(form.timeout_s),
        on_timeout,
        fallback: from_form(&form.fallback, "fallback")?,
        music_class: non_empty(form.music_class),
        announce_slot: Some(form.announce_slot),
    };
    Ok((form.name.trim().to_string(), input))
}

fn parking_lot_save(tenant: String, creating: bool, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PARKING_SCRITTURA).await?;
        let (name, input) = lot_input(parse_payload(&payload)?)?;
        if creating {
            parking::create(&state, &context, &name, input)
                .await
                .map(|_| ())
        } else {
            parking::update(&state, &context, &name, input).await
        }
        .map_err(|error| service_error(error, "fallback"))?;
        redirect_to(&format!(
            "/{}/admin/parking/{name}?salvato=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn parking_lot_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PARKING_SCRITTURA).await?;
        parking::delete(&state, &context, &name)
            .await
            .map_err(|error| service_error(error, "name"))?;
        redirect_to(&format!(
            "/{}/admin/parking?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn state_value(state: ParkState) -> &'static str {
    match state {
        ParkState::Reserved => "reserved",
        ParkState::Parked => "parked",
        ParkState::Connected => "connected",
    }
}

/// Ogni slot del lotto: quelli occupati dalla vista dal vivo del servizio,
/// gli altri liberi.
fn parking_live(tenant: String, name: String) -> ManageFuture<ParkingLiveView> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PARKING_ELENCO).await?;
        let numbers_visible =
            also_allowed(&state, context.slug.as_str(), PERSONAL_DATA_LETTURA).await;
        let bad = |error| service_error(error, "name");
        let lot = parking::get(&state, &context, &name).await.map_err(bad)?;
        let live = parking::live(&state, &context, &name, numbers_visible)
            .await
            .map_err(bad)?;
        let slots = lot
            .slots()
            .map(
                |slot| match live.slots.iter().find(|busy| busy.slot == slot) {
                    Some(busy) => ParkingSlotRow {
                        slot,
                        state: state_value(busy.state).to_string(),
                        caller: busy.caller.clone(),
                        parked_by: busy.parked_by.clone(),
                        parked_s: busy.parked_s,
                        remaining_s: busy.remaining_s,
                    },
                    None => ParkingSlotRow {
                        slot,
                        state: "free".to_string(),
                        caller: None,
                        parked_by: None,
                        parked_s: 0,
                        remaining_s: None,
                    },
                },
            )
            .collect();
        Ok(ParkingLiveView {
            timeout_s: live.timeout_s,
            slots,
        })
    })
}

// --- Paging ----------------------------------------------------------------

fn mode_value(mode: PageMode) -> &'static str {
    match mode {
        PageMode::OneWay => "one_way",
        PageMode::TwoWay => "two_way",
    }
}

fn auto_answer_value(answer: AutoAnswer) -> &'static str {
    match answer {
        AutoAnswer::Auto => "auto",
        AutoAnswer::CallInfo => "call_info",
        AutoAnswer::AlertInfo => "alert_info",
        AutoAnswer::Intercom => "intercom",
        AutoAnswer::None => "none",
    }
}

fn group_form(group: &PageGroup) -> PageGroupForm {
    PageGroupForm {
        name: group.name.clone(),
        number: group.number.clone(),
        members: group.members.clone(),
        mode: mode_value(group.mode).to_string(),
        skip_busy: group.skip_busy,
        auto_answer: auto_answer_value(group.auto_answer).to_string(),
        max_seconds: group.max_seconds,
        allowed_classes: group.allowed_classes.clone(),
    }
}

fn page_groups_list(tenant: String) -> ManageFuture<Vec<CallAppRow>> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PAGING_ELENCO).await?;
        let groups = paging::list(&state, &context)
            .await
            .map_err(|error| service_error(error, "name"))?;
        Ok(groups
            .into_iter()
            .map(|group| CallAppRow {
                summary: format!(
                    "{} · {}",
                    count_label(group.members.len(), "membro", "membri"),
                    page_mode_label(mode_value(group.mode))
                ),
                number: group.number,
                name: group.name,
            })
            .collect())
    })
}

fn page_group_get(tenant: String, name: String) -> ManageFuture<Option<PageGroupForm>> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PAGING_ELENCO).await?;
        match paging::get(&state, &context, &name).await {
            Ok(group) => Ok(Some(group_form(&group))),
            Err(ServiceError::NotFound) => Ok(None),
            Err(error) => Err(service_error(error, "name")),
        }
    })
}

fn page_group_options(tenant: String) -> ManageFuture<PageGroupChoices> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PAGING_SCRITTURA).await?;
        let bad = |error| fail(error, Entity::Settings);
        let extensions = if also_allowed(&state, context.slug.as_str(), EXTENSIONS_ELENCO).await {
            let rows = extension_service::list_extensions(&state, &context)
                .await
                .map_err(bad)?;
            Some(
                rows.into_iter()
                    .map(|row| DestinationOption {
                        number: row.number,
                        display_name: row.display_name,
                    })
                    .collect(),
            )
        } else {
            None
        };
        let classes = classes::list(&state, &context)
            .await
            .map_err(bad)?
            .into_iter()
            .map(|class| class.name)
            .collect();
        Ok(PageGroupChoices {
            extensions,
            classes,
        })
    })
}

fn group_input(form: PageGroupForm) -> Result<(String, paging::PageGroupInput), ManageError> {
    let members: Vec<String> = form
        .members
        .iter()
        .map(|member| member.trim().to_string())
        .filter(|member| !member.is_empty())
        .collect();
    first_rejected(page_form_errors(members.len(), form.max_seconds))?;
    let mode = match form.mode.as_str() {
        "one_way" => PageMode::OneWay,
        "two_way" => PageMode::TwoWay,
        _ => return Err(rejected_field("payload", ui::INVALID_CALL_APP)),
    };
    let auto_answer = match form.auto_answer.as_str() {
        "auto" => AutoAnswer::Auto,
        "call_info" => AutoAnswer::CallInfo,
        "alert_info" => AutoAnswer::AlertInfo,
        "intercom" => AutoAnswer::Intercom,
        "none" => AutoAnswer::None,
        _ => return Err(rejected_field("payload", ui::INVALID_CALL_APP)),
    };
    let input = paging::PageGroupInput {
        number: form.number.trim().to_string(),
        members,
        mode: Some(mode),
        skip_busy: Some(form.skip_busy),
        auto_answer: Some(auto_answer),
        max_seconds: Some(form.max_seconds),
        allowed_classes: form.allowed_classes,
    };
    Ok((form.name.trim().to_string(), input))
}

fn page_group_save(tenant: String, creating: bool, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PAGING_SCRITTURA).await?;
        let (name, input) = group_input(parse_payload(&payload)?)?;
        if creating {
            paging::create(&state, &context, &name, input)
                .await
                .map(|_| ())
        } else {
            paging::update(&state, &context, &name, input).await
        }
        .map_err(|error| service_error(error, "members"))?;
        redirect_to(&format!(
            "/{}/admin/paging/{name}?salvato=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn page_group_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, PAGING_SCRITTURA).await?;
        paging::delete(&state, &context, &name)
            .await
            .map_err(|error| service_error(error, "name"))?;
        redirect_to(&format!(
            "/{}/admin/paging?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Filtro segretaria -----------------------------------------------------

/// I numeri che passano come li vede l'utente: completi con
/// `PersonalData: Lettura`, altrimenti censurati come nel registro chiamate.
async fn shown_pass_numbers(
    context: &TenantContext,
    numbers: &[String],
    visible: bool,
) -> Result<Vec<String>, ManageError> {
    if visible || numbers.is_empty() {
        return Ok(numbers.to_vec());
    }
    let country = yggdrasil_telephony::settings::get_settings(&context.db)
        .await
        .map_err(|error| fail(ServiceError::internal(error), Entity::Extension))?
        .default_country;
    Ok(numbers
        .iter()
        .map(|number| {
            // Un pattern (`_0331X.`) non è un numero: censurarlo come tale
            // mostrerebbe cifre inventate.
            if number.starts_with('_') {
                MASKED_PATTERN.to_string()
            } else {
                shown_number(&normalize(number, &country), false)
            }
        })
        .collect())
}

/// Un pattern dei numeri che passano, nascosto.
const MASKED_PATTERN: &str = "pattern nascosto";

fn filter_form(filter: &SecretaryFilter, pass_numbers: Vec<String>) -> SecretaryFilterForm {
    let (no_answer, destination) = match &filter.no_answer {
        FilterExit::RingTarget => ("ring_target", hangup()),
        FilterExit::Destination(destination) => ("destination", to_form(destination)),
        FilterExit::Hangup => ("hangup", hangup()),
    };
    SecretaryFilterForm {
        secretaries: filter.secretaries.clone(),
        strategy: match filter.strategy {
            FilterStrategy::RingAll => "ring_all",
            FilterStrategy::Ordered => "ordered",
        }
        .to_string(),
        ring_seconds: u32::from(filter.ring_seconds),
        pass_numbers,
        pass_extensions: filter.pass_extensions.clone(),
        no_answer: no_answer.to_string(),
        destination,
    }
}

fn secretary_filter_get(tenant: String, number: String) -> ManageFuture<SecretaryFilterView> {
    Box::pin(async move {
        // Come il follow-me: leggibile con `Extensions: Elenco`.
        let (state, context) = tenant_call(&tenant, EXTENSIONS_ELENCO).await?;
        let numbers_visible =
            also_allowed(&state, context.slug.as_str(), PERSONAL_DATA_LETTURA).await;
        let Some(filter) = secretary::get(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?
        else {
            return Ok(SecretaryFilterView {
                form: None,
                active: false,
                numbers_visible,
            });
        };
        let pass_numbers =
            shown_pass_numbers(&context, &filter.pass_numbers, numbers_visible).await?;
        Ok(SecretaryFilterView {
            form: Some(filter_form(&filter, pass_numbers)),
            active: filter.active_copy,
            numbers_visible,
        })
    })
}

fn trimmed(values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn secretary_filter_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        let form: SecretaryFilterForm = parse_payload(&payload)?;
        let secretaries = trimmed(&form.secretaries);
        first_rejected(filter_form_errors(secretaries.len(), form.ring_seconds))?;
        let ring_seconds = u8::try_from(form.ring_seconds)
            .map_err(|_| rejected_field("ring_seconds", ui::INVALID_FILTER_RING))?;
        let strategy = match form.strategy.as_str() {
            "ring_all" => FilterStrategy::RingAll,
            "ordered" => FilterStrategy::Ordered,
            _ => return Err(rejected_field("payload", ui::INVALID_CALL_APP)),
        };
        let no_answer = match form.no_answer.as_str() {
            "ring_target" => FilterExit::RingTarget,
            "hangup" => FilterExit::Hangup,
            "destination" => FilterExit::Destination(from_form(&form.destination, "no_answer")?),
            _ => return Err(rejected_field("no_answer", ui::INVALID_CALL_APP)),
        };
        // Chi non vede i numeri completi non li riscrive: restano quelli
        // salvati.
        let pass_numbers =
            if also_allowed(&state, context.slug.as_str(), PERSONAL_DATA_LETTURA).await {
                trimmed(&form.pass_numbers)
            } else {
                secretary::get(&state, &context, &number)
                    .await
                    .map_err(|error| fail(error, Entity::Extension))?
                    .map(|current| current.pass_numbers)
                    .unwrap_or_default()
            };
        let input = secretary::SecretaryFilterInput {
            secretaries,
            strategy,
            ring_seconds: Some(ring_seconds),
            pass_numbers,
            pass_extensions: trimmed(&form.pass_extensions),
            no_answer,
        };
        secretary::set(&state, &context, &number, Some(input.into_filter(&number)))
            .await
            .map_err(|error| service_error(error, "no_answer"))?;
        redirect_to(&format!(
            "/{}/admin/extensions/{number}?filtro=salvato#filtro-segretaria",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn secretary_filter_clear(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        secretary::set(&state, &context, &number, None)
            .await
            .map_err(|error| service_error(error, "secretaries"))?;
        redirect_to(&format!(
            "/{}/admin/extensions/{number}?filtro=tolto#filtro-segretaria",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn secretary_filter_set_active(tenant: String, number: String, active: bool) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        secretary::toggle(&state, &context, &number, active)
            .await
            .map_err(|error| service_error(error, "active"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::route::{Destination, DestinationKind};

    fn destination(kind: DestinationKind, number: &str) -> Destination {
        Destination::new(kind, number)
    }

    #[test]
    fn a_lot_round_trips_through_the_form() {
        let mut lot = ParkingLot::new(
            "principale",
            "700",
            701,
            10,
            destination(DestinationKind::Extension, "100"),
        );
        lot.on_timeout = ParkTimeout::Destination(destination(DestinationKind::Queue, "800"));
        lot.music_class = Some("jazz".to_string());
        let form = lot_form(&lot);
        assert!(!form.return_to_parker);
        assert_eq!(form.on_timeout.kind, "queue");
        let (name, input) = lot_input(form).unwrap();
        assert_eq!(name, "principale");
        assert_eq!(input.slot_count, 10);
        assert_eq!(input.on_timeout, lot.on_timeout);
        assert_eq!(input.music_class.as_deref(), Some("jazz"));
    }

    #[test]
    fn a_group_round_trips_through_the_form() {
        let mut group = PageGroup::new("tutti", "790", vec!["100".to_string()]);
        group.mode = PageMode::TwoWay;
        group.auto_answer = AutoAnswer::Intercom;
        let (_, input) = group_input(group_form(&group)).unwrap();
        assert_eq!(input.mode, Some(PageMode::TwoWay));
        assert_eq!(input.auto_answer, Some(AutoAnswer::Intercom));
        assert_eq!(input.members, vec!["100".to_string()]);
    }
}

// Accessi dichiarati delle pagine e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "ui.parking_list", route: "GET /{tenant}/admin/parking" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "ui.parking_new", route: "GET /{tenant}/admin/parking/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "ui.parking_detail", route: "GET /{tenant}/admin/parking/{name}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Elenco, operation: "ui.paging_list", route: "GET /{tenant}/admin/paging" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Scrittura, operation: "ui.paging_new", route: "GET /{tenant}/admin/paging/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Elenco, operation: "ui.paging_detail", route: "GET /{tenant}/admin/paging/{name}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "ui.manage.parking_lots_list", route: "POST /api/parking_lots_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "ui.manage.parking_lot_get", route: "POST /api/parking_lot_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "ui.manage.parking_lot_options", route: "POST /api/parking_lot_options" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "ui.manage.parking_lot_save", route: "POST /api/parking_lot_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "ui.manage.parking_lot_delete", route: "POST /api/parking_lot_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "ui.manage.parking_live", route: "POST /api/parking_live" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Elenco, operation: "ui.manage.page_groups_list", route: "POST /api/page_groups_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Elenco, operation: "ui.manage.page_group_get", route: "POST /api/page_group_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Scrittura, operation: "ui.manage.page_group_options", route: "POST /api/page_group_options" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Scrittura, operation: "ui.manage.page_group_save", route: "POST /api/page_group_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Paging, level: Level::Scrittura, operation: "ui.manage.page_group_delete", route: "POST /api/page_group_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "ui.manage.secretary_filter_get", route: "POST /api/secretary_filter_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.secretary_filter_save", route: "POST /api/secretary_filter_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.secretary_filter_clear", route: "POST /api/secretary_filter_clear" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.secretary_filter_set_active", route: "POST /api/secretary_filter_set_active" }
}
