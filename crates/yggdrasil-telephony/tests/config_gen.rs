mod common;

use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::class_of_service::{create_class_of_service, update_class_of_service};
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::{
    MobileForward, MobileMode, create_extension, create_extension_with_caller_id, pin_hash,
    set_extension_options, set_extension_pin, set_outbound_caller_id,
};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, create_inbound_route, create_outbound_route,
};
use yggdrasil_telephony::trunk::{
    Trunk, TrunkAuthMode, TrunkOptions, approve_trunk, create_trunk, create_trunk_with_options,
    reject_trunk,
};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-test",
    steps: &[],
};

async fn make_active_tenant(mongo: &yggdrasil_db::MongoContext, slug: &str, display_name: &str) {
    provision_tenant(
        mongo,
        TenantSlug::parse(slug).unwrap(),
        display_name,
        &EMPTY_SET,
        &[&EMPTY_SET],
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn generate_config_with_no_tenants_writes_empty_valid_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    assert!(tmp.path().join("pjsip.conf").is_file());
    assert!(tmp.path().join("extensions.conf").is_file());
    assert!(tmp.path().join("queues.conf").is_file());
}

// Fix C1 (review whole-branch): senza una sezione `transport`, `res_pjsip`
// non apre nessuna socket SIP — nessun telefono può registrarsi. Verifica che
// il transport sia scritto sempre, anche con zero tenant/entità (non solo
// quando esiste già almeno un'estensione/trunk/coda).
#[tokio::test]
async fn generate_config_always_writes_transport_section_even_with_no_tenants() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("type = transport"));
}

#[tokio::test]
async fn generate_config_writes_qualified_pjsip_sections_for_extension() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("context = tenant-acme"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("[tenant-acme]"));
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
}

#[tokio::test]
async fn generate_config_isolates_same_extension_number_across_tenants() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "beta", "Beta").await;
    let acme_db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta_db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&acme_db, "100", "Acme 100", "acme")
        .await
        .unwrap();
    create_extension(&beta_db, "100", "Beta 100", "beta")
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[beta-100]"));
}

#[tokio::test]
async fn generate_config_writes_trunk_registration_sections() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(
        &db,
        "provider1",
        "Provider",
        "sip.provider.test",
        5060,
        "user1",
        "secret1",
    )
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-provider1]"));
    assert!(pjsip.contains("sip.provider.test"));
}

#[tokio::test]
async fn generate_config_writes_queue_section_and_dialplan_entry() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_queue(
        &db,
        "600",
        "Supporto",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues.contains("[acme-600]"));
    assert!(queues.contains("strategy = ringall"));
    assert!(queues.contains("member => PJSIP/acme-100"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("same => n,Queue(acme-600)"));
}

// Fix C2 (review whole-branch): il nome di sezione qualificato è
// `{tenant_slug}-{identificatore}`, e `TenantSlug` ammette il trattino. Senza
// vietare il trattino negli identificatori (vedi `validation.rs`), tenant
// "acme" + interno "corp-100" collide con tenant "acme-corp" + interno
// "100": entrambi producono `[acme-corp-100]`. Ora che il trattino è vietato
// negli identificatori, questo test dimostra che il meccanismo risultante è
// iniettivo sui casi ammessi dal validatore (`corp100` senza trattino).
#[tokio::test]
async fn generate_config_produces_distinct_sections_for_adversarial_tenant_extension_pairs() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "acmecorp", "Acme Corp").await;
    let acme_db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let acmecorp_db = mongo.ctx.tenant(&TenantSlug::parse("acmecorp").unwrap());
    create_extension(&acme_db, "corp100", "Acme corp100", "acme")
        .await
        .unwrap();
    create_extension(&acmecorp_db, "100", "AcmeCorp 100", "acmecorp")
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-corp100]"));
    assert!(pjsip.contains("[acmecorp-100]"));
}

// Fix I1 (review whole-branch): `sip_username` deve essere qualificato per
// tenant (`{tenant_slug}-{number}`), non bare (`{number}`) — altrimenti due
// tenant con lo stesso interno avrebbero lo stesso `username` nella sezione
// `auth` di `pjsip.conf`, a differenza del nome di sezione.
#[tokio::test]
async fn generate_config_writes_distinct_qualified_usernames_for_same_number_across_tenants() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "beta", "Beta").await;
    let acme_db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta_db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&acme_db, "100", "Acme 100", "acme")
        .await
        .unwrap();
    create_extension(&beta_db, "100", "Beta 100", "beta")
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("username = acme-100"));
    assert!(pjsip.contains("username = beta-100"));
}

#[tokio::test]
async fn pjsip_and_queues_conf_are_not_readable_by_group_or_other() {
    use std::os::unix::fs::PermissionsExt;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip_mode = std::fs::metadata(tmp.path().join("pjsip.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        pjsip_mode & 0o077,
        0,
        "pjsip.conf deve essere leggibile solo dal proprietario, mode={pjsip_mode:o}"
    );

    let queues_mode = std::fs::metadata(tmp.path().join("queues.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        queues_mode & 0o077,
        0,
        "queues.conf deve essere leggibile solo dal proprietario, mode={queues_mode:o}"
    );
}

#[tokio::test]
async fn regenerating_corrects_permissions_set_wrong_by_a_previous_process() {
    use std::os::unix::fs::PermissionsExt;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    // Simula un file lasciato da un processo precedente con un umask diverso
    // (es. 0644, leggibile da chiunque) — la rigenerazione deve correggerlo,
    // non limitarsi a impostarlo bene solo alla primissima creazione.
    std::fs::write(tmp.path().join("pjsip.conf"), "placeholder").unwrap();
    std::fs::set_permissions(
        tmp.path().join("pjsip.conf"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip_mode = std::fs::metadata(tmp.path().join("pjsip.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        pjsip_mode & 0o077,
        0,
        "la rigenerazione deve correggere permessi preesistenti troppo permissivi, mode={pjsip_mode:o}"
    );
}

/// Guardia contro dati già in collisione (o due creazioni simultanee che
/// hanno entrambe superato il controllo): il doppione viene inserito
/// direttamente in Mongo, aggirando `create_queue`.
#[tokio::test]
async fn generate_config_keeps_only_the_extension_when_a_queue_shares_its_number() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    db.collection::<yggdrasil_telephony::queue::Queue>(
        yggdrasil_telephony::queue::QUEUES_COLLECTION,
    )
    .insert_one(yggdrasil_telephony::queue::Queue {
        number: "100".to_string(),
        display_name: "Doppione".to_string(),
        strategy: QueueStrategy::RingAll,
        members: vec![],
        created_at: mongodb::bson::DateTime::now(),
    })
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
    assert!(
        !dialplan.contains("Queue(acme-100)"),
        "il dialplan non deve contenere due exten per lo stesso numero:\n{dialplan}"
    );
    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues.contains("[acme-100]"));
}

/// Nomi dei file temporanei (`*.tmp`) rimasti nella directory di configurazione.
fn temporary_leftovers(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

/// Con la sostituzione atomica (temporaneo + rename) chi ha già aperto un
/// file continua a leggere il contenuto precedente, intero: non vede mai un
/// file troncato o scritto a metà. Con la scrittura in place leggerebbe il
/// contenuto nuovo (o un file vuoto).
#[tokio::test]
async fn regeneration_replaces_files_atomically_for_an_open_reader() {
    use std::io::Read;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let names = ["pjsip.conf", "extensions.conf", "queues.conf"];
    let mut readers = Vec::new();
    for name in names {
        let path = tmp.path().join(name);
        std::fs::write(&path, format!("contenuto precedente di {name}")).unwrap();
        readers.push((name, std::fs::File::open(&path).unwrap()));
    }

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    for (name, mut reader) in readers {
        let mut seen = String::new();
        reader.read_to_string(&mut seen).unwrap();
        assert_eq!(
            seen,
            format!("contenuto precedente di {name}"),
            "il lettore già aperto di {name} deve vedere il contenuto precedente intero"
        );
        let current = std::fs::read_to_string(tmp.path().join(name)).unwrap();
        assert_ne!(
            current, seen,
            "{name} deve essere stato sostituito dal contenuto nuovo"
        );
    }
}

#[tokio::test]
async fn successful_generation_leaves_no_temporary_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

/// Se un file non può essere sostituito, l'errore viene propagato e non
/// resta alcun temporaneo. `queues.conf` è reso non sostituibile mettendo al
/// suo posto una directory non vuota.
#[tokio::test]
async fn failed_generation_reports_the_error_and_leaves_no_temporary_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("queues.conf")).unwrap();
    std::fs::write(tmp.path().join("queues.conf").join("occupato"), "x").unwrap();

    let result = generate_config(&mongo.ctx, tmp.path()).await;

    assert!(result.is_err(), "la generazione deve fallire");
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(
        pjsip.contains("[transport-udp]"),
        "i file scritti prima dell'errore devono essere completi"
    );
    let occupied =
        std::fs::read_to_string(tmp.path().join("queues.conf").join("occupato")).unwrap();
    assert_eq!(
        occupied, "x",
        "il percorso non sostituibile deve restare invariato"
    );
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf"));
    assert!(
        dialplan.is_ok(),
        "extensions.conf, scritto prima dell'errore, deve esistere ed essere leggibile"
    );
}

/// Più rigenerazioni simultanee (richieste CRUD concorrenti) non devono
/// intrecciarsi: tutte riescono e i file finali sono completi.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_generations_all_succeed_with_complete_files() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ctx = std::sync::Arc::new(mongo.ctx);

    let mut handles = Vec::new();
    for _ in 0..16 {
        let ctx = ctx.clone();
        let dir = tmp.path().to_path_buf();
        handles.push(tokio::spawn(
            async move { generate_config(&ctx, &dir).await },
        ));
    }
    for handle in handles {
        handle
            .await
            .unwrap()
            .expect("ogni rigenerazione concorrente deve riuscire");
    }

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[transport-udp]"));
    assert!(pjsip.contains("[acme-100]"));
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

/// Un temporaneo residuo (crash precedente, o file creato da terzi) con
/// permessi larghi non deve far nascere il file finale con quei permessi:
/// `open` con `mode(0o600)` vale solo alla creazione, quindi su un file
/// preesistente i permessi vanno riportati a `0600` prima di scrivere i
/// segreti.
#[tokio::test]
async fn leftover_temporary_with_wide_permissions_does_not_widen_the_final_file() {
    use std::os::unix::fs::PermissionsExt;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    for name in [".pjsip.conf.tmp", ".queues.conf.tmp"] {
        let path = tmp.path().join(name);
        std::fs::write(&path, "residuo di una generazione interrotta").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    for name in ["pjsip.conf", "queues.conf"] {
        let mode = std::fs::metadata(tmp.path().join(name))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(
            mode & 0o077,
            0,
            "{name} deve essere leggibile solo dal proprietario anche se il temporaneo esisteva già a 0644, mode={mode:o}"
        );
        let contents = std::fs::read_to_string(tmp.path().join(name)).unwrap();
        assert!(
            !contents.contains("residuo di una generazione interrotta"),
            "{name} non deve contenere il vecchio contenuto del temporaneo"
        );
    }
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

// --- Fase 1, pezzo 1: configurazione per chiamate reali ---

/// Sezioni `[nome]` di un file di configurazione Asterisk, nell'ordine in cui
/// compaiono, ciascuna con il testo che segue fino alla sezione successiva.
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

/// Corpo dell'unica sezione `[name]` che contiene `type = {kind}`.
fn typed_section(text: &str, name: &str, kind: &str) -> Option<String> {
    let marker = format!("type = {kind}\n");
    let found: Vec<String> = sections(text)
        .into_iter()
        .filter(|(section, body)| section == name && body.contains(&marker))
        .map(|(_, body)| body)
        .collect();
    assert!(found.len() <= 1, "più sezioni [{name}] di tipo {kind}");
    found.into_iter().next()
}

/// Corpo del context dialplan `[name]` (deve esistere ed essere unico).
fn context(dialplan: &str, name: &str) -> String {
    let found: Vec<String> = sections(dialplan)
        .into_iter()
        .filter(|(section, _)| section == name)
        .map(|(_, body)| body)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "context [{name}] assente o doppio:\n{dialplan}"
    );
    found.into_iter().next().unwrap()
}

/// Genera la configurazione e restituisce `(pjsip.conf, extensions.conf)`.
async fn generate(mongo: &common::TestMongo) -> (String, String) {
    let (pjsip, dialplan) = generate_full(mongo).await;
    (pjsip, without_astdb(&dialplan))
}

/// Come [`generate`], con il context `ygg-astdb`.
async fn generate_full(mongo: &common::TestMongo) -> (String, String) {
    let tmp = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, tmp.path()).await.unwrap();
    (
        std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap(),
        std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap(),
    )
}

/// Il dialplan senza `[ygg-astdb]`, che non appartiene a nessun tenant e ha
/// un test suo: i test sui context dei tenant non lo vedono.
fn without_astdb(dialplan: &str) -> String {
    let Some(start) = dialplan.find("[ygg-astdb]\n") else {
        return dialplan.to_string();
    };
    let end = dialplan[start + 1..]
        .find("\n[")
        .map_or(dialplan.len(), |offset| start + 1 + offset + 1);
    format!("{}{}", &dialplan[..start], &dialplan[end..])
}

/// Crea il trunk e, se è `ip`, lo approva come farebbe la piattaforma: solo
/// i trunk `ip` approvati entrano nella configurazione.
#[allow(clippy::too_many_arguments)]
async fn create_approved_trunk(
    db: &mongodb::Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    options: &TrunkOptions,
) -> Result<Trunk, yggdrasil_telephony::TelephonyError> {
    let trunk = create_trunk_with_options(
        db,
        name,
        display_name,
        host,
        port,
        username,
        password,
        options,
    )
    .await?;
    if options.auth_mode == TrunkAuthMode::Ip {
        assert!(approve_trunk(db, name, host, port).await?);
    }
    Ok(trunk)
}

fn ip_trunk(caller_id: Option<&str>) -> TrunkOptions {
    TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: caller_id.map(str::to_string),
    }
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination {
        kind,
        number: number.to_string(),
    }
}

#[tokio::test]
async fn pjsip_has_global_identifier_order_and_tcp_transport() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let global = typed_section(&pjsip, "global", "global").expect("sezione [global]");
    assert!(global.contains("endpoint_identifier_order = line,username,ip\n"));
    let udp = typed_section(&pjsip, "transport-udp", "transport").expect("[transport-udp]");
    assert!(udp.contains("protocol = udp\n"));
    assert!(udp.contains("bind = 0.0.0.0:5060\n"));
    let tcp = typed_section(&pjsip, "transport-tcp", "transport").expect("[transport-tcp]");
    assert!(tcp.contains("protocol = tcp\n"));
    assert!(tcp.contains("bind = 0.0.0.0:5060\n"));
    assert!(
        typed_section(&pjsip, "anonymous", "endpoint").is_none(),
        "nessun endpoint anonimo:\n{pjsip}"
    );
}

