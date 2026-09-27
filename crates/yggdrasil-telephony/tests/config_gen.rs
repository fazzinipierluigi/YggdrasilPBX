mod common;

use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-test",
    steps: &[],
};

async fn make_active_tenant(mongo: &yggdrasil_db::MongoContext, slug: &str, display_name: &str) {
    provision_tenant(
        mongo,
        TenantSlug::parse(slug).unwrap(),
        display_name,
        &EMPTY_SET,
        &EMPTY_SET,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn generate_config_with_no_tenants_writes_empty_valid_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    assert!(tmp.path().join("pjsip.conf").is_file());
    assert!(tmp.path().join("extensions.conf").is_file());
    assert!(tmp.path().join("queues.conf").is_file());
}

#[tokio::test]
async fn generate_config_writes_qualified_pjsip_sections_for_extension() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("context = tenant-acme"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("[tenant-acme]"));
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
}

#[tokio::test]
async fn generate_config_isolates_same_extension_number_across_tenants() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "beta", "Beta").await;
    let acme_db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta_db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&acme_db, "100", "Acme 100").await.unwrap();
    create_extension(&beta_db, "100", "Beta 100").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[beta-100]"));
}

#[tokio::test]
async fn generate_config_writes_trunk_registration_sections() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(
        &db,
        "provider1",
        "Provider",
        "sip.provider.test",
        5060,
        "user1",
        "secret1",
    )
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-provider1]"));
    assert!(pjsip.contains("sip.provider.test"));
}

#[tokio::test]
async fn generate_config_writes_queue_section_and_dialplan_entry() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno").await.unwrap();
    create_queue(
        &db,
        "600",
        "Supporto",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues.contains("[acme-600]"));
    assert!(queues.contains("strategy = ringall"));
    assert!(queues.contains("member => PJSIP/acme-100"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 600,1,Queue(acme-600)"));
}
