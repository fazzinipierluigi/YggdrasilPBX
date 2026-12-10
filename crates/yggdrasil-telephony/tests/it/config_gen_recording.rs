//! Generazione delle registrazioni (Fase 2, pezzo 6, Task 3): regole su
//! rotte, code e interni (`MixMonitor` con `b`), avviso, tasto in chiamata
//! (`automixmon` con `X`/`x`), hangup handler con il passo `recording` e
//! `features.conf`. Le righe sono quelle provate nel Task 1
//! (`docs/progress/tasks/2026-11-30-prova-registrazioni.md`).

use crate::common;

use mongodb::bson::{Document, doc};
use std::os::unix::fs::PermissionsExt;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::conference::{ConferenceRoom, create_room};
use yggdrasil_telephony::config_gen::{generate_config, render_features_conf};
use yggdrasil_telephony::extension::{EXTENSIONS_COLLECTION, create_extension};
use yggdrasil_telephony::queue::{QUEUES_COLLECTION, QueueStrategy, create_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, INBOUND_ROUTES_COLLECTION, OUTBOUND_ROUTES_COLLECTION,
    TrunkGroup, create_inbound_route, create_outbound_route,
};
use yggdrasil_telephony::settings::{get_settings, update_settings};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-recording-test",
    steps: &[],
};

const RECSTART: &str = "tenant-acme-sys_recstart";
const RECCALLEE: &str = "tenant-acme-sys_reccallee";
const RECHH: &str = "tenant-acme-sys_rechh";
const ODSETUP: &str = "tenant-acme-sys_odsetup";
const ODCALLEE: &str = "tenant-acme-sys_odcallee";
const ODHH: &str = "tenant-acme-sys_odhh";

/// Tenant `slug`: trunk `prov`, interni 100, 101 e 102, coda 600, rotta in
/// entrata `ingresso` (DID 0612345 verso l'interno 100), rotta in uscita
/// `uscita` (`_0X.`) e l'audio `avviso`. Nessuna registrazione.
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
    create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    create_inbound_route(
        &db,
        "ingresso",
        "prov",
        "0612345",
        &Destination::new(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "uscita",
        1,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_sound(&db, "avviso", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    db
}

/// `$set` di `fields` sul documento `filter` della collezione `collection`.
async fn set(db: &mongodb::Database, collection: &str, filter: Document, fields: Document) {
    let result = db
        .collection::<Document>(collection)
        .update_one(filter, doc! { "$set": fields })
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1, "{collection}");
}

/// Regola «Registra» accesa, con l'avviso e l'audio dati.
fn record(announce: bool, sound: Option<&str>) -> Document {
    doc! { "enabled": true, "announce": announce, "announce_sound": sound }
}

async fn record_inbound(db: &mongodb::Database, announce: bool, sound: Option<&str>) {
    set(
        db,
        INBOUND_ROUTES_COLLECTION,
        doc! { "_id": "ingresso" },
        doc! { "record": record(announce, sound) },
    )
    .await;
}

async fn extension_fields(db: &mongodb::Database, number: &str, fields: Document) {
    set(db, EXTENSIONS_COLLECTION, doc! { "_id": number }, fields).await;
}

struct Generated {
    _config: tempfile::TempDir,
    data: tempfile::TempDir,
    text: String,
    pjsip: String,
}

impl Generated {
    /// Percorso assoluto (senza estensione) dell'audio `name` di `acme`.
    fn sound(&self, name: &str) -> String {
        self.data
            .path()
            .join("sounds")
            .join("acme")
            .join(name)
            .display()
            .to_string()
    }

    /// Cartella delle registrazioni di `acme`.
    fn recordings(&self) -> std::path::PathBuf {
        self.data
            .path()
            .join("asterisk-var")
            .join("recordings")
            .join("acme")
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
        _config: config,
        data,
        text,
        pjsip,
    }
}

/// La sezione `[name]` di un file di configurazione.
fn section<'t>(text: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\n");
    let start = text
        .find(&header)
        .unwrap_or_else(|| panic!("manca {header} in {text}"));
    let body = &text[start + header.len()..];
    &body[..body.find("\n[").map_or(body.len(), |end| end + 1)]
}

