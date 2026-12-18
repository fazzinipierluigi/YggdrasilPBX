//! API REST v1 (spec Fase 4 §10.1): errore unico, paginazione a cursore,
//! estrattori della sessione, guardia di rotta e OpenAPI 3.1.
//!
//! Le rotte stanno in [`all_routes`]: [`V1_ROUTES`] (pezzi 1-6) più le
//! `ROUTES` dei moduli della configurazione del tenant (pezzo 7a:
//! [`extensions`], [`trunks`], [`call_routes`], [`classes`], [`schedules`],
//! [`settings`]; pezzo 7b: [`sounds`], [`ivrs`], [`ring_groups`], [`paging`],
//! [`parking`], [`conferences`], [`voicemail`], [`recordings`], [`queues`];
//! pezzo 8a: [`phones`], [`provisioning`], [`phone_files`],
//! [`platform_provisioning`]; pezzo 8b: [`platform_security`],
//! [`platform_backup`], [`platform_sip_tls`] e [`docs`], la pagina della
//! documentazione, che non sta nell'OpenAPI; pezzo 9: [`webhooks`] e
//! [`platform_webhooks`]; pezzo 10: [`me_tokens`] e [`personal_tokens`]).
//! Da lì nascono il router e i controlli d'inventario (ogni
//! rotta è nell'OpenAPI e dichiara il permesso): aggiungere una rotta v1 vuol
//! dire aggiungere una riga a una di quelle liste, il suo `#[utoipa::path]`
//! in [`ApiDoc`] o nel `Doc` del modulo (uniti da [`openapi`]) e la sua
//! `PermissionDeclaration` (o `SelfRoute`).

/// Dichiara un permesso di modulo per una rotta del tenant (modulo `Users`
/// se non indicato): `declare!(Extensions, Elenco, "api_v1.extensions.list",
/// "GET /api/v1/extensions")`. Definita prima dei moduli, con i percorsi
/// completi, così la usano anche i moduli figli.
macro_rules! declare {
    ($level:ident, $operation:literal, $route:literal) => {
        declare!(Users, $level, $operation, $route);
    };
    ($module:ident, $level:ident, $operation:literal, $route:literal) => {
        inventory::submit! {
            yggdrasil_acl::PermissionDeclaration {
                module: yggdrasil_acl::Module::$module,
                level: yggdrasil_acl::Level::$level,
                operation: $operation,
                route: $route,
            }
        }
    };
}

/// Dichiara una rotta della piattaforma (`platform!("GET /api/v1/platform/…")`,
/// una [`PlatformRoute`] nell'inventario). Definita prima dei moduli, come
/// `declare!`, così la usano anche i moduli figli.
macro_rules! platform {
    ($route:literal) => {
        inventory::submit! { $crate::api_v1::PlatformRoute { route: $route } }
    };
}

pub mod actuators;
pub mod applications;
pub mod call_routes;
pub mod calls;
pub mod cdr;
pub mod classes;
pub mod conferences;
pub mod contacts;
pub mod credential;
pub mod docs;
pub mod dynamic_routes;
mod error;
pub mod events;
pub mod extensions;
mod extract;
pub mod ivrs;
pub mod me;
pub mod me_tokens;
mod page;
pub mod paging;
pub mod parking;
pub mod personal;
pub mod personal_tokens;
pub mod phone_files;
pub mod phones;
pub mod platform;
pub mod platform_backup;
pub mod platform_provisioning;
pub mod platform_scripts;
pub mod platform_security;
pub mod platform_sip_tls;
pub mod platform_webhooks;
pub mod presence;
pub mod provisioning;
pub mod queues;
pub mod recordings;
pub mod ring_groups;
pub mod roles;
pub mod schedules;
pub mod scripts;
pub mod settings;
pub mod sounds;
pub mod trunks;
pub mod users;
pub mod vault;
pub mod voicemail;
pub mod webhooks;

