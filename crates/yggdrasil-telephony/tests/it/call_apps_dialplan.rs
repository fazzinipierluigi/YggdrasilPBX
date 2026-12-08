//! Generazione delle applicazioni di chiamata (Fase 2, pezzo 3, Task 5):
//! destinazioni, IVR, ring group, audio, riaggancio e uscite esterne,
//! provate con l'interprete del dialplan (`tests/dialplan/mod.rs`).

use crate::common;
use crate::dialplan;

use dialplan::{Call, Dialplan, End, Outcome, parse_dialplan, run};
use mongodb::bson::{DateTime, doc};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::{create_extension, set_extension_options};
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, RingStrategy, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, TrunkGroup, create_inbound_route,
    create_inbound_route_with_class, create_outbound_route, set_inbound_rules,
};
use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
use yggdrasil_telephony::settings::{SystemLanguage, TenantSettings, update_settings};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "call-apps-dialplan-test",
    steps: &[],
};

const TRUNK_CONTEXT: &str = "from-trunk-acme-prov";
const DID: &str = "0612345";
const CALLER: &str = "3331112222";

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn hangup() -> Destination {
    to(DestinationKind::Hangup, "")
}

/// Tenant `acme`: trunk `prov`, interni 100 e 101, coda 600, rotte
/// `nazionali` (10, `_0[1-9].`, CallerID 0699999999) e `internaz` (5,
/// `_00X.`), classe `base` (solo `nazionali`) e `mondo` (entrambe), audio
/// `benvenuto`, `errore`, `chiusura` e `vuoto` (da registrare).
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
    for number in ["100", "101"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    create_queue(
        &db,
        "600",
        "Vendite",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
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
    create_class_of_service(
        &db,
        "mondo",
        None,
        &["nazionali".to_string(), "internaz".to_string()],
    )
    .await
    .unwrap();
    for name in ["benvenuto", "errore", "chiusura"] {
        create_sound(&db, name, None, SoundOrigin::Uploaded, 1000, None)
            .await
            .unwrap();
    }
    create_sound(&db, "vuoto", None, SoundOrigin::Pending, 0, None)
        .await
        .unwrap();
    db
}

/// IVR `menu` con l'apertura `benvenuto` e le opzioni date.
fn menu(options: &[(&str, Destination)], no_input: Destination, invalid: Destination) -> Ivr {
    let mut ivr = Ivr::new("menu", "benvenuto", no_input, invalid);
    ivr.options = options
        .iter()
        .map(|(key, destination)| (key.to_string(), destination.clone()))
        .collect::<BTreeMap<_, _>>();
    ivr
}

/// Rotta in entrata `ufficio` sul DID 0612345 verso `destination`.
async fn inbound(db: &mongodb::Database, destination: Destination, class: Option<&str>) {
    create_inbound_route_with_class(db, "ufficio", "prov", DID, &destination, class)
        .await
        .unwrap();
}

/// Buffer in cui un subscriber di `tracing` scrive i log della generazione.
#[derive(Clone, Default)]
struct Logs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Configurazione generata con la cartella dei dati `data`.
struct Generated {
    text: String,
    contexts: Dialplan,
    logs: String,
}

async fn generate(mongo: &common::TestMongo, data: &Path) -> Generated {
    let config = tempfile::tempdir().unwrap();
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .finish();
    {
        let _guard = tracing::subscriber::set_default(subscriber);
        generate_config(&mongo.ctx, config.path(), data)
            .await
            .unwrap();
    }
    let text = std::fs::read_to_string(config.path().join("extensions.conf")).unwrap();
    Generated {
        contexts: parse_dialplan(&text),
        text,
        logs: String::from_utf8(logs.0.lock().unwrap().clone()).unwrap(),
    }
}

/// Chiamata dal trunk sul DID, con le cifre `inputs` a ogni attesa.
fn incoming(inputs: &[Option<&str>]) -> Call {
    Call {
        number: DID.to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([("CALLERID(num)".to_string(), CALLER.to_string())]),
        inputs: inputs
            .iter()
            .map(|input| input.map(str::to_string))
            .collect(),
        ..Call::default()
    }
}

fn from_trunk(generated: &Generated, call: &Call) -> Outcome {
    run(&generated.contexts, TRUNK_CONTEXT, DID, call)
}

/// Gli eventi `YggStep` di un tipo.
fn steps<'o>(outcome: &'o Outcome, kind: &str) -> Vec<&'o str> {
    let prefix = format!("YggStep,kind: {kind},");
    outcome
        .events
        .iter()
        .filter(|event| event.starts_with(&prefix) || **event == format!("YggStep,kind: {kind}"))
        .map(String::as_str)
        .collect()
}