/// Le righe di `exten => {number}` (con le `same`) in `context`.
fn exten(context: &str, number: &str) -> String {
    let head = format!("exten => {number},1,");
    let mut lines = Vec::new();
    let mut inside = false;
    for line in context.lines() {
        if line.starts_with("exten => ") {
            inside = line.starts_with(&head);
        }
        if inside {
            lines.push(line);
        }
    }
    assert!(!lines.is_empty(), "manca {head} in {context}");
    lines.join("\n")
}

/// Posizione di `needle` in `text`, che deve contenerlo.
fn at(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("manca {needle} in {text}"))
}

/// Endpoint `{slug}-{number}` di `pjsip.conf`.
fn endpoint<'t>(pjsip: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\ntype = endpoint\n");
    let start = at(pjsip, &header);
    let body = &pjsip[start + header.len()..];
    &body[..body.find("\n[").unwrap_or(body.len())]
}

fn mixmonitor(recordings: &std::path::Path) -> String {
    format!(
        "MixMonitor({}/${{STRFTIME(${{YGG_REC_START}},UTC,%Y/%m/%d)}}/${{CHANNEL(linkedid)}}-${{YGG_REC_START}}-r.wav,bi(YGG_REC_ID))",
        recordings.display()
    )
}

#[tokio::test]
async fn inbound_route_with_record_starts_mixmonitor() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    record_inbound(&db, true, None).await;
    let generated = generate(&mongo).await;

    let route = exten(section(&generated.text, "from-trunk-acme-prov"), "0612345");
    let gosub = at(
        &route,
        &format!("Gosub({RECSTART},s,1(inbound_route,ingresso,p,beep))"),
    );
    assert!(gosub > at(&route, "kind: inbound_route,route: ingresso"));
    assert!(
        gosub
            < at(
                &route,
                "Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"
            ),
        "{route}"
    );

    let start = section(&generated.text, RECSTART);
    let stop = at(start, "StopMixMonitor()");
    let flag = at(start, "Set(__YGG_REC=1)");
    let deny = at(start, "Set(__DYNAMIC_FEATURES=ygg_recdeny)");
    let playback = at(start, "Playback(${ARG4})");
    let mix = at(start, &mixmonitor(&generated.recordings()));
    assert!(at(start, "Answer()") < playback, "{start}");
    assert!(
        flag < stop && deny < stop && stop < playback && playback < mix,
        "{start}"
    );
    assert!(
        start.contains("Set(YGG_REC_FILE=${MIXMONITOR_FILENAME})"),
        "{start}"
    );

    // La cartella delle registrazioni del tenant: solo il proprietario.
    let meta = std::fs::metadata(generated.recordings()).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
}

#[tokio::test]
async fn queue_with_record_starts_mixmonitor() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    set(
        &db,
        QUEUES_COLLECTION,
        doc! { "_id": "600" },
        doc! { "record": record(true, Some("avviso")) },
    )
    .await;
    let generated = generate(&mongo).await;

    let queue = section(&generated.text, "tenant-acme-q_600");
    let gosub = at(
        queue,
        &format!(
            "Gosub({RECSTART},s,1(queue,600,p,{}))",
            generated.sound("avviso")
        ),
    );
    assert!(gosub > at(queue, "kind: queue,queue: 600"), "{queue}");
    assert!(gosub < at(queue, "Queue(acme-600"), "{queue}");
    assert!(
        section(&generated.text, RECSTART).contains(&mixmonitor(&generated.recordings())),
        "{}",
        generated.text
    );
}

