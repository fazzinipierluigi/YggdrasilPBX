//! Pannello dei token personali (Fase 4, pezzo 10, spec §19): «I miei
//! token» (`/:tenant/admin/me/tokens`, accesso `TenantSelf`) e «Token
//! personali» (`/:tenant/admin/personal-tokens`, `Users`), con le server
//! function di `yggdrasil_ui::server::personal_tokens` e le operazioni della
//! TUI (stesso [`BACKEND`]).
//!
//! Le regole (spec §7-§8) stanno solo in `services::personal_tokens`: qui la
//! guardia di rotta, chi agisce (`Actor::tenant` dai ruoli assegnati, mai il
//! breakglass), la conversione dei campi e le viste. Le funzioni «mie»
//! ricavano il proprietario dalla sessione ([`tenant_self`]), mai da un
//! argomento; quelle dell'amministratore chiedono `Users`. Quello che chi
//! guarda può fare lo calcolano i servizi
//! ([`personal_tokens::can_create`], [`personal_tokens::admin_revoke_allowed`]).
//!
//! Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::personal_tokens`, mappati da [`manage_error`]: non quelli
//! delle applicazioni); il valore di un token esce solo nella risposta di
//! `ui_my_token_create` e mai nel log.

use crate::services::ServiceError;
use crate::services::actor::Actor;
use crate::services::page::PageRequest;
use crate::services::personal_tokens::{
    self, NewPersonalToken, PersonalTokenDetail, PersonalTokenView,
};
use crate::services::roles;
use crate::services::users::{self as users_service, UserFilter};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::with_status;
use crate::ui_users::{access_level, grant_entries, module_key};
use mongodb::bson::DateTime;
use yggdrasil_acl::{GrantEntry, Level, Module, RequiredPermission, grantable_to_personal_tokens};
use yggdrasil_ui::personal_tokens as texts;
use yggdrasil_ui::server::{
    CreatedPersonalTokenView, GrantView, ManageError, ManageFuture, MyTokensPage,
    NewPersonalTokenInput, PersonalTokenDetailView, PersonalTokenRow, PersonalTokensBackend,
    PersonalTokensPage, SERVICE_UNAVAILABLE, TokenGrantChoice,
};

pub const BACKEND: PersonalTokensBackend = PersonalTokensBackend {
    ui_my_tokens,
    ui_my_token_get,
    ui_my_token_create,
    ui_my_token_revoke,
    ui_personal_tokens,
    ui_personal_token_get,
    ui_personal_token_revoke,
};

const fn users_permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Users,
        level,
    }
}

const USERS_ELENCO: RequiredPermission = users_permission(Level::Elenco);
const USERS_LETTURA: RequiredPermission = users_permission(Level::Lettura);
const USERS_SCRITTURA: RequiredPermission = users_permission(Level::Scrittura);

/// Voci per pagina degli elenchi dei token: sempre sotto il tetto di
/// [`MAX_PAGE_LIMIT`] dei servizi.
const PAGE_LIMIT: u32 = 50;
/// Tetto della paginazione dei servizi: voci al più per pagina.
const MAX_PAGE_LIMIT: u32 = 200;

// ------------------------------------------------------------- accesso ----

/// Stato, contesto del tenant e chi agisce (con i ruoli assegnati, senza il
/// breakglass) per una funzione «mia»: il proprietario è l'utente della
/// sessione, qualunque ruolo abbia.
async fn tenant_self(tenant: &str) -> Result<(AppState, TenantContext, Actor), ManageError> {
    let (state, context, principal) = crate::ui_auth::require_tenant_self_principal(tenant)
        .await
        .map_err(ManageError::from)?;
    let actor = Actor::tenant(&principal.user_id, &principal.roles);
    Ok((state, context, actor))
}

/// Come [`tenant_self`] per una funzione dell'amministratore, dopo la
/// guardia con `required`.
async fn tenant_admin(
    tenant: &str,
    required: RequiredPermission,
) -> Result<(AppState, TenantContext, Actor), ManageError> {
    let (state, context, principal) = crate::ui_auth::require_tenant_principal(tenant, required)
        .await
        .map_err(ManageError::from)?;
    let actor = Actor::tenant(&principal.user_id, &principal.roles);
    Ok((state, context, actor))
}

// -------------------------------------------------------------- errori ----

