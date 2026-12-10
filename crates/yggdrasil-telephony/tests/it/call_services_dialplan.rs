//! Generazione dei servizi di chiamata (Fase 2, pezzo 4, Task 5 e 6):
//! ingresso nell'applicazione Stasis `yggdrasil-services` dai numeri dei
//! lotti di parcheggio, degli slot e dei gruppi di paging e dalle chiamate
//! dirette a un interno filtrato, rami di riserva, limiti assoluti, hint
//! degli slot e codici `*47` e `*48`, provati con l'interprete del dialplan
//! (`tests/dialplan/mod.rs`).

use crate::common;
use crate::dialplan;

use dialplan::{Call, Dialplan, End, Outcome, find_exten, parse_dialplan, run};
use mongodb::bson::doc;
use std::collections::HashMap;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::config_gen::{PARK_RETURN_EXTEN, PARK_TIMEOUT_EXTEN, PARKER_VAR};
use yggdrasil_telephony::extension::{
    MobileForward, MobileMode, create_extension, set_can_record_sounds, set_extension_options,
    set_extension_pin,
};
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::page_group::{PAGE_GROUPS_COLLECTION, PageGroup, create_page_group};
use yggdrasil_telephony::parking::{
    PARKING_LOTS_COLLECTION, ParkTimeout, ParkingLot, create_lot, find_lot, update_lot,
};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, TrunkGroup, create_inbound_route_with_class,
    create_outbound_route, set_inbound_rules,
};
use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
use yggdrasil_telephony::secretary_filter::{
    FilterExit, FilterStrategy, SECRETARY_FILTERS_COLLECTION, SecretaryFilter, create_filter,
    find_filter,
};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "call-services-dialplan-test",
    steps: &[],
};

const DID: &str = "0612345";
const CALLER: &str = "3331112222";

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn hangup() -> Destination {
    to(DestinationKind::Hangup, "")
}

/// Tenant `slug`: trunk `prov` con la rotta in entrata `ufficio` (DID
/// 0612345) verso l'IVR `menu` con la composizione diretta; interni 100
/// (classe `base`), 101 (classe `mondo`) e 102 (senza classe); lotto `auto`
/// (numero 700, slot 701-703, riserva l'interno 100); gruppo di paging
/// `magazzino` (numero 800, 60 s, solo la classe `mondo`) e `tutti`
/// (numero 801, tutte le classi).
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
        create_extension(&db, number, "Interno", slug)
            .await
            .unwrap();
    }
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    create_class_of_service(&db, "mondo", None, &[])
        .await
        .unwrap();
    set_extension_options(&db, "100", Some("base"), 1, None, false)
        .await
        .unwrap();
    set_extension_options(&db, "101", Some("mondo"), 1, None, false)
        .await
        .unwrap();
    create_sound(&db, "benvenuto", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    let mut ivr = Ivr::new("menu", "benvenuto", hangup(), hangup());
    ivr.direct_dial = true;
    create_ivr(&db, &ivr).await.unwrap();
    create_inbound_route_with_class(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Ivr, "menu"),
        None,
    )
    .await
    .unwrap();
    create_lot(
        &db,
        &ParkingLot::new("auto", "700", 701, 3, to(DestinationKind::Extension, "100")),
    )
    .await
    .unwrap();
    let mut group = PageGroup::new(
        "magazzino",
        "800",
        vec!["100".to_string(), "102".to_string()],
    );
    group.max_seconds = 60;
    group.allowed_classes = vec!["mondo".to_string()];
    create_page_group(&db, &group).await.unwrap();
    create_page_group(
        &db,
        &PageGroup::new("tutti", "801", vec!["101".to_string()]),
    )
    .await
    .unwrap();
    db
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

struct Generated {
    text: String,
    contexts: Dialplan,
    logs: String,
}

async fn generate(mongo: &common::TestMongo) -> Generated {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .finish();
    {
        let _guard = tracing::subscriber::set_default(subscriber);
        generate_config(&mongo.ctx, config.path(), data.path())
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

/// La sezione `[name]` del dialplan.
fn section<'t>(text: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\n");
    let start = text
        .find(&header)
        .unwrap_or_else(|| panic!("manca {header}"));
    let body = &text[start + header.len()..];
    &body[..body.find("\n[").map_or(body.len(), |end| end + 1)]
}

/// Context dell'endpoint degli interni di prova.
fn endpoint_context(slug: &str, number: &str) -> String {
    match number {
        "100" => format!("tenant-{slug}-cos_base"),
        "101" => format!("tenant-{slug}-cos_mondo"),
        _ => format!("tenant-{slug}"),
    }
}

/// Chiamata del telefono dell'interno `number` del tenant `slug` verso
/// `dialed`.
fn phone(slug: &str, number: &str, dialed: &str) -> Call {
    Call {
        number: dialed.to_string(),
        endpoint: Some(format!("{slug}-{number}")),
        vars: HashMap::from([("CALLERID(num)".to_string(), number.to_string())]),
        ..Call::default()
    }
}

/// La chiamata esterna che l'interno 100 trasferisce alla cieca verso
/// `dialed`: è il canale del trunk a eseguire il dialplan, nel context di
/// chi trasferisce, con `BLINDTRANSFER` scritto da Asterisk.
fn blind_transferred(dialed: &str) -> Call {
    Call {
        number: dialed.to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([
            ("CALLERID(num)".to_string(), CALLER.to_string()),
            (
                "BLINDTRANSFER".to_string(),
                "PJSIP/acme-100-00000001".to_string(),
            ),
        ]),
        ..Call::default()
    }
}

fn dial(generated: &Generated, slug: &str, from: &str, call: &Call) -> Outcome {
    run(
        &generated.contexts,
        &endpoint_context(slug, from),
        &call.number,
        call,
    )
}

fn failing(mut call: Call) -> Call {
    call.stasis_fails = true;
    call
}

#[tokio::test]
async fn lot_and_slot_enter_stasis_with_generated_args() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;

    // Chiamata diretta al numero del lotto: consultazione, slot vuoto.
    let lot = dial(&generated, "acme", "102", &phone("acme", "102", "700"));
    assert_eq!(lot.end, End::Answered, "{lot:?}");
    assert_eq!(lot.stasis, ["yggdrasil-services,park,acme,auto,,direct"]);
    assert_eq!(
        lot.vars["YGG_SERVICE_FALLBACK"],
        "tenant-acme-park_auto,fallback,1"
    );
    // Chi parcheggia è chi chiama.
    assert_eq!(lot.vars[PARKER_VAR], "102");

    // Trasferimento cieco al numero del lotto: si distingue dalla chiamata
    // diretta, e chi parcheggia è chi trasferisce.
    let transferred = dial(&generated, "acme", "100", &blind_transferred("700"));
    assert_eq!(
        transferred.stasis,
        ["yggdrasil-services,park,acme,auto,,blind"]
    );
    assert_eq!(transferred.vars[PARKER_VAR], "100");

    // Un interno compone uno slot: ripresa.
    let retrieve = dial(&generated, "acme", "102", &phone("acme", "102", "702"));
    assert_eq!(
        retrieve.stasis,
        ["yggdrasil-services,retrieve,acme,auto,702"]
    );
    assert_eq!(
        retrieve.vars["YGG_SERVICE_FALLBACK"],
        "tenant-acme-sys_svc,busy,1"
    );

    // Trasferimento cieco a uno slot: parcheggio su quello slot.
    let park_on_slot = dial(&generated, "acme", "100", &blind_transferred("702"));
    assert_eq!(
        park_on_slot.stasis,
        ["yggdrasil-services,park,acme,auto,702,blind"]
    );
    assert_eq!(park_on_slot.vars[PARKER_VAR], "100");
    assert_eq!(
        park_on_slot.vars["YGG_SERVICE_FALLBACK"],
        "tenant-acme-park_auto,fallback,1"
    );
    // L'ingresso nel parcheggio toglie `BLINDTRANSFER`.
    assert_eq!(park_on_slot.vars["BLINDTRANSFER"], "");
    assert_eq!(transferred.vars["BLINDTRANSFER"], "");

    // Paging da un interno autorizzato.
    let page = dial(&generated, "acme", "101", &phone("acme", "101", "800"));
    assert_eq!(page.stasis, ["yggdrasil-services,page,acme,magazzino"]);
    assert_eq!(
        page.vars["YGG_SERVICE_FALLBACK"],
        "tenant-acme-sys_svc,busy,1"
    );
}