#[tokio::test]
async fn outbound_route_announces_to_callee_with_dial_a() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    set(
        &db,
        OUTBOUND_ROUTES_COLLECTION,
        doc! { "_id": "uscita" },
        doc! { "record": record(true, None) },
    )
    .await;
    let mut settings = get_settings(&db).await.unwrap();
    settings.recording_announce_sound = Some("avviso".to_string());
    update_settings(&db, &settings).await.unwrap();
    let generated = generate(&mongo).await;

    let route = section(&generated.text, "tenant-acme-out_1");
    let gosub = at(
        route,
        &format!(
            "Gosub({RECSTART},s,1(outbound_route,uscita,c,{}))",
            generated.sound("avviso")
        ),
    );
    let dial = at(route, "@acme-prov,,${YGG_REC_DIAL},${CONTEXT},${EXTEN}))");
    assert!(gosub < dial, "{route}");

    // Il chiamato sente l'avviso (separatore `:`), il chiamante il bip; la
    // registrazione sta sul canale del chiamato (`U()`).
    let start = section(&generated.text, RECSTART);
    assert!(
        start.contains("Set(YGG_REC_DIAL=A(${ARG4}:beep))"),
        "{start}"
    );
    assert!(
        start.contains(&format!(
            "Set(YGG_REC_DIAL=${{YGG_REC_DIAL}}U({RECCALLEE}^${{ARG1}}^${{ARG2}}))"
        )),
        "{start}"
    );
    assert!(!start.contains("A(${ARG4}^"), "{start}");
    let callee = section(&generated.text, RECCALLEE);
    assert!(
        callee.contains(&mixmonitor(&generated.recordings())),
        "{callee}"
    );
    assert!(
        callee.contains(&format!(
            "Set(CHANNEL(hangup_handler_push)={RECHH},s,1(${{ARG1}},${{ARG2}}))"
        )),
        "{callee}"
    );
}

#[tokio::test]
async fn extension_modes_cover_inbound_outbound_all() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    extension_fields(&db, "100", doc! { "record_mode": "inbound" }).await;
    extension_fields(&db, "101", doc! { "record_mode": "outbound" }).await;
    extension_fields(&db, "102", doc! { "record_mode": "all" }).await;
    let generated = generate(&mongo).await;
    let internal = section(&generated.text, "tenant-acme-sys_internal");

    // In entrata: la regola dell'interno chiamato, con l'avviso suonato a
    // chi chiama da un trunk e dato al chiamato (`A()`) fra interni.
    let own = |number: &str| {
        format!(
            "Gosub({RECSTART},s,1(extension,{number},${{IF($[\"${{YGG_REC_TRUNK}}\"=\"1\"]?p:a)}},beep))"
        )
    };
    let caller = format!(
        "GosubIf($[\"${{YGG_REC_OUT}}\"!=\"\"]?{RECSTART},s,1(extension,${{YGG_REC_OUT}},a,beep))"
    );
    for number in ["100", "101", "102"] {
        let steps = exten(internal, number);
        let has_own = steps.contains(&own(number));
        assert_eq!(has_own, number != "101", "{steps}");
        // In uscita: la regola di chi chiama, letta dal suo endpoint.
        assert!(steps.contains(&caller), "{steps}");
        assert!(
            steps.contains(&format!("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-{number},,${{YGG_REC_DIAL}},${{CONTEXT}},${{EXTEN}}))")),
            "{steps}"
        );
    }
    assert!(!endpoint(&generated.pjsip, "acme-100").contains("YGG_REC_OUT"));
    assert!(endpoint(&generated.pjsip, "acme-101").contains("set_var = YGG_REC_OUT=101\n"));
    assert!(endpoint(&generated.pjsip, "acme-102").contains("set_var = YGG_REC_OUT=102\n"));

    // Verso l'esterno la regola dell'interno registra il chiamato.
    let route = section(&generated.text, "tenant-acme-out_1");
    assert!(
        route.contains(&format!(
            "GosubIf($[\"${{YGG_REC_OUT}}\"!=\"\"]?{RECSTART},s,1(extension,${{YGG_REC_OUT}},c,beep))"
        )),
        "{route}"
    );
    assert!(
        route.contains(",,${YGG_REC_DIAL},${CONTEXT},${EXTEN}))"),
        "{route}"
    );

    // Dal trunk: la chiamata passa dall'exten dell'interno, segnata come
    // esterna.
    let inbound = exten(section(&generated.text, "from-trunk-acme-prov"), "0612345");
    assert!(inbound.contains("Set(__YGG_REC_TRUNK=1)"), "{inbound}");
    assert!(
        inbound.contains("Goto(tenant-acme-sys_internal,100,1)"),
        "{inbound}"
    );
}

