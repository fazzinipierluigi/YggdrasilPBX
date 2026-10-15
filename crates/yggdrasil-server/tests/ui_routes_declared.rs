//! Inventario della UI ("nessuna route nuda", DoD §9): ogni pagina di
//! `yggdrasil_ui::App` e ogni server function registrata hanno una voce
//! esplicita in `UI_PAGES` / `UI_SERVER_FNS`, e ogni voce che richiede un
//! permesso del tenant ha la sua `PermissionDeclaration` nell'inventario.

use yggdrasil_acl::PermissionDeclaration;
use yggdrasil_server::ui_auth::{
    UI_PAGES, UI_SERVER_FNS, UiAccess, undeclared_pages, undeclared_server_fns,
};

fn app_route_paths() -> Vec<String> {
    leptos_axum::generate_route_list(yggdrasil_ui::App)
        .iter()
        .map(|listing| listing.path().to_string())
        .collect()
}

#[test]
fn every_page_of_the_app_is_declared() {
    let paths = app_route_paths();
    // Le quattro pagine dello scheletro, con il percorso nel formato di axum.
    for expected in [
        "/{tenant}/",
        "/{tenant}/login",
        "/platform/",
        "/platform/login",
    ] {
        assert!(paths.iter().any(|path| path == expected), "{paths:?}");
    }
    let naked = undeclared_pages(&paths);
    assert!(
        naked.is_empty(),
        "pagine senza permesso dichiarato: {naked:?}"
    );
}

#[test]
fn every_declared_page_exists_in_the_app() {
    let paths = app_route_paths();
    let stale: Vec<&str> = UI_PAGES
        .iter()
        .map(|page| page.path)
        .filter(|declared| !paths.iter().any(|path| path == declared))
        .collect();
    assert!(stale.is_empty(), "voci di UI_PAGES senza pagina: {stale:?}");
}

#[test]
fn every_registered_server_fn_is_declared() {
    let naked = undeclared_server_fns();
    assert!(
        naked.is_empty(),
        "server function senza permesso dichiarato: {naked:?}"
    );
}

#[test]
fn tenant_entries_have_a_matching_permission_declaration() {
    let entries = UI_PAGES
        .iter()
        .map(|page| (page.operation, page.access))
        .chain(
            UI_SERVER_FNS
                .iter()
                .map(|function| (function.operation, function.access)),
        );
    for (operation, access) in entries {
        let UiAccess::Tenant(required) = access else {
            continue;
        };
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.operation == operation)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {operation}"));
        assert_eq!(declaration.module, required.module, "{operation}");
        assert_eq!(declaration.level, required.level, "{operation}");
    }
}

#[test]
fn operations_are_unique() {
    let mut operations: Vec<&str> = UI_PAGES
        .iter()
        .map(|page| page.operation)
        .chain(UI_SERVER_FNS.iter().map(|function| function.operation))
        .collect();
    let total = operations.len();
    operations.sort_unstable();
    operations.dedup();
    assert_eq!(operations.len(), total, "{operations:?}");
}

#[test]
fn dashboard_requires_stato_lettura() {
    let page = UI_PAGES
        .iter()
        .find(|page| page.path == "/{tenant}/")
        .unwrap();
    let UiAccess::Tenant(required) = page.access else {
        panic!("la dashboard del tenant deve richiedere un permesso");
    };
    assert_eq!(required.module, yggdrasil_acl::Module::Stato);
    assert_eq!(required.level, yggdrasil_acl::Level::Lettura);
}
