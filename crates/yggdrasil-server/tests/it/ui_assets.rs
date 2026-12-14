//! Asset della UI web incorporati nel binario (`target/site`, prodotto da
//! `packaging/ui/build-site.sh`) e pagine renderizzate da Leptos.

use axum::http::{StatusCode, header};
use tower::ServiceExt;
use yggdrasil_server::AppState;
use yggdrasil_server::ui;

/// Stato senza MongoDB raggiungibile: il client del driver si collega solo
/// alla prima operazione, e né gli asset né la pagina iniziale ne fanno.
async fn state_without_mongo() -> AppState {
    let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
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

async fn get(router: axum::Router, uri: &str) -> axum::response::Response {
    let request = axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(request).await.unwrap()
}

async fn get_with(
    router: axum::Router,
    uri: &str,
    name: &str,
    value: &str,
) -> axum::response::Response {
    let request = axum::http::Request::builder()
        .uri(uri)
        .header(name, value)
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(request).await.unwrap()
}

fn content_type(response: &axum::response::Response) -> &str {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
}

async fn body(response: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}

#[tokio::test]
async fn stylesheet_is_served_with_the_theme() {
    let response = get(
        ui::router(state_without_mongo().await),
        "/pkg/yggdrasil.css",
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(content_type(&response), "text/css; charset=utf-8");
    let css = String::from_utf8(body(response).await).unwrap();
    // Forma minificata (lightningcss di cargo-leptos) di
    // `oklch(0.508 0.118 165.612)`, il `--primary` di style/theme.css.
    assert!(css.contains("oklch(50.8% .118 165.612)"), "{css}");
}

#[tokio::test]
async fn wasm_and_javascript_are_served() {
    let router = ui::router(state_without_mongo().await);

    let wasm = get(router.clone(), "/pkg/yggdrasil.wasm").await;
    assert_eq!(wasm.status(), StatusCode::OK);
    assert_eq!(content_type(&wasm), "application/wasm");
    assert_eq!(&body(wasm).await[..4], b"\0asm");

    let js = get(router, "/pkg/yggdrasil.js").await;
    assert_eq!(js.status(), StatusCode::OK);
    assert_eq!(content_type(&js), "text/javascript; charset=utf-8");
}

#[tokio::test]
async fn inter_fonts_are_served() {
    let router = ui::router(state_without_mongo().await);
    for font in ["InterVariable.woff2", "InterVariable-Italic.woff2"] {
        let response = get(router.clone(), &format!("/fonts/{font}")).await;
        assert_eq!(response.status(), StatusCode::OK, "{font}");
        assert_eq!(content_type(&response), "font/woff2", "{font}");
        assert_eq!(&body(response).await[..4], b"wOF2", "{font}");
    }
}

/// Gli script dei toast Sonner di rust-ui sono serviti dal binario, allo
/// stesso percorso del sito di rust-ui (il caricatore chiede
/// `/app_components/sonner.js`); il loro CSS è nel foglio di stile del sito.
/// Il logo di Yggdrasil è servito dal binario come SVG: marchio della
/// sidebar e del login (maschera CSS) e icona della scheda del browser.
#[tokio::test]
async fn brand_logo_is_served() {
    let router = ui::router(state_without_mongo().await);
    let response = get(router, "/brand/yggdrasil.svg").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(content_type(&response), "image/svg+xml");
    let logo = body(response).await;
    let logo = String::from_utf8_lossy(&logo);
    assert!(logo.starts_with("<svg"), "{logo}");
    assert!(logo.contains("<title>Yggdrasil PBX</title>"), "{logo}");
}

#[tokio::test]
async fn sonner_scripts_and_styles_are_served() {
    let router = ui::router(state_without_mongo().await);
    for script in ["lazy_load_sonner.js", "sonner.js"] {
        let response = get(router.clone(), &format!("/app_components/{script}")).await;
        assert_eq!(response.status(), StatusCode::OK, "{script}");
        assert_eq!(
            content_type(&response),
            "text/javascript; charset=utf-8",
            "{script}"
        );
    }
    let loader = body(get(router.clone(), "/app_components/lazy_load_sonner.js").await).await;
    let loader = String::from_utf8_lossy(&loader);
    assert!(loader.contains("/app_components/sonner.js"), "{loader}");
    let css = body(get(router, "/pkg/yggdrasil.css").await).await;
    let css = String::from_utf8_lossy(&css);
    assert!(css.contains("SonnerItem"), "sonner.css nel foglio di stile");
}

#[tokio::test]
async fn missing_asset_is_not_found() {
    let router = ui::router(state_without_mongo().await);
    for uri in [
        "/pkg/inesistente.css",
        "/fonts/inesistente.woff2",
        // I file di tipi di wasm-bindgen non servono al browser e non sono
        // incorporati.
        "/pkg/yggdrasil.d.ts",
        "/pkg/../pkg/yggdrasil.css",
    ] {
        let response = get(router.clone(), uri).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
}

/// Nomi degli asset fissi (non contengono un hash): il browser li rivalida a
/// ogni uso e, se non sono cambiati, riceve un 304 senza corpo.
#[tokio::test]
async fn assets_are_revalidated_with_etag() {
    let router = ui::router(state_without_mongo().await);

    let response = get(router.clone(), "/pkg/yggdrasil.wasm").await;
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-cache"
    );
    let etag = response
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(etag.starts_with('"') && etag.ends_with('"'), "{etag}");

    let cached = get_with(
        router.clone(),
        "/pkg/yggdrasil.wasm",
        "if-none-match",
        &etag,
    )
    .await;
    assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(cached.headers().get(header::ETAG).unwrap(), etag.as_str());
    assert!(body(cached).await.is_empty());

    let other = get_with(router, "/pkg/yggdrasil.css", "if-none-match", &etag).await;
    assert_eq!(other.status(), StatusCode::OK);
}

#[tokio::test]
async fn home_page_is_rendered_with_site_assets() {
    // Pagina pubblica (login del tenant): la guardia non consulta MongoDB.
    // Prima del Task 4 era `/`, la pagina provvisoria sostituita dallo
    // scheletro delle route con permessi dichiarati.
    let response = get(ui::router(state_without_mongo().await), "/acme/login").await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(content_type(&response).starts_with("text/html"));
    let html = String::from_utf8(body(response).await).unwrap();
    assert!(html.contains("Yggdrasil PBX"), "{html}");
    // Un solo foglio di stile: quello scritto nella shell.
    assert_eq!(html.matches("/pkg/yggdrasil.css").count(), 1, "{html}");
    // Script di idratazione con il nome del sito (LEPTOS_OUTPUT_NAME a
    // compilazione): `yggdrasil.wasm`, non `yggdrasil_bg.wasm`.
    assert!(html.contains("/pkg/yggdrasil.js"), "{html}");
    assert!(html.contains("/pkg/yggdrasil.wasm"), "{html}");
    assert!(!html.contains("yggdrasil_bg"), "{html}");
    // Lo spazio dei nomi SVG delle icone è un identificatore, non una risorsa.
    let external = html.replace("xmlns=\"http://www.w3.org/2000/svg\"", "");
    assert!(
        !external.contains("http://") && !external.contains("https://"),
        "risorsa esterna: {html}"
    );
}

#[tokio::test]
async fn unknown_page_is_not_found() {
    let response = get(
        ui::router(state_without_mongo().await),
        "/pagina-inesistente",
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// In modalità setup solo gli asset sono serviti: il resto resta al wizard.
#[tokio::test]
async fn assets_router_serves_only_assets() {
    let router = ui::assets_router();

    let css = get(router.clone(), "/pkg/yggdrasil.css").await;
    assert_eq!(css.status(), StatusCode::OK);

    let home = get(router, "/").await;
    assert_eq!(home.status(), StatusCode::NOT_FOUND);
}

/// I file di JsSIP e del telefono nel browser: `Content-Type` da script,
/// `nosniff`, `ETag`, corpo uguale al file vendorizzato (lo SHA-256 è quello
/// di `SHA256SUMS`); un nome sconosciuto dà 404.
#[tokio::test]
async fn webphone_assets_served() {
    use sha2::{Digest, Sha256};

    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yggdrasil-ui/assets/webphone");
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    let expected = sums
        .lines()
        .find_map(|line| {
            let (sum, name) = line.split_once("  ")?;
            (name == "jssip-3.10.10.min.js").then(|| sum.to_string())
        })
        .unwrap();

    let router = ui::router(state_without_mongo().await);
    let response = get(router.clone(), "/webphone/jssip-3.10.10.min.js").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(content_type(&response), "text/javascript; charset=utf-8");
    assert_eq!(
        response
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    let etag = response
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(etag, format!("\"{expected}\""));
    let served = body(response).await;
    let digest: String = Sha256::digest(&served)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(digest, expected);

    let unknown = get(router, "/webphone/non-esiste.js").await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

/// `nosniff` su ogni asset servito (Ruling 9 del piano).
#[tokio::test]
async fn assets_carry_nosniff() {
    let router = ui::assets_router();
    let response = get(router.clone(), "/pkg/yggdrasil.css").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
}

/// `nosniff` anche sul 304 della rivalidazione (revisione finale del pezzo
/// 12b, minor 8): il browser riusa la copia in cache con le intestazioni
/// nuove.
#[tokio::test]
async fn not_modified_carries_nosniff() {
    let router = ui::assets_router();
    let response = get(router.clone(), "/webphone/webphone.js").await;
    assert_eq!(response.status(), StatusCode::OK);
    let etag = response
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let cached = get_with(router, "/webphone/webphone.js", "if-none-match", &etag).await;
    assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(
        cached
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
}

/// Lo strato nostro `webphone.js` accanto a JsSIP: `Content-Type` da script,
/// `nosniff`, corpo uguale al file del repository (spec 12 §14.5).
#[tokio::test]
async fn webphone_js_served() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../yggdrasil-ui/assets/webphone/webphone.js");
    let expected = std::fs::read(file).unwrap();

    let router = ui::router(state_without_mongo().await);
    let response = get(router, "/webphone/webphone.js").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(content_type(&response), "text/javascript; charset=utf-8");
    assert_eq!(
        response
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    assert_eq!(body(response).await, expected);
}
