//! Classi di servizio: insiemi di rotte in uscita che un interno può usare.
//! Un interno senza classe usa tutte le rotte. `allowed_routes` cita le rotte
//! per nome senza vincolo di esistenza: una rotta cancellata resta nell'elenco
//! e la generazione del dialplan la salta.

use crate::error::TelephonyError;
use crate::extension::EXTENSIONS_COLLECTION;
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

pub const CLASSES_OF_SERVICE_COLLECTION: &str = "classes_of_service";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassOfService {
    #[serde(rename = "_id")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Nomi delle rotte in uscita consentite.
    #[serde(default)]
    pub allowed_routes: Vec<String>,
    pub created_at: DateTime,
}

fn validate_routes(allowed_routes: &[String]) -> Result<(), TelephonyError> {
    allowed_routes
        .iter()
        .try_for_each(|route| validate_identifier(route))
}

pub async fn create_class_of_service(
    db: &Database,
    name: &str,
    description: Option<&str>,
    allowed_routes: &[String],
) -> Result<ClassOfService, TelephonyError> {
    validate_name(name)?;
    validate_routes(allowed_routes)?;
    let class = ClassOfService {
        name: name.to_string(),
        description: description.map(str::to_string),
        allowed_routes: allowed_routes.to_vec(),
        created_at: DateTime::now(),
    };
    db.collection::<ClassOfService>(CLASSES_OF_SERVICE_COLLECTION)
        .insert_one(class.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(class)
}

pub async fn find_class_of_service(
    db: &Database,
    name: &str,
) -> Result<Option<ClassOfService>, TelephonyError> {
    Ok(db
        .collection::<ClassOfService>(CLASSES_OF_SERVICE_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Classi in ordine alfabetico di nome.
pub async fn list_classes_of_service(db: &Database) -> Result<Vec<ClassOfService>, TelephonyError> {
    let mut cursor = db
        .collection::<ClassOfService>(CLASSES_OF_SERVICE_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(class) = cursor.try_next().await? {
        result.push(class);
    }
    Ok(result)
}

/// Sostituisce descrizione ed elenco delle rotte; il nome non cambia.
/// `false` se la classe non esiste.
pub async fn update_class_of_service(
    db: &Database,
    name: &str,
    description: Option<&str>,
    allowed_routes: &[String],
) -> Result<bool, TelephonyError> {
    validate_routes(allowed_routes)?;
    let result = db
        .collection::<ClassOfService>(CLASSES_OF_SERVICE_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "description": description,
                "allowed_routes": allowed_routes,
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Numeri degli interni che usano la classe, in ordine alfabetico.
pub async fn extensions_using_class(
    db: &Database,
    name: &str,
) -> Result<Vec<String>, TelephonyError> {
    let mut cursor = db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .find(doc! { "class_of_service": name })
        .sort(doc! { "_id": 1 })
        .await?;
    let mut numbers = Vec::new();
    while let Some(document) = cursor.try_next().await? {
        if let Ok(number) = document.get_str("_id") {
            numbers.push(number.to_string());
        }
    }
    Ok(numbers)
}

/// Cancella la classe. `ClassInUse` (con i numeri degli interni) se qualche
/// interno la usa; `false` se non esiste.
pub async fn delete_class_of_service(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users = extensions_using_class(db, name).await?;
    if !users.is_empty() {
        return Err(TelephonyError::ClassInUse(users));
    }
    let result = db
        .collection::<ClassOfService>(CLASSES_OF_SERVICE_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
