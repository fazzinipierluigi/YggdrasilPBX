//! Nome del chiamante dalla rubrica nel dialplan (Fase 3, pezzo 6, Task 5):
//! subroutine `tenant-{slug}-cnam` e un `Gosub` per ramo di destinazione
//! delle rotte in entrata, solo per i tenant con almeno un contatto e
//! `caller_name` diverso da `mai` (spec §9.2).

use crate::common;

use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::config_gen_contacts::{cnam_context, cnam_gosub};
use yggdrasil_telephony::contacts::{
    CallerNameMode, ContactFields, ContactNumber, ContactStore, ContactsSettings, NumberType,
    save_contacts_settings,
};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, create_inbound_route, set_inbound_rules,
};
use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
use yggdrasil_telephony::trunk::{create_trunk, set_trunk_limit};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "contacts-dialplan-test",
    steps: &[],
};

const TRUNK_CONTEXT: &str = "from-trunk-acme-prov";
const CNAM_CONTEXT: &str = "tenant-acme-cnam";

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

/// Tenant `acme`: trunk `prov`, interni 100 e 101, rotta `ufficio` sul DID
/// `0612345` verso l'interno 100.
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
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();
    db
}

async fn add_contact(db: &mongodb::Database) -> mongodb::bson::oid::ObjectId {
    let fields = ContactFields {
        first_name: "Mario".to_string(),
        last_name: "Rossi".to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: "+39 02 12345678".to_string(),
        }],
        ..ContactFields::default()
    };
    ContactStore::shared(db)
        .create(fields, "u1", "IT")
        .await
        .unwrap()
        .id
}

async fn set_mode(db: &mongodb::Database, caller_name: CallerNameMode) {
    save_contacts_settings(db, &ContactsSettings { caller_name })
        .await
        .unwrap();
}

/// `extensions.conf` generato in una cartella nuova, senza la riga d'intestazione
/// con l'ora della generazione.
async fn generate(mongo: &common::TestMongo) -> String {
    let dir = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, dir.path(), dir.path())
        .await
        .unwrap();
    let text = std::fs::read_to_string(dir.path().join("extensions.conf")).unwrap();
    text.lines()
        .filter(|line| !line.starts_with("; yggdrasil: generato il "))
        .map(|line| format!("{line}\n"))
        .collect()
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
fn exten(context: &str, number: &str) -> Vec<String> {
    let head = format!("exten => {number},1,");
    let mut lines = Vec::new();
    let mut inside = false;
    for line in context.lines() {
        if line.starts_with("exten => ") {
            inside = line.starts_with(&head);
        }
        if inside {
            lines.push(line.to_string());
        }
    }
    lines
}

#[tokio::test]
async fn no_contacts_no_cnam() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let before = generate(&mongo).await;
    assert!(!before.contains("cnam"), "{before}");

    // Impostazioni scritte ma rubrica vuota: testo identico.
    set_mode(&db, CallerNameMode::SeManca).await;
    assert_eq!(generate(&mongo).await, before);

    // Un contatto creato e poi cancellato: di nuovo identico.
    let id = add_contact(&db).await;
    assert_ne!(generate(&mongo).await, before);
    ContactStore::shared(&db).delete(id).await.unwrap();
    assert_eq!(generate(&mongo).await, before);
}

#[tokio::test]
async fn mode_mai_no_cnam() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let before = generate(&mongo).await;

    add_contact(&db).await;
    set_mode(&db, CallerNameMode::Mai).await;
    let text = generate(&mongo).await;
    assert_eq!(text, before);
    assert!(!text.contains("cnam"));

    set_mode(&db, CallerNameMode::Sempre).await;
    let text = generate(&mongo).await;
    assert!(text.contains(&format!("[{CNAM_CONTEXT}]")), "{text}");
}

