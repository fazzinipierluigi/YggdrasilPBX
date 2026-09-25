mod common;

use mongodb::bson::DateTime;
use std::time::Duration;
use yggdrasil_acl::{
    AclError, BreakglassGrant, BreakglassScope, activate_breakglass, authorize_activation,
    is_elevated,
};
use yggdrasil_db::TenantSlug;

fn future_expiry() -> DateTime {
    DateTime::from_system_time(std::time::SystemTime::now() + Duration::from_secs(1800))
}

fn past_expiry() -> DateTime {
    DateTime::from_system_time(std::time::SystemTime::now() - Duration::from_secs(60))
}

#[test]
fn authorize_activation_allows_tenant_scope_always() {
    let slug = TenantSlug::parse("acme").unwrap();
    assert!(authorize_activation(&BreakglassScope::Tenant(slug), false).is_ok());
}

#[test]
fn authorize_activation_rejects_global_without_config_flag() {
    let result = authorize_activation(&BreakglassScope::Global, false);
    assert!(matches!(result, Err(AclError::BreakglassNotAuthorized)));
}

#[test]
fn authorize_activation_allows_global_with_config_flag() {
    assert!(authorize_activation(&BreakglassScope::Global, true).is_ok());
}

#[tokio::test]
async fn activate_breakglass_rejects_global_without_authorization() {
    let mongo = common::start().await;
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Global,
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };

    let result = activate_breakglass(&mongo.ctx, grant, false).await;

    assert!(matches!(result, Err(AclError::BreakglassNotAuthorized)));
}

#[tokio::test]
async fn is_elevated_is_true_within_window_for_matching_tenant() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();

    assert!(is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}

#[tokio::test]
async fn is_elevated_is_false_for_a_different_tenant() {
    let mongo = common::start().await;
    let slug_a = TenantSlug::parse("acme").unwrap();
    let slug_b = TenantSlug::parse("other").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug_a),
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();

    assert!(!is_elevated(&mongo.ctx, "alice", &slug_b).await.unwrap());
}

#[tokio::test]
async fn is_elevated_is_false_after_expiry() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: past_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();

    assert!(!is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}

#[tokio::test]
async fn is_elevated_is_true_for_any_tenant_with_global_scope() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Global,
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, true).await.unwrap();

    assert!(is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}
