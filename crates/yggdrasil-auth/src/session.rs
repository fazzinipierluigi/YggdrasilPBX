use crate::error::AuthError;
use base64::Engine;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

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
