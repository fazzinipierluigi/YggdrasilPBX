//! Backend delle server function di caselle vocali, conferenze ed email
//! (`yggdrasil_ui::server::voicemail`): controllo d'accesso sul tenant
//! dell'argomento, poi i servizi delle API REST (`services::voicemail`,
//! `services::conferences`, `services::settings`). Qui si traducono solo i
//! moduli e gli errori: PIN e password non escono mai e un campo vuoto
//! lascia il valore salvato.
//!
//! L'audio dei messaggi non passa da qui: il lettore e il download del
//! pannello usano le rotte REST, che controllano `PersonalData` e scrivono
//! l'audit con l'utente della sessione.

use crate::services::ServiceError;
use crate::services::conferences::{self, ParticipantCommand, RoomCommand, RoomInput};
use crate::services::settings::{self, SmtpInput};
use crate::services::voicemail::{self, BoxInput, MessageRef};
use crate::tenant::{AppState, TenantContext};
use crate::ui_call_apps::{CDR_LETTURA, CDR_SCRITTURA, parse_payload};
use crate::ui_cdr::PERSONAL_DATA_LETTURA;
use crate::ui_extensions::{EXTENSIONS_LETTURA, EXTENSIONS_SCRITTURA};
use crate::ui_manage::{
    Entity, TenantGuard, fail, redirect_to, rejected_field, tenant_guard, with_status,
};
use crate::voicemail::spool::Folder;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::conference::Role;
use yggdrasil_telephony::extension::VoicemailFallbacks;
use yggdrasil_telephony::settings::{EmailTemplate, SmtpSecurity, SystemLanguage};
use yggdrasil_telephony::voicemail::SecretInput;
use yggdrasil_ui::call_apps::{
    RoomPin, room_form_errors, smtp_form_errors, template_form_errors, voicemail_box_errors,
};
use yggdrasil_ui::server::{
    self as ui, ConferenceLiveView, ConferenceParticipantRow, ConferenceRoomDetail,
    ConferenceRoomForm, ConferenceRoomRow, EmailSettingsView, ManageError, ManageFuture, SmtpForm,
    SmtpTestView, VoicemailBackend, VoicemailBoxForm, VoicemailBoxRow, VoicemailBoxView,
    VoicemailGreetings, VoicemailMessageRow, VoicemailMessagesView,
};

const fn permission(module: Module, level: Level) -> RequiredPermission {
    RequiredPermission { module, level }
}

pub const VOICEMAIL_ELENCO: RequiredPermission = permission(Module::Voicemail, Level::Elenco);
pub const VOICEMAIL_SCRITTURA: RequiredPermission = permission(Module::Voicemail, Level::Scrittura);
pub const CONFERENCES_ELENCO: RequiredPermission = permission(Module::Conferences, Level::Elenco);
pub const CONFERENCES_SCRITTURA: RequiredPermission =
    permission(Module::Conferences, Level::Scrittura);

pub const BACKEND: VoicemailBackend = VoicemailBackend {
    voicemail_box_get,
    voicemail_box_save,
    voicemail_box_clear_pin,
    voicemail_boxes_list,
    voicemail_messages,
    voicemail_message_move,
    voicemail_message_delete,
    conference_rooms_list,
    conference_room_get,
    conference_room_save,
    conference_room_delete,
    conference_live,
    conference_participant_command,
    conference_room_command,
    email_settings_get,
    smtp_save,
    smtp_clear,
    smtp_test,
    email_template_save,
};

/// Dove nasce l'errore: sceglie il messaggio di `Unavailable`, `NotFound` e
/// `InUse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Area {
    Mailbox,
    Messages,
    Room,
    Command,
    Smtp,
}

