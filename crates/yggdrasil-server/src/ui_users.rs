//! Backend delle server function di utenti, ruoli e cambio della password
//! (`yggdrasil_ui::server::users`, Fase 4, pezzo 1), per il pannello web e
//! la TUI.
//!
//! Le regole (spec §6) stanno solo in `services::users` e `services::roles`:
//! qui la guardia di rotta (`Users` del tenant, `TenantSelf`, sessione di
//! piattaforma), chi agisce (`Actor::tenant` dai ruoli assegnati, mai il
//! breakglass; `Actor::Platform`), la conversione dei campi e le viste. Le
//! azioni permesse di ogni riga le calcolano i servizi
//! ([`users::user_actions`], [`roles::role_actions`], [`roles::assignable`],
//! [`roles::grant_caps`]).
//!
//! Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::users`); le password non vanno mai nel log, e quella
//! generata esce solo nella risposta della creazione o della
//! reimpostazione.

use crate::services::ServiceError;
use crate::services::actor::Actor;
use crate::services::roles::{self, NewRole, RolePatch, RoleView};
use crate::services::users::{self, NewUser, PageRequest, UserFilter, UserPatch, UserView};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{TenantGuard, redirect_to, tenant_guard, with_status};
use axum::http::StatusCode;
use futures::TryStreamExt;
use mongodb::bson::doc;
use yggdrasil_acl::{GrantEntry, Level, Module, RequiredPermission};
use yggdrasil_auth::user::AuthSource;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, get_tenant};
use yggdrasil_ui::server::{
    AccessLevel, CreatedUserView, GrantView, ManageError, ManageFuture, ModuleView,
    PasswordResetView, PlatformTenantRow, PlatformTenantUsersView, RoleChoice, RoleInput, RoleRow,
    RolesView, SERVICE_UNAVAILABLE, UserActionsView, UserInput, UserRow, UserUpdateInput,
    UsersBackend, UsersView,
};
use yggdrasil_ui::users as texts;

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Users,
        level,
    }
}

pub const USERS_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const USERS_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const USERS_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Voci per pagina lette dai servizi (il massimo della paginazione).
const PAGE_LIMIT: u32 = 200;

pub const BACKEND: UsersBackend = UsersBackend {
    ui_users_list,
    ui_users_get,
    ui_users_create,
    ui_users_update,
    ui_users_delete,
    ui_users_set_roles,
    ui_users_reset_password,
    ui_roles_list,
    ui_roles_get,
    ui_roles_create,
    ui_roles_update,
    ui_roles_delete,
    ui_roles_modules,
    ui_change_password,
    ui_platform_tenants_list,
    ui_platform_tenant_users_list,
    ui_platform_tenant_users_create,
    ui_platform_tenant_users_set_roles,
    ui_platform_tenant_users_reset_password,
};

// ------------------------------------------------------------- accesso ----

/// Stato, contesto del tenant `slug` e l'amministratore della piattaforma
/// come chi agisce. Tenant sconosciuto: 404.
async fn platform_call(slug: &str) -> Result<(AppState, TenantContext, Actor), ManageError> {
    let admin = crate::ui_manage::require_platform().await?;
    let state = crate::ui_manage::app_state()?;
    let context = tenant_of(&state, slug).await?;
    Ok((state, context, Actor::Platform { admin_id: admin.0 }))
}

async fn tenant_of(state: &AppState, slug: &str) -> Result<TenantContext, ManageError> {
    let not_found = || {
        with_status(
            StatusCode::NOT_FOUND,
            ManageError::general(texts::TENANT_NOT_FOUND),
        )
    };
    let slug = TenantSlug::parse(slug).map_err(|_| not_found())?;
    match get_tenant(&state.mongo, &slug).await {
        Ok(Some(_)) => {}
        Ok(None) => return Err(not_found()),
        Err(error) => {
            tracing::error!("lettura del tenant non riuscita: {error}");
            return Err(unavailable());
        }
    }
    let db = state.mongo.tenant(&slug);
    Ok(TenantContext { slug, db })
}

