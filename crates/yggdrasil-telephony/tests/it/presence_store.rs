//! Documento della presenza (Fase 4 pezzo 6, Task 4): copia del non
//! disturbare, stato manuale, elenco a cursore e cancellazione.

use crate::common;

use mongodb::Database;
use mongodb::bson::DateTime;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::presence::{
    self, PRESENCE_COLLECTION, PresenceDoc, PresenceSource, PresenceStatus,
};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn at(millis: i64) -> DateTime {
    DateTime::from_millis(1_800_000_000_000 + millis)
}

async fn documents(db: &Database) -> u64 {
    db.collection::<mongodb::bson::Document>(PRESENCE_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
}

#[test]
fn status_wire_names() {
    let names: Vec<String> = PresenceStatus::ALL
        .iter()
        .map(|status| {
            serde_json::to_value(status)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        names,
        ["available", "away", "meeting", "break", "out_of_office"]
    );
    for status in PresenceStatus::ALL {
        assert_eq!(serde_json::to_value(status).unwrap(), status.as_str());
        let back: PresenceStatus = serde_json::from_value(status.as_str().into()).unwrap();
        assert_eq!(back, status);
    }
    assert_eq!(PresenceStatus::default(), PresenceStatus::Available);
    let labels: Vec<&str> = PresenceStatus::ALL.iter().map(|s| s.label_it()).collect();
    assert_eq!(
        labels,
        [
            "Disponibile",
            "Assente",
            "In riunione",
            "In pausa",
            "Fuori ufficio"
        ]
    );
    assert!(serde_json::from_value::<PresenceStatus>("sleeping".into()).is_err());
}

#[test]
fn source_wire_names() {
    let names: Vec<String> = PresenceSource::ALL
        .iter()
        .map(|source| {
            serde_json::to_value(source)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(names, ["phone", "api", "panel", "tui", "sync"]);
    for source in PresenceSource::ALL {
        assert_eq!(serde_json::to_value(source).unwrap(), source.as_str());
        assert_eq!(PresenceSource::parse(source.as_str()), Some(source));
    }
    assert_eq!(PresenceSource::parse("light"), None);
    let labels: Vec<&str> = PresenceSource::ALL.iter().map(|s| s.label_it()).collect();
    assert_eq!(
        labels,
        [
            "dal telefono",
            "dall'API",
            "dal pannello",
            "dalla TUI",
            "riallineamento"
        ]
    );
}

#[tokio::test]
async fn defaults_when_missing() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let presence = presence::get(&db, "166").await.unwrap();
    assert_eq!(presence, PresenceDoc::new("166"));
    assert_eq!(presence.extension, "166");
    assert!(!presence.dnd);
    assert_eq!(presence.dnd_changed_at, None);
    assert_eq!(presence.dnd_source, None);
    assert_eq!(presence.status, PresenceStatus::Available);
    assert_eq!(presence.status_changed_at, None);
    // Riportare ai predefiniti un interno senza documento non ne crea uno.
    assert!(
        !presence::set_dnd_copy(&db, "166", false, PresenceSource::Sync, at(1))
            .await
            .unwrap()
    );
    assert!(
        !presence::set_status(&db, "166", PresenceStatus::Available, at(1))
            .await
            .unwrap()
    );
    assert_eq!(documents(&db).await, 0);
}

#[tokio::test]
async fn set_dnd_copy_reports_change() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(
        presence::set_dnd_copy(&db, "166", true, PresenceSource::Phone, at(1))
            .await
            .unwrap()
    );
    let presence = presence::get(&db, "166").await.unwrap();
    assert!(presence.dnd);
    assert_eq!(presence.dnd_changed_at, Some(at(1)));
    assert_eq!(presence.dnd_source, Some(PresenceSource::Phone));
    assert_eq!(presence.status, PresenceStatus::Available);

    // Stesso valore: nessun cambio, momento e origine restano quelli di prima.
    assert!(
        !presence::set_dnd_copy(&db, "166", true, PresenceSource::Api, at(2))
            .await
            .unwrap()
    );
    let presence = presence::get(&db, "166").await.unwrap();
    assert_eq!(presence.dnd_changed_at, Some(at(1)));
    assert_eq!(presence.dnd_source, Some(PresenceSource::Phone));

    assert!(
        presence::set_dnd_copy(&db, "166", false, PresenceSource::Api, at(3))
            .await
            .unwrap()
    );
    let presence = presence::get(&db, "166").await.unwrap();
    assert!(!presence.dnd);
    assert_eq!(presence.dnd_changed_at, Some(at(3)));
    assert_eq!(presence.dnd_source, Some(PresenceSource::Api));
    assert!(
        !presence::set_dnd_copy(&db, "166", false, PresenceSource::Sync, at(4))
            .await
            .unwrap()
    );
    assert_eq!(documents(&db).await, 1);
}

#[tokio::test]
async fn set_status_roundtrip() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(
        presence::set_status(&db, "167", PresenceStatus::Meeting, at(1))
            .await
            .unwrap()
    );
    let presence = presence::get(&db, "167").await.unwrap();
    assert_eq!(presence.status, PresenceStatus::Meeting);
    assert_eq!(presence.status_changed_at, Some(at(1)));
    assert!(!presence.dnd);
    assert!(
        !presence::set_status(&db, "167", PresenceStatus::Meeting, at(2))
            .await
            .unwrap()
    );
    assert_eq!(
        presence::get(&db, "167").await.unwrap().status_changed_at,
        Some(at(1))
    );

    // Il non disturbare e lo stato manuale non si toccano a vicenda.
    assert!(
        presence::set_dnd_copy(&db, "167", true, PresenceSource::Panel, at(3))
            .await
            .unwrap()
    );
    assert!(
        presence::set_status(&db, "167", PresenceStatus::Available, at(4))
            .await
            .unwrap()
    );
    let presence = presence::get(&db, "167").await.unwrap();
    assert_eq!(presence.status, PresenceStatus::Available);
    assert_eq!(presence.status_changed_at, Some(at(4)));
    assert!(presence.dnd);
    assert_eq!(presence.dnd_changed_at, Some(at(3)));
    assert_eq!(presence.dnd_source, Some(PresenceSource::Panel));

    for status in PresenceStatus::ALL {
        presence::set_status(&db, "168", status, at(5))
            .await
            .unwrap();
        assert_eq!(presence::get(&db, "168").await.unwrap().status, status);
    }
}

/// Due upsert concorrenti sul primo documento (`dnd` e `status`): uno lo
/// crea, l'altro trova la chiave duplicata e ripete senza upsert. Tutti e
/// due i valori restano scritti e tutti e due i cambi si annunciano.
#[tokio::test]
async fn concurrent_first_upserts_both_written() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for round in 0..40 {
        let extension = format!("{}", 300 + round);
        let (dnd, status) = tokio::join!(
            presence::set_dnd_copy(&db, &extension, true, PresenceSource::Phone, at(1)),
            presence::set_status(&db, &extension, PresenceStatus::Away, at(2)),
        );
        assert!(dnd.unwrap(), "interno {extension}: dnd non scritto");
        assert!(status.unwrap(), "interno {extension}: stato non scritto");
        let presence = presence::get(&db, &extension).await.unwrap();
        assert!(presence.dnd);
        assert_eq!(presence.status, PresenceStatus::Away);
    }
}

