//! Contatti personali e legame utente-interno (Fase 3, pezzo 7): migrazione
//! 19 e scelte personali. Con MongoDB: sotto `flock`.

use crate::common;

use futures::TryStreamExt;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::contacts::{
    CONTACTS_COLLECTION, ContactFields, ContactNumber, ContactPatch, ContactStore, ImportMode,
    LinkError, MAX_PERSONAL_CONTACTS, NumberType, PERSONAL_CONTACTS_COLLECTION,
    PERSONAL_SETTINGS_COLLECTION, PersonalRekey, PersonalSettings, extension_of, link_user,
    linkable_users, linked_user, lookup_keys, number_key, parse_import, plan_import, purge_orphans,
    purge_user_data, save_personal_settings,
};
use yggdrasil_telephony::extension::{
    create_extension, find_extension, set_extension_options, set_extension_pin,
    set_outbound_caller_id, update_extension,
};

async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("personale").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

async fn indexes(db: &mongodb::Database, collection: &str) -> Vec<(String, Document, Document)> {
    db.collection::<Document>(collection)
        .list_indexes()
        .await
        .unwrap()
        .map_ok(|index| {
            let options = index.options.unwrap_or_default();
            let partial = options.partial_filter_expression.unwrap_or_default();
            (options.name.unwrap_or_default(), index.keys, partial)
        })
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
async fn migration_19_up_creates_indexes_and_down_drops_data() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;

    let personal = indexes(&db, PERSONAL_CONTACTS_COLLECTION).await;
    let keys_of = |name: &str| {
        personal
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|i| i.1.clone())
    };
    assert_eq!(
        keys_of("owner_1_numbers.key_1"),
        Some(doc! { "owner": 1, "numbers.key": 1 })
    );
    assert_eq!(
        keys_of("owner_1_sort_key_1__id_1"),
        Some(doc! { "owner": 1, "sort_key": 1, "_id": 1 })
    );
    let link = indexes(&db, "extensions").await;
    let user_index = link.iter().find(|(n, _, _)| n == "user_id_1").unwrap();
    assert_eq!(user_index.1, doc! { "user_id": 1 });
    assert_eq!(user_index.2, doc! { "user_id": { "$type": "string" } });

    // Unico e parziale: due interni senza `user_id` convivono, due con lo
    // stesso no.
    let extensions = db.collection::<Document>("extensions");
    extensions
        .insert_many([doc! { "_id": "100" }, doc! { "_id": "101" }])
        .await
        .unwrap();
    extensions
        .insert_one(doc! { "_id": "102", "user_id": "u1" })
        .await
        .unwrap();
    assert!(
        extensions
            .insert_one(doc! { "_id": "103", "user_id": "u1" })
            .await
            .is_err()
    );

    // Dati scritti con la migrazione su.
    db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
        .insert_one(doc! { "owner": "u1", "first_name": "Mario" })
        .await
        .unwrap();
    db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
        .insert_one(doc! { "_id": "u1", "caller_name": false })
        .await
        .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 18).await.unwrap();
    let names = db.list_collection_names().await.unwrap();
    assert!(!names.contains(&PERSONAL_CONTACTS_COLLECTION.to_string()));
    assert!(!names.contains(&PERSONAL_SETTINGS_COLLECTION.to_string()));
    assert!(
        indexes(&db, "extensions")
            .await
            .iter()
            .all(|(n, _, _)| n != "user_id_1")
    );
    assert_eq!(
        extensions
            .count_documents(doc! { "user_id": { "$exists": true } })
            .await
            .unwrap(),
        0
    );
    // Gli interni restano.
    assert_eq!(extensions.count_documents(doc! {}).await.unwrap(), 3);

    // Di nuovo su: gli indici tornano.
    let applied = apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![19, 20, 21, 22]);
    assert!(
        indexes(&db, "extensions")
            .await
            .iter()
            .any(|(n, _, _)| n == "user_id_1")
    );
}

#[tokio::test]
async fn settings_absent_is_caller_name_true() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let settings = yggdrasil_telephony::contacts::load_personal_settings(&db, "u1")
        .await
        .unwrap();
    assert_eq!(
        settings,
        PersonalSettings {
            caller_name: true,
            phone_directory: false,
        }
    );
}

