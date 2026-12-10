//! Generazione di caselle vocali, MWI, codici di accesso e sale (Fase 2,
//! pezzo 5, Task 3): `voicemail.conf`, `mailboxes=` sugli endpoint, ramo
//! `DIALSTATUS` dopo il `Dial` dell'interno, destinazioni `voicemail`,
//! `voicemail_main` e `conference`, `*97` e `*98`, PIN cambiato dal telefono.
//! Il dialplan è provato con l'interprete di `tests/dialplan/mod.rs`.

use crate::common;
use crate::dialplan;

use dialplan::{Call, Dialplan, End, Outcome, parse_dialplan, run};
use mongodb::bson::doc;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::conference::{CONFERENCE_ROOMS_COLLECTION, ConferenceRoom, create_room};
use yggdrasil_telephony::config_gen::{
    TenantVoicemail, VOICEMAIL_CONF, VOICEMAIL_RING_S, VoicemailEntry, generate_config,
    import_voicemail_pins, render_voicemail_conf,
};
use yggdrasil_telephony::extension::{create_extension, set_voicemail_fallbacks};
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind, create_inbound_route};
use yggdrasil_telephony::trunk::create_trunk;
use yggdrasil_telephony::voicemail::{
    Greeting, Secret, VoicemailBox, get_box, set_box, set_box_pin, written_pin_hash,
    written_pin_hashes,
};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-voicemail-test",
    steps: &[],
};

const DID: &str = "0612345";

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn active_box(extension: &str, pin: &str) -> VoicemailBox {
    let mut mailbox = VoicemailBox::new(extension);
    mailbox.enabled = true;
    mailbox.pin = Secret::new(pin);
    mailbox
}

fn entry(mailbox: VoicemailBox, name: &str) -> VoicemailEntry {
    VoicemailEntry {
        mailbox,
        name: name.to_string(),
    }
}

/// Tenant `slug`: trunk `prov`, interni 100, 101 e 102; casella attiva per
/// il 100 (PIN 4711), spenta per il 101, nessuna per il 102.
async fn tenant(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
    provision_tenant(
        &mongo.ctx,
        TenantSlug::parse(slug).unwrap(),
        slug,
        &EMPTY_SET,
        &[&EMPTY_SET],
    )
    .await
    .unwrap();
    let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    for number in ["100", "101", "102"] {
        create_extension(&db, number, "Mario Rossi", slug)
            .await
            .unwrap();
    }
    set_box(&db, &active_box("100", "4711")).await.unwrap();
    let mut off = active_box("101", "1111");
    off.enabled = false;
    set_box(&db, &off).await.unwrap();
    db
}

struct Generated {
    config: tempfile::TempDir,
    _data: tempfile::TempDir,
    text: String,
    pjsip: String,
    contexts: Dialplan,
}

impl Generated {
    fn voicemail(&self) -> String {
        std::fs::read_to_string(self.config.path().join(VOICEMAIL_CONF)).unwrap()
    }
}

async fn generate(mongo: &common::TestMongo) -> Generated {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    let text = std::fs::read_to_string(config.path().join("extensions.conf")).unwrap();
    let pjsip = std::fs::read_to_string(config.path().join("pjsip.conf")).unwrap();
    Generated {
        contexts: parse_dialplan(&text),
        text,
        pjsip,
        config,
        _data: data,
    }
}

async fn regenerate(mongo: &common::TestMongo, generated: &Generated) -> String {
    generate_config(&mongo.ctx, generated.config.path(), generated._data.path())
        .await
        .unwrap();
    generated.voicemail()
}

/// Chiamata da un telefono dell'interno `caller` del tenant `acme`.
fn from_phone(caller: &str, number: &str) -> Call {
    Call {
        number: number.to_string(),
        endpoint: Some(format!("acme-{caller}")),
        ..Call::default()
    }
}

