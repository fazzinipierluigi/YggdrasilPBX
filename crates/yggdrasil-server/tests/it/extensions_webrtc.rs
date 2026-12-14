//! Telefono nel browser nella configurazione dell'interno (Fase 4, pezzo 12a): test del Task 2.
//! Campo `webrtc` dell'interno (spec 12 §8): accensione, spegnimento,
//! regole (§8.2), rotazione della credenziale (§8.3), v1 e pannello (§8.4),
//! avvisi di `credentials_changed` (Ruling P5 e P6) e la password che non
//! esce mai. Fixture comune: `crate::config_v1`; MongoDB è quello del pool.

use crate::api_v1_extensions::fixture_with_astdb;
use crate::config_v1::{Auth, ConfigFx, capture_logs, config_fixture, send};
use crate::users_service::{actor, add_user};

use axum::http::{StatusCode, header};
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;
use tower::ServiceExt;
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::extensions::{self as service, ExtensionPatch, NewExtension};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::extension::{WEBRTC_NOT_ALLOWED, find_extension};

async fn create(state: &AppState, ctx: &TenantContext, number: &str) -> String {
    service::create_extension(
        state,
        ctx,
        NewExtension {
            number: number.to_string(),
            display_name: format!("Interno {number}"),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap()
    .sip_password
}

/// Accende (`true`) o spegne il telefono nel browser con il `patch` del servizio.
async fn set_web(
    state: &AppState,
    ctx: &TenantContext,
    number: &str,
    on: bool,
) -> Result<service::ExtensionInfo, ServiceError> {
    service::patch(
        state,
        ctx,
        number,
        ExtensionPatch {
            webrtc: Some(on),
            ..Default::default()
        },
    )
    .await
}

/// La password del dispositivo WebRTC letta da MongoDB; `None` se spento.
async fn web_password(ctx: &TenantContext, number: &str) -> Option<String> {
    find_extension(&ctx.db, number)
        .await
        .unwrap()
        .unwrap()
        .webrtc
        .map(|device| device.password)
}

/// Il documento grezzo dell'interno.
async fn raw(ctx: &TenantContext, number: &str) -> Document {
    ctx.db
        .collection::<Document>("extensions")
        .find_one(doc! { "_id": number })
        .await
        .unwrap()
        .unwrap()
}

fn assert_web_shape(password: &str) {
    assert_eq!(password.len(), 32, "{password}");
    assert!(
        password.bytes().all(|b| b.is_ascii_alphanumeric()),
        "{password}"
    );
}

fn assert_refused(result: Result<service::ExtensionInfo, ServiceError>) {
    match result {
        Err(ServiceError::Invalid { field, message }) => {
            assert_eq!(field, "webrtc");
            assert_eq!(message, WEBRTC_NOT_ALLOWED);
        }
        other => panic!("atteso 422 su webrtc: {other:?}"),
    }
}

fn drain(rx: &mut Receiver<String>) -> Vec<String> {
    let mut seen = Vec::new();
    while let Ok(slug) = rx.try_recv() {
        seen.push(slug);
    }
    seen
}

/// Server function del pannello con il corpo di un modulo.
async fn panel(cfx: &ConfigFx, cookie: &str, function: &str, body: &str) -> (StatusCode, String) {
    let router = yggdrasil_server::ui::router(cfx.state().clone());
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/{function}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie)
        .header(header::HOST, "pbx.example.it:8443")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn cookie(auth: &Auth) -> &str {
    match auth {
        Auth::Cookie(cookie) => cookie,
        _ => panic!("serve una sessione"),
    }
}

#[tokio::test]
async fn enable_generates_password() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    let sip = create(state, acme, "166").await;
    assert_eq!(web_password(acme, "166").await, None);
    let info = set_web(state, acme, "166", true).await.unwrap();
    assert!(info.webrtc);
    let password = web_password(acme, "166").await.unwrap();
    assert_web_shape(&password);
    assert_ne!(password, sip);
    let read = service::get_extension(state, acme, "166").await.unwrap();
    assert!(read.webrtc);
}

#[tokio::test]
async fn disable_removes_field() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "166").await;
    set_web(state, acme, "166", true).await.unwrap();
    assert!(raw(acme, "166").await.contains_key("webrtc"));
    let info = set_web(state, acme, "166", false).await.unwrap();
    assert!(!info.webrtc);
    assert!(!raw(acme, "166").await.contains_key("webrtc"));
    // Spegnere uno spento non fa nulla.
    set_web(state, acme, "166", false).await.unwrap();
    assert!(!raw(acme, "166").await.contains_key("webrtc"));
}

