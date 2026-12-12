//! Parcheggio e conferenze nella v1 (Fase 4, pezzo 7b, spec §11-§12): servizi e rotte, Task 3
//! del piano. Fixture comune: `crate::config_v1`. Interni, chiamate parcheggiate e sessioni
//! delle sale si creano col dominio; i comandi passano dall'applicazione ARI finta di
//! `services_fake`.

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, Reply, config_fixture, send, send_raw};
use crate::services_fake::FakeAri;

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use std::sync::Arc;
use yggdrasil_acl::{Level, Module};
use yggdrasil_ari::{ActiveCall, ActiveCalls};
use yggdrasil_server::AppState;
use yggdrasil_server::call_services::ServicesAri;
use yggdrasil_server::services::conferences::{self as conferences, RoomPatch};
use yggdrasil_server::services::parking::{self as parking, ParkingLotPatch};
use yggdrasil_telephony::conference::{Role as RoomRole, find_room, join_session};
use yggdrasil_telephony::extension::{create_extension, find_extension};
use yggdrasil_telephony::parking::{ParkState, ParkedCall, claim_slot, find_lot};

// --- Aiuti ---

/// Interni `100` e `101` in `db` (destinazioni e chiamanti interni).
async fn extensions(db: &mongodb::Database, slug: &str) {
    for number in ["100", "101"] {
        if find_extension(db, number).await.unwrap().is_none() {
            create_extension(db, number, "Interno", slug).await.unwrap();
        }
    }
}

fn lot_json(name: &str, number: &str, first_slot: u32, slot_count: u32) -> Value {
    json!({
        "name": name,
        "number": number,
        "first_slot": first_slot,
        "slot_count": slot_count,
        "fallback": {"kind": "extension", "number": "100"},
    })
}

fn room_json(number: &str, name: &str) -> Value {
    json!({
        "number": number,
        "name": name,
        "user_pin": "13579",
        "admin_pin": "24680",
        "max_members": 10,
    })
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

/// Lotto `sala` (700, slot 701-705) creato dalla v1.
async fn lot(router: &Router, auth: &Auth) {
    let r = send(
        router,
        "POST",
        "/api/v1/parking-lots",
        auth,
        Some(lot_json("sala", "700", 701, 5)),
    )
    .await;
    expect(&r, StatusCode::CREATED, "lotto");
}

/// Sala `850` con i PIN creata dalla v1.
async fn room(router: &Router, auth: &Auth) {
    let r = send(
        router,
        "POST",
        "/api/v1/conference-rooms",
        auth,
        Some(room_json("850", "Riunione")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "sala");
}

fn parked(lot: &str, slot: u32, caller: &str) -> ParkedCall {
    let now = DateTime::now().timestamp_millis();
    ParkedCall {
        lot: lot.to_string(),
        slot,
        channel: format!("PJSIP/ch-{slot}"),
        state: ParkState::Parked,
        parked_by: Some("101".to_string()),
        caller: caller.to_string(),
        parked_at: DateTime::from_millis(now - 10_000),
        deadline: DateTime::from_millis(now + 60_000),
        bridge: None,
    }
}

fn active(channel: &str, caller: &str) -> ActiveCall {
    ActiveCall {
        channel_id: channel.to_string(),
        name: format!("PJSIP/acme-trunk-{channel}"),
        endpoint: "acme-trunk".to_string(),
        caller: caller.to_string(),
        connected: String::new(),
        state: "Up".to_string(),
        since_unix: 0,
    }
}

/// Applicazione ARI finta collegata allo stato: i comandi passano.
fn attach_ari(cfx: &ConfigFx) -> Arc<FakeAri> {
    let ari = Arc::new(FakeAri::default());
    cfx.state()
        .services
        .attach(ari.clone() as Arc<dyn ServicesAri>);
    ari
}

fn names(reply: &Reply, key: &str) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[key].as_str().unwrap().to_string())
        .collect()
}

// --- Permessi ---

/// Le 18 rotte: metodo, percorso concreto e se basta `Elenco`.
const MATRIX: &[(&str, &str, bool)] = &[
    ("GET", "/api/v1/parking-lots", true),
    ("POST", "/api/v1/parking-lots", false),
    ("GET", "/api/v1/parking-lots/sala", true),
    ("GET", "/api/v1/parking-lots/sala/live", true),
    ("PATCH", "/api/v1/parking-lots/sala", false),
    ("DELETE", "/api/v1/parking-lots/sala", false),
    ("GET", "/api/v1/conference-rooms", true),
    ("POST", "/api/v1/conference-rooms", false),
    ("GET", "/api/v1/conference-rooms/850", true),
    ("GET", "/api/v1/conference-rooms/850/live", true),
    ("PATCH", "/api/v1/conference-rooms/850", false),
    ("DELETE", "/api/v1/conference-rooms/850", false),
    (
        "POST",
        "/api/v1/conference-rooms/850/participants/c1/mute",
        false,
    ),
    (
        "POST",
        "/api/v1/conference-rooms/850/participants/c1/unmute",
        false,
    ),
    (
        "POST",
        "/api/v1/conference-rooms/850/participants/c1/kick",
        false,
    ),
    ("POST", "/api/v1/conference-rooms/850/lock", false),
    ("POST", "/api/v1/conference-rooms/850/unlock", false),
    ("POST", "/api/v1/conference-rooms/850/end", false),
];

