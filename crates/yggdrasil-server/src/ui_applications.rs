//! Backend delle server function delle applicazioni e dei loro token
//! (`yggdrasil_ui::server::applications`, Fase 4, pezzo 2), per il pannello
//! web e la TUI.
//!
//! Le regole (spec §6-§8) stanno solo in `services::applications`: qui la
//! guardia di rotta (`Applications` del tenant), chi agisce
//! (`Actor::tenant` dai ruoli assegnati, mai il breakglass), la conversione
//! dei campi e le viste. Quello che chi guarda può fare lo calcolano i
//! servizi ([`applications::can_write`], [`applications::can_act_on`]).
//!
//! Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::applications`); il valore di un token esce solo nella
//! risposta di `ui_applications_token_create` e mai nel log.
//!
//! Nessun redirect dal server: le pagine navigano da sé dopo l'esito, e il
//! dialogo del token appena creato deve restare aperto.

use crate::services::ServiceError;
use crate::services::actor::Actor;
use crate::services::applications::{
    self, ApplicationFilter, ApplicationPatch, ApplicationView, NewApplication, NewToken,
    TokenStatus, TokenView,
};
use crate::services::page::PageRequest;
use crate::services::roles;
use crate::ui_manage::with_status;
use crate::ui_manage::{TenantGuard, tenant_guard};
use crate::ui_users::{access_level, grant_entries, module_key};
use axum::http::StatusCode;
use mongodb::bson::DateTime;
use yggdrasil_acl::{Level, Module, RequiredPermission, grantable_to_applications};
use yggdrasil_ui::applications as texts;
use yggdrasil_ui::server::{
    ApplicationDetail, ApplicationInput, ApplicationRow, ApplicationUpdateInput,
    ApplicationsBackend, ApplicationsView, CreatedTokenView, GrantView, ManageError, ManageFuture,
    ModuleView, SERVICE_UNAVAILABLE, TokenInput, TokenRow, TokenState,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Applications,
        level,
    }
}

pub const APPLICATIONS_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const APPLICATIONS_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const APPLICATIONS_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Voci per pagina dell'elenco (il massimo della paginazione).
const PAGE_LIMIT: u32 = 200;

pub const BACKEND: ApplicationsBackend = ApplicationsBackend {
    ui_applications_list,
    ui_applications_get,
    ui_applications_create,
    ui_applications_update,
    ui_applications_set_active,
    ui_applications_delete,
    ui_applications_token_create,
    ui_applications_token_revoke,
};

// ------------------------------------------------------------- accesso ----

// -------------------------------------------------------------- errori ----

/// Di che cosa parla l'operazione (i testi di «non trovato» e del limite).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subject {
    /// Elenco, scheda, creazione, modifica, cancellazione.
    Application,
    /// Token nuovo: il limite è quello dei token attivi.
    NewToken,
    /// Revoca: «non trovato» è il token.
    Token,
}

/// Messaggio dell'elenco chiuso (con il campo) per un esito dei servizi
/// delle applicazioni: lo usano il pannello e la TUI, così dicono lo stesso
/// testo. Il testo del dominio non esce mai.
pub(crate) fn manage_error(error: ServiceError, subject: Subject) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } => ManageError::at(
            field,
            match field {
                "name" => texts::INVALID_NAME,
                "description" => texts::INVALID_DESCRIPTION,
                "grants" => texts::INVALID_GRANTS,
                "label" => texts::INVALID_LABEL,
                "expires_at" => texts::INVALID_EXPIRES,
                _ => yggdrasil_ui::server::INVALID_VALUE,
            },
        ),
        ServiceError::Duplicate { field } => ManageError::at(field, texts::DUPLICATE_NAME),
        ServiceError::NotFound => ManageError::general(match subject {
            Subject::Token => texts::TOKEN_NOT_FOUND,
            Subject::Application | Subject::NewToken => texts::APPLICATION_NOT_FOUND,
        }),
        ServiceError::Forbidden => ManageError::general(texts::FORBIDDEN),
        ServiceError::LimitReached { .. } => ManageError::general(match subject {
            Subject::NewToken => texts::LIMIT_TOKENS,
            Subject::Application | Subject::Token => texts::LIMIT_APPLICATIONS,
        }),
        ServiceError::Busy { .. } | ServiceError::Modified => {
            ManageError::general(yggdrasil_ui::users::BUSY)
        }
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// [`manage_error`] con lo stato HTTP sulla risposta.
pub(crate) fn fail(error: ServiceError, subject: Subject) -> ManageError {
    let status = error.status();
    with_status(status, manage_error(error, subject))
}

