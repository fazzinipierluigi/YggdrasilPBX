//! Pagina della documentazione dell'API v1 (Fase 4, pezzo 8b, spec §11):
//! `GET /api/v1/docs` e i suoi file, rotte pubbliche fuori dall'OpenAPI.
//! Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`] (non in
//! [`super::openapi`]).
//!
//! La pagina è HTML fisso che carica tre file della stessa origine, da una
//! tabella fissa: il tema (`docs-<versione>.css`: `style/theme.css` del
//! pannello più `docs/scalar-theme.css`), lo script d'avvio
//! (`docs-<versione>.js`, `docs/boot.js`) e il bundle di Scalar
//! vendorizzato (`scalar-<SCALAR_VERSION>.js`, `vendor/scalar/standalone.js`,
//! vedi `packaging/dev/vendor-scalar.sh`). Nessuna risorsa esterna: la CSP
//! della pagina ([`PAGE_CSP`]) ammette solo `'self'`.

use super::{ApiError, V1Route};
use axum::extract::Path;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use std::sync::LazyLock;

/// Versione fissata di `@scalar/api-reference` (uguale a
/// `vendor/scalar/VERSION`, verificata dai test con il `package.json`).
pub const SCALAR_VERSION: &str = "1.88.0";

/// Content-Security-Policy della pagina (spec 8b §11.6). `'unsafe-inline'`
/// solo negli stili: il bundle mette stili nel DOM a runtime (un elemento
/// `<style>` e attributi `style`). `img-src data:` per le icone in linea del
/// bundle. La versione fissata non chiede altro: nessun worker, nessun
/// `eval` (la sola prova di `Function` è quella di zod, spenta dallo script
/// d'avvio con `jitless`).
pub const PAGE_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// Bundle di Scalar, byte per byte quello vendorizzato.
const BUNDLE: &[u8] = include_bytes!("../../vendor/scalar/standalone.js");

/// Script d'avvio (spec 8b §11.4).
const BOOT_SCRIPT: &str = include_str!("docs/boot.js");

/// Tema: quello del pannello, poi la mappatura sulle variabili di Scalar
/// (spec 8b §11.5).
const STYLE: &str = concat!(
    include_str!("../../../../style/theme.css"),
    "\n",
    include_str!("docs/scalar-theme.css")
);

/// Pagina con i nomi dei file della versione corrente.
static PAGE: LazyLock<String> = LazyLock::new(|| {
    include_str!("docs/index.html")
        .replace("{scalar}", &bundle_name())
        .replace("{script}", &script_name())
        .replace("{style}", &style_name())
});

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/docs",
        handler: || get(page),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/docs/{asset}",
        handler: || get(asset),
    },
];

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET /api/v1/docs",
        reason: "pagina della documentazione dell'API v1, statica, senza sessione né tenant",
    }
}

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET /api/v1/docs/{asset}",
        reason: "file statici della pagina della documentazione (bundle di Scalar, script d'avvio, tema)",
    }
}

fn bundle_name() -> String {
    format!("scalar-{SCALAR_VERSION}.js")
}

fn script_name() -> String {
    format!("docs-{}.js", env!("CARGO_PKG_VERSION"))
}

fn style_name() -> String {
    format!("docs-{}.css", env!("CARGO_PKG_VERSION"))
}

/// Intestazioni comuni a ogni risposta della documentazione, anche al 404
/// di un file sconosciuto.
fn with_common_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Risposta con tipo, cache e le intestazioni comuni.
fn respond(content_type: &'static str, cache: &'static str, body: impl IntoResponse) -> Response {
    let mut response = body.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    with_common_headers(response)
}

async fn page() -> Response {
    let mut response = respond("text/html; charset=utf-8", "no-cache", PAGE.as_str());
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_CSP),
    );
    response
}

/// Uno dei tre file della tabella; ogni altro nome è 404 con l'errore unico.
async fn asset(Path(name): Path<String>) -> Response {
    if name == bundle_name() {
        // La versione è nel nome: cambia con il bundle.
        respond(
            "text/javascript; charset=utf-8",
            "public, max-age=31536000, immutable",
            BUNDLE,
        )
    } else if name == script_name() {
        respond("text/javascript; charset=utf-8", "no-cache", BOOT_SCRIPT)
    } else if name == style_name() {
        respond("text/css; charset=utf-8", "no-cache", STYLE)
    } else {
        with_common_headers(ApiError::route_not_found().into_response())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_vendor_file() {
        assert_eq!(
            include_str!("../../vendor/scalar/VERSION").trim(),
            SCALAR_VERSION
        );
    }

    #[test]
    fn page_names_the_three_files() {
        for name in [bundle_name(), script_name(), style_name()] {
            assert!(PAGE.contains(&format!("/api/v1/docs/{name}")), "{name}");
        }
        assert!(!PAGE.contains('{'), "segnaposto rimasto");
    }
}