fn sound_path(data: &Path, name: &str) -> String {
    data.join("sounds")
        .join("acme")
        .join(name)
        .display()
        .to_string()
}

/// Rotta in entrata → IVR, opzione 2 → coda; apertura con il percorso
/// assoluto del file del tenant; lingua del tenant sul canale.
#[tokio::test]
async fn ivr_option_reaches_a_queue_with_the_tenant_language() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let options = [
        ("1", to(DestinationKind::Extension, "100")),
        ("2", to(DestinationKind::Queue, "600")),
    ];
    create_ivr(&db, &menu(&options, hangup(), hangup()))
        .await
        .unwrap();
    inbound(&db, to(DestinationKind::Ivr, "menu"), None).await;
    let data = tempfile::tempdir().unwrap();

    let generated = generate(&mongo, data.path()).await;
    let outcome = from_trunk(&generated, &incoming(&[Some("2")]));
    assert_eq!(outcome.end, End::Answered, "{outcome:?}");
    assert_eq!(
        steps(&outcome, "ivr"),
        [
            "YggStep,kind: ivr,ivr: menu,number: ,result: enter",
            "YggStep,kind: ivr,ivr: menu,number: ,result: choice,key: 2,destination: queue,target: 600",
        ]
    );
    assert_eq!(
        steps(&outcome, "queue"),
        ["YggStep,kind: queue,queue: 600,name: Vendite"]
    );
    assert_eq!(outcome.played, [sound_path(data.path(), "benvenuto")]);
    assert_eq!(
        outcome.vars.get("CHANNEL(language)").map(String::as_str),
        Some("it")
    );

    update_settings(
        &db,
        &TenantSettings {
            language: SystemLanguage::En,
            ..TenantSettings::default()
        },
    )
    .await
    .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let outcome = from_trunk(&generated, &incoming(&[Some("2")]));
    assert_eq!(
        outcome.vars.get("CHANNEL(language)").map(String::as_str),
        Some("en")
    );
}