/// `YGG_PARKER` è scritto solo con un interno del tenant: chi trasferisce
/// da un trunk o da un altro tenant lascia il valore vuoto.
#[tokio::test]
async fn parker_is_only_an_internal_extension() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    for transferor in ["PJSIP/acme-prov-00000002", "PJSIP/beta-100-00000003", "x"] {
        let mut call = blind_transferred("700");
        call.vars
            .insert("BLINDTRANSFER".to_string(), transferor.to_string());
        let outcome = dial(&generated, "acme", "100", &call);
        assert_eq!(
            outcome.stasis,
            ["yggdrasil-services,park,acme,auto,,blind"],
            "{transferor}"
        );
        assert_eq!(outcome.vars[PARKER_VAR], "", "{transferor}");
        let mut call = blind_transferred("701");
        call.vars
            .insert("BLINDTRANSFER".to_string(), transferor.to_string());
        let outcome = dial(&generated, "acme", "100", &call);
        assert_eq!(outcome.vars[PARKER_VAR], "", "{transferor}");
    }
}

#[tokio::test]
async fn park_fallback_goes_to_lot_reserve() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;

    for call in [
        failing(phone("acme", "102", "700")),
        failing(blind_transferred("700")),
        failing(blind_transferred("703")),
    ] {
        let from = if call.vars.contains_key("BLINDTRANSFER") {
            "100"
        } else {
            "102"
        };
        let outcome = dial(&generated, "acme", from, &call);
        assert_eq!(outcome.stasis.len(), 1, "{outcome:?}");
        // La riserva del lotto è l'interno 100.
        assert_eq!(outcome.endpoints(), ["acme-100"], "{outcome:?}");
        assert_eq!(outcome.end, End::Answered);
        // Il limite assoluto non deve chiudere la chiamata alla riserva.
        assert_eq!(outcome.vars["TIMEOUT(absolute)"], "0");
    }
}

#[tokio::test]
async fn retrieve_and_page_fallback_is_busy() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;

    let retrieve = dial(
        &generated,
        "acme",
        "102",
        &failing(phone("acme", "102", "701")),
    );
    assert_eq!(retrieve.stasis.len(), 1, "{retrieve:?}");
    assert_eq!(retrieve.end, End::Busy);
    assert!(retrieve.dials.is_empty());

    let page = dial(
        &generated,
        "acme",
        "101",
        &failing(phone("acme", "101", "800")),
    );
    assert_eq!(page.stasis.len(), 1, "{page:?}");
    assert_eq!(page.end, End::Busy);
    assert!(page.dials.is_empty());
    assert_eq!(page.vars["TIMEOUT(absolute)"], "0");
}

#[tokio::test]
async fn park_sets_absolute_timeout() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    // Timeout predefinito del lotto (120 s) + 300 s.
    let outcome = dial(&generated, "acme", "102", &phone("acme", "102", "700"));
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "420");
    let outcome = dial(&generated, "acme", "100", &blind_transferred("701"));
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "420");
    // Allo scadere Asterisk eseguirebbe `T` invece di chiudere.
    assert!(!generated.contexts["tenant-acme-park_auto"].contains_key("T"));

    let mut lot = yggdrasil_telephony::parking::find_lot(&db, "auto")
        .await
        .unwrap()
        .unwrap();
    lot.timeout_s = 600;
    yggdrasil_telephony::parking::update_lot(&db, &lot)
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    let outcome = dial(&generated, "acme", "102", &phone("acme", "102", "700"));
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "900");
}

#[tokio::test]
async fn page_sets_absolute_timeout() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    // Durata massima 60 s + 30 s; il gruppo `tutti` ha i 120 s predefiniti.
    let outcome = dial(&generated, "acme", "101", &phone("acme", "101", "800"));
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "90");
    let outcome = dial(&generated, "acme", "101", &phone("acme", "101", "801"));
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "150");
    for name in ["tenant-acme-page_magazzino", "tenant-acme-page_tutti"] {
        assert!(!generated.contexts[name].contains_key("T"), "{name}");
    }
    assert!(!generated.contexts["tenant-acme-sys_svc"].contains_key("T"));
}

#[tokio::test]
async fn each_slot_has_a_hint() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let internal = section(&generated.text, "tenant-acme-sys_internal");
    for slot in 701..=703 {
        let hint = format!("exten => {slot},hint,Custom:ygg-acme-park-{slot}\n");
        assert!(internal.contains(&hint), "{hint} in {internal}");
    }
    assert_eq!(internal.matches(",hint,Custom:ygg-acme-park-").count(), 3);
    // Il numero del lotto non è uno slot: nessun hint.
    assert!(!internal.contains("exten => 700,hint"));
}

#[tokio::test]
async fn page_refused_to_unauthorized_class() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    // `magazzino` ammette solo la classe `mondo` (101).
    for from in ["100", "102"] {
        let outcome = dial(&generated, "acme", from, &phone("acme", from, "800"));
        assert!(outcome.stasis.is_empty(), "{from}: {outcome:?}");
        assert_eq!(outcome.played, ["ss-noservice"], "{from}");
        assert_eq!(outcome.end, End::Hangup);
    }
    // `tutti` ammette ogni interno del tenant.
    for from in ["100", "101", "102"] {
        let outcome = dial(&generated, "acme", from, &phone("acme", from, "801"));
        assert_eq!(
            outcome.stasis,
            ["yggdrasil-services,page,acme,tutti"],
            "{from}"
        );
    }
}