// --------------------------------------------------------------- viste ----

fn unix(at: DateTime) -> i64 {
    at.timestamp_millis().div_euclid(1000)
}

fn token_state(status: TokenStatus) -> TokenState {
    match status {
        TokenStatus::Active => TokenState::Active,
        TokenStatus::Expired => TokenState::Expired,
        TokenStatus::Revoked => TokenState::Revoked,
    }
}

/// Riga di un token: mai il valore né l'hash (il servizio non li dà).
pub(crate) fn token_row(token: TokenView) -> TokenRow {
    TokenRow {
        id: token.id,
        label: token.label,
        prefix: token.prefix,
        state: token_state(token.status),
        created_unix: unix(token.created_at),
        created_by: token.created_by,
        expires_unix: token.expires_at.map(unix),
        last_used_unix: token.last_used_at.map(unix),
        revoked_unix: token.revoked_at.map(unix),
    }
}

/// Riga di un'applicazione con quello che `actor` può fare.
pub(crate) fn application_row(actor: &Actor, app: &ApplicationView) -> ApplicationRow {
    ApplicationRow {
        id: app.id.clone(),
        name: app.name.clone(),
        description: app.description.clone(),
        active: app.active,
        grants: app
            .grants
            .iter()
            .map(|grant| GrantView {
                module: module_key(grant.module),
                level: access_level(grant.level),
            })
            .collect(),
        active_tokens: app.active_tokens,
        last_used_unix: app.last_used_at.map(unix),
        created_unix: unix(app.created_at),
        updated_unix: unix(app.updated_at),
        created_by: app.created_by.clone(),
        can_act: applications::can_act_on(actor, app),
    }
}

/// Scheda con i token, dal più recente.
pub(crate) fn detail(actor: &Actor, app: ApplicationView) -> ApplicationDetail {
    let application = application_row(actor, &app);
    ApplicationDetail {
        application,
        tokens: app.tokens.into_iter().map(token_row).collect(),
        modules: modules(actor),
        can_write: applications::can_write(actor),
    }
}

/// Moduli concedibili a un'applicazione (senza `Users` e `Applications`),
/// con il livello più alto che `actor` può concedere: i suoi livelli
/// propri se scrive le applicazioni, altrimenti `Nessuno`.
pub(crate) fn modules(actor: &Actor) -> Vec<ModuleView> {
    roles::module_catalog()
        .into_iter()
        .filter(|info| grantable_to_applications(info.module))
        .map(|info| ModuleView {
            module: module_key(info.module),
            label: info.label.to_string(),
            description: info.description.to_string(),
            max_level: access_level(applications::max_grantable(actor, info.module)),
        })
        .collect()
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Applicazione nuova dai campi del modulo.
pub(crate) fn new_application(input: ApplicationInput) -> Result<NewApplication, ManageError> {
    Ok(NewApplication {
        name: input.name,
        description: non_empty(input.description),
        grants: grant_entries(&input.grants)?,
    })
}

/// Modifica completa dai campi del modulo.
pub(crate) fn application_patch(
    input: ApplicationUpdateInput,
) -> Result<ApplicationPatch, ManageError> {
    Ok(ApplicationPatch {
        name: Some(input.name),
        description: Some(non_empty(input.description)),
        grants: Some(grant_entries(&input.grants)?),
        active: Some(input.active),
    })
}

/// Solo lo stato: nome, descrizione e permessi restano quelli salvati
/// (anche se un altro amministratore li ha cambiati dopo il caricamento).
pub(crate) fn active_patch(active: bool) -> ApplicationPatch {
    ApplicationPatch {
        name: None,
        description: None,
        grants: None,
        active: Some(active),
    }
}

/// Token nuovo dai campi del modulo: l'ultimo giorno `AAAA-MM-GG` diventa
/// l'inizio del giorno dopo nel fuso del centralino (come le date dello
/// storico del pannello). Una data illeggibile è l'errore di `expires_at`.
pub(crate) fn new_token(input: TokenInput) -> Result<NewToken, ManageError> {
    let expires_at = crate::ui_cdr::day_start(&input.expires_on, true).map_err(|()| {
        with_status(
            StatusCode::UNPROCESSABLE_ENTITY,
            ManageError::at("expires_at", texts::INVALID_EXPIRES),
        )
    })?;
    Ok(NewToken {
        label: non_empty(input.label),
        expires_at,
    })
}

// ----------------------------------------------------------- funzioni ----

fn ui_applications_list(
    tenant: String,
    q: String,
    after: String,
) -> ManageFuture<ApplicationsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_ELENCO)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let page = applications::list_applications(
            &state,
            &context,
            ApplicationFilter {
                q: non_empty(q),
                active: None,
            },
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(after),
            },
        )
        .await
        .map_err(|error| fail(error, Subject::Application))?;
        Ok(ApplicationsView {
            applications: page
                .items
                .iter()
                .map(|app| application_row(&actor, app))
                .collect(),
            next_cursor: page.next_after,
            modules: modules(&actor),
            can_write: applications::can_write(&actor),
        })
    })
}