#[tokio::test]
async fn extensions_allow_alaw_then_ulaw() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let endpoints: Vec<(String, String)> = sections(&pjsip)
        .into_iter()
        .filter(|(_, body)| body.contains("type = endpoint\n"))
        .collect();
    assert_eq!(endpoints.len(), 3, "{pjsip}");
    for (name, body) in endpoints {
        assert!(body.contains("disallow = all\n"), "[{name}]\n{body}");
        assert!(body.contains("allow = alaw,ulaw\n"), "[{name}]\n{body}");
    }
}

#[tokio::test]
async fn extension_endpoint_has_callerid_from_name_and_number() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    // Il nome è testo libero: con caratteri che spezzerebbero la riga resta
    // solo il numero.
    create_extension(&db, "101", "Evil\"\n[x]", "acme")
        .await
        .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let first = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    assert!(first.contains("context = tenant-acme\n"));
    assert!(first.contains("identify_by = username\n"), "{first}");
    assert!(
        first.contains("callerid = \"Reception\" <100>\n"),
        "{first}"
    );
    let second = typed_section(&pjsip, "acme-101", "endpoint").unwrap();
    assert!(second.contains("callerid = <101>\n"), "{second}");
    assert!(!pjsip.contains("[x]"), "{pjsip}");
}

#[tokio::test]
async fn outbound_routes_are_included_in_priority_order() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "nazionali",
        20,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "internaz",
        10,
        "_00X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    let tenant = context(&dialplan, "tenant-acme");
    let first = tenant
        .find("include => tenant-acme-out_10\n")
        .expect("include della rotta 10");
    let second = tenant
        .find("include => tenant-acme-out_20\n")
        .expect("include della rotta 20");
    assert!(first < second, "{tenant}");
    assert!(context(&dialplan, "tenant-acme-out_10").contains("exten => _00X.,1,"));
    assert!(context(&dialplan, "tenant-acme-out_20").contains("exten => _0X.,1,"));
}

#[tokio::test]
async fn outbound_dial_applies_strip_and_prepend() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "nazionali",
        10,
        "_0X.",
        1,
        "+39",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    let route = context(&dialplan, "tenant-acme-out_10");
    let set = route
        .find("same => n,Set(CALLERID(num)=")
        .expect("Set del CallerID dopo il marcatore");
    let dial = route
        .find("same => n,Dial(PJSIP/+39${FILTER(0123456789*#+,${EXTEN:1})}@acme-prov)\n")
        .expect("Dial con strip e prepend");
    let hangup = route.find("same => n,Hangup()\n").expect("Hangup finale");
    assert!(set < dial && dial < hangup, "{route}");
}

#[tokio::test]
async fn caller_id_precedence() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_approved_trunk(
        &db,
        "prov",
        "Provider",
        "203.0.113.5",
        5060,
        "",
        "",
        &ip_trunk(Some("+390600000001")),
    )
    .await
    .unwrap();
    create_approved_trunk(
        &db,
        "prov2",
        "Senza CallerID",
        "203.0.113.6",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "conrotta",
        10,
        "_00X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        Some("+390600000002"),
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "contrunk",
        20,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "senza",
        30,
        "_1X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov2"),
        None,
    )
    .await
    .unwrap();
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    assert!(
        set_outbound_caller_id(&db, "100", Some("+390600000003"))
            .await
            .unwrap()
    );

    let (pjsip, dialplan) = generate(&mongo).await;

    // 1. CallerID dell'interno: variabile di canale impostata dall'endpoint.
    let with_own = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    assert!(
        with_own.contains("set_var = YGG_OUT_CID=+390600000003\n"),
        "{with_own}"
    );
    let without_own = typed_section(&pjsip, "acme-101", "endpoint").unwrap();
    assert!(!without_own.contains("YGG_OUT_CID"), "{without_own}");
    // 2. In assenza, quello della rotta.
    assert!(
        context(&dialplan, "tenant-acme-out_10").contains(
            "same => n,Set(CALLERID(num)=${IF($[\"${YGG_OUT_CID}\"!=\"\"]?${YGG_OUT_CID}:+390600000002)})\n"
        ),
        "{dialplan}"
    );
    // 3. Poi quello del trunk.
    assert!(
        context(&dialplan, "tenant-acme-out_20").contains(
            "same => n,Set(CALLERID(num)=${IF($[\"${YGG_OUT_CID}\"!=\"\"]?${YGG_OUT_CID}:+390600000001)})\n"
        ),
        "{dialplan}"
    );
    // Nessuno dei tre: resta il numero del chiamante.
    assert!(
        context(&dialplan, "tenant-acme-out_30").contains(
            "same => n,Set(CALLERID(num)=${IF($[\"${YGG_OUT_CID}\"!=\"\"]?${YGG_OUT_CID}:${FILTER(0123456789+,${CALLERID(num)})})})\n"
        ),
        "{dialplan}"
    );
}

