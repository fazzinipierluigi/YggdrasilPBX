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
use crate::ui_cdr::PERSONAL_DATA_LETTURA;
use crate::ui_manage::{TenantGuard, tenant_guard};
use crate::ui_voicemail::{
    CONFERENCES_ELENCO, CONFERENCES_SCRITTURA, VOICEMAIL_ELENCO, VOICEMAIL_SCRITTURA,
};
use crate::voicemail::spool::Folder;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{MailFolder, ManageError, MessageRef, Op, ParticipantAction, RoomAction};
use yggdrasil_ui::server::{NOT_FOUND, SERVICE_UNAVAILABLE};

/// Messaggio del conflitto (409): la riga non è più quella.
pub const LIST_CHANGED: &str = "L'elenco è cambiato: aggiorna";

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
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(VOICEMAIL_ELENCO)).await?;
            json(voicemail::list_boxes(&state, &tenant).await)
        }
        Op::VoicemailMessages { number } => {
            let guard = tenant_guard(&t, Some(VOICEMAIL_ELENCO)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            let visible = guard.allowed(PERSONAL_DATA_LETTURA);
            json(voicemail::messages(state, tenant, &number, visible).await)
        }
        Op::VoicemailMarkRead {
            number,
            message: reference,
        } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(VOICEMAIL_SCRITTURA)).await?;
            json(
                voicemail::move_message(&state, &tenant, &number, message(reference), Folder::Old)
                    .await,
            )
        }
        Op::VoicemailMessageDelete {
            number,
            message: reference,
        } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(VOICEMAIL_SCRITTURA)).await?;
            json(voicemail::delete_message(&state, &tenant, &number, message(reference)).await)
        }
        Op::ConferenceRoomsList => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(CONFERENCES_ELENCO)).await?;
            json(conferences::list(&state, &tenant).await)
        }
        Op::ConferenceLive { number } => {
            let guard = tenant_guard(&t, Some(CONFERENCES_ELENCO)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            let visible = guard.allowed(PERSONAL_DATA_LETTURA);
            json(conferences::live(state, tenant, &number, visible).await)
        }
        Op::ConferenceParticipant {
            number,
            channel,
            action,
        } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(CONFERENCES_SCRITTURA)).await?;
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
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(CONFERENCES_SCRITTURA)).await?;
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
