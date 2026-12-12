//! Classi di servizio e orari nella v1 (Fase 4, pezzo 7a, spec §12-§13): servizio e rotte, Task 5 del
//! piano. Fixture comune: `crate::config_v1`. Rotte in uscita, trunk e interni delle prove si
//! creano col dominio (Ruling P10).

use crate::config_v1::{
    Auth, ConfigFx, ReloadCounter, Reply, config_fixture, reload_notified, send, send_raw,
};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::services::classes::{self as classes, ClassPatch};
use yggdrasil_server::services::schedules::{self as schedules, SchedulePatch};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, OutboundConditions, OutboundRule, TrunkGroup,
};
use yggdrasil_telephony::schedule::{ScheduleRule, TimeRange, WeekdaySpec, create_schedule};

// --- Aiuti ---

/// Trunk `prov` e le rotte in uscita `names`.
async fn outbound_routes(cfx: &ConfigFx, names: &[&str]) {
    let db = &cfx.acme().db;
    yggdrasil_telephony::trunk::create_trunk(db, "prov", "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    for (index, name) in names.iter().enumerate() {
        let priority = 10 + u32::try_from(index).unwrap();
        yggdrasil_telephony::route::create_outbound_route(
            db,
            name,
            priority,
            &format!("_{priority}X."),
            0,
            "",
            &TrunkGroup::single("prov"),
            None,
        )
        .await
        .unwrap();
    }
}

async fn class(cfx: &ConfigFx, name: &str, description: Option<&str>, routes: &[&str]) {
    let routes: Vec<String> = routes.iter().map(|r| r.to_string()).collect();
    yggdrasil_telephony::class_of_service::create_class_of_service(
        &cfx.acme().db,
        name,
        description,
        &routes,
    )
    .await
    .unwrap();
}

/// Regola «lunedì-venerdì `start`-`end`».
fn weekdays(start: &str, end: &str) -> ScheduleRule {
    ScheduleRule {
        weekdays: ["mon", "tue", "wed", "thu", "fri"]
            .iter()
            .map(|day| serde_json::from_value::<WeekdaySpec>(json!({"day": day})).unwrap())
            .collect(),
        times: vec![TimeRange {
            start: start.to_string(),
            end: end.to_string(),
        }],
        ..ScheduleRule::default()
    }
}

fn reference(name: &str) -> ScheduleRule {
    ScheduleRule {
        schedule_ref: Some(name.to_string()),
        ..ScheduleRule::default()
    }
}

async fn schedule(cfx: &ConfigFx, name: &str, description: Option<&str>, rules: &[ScheduleRule]) {
    create_schedule(&cfx.acme().db, name, description, rules)
        .await
        .unwrap();
}

fn office_json() -> Value {
    json!({
        "name": "Ufficio",
        "description": "Orario d'ufficio",
        "rules": [{
            "weekdays": [{"day": "mon"}, {"day": "tue"}, {"day": "wed"}, {"day": "thu"}, {"day": "fri"}],
            "times": [{"start": "09:00", "end": "13:00"}, {"start": "14:00", "end": "18:00"}],
        }],
    })
}

fn names(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_string())
        .collect()
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

