//! Migrazioni del database di ogni tenant per la telefonia, applicate dal
//! provisioning e, all'avvio, a ogni tenant esistente
//! (`yggdrasil_server::migrate_tenants`).

use crate::actuator::ACTUATORS_COLLECTION;
use crate::cdr::record::CDR_COLLECTION;
use crate::cdr::store::ttl_index;
use crate::conference::{CONFERENCE_ROOMS_COLLECTION, CONFERENCE_SESSIONS_COLLECTION};
use crate::contacts::{
    CONTACTS_COLLECTION, CONTACTS_SETTINGS_ID, PERSONAL_CONTACTS_COLLECTION,
    PERSONAL_SETTINGS_COLLECTION,
};
use crate::dynamic_route::DYNAMIC_ROUTES_COLLECTION;
use crate::extension::EXTENSIONS_COLLECTION;
use crate::ivr::IVRS_COLLECTION;
use crate::page_group::PAGE_GROUPS_COLLECTION;
use crate::parking::{PARKED_CALLS_COLLECTION, PARKING_LOTS_COLLECTION};
use crate::provisioning::directory::DIRECTORY_SETTINGS_ID;
use crate::provisioning::file_templates::{FIRMWARE_DOC_ID, PHONE_FILE_TEMPLATES_COLLECTION};
use crate::provisioning::{
    PHONE_KEY_TEMPLATES_COLLECTION, PHONES_COLLECTION, PROVISIONING_COLLECTION, SETTINGS_ID,
    UNKNOWN_COLLECTION, UNKNOWN_TTL_S,
};
use crate::queue::QUEUE_AGENTS_COLLECTION;
use crate::recording::RECORDINGS_COLLECTION;
use crate::ring_group::RING_GROUPS_COLLECTION;
use crate::route::{INBOUND_ROUTES_COLLECTION, OUTBOUND_ROUTES_COLLECTION};
use crate::schedule::SCHEDULES_COLLECTION;
use crate::secretary_filter::SECRETARY_FILTERS_COLLECTION;
use crate::settings::SETTINGS_COLLECTION;
use crate::sound::{PHONE_CODE_INDEX, SOUNDS_COLLECTION};
use crate::trunk::TRUNKS_COLLECTION;
use crate::voicemail::VOICEMAIL_NOTIFICATIONS_COLLECTION;
use futures::future::BoxFuture;
use mongodb::bson::{Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use std::time::Duration;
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

pub(crate) async fn drop_index_if_present(
    db: &Database,
    collection: &str,
    name: &str,
) -> Result<(), DbError> {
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

/// Conservazione iniziale del registro chiamate (3 mesi); le impostazioni del
/// tenant la cambiano poi ricreando l'indice (`cdr::store::set_retention`).
const CDR_DEFAULT_RETENTION: Duration = Duration::from_secs(3 * 30 * 86_400);
const CDR_STARTED_INDEX: &str = "started_at_-1";
const CDR_NUMBERS_INDEX: &str = "search_numbers_1_started_at_-1";
const CDR_EXTENSIONS_INDEX: &str = "search_extensions_1_started_at_-1";
const CDR_TTL_INDEX: &str = "ended_at_1";

fn cdr_indexes_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let cdr = db.collection::<Document>(CDR_COLLECTION);
        cdr.create_index(ttl_index(CDR_DEFAULT_RETENTION)).await?;
        for keys in [
            doc! { "started_at": -1 },
            doc! { "search_numbers": 1, "started_at": -1 },
            doc! { "search_extensions": 1, "started_at": -1 },
        ] {
            cdr.create_index(IndexModel::builder().keys(keys).build())
                .await?;
        }
        Ok(())
    })
}

fn cdr_indexes_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        for name in [
            CDR_TTL_INDEX,
            CDR_STARTED_INDEX,
            CDR_NUMBERS_INDEX,
            CDR_EXTENSIONS_INDEX,
        ] {
            drop_index_if_present(db, CDR_COLLECTION, name).await?;
        }
        Ok(())
    })
}