/// Senza credenziale 401, senza i moduli 403, con `Elenco` 200 sulle
/// letture e 403 sulle scritture e sui comandi.
#[tokio::test]
async fn permissions_matrix() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    lot(&router, &admin).await;
    room(&router, &admin).await;
    let reader = cfx
        .app(
            "lettore",
            &[
                (Module::Parking, Level::Elenco),
                (Module::Conferences, Level::Elenco),
            ],
        )
        .await;
    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    assert_eq!(MATRIX.len(), 18);
    for (method, uri, list_level) in MATRIX {
        let reply = send(&router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let reply = send(&router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        let reply = send(&router, method, uri, &reader.auth, None).await;
        if *list_level {
            expect(&reply, StatusCode::OK, &format!("{method} {uri}"));
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        }
    }
}

// --- Parcheggio ---

#[tokio::test]
async fn parking_create_list_detail() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let r = send(
        &router,
        "POST",
        "/api/v1/parking-lots",
        &admin,
        Some(lot_json("sala", "700", 701, 5)),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    assert_eq!(
        r.body,
        json!({
            "name": "sala",
            "number": "700",
            "first_slot": 701,
            "slot_count": 5,
            "timeout_s": 120,
            "on_timeout": {"kind": "return_to_parker"},
            "fallback": {"kind": "extension", "number": "100"},
            "music_class": null,
            "announce_slot": true,
        })
    );
    let mut second = lot_json("atrio", "710", 711, 3);
    second["timeout_s"] = json!(60);
    second["music_class"] = json!("default");
    let r = send(
        &router,
        "POST",
        "/api/v1/parking-lots",
        &admin,
        Some(second),
    )
    .await;
    expect(&r, StatusCode::CREATED, "secondo");
    // Stesso nome: 409 `duplicate` su `name`.
    let r = send(
        &router,
        "POST",
        "/api/v1/parking-lots",
        &admin,
        Some(lot_json("sala", "720", 721, 2)),
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "nome doppio");
    assert_eq!(r.field(), Some("name"));

    let r = send(&router, "GET", "/api/v1/parking-lots", &admin, None).await;
    expect(&r, StatusCode::OK, "elenco");
    assert_eq!(names(&r, "name"), ["atrio", "sala"]);
    for item in r.body["items"].as_array().unwrap() {
        assert!(item.get("_id").is_none(), "{item}");
    }
    let r = send(&router, "GET", "/api/v1/parking-lots?q=SAL", &admin, None).await;
    assert_eq!(names(&r, "name"), ["sala"]);
    let r = send(&router, "GET", "/api/v1/parking-lots?q=710", &admin, None).await;
    assert_eq!(names(&r, "name"), ["atrio"]);
    let r = send(&router, "GET", "/api/v1/parking-lots?limit=1", &admin, None).await;
    assert_eq!(names(&r, "name"), ["atrio"]);
    let cursor = r.body["next_cursor"].as_str().unwrap().to_string();
    let r = send(
        &router,
        "GET",
        &format!("/api/v1/parking-lots?limit=1&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&r, "name"), ["sala"]);
    assert!(r.body["next_cursor"].is_null());

    let r = send(&router, "GET", "/api/v1/parking-lots/atrio", &admin, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    assert_eq!(r.body["timeout_s"], 60);
    assert_eq!(r.body["music_class"], "default");
    assert!(r.body.get("_id").is_none());
    let r = send(&router, "GET", "/api/v1/parking-lots/assente", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "assente");
    assert_eq!(r.code(), "not_found");
}

#[tokio::test]
async fn parking_patch_absent_keeps_null_clears() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let mut body = lot_json("sala", "700", 701, 5);
    body["music_class"] = json!("default");
    body["announce_slot"] = json!(false);
    let r = send(&router, "POST", "/api/v1/parking-lots", &admin, Some(body)).await;
    expect(&r, StatusCode::CREATED, "lotto");

    // Assente: resta.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"timeout_s": 90})),
    )
    .await;
    expect(&r, StatusCode::OK, "timeout");
    assert_eq!(r.body["timeout_s"], 90);
    assert_eq!(r.body["music_class"], "default");
    assert_eq!(r.body["announce_slot"], false);
    assert_eq!(r.body["slot_count"], 5);
    let stored = find_lot(&cfx.acme().db, "sala").await.unwrap().unwrap();
    assert_eq!(stored.timeout_s, 90);
    assert_eq!(stored.music_class.as_deref(), Some("default"));

    // `null` toglie.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"music_class": null, "on_timeout": {"kind": "destination", "destination": {"kind": "extension", "number": "101"}}})),
    )
    .await;
    expect(&r, StatusCode::OK, "null");
    assert!(r.body["music_class"].is_null());
    assert_eq!(r.body["timeout_s"], 90);
    assert_eq!(r.body["on_timeout"]["kind"], "destination");
    let stored = find_lot(&cfx.acme().db, "sala").await.unwrap().unwrap();
    assert_eq!(stored.music_class, None);
    assert_eq!(stored.timeout_s, 90);
    assert!(!stored.announce_slot);

    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/assente",
        &admin,
        Some(json!({"timeout_s": 90})),
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "assente");
    assert_eq!(r.code(), "not_found");
}

/// Ridurre gli slot togliendone di occupati: 409 `in_use` con gli slot,
/// lotto invariato, nessuna rigenerazione.
#[tokio::test]
async fn parking_patch_busy_slots_409() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    lot(&router, &admin).await;
    let db = &cfx.acme().db;
    assert!(
        claim_slot(db, &parked("sala", 704, "+393331234567"))
            .await
            .unwrap()
    );
    assert!(claim_slot(db, &parked("sala", 705, "101")).await.unwrap());
    let before = find_lot(db, "sala").await.unwrap().unwrap();

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"slot_count": 3, "timeout_s": 90})),
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "slot occupati");
    assert_eq!(r.code(), "in_use");
    assert_eq!(r.users(), ["slot 704", "slot 705"]);
    assert_eq!(counter.settled().await, 0);
    assert_eq!(find_lot(db, "sala").await.unwrap().unwrap(), before);

    // Togliere solo slot liberi va.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"first_slot": 702, "slot_count": 4})),
    )
    .await;
    expect(&r, StatusCode::OK, "slot liberi tolti");
    // E il servizio dà lo stesso `InUse` del `PUT` del pannello.
    let error = parking::patch(
        cfx.state(),
        cfx.acme(),
        "sala",
        ParkingLotPatch {
            slot_count: Some(1),
            ..ParkingLotPatch::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        yggdrasil_server::services::ServiceError::InUse {
            by: vec!["slot 704".to_string(), "slot 705".to_string()]
        }
    );
}