/// Messaggio dell'elenco chiuso per un valore rifiutato del campo `field`;
/// il testo del dominio non esce (può contenere il valore).
fn invalid_message(field: &str, domain: &str) -> &'static str {
    match field {
        "pin" | "admin_pin" => ui::INVALID_VM_PIN,
        "user_pin" if domain.contains("richiede il PIN") => ui::ROOM_PIN_REQUIRED,
        "user_pin" => ui::INVALID_VM_PIN,
        "email" => ui::INVALID_EMAIL,
        "max_seconds" => ui::INVALID_VM_SECONDS,
        "max_messages" => ui::INVALID_VM_MESSAGES,
        "ring_seconds" => ui::INVALID_FILTER_RING,
        "max_members" => ui::INVALID_ROOM_MEMBERS,
        "name" => ui::INVALID_ROOM_NAME,
        "number" => ui::INVALID_ROOM_NUMBER,
        "trunk_reachable" => ui::ROOM_TRUNK_IN_USE,
        "host" => ui::INVALID_SMTP_HOST,
        "port" => ui::INVALID_PORT,
        "from" => ui::INVALID_SMTP_FROM,
        "user" => ui::INVALID_SMTP_USER,
        "password" => ui::SMTP_PASSWORD_REQUIRED,
        "subject" => ui::INVALID_TEMPLATE,
        _ => ui::INVALID_CALL_APP,
    }
}

fn service_error(error: ServiceError, area: Area) -> ManageError {
    let status = error.status();
    let mapped = match &error {
        ServiceError::Invalid { field, message } => {
            tracing::info!("valore non valido nel campo {field}");
            ManageError::at(field, invalid_message(field, message))
        }
        ServiceError::Modified => ManageError::general(ui::MESSAGE_CHANGED),
        ServiceError::Unavailable { .. } if area == Area::Command => {
            ManageError::general(ui::CONFERENCE_ARI_DOWN)
        }
        ServiceError::Unavailable { .. } => ManageError::general(ui::VOICEMAIL_BUSY),
        ServiceError::NotFound if area == Area::Command => {
            ManageError::general(ui::PARTICIPANT_GONE)
        }
        ServiceError::NotFound if area == Area::Smtp => ManageError::general(ui::SMTP_NOT_SET),
        ServiceError::InUse { .. } if area == Area::Mailbox => {
            ManageError::at("enabled", ui::VOICEMAIL_IN_USE)
        }
        ServiceError::InUse { .. } => ManageError::general(ui::ELEMENT_IN_USE),
        ServiceError::Duplicate { field } => ManageError::at(field, ui::DUPLICATE_CALL_APP),
        ServiceError::ReferenceMissing { field, .. } => {
            ManageError::at(field, ui::MISSING_APP_REFERENCE)
        }
        _ => return fail(error, Entity::Settings),
    };
    with_status(status, mapped)
}

/// Il primo errore di validazione condivisa, sul suo campo.
fn first_rejected(errors: Vec<(&'static str, &'static str)>) -> Result<(), ManageError> {
    match errors.first() {
        Some((field, message)) => Err(rejected_field(field, message)),
        None => Ok(()),
    }
}

fn folder_value(folder: Folder) -> &'static str {
    match folder {
        Folder::Inbox => "inbox",
        Folder::Old => "old",
    }
}

fn folder_from(value: &str) -> Result<Folder, ManageError> {
    match value {
        "inbox" => Ok(Folder::Inbox),
        "old" => Ok(Folder::Old),
        _ => Err(rejected_field("payload", ui::INVALID_CALL_APP)),
    }
}

fn language_value(language: Option<SystemLanguage>) -> String {
    match language {
        Some(SystemLanguage::It) => "it".to_string(),
        Some(SystemLanguage::En) => "en".to_string(),
        None => String::new(),
    }
}

fn language_from(value: &str) -> Result<Option<SystemLanguage>, ManageError> {
    match value {
        "" => Ok(None),
        "it" => Ok(Some(SystemLanguage::It)),
        "en" => Ok(Some(SystemLanguage::En)),
        _ => Err(rejected_field("language", ui::INVALID_CALL_APP)),
    }
}

/// Ora locale `AAAA-MM-GG hh:mm` di un istante in millisecondi, nel fuso
/// di sistema come il registro chiamate.
fn local_minute(ms: i64) -> String {
    match jiff::Timestamp::from_millisecond(ms) {
        Ok(timestamp) => timestamp
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
        Err(_) => String::new(),
    }
}