#[tokio::test]
async fn enable_twice_keeps_password() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "166").await;
    set_web(state, acme, "166", true).await.unwrap();
    let first = web_password(acme, "166").await.unwrap();
    set_web(state, acme, "166", true).await.unwrap();
    assert_eq!(web_password(acme, "166").await.unwrap(), first);
    // Dalla v1 lo stesso.
    let (_, admin) = cfx.admin().await;
    let reply = send(
        &cfx.router(),
        "PATCH",
        "/api/v1/extensions/166",
        &admin,
        Some(json!({"webrtc": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["webrtc"], true);
    assert_eq!(web_password(acme, "166").await.unwrap(), first);
}

#[tokio::test]
async fn refused_for_desk_and_letters() {
    // Le postazioni passano da AstDB: quello finto della v1.
    let (cfx, _astdb) = fixture_with_astdb().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    // Numero con lettere.
    create(state, acme, "2a").await;
    assert_refused(set_web(state, acme, "2a", true).await);
    assert!(!raw(acme, "2a").await.contains_key("webrtc"));
    // Postazione condivisa.
    create(state, acme, "170").await;
    service::patch(
        state,
        acme,
        "170",
        ExtensionPatch {
            hot_desk: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_refused(set_web(state, acme, "170", true).await);
    assert!(!raw(acme, "170").await.contains_key("webrtc"));
    // Insieme: postazione e browser nello stesso `patch`.
    create(state, acme, "171").await;
    assert_refused(
        service::patch(
            state,
            acme,
            "171",
            ExtensionPatch {
                hot_desk: Some(true),
                webrtc: Some(true),
                ..Default::default()
            },
        )
        .await,
    );
    let doc = raw(acme, "171").await;
    assert!(!doc.contains_key("webrtc"));
    assert!(!doc.get_bool("hot_desk").unwrap_or(false));

    // Postazione su un interno acceso: 422 su `webrtc`, nulla scritto.
    create(state, acme, "166").await;
    set_web(state, acme, "166", true).await.unwrap();
    let password = web_password(acme, "166").await.unwrap();
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &admin,
        Some(json!({"hot_desk": true})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("webrtc"));
    assert_eq!(reply.body["error"]["message"], WEBRTC_NOT_ALLOWED);
    let info = service::get_extension(state, acme, "166").await.unwrap();
    assert!(!info.hot_desk);
    assert_eq!(web_password(acme, "166").await.unwrap(), password);
    // Dalle opzioni del pannello lo stesso controllo.
    assert_refused(
        service::patch(
            state,
            acme,
            "166",
            ExtensionPatch {
                hot_desk: Some(true),
                ..Default::default()
            },
        )
        .await,
    );
    // Spento nello stesso `patch`: la postazione passa (stato risultante).
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &admin,
        Some(json!({"hot_desk": true, "webrtc": false})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["hot_desk"], true);
    assert_eq!(reply.body["webrtc"], false);
    assert_eq!(web_password(acme, "166").await, None);

    // Creazione v1 di un interno con lettere e il browser: niente interno.
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "2b", "display_name": "Lettere", "webrtc": true})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("webrtc"));
    assert_eq!(reply.body["error"]["message"], WEBRTC_NOT_ALLOWED);
    assert!(find_extension(&acme.db, "2b").await.unwrap().is_none());
    // Con un numero di sole cifre l'interno nasce acceso.
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "167", "display_name": "Browser", "webrtc": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["webrtc"], true);
    assert_web_shape(&web_password(acme, "167").await.unwrap());
}

