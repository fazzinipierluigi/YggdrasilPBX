//! Impostazioni della directory, elenchi dal database e accesso registrato
//! sul telefono. Rubrica e personali si leggono **solo** con
//! `ContactStore::shared` e `ContactStore::personal` (regola del pezzo).

use mongodb::Database;
use mongodb::bson::{Bson, DateTime, Document, doc, to_bson};
use serde::Serialize;

use super::content::{contact_entry, extension_entries, merge, merge_items};
use super::{
    DIRECTORY_SETTINGS_ID, DirectoryEntry, DirectoryFormat, DirectoryList, DirectoryQuery,
    DirectorySettings, LastDirectory, LastPersonal, MAX_ENTRIES_MAX, MAX_ENTRIES_MIN, MAX_QUERY,
    OUTSIDE_PREFIX_MAX, REFRESH_MIN_MAX, REFRESH_MIN_MIN, SEARCH_RESULTS,
};
use crate::TelephonyError;
use crate::contacts::{ContactStore, FieldError, linked_user, load_personal_settings};
use crate::extension::{find_extension, list_extensions};
use crate::provisioning::{
    FETCH_WRITE_EVERY_S, Mac, PHONES_COLLECTION, PROVISIONING_COLLECTION, Phone,
};

/// Elenchi costruiti per una richiesta.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Built {
    /// Voci nell'ordine del formato, dopo limite e ricerca.
    pub entries: Vec<DirectoryEntry>,
    /// Il limite ha tagliato qualcosa.
    pub truncated: bool,
    /// Voci dell'elenco «personali» fra `entries` (per `last_personal`).
    pub personal: usize,
}

/// Controlla le impostazioni (spec §10.1); l'errore porta il campo.
pub fn validate_directory_settings(settings: &DirectorySettings) -> Result<(), FieldError> {
    let error = |field: &'static str, message: String| Err(FieldError { field, message });
    if !(MAX_ENTRIES_MIN..=MAX_ENTRIES_MAX).contains(&settings.max_entries) {
        return error(
            "max_entries",
            format!("Le voci vanno da {MAX_ENTRIES_MIN} a {MAX_ENTRIES_MAX}"),
        );
    }
    if !(REFRESH_MIN_MIN..=REFRESH_MIN_MAX).contains(&settings.refresh_min) {
        return error(
            "refresh_min",
            format!("L'intervallo va da {REFRESH_MIN_MIN} a {REFRESH_MIN_MAX} minuti"),
        );
    }
    let prefix = &settings.outside_prefix;
    if prefix.len() > OUTSIDE_PREFIX_MAX || !prefix.chars().all(|c| c.is_ascii_digit()) {
        return error(
            "outside_prefix",
            format!("Il prefisso per l'esterno ha al massimo {OUTSIDE_PREFIX_MAX} cifre"),
        );
    }
    let any_list = DirectoryList::ALL
        .into_iter()
        .any(|list| settings.list_enabled(list));
    if settings.enabled && !any_list {
        return error("enabled", "Scegli almeno un elenco".to_string());
    }
    Ok(())
}

/// Impostazioni del tenant; documento assente: i predefiniti.
pub async fn load_directory_settings(db: &Database) -> Result<DirectorySettings, TelephonyError> {
    Ok(db
        .collection::<DirectorySettings>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
        .await?
        .unwrap_or_default())
}

/// Valida e salva le impostazioni (`updated_at`, `updated_by` = `by`).
pub async fn save_directory_settings(
    db: &Database,
    settings: &DirectorySettings,
    by: &str,
) -> Result<(), TelephonyError> {
    validate_directory_settings(settings)
        .map_err(|error| TelephonyError::InvalidValue(error.message))?;
    let saved = DirectorySettings {
        updated_at: Some(DateTime::now()),
        updated_by: Some(by.to_string()),
        ..settings.clone()
    };
    let mut document = mongodb::bson::to_document(&saved)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    document.insert("_id", DIRECTORY_SETTINGS_ID);
    db.collection::<Document>(PROVISIONING_COLLECTION)
        .replace_one(doc! { "_id": DIRECTORY_SETTINGS_ID }, document)
        .upsert(true)
        .await?;
    Ok(())
}

