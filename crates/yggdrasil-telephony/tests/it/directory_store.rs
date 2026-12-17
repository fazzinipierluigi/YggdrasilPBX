//! Directory per i telefoni (Fase 3, pezzo 8): migrazione 20, impostazioni,
//! elenchi e accesso registrato sul telefono. Con MongoDB.

use crate::common;

use mongodb::bson::{Bson, Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::contacts::PERSONAL_SETTINGS_COLLECTION;
use yggdrasil_telephony::provisioning::directory::DIRECTORY_SETTINGS_ID;
use yggdrasil_telephony::provisioning::{
    PHONE_KEY_TEMPLATES_COLLECTION, PHONES_COLLECTION, PROVISIONING_COLLECTION, SETTINGS_ID,
};

async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("rubrica-tel").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn key(index: i32, kind: Document) -> Document {
    doc! { "module": 0, "index": index, "kind": kind, "label": Bson::Null }
}

fn keys() -> Vec<Document> {
    vec![
        key(1, doc! { "type": "line", "line": 1 }),
        key(2, doc! { "type": "directory" }),
        key(3, doc! { "type": "blf", "extension": "101" }),
    ]
}

/// Tipi dei tasti di un documento, nell'ordine.
fn key_types(document: &Document) -> Vec<String> {
    document
        .get_array("keys")
        .unwrap()
        .iter()
        .map(|k| {
            k.as_document()
                .unwrap()
                .get_document("kind")
                .unwrap()
                .get_str("type")
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn migration_20_up_is_noop_and_down_cleans() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let phones = db.collection::<Document>(PHONES_COLLECTION);
    let templates = db.collection::<Document>(PHONE_KEY_TEMPLATES_COLLECTION);
    let provisioning = db.collection::<Document>(PROVISIONING_COLLECTION);
    let personal = db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION);

    // `up` non scrive: si torna a 19 e si riapplica la 20 su dati del pezzo 7.
    rollback_to(&db, &TELEPHONY_MIGRATIONS, 19).await.unwrap();
    phones
        .insert_one(doc! { "_id": "805ec0aa1601", "vendor": "yealink", "keys": keys() })
        .await
        .unwrap();
    personal
        .insert_one(doc! { "_id": "u1", "caller_name": false })
        .await
        .unwrap();
    let before: Vec<Document> = {
        use futures::TryStreamExt;
        phones
            .find(doc! {})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    };
    let applied = apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![20, 21, 22]);
    let after: Vec<Document> = {
        use futures::TryStreamExt;
        phones
            .find(doc! {})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    };
    assert_eq!(after, before);
    assert_eq!(
        personal
            .find_one(doc! { "_id": "u1" })
            .await
            .unwrap()
            .unwrap(),
        doc! { "_id": "u1", "caller_name": false }
    );
    assert!(
        provisioning
            .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
            .await
            .unwrap()
            .is_none()
    );

    // Dati scritti dal pezzo 8.
    phones
        .update_one(
            doc! { "_id": "805ec0aa1601" },
            doc! { "$set": {
                "last_directory": { "at": mongodb::bson::DateTime::now(), "ip": "192.0.2.10",
                    "format": "yealink", "scheme": "https", "entries": 3,
                    "truncated": false, "search": false, "unchanged": false },
                "last_personal": { "at": mongodb::bson::DateTime::now(), "ip": "192.0.2.10",
                    "user_id": "u1", "entries": 2 },
            } },
        )
        .await
        .unwrap();
    phones
        .insert_one(doc! { "_id": "805ec0aa1602", "vendor": "yealink" })
        .await
        .unwrap();
    templates
        .insert_one(doc! { "_id": "yealink/T54W", "keys": keys(),
        "updated_at": mongodb::bson::DateTime::now() })
        .await
        .unwrap();
    provisioning
        .insert_one(doc! { "_id": DIRECTORY_SETTINGS_ID, "enabled": true })
        .await
        .unwrap();
    provisioning
        .insert_one(doc! { "_id": SETTINGS_ID, "token": "t", "resync_min": 60 })
        .await
        .unwrap();
    personal
        .update_one(
            doc! { "_id": "u1" },
            doc! { "$set": { "phone_directory": true } },
        )
        .await
        .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 19).await.unwrap();

    let phone = phones
        .find_one(doc! { "_id": "805ec0aa1601" })
        .await
        .unwrap()
        .unwrap();
    assert!(!phone.contains_key("last_directory"));
    assert!(!phone.contains_key("last_personal"));
    assert_eq!(key_types(&phone), vec!["line", "blf"]);
    // Un telefono senza tasti resta com'è.
    assert_eq!(
        phones
            .find_one(doc! { "_id": "805ec0aa1602" })
            .await
            .unwrap()
            .unwrap(),
        doc! { "_id": "805ec0aa1602", "vendor": "yealink" }
    );
    let template = templates
        .find_one(doc! { "_id": "yealink/T54W" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(key_types(&template), vec!["line", "blf"]);
    assert!(
        provisioning
            .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
            .await
            .unwrap()
            .is_none()
    );
    // Le impostazioni del pezzo 1 restano.
    assert!(
        provisioning
            .find_one(doc! { "_id": SETTINGS_ID })
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        personal
            .find_one(doc! { "_id": "u1" })
            .await
            .unwrap()
            .unwrap(),
        doc! { "_id": "u1", "caller_name": false }
    );

    // Di nuovo su.
    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![20, 21, 22]
    );
}

// ---------------------------------------------------------------------------
// Task 3: impostazioni, elenchi e accesso registrato.

use std::time::{Duration, Instant};

use mongodb::bson::DateTime;
use yggdrasil_telephony::contacts::rules::{search_text, sort_key, stored_numbers};
use yggdrasil_telephony::contacts::{
    CONTACTS_COLLECTION, Contact, ContactFields, ContactNumber, ContactStore, NumberType,
    PersonalSettings, save_personal_settings,
};
use yggdrasil_telephony::provisioning::directory::store::{
    Built, build_lists, load_directory_settings, personal_owner, record_directory, record_personal,
    save_directory_settings, validate_directory_settings,
};
use yggdrasil_telephony::provisioning::directory::{
    DirectoryFormat, DirectoryList, DirectoryQuery, DirectorySettings, JsonList, LastDirectory,
    LastPersonal, NumberKind,
};
use yggdrasil_telephony::provisioning::{FetchScheme, Mac, Phone, find_phone};

const COUNTRY: &str = "IT";

fn on() -> DirectorySettings {
    DirectorySettings {
        enabled: true,
        ..DirectorySettings::default()
    }
}

fn query(q: Option<&str>) -> DirectoryQuery {
    DirectoryQuery {
        q: q.map(str::to_string),
        ..DirectoryQuery::default()
    }
}

async fn add_extension(
    db: &mongodb::Database,
    number: &str,
    name: &str,
    hot_desk: bool,
    user: Option<&str>,
) {
    let mut document = doc! {
        "_id": number, "display_name": name, "sip_username": format!("t-{number}"),
        "sip_password": "segreta", "hot_desk": hot_desk, "created_at": DateTime::now(),
    };
    if let Some(user) = user {
        document.insert("user_id", user);
    }
    db.collection::<Document>("extensions")
        .insert_one(document)
        .await
        .unwrap();
}

async fn add_user(db: &mongodb::Database, id: &str) {
    db.collection::<Document>("users")
        .insert_one(doc! { "_id": id, "username": id })
        .await
        .unwrap();
}

async fn add_phone(db: &mongodb::Database, mac: &str, extension: Option<&str>) -> Phone {
    let mut document = doc! {
        "_id": mac, "vendor": "yealink", "model": "T54W", "created_at": DateTime::now(),
    };
    if let Some(extension) = extension {
        document.insert("extension", extension);
    }
    phones_of(db).insert_one(document).await.unwrap();
    find_phone(db, &Mac::parse(mac).unwrap())
        .await
        .unwrap()
        .unwrap()
}

fn phones_of(db: &mongodb::Database) -> mongodb::Collection<Document> {
    db.collection::<Document>(PHONES_COLLECTION)
}

fn fields(first: &str, last: &str, numbers: &[(NumberType, &str)]) -> ContactFields {
    ContactFields {
        first_name: first.into(),
        last_name: last.into(),
        numbers: numbers
            .iter()
            .map(|(kind, number)| ContactNumber {
                r#type: *kind,
                number: (*number).into(),
            })
            .collect(),
        ..ContactFields::default()
    }
}

async fn add_contact(store: &ContactStore, first: &str, last: &str, number: &str) {
    store
        .create(
            fields(first, last, &[(NumberType::Ufficio, number)]),
            "admin",
            COUNTRY,
        )
        .await
        .unwrap();
}

/// `count` contatti della rubrica condivisa scritti in blocco, come li
/// scrive `ContactStore` (chiavi, ordine e ricerca).
async fn bulk_shared(db: &mongodb::Database, count: usize, surname: &str) {
    let now = DateTime::now();
    let documents: Vec<Contact> = (0..count)
        .map(|i| {
            let fields = fields(
                &format!("Nome{i:05}"),
                surname,
                &[(NumberType::Ufficio, &format!("02 {:07}", 1_000_000 + i))],
            );
            Contact {
                id: mongodb::bson::oid::ObjectId::new(),
                first_name: fields.first_name.clone(),
                last_name: fields.last_name.clone(),
                company: String::new(),
                email: String::new(),
                notes: String::new(),
                numbers: stored_numbers(&fields.numbers, COUNTRY),
                sort_key: sort_key(&fields),
                search: search_text(&fields),
                created_at: now,
                updated_at: now,
                updated_by: "admin".into(),
            }
        })
        .collect();
    for block in documents.chunks(5000) {
        db.collection::<Contact>(CONTACTS_COLLECTION)
            .insert_many(block)
            .await
            .unwrap();
    }
}

fn names(built: &Built) -> Vec<String> {
    built.entries.iter().map(|e| e.name.clone()).collect()
}

fn lists_of(built: &Built) -> Vec<DirectoryList> {
    let mut lists: Vec<DirectoryList> = built.entries.iter().map(|e| e.list).collect();
    lists.dedup();
    lists
}

async fn build(
    db: &mongodb::Database,
    settings: &DirectorySettings,
    phone: &Phone,
    owner: Option<&str>,
    format: DirectoryFormat,
    q: Option<&str>,
) -> Built {
    build_lists(db, settings, phone, owner, format, &query(q), COUNTRY)
        .await
        .unwrap()
}

#[tokio::test]
async fn settings_validation_and_save() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert_eq!(
        load_directory_settings(&db).await.unwrap(),
        DirectorySettings::default()
    );

    let field_of =
        |settings: DirectorySettings| validate_directory_settings(&settings).map_err(|e| e.field);
    assert_eq!(field_of(DirectorySettings::default()), Ok(()));
    assert_eq!(field_of(on()), Ok(()));
    for (max, ok) in [
        (49, false),
        (50, true),
        (5000, true),
        (5001, false),
        (0, false),
    ] {
        let got = field_of(DirectorySettings {
            max_entries: max,
            ..on()
        });
        assert_eq!(got.is_ok(), ok, "max_entries {max}");
        if !ok {
            assert_eq!(got, Err("max_entries"));
        }
    }
    for (refresh, ok) in [(14, false), (15, true), (1440, true), (1441, false)] {
        let got = field_of(DirectorySettings {
            refresh_min: refresh,
            ..on()
        });
        assert_eq!(got.is_ok(), ok, "refresh_min {refresh}");
        if !ok {
            assert_eq!(got, Err("refresh_min"));
        }
    }
    for (prefix, ok) in [
        ("", true),
        ("0", true),
        ("9999", true),
        ("00000", false),
        ("+", false),
        ("a", false),
        (" 0", false),
        ("٣", false),
    ] {
        let got = field_of(DirectorySettings {
            outside_prefix: prefix.into(),
            ..on()
        });
        assert_eq!(got.is_ok(), ok, "outside_prefix {prefix:?}");
        if !ok {
            assert_eq!(got, Err("outside_prefix"));
        }
    }
    // Accesa con tutti gli elenchi spenti: errore; spenta: ammessa.
    let none = DirectorySettings {
        extensions: false,
        shared: false,
        personal: false,
        ..on()
    };
    let error = validate_directory_settings(&none).unwrap_err();
    assert_eq!(error.message, "Scegli almeno un elenco");
    assert_eq!(
        field_of(DirectorySettings {
            enabled: false,
            ..none.clone()
        }),
        Ok(())
    );

    // Un salvataggio non valido non scrive.
    assert!(save_directory_settings(&db, &none, "u1").await.is_err());
    assert!(
        db.collection::<Document>(PROVISIONING_COLLECTION)
            .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
            .await
            .unwrap()
            .is_none()
    );

    let wanted = DirectorySettings {
        enabled: true,
        shared: false,
        max_entries: 200,
        refresh_min: 30,
        outside_prefix: "0".into(),
        // Ignorati: li scrive il salvataggio.
        updated_at: Some(DateTime::from_millis(1)),
        updated_by: Some("altro".into()),
        ..DirectorySettings::default()
    };
    save_directory_settings(&db, &wanted, "u1").await.unwrap();
    let saved = load_directory_settings(&db).await.unwrap();
    assert_eq!(saved.updated_by.as_deref(), Some("u1"));
    assert!(saved.updated_at.unwrap().timestamp_millis() > 1);
    assert_eq!(
        DirectorySettings {
            updated_at: None,
            updated_by: None,
            ..saved
        },
        DirectorySettings {
            updated_at: None,
            updated_by: None,
            ..wanted
        }
    );
    // Documento a sé: le impostazioni del pezzo 1 non lo toccano.
    let document = db
        .collection::<Document>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        document
            .get_i64("max_entries")
            .ok()
            .or(document.get_i32("max_entries").ok().map(i64::from)),
        Some(200)
    );
}

