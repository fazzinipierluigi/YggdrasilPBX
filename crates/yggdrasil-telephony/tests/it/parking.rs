//! Lotti di parcheggio e stato degli slot (Fase 2 pezzo 4, Task 3).

use crate::common;

use mongodb::Database;
use mongodb::bson::DateTime;
use std::collections::BTreeSet;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{create_extension, delete_extension};
use yggdrasil_telephony::parking::{
    ParkState, ParkTimeout, ParkedCall, ParkingLot, claim_slot, create_lot, delete_lot,
    expire_parked, find_lot, list_lots, list_parked, occupied_in_removed_range, park_reserved,
    pick_slot, release_slot, replace_channel, take_parked, update_lot,
};
use yggdrasil_telephony::references::{Ref, number_taken};
use yggdrasil_telephony::route::{Destination, DestinationKind};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn hangup() -> Destination {
    Destination::new(DestinationKind::Hangup, "")
}

fn lot(first: u32, count: u8) -> ParkingLot {
    ParkingLot::new("sala", "700", first, count, hangup())
}

fn occupied(slots: &[u32]) -> BTreeSet<u32> {
    slots.iter().copied().collect()
}

fn parked(slot: u32, state: ParkState, deadline: DateTime) -> ParkedCall {
    ParkedCall {
        lot: "sala".to_string(),
        slot,
        channel: format!("chan-{slot}"),
        state,
        parked_by: Some("100".to_string()),
        caller: "3331234567".to_string(),
        parked_at: DateTime::now(),
        deadline,
        bridge: None,
    }
}

fn in_ms(ms: i64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + ms)
}

#[test]
fn pick_slot_takes_lowest_free() {
    let lot = lot(701, 5);
    assert_eq!(pick_slot(&lot, None, &occupied(&[])), Some(701));
    assert_eq!(pick_slot(&lot, None, &occupied(&[701, 702])), Some(703));
    // Una richiesta libera dentro il lotto vince.
    assert_eq!(pick_slot(&lot, Some(704), &occupied(&[701])), Some(704));
}

#[test]
fn pick_slot_with_busy_request_falls_to_first_free() {
    let lot = lot(701, 5);
    assert_eq!(
        pick_slot(&lot, Some(702), &occupied(&[701, 702])),
        Some(703)
    );
    // Fuori dal lotto: come se non ci fosse.
    assert_eq!(pick_slot(&lot, Some(900), &occupied(&[701])), Some(702));
}

#[test]
fn full_lot_has_no_slot() {
    let lot = lot(701, 3);
    assert_eq!(pick_slot(&lot, None, &occupied(&[701, 702, 703])), None);
    assert_eq!(
        pick_slot(&lot, Some(702), &occupied(&[701, 702, 703])),
        None
    );
}

#[test]
fn shrinking_a_lot_reports_occupied_slots() {
    let old = lot(701, 10);
    let busy = occupied(&[701, 705, 709]);
    assert_eq!(
        occupied_in_removed_range(&old, &lot(701, 6), &busy),
        vec![709]
    );
    assert_eq!(
        occupied_in_removed_range(&old, &lot(703, 10), &busy),
        vec![701]
    );
    assert!(occupied_in_removed_range(&old, &lot(701, 10), &busy).is_empty());
}