#[tokio::test]
async fn cnam_only_with_contacts_and_mode() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Limite di canali sul trunk `prov`, rotta `any` sul trunk `alt`.
    set_trunk_limit(&db, "prov", Some(5)).await.unwrap();
    create_trunk(&db, "alt", "Altro", "sip.alt.test", 5060, "u", "p")
        .await
        .unwrap();
    create_inbound_route(
        &db,
        "tutto",
        "alt",
        "any",
        &to(DestinationKind::Extension, "101"),
    )
    .await
    .unwrap();
    add_contact(&db).await;
    let text = generate(&mongo).await;

    insta::assert_snapshot!("cnam_context", section(&text, CNAM_CONTEXT));
    insta::assert_snapshot!("cnam_route_with_limit", section(&text, TRUNK_CONTEXT));
    insta::assert_snapshot!("cnam_route_any", section(&text, "from-trunk-acme-alt"));

    // Il `Gosub` viene dopo il controllo del limite e il marcatore, prima
    // del `Dial`.
    let route = exten(section(&text, TRUNK_CONTEXT), "0612345");
    let gosub = route.iter().position(|l| l.contains("Gosub(")).unwrap();
    let limit = route.iter().position(|l| l.contains("GROUP(")).unwrap();
    let dial = route
        .iter()
        .position(|l| l.contains("-sys_dial,s,1("))
        .unwrap();
    assert!(limit < gosub && gosub + 1 == dial, "{route:#?}");
    assert!(route[gosub].ends_with("Gosub(tenant-acme-cnam,s,1(extension:100))"));
}

#[tokio::test]
async fn gosub_per_destination_branch() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for name in ["Notte", "Festivi"] {
        create_schedule(&db, name, None, &[ScheduleRule::default()])
            .await
            .unwrap();
    }
    set_inbound_rules(
        &db,
        "ufficio",
        &[
            InboundRule {
                schedule: "Notte".to_string(),
                destination: to(DestinationKind::Extension, "101"),
            },
            InboundRule {
                schedule: "Festivi".to_string(),
                destination: to(DestinationKind::Hangup, ""),
            },
        ],
    )
    .await
    .unwrap();
    add_contact(&db).await;
    let text = generate(&mongo).await;

    // Rotta: un solo `Gosub`, dopo tutti i `GotoIf` delle regole e subito
    // prima della destinazione predefinita.
    let route = exten(section(&text, TRUNK_CONTEXT), "0612345");
    let gosubs: Vec<usize> = route
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains("Gosub(tenant-acme-cnam"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(gosubs.len(), 1, "{route:#?}");
    let gosub = gosubs[0];
    let last_rule = route
        .iter()
        .rposition(|l| l.contains("GotoIf($[${YGG_SCH}=1]"))
        .unwrap();
    assert!(last_rule < gosub, "{route:#?}");
    assert!(route[gosub].ends_with("Gosub(tenant-acme-cnam,s,1(extension:100))"));
    assert!(
        route[gosub + 1]
            .ends_with("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"),
        "{route:#?}"
    );

    // Ogni regola: il `Gosub` con la propria destinazione è il primo passo.
    let rules = section(&text, "tenant-acme-in_ufficio");
    let first = exten(rules, "1");
    assert_eq!(
        first[0],
        "exten => 1,1,Gosub(tenant-acme-cnam,s,1(extension:101))"
    );
    assert!(
        first[1].ends_with("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))"),
        "{first:#?}"
    );
    let second = exten(rules, "2");
    assert_eq!(
        second[0],
        "exten => 2,1,Gosub(tenant-acme-cnam,s,1(hangup:))"
    );
    assert_eq!(
        rules.matches("Gosub(tenant-acme-cnam,").count(),
        2,
        "{rules}"
    );
    insta::assert_snapshot!("cnam_rules", rules);
}

