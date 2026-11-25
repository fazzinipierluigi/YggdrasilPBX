//! Runtime delle sale di conferenza nell'applicazione `yggdrasil-services`
//! (Fase 2, pezzo 5, Task 7): raccolta del PIN, ruoli, attesa del
//! moderatore con la musica, sala piena o bloccata, silenziato all'ingresso,
//! comandi DTMF, riconnessione di ARI, pulizia all'avvio e comandi del
//! pannello. Asterisk è un finto in memoria dietro `ServicesAri`; MongoDB è
//! reale.

mod common;
mod services_fake;

use mongodb::Database;
use mongodb::bson::DateTime;
use services_fake::FakeAri;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{AriBridge, AriChannel, CallerId, DialplanCep, StasisEvent, StasisMessage};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::call_services::conference::ConferenceControl;
use yggdrasil_server::call_services::{ServicesAri, ServicesContext, run_services};
use yggdrasil_server::services::ServiceError;
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::conference::{
    ConferenceRoom, ConferenceSession, Role, create_room, join_session, list_sessions, update_room,
};
use yggdrasil_telephony::voicemail::Secret;

const MAIN: &str = "ygg-conf-acme-900";
const WAIT: &str = "ygg-confwait-acme-900";
const FALLBACK: &str = "tenant-acme-conf_900,fallback,1";

/// Canale vivo per `GET /channels`, fermo nella sala 900.
fn live(id: &str) -> AriChannel {
    AriChannel {
        id: id.to_string(),
        name: format!("PJSIP/acme-prov-{id}"),
        state: "Up".to_string(),
        caller: CallerId::default(),
        connected: CallerId::default(),
        dialplan: Some(DialplanCep {
            context: "tenant-acme-conf_900".to_string(),
            exten: "s".to_string(),
            priority: 4,
            app_name: "Stasis".to_string(),
            app_data: "yggdrasil-services,conf,acme,900".to_string(),
        }),
        creationtime: String::new(),
        channelvars: Default::default(),
    }
}

struct Harness {
    _mongo: common::TestMongo,
    ari: Arc<FakeAri>,
    events: UnboundedSender<StasisMessage>,
    context: ServicesContext,
    acme: Database,
}

/// Tenant `acme`, sala 900 senza PIN e senza annuncio dei presenti (i test
/// che li vogliono la cambiano), il dispatcher in ascolto e la prima
/// riconciliazione (quella d'avvio) già fatta.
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
    let mut room = ConferenceRoom::new("Riunioni", "900");
    room.announce_count = false;
    create_room(&acme, &room).await.unwrap();
    let ari = Arc::new(FakeAri::default());
    let context = ServicesContext::new(mongo);
    let events = spawn_dispatcher(&ari, &context);
    let h = Harness {
        _mongo: test_mongo,
        ari,
        events,
        context,
        acme,
    };
    h.connected();
    settle().await;
    h
}