#[tokio::test]
async fn lot_validation_enforces_ranges() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for count in [0u8, 101] {
        assert!(matches!(
            create_lot(&db, &lot(701, count)).await,
            Err(TelephonyError::InvalidValue(_))
        ));
    }
    for timeout in [9u32, 3601] {
        let mut bad = lot(701, 5);
        bad.timeout_s = timeout;
        assert!(matches!(
            create_lot(&db, &bad).await,
            Err(TelephonyError::InvalidValue(_))
        ));
    }
    // Estremi dei numeri: nessun overflow, nessun lotto assurdo.
    for (first, count) in [(u32::MAX, 5u8), (u32::MAX, 1), (999_999, 2), (0, 3)] {
        assert!(matches!(
            create_lot(&db, &lot(first, count)).await,
            Err(TelephonyError::InvalidValue(_))
        ));
    }
    let _ = lot(u32::MAX, 5).slots();
    let mut top = lot(999_999, 1);
    top.number = "800".to_string();
    create_lot(&db, &top).await.unwrap();
    assert!(delete_lot(&db, "sala").await.unwrap());
    let mut edge = lot(701, 100);
    edge.timeout_s = 3600;
    create_lot(&db, &edge).await.unwrap();
    assert_eq!(find_lot(&db, "sala").await.unwrap().unwrap(), edge);

    let mut missing = ParkingLot::new(
        "altro",
        "900",
        901,
        2,
        Destination::new(DestinationKind::Extension, "999"),
    );
    assert!(matches!(
        create_lot(&db, &missing).await,
        Err(TelephonyError::NotFound(_))
    ));
    missing.fallback = hangup();
    missing.on_timeout =
        ParkTimeout::Destination(Destination::new(DestinationKind::Queue, "nessuna"));
    assert!(matches!(
        create_lot(&db, &missing).await,
        Err(TelephonyError::NotFound(_))
    ));
    assert_eq!(list_lots(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn lot_and_slots_share_the_number_space() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "705", "Mario", "acme").await.unwrap();
    // Uno slot cade sull'interno 705.
    assert!(matches!(
        create_lot(&db, &lot(701, 10)).await,
        Err(TelephonyError::AlreadyExists)
    ));
    // Il numero del lotto cade sull'interno.
    let mut taken = lot(801, 3);
    taken.number = "705".to_string();
    assert!(matches!(
        create_lot(&db, &taken).await,
        Err(TelephonyError::AlreadyExists)
    ));
    create_lot(&db, &lot(710, 5)).await.unwrap();
    assert_eq!(
        number_taken(&db, "700").await.unwrap(),
        Some(Ref::ParkingLot("sala".to_string()))
    );
    assert_eq!(
        number_taken(&db, "712").await.unwrap(),
        Some(Ref::ParkingLot("sala".to_string()))
    );
    assert_eq!(number_taken(&db, "715").await.unwrap(), None);
    // Gli altri non possono prendere né il lotto né uno slot.
    assert!(matches!(
        create_extension(&db, "700", "Luigi", "acme").await,
        Err(TelephonyError::AlreadyExists)
    ));
    assert!(matches!(
        create_extension(&db, "714", "Luigi", "acme").await,
        Err(TelephonyError::AlreadyExists)
    ));
    // Un altro lotto non può sovrapporsi.
    let mut other = ParkingLot::new("altro", "800", 712, 4, hangup());
    assert!(matches!(
        create_lot(&db, &other).await,
        Err(TelephonyError::AlreadyExists)
    ));
    other.first_slot = 720;
    create_lot(&db, &other).await.unwrap();
    // Il proprio lotto si aggiorna senza scontrarsi con sé stesso.
    let mut same = lot(710, 6);
    same.timeout_s = 300;
    assert!(update_lot(&db, &same).await.unwrap());
    assert_eq!(find_lot(&db, "sala").await.unwrap().unwrap().slot_count, 6);
}

#[tokio::test]
async fn lot_in_use_and_occupied_slots_block_changes() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_lot(&db, &lot(701, 10)).await.unwrap();
    claim_slot(&db, &parked(709, ParkState::Parked, in_ms(60_000)))
        .await
        .unwrap();
    assert!(matches!(
        update_lot(&db, &lot(701, 5)).await,
        Err(TelephonyError::Conflict(_))
    ));
    assert!(matches!(
        delete_lot(&db, "sala").await,
        Err(TelephonyError::Conflict(_))
    ));
    release_slot(&db, "sala", 709, "chan-709").await.unwrap();
    assert!(update_lot(&db, &lot(701, 5)).await.unwrap());
    assert!(delete_lot(&db, "sala").await.unwrap());
    assert!(!delete_lot(&db, "sala").await.unwrap());
}

