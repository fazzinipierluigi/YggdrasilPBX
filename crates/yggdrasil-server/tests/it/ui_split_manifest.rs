//! Leptos 0.8 (`HydrationScripts`) legge una volta per processo
//! `{site_root}/{site_pkg_dir}/__wasm_split_manifest.json` e fa `expect` se
//! il file esiste ma non è JSON valido. Con il `site_root` predefinito del
//! builder (`.`, la directory corrente; `target/site` se letto dalle
//! variabili `LEPTOS_*`) un file estraneo nella
//! directory di lavoro del servizio manderebbe in panic il rendering di ogni
//! pagina. `ui::leptos_options` fissa un `site_root` assoluto in cui il file
//! non può esistere: il rendering non dipende dalla directory corrente.
//!
//! Binario di test a sé: il manifest si legge una sola volta per processo
//! (`OnceLock`) e la directory corrente è di tutto il processo.

use axum::http::StatusCode;
use tower::ServiceExt;

#[tokio::test]
async fn pages_render_whatever_the_working_directory_contains() {
    let cwd = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cwd-con-manifest-non-valido");
    for pkg in [cwd.join("pkg"), cwd.join("target/site/pkg")] {
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("__wasm_split_manifest.json"), b"{ non e' JSON").unwrap();
    }
    std::env::set_current_dir(&cwd).unwrap();

    let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    let state = yggdrasil_server::AppState {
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
    };
    let router = yggdrasil_server::ui::router(state);
    // Pagina pubblica: la guardia non tocca MongoDB.
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .uri("/acme/login")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("</html>"), "{body}");
}

#[test]
fn the_site_root_does_not_depend_on_the_working_directory() {
    let options = yggdrasil_server::ui::leptos_options();
    assert!(
        std::path::Path::new(&*options.site_root).is_absolute(),
        "{}",
        options.site_root
    );
    let manifest = std::path::Path::new(&*options.site_root)
        .join(&*options.site_pkg_dir)
        .join("__wasm_split_manifest.json");
    assert!(!manifest.exists(), "{}", manifest.display());
}
