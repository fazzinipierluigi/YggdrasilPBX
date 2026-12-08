#[path = "it/common/mod.rs"]
mod common;

use mongodb::bson::doc;
use yggdrasil_acl::{Level, Module, PermissionDeclaration, import_permissions};
use yggdrasil_db::TenantSlug;

inventory::submit! {
    PermissionDeclaration {
        module: Module::Extensions,
        level: Level::Elenco,
        operation: "extensions.list",
        route: "GET /api/extensions",
    }
}

inventory::submit! {
    PermissionDeclaration {
        module: Module::Extensions,
        level: Level::Scrittura,
        operation: "extensions.delete",
        route: "DELETE /api/extensions/:id",
    }
}

#[tokio::test]
async fn import_creates_permissions_from_inventory() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let report = import_permissions(&mongo.ctx, &slug, &[]).await.unwrap();

    assert_eq!(report.created.len(), 2);
    assert!(report.created.contains(&"extensions.list".to_string()));
    assert!(report.created.contains(&"extensions.delete".to_string()));

    let count = mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn import_is_idempotent_on_second_call() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("beta").unwrap();

    import_permissions(&mongo.ctx, &slug, &[]).await.unwrap();
    let second = import_permissions(&mongo.ctx, &slug, &[]).await.unwrap();

    assert_eq!(second.created.len(), 0);
    assert_eq!(second.unchanged, 2);
}

#[tokio::test]
async fn import_includes_additional_static_permissions() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("gamma").unwrap();

    let additional = [PermissionDeclaration {
        module: Module::Cdr,
        level: Level::Lettura,
        operation: "reports.export",
        route: "static",
    }];

    let report = import_permissions(&mongo.ctx, &slug, &additional)
        .await
        .unwrap();

    assert!(report.created.contains(&"reports.export".to_string()));
}