#[tokio::test]
async fn ip_trunk_has_identify_and_no_registration() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_approved_trunk(
        &db,
        "prov",
        "Provider",
        "203.0.113.5",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();
    create_approved_trunk(
        &db,
        "other",
        "Altro IP",
        "198.51.100.7",
        5070,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();
    create_approved_trunk(
        &db,
        "v6",
        "IPv6",
        "2001:db8::1",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let identify = typed_section(&pjsip, "acme-prov", "identify").expect("identify");
    assert!(identify.contains("match = 203.0.113.5\n"), "{identify}");
    assert!(identify.contains("endpoint = acme-prov\n"), "{identify}");
    let other = typed_section(&pjsip, "acme-other", "identify").expect("identify");
    assert!(other.contains("match = 198.51.100.7\n"), "{other}");
    assert!(other.contains("endpoint = acme-other\n"), "{other}");
    assert!(!pjsip.contains("type = registration"), "{pjsip}");
    assert!(!pjsip.contains("type = auth"), "{pjsip}");
    assert!(!pjsip.contains("outbound_auth"), "{pjsip}");
    let endpoint = typed_section(&pjsip, "acme-prov", "endpoint").unwrap();
    assert!(
        endpoint.contains("context = from-trunk-acme-prov\n"),
        "{endpoint}"
    );
    assert!(endpoint.contains("aors = acme-prov\n"), "{endpoint}");
    assert!(endpoint.contains("identify_by = ip\n"), "{endpoint}");
    let v6 = typed_section(&pjsip, "acme-v6", "aor").unwrap();
    assert!(v6.contains("contact = sip:[2001:db8::1]:5060\n"), "{v6}");
    let v6 = typed_section(&pjsip, "acme-v6", "identify").unwrap();
    assert!(v6.contains("match = 2001:db8::1\n"), "{v6}");
    let aor = typed_section(&pjsip, "acme-other", "aor").unwrap();
    assert!(aor.contains("contact = sip:198.51.100.7:5070\n"), "{aor}");
}

/// Fix C2: più tenant possono registrarsi sullo stesso provider. Una
/// `identify` per host farebbe vincere il primo tenant su tutte le chiamate
/// in entrata; con `line = yes` Asterisk riconosce l'endpoint dal parametro
/// `line` del Contact registrato, diverso per ogni registrazione.
#[tokio::test]
async fn registration_trunk_identifies_by_line_not_by_ip() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(
        &db,
        "prov",
        "Provider",
        "sip.provider.test",
        5060,
        "u1",
        "s1",
    )
    .await
    .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let registration = typed_section(&pjsip, "acme-prov", "registration").expect("registration");
    assert!(registration.contains("outbound_auth = acme-prov\n"));
    assert!(registration.contains("client_uri = sip:u1@sip.provider.test:5060\n"));
    assert!(registration.contains("line = yes\n"), "{registration}");
    assert!(
        registration.contains("endpoint = acme-prov\n"),
        "{registration}"
    );
    let auth = typed_section(&pjsip, "acme-prov", "auth").expect("auth");
    assert!(auth.contains("username = u1\n") && auth.contains("password = s1\n"));
    assert!(
        !pjsip.contains("type = identify"),
        "nessuna identify per un trunk con registrazione:\n{pjsip}"
    );
    let endpoint = typed_section(&pjsip, "acme-prov", "endpoint").unwrap();
    for line in [
        "context = from-trunk-acme-prov\n",
        "outbound_auth = acme-prov\n",
        "identify_by = ip\n",
        "from_user = u1\n",
        "from_domain = sip.provider.test\n",
        "send_pai = yes\n",
        "trust_id_outbound = yes\n",
    ] {
        assert!(endpoint.contains(line), "{line}{endpoint}");
    }
}

/// Fix C2: lo stesso provider in due tenant (o due volte nello stesso). Con
/// registrazione: nessuna identify, una `line` per registrazione. Per IP:
/// nessuna identify per l'host ripetuto, perché il primo trunk prenderebbe
/// le chiamate di tutti; resta quella degli host unici.
#[tokio::test]
async fn shared_provider_host_never_gets_an_identify() {
    let mongo = common::start().await;
    for slug in ["acme", "beta"] {
        make_active_tenant(&mongo.ctx, slug, slug).await;
        let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
        create_trunk(
            &db,
            "reg",
            "Registrazione",
            "sip.provider.test",
            5060,
            "u",
            "p",
        )
        .await
        .unwrap();
        create_approved_trunk(
            &db,
            "ip",
            "Per IP",
            "203.0.113.5",
            5060,
            "",
            "",
            &ip_trunk(None),
        )
        .await
        .unwrap();
    }
    let acme = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    // Stesso IP scritto in due forme (un trunk ip accetta solo un IP,
    // fix-wave I3): è lo stesso host.
    for (name, host) in [("dup1", "2001:db8::20"), ("dup2", "2001:DB8:0::20")] {
        create_approved_trunk(&acme, name, "Doppio", host, 5060, "", "", &ip_trunk(None))
            .await
            .unwrap();
    }
    create_approved_trunk(
        &acme,
        "unico",
        "Unico",
        "198.51.100.9",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    for slug in ["acme", "beta"] {
        let registration = typed_section(&pjsip, &format!("{slug}-reg"), "registration").unwrap();
        assert!(registration.contains("line = yes\n"), "{registration}");
        assert!(
            registration.contains(&format!("endpoint = {slug}-reg\n")),
            "{registration}"
        );
    }
    let identifies: Vec<(String, String)> = sections(&pjsip)
        .into_iter()
        .filter(|(_, body)| body.contains("type = identify\n"))
        .collect();
    assert_eq!(identifies.len(), 1, "{identifies:?}");
    assert_eq!(identifies[0].0, "acme-unico");
    assert!(identifies[0].1.contains("match = 198.51.100.9\n"));
    // Gli endpoint restano: le chiamate in uscita funzionano comunque.
    for name in ["acme-ip", "beta-ip", "acme-dup1", "acme-dup2"] {
        assert!(typed_section(&pjsip, name, "endpoint").is_some(), "{name}");
    }
}

#[tokio::test]
async fn inbound_routes_generate_from_trunk_context() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_queue(
        &db,
        "600",
        "Supporto",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_inbound_route(
        &db,
        "tutto",
        "prov",
        "any",
        &to(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345678",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    let inbound = context(&dialplan, "from-trunk-acme-prov");
    let exact = inbound
        .find("exten => 0612345678,1,UserEvent(YggStep,kind: inbound_route,route: ufficio,trunk: prov,did: ${FILTER(0-9+,${EXTEN})})\nsame => n,Dial(PJSIP/acme-100)\n")
        .expect("DID esatto");
    let any = inbound
        .find("exten => _[+0-9].,1,UserEvent(YggStep,kind: inbound_route,route: tutto,trunk: prov,did: ${FILTER(0-9+,${EXTEN})})\nsame => n,UserEvent(YggStep,kind: queue,queue: 600)\nsame => n,Queue(acme-600)\n")
        .expect("ramo any");
    let s = inbound
        .find("exten => s,1,UserEvent(YggStep,kind: inbound_route,route: tutto,trunk: prov,did: ${FILTER(0-9+,${EXTEN})})\nsame => n,UserEvent(YggStep,kind: queue,queue: 600)\nsame => n,Queue(acme-600)\n")
        .expect("Request-URI senza numero (registrazione) verso la rotta any");
    let unrouted = inbound
        .find("exten => _[+0-9a-zA-Z*#]!,1,Log(NOTICE,")
        .expect("ramo per DID senza rotta");
    let hangup = inbound.find("same => n,Hangup(1)\n").expect("Hangup(1)");
    assert!(
        exact < any && any < s && s < unrouted && unrouted < hangup,
        "{inbound}"
    );
    // `h` chiude alla priorità 1 senza toccare la causa: con un solo `NoOp()`
    // la priorità 2 di `h` veniva dal ramo finale (`Hangup(1)`) e ogni
    // chiamata in entrata finiva con la causa 1 al posto di quella vera
    // (visto su Asterisk 22.11 nel test di installazione).
    assert!(inbound.contains("exten => h,1,Hangup()\n"), "{inbound}");
    assert!(!inbound.contains("exten => h,1,NoOp()"), "{inbound}");
}

#[tokio::test]
async fn tenants_never_include_each_other() {
    let mongo = common::start().await;
    for slug in ["acme", "beta"] {
        make_active_tenant(&mongo.ctx, slug, slug).await;
        let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
        create_extension(&db, "100", "Uno", slug).await.unwrap();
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
            &yggdrasil_telephony::route::TrunkGroup::single("prov"),
            None,
        )
        .await
        .unwrap();
        create_inbound_route(
            &db,
            "tutto",
            "prov",
            "any",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
    }

    let (_, dialplan) = generate(&mongo).await;

    let mut checked = 0;
    for (name, body) in sections(&dialplan) {
        let (own, other) = if name.starts_with("tenant-acme") || name.starts_with("from-trunk-acme")
        {
            ("acme", "beta")
        } else {
            ("beta", "acme")
        };
        // Gli `include` restano nel tenant: il context interno e le rotte
        // (Fase 2: `tenant-{slug}-sys_internal`).
        for line in body.lines().filter(|line| line.starts_with("include")) {
            assert!(
                line.starts_with(&format!("include => tenant-{own}-out_"))
                    || line == format!("include => tenant-{own}-sys_internal"),
                "[{name}]: {line}"
            );
        }
        assert!(
            !body.contains(&format!("tenant-{other}")),
            "[{name}]\n{body}"
        );
        assert!(
            !body.contains(&format!("PJSIP/{other}-")),
            "[{name}]\n{body}"
        );
        assert!(!body.contains(&format!("@{other}-")), "[{name}]\n{body}");
        checked += 1;
    }
    assert_eq!(checked, 8, "{dialplan}");
}

/// Controllo dei riferimenti e scrittura non sono atomici (vedi
/// `route.rs`): una rotta può puntare a un trunk o a una destinazione
/// cancellati nel frattempo. La generazione salta la rotta e non fallisce.
#[tokio::test]
async fn orphan_routes_are_skipped_without_failing() {
    use mongodb::bson::doc;
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    create_queue(&db, "600", "Coda", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_trunk(&db, "gone", "Sparito", "sip.gone.test", 5060, "u", "p")
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "buona",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "orfana",
        20,
        "_00X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("gone"),
        None,
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "buona",
        "prov",
        "111",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "senzaint",
        "prov",
        "222",
        &to(DestinationKind::Extension, "101"),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "senzacoda",
        "prov",
        "333",
        &to(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "senzatrunk",
        "gone",
        "444",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();
    // Cancellazioni dirette, come se fossero avvenute in concorrenza.
    db.collection::<mongodb::bson::Document>("trunks")
        .delete_one(doc! { "_id": "gone" })
        .await
        .unwrap();
    db.collection::<mongodb::bson::Document>("extensions")
        .delete_one(doc! { "_id": "101" })
        .await
        .unwrap();
    db.collection::<mongodb::bson::Document>("queues")
        .delete_one(doc! { "_id": "600" })
        .await
        .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    let tenant = context(&dialplan, "tenant-acme");
    assert!(
        tenant.contains("include => tenant-acme-out_10\n"),
        "{tenant}"
    );
    assert!(!dialplan.contains("tenant-acme-out_20"), "{dialplan}");
    assert!(!dialplan.contains("gone"), "{dialplan}");
    let inbound = context(&dialplan, "from-trunk-acme-prov");
    assert!(
        inbound.contains("exten => 111,1,UserEvent(YggStep,kind: inbound_route,route: buona,trunk: prov,did: ${FILTER(0-9+,${EXTEN})})\nsame => n,Dial(PJSIP/acme-100)\n"),
        "{inbound}"
    );
    assert!(!inbound.contains("exten => 222,"), "{inbound}");
    assert!(!inbound.contains("exten => 333,"), "{inbound}");
    assert!(!dialplan.contains("exten => 444,"), "{dialplan}");
}

/// Fix I1: con la registrazione la Request-URI può essere `s`; un DID può
/// avere un solo carattere o contenere `*` e `#`. Senza rotta `any` tutti
/// finiscono nel ramo che registra e chiude, non in un 404 muto. `h` ha un
/// `exten` proprio: il ramo finale lo prenderebbe a ogni riaggancio.
#[tokio::test]
async fn unrouted_s_and_short_dids_reach_the_catch_all() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345678",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    let inbound = context(&dialplan, "from-trunk-acme-prov");
    assert_eq!(
        inbound,
        "exten => 0612345678,1,UserEvent(YggStep,kind: inbound_route,route: ufficio,trunk: prov,did: ${FILTER(0-9+,${EXTEN})})\n\
         same => n,Dial(PJSIP/acme-100)\n\
         exten => h,1,Hangup()\n\
         exten => _[+0-9a-zA-Z*#]!,1,Log(NOTICE,tenant acme: DID ${FILTER(0-9a-zA-Z+*#,${EXTEN})} senza rotta sul trunk prov)\n\
         same => n,Hangup(1)\n\n"
    );
}

/// Fix I2: documenti scritti direttamente in MongoDB (dati vecchi, import,
/// errori) non passano dai validatori della creazione. La generazione li
/// valida di nuovo: rotte e trunk non validi saltati, CallerID ignorati,
/// nessuna riga o sezione iniettata.
#[tokio::test]
async fn raw_documents_with_invalid_values_never_reach_the_config() {
    use mongodb::bson::{DateTime, Document, doc};
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    let now = DateTime::now();
    let trunk = |name: &str, host: &str, caller_id: &str| {
        doc! {
            "_id": name, "display_name": "x", "host": host, "port": 5060,
            "username": "", "password": "", "auth_mode": "ip", "approval": "approved",
            "caller_id": caller_id, "created_at": now,
        }
    };
    db.collection::<Document>("trunks")
        .insert_many([
            trunk("evilhost", "1.2.3.4\n[x]", "+391"),
            trunk("net", "0.0.0.0/0", "+391"),
            trunk("list", "1.2.3.4,0.0.0.0/0", "+391"),
            trunk("badcid", "203.0.113.7", "1\n[x]"),
            // Fix-wave I3: un trunk ip con un nome invece di un IP.
            trunk("byname", "sip.other.test", "+391"),
        ])
        .await
        .unwrap();
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "outbound_caller_id": "1\nset_var=X" } },
        )
        .await
        .unwrap();
    let route =
        |name: &str, priority: i64, pattern: &str, prepend: &str, trunk: &str, cid: &str| {
            doc! {
                "_id": name, "priority": priority, "pattern": pattern, "strip": 0,
                "prepend": prepend, "trunk": trunk, "caller_id": cid, "created_at": now,
            }
        };
    db.collection::<Document>("outbound_routes")
        .insert_many([
            route("badpattern", 10, "_0X.,1,Hangup\n[x]", "", "prov", "+392"),
            route("badprepend", 20, "_1X.", "1)\n", "prov", "+392"),
            route("badroutecid", 30, "_2X.", "", "prov", "1\n[x]"),
            route("badtrunkcid", 40, "_3X.", "", "badcid", "1;x"),
            route("viahost", 50, "_4X.", "", "evilhost", "+392"),
        ])
        .await
        .unwrap();
    db.collection::<Document>("inbound_routes")
        .insert_many([
            doc! {
                "_id": "baddid", "trunk": "prov", "did": "1\n[evil]",
                "destination": { "kind": "extension", "number": "100" }, "created_at": now,
            },
            doc! {
                "_id": "baddest", "trunk": "prov", "did": "555",
                "destination": { "kind": "extension", "number": "100)\n[evil]" },
                "created_at": now,
            },
        ])
        .await
        .unwrap();

    let (pjsip, dialplan) = generate(&mongo).await;

    // Trunk con host non valido saltati del tutto; quello con CallerID non
    // valido resta.
    for (name, _) in sections(&pjsip) {
        assert!(
            [
                "global",
                "transport-udp",
                "transport-tcp",
                "acme-100",
                "acme-prov",
                "acme-badcid"
            ]
            .contains(&name.as_str()),
            "sezione inattesa [{name}] in pjsip.conf:\n{pjsip}"
        );
    }
    assert!(
        !pjsip.contains("0.0.0.0/0")
            && !pjsip.contains("1.2.3.4")
            && !pjsip.contains("sip.other.test"),
        "{pjsip}"
    );
    let endpoint = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    assert!(!endpoint.contains("set_var"), "{endpoint}");
    assert!(!pjsip.contains("set_var=X"), "{pjsip}");

    // Rotte non valide saltate; CallerID non valido ignorato (ripiego al
    // numero del chiamante, perché anche il trunk non ne ha uno valido).
    let dialplan_sections: Vec<String> = sections(&dialplan)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        dialplan_sections,
        [
            "tenant-acme",
            "tenant-acme-sys_internal",
            "tenant-acme-out_30",
            "tenant-acme-out_40",
            "from-trunk-acme-prov",
            "from-trunk-acme-badcid",
        ],
        "{dialplan}"
    );
    let fallback = "?${YGG_OUT_CID}:${FILTER(0123456789+,${CALLERID(num)})})})\n";
    assert!(
        context(&dialplan, "tenant-acme-out_30").contains(fallback),
        "{dialplan}"
    );
    assert!(
        context(&dialplan, "tenant-acme-out_40").contains(fallback),
        "{dialplan}"
    );
    let inbound = context(&dialplan, "from-trunk-acme-prov");
    assert!(!inbound.contains("Dial("), "{inbound}");
    for injected in ["[x]", "[evil]", "Hangup\n", "PJSIP/1)", "set_var=X"] {
        assert!(!dialplan.contains(injected), "{injected}:\n{dialplan}");
    }
}

/// Fix round 2: un trunk per IP che condivide l'host con un trunk con
/// registrazione (anche di un altro tenant) non riceve la identify: le
/// INVITE del provider senza `;line=` finirebbero al trunk per IP. Gli IP
/// si confrontano in forma canonica (`2001:db8:0::1` = `2001:db8::1`).
#[tokio::test]
async fn ip_trunk_sharing_host_with_any_other_trunk_gets_no_identify() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "beta", "Beta").await;
    let acme = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_trunk(&acme, "reg", "R", "203.0.113.20", 5060, "u", "p")
        .await
        .unwrap();
    create_approved_trunk(
        &beta,
        "ip",
        "I",
        "203.0.113.20",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();
    create_approved_trunk(
        &acme,
        "v6a",
        "V6",
        "2001:db8::1",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();
    create_approved_trunk(
        &beta,
        "v6b",
        "V6",
        "2001:db8:0::1",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    assert!(!pjsip.contains("type = identify"), "{pjsip}");
    for name in ["acme-reg", "beta-ip", "acme-v6a", "beta-v6b"] {
        assert!(typed_section(&pjsip, name, "endpoint").is_some(), "{name}");
    }
}

/// Fix round 2: `from_domain` è la parte host di un URI SIP; un IPv6 va fra
/// parentesi quadre come in `server_uri` e `contact`.
#[tokio::test]
async fn registration_trunk_with_ipv6_host_brackets_from_domain() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "v6", "V6", "2001:db8::5", 5060, "u", "p")
        .await
        .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let endpoint = typed_section(&pjsip, "acme-v6", "endpoint").unwrap();
    assert!(
        endpoint.contains("from_domain = [2001:db8::5]\n"),
        "{endpoint}"
    );
    let registration = typed_section(&pjsip, "acme-v6", "registration").unwrap();
    assert!(
        registration.contains("server_uri = sip:[2001:db8::5]:5060\n"),
        "{registration}"
    );
}

