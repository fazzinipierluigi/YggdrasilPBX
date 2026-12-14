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

/// Da dove viene l'identità dell'utente. Oggi solo locale (password nel
/// documento); l'enum resta aperto per LDAP e OIDC. Si salva come
/// `{"kind": "local"}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AuthSource {
    /// Password locale (argon2id in `password_hash`).
    #[default]
    Local,
}

fn default_active() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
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
    /// `false` per un utente disattivato: login rifiutato come con
    /// credenziali sbagliate, sessioni rifiutate. Assente nei documenti di
    /// prima della migrazione 3: attivo.
    #[serde(default = "default_active")]
    pub active: bool,
    /// Fonte dell'identità; assente nei documenti di prima: locale.
    #[serde(default)]
    pub auth_source: AuthSource,
    /// Password temporanea da cambiare: la sessione è limitata al cambio
    /// della password e al logout. Assente nei documenti di prima: `false`.
    #[serde(default)]
    pub must_change_password: bool,
    /// Ultima modifica del documento (assente prima della migrazione 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime>,
    /// Ultimo login riuscito; `None` se l'utente non è mai entrato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<DateTime>,
}

/// Senza `password_hash`: l'hash non deve finire nel log né nei messaggi di
/// errore dei test.
impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("User")
            .field("user_id", &self.user_id)
            .field("display_name", &self.display_name)
            .field("username", &self.username)
            .field("email", &self.email)
            .field("password_hash", &"<omesso>")
            .field("created_at", &self.created_at)
            .field("cdr_path_view", &self.cdr_path_view)
            .field("active", &self.active)
            .field("auth_source", &self.auth_source)
            .field("must_change_password", &self.must_change_password)
            .field("updated_at", &self.updated_at)
            .field("last_login_at", &self.last_login_at)
            .finish()
    }
}

#[cfg(test)]
mod debug_tests {
    use super::*;

    #[test]
    fn debug_omits_password_hash() {
        let user = User {
            user_id: "u1".into(),
            display_name: "Mario".into(),
            username: "mario".into(),
            email: None,
            password_hash: "$argon2id$segretissimo".into(),
            created_at: DateTime::now(),
            cdr_path_view: None,
            active: true,
            auth_source: AuthSource::Local,
            must_change_password: false,
            updated_at: None,
            last_login_at: None,
        };
        let text = format!("{user:?}");
        assert!(!text.contains("segretissimo"), "{text}");
        assert!(!text.contains("argon2id"), "{text}");
        assert!(text.contains("mario"));
    }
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

/// Migrazione 3: i campi nuovi sugli utenti esistenti, solo dove mancano
/// (un valore già scritto resta com'è): attivo, locale, senza obbligo di
/// cambio della password, `updated_at` uguale a `created_at`. Idempotente.
fn backfill_user_fields(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let users = db.collection::<Document>(USERS_COLLECTION);
        users
            .update_many(
                doc! { "active": { "$exists": false } },
                doc! { "$set": { "active": true } },
            )
            .await?;
        users
            .update_many(
                doc! { "auth_source": { "$exists": false } },
                doc! { "$set": { "auth_source": { "kind": "local" } } },
            )
            .await?;
        users
            .update_many(
                doc! { "must_change_password": { "$exists": false } },
                doc! { "$set": { "must_change_password": false } },
            )
            .await?;
        users
            .update_many(
                doc! { "updated_at": { "$exists": false } },
                vec![doc! { "$set": { "updated_at": "$created_at" } }],
            )
            .await?;
        Ok(())
    })
}

/// Il binario precedente ignora i campi nuovi: restano, così riapplicare la
/// migrazione non riattiva un utente disattivato né toglie un obbligo di
/// cambio della password.
fn keep_user_fields(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

/// Nome dell'indice unico sul nome delle applicazioni (migrazione 4).
const APPLICATION_NAME_INDEX: &str = "name_1";
/// Nome dell'indice dei token per applicazione (migrazione 4).
const APP_TOKEN_APP_INDEX: &str = "app_id_1";

/// Migrazione 4: collezioni delle applicazioni del tenant (nome unico) e dei
/// loro token (cercati per applicazione). Idempotente: creare un indice già
/// presente con le stesse opzioni non fa nulla.
fn create_application_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(crate::app_token::APPLICATIONS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "name": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(APPLICATION_NAME_INDEX.to_string())
                            .unique(true)
                            .build(),
                    )
                    .build(),
            )
            .await?;
        db.collection::<Document>(crate::app_token::APP_TOKENS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "app_id": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(APP_TOKEN_APP_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie i due indici; i documenti restano (il binario precedente non li
/// legge).
fn drop_application_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(crate::app_token::APPLICATIONS_COLLECTION)
            .drop_index(APPLICATION_NAME_INDEX)
            .await?;
        db.collection::<Document>(crate::app_token::APP_TOKENS_COLLECTION)
            .drop_index(APP_TOKEN_APP_INDEX)
            .await?;
        Ok(())
    })
}