#[tokio::test]
async fn parking_live_masks_without_personal_data() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    lot(&router, &admin).await;
    let db = &cfx.acme().db;
    claim_slot(db, &parked("sala", 701, "+393331234567"))
        .await
        .unwrap();
    claim_slot(db, &parked("sala", 702, "101")).await.unwrap();
    let reader = cfx
        .app("lettore", &[(Module::Parking, Level::Elenco)])
        .await;
    let personal = cfx
        .app(
            "privacy",
            &[
                (Module::Parking, Level::Elenco),
                (Module::PersonalData, Level::Lettura),
            ],
        )
        .await;

    let uri = "/api/v1/parking-lots/sala/live";
    let r = send(&router, "GET", uri, &reader.auth, None).await;
    expect(&r, StatusCode::OK, "censurato");
    let text = r.body.to_string();
    for raw in ["3331234567", "333 1234 567"] {
        assert!(!text.contains(raw), "{raw} in {text}");
    }
    assert_eq!(r.body["name"], "sala");
    assert_eq!(r.body["timeout_s"], 120);
    let slots = r.body["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0]["slot"], 701);
    assert_eq!(slots[0]["state"], "parked");
    assert_eq!(slots[0]["caller"], "+39 333 ••• •567");
    assert_eq!(slots[0]["parked_by"], "101");
    assert!(slots[0]["remaining_s"].as_u64().is_some());
    // Un interno resta com'è.
    assert_eq!(slots[1]["caller"], "101");

    let r = send(&router, "GET", uri, &personal.auth, None).await;
    expect(&r, StatusCode::OK, "in chiaro");
    assert_eq!(r.body["slots"][0]["caller"], "+39 3331234567");

    let r = send(
        &router,
        "GET",
        "/api/v1/parking-lots/assente/live",
        &reader.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "assente");
    assert_eq!(r.code(), "not_found");
}

#[tokio::test]
async fn parking_delete_204() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    lot(&router, &admin).await;
    // Con una chiamata parcheggiata: 409 `in_use`.
    claim_slot(&cfx.acme().db, &parked("sala", 703, "101"))
        .await
        .unwrap();
    let r = send(&router, "DELETE", "/api/v1/parking-lots/sala", &admin, None).await;
    expect(&r, StatusCode::CONFLICT, "occupato");
    assert_eq!(r.users(), ["slot 703"]);
    yggdrasil_telephony::parking::release_slot(&cfx.acme().db, "sala", 703, "PJSIP/ch-703")
        .await
        .unwrap();

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(&router, "DELETE", "/api/v1/parking-lots/sala", &admin, None).await;
    expect(&r, StatusCode::NO_CONTENT, "cancellato");
    assert!(r.body.is_null());
    assert_eq!(counter.settled().await, 1);
    assert!(find_lot(&cfx.acme().db, "sala").await.unwrap().is_none());
    let r = send(&router, "DELETE", "/api/v1/parking-lots/sala", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "di nuovo");
    assert_eq!(r.code(), "not_found");
}

// --- Conferenze ---

#[tokio::test]
async fn conference_create_with_pins_never_returned() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms",
        &admin,
        Some(room_json("850", "Riunione")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "sala");
    assert_eq!(
        r.body,
        json!({
            "name": "Riunione",
            "number": "850",
            "user_pin_set": true,
            "admin_pin_set": true,
            "max_members": 10,
            "wait_for_admin": false,
            "end_on_admin_leave": false,
            "muted_on_join": false,
            "announce_count": true,
            "join_leave_sound": false,
            "music_class": null,
            "trunk_reachable": false,
            "record": false,
            "record_announce_sound": null,
        })
    );
    // Senza PIN: `*_pin_set` falsi.
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms",
        &admin,
        Some(json!({"number": "1000", "name": "Aperta"})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "senza PIN");
    assert_eq!(r.body["user_pin_set"], false);
    assert_eq!(r.body["admin_pin_set"], false);
    assert_eq!(r.body["max_members"], 50);

    // Elenco per numero (ordine delle stringhe), filtro, dettaglio.
    let r = send(&router, "GET", "/api/v1/conference-rooms", &admin, None).await;
    expect(&r, StatusCode::OK, "elenco");
    assert_eq!(names(&r, "number"), ["1000", "850"]);
    let r = send(
        &router,
        "GET",
        "/api/v1/conference-rooms?q=riun",
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&r, "number"), ["850"]);
    let r = send(&router, "GET", "/api/v1/conference-rooms/850", &admin, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    let reply_text = r.body.to_string();
    assert!(!reply_text.contains("13579") && !reply_text.contains("24680"));
    assert!(!reply_text.contains("\"user_pin\""));
    let stored = find_room(&cfx.acme().db, "850").await.unwrap().unwrap();
    assert_eq!(stored.user_pin.as_ref().map(|p| p.expose()), Some("13579"));
    assert_eq!(stored.admin_pin.as_ref().map(|p| p.expose()), Some("24680"));
    let r = send(&router, "GET", "/api/v1/conference-rooms/851", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "assente");
    assert_eq!(r.code(), "not_found");
}