// --- Casella dell'interno ---------------------------------------------------

fn box_view(status: voicemail::BoxStatus) -> VoicemailBoxView {
    let mailbox = status.mailbox;
    VoicemailBoxView {
        form: VoicemailBoxForm {
            enabled: mailbox.enabled,
            // Mai il PIN: solo se c'è.
            pin: String::new(),
            email: mailbox.email.unwrap_or_default(),
            attach: mailbox.attach,
            delete_after_email: mailbox.delete_after_email,
            language: language_value(mailbox.language),
            max_seconds: mailbox.max_seconds,
            max_messages: mailbox.max_messages,
            skip_pin_on_own_phone: mailbox.skip_pin_on_own_phone,
            on_no_answer: status.fallbacks.on_no_answer,
            on_busy: status.fallbacks.on_busy,
            on_unavailable: status.fallbacks.on_unavailable,
            ring_seconds: status.fallbacks.ring_seconds,
        },
        pin_set: mailbox.pin_set,
        greetings: VoicemailGreetings {
            unavailable: status.greetings.unavailable,
            busy: status.greetings.busy,
            name: status.greetings.name,
        },
        new: status.new,
        old: status.old,
    }
}

fn voicemail_box_get(tenant: String, number: String) -> ManageFuture<VoicemailBoxView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_LETTURA)).await?;
        voicemail::get_box(&state, &context, &number)
            .await
            .map(box_view)
            .map_err(|error| service_error(error, Area::Mailbox))
    })
}

/// Il modulo come `BoxInput` del servizio: il PIN vuoto resta com'è.
fn box_input(form: VoicemailBoxForm, pin_set: bool) -> Result<BoxInput, ManageError> {
    let pin = form.pin.trim().to_string();
    first_rejected(voicemail_box_errors(
        form.enabled,
        &pin,
        pin_set,
        &form.email,
        form.max_seconds,
        form.max_messages,
        form.ring_seconds,
    ))?;
    Ok(BoxInput {
        enabled: form.enabled,
        pin: Some(if pin.is_empty() {
            SecretInput::Keep
        } else {
            SecretInput::Set(pin)
        }),
        email: Some(form.email.trim().to_string()),
        attach: Some(form.attach),
        delete_after_email: form.delete_after_email,
        language: language_from(&form.language)?,
        max_seconds: Some(form.max_seconds),
        max_messages: Some(form.max_messages),
        skip_pin_on_own_phone: form.skip_pin_on_own_phone,
        fallbacks: VoicemailFallbacks {
            on_no_answer: form.on_no_answer,
            on_busy: form.on_busy,
            on_unavailable: form.on_unavailable,
            ring_seconds: form.ring_seconds,
        },
    })
}

fn voicemail_box_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let bad = |error| service_error(error, Area::Mailbox);
        let current = voicemail::get_box(&state, &context, &number)
            .await
            .map_err(bad)?;
        let input = box_input(parse_payload(&payload)?, current.mailbox.pin_set)?;
        voicemail::set_box(&state, &context, &number, input)
            .await
            .map_err(bad)?;
        redirect_to(&format!(
            "/{}/admin/extensions/{number}?casella=salvata#casella-vocale",
            context.slug.as_str()
        ));
        Ok(())
    })
}

