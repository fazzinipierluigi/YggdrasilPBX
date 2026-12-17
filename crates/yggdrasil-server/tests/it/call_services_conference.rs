//! Runtime delle sale di conferenza nell'applicazione `yggdrasil-services`
//! (Fase 2, pezzo 5, Task 7): raccolta del PIN, ruoli, attesa del
//! moderatore con la musica, sala piena o bloccata, silenziato all'ingresso,
//! comandi DTMF, riconnessione di ARI, pulizia all'avvio e comandi del
//! pannello; registrazione delle sale (Fase 2, pezzo 6, Task 5). Asterisk è
//! un finto in memoria dietro `ServicesAri`; MongoDB e il disco sono reali.

use crate::common;
use crate::services_fake;

use mongodb::Database;
use mongodb::bson::DateTime;
use services_fake::FakeAri;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{AriBridge, AriChannel, CallerId, DialplanCep, StasisEvent, StasisMessage};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::call_services::conference::{COLLECT_RETRY, ConferenceControl, FINISH_GUARD};
use yggdrasil_server::call_services::{ServicesAri, ServicesContext, run_services};
use yggdrasil_server::services::ServiceError;
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::conference::{
    ConferenceRoom, ConferenceSession, Role, create_room, join_session, list_sessions, update_room,
};
use yggdrasil_telephony::recording::{
    RecordingMeta, RecordingOrigin, RecordingQuery, list_recordings,
};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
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
    /// Cartella dei dati: spool delle sale e registrazioni.
    data: tempfile::TempDir,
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
    let data = tempfile::tempdir().unwrap();
    let context = ServicesContext::new(mongo).with_data_dir(data.path());
    let events = spawn_dispatcher(&ari, &context);
    let h = Harness {
        _mongo: test_mongo,
        data,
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

    /// Nome della `n`-esima registrazione avviata (da 1) sul bridge della
    /// sala, appena arriva.
    async fn recording_name(&self, n: usize) -> String {
        let prefix = format!("record {MAIN} ");
        for _ in 0..500 {
            let started: Vec<String> = self
                .ari
                .actions()
                .into_iter()
                .filter(|a| a.starts_with(&prefix))
                .collect();
            if let Some(action) = started.get(n - 1) {
                let mut parts = action.split(' ');
                let name = parts.nth(2).unwrap().to_string();
                assert_eq!(parts.next(), Some("wav"), "{action}");
                return name;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("registrazione {n} non avviata: {:?}", self.ari.actions());
    }

    /// File della registrazione `name` nello spool di Asterisk.
    fn spool_file(&self, name: &str) -> PathBuf {
        self.data
            .path()
            .join("asterisk-var/spool/recording")
            .join(format!("{name}.wav"))
    }

    /// Asterisk ha scritto `seconds` secondi della registrazione `name`.
    fn write_spool(&self, name: &str, seconds: u32) {
        let path = self.spool_file(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, wav(seconds)).unwrap();
    }

    async fn recordings(&self) -> Vec<RecordingMeta> {
        list_recordings(&self.acme, &RecordingQuery::default(), 0)
            .await
            .unwrap()
    }

    async fn wait_recordings(&self, count: usize) -> Vec<RecordingMeta> {
        for _ in 0..500 {
            let found = self.recordings().await;
            if found.len() >= count {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "metadati delle registrazioni non scritti: {:?}",
            self.ari.actions()
        );
    }

    /// Posizione della prima azione `action` nel registro del finto.
    fn position(&self, action: &str) -> usize {
        self.ari
            .actions()
            .iter()
            .position(|a| a == action)
            .unwrap_or_else(|| panic!("azione «{action}» assente: {:?}", self.ari.actions()))
    }

    fn control(&self) -> ConferenceControl {
        let ari: Arc<dyn ServicesAri> = self.ari.clone();
        ConferenceControl::new(self.context.clone(), ari)
    }
}

/// WAV mono 8 kHz 16 bit di `seconds` secondi di silenzio.
fn wav(seconds: u32) -> Vec<u8> {
    let data = seconds * 16_000;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&8000u32.to_le_bytes());
    bytes.extend_from_slice(&16_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.extend(std::iter::repeat_n(0u8, data as usize));
    bytes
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
    // L'orologio di tokio si ferma solo qui, così gli accessi a MongoDB del
    // resto del test non vedono scadere i loro timeout.
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(5600)).await;
    tokio::time::resume();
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
    let data = tempfile::tempdir().unwrap();
    let context = ServicesContext::new(mongo).with_data_dir(data.path());
    let events = spawn_dispatcher(&ari, &context);
    Harness {
        _mongo: test_mongo,
        data,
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

/// La sala registrata entra in registrazione dopo il primo ingresso nel
/// bridge, con un nome senza numeri di chi chiama; chi entra dopo non ne
/// apre un'altra.
#[tokio::test]
async fn recorded_room_starts_with_first_member() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    // Dopo l'ingresso: su un bridge vuoto la registrazione finirebbe da sola.
    assert!(
        h.position(&format!("add {MAIN} c1")) < h.position(&format!("record {MAIN} {name} wav"))
    );
    // `<tenant>/AAAA/MM/GG/conf-<sala>-<istante>`: relativo allo spool, senza
    // `..` né `/` iniziale.
    let parts: Vec<&str> = name.split('/').collect();
    assert_eq!(parts.len(), 5, "{name}");
    assert_eq!(parts[0], "acme");
    assert!(parts[4].starts_with("conf-900-"), "{name}");
    assert!(!name.contains(".."), "{name}");
    h.call("c2");
    h.finish("c2", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c2")).await;
    settle().await;
    assert_eq!(h.ari.count("record "), 1, "{:?}", h.ari.actions());

    // Una sala non registrata non registra.
    let mut other = ConferenceRoom::new("Altra", "901");
    other.announce_count = false;
    create_room(&h.acme, &other).await.unwrap();
    h.ari.set_var("c3", "YGG_SERVICE_FALLBACK", FALLBACK);
    h.send(
        "c3",
        StasisEvent::Start {
            channel: "c3".to_string(),
            args: ["conf", "acme", "901"].map(str::to_string).to_vec(),
            context: None,
            state: None,
        },
    );
    h.wait_action("add ygg-conf-acme-901 c3").await;
    settle().await;
    assert_eq!(h.ari.count("record "), 1, "{:?}", h.ari.actions());
    assert_eq!(h.ari.count("play_media c3 "), 0, "{:?}", h.ari.actions());
}

/// Ognuno che entra sente l'avviso, solo lui, prima di entrare; la sala può
/// usare un audio della libreria.
#[tokio::test]
async fn each_member_hears_the_announcement() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.call("c2");
    h.played("c2", "sound:conf-now-recording").await;
    // Fino alla fine dell'avviso c2 non entra.
    settle().await;
    assert!(!h.ari.has(&format!("add {MAIN} c2")));
    h.finish("c2", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c2")).await;
    assert_eq!(h.ari.count("play_media c1 sound:conf-now-recording"), 1);
    assert_eq!(h.ari.count("play_media c2 sound:conf-now-recording"), 1);
    // Né l'avviso né altro sul bridge della sala.
    assert_eq!(h.ari.count("bridge_play "), 0, "{:?}", h.ari.actions());

    // Con l'annuncio dei presenti l'avviso viene prima.
    h.update(|room| room.announce_count = true).await;
    h.call("c3");
    h.finish(
        "c3",
        "sound:conf-now-recording,sound:conf-thereare,number:2,sound:conf-otherinparty",
    )
    .await;
    h.wait_action(&format!("add {MAIN} c3")).await;

    // Audio della libreria del tenant.
    create_sound(&h.acme, "avviso", None, SoundOrigin::Uploaded, 2000, None)
        .await
        .unwrap();
    h.update(|room| {
        room.announce_count = false;
        room.record_announce_sound = Some("avviso".to_string());
    })
    .await;
    let custom = format!(
        "sound:{}",
        h.data.path().join("sounds/acme/avviso").display()
    );
    h.call("c4");
    h.finish("c4", &custom).await;
    h.wait_action(&format!("add {MAIN} c4")).await;

    // Un audio che non c'è: quello di sistema.
    h.update(|room| room.record_announce_sound = Some("sparito".to_string()))
        .await;
    h.call("c5");
    h.finish("c5", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c5")).await;
}

/// Con la sala vuota la registrazione si ferma prima che il bridge sparisca;
/// a `RecordingFinished` il file passa nella cartella del tenant con i suoi
/// metadati. La sala riaperta registra in un file nuovo.
#[tokio::test]
async fn empty_room_stops_and_writes_metadata() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.write_spool(&name, 2);
    h.end("c1");
    h.wait_action(&format!("stop_recording {name}")).await;
    h.wait_action(&format!("destroy {MAIN}")).await;
    assert!(h.position(&format!("stop_recording {name}")) < h.position(&format!("destroy {MAIN}")));
    // Asterisk chiude il file e avvisa: l'evento di un bridge non ha canale.
    h.send("", StasisEvent::RecordingFinished { name: name.clone() });
    let found = h.wait_recordings(1).await;
    let meta = &found[0];
    assert_eq!(
        meta.origin,
        RecordingOrigin::Conference {
            id: "900".to_string(),
            name: "Riunioni".to_string()
        }
    );
    assert_eq!(meta.duration_s, 2);
    assert_eq!(meta.size_bytes, 44 + 32_000);
    assert!(meta.ended_at >= meta.started_at);
    assert!(meta.file.starts_with("acme/"), "{}", meta.file);
    assert!(meta.file.ends_with(".wav"), "{}", meta.file);
    let moved = h
        .data
        .path()
        .join("asterisk-var/recordings")
        .join(&meta.file);
    assert!(moved.is_file(), "{}", moved.display());
    assert!(!h.spool_file(&name).exists());
    // Un evento ripetuto non duplica nulla.
    h.send("", StasisEvent::RecordingFinished { name: name.clone() });
    settle().await;
    assert_eq!(h.recordings().await.len(), 1);

    // La sala riaperta: un file nuovo.
    h.call("c2");
    h.finish("c2", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c2")).await;
    let second = h.recording_name(2).await;
    assert_ne!(second, name);
}

/// Dopo una riconnessione la registrazione ancora viva continua nello stesso
/// file (scostamento 1 della spec).
#[tokio::test]
async fn reconnect_keeps_the_live_recording() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.ari.add_channel(live("c1"));
    h.connected();
    h.wait_action(&format!("live_recording {name}")).await;
    settle().await;
    assert_eq!(h.ari.count("record "), 1, "{:?}", h.ari.actions());
    assert_eq!(h.ari.count("stop_recording "), 0, "{:?}", h.ari.actions());
}

/// Dopo una riconnessione, con partecipanti in sala e la registrazione
/// sparita (Asterisk riavviato, sala ricreata), se ne apre una nuova in un
/// file nuovo.
#[tokio::test]
async fn reconnect_reopens_when_the_recording_is_gone() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.ari.add_channel(live("c1"));
    h.ari.live_recordings.lock().unwrap().remove(&name);
    h.connected();
    let second = h.recording_name(2).await;
    assert_ne!(second, name);
    settle().await;
    assert_eq!(h.ari.count("record "), 2, "{:?}", h.ari.actions());
}

/// L'ultimo esce mentre il WebSocket è chiuso: `RecordingFinished` è perso.
/// Alla riconnessione la registrazione non è più viva ma è salvata: il file
/// si sposta e i metadati si scrivono.
#[tokio::test]
async fn finished_while_disconnected_is_collected_from_stored() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.write_spool(&name, 3);
    // c1 non è più in `GET /channels`; Asterisk ha chiuso la registrazione.
    h.ari.live_recordings.lock().unwrap().remove(&name);
    h.ari.stored_recordings.lock().unwrap().insert(name.clone());
    h.connected();
    let found = h.wait_recordings(1).await;
    assert_eq!(found[0].duration_s, 3);
    assert!(
        h.data
            .path()
            .join("asterisk-var/recordings")
            .join(&found[0].file)
            .is_file()
    );
    assert!(!h.spool_file(&name).exists());
    assert!(h.ari.has(&format!("live_recording {name}")));
    assert!(h.ari.has(&format!("stored_recording {name}")));
    assert_eq!(h.ari.count("stop_recording "), 0, "{:?}", h.ari.actions());
    assert_eq!(h.ari.count("record "), 1, "{:?}", h.ari.actions());
}

/// Il passo `recording` del registro va solo a chi è ammesso in una sala
/// registrata: il runtime accende `YGG_CONF_REC`, che l'hangup handler
/// della sala legge. Chi è respinto (PIN sbagliato) non lo ha.
#[tokio::test]
async fn only_admitted_members_get_the_recording_step() {
    let h = harness().await;
    h.update(|room| {
        room.record = true;
        room.user_pin = secret("1234");
    })
    .await;
    h.call("c1");
    h.played("c1", "sound:conf-getpin").await;
    h.dtmf("c1", "1234#");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.wait_action("setvar c1 YGG_CONF_REC=1").await;

    h.call("c2");
    h.played("c2", "sound:conf-getpin").await;
    h.dtmf("c2", "1111#");
    h.played("c2", "sound:conf-invalidpin,sound:conf-getpin")
        .await;
    h.dtmf("c2", "2222#");
    h.wait_count("play_media c2 sound:conf-invalidpin,sound:conf-getpin", 2)
        .await;
    h.dtmf("c2", "3333#");
    h.finish("c2", "sound:conf-invalidpin").await;
    h.wait_action("hangup c2").await;
    settle().await;
    assert_eq!(h.ari.count("setvar c2 "), 0, "{:?}", h.ari.actions());

    // Sala non registrata: nessun passo.
    h.update(|room| {
        room.record = false;
        room.user_pin = None;
    })
    .await;
    h.end("c1");
    h.wait_no_sessions().await;
    h.call("c3");
    h.wait_action(&format!("add {MAIN} c3")).await;
    settle().await;
    assert_eq!(h.ari.count("setvar c3 "), 0, "{:?}", h.ari.actions());
}

/// I metadati della sala elencano gli interni entrati e, a parte, i numeri
/// esterni (grezzo ed E.164), con il `linkedid` del primo partecipante: il
/// filtro per interno trova la sala.
#[tokio::test]
async fn room_metadata_lists_the_participants() {
    let h = harness().await;
    yggdrasil_telephony::extension::create_extension(&h.acme, "201", "Mario", "acme")
        .await
        .unwrap();
    h.update(|room| room.record = true).await;
    h.ari.set_var("c1", "CALLERID(num)", "201");
    h.ari.set_var("c1", "CHANNEL(linkedid)", "1700000000.1");
    h.ari.set_var("c2", "CALLERID(num)", "3331234567");
    h.ari.set_var("c2", "CHANNEL(linkedid)", "1700000000.2");
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.call("c2");
    h.finish("c2", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c2")).await;
    h.write_spool(&name, 1);
    h.end("c1");
    h.end("c2");
    h.wait_action(&format!("stop_recording {name}")).await;
    h.send("", StasisEvent::RecordingFinished { name: name.clone() });
    let found = h.wait_recordings(1).await;
    let meta = &found[0];
    assert_eq!(meta.linkedid, "1700000000.1");
    assert_eq!(meta.extensions, ["201"]);
    assert_eq!(meta.search_numbers, ["3331234567", "+393331234567"]);
    // Il filtro per interno trova la sala; l'interno non è fra i numeri.
    let by_extension = list_recordings(
        &h.acme,
        &RecordingQuery {
            extension: Some("201".to_string()),
            ..RecordingQuery::default()
        },
        0,
    )
    .await
    .unwrap();
    assert_eq!(by_extension.len(), 1);
    assert!(!meta.search_numbers.contains(&"201".to_string()));
}

/// File `.wav` sotto la cartella delle registrazioni del tenant.
fn tenant_wavs(h: &Harness) -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|e| e == "wav") {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(
        &h.data.path().join("asterisk-var/recordings/acme"),
        &mut found,
    );
    found
}

/// Due ingressi simultanei nella sala registrata: una sola registrazione.
#[tokio::test]
async fn simultaneous_joins_start_one_recording() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    *h.ari.add_delay.lock().unwrap() = Duration::from_millis(100);
    h.call("c1");
    h.call("c2");
    let (first, second) = tokio::join!(
        h.played("c1", "sound:conf-now-recording"),
        h.played("c2", "sound:conf-now-recording")
    );
    h.send("c1", StasisEvent::PlaybackFinished { id: first });
    h.send("c2", StasisEvent::PlaybackFinished { id: second });
    h.wait_action(&format!("add {MAIN} c1")).await;
    h.wait_action(&format!("add {MAIN} c2")).await;
    settle().await;
    assert_eq!(h.ari.count("record "), 1, "{:?}", h.ari.actions());
}

/// `RecordingFinished` della registrazione vecchia arriva dopo la
/// riapertura della sala: raccoglie il file vecchio e lascia la nuova in
/// corso.
#[tokio::test]
async fn late_finish_after_reopen_leaves_the_new_recording() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let old = h.recording_name(1).await;
    h.write_spool(&old, 1);
    h.end("c1");
    h.wait_action(&format!("stop_recording {old}")).await;
    h.call("c2");
    h.finish("c2", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c2")).await;
    let new = h.recording_name(2).await;
    h.write_spool(&new, 2);
    h.send("", StasisEvent::RecordingFinished { name: old.clone() });
    let found = h.wait_recordings(1).await;
    assert_eq!(found[0].duration_s, 1);
    assert!(!h.spool_file(&old).exists());
    // La nuova non è toccata: il file resta nello spool, e all'uscita di c2
    // la sala la ferma ancora.
    assert!(h.spool_file(&new).exists());
    h.end("c2");
    h.wait_action(&format!("stop_recording {new}")).await;
    h.send("", StasisEvent::RecordingFinished { name: new.clone() });
    let found = h.wait_recordings(2).await;
    assert_eq!(found.len(), 2);
    assert_eq!(tenant_wavs(&h).len(), 2);
}

/// `RecordingFinished` doppio e poi la guardia: un solo spostamento e un
/// solo insert.
#[tokio::test]
async fn double_finish_and_guard_store_once() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.write_spool(&name, 1);
    h.end("c1");
    h.wait_action(&format!("stop_recording {name}")).await;
    h.send("", StasisEvent::RecordingFinished { name: name.clone() });
    h.send("", StasisEvent::RecordingFinished { name: name.clone() });
    h.wait_recordings(1).await;
    tokio::time::sleep(FINISH_GUARD + Duration::from_secs(1)).await;
    assert_eq!(h.recordings().await.len(), 1);
    assert_eq!(tenant_wavs(&h).len(), 1, "{:?}", tenant_wavs(&h));
}

/// Lo spostamento fallisce (il file non c'è ancora): la registrazione
/// resta in attesa e il tentativo successivo la salva, una volta sola.
#[tokio::test]
async fn failed_move_is_retried_and_stored_once() {
    let h = harness().await;
    h.update(|room| room.record = true).await;
    h.call("c1");
    h.finish("c1", "sound:conf-now-recording").await;
    h.wait_action(&format!("add {MAIN} c1")).await;
    let name = h.recording_name(1).await;
    h.end("c1");
    h.wait_action(&format!("stop_recording {name}")).await;
    h.send("", StasisEvent::RecordingFinished { name: name.clone() });
    settle().await;
    assert!(h.recordings().await.is_empty());
    h.write_spool(&name, 2);
    tokio::time::sleep(COLLECT_RETRY).await;
    let found = h.wait_recordings(1).await;
    assert_eq!(found[0].duration_s, 2);
    assert!(!h.spool_file(&name).exists());
    // Né la guardia né un altro tentativo salvano di nuovo.
    tokio::time::sleep(FINISH_GUARD).await;
    assert_eq!(h.recordings().await.len(), 1);
    assert_eq!(tenant_wavs(&h).len(), 1, "{:?}", tenant_wavs(&h));
}
