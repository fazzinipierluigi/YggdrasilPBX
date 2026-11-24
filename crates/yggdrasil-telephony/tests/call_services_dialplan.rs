//! Generazione dei servizi di chiamata (Fase 2, pezzo 4, Task 5): ingresso
//! nell'applicazione Stasis `yggdrasil-services` dai numeri dei lotti di
//! parcheggio, degli slot e dei gruppi di paging, rami di riserva, limiti
//! assoluti e hint degli slot, provati con l'interprete del dialplan
//! (`tests/dialplan/mod.rs`).

mod common;
mod dialplan;

use dialplan::{Call, Dialplan, End, Outcome, find_exten, parse_dialplan, run};
use std::collections::HashMap;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::config_gen::{PARK_RETURN_EXTEN, PARK_TIMEOUT_EXTEN, PARKER_VAR};
use yggdrasil_telephony::extension::{create_extension, set_extension_options};
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::page_group::{PAGE_GROUPS_COLLECTION, PageGroup, create_page_group};
use yggdrasil_telephony::parking::{
    PARKING_LOTS_COLLECTION, ParkTimeout, ParkingLot, create_lot, find_lot, update_lot,
};
use yggdrasil_telephony::route::{Destination, DestinationKind, create_inbound_route_with_class};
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
    assert_eq!(lot.stasis, ["yggdrasil-services,park,acme,auto,"]);
    assert_eq!(
        lot.vars["YGG_SERVICE_FALLBACK"],
        "tenant-acme-park_auto,fallback,1"
    );

    // Trasferimento cieco al numero del lotto: stessa entrata.
    let transferred = dial(&generated, "acme", "100", &blind_transferred("700"));
    assert_eq!(transferred.stasis, ["yggdrasil-services,park,acme,auto,"]);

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
        ["yggdrasil-services,park,acme,auto,702"]
    );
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
            [format!("yggdrasil-services,park,{slug},auto,")]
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
    assert_eq!(outcome.stasis, ["yggdrasil-services,park,acme,auto,"]);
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