fn fields(first: &str, last: &str, number: &str) -> ContactFields {
    ContactFields {
        first_name: first.to_string(),
        last_name: last.to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    }
}

async fn add_users(db: &mongodb::Database, ids: &[&str]) {
    let users = db.collection::<Document>("users");
    for id in ids {
        users
            .insert_one(doc! {
                "_id": *id, "username": format!("user-{id}"),
                "display_name": format!("Utente {id}"), "email": "x@example.org",
                "password_hash": "h",
            })
            .await
            .unwrap();
    }
}

async fn extension(db: &mongodb::Database, number: &str) {
    create_extension(db, number, &format!("Interno {number}"), "personale")
        .await
        .unwrap();
}

#[tokio::test]
async fn every_method_is_owner_scoped() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let a = ContactStore::personal(&db, "ua");
    let b = ContactStore::personal(&db, "ub");
    let mine = a
        .create(fields("Mario", "Rossi", "0612345678"), "ua", "IT")
        .await
        .unwrap();
    let theirs = b
        .create(fields("Luigi", "Bianchi", "0687654321"), "ub", "IT")
        .await
        .unwrap();
    let theirs_same = b
        .create(fields("Anna", "Verdi", "0612345678"), "ub", "IT")
        .await
        .unwrap();

    assert_eq!(a.count().await.unwrap(), 1);
    assert_eq!(b.count().await.unwrap(), 2);
    let list = a.list("", 0).await.unwrap();
    assert_eq!(list.total, 1);
    assert_eq!(list.items[0].id, mine.id);
    assert_eq!(a.list("Luigi", 0).await.unwrap().total, 0);
    assert_eq!(a.search_all("").await.unwrap().len(), 1);
    assert_eq!(a.all_ids().await.unwrap(), vec![mine.id]);

    // Un id altrui è come uno inesistente.
    let missing = ObjectId::new();
    assert!(a.get(theirs.id).await.unwrap().is_none());
    assert!(a.get(missing).await.unwrap().is_none());
    let patch = ContactPatch {
        first_name: Some("X".to_string()),
        ..ContactPatch::default()
    };
    let foreign = a
        .update(theirs.id, patch.clone(), "ua", "IT")
        .await
        .unwrap_err();
    let absent = a.update(missing, patch, "ua", "IT").await.unwrap_err();
    assert_eq!(foreign.to_string(), absent.to_string());
    assert!(matches!(foreign, TelephonyError::NotFound(_)));
    assert!(!a.delete(theirs.id).await.unwrap());
    assert_eq!(a.delete_many(&[theirs.id, missing]).await.unwrap(), 0);
    assert_eq!(b.count().await.unwrap(), 2);
    assert_eq!(b.get(theirs.id).await.unwrap().unwrap().first_name, "Luigi");

    // Chiavi: A vede solo il proprio contatto con quel numero.
    let keys = lookup_keys("0612345678", "IT");
    let found = a.find_by_keys(&keys).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, mine.id);
    assert_eq!(b.find_by_keys(&keys).await.unwrap().len(), 1);
    let key = number_key("0612345678", "IT").unwrap();
    assert_eq!(
        a.duplicates(std::slice::from_ref(&key), None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        a.duplicates(&[key], Some(mine.id))
            .await
            .unwrap()
            .is_empty(),
        "il duplicato dell'altro proprietario non si vede"
    );
    assert_eq!(a.directory(10, "").await.unwrap().len(), 1);
    assert_eq!(a.directory(10, "Luigi").await.unwrap().len(), 0);

    // Importazione: l'id altrui è sconosciuto, `sostituisci` non tocca l'altro.
    let csv = format!(
        "ID,Nome,Numero ufficio\n{},Hack,0611111111\n",
        theirs_same.id.to_hex()
    );
    let existing = a.all_ids().await.unwrap().into_iter().collect();
    let file = parse_import(csv.as_bytes()).unwrap();
    let plan = plan_import(
        &existing,
        &std::collections::HashMap::new(),
        1,
        file,
        ImportMode::Sostituisci,
    );
    assert!(plan.update.is_empty());
    assert_eq!(plan.errors.len(), 1);
    assert_eq!(
        plan.errors[0].message,
        "L'ID non corrisponde a nessun contatto"
    );
    let csv = "Nome,Numero ufficio\nNuovo,0622222222\n";
    let file = parse_import(csv.as_bytes()).unwrap();
    let plan = plan_import(
        &existing,
        &std::collections::HashMap::new(),
        1,
        file,
        ImportMode::Sostituisci,
    );
    let counts = a.apply_import(&plan, "ua", "IT").await.unwrap();
    assert_eq!((counts.created, counts.updated, counts.deleted), (1, 0, 1));
    assert_eq!(b.count().await.unwrap(), 2);
    let owners = db
        .collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
        .count_documents(doc! { "owner": "ua" })
        .await
        .unwrap();
    assert_eq!(owners, 1);
    // Un piano con un id altrui non scrive nulla di altrui nemmeno a mano.
    let mut forged = plan.clone();
    forged.update = vec![(theirs.id, fields("Hack", "", "0633333333"))];
    forged.delete = vec![theirs.id];
    let counts = a.apply_import(&forged, "ua", "IT").await.unwrap();
    assert_eq!((counts.updated, counts.deleted), (0, 0));
    assert_eq!(b.get(theirs.id).await.unwrap().unwrap().first_name, "Luigi");

    // Rekey del proprietario: solo i suoi.
    assert_eq!(b.rekey("IT").await.unwrap(), 0);
}

