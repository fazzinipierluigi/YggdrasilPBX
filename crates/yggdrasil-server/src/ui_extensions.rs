//! Backend delle server function delle pagine degli interni
//! (`yggdrasil_ui::server::extensions`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::extensions`]).
//!
//! La password SIP esce solo da [`extension_create`] e
//! [`extension_regenerate_password`]; non va mai nel log (`SipCredentials`
//! la oscura in `Debug`).

use crate::services::ServiceError;
use crate::services::extensions::{
    self as service, CreatedExtension, ExtensionChanges, ExtensionInfo, ExtensionOptions,
    NewExtension,
};
use crate::services::registration::{self, Registration, RegistrationStates};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{
    Entity, TenantGuard, fail, fail_delete, names_or_count, redirect_to, rejected_field,
    request_host, tenant_guard,
};
use crate::ui_queues::QUEUES_ELENCO;
use std::collections::HashMap;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::extension::{MobileForward, MobileMode, is_numeric_number};
use yggdrasil_telephony::sip_tls::Encryption;
use yggdrasil_ui::server::{
    CallsAvailability, ExtensionChoices, ExtensionDetail, ExtensionDevices, ExtensionInput,
    ExtensionList, ExtensionRow, ExtensionSettingsInput, ExtensionUsage, INVALID_CALLER_ID,
    INVALID_CAN_RECORD, INVALID_MAX_DEVICES, INVALID_MOBILE_DELAY, INVALID_MOBILE_MODE,
    LinkableUserView, LinkedUserView, MOBILE_AFTER, MOBILE_TOGETHER, ManageError, ManageFuture,
    MemberOption, RegistrationState, SIP_PORT, SipCredentials,
};

pub const EXTENSIONS_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::Extensions,
    level: Level::Elenco,
};
pub const EXTENSIONS_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Extensions,
    level: Level::Lettura,
};
pub const EXTENSIONS_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Extensions,
    level: Level::Scrittura,
};
/// Le chiamate in corso degli interni si mostrano solo a chi vede le
/// chiamate attive.
const ACTIVE_CALLS_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::ActiveCalls,
    level: Level::Elenco,
};

/// Stati di registrazione, chiamate in corso per interno e se le chiamate
/// si mostrano.
struct LiveState {
    registration: RegistrationStates,
    calls: CallsAvailability,
    calls_by_number: HashMap<String, u32>,
}

impl LiveState {
    async fn read(guard: &TenantGuard) -> Self {
        let (state, tenant) = (&guard.state, guard.ctx.slug.as_str());
        let registration = registration::states(state, tenant).await;
        let (calls, calls_by_number) = if !guard.allowed(ACTIVE_CALLS_ELENCO) {
            (CallsAvailability::Hidden, HashMap::new())
        } else {
            match calls_by_identifier(state, tenant) {
                Some(counts) => (CallsAvailability::Known, counts),
                None => (CallsAvailability::Unavailable, HashMap::new()),
            }
        };
        Self {
            registration,
            calls,
            calls_by_number,
        }
    }

    fn registration_of(&self, number: &str) -> RegistrationState {
        match &self.registration {
            RegistrationStates::Unavailable => RegistrationState::Unavailable,
            RegistrationStates::Known(states) => match states.get(number) {
                Some(Registration::Online) => RegistrationState::Registered,
                Some(Registration::Offline) => RegistrationState::NotRegistered,
                Some(Registration::Unknown) | None => RegistrationState::Unknown,
            },
        }
    }

    fn calls_of(&self, number: &str) -> Option<u32> {
        (self.calls == CallsAvailability::Known)
            .then(|| self.calls_by_number.get(number).copied().unwrap_or(0))
    }
}

