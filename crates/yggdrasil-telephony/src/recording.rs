//! Registrazioni delle chiamate: opzioni di regola, metadati e conservazione.
//! Vedi `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`, §1-§7.
//!
//! Un documento di `recordings` descrive un tratto registrato: `file` è il
//! percorso relativo alla radice delle registrazioni
//! (`<tenant>/<AAAA>/<MM>/<GG>/<nome>.wav`), mai assoluto. `caller` e `called`
//! si salvano completi: il mascheramento lo fanno i servizi che mostrano i
//! dati, con la funzione del registro chiamate.

use crate::cdr::number::normalize;
use crate::cdr::record::{PartyKind, Step};
use crate::error::TelephonyError;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc, to_document};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use yggdrasil_db::is_duplicate_key_error;

pub const RECORDINGS_COLLECTION: &str = "recordings";

/// Giorni di conservazione ammessi.
pub const RETENTION_DAYS_RANGE: RangeInclusive<u16> = 1..=3650;
/// Conservazione predefinita del tenant, in giorni.
pub const DEFAULT_RETENTION_DAYS: u16 = 30;
/// Registrazioni per pagina dell'elenco.
pub const RECORDINGS_PAGE_SIZE: u32 = 50;

/// `true` se i giorni di conservazione sono ammessi (1-3650).
pub fn retention_days_valid(days: u16) -> bool {
    RETENTION_DAYS_RANGE.contains(&days)
}

/// Rifiuta i giorni di conservazione fuori da 1-3650, con il testo condiviso
/// da impostazioni, servizi e pannelli.
pub fn check_retention_days(days: u16) -> Result<(), TelephonyError> {
    if retention_days_valid(days) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "conservazione delle registrazioni fuori intervallo ({}-{} giorni)",
            RETENTION_DAYS_RANGE.start(),
            RETENTION_DAYS_RANGE.end()
        )))
    }
}

fn default_true() -> bool {
    true
}

/// Opzione «Registra» di una rotta o di una coda: spenta di base, con
/// l'avviso acceso. Senza `announce_sound` l'avviso usa l'audio scelto nelle
/// impostazioni del tenant, o il bip se non c'è.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct RecordOption {
    pub enabled: bool,
    pub announce: bool,
    pub announce_sound: Option<String>,
}

impl Default for RecordOption {
    fn default() -> Self {
        Self {
            enabled: false,
            announce: default_true(),
            announce_sound: None,
        }
    }
}

/// Regola di registrazione di un interno: quali chiamate registra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExtensionRecordMode {
    #[default]
    None,
    Inbound,
    Outbound,
    All,
}

/// Cosa ha avviato la registrazione: una regola (con id e nome dell'oggetto)
/// o il tasto in chiamata (con l'interno).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordingOrigin {
    InboundRoute { id: String, name: String },
    OutboundRoute { id: String, name: String },
    Queue { id: String, name: String },
    Extension { number: String },
    OnDemand { extension: String },
    Conference { id: String, name: String },
}

/// Tipo di origine, per il filtro dell'elenco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingOriginKind {
    InboundRoute,
    OutboundRoute,
    Queue,
    Extension,
    OnDemand,
    Conference,
}

impl RecordingOriginKind {
    /// Valore salvato nel database, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            Self::InboundRoute => "inbound_route",
            Self::OutboundRoute => "outbound_route",
            Self::Queue => "queue",
            Self::Extension => "extension",
            Self::OnDemand => "on_demand",
            Self::Conference => "conference",
        }
    }
}

impl RecordingOrigin {
    pub fn kind(&self) -> RecordingOriginKind {
        match self {
            Self::InboundRoute { .. } => RecordingOriginKind::InboundRoute,
            Self::OutboundRoute { .. } => RecordingOriginKind::OutboundRoute,
            Self::Queue { .. } => RecordingOriginKind::Queue,
            Self::Extension { .. } => RecordingOriginKind::Extension,
            Self::OnDemand { .. } => RecordingOriginKind::OnDemand,
            Self::Conference { .. } => RecordingOriginKind::Conference,
        }
    }

