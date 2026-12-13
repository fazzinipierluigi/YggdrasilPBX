//! Pagine a cursore dei servizi delle risorse (Fase 4, pezzo 2, Task 3):
//! rubrica e contatti personali su `(sort_key, _id)`, storico su
//! `(started_at, _id)` decrescenti, con la stessa censura delle pagine a
//! numero; dettaglio di un record dello storico censurato.

use crate::common;

use mongodb::bson::DateTime;
use yggdrasil_acl::Level;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::page::{PageRequest, join_key};
use yggdrasil_server::services::{ServiceError, cdr, contacts, personal_contacts};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::cdr::number::{mask_number, normalize};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind};
use yggdrasil_telephony::cdr::store::{CdrFilter, insert_record};
use yggdrasil_telephony::contacts::{ContactFields, ContactNumber, ContactStore, NumberType};

/// Numero esterno di un chiamante.
const CALLER: &str = "+393331234567";
const CALLER_DIGITS: &str = "3331234567";
const T0: i64 = 1_793_348_042_000;

struct Fixture {
    _mongo: common::TestMongo,
    _config: tempfile_dir::Dir,
    state: AppState,
    tenant: TenantContext,
}

mod tempfile_dir {
    pub struct Dir(pub std::path::PathBuf);

    impl Dir {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "yggdrasil-resource-pages-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let config = tempfile_dir::Dir::new();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config.0.clone(),
        asterisk_data_dir: config.0.clone(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    Fixture {
        _mongo: mongo,
        _config: config,
        state,
        tenant: TenantContext { slug, db },
    }
}

fn request(limit: u32, after: Option<String>) -> PageRequest {
    PageRequest { limit, after }
}

fn fields(first: &str, last: &str, number: &str) -> ContactFields {
    ContactFields {
        first_name: first.to_string(),
        last_name: last.to_string(),
        company: String::new(),
        email: format!("{}@example.it", first.to_lowercase()),
        notes: "nota riservata".to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: number.to_string(),
        }],
    }
}

#[tokio::test]
async fn contacts_cursor_no_repeats_with_equal_sort_keys() {
    let fixture = fixture().await;
    let store = ContactStore::shared(&fixture.tenant.db);
    let mut created = Vec::new();
    for index in 0..5 {
        let contact = store
            .create(
                fields("Mario", "Rossi", &format!("02123456{index}")),
                "u",
                "IT",
            )
            .await
            .unwrap();
        created.push(contact.id);
    }
    let sort_key = store.get(created[0]).await.unwrap().unwrap().sort_key;

    let mut seen = Vec::new();
    let mut sizes = Vec::new();
    let mut after = None;
    loop {
        let page = contacts::list_page(
            &fixture.state,
            &fixture.tenant,
            Level::Lettura,
            "",
            request(2, after),
        )
        .await
        .unwrap();
        sizes.push(page.items.len());
        for contact in &page.items {
            assert_eq!(contact.sort_key, sort_key);
            seen.push(contact.id);
        }
        match page.next_after {
            Some(key) => {
                let last = page.items.last().unwrap();
                assert_eq!(key, join_key(&last.sort_key, &last.id.to_hex()));
                after = Some(key);
            }
            None => break,
        }
    }
    assert_eq!(sizes, [2, 2, 1]);
    created.sort();
    assert_eq!(seen, created, "ordine per _id, nessuna ripetizione");

    // La ricerca vale anche con il cursore.
    let page = contacts::list_page(
        &fixture.state,
        &fixture.tenant,
        Level::Lettura,
        "nessuno",
        request(2, None),
    )
    .await
    .unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.next_after, None);

    // Un cursore illeggibile è un errore sul campo `cursor`.
    for bad in ["senza separatore", &join_key("rossi mario", "non-un-id")] {
        let error = contacts::list_page(
            &fixture.state,
            &fixture.tenant,
            Level::Lettura,
            "",
            request(2, Some(bad.to_string())),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(
                error,
                ServiceError::Invalid {
                    field: "cursor",
                    ..
                }
            ),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn contacts_list_page_strips_below_lettura() {
    let fixture = fixture().await;
    ContactStore::shared(&fixture.tenant.db)
        .create(fields("Luisa", "Bianchi", "021234567"), "u", "IT")
        .await
        .unwrap();
    let list = |level| {
        contacts::list_page(
            &fixture.state,
            &fixture.tenant,
            level,
            "",
            request(10, None),
        )
    };
    let page = list(Level::Elenco).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(page.items[0].email.is_empty());
    assert!(page.items[0].notes.is_empty());
    assert_eq!(page.items[0].last_name, "Bianchi");
    let page = list(Level::Lettura).await.unwrap();
    assert_eq!(page.items[0].email, "luisa@example.it");
    assert_eq!(page.items[0].notes, "nota riservata");
}

#[tokio::test]
async fn personal_list_page_only_own() {
    let fixture = fixture().await;
    let db = &fixture.tenant.db;
    for index in 0..3 {
        ContactStore::personal(db, "u1")
            .create(
                fields("Anna", &format!("Verdi{index}"), "021234567"),
                "u1",
                "IT",
            )
            .await
            .unwrap();
    }
    ContactStore::personal(db, "u2")
        .create(fields("Bruno", "Neri", "021234567"), "u2", "IT")
        .await
        .unwrap();
    ContactStore::shared(db)
        .create(fields("Carla", "Gialli", "021234567"), "u", "IT")
        .await
        .unwrap();

    let first =
        personal_contacts::list_page(&fixture.state, &fixture.tenant, "u1", "", request(2, None))
            .await
            .unwrap();
    let second = personal_contacts::list_page(
        &fixture.state,
        &fixture.tenant,
        "u1",
        "",
        request(2, first.next_after.clone()),
    )
    .await
    .unwrap();
    assert_eq!(second.next_after, None);
    let names: Vec<String> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|contact| contact.last_name.clone())
        .collect();
    assert_eq!(names, ["Verdi0", "Verdi1", "Verdi2"]);

    let other =
        personal_contacts::list_page(&fixture.state, &fixture.tenant, "u2", "", request(10, None))
            .await
            .unwrap();
    let names: Vec<&str> = other.items.iter().map(|c| c.last_name.as_str()).collect();
    assert_eq!(names, ["Neri"]);
}

fn party(kind: PartyKind, number: &str) -> Party {
    let external = kind == PartyKind::External;
    Party {
        kind,
        number: number.to_string(),
        name: None,
        e164: external.then(|| number.to_string()),
        country: external.then(|| "IT".to_string()),
        contact: None,
    }
}

/// Chiamata in entrata dal numero esterno `CALLER` all'interno 202.
fn inbound(id: &str, started_ms: i64) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: None,
        ended_at: DateTime::from_millis(started_ms + 5_000),
        total_ms: 5_000,
        talk_ms: 0,
        direction: Direction::Inbound,
        caller: party(PartyKind::External, CALLER),
        callee: party(PartyKind::Extension, "202"),
        outcome: OutcomeKind::NoAnswer,
        answered_by: None,
        incomplete: false,
        steps: vec![],
        search_numbers: vec![CALLER.to_string()],
        search_extensions: vec!["202".to_string()],
    }
}