/// Chiamata dall'interno 102 verso l'interno 100, con `status` come esito
/// del `Dial` del suo telefono.
fn call_100(contexts: &Dialplan, status: &str) -> Outcome {
    let mut call = from_phone("102", "100");
    call.outcomes
        .insert("acme-100".to_string(), status.to_string());
    run(contexts, "tenant-acme-sys_internal", "100", &call)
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

#[test]
fn voicemail_conf_has_one_context_per_tenant() {
    let text = render_voicemail_conf(&[
        TenantVoicemail {
            slug: "acme".to_string(),
            boxes: vec![
                entry(active_box("100", "4711"), "Mario Rossi"),
                entry(active_box("101", "0000"), "Anna"),
            ],
        },
        TenantVoicemail {
            slug: "acme-two".to_string(),
            boxes: vec![entry(active_box("100", "9999"), "Altro")],
        },
    ]);
    let general = section(&text, "general");
    for line in [
        "pollmailboxes = yes",
        "pollfreq = 15",
        "maxlogins = 3",
        "minpassword = 4",
    ] {
        assert!(general.contains(line), "{line} in {general}");
    }
    assert!(!text.contains("externpassnotify"), "{text}");
    assert_eq!(text.matches("[tenant-acme]\n").count(), 1, "{text}");
    assert_eq!(text.matches("[tenant-acme-two]\n").count(), 1, "{text}");
    let acme = section(&text, "tenant-acme");
    assert!(
        acme.contains("100 => 4711,Mario Rossi,,,attach=no|maxmsg=100|maxsecs=180\n"),
        "{acme}"
    );
    assert!(acme.contains("101 => 0000,Anna,,,"), "{acme}");
    assert!(!acme.contains("9999"), "{acme}");
    let two = section(&text, "tenant-acme-two");
    assert!(two.contains("100 => 9999,Altro,,,"), "{two}");
}

#[test]
fn inactive_boxes_are_not_written() {
    let mut off = active_box("101", "1111");
    off.enabled = false;
    // Un PIN non valido (documento scritto a mano) non entra nel file.
    let broken = active_box("102", "12a4");
    let text = render_voicemail_conf(&[TenantVoicemail {
        slug: "acme".to_string(),
        boxes: vec![
            entry(active_box("100", "4711"), "Mario"),
            entry(off, "Spenta"),
            entry(broken, "Rotta"),
        ],
    }]);
    let acme = section(&text, "tenant-acme");
    assert!(acme.contains("100 => 4711,"), "{acme}");
    assert!(!acme.contains("101 =>"), "{acme}");
    assert!(!acme.contains("1111"), "{acme}");
    assert!(!acme.contains("102 =>"), "{acme}");
}

#[test]
fn no_mail_command_is_written() {
    let mut mailbox = active_box("100", "4711");
    mailbox.email = Some("mario@example.test".to_string());
    mailbox.attach = true;
    // Un nome con virgole, `|` o `=` cambierebbe i campi della riga.
    let text = render_voicemail_conf(&[TenantVoicemail {
        slug: "acme".to_string(),
        boxes: vec![entry(mailbox, "Rossi, Mario|x=1")],
    }]);
    assert!(!text.contains("mailcmd"), "{text}");
    assert!(!text.contains("mario@example.test"), "{text}");
    assert!(!text.contains("serveremail"), "{text}");
    assert!(
        text.contains("100 => 4711,,,,attach=no|maxmsg=100|maxsecs=180\n"),
        "{text}"
    );
}

#[tokio::test]
async fn endpoint_gets_mailboxes_only_with_an_active_box() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let endpoint = |number: &str| {
        section(&generated.pjsip, &format!("acme-{number}"))
            .split("\n\n")
            .next()
            .unwrap()
            .to_string()
    };
    assert!(
        endpoint("100").contains("mailboxes = 100@tenant-acme\n"),
        "{}",
        endpoint("100")
    );
    assert!(
        !endpoint("101").contains("mailboxes"),
        "{}",
        endpoint("101")
    );
    assert!(
        !endpoint("102").contains("mailboxes"),
        "{}",
        endpoint("102")
    );
    // Il file è scritto con permessi 0640, con la sola casella attiva.
    let path = generated.config.path().join(VOICEMAIL_CONF);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
    let text = generated.voicemail();
    assert!(text.contains("100 => 4711,Mario Rossi,,,"), "{text}");
    assert!(!text.contains("101 =>"), "{text}");
}

