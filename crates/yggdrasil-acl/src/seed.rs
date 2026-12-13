use crate::module::{Level, Module};
use crate::role::{GrantEntry, Role};
use futures::future::BoxFuture;
use mongodb::Database;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

// Nota sulla priorità dei ruoli built-in (scala 0-99, vedi `lock::can_override`).
//
// `tenant_admin()` e `privacy_admin()` condividono entrambi `priority: 90`.
// Poiché `can_override(acting_priority, lock) = acting_priority >= lock.locked_by_priority`,
// due ruoli con la STESSA priorità possono sbloccare reciprocamente i
// config-lock l'uno dell'altro: `tenant-admin` può quindi attualmente
// sovrascrivere un config-lock impostato da `privacy-admin` e viceversa,
// il che va contro la separazione dei compiti (separation of duties) che
// questi due ruoli dovrebbero garantire tra operazioni e privacy.
//
// Questo è un compromesso accettato per la Fase 0 (nessun altro ruolo
// built-in richiede una priorità distinta ancora) e va rivisto se in
// futuro servirà una separazione di priorità per-ruolo tra tenant-admin
// e privacy-admin.
fn tenant_admin() -> Role {
    Role {
        slug: "tenant-admin".to_string(),
        name: "Tenant Admin".to_string(),
        description: None,
        priority: 90,
        is_system: true,
        grants: vec![
            GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::Trunks,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::Queues,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::Cdr,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::CallRecordings,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::PersonalData,
                level: Level::Nessuno,
            },
        ],
    }
}

// Vedi il commento sopra `tenant_admin()`: stessa priorità 90, stesso
// compromesso accettato riguardo al mutuo override dei config-lock.
fn privacy_admin() -> Role {
    Role {
        slug: "privacy-admin".to_string(),
        name: "Privacy Admin".to_string(),
        description: None,
        priority: 90,
        is_system: true,
        grants: vec![
            GrantEntry {
                module: Module::Extensions,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::Trunks,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::Queues,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::Cdr,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::CallRecordings,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::PersonalData,
                level: Level::Scrittura,
            },
        ],
    }
}

fn seed_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for role in [tenant_admin(), privacy_admin()] {
            let exists = coll
                .find_one(mongodb::bson::doc! { "_id": &role.slug })
                .await?
                .is_some();
            if !exists {
                coll.insert_one(role).await?;
            }
        }
        Ok(())
    })
}

fn remove_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .delete_many(mongodb::bson::doc! {
                "_id": { "$in": ["tenant-admin", "privacy-admin"] }
            })
            .await?;
        Ok(())
    })
}

/// Grant del modulo `Stato` (dashboard della UI) per ciascun ruolo
/// built-in, aggiunte dalla versione 2 del seed. Le grant della versione 1
/// (`tenant_admin()`, `privacy_admin()`) restano quelle originali: un tenant
/// nuovo passa da 1 a 2 come uno già esistente.
///
/// - `tenant-admin`: `Lettura`. Gestisce interni, trunk e code: deve vedere
///   lo stato di Asterisk e MongoDB.
/// - `privacy-admin`: `Nessuno`, esplicito. Il ruolo è separato dalle
///   operazioni (vedi la nota sulla separazione dei compiti sopra) e il seed
///   gli nega già ogni modulo operativo.
const STATO_GRANTS: [(&str, Level); 2] = [
    ("tenant-admin", Level::Lettura),
    ("privacy-admin", Level::Nessuno),
];

