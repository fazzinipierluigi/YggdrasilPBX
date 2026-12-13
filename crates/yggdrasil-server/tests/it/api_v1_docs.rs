//! Pagina della documentazione dell'API v1 (Fase 4, pezzo 8b, spec §11.7):
//! bundle di Scalar vendorizzato (licenza, versione, somme, host), intestazioni
//! e cache della pagina e dei suoi file, script d'avvio senza proxy né URL
//! esterni, pagina pubblica, firewall come «web del tenant». Nessun test usa
//! MongoDB: lo stato ha un indirizzo che non risponde e nessuna rotta lo legge.

use axum::Router;
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_server::api_v1::docs::SCALAR_VERSION;
use yggdrasil_server::security::{FirewallSnapshot, http_firewall};
use yggdrasil_server::{AppState, ClientAddr};
use yggdrasil_telephony::security::{Access, Cidr, NetworkEntry, SecuritySettings, Zone};

/// CSP della pagina (spec 8b §11.6, Valori del piano).
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

fn vendor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/scalar")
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

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Stato con MongoDB non raggiungibile: il driver si collega alla prima
/// operazione e le rotte della documentazione non ne fanno.
async fn lazy_state() -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
                .await
                .unwrap(),
        ),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

async fn send(router: Router, path: &str) -> Response {
    router
        .oneshot(
            Request::builder()
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn get_v1(path: &str) -> Response {
    send(yggdrasil_server::api_v1::router(lazy_state().await), path).await
}

async fn body_of(response: Response) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), 1 << 24)
        .await
        .unwrap()
        .to_vec()
}

async fn text_of(path: &str) -> String {
    let response = get_v1(path).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    String::from_utf8(body_of(response).await).unwrap()
}

fn header_of(response: &Response, name: header::HeaderName) -> &str {
    response
        .headers()
        .get(&name)
        .unwrap_or_else(|| panic!("{name} assente"))
        .to_str()
        .unwrap()
}

#[test]
fn vendor_license_and_version() {
    let package: Value =
        serde_json::from_slice(&std::fs::read(vendor_dir().join("package.json")).unwrap()).unwrap();
    assert_eq!(package["name"], "@scalar/api-reference");
    assert_eq!(package["license"], "MIT");
    assert_eq!(package["version"], SCALAR_VERSION);
    let version = std::fs::read_to_string(vendor_dir().join("VERSION")).unwrap();
    assert_eq!(version.trim(), SCALAR_VERSION);
    let license = std::fs::read_to_string(vendor_dir().join("LICENSE")).unwrap();
    assert!(license.starts_with("MIT License"), "{license}");
}

#[test]
fn vendor_checksums_match() {
    let sums = std::fs::read_to_string(vendor_dir().join("SHA256SUMS")).unwrap();
    let mut files = BTreeSet::new();
    let mut tarball = false;
    for line in sums.lines() {
        let (sum, name) = line.split_once("  ").unwrap();
        assert_eq!(sum.len(), 64, "{line}");
        if name == format!("api-reference-{SCALAR_VERSION}.tgz") {
            tarball = true;
            continue;
        }
        let bytes = std::fs::read(vendor_dir().join(name)).unwrap();
        assert_eq!(sha256_hex(&bytes), sum, "{name}");
        files.insert(name.to_string());
    }
    assert!(tarball, "SHA-256 del tarball assente");
    for name in ["standalone.js", "package.json", "LICENSE"] {
        assert!(files.contains(name), "{name} senza somma");
    }
}

#[tokio::test]
async fn served_bundle_is_vendored() {
    let vendored = std::fs::read(vendor_dir().join("standalone.js")).unwrap();
    let response = get_v1(&format!("/api/v1/docs/{}", bundle_name())).await;
    assert_eq!(response.status(), StatusCode::OK);
    let served = body_of(response).await;
    assert!(
        served == vendored,
        "bundle servito diverso da quello vendorizzato"
    );
}