    /// Nome dell'oggetto che ha avviato la registrazione, o il numero
    /// dell'interno.
    pub fn subject(&self) -> &str {
        match self {
            Self::InboundRoute { name, .. }
            | Self::OutboundRoute { name, .. }
            | Self::Queue { name, .. }
            | Self::Conference { name, .. } => name,
            Self::Extension { number } => number,
            Self::OnDemand { extension } => extension,
        }
    }

    /// `true` se l'ha avviata il tasto in chiamata.
    pub fn is_on_demand(&self) -> bool {
        matches!(self, Self::OnDemand { .. })
    }
}

/// Passo `recording` del registro chiamate, uno per tratto registrato:
/// `subject` è il nome dell'oggetto (o l'interno), `name` il tipo di origine
/// (valore di [`RecordingOriginKind::as_storage_str`]), `detail` `regola` o
/// `tasto`.
pub fn recording_step(offset_ms: i64, origin: &RecordingOrigin) -> Step {
    let subject_kind = match origin {
        RecordingOrigin::Extension { .. } | RecordingOrigin::OnDemand { .. } => {
            PartyKind::Extension
        }
        _ => PartyKind::TenantNumber,
    };
    Step {
        offset_ms,
        kind: "recording".to_string(),
        subject: origin.subject().to_string(),
        subject_kind,
        outcome: None,
        duration_ms: None,
        detail: Some(
            if origin.is_on_demand() {
                "tasto"
            } else {
                "regola"
            }
            .to_string(),
        ),
        from: None,
        name: Some(origin.kind().as_storage_str().to_string()),
    }
}

/// Metadati di un tratto registrato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingMeta {
    #[serde(rename = "_id")]
    pub id: String,
    /// `linkedid` della chiamata originale.
    pub linkedid: String,
    pub origin: RecordingOrigin,
    /// Percorso relativo alla radice delle registrazioni.
    pub file: String,
    pub started_at: DateTime,
    pub ended_at: DateTime,
    pub duration_s: u32,
    pub size_bytes: u64,
    pub caller: String,
    pub called: String,
    /// Numeri degli interni coinvolti, per i filtri: chi non può cercare
    /// numeri esterni cerca solo qui.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// E.164 e numero grezzo delle parti esterne, per la ricerca con
    /// `PersonalData: Lettura`.
    #[serde(default)]
    pub search_numbers: Vec<String>,
    /// Il file non c'è più sul disco.
    #[serde(default)]
    pub missing: bool,
}

/// Cartella (relativa alla radice delle registrazioni) di un tratto che
/// finisce in `ended_at`: `<tenant>/<AAAA>/<MM>/<GG>`, date in UTC.
pub fn recording_dir(slug: &str, ended_at: DateTime) -> PathBuf {
    let date = jiff::Timestamp::from_millisecond(ended_at.timestamp_millis())
        .map(|ts| ts.to_zoned(jiff::tz::TimeZone::UTC).date())
        .unwrap_or(jiff::civil::date(1970, 1, 1));
    PathBuf::from(slug)
        .join(format!("{:04}", date.year()))
        .join(format!("{:02}", date.month()))
        .join(format!("{:02}", date.day()))
}

#[derive(Debug, Clone, Default)]
pub struct RecordingQuery {
    /// Inclusivo, su `started_at`.
    pub from: Option<DateTime>,
    /// Esclusivo, su `started_at`.
    pub to: Option<DateTime>,
    pub number: Option<String>,
    /// Solo con `PersonalData: Lettura` il filtro per numero guarda anche i
    /// numeri esterni; senza, cerca solo per interno.
    pub numbers_allowed: bool,
    pub default_country: String,
    pub extension: Option<String>,
    pub origin: Option<RecordingOriginKind>,
}