#[test]
fn cnam_subroutine_form() {
    let text = cnam_context("acme");
    insta::assert_snapshot!("cnam_subroutine", text);
    assert!(text.starts_with("[tenant-acme-cnam]\n"), "{text}");
    assert!(!text.contains("ExecIf"), "{text}");

    let position = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("manca {needle} in {text}"))
    };
    let guard = position("GotoIf($[\"${YGG_CNAM}\" != \"\"]?out)");
    let mark = position("Set(YGG_CNAM=1)");
    let lookup = position("GotoIf($[\"${YGG_LOOKUP}\" = \"\"]?out)");
    let conn = position("Set(CURLOPT(conntimeout)=1)");
    let http = position("Set(CURLOPT(httptimeout)=1)");
    let failure = position("Set(CURLOPT(failurecodes)=400,401,403,404,500,502,503)");
    let header = position("Set(CURLOPT(httpheader)=X-Ygg-Key: ${YGG_LOOKUP_KEY})");
    let curl = position(
        "Set(R=${CURL(${YGG_LOOKUP}/cnam/acme?n=${URIENCODE(${CALLERID(num)})}&c=${URIENCODE(${CALLERID(name)})}&d=${URIENCODE(${ARG1})})})",
    );
    let empty = position("GotoIf($[${LEN(${R})} = 0]?out)");
    let name = position("Set(CALLERID(name)=${R})");
    let out = position("(out),Return()");
    let order = [
        guard, mark, lookup, conn, http, failure, header, curl, empty, name, out,
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{text}");

    // Ogni ramo esce con `Return`: tutti i salti vanno a `out`, l'ultima
    // riga è il `Return` e non ce ne sono altri.
    assert_eq!(text.matches("Return(").count(), 1, "{text}");
    assert_eq!(text.matches("GotoIf(").count(), 3, "{text}");
    assert_eq!(text.matches("?out)").count(), 3, "{text}");
    assert!(
        text.trim_end().ends_with("same => n(out),Return()"),
        "{text}"
    );
    // La guardia di canale non passa ai canali del `Dial`.
    assert!(!text.contains("_YGG_CNAM"), "{text}");

    assert_eq!(
        cnam_gosub("acme", &to(DestinationKind::Extension, "101")),
        "Gosub(tenant-acme-cnam,s,1(extension:101))"
    );
    assert_eq!(
        cnam_gosub("acme", &to(DestinationKind::RingGroup, "vendite")),
        "Gosub(tenant-acme-cnam,s,1(ring_group:vendite))"
    );
    assert_eq!(
        cnam_gosub("acme", &to(DestinationKind::VoicemailMain, "")),
        "Gosub(tenant-acme-cnam,s,1(voicemail_main:))"
    );
}

// --- Fase 3, pezzo 7, Task 4: contatti personali (spec §7.3 e §7.7) ---

/// Utente `user_id` nel tenant, legato all'interno `extension`.
async fn link(db: &mongodb::Database, extension: &str, user_id: &str) {
    db.collection::<mongodb::bson::Document>("users")
        .insert_one(mongodb::bson::doc! { "_id": user_id, "username": user_id })
        .await
        .unwrap();
    yggdrasil_telephony::contacts::personal::link_user(db, extension, Some(user_id))
        .await
        .unwrap();
}

/// Gli indici delle righe con `needle`.
fn lines_with(lines: &[String], needle: &str) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains(needle))
        .map(|(i, _)| i)
        .collect()
}

#[tokio::test]
async fn no_links_no_contacts_no_cnam() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let before = generate(&mongo).await;
    assert!(!before.contains("cnam"), "{before}");

    // Un utente senza legame non cambia nulla.
    db.collection::<mongodb::bson::Document>("users")
        .insert_one(mongodb::bson::doc! { "_id": "u100", "username": "u100" })
        .await
        .unwrap();
    assert_eq!(generate(&mongo).await, before);

    // Un legame tolto: di nuovo il testo di prima, identico.
    link(&db, "100", "u101").await;
    assert_ne!(generate(&mongo).await, before);
    yggdrasil_telephony::contacts::personal::link_user(&db, "100", None)
        .await
        .unwrap();
    assert_eq!(generate(&mongo).await, before);
}

#[tokio::test]
async fn link_alone_enables_cnam() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Nessun contatto condiviso, un interno legato.
    link(&db, "101", "u101").await;
    let text = generate(&mongo).await;
    assert!(text.contains(&format!("[{CNAM_CONTEXT}]")), "{text}");
    let subroutine = cnam_context("acme");
    assert!(text.contains(&subroutine), "{text}");
    let route = exten(section(&text, TRUNK_CONTEXT), "0612345");
    let gosubs = lines_with(&route, "Gosub(tenant-acme-cnam");
    assert_eq!(gosubs.len(), 1, "{route:#?}");
    assert!(route[gosubs[0]].ends_with("Gosub(tenant-acme-cnam,s,1(extension:100))"));
}

#[tokio::test]
async fn mode_mai_ignores_links() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let before = generate(&mongo).await;

    link(&db, "100", "u100").await;
    set_mode(&db, CallerNameMode::Mai).await;
    assert_eq!(generate(&mongo).await, before);
    // Anche con un contatto condiviso.
    add_contact(&db).await;
    assert_eq!(generate(&mongo).await, before);

    set_mode(&db, CallerNameMode::SeManca).await;
    assert!(
        generate(&mongo)
            .await
            .contains(&format!("[{CNAM_CONTEXT}]"))
    );
}

