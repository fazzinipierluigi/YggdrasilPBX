//! Runtime del filtro segretaria (Fase 2, pezzo 4, Task 9): la sessione
//! decide e rimanda subito la chiamata al dialplan con `continue`; lo stato
//! «attivo» in AstDB è seminato, riletto e ripulito dall'allineamento.
//! Asterisk è un finto in memoria (`ServicesAri` e `AstDb`); MongoDB è reale.

use crate::common;
use crate::services_fake;

use mongodb::bson::DateTime;
use services_fake::FakeAri;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{StasisEvent, StasisMessage};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::call_services::{ServicesAri, ServicesContext, run_services};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture, HotDesk};
use yggdrasil_server::services::{ServiceError, queue_agents, secretary};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::{create_extension, delete_extension};
use yggdrasil_telephony::secretary_filter::{
    SecretaryFilter, create_filter, find_filter, set_filter_active_copy,
};

/// AstDB in memoria; `del` può fallire (Asterisk irraggiungibile).
#[derive(Default)]
struct Memory {
    db: Mutex<BTreeMap<String, String>>,
    failing_del: Mutex<bool>,
}

impl Memory {
    fn value(&self, key: &str) -> Option<String> {
        self.db.lock().unwrap().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) {
        self.db
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
    }
}

impl AstDb for Memory {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move { Ok(self.value(&format!("{family}/{key}"))) })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.set(&format!("{family}/{key}"), value);
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            if *self.failing_del.lock().unwrap() {
                return Err(yggdrasil_ari::AstDbError::Timeout);
            }
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("{family}/{key}"))
                .is_some())
        })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            let full = format!("{family}/{key}");
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let prefix = format!("{family}/");
            Ok(self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(key, value)| {
                    let key = key.strip_prefix(&prefix)?;
                    (!key.contains('/')).then(|| (key.to_string(), value.clone()))
                })
                .collect())
        })
    }
}

struct Harness {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    ari: Arc<FakeAri>,
    astdb: Arc<Memory>,
    events: UnboundedSender<StasisMessage>,
    state: AppState,
    tenant: TenantContext,
}

