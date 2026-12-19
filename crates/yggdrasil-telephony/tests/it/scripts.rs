//! Script in telephony (spec degli script, §14.2): le destinazioni dei
//! passi `script` hanno il loro exten `g…` come i `goto`, contano nel grafo
//! (giri e catene del pezzo 3), lo script citato blocca la cancellazione
//! (`Ref::Script`, `script_users`) e uno `script_id` inesistente è una riga
//! del passo.

use crate::common;
use crate::dialplan::parse_dialplan;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_heimdall::exten::goto_exten;
use yggdrasil_heimdall::scripts::{ScriptDraft, create_script};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::actuator::{
    ACTUATORS_COLLECTION, Actuator, ActuatorLimits, create_actuator, update_actuator,
};
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::dynamic_route::{
    DynamicRoute, FlowLimits, create_dynamic_route, update_dynamic_route,
};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::references::{Ref, script_users};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_wire::flow::{GotoStep, ScriptDestination, ScriptStep, Step};
use yggdrasil_wire::scripts::Language;

static EMPTY_SET: MigrationSet = MigrationSet {
    owner: "scripts-test",
    steps: &[],
};

/// Tenant `acme`: interni 201 e 202, audio `ok`.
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
    for number in ["201", "202"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    create_sound(&db, "ok", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    db
}

/// Uno script vuoto di nome `name`: il suo id.
async fn new_script(db: &mongodb::Database, name: &str) -> ObjectId {
    let draft = ScriptDraft {
        name: name.to_string(),
        description: String::new(),
        language: Language::Javascript,
        code: "return {};".to_string(),
        network: Vec::new(),
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: vec![],
        unchecked: false,
    };
    create_script(db, &draft, "test").await.unwrap().id
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn hangup() -> Destination {
    to(DestinationKind::Hangup, "")
}

fn goto(kind: DestinationKind, number: &str) -> Step {
    Step::Goto(GotoStep {
        destination: to(kind, number),
    })
}

/// Passo `script` con le destinazioni `(chiave, destinazione)`.
fn script(id: &str, destinations: Vec<(&str, Destination)>, on_error: Option<Vec<Step>>) -> Step {
    Step::Script(ScriptStep {
        script_id: id.to_string(),
        timeout_s: 5,
        outputs: Vec::new(),
        destinations: destinations
            .into_iter()
            .map(|(key, destination)| ScriptDestination {
                key: key.to_string(),
                destination,
            })
            .collect(),
        on_error,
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

fn dynamic(name: &str, steps: Vec<Step>, fallback: Destination) -> DynamicRoute {
    DynamicRoute {
        id: ObjectId::new(),
        name: name.to_string(),
        description: String::new(),
        enabled: true,
        fallback,
        external_class: None,
        limits: FlowLimits { total_s: 120 },
        steps,
        created_at: DateTime::now(),
        updated_at: DateTime::now(),
    }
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
const FIXED_SCRIPT: &str = "6761a1b2c3d4e5f607182931";

#[tokio::test]
async fn script_destinations_get_goto_extens() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Due destinazioni dello script, una ripetuta da un `goto` e una dentro
    // `on_error`: un exten per destinazione distinta.
    let mut gate = actuator(
        "600",
        "Cancello",
        vec![
            script(
                FIXED_SCRIPT,
                vec![
                    ("amministrazione", to(DestinationKind::Extension, "201")),
                    ("chiudi", hangup()),
                ],
                Some(vec![goto(DestinationKind::Extension, "202")]),
            ),
            goto(DestinationKind::Extension, "201"),
        ],
    );
    gate.id = ObjectId::parse_str(FIXED_ID).unwrap();
    db.collection::<Actuator>(ACTUATORS_COLLECTION)
        .insert_one(&gate)
        .await
        .unwrap();

    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    let text = std::fs::read_to_string(config.path().join("extensions.conf")).unwrap();
    insta::assert_snapshot!(section(&text, CONTEXT));

    let contexts = parse_dialplan(&text);
    let mut found: Vec<String> = contexts[CONTEXT]
        .keys()
        .filter(|name| name.starts_with('g'))
        .cloned()
        .collect();
    found.sort();
    let mut expected: Vec<String> = [
        to(DestinationKind::Extension, "201"),
        to(DestinationKind::Extension, "202"),
        hangup(),
    ]
    .iter()
    .map(goto_exten)
    .collect();
    expected.sort();
    assert_eq!(found, expected);
}

#[tokio::test]
async fn cycle_through_script_destination_rejected() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = new_script(&db, "smista").await.to_hex();
    let mut gate = actuator(
        "600",
        "Cancello",
        vec![goto(DestinationKind::Extension, "201")],
    );
    gate.id = create_actuator(&db, &gate).await.unwrap();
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
    // 600 → (destinazione dello script) ring group → nessuna risposta → 600.
    gate.steps = vec![script(
        &id,
        vec![("gruppo", to(DestinationKind::RingGroup, "rg"))],
        None,
    )];
    match update_actuator(&db, &gate).await {
        Err(TelephonyError::Cycle(path)) => {
            assert_eq!(path, ["actuator 600", "ring_group rg", "actuator 600"]);
        }
        other => panic!("atteso Cycle, trovato {other:?}"),
    }
    // Anche da un `goto` dentro `on_error`.
    gate.steps = vec![script(
        &id,
        vec![],
        Some(vec![goto(DestinationKind::RingGroup, "rg")]),
    )];
    assert!(matches!(
        update_actuator(&db, &gate).await,
        Err(TelephonyError::Cycle(_))
    ));
}

#[tokio::test]
async fn chain_through_script_counts() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = new_script(&db, "smista").await.to_hex();
    create_dynamic_route(
        &db,
        &dynamic(
            "c4",
            vec![goto(DestinationKind::Extension, "201")],
            hangup(),
        ),
    )
    .await
    .unwrap();
    // c3 e c2 vanno avanti solo con una destinazione dello script.
    for (name, next) in [("c3", "c4"), ("c2", "c3")] {
        create_dynamic_route(
            &db,
            &dynamic(
                name,
                vec![script(
                    &id,
                    vec![("avanti", to(DestinationKind::DynamicRoute, next))],
                    None,
                )],
                hangup(),
            ),
        )
        .await
        .unwrap();
    }
    let mut head = dynamic(
        "c1",
        vec![goto(DestinationKind::Extension, "201")],
        hangup(),
    );
    head.id = create_dynamic_route(&db, &head).await.unwrap();
    head.steps = vec![script(
        &id,
        vec![("avanti", to(DestinationKind::DynamicRoute, "c2"))],
        None,
    )];
    match update_dynamic_route(&db, &head).await {
        Err(TelephonyError::ChainTooLong(path)) => assert_eq!(
            path,
            [
                "dynamic_route c1",
                "dynamic_route c2",
                "dynamic_route c3",
                "dynamic_route c4"
            ]
        ),
        other => panic!("atteso ChainTooLong, trovato {other:?}"),
    }
}

#[tokio::test]
async fn script_users_lists_actuator_and_route() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let used = new_script(&db, "moroso").await;
    let other = new_script(&db, "altro").await;
    // L'attuatore lo usa solo dentro `on_error` di un altro script.
    create_actuator(
        &db,
        &actuator(
            "600",
            "cancello",
            vec![script(
                &other.to_hex(),
                vec![],
                Some(vec![script(&used.to_hex(), vec![], Some(vec![]))]),
            )],
        ),
    )
    .await
    .unwrap();
    create_dynamic_route(
        &db,
        &dynamic(
            "moroso",
            vec![script(&used.to_hex(), vec![], None)],
            hangup(),
        ),
    )
    .await
    .unwrap();
    create_dynamic_route(
        &db,
        &dynamic(
            "libero",
            vec![goto(DestinationKind::Extension, "201")],
            hangup(),
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        script_users(&db, &used).await.unwrap(),
        ["actuator 600 cancello", "dynamic_route moroso"]
    );
    assert_eq!(
        script_users(&db, &other).await.unwrap(),
        ["actuator 600 cancello"]
    );
    assert!(
        script_users(&db, &ObjectId::new())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(Ref::Script(used).to_string(), format!("script {used}"));
}

#[tokio::test]
async fn missing_script_id_is_step_row() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let missing = ObjectId::new().to_hex();
    let error = create_actuator(
        &db,
        &actuator(
            "600",
            "Cancello",
            vec![
                script(&missing, vec![], Some(vec![script("zzz", vec![], None)])),
                goto(DestinationKind::Extension, "201"),
            ],
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(
        issues_of(error),
        [
            (
                "steps.0.script_id".to_string(),
                format!("lo script '{missing}' non esiste")
            ),
            (
                "steps.0.on_error.0.script_id".to_string(),
                "identificatore dello script non valido".to_string()
            ),
        ]
    );
    // Lo stesso per un instradamento, anche per una destinazione dello
    // script che non esiste.
    let error = create_dynamic_route(
        &db,
        &dynamic(
            "moroso",
            vec![script(
                &missing,
                vec![("coda", to(DestinationKind::Queue, "500"))],
                None,
            )],
            hangup(),
        ),
    )
    .await
    .unwrap_err();
    let rows = issues_of(error);
    assert_eq!(
        rows[0],
        (
            "steps.0.script_id".to_string(),
            format!("lo script '{missing}' non esiste")
        )
    );
    assert_eq!(rows[1].0, "steps.0.destinations.0.destination");
    assert_eq!(rows.len(), 2, "{rows:?}");
}
