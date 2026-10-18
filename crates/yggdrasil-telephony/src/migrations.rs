//! Migrazioni del database di ogni tenant per la telefonia, applicate dal
//! provisioning e, all'avvio, a ogni tenant esistente
//! (`yggdrasil_server::migrate_tenants`).

use crate::route::{INBOUND_ROUTES_COLLECTION, OUTBOUND_ROUTES_COLLECTION};
use crate::trunk::TRUNKS_COLLECTION;
use futures::future::BoxFuture;
use mongodb::bson::{Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

/// Nomi predefiniti di MongoDB per gli indici creati sotto.
const PRIORITY_INDEX: &str = "priority_1";
const TRUNK_DID_INDEX: &str = "trunk_1_did_1";

/// Codici di errore MongoDB `NamespaceNotFound` e `IndexNotFound`: il `down`
/// di un indice già assente (collezione mai creata o indice tolto a mano) non
/// è un errore.
const NAMESPACE_NOT_FOUND: i32 = 26;
const INDEX_NOT_FOUND: i32 = 27;

fn unique_index(keys: Document) -> IndexModel {
    IndexModel::builder()
        .keys(keys)
        .options(IndexOptions::builder().unique(true).build())
        .build()
}

fn routes_and_trunk_auth_mode_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
            .create_index(unique_index(doc! { "priority": 1 }))
            .await?;
        db.collection::<Document>(INBOUND_ROUTES_COLLECTION)
            .create_index(unique_index(doc! { "trunk": 1, "did": 1 }))
            .await?;
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! { "auth_mode": { "$exists": false } },
                doc! { "$set": { "auth_mode": "registration" } },
            )
            .await?;
        Ok(())
    })
}

async fn drop_index_if_present(db: &Database, collection: &str, name: &str) -> Result<(), DbError> {
    match db.collection::<Document>(collection).drop_index(name).await {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind.as_ref(),
                mongodb::error::ErrorKind::Command(command)
                    if command.code == NAMESPACE_NOT_FOUND || command.code == INDEX_NOT_FOUND
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn routes_and_trunk_auth_mode_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        drop_index_if_present(db, OUTBOUND_ROUTES_COLLECTION, PRIORITY_INDEX).await?;
        drop_index_if_present(db, INBOUND_ROUTES_COLLECTION, TRUNK_DID_INDEX).await?;
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(doc! {}, doc! { "$unset": { "auth_mode": "" } })
            .await?;
        Ok(())
    })
}

/// I trunk `ip` esistenti prima dell'approvazione della piattaforma restano
/// in configurazione: diventano approvati. Quelli che hanno già il campo
/// (in attesa o rifiutati) non cambiano.
fn ip_trunk_approval_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! { "auth_mode": "ip", "approval": { "$exists": false } },
                doc! { "$set": { "approval": "approved" } },
            )
            .await?;
        Ok(())
    })
}

fn ip_trunk_approval_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! {},
                doc! { "$unset": { "approval": "", "rejection_reason": "" } },
            )
            .await?;
        Ok(())
    })
}

pub const TELEPHONY_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-telephony",
    steps: &[
        MigrationStep {
            version: 1,
            description: "indici unici delle rotte (priorità; trunk e DID), auth_mode sui trunk",
            up: routes_and_trunk_auth_mode_up,
            down: routes_and_trunk_auth_mode_down,
        },
        MigrationStep {
            version: 2,
            // `down` toglie il campo a tutti i trunk `ip`: un `up` successivo
            // rende approvati anche quelli che erano in attesa o rifiutati.
            description: "approvazione della piattaforma sui trunk ip (gli esistenti, senza il campo, approvati; down e poi up approva anche quelli in attesa o rifiutati)",
            up: ip_trunk_approval_up,
            down: ip_trunk_approval_down,
        },
    ],
};