/// Tenant `acme` con gli interni 100 (filtrato), 101 e 102 (segretarie), 103
/// e il dispatcher in ascolto.
async fn harness(with_asterisk: bool) -> Harness {
    let test_mongo = common::start().await;
    let mongo = Arc::new(
        yggdrasil_db::MongoContext::connect(&test_mongo.uri)
            .await
            .unwrap(),
    );
    mongo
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
    let db = mongo.tenant(&slug);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    for number in ["100", "101", "102", "103"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    let ari = Arc::new(FakeAri::default());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let services: Arc<dyn ServicesAri> = ari.clone();
    tokio::spawn(run_services(
        services,
        ServicesContext::new(mongo.clone()),
        receiver,
    ));
    let astdb = Arc::new(Memory::default());
    let backend: Option<Arc<dyn AstDb>> = with_asterisk.then(|| astdb.clone() as Arc<dyn AstDb>);
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo,
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: HotDesk::new(backend),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir,
        asterisk_data_dir: dir.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    Harness {
        _mongo: test_mongo,
        _dir: dir,
        ari,
        astdb,
        events,
        state,
        tenant: TenantContext { slug, db },
    }
}

fn filter_100() -> SecretaryFilter {
    let mut filter = SecretaryFilter::new("100", vec!["101".to_string(), "102".to_string()]);
    filter.pass_numbers = vec!["0612345678".to_string()];
    filter.pass_extensions = vec!["103".to_string()];
    filter
}

impl Harness {
    /// Chiamata `channel` da `caller` che entra nel filtro di `extension`.
    fn call(&self, channel: &str, extension: &str, caller: &str, internal: bool) {
        self.ari.set_var(channel, "YGG_SF_CALLER", caller);
        self.ari
            .set_var(channel, "YGG_SF_INTERNAL", if internal { "1" } else { "0" });
        self.ari.set_var(
            channel,
            "YGG_SERVICE_FALLBACK",
            &format!("tenant-acme-sf_{extension},fallback,1"),
        );
        self.events
            .send(StasisMessage {
                channel: channel.to_string(),
                event: StasisEvent::Start {
                    channel: channel.to_string(),
                    args: vec![
                        "filter".to_string(),
                        "acme".to_string(),
                        extension.to_string(),
                    ],
                },
            })
            .unwrap();
    }

    async fn wait_action(&self, action: &str) {
        for _ in 0..500 {
            if self.ari.has(action) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("azione «{action}» non arrivata: {:?}", self.ari.actions());
    }

    async fn sync(&self) {
        queue_agents::sync_tenant(&self.tenant.db, "acme", self.astdb.as_ref())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn allowed_caller_continues_to_pass() {
    let h = harness(true).await;
    create_filter(&h.tenant.db, &filter_100()).await.unwrap();
    // Un numero che passa, anche con separatori: si normalizza prima.
    h.call("c1", "100", "06 1234-5678", false);
    h.wait_action("continue c1 tenant-acme-sf_100,pass,1").await;
    // Un interno che passa vale solo se chi chiama è un interno.
    h.call("c2", "100", "103", true);
    h.wait_action("continue c2 tenant-acme-sf_100,pass,1").await;
    // Una segretaria passa sempre.
    h.call("c3", "100", "101", true);
    h.wait_action("continue c3 tenant-acme-sf_100,pass,1").await;
    // Lo stesso numero da un chiamante esterno non è un interno che passa.
    h.call("c4", "100", "103", false);
    h.wait_action("continue c4 tenant-acme-sf_100,screen,1")
        .await;
    assert_eq!(h.ari.count("hangup"), 0);
}

#[tokio::test]
async fn screened_caller_continues_to_screen() {
    let h = harness(true).await;
    create_filter(&h.tenant.db, &filter_100()).await.unwrap();
    h.call("c1", "100", "+393331", false);
    h.wait_action("continue c1 tenant-acme-sf_100,screen,1")
        .await;
    assert_eq!(h.ari.count("continue"), 1);
}

#[tokio::test]
async fn missing_filter_continues_to_pass() {
    let h = harness(true).await;
    // Nessun filtro, o interno che non esiste più: la chiamata passa.
    h.call("c1", "100", "0699999999", false);
    h.wait_action("continue c1 tenant-acme-sf_100,pass,1").await;
    h.call("c2", "199", "0699999999", false);
    h.wait_action("continue c2 tenant-acme-sf_199,pass,1").await;
}

#[tokio::test]
async fn no_valid_secretary_takes_exit() {
    let h = harness(true).await;
    create_filter(&h.tenant.db, &filter_100()).await.unwrap();
    delete_extension(&h.tenant.db, "101").await.unwrap();
    delete_extension(&h.tenant.db, "102").await.unwrap();
    h.call("c1", "100", "0699999999", false);
    h.wait_action("continue c1 tenant-acme-sf_100,exit,1").await;
}

#[tokio::test]
async fn unreadable_arguments_take_the_fallback() {
    let h = harness(true).await;
    h.ari.set_var(
        "c1",
        "YGG_SERVICE_FALLBACK",
        "tenant-acme-sf_100,fallback,1",
    );
    h.events
        .send(StasisMessage {
            channel: "c1".to_string(),
            event: StasisEvent::Start {
                channel: "c1".to_string(),
                args: vec!["filter".to_string(), "acme".to_string()],
            },
        })
        .unwrap();
    h.wait_action("continue c1 tenant-acme-sf_100,fallback,1")
        .await;
}

#[tokio::test]
async fn state_key_seeded_only_if_missing() {
    let h = harness(true).await;
    for number in ["100", "101"] {
        let mut filter = SecretaryFilter::new(number, vec!["102".to_string()]);
        filter.active_copy = true;
        create_filter(&h.tenant.db, &filter).await.unwrap();
        set_filter_active_copy(&h.tenant.db, number, true)
            .await
            .unwrap();
    }
    // 101 ha già la chiave spenta da `*47`: non si tocca e la copia la segue.
    h.astdb.set("ygg/acme/secretary/101", "0");
    h.sync().await;
    assert_eq!(
        h.astdb.value("ygg/acme/secretary/100").as_deref(),
        Some("1")
    );
    assert_eq!(
        h.astdb.value("ygg/acme/secretary/101").as_deref(),
        Some("0")
    );
    assert!(
        !find_filter(&h.tenant.db, "101")
            .await
            .unwrap()
            .unwrap()
            .active_copy
    );
    assert!(
        find_filter(&h.tenant.db, "100")
            .await
            .unwrap()
            .unwrap()
            .active_copy
    );
}

#[tokio::test]
async fn orphan_state_key_removed() {
    let h = harness(true).await;
    create_filter(&h.tenant.db, &filter_100()).await.unwrap();
    h.astdb.set("ygg/acme/secretary/100", "0");
    h.astdb.set("ygg/acme/secretary/199", "1");
    h.sync().await;
    assert_eq!(h.astdb.value("ygg/acme/secretary/199"), None);
    assert_eq!(
        h.astdb.value("ygg/acme/secretary/100").as_deref(),
        Some("0")
    );
}

#[tokio::test]
async fn phone_toggle_copied_to_mongo() {
    let h = harness(true).await;
    create_filter(&h.tenant.db, &filter_100()).await.unwrap();
    // `*47` dal telefono scrive la chiave nel dialplan.
    h.astdb.set("ygg/acme/secretary/100", "1");
    h.sync().await;
    assert!(
        find_filter(&h.tenant.db, "100")
            .await
            .unwrap()
            .unwrap()
            .active_copy
    );
    h.astdb.set("ygg/acme/secretary/100", "0");
    h.sync().await;
    assert!(
        !find_filter(&h.tenant.db, "100")
            .await
            .unwrap()
            .unwrap()
            .active_copy
    );
}

#[tokio::test]
async fn set_with_asterisk_down_changes_nothing() {
    for without_backend in [true, false] {
        let h = harness(!without_backend).await;
        *h.astdb.failing_del.lock().unwrap() = true;
        let result = secretary::set(&h.state, &h.tenant, "100", Some(filter_100())).await;
        assert!(
            matches!(result, Err(ServiceError::Unavailable { .. })),
            "{result:?}"
        );
        assert!(find_filter(&h.tenant.db, "100").await.unwrap().is_none());
    }
}

#[tokio::test]
async fn set_and_toggle_write_the_state_and_the_copy() {
    let h = harness(true).await;
    // Una chiave rimasta da un filtro tolto con Asterisk giù non fa partire
    // acceso il filtro nuovo.
    h.astdb.set("ygg/acme/secretary/100", "1");
    secretary::set(&h.state, &h.tenant, "100", Some(filter_100()))
        .await
        .unwrap();
    assert_eq!(h.astdb.value("ygg/acme/secretary/100"), None);
    secretary::toggle(&h.state, &h.tenant, "100", true)
        .await
        .unwrap();
    assert_eq!(
        h.astdb.value("ygg/acme/secretary/100").as_deref(),
        Some("1")
    );
    assert!(
        find_filter(&h.tenant.db, "100")
            .await
            .unwrap()
            .unwrap()
            .active_copy
    );
    // Cambiare la configurazione non cambia lo stato.
    let mut changed = filter_100();
    changed.ring_seconds = 30;
    secretary::set(&h.state, &h.tenant, "100", Some(changed))
        .await
        .unwrap();
    let stored = secretary::get(&h.state, &h.tenant, "100")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.ring_seconds, 30);
    assert!(stored.active_copy);
    // Tolto il filtro, anche la chiave.
    secretary::set(&h.state, &h.tenant, "100", None)
        .await
        .unwrap();
    assert_eq!(h.astdb.value("ygg/acme/secretary/100"), None);
    assert!(
        secretary::toggle(&h.state, &h.tenant, "100", true)
            .await
            .is_err()
    );
}