/// PIN: stringa imposta, `null` toglie, assente resta.
#[tokio::test]
async fn conference_patch_pin_set_clear_keep() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    let db = &cfx.acme().db;
    let pins = || async {
        let room = find_room(db, "850").await.unwrap().unwrap();
        (
            room.user_pin.map(|p| p.expose().to_string()),
            room.admin_pin.map(|p| p.expose().to_string()),
        )
    };

    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"name": "Riunione grande"})),
    )
    .await;
    expect(&r, StatusCode::OK, "assenti");
    assert_eq!(r.body["name"], "Riunione grande");
    assert_eq!(r.body["user_pin_set"], true);
    assert_eq!(r.body["admin_pin_set"], true);
    assert_eq!(
        pins().await,
        (Some("13579".to_string()), Some("24680".to_string()))
    );

    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"user_pin": "97531", "admin_pin": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "nuovo e tolto");
    assert_eq!(r.body["user_pin_set"], true);
    assert_eq!(r.body["admin_pin_set"], false);
    assert!(!r.body.to_string().contains("97531"));
    assert_eq!(pins().await, (Some("97531".to_string()), None));
    let stored = find_room(db, "850").await.unwrap().unwrap();
    assert_eq!(stored.name, "Riunione grande");
    assert_eq!(stored.max_members, 10);

    // Gli altri campi con `null`.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"music_class": "default", "record_announce_sound": "avviso"})),
    )
    .await;
    expect(&r, StatusCode::OK, "musica e avviso");
    assert_eq!(r.body["music_class"], "default");
    assert_eq!(r.body["record_announce_sound"], "avviso");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"music_class": null, "record_announce_sound": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "musica e avviso tolti");
    assert!(r.body["music_class"].is_null());
    assert!(r.body["record_announce_sound"].is_null());
    assert_eq!(pins().await, (Some("97531".to_string()), None));

    // Il servizio con la stessa forma.
    let view = conferences::patch(
        cfx.state(),
        cfx.acme(),
        "850",
        RoomPatch {
            user_pin: Some(None),
            ..RoomPatch::default()
        },
    )
    .await
    .unwrap();
    assert!(!view.user_pin_set);
    assert_eq!(pins().await, (None, None));
}

#[tokio::test]
async fn conference_pin_rules_422() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;

    let mut bad = room_json("851", "Altra");
    bad["user_pin"] = json!("12x4");
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms",
        &admin,
        Some(bad),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "PIN non numerico");
    assert_eq!(r.code(), "validation");
    assert_eq!(r.field(), Some("user_pin"));
    assert!(!r.body.to_string().contains("12x4"));

    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"admin_pin": "9x9x"})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "PIN moderatori");
    assert_eq!(r.field(), Some("admin_pin"));
    assert!(!r.body.to_string().contains("9x9x"));

    // Raggiungibile dai trunk senza PIN dei partecipanti: su
    // `trunk_reachable`, in creazione e in modifica.
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms",
        &admin,
        Some(json!({"number": "852", "name": "Esterna", "trunk_reachable": true})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "trunk senza PIN");
    assert_eq!(r.field(), Some("trunk_reachable"));
    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"trunk_reachable": true, "user_pin": null})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "trunk senza PIN");
    assert_eq!(r.field(), Some("trunk_reachable"));
    let stored = find_room(&cfx.acme().db, "850").await.unwrap().unwrap();
    assert!(!stored.trunk_reachable);
    assert!(stored.user_pin.is_some());
    // Con il PIN va.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"trunk_reachable": true})),
    )
    .await;
    expect(&r, StatusCode::OK, "trunk con PIN");
    assert_eq!(r.body["trunk_reachable"], true);
}

/// Comandi con l'applicazione ARI finta: 204, l'azione arriva ad ARI.
/// Blocco e sblocco di una sala mai aperta in memoria: 404, come la f4h su
/// una sala vuota.
#[tokio::test]
async fn conference_commands_204() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    let ari = attach_ari(&cfx);
    join_session(&cfx.acme().db, "850", "c1", RoomRole::User)
        .await
        .unwrap();
    let base = "/api/v1/conference-rooms/850";

    let r = send(
        &router,
        "POST",
        &format!("{base}/participants/c1/mute"),
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "mute");
    assert!(r.body.is_null());
    assert!(ari.has("mute c1 In"));
    let r = send(&router, "GET", &format!("{base}/live"), &admin, None).await;
    expect(&r, StatusCode::OK, "live");
    assert_eq!(r.body["participants"][0]["muted"], true);
    let r = send(
        &router,
        "POST",
        &format!("{base}/participants/c1/unmute"),
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "unmute");
    assert!(ari.has("unmute c1 In"));
    let r = send(
        &router,
        "POST",
        &format!("{base}/participants/c1/kick"),
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "kick");
    assert!(ari.has("hangup c1"));
    for command in ["lock", "unlock"] {
        let r = send(&router, "POST", &format!("{base}/{command}"), &admin, None).await;
        expect(&r, StatusCode::NOT_FOUND, command);
        assert_eq!(r.code(), "not_found");
    }
    join_session(&cfx.acme().db, "850", "c2", RoomRole::Admin)
        .await
        .unwrap();
    let r = send(&router, "POST", &format!("{base}/end"), &admin, None).await;
    expect(&r, StatusCode::NO_CONTENT, "end");
    assert!(ari.has("hangup c2"));
}

#[tokio::test]
async fn conference_commands_without_ari_503() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    join_session(&cfx.acme().db, "850", "c1", RoomRole::User)
        .await
        .unwrap();
    for uri in [
        "/api/v1/conference-rooms/850/participants/c1/mute",
        "/api/v1/conference-rooms/850/participants/c1/unmute",
        "/api/v1/conference-rooms/850/participants/c1/kick",
        "/api/v1/conference-rooms/850/lock",
        "/api/v1/conference-rooms/850/unlock",
        "/api/v1/conference-rooms/850/end",
    ] {
        let r = send(&router, "POST", uri, &admin, None).await;
        expect(&r, StatusCode::SERVICE_UNAVAILABLE, uri);
        assert_eq!(r.code(), "unavailable", "{uri}");
    }
    // Sala inesistente: 404 prima di guardare ARI.
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms/851/lock",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "sala assente");
    assert!(cfx.audit("conference_room.mute").await.is_empty());
}

