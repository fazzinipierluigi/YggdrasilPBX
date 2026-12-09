use crate::common;

use yggdrasil_acl::{
    GrantEntry, Level, Module, Role, assign_roles, get_assignment, resolve_effective_roles,
};
use yggdrasil_db::TenantSlug;

async fn insert_role(
    mongo: &common::TestMongo,
    tenant: &TenantSlug,
    slug: &str,
    module: Module,
    level: Level,
) {
    let coll = mongo.ctx.tenant(tenant).collection::<Role>("roles");
    coll.insert_one(Role {
        slug: slug.to_string(),
        name: slug.to_string(),
        description: None,
        priority: 10,
        is_system: false,
        grants: vec![GrantEntry { module, level }],
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn get_assignment_returns_none_when_absent() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let result = get_assignment(&mongo.ctx, &slug, "alice").await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn assign_roles_then_get_assignment_round_trips() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    assign_roles(&mongo.ctx, &slug, "alice", vec!["editor".to_string()])
        .await
        .unwrap();

    let result = get_assignment(&mongo.ctx, &slug, "alice")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.role_slugs, vec!["editor".to_string()]);
}

#[tokio::test]
async fn assign_roles_twice_replaces_the_set() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    assign_roles(&mongo.ctx, &slug, "alice", vec!["editor".to_string()])
        .await
        .unwrap();
    assign_roles(&mongo.ctx, &slug, "alice", vec!["viewer".to_string()])
        .await
        .unwrap();

    let result = get_assignment(&mongo.ctx, &slug, "alice")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.role_slugs, vec!["viewer".to_string()]);
}

#[tokio::test]
async fn resolve_effective_roles_returns_empty_when_unassigned() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice")
        .await
        .unwrap();

    assert!(roles.is_empty());
}

#[tokio::test]
async fn resolve_effective_roles_loads_assigned_role_documents() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    insert_role(
        &mongo,
        &slug,
        "editor",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    assign_roles(&mongo.ctx, &slug, "alice", vec!["editor".to_string()])
        .await
        .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice")
        .await
        .unwrap();

    assert_eq!(roles.len(), 1);
    assert_eq!(roles[0].slug, "editor");
    assert_eq!(roles[0].level_for(Module::Extensions), Level::Scrittura);
}

#[tokio::test]
async fn resolve_effective_roles_preserves_assignment_order_and_skips_missing() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    insert_role(&mongo, &slug, "a", Module::Extensions, Level::Lettura).await;
    insert_role(&mongo, &slug, "b", Module::Extensions, Level::Scrittura).await;
    assign_roles(
        &mongo.ctx,
        &slug,
        "alice",
        vec!["b".to_string(), "mancante".to_string(), "a".to_string()],
    )
    .await
    .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice")
        .await
        .unwrap();

    let slugs: Vec<&str> = roles.iter().map(|r| r.slug.as_str()).collect();
    assert_eq!(slugs, vec!["b", "a"]);
}

#[tokio::test]
async fn resolve_effective_roles_skips_role_slugs_that_no_longer_exist() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    assign_roles(&mongo.ctx, &slug, "alice", vec!["deleted-role".to_string()])
        .await
        .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice")
        .await
        .unwrap();

    assert!(roles.is_empty());
}

#[tokio::test]
async fn resolve_effective_roles_returns_empty_for_assignment_with_no_slugs() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    assign_roles(&mongo.ctx, &slug, "alice", vec![])
        .await
        .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice")
        .await
        .unwrap();

    assert!(roles.is_empty());
}

// Fissa il contratto attuale (decisione del pezzo 4): gli slug duplicati in
// `role_slugs` non vengono deduplicati, quindi il ruolo compare due volte,
// nello stesso ordine in cui è stato assegnato.
#[tokio::test]
async fn resolve_effective_roles_keeps_duplicate_slugs_as_assigned() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    insert_role(&mongo, &slug, "a", Module::Extensions, Level::Lettura).await;
    assign_roles(
        &mongo.ctx,
        &slug,
        "alice",
        vec!["a".to_string(), "a".to_string()],
    )
    .await
    .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice")
        .await
        .unwrap();

    let slugs: Vec<&str> = roles.iter().map(|r| r.slug.as_str()).collect();
    assert_eq!(slugs, vec!["a", "a"]);
}