/// Messaggio dell'elenco chiuso (con il campo) per un esito dei servizi dei
/// token personali: lo usano il pannello e la TUI, così dicono lo stesso
/// testo. Il testo del dominio non esce mai.
pub(crate) fn manage_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } => ManageError::at(
            field,
            match field {
                "label" => texts::INVALID_LABEL,
                "expires_at" => texts::INVALID_EXPIRES,
                "grants" => texts::INVALID_GRANTS,
                "status" => texts::INVALID_STATUS,
                _ => yggdrasil_ui::server::INVALID_VALUE,
            },
        ),
        ServiceError::NotFound => ManageError::general(texts::NOT_FOUND),
        ServiceError::Forbidden => ManageError::general(texts::FORBIDDEN),
        ServiceError::LimitReached { message } => ManageError::general(limit_text(&message)),
        ServiceError::Busy { .. } | ServiceError::Modified => {
            ManageError::general(yggdrasil_ui::users::BUSY)
        }
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// Testo del limite raggiunto: quello del tenant se il messaggio del
/// servizio nomina il tetto per tenant, altrimenti quello per utente.
fn limit_text(message: &str) -> &'static str {
    if message.contains(&format!("{} ", personal_tokens::MAX_ACTIVE_PER_TENANT)) {
        texts::LIMIT_TENANT
    } else {
        texts::LIMIT_USER
    }
}

/// [`manage_error`] con lo stato HTTP sulla risposta.
fn fail(error: ServiceError) -> ManageError {
    let status = error.status();
    with_status(status, manage_error(error))
}

// --------------------------------------------------------------- viste ----

fn unix(at: DateTime) -> i64 {
    at.timestamp_millis().div_euclid(1000)
}

fn status_code(status: crate::services::applications::TokenStatus) -> &'static str {
    use crate::services::applications::TokenStatus;
    match status {
        TokenStatus::Active => "active",
        TokenStatus::Expired => "expired",
        TokenStatus::Revoked => "revoked",
    }
}

/// Riga di un token: mai il valore né l'hash (il servizio non li dà).
pub(crate) fn row_from_view(token: &PersonalTokenView, can_revoke: bool) -> PersonalTokenRow {
    PersonalTokenRow {
        id: token.id.clone(),
        label: token.label.clone(),
        prefix: token.prefix.clone(),
        user_id: token.user.id.clone(),
        username: token.user.username.clone(),
        display_name: token.user.display_name.clone(),
        grants_label: texts::grants_label(token.grants.as_ref().map(Vec::len)),
        me_access: token.me_access,
        expires_at: unix(token.expires_at),
        last_used_at: token.last_used_at.map(unix),
        status: status_code(token.status).to_string(),
        can_revoke,
    }
}

fn detail_view(detail: PersonalTokenDetail, can_revoke: bool) -> PersonalTokenDetailView {
    PersonalTokenDetailView {
        row: row_from_view(&detail.token, can_revoke),
        usable: detail.usable,
        unusable_reason: detail
            .unusable_reason
            .map(|reason| reason.as_str().to_string()),
        permissions: detail
            .permissions
            .into_iter()
            .filter(|(_, level)| *level != Level::Nessuno)
            .map(|(module, level)| {
                (
                    module.label_it().to_string(),
                    yggdrasil_ui::users::level_label(access_level(level)).to_string(),
                )
            })
            .collect(),
    }
}

