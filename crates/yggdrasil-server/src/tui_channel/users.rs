//! Utenti, ruoli e cambio della password del canale locale (Fase 4, pezzo
//! 1).
//!
//! Chiama direttamente `services::users` e `services::roles`, lo stesso
//! strato delle rotte v1 e del pannello: le regole di §6 stanno solo lì. Qui
//! restano la guardia di rotta (`Users: Elenco`, `Lettura`, `Scrittura`; la
//! sessione di piattaforma per gli utenti dei tenant), la conversione dei
//! campi e dei rifiuti nei testi condivisi di `yggdrasil_ui::users`, e le
//! viste con le azioni che il servizio accetterebbe. Mai password nel log.

use crate::services::ServiceError;
use crate::services::actor::Actor;
use crate::services::roles::{self, NewRole, RolePatch, RoleView};
use crate::services::users::{
    self, CreatedUser, NewUser, Page, PageRequest, UserActions, UserFilter, UserPatch, UserView,
};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{app_state, require_platform, require_tenant};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_acl::{GrantEntry, Level, Module, RequiredPermission};
use yggdrasil_auth::user::AuthSource;
use yggdrasil_db::{TenantSlug, get_tenant};
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::{
    AccessLevel, CreatedUserView, GrantView, ModuleView, PasswordResetView,
    PlatformTenantUsersView, RoleChoice, RoleInput, RoleRow, RolesView, SERVICE_UNAVAILABLE,
    UserActionsView, UserInput, UserRow, UsersView,
};
use yggdrasil_ui::users as text;

/// Voci per pagina: il massimo della v1; oltre, si cerca per nome.
const PAGE_LIMIT: u32 = 200;

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Users,
        level,
    }
}

const ELENCO: RequiredPermission = permission(Level::Elenco);
const LETTURA: RequiredPermission = permission(Level::Lettura);
const SCRITTURA: RequiredPermission = permission(Level::Scrittura);

fn unavailable() -> ManageError {
    ManageError::general(SERVICE_UNAVAILABLE)
}

fn json_of<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| unavailable())
}

/// Rifiuto del servizio con i testi condivisi, sul campo che lo causa;
/// `not_found` dice quale entità manca.
fn service_error(error: ServiceError, not_found: &str) -> ManageError {
    match error {
        ServiceError::Invalid { field, message } => {
            let known = match field {
                "username" => Some(text::INVALID_USERNAME),
                "display_name" => Some(text::INVALID_DISPLAY_NAME),
                "email" => Some(text::INVALID_USER_EMAIL),
                "password" => Some(text::WEAK_PASSWORD),
                "new_password" if message.contains("diversa") => Some(text::SAME_PASSWORD),
                "new_password" => Some(text::WEAK_PASSWORD),
                "current_password" => Some(text::WRONG_CURRENT_PASSWORD),
                "roles" => Some(text::UNKNOWN_ROLE),
                "slug" => Some(text::INVALID_ROLE_SLUG),
                "name" => Some(text::INVALID_ROLE_NAME),
                "description" => Some(text::INVALID_ROLE_DESCRIPTION),
                "priority" => Some(text::INVALID_ROLE_PRIORITY),
                "grants" => Some(text::INVALID_GRANTS),
                _ => None,
            };
            known.map_or_else(unavailable, |known| ManageError::at(field, known))
        }
        ServiceError::Duplicate { field } => match field {
            "username" => ManageError::at(field, text::DUPLICATE_USERNAME),
            "slug" => ManageError::at(field, text::DUPLICATE_ROLE_SLUG),
            "name" => ManageError::at(field, text::DUPLICATE_ROLE_NAME),
            _ => unavailable(),
        },
        ServiceError::NotFound => ManageError::general(not_found),
        ServiceError::InUse { by } => {
            let names: Vec<&str> = by.iter().map(String::as_str).collect();
            ManageError::with_params(None, text::ROLE_IN_USE, &names)
        }
        ServiceError::Forbidden => ManageError::general(text::FORBIDDEN),
        ServiceError::LastUserManager => ManageError::general(text::LAST_USER_MANAGER),
        ServiceError::PasswordChangeRequired => {
            ManageError::general(text::PASSWORD_CHANGE_REQUIRED)
        }
        ServiceError::UnsupportedAuthSource => ManageError::general(text::UNSUPPORTED_AUTH_SOURCE),
        ServiceError::Busy { .. } | ServiceError::Modified => ManageError::general(text::BUSY),
        _ => unavailable(),
    }
}

fn user_error(error: ServiceError) -> ManageError {
    service_error(error, text::USER_NOT_FOUND)
}

fn role_error(error: ServiceError) -> ManageError {
    service_error(error, text::ROLE_NOT_FOUND)
}