/// Canali attivi per identificatore degli endpoint del tenant (stessa
/// regola di `yggdrasil_ari::endpoint_identifier`: slug uguale al tenant);
/// i canali del browser di un interno contano per l'interno
/// (`yggdrasil_ari::device_of`). `None` se ARI non è disponibile.
fn calls_by_identifier(state: &AppState, tenant: &str) -> Option<HashMap<String, u32>> {
    let yggdrasil_ari::ActiveCalls::Known(calls) = state.active_calls.borrow().clone() else {
        return None;
    };
    let mut counts = HashMap::new();
    for call in &calls {
        if let Some(identifier) = yggdrasil_ari::endpoint_identifier(&call.endpoint, tenant) {
            let (number, _) = yggdrasil_ari::device_of(identifier);
            *counts.entry(number.to_string()).or_insert(0) += 1;
        }
    }
    Some(counts)
}

fn credentials(created: CreatedExtension) -> SipCredentials {
    SipCredentials {
        number: created.number,
        display_name: created.display_name,
        sip_username: created.sip_username,
        sip_password: created.sip_password,
        sip_server: request_host(),
        sip_port: SIP_PORT,
    }
}

/// Cifratura dal valore del modulo: vuoto tiene la salvata (`None`),
/// sconosciuto è un errore del campo (400).
pub(crate) fn encryption_from_form(value: &str) -> Result<Option<Encryption>, ManageError> {
    match value {
        "" => Ok(None),
        "nessuna" => Ok(Some(Encryption::Nessuna)),
        "preferita" => Ok(Some(Encryption::Preferita)),
        "obbligatoria" => Ok(Some(Encryption::Obbligatoria)),
        _ => Err(rejected_field(
            "encryption",
            yggdrasil_ui::security::INVALID_ENCRYPTION,
        )),
    }
}

/// Valore del modulo di una cifratura.
pub(crate) fn encryption_name(encryption: Encryption) -> String {
    match encryption {
        Encryption::Nessuna => "nessuna",
        Encryption::Preferita => "preferita",
        Encryption::Obbligatoria => "obbligatoria",
    }
    .to_string()
}

pub fn extensions_list(tenant: String) -> ManageFuture<ExtensionList> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let extensions = service::list_extensions(state, context)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let live = LiveState::read(&guard).await;
        let rows = extensions
            .into_iter()
            .map(|extension| ExtensionRow {
                registration: live.registration_of(&extension.number),
                active_calls: live.calls_of(&extension.number),
                encryption: encryption_name(extension.encryption),
                number: extension.number,
                display_name: extension.display_name,
                outbound_caller_id: extension.outbound_caller_id,
            })
            .collect();
        Ok(ExtensionList {
            rows,
            registration_available: live.registration != RegistrationStates::Unavailable,
            calls: live.calls,
        })
    })
}

pub fn extension_get(tenant: String, number: String) -> ManageFuture<Option<ExtensionDetail>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let extension = match service::get_extension(state, context, &number).await {
            Ok(extension) => extension,
            Err(crate::services::ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::Extension)),
        };
        let devices = devices(context, &extension.number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let user = service::linked_user(state, context, &extension.number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?
            .map(|user| LinkedUserView {
                id: user.id,
                username: user.username,
                display_name: user.display_name,
            });
        let live = LiveState::read(&guard).await;
        Ok(Some(ExtensionDetail {
            user,
            registration: live.registration_of(&extension.number),
            active_calls: live.calls_of(&extension.number),
            calls: live.calls,
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            outbound_caller_id: extension.outbound_caller_id,
            sip_server: request_host(),
            sip_port: SIP_PORT,
            devices,
            encryption: encryption_name(extension.encryption),
            webrtc: extension.webrtc,
        }))
    })
}

pub fn extension_blockers(tenant: String, number: String) -> ManageFuture<ExtensionUsage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let routes = service::extension_references(state, context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let queues = crate::services::queues::queues_with_member(state, context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        // Nomi delle rotte e numeri delle code solo a chi vede il modulo.
        let blockers = crate::ui_call_apps::split_blockers(&guard, routes);
        let (queues, hidden_queues) = names_or_count(queues, guard.allowed(QUEUES_ELENCO));
        Ok(ExtensionUsage {
            routes: blockers.routes,
            queues,
            hidden_routes: blockers.hidden_routes,
            hidden_queues,
            apps: blockers.apps,
            hidden_apps: blockers.hidden_apps,
        })
    })
}

