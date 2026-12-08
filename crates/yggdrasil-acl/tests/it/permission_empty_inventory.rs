use crate::common;

use mongodb::bson::doc;
use yggdrasil_acl::{AclError, Level, Module, PermissionDeclaration, import_permissions};
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn rejects_empty_inventory_and_writes_nothing() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let result = import_permissions(&mongo.ctx, &slug, &[]).await;

    assert!(matches!(result, Err(AclError::EmptyPermissionInventory)));

    let count = mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 0,
        "un inventario vuoto non deve scrivere né cancellare nulla"
    );
}

#[tokio::test]
async fn rejects_empty_inventory_even_with_non_empty_additional() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("beta").unwrap();

    let additional = [PermissionDeclaration {
        module: Module::Cdr,
        level: Level::Lettura,
        operation: "reports.export",
        route: "static",
    }];

    let result = import_permissions(&mongo.ctx, &slug, &additional).await;

    assert!(
        matches!(result, Err(AclError::EmptyPermissionInventory)),
        "la guardia controlla solo l'inventario del binario, non `additional`"
    );
}

#[tokio::test]
async fn does_not_wipe_permissions_created_by_a_previous_non_empty_import() {
    // Scenario esatto del backlog: un binario che in passato linkava i crate
    // giusti ha già popolato la collezione; un redeploy con un bug (questo
    // binario di test, il cui inventario è vuoto per costruzione) non deve
    // cancellare silenziosamente quanto già presente.
    let mongo = common::start().await;
    let slug = TenantSlug::parse("gamma").unwrap();
    mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .insert_one(doc! {
            "_id": "preexisting.operation",
            "module": "Cdr",
            "level": "Lettura",
            "route": "static",
        })
        .await
        .unwrap();

    let result = import_permissions(&mongo.ctx, &slug, &[]).await;

    assert!(matches!(result, Err(AclError::EmptyPermissionInventory)));
    let count = mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "il permesso preesistente non deve essere cancellato dalla guardia"
    );
}
