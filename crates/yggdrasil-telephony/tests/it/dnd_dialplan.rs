//! Non disturbare nel dialplan (Fase 4, pezzo 6, Task 2; spec
//! `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`,
//! §6.2-§6.4 e §7): il controllo della chiave `ygg/{slug}/dnd/{n}` e la sua
//! uscita, i codici `*76`, `*78`, `*79` e `*76{n}` con le spie, `sys_dnd`,
//! `sys_dndset`, i passi di `sys_hotdesk` e il control context `ygg-dnd`,
//! come provati su Asterisk 22.11 nel Task 1
//! (`packaging/test/sipp/spike-presence-dnd/extensions.conf`).

use crate::common;
use crate::dialplan;

use dialplan::{Call, End, parse_dialplan, run};
use mongodb::bson::{Document, doc};
use std::collections::HashSet;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::config_gen::{
    DIALER_VAR, LEG_INHERITED_VARS, c2c_ring_context, cmdas_context, cmdtr_context, dnd_context,
    dnd_set_context, filter_context, generate_config,
};
use yggdrasil_telephony::extension::{
    EXTENSIONS_COLLECTION, MobileForward, MobileMode, create_extension, set_extension_options,
};
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::parking::{ParkingLot, create_lot};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, TrunkGroup, create_inbound_route, create_outbound_route,
};
use yggdrasil_telephony::secretary_filter::{SecretaryFilter, create_filter};
use yggdrasil_telephony::trunk::create_trunk;
use yggdrasil_telephony::validation::validate_identifier;
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "dnd-dialplan-test",
    steps: &[],
};

const DID: &str = "0612345";
const CELL: &str = "0331234567";

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

async fn provision(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
    provision_tenant(
        &mongo.ctx,
        TenantSlug::parse(slug).unwrap(),
        slug,
        &EMPTY_SET,
        &[&EMPTY_SET],
    )
    .await
    .unwrap();
    mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap())
}

async fn extension_fields(db: &mongodb::Database, number: &str, fields: Document) {
    let result = db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! { "_id": number }, doc! { "$set": fields })
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1, "{number}");
}

/// Tenant `acme`:
/// - trunk `prov`, rotta `nazionali` (`_0X.`), DID [`DID`] verso il 102;
/// - 100 semplice; 101 con casella e `vm_on_no_answer`, filtro (segretaria
///   104) e follow-me (passo: il 100); 102 senza casella, con follow-me
///   (passo «interno»: il 101) e filtro (segretaria 101); 103 con follow-me
///   attivo (passo il 100, passo finale la coda 500); 104 semplice; 105 con
///   tre telefoni e il cellulare «insieme»; postazione 190;
/// - coda 500 con il 101; ring group `vendite` (600) con 101, 190 e 104;
///   lotto `auto` (700) che torna al 101.
async fn acme(mongo: &common::TestMongo) {
    let db = provision(mongo, "acme").await;
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "nazionali",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    for number in ["100", "101", "102", "103", "104", "105", "190"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    assert!(
        set_extension_options(&db, "190", None, 1, None, true)
            .await
            .unwrap()
    );
    let cell = MobileForward {
        number: CELL.to_string(),
        mode: MobileMode::Together,
    };
    assert!(
        set_extension_options(&db, "105", None, 3, Some(&cell), false)
            .await
            .unwrap()
    );
    let mut mailbox = VoicemailBox::new("101");
    mailbox.enabled = true;
    mailbox.pin = Secret::new("4711");
    set_box(&db, &mailbox).await.unwrap();
    extension_fields(&db, "101", doc! { "vm_on_no_answer": true }).await;

    let step = |kind, number: &str, ring_s| FollowMeStep {
        destination: to(kind, number),
        ring_s,
    };
    let follow_101 = FollowMe::new(vec![step(DestinationKind::Extension, "100", 10)]);
    assert!(set_follow_me(&db, "101", Some(&follow_101)).await.unwrap());
    let follow_102 = FollowMe::new(vec![step(DestinationKind::Extension, "101", 10)]);
    assert!(set_follow_me(&db, "102", Some(&follow_102)).await.unwrap());
    create_queue(
        &db,
        "500",
        "Assistenza",
        QueueStrategy::RingAll,
        vec!["101".to_string()],
    )
    .await
    .unwrap();
    let mut follow_103 = FollowMe::new(vec![
        step(DestinationKind::Extension, "100", 10),
        step(DestinationKind::Queue, "500", 10),
    ]);
    follow_103.active_copy = true;
    assert!(set_follow_me(&db, "103", Some(&follow_103)).await.unwrap());

    create_filter(&db, &SecretaryFilter::new("101", vec!["104".to_string()]))
        .await
        .unwrap();
    create_filter(&db, &SecretaryFilter::new("102", vec!["101".to_string()]))
        .await
        .unwrap();

    let mut group = RingGroup::new(
        "vendite",
        vec![
            RingMember::Extension("101".to_string()),
            RingMember::Extension("190".to_string()),
            RingMember::Extension("104".to_string()),
        ],
        to(DestinationKind::Hangup, ""),
    );
    group.number = Some("600".to_string());
    create_ring_group(&db, &group).await.unwrap();
    create_lot(
        &db,
        &ParkingLot::new("auto", "700", 701, 3, to(DestinationKind::Extension, "101")),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Extension, "102"),
    )
    .await
    .unwrap();
}