fn build_query(query: &RecordingQuery) -> Document {
    let mut filter = Document::new();
    let mut started = Document::new();
    if let Some(from) = query.from {
        started.insert("$gte", from);
    }
    if let Some(to) = query.to {
        started.insert("$lt", to);
    }
    if !started.is_empty() {
        filter.insert("started_at", started);
    }
    if let Some(origin) = query.origin {
        filter.insert("origin.kind", origin.as_storage_str());
    }
    if let Some(extension) = query.extension.as_deref().map(str::trim)
        && !extension.is_empty()
    {
        filter.insert("extensions", extension);
    }
    if let Some(text) = query.number.as_deref().map(str::trim)
        && !text.is_empty()
    {
        let mut alternatives = vec![doc! { "extensions": text }];
        if query.numbers_allowed {
            let mut wanted = vec![text.to_string()];
            if let Some(e164) = normalize(text, &query.default_country).e164 {
                wanted.push(e164);
            }
            alternatives.push(doc! { "search_numbers": { "$in": wanted } });
        }
        filter.insert("$or", alternatives);
    }
    filter
}

/// Salva i metadati se nessuna registrazione ha già quel `file`; `true` se li
/// ha salvati. Chiamarla due volte con lo stesso file non duplica nulla.
pub async fn insert_recording(db: &Database, meta: &RecordingMeta) -> Result<bool, TelephonyError> {
    let document = to_document(meta).map_err(|e| TelephonyError::InvalidValue(e.to_string()))?;
    let result = db
        .collection::<Document>(RECORDINGS_COLLECTION)
        .update_one(
            doc! { "file": &meta.file },
            doc! { "$setOnInsert": document },
        )
        .upsert(true)
        .await;
    match result {
        Ok(done) => Ok(done.upserted_id.is_some()),
        Err(error) if is_duplicate_key_error(&error) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Pagina `page` (da 0) delle registrazioni, dalla più recente.
pub async fn list_recordings(
    db: &Database,
    query: &RecordingQuery,
    page: u32,
) -> Result<Vec<RecordingMeta>, TelephonyError> {
    Ok(db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .find(build_query(query))
        .sort(doc! { "started_at": -1 })
        .skip(u64::from(page) * u64::from(RECORDINGS_PAGE_SIZE))
        .limit(i64::from(RECORDINGS_PAGE_SIZE))
        .await?
        .try_collect()
        .await?)
}

/// Pagina `page` (da 0) con il segno che ce n'è un'altra: chiede una riga in
/// più di [`RECORDINGS_PAGE_SIZE`] e la scarta.
pub async fn recordings_page(
    db: &Database,
    query: &RecordingQuery,
    page: u32,
) -> Result<(Vec<RecordingMeta>, bool), TelephonyError> {
    let mut rows: Vec<RecordingMeta> = db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .find(build_query(query))
        .sort(doc! { "started_at": -1, "_id": 1 })
        .skip(u64::from(page) * u64::from(RECORDINGS_PAGE_SIZE))
        .limit(i64::from(RECORDINGS_PAGE_SIZE) + 1)
        .await?
        .try_collect()
        .await?;
    let has_more = rows.len() > RECORDINGS_PAGE_SIZE as usize;
    rows.truncate(RECORDINGS_PAGE_SIZE as usize);
    Ok((rows, has_more))
}

/// Pagina a cursore (API v1, Fase 4, pezzo 7b, spec §14): al più `limit`
/// registrazioni dopo la chiave `after` (`started_at` in millisecondi e
/// `_id`), nello stesso ordine di [`recordings_page`] (`started_at`
/// decrescente, a pari `started_at` `_id` crescente), senza `skip`. Il
/// secondo valore dice se ce ne sono altre (chiede una riga in più e la
/// scarta).
pub async fn search_after(
    db: &Database,
    query: &RecordingQuery,
    after: Option<(i64, String)>,
    limit: u32,
) -> Result<(Vec<RecordingMeta>, bool), TelephonyError> {
    let mut filter = build_query(query);
    if let Some((started_ms, id)) = after {
        let started_at = DateTime::from_millis(started_ms);
        filter = doc! { "$and": [
            filter,
            { "$or": [
                { "started_at": { "$lt": started_at } },
                { "started_at": started_at, "_id": { "$gt": id } },
            ] },
        ] };
    }
    let limit = limit.max(1);
    let mut rows: Vec<RecordingMeta> = db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .find(filter)
        .sort(doc! { "started_at": -1, "_id": 1 })
        .limit(i64::from(limit) + 1)
        .await?
        .try_collect()
        .await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    Ok((rows, more))
}

/// Spazio occupato dalle registrazioni del tenant: somma di `size_bytes`
/// dei metadati.
pub async fn total_size_bytes(db: &Database) -> Result<u64, TelephonyError> {
    let mut cursor = db
        .collection::<Document>(RECORDINGS_COLLECTION)
        .aggregate(vec![
            doc! { "$group": { "_id": null, "total": { "$sum": "$size_bytes" } } },
        ])
        .await?;
    let Some(row) = cursor.try_next().await? else {
        return Ok(0);
    };
    let total = match row.get("total") {
        Some(mongodb::bson::Bson::Int64(value)) => *value,
        Some(mongodb::bson::Bson::Int32(value)) => i64::from(*value),
        Some(mongodb::bson::Bson::Double(value)) => *value as i64,
        _ => 0,
    };
    Ok(u64::try_from(total).unwrap_or(0))
}

pub async fn get_recording(
    db: &Database,
    id: &str,
) -> Result<Option<RecordingMeta>, TelephonyError> {
    Ok(db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .find_one(doc! { "_id": id })
        .await?)
}

/// Tratti registrati di una chiamata (`linkedid`), dal primo all'ultimo.
pub async fn recordings_of_call(
    db: &Database,
    linkedid: &str,
) -> Result<Vec<RecordingMeta>, TelephonyError> {
    Ok(db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .find(doc! { "linkedid": linkedid })
        .sort(doc! { "started_at": 1, "_id": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Cancella i metadati; `true` se c'erano. Il file lo toglie chi chiama.
pub async fn delete_recording(db: &Database, id: &str) -> Result<bool, TelephonyError> {
    let done = db
        .collection::<Document>(RECORDINGS_COLLECTION)
        .delete_one(doc! { "_id": id })
        .await?;
    Ok(done.deleted_count > 0)
}

/// Segna che il file non c'è più; `true` se la registrazione esiste.
pub async fn mark_missing(db: &Database, id: &str) -> Result<bool, TelephonyError> {
    let done = db
        .collection::<Document>(RECORDINGS_COLLECTION)
        .update_one(doc! { "_id": id }, doc! { "$set": { "missing": true } })
        .await?;
    Ok(done.matched_count > 0)
}

/// Registrazioni la cui fine è più vecchia di `retention_days` giorni.
fn expired_filter(now: DateTime, retention_days: u16) -> Document {
    let limit = now.timestamp_millis() - i64::from(retention_days) * 86_400_000;
    doc! { "ended_at": { "$lt": DateTime::from_millis(limit) } }
}

/// Registrazioni scadute (fine tratto più vecchia di `retention_days`), le
/// più vecchie per prime.
pub async fn expired_recordings(
    db: &Database,
    now: DateTime,
    retention_days: u16,
) -> Result<Vec<RecordingMeta>, TelephonyError> {
    Ok(db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .find(expired_filter(now, retention_days))
        .sort(doc! { "ended_at": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Quante registrazioni sono scadute con quella conservazione.
pub async fn count_expired(
    db: &Database,
    now: DateTime,
    retention_days: u16,
) -> Result<u64, TelephonyError> {
    Ok(db
        .collection::<Document>(RECORDINGS_COLLECTION)
        .count_documents(expired_filter(now, retention_days))
        .await?)
}
