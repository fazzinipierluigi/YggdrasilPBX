use crate::error::TelephonyError;
use crate::validation::{validate_config_value, validate_identifier};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

pub const TRUNKS_COLLECTION: &str = "trunks";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trunk {
    #[serde(rename = "_id")]
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub created_at: DateTime,
}

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn create_trunk(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<Trunk, TelephonyError> {
    validate_identifier(name)?;
    validate_config_value(host)?;
    validate_config_value(username)?;
    validate_config_value(password)?;
    let trunk = Trunk {
        name: name.to_string(),
        display_name: display_name.to_string(),
        host: host.to_string(),
        port,
        username: username.to_string(),
        password: password.to_string(),
        created_at: DateTime::now(),
    };
    db.collection::<Trunk>(TRUNKS_COLLECTION)
        .insert_one(trunk.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(trunk)
}

pub async fn find_trunk(db: &Database, name: &str) -> Result<Option<Trunk>, TelephonyError> {
    Ok(db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

pub async fn list_trunks(db: &Database) -> Result<Vec<Trunk>, TelephonyError> {
    let mut cursor = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .find(doc! {})
        .await?;
    let mut result = Vec::new();
    while let Some(trunk) = cursor.try_next().await? {
        result.push(trunk);
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub async fn update_trunk(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<bool, TelephonyError> {
    validate_config_value(host)?;
    validate_config_value(username)?;
    validate_config_value(password)?;
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "display_name": display_name,
                "host": host,
                "port": port as i32,
                "username": username,
                "password": password,
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

pub async fn delete_trunk(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
