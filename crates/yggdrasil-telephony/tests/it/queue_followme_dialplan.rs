//! Generazione di code, operatori, follow-me, musica d'attesa e registrazione
//! dal telefono (Fase 2, pezzo 3, Task 6), provata su `queues.conf`,
//! `musiconhold-tenants.conf` e con l'interprete del dialplan
//! (`tests/dialplan/mod.rs`).

use crate::common;
use crate::dialplan;

use dialplan::{Call, Dialplan, End, Outcome, parse_dialplan, run};
use mongodb::bson::doc;
use std::collections::{HashMap, HashSet};
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::{TENANT_MOH_CONF, generate_config};
use yggdrasil_telephony::extension::{
    MobileForward, MobileMode, create_extension, set_can_record_sounds, set_extension_options,
};
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::queue::{
    MusicOnHold, Queue, QueueStrategy, create_queue, find_queue, replace_queue,
};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, TrunkGroup, create_inbound_route, create_outbound_route,
};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "queue-followme-dialplan-test",
    steps: &[],
};

const INTERNAL: &str = "tenant-acme-sys_internal";
const TRUNK_CONTEXT: &str = "from-trunk-acme-prov";
const DID: &str = "0612345";
const CALLER: &str = "3331112222";
const AGENT_100: &str = "Local/100@tenant-acme-sys_agent/n";
const MOBILE: &str = "0612300000";

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

/// Tenant `acme`: trunk `prov`, interni 100, 101 e 102, coda 600 «Vendite»
/// (fisso 102), rotte `nazionali` (`_0[1-9].`, CallerID 0699999999) e
/// `internaz` (`_00X.`, senza CallerID), classe `base` (solo `nazionali`),
/// audio `musica`, `voce` e `chiusura`.
async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    provision_tenant(
        &mongo.ctx,
        TenantSlug::parse("acme").unwrap(),
        "acme",
        &EMPTY_SET,
        &[&EMPTY_SET],
    )
    .await
    .unwrap();
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    for number in ["100", "101", "102"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    create_queue(
        &db,
        "600",
        "Vendite",
        QueueStrategy::RrMemory,
        vec!["102".to_string()],
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "nazionali",
        10,
        "_0[1-9].",
        0,
        "",
        &TrunkGroup::single("prov"),
        Some("0699999999"),
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "internaz",
        5,
        "_00X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_class_of_service(&db, "base", None, &["nazionali".to_string()])
        .await
        .unwrap();
    for name in ["musica", "voce", "chiusura"] {
        create_sound(&db, name, None, SoundOrigin::Uploaded, 1000, None)
            .await
            .unwrap();
    }
    db
}

async fn edit_queue(db: &mongodb::Database, edit: impl FnOnce(&mut Queue)) {
    let mut queue = find_queue(db, "600").await.unwrap().unwrap();
    edit(&mut queue);
    assert!(replace_queue(db, &queue).await.unwrap());
}

struct Generated {
    contexts: Dialplan,
    text: String,
    queues: String,
    moh: String,
}

async fn generate(mongo: &common::TestMongo) -> Generated {
    let config = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), std::path::Path::new("/data"))
        .await
        .unwrap();
    let read = |name: &str| std::fs::read_to_string(config.path().join(name)).unwrap();
    let text = read("extensions.conf");
    Generated {
        contexts: parse_dialplan(&text),
        queues: read("queues.conf"),
        moh: read(TENANT_MOH_CONF),
        text,
    }
}

/// La sezione `[name]` di un file di configurazione.
fn section<'t>(text: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\n");
    let start = text
        .find(&header)
        .unwrap_or_else(|| panic!("manca {header}"));
    let body = &text[start + header.len()..];
    &body[..body.find("\n[").map_or(body.len(), |end| end + 1)]
}

fn incoming() -> Call {
    Call {
        number: DID.to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([("CALLERID(num)".to_string(), CALLER.to_string())]),
        ..Call::default()
    }
}

/// Chiamata del telefono dell'interno `number` verso `dialed`.
fn from_phone(number: &str, dialed: &str) -> Call {
    Call {
        number: dialed.to_string(),
        endpoint: Some(format!("acme-{number}")),
        vars: HashMap::from([("CALLERID(num)".to_string(), number.to_string())]),
        ..Call::default()
    }
}

fn dial_code(generated: &Generated, call: &Call) -> Outcome {
    run(&generated.contexts, INTERNAL, &call.number, call)
}

fn events<'o>(outcome: &'o Outcome, needle: &str) -> Vec<&'o str> {
    outcome
        .events
        .iter()
        .filter(|event| event.contains(needle))
        .map(String::as_str)
        .collect()
}