#[tokio::test]
async fn trunk_cannot_reach_slots_or_groups() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let trunk = "from-trunk-acme-prov";
    for number in ["700", "701", "800", "801"] {
        // Un DID con quel numero non entra nel tenant: lo prende il ramo
        // «DID senza rotta» del trunk, che chiude.
        assert!(find_exten(&generated.contexts, trunk, number).is_some());
        let call = Call {
            number: number.to_string(),
            endpoint: Some("acme-prov".to_string()),
            vars: HashMap::from([("CALLERID(num)".to_string(), CALLER.to_string())]),
            ..Call::default()
        };
        let outcome = run(&generated.contexts, trunk, number, &call);
        assert!(outcome.stasis.is_empty(), "{number}: {outcome:?}");
        assert!(outcome.dials.is_empty(), "{number}: {outcome:?}");
        assert_ne!(outcome.end, End::Answered, "{number}: {outcome:?}");
        // La composizione diretta dell'IVR raggiunge solo gli interni.
        let call = Call {
            number: DID.to_string(),
            endpoint: Some("acme-prov".to_string()),
            vars: HashMap::from([("CALLERID(num)".to_string(), CALLER.to_string())]),
            inputs: vec![Some(number.to_string())],
            ..Call::default()
        };
        let outcome = run(&generated.contexts, trunk, DID, &call);
        assert!(outcome.stasis.is_empty(), "IVR {number}: {outcome:?}");
        assert!(outcome.dials.is_empty(), "IVR {number}: {outcome:?}");
    }
    // Un canale del trunk che arriva allo slot senza trasferimento non
    // riprende la chiamata parcheggiata.
    let call = Call {
        number: "701".to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..Call::default()
    };
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "701",
        &call,
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    // Un trunk che compone il numero del gruppo non annuncia.
    let call = Call {
        number: "801".to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..Call::default()
    };
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "801",
        &call,
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
}

#[tokio::test]
async fn two_tenants_never_share_contexts() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    tenant(&mongo, "beta").await;
    let generated = generate(&mongo).await;
    for slug in ["acme", "beta"] {
        let lot = dial(&generated, slug, "102", &phone(slug, "102", "700"));
        assert_eq!(
            lot.stasis,
            [format!("yggdrasil-services,park,{slug},auto,,direct")]
        );
        assert_eq!(
            lot.vars["YGG_SERVICE_FALLBACK"],
            format!("tenant-{slug}-park_auto,fallback,1")
        );
        let retrieve = dial(&generated, slug, "102", &phone(slug, "102", "701"));
        assert_eq!(
            retrieve.stasis,
            [format!("yggdrasil-services,retrieve,{slug},auto,701")]
        );
        let page = dial(&generated, slug, "101", &phone(slug, "101", "800"));
        assert_eq!(
            page.stasis,
            [format!("yggdrasil-services,page,{slug},magazzino")]
        );
        let failed = dial(&generated, slug, "102", &failing(phone(slug, "102", "700")));
        assert_eq!(failed.endpoints(), [format!("{slug}-100")]);
        let internal = section(&generated.text, &format!("tenant-{slug}-sys_internal"));
        assert!(internal.contains(&format!("exten => 701,hint,Custom:ygg-{slug}-park-701")));
    }
    // Un interno di `beta` non è un chiamante di `acme`.
    let call = phone("beta", "101", "701");
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "701",
        &call,
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    let call = phone("beta", "101", "801");
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        "801",
        &call,
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
}

#[tokio::test]
async fn references_to_deleted_things_are_skipped() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    // Documenti scritti a mano: riserva verso un interno che non c'è,
    // numeri già presi, classe autorizzata sparita.
    db.collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .insert_many([
            ParkingLot::new(
                "rotto",
                "750",
                751,
                2,
                to(DestinationKind::Extension, "999"),
            ),
            ParkingLot::new(
                "doppio",
                "760",
                101,
                2,
                to(DestinationKind::Extension, "100"),
            ),
        ])
        .await
        .unwrap();
    let mut group = PageGroup::new("orfano", "850", vec!["100".to_string()]);
    group.allowed_classes = vec!["sparita".to_string()];
    db.collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .insert_one(group)
        .await
        .unwrap();
    let generated = generate(&mongo).await;

    assert!(generated.logs.contains("rotto"), "{}", generated.logs);
    assert!(generated.logs.contains("doppio"), "{}", generated.logs);
    assert!(generated.logs.contains("sparita"), "{}", generated.logs);
    assert!(!generated.contexts.contains_key("tenant-acme-park_rotto"));
    assert!(!generated.contexts.contains_key("tenant-acme-park_doppio"));
    let internal = &generated.contexts["tenant-acme-sys_internal"];
    for number in ["750", "751", "760"] {
        assert!(!internal.contains_key(number), "{number}");
    }
    // Lo slot 101 resta l'interno.
    let outcome = dial(&generated, "acme", "102", &phone("acme", "102", "101"));
    assert_eq!(outcome.endpoints(), ["acme-101"]);
    // Senza classi autorizzate rimaste nessuno annuncia (non «tutti»).
    for from in ["100", "101", "102"] {
        let outcome = dial(&generated, "acme", from, &phone("acme", from, "850"));
        assert!(outcome.stasis.is_empty(), "{from}: {outcome:?}");
    }
    // Il lotto valido resta.
    let outcome = dial(&generated, "acme", "102", &phone("acme", "102", "700"));
    assert_eq!(
        outcome.stasis,
        ["yggdrasil-services,park,acme,auto,,direct"]
    );
}

/// La chiamata parcheggiata (dal trunk) che il runtime manda all'exten
/// `exten` del lotto `auto`, con `YGG_PARKER` = `parker` e il limite
/// assoluto ancora attivo.
fn leaving(generated: &Generated, exten: &str, parker: &str, call: Call) -> Outcome {
    let mut call = Call {
        number: exten.to_string(),
        endpoint: Some("acme-prov".to_string()),
        ..call
    };
    call.vars
        .insert("CALLERID(num)".to_string(), CALLER.to_string());
    call.vars
        .insert("TIMEOUT(absolute)".to_string(), "420".to_string());
    call.vars.insert(PARKER_VAR.to_string(), parker.to_string());
    run(&generated.contexts, "tenant-acme-park_auto", exten, &call)
}

#[tokio::test]
async fn park_timeout_goes_to_destination() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let mut lot = find_lot(&db, "auto").await.unwrap().unwrap();
    lot.on_timeout = ParkTimeout::Destination(to(DestinationKind::Extension, "101"));
    update_lot(&db, &lot).await.unwrap();
    let generated = generate(&mongo).await;
    let outcome = leaving(&generated, PARK_TIMEOUT_EXTEN, "102", Call::default());
    assert_eq!(outcome.endpoints(), ["acme-101"], "{outcome:?}");
    assert_eq!(outcome.end, End::Answered);
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "0");
}

#[tokio::test]
async fn park_timeout_returns_to_parker() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    for exten in [PARK_TIMEOUT_EXTEN, PARK_RETURN_EXTEN] {
        let outcome = leaving(&generated, exten, "102", Call::default());
        assert_eq!(outcome.endpoints(), ["acme-102"], "{exten}: {outcome:?}");
        assert_eq!(outcome.end, End::Answered);
        assert!(
            outcome.dial_args.contains(&"PJSIP/acme-102,30".to_string()),
            "{exten}: {outcome:?}"
        );
        assert_eq!(outcome.vars["TIMEOUT(absolute)"], "0", "{exten}");
    }
}