#[tokio::test]
async fn conference_command_unknown_channel_404() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms",
        &admin,
        Some(json!({"number": "851", "name": "Altra"})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "altra sala");
    let ari = attach_ari(&cfx);
    // `c9` è nell'altra sala: per la 850 non c'è.
    join_session(&cfx.acme().db, "851", "c9", RoomRole::User)
        .await
        .unwrap();
    for command in ["mute", "unmute", "kick"] {
        for channel in ["zz", "c9"] {
            let r = send(
                &router,
                "POST",
                &format!("/api/v1/conference-rooms/850/participants/{channel}/{command}"),
                &admin,
                None,
            )
            .await;
            expect(&r, StatusCode::NOT_FOUND, &format!("{command} {channel}"));
            assert_eq!(r.code(), "not_found");
        }
    }
    assert!(!ari.has("hangup zz") && !ari.has("hangup c9") && !ari.has("mute c9 In"));
    // Sala vuota: la chiusura è 404.
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms/850/end",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "end vuota");
}

#[tokio::test]
async fn conference_live_masks_without_personal_data() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    room(&cfx.router(), &admin).await;
    let db = &cfx.acme().db;
    extensions(db, "acme").await;
    join_session(db, "850", "c1", RoomRole::Admin)
        .await
        .unwrap();
    join_session(db, "850", "c2", RoomRole::User).await.unwrap();
    // Stato con le chiamate attive di ARI.
    let (_calls, active_calls) = tokio::sync::watch::channel(ActiveCalls::Known(vec![
        active("c1", "3331234567"),
        active("c2", "101"),
    ]));
    let state = AppState {
        active_calls,
        ..cfx.state().clone()
    };
    let router = yggdrasil_server::api_v1::router(state);
    let reader = cfx
        .app("lettore", &[(Module::Conferences, Level::Elenco)])
        .await;
    let personal = cfx
        .app(
            "privacy",
            &[
                (Module::Conferences, Level::Elenco),
                (Module::PersonalData, Level::Lettura),
            ],
        )
        .await;
    let uri = "/api/v1/conference-rooms/850/live";
    let r = send(&router, "GET", uri, &reader.auth, None).await;
    expect(&r, StatusCode::OK, "censurato");
    let text = r.body.to_string();
    for raw in ["3331234567", "333 1234 567"] {
        assert!(!text.contains(raw), "{raw} in {text}");
    }
    assert_eq!(r.body["number"], "850");
    assert_eq!(r.body["name"], "Riunione");
    assert_eq!(r.body["locked"], false);
    let members = r.body["participants"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0]["channel"], "c1");
    assert_eq!(members[0]["caller"], "+39 333 ••• •567");
    assert_eq!(members[0]["role"], "admin");
    assert_eq!(members[1]["caller"], "101");
    assert!(members[0]["joined_s"].as_u64().is_some());
    // Mai i PIN nella vista dal vivo.
    assert!(!text.contains("13579") && !text.contains("24680"));

    let r = send(&router, "GET", uri, &personal.auth, None).await;
    expect(&r, StatusCode::OK, "in chiaro");
    assert_eq!(r.body["participants"][0]["caller"], "+39 3331234567");
    let r = send(
        &router,
        "GET",
        "/api/v1/conference-rooms/851/live",
        &personal.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "assente");
}

// --- Comuni ---

/// Il 422 di una scrittura indica il campo sbagliato, in creazione e in
/// modifica, per lotti e sale (mai il campo di ripiego del servizio).
#[tokio::test]
async fn write_errors_name_the_field() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    lot(&router, &admin).await;
    room(&router, &admin).await;
    let with = |mut body: Value, key: &str, value: Value| {
        body[key] = value;
        body
    };
    let new_lot = || lot_json("atrio", "710", 711, 3);
    let new_room = || json!({"number": "851", "name": "Altra"});
    let cases: Vec<(&str, &str, Value, &str)> = vec![
        // Parcheggio, creazione.
        (
            "POST",
            "/api/v1/parking-lots",
            with(new_lot(), "timeout_s", json!(5)),
            "timeout_s",
        ),
        (
            "POST",
            "/api/v1/parking-lots",
            with(new_lot(), "slot_count", json!(0)),
            "slot_count",
        ),
        (
            "POST",
            "/api/v1/parking-lots",
            with(new_lot(), "first_slot", json!(999_999)),
            "first_slot",
        ),
        (
            "POST",
            "/api/v1/parking-lots",
            with(new_lot(), "first_slot", json!(0)),
            "first_slot",
        ),
        (
            "POST",
            "/api/v1/parking-lots",
            with(new_lot(), "music_class", json!("musica-rotta")),
            "music_class",
        ),
        (
            "POST",
            "/api/v1/parking-lots",
            with(new_lot(), "number", json!("71-0")),
            "number",
        ),
        // Parcheggio, modifica.
        (
            "PATCH",
            "/api/v1/parking-lots/sala",
            json!({"timeout_s": 4000}),
            "timeout_s",
        ),
        (
            "PATCH",
            "/api/v1/parking-lots/sala",
            json!({"slot_count": 0}),
            "slot_count",
        ),
        (
            "PATCH",
            "/api/v1/parking-lots/sala",
            json!({"first_slot": 999_998}),
            "first_slot",
        ),
        (
            "PATCH",
            "/api/v1/parking-lots/sala",
            json!({"music_class": "musica-rotta"}),
            "music_class",
        ),
        (
            "PATCH",
            "/api/v1/parking-lots/sala",
            json!({"number": "70-0"}),
            "number",
        ),
        // Sale, creazione.
        (
            "POST",
            "/api/v1/conference-rooms",
            with(new_room(), "music_class", json!("musica-rotta")),
            "music_class",
        ),
        (
            "POST",
            "/api/v1/conference-rooms",
            with(new_room(), "max_members", json!(1)),
            "max_members",
        ),
        (
            "POST",
            "/api/v1/conference-rooms",
            with(new_room(), "number", json!("85a")),
            "number",
        ),
        (
            "POST",
            "/api/v1/conference-rooms",
            with(new_room(), "name", json!("")),
            "name",
        ),
        // Sale, modifica.
        (
            "PATCH",
            "/api/v1/conference-rooms/850",
            json!({"music_class": "musica-rotta"}),
            "music_class",
        ),
        (
            "PATCH",
            "/api/v1/conference-rooms/850",
            json!({"max_members": 500}),
            "max_members",
        ),
        (
            "PATCH",
            "/api/v1/conference-rooms/850",
            json!({"name": " "}),
            "name",
        ),
    ];
    let counter = ReloadCounter::start(cfx.state()).await;
    for (method, uri, body, field) in cases {
        let r = send(&router, method, uri, &admin, Some(body.clone())).await;
        expect(
            &r,
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!("{method} {uri} {body}"),
        );
        assert_eq!(r.code(), "validation", "{method} {uri} {body}");
        assert_eq!(r.field(), Some(field), "{method} {uri} {body}: {}", r.body);
    }
    assert_eq!(counter.settled().await, 0);
}

