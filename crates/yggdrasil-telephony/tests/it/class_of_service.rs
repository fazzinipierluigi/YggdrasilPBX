use crate::common;

use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::{
    create_class_of_service, delete_class_of_service, find_class_of_service,
    list_classes_of_service, update_class_of_service,
};
use yggdrasil_telephony::extension::{
    Extension, MobileForward, MobileMode, clear_extension_pin, create_extension, find_extension,
    pin_hash, set_extension_options, set_extension_pin, validate_extension_options,
};
use yggdrasil_telephony::validation::validate_pin;

fn routes(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn base_extension() -> Extension {
    Extension {
        number: "100".into(),
        display_name: "Reception".into(),
        sip_username: "acme-100".into(),
        sip_password: "x".into(),
        outbound_caller_id: None,
        class_of_service: None,
        max_devices: 1,
        mobile: None,
        hot_desk: false,
        pin_hash: None,
        occupant: None,
        follow_me: None,
        can_record_sounds: false,
        vm_on_no_answer: true,
        vm_on_busy: true,
        vm_on_unavailable: true,
        vm_ring_s: 20,
        record_mode: Default::default(),
        record_on_demand: false,
        allowed_networks: Vec::new(),
        encryption: Default::default(),
        user_id: None,
        webrtc: None,
        // Fisso: l'ora corrente può contenere le cifre del PIN cercate dai test.
        created_at: DateTime::from_millis(0),
    }
}

#[tokio::test]
async fn class_crud_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let created = create_class_of_service(&db, "base", Some("Solo fisso"), &routes(&["fisso"]))
        .await
        .unwrap();
    assert_eq!(created.name, "base");
    let found = find_class_of_service(&db, "base").await.unwrap().unwrap();
    assert_eq!(found, created);
    assert!(find_class_of_service(&db, "altra").await.unwrap().is_none());

    create_class_of_service(&db, "aperta", None, &[])
        .await
        .unwrap();
    let names: Vec<_> = list_classes_of_service(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["aperta", "base"]);

    assert!(
        update_class_of_service(&db, "base", None, &routes(&["fisso", "mobile"]))
            .await
            .unwrap()
    );
    let updated = find_class_of_service(&db, "base").await.unwrap().unwrap();
    assert_eq!(updated.description, None);
    assert_eq!(updated.allowed_routes, ["fisso", "mobile"]);
    assert!(
        !update_class_of_service(&db, "nulla", None, &[])
            .await
            .unwrap()
    );

    assert!(delete_class_of_service(&db, "base").await.unwrap());
    assert!(!delete_class_of_service(&db, "base").await.unwrap());
    assert!(find_class_of_service(&db, "base").await.unwrap().is_none());
}

