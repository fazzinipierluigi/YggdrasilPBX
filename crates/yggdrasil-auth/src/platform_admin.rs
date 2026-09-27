use crate::error::AuthError;
use crate::password::hash_password;
use futures::future::BoxFuture;
use mongodb::bson::{DateTime, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

pub const PLATFORM_ADMINS_COLLECTION: &str = "platform_admins";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformAdmin {
    #[serde(rename = "_id")]
    pub admin_id: String,
    pub display_name: String,
    pub username: String,
    pub email: Option<String>,
    pub password_hash: String,
    pub created_at: DateTime,
}

fn create_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "username": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
            )
            .await?;
        Ok(())
    })
}

fn drop_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
            .drop_index("username_1")
            .await?;
        Ok(())
    })
}

pub const PLATFORM_ADMIN_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-auth-platform-admins",
    steps: &[MigrationStep {
        version: 1,
        description: "indice unico su username",
        up: create_username_index,
        down: drop_username_index,
    }],
};

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

pub async fn create_platform_admin(
    db: &Database,
    display_name: &str,
    username: &str,
    email: Option<&str>,
    plain_password: &str,
) -> Result<PlatformAdmin, AuthError> {
    let password_hash = hash_password(plain_password)?;
    let admin = PlatformAdmin {
        admin_id: uuid::Uuid::new_v4().to_string(),
        display_name: display_name.to_string(),
        username: username.to_string(),
        email: email.map(str::to_string),
        password_hash,
        created_at: DateTime::now(),
    };
    db.collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
        .insert_one(admin.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                AuthError::UsernameTaken
            } else {
                AuthError::Db(error)
            }
        })?;
    Ok(admin)
}

pub async fn find_platform_admin_by_username(
    db: &Database,
    username: &str,
) -> Result<Option<PlatformAdmin>, AuthError> {
    Ok(db
        .collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
        .find_one(doc! { "username": username })
        .await?)
}