/// Indice dei riferimenti fra orari, per `schedules_using` alla
/// cancellazione. Il nome è unico già per `_id`.
const SCHEDULE_REF_INDEX: &str = "rules.schedule_ref_1";

fn schedule_indexes_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(SCHEDULES_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "rules.schedule_ref": 1 })
                    .build(),
            )
            .await?;
        Ok(())
    })
}

fn schedule_indexes_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(
        async move { drop_index_if_present(db, SCHEDULES_COLLECTION, SCHEDULE_REF_INDEX).await },
    )
}

/// Rotte con regole (Fase 2, pezzo 2): una rotta in uscita col trunk unico
/// diventa una rotta senza regole con il gruppo «altrimenti» `[trunk]` in
/// ordine; una rotta in entrata riceve l'elenco vuoto delle regole. Solo i
/// documenti ancora nella forma vecchia: ripetuta non cambia nulla.
fn route_rules_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
            .update_many(
                doc! { "trunk": { "$exists": true }, "fallback": { "$exists": false } },
                vec![
                    doc! { "$set": {
                        "fallback": { "trunks": ["$trunk"], "strategy": "ordered" },
                        "rules": { "$ifNull": ["$rules", []] },
                    } },
                    doc! { "$unset": "trunk" },
                ],
            )
            .await?;
        db.collection::<Document>(INBOUND_ROUTES_COLLECTION)
            .update_many(
                doc! { "rules": { "$exists": false } },
                doc! { "$set": { "rules": [] } },
            )
            .await?;
        Ok(())
    })
}

/// Rimette il trunk unico (il primo di «altrimenti») e toglie regole e
/// gruppi: le regole e gli altri trunk vanno persi. Con `fallback.trunks`
/// vuoto `$arrayElemAt` non dà nulla e `trunk` non viene scritto (il
/// documento resta senza trunk); dall'API non succede, perché «altrimenti»
/// ha sempre almeno un trunk.
fn route_rules_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
            .update_many(
                doc! { "fallback": { "$exists": true } },
                vec![
                    doc! { "$set": { "trunk": { "$arrayElemAt": ["$fallback.trunks", 0] } } },
                    doc! { "$unset": ["fallback", "rules"] },
                ],
            )
            .await?;
        db.collection::<Document>(INBOUND_ROUTES_COLLECTION)
            .update_many(doc! {}, doc! { "$unset": { "rules": "" } })
            .await?;
        Ok(())
    })
}

/// Indice unico del codice telefono degli audio, solo sui documenti che ce
/// l'hanno: più audio senza codice convivono. Il nome è unico già per `_id`.
fn sound_indexes_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(SOUNDS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "phone_code": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(PHONE_CODE_INDEX.to_string())
                            .unique(true)
                            .partial_filter_expression(doc! { "phone_code": { "$type": "string" } })
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

fn sound_indexes_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move { drop_index_if_present(db, SOUNDS_COLLECTION, PHONE_CODE_INDEX).await })
}

/// Nome predefinito di MongoDB per l'indice su `number` di IVR e ring group.
const NUMBER_INDEX: &str = "number_1";

/// Indice unico sul numero interno, solo dove c'è: più elementi senza numero
/// convivono.
fn unique_number_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "number": 1 })
        .options(
            IndexOptions::builder()
                .name(NUMBER_INDEX.to_string())
                .unique(true)
                .partial_filter_expression(doc! { "number": { "$type": "string" } })
                .build(),
        )
        .build()
}

/// Trunk esistenti con `accepts_foreign_cli: false` (solo dove manca: un
/// valore già scritto resta), indici unici dei numeri di IVR e ring group.
fn call_apps_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! { "accepts_foreign_cli": { "$exists": false } },
                doc! { "$set": { "accepts_foreign_cli": false } },
            )
            .await?;
        for collection in [IVRS_COLLECTION, RING_GROUPS_COLLECTION] {
            db.collection::<Document>(collection)
                .create_index(unique_number_index())
                .await?;
        }
        Ok(())
    })
}

