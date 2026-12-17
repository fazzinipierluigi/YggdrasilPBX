//! Prove degli attuatori in telephony: migrazione 21, numeri, passi,
//! riferimenti, giri e dialplan (piano `2026-12-17-phase5-engine-actuators.md`,
//! Task 4). Con MongoDB.

use crate::common;
use crate::dialplan::{Call, End, find_exten, parse_dialplan, run};

use futures::TryStreamExt;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use std::collections::HashMap;
use yggdrasil_db::{MigrationSet, TenantSlug, apply_pending, provision_tenant, rollback_to};
use yggdrasil_heimdall::exten::goto_exten;
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::actuator::{
    ACTUATORS_COLLECTION, Actuator, ActuatorLimits, count_actuators, create_actuator,
    delete_actuator, find_actuator, find_actuator_by_number, list_actuators, update_actuator,
};
use yggdrasil_telephony::class_of_service::{create_class_of_service, delete_class_of_service};
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::{create_extension, delete_extension};
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind, create_inbound_route};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound, delete_sound};
use yggdrasil_telephony::trunk::create_trunk;
use yggdrasil_wire::flow::{CondOp, Condition, GotoStep, IfStep, Match, PlayStep, Step};

/// Indici della collezione: nome, chiavi, unico.
async fn indexes(db: &mongodb::Database) -> Vec<(String, Document, bool)> {
    let models: Vec<mongodb::IndexModel> = db
        .collection::<Document>(ACTUATORS_COLLECTION)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    models
        .into_iter()
        .map(|model| {
            let options = model.options.unwrap_or_default();
            (
                options.name.unwrap_or_default(),
                model.keys,
                options.unique.unwrap_or(false),
            )
        })
        .collect()
}

/// Versione 21: indici unici `number` e `name_lower`; `down` li toglie e i
/// documenti restano; di nuovo su li rimette.
#[tokio::test]
async fn migration_21_up_creates_unique_indexes_and_down_drops_them() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("attuatori").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert!(
        TELEPHONY_MIGRATIONS
            .steps
            .iter()
            .any(|step| step.version == 21)
    );

    let found = indexes(&db).await;
    for (name, keys) in [
        ("number_1", doc! { "number": 1 }),
        ("name_lower_1", doc! { "name_lower": 1 }),
    ] {
        let entry = found.iter().find(|entry| entry.0 == name);
        assert_eq!(entry.map(|entry| entry.1.clone()), Some(keys), "{name}");
        assert_eq!(entry.map(|entry| entry.2), Some(true), "{name}");
    }

    let actuators = db.collection::<Document>(ACTUATORS_COLLECTION);
    actuators
        .insert_one(doc! { "number": "600", "name_lower": "cancello" })
        .await
        .unwrap();
    assert!(
        actuators
            .insert_one(doc! { "number": "600", "name_lower": "altro" })
            .await
            .is_err()
    );
    assert!(
        actuators
            .insert_one(doc! { "number": "601", "name_lower": "cancello" })
            .await
            .is_err()
    );

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 20).await.unwrap();
    let after = indexes(&db).await;
    assert!(after.iter().all(|entry| entry.0 == "_id_"), "{after:?}");
    assert_eq!(actuators.count_documents(doc! {}).await.unwrap(), 1);

    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![21, 22]
    );
    assert_eq!(indexes(&db).await.len(), 3);
}

// ---- Fixture ----

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "actuators-test",
    steps: &[],
};

