//! Backend delle server function della presenza
//! (`yggdrasil_ui::server::presence`, Fase 4, pezzo 6, spec §13): controllo
//! del permesso `Presence` sul tenant dell'argomento, poi
//! `services::presence` con l'ambito `All`. L'origine dei cambi è `panel`,
//! oppure `tui` quando la chiamata arriva dal canale locale della TUI (le
//! sue `Parts` sintetiche portano `LocalChannelCall`). L'audit lo scrive il
//! servizio, con l'id dell'utente della sessione.

use crate::services::ServiceError;
use crate::services::page::PageRequest;
use crate::services::presence::{self as service, PRESENCE_UNAVAILABLE, PresenceScope};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{Entity, app_state, fail, rejected_field, require_tenant, with_status};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::presence::{PresenceSource, PresenceStatus};
use yggdrasil_ui::server::{
    self as ui, ManageError, ManageFuture, PresenceBackend, PresenceRow, PresenceView,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Presence,
        level,
    }
}

pub const PRESENCE_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const PRESENCE_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const PRESENCE_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

pub const BACKEND: PresenceBackend = PresenceBackend {
    presence_list,
    presence_get,
    presence_set_dnd,
    presence_set_status,
};

/// Utente autorizzato con `required`: stato, contesto del tenant e id
/// dell'utente (l'attore dell'audit).
async fn user_call(
    tenant: &str,
    required: RequiredPermission,
) -> Result<(AppState, TenantContext, String), ManageError> {
    let user = require_tenant(tenant, required).await?;
    let state = app_state()?;
    let db = state.mongo.tenant(&user.tenant);
    Ok((
        state,
        TenantContext {
            slug: user.tenant,
            db,
        },
        user.user_id,
    ))
}

/// `tui` dal canale locale, altrimenti `panel`.
fn source() -> PresenceSource {
    let local = leptos::prelude::use_context::<axum::http::request::Parts>().is_some_and(|parts| {
        parts
            .extensions
            .get::<crate::ui_security::LocalChannelCall>()
            .is_some()
    });
    if local {
        PresenceSource::Tui
    } else {
        PresenceSource::Panel
    }
}

/// Errore del servizio: il 503 del non disturbare ha il suo testo, il
/// resto la traduzione comune.
fn presence_error(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::CallRefused { status, code, .. } if *code == PRESENCE_UNAVAILABLE => {
            with_status(*status, ManageError::general(ui::PRESENCE_ASTERISK_DOWN))
        }
        _ => fail(error, Entity::Extension),
    }
}

fn time(at: Option<mongodb::bson::DateTime>) -> Option<String> {
    at.map(|at| crate::ui_recordings::local_time(at.timestamp_millis()))
}

fn view(presence: service::PresenceView) -> PresenceView {
    PresenceView {
        extension: presence.extension,
        dnd: presence.dnd,
        dnd_changed_at: time(presence.dnd_changed_at),
        dnd_source: presence
            .dnd_source
            .map(|source| source.as_str().to_string()),
        status: presence.status.as_str().to_string(),
        status_changed_at: time(presence.status_changed_at),
    }
}

fn presence_list(tenant: String) -> ManageFuture<Vec<PresenceRow>> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PRESENCE_ELENCO).await?;
        let mut rows = Vec::new();
        let mut after = None;
        loop {
            let page = service::list(
                &state,
                &context,
                &PresenceScope::All,
                service::PresenceFilter::default(),
                &PageRequest {
                    limit: crate::api_v1::MAX_LIMIT,
                    after,
                },
            )
            .await
            .map_err(presence_error)?;
            rows.extend(page.items.into_iter().map(|item| PresenceRow {
                extension: item.extension,
                dnd: item.dnd,
                status: item.status.as_str().to_string(),
            }));
            match page.next_after {
                Some(next) => after = Some(next),
                None => return Ok(rows),
            }
        }
    })
}

fn presence_get(tenant: String, number: String) -> ManageFuture<Option<PresenceView>> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PRESENCE_LETTURA).await?;
        match service::get(&state, &context, &PresenceScope::All, &number).await {
            Ok(presence) => Ok(Some(view(presence))),
            // Postazione o interno che non c'è: nessuna scheda.
            Err(ServiceError::NotFound) => Ok(None),
            Err(error) => Err(presence_error(error)),
        }
    })
}

fn presence_set_dnd(tenant: String, number: String, dnd: bool) -> ManageFuture<PresenceView> {
    Box::pin(async move {
        let (state, context, actor) = user_call(&tenant, PRESENCE_SCRITTURA).await?;
        service::set_dnd(
            &state,
            &context,
            &actor,
            &PresenceScope::All,
            &number,
            dnd,
            source(),
        )
        .await
        .map(view)
        .map_err(presence_error)
    })
}

fn presence_set_status(
    tenant: String,
    number: String,
    status: String,
) -> ManageFuture<PresenceView> {
    Box::pin(async move {
        let (state, context, actor) = user_call(&tenant, PRESENCE_SCRITTURA).await?;
        let Some(status) = PresenceStatus::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == status)
        else {
            return Err(rejected_field("status", ui::INVALID_VALUE));
        };
        service::set_status(
            &state,
            &context,
            &actor,
            &PresenceScope::All,
            &number,
            status,
            source(),
        )
        .await
        .map(view)
        .map_err(presence_error)
    })
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Presence, level: Level::Elenco, operation: "ui.manage.presence_list", route: "POST /api/presence_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Presence, level: Level::Lettura, operation: "ui.manage.presence_get", route: "POST /api/presence_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Presence, level: Level::Scrittura, operation: "ui.manage.presence_set_dnd", route: "POST /api/presence_set_dnd" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Presence, level: Level::Scrittura, operation: "ui.manage.presence_set_status", route: "POST /api/presence_set_status" }
}