fn unavailable() -> ManageError {
    with_status(
        StatusCode::INTERNAL_SERVER_ERROR,
        ManageError::general(SERVICE_UNAVAILABLE),
    )
}

// -------------------------------------------------------------- errori ----

/// Di che cosa parla l'operazione (il testo di «non trovato»).
#[derive(Clone, Copy)]
pub(crate) enum Subject {
    User,
    Role,
}

/// Messaggio dell'elenco chiuso (con il campo) per un esito dei servizi di
/// utenti e ruoli: lo usano il pannello e la TUI, così dicono lo stesso testo.
/// Il testo del dominio non esce mai.
pub(crate) fn manage_error(error: ServiceError, subject: Subject) -> ManageError {
    match error {
        ServiceError::Invalid { field, message } => ManageError::at(
            field,
            match field {
                "username" => texts::INVALID_USERNAME,
                "display_name" => texts::INVALID_DISPLAY_NAME,
                "email" => texts::INVALID_USER_EMAIL,
                "password" => texts::WEAK_PASSWORD,
                "new_password" if message.contains("diversa") => texts::SAME_PASSWORD,
                "new_password" => texts::WEAK_PASSWORD,
                "current_password" => texts::WRONG_CURRENT_PASSWORD,
                "roles" => texts::UNKNOWN_ROLE,
                "slug" => texts::INVALID_ROLE_SLUG,
                "name" => texts::INVALID_ROLE_NAME,
                "description" => texts::INVALID_ROLE_DESCRIPTION,
                "priority" => texts::INVALID_ROLE_PRIORITY,
                "grants" => texts::INVALID_GRANTS,
                _ => yggdrasil_ui::server::INVALID_VALUE,
            },
        ),
        ServiceError::Duplicate { field } => ManageError::at(
            field,
            match field {
                "username" => texts::DUPLICATE_USERNAME,
                "slug" => texts::DUPLICATE_ROLE_SLUG,
                "name" => texts::DUPLICATE_ROLE_NAME,
                _ => yggdrasil_ui::server::DUPLICATE_VALUE,
            },
        ),
        ServiceError::InUse { by } => {
            // I primi nomi (l'elenco chiuso ne accetta al più 64).
            let names: Vec<&str> = by.iter().take(64).map(String::as_str).collect();
            ManageError::with_params(None, texts::ROLE_IN_USE, &names)
        }
        ServiceError::NotFound => ManageError::general(match subject {
            Subject::User => texts::USER_NOT_FOUND,
            Subject::Role => texts::ROLE_NOT_FOUND,
        }),
        ServiceError::Forbidden => ManageError::general(texts::FORBIDDEN),
        ServiceError::LastUserManager => ManageError::general(texts::LAST_USER_MANAGER),
        ServiceError::PasswordChangeRequired => {
            ManageError::general(texts::PASSWORD_CHANGE_REQUIRED)
        }
        ServiceError::UnsupportedAuthSource => ManageError::general(texts::UNSUPPORTED_AUTH_SOURCE),
        ServiceError::Busy { .. } | ServiceError::Modified => ManageError::general(texts::BUSY),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// [`manage_error`] con lo stato HTTP sulla risposta.
pub(crate) fn fail(error: ServiceError, subject: Subject) -> ManageError {
    let status = error.status();
    with_status(status, manage_error(error, subject))
}

// --------------------------------------------------------------- viste ----

pub(crate) fn access_level(level: Level) -> AccessLevel {
    match level {
        Level::Nessuno => AccessLevel::Nessuno,
        Level::Elenco => AccessLevel::Elenco,
        Level::Lettura => AccessLevel::Lettura,
        Level::Scrittura => AccessLevel::Scrittura,
    }
}

pub(crate) fn level_of(level: AccessLevel) -> Level {
    match level {
        AccessLevel::Nessuno => Level::Nessuno,
        AccessLevel::Elenco => Level::Elenco,
        AccessLevel::Lettura => Level::Lettura,
        AccessLevel::Scrittura => Level::Scrittura,
    }
}

/// Nome del modulo come nell'API (`Users`).
pub(crate) fn module_key(module: Module) -> String {
    format!("{module:?}")
}

/// Voci dei permessi dal modulo: un modulo sconosciuto è un errore del
/// campo; le voci `Nessuno` si tolgono (i moduli assenti valgono
/// `Nessuno`).
pub(crate) fn grant_entries(grants: &[GrantView]) -> Result<Vec<GrantEntry>, ManageError> {
    grants
        .iter()
        .filter(|grant| grant.level != AccessLevel::Nessuno)
        .map(|grant| {
            Module::ALL
                .into_iter()
                .find(|module| module_key(*module) == grant.module)
                .map(|module| GrantEntry {
                    module,
                    level: level_of(grant.level),
                })
                .ok_or_else(|| {
                    with_status(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        ManageError::at("grants", texts::INVALID_GRANTS),
                    )
                })
        })
        .collect()
}

pub(crate) fn row(user: UserView, actions: users::UserActions) -> UserRow {
    UserRow {
        local: matches!(user.auth_source, AuthSource::Local),
        last_login_unix: user
            .last_login_at
            .map(|at| at.timestamp_millis().div_euclid(1000)),
        id: user.id,
        username: user.username,
        display_name: user.display_name,
        email: user.email,
        active: user.active,
        must_change_password: user.must_change_password,
        roles: user.roles,
        extension: user.extension,
        actions: UserActionsView {
            edit: actions.edit,
            toggle_active: actions.toggle_active,
            delete: actions.delete,
            reset_password: actions.reset_password,
            set_roles: actions.set_roles,
        },
    }
}

/// Righe degli utenti con le azioni di `actor`.
async fn rows(
    context: &TenantContext,
    actor: &Actor,
    users: Vec<UserView>,
) -> Result<Vec<UserRow>, ManageError> {
    let actions = users::user_actions(context, actor, &users)
        .await
        .map_err(|error| fail(error, Subject::User))?;
    Ok(users
        .into_iter()
        .zip(actions)
        .map(|(u, a)| row(u, a))
        .collect())
}

/// Una riga, riletta dopo una scrittura.
async fn row_of(
    context: &TenantContext,
    actor: &Actor,
    user: UserView,
) -> Result<UserRow, ManageError> {
    rows(context, actor, vec![user])
        .await?
        .pop()
        .ok_or_else(unavailable)
}

/// Tutti i ruoli del tenant, in ordine di slug.
async fn all_roles(
    state: &AppState,
    context: &TenantContext,
) -> Result<Vec<RoleView>, ManageError> {
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let page = roles::list_roles(
            state,
            context,
            PageRequest {
                limit: PAGE_LIMIT,
                after,
            },
        )
        .await
        .map_err(|error| fail(error, Subject::Role))?;
        all.extend(page.items);
        match page.next_after {
            Some(next) => after = Some(next),
            None => return Ok(all),
        }
    }
}

/// Ruoli fra cui scegliere, con quelli che `actor` può concedere.
async fn role_choices(
    state: &AppState,
    context: &TenantContext,
    actor: &Actor,
) -> Result<Vec<RoleChoice>, ManageError> {
    Ok(all_roles(state, context)
        .await?
        .into_iter()
        .map(|role| RoleChoice {
            assignable: roles::assignable(actor, &role.grants),
            slug: role.slug,
            name: role.name,
            is_system: role.is_system,
        })
        .collect())
}

pub(crate) fn role_row(actor: &Actor, role: RoleView) -> RoleRow {
    let (editable, deletable) = roles::role_actions(actor, &role);
    RoleRow {
        grants: role
            .grants
            .iter()
            .map(|grant| GrantView {
                module: module_key(grant.module),
                level: access_level(grant.level),
            })
            .collect(),
        slug: role.slug,
        name: role.name,
        description: role.description,
        priority: role.priority,
        is_system: role.is_system,
        users: role.users,
        editable,
        deletable,
    }
}

/// Catalogo dei moduli con il livello più alto che `actor` può concedere.
pub(crate) fn modules(actor: &Actor) -> Vec<ModuleView> {
    let (caps, _) = roles::grant_caps(actor);
    roles::module_catalog()
        .into_iter()
        .map(|info| ModuleView {
            module: module_key(info.module),
            label: info.label.to_string(),
            description: info.description.to_string(),
            max_level: access_level(caps.get(&info.module).copied().unwrap_or(Level::Nessuno)),
        })
        .collect()
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Password scelta (vuota: generata). Mai tagliata: gli spazi contano.
fn chosen_password(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

pub(crate) fn new_user(input: UserInput) -> NewUser {
    NewUser {
        username: input.username,
        display_name: input.display_name,
        email: non_empty(input.email),
        password: chosen_password(input.password),
        roles: input.roles,
    }
}

/// Esito nell'URL dell'elenco degli utenti dopo un'operazione riuscita.
fn users_page(context: &TenantContext, outcome: &str, username: &str) {
    redirect_to(&format!(
        "/{}/admin/users?esito={outcome}&utente={username}",
        context.slug.as_str()
    ));
}

fn roles_page(context: &TenantContext, outcome: &str, slug: &str) {
    redirect_to(&format!(
        "/{}/admin/roles?esito={outcome}&ruolo={slug}",
        context.slug.as_str()
    ));
}

// ------------------------------------------------------------- utenti ----

fn ui_users_list(tenant: String, q: String, after: String) -> ManageFuture<UsersView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_ELENCO)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let page = users::list_users(
            &state,
            &context,
            UserFilter {
                q: non_empty(q),
                ..UserFilter::default()
            },
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(after),
            },
        )
        .await
        .map_err(|error| fail(error, Subject::User))?;
        let self_id = match &actor {
            Actor::Tenant { user_id, .. } => user_id.clone(),
            Actor::Platform { .. } => String::new(),
        };
        Ok(UsersView {
            users: rows(&context, &actor, page.items).await?,
            next_cursor: page.next_after,
            roles: role_choices(&state, &context, &actor).await?,
            can_write: users::can_write(&actor),
            self_id,
        })
    })
}