#[tokio::test]
async fn return_with_unknown_or_forged_parker_goes_to_fallback() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    tenant(&mongo, "beta").await;
    let generated = generate(&mongo).await;
    for parker in ["", "999", "102&PJSIP/beta-101", "beta-101", "${EXTEN}"] {
        let outcome = leaving(&generated, PARK_RETURN_EXTEN, parker, Call::default());
        // La riserva del lotto è l'interno 100.
        assert_eq!(outcome.endpoints(), ["acme-100"], "{parker}: {outcome:?}");
        assert_eq!(outcome.vars["TIMEOUT(absolute)"], "0", "{parker}");
    }
}

#[tokio::test]
async fn return_no_answer_goes_to_fallback() {
    let mongo = common::start().await;
    tenant(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let call = Call {
        outcomes: HashMap::from([("acme-102".to_string(), "NOANSWER".to_string())]),
        ..Call::default()
    };
    let outcome = leaving(&generated, PARK_TIMEOUT_EXTEN, "102", call);
    assert_eq!(outcome.endpoints(), ["acme-102", "acme-100"], "{outcome:?}");
    assert_eq!(outcome.end, End::Answered);
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "0");
}

#[tokio::test]
async fn timeout_to_a_deleted_destination_goes_to_fallback() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let mut lot = ParkingLot::new(
        "scaduto",
        "770",
        771,
        2,
        to(DestinationKind::Extension, "100"),
    );
    lot.on_timeout = ParkTimeout::Destination(to(DestinationKind::Extension, "999"));
    db.collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .insert_one(lot)
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    assert!(
        generated.logs.contains("uscita al timeout"),
        "{}",
        generated.logs
    );
    let call = Call {
        number: PARK_TIMEOUT_EXTEN.to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([("TIMEOUT(absolute)".to_string(), "420".to_string())]),
        ..Call::default()
    };
    let outcome = run(
        &generated.contexts,
        "tenant-acme-park_scaduto",
        PARK_TIMEOUT_EXTEN,
        &call,
    );
    assert_eq!(outcome.endpoints(), ["acme-100"], "{outcome:?}");
    assert_eq!(outcome.vars["TIMEOUT(absolute)"], "0");
}

// Filtro segretaria (Task 6): ingresso in Stasis, ramo di riserva, `*47`
// e `*48`.

/// Il tenant di [`tenant`] con gli interni 103 e 104 e il filtro attivo
/// dell'interno 102: segretarie 100 e 101, passano l'interno 103 e i
/// numeri `0698765` e `_02X.`.
async fn filtered(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
    let db = tenant(mongo, slug).await;
    for number in ["103", "104"] {
        create_extension(&db, number, "Interno", slug)
            .await
            .unwrap();
    }
    let mut filter = SecretaryFilter::new("102", vec!["100".to_string(), "101".to_string()]);
    filter.active_copy = true;
    filter.pass_extensions = vec!["103".to_string()];
    filter.pass_numbers = vec!["0698765".to_string(), "_02X.".to_string()];
    create_filter(&db, &filter).await.unwrap();
    db
}

/// Sostituisce il filtro dell'interno 102 con `change` applicato.
async fn change_filter(db: &mongodb::Database, change: impl FnOnce(&mut SecretaryFilter)) {
    let mut filter = find_filter(db, "102").await.unwrap().unwrap();
    change(&mut filter);
    db.collection::<SecretaryFilter>(SECRETARY_FILTERS_COLLECTION)
        .replace_one(doc! { "extension": "102" }, &filter)
        .await
        .unwrap();
}

/// Chiamata esterna dal trunk verso `dialed`, con il numero `caller`.
fn external(dialed: &str, caller: &str) -> Call {
    Call {
        number: dialed.to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([("CALLERID(num)".to_string(), caller.to_string())]),
        ..Call::default()
    }
}

/// Come [`blind_transferred`], con l'interno `by` che trasferisce.
fn transferred_by(by: &str, dialed: &str) -> Call {
    let mut call = blind_transferred(dialed);
    call.vars.insert(
        "BLINDTRANSFER".to_string(),
        format!("PJSIP/acme-{by}-0000000a"),
    );
    call
}

/// Fa girare `call` nel context interno di `acme`, come la raggiunge una
/// destinazione di tipo interno.
fn internal(generated: &Generated, call: &Call) -> Outcome {
    run(
        &generated.contexts,
        "tenant-acme-sys_internal",
        &call.number,
        call,
    )
}

const FILTER_STASIS: &str = "yggdrasil-services,filter,acme,102";

#[tokio::test]
async fn direct_call_to_active_filter_enters_stasis() {
    let mongo = common::start().await;
    filtered(&mongo, "acme").await;
    let generated = generate(&mongo).await;

    let outcome = dial(&generated, "acme", "104", &phone("acme", "104", "102"));
    assert_eq!(outcome.stasis, [FILTER_STASIS], "{outcome:?}");
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.vars["YGG_SERVICE_FALLBACK"],
        "tenant-acme-sf_102,fallback,1"
    );
    // Chi chiama, già normalizzato, per il runtime.
    assert_eq!(outcome.vars["YGG_SF_CALLER"], "104");
    assert_eq!(outcome.vars["YGG_SF_INTERNAL"], "1");

    // Una destinazione di tipo interno (la composizione diretta dell'IVR,
    // da fuori) passa dallo stesso filtro.
    let call = Call {
        inputs: vec![Some("102".to_string())],
        ..external(DID, "+39 333-1112222")
    };
    let outcome = run(&generated.contexts, "from-trunk-acme-prov", DID, &call);
    assert_eq!(outcome.stasis, [FILTER_STASIS], "{outcome:?}");
    assert_eq!(outcome.vars["YGG_SF_CALLER"], "+393331112222");
    assert_eq!(outcome.vars["YGG_SF_INTERNAL"], "0");

    // Il context del filtro ha le destinazioni del runtime, mai `T`.
    let context = &generated.contexts["tenant-acme-sf_102"];
    for exten in ["s", "screen", "pass", "exit", "fallback"] {
        assert!(context.contains_key(exten), "{exten}");
    }
    assert!(!context.contains_key("T"));
}

#[tokio::test]
async fn inactive_filter_rings_normally() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    // Spento da telefono: AstDB decide.
    let mut call = phone("acme", "104", "102");
    call.db
        .insert("ygg/acme/secretary/102".to_string(), "0".to_string());
    let outcome = dial(&generated, "acme", "104", &call);
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    assert_eq!(outcome.endpoints(), ["acme-102"]);

    // Copia «spento» e chiave assente: squilla; chiave a 1: filtra.
    change_filter(&db, |filter| filter.active_copy = false).await;
    let generated = generate(&mongo).await;
    let outcome = dial(&generated, "acme", "104", &phone("acme", "104", "102"));
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    assert_eq!(outcome.endpoints(), ["acme-102"]);
    let mut call = phone("acme", "104", "102");
    call.db
        .insert("ygg/acme/secretary/102".to_string(), "1".to_string());
    let outcome = dial(&generated, "acme", "104", &call);
    assert_eq!(outcome.stasis, [FILTER_STASIS]);
}

