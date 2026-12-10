//! Generazione del SIP su TLS e SRTP (Fase 3, pezzo 4, Task 3): trasporto
//! `[transport-tls]`, cifratura degli interni e dei trunk, guardia sul
//! segnale degli interni «obbligatoria» e degrado con il TLS spento. Le
//! righe sono quelle provate nel Task 1
//! (`docs/progress/tasks/2026-12-05-prova-sip-tls.md`, «Vincoli per i task
//! successivi»).

use crate::common;

use std::path::Path;

use jiff::Timestamp;
use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::{
    TlsGenerationStats, generate_config_with_ca_root, last_tls_stats, tls_transport,
};
use yggdrasil_telephony::extension::{EXTENSIONS_COLLECTION, create_extension};
use yggdrasil_telephony::route::{Destination, DestinationKind, create_inbound_route};
use yggdrasil_telephony::security::{Cidr, NetworkEntry, SecuritySettings, Zone, save_settings};
use yggdrasil_telephony::sip_tls::{
    ActiveCert, CertSource, SipTlsConfig, TLS_DIR, cert_file_names, save_sip_tls,
};
use yggdrasil_telephony::trunk::{
    TRUNKS_COLLECTION, TrunkAuthMode, TrunkOptions, approve_trunk, create_trunk_with_options,
};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-tls-test",
    steps: &[],
};

const SHORT: &str = "0123456789abcdef";
const TRUNK_PASSWORD: &str = "SegretoDelTrunk42";
const KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\nQUFBQQ==\n-----END PRIVATE KEY-----\n";
const GUARD: &str = "exten => _[*#+0-9]!,1,GotoIf($[\"${CHANNEL(pjsip,secure)}\" = \"1\"]?ok)\n \
                     same => n,Hangup(58)\n \
                     same => n(ok),GotoIf($[\"${YGG_SECURE_CTX}\" = \"\"]?closed)\n \
                     same => n,Goto(${YGG_SECURE_CTX},${EXTEN},1)\n \
                     same => n(closed),Hangup(58)\n";

/// Le generazioni di questa suite passano una alla volta: le statistiche
/// dell'ultima generazione sono globali al processo.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn active() -> ActiveCert {
    let now = DateTime::now();
    ActiveCert {
        fingerprint: format!("{SHORT}{}", "f".repeat(48)),
        short: SHORT.to_string(),
        source: CertSource::Dedicated,
        subject: "CN=pbx.example.com".to_string(),
        issuer: "CN=Prova CA".to_string(),
        sans: vec!["pbx.example.com".to_string()],
        not_before: now,
        not_after: now,
        installed_at: now,
    }
}

/// Ambiente di una generazione: cartella di Asterisk, dati e radice delle
/// CA di sistema.
struct Env {
    config: tempfile::TempDir,
    data: tempfile::TempDir,
    ca_root: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env {
            config: tempfile::tempdir().unwrap(),
            data: tempfile::tempdir().unwrap(),
            ca_root: tempfile::tempdir().unwrap(),
        }
    }

    /// Scrive i file installati della coppia attiva.
    fn install_files(&self, cert: bool, key: bool) {
        let dir = self.config.path().join(TLS_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let (crt, k) = cert_file_names(SHORT);
        if cert {
            std::fs::write(dir.join(crt), "CERT").unwrap();
        }
        if key {
            std::fs::write(dir.join(k), KEY_PEM).unwrap();
        }
    }

    /// Mette un archivio di CA sotto la radice (il primo dell'elenco).
    fn install_ca_bundle(&self) -> std::path::PathBuf {
        let path = self
            .ca_root
            .path()
            .join("etc/ssl/certs/ca-certificates.crt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "CA").unwrap();
        path
    }
}

struct Generated {
    pjsip: String,
    dialplan: String,
    stats: TlsGenerationStats,
}

async fn generate(mongo: &common::TestMongo, env: &Env) -> Generated {
    let _serial = SERIAL.lock().await;
    let now: Timestamp = "2026-12-05T10:00:00Z".parse().unwrap();
    generate_config_with_ca_root(
        &mongo.ctx,
        env.config.path(),
        env.data.path(),
        now,
        env.ca_root.path(),
    )
    .await
    .unwrap();
    Generated {
        pjsip: std::fs::read_to_string(env.config.path().join("pjsip.conf")).unwrap(),
        dialplan: std::fs::read_to_string(env.config.path().join("extensions.conf")).unwrap(),
        stats: last_tls_stats(),
    }
}

async fn set_tls(mongo: &common::TestMongo, enabled: bool, with_active: bool) {
    let config = SipTlsConfig {
        enabled,
        active: with_active.then(active),
        ..SipTlsConfig::default()
    };
    save_sip_tls(&mongo.ctx.control(), &config).await.unwrap();
}

/// TLS acceso con la coppia installata e l'archivio delle CA.
async fn tls_on(mongo: &common::TestMongo, env: &Env) {
    set_tls(mongo, true, true).await;
    env.install_files(true, true);
    env.install_ca_bundle();
}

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
    for number in ["100", "101", "102"] {
        create_extension(&db, number, "Mario Rossi", "acme")
            .await
            .unwrap();
    }
    db
}