fn access(level: Level) -> AccessLevel {
    match level {
        Level::Nessuno => AccessLevel::Nessuno,
        Level::Elenco => AccessLevel::Elenco,
        Level::Lettura => AccessLevel::Lettura,
        Level::Scrittura => AccessLevel::Scrittura,
    }
}

fn level(access: AccessLevel) -> Level {
    match access {
        AccessLevel::Nessuno => Level::Nessuno,
        AccessLevel::Elenco => Level::Elenco,
        AccessLevel::Lettura => Level::Lettura,
        AccessLevel::Scrittura => Level::Scrittura,
    }
}

fn module_name(module: Module) -> String {
    serde_json::to_value(module)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn grants_of(grants: &[GrantView]) -> Result<Vec<GrantEntry>, ManageError> {
    grants
        .iter()
        .map(|grant| {
            serde_json::from_value::<Module>(Value::String(grant.module.clone()))
                .map(|module| GrantEntry {
                    module,
                    level: level(grant.level),
                })
                .map_err(|_| ManageError::at("grants", text::INVALID_GRANTS))
        })
        .collect()
}

fn unix(date: mongodb::bson::DateTime) -> i64 {
    date.timestamp_millis().div_euclid(1000)
}

fn user_row(view: UserView, actions: UserActions) -> UserRow {
    let local = match view.auth_source {
        AuthSource::Local => true,
    };
    UserRow {
        id: view.id,
        username: view.username,
        display_name: view.display_name,
        email: view.email,
        active: view.active,
        must_change_password: view.must_change_password,
        local,
        roles: view.roles,
        extension: view.extension,
        last_login_unix: view.last_login_at.map(unix),
        actions: UserActionsView {
            edit: actions.edit,
            toggle_active: actions.toggle_active,
            delete: actions.delete,
            reset_password: actions.reset_password,
            set_roles: actions.set_roles,
        },
    }
}

async fn user_rows(
    tenant: &TenantContext,
    actor: &Actor,
    views: Vec<UserView>,
) -> Result<Vec<UserRow>, ManageError> {
    let actions = users::user_actions(tenant, actor, &views)
        .await
        .map_err(user_error)?;
    Ok(views
        .into_iter()
        .zip(actions)
        .map(|(view, a)| user_row(view, a))
        .collect())
}

/// Tutti i ruoli del tenant, pagina dopo pagina.
async fn all_role_views(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<RoleView>, ManageError> {
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let Page { items, next_after } = roles::list_roles(
            state,
            tenant,
            PageRequest {
                limit: PAGE_LIMIT,
                after,
            },
        )
        .await
        .map_err(role_error)?;
        all.extend(items);
        match next_after {
            Some(next) => after = Some(next),
            None => return Ok(all),
        }
    }
}

fn role_choices(actor: &Actor, views: &[RoleView]) -> Vec<RoleChoice> {
    views
        .iter()
        .map(|role| RoleChoice {
            slug: role.slug.clone(),
            name: role.name.clone(),
            is_system: role.is_system,
            assignable: users::can_grant(actor, &role.grants),
        })
        .collect()
}

fn role_row(actor: &Actor, role: RoleView) -> RoleRow {
    let actions = roles::role_actions(actor, &role);
    RoleRow {
        grants: role
            .grants
            .iter()
            .map(|grant| GrantView {
                module: module_name(grant.module),
                level: access(grant.level),
            })
            .collect(),
        slug: role.slug,
        name: role.name,
        description: role.description,
        priority: role.priority,
        is_system: role.is_system,
        users: role.users,
        editable: actions.editable,
        deletable: actions.deletable,
    }
}

fn module_views(actor: &Actor) -> Vec<ModuleView> {
    roles::module_catalog()
        .into_iter()
        .map(|info| ModuleView {
            module: module_name(info.module),
            label: info.label.to_string(),
            description: info.description.to_string(),
            max_level: access(roles::max_level(actor, info.module)),
        })
        .collect()
}

fn new_user(input: UserInput) -> NewUser {
    NewUser {
        username: input.username,
        display_name: input.display_name,
        email: Some(input.email),
        password: Some(input.password).filter(|password| !password.is_empty()),
        roles: input.roles,
    }
}

fn created_view(row: UserRow, created: &CreatedUser) -> CreatedUserView {
    CreatedUserView {
        user: row,
        generated_password: created.generated_password.clone(),
    }
}

/// Chi chiede e dove, per le operazioni del tenant.
struct Caller {
    state: AppState,
    tenant: TenantContext,
    actor: Actor,
}

async fn tenant_caller(t: &str, required: RequiredPermission) -> Result<Caller, ManageError> {
    let user = require_tenant(t, required).await?;
    let state = app_state()?;
    let roles = yggdrasil_acl::resolve_effective_roles(&state.mongo, &user.tenant, &user.user_id)
        .await
        .map_err(|error| {
            tracing::error!("ruoli dell'utente non letti: {error}");
            unavailable()
        })?;
    Ok(Caller {
        actor: Actor::tenant(&user.user_id, &roles),
        tenant: TenantContext {
            db: state.mongo.tenant(&user.tenant),
            slug: user.tenant,
        },
        state,
    })
}

/// Sessione di piattaforma e tenant `slug`.
async fn platform_caller(slug: &str) -> Result<Caller, ManageError> {
    let admin = require_platform().await?;
    let state = app_state()?;
    let not_found = || ManageError::general(text::TENANT_NOT_FOUND);
    let slug = TenantSlug::parse(slug).map_err(|_| not_found())?;
    let found = get_tenant(&state.mongo, &slug).await.map_err(|error| {
        tracing::error!("tenant non letto: {error}");
        unavailable()
    })?;
    if found.is_none() {
        return Err(not_found());
    }
    Ok(Caller {
        actor: Actor::Platform { admin_id: admin.0 },
        tenant: TenantContext {
            db: state.mongo.tenant(&slug),
            slug,
        },
        state,
    })
}

async fn list_view(
    caller: &Caller,
    q: String,
    after: String,
) -> Result<(Vec<UserRow>, Option<String>, Vec<RoleView>), ManageError> {
    let page = users::list_users(
        &caller.state,
        &caller.tenant,
        UserFilter {
            q: Some(q).filter(|q| !q.trim().is_empty()),
            ..UserFilter::default()
        },
        PageRequest {
            limit: PAGE_LIMIT,
            after: Some(after).filter(|after| !after.is_empty()),
        },
    )
    .await
    .map_err(user_error)?;
    let rows = user_rows(&caller.tenant, &caller.actor, page.items).await?;
    let views = all_role_views(&caller.state, &caller.tenant).await?;
    Ok((rows, page.next_after, views))
}

async fn one_row(caller: &Caller, id: &str) -> Result<UserRow, ManageError> {
    let view = users::get_user(&caller.state, &caller.tenant, id)
        .await
        .map_err(user_error)?;
    Ok(user_rows(&caller.tenant, &caller.actor, vec![view])
        .await?
        .remove(0))
}

async fn created_of(caller: &Caller, input: UserInput) -> Result<Value, ManageError> {
    let created = users::create_user(
        &caller.state,
        &caller.tenant,
        &caller.actor,
        new_user(input),
    )
    .await
    .map_err(user_error)?;
    let row = one_row(caller, &created.user.id).await?;
    json_of(created_view(row, &created))
}

async fn reset_of(caller: &Caller, id: String, password: String) -> Result<Value, ManageError> {
    let generated = users::reset_password(
        &caller.state,
        &caller.tenant,
        &caller.actor,
        &id,
        Some(password).filter(|password| !password.is_empty()),
    )
    .await
    .map_err(user_error)?;
    let view = users::get_user(&caller.state, &caller.tenant, &id)
        .await
        .map_err(user_error)?;
    json_of(PasswordResetView {
        username: view.username,
        generated_password: generated,
    })
}

fn role_input_new(input: RoleInput) -> Result<NewRole, ManageError> {
    Ok(NewRole {
        slug: input.slug,
        name: input.name,
        description: Some(input.description),
        priority: Some(input.priority),
        grants: grants_of(&input.grants)?,
    })
}

pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::UsersList { q, after } => {
            let caller = tenant_caller(&t, ELENCO).await?;
            let (rows, next_cursor, views) = list_view(&caller, q, after).await?;
            let self_id = match &caller.actor {
                Actor::Tenant { user_id, .. } => user_id.clone(),
                Actor::Platform { .. } => String::new(),
            };
            json_of(UsersView {
                users: rows,
                next_cursor,
                roles: role_choices(&caller.actor, &views),
                can_write: users::can_write(&caller.actor),
                self_id,
            })
        }
        Op::UserGet { id } => {
            let caller = tenant_caller(&t, LETTURA).await?;
            json_of(one_row(&caller, &id).await?)
        }
        Op::UserCreate { input } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            created_of(&caller, input).await
        }
        Op::UserUpdate { id, input } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            let patch = UserPatch {
                display_name: Some(input.display_name),
                email: Some(Some(input.email)),
                active: Some(input.active),
            };
            users::update_user(&caller.state, &caller.tenant, &caller.actor, &id, patch)
                .await
                .map_err(user_error)?;
            json_of(one_row(&caller, &id).await?)
        }
        Op::UserDelete { id } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            users::delete_user(&caller.state, &caller.tenant, &caller.actor, &id)
                .await
                .map_err(user_error)?;
            Ok(Value::Null)
        }
        Op::UserSetRoles { id, roles } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            users::set_user_roles(&caller.state, &caller.tenant, &caller.actor, &id, roles)
                .await
                .map_err(user_error)?;
            json_of(one_row(&caller, &id).await?)
        }
        Op::UserResetPassword { id, password } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            reset_of(&caller, id, password.0).await
        }
        Op::RolesList => {
            let caller = tenant_caller(&t, ELENCO).await?;
            let views = all_role_views(&caller.state, &caller.tenant).await?;
            json_of(RolesView {
                roles: views
                    .into_iter()
                    .map(|role| role_row(&caller.actor, role))
                    .collect(),
                modules: module_views(&caller.actor),
                max_priority: roles::max_priority(&caller.actor),
                can_write: users::can_write(&caller.actor),
            })
        }
        Op::RoleGet { slug } => {
            let caller = tenant_caller(&t, LETTURA).await?;
            let view = roles::get_role(&caller.state, &caller.tenant, &slug)
                .await
                .map_err(role_error)?;
            json_of(role_row(&caller.actor, view))
        }
        Op::RoleCreate { input } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            let view = roles::create_role(
                &caller.state,
                &caller.tenant,
                &caller.actor,
                role_input_new(input)?,
            )
            .await
            .map_err(role_error)?;
            json_of(role_row(&caller.actor, view))
        }
        Op::RoleUpdate { input } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            let patch = RolePatch {
                name: Some(input.name),
                description: Some(Some(input.description)),
                priority: Some(input.priority),
                grants: Some(grants_of(&input.grants)?),
            };
            let view = roles::update_role(
                &caller.state,
                &caller.tenant,
                &caller.actor,
                &input.slug,
                patch,
            )
            .await
            .map_err(role_error)?;
            json_of(role_row(&caller.actor, view))
        }
        Op::RoleDelete { slug } => {
            let caller = tenant_caller(&t, SCRITTURA).await?;
            roles::delete_role(&caller.state, &caller.tenant, &caller.actor, &slug)
                .await
                .map_err(role_error)?;
            Ok(Value::Null)
        }
        Op::ModuleCatalog => {
            let caller = tenant_caller(&t, ELENCO).await?;
            json_of(module_views(&caller.actor))
        }
        Op::PasswordChange {
            current_password,
            new_password,
        } => change_password(&t, &current_password.0, &new_password.0).await,
        Op::PlatformTenantUsersList { slug } => {
            let caller = platform_caller(&slug).await?;
            let (rows, _next, views) = list_view(&caller, String::new(), String::new()).await?;
            json_of(PlatformTenantUsersView {
                tenant: slug,
                users: rows,
                roles: role_choices(&caller.actor, &views),
            })
        }
        Op::PlatformTenantUserCreate { slug, input } => {
            let caller = platform_caller(&slug).await?;
            created_of(&caller, input).await
        }
        Op::PlatformTenantUserSetRoles { slug, id, roles } => {
            let caller = platform_caller(&slug).await?;
            users::set_user_roles(&caller.state, &caller.tenant, &caller.actor, &id, roles)
                .await
                .map_err(user_error)?;
            json_of(one_row(&caller, &id).await?)
        }
        Op::PlatformTenantUserResetPassword { slug, id, password } => {
            let caller = platform_caller(&slug).await?;
            reset_of(&caller, id, password.0).await
        }
        _ => Err(unavailable()),
    }
}

/// Cambio della propria password: ammesso anche con la sessione limitata
/// (`TenantSelf`); le altre sessioni si chiudono, questa resta.
async fn change_password(t: &str, current: &str, new: &str) -> Result<Value, ManageError> {
    let (state, tenant, user_id) = crate::ui_auth::require_tenant_self(t).await?;
    let token = session_token(&state).ok_or_else(unavailable)?;
    users::change_own_password(&state, &tenant, &user_id, current, new, &token)
        .await
        .map_err(user_error)?;
    Ok(Value::Null)
}

/// Token della sessione nel cookie della chiamata sintetica.
fn session_token(state: &AppState) -> Option<String> {
    use axum_extra::extract::cookie::SignedCookieJar;
    let parts = leptos::prelude::use_context::<axum::http::request::Parts>()?;
    let jar = SignedCookieJar::from_headers(&parts.headers, state.key.clone());
    let cookie = jar.get(crate::auth::SESSION_COOKIE_NAME)?;
    Some(
        yggdrasil_auth::session::split_session_cookie(cookie.value())
            .1
            .to_string(),
    )
}