/// Tenant `acme`: trunk `prov`, interni 201 e 202, audio `ok` e `ko`, classe
/// `uscita`.
async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    provision_tenant(
        &mongo.ctx,
        TenantSlug::parse("acme").unwrap(),
        "acme",
        &EMPTY_SET,
        &[&TELEPHONY_MIGRATIONS],
    )
    .await
    .unwrap();
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    for number in ["201", "202"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    for name in ["ok", "ko"] {
        create_sound(&db, name, None, SoundOrigin::Uploaded, 1000, None)
            .await
            .unwrap();
    }
    create_class_of_service(&db, "uscita", None, &[])
        .await
        .unwrap();
    db
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn goto(kind: DestinationKind, number: &str) -> Step {
    Step::Goto(GotoStep {
        destination: to(kind, number),
    })
}

fn play(sound: &str) -> Step {
    Step::Play(PlayStep {
        sound: sound.to_string(),
    })
}

fn branch(then: Vec<Step>, else_: Vec<Step>) -> Step {
    Step::If(IfStep {
        match_: Match::All,
        conditions: vec![Condition {
            var: "caller.number".to_string(),
            op: CondOp::Exists,
            value: None,
        }],
        then,
        else_,
    })
}

fn actuator(number: &str, name: &str, steps: Vec<Step>) -> Actuator {
    Actuator {
        id: ObjectId::new(),
        number: number.to_string(),
        name: name.to_string(),
        name_lower: name.to_lowercase(),
        description: String::new(),
        enabled: true,
        allowed_extensions: Vec::new(),
        external_class: None,
        error_sound: None,
        limits: ActuatorLimits { total_s: 120 },
        steps,
        created_at: DateTime::now(),
        updated_at: DateTime::now(),
    }
}

fn gate(number: &str) -> Actuator {
    actuator(
        number,
        &format!("Cancello {number}"),
        vec![play("ok"), goto(DestinationKind::Extension, "201")],
    )
}

fn issues_of(error: TelephonyError) -> Vec<(String, String)> {
    match error {
        TelephonyError::InvalidSteps(rows) => rows
            .into_iter()
            .map(|row| (row.path, row.message))
            .collect(),
        other => panic!("atteso InvalidSteps, trovato {other:?}"),
    }
}

// ---- Numeri, CRUD, passi ----

#[tokio::test]
async fn number_conflict_both_ways() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Attuatore sul numero di un interno.
    create_extension(&db, "600", "Interno", "acme")
        .await
        .unwrap();
    assert!(matches!(
        create_actuator(&db, &gate("600")).await,
        Err(TelephonyError::AlreadyExists)
    ));
    // Interno, IVR e un secondo attuatore sul numero di un attuatore.
    create_actuator(&db, &gate("601")).await.unwrap();
    assert!(matches!(
        create_extension(&db, "601", "Interno", "acme").await,
        Err(TelephonyError::AlreadyExists)
    ));
    let mut ivr = Ivr::new(
        "menu",
        "ok",
        to(DestinationKind::Hangup, ""),
        to(DestinationKind::Hangup, ""),
    );
    ivr.number = Some("601".to_string());
    assert!(matches!(
        create_ivr(&db, &ivr).await,
        Err(TelephonyError::AlreadyExists)
    ));
    assert!(matches!(
        create_actuator(&db, &gate("601")).await,
        Err(TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn crud_roundtrip_number_immutable() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = create_actuator(&db, &gate("600")).await.unwrap();

    let stored = find_actuator(&db, &id).await.unwrap().unwrap();
    assert_eq!(stored.number, "600");
    assert_eq!(stored.name_lower, "cancello 600");
    assert_eq!(
        find_actuator_by_number(&db, "600")
            .await
            .unwrap()
            .unwrap()
            .id,
        id
    );
    assert_eq!(count_actuators(&db).await.unwrap(), 1);
    assert_eq!(list_actuators(&db).await.unwrap().len(), 1);

    // Il nome è unico senza distinzione di maiuscole.
    assert!(matches!(
        create_actuator(&db, &actuator("601", "CANCELLO 600", gate("601").steps)).await,
        Err(TelephonyError::AlreadyExists)
    ));

    let mut changed = stored.clone();
    changed.name = "Portone".to_string();
    changed.enabled = false;
    changed.steps = vec![play("ko")];
    assert!(update_actuator(&db, &changed).await.unwrap());
    let after = find_actuator(&db, &id).await.unwrap().unwrap();
    assert_eq!(after.name, "Portone");
    assert_eq!(after.name_lower, "portone");
    assert!(!after.enabled);
    assert_eq!(after.created_at, stored.created_at);

    // Il numero non si cambia.
    let mut renumbered = after.clone();
    renumbered.number = "699".to_string();
    assert!(matches!(
        update_actuator(&db, &renumbered).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Un id che non c'è.
    let mut ghost = after.clone();
    ghost.id = ObjectId::new();
    assert!(!update_actuator(&db, &ghost).await.unwrap());

    assert!(delete_actuator(&db, &id).await.unwrap());
    assert!(!delete_actuator(&db, &id).await.unwrap());
    assert!(find_actuator(&db, &id).await.unwrap().is_none());
}

#[tokio::test]
async fn invalid_steps_rows() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let bad = actuator(
        "600",
        "Rotto",
        vec![
            play("inesistente"),
            branch(vec![goto(DestinationKind::Extension, "999")], vec![]),
        ],
    );
    let rows = issues_of(create_actuator(&db, &bad).await.unwrap_err());
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].0, "steps.0.sound");
    assert_eq!(rows[1].0, "steps.1.then.0.destination");
    assert!(rows[0].1.contains("inesistente"));

    // Anche la struttura (heimdall) entra nelle righe, con quelle di telephony.
    let mixed = actuator(
        "600",
        "Misto",
        vec![
            Step::Wait(yggdrasil_wire::flow::WaitStep { seconds: 0 }),
            play("inesistente"),
        ],
    );
    let rows = issues_of(create_actuator(&db, &mixed).await.unwrap_err());
    assert!(
        rows.iter().any(|row| row.0 == "steps.0.seconds"),
        "{rows:?}"
    );
    assert!(rows.iter().any(|row| row.0 == "steps.1.sound"), "{rows:?}");

    // Audio con un nome non valido, anche dentro un ramo: una riga ciascuno.
    let hostile = actuator(
        "600",
        "Ostile",
        vec![
            play("../../etc/x"),
            branch(
                vec![Step::ReadDigits(yggdrasil_wire::flow::ReadDigitsStep {
                    var: "pin".to_string(),
                    prompt: Some("a,b".to_string()),
                    max_digits: 4,
                    timeout_s: 5,
                    terminator: None,
                })],
                vec![],
            ),
        ],
    );
    let rows = issues_of(create_actuator(&db, &hostile).await.unwrap_err());
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].0, "steps.0.sound");
    assert_eq!(rows[1].0, "steps.1.then.0.prompt");

    // L'audio d'errore deve esistere.
    let mut sound = gate("600");
    sound.error_sound = Some("sparito".to_string());
    let rows = issues_of(create_actuator(&db, &sound).await.unwrap_err());
    assert_eq!(rows[0].0, "error_sound");
    assert_eq!(count_actuators(&db).await.unwrap(), 0);
}

