//! Runtime del paging nell'applicazione `yggdrasil-services` (Fase 2, pezzo
//! 4, Task 8): bridge di mixaggio, originate verso i telefoni registrati dei
//! membri, risposta automatica, membri muti o no, occupati saltati, fine
//! dell'annuncio e riconnessione di ARI. Asterisk è un finto in memoria
//! dietro `ServicesAri`; MongoDB è reale.

use crate::common;
use crate::services_fake;

use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use services_fake::FakeAri;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{AriBridge, AriChannel, CallerId, DialplanCep, StasisEvent, StasisMessage};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::call_services::{ServicesAri, ServicesContext, run_services};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::page_group::{
    AutoAnswer, PAGE_GROUPS_COLLECTION, PageGroup, PageMode, create_page_group, update_page_group,
};

const BUSY: &str = "tenant-acme-sys_svc,busy,1";

struct Harness {
    _mongo: common::TestMongo,
    ari: Arc<FakeAri>,
    events: UnboundedSender<StasisMessage>,
    acme: Database,
}

/// Tenant `acme` (interni 100-103), gruppo `tutti` (800: membri 100, 101,
/// 102, `one_way`, risposta `auto`) e il dispatcher in ascolto.
async fn harness() -> Harness {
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
    let acme = mongo.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&acme, &TELEPHONY_MIGRATIONS).await.unwrap();
    for number in ["100", "101", "102", "103"] {
        create_extension(&acme, number, "Interno", "acme")
            .await
            .unwrap();
    }
    let members = ["100", "101", "102"].map(str::to_string).to_vec();
    create_page_group(&acme, &PageGroup::new("tutti", "800", members))
        .await
        .unwrap();
    let ari = Arc::new(FakeAri::default());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let context = ServicesContext::new(mongo);
    let services: Arc<dyn ServicesAri> = ari.clone();
    tokio::spawn(run_services(services, context, receiver));
    Harness {
        _mongo: test_mongo,
        ari,
        events,
        acme,
    }
}

impl Harness {
    fn send(&self, channel: &str, event: StasisEvent) {
        self.events
            .send(StasisMessage {
                channel: channel.to_string(),
                event,
            })
            .unwrap();
    }

    fn start(&self, channel: &str, args: &str) {
        self.send(
            channel,
            StasisEvent::Start {
                channel: channel.to_string(),
                args: args.split(',').map(str::to_string).collect(),
                context: None,
                state: None,
            },
        );
    }

    fn end(&self, channel: &str) {
        self.send(
            channel,
            StasisEvent::End {
                channel: channel.to_string(),
            },
        );
    }

    /// I telefoni registrati di `member`, letti dal canale di chi chiama
    /// come farebbe il dialplan (`PJSIP_AOR`, `PJSIP_CONTACT`).
    fn register(&self, caller: &str, member: &str, uris: &[&str]) {
        let contacts: Vec<String> = (0..uris.len())
            .map(|index| format!("acme-{member};@c{index}"))
            .collect();
        self.ari.set_var(
            caller,
            &format!("PJSIP_AOR(acme-{member},contact)"),
            &contacts.join(","),
        );
        for (contact, uri) in contacts.iter().zip(uris) {
            self.ari
                .set_var(caller, &format!("PJSIP_CONTACT({contact},uri)"), uri);
        }
    }

    /// 100 chiama il gruppo dal canale `caller`; 101 e 102 hanno un telefono.
    fn page(&self, caller: &str) {
        self.register(caller, "101", &["sip:101@10.0.0.1:5060"]);
        self.register(caller, "102", &["sip:102@10.0.0.2:5060"]);
        self.call(caller);
    }

    /// Solo l'ingresso di `caller` nel gruppo, senza registrare telefoni.
    fn call(&self, caller: &str) {
        self.ari.set_var(caller, "YGG_AGENT", "100");
        self.ari.set_var(caller, "YGG_SERVICE_FALLBACK", BUSY);
        self.start(caller, "page,acme,tutti");
    }

    /// Il telefono del canale `member` ha risposto ed entra nell'applicazione.
    fn join(&self, member: &str, caller: &str) {
        self.start(member, &format!("page-member,{caller}"));
    }