/// Moduli che `actor` può concedere a un token suo: quelli concedibili ai
/// token personali con un livello proprio, con il livello proprio come
/// massimo, nell'ordine del catalogo.
pub(crate) fn choices(actor: &Actor) -> Vec<TokenGrantChoice> {
    let Actor::Tenant { own, .. } = actor else {
        return Vec::new();
    };
    roles::module_catalog()
        .into_iter()
        .filter(|info| grantable_to_personal_tokens(info.module))
        .filter_map(|info| {
            let level = own.get(&info.module).copied().unwrap_or(Level::Nessuno);
            (level != Level::Nessuno).then(|| TokenGrantChoice {
                module: module_key(info.module),
                label: info.label.to_string(),
                max_level: yggdrasil_ui::users::level_label(access_level(level)).to_string(),
            })
        })
        .collect()
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Token nuovo dai campi del modulo: la scadenza è `now` più i giorni
/// scelti, che devono essere una delle durate ammesse (altrimenti errore di
/// `expires_at`); con `all_permissions` `grants` è `None`, altrimenti le
/// voci scelte (le `Nessuno` si tolgono, un modulo sconosciuto è l'errore di
/// `grants`).
pub(crate) fn new_token(
    input: NewPersonalTokenInput,
    now: DateTime,
) -> Result<NewPersonalToken, ManageError> {
    if !texts::EXPIRY_CHOICES.contains(&input.days) {
        return Err(with_status(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            ManageError::at("expires_at", texts::INVALID_EXPIRES),
        ));
    }
    let grants = if input.all_permissions {
        None
    } else {
        Some(grants_of(&input.grants)?)
    };
    Ok(NewPersonalToken {
        label: non_empty(input.label),
        expires_at: DateTime::from_millis(
            now.timestamp_millis() + i64::from(input.days) * 86_400_000,
        ),
        grants,
        me_access: input.me_access,
    })
}

/// Errore del campo `grants` (422).
fn invalid_grants() -> ManageError {
    with_status(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        ManageError::at("grants", texts::INVALID_GRANTS),
    )
}

/// Voci dei permessi dalle coppie modulo e livello del modulo.
fn grants_of(pairs: &[(String, String)]) -> Result<Vec<GrantEntry>, ManageError> {
    let views = pairs
        .iter()
        .map(|(module, level)| {
            yggdrasil_ui::users::level_from_label(level)
                .map(|level| GrantView {
                    module: module.clone(),
                    level,
                })
                .ok_or_else(invalid_grants)
        })
        .collect::<Result<Vec<_>, _>>()?;
    grant_entries(&views).map_err(|_| invalid_grants())
}

fn cursor(after: String) -> Option<String> {
    non_empty(after)
}

// ----------------------------------------------------------- funzioni ----

fn ui_my_tokens(tenant: String, after: String) -> ManageFuture<MyTokensPage> {
    Box::pin(async move {
        let (state, context, actor) = tenant_self(&tenant).await?;
        let Actor::Tenant { user_id, .. } = &actor else {
            return Err(fail(ServiceError::Forbidden));
        };
        let page = personal_tokens::list_own(
            &state,
            &context,
            user_id,
            None,
            PageRequest {
                limit: PAGE_LIMIT,
                after: cursor(after),
            },
        )
        .await
        .map_err(fail)?;
        Ok(MyTokensPage {
            items: page
                .items
                .iter()
                .map(|token| row_from_view(token, true))
                .collect(),
            next_after: page.next_after,
            can_create: personal_tokens::can_create(&actor),
            choices: choices(&actor),
        })
    })
}

fn ui_my_token_get(tenant: String, id: String) -> ManageFuture<PersonalTokenDetailView> {
    Box::pin(async move {
        let (state, context, actor) = tenant_self(&tenant).await?;
        let Actor::Tenant { user_id, .. } = &actor else {
            return Err(fail(ServiceError::NotFound));
        };
        let detail = personal_tokens::get_own(&state, &context, user_id, &id)
            .await
            .map_err(fail)?;
        Ok(detail_view(detail, true))
    })
}

fn ui_my_token_create(
    tenant: String,
    input: NewPersonalTokenInput,
) -> ManageFuture<CreatedPersonalTokenView> {
    Box::pin(async move {
        let (state, context, actor) = tenant_self(&tenant).await?;
        // Il permesso proprio prima del corpo (spec §8.4): chi non può
        // creare riceve `forbidden`, non un errore di campo.
        if !personal_tokens::can_create(&actor) {
            return Err(fail(ServiceError::Forbidden));
        }
        let new = new_token(input, DateTime::now())?;
        let created = personal_tokens::create_token(&state, &context, &actor, new)
            .await
            .map_err(fail)?;
        Ok(CreatedPersonalTokenView {
            token: row_from_view(&created.token, true),
            value: created.value,
        })
    })
}

fn ui_my_token_revoke(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, actor) = tenant_self(&tenant).await?;
        personal_tokens::revoke_own(&state, &context, &actor, &id)
            .await
            .map_err(fail)
    })
}

/// Utenti per il filtro dell'amministratore, come id e «Nome (utente)»: solo
/// la prima pagina, al più [`MAX_PAGE_LIMIT`] utenti.
async fn user_choices(
    state: &AppState,
    context: &TenantContext,
) -> Result<Vec<(String, String)>, ManageError> {
    let page = users_service::list_users(
        state,
        context,
        UserFilter::default(),
        PageRequest {
            limit: MAX_PAGE_LIMIT,
            after: None,
        },
    )
    .await
    .map_err(fail)?;
    Ok(page
        .items
        .into_iter()
        .map(|user| {
            (
                user.id,
                yggdrasil_ui::users::user_label(&user.display_name, &user.username),
            )
        })
        .collect())
}

