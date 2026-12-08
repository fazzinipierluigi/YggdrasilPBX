use crate::common;

use mongodb::bson::{DateTime, doc};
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

fn beyond_max_duration_expiry() -> DateTime {
    // 25 ore nel futuro: oltre il limite massimo di 24 ore.
    DateTime::from_system_time(std::time::SystemTime::now() + Duration::from_secs(25 * 3600))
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

    // `activate_breakglass` ora rifiuta un `expires_at` nel passato (vedi
    // `activate_breakglass_rejects_expiry_in_the_past`), quindi per
    // verificare il comportamento di `is_elevated` su un grant scaduto
    // inseriamo direttamente un record già scaduto nella collection,
    // scavalcando la validazione di attivazione.
    let record = doc! {
        "activated_by": "operator",
        "elevated_user": "alice",
        "tenant_scope": slug.as_str(),
        "reason": "incident",
        "activated_at": past_expiry(),
        "expires_at": past_expiry(),
    };
    mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("breakglass_grants")
        .insert_one(record)
        .await
        .unwrap();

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

#[tokio::test]
async fn activate_breakglass_rejects_expiry_in_the_past() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: past_expiry(),
    };

    let result = activate_breakglass(&mongo.ctx, grant, false).await;

    assert!(matches!(
        result,
        Err(AclError::BreakglassInvalidDuration { max_hours: 24 })
    ));

    let count = mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("breakglass_grants")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert!(!is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}

#[tokio::test]
async fn activate_breakglass_rejects_expiry_beyond_max_duration() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: beyond_max_duration_expiry(),
    };

    let result = activate_breakglass(&mongo.ctx, grant, false).await;

    assert!(matches!(
        result,
        Err(AclError::BreakglassInvalidDuration { max_hours: 24 })
    ));

    let count = mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("breakglass_grants")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert!(!is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}

#[tokio::test]
async fn activate_breakglass_persists_activated_at_close_to_now() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let before = DateTime::now();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };

    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();
    let after = DateTime::now();

    let stored = mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("breakglass_grants")
        .find_one(doc! { "elevated_user": "alice" })
        .await
        .unwrap()
        .expect("il record breakglass deve essere stato persistito");

    let activated_at = stored
        .get("activated_at")
        .expect("il campo activated_at deve essere presente");
    let activated_at = match activated_at {
        mongodb::bson::Bson::DateTime(dt) => *dt,
        other => panic!("activated_at atteso come Bson::DateTime, trovato {other:?}"),
    };

    assert!(
        activated_at >= before && activated_at <= after,
        "activated_at ({activated_at:?}) deve essere compreso tra before ({before:?}) e after ({after:?})"
    );
}
