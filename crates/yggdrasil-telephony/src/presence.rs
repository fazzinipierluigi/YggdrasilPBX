//! Presenza dell'interno: copia del non disturbare e stato manuale. Vedi
//! `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`, §6.1
//! e §11.1.
//!
//! Per l'instradamento fa fede AstDB (`ygg/{slug}/dnd/{n}`, scritta solo dal
//! dialplan); il documento `presence` ne è la copia, con il momento e
//! l'origine dell'ultimo cambio, per API, pannello, TUI ed eventi senza
//! leggere Asterisk. Lo stato manuale (`status`) vive solo qui.
//!
//! Documento assente = `dnd: false`, `status: available`: le scritture che
//! riportano un interno ai valori predefiniti senza documento non ne creano
//! uno.

use crate::error::TelephonyError;
use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde::{Deserialize, Serialize};

/// Collezione della presenza nel database del tenant, `_id` = interno.
pub const PRESENCE_COLLECTION: &str = "presence";

/// Stato manuale dell'interno, scelto dall'utente.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatus {
    #[default]
    Available,
    Away,
    Meeting,
    Break,
    OutOfOffice,
}

impl PresenceStatus {
    /// Tutti gli stati, nell'ordine delle scelte.
    pub const ALL: [PresenceStatus; 5] = [
        PresenceStatus::Available,
        PresenceStatus::Away,
        PresenceStatus::Meeting,
        PresenceStatus::Break,
        PresenceStatus::OutOfOffice,
    ];

    /// Nome nel documento e nell'API.
    pub fn as_str(self) -> &'static str {
        match self {
            PresenceStatus::Available => "available",
            PresenceStatus::Away => "away",
            PresenceStatus::Meeting => "meeting",
            PresenceStatus::Break => "break",
            PresenceStatus::OutOfOffice => "out_of_office",
        }
    }

    pub fn label_it(self) -> &'static str {
        match self {
            PresenceStatus::Available => "Disponibile",
            PresenceStatus::Away => "Assente",
            PresenceStatus::Meeting => "In riunione",
            PresenceStatus::Break => "In pausa",
            PresenceStatus::OutOfOffice => "Fuori ufficio",
        }
    }
}

/// Origine di un cambio del non disturbare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceSource {
    Phone,
    Api,
    Panel,
    Tui,
    Sync,
}

impl PresenceSource {
    /// Tutte le origini.
    pub const ALL: [PresenceSource; 5] = [
        PresenceSource::Phone,
        PresenceSource::Api,
        PresenceSource::Panel,
        PresenceSource::Tui,
        PresenceSource::Sync,
    ];

    /// Nome nel documento, negli eventi del dialplan (`source`, `YGG_SRC`)
    /// e nell'API.
    pub fn as_str(self) -> &'static str {
        match self {
            PresenceSource::Phone => "phone",
            PresenceSource::Api => "api",
            PresenceSource::Panel => "panel",
            PresenceSource::Tui => "tui",
            PresenceSource::Sync => "sync",
        }
    }

    /// L'origine dal nome; `None` se sconosciuto.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|source| source.as_str() == value)
    }

    /// Testo dopo «cambiato …» nel pannello e nella TUI.
    pub fn label_it(self) -> &'static str {
        match self {
            PresenceSource::Phone => "dal telefono",
            PresenceSource::Api => "dall'API",
            PresenceSource::Panel => "dal pannello",
            PresenceSource::Tui => "dalla TUI",
            PresenceSource::Sync => "riallineamento",
        }
    }
}

/// Documento della collezione [`PRESENCE_COLLECTION`]. I campi mancanti
/// valgono i predefiniti: un documento creato da una sola delle due
/// scritture resta leggibile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceDoc {
    #[serde(rename = "_id")]
    pub extension: String,
    #[serde(default)]
    pub dnd: bool,
    #[serde(default)]
    pub dnd_changed_at: Option<DateTime>,
    #[serde(default)]
    pub dnd_source: Option<PresenceSource>,
    #[serde(default)]
    pub status: PresenceStatus,
    #[serde(default)]
    pub status_changed_at: Option<DateTime>,
}

impl PresenceDoc {
    /// Presenza dell'interno senza documento: non disturbare spento, stato
    /// `available`, mai cambiati.
    pub fn new(extension: &str) -> Self {
        Self {
            extension: extension.to_string(),
            dnd: false,
            dnd_changed_at: None,
            dnd_source: None,
            status: PresenceStatus::default(),
            status_changed_at: None,
        }
    }
}