#[tokio::test]
async fn queues_conf_has_the_queue_options_and_persistent_members() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| {
        queue.announce_position = true;
        queue.announce_holdtime = true;
        queue.dynamic_agents = vec!["100".to_string()];
        queue.max_len = Some(7);
        queue.on_no_agents = Some(to(DestinationKind::Sound, "chiusura"));
        queue.periodic_sound = Some("voce".to_string());
    })
    .await;
    let generated = generate(&mongo).await;
    assert!(
        generated
            .queues
            .starts_with("[general]\npersistentmembers = yes\n"),
        "{}",
        generated.queues
    );
    let queue = section(&generated.queues, "acme-600");
    for line in [
        "strategy = rrmemory",
        "timeout = 15",
        "retry = 5",
        "wrapuptime = 0",
        "ringinuse = no",
        "musicclass = default",
        "announce-frequency = 60",
        "announce-position = yes",
        "announce-holdtime = yes",
        "periodic-announce = /data/sounds/acme/voce",
        "periodic-announce-frequency = 60",
        "maxlen = 7",
        "joinempty = paused,unavailable,invalid",
        "leavewhenempty = paused,unavailable,invalid",
        "member => Local/102@tenant-acme-sys_agent/n,0,102,hint:102@tenant-acme-sys_agent",
    ] {
        assert!(
            queue.lines().any(|known| known == line),
            "manca {line}:\n{queue}"
        );
    }
    // L'operatore autorizzato non è un membro fisso: entra con `*45`, e la
    // rigenerazione non lo elenca anche se è entrato (Review Focus 2).
    assert!(!queue.contains("Local/100@"), "{queue}");
}

#[tokio::test]
async fn a_queue_without_no_agents_exit_keeps_waiting() {
    let mongo = common::start().await;
    tenant(&mongo).await;
    let generated = generate(&mongo).await;
    let queue = section(&generated.queues, "acme-600");
    assert!(!queue.contains("joinempty"), "{queue}");
    assert!(!queue.contains("leavewhenempty"), "{queue}");
    assert!(queue.contains("announce-frequency = 0"), "{queue}");
}

#[tokio::test]
async fn queue_music_uses_the_tenant_class_with_library_sounds() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| {
        queue.moh = MusicOnHold::Sounds {
            names: vec!["musica".to_string(), "voce".to_string()],
            random: true,
        };
    })
    .await;
    let generated = generate(&mongo).await;
    assert!(
        section(&generated.queues, "acme-600").contains("musicclass = acme-600\n"),
        "{}",
        generated.queues
    );
    assert_eq!(
        section(&generated.moh, "acme-600"),
        "mode = playlist\nsort = random\nentry = /data/sounds/acme/musica\nentry = /data/sounds/acme/voce\n\n"
    );
    edit_queue(&db, |queue| {
        queue.moh = MusicOnHold::Sounds {
            names: vec!["voce".to_string(), "musica".to_string()],
            random: false,
        };
    })
    .await;
    let generated = generate(&mongo).await;
    assert_eq!(
        section(&generated.moh, "acme-600"),
        "mode = playlist\nentry = /data/sounds/acme/voce\nentry = /data/sounds/acme/musica\n\n"
    );
}

#[tokio::test]
async fn queue_exits_go_to_their_destinations() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| {
        queue.max_wait_s = Some(30);
        queue.on_timeout = Some(to(DestinationKind::Sound, "chiusura"));
        queue.max_len = Some(3);
        queue.on_full = Some(to(DestinationKind::Extension, "101"));
        queue.on_no_agents = Some(to(DestinationKind::Sound, "voce"));
    })
    .await;
    let mut destination = to(DestinationKind::Queue, "600");
    destination.priority = Some(7);
    create_inbound_route(&db, "ufficio", "prov", DID, &destination)
        .await
        .unwrap();
    let generated = generate(&mongo).await;

    let mut call = incoming();
    let answered = run(&generated.contexts, TRUNK_CONTEXT, DID, &call);
    assert_eq!(
        answered.queues,
        [("acme-600,,,,30".to_string(), Some("7".to_string()))]
    );
    assert_eq!(
        events(&answered, "kind: queue,"),
        ["YggStep,kind: queue,queue: 600,name: Vendite"]
    );

    for (status, reason, played) in [
        ("TIMEOUT", "timeout", Some("/data/sounds/acme/chiusura")),
        ("JOINEMPTY", "no_agents", Some("/data/sounds/acme/voce")),
        ("LEAVEEMPTY", "no_agents", Some("/data/sounds/acme/voce")),
        ("JOINUNAVAIL", "no_agents", Some("/data/sounds/acme/voce")),
        ("LEAVEUNAVAIL", "no_agents", Some("/data/sounds/acme/voce")),
        ("FULL", "full", None),
    ] {
        call.queue_status = HashMap::from([("acme-600".to_string(), status.to_string())]);
        let outcome = run(&generated.contexts, TRUNK_CONTEXT, DID, &call);
        assert_eq!(
            events(&outcome, "kind: queue_exit").len(),
            1,
            "{status}: {:?}",
            outcome.events
        );
        assert!(
            events(&outcome, "kind: queue_exit")[0].contains(&format!("reason: {reason}")),
            "{status}: {:?}",
            outcome.events
        );
        match played {
            Some(file) => assert_eq!(outcome.played, [file], "{status}"),
            None => assert_eq!(outcome.endpoints(), ["acme-101"], "{status}"),
        }
    }
}

#[tokio::test]
async fn a_queue_exit_without_destination_hangs_up() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| queue.max_wait_s = Some(30)).await;
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;
    let mut call = incoming();
    call.queue_status = HashMap::from([("acme-600".to_string(), "TIMEOUT".to_string())]);
    let outcome = run(&generated.contexts, TRUNK_CONTEXT, DID, &call);
    assert_eq!(outcome.end, End::Hangup);
    assert!(outcome.dials.is_empty());
}

