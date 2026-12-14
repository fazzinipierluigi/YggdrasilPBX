//! Inventario della UI ("nessuna route nuda", DoD §9): ogni pagina di
//! `yggdrasil_ui::App` e ogni server function registrata hanno una voce
//! esplicita in `UI_PAGES` / `UI_SERVER_FNS`, e ogni voce che richiede un
//! permesso del tenant ha la sua `PermissionDeclaration` nell'inventario.

use yggdrasil_acl::PermissionDeclaration;
use yggdrasil_server::ui_auth::{
    UI_PAGES, UI_SERVER_FNS, UiAccess, undeclared_pages, undeclared_server_fns,
};

fn app_route_paths() -> Vec<String> {
    yggdrasil_server::ui::route_list()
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

/// Ogni voce di `UI_PAGES` è una pagina di Leptos o una delle pagine servite
/// da axum dietro la stessa guardia (`ui::AXUM_PAGES`, oggi il redirect di `/`).
#[test]
fn every_declared_page_exists_in_the_app() {
    let paths = app_route_paths();
    let stale: Vec<&str> = UI_PAGES
        .iter()
        .map(|page| page.path)
        .filter(|declared| {
            !paths.iter().any(|path| path == declared)
                && !yggdrasil_server::ui::AXUM_PAGES.contains(declared)
        })
        .collect();
    assert!(stale.is_empty(), "voci di UI_PAGES senza pagina: {stale:?}");
}

#[test]
fn every_axum_page_is_declared() {
    for path in yggdrasil_server::ui::AXUM_PAGES {
        assert!(
            UI_PAGES.iter().any(|page| page.path == *path),
            "{path} senza voce in UI_PAGES"
        );
    }
}

/// Ogni voce non pubblica di `UI_SERVER_FNS` ha un corpo di prova per la
/// sonda di `tests/ui_server_fn_access.rs`.
#[test]
fn every_protected_server_fn_has_a_probe_body_shape() {
    for function in UI_SERVER_FNS {
        if let UiAccess::Tenant(_) | UiAccess::TenantSession | UiAccess::TenantSelf =
            function.access
        {
            assert!(
                function.probe_body.contains("tenant=acme"),
                "{}: il corpo di prova deve usare il tenant acme",
                function.path
            );
        }
    }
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

/// Accesso dichiarato delle server function di sessione: login pubblici,
/// logout con la sessione che chiudono.
#[test]
fn session_server_fns_declare_their_access() {
    let access = |path: &str| {
        UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
            .access
    };
    assert!(matches!(access("/api/tenant_login"), UiAccess::Public));
    assert!(matches!(access("/api/platform_login"), UiAccess::Public));
    assert!(matches!(
        access("/api/tenant_logout"),
        UiAccess::TenantSession
    ));
    assert!(matches!(
        access("/api/platform_logout"),
        UiAccess::PlatformSession
    ));
}

/// Il wizard di setup (pagina e server function `/setup/api/*`) è
/// dichiarato `SetupMode`: pubblico solo in modalità setup.
#[test]
fn setup_wizard_declares_setup_mode() {
    let page = UI_PAGES.iter().find(|page| page.path == "/setup").unwrap();
    assert!(matches!(page.access, UiAccess::SetupMode));
    let setup_fns: Vec<_> = UI_SERVER_FNS
        .iter()
        .filter(|function| function.path.starts_with("/setup/api/"))
        .collect();
    assert_eq!(setup_fns.len(), 3, "{setup_fns:?}");
    for function in setup_fns {
        assert!(
            matches!(function.access, UiAccess::SetupMode),
            "{}",
            function.path
        );
    }
    for function in UI_SERVER_FNS {
        if let UiAccess::SetupMode = function.access {
            assert!(
                function.path.starts_with("/setup/api/"),
                "{}",
                function.path
            );
        }
    }
}

/// La pagina «Sicurezza» e le sue server function sono solo della
/// piattaforma, e il firewall le conta fra i servizi di piattaforma («solo
/// fidate» di `web_piattaforma` le limita).
#[test]
fn security_page_and_server_fns_are_platform_only() {
    let page = UI_PAGES
        .iter()
        .find(|page| page.path == "/platform/admin/security")
        .expect("pagina Sicurezza dichiarata");
    assert!(matches!(page.access, UiAccess::PlatformSession));
    let functions: Vec<_> = UI_SERVER_FNS
        .iter()
        .filter(|function| function.path.starts_with("/api/platform_security_"))
        .collect();
    assert_eq!(functions.len(), 10, "{functions:?}");
    for function in functions {
        assert!(
            matches!(function.access, UiAccess::PlatformSession),
            "{}",
            function.path
        );
        assert_eq!(
            yggdrasil_server::security::firewall::service_of(function.path),
            Some(yggdrasil_telephony::security::Service::WebPlatform),
            "{}",
            function.path
        );
    }
    assert_eq!(
        yggdrasil_server::security::firewall::service_of("/platform/admin/security"),
        Some(yggdrasil_telephony::security::Service::WebPlatform)
    );
}

/// Tasti e modelli dei tasti (Fase 3, pezzo 2): le server function e la
/// pagina dell'editor dei modelli sono dichiarate con il loro permesso.
#[test]
fn phone_keys_routes_are_declared() {
    for path in [
        "/api/phone_models",
        "/api/phone_keys",
        "/api/phone_keys_save",
        "/api/phone_key_templates",
        "/api/phone_key_template",
        "/api/phone_key_template_save",
        "/api/phone_key_template_delete",
    ] {
        assert!(
            UI_SERVER_FNS.iter().any(|f| f.path == path),
            "{path} senza voce in UI_SERVER_FNS"
        );
    }
    assert!(
        UI_PAGES
            .iter()
            .any(|page| page.path == "/{tenant}/admin/phones/templates/{vendor}/{model}"),
        "pagina dell'editor dei modelli dei tasti non dichiarata"
    );
}

/// File personalizzati e firmware (Fase 3, pezzo 3): server function del
/// tenant con il loro permesso (la sorgente solo con `Scrittura`), pagina
/// dell'editor con `Scrittura`, pagina e server function di piattaforma
/// solo con la sessione di piattaforma.
#[test]
fn phone_files_and_firmware_routes_are_declared() {
    use yggdrasil_acl::Level;
    let level = |path: &str| {
        let function = UI_SERVER_FNS
            .iter()
            .find(|f| f.path == path)
            .unwrap_or_else(|| panic!("{path} senza voce in UI_SERVER_FNS"));
        match function.access {
            UiAccess::Tenant(required) => Some(required.level),
            UiAccess::PlatformSession => None,
            _ => panic!("{path}: accesso inatteso"),
        }
    };
    for (path, expected) in [
        ("/api/phone_files", Some(Level::Lettura)),
        ("/api/phone_file", Some(Level::Scrittura)),
        ("/api/phone_file_save", Some(Level::Scrittura)),
        ("/api/phone_file_preview", Some(Level::Scrittura)),
        ("/api/phone_file_delete", Some(Level::Scrittura)),
        ("/api/phone_firmware", Some(Level::Lettura)),
        ("/api/phone_firmware_choice", Some(Level::Scrittura)),
        ("/api/platform_firmware", None),
        ("/api/platform_firmware_update", None),
        ("/api/platform_firmware_delete", None),
        ("/api/platform_firmware_default", None),
    ] {
        assert_eq!(level(path), expected, "{path}");
    }
    let editor = UI_PAGES
        .iter()
        .find(|page| page.path == "/{tenant}/admin/phones/files/{vendor}/{model}")
        .expect("pagina dell'editor dei file personalizzati dichiarata");
    let UiAccess::Tenant(required) = editor.access else {
        panic!("l'editor richiede un permesso del tenant");
    };
    assert_eq!(required.level, Level::Scrittura);
    let platform = UI_PAGES
        .iter()
        .find(|page| page.path == "/platform/admin/firmware")
        .expect("pagina di piattaforma «Firmware» dichiarata");
    assert!(matches!(platform.access, UiAccess::PlatformSession));
}

/// SIP cifrato (Fase 3, pezzo 4): pagina e server function di piattaforma
/// solo con la sessione di piattaforma; il modulo del trunk legge se il TLS
/// è acceso con `Trunks: Scrittura`.
#[test]
fn sip_tls_routes_are_declared() {
    use yggdrasil_acl::Level;
    for path in [
        "/api/platform_sip_tls",
        "/api/platform_sip_tls_set",
        "/api/platform_sip_tls_reload",
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|f| f.path == path)
            .unwrap_or_else(|| panic!("{path} senza voce in UI_SERVER_FNS"));
        assert!(
            matches!(function.access, UiAccess::PlatformSession),
            "{path}: solo la sessione di piattaforma"
        );
    }
    let options = UI_SERVER_FNS
        .iter()
        .find(|f| f.path == "/api/trunk_form_options")
        .expect("/api/trunk_form_options dichiarata");
    let UiAccess::Tenant(required) = options.access else {
        panic!("le scelte del modulo del trunk richiedono un permesso del tenant");
    };
    assert_eq!(required.level, Level::Scrittura);
    let page = UI_PAGES
        .iter()
        .find(|page| page.path == "/platform/admin/sip-tls")
        .expect("pagina di piattaforma «SIP cifrato» dichiarata");
    assert!(matches!(page.access, UiAccess::PlatformSession));
}

/// Spec 12 §17.2 (Ruling PF4 del 12b): `ui_webrtc_config` ha la voce in
/// `UI_SERVER_FNS` con `WebCti: Scrittura`, l'operazione
/// `ui.cti.webrtc_config` e la sua `PermissionDeclaration`. La sonda di
/// `tests/ui_server_fn_access.rs` scorre la voce come ogni altra.
#[test]
fn webrtc_config_declared() {
    let entry = UI_SERVER_FNS
        .iter()
        .find(|function| function.path == "/api/ui_webrtc_config")
        .expect("voce di ui_webrtc_config in UI_SERVER_FNS");
    assert_eq!(entry.operation, "ui.cti.webrtc_config");
    assert_eq!(entry.probe_body, "tenant=acme");
    let UiAccess::Tenant(required) = entry.access else {
        panic!("ui_webrtc_config deve richiedere un permesso del tenant");
    };
    assert_eq!(required.module, yggdrasil_acl::Module::WebCti);
    assert_eq!(required.level, yggdrasil_acl::Level::Scrittura);
    let declaration = inventory::iter::<PermissionDeclaration>()
        .find(|declaration| declaration.operation == "ui.cti.webrtc_config")
        .expect("PermissionDeclaration di ui.cti.webrtc_config");
    assert_eq!(declaration.module, yggdrasil_acl::Module::WebCti);
    assert_eq!(declaration.level, yggdrasil_acl::Level::Scrittura);
    assert_eq!(declaration.route, "POST /api/ui_webrtc_config");
}