fn collection(db: &Database) -> mongodb::Collection<PresenceDoc> {
    db.collection(PRESENCE_COLLECTION)
}

/// Presenza dell'interno; i valori predefiniti se non ha un documento.
pub async fn get(db: &Database, extension: &str) -> Result<PresenceDoc, TelephonyError> {
    Ok(collection(db)
        .find_one(doc! { "_id": extension })
        .await?
        .unwrap_or_else(|| PresenceDoc::new(extension)))
}

/// Documenti in ordine di `_id` (il numero dell'interno), dopo `after` se
/// dato, al più `limit`. Solo gli interni che hanno un documento: chi
/// compone l'elenco completo aggiunge gli altri con [`PresenceDoc::new`].
pub async fn list(
    db: &Database,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<PresenceDoc>, TelephonyError> {
    let filter = match after {
        Some(after) => doc! { "_id": { "$gt": after } },
        None => doc! {},
    };
    Ok(collection(db)
        .find(filter)
        .sort(doc! { "_id": 1 })
        .limit(i64::from(limit))
        .await?
        .try_collect()
        .await?)
}

/// Scrive `field` = `value` (più `extra`) solo se cambia; `default` dice se
/// `value` è il valore predefinito, che senza documento non ne crea uno.
/// `true` se il valore è cambiato.
async fn set_if_changed(
    db: &Database,
    extension: &str,
    field: &str,
    value: mongodb::bson::Bson,
    default: bool,
    set: Document,
    on_insert: Document,
) -> Result<bool, TelephonyError> {
    let presence = db.collection::<Document>(PRESENCE_COLLECTION);
    if default {
        // Il predefinito vale anche per il campo assente: si scrive solo su
        // un documento che ha il campo con un altro valore.
        let result = presence
            .update_one(
                doc! { "_id": extension, field: { "$exists": true, "$ne": value } },
                doc! { "$set": set },
            )
            .await?;
        return Ok(result.modified_count > 0);
    }
    // Il campo assente vale il predefinito, quindi `$ne` lo prende. Se il
    // documento c'è già con lo stesso valore il filtro non lo trova e
    // l'upsert prova a crearne uno con lo stesso `_id`: chiave duplicata.
    // La stessa chiave duplicata viene da due upsert concorrenti sul primo
    // documento (per esempio `dnd` e `status`): l'altro l'ha appena creato.
    // Si ripete allora una volta senza upsert, che distingue i due casi.
    let filter = doc! { "_id": extension, field: { "$ne": value } };
    let result = presence
        .update_one(
            filter.clone(),
            doc! { "$set": set.clone(), "$setOnInsert": on_insert },
        )
        .upsert(true)
        .await;
    match result {
        Ok(result) => Ok(result.modified_count > 0 || result.upserted_id.is_some()),
        Err(error) if yggdrasil_db::is_duplicate_key_error(&error) => {
            let retried = presence.update_one(filter, doc! { "$set": set }).await?;
            Ok(retried.modified_count > 0)
        }
        Err(error) => Err(error.into()),
    }
}

/// Copia del non disturbare: scrive `dnd`, il momento `at` e l'origine solo
/// se il valore cambia. `true` se è cambiato.
pub async fn set_dnd_copy(
    db: &Database,
    extension: &str,
    dnd: bool,
    source: PresenceSource,
    at: DateTime,
) -> Result<bool, TelephonyError> {
    set_if_changed(
        db,
        extension,
        "dnd",
        dnd.into(),
        !dnd,
        doc! { "dnd": dnd, "dnd_changed_at": at, "dnd_source": source.as_str() },
        doc! { "status": PresenceStatus::default().as_str() },
    )
    .await
}

/// Stato manuale: scrive `status` e il momento `at` solo se cambia. `true`
/// se è cambiato.
pub async fn set_status(
    db: &Database,
    extension: &str,
    status: PresenceStatus,
    at: DateTime,
) -> Result<bool, TelephonyError> {
    set_if_changed(
        db,
        extension,
        "status",
        status.as_str().into(),
        status == PresenceStatus::default(),
        doc! { "status": status.as_str(), "status_changed_at": at },
        doc! { "dnd": false },
    )
    .await
}

/// Cancella il documento dell'interno; `false` se non c'era.
pub async fn delete(db: &Database, extension: &str) -> Result<bool, TelephonyError> {
    let result = collection(db).delete_one(doc! { "_id": extension }).await?;
    Ok(result.deleted_count > 0)
}