/// Matrice dei permessi di una famiglia: senza credenziale 401, senza
/// `Routes` 403, con `Routes: Elenco` 403 sulle scritture e 200 sulle
/// letture.
async fn check_matrix(cfx: &ConfigFx, router: &Router, matrix: &[(&str, &str, bool)]) {
    let reader = cfx.app("lettore", &[(Module::Routes, Level::Elenco)]).await;
    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    for (method, uri, list_level) in matrix {
        let reply = send(router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let reply = send(router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        let reply = send(router, method, uri, &reader.auth, None).await;
        if *list_level {
            assert_eq!(
                reply.status,
                StatusCode::OK,
                "{method} {uri}: {}",
                reply.body
            );
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        }
    }
}

// --- Classi di servizio ---

/// Le 5 rotte delle classi: metodo, percorso concreto e se basta `Elenco`.
const CLASS_MATRIX: &[(&str, &str, bool)] = &[
    ("GET", "/api/v1/classes-of-service", true),
    ("POST", "/api/v1/classes-of-service", false),
    ("GET", "/api/v1/classes-of-service/base", true),
    ("PATCH", "/api/v1/classes-of-service/base", false),
    ("DELETE", "/api/v1/classes-of-service/base", false),
];

async fn class_round(router: &Router, auth: &Auth, name: &str) {
    let r = send(router, "GET", "/api/v1/classes-of-service", auth, None).await;
    expect(&r, StatusCode::OK, "elenco");
    let r = send(
        router,
        "POST",
        "/api/v1/classes-of-service",
        auth,
        Some(json!({"name": name})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    let base = format!("/api/v1/classes-of-service/{name}");
    let r = send(router, "GET", &base, auth, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    let r = send(
        router,
        "PATCH",
        &base,
        auth,
        Some(json!({"allowed_routes": ["uscita"]})),
    )
    .await;
    expect(&r, StatusCode::OK, "modifica");
    let r = send(router, "DELETE", &base, auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
}

#[tokio::test]
async fn classes_permissions_matrix() {
    let cfx = config_fixture().await;
    outbound_routes(&cfx, &["uscita"]).await;
    class(&cfx, "base", None, &[]).await;
    let router = cfx.router();
    assert_eq!(CLASS_MATRIX.len(), 5);
    check_matrix(&cfx, &router, CLASS_MATRIX).await;

    let (_, admin) = cfx.admin().await;
    class_round(&router, &admin, "prima").await;
    let writer = cfx
        .app("scrittore", &[(Module::Routes, Level::Scrittura)])
        .await;
    class_round(&router, &writer.auth, "seconda").await;
}

#[tokio::test]
async fn classes_allowed_routes_is_a_list() {
    let cfx = config_fixture().await;
    outbound_routes(&cfx, &["nazionali", "mobili"]).await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "POST",
        "/api/v1/classes-of-service",
        &admin,
        Some(json!({"name": "base", "description": "Base", "allowed_routes": ["nazionali", "mobili"]})),
    )
    .await;
    expect(&reply, StatusCode::CREATED, "creazione");
    assert_eq!(
        reply.body,
        json!({"name": "base", "description": "Base", "allowed_routes": ["nazionali", "mobili"]})
    );
    let reply = send(
        &router,
        "GET",
        "/api/v1/classes-of-service/base",
        &admin,
        None,
    )
    .await;
    expect(&reply, StatusCode::OK, "dettaglio");
    assert_eq!(reply.body["allowed_routes"], json!(["nazionali", "mobili"]));
    // Senza `allowed_routes` la classe nasce vuota.
    let reply = send(
        &router,
        "POST",
        "/api/v1/classes-of-service",
        &admin,
        Some(json!({"name": "vuota"})),
    )
    .await;
    expect(&reply, StatusCode::CREATED, "creazione vuota");
    assert_eq!(reply.body["allowed_routes"], json!([]));
    assert_eq!(reply.body["description"], Value::Null);
    // La stringa separata da virgole di oggi non è più accettata.
    let reply = send(
        &router,
        "POST",
        "/api/v1/classes-of-service",
        &admin,
        Some(json!({"name": "virgole", "allowed_routes": "nazionali,mobili"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    // Nome già usato.
    let reply = send(
        &router,
        "POST",
        "/api/v1/classes-of-service",
        &admin,
        Some(json!({"name": "base"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("name"));
}

#[tokio::test]
async fn classes_unknown_route_422() {
    let cfx = config_fixture().await;
    outbound_routes(&cfx, &["uscita"]).await;
    class(&cfx, "base", Some("Base"), &["uscita"]).await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "POST",
        "/api/v1/classes-of-service",
        &admin,
        Some(json!({"name": "altra", "allowed_routes": ["manca"]})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("allowed_routes"));

    // Descrizione buona e rotta inesistente: nulla cambia, nessun reload.
    let _ = reload_notified(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/classes-of-service/base",
        &admin,
        Some(json!({"description": "Nuova", "allowed_routes": ["uscita", "manca"]})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("allowed_routes"));
    assert!(!reload_notified(cfx.state()).await);
    let info = classes::get(cfx.state(), cfx.acme(), "base").await.unwrap();
    assert_eq!(info.description.as_deref(), Some("Base"));
    assert_eq!(info.allowed_routes, ["uscita"]);
    assert!(cfx.audit("class_of_service.update").await.is_empty());

    // Lo stesso dal servizio.
    let error = classes::patch(
        cfx.state(),
        cfx.acme(),
        "base",
        ClassPatch {
            description: Some(Some("Nuova".to_string())),
            allowed_routes: Some(vec!["manca".to_string()]),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            yggdrasil_server::services::ServiceError::ReferenceMissing {
                field: "allowed_routes",
                ..
            }
        ),
        "{error:?}"
    );
    let info = classes::get(cfx.state(), cfx.acme(), "base").await.unwrap();
    assert_eq!(info.description.as_deref(), Some("Base"));

    // Classe inesistente: 404 anche con rotte sbagliate.
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/classes-of-service/nessuna",
        &admin,
        Some(json!({"allowed_routes": ["manca"]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
}

#[tokio::test]
async fn classes_patch_absent_keeps_null_clears() {
    let cfx = config_fixture().await;
    outbound_routes(&cfx, &["uscita", "altra"]).await;
    class(&cfx, "base", Some("Base"), &["uscita"]).await;
    let info = classes::patch(
        cfx.state(),
        cfx.acme(),
        "base",
        ClassPatch {
            allowed_routes: Some(vec!["altra".to_string()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(info.description.as_deref(), Some("Base"));
    assert_eq!(info.allowed_routes, ["altra"]);

    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/classes-of-service/base",
        &admin,
        Some(json!({"description": null})),
    )
    .await;
    expect(&reply, StatusCode::OK, "description null");
    assert_eq!(
        reply.body,
        json!({"name": "base", "description": null, "allowed_routes": ["altra"]})
    );
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/classes-of-service/base",
        &admin,
        Some(json!({"description": "Di nuovo"})),
    )
    .await;
    expect(&reply, StatusCode::OK, "description");
    assert_eq!(reply.body["allowed_routes"], json!(["altra"]));
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/classes-of-service/base",
        &admin,
        Some(json!({"allowed_routes": []})),
    )
    .await;
    expect(&reply, StatusCode::OK, "rotte vuote");
    assert_eq!(reply.body["description"], "Di nuovo");
    assert_eq!(reply.body["allowed_routes"], json!([]));

    // `{}` e campo sconosciuto: 422.
    for body in [json!({}), json!({"name": "altro"})] {
        let reply = send(
            &router,
            "PATCH",
            "/api/v1/classes-of-service/base",
            &admin,
            Some(body.clone()),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.code(), "validation", "{body}");
    }
}

#[tokio::test]
async fn classes_in_use_409_with_users() {
    let cfx = config_fixture().await;
    class(&cfx, "base", None, &[]).await;
    let db = &cfx.acme().db;
    yggdrasil_telephony::extension::create_extension(db, "201", "Anna", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::extension::set_extension_options(db, "201", Some("base"), 1, None, false)
        .await
        .unwrap();
    let (_, admin) = cfx.admin().await;
    let reply = send(
        &cfx.router(),
        "DELETE",
        "/api/v1/classes-of-service/base",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), ["201"]);
    assert!(reply.body.get("in_use_by").is_none());
    assert!(classes::get(cfx.state(), cfx.acme(), "base").await.is_ok());
}

#[tokio::test]
async fn classes_delete_204() {
    let cfx = config_fixture().await;
    class(&cfx, "base", None, &[]).await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/classes-of-service/base",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert_eq!(reply.body, Value::Null);
    let reply = send(
        &router,
        "GET",
        "/api/v1/classes-of-service/base",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/classes-of-service/base",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
}

// --- Orari ---

/// Le 7 rotte degli orari: metodo, percorso concreto e se basta `Elenco`.
const SCHEDULE_MATRIX: &[(&str, &str, bool)] = &[
    ("GET", "/api/v1/schedules", true),
    ("POST", "/api/v1/schedules", false),
    ("POST", "/api/v1/schedules/italian-holidays", false),
    ("GET", "/api/v1/schedules/Ufficio", true),
    ("GET", "/api/v1/schedules/Ufficio/preview", true),
    ("PATCH", "/api/v1/schedules/Ufficio", false),
    ("DELETE", "/api/v1/schedules/Ufficio", false),
];

async fn schedule_round(router: &Router, auth: &Auth, name: &str, holidays: &str) {
    let r = send(router, "GET", "/api/v1/schedules", auth, None).await;
    expect(&r, StatusCode::OK, "elenco");
    let r = send(
        router,
        "POST",
        "/api/v1/schedules",
        auth,
        Some(json!({"name": name, "rules": []})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    let r = send(
        router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        auth,
        Some(json!({"name": holidays})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "festività");
    let base = format!("/api/v1/schedules/{name}");
    let r = send(router, "GET", &base, auth, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    let r = send(router, "GET", &format!("{base}/preview"), auth, None).await;
    expect(&r, StatusCode::OK, "anteprima");
    let r = send(
        router,
        "PATCH",
        &base,
        auth,
        Some(json!({"description": "Cambiato"})),
    )
    .await;
    expect(&r, StatusCode::OK, "modifica");
    let r = send(router, "DELETE", &base, auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
}

#[tokio::test]
async fn schedules_permissions_matrix() {
    let cfx = config_fixture().await;
    schedule(&cfx, "Ufficio", None, &[weekdays("09:00", "18:00")]).await;
    let router = cfx.router();
    assert_eq!(SCHEDULE_MATRIX.len(), 7);
    check_matrix(&cfx, &router, SCHEDULE_MATRIX).await;

    let (_, admin) = cfx.admin().await;
    schedule_round(&router, &admin, "Primo", "FestePrime").await;
    let writer = cfx
        .app("scrittore", &[(Module::Routes, Level::Scrittura)])
        .await;
    schedule_round(&router, &writer.auth, "Secondo", "FesteSeconde").await;
}

#[tokio::test]
async fn schedules_create_and_italian_holidays_201() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules",
        &admin,
        Some(office_json()),
    )
    .await;
    expect(&reply, StatusCode::CREATED, "creazione");
    assert_eq!(reply.body["name"], "Ufficio");
    assert_eq!(reply.body["description"], "Orario d'ufficio");
    assert_eq!(reply.body["rules"][0]["times"][1]["end"], "18:00");
    assert!(reply.body.get("created_at").is_none());
    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules",
        &admin,
        Some(office_json()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("name"));

    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        &admin,
        Some(json!({"name": "Festivita"})),
    )
    .await;
    expect(&reply, StatusCode::CREATED, "festività");
    assert_eq!(reply.body["name"], "Festivita");
    assert_eq!(reply.body["description"], "Festività nazionali italiane");
    let rules = reply.body["rules"].as_array().unwrap();
    assert_eq!(
        rules.len(),
        yggdrasil_telephony::schedule::italian_holidays().len()
    );
    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        &admin,
        Some(json!({"name": "Festivita"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        &admin,
        Some(json!({})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules",
        &admin,
        Some(json!({"name": "non valido!", "rules": []})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("name"));
}

#[tokio::test]
async fn schedules_patch_rules_replace() {
    let cfx = config_fixture().await;
    schedule(
        &cfx,
        "Ufficio",
        Some("Orario"),
        &[weekdays("09:00", "13:00"), weekdays("14:00", "18:00")],
    )
    .await;
    // Dal servizio: le regole si sostituiscono intere, la descrizione resta.
    let info = schedules::patch(
        cfx.state(),
        cfx.acme(),
        "Ufficio",
        SchedulePatch {
            rules: Some(vec![weekdays("08:00", "12:00")]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(info.description.as_deref(), Some("Orario"));
    assert_eq!(info.rules, [weekdays("08:00", "12:00")]);

    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Ufficio",
        &admin,
        Some(json!({"rules": [{"times": [{"start": "10:00", "end": "11:00"}]}]})),
    )
    .await;
    expect(&reply, StatusCode::OK, "regole");
    assert_eq!(reply.body["description"], "Orario");
    let rules = reply.body["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(
        rules[0]["times"],
        json!([{"start": "10:00", "end": "11:00"}])
    );
    assert_eq!(rules[0]["weekdays"], json!([]));

    let reply = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Ufficio",
        &admin,
        Some(json!({"description": null})),
    )
    .await;
    expect(&reply, StatusCode::OK, "description null");
    assert_eq!(reply.body["description"], Value::Null);
    assert_eq!(reply.body["rules"].as_array().unwrap().len(), 1);

    // Regole non valide: 422 su `rules`, nulla cambia.
    let _ = reload_notified(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Ufficio",
        &admin,
        Some(json!({"description": "Nuova", "rules": [{"times": [{"start": "25:00", "end": "26:00"}]}]})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("rules"));
    assert!(!reload_notified(cfx.state()).await);
    let info = schedules::get(cfx.state(), cfx.acme(), "Ufficio")
        .await
        .unwrap();
    assert_eq!(info.description, None);
    for body in [json!({}), json!({"name": "Altro"})] {
        let reply = send(
            &router,
            "PATCH",
            "/api/v1/schedules/Ufficio",
            &admin,
            Some(body.clone()),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.code(), "validation", "{body}");
    }
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Manca",
        &admin,
        Some(json!({"description": "x"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
}

#[tokio::test]
async fn schedules_circular_reference_422() {
    let cfx = config_fixture().await;
    schedule(&cfx, "Base", Some("Base"), &[weekdays("09:00", "18:00")]).await;
    schedule(&cfx, "Ufficio", None, &[reference("Base")]).await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let _ = reload_notified(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Base",
        &admin,
        Some(json!({"description": "Nuova", "rules": [{"schedule_ref": "Ufficio"}]})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("rules"));
    assert!(!reload_notified(cfx.state()).await);
    let info = schedules::get(cfx.state(), cfx.acme(), "Base")
        .await
        .unwrap();
    assert_eq!(info.description.as_deref(), Some("Base"));
    assert_eq!(info.rules, [weekdays("09:00", "18:00")]);
    assert!(cfx.audit("schedule.update").await.is_empty());

    // Orario richiamato inesistente, in creazione.
    let reply = send(
        &router,
        "POST",
        "/api/v1/schedules",
        &admin,
        Some(json!({"name": "Sera", "rules": [{"schedule_ref": "Manca"}]})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("rules"));
}

#[tokio::test]
async fn schedules_in_use_409_with_users() {
    let cfx = config_fixture().await;
    schedule(&cfx, "Festivita", None, &[ScheduleRule::default()]).await;
    schedule(&cfx, "Ufficio", None, &[reference("Festivita")]).await;
    let db = &cfx.acme().db;
    yggdrasil_telephony::trunk::create_trunk(db, "prov", "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::extension::create_extension(db, "201", "Anna", "acme")
        .await
        .unwrap();
    let destination = Destination {
        kind: DestinationKind::Extension,
        number: "201".to_string(),
        priority: None,
        greeting: None,
    };
    yggdrasil_telephony::route::create_inbound_route(db, "entrata", "prov", "any", &destination)
        .await
        .unwrap();
    yggdrasil_telephony::route::set_inbound_rules(
        db,
        "entrata",
        &[InboundRule {
            schedule: "Ufficio".to_string(),
            destination: destination.clone(),
        }],
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        db,
        "uscita",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::set_outbound_rules(
        db,
        "uscita",
        &[OutboundRule {
            conditions: OutboundConditions {
                schedule: Some("Ufficio".to_string()),
                ..OutboundConditions::default()
            },
            group: TrunkGroup::single("prov"),
        }],
    )
    .await
    .unwrap();
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(&router, "DELETE", "/api/v1/schedules/Ufficio", &admin, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), ["entrata", "uscita"]);
    assert!(reply.body.get("in_use_by").is_none());
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/schedules/Festivita",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.users(), ["Ufficio"]);
    assert_eq!(
        schedules::list(cfx.state(), cfx.acme())
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn schedules_preview_defaults_and_bounds() {
    let cfx = config_fixture().await;
    schedule(&cfx, "Ufficio", None, &[weekdays("09:00", "18:00")]).await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let get = |uri: &'static str| {
        let router = router.clone();
        let admin = admin.clone();
        async move { send(&router, "GET", uri, &admin, None).await }
    };

    // Predefinito: 7 giorni da oggi nel fuso del tenant.
    let settings = yggdrasil_telephony::settings::get_settings(&cfx.acme().db)
        .await
        .unwrap();
    let today = jiff::Zoned::now()
        .with_time_zone(jiff::tz::TimeZone::get(&settings.timezone).unwrap())
        .date();
    let reply = get("/api/v1/schedules/Ufficio/preview").await;
    expect(&reply, StatusCode::OK, "predefinito");
    let days = reply.body["days"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    assert_eq!(days[0]["date"], today.to_string());

    for uri in [
        "/api/v1/schedules/Ufficio/preview?days=0",
        "/api/v1/schedules/Ufficio/preview?days=367",
        "/api/v1/schedules/Ufficio/preview?days=molti",
    ] {
        let reply = get(uri).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{uri}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{uri}");
        assert_eq!(reply.field(), Some("days"), "{uri}");
    }
    let reply = get("/api/v1/schedules/Ufficio/preview?from=2026-13-01").await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("from"));

    // Gli estremi: 1 e 366 giorni.
    let reply = get("/api/v1/schedules/Ufficio/preview?from=2026-11-02&days=1").await;
    expect(&reply, StatusCode::OK, "un giorno");
    assert_eq!(reply.body["days"].as_array().unwrap().len(), 1);
    let reply = get("/api/v1/schedules/Ufficio/preview?from=2026-01-01&days=366").await;
    expect(&reply, StatusCode::OK, "366 giorni");
    let days = reply.body["days"].as_array().unwrap();
    assert_eq!(days.len(), 366);
    assert_eq!(days[365]["date"], "2027-01-01");

    let reply = get("/api/v1/schedules/Manca/preview").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
}

#[tokio::test]
async fn schedules_preview_shape() {
    let cfx = config_fixture().await;
    schedule(
        &cfx,
        "Ufficio",
        None,
        &[weekdays("09:00", "13:00"), weekdays("14:00", "18:00")],
    )
    .await;
    let (_, admin) = cfx.admin().await;
    // Lunedì 2 e martedì 3 novembre 2026 lavorativi, sabato 7 e domenica 8
    // senza fasce.
    let reply = send(
        &cfx.router(),
        "GET",
        "/api/v1/schedules/Ufficio/preview?from=2026-11-02&days=7",
        &admin,
        None,
    )
    .await;
    expect(&reply, StatusCode::OK, "anteprima");
    let two = json!([{"start": "09:00", "end": "13:00"}, {"start": "14:00", "end": "18:00"}]);
    let expected: Vec<Value> = (2..=8)
        .map(|day| {
            let times = if day <= 6 { two.clone() } else { json!([]) };
            json!({"date": format!("2026-11-{day:02}"), "times": times})
        })
        .collect();
    assert_eq!(reply.body, json!({"days": expected}));
}

// --- Comuni ---

#[tokio::test]
async fn list_filters_and_cursor() {
    let cfx = config_fixture().await;
    for name in ["gamma", "alfa", "beta"] {
        class(&cfx, name, None, &[]).await;
    }
    for name in ["Sera", "Mattina", "Notte"] {
        schedule(&cfx, name, None, &[]).await;
    }
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    for (base, all, needle, found) in [
        (
            "/api/v1/classes-of-service",
            ["alfa", "beta", "gamma"],
            "ET",
            vec!["beta"],
        ),
        (
            "/api/v1/schedules",
            ["Mattina", "Notte", "Sera"],
            "t",
            vec!["Mattina", "Notte"],
        ),
    ] {
        let reply = send(&router, "GET", base, &admin, None).await;
        expect(&reply, StatusCode::OK, base);
        assert_eq!(names(&reply), all);
        assert_eq!(reply.body["next_cursor"], Value::Null);
        let reply = send(&router, "GET", &format!("{base}?q={needle}"), &admin, None).await;
        assert_eq!(names(&reply), found, "{base}");
        let reply = send(&router, "GET", &format!("{base}?limit=0"), &admin, None).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{base}");
        let reply = send(&router, "GET", &format!("{base}?cursor=%%%"), &admin, None).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{base}");

        let mut seen = Vec::new();
        let mut uri = format!("{base}?limit=2");
        loop {
            let reply = send(&router, "GET", &uri, &admin, None).await;
            expect(&reply, StatusCode::OK, &uri);
            seen.extend(names(&reply));
            match reply.body["next_cursor"].as_str() {
                Some(cursor) => uri = format!("{base}?limit=2&cursor={cursor}"),
                None => break,
            }
        }
        assert_eq!(seen, all, "{base}");
    }
}

#[tokio::test]
async fn patch_one_reload() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    outbound_routes(&cfx, &["uscita"]).await;
    class(&cfx, "base", None, &[]).await;
    schedule(&cfx, "Ufficio", None, &[]).await;

    let counter = ReloadCounter::start(state).await;
    let info = classes::patch(
        state,
        acme,
        "base",
        ClassPatch {
            description: Some(Some("Base".to_string())),
            allowed_routes: Some(vec!["uscita".to_string()]),
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(info.description.as_deref(), Some("Base"));
    assert_eq!(info.allowed_routes, ["uscita"]);
    // Un solo ascoltatore alla volta: la notifica sveglia un compito solo.
    drop(counter);

    let counter = ReloadCounter::start(state).await;
    let info = schedules::patch(
        state,
        acme,
        "Ufficio",
        SchedulePatch {
            description: Some(Some("Orario".to_string())),
            rules: Some(vec![weekdays("09:00", "18:00")]),
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(info.description.as_deref(), Some("Orario"));
    assert_eq!(info.rules.len(), 1);
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = config_fixture().await;
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("scrittore", &[(Module::Routes, Level::Scrittura)])
        .await;
    let router = cfx.router();
    for (auth, class_name, schedule_name, holidays) in [
        (&admin, "prima", "Primo", "FestePrime"),
        (&app.auth, "seconda", "Secondo", "FesteSeconde"),
    ] {
        let base = format!("/api/v1/classes-of-service/{class_name}");
        let r = send(
            &router,
            "POST",
            "/api/v1/classes-of-service",
            auth,
            Some(json!({"name": class_name})),
        )
        .await;
        expect(&r, StatusCode::CREATED, "classe");
        let r = send(
            &router,
            "PATCH",
            &base,
            auth,
            Some(json!({"description": "x"})),
        )
        .await;
        expect(&r, StatusCode::OK, "classe modificata");
        let r = send(&router, "DELETE", &base, auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "classe cancellata");

        let base = format!("/api/v1/schedules/{schedule_name}");
        let r = send(
            &router,
            "POST",
            "/api/v1/schedules",
            auth,
            Some(json!({"name": schedule_name})),
        )
        .await;
        expect(&r, StatusCode::CREATED, "orario");
        let r = send(&router, "PATCH", &base, auth, Some(json!({"rules": []}))).await;
        expect(&r, StatusCode::OK, "orario modificato");
        let r = send(&router, "DELETE", &base, auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "orario cancellato");
        let r = send(
            &router,
            "POST",
            "/api/v1/schedules/italian-holidays",
            auth,
            Some(json!({"name": holidays})),
        )
        .await;
        expect(&r, StatusCode::CREATED, "festività");
    }
    let pairs = |entries: Vec<yggdrasil_server::services::audit::AuditEntry>| {
        entries
            .into_iter()
            .map(|entry| (entry.user, entry.subject))
            .collect::<Vec<_>>()
    };
    for action in [
        "class_of_service.create",
        "class_of_service.update",
        "class_of_service.delete",
    ] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            [
                (admin_id.clone(), "prima".to_string()),
                (app.actor.clone(), "seconda".to_string())
            ],
            "{action}"
        );
    }
    for action in ["schedule.update", "schedule.delete"] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            [
                (admin_id.clone(), "Primo".to_string()),
                (app.actor.clone(), "Secondo".to_string())
            ],
            "{action}"
        );
    }
    // Le festività italiane sono `schedule.create`.
    assert_eq!(
        pairs(cfx.audit("schedule.create").await),
        [
            (admin_id.clone(), "Primo".to_string()),
            (admin_id.clone(), "FestePrime".to_string()),
            (app.actor.clone(), "Secondo".to_string()),
            (app.actor.clone(), "FesteSeconde".to_string())
        ]
    );
}

// --- Isolamento fra tenant ---

/// Una classe e un orario di `beta` non si vedono né si toccano con le
/// credenziali di `acme`: assenti dagli elenchi, 404 `not_found` su
/// lettura, modifica, cancellazione e anteprima; con `Yggdrasil-Tenant:
/// beta` 403 `tenant_mismatch`, senza nominare `beta`; in `beta` restano
/// com'erano.
#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let beta = &cfx.beta.db;
    yggdrasil_telephony::class_of_service::create_class_of_service(
        beta,
        "solobeta",
        Some("Classe di beta"),
        &[],
    )
    .await
    .unwrap();
    create_schedule(
        beta,
        "Solobeta",
        Some("Orario di beta"),
        &[weekdays("09:00", "18:00")],
    )
    .await
    .unwrap();
    let stored = || async {
        let class = yggdrasil_telephony::class_of_service::find_class_of_service(beta, "solobeta")
            .await
            .unwrap()
            .expect("la classe di beta resta");
        let schedule = yggdrasil_telephony::schedule::find_schedule(beta, "Solobeta")
            .await
            .unwrap()
            .expect("l'orario di beta resta");
        (
            serde_json::to_value(class).unwrap(),
            serde_json::to_value(schedule).unwrap(),
        )
    };
    let before = stored().await;
    for (list, name) in [
        ("/api/v1/classes-of-service", "solobeta"),
        ("/api/v1/schedules", "Solobeta"),
    ] {
        let reply = send(&router, "GET", list, &admin, None).await;
        expect(&reply, StatusCode::OK, list);
        assert!(!names(&reply).contains(&name.to_string()), "{list}");
    }
    let class = "/api/v1/classes-of-service/solobeta";
    let schedule = "/api/v1/schedules/Solobeta";
    let preview = format!("{schedule}/preview");
    let requests = [
        ("GET", class, None),
        (
            "PATCH",
            class,
            Some(json!({"description": "Presa da acme"})),
        ),
        ("DELETE", class, None),
        ("GET", schedule, None),
        ("GET", preview.as_str(), None),
        (
            "PATCH",
            schedule,
            Some(json!({"description": "Preso da acme"})),
        ),
        ("DELETE", schedule, None),
    ];
    for (method, uri, body) in &requests {
        let reply = send(&router, method, uri, &admin, body.clone()).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method} {uri}");
        assert_eq!(reply.code(), "not_found", "{method} {uri}");
    }
    for (method, uri, body) in &requests {
        let reply = send_raw(
            &router,
            method,
            uri,
            &admin,
            &[("Yggdrasil-Tenant", "beta")],
            body.as_ref().map(Value::to_string),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "tenant_mismatch", "{method} {uri}");
        assert!(
            !reply.body.to_string().contains("beta"),
            "{method} {uri}: {}",
            reply.body
        );
    }
    assert_eq!(stored().await, before);
}

#[tokio::test]
async fn openapi_lists_class_and_schedule_routes() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let concrete = CLASS_MATRIX.iter().chain(SCHEDULE_MATRIX);
    for (method, uri, _) in concrete {
        let path = uri
            .replace("/base", "/{name}")
            .replace("/Ufficio", "/{name}");
        let operation = &document["paths"][&path][method.to_lowercase()];
        assert!(operation.is_object(), "{method} {path} assente");
        let responses = operation["responses"].as_object().unwrap();
        for status in ["401", "403", "429"] {
            assert!(
                responses.contains_key(status),
                "{method} {path} senza {status}"
            );
        }
    }
    let schemas = &document["components"]["schemas"];
    for name in [
        "ClassInfo",
        "ScheduleInfo",
        "ScheduleRule",
        "TimeRange",
        "SchedulePreview",
        "NewClassBody",
        "ClassPatchBody",
        "NewScheduleBody",
        "SchedulePatchBody",
        "ItalianHolidaysBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    // Le risorse sono i tipi della v1, senza la data d'archivio.
    for name in ["ClassInfo", "ScheduleInfo"] {
        let properties = &schemas[name]["properties"];
        assert!(properties["name"].is_object(), "{name}");
        assert!(properties.get("created_at").is_none(), "{name}");
    }
    assert_eq!(
        schemas["ClassInfo"]["properties"]["allowed_routes"]["type"],
        "array"
    );
    // Gli schemi d'archivio non entrano nel documento.
    assert!(schemas.get("ClassOfService").is_none());
    assert!(schemas.get("Schedule").is_none());
}
