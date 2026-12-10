//! Chiamate degli interni in Stasis (Fase 4, pezzo 4, Task 2; spec
//! `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`, §7):
//! la subroutine `tenant-{slug}-sys_dial` al posto di ogni `Dial()`, la
//! gamba `tenant-{slug}-sys_dleg`, la causa del `Dial` in `YGG_DIALCAUSE` e
//! i `Hangup()` che la conservano (Ruling V10 del Task 1).

use crate::common;
use crate::dialplan;

use dialplan::{Call, parse_dialplan, run};
use mongodb::bson::{Document, doc};
use std::collections::HashSet;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::{
    CALLS_APP, DIAL_CAUSE_VAR, DIAL_GUARD_S, DIALER_VAR, LEG_INHERITED_VARS, PARK_RETURN_EXTEN,
    PARK_RETURN_RING_S, PARKER_VAR, VOICEMAIL_RING_S, dial_leg_context, dial_subroutine,
    generate_config,
};
use yggdrasil_telephony::extension::{
    EXTENSIONS_COLLECTION, MobileForward, MobileMode, create_extension, set_extension_options,
};
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::parking::{ParkingLot, create_lot};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, RingStrategy, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, TrunkGroup, TrunkStrategy, create_inbound_route,
    create_outbound_route,
};
use yggdrasil_telephony::secretary_filter::{SecretaryFilter, create_filter};
use yggdrasil_telephony::trunk::{create_trunk, set_trunk_limit};
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "stasis-dialplan-test",
    steps: &[],
};

const DID: &str = "0612345";
const MOBILE: &str = "0612300000";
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

async fn extensions(db: &mongodb::Database, slug: &str, numbers: &[&str]) {
    for number in numbers {
        create_extension(db, number, "Interno", slug).await.unwrap();
    }
}

async fn extension_fields(db: &mongodb::Database, number: &str, fields: Document) {
    let result = db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! { "_id": number }, doc! { "$set": fields })
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1, "{number}");
}