#[tokio::test]
async fn star45_queue_toggles_an_authorized_agent() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| queue.dynamic_agents = vec!["100".to_string()]).await;
    let generated = generate(&mongo).await;

    let mut call = from_phone("100", "*45600");
    let joined = dial_code(&generated, &call);
    assert_eq!(joined.queue_members["acme-600"], [AGENT_100]);
    assert_eq!(joined.played, ["agent-loginok"]);

    call.queue_members = joined.queue_members;
    let left = dial_code(&generated, &call);
    assert!(left.queue_members["acme-600"].is_empty());
    assert_eq!(left.played, ["agent-loggedoff"]);

    // Il membro entra con l'interfaccia dello stato del suo telefono.
    assert!(
        generated.text.contains(
            "AddQueueMember(acme-600,Local/100@tenant-acme-sys_agent/n,0,,100,hint:100@tenant-acme-sys_agent)"
        ),
        "{}",
        generated.text
    );
}

#[tokio::test]
async fn star45_refuses_an_unauthorized_extension() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| queue.dynamic_agents = vec!["100".to_string()]).await;
    let generated = generate(&mongo).await;
    let outcome = dial_code(&generated, &from_phone("101", "*45600"));
    assert!(outcome.queue_members.is_empty(), "nessun cambio");
    assert_eq!(outcome.played, ["ss-noservice"]);
    // Anche un telefono di un altro endpoint che non è un interno.
    let outcome = dial_code(&generated, &from_phone("prov", "*45600"));
    assert!(outcome.queue_members.is_empty());
    assert_eq!(outcome.played, ["ss-noservice"]);
}

#[tokio::test]
async fn star45_alone_toggles_every_authorized_queue() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| queue.dynamic_agents = vec!["100".to_string()]).await;
    let mut other = Queue::new("601", "Assistenza", QueueStrategy::RingAll, Vec::new());
    other.dynamic_agents = vec!["100".to_string()];
    yggdrasil_telephony::queue::insert_queue(&db, &other)
        .await
        .unwrap();
    let mut foreign = Queue::new("602", "Altra", QueueStrategy::RingAll, Vec::new());
    foreign.dynamic_agents = vec!["101".to_string()];
    yggdrasil_telephony::queue::insert_queue(&db, &foreign)
        .await
        .unwrap();
    let generated = generate(&mongo).await;

    // Già in una delle due: entra nell'altra, senza un secondo ingresso.
    let mut call = from_phone("100", "*45");
    call.queue_members = HashMap::from([("acme-600".to_string(), vec![AGENT_100.to_string()])]);
    let joined = dial_code(&generated, &call);
    assert_eq!(joined.queue_members["acme-600"], [AGENT_100]);
    assert_eq!(joined.queue_members["acme-601"], [AGENT_100]);
    assert!(!joined.queue_members.contains_key("acme-602"));
    assert_eq!(joined.played, ["agent-loginok"]);

    // In tutte: esce da tutte.
    call.queue_members = joined.queue_members;
    let left = dial_code(&generated, &call);
    assert!(left.queue_members["acme-600"].is_empty());
    assert!(left.queue_members["acme-601"].is_empty());
    assert_eq!(left.played, ["agent-loggedoff"]);

    // Senza code autorizzate: rifiuto.
    let outcome = dial_code(&generated, &from_phone("102", "*45"));
    assert_eq!(outcome.played, ["ss-noservice"]);
}

#[tokio::test]
async fn star46_pauses_and_resumes_every_queue() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    edit_queue(&db, |queue| queue.dynamic_agents = vec!["100".to_string()]).await;
    let mut other = Queue::new("601", "Assistenza", QueueStrategy::RingAll, Vec::new());
    other.dynamic_agents = vec!["100".to_string()];
    yggdrasil_telephony::queue::insert_queue(&db, &other)
        .await
        .unwrap();
    let generated = generate(&mongo).await;

    let mut call = from_phone("100", "*46");
    call.queue_members = HashMap::from([
        ("acme-600".to_string(), vec![AGENT_100.to_string()]),
        ("acme-601".to_string(), vec![AGENT_100.to_string()]),
    ]);
    // Una sola coda in pausa: la pausa vale per tutte.
    call.paused = HashSet::from([("acme-600".to_string(), AGENT_100.to_string())]);
    let paused = dial_code(&generated, &call);
    assert_eq!(paused.paused.len(), 2, "{:?}", paused.paused);
    assert_eq!(paused.played, ["disabled"]);

    call.paused = paused.paused;
    let resumed = dial_code(&generated, &call);
    assert!(resumed.paused.is_empty());
    assert_eq!(resumed.played, ["enabled"]);

    // Fuori da tutte le code: messaggio e nessun cambio.
    let mut out = from_phone("100", "*46");
    out.queue_members = HashMap::new();
    let outcome = dial_code(&generated, &out);
    assert!(outcome.paused.is_empty());
    assert_eq!(outcome.played, ["ss-noservice"]);
}

/// Follow-me non attivo: 15 s di squillo, poi `steps`.
async fn follow(db: &mongodb::Database, number: &str, steps: Vec<(Destination, u8)>) {
    let mut follow_me = FollowMe::new(
        steps
            .into_iter()
            .map(|(destination, ring_s)| FollowMeStep {
                destination,
                ring_s,
            })
            .collect(),
    );
    follow_me.active_copy = false;
    assert!(set_follow_me(db, number, Some(&follow_me)).await.unwrap());
}

/// Come [`follow`], con la copia «attivo» (un follow-me migrato).
async fn follow_active(db: &mongodb::Database, number: &str) {
    let mut follow_me = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::External, MOBILE),
        ring_s: 20,
    }]);
    follow_me.active_copy = true;
    assert!(set_follow_me(db, number, Some(&follow_me)).await.unwrap());
}