/// Il media resta su Asterisk per ogni endpoint (interni e trunk di entrambe
/// le modalità): con `direct_media` (default di Asterisk `yes`) Asterisk
/// manderebbe una re-INVITE a ciascun lato di ogni chiamata collegata per
/// far passare l'RTP direttamente fra telefoni e provider, che su reti
/// diverse (tenant ospitati, NAT) non si raggiungono. Visto con SIPp contro
/// Asterisk 22.11 nel test end-to-end (Task 7).
#[tokio::test]
async fn every_endpoint_keeps_media_through_asterisk() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    create_trunk(&db, "reg", "R", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_approved_trunk(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_trunk(None))
        .await
        .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    for name in ["acme-100", "acme-reg", "acme-ip"] {
        let endpoint = typed_section(&pjsip, name, "endpoint").expect("endpoint");
        assert!(
            endpoint.contains("direct_media = no\n"),
            "{name}:\n{endpoint}"
        );
    }
}

/// Fix C1 (review finale): il numero composto da un interno entrava così
/// com'era nell'argomento di `Dial`. Con un pattern `_0X.` l'interno 100 di
/// acme che compone `01&PJSIP/beta-100&PJSIP/x` faceva squillare un interno
/// di beta (o usciva da un trunk di un altro tenant): `&` separa le
/// destinazioni di `Dial`. Ogni `${EXTEN}` e ogni dato del chiamante dentro
/// l'argomento di un'applicazione passa da `FILTER` con i soli caratteri
/// ammessi.
#[tokio::test]
async fn caller_data_in_application_arguments_is_always_filtered() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "tutto",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "strip",
        20,
        "_9X.",
        1,
        "+39",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345678",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    assert!(
        dialplan.contains("same => n,Dial(PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-prov)\n"),
        "{dialplan}"
    );
    assert!(
        dialplan
            .contains("same => n,Dial(PJSIP/+39${FILTER(0123456789*#+,${EXTEN:1})}@acme-prov)\n"),
        "{dialplan}"
    );
    // Nessun `${EXTEN` o `${CALLERID(` fuori da un `FILTER`: tolti i
    // `FILTER(...,${EXTEN...})` e `FILTER(...,${CALLERID(num)})` non ne
    // resta nessuno.
    let mut rest = dialplan.clone();
    for filtered in [
        "${FILTER(0123456789*#+,${EXTEN:0})}",
        "${FILTER(0123456789*#+,${EXTEN:1})}",
        "${FILTER(0123456789+,${CALLERID(num)})}",
        "${FILTER(0-9a-zA-Z+*#,${EXTEN})}",
        // DID nel marcatore del registro chiamate.
        "${FILTER(0-9+,${EXTEN})}",
    ] {
        rest = rest.replace(filtered, "");
    }
    // `CALLERID(num)=` come destinazione di `Set` non è un dato letto.
    rest = rest.replace("Set(CALLERID(num)=", "Set(");
    assert!(!rest.contains("${EXTEN"), "{rest}");
    assert!(!rest.contains("CALLERID("), "{rest}");
}

/// Fix I2 (review finale): gli slug possono contenere `-`, quindi il
/// context `tenant-acme-out-1` della rotta 1 di acme coincideva con il
/// context `tenant-acme-out-1` del tenant `acme-out-1`. Il separatore della
/// priorità è `_`, che uno slug non può contenere. Nessun nome generato
/// (context, sezione PJSIP dello stesso tipo, coda) è condiviso da due
/// tenant e nessun context include quello di un altro tenant.
#[tokio::test]
async fn slugs_with_dashes_never_share_generated_names() {
    let mongo = common::start().await;
    for slug in ["acme", "acme-out-1"] {
        make_active_tenant(&mongo.ctx, slug, slug).await;
        let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
        create_extension(&db, "100", "Uno", slug).await.unwrap();
        create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
            .await
            .unwrap();
        create_queue(
            &db,
            "200",
            "Coda",
            QueueStrategy::RingAll,
            vec!["100".to_string()],
        )
        .await
        .unwrap();
        create_outbound_route(
            &db,
            "uscita",
            1,
            "_0X.",
            0,
            "",
            &yggdrasil_telephony::route::TrunkGroup::single("prov"),
            None,
        )
        .await
        .unwrap();
        create_inbound_route(
            &db,
            "tutto",
            "prov",
            "any",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
    }

    let tmp = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, tmp.path()).await.unwrap();
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();

    let contexts: Vec<String> = sections(&dialplan).into_iter().map(|(n, _)| n).collect();
    let unique: std::collections::HashSet<&String> = contexts.iter().collect();
    assert_eq!(unique.len(), contexts.len(), "context doppi:\n{dialplan}");
    let mut typed: Vec<(String, String)> = sections(&pjsip)
        .into_iter()
        .map(|(name, body)| {
            let kind = body
                .lines()
                .find_map(|line| line.strip_prefix("type = "))
                .unwrap_or_default()
                .to_string();
            (name, kind)
        })
        .collect();
    let total = typed.len();
    typed.sort();
    typed.dedup();
    assert_eq!(typed.len(), total, "sezioni doppie:\n{pjsip}");
    let queue_names: Vec<String> = sections(&queues).into_iter().map(|(n, _)| n).collect();
    assert_eq!(queue_names, ["acme-200", "acme-out-1-200"], "{queues}");

    let acme = context(&dialplan, "tenant-acme");
    assert!(acme.contains("include => tenant-acme-out_1\n"), "{acme}");
    assert!(
        context(&dialplan, "tenant-acme-sys_internal")
            .contains("exten => 100,1,Dial(PJSIP/acme-100)\n"),
        "{dialplan}"
    );
    let other = context(&dialplan, "tenant-acme-out-1");
    assert!(
        other.contains("include => tenant-acme-out-1-out_1\n"),
        "{other}"
    );
    assert!(
        context(&dialplan, "tenant-acme-out-1-sys_internal")
            .contains("exten => 100,1,Dial(PJSIP/acme-out-1-100)\n"),
        "{dialplan}"
    );
    for (name, body) in [("tenant-acme", &acme), ("tenant-acme-out-1", &other)] {
        let includes: Vec<&str> = body
            .lines()
            .filter(|line| line.starts_with("include"))
            .collect();
        let internal = format!("include => {name}-sys_internal");
        let expected = format!("include => {name}-out_1");
        assert_eq!(includes, [internal.as_str(), expected.as_str()], "[{name}]");
    }
    assert!(
        context(&dialplan, "tenant-acme-out_1").contains("@acme-prov)\n"),
        "{dialplan}"
    );
    assert!(
        context(&dialplan, "tenant-acme-out-1-out_1").contains("@acme-out-1-prov)\n"),
        "{dialplan}"
    );
}

/// Fix I4 (review finale): i telefoni stanno spesso dietro un NAT. Senza
/// `rtp_symmetric`, `force_rport` e `rewrite_contact` Asterisk risponde e
/// manda l'RTP all'indirizzo privato dichiarato nel Contact e nell'SDP.
#[tokio::test]
async fn extension_endpoints_handle_nat() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();

    let (pjsip, _) = generate(&mongo).await;

    let endpoint = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    for option in [
        "rtp_symmetric = yes\n",
        "force_rport = yes\n",
        "rewrite_contact = yes\n",
    ] {
        assert!(endpoint.contains(option), "{option}{endpoint}");
    }
}

/// rtp_timeout (review finale): se un telefono o il provider spariscono
/// senza BYE il canale resterebbe aperto per sempre (e con lui la chiamata
/// attiva e il trunk occupato). Asterisk chiude il canale dopo 120 s senza
/// RTP, 600 s se la chiamata è in attesa.
#[tokio::test]
async fn every_endpoint_has_rtp_timeouts() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_trunk(&db, "reg", "R", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_approved_trunk(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_trunk(None))
        .await
        .unwrap();

    let (pjsip, _) = generate(&mongo).await;

    for name in ["acme-100", "acme-reg", "acme-ip"] {
        let endpoint = typed_section(&pjsip, name, "endpoint").expect("endpoint");
        assert!(
            endpoint.contains("rtp_timeout = 120\n"),
            "{name}:\n{endpoint}"
        );
        assert!(
            endpoint.contains("rtp_timeout_hold = 600\n"),
            "{name}:\n{endpoint}"
        );
    }
}

/// Solo i trunk `ip` approvati entrano nella configurazione: in attesa e
/// rifiutati non hanno endpoint, identify né context, e le rotte che li
/// usano sono saltate. Un trunk in attesa sullo stesso host di uno
/// approvato (di un altro tenant) non gli toglie la identify.
#[tokio::test]
async fn only_approved_ip_trunks_are_generated() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "beta", "Beta").await;
    let acme = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&acme, "100", "Uno", "acme").await.unwrap();
    for (name, host) in [
        ("attesa", "203.0.113.5"),
        ("rifiutato", "203.0.113.6"),
        ("approvato", "203.0.113.7"),
    ] {
        create_trunk_with_options(&acme, name, "T", host, 5060, "", "", &ip_trunk(None))
            .await
            .unwrap();
    }
    assert!(reject_trunk(&acme, "rifiutato", Some("no")).await.unwrap());
    assert!(
        approve_trunk(&acme, "approvato", "203.0.113.7", 5060)
            .await
            .unwrap()
    );
    create_trunk_with_options(
        &beta,
        "gemello",
        "T",
        "203.0.113.7",
        5060,
        "",
        "",
        &ip_trunk(None),
    )
    .await
    .unwrap();
    for (priority, trunk) in [(10, "attesa"), (20, "rifiutato"), (30, "approvato")] {
        create_outbound_route(
            &acme,
            &format!("via_{trunk}"),
            priority,
            &format!("_{}X.", priority / 10),
            0,
            "",
            &yggdrasil_telephony::route::TrunkGroup::single(trunk),
            None,
        )
        .await
        .unwrap();
        create_inbound_route(
            &acme,
            &format!("da_{trunk}"),
            trunk,
            "any",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
    }

    let (pjsip, dialplan) = generate(&mongo).await;

    for (slug, name) in [
        ("acme", "attesa"),
        ("acme", "rifiutato"),
        ("beta", "gemello"),
    ] {
        assert!(
            !pjsip.contains(&format!("[{slug}-{name}]")),
            "{slug}-{name}:\n{pjsip}"
        );
        assert!(
            !dialplan.contains(&format!("from-trunk-{slug}-{name}")),
            "{slug}-{name}:\n{dialplan}"
        );
    }
    assert!(!dialplan.contains("tenant-acme-out_10"), "{dialplan}");
    assert!(!dialplan.contains("tenant-acme-out_20"), "{dialplan}");
    assert!(typed_section(&pjsip, "acme-approvato", "endpoint").is_some());
    let identify = typed_section(&pjsip, "acme-approvato", "identify").expect("identify");
    assert!(identify.contains("match = 203.0.113.7\n"), "{identify}");
    assert!(
        dialplan.contains("[from-trunk-acme-approvato]"),
        "{dialplan}"
    );
    let tenant = context(&dialplan, "tenant-acme");
    assert!(
        tenant.contains("include => tenant-acme-out_30\n"),
        "{tenant}"
    );
    assert!(!tenant.contains("out_10"), "{tenant}");
}

