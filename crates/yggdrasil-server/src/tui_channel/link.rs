//! Legame utente-interno del canale locale (Fase 3, pezzo 7).
//!
//! Chiama direttamente `services::extensions`, lo stesso strato delle due
//! rotte REST (`GET /extensions/linkable-users`, `PUT /extensions/{n}/user`):
//! stesso permesso (`Extensions: Scrittura`), stessi casi (interno
//! inesistente 404, utente inesistente o postazione 422, utente già legato
//! altrove o interno già legato a un altro utente 409) e stessi messaggi. Un errore del database è il messaggio
//! generico: il testo resta nel log.

use crate::services::ServiceError;
use crate::services::extensions as service;
use crate::ui_extensions::EXTENSIONS_SCRITTURA;
use crate::ui_manage::{app_state, require_tenant};
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::extensions::known_link_message;
use yggdrasil_ui::server::{ACCESS_DENIED, LinkableUserView, NOT_FOUND, SERVICE_UNAVAILABLE};

/// Errore del servizio come lo darebbe la REST, con i testi condivisi.
fn link_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        ServiceError::Invalid { field, message } | ServiceError::Conflict { field, message } => {
            match known_link_message(&message) {
                Some(message) => ManageError::at(field, &message),
                None => ManageError::general(SERVICE_UNAVAILABLE),
            }
        }
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let user = require_tenant(&t, EXTENSIONS_SCRITTURA).await?;
    let state = app_state()?;
    let tenant = crate::tenant::TenantContext {
        db: state.mongo.tenant(&user.tenant),
        slug: user.tenant,
    };
    match op {
        Op::ExtensionLinkableUsers => {
            let users = service::linkable_users(&state, &tenant)
                .await
                .map_err(link_error)?;
            serde_json::to_value(
                users
                    .into_iter()
                    .map(|user| LinkableUserView {
                        id: user.id,
                        username: user.username,
                        display_name: user.display_name,
                        extension: user.extension,
                    })
                    .collect::<Vec<_>>(),
            )
            .map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))
        }
        Op::ExtensionLinkSet { number, user_id } => {
            service::set_user_link(&state, &tenant, &user.user_id, &number, user_id.as_deref())
                .await
                .map_err(link_error)?;
            Ok(Value::Null)
        }
        Op::ExtensionSaveLinked {
            save,
            number,
            user_id,
        } => {
            // Solo il salvataggio dell'interno stesso, mai un'altra
            // operazione né una della piattaforma.
            let is_extension_save = match &*save {
                Op::ExtensionSave { .. } => true,
                Op::RecordedSave { save, .. } => matches!(**save, Op::ExtensionSave { .. }),
                _ => false,
            };
            if !is_extension_save {
                return Err(ManageError::general(ACCESS_DENIED));
            }
            let current = service::linked_user(&state, &tenant, &number)
                .await
                .map_err(link_error)?
                .map(|linked| linked.id);
            let saved = Box::pin(super::dispatch::run(*save, t)).await?;
            if current != user_id {
                service::set_user_link(&state, &tenant, &user.user_id, &number, user_id.as_deref())
                    .await
                    .map_err(link_error)?;
            }
            Ok(saved)
        }
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