#[tokio::test]
async fn personal_list_needs_every_condition() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_user(&db, "u1").await;
    add_user(&db, "u3").await;
    add_extension(&db, "161", "Pia Dori", false, Some("u1")).await;
    add_extension(&db, "162", "Senza utente", false, None).await;
    add_extension(&db, "163", "Postazione", true, Some("u3")).await;
    add_extension(&db, "164", "Utente cancellato", false, Some("u9")).await;
    for user in ["u1", "u3", "u9"] {
        let store = ContactStore::personal(&db, user);
        add_contact(&store, "Mia", "Zia", "02 7654321").await;
        add_contact(&store, "Mio", "Zio", "333 1234567").await;
        save_personal_settings(
            &db,
            user,
            &PersonalSettings {
                caller_name: true,
                phone_directory: true,
            },
        )
        .await
        .unwrap();
    }
    let personal = DirectoryFormat::YealinkList(DirectoryList::Personali);

    // Tutte le condizioni: i due contatti.
    let phone = add_phone(&db, "805ec0aa1601", Some("161")).await;
    let owner = personal_owner(&db, &phone).await.unwrap();
    assert_eq!(owner.as_deref(), Some("u1"));
    let built = build(&db, &on(), &phone, owner.as_deref(), personal, None).await;
    assert_eq!(names(&built), ["Mia Zia", "Mio Zio"]);
    assert_eq!(built.personal, 2);
    assert!(
        built
            .entries
            .iter()
            .all(|e| e.list == DirectoryList::Personali)
    );

    // 1. Il tenant non li ammette: vuoto anche con il proprietario.
    let off = DirectorySettings {
        personal: false,
        ..on()
    };
    let built = build(&db, &off, &phone, owner.as_deref(), personal, None).await;
    assert!(built.entries.is_empty() && built.personal == 0);
    let tbook = build(
        &db,
        &off,
        &phone,
        owner.as_deref(),
        DirectoryFormat::SnomTbook,
        None,
    )
    .await;
    assert!(!lists_of(&tbook).contains(&DirectoryList::Personali));

    // 2. Senza linea 1, con un interno inesistente o su una postazione.
    let bare = add_phone(&db, "805ec0aa1602", None).await;
    assert_eq!(personal_owner(&db, &bare).await.unwrap(), None);
    let missing = add_phone(&db, "805ec0aa1603", Some("199")).await;
    assert_eq!(personal_owner(&db, &missing).await.unwrap(), None);
    let desk = add_phone(&db, "805ec0aa1604", Some("163")).await;
    assert_eq!(personal_owner(&db, &desk).await.unwrap(), None);
    // 3. Interno senza utente o legato a un utente che non esiste più.
    let unlinked = add_phone(&db, "805ec0aa1605", Some("162")).await;
    assert_eq!(personal_owner(&db, &unlinked).await.unwrap(), None);
    let deleted = add_phone(&db, "805ec0aa1606", Some("164")).await;
    assert_eq!(personal_owner(&db, &deleted).await.unwrap(), None);
    // Senza proprietario l'elenco è vuoto, nella stessa forma.
    let built = build(&db, &on(), &desk, None, personal, None).await;
    assert_eq!(built, Built::default());

    // 4. La scelta spenta (o mai accesa).
    save_personal_settings(&db, "u1", &PersonalSettings::default())
        .await
        .unwrap();
    assert_eq!(personal_owner(&db, &phone).await.unwrap(), None);
    db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
        .delete_one(doc! { "_id": "u1" })
        .await
        .unwrap();
    assert_eq!(personal_owner(&db, &phone).await.unwrap(), None);
}