fn active(mut call: Call, number: &str) -> Call {
    call.db
        .insert(format!("ygg/acme/followme/{number}"), "1".to_string());
    call
}

#[tokio::test]
async fn follow_me_keeps_the_extension_ringing_during_external_steps() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow(
        &db,
        "100",
        vec![
            (to(DestinationKind::External, MOBILE), 20),
            (to(DestinationKind::Extension, "101"), 10),
        ],
    )
    .await;
    let generated = generate(&mongo).await;
    let context = "tenant-acme-fm_100";

    // Non attivo: il `Dial` di sempre.
    let idle = dial_code(&generated, &from_phone("101", "100"));
    assert_eq!(idle.endpoints(), ["acme-100"]);
    assert!(events(&idle, "kind: follow_me").is_empty());

    // Attivo: un solo `Dial` con i telefoni e i passi, per 15 + 20 + 10 s.
    let mut call = active(from_phone("101", "100"), "100");
    call.outcomes = HashMap::from([
        ("acme-100".to_string(), "NOANSWER".to_string()),
        ("acme-101".to_string(), "NOANSWER".to_string()),
        ("acme-prov".to_string(), "NOANSWER".to_string()),
    ]);
    let outcome = dial_code(&generated, &call);
    assert_eq!(
        outcome.dial_args[0],
        format!("Local/phones@{context}&Local/x1@{context}&Local/x2@{context},75")
    );
    assert_eq!(outcome.endpoints(), ["acme-100", "acme-prov", "acme-101"]);
    let block = section(&generated.text, context);
    assert!(block.contains("exten => x1,1,Wait(15)\n"), "{block}");
    assert!(block.contains("exten => x2,1,Wait(35)\n"), "{block}");
    assert!(
        block.contains(&format!(
            "Gosub(tenant-acme-sys_dial,s,1(Local/{MOBILE}@tenant-acme-ext_out,20,U(tenant-acme-fma_100^1^1),${{CONTEXT}},${{EXTEN}}))"
        )),
        "{block}"
    );
    assert!(
        block.contains("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,10,U(tenant-acme-fma_100^2^0),${CONTEXT},${EXTEN}))"),
        "{block}"
    );
    assert_eq!(events(&outcome, "result: no_answer").len(), 1);
}

#[tokio::test]
async fn follow_me_external_step_needs_the_confirmation() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow(
        &db,
        "100",
        vec![(to(DestinationKind::External, MOBILE), 20)],
    )
    .await;
    let generated = generate(&mongo).await;

    let mut call = active(from_phone("101", "100"), "100");
    call.outcomes = HashMap::from([("acme-100".to_string(), "NOANSWER".to_string())]);
    call.confirms = HashMap::from([(MOBILE.to_string(), "1".to_string())]);
    let accepted = dial_code(&generated, &call);
    assert_eq!(accepted.end, End::Answered);
    assert_eq!(accepted.played, ["followme/options"]);
    assert_eq!(events(&accepted, "result: answered,step: 1").len(), 1);

    call.confirms = HashMap::from([(MOBILE.to_string(), "2".to_string())]);
    let refused = dial_code(&generated, &call);
    assert_ne!(refused.end, End::Answered);
    assert!(events(&refused, "result: answered").is_empty());
}

#[tokio::test]
async fn follow_me_final_queue_step_stops_the_extension_ringing() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow(
        &db,
        "100",
        vec![
            (to(DestinationKind::External, MOBILE), 20),
            (to(DestinationKind::Queue, "600"), 0),
        ],
    )
    .await;
    let generated = generate(&mongo).await;
    let mut call = active(from_phone("101", "100"), "100");
    call.outcomes = HashMap::from([
        ("acme-100".to_string(), "NOANSWER".to_string()),
        ("acme-prov".to_string(), "NOANSWER".to_string()),
    ]);
    let outcome = dial_code(&generated, &call);
    // Il passo finale non è fra i canali del `Dial`, durato 15 + 20 s: i
    // telefoni hanno smesso di squillare quando la chiamata entra in coda.
    let context = "tenant-acme-fm_100";
    assert_eq!(
        outcome.dial_args[0],
        format!("Local/phones@{context}&Local/x1@{context},65")
    );
    assert_eq!(outcome.queues.len(), 1);
    assert_eq!(outcome.queues[0].0, "acme-600");
}

#[tokio::test]
async fn star21_toggles_the_astdb_key() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow(
        &db,
        "100",
        vec![(to(DestinationKind::External, MOBILE), 20)],
    )
    .await;
    let generated = generate(&mongo).await;
    let key = "ygg/acme/followme/100";

    let mut call = from_phone("100", "*21");
    let on = dial_code(&generated, &call);
    assert_eq!(on.db[key], "1");
    assert_eq!(on.played, ["activated"]);

    call.db = on.db;
    let off = dial_code(&generated, &call);
    // `0`, non cancellata: una chiave assente verrebbe riseminata dalla copia.
    assert_eq!(off.db[key], "0");
    assert_eq!(off.played, ["de-activated"]);

    // Interno senza follow-me: messaggio e nessuna chiave.
    let none = dial_code(&generated, &from_phone("101", "*21"));
    assert!(none.db.is_empty());
    assert_eq!(none.played, ["ss-noservice"]);
}

