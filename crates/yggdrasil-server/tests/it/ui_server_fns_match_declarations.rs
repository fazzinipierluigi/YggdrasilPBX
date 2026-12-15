//! Corrispondenza fra `UI_SERVER_FNS` e l'inventario dei permessi (S1-04):
//! ogni voce `Tenant(_)` ha esattamente una `PermissionDeclaration` con la
//! stessa operazione, la rotta `"POST " + path` e il modulo e il livello del
//! permesso richiesto; ogni dichiarazione di una server function della UI ha
//! la sua voce `Tenant(_)`. Le voci senza permesso del tenant (pubbliche, di
//! sessione, personali, della piattaforma, del setup) non ne hanno.

use yggdrasil_acl::PermissionDeclaration;
use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};

/// Rotta di una server function della UI (`/api/*` fuori dalla v1, o
/// `/setup/api/*`): le altre `PermissionDeclaration` sono pagine o REST.
fn is_server_fn_route(route: &str) -> bool {
    (route.starts_with("POST /api/") && !route.starts_with("POST /api/v1/"))
        || route.starts_with("POST /setup/api/")
}

#[test]
fn ui_server_fns_match_declarations() {
    let declarations: Vec<&PermissionDeclaration> = inventory::iter::<PermissionDeclaration>()
        .filter(|declaration| is_server_fn_route(declaration.route))
        .collect();
    let mut problems = Vec::new();
    for function in UI_SERVER_FNS {
        let route = format!("POST {}", function.path);
        let matching: Vec<&&PermissionDeclaration> = declarations
            .iter()
            .filter(|declaration| {
                declaration.operation == function.operation || declaration.route == route
            })
            .collect();
        match function.access {
            UiAccess::Tenant(required) => match matching.as_slice() {
                [declaration] => {
                    if declaration.operation != function.operation
                        || declaration.route != route
                        || declaration.module != required.module
                        || declaration.level != required.level
                    {
                        problems.push(format!(
                            "{}: voce {} {:?}/{:?}, dichiarazione {declaration:?}",
                            function.path, function.operation, required.module, required.level
                        ));
                    }
                }
                other => problems.push(format!(
                    "{}: {} dichiarazioni invece di una: {other:?}",
                    function.path,
                    other.len()
                )),
            },
            _ => {
                if !matching.is_empty() {
                    problems.push(format!(
                        "{}: voce senza permesso del tenant ma dichiarata: {matching:?}",
                        function.path
                    ));
                }
            }
        }
    }
    for declaration in &declarations {
        let entries = UI_SERVER_FNS
            .iter()
            .filter(|function| {
                matches!(function.access, UiAccess::Tenant(_))
                    && function.operation == declaration.operation
                    && format!("POST {}", function.path) == declaration.route
            })
            .count();
        if entries != 1 {
            problems.push(format!(
                "{declaration:?}: {entries} voci Tenant(_) in UI_SERVER_FNS invece di una"
            ));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}