#[tokio::test]
async fn no_answer_busy_unavailable_branch_to_the_right_greeting() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    for (status, greeting) in [
        ("NOANSWER", "u"),
        ("BUSY", "b"),
        ("CHANUNAVAIL", "u"),
        ("CONGESTION", "u"),
    ] {
        let outcome = call_100(&generated.contexts, status);
        assert_eq!(
            outcome.voicemail,
            [format!("VoiceMail(100@tenant-acme,{greeting})")],
            "{status}"
        );
        assert_eq!(outcome.vars["CHANNEL(language)"], "it", "{status}");
    }
    // Con risposta nessuna casella.
    let outcome = call_100(&generated.contexts, "ANSWER");
    assert!(outcome.voicemail.is_empty());
    assert_eq!(outcome.end, End::Answered);
    // Senza casella attiva il `Dial` resta quello di prima.
    let mut call = from_phone("100", "101");
    call.outcomes
        .insert("acme-101".to_string(), "NOANSWER".to_string());
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "101",
        &call,
    );
    assert!(outcome.voicemail.is_empty());
    assert!(
        generated.text.contains(
            "exten => 101,1,GotoIf($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))\n"
        ),
        "{}",
        section(&generated.text, "tenant-acme-sys_internal")
    );
    // Una rotta in entrata verso l'interno passa dal suo exten.
    create_inbound_route(
        &mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap()),
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;
    let mut call = Call {
        number: DID.to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..Call::default()
    };
    call.outcomes
        .insert("acme-100".to_string(), "BUSY".to_string());
    let outcome = run(&generated.contexts, "from-trunk-acme-prov", DID, &call);
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,b)"]);
}

/// Senza tempo massimo il `Dial` squilla per sempre (in Asterisk il
/// predefinito è di 136 anni) e un telefono che non risponde non porta mai
/// alla casella: con «nessuna risposta» attiva il `Dial` dell'interno ha
/// [`VOICEMAIL_RING_S`] secondi, senza no (prova end-to-end, Task 11).
#[tokio::test]
async fn no_answer_rings_for_a_bounded_time() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let outcome = call_100(&generated.contexts, "NOANSWER");
    assert_eq!(
        outcome.dial_args,
        [format!("PJSIP/acme-100,{VOICEMAIL_RING_S}")]
    );
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,u)"]);
    // Senza casella attiva il `Dial` non ha tempo massimo.
    assert!(generated.text.contains(
        "exten => 101,1,GotoIf($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))\n"
    ));
    // Lo squillo salvato nell'interno è quello del `Dial`.
    let mut slow = fallbacks(true, true, true);
    slow.ring_seconds = 45;
    set_voicemail_fallbacks(&db, "100", &slow).await.unwrap();
    let generated = generate(&mongo).await;
    let outcome = call_100(&generated.contexts, "NOANSWER");
    assert_eq!(outcome.dial_args, ["PJSIP/acme-100,45"]);
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,u)"]);
    // Con «nessuna risposta» spenta il `Dial` resta senza tempo massimo.
    set_voicemail_fallbacks(&db, "100", &fallbacks(false, true, true))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let outcome = call_100(&generated.contexts, "BUSY");
    assert_eq!(outcome.dial_args, ["PJSIP/acme-100"]);
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,b)"]);
}

#[tokio::test]
async fn disabled_options_skip_the_box() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    set_voicemail_fallbacks(&db, "100", &fallbacks(false, true, false))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    for status in ["NOANSWER", "CHANUNAVAIL", "CONGESTION"] {
        let outcome = call_100(&generated.contexts, status);
        assert!(outcome.voicemail.is_empty(), "{status}");
        assert_eq!(outcome.end, End::Hangup, "{status}");
    }
    let outcome = call_100(&generated.contexts, "BUSY");
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,b)"]);

    set_voicemail_fallbacks(&db, "100", &fallbacks(false, false, false))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let outcome = call_100(&generated.contexts, "BUSY");
    assert!(outcome.voicemail.is_empty());
    // Con tutte le opzioni spente la casella resta (MWI, `*97`), il ramo no.
    assert!(generated.text.contains(
        "exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))\n"
    ));
    assert!(generated.pjsip.contains("mailboxes = 100@tenant-acme\n"));
}