fn no_filter() -> CdrFilter {
    CdrFilter {
        number: None,
        numbers_allowed: false,
        default_country: String::new(),
        from: None,
        to: None,
        direction: None,
        outcome: None,
        extension: None,
    }
}

fn masked(raw: &str) -> String {
    mask_number(&normalize(raw, "IT"))
}

#[tokio::test]
async fn cdr_cursor_orders_and_ties() {
    let fixture = fixture().await;
    let db = &fixture.tenant.db;
    insert_record(db, &inbound("prima", T0 - 1_000))
        .await
        .unwrap();
    for id in ["c", "a", "e", "b", "d"] {
        insert_record(db, &inbound(id, T0)).await.unwrap();
    }
    insert_record(db, &inbound("dopo", T0 + 1_000))
        .await
        .unwrap();

    let mut seen = Vec::new();
    let mut after = None;
    for _ in 0..10 {
        let page = cdr::search_page(
            &fixture.state,
            &fixture.tenant,
            no_filter(),
            request(2, after),
            true,
        )
        .await
        .unwrap();
        seen.extend(page.items.iter().map(|record| record.id.clone()));
        if let Some(key) = &page.next_after {
            let last = page.items.last().unwrap();
            assert_eq!(
                *key,
                join_key(&last.started_at.timestamp_millis().to_string(), &last.id)
            );
        }
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(after, None, "in fondo nessun cursore");
    assert_eq!(seen, ["dopo", "e", "d", "c", "b", "a", "prima"]);

    // Ultima pagina piena: niente cursore se non ce ne sono altri.
    let page = cdr::search_page(
        &fixture.state,
        &fixture.tenant,
        no_filter(),
        request(7, None),
        true,
    )
    .await
    .unwrap();
    assert_eq!(page.items.len(), 7);
    assert_eq!(page.next_after, None);

    let error = cdr::search_page(
        &fixture.state,
        &fixture.tenant,
        no_filter(),
        request(2, Some(join_key("ieri", "a"))),
        true,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "cursor",
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn cdr_search_page_censors() {
    let fixture = fixture().await;
    insert_record(&fixture.tenant.db, &inbound("uno", T0))
        .await
        .unwrap();
    let search = |number: Option<&str>, numbers_visible: bool| {
        cdr::search_page(
            &fixture.state,
            &fixture.tenant,
            CdrFilter {
                number: number.map(str::to_string),
                ..no_filter()
            },
            request(10, None),
            numbers_visible,
        )
    };

    let page = search(None, false).await.unwrap();
    let record = &page.items[0];
    assert_eq!(record.caller.number, masked(CALLER));
    assert_eq!(record.caller.e164, None);
    assert!(record.search_numbers.is_empty());
    assert_eq!(record.callee.number, "202");
    // Nessun oracolo: senza `PersonalData` la ricerca per numero esterno è
    // vuota, quella per interno no.
    assert!(
        search(Some(CALLER_DIGITS), false)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(search(Some(CALLER), false).await.unwrap().items.is_empty());
    assert_eq!(search(Some("202"), false).await.unwrap().items.len(), 1);

    let page = search(Some(CALLER_DIGITS), true).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_ne!(page.items[0].caller.number, masked(CALLER));
    assert!(page.items[0].caller.number.contains("333"));
    assert!(page.items[0].caller.number.contains("1234567"));
}

#[tokio::test]
async fn cdr_get_record_censored_and_not_found() {
    let fixture = fixture().await;
    insert_record(&fixture.tenant.db, &inbound("uno", T0))
        .await
        .unwrap();
    let record = cdr::get_record(&fixture.state, &fixture.tenant, "uno", false)
        .await
        .unwrap();
    assert_eq!(record.caller.number, masked(CALLER));
    assert!(record.search_numbers.is_empty());
    let record = cdr::get_record(&fixture.state, &fixture.tenant, "uno", true)
        .await
        .unwrap();
    assert_eq!(record.caller.e164.as_deref(), Some(CALLER));
    let missing = cdr::get_record(&fixture.state, &fixture.tenant, "nessuno", true).await;
    assert_eq!(missing, Err(ServiceError::NotFound));
}