/// «Togli il PIN»: la casella resta com'è, senza PIN (rifiutato se attiva).
fn voicemail_box_clear_pin(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let bad = |error| service_error(error, Area::Mailbox);
        let status = voicemail::get_box(&state, &context, &number)
            .await
            .map_err(bad)?;
        let (current, fallbacks) = (status.mailbox, status.fallbacks);
        if current.enabled {
            return Err(rejected_field("pin", ui::VM_PIN_REQUIRED));
        }
        let input = BoxInput {
            enabled: current.enabled,
            pin: Some(SecretInput::Set(String::new())),
            email: current.email,
            attach: Some(current.attach),
            delete_after_email: current.delete_after_email,
            language: current.language,
            max_seconds: Some(current.max_seconds),
            max_messages: Some(current.max_messages),
            skip_pin_on_own_phone: current.skip_pin_on_own_phone,
            fallbacks,
        };
        voicemail::set_box(&state, &context, &number, input)
            .await
            .map_err(bad)?;
        redirect_to(&format!(
            "/{}/admin/extensions/{number}?casella=pin#casella-vocale",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Caselle e messaggi -----------------------------------------------------

fn voicemail_boxes_list(tenant: String) -> ManageFuture<Vec<VoicemailBoxRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(VOICEMAIL_ELENCO)).await?;
        Ok(voicemail::list_boxes(&state, &context)
            .await
            .map_err(|error| service_error(error, Area::Messages))?
            .into_iter()
            .map(|row| VoicemailBoxRow {
                extension: row.extension,
                enabled: row.enabled,
                new: row.new,
                old: row.old,
            })
            .collect())
    })
}

fn voicemail_messages(tenant: String, number: String) -> ManageFuture<VoicemailMessagesView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VOICEMAIL_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let can_listen = guard.allowed(PERSONAL_DATA_LETTURA);
        let bad = |error| service_error(error, Area::Messages);
        let rows = voicemail::messages(state, context, &number, can_listen)
            .await
            .map_err(bad)?;
        let enabled = voicemail::list_boxes(state, context)
            .await
            .map_err(bad)?
            .iter()
            .any(|row| row.extension == number && row.enabled);
        Ok(VoicemailMessagesView {
            messages: rows
                .into_iter()
                .map(|row| VoicemailMessageRow {
                    id: row.id,
                    folder: folder_value(row.folder).to_string(),
                    index: row.index,
                    caller: row.caller,
                    caller_name: row.caller_name,
                    received: local_minute(row.received_ms),
                    duration_s: row.duration_s,
                })
                .collect(),
            can_listen,
            enabled,
        })
    })
}

fn message_ref(folder: &str, index: u32, id: String) -> Result<MessageRef, ManageError> {
    Ok(MessageRef {
        folder: folder_from(folder)?,
        index,
        id,
    })
}

fn voicemail_message_move(
    tenant: String,
    number: String,
    folder: String,
    index: u32,
    id: String,
    target: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(VOICEMAIL_SCRITTURA)).await?;
        let message = message_ref(&folder, index, id)?;
        let target = folder_from(&target)?;
        voicemail::move_message(&state, &context, &number, message, target)
            .await
            .map_err(|error| service_error(error, Area::Messages))?;
        redirect_to(&format!(
            "/{}/admin/voicemail/{number}?messaggio=letto",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn voicemail_message_delete(
    tenant: String,
    number: String,
    folder: String,
    index: u32,
    id: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(VOICEMAIL_SCRITTURA)).await?;
        let message = message_ref(&folder, index, id)?;
        voicemail::delete_message(&state, &context, &number, message)
            .await
            .map_err(|error| service_error(error, Area::Messages))?;
        redirect_to(&format!(
            "/{}/admin/voicemail/{number}?messaggio=cancellato",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Sale di conferenza -----------------------------------------------------

fn room_detail(room: yggdrasil_telephony::conference::ConferenceRoomView) -> ConferenceRoomDetail {
    ConferenceRoomDetail {
        user_pin_set: room.user_pin_set,
        admin_pin_set: room.admin_pin_set,
        form: ConferenceRoomForm {
            name: room.name,
            number: room.number,
            // Mai i PIN: solo se ci sono.
            user_pin: String::new(),
            admin_pin: String::new(),
            clear_user_pin: false,
            clear_admin_pin: false,
            max_members: room.max_members,
            wait_for_admin: room.wait_for_admin,
            end_on_admin_leave: room.end_on_admin_leave,
            muted_on_join: room.muted_on_join,
            announce_count: room.announce_count,
            join_leave_sound: room.join_leave_sound,
            music_class: room.music_class.unwrap_or_default(),
            trunk_reachable: room.trunk_reachable,
        },
    }
}

fn room_summary(room: &yggdrasil_telephony::conference::ConferenceRoomView) -> String {
    let pin = if room.user_pin_set {
        "con PIN"
    } else {
        "senza PIN"
    };
    let mut parts = vec![
        format!("fino a {} persone", room.max_members),
        pin.to_string(),
    ];
    if room.wait_for_admin {
        parts.push("attende il moderatore".to_string());
    }
    if room.trunk_reachable {
        parts.push("raggiungibile da trunk".to_string());
    }
    parts.join(" · ")
}

fn conference_rooms_list(tenant: String) -> ManageFuture<Vec<ConferenceRoomRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_ELENCO)).await?;
        Ok(conferences::list(&state, &context)
            .await
            .map_err(|error| service_error(error, Area::Room))?
            .into_iter()
            .map(|room| ConferenceRoomRow {
                summary: room_summary(&room),
                number: room.number,
                name: room.name,
            })
            .collect())
    })
}

