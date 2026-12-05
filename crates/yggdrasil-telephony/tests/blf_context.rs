//! Prova del BLF (Fase 3, pezzo 2, Task 1, domanda 9): un telefono che
//! manda `SUBSCRIBE` per un interno o uno slot di parcheggio riceve lo stato
//! solo se Asterisk trova l'`hint` nel context dell'endpoint (o in un
//! context che quel context include). Il test genera la configurazione di un
//! tenant di prova e, per tre endpoint (interno con classe di servizio,
//! interno senza classe, postazione), risale le righe `include =>` di
//! `extensions.conf` dal `context` dell'endpoint in `pjsip.conf`.
//!
//! Esito del Task 1: nessuno dei tre endpoint arrivava agli hint degli
//! interni (c'erano solo nel context `sys_agent`, e solo con le code), e la
//! postazione non arrivava nemmeno all'hint dello slot. Il Task 11 scrive
//! l'`hint` di ogni interno nel context interno e `subscribe_context =
//! tenant-<slug>-sys_internal` su ogni endpoint: Asterisk cerca l'hint di un
//! `SUBSCRIBE` in `subscribe_context` quando c'è, altrimenti in `context`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::{create_extension, set_extension_options};
use yggdrasil_telephony::parking::{ParkingLot, create_lot};
use yggdrasil_telephony::route::{Destination, DestinationKind};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "blf-context-test",
    steps: &[],
};

/// Context di `extensions.conf`: righe `include =>` e numeri con un `hint`.
#[derive(Default, Debug)]
struct Context {
    includes: Vec<String>,
    hints: BTreeSet<String>,
}

fn parse_dialplan(text: &str) -> BTreeMap<String, Context> {
    let mut contexts: BTreeMap<String, Context> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = Some(name.to_string());
            contexts.entry(name.to_string()).or_default();
            continue;
        }
        let Some(name) = &current else { continue };
        let context = contexts.get_mut(name).unwrap();
        if let Some(target) = line.strip_prefix("include =>") {
            context.includes.push(target.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("exten =>") {
            let mut parts = rest.trim().splitn(3, ',');
            let number = parts.next().unwrap_or_default().trim();
            if parts.next().map(str::trim) == Some("hint") {
                context.hints.insert(number.to_string());
            }
        }
    }
    contexts
}

/// Valore della chiave `key` (`context`, `subscribe_context`) dell'endpoint
/// `[endpoint]` di `pjsip.conf`; `None` se la sezione non la scrive.
fn endpoint_value(pjsip: &str, endpoint: &str, key: &str) -> Option<String> {
    let header = format!("[{endpoint}]");
    let mut inside = false;
    for line in pjsip.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == header;
            continue;
        }
        if inside
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// Numeri con un `hint` raggiungibili dal context `start` seguendo gli
/// `include` (come fa Asterisk per un `SUBSCRIBE`).
fn reachable_hints(contexts: &BTreeMap<String, Context>, start: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![start.to_string()];
    let mut hints = BTreeSet::new();
    while let Some(name) = stack.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(context) = contexts.get(&name) {
            hints.extend(context.hints.iter().cloned());
            stack.extend(context.includes.iter().cloned());
        }
    }
    hints
}

/// Tenant `blf`: interno 101 con la classe `base`, 102 senza classe,
/// postazione 103, lotto `p` (numero 7160) con lo slot 7161. Restituisce
/// `(pjsip.conf, extensions.conf)`.
async fn generate_tenant(mongo: &common::TestMongo) -> (String, String) {
    let slug = TenantSlug::parse("blf").unwrap();
    provision_tenant(&mongo.ctx, slug.clone(), "blf", &EMPTY_SET, &[&EMPTY_SET])
        .await
        .unwrap();
    let db = mongo.ctx.tenant(&slug);
    for number in ["101", "102", "103"] {
        create_extension(&db, number, "Interno", "blf")
            .await
            .unwrap();
    }
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    set_extension_options(&db, "101", Some("base"), 1, None, false)
        .await
        .unwrap();
    set_extension_options(&db, "103", None, 1, None, true)
        .await
        .unwrap();
    create_lot(
        &db,
        &ParkingLot::new(
            "p",
            "7160",
            7161,
            1,
            Destination::new(DestinationKind::Hangup, ""),
        ),
    )
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, tmp.path(), tmp.path())
        .await
        .unwrap();
    (
        std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap(),
        std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap(),
    )
}

/// Context in cui Asterisk cerca l'hint di un `SUBSCRIBE` dell'endpoint:
/// `subscribe_context`, se c'è, altrimenti `context`.
fn subscribe_start(pjsip: &str, endpoint: &str) -> String {
    endpoint_value(pjsip, endpoint, "subscribe_context")
        .or_else(|| endpoint_value(pjsip, endpoint, "context"))
        .unwrap_or_else(|| panic!("endpoint {endpoint} senza context in pjsip.conf:\n{pjsip}"))
}

/// Prima del Task 11 (osservato nel Task 1):
///
/// ```text
/// blf-101: context tenant-blf-cos_base, hint raggiungibili {"7161"}
/// blf-102: context tenant-blf, hint raggiungibili {"7161"}
/// blf-103: context tenant-blf-desk_103, hint raggiungibili {}
/// ```
///
/// Dopo: ognuno dei tre endpoint (classe, senza classe, postazione) arriva
/// agli hint degli interni e dello slot di parcheggio.
#[tokio::test]
async fn endpoint_contexts_reach_the_hints() {
    let mongo = common::start().await;
    let (pjsip, dialplan) = generate_tenant(&mongo).await;
    let contexts = parse_dialplan(&dialplan);
    for endpoint in ["blf-101", "blf-102", "blf-103"] {
        assert_eq!(
            endpoint_value(&pjsip, endpoint, "subscribe_context").as_deref(),
            Some("tenant-blf-sys_internal"),
            "{endpoint}"
        );
        let start = subscribe_start(&pjsip, endpoint);
        let hints = reachable_hints(&contexts, &start);
        eprintln!("{endpoint}: subscribe da {start}, hint raggiungibili {hints:?}");
        for number in ["101", "102", "103", "7161"] {
            assert!(
                hints.contains(number),
                "{endpoint} (da {start}) non arriva all'hint di {number}: {hints:?}"
            );
        }
    }
    // Gli hint degli interni stanno nel context interno (il tenant non ha
    // code: niente `sys_agent`).
    let internal = &contexts["tenant-blf-sys_internal"].hints;
    for number in ["101", "102", "103", "7161"] {
        assert!(internal.contains(number), "{internal:?}");
    }
    assert!(!contexts.contains_key("tenant-blf-sys_agent"));
    // La postazione (103) è un interno con il suo endpoint: il suo hint è
    // solo quello.
    assert!(
        dialplan.contains("exten => 103,hint,PJSIP/blf-103\n"),
        "{dialplan}"
    );
}