/// Host di ogni `http(s)://<host>` del bundle (stessa estrazione dello
/// script di vendoring).
fn bundle_hosts(bundle: &[u8]) -> BTreeSet<String> {
    let mut hosts = BTreeSet::new();
    for scheme in [&b"http://"[..], &b"https://"[..]] {
        let mut at = 0;
        while let Some(found) = bundle[at..]
            .windows(scheme.len())
            .position(|window| window == scheme)
        {
            let start = at + found + scheme.len();
            let end = bundle[start..]
                .iter()
                .position(|c| !(c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-'))
                .map_or(bundle.len(), |len| start + len);
            if end > start {
                hosts.insert(String::from_utf8_lossy(&bundle[start..end]).into_owned());
            }
            at = start;
        }
    }
    hosts
}

#[test]
fn bundle_hosts_are_listed() {
    let bundle = std::fs::read(vendor_dir().join("standalone.js")).unwrap();
    let listed: BTreeSet<String> = std::fs::read_to_string(vendor_dir().join("EXTERNAL_HOSTS"))
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (host, reason) = line.split_once(' ').unwrap_or((line, ""));
            assert!(!reason.trim().is_empty(), "{host} senza motivo");
            host.to_string()
        })
        .collect();
    let found = bundle_hosts(&bundle);
    assert!(!found.is_empty());
    let missing: Vec<&String> = found.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "host del bundle fuori elenco: {missing:?}"
    );
}

#[tokio::test]
async fn page_headers() {
    let response = get_v1("/api/v1/docs").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header_of(&response, header::CONTENT_TYPE),
        "text/html; charset=utf-8"
    );
    assert_eq!(header_of(&response, header::CONTENT_SECURITY_POLICY), CSP);
    assert_eq!(
        header_of(&response, header::X_CONTENT_TYPE_OPTIONS),
        "nosniff"
    );
    assert_eq!(header_of(&response, header::REFERRER_POLICY), "no-referrer");
    assert_eq!(header_of(&response, header::CACHE_CONTROL), "no-cache");
    let page = String::from_utf8(body_of(response).await).unwrap();
    // I tre file, in quest'ordine, dalla tabella.
    let css = page
        .find(&format!("/api/v1/docs/{}", style_name()))
        .unwrap();
    let script = page
        .find(&format!("/api/v1/docs/{}", script_name()))
        .unwrap();
    let bundle = page
        .find(&format!("/api/v1/docs/{}", bundle_name()))
        .unwrap();
    assert!(css < script && script < bundle, "{page}");
    assert!(!page.contains("async"), "{page}");
}

#[tokio::test]
async fn assets_headers_and_cache() {
    for (name, content_type, cache) in [
        (
            bundle_name(),
            "text/javascript; charset=utf-8",
            "public, max-age=31536000, immutable",
        ),
        (script_name(), "text/javascript; charset=utf-8", "no-cache"),
        (style_name(), "text/css; charset=utf-8", "no-cache"),
    ] {
        let response = get_v1(&format!("/api/v1/docs/{name}")).await;
        assert_eq!(response.status(), StatusCode::OK, "{name}");
        assert_eq!(
            header_of(&response, header::CONTENT_TYPE),
            content_type,
            "{name}"
        );
        assert_eq!(header_of(&response, header::CACHE_CONTROL), cache, "{name}");
        assert_eq!(
            header_of(&response, header::X_CONTENT_TYPE_OPTIONS),
            "nosniff",
            "{name}"
        );
        assert_eq!(
            header_of(&response, header::REFERRER_POLICY),
            "no-referrer",
            "{name}"
        );
    }
}