#[tokio::test]
async fn external_goto_requires_class() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut external = actuator(
        "600",
        "Esterno",
        vec![goto(DestinationKind::External, "0612345678")],
    );
    assert!(matches!(
        create_actuator(&db, &external).await,
        Err(TelephonyError::ExternalClassRequired)
    ));
    external.external_class = Some("manca".to_string());
    assert!(matches!(
        create_actuator(&db, &external).await,
        Err(TelephonyError::NotFound(_))
    ));
    external.external_class = Some("uscita".to_string());
    create_actuator(&db, &external).await.unwrap();
}

#[tokio::test]
async fn allowed_extensions_must_exist() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut gated = gate("600");
    gated.allowed_extensions = vec!["202".to_string(), "999".to_string()];
    assert!(matches!(
        create_actuator(&db, &gated).await,
        Err(TelephonyError::NotFound(_))
    ));
    gated.allowed_extensions = vec!["202".to_string()];
    create_actuator(&db, &gated).await.unwrap();
    // Un interno ammesso non blocca la cancellazione (non è un riferimento).
    assert!(delete_extension(&db, "202").await.unwrap());
    // Sparisce anche dall'elenco: un nuovo 202 non eredita l'accesso.
    let stored = find_actuator_by_number(&db, "600").await.unwrap().unwrap();
    assert!(stored.allowed_extensions.is_empty(), "{stored:?}");
    create_extension(&db, "202", "Nuovo", "acme").await.unwrap();
    let stored = find_actuator_by_number(&db, "600").await.unwrap().unwrap();
    assert!(stored.allowed_extensions.is_empty());
}

#[tokio::test]
async fn limit_200() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let many: Vec<Actuator> = (0..200)
        .map(|index| {
            actuator(
                &format!("7{index:03}"),
                &format!("Numero {index}"),
                vec![goto(DestinationKind::Extension, "201")],
            )
        })
        .collect();
    db.collection::<Actuator>(ACTUATORS_COLLECTION)
        .insert_many(&many)
        .await
        .unwrap();
    assert_eq!(count_actuators(&db).await.unwrap(), 200);
    assert!(matches!(
        create_actuator(&db, &gate("600")).await,
        Err(TelephonyError::LimitReached(200))
    ));
    // Una modifica non cambia il conteggio e resta ammessa.
    let mut first = many[0].clone();
    first.description = "aggiornato".to_string();
    assert!(update_actuator(&db, &first).await.unwrap());
}

