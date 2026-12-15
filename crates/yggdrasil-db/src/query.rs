//! Letture comuni sulle collezioni.

use futures::TryStreamExt;
use mongodb::Collection;
use mongodb::bson::Document;
use serde::de::DeserializeOwned;

/// Tutti i documenti che soddisfano `filter`, nell'ordine di `sort`.
pub async fn collect_sorted<T>(
    coll: &Collection<T>,
    filter: Document,
    sort: Document,
) -> mongodb::error::Result<Vec<T>>
where
    T: DeserializeOwned + Send + Sync,
{
    coll.find(filter).sort(sort).await?.try_collect().await
}
