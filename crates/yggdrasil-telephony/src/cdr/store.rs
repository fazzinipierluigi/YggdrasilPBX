//! Archiviazione e ricerca dei record del registro chiamate.

use super::number::normalize;
use super::record::{CDR_COLLECTION, CdrRecord, Direction, OutcomeKind};
use crate::error::TelephonyError;
use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use std::time::Duration;

/// Righe per pagina.
pub const PAGE_SIZE: u32 = 50;

/// Nome predefinito di MongoDB dell'indice TTL su `ended_at`.
const TTL_INDEX: &str = "ended_at_1";
const SECONDS_PER_MONTH: u64 = 30 * 86_400;

#[derive(Debug, Clone)]
pub struct CdrFilter {
    pub number: Option<String>,
    /// Solo con `PersonalData: Lettura` la ricerca guarda i numeri esterni.
    pub numbers_allowed: bool,
    pub default_country: String,
    pub from: Option<DateTime>,
    /// Esclusivo.
    pub to: Option<DateTime>,
    pub direction: Option<Direction>,
    pub outcome: Option<OutcomeKind>,
    /// Solo le chiamate che coinvolgono questo interno (`search_extensions`,
    /// compresi gli interni fatti squillare): sempre in `$and` con gli altri
    /// filtri, mai dentro l'`$or` della ricerca per numero.
    pub extension: Option<String>,
}

/// Salva il record; un `_id` già presente viene sostituito.
pub async fn insert_record(db: &Database, record: &CdrRecord) -> Result<(), TelephonyError> {
    db.collection::<CdrRecord>(CDR_COLLECTION)
        .replace_one(doc! { "_id": &record.id }, record)
        .upsert(true)
        .await?;
    Ok(())
}

fn build_query(filter: &CdrFilter) -> Document {
    let mut query = Document::new();
    let mut started = Document::new();
    if let Some(from) = filter.from {
        started.insert("$gte", from);
    }
    if let Some(to) = filter.to {
        started.insert("$lt", to);
    }
    if !started.is_empty() {
        query.insert("started_at", started);
    }
    if let Some(direction) = filter.direction {
        query.insert("direction", direction.as_storage_str());
    }
    if let Some(outcome) = filter.outcome {
        query.insert("outcome", outcome.as_storage_str());
    }
    if let Some(text) = filter.number.as_deref().map(str::trim)
        && !text.is_empty()
    {
        let mut alternatives = vec![doc! { "search_extensions": text }];
        if filter.numbers_allowed {
            let normalized = normalize(text, &filter.default_country);
            let mut wanted = vec![text.to_string()];
            if let Some(e164) = normalized.e164 {
                wanted.push(e164);
            }
            alternatives.push(doc! { "search_numbers": { "$in": wanted } });
        }
        query.insert("$or", alternatives);
    }
    if let Some(extension) = filter.extension.as_deref() {
        query.insert("$and", vec![doc! { "search_extensions": extension }]);
    }
    query
}

/// Pagina `page` (da 0) dei record, dal più recente; il `bool` dice se ce
/// ne sono altri dopo.
pub async fn search(
    db: &Database,
    filter: &CdrFilter,
    page: u32,
) -> Result<(Vec<CdrRecord>, bool), TelephonyError> {
    let mut records: Vec<CdrRecord> = db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find(build_query(filter))
        .sort(doc! { "started_at": -1 })
        .skip(u64::from(page) * u64::from(PAGE_SIZE))
        .limit(i64::from(PAGE_SIZE) + 1)
        .await?
        .try_collect()
        .await?;
    let has_more = records.len() > PAGE_SIZE as usize;
    records.truncate(PAGE_SIZE as usize);
    Ok((records, has_more))
}

/// Al più `limit` record del filtro dopo la chiave `after` (`started_at`,
/// `_id`), dal più recente: ordine `started_at` e `_id` decrescenti, senza
/// `skip`. Il `bool` dice se ce ne sono altri dopo.
pub async fn search_after(
    db: &Database,
    filter: &CdrFilter,
    after: Option<(DateTime, &str)>,
    limit: u32,
) -> Result<(Vec<CdrRecord>, bool), TelephonyError> {
    let mut query = build_query(filter);
    if let Some((started_at, id)) = after {
        query = doc! { "$and": [
            query,
            { "$or": [
                { "started_at": { "$lt": started_at } },
                { "started_at": started_at, "_id": { "$lt": id } },
            ] },
        ] };
    }
    let limit = limit.max(1);
    let mut records: Vec<CdrRecord> = db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find(query)
        .sort(doc! { "started_at": -1, "_id": -1 })
        .limit(i64::from(limit) + 1)
        .await?
        .try_collect()
        .await?;
    let more = records.len() > limit as usize;
    records.truncate(limit as usize);
    Ok((records, more))
}