#[tokio::test]
async fn personal_and_shared_are_disjoint() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let shared = ContactStore::shared(&db);
    let a = ContactStore::personal(&db, "ua");
    let s = shared
        .create(fields("Condiviso", "Uno", "0611000001"), "admin", "IT")
        .await
        .unwrap();
    let p = a
        .create(fields("Personale", "Uno", "0611000002"), "ua", "IT")
        .await
        .unwrap();
    assert_eq!(shared.count().await.unwrap(), 1);
    assert_eq!(a.count().await.unwrap(), 1);
    assert!(shared.get(p.id).await.unwrap().is_none());
    assert!(a.get(s.id).await.unwrap().is_none());
    assert_eq!(shared.list("", 0).await.unwrap().items[0].id, s.id);
    let raw = db
        .collection::<Document>(CONTACTS_COLLECTION)
        .find_one(doc! { "_id": s.id })
        .await
        .unwrap()
        .unwrap();
    assert!(!raw.contains_key("owner"));
    let raw = db
        .collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
        .find_one(doc! { "_id": p.id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.get_str("owner"), Ok("ua"));
}

#[tokio::test]
async fn personal_limit_is_per_user() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let a = ContactStore::personal(&db, "ua");
    let documents: Vec<Document> = (0..MAX_PERSONAL_CONTACTS)
        .map(|i| doc! { "owner": "ua", "first_name": format!("c{i}") })
        .collect();
    db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
        .insert_many(documents)
        .await
        .unwrap();
    assert_eq!(a.count().await.unwrap(), MAX_PERSONAL_CONTACTS);
    let error = a
        .create(fields("Uno", "In più", "0611000003"), "ua", "IT")
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        TelephonyError::Conflict("Contatti personali pieni: al massimo 2000 contatti".to_string())
            .to_string()
    );
    // Un altro utente non è toccato.
    let b = ContactStore::personal(&db, "ub");
    b.create(fields("Uno", "B", "0611000004"), "ub", "IT")
        .await
        .unwrap();
}

#[tokio::test]
async fn import_unknown_or_foreign_id_is_the_same_error() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let a = ContactStore::personal(&db, "ua");
    let b = ContactStore::personal(&db, "ub");
    let theirs = b
        .create(fields("Luigi", "B", "0687654321"), "ub", "IT")
        .await
        .unwrap();
    let existing = a.all_ids().await.unwrap().into_iter().collect();
    let message = |id: ObjectId| {
        let csv = format!("ID,Nome,Numero ufficio\n{},X,0611000009\n", id.to_hex());
        let file = parse_import(csv.as_bytes()).unwrap();
        let plan = plan_import(
            &existing,
            &std::collections::HashMap::new(),
            0,
            file,
            ImportMode::Aggiungi,
        );
        assert_eq!(plan.errors.len(), 1);
        (
            plan.errors[0].column.clone(),
            plan.errors[0].message.clone(),
        )
    };
    assert_eq!(message(theirs.id), message(ObjectId::new()));
}