#[tokio::test]
async fn queue_and_ring_group_legs_skip_the_filter() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    create_queue(
        &db,
        "600",
        "Coda",
        QueueStrategy::RingAll,
        vec!["102".to_string()],
    )
    .await
    .unwrap();
    let group = RingGroup::new(
        "commerciale",
        vec![RingMember::Extension("102".to_string())],
        hangup(),
    );
    create_ring_group(&db, &group).await.unwrap();
    let generated = generate(&mongo).await;

    let call = phone("acme", "104", "102");
    let agent = run(&generated.contexts, "tenant-acme-sys_agent", "102", &call);
    assert!(agent.stasis.is_empty(), "{agent:?}");
    assert_eq!(agent.endpoints(), ["acme-102"]);

    let call = phone("acme", "104", "s");
    let ringing = run(
        &generated.contexts,
        "tenant-acme-rg_commerciale",
        "s",
        &call,
    );
    assert!(ringing.stasis.is_empty(), "{ringing:?}");
    assert_eq!(ringing.endpoints(), ["acme-102"]);
}

#[tokio::test]
async fn fallback_keeps_all_exceptions() {
    let mongo = common::start().await;
    filtered(&mongo, "acme").await;
    let generated = generate(&mongo).await;

    // Segretarie, interno che passa e l'interno stesso: squilla l'interno.
    for from in ["100", "101", "103", "102"] {
        let outcome = dial(
            &generated,
            "acme",
            from,
            &failing(phone("acme", from, "102")),
        );
        assert_eq!(outcome.stasis, [FILTER_STASIS], "{from}");
        assert_eq!(outcome.endpoints(), ["acme-102"], "{from}: {outcome:?}");
    }
    // Numeri che passano, esatti o pattern, anche scritti con spazi.
    for caller in ["0698765", "0212345", "02 1234-5"] {
        let outcome = internal(&generated, &failing(external("102", caller)));
        assert_eq!(outcome.endpoints(), ["acme-102"], "{caller}: {outcome:?}");
    }
    // Il numero di un interno che passa, da fuori, non passa: squillano le
    // segretarie (risponde la prima).
    let outcome = internal(&generated, &failing(external("102", "103")));
    assert_eq!(outcome.endpoints(), ["acme-100"], "{outcome:?}");
    // L'interno 103 di un altro tenant non è un interno di `acme`.
    tenant(&mongo, "beta").await;
    let generated = generate(&mongo).await;
    let outcome = internal(&generated, &failing(phone("beta", "103", "102")));
    assert_eq!(outcome.endpoints(), ["acme-100"], "{outcome:?}");
}

#[tokio::test]
async fn fallback_screens_others_then_no_answer() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let no_answer = |mut call: Call, who: &[&str]| {
        for number in who {
            call.outcomes
                .insert(format!("acme-{number}"), "NOANSWER".to_string());
        }
        call
    };

    // `ring_all`: le segretarie insieme, per il loro tempo.
    let outcome = dial(
        &generated,
        "acme",
        "104",
        &failing(phone("acme", "104", "102")),
    );
    assert_eq!(outcome.endpoints(), ["acme-100"], "{outcome:?}");
    assert_eq!(outcome.end, End::Answered);
    assert!(
        outcome
            .dial_args
            .contains(&"Local/m1@tenant-acme-sf_102&Local/m2@tenant-acme-sf_102,20".to_string()),
        "{outcome:?}"
    );
    // Il registro chiamate vede che la chiamata è filtrata.
    assert!(
        outcome
            .events
            .contains(&"YggStep,kind: screened,extension: 102".to_string()),
        "{outcome:?}"
    );
    // Nessuna risposta: `ring_target` fa squillare l'interno.
    let call = no_answer(failing(phone("acme", "104", "102")), &["100", "101"]);
    let outcome = dial(&generated, "acme", "104", &call);
    assert_eq!(
        outcome.endpoints(),
        ["acme-100", "acme-101", "acme-102"],
        "{outcome:?}"
    );
    assert_eq!(outcome.stasis.len(), 1);

    // `ordered`, 30 s ciascuna; poi riaggancio.
    change_filter(&db, |filter| {
        filter.strategy = FilterStrategy::Ordered;
        filter.ring_seconds = 30;
        filter.no_answer = FilterExit::Hangup;
    })
    .await;
    let generated = generate(&mongo).await;
    let call = no_answer(failing(phone("acme", "104", "102")), &["100"]);
    let outcome = dial(&generated, "acme", "104", &call);
    assert_eq!(outcome.endpoints(), ["acme-100", "acme-101"], "{outcome:?}");
    for leg in ["m1", "m2"] {
        let args = format!("Local/{leg}@tenant-acme-sf_102,30");
        assert!(outcome.dial_args.contains(&args), "{outcome:?}");
    }
    let call = no_answer(failing(phone("acme", "104", "102")), &["100", "101"]);
    let outcome = dial(&generated, "acme", "104", &call);
    assert_eq!(outcome.endpoints(), ["acme-100", "acme-101"], "{outcome:?}");
    assert_eq!(outcome.end, End::Hangup);

    // Una destinazione.
    change_filter(&db, |filter| {
        filter.no_answer = FilterExit::Destination(to(DestinationKind::Extension, "103"));
    })
    .await;
    let generated = generate(&mongo).await;
    let call = no_answer(failing(phone("acme", "104", "102")), &["100", "101"]);
    let outcome = dial(&generated, "acme", "104", &call);
    assert_eq!(
        outcome.endpoints(),
        ["acme-100", "acme-101", "acme-103"],
        "{outcome:?}"
    );

    // Il runtime arriva a `screen` ed `exit` con `continue`: stessi passi.
    let call = no_answer(external("screen", CALLER), &["100", "101"]);
    let outcome = run(&generated.contexts, "tenant-acme-sf_102", "screen", &call);
    assert_eq!(outcome.endpoints(), ["acme-100", "acme-101", "acme-103"]);
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sf_102",
        "exit",
        &external("exit", CALLER),
    );
    assert_eq!(outcome.endpoints(), ["acme-103"]);
}