async fn set_extension(db: &mongodb::Database, number: &str, fields: Document) {
    db.collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! { "_id": number }, doc! { "$set": fields })
        .await
        .unwrap();
}

async fn set_trunk(db: &mongodb::Database, name: &str, fields: Document) {
    db.collection::<Document>(TRUNKS_COLLECTION)
        .update_one(doc! { "_id": name }, doc! { "$set": fields })
        .await
        .unwrap();
}

/// Un trunk con registrazione `prov` e uno per IP approvato `ipt`.
async fn trunks(db: &mongodb::Database) {
    let registration = TrunkOptions {
        auth_mode: TrunkAuthMode::Registration,
        caller_id: None,
    };
    create_trunk_with_options(
        db,
        "prov",
        "Provider",
        "sip.example.com",
        5061,
        "utente",
        TRUNK_PASSWORD,
        &registration,
    )
    .await
    .unwrap();
    let ip = TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: None,
    };
    create_trunk_with_options(db, "ipt", "Per IP", "198.51.100.5", 5061, "", "", &ip)
        .await
        .unwrap();
    assert!(
        approve_trunk(db, "ipt", "198.51.100.5", 5061)
            .await
            .unwrap()
    );
}

/// Sezione `[acme-{name}]` di tipo `kind`, senza l'intestazione.
fn section<'t>(pjsip: &'t str, name: &str, kind: &str) -> Option<&'t str> {
    let header = format!("[acme-{name}]\ntype = {kind}\n");
    let start = pjsip.find(&header)?;
    let body = &pjsip[start + header.len()..];
    Some(&body[..body.find("\n[").unwrap_or(body.len())])
}

fn endpoint<'t>(pjsip: &'t str, name: &str) -> &'t str {
    section(pjsip, name, "endpoint").unwrap_or_else(|| panic!("manca {name} in {pjsip}"))
}

/// Sezione `[transport-tls]` attesa.
fn expected_transport(config_dir: &Path, ca: Option<&Path>) -> String {
    let dir = config_dir.join(TLS_DIR);
    let ca_line = ca
        .map(|path| format!("ca_list_file = {}\n", path.display()))
        .unwrap_or_default();
    format!(
        "[transport-tls]\n\
         type = transport\n\
         protocol = tls\n\
         bind = 0.0.0.0:5061\n\
         cert_file = {}\n\
         priv_key_file = {}\n\
         method = sslv23\n\
         verify_client = no\n\
         verify_server = yes\n\
         {ca_line}\
         allow_reload = yes\n\n",
        dir.join(format!("sip-{SHORT}.crt")).display(),
        dir.join(format!("sip-{SHORT}.key")).display(),
    )
}