/// Aggiunge la grant di `Stato` ai ruoli built-in che non ne hanno una.
/// Una grant già presente (anche cambiata da un amministratore) resta com'è,
/// quindi il passo è idempotente.
fn grant_stato_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, level) in STATO_GRANTS {
            let grant = mongodb::bson::to_bson(&GrantEntry {
                module: Module::Stato,
                level,
            })
            .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": "Stato" } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie ogni grant di `Stato` da TUTTI i ruoli del tenant, non solo dai
/// due built-in: anche un ruolo creato da un amministratore dopo l'`up` può
/// contenerla, e un binario precedente non saprebbe leggere nessun documento
/// con la variante. Dopo il rollback nessun ruolo nomina `Stato`.
fn revoke_stato_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": "Stato" },
                mongodb::bson::doc! { "$pull": { "grants": { "module": "Stato" } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant dei moduli di Fase 1 (`Routes`, `ActiveCalls`) per ciascun ruolo
/// built-in, aggiunte dalla versione 3 del seed. Come per `STATO_GRANTS`,
/// `privacy-admin` ha `Nessuno` esplicito (separazione dei compiti).
const CALLS_GRANTS: [(&str, Module, Level); 4] = [
    ("tenant-admin", Module::Routes, Level::Scrittura),
    ("tenant-admin", Module::ActiveCalls, Level::Lettura),
    ("privacy-admin", Module::Routes, Level::Nessuno),
    ("privacy-admin", Module::ActiveCalls, Level::Nessuno),
];

/// Moduli introdotti dalla versione 3, come sono salvati su MongoDB.
const CALLS_MODULES: [&str; 2] = ["Routes", "ActiveCalls"];

/// Aggiunge le grant di `Routes` e `ActiveCalls` ai ruoli built-in che non
/// ne hanno una per quel modulo; una grant già presente resta com'è
/// (idempotente, come la versione 2).
fn grant_calls_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in CALLS_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie le grant di `Routes` e `ActiveCalls` da TUTTI i ruoli del tenant
/// (stesso motivo di `revoke_stato_from_all_roles`).
fn revoke_calls_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": CALLS_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": CALLS_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant dei moduli delle applicazioni di chiamata per ciascun ruolo
/// built-in, aggiunte dalla versione 4 del seed. Come per `CALLS_GRANTS`,
/// `privacy-admin` ha `Nessuno` esplicito (separazione dei compiti).
const CALL_APPS_GRANTS: [(&str, Module, Level); 6] = [
    ("tenant-admin", Module::Sounds, Level::Scrittura),
    ("tenant-admin", Module::Ivr, Level::Scrittura),
    ("tenant-admin", Module::RingGroups, Level::Scrittura),
    ("privacy-admin", Module::Sounds, Level::Nessuno),
    ("privacy-admin", Module::Ivr, Level::Nessuno),
    ("privacy-admin", Module::RingGroups, Level::Nessuno),
];

/// Moduli introdotti dalla versione 4, come sono salvati su MongoDB.
const CALL_APPS_MODULES: [&str; 3] = ["Sounds", "Ivr", "RingGroups"];

/// Aggiunge le grant dei moduli nuovi ai ruoli built-in che non ne hanno una
/// per quel modulo; una grant già presente resta com'è (idempotente).
fn grant_call_apps_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in CALL_APPS_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie le grant dei moduli nuovi da TUTTI i ruoli del tenant (stesso
/// motivo di `revoke_stato_from_all_roles`).
fn revoke_call_apps_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": CALL_APPS_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": CALL_APPS_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant dei moduli di parcheggio e paging per ciascun ruolo built-in,
/// aggiunte dalla versione 5 del seed (come `CALL_APPS_GRANTS`).
const CALL_SERVICES_GRANTS: [(&str, Module, Level); 4] = [
    ("tenant-admin", Module::Parking, Level::Scrittura),
    ("tenant-admin", Module::Paging, Level::Scrittura),
    ("privacy-admin", Module::Parking, Level::Nessuno),
    ("privacy-admin", Module::Paging, Level::Nessuno),
];

/// Moduli introdotti dalla versione 5, come sono salvati su MongoDB.
const CALL_SERVICES_MODULES: [&str; 2] = ["Parking", "Paging"];

/// Aggiunge le grant dei moduli nuovi ai ruoli built-in che non ne hanno una
/// per quel modulo (idempotente).
fn grant_call_services_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in CALL_SERVICES_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie le grant dei moduli nuovi da TUTTI i ruoli del tenant.
fn revoke_call_services_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": CALL_SERVICES_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": CALL_SERVICES_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant dei moduli di segreteria e conferenze per ciascun ruolo built-in,
/// aggiunte dalla versione 6 del seed (come `CALL_SERVICES_GRANTS`).
const VOICEMAIL_CONF_GRANTS: [(&str, Module, Level); 4] = [
    ("tenant-admin", Module::Voicemail, Level::Scrittura),
    ("tenant-admin", Module::Conferences, Level::Scrittura),
    ("privacy-admin", Module::Voicemail, Level::Nessuno),
    ("privacy-admin", Module::Conferences, Level::Nessuno),
];

/// Moduli introdotti dalla versione 6, come sono salvati su MongoDB.
const VOICEMAIL_CONF_MODULES: [&str; 2] = ["Voicemail", "Conferences"];

/// Aggiunge le grant dei moduli nuovi ai ruoli built-in che non ne hanno una
/// per quel modulo (idempotente).
fn grant_voicemail_conf_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in VOICEMAIL_CONF_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie le grant dei moduli nuovi da TUTTI i ruoli del tenant.
fn revoke_voicemail_conf_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": VOICEMAIL_CONF_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": VOICEMAIL_CONF_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo Phones per ciascun ruolo built-in, aggiunte dalla
/// versione 7 del seed (come `VOICEMAIL_CONF_GRANTS`).
const PHONES_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::Phones, Level::Scrittura),
    ("privacy-admin", Module::Phones, Level::Nessuno),
];

/// Moduli introdotti dalla versione 7, come sono salvati su MongoDB.
const PHONES_MODULES: [&str; 1] = ["Phones"];

/// Aggiunge la grant di Phones ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_phones_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in PHONES_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di Phones da TUTTI i ruoli del tenant.
fn revoke_phones_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": PHONES_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": PHONES_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo Contacts per ciascun ruolo built-in, aggiunte dalla
/// versione 8 del seed (come `PHONES_GRANTS`).
const CONTACTS_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::Contacts, Level::Scrittura),
    ("privacy-admin", Module::Contacts, Level::Nessuno),
];