/// Nessuna cifra per `timeout_repeats + 1` volte → «nessuna scelta»; tre
/// cifre non valide → «non valida», con l'audio di sistema se
/// `invalid_sound` manca e con quello della libreria se c'è.
#[tokio::test]
async fn ivr_no_input_and_invalid_choices() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let options = [("1", to(DestinationKind::Extension, "100"))];
    let mut ivr = menu(
        &options,
        to(DestinationKind::Extension, "101"),
        to(DestinationKind::Sound, "chiusura"),
    );
    ivr.timeout_s = 7;
    create_ivr(&db, &ivr).await.unwrap();
    inbound(&db, to(DestinationKind::Ivr, "menu"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;
    let greeting = sound_path(data.path(), "benvenuto");

    let silent = from_trunk(&generated, &incoming(&[]));
    assert_eq!(silent.endpoints(), ["acme-101"], "{silent:?}");
    assert_eq!(
        silent.played,
        [greeting.clone(), greeting.clone(), greeting.clone()]
    );
    assert_eq!(
        steps(&silent, "ivr").last().copied(),
        Some(
            "YggStep,kind: ivr,ivr: menu,number: ,result: no_input,destination: extension,target: 101"
        )
    );
    assert!(
        generated.text.contains("WaitExten(7)"),
        "{}",
        generated.text
    );

    let wrong = from_trunk(&generated, &incoming(&[Some("5"), Some("#"), Some("10")]));
    assert!(wrong.dials.is_empty(), "{wrong:?}");
    assert_eq!(wrong.end, End::Hangup);
    assert_eq!(
        wrong.played,
        [
            greeting.clone(),
            "pm-invalid-option".to_string(),
            greeting.clone(),
            "pm-invalid-option".to_string(),
            greeting.clone(),
            "pm-invalid-option".to_string(),
            sound_path(data.path(), "chiusura"),
        ]
    );
    assert_eq!(
        steps(&wrong, "ivr").last().copied(),
        Some(
            "YggStep,kind: ivr,ivr: menu,number: ,result: invalid,destination: sound,target: chiusura"
        )
    );
    assert_eq!(
        steps(&wrong, "sound"),
        ["YggStep,kind: sound,sound: chiusura"]
    );

    // Una scelta sbagliata e poi una giusta: si va all'opzione.
    let second = from_trunk(&generated, &incoming(&[Some("5"), Some("1")]));
    assert_eq!(second.endpoints(), ["acme-100"]);

    ivr.invalid_sound = Some("errore".to_string());
    yggdrasil_telephony::ivr::update_ivr(&db, &ivr)
        .await
        .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let wrong = from_trunk(&generated, &incoming(&[Some("5"), Some("5"), Some("5")]));
    assert_eq!(wrong.played[1], sound_path(data.path(), "errore"));
}

/// Composizione diretta con l'opzione 1 e l'interno 101 (Review Focus 3):
/// `101` → interno 101; `1` e poi l'attesa di 2 s fra le cifre → opzione 1;
/// le scelte azzerano il contatore dei salti.
#[tokio::test]
async fn direct_dial_waits_two_seconds_between_digits() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let options = [("1", to(DestinationKind::Queue, "600"))];
    let mut ivr = menu(&options, hangup(), hangup());
    ivr.direct_dial = true;
    create_ivr(&db, &ivr).await.unwrap();
    inbound(&db, to(DestinationKind::Ivr, "menu"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let direct = from_trunk(&generated, &incoming(&[Some("101")]));
    assert_eq!(direct.endpoints(), ["acme-101"], "{direct:?}");
    assert_eq!(
        steps(&direct, "ivr")[1],
        "YggStep,kind: ivr,ivr: menu,number: ,result: direct,key: 101,destination: extension,target: 101"
    );
    assert_eq!(direct.vars.get("YGG_HOPS").map(String::as_str), Some("0"));

    let option = from_trunk(&generated, &incoming(&[Some("1")]));
    assert_eq!(option.digit_waits, [("1".to_string(), "2".to_string())]);
    assert_eq!(
        steps(&option, "queue"),
        ["YggStep,kind: queue,queue: 600,name: Vendite"]
    );

    // Cifre che non sono né un'opzione né un interno: non valide.
    let unknown = from_trunk(&generated, &incoming(&[Some("10"), None, None]));
    assert!(unknown.played.contains(&"pm-invalid-option".to_string()));
    assert!(unknown.dials.is_empty());
}

async fn ring_group(db: &mongodb::Database, group: RingGroup) {
    create_ring_group(db, &group).await.unwrap();
    inbound(db, to(DestinationKind::RingGroup, &group.name), None).await;
}

fn members(numbers: &[&str]) -> Vec<RingMember> {
    numbers
        .iter()
        .map(|number| RingMember::Extension(number.to_string()))
        .collect()
}

/// `ordered`: 100 non risponde per `ring_s`, poi 101. `all`: un solo
/// `Dial` con tutti per `ring_s`. Nessuno risponde → «nessuna risposta».
#[tokio::test]
async fn ring_group_ordered_and_all() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut group = RingGroup::new(
        "commerciale",
        members(&["100", "101"]),
        to(DestinationKind::Extension, "100"),
    );
    group.strategy = RingStrategy::Ordered;
    group.ring_s = 15;
    group.number = Some("700".to_string());
    group.cid_prefix = Some("Vendite: ".to_string());
    ring_group(&db, group.clone()).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;
    let context = "tenant-acme-rg_commerciale";

    let mut call = incoming(&[]);
    call.vars
        .insert("CALLERID(name)".to_string(), "Mario".to_string());
    call.outcomes
        .insert("acme-100".to_string(), "NOANSWER".to_string());
    let outcome = from_trunk(&generated, &call);
    assert_eq!(outcome.end, End::Answered);
    assert_eq!(outcome.endpoints(), ["acme-100", "acme-101"]);
    assert_eq!(&outcome.dial_args[..1], [format!("Local/m1@{context},15")]);
    assert!(
        outcome
            .dial_args
            .contains(&format!("Local/m2@{context},15")),
        "{outcome:?}"
    );
    assert_eq!(
        steps(&outcome, "ring_group"),
        [
            "YggStep,kind: ring_group,ring_group: commerciale,number: 700,result: enter",
            "YggStep,kind: ring_group,ring_group: commerciale,number: 700,result: answered,member: 101",
        ]
    );
    assert!(
        generated
            .text
            .contains("Set(CALLERID(name)=Vendite: ${CALLERID(name)})")
    );

    // Nessuno risponde: «nessuna risposta», con il nome di chi chiama
    // senza prefisso.
    call.outcomes
        .insert("acme-101".to_string(), "BUSY".to_string());
    call.outcomes
        .insert("acme-100".to_string(), "NOANSWER".to_string());
    let nobody = from_trunk(&generated, &call);
    assert_eq!(nobody.endpoints(), ["acme-100", "acme-101", "acme-100"]);
    assert_eq!(
        steps(&nobody, "ring_group").last().copied(),
        Some(
            "YggStep,kind: ring_group,ring_group: commerciale,number: 700,result: no_answer,destination: extension,target: 100"
        )
    );
    assert_eq!(
        nobody.vars.get("CALLERID(name)").map(String::as_str),
        Some("Mario")
    );

    // Il numero interno del ring group.
    let internal = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "700",
        &Call {
            number: "700".to_string(),
            endpoint: Some("acme-100".to_string()),
            ..Call::default()
        },
    );
    assert_eq!(internal.endpoints(), ["acme-100"]);

    group.strategy = RingStrategy::All;
    yggdrasil_telephony::ring_group::update_ring_group(&db, &group)
        .await
        .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let all = from_trunk(&generated, &incoming(&[]));
    assert_eq!(
        all.dial_args[0],
        format!("Local/m1@{context}&Local/m2@{context},15")
    );
}