#[tokio::test]
async fn tls_off_config_is_unchanged() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    trunks(&db).await;
    let env = Env::new();
    env.install_ca_bundle();

    let today = generate(&mongo, &env).await;
    for marker in [
        "transport-tls",
        "media_encryption",
        "YGG_SECURE_CTX",
        "sys_secure",
        "CHANNEL(pjsip,secure)",
    ] {
        assert!(!today.pjsip.contains(marker), "{marker}: {}", today.pjsip);
        assert!(!today.dialplan.contains(marker), "{marker}");
    }
    assert_eq!(today.stats, TlsGenerationStats::default());

    // Spento con una coppia installata: lo stesso testo di oggi.
    set_tls(&mongo, false, true).await;
    env.install_files(true, true);
    let off = generate(&mongo, &env).await;
    assert_eq!(off.pjsip, today.pjsip);
    assert_eq!(off.dialplan, today.dialplan);

    // Acceso, con interni e trunk senza cifratura: solo la sezione nuova.
    set_tls(&mongo, true, true).await;
    let on = generate(&mongo, &env).await;
    let transport = expected_transport(
        env.config.path(),
        Some(&env.ca_root.path().join("etc/ssl/certs/ca-certificates.crt")),
    );
    assert_eq!(on.pjsip.replacen(&transport, "", 1), today.pjsip);
    assert_eq!(on.dialplan, today.dialplan);
}

#[tokio::test]
async fn tls_transport_section() {
    let config = Path::new("/etc/asterisk");
    let ca = Path::new("/etc/ssl/certs/ca-certificates.crt");
    let with_ca = tls_transport(&active(), config, Some(ca));
    assert_eq!(with_ca, expected_transport(config, Some(ca)));
    assert!(with_ca.contains("cert_file = /etc/asterisk/tls/sip-0123456789abcdef.crt\n"));
    assert!(with_ca.contains("priv_key_file = /etc/asterisk/tls/sip-0123456789abcdef.key\n"));
    assert!(with_ca.contains("bind = 0.0.0.0:5061\n"));
    assert!(with_ca.contains("verify_server = yes\n"));
    assert!(with_ca.contains("method = sslv23\n"));
    let without_ca = tls_transport(&active(), config, None);
    assert_eq!(without_ca, expected_transport(config, None));
    assert!(!without_ca.contains("ca_list_file"));

    // Nella generazione: dopo `[transport-tcp]`, prima di ogni altra sezione.
    let mongo = common::start().await;
    tenant(&mongo).await;
    let env = Env::new();
    set_tls(&mongo, true, true).await;
    env.install_files(true, true);
    let no_ca = generate(&mongo, &env).await;
    let transport = expected_transport(env.config.path(), None);
    let at = no_ca.pjsip.find(&transport).expect(&no_ca.pjsip);
    assert!(no_ca.pjsip.find("[transport-tcp]").unwrap() < at);
    assert!(at < no_ca.pjsip.find("[acme-100]").unwrap());
    let bundle = env.install_ca_bundle();
    let with_bundle = generate(&mongo, &env).await;
    assert!(
        with_bundle
            .pjsip
            .contains(&expected_transport(env.config.path(), Some(&bundle))),
        "{}",
        with_bundle.pjsip
    );
}

#[tokio::test]
async fn no_transport_without_installed_files() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_extension(&db, "100", doc! { "encryption": "obbligatoria" }).await;
    let env = Env::new();
    env.install_ca_bundle();

    // Acceso senza coppia attiva.
    set_tls(&mongo, true, false).await;
    env.install_files(true, true);
    let no_active = generate(&mongo, &env).await;
    assert!(
        !no_active.pjsip.contains("transport-tls"),
        "{}",
        no_active.pjsip
    );

    // Coppia attiva, ma manca uno dei due file.
    set_tls(&mongo, true, true).await;
    for (cert, key) in [(true, false), (false, true)] {
        let partial = Env::new();
        partial.install_ca_bundle();
        partial.install_files(cert, key);
        let generated = generate(&mongo, &partial).await;
        assert!(
            !generated.pjsip.contains("transport-tls"),
            "{}",
            generated.pjsip
        );
        // Senza trasporto l'interno «obbligatoria» resta chiuso.
        let section = endpoint(&generated.pjsip, "100");
        assert!(!section.contains("auth = "), "{section}");
        assert!(!section.contains("aors = "), "{section}");
        assert_eq!(generated.stats.required_closed, 1);
    }
}