pub fn extension_create(tenant: String, input: ExtensionInput) -> ManageFuture<SipCredentials> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let encryption = encryption_from_form(&input.encryption)?;
        let created = service::create_extension_with_encryption(
            &state,
            &context,
            NewExtension {
                number: input.number,
                display_name: input.display_name,
                outbound_caller_id: Some(input.outbound_caller_id),
            },
            encryption,
        )
        .await
        .map_err(|error| fail(error, Entity::Extension))?;
        Ok(credentials(created))
    })
}

pub fn extension_update(tenant: String, input: ExtensionInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let encryption = encryption_from_form(&input.encryption)?;
        service::update_extension_with_encryption(
            &state,
            &context,
            &input.number,
            ExtensionChanges {
                display_name: input.display_name,
                // Il modulo invia sempre il campo: vuoto toglie il CallerID.
                outbound_caller_id: Some(input.outbound_caller_id),
            },
            encryption,
        )
        .await
        .map_err(|error| fail(error, Entity::Extension))
    })
}

pub fn extension_delete(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        if let Err(error) = service::delete_extension(state, context, &number).await {
            return Err(fail_delete(&guard, error, Entity::Extension));
        }
        // Il numero esisteva: è un identificatore valido, sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/extensions?eliminato={number}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn extension_regenerate_password(
    tenant: String,
    number: String,
) -> ManageFuture<SipCredentials> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let created = service::regenerate_sip_password(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        Ok(credentials(created))
    })
}

/// Sezione "Dispositivi e reperibilità" dell'interno `number`: i suoi
/// campi, chi occupa la postazione (o dove si trova l'interno) dallo
/// specchio in MongoDB e se il cellulare squilla, con la stessa funzione
/// della generazione (`config_gen::mobile_reach`, Review Focus 2).
async fn devices(tenant: &TenantContext, number: &str) -> Result<ExtensionDevices, ServiceError> {
    use yggdrasil_telephony::config_gen::{MobileContext, MobileReach, mobile_reach};
    let db = &tenant.db;
    let extensions = yggdrasil_telephony::extension::list_extensions(db)
        .await
        .map_err(ServiceError::internal)?;
    let extension = extensions
        .iter()
        .find(|extension| extension.number == number)
        .ok_or(ServiceError::NotFound)?;
    let info = ExtensionInfo::from(extension.clone());
    let occupant_name = info.occupant.as_deref().and_then(|occupant| {
        extensions
            .iter()
            .find(|other| other.number == occupant)
            .map(|other| other.display_name.clone())
    });
    let located_at = (!info.hot_desk)
        .then(|| {
            extensions
                .iter()
                .find(|desk| desk.hot_desk && desk.occupant.as_deref() == Some(number))
                .map(|desk| desk.number.clone())
        })
        .flatten();
    let reach = match &extension.mobile {
        Some(_) if !extension.hot_desk => {
            let queues = yggdrasil_telephony::queue::list_queues(db)
                .await
                .map_err(ServiceError::internal)?;
            let trunks = yggdrasil_telephony::trunk::list_trunks(db)
                .await
                .map_err(ServiceError::internal)?;
            let outbound_routes = yggdrasil_telephony::route::list_outbound_routes(db)
                .await
                .map_err(ServiceError::internal)?;
            let classes = yggdrasil_telephony::class_of_service::list_classes_of_service(db)
                .await
                .map_err(ServiceError::internal)?;
            mobile_reach(
                extension,
                &MobileContext {
                    extensions: &extensions,
                    queues: &queues,
                    trunks: &trunks,
                    outbound_routes: &outbound_routes,
                    classes: &classes,
                },
            )
        }
        _ => None,
    };
    Ok(ExtensionDevices {
        class_of_service: info.class_of_service,
        max_devices: info.max_devices,
        mobile_number: info.mobile_number,
        mobile_delay: info.mobile_delay,
        mobile_unreachable: reach.is_some_and(|reach| reach != MobileReach::Reachable),
        mobile_internal: reach == Some(MobileReach::Internal),
        hot_desk: info.hot_desk,
        can_record_sounds: info.can_record_sounds,
        has_pin: info.has_pin,
        occupant: info.occupant,
        occupant_name,
        located_at,
        allowed_networks: info.allowed_networks,
    })
}