/// Toglie gli indici; `accepts_foreign_cli` resta sui trunk (letto come
/// `false` se manca, ignorato dalle versioni precedenti), così un `up`
/// successivo non perde i valori `true`.
fn call_apps_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        for collection in [IVRS_COLLECTION, RING_GROUPS_COLLECTION] {
            drop_index_if_present(db, collection, NUMBER_INDEX).await?;
        }
        Ok(())
    })
}

/// Nome predefinito di MongoDB per l'indice unico delle copie degli
/// operatori entrati.
const QUEUE_AGENT_INDEX: &str = "queue_1_extension_1";
/// Squillo del passo verso il cellulare migrato (scelta del piano: il
/// pezzo 1 non aveva un limite).
const MIGRATED_MOBILE_RING_S: i32 = 30;

/// Il cellulare «dopo `seconds`» diventa un follow-me attivo: squillo
/// iniziale `seconds`, poi un passo esterno verso il cellulare senza
/// conferma (come prima), e il cellulare sparisce. Il cellulare «insieme»
/// resta. Solo i documenti ancora nella forma vecchia: ripetuta non cambia
/// nulla. Indice unico delle copie degli operatori entrati.
fn follow_me_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(EXTENSIONS_COLLECTION)
            .update_many(
                doc! { "mobile.mode.mode": "after" },
                vec![doc! { "$set": {
                    "follow_me": {
                        "initial_ring_s": "$mobile.mode.seconds",
                        "steps": [{
                            "destination": { "kind": "external", "number": "$mobile.number" },
                            "ring_s": MIGRATED_MOBILE_RING_S,
                        }],
                        "confirm_external": false,
                        "active_copy": true,
                    },
                    "mobile": null,
                } }],
            )
            .await?;
        db.collection::<Document>(QUEUE_AGENTS_COLLECTION)
            .create_index(unique_index(doc! { "queue": 1, "extension": 1 }))
            .await?;
        Ok(())
    })
}

/// Rimette il cellulare «dopo» (ritardo riportato in 5-60) dove il
/// follow-me ha la forma della migrazione (un solo passo esterno senza
/// conferma) e non c'è un cellulare; gli altri follow-me restano, ignorati
/// dalle versioni precedenti. Toglie l'indice.
fn follow_me_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(EXTENSIONS_COLLECTION)
            .update_many(
                doc! {
                    "mobile": null,
                    "follow_me.confirm_external": false,
                    "follow_me.steps": { "$size": 1 },
                    "follow_me.steps.0.destination.kind": "external",
                },
                vec![
                    doc! { "$set": { "mobile": {
                        "number": { "$arrayElemAt": ["$follow_me.steps.destination.number", 0] },
                        "mode": {
                            "mode": "after",
                            "seconds": { "$min": [{ "$max": ["$follow_me.initial_ring_s", 5] }, 60] },
                        },
                    } } },
                    doc! { "$unset": "follow_me" },
                ],
            )
            .await?;
        drop_index_if_present(db, QUEUE_AGENTS_COLLECTION, QUEUE_AGENT_INDEX).await
    })
}

/// Nomi predefiniti di MongoDB per gli indici del parcheggio.
const PARKING_NAME_INDEX: &str = "name_1";
const PARKING_NUMBER_INDEX: &str = "number_1";
const PARKED_SLOT_INDEX: &str = "lot_1_slot_1";

/// Indici unici dei lotti (nome, numero) e degli slot occupati
/// (lotto e slot).
fn parking_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        for keys in [doc! { "name": 1 }, doc! { "number": 1 }] {
            db.collection::<Document>(PARKING_LOTS_COLLECTION)
                .create_index(unique_index(keys))
                .await?;
        }
        db.collection::<Document>(PARKED_CALLS_COLLECTION)
            .create_index(unique_index(doc! { "lot": 1, "slot": 1 }))
            .await?;
        Ok(())
    })
}