/// Il record con questo `_id`, se c'è.
pub async fn get(db: &Database, id: &str) -> Result<Option<CdrRecord>, TelephonyError> {
    Ok(db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find_one(doc! { "_id": id })
        .await?)
}

/// Quanti record soddisfano il filtro.
pub async fn count(db: &Database, filter: &CdrFilter) -> Result<u64, TelephonyError> {
    Ok(db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .count_documents(build_query(filter))
        .await?)
}

/// Cursore sui record del filtro, dal più recente, al massimo `limit`.
/// Serve all'esportazione: i record si leggono uno alla volta.
pub async fn cursor(
    db: &Database,
    filter: &CdrFilter,
    limit: u32,
) -> Result<mongodb::Cursor<CdrRecord>, TelephonyError> {
    Ok(db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find(build_query(filter))
        .sort(doc! { "started_at": -1 })
        .limit(i64::from(limit))
        .await?)
}

/// Porta la conservazione a `months` mesi: se l'indice TTL ha già quella
/// durata non fa nulla, altrimenti lo ricrea (anche se la collezione non
/// esiste ancora). Non usa `collMod`: richiede `dbAdmin`, che il ruolo
/// `readWriteAnyDatabase` prescritto da `docs/mongodb.md` non concede;
/// cancellare e creare un indice sì. Fra le due operazioni i record non
/// scadono, il che non toglie nulla.
pub async fn set_retention(db: &Database, months: u8) -> Result<(), TelephonyError> {
    let seconds = u64::from(months) * SECONDS_PER_MONTH;
    let collection = db.collection::<Document>(CDR_COLLECTION);
    let exists = db
        .list_collection_names()
        .await?
        .iter()
        .any(|name| name == CDR_COLLECTION);
    let current = if exists {
        collection
            .list_indexes()
            .await?
            .try_collect::<Vec<_>>()
            .await?
            .into_iter()
            .find(|index| {
                index
                    .options
                    .as_ref()
                    .and_then(|options| options.name.as_deref())
                    == Some(TTL_INDEX)
            })
            .map(|index| index.options.and_then(|options| options.expire_after))
    } else {
        None
    };
    match current {
        Some(Some(expire)) if expire.as_secs() == seconds => return Ok(()),
        Some(_) => collection.drop_index(TTL_INDEX).await?,
        None => {}
    }
    collection
        .create_index(ttl_index(Duration::from_secs(seconds)))
        .await?;
    Ok(())
}

/// Indice TTL su `ended_at` con la durata data.
pub(crate) fn ttl_index(expire_after: Duration) -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "ended_at": 1 })
        .options(
            IndexOptions::builder()
                .expire_after(expire_after)
                .name(TTL_INDEX.to_string())
                .build(),
        )
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter() -> CdrFilter {
        CdrFilter {
            number: None,
            numbers_allowed: false,
            default_country: "IT".to_string(),
            from: None,
            to: None,
            direction: None,
            outcome: None,
            extension: None,
        }
    }

    /// Il filtro sull'interno sta in `$and` con tutto il resto e mai
    /// dentro l'`$or` della ricerca: una ricerca per un numero qualunque non
    /// può uscire dall'interno (spec §13.1).
    #[test]
    fn extension_filter_is_anded() {
        let mut with_number = filter();
        with_number.number = Some("102".to_string());
        with_number.numbers_allowed = true;
        with_number.extension = Some("101".to_string());
        let query = build_query(&with_number);
        let and = query.get_array("$and").expect("$and");
        assert!(and.contains(&mongodb::bson::Bson::Document(
            doc! { "search_extensions": "101" }
        )));
        // La ricerca resta nel suo `$or`, senza il filtro dell'interno.
        let or = query.get_array("$or").expect("$or");
        assert_eq!(or.len(), 2);
        assert!(!or.contains(&mongodb::bson::Bson::Document(
            doc! { "search_extensions": "101" }
        )));
        // Senza ricerca la condizione c'è lo stesso.
        let mut only = filter();
        only.extension = Some("101".to_string());
        let query = build_query(&only);
        assert!(
            query
                .get_array("$and")
                .expect("$and")
                .contains(&mongodb::bson::Bson::Document(
                    doc! { "search_extensions": "101" }
                ))
        );
        // Senza filtro nessun `$and`.
        assert!(!build_query(&filter()).contains_key("$and"));
    }
}