#[tokio::test]
async fn fallback_with_no_valid_secretary_takes_the_exit() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    // Segretarie cancellate (documento scritto a mano): saltate.
    change_filter(&db, |filter| {
        filter.secretaries = vec!["998".to_string(), "101".to_string()];
    })
    .await;
    let generated = generate(&mongo).await;
    let mut call = failing(phone("acme", "104", "102"));
    call.outcomes
        .insert("acme-101".to_string(), "NOANSWER".to_string());
    let outcome = dial(&generated, "acme", "104", &call);
    assert_eq!(outcome.endpoints(), ["acme-101", "acme-102"], "{outcome:?}");

    change_filter(&db, |filter| {
        filter.secretaries = vec!["998".to_string(), "999".to_string()];
    })
    .await;
    let generated = generate(&mongo).await;
    let outcome = dial(
        &generated,
        "acme",
        "104",
        &failing(phone("acme", "104", "102")),
    );
    assert_eq!(outcome.endpoints(), ["acme-102"], "{outcome:?}");
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sf_102",
        "screen",
        &external("screen", CALLER),
    );
    assert_eq!(outcome.endpoints(), ["acme-102"], "{outcome:?}");

    // Un filtro senza il suo interno è ignorato.
    db.collection::<SecretaryFilter>(SECRETARY_FILTERS_COLLECTION)
        .insert_one(SecretaryFilter::new("555", vec!["100".to_string()]))
        .await
        .unwrap();
    let generated = generate(&mongo).await;
    assert!(!generated.contexts.contains_key("tenant-acme-sf_555"));
    assert!(generated.logs.contains("555"), "{}", generated.logs);
}

#[tokio::test]
async fn star47_toggles_only_own_filter() {
    let mongo = common::start().await;
    filtered(&mongo, "acme").await;
    let generated = generate(&mongo).await;
    let key = "ygg/acme/secretary/102";

    // Copia «attivo», chiave assente: spegne.
    let outcome = dial(&generated, "acme", "102", &phone("acme", "102", "*47"));
    assert_eq!(outcome.db[key], "0", "{outcome:?}");
    assert_eq!(outcome.played, ["de-activated"]);
    let mut call = phone("acme", "102", "*47");
    call.db.insert(key.to_string(), "0".to_string());
    let outcome = dial(&generated, "acme", "102", &call);
    assert_eq!(outcome.db[key], "1");
    assert_eq!(outcome.played, ["activated"]);

    // Un interno senza filtro, una segretaria, un altro tenant: rifiuto.
    for call in [
        phone("acme", "104", "*47"),
        phone("acme", "100", "*47"),
        phone("beta", "102", "*47"),
    ] {
        let outcome = internal(&generated, &call);
        assert!(outcome.db.is_empty(), "{outcome:?}");
        assert_eq!(outcome.played, ["ss-noservice"]);
    }
}

#[tokio::test]
async fn star48_passes_only_for_a_secretary() {
    let mongo = common::start().await;
    filtered(&mongo, "acme").await;
    let generated = generate(&mongo).await;

    // La segretaria compone o trasferisce alla cieca: squilla l'interno.
    for call in [
        phone("acme", "100", "*48102"),
        transferred_by("101", "*48102"),
    ] {
        let outcome = internal(&generated, &call);
        assert!(outcome.stasis.is_empty(), "{outcome:?}");
        assert_eq!(outcome.endpoints(), ["acme-102"], "{outcome:?}");
        // Il registro chiamate vede chi ha passato la chiamata.
        let marker = outcome
            .events
            .iter()
            .find(|event| event.contains("passed_by_secretary"))
            .unwrap_or_else(|| panic!("{outcome:?}"));
        assert!(
            marker.starts_with("YggStep,kind: passed_by_secretary,extension: 102,secretary: 10"),
            "{marker}"
        );
    }
    // Chi non è segretaria segue il filtro normale.
    for call in [
        phone("acme", "104", "*48102"),
        transferred_by("104", "*48102"),
    ] {
        let outcome = internal(&generated, &call);
        assert_eq!(outcome.stasis, [FILTER_STASIS], "{outcome:?}");
        assert!(
            !outcome
                .events
                .iter()
                .any(|event| event.contains("passed_by_secretary")),
            "{outcome:?}"
        );
    }
    // Un interno senza filtro squilla; un numero che non è un interno no.
    let outcome = internal(&generated, &phone("acme", "100", "*48104"));
    assert_eq!(outcome.endpoints(), ["acme-104"]);
    let outcome = internal(&generated, &phone("acme", "100", "*48999"));
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(outcome.played, ["ss-noservice"]);
}

#[tokio::test]
async fn star48_is_unreachable_from_trunk() {
    let mongo = common::start().await;
    filtered(&mongo, "acme").await;
    tenant(&mongo, "beta").await;
    let generated = generate(&mongo).await;
    let trunk = "from-trunk-acme-prov";
    // Un DID `*48102` prende il ramo «DID senza rotta».
    let outcome = run(
        &generated.contexts,
        trunk,
        "*48102",
        &external("*48102", CALLER),
    );
    assert!(
        outcome.stasis.is_empty() && outcome.dials.is_empty(),
        "{outcome:?}"
    );
    // La composizione diretta dell'IVR raggiunge solo gli interni.
    assert!(!generated.contexts["tenant-acme-ivr_menu"].contains_key("_*48X!"));
    // Un canale del trunk senza trasferimento, o trasferito da un altro
    // tenant, non è un interno: rifiuto.
    let mut forged = blind_transferred("*48102");
    forged.vars.insert(
        "BLINDTRANSFER".to_string(),
        "PJSIP/beta-100-0000000b".to_string(),
    );
    for call in [external("*48102", "100"), forged] {
        let outcome = internal(&generated, &call);
        assert!(outcome.stasis.is_empty(), "{outcome:?}");
        assert!(outcome.dials.is_empty(), "{outcome:?}");
        assert_eq!(outcome.played, ["ss-noservice"]);
    }
}

#[tokio::test]
async fn external_number_shaped_like_star48_is_refused() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    create_outbound_route(
        &db,
        "codice",
        1,
        "*48102",
        0,
        "",
        &TrunkGroup::single("prov"),
        Some("0699999999"),
    )
    .await
    .unwrap();
    // L'interno 102 è senza classe: la sua uscita esterna vale per tutte
    // le rotte.
    change_filter(&db, |filter| {
        filter.no_answer = FilterExit::Destination(to(DestinationKind::External, "*48102"));
    })
    .await;
    let generated = generate(&mongo).await;
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sf_102",
        "exit",
        &external("exit", CALLER),
    );
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.events,
        ["YggStep,kind: external,number: *48102,class: *,status: refused"]
    );
}

#[tokio::test]
async fn pass_flows_into_follow_me() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    let mut follow_me = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::Extension, "104"),
        ring_s: 20,
    }]);
    follow_me.active_copy = true;
    assert!(set_follow_me(&db, "102", Some(&follow_me)).await.unwrap());
    let generated = generate(&mongo).await;
    let follows = |outcome: &Outcome| {
        outcome
            .events
            .iter()
            .any(|event| event.contains("kind: follow_me"))
    };

    // Prima il filtro, poi il follow-me.
    let outcome = dial(&generated, "acme", "104", &phone("acme", "104", "102"));
    assert_eq!(outcome.stasis, [FILTER_STASIS]);
    assert!(!follows(&outcome), "{outcome:?}");
    // Il runtime manda a `pass`.
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sf_102",
        "pass",
        &external("pass", CALLER),
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    assert!(follows(&outcome), "{outcome:?}");
    // Ramo di riserva (una segretaria) e `*48`.
    let outcome = dial(
        &generated,
        "acme",
        "100",
        &failing(phone("acme", "100", "102")),
    );
    assert!(follows(&outcome), "{outcome:?}");
    let outcome = internal(&generated, &phone("acme", "100", "*48102"));
    assert!(follows(&outcome), "{outcome:?}");
}

