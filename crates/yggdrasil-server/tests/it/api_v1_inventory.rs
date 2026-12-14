//! Inventario dell'API v1: l'OpenAPI è pubblico e valido, ogni rotta del
//! router compare nell'OpenAPI e viceversa, ogni rotta dichiara il permesso
//! e nessuna server function sta sotto `/api/v1`. Con MongoDB solo il primo
//! test: sotto `flock`.

use crate::common;

use axum::http::{Request, StatusCode};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{PermissionDeclaration, PublicRoute, SelfRoute};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::{V1_ROUTES, all_routes, openapi};

/// Rotte che non compaiono nell'OpenAPI per costruzione: il documento stesso
/// e la pagina della documentazione con i suoi file (pezzo 8b, spec §11.1),
/// tutte `PublicRoute`.
const NOT_IN_OPENAPI: &[&str] = &[
    "/api/v1/openapi.json",
    "/api/v1/docs",
    "/api/v1/docs/{asset}",
];

#[tokio::test]
async fn openapi_is_public_and_valid_3_1() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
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
    };
    // Dal router completo dell'applicazione, senza sessione.
    let response = yggdrasil_server::app_router(state)
        .layer(axum::middleware::from_fn(
            |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                request
                    .extensions_mut()
                    .insert(yggdrasil_server::ClientAddr(std::net::IpAddr::from([
                        127, 0, 0, 1,
                    ])));
                next.run(request).await
            },
        ))
        .oneshot(
            Request::builder()
                .uri("/api/v1/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    let document: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        document["openapi"].as_str().unwrap().starts_with("3.1"),
        "{}",
        document["openapi"]
    );
    assert_eq!(document["info"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(document["paths"].is_object());
}

#[test]
fn every_v1_route_is_documented_and_vice_versa() {
    let document = serde_json::to_value(openapi()).unwrap();
    let documented: BTreeSet<String> = document["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(path, item)| {
            item.as_object()
                .unwrap()
                .keys()
                .filter(|key| {
                    matches!(
                        key.as_str(),
                        "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
                    )
                })
                .map(move |method| format!("{} {path}", method.to_uppercase()))
                .collect::<Vec<_>>()
        })
        .collect();
    let routed: BTreeSet<String> = all_routes()
        .filter(|route| !NOT_IN_OPENAPI.contains(&route.path))
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    assert_eq!(routed, documented);
    // Le eccezioni sono nell'elenco delle rotte, anche se non descritte.
    for path in NOT_IN_OPENAPI {
        assert!(all_routes().any(|route| route.path == *path), "{path}");
    }
}

/// Le eccezioni dell'OpenAPI sono `GET` pubblici, ciascuno con la sua
/// `PublicRoute` e il motivo (pezzo 8b, spec §11.1).
#[test]
fn not_in_openapi_are_public_routes() {
    let _ = yggdrasil_server::api_v1::router;
    for path in NOT_IN_OPENAPI {
        let route = format!("GET {path}");
        let public = inventory::iter::<PublicRoute>()
            .find(|public| public.route == route)
            .unwrap_or_else(|| panic!("{route} senza PublicRoute"));
        assert!(!public.reason.trim().is_empty(), "{route} senza motivo");
    }
}

/// Ogni operazione del tenant passa dall'estrattore che accetta il Bearer e
/// ne consuma il secchiello anche quando poi rifiuta (applicazione senza
/// utente, permesso mancante): tutte elencano il 429. Le rotte di
/// piattaforma non accettano Bearer.
#[test]
fn every_tenant_route_documents_429() {
    let document = serde_json::to_value(openapi()).unwrap();
    let mut missing = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        if path.starts_with("/api/v1/platform/") {
            continue;
        }
        for (method, operation) in item.as_object().unwrap() {
            let Some(responses) = operation.get("responses") else {
                continue;
            };
            if responses.get("429").is_none() {
                missing.push(format!("{} {path}", method.to_uppercase()));
            }
        }
    }
    assert!(missing.is_empty(), "senza 429: {missing:?}");
}