#[tokio::test]
async fn panel_save_switch() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "166").await;
    let (_, admin) = cfx.admin().await;
    let form = |hot_desk: &str, webrtc: &str| {
        format!(
            "tenant=acme&number=166&display_name=Browser&outbound_caller_id=&class_of_service=\
             &max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk={hot_desk}\
             &webrtc={webrtc}"
        )
    };
    let (status, body) = panel(
        &cfx,
        cookie(&admin),
        "extension_save",
        &form("false", "true"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let password = web_password(acme, "166").await.unwrap();
    assert_web_shape(&password);
    let (status, body) = panel(
        &cfx,
        cookie(&admin),
        "extension_get",
        "tenant=acme&number=166",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let view: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(view["webrtc"], true);
    // Senza il campo (interruttore disattivato) resta com'è.
    let without = form("false", "true").replace("&webrtc=true", "");
    let (status, body) = panel(&cfx, cookie(&admin), "extension_save", &without).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(web_password(acme, "166").await.unwrap(), password);
    // Postazione con il browser acceso: 422 sul campo con il testo della spec.
    let (status, body) = panel(
        &cfx,
        cookie(&admin),
        "extension_save",
        &form("true", "true"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let error: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["field"], "webrtc");
    assert_eq!(error["message"], WEBRTC_NOT_ALLOWED);
    assert_eq!(
        yggdrasil_ui::server::INVALID_WEBRTC,
        WEBRTC_NOT_ALLOWED,
        "un solo testo"
    );
    assert!(
        !service::get_extension(state, acme, "166")
            .await
            .unwrap()
            .hot_desk
    );
    // Spento e postazione insieme: passa.
    let (status, body) = panel(
        &cfx,
        cookie(&admin),
        "extension_save",
        &form("true", "false"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(web_password(acme, "166").await, None);
    assert!(
        service::get_extension(state, acme, "166")
            .await
            .unwrap()
            .hot_desk
    );
}

#[tokio::test]
async fn rotates_on_link_unlink_purge() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    let (admin_id, _) = cfx.admin().await;
    create(state, acme, "166").await;
    set_web(state, acme, "166", true).await.unwrap();
    let mut last = web_password(acme, "166").await.unwrap();
    let mut changed = |now: String, what: &str| {
        assert_web_shape(&now);
        assert_ne!(now, last, "{what}: password invariata");
        last = now;
    };

    let mario = add_user(&cfx.fx, "mario", &[]).await;
    service::set_user_link(state, acme, &admin_id, "166", Some(&mario))
        .await
        .unwrap();
    changed(web_password(acme, "166").await.unwrap(), "legame");
    // Lo stesso legame: invariata.
    let before = web_password(acme, "166").await.unwrap();
    service::set_user_link(state, acme, &admin_id, "166", Some(&mario))
        .await
        .unwrap();
    assert_eq!(web_password(acme, "166").await.unwrap(), before);
    service::set_user_link(state, acme, &admin_id, "166", None)
        .await
        .unwrap();
    changed(web_password(acme, "166").await.unwrap(), "scollegamento");

    // Cancellazione dell'utente legato.
    let luigi = add_user(&cfx.fx, "luigi", &[]).await;
    service::set_user_link(state, acme, &admin_id, "166", Some(&luigi))
        .await
        .unwrap();
    changed(web_password(acme, "166").await.unwrap(), "secondo legame");
    let admin = actor(&cfx.fx, &admin_id).await;
    yggdrasil_server::services::users::delete_user(state, acme, &admin, &luigi)
        .await
        .unwrap();
    changed(
        web_password(acme, "166").await.unwrap(),
        "utente cancellato",
    );
    assert!(!raw(acme, "166").await.contains_key("user_id"));

    // Pulizia di sistema: un utente sparito senza passare dal servizio.
    let anna = add_user(&cfx.fx, "anna", &[]).await;
    service::set_user_link(state, acme, &admin_id, "166", Some(&anna))
        .await
        .unwrap();
    changed(web_password(acme, "166").await.unwrap(), "terzo legame");
    acme.db
        .collection::<Document>("users")
        .delete_one(doc! { "_id": &anna })
        .await
        .unwrap();
    let mut rx = state.services.events().credential_notices();
    assert!(yggdrasil_server::services::personal_contacts::purge_orphans_all(state).await >= 1);
    changed(web_password(acme, "166").await.unwrap(), "pulizia");
    assert!(drain(&mut rx).iter().any(|slug| slug == "acme"));

    // Un interno spento resta spento ai cambi di legame.
    create(state, acme, "168").await;
    let rosa = add_user(&cfx.fx, "rosa", &[]).await;
    service::set_user_link(state, acme, &admin_id, "168", Some(&rosa))
        .await
        .unwrap();
    service::set_user_link(state, acme, &admin_id, "168", None)
        .await
        .unwrap();
    assert!(!raw(acme, "168").await.contains_key("webrtc"));
}

#[tokio::test]
async fn regenerate_rotates_both() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    let sip = create(state, acme, "166").await;
    set_web(state, acme, "166", true).await.unwrap();
    let web = web_password(acme, "166").await.unwrap();
    let created = service::regenerate_sip_password(state, acme, "166")
        .await
        .unwrap();
    assert_ne!(created.sip_password, sip);
    let now = web_password(acme, "166").await.unwrap();
    assert_web_shape(&now);
    assert_ne!(now, web);
    // Spento: resta spento.
    create(state, acme, "168").await;
    service::regenerate_sip_password(state, acme, "168")
        .await
        .unwrap();
    assert!(!raw(acme, "168").await.contains_key("webrtc"));
}

#[tokio::test]
async fn notice_on_changes() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    let (admin_id, _) = cfx.admin().await;
    create(state, acme, "166").await;
    let mario = add_user(&cfx.fx, "mario", &[]).await;
    let mut rx = state.services.events().credential_notices();
    let once = |what: &str, rx: &mut Receiver<String>| {
        assert_eq!(drain(rx), ["acme"], "{what}");
    };

    set_web(state, acme, "166", true).await.unwrap();
    once("accensione", &mut rx);
    set_web(state, acme, "166", true).await.unwrap();
    assert!(drain(&mut rx).is_empty(), "accensione ripetuta");
    service::set_user_link(state, acme, &admin_id, "166", Some(&mario))
        .await
        .unwrap();
    once("legame", &mut rx);
    service::set_user_link(state, acme, &admin_id, "166", None)
        .await
        .unwrap();
    once("scollegamento", &mut rx);
    // Postazione su un interno acceso: 422 e nessun avviso (Ruling P6).
    assert_refused(
        service::patch(
            state,
            acme,
            "166",
            ExtensionPatch {
                hot_desk: Some(true),
                ..Default::default()
            },
        )
        .await,
    );
    assert!(drain(&mut rx).is_empty(), "postazione rifiutata");
    set_web(state, acme, "166", false).await.unwrap();
    once("spegnimento", &mut rx);
}

#[tokio::test]
async fn password_never_exposed() {
    let logs = capture_logs();
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    create(state, acme, "166").await;

    let mut replies = Vec::new();
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &admin,
        Some(json!({"webrtc": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    replies.push(reply.body.to_string());
    let mut passwords = vec![web_password(acme, "166").await.unwrap()];
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "167", "display_name": "Browser", "webrtc": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    replies.push(reply.body.to_string());
    passwords.push(web_password(acme, "167").await.unwrap());
    for uri in [
        "/api/v1/extensions",
        "/api/v1/extensions/166",
        "/api/v1/extensions/167",
    ] {
        let reply = send(&router, "GET", uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        replies.push(reply.body.to_string());
    }
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions/166/sip-password",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    replies.push(reply.body.to_string());
    passwords.push(web_password(acme, "166").await.unwrap());
    for number in ["166", "167"] {
        let (status, body) = panel(
            &cfx,
            cookie(&admin),
            "extension_get",
            &format!("tenant=acme&number={number}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        replies.push(body);
        let (status, body) = panel(&cfx, cookie(&admin), "extensions_list", "tenant=acme").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        replies.push(body);
    }
    for entry in cfx.audit_all().await {
        replies.push(format!("{} {} {}", entry.action, entry.user, entry.subject));
    }
    assert!(
        cfx.audit("extension.update")
            .await
            .iter()
            .any(|entry| entry.subject == "166 webrtc true"),
        "{:?}",
        cfx.audit_all().await
    );
    for number in ["166", "167"] {
        let extension = find_extension(&acme.db, number).await.unwrap().unwrap();
        replies.push(format!("{extension:?}"));
        let info = service::get_extension(state, acme, number).await.unwrap();
        replies.push(format!("{info:?}"));
    }
    replies.push(logs.text());
    for password in &passwords {
        assert_web_shape(password);
        for reply in &replies {
            assert!(!reply.contains(password.as_str()), "password in: {reply}");
        }
    }
}
