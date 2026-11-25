//! Operazioni di segreteria e conferenze del canale locale.
//!
//! Chiamano direttamente i servizi (`services::voicemail`,
//! `services::conferences`), gli stessi delle API REST: nessuna seconda
//! logica. Il permesso è quello delle rotte REST (`Voicemail` e
//! `Conferences`: `Elenco` legge, `Scrittura` agisce), controllato sulla
//! sessione del canale; i numeri esterni sono completi solo con
//! `PersonalData: Lettura`. Nessun audio passa di qui.

use crate::services::conferences::{self, ParticipantCommand, RoomCommand};
use crate::services::{ServiceError, voicemail};
use crate::tenant::AppState;
use crate::ui_manage::{also_allowed, tenant_call};
use crate::voicemail::spool::Folder;
use axum_extra::extract::cookie::SignedCookieJar;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_tui::{
    MailFolder, ManageError, MessageRef, Op, ParticipantAction, RoomAction, VoiceAccess,
};
use yggdrasil_ui::server::{AccessLevel, NOT_FOUND, SERVICE_UNAVAILABLE};

/// Messaggio del conflitto (409): la riga non è più quella.
pub const LIST_CHANGED: &str = "L'elenco è cambiato: aggiorna";

const fn permission(module: Module, level: Level) -> RequiredPermission {
    RequiredPermission { module, level }
}

const VOICEMAIL_ELENCO: RequiredPermission = permission(Module::Voicemail, Level::Elenco);
const VOICEMAIL_SCRITTURA: RequiredPermission = permission(Module::Voicemail, Level::Scrittura);
const CONFERENCES_ELENCO: RequiredPermission = permission(Module::Conferences, Level::Elenco);
const CONFERENCES_SCRITTURA: RequiredPermission = permission(Module::Conferences, Level::Scrittura);
const PERSONAL_DATA_LETTURA: RequiredPermission = permission(Module::PersonalData, Level::Lettura);

/// Livello dell'utente su `module`, provando dal più alto.
async fn level_of(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    module: Module,
) -> AccessLevel {
    for (level, access) in [
        (Level::Scrittura, AccessLevel::Scrittura),
        (Level::Lettura, AccessLevel::Lettura),
        (Level::Elenco, AccessLevel::Elenco),
    ] {
        let required = permission(module, level);
        if crate::ui_auth::authorize_tenant(state, tenant, jar, required)
            .await
            .is_ok()
        {
            return access;
        }
    }
    AccessLevel::Nessuno
}

/// Livelli di segreteria e conferenze per la sessione `jar`.
pub(super) async fn access(state: &AppState, tenant: &str, jar: &SignedCookieJar) -> VoiceAccess {
    VoiceAccess {
        voicemail: level_of(state, tenant, jar, Module::Voicemail).await,
        conferences: level_of(state, tenant, jar, Module::Conferences).await,
    }
}

fn service_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        ServiceError::Modified | ServiceError::Duplicate { .. } | ServiceError::InUse { .. } => {
            ManageError::general(LIST_CHANGED)
        }
        // Runtime giù: il messaggio del 503.
        ServiceError::Unavailable { message } => ManageError::general(&message),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

fn json<T: Serialize>(result: Result<T, ServiceError>) -> Result<Value, ManageError> {
    let value = result.map_err(service_error)?;
    serde_json::to_value(value).map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))
}

fn folder(folder: MailFolder) -> Folder {
    match folder {
        MailFolder::Inbox => Folder::Inbox,
        MailFolder::Old => Folder::Old,
    }
}

fn message(message: MessageRef) -> voicemail::MessageRef {
    voicemail::MessageRef {
        folder: folder(message.folder),
        index: message.index,
        id: message.id,
    }
}

/// Esegue un'operazione di segreteria o conferenze per il tenant `t`.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::VoicemailBoxesList => {
            let (state, tenant) = tenant_call(&t, VOICEMAIL_ELENCO).await?;
            json(voicemail::list_boxes(&state, &tenant).await)
        }
        Op::VoicemailMessages { number } => {
            let (state, tenant) = tenant_call(&t, VOICEMAIL_ELENCO).await?;
            let visible = also_allowed(&state, &t, PERSONAL_DATA_LETTURA).await;
            json(voicemail::messages(&state, &tenant, &number, visible).await)
        }
        Op::VoicemailMarkRead {
            number,
            message: reference,
        } => {
            let (state, tenant) = tenant_call(&t, VOICEMAIL_SCRITTURA).await?;
            json(
                voicemail::move_message(&state, &tenant, &number, message(reference), Folder::Old)
                    .await,
            )
        }
        Op::VoicemailMessageDelete {
            number,
            message: reference,
        } => {
            let (state, tenant) = tenant_call(&t, VOICEMAIL_SCRITTURA).await?;
            json(voicemail::delete_message(&state, &tenant, &number, message(reference)).await)
        }
        Op::ConferenceRoomsList => {
            let (state, tenant) = tenant_call(&t, CONFERENCES_ELENCO).await?;
            json(conferences::list(&state, &tenant).await)
        }
        Op::ConferenceLive { number } => {
            let (state, tenant) = tenant_call(&t, CONFERENCES_ELENCO).await?;
            let visible = also_allowed(&state, &t, PERSONAL_DATA_LETTURA).await;
            json(conferences::live(&state, &tenant, &number, visible).await)
        }
        Op::ConferenceParticipant {
            number,
            channel,
            action,
        } => {
            let (state, tenant) = tenant_call(&t, CONFERENCES_SCRITTURA).await?;
            let command = match action {
                ParticipantAction::Mute => ParticipantCommand::Mute,
                ParticipantAction::Unmute => ParticipantCommand::Unmute,
                ParticipantAction::Kick => ParticipantCommand::Kick,
            };
            json(
                conferences::participant_command(&state, &tenant, &number, &channel, command).await,
            )
        }
        Op::ConferenceRoomAction { number, action } => {
            let (state, tenant) = tenant_call(&t, CONFERENCES_SCRITTURA).await?;
            let command = match action {
                RoomAction::Lock => RoomCommand::Lock,
                RoomAction::Unlock => RoomCommand::Unlock,
                RoomAction::End => RoomCommand::End,
            };
            json(conferences::room_command(&state, &tenant, &number, command).await)
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