#[tokio::test]
async fn personal_uses_store_only() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for (user, extension) in [("u1", "161"), ("u2", "162")] {
        add_user(&db, user).await;
        add_extension(&db, extension, user, false, Some(user)).await;
        save_personal_settings(
            &db,
            user,
            &PersonalSettings {
                caller_name: true,
                phone_directory: true,
            },
        )
        .await
        .unwrap();
    }
    let mine = ContactStore::personal(&db, "u1");
    let theirs = ContactStore::personal(&db, "u2");
    for i in 0..5 {
        add_contact(
            &mine,
            "Mio",
            &format!("Contatto{i}"),
            &format!("02 765432{i}"),
        )
        .await;
        add_contact(
            &theirs,
            "Altrui",
            &format!("Segreto{i}"),
            &format!("02 865432{i}"),
        )
        .await;
    }
    // Lo stesso nome in entrambi: conta il proprietario, non il testo.
    add_contact(&theirs, "Mio", "Contatto0", "02 9999999").await;

    let phone = add_phone(&db, "805ec0aa1601", Some("161")).await;
    let owner = personal_owner(&db, &phone).await.unwrap();
    assert_eq!(owner.as_deref(), Some("u1"));
    for format in [
        DirectoryFormat::YealinkList(DirectoryList::Personali),
        DirectoryFormat::SnomTbook,
        DirectoryFormat::Grandstream,
        DirectoryFormat::Json,
    ] {
        for q in [None, Some("contatto"), Some("segreto"), Some("altrui")] {
            let built = build(&db, &on(), &phone, owner.as_deref(), format, q).await;
            for entry in built
                .entries
                .iter()
                .filter(|e| e.list == DirectoryList::Personali)
            {
                assert!(!entry.name.contains("Segreto"), "{format:?} {q:?}");
                assert!(!entry.name.contains("Altrui"), "{format:?} {q:?}");
                assert!(
                    entry
                        .numbers
                        .iter()
                        .all(|n| !n.dial.starts_with("028") && n.dial != "029999999"),
                    "{format:?} {q:?}"
                );
            }
        }
        let built = build(&db, &on(), &phone, owner.as_deref(), format, None).await;
        assert_eq!(built.personal, 5, "{format:?}");
    }
    // Il telefono dell'altro utente porta solo i suoi.
    let other = add_phone(&db, "805ec0aa1602", Some("162")).await;
    let owner = personal_owner(&db, &other).await.unwrap();
    assert_eq!(owner.as_deref(), Some("u2"));
    let built = build(
        &db,
        &on(),
        &other,
        owner.as_deref(),
        DirectoryFormat::YealinkList(DirectoryList::Personali),
        None,
    )
    .await;
    assert_eq!(built.entries.len(), 6);
    assert!(
        built
            .entries
            .iter()
            .all(|e| !e.numbers[0].dial.starts_with("027"))
    );
}