/// Migrazione 5: webhook (cercati per applicazione) e consegne (registro per
/// webhook, ripresa all'avvio per stato, conteggio delle `pending` per
/// webhook, scadenza dopo 7 giorni).
/// Idempotente come la 4.
fn create_webhook_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    use crate::webhook::{
        DELIVERY_PENDING_INDEX, DELIVERY_REGISTRY_INDEX, DELIVERY_TTL_INDEX, DELIVERY_TTL_SECONDS,
        DELIVERY_WEBHOOK_STATUS_INDEX, WEBHOOK_APP_INDEX, WEBHOOK_DELIVERIES_COLLECTION,
        WEBHOOKS_COLLECTION,
    };
    Box::pin(async move {
        db.collection::<Document>(WEBHOOKS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "app_id": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(WEBHOOK_APP_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        let deliveries = db.collection::<Document>(WEBHOOK_DELIVERIES_COLLECTION);
        deliveries
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "webhook_id": 1, "created_at": -1, "_id": -1 })
                    .options(
                        IndexOptions::builder()
                            .name(DELIVERY_REGISTRY_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        deliveries
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "status": 1, "next_attempt_at": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(DELIVERY_PENDING_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        deliveries
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "webhook_id": 1, "status": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(DELIVERY_WEBHOOK_STATUS_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        deliveries
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "created_at": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(DELIVERY_TTL_INDEX.to_string())
                            .expire_after(std::time::Duration::from_secs(
                                DELIVERY_TTL_SECONDS.unsigned_abs(),
                            ))
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie i cinque indici; i documenti restano.
fn drop_webhook_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    use crate::webhook::{
        DELIVERY_PENDING_INDEX, DELIVERY_REGISTRY_INDEX, DELIVERY_TTL_INDEX,
        DELIVERY_WEBHOOK_STATUS_INDEX, WEBHOOK_APP_INDEX, WEBHOOK_DELIVERIES_COLLECTION,
        WEBHOOKS_COLLECTION,
    };
    Box::pin(async move {
        db.collection::<Document>(WEBHOOKS_COLLECTION)
            .drop_index(WEBHOOK_APP_INDEX)
            .await?;
        let deliveries = db.collection::<Document>(WEBHOOK_DELIVERIES_COLLECTION);
        for name in [
            DELIVERY_REGISTRY_INDEX,
            DELIVERY_PENDING_INDEX,
            DELIVERY_WEBHOOK_STATUS_INDEX,
            DELIVERY_TTL_INDEX,
        ] {
            deliveries.drop_index(name).await?;
        }
        Ok(())
    })
}

/// Migrazione 6: token personali (elenco dell'utente e conteggio, elenco del
/// tenant, dal più recente). Idempotente come la 4.
fn create_personal_token_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    use crate::personal_token::{
        PERSONAL_TOKEN_TENANT_INDEX, PERSONAL_TOKEN_USER_INDEX, PERSONAL_TOKENS_COLLECTION,
    };
    Box::pin(async move {
        let tokens = db.collection::<Document>(PERSONAL_TOKENS_COLLECTION);
        tokens
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "user_id": 1, "created_at": -1, "_id": -1 })
                    .options(
                        IndexOptions::builder()
                            .name(PERSONAL_TOKEN_USER_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        tokens
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "created_at": -1, "_id": -1 })
                    .options(
                        IndexOptions::builder()
                            .name(PERSONAL_TOKEN_TENANT_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie i due indici; i documenti restano.
fn drop_personal_token_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    use crate::personal_token::{
        PERSONAL_TOKEN_TENANT_INDEX, PERSONAL_TOKEN_USER_INDEX, PERSONAL_TOKENS_COLLECTION,
    };
    Box::pin(async move {
        let tokens = db.collection::<Document>(PERSONAL_TOKENS_COLLECTION);
        for name in [PERSONAL_TOKEN_USER_INDEX, PERSONAL_TOKEN_TENANT_INDEX] {
            tokens.drop_index(name).await?;
        }
        Ok(())
    })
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
        MigrationStep {
            version: 3,
            description: "utenti attivi, locali, senza obbligo di cambio della password",
            up: backfill_user_fields,
            down: keep_user_fields,
        },
        MigrationStep {
            version: 4,
            description: "applicazioni (nome unico) e token delle applicazioni (per applicazione)",
            up: create_application_indexes,
            down: drop_application_indexes,
        },
        MigrationStep {
            version: 5,
            description: "webhook (per applicazione) e consegne dei webhook (registro, ripresa, scadenza)",
            up: create_webhook_indexes,
            down: drop_webhook_indexes,
        },
        MigrationStep {
            version: 6,
            description: "token personali (indici per utente e per tenant)",
            up: create_personal_token_indexes,
            down: drop_personal_token_indexes,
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
    let created_at = DateTime::now();
    let user = User {
        user_id: uuid::Uuid::new_v4().to_string(),
        display_name: display_name.to_string(),
        username: username.to_string(),
        email: email.map(str::to_string),
        password_hash,
        created_at,
        cdr_path_view: None,
        active: true,
        auth_source: AuthSource::Local,
        must_change_password: false,
        updated_at: Some(created_at),
        last_login_at: None,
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

pub async fn find_user_by_id(db: &Database, user_id: &str) -> Result<Option<User>, AuthError> {
    Ok(db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": user_id })
        .await?)
}

/// Scrive l'ora dell'ultimo login riuscito dell'utente.
pub async fn set_last_login_at(db: &Database, user_id: &str) -> Result<(), AuthError> {
    db.collection::<User>(USERS_COLLECTION)
        .update_one(
            doc! { "_id": user_id },
            doc! { "$set": { "last_login_at": DateTime::now() } },
        )
        .await?;
    Ok(())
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