#[tokio::test]
async fn list_cursor_by_number() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for extension in ["168", "166", "201", "167"] {
        presence::set_status(&db, extension, PresenceStatus::Away, at(1))
            .await
            .unwrap();
    }
    let numbers = |page: Vec<PresenceDoc>| -> Vec<String> {
        page.into_iter()
            .map(|presence| presence.extension)
            .collect()
    };
    let first = presence::list(&db, None, 2).await.unwrap();
    assert_eq!(numbers(first), ["166", "167"]);
    let second = presence::list(&db, Some("167"), 2).await.unwrap();
    assert_eq!(numbers(second), ["168", "201"]);
    assert!(
        presence::list(&db, Some("201"), 2)
            .await
            .unwrap()
            .is_empty()
    );
    let all = presence::list(&db, None, 100).await.unwrap();
    assert_eq!(numbers(all.clone()), ["166", "167", "168", "201"]);
    assert!(
        all.iter()
            .all(|presence| presence.status == PresenceStatus::Away)
    );
}

#[tokio::test]
async fn delete_removes() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    presence::set_dnd_copy(&db, "166", true, PresenceSource::Phone, at(1))
        .await
        .unwrap();
    presence::set_status(&db, "167", PresenceStatus::Break, at(1))
        .await
        .unwrap();
    assert!(presence::delete(&db, "166").await.unwrap());
    assert!(!presence::delete(&db, "166").await.unwrap());
    assert_eq!(
        presence::get(&db, "166").await.unwrap(),
        PresenceDoc::new("166")
    );
    assert_eq!(
        presence::get(&db, "167").await.unwrap().status,
        PresenceStatus::Break
    );
}