#[tokio::test]
async fn class_rejects_invalid_and_duplicate_names() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    for name in ["", "new", "con-trattino", "con spazio"] {
        assert!(
            matches!(
                create_class_of_service(&db, name, None, &[]).await,
                Err(TelephonyError::InvalidIdentifier(_))
            ),
            "{name}"
        );
    }
    assert!(matches!(
        create_class_of_service(&db, "base", None, &routes(&["no-valida"])).await,
        Err(TelephonyError::InvalidIdentifier(_))
    ));
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    assert!(matches!(
        create_class_of_service(&db, "base", None, &[]).await,
        Err(TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn delete_class_in_use_lists_extensions() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    for number in ["102", "100", "101"] {
        create_extension(&db, number, "x", "acme").await.unwrap();
    }
    for number in ["102", "100"] {
        set_extension_options(&db, number, Some("base"), 1, None, false)
            .await
            .unwrap();
    }

    match delete_class_of_service(&db, "base").await {
        Err(TelephonyError::InUse(users)) => {
            assert_eq!(users, ["extension 100", "extension 102"])
        }
        other => panic!("atteso InUse, ottenuto {other:?}"),
    }
    assert!(find_class_of_service(&db, "base").await.unwrap().is_some());

    set_extension_options(&db, "100", None, 1, None, false)
        .await
        .unwrap();
    set_extension_options(&db, "102", None, 1, None, false)
        .await
        .unwrap();
    assert!(delete_class_of_service(&db, "base").await.unwrap());
}

#[tokio::test]
async fn phase1_extension_document_reads_with_defaults() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<Document>("extensions")
        .insert_one(doc! {
            "_id": "100",
            "display_name": "Reception",
            "sip_username": "acme-100",
            "sip_password": "segreto",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();

    let extension = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(extension.max_devices, 1);
    assert!(!extension.hot_desk);
    assert_eq!(extension.class_of_service, None);
    assert_eq!(extension.mobile, None);
    assert_eq!(extension.pin_hash, None);
    assert_eq!(extension.occupant, None);
}

#[tokio::test]
async fn set_options_roundtrips_and_validates() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    create_extension(&db, "100", "x", "acme").await.unwrap();

    let mobile = MobileForward {
        number: "+393331234567".into(),
        mode: MobileMode::Together,
    };
    assert!(
        set_extension_options(&db, "100", Some("base"), 3, Some(&mobile), false)
            .await
            .unwrap()
    );
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.class_of_service.as_deref(), Some("base"));
    assert_eq!(found.max_devices, 3);
    assert_eq!(found.mobile, Some(mobile.clone()));

    // Classe inesistente, valori fuori range, interno assente.
    assert!(matches!(
        set_extension_options(&db, "100", Some("nulla"), 1, None, false).await,
        Err(TelephonyError::NotFound(_))
    ));
    assert!(matches!(
        set_extension_options(&db, "100", None, 6, None, false).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert!(
        !set_extension_options(&db, "999", None, 1, None, false)
            .await
            .unwrap()
    );
    // Nulla è cambiato dopo i rifiuti.
    assert_eq!(
        find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .max_devices,
        3
    );
}

#[tokio::test]
async fn pin_set_clear_and_hot_desk_rules() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "x", "acme").await.unwrap();
    create_extension(&db, "200", "postazione", "acme")
        .await
        .unwrap();

    assert!(matches!(
        set_extension_pin(&db, "acme", "100", "12a4").await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert!(set_extension_pin(&db, "acme", "100", "1234").await.unwrap());
    assert!(!set_extension_pin(&db, "acme", "999", "1234").await.unwrap());
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.pin_hash.unwrap(), pin_hash("acme", "100", "1234"));

    // Un interno con PIN non può diventare postazione.
    assert!(matches!(
        set_extension_options(&db, "100", None, 1, None, true).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert!(clear_extension_pin(&db, "100").await.unwrap());
    assert_eq!(
        find_extension(&db, "100").await.unwrap().unwrap().pin_hash,
        None
    );

    // Una postazione non può avere il PIN.
    assert!(
        set_extension_options(&db, "200", None, 1, None, true)
            .await
            .unwrap()
    );
    assert!(matches!(
        set_extension_pin(&db, "acme", "200", "1234").await,
        Err(TelephonyError::Conflict(_))
    ));
    assert!(find_extension(&db, "200").await.unwrap().unwrap().hot_desk);
}

#[test]
fn pin_hash_matches_asterisk_sha1() {
    assert_eq!(
        pin_hash("acme", "100", "1234"),
        "3463d0dc8199363194dc487939db542cdb27c130"
    );
}

#[test]
fn validate_pin_accepts_4_to_8_digits() {
    for pin in ["1234", "12345678"] {
        assert!(validate_pin(pin).is_ok(), "{pin}");
    }
    for pin in ["123", "123456789", "12a4", "", "12 4", "١٢٣٤"] {
        assert!(
            matches!(validate_pin(pin), Err(TelephonyError::InvalidValue(_))),
            "{pin}"
        );
    }
}

#[test]
fn validate_options_checks_devices_delay_and_mobile_number() {
    let ok = base_extension();
    assert!(validate_extension_options(&ok).is_ok());

    for devices in [1, 5] {
        let mut e = base_extension();
        e.max_devices = devices;
        assert!(validate_extension_options(&e).is_ok(), "{devices}");
    }
    for devices in [0, 6] {
        let mut e = base_extension();
        e.max_devices = devices;
        assert!(validate_extension_options(&e).is_err(), "{devices}");
    }

    let mobile = |number: &str, mode| MobileForward {
        number: number.into(),
        mode,
    };
    // Il «dopo» è un follow-me dalla migrazione 8: rifiutato a ogni ritardo.
    for seconds in [4, 5, 20, 60, 61] {
        let mut e = base_extension();
        e.mobile = Some(mobile("3331234567", MobileMode::After { seconds }));
        assert!(validate_extension_options(&e).is_err(), "{seconds}");
    }
    for number in ["", "33;31", "_X.", "12a", "333 123"] {
        let mut e = base_extension();
        e.mobile = Some(mobile(number, MobileMode::Together));
        assert!(validate_extension_options(&e).is_err(), "{number}");
    }
    let mut e = base_extension();
    e.mobile = Some(mobile("+393331234567", MobileMode::Together));
    assert!(validate_extension_options(&e).is_ok());
}

#[test]
fn validate_options_hot_desk_rules() {
    let mut e = base_extension();
    e.hot_desk = true;
    assert!(validate_extension_options(&e).is_ok());

    let mut with_pin = e.clone();
    with_pin.pin_hash = Some("ab".into());
    let mut with_mobile = e.clone();
    with_mobile.mobile = Some(MobileForward {
        number: "333".into(),
        mode: MobileMode::Together,
    });
    let mut with_devices = e.clone();
    with_devices.max_devices = 2;
    for bad in [with_pin, with_mobile, with_devices] {
        assert!(validate_extension_options(&bad).is_err());
    }
}

#[test]
fn mobile_mode_serde_shape() {
    let together = serde_json::to_value(MobileMode::Together).unwrap();
    assert_eq!(together, serde_json::json!({ "mode": "together" }));
    let after = serde_json::to_value(MobileMode::After { seconds: 30 }).unwrap();
    assert_eq!(after, serde_json::json!({ "mode": "after", "seconds": 30 }));
    let back: MobileMode = serde_json::from_value(after).unwrap();
    assert_eq!(back, MobileMode::After { seconds: 30 });
}

#[test]
fn extension_json_never_has_a_pin_field() {
    let mut e = base_extension();
    e.pin_hash = Some(pin_hash("acme", "100", "1234"));
    let json = serde_json::to_value(&e).unwrap();
    let object = json.as_object().unwrap();
    assert!(!object.contains_key("pin"));
    assert!(!json.to_string().contains("1234"));
}

#[test]
fn validate_options_hot_desk_and_pin_need_a_numeric_number() {
    let mut desk = base_extension();
    desk.number = "sala1".into();
    desk.hot_desk = true;
    assert!(matches!(
        validate_extension_options(&desk),
        Err(TelephonyError::InvalidValue(_))
    ));
    let mut with_pin = base_extension();
    with_pin.number = "mario".into();
    with_pin.pin_hash = Some(pin_hash("acme", "mario", "1234"));
    assert!(matches!(
        validate_extension_options(&with_pin),
        Err(TelephonyError::InvalidValue(_))
    ));
    // Senza PIN né postazione un numero con lettere resta valido.
    let mut plain = base_extension();
    plain.number = "mario".into();
    assert!(validate_extension_options(&plain).is_ok());
}

#[tokio::test]
async fn pin_and_hot_desk_refused_for_numbers_with_letters() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "mario", "Mario", "acme")
        .await
        .unwrap();

    assert!(matches!(
        set_extension_pin(&db, "acme", "mario", "1234").await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert!(matches!(
        set_extension_options(&db, "mario", None, 1, None, true).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    let found = find_extension(&db, "mario").await.unwrap().unwrap();
    assert!(found.pin_hash.is_none() && !found.hot_desk);
}
