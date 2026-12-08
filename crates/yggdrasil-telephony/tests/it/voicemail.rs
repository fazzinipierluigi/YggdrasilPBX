//! Casella vocale, destinazioni verso le caselle e coda degli avvisi (Fase 2
//! pezzo 5, Task 2).

use crate::common;

use mongodb::Database;
use mongodb::bson::DateTime;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{
    create_extension, delete_extension, find_extension, set_voicemail_fallbacks,
};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::settings::{TenantSettings, get_settings};
use yggdrasil_telephony::voicemail::{
    Greeting, Language, MessageMeta, NotificationStatus, Secret, SecretInput, VoicemailBox,
    VoicemailBoxView, box_validation, due_notifications, enqueue_notification, get_box, list_boxes,
    mark_failed, mark_retry, mark_sent, message_key, phone_pin_valid, pin_valid, set_box,
    set_box_pin,
};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn active_box(extension: &str) -> VoicemailBox {
    let mut mailbox = VoicemailBox::new(extension);
    mailbox.enabled = true;
    mailbox.pin = Secret::new("4711");
    mailbox
}

fn in_ms(ms: i64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + ms)
}

#[test]
fn pin_must_be_4_to_10_digits() {
    assert!(pin_valid("1234"));
    assert!(pin_valid("1234567890"));
    assert!(!pin_valid("123"));
    assert!(!pin_valid("12345678901"));
    assert!(!pin_valid("12a4"));
    assert!(!pin_valid("12 34"));
    assert!(!pin_valid(""));
}

#[test]
fn box_validation_enforces_ranges() {
    assert!(box_validation(&active_box("100")).is_ok());

    for seconds in [9, 601] {
        let mut mailbox = active_box("100");
        mailbox.max_seconds = seconds;
        assert!(box_validation(&mailbox).is_err(), "{seconds}");
    }
    for seconds in [10, 180, 600] {
        let mut mailbox = active_box("100");
        mailbox.max_seconds = seconds;
        assert!(box_validation(&mailbox).is_ok(), "{seconds}");
    }
    for messages in [0, 1001] {
        let mut mailbox = active_box("100");
        mailbox.max_messages = messages;
        assert!(box_validation(&mailbox).is_err(), "{messages}");
    }
    for messages in [1, 100, 1000] {
        let mut mailbox = active_box("100");
        mailbox.max_messages = messages;
        assert!(box_validation(&mailbox).is_ok(), "{messages}");
    }

    // Il PIN è obbligatorio e valido se la casella è attiva.
    let mut mailbox = active_box("100");
    mailbox.pin = Secret::new("12");
    assert!(box_validation(&mailbox).is_err());
    mailbox.pin = Secret::new("");
    assert!(box_validation(&mailbox).is_err());
    mailbox.enabled = false;
    assert!(box_validation(&mailbox).is_ok());

    // Email: un solo indirizzo, senza spazi né a capo (niente intestazioni
    // iniettate).
    for email in ["a@b.it", "mario.rossi@example.com"] {
        let mut mailbox = active_box("100");
        mailbox.email = Some(email.to_string());
        assert!(box_validation(&mailbox).is_ok(), "{email}");
    }
    for email in [
        "",
        "senza-chiocciola",
        "a@b.it\nBcc: x@y.it",
        "a b@c.it",
        "@b.it",
        "a@",
    ] {
        let mut mailbox = active_box("100");
        mailbox.email = Some(email.to_string());
        assert!(box_validation(&mailbox).is_err(), "{email:?}");
    }
}

#[test]
fn secret_never_appears_in_debug_or_view() {
    let secret = Secret::new("987654");
    assert_eq!(format!("{secret:?}"), "***");
    assert_eq!(secret.expose(), "987654");

    let mut mailbox = active_box("100");
    mailbox.pin = secret;
    let debug = format!("{mailbox:?}");
    assert!(!debug.contains("987654"), "{debug}");
    assert!(debug.contains("***"), "{debug}");

    let view = VoicemailBoxView::from(&mailbox);
    assert!(view.pin_set);
    let json = serde_json::to_string(&view).unwrap();
    assert!(!json.contains("987654"), "{json}");
    assert!(!json.contains("\"pin\""), "{json}");
    assert!(!format!("{view:?}").contains("987654"));

    let input = SecretInput::Set("555555".to_string());
    assert!(!format!("{input:?}").contains("555555"));
    // «Imposta» sostituisce, «lascia com'è» tiene il valore corrente.
    let current = Secret::new("1111");
    assert_eq!(
        SecretInput::merge(Some(SecretInput::Keep), Some(&current))
            .unwrap()
            .expose(),
        "1111"
    );
    assert_eq!(
        SecretInput::merge(Some(SecretInput::Set("2222".into())), Some(&current))
            .unwrap()
            .expose(),
        "2222"
    );
    assert!(SecretInput::merge(None, Some(&current)).is_none());
    assert!(SecretInput::merge(Some(SecretInput::Keep), None).is_none());
}