pub use error::{ApiError, ErrorBody, ErrorDetail};
pub use extract::{
    TENANT_HEADER, V1Caller, V1Json, V1Me, V1Platform, V1Query, V1Tenant, V1User, v1_permission,
    v1_permission_or_own_extension,
};
pub(crate) use extract::{
    authenticate_bearer_value, authenticate_ws_upgrade, bearer_token, recheck_credential,
    tenant_header,
};
pub use page::{Cursor, DEFAULT_LIMIT, ListQuery, ListResponse, MAX_LIMIT};

use crate::tenant::AppState;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{StatusCode, header};
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, any, delete, get, patch, post, put};
use axum::{Extension, Json, Router};
use utoipa::OpenApi;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::contacts::{MAX_IMPORT_BYTES, MAX_PERSONAL_IMPORT_BYTES};

/// Una rotta della v1: metodo, percorso completo e costruttore del suo
/// `MethodRouter` (con la guardia di rotta già applicata).
pub struct V1Route {
    pub method: &'static str,
    pub path: &'static str,
    pub handler: fn() -> MethodRouter<AppState>,
}

/// Tutte le rotte della v1. Le rotte del tenant hanno la guardia
/// [`v1_permission`] (e la loro `PermissionDeclaration` più sotto); quelle di
/// `me` chiedono l'utente della sessione o del suo token personale
/// ([`V1Me`]), il cambio della password solo la sessione ([`V1User`]),
/// `credential` qualunque credenziale del tenant ([`V1Tenant`]); quelle della
/// piattaforma estraggono [`V1Platform`].
pub const V1_ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/openapi.json",
        handler: || get(openapi_json),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/users",
        handler: || get(users::list).route_layer(v1_permission(Module::Users, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/users",
        handler: || post(users::create).route_layer(v1_permission(Module::Users, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/users/{id}",
        handler: || get(users::get_one).route_layer(v1_permission(Module::Users, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/users/{id}",
        handler: || patch(users::patch).route_layer(v1_permission(Module::Users, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/users/{id}",
        handler: || {
            delete(users::delete_one).route_layer(v1_permission(Module::Users, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/users/{id}/roles",
        handler: || {
            put(users::set_roles).route_layer(v1_permission(Module::Users, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/users/{id}/password-reset",
        handler: || {
            post(users::password_reset).route_layer(v1_permission(Module::Users, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/roles",
        handler: || get(roles::list).route_layer(v1_permission(Module::Users, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/roles",
        handler: || post(roles::create).route_layer(v1_permission(Module::Users, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/roles/{slug}",
        handler: || get(roles::get_one).route_layer(v1_permission(Module::Users, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/roles/{slug}",
        handler: || patch(roles::patch).route_layer(v1_permission(Module::Users, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/roles/{slug}",
        handler: || {
            delete(roles::delete_one).route_layer(v1_permission(Module::Users, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/permissions/modules",
        handler: || get(roles::modules).route_layer(v1_permission(Module::Users, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/applications",
        handler: || {
            get(applications::list).route_layer(v1_permission(Module::Applications, Level::Elenco))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/applications",
        handler: || {
            post(applications::create)
                .route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/applications/{id}",
        handler: || {
            get(applications::get_one)
                .route_layer(v1_permission(Module::Applications, Level::Lettura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/applications/{id}",
        handler: || {
            patch(applications::patch)
                .route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/applications/{id}",
        handler: || {
            delete(applications::delete_one)
                .route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/applications/{id}/tokens",
        handler: || {
            post(applications::create_token)
                .route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/applications/{id}/tokens/{token_id}",
        handler: || {
            delete(applications::revoke_token)
                .route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/contacts",
        handler: || get(contacts::list).route_layer(v1_permission(Module::Contacts, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/contacts",
        handler: || {
            post(contacts::create).route_layer(v1_permission(Module::Contacts, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/contacts/{id}",
        handler: || {
            get(contacts::get_one).route_layer(v1_permission(Module::Contacts, Level::Lettura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/contacts/{id}",
        handler: || {
            patch(contacts::patch).route_layer(v1_permission(Module::Contacts, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/contacts/{id}",
        handler: || {
            delete(contacts::delete_one)
                .route_layer(v1_permission(Module::Contacts, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/contacts/bulk-delete",
        handler: || {
            post(contacts::bulk_delete)
                .route_layer(v1_permission(Module::Contacts, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/contacts/lookup",
        handler: || {
            get(contacts::lookup).route_layer(v1_permission(Module::Contacts, Level::Elenco))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/contacts/export",
        handler: || {
            get(contacts::export).route_layer(v1_permission(Module::Contacts, Level::Lettura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/contacts/import",
        handler: || {
            post(contacts::import)
                .layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES))
                .route_layer(v1_permission(Module::Contacts, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/contacts/settings",
        handler: || {
            get(contacts::settings_get).route_layer(v1_permission(Module::Contacts, Level::Lettura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/contacts/settings",
        handler: || {
            put(contacts::settings_put)
                .route_layer(v1_permission(Module::Contacts, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/cdr",
        handler: || get(cdr::search).route_layer(v1_permission(Module::Cdr, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/cdr/export",
        handler: || get(cdr::export).route_layer(v1_permission(Module::Cdr, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/cdr/{id}",
        handler: || get(cdr::get_one).route_layer(v1_permission(Module::Cdr, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/calls/active",
        handler: || {
            get(calls::tenant_active).route_layer(v1_permission(Module::ActiveCalls, Level::Elenco))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/calls",
        handler: || {
            post(calls::click_to_call).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/calls",
        handler: || {
            get(calls::list).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Elenco,
            ))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/calls/{id}",
        handler: || {
            get(calls::get_one).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Lettura,
            ))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/calls/{id}",
        handler: || {
            delete(calls::hangup).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/calls/{id}/hold",
        handler: || {
            post(calls::hold).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/calls/{id}/resume",
        handler: || {
            post(calls::resume).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/calls/{id}/transfer",
        handler: || {
            post(calls::transfer).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/calls/{id}/transfer/complete",
        handler: || {
            post(calls::transfer_complete).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/calls/{id}/transfer/cancel",
        handler: || {
            post(calls::transfer_cancel).route_layer(v1_permission_or_own_extension(
                Module::CallControl,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/presence",
        handler: || get(presence::list).route_layer(v1_permission(Module::Presence, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/presence/{extension}",
        handler: || {
            get(presence::get_one).route_layer(v1_permission(Module::Presence, Level::Lettura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/presence/{extension}",
        handler: || {
            patch(presence::patch).route_layer(v1_permission_or_own_extension(
                Module::Presence,
                Level::Scrittura,
            ))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/credential",
        handler: || get(credential::get_credential),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/events",
        handler: || get(events::open),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/events/types",
        handler: || get(events::types),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me",
        handler: || get(me::get_me),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/me/password",
        handler: || post(me::change_password),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me/contacts",
        handler: || get(personal::list),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/me/contacts",
        handler: || post(personal::create),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me/contacts/{id}",
        handler: || get(personal::get_one),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/me/contacts/{id}",
        handler: || patch(personal::patch),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/me/contacts/{id}",
        handler: || delete(personal::delete_one),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/me/contacts/bulk-delete",
        handler: || post(personal::bulk_delete),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/me/contacts/delete-all",
        handler: || post(personal::delete_all),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me/contacts/lookup",
        handler: || get(personal::lookup),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me/contacts/export",
        handler: || get(personal::export),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/me/contacts/import",
        handler: || post(personal::import).layer(DefaultBodyLimit::max(MAX_PERSONAL_IMPORT_BYTES)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me/settings",
        handler: || get(personal::settings_get),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/me/settings",
        handler: || patch(personal::settings_patch),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/tenants/{slug}/users",
        handler: || get(platform::list_users),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/tenants/{slug}/users",
        handler: || post(platform::create_user),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/platform/tenants/{slug}/users/{id}/roles",
        handler: || put(platform::set_roles),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/tenants/{slug}/users/{id}/password-reset",
        handler: || post(platform::password_reset),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/tenants/{slug}/roles",
        handler: || get(platform::list_roles),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/calls/active",
        handler: || get(calls::platform_active),
    },
];

/// Rotta della v1 riservata all'amministratore della piattaforma (sessione
/// `ygg_platform_session`, estrattore [`V1Platform`]). L'inventario esige una
/// voce per ogni rotta `/api/v1/platform/*` di [`V1_ROUTES`], e un test prova
/// che ciascuna rifiuti chi non ha quella sessione.
pub struct PlatformRoute {
    pub route: &'static str,
}

inventory::collect!(PlatformRoute);

platform!("GET /api/v1/platform/tenants/{slug}/users");
platform!("POST /api/v1/platform/tenants/{slug}/users");
platform!("PUT /api/v1/platform/tenants/{slug}/users/{id}/roles");
platform!("POST /api/v1/platform/tenants/{slug}/users/{id}/password-reset");
platform!("GET /api/v1/platform/tenants/{slug}/roles");
platform!("GET /api/v1/platform/calls/active");

declare!(Elenco, "api_v1.users.list", "GET /api/v1/users");
declare!(Scrittura, "api_v1.users.create", "POST /api/v1/users");
declare!(Lettura, "api_v1.users.read", "GET /api/v1/users/{id}");
declare!(Scrittura, "api_v1.users.update", "PATCH /api/v1/users/{id}");
declare!(
    Scrittura,
    "api_v1.users.delete",
    "DELETE /api/v1/users/{id}"
);
declare!(
    Scrittura,
    "api_v1.users.roles",
    "PUT /api/v1/users/{id}/roles"
);
declare!(
    Scrittura,
    "api_v1.users.password_reset",
    "POST /api/v1/users/{id}/password-reset"
);
declare!(Elenco, "api_v1.roles.list", "GET /api/v1/roles");
declare!(Scrittura, "api_v1.roles.create", "POST /api/v1/roles");
declare!(Lettura, "api_v1.roles.read", "GET /api/v1/roles/{slug}");
declare!(
    Scrittura,
    "api_v1.roles.update",
    "PATCH /api/v1/roles/{slug}"
);
declare!(
    Scrittura,
    "api_v1.roles.delete",
    "DELETE /api/v1/roles/{slug}"
);
declare!(
    Elenco,
    "api_v1.permissions.modules",
    "GET /api/v1/permissions/modules"
);

declare!(
    Applications,
    Elenco,
    "api_v1.applications.list",
    "GET /api/v1/applications"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.applications.create",
    "POST /api/v1/applications"
);
declare!(
    Applications,
    Lettura,
    "api_v1.applications.read",
    "GET /api/v1/applications/{id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.applications.update",
    "PATCH /api/v1/applications/{id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.applications.delete",
    "DELETE /api/v1/applications/{id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.applications.token_create",
    "POST /api/v1/applications/{id}/tokens"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.applications.token_revoke",
    "DELETE /api/v1/applications/{id}/tokens/{token_id}"
);

declare!(
    Contacts,
    Elenco,
    "api_v1.contacts.list",
    "GET /api/v1/contacts"
);
declare!(
    Contacts,
    Scrittura,
    "api_v1.contacts.create",
    "POST /api/v1/contacts"
);
declare!(
    Contacts,
    Lettura,
    "api_v1.contacts.read",
    "GET /api/v1/contacts/{id}"
);
declare!(
    Contacts,
    Scrittura,
    "api_v1.contacts.update",
    "PATCH /api/v1/contacts/{id}"
);
declare!(
    Contacts,
    Scrittura,
    "api_v1.contacts.delete",
    "DELETE /api/v1/contacts/{id}"
);
declare!(
    Contacts,
    Scrittura,
    "api_v1.contacts.bulk_delete",
    "POST /api/v1/contacts/bulk-delete"
);
declare!(
    Contacts,
    Elenco,
    "api_v1.contacts.lookup",
    "GET /api/v1/contacts/lookup"
);
declare!(
    Contacts,
    Lettura,
    "api_v1.contacts.export",
    "GET /api/v1/contacts/export"
);
declare!(
    Contacts,
    Scrittura,
    "api_v1.contacts.import",
    "POST /api/v1/contacts/import"
);
declare!(
    Contacts,
    Lettura,
    "api_v1.contacts.settings_read",
    "GET /api/v1/contacts/settings"
);
declare!(
    Contacts,
    Scrittura,
    "api_v1.contacts.settings_update",
    "PUT /api/v1/contacts/settings"
);

declare!(Cdr, Lettura, "api_v1.cdr.search", "GET /api/v1/cdr");
declare!(Cdr, Lettura, "api_v1.cdr.read", "GET /api/v1/cdr/{id}");
declare!(Cdr, Lettura, "api_v1.cdr.export", "GET /api/v1/cdr/export");
declare!(
    ActiveCalls,
    Elenco,
    "api_v1.calls.active",
    "GET /api/v1/calls/active"
);

declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.click_to_call",
    "POST /api/v1/calls"
);
declare!(
    CallControl,
    Elenco,
    "api_v1.calls.list",
    "GET /api/v1/calls"
);
declare!(
    CallControl,
    Lettura,
    "api_v1.calls.read",
    "GET /api/v1/calls/{id}"
);
declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.hangup",
    "DELETE /api/v1/calls/{id}"
);
declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.hold",
    "POST /api/v1/calls/{id}/hold"
);
declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.resume",
    "POST /api/v1/calls/{id}/resume"
);
declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.transfer",
    "POST /api/v1/calls/{id}/transfer"
);
declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.transfer_complete",
    "POST /api/v1/calls/{id}/transfer/complete"
);
declare!(
    CallControl,
    Scrittura,
    "api_v1.calls.transfer_cancel",
    "POST /api/v1/calls/{id}/transfer/cancel"
);

declare!(
    Presence,
    Elenco,
    "api_v1.presence.list",
    "GET /api/v1/presence"
);
declare!(
    Presence,
    Lettura,
    "api_v1.presence.read",
    "GET /api/v1/presence/{extension}"
);
declare!(
    Presence,
    Scrittura,
    "api_v1.presence.update",
    "PATCH /api/v1/presence/{extension}"
);

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET /api/v1/openapi.json",
        reason: "descrizione OpenAPI dell'API v1, senza sessione né tenant",
    }
}

/// Documento OpenAPI dell'API v1.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Yggdrasil PBX API v1",
        description = "API REST del tenant e della piattaforma. Sessione: cookie `ygg_session`; applicazioni: `Authorization: Bearer <token>`."
    ),
    components(schemas(
        ErrorBody,
        ErrorDetail,
        crate::events::model::EventEnvelope,
        crate::events::model::CallEventData,
        crate::events::model::CallEventView,
        crate::events::model::ExtensionStateData,
        crate::events::model::ExtensionDevices,
        crate::events::model::PresenceChangedData,
        crate::events::model::PresenceStateData,
        crate::events::ws::ClientMessage,
        crate::events::ws::ServerMessage,
    )),
    paths(
        users::list,
        users::create,
        users::get_one,
        users::patch,
        users::delete_one,
        users::set_roles,
        users::password_reset,
        roles::list,
        roles::create,
        roles::get_one,
        roles::patch,
        roles::delete_one,
        roles::modules,
        applications::list,
        applications::create,
        applications::get_one,
        applications::patch,
        applications::delete_one,
        applications::create_token,
        applications::revoke_token,
        contacts::list,
        contacts::create,
        contacts::get_one,
        contacts::patch,
        contacts::delete_one,
        contacts::bulk_delete,
        contacts::lookup,
        contacts::export,
        contacts::import,
        contacts::settings_get,
        contacts::settings_put,
        cdr::search,
        cdr::get_one,
        cdr::export,
        calls::tenant_active,
        calls::click_to_call,
        calls::list,
        calls::get_one,
        calls::hangup,
        calls::hold,
        calls::resume,
        calls::transfer,
        calls::transfer_complete,
        calls::transfer_cancel,
        presence::list,
        presence::get_one,
        presence::patch,
        credential::get_credential,
        events::open,
        events::types,
        me::get_me,
        me::change_password,
        personal::list,
        personal::create,
        personal::get_one,
        personal::patch,
        personal::delete_one,
        personal::bulk_delete,
        personal::delete_all,
        personal::lookup,
        personal::export,
        personal::import,
        personal::settings_get,
        personal::settings_patch,
        platform::list_users,
        platform::create_user,
        platform::set_roles,
        platform::password_reset,
        platform::list_roles,
        calls::platform_active,
    )
)]
struct ApiDoc;

/// Tutte le rotte della v1: [`V1_ROUTES`], poi quelle dei moduli della
/// configurazione del tenant (pezzi 7a e 7b) e della piattaforma (pezzi 8a e
/// 8b, con la pagina della documentazione). Le leggono il router, gli
/// inventari e i test.
pub fn all_routes() -> impl Iterator<Item = &'static V1Route> {
    V1_ROUTES
        .iter()
        .chain(extensions::ROUTES)
        .chain(trunks::ROUTES)
        .chain(call_routes::ROUTES)
        .chain(classes::ROUTES)
        .chain(schedules::ROUTES)
        .chain(settings::ROUTES)
        .chain(sounds::ROUTES)
        .chain(ivrs::ROUTES)
        .chain(ring_groups::ROUTES)
        .chain(paging::ROUTES)
        .chain(parking::ROUTES)
        .chain(conferences::ROUTES)
        .chain(voicemail::ROUTES)
        .chain(recordings::ROUTES)
        .chain(queues::ROUTES)
        .chain(phones::ROUTES)
        .chain(provisioning::ROUTES)
        .chain(phone_files::ROUTES)
        .chain(platform_provisioning::ROUTES)
        .chain(platform_security::ROUTES)
        .chain(platform_backup::ROUTES)
        .chain(platform_sip_tls::ROUTES)
        .chain(webhooks::ROUTES)
        .chain(platform_webhooks::ROUTES)
        .chain(me_tokens::ROUTES)
        .chain(personal_tokens::ROUTES)
        .chain(vault::ROUTES)
        .chain(actuators::ROUTES)
        .chain(dynamic_routes::ROUTES)
        .chain(scripts::ROUTES)
        .chain(platform_scripts::ROUTES)
        .chain(docs::ROUTES)
}

/// Descrizione dello schema `bearer`: i due prefissi e la differenza.
const BEARER_DESCRIPTION: &str = "Token nell'intestazione `Authorization: Bearer <token>`. Due \
forme: `yggt_<tenant>_<id>_<segreto>` è il token di un'applicazione (permessi propri, nessun \
utente); `yggp_<tenant>_<id>_<segreto>` è il token personale di un utente (i suoi permessi, \
ridotti dalle voci del token; solo il proprio interno per chiamate e presenza). Le rotte della \
sola sessione (password, token personali, utenti, applicazioni) rispondono 403 a un Bearer.";

/// OpenAPI 3.1 dell'API v1, con la versione del pacchetto: [`ApiDoc`] più i
/// `Doc` dei moduli dei pezzi 7a, 7b, 8a e 8b (non [`docs`]: la pagina
/// della documentazione non è nell'OpenAPI). Uno schema di un tipo di dominio compare
/// solo se un percorso o un `Doc` lo usa.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut document = ApiDoc::openapi();
    document.merge(extensions::Doc::openapi());
    document.merge(trunks::Doc::openapi());
    document.merge(call_routes::Doc::openapi());
    document.merge(classes::Doc::openapi());
    document.merge(schedules::Doc::openapi());
    document.merge(settings::Doc::openapi());
    document.merge(sounds::Doc::openapi());
    document.merge(ivrs::Doc::openapi());
    document.merge(ring_groups::Doc::openapi());
    document.merge(paging::Doc::openapi());
    document.merge(parking::Doc::openapi());
    document.merge(conferences::Doc::openapi());
    document.merge(voicemail::Doc::openapi());
    document.merge(recordings::Doc::openapi());
    document.merge(queues::Doc::openapi());
    document.merge(phones::Doc::openapi());
    document.merge(provisioning::Doc::openapi());
    document.merge(phone_files::Doc::openapi());
    document.merge(platform_provisioning::Doc::openapi());
    document.merge(platform_security::Doc::openapi());
    document.merge(platform_backup::Doc::openapi());
    document.merge(platform_sip_tls::Doc::openapi());
    document.merge(webhooks::Doc::openapi());
    document.merge(platform_webhooks::Doc::openapi());
    document.merge(me_tokens::Doc::openapi());
    document.merge(personal_tokens::Doc::openapi());
    document.merge(vault::Doc::openapi());
    document.merge(actuators::Doc::openapi());
    document.merge(dynamic_routes::Doc::openapi());
    document.merge(scripts::Doc::openapi());
    document.merge(platform_scripts::Doc::openapi());
    document.info.version = env!("CARGO_PKG_VERSION").to_string();
    if let Some(components) = document.components.as_mut() {
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(
                crate::auth::SESSION_COOKIE_NAME,
            ))),
        );
        components.add_security_scheme(
            "bearer",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(BEARER_DESCRIPTION))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "platform_session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(
                crate::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
            ))),
        );
    }
    document
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi())
}

fn mount(router: Router<AppState>) -> Router<AppState> {
    all_routes().fold(router, |router, route| {
        router.route(route.path, (route.handler)())
    })
}

/// 404 con l'errore unico per ogni percorso sconosciuto sotto `/api/v1`.
async fn unknown_route() -> ApiError {
    ApiError::route_not_found()
}

/// 405 con l'errore unico: il router risponde con il corpo vuoto, qui lo
/// si rimpiazza tenendo l'intestazione `Allow`.
async fn json_method_not_allowed(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    if response.status() != StatusCode::METHOD_NOT_ALLOWED {
        return response;
    }
    let allow = response.headers().get(header::ALLOW).cloned();
    let mut json = ApiError::method_not_allowed().into_response();
    if let Some(allow) = allow {
        json.headers_mut().insert(header::ALLOW, allow);
    }
    json
}

/// Le rotte di [`all_routes`] più `extra`, con 404 e 405 in JSON, solo sotto
/// `/api/v1`: il resto dell'applicazione tiene il proprio fallback.
fn assemble(state: AppState, extra: Router<AppState>) -> Router {
    mount(extra)
        .route("/api/v1", any(unknown_route))
        .route("/api/v1/", any(unknown_route))
        .route("/api/v1/{*rest}", any(unknown_route))
        .layer(from_fn(json_method_not_allowed))
        // La guardia di rotta legge lo stato dalla richiesta.
        .layer(Extension(state.clone()))
        .with_state(state)
}

/// Router `/api/v1`, con lo stato già applicato. Montato da
/// [`crate::app_router`] prima del router del pannello.
pub fn router(state: AppState) -> Router {
    assemble(state, Router::new())
}

/// Solo per i test: il router v1 con in più `GET|POST /api/v1/_probe`
/// (`Users: Elenco`), che prova guardia, errore unico, cursore e limite.
/// Non è mai montato dal router di produzione.
#[doc(hidden)]
pub fn probe_router(state: AppState) -> Router {
    async fn probe_get(
        session: V1Tenant,
        V1Query(query): V1Query<ListQuery>,
    ) -> Result<Json<serde_json::Value>, ApiError> {
        let page = query.to_page_request()?;
        let caller = match &session.caller {
            V1Caller::Session { .. } => "session",
            V1Caller::Application(_) => "application",
            V1Caller::Personal(_) => "personal",
        };
        Ok(Json(serde_json::json!({
            "tenant": session.ctx.slug.as_str(),
            "limit": page.limit,
            "after": page.after,
            "caller": caller,
            "audit_name": session.caller.audit_name(),
        })))
    }
    async fn probe_post(_session: V1Tenant) -> Json<serde_json::Value> {
        Json(serde_json::json!({}))
    }

    let probe = Router::new().route(
        "/api/v1/_probe",
        get(probe_get)
            .merge(post(probe_post))
            .route_layer(v1_permission(Module::Users, Level::Elenco)),
    );
    assemble(state, probe)
}
