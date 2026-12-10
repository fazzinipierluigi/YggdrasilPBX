//! Comandi sulle chiamate (Fase 4, pezzo 5, Task 2; spec
//! `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`, §6.2):
//! il context d'anello del click-to-call `tenant-{slug}-sys_c2cring` e i
//! context che instradano «come l'interno» (`sys_cmd_`, `sys_cmdtr_`,
//! `sys_cmdas_`), come provati su Asterisk 22.11 nel Task 1
//! (`packaging/test/sipp/spike-call-commands/extensions.conf`).

use crate::common;

use mongodb::bson::{Document, doc};
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::{
    c2c_ring_context, cmd_context, cmdas_context, cmdtr_context, generate_config,
};
use yggdrasil_telephony::extension::{
    EXTENSIONS_COLLECTION, create_extension, create_extension_with_caller_id, set_extension_options,
};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind, TrunkGroup, create_outbound_route};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "commands-dialplan-test",
    steps: &[],
};

/// CallerID in uscita del 101.
const OUT_CID: &str = "0612345678";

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

/// Tenant `acme`: trunk `prov`, rotta `nazionali` (`_0X.`), classe `base`
/// con quella rotta; interni 100 «Mario» (senza classe) e 101 «Luigi»
/// (classe `base`, CallerID in uscita [`OUT_CID`]).
async fn acme(mongo: &common::TestMongo) -> mongodb::Database {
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
    create_class_of_service(&db, "base", None, &["nazionali".to_string()])
        .await
        .unwrap();
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_extension_with_caller_id(&db, "101", "Luigi", "acme", Some(OUT_CID))
        .await
        .unwrap();
    assert!(
        set_extension_options(&db, "101", Some("base"), 1, None, false)
            .await
            .unwrap()
    );
    db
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

fn has_section(text: &str, name: &str) -> bool {
    sections(text).iter().any(|(found, _)| found == name)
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

/// `Gosub` verso la subroutine del `Dial` di `slug`, senza timeout né
/// opzioni.
fn gosub(slug: &str, destinations: &str) -> String {
    format!("Gosub(tenant-{slug}-sys_dial,s,1({destinations},,,${{CONTEXT}},${{EXTEN}}))")
}

fn c2c_checks(slug: &str, number: &str) -> [String; 3] {
    [
        format!("exten => {number},1,Set(YGG_C2C_TO=${{FILTER(0-9*#+,${{YGG_C2C_TO}})}})"),
        "same => n,GotoIf($[${LEN(${YGG_C2C_TO})} = 0]?refuse)".to_string(),
        format!(
            "same => n,GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-sys_cmd_{number},${{YGG_C2C_TO}},1)}}]?refuse)"
        ),
    ]
}

#[tokio::test]
async fn c2c_ring_text() {
    let text = acme_dialplan().await;
    let ring = section(&text, &c2c_ring_context("acme"));
    let [first, empty, route] = c2c_checks("acme", "101");
    assert_eq!(
        exten_lines(&ring, "101"),
        [
            first,
            empty,
            route,
            format!("same => n,{}", gosub("acme", "PJSIP/acme-101")),
            "same => n,Hangup(${YGG_DIALCAUSE})".to_string(),
            "same => n(refuse),Hangup(1)".to_string(),
        ]
    );
    // Un exten per interno.
    assert!(ring.contains("exten => 100,1,"), "{ring}");
}

#[tokio::test]
async fn c2c_ring_checks_route_before_dial() {
    let text = acme_dialplan().await;
    let ring = section(&text, "tenant-acme-sys_c2cring");
    for number in ["100", "101"] {
        let lines = exten_lines(&ring, number);
        let exists = lines
            .iter()
            .position(|line| {
                line.contains(&format!(
                    "DIALPLAN_EXISTS(tenant-acme-sys_cmd_{number},${{YGG_C2C_TO}},1)"
                ))
            })
            .unwrap_or_else(|| panic!("{lines:?}"));
        let dial = lines
            .iter()
            .position(|line| line.contains("Gosub(tenant-acme-sys_dial"))
            .unwrap_or_else(|| panic!("{lines:?}"));
        assert!(exists < dial, "{lines:?}");
    }
}

#[tokio::test]
async fn c2c_ring_without_recording_options() {
    let mongo = common::start().await;
    let db = acme(&mongo).await;
    extension_fields(&db, "101", doc! { "record_mode": "inbound" }).await;
    let group = RingGroup::new(
        "vendite",
        vec![RingMember::Extension("101".to_string())],
        Destination::new(DestinationKind::Hangup, ""),
    );
    create_ring_group(&db, &group).await.unwrap();
    let text = generate(&mongo).await;
    // La chiamata diretta al 101 e lo squillo del 101 come membro registrano…
    let internal = exten_lines(&section(&text, "tenant-acme-sys_internal"), "101");
    assert!(
        internal
            .iter()
            .any(|line| line.contains("Gosub(tenant-acme-sys_recstart,")),
        "{internal:?}"
    );
    let member = section(&text, "tenant-acme-rg_vendite");
    assert!(
        member.contains("PJSIP/acme-101,,U(tenant-acme-sys_recanswer^101^"),
        "{member}"
    );
    // …lo squillo del click-to-call no: opzioni vuote.
    let ring = exten_lines(&section(&text, "tenant-acme-sys_c2cring"), "101");
    assert!(
        ring.contains(&format!("same => n,{}", gosub("acme", "PJSIP/acme-101"))),
        "{ring:?}"
    );
    for forbidden in ["recanswer", "recstart", "YGG_REC"] {
        assert!(
            !ring.iter().any(|line| line.contains(forbidden)),
            "{forbidden}: {ring:?}"
        );
    }
}

#[tokio::test]
async fn c2c_ring_with_desk_and_contacts() {
    let mongo = common::start().await;
    let db = provision(&mongo, "beta").await;
    for number in ["100", "101", "200"] {
        create_extension(&db, number, "Interno", "beta")
            .await
            .unwrap();
    }
    assert!(
        set_extension_options(&db, "100", None, 3, None, false)
            .await
            .unwrap()
    );
    assert!(
        set_extension_options(&db, "200", None, 1, None, true)
            .await
            .unwrap()
    );
    let text = generate(&mongo).await;
    let ring = section(&text, "tenant-beta-sys_c2cring");

    // 100: più telefoni e postazione occupabile.
    let lines = exten_lines(&ring, "100");
    let [first, empty, route] = c2c_checks("beta", "100");
    assert_eq!(lines[..3], [first, empty, route]);
    for expected in [
        "same => n,Set(YGG_DIAL=)",
        "same => n(contacts),Set(YGG_DIAL=${YGG_DIAL:1})",
        "same => n,Set(YGG_AT=${FILTER(0-9a-zA-Z_,${DB(ygg/beta/at/100)})})",
        "same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-beta-desk_${YGG_AT})}]?dial)",
        "same => n,Set(YGG_DIAL=${YGG_DIAL}&PJSIP/beta-${YGG_AT})",
    ] {
        assert!(
            lines.iter().any(|line| line == expected),
            "{expected}: {lines:?}"
        );
    }
    let dial = format!("same => n(dial),{}", gosub("beta", "${YGG_DIAL}"));
    let position = lines.iter().position(|line| *line == dial);
    assert_eq!(position, Some(lines.len() - 3), "{lines:?}");
    assert_eq!(
        lines[lines.len() - 2..],
        [
            "same => n,Hangup(${YGG_DIALCAUSE})".to_string(),
            "same => n(refuse),Hangup(1)".to_string(),
        ]
    );

    // 101: un telefono, postazione occupabile.
    let lines = exten_lines(&ring, "101");
    assert!(
        lines
            .iter()
            .any(|line| line == "same => n,Set(YGG_DIAL=PJSIP/beta-101)"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| *line == format!("same => n(dial),{}", gosub("beta", "${YGG_DIAL}"))),
        "{lines:?}"
    );
    // I passi dei telefoni sono quelli dello squillo dell'interno.
    let internal = exten_lines(&section(&text, "tenant-beta-sys_internal"), "101");
    // L'applicazione di ogni riga, senza `exten`/`same` e priorità.
    let app = |line: &String| {
        let rest = line.split_once(',').unwrap().1;
        rest.strip_prefix("1,").unwrap_or(rest).to_string()
    };
    let ring_steps: Vec<String> = lines[3..lines.len() - 2].iter().map(app).collect();
    let internal_steps: Vec<String> = internal.iter().map(app).collect();
    assert!(
        internal_steps
            .windows(ring_steps.len())
            .any(|window| window == ring_steps.as_slice()),
        "{ring_steps:?} in {internal_steps:?}"
    );
    // Mai cellulare, follow-me, casella vocale.
    for forbidden in ["mob_", "fm_", "VoiceMail", "vm_"] {
        assert!(!ring.contains(forbidden), "{forbidden}: {ring}");
    }
}

#[tokio::test]
async fn cmd_context_includes_outgoing() {
    let mongo = common::start().await;
    let db = acme(&mongo).await;
    create_extension(&db, "102", "Anna", "acme").await.unwrap();
    extension_fields(&db, "102", doc! { "class_of_service": "sparita" }).await;
    let text = generate(&mongo).await;
    assert_eq!(
        section(&text, &cmd_context("acme", "100")),
        "include => tenant-acme\n"
    );
    assert_eq!(
        section(&text, &cmd_context("acme", "101")),
        "include => tenant-acme-cos_base\n"
    );
    assert_eq!(
        section(&text, &cmd_context("acme", "102")),
        "include => tenant-acme-sys_internal\n"
    );
}

#[tokio::test]
async fn cmdtr_sets_caller_and_out_cid_only() {
    let text = acme_dialplan().await;
    assert_eq!(
        section(&text, &cmdtr_context("acme", "101")),
        format!(
            "exten => _[*#+0-9]!,1,Set(YGG_CALLER=101)\n\
             same => n,Set(YGG_OUT_CID={OUT_CID})\n\
             same => n,Goto(tenant-acme-sys_cmd_101,${{FILTER(0-9*#+,${{EXTEN}})}},1)\n"
        )
    );
    let body = section(&text, &cmdtr_context("acme", "100"));
    assert_eq!(
        body,
        "exten => _[*#+0-9]!,1,Set(YGG_CALLER=100)\n\
         same => n,Set(YGG_OUT_CID=)\n\
         same => n,Goto(tenant-acme-sys_cmd_100,${FILTER(0-9*#+,${EXTEN})},1)\n"
    );
    assert!(!body.contains("Set(CALLERID("), "{body}");
}

#[tokio::test]
async fn cmdas_sets_profile_then_goto() {
    let text = acme_dialplan().await;
    assert_eq!(
        section(&text, &cmdas_context("acme", "101")),
        format!(
            "exten => _[*#+0-9]!,1,Set(CALLERID(num)=101)\n\
             same => n,Set(CALLERID(name)=Luigi)\n\
             same => n,Set(YGG_OUT_CID={OUT_CID})\n\
             same => n,Set(YGG_CALLER=101)\n\
             same => n,Goto(tenant-acme-sys_cmd_101,${{FILTER(0-9*#+,${{EXTEN}})}},1)\n"
        )
    );

    // Con le registrazioni: i passi dell'occupante, prima del `Goto`.
    let mongo = common::start().await;
    let db = acme(&mongo).await;
    extension_fields(
        &db,
        "101",
        doc! { "record_mode": "outbound", "record_on_demand": true },
    )
    .await;
    let text = generate(&mongo).await;
    assert_eq!(
        section(&text, &cmdas_context("acme", "101")),
        format!(
            "exten => _[*#+0-9]!,1,Set(CALLERID(num)=101)\n\
             same => n,Set(CALLERID(name)=Luigi)\n\
             same => n,Set(YGG_OUT_CID={OUT_CID})\n\
             same => n,Set(YGG_CALLER=101)\n\
             same => n,Set(YGG_REC_OUT=101)\n\
             same => n,Set(YGG_OD=101)\n\
             same => n,Goto(tenant-acme-sys_cmd_101,${{FILTER(0-9*#+,${{EXTEN}})}},1)\n"
        )
    );
    assert_eq!(
        section(&text, &cmdas_context("acme", "100")),
        "exten => _[*#+0-9]!,1,Set(CALLERID(num)=100)\n\
         same => n,Set(CALLERID(name)=Mario)\n\
         same => n,Set(YGG_OUT_CID=)\n\
         same => n,Set(YGG_CALLER=100)\n\
         same => n,Set(YGG_REC_OUT=)\n\
         same => n,Set(YGG_OD=)\n\
         same => n,Goto(tenant-acme-sys_cmd_100,${FILTER(0-9*#+,${EXTEN})},1)\n"
    );
}

#[tokio::test]
async fn no_cmd_for_desks_or_closed() {
    let mongo = common::start().await;
    let db = acme(&mongo).await;
    // 102 «obbligatoria» senza TLS sulla piattaforma: endpoint chiuso.
    create_extension(&db, "102", "Anna", "acme").await.unwrap();
    extension_fields(&db, "102", doc! { "encryption": "obbligatoria" }).await;
    // 200 postazione.
    create_extension(&db, "200", "Postazione", "acme")
        .await
        .unwrap();
    assert!(
        set_extension_options(&db, "200", None, 1, None, true)
            .await
            .unwrap()
    );
    // `1-9`: numero che non è un identificatore (scritto a mano in MongoDB).
    create_extension(&db, "109", "Strano", "acme")
        .await
        .unwrap();
    let collection = db.collection::<Document>(EXTENSIONS_COLLECTION);
    let mut odd = collection
        .find_one(doc! { "_id": "109" })
        .await
        .unwrap()
        .unwrap();
    collection.delete_one(doc! { "_id": "109" }).await.unwrap();
    odd.insert("_id", "1-9");
    collection.insert_one(odd).await.unwrap();

    let text = generate(&mongo).await;
    for number in ["102", "200", "1-9"] {
        for context in [
            cmd_context("acme", number),
            cmdtr_context("acme", number),
            cmdas_context("acme", number),
        ] {
            assert!(!has_section(&text, &context), "{context}");
        }
    }
    let ring = section(&text, "tenant-acme-sys_c2cring");
    for number in ["102", "200", "1-9"] {
        assert!(!ring.contains(&format!("exten => {number},")), "{ring}");
    }
    // Gli altri sì.
    for number in ["100", "101"] {
        assert!(has_section(&text, &cmd_context("acme", number)), "{number}");
        assert!(ring.contains(&format!("exten => {number},1,")), "{ring}");
    }
}

#[tokio::test]
async fn tenant_without_extensions_has_c2cring() {
    let mongo = common::start().await;
    provision(&mongo, "gamma").await;
    let text = generate(&mongo).await;
    assert_eq!(section(&text, &c2c_ring_context("gamma")), "");
    assert!(
        !sections(&text)
            .iter()
            .any(|(name, _)| name.starts_with("tenant-gamma-sys_cmd")),
        "{text}"
    );
}

/// Le regole del pezzo 4 valgono anche nei context nuovi: nessun `Dial(`
/// (si passa da `sys_dial`), nessun `Hangup()` senza causa, nessuna
/// variabile ereditata nuova, nessun `UserEvent` (i marcatori li scrive il
/// server).
#[tokio::test]
async fn command_contexts_keep_stasis_rules() {
    let text = acme_dialplan().await;
    let mut seen = 0;
    for (name, body) in sections(&text) {
        let new = name == "tenant-acme-sys_c2cring" || name.starts_with("tenant-acme-sys_cmd");
        if !new {
            continue;
        }
        seen += 1;
        for forbidden in ["Dial(", "Hangup()", "Set(_", "UserEvent"] {
            assert!(!body.contains(forbidden), "{forbidden} in {name}:\n{body}");
        }
    }
    // c2cring e tre context per ciascuno dei due interni.
    assert_eq!(seen, 7);
}
