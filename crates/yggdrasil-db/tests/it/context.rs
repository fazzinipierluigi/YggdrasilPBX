use crate::common;

use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn control_and_tenant_are_different_databases() {
    let mongo = common::start().await;

    let control = mongo.ctx.control();
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant = mongo.ctx.tenant(&slug);

    assert_eq!(control.name(), "yggdrasil_control");
    assert_eq!(tenant.name(), "tenant_acme");
}

#[tokio::test]
async fn tenant_handle_uses_prefixed_database_name() {
    let mongo = common::start().await;

    let slug = TenantSlug::parse("beta-corp").unwrap();
    let tenant = mongo.ctx.tenant(&slug);

    assert_eq!(tenant.name(), "tenant_beta-corp");
}
