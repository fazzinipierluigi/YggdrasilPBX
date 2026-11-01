use crate::error::AuthError;
use crate::password::hash_password;
use futures::future::BoxFuture;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

pub const USERS_COLLECTION: &str = "users";

/// Vista del percorso del registro chiamate scelta dall'utente.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathView {
    /// Linea temporale.
    #[default]
    Timeline,
    /// Tabella.
    Table,
}

impl PathView {
    /// Valore salvato nel documento utente, uguale alla rappresentazione serde.
    pub fn as_str(self) -> &'static str {
        match self {
            PathView::Timeline => "timeline",
            PathView::Table => "table",
        }
    }
}

#[cfg(test)]
mod path_view_tests {
    use super::PathView;
    use mongodb::bson::Bson;

    #[test]
    fn as_str_matches_serde_value() {
        for view in [PathView::Timeline, PathView::Table] {
            let serialized = mongodb::bson::to_bson(&view).unwrap();
            assert_eq!(serialized, Bson::String(view.as_str().to_string()));
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(rename = "_id")]
    pub user_id: String,
    pub display_name: String,
    pub username: String,
    pub email: Option<String>,
    pub password_hash: String,
    pub created_at: DateTime,
    /// Vista del percorso scelta dall'utente; `None` (campo assente o
    /// `null`) se segue il default del tenant. I documenti salvati quando la
    /// scelta era obbligatoria hanno il campo: restano la scelta dell'utente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdr_path_view: Option<PathView>,
}

fn create_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<User>(USERS_COLLECTION)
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
        db.collection::<User>(USERS_COLLECTION)
            .drop_index("username_1")
            .await?;
        Ok(())
    })
}

/// Prima della scelta facoltativa `create_user` scriveva sempre
/// `cdr_path_view: "timeline"` (era il default obbligatorio): quel valore non
/// è una scelta dell'utente. Lo toglie, così segue il default del tenant;
/// `"table"` resta, perché non era mai un default. Idempotente.
fn unset_legacy_timeline_path_view(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(USERS_COLLECTION)
            .update_many(
                doc! { "cdr_path_view": "timeline" },
                doc! { "$unset": { "cdr_path_view": "" } },
            )
            .await?;
        Ok(())
    })
}

/// Non c'è nulla da ripristinare: i valori tolti non erano scelte.
fn keep_path_view_unset(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

pub const USER_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-auth-users",
    steps: &[
        MigrationStep {
            version: 1,
            description: "indice unico su username",
            up: create_username_index,
            down: drop_username_index,
        },
        MigrationStep {
            version: 2,
            description: "toglie la vista del percorso \"timeline\" scritta come default obbligatorio",
            up: unset_legacy_timeline_path_view,
            down: keep_path_view_unset,
        },
    ],
};

pub async fn create_user(
    db: &Database,
    display_name: &str,
    username: &str,
    email: Option<&str>,
    plain_password: &str,
) -> Result<User, AuthError> {
    let password_hash = hash_password(plain_password)?;
    let user = User {
        user_id: uuid::Uuid::new_v4().to_string(),
        display_name: display_name.to_string(),
        username: username.to_string(),
        email: email.map(str::to_string),
        password_hash,
        created_at: DateTime::now(),
        cdr_path_view: None,
    };
    db.collection::<User>(USERS_COLLECTION)
        .insert_one(user.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                AuthError::UsernameTaken
            } else {
                AuthError::Db(error)
            }
        })?;
    Ok(user)
}

pub async fn find_user_by_username(
    db: &Database,
    username: &str,
) -> Result<Option<User>, AuthError> {
    Ok(db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "username": username })
        .await?)
}

/// Salva la vista del percorso preferita dall'utente. Restituisce `false`
/// se l'utente non esiste.
pub async fn set_cdr_path_view(
    db: &Database,
    user_id: &str,
    view: PathView,
) -> Result<bool, AuthError> {
    let result = db
        .collection::<User>(USERS_COLLECTION)
        .update_one(
            doc! { "_id": user_id },
            doc! { "$set": { "cdr_path_view": view.as_str() } },
        )
        .await?;
    Ok(result.matched_count == 1)
}

/// Toglie la scelta della vista del percorso: l'utente torna a seguire il
/// default del tenant. Restituisce `false` se l'utente non esiste.
pub async fn clear_cdr_path_view(db: &Database, user_id: &str) -> Result<bool, AuthError> {
    let result = db
        .collection::<User>(USERS_COLLECTION)
        .update_one(
            doc! { "_id": user_id },
            doc! { "$unset": { "cdr_path_view": "" } },
        )
        .await?;
    Ok(result.matched_count == 1)
}

/// Legge la vista del percorso scelta dall'utente: `None` se l'utente non
/// ha scelto (segue il default del tenant) o non esiste.
pub async fn cdr_path_view(db: &Database, user_id: &str) -> Result<Option<PathView>, AuthError> {
    Ok(db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": user_id })
        .await?
        .and_then(|user| user.cdr_path_view))
}