#[tokio::test]
async fn claim_slot_is_exclusive() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(
        claim_slot(&db, &parked(701, ParkState::Reserved, in_ms(60_000)))
            .await
            .unwrap()
    );
    assert!(
        !claim_slot(&db, &parked(701, ParkState::Parked, in_ms(60_000)))
            .await
            .unwrap()
    );
    assert!(
        claim_slot(&db, &parked(702, ParkState::Parked, in_ms(60_000)))
            .await
            .unwrap()
    );
    assert_eq!(list_parked(&db, Some("sala")).await.unwrap().len(), 2);
    assert!(list_parked(&db, Some("altro")).await.unwrap().is_empty());
    // Libera solo se il canale coincide.
    assert!(!release_slot(&db, "sala", 701, "altro").await.unwrap());
    assert!(release_slot(&db, "sala", 701, "chan-701").await.unwrap());
    assert!(
        claim_slot(&db, &parked(701, ParkState::Parked, in_ms(60_000)))
            .await
            .unwrap()
    );
    assert_eq!(list_parked(&db, None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn take_parked_wins_once_under_concurrency() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    claim_slot(&db, &parked(701, ParkState::Parked, in_ms(60_000)))
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for index in 0..8 {
        let db = db.clone();
        tasks.push(tokio::spawn(async move {
            take_parked(
                &db,
                "sala",
                701,
                ParkState::Connected,
                Some(&format!("bridge-{index}")),
            )
            .await
            .unwrap()
        }));
    }
    let mut winners = Vec::new();
    for task in tasks {
        winners.extend(task.await.unwrap());
    }
    assert_eq!(winners.len(), 1);
    assert_eq!(winners[0].state, ParkState::Connected);
    assert!(winners[0].bridge.is_some());
    // Già connessa: nessun'altra ripresa.
    assert!(
        take_parked(&db, "sala", 701, ParkState::Connected, None)
            .await
            .unwrap()
            .is_none()
    );
    // Una riservata non si riprende.
    claim_slot(&db, &parked(702, ParkState::Reserved, in_ms(60_000)))
        .await
        .unwrap();
    assert!(
        take_parked(&db, "sala", 702, ParkState::Connected, None)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn expire_and_take_cannot_both_win() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Non ancora scaduta: nessuna scadenza.
    claim_slot(&db, &parked(701, ParkState::Parked, in_ms(60_000)))
        .await
        .unwrap();
    assert!(
        expire_parked(&db, "sala", 701, DateTime::now())
            .await
            .unwrap()
            .is_none()
    );
    // Già scaduta: scadenza e ripresa in gara, ne vince una sola.
    for round in 0..10 {
        let slot = 710 + round;
        claim_slot(&db, &parked(slot, ParkState::Parked, in_ms(-1_000)))
            .await
            .unwrap();
        let (a, b) = tokio::join!(
            expire_parked(&db, "sala", slot, DateTime::now()),
            take_parked(&db, "sala", slot, ParkState::Connected, None)
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert!(a.is_some() ^ b.is_some(), "round {round}");
    }
    // Scadenza vinta: lo slot torna libero.
    claim_slot(&db, &parked(730, ParkState::Parked, in_ms(-1_000)))
        .await
        .unwrap();
    assert!(
        expire_parked(&db, "sala", 730, DateTime::now())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        expire_parked(&db, "sala", 730, DateTime::now())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn lot_destinations_block_deleting_their_targets() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_extension(&db, "101", "Luigi", "acme").await.unwrap();
    let mut with_refs = ParkingLot::new(
        "sala",
        "700",
        701,
        3,
        Destination::new(DestinationKind::Extension, "100"),
    );
    with_refs.on_timeout =
        ParkTimeout::Destination(Destination::new(DestinationKind::Extension, "101"));
    create_lot(&db, &with_refs).await.unwrap();
    for number in ["100", "101"] {
        match delete_extension(&db, number).await {
            Err(TelephonyError::InUse(users)) => {
                assert_eq!(users, vec!["parking_lot sala".to_string()]);
            }
            other => panic!("atteso InUse, trovato {other:?}"),
        }
    }
}

#[tokio::test]
async fn reserved_slot_becomes_parked_only_for_its_consultation() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut reserved = parked(740, ParkState::Reserved, in_ms(60_000));
    reserved.channel = "consult".to_string();
    reserved.caller = String::new();
    assert!(claim_slot(&db, &reserved).await.unwrap());
    let deadline = in_ms(30_000);
    // Un altro canale non lo prende.
    assert!(
        !park_reserved(&db, "sala", 740, "other", "b1", "3339998888", deadline)
            .await
            .unwrap()
    );
    assert!(
        park_reserved(&db, "sala", 740, "consult", "b1", "3339998888", deadline)
            .await
            .unwrap()
    );
    let call = &list_parked(&db, Some("sala")).await.unwrap()[0];
    assert_eq!(call.state, ParkState::Parked);
    assert_eq!(call.channel, "b1");
    assert_eq!(call.caller, "3339998888");
    assert_eq!(call.deadline, deadline);
    assert_eq!(call.parked_by.as_deref(), Some("100"));
    // Una volta parcheggiato non è più prenotato.
    assert!(
        !park_reserved(&db, "sala", 740, "b1", "b2", "1", deadline)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn replace_channel_follows_a_transfer() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(
        claim_slot(&db, &parked(741, ParkState::Connected, in_ms(1000)))
            .await
            .unwrap()
    );
    assert!(
        !replace_channel(&db, "sala", 741, "wrong", "local1")
            .await
            .unwrap()
    );
    assert!(
        replace_channel(&db, "sala", 741, "chan-741", "local1")
            .await
            .unwrap()
    );
    let call = &list_parked(&db, Some("sala")).await.unwrap()[0];
    assert_eq!(call.channel, "local1");
    assert_eq!(call.state, ParkState::Connected);
}