#[tokio::test]
async fn second_rule_does_not_start_a_second_recording() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    record_inbound(&db, true, None).await;
    extension_fields(&db, "100", doc! { "record_mode": "inbound" }).await;
    let generated = generate(&mongo).await;

    // Due regole sulla stessa chiamata: rotta in entrata e interno.
    let route = exten(section(&generated.text, "from-trunk-acme-prov"), "0612345");
    assert!(
        route.contains("1(inbound_route,ingresso,p,beep))"),
        "{route}"
    );
    let internal = section(&generated.text, "tenant-acme-sys_internal");
    assert!(exten(internal, "100").contains("1(extension,100,"));

    // La seconda trova `YGG_REC` (ereditata) e non fa nulla.
    let start = section(&generated.text, RECSTART);
    assert!(
        start.starts_with("exten => s,1,GotoIf($[\"${YGG_REC}\"=\"1\"]?done)\n"),
        "{start}"
    );
    assert_eq!(start.matches(",MixMonitor(").count(), 1, "{start}");
    assert!(at(start, "Set(__YGG_REC=1)") < at(start, "MixMonitor("));
    assert!(start.contains("same => n(done),Return()"), "{start}");
}

#[tokio::test]
async fn announce_off_skips_the_audio() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    record_inbound(&db, false, Some("avviso")).await;
    let generated = generate(&mongo).await;

    let route = exten(section(&generated.text, "from-trunk-acme-prov"), "0612345");
    assert!(
        route.contains(&format!("Gosub({RECSTART},s,1(inbound_route,ingresso,p,))")),
        "{route}"
    );
    assert!(!route.contains("Playback"), "{route}");
    let start = section(&generated.text, RECSTART);
    assert!(
        at(start, "GotoIf($[\"${ARG4}\"=\"\"]?start)") < at(start, "Playback(${ARG4})"),
        "{start}"
    );
    assert!(start.contains("same => n(start),Set(YGG_REC_START=${EPOCH})"));
}

#[tokio::test]
async fn missing_announce_sound_plays_a_beep() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    // Audio della regola inesistente: il bip.
    record_inbound(&db, true, Some("manca")).await;
    // Nessun audio della regola e del tenant: il bip.
    set(
        &db,
        QUEUES_COLLECTION,
        doc! { "_id": "600" },
        doc! { "record": record(true, None) },
    )
    .await;
    let generated = generate(&mongo).await;

    let route = exten(section(&generated.text, "from-trunk-acme-prov"), "0612345");
    assert!(
        route.contains("1(inbound_route,ingresso,p,beep))"),
        "{route}"
    );
    let queue = section(&generated.text, "tenant-acme-q_600");
    assert!(queue.contains("1(queue,600,p,beep))"), "{queue}");
}