/// Toglie gli indici; le collezioni e i documenti restano.
fn parking_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        drop_index_if_present(db, PARKING_LOTS_COLLECTION, PARKING_NAME_INDEX).await?;
        drop_index_if_present(db, PARKING_LOTS_COLLECTION, PARKING_NUMBER_INDEX).await?;
        drop_index_if_present(db, PARKED_CALLS_COLLECTION, PARKED_SLOT_INDEX).await
    })
}

/// Nomi predefiniti di MongoDB per gli indici di paging e filtro.
const PAGE_GROUP_NUMBER_INDEX: &str = "number_1";
const SECRETARY_FILTER_INDEX: &str = "extension_1";

/// Indici unici dei gruppi di paging (numero; il nome è l'`_id`) e dei
/// filtri segretaria (interno).
fn paging_filter_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(PAGE_GROUPS_COLLECTION)
            .create_index(unique_index(doc! { "number": 1 }))
            .await?;
        db.collection::<Document>(SECRETARY_FILTERS_COLLECTION)
            .create_index(unique_index(doc! { "extension": 1 }))
            .await?;
        Ok(())
    })
}

/// Toglie gli indici; le collezioni e i documenti restano.
fn paging_filter_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        drop_index_if_present(db, PAGE_GROUPS_COLLECTION, PAGE_GROUP_NUMBER_INDEX).await?;
        drop_index_if_present(db, SECRETARY_FILTERS_COLLECTION, SECRETARY_FILTER_INDEX).await
    })
}

/// Nomi predefiniti di MongoDB per gli indici di segreteria e conferenze.
const ROOM_NAME_INDEX: &str = "name_1";
const NOTIFICATION_KEY_INDEX: &str = "key_1";
const SESSION_ROOM_INDEX: &str = "room_1";

/// Indici di caselle vocali e conferenze: nome unico delle sale, chiave unica
/// degli avvisi (un avviso per messaggio), sessioni per sala. Le collezioni
/// `voicemail_boxes` (`_id` = interno) e `conference_rooms` (`_id` = numero)
/// non hanno altro indice.
fn voicemail_conference_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(CONFERENCE_ROOMS_COLLECTION)
            .create_index(unique_index(doc! { "name": 1 }))
            .await?;
        db.collection::<Document>(VOICEMAIL_NOTIFICATIONS_COLLECTION)
            .create_index(unique_index(doc! { "key": 1 }))
            .await?;
        db.collection::<Document>(CONFERENCE_SESSIONS_COLLECTION)
            .create_index(IndexModel::builder().keys(doc! { "room": 1 }).build())
            .await?;
        Ok(())
    })
}

/// Toglie gli indici; le collezioni e i documenti restano.
fn voicemail_conference_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        drop_index_if_present(db, CONFERENCE_ROOMS_COLLECTION, ROOM_NAME_INDEX).await?;
        drop_index_if_present(
            db,
            VOICEMAIL_NOTIFICATIONS_COLLECTION,
            NOTIFICATION_KEY_INDEX,
        )
        .await?;
        drop_index_if_present(db, CONFERENCE_SESSIONS_COLLECTION, SESSION_ROOM_INDEX).await
    })
}

/// Nomi predefiniti di MongoDB per gli indici delle registrazioni.
const RECORDING_ENDED_INDEX: &str = "ended_at_1";
const RECORDING_LINKEDID_INDEX: &str = "linkedid_1";
const RECORDING_STARTED_INDEX: &str = "started_at_-1";
const RECORDING_FILE_INDEX: &str = "file_1";

/// Indici delle registrazioni: fine del tratto (scadenza), `linkedid` della
/// chiamata, inizio decrescente (elenco) e file unico (inserimento
/// idempotente).
fn recordings_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let recordings = db.collection::<Document>(RECORDINGS_COLLECTION);
        recordings
            .create_index(unique_index(doc! { "file": 1 }))
            .await?;
        for keys in [
            doc! { "ended_at": 1 },
            doc! { "linkedid": 1 },
            doc! { "started_at": -1 },
        ] {
            recordings
                .create_index(IndexModel::builder().keys(keys).build())
                .await?;
        }
        Ok(())
    })
}

