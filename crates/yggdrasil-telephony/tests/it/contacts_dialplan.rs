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
    let dial = route.iter().position(|l| l.contains("Dial(")).unwrap();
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
        route[gosub + 1].ends_with("Dial(PJSIP/acme-100)"),
        "{route:#?}"
    );

    // Ogni regola: il `Gosub` con la propria destinazione è il primo passo.
    let rules = section(&text, "tenant-acme-in_ufficio");
    let first = exten(rules, "1");
    assert_eq!(
        first[0],
        "exten => 1,1,Gosub(tenant-acme-cnam,s,1(extension:101))"
    );
    assert!(first[1].ends_with("Dial(PJSIP/acme-101)"), "{first:#?}");
    let second = exten(rules, "2");
    assert_eq!(
        second[0],
        "exten => 2,1,Gosub(tenant-acme-cnam,s,1(hangup:))"
    );
    assert_eq!(rules.matches("Gosub(").count(), 2, "{rules}");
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