/// Un `PATCH` con un campo buono e uno sbagliato: 422, nulla scritto,
/// nessuna rigenerazione.
#[tokio::test]
async fn patch_validates_before_writing() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    lot(&router, &admin).await;
    let db = &cfx.acme().db;
    let room_before = find_room(db, "850").await.unwrap().unwrap();
    let lot_before = find_lot(db, "sala").await.unwrap().unwrap();

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"name": "Nuovo nome", "max_members": 500, "user_pin": "11112"})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "partecipanti");
    assert_eq!(r.code(), "validation");
    assert_eq!(r.field(), Some("max_members"));
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"timeout_s": 90, "fallback": {"kind": "extension", "number": "199"}})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "destinazione");
    assert_eq!(r.field(), Some("fallback"));
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"announce_slot": false, "timeout_s": 5})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "timeout");
    assert_eq!(r.field(), Some("timeout_s"));
    assert_eq!(counter.settled().await, 0);
    assert_eq!(find_room(db, "850").await.unwrap().unwrap(), room_before);
    assert_eq!(find_lot(db, "sala").await.unwrap().unwrap(), lot_before);
    assert!(cfx.audit("conference_room.update").await.is_empty());
    assert!(cfx.audit("parking_lot.update").await.is_empty());
}

#[tokio::test]
async fn patch_one_reload() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    lot(&router, &admin).await;

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/conference-rooms/850",
        &admin,
        Some(json!({"name": "Altro", "max_members": 20, "user_pin": "1111", "record": true})),
    )
    .await;
    expect(&r, StatusCode::OK, "sala");
    assert_eq!(counter.settled().await, 1);
    drop(counter);

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/parking-lots/sala",
        &admin,
        Some(json!({"timeout_s": 60, "slot_count": 3, "announce_slot": false})),
    )
    .await;
    expect(&r, StatusCode::OK, "lotto");
    assert_eq!(counter.settled().await, 1);
    drop(counter);

    // Creazione e cancellazione: una ciascuna.
    for (method, uri, body) in [
        (
            "POST",
            "/api/v1/conference-rooms",
            Some(json!({"number": "851", "name": "Terza"})),
        ),
        ("DELETE", "/api/v1/conference-rooms/851", None),
        (
            "POST",
            "/api/v1/parking-lots",
            Some(lot_json("atrio", "710", 711, 2)),
        ),
        ("DELETE", "/api/v1/parking-lots/atrio", None),
    ] {
        let counter = ReloadCounter::start(cfx.state()).await;
        let r = send(&router, method, uri, &admin, body).await;
        assert!(r.status.is_success(), "{method} {uri}: {}", r.body);
        assert_eq!(counter.settled().await, 1, "{method} {uri}");
    }
}

/// I comandi e le viste dal vivo non rigenerano.
#[tokio::test]
async fn commands_no_reload() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    lot(&router, &admin).await;
    let _ari = attach_ari(&cfx);
    join_session(&cfx.acme().db, "850", "c1", RoomRole::User)
        .await
        .unwrap();
    let base = "/api/v1/conference-rooms/850";
    let counter = ReloadCounter::start(cfx.state()).await;
    for (method, uri) in [
        ("POST", format!("{base}/participants/c1/mute")),
        ("POST", format!("{base}/participants/c1/unmute")),
        ("POST", format!("{base}/lock")),
        ("GET", format!("{base}/live")),
        ("GET", "/api/v1/parking-lots/sala/live".to_string()),
        ("POST", format!("{base}/participants/c1/kick")),
        ("POST", format!("{base}/end")),
    ] {
        send(&router, method, &uri, &admin, None).await;
    }
    assert_eq!(counter.settled().await, 0);
}

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    lot(&router, &admin).await;
    let counter = ReloadCounter::start(cfx.state()).await;
    let mut old_pin = room_json("851", "Vecchia");
    old_pin["user_pin"] = json!({"set": "1111"});
    let mut unknown_room = room_json("852", "Ignota");
    unknown_room["colore"] = json!("rosso");
    let mut unknown_lot = lot_json("atrio", "710", 711, 2);
    unknown_lot["_id"] = json!("x");
    for (method, uri, body) in [
        ("PATCH", "/api/v1/parking-lots/sala", json!({})),
        ("PATCH", "/api/v1/conference-rooms/850", json!({})),
        (
            "PATCH",
            "/api/v1/parking-lots/sala",
            json!({"name": "altro"}),
        ),
        (
            "PATCH",
            "/api/v1/conference-rooms/850",
            json!({"number": "999"}),
        ),
        (
            "PATCH",
            "/api/v1/conference-rooms/850",
            json!({"user_pin": "keep"}),
        ),
        ("POST", "/api/v1/conference-rooms", old_pin),
        ("POST", "/api/v1/conference-rooms", unknown_room),
        ("POST", "/api/v1/parking-lots", unknown_lot),
    ] {
        let r = send(&router, method, uri, &admin, Some(body.clone())).await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method} {uri} {body}: {}",
            r.body
        );
        assert_eq!(r.code(), "validation", "{method} {uri} {body}");
    }
    // Anche `keep` come PIN è una stringa, ma non numerica: 422 su
    // `user_pin`, mai la forma `{"set": …}` di oggi.
    assert_eq!(counter.settled().await, 0);
    assert!(find_room(&cfx.acme().db, "851").await.unwrap().is_none());
    assert!(find_lot(&cfx.acme().db, "atrio").await.unwrap().is_none());
}