fn ui_users_get(tenant: String, id: String) -> ManageFuture<UserRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_LETTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let user = users::get_user(&state, &context, &id)
            .await
            .map_err(|error| fail(error, Subject::User))?;
        row_of(&context, &actor, user).await
    })
}

async fn create(
    state: &AppState,
    context: &TenantContext,
    actor: &Actor,
    input: UserInput,
) -> Result<CreatedUserView, ManageError> {
    let created = users::create_user(state, context, actor, new_user(input))
        .await
        .map_err(|error| fail(error, Subject::User))?;
    Ok(CreatedUserView {
        user: row_of(context, actor, created.user).await?,
        generated_password: created.generated_password,
    })
}

fn ui_users_create(tenant: String, input: UserInput) -> ManageFuture<CreatedUserView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        create(&state, &context, &actor, input).await
    })
}

fn ui_users_update(tenant: String, id: String, input: UserUpdateInput) -> ManageFuture<UserRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let before = users::get_user(&state, &context, &id)
            .await
            .map_err(|error| fail(error, Subject::User))?;
        let user = users::update_user(
            &state,
            &context,
            &actor,
            &id,
            UserPatch {
                display_name: Some(input.display_name),
                email: Some(non_empty(input.email)),
                active: Some(input.active),
            },
        )
        .await
        .map_err(|error| fail(error, Subject::User))?;
        let outcome = match (before.active, user.active) {
            (true, false) => "disattivato",
            (false, true) => "riattivato",
            _ => "salvato",
        };
        users_page(&context, outcome, &user.username);
        row_of(&context, &actor, user).await
    })
}

