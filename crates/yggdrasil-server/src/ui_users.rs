//! Backend delle server function di utenti, ruoli e cambio della password
//! (`yggdrasil_ui::server::users`, Fase 4, pezzo 1). Firme pronte per la TUI;
//! le operazioni arrivano con le pagine.

use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ui::server::{ManageError, ManageFuture, SERVICE_UNAVAILABLE, UsersBackend};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Users,
        level,
    }
}

pub const USERS_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const USERS_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const USERS_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

pub const BACKEND: UsersBackend = UsersBackend {
    ui_users_list: |_, _, _| unavailable(),
    ui_users_get: |_, _| unavailable(),
    ui_users_create: |_, _| unavailable(),
    ui_users_update: |_, _, _| unavailable(),
    ui_users_delete: |_, _| unavailable(),
    ui_users_set_roles: |_, _, _| unavailable(),
    ui_users_reset_password: |_, _, _| unavailable(),
    ui_roles_list: |_| unavailable(),
    ui_roles_get: |_, _| unavailable(),
    ui_roles_create: |_, _| unavailable(),
    ui_roles_update: |_, _| unavailable(),
    ui_roles_delete: |_, _| unavailable(),
    ui_roles_modules: |_| unavailable(),
    ui_change_password: |_, _, _| unavailable(),
    ui_platform_tenants_list: || unavailable(),
    ui_platform_tenant_users_list: |_| unavailable(),
    ui_platform_tenant_users_create: |_, _| unavailable(),
    ui_platform_tenant_users_set_roles: |_, _, _| unavailable(),
    ui_platform_tenant_users_reset_password: |_, _, _| unavailable(),
};

fn unavailable<T: Send + 'static>() -> ManageFuture<T> {
    Box::pin(async { Err(ManageError::general(SERVICE_UNAVAILABLE)) })
}

// Accessi dichiarati delle server function del tenant qui sopra.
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
