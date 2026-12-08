use crate::common;

use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::extension::{
    create_extension, delete_extension, find_extension, list_extensions, update_extension,
};

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let created = create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();

    let found = find_extension(&db, "100")
        .await
        .unwrap()
        .expect("deve esistere");
    assert_eq!(found.number, "100");
    assert_eq!(found.display_name, "Reception");
    assert_eq!(found.sip_username, "acme-100");
    assert_eq!(found.sip_password, created.sip_password);
    assert!(!found.sip_password.is_empty());
}

#[tokio::test]
async fn create_with_duplicate_number_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    let second = create_extension(&db, "100", "Altro", "acme").await;

    assert!(matches!(
        second,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn list_returns_all_extensions_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();

    let all = list_extensions(&db).await.unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn update_changes_display_name_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Vecchio", "acme")
        .await
        .unwrap();
    let updated = update_extension(&db, "100", "Nuovo").await.unwrap();

    assert!(updated);
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
}

#[tokio::test]
async fn update_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_extension(&db, "999", "Nuovo").await.unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_extension_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    let deleted = delete_extension(&db, "100").await.unwrap();

    assert!(deleted);
    assert!(find_extension(&db, "100").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let deleted = delete_extension(&db, "999").await.unwrap();

    assert!(!deleted);
}

#[tokio::test]
async fn create_with_injected_newline_in_number_fails_and_writes_nothing() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let malicious_number = "100\n[iniettata]";
    let result = create_extension(&db, malicious_number, "Reception", "acme").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
    ));
    assert!(
        find_extension(&db, malicious_number)
            .await
            .unwrap()
            .is_none()
    );
    assert!(list_extensions(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn create_fails_when_number_is_used_by_a_queue() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::queue::create_queue(
        &db,
        "600",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    )
    .await
    .unwrap();

    let result = create_extension(&db, "600", "Interno", "acme").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
    assert!(find_extension(&db, "600").await.unwrap().is_none());
}

#[tokio::test]
async fn destination_of_inbound_route_cannot_be_deleted() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_telephony::trunk::create_trunk(&db, "prov", "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::extension::create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::route::create_inbound_route(
        &db,
        "ingresso",
        "prov",
        "0612345678",
        &yggdrasil_telephony::route::Destination {
            kind: yggdrasil_telephony::route::DestinationKind::Extension,
            number: "100".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await
    .unwrap();

    assert!(matches!(
        yggdrasil_telephony::extension::delete_extension(&db, "100").await,
        Err(yggdrasil_telephony::TelephonyError::Conflict(_))
    ));

    yggdrasil_telephony::route::delete_inbound_route(&db, "ingresso")
        .await
        .unwrap();
    assert!(
        yggdrasil_telephony::extension::delete_extension(&db, "100")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn outbound_caller_id_is_validated_and_stored() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    assert_eq!(
        find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .outbound_caller_id,
        None
    );

    assert!(
        yggdrasil_telephony::extension::set_outbound_caller_id(&db, "100", Some("+390612345"))
            .await
            .unwrap()
    );
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.outbound_caller_id.as_deref(), Some("+390612345"));

    let rejected =
        yggdrasil_telephony::extension::set_outbound_caller_id(&db, "100", Some("1\n[x]")).await;
    assert!(matches!(
        rejected,
        Err(yggdrasil_telephony::TelephonyError::InvalidValue(_))
    ));

    assert!(
        yggdrasil_telephony::extension::set_outbound_caller_id(&db, "100", None)
            .await
            .unwrap()
    );
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.outbound_caller_id, None);
    assert!(
        !yggdrasil_telephony::extension::set_outbound_caller_id(&db, "999", None)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn regenerate_sip_password_changes_only_the_password() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let created = yggdrasil_telephony::extension::create_extension_with_caller_id(
        &db,
        "100",
        "Reception",
        "acme",
        Some("+390612345"),
    )
    .await
    .unwrap();

    let regenerated = yggdrasil_telephony::extension::regenerate_sip_password(&db, "100")
        .await
        .unwrap();

    assert_ne!(regenerated.sip_password, created.sip_password);
    assert!(regenerated.sip_password.len() >= 32);
    assert_eq!(regenerated.sip_username, "acme-100");
    assert_eq!(regenerated.display_name, "Reception");
    assert_eq!(
        regenerated.outbound_caller_id.as_deref(),
        Some("+390612345")
    );
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.sip_password, regenerated.sip_password);
    assert_eq!(found.sip_username, created.sip_username);
}

#[tokio::test]
async fn regenerate_sip_password_of_missing_extension_is_not_found() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let result = yggdrasil_telephony::extension::regenerate_sip_password(&db, "999").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::NotFound(_))
    ));
    assert!(list_extensions(&db).await.unwrap().is_empty());
}

#[test]
fn extension_debug_hides_secrets() {
    let doc = mongodb::bson::doc! {
        "_id": "101",
        "display_name": "Mario Rossi",
        "sip_username": "acme-101",
        "sip_password": "password-sip-segretissima",
        "pin_hash": "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3",
        "created_at": mongodb::bson::DateTime::now(),
    };
    let extension: yggdrasil_telephony::extension::Extension =
        mongodb::bson::from_document(doc).unwrap();
    let d = format!("{extension:?}");
    assert!(!d.contains("password-sip-segretissima"), "{d}");
    assert!(
        !d.contains("a94a8fe5ccb19ba61c4c0873d391e987982fbbd3"),
        "{d}"
    );
    assert!(
        d.contains("********") && d.contains("acme-101") && d.contains("Mario Rossi"),
        "{d}"
    );
}

// --- Fase 3, pezzo 4, Task 5: cifratura ---

use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{check_encryption, set_extension_encryption};
use yggdrasil_telephony::provisioning::Mac;
use yggdrasil_telephony::sip_tls::Encryption;

#[test]
fn encryption_needs_tls() {
    assert!(check_encryption(Encryption::Nessuna, false, &[]).is_ok());
    for e in [Encryption::Preferita, Encryption::Obbligatoria] {
        let error = check_encryption(e, false, &[]).unwrap_err();
        assert!(
            matches!(&error, TelephonyError::InvalidValue(m) if m == "Il SIP cifrato non è attivo sulla piattaforma")
        );
        assert!(check_encryption(e, true, &[]).is_ok());
    }
}

#[test]
fn encryption_refused_for_phone_without_secure_sip() {
    let mac = Mac::parse("805ec0aa1601").unwrap();
    let error =
        check_encryption(Encryption::Obbligatoria, true, std::slice::from_ref(&mac)).unwrap_err();
    assert!(error.to_string().contains(&mac.display()), "{error}");
    assert!(check_encryption(Encryption::Nessuna, true, &[mac]).is_ok());
}

#[tokio::test]
async fn input_without_encryption_keeps_it() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    assert!(
        set_extension_encryption(&db, "100", Some(Encryption::Preferita), false)
            .await
            .is_err()
    );
    assert!(
        set_extension_encryption(&db, "100", Some(Encryption::Preferita), true)
            .await
            .unwrap()
    );
    assert_eq!(
        find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .encryption,
        Encryption::Preferita
    );
    // Assente: tiene, anche con il TLS spento.
    assert!(
        set_extension_encryption(&db, "100", None, false)
            .await
            .unwrap()
    );
    assert_eq!(
        find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .encryption,
        Encryption::Preferita
    );
    assert!(
        !set_extension_encryption(&db, "999", None, true)
            .await
            .unwrap()
    );
}