/// Moduli introdotti dalla versione 8, come sono salvati su MongoDB.
const CONTACTS_MODULES: [&str; 1] = ["Contacts"];

/// Aggiunge la grant di Contacts ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_contacts_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in CONTACTS_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di Contacts da TUTTI i ruoli del tenant.
fn revoke_contacts_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": CONTACTS_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": CONTACTS_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo Users (utenti e ruoli) per ciascun ruolo built-in,
/// aggiunte dalla versione 9 del seed (come `CONTACTS_GRANTS`).
const USERS_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::Users, Level::Scrittura),
    ("privacy-admin", Module::Users, Level::Nessuno),
];

/// Moduli introdotti dalla versione 9, come sono salvati su MongoDB.
const USERS_MODULES: [&str; 1] = ["Users"];

/// Nome dell'indice unico sul nome dei ruoli (versione 9).
const ROLE_NAME_INDEX: &str = "name_1";

/// Aggiunge la grant di Users ai ruoli built-in che non ne hanno una
/// (idempotente) e crea l'indice unico sul nome dei ruoli: dalla Fase 4 i
/// ruoli personalizzati si creano dal pannello e dall'API, e il nome li
/// distingue nelle interfacce.
fn grant_users_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in USERS_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        coll.create_index(
            mongodb::IndexModel::builder()
                .keys(mongodb::bson::doc! { "name": 1 })
                .options(
                    mongodb::options::IndexOptions::builder()
                        .name(ROLE_NAME_INDEX.to_string())
                        .unique(true)
                        .build(),
                )
                .build(),
        )
        .await?;
        Ok(())
    })
}