/// Marcatori del percorso per il registro chiamate: `UserEvent(YggStep,…)`
/// all'ingresso di una rotta in entrata e in uscita e prima di ogni
/// `Queue()`. I parametri sono solo nomi già validati e il DID filtrato:
/// nessun numero del chiamante.
#[tokio::test]
async fn cdr_markers_in_dialplan() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_queue(
        &db,
        "600",
        "Supporto",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    create_trunk(
        &db,
        "Telecom",
        "Telecom",
        "sip.provider.test",
        5060,
        "u",
        "p",
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "nazionali",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("Telecom"),
        None,
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "Centralino",
        "Telecom",
        "0612345678",
        &to(DestinationKind::Queue, "600"),
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "tutto",
        "Telecom",
        "any",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();

    let (_, dialplan) = generate(&mongo).await;

    let did = "${FILTER(0-9+,${EXTEN})}";
    let inbound = context(&dialplan, "from-trunk-acme-Telecom");
    assert!(
        inbound.contains(&format!(
            "exten => 0612345678,1,UserEvent(YggStep,kind: inbound_route,route: Centralino,trunk: Telecom,did: {did})\n\
             same => n,UserEvent(YggStep,kind: queue,queue: 600)\n\
             same => n,Queue(acme-600)\n"
        )),
        "{inbound}"
    );
    for exten in ["_[+0-9].", "s"] {
        assert!(
            inbound.contains(&format!(
                "exten => {exten},1,UserEvent(YggStep,kind: inbound_route,route: tutto,trunk: Telecom,did: {did})\n\
                 same => n,Dial(PJSIP/acme-100)\n"
            )),
            "{inbound}"
        );
    }
    let outbound = context(&dialplan, "tenant-acme-out_10");
    assert!(
        outbound.starts_with(
            "exten => _0X.,1,UserEvent(YggStep,kind: outbound_route,route: nazionali,trunk: Telecom)\n\
             same => n,Set(CALLERID(num)="
        ),
        "{outbound}"
    );
    let tenant = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        tenant.contains(
            "exten => 600,1,UserEvent(YggStep,kind: queue,queue: 600)\n\
             same => n,Queue(acme-600)\n"
        ),
        "{tenant}"
    );
    // Nessun dato libero nei parametri: l'unica espansione è il DID filtrato.
    let markers: Vec<&str> = dialplan
        .lines()
        .filter(|line| line.contains("UserEvent("))
        .collect();
    assert_eq!(markers.len(), 6, "{dialplan}");
    for line in markers {
        let params = line.split_once("UserEvent(").unwrap().1;
        assert!(!params.contains("CALLERID"), "{line}");
        assert!(!params.replace(did, "").contains('$'), "{line}");
    }
}

/// Fix round del Task 4: nomi di trunk e numeri di coda entrano nei
/// marcatori `UserEvent(YggStep,…)`, dove `,` e `)` separano i parametri.
/// Documenti scritti a mano con valori non validi sono saltati.
#[tokio::test]
async fn invalid_trunk_names_and_queue_numbers_never_reach_the_markers() {
    use mongodb::bson::{DateTime, Document, doc};
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    let now = DateTime::now();
    db.collection::<Document>("trunks")
        .insert_one(doc! {
            "_id": "bad,kind: x)", "display_name": "x", "host": "203.0.113.9", "port": 5060,
            "username": "", "password": "", "auth_mode": "ip", "approval": "approved",
            "created_at": now,
        })
        .await
        .unwrap();
    db.collection::<yggdrasil_telephony::queue::Queue>("queues")
        .insert_one(yggdrasil_telephony::queue::Queue {
            number: "6,kind: x)".to_string(),
            display_name: "Rotta".to_string(),
            strategy: QueueStrategy::RingAll,
            members: vec!["100".to_string()],
            created_at: now,
        })
        .await
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    for file in ["pjsip.conf", "extensions.conf", "queues.conf"] {
        let body = std::fs::read_to_string(tmp.path().join(file)).unwrap();
        assert!(!body.contains("kind: x"), "{file}:\n{body}");
        assert!(!body.contains("bad,"), "{file}:\n{body}");
    }
}

// --- Fase 2, pezzo 1: classi di servizio, più dispositivi, cellulare e
// postazioni condivise ---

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

/// Come [`generate`], più i `warn` scritti durante la generazione. Il
/// subscriber vale per il thread del test (`#[tokio::test]` gira su un
/// solo thread).
async fn generate_logged(mongo: &common::TestMongo) -> (String, String, String) {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .finish();
    let (pjsip, dialplan) = {
        let _guard = tracing::subscriber::set_default(subscriber);
        generate(mongo).await
    };
    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    (pjsip, dialplan, logs)
}

/// Righe `include` di un context, nell'ordine.
fn includes(body: &str) -> Vec<&str> {
    body.lines()
        .filter_map(|line| line.strip_prefix("include => "))
        .collect()
}

/// Tenant con un trunk, due rotte in uscita (`nazionali` 10 `_0X.`,
/// `internaz` 5 `_00X.`), la classe `base` che permette solo `nazionali` e
/// la classe `interni` senza rotte.
async fn tenant_with_routes(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
    make_active_tenant(&mongo.ctx, slug, slug).await;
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
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "internaz",
        5,
        "_00X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_class_of_service(&db, "base", None, &["nazionali".to_string()])
        .await
        .unwrap();
    create_class_of_service(&db, "interni", None, &[])
        .await
        .unwrap();
    db
}

async fn set_options(
    db: &mongodb::Database,
    number: &str,
    class: Option<&str>,
    max_devices: u8,
    mobile: Option<MobileForward>,
    hot_desk: bool,
) {
    assert!(
        set_extension_options(db, number, class, max_devices, mobile.as_ref(), hot_desk)
            .await
            .unwrap()
    );
}

fn mobile(number: &str, mode: MobileMode) -> Option<MobileForward> {
    Some(MobileForward {
        number: number.to_string(),
        mode,
    })
}

#[tokio::test]
async fn extension_without_class_keeps_every_route() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();

    let (pjsip, dialplan) = generate(&mongo).await;

    let endpoint = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    assert!(endpoint.contains("context = tenant-acme\n"), "{endpoint}");
    let tenant = context(&dialplan, "tenant-acme");
    assert_eq!(
        includes(&tenant),
        [
            "tenant-acme-sys_internal",
            "tenant-acme-out_5",
            "tenant-acme-out_10"
        ],
        "{tenant}"
    );
    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains("exten => 100,1,Dial(PJSIP/acme-100)\n"),
        "{internal}"
    );
    assert!(includes(&internal).is_empty(), "{internal}");
}

#[tokio::test]
async fn class_context_includes_only_the_allowed_routes() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    set_options(&db, "100", Some("base"), 1, None, false).await;

    let (pjsip, dialplan) = generate(&mongo).await;

    let endpoint = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    assert!(
        endpoint.contains("context = tenant-acme-cos_base\n"),
        "{endpoint}"
    );
    let other = typed_section(&pjsip, "acme-101", "endpoint").unwrap();
    assert!(other.contains("context = tenant-acme\n"), "{other}");
    let class = context(&dialplan, "tenant-acme-cos_base");
    assert_eq!(
        includes(&class),
        ["tenant-acme-sys_internal", "tenant-acme-out_10"],
        "{class}"
    );
    let none = context(&dialplan, "tenant-acme-cos_interni");
    assert_eq!(includes(&none), ["tenant-acme-sys_internal"], "{none}");
}

/// Review Focus 1: una rotta citata da una classe e poi cancellata (o
/// saltata) non c'è nel context della classe, che resta con le altre; la
/// generazione lo dice con un `warn`.
#[tokio::test]
async fn class_citing_a_missing_route_keeps_the_others_with_a_warning() {
    use mongodb::bson::doc;
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_class_of_service(
        &db,
        "mista",
        None,
        &["internaz".to_string(), "sparita".to_string()],
    )
    .await
    .unwrap();
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    set_options(&db, "100", Some("mista"), 1, None, false).await;
    db.collection::<mongodb::bson::Document>("outbound_routes")
        .delete_one(doc! { "_id": "nazionali" })
        .await
        .unwrap();
    update_class_of_service(
        &db,
        "base",
        None,
        &["nazionali".to_string(), "internaz".to_string()],
    )
    .await
    .unwrap();

    let (_, dialplan, logs) = generate_logged(&mongo).await;

    let mixed = context(&dialplan, "tenant-acme-cos_mista");
    assert_eq!(
        includes(&mixed),
        ["tenant-acme-sys_internal", "tenant-acme-out_5"],
        "{mixed}"
    );
    let base = context(&dialplan, "tenant-acme-cos_base");
    assert_eq!(
        includes(&base),
        ["tenant-acme-sys_internal", "tenant-acme-out_5"],
        "{base}"
    );
    assert!(
        logs.contains("WARN")
            && logs.contains("classe di servizio mista")
            && logs.contains("sparita"),
        "{logs}"
    );
    assert!(logs.contains("nazionali"), "{logs}");
}

/// Decisione del controller: un interno che cita una classe che non esiste
/// più (cancellazione concorrente) non riceve nessuna rotta in uscita, solo
/// il context interno, e la generazione scrive un `warn`.
#[tokio::test]
async fn extension_with_a_missing_class_gets_no_outbound_route() {
    use mongodb::bson::doc;
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_class_of_service(&db, "effimera", None, &["nazionali".to_string()])
        .await
        .unwrap();
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    set_options(&db, "100", Some("effimera"), 1, None, false).await;
    db.collection::<mongodb::bson::Document>("classes_of_service")
        .delete_one(doc! { "_id": "effimera" })
        .await
        .unwrap();

    let (pjsip, dialplan, logs) = generate_logged(&mongo).await;

    let endpoint = typed_section(&pjsip, "acme-100", "endpoint").unwrap();
    assert!(
        endpoint.contains("context = tenant-acme-sys_internal\n"),
        "{endpoint}"
    );
    assert!(!dialplan.contains("cos_effimera"), "{dialplan}");
    assert!(
        logs.contains("WARN") && logs.contains("effimera") && logs.contains("100"),
        "{logs}"
    );
}

#[tokio::test]
async fn max_devices_becomes_max_contacts() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    set_options(&db, "100", None, 3, None, false).await;

    let (pjsip, _) = generate(&mongo).await;

    let aor = typed_section(&pjsip, "acme-100", "aor").unwrap();
    assert!(aor.contains("max_contacts = 3\n"), "{aor}");
    let other = typed_section(&pjsip, "acme-101", "aor").unwrap();
    assert!(other.contains("max_contacts = 1\n"), "{other}");
    // Un telefono che si registra di nuovo (per esempio dopo un riavvio, con
    // un Contact diverso) prende il posto del contatto più vecchio invece di
    // essere rifiutato: con `max_contacts` > 1 Asterisk 22 toglie solo
    // quello (verificato nel Task 7).
    for body in [&aor, &other] {
        assert!(body.contains("remove_existing = yes\n"), "{body}");
    }
}

