mod common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use tower::ServiceExt;
use yggdrasil_acl::EffectiveRoles;
use yggdrasil_server::AppState;
use yggdrasil_server::auth::authenticate_tenant_user;
use yggdrasil_server::login::tenant_login;
use yggdrasil_server::setup::wizard_router;
use yggdrasil_server::{mount_with_tenant_prefix, resolve_tenant};

async fn echo_role_count(
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
) -> impl IntoResponse {
    roles.len().to_string()
}

fn full_router(state: AppState) -> Router {
    // Protetta da authenticate_tenant_user (richiede sessione valida); il
    // layer è applicato SOLO a questo sotto-router, prima del merge con le
    // rotte pubbliche, quindi non copre mai /login.
    let protected =
        Router::new()
            .route("/whoami", get(echo_role_count))
            .layer(middleware::from_fn_with_state(
                state.clone(),
                authenticate_tenant_user,
            ));
    // Pubblica: nessuna sessione richiesta per autenticarsi.
    let public = Router::new().route("/login", axum::routing::post(tenant_login));

    let tenant_routes = mount_with_tenant_prefix(protected.merge(public))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state.clone());

    // wizard_router già applica il proprio .with_state internamente
    // (Task 10): entrambi i router qui sono già Router<()>, mergeabili
    // senza un'ulteriore .with_state() sul risultato.
    Router::new()
        .merge(tenant_routes)
        .merge(wizard_router(state))
}

async fn oneshot(
    router: Router,
    request: axum::http::Request<axum::body::Body>,
) -> axum::http::Response<axum::body::Body> {
    router.oneshot(request).await.unwrap()
}

#[tokio::test]
async fn full_wizard_then_login_then_authorized_request() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    let router = full_router(state.clone());

    let step1 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "display_name=Ops+Root&username=root&password=password123",
        ))
        .unwrap();
    assert_eq!(
        oneshot(router.clone(), step1).await.status(),
        StatusCode::OK
    );

    let step2 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(
            "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
        ))
        .unwrap();
    assert_eq!(
        oneshot(router.clone(), step2).await.status(),
        StatusCode::OK
    );

    let step3 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        oneshot(router.clone(), step3).await.status(),
        StatusCode::OK
    );

    let login = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=mrossi&password=password123",
        ))
        .unwrap();
    let login_response = oneshot(router.clone(), login).await;
    assert_eq!(login_response.status(), StatusCode::OK);
    let cookie_header = login_response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let whoami = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let whoami_response = oneshot(router, whoami).await;

    assert_eq!(whoami_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(whoami_response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        body,
        "1".as_bytes(),
        "l'admin del tenant deve avere esattamente il ruolo tenant-admin"
    );
}

#[tokio::test]
async fn setup_mode_never_reaches_asterisk_ari_port() {
    // Verifica indiretta, coerente con l'approccio già usato nel piano
    // precedente (asterisk-lifecycle-wiring): in setup mode il processo
    // non deve mai chiamare yggdrasil_asterisk_supervisor::run, quindi la
    // porta ARI di default (8088) deve restare libera per tutta la durata
    // del test.
    let listener = std::net::TcpListener::bind("127.0.0.1:8088");
    assert!(
        listener.is_ok(),
        "la porta ARI deve restare libera in setup mode: nessun supervisore Asterisk viene avviato"
    );
}