#[tokio::test]
async fn filtered_secretary_is_not_filtered_twice() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    // La segretaria 100 ha a sua volta un filtro attivo.
    let mut own = SecretaryFilter::new("100", vec!["103".to_string()]);
    own.active_copy = true;
    create_filter(&db, &own).await.unwrap();
    let generated = generate(&mongo).await;

    // Le segretarie squillano direttamente, senza il loro filtro.
    let outcome = dial(
        &generated,
        "acme",
        "104",
        &failing(phone("acme", "104", "102")),
    );
    assert_eq!(outcome.stasis, [FILTER_STASIS], "{outcome:?}");
    assert_eq!(outcome.endpoints(), ["acme-100"]);

    // Una chiamata che lascia il filtro non lo riattraversa: `pass` ed
    // `exit` verso l'interno, e la stessa chiamata che torna all'interno.
    for exten in ["pass", "exit"] {
        let outcome = run(
            &generated.contexts,
            "tenant-acme-sf_102",
            exten,
            &external(exten, CALLER),
        );
        assert!(outcome.stasis.is_empty(), "{exten}: {outcome:?}");
        assert_eq!(outcome.endpoints(), ["acme-102"], "{exten}");
        assert_eq!(outcome.vars["YGG_FILTERED_102"], "1");
        let mut again = external("102", CALLER);
        again.vars = outcome.vars.clone();
        let outcome = internal(&generated, &again);
        assert!(outcome.stasis.is_empty(), "{exten}: {outcome:?}");
    }
    // Il segno vale solo per l'interno 102: il filtro della 100 resta.
    let mut call = external("100", CALLER);
    call.vars
        .insert("YGG_FILTERED_102".to_string(), "1".to_string());
    let outcome = internal(&generated, &call);
    assert_eq!(outcome.stasis, ["yggdrasil-services,filter,acme,100"]);
}

#[tokio::test]
async fn filter_contexts_never_overlap_another_tenant() {
    let mongo = common::start().await;
    // L'interno `sys_internal` di `acme`, filtrato, e il tenant
    // `acme-filter`: un nome comune unirebbe i loro context in Asterisk.
    let db = tenant(&mongo, "acme").await;
    create_extension(&db, "sys_internal", "Interno", "acme")
        .await
        .unwrap();
    let mut filter = SecretaryFilter::new("sys_internal", vec!["100".to_string()]);
    filter.active_copy = true;
    create_filter(&db, &filter).await.unwrap();
    tenant(&mongo, "acme-filter").await;
    // `parse_dialplan` rifiuta un context scritto due volte.
    let generated = generate(&mongo).await;
    assert!(
        generated
            .contexts
            .contains_key("tenant-acme-sf_sys_internal")
    );
    let headers: Vec<&str> = generated
        .text
        .lines()
        .filter(|line| line.starts_with('['))
        .collect();
    let unique: std::collections::HashSet<&&str> = headers.iter().collect();
    assert_eq!(unique.len(), headers.len());
    // Il context interno di `acme-filter` resta suo.
    let outcome = dial(
        &generated,
        "acme-filter",
        "102",
        &phone("acme-filter", "102", "100"),
    );
    assert_eq!(outcome.endpoints(), ["acme-filter-100"], "{outcome:?}");
    let outcome = dial(
        &generated,
        "acme",
        "102",
        &phone("acme", "102", "sys_internal"),
    );
    assert_eq!(
        outcome.stasis,
        ["yggdrasil-services,filter,acme,sys_internal"]
    );
}

/// Il tenant `slug` con almeno un'entità di ogni genere che il generatore
/// traduce in context: interni (anche postazione, con PIN, con cellulare e
/// follow-me), classi e rotte in uscita, rotta in entrata con regola oraria,
/// IVR (anche con un nome che porta il context oltre i 79 caratteri), audio,
/// ring group con un membro esterno, coda, lotto di parcheggio, gruppi di
/// paging e filtro segretaria.
async fn every_kind(mongo: &common::TestMongo, slug: &str) {
    let db = filtered(mongo, slug).await;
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
    create_class_of_service(&db, "esterna", None, &["nazionali".to_string()])
        .await
        .unwrap();
    set_extension_options(&db, "102", Some("esterna"), 1, None, false)
        .await
        .unwrap();
    let mobile = MobileForward {
        number: "0612377777".to_string(),
        mode: MobileMode::Together,
    };
    set_extension_options(&db, "103", None, 1, Some(&mobile), false)
        .await
        .unwrap();
    create_extension(&db, "200", "Postazione", slug)
        .await
        .unwrap();
    set_extension_options(&db, "200", None, 1, None, true)
        .await
        .unwrap();
    set_extension_pin(&db, slug, "100", "1234").await.unwrap();
    set_can_record_sounds(&db, "100", true).await.unwrap();
    let mut follow_me = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::External, "0612355555"),
        ring_s: 20,
    }]);
    follow_me.active_copy = true;
    assert!(set_follow_me(&db, "101", Some(&follow_me)).await.unwrap());
    create_queue(
        &db,
        "600",
        "Coda",
        QueueStrategy::RingAll,
        vec!["102".to_string()],
    )
    .await
    .unwrap();
    let mut group = RingGroup::new(
        "commerciale",
        vec![
            RingMember::Extension("102".to_string()),
            RingMember::External("0611111111".to_string()),
        ],
        hangup(),
    );
    group.external_class = Some("esterna".to_string());
    create_ring_group(&db, &group).await.unwrap();
    create_schedule(&db, "Notte", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    set_inbound_rules(
        &db,
        "ufficio",
        &[InboundRule {
            schedule: "Notte".to_string(),
            destination: to(DestinationKind::Sound, "benvenuto"),
        }],
    )
    .await
    .unwrap();
    // Nome lungo: il context supera i 79 caratteri e prende l'hash.
    let long = "a".repeat(64);
    create_ivr(&db, &Ivr::new(&long, "benvenuto", hangup(), hangup()))
        .await
        .unwrap();
    create_ring_group(
        &db,
        &RingGroup::new(
            &long,
            vec![RingMember::Extension("101".to_string())],
            hangup(),
        ),
    )
    .await
    .unwrap();
}

/// I nomi dei context (`[nome]`) del testo generato, nell'ordine.
fn context_headers(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix('[')?.strip_suffix(']'))
        .map(str::to_string)
        .collect()
}

/// Il nome senza il suffisso `-{20 cifre esadecimali}` dei nomi accorciati
/// da `context_name` (79 caratteri in tutto): il resto è l'inizio del nome
/// intero e segue le stesse regole.
fn without_hash(name: &str) -> &str {
    if name.len() == 79
        && let Some((head, hash)) = name.rsplit_once('-')
        && hash.len() == 20
        && hash.chars().all(|c| c.is_ascii_hexdigit())
    {
        return head;
    }
    name
}