#[tokio::test]
async fn in_use_sound_class_extension() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut cited = actuator(
        "600",
        "Cancello",
        vec![
            play("ok"),
            goto(DestinationKind::External, "0612345678"),
            goto(DestinationKind::Extension, "202"),
        ],
    );
    cited.external_class = Some("uscita".to_string());
    create_actuator(&db, &cited).await.unwrap();

    for result in [
        delete_sound(&db, "ok").await,
        delete_class_of_service(&db, "uscita").await,
        delete_extension(&db, "202").await,
    ] {
        match result {
            Err(TelephonyError::InUse(users)) => {
                assert!(users.contains(&"actuator 600".to_string()), "{users:?}")
            }
            other => panic!("atteso InUse, trovato {other:?}"),
        }
    }
    // L'audio d'errore conta come riferimento.
    let mut with_error = gate("601");
    with_error.error_sound = Some("ko".to_string());
    create_actuator(&db, &with_error).await.unwrap();
    assert!(matches!(
        delete_sound(&db, "ko").await,
        Err(TelephonyError::InUse(users)) if users == ["actuator 601"]
    ));
}

#[tokio::test]
async fn actuator_cited_blocks_delete() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = create_actuator(&db, &gate("600")).await.unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345",
        &to(DestinationKind::Actuator, "600"),
    )
    .await
    .unwrap();
    match delete_actuator(&db, &id).await {
        Err(TelephonyError::InUse(users)) => assert_eq!(users, ["inbound_route ufficio"]),
        other => panic!("atteso InUse, trovato {other:?}"),
    }
    // Una destinazione verso un attuatore che non c'è è rifiutata.
    assert!(matches!(
        create_inbound_route(
            &db,
            "altra",
            "prov",
            "0699999",
            &to(DestinationKind::Actuator, "699"),
        )
        .await,
        Err(TelephonyError::NotFound(_))
    ));
}

#[tokio::test]
async fn cycle_actuator_ring_group_actuator() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut cycle = gate("600");
    let id = create_actuator(&db, &cycle).await.unwrap();
    create_ring_group(
        &db,
        &RingGroup::new(
            "rg",
            vec![RingMember::Extension("201".to_string())],
            to(DestinationKind::Actuator, "600"),
        ),
    )
    .await
    .unwrap();
    // 600 → ring group → nessuna risposta → 600.
    cycle.id = id;
    cycle.steps = vec![goto(DestinationKind::RingGroup, "rg")];
    match update_actuator(&db, &cycle).await {
        Err(TelephonyError::Cycle(path)) => {
            assert_eq!(path, ["actuator 600", "ring_group rg", "actuator 600"]);
        }
        other => panic!("atteso Cycle, trovato {other:?}"),
    }
    // Un goto dentro un ramo conta come un passo automatico.
    cycle.steps = vec![branch(vec![goto(DestinationKind::RingGroup, "rg")], vec![])];
    assert!(matches!(
        update_actuator(&db, &cycle).await,
        Err(TelephonyError::Cycle(_))
    ));
    // Il giro si rifiuta anche dall'altra parte: il ring group è l'ultimo ad
    // essere scritto.
    cycle.steps = vec![goto(DestinationKind::Extension, "201")];
    assert!(update_actuator(&db, &cycle).await.unwrap());
}

// ---- Dialplan ----

struct Generated {
    text: String,
    contexts: crate::dialplan::Dialplan,
}

async fn generate(mongo: &common::TestMongo) -> Generated {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    let text = std::fs::read_to_string(config.path().join("extensions.conf")).unwrap();
    Generated {
        contexts: parse_dialplan(&text),
        text,
    }
}

/// La sezione `[name]` del dialplan.
fn section<'t>(text: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\n");
    let start = text
        .find(&header)
        .unwrap_or_else(|| panic!("manca {header}"));
    let body = &text[start + header.len()..];
    &body[..body.find("\n[").map_or(body.len(), |end| end + 1)]
}

const CONTEXT: &str = "tenant-acme-act_600";
const FIXED_ID: &str = "0123456789abcdef01234567";