pub fn extension_form_options(tenant: String) -> ManageFuture<ExtensionChoices> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let classes = crate::services::classes::list(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let extensions = service::list_extensions(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let tls_available = service::tls_available(&state)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        Ok(ExtensionChoices {
            tls_available,
            classes: classes.into_iter().map(|class| class.name).collect(),
            // Le stesse regole dell'accesso dal pannello.
            desk_users: extensions
                .into_iter()
                .filter(|extension| !extension.hot_desk && is_numeric_number(&extension.number))
                .map(|extension| MemberOption {
                    number: extension.number,
                    display_name: extension.display_name,
                })
                .collect(),
        })
    })
}

/// Opzioni dell'interno dai campi del modulo; un numero che non è un numero
/// o una modalità sconosciuta sono errori del loro campo (400).
fn options_from_form(input: &ExtensionSettingsInput) -> Result<ExtensionOptions, ManageError> {
    let max_devices = input
        .max_devices
        .trim()
        .parse::<u8>()
        .map_err(|_| rejected_field("max_devices", INVALID_MAX_DEVICES))?;
    let number = input.mobile_number.trim();
    let mobile = if number.is_empty() {
        None
    } else {
        let mode = match input.mobile_mode.as_str() {
            MOBILE_TOGETHER => MobileMode::Together,
            MOBILE_AFTER => MobileMode::After {
                seconds: input
                    .mobile_delay
                    .trim()
                    .parse::<u8>()
                    .map_err(|_| rejected_field("mobile_delay", INVALID_MOBILE_DELAY))?,
            },
            _ => return Err(rejected_field("mobile_mode", INVALID_MOBILE_MODE)),
        };
        Some(MobileForward {
            number: number.to_string(),
            mode,
        })
    };
    Ok(ExtensionOptions {
        class_of_service: Some(input.class_of_service.clone()),
        max_devices,
        mobile,
        // Il campo nascosto dello `Switch`: `true` o `false`.
        hot_desk: input.hot_desk == "true",
        can_record_sounds: match input.can_record_sounds.as_str() {
            "" => None,
            "true" => Some(true),
            "false" => Some(false),
            _ => return Err(rejected_field("can_record_sounds", INVALID_CAN_RECORD)),
        },
        // Il pannello degli interni non manda ancora la registrazione:
        // restano quelle salvate.
        record_mode: None,
        record_on_demand: None,
        // `None` lascia le reti salvate; il testo vuoto le toglie.
        allowed_networks: match input.allowed_networks.as_deref() {
            None => None,
            Some(text) => Some(
                yggdrasil_ui::security::parse_networks_lines(text)
                    .map_err(|message| rejected_field("allowed_networks", message))?,
            ),
        },
    })
}