#[tokio::test]
async fn shared_search_matches_piece6_semantics() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let shared = ContactStore::shared(&db);
    add_contact(&shared, "Mario", "Rossi", "02 7654321").await;
    add_contact(&shared, "Màrio", "Bianchi", "333 1234567").await;
    add_contact(&shared, "Luca", "Verdi", "+33 1 23456789").await;
    add_contact(&shared, "Anna", "Rossini", "06 1112223").await;
    add_contact(&shared, "Punto", "Star.*", "06 5550000").await;
    add_extension(&db, "101", "Mario Interno", false, None).await;
    let phone = add_phone(&db, "805ec0aa1601", Some("101")).await;
    let rubrica = DirectoryFormat::SnomDir(DirectoryList::Rubrica);

    for q in [
        "rossi",
        "mario",
        "MARIO rossi",
        "765",
        "7654321",
        "1234",
        "ross 06",
        ".*",
        "zzz",
        "33",
    ] {
        let expected: Vec<String> = shared
            .directory(50, q)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.label)
            .collect();
        let built = build(&db, &on(), &phone, None, rubrica, Some(q)).await;
        assert_eq!(names(&built), expected, "q = {q:?}");
    }
    let built = build(&db, &on(), &phone, None, rubrica, Some("mario")).await;
    assert_eq!(names(&built), ["Màrio Bianchi", "Mario Rossi"]);
    assert_eq!(
        names(&build(&db, &on(), &phone, None, rubrica, Some(".*")).await),
        ["Punto Star.*"]
    );
    // Numero da comporre: nazionale, 00 per l'estero.
    let built = build(&db, &on(), &phone, None, rubrica, Some("verdi")).await;
    assert_eq!(built.entries[0].numbers[0].dial, "0033123456789");
    assert_eq!(built.entries[0].numbers[0].kind, NumberKind::Ufficio);
    // La stessa ricerca vale per gli interni.
    let interni = DirectoryFormat::SnomDir(DirectoryList::Interni);
    assert_eq!(
        names(&build(&db, &on(), &phone, None, interni, Some("mario")).await),
        ["Mario Interno"]
    );
    assert!(
        build(&db, &on(), &phone, None, interni, Some("rossi"))
            .await
            .entries
            .is_empty()
    );
    // Testo vuoto: tutto; testo oltre 100 caratteri: elenco vuoto.
    assert_eq!(
        build(&db, &on(), &phone, None, rubrica, Some(""))
            .await
            .entries
            .len(),
        5
    );
    let long = "a".repeat(101);
    assert_eq!(
        build(&db, &on(), &phone, None, rubrica, Some(&long)).await,
        Built::default()
    );
    let edge = "a".repeat(100);
    assert!(
        build(&db, &on(), &phone, None, rubrica, Some(&edge))
            .await
            .entries
            .is_empty()
    );
    // Con `q` al massimo 50 risultati per elenco.
    bulk_shared(&db, 60, "Molti").await;
    let built = build(&db, &on(), &phone, None, rubrica, Some("molti")).await;
    assert_eq!(built.entries.len(), 50);
    assert!(built.truncated);
    let snom = DirectoryFormat::SnomDir(DirectoryList::Rubrica);
    assert_eq!(
        build(&db, &on(), &phone, None, snom, Some("molti"))
            .await
            .entries
            .len(),
        50
    );
    // Il prefisso per l'esterno solo sui numeri esterni.
    let prefixed = DirectorySettings {
        outside_prefix: "0".into(),
        ..on()
    };
    let built = build(&db, &prefixed, &phone, None, rubrica, Some("rossi mario")).await;
    assert_eq!(built.entries[0].numbers[0].dial, "0027654321");
    let built = build(&db, &prefixed, &phone, None, interni, None).await;
    assert_eq!(built.entries[0].numbers[0].dial, "101");
}