#[tokio::test]
async fn on_demand_adds_x_only_for_authorised_extensions() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    extension_fields(&db, "100", doc! { "record_on_demand": true }).await;
    let generated = generate(&mongo).await;
    let internal = section(&generated.text, "tenant-acme-sys_internal");

    // Il chiamato autorizzato prende `x`, chi chiama `X` se autorizzato
    // (letto dal suo endpoint).
    let to_100 = exten(internal, "100");
    assert!(
        to_100.contains(&format!("Gosub({ODSETUP},s,1(100))")),
        "{to_100}"
    );
    assert!(
        to_100.contains("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,${YGG_REC_DIAL}${YGG_OD_DIAL},${CONTEXT},${EXTEN}))"),
        "{to_100}"
    );
    let to_101 = exten(internal, "101");
    assert!(
        to_101.contains(&format!("Gosub({ODSETUP},s,1)")),
        "{to_101}"
    );
    assert!(endpoint(&generated.pjsip, "acme-100").contains("set_var = YGG_OD=100\n"));
    assert!(!endpoint(&generated.pjsip, "acme-101").contains("YGG_OD"));
    // Verso l'esterno e in coda solo `X`, di chi chiama.
    let route = section(&generated.text, "tenant-acme-out_1");
    assert!(route.contains(&format!("Gosub({ODSETUP},s,1)")), "{route}");
    assert!(
        route.contains(",,${YGG_REC_DIAL}${YGG_OD_DIAL},${CONTEXT},${EXTEN}))"),
        "{route}"
    );
    let queue = section(&generated.text, "tenant-acme-q_600");
    assert!(queue.contains(&format!("Gosub({ODSETUP},s,1)")), "{queue}");
    assert!(queue.contains("Queue(acme-600,${YGG_OD_DIAL})"), "{queue}");

    // Mai `X` o `x` con una regola attiva; `*1` d'errore lo dà la regola.
    let setup = section(&generated.text, ODSETUP);
    let rule = at(setup, "GotoIf($[\"${YGG_REC}\"=\"1\"]?done)");
    assert!(rule < at(setup, "Set(YGG_OD_DIAL=X)"), "{setup}");
    assert!(
        at(setup, "GotoIf($[\"${YGG_OD}\"=\"\"]?callee)") < at(setup, "Set(YGG_OD_DIAL=X)"),
        "{setup}"
    );
    assert!(
        setup.contains(&format!(
            "same => n(callee),GotoIf($[\"${{ARG1}}\"=\"\"]?done)\nsame => n,Set(YGG_OD_DIAL=${{YGG_OD_DIAL}}xU({ODCALLEE}^${{ARG1}}))"
        )),
        "{setup}"
    );
    for line in [
        "Set(__TOUCH_MIXMONITOR_PREFIX=${CHANNEL(linkedid)})",
        "Set(__TOUCH_MIXMONITOR=od)",
        "Set(__TOUCH_MIXMONITOR_FORMAT=wav)",
        "Set(__TOUCH_MIXMONITOR_MESSAGE_START=beep)",
        "Set(__TOUCH_MIXMONITOR_MESSAGE_STOP=beep)",
    ] {
        assert!(setup.contains(line), "{line} in {setup}");
    }
    assert!(!generated.text.contains("Xx"), "{}", generated.text);
}

#[test]
fn features_conf_maps_star1_to_automixmon() {
    let text = render_features_conf();
    assert!(section(&text, "general").contains("recordingfailsound = beeperr\n"));
    assert!(section(&text, "featuremap").contains("automixmon => *1\n"));
    assert!(
        section(&text, "applicationmap").contains("ygg_recdeny => *1,self,Playback,beeperr\n"),
        "{text}"
    );
}

#[tokio::test]
async fn hangup_handler_emits_recording_step() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    record_inbound(&db, true, None).await;
    extension_fields(&db, "100", doc! { "record_on_demand": true }).await;
    let generated = generate(&mongo).await;

    // Regola: file, inizio e fine, con l'origine e l'oggetto.
    assert!(
        section(&generated.text, RECSTART).contains(&format!(
            "Set(CHANNEL(hangup_handler_push)={RECHH},s,1(${{ARG1}},${{ARG2}}))"
        )),
        "{}",
        generated.text
    );
    assert_eq!(
        section(&generated.text, RECHH),
        "exten => s,1,UserEvent(YggStep,kind: recording,origin: ${ARG1},subject: ${ARG2},file: ${YGG_REC_FILE},start: ${YGG_REC_START},end: ${EPOCH})\n\
         same => n,Return()\n\n"
    );
    // Tasto: il `linkedid`, sul lato di chi chiama con `X`…
    assert!(
        section(&generated.text, ODSETUP).contains(&format!(
            "Set(CHANNEL(hangup_handler_push)={ODHH},s,1(${{YGG_OD}}))"
        )),
        "{}",
        generated.text
    );
    assert_eq!(
        section(&generated.text, ODHH),
        "exten => s,1,UserEvent(YggStep,kind: recording,origin: on_demand,subject: ${ARG1},linkedid: ${TOUCH_MIXMONITOR_PREFIX},last: ${TOUCH_MIXMONITOR_OUTPUT},end: ${EPOCH})\n\
         same => n,Return()\n\n"
    );
    // …e sul lato chiamato con `x` (subroutine `U()` del `Dial`).
    assert_eq!(
        section(&generated.text, ODCALLEE),
        format!(
            "exten => s,1,Set(CHANNEL(hangup_handler_push)={ODHH},s,1(${{ARG1}}))\n\
             same => n,Return()\n\n"
        )
    );
}