fn to_bson_value<T: Serialize>(value: &T) -> Result<Bson, TelephonyError> {
    to_bson(value).map_err(|error| TelephonyError::InvalidValue(error.to_string()))
}

/// Scrive `field` sul telefono solo se manca, se è più vecchio di
/// [`FETCH_WRITE_EVERY_S`] o se uno dei campi `changed` è diverso (regola di
/// `record_fetch`). Un solo aggiornamento condizionato; telefono assente:
/// niente.
async fn record_throttled(
    db: &Database,
    mac: &Mac,
    field: &str,
    at: DateTime,
    changed: &[(&str, &str)],
    value: Bson,
) -> Result<(), TelephonyError> {
    let cutoff = DateTime::from_millis(at.timestamp_millis() - FETCH_WRITE_EVERY_S * 1000);
    let mut any = vec![
        doc! { field: Bson::Null },
        doc! { format!("{field}.at"): { "$lte": cutoff } },
    ];
    for (name, current) in changed {
        any.push(doc! { format!("{field}.{name}"): { "$ne": *current } });
    }
    db.collection::<Document>(PHONES_COLLECTION)
        .update_one(
            doc! { "_id": mac.as_str(), "$or": any },
            doc! { "$set": { field: value } },
        )
        .await?;
    Ok(())
}

/// Annota `last_directory` sul telefono, al più una volta al minuto salvo
/// IP o formato cambiati (regola di `last_fetch`).
pub async fn record_directory(
    db: &Database,
    mac: &Mac,
    last: &LastDirectory,
) -> Result<(), TelephonyError> {
    record_throttled(
        db,
        mac,
        "last_directory",
        last.at,
        &[("ip", &last.ip), ("format", &last.format)],
        to_bson_value(last)?,
    )
    .await
}

/// Annota `last_personal` sul telefono (solo con personali serviti non
/// vuoti), con la stessa frequenza di [`record_directory`].
pub async fn record_personal(
    db: &Database,
    mac: &Mac,
    last: &LastPersonal,
) -> Result<(), TelephonyError> {
    record_throttled(
        db,
        mac,
        "last_personal",
        last.at,
        &[("ip", &last.ip), ("user_id", &last.user_id)],
        to_bson_value(last)?,
    )
    .await
}

/// Ultimo scaricamento dei contatti personali di `user_id` da un telefono
/// (`last_personal` più recente con quel `user_id`, spec §8.6); solo per
/// `GET /me` dell'utente stesso.
pub async fn last_personal_of(
    db: &Database,
    user_id: &str,
) -> Result<Option<LastPersonal>, TelephonyError> {
    let found = db
        .collection::<Document>(PHONES_COLLECTION)
        .find_one(doc! { "last_personal.user_id": user_id })
        .sort(doc! { "last_personal.at": -1 })
        .projection(doc! { "last_personal": 1 })
        .await?;
    let Some(last) = found
        .as_ref()
        .and_then(|d| d.get_document("last_personal").ok())
    else {
        return Ok(None);
    };
    Ok(mongodb::bson::from_document(last.clone()).ok())
}

/// Proprietario dei personali del telefono (condizioni 2-4 della spec
/// §8.1): linea 1 non postazione, interno legato a un utente esistente con
/// la scelta accesa; altrimenti `None`.
pub async fn personal_owner(
    db: &Database,
    phone: &Phone,
) -> Result<Option<String>, TelephonyError> {
    let Some(number) = phone.extension.as_deref() else {
        return Ok(None);
    };
    let Some(extension) = find_extension(db, number).await? else {
        return Ok(None);
    };
    if extension.hot_desk {
        return Ok(None);
    }
    let Some(user) = linked_user(db, number).await? else {
        return Ok(None);
    };
    let settings = load_personal_settings(db, &user).await?;
    Ok(settings.phone_directory.then_some(user))
}

