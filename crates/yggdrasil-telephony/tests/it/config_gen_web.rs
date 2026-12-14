//! Telefono nel browser nella configurazione di Asterisk (pezzo 12a, Task 3):
//! trasporto `ws`, sezioni `.web`, squillo nei siti di composizione e hint.

use crate::common;

use mongodb::bson::{Document, doc};
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::{
    MobileForward, MobileMode, create_extension, set_extension_options,
};
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::page_group::{PageGroup, create_page_group};
use yggdrasil_telephony::parking::{ParkingLot, create_lot};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, RingStrategy, create_ring_group};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, TrunkGroup, create_inbound_route, create_outbound_route,
};
use yggdrasil_telephony::secretary_filter::{SecretaryFilter, create_filter};
use yggdrasil_telephony::trunk::create_trunk;

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-web-test",
    steps: &[],
};

/// Password valida del dispositivo (32 caratteri `[A-Za-z0-9]`) per `number`.
fn web_password(number: &str) -> String {
    format!("W{number}{}", "x".repeat(31 - number.len()))
}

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
    db
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

async fn set_options(
    db: &mongodb::Database,
    number: &str,
    max_devices: u8,
    mobile: Option<MobileForward>,
    hot_desk: bool,
) {
    assert!(
        set_extension_options(db, number, None, max_devices, mobile.as_ref(), hot_desk)
            .await
            .unwrap()
    );
}

/// Accende il browser dell'interno scrivendo il documento come il Task 2.
async fn web_on(db: &mongodb::Database, number: &str, password: &str) {
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "webrtc": { "password": password } } },
        )
        .await
        .unwrap();
}

/// Tenant `acme` senza postazioni: 100 (filtro segretaria), 101 semplice,
/// 102 con due telefoni, 103 e 104 con cellulare, 105 con follow-me, 106
/// semplice; ring group per ogni strategia, coda 600 e rotte in entrata
/// verso 101 e 106. `web`: gli interni con il browser acceso.
async fn acme(mongo: &common::TestMongo, web: &[&str]) {
    let db = tenant(mongo, "acme").await;
    for number in ["100", "101", "102", "103", "104", "105", "106"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    set_options(&db, "102", 2, None, false).await;
    let mobile = Some(MobileForward {
        number: "0612345678".to_string(),
        mode: MobileMode::Together,
    });
    set_options(&db, "103", 1, mobile.clone(), false).await;
    set_options(&db, "104", 2, mobile, false).await;
    let mut follow_me = FollowMe::new(vec![FollowMeStep {
        destination: to(DestinationKind::Extension, "101"),
        ring_s: 10,
    }]);
    follow_me.active_copy = true;
    set_follow_me(&db, "105", Some(&follow_me)).await.unwrap();
    create_filter(
        &db,
        &SecretaryFilter::new("100", vec!["101".to_string(), "102".to_string()]),
    )
    .await
    .unwrap();
    for (name, strategy) in [
        ("tutti", RingStrategy::All),
        ("ordine", RingStrategy::Ordered),
        ("memoria", RingStrategy::Memory),
    ] {
        let mut group = RingGroup::new(
            name,
            ["100", "102", "103", "106"]
                .map(|number| RingMember::Extension(number.to_string()))
                .to_vec(),
            to(DestinationKind::Hangup, ""),
        );
        group.strategy = strategy;
        create_ring_group(&db, &group).await.unwrap();
    }
    create_queue(
        &db,
        "600",
        "Vendite",
        QueueStrategy::RingAll,
        vec!["100".to_string(), "102".to_string(), "106".to_string()],
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "semplice",
        "prov",
        "0611",
        &to(DestinationKind::Extension, "106"),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "estesa",
        "prov",
        "0622",
        &to(DestinationKind::Extension, "102"),
    )
    .await
    .unwrap();
    for number in web {
        web_on(&db, number, &web_password(number)).await;
    }
}

/// Tenant `beta` con la postazione 190: 200 e 201 la possono occupare.
async fn beta(mongo: &common::TestMongo, web: &[&str]) {
    let db = tenant(mongo, "beta").await;
    for number in ["190", "200", "201"] {
        create_extension(&db, number, "Interno", "beta")
            .await
            .unwrap();
    }
    set_options(&db, "190", 1, None, true).await;
    create_ring_group(
        &db,
        &RingGroup::new(
            "gruppo",
            vec![RingMember::Extension("200".to_string())],
            to(DestinationKind::Hangup, ""),
        ),
    )
    .await
    .unwrap();
    for number in web {
        web_on(&db, number, &web_password(number)).await;
    }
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

/// `(pjsip.conf, extensions.conf, avvisi della generazione)`.
async fn generate_logged(mongo: &common::TestMongo) -> (String, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .finish();
    {
        let _guard = tracing::subscriber::set_default(subscriber);
        generate_config(&mongo.ctx, tmp.path(), tmp.path())
            .await
            .unwrap();
    }
    (
        std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap(),
        std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap(),
        String::from_utf8(logs.0.lock().unwrap().clone()).unwrap(),
    )
}

async fn generate(mongo: &common::TestMongo) -> (String, String) {
    let (pjsip, dialplan, _) = generate_logged(mongo).await;
    (pjsip, dialplan)
}

/// Sezioni `[nome]`, ciascuna con il testo che segue fino alla successiva.
fn sections(text: &str) -> Vec<(String, String)> {
    let mut result: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            result.push((name.to_string(), String::new()));
        } else if let Some((_, body)) = result.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    result
}

/// Corpo dell'unica sezione `[name]` con `type = {kind}`.
fn typed(text: &str, name: &str, kind: &str) -> String {
    let marker = format!("type = {kind}\n");
    let found: Vec<String> = sections(text)
        .into_iter()
        .filter(|(section, body)| section == name && body.contains(&marker))
        .map(|(_, body)| body)
        .collect();
    assert_eq!(found.len(), 1, "[{name}] {kind}:\n{text}");
    found.into_iter().next().unwrap()
}

/// Corpo del context `[name]` del dialplan (unico).
fn context(dialplan: &str, name: &str) -> String {
    let found: Vec<String> = sections(dialplan)
        .into_iter()
        .filter(|(section, _)| section == name)
        .map(|(_, body)| body)
        .collect();
    assert_eq!(found.len(), 1, "context [{name}] assente o doppio");
    found.into_iter().next().unwrap()
}

/// Il passo che compone il browser dell'interno `number` di `slug`.
fn web_set(slug: &str, number: &str) -> String {
    format!(
        "Set(YGG_WEB=${{IF($[${{LEN(${{PJSIP_AOR({slug}-{number}.web,contact)}})}} > 0]?&PJSIP/{slug}-{number}.web:)}})"
    )
}

/// Posizione di `needle` in `text`, con messaggio utile se manca.
fn at(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("manca `{needle}` in:\n{text}"))
}