/// Toglie gli indici; la collezione e i documenti restano.
fn recordings_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        for index in [
            RECORDING_FILE_INDEX,
            RECORDING_ENDED_INDEX,
            RECORDING_LINKEDID_INDEX,
            RECORDING_STARTED_INDEX,
        ] {
            drop_index_if_present(db, RECORDINGS_COLLECTION, index).await?;
        }
        Ok(())
    })
}

/// Indice dell'interno dei telefoni (limite per interno, riferimenti) e TTL
/// di 7 giorni dei telefoni sconosciuti su `last_seen`.
fn provisioning_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(PHONES_COLLECTION)
            .create_index(IndexModel::builder().keys(doc! { "extension": 1 }).build())
            .await?;
        let ttl = Duration::from_secs(u64::from(UNKNOWN_TTL_S.unsigned_abs()));
        db.collection::<Document>(UNKNOWN_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "last_seen": 1 })
                    .options(IndexOptions::builder().expire_after(ttl).build())
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Cancella i telefoni, i telefoni sconosciuti e le impostazioni del
/// provisioning del tenant (token compreso).
fn provisioning_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(PHONES_COLLECTION).drop().await?;
        db.collection::<Document>(UNKNOWN_COLLECTION).drop().await?;
        db.collection::<Document>(PROVISIONING_COLLECTION)
            .delete_one(doc! { "_id": SETTINGS_ID })
            .await?;
        Ok(())
    })
}

/// Nome predefinito di MongoDB dell'indice delle linee in più.
const EXTRA_LINES_INDEX: &str = "extra_lines.extension_1";

/// Indice dell'interno delle linee in più dei telefoni (limite per interno,
/// riferimenti). Nessun documento cambia: i campi nuovi hanno un predefinito.
fn phone_lines_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(PHONES_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "extra_lines.extension": 1 })
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie l'indice e cancella i modelli dei tasti. I campi nuovi dei
/// telefoni restano, ignorati dalle versioni precedenti.
fn phone_lines_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        drop_index_if_present(db, PHONES_COLLECTION, EXTRA_LINES_INDEX).await?;
        db.collection::<Document>(PHONE_KEY_TEMPLATES_COLLECTION)
            .drop()
            .await?;
        Ok(())
    })
}

/// File personalizzati e scelte dei firmware: nessun indice, le collezioni
/// nascono alla prima scrittura.
fn file_templates_up(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

/// Cancella i file personalizzati e le scelte dei firmware del tenant.
fn file_templates_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(PHONE_FILE_TEMPLATES_COLLECTION)
            .drop()
            .await?;
        db.collection::<Document>(PROVISIONING_COLLECTION)
            .delete_one(doc! { "_id": FIRMWARE_DOC_ID })
            .await?;
        Ok(())
    })
}

/// SIP su TLS: interni e trunk senza cifratura (`nessuna`), trunk su `udp`.
fn sip_tls_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(EXTENSIONS_COLLECTION)
            .update_many(
                doc! { "encryption": { "$exists": false } },
                doc! { "$set": { "encryption": "nessuna" } },
            )
            .await?;
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! { "transport": { "$exists": false } },
                doc! { "$set": { "transport": "udp" } },
            )
            .await?;
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! { "encryption": { "$exists": false } },
                doc! { "$set": { "encryption": "nessuna" } },
            )
            .await?;
        Ok(())
    })
}

/// Toglie i campi del SIP su TLS e riporta a `udp` i telefoni `tls`.
fn sip_tls_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(EXTENSIONS_COLLECTION)
            .update_many(doc! {}, doc! { "$unset": { "encryption": "" } })
            .await?;
        db.collection::<Document>(TRUNKS_COLLECTION)
            .update_many(
                doc! {},
                doc! { "$unset": { "transport": "", "encryption": "" } },
            )
            .await?;
        db.collection::<Document>(PHONES_COLLECTION)
            .update_many(
                doc! { "transport": "tls" },
                doc! { "$set": { "transport": "udp" } },
            )
            .await?;
        db.collection::<Document>(PHONES_COLLECTION)
            .update_many(
                doc! { "last_refused.reason": { "$exists": true } },
                doc! { "$unset": { "last_refused.reason": "" } },
            )
            .await?;
        Ok(())
    })
}