#[tokio::test]
async fn preferred_extension_is_optimistic_sdes() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_extension(&db, "100", doc! { "encryption": "preferita" }).await;
    let env = Env::new();
    tls_on(&mongo, &env).await;

    let generated = generate(&mongo, &env).await;

    let section = endpoint(&generated.pjsip, "100");
    assert!(
        section.contains("media_encryption = sdes\nmedia_encryption_optimistic = yes\n"),
        "{section}"
    );
    assert!(!section.contains("transport = "), "{section}");
    assert!(section.contains("context = tenant-acme\n"), "{section}");
    assert!(
        section.contains("auth = acme-100\naors = acme-100\n"),
        "{section}"
    );
    assert!(!endpoint(&generated.pjsip, "101").contains("media_encryption"));
    assert!(!generated.dialplan.contains("sys_secure"));
    assert_eq!(generated.stats, TlsGenerationStats::default());
}

#[tokio::test]
async fn required_extension_is_never_plain() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_extension(&db, "100", doc! { "encryption": "obbligatoria" }).await;
    let env = Env::new();
    tls_on(&mongo, &env).await;

    let generated = generate(&mongo, &env).await;

    let section = endpoint(&generated.pjsip, "100");
    assert!(section.contains("media_encryption = sdes\n"), "{section}");
    assert!(
        !section.contains("media_encryption_optimistic"),
        "{section}"
    );
    assert!(section.contains("transport = transport-tls\n"), "{section}");
    // Guardia sul segnale: nessuna opzione nativa in Asterisk 22.11.
    assert!(
        section.contains("context = tenant-acme-sys_secure\n"),
        "{section}"
    );
    assert!(
        section.contains("set_var = YGG_SECURE_CTX=tenant-acme\n"),
        "{section}"
    );
    // Il trasferimento cieco (REFER) non passa dalla guardia.
    assert!(
        section.contains("set_var = TRANSFER_CONTEXT=tenant-acme\n"),
        "{section}"
    );
    assert!(
        generated
            .dialplan
            .contains(&format!("[tenant-acme-sys_secure]\n{GUARD}")),
        "{}",
        generated.dialplan
    );
    // Gli altri interni non cambiano.
    let plain = endpoint(&generated.pjsip, "101");
    assert!(plain.contains("context = tenant-acme\n"), "{plain}");
    assert!(!plain.contains("media_encryption"), "{plain}");
    assert!(!plain.contains("transport = "), "{plain}");
    assert_eq!(generated.stats, TlsGenerationStats::default());

    // Un tenant senza interni «obbligatoria» non ha la guardia.
    set_extension(&db, "100", doc! { "encryption": "preferita" }).await;
    let without = generate(&mongo, &env).await;
    assert!(!without.dialplan.contains("sys_secure"));
    assert!(!without.dialplan.contains("CHANNEL(pjsip,secure)"));
}