#[test]
fn greeting_maps_to_voicemail_flags() {
    assert_eq!(Greeting::Unavailable.flag(), "u");
    assert_eq!(Greeting::Busy.flag(), "b");
    assert_eq!(Greeting::None.flag(), "s");
    assert_eq!(Greeting::default(), Greeting::Unavailable);
    for (greeting, stored) in [
        (Greeting::Unavailable, "unavailable"),
        (Greeting::Busy, "busy"),
        (Greeting::None, "none"),
    ] {
        let value = mongodb::bson::to_bson(&greeting).unwrap();
        assert_eq!(value, mongodb::bson::Bson::String(stored.to_string()));
    }
    // Senza `greeting` la destinazione usa «non disponibile», e il campo non
    // compare nel documento.
    let destination = Destination::new(DestinationKind::Voicemail, "100");
    assert_eq!(destination.voicemail_greeting(), Greeting::Unavailable);
    let document = mongodb::bson::to_document(&destination).unwrap();
    assert!(!document.contains_key("greeting"));
    assert_eq!(document.get_str("kind").unwrap(), "voicemail");
    assert_eq!(
        DestinationKind::VoicemailMain.as_storage_str(),
        "voicemail_main"
    );
    assert_eq!(DestinationKind::Conference.as_storage_str(), "conference");
}

#[tokio::test]
async fn voicemail_destination_needs_an_active_box() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    let group = |destination: Destination| {
        RingGroup::new(
            "vendite",
            vec![RingMember::Extension("100".to_string())],
            destination,
        )
    };
    let to_box = Destination::new(DestinationKind::Voicemail, "100");

    // Nessuna casella.
    let missing = create_ring_group(&db, &group(to_box.clone())).await;
    assert!(
        matches!(missing, Err(TelephonyError::NotFound(_))),
        "{missing:?}"
    );

    // Casella non attiva.
    let mut mailbox = active_box("100");
    mailbox.enabled = false;
    set_box(&db, &mailbox).await.unwrap();
    let inactive = create_ring_group(&db, &group(to_box.clone())).await;
    assert!(
        matches!(inactive, Err(TelephonyError::InvalidValue(_))),
        "{inactive:?}"
    );

    // Casella attiva: la destinazione passa, anche con il saluto.
    set_box(&db, &active_box("100")).await.unwrap();
    let mut busy = to_box.clone();
    busy.greeting = Some(Greeting::Busy);
    create_ring_group(&db, &group(busy)).await.unwrap();

    // Il saluto vale solo per `voicemail`.
    let mut wrong = Destination::new(DestinationKind::Hangup, "");
    wrong.greeting = Some(Greeting::Busy);
    assert!(yggdrasil_telephony::route::validate_destination(&wrong).is_err());

    // Spegnere o cancellare una casella usata è rifiutato.
    let mut off = active_box("100");
    off.enabled = false;
    let result = set_box(&db, &off).await;
    assert!(
        matches!(result, Err(TelephonyError::InUse(_))),
        "{result:?}"
    );
    let result = delete_extension(&db, "100").await;
    assert!(
        matches!(result, Err(TelephonyError::InUse(_))),
        "{result:?}"
    );
    // `voicemail_main` non cita nessun elemento.
    assert!(
        yggdrasil_telephony::route::validate_destination(&Destination::new(
            DestinationKind::VoicemailMain,
            ""
        ))
        .is_ok()
    );
    assert!(
        yggdrasil_telephony::route::validate_destination(&Destination::new(
            DestinationKind::VoicemailMain,
            "100"
        ))
        .is_err()
    );
}

