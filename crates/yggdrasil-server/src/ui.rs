//! UI web servita dal binario `yggdrasil`: asset del sito (WASM, JS, CSS,
//! font) incorporati a compilazione da `target/site` e pagine di
//! `yggdrasil_ui::App` renderizzate lato server da Leptos.
//!
//! Il sito è prodotto da `packaging/ui/build-site.sh`; `build.rs` ferma la
//! compilazione se manca. Il nome dei file (`yggdrasil.*`) è lo stesso di
//! `output-name` in `[[workspace.metadata.leptos]]` e di
//! `LEPTOS_OUTPUT_NAME` in `.cargo/config.toml`.

use crate::tenant::AppState;
use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use leptos::config::{Env, LeptosOptions};
use leptos::prelude::{provide_context, use_context};
use leptos_axum::{AxumRouteListing, LeptosRoutes, generate_route_list};
use std::sync::OnceLock;
use yggdrasil_ui::server::{BackendFuture, SessionBackend, StatusBackend};

/// Nome dei file del sito (`/pkg/yggdrasil.wasm`, `.js`, `.css`).
pub const OUTPUT_NAME: &str = "yggdrasil";
/// Prefisso degli asset di cargo-leptos (WASM, JS, CSS).
pub const PKG_PATH_PREFIX: &str = "/pkg/";
/// Prefisso dei font (da `crates/yggdrasil-ui/assets/fonts`).
pub const FONTS_PATH_PREFIX: &str = "/fonts/";
/// Prefisso degli script dei toast Sonner di rust-ui (da
/// `crates/yggdrasil-ui/assets/app_components`, lo stesso percorso del sito
/// di rust-ui: `lazy_load_sonner.js` carica `/app_components/sonner.js`).
pub const APP_COMPONENTS_PATH_PREFIX: &str = "/app_components/";
/// Prefisso del logo (da `crates/yggdrasil-ui/assets/brand`).
pub const BRAND_PATH_PREFIX: &str = "/brand/";
/// Prefisso di JsSIP vendorizzata e dello strato `webphone.js` (da
/// `crates/yggdrasil-ui/assets/webphone`): file pubblici, sempre raggiungibili.
pub const WEBPHONE_PATH_PREFIX: &str = "/webphone/";

/// Pagine della UI servite da axum (non da Leptos) dietro la stessa guardia,
/// ciascuna con la sua voce in `ui_auth::UI_PAGES`: `/` rimanda al login.
pub const AXUM_PAGES: &[&str] = &["/"];

/// Sito della UI incorporato nel binario, anche nelle build di debug e nei
/// test (`debug-embed`). I file di tipi `.d.ts` di wasm-bindgen non servono
/// al browser e restano fuori.
#[derive(rust_embed::Embed)]
#[folder = "$CARGO_MANIFEST_DIR/../../target/site"]
#[exclude = "*.d.ts"]
pub struct SiteAssets;

/// `site_root` di Leptos: un percorso assoluto sotto `/dev/null`, che non è
/// una directory, quindi nessun file vi può esistere. Gli asset sono
/// incorporati nel binario e il sito su disco non serve; Leptos 0.8
/// (`HydrationScripts`) però legge `{site_root}/pkg/__wasm_split_manifest.json`
/// e fa `expect` se il file c'è ma non è JSON valido. Con il valore
/// predefinito (`.`) dipenderebbe dalla directory corrente del servizio.
pub const SITE_ROOT: &str = "/dev/null/yggdrasil-site";

/// Opzioni di Leptos definite nel codice: il binario non legge `Cargo.toml`
/// né variabili `LEPTOS_*` a runtime, e nessun file dalla directory corrente
/// ([`SITE_ROOT`]).
pub fn leptos_options() -> LeptosOptions {
    LeptosOptions::builder()
        .output_name(OUTPUT_NAME)
        .site_root(SITE_ROOT)
        .site_pkg_dir("pkg")
        .env(Env::PROD)
        .build()
}