/// `all_routes()` dà le rotte dei pezzi 1-6 (`V1_ROUTES`), poi quelle dei
/// moduli di 7a, senza doppioni: router, inventari e OpenAPI leggono da lì.
#[test]
fn all_routes_contains_v1_routes() {
    let all: Vec<String> = all_routes()
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    let base: Vec<String> = V1_ROUTES
        .iter()
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    assert_eq!(all[..base.len()], base[..]);
    let unique: BTreeSet<&String> = all.iter().collect();
    assert_eq!(unique.len(), all.len(), "rotta ripetuta");
    let modules = [
        yggdrasil_server::api_v1::extensions::ROUTES,
        yggdrasil_server::api_v1::trunks::ROUTES,
        yggdrasil_server::api_v1::call_routes::ROUTES,
        yggdrasil_server::api_v1::classes::ROUTES,
        yggdrasil_server::api_v1::schedules::ROUTES,
        yggdrasil_server::api_v1::settings::ROUTES,
        yggdrasil_server::api_v1::sounds::ROUTES,
        yggdrasil_server::api_v1::ivrs::ROUTES,
        yggdrasil_server::api_v1::ring_groups::ROUTES,
        yggdrasil_server::api_v1::paging::ROUTES,
        yggdrasil_server::api_v1::parking::ROUTES,
        yggdrasil_server::api_v1::conferences::ROUTES,
        yggdrasil_server::api_v1::voicemail::ROUTES,
        yggdrasil_server::api_v1::recordings::ROUTES,
        yggdrasil_server::api_v1::queues::ROUTES,
        yggdrasil_server::api_v1::phones::ROUTES,
        yggdrasil_server::api_v1::provisioning::ROUTES,
        yggdrasil_server::api_v1::phone_files::ROUTES,
        yggdrasil_server::api_v1::platform_provisioning::ROUTES,
        yggdrasil_server::api_v1::platform_security::ROUTES,
        yggdrasil_server::api_v1::platform_backup::ROUTES,
        yggdrasil_server::api_v1::platform_sip_tls::ROUTES,
        yggdrasil_server::api_v1::webhooks::ROUTES,
        yggdrasil_server::api_v1::platform_webhooks::ROUTES,
        yggdrasil_server::api_v1::me_tokens::ROUTES,
        yggdrasil_server::api_v1::personal_tokens::ROUTES,
        yggdrasil_server::api_v1::docs::ROUTES,
    ];
    let expected = base.len() + modules.iter().map(|routes| routes.len()).sum::<usize>();
    assert_eq!(all.len(), expected);
    for route in modules.iter().flat_map(|routes| routes.iter()) {
        let key = format!("{} {}", route.method, route.path);
        assert!(all.contains(&key), "{key} assente da all_routes()");
    }
}

#[test]
fn every_v1_route_declares_permission() {
    // Riferimento al modulo che dichiara le rotte: il linker tiene il suo
    // oggetto e con lui le voci dell'inventario.
    let _ = yggdrasil_server::api_v1::router;
    let mut declared: BTreeSet<String> = BTreeSet::new();
    declared.extend(
        inventory::iter::<PermissionDeclaration>().map(|declaration| declaration.route.to_string()),
    );
    declared.extend(inventory::iter::<SelfRoute>().map(|route| route.route.to_string()));
    declared.extend(inventory::iter::<PublicRoute>().map(|route| route.route.to_string()));
    declared.extend(
        inventory::iter::<yggdrasil_server::api_v1::PlatformRoute>()
            .map(|route| route.route.to_string()),
    );
    for route in all_routes() {
        let key = format!("{} {}", route.method, route.path);
        assert!(declared.contains(&key), "{key} senza dichiarazione");
    }
}

/// Le due rotte degli eventi (Fase 4, pezzo 3): `SelfRoute` con il motivo
/// della spec, nessun permesso di modulo sulla rotta (i permessi valgono per
/// tipo di evento).
#[test]
fn events_routes_are_self_routes() {
    let _ = yggdrasil_server::api_v1::router;
    for route in ["GET /api/v1/events", "GET /api/v1/events/types"] {
        let declared = inventory::iter::<SelfRoute>()
            .find(|declared| declared.route == route)
            .unwrap_or_else(|| panic!("{route} senza SelfRoute"));
        assert_eq!(
            declared.reason,
            "qualunque credenziale del tenant; i permessi valgono per tipo di evento"
        );
        assert!(
            !inventory::iter::<PermissionDeclaration>().any(|d| d.route == route),
            "{route} con un permesso di modulo"
        );
        let (method, path) = route.split_once(' ').unwrap();
        assert!(
            all_routes().any(|r| r.method == method && r.path == path),
            "{route} non montata"
        );
    }
}