/// Il `Set` del browser sta subito prima della riga con il `Dial` `dial`
/// (con o senza etichetta o `same => n,`).
fn assert_web_before_dial(text: &str, set: &str, dial: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let dial_at = lines
        .iter()
        .position(|line| line.contains(dial))
        .unwrap_or_else(|| panic!("manca `{dial}` in:\n{text}"));
    assert!(dial_at > 0 && lines[dial_at - 1].ends_with(set), "{text}");
}

/// Le password SIP dei telefoni sono casuali e la prima riga di
/// `extensions.conf` porta l'ora: il confronto toglie le une e l'altra.
fn without_passwords(text: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with("; yggdrasil: generato il"))
        .map(|line| {
            if line.starts_with("password = ") {
                "password = <omessa>"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Baseline salvata col generatore di prima del Task 3 (`YGG_WRITE_BASELINE=1`).
fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/web")
        .join(name)
}

#[tokio::test]
async fn no_browser_text_unchanged() {
    let mongo = common::start().await;
    acme(&mongo, &[]).await;
    beta(&mongo, &[]).await;
    let (pjsip, dialplan) = generate(&mongo).await;
    let pjsip = without_passwords(&pjsip);
    let dialplan = without_passwords(&dialplan);
    if std::env::var_os("YGG_WRITE_BASELINE").is_some() {
        std::fs::create_dir_all(fixture("")).unwrap();
        std::fs::write(fixture("pjsip.conf"), &pjsip).unwrap();
        std::fs::write(fixture("extensions.conf"), &dialplan).unwrap();
        return;
    }
    // Ruling P4: `[transport-ws]` è globale; il resto di `pjsip.conf` e tutto
    // `extensions.conf` restano com'erano.
    let transport = "[transport-ws]\ntype = transport\nprotocol = ws\nbind = 127.0.0.1\n\n";
    assert!(pjsip.contains(transport), "{pjsip}");
    let expected_pjsip = std::fs::read_to_string(fixture("pjsip.conf")).unwrap();
    assert_eq!(pjsip.replacen(transport, "", 1), expected_pjsip);
    let expected_dialplan = std::fs::read_to_string(fixture("extensions.conf")).unwrap();
    assert_eq!(dialplan, expected_dialplan);
}

#[tokio::test]
async fn pjsip_web_sections() {
    let mongo = common::start().await;
    acme(&mongo, &["100", "102"]).await;
    // «Reti ammesse» e cifratura obbligatoria con il TLS spento (il telefono
    // è chiuso): il browser ha comunque la sua ACL di loopback.
    mongo
        .ctx
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "allowed_networks": ["10.0.0.0/8"], "encryption": "obbligatoria" } },
        )
        .await
        .unwrap();
    let (pjsip, dialplan) = generate(&mongo).await;

    let transport = typed(&pjsip, "transport-ws", "transport");
    assert_eq!(
        transport,
        "type = transport\nprotocol = ws\nbind = 127.0.0.1\n\n"
    );
    let names: Vec<String> = sections(&pjsip).into_iter().map(|(name, _)| name).collect();
    let tcp = names
        .iter()
        .position(|name| name == "transport-tcp")
        .unwrap();
    assert_eq!(names[tcp + 1], "transport-ws");

    let endpoint = typed(&pjsip, "acme-100.web", "endpoint");
    assert_eq!(
        endpoint,
        "type = endpoint\n\
         context = tenant-acme\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         webrtc = yes\n\
         direct_media = no\n\
         rtp_timeout = 30\n\
         rtp_timeout_hold = 600\n\
         identify_by = username\n\
         callerid = \"Interno\" <100>\n\
         set_var = YGG_CALLER=100\n\
         deny = 0.0.0.0/0.0.0.0\n\
         deny = ::/0\n\
         permit = 127.0.0.1/32\n\
         permit = ::1/128\n\
         auth = acme-100.web\n\
         aors = acme-100.web\n\n"
    );
    for forbidden in [
        "mailboxes",
        "subscribe_context",
        "transport",
        "media_encryption",
        "YGG_SECURE_CTX",
        "TRANSFER_CONTEXT",
        "10.0.0.0",
    ] {
        assert!(!endpoint.contains(forbidden), "{forbidden}\n{endpoint}");
    }
    assert!(!endpoint.contains("secure"), "{endpoint}");
    assert_eq!(
        typed(&pjsip, "acme-100.web", "auth"),
        format!(
            "type = auth\nauth_type = userpass\nusername = acme-100.web\npassword = {}\n\n",
            web_password("100")
        )
    );
    assert_eq!(
        typed(&pjsip, "acme-100.web", "aor"),
        "type = aor\nmax_contacts = 1\nremove_existing = yes\nminimum_expiration = 60\n\
         maximum_expiration = 300\ndefault_expiration = 120\nqualify_frequency = 0\n\n"
    );
    // La password compare una sola volta, nella sezione auth.
    assert_eq!(pjsip.matches(&web_password("100")).count(), 1);
    assert_eq!(pjsip.matches(&web_password("102")).count(), 1);
    // Dopo le sezioni del telefono, nell'ordine endpoint, auth, aor.
    let phone = at(&pjsip, "[acme-100]\ntype = endpoint");
    let web = at(&pjsip, "[acme-100.web]\ntype = endpoint");
    assert!(phone < web && web < at(&pjsip, "[acme-101]\ntype = endpoint"));
    // Il telefono chiuso resta chiuso: nessun auth, nessuna password.
    let phone = typed(&pjsip, "acme-100", "endpoint");
    assert!(phone.contains("deny = 0.0.0.0/0.0.0.0") && !phone.contains("auth ="));
    // Senza browser, nessuna sezione `.web`.
    assert!(!pjsip.contains("acme-101.web") && !pjsip.contains("acme-103.web"));
    // Le chiamate del browser entrano nel context d'uscita dell'interno.
    assert!(context(&dialplan, "tenant-acme").contains("include => tenant-acme-sys_internal"));
}