pub fn extension_save(tenant: String, input: ExtensionSettingsInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        // Prima i controlli che non toccano il database: un CallerID non
        // valido non salva nient'altro.
        let caller_id = input.outbound_caller_id.trim();
        if !caller_id.is_empty()
            && yggdrasil_telephony::validation::validate_caller_id(caller_id).is_err()
        {
            return Err(rejected_field("outbound_caller_id", INVALID_CALLER_ID));
        }
        let options = options_from_form(&input)?;
        let encryption = encryption_from_form(&input.encryption)?;
        // La cifratura e il telefono nel browser (sullo stato del modulo:
        // postazione e browser insieme sono 422 su `webrtc`) si controllano
        // prima di scrivere: un 422 non lascia le altre modifiche a metà.
        service::check_encryption_change(&state, &context, &input.number, encryption)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        service::check_webrtc_change(
            &context,
            &input.number,
            Some(options.hot_desk),
            input.webrtc,
        )
        .await
        .map_err(|error| fail(error, Entity::Extension))?;
        // Il browser si spegne prima delle opzioni (la postazione che arriva
        // con lo spegnimento passa) e si accende dopo.
        if input.webrtc == Some(false) {
            service::apply_webrtc(&state, &context, &input.number, false)
                .await
                .map_err(|error| fail(error, Entity::Extension))?;
        }
        // Le scritture e una sola rigenerazione alla fine. Il CallerID è
        // già controllato: fra le due resta solo un errore di MongoDB.
        service::apply_options(&state, &context, &input.number, options)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        service::apply_changes(
            &context,
            &input.number,
            ExtensionChanges {
                display_name: input.display_name,
                outbound_caller_id: Some(input.outbound_caller_id),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Extension))?;
        if input.webrtc == Some(true) {
            service::apply_webrtc(&state, &context, &input.number, true)
                .await
                .map_err(|error| fail(error, Entity::Extension))?;
        }
        // `set_encryption` scrive la cifratura e rigenera; senza cifratura
        // si rigenera e basta.
        if encryption.is_some() {
            service::set_encryption(&state, &context, &input.number, encryption)
                .await
                .map_err(|error| fail(error, Entity::Extension))
        } else {
            crate::services::regenerate_and_reload(&state)
                .await
                .map_err(|error| fail(error, Entity::Extension))
        }
    })
}

/// Il PIN non va mai nel log né in un messaggio: lo strato di servizio
/// conserva solo l'hash e gli errori nominano solo il campo.
pub fn extension_set_pin(tenant: String, number: String, pin: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        service::set_pin(&state, &context, &number, &pin)
            .await
            .map_err(|error| fail(error, Entity::Extension))
    })
}

pub fn extension_clear_pin(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        service::clear_pin(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))
    })
}

pub fn desk_login(tenant: String, desk: String, user: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        crate::services::hotdesk::login(&state, &context, &desk, &user)
            .await
            .map_err(|error| fail(error, Entity::Extension))
    })
}

pub fn desk_logout(tenant: String, desk: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        crate::services::hotdesk::logout(&state, &context, &desk)
            .await
            .map_err(|error| fail(error, Entity::Extension))
    })
}

/// Gli utenti che si possono collegare a un interno (`Extensions:
/// Scrittura`): solo i campi minimi.
pub fn extension_linkable_users(tenant: String) -> ManageFuture<Vec<LinkableUserView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let users = service::linkable_users(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        Ok(users
            .into_iter()
            .map(|user| LinkableUserView {
                id: user.id,
                username: user.username,
                display_name: user.display_name,
                extension: user.extension,
            })
            .collect())
    })
}

/// Errore del legame: i testi del dominio (`LinkError`) sono messaggi
/// dell'elenco chiuso; un 409 cita solo il numero dell'altro interno.
fn link_error(error: ServiceError) -> ManageError {
    let status = error.status();
    let (field, message) = match &error {
        ServiceError::Invalid { field, message } | ServiceError::Conflict { field, message } => {
            (*field, message.clone())
        }
        _ => return fail(error, Entity::Extension),
    };
    let Some(known) = yggdrasil_ui::extensions::known_link_message(&message) else {
        return fail(error, Entity::Extension);
    };
    let shown = match known.strip_prefix("Utente già legato all'interno ") {
        Some(number) => ManageError::with_params(
            Some(field),
            yggdrasil_ui::extensions::LINK_ALREADY_USED,
            &[number],
        ),
        None => ManageError::at(field, &known),
    };
    crate::ui_manage::with_status(status, shown)
}

/// Collega (`user_id` presente) o scollega l'utente dell'interno
/// (`Extensions: Scrittura`); rigenera la configurazione.
pub fn extension_link_set(
    tenant: String,
    number: String,
    user_id: Option<String>,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            principal: actor,
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        service::set_user_link(
            &state,
            &context,
            &actor.user_id,
            &number,
            user_id.as_deref(),
        )
        .await
        .map_err(link_error)
    })
}