fn conference_room_get(
    tenant: String,
    number: String,
) -> ManageFuture<Option<ConferenceRoomDetail>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_ELENCO)).await?;
        match conferences::get(&state, &context, &number).await {
            Ok(room) => Ok(Some(room_detail(room))),
            Err(ServiceError::NotFound) => Ok(None),
            Err(error) => Err(service_error(error, Area::Room)),
        }
    })
}

/// Il PIN del modulo: scritto (imposta), tolto o vuoto (resta).
fn pin_input(typed: &str, clear: bool) -> Option<SecretInput> {
    let typed = typed.trim();
    if !typed.is_empty() {
        Some(SecretInput::Set(typed.to_string()))
    } else if clear {
        Some(SecretInput::Set(String::new()))
    } else {
        Some(SecretInput::Keep)
    }
}

fn room_input(
    form: &ConferenceRoomForm,
    current: Option<&ConferenceRoomDetail>,
) -> Result<RoomInput, ManageError> {
    let (user_set, admin_set) = current.map_or((false, false), |room| {
        (room.user_pin_set, room.admin_pin_set)
    });
    first_rejected(room_form_errors(
        &form.number,
        &form.name,
        RoomPin {
            typed: form.user_pin.trim(),
            clear: form.clear_user_pin,
            set: user_set,
        },
        RoomPin {
            typed: form.admin_pin.trim(),
            clear: form.clear_admin_pin,
            set: admin_set,
        },
        form.max_members,
        form.trunk_reachable,
    ))?;
    let music = form.music_class.trim().to_string();
    Ok(RoomInput {
        name: form.name.trim().to_string(),
        user_pin: pin_input(&form.user_pin, form.clear_user_pin),
        admin_pin: pin_input(&form.admin_pin, form.clear_admin_pin),
        max_members: Some(form.max_members),
        wait_for_admin: form.wait_for_admin,
        end_on_admin_leave: form.end_on_admin_leave,
        muted_on_join: form.muted_on_join,
        announce_count: Some(form.announce_count),
        join_leave_sound: form.join_leave_sound,
        music_class: (!music.is_empty()).then_some(music),
        trunk_reachable: form.trunk_reachable,
        // Il pannello delle sale non manda ancora la registrazione: resta
        // quella salvata.
        record: None,
        record_announce_sound: None,
    })
}