/// `memory`: riparte dal successivo di chi ha risposto l'ultima volta
/// (chiave AstDB del ring group).
#[tokio::test]
async fn ring_group_memory_starts_after_the_last_answer() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut group = RingGroup::new("supporto", members(&["100", "101"]), hangup());
    group.strategy = RingStrategy::Memory;
    ring_group(&db, group).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let first = from_trunk(&generated, &incoming(&[]));
    assert_eq!(first.endpoints(), ["acme-100"]);
    assert_eq!(
        first.db.get("ygg/acme/rg/supporto").map(String::as_str),
        Some("1")
    );
    let mut call = incoming(&[]);
    call.db = first.db.clone();
    let second = from_trunk(&generated, &call);
    assert_eq!(second.endpoints(), ["acme-101"]);
    assert_eq!(
        second.db.get("ygg/acme/rg/supporto").map(String::as_str),
        Some("2")
    );
    call.db = second.db;
    call.outcomes
        .insert("acme-100".to_string(), "NOANSWER".to_string());
    let third = from_trunk(&generated, &call);
    assert_eq!(third.endpoints(), ["acme-100", "acme-101"]);
}

/// Membro esterno: esce con la classe del ring group dalle sue rotte, con la
/// conferma «premi 1» se `confirm_external`; senza 1 il membro non conta.
#[tokio::test]
async fn external_member_exits_with_the_group_class_and_confirms() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut group = RingGroup::new(
        "reperibili",
        vec![
            RingMember::Extension("100".to_string()),
            RingMember::External("0611111111".to_string()),
        ],
        to(DestinationKind::Extension, "101"),
    );
    group.strategy = RingStrategy::Ordered;
    group.confirm_external = true;
    group.external_class = Some("base".to_string());
    ring_group(&db, group).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let mut call = incoming(&[]);
    call.outcomes
        .insert("acme-100".to_string(), "NOANSWER".to_string());
    call.confirms
        .insert("0611111111".to_string(), "1".to_string());
    let accepted = from_trunk(&generated, &call);
    assert_eq!(accepted.end, End::Answered, "{accepted:?}");
    assert_eq!(accepted.endpoints(), ["acme-100", "acme-prov"]);
    assert_eq!(accepted.dials[1].1, "0611111111");
    assert!(accepted.played.contains(&"followme/options".to_string()));
    assert_eq!(
        steps(&accepted, "external"),
        ["YggStep,kind: external,number: 0611111111,class: base,route: nazionali,status: ok"]
    );
    assert_eq!(
        steps(&accepted, "ring_group").last().copied(),
        Some(
            "YggStep,kind: ring_group,ring_group: reperibili,number: ,result: answered,member: 0611111111"
        )
    );

    call.confirms
        .insert("0611111111".to_string(), "2".to_string());
    let refused = from_trunk(&generated, &call);
    assert_eq!(
        refused.endpoints(),
        ["acme-100", "acme-prov", "acme-101"],
        "{refused:?}"
    );
}