#[test]
fn server_fn_prefix_never_v1() {
    let offending: Vec<&str> = leptos::server_fn::axum::server_fn_paths()
        .map(|(path, _)| path)
        .filter(|path| *path == "/api/v1" || path.starts_with("/api/v1/"))
        .collect();
    assert!(offending.is_empty(), "{offending:?}");
}

async fn state() -> (common::TestMongo, AppState) {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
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
    };
    (mongo, state)
}

async fn status_of(state: &AppState, method: &str, path: &str) -> (StatusCode, Value) {
    let response = yggdrasil_server::api_v1::router(state.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Percorso della tabella con i parametri sostituiti da un valore qualunque.
fn concrete(path: &str) -> String {
    let mut out = String::new();
    let mut in_param = false;
    for c in path.chars() {
        match c {
            '{' => {
                in_param = true;
                out.push('x');
            }
            '}' => in_param = false,
            c if !in_param => out.push(c),
            _ => {}
        }
    }
    out
}

#[tokio::test]
async fn declared_method_is_the_mounted_one() {
    let (_mongo, state) = state().await;
    for route in all_routes() {
        // I file della documentazione sono una tabella fissa: un nome
        // qualunque è 404, ne serve uno vero (il piccolo script d'avvio).
        let path = if route.path == "/api/v1/docs/{asset}" {
            format!("/api/v1/docs/docs-{}.js", env!("CARGO_PKG_VERSION"))
        } else {
            concrete(route.path)
        };
        let (status, _) = status_of(&state, route.method, &path).await;
        assert_ne!(
            status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{} {} dichiarata ma non montata",
            route.method,
            route.path
        );
        assert_ne!(
            status,
            StatusCode::NOT_FOUND,
            "{} {}",
            route.method,
            route.path
        );
        // Un metodo che la tabella non dichiara per questo percorso: 405.
        let declared: BTreeSet<&str> = all_routes()
            .filter(|other| other.path == route.path)
            .map(|other| other.method)
            .collect();
        let undeclared = ["GET", "POST", "PUT", "PATCH", "DELETE"]
            .into_iter()
            .find(|method| !declared.contains(method))
            .unwrap();
        let (status, body) = status_of(&state, undeclared, &path).await;
        assert_eq!(
            status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{undeclared} {}",
            route.path
        );
        assert_eq!(
            body["error"]["code"], "method_not_allowed",
            "{}",
            route.path
        );
    }
}

#[tokio::test]
async fn unknown_v1_path_is_json_404_outside_stays_the_panel() {
    let (_mongo, state) = state().await;
    let (status, body) = status_of(&state, "GET", "/api/v1/non-esiste").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "not_found");
    let (status, body) = status_of(&state, "GET", "/api/v1/users/x/niente/altro").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "not_found");

    // Dal router completo: fuori da /api/v1 resta il fallback del pannello.
    let app = || {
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
    };
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/non-esiste")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], "not_found");
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/percorso/che/non/esiste")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    assert!(
        serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|body| body.get("error").cloned())
            .is_none(),
        "il pannello non deve rispondere con l'errore v1"
    );
}

#[test]
fn platform_routes_are_declared_exactly() {
    let _ = yggdrasil_server::api_v1::router;
    let declared: BTreeSet<&str> = inventory::iter::<yggdrasil_server::api_v1::PlatformRoute>()
        .map(|route| route.route)
        .collect();
    let routed: BTreeSet<String> = all_routes()
        .filter(|route| route.path.starts_with("/api/v1/platform/"))
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    assert_eq!(
        declared
            .iter()
            .map(|route| route.to_string())
            .collect::<BTreeSet<_>>(),
        routed
    );
}