#[tokio::test]
async fn guard_keeps_class_and_desk_contexts() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    set_extension(
        &db,
        "100",
        doc! { "encryption": "obbligatoria", "class_of_service": "base" },
    )
    .await;
    set_extension(&db, "101", doc! { "encryption": "obbligatoria" }).await;
    set_extension(
        &db,
        "102",
        doc! { "encryption": "obbligatoria", "hot_desk": true },
    )
    .await;
    let env = Env::new();
    tls_on(&mongo, &env).await;

    let generated = generate(&mongo, &env).await;

    for (number, context) in [
        ("100", "tenant-acme-cos_base"),
        ("101", "tenant-acme"),
        ("102", "tenant-acme-desk_102"),
    ] {
        let section = endpoint(&generated.pjsip, number);
        assert!(
            section.contains("context = tenant-acme-sys_secure\n"),
            "{section}"
        );
        assert!(
            section.contains(&format!("set_var = YGG_SECURE_CTX={context}\n")),
            "{section}"
        );
        assert!(
            section.contains(&format!("set_var = TRANSFER_CONTEXT={context}\n")),
            "{section}"
        );
        // Il context di sempre esiste ancora nel dialplan.
        assert!(
            generated.dialplan.contains(&format!("[{context}]\n")),
            "{context}"
        );
    }
    // Una sola guardia per tenant, con una sola riga di pattern che copre
    // cifre, `*`, `#` e `+`.
    assert_eq!(
        generated
            .dialplan
            .matches("[tenant-acme-sys_secure]")
            .count(),
        1
    );
    // (Fuori dai context dei comandi sulle chiamate, che hanno lo stesso
    // pattern.)
    assert_eq!(
        generated
            .dialplan
            .split("\n[")
            .filter(|section| !section.starts_with("tenant-acme-sys_cmd"))
            .map(|section| section.matches("exten => _[*#+0-9]!,").count())
            .sum::<usize>(),
        1
    );
    // Senza `YGG_SECURE_CTX` la guardia chiude invece di ripetersi.
    assert!(
        generated
            .dialplan
            .contains("same => n(ok),GotoIf($[\"${YGG_SECURE_CTX}\" = \"\"]?closed)\n"),
        "{}",
        generated.dialplan
    );
    assert!(
        generated
            .dialplan
            .contains("same => n(closed),Hangup(58)\n")
    );
}

#[tokio::test]
async fn degraded_generation_closes_required() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let env = Env::new();
    env.install_ca_bundle();
    let before = generate(&mongo, &env).await;
    set_extension(&db, "100", doc! { "encryption": "obbligatoria" }).await;
    set_extension(&db, "101", doc! { "encryption": "preferita" }).await;

    let generated = generate(&mongo, &env).await;

    let closed = endpoint(&generated.pjsip, "100");
    assert!(!closed.contains("auth = "), "{closed}");
    assert!(!closed.contains("aors = "), "{closed}");
    // Senza `auth` nessuno deve poterlo usare: nega ogni indirizzo.
    assert!(
        closed.ends_with("deny = 0.0.0.0/0.0.0.0\ndeny = ::/0\n"),
        "{closed}"
    );
    assert!(!closed.contains("permit"), "{closed}");
    assert!(!closed.contains("media_encryption"), "{closed}");
    assert!(section(&generated.pjsip, "100", "auth").is_none());
    assert!(section(&generated.pjsip, "100", "aor").is_none());
    // `preferita` come `nessuna`: lo stesso testo di prima.
    assert_eq!(
        endpoint(&generated.pjsip, "101"),
        endpoint(&before.pjsip, "101")
    );
    assert!(!generated.pjsip.contains("transport-tls"));
    assert!(!generated.dialplan.contains("sys_secure"));
    assert_eq!(
        generated.stats,
        TlsGenerationStats {
            required_closed: 1,
            preferred_downgraded: 1,
            trunks_skipped: 0,
        }
    );
}