fn ui_applications_get(tenant: String, id: String) -> ManageFuture<ApplicationDetail> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_LETTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let app = applications::get_application(&state, &context, &id)
            .await
            .map_err(|error| fail(error, Subject::Application))?;
        Ok(detail(&actor, app))
    })
}

fn ui_applications_create(tenant: String, input: ApplicationInput) -> ManageFuture<ApplicationRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let app =
            applications::create_application(&state, &context, &actor, new_application(input)?)
                .await
                .map_err(|error| fail(error, Subject::Application))?;
        Ok(application_row(&actor, &app))
    })
}

fn ui_applications_update(
    tenant: String,
    id: String,
    input: ApplicationUpdateInput,
) -> ManageFuture<ApplicationDetail> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let app = applications::update_application(
            &state,
            &context,
            &actor,
            &id,
            application_patch(input)?,
        )
        .await
        .map_err(|error| fail(error, Subject::Application))?;
        Ok(detail(&actor, app))
    })
}

fn ui_applications_set_active(
    tenant: String,
    id: String,
    active: bool,
) -> ManageFuture<ApplicationDetail> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let app =
            applications::update_application(&state, &context, &actor, &id, active_patch(active))
                .await
                .map_err(|error| fail(error, Subject::Application))?;
        Ok(detail(&actor, app))
    })
}

fn ui_applications_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        applications::delete_application(&state, &context, &actor, &id)
            .await
            .map_err(|error| fail(error, Subject::Application))
    })
}

fn ui_applications_token_create(
    tenant: String,
    id: String,
    input: TokenInput,
) -> ManageFuture<CreatedTokenView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let created = applications::create_token(&state, &context, &actor, &id, new_token(input)?)
            .await
            .map_err(|error| fail(error, Subject::NewToken))?;
        Ok(CreatedTokenView {
            token: token_row(created.token),
            value: created.value,
        })
    })
}

fn ui_applications_token_revoke(tenant: String, id: String, token_id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        applications::revoke_token(&state, &context, &actor, &id, &token_id)
            .await
            .map_err(|error| fail(error, Subject::Token))
    })
}

// Accessi dichiarati delle pagine e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Elenco, operation: "ui.applications", route: "GET /{tenant}/admin/applications" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.application_detail", route: "GET /{tenant}/admin/applications/{id}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Elenco, operation: "ui.manage.applications_list", route: "POST /api/ui_applications_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.manage.applications_get", route: "POST /api/ui_applications_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.applications_create", route: "POST /api/ui_applications_create" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.applications_update", route: "POST /api/ui_applications_update" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.applications_set_active", route: "POST /api/ui_applications_set_active" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.applications_delete", route: "POST /api/ui_applications_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.applications_token_create", route: "POST /api/ui_applications_token_create" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.applications_token_revoke", route: "POST /api/ui_applications_token_revoke" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_and_not_found_follow_the_subject() {
        let limit = || ServiceError::LimitReached {
            message: "x".to_string(),
        };
        assert_eq!(
            manage_error(limit(), Subject::NewToken).message,
            texts::LIMIT_TOKENS
        );
        assert_eq!(
            manage_error(limit(), Subject::Application).message,
            texts::LIMIT_APPLICATIONS
        );
        assert_eq!(
            manage_error(ServiceError::NotFound, Subject::Token).message,
            texts::TOKEN_NOT_FOUND
        );
        let grants = manage_error(
            ServiceError::Invalid {
                field: "grants",
                message: "dominio".to_string(),
            },
            Subject::Application,
        );
        assert_eq!(grants.field.as_deref(), Some("grants"));
        assert_eq!(grants.message, texts::INVALID_GRANTS);
    }

    #[test]
    fn unreadable_expiry_is_the_error_of_its_field() {
        let error = new_token(TokenInput {
            label: String::new(),
            expires_on: "domani".to_string(),
        })
        .unwrap_err();
        assert_eq!(error.field.as_deref(), Some("expires_at"));
        let none = new_token(TokenInput::default()).unwrap();
        assert_eq!(none.expires_at, None);
        assert_eq!(none.label, None);
    }
}