/// Un lotto e una sala di `beta` non si vedono né si toccano con le
/// credenziali di `acme`.
#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let beta = &cfx.beta.db;
    extensions(beta, "beta").await;
    let mut lot = yggdrasil_telephony::parking::ParkingLot::new(
        "solobeta",
        "700",
        701,
        3,
        yggdrasil_telephony::route::Destination::new(
            yggdrasil_telephony::route::DestinationKind::Extension,
            "100",
        ),
    );
    lot.timeout_s = 90;
    yggdrasil_telephony::parking::create_lot(beta, &lot)
        .await
        .unwrap();
    yggdrasil_telephony::conference::create_room(
        beta,
        &yggdrasil_telephony::conference::ConferenceRoom::new("Di beta", "850"),
    )
    .await
    .unwrap();
    join_session(beta, "850", "b1", RoomRole::User)
        .await
        .unwrap();
    let _ari = attach_ari(&cfx);
    let stored = || async {
        (
            find_lot(beta, "solobeta").await.unwrap().unwrap(),
            find_room(beta, "850").await.unwrap().unwrap(),
        )
    };
    let before = stored().await;
    for list in ["/api/v1/parking-lots", "/api/v1/conference-rooms"] {
        let r = send(&router, "GET", list, &admin, None).await;
        expect(&r, StatusCode::OK, list);
        assert!(r.body["items"].as_array().unwrap().is_empty(), "{list}");
    }
    let requests: Vec<(&str, &str, Option<Value>)> = vec![
        ("GET", "/api/v1/parking-lots/solobeta", None),
        ("GET", "/api/v1/parking-lots/solobeta/live", None),
        (
            "PATCH",
            "/api/v1/parking-lots/solobeta",
            Some(json!({"timeout_s": 60})),
        ),
        ("DELETE", "/api/v1/parking-lots/solobeta", None),
        ("GET", "/api/v1/conference-rooms/850", None),
        ("GET", "/api/v1/conference-rooms/850/live", None),
        (
            "PATCH",
            "/api/v1/conference-rooms/850",
            Some(json!({"name": "Presa"})),
        ),
        ("DELETE", "/api/v1/conference-rooms/850", None),
        (
            "POST",
            "/api/v1/conference-rooms/850/participants/b1/mute",
            None,
        ),
        (
            "POST",
            "/api/v1/conference-rooms/850/participants/b1/kick",
            None,
        ),
        ("POST", "/api/v1/conference-rooms/850/end", None),
    ];
    for (method, uri, body) in &requests {
        let r = send(&router, method, uri, &admin, body.clone()).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{method} {uri}");
        assert_eq!(r.code(), "not_found", "{method} {uri}");
    }
    for (method, uri, body) in &requests {
        let r = send_raw(
            &router,
            method,
            uri,
            &admin,
            &[("Yggdrasil-Tenant", "beta")],
            body.as_ref().map(Value::to_string),
        )
        .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(r.code(), "tenant_mismatch", "{method} {uri}");
    }
    assert_eq!(stored().await, before);
}

/// I PIN mai in risposte, audit o `Debug` dei corpi e delle modifiche.
#[tokio::test]
async fn secrets_never_leak() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let mut replies = Vec::new();
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms",
        &admin,
        Some(room_json("850", "Riunione")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "sala");
    replies.push(r.body.to_string());
    for body in [
        json!({"user_pin": "86420"}),
        json!({"admin_pin": "75319", "name": "Riunione segreta"}),
        json!({"admin_pin": "7531x"}),
    ] {
        let r = send(
            &router,
            "PATCH",
            "/api/v1/conference-rooms/850",
            &admin,
            Some(body),
        )
        .await;
        replies.push(r.body.to_string());
    }
    for uri in [
        "/api/v1/conference-rooms",
        "/api/v1/conference-rooms/850",
        "/api/v1/conference-rooms/850/live",
    ] {
        replies.push(
            send(&router, "GET", uri, &admin, None)
                .await
                .body
                .to_string(),
        );
    }
    let audit: Vec<String> = cfx
        .audit_all()
        .await
        .into_iter()
        .map(|entry| format!("{} {} {}", entry.action, entry.subject, entry.user))
        .collect();
    assert!(
        audit
            .iter()
            .any(|line| line.starts_with("conference_room.update")),
        "{audit:?}"
    );
    let new_body: yggdrasil_server::api_v1::conferences::NewRoomBody =
        serde_json::from_value(room_json("850", "Riunione")).unwrap();
    let patch_body: yggdrasil_server::api_v1::conferences::RoomPatchBody =
        serde_json::from_value(json!({"user_pin": "86420", "admin_pin": "75319"})).unwrap();
    let patch = RoomPatch {
        user_pin: Some(Some("86420".to_string())),
        admin_pin: Some(Some("75319".to_string())),
        ..RoomPatch::default()
    };
    let debug = [
        format!("{new_body:?}"),
        format!("{patch_body:?}"),
        format!("{patch:?}"),
    ];
    for pin in ["13579", "24680", "86420", "75319", "7531x"] {
        for text in replies.iter().chain(&audit).chain(&debug) {
            assert!(!text.contains(pin), "{pin} in {text}");
        }
    }
    assert!(debug[2].contains("user_pin"), "{}", debug[2]);
}