/// Toglie la grant di Users da TUTTI i ruoli del tenant e l'indice sul
/// nome.
fn revoke_users_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        coll.update_many(
            mongodb::bson::doc! { "grants.module": { "$in": USERS_MODULES.to_vec() } },
            mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": USERS_MODULES.to_vec() } } } },
        )
        .await?;
        coll.drop_index(ROLE_NAME_INDEX).await?;
        Ok(())
    })
}

/// Grant del modulo Applications per ciascun ruolo built-in, aggiunte dalla
/// versione 10 del seed (come `USERS_GRANTS`).
const APPLICATIONS_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::Applications, Level::Scrittura),
    ("privacy-admin", Module::Applications, Level::Nessuno),
];

/// Moduli introdotti dalla versione 10, come sono salvati su MongoDB.
const APPLICATIONS_MODULES: [&str; 1] = ["Applications"];

/// Aggiunge la grant di Applications ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_applications_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in APPLICATIONS_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di Applications da TUTTI i ruoli del tenant.
fn revoke_applications_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": APPLICATIONS_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": APPLICATIONS_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo CallControl per ciascun ruolo built-in, aggiunte dalla
/// versione 11 del seed (come `APPLICATIONS_GRANTS`).
const CALL_CONTROL_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::CallControl, Level::Scrittura),
    ("privacy-admin", Module::CallControl, Level::Nessuno),
];

/// Moduli introdotti dalla versione 11, come sono salvati su MongoDB.
const CALL_CONTROL_MODULES: [&str; 1] = ["CallControl"];

/// Aggiunge la grant di CallControl ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_call_control_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in CALL_CONTROL_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di CallControl da TUTTI i ruoli del tenant.
fn revoke_call_control_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": CALL_CONTROL_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": CALL_CONTROL_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo Presence per ciascun ruolo built-in, aggiunte dalla
/// versione 12 del seed (come `CALL_CONTROL_GRANTS`).
const PRESENCE_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::Presence, Level::Scrittura),
    ("privacy-admin", Module::Presence, Level::Nessuno),
];

/// Moduli introdotti dalla versione 12, come sono salvati su MongoDB.
const PRESENCE_MODULES: [&str; 1] = ["Presence"];

/// Aggiunge la grant di Presence ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_presence_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in PRESENCE_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di Presence da TUTTI i ruoli del tenant.
fn revoke_presence_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": PRESENCE_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": PRESENCE_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo PersonalTokens per ciascun ruolo built-in, aggiunte dalla
/// versione 13 del seed (come `PRESENCE_GRANTS`).
const PERSONAL_TOKENS_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::PersonalTokens, Level::Scrittura),
    ("privacy-admin", Module::PersonalTokens, Level::Nessuno),
];

/// Moduli introdotti dalla versione 13, come sono salvati su MongoDB.
const PERSONAL_TOKENS_MODULES: [&str; 1] = ["PersonalTokens"];

/// Aggiunge la grant di PersonalTokens ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_personal_tokens_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in PERSONAL_TOKENS_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di PersonalTokens da TUTTI i ruoli del tenant.
fn revoke_personal_tokens_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": PERSONAL_TOKENS_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": PERSONAL_TOKENS_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

/// Grant del modulo WebCti per ciascun ruolo built-in, aggiunte dalla
/// versione 14 del seed (come `PERSONAL_TOKENS_GRANTS`).
const WEB_CTI_GRANTS: [(&str, Module, Level); 2] = [
    ("tenant-admin", Module::WebCti, Level::Scrittura),
    ("privacy-admin", Module::WebCti, Level::Nessuno),
];

/// Moduli introdotti dalla versione 14, come sono salvati su MongoDB.
const WEB_CTI_MODULES: [&str; 1] = ["WebCti"];