#[tokio::test]
async fn follow_me_does_not_fire_for_queues_and_ring_groups() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow(
        &db,
        "102",
        vec![(to(DestinationKind::External, MOBILE), 20)],
    )
    .await;
    let group = RingGroup::new(
        "commerciale",
        vec![RingMember::Extension("102".to_string())],
        to(DestinationKind::Hangup, ""),
    );
    create_ring_group(&db, &group).await.unwrap();
    let generated = generate(&mongo).await;

    // Il canale della coda chiama il context degli operatori.
    let call = active(from_phone("101", "102"), "102");
    let agent = run(&generated.contexts, "tenant-acme-sys_agent", "102", &call);
    assert_eq!(agent.endpoints(), ["acme-102"]);
    assert!(events(&agent, "kind: follow_me").is_empty());

    let mut group_call = active(from_phone("101", "s"), "102");
    group_call.outcomes = HashMap::from([("acme-102".to_string(), "NOANSWER".to_string())]);
    let ringing = run(
        &generated.contexts,
        "tenant-acme-rg_commerciale",
        "s",
        &group_call,
    );
    assert_eq!(ringing.endpoints(), ["acme-102"]);
    assert!(events(&ringing, "kind: follow_me").is_empty());
}

#[tokio::test]
async fn follow_me_external_uses_the_extension_routes_and_identity() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // L'interno 100 ha la classe `base` (solo `nazionali`): il passo verso
    // un numero internazionale è rifiutato. L'interno 101 è senza classe:
    // esce da tutte le rotte, anche da `internaz` senza CallerID, con il
    // suo numero (ripiego del follow-me, Ruling 7).
    set_extension_options(&db, "100", Some("base"), 1, None, false)
        .await
        .unwrap();
    follow(
        &db,
        "100",
        vec![(to(DestinationKind::External, "00412345"), 20)],
    )
    .await;
    follow(
        &db,
        "101",
        vec![(to(DestinationKind::External, "00412345"), 20)],
    )
    .await;
    let generated = generate(&mongo).await;

    let mut call = active(from_phone("102", "100"), "100");
    call.outcomes = HashMap::from([("acme-100".to_string(), "NOANSWER".to_string())]);
    let refused = dial_code(&generated, &call);
    assert_eq!(refused.endpoints(), ["acme-100"], "{:?}", refused.dials);
    assert_eq!(events(&refused, "status: refused").len(), 1);

    let mut call = active(from_phone("102", "101"), "101");
    call.vars
        .insert("CALLERID(num)".to_string(), CALLER.to_string());
    call.outcomes = HashMap::from([
        ("acme-101".to_string(), "NOANSWER".to_string()),
        ("acme-prov".to_string(), "NOANSWER".to_string()),
    ]);
    let out = dial_code(&generated, &call);
    let trunk = out
        .dials
        .iter()
        .find(|(endpoint, ..)| endpoint == "acme-prov")
        .expect("esce dal trunk");
    assert_eq!(trunk.1, "00412345");
    assert_eq!(
        trunk.2, "101",
        "mai il numero di chi chiama: {:?}",
        out.dials
    );
}

#[tokio::test]
async fn migrated_mobile_without_caller_id_keeps_ringing() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Migrazione del cellulare `After`: follow-me attivo senza conferma,
    // verso una rotta senza CallerID e un trunk senza CallerID.
    let mut follow_me = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::External, "00412345"),
        ring_s: 30,
    }]);
    follow_me.initial_ring_s = 10;
    follow_me.confirm_external = false;
    follow_me.active_copy = true;
    set_follow_me(&db, "100", Some(&follow_me)).await.unwrap();
    let generated = generate(&mongo).await;

    let mut call = active(incoming(), "100");
    call.number = "100".to_string();
    call.endpoint = None;
    call.outcomes = HashMap::from([("acme-100".to_string(), "NOANSWER".to_string())]);
    let outcome = run(&generated.contexts, INTERNAL, "100", &call);
    let trunk = outcome
        .dials
        .iter()
        .find(|(endpoint, ..)| endpoint == "acme-prov")
        .expect("il cellulare squilla");
    assert_eq!(trunk.1, "00412345");
    assert_eq!(trunk.2, "100");
    assert_eq!(outcome.end, End::Answered);
}

#[tokio::test]
async fn follow_me_external_presents_the_real_caller_on_a_consenting_trunk() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    db.collection::<mongodb::bson::Document>("trunks")
        .update_one(
            doc! { "_id": "prov" },
            doc! { "$set": { "accepts_foreign_cli": true } },
        )
        .await
        .unwrap();
    follow(
        &db,
        "100",
        vec![(to(DestinationKind::External, "00412345"), 20)],
    )
    .await;
    let generated = generate(&mongo).await;
    let mut call = active(incoming(), "100");
    call.number = "100".to_string();
    call.endpoint = None;
    call.outcomes = HashMap::from([("acme-100".to_string(), "NOANSWER".to_string())]);
    call.confirms = HashMap::from([("00412345".to_string(), "1".to_string())]);
    let outcome = run(&generated.contexts, INTERNAL, "100", &call);
    let trunk = outcome
        .dials
        .iter()
        .find(|(endpoint, ..)| endpoint == "acme-prov")
        .expect("esce dal trunk");
    assert_eq!(trunk.2, CALLER);
}

