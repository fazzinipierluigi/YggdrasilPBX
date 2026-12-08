use crate::common;

use mongodb::bson::doc;
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn documents_in_one_tenant_are_invisible_from_another() {
    let mongo = common::start().await;
    let tenant_a = mongo.ctx.tenant(&TenantSlug::parse("tenant-a").unwrap());
    let tenant_b = mongo.ctx.tenant(&TenantSlug::parse("tenant-b").unwrap());

    tenant_a
        .collection::<mongodb::bson::Document>("secrets")
        .insert_one(doc! { "value": "solo-di-a" })
        .await
        .unwrap();

    let leaked = tenant_b
        .collection::<mongodb::bson::Document>("secrets")
        .find_one(doc! {})
        .await
        .unwrap();

    assert!(
        leaked.is_none(),
        "un documento inserito in tenant-a è visibile da tenant-b: tenant leak"
    );

    let visible_in_a = tenant_a
        .collection::<mongodb::bson::Document>("secrets")
        .find_one(doc! {})
        .await
        .unwrap();
    assert!(visible_in_a.is_some());
}