#[tokio::test]
async fn api_v1_root_is_json_404() {
    let (_mongo, state) = state().await;
    for path in ["/api/v1", "/api/v1/"] {
        let (status, body) = status_of(&state, "GET", path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(body["error"]["code"], "not_found", "{path}");
    }
}

/// Ogni rotta interna del pannello (`PanelRoute`, spec §12) esiste nel
/// router dell'applicazione: con il cookie risponde come oggi (200), con il
/// solo Bearer valido di un'applicazione con i permessi del modulo 401.
#[tokio::test]
async fn every_panel_route_exists_and_refuses_bearer() {
    use crate::api_v1_bearer::app_with_token;
    use crate::api_v1_users::cookie_of;
    use crate::config_v1::config_fixture;
    use crate::users_service::add_user;
    use axum::http::header;
    use yggdrasil_acl::{Level, Module, PanelRoute};

    let _ = yggdrasil_server::panel_files::router;
    let _ = yggdrasil_server::panel_files::platform_router;
    let _ = yggdrasil_server::cti_routes::router;
    let routes: Vec<&str> = inventory::iter::<PanelRoute>()
        .map(|route| {
            assert!(
                !route.reason.trim().is_empty(),
                "{} senza motivo",
                route.route
            );
            route.route
        })
        .collect();
    for wanted in [
        "GET /{tenant}/contacts/export",
        "POST /{tenant}/contacts/import",
        "GET /{tenant}/me/contacts/export",
        "POST /{tenant}/me/contacts/import",
        "GET /{tenant}/cdr/export",
        "POST /platform/firmware",
        "POST /platform/firmware/check",
        "GET /platform/backup/file/{nome}",
    ] {
        assert!(routes.contains(&wanted), "{wanted} non dichiarata");
    }

    let cfx = config_fixture().await;
    let fx = &cfx.fx;
    let platform = cfx.platform_cookie().await;
    let admin = add_user(fx, "admin", &["tenant-admin", "privacy-admin"]).await;
    let cookie = cookie_of(fx, &admin).await;
    let (_, _, token) = app_with_token(
        fx,
        "Pannello",
        &[
            (Module::Contacts, Level::Scrittura),
            (Module::Cdr, Level::Scrittura),
            (Module::PersonalData, Level::Scrittura),
        ],
    )
    .await;
    // Un backup da scaricare (spec 8b §12): configurazione di Asterisk per il
    // contesto dei backup, cartella propria, un file con un nome valido (il
    // download non lo decifra).
    let backups = tempfile::tempdir().unwrap();
    let backup_dir = backups.path().join("backup");
    std::fs::create_dir_all(&backup_dir).unwrap();
    let backup_name = "yggdrasil-20260101-000000-manuale.yggbak";
    std::fs::write(backup_dir.join(backup_name), b"backup di prova").unwrap();
    let asterisk_dir = fx.state.asterisk_config_dir.to_str().unwrap().to_string();
    fx.state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(mongodb::bson::doc! {
            "_id": "asterisk",
            "data_dir": &asterisk_dir,
            "config_dir": &asterisk_dir,
        })
        .await
        .unwrap();
    let mut state = fx.state.clone();
    state.backup = yggdrasil_server::backup::ops::BackupShared::new(backup_dir);
    let app = || {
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
    };
    // I parametri oltre `{tenant}` prendono valori fittizi: nessun oggetto
    // con quei nomi esiste nella fixture.
    let request = |route: &str, credential: (header::HeaderName, String)| {
        let (method, path) = route.split_once(' ').unwrap();
        let path = path
            .replace("{tenant}", "acme")
            .replace("{name}", "fittizio")
            .replace("{number}", "999")
            .replace("{folder}", "inbox")
            .replace("{index}", "0")
            .replace("{id}", &"0".repeat(64));
        let builder = Request::builder()
            .method(method)
            .header(credential.0, credential.1);
        if method == "POST" {
            builder
                .uri(format!("{path}?mode=aggiungi&dry_run=true"))
                .header(header::CONTENT_TYPE, "text/csv")
                .body(axum::body::Body::from("Nome\r\nAnna\r\n"))
                .unwrap()
        } else {
            builder.uri(path).body(axum::body::Body::empty()).unwrap()
        }
    };
    // Le rotte dei file (audio, registrazioni, messaggi vocali, pezzo 7b)
    // vogliono un oggetto che esista: con i valori fittizi la rotta c'è se
    // risponde con il suo stato (404 dell'oggetto, 400 del PUT senza
    // multipart) e non con quello di una rotta assente, provato qui sotto.
    // L'insieme è esattamente quello delle sei rotte della spec §16 più le
    // due della Web CTI (pezzo 11) e il proxy SIP del pezzo 12a: una rotta
    // nuova con parametri va aggiunta
    // qui. Con i dati veri le prova `api_v1_call_apps_inventory::panel_routes_stay`
    // (le sei) e `cti_routes` (le due della Web CTI).
    let with_object: [(&str, StatusCode); 9] = [
        ("GET /{tenant}/sounds/{name}/file", StatusCode::NOT_FOUND),
        ("PUT /{tenant}/sounds/{name}/file", StatusCode::BAD_REQUEST),
        ("GET /{tenant}/recordings/{id}/audio", StatusCode::NOT_FOUND),
        (
            "GET /{tenant}/recordings/{id}/download",
            StatusCode::NOT_FOUND,
        ),
        (
            "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio",
            StatusCode::NOT_FOUND,
        ),
        (
            "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download",
            StatusCode::NOT_FOUND,
        ),
        // Web CTI (pezzo 11): con la sessione di un utente senza interno
        // l'audio dà 404; senza l'upgrade WebSocket gli avvisi danno 400,
        // dopo i controlli d'accesso (che `cti_routes` prova uno per uno).
        (
            "GET /{tenant}/cti/voicemail/{id}/audio",
            StatusCode::NOT_FOUND,
        ),
        ("GET /{tenant}/cti/events", StatusCode::BAD_REQUEST),
        // Proxy SIP del telefono nel browser (pezzo 12a): dopo i controlli
        // d'accesso, senza il sottoprotocollo `sip` 400 (`webrtc_proxy` prova
        // gli altri punti uno per uno).
        ("GET /{tenant}/cti/sip", StatusCode::BAD_REQUEST),
    ];
    let mut parametric: Vec<&str> = routes
        .iter()
        .copied()
        .filter(|route| {
            !route.contains(" /platform/") && route.replace("{tenant}", "").contains('{')
        })
        .collect();
    parametric.sort_unstable();
    let mut expected: Vec<&str> = with_object
        .iter()
        .map(|(route, _)| *route)
        .filter(|route| route.replace("{tenant}", "").contains('{'))
        .collect();
    expected.sort_unstable();
    assert_eq!(parametric, expected, "rotte del pannello con parametri");
    // Una rotta che non c'è risponde in un altro modo (stato, tipo o
    // corpo): la risposta delle otto con il loro stato prova che il router
    // le ha, anche quando lo stato è un 404.
    let answer = |request: Request<axum::body::Body>| {
        let router = app();
        async move {
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let kind = response
                .headers()
                .get(header::CONTENT_TYPE)
                .map(|value| value.to_str().unwrap().to_string());
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, kind, body)
        }
    };
    for (route, status) in with_object {
        let (method, _) = route.split_once(' ').unwrap();
        let absent = format!("{method} /{{tenant}}/rotta-assente/{{name}}/file");
        let missing = answer(request(&absent, (header::COOKIE, cookie.clone()))).await;
        let present = answer(request(route, (header::COOKIE, cookie.clone()))).await;
        assert_eq!(present.0, status, "{route} con il cookie: {present:?}");
        assert_ne!(present, missing, "{route} risponde come {absent}");
    }
    // Le rotte di piattaforma: i firmware (spec 8a §17) con il cookie della
    // piattaforma rispondono come oggi (qui senza i dati del caricamento:
    // 422 prima di leggere il corpo; con i dati veri le prova
    // `api_v1_provisioning_inventory::panel_firmware_routes_stay`), il
    // download dei backup (spec 8b §12) dà il file; con il solo Bearer 401.
    for route in routes.iter().filter(|route| route.contains(" /platform/")) {
        let (method, path) = route.split_once(' ').unwrap();
        let path = path.replace("{nome}", backup_name);
        let download = path.starts_with("/platform/backup/file/");
        let platform_request = |credential: (header::HeaderName, String)| {
            Request::builder()
                .method(method)
                .uri(&path)
                .header(credential.0, credential.1)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let response = app()
            .oneshot(platform_request((header::COOKIE, platform.clone())))
            .await
            .unwrap();
        if download {
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "{route} con il cookie della piattaforma"
            );
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(&body[..], b"backup di prova", "{route}");
        } else {
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{route} con il cookie della piattaforma"
            );
        }
        let response = app()
            .oneshot(platform_request((
                header::AUTHORIZATION,
                format!("Bearer {token}"),
            )))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{route} con il solo Bearer"
        );
    }
    for route in routes
        .into_iter()
        .filter(|route| !route.contains(" /platform/"))
    {
        let expected = with_object
            .iter()
            .find(|(wanted, _)| *wanted == route)
            .map_or(StatusCode::OK, |(_, status)| *status);
        let response = app()
            .oneshot(request(route, (header::COOKIE, cookie.clone())))
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{route} con il cookie");
        let response = app()
            .oneshot(request(
                route,
                (header::AUTHORIZATION, format!("Bearer {token}")),
            ))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{route} con il solo Bearer"
        );
    }
}