#[tokio::test]
async fn box_store_roundtrips_and_updates_only_the_pin() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(get_box(&db, "100").await.unwrap().is_none());

    // La casella segue un interno che esiste.
    let missing = set_box(&db, &active_box("100")).await;
    assert!(
        matches!(missing, Err(TelephonyError::NotFound(_))),
        "{missing:?}"
    );

    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_extension(&db, "101", "Anna", "acme").await.unwrap();
    let mut first = active_box("100");
    first.email = Some("mario@example.com".to_string());
    first.language = Some(Language::En);
    set_box(&db, &first).await.unwrap();
    set_box(&db, &active_box("101")).await.unwrap();

    let read = get_box(&db, "100").await.unwrap().unwrap();
    assert_eq!(read.email.as_deref(), Some("mario@example.com"));
    assert_eq!(read.language, Some(Language::En));
    assert_eq!(read.pin.expose(), "4711");
    assert_eq!(list_boxes(&db).await.unwrap().len(), 2);

    // Il PIN cambiato dal telefono aggiorna solo il PIN.
    assert!(set_box_pin(&db, "100", "9876").await.unwrap());
    let read = get_box(&db, "100").await.unwrap().unwrap();
    assert_eq!(read.pin.expose(), "9876");
    assert_eq!(read.email.as_deref(), Some("mario@example.com"));
    assert!(!set_box_pin(&db, "999", "9876").await.unwrap());
    assert!(set_box_pin(&db, "100", "98").await.is_err());
}

#[tokio::test]
async fn notification_key_is_enqueued_once() {
    let key = message_key("100", 1_700_000_000, "\"Mario\" <3331234567>", 12);
    assert_eq!(key.len(), 64);
    assert!(
        key.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase())
    );
    assert_eq!(
        key,
        message_key("100", 1_700_000_000, "\"Mario\" <3331234567>", 12)
    );
    assert_ne!(
        key,
        message_key("101", 1_700_000_000, "\"Mario\" <3331234567>", 12)
    );
    assert_ne!(
        key,
        message_key("100", 1_700_000_001, "\"Mario\" <3331234567>", 12)
    );
    assert_ne!(key, message_key("100", 1_700_000_000, "altro", 12));
    assert_ne!(
        key,
        message_key("100", 1_700_000_000, "\"Mario\" <3331234567>", 13)
    );
    // I campi non si confondono fra loro.
    assert_ne!(message_key("10", 1, "0", 5), message_key("1", 0, "10", 5));

    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let meta = MessageMeta {
        origtime: 1_700_000_000,
        callerid: "\"Mario\" <3331234567>".to_string(),
        duration_s: 12,
    };
    assert!(enqueue_notification(&db, &key, "100", &meta).await.unwrap());
    assert!(!enqueue_notification(&db, &key, "100", &meta).await.unwrap());

    // Il chiamante non compare nel Debug (finisce nei log).
    assert!(!format!("{meta:?}").contains("3331234567"));

    let due = due_notifications(&db, in_ms(1000)).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, key);
    assert_eq!(due[0].mailbox, "100");
    assert_eq!(due[0].status, NotificationStatus::Pending);
    assert_eq!(due[0].attempt, 0);
    assert!(
        due_notifications(&db, in_ms(-60_000))
            .await
            .unwrap()
            .is_empty()
    );

    // Ritentativo: non è dovuto prima di `next_at`.
    assert!(mark_retry(&db, &key, 1, in_ms(60_000)).await.unwrap());
    assert!(
        due_notifications(&db, in_ms(1000))
            .await
            .unwrap()
            .is_empty()
    );
    let later = due_notifications(&db, in_ms(120_000)).await.unwrap();
    assert_eq!(later[0].attempt, 1);

    // Dopo l'invio non è più dovuto e non si riaccoda.
    assert!(mark_sent(&db, &key).await.unwrap());
    assert!(
        due_notifications(&db, in_ms(1_000_000))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!enqueue_notification(&db, &key, "100", &meta).await.unwrap());

    // Fallito: resta in archivio, mai più dovuto.
    let other = message_key("100", 1, "x", 1);
    assert!(
        enqueue_notification(&db, &other, "100", &meta)
            .await
            .unwrap()
    );
    assert!(mark_failed(&db, &other).await.unwrap());
    assert!(
        due_notifications(&db, in_ms(1_000_000))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!mark_sent(&db, "inesistente").await.unwrap());
}