fn conference_room_save(tenant: String, creating: bool, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_SCRITTURA)).await?;
        let form: ConferenceRoomForm = parse_payload(&payload)?;
        let number = form.number.trim().to_string();
        let bad = |error| service_error(error, Area::Room);
        if creating {
            let input = room_input(&form, None)?;
            conferences::create(&state, &context, &number, input)
                .await
                .map_err(bad)?;
        } else {
            let current = conferences::get(&state, &context, &number)
                .await
                .map(room_detail)
                .map_err(bad)?;
            let input = room_input(&form, Some(&current))?;
            conferences::update(&state, &context, &number, input)
                .await
                .map_err(bad)?;
        }
        redirect_to(&format!(
            "/{}/admin/conferences/{number}?salvato=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn conference_room_delete(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_SCRITTURA)).await?;
        conferences::delete(&state, &context, &number)
            .await
            .map_err(|error| service_error(error, Area::Room))?;
        redirect_to(&format!(
            "/{}/admin/conferences?eliminato={number}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn conference_live(tenant: String, number: String) -> ManageFuture<ConferenceLiveView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONFERENCES_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let numbers_visible = guard.allowed(PERSONAL_DATA_LETTURA);
        let live = conferences::live(state, context, &number, numbers_visible)
            .await
            .map_err(|error| service_error(error, Area::Room))?;
        Ok(ConferenceLiveView {
            locked: live.locked,
            participants: live
                .participants
                .into_iter()
                .map(|participant| ConferenceParticipantRow {
                    channel: participant.channel,
                    caller: participant.caller,
                    role: match participant.role {
                        Role::Admin => "admin",
                        Role::User => "user",
                    }
                    .to_string(),
                    muted: participant.muted,
                    joined_s: participant.joined_s,
                })
                .collect(),
        })
    })
}

fn conference_participant_command(
    tenant: String,
    number: String,
    channel: String,
    command: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_SCRITTURA)).await?;
        let command = match command.as_str() {
            "mute" => ParticipantCommand::Mute,
            "unmute" => ParticipantCommand::Unmute,
            "kick" => ParticipantCommand::Kick,
            _ => return Err(rejected_field("payload", ui::INVALID_CALL_APP)),
        };
        conferences::participant_command(&state, &context, &number, &channel, command)
            .await
            .map_err(|error| service_error(error, Area::Command))
    })
}

fn conference_room_command(tenant: String, number: String, command: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_SCRITTURA)).await?;
        let command = match command.as_str() {
            "lock" => RoomCommand::Lock,
            "unlock" => RoomCommand::Unlock,
            "end" => RoomCommand::End,
            _ => return Err(rejected_field("payload", ui::INVALID_CALL_APP)),
        };
        conferences::room_command(&state, &context, &number, command)
            .await
            .map_err(|error| service_error(error, Area::Command))
    })
}

// --- Email ------------------------------------------------------------------

fn security_value(security: SmtpSecurity) -> &'static str {
    match security {
        SmtpSecurity::StartTls => "starttls",
        SmtpSecurity::Tls => "tls",
        SmtpSecurity::None => "none",
    }
}

fn security_from(value: &str) -> Result<SmtpSecurity, ManageError> {
    match value {
        "starttls" => Ok(SmtpSecurity::StartTls),
        "tls" => Ok(SmtpSecurity::Tls),
        "none" => Ok(SmtpSecurity::None),
        _ => Err(rejected_field("security", ui::INVALID_CALL_APP)),
    }
}

async fn email_view(
    state: &AppState,
    context: &TenantContext,
) -> Result<EmailSettingsView, ManageError> {
    let bad = |error| service_error(error, Area::Smtp);
    let smtp = settings::smtp_get(state, context).await.map_err(bad)?;
    let template = settings::email_template_get(state, context)
        .await
        .map_err(bad)?;
    Ok(EmailSettingsView {
        password_set: smtp.as_ref().is_some_and(|smtp| smtp.password_set),
        smtp: smtp.map(|smtp| SmtpForm {
            host: smtp.host,
            port: u32::from(smtp.port),
            security: security_value(smtp.security).to_string(),
            user: smtp.user,
            // Mai la password: solo se c'è.
            password: String::new(),
            from: smtp.from,
        }),
        subject: template.subject,
        body: template.body,
    })
}

fn email_settings_get(tenant: String) -> ManageFuture<EmailSettingsView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        email_view(&state, &context).await
    })
}

fn smtp_save(tenant: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        let form: SmtpForm = parse_payload(&payload)?;
        first_rejected(smtp_form_errors(&form.host, form.port, &form.from))?;
        let port =
            u16::try_from(form.port).map_err(|_| rejected_field("port", ui::INVALID_PORT))?;
        let input = SmtpInput {
            host: form.host.trim().to_string(),
            port,
            security: security_from(&form.security)?,
            user: form.user.trim().to_string(),
            // Vuota: resta quella salvata.
            password: (!form.password.is_empty()).then_some(form.password),
            from: form.from.trim().to_string(),
        };
        settings::smtp_set(&state, &context, input)
            .await
            .map(|_| ())
            .map_err(|error| service_error(error, Area::Smtp))
    })
}