#[tokio::test]
async fn a_mobile_together_still_rings_with_an_active_follow_me() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mobile = MobileForward {
        number: "0612377777".to_string(),
        mode: MobileMode::Together,
    };
    set_extension_options(&db, "100", None, 1, Some(&mobile), false)
        .await
        .unwrap();
    follow(
        &db,
        "100",
        vec![(to(DestinationKind::Extension, "101"), 20)],
    )
    .await;
    let generated = generate(&mongo).await;
    let block = section(&generated.text, "tenant-acme-fm_100");
    assert!(
        block.contains(
            "Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100&Local/0612377777@tenant-acme-mob_100"
        ),
        "{block}"
    );
}

#[tokio::test]
async fn star77_starts_the_recording_only_for_allowed_extensions() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_sound(&db, "saluto", None, SoundOrigin::Pending, 0, Some("12"))
        .await
        .unwrap();
    set_can_record_sounds(&db, "100", true).await.unwrap();
    let generated = generate(&mongo).await;

    let allowed = dial_code(&generated, &from_phone("100", "*7712"));
    assert_eq!(allowed.stasis, ["yggdrasil-record,acme,12"]);

    let denied = dial_code(&generated, &from_phone("101", "*7712"));
    assert!(denied.stasis.is_empty());
    assert_eq!(denied.played, ["ss-noservice"]);

    // Più di quattro cifre non sono un codice.
    let long = dial_code(&generated, &from_phone("100", "*7712345"));
    assert!(long.stasis.is_empty());
    assert_eq!(long.played, ["ss-noservice"]);
}

/// Ruling R10: a chiave assente decide la copia generata, così un follow-me
/// migrato funziona anche prima della semina; uno `0` resta spento.
#[tokio::test]
async fn a_migrated_follow_me_fires_before_the_seed() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow_active(&db, "100").await;
    let generated = generate(&mongo).await;
    let key = "ygg/acme/followme/100";

    let absent = dial_code(&generated, &from_phone("101", "100"));
    assert_eq!(
        events(&absent, "kind: follow_me,extension: 100,result: enter").len(),
        1
    );

    let mut off = from_phone("101", "100");
    off.db.insert(key.to_string(), "0".to_string());
    let off = dial_code(&generated, &off);
    assert!(events(&off, "kind: follow_me").is_empty());
    assert_eq!(off.endpoints(), ["acme-100"]);
}

/// `*21` a chiave assente inverte lo stato effettivo della copia.
#[tokio::test]
async fn star21_on_a_missing_key_inverts_the_copy() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow_active(&db, "100").await;
    follow(
        &db,
        "101",
        vec![(to(DestinationKind::External, MOBILE), 20)],
    )
    .await;
    let generated = generate(&mongo).await;

    let was_on = dial_code(&generated, &from_phone("100", "*21"));
    assert_eq!(was_on.db["ygg/acme/followme/100"], "0");
    assert_eq!(was_on.played, ["de-activated"]);

    let was_off = dial_code(&generated, &from_phone("101", "*21"));
    assert_eq!(was_off.db["ygg/acme/followme/101"], "1");
    assert_eq!(was_off.played, ["activated"]);
}

/// Ruling R10: `seed` scrive `1` solo se la chiave manca.
#[tokio::test]
async fn follow_me_seed_writes_only_a_missing_key() {
    let mongo = common::start().await;
    tenant(&mongo).await;
    let generated = generate(&mongo).await;
    let key = "ygg/acme/followme/100";
    let call = |stored: Option<&str>| Call {
        number: "run".to_string(),
        vars: HashMap::from([
            ("YGG_REQ".to_string(), "r1".to_string()),
            ("YGG_OP".to_string(), "seed".to_string()),
            ("YGG_SLUG".to_string(), "acme".to_string()),
            ("YGG_EXT".to_string(), "100".to_string()),
        ]),
        db: stored
            .map(|value| HashMap::from([(key.to_string(), value.to_string())]))
            .unwrap_or_default(),
        ..Call::default()
    };
    let missing = run(&generated.contexts, "ygg-followme", "run", &call(None));
    assert_eq!(missing.db[key], "1");
    assert_eq!(events(&missing, "status: ok,active: 1").len(), 1);
    let off = run(&generated.contexts, "ygg-followme", "run", &call(Some("0")));
    assert_eq!(off.db[key], "0");
    assert_eq!(events(&off, "status: ok,active: 0").len(), 1);
}

/// I messaggi di `*77` escono nella lingua del tenant.
#[tokio::test]
async fn star77_sets_the_language_before_stasis() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_can_record_sounds(&db, "100", true).await.unwrap();
    let mut settings = yggdrasil_telephony::settings::get_settings(&db)
        .await
        .unwrap();
    settings.language = yggdrasil_telephony::settings::SystemLanguage::En;
    yggdrasil_telephony::settings::update_settings(&db, &settings)
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let allowed = dial_code(&generated, &from_phone("100", "*7712"));
    assert_eq!(allowed.stasis, ["yggdrasil-record,acme,12"]);
    assert_eq!(
        allowed.vars.get("CHANNEL(language)").map(String::as_str),
        Some("en")
    );
}