#[tokio::test]
async fn follow_me_ends_in_the_box() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let mut follow_me = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::Extension, "102"),
        ring_s: 20,
    }]);
    follow_me.active_copy = true;
    assert!(set_follow_me(&db, "100", Some(&follow_me)).await.unwrap());
    let generated = generate(&mongo).await;
    let mut call = from_phone("101", "100");
    for endpoint in ["acme-100", "acme-102"] {
        call.outcomes
            .insert(endpoint.to_string(), "NOANSWER".to_string());
    }
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "100",
        &call,
    );
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,u)"]);
    assert!(outcome.endpoints().contains(&"acme-102"));
    // Il passo `extension` verso il 102 non finisce nella casella del 102,
    // e il 100 non passa due volte dal suo `Dial`.
    assert_eq!(outcome.voicemail.len(), 1, "{:?}", outcome.voicemail);

    // Con «nessuna risposta» spenta la catena riaggancia.
    set_voicemail_fallbacks(&db, "100", &fallbacks(false, true, true))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "100",
        &call,
    );
    assert!(outcome.voicemail.is_empty());
    assert_eq!(outcome.end, End::Hangup);
}

#[tokio::test]
async fn ring_group_does_not_fall_into_a_member_box() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let mut group = RingGroup::new(
        "vendite",
        vec![
            RingMember::Extension("100".to_string()),
            RingMember::Extension("102".to_string()),
        ],
        to(DestinationKind::Hangup, ""),
    );
    group.number = Some("600".to_string());
    create_ring_group(&db, &group).await.unwrap();
    let mut explicit = Destination::new(DestinationKind::Voicemail, "100");
    explicit.greeting = Some(Greeting::Busy);
    let mut to_box = RingGroup::new(
        "assistenza",
        vec![RingMember::Extension("102".to_string())],
        explicit,
    );
    to_box.number = Some("601".to_string());
    create_ring_group(&db, &to_box).await.unwrap();
    let generated = generate(&mongo).await;

    let mut call = from_phone("101", "600");
    for endpoint in ["acme-100", "acme-102"] {
        call.outcomes
            .insert(endpoint.to_string(), "NOANSWER".to_string());
    }
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "600",
        &call,
    );
    assert!(outcome.voicemail.is_empty(), "{:?}", outcome.voicemail);
    assert!(outcome.endpoints().contains(&"acme-100"));

    // Con un'uscita `voicemail` esplicita la chiamata va nella casella,
    // con il saluto scelto.
    call.number = "601".to_string();
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "601",
        &call,
    );
    assert_eq!(outcome.voicemail, ["VoiceMail(100@tenant-acme,b)"]);
}

#[tokio::test]
async fn star97_and_star98_only_in_internal_contexts() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::VoicemailMain, ""),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;
    for code in ["*97", "*98"] {
        let holders: Vec<&String> = generated
            .contexts
            .iter()
            .filter(|(_, extens)| extens.contains_key(code))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(holders, ["tenant-acme-sys_internal"], "{code}");
        assert!(
            !section(&generated.text, "from-trunk-acme-prov").contains(code),
            "{code}"
        );
    }
    // `*97` dal telefono dell'interno: la sua casella.
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "*97",
        &from_phone("100", "*97"),
    );
    assert_eq!(outcome.voicemail, ["VoiceMailMain(100@tenant-acme)"]);
    // Con «non chiedere il PIN dal proprio telefono» l'opzione `s`.
    let mut mailbox = active_box("100", "4711");
    mailbox.skip_pin_on_own_phone = true;
    set_box(&db, &mailbox).await.unwrap();
    let generated = generate(&mongo).await;
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "*97",
        &from_phone("100", "*97"),
    );
    assert_eq!(outcome.voicemail, ["VoiceMailMain(100@tenant-acme,s)"]);
    // Un interno senza casella attiva sente il rifiuto.
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "*97",
        &from_phone("101", "*97"),
    );
    assert!(outcome.voicemail.is_empty());
    assert_eq!(outcome.played, ["ss-noservice"]);
    // `*98` chiede numero e PIN.
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "*98",
        &from_phone("101", "*98"),
    );
    assert_eq!(outcome.voicemail, ["VoiceMailMain(@tenant-acme)"]);
    // La rotta in entrata `voicemail_main` chiede sempre numero e PIN.
    let call = Call {
        number: DID.to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..Call::default()
    };
    let outcome = run(&generated.contexts, "from-trunk-acme-prov", DID, &call);
    assert_eq!(outcome.voicemail, ["VoiceMailMain(@tenant-acme)"]);
}