/// Destinazione `external` (Review Focus 5): con una classe che non
/// permette il numero (internazionale) o senza classe valida la chiamata si
/// chiude con il passaggio, senza `Dial` su un trunk; con la classe giusta
/// esce. Identità: numero originale se il trunk accetta numeri non suoi,
/// altrimenti il CallerID della rotta.
#[tokio::test]
async fn external_destinations_follow_the_class_and_the_trunk_identity() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let options = [
        ("1", to(DestinationKind::External, "00441234567")),
        ("2", to(DestinationKind::External, "0611111111")),
    ];
    let mut ivr = menu(&options, hangup(), hangup());
    ivr.external_class = Some("base".to_string());
    create_ivr(&db, &ivr).await.unwrap();
    inbound(&db, to(DestinationKind::Ivr, "menu"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let abroad = from_trunk(&generated, &incoming(&[Some("1")]));
    assert!(abroad.dials.is_empty(), "{abroad:?}");
    assert_eq!(abroad.end, End::Hangup);
    assert_eq!(
        steps(&abroad, "external"),
        ["YggStep,kind: external,number: 00441234567,class: base,status: refused"]
    );
    assert!(
        generated.logs.contains("00441234567") && generated.logs.contains("WARN"),
        "{}",
        generated.logs
    );

    let national = from_trunk(&generated, &incoming(&[Some("2")]));
    assert_eq!(national.endpoints(), ["acme-prov"]);
    assert_eq!(national.dials[0].1, "0611111111");
    assert_eq!(national.dials[0].2, "0699999999");

    db.collection::<mongodb::bson::Document>("trunks")
        .update_one(
            doc! { "_id": "prov" },
            doc! { "$set": { "accepts_foreign_cli": true } },
        )
        .await
        .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let national = from_trunk(&generated, &incoming(&[Some("2")]));
    assert_eq!(national.dials[0].2, CALLER);

    // Una classe che permette l'internazionale lo fa uscire.
    ivr.external_class = Some("mondo".to_string());
    yggdrasil_telephony::ivr::update_ivr(&db, &ivr)
        .await
        .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let abroad = from_trunk(&generated, &incoming(&[Some("1")]));
    assert_eq!(abroad.endpoints(), ["acme-prov"]);

    // Classe sparita (documento modificato a mano): uscita rifiutata.
    db.collection::<mongodb::bson::Document>("ivrs")
        .update_one(
            doc! { "_id": "menu" },
            doc! { "$set": { "external_class": "sparita" } },
        )
        .await
        .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let national = from_trunk(&generated, &incoming(&[Some("2")]));
    assert!(national.dials.is_empty(), "{national:?}");
    assert_eq!(
        steps(&national, "external"),
        ["YggStep,kind: external,number: 0611111111,class: ,status: refused"]
    );
    assert!(generated.logs.contains("sparita"), "{}", generated.logs);
}

/// Rotta in entrata e regola oraria verso destinazioni nuove: `external`
/// con la classe della rotta, `sound` (audio del tenant e riaggancio),
/// `hangup`.
#[tokio::test]
async fn inbound_routes_and_rules_reach_every_destination_kind() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    inbound(
        &db,
        to(DestinationKind::External, "0611111111"),
        Some("base"),
    )
    .await;
    create_schedule(&db, "Notte", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    set_inbound_rules(
        &db,
        "ufficio",
        &[InboundRule {
            schedule: "Notte".to_string(),
            destination: to(DestinationKind::Sound, "chiusura"),
        }],
    )
    .await
    .unwrap();
    create_inbound_route(&db, "spam", "prov", "0698765", &hangup())
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let day = from_trunk(&generated, &incoming(&[]));
    assert_eq!(day.endpoints(), ["acme-prov"], "{day:?}");
    assert_eq!(day.dials[0].2, "0699999999");

    let mut night = incoming(&[]);
    night
        .schedules
        .insert("tenant-acme-sch_Notte".to_string(), true);
    let night = from_trunk(&generated, &night);
    assert!(night.dials.is_empty());
    assert_eq!(night.end, End::Hangup);
    assert_eq!(night.played, [sound_path(data.path(), "chiusura")]);
    assert_eq!(
        steps(&night, "sound"),
        ["YggStep,kind: sound,sound: chiusura"]
    );

    let mut spam = incoming(&[]);
    spam.number = "0698765".to_string();
    let spam = run(&generated.contexts, TRUNK_CONTEXT, "0698765", &spam);
    assert_eq!(spam.end, End::Hangup);
    assert!(spam.dials.is_empty());
    assert_eq!(steps(&spam, "hangup"), ["YggStep,kind: hangup"]);
}

/// Inserisce a mano un documento (i controlli della scrittura lo
/// rifiuterebbero).
async fn insert_raw(db: &mongodb::Database, collection: &str, document: mongodb::bson::Document) {
    db.collection::<mongodb::bson::Document>(collection)
        .insert_one(document)
        .await
        .unwrap();
}

fn raw_ivr(
    name: &str,
    no_input: (&str, &str),
    options: mongodb::bson::Document,
) -> mongodb::bson::Document {
    doc! {
        "_id": name, "greeting": "benvenuto", "options": options,
        "timeout_s": 1, "timeout_repeats": 0,
        "no_input": { "kind": no_input.0, "number": no_input.1 },
        "invalid_attempts": 1,
        "invalid": { "kind": "hangup", "number": "" },
        "direct_dial": false, "created_at": DateTime::now(),
    }
}

/// Giro di salti automatici rimasto a mano nel database: `warn` in
/// generazione e, nel dialplan, chiusura dopo 20 salti con il passaggio.
#[tokio::test]
async fn loops_left_in_the_database_stop_after_twenty_hops() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    insert_raw(&db, "ivrs", raw_ivr("primo", ("ivr", "secondo"), doc! {})).await;
    insert_raw(&db, "ivrs", raw_ivr("secondo", ("ivr", "primo"), doc! {})).await;
    inbound(&db, to(DestinationKind::Ivr, "primo"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;
    assert!(
        generated.logs.contains("WARN") && generated.logs.contains("ivr primo"),
        "{}",
        generated.logs
    );

    let outcome = from_trunk(&generated, &incoming(&[]));
    assert_eq!(outcome.end, End::Hangup);
    assert_eq!(
        steps(&outcome, "hop_limit"),
        ["YggStep,kind: hop_limit,element: ivr,name: primo,number: ,hops: 20"]
    );
    assert_eq!(
        steps(&outcome, "ivr")
            .iter()
            .filter(|e| e.ends_with("enter"))
            .count(),
        20
    );
}

/// Riferimenti spariti (Review Focus 4): opzione verso un IVR inesistente
/// tolta (il tasto diventa non valido), «nessuna scelta» verso un ring
/// group inesistente e audio da registrare → riaggancio, con `warn`; la
/// chiamata non resta mai senza destinazione.
#[tokio::test]
async fn missing_references_fall_back_with_a_warning() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    insert_raw(
        &db,
        "ivrs",
        raw_ivr(
            "rotto",
            ("ring_group", "sparito"),
            doc! {
                "1": { "kind": "ivr", "number": "manca" },
                "2": { "kind": "sound", "number": "vuoto" },
                "3": { "kind": "extension", "number": "101" },
            },
        ),
    )
    .await;
    inbound(&db, to(DestinationKind::Ivr, "rotto"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;
    for name in ["sparito", "manca", "vuoto"] {
        assert!(generated.logs.contains(name), "{name}: {}", generated.logs);
    }

    let silent = from_trunk(&generated, &incoming(&[]));
    assert_eq!(silent.end, End::Hangup);
    assert!(silent.dials.is_empty());
    assert_eq!(
        steps(&silent, "ivr").last().copied(),
        Some("YggStep,kind: ivr,ivr: rotto,number: ,result: no_input,destination: hangup,target: ")
    );
    assert_eq!(steps(&silent, "hangup"), ["YggStep,kind: hangup"]);

    let option = from_trunk(&generated, &incoming(&[Some("1")]));
    assert!(option.played.contains(&"pm-invalid-option".to_string()));
    let pending = from_trunk(&generated, &incoming(&[Some("2")]));
    assert_eq!(steps(&pending, "hangup"), ["YggStep,kind: hangup"]);
    let working = from_trunk(&generated, &incoming(&[Some("3")]));
    assert_eq!(working.endpoints(), ["acme-101"]);
}

/// Nomi dei context nuovi: regole anti-collisione (niente `-` dopo lo
/// slug, nomi lunghi accorciati con l'hash) e IVR con numero interno.
#[tokio::test]
async fn generated_names_follow_the_anti_collision_rules() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let long = "a".repeat(64);
    let mut ivr = Ivr::new(&long, "benvenuto", hangup(), hangup());
    ivr.number = Some("800".to_string());
    create_ivr(&db, &ivr).await.unwrap();
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;
    let names: Vec<&String> = generated
        .contexts
        .keys()
        .filter(|name| name.starts_with("tenant-acme-ivr_"))
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert_eq!(names[0].len(), 79);
    let internal = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "800",
        &Call {
            number: "800".to_string(),
            endpoint: Some("acme-100".to_string()),
            ..Call::default()
        },
    );
    assert_eq!(
        steps(&internal, "ivr")[0],
        format!("YggStep,kind: ivr,ivr: {long},number: 800,result: enter")
    );
}

/// Ruling 7: un trunk che non accetta numeri non suoi, senza CallerID né
/// sulla rotta né sul trunk, chiude l'uscita esterna con il passaggio e un
/// `warn` (uscirebbe il numero di chi chiama); con un CallerID esce quello,
/// con un trunk che accetta numeri non suoi il numero originale. Se chi
/// chiama è un interno con un CallerID in uscita, esce quello.
#[tokio::test]
async fn external_exits_without_an_allowed_identity_are_refused() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let options = [
        ("1", to(DestinationKind::External, "00441234567")),
        ("2", to(DestinationKind::External, "0611111111")),
    ];
    let mut ivr = menu(&options, hangup(), hangup());
    ivr.number = Some("800".to_string());
    ivr.external_class = Some("mondo".to_string());
    create_ivr(&db, &ivr).await.unwrap();
    inbound(&db, to(DestinationKind::Ivr, "menu"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    // `internaz` e `prov` senza CallerID, `prov` non accetta numeri non suoi.
    let abroad = from_trunk(&generated, &incoming(&[Some("1")]));
    assert!(abroad.dials.is_empty(), "{abroad:?}");
    assert_eq!(
        steps(&abroad, "external"),
        ["YggStep,kind: external,number: 00441234567,class: mondo,status: refused"]
    );
    assert!(
        generated.logs.contains("WARN")
            && generated.logs.contains("tenant acme")
            && generated.logs.contains("internaz")
            && generated.logs.contains("trunk prov"),
        "{}",
        generated.logs
    );
    // `nazionali` ha il CallerID: esce quello.
    let national = from_trunk(&generated, &incoming(&[Some("2")]));
    assert_eq!(national.endpoints(), ["acme-prov"]);
    assert_eq!(national.dials[0].2, "0699999999");

    db.collection::<mongodb::bson::Document>("trunks")
        .update_one(
            doc! { "_id": "prov" },
            doc! { "$set": { "accepts_foreign_cli": true } },
        )
        .await
        .unwrap();
    let generated = generate(&mongo, data.path()).await;
    let abroad = from_trunk(&generated, &incoming(&[Some("1")]));
    assert_eq!(abroad.endpoints(), ["acme-prov"], "{abroad:?}");
    assert_eq!(abroad.dials[0].2, CALLER);

    // Un interno che compone l'IVR: esce il suo CallerID in uscita.
    let from_extension = Call {
        number: "800".to_string(),
        endpoint: Some("acme-100".to_string()),
        vars: HashMap::from([
            ("CALLERID(num)".to_string(), "100".to_string()),
            ("YGG_OUT_CID".to_string(), "0655555555".to_string()),
        ]),
        inputs: vec![Some("1".to_string())],
        ..Call::default()
    };
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "800",
        &from_extension,
    );
    assert_eq!(outcome.dials[0].2, "0655555555", "{outcome:?}");
}

/// Un numero esterno uguale a un codice `*77` non esce e non entra nel
/// registratore: è rifiutato anche se una rotta lo cita per intero.
#[tokio::test]
async fn an_external_number_shaped_like_a_recording_code_is_refused() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_outbound_route(
        &db,
        "codice",
        1,
        "*771",
        0,
        "",
        &TrunkGroup::single("prov"),
        Some("0699999999"),
    )
    .await
    .unwrap();
    create_class_of_service(&db, "speciale", None, &["codice".to_string()])
        .await
        .unwrap();
    let options = [("1", to(DestinationKind::External, "*771"))];
    let mut ivr = menu(&options, hangup(), hangup());
    ivr.external_class = Some("speciale".to_string());
    create_ivr(&db, &ivr).await.unwrap();
    inbound(&db, to(DestinationKind::Ivr, "menu"), None).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let outcome = from_trunk(&generated, &incoming(&[Some("1")]));

    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(
        steps(&outcome, "external"),
        ["YggStep,kind: external,number: *771,class: speciale,status: refused"]
    );
}