/// Un interno cancellato (exten sparito da `sys_agent`) deve poter uscire.
#[tokio::test]
async fn control_context_removes_a_member_without_exten() {
    let mongo = common::start().await;
    tenant(&mongo).await;
    let generated = generate(&mongo).await;
    let orphan = "Local/999@tenant-acme-sys_agent/n";
    let call = |op: &str| Call {
        number: "run".to_string(),
        vars: HashMap::from([
            ("YGG_REQ".to_string(), "r1".to_string()),
            ("YGG_OP".to_string(), op.to_string()),
            ("YGG_SLUG".to_string(), "acme".to_string()),
            ("YGG_QUEUE".to_string(), "600".to_string()),
            ("YGG_EXT".to_string(), "999".to_string()),
        ]),
        queue_members: HashMap::from([("acme-600".to_string(), vec![orphan.to_string()])]),
        ..Call::default()
    };
    let removed = run(&generated.contexts, "ygg-queue", "run", &call("remove"));
    assert!(removed.queue_members["acme-600"].is_empty());
    assert!(events(&removed, "status: error").is_empty());
    // `pause` resta vietata su un interno sconosciuto.
    let paused = run(&generated.contexts, "ygg-queue", "run", &call("pause"));
    assert_eq!(events(&paused, "status: error").len(), 1);
}

#[tokio::test]
async fn control_contexts_are_generated_for_ari() {
    let mongo = common::start().await;
    tenant(&mongo).await;
    let generated = generate(&mongo).await;
    for exten in ["answer", "run"] {
        assert!(generated.contexts["ygg-queue"].contains_key(exten));
        assert!(generated.contexts["ygg-followme"].contains_key(exten));
    }
    let control = section(&generated.text, "ygg-queue");
    for app in [
        "AddQueueMember(",
        "RemoveQueueMember(",
        "PauseQueueMember(",
        "UnpauseQueueMember(",
        "QUEUE_MEMBER_LIST(",
        "QUEUE_WAITING_COUNT(",
    ] {
        assert!(control.contains(app), "manca {app}:\n{control}");
    }
}

#[tokio::test]
async fn control_context_adds_a_member_only_for_a_known_extension() {
    let mongo = common::start().await;
    tenant(&mongo).await;
    let generated = generate(&mongo).await;
    let call = |extension: &str| Call {
        number: "run".to_string(),
        vars: HashMap::from([
            ("YGG_REQ".to_string(), "r1".to_string()),
            ("YGG_OP".to_string(), "add".to_string()),
            ("YGG_SLUG".to_string(), "acme".to_string()),
            ("YGG_QUEUE".to_string(), "600".to_string()),
            ("YGG_EXT".to_string(), extension.to_string()),
        ]),
        ..Call::default()
    };
    let known = run(&generated.contexts, "ygg-queue", "run", &call("100"));
    assert_eq!(known.queue_members["acme-600"], [AGENT_100]);
    let unknown = run(&generated.contexts, "ygg-queue", "run", &call("999"));
    assert!(unknown.queue_members.is_empty());
    assert_eq!(events(&unknown, "status: error").len(), 1);
}

/// Tenant con la postazione 200 e l'operatore 100 autorizzato sulla coda 600.
async fn tenant_with_desk(mongo: &common::TestMongo) -> mongodb::Database {
    let db = tenant(mongo).await;
    create_extension(&db, "200", "Postazione", "acme")
        .await
        .unwrap();
    set_extension_options(&db, "200", None, 1, None, true)
        .await
        .unwrap();
    edit_queue(&db, |queue| {
        queue.dynamic_agents = vec!["100".to_string()];
        queue.on_no_agents = Some(to(DestinationKind::Sound, "chiusura"));
    })
    .await;
    db
}

fn occupied(mut call: Call) -> Call {
    call.db
        .insert("ygg/acme/at/100".to_string(), "200".to_string());
    call.db
        .insert("ygg/acme/hotdesk/200".to_string(), "100".to_string());
    call
}

/// `state_interface` non cambia con la postazione: è l'hint dell'operatore,
/// che unisce il suo endpoint e il device della postazione che occupa.
#[tokio::test]
async fn desk_agents_use_a_stable_hint_as_state_interface() {
    let mongo = common::start().await;
    let db = tenant_with_desk(&mongo).await;
    edit_queue(&db, |queue| queue.members = vec!["102".to_string()]).await;
    let generated = generate(&mongo).await;
    assert!(
        generated.queues.contains(
            "member => Local/102@tenant-acme-sys_agent/n,0,102,hint:102@tenant-acme-sys_agent\n"
        ),
        "{}",
        generated.queues
    );
    let agents = section(&generated.text, "tenant-acme-sys_agent");
    assert!(
        agents.contains(
            "exten => 100,hint,PJSIP/acme-100&Custom:yggat-acme-100&Custom:ygg-dndq-acme-100\n"
        ),
        "{agents}"
    );
    // La postazione non occupa nessuno: il suo hint è solo il suo endpoint.
    assert!(
        agents.contains("exten => 200,hint,PJSIP/acme-200\n"),
        "{agents}"
    );
}

/// Prima di entrare in coda il device segue la postazione: raggiungibile se
/// la postazione confermata lo è, così `joinempty` non fa uscire la chiamata.
#[tokio::test]
async fn queue_entry_syncs_the_desk_reachability() {
    let mongo = common::start().await;
    let db = tenant_with_desk(&mongo).await;
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;
    let device = "Custom:yggat-acme-100";

    let mut call = occupied(incoming());
    call.device_states = HashMap::from([
        ("PJSIP/acme-100".to_string(), "UNAVAILABLE".to_string()),
        ("PJSIP/acme-200".to_string(), "NOT_INUSE".to_string()),
    ]);
    let free = run(&generated.contexts, TRUNK_CONTEXT, DID, &call);
    assert_eq!(free.device_states[device], "NOT_INUSE");

    // Anche al telefono dalla postazione resta raggiungibile: l'occupato lo
    // decide `sys_agent`, e la chiamata attende invece di uscire.
    call.device_states
        .insert("PJSIP/acme-200".to_string(), "INUSE".to_string());
    let busy = run(&generated.contexts, TRUNK_CONTEXT, DID, &call);
    assert_eq!(busy.device_states[device], "NOT_INUSE");

    call.device_states
        .insert("PJSIP/acme-200".to_string(), "UNAVAILABLE".to_string());
    let off = run(&generated.contexts, TRUNK_CONTEXT, DID, &call);
    assert_eq!(off.device_states[device], "UNAVAILABLE");

    // Un valore rimasto in AstDB che la postazione non conferma non conta.
    let mut stale = occupied(incoming());
    stale
        .db
        .insert("ygg/acme/hotdesk/200".to_string(), "101".to_string());
    let outcome = run(&generated.contexts, TRUNK_CONTEXT, DID, &stale);
    assert_eq!(outcome.device_states[device], "UNAVAILABLE");
}