fn ui_users_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let user = users::get_user(&state, &context, &id)
            .await
            .map_err(|error| fail(error, Subject::User))?;
        users::delete_user(&state, &context, &actor, &id)
            .await
            .map_err(|error| fail(error, Subject::User))?;
        users_page(&context, "eliminato", &user.username);
        Ok(())
    })
}

async fn set_roles(
    state: &AppState,
    context: &TenantContext,
    actor: &Actor,
    id: &str,
    roles: Vec<String>,
) -> Result<UserRow, ManageError> {
    let user = users::set_user_roles(state, context, actor, id, roles)
        .await
        .map_err(|error| fail(error, Subject::User))?;
    row_of(context, actor, user).await
}

fn ui_users_set_roles(tenant: String, id: String, roles: Vec<String>) -> ManageFuture<UserRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let row = set_roles(&state, &context, &actor, &id, roles).await?;
        users_page(&context, "ruoli", &row.username);
        Ok(row)
    })
}

async fn reset(
    state: &AppState,
    context: &TenantContext,
    actor: &Actor,
    id: &str,
    password: String,
) -> Result<PasswordResetView, ManageError> {
    let generated = users::reset_password(state, context, actor, id, chosen_password(password))
        .await
        .map_err(|error| fail(error, Subject::User))?;
    let user = users::get_user(state, context, id)
        .await
        .map_err(|error| fail(error, Subject::User))?;
    Ok(PasswordResetView {
        username: user.username,
        generated_password: generated,
    })
}