/// Un errore di ARI dà 503 `unavailable` con un testo nostro, mai quello
/// della libreria.
#[tokio::test]
async fn library_text_never_leaks() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    room(&router, &admin).await;
    let ari = attach_ari(&cfx);
    join_session(&cfx.acme().db, "850", "c1", RoomRole::User)
        .await
        .unwrap();
    ari.fail("mute", 1);
    let library = yggdrasil_ari::AriError::UnexpectedStatus(500).to_string();
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms/850/participants/c1/mute",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::SERVICE_UNAVAILABLE, "ARI che fallisce");
    assert_eq!(r.code(), "unavailable");
    let message = r.body["error"]["message"].as_str().unwrap();
    assert_eq!(message, "Asterisk non raggiungibile: riprova fra poco.");
    assert!(!message.contains(&library), "{message}");
    assert!(!message.contains("500"), "{message}");
    assert!(cfx.audit("conference_room.mute").await.is_empty());
    // Al giro dopo ARI risponde.
    let r = send(
        &router,
        "POST",
        "/api/v1/conference-rooms/850/participants/c1/mute",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "ARI di nuovo su");
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app(
            "scrittore",
            &[
                (Module::Parking, Level::Scrittura),
                (Module::Conferences, Level::Scrittura),
            ],
        )
        .await;
    let _ari = attach_ari(&cfx);
    for (auth, lot_name, lot_number, room_number, channel) in [
        (&admin, "primo", "700", "850", "c1"),
        (&app.auth, "secondo", "710", "860", "c2"),
    ] {
        let first = lot_number.parse::<u32>().unwrap() + 1;
        let r = send(
            &router,
            "POST",
            "/api/v1/parking-lots",
            auth,
            Some(lot_json(lot_name, lot_number, first, 3)),
        )
        .await;
        expect(&r, StatusCode::CREATED, "lotto");
        let r = send(
            &router,
            "PATCH",
            &format!("/api/v1/parking-lots/{lot_name}"),
            auth,
            Some(json!({"timeout_s": 60})),
        )
        .await;
        expect(&r, StatusCode::OK, "lotto modificato");
        let r = send(
            &router,
            "DELETE",
            &format!("/api/v1/parking-lots/{lot_name}"),
            auth,
            None,
        )
        .await;
        expect(&r, StatusCode::NO_CONTENT, "lotto cancellato");

        let r = send(
            &router,
            "POST",
            "/api/v1/conference-rooms",
            auth,
            Some(room_json(room_number, "Sala")),
        )
        .await;
        expect(&r, StatusCode::CREATED, "sala");
        let base = format!("/api/v1/conference-rooms/{room_number}");
        let r = send(&router, "PATCH", &base, auth, Some(json!({"record": true}))).await;
        expect(&r, StatusCode::OK, "sala modificata");
        join_session(&cfx.acme().db, room_number, channel, RoomRole::User)
            .await
            .unwrap();
        for command in ["mute", "unmute", "kick"] {
            let r = send(
                &router,
                "POST",
                &format!("{base}/participants/{channel}/{command}"),
                auth,
                None,
            )
            .await;
            expect(&r, StatusCode::NO_CONTENT, command);
        }
        let r = send(&router, "POST", &format!("{base}/end"), auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "end");
        let r = send(&router, "DELETE", &base, auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "sala cancellata");
    }
    let pairs = |entries: Vec<yggdrasil_server::services::audit::AuditEntry>| {
        entries
            .into_iter()
            .map(|entry| (entry.user, entry.subject))
            .collect::<Vec<_>>()
    };
    let both = |first: &str, second: &str| {
        vec![
            (admin_id.clone(), first.to_string()),
            (app.actor.clone(), second.to_string()),
        ]
    };
    for action in [
        "parking_lot.create",
        "parking_lot.update",
        "parking_lot.delete",
    ] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("primo", "secondo"),
            "{action}"
        );
    }
    for action in [
        "conference_room.create",
        "conference_room.update",
        "conference_room.end",
        "conference_room.delete",
    ] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("850", "860"),
            "{action}"
        );
    }
    for action in [
        "conference_room.mute",
        "conference_room.unmute",
        "conference_room.kick",
    ] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("850 ← c1", "860 ← c2"),
            "{action}"
        );
    }
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _) in MATRIX {
        let path = uri
            .replace("/sala", "/{name}")
            .replace("/850", "/{number}")
            .replace("/c1/", "/{channel}/");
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
        "ParkingLotView",
        "ParkingLive",
        "ConferenceRoomView",
        "ConferenceLive",
        "NewParkingLotBody",
        "ParkingLotPatchBody",
        "NewRoomBody",
        "RoomPatchBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    // Le risorse della v1: niente `_id`, niente PIN.
    assert!(schemas["ParkingLotView"]["properties"].get("_id").is_none());
    let room = &schemas["ConferenceRoomView"]["properties"];
    assert!(room["user_pin_set"].is_object());
    assert!(room.get("user_pin").is_none() && room.get("admin_pin").is_none());
    // Gli schemi d'archivio non entrano nel documento.
    assert!(schemas.get("ParkingLot").is_none());
    assert!(schemas.get("ConferenceRoom").is_none());
}