    async fn update(&self, change: impl FnOnce(&mut PageGroup)) {
        let mut group = self
            .acme
            .collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
            .find_one(doc! { "_id": "tutti" })
            .await
            .unwrap()
            .unwrap();
        change(&mut group);
        assert!(update_page_group(&self.acme, &group).await.unwrap());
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

    async fn wait_originated(&self, count: usize) {
        for _ in 0..500 {
            if self.ari.originated().len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{count} originate attesi: {:?}", self.ari.actions());
    }

    /// Endpoint chiamati, senza ordine.
    fn endpoints(&self) -> BTreeSet<String> {
        self.ari
            .originated()
            .into_iter()
            .map(|request| request.endpoint)
            .collect()
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[tokio::test]
async fn originates_every_registered_phone_except_caller() {
    let h = harness().await;
    h.register("p1", "100", &["sip:100@10.0.0.9:5060"]);
    h.register(
        "p1",
        "101",
        &[
            "sip:101@10.0.0.1:5060",
            "sip:101@10.0.0.3:5062;transport=tcp",
        ],
    );
    h.register("p1", "102", &["sip:102@10.0.0.2:5060"]);
    h.call("p1");
    h.wait_originated(3).await;
    settle().await;
    assert_eq!(
        h.endpoints(),
        set(&[
            "PJSIP/acme-101/sip:101@10.0.0.1:5060",
            "PJSIP/acme-101/sip:101@10.0.0.3:5062;transport=tcp",
            "PJSIP/acme-102/sip:102@10.0.0.2:5060",
        ])
    );
    for request in h.ari.originated() {
        assert_eq!(request.app, "yggdrasil-services");
        assert_eq!(request.app_args, ["page-member", "p1"]);
        assert_eq!(request.originator.as_deref(), Some("p1"));
        // Limite di Asterisk anche sui membri: durata massima + 30 s.
        assert_eq!(
            request
                .variables
                .get("TIMEOUT(absolute)")
                .map(String::as_str),
            Some("150")
        );
    }
    h.wait_action("bridge ygg-page-p1 mixing").await;
}

#[tokio::test]
async fn one_way_members_are_muted() {
    let h = harness().await;
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 ygg-pm-p1-1 mute").await;
    // Chi chiama risponde ed entra quando arriva il primo membro, e parla.
    h.wait_action("answer p1").await;
    h.wait_action("add ygg-page-p1 p1").await;
    h.join("ygg-pm-p1-2", "p1");
    h.wait_action("add ygg-page-p1 ygg-pm-p1-2 mute").await;
    // Lo `StasisStart` di un membro non apre una sessione e non chiude
    // l'annuncio.
    settle().await;
    let actions = h.ari.actions();
    assert!(
        !actions
            .iter()
            .any(|a| a.starts_with("continue") || a.starts_with("hangup")),
        "{actions:?}"
    );
    assert_eq!(h.ari.count("add ygg-page-p1 p1"), 1, "{actions:?}");
}

#[tokio::test]
async fn two_way_members_can_talk() {
    let h = harness().await;
    h.update(|group| group.mode = PageMode::TwoWay).await;
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 ygg-pm-p1-1").await;
    // Un `StasisStart` ripetuto non aggiunge il membro due volte.
    h.join("ygg-pm-p1-1", "p1");
    settle().await;
    assert_eq!(h.ari.count("add ygg-page-p1 ygg-pm-p1-1"), 1);
    assert!(!h.ari.has("add ygg-page-p1 ygg-pm-p1-1 mute"));
}

#[tokio::test]
async fn headers_follow_the_group_method() {
    let h = harness().await;
    let cases = [
        (
            AutoAnswer::Auto,
            vec![
                ("PJSIP_HEADER(add,Call-Info)", "answer-after=0"),
                ("PJSIP_HEADER(add,Alert-Info)", "auto answer"),
            ],
        ),
        (
            AutoAnswer::CallInfo,
            vec![("PJSIP_HEADER(add,Call-Info)", "answer-after=0")],
        ),
        (
            AutoAnswer::AlertInfo,
            vec![("PJSIP_HEADER(add,Alert-Info)", "auto answer")],
        ),
        (
            AutoAnswer::Intercom,
            vec![("PJSIP_HEADER(add,Alert-Info)", "intercom")],
        ),
        (AutoAnswer::None, vec![]),
    ];
    for (index, (method, expected)) in cases.into_iter().enumerate() {
        h.update(|group| group.auto_answer = method).await;
        let caller = format!("p{index}");
        h.page(&caller);
        h.wait_originated(2 * (index + 1)).await;
        for request in &h.ari.originated()[2 * index..] {
            let headers: Vec<(&str, &str)> = request
                .variables
                .iter()
                .filter(|(name, _)| name.starts_with("PJSIP_HEADER"))
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let mut expected = expected.clone();
            expected.sort();
            assert_eq!(headers, expected, "{method:?}");
        }
    }
}

#[tokio::test]
async fn busy_member_is_skipped() {
    let h = harness().await;
    h.ari.set_var("p1", "DEVICE_STATE(PJSIP/acme-101)", "INUSE");
    h.ari
        .set_var("p1", "DEVICE_STATE(PJSIP/acme-102)", "NOT_INUSE");
    h.page("p1");
    h.wait_originated(1).await;
    settle().await;
    assert_eq!(
        h.endpoints(),
        set(&["PJSIP/acme-102/sip:102@10.0.0.2:5060"])
    );
}

#[tokio::test]
async fn skip_busy_off_still_calls_member() {
    let h = harness().await;
    h.update(|group| group.skip_busy = false).await;
    h.ari.set_var("p1", "DEVICE_STATE(PJSIP/acme-101)", "INUSE");
    h.page("p1");
    h.wait_originated(2).await;
    settle().await;
    assert_eq!(
        h.endpoints(),
        set(&[
            "PJSIP/acme-101/sip:101@10.0.0.1:5060",
            "PJSIP/acme-102/sip:102@10.0.0.2:5060",
        ])
    );
}

#[tokio::test]
async fn no_reachable_member_is_busy_tone() {
    let h = harness().await;
    // Nessun telefono registrato: nessun originate, subito l'occupato.
    h.call("p1");
    h.wait_action(&format!("continue p1 {BUSY}")).await;
    assert!(h.ari.originated().is_empty());
    assert!(!h.ari.has("answer p1"));
    assert!(h.ari.bridges.lock().unwrap().is_empty());

    // Telefoni chiamati che non rispondono: l'occupato quando l'ultimo cade.
    h.page("p2");
    h.wait_originated(2).await;
    h.send(
        "ygg-pm-p2-1",
        StasisEvent::Destroyed {
            channel: "ygg-pm-p2-1".to_string(),
            cause: 17,
        },
    );
    settle().await;
    assert!(!h.ari.has(&format!("continue p2 {BUSY}")));
    h.send(
        "ygg-pm-p2-2",
        StasisEvent::Destroyed {
            channel: "ygg-pm-p2-2".to_string(),
            cause: 18,
        },
    );
    h.wait_action(&format!("continue p2 {BUSY}")).await;
    h.wait_action("destroy ygg-page-p2").await;
    assert!(!h.ari.has("answer p2"));
}

#[tokio::test]
async fn caller_hangup_ends_page() {
    let h = harness().await;
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 p1").await;
    h.end("p1");
    // Anche il membro che non ha ancora risposto.
    h.wait_action("hangup ygg-pm-p1-1").await;
    h.wait_action("hangup ygg-pm-p1-2").await;
    h.wait_action("destroy ygg-page-p1").await;
    assert!(!h.ari.has("hangup p1"));
}

#[tokio::test]
async fn max_duration_ends_page() {
    let h = harness().await;
    // Sotto il minimo dei controlli: scritto a mano per non aspettare 10 s.
    h.acme
        .collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .update_one(
            doc! { "_id": "tutti" },
            doc! { "$set": { "max_seconds": 1_i64 } },
        )
        .await
        .unwrap();
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 p1").await;
    assert!(!h.ari.has("hangup p1"));
    h.wait_action("hangup p1").await;
    h.wait_action("hangup ygg-pm-p1-1").await;
    h.wait_action("hangup ygg-pm-p1-2").await;
    h.wait_action("destroy ygg-page-p1").await;
}

#[tokio::test]
async fn member_hangup_keeps_page() {
    let h = harness().await;
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.join("ygg-pm-p1-2", "p1");
    h.wait_action("add ygg-page-p1 ygg-pm-p1-2 mute").await;
    h.end("ygg-pm-p1-1");
    settle().await;
    assert!(!h.ari.has("hangup p1"));
    assert!(!h.ari.has("destroy ygg-page-p1"));
    h.end("p1");
    h.wait_action("hangup ygg-pm-p1-2").await;
    h.wait_action("destroy ygg-page-p1").await;
    assert!(!h.ari.has("hangup ygg-pm-p1-1"));
}

/// Canale vivo per `GET /channels`, fermo in `Stasis(yggdrasil-services,…)`.
fn live(id: &str, app_data: &str) -> AriChannel {
    AriChannel {
        id: id.to_string(),
        name: format!("PJSIP/acme-prov-{id}"),
        state: "Up".to_string(),
        caller: CallerId::default(),
        connected: CallerId::default(),
        dialplan: Some(DialplanCep {
            context: "tenant-acme-page_tutti".to_string(),
            exten: "s".to_string(),
            priority: 9,
            app_name: "Stasis".to_string(),
            app_data: app_data.to_string(),
        }),
        creationtime: String::new(),
        channelvars: Default::default(),
    }
}

#[tokio::test]
async fn reconnect_closes_active_page() {
    let h = harness().await;
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 ygg-pm-p1-1 mute").await;
    h.ari
        .add_channel(live("p1", "yggdrasil-services,page,acme,tutti"));
    h.ari
        .add_channel(live("ygg-pm-p1-1", "yggdrasil-services,page-member,p1"));
    h.ari
        .add_channel(live("ygg-pm-p1-2", "yggdrasil-services,page-member,p1"));
    h.send("", StasisEvent::Connected);
    h.wait_action("hangup p1").await;
    h.wait_action("hangup ygg-pm-p1-1").await;
    h.wait_action("hangup ygg-pm-p1-2").await;
    h.wait_action("destroy ygg-page-p1").await;
}

#[tokio::test]
async fn reconcile_destroys_page_bridge_without_session() {
    let h = harness().await;
    // Un annuncio rimasto da un `yggdrasil` precedente: nessuna sessione.
    h.ari.bridges.lock().unwrap().push(AriBridge {
        id: "ygg-page-old".to_string(),
        channels: vec!["old".to_string()],
    });
    // Il bridge di un annuncio vivo resta alla sua sessione.
    h.page("p1");
    h.wait_originated(2).await;
    for (channel, args) in [("p1", "page,acme,tutti"), ("ygg-pm-p1-1", "page-member,p1")] {
        h.ari
            .add_channel(live(channel, &format!("yggdrasil-services,{args}")));
    }
    h.send("", StasisEvent::Connected);
    h.wait_action("destroy ygg-page-old").await;
    // Lo chiude la sessione, per `Reconnected`: prima chi chiama, poi il
    // bridge, una volta sola.
    h.wait_action("destroy ygg-page-p1").await;
    settle().await;
    let actions = h.ari.actions();
    let at = |action: &str| actions.iter().position(|a| a == action).unwrap();
    assert!(at("hangup p1") < at("destroy ygg-page-p1"), "{actions:?}");
    assert_eq!(h.ari.count("destroy ygg-page-p1"), 1, "{actions:?}");
}

#[tokio::test]
async fn member_start_without_page_is_hung_up() {
    let h = harness().await;
    h.page("p1");
    h.wait_originated(2).await;
    // Un canale che l'annuncio non ha chiamato non entra, anche se cita chi
    // chiama negli argomenti.
    h.join("stranger", "p1");
    h.wait_action("hangup stranger").await;
    assert!(!h.ari.has("add ygg-page-p1 stranger mute"));
    h.end("p1");
    h.wait_action("destroy ygg-page-p1").await;
    // Annuncio finito: il telefono che risponde tardi è chiuso.
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("hangup ygg-pm-p1-1").await;
    assert!(!h.ari.actions().iter().any(|a| a.starts_with("continue")));
}

#[tokio::test]
async fn phone_failing_before_originate_returns_is_busy_tone() {
    let h = harness().await;
    *h.ari.destroy_on_originate.lock().unwrap() = Some(h.events.clone());
    h.page("p1");
    h.wait_originated(2).await;
    // Ogni telefono cade prima della risposta di `POST /channels`: subito
    // l'occupato, non il silenzio fino alla durata massima.
    h.wait_action(&format!("continue p1 {BUSY}")).await;
    h.wait_action("destroy ygg-page-p1").await;
    assert!(!h.ari.has("answer p1"));
}

#[tokio::test]
async fn transferred_member_is_closed_with_the_page() {
    let h = harness().await;
    h.update(|group| group.mode = PageMode::TwoWay).await;
    h.page("p1");
    h.wait_originated(2).await;
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 ygg-pm-p1-1").await;
    // Il membro trasferisce: il canale nuovo prende il suo posto.
    h.send(
        "xfer",
        StasisEvent::Transfer {
            channel: "xfer".to_string(),
            replaced: Some("ygg-pm-p1-1".to_string()),
        },
    );
    h.end("ygg-pm-p1-1");
    settle().await;
    h.end("p1");
    h.wait_action("hangup xfer").await;
    h.wait_action("destroy ygg-page-p1").await;
}

#[tokio::test]
async fn caller_hears_ring_until_first_member_joins() {
    let h = harness().await;
    h.page("p1");
    h.wait_originated(2).await;
    h.wait_action("ring p1").await;
    // Nessun membro è ancora entrato: il tono non è stato fermato.
    assert!(!h.ari.has("stop_ring p1"), "{:?}", h.ari.actions());
    h.join("ygg-pm-p1-1", "p1");
    h.wait_action("add ygg-page-p1 p1").await;
    let actions = h.ari.actions();
    let position = |needle: &str| actions.iter().position(|a| a == needle);
    let ring = position("ring p1").unwrap();
    let stop = position("stop_ring p1").unwrap();
    let add = position("add ygg-page-p1 p1").unwrap();
    assert!(ring < stop && stop < add, "{actions:?}");
}