fn ui_users_reset_password(
    tenant: String,
    id: String,
    password: String,
) -> ManageFuture<PasswordResetView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        reset(&state, &context, &actor, &id, password).await
    })
}

// -------------------------------------------------------------- ruoli ----

fn ui_roles_list(tenant: String) -> ManageFuture<RolesView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_ELENCO)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let roles = all_roles(&state, &context)
            .await?
            .into_iter()
            .map(|role| role_row(&actor, role))
            .collect();
        Ok(RolesView {
            roles,
            modules: modules(&actor),
            max_priority: roles::grant_caps(&actor).1,
            can_write: users::can_write(&actor),
        })
    })
}

fn ui_roles_get(tenant: String, slug: String) -> ManageFuture<RoleRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_LETTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let role = roles::get_role(&state, &context, &slug)
            .await
            .map_err(|error| fail(error, Subject::Role))?;
        Ok(role_row(&actor, role))
    })
}

fn ui_roles_create(tenant: String, input: RoleInput) -> ManageFuture<RoleRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let role = roles::create_role(
            &state,
            &context,
            &actor,
            NewRole {
                slug: input.slug.trim().to_string(),
                name: input.name,
                description: non_empty(input.description),
                priority: Some(input.priority),
                grants: grant_entries(&input.grants)?,
            },
        )
        .await
        .map_err(|error| fail(error, Subject::Role))?;
        roles_page(&context, "creato", &role.slug);
        Ok(role_row(&actor, role))
    })
}

fn ui_roles_update(tenant: String, input: RoleInput) -> ManageFuture<RoleRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let role = roles::update_role(
            &state,
            &context,
            &actor,
            input.slug.trim(),
            RolePatch {
                name: Some(input.name),
                description: Some(non_empty(input.description)),
                priority: Some(input.priority),
                grants: Some(grant_entries(&input.grants)?),
            },
        )
        .await
        .map_err(|error| fail(error, Subject::Role))?;
        roles_page(&context, "salvato", &role.slug);
        Ok(role_row(&actor, role))
    })
}

fn ui_roles_delete(tenant: String, slug: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        roles::delete_role(&state, &context, &actor, &slug)
            .await
            .map_err(|error| fail(error, Subject::Role))?;
        roles_page(&context, "eliminato", &slug);
        Ok(())
    })
}

fn ui_roles_modules(tenant: String) -> ManageFuture<Vec<ModuleView>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(USERS_ELENCO)).await?;
        let actor = guard.actor();
        Ok(modules(&actor))
    })
}

// ----------------------------------------------------------- password ----

