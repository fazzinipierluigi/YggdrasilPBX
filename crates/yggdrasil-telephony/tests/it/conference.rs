//! Sale di conferenza, ruoli dei PIN e sessioni (Fase 2 pezzo 5, Task 2).

use crate::common;

use mongodb::Database;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::conference::{
    ConferenceRoom, ConferenceRoomView, Role, clear_sessions, create_room, delete_room, find_room,
    join_session, leave_session, list_rooms, list_sessions, pin_role, room_validation, set_muted,
    update_room,
};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::queue::{Queue, QueueStrategy, insert_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, create_inbound_route, set_inbound_rules,
};
use yggdrasil_telephony::schedule::create_schedule;
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;
use yggdrasil_telephony::voicemail::Secret;

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn room(name: &str, number: &str) -> ConferenceRoom {
    ConferenceRoom::new(name, number)
}

fn hangup() -> Destination {
    Destination::new(DestinationKind::Hangup, "")
}

#[test]
fn room_validation_requires_pin_when_trunk_reachable() {
    let mut open = room("riunione", "800");
    assert!(room_validation(&open).is_ok());

    open.trunk_reachable = true;
    assert!(room_validation(&open).is_err());
    // Il PIN moderatore da solo non basta: chi entra da trunk è un partecipante.
    open.admin_pin = Some(Secret::new("5555"));
    assert!(room_validation(&open).is_err());
    open.user_pin = Some(Secret::new("1234"));
    assert!(room_validation(&open).is_ok());

    // PIN di 4-10 cifre.
    let mut bad = room("riunione", "800");
    bad.user_pin = Some(Secret::new("12"));
    assert!(room_validation(&bad).is_err());
    bad.user_pin = None;
    bad.admin_pin = Some(Secret::new("12345678901"));
    assert!(room_validation(&bad).is_err());

    // Partecipanti da 2 a 200.
    for members in [1, 201] {
        let mut sized = room("riunione", "800");
        sized.max_members = members;
        assert!(room_validation(&sized).is_err(), "{members}");
    }
    for members in [2, 50, 200] {
        let mut sized = room("riunione", "800");
        sized.max_members = members;
        assert!(room_validation(&sized).is_ok(), "{members}");
    }

    // La vista non porta i PIN, solo se ci sono.
    let view = ConferenceRoomView::from(&open);
    assert!(view.user_pin_set && view.admin_pin_set);
    let json = serde_json::to_string(&view).unwrap();
    assert!(!json.contains("1234") && !json.contains("5555"), "{json}");
    let debug = format!("{open:?}");
    assert!(
        !debug.contains("1234") && !debug.contains("5555"),
        "{debug}"
    );
}

#[test]
fn pin_role_picks_admin_then_user() {
    let mut pinned = room("riunione", "800");
    pinned.user_pin = Some(Secret::new("1234"));
    pinned.admin_pin = Some(Secret::new("5555"));
    assert_eq!(pin_role(&pinned, "5555"), Some(Role::Admin));
    assert_eq!(pin_role(&pinned, "1234"), Some(Role::User));
    assert_eq!(pin_role(&pinned, "0000"), None);
    assert_eq!(pin_role(&pinned, ""), None);

    // Il moderatore vince se i due PIN coincidono.
    pinned.user_pin = Some(Secret::new("5555"));
    assert_eq!(pin_role(&pinned, "5555"), Some(Role::Admin));

    // Senza PIN partecipante si entra subito come partecipante; solo il PIN
    // moderatore dà il ruolo di moderatore.
    let mut only_admin = room("riunione", "800");
    only_admin.admin_pin = Some(Secret::new("5555"));
    assert_eq!(pin_role(&only_admin, "5555"), Some(Role::Admin));
    assert_eq!(pin_role(&only_admin, ""), Some(Role::User));

    // Senza nessun PIN si entra subito come partecipante.
    let free = room("riunione", "800");
    assert_eq!(pin_role(&free, ""), Some(Role::User));
}