#[tokio::test]
async fn an_agent_busy_on_the_desk_is_not_rung() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo).await;
    let generated = generate(&mongo).await;
    let context = "tenant-acme-sys_agent";

    let mut call = occupied(Call {
        number: "100".to_string(),
        ..Call::default()
    });
    let free = run(&generated.contexts, context, "100", &call);
    assert_eq!(free.dial_args, ["PJSIP/acme-100&PJSIP/acme-200"]);

    for state in ["INUSE", "BUSY", "ONHOLD", "RINGINUSE"] {
        call.device_states = HashMap::from([("PJSIP/acme-200".to_string(), state.to_string())]);
        let busy = run(&generated.contexts, context, "100", &call);
        assert_eq!(busy.end, End::Busy, "{state}");
        assert!(busy.dials.is_empty(), "{state}");
    }
}

#[tokio::test]
async fn desk_login_and_logout_update_the_agent_device() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo).await;
    let generated = generate(&mongo).await;
    let hotdesk = section(&generated.text, "tenant-acme-sys_hotdesk");
    assert!(
        hotdesk.contains("Set(DEVICE_STATE(Custom:yggat-acme-${YGG_USER})=NOT_INUSE)"),
        "{hotdesk}"
    );
    assert!(
        hotdesk.contains("Set(DEVICE_STATE(Custom:yggat-acme-${YGG_OLD})=UNAVAILABLE)"),
        "{hotdesk}"
    );
    let astdb = section(&generated.text, "ygg-astdb");
    assert!(astdb.contains("=NOT_INUSE)"), "{astdb}");
    assert!(astdb.contains("=UNAVAILABLE)"), "{astdb}");
}

/// Il `Dial` del follow-me lascia il tempo della conferma: i telefoni si
/// fermano allo scadere, la gamba esterna che ha risposto no.
#[tokio::test]
async fn follow_me_leaves_time_for_the_confirmation() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    follow(
        &db,
        "100",
        vec![(to(DestinationKind::External, MOBILE), 20)],
    )
    .await;
    let generated = generate(&mongo).await;
    let block = section(&generated.text, "tenant-acme-fm_100");
    assert!(
        block.contains("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,35,U(tenant-acme-fma_100^0^0),${CONTEXT},${EXTEN}))"),
        "{block}"
    );
    assert!(
        block.contains("Gosub(tenant-acme-sys_dial,s,1(Local/phones@tenant-acme-fm_100&Local/x1@tenant-acme-fm_100,65,,${CONTEXT},${EXTEN}))"),
        "{block}"
    );

    // Senza conferma nessun margine.
    let mut plain = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::External, MOBILE),
        ring_s: 20,
    }]);
    plain.confirm_external = false;
    set_follow_me(&db, "100", Some(&plain)).await.unwrap();
    let generated = generate(&mongo).await;
    let block = section(&generated.text, "tenant-acme-fm_100");
    assert!(
        block.contains("Gosub(tenant-acme-sys_dial,s,1(Local/phones@tenant-acme-fm_100&Local/x1@tenant-acme-fm_100,35,,${CONTEXT},${EXTEN}))"),
        "{block}"
    );
}

/// La pausa di un membro fisso non sopravvive da sola al riavvio di
/// Asterisk (provato su 22.11): sta in AstDB e torna prima della chiamata.
#[tokio::test]
async fn a_fixed_member_pause_survives_a_restart() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;
    let agent = "Local/102@tenant-acme-sys_agent/n";
    let key = "ygg/acme/qpause/600/102";
    let members = HashMap::from([("acme-600".to_string(), vec![agent.to_string()])]);

    let mut call = from_phone("102", "*46");
    call.queue_members = members.clone();
    let paused = dial_code(&generated, &call);
    assert_eq!(paused.db[key], "1");
    assert_eq!(paused.played, ["disabled"]);

    // Dopo il riavvio la coda non ha la pausa, AstDB sì.
    let mut entering = incoming();
    entering.queue_members = members.clone();
    entering.db = paused.db.clone();
    let restored = run(&generated.contexts, TRUNK_CONTEXT, DID, &entering);
    assert!(
        restored
            .paused
            .contains(&("acme-600".to_string(), agent.to_string())),
        "{:?}",
        restored.paused
    );

    // `*46` dopo il riavvio vede la pausa e riprende.
    call.db = paused.db;
    let resumed = dial_code(&generated, &call);
    assert_eq!(resumed.played, ["enabled"]);
    assert!(resumed.paused.is_empty());
    assert_eq!(resumed.db[key], "0");
}
