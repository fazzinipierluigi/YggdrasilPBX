//! Rotte REST vecchie della configurazione del tenant tolte (Fase 4, pezzo 7a,
//! spec §15 e §19, Task 7 del piano): le 71 rotte sotto `/{tenant}/` di
//! interni, postazioni, trunk, rotte, classi, orari e impostazioni non
//! rispondono più, e nessuna `PermissionDeclaration` ne porta il percorso.
//! Le due di 7b, `/{tenant}/extensions/{number}/voicemail` e
//! `/{tenant}/settings/recordings`, sono passate alla v1 con il pezzo 7b:
//! le rotte v1 ci sono, le vecchie no.

use crate::config_v1::{Auth, config_fixture};

use axum::Router;
use axum::http::{Request, header};
use serde_json::Value;
use tower::ServiceExt;
use yggdrasil_acl::PermissionDeclaration;

/// Le 71 rotte vecchie del §15, con i parametri del percorso (`{tenant}`,
/// `{number}`, `{name}`, `{desk}`).
pub(crate) const OLD_ROUTES: [&str; 71] = [
    // Interni (19).
    "GET /{tenant}/extensions",
    "POST /{tenant}/extensions",
    "GET /{tenant}/extensions/linkable-users",
    "GET /{tenant}/extensions/{number}",
    "PUT /{tenant}/extensions/{number}",
    "DELETE /{tenant}/extensions/{number}",
    "PUT /{tenant}/extensions/{number}/options",
    "PUT /{tenant}/extensions/{number}/pin",
    "DELETE /{tenant}/extensions/{number}/pin",
    "PUT /{tenant}/extensions/{number}/user",
    "GET /{tenant}/extensions/{number}/follow-me",
    "PUT /{tenant}/extensions/{number}/follow-me",
    "DELETE /{tenant}/extensions/{number}/follow-me",
    "GET /{tenant}/extensions/{number}/follow-me/active",
    "PUT /{tenant}/extensions/{number}/follow-me/active",
    "GET /{tenant}/extensions/{number}/secretary-filter",
    "PUT /{tenant}/extensions/{number}/secretary-filter",
    "DELETE /{tenant}/extensions/{number}/secretary-filter",
    "PUT /{tenant}/extensions/{number}/secretary-filter/active",
    // Postazioni (3).
    "GET /{tenant}/hot-desks",
    "PUT /{tenant}/hot-desks/{desk}",
    "DELETE /{tenant}/hot-desks/{desk}",
    // Trunk (8).
    "GET /{tenant}/trunks",
    "POST /{tenant}/trunks",
    "GET /{tenant}/trunks/{name}",
    "PUT /{tenant}/trunks/{name}",
    "DELETE /{tenant}/trunks/{name}",
    "PUT /{tenant}/trunks/{name}/tariff",
    "PUT /{tenant}/trunks/{name}/limit",
    "PUT /{tenant}/trunks/{name}/foreign-cli",
    // Rotte in uscita (10).
    "GET /{tenant}/outbound-routes",
    "POST /{tenant}/outbound-routes",
    "GET /{tenant}/outbound-routes/{name}",
    "PUT /{tenant}/outbound-routes/{name}",
    "DELETE /{tenant}/outbound-routes/{name}",
    "PUT /{tenant}/outbound-routes/{name}/rules",
    "PUT /{tenant}/outbound-routes/{name}/rules/order",
    "PUT /{tenant}/outbound-routes/{name}/fallback",
    "PUT /{tenant}/outbound-routes/{name}/record",
    "GET /{tenant}/outbound-routes-refused-identity",
    // Rotte in entrata (9).
    "GET /{tenant}/inbound-routes",
    "POST /{tenant}/inbound-routes",
    "GET /{tenant}/inbound-routes/{name}",
    "PUT /{tenant}/inbound-routes/{name}",
    "DELETE /{tenant}/inbound-routes/{name}",
    "PUT /{tenant}/inbound-routes/{name}/rules",
    "PUT /{tenant}/inbound-routes/{name}/rules/order",
    "PUT /{tenant}/inbound-routes/{name}/record",
    "PUT /{tenant}/inbound-routes/{name}/external-class",
    // Classi di servizio (5).
    "GET /{tenant}/classes-of-service",
    "POST /{tenant}/classes-of-service",
    "GET /{tenant}/classes-of-service/{name}",
    "PUT /{tenant}/classes-of-service/{name}",
    "DELETE /{tenant}/classes-of-service/{name}",
    // Orari (7).
    "GET /{tenant}/schedules",
    "POST /{tenant}/schedules",
    "POST /{tenant}/schedules/italian-holidays",
    "GET /{tenant}/schedules/{name}",
    "PUT /{tenant}/schedules/{name}",
    "DELETE /{tenant}/schedules/{name}",
    "GET /{tenant}/schedules/{name}/preview",
    // Impostazioni (10).
    "GET /{tenant}/settings/timezone",
    "PUT /{tenant}/settings/timezone",
    "GET /{tenant}/settings/language",
    "PUT /{tenant}/settings/language",
    "GET /{tenant}/settings/smtp",
    "PUT /{tenant}/settings/smtp",
    "DELETE /{tenant}/settings/smtp",
    "POST /{tenant}/settings/smtp/test",
    "GET /{tenant}/settings/email-template",
    "PUT /{tenant}/settings/email-template",
];