/// Inserisce a mano un attuatore con l'id fisso `FIXED_ID` (gli snapshot
/// non cambiano fra un giro e l'altro).
async fn insert_fixed(db: &mongodb::Database, mut actuator: Actuator) -> Actuator {
    actuator.id = ObjectId::parse_str(FIXED_ID).unwrap();
    db.collection::<Actuator>(ACTUATORS_COLLECTION)
        .insert_one(&actuator)
        .await
        .unwrap();
    actuator
}

fn phone(number: &str, dialed: &str) -> Call {
    Call {
        number: dialed.to_string(),
        endpoint: Some(format!("acme-{number}")),
        vars: HashMap::from([("CALLERID(num)".to_string(), number.to_string())]),
        ..Call::default()
    }
}

fn step_texts(generated: &Generated, context: &str, exten: &str) -> Vec<String> {
    find_exten(&generated.contexts, context, exten)
        .unwrap_or_else(|| panic!("manca {exten} in {context}"))
        .iter()
        .map(|(_, step)| step.clone())
        .collect()
}

#[tokio::test]
async fn actuator_context_snapshot() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    insert_fixed(&db, gate("600")).await;
    let generated = generate(&mongo).await;
    insta::assert_snapshot!(section(&generated.text, CONTEXT));

    // Il numero nel context interno entra nel context.
    assert!(
        section(&generated.text, "tenant-acme-sys_internal")
            .contains(&format!("exten => 600,1,Goto({CONTEXT},s,1)")),
    );
    // `s`: il salto, la scadenza breve e Stasis con gli argomenti scritti
    // dal dialplan.
    let s = step_texts(&generated, CONTEXT, "s");
    assert!(s.iter().any(|step| step.contains("YGG_HOPS")));
    assert!(s.contains(&"Set(TIMEOUT(absolute)=3)".to_string()));
    assert!(s.contains(&format!(
        "Stasis(yggdrasil-heimdall,actuator,acme,{FIXED_ID})"
    )));
    // T e i vanno a err.
    for exten in ["T", "i"] {
        assert_eq!(step_texts(&generated, CONTEXT, exten), ["Goto(err,1)"]);
    }

    // Applicazione non connessa: err, che suona ss-noservice.
    let mut call = phone("201", "600");
    call.stasis_fails = true;
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "600",
        &call,
    );
    assert_eq!(
        outcome.stasis,
        [format!("yggdrasil-heimdall,actuator,acme,{FIXED_ID}")]
    );
    assert_eq!(outcome.played, ["ss-noservice"]);
    assert_eq!(outcome.end, End::Hangup);
}

#[tokio::test]
async fn goto_extens_one_per_distinct_destination_and_stable() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let steps = vec![
        branch(
            vec![goto(DestinationKind::Extension, "201")],
            vec![goto(DestinationKind::Extension, "202")],
        ),
        branch(vec![goto(DestinationKind::Extension, "201")], vec![]),
        goto(DestinationKind::Hangup, ""),
    ];
    insert_fixed(&db, actuator("600", "Cancello", steps)).await;
    let first = generate(&mongo).await;
    let second = generate(&mongo).await;

    let gotos = |generated: &Generated| -> Vec<String> {
        let mut names: Vec<String> = generated.contexts[CONTEXT]
            .keys()
            .filter(|name| name.starts_with('g'))
            .cloned()
            .collect();
        names.sort();
        names
    };
    let expected: Vec<String> = {
        let mut names: Vec<String> = [
            to(DestinationKind::Extension, "201"),
            to(DestinationKind::Extension, "202"),
            to(DestinationKind::Hangup, ""),
        ]
        .iter()
        .map(goto_exten)
        .collect();
        names.sort();
        names
    };
    assert_eq!(gotos(&first), expected);
    assert_eq!(gotos(&second), expected);

    // Ogni exten porta i passi di `AppTargets::steps`.
    let ext = goto_exten(&to(DestinationKind::Extension, "201"));
    assert_eq!(
        step_texts(&first, CONTEXT, &ext),
        [
            "Set(TIMEOUT(absolute)=0)",
            "Goto(tenant-acme-sys_internal,201,1)"
        ]
    );
    let hangup = goto_exten(&to(DestinationKind::Hangup, ""));
    assert_eq!(
        step_texts(&first, CONTEXT, &hangup)[1],
        "Goto(tenant-acme-sys_hangup,s,1)"
    );
    assert!(first.contexts.contains_key("tenant-acme-sys_hangup"));
}