/// Passi attesi che mettono in `YGG_DIAL` un canale per contatto
/// registrato di `acme-{number}` (vedi `contacts_steps` in `config_gen`).
fn contacts_block(number: &str) -> String {
    format!(
        "exten => {number},1,Set(YGG_CL=${{PJSIP_AOR(acme-{number},contact)}})\n\
         same => n,Set(YGG_DIAL=)\n\
         same => n,Set(YGG_CI=0)\n\
         same => n(contact),Set(YGG_CI=$[${{YGG_CI}} + 1])\n\
         same => n,GotoIf($[${{YGG_CI}} > 5]?contacts)\n\
         same => n,Set(YGG_CC=${{CUT(YGG_CL,\\,,${{YGG_CI}})}})\n\
         same => n,GotoIf($[${{LEN(${{YGG_CC}})}} = 0]?contacts)\n\
         same => n,Set(YGG_CU=${{FILTER(-0-9a-zA-Z.:@_\\;=+[],${{PJSIP_CONTACT(${{YGG_CC}},uri)}})}})\n\
         same => n,GotoIf($[${{LEN(${{YGG_CU}})}} = 0]?contact)\n\
         same => n,Set(YGG_DIAL=${{YGG_DIAL}}&PJSIP/acme-{number}/${{YGG_CU}})\n\
         same => n,Goto(contact)\n\
         same => n(contacts),Set(YGG_DIAL=${{YGG_DIAL:1}})\n\
         same => n,ExecIf($[${{LEN(${{YGG_DIAL}})}} = 0]?Set(YGG_DIAL=PJSIP/acme-{number}))\n"
    )
}

/// `exten` di `number` nel context interno: dalla sua prima riga alla
/// prima riga di un altro `exten`.
fn exten_of(internal: &str, number: &str) -> String {
    let start = format!("exten => {number},1,");
    let mut out = String::new();
    let mut inside = false;
    for line in internal.lines() {
        if line.starts_with(&start) {
            inside = true;
        } else if line.starts_with("exten => ") || line.is_empty() {
            inside = false;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[tokio::test]
async fn several_phones_ring_every_registered_contact() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    set_options(&db, "100", None, 3, None, false).await;
    create_trunk(
        &db,
        "entrata",
        "Entrata",
        "sip.entrata.test",
        5060,
        "u",
        "p",
    )
    .await
    .unwrap();
    for (name, did, number) in [("a", "0612345678", "100"), ("b", "0612345679", "101")] {
        create_inbound_route(
            &db,
            name,
            "entrata",
            did,
            &to(DestinationKind::Extension, number),
        )
        .await
        .unwrap();
    }

    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert_eq!(
        exten_of(&internal, "100"),
        format!("{}same => n,Dial(${{YGG_DIAL}})\n", contacts_block("100")),
        "{internal}"
    );
    // Un solo telefono: il `Dial` della Fase 1, invariato.
    assert_eq!(
        exten_of(&internal, "101"),
        "exten => 101,1,Dial(PJSIP/acme-101)\n"
    );
    // La rotta in entrata verso 100 passa dal suo `exten`, quella verso
    // 101 resta un `Dial` diretto.
    let inbound = context(&dialplan, "from-trunk-acme-entrata");
    assert!(
        inbound.contains("same => n,Goto(tenant-acme-sys_internal,100,1)\n"),
        "{inbound}"
    );
    assert!(
        inbound.contains("same => n,Dial(PJSIP/acme-101)\n"),
        "{inbound}"
    );
    assert!(!inbound.contains("PJSIP/acme-100"), "{inbound}");
    // Mai PJSIP_DIAL_CONTACTS: restituirebbe gli URI non filtrati.
    assert!(!dialplan.contains("PJSIP_DIAL_CONTACTS"), "{dialplan}");
}

#[tokio::test]
async fn several_phones_with_desk_and_mobile_keep_one_dial() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "200", "Sala", "acme").await.unwrap();
    set_options(
        &db,
        "100",
        Some("base"),
        2,
        mobile("0331234567", MobileMode::Together),
        false,
    )
    .await;
    set_options(&db, "200", None, 1, None, true).await;

    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    let expected = format!(
        "{}same => n,Set(YGG_AT=${{FILTER(0-9a-zA-Z_,${{DB(ygg/acme/at/100)}})}})\n\
         same => n,GotoIf($[\"${{YGG_AT}}\"=\"\"]?dial)\n\
         same => n,GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB(ygg/acme/hotdesk/${{YGG_AT}})}})}}\"!=\"100\"]?dial)\n\
         same => n,GotoIf($[! ${{DIALPLAN_EXISTS(tenant-acme-desk_${{YGG_AT}})}}]?dial)\n\
         same => n,Set(YGG_DIAL=${{YGG_DIAL}}&PJSIP/acme-${{YGG_AT}})\n\
         same => n(dial),Dial(${{YGG_DIAL}}&Local/0331234567@tenant-acme-mob_100)\n",
        contacts_block("100")
    );
    assert_eq!(exten_of(&internal, "100"), expected, "{internal}");
    // La postazione ha sempre un solo telefono.
    assert_eq!(
        exten_of(&internal, "200"),
        "exten => 200,1,Dial(PJSIP/acme-200)\n"
    );
}

#[tokio::test]
async fn mobile_together_rings_with_the_phones_through_the_class() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension_with_caller_id(&db, "100", "Mario Rossi", "acme", Some("+390612345678"))
        .await
        .unwrap();
    set_options(
        &db,
        "100",
        Some("base"),
        2,
        mobile("0331234567", MobileMode::Together),
        false,
    )
    .await;

    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    let dials: Vec<&str> = internal
        .lines()
        .filter(|line| line.contains("Dial("))
        .collect();
    // Due telefoni: `YGG_DIAL` ha un canale per contatto registrato.
    assert_eq!(
        dials,
        ["same => n,Dial(${YGG_DIAL}&Local/0331234567@tenant-acme-mob_100)"],
        "{internal}"
    );
    let mobile = context(&dialplan, "tenant-acme-mob_100");
    assert_eq!(
        mobile,
        "exten => 0331234567,1,Set(CALLERID(num)=100)\n\
         same => n,Set(CALLERID(name)=Mario Rossi)\n\
         same => n,Set(YGG_OUT_CID=+390612345678)\n\
         same => n,UserEvent(YggStep,kind: ring,extension: 100,number: 0331234567)\n\
         same => n,Goto(tenant-acme-cos_base,0331234567,1)\n\n"
    );
}

#[tokio::test]
async fn mobile_after_rings_later_and_phones_at_once() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    set_options(
        &db,
        "100",
        None,
        1,
        mobile("0331234567", MobileMode::After { seconds: 20 }),
        false,
    )
    .await;

    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal
            .contains("exten => 100,1,Dial(PJSIP/acme-100&Local/0331234567@tenant-acme-mob_100)\n"),
        "{internal}"
    );
    let mobile = context(&dialplan, "tenant-acme-mob_100");
    let wait = mobile.find("same => n,Wait(20)\n").expect("ritardo");
    let ring = mobile.find("UserEvent(YggStep,kind: ring,").unwrap();
    let goto = mobile
        .find("same => n,Goto(tenant-acme,0331234567,1)\n")
        .expect("senza classe il cellulare esce da tenant-acme");
    assert!(wait < ring && ring < goto, "{mobile}");
    // Senza CallerID in uscita dell'interno, quello del canale non resta.
    assert!(mobile.contains("same => n,Set(YGG_OUT_CID=)\n"), "{mobile}");
}

/// Review Focus 2: con la classe dell'interno nessuna rotta raggiunge il
/// cellulare. Nessun canale verso il cellulare e un `warn`.
#[tokio::test]
async fn unreachable_mobile_never_rings_and_warns() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    set_options(
        &db,
        "100",
        Some("interni"),
        1,
        mobile("0331234567", MobileMode::Together),
        false,
    )
    .await;
    // Nessuna rotta, nemmeno senza classe, per un numero che inizia con 3.
    set_options(
        &db,
        "101",
        None,
        1,
        mobile("3331234567", MobileMode::Together),
        false,
    )
    .await;

    let (_, dialplan, logs) = generate_logged(&mongo).await;

    assert!(!dialplan.contains("Local/"), "{dialplan}");
    assert!(!dialplan.contains("mob_"), "{dialplan}");
    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains("exten => 100,1,Dial(PJSIP/acme-100)\n"),
        "{internal}"
    );
    assert!(
        logs.contains("WARN") && logs.contains("0331234567") && logs.contains("3331234567"),
        "{logs}"
    );
}

/// Il cellulare squilla per le chiamate dirette e da rotta in entrata, mai
/// per le code.
#[tokio::test]
async fn queues_never_ring_the_members_mobile() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    set_options(
        &db,
        "100",
        None,
        1,
        mobile("0331234567", MobileMode::Together),
        false,
    )
    .await;
    create_queue(
        &db,
        "600",
        "Coda",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    create_inbound_route(
        &db,
        "diretta",
        "prov",
        "111",
        &to(DestinationKind::Extension, "100"),
    )
    .await
    .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, tmp.path()).await.unwrap();
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();

    assert!(queues.contains("member => PJSIP/acme-100\n"), "{queues}");
    assert!(!queues.contains("Local"), "{queues}");
    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains(
            "exten => 600,1,UserEvent(YggStep,kind: queue,queue: 600)\nsame => n,Queue(acme-600)\n"
        ),
        "{internal}"
    );
    // La rotta in entrata passa dall'exten dell'interno, che fa squillare
    // anche il cellulare.
    let inbound = context(&dialplan, "from-trunk-acme-prov");
    assert!(
        inbound.contains("same => n,Goto(tenant-acme-sys_internal,100,1)\n"),
        "{inbound}"
    );
}

/// Tenant con la postazione 200 (classe `interni`) e gli interni 100 (con
/// PIN 97531, classe `base`) e 101 (senza PIN).
async fn tenant_with_desk(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
    let db = tenant_with_routes(mongo, slug).await;
    create_extension(&db, "100", "Mario Rossi", slug)
        .await
        .unwrap();
    create_extension(&db, "101", "Due", slug).await.unwrap();
    create_extension(&db, "200", "Sala riunioni", slug)
        .await
        .unwrap();
    set_options(&db, "100", Some("base"), 1, None, false).await;
    set_options(&db, "200", Some("interni"), 1, None, true).await;
    assert!(set_extension_pin(&db, slug, "100", "97531").await.unwrap());
    db
}

#[tokio::test]
async fn pin_is_only_in_the_config_as_a_hash() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo, "acme").await;

    let (pjsip, dialplan) = generate(&mongo).await;

    let hash = pin_hash("acme", "100", "97531");
    assert!(dialplan.contains(&hash), "{dialplan}");
    assert!(!dialplan.contains("97531"), "{dialplan}");
    assert!(
        !pjsip.contains("97531") && !pjsip.contains(&hash),
        "{pjsip}"
    );
    // `*11` confronta l'hash di quanto digitato, calcolato da Asterisk.
    let pins = context(&dialplan, "tenant-acme-sys_pin");
    assert_eq!(
        pins,
        format!(
            "exten => 100,1,Return(${{IF($[\"${{SHA1(acme:${{YGG_USER}}:${{FILTER(0-9,${{YGG_PIN}})}})}}\"=\"{hash}\"]?1:0)}})\n\n"
        )
    );
    let hotdesk = context(&dialplan, "tenant-acme-sys_hotdesk");
    assert!(
        hotdesk.contains("same => n,Gosub(tenant-acme-sys_pin,${YGG_USER},1)\n"),
        "{hotdesk}"
    );
    // Il PIN letto non resta nel canale.
    assert!(
        hotdesk.contains("same => n(verify),Set(YGG_PIN=)\n"),
        "{hotdesk}"
    );
}

#[tokio::test]
async fn caller_digits_for_hot_desking_are_filtered() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo, "acme").await;

    let (_, dialplan) = generate(&mongo).await;

    let hotdesk = context(&dialplan, "tenant-acme-sys_hotdesk");
    let user = hotdesk
        .find("same => n,Read(YGG_USER,,20,,1,10)\n")
        .expect("lettura dell'interno");
    let filter = hotdesk
        .find("same => n,Set(YGG_USER=${FILTER(0-9,${YGG_USER})})\n")
        .expect("interno filtrato a cifre");
    assert!(user < filter, "{hotdesk}");
    assert!(
        hotdesk.contains("same => n,Read(YGG_PIN,,8,,1,10)\n"),
        "{hotdesk}"
    );
    // Il PIN entra solo filtrato, e solo nel confronto dell'hash.
    let rest = dialplan.replace("${FILTER(0-9,${YGG_PIN})}", "");
    assert!(!rest.contains("${YGG_PIN}"), "{rest}");
}