/// TFTP: `up` non cambia documenti (i valori nuovi arrivano solo con gli
/// scaricamenti), nessun indice.
fn tftp_up(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

/// Riporta i valori del TFTP a quelli che un binario precedente conosce:
/// schema `tftp` in `http` e motivo `secure_config_over_tftp` in
/// `secure_config_over_http`.
fn tftp_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let phones = db.collection::<Document>(PHONES_COLLECTION);
        phones
            .update_many(
                doc! { "last_fetch.scheme": "tftp" },
                doc! { "$set": { "last_fetch.scheme": "http" } },
            )
            .await?;
        phones
            .update_many(
                doc! { "last_refused.reason": "secure_config_over_tftp" },
                doc! { "$set": { "last_refused.reason": "secure_config_over_http" } },
            )
            .await?;
        Ok(())
    })
}

/// Indici della rubrica condivisa: chiave dei numeri (ricerca del nome e
/// duplicati) e ordine dell'elenco. Nessun documento cambia.
fn contacts_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Document>(CONTACTS_COLLECTION);
        coll.create_index(
            IndexModel::builder()
                .keys(doc! { "numbers.key": 1 })
                .build(),
        )
        .await?;
        coll.create_index(
            IndexModel::builder()
                .keys(doc! { "sort_key": 1, "_id": 1 })
                .build(),
        )
        .await?;
        Ok(())
    })
}

/// Cancella i contatti e le impostazioni della rubrica e toglie il
/// contatto dalle parti dei record del registro.
fn contacts_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(CONTACTS_COLLECTION)
            .drop()
            .await?;
        db.collection::<Document>(SETTINGS_COLLECTION)
            .delete_one(doc! { "_id": CONTACTS_SETTINGS_ID })
            .await?;
        db.collection::<Document>(CDR_COLLECTION)
            .update_many(
                doc! { "$or": [
                    { "caller.contact": { "$exists": true } },
                    { "callee.contact": { "$exists": true } },
                ] },
                doc! { "$unset": { "caller.contact": "", "callee.contact": "" } },
            )
            .await?;
        Ok(())
    })
}

/// Nome dell'indice unico parziale del legame utente-interno.
const EXTENSION_USER_INDEX: &str = "user_id_1";

/// Contatti personali e legame utente-interno: indici di `personal_contacts`
/// (chiave dei numeri e ordine dell'elenco, sempre per proprietario) e
/// indice unico parziale `user_id_1` su `extensions`. Nessun documento cambia.
fn personal_contacts_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION);
        coll.create_index(
            IndexModel::builder()
                .keys(doc! { "owner": 1, "numbers.key": 1 })
                .build(),
        )
        .await?;
        coll.create_index(
            IndexModel::builder()
                .keys(doc! { "owner": 1, "sort_key": 1, "_id": 1 })
                .build(),
        )
        .await?;
        db.collection::<Document>(EXTENSIONS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "user_id": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(EXTENSION_USER_INDEX.to_string())
                            .unique(true)
                            .partial_filter_expression(doc! { "user_id": { "$type": "string" } })
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Cancella i contatti e le scelte personali, toglie l'indice del legame e
/// il campo `user_id` degli interni.
fn personal_contacts_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
            .drop()
            .await?;
        db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
            .drop()
            .await?;
        drop_index_if_present(db, EXTENSIONS_COLLECTION, EXTENSION_USER_INDEX).await?;
        db.collection::<Document>(EXTENSIONS_COLLECTION)
            .update_many(
                doc! { "user_id": { "$exists": true } },
                doc! { "$unset": { "user_id": "" } },
            )
            .await?;
        Ok(())
    })
}