#[tokio::test]
async fn trunk_cannot_reach_a_closed_room() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let mut open = ConferenceRoom::new("riunione", "800");
    open.trunk_reachable = true;
    open.user_pin = Some(Secret::new("1234"));
    create_room(&db, &open).await.unwrap();
    create_inbound_route(
        &db,
        "sala",
        "prov",
        DID,
        &to(DestinationKind::Conference, "800"),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;
    let call = Call {
        number: DID.to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..Call::default()
    };
    let outcome = run(&generated.contexts, "from-trunk-acme-prov", DID, &call);
    assert_eq!(outcome.stasis, ["yggdrasil-services,conf,acme,800"]);

    // La sala chiusa a mano nel database (la scrittura lo rifiuterebbe): la
    // rotta in entrata non la offre più, dagli interni resta raggiungibile.
    db.collection::<mongodb::bson::Document>(CONFERENCE_ROOMS_COLLECTION)
        .update_one(
            doc! { "_id": "800" },
            doc! { "$set": { "trunk_reachable": false } },
        )
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let trunk = section(&generated.text, "from-trunk-acme-prov");
    assert!(!generated.contexts["from-trunk-acme-prov"].contains_key(DID));
    assert!(!trunk.contains("conf_800"), "{trunk}");
    assert!(!trunk.contains("Stasis"), "{trunk}");
    let outcome = run(&generated.contexts, "from-trunk-acme-prov", DID, &call);
    assert!(outcome.stasis.is_empty());
    // L'exten della sala sta solo nel context interno.
    let holders: Vec<&String> = generated
        .contexts
        .iter()
        .filter(|(_, extens)| extens.contains_key("800"))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(holders, ["tenant-acme-sys_internal"]);
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "800",
        &from_phone("100", "800"),
    );
    assert_eq!(outcome.stasis, ["yggdrasil-services,conf,acme,800"]);
}

#[tokio::test]
async fn conference_passes_slug_and_id_to_stasis() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    create_room(&db, &ConferenceRoom::new("riunione", "800"))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "800",
        &from_phone("100", "800"),
    );
    assert_eq!(outcome.stasis, ["yggdrasil-services,conf,acme,800"]);
    assert_eq!(outcome.vars["CHANNEL(language)"], "it");
    assert_eq!(outcome.end, End::Answered);
    // Applicazione non connessa: un messaggio, poi chiusura.
    let mut call = from_phone("100", "800");
    call.stasis_fails = true;
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "800",
        &call,
    );
    assert_eq!(outcome.played, ["ss-noservice"]);
    assert_eq!(outcome.end, End::Hangup);
}

#[tokio::test]
async fn pin_changed_from_phone_survives_regeneration() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let path = generated.config.path().join(VOICEMAIL_CONF);
    let text = generated.voicemail();
    assert!(text.contains("100 => 4711,"), "{text}");

    // `app_voicemail` riscrive il file sul posto, con il PIN nuovo e le
    // righe `;!` in testa.
    let inode = std::fs::metadata(&path).unwrap().ino();
    let rewritten = format!(
        ";!\n;! Automatically generated configuration file\n;! Filename: voicemail.conf (/etc/voicemail.conf)\n;!\n{}",
        text.replace("100 => 4711,", "100 => 5678,")
    );
    std::fs::write(&path, rewritten).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().ino(), inode);

    let text = regenerate(&mongo, &generated).await;
    assert!(text.contains("100 => 5678,"), "{text}");
    assert!(!text.contains("4711"), "{text}");
    assert!(!text.contains(";!"), "{text}");
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "5678"
    );

    // Un PIN reimpostato dal pannello vince sul file che non è cambiato.
    set_box_pin(&db, "100", "2468").await.unwrap();
    let text = regenerate(&mongo, &generated).await;
    assert!(text.contains("100 => 2468,"), "{text}");
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "2468"
    );

    // L'osservatore importa un cambio dal telefono senza rigenerare.
    std::fs::write(&path, text.replace("100 => 2468,", "100 => 1357,")).unwrap();
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 1);
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "1357"
    );
    // Una seconda lettura dello stesso file non importa nulla.
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 0);
    // Un PIN non valido scritto nel file non entra nel database.
    std::fs::write(&path, text.replace("100 => 2468,", "100 => 12,")).unwrap();
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 0);
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "1357"
    );
    // Dal telefono un PIN di più di 10 cifre è ammesso (Ruling 7): entra nel
    // database e la generazione lo riscrive.
    std::fs::write(&path, text.replace("100 => 2468,", "100 => 123456789012,")).unwrap();
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 1);
    let text = regenerate(&mongo, &generated).await;
    assert!(text.contains("100 => 123456789012,"), "{text}");
}