/// Ruling 8: un interno membro di un ring group fa squillare anche la
/// postazione condivisa che occupa.
#[tokio::test]
async fn ring_group_members_also_ring_their_occupied_desk() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "200", "Postazione", "acme")
        .await
        .unwrap();
    assert!(
        set_extension_options(&db, "200", None, 1, None, true)
            .await
            .unwrap()
    );
    let mut group = RingGroup::new("banco", members(&["100", "101"]), hangup());
    group.strategy = RingStrategy::All;
    ring_group(&db, group).await;
    let data = tempfile::tempdir().unwrap();
    let generated = generate(&mongo, data.path()).await;

    let mut call = incoming(&[]);
    call.outcomes
        .insert("acme-100".to_string(), "NOANSWER".to_string());
    call.outcomes
        .insert("acme-101".to_string(), "NOANSWER".to_string());
    call.outcomes
        .insert("acme-200".to_string(), "NOANSWER".to_string());
    let free = from_trunk(&generated, &call);
    assert_eq!(free.endpoints(), ["acme-100", "acme-101"], "{free:?}");

    call.db = HashMap::from([
        ("ygg/acme/at/100".to_string(), "200".to_string()),
        ("ygg/acme/hotdesk/200".to_string(), "100".to_string()),
    ]);
    let occupied = from_trunk(&generated, &call);
    assert_eq!(
        occupied.endpoints(),
        ["acme-100", "acme-200", "acme-101"],
        "{occupied:?}"
    );
    assert!(
        occupied
            .dial_args
            .iter()
            .any(|args| args.starts_with("PJSIP/acme-100&PJSIP/acme-200,,U(")),
        "{occupied:?}"
    );
    // Una postazione che non conferma l'interno non squilla.
    call.db
        .insert("ygg/acme/hotdesk/200".to_string(), "101".to_string());
    let stale = from_trunk(&generated, &call);
    assert_eq!(stale.endpoints(), ["acme-100", "acme-101"]);
}