/// Directory per i telefoni: `up` non scrive (campi assenti = predefiniti,
/// nessun indice nuovo).
fn phone_directory_up(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

/// Toglie quello che un binario precedente non conosce: `last_directory` e
/// `last_personal` dei telefoni, le impostazioni della directory, la scelta
/// `phone_directory` e i tasti `directory` di telefoni e modelli dei tasti
/// (che non saprebbe leggere).
fn phone_directory_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let phones = db.collection::<Document>(PHONES_COLLECTION);
        phones
            .update_many(
                doc! { "$or": [
                    { "last_directory": { "$exists": true } },
                    { "last_personal": { "$exists": true } },
                ] },
                doc! { "$unset": { "last_directory": "", "last_personal": "" } },
            )
            .await?;
        let directory_key = doc! { "keys": { "kind.type": "directory" } };
        phones
            .update_many(
                doc! { "keys.kind.type": "directory" },
                doc! { "$pull": directory_key.clone() },
            )
            .await?;
        db.collection::<Document>(PHONE_KEY_TEMPLATES_COLLECTION)
            .update_many(
                doc! { "keys.kind.type": "directory" },
                doc! { "$pull": directory_key },
            )
            .await?;
        db.collection::<Document>(PROVISIONING_COLLECTION)
            .delete_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
            .await?;
        db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
            .update_many(
                doc! { "phone_directory": { "$exists": true } },
                doc! { "$unset": { "phone_directory": "" } },
            )
            .await?;
        Ok(())
    })
}

/// Indici unici degli attuatori, con i nomi predefiniti di MongoDB.
const ACTUATOR_NUMBER_INDEX: &str = "number_1";
const ACTUATOR_NAME_INDEX: &str = "name_lower_1";

fn actuators_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let actuators = db.collection::<Document>(ACTUATORS_COLLECTION);
        for keys in [doc! { "number": 1 }, doc! { "name_lower": 1 }] {
            actuators
                .create_index(
                    IndexModel::builder()
                        .keys(keys)
                        .options(IndexOptions::builder().unique(true).build())
                        .build(),
                )
                .await?;
        }
        Ok(())
    })
}

/// Toglie i due indici; i documenti restano.
fn actuators_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        for name in [ACTUATOR_NUMBER_INDEX, ACTUATOR_NAME_INDEX] {
            drop_index_if_present(db, ACTUATORS_COLLECTION, name).await?;
        }
        Ok(())
    })
}

/// Indice unico del nome degli instradamenti dinamici (nome predefinito di
/// MongoDB).
const DYNAMIC_ROUTE_NAME_INDEX: &str = "name_1";