fn ui_change_password(
    tenant: String,
    current_password: String,
    new_password: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, user_id, token) = crate::ui_auth::require_tenant_self_session(&tenant)
            .await
            .map_err(ManageError::from)?;
        users::change_own_password(
            &state,
            &context,
            &user_id,
            &current_password,
            &new_password,
            &token,
        )
        .await
        .map_err(|error| fail(error, Subject::User))?;
        redirect_to(&format!(
            "/{}/password?esito=cambiata",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// -------------------------------------------------------- piattaforma ----

fn ui_platform_tenants_list() -> ManageFuture<Vec<PlatformTenantRow>> {
    Box::pin(async move {
        crate::ui_manage::require_platform().await?;
        let state = crate::ui_manage::app_state()?;
        let tenants: Vec<TenantDocument> = state
            .mongo
            .control()
            .collection::<TenantDocument>("tenants")
            .find(doc! {})
            .sort(doc! { "_id": 1 })
            .await
            .map_err(|error| {
                tracing::error!("elenco dei tenant non letto: {error}");
                unavailable()
            })?
            .try_collect()
            .await
            .map_err(|error| {
                tracing::error!("elenco dei tenant non letto: {error}");
                unavailable()
            })?;
        Ok(tenants
            .into_iter()
            .map(|tenant| PlatformTenantRow {
                active: tenant.status == TenantStatus::Active,
                slug: tenant.slug,
                display_name: tenant.display_name,
            })
            .collect())
    })
}

fn ui_platform_tenant_users_list(slug: String) -> ManageFuture<PlatformTenantUsersView> {
    Box::pin(async move {
        let (state, context, actor) = platform_call(&slug).await?;
        let mut all = Vec::new();
        let mut after = None;
        loop {
            let page = users::list_users(
                &state,
                &context,
                UserFilter::default(),
                PageRequest {
                    limit: PAGE_LIMIT,
                    after,
                },
            )
            .await
            .map_err(|error| fail(error, Subject::User))?;
            all.extend(page.items);
            match page.next_after {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        Ok(PlatformTenantUsersView {
            tenant: context.slug.as_str().to_string(),
            users: rows(&context, &actor, all).await?,
            roles: role_choices(&state, &context, &actor).await?,
        })
    })
}

fn ui_platform_tenant_users_create(
    slug: String,
    input: UserInput,
) -> ManageFuture<CreatedUserView> {
    Box::pin(async move {
        let (state, context, actor) = platform_call(&slug).await?;
        create(&state, &context, &actor, input).await
    })
}

fn ui_platform_tenant_users_set_roles(
    slug: String,
    id: String,
    roles: Vec<String>,
) -> ManageFuture<UserRow> {
    Box::pin(async move {
        let (state, context, actor) = platform_call(&slug).await?;
        let row = set_roles(&state, &context, &actor, &id, roles).await?;
        redirect_to(&format!(
            "/platform/admin/tenants?tenant={}&esito=ruoli&utente={}",
            context.slug.as_str(),
            row.username
        ));
        Ok(row)
    })
}

fn ui_platform_tenant_users_reset_password(
    slug: String,
    id: String,
    password: String,
) -> ManageFuture<PasswordResetView> {
    Box::pin(async move {
        let (state, context, actor) = platform_call(&slug).await?;
        reset(&state, &context, &actor, &id, password).await
    })
}

// Accessi dichiarati delle pagine e delle server function del tenant qui
// sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.users", route: "GET /{tenant}/admin/users" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.roles", route: "GET /{tenant}/admin/roles" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.manage.users_list", route: "POST /api/ui_users_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Lettura, operation: "ui.manage.users_get", route: "POST /api/ui_users_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.users_create", route: "POST /api/ui_users_create" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.users_update", route: "POST /api/ui_users_update" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.users_delete", route: "POST /api/ui_users_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.users_set_roles", route: "POST /api/ui_users_set_roles" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.users_reset_password", route: "POST /api/ui_users_reset_password" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.manage.roles_list", route: "POST /api/ui_roles_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Lettura, operation: "ui.manage.roles_get", route: "POST /api/ui_roles_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.roles_create", route: "POST /api/ui_roles_create" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.roles_update", route: "POST /api/ui_roles_update" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.roles_delete", route: "POST /api/ui_roles_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.manage.roles_modules", route: "POST /api/ui_roles_modules" }
}