#[tokio::test]
async fn tls_trunk_sections() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    trunks(&db).await;
    set_trunk(
        &db,
        "prov",
        doc! { "transport": "tls", "encryption": "obbligatoria" },
    )
    .await;
    set_trunk(
        &db,
        "ipt",
        doc! { "transport": "tls", "encryption": "preferita" },
    )
    .await;
    let env = Env::new();
    tls_on(&mongo, &env).await;

    let generated = generate(&mongo, &env).await;
    let pjsip = &generated.pjsip;

    let registration = section(pjsip, "prov", "registration").expect(pjsip);
    assert!(
        registration.contains("transport = transport-tls\n"),
        "{registration}"
    );
    assert!(
        registration.contains("server_uri = sip:sip.example.com:5061\n"),
        "{registration}"
    );
    assert!(
        registration.contains("client_uri = sip:utente@sip.example.com:5061\n"),
        "{registration}"
    );
    for name in ["prov", "ipt"] {
        let aor = section(pjsip, name, "aor").expect(pjsip);
        assert!(aor.contains("contact = sip:"), "{aor}");
        let endpoint = endpoint(pjsip, name);
        assert!(
            endpoint.contains("transport = transport-tls\n"),
            "{endpoint}"
        );
    }
    let prov = endpoint(pjsip, "prov");
    assert!(prov.contains("media_encryption = sdes\n"), "{prov}");
    assert!(!prov.contains("media_encryption_optimistic"), "{prov}");
    let ipt = endpoint(pjsip, "ipt");
    assert!(
        ipt.contains("media_encryption = sdes\nmedia_encryption_optimistic = yes\n"),
        "{ipt}"
    );
    assert!(section(pjsip, "ipt", "identify").is_some(), "{pjsip}");
    // In `pjsip.conf` `;` apre un commento: mai un parametro `;transport`.
    assert!(!pjsip.contains(";transport"), "{pjsip}");
    assert_eq!(generated.stats, TlsGenerationStats::default());
}

/// Context `[name]` del dialplan, senza l'intestazione.
fn dialplan_context<'t>(dialplan: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\n");
    let start = dialplan
        .find(&header)
        .unwrap_or_else(|| panic!("manca {name} in {dialplan}"));
    let body = &dialplan[start + header.len()..];
    &body[..body.find("\n[").unwrap_or(body.len())]
}

/// Un trunk «obbligatoria» rifiuta in entrata ciò che non arriva su TLS
/// (l'identificazione è per IP e `transport` vale solo per l'uscita): ogni
/// ramo del suo context, non `h`, comincia con la verifica del canale; un
/// trunk «preferita» resta com'era.
#[tokio::test]
async fn required_trunk_guards_inbound_signal() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    trunks(&db).await;
    set_trunk(
        &db,
        "prov",
        doc! { "transport": "tls", "encryption": "obbligatoria" },
    )
    .await;
    set_trunk(
        &db,
        "ipt",
        doc! { "transport": "tls", "encryption": "preferita" },
    )
    .await;
    for (name, trunk, did) in [
        ("uno", "prov", "0612345678"),
        ("due", "prov", "any"),
        ("tre", "ipt", "0698765432"),
    ] {
        let to_100 = Destination::new(DestinationKind::Extension, "100");
        create_inbound_route(&db, name, trunk, did, &to_100)
            .await
            .unwrap();
    }
    let env = Env::new();
    tls_on(&mongo, &env).await;
    let generated = generate(&mongo, &env).await;

    const CHECK: &str = "GotoIf($[\"${CHANNEL(pjsip,secure)}\" = \"1\"]?tls)\nsame => n,Hangup(58)\nsame => n(tls),";
    let prov = dialplan_context(&generated.dialplan, "from-trunk-acme-prov");
    for exten in ["0612345678", "_[+0-9].", "s", "_[+0-9a-zA-Z*#]!"] {
        let head = format!("exten => {exten},1,{CHECK}");
        assert!(prov.contains(&head), "{exten}: {prov}");
    }
    assert!(prov.contains("exten => h,1,Hangup()\n"), "{prov}");
    assert!(
        prov.contains("same => n(tls),UserEvent(YggStep,kind: inbound_route,route: uno,"),
        "{prov}"
    );
    let ipt = dialplan_context(&generated.dialplan, "from-trunk-acme-ipt");
    assert!(!ipt.contains("CHANNEL(pjsip,secure)"), "{ipt}");
    assert!(!ipt.contains("Hangup(58)"), "{ipt}");
    assert!(
        ipt.contains("exten => 0698765432,1,UserEvent(YggStep,kind: inbound_route,route: tre,"),
        "{ipt}"
    );
}