fn dynamic_routes_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(DYNAMIC_ROUTES_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "name": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie l'indice; i documenti restano.
fn dynamic_routes_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        drop_index_if_present(db, DYNAMIC_ROUTES_COLLECTION, DYNAMIC_ROUTE_NAME_INDEX).await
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
        MigrationStep {
            version: 3,
            description: "indici del registro chiamate (TTL su ended_at di 3 mesi, started_at, numeri e interni di ricerca)",
            up: cdr_indexes_up,
            down: cdr_indexes_down,
        },
        MigrationStep {
            version: 4,
            description: "indice dei riferimenti fra orari (rules.schedule_ref)",
            up: schedule_indexes_up,
            down: schedule_indexes_down,
        },
        MigrationStep {
            version: 5,
            description: "regole delle rotte: rotte in uscita col trunk unico nel gruppo «altrimenti» in ordine, regole vuote (down: torna il primo trunk, regole e altri trunk persi)",
            up: route_rules_up,
            down: route_rules_down,
        },
        MigrationStep {
            version: 6,
            description: "indice unico del codice telefono degli audio (solo dove c'è)",
            up: sound_indexes_up,
            down: sound_indexes_down,
        },
        MigrationStep {
            version: 7,
            description: "trunk senza «accetta numeri non miei» a false, indici unici dei numeri di IVR e ring group (solo dove c'è; down toglie gli indici e lascia il campo)",
            up: call_apps_up,
            down: call_apps_down,
        },
        MigrationStep {
            version: 8,
            description: "cellulare «dopo» diventato follow-me attivo (squillo iniziale = ritardo, un passo esterno di 30 s senza conferma), indice unico delle copie degli operatori entrati (down: torna il cellulare dai follow-me con quella forma)",
            up: follow_me_up,
            down: follow_me_down,
        },
        MigrationStep {
            version: 9,
            description: "indici unici dei lotti di parcheggio (nome, numero) e degli slot occupati (lotto e slot); down toglie gli indici",
            up: parking_up,
            down: parking_down,
        },
        MigrationStep {
            version: 10,
            description: "indici unici dei gruppi di paging (numero) e dei filtri segretaria (interno); down toglie gli indici",
            up: paging_filter_up,
            down: paging_filter_down,
        },
        MigrationStep {
            version: 11,
            description: "indici di caselle vocali e conferenze: nome unico delle sale, chiave unica degli avvisi email, sessioni per sala; down toglie gli indici",
            up: voicemail_conference_up,
            down: voicemail_conference_down,
        },
        MigrationStep {
            version: 12,
            description: "indici delle registrazioni: file unico, fine del tratto, linkedid, inizio decrescente; down toglie gli indici",
            up: recordings_up,
            down: recordings_down,
        },
        MigrationStep {
            version: 13,
            description: "telefoni e provisioning: indice dell'interno dei telefoni, TTL dei telefoni sconosciuti (down: cancella phones, provisioning_unknown e il documento settings di provisioning)",
            up: provisioning_up,
            down: provisioning_down,
        },
        MigrationStep {
            version: 14,
            description: "linee in più dei telefoni: indice di extra_lines.extension (down: toglie l'indice e cancella phone_key_templates)",
            up: phone_lines_up,
            down: phone_lines_down,
        },
        MigrationStep {
            version: 15,
            description: "file personalizzati e scelte dei firmware: nessun indice (down: cancella phone_file_templates e il documento firmware di provisioning)",
            up: file_templates_up,
            down: file_templates_down,
        },
        MigrationStep {
            version: 16,
            description: "SIP su TLS: cifratura degli interni e dei trunk, trasporto dei trunk (down: toglie i campi, riporta a udp i telefoni tls e toglie il motivo dei rifiuti)",
            up: sip_tls_up,
            down: sip_tls_down,
        },
        MigrationStep {
            version: 17,
            description: "TFTP: nessun cambio dei documenti né indici (down: last_fetch.scheme tftp diventa http e last_refused.reason secure_config_over_tftp diventa secure_config_over_http)",
            up: tftp_up,
            down: tftp_down,
        },
        MigrationStep {
            version: 18,
            description: "rubrica condivisa: indici di contacts (numbers.key, sort_key e _id) (down: cancella contacts, il documento contacts di tenant_settings e toglie caller.contact e callee.contact dal registro)",
            up: contacts_up,
            down: contacts_down,
        },
        MigrationStep {
            version: 19,
            description: "contatti personali e legame utente-interno: indici di personal_contacts (owner con numbers.key, e con sort_key e _id) e indice unico parziale extensions.user_id_1 (down: cancella personal_contacts e personal_settings, toglie l'indice e il campo user_id degli interni)",
            up: personal_contacts_up,
            down: personal_contacts_down,
        },
        MigrationStep {
            version: 20,
            description: "directory per i telefoni: nessuna scrittura (down: toglie last_directory e last_personal dai telefoni, cancella il documento directory di provisioning, toglie phone_directory da personal_settings e i tasti directory da phones e phone_key_templates)",
            up: phone_directory_up,
            down: phone_directory_down,
        },
        MigrationStep {
            version: 21,
            description: "attuatori: indici unici di actuators (number, name_lower) (down: toglie gli indici)",
            up: actuators_up,
            down: actuators_down,
        },
        MigrationStep {
            version: 22,
            description: "instradamenti dinamici: indice unico di dynamic_routes",
            up: dynamic_routes_up,
            down: dynamic_routes_down,
        },
    ],
};