#[tokio::test]
async fn web_skipped_for_desk_letters_badpassword() {
    let mongo = common::start().await;
    beta(&mongo, &[]).await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&db, "mario", "Mario", "beta")
        .await
        .unwrap();
    for number in ["201", "202"] {
        if number == "202" {
            create_extension(&db, number, "Interno", "beta")
                .await
                .unwrap();
        }
    }
    // Postazione, numero con lettere, password corta, password con `-`, vuota.
    web_on(&db, "190", &web_password("190")).await;
    web_on(&db, "mario", &web_password("mario")).await;
    web_on(&db, "200", "corta").await;
    web_on(&db, "201", &format!("{}-", "y".repeat(31))).await;
    web_on(&db, "202", "").await;
    let (pjsip, dialplan, logs) = generate_logged(&mongo).await;

    assert!(!pjsip.contains(".web"), "{pjsip}");
    assert!(
        !dialplan.contains("YGG_WEB") && !dialplan.contains(".web"),
        "{dialplan}"
    );
    // Un avviso per ogni password non valida, con tenant e numero e mai la
    // password.
    for number in ["200", "201", "202"] {
        assert!(
            logs.contains(&format!(
                "tenant beta: l'interno {number} ha un telefono nel browser con una password non valida"
            )),
            "{logs}"
        );
    }
    assert_eq!(logs.matches("password non valida").count(), 3, "{logs}");
    for secret in ["corta", &"y".repeat(31), &web_password("190")] {
        assert!(!logs.contains(secret), "{logs}");
    }
}