#[tokio::test]
async fn tls_trunk_skipped_without_ca_bundle_or_tls() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    trunks(&db).await;
    set_trunk(&db, "prov", doc! { "transport": "tls" }).await;

    // TLS acceso, senza archivio delle CA.
    let env = Env::new();
    set_tls(&mongo, true, true).await;
    env.install_files(true, true);
    let no_ca = generate(&mongo, &env).await;
    assert!(no_ca.pjsip.contains("[transport-tls]"), "{}", no_ca.pjsip);
    assert!(section(&no_ca.pjsip, "prov", "endpoint").is_none());
    assert!(section(&no_ca.pjsip, "prov", "registration").is_none());
    assert!(section(&no_ca.pjsip, "ipt", "endpoint").is_some());
    assert!(!no_ca.dialplan.contains("from-trunk-acme-prov"));
    assert_eq!(no_ca.stats.trunks_skipped, 1);

    // TLS spento, con l'archivio.
    let off = Env::new();
    off.install_ca_bundle();
    set_tls(&mongo, false, true).await;
    let disabled = generate(&mongo, &off).await;
    assert!(section(&disabled.pjsip, "prov", "endpoint").is_none());
    assert!(section(&disabled.pjsip, "ipt", "endpoint").is_some());
    assert_eq!(disabled.stats.trunks_skipped, 1);

    // Un trunk UDP «obbligatoria» (stato incoerente) non esce in chiaro.
    set_trunk(
        &db,
        "prov",
        doc! { "transport": "udp", "encryption": "obbligatoria" },
    )
    .await;
    set_trunk(&db, "ipt", doc! { "encryption": "preferita" }).await;
    let incoherent = generate(&mongo, &off).await;
    assert!(section(&incoherent.pjsip, "prov", "endpoint").is_none());
    assert!(!endpoint(&incoherent.pjsip, "ipt").contains("media_encryption"));
    assert_eq!(incoherent.stats.trunks_skipped, 1);
}

#[tokio::test]
async fn acl_lines_unchanged_for_tls() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_extension(
        &db,
        "100",
        doc! { "allowed_networks": ["192.168.77.0/24", "fd00::/8"] },
    )
    .await;
    let settings = SecuritySettings {
        networks: vec![NetworkEntry {
            network: Cidr::parse("10.9.0.0/16").unwrap(),
            zone: Zone::Blocked,
            note: None,
        }],
        ..SecuritySettings::default()
    };
    save_settings(&mongo.ctx.control(), &settings)
        .await
        .unwrap();
    let rules = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| line.starts_with("deny = ") || line.starts_with("permit = "))
            .map(str::to_string)
            .collect()
    };
    let env = Env::new();
    let off = generate(&mongo, &env).await;

    tls_on(&mongo, &env).await;
    let on = generate(&mongo, &env).await;
    assert_eq!(rules(&on.pjsip), rules(&off.pjsip));

    // Anche per un interno cifrato.
    set_extension(&db, "100", doc! { "encryption": "obbligatoria" }).await;
    let required = generate(&mongo, &env).await;
    assert_eq!(rules(&required.pjsip), rules(&off.pjsip));
    assert_eq!(
        rules(endpoint(&required.pjsip, "100")),
        rules(endpoint(&off.pjsip, "100"))
    );
}