#[tokio::test]
async fn rooms_share_the_number_space() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "100", "Mario", "acme").await.unwrap();

    let taken = create_room(&db, &room("riunione", "100")).await;
    assert!(
        matches!(taken, Err(TelephonyError::AlreadyExists)),
        "{taken:?}"
    );

    create_room(&db, &room("riunione", "800")).await.unwrap();
    let again = create_room(&db, &room("altra", "800")).await;
    assert!(
        matches!(again, Err(TelephonyError::AlreadyExists)),
        "{again:?}"
    );
    let same_name = create_room(&db, &room("riunione", "801")).await;
    assert!(
        matches!(same_name, Err(TelephonyError::AlreadyExists)),
        "{same_name:?}"
    );
    // Il numero della sala non si dà più a un interno.
    let extension = create_extension(&db, "800", "Anna", "acme").await;
    assert!(
        matches!(extension, Err(TelephonyError::AlreadyExists)),
        "{extension:?}"
    );
    assert_eq!(
        yggdrasil_telephony::references::number_taken(&db, "800")
            .await
            .unwrap(),
        Some(yggdrasil_telephony::references::Ref::Conference(
            "800".to_string()
        ))
    );

    // CRUD.
    assert_eq!(
        find_room(&db, "800").await.unwrap().unwrap().name,
        "riunione"
    );
    let mut changed = room("riunione", "800");
    changed.max_members = 20;
    changed.user_pin = Some(Secret::new("1234"));
    assert!(update_room(&db, &changed).await.unwrap());
    let read = find_room(&db, "800").await.unwrap().unwrap();
    assert_eq!(read.max_members, 20);
    assert_eq!(read.user_pin.unwrap().expose(), "1234");
    assert!(!update_room(&db, &room("x", "999")).await.unwrap());
    assert_eq!(list_rooms(&db).await.unwrap().len(), 1);
    assert!(delete_room(&db, "800").await.unwrap());
    assert!(!delete_room(&db, "800").await.unwrap());
    assert!(find_room(&db, "800").await.unwrap().is_none());
}