fn last_directory(at: DateTime, ip: &str, format: &str, entries: u32) -> LastDirectory {
    LastDirectory {
        at,
        ip: ip.into(),
        format: format.into(),
        scheme: FetchScheme::Https,
        entries,
        truncated: false,
        search: false,
        unchanged: false,
    }
}

#[tokio::test]
async fn record_directory_throttled_like_last_fetch() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_phone(&db, "805ec0aa1601", None).await;
    let mac = Mac::parse("805ec0aa1601").unwrap();
    let stored = |db: mongodb::Database| async move {
        find_phone(&db, &Mac::parse("805ec0aa1601").unwrap())
            .await
            .unwrap()
            .unwrap()
            .last_directory
            .unwrap()
    };
    let t0 = DateTime::from_millis(1_800_000_000_000);
    let at = |s: i64| DateTime::from_millis(t0.timestamp_millis() + s * 1000);

    record_directory(&db, &mac, &last_directory(t0, "192.0.2.10", "yealink", 1))
        .await
        .unwrap();
    assert_eq!(stored(db.clone()).await.entries, 1);
    // Stesso IP e formato entro il minuto: niente.
    record_directory(
        &db,
        &mac,
        &last_directory(at(30), "192.0.2.10", "yealink", 2),
    )
    .await
    .unwrap();
    assert_eq!(
        stored(db.clone()).await,
        last_directory(t0, "192.0.2.10", "yealink", 1)
    );
    // IP cambiato: scritto.
    record_directory(
        &db,
        &mac,
        &last_directory(at(31), "192.0.2.11", "yealink", 3),
    )
    .await
    .unwrap();
    assert_eq!(stored(db.clone()).await.entries, 3);
    // Formato cambiato: scritto.
    record_directory(&db, &mac, &last_directory(at(32), "192.0.2.11", "json", 4))
        .await
        .unwrap();
    assert_eq!(stored(db.clone()).await.entries, 4);
    record_directory(&db, &mac, &last_directory(at(60), "192.0.2.11", "json", 5))
        .await
        .unwrap();
    assert_eq!(stored(db.clone()).await.entries, 4);
    // Passato il minuto: scritto, con tutti i campi.
    let full = LastDirectory {
        truncated: true,
        search: true,
        unchanged: true,
        scheme: FetchScheme::Http,
        ..last_directory(at(93), "192.0.2.11", "json", 6)
    };
    record_directory(&db, &mac, &full).await.unwrap();
    assert_eq!(stored(db.clone()).await, full);
    // `last_fetch` non cambia; telefono assente: nessun documento nuovo.
    let phone = phones_of(&db)
        .find_one(doc! { "_id": mac.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert!(!phone.contains_key("last_fetch") || phone.get("last_fetch") == Some(&Bson::Null));
    let ghost = Mac::parse("805ec0aa16ff").unwrap();
    record_directory(&db, &ghost, &full).await.unwrap();
    assert_eq!(phones_of(&db).count_documents(doc! {}).await.unwrap(), 1);
}

#[tokio::test]
async fn record_personal_carries_user_id() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_phone(&db, "805ec0aa1601", Some("161")).await;
    let mac = Mac::parse("805ec0aa1601").unwrap();
    let t0 = DateTime::from_millis(1_800_000_000_000);
    let last = |s: i64, ip: &str, user: &str, entries: u32| LastPersonal {
        at: DateTime::from_millis(t0.timestamp_millis() + s * 1000),
        ip: ip.into(),
        user_id: user.into(),
        entries,
    };
    let stored = || async {
        find_phone(&db, &mac)
            .await
            .unwrap()
            .unwrap()
            .last_personal
            .unwrap()
    };
    record_personal(&db, &mac, &last(0, "192.0.2.10", "u1", 3))
        .await
        .unwrap();
    assert_eq!(stored().await, last(0, "192.0.2.10", "u1", 3));
    let document = phones_of(&db)
        .find_one(doc! { "_id": mac.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        document
            .get_document("last_personal")
            .unwrap()
            .get_str("user_id")
            .unwrap(),
        "u1"
    );
    // Entro il minuto con lo stesso IP e utente: niente.
    record_personal(&db, &mac, &last(10, "192.0.2.10", "u1", 4))
        .await
        .unwrap();
    assert_eq!(stored().await.entries, 3);
    // Altro IP o altro utente: scritto.
    record_personal(&db, &mac, &last(11, "192.0.2.12", "u1", 5))
        .await
        .unwrap();
    assert_eq!(stored().await.entries, 5);
    record_personal(&db, &mac, &last(12, "192.0.2.12", "u2", 6))
        .await
        .unwrap();
    assert_eq!(stored().await.user_id, "u2");
    record_personal(&db, &mac, &last(80, "192.0.2.12", "u2", 7))
        .await
        .unwrap();
    assert_eq!(stored().await.entries, 7);
    // `last_directory` resta a sé.
    assert!(
        find_phone(&db, &mac)
            .await
            .unwrap()
            .unwrap()
            .last_directory
            .is_none()
    );
}

#[tokio::test]
async fn lists_respect_tenant_switches() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    add_user(&db, "u1").await;
    add_extension(&db, "101", "Primo Interno", false, Some("u1")).await;
    add_extension(&db, "102", "Secondo Interno", false, None).await;
    save_personal_settings(
        &db,
        "u1",
        &PersonalSettings {
            caller_name: true,
            phone_directory: true,
        },
    )
    .await
    .unwrap();
    add_contact(
        &ContactStore::personal(&db, "u1"),
        "Mio",
        "Personale",
        "02 1111111",
    )
    .await;
    add_contact(
        &ContactStore::shared(&db),
        "Condiviso",
        "Rubrica",
        "02 2222222",
    )
    .await;
    let phone = add_phone(&db, "805ec0aa1601", Some("101")).await;
    let owner = personal_owner(&db, &phone).await.unwrap();
    let owner = owner.as_deref();
    use DirectoryList::{Interni, Personali, Rubrica};

    // Formati uniti: interni, personali, rubrica.
    for format in [
        DirectoryFormat::SnomTbook,
        DirectoryFormat::Grandstream,
        DirectoryFormat::Fanvil,
        DirectoryFormat::Poly,
        DirectoryFormat::Json,
    ] {
        let built = build(&db, &on(), &phone, owner, format, None).await;
        assert_eq!(
            lists_of(&built),
            [Interni, Personali, Rubrica],
            "{format:?}"
        );
        assert_eq!(built.entries.len(), 4, "{format:?}");
        assert_eq!(built.personal, 1);
        assert!(!built.truncated);
    }
    // Un elenco per formato.
    for list in DirectoryList::ALL {
        for format in [
            DirectoryFormat::YealinkList(list),
            DirectoryFormat::SnomDir(list),
        ] {
            let built = build(&db, &on(), &phone, owner, format, None).await;
            assert_eq!(lists_of(&built), [list], "{format:?}");
        }
        let json = DirectoryQuery {
            list: JsonList::from(list),
            ..DirectoryQuery::default()
        };
        let built = build_lists(
            &db,
            &on(),
            &phone,
            owner,
            DirectoryFormat::Json,
            &json,
            COUNTRY,
        )
        .await
        .unwrap();
        assert_eq!(lists_of(&built), [list]);
    }
    // Menu e maschera di ricerca: nessuna voce.
    for format in [
        DirectoryFormat::SnomMenu,
        DirectoryFormat::SnomSearch(Rubrica),
    ] {
        assert_eq!(
            build(&db, &on(), &phone, owner, format, None).await,
            Built::default()
        );
    }
    // Gli interruttori del tenant.
    let cases = [
        (
            DirectorySettings {
                extensions: false,
                ..on()
            },
            vec![Personali, Rubrica],
        ),
        (
            DirectorySettings {
                shared: false,
                ..on()
            },
            vec![Interni, Personali],
        ),
        (
            DirectorySettings {
                personal: false,
                ..on()
            },
            vec![Interni, Rubrica],
        ),
        (
            DirectorySettings {
                extensions: false,
                shared: false,
                ..on()
            },
            vec![Personali],
        ),
    ];
    for (settings, expected) in cases {
        let built = build(
            &db,
            &settings,
            &phone,
            owner,
            DirectoryFormat::SnomTbook,
            None,
        )
        .await;
        assert_eq!(lists_of(&built), expected, "{settings:?}");
        for list in DirectoryList::ALL {
            let single = build(
                &db,
                &settings,
                &phone,
                owner,
                DirectoryFormat::YealinkList(list),
                None,
            )
            .await;
            assert_eq!(
                single.entries.is_empty(),
                !expected.contains(&list),
                "{settings:?} {list:?}"
            );
        }
    }

    // Limite: il minore fra `max_entries` e il tetto del formato.
    bulk_shared(&db, 600, "Molti").await;
    let small = DirectorySettings {
        max_entries: 50,
        ..on()
    };
    let built = build(
        &db,
        &small,
        &phone,
        owner,
        DirectoryFormat::YealinkList(Rubrica),
        None,
    )
    .await;
    assert_eq!(built.entries.len(), 50);
    assert!(built.truncated);
    // Formati uniti: limite sul totale, riempito da interni e personali.
    let built = build(&db, &small, &phone, owner, DirectoryFormat::SnomTbook, None).await;
    assert_eq!(built.entries.len(), 50);
    assert_eq!(lists_of(&built), [Interni, Personali, Rubrica]);
    assert_eq!(built.personal, 1);
    assert!(built.truncated);
    // Fanvil e Poly: tetto 500 anche con `max_entries` 1000.
    for format in [DirectoryFormat::Fanvil, DirectoryFormat::Poly] {
        let built = build(&db, &on(), &phone, owner, format, None).await;
        assert_eq!(built.entries.len(), 500, "{format:?}");
        assert!(built.truncated);
    }
    // Tetto 1000 non raggiunto: nulla di tagliato.
    let built = build(
        &db,
        &on(),
        &phone,
        owner,
        DirectoryFormat::Grandstream,
        None,
    )
    .await;
    assert_eq!(built.entries.len(), 604);
    assert!(!built.truncated);
    // JSON e minibrowser: solo `max_entries` (a pagine).
    let built = build(&db, &small, &phone, owner, DirectoryFormat::Json, None).await;
    assert_eq!(built.entries.len(), 50);
    assert!(built.truncated);
    let built = build(
        &db,
        &on(),
        &phone,
        owner,
        DirectoryFormat::SnomDir(Rubrica),
        None,
    )
    .await;
    assert_eq!(built.entries.len(), 601);
    assert!(!built.truncated);
    // tbook e Poly: il limite conta i numeri (una voce `item` per numero).
    add_contact(&ContactStore::shared(&db), "Tre", "Aaa", "02 3333333").await;
    let three = ContactStore::shared(&db);
    let id = three.directory(1, "tre").await.unwrap();
    assert_eq!(id.len(), 1);
    db.collection::<Document>(CONTACTS_COLLECTION)
        .update_one(
            doc! { "last_name": "Aaa" },
            doc! { "$push": { "numbers": { "$each": [
                { "type": "cellulare", "number": "333 1111111", "key": "+393331111111", "digits": "3331111111" },
                { "type": "casa", "number": "02 4444444", "key": "+39024444444", "digits": "024444444" },
            ] } } },
        )
        .await
        .unwrap();
    // 2 interni + 1 personale + «Tre Aaa» con 3 numeri = 6 numeri in 4 voci.
    let six = DirectorySettings {
        max_entries: 50,
        ..on()
    };
    let built = build(&db, &six, &phone, owner, DirectoryFormat::SnomTbook, None).await;
    let items: usize = built.entries.iter().map(|e| e.numbers.len()).sum();
    assert!(items <= 50, "{items}");
    assert_eq!(built.entries.len(), 48);
    assert_eq!(built.entries[3].numbers.len(), 3);
    assert!(built.truncated);
    let built = build(&db, &six, &phone, owner, DirectoryFormat::Grandstream, None).await;
    assert_eq!(built.entries.len(), 50);
    // Formati senza ricerca: `q` ignorato.
    let built = build(
        &db,
        &small,
        &phone,
        owner,
        DirectoryFormat::SnomTbook,
        Some("zzz"),
    )
    .await;
    assert_eq!(built.entries.len(), 48);
}