fn smtp_clear(tenant: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        settings::smtp_clear(&state, &context)
            .await
            .map_err(|error| service_error(error, Area::Smtp))
    })
}

fn smtp_test(tenant: String) -> ManageFuture<SmtpTestView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        let outcome = settings::smtp_test(&state, &context)
            .await
            .map_err(|error| service_error(error, Area::Smtp))?;
        Ok(SmtpTestView {
            sent: outcome.sent,
            error: outcome.error,
        })
    })
}

fn email_template_save(tenant: String, subject: String, body: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        first_rejected(template_form_errors(&subject))?;
        settings::email_template_set(
            &state,
            &context,
            EmailTemplate {
                subject: subject.trim().to_string(),
                body,
            },
        )
        .await
        .map_err(|error| service_error(error, Area::Smtp))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_pin_keeps_the_saved_one() {
        let form = VoicemailBoxForm {
            enabled: true,
            pin: String::new(),
            email: String::new(),
            attach: true,
            delete_after_email: false,
            language: String::new(),
            max_seconds: 180,
            max_messages: 100,
            skip_pin_on_own_phone: false,
            on_no_answer: true,
            on_busy: true,
            on_unavailable: true,
            ring_seconds: 20,
        };
        let input = box_input(form.clone(), true).unwrap();
        assert_eq!(input.pin, Some(SecretInput::Keep));
        // Senza un PIN salvato, una casella attiva ne vuole uno.
        assert!(box_input(form, false).is_err());
    }

    #[test]
    fn room_pins_are_kept_set_or_cleared() {
        assert_eq!(pin_input("", false), Some(SecretInput::Keep));
        assert_eq!(pin_input("", true), Some(SecretInput::Set(String::new())));
        assert_eq!(
            pin_input(" 1234 ", true),
            Some(SecretInput::Set("1234".to_string()))
        );
    }
}

// Accessi dichiarati delle pagine e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "ui.voicemail_list", route: "GET /{tenant}/admin/voicemail" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "ui.voicemail_box", route: "GET /{tenant}/admin/voicemail/{number}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "ui.conferences_list", route: "GET /{tenant}/admin/conferences" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "ui.conference_new", route: "GET /{tenant}/admin/conferences/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "ui.conference_detail", route: "GET /{tenant}/admin/conferences/{number}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "ui.manage.voicemail_box_get", route: "POST /api/voicemail_box_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.voicemail_box_save", route: "POST /api/voicemail_box_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.voicemail_box_clear_pin", route: "POST /api/voicemail_box_clear_pin" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "ui.manage.voicemail_boxes_list", route: "POST /api/voicemail_boxes_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "ui.manage.voicemail_messages", route: "POST /api/voicemail_messages" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Voicemail, level: Level::Scrittura, operation: "ui.manage.voicemail_message_move", route: "POST /api/voicemail_message_move" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Voicemail, level: Level::Scrittura, operation: "ui.manage.voicemail_message_delete", route: "POST /api/voicemail_message_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "ui.manage.conference_rooms_list", route: "POST /api/conference_rooms_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "ui.manage.conference_room_get", route: "POST /api/conference_room_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "ui.manage.conference_room_save", route: "POST /api/conference_room_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "ui.manage.conference_room_delete", route: "POST /api/conference_room_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "ui.manage.conference_live", route: "POST /api/conference_live" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "ui.manage.conference_participant_command", route: "POST /api/conference_participant_command" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "ui.manage.conference_room_command", route: "POST /api/conference_room_command" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.email_settings_get", route: "POST /api/email_settings_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.smtp_save", route: "POST /api/smtp_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.smtp_clear", route: "POST /api/smtp_clear" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.smtp_test", route: "POST /api/smtp_test" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.email_template_save", route: "POST /api/email_template_save" }
}