#[tokio::test]
async fn link_is_one_to_one() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_users(&db, &["u1", "u2"]).await;
    extension(&db, "100").await;
    extension(&db, "101").await;

    assert_eq!(linked_user(&db, "100").await.unwrap(), None);
    link_user(&db, "100", Some("u1")).await.unwrap();
    assert_eq!(
        linked_user(&db, "100").await.unwrap().as_deref(),
        Some("u1")
    );
    let linked = extension_of(&db, "u1").await.unwrap().unwrap();
    assert_eq!(linked.number, "100");
    assert_eq!(linked.display_name, "Interno 100");
    // Rifare lo stesso legame è innocuo.
    link_user(&db, "100", Some("u1")).await.unwrap();
    // Lo stesso utente su un altro interno.
    assert_eq!(
        link_user(&db, "101", Some("u1")).await.unwrap_err(),
        LinkError::AlreadyLinked {
            extension: "100".to_string()
        }
    );
    assert_eq!(linked_user(&db, "101").await.unwrap(), None);
    let users = linkable_users(&db).await.unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].username, "user-u1");
    assert_eq!(users[0].extension.as_deref(), Some("100"));
    assert_eq!(users[1].extension, None);

    // Scollegare e legare altrove.
    link_user(&db, "100", None).await.unwrap();
    assert_eq!(linked_user(&db, "100").await.unwrap(), None);
    assert!(extension_of(&db, "u1").await.unwrap().is_none());
    link_user(&db, "101", Some("u1")).await.unwrap();
    assert_eq!(
        extension_of(&db, "u1").await.unwrap().unwrap().number,
        "101"
    );
    // Un altro utente sullo stesso interno: rifiutato, il legame resta
    // (va scollegato prima, niente sostituzioni implicite).
    assert_eq!(
        link_user(&db, "101", Some("u2")).await.unwrap_err(),
        LinkError::ExtensionTaken
    );
    assert_eq!(
        linked_user(&db, "101").await.unwrap().as_deref(),
        Some("u1")
    );
    assert_eq!(
        extension_of(&db, "u1").await.unwrap().unwrap().number,
        "101"
    );
    assert!(extension_of(&db, "u2").await.unwrap().is_none());
    // Scollegato, l'interno si lega all'altro utente.
    link_user(&db, "101", None).await.unwrap();
    link_user(&db, "101", Some("u2")).await.unwrap();
    assert_eq!(
        linked_user(&db, "101").await.unwrap().as_deref(),
        Some("u2")
    );
}

#[tokio::test]
async fn link_rejects_hot_desk_unknown_user_and_extension() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_users(&db, &["u1"]).await;
    extension(&db, "100").await;
    extension(&db, "190").await;
    set_extension_options(&db, "190", None, 1, None, true)
        .await
        .unwrap();
    assert_eq!(
        link_user(&db, "190", Some("u1")).await.unwrap_err(),
        LinkError::HotDesk
    );
    assert_eq!(
        link_user(&db, "100", Some("nessuno")).await.unwrap_err(),
        LinkError::UnknownUser
    );
    assert_eq!(
        link_user(&db, "999", Some("u1")).await.unwrap_err(),
        LinkError::UnknownExtension
    );
    assert_eq!(
        link_user(&db, "999", None).await.unwrap_err(),
        LinkError::UnknownExtension
    );
    assert_eq!(extension_of(&db, "u1").await.unwrap(), None);
}