#[tokio::test]
async fn every_goto_and_err_resets_timeout() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut external = actuator(
        "600",
        "Cancello",
        vec![
            goto(DestinationKind::Extension, "201"),
            goto(DestinationKind::External, "0612345678"),
            goto(DestinationKind::Sound, "ok"),
            goto(DestinationKind::Queue, "sales"),
        ],
    );
    external.external_class = Some("uscita".to_string());
    insert_fixed(&db, external).await;
    let generated = generate(&mongo).await;

    let extens = &generated.contexts[CONTEXT];
    let mut checked = 0;
    for (name, steps) in extens {
        if name.starts_with('g') || name == "err" {
            assert_eq!(steps[0].1, "Set(TIMEOUT(absolute)=0)", "{name}");
            checked += 1;
        }
    }
    // Quattro destinazioni più `err`.
    assert_eq!(checked, 5);
    // Una destinazione che non esiste (la coda) riaggancia.
    let queue = goto_exten(&to(DestinationKind::Queue, "sales"));
    assert_eq!(
        step_texts(&generated, CONTEXT, &queue)[1],
        "Goto(tenant-acme-sys_hangup,s,1)"
    );
    // La classe esterna passa dall'exten della destinazione.
    let external = goto_exten(&to(DestinationKind::External, "0612345678"));
    assert!(
        step_texts(&generated, CONTEXT, &external)
            .contains(&"Set(__YGG_XCLASS=uscita)".to_string())
    );
}

#[tokio::test]
async fn allowed_extensions_guard() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut gated = gate("600");
    gated.allowed_extensions = vec!["201".to_string()];
    insert_fixed(&db, gated).await;
    let generated = generate(&mongo).await;
    let internal = "tenant-acme-sys_internal";

    let allowed = run(&generated.contexts, internal, "600", &phone("201", "600"));
    assert_eq!(
        allowed.stasis,
        [format!("yggdrasil-heimdall,actuator,acme,{FIXED_ID}")]
    );
    assert!(allowed.played.is_empty());

    let other = run(&generated.contexts, internal, "600", &phone("202", "600"));
    assert!(other.stasis.is_empty(), "{other:?}");
    assert_eq!(other.played, ["ss-noservice"]);

    // Chi chiama da un trunk non è un interno: err.
    let trunk = Call {
        number: "600".to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..Call::default()
    };
    let outcome = run(&generated.contexts, internal, "600", &trunk);
    assert!(outcome.stasis.is_empty(), "{outcome:?}");

    // Il cancello vale per la chiamata diretta: una destinazione `actuator`
    // entra in `s` senza controllo.
    assert!(generated.contexts.contains_key(CONTEXT));
}

#[tokio::test]
async fn disabled_goes_straight_to_err() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut off = gate("600");
    off.enabled = false;
    insert_fixed(&db, off).await;
    let generated = generate(&mongo).await;

    assert_eq!(step_texts(&generated, CONTEXT, "s"), ["Goto(err,1)"]);
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "600",
        &phone("201", "600"),
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    assert_eq!(outcome.played, ["ss-noservice"]);
}

#[tokio::test]
async fn destination_actuator_from_inbound_route() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_actuator(&db, &gate("600")).await.unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345",
        &to(DestinationKind::Actuator, "600"),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;

    let call = Call {
        number: "0612345".to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([("CALLERID(num)".to_string(), "3331112222".to_string())]),
        stasis_fails: true,
        ..Call::default()
    };
    let outcome = run(
        &generated.contexts,
        "from-trunk-acme-prov",
        "0612345",
        &call,
    );
    assert_eq!(outcome.stasis.len(), 1, "{outcome:?}");
    assert!(outcome.stasis[0].starts_with("yggdrasil-heimdall,actuator,acme,"));
    assert_eq!(outcome.played, ["ss-noservice"]);
}

#[tokio::test]
async fn error_sound_and_no_actuators_leave_dialplan_unchanged() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let before = generate(&mongo).await;
    assert!(!before.text.contains("act_"));
    let mut with_sound = gate("600");
    with_sound.error_sound = Some("ko".to_string());
    create_actuator(&db, &with_sound).await.unwrap();
    let after = generate(&mongo).await;
    let err = step_texts(&after, CONTEXT, "err");
    assert!(err.last() == Some(&"Hangup()".to_string()));
    assert!(
        err.iter()
            .any(|step| step.starts_with("Playback(") && step.contains("/ko")),
        "{err:?}"
    );
}