#[tokio::test]
async fn tenant_language_defaults_to_it() {
    assert_eq!(Language::default(), Language::It);
    assert_eq!(TenantSettings::default().language, Language::It);
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert_eq!(get_settings(&db).await.unwrap().language, Language::It);
}

#[tokio::test]
async fn voicemail_fallbacks_default_to_true_and_can_be_changed() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Documento salvato prima che esistessero le opzioni.
    db.collection::<mongodb::bson::Document>("extensions")
        .insert_one(mongodb::bson::doc! {
            "_id": "100", "display_name": "Mario", "sip_username": "acme-100",
            "sip_password": "x", "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let extension = find_extension(&db, "100").await.unwrap().unwrap();
    assert!(extension.vm_on_no_answer && extension.vm_on_busy && extension.vm_on_unavailable);

    create_extension(&db, "101", "Anna", "acme").await.unwrap();
    let created = find_extension(&db, "101").await.unwrap().unwrap();
    assert!(created.vm_on_no_answer && created.vm_on_busy && created.vm_on_unavailable);

    assert!(
        set_voicemail_fallbacks(&db, "100", &fallbacks(false, true, false))
            .await
            .unwrap()
    );
    let changed = find_extension(&db, "100").await.unwrap().unwrap();
    assert!(!changed.vm_on_no_answer && changed.vm_on_busy && !changed.vm_on_unavailable);
    assert_eq!(changed.vm_ring_s, 20);
    // Lo squillo prima della casella: da 5 a 120 secondi.
    let mut ring = fallbacks(true, true, true);
    for seconds in [4, 121] {
        ring.ring_seconds = seconds;
        assert!(matches!(
            set_voicemail_fallbacks(&db, "100", &ring).await,
            Err(yggdrasil_telephony::TelephonyError::InvalidValue(_))
        ));
    }
    for seconds in [5, 120] {
        ring.ring_seconds = seconds;
        assert!(set_voicemail_fallbacks(&db, "100", &ring).await.unwrap());
        let saved = find_extension(&db, "100").await.unwrap().unwrap();
        assert_eq!(saved.voicemail_fallbacks(), ring);
    }
    assert!(
        !set_voicemail_fallbacks(&db, "999", &fallbacks(true, true, true))
            .await
            .unwrap()
    );
}

/// Ruling 7: dal telefono un PIN di sole cifre e almeno 4 è ammesso anche
/// oltre le 10 cifre; pannello, REST e TUI restano a 4-10. Salvare la casella
/// lasciando il PIN com'è non lo controlla di nuovo.
#[tokio::test]
async fn phone_pin_may_be_longer_and_keep_does_not_revalidate_it() {
    assert!(phone_pin_valid("1234"));
    assert!(phone_pin_valid("123456789012"));
    assert!(!phone_pin_valid("123"));
    assert!(!phone_pin_valid("12a45"));
    assert!(!pin_valid("123456789012"));

    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    set_box(&db, &active_box("100")).await.unwrap();
    assert!(set_box_pin(&db, "100", "123456789012").await.unwrap());
    assert!(set_box_pin(&db, "100", "123").await.is_err());

    // «Lascia com'è»: la casella letta, con un altro campo cambiato.
    let mut kept = get_box(&db, "100").await.unwrap().unwrap();
    let merged = SecretInput::merge(Some(SecretInput::Keep), Some(&kept.pin)).unwrap();
    kept.pin = merged;
    kept.max_seconds = 300;
    set_box(&db, &kept).await.unwrap();
    let read = get_box(&db, "100").await.unwrap().unwrap();
    assert_eq!(read.pin.expose(), "123456789012");
    assert_eq!(read.max_seconds, 300);

    // Un PIN nuovo dal pannello segue la regola delle 4-10 cifre.
    let mut set = read.clone();
    set.pin = Secret::new("999999999999");
    assert!(matches!(
        set_box(&db, &set).await,
        Err(TelephonyError::InvalidValue(_))
    ));
}

/// Opzioni della casella con lo squillo predefinito.
fn fallbacks(
    on_no_answer: bool,
    on_busy: bool,
    on_unavailable: bool,
) -> yggdrasil_telephony::extension::VoicemailFallbacks {
    yggdrasil_telephony::extension::VoicemailFallbacks {
        on_no_answer,
        on_busy,
        on_unavailable,
        ..Default::default()
    }
}