/// Le rotte che un token personale apre anche con il solo `WebCti:
/// Scrittura` (Fase 4, pezzo 11, spec §15): esattamente le 9 dei comandi
/// sulle chiamate e il `PATCH` della presenza, ciascuna con il suo motivo.
#[test]
fn own_extension_routes_exact() {
    // Riferimento al modulo che dichiara le rotte: senza, il linker può
    // scartare le voci dell'inventario.
    let _ = yggdrasil_server::api_v1::router;
    let found: BTreeSet<String> = inventory::iter::<yggdrasil_acl::OwnExtensionRoute>()
        .map(|route| {
            assert!(!route.reason.is_empty(), "{} senza motivo", route.route);
            route.route.to_string()
        })
        .collect();
    let expected: BTreeSet<String> = [
        "POST /api/v1/calls",
        "GET /api/v1/calls",
        "GET /api/v1/calls/{id}",
        "DELETE /api/v1/calls/{id}",
        "POST /api/v1/calls/{id}/hold",
        "POST /api/v1/calls/{id}/resume",
        "POST /api/v1/calls/{id}/transfer",
        "POST /api/v1/calls/{id}/transfer/complete",
        "POST /api/v1/calls/{id}/transfer/cancel",
        "PATCH /api/v1/presence/{extension}",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(found, expected);
    assert_eq!(
        inventory::iter::<yggdrasil_acl::OwnExtensionRoute>().count(),
        10,
        "una voce per rotta"
    );
    // Ogni voce è una rotta v1 vera, con metodo e percorso montati.
    let mounted: BTreeSet<String> = all_routes()
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    for route in &expected {
        assert!(mounted.contains(route), "{route} non montata");
    }
}

/// Le 10 descrizioni OpenAPI dicono che basta anche `WebCti: Scrittura`
/// sul proprio interno; il tag `personal-tokens` ripete la regola e il
/// catalogo dei moduli dice che per `WebCti` conta solo `Scrittura`.
#[test]
fn openapi_mentions_web_cti() {
    let document = serde_json::to_value(openapi()).unwrap();
    let sentence =
        "Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.";
    for route in [
        ("post", "/api/v1/calls"),
        ("get", "/api/v1/calls"),
        ("get", "/api/v1/calls/{id}"),
        ("delete", "/api/v1/calls/{id}"),
        ("post", "/api/v1/calls/{id}/hold"),
        ("post", "/api/v1/calls/{id}/resume"),
        ("post", "/api/v1/calls/{id}/transfer"),
        ("post", "/api/v1/calls/{id}/transfer/complete"),
        ("post", "/api/v1/calls/{id}/transfer/cancel"),
        ("patch", "/api/v1/presence/{extension}"),
    ] {
        let operation = &document["paths"][route.1][route.0];
        let text = format!(
            "{} {}",
            operation["summary"].as_str().unwrap_or(""),
            operation["description"].as_str().unwrap_or("")
        );
        assert!(text.contains(sentence), "{} {}: {text}", route.0, route.1);
    }
    let tag = document["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tag| tag["name"] == "personal-tokens")
        .expect("tag personal-tokens");
    assert!(
        tag["description"].as_str().unwrap().contains("`WebCti`"),
        "{tag}"
    );
    let modules = &document["paths"]["/api/v1/permissions/modules"]["get"];
    assert!(
        modules["description"]
            .as_str()
            .unwrap_or("")
            .contains("`WebCti`"),
        "{modules}"
    );
}
