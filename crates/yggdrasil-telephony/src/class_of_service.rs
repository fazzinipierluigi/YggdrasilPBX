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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ClassOfService {
    #[serde(rename = "_id")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Nomi delle rotte in uscita consentite.
    #[serde(default)]
    pub allowed_routes: Vec<String>,
    /// `DateTime` di BSON: nella v1 la risorsa non lo espone.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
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

/// Classe per le uscite esterne di un IVR, di un ring group o di una rotta
/// in entrata: obbligatoria se l'elemento ha un'uscita esterna (`external`
/// vero), senza predefinito (`ExternalClassRequired`); se c'è, deve
/// esistere (`NotFound`) anche quando non serve.
pub(crate) async fn check_external_class(
    db: &Database,
    external_class: Option<&str>,
    external: bool,
) -> Result<(), TelephonyError> {
    match external_class {
        Some(class) => {
            validate_identifier(class)?;
            if find_class_of_service(db, class).await?.is_none() {
                return Err(TelephonyError::NotFound(format!(
                    "la classe di servizio '{class}' non esiste"
                )));
            }
            Ok(())
        }
        None if external => Err(TelephonyError::ExternalClassRequired),
        None => Ok(()),
    }
}

/// Cancella la classe. `InUse` (con chi la usa: interni, e IVR, ring group
/// e rotte in entrata che la hanno come classe per le uscite esterne) se è
/// usata; `false` se non esiste.
pub async fn delete_class_of_service(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users =
        crate::references::uses(db, &crate::references::Ref::Class(name.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = db
        .collection::<ClassOfService>(CLASSES_OF_SERVICE_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