#[tokio::test]
async fn file_names_contain_no_numbers() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    record_inbound(&db, true, None).await;
    extension_fields(&db, "100", doc! { "record_on_demand": true }).await;
    tenant(&mongo, "beta").await;
    let generated = generate(&mongo).await;

    for line in generated
        .text
        .lines()
        .filter(|line| line.contains("MixMonitor(") || line.contains("TOUCH_MIXMONITOR_PREFIX="))
    {
        for forbidden in ["CALLERID", "EXTEN", "ARG", "CONNECTEDLINE", "YGG_OD"] {
            assert!(!line.contains(forbidden), "{forbidden} in {line}");
        }
    }
    assert!(
        section(&generated.text, ODSETUP)
            .contains("Set(__TOUCH_MIXMONITOR_PREFIX=${CHANNEL(linkedid)})")
    );
    // Un tenant senza registrazioni non ha le subroutine né le opzioni.
    assert!(!generated.text.contains("tenant-beta-sys_rec"));
    assert!(!generated.text.contains("tenant-beta-sys_od"));
    let beta = section(&generated.text, "tenant-beta-sys_internal");
    assert!(
        !beta.contains("YGG_REC") && !beta.contains("YGG_OD"),
        "{beta}"
    );
}

#[tokio::test]
async fn extension_rule_covers_group_queue_and_follow_me_members() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    extension_fields(&db, "101", doc! { "record_mode": "inbound" }).await;
    set(
        &db,
        QUEUES_COLLECTION,
        doc! { "_id": "600" },
        doc! { "members": ["101"] },
    )
    .await;
    let group = RingGroup::new(
        "vendite",
        vec![
            RingMember::Extension("101".to_string()),
            RingMember::Extension("102".to_string()),
        ],
        Destination::new(DestinationKind::Hangup, ""),
    );
    create_ring_group(&db, &group).await.unwrap();
    let generated = generate(&mongo).await;
    let answer = "tenant-acme-sys_recanswer";

    // Coda: il telefono del membro nel context degli operatori.
    let agent = exten(section(&generated.text, "tenant-acme-sys_agent"), "101");
    assert!(
        agent.contains(&format!("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,U({answer}^101^beep),${{CONTEXT}},${{EXTEN}}))")),
        "{agent}"
    );
    let other = exten(section(&generated.text, "tenant-acme-sys_agent"), "102");
    assert!(!other.contains("recanswer"), "{other}");
    // Ring group: la registrazione dopo la risposta del membro.
    assert!(
        generated.text.contains(&format!(
            "U({answer}^101^beep^tenant-acme-rga_vendite^101^1^0)"
        )),
        "{}",
        generated.text
    );
    let routine = section(&generated.text, answer);
    let inner = at(routine, "Gosub(${ARG3},s,1(${ARG4},${ARG5},${ARG6}))");
    let abort = at(routine, "GotoIf($[\"${GOSUB_RESULT}\"=\"ABORT\"]?done)");
    let rule = at(routine, "n(rec),GotoIf($[\"${YGG_REC}\"=\"1\"]?done)");
    let mix = at(routine, &mixmonitor(&generated.recordings()));
    assert!(inner < abort && abort < rule && rule < mix, "{routine}");
    assert!(
        routine.contains(
            "Set(CHANNEL(hangup_handler_push)=tenant-acme-sys_rechh,s,1(extension,${ARG1}))"
        ),
        "{routine}"
    );
}

#[tokio::test]
async fn desk_occupant_uses_own_outbound_rule() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    extension_fields(&db, "100", doc! { "record_mode": "outbound" }).await;
    extension_fields(&db, "101", doc! { "record_on_demand": true }).await;
    extension_fields(&db, "102", doc! { "hot_desk": true, "record_mode": "all" }).await;
    let generated = generate(&mongo).await;

    let as_100 = section(&generated.text, "tenant-acme-as_100");
    assert!(as_100.contains("Set(YGG_REC_OUT=100)"), "{as_100}");
    assert!(as_100.contains("Set(YGG_OD=)"), "{as_100}");
    let as_101 = section(&generated.text, "tenant-acme-as_101");
    assert!(as_101.contains("Set(YGG_REC_OUT=)"), "{as_101}");
    assert!(as_101.contains("Set(YGG_OD=101)"), "{as_101}");
    // In entrata vale la regola della postazione.
    let internal = section(&generated.text, "tenant-acme-sys_internal");
    assert!(
        exten(internal, "102").contains("1(extension,102,"),
        "{internal}"
    );
}