fn ui_personal_tokens(
    tenant: String,
    user_id: String,
    status: String,
    after: String,
) -> ManageFuture<PersonalTokensPage> {
    Box::pin(async move {
        let (state, context, actor) = tenant_admin(&tenant, USERS_ELENCO).await?;
        let page = personal_tokens::list_tenant(
            &state,
            &context,
            non_empty(user_id),
            non_empty(status),
            PageRequest {
                limit: PAGE_LIMIT,
                after: cursor(after),
            },
        )
        .await
        .map_err(fail)?;
        let allowed = personal_tokens::admin_revoke_allowed(&context, &actor, &page.items).await;
        Ok(PersonalTokensPage {
            items: page
                .items
                .iter()
                .zip(allowed)
                .map(|(token, can_revoke)| row_from_view(token, can_revoke))
                .collect(),
            next_after: page.next_after,
            users: user_choices(&state, &context).await?,
        })
    })
}

fn ui_personal_token_get(tenant: String, id: String) -> ManageFuture<PersonalTokenDetailView> {
    Box::pin(async move {
        let (state, context, actor) = tenant_admin(&tenant, USERS_LETTURA).await?;
        let detail = personal_tokens::get_any(&state, &context, &id)
            .await
            .map_err(fail)?;
        let can_revoke = personal_tokens::admin_revoke_allowed(
            &context,
            &actor,
            std::slice::from_ref(&detail.token),
        )
        .await
        .first()
        .copied()
        .unwrap_or(false);
        Ok(detail_view(detail, can_revoke))
    })
}

fn ui_personal_token_revoke(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, actor) = tenant_admin(&tenant, USERS_SCRITTURA).await?;
        personal_tokens::revoke_as_admin(&state, &context, &actor, &id)
            .await
            .map_err(fail)
    })
}