/// Un dispatcher nuovo sullo stesso Asterisk finto (un riavvio di
/// `yggdrasil` con un registro delle sale vuoto se `context` è nuovo).
fn spawn_dispatcher(
    ari: &Arc<FakeAri>,
    context: &ServicesContext,
) -> UnboundedSender<StasisMessage> {
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let services: Arc<dyn ServicesAri> = ari.clone();
    tokio::spawn(run_services(services, context.clone(), receiver));
    events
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

    fn connected(&self) {
        self.send("", StasisEvent::Connected);
    }

    /// Il canale entra nella sala 900.
    fn call(&self, channel: &str) {
        self.ari.set_var(channel, "YGG_SERVICE_FALLBACK", FALLBACK);
        self.send(
            channel,
            StasisEvent::Start {
                channel: channel.to_string(),
                args: ["conf", "acme", "900"].map(str::to_string).to_vec(),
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

    fn dtmf(&self, channel: &str, digits: &str) {
        for digit in digits.chars() {
            self.send(
                channel,
                StasisEvent::Dtmf {
                    channel: channel.to_string(),
                    digit: digit.to_string(),
                },
            );
        }
    }

    async fn update(&self, change: impl FnOnce(&mut ConferenceRoom)) {
        let mut room = yggdrasil_telephony::conference::find_room(&self.acme, "900")
            .await
            .unwrap()
            .unwrap();
        change(&mut room);
        assert!(update_room(&self.acme, &room).await.unwrap());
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

    async fn wait_count(&self, action: &str, count: usize) {
        for _ in 0..500 {
            if self.ari.actions().iter().filter(|a| *a == action).count() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "azione «{action}» attesa {count} volte: {:?}",
            self.ari.actions()
        );
    }

    /// Id della riproduzione di `media` sul canale, appena arriva.
    async fn played(&self, channel: &str, media: &str) -> String {
        let prefix = format!("play {channel} ");
        for _ in 0..500 {
            if let Some(action) = self
                .ari
                .actions()
                .iter()
                .find(|a| a.starts_with(&prefix) && a.ends_with(&format!(" {media}")))
            {
                return action.split(' ').nth(2).unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "riproduzione «{media}» su {channel} non arrivata: {:?}",
            self.ari.actions()
        );
    }

    /// Aspetta la riproduzione di `media` sul canale e la fa finire.
    async fn finish(&self, channel: &str, media: &str) {
        let id = self.played(channel, media).await;
        self.send(channel, StasisEvent::PlaybackFinished { id });
    }

    async fn sessions(&self) -> Vec<ConferenceSession> {
        list_sessions(&self.acme, Some("900")).await.unwrap()
    }

    async fn wait_session(&self, channel: &str) -> ConferenceSession {
        for _ in 0..500 {
            if let Some(session) = self
                .sessions()
                .await
                .into_iter()
                .find(|session| session.channel == channel)
            {
                return session;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("sessione di {channel} non scritta");
    }

    async fn wait_muted(&self, channel: &str, muted: bool) {
        for _ in 0..500 {
            if self.wait_session(channel).await.muted == muted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{channel}: silenziato non è {muted}");
    }

    async fn wait_no_sessions(&self) {
        for _ in 0..500 {
            if self.sessions().await.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("sessioni rimaste: {:?}", self.sessions().await);
    }

    /// Il canale entra con un PIN e finisce nel bridge `bridge`.
    async fn enter(&self, channel: &str, pin: &str, bridge: &str) {
        self.call(channel);
        self.played(channel, "sound:conf-getpin").await;
        self.dtmf(channel, &format!("{pin}#"));
        self.wait_action(&format!("add {bridge} {channel}")).await;
    }

    fn control(&self) -> ConferenceControl {
        let ari: Arc<dyn ServicesAri> = self.ari.clone();
        ConferenceControl::new(self.context.clone(), ari)
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

fn secret(pin: &str) -> Option<Secret> {
    Some(Secret::new(pin))
}

#[tokio::test]
async fn pin_three_wrong_attempts_hangs_up() {
    let h = harness().await;
    h.update(|room| room.user_pin = secret("1234")).await;
    h.call("c1");
    h.wait_action("answer c1").await;
    let first = h.played("c1", "sound:conf-getpin").await;
    h.dtmf("c1", "1111#");
    // DTMF non ferma la riproduzione ARI: la ferma il runtime.
    h.wait_action(&format!("stop_playback {first}")).await;
    h.played("c1", "sound:conf-invalidpin,sound:conf-getpin")
        .await;
    h.dtmf("c1", "2222#");
    h.wait_count("play_media c1 sound:conf-invalidpin,sound:conf-getpin", 2)
        .await;
    h.dtmf("c1", "3333#");
    h.finish("c1", "sound:conf-invalidpin").await;
    h.wait_action("hangup c1").await;
    settle().await;
    assert_eq!(h.ari.count("play_media c1 sound:conf-getpin"), 1);
    assert_eq!(h.ari.count("add "), 0, "{:?}", h.ari.actions());
    assert_eq!(h.ari.count("bridge "), 0, "{:?}", h.ari.actions());
    assert!(h.sessions().await.is_empty());
}

#[tokio::test]
async fn pin_timer_waits_for_prompt_end() {
    let h = harness().await;
    h.update(|room| room.user_pin = secret("1234")).await;
    h.call("c1");
    let id = h.played("c1", "sound:conf-getpin").await;
    // Un prompt più lungo dei 5 s senza tasti: il tentativo non si chiude.
    tokio::time::sleep(Duration::from_millis(5600)).await;
    assert_eq!(
        h.ari
            .count("play_media c1 sound:conf-invalidpin,sound:conf-getpin"),
        0,
        "{:?}",
        h.ari.actions()
    );
    assert!(!h.ari.has("hangup c1"));
    h.send("c1", StasisEvent::PlaybackFinished { id });
    h.dtmf("c1", "1234#");
    h.wait_action(&format!("add {MAIN} c1")).await;
}

#[tokio::test]
async fn failed_mute_on_join_is_not_recorded() {
    let h = harness().await;
    h.update(|room| room.muted_on_join = true).await;
    h.ari.fail("mute", 1);
    h.call("c1");
    h.wait_action(&format!("add {MAIN} c1")).await;
    assert!(h.ari.has("mute c1 In"));
    settle().await;
    assert!(!h.wait_session("c1").await.muted);
    // Lo stato in memoria segue: il primo `1` silenzia.
    h.dtmf("c1", "1");
    h.wait_count("mute c1 In", 2).await;
    h.wait_muted("c1", true).await;
}

#[tokio::test]
async fn admin_pin_joins_as_admin() {
    let h = harness().await;
    h.update(|room| {
        room.user_pin = secret("1234");
        room.admin_pin = secret("9999");
    })
    .await;
    h.enter("c1", "9999", MAIN).await;
    assert_eq!(h.wait_session("c1").await.role, Role::Admin);
    h.enter("c2", "1234", MAIN).await;
    assert_eq!(h.wait_session("c2").await.role, Role::User);
    assert!(h.ari.has(&format!("bridge {MAIN} mixing,dtmf_events")));
    assert_eq!(h.ari.count(&format!("bridge {MAIN} ")), 1);
}

#[tokio::test]
async fn no_pins_joins_directly() {
    let h = harness().await;
    h.call("c1");
    h.wait_action(&format!("add {MAIN} c1")).await;
    assert!(h.ari.has("answer c1"));
    assert_eq!(h.ari.count("play_media c1 sound:conf-getpin"), 0);
    assert!(h.ari.has(&format!("bridge {MAIN} mixing,dtmf_events")));
    assert_eq!(h.wait_session("c1").await.role, Role::User);
    // Da solo sente la musica; con il secondo si ferma.
    h.wait_action(&format!("bridge_moh {MAIN} -")).await;
    h.call("c2");
    h.wait_action(&format!("add {MAIN} c2")).await;
    h.wait_action(&format!("bridge_unmoh {MAIN}")).await;
}

#[tokio::test]
async fn announces_the_count_before_entering() {
    let h = harness().await;
    h.update(|room| {
        room.announce_count = true;
        room.join_leave_sound = true;
    })
    .await;
    h.call("c1");
    h.finish("c1", "sound:conf-onlyperson").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.call("c2");
    let id = h
        .played("c2", "sound:conf-thereare,number:1,sound:conf-otherinparty")
        .await;
    settle().await;
    // Prima della fine dell'annuncio non entra.
    assert!(!h.ari.has(&format!("add {MAIN} c2")));
    h.send("c2", StasisEvent::PlaybackFinished { id });
    h.wait_action(&format!("add {MAIN} c2")).await;
    h.wait_action(&format!("bridge_play {MAIN} sound:confbridge-join"))
        .await;
    h.end("c2");
    h.wait_action(&format!("bridge_play {MAIN} sound:confbridge-leave"))
        .await;
}

#[tokio::test]
async fn waits_for_admin_with_music() {
    let h = harness().await;
    h.update(|room| {
        room.user_pin = secret("1234");
        room.admin_pin = secret("9999");
        room.wait_for_admin = true;
        room.music_class = Some("attesa".to_string());
    })
    .await;
    h.call("c1");
    h.played("c1", "sound:conf-getpin").await;
    h.dtmf("c1", "1234#");
    h.finish("c1", "sound:conf-waitforleader").await;
    h.wait_action(&format!("add {WAIT} c1")).await;
    assert!(h.ari.has(&format!("bridge {WAIT} holding")));
    assert!(h.ari.has(&format!("bridge_moh {WAIT} attesa")));
    assert!(!h.ari.has(&format!("add {MAIN} c1")));
    // Entra il moderatore: il partecipante passa con un solo addChannel.
    h.enter("c2", "9999", MAIN).await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    assert_eq!(h.ari.count(&format!("add {MAIN} c1")), 1);
    assert_eq!(h.ari.count("remove "), 0);
}

#[tokio::test]
async fn wait_for_admin_without_admin_pin_does_not_wait() {
    let h = harness().await;
    h.update(|room| room.wait_for_admin = true).await;
    h.call("c1");
    h.wait_action(&format!("add {MAIN} c1")).await;
    assert_eq!(h.ari.count(&format!("bridge {WAIT}")), 0);
}

#[tokio::test]
async fn last_admin_leaving_sends_back_to_waiting() {
    let h = harness().await;
    h.update(|room| {
        room.user_pin = secret("1234");
        room.admin_pin = secret("9999");
        room.wait_for_admin = true;
    })
    .await;
    h.enter("c2", "9999", MAIN).await;
    h.enter("c1", "1234", MAIN).await;
    h.end("c2");
    h.wait_action(&format!("add {WAIT} c1")).await;
    assert!(h.ari.has(&format!("bridge_moh {WAIT} -")));
    settle().await;
    assert!(!h.ari.has("hangup c1"));
    assert_eq!(h.sessions().await.len(), 1);
}

#[tokio::test]
async fn last_admin_leaving_ends_when_configured() {
    let h = harness().await;
    h.update(|room| {
        room.user_pin = secret("1234");
        room.admin_pin = secret("9999");
        room.end_on_admin_leave = true;
    })
    .await;
    h.enter("c1", "1234", MAIN).await;
    h.enter("c2", "9999", MAIN).await;
    h.enter("c3", "1234", MAIN).await;
    h.end("c2");
    h.wait_action("hangup c1").await;
    h.wait_action("hangup c3").await;
    h.end("c1");
    h.end("c3");
    h.wait_action(&format!("destroy {MAIN}")).await;
    h.wait_no_sessions().await;
}

#[tokio::test]
async fn full_room_is_refused() {
    let h = harness().await;
    h.update(|room| {
        room.max_members = 2;
        room.admin_pin = secret("9999");
    })
    .await;
    // Il moderatore conta come gli altri.
    h.enter("c1", "9999", MAIN).await;
    h.enter("c2", "", MAIN).await;
    h.call("c3");
    h.played("c3", "sound:conf-getpin").await;
    h.dtmf("c3", "9999#");
    h.finish("c3", "sound:conf-full").await;
    h.wait_action("hangup c3").await;
    assert!(!h.ari.has(&format!("add {MAIN} c3")));
    assert_eq!(h.sessions().await.len(), 2);
}

#[tokio::test]
async fn simultaneous_joins_respect_the_limit() {
    let h = harness().await;
    h.update(|room| room.max_members = 2).await;
    *h.ari.add_delay.lock().unwrap() = Duration::from_millis(100);
    for channel in ["c1", "c2", "c3", "c4"] {
        h.call(channel);
    }
    for _ in 0..500 {
        if h.ari.count("hangup ") >= 2 {
            break;
        }
        // I rifiutati sentono la sala piena.
        for channel in ["c1", "c2", "c3", "c4"] {
            if let Some(action) =
                h.ari.actions().iter().find(|a| {
                    a.starts_with(&format!("play {channel} ")) && a.ends_with("conf-full")
                })
            {
                let id = action.split(' ').nth(2).unwrap().to_string();
                h.send(channel, StasisEvent::PlaybackFinished { id });
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    settle().await;
    assert_eq!(
        h.ari.count(&format!("add {MAIN} ")),
        2,
        "{:?}",
        h.ari.actions()
    );
    assert_eq!(h.ari.count("hangup "), 2, "{:?}", h.ari.actions());
    assert_eq!(h.ari.count(&format!("bridge {MAIN} ")), 1);
    assert_eq!(h.sessions().await.len(), 2);
}

#[tokio::test]
async fn muted_on_join_for_users_only() {
    let h = harness().await;
    h.update(|room| {
        room.user_pin = secret("1234");
        room.admin_pin = secret("9999");
        room.muted_on_join = true;
    })
    .await;
    h.enter("c1", "1234", MAIN).await;
    assert!(h.ari.has("mute c1 In"));
    h.wait_muted("c1", true).await;
    h.enter("c2", "9999", MAIN).await;
    settle().await;
    assert!(!h.ari.has("mute c2 In"));
    assert!(!h.wait_session("c2").await.muted);
}

#[tokio::test]
async fn dtmf_1_toggles_self_mute() {
    let h = harness().await;
    h.call("c1");
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.dtmf("c1", "1");
    h.wait_action("mute c1 In").await;
    h.wait_muted("c1", true).await;
    h.played("c1", "sound:conf-muted").await;
    h.dtmf("c1", "1");
    h.wait_action("unmute c1 In").await;
    h.wait_muted("c1", false).await;
    h.played("c1", "sound:conf-unmuted").await;
    // Un tasto diverso si ignora; `#` esce.
    h.dtmf("c1", "7#");
    h.wait_action("hangup c1").await;
    h.wait_no_sessions().await;
    h.wait_action(&format!("destroy {MAIN}")).await;
}

#[tokio::test]
async fn admin_star_locks_the_room() {
    let h = harness().await;
    h.update(|room| {
        room.user_pin = secret("1234");
        room.admin_pin = secret("9999");
    })
    .await;
    h.enter("c1", "9999", MAIN).await;
    h.enter("c4", "1234", MAIN).await;
    // `*` di un partecipante non blocca.
    h.dtmf("c4", "*");
    h.dtmf("c1", "*");
    h.played("c1", "sound:conf-lockednow").await;
    assert_eq!(h.ari.count("play_media c4 sound:conf-lockednow"), 0);
    h.call("c2");
    h.played("c2", "sound:conf-getpin").await;
    h.dtmf("c2", "1234#");
    h.finish("c2", "sound:conf-locked").await;
    h.wait_action("hangup c2").await;
    assert!(!h.ari.has(&format!("add {MAIN} c2")));
    // Un moderatore entra lo stesso.
    h.enter("c3", "9999", MAIN).await;
    h.dtmf("c1", "*");
    h.played("c1", "sound:conf-unlockednow").await;
}

#[tokio::test]
async fn reconnect_keeps_the_room_alive() {
    let h = harness().await;
    h.call("c1");
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.call("c2");
    h.wait_action(&format!("add {MAIN} c2")).await;
    h.ari.add_channel(live("c1"));
    h.ari.add_channel(live("c2"));
    let before = h.ari.actions().len();
    h.connected();
    settle().await;
    let after: Vec<String> = h.ari.actions()[before..].to_vec();
    assert!(
        after
            .iter()
            .all(|a| !a.starts_with("hangup") && !a.starts_with("destroy")),
        "{after:?}"
    );
    assert_eq!(h.sessions().await.len(), 2);
    h.dtmf("c1", "1");
    h.wait_action("mute c1 In").await;

    // Riavvio di yggdrasil con Asterisk vivo: la sala si ricostruisce da
    // `GET /bridges` e dalle sessioni.
    let restarted = ServicesContext::new(h.context.mongo.clone());
    let events = spawn_dispatcher(&h.ari, &restarted);
    let before = h.ari.actions().len();
    events
        .send(StasisMessage {
            channel: String::new(),
            event: StasisEvent::Connected,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    let after: Vec<String> = h.ari.actions()[before..].to_vec();
    assert!(
        after
            .iter()
            .all(|a| !a.starts_with("hangup") && !a.starts_with("destroy")),
        "{after:?}"
    );
    events
        .send(StasisMessage {
            channel: "c2".to_string(),
            event: StasisEvent::Dtmf {
                channel: "c2".to_string(),
                digit: "1".to_string(),
            },
        })
        .unwrap();
    h.wait_action("mute c2 In").await;
    // Il primo ripreso è ancora silenziato: il secondo `1` lo riattiva.
    events
        .send(StasisMessage {
            channel: "c1".to_string(),
            event: StasisEvent::Dtmf {
                channel: "c1".to_string(),
                digit: "1".to_string(),
            },
        })
        .unwrap();
    h.wait_action("unmute c1 In").await;
}

#[tokio::test]
async fn startup_clears_stale_sessions() {
    let test_h = harness_without_startup().await;
    let h = &test_h;
    join_session(&h.acme, "900", "gone", Role::User)
        .await
        .unwrap();
    join_session(&h.acme, "900", "gone2", Role::Admin)
        .await
        .unwrap();
    h.ari.bridges.lock().unwrap().push(AriBridge {
        id: MAIN.to_string(),
        channels: Vec::new(),
    });
    h.ari.bridges.lock().unwrap().push(AriBridge {
        id: WAIT.to_string(),
        channels: vec!["gone".to_string()],
    });
    // Un bridge che non è di una sala non si tocca.
    h.ari.bridges.lock().unwrap().push(AriBridge {
        id: "altro".to_string(),
        channels: Vec::new(),
    });
    h.connected();
    h.wait_no_sessions().await;
    h.wait_action(&format!("destroy {MAIN}")).await;
    h.wait_action(&format!("destroy {WAIT}")).await;
    settle().await;
    assert!(!h.ari.has("destroy altro"));
}

/// Come [`harness`], ma senza la prima riconciliazione.
async fn harness_without_startup() -> Harness {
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
    create_room(&acme, &ConferenceRoom::new("Riunioni", "900"))
        .await
        .unwrap();
    let ari = Arc::new(FakeAri::default());
    let context = ServicesContext::new(mongo);
    let events = spawn_dispatcher(&ari, &context);
    Harness {
        _mongo: test_mongo,
        ari,
        events,
        context,
        acme,
    }
}

#[tokio::test]
async fn commands_act_only_on_the_room_channels() {
    let h = harness().await;
    let mut other = ConferenceRoom::new("Altra", "901");
    other.announce_count = false;
    create_room(&h.acme, &other).await.unwrap();
    h.call("c1");
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.wait_session("c1").await;
    let control = h.control();
    let acme = TenantSlug::parse("acme").unwrap();
    // Canale di un'altra sala o sconosciuto: niente.
    assert!(matches!(
        control.mute(&acme, "901", "c1").await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        control.kick(&acme, "900", "nessuno").await,
        Err(ServiceError::NotFound)
    ));
    assert!(!h.ari.has("mute c1 In"));
    control.mute(&acme, "900", "c1").await.unwrap();
    assert!(h.ari.has("mute c1 In"));
    h.wait_muted("c1", true).await;
    control.unmute(&acme, "900", "c1").await.unwrap();
    assert!(h.ari.has("unmute c1 In"));
    h.wait_muted("c1", false).await;
    control.lock(&acme, "900", true).await.unwrap();
    h.call("c2");
    h.finish("c2", "sound:conf-locked").await;
    h.wait_action("hangup c2").await;
    control.lock(&acme, "900", false).await.unwrap();
    h.call("c3");
    h.wait_action(&format!("add {MAIN} c3")).await;
    control.kick(&acme, "900", "c3").await.unwrap();
    h.wait_action("hangup c3").await;
    control.end(&acme, "900").await.unwrap();
    h.wait_action("hangup c1").await;
    assert!(matches!(
        control.end(&acme, "901").await,
        Err(ServiceError::NotFound)
    ));
}