#[tokio::test]
async fn conference_destination_respects_trunk_reachable() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_sound(&db, "benvenuto", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    let mut internal = room("interna", "800");
    internal.user_pin = None;
    create_room(&db, &internal).await.unwrap();
    let mut external = room("esterna", "801");
    external.trunk_reachable = true;
    external.user_pin = Some(Secret::new("1234"));
    create_room(&db, &external).await.unwrap();
    let to_internal = Destination::new(DestinationKind::Conference, "800");
    let to_external = Destination::new(DestinationKind::Conference, "801");

    // Una sala che non esiste.
    let missing = create_inbound_route(
        &db,
        "r0",
        "prov",
        "100",
        &Destination::new(DestinationKind::Conference, "999"),
    )
    .await;
    assert!(
        matches!(missing, Err(TelephonyError::NotFound(_))),
        "{missing:?}"
    );

    // Rotta in entrata: solo verso una sala raggiungibile da trunk.
    let refused = create_inbound_route(&db, "r1", "prov", "101", &to_internal).await;
    assert!(
        matches!(refused, Err(TelephonyError::InvalidValue(_))),
        "{refused:?}"
    );
    create_inbound_route(&db, "r1", "prov", "101", &to_external)
        .await
        .unwrap();

    // Un IVR non raggiunto da trunk può puntare a una sala interna.
    let mut inner = Ivr::new("interno", "benvenuto", hangup(), hangup());
    inner.options.insert("1".to_string(), to_internal.clone());
    create_ivr(&db, &inner).await.unwrap();

    // Una rotta in entrata verso quell'IVR è rifiutata: da trunk si
    // raggiungerebbe la sala interna.
    let ivr_dest = Destination::new(DestinationKind::Ivr, "interno");
    let through = create_inbound_route(&db, "r2", "prov", "102", &ivr_dest).await;
    assert!(
        matches!(through, Err(TelephonyError::InvalidValue(_))),
        "{through:?}"
    );

    // Un IVR raggiunto da trunk non può avere una sala interna.
    let mut open = Ivr::new("pubblico", "benvenuto", hangup(), hangup());
    open.options.insert("1".to_string(), to_external.clone());
    create_ivr(&db, &open).await.unwrap();
    create_inbound_route(
        &db,
        "r3",
        "prov",
        "103",
        &Destination::new(DestinationKind::Ivr, "pubblico"),
    )
    .await
    .unwrap();
    let mut worse = Ivr::new("pubblico", "benvenuto", hangup(), hangup());
    worse.options.insert("1".to_string(), to_internal);
    let result = yggdrasil_telephony::ivr::update_ivr(&db, &worse).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );

    // Togliere «da trunk» a una sala usata da una rotta è rifiutato; cancellarla pure.
    let mut closed = external.clone();
    closed.trunk_reachable = false;
    let result = update_room(&db, &closed).await;
    assert!(
        matches!(result, Err(TelephonyError::Conflict(_))),
        "{result:?}"
    );
    let result = delete_room(&db, "801").await;
    assert!(
        matches!(result, Err(TelephonyError::InUse(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn sessions_track_channels_and_can_be_cleared() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_room(&db, &room("riunione", "800")).await.unwrap();

    join_session(&db, "800", "PJSIP/acme-100-0001", Role::Admin)
        .await
        .unwrap();
    join_session(&db, "800", "PJSIP/acme-101-0002", Role::User)
        .await
        .unwrap();
    join_session(&db, "801", "PJSIP/acme-102-0003", Role::User)
        .await
        .unwrap();
    // Lo stesso canale non si duplica: l'ultimo ingresso vince.
    join_session(&db, "800", "PJSIP/acme-101-0002", Role::User)
        .await
        .unwrap();

    assert_eq!(list_sessions(&db, Some("800")).await.unwrap().len(), 2);
    assert_eq!(list_sessions(&db, None).await.unwrap().len(), 3);
    let first = &list_sessions(&db, Some("800")).await.unwrap()[0];
    assert_eq!(first.channel, "PJSIP/acme-100-0001");
    assert_eq!(first.role, Role::Admin);
    assert!(!first.muted);

    assert!(set_muted(&db, "PJSIP/acme-101-0002", true).await.unwrap());
    assert!(!set_muted(&db, "PJSIP/nessuno", true).await.unwrap());
    let muted: Vec<_> = list_sessions(&db, Some("800"))
        .await
        .unwrap()
        .into_iter()
        .filter(|session| session.muted)
        .collect();
    assert_eq!(muted.len(), 1);

    let left = leave_session(&db, "PJSIP/acme-100-0001").await.unwrap();
    assert_eq!(left.unwrap().role, Role::Admin);
    assert!(
        leave_session(&db, "PJSIP/acme-100-0001")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(list_sessions(&db, Some("800")).await.unwrap().len(), 1);

    assert_eq!(clear_sessions(&db).await.unwrap(), 2);
    assert!(list_sessions(&db, None).await.unwrap().is_empty());
}

/// Tenant con trunk, audio, interno 100 e le sale 800 (solo interni) e 801
/// (da trunk, con PIN).
async fn exposed_tenant(mongo: &common::TestMongo) -> Database {
    let db = tenant(mongo).await;
    create_sound(&db, "benvenuto", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_room(&db, &room("interna", "800")).await.unwrap();
    let mut external = room("esterna", "801");
    external.trunk_reachable = true;
    external.user_pin = Some(Secret::new("1234"));
    create_room(&db, &external).await.unwrap();
    db
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn group(name: &str, no_answer: Destination) -> RingGroup {
    RingGroup::new(
        name,
        vec![RingMember::Extension("100".to_string())],
        no_answer,
    )
}

#[tokio::test]
async fn trunk_exposure_follows_ring_group_exits() {
    let mongo = common::start().await;
    let db = exposed_tenant(&mongo).await;
    // Il ring group non è raggiunto da trunk: può uscire in una sala interna.
    create_ring_group(
        &db,
        &group("vendite", to(DestinationKind::Conference, "800")),
    )
    .await
    .unwrap();
    let route = create_inbound_route(
        &db,
        "r1",
        "prov",
        "101",
        &to(DestinationKind::RingGroup, "vendite"),
    )
    .await;
    assert!(
        matches!(route, Err(TelephonyError::InvalidValue(_))),
        "{route:?}"
    );

    // Raggiunto da trunk, il ring group non può più cambiare uscita verso una
    // sala interna, ma può verso una sala da trunk.
    create_ring_group(
        &db,
        &group("aperto", to(DestinationKind::Conference, "801")),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "r2",
        "prov",
        "102",
        &to(DestinationKind::RingGroup, "aperto"),
    )
    .await
    .unwrap();
    let bad = yggdrasil_telephony::ring_group::update_ring_group(
        &db,
        &group("aperto", to(DestinationKind::Conference, "800")),
    )
    .await;
    assert!(
        matches!(bad, Err(TelephonyError::InvalidValue(_))),
        "{bad:?}"
    );

    // `update_room` non toglie «da trunk» alla sala dietro il ring group.
    let mut closed = find_room(&db, "801").await.unwrap().unwrap();
    closed.trunk_reachable = false;
    let result = update_room(&db, &closed).await;
    assert!(
        matches!(result, Err(TelephonyError::Conflict(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn trunk_exposure_follows_queue_then_ivr() {
    let mongo = common::start().await;
    let db = exposed_tenant(&mongo).await;
    let mut inner = Ivr::new("interno", "benvenuto", hangup(), hangup());
    inner
        .options
        .insert("1".to_string(), to(DestinationKind::Conference, "800"));
    create_ivr(&db, &inner).await.unwrap();
    let mut queue = Queue::new("600", "Supporto", QueueStrategy::RingAll, vec![]);
    queue.on_no_agents = Some(to(DestinationKind::Ivr, "interno"));
    insert_queue(&db, &queue).await.unwrap();

    // Rotta → coda → IVR → sala interna.
    let route =
        create_inbound_route(&db, "r1", "prov", "101", &to(DestinationKind::Queue, "600")).await;
    assert!(
        matches!(route, Err(TelephonyError::InvalidValue(_))),
        "{route:?}"
    );

    // Una coda raggiunta da trunk non può ottenere un'uscita verso quell'IVR.
    let mut open = Queue::new("601", "Aperta", QueueStrategy::RingAll, vec![]);
    open.on_no_agents = Some(hangup());
    insert_queue(&db, &open).await.unwrap();
    create_inbound_route(&db, "r2", "prov", "102", &to(DestinationKind::Queue, "601"))
        .await
        .unwrap();
    open.on_no_agents = Some(to(DestinationKind::Ivr, "interno"));
    let result = yggdrasil_telephony::queue::replace_queue(&db, &open).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn trunk_exposure_covers_inbound_rules() {
    let mongo = common::start().await;
    let db = exposed_tenant(&mongo).await;
    create_schedule(&db, "ufficio", None, &[]).await.unwrap();
    create_inbound_route(&db, "r1", "prov", "101", &hangup())
        .await
        .unwrap();
    let rules = |number: &str| {
        vec![InboundRule {
            schedule: "ufficio".to_string(),
            destination: to(DestinationKind::Conference, number),
        }]
    };
    let refused = set_inbound_rules(&db, "r1", &rules("800")).await;
    assert!(
        matches!(refused, Err(TelephonyError::InvalidValue(_))),
        "{refused:?}"
    );
    assert!(set_inbound_rules(&db, "r1", &rules("801")).await.unwrap());
}

#[tokio::test]
async fn room_number_must_be_numeric() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let result = create_room(&db, &room("riunione", "sala")).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );
    assert!(room_validation(&room("riunione", "sala")).is_err());
    assert!(room_validation(&room("riunione", "800")).is_ok());
}

#[tokio::test]
async fn update_room_conflicts_through_an_exposed_ivr() {
    let mongo = common::start().await;
    let db = exposed_tenant(&mongo).await;
    // La sala 801 è dietro un IVR e nessuna rotta la cita direttamente.
    let mut open = Ivr::new("pubblico", "benvenuto", hangup(), hangup());
    open.options
        .insert("1".to_string(), to(DestinationKind::Conference, "801"));
    create_ivr(&db, &open).await.unwrap();
    let mut closed = find_room(&db, "801").await.unwrap().unwrap();
    closed.trunk_reachable = false;
    // IVR non raggiunto da trunk: si può chiudere la sala.
    assert!(update_room(&db, &closed).await.unwrap());
    let mut reopened = closed.clone();
    reopened.trunk_reachable = true;
    assert!(update_room(&db, &reopened).await.unwrap());

    create_inbound_route(
        &db,
        "r1",
        "prov",
        "101",
        &to(DestinationKind::Ivr, "pubblico"),
    )
    .await
    .unwrap();
    let result = update_room(&db, &closed).await;
    assert!(
        matches!(result, Err(TelephonyError::Conflict(_))),
        "{result:?}"
    );
}