/// Aggiunge la grant di WebCti ai ruoli built-in che non ne hanno una
/// (idempotente).
fn grant_web_cti_to_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for (slug, module, level) in WEB_CTI_GRANTS {
            let module_name = mongodb::bson::to_bson(&module)
                .map_err(|error| DbError::Connection(error.into()))?;
            let grant = mongodb::bson::to_bson(&GrantEntry { module, level })
                .map_err(|error| DbError::Connection(error.into()))?;
            coll.update_one(
                mongodb::bson::doc! { "_id": slug, "grants.module": { "$ne": module_name } },
                mongodb::bson::doc! { "$push": { "grants": grant } },
            )
            .await?;
        }
        Ok(())
    })
}

/// Toglie la grant di WebCti da TUTTI i ruoli del tenant.
fn revoke_web_cti_from_all_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .update_many(
                mongodb::bson::doc! { "grants.module": { "$in": WEB_CTI_MODULES.to_vec() } },
                mongodb::bson::doc! { "$pull": { "grants": { "module": { "$in": WEB_CTI_MODULES.to_vec() } } } },
            )
            .await?;
        Ok(())
    })
}

pub const SEED_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-acl",
    steps: &[
        MigrationStep {
            version: 1,
            description: "seed ruoli built-in tenant-admin e privacy-admin",
            up: seed_builtin_roles,
            down: remove_builtin_roles,
        },
        MigrationStep {
            version: 2,
            description: "modulo Stato: Lettura a tenant-admin, Nessuno a privacy-admin",
            up: grant_stato_to_builtin_roles,
            down: revoke_stato_from_all_roles,
        },
        MigrationStep {
            version: 3,
            description: "moduli Routes e ActiveCalls: Scrittura e Lettura a tenant-admin, Nessuno a privacy-admin",
            up: grant_calls_to_builtin_roles,
            down: revoke_calls_from_all_roles,
        },
        MigrationStep {
            version: 4,
            description: "moduli Sounds, Ivr e RingGroups: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_call_apps_to_builtin_roles,
            down: revoke_call_apps_from_all_roles,
        },
        MigrationStep {
            version: 5,
            description: "moduli Parking e Paging: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_call_services_to_builtin_roles,
            down: revoke_call_services_from_all_roles,
        },
        MigrationStep {
            version: 6,
            description: "moduli Voicemail e Conferences: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_voicemail_conf_to_builtin_roles,
            down: revoke_voicemail_conf_from_all_roles,
        },
        MigrationStep {
            version: 7,
            description: "modulo Phones: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_phones_to_builtin_roles,
            down: revoke_phones_from_all_roles,
        },
        MigrationStep {
            version: 8,
            description: "modulo Contacts: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_contacts_to_builtin_roles,
            down: revoke_contacts_from_all_roles,
        },
        MigrationStep {
            version: 9,
            description: "modulo Users: Scrittura a tenant-admin, Nessuno a privacy-admin; nome dei ruoli unico",
            up: grant_users_to_builtin_roles,
            down: revoke_users_from_all_roles,
        },
        MigrationStep {
            version: 10,
            description: "modulo Applications: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_applications_to_builtin_roles,
            down: revoke_applications_from_all_roles,
        },
        MigrationStep {
            version: 11,
            description: "modulo CallControl: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_call_control_to_builtin_roles,
            down: revoke_call_control_from_all_roles,
        },
        MigrationStep {
            version: 12,
            description: "modulo Presence: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_presence_to_builtin_roles,
            down: revoke_presence_from_all_roles,
        },
        MigrationStep {
            version: 13,
            description: "modulo PersonalTokens: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_personal_tokens_to_builtin_roles,
            down: revoke_personal_tokens_from_all_roles,
        },
        MigrationStep {
            version: 14,
            description: "modulo WebCti: Scrittura a tenant-admin, Nessuno a privacy-admin",
            up: grant_web_cti_to_builtin_roles,
            down: revoke_web_cti_from_all_roles,
        },
    ],
};