// Accessi dichiarati delle pagine e delle server function dell'amministratore
// (quelle «mie» sono `TenantSelf`, senza permesso del tenant da dichiarare).
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.personal_tokens", route: "GET /{tenant}/admin/personal-tokens" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Elenco, operation: "ui.manage.personal_tokens_list", route: "POST /api/ui_personal_tokens" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Lettura, operation: "ui.manage.personal_token_get", route: "POST /api/ui_personal_token_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Users, level: Level::Scrittura, operation: "ui.manage.personal_token_revoke", route: "POST /api/ui_personal_token_revoke" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::applications::TokenStatus;
    use crate::services::personal_tokens::{PersonalTokenView, TokenOwner};
    use yggdrasil_acl::GrantEntry;

    fn view(grants: Option<Vec<GrantEntry>>) -> PersonalTokenView {
        PersonalTokenView {
            id: "0123456789abcdef".to_string(),
            label: Some("script".to_string()),
            prefix: "yggp_acme_0123456789abcdef".to_string(),
            user: TokenOwner {
                id: "u1".to_string(),
                username: "mrossi".to_string(),
                display_name: "Mario Rossi".to_string(),
            },
            grants,
            me_access: true,
            created_at: DateTime::from_millis(1_000_000),
            expires_at: DateTime::from_millis(9_000_000),
            last_used_at: None,
            revoked_at: None,
            revoked_by: None,
            status: TokenStatus::Active,
        }
    }

    #[test]
    fn row_from_view_has_prefix_and_no_value() {
        let row = row_from_view(&view(None), true);
        assert_eq!(row.prefix, "yggp_acme_0123456789abcdef");
        assert_eq!(row.grants_label, "Tutti i miei permessi");
        assert_eq!(row.status, "active");
        assert_eq!(row.expires_at, 9_000);
        assert_eq!(row.last_used_at, None);
        assert_eq!(row.username, "mrossi");
        assert!(row.me_access && row.can_revoke);
        let json = serde_json::to_string(&row).unwrap();
        assert!(
            !json.contains("secret") && !json.contains("\"value\""),
            "{json}"
        );

        let some = row_from_view(
            &view(Some(vec![GrantEntry {
                module: Module::Cdr,
                level: Level::Lettura,
            }])),
            false,
        );
        assert_eq!(some.grants_label, "1 modulo");
        assert!(!some.can_revoke);
    }

    #[test]
    fn choices_only_grantable_with_own_max() {
        let actor = Actor::Tenant {
            user_id: "u1".to_string(),
            own: [
                (Module::Cdr, Level::Lettura),
                (Module::Extensions, Level::Scrittura),
                (Module::Users, Level::Scrittura),
                (Module::PersonalTokens, Level::Scrittura),
                (Module::Queues, Level::Nessuno),
            ]
            .into_iter()
            .collect(),
            priority: 10,
        };
        let chosen = choices(&actor);
        let modules: Vec<&str> = chosen.iter().map(|c| c.module.as_str()).collect();
        assert_eq!(modules, vec!["Extensions", "Cdr"]);
        let cdr = chosen.iter().find(|c| c.module == "Cdr").unwrap();
        assert_eq!(cdr.max_level, "Lettura");
        assert_eq!(cdr.label, Module::Cdr.label_it());
        assert!(
            choices(&Actor::Platform {
                admin_id: "p".to_string()
            })
            .is_empty()
        );
    }

    #[test]
    fn create_days_only_fixed_choices() {
        let now = DateTime::from_millis(1_000_000_000_000);
        let input = |days| NewPersonalTokenInput {
            label: "  ".to_string(),
            days,
            all_permissions: true,
            grants: Vec::new(),
            me_access: true,
        };
        let error = new_token(input(45), now).unwrap_err();
        assert_eq!(error.field.as_deref(), Some("expires_at"));
        assert_eq!(error.message, texts::INVALID_EXPIRES);
        for days in texts::EXPIRY_CHOICES {
            let new = new_token(input(days), now).unwrap();
            assert_eq!(
                new.expires_at.timestamp_millis(),
                now.timestamp_millis() + i64::from(days) * 86_400_000
            );
            assert_eq!(new.label, None);
            assert_eq!(new.grants, None);
        }
        let some = NewPersonalTokenInput {
            label: " ci ".to_string(),
            days: 7,
            all_permissions: false,
            grants: vec![
                ("Cdr".to_string(), "Lettura".to_string()),
                ("Extensions".to_string(), "Nessuno".to_string()),
            ],
            me_access: false,
        };
        let new = new_token(some, now).unwrap();
        assert_eq!(new.label.as_deref(), Some("ci"));
        assert_eq!(
            new.grants,
            Some(vec![GrantEntry {
                module: Module::Cdr,
                level: Level::Lettura
            }])
        );
        let bad = NewPersonalTokenInput {
            label: String::new(),
            days: 7,
            all_permissions: false,
            grants: vec![("Inesistente".to_string(), "Lettura".to_string())],
            me_access: true,
        };
        assert_eq!(
            new_token(bad, now).unwrap_err().field.as_deref(),
            Some("grants")
        );
    }

    /// I due limiti, con i messaggi come li scrive il servizio (costruiti dalle
    /// sue costanti).
    #[test]
    fn limit_text_follows_the_service_messages() {
        use crate::services::personal_tokens::{MAX_ACTIVE_PER_TENANT, MAX_ACTIVE_PER_USER};
        let user =
            format!("al massimo {MAX_ACTIVE_PER_USER} token personali attivi: revocarne uno");
        let tenant =
            format!("al massimo {MAX_ACTIVE_PER_TENANT} token personali attivi per tenant");
        assert_eq!(limit_text(&user), texts::LIMIT_USER);
        assert_eq!(limit_text(&tenant), texts::LIMIT_TENANT);
        assert_eq!(
            manage_error(ServiceError::LimitReached { message: tenant }).message,
            texts::LIMIT_TENANT
        );
    }

    #[test]
    fn errors_use_our_texts() {
        let limit = manage_error(ServiceError::LimitReached {
            message: "al massimo 10 token personali attivi: revocarne uno".to_string(),
        });
        assert_eq!(limit.message, texts::LIMIT_USER);
        let tenant = manage_error(ServiceError::LimitReached {
            message: "al massimo 500 token personali attivi per tenant".to_string(),
        });
        assert_eq!(tenant.message, texts::LIMIT_TENANT);
        assert_eq!(
            manage_error(ServiceError::NotFound).message,
            texts::NOT_FOUND
        );
        assert_eq!(
            manage_error(ServiceError::Forbidden).message,
            texts::FORBIDDEN
        );
        for (field, text) in [
            ("label", texts::INVALID_LABEL),
            ("expires_at", texts::INVALID_EXPIRES),
            ("grants", texts::INVALID_GRANTS),
            ("status", texts::INVALID_STATUS),
        ] {
            let error = manage_error(ServiceError::Invalid {
                field,
                message: "testo del dominio".to_string(),
            });
            assert_eq!(error.field.as_deref(), Some(field));
            assert_eq!(error.message, text);
        }
        let cursor = manage_error(ServiceError::Invalid {
            field: "cursor",
            message: "testo del dominio".to_string(),
        });
        assert!(!cursor.message.contains("dominio"));
    }
}