/// Prefissi delle sei famiglie tolte (dopo `/{tenant}`).
const OLD_FAMILIES: [&str; 8] = [
    "/{tenant}/extensions",
    "/{tenant}/hot-desks",
    "/{tenant}/trunks",
    "/{tenant}/outbound-routes",
    "/{tenant}/inbound-routes",
    "/{tenant}/classes-of-service",
    "/{tenant}/schedules",
    "/{tenant}/settings",
];

/// Le rotte di quelle famiglie che erano di 7b: tolte anche loro.
const MOVED_IN_7B: [&str; 2] = [
    "/{tenant}/extensions/{number}/voicemail",
    "/{tenant}/settings/recordings",
];

/// Router completo, come lo serve `run`, con l'indirizzo del client che il
/// firewall si aspetta.
fn full_router(state: &yggdrasil_server::AppState) -> Router {
    yggdrasil_server::app_router(state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            request
                .extensions_mut()
                .insert(yggdrasil_server::ClientAddr(std::net::IpAddr::from([
                    127, 0, 0, 1,
                ])));
            next.run(request).await
        },
    ))
}

/// Percorso concreto: `acme`, interno `101`, nome `prova`, postazione `175`.
pub(crate) fn concrete(path: &str) -> String {
    path.replace("{tenant}", "acme")
        .replace("{number}", "101")
        .replace("{name}", "prova")
        .replace("{desk}", "175")
}

#[test]
fn old_routes_are_the_71_of_the_spec() {
    let mut unique: Vec<&str> = OLD_ROUTES.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 71, "rotte vecchie ripetute");
    for route in OLD_ROUTES {
        let (_, path) = route.split_once(' ').unwrap();
        assert!(
            OLD_FAMILIES.iter().any(|family| path.starts_with(family)),
            "{route} non è di una famiglia di 7a"
        );
        assert!(
            !MOVED_IN_7B.iter().any(|kept| path.starts_with(kept)),
            "{route} è di 7b"
        );
    }
}

/// Ognuna delle 71 rotte vecchie, chiesta al router completo con la sessione
/// dell'amministratore, risponde il fallback del pannello: mai un 2xx, mai un
/// corpo JSON.
#[tokio::test]
async fn old_config_routes_gone() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let Auth::Cookie(cookie) = admin else {
        panic!("la sessione dell'amministratore è un cookie");
    };
    let router = full_router(cfx.state());
    for route in OLD_ROUTES {
        let (method, path) = route.split_once(' ').unwrap();
        let uri = concrete(path);
        let mut request = Request::builder()
            .method(method)
            .uri(&uri)
            .header(header::COOKIE, &cookie);
        let body = if method == "GET" || method == "DELETE" {
            axum::body::Body::empty()
        } else {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from("{}")
        };
        let response = router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        assert!(
            !status.is_success(),
            "{method} {uri} risponde ancora {status}"
        );
        assert!(
            status.is_client_error() || status.is_redirection(),
            "{method} {uri}: {status}, atteso il fallback del pannello"
        );
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(
            !content_type.contains("json"),
            "{method} {uri} risponde JSON ({content_type})"
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            serde_json::from_slice::<Value>(&bytes).is_err(),
            "{method} {uri} risponde con un corpo JSON"
        );
    }
}

/// Nessuna `PermissionDeclaration` porta ancora un percorso `/{tenant}/` delle
/// sei famiglie, salvo le due di 7b.
#[test]
fn no_old_declarations() {
    let mut left = Vec::new();
    let mut kept = Vec::new();
    for declaration in inventory::iter::<PermissionDeclaration>() {
        let Some((_, path)) = declaration.route.split_once(' ') else {
            continue;
        };
        if !OLD_FAMILIES.iter().any(|family| path.starts_with(family)) {
            continue;
        }
        if MOVED_IN_7B.contains(&path) {
            kept.push(declaration.route);
        } else {
            left.push(declaration.route);
        }
    }
    assert!(left.is_empty(), "dichiarazioni vecchie rimaste: {left:?}");
    kept.sort_unstable();
    assert_eq!(
        kept,
        Vec::<&str>::new(),
        "dichiarazioni vecchie di 7b rimaste"
    );
    // Le due rotte di 7b sono nella v1, ciascuna con lettura e modifica.
    for route in [
        "GET /api/v1/extensions/{number}/voicemail",
        "PATCH /api/v1/extensions/{number}/voicemail",
        "GET /api/v1/settings/recordings",
        "PATCH /api/v1/settings/recordings",
    ] {
        let (method, path) = route.split_once(' ').unwrap();
        assert!(
            yggdrasil_server::api_v1::all_routes().any(|v1| v1.method == method && v1.path == path),
            "{route} assente dalla v1"
        );
    }
}