/// Rotta `ufficio` con tre regole d'orario: verso 101, verso 100 e verso il
/// ring group `vendite`; interno 100 legato.
async fn three_rules(mongo: &common::TestMongo) -> String {
    let db = tenant(mongo).await;
    let group = yggdrasil_telephony::ring_group::RingGroup::new(
        "vendite",
        vec![
            yggdrasil_telephony::ring_group::RingMember::Extension("100".to_string()),
            yggdrasil_telephony::ring_group::RingMember::Extension("101".to_string()),
        ],
        to(DestinationKind::Hangup, ""),
    );
    yggdrasil_telephony::ring_group::create_ring_group(&db, &group)
        .await
        .unwrap();
    for name in ["Notte", "Pranzo", "Festivi"] {
        create_schedule(&db, name, None, &[ScheduleRule::default()])
            .await
            .unwrap();
    }
    let rule = |schedule: &str, destination: Destination| InboundRule {
        schedule: schedule.to_string(),
        destination,
    };
    set_inbound_rules(
        &db,
        "ufficio",
        &[
            rule("Notte", to(DestinationKind::Extension, "101")),
            rule("Pranzo", to(DestinationKind::Extension, "100")),
            rule("Festivi", to(DestinationKind::RingGroup, "vendite")),
        ],
    )
    .await
    .unwrap();
    link(&db, "100", "u100").await;
    generate(mongo).await
}

#[tokio::test]
async fn gosub_in_every_destination_branch() {
    let mongo = common::start().await;
    let text = three_rules(&mongo).await;

    // Rotta: nessun `Gosub` prima dei `GotoIf` delle regole; il solo
    // `Gosub` porta la destinazione predefinita, subito prima del `Dial`.
    let route = exten(section(&text, TRUNK_CONTEXT), "0612345");
    let gosubs = lines_with(&route, "Gosub(tenant-acme-cnam");
    let rules = lines_with(&route, "GotoIf($[${YGG_SCH}=1]");
    assert_eq!(rules.len(), 3, "{route:#?}");
    assert_eq!(gosubs.len(), 1, "{route:#?}");
    assert!(rules.iter().all(|rule| *rule < gosubs[0]), "{route:#?}");
    assert!(route[gosubs[0]].ends_with("Gosub(tenant-acme-cnam,s,1(extension:100))"));
    assert!(
        route[gosubs[0] + 1]
            .ends_with("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"),
        "{route:#?}"
    );

    // Ogni ramo delle regole comincia con il `Gosub` della sua destinazione.
    let branches = section(&text, "tenant-acme-in_ufficio");
    for (position, d) in [
        ("1", "extension:101"),
        ("2", "extension:100"),
        ("3", "ring_group:vendite"),
    ] {
        let branch = exten(branches, position);
        assert_eq!(
            branch[0],
            format!("exten => {position},1,Gosub(tenant-acme-cnam,s,1({d}))"),
            "{branch:#?}"
        );
    }
}

#[tokio::test]
async fn one_lookup_per_call_path() {
    let mongo = common::start().await;
    let text = three_rules(&mongo).await;
    // Il ramo predefinito (la rotta) e ogni ramo delle regole hanno un solo
    // `Gosub`; la rotta salta ai rami prima del proprio.
    let route = exten(section(&text, TRUNK_CONTEXT), "0612345");
    assert_eq!(lines_with(&route, "Gosub(tenant-acme-cnam").len(), 1);
    let branches = section(&text, "tenant-acme-in_ufficio");
    for position in ["1", "2", "3"] {
        let branch = exten(branches, position);
        assert_eq!(
            lines_with(&branch, "Gosub(tenant-acme-cnam").len(),
            1,
            "{branch:#?}"
        );
    }
    assert_eq!(branches.matches("Gosub(tenant-acme-cnam").count(), 3);
    // Il ring group non ripete la ricerca.
    let group = section(&text, "tenant-acme-rg_vendite");
    assert!(!group.contains("cnam"), "{group}");
}

#[test]
fn cnam_subroutine_has_guard() {
    let text = cnam_context("acme");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[1],
        "exten => s,1,GotoIf($[\"${YGG_CNAM}\" != \"\"]?out)"
    );
    assert_eq!(lines[2], "same => n,Set(YGG_CNAM=1)");
    let mark = text.find("Set(YGG_CNAM=1)").unwrap();
    let header = text.find("Set(CURLOPT(httpheader)").unwrap();
    assert!(mark < header, "{text}");
    // Variabile di canale semplice: non passa ai canali del `Dial`.
    assert!(!text.contains("_YGG_CNAM"), "{text}");
    assert_eq!(text.matches("CURL(").count(), 1, "{text}");
}