#[tokio::test]
async fn web_dial_steps_each_site() {
    let mongo = common::start().await;
    acme(&mongo, &["100", "102", "103", "104", "105", "106"]).await;
    beta(&mongo, &["200"]).await;
    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    // Chiamata diretta di un interno semplice (con il controllo del non
    // disturbare prima), con cellulare, con due telefoni, con tutt'e due.
    assert_web_before_dial(
        &internal,
        &web_set("acme", "106"),
        "(PJSIP/acme-106${YGG_WEB},,,${CONTEXT},${EXTEN})",
    );
    assert_web_before_dial(
        &internal,
        &web_set("acme", "103"),
        "(PJSIP/acme-103${YGG_WEB}&Local/0612345678@tenant-acme-mob_103,,,${CONTEXT},${EXTEN})",
    );
    assert!(internal.contains(
        "exten => 100,1,GotoIf($[(\"${DB(ygg/acme/secretary/100)}\"=\"1\") & \"${YGG_FILTERED_100}\"=\"\"]?tenant-acme-sf_100,s,1)\n"
    ));
    // Senza browser il testo di sempre.
    assert!(
        internal.contains("Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))")
    );
    // Più contatti: il `Set` prima di `contacts_steps`, `${YGG_WEB}` dopo
    // `${YGG_DIAL}` e prima del cellulare.
    for (number, mobile) in [
        ("102", ""),
        ("104", "&Local/0612345678@tenant-acme-mob_104"),
    ] {
        let set = at(&internal, &web_set("acme", number));
        let contacts = at(
            &internal,
            &format!("Set(YGG_CL=${{PJSIP_AOR(acme-{number},contact)}})"),
        );
        let dial = at(
            &internal,
            &format!("(${{YGG_DIAL}}${{YGG_WEB}}{mobile},,,${{CONTEXT}},${{EXTEN}})"),
        );
        assert!(set < contacts && contacts < dial, "{number}\n{internal}");
    }
    // Postazione occupata: il `Set` prima del `Set(YGG_DIAL=…)` e di
    // `desk_steps`, che salta all'etichetta `dial` sulla riga del `Dial`.
    let beta_internal = context(&dialplan, "tenant-beta-sys_internal");
    let set = at(&beta_internal, &web_set("beta", "200"));
    let desk = at(&beta_internal, "Set(YGG_DIAL=PJSIP/beta-200)");
    let at_var = at(
        &beta_internal,
        "Set(YGG_AT=${FILTER(0-9a-zA-Z_,${DB(ygg/beta/at/200)})})",
    );
    let dial = at(
        &beta_internal,
        "(dial),Gosub(tenant-beta-sys_dial,s,1(${YGG_DIAL}${YGG_WEB},,,${CONTEXT},${EXTEN}))",
    );
    assert!(
        set < desk && desk < at_var && at_var < dial,
        "{beta_internal}"
    );
    // L'altro interno della postazione (senza browser) non cambia.
    assert!(beta_internal.contains("(dial),Gosub(tenant-beta-sys_dial,s,1(${YGG_DIAL},,,"));
    // Follow-me: i telefoni dell'interno nella gamba `phones`.
    let follow_me = context(&dialplan, "tenant-acme-fm_105");
    assert!(follow_me.contains(&format!(
        "exten => phones,1,{}\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-105${{YGG_WEB}},25,U(",
        web_set("acme", "105")
    )));
    // Ring group, ogni strategia: semplice, due telefoni e cellulare.
    for group in ["tutti", "ordine", "memoria"] {
        let text = context(&dialplan, &format!("tenant-acme-rg_{group}"));
        assert_web_before_dial(
            &text,
            &web_set("acme", "106"),
            "(PJSIP/acme-106${YGG_WEB},,U(",
        );
        assert_web_before_dial(
            &text,
            &web_set("acme", "103"),
            "(PJSIP/acme-103${YGG_WEB},,U(",
        );
        let set = at(&text, &web_set("acme", "102"));
        let dial = at(&text, "(${YGG_DIAL}${YGG_WEB},,U(");
        assert!(set < dial, "{text}");
    }
    let desk_group = context(&dialplan, "tenant-beta-rg_gruppo");
    assert!(at(&desk_group, &web_set("beta", "200")) < at(&desk_group, "(dial),Gosub("));
    assert!(
        desk_group.contains("(${YGG_DIAL}${YGG_WEB},"),
        "{desk_group}"
    );
    // Operatori della coda, filtro segretaria e click-to-call.
    let agent = context(&dialplan, "tenant-acme-sys_agent");
    assert_web_before_dial(
        &agent,
        &web_set("acme", "100"),
        "(PJSIP/acme-100${YGG_WEB},,,",
    );
    let filter = context(&dialplan, "tenant-acme-sf_100");
    assert!(filter.contains(&web_set("acme", "102")), "{filter}");
    assert!(!filter.contains("acme-101.web"), "{filter}");
    let c2c = context(&dialplan, "tenant-acme-sys_c2cring");
    for number in ["100", "106"] {
        assert_web_before_dial(
            &c2c,
            &web_set("acme", number),
            &format!("(PJSIP/acme-{number}${{YGG_WEB}},,,"),
        );
    }
    assert!(c2c.contains("(PJSIP/acme-101,,,"), "{c2c}");
    // Destinazione `Extension` delle rotte in entrata: passa dall'exten
    // dell'interno, che ha già il browser.
    let inbound = context(&dialplan, "from-trunk-acme-prov");
    assert!(
        inbound.contains("Goto(tenant-acme-sys_internal,106,1)"),
        "{inbound}"
    );
}