/// Ruling 8: l'ultimo PIN scritto sta nel database. Un PIN reimpostato dal
/// pannello vince sul PIN vecchio rimasto nel file anche se la generazione
/// non arriva alla rinomina (o il processo riparte): l'osservatore non lo
/// annulla.
#[tokio::test]
async fn panel_reset_survives_a_generation_that_never_renames() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let path = generated.config.path().join(VOICEMAIL_CONF);
    assert!(generated.voicemail().contains("100 => 4711,"));

    // Reimpostato dal pannello; la generazione che segue non rinomina il
    // file (fallisce o il processo si ferma): nel file resta 4711.
    set_box(&db, &active_box("100", "2468")).await.unwrap();
    // L'ultimo PIN scritto è nel database del tenant, non nel processo.
    assert_eq!(
        written_pin_hashes(&db).await.unwrap().get("100"),
        Some(&written_pin_hash("100", "4711"))
    );
    // Lo stato non è nel processo: un passaggio dell'osservatore (anche in
    // un processo nuovo) trova 4711 uguale all'ultimo PIN scritto, anche
    // dopo che il file è stato toccato.
    std::fs::write(&path, generated.voicemail()).unwrap();
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 0);
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "2468"
    );
    let text = regenerate(&mongo, &generated).await;
    assert!(text.contains("100 => 2468,"), "{text}");
    assert!(!text.contains("4711"), "{text}");
}

/// Prova preliminare del backup (Fase 2, pezzo 8, §7.4 della spec): dopo un
/// ripristino il database ha il PIN del backup e il file quello di oggi,
/// magari cambiato dal telefono e non ancora importato. Con gli hash del
/// tenant ancora presenti l'import riporterebbe il PIN di oggi; svuotati
/// gli hash, l'import (osservatore e generazione) non tocca nulla e la
/// generazione scrive il PIN del backup. Senza file l'import non tocca nulla.
#[tokio::test]
async fn restore_without_written_hashes_keeps_the_database_pin() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let path = generated.config.path().join(VOICEMAIL_CONF);
    let today = generated
        .voicemail()
        .replace("100 => 4711,", "100 => 5678,");
    // PIN cambiato dal telefono dopo l'ultima generazione, non importato.
    std::fs::write(&path, &today).unwrap();
    // Il ripristino copia la casella del backup (PIN 2468).
    set_box(&db, &active_box("100", "2468")).await.unwrap();

    // Controprova: con gli hash ancora presenti l'import riporta 5678.
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 1);
    set_box(&db, &active_box("100", "2468")).await.unwrap();
    std::fs::write(&path, &today).unwrap();

    // Hash del tenant svuotati: l'import non tocca nulla.
    db.collection::<mongodb::bson::Document>("voicemail_written_pins")
        .delete_many(doc! {})
        .await
        .unwrap();
    assert!(written_pin_hashes(&db).await.unwrap().is_empty());
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 0);
    let text = regenerate(&mongo, &generated).await;
    assert!(text.contains("100 => 2468,"), "{text}");
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "2468"
    );
    // La generazione registra di nuovo l'hash del PIN scritto.
    assert_eq!(
        written_pin_hashes(&db).await.unwrap().get("100"),
        Some(&written_pin_hash("100", "2468"))
    );

    // Senza file l'import non tocca nulla.
    std::fs::remove_file(&path).unwrap();
    set_box(&db, &active_box("100", "1357")).await.unwrap();
    let imported = import_voicemail_pins(&mongo.ctx, generated.config.path())
        .await
        .unwrap();
    assert_eq!(imported, 0);
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "1357"
    );
}

/// Opzioni della casella con lo squillo predefinito.
fn fallbacks(
    on_no_answer: bool,
    on_busy: bool,
    on_unavailable: bool,
) -> yggdrasil_telephony::extension::VoicemailFallbacks {
    yggdrasil_telephony::extension::VoicemailFallbacks {
        on_no_answer,
        on_busy,
        on_unavailable,
        ..Default::default()
    }
}