/// Costruisce gli elenchi del formato per la richiesta. `owner` è
/// [`personal_owner`] già filtrato per canale e tenant; `country` il Paese
/// del tenant per il numero da comporre.
pub async fn build_lists(
    db: &Database,
    settings: &DirectorySettings,
    phone: &Phone,
    owner: Option<&str>,
    format: DirectoryFormat,
    query: &DirectoryQuery,
    country: &str,
) -> Result<Built, TelephonyError> {
    // Il telefono serve solo a chi chiama (proprietario già scelto).
    let _ = phone;
    let lists: Vec<DirectoryList> = format_lists(format, query)
        .into_iter()
        .filter(|list| settings.list_enabled(*list))
        .collect();
    if lists.is_empty() {
        return Ok(Built::default());
    }
    let q = searchable(format)
        .then(|| query.q.as_deref().map(str::trim))
        .flatten()
        .filter(|q| !q.is_empty());
    if q.is_some_and(|q| q.chars().count() > MAX_QUERY) {
        return Ok(Built::default());
    }
    let mut limit = settings.max_entries;
    if let Some(cap) = format.cap() {
        limit = limit.min(cap);
    }
    let mut limit = usize::try_from(limit).unwrap_or(usize::MAX);
    if q.is_some() && matches!(format, DirectoryFormat::SnomDir(_)) {
        limit = limit.min(SEARCH_RESULTS);
    }

    let mut read = Vec::with_capacity(lists.len());
    let mut truncated = false;
    for list in lists {
        let (entries, cut) = read_list(db, settings, owner, list, q, limit, country).await?;
        truncated |= cut;
        read.push((list, entries));
    }
    let (entries, cut) = match format {
        DirectoryFormat::SnomTbook | DirectoryFormat::Poly => merge_items(read, limit),
        _ => merge(read, limit),
    };
    let personal = entries
        .iter()
        .filter(|entry| entry.list == DirectoryList::Personali)
        .count();
    Ok(Built {
        entries,
        truncated: truncated || cut,
        personal,
    })
}

/// Elenchi del formato, prima degli interruttori del tenant.
fn format_lists(format: DirectoryFormat, query: &DirectoryQuery) -> Vec<DirectoryList> {
    match format {
        DirectoryFormat::YealinkList(list) | DirectoryFormat::SnomDir(list) => vec![list],
        DirectoryFormat::Json => match query.list.single() {
            Some(list) => vec![list],
            None => DirectoryList::ALL.to_vec(),
        },
        DirectoryFormat::SnomTbook
        | DirectoryFormat::Grandstream
        | DirectoryFormat::Fanvil
        | DirectoryFormat::Poly => DirectoryList::ALL.to_vec(),
        DirectoryFormat::SnomMenu | DirectoryFormat::SnomSearch(_) => Vec::new(),
    }
}

/// Formati con la ricerca remota: minibrowser Snom e JSON. Gli altri
/// ignorano `q` (Yealink compreso: nessun `#SEARCH`, vincolo 1 del Task 1).
fn searchable(format: DirectoryFormat) -> bool {
    matches!(format, DirectoryFormat::SnomDir(_) | DirectoryFormat::Json)
}

/// Un elenco fino a `limit` voci; il flag dice se ce n'erano altre.
async fn read_list(
    db: &Database,
    settings: &DirectorySettings,
    owner: Option<&str>,
    list: DirectoryList,
    q: Option<&str>,
    limit: usize,
    country: &str,
) -> Result<(Vec<DirectoryEntry>, bool), TelephonyError> {
    let store = match list {
        DirectoryList::Interni => {
            let extensions = list_extensions(db).await?;
            return Ok(extension_entries(&extensions, q, limit));
        }
        DirectoryList::Rubrica => ContactStore::shared(db),
        DirectoryList::Personali => match owner {
            Some(owner) => ContactStore::personal(db, owner),
            None => return Ok((Vec::new(), false)),
        },
    };
    // Una voce in più dice se il limite taglia.
    let wanted = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let found = store.directory(wanted, q.unwrap_or_default()).await?;
    let truncated = found.len() > limit;
    let entries = found
        .iter()
        .take(limit)
        .filter_map(|entry| contact_entry(list, entry, country, &settings.outside_prefix))
        .collect();
    Ok((entries, truncated))
}