#[tokio::test]
async fn no_external_url_in_page_script_css() {
    for path in [
        "/api/v1/docs".to_string(),
        format!("/api/v1/docs/{}", script_name()),
        format!("/api/v1/docs/{}", style_name()),
    ] {
        let text = text_of(&path).await;
        assert!(!text.contains("http://"), "{path}");
        assert!(!text.contains("https://"), "{path}");
        assert!(!text.contains("//cdn"), "{path}");
    }
    // Il CSS servito è il tema del pannello più il nostro, col font Inter
    // dalla stessa origine.
    let css = text_of(&format!("/api/v1/docs/{}", style_name())).await;
    let theme = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../style/theme.css"
    ));
    assert!(css.starts_with(theme), "il CSS non comincia con theme.css");
    assert!(css.contains("url(\"/fonts/InterVariable.woff2\")"), "{css}");
    for variable in [
        "--scalar-background-1",
        "--scalar-color-1",
        "--scalar-color-accent",
        "--scalar-border-color",
        "--scalar-radius",
        "--scalar-font",
    ] {
        assert!(css.contains(variable), "{variable}");
    }
}

#[tokio::test]
async fn boot_script_has_no_proxy_and_no_external_url() {
    let script = text_of(&format!("/api/v1/docs/{}", script_name())).await;
    assert!(!script.contains("proxyUrl"), "chiave proxyUrl presente");
    assert!(!script.contains("proxy:"), "chiave proxy presente");
    for required in [
        "withDefaultFonts: false",
        "persistAuth: false",
        "credentials: \"omit\"",
        "url: \"/api/v1/openapi.json\"",
        "hideClientButton: true",
        "telemetry: false",
        "yggdrasil-tema",
        "XMLHttpRequest.prototype.send",
        "DOMContentLoaded",
    ] {
        assert!(script.contains(required), "{required} assente");
    }
}