#[tokio::test]
async fn twenty_thousand_contacts_limited_query_under_300_ms() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    bulk_shared(&db, 19_990, "Rossi").await;
    bulk_shared(&db, 10, "Bianchi").await;
    for i in 0..50 {
        add_extension(
            &db,
            &format!("{}", 200 + i),
            &format!("Interno {i}"),
            false,
            None,
        )
        .await;
    }
    let phone = add_phone(&db, "805ec0aa1601", Some("200")).await;
    let rubrica = DirectoryFormat::YealinkList(DirectoryList::Rubrica);
    let minibrowser = DirectoryFormat::SnomDir(DirectoryList::Rubrica);
    // Primo giro a vuoto: connessioni e cache del server.
    build(&db, &on(), &phone, None, rubrica, None).await;

    let mut full = Duration::MAX;
    let mut search = Duration::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        let built = build(&db, &on(), &phone, None, rubrica, None).await;
        full = full.min(started.elapsed());
        assert_eq!(built.entries.len(), 1000);
        assert!(built.truncated);

        let started = Instant::now();
        let built = build(&db, &on(), &phone, None, minibrowser, Some("bianchi")).await;
        search = search.min(started.elapsed());
        assert_eq!(built.entries.len(), 10);
    }
    let started = Instant::now();
    let merged = build(&db, &on(), &phone, None, DirectoryFormat::SnomTbook, None).await;
    let merged_time = started.elapsed();
    assert_eq!(merged.entries.len(), 1000);
    println!(
        "directory, 20 000 contatti: elenco da 1000 {full:?}, ricerca {search:?}, tbook {merged_time:?}"
    );
    assert!(full < Duration::from_millis(300), "elenco: {full:?}");
    assert!(
        merged_time < Duration::from_millis(300),
        "tbook: {merged_time:?}"
    );
    assert!(search < Duration::from_millis(100), "ricerca: {search:?}");
}