#[tokio::test]
async fn encryption_lines_never_contain_secrets() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    trunks(&db).await;
    set_extension(&db, "100", doc! { "encryption": "obbligatoria" }).await;
    set_extension(&db, "101", doc! { "encryption": "preferita" }).await;
    set_trunk(
        &db,
        "prov",
        doc! { "transport": "tls", "encryption": "obbligatoria" },
    )
    .await;
    let passwords = extension_passwords(&db).await;
    let env = Env::new();
    tls_on(&mongo, &env).await;

    let generated = generate(&mongo, &env).await;

    let tls_lines: Vec<&str> = generated
        .pjsip
        .lines()
        .chain(generated.dialplan.lines())
        .filter(|line| {
            [
                "media_encryption",
                "transport",
                "YGG_SECURE_CTX",
                "cert_file",
                "priv_key_file",
                "ca_list_file",
                "CHANNEL(pjsip,secure)",
                "verify_",
                "method",
            ]
            .iter()
            .any(|marker| line.contains(marker))
        })
        .collect();
    assert!(!tls_lines.is_empty());
    for line in tls_lines {
        assert!(!line.contains(TRUNK_PASSWORD), "{line}");
        for password in &passwords {
            assert!(!line.contains(password.as_str()), "{line}");
        }
    }
    // La chiave installata non entra mai nella configurazione.
    assert!(!generated.pjsip.contains("PRIVATE KEY"));
    assert!(!generated.pjsip.contains("QUFBQQ=="));

    // Con il TLS spento, la password dell'interno chiuso non è scritta.
    let off = Env::new();
    set_tls(&mongo, false, false).await;
    let degraded = generate(&mongo, &off).await;
    let closed_password = &passwords[0];
    assert!(!degraded.pjsip.contains(closed_password.as_str()));
    assert!(degraded.pjsip.contains(passwords[1].as_str()));
}

/// Password SIP degli interni, nell'ordine dei numeri.
async fn extension_passwords(db: &mongodb::Database) -> Vec<String> {
    use futures::TryStreamExt;
    let mut documents: Vec<Document> = db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    documents.sort_by(|a, b| a.get_str("_id").unwrap().cmp(b.get_str("_id").unwrap()));
    documents
        .iter()
        .map(|document| document.get_str("sip_password").unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn invalid_short_fingerprint_writes_no_transport() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_extension(&db, "100", doc! { "encryption": "obbligatoria" }).await;
    let fingerprint = format!("{SHORT}{}", "f".repeat(48));
    for (short, fingerprint) in [
        (format!("{}\n[evil]", &SHORT[..10]), fingerprint.clone()),
        ("../../../etc/x".to_string(), fingerprint.clone()),
        (SHORT.to_uppercase(), fingerprint.to_uppercase()),
        (SHORT[..15].to_string(), fingerprint.clone()),
        (format!("{SHORT}0"), format!("{SHORT}0{}", "f".repeat(47))),
        ("fedcba9876543210".to_string(), fingerprint.clone()),
    ] {
        let env = Env::new();
        env.install_ca_bundle();
        // I file con il nome che quell'impronta darebbe, dove si può.
        let dir = env.config.path().join(TLS_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let (crt, key) = cert_file_names(&short);
        if !short.contains(['/', '\n']) {
            std::fs::write(dir.join(crt), "CERT").unwrap();
            std::fs::write(dir.join(key), KEY_PEM).unwrap();
        }
        let config = SipTlsConfig {
            enabled: true,
            active: Some(ActiveCert {
                short: short.clone(),
                fingerprint,
                ..active()
            }),
            ..SipTlsConfig::default()
        };
        save_sip_tls(&mongo.ctx.control(), &config).await.unwrap();

        let generated = generate(&mongo, &env).await;

        assert!(
            !generated.pjsip.contains("transport-tls"),
            "{short:?}: {}",
            generated.pjsip
        );
        assert!(!generated.pjsip.contains("[evil]"), "{short:?}");
        assert!(!generated.pjsip.contains("etc/x"), "{short:?}");
        // Senza trasporto l'interno «obbligatoria» resta chiuso.
        assert_eq!(generated.stats.required_closed, 1, "{short:?}");
    }
}

#[tokio::test]
async fn closed_extension_drops_allowed_networks() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    set_extension(
        &db,
        "100",
        doc! { "encryption": "obbligatoria", "allowed_networks": ["192.168.77.0/24"] },
    )
    .await;
    let env = Env::new();

    let generated = generate(&mongo, &env).await;

    let closed = endpoint(&generated.pjsip, "100");
    assert!(!closed.contains("permit"), "{closed}");
    assert!(
        closed.ends_with("deny = 0.0.0.0/0.0.0.0\ndeny = ::/0\n"),
        "{closed}"
    );
}