/// Review Focus 1: rotta registrata, poi coda registrata, poi risponde un
/// interno con la regola `all`. Una sola registrazione: la prima regola che
/// scatta è quella della rotta, le altre trovano `YGG_REC` prima di ogni
/// `MixMonitor` e del suo hangup handler (quindi un solo passo `recording`,
/// con l'origine della rotta).
#[tokio::test]
async fn route_queue_and_member_rules_start_one_recording() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    create_inbound_route(
        &db,
        "coda_in",
        "prov",
        "0699",
        &Destination::new(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    set(
        &db,
        INBOUND_ROUTES_COLLECTION,
        doc! { "_id": "coda_in" },
        doc! { "record": record(true, None) },
    )
    .await;
    set(
        &db,
        QUEUES_COLLECTION,
        doc! { "_id": "600" },
        doc! { "record": record(true, None), "members": ["101"] },
    )
    .await;
    extension_fields(&db, "101", doc! { "record_mode": "all" }).await;
    let generated = generate(&mongo).await;

    // In ordine di esecuzione: la rotta, la coda, il membro.
    let route = exten(section(&generated.text, "from-trunk-acme-prov"), "0699");
    let first = at(
        &route,
        &format!("Gosub({RECSTART},s,1(inbound_route,coda_in,p,beep))"),
    );
    assert!(first < at(&route, "tenant-acme-q_600"), "{route}");
    let queue = section(&generated.text, "tenant-acme-q_600");
    assert!(
        at(queue, &format!("Gosub({RECSTART},s,1(queue,600,p,beep))"))
            < at(queue, "Queue(acme-600"),
        "{queue}"
    );
    let agent = exten(section(&generated.text, "tenant-acme-sys_agent"), "101");
    assert!(
        agent.contains("U(tenant-acme-sys_recanswer^101^beep)"),
        "{agent}"
    );

    // Ogni avvio è protetto da `YGG_REC` e l'hangup handler lo segue.
    let start = section(&generated.text, RECSTART);
    let guard = at(start, "exten => s,1,GotoIf($[\"${YGG_REC}\"=\"1\"]?done)");
    let mix = at(start, ",MixMonitor(");
    assert_eq!(start.matches(",MixMonitor(").count(), 1, "{start}");
    assert_eq!(start.matches("hangup_handler_push").count(), 1, "{start}");
    assert!(guard < at(start, "Set(__YGG_REC=1)") && mix < at(start, "hangup_handler_push"));
    let answer = section(&generated.text, "tenant-acme-sys_recanswer");
    let guard = at(answer, "n(rec),GotoIf($[\"${YGG_REC}\"=\"1\"]?done)");
    let mix = at(answer, ",MixMonitor(");
    assert_eq!(answer.matches(",MixMonitor(").count(), 1, "{answer}");
    assert!(guard < at(answer, "Set(__YGG_REC=1)"), "{answer}");
    assert!(mix < at(answer, "hangup_handler_push"), "{answer}");

    // Il membro che registra: il tasto del chiamante (già acceso con `X`)
    // dà il bip d'errore, un tratto sul canale del chiamato si chiude.
    for line in [
        "Set(MASTER_CHANNEL(__YGG_REC)=1)",
        "Set(MASTER_CHANNEL(__DYNAMIC_FEATURES)=ygg_recdeny)",
        "StopMixMonitor()",
    ] {
        let position = at(answer, line);
        assert!(guard < position && position < mix, "{line} in {answer}");
    }
    // In Stasis il `Dial(…,X)` di chi chiama gira sul `;2` della gamba del
    // server (`YGG_DIALER`, vuota con il `Dial()` classico): anche lì.
    let lines = [
        "Set(MASTER_CHANNEL(__DYNAMIC_FEATURES)=ygg_recdeny)",
        "GotoIf($[\"${YGG_DIALER}\"=\"\"]?stop)",
        "Set(EXPORT(${YGG_DIALER},__YGG_REC)=1)",
        "Set(EXPORT(${YGG_DIALER},__DYNAMIC_FEATURES)=ygg_recdeny)",
        "n(stop),StopMixMonitor()",
    ];
    let positions: Vec<usize> = lines.iter().map(|line| at(answer, line)).collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{answer}"
    );
}