#[tokio::test]
async fn page_has_no_inline_script() {
    let page = text_of("/api/v1/docs").await;
    let mut scripts = 0;
    for (at, _) in page.match_indices("<script") {
        let tag_end = page[at..].find('>').unwrap() + at;
        let tag = &page[at..=tag_end];
        assert!(tag.contains(" src=\"/api/v1/docs/"), "{tag}");
        assert!(
            page[tag_end + 1..].starts_with("</script>"),
            "script con contenuto: {tag}"
        );
        scripts += 1;
    }
    assert_eq!(scripts, 2);
    // Nessun gestore d'evento in linea (` onload=`, ` onclick=`, …).
    for (at, _) in page.match_indices(" on") {
        let name: String = page[at + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        assert!(
            !page[at + 1 + name.len()..].starts_with('='),
            "gestore d'evento in linea: {name}"
        );
    }
    assert!(!page.contains("javascript:"), "URL javascript:");
    assert!(!page.contains("<style"), "stile in linea");
}

#[tokio::test]
async fn unknown_asset_404() {
    for name in [
        "altro.js".to_string(),
        "scalar-0.0.0.js".to_string(),
        "docs-0.0.0.css".to_string(),
        "standalone.js".to_string(),
        "..%2FCargo.toml".to_string(),
    ] {
        let response = get_v1(&format!("/api/v1/docs/{name}")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{name}");
        assert_eq!(
            header_of(&response, header::X_CONTENT_TYPE_OPTIONS),
            "nosniff",
            "{name}"
        );
        assert_eq!(
            header_of(&response, header::REFERRER_POLICY),
            "no-referrer",
            "{name}"
        );
        assert!(
            header_of(&response, header::CONTENT_TYPE).starts_with("application/json"),
            "{name}"
        );
        let body: Value = serde_json::from_slice(&body_of(response).await).unwrap();
        assert_eq!(body["error"]["code"], "not_found", "{name}");
    }
}

/// Router completo dell'applicazione, come in produzione, con l'IP del client.
fn app_with_client(state: AppState, client: IpAddr) -> Router {
    yggdrasil_server::app_router(state).layer(axum::middleware::from_fn(
        move |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            request.extensions_mut().insert(ClientAddr(client));
            next.run(request).await
        },
    ))
}

#[tokio::test]
async fn public_without_session() {
    let client = IpAddr::from([127, 0, 0, 1]);
    for path in [
        "/api/v1/docs".to_string(),
        format!("/api/v1/docs/{}", bundle_name()),
        format!("/api/v1/docs/{}", script_name()),
        format!("/api/v1/docs/{}", style_name()),
    ] {
        let response = send(app_with_client(lazy_state().await, client), &path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
}

/// Il firewall tratta pagina e file come `openapi.json`, «web del tenant»
/// (spec 8b §11.1, §14): chiusi con il web del tenant «solo fidate», aperti
/// con il solo web della piattaforma «solo fidate».
#[tokio::test]
async fn firewall_treats_docs_as_tenant_web() {
    let outside = IpAddr::from([198, 51, 100, 9]);
    let trusted = IpAddr::from([192, 0, 2, 9]);
    let paths = [
        "/api/v1/docs".to_string(),
        format!("/api/v1/docs/{}", script_name()),
    ];
    let behind_firewall = |state: AppState, client: IpAddr| {
        yggdrasil_server::api_v1::router(state.clone())
            .layer(axum::middleware::from_fn_with_state(state, http_firewall))
            .layer(axum::middleware::from_fn(
                move |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                    request.extensions_mut().insert(ClientAddr(client));
                    next.run(request).await
                },
            ))
    };
    let settings_with = |tenant: Access, platform: Access| {
        let mut settings = SecuritySettings {
            networks: vec![NetworkEntry {
                network: Cidr::parse("192.0.2.0/24").unwrap(),
                zone: Zone::Trusted,
                note: None,
            }],
            ..SecuritySettings::default()
        };
        settings.access.web_tenant = tenant;
        settings.access.web_platform = platform;
        settings
    };

    // Solo la piattaforma chiusa: la documentazione resta aperta a tutti.
    let state = lazy_state().await;
    state.security.replace(FirewallSnapshot::build(
        &settings_with(Access::All, Access::TrustedOnly),
        &[],
        &[],
    ));
    for path in &paths {
        let response = send(behind_firewall(state.clone(), outside), path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }

    // Web del tenant «solo fidate»: fuori 403, dalla rete fidata 200.
    let state = lazy_state().await;
    state.security.replace(FirewallSnapshot::build(
        &settings_with(Access::TrustedOnly, Access::All),
        &[],
        &[],
    ));
    for path in &paths {
        let response = send(behind_firewall(state.clone(), outside), path).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let response = send(behind_firewall(state.clone(), trusted), path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
}

/// L'OpenAPI che la pagina mostra si può provare dalla pagina: ogni
/// parametro `"in": "path"` compare come `{nome}` nel percorso (i parametri
/// di query dichiarati come path bloccano il «Send» di Scalar), `limit` degli
/// elenchi è di query, e dove un'operazione accetta Bearer e sessione il
/// Bearer viene prima (Scalar costruisce l'esempio col primo requisito).
#[test]
fn openapi_parameters_and_security_order_fit_the_page() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let mut wrong = Vec::new();
    let mut session_first = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            for parameter in operation["parameters"].as_array().into_iter().flatten() {
                let name = parameter["name"].as_str().unwrap();
                if parameter["in"] == "path" && !path.contains(&format!("{{{name}}}")) {
                    wrong.push(format!("{method} {path}: {name}"));
                }
            }
            let names: Vec<String> = operation["security"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|requirement| {
                    requirement
                        .as_object()
                        .unwrap()
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .collect();
            let bearer = names.iter().position(|name| name == "bearer");
            let session = names.iter().position(|name| name == "session");
            if let (Some(bearer), Some(session)) = (bearer, session)
                && session < bearer
            {
                session_first.push(format!("{method} {path}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "parametri path fuori dal percorso: {wrong:?}"
    );
    assert!(
        session_first.is_empty(),
        "sessione prima del Bearer: {session_first:?}"
    );
    let limit = document["paths"]["/api/v1/users"]["get"]["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|parameter| parameter["name"] == "limit")
        .unwrap();
    assert_eq!(limit["in"], "query");
}