/// Context che non appartengono a un tenant, scritti una volta per tutti.
const GLOBAL_CONTEXTS: [&str; 7] = [
    "global",
    "general",
    "ygg-astdb",
    "ygg-queue",
    "ygg-followme",
    "ygg-dnd",
    "ygg-trunk-group",
];

/// Ogni context di un tenant ha, dopo `tenant-{slug}-`, un suffisso senza
/// `-` (o `from-trunk-{slug}-{trunk}`, con il trunk senza `-`), quindi due
/// tenant (anche `acme` e `acme-filter`) non producono mai lo stesso nome.
/// Qui si prova che sia vero per tutti i generi di context.
#[tokio::test]
async fn context_names_never_collide_across_tenants() {
    let mongo = common::start().await;
    every_kind(&mongo, "acme").await;
    let alone = context_headers(&generate(&mongo).await.text);
    every_kind(&mongo, "acme-filter").await;
    let both = context_headers(&generate(&mongo).await.text);

    // Il testo di `acme` da solo, senza ripetizioni.
    let alone_set: std::collections::HashSet<&String> = alone.iter().collect();
    assert_eq!(alone_set.len(), alone.len(), "{alone:?}");
    // Nessun nome è scritto due volte con i due tenant: `parse_dialplan`
    // rifiuta un context ripetuto, e Asterisk li unirebbe.
    let both_set: std::collections::HashSet<&String> = both.iter().collect();
    assert_eq!(both_set.len(), both.len(), "duplicati: {both:?}");
    // I nomi nuovi sono tutti di `acme-filter`, quelli già visti di `acme`.
    assert!(alone_set.is_subset(&both_set));
    let mut mine: Vec<&String> = alone.iter().collect();
    let mut theirs: Vec<&String> = both.iter().filter(|n| !alone_set.contains(n)).collect();
    mine.retain(|name| !GLOBAL_CONTEXTS.contains(&name.as_str()));
    theirs.retain(|name| !GLOBAL_CONTEXTS.contains(&name.as_str()));
    // Gli unici context fuori dai tenant sono quelli globali elencati.
    let unexpected: Vec<&String> = alone
        .iter()
        .filter(|n| {
            !n.starts_with("tenant-")
                && !n.starts_with("from-trunk-")
                && !GLOBAL_CONTEXTS.contains(&n.as_str())
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "context globali non previsti: {unexpected:?}"
    );

    // Ogni genere di context compare per entrambi i tenant.
    let families = [
        "",
        "sys_internal",
        "cos_base",
        "sys_hotdesk",
        "sys_pin",
        "sys_agent",
        "sys_hangup",
        "sys_qall",
        "sys_qpause",
        "sys_fm",
        "sys_rec",
        "sys_codes",
        "ext_out",
        "ivr_menu",
        "rg_commerciale",
        "rga_commerciale",
        "snd_benvenuto",
        "q_600",
        "qa_600",
        "fm_101",
        "fma_101",
        "park_auto",
        "page_magazzino",
        "pga_magazzino",
        "sf_102",
        "sfs_102",
        "sfi_102",
        "sfn_102",
        "sys_sf",
        "sys_sf48",
        "sys_svc",
        "sys_svcint",
        "sys_svcring",
        "sch_Notte",
        "in_ufficio",
        "out_10",
        "mob_103",
        "as_100",
        "desk_200",
    ];
    for (slug, names) in [("acme", &mine), ("acme-filter", &theirs)] {
        for family in families {
            let wanted = if family.is_empty() {
                format!("tenant-{slug}")
            } else {
                format!("tenant-{slug}-{family}")
            };
            assert!(
                names.iter().any(|name| **name == wanted),
                "{slug}: manca {wanted} in {names:?}"
            );
        }
        assert!(
            names
                .iter()
                .any(|name| **name == format!("from-trunk-{slug}-prov")),
            "{slug}: manca il context del trunk"
        );
    }

    // Suffisso senza `-`: `{slug}-{suffisso}` di `acme` sarebbe anche
    // `acme-filter`. Ogni nome si legge con il solo slug del suo tenant.
    for (slug, names) in [("acme", &mine), ("acme-filter", &theirs)] {
        for name in names {
            let name = without_hash(name);
            if name == format!("tenant-{slug}") {
                continue;
            }
            if let Some(trunk) = name.strip_prefix(&format!("from-trunk-{slug}-")) {
                assert!(!trunk.contains('-'), "{slug}: {name}");
                continue;
            }
            let suffix = name
                .strip_prefix(&format!("tenant-{slug}-"))
                .unwrap_or_else(|| panic!("{slug}: nome fuori dal tenant: {name}"));
            assert!(!suffix.contains('-'), "{slug}: suffisso con `-` in {name}");
        }
    }
    // Il nome lungo è davvero accorciato, e resta del suo tenant.
    for (slug, names) in [("acme", &mine), ("acme-filter", &theirs)] {
        let hashed = names
            .iter()
            .filter(|name| name.len() == 79 && name.starts_with(&format!("tenant-{slug}-ivr_")))
            .count();
        assert_eq!(hashed, 1, "{slug}: {names:?}");
    }
}

#[tokio::test]
async fn pattern_shaped_entries_never_let_callers_pass() {
    let mongo = common::start().await;
    let db = filtered(&mongo, "acme").await;
    // Documento scritto a mano: voci che comincerebbero un pattern.
    change_filter(&db, |filter| {
        filter.secretaries = vec!["100".to_string(), "_1XX".to_string()];
        filter.pass_extensions = vec!["_1XX".to_string()];
        filter.no_answer = FilterExit::Hangup;
    })
    .await;
    let generated = generate(&mongo).await;
    assert!(generated.logs.contains("_1XX"), "{}", generated.logs);
    // 104 non passa: squilla la segretaria 100.
    let outcome = dial(
        &generated,
        "acme",
        "104",
        &failing(phone("acme", "104", "102")),
    );
    assert_eq!(outcome.endpoints(), ["acme-100"], "{outcome:?}");
    // `*48` da 104 segue il filtro normale.
    let outcome = internal(&generated, &phone("acme", "104", "*48102"));
    assert_eq!(outcome.stasis, [FILTER_STASIS], "{outcome:?}");
    // L'uscita non valida riaggancia.
    let outcome = run(
        &generated.contexts,
        "tenant-acme-sf_102",
        "exit",
        &external("exit", CALLER),
    );
    assert!(outcome.dials.is_empty(), "{outcome:?}");
    assert_eq!(outcome.end, End::Hangup);

    // Un'uscita esterna non valida: il filtro è ignorato, e il numero non
    // finisce nei log.
    change_filter(&db, |filter| {
        filter.no_answer = FilterExit::Destination(to(DestinationKind::External, "333 9990000"));
    })
    .await;
    let generated = generate(&mongo).await;
    assert!(!generated.contexts.contains_key("tenant-acme-sf_102"));
    assert!(generated.logs.contains("102"), "{}", generated.logs);
    assert!(!generated.logs.contains("9990000"), "{}", generated.logs);
}