#[tokio::test]
async fn desk_endpoint_follows_the_occupant_from_astdb() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo, "acme").await;

    let (pjsip, dialplan) = generate(&mongo).await;

    let endpoint = typed_section(&pjsip, "acme-200", "endpoint").unwrap();
    assert!(
        endpoint.contains("context = tenant-acme-desk_200\n"),
        "{endpoint}"
    );
    let desk = context(&dialplan, "tenant-acme-desk_200");
    assert_eq!(
        desk,
        "exten => h,1,Hangup()\n\
         exten => s,1,Hangup()\n\
         exten => _[+0-9a-zA-Z*#]!,1,Set(YGG_EXTEN=${FILTER(0-9a-zA-Z+*#,${EXTEN})})\n\
         same => n,GotoIf($[\"${YGG_EXTEN}\"=\"\" | \"${YGG_EXTEN}\"=\"s\"]?end)\n\
         same => n,GotoIf($[${LEN(${EXTEN})} != ${LEN(${YGG_EXTEN})}]?end)\n\
         same => n,GotoIf($[\"${CHANNEL(endpoint)}\"!=\"acme-200\"]?moved)\n\
         same => n,Set(YGG_DESK=200)\n\
         same => n,Set(YGG_USER=${FILTER(0-9a-zA-Z_,${DB(ygg/acme/hotdesk/200)})})\n\
         same => n,GotoIf($[\"${YGG_USER}\"=\"\"]?free)\n\
         same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-acme-as_${YGG_USER})}]?free)\n\
         same => n,GotoIf($[\"${FILTER(0-9a-zA-Z_,${DB(ygg/acme/at/${YGG_USER})})}\"!=\"200\"]?free)\n\
         same => n,UserEvent(YggStep,kind: hotdesk,desk: 200,user: ${YGG_USER})\n\
         same => n,Gosub(tenant-acme-as_${YGG_USER},s,1)\n\
         same => n,Goto(tenant-acme-as_${YGG_USER},${YGG_EXTEN},1)\n\
         same => n(moved),Set(YGG_USER=${FILTER(0-9a-zA-Z_,${DB(ygg/acme/hotdesk/200)})})\n\
         same => n,GotoIf($[\"${YGG_USER}\"=\"\"]?free)\n\
         same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-acme-as_${YGG_USER})}]?free)\n\
         same => n,GotoIf($[\"${FILTER(0-9a-zA-Z_,${DB(ygg/acme/at/${YGG_USER})})}\"!=\"200\"]?free)\n\
         same => n,Goto(tenant-acme-as_${YGG_USER},${YGG_EXTEN},1)\n\
         same => n(free),Goto(tenant-acme-cos_interni,${YGG_EXTEN},1)\n\
         same => n(end),Hangup()\n\n"
    );
    // L'occupante esce con il suo CallerID e la sua classe.
    let user = context(&dialplan, "tenant-acme-as_100");
    assert_eq!(
        user,
        "include => tenant-acme-cos_base\n\
         exten => s,1,Set(CALLERID(num)=100)\n\
         same => n,Set(CALLERID(name)=Mario Rossi)\n\
         same => n,Set(YGG_OUT_CID=)\n\
         same => n,Return()\n\n"
    );
    // Anche chi non ha PIN ha un context `as_`: l'accesso dal pannello non
    // chiede il PIN. La postazione no.
    let without_pin = context(&dialplan, "tenant-acme-as_101");
    assert!(
        without_pin.starts_with("include => tenant-acme\nexten => s,1,Set(CALLERID(num)=101)\n"),
        "{without_pin}"
    );
    assert!(!dialplan.contains("as_200"), "{dialplan}");
}

#[tokio::test]
async fn calls_to_a_pin_holder_also_ring_the_occupied_desk() {
    let mongo = common::start().await;
    let db = tenant_with_desk(&mongo, "acme").await;
    set_options(
        &db,
        "100",
        Some("base"),
        1,
        mobile("0331234567", MobileMode::Together),
        false,
    )
    .await;

    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains(
            "exten => 100,1,Set(YGG_DIAL=PJSIP/acme-100)\n\
             same => n,Set(YGG_AT=${FILTER(0-9a-zA-Z_,${DB(ygg/acme/at/100)})})\n\
             same => n,GotoIf($[\"${YGG_AT}\"=\"\"]?dial)\n\
             same => n,GotoIf($[\"${FILTER(0-9a-zA-Z_,${DB(ygg/acme/hotdesk/${YGG_AT})})}\"!=\"100\"]?dial)\n\
             same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-acme-desk_${YGG_AT})}]?dial)\n\
             same => n,Set(YGG_DIAL=${YGG_DIAL}&PJSIP/acme-${YGG_AT})\n\
             same => n(dial),Dial(${YGG_DIAL}&Local/0331234567@tenant-acme-mob_100)\n"
        ),
        "{internal}"
    );
    // Anche chi non ha PIN può essere in una postazione (accesso dal
    // pannello); la postazione stessa no: `Dial` semplice.
    assert!(
        internal.contains(
            "exten => 101,1,Set(YGG_DIAL=PJSIP/acme-101)\n\
             same => n,Set(YGG_AT=${FILTER(0-9a-zA-Z_,${DB(ygg/acme/at/101)})})\n"
        ),
        "{internal}"
    );
    assert!(
        internal.contains("exten => 200,1,Dial(PJSIP/acme-200)\n"),
        "{internal}"
    );
}

#[tokio::test]
async fn login_and_logout_codes_are_reserved_to_desks() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo, "acme").await;

    let (_, dialplan) = generate(&mongo).await;

    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains("exten => *11,1,Goto(tenant-acme-sys_hotdesk,login,1)\n"),
        "{internal}"
    );
    assert!(
        internal.contains("exten => *12,1,Goto(tenant-acme-sys_hotdesk,logout,1)\n"),
        "{internal}"
    );
    let hotdesk = context(&dialplan, "tenant-acme-sys_hotdesk");
    for exten in ["login", "logout"] {
        assert!(
            hotdesk.contains(&format!(
                "exten => {exten},1,GotoIf($[\"${{YGG_DESK}}\"=\"\"]?refuse)\n\
                 same => n,GotoIf($[\"${{CHANNEL(endpoint)}}\"!=\"acme-${{YGG_DESK}}\"]?refuse)\n\
                 same => n,GotoIf($[! ${{DIALPLAN_EXISTS(tenant-acme-desk_${{YGG_DESK}})}}]?refuse)\n"
            )),
            "{hotdesk}"
        );
    }
    // Scrittura dell'occupazione in AstDB ed evento per lo specchio.
    for line in [
        "same => n(store),Set(DB(ygg/acme/hotdesk/${YGG_DESK})=${YGG_USER})\n",
        "same => n,Set(DB(ygg/acme/at/${YGG_USER})=${YGG_DESK})\n",
        "same => n,UserEvent(YggHotDesk,action: login,desk: ${YGG_DESK},user: ${YGG_USER})\n",
        "same => n(event),UserEvent(YggHotDesk,action: logout,desk: ${YGG_DESK},user: ${YGG_OLD})\n",
        "same => n,UserEvent(YggHotDesk,action: denied,desk: ${YGG_DESK},user: ${YGG_USER})\n",
    ] {
        assert!(hotdesk.contains(line), "{line}\n{hotdesk}");
    }
}

/// Dopo 5 PIN sbagliati in 15 minuti la postazione rifiuta gli accessi per
/// 15 minuti e lo scrive nel log di Asterisk.
#[tokio::test]
async fn wrong_pins_lock_the_desk() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo, "acme").await;

    let (_, dialplan) = generate(&mongo).await;

    let hotdesk = context(&dialplan, "tenant-acme-sys_hotdesk");
    for line in [
        "same => n,Set(YGG_N=${FILTER(0-9,${DB(ygg/acme/pinlock/${YGG_DESK})})})\n",
        "same => n,GotoIf($[0${YGG_N} > ${EPOCH}]?refuse)\n",
        "same => n(bad),Set(YGG_N=${FILTER(0-9,${DB(ygg/acme/pinfirst/${YGG_DESK})})})\n",
        "same => n,GotoIf($[0${YGG_N} + 900 > ${EPOCH}]?count)\n",
        "same => n,Set(DB(ygg/acme/pinfirst/${YGG_DESK})=${EPOCH})\n",
        "same => n(count),Set(YGG_N=$[0${FILTER(0-9,${DB(ygg/acme/pinfail/${YGG_DESK})})} + 1])\n",
        "same => n,Set(DB(ygg/acme/pinfail/${YGG_DESK})=${YGG_N})\n",
        "same => n,GotoIf($[${YGG_N} < 5]?user)\n",
        "same => n,Set(DB(ygg/acme/pinlock/${YGG_DESK})=$[${EPOCH} + 900])\n",
        "same => n,Log(WARNING,tenant acme: postazione ${YGG_DESK} bloccata per 15 minuti dopo 5 PIN sbagliati)\n",
        // Stesse soglie per l'interno, qualunque postazione usi.
        "same => n,Set(YGG_N=${FILTER(0-9,${DB(ygg/acme/pinlock_user/${YGG_USER})})})\n",
        "same => n(user),GotoIf($[\"${YGG_USER}\"=\"\"]?refuse)\n",
        // Si contano solo gli interni con PIN.
        "same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-acme-sys_pin,${YGG_USER},1)}]?refuse)\n",
        "same => n,Set(YGG_N=${FILTER(0-9,${DB(ygg/acme/pinfirst_user/${YGG_USER})})})\n",
        "same => n,GotoIf($[0${YGG_N} + 900 > ${EPOCH}]?ucount)\n",
        "same => n,Set(DB(ygg/acme/pinfirst_user/${YGG_USER})=${EPOCH})\n",
        "same => n(ucount),Set(YGG_N=$[0${FILTER(0-9,${DB(ygg/acme/pinfail_user/${YGG_USER})})} + 1])\n",
        "same => n,Set(DB(ygg/acme/pinfail_user/${YGG_USER})=${YGG_N})\n",
        "same => n,GotoIf($[${YGG_N} < 5]?refuse)\n",
        "same => n,Set(DB(ygg/acme/pinlock_user/${YGG_USER})=$[${EPOCH} + 900])\n",
        "same => n,Log(WARNING,tenant acme: interno ${YGG_USER} bloccato per 15 minuti dopo 5 PIN sbagliati)\n",
        "same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfail_user/${YGG_USER})})\n",
    ] {
        assert!(hotdesk.contains(line), "{line}\n{hotdesk}");
    }
    // Blocchi contigui: le righe singole sopra non dicono dove stanno, e
    // alcune (`GotoIf` del blocco) sono uguali per postazione e interno.
    for block in [
        // Interno bloccato: rifiutato subito dopo il numero, prima del PIN.
        "same => n,Set(YGG_USER=${FILTER(0-9,${YGG_USER})})\n\
         same => n,GotoIf($[\"${YGG_USER}\"=\"\"]?pin)\n\
         same => n,Set(YGG_N=${FILTER(0-9,${DB(ygg/acme/pinlock_user/${YGG_USER})})})\n\
         same => n,GotoIf($[0${YGG_N} > ${EPOCH}]?refuse)\n\
         same => n(pin),Playtones(!440/150,!0/100,!440/150)\n\
         same => n,Read(YGG_PIN,,8,,1,10)\n",
        // Accesso riuscito: azzera i contatori di postazione e interno.
        "same => n,GotoIf($[\"${YGG_OK}\"!=\"1\"]?bad)\n\
         same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfail/${YGG_DESK})})\n\
         same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfirst/${YGG_DESK})})\n\
         same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfail_user/${YGG_USER})})\n\
         same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfirst_user/${YGG_USER})})\n",
        // Nuova finestra per l'interno.
        "same => n,Set(DB(ygg/acme/pinfirst_user/${YGG_USER})=${EPOCH})\n\
         same => n,Set(DB(ygg/acme/pinfail_user/${YGG_USER})=0)\n\
         same => n(ucount),",
        // Blocco dell'interno: contatori cancellati, poi il rifiuto.
        "same => n,Log(WARNING,tenant acme: interno ${YGG_USER} bloccato per 15 minuti dopo 5 PIN sbagliati)\n\
         same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfail_user/${YGG_USER})})\n\
         same => n,Set(YGG_N=${DB_DELETE(ygg/acme/pinfirst_user/${YGG_USER})})\n\
         same => n(refuse),Answer()\n",
    ] {
        assert!(hotdesk.contains(block), "{block}\n{hotdesk}");
    }
}

