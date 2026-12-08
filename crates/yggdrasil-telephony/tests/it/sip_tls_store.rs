//! Archivio del SIP su TLS (Fase 3, pezzo 4, Task 5).

use crate::common;

use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{TenantSlug, TenantStatus, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::{create_extension, set_extension_encryption};
use yggdrasil_telephony::provisioning::{PhoneInput, Transport, Vendor, create_phone};
use yggdrasil_telephony::sip_tls::{
    ActiveCert, CertSource, Encryption, SipTlsConfig, SipTlsError, TenantTlsUse, TrunkTransport,
    load_sip_tls, save_sip_tls, tls_references,
};
use yggdrasil_telephony::trunk::{create_trunk, set_trunk_tls};

#[tokio::test]
async fn load_save_round_trip() {
    let mongo = common::start().await;
    let control = mongo.ctx.control();
    assert_eq!(
        load_sip_tls(&control).await.unwrap(),
        SipTlsConfig::default()
    );

    let config = SipTlsConfig {
        enabled: true,
        updated_at: Some(DateTime::from_millis(1_700_000_000_000)),
        updated_by: Some("admin".to_string()),
        active: Some(ActiveCert {
            fingerprint: "ab".repeat(32),
            short: "abababababababab".to_string(),
            source: CertSource::Dedicated,
            subject: "CN=pbx.example".to_string(),
            issuer: "CN=CA".to_string(),
            sans: vec!["pbx.example".to_string(), "10.0.0.1".to_string()],
            not_before: DateTime::from_millis(1_690_000_000_000),
            not_after: DateTime::from_millis(1_800_000_000_000),
            installed_at: DateTime::from_millis(1_700_000_001_000),
        }),
        last_error: Some(SipTlsError {
            at: DateTime::from_millis(1_700_000_002_000),
            message: "La chiave non corrisponde al certificato".to_string(),
        }),
    };
    save_sip_tls(&control, &config).await.unwrap();
    assert_eq!(load_sip_tls(&control).await.unwrap(), config);
    let raw = control
        .collection::<Document>("platform_config")
        .find_one(doc! { "_id": "sip_tls" })
        .await
        .unwrap()
        .unwrap();
    assert!(raw.get_bool("enabled").unwrap());

    // Una seconda scrittura sostituisce, non duplica.
    save_sip_tls(&control, &SipTlsConfig::default())
        .await
        .unwrap();
    assert_eq!(
        load_sip_tls(&control).await.unwrap(),
        SipTlsConfig::default()
    );
}

async fn add_tenant(mongo: &common::TestMongo, slug: &str, status: &str) -> mongodb::Database {
    mongo
        .ctx
        .control()
        .collection::<Document>("tenants")
        .insert_one(doc! {
            "_id": slug,
            "display_name": slug,
            "status": status,
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn tls_phone(mac: &str) -> PhoneInput {
    PhoneInput {
        mac: mac.to_string(),
        vendor: Vendor::Yealink,
        model: "T54W".to_string(),
        extension: None,
        transport: Transport::Tls,
        label: None,
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    }
}

#[tokio::test]
async fn references_cover_every_tenant() {
    let mongo = common::start().await;
    let client = mongodb::Client::with_uri_str(&mongo.uri).await.unwrap();
    let acme = add_tenant(&mongo, "acme", "active").await;
    let beta = add_tenant(&mongo, "beta", "suspended").await;
    let gamma = add_tenant(&mongo, "gamma", "active").await; // senza TLS
    let _ = &gamma;
    let _ = TenantStatus::Active;

    create_extension(&acme, "100", "A", "acme").await.unwrap();
    create_extension(&acme, "101", "B", "acme").await.unwrap();
    set_extension_encryption(&acme, "100", Some(Encryption::Preferita), true)
        .await
        .unwrap();
    create_phone(&acme, &tls_phone("805ec0aa1601"))
        .await
        .unwrap();
    create_trunk(&beta, "t", "T", "sip.provider.test", 5061, "u", "p")
        .await
        .unwrap();
    set_trunk_tls(
        &beta,
        "t",
        Some(TrunkTransport::Tls),
        Some(Encryption::Obbligatoria),
        true,
    )
    .await
    .unwrap();
    create_phone(&beta, &tls_phone("805ec0aa1602"))
        .await
        .unwrap();

    assert_eq!(
        tls_references(&client).await.unwrap(),
        vec![
            TenantTlsUse {
                tenant: "acme".into(),
                extensions: 1,
                phones: 1,
                trunks: 0
            },
            TenantTlsUse {
                tenant: "beta".into(),
                extensions: 0,
                phones: 1,
                trunks: 1
            },
        ]
    );
}

#[tokio::test]
async fn references_empty_when_unused() {
    let mongo = common::start().await;
    let client = mongodb::Client::with_uri_str(&mongo.uri).await.unwrap();
    let acme = add_tenant(&mongo, "acme", "active").await;
    assert!(tls_references(&client).await.unwrap().is_empty());
    create_extension(&acme, "100", "A", "acme").await.unwrap();
    assert!(tls_references(&client).await.unwrap().is_empty());
}