/// Con una regola attiva (avviso `p` o `c`) il tasto preparato dopo non dà
/// né `X` né `x`: in ogni punto la regola viene prima di `odsetup`, che
/// controlla `YGG_REC`.
#[tokio::test]
async fn on_demand_setup_after_a_rule_gives_no_key() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    set(
        &db,
        OUTBOUND_ROUTES_COLLECTION,
        doc! { "_id": "uscita" },
        doc! { "record": record(true, None) },
    )
    .await;
    set(
        &db,
        QUEUES_COLLECTION,
        doc! { "_id": "600" },
        doc! { "record": record(true, None) },
    )
    .await;
    extension_fields(
        &db,
        "101",
        doc! { "record_mode": "all", "record_on_demand": true },
    )
    .await;
    let generated = generate(&mongo).await;
    let setup = format!("Gosub({ODSETUP},s,1");

    let route = section(&generated.text, "tenant-acme-out_1");
    assert!(
        at(route, "1(outbound_route,uscita,c,") < at(route, &setup),
        "{route}"
    );
    assert!(
        at(route, "1(extension,${YGG_REC_OUT},c,") < at(route, &setup),
        "{route}"
    );
    let queue = section(&generated.text, "tenant-acme-q_600");
    assert!(at(queue, "1(queue,600,p,") < at(queue, &setup), "{queue}");
    let internal = section(&generated.text, "tenant-acme-sys_internal");
    let steps = exten(internal, "101");
    assert!(
        at(&steps, "1(extension,101,") < at(&steps, &setup),
        "{steps}"
    );
    assert!(
        at(&steps, "1(extension,${YGG_REC_OUT},a,") < at(&steps, &setup),
        "{steps}"
    );

    // La regola segna `YGG_REC` prima di ogni ramo (`p`, `a`, `c`)…
    let start = section(&generated.text, RECSTART);
    assert!(
        at(start, "Set(__YGG_REC=1)") < at(start, "GotoIf($[\"${ARG3}\"=\"c\"]?callee)"),
        "{start}"
    );
    // …e `odsetup` la controlla prima di dare `X` o `x`.
    let od = section(&generated.text, ODSETUP);
    let guard = at(od, "GotoIf($[\"${YGG_REC}\"=\"1\"]?done)");
    assert!(guard < at(od, "Set(YGG_OD_DIAL=X)"), "{od}");
    assert!(guard < at(od, "xU("), "{od}");
    assert!(od.contains("same => n(done),Return()"), "{od}");
}

/// Sala registrata: l'hangup handler scrive il passo `recording` solo per il
/// canale che il runtime ha ammesso (`YGG_CONF_REC`); una sala non
/// registrata non ha l'handler.
#[tokio::test]
async fn recorded_room_pushes_the_step_handler() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let mut recorded = ConferenceRoom::new("Riunioni", "900");
    recorded.record = true;
    create_room(&db, &recorded).await.unwrap();
    create_room(&db, &ConferenceRoom::new("Altra", "901"))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let room = section(&generated.text, "tenant-acme-conf_900");
    assert!(
        room.starts_with(
            "exten => s,1,UserEvent(YggStep,kind: conference,room: 900)\n\
             same => n,Set(CHANNEL(hangup_handler_push)=tenant-acme-conf_900,rec,1)\n"
        ),
        "{room}"
    );
    assert!(
        room.contains(
            "exten => rec,1,GotoIf($[\"${YGG_CONF_REC}\"!=\"1\"]?done)\n\
             same => n,UserEvent(YggStep,kind: recording,origin: conference,subject: 900,end: ${EPOCH})\n\
             same => n(done),Return()\n"
        ),
        "{room}"
    );
    let other = section(&generated.text, "tenant-acme-conf_901");
    assert!(!other.contains("hangup_handler_push"), "{other}");
    assert!(!other.contains("exten => rec,"), "{other}");
}