#[tokio::test]
async fn web_dial_steps_no_double_ampersand() {
    let mongo = common::start().await;
    acme(&mongo, &["100", "102", "103", "104", "105", "106"]).await;
    beta(&mongo, &["200"]).await;
    let (_, dialplan) = generate(&mongo).await;
    let baseline = std::fs::read_to_string(fixture("extensions.conf")).unwrap();
    let destinations = |text: &str| -> Vec<String> {
        text.lines()
            .filter_map(|line| line.split_once("sys_dial,s,1(").map(|(_, rest)| rest))
            .filter_map(|rest| rest.split_once(",").map(|(dest, _)| dest.to_string()))
            .collect()
    };
    let before: std::collections::HashSet<String> = destinations(&baseline).into_iter().collect();
    let after = destinations(&dialplan);
    assert!(after.iter().any(|dest| dest.contains("${YGG_WEB}")));
    for dest in &after {
        for web in ["", "&PJSIP/acme-102.web"] {
            let text = dest.replace("${YGG_WEB}", web);
            assert!(
                !text.contains("&&") && !text.starts_with('&') && !text.ends_with('&'),
                "{dest} → {text}"
            );
        }
        // `${YGG_WEB}` sta sempre dopo la parte del telefono.
        for (at, _) in dest.match_indices("${YGG_WEB}") {
            let head = &dest[..at];
            assert!(
                head == "${YGG_DIAL}" || head.starts_with("PJSIP/") && !head.contains('&'),
                "{dest}"
            );
        }
        // Con `YGG_WEB` vuoto il `Dial` è quello del telefono, di sempre.
        let empty = dest.replace("${YGG_WEB}", "");
        assert!(
            before.contains(&empty),
            "{dest} → `{empty}` non c'era senza browser"
        );
    }
}