/// Solo gli asset del sito (`/pkg/*`, `/fonts/*`, `/app_components/*`,
/// `/brand/*`, `/webphone/*`),
/// senza pagine: è quello che serve in modalità setup.
pub fn assets_router() -> Router {
    Router::new()
        .route("/pkg/{*path}", get(pkg_asset))
        .route("/fonts/{*path}", get(font_asset))
        .route("/app_components/{*path}", get(app_component_asset))
        .route("/brand/{*path}", get(brand_asset))
        .route("/webphone/{*path}", get(webphone_asset))
}

/// Asset del sito più le pagine di [`yggdrasil_ui::App`], renderizzate da
/// Leptos dietro la guardia [`crate::ui_auth::ui_guard`] (permessi di
/// `UI_PAGES`). `state` è disponibile nel contesto reattivo di ogni pagina
/// (`use_context::<AppState>()`).
pub fn router(state: AppState) -> Router {
    build_router(state, None)
}

/// Come [`router`], con il `ping` di MongoDB della dashboard
/// (`tenant_system_status` e `platform_system_status`) verso `mongo` invece che verso `state.mongo`.
///
/// Serve ai test: l'autorizzazione usa sempre `state.mongo` (se non risponde
/// la guardia dà 503), quindi per provare la dashboard con un MongoDB che non
/// risponde al `ping` ad autorizzazione riuscita il `ping` va puntato
/// altrove. In produzione si usa [`router`].
#[doc(hidden)]
pub fn router_with_status_mongo(
    state: AppState,
    mongo: std::sync::Arc<yggdrasil_db::MongoContext>,
) -> Router {
    build_router(state, Some(crate::ui_status::StatusMongo(mongo)))
}

/// Rotte di [`yggdrasil_ui::App`], generate una volta sola per processo e
/// poi copiate: le usano [`router`] e il wizard di setup.
///
/// `generate_route_list` esegue `App` sotto
/// `leptos::server::SuppressResourceLoad`, che in leptos_server 0.8 è un flag
/// globale del processo, non del thread: ogni `Resource` che parte in
/// qualunque altro thread mentre il flag è attivo resta in attesa per sempre,
/// e la pagina in streaming che la contiene (per esempio la dashboard) non si
/// chiude mai. Generate una volta, prima della prima pagina servita, nessun
/// router costruito in seguito tocca più il flag.
pub fn route_list() -> Vec<AxumRouteListing> {
    static ROUTES: OnceLock<Vec<AxumRouteListing>> = OnceLock::new();
    ROUTES
        .get_or_init(|| generate_route_list(yggdrasil_ui::App))
        .clone()
}

fn build_router(state: AppState, status_mongo: Option<crate::ui_status::StatusMongo>) -> Router {
    let options = leptos_options();
    let routes = route_list();
    let shell_options = options.clone();
    let context_state = state.clone();
    Router::new()
        .leptos_routes_with_context(
            &options,
            routes,
            move || provide_request_context(&context_state, status_mongo.clone()),
            move || yggdrasil_ui::shell(shell_options.clone()),
        )
        .with_state(options)
        .route(
            "/",
            get(crate::ui_auth::root_redirect).with_state(state.clone()),
        )
        // Su ogni pagina e server function montata sopra, non sugli asset.
        .route_layer(axum::middleware::from_fn_with_state(
            state,
            crate::ui_auth::ui_guard,
        ))
        .merge(assets_router())
        // Percorso sconosciuto: documento statico temato, mai `App`.
        .fallback(|| async { crate::ui_auth::not_found_response() })
}