async fn generate(mongo: &common::TestMongo) -> String {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    std::fs::read_to_string(config.path().join("extensions.conf")).unwrap()
}

async fn acme_dialplan() -> String {
    let mongo = common::start().await;
    acme(&mongo).await;
    generate(&mongo).await
}

/// Le sezioni `[nome]` del dialplan, in ordine, con le loro righe.
fn sections(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push((name.to_string(), String::new()));
        } else if let Some((_, body)) = out.last_mut()
            && !line.is_empty()
        {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// Il corpo della sezione `[name]`.
fn section(text: &str, name: &str) -> String {
    sections(text)
        .into_iter()
        .find(|(found, _)| found == name)
        .map(|(_, body)| body)
        .unwrap_or_else(|| panic!("sezione {name} assente:\n{text}"))
}

/// Le righe dell'exten `exten` nel corpo di un context: dalla priorità 1
/// alla prossima `exten =>`.
fn exten_lines(body: &str, exten: &str) -> Vec<String> {
    let start = format!("exten => {exten},1,");
    let mut out = Vec::new();
    let mut inside = false;
    for line in body.lines() {
        if line.starts_with("exten => ") {
            inside = line.starts_with(&start);
        }
        if inside {
            out.push(line.to_string());
        }
    }
    assert!(!out.is_empty(), "exten {exten} assente:\n{body}");
    out
}

fn has_exten(body: &str, exten: &str) -> bool {
    body.lines()
        .any(|line| line.starts_with(&format!("exten => {exten},1,")))
}

/// Posizione della prima riga che contiene `needle`.
fn position(lines: &[String], needle: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle} assente: {lines:#?}"))
}

/// Il controllo del non disturbare dell'interno `number` di acme.
fn check(number: &str) -> String {
    format!("GotoIf($[\"${{DB(ygg/acme/dnd/{number})}}\"=\"1\"]?dnd)")
}

fn marker(number: &str) -> String {
    format!("same => n(dnd),UserEvent(YggStep,kind: dnd,extension: {number})")
}

const INTERNAL: &str = "tenant-acme-sys_internal";

/// Una chiamata dal 100 con il non disturbare attivo per `numbers`.
fn call_in_dnd(number: &str, numbers: &[&str]) -> Call {
    let mut call = Call {
        number: number.to_string(),
        endpoint: Some("acme-100".to_string()),
        ..Call::default()
    };
    for dnd in numbers {
        call.db
            .insert(format!("ygg/acme/dnd/{dnd}"), "1".to_string());
    }
    call
}

#[tokio::test]
async fn dnd_check_after_filter_before_follow_me() {
    let text = acme_dialplan().await;
    let lines = exten_lines(&section(&text, INTERNAL), "101");
    assert!(
        lines[0].starts_with("exten => 101,1,GotoIf($[(")
            && lines[0].contains(&format!("?{},s,1)", filter_context("acme", "101"))),
        "{lines:#?}"
    );
    assert_eq!(lines[1], format!("same => n,{}", check("101")));
    assert!(
        lines[2].contains("ygg/acme/followme/101")
            && lines[2].ends_with("?tenant-acme-fm_101,s,1)"),
        "{lines:#?}"
    );
    let dial = position(&lines, "Gosub(tenant-acme-sys_dial,");
    let exit = position(&lines, &marker("101"));
    assert!(dial < exit, "{lines:#?}");
    // Il `Dial` non prosegue mai nell'uscita del non disturbare.
    assert_eq!(lines[exit - 1], "same => n,Hangup(${YGG_DIALCAUSE})");

    // Dal vivo: nessun telefono, il marcatore.
    let contexts = parse_dialplan(&text);
    let outcome = run(&contexts, INTERNAL, "101", &call_in_dnd("101", &["101"]));
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert!(
        outcome
            .events
            .contains(&"YggStep,kind: dnd,extension: 101".to_string()),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn dnd_exit_voicemail() {
    let text = acme_dialplan().await;
    let lines = exten_lines(&section(&text, INTERNAL), "101");
    let exit = position(&lines, &marker("101"));
    assert_eq!(
        lines[exit + 1..],
        ["same => n,Goto(tenant-acme-vm_101,u,1)".to_string()]
    );
    let contexts = parse_dialplan(&text);
    let outcome = run(&contexts, INTERNAL, "101", &call_in_dnd("101", &["101"]));
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(outcome.voicemail.len(), 1, "{outcome:?}");
    assert!(outcome.voicemail[0].contains(",u"), "{outcome:?}");
}

#[tokio::test]
async fn dnd_exit_busy() {
    let text = acme_dialplan().await;
    let lines = exten_lines(&section(&text, INTERNAL), "102");
    let exit = position(&lines, &marker("102"));
    assert_eq!(lines[exit + 1..], ["same => n,Hangup(17)".to_string()]);
    // Anche dal trunk: la rotta in entrata passa dall'exten dell'interno.
    let inbound = section(&text, "from-trunk-acme-prov");
    assert!(
        inbound.contains("Goto(tenant-acme-sys_internal,102,1)"),
        "{inbound}"
    );
    let contexts = parse_dialplan(&text);
    let mut call = call_in_dnd(DID, &["102"]);
    call.endpoint = Some("acme-prov".to_string());
    let outcome = run(&contexts, "from-trunk-acme-prov", DID, &call);
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(outcome.end, End::Hangup);
    assert!(
        outcome
            .events
            .contains(&"YggStep,kind: dnd,extension: 102".to_string()),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn dnd_exit_follow_me_final_step() {
    let text = acme_dialplan().await;
    let lines = exten_lines(&section(&text, INTERNAL), "103");
    let exit = position(&lines, &marker("103"));
    assert_eq!(
        lines[exit + 1..],
        [
            "same => n,GotoIf($[\"${DB(ygg/acme/followme/103)}\"!=\"0\"]?dndfm)".to_string(),
            "same => n,Hangup(17)".to_string(),
            "same => n(dndfm),Goto(tenant-acme-q_500,s,1)".to_string(),
        ]
    );
    let contexts = parse_dialplan(&text);
    // Follow-me attivo: solo la coda, nessun telefono dei passi.
    let outcome = run(&contexts, INTERNAL, "103", &call_in_dnd("103", &["103"]));
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(outcome.queues.len(), 1, "{outcome:?}");
    assert!(outcome.queues[0].0.starts_with("acme-500"), "{outcome:?}");
    // Follow-me spento: occupato.
    let mut call = call_in_dnd("103", &["103"]);
    call.db
        .insert("ygg/acme/followme/103".to_string(), "0".to_string());
    let outcome = run(&contexts, INTERNAL, "103", &call);
    assert!(
        outcome.dials.is_empty() && outcome.queues.is_empty(),
        "{outcome:?}"
    );
    assert_eq!(outcome.end, End::Hangup);
}

#[tokio::test]
async fn dnd_check_before_desk_and_mobile() {
    let text = acme_dialplan().await;
    let lines = exten_lines(&section(&text, INTERNAL), "105");
    assert_eq!(lines[0], format!("exten => 105,1,{}", check("105")));
    for later in [
        "PJSIP_AOR(acme-105,contact)",
        "DB(ygg/acme/at/105)",
        "@tenant-acme-mob_105",
    ] {
        assert!(position(&lines, later) > 0, "{later}");
    }
    let contexts = parse_dialplan(&text);
    let mut call = call_in_dnd("105", &["105"]);
    call.db
        .insert("ygg/acme/at/105".to_string(), "190".to_string());
    call.db
        .insert("ygg/acme/hotdesk/190".to_string(), "105".to_string());
    let outcome = run(&contexts, INTERNAL, "105", &call);
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert!(outcome.dial_args.is_empty(), "{outcome:?}");
}

/// Le gambe con il controllo: membro di un ring group, passo «interno» del
/// follow-me di un altro interno, segretaria.
#[tokio::test]
async fn dnd_check_in_phone_steps() {
    let text = acme_dialplan().await;
    for (context, exten) in [
        ("tenant-acme-rg_vendite".to_string(), "m1"),
        ("tenant-acme-fm_102".to_string(), "x1"),
        (filter_context("acme", "102"), "m1"),
    ] {
        let lines = exten_lines(&section(&text, &context), exten);
        let guard = position(&lines, &check("101"));
        let dial = position(&lines, "Gosub(tenant-acme-sys_dial,");
        assert!(guard < dial, "{context}: {lines:#?}");
        assert!(
            guard < position(&lines, "PJSIP/acme-101"),
            "{context}: {lines:#?}"
        );
        assert_eq!(
            lines[lines.len() - 2..],
            [
                "same => n,Hangup(${YGG_DIALCAUSE})".to_string(),
                "same => n(dnd),Hangup(17)".to_string(),
            ],
            "{context}"
        );
    }
    // La postazione, membro dello stesso ring group, non ha il controllo.
    let desk = exten_lines(&section(&text, "tenant-acme-rg_vendite"), "m2");
    assert!(!desk.iter().any(|line| line.contains("/dnd/")), "{desk:#?}");

    // Dal vivo: il 101 non squilla, il 104 sì.
    let contexts = parse_dialplan(&text);
    let mut call = call_in_dnd("600", &["101"]);
    call.outcomes
        .insert("acme-190".to_string(), "NOANSWER".to_string());
    let outcome = run(&contexts, INTERNAL, "600", &call);
    let endpoints = outcome.endpoints();
    assert!(!endpoints.contains(&"acme-101"), "{outcome:?}");
    assert!(endpoints.contains(&"acme-104"), "{outcome:?}");
}

#[tokio::test]
async fn no_dnd_check_on_park_return() {
    let text = acme_dialplan().await;
    let ring = exten_lines(&section(&text, "tenant-acme-sys_svcring"), "101");
    assert!(!ring.iter().any(|line| line.contains("/dnd/")), "{ring:#?}");
}

#[tokio::test]
async fn no_dnd_check_in_own_follow_me_phones() {
    let text = acme_dialplan().await;
    for number in ["101", "102", "103"] {
        let phones = exten_lines(
            &section(&text, &format!("tenant-acme-fm_{number}")),
            "phones",
        );
        assert!(
            !phones.iter().any(|line| line.contains("/dnd/")),
            "{phones:#?}"
        );
    }
}

#[tokio::test]
async fn no_dnd_check_in_c2cring() {
    let text = acme_dialplan().await;
    let ring = section(&text, &c2c_ring_context("acme"));
    assert!(!ring.contains("/dnd/"), "{ring}");
}

/// Consultazione e trasferimento del pezzo 5 verso un interno passano dal
/// context interno: incontrano il controllo.
#[tokio::test]
async fn cmd_contexts_reach_dnd_check() {
    let text = acme_dialplan().await;
    let contexts = parse_dialplan(&text);
    for context in [cmdtr_context("acme", "100"), cmdas_context("acme", "100")] {
        let mut call = call_in_dnd("101", &["101"]);
        call.endpoint = None;
        let outcome = run(&contexts, &context, "101", &call);
        assert!(outcome.dials.is_empty(), "{context}: {outcome:?}");
        assert!(
            outcome
                .events
                .contains(&"YggStep,kind: dnd,extension: 101".to_string()),
            "{context}: {outcome:?}"
        );
    }
}

#[tokio::test]
async fn sys_agent_hint_has_dnd_state() {
    let text = acme_dialplan().await;
    let agent = section(&text, "tenant-acme-sys_agent");
    // Fix round 1: il device delle code (`INUSE`/`UNAVAILABLE`), non la
    // spia (`NOT_INUSE` da spenta, che batterebbe l'`UNAVAILABLE` di un
    // telefono non registrato).
    for number in ["101", "104"] {
        assert!(
            agent.contains(&format!(
                "exten => {number},hint,PJSIP/acme-{number}&Custom:yggat-acme-{number}&Custom:ygg-dndq-acme-{number}\n"
            )),
            "{agent}"
        );
    }
    assert!(!agent.contains("Custom:ygg-dnd-"), "{agent}");
    // La postazione non ha il non disturbare.
    assert!(
        agent.contains("exten => 190,hint,PJSIP/acme-190\n"),
        "{agent}"
    );
}

#[tokio::test]
async fn sys_agent_exten_checks_dnd() {
    let text = acme_dialplan().await;
    let lines = exten_lines(&section(&text, "tenant-acme-sys_agent"), "101");
    assert_eq!(lines[0], format!("exten => 101,1,{}", check("101")));
    assert_eq!(lines[lines.len() - 1], "same => n(dnd),Hangup(17)");
    let desk = exten_lines(&section(&text, "tenant-acme-sys_agent"), "190");
    assert!(!desk.iter().any(|line| line.contains("/dnd/")), "{desk:#?}");
}

fn caller_lines() -> [String; 2] {
    [
        "same => n,Set(YGG_EP=${CHANNEL(endpoint)})".to_string(),
        "same => n,Set(YGG_AGENT=${FILTER(0-9a-zA-Z_,${IF($[\"${YGG_CALLER}\"!=\"\"]?${YGG_CALLER}:${YGG_EP:5})})})".to_string(),
    ]
}

fn refuse_lines() -> [String; 4] {
    [
        "same => n(refuse),Answer()".to_string(),
        "same => n,Set(CHANNEL(language)=it)".to_string(),
        "same => n,Playback(ss-noservice)".to_string(),
        "same => n,Hangup(${YGG_DIALCAUSE})".to_string(),
    ]
}

#[tokio::test]
async fn dnd_codes_and_hints() {
    let text = acme_dialplan().await;
    let internal = section(&text, INTERNAL);
    let sys_dnd = dnd_context("acme");
    for (code, op) in [("*76", "toggle"), ("*78", "on"), ("*79", "off")] {
        let mut expected = vec![format!("exten => {code},1,Set(YGG_DND_OP={op})")];
        expected.extend(caller_lines());
        expected.push(format!(
            "same => n,GotoIf($[! ${{DIALPLAN_EXISTS({sys_dnd},${{YGG_AGENT}},1)}}]?refuse)"
        ));
        expected.push(format!("same => n,Goto({sys_dnd},${{YGG_AGENT}},1)"));
        expected.extend(refuse_lines());
        assert_eq!(exten_lines(&internal, code), expected, "{code}");
    }
    let mut expected = vec!["exten => *76101,1,Set(YGG_DND_OP=toggle)".to_string()];
    expected.extend(caller_lines());
    expected.push("same => n,GotoIf($[\"${YGG_AGENT}\"!=\"101\"]?refuse)".to_string());
    expected.push(format!("same => n,Goto({sys_dnd},101,1)"));
    expected.extend(refuse_lines());
    assert_eq!(exten_lines(&internal, "*76101"), expected);
    // Il tasto della postazione agisce sull'occupante, se è lui a chiamare.
    let mut expected = vec!["exten => *76190,1,Set(YGG_DND_OP=toggle)".to_string()];
    expected.extend(caller_lines());
    expected.extend([
        "same => n,Set(YGG_U=${FILTER(0-9a-zA-Z_,${DB(ygg/acme/hotdesk/190)})})".to_string(),
        "same => n,GotoIf($[\"${YGG_U}\"=\"\"]?refuse)".to_string(),
        "same => n,GotoIf($[\"${FILTER(0-9a-zA-Z_,${DB(ygg/acme/at/${YGG_U})})}\"!=\"190\"]?refuse)".to_string(),
        "same => n,GotoIf($[\"${YGG_AGENT}\"!=\"${YGG_U}\"]?refuse)".to_string(),
        format!("same => n,GotoIf($[! ${{DIALPLAN_EXISTS({sys_dnd},${{YGG_U}},1)}}]?refuse)"),
        format!("same => n,Goto({sys_dnd},${{YGG_U}},1)"),
    ]);
    expected.extend(refuse_lines());
    assert_eq!(exten_lines(&internal, "*76190"), expected);
    for number in ["100", "101", "102", "103", "104", "105", "190"] {
        assert!(
            internal.contains(&format!(
                "exten => *76{number},hint,Custom:ygg-dnd-acme-{number}\n"
            )),
            "{internal}"
        );
    }

    let set = dnd_set_context("acme");
    assert_eq!(
        exten_lines(&section(&text, &sys_dnd), "101"),
        [
            "exten => 101,1,Answer()".to_string(),
            "same => n,Set(CHANNEL(language)=it)".to_string(),
            "same => n,Set(YGG_DND=${IF($[\"${YGG_DND_OP}\"=\"on\"]?1:${IF($[\"${YGG_DND_OP}\"=\"off\"]?0:${IF($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?0:1)})})})".to_string(),
            format!("same => n,Gosub({set},101,1(${{YGG_DND}},phone,))"),
            "same => n,Playback(do-not-disturb&${IF($[${YGG_DND}=1]?activated:de-activated)})".to_string(),
            "same => n,Hangup(16)".to_string(),
        ]
    );
    // `YGG_PREV` letto prima della scrittura, `prev` nell'evento.
    assert_eq!(
        exten_lines(&section(&text, &set), "101"),
        [
            "exten => 101,1,Set(YGG_PREV=${IF($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?1:0)})".to_string(),
            "same => n,Set(DB(ygg/acme/dnd/101)=${ARG1})".to_string(),
            "same => n,Set(DEVICE_STATE(Custom:ygg-dnd-acme-101)=${IF($[${ARG1}=1]?INUSE:NOT_INUSE)})".to_string(),
            "same => n,Set(DEVICE_STATE(Custom:ygg-dndq-acme-101)=${IF($[${ARG1}=1]?INUSE:UNAVAILABLE)})".to_string(),
            "same => n,Set(YGG_AT=${FILTER(0-9a-zA-Z_,${DB(ygg/acme/at/101)})})".to_string(),
            "same => n,GotoIf($[\"${YGG_AT}\"=\"\"]?done)".to_string(),
            "same => n,GotoIf($[\"${FILTER(0-9a-zA-Z_,${DB(ygg/acme/hotdesk/${YGG_AT})})}\"!=\"101\"]?done)".to_string(),
            "same => n,Set(DEVICE_STATE(Custom:ygg-dnd-acme-${YGG_AT})=${IF($[${ARG1}=1]?INUSE:NOT_INUSE)})".to_string(),
            "same => n(done),UserEvent(YggDnd,slug: acme,extension: 101,dnd: ${ARG1},prev: ${YGG_PREV},source: ${ARG2},req: ${ARG3})".to_string(),
            "same => n,Return()".to_string(),
        ]
    );
}

/// Esegue un codice dal telefono di `endpoint` e controlla il rifiuto:
/// nessuna scrittura, il suono del rifiuto.
fn assert_refused(contexts: &dialplan::Dialplan, code: &str, call: &Call) {
    let outcome = run(contexts, INTERNAL, code, call);
    assert_eq!(outcome.played, ["ss-noservice"], "{code}: {outcome:?}");
    assert_eq!(outcome.db, call.db, "{code}: {outcome:?}");
    assert!(outcome.events.is_empty(), "{code}: {outcome:?}");
}

#[tokio::test]
async fn dnd_toggle_key_only_owner() {
    let text = acme_dialplan().await;
    let contexts = parse_dialplan(&text);
    // Il 102 compone il tasto del 101.
    let call = Call {
        number: "*76101".to_string(),
        endpoint: Some("acme-102".to_string()),
        ..Call::default()
    };
    assert_refused(&contexts, "*76101", &call);
    // Il 102 compone il tasto di una postazione occupata dal 101.
    let mut call = Call {
        number: "*76190".to_string(),
        endpoint: Some("acme-102".to_string()),
        ..Call::default()
    };
    call.db
        .insert("ygg/acme/hotdesk/190".to_string(), "101".to_string());
    call.db
        .insert("ygg/acme/at/101".to_string(), "190".to_string());
    assert_refused(&contexts, "*76190", &call);
}

/// Fix round 1 (M2): l'occupante compone `*76190` dal telefono della
/// postazione occupata: passa da `desk_190` e da `as_101` e arriva a
/// `sys_dnd` del 101 con l'operazione `toggle`. L'interprete non esegue i
/// `Gosub` verso un context calcolato o con argomenti: il `Gosub` verso
/// `as_101` diventa il suo effetto qui (`YGG_CALLER`, da `caller_profile`)
/// e la subroutine `sys_dndset` un evento che registra l'arrivo.
#[tokio::test]
async fn dnd_desk_key_from_the_occupied_desk_reaches_sys_dnd() {
    let text = acme_dialplan().await;
    let gosub = "Gosub(tenant-acme-sys_dndset,101,1(${YGG_DND},phone,))";
    assert_eq!(text.matches(gosub).count(), 1, "{text}");
    let profile = "Gosub(tenant-acme-as_${YGG_USER},s,1)";
    assert_eq!(text.matches(profile).count(), 1, "{text}");
    let text = text
        .replace(
            gosub,
            "UserEvent(SysDnd,extension: 101,op: ${YGG_DND_OP},dnd: ${YGG_DND})",
        )
        .replace(profile, "Set(YGG_CALLER=${YGG_USER})");
    let contexts = parse_dialplan(&text);
    let mut call = Call {
        number: "*76190".to_string(),
        endpoint: Some("acme-190".to_string()),
        ..Call::default()
    };
    call.db
        .insert("ygg/acme/hotdesk/190".to_string(), "101".to_string());
    call.db
        .insert("ygg/acme/at/101".to_string(), "190".to_string());
    let outcome = run(&contexts, "tenant-acme-desk_190", "*76190", &call);
    assert!(
        outcome
            .events
            .contains(&"SysDnd,extension: 101,op: toggle,dnd: 1".to_string()),
        "{outcome:?}"
    );
    assert!(
        !outcome.played.contains(&"ss-noservice".to_string()),
        "{outcome:?}"
    );
    assert_eq!(outcome.played, ["do-not-disturb&activated"], "{outcome:?}");
}

#[tokio::test]
async fn dnd_codes_reject_trunk_and_free_desk() {
    let text = acme_dialplan().await;
    let contexts = parse_dialplan(&text);
    for code in ["*76", "*78", "*79", "*76190"] {
        for endpoint in ["acme-prov", "acme-190"] {
            let call = Call {
                number: code.to_string(),
                endpoint: Some(endpoint.to_string()),
                ..Call::default()
            };
            assert_refused(&contexts, code, &call);
        }
    }
}

#[tokio::test]
async fn dnd_codes_are_service_codes() {
    let text = acme_dialplan().await;
    let internal = section(&text, INTERNAL);
    for code in ["*76", "*78", "*79", "*76101"] {
        assert!(has_exten(&internal, code), "{code}");
    }
    // Un interno non comincia mai con un codice: gli identificatori non
    // contengono `*`.
    for number in ["*76", "*78", "*79", "*76101"] {
        assert!(validate_identifier(number).is_err(), "{number}");
    }
}

#[tokio::test]
async fn hotdesk_login_logout_copy_dnd() {
    let text = acme_dialplan().await;
    let hotdesk = section(&text, "tenant-acme-sys_hotdesk");
    let login = exten_lines(&hotdesk, "login");
    let copy = position(
        &login,
        "Set(DEVICE_STATE(Custom:ygg-dnd-acme-${YGG_DESK})=${IF($[\"${DB(ygg/acme/dnd/${YGG_USER})}\"=\"1\"]?INUSE:NOT_INUSE)})",
    );
    assert!(
        position(
            &login,
            "Set(DEVICE_STATE(Custom:yggat-acme-${YGG_USER})=NOT_INUSE)"
        ) < copy
    );
    assert!(copy < position(&login, "UserEvent(YggHotDesk,action: login,"));
    // La postazione lasciata dall'utente spegne la sua spia.
    let previous = position(
        &login,
        "Set(DEVICE_STATE(Custom:ygg-dnd-acme-${YGG_PREV})=NOT_INUSE)",
    );
    assert!(
        position(&login, "DB_DELETE(ygg/acme/hotdesk/${YGG_PREV})") < previous,
        "{login:#?}"
    );
    let logout = exten_lines(&hotdesk, "logout");
    let off = position(
        &logout,
        "Set(DEVICE_STATE(Custom:ygg-dnd-acme-${YGG_DESK})=NOT_INUSE)",
    );
    assert!(position(&logout, "DB_DELETE(ygg/acme/hotdesk/${YGG_DESK})") < off);
    assert!(off < position(&logout, "?event)"), "{logout:#?}");
}

#[tokio::test]
async fn ygg_dnd_control_context() {
    let text = acme_dialplan().await;
    assert_eq!(text.matches("[ygg-dnd]\n").count(), 1);
    let control = section(&text, "ygg-dnd");
    let run_lines = exten_lines(&control, "run");
    for filtered in [
        "Set(YGG_R=${FILTER(0-9a-zA-Z,${YGG_REQ})})",
        "Set(YGG_S=${FILTER(-0-9a-z,${YGG_SLUG})})",
        "Set(YGG_X=${FILTER(0-9a-zA-Z_,${YGG_EXT})})",
        "Set(YGG_O=${FILTER(a-z,${YGG_OP})})",
        "Set(YGG_C=${FILTER(a-z,${YGG_SRC})})",
    ] {
        position(&run_lines, filtered);
    }
    // `clear` e `desk` prima del controllo d'esistenza dell'interno.
    let exists = position(
        &run_lines,
        "GotoIf($[! ${DIALPLAN_EXISTS(tenant-${YGG_S}-sys_dndset,${YGG_X},1)}]?bad)",
    );
    assert!(position(&run_lines, "?clear)") < exists);
    assert!(position(&run_lines, "?desk)") < exists);
    for line in [
        "same => n(bad),UserEvent(YggDnd,req: ${YGG_R},status: error)",
        "same => n(on),Gosub(tenant-${YGG_S}-sys_dndset,${YGG_X},1(1,${YGG_C},${YGG_R}))",
        "same => n(off),Gosub(tenant-${YGG_S}-sys_dndset,${YGG_X},1(0,${YGG_C},${YGG_R}))",
        "same => n(seed),GotoIf($[${DB_EXISTS(ygg/${YGG_S}/dnd/${YGG_X})}]?seeded)",
        "same => n,Gosub(tenant-${YGG_S}-sys_dndset,${YGG_X},1(1,sync,${YGG_R}))",
        "same => n,UserEvent(YggDnd,slug: ${YGG_S},extension: ${YGG_X},dnd: ${YGG_V},prev: ${YGG_V},source: sync,req: ${YGG_R})",
        "same => n(desk),GotoIf($[! ${DIALPLAN_EXISTS(tenant-${YGG_S}-desk_${YGG_X})}]?bad)",
        "same => n(light),Set(DEVICE_STATE(Custom:ygg-dnd-${YGG_S}-${YGG_X})=${IF($[${YGG_V}=1]?INUSE:NOT_INUSE)})",
        "same => n(clear),Set(YGG_N=${DB_DELETE(ygg/${YGG_S}/dnd/${YGG_X})})",
        "same => n,Set(DEVICE_STATE(Custom:ygg-dnd-${YGG_S}-${YGG_X})=NOT_INUSE)",
        "same => n,UserEvent(YggDndDesk,req: ${YGG_R},status: ok)",
    ] {
        position(&run_lines, line);
    }
    // Fix round 1: `clear` rimette anche il device delle code a
    // `UNAVAILABLE`, subito dopo la spia.
    let blf = position(
        &run_lines,
        "same => n,Set(DEVICE_STATE(Custom:ygg-dnd-${YGG_S}-${YGG_X})=NOT_INUSE)",
    );
    assert_eq!(
        run_lines[blf + 1],
        "same => n,Set(DEVICE_STATE(Custom:ygg-dndq-${YGG_S}-${YGG_X})=UNAVAILABLE)"
    );
    assert!(
        !control.contains("light,"),
        "nessuna operazione light: {control}"
    );
}

#[tokio::test]
async fn no_dnd_for_desks() {
    let text = acme_dialplan().await;
    let desk = exten_lines(&section(&text, INTERNAL), "190");
    assert!(!desk.iter().any(|line| line.contains("/dnd/")), "{desk:#?}");
    assert!(!has_exten(&section(&text, &dnd_context("acme")), "190"));
    assert!(!has_exten(&section(&text, &dnd_set_context("acme")), "190"));
}

/// Un tenant di sole postazioni non ha codici né context del non
/// disturbare.
#[tokio::test]
async fn no_dnd_without_extensions() {
    let mongo = common::start().await;
    let db = provision(&mongo, "beta").await;
    create_extension(&db, "190", "Postazione", "beta")
        .await
        .unwrap();
    assert!(
        set_extension_options(&db, "190", None, 1, None, true)
            .await
            .unwrap()
    );
    let text = generate(&mongo).await;
    assert!(!text.contains("tenant-beta-sys_dnd"), "{text}");
    assert!(!section(&text, "tenant-beta-sys_internal").contains("*76"));
    assert_eq!(text.matches("[ygg-dnd]\n").count(), 1);
}

// I controlli del pezzo 4 sul tenant completo.

#[tokio::test]
async fn no_bare_dial() {
    let text = acme_dialplan().await;
    for (name, body) in sections(&text) {
        if name.ends_with("-sys_dial") || name.ends_with("-sys_dleg") {
            assert_eq!(body.matches("Dial(").count(), 1, "{name}: {body}");
            continue;
        }
        assert!(!body.contains("Dial("), "Dial in {name}:\n{body}");
    }
}

#[tokio::test]
async fn hangup_keeps_dial_cause() {
    let text = acme_dialplan().await;
    let contexts = parse_dialplan(&text);
    let mut handlers = HashSet::new();
    for (index, _) in text.match_indices("hangup_handler_push)=") {
        let target = &text[index + "hangup_handler_push)=".len()..];
        let mut parts = target.splitn(3, ',');
        let context = parts.next().unwrap().to_string();
        let exten = parts.next().unwrap().to_string();
        handlers.insert((context, exten));
    }
    for (name, extens) in &contexts {
        if name.starts_with("ygg-") || name.ends_with("-sys_dleg") {
            continue;
        }
        for (exten, steps) in extens {
            for (_, app) in steps {
                if app == "Hangup()" {
                    assert!(
                        exten == "h" || handlers.contains(&(name.clone(), exten.clone())),
                        "Hangup() in {exten}@{name}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn inherited_vars_complete() {
    let text = acme_dialplan().await;
    for (index, _) in text.match_indices("Set(_") {
        let name = text[index + "Set(".len()..]
            .trim_start_matches('_')
            .split('=')
            .next()
            .unwrap();
        if name == DIALER_VAR {
            continue;
        }
        assert!(
            LEG_INHERITED_VARS.contains(&name),
            "{name} ereditata ma non importata dalla gamba"
        );
    }
}

#[tokio::test]
async fn no_g_or_f_options() {
    let text = acme_dialplan().await;
    let mut seen = 0;
    for (index, _) in text.match_indices("-sys_dial,s,1(") {
        let rest = &text[index + "-sys_dial,s,1(".len()..];
        let line = rest.lines().next().unwrap();
        // Argomenti divisi alle virgole fuori dalle parentesi.
        let mut args = vec![String::new()];
        let mut depth = 0i32;
        for c in line.chars() {
            match c {
                '(' | '{' => depth += 1,
                ')' | '}' => depth -= 1,
                _ => {}
            }
            if depth < 0 {
                break;
            }
            if c == ',' && depth == 0 {
                args.push(String::new());
            } else {
                args.last_mut().unwrap().push(c);
            }
        }
        assert_eq!(args.len(), 5, "{line}");
        let mut letters = String::new();
        let mut depth = 0i32;
        for c in args[2].chars() {
            match c {
                '(' | '{' => depth += 1,
                ')' | '}' => depth -= 1,
                '$' => {}
                _ if depth == 0 => letters.push(c),
                _ => {}
            }
        }
        assert!(
            !letters.contains('g') && !letters.contains('G') && !letters.contains('F'),
            "{line}"
        );
        seen += 1;
    }
    assert!(seen > 10, "{seen}");
}
