//! Rotte REST della rubrica (spec §12). Contratti del Task 2: le rotte e i
//! permessi sono dichiarati, gli handler rispondono 501 fino al Task 4.

use crate::tenant::AppState;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Router, middleware};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};

inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "contacts.list", route: "GET /{tenant}/contacts" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.get", route: "GET /{tenant}/contacts/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.create", route: "POST /{tenant}/contacts" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.update", route: "PUT /{tenant}/contacts/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.delete", route: "DELETE /{tenant}/contacts/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.delete_many", route: "POST /{tenant}/contacts/delete" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "contacts.lookup", route: "GET /{tenant}/contacts/lookup" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.export", route: "GET /{tenant}/contacts/export" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.import", route: "POST /{tenant}/contacts/import" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.settings.read", route: "GET /{tenant}/contacts/settings" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.settings.update", route: "PUT /{tenant}/contacts/settings" }
}

/// Handler non ancora scritto (Task 4).
async fn not_implemented(_auth: Authorized) -> StatusCode {
    StatusCode::NOT_IMPLEMENTED
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Contacts,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let list = with_permission(
        Router::new()
            .route("/contacts", get(not_implemented))
            .route("/contacts/lookup", get(not_implemented)),
        Level::Elenco,
    );
    let read = with_permission(
        Router::new()
            .route("/contacts/export", get(not_implemented))
            .route("/contacts/settings", get(not_implemented))
            .route("/contacts/{id}", get(not_implemented)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/contacts", post(not_implemented))
            .route("/contacts/delete", post(not_implemented))
            .route("/contacts/import", post(not_implemented))
            .route("/contacts/settings", put(not_implemented))
            .route(
                "/contacts/{id}",
                put(not_implemented).delete(not_implemented),
            ),
        Level::Scrittura,
    );

    crate::mount_with_tenant_prefix(list.merge(read).merge(write))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}