/// Contesto di Leptos per ogni pagina e server function: lo stato dell'app,
/// i backend delle server function (sessione, stato, wizard, gestione) e,
/// per le pagine che la guardia ha autorizzato, l'utente corrente e i suoi
/// permessi (dalle estensioni della
/// richiesta, che `leptos_axum` mette nel contesto come `Parts` prima di
/// questa funzione).
fn provide_request_context(state: &AppState, status_mongo: Option<crate::ui_status::StatusMongo>) {
    provide_context(state.clone());
    provide_context(SESSION_BACKEND);
    provide_context(STATUS_BACKEND);
    provide_context(crate::ui_manage::MANAGE_BACKEND);
    // Il wizard di setup rifiuta da sé fuori dalla modalità setup (manca
    // `setup::SetupMode` nel contesto); la guardia lo rifiuta già prima.
    provide_context(crate::setup::SETUP_BACKEND);
    if let Some(status_mongo) = status_mongo {
        provide_context(status_mongo);
    }
    let user = use_context::<axum::http::request::Parts>().and_then(|parts| {
        parts
            .extensions
            .get::<yggdrasil_ui::server::CurrentUser>()
            .cloned()
    });
    if let Some(user) = user {
        provide_context(user);
    }
    // Livelli dei moduli dell'utente del tenant, calcolati dalla guardia per
    // la navigazione (solo pagine del tenant autorizzate).
    let permissions = use_context::<axum::http::request::Parts>().and_then(|parts| {
        parts
            .extensions
            .get::<yggdrasil_ui::server::Permissions>()
            .copied()
    });
    if let Some(permissions) = permissions {
        provide_context(permissions);
    }
    // Sessione limitata (password da cambiare), per la pagina del cambio.
    let password = use_context::<axum::http::request::Parts>().and_then(|parts| {
        parts
            .extensions
            .get::<yggdrasil_ui::server::PasswordChange>()
            .copied()
    });
    if let Some(password) = password {
        provide_context(password);
    }
}

/// Implementazione delle server function di sessione di `yggdrasil_ui`.
pub const SESSION_BACKEND: SessionBackend = SessionBackend {
    tenant_login: tenant_login_backend,
    tenant_logout: tenant_logout_backend,
    platform_login: platform_login_backend,
    platform_logout: platform_logout_backend,
};

/// Implementazione di `system_status` di `yggdrasil_ui`.
pub const STATUS_BACKEND: StatusBackend = StatusBackend {
    tenant_system_status: crate::ui_status::tenant_system_status_backend,
    platform_system_status: crate::ui_status::platform_system_status_backend,
};

fn tenant_login_backend(tenant: String, username: String, password: String) -> BackendFuture {
    Box::pin(crate::login::ui_tenant_login(tenant, username, password))
}

fn tenant_logout_backend(tenant: String) -> BackendFuture {
    Box::pin(crate::login::ui_tenant_logout(tenant))
}

fn platform_login_backend(username: String, password: String) -> BackendFuture {
    Box::pin(crate::platform_auth::ui_platform_login(username, password))
}

fn platform_logout_backend() -> BackendFuture {
    Box::pin(crate::platform_auth::ui_platform_logout())
}

async fn pkg_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_asset(&format!("pkg/{path}"), &headers)
}

async fn font_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_asset(&format!("fonts/{path}"), &headers)
}

async fn app_component_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_asset(&format!("app_components/{path}"), &headers)
}

async fn brand_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_asset(&format!("brand/{path}"), &headers)
}

async fn webphone_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_asset(&format!("webphone/{path}"), &headers)
}

/// Risposta con il file incorporato `path`. I nomi non contengono un hash
/// del contenuto, quindi niente cache a lungo termine: `no-cache` più un
/// `ETag` (SHA-256 del file) e il 304 quando il browser ha già quella
/// versione.
fn serve_asset(path: &str, headers: &HeaderMap) -> Response {
    let Some(file) = SiteAssets::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = format!("\"{}\"", hex(&file.metadata.sha256_hash()));
    let cache_headers = [
        (header::ETAG, etag.clone()),
        (header::CACHE_CONTROL, "no-cache".to_string()),
        // Il browser non indovina il tipo: uno script resta uno script.
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
    ];
    if if_none_match(headers, &etag) {
        return (StatusCode::NOT_MODIFIED, cache_headers).into_response();
    }
    (
        cache_headers,
        [(header::CONTENT_TYPE, content_type(path))],
        file.data.into_owned(),
    )
        .into_response()
}

/// `If-None-Match` contiene `etag` (o `*`).
fn if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag == etag || tag == "*" || tag.strip_prefix("W/") == Some(etag))
}

/// Tipo del contenuto dall'estensione del file.
fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, extension)| extension) {
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        Some("svg") => "image/svg+xml",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}