/// Tenant di prova completo, uno per gruppo di funzioni che cambiano il
/// `Dial` di tutti gli interni del tenant:
/// - `acme`: trunk `prov` (senza limite), `a` (2 canali) e `b`; rotte
///   `nazionali` (`_0X.`, un trunk) e `catena` (`_1X.`, `a` poi `b`); DID
///   0612345 verso il 100; interni 100 (semplice), 101 (tre telefoni), 102
///   (cellulare insieme), 103 (casella vocale), 106 (follow-me: cellulare
///   esterno 20 s, poi il 100 per 10 s), 107 (filtro con la segretaria
///   100); ring group `tutti` (100 ed esterno), `ordine` e `memoria` (100
///   e 101; `tutti` esce con la classe `mondo`); coda 650 con il 100; lotto `auto` (700, slot 701-703);
/// - `beta`: interno 100 e postazione 200 (il 100 può occuparla);
/// - `delta`: registrazioni, il 100 «in entrata», il 101 «a richiesta», ring
///   group `vendite` con il 100;
/// - `gamma`: nessun interno.
async fn full(mongo: &common::TestMongo) {
    let db = provision(mongo, "acme").await;
    for trunk in ["prov", "a", "b"] {
        create_trunk(&db, trunk, "Provider", "sip.provider.test", 5060, "u", "p")
            .await
            .unwrap();
    }
    assert!(set_trunk_limit(&db, "a", Some(2)).await.unwrap());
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
    create_outbound_route(
        &db,
        "catena",
        20,
        "_1X.",
        0,
        "",
        &TrunkGroup {
            trunks: vec!["a".to_string(), "b".to_string()],
            strategy: TrunkStrategy::Ordered,
        },
        None,
    )
    .await
    .unwrap();
    create_class_of_service(&db, "mondo", None, &["nazionali".to_string()])
        .await
        .unwrap();
    extensions(&db, "acme", &["100", "101", "102", "103", "106", "107"]).await;
    assert!(
        set_extension_options(&db, "101", None, 3, None, false)
            .await
            .unwrap()
    );
    let cell = MobileForward {
        number: CELL.to_string(),
        mode: MobileMode::Together,
    };
    assert!(
        set_extension_options(&db, "102", None, 1, Some(&cell), false)
            .await
            .unwrap()
    );
    let mut mailbox = VoicemailBox::new("103");
    mailbox.enabled = true;
    mailbox.pin = Secret::new("4711");
    set_box(&db, &mailbox).await.unwrap();
    let follow_me = FollowMe::new(vec![
        FollowMeStep {
            destination: to(DestinationKind::External, MOBILE),
            ring_s: 20,
        },
        FollowMeStep {
            destination: to(DestinationKind::Extension, "100"),
            ring_s: 10,
        },
    ]);
    assert!(set_follow_me(&db, "106", Some(&follow_me)).await.unwrap());
    let mut filter = SecretaryFilter::new("107", vec!["100".to_string()]);
    filter.active_copy = true;
    create_filter(&db, &filter).await.unwrap();
    for (name, number, strategy, members) in [
        (
            "tutti",
            "600",
            RingStrategy::All,
            vec![
                RingMember::Extension("100".to_string()),
                RingMember::External(MOBILE.to_string()),
            ],
        ),
        (
            "ordine",
            "601",
            RingStrategy::Ordered,
            vec![
                RingMember::Extension("100".to_string()),
                RingMember::Extension("101".to_string()),
            ],
        ),
        (
            "memoria",
            "602",
            RingStrategy::Memory,
            vec![
                RingMember::Extension("100".to_string()),
                RingMember::Extension("101".to_string()),
            ],
        ),
    ] {
        let mut group = RingGroup::new(name, members, to(DestinationKind::Hangup, ""));
        group.number = Some(number.to_string());
        group.strategy = strategy;
        if name == "tutti" {
            group.external_class = Some("mondo".to_string());
        }
        create_ring_group(&db, &group).await.unwrap();
    }
    create_queue(
        &db,
        "650",
        "Vendite",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    create_lot(
        &db,
        &ParkingLot::new("auto", "700", 701, 3, to(DestinationKind::Extension, "100")),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        DID,
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();

    let db = provision(mongo, "beta").await;
    extensions(&db, "beta", &["100", "200"]).await;
    assert!(
        set_extension_options(&db, "200", None, 1, None, true)
            .await
            .unwrap()
    );

    let db = provision(mongo, "delta").await;
    extensions(&db, "delta", &["100", "101"]).await;
    extension_fields(&db, "100", doc! { "record_mode": "inbound" }).await;
    extension_fields(&db, "101", doc! { "record_on_demand": true }).await;
    let group = RingGroup::new(
        "vendite",
        vec![RingMember::Extension("100".to_string())],
        to(DestinationKind::Hangup, ""),
    );
    create_ring_group(&db, &group).await.unwrap();

    provision(mongo, "gamma").await;
}

async fn generate(mongo: &common::TestMongo) -> String {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    std::fs::read_to_string(config.path().join("extensions.conf")).unwrap()
}

async fn full_dialplan() -> String {
    let mongo = common::start().await;
    full(&mongo).await;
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
        .unwrap_or_else(|| panic!("sezione {name} assente"))
}

/// Contexts di sistema fuori dai tenant (`ygg-astdb`, `ygg-queue`…).
fn global(name: &str) -> bool {
    name.starts_with("ygg-")
}

/// Il `Gosub` verso la subroutine del tenant `slug` che oggi sarebbe
/// `Dial(destinations,timeout,options)`.
fn gosub(slug: &str, destinations: &str, timeout: &str, options: &str) -> String {
    format!(
        "Gosub(tenant-{slug}-sys_dial,s,1({destinations},{timeout},{options},${{CONTEXT}},${{EXTEN}}))"
    )
}

/// Primo passo dell'exten dell'interno `number` di acme: il controllo del
/// non disturbare (Fase 4, pezzo 6).
fn dnd_guard(number: &str) -> String {
    format!("exten => {number},1,{}\n", dnd_check("acme", number))
}

/// Il controllo del non disturbare dell'interno `number` di `slug`.
fn dnd_check(slug: &str, number: &str) -> String {
    format!("GotoIf($[\"${{DB(ygg/{slug}/dnd/{number})}}\"=\"1\"]?dnd)")
}

/// Gli argomenti di ogni `Gosub` verso una subroutine `sys_dial` del testo,
/// divisi alle virgole fuori dalle parentesi e dalle variabili.
fn dial_gosubs(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(start) = line.find("Gosub(tenant-") else {
            continue;
        };
        let rest = &line[start..];
        let Some(open) = rest.find("-sys_dial,s,1(") else {
            continue;
        };
        let inner = rest[open + "-sys_dial,s,1(".len()..]
            .strip_suffix("))")
            .unwrap_or_else(|| panic!("Gosub senza chiusura: {line}"));
        let mut args = vec![String::new()];
        let mut depth = 0i32;
        for c in inner.chars() {
            match c {
                '(' | '{' => depth += 1,
                ')' | '}' => depth -= 1,
                _ => {}
            }
            if c == ',' && depth == 0 {
                args.push(String::new());
            } else {
                args.last_mut().unwrap().push(c);
            }
        }
        assert_eq!(depth, 0, "parentesi sbilanciate: {line}");
        out.push(args);
    }
    out
}

fn expected_subroutine(slug: &str) -> String {
    format!(
        "exten => s,1,Set(YGG_SC_HANDLED=)\n\
         same => n,Set(SHARED(YGG_SC_RESULT)=)\n\
         same => n,GotoIf($[\"${{CHANNEL(channeltype)}}\"=\"Local\"]?plain)\n\
         same => n,Set(YGG_SC_DIAL=${{ARG1}})\n\
         same => n,Set(YGG_SC_TIMEOUT=${{ARG2}})\n\
         same => n,Set(YGG_SC_OPTIONS=${{ARG3}})\n\
         same => n,Set(YGG_SC_ORIGIN=${{ARG4}},${{ARG5}})\n\
         same => n,Set(TIMEOUT(absolute)={DIAL_GUARD_S})\n\
         same => n,Stasis({CALLS_APP},dial,{slug})\n\
         same => n,Set(TIMEOUT(absolute)=0)\n\
         same => n,GotoIf($[\"${{YGG_SC_HANDLED}}\"=\"1\"]?done)\n\
         same => n(plain),Dial(${{ARG1}},${{ARG2}},${{ARG3}})\n\
         same => n,Set(YGG_DIALCAUSE=${{IF($[\"${{HANGUPCAUSE}}\"=\"0\"]?:${{HANGUPCAUSE}})}})\n\
         same => n(done),Return()\n\
         exten => T,1,Set(TIMEOUT(absolute)=0)\n\
         same => n,Goto(s,plain)\n"
    )
}

#[tokio::test]
async fn dial_subroutine_text() {
    let text = full_dialplan().await;
    assert_eq!(dial_subroutine("acme"), "tenant-acme-sys_dial");
    let body = section(&text, "tenant-acme-sys_dial");
    assert_eq!(body, expected_subroutine("acme"), "{body}");
    assert!(body.contains("Stasis(yggdrasil-calls,dial,acme)"), "{body}");
    assert!(body.contains("Set(TIMEOUT(absolute)=3)"), "{body}");
    // Ogni tenant ha la sua, con il suo slug.
    assert_eq!(
        section(&text, "tenant-beta-sys_dial"),
        expected_subroutine("beta")
    );
}

#[tokio::test]
async fn dial_leg_text() {
    let text = full_dialplan().await;
    assert_eq!(dial_leg_context("acme"), "tenant-acme-sys_dleg");
    let import = |name: &str| format!("${{IMPORT(${{YGG_SC_FROM}},{name})}}");
    let mut expected = format!(
        "exten => _X.,1,Set(YGG_SC_FROM=${{FILTER(0-9.,${{EXTEN}})}})\n\
         same => n,Set(CALLERID(all)={})\n\
         same => n,Set(CALLERID(pres)={})\n",
        import("CALLERID(all)"),
        import("CALLERID(pres)"),
    );
    for name in LEG_INHERITED_VARS {
        expected.push_str(&format!(
            "same => n,ExecIf($[\"{value}\"!=\"\"]?Set(__{name}={value}))\n",
            value = import(name)
        ));
    }
    expected.push_str(&format!(
        "same => n,Set(__YGG_DIALER=${{CHANNEL(name)}})\n\
         same => n,Dial({},{},{})\n\
         same => n,Set(SHARED(YGG_SC_RESULT,${{YGG_SC_FROM}})=${{DIALSTATUS}},${{HANGUPCAUSE}})\n\
         same => n,Hangup()\n",
        import("YGG_SC_DIAL"),
        import("YGG_SC_TIMEOUT"),
        import("YGG_SC_OPTIONS"),
    ));
    let body = section(&text, "tenant-acme-sys_dleg");
    assert_eq!(body, expected, "{body}");
    assert_eq!(LEG_INHERITED_VARS.len(), 11);
}

#[tokio::test]
async fn local_channel_goes_plain() {
    let text = full_dialplan().await;
    let body = section(&text, "tenant-acme-sys_dial");
    let at = |needle: &str| {
        body.find(needle)
            .unwrap_or_else(|| panic!("{needle} assente: {body}"))
    };
    assert!(
        at("GotoIf($[\"${CHANNEL(channeltype)}\"=\"Local\"]?plain)") < at("Stasis("),
        "{body}"
    );

    // Un canale `Local` (il membro di un ring group) non entra in Stasis e
    // fa il `Dial` classico; il telefono che chiama sì, e senza server
    // connesso prosegue con il `Dial` classico.
    let contexts = parse_dialplan(&text);
    let member = run(
        &contexts,
        "tenant-acme-rg_tutti",
        "m1",
        &Call {
            number: "m1".to_string(),
            ..Call::default()
        },
    );
    assert!(member.calls.is_empty(), "{member:?}");
    assert_eq!(
        member.dial_args,
        ["PJSIP/acme-100,,U(tenant-acme-rga_tutti^100^1^0)"]
    );
    let phone = run(
        &contexts,
        "tenant-acme-sys_internal",
        "100",
        &Call {
            number: "100".to_string(),
            endpoint: Some("acme-101".to_string()),
            ..Call::default()
        },
    );
    assert_eq!(phone.calls, ["yggdrasil-calls,dial,acme"]);
    assert_eq!(phone.dial_args, ["PJSIP/acme-100"]);
}

#[tokio::test]
async fn handled_reset_each_entry() {
    let text = full_dialplan().await;
    let body = section(&text, "tenant-acme-sys_dial");
    assert_eq!(
        body.lines().next(),
        Some("exten => s,1,Set(YGG_SC_HANDLED=)"),
        "{body}"
    );
    // Anche l'esito di un `Dial` precedente, prima di ogni altro passo.
    assert_eq!(
        body.lines().nth(1),
        Some("same => n,Set(SHARED(YGG_SC_RESULT)=)"),
        "{body}"
    );
    // `YGG_SC_HANDLED` rimasta da un `Dial` precedente non salta il
    // successivo.
    let contexts = parse_dialplan(&text);
    let mut call = Call {
        number: "100".to_string(),
        endpoint: Some("acme-101".to_string()),
        ..Call::default()
    };
    call.vars
        .insert("YGG_SC_HANDLED".to_string(), "1".to_string());
    let outcome = run(&contexts, "tenant-acme-sys_internal", "100", &call);
    assert_eq!(outcome.dial_args, ["PJSIP/acme-100"]);
}

#[tokio::test]
async fn every_dial_goes_through_gosub() {
    let text = full_dialplan().await;
    let has = |context: &str, step: &str| {
        let body = section(&text, context);
        assert!(body.contains(step), "{step} assente in {context}:\n{body}");
    };
    // Interno semplice, dopo il controllo del non disturbare (pezzo 6);
    // la rotta in entrata passa dal suo exten.
    has(
        "tenant-acme-sys_internal",
        &format!(
            "{}same => n,{}\n",
            dnd_guard("100"),
            gosub("acme", "PJSIP/acme-100", "", "")
        ),
    );
    has(
        "from-trunk-acme-prov",
        "same => n,Goto(tenant-acme-sys_internal,100,1)\n",
    );
    // Contatti multipli.
    has(
        "tenant-acme-sys_internal",
        &format!("same => n,{}\n", gosub("acme", "${YGG_DIAL}", "", "")),
    );
    // Postazione: l'etichetta `(dial)` sul `Gosub`.
    has(
        "tenant-beta-sys_internal",
        &format!("same => n(dial),{}\n", gosub("beta", "${YGG_DIAL}", "", "")),
    );
    // Cellulare.
    has(
        "tenant-acme-sys_internal",
        &format!(
            "{}same => n,{}\n",
            dnd_guard("102"),
            gosub(
                "acme",
                &format!("PJSIP/acme-102&Local/{CELL}@tenant-acme-mob_102"),
                "",
                ""
            )
        ),
    );
    // Casella vocale: il tempo massimo.
    has(
        "tenant-acme-sys_internal",
        &format!(
            "{}same => n,{}\n",
            dnd_guard("103"),
            gosub("acme", "PJSIP/acme-103", &VOICEMAIL_RING_S.to_string(), "")
        ),
    );
    // Registrazioni: le opzioni del `Dial` (`A()` in `YGG_REC_DIAL`, `X` e
    // `x` in `YGG_OD_DIAL`) e la `U()` del membro.
    has(
        "tenant-delta-sys_internal",
        &format!(
            "same => n,{}\n",
            gosub(
                "delta",
                "PJSIP/delta-100",
                "",
                "${YGG_REC_DIAL}${YGG_OD_DIAL}"
            )
        ),
    );
    has(
        "tenant-delta-rg_vendite",
        &format!(
            "exten => m1,1,{}\nsame => n,{}\n",
            dnd_check("delta", "100"),
            gosub(
                "delta",
                "PJSIP/delta-100",
                "",
                "U(tenant-delta-sys_recanswer^100^beep^tenant-delta-rga_vendite^100^1^0)"
            )
        ),
    );
    // Ring group, nei tre modi, e il membro esterno.
    has(
        "tenant-acme-rg_tutti",
        &gosub(
            "acme",
            "Local/m1@tenant-acme-rg_tutti&Local/m2@tenant-acme-rg_tutti",
            "20",
            "",
        ),
    );
    has(
        "tenant-acme-rg_tutti",
        &format!(
            "exten => m1,1,{}\nsame => n,{}\n",
            dnd_check("acme", "100"),
            gosub(
                "acme",
                "PJSIP/acme-100",
                "",
                "U(tenant-acme-rga_tutti^100^1^0)"
            )
        ),
    );
    has(
        "tenant-acme-rg_tutti",
        &gosub(
            "acme",
            &format!("Local/{MOBILE}@tenant-acme-ext_out"),
            "",
            &format!("U(tenant-acme-rga_tutti^{MOBILE}^2^0)"),
        ),
    );
    for index in ["1", "2"] {
        has(
            "tenant-acme-rg_ordine",
            &gosub(
                "acme",
                &format!("Local/m{index}@tenant-acme-rg_ordine"),
                "20",
                "",
            ),
        );
    }
    has(
        "tenant-acme-rg_ordine",
        &gosub(
            "acme",
            "${YGG_DIAL}",
            "",
            "U(tenant-acme-rga_ordine^101^2^0)",
        ),
    );
    has(
        "tenant-acme-rg_memoria",
        &gosub(
            "acme",
            "Local/m${YGG_RG_I}@tenant-acme-rg_memoria",
            "20",
            "",
        ),
    );
    // Follow-me: 15 s ai telefoni, 20 s al cellulare esterno, 10 s al 100,
    // 30 s di margine per la conferma.
    has(
        "tenant-acme-fm_106",
        &gosub(
            "acme",
            "Local/phones@tenant-acme-fm_106&Local/x1@tenant-acme-fm_106&Local/x2@tenant-acme-fm_106",
            "75",
            "",
        ),
    );
    has(
        "tenant-acme-fm_106",
        &format!(
            "exten => phones,1,{}\n",
            gosub("acme", "PJSIP/acme-106", "45", "U(tenant-acme-fma_106^0^0)")
        ),
    );
    has(
        "tenant-acme-fm_106",
        &gosub(
            "acme",
            &format!("Local/{MOBILE}@tenant-acme-ext_out"),
            "20",
            "U(tenant-acme-fma_106^1^1)",
        ),
    );
    has(
        "tenant-acme-fm_106",
        &gosub("acme", "PJSIP/acme-100", "10", "U(tenant-acme-fma_106^2^0)"),
    );
    // Coda: il telefono dell'operatore.
    has(
        "tenant-acme-sys_agent",
        &format!(
            "{}same => n,{}\n",
            dnd_guard("100"),
            gosub("acme", "PJSIP/acme-100", "", "")
        ),
    );
    // Rotta semplice e rotta a catena con `b()`.
    has(
        "tenant-acme-out_10",
        &format!(
            "same => n,{}\n",
            gosub(
                "acme",
                "PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-prov",
                "",
                ""
            )
        ),
    );
    has(
        "tenant-acme-out_20",
        &format!(
            "same => n(fu1),{}\n",
            gosub(
                "acme",
                "PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-a",
                "",
                "b(ygg-trunk-group^s^1(acme_a))"
            )
        ),
    );
    has(
        "tenant-acme-out_20",
        &format!(
            "same => n(ft2),{}\n",
            gosub(
                "acme",
                "PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-b",
                "",
                ""
            )
        ),
    );
    // Filtro segretaria: le segretarie e il telefono della segretaria.
    has(
        "tenant-acme-sf_107",
        &gosub("acme", "Local/m1@tenant-acme-sf_107", "20", ""),
    );
    has(
        "tenant-acme-sf_107",
        &format!(
            "exten => m1,1,{}\nsame => n,{}\n",
            dnd_check("acme", "100"),
            gosub("acme", "PJSIP/acme-100", "", "")
        ),
    );
    // Ritorno dal parcheggio.
    has(
        "tenant-acme-park_auto",
        &gosub(
            "acme",
            &format!("Local/${{{PARKER_VAR}}}@tenant-acme-sys_svcring"),
            &PARK_RETURN_RING_S.to_string(),
            "",
        ),
    );
    assert!(
        section(&text, "tenant-acme-park_auto")
            .contains(&format!("exten => {PARK_RETURN_EXTEN},1,")),
        "{text}"
    );
}

#[tokio::test]
async fn no_bare_dial() {
    let text = full_dialplan().await;
    let mut seen = 0;
    for (name, body) in sections(&text) {
        if name.ends_with("-sys_dial") || name.ends_with("-sys_dleg") {
            assert_eq!(body.matches("Dial(").count(), 1, "{name}: {body}");
            continue;
        }
        assert!(!body.contains("Dial("), "Dial in {name}:\n{body}");
        seen += dial_gosubs(&body).len();
    }
    // I siti di `every_dial_goes_through_gosub` ci sono tutti.
    assert!(seen >= 25, "{seen}");
}

#[tokio::test]
async fn no_g_or_f_options() {
    let text = full_dialplan().await;
    let gosubs = dial_gosubs(&text);
    assert!(!gosubs.is_empty());
    for args in gosubs {
        assert_eq!(args.len(), 5, "{args:?}");
        assert_eq!(args[3], "${CONTEXT}", "{args:?}");
        assert_eq!(args[4], "${EXTEN}", "{args:?}");
        // Le lettere delle opzioni, senza variabili né argomenti fra
        // parentesi.
        let mut letters = String::new();
        let mut depth = 0i32;
        let options: Vec<char> = args[2].chars().collect();
        let mut index = 0;
        while index < options.len() {
            let c = options[index];
            if c == '$' && options.get(index + 1) == Some(&'{') {
                depth += 1;
                index += 2;
                continue;
            }
            match c {
                '(' | '{' => depth += 1,
                ')' | '}' => depth -= 1,
                _ if depth == 0 => letters.push(c),
                _ => {}
            }
            index += 1;
        }
        assert!(
            !letters.contains('g') && !letters.contains('G') && !letters.contains('F'),
            "{args:?}"
        );
    }
}

#[tokio::test]
async fn inherited_vars_complete() {
    let text = full_dialplan().await;
    let mut seen = HashSet::new();
    for (index, _) in text.match_indices("Set(_") {
        let name = text[index + "Set(".len()..]
            .trim_start_matches('_')
            .split('=')
            .next()
            .unwrap();
        // `YGG_DIALER` la scrive la gamba stessa (il canale del suo
        // `Dial`), per i canali che chiama: non viene da chi chiama.
        if name == DIALER_VAR {
            continue;
        }
        assert!(
            LEG_INHERITED_VARS.contains(&name),
            "{name} ereditata ma non importata dalla gamba"
        );
        seen.insert(name.to_string());
    }
    assert!(seen.contains("YGG_XCLASS"), "{seen:?}");
}

#[tokio::test]
async fn trunk_try_reads_dial_cause() {
    let text = full_dialplan().await;
    for (name, body) in sections(&text) {
        if name.ends_with("-sys_dial") || name.ends_with("-sys_dleg") {
            continue;
        }
        assert!(!body.contains("${HANGUPCAUSE}"), "{name}:\n{body}");
    }
    let chain = section(&text, "tenant-acme-out_20");
    for trunk in ["a", "b"] {
        assert!(
            chain.contains(&format!(
                "UserEvent(YggStep,kind: trunk_try,trunk: {trunk},status: ${{DIALSTATUS}},cause: ${{{DIAL_CAUSE_VAR}}})"
            )),
            "{chain}"
        );
    }
    assert!(chain.contains("\"${YGG_DIALCAUSE}\"=\"1\""), "{chain}");

    // Con il `Dial` classico la causa del `Dial` arriva al marcatore.
    let contexts = parse_dialplan(&text);
    let mut call = Call {
        number: "1234".to_string(),
        endpoint: Some("acme-100".to_string()),
        ..Call::default()
    };
    call.outcomes
        .insert("acme-a".to_string(), "CHANUNAVAIL/1".to_string());
    let outcome = run(&contexts, "tenant-acme-out_20", "_1X.", &call);
    assert_eq!(outcome.endpoints(), ["acme-a"]);
    assert!(
        outcome
            .events
            .contains(&"YggStep,kind: trunk_try,trunk: a,status: CHANUNAVAIL,cause: 1".to_string()),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn tenant_without_extensions_has_contexts() {
    let text = full_dialplan().await;
    assert_eq!(
        section(&text, "tenant-gamma-sys_dial"),
        expected_subroutine("gamma")
    );
    assert!(section(&text, "tenant-gamma-sys_dleg").contains("exten => _X.,1,"));
}

/// Ruling V10 del Task 1: con Stasis la causa del `Dial` non è sul canale di
/// chi chiama, e `Hangup()` risponderebbe 603.
#[tokio::test]
async fn hangup_keeps_dial_cause() {
    let text = full_dialplan().await;
    let contexts = parse_dialplan(&text);
    // Hangup handler: `(context, exten)` di ogni `hangup_handler_push`.
    let mut handlers = HashSet::new();
    for (index, _) in text.match_indices("hangup_handler_push)=") {
        let target = &text[index + "hangup_handler_push)=".len()..];
        let mut parts = target.splitn(3, ',');
        let context = parts.next().unwrap().to_string();
        let exten = parts.next().unwrap().to_string();
        handlers.insert((context, exten));
    }
    assert!(!handlers.is_empty());
    let mut kept = 0;
    let mut changed = 0;
    for (name, extens) in &contexts {
        if global(name) || name.ends_with("-sys_dleg") {
            continue;
        }
        for (exten, steps) in extens {
            for (_, app) in steps {
                if app == "Hangup()" {
                    assert!(
                        exten == "h" || handlers.contains(&(name.clone(), exten.clone())),
                        "Hangup() in {exten}@{name}"
                    );
                    kept += 1;
                }
                if app == "Hangup(${YGG_DIALCAUSE})" {
                    changed += 1;
                }
            }
        }
    }
    assert!(kept > 0 && changed > 0, "{kept} {changed}");
    // Fine della rotta in uscita, destinazione «riaggancia», fine degli
    // exten dopo il `Dial`.
    let route = section(&text, "tenant-acme-out_10");
    assert!(
        route.ends_with("same => n,Hangup(${YGG_DIALCAUSE})\n"),
        "{route}"
    );
    assert_eq!(
        section(&text, "tenant-acme-sys_hangup"),
        "exten => s,1,UserEvent(YggStep,kind: hangup)\nsame => n,Hangup(${YGG_DIALCAUSE})\n"
    );
    let group = section(&text, "tenant-acme-rg_ordine");
    assert!(
        group.contains(
            "destination: hangup,target: )\nsame => n,Goto(tenant-acme-sys_hangup,s,1)\n"
        ),
        "{group}"
    );
    assert!(
        group.contains("U(tenant-acme-rga_ordine^100^1^0),${CONTEXT},${EXTEN}))\nsame => n,Hangup(${YGG_DIALCAUSE})\n"),
        "{group}"
    );
    // Gli exten `h` restano come sono.
    assert!(
        section(&text, "from-trunk-acme-prov").contains("exten => h,1,Hangup()\n"),
        "{text}"
    );
}
