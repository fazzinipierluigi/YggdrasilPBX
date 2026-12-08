use crate::error::AuthError;
use base64::Engine;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};
use yggdrasil_db::TenantSlug;

pub const TENANT_SESSIONS_COLLECTION: &str = "sessions";
pub const PLATFORM_SESSIONS_COLLECTION: &str = "platform_sessions";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    #[serde(rename = "_id")]
    pub token: String,
    pub subject_id: String,
    pub created_at: DateTime,
    pub expires_at: DateTime,
}

pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub async fn create_session(
    db: &Database,
    collection: &str,
    subject_id: &str,
    ttl: Duration,
) -> Result<Session, AuthError> {
    let session = Session {
        token: generate_token(),
        subject_id: subject_id.to_string(),
        created_at: DateTime::now(),
        expires_at: DateTime::from_system_time(SystemTime::now() + ttl),
    };
    db.collection::<Session>(collection)
        .insert_one(session.clone())
        .await?;
    Ok(session)
}

pub async fn validate_session(
    db: &Database,
    collection: &str,
    token: &str,
) -> Result<Option<Session>, AuthError> {
    let Some(session) = db
        .collection::<Session>(collection)
        .find_one(doc! { "_id": token })
        .await?
    else {
        return Ok(None);
    };
    if session.expires_at < DateTime::now() {
        return Ok(None);
    }
    Ok(Some(session))
}

pub async fn delete_session(db: &Database, collection: &str, token: &str) -> Result<(), AuthError> {
    db.collection::<Session>(collection)
        .delete_one(doc! { "_id": token })
        .await?;
    Ok(())
}

/// Cancella le sessioni del tenant dell'utente `user_id` (nel database
/// `tenant_db`), tranne quella `except_token` se indicata: dopo una
/// disattivazione o una reimpostazione della password si chiudono tutte, dopo
/// il cambio della propria password tutte tranne quella corrente.
/// Restituisce quante ne ha cancellate.
pub async fn delete_user_sessions(
    tenant_db: &Database,
    user_id: &str,
    except_token: Option<&str>,
) -> Result<u64, AuthError> {
    let mut filter = doc! { "subject_id": user_id };
    if let Some(token) = except_token {
        filter.insert("_id", doc! { "$ne": token });
    }
    let result = tenant_db
        .collection::<Session>(TENANT_SESSIONS_COLLECTION)
        .delete_many(filter)
        .await?;
    Ok(result.deleted_count)
}

/// Valore del cookie di sessione del tenant: `<slug>.<token>`. Lo slug dice
/// in quale database cercare il token anche senza il tenant nel percorso
/// (API v1). Il token (base64url) non contiene punti.
pub fn session_cookie_value(slug: &TenantSlug, token: &str) -> String {
    format!("{}.{token}", slug.as_str())
}

/// Valore del cookie di sessione → (slug, token). Divide sull'ultimo `.`
/// solo se la parte prima è uno slug valido; altrimenti è un cookie di
/// prima (solo il token): `(None, value)`.
pub fn split_session_cookie(value: &str) -> (Option<&str>, &str) {
    match value.rsplit_once('.') {
        Some((slug, token)) if TenantSlug::parse(slug).is_ok() => (Some(slug), token),
        _ => (None, value),
    }
}

/// Cancella tutte le sessioni web del tenant (collezione
/// [`TENANT_SESSIONS_COLLECTION`] del suo database): dopo un ripristino utenti
/// e ruoli possono essere cambiati. Restituisce quante ne ha cancellate.
pub async fn delete_all_sessions(tenant_db: &Database) -> Result<u64, AuthError> {
    let result = tenant_db
        .collection::<Session>(TENANT_SESSIONS_COLLECTION)
        .delete_many(doc! {})
        .await?;
    Ok(result.deleted_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_value_carries_the_slug() {
        let slug = TenantSlug::parse("acme").unwrap();
        let token = generate_token();
        let value = session_cookie_value(&slug, &token);
        assert_eq!(value, format!("acme.{token}"));
        assert_eq!(split_session_cookie(&value), (Some("acme"), token.as_str()));
    }

    #[test]
    fn legacy_value_has_no_slug() {
        let token = generate_token();
        assert_eq!(split_session_cookie(&token), (None, token.as_str()));
    }

    /// Una parte prima del punto che non è uno slug valido (maiuscole,
    /// riservato, vuota) lascia il valore intero come token.
    #[test]
    fn invalid_prefix_is_not_a_slug() {
        for value in ["Acme.token", "api.token", ".token", "a.b.c"] {
            assert_eq!(split_session_cookie(value), (None, value), "{value}");
        }
        assert_eq!(split_session_cookie("acme.x.token"), (None, "acme.x.token"));
    }
}
