use crate::common;

use mongodb::bson::{DateTime, doc};
use yggdrasil_auth::bootstrap::is_platform_bootstrapped;
use yggdrasil_auth::platform_admin::{PLATFORM_ADMIN_MIGRATIONS, create_platform_admin};
use yggdrasil_auth::user::{USER_MIGRATIONS, create_user};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};

fn valid_platform_config_document() -> mongodb::bson::Document {
    let key_bytes = [0u8; 32];
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, key_bytes);

    doc! {
        "_id": "asterisk",
        "data_dir": "/var/lib/yggdrasil",
        "config_dir": "/etc/yggdrasil/asterisk",
        "download_url": "https://example.invalid/asterisk.tar.gz",
        "public_keys": [key_b64],
        "version": "22.0.1",
        "ari_port": 8088i32,
        "ari_username": "yggdrasil",
        "ari_password": "changeme",
        "health_check_interval_secs": 5i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    }
}

#[tokio::test]
async fn empty_database_is_not_bootstrapped() {
    let mongo = common::start().await;

    assert!(!is_platform_bootstrapped(&mongo.ctx).await.unwrap());
}

#[tokio::test]
async fn missing_platform_admin_is_not_bootstrapped() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let tenant_db = mongo.ctx.tenant(&slug);
    apply_pending(&tenant_db, &USER_MIGRATIONS).await.unwrap();
    create_user(&tenant_db, "Admin", "admin", None, "password123")
        .await
        .unwrap();
    mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(valid_platform_config_document())
        .await
        .unwrap();

    assert!(!is_platform_bootstrapped(&mongo.ctx).await.unwrap());
}

#[tokio::test]
async fn all_four_conditions_satisfied_is_bootstrapped() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let tenant_db = mongo.ctx.tenant(&slug);
    apply_pending(&tenant_db, &USER_MIGRATIONS).await.unwrap();
    create_user(&tenant_db, "Admin", "admin", None, "password123")
        .await
        .unwrap();
    let control_db = mongo.ctx.control();
    apply_pending(&control_db, &PLATFORM_ADMIN_MIGRATIONS)
        .await
        .unwrap();
    create_platform_admin(&control_db, "Root", "root", None, "password123")
        .await
        .unwrap();
    control_db
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(valid_platform_config_document())
        .await
        .unwrap();

    assert!(is_platform_bootstrapped(&mongo.ctx).await.unwrap());
}