#[tokio::test]
async fn existing_updates_keep_user_id() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_users(&db, &["u1"]).await;
    extension(&db, "100").await;
    link_user(&db, "100", Some("u1")).await.unwrap();
    let kept = |db: mongodb::Database| async move {
        find_extension(&db, "100").await.unwrap().unwrap().user_id
    };

    update_extension(&db, "100", "Nuovo nome").await.unwrap();
    assert_eq!(kept(db.clone()).await.as_deref(), Some("u1"));
    set_extension_options(&db, "100", None, 2, None, false)
        .await
        .unwrap();
    assert_eq!(kept(db.clone()).await.as_deref(), Some("u1"));
    set_outbound_caller_id(&db, "100", Some("0611000000"))
        .await
        .unwrap();
    assert_eq!(kept(db.clone()).await.as_deref(), Some("u1"));
    set_extension_pin(&db, "personale", "100", "1234")
        .await
        .unwrap();
    assert_eq!(kept(db.clone()).await.as_deref(), Some("u1"));
    set_extension_options(&db, "100", None, 2, None, false)
        .await
        .unwrap();
    assert_eq!(kept(db.clone()).await.as_deref(), Some("u1"));
}

#[tokio::test]
async fn linked_user_ignores_missing_user() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extension(&db, "100").await;
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "user_id": "fantasma" } },
        )
        .await
        .unwrap();
    assert_eq!(linked_user(&db, "100").await.unwrap(), None);
    assert_eq!(linked_user(&db, "999").await.unwrap(), None);
    add_users(&db, &["fantasma"]).await;
    assert_eq!(
        linked_user(&db, "100").await.unwrap().as_deref(),
        Some("fantasma")
    );
}

#[tokio::test]
async fn purge_user_data_removes_contacts_settings_and_link() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_users(&db, &["u1", "u2"]).await;
    extension(&db, "100").await;
    extension(&db, "101").await;
    link_user(&db, "100", Some("u1")).await.unwrap();
    link_user(&db, "101", Some("u2")).await.unwrap();
    for owner in ["u1", "u2"] {
        let store = ContactStore::personal(&db, owner);
        for n in 0..3 {
            store
                .create(
                    fields("C", &n.to_string(), &format!("06110000{n}0")),
                    owner,
                    "IT",
                )
                .await
                .unwrap();
        }
        save_personal_settings(
            &db,
            owner,
            &PersonalSettings {
                caller_name: false,
                phone_directory: false,
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(purge_user_data(&db, "u1").await.unwrap(), 3);
    assert_eq!(ContactStore::personal(&db, "u1").count().await.unwrap(), 0);
    assert_eq!(ContactStore::personal(&db, "u2").count().await.unwrap(), 3);
    assert!(
        db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
            .find_one(doc! { "_id": "u1" })
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        yggdrasil_telephony::contacts::load_personal_settings(&db, "u2")
            .await
            .unwrap(),
        PersonalSettings {
            caller_name: false,
            phone_directory: false,
        }
    );
    let ext = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(ext.user_id, None);
    assert!(
        !db.collection::<Document>("extensions")
            .find_one(doc! { "_id": "100" })
            .await
            .unwrap()
            .unwrap()
            .contains_key("user_id")
    );
    assert_eq!(
        linked_user(&db, "101").await.unwrap().as_deref(),
        Some("u2")
    );
    assert_eq!(purge_user_data(&db, "u1").await.unwrap(), 0);
}

#[tokio::test]
async fn purge_orphans_removes_data_and_links() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_users(&db, &["vivo"]).await;
    extension(&db, "100").await;
    extension(&db, "101").await;
    extension(&db, "102").await;
    link_user(&db, "100", Some("vivo")).await.unwrap();
    // Un legame orfano scritto a mano (l'utente non esiste in `users`).
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "101" },
            doc! { "$set": { "user_id": "morto" } },
        )
        .await
        .unwrap();
    for owner in ["vivo", "morto", "solo-contatti"] {
        let store = ContactStore::personal(&db, owner);
        store
            .create(fields("C", owner, "0611000050"), owner, "IT")
            .await
            .unwrap();
    }
    ContactStore::personal(&db, "morto")
        .create(fields("D", "morto", "0611000051"), "morto", "IT")
        .await
        .unwrap();
    save_personal_settings(
        &db,
        "solo-impostazioni",
        &PersonalSettings {
            caller_name: false,
            phone_directory: false,
        },
    )
    .await
    .unwrap();
    save_personal_settings(
        &db,
        "vivo",
        &PersonalSettings {
            caller_name: false,
            phone_directory: false,
        },
    )
    .await
    .unwrap();

    let report = purge_orphans(&db).await.unwrap();
    let mut users = report.users.clone();
    users.sort();
    assert_eq!(
        users,
        vec![
            ("morto".to_string(), 2),
            ("solo-contatti".to_string(), 1),
            ("solo-impostazioni".to_string(), 0),
        ]
    );
    assert_eq!(report.links_removed, 1);
    assert_eq!(
        ContactStore::personal(&db, "vivo").count().await.unwrap(),
        1
    );
    assert_eq!(
        ContactStore::personal(&db, "morto").count().await.unwrap(),
        0
    );
    assert_eq!(
        linked_user(&db, "100").await.unwrap().as_deref(),
        Some("vivo")
    );
    assert_eq!(
        find_extension(&db, "101").await.unwrap().unwrap().user_id,
        None
    );
    assert_eq!(
        db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    // Seconda passata: niente da fare.
    let again = purge_orphans(&db).await.unwrap();
    assert!(again.users.is_empty());
    assert_eq!(again.links_removed, 0);
}