#[tokio::test]
async fn hint_with_browser() {
    let mongo = common::start().await;
    acme(&mongo, &["100", "102"]).await;
    beta(&mongo, &["200"]).await;
    let (_, dialplan) = generate(&mongo).await;
    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(internal.contains("exten => 100,hint,PJSIP/acme-100&PJSIP/acme-100.web\n"));
    assert!(internal.contains("exten => 101,hint,PJSIP/acme-101\n"));
    // Con la postazione l'hint unisce anche il device `Custom:`.
    let beta_internal = context(&dialplan, "tenant-beta-sys_internal");
    assert!(
        beta_internal.contains(
            "exten => 200,hint,PJSIP/beta-200&PJSIP/beta-200.web&Custom:yggat-beta-200\n"
        )
    );
    assert!(beta_internal.contains("exten => 201,hint,PJSIP/beta-201&Custom:yggat-beta-201\n"));
    // Operatori della coda: stessa unione, con il device del non disturbare.
    let agent = context(&dialplan, "tenant-acme-sys_agent");
    assert!(agent.contains(
        "exten => 100,hint,PJSIP/acme-100&PJSIP/acme-100.web&Custom:ygg-dndq-acme-100\n"
    ));
    assert!(agent.contains(
        "exten => 102,hint,PJSIP/acme-102&PJSIP/acme-102.web&Custom:ygg-dndq-acme-102\n"
    ));
    assert!(agent.contains("exten => 101,hint,PJSIP/acme-101&Custom:ygg-dndq-acme-101\n"));
}

#[tokio::test]
async fn paging_intercom_no_browser() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "gamma").await;
    for number in ["100", "101"] {
        create_extension(&db, number, "Interno", "gamma")
            .await
            .unwrap();
        web_on(&db, number, &web_password(number)).await;
    }
    create_page_group(
        &db,
        &PageGroup::new(
            "magazzino",
            "800",
            vec!["100".to_string(), "101".to_string()],
        ),
    )
    .await
    .unwrap();
    create_lot(
        &db,
        &ParkingLot::new("auto", "700", 701, 3, to(DestinationKind::Extension, "100")),
    )
    .await
    .unwrap();
    let (pjsip, dialplan) = generate(&mongo).await;
    // I contesti del paging non citano il browser; il ritorno dal
    // parcheggio, come ogni squillo dell'interno, sì.
    let page: Vec<(String, String)> = sections(&dialplan)
        .into_iter()
        .filter(|(name, _)| name.contains("-page_") || name.contains("-pga_"))
        .collect();
    assert!(!page.is_empty());
    for (name, body) in &page {
        assert!(
            !body.contains(".web") && !body.contains("YGG_WEB"),
            "[{name}]\n{body}"
        );
    }
    let ring = context(&dialplan, "tenant-gamma-sys_svcring");
    assert!(ring.contains(&web_set("gamma", "100")), "{ring}");
    // Il browser ha comunque il suo endpoint.
    assert!(pjsip.contains("[gamma-100.web]"));
}

#[tokio::test]
async fn caller_vars_on_web() {
    let mongo = common::start().await;
    acme(&mongo, &[]).await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "106" },
            doc! { "$set": {
                "outbound_caller_id": "0611223344",
                "record_on_demand": true,
                "class_of_service": "base",
            } },
        )
        .await
        .unwrap();
    web_on(&db, "106", &web_password("106")).await;
    let (pjsip, _) = generate(&mongo).await;
    let phone = typed(&pjsip, "acme-106", "endpoint");
    let web = typed(&pjsip, "acme-106.web", "endpoint");
    // Come il telefono: classe di servizio, CallerID, `YGG_OUT_CID` e
    // regole di registrazione; in più `YGG_CALLER`.
    assert!(web.contains("context = tenant-acme-cos_base\n"), "{web}");
    assert!(
        phone.contains("context = tenant-acme-cos_base\n"),
        "{phone}"
    );
    for line in [
        "callerid = \"Interno\" <106>\n",
        "set_var = YGG_CALLER=106\n",
        "set_var = YGG_OUT_CID=0611223344\n",
        "set_var = YGG_OD=106\n",
    ] {
        assert!(web.contains(line), "{line}\n{web}");
    }
    for line in [
        "callerid = \"Interno\" <106>\n",
        "set_var = YGG_OUT_CID=0611223344\n",
        "set_var = YGG_OD=106\n",
    ] {
        assert!(phone.contains(line), "{line}\n{phone}");
    }
    assert!(!phone.contains("YGG_CALLER"), "{phone}");
}