/// Un PIN senza postazioni nel tenant: nessun context `as_` e il `Dial`
/// della Fase 1.
#[tokio::test]
async fn pin_without_desks_keeps_the_plain_dial() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    assert!(
        set_extension_pin(&db, "acme", "100", "97531")
            .await
            .unwrap()
    );

    let (_, dialplan) = generate(&mongo).await;

    assert!(!dialplan.contains("-as_"), "{dialplan}");
    assert!(!dialplan.contains("sys_hotdesk"), "{dialplan}");
    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains("exten => 100,1,Dial(PJSIP/acme-100)\n"),
        "{internal}"
    );
}

/// Due tenant con gli stessi numeri: context, endpoint e chiavi AstDB
/// restano separati per slug.
#[tokio::test]
async fn hot_desking_stays_inside_the_tenant() {
    let mongo = common::start().await;
    tenant_with_desk(&mongo, "acme").await;
    tenant_with_desk(&mongo, "beta").await;

    let (_, dialplan) = generate(&mongo).await;

    let mut checked = 0;
    for (name, body) in sections(&dialplan) {
        let (own, other) = if name.starts_with("tenant-acme") || name.starts_with("from-trunk-acme")
        {
            ("acme", "beta")
        } else {
            ("beta", "acme")
        };
        for line in body.lines().filter(|line| line.starts_with("include")) {
            assert!(
                line.starts_with(&format!("include => tenant-{own}-"))
                    || line == format!("include => tenant-{own}"),
                "[{name}]: {line}"
            );
        }
        for foreign in [
            format!("tenant-{other}"),
            format!("PJSIP/{other}-"),
            format!("ygg/{other}/"),
            format!("{other}:"),
            format!("\"{other}-"),
        ] {
            assert!(!body.contains(&foreign), "[{name}] {foreign}\n{body}");
        }
        if body.contains("ygg/") {
            assert!(body.contains(&format!("ygg/{own}/")), "[{name}]\n{body}");
        }
        checked += 1;
    }
    assert!(checked >= 20, "{dialplan}");
    assert_ne!(
        pin_hash("acme", "100", "97531"),
        pin_hash("beta", "100", "97531")
    );
}

/// I parametri dei `UserEvent` sono nomi validati o variabili assegnate solo
/// da costanti generate e da `FILTER`: nessun dato libero del chiamante.
#[tokio::test]
async fn hot_desking_user_events_carry_only_validated_values() {
    let mongo = common::start().await;
    let db = tenant_with_desk(&mongo, "acme").await;
    set_options(
        &db,
        "100",
        Some("base"),
        1,
        mobile("0331234567", MobileMode::Together),
        false,
    )
    .await;

    let (_, dialplan) = generate(&mongo).await;

    let allowed = ["YGG_DESK", "YGG_USER", "YGG_OLD", "YGG_PREV"];
    for line in dialplan.lines().filter(|line| line.contains("UserEvent(")) {
        let params = line.split_once("UserEvent(").unwrap().1;
        let mut rest = params.replace("${FILTER(0-9+,${EXTEN})}", "");
        for variable in allowed {
            rest = rest.replace(&format!("${{{variable}}}"), "");
        }
        assert!(!rest.contains('$'), "{line}");
    }
    // Le variabili dei parametri si assegnano solo con un valore generato o
    // filtrato.
    for line in dialplan.lines() {
        for variable in allowed {
            if let Some(value) = line
                .split_once(&format!("Set({variable}="))
                .map(|(_, value)| value)
            {
                assert!(
                    value.starts_with("${FILTER(")
                        || value
                            .chars()
                            .take_while(|c| *c != ')')
                            .all(|c| c.is_ascii_alphanumeric()),
                    "{line}"
                );
            }
        }
    }
}

/// PIN e postazioni valgono solo per interni con un numero di sole cifre (da
/// telefono si digitano cifre). Documenti scritti a mano con lettere: nessun
/// context di PIN o di postazione, endpoint come un interno normale.
#[tokio::test]
async fn numbers_with_letters_never_get_hot_desking_contexts() {
    use mongodb::bson::doc;
    let mongo = common::start().await;
    let db = tenant_with_desk(&mongo, "acme").await;
    create_extension(&db, "mario", "Mario", "acme")
        .await
        .unwrap();
    create_extension(&db, "sala2", "Sala", "acme")
        .await
        .unwrap();
    let extensions = db.collection::<mongodb::bson::Document>("extensions");
    extensions
        .update_one(
            doc! { "_id": "mario" },
            doc! { "$set": { "pin_hash": pin_hash("acme", "mario", "1234") } },
        )
        .await
        .unwrap();
    extensions
        .update_one(
            doc! { "_id": "sala2" },
            doc! { "$set": { "hot_desk": true } },
        )
        .await
        .unwrap();

    let (pjsip, dialplan, logs) = generate_logged(&mongo).await;

    for name in ["as_mario", "desk_sala2", "as_sala2"] {
        assert!(!dialplan.contains(name), "{name}\n{dialplan}");
    }
    assert!(
        !context(&dialplan, "tenant-acme-sys_pin").contains("mario"),
        "{dialplan}"
    );
    let internal = context(&dialplan, "tenant-acme-sys_internal");
    assert!(
        internal.contains("exten => mario,1,Dial(PJSIP/acme-mario)\n"),
        "{internal}"
    );
    assert!(
        internal.contains("exten => sala2,1,Dial(PJSIP/acme-sala2)\n"),
        "{internal}"
    );
    let desk = typed_section(&pjsip, "acme-sala2", "endpoint").unwrap();
    assert!(desk.contains("context = tenant-acme\n"), "{desk}");
    assert!(
        logs.contains("WARN") && logs.contains("mario") && logs.contains("sala2"),
        "{logs}"
    );
}

/// Testo atteso del context `ygg-astdb` (accesso ad AstDB via ARI): le
/// chiavi stanno sempre sotto `ygg/`, famiglia, chiave e valore passano dal
/// filtro (il `-` in testa è il trattino letterale degli slug), ogni esito
/// torna con `UserEvent(YggAstDb,…)` correlato da `req`. `tree` non tronca
/// mai in silenzio: un elenco di chiavi da 4000 caratteri in su (`Set`
/// tronca a 4095, VAR_BUF_SIZE) o più di 1000 chiavi danno `reason: size`,
/// una chiave che il filtro cambierebbe `reason: key`, sempre con
/// `status: error` e nessun `status: ok`. `delif` cancella solo se il valore
/// è ancora quello atteso.
const ASTDB_CONTEXT: &str = "\
exten => answer,1,Answer()
same => n,Wait(10)
same => n,Hangup()
exten => run,1,Set(YGG_R=${FILTER(0-9a-zA-Z,${YGG_REQ})})
same => n,Set(YGG_F=${FILTER(-0-9a-zA-Z_/,${YGG_FAMILY})})
same => n,Set(YGG_K=${FILTER(-0-9a-zA-Z_,${YGG_KEY})})
same => n,Set(YGG_V=${FILTER(-0-9a-zA-Z_,${YGG_VALUE})})
same => n,Set(YGG_O=${FILTER(a-z,${YGG_OP})})
same => n,GotoIf($[\"${YGG_R}\"=\"\" | \"${YGG_F}\"=\"\"]?bad)
same => n,GotoIf($[\"${YGG_O}\"=\"get\"]?get)
same => n,GotoIf($[\"${YGG_O}\"=\"put\"]?put)
same => n,GotoIf($[\"${YGG_O}\"=\"del\"]?del)
same => n,GotoIf($[\"${YGG_O}\"=\"delif\"]?delif)
same => n,GotoIf($[\"${YGG_O}\"=\"tree\"]?tree)
same => n(bad),UserEvent(YggAstDb,req: ${YGG_R},status: error)
same => n,Hangup()
same => n(get),GotoIf($[\"${YGG_K}\"=\"\"]?bad)
same => n,Set(YGG_X=${DB_EXISTS(ygg/${YGG_F}/${YGG_K})})
same => n,UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: ${YGG_X},value: ${FILTER(-0-9a-zA-Z_,${DB_RESULT})})
same => n,Hangup()
same => n(put),GotoIf($[\"${YGG_K}\"=\"\"]?bad)
same => n,Set(DB(ygg/${YGG_F}/${YGG_K})=${YGG_V})
same => n,UserEvent(YggAstDb,req: ${YGG_R},status: ok)
same => n,Hangup()
same => n(del),GotoIf($[\"${YGG_K}\"=\"\"]?bad)
same => n,Set(YGG_X=${DB_EXISTS(ygg/${YGG_F}/${YGG_K})})
same => n,Set(YGG_D=${DB_DELETE(ygg/${YGG_F}/${YGG_K})})
same => n,UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: ${YGG_X})
same => n,Hangup()
same => n(delif),GotoIf($[\"${YGG_K}\"=\"\"]?bad)
same => n,Set(YGG_X=${DB_EXISTS(ygg/${YGG_F}/${YGG_K})})
same => n,GotoIf($[${YGG_X} = 0]?keep)
same => n,Set(YGG_E=${FILTER(-0-9a-zA-Z_,${DB_RESULT})})
same => n,GotoIf($[${LEN(${YGG_E})} != ${LEN(${DB_RESULT})}]?keep)
same => n,GotoIf($[\"${YGG_E}\"!=\"${YGG_V}\"]?keep)
same => n,Set(YGG_D=${DB_DELETE(ygg/${YGG_F}/${YGG_K})})
same => n,UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: 1)
same => n,Hangup()
same => n(keep),UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: 0)
same => n,Hangup()
same => n(tree),Set(YGG_L=${DB_KEYS(ygg/${YGG_F})})
same => n,GotoIf($[${LEN(${YGG_L})} >= 4000]?toolong)
same => n,Set(YGG_I=1)
same => n(next),Set(YGG_C=${CUT(YGG_L,\\,,${YGG_I})})
same => n,GotoIf($[${LEN(${YGG_C})} = 0]?done)
same => n,GotoIf($[${YGG_I} > 1000]?toolong)
same => n,Set(YGG_K=${FILTER(-0-9a-zA-Z_,${YGG_C})})
same => n,GotoIf($[${LEN(${YGG_K})} != ${LEN(${YGG_C})}]?badkey)
same => n,UserEvent(YggAstDb,req: ${YGG_R},status: item,key: ${YGG_K},value: ${FILTER(-0-9a-zA-Z_,${DB(ygg/${YGG_F}/${YGG_K})})})
same => n,Set(YGG_I=$[${YGG_I} + 1])
same => n,Goto(next)
same => n(done),UserEvent(YggAstDb,req: ${YGG_R},status: ok,count: $[${YGG_I} - 1])
same => n,Hangup()
same => n(toolong),UserEvent(YggAstDb,req: ${YGG_R},status: error,reason: size)
same => n,Hangup()
same => n(badkey),UserEvent(YggAstDb,req: ${YGG_R},status: error,reason: key,key: ${YGG_K})
same => n,Hangup()
";

/// `ygg-astdb` c'è sempre, anche senza tenant, è uno solo e nessun context
/// lo include: un telefono non può raggiungerlo.
#[tokio::test]
async fn astdb_context_is_generated_and_unreachable_from_endpoints() {
    let mongo = common::start().await;
    let (_, empty) = generate_full(&mongo).await;
    assert_eq!(context(&empty, "ygg-astdb"), ASTDB_CONTEXT);

    tenant_with_desk(&mongo, "acme").await;
    let (pjsip, dialplan) = generate_full(&mongo).await;
    assert_eq!(context(&dialplan, "ygg-astdb"), ASTDB_CONTEXT);
    assert!(!dialplan.contains("include => ygg-astdb"), "{dialplan}");
    assert!(!pjsip.contains("ygg-astdb"), "{pjsip}");
    // Le chiavi scritte stanno tutte sotto `ygg/`.
    for line in ASTDB_CONTEXT.lines() {
        for function in ["DB(", "DB_EXISTS(", "DB_DELETE(", "DB_KEYS("] {
            for (index, _) in line.match_indices(function) {
                assert!(line[index + function.len()..].starts_with("ygg/"), "{line}");
            }
        }
    }
}