#[tokio::test]
async fn personal_rekey_after_country_change() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for owner in ["ua", "ub"] {
        ContactStore::personal(&db, owner)
            .create(fields("C", owner, "0612345678"), owner, "IT")
            .await
            .unwrap();
    }
    let collection = db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION);
    let before: Vec<Document> = collection
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(PersonalRekey::run(&db, "IT").await.unwrap(), 0);
    let changed = PersonalRekey::run(&db, "FR").await.unwrap();
    assert_eq!(changed, 2);
    let after: Vec<Document> = collection
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let key_it = number_key("0612345678", "IT").unwrap();
    let key_fr = number_key("0612345678", "FR").unwrap();
    assert_ne!(key_it, key_fr);
    for (old, new) in before.iter().zip(after.iter()) {
        let number = |d: &Document| {
            d.get_array("numbers").unwrap()[0]
                .as_document()
                .unwrap()
                .clone()
        };
        assert_eq!(number(old).get_str("key"), Ok(key_it.as_str()));
        assert_eq!(number(new).get_str("key"), Ok(key_fr.as_str()));
        // Solo la chiave cambia.
        let mut a = number(old);
        let mut b = number(new);
        a.remove("key");
        b.remove("key");
        assert_eq!(a, b);
        let mut a = old.clone();
        let mut b = new.clone();
        a.remove("numbers");
        b.remove("numbers");
        assert_eq!(a, b);
    }
    // Più di un blocco da 500.
    let many: Vec<Document> = (0..1200)
        .map(|i| {
            doc! { "owner": format!("o{}", i % 3), "first_name": "x", "numbers": [
                { "type": "ufficio", "number": format!("06{i:08}"), "key": "vecchia", "digits": "1" }
            ] }
        })
        .collect();
    collection.insert_many(many).await.unwrap();
    assert_eq!(PersonalRekey::run(&db, "IT").await.unwrap(), 1202);
    assert_eq!(
        collection
            .count_documents(doc! { "numbers.key": "vecchia" })
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn directory_is_sorted_and_limited() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let a = ContactStore::personal(&db, "ua");
    for (first, last, number) in [
        ("Zeta", "Zeri", "0611000061"),
        ("Alfa", "Abate", "0611000062"),
        ("Mario", "Rossi", "0611000063"),
    ] {
        a.create(fields(first, last, number), "ua", "IT")
            .await
            .unwrap();
    }
    ContactStore::personal(&db, "ub")
        .create(fields("Aaa", "Altrui", "0611000064"), "ub", "IT")
        .await
        .unwrap();
    let all = a.directory(10, "").await.unwrap();
    let labels: Vec<&str> = all.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels.len(), 3);
    assert!(labels[0].contains("Abate"), "{labels:?}");
    assert!(labels[2].contains("Zeri"), "{labels:?}");
    assert_eq!(all[0].numbers[0].number, "0611000062");
    assert_eq!(
        all[0].numbers[0].key,
        number_key("0611000062", "IT").unwrap()
    );
    assert_eq!(a.directory(2, "").await.unwrap().len(), 2);
    let found = a.directory(10, "rossi").await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].label.contains("Rossi"));
}
