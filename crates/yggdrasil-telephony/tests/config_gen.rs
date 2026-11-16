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
    .insert_one(yggdrasil_telephony::queue::Queue::new(
        "100",
        "Doppione",
        QueueStrategy::RingAll,
        vec![],
    ))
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
        priority: None,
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
            created_at: now,
            ..yggdrasil_telephony::queue::Queue::new(
                "6,kind: x)",
                "Rotta",
                QueueStrategy::RingAll,
                vec!["100".to_string()],
            )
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
         same => n,Set(YGG_CALLER=100)\n\
         same => n,UserEvent(YggStep,kind: ring,extension: 100,number: 0331234567)\n\
         same => n,Goto(tenant-acme-cos_base,0331234567,1)\n\n"
    );
}

#[tokio::test]
async fn mobile_after_rings_later_and_phones_at_once() {
    let mongo = common::start().await;
    let db = tenant_with_routes(&mongo, "acme").await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    // Il «dopo» non si scrive più (migrazione 8 lo fa diventare un
    // follow-me): il documento è scritto direttamente, come uno del pezzo 1
    // non ancora migrato, che la generazione deve ancora saper leggere.
    let after =
        mongodb::bson::to_bson(&mobile("0331234567", MobileMode::After { seconds: 20 })).unwrap();
    db.collection::<mongodb::bson::Document>("extensions")
        .update_one(
            mongodb::bson::doc! { "_id": "100" },
            mongodb::bson::doc! { "$set": { "mobile": after } },
        )
        .await
        .unwrap();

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
         same => n,Set(YGG_CALLER=100)\n\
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

// --- Fase 2, pezzo 2: orari e regole delle rotte in entrata ---

mod schedules {
    use super::{
        DestinationKind, Logs, QueueStrategy, common, context, create_extension,
        create_inbound_route, create_queue, create_trunk, generate, generate_logged,
        make_active_tenant, to,
    };
    use jiff::civil::{Date, date};
    use jiff::tz::TimeZone;
    use jiff::{SignedDuration, Timestamp, ToSpan};
    use std::collections::HashMap;
    use yggdrasil_db::TenantSlug;
    use yggdrasil_telephony::config_gen::{
        SCHEDULE_HORIZON_DAYS, generate_config_at, schedule_dialplan, warn_if_horizon_expired,
    };
    use yggdrasil_telephony::route::{InboundRule, set_inbound_rules};
    use yggdrasil_telephony::schedule::{
        DateRange, DateSpec, Day, Schedule, ScheduleRule, TimeRange, WeekdaySpec, create_schedule,
        delete_schedule, italian_holidays, schedule_matches,
    };
    use yggdrasil_telephony::settings::{get_settings, update_settings};

    const TZ: &str = "Europe/Rome";

    fn times(ranges: &[(&str, &str)]) -> Vec<TimeRange> {
        ranges
            .iter()
            .map(|(start, end)| TimeRange {
                start: start.to_string(),
                end: end.to_string(),
            })
            .collect()
    }

    fn days(list: &[Day]) -> Vec<WeekdaySpec> {
        list.iter()
            .map(|&day| WeekdaySpec { ordinal: None, day })
            .collect()
    }

    fn nth(ordinal: i8, day: Day) -> WeekdaySpec {
        WeekdaySpec {
            ordinal: Some(ordinal),
            day,
        }
    }

    fn on(year: Option<i16>, month: u8, day: u8) -> DateSpec {
        DateSpec { year, month, day }
    }

    fn reference(name: &str, exclude: bool) -> ScheduleRule {
        ScheduleRule {
            exclude,
            schedule_ref: Some(name.to_string()),
            ..ScheduleRule::default()
        }
    }

    fn schedule(name: &str, rules: Vec<ScheduleRule>) -> Schedule {
        Schedule {
            name: name.to_string(),
            description: None,
            rules,
            created_at: mongodb::bson::DateTime::now(),
        }
    }

    const WORKDAYS: [Day; 5] = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri];

    fn office() -> Schedule {
        schedule(
            "Ufficio",
            vec![
                ScheduleRule {
                    weekdays: days(&WORKDAYS),
                    times: times(&[("09:00", "13:00"), ("14:00", "18:00")]),
                    ..ScheduleRule::default()
                },
                reference("Festivita", true),
            ],
        )
    }

    /// Orari che coprono ogni campo delle regole: fasce che passano la
    /// mezzanotte con giorni della settimana, giorni del mese, mesi, date e
    /// Pasqua; fasce sul cambio d'ora; riferimenti, esclusioni, cicli e un
    /// riferimento a un orario che non c'è.
    fn sample_schedules() -> HashMap<String, Schedule> {
        let list = vec![
            schedule("Festivita", italian_holidays()),
            office(),
            schedule(
                "Notte",
                vec![ScheduleRule {
                    weekdays: days(&[Day::Fri, Day::Sun]),
                    times: times(&[("22:00", "02:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "FineMese",
                vec![ScheduleRule {
                    monthdays: vec![-1],
                    times: times(&[("22:00", "03:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "Capodanno",
                vec![ScheduleRule {
                    dates: vec![on(None, 12, 31)],
                    times: times(&[("23:00", "01:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "Ordinali",
                vec![
                    ScheduleRule {
                        weekdays: vec![nth(2, Day::Mon)],
                        times: times(&[("08:00", "18:00")]),
                        ..ScheduleRule::default()
                    },
                    ScheduleRule {
                        weekdays: vec![nth(-1, Day::Fri)],
                        ..ScheduleRule::default()
                    },
                ],
            ),
            schedule(
                "Estate",
                vec![ScheduleRule {
                    date_range: Some(DateRange {
                        from: on(None, 7, 1),
                        to: on(None, 8, 31),
                    }),
                    weekdays: days(&WORKDAYS),
                    times: times(&[("08:00", "14:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "Inverno",
                vec![ScheduleRule {
                    date_range: Some(DateRange {
                        from: on(None, 12, 20),
                        to: on(None, 1, 6),
                    }),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "CambioOra",
                vec![
                    ScheduleRule {
                        times: times(&[("02:00", "03:00")]),
                        ..ScheduleRule::default()
                    },
                    ScheduleRule {
                        weekdays: days(&[Day::Sun]),
                        times: times(&[("08:00", "18:00")]),
                        ..ScheduleRule::default()
                    },
                ],
            ),
            schedule(
                "MeseNativo",
                vec![ScheduleRule {
                    months: vec![8, 12],
                    monthdays: vec![1, 15, 31],
                    times: times(&[("10:00", "12:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "MeseNotte",
                vec![ScheduleRule {
                    months: vec![12],
                    weekdays: days(&[Day::Sat]),
                    times: times(&[("23:00", "00:30")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "FinoMezzanotte",
                vec![ScheduleRule {
                    times: times(&[("22:00", "00:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "Pasqua",
                vec![ScheduleRule {
                    easter_offsets: vec![-2, 0, 1, 50],
                    times: times(&[("10:00", "11:00")]),
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "Anno2027",
                vec![ScheduleRule {
                    dates: vec![on(Some(2027), 6, 24), on(Some(2028), 6, 24)],
                    ..ScheduleRule::default()
                }],
            ),
            schedule(
                "Composto",
                vec![
                    ScheduleRule {
                        times: times(&[("12:00", "15:00")]),
                        schedule_ref: Some("Ufficio".to_string()),
                        ..ScheduleRule::default()
                    },
                    reference("Inverno", false),
                    reference("Pasqua", true),
                ],
            ),
            schedule("Vuoto", vec![]),
            schedule(
                "SoloEsclusione",
                vec![ScheduleRule {
                    exclude: true,
                    ..ScheduleRule::default()
                }],
            ),
            schedule("Sempre", vec![ScheduleRule::default()]),
            // Fascia con inizio uguale alla fine (solo a mano): mai.
            schedule(
                "FasciaVuota",
                vec![
                    ScheduleRule {
                        times: times(&[("10:00", "10:00")]),
                        ..ScheduleRule::default()
                    },
                    ScheduleRule {
                        weekdays: days(&[Day::Wed]),
                        times: times(&[("08:00", "09:00"), ("11:00", "11:00")]),
                        ..ScheduleRule::default()
                    },
                ],
            ),
            schedule(
                "Mancante",
                vec![
                    reference("Fantasma", false),
                    ScheduleRule {
                        weekdays: days(&[Day::Wed]),
                        ..ScheduleRule::default()
                    },
                ],
            ),
            schedule("CicloA", vec![reference("CicloB", false)]),
            schedule(
                "CicloB",
                vec![ScheduleRule::default(), reference("CicloA", true)],
            ),
            // Raggiunge il ciclo solo alle 9: non corrisponde mai, nemmeno
            // il mercoledì.
            schedule(
                "CondCiclo",
                vec![
                    ScheduleRule {
                        times: times(&[("09:00", "10:00")]),
                        schedule_ref: Some("CicloA".to_string()),
                        ..ScheduleRule::default()
                    },
                    ScheduleRule {
                        weekdays: days(&[Day::Wed]),
                        ..ScheduleRule::default()
                    },
                ],
            ),
            schedule(
                "VersoCiclo",
                vec![ScheduleRule::default(), reference("CicloA", true)],
            ),
        ];
        list.into_iter()
            .map(|schedule| (schedule.name.clone(), schedule))
            .collect()
    }

    fn all_dialplans(all: &HashMap<String, Schedule>, from: Date, days: u32) -> String {
        let mut names: Vec<&String> = all.keys().collect();
        names.sort();
        names
            .into_iter()
            .map(|name| schedule_dialplan("acme", &all[name], all, TZ, from, days))
            .collect()
    }

    // Interprete del sottoinsieme di dialplan che generano gli orari, con
    // la semantica verificata su Asterisk 22.11: `GotoIfTime` comprende il
    // minuto finale della fascia e non la fa passare la mezzanotte (non la
    // genera mai così), `LOCAL()` vale nel frame del `Gosub`.

    type Steps = Vec<(Option<String>, String)>;

    /// Passi dell'exten `s` di ogni context.
    fn parse_contexts(text: &str) -> HashMap<String, Steps> {
        let mut contexts: HashMap<String, Steps> = HashMap::new();
        let mut current: Option<String> = None;
        for line in text.lines().filter(|line| !line.is_empty()) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                assert!(
                    contexts.insert(name.to_string(), Vec::new()).is_none(),
                    "context doppio {name}"
                );
                current = Some(name.to_string());
                continue;
            }
            let steps = contexts
                .get_mut(current.as_deref().expect("riga fuori da un context"))
                .unwrap();
            if let Some(app) = line.strip_prefix("exten => s,1,") {
                assert!(steps.is_empty(), "{line}");
                steps.push((None, app.to_string()));
            } else if let Some(app) = line.strip_prefix("same => n,") {
                steps.push((None, app.to_string()));
            } else if let Some(rest) = line.strip_prefix("same => n(") {
                let (label, app) = rest.split_once("),").unwrap();
                steps.push((Some(label.to_string()), app.to_string()));
            } else {
                panic!("riga inattesa: {line}");
            }
        }
        contexts
    }

    fn label(steps: &Steps, name: &str) -> usize {
        let found: Vec<usize> = steps
            .iter()
            .enumerate()
            .filter(|(_, (label, _))| label.as_deref() == Some(name))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(found.len(), 1, "etichetta {name}");
        found[0]
    }

    fn zoned(at: Timestamp, tz: &str) -> jiff::Zoned {
        at.to_zoned(TimeZone::get(tz).unwrap())
    }

    fn expand(value: &str, locals: &HashMap<String, String>, at: Timestamp) -> String {
        if value == "${EPOCH}" {
            return at.as_second().to_string();
        }
        if let Some(args) = value
            .strip_prefix("${STRFTIME(")
            .and_then(|v| v.strip_suffix(")}"))
        {
            let parts: Vec<&str> = args.split(',').collect();
            assert_eq!(parts.len(), 3, "{value}");
            let var = parts[0]
                .strip_prefix("${LOCAL(")
                .and_then(|v| v.strip_suffix(")}"))
                .unwrap();
            let seconds: i64 = locals[var].parse().unwrap();
            let at = Timestamp::from_second(seconds).unwrap();
            return zoned(at, parts[1]).strftime(parts[2]).to_string();
        }
        assert!(value.chars().all(|c| c.is_ascii_digit()), "{value}");
        value.to_string()
    }

    fn eval_condition(
        condition: &str,
        locals: &HashMap<String, String>,
        globals: &HashMap<String, String>,
    ) -> bool {
        let inner = condition
            .strip_prefix("$[")
            .and_then(|c| c.strip_suffix(']'))
            .unwrap();
        inner.split(" & ").all(|term| {
            let (left, op, right) = ["${YGG_SCH}=", " >= ", " <= ", " < ", " > "]
                .iter()
                .find_map(|op| term.split_once(op).map(|(l, r)| (l, op.trim(), r)))
                .unwrap_or_else(|| panic!("termine {term}"));
            let left = if left.is_empty() {
                globals["YGG_SCH"].clone()
            } else {
                let var = left
                    .strip_prefix("${LOCAL(")
                    .and_then(|v| v.strip_suffix(")}"))
                    .unwrap();
                locals[var].clone()
            };
            let (left, right): (i64, i64) = (left.parse().unwrap(), right.parse().unwrap());
            match op {
                "${YGG_SCH}=" => left == right,
                ">=" => left >= right,
                "<=" => left <= right,
                "<" => left < right,
                ">" => left > right,
                _ => unreachable!(),
            }
        })
    }

    const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];

    fn eval_time(fields: &str, at: Timestamp) -> bool {
        let parts: Vec<&str> = fields.split(',').collect();
        assert_eq!(parts.len(), 5, "{fields}");
        let local = zoned(at, parts[4]);
        let minute = |hhmm: &str| {
            let (h, m) = hhmm.split_once(':').unwrap();
            h.parse::<i32>().unwrap() * 60 + m.parse::<i32>().unwrap()
        };
        let list = |field: &str, value: &str| {
            assert!(!field.contains('-'), "intervallo inatteso {field}");
            field == "*" || field.split('&').any(|item| item == value)
        };
        let time_ok = parts[0] == "*" || {
            let (start, end) = parts[0].split_once('-').unwrap();
            let (start, end) = (minute(start), minute(end));
            assert!(start <= end, "fascia che avvolge {fields}");
            let now = i32::from(local.hour()) * 60 + i32::from(local.minute());
            start <= now && now <= end
        };
        let weekday = WEEKDAYS[local.weekday().to_monday_zero_offset() as usize];
        time_ok
            && list(parts[1], weekday)
            && list(parts[2], &local.day().to_string())
            && list(parts[3], MONTHS[local.month() as usize - 1])
    }

    fn call(
        contexts: &HashMap<String, Steps>,
        name: &str,
        at: Timestamp,
        globals: &mut HashMap<String, String>,
        depth: usize,
    ) {
        assert!(depth < 40, "Gosub troppo profondi");
        let steps = contexts
            .get(name)
            .unwrap_or_else(|| panic!("Gosub verso {name}, che non esiste"));
        let mut locals = HashMap::new();
        let mut pc = 0;
        loop {
            let (_, app) = steps
                .get(pc)
                .unwrap_or_else(|| panic!("{name}: fine del context senza Return"));
            pc += 1;
            let (app, args) = app.split_once('(').unwrap();
            let args = args.strip_suffix(')').unwrap();
            match app {
                "NoOp" => {}
                "Return" => return,
                "Goto" => pc = label(steps, args),
                "Set" => {
                    let (var, value) = args.split_once('=').unwrap();
                    let value = expand(value, &locals, at);
                    match var.strip_prefix("LOCAL(").and_then(|v| v.strip_suffix(')')) {
                        Some(local) => locals.insert(local.to_string(), value),
                        None => globals.insert(var.to_string(), value),
                    };
                }
                "Gosub" => {
                    let target = args.strip_suffix(",s,1").unwrap();
                    call(contexts, target, at, globals, depth + 1);
                }
                "GotoIf" => {
                    let (condition, target) = args.rsplit_once('?').unwrap();
                    if eval_condition(condition, &locals, globals) {
                        pc = label(steps, target);
                    }
                }
                "GotoIfTime" => {
                    let (fields, target) = args.rsplit_once('?').unwrap();
                    if eval_time(fields, at) {
                        pc = label(steps, target);
                    }
                }
                other => panic!("applicazione inattesa {other}"),
            }
        }
    }

    /// Esito della subroutine dell'orario: `YGG_SCH` dopo il `Return`.
    fn run(contexts: &HashMap<String, Steps>, name: &str, at: Timestamp) -> bool {
        let mut globals = HashMap::new();
        call(
            contexts,
            &format!("tenant-acme-sch_{name}"),
            at,
            &mut globals,
            0,
        );
        match globals.get("YGG_SCH").map(String::as_str) {
            Some("1") => true,
            Some("0") => false,
            other => panic!("{name}: YGG_SCH = {other:?}"),
        }
    }

    fn local(day: Date, hour: i8, minute: i8) -> Timestamp {
        day.at(hour, minute, 0, 0)
            .to_zoned(TimeZone::get(TZ).unwrap())
            .unwrap()
            .timestamp()
    }

    #[test]
    fn times_and_weekdays_use_native_gotoiftime_with_the_tenant_timezone() {
        let all = sample_schedules();
        let from = date(2026, 11, 9);
        let office = schedule_dialplan("acme", &all["Ufficio"], &all, TZ, from, 400);
        assert!(
            office.starts_with("[tenant-acme-sch_Ufficio]\n"),
            "{office}"
        );
        // Asterisk comprende il minuto finale: la fascia 09:00–13:00 finisce
        // alle 12:59.
        for range in ["09:00-12:59", "14:00-17:59"] {
            assert!(
                office.contains(&format!(
                    "GotoIfTime({range},mon&tue&wed&thu&fri,*,*,Europe/Rome?"
                )),
                "{office}"
            );
        }
        assert!(
            office.contains("Gosub(tenant-acme-sch_Festivita,s,1)"),
            "{office}"
        );
        // Le regole di Ufficio sono native; legge la data solo per il
        // limite dell'orizzonte, perché Festività è espansa.
        assert_eq!(office.matches("STRFTIME").count(), 2, "{office}");

        // Venerdì e domenica 22:00–02:00: la coda è del giorno dopo.
        let night = schedule_dialplan("acme", &all["Notte"], &all, TZ, from, 400);
        assert!(
            night.contains("GotoIfTime(22:00-23:59,fri&sun,*,*,Europe/Rome?"),
            "{night}"
        );
        assert!(
            night.contains("GotoIfTime(00:00-01:59,sat&mon,*,*,Europe/Rome?"),
            "{night}"
        );
        let midnight = schedule_dialplan("acme", &all["FinoMezzanotte"], &all, TZ, from, 400);
        assert!(
            midnight.contains("GotoIfTime(22:00-23:59,*,*,*,Europe/Rome?"),
            "{midnight}"
        );
        assert!(!midnight.contains("GotoIfTime(00:00"), "{midnight}");
        let months = schedule_dialplan("acme", &all["MeseNativo"], &all, TZ, from, 400);
        assert!(
            months.contains("GotoIfTime(10:00-11:59,*,1&15&31,aug&dec,Europe/Rome?"),
            "{months}"
        );
        let other = schedule_dialplan("acme", &all["Ufficio"], &all, "America/New_York", from, 400);
        assert!(other.contains(",America/New_York?"), "{other}");
        assert!(!other.contains("Europe/Rome"), "{other}");

        // Minuto di confine.
        let contexts = parse_contexts(&all_dialplans(&all, from, 400));
        let tuesday = date(2026, 11, 10);
        assert!(run(&contexts, "Ufficio", local(tuesday, 12, 59)));
        assert!(!run(&contexts, "Ufficio", local(tuesday, 13, 0)));
        assert!(!run(&contexts, "Ufficio", local(tuesday, 8, 59)));
        assert!(run(&contexts, "Ufficio", local(tuesday, 9, 0)));
        assert!(run(&contexts, "Notte", local(date(2026, 11, 14), 1, 59)));
        assert!(!run(&contexts, "Notte", local(date(2026, 11, 14), 2, 0)));
        assert!(!run(&contexts, "Notte", local(date(2026, 11, 13), 1, 0)));
    }

    /// Le date di 8 cifre nelle condizioni del testo.
    /// (Il limite dell'orizzonte, `> …]?off`, escluso.)
    fn dates_in(text: &str) -> Vec<i64> {
        text.lines()
            .filter(|line| !line.ends_with("?off)"))
            .flat_map(|line| line.split(|c: char| !c.is_ascii_digit()))
            .filter(|token| token.len() == 8)
            .map(|token| token.parse().unwrap())
            .collect()
    }

    #[test]
    fn ordinals_years_ranges_dates_and_easter_are_expanded_over_the_horizon() {
        let all = sample_schedules();
        let from = date(2026, 11, 9);
        let last = 20271213; // from + 399 giorni
        let ordinals = schedule_dialplan("acme", &all["Ordinali"], &all, TZ, from, 400);
        assert!(
            ordinals.contains("Set(LOCAL(YGG_D)=${STRFTIME(${LOCAL(YGG_T)},Europe/Rome,%Y%m%d)})"),
            "{ordinals}"
        );
        // Secondo lunedì: il primo è oggi, l'ultimo il 13 dicembre 2027.
        assert!(
            ordinals.contains(
                "GotoIf($[${LOCAL(YGG_D)} >= 20261109 & ${LOCAL(YGG_D)} <= 20261109 & ${LOCAL(YGG_HM)} >= 0800 & ${LOCAL(YGG_HM)} < 1800]?"
            ),
            "{ordinals}"
        );
        assert!(ordinals.contains("<= 20271213 &"), "{ordinals}");
        assert!(
            ordinals.contains("${LOCAL(YGG_D)} >= 20261127 & ${LOCAL(YGG_D)} <= 20261127]?"),
            "{ordinals}"
        );
        let easter = schedule_dialplan("acme", &all["Pasqua"], &all, TZ, from, 400);
        assert!(
            easter.contains("${LOCAL(YGG_D)} >= 20270326 & ${LOCAL(YGG_D)} <= 20270326 &"),
            "{easter}"
        );
        assert!(
            easter.contains("${LOCAL(YGG_D)} >= 20270328 & ${LOCAL(YGG_D)} <= 20270329 &"),
            "{easter}"
        );
        assert!(
            easter.contains("${LOCAL(YGG_D)} >= 20270517 & ${LOCAL(YGG_D)} <= 20270517 &"),
            "{easter}"
        );
        let year = schedule_dialplan("acme", &all["Anno2027"], &all, TZ, from, 400);
        assert_eq!(dates_in(&year), [20270624, 20270624], "{year}");
        let winter = schedule_dialplan("acme", &all["Inverno"], &all, TZ, from, 400);
        assert_eq!(dates_in(&winter), [20261220, 20270106], "{winter}");
        // Nessuna data prima di `from` né oltre l'orizzonte.
        let text = all_dialplans(&all, from, 400);
        let found = dates_in(&text);
        assert!(!found.is_empty());
        for value in found {
            assert!((20261109..=last).contains(&value), "{value}");
        }
        // Orizzonte di 30 giorni: il secondo lunedì di gennaio è fuori.
        let short = schedule_dialplan("acme", &all["Ordinali"], &all, TZ, from, 30);
        assert!(!short.contains("2027"), "{short}");
        assert_eq!(SCHEDULE_HORIZON_DAYS, 400);
    }

    #[test]
    fn exclusions_references_and_cycles() {
        let all = sample_schedules();
        let from = date(2026, 11, 9);
        let composed = schedule_dialplan("acme", &all["Composto"], &all, TZ, from, 400);
        for target in ["Ufficio", "Inverno", "Pasqua"] {
            assert!(
                composed.contains(&format!("Gosub(tenant-acme-sch_{target},s,1)")),
                "{composed}"
            );
        }
        // Un orario in un ciclo, o che ne raggiunge uno, non ha subroutine:
        // nessun Gosub che non finisce.
        for name in ["CicloA", "CicloB", "VersoCiclo", "CondCiclo"] {
            assert_eq!(
                schedule_dialplan("acme", &all[name], &all, TZ, from, 400),
                ""
            );
        }
        let text = all_dialplans(&all, from, 400);
        assert!(!text.contains("sch_Ciclo"), "{text}");
        assert!(!text.contains("sch_Fantasma"), "{text}");
        assert!(!text.contains("sch_VersoCiclo"), "{text}");
    }

    /// Confronto incrociato (Review Focus 1): il valutatore e il testo
    /// generato, interpretato, danno lo stesso esito su 2000 istanti
    /// pseudo-casuali nell'orizzonte e, ogni dieci minuti e un minuto prima,
    /// nei giorni del cambio d'ora, a fine anno e nelle notti di venerdì.
    #[test]
    fn generated_dialplan_agrees_with_the_evaluator() {
        let all = sample_schedules();
        let from = date(2026, 3, 1);
        let contexts = parse_contexts(&all_dialplans(&all, from, SCHEDULE_HORIZON_DAYS));
        let start = local(from, 0, 0);
        let end = local(from + i64::from(SCHEDULE_HORIZON_DAYS).days(), 0, 0);
        let span = end.duration_since(start).as_secs();
        let mut instants = Vec::new();
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..2000 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let offset = (seed >> 11) % span as u64;
            instants.push(start + SignedDuration::from_secs(offset as i64));
        }
        for day in [
            date(2026, 3, 27),
            date(2026, 3, 28),
            date(2026, 3, 29),
            date(2026, 3, 31),
            date(2026, 10, 24),
            date(2026, 10, 25),
            date(2026, 10, 31),
            date(2026, 12, 31),
            date(2027, 1, 1),
            date(2027, 2, 28),
            date(2027, 3, 28),
        ] {
            let midnight = local(day, 0, 0);
            for step in 0..(25 * 6) {
                let at = midnight + SignedDuration::from_mins(step * 10);
                instants.push(at);
                instants.push(at - SignedDuration::from_mins(1));
            }
        }
        let zone = TimeZone::get(TZ).unwrap();
        let mut matched: HashMap<&str, usize> = HashMap::new();
        for name in all.keys() {
            let generated = contexts.contains_key(&format!("tenant-acme-sch_{name}"));
            for &at in instants.iter().filter(|&&at| at >= start && at < end) {
                let expected = schedule_matches(name, &all, at.to_zoned(zone.clone()));
                let got = generated && run(&contexts, name, at);
                assert_eq!(got, expected, "{name} {}", at.to_zoned(zone.clone()));
                *matched.entry(name).or_default() += usize::from(got);
            }
        }
        // Il confronto non è banale: gli orari corrispondono davvero.
        for name in [
            "Ufficio",
            "Notte",
            "FineMese",
            "Capodanno",
            "Ordinali",
            "Inverno",
            "CambioOra",
            "Pasqua",
            "Composto",
            "Festivita",
        ] {
            assert!(matched[name] > 0, "{name} non corrisponde mai");
        }
    }

    /// Review Focus 2: oltre l'orizzonte le regole espanse non corrispondono
    /// più, quelle native sì.
    #[test]
    fn expanded_rules_stop_matching_after_the_horizon() {
        let all = sample_schedules();
        let from = date(2026, 11, 9);
        let contexts = parse_contexts(&all_dialplans(&all, from, 400));
        let christmas = local(date(2027, 12, 25), 10, 0);
        let zone = TimeZone::get(TZ).unwrap();
        assert!(schedule_matches(
            "Festivita",
            &all,
            christmas.to_zoned(zone.clone())
        ));
        assert!(!run(&contexts, "Festivita", christmas));
        // Ufficio è nativo ma esclude Festività, che è espansa: oltre
        // l'orizzonte non corrisponde più nemmeno lui, invece di tornare
        // aperto nei giorni di festa.
        assert!(!run(&contexts, "Ufficio", local(date(2027, 12, 27), 10, 0)));
        assert!(!run(&contexts, "Ufficio", local(date(2028, 1, 4), 10, 0)));
        assert!(!run(&contexts, "Composto", local(date(2028, 1, 4), 12, 30)));
        // Il 13 dicembre 2027, ultimo giorno dell'orizzonte, sì.
        assert!(run(&contexts, "Ufficio", local(date(2027, 12, 13), 10, 0)));
        // Solo nativo: corrisponde ancora.
        assert!(run(&contexts, "Notte", local(date(2028, 1, 7), 23, 0)));
        let office = schedule_dialplan("acme", &all["Ufficio"], &all, TZ, from, 400);
        assert!(
            office.contains("GotoIf($[${LOCAL(YGG_D)} > 20271213]?off)"),
            "{office}"
        );
        assert!(
            office.contains("same => n(off),Set(YGG_SCH=0)\nsame => n,Return()\n"),
            "{office}"
        );
        let night = schedule_dialplan("acme", &all["Notte"], &all, TZ, from, 400);
        assert!(!night.contains("off"), "{night}");
    }

    async fn tenant_with_inbound(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
        make_active_tenant(&mongo.ctx, slug, slug).await;
        let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
        for number in ["100", "101"] {
            create_extension(&db, number, "Interno", slug)
                .await
                .unwrap();
        }
        create_queue(
            &db,
            "600",
            "Vendite",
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
            "ufficio",
            "prov",
            "0612345678",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
        db
    }

    fn rule_to(schedule: &str, kind: DestinationKind, number: &str) -> InboundRule {
        InboundRule {
            schedule: schedule.to_string(),
            destination: to(kind, number),
        }
    }

    const MARKER: &str = "UserEvent(YggStep,kind: inbound_route,route: ufficio,trunk: prov,did: ${FILTER(0-9+,${EXTEN})})";

    #[tokio::test]
    async fn inbound_rules_call_each_schedule_in_order_then_otherwise() {
        let mongo = common::start().await;
        let db = tenant_with_inbound(&mongo, "acme").await;
        create_schedule(&db, "Ufficio", None, &office().rules[..1])
            .await
            .unwrap();
        create_schedule(
            &db,
            "Sera",
            None,
            &[ScheduleRule {
                times: times(&[("18:00", "22:00")]),
                ..ScheduleRule::default()
            }],
        )
        .await
        .unwrap();
        assert!(
            set_inbound_rules(
                &db,
                "ufficio",
                &[
                    rule_to("Ufficio", DestinationKind::Queue, "600"),
                    rule_to("Sera", DestinationKind::Extension, "101"),
                ]
            )
            .await
            .unwrap()
        );

        let (_, dialplan) = generate(&mongo).await;

        let inbound = context(&dialplan, "from-trunk-acme-prov");
        let expected = format!(
            "exten => 0612345678,1,{MARKER}\n\
             same => n,Gosub(tenant-acme-sch_Ufficio,s,1)\n\
             same => n,UserEvent(YggStep,kind: schedule,route: ufficio,schedule: Ufficio,matched: ${{YGG_SCH}},destination: queue,number: 600)\n\
             same => n,GotoIf($[${{YGG_SCH}}=1]?tenant-acme-in_ufficio,1,1)\n\
             same => n,Gosub(tenant-acme-sch_Sera,s,1)\n\
             same => n,UserEvent(YggStep,kind: schedule,route: ufficio,schedule: Sera,matched: ${{YGG_SCH}},destination: extension,number: 101)\n\
             same => n,GotoIf($[${{YGG_SCH}}=1]?tenant-acme-in_ufficio,2,1)\n\
             same => n,UserEvent(YggStep,kind: schedule,route: ufficio,schedule: ,matched: 1,destination: extension,number: 100)\n\
             same => n,Dial(PJSIP/acme-100)\n"
        );
        assert!(inbound.contains(&expected), "{inbound}");
        let targets = context(&dialplan, "tenant-acme-in_ufficio");
        assert!(
            targets.starts_with(
                "exten => 1,1,UserEvent(YggStep,kind: queue,queue: 600)\n\
                 same => n,Queue(acme-600)\n\
                 exten => 2,1,Dial(PJSIP/acme-101)\n"
            ),
            "{targets}"
        );
        let office = context(&dialplan, "tenant-acme-sch_Ufficio");
        assert!(office.contains(",Europe/Rome?"), "{office}");
        context(&dialplan, "tenant-acme-sch_Sera");
        // Nessun context include le destinazioni delle regole o gli orari.
        assert!(
            !dialplan.contains("include => tenant-acme-in_"),
            "{dialplan}"
        );
        assert!(
            !dialplan.contains("include => tenant-acme-sch_"),
            "{dialplan}"
        );
    }

    #[tokio::test]
    async fn inbound_route_without_rules_is_unchanged() {
        let mongo = common::start().await;
        let db = tenant_with_inbound(&mongo, "acme").await;
        create_schedule(&db, "Ufficio", None, &office().rules[..1])
            .await
            .unwrap();

        let (_, dialplan) = generate(&mongo).await;

        let inbound = context(&dialplan, "from-trunk-acme-prov");
        assert!(
            inbound.starts_with(&format!(
                "exten => 0612345678,1,{MARKER}\nsame => n,Dial(PJSIP/acme-100)\nexten => h,1,Hangup()\n"
            )),
            "{inbound}"
        );
        assert!(!dialplan.contains("tenant-acme-in_"), "{dialplan}");
        assert!(!dialplan.contains("kind: schedule"), "{dialplan}");
        // L'orario ha comunque la sua subroutine (servirà alle rotte in uscita).
        context(&dialplan, "tenant-acme-sch_Ufficio");
    }

    /// Review Focus 3: una regola che cita un orario cancellato o una
    /// destinazione cancellata è saltata con un `warn`; le altre regole e
    /// «altrimenti» restano.
    #[tokio::test]
    async fn rules_with_missing_schedule_or_destination_are_skipped_with_a_warning() {
        use mongodb::bson::doc;
        let mongo = common::start().await;
        let db = tenant_with_inbound(&mongo, "acme").await;
        for name in ["Ufficio", "Sera", "Notte"] {
            create_schedule(&db, name, None, &[ScheduleRule::default()])
                .await
                .unwrap();
        }
        assert!(
            set_inbound_rules(
                &db,
                "ufficio",
                &[
                    rule_to("Sera", DestinationKind::Extension, "101"),
                    rule_to("Notte", DestinationKind::Queue, "600"),
                    rule_to("Ufficio", DestinationKind::Queue, "600"),
                ]
            )
            .await
            .unwrap()
        );
        assert!(delete_schedule(&db, "Sera").await.unwrap());
        db.collection::<mongodb::bson::Document>("inbound_routes")
            .update_one(
                doc! { "_id": "ufficio" },
                doc! { "$set": { "rules.1.destination.number": "699" } },
            )
            .await
            .unwrap();

        let (_, dialplan, logs) = generate_logged(&mongo).await;

        let inbound = context(&dialplan, "from-trunk-acme-prov");
        assert!(!inbound.contains("sch_Sera"), "{inbound}");
        assert!(!inbound.contains("sch_Notte"), "{inbound}");
        assert!(
            inbound.contains("same => n,Gosub(tenant-acme-sch_Ufficio,s,1)\n"),
            "{inbound}"
        );
        assert!(
            inbound.contains("GotoIf($[${YGG_SCH}=1]?tenant-acme-in_ufficio,3,1)\n"),
            "{inbound}"
        );
        assert!(inbound.contains("schedule: ,matched: 1,destination: extension,number: 100)\nsame => n,Dial(PJSIP/acme-100)\n"), "{inbound}");
        assert!(logs.contains("WARN"), "{logs}");
        assert!(logs.contains("Sera"), "{logs}");
        assert!(logs.contains("699"), "{logs}");

        // Tutte le regole saltate: lo stesso testo della Fase 1.
        delete_schedule(&db, "Ufficio").await.unwrap();
        let (_, dialplan) = generate(&mongo).await;
        let inbound = context(&dialplan, "from-trunk-acme-prov");
        assert!(
            inbound.starts_with(&format!(
                "exten => 0612345678,1,{MARKER}\nsame => n,Dial(PJSIP/acme-100)\n"
            )),
            "{inbound}"
        );
    }

    #[tokio::test]
    async fn schedules_of_two_tenants_stay_separate() {
        let mongo = common::start().await;
        let acme = tenant_with_inbound(&mongo, "acme").await;
        let beta = tenant_with_inbound(&mongo, "beta").await;
        create_schedule(
            &acme,
            "Ufficio",
            None,
            &[ScheduleRule {
                times: times(&[("09:00", "10:00")]),
                ..ScheduleRule::default()
            }],
        )
        .await
        .unwrap();
        create_schedule(
            &beta,
            "Ufficio",
            None,
            &[ScheduleRule {
                times: times(&[("15:00", "16:00")]),
                ..ScheduleRule::default()
            }],
        )
        .await
        .unwrap();
        let mut settings = get_settings(&beta).await.unwrap();
        settings.timezone = "America/New_York".to_string();
        update_settings(&beta, &settings).await.unwrap();
        for db in [&acme, &beta] {
            assert!(
                set_inbound_rules(
                    db,
                    "ufficio",
                    &[rule_to("Ufficio", DestinationKind::Queue, "600")]
                )
                .await
                .unwrap()
            );
        }

        let (_, dialplan) = generate(&mongo).await;

        let a = context(&dialplan, "tenant-acme-sch_Ufficio");
        let b = context(&dialplan, "tenant-beta-sch_Ufficio");
        assert!(
            a.contains("GotoIfTime(09:00-09:59,*,*,*,Europe/Rome?"),
            "{a}"
        );
        assert!(
            b.contains("GotoIfTime(15:00-15:59,*,*,*,America/New_York?"),
            "{b}"
        );
        assert!(!a.contains("15:00") && !b.contains("09:00"));
        let acme_in = context(&dialplan, "from-trunk-acme-prov");
        let beta_in = context(&dialplan, "from-trunk-beta-prov");
        assert!(
            acme_in.contains("Gosub(tenant-acme-sch_Ufficio,s,1)")
                && !acme_in.contains("tenant-beta"),
            "{acme_in}"
        );
        assert!(
            beta_in.contains("Gosub(tenant-beta-sch_Ufficio,s,1)")
                && !beta_in.contains("tenant-acme"),
            "{beta_in}"
        );
        assert!(context(&dialplan, "tenant-beta-in_ufficio").contains("Queue(beta-600)"));
    }

    /// Nei nomi dei context e negli argomenti finiscono solo valori
    /// validati: un orario o un fuso modificati a mano non entrano.
    #[tokio::test]
    async fn only_validated_names_reach_the_contexts() {
        use mongodb::bson::doc;
        let mongo = common::start().await;
        let db = tenant_with_inbound(&mongo, "acme").await;
        create_schedule(&db, "Ufficio", None, &office().rules[..1])
            .await
            .unwrap();
        assert!(
            set_inbound_rules(
                &db,
                "ufficio",
                &[rule_to("Ufficio", DestinationKind::Queue, "600")]
            )
            .await
            .unwrap()
        );
        db.collection::<mongodb::bson::Document>("schedules")
            .insert_one(doc! { "_id": "x-y,1)", "rules": [ {} ], "created_at": mongodb::bson::DateTime::now() })
            .await
            .unwrap();
        db.collection::<mongodb::bson::Document>("inbound_routes")
            .update_one(doc! { "_id": "ufficio" }, doc! { "$push": { "rules": { "schedule": "x-y,1)", "destination": { "kind": "extension", "number": "101" } } } })
            .await
            .unwrap();
        db.collection::<mongodb::bson::Document>("tenant_settings")
            .update_one(
                doc! { "_id": "tenant" },
                doc! { "$set": { "timezone": "Europe/Rome?x", "cdr_retention_months": 12, "mask_external_names": false, "default_country": "IT" } },
            )
            .upsert(true)
            .await
            .unwrap();

        let (_, dialplan, logs) = generate_logged(&mongo).await;

        assert!(!dialplan.contains("x-y"), "{dialplan}");
        assert!(!dialplan.contains("?x"), "{dialplan}");
        assert!(context(&dialplan, "tenant-acme-sch_Ufficio").contains("Europe/Rome?"));
        assert!(logs.contains("x-y"), "{logs}");
        assert!(logs.contains("Europe/Rome?x"), "{logs}");
    }

    /// La generazione espande le date dal giorno corrente nel fuso del
    /// tenant: rigenerare sposta l'orizzonte.
    #[tokio::test]
    async fn generation_moves_the_horizon_from_today() {
        let mongo = common::start().await;
        let db = tenant_with_inbound(&mongo, "acme").await;
        create_schedule(
            &db,
            "Lunedi",
            None,
            &[ScheduleRule {
                weekdays: vec![nth(2, Day::Mon)],
                ..ScheduleRule::default()
            }],
        )
        .await
        .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let read = || std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();

        let now: Timestamp = "2026-11-08T23:30:00Z".parse().unwrap(); // 9 novembre a Roma
        generate_config_at(&mongo.ctx, tmp.path(), now)
            .await
            .unwrap();
        let first = context(&read(), "tenant-acme-sch_Lunedi");
        assert_eq!(dates_in(&first).first(), Some(&20261109), "{first}");
        assert_eq!(dates_in(&first).last(), Some(&20271213), "{first}");

        generate_config_at(
            &mongo.ctx,
            tmp.path(),
            now + SignedDuration::from_hours(24 * 30),
        )
        .await
        .unwrap();
        let later = context(&read(), "tenant-acme-sch_Lunedi");
        assert_eq!(dates_in(&later).first(), Some(&20261214), "{later}");
        assert_eq!(dates_in(&later).last(), Some(&20280110), "{later}");
    }

    /// Review Focus 2: all'avvio, se l'ultima generazione è più vecchia
    /// dell'orizzonte, un `warn` lo dice.
    #[tokio::test]
    async fn expired_horizon_is_reported_at_startup() {
        let mongo = common::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let now: Timestamp = "2026-11-10T03:00:00Z".parse().unwrap();

        assert!(!warn_if_horizon_expired(tmp.path(), now), "nessun file");
        generate_config_at(&mongo.ctx, tmp.path(), now)
            .await
            .unwrap();
        assert!(!warn_if_horizon_expired(
            tmp.path(),
            now + SignedDuration::from_hours(24 * 399)
        ));
        assert!(
            String::from_utf8(logs.0.lock().unwrap().clone())
                .unwrap()
                .is_empty()
        );
        assert!(warn_if_horizon_expired(
            tmp.path(),
            now + SignedDuration::from_hours(24 * 401)
        ));
        let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(
            text.contains("WARN") && text.contains("orizzonte"),
            "{text}"
        );
        // La prima riga dice anche dove finisce l'orizzonte (senza tenant,
        // da oggi in UTC), e il controllo usa quella.
        let first = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
        let first = first.lines().next().unwrap().to_string();
        assert!(first.contains("fino al 2027-12-15T00:00:00"), "{first}");
        std::fs::write(
            tmp.path().join("extensions.conf"),
            "; yggdrasil: generato il 2026-11-10T03:00:00Z, orizzonte degli orari fino al 2026-11-20T00:00:00Z\n",
        )
        .unwrap();
        assert!(!warn_if_horizon_expired(
            tmp.path(),
            "2026-11-19T23:00:00Z".parse().unwrap()
        ));
        assert!(warn_if_horizon_expired(
            tmp.path(),
            "2026-11-20T01:00:00Z".parse().unwrap()
        ));
        // Una prima riga enorme non si legge tutta.
        std::fs::write(tmp.path().join("extensions.conf"), "x".repeat(1 << 20)).unwrap();
        assert!(!warn_if_horizon_expired(tmp.path(), now));
    }

    /// Asterisk tronca i nomi dei context a 79 caratteri: oltre, il nome si
    /// accorcia con un suffisso deterministico, diverso per nomi diversi.
    #[tokio::test]
    async fn long_context_names_are_shortened_without_collisions() {
        let mongo = common::start().await;
        let slug = "a".repeat(30) + "-b"; // 32 caratteri
        make_active_tenant(&mongo.ctx, &slug, "Lungo").await;
        let db = mongo.ctx.tenant(&TenantSlug::parse(&slug).unwrap());
        create_extension(&db, "100", "Uno", &slug).await.unwrap();
        let trunk = "t".repeat(64);
        create_trunk(&db, &trunk, "Provider", "sip.provider.test", 5060, "u", "p")
            .await
            .unwrap();
        let route = "r".repeat(64);
        create_inbound_route(
            &db,
            &route,
            &trunk,
            "0612345678",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
        let first = "s".repeat(63) + "1";
        let second = "s".repeat(63) + "2";
        for name in [&first, &second] {
            create_schedule(
                &db,
                name,
                None,
                &[ScheduleRule {
                    times: times(&[("09:00", "10:00")]),
                    ..ScheduleRule::default()
                }],
            )
            .await
            .unwrap();
        }
        create_schedule(&db, "Rif", None, &[reference(&first, false)])
            .await
            .unwrap();
        assert!(
            set_inbound_rules(
                &db,
                &route,
                &[
                    rule_to(&first, DestinationKind::Extension, "100"),
                    rule_to(&second, DestinationKind::Extension, "100")
                ]
            )
            .await
            .unwrap()
        );

        let (pjsip, dialplan) = generate(&mongo).await;

        let names: Vec<&str> = dialplan
            .lines()
            .filter_map(|line| line.strip_prefix('[').and_then(|l| l.strip_suffix(']')))
            .collect();
        for name in &names {
            assert!(name.len() <= 79, "{name}");
        }
        let unique: std::collections::HashSet<&&str> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "{names:?}");
        let schedules: Vec<&&str> = names.iter().filter(|n| n.contains("-sch_")).collect();
        assert_eq!(schedules.len(), 3, "{names:?}");
        assert!(
            names
                .iter()
                .any(|n| n.starts_with(&format!("tenant-{slug}-in_"))),
            "{names:?}"
        );
        let inbound = names.iter().find(|n| n.starts_with("from-trunk-")).unwrap();
        assert!(pjsip.contains(&format!("context = {inbound}\n")), "{pjsip}");
        // Ogni salto porta a un context che esiste.
        for line in dialplan.lines() {
            for (start, call) in [("Gosub(", ",s,1)"), ("?", ",1,1)")] {
                if let Some(rest) = line.split_once(start).map(|(_, r)| r)
                    && let Some((target, _)) = rest.split_once(call)
                    && target.starts_with("tenant-")
                {
                    assert!(names.contains(&target), "{target} in {line}");
                }
            }
        }
        // Lo stesso nome dà sempre lo stesso context.
        let (_, again) = generate(&mongo).await;
        assert_eq!(
            again.lines().skip(1).collect::<Vec<_>>(),
            dialplan.lines().skip(1).collect::<Vec<_>>()
        );
    }

    #[test]
    fn missing_zoneinfo_is_detected() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("Europe")).unwrap();
        std::fs::write(tmp.path().join("Europe/Rome"), "TZif").unwrap();
        assert!(!yggdrasil_telephony::config_gen::zoneinfo_missing(
            tmp.path(),
            "Europe/Rome"
        ));
        assert!(yggdrasil_telephony::config_gen::zoneinfo_missing(
            tmp.path(),
            "America/New_York"
        ));
    }
}

// --- Fase 2, pezzo 2: rotte in uscita con regole, failover, costo e limite
// di canali ---

mod outbound {
    use super::{
        DestinationKind, common, context, create_extension, create_inbound_route, create_trunk,
        generate, generate_logged, ip_trunk, make_active_tenant, mobile, set_options, to,
    };
    use std::collections::HashMap;
    use yggdrasil_db::TenantSlug;
    use yggdrasil_telephony::class_of_service::create_class_of_service;
    use yggdrasil_telephony::extension::MobileMode;
    use yggdrasil_telephony::route::{
        OutboundConditions, OutboundRule, TrunkGroup, TrunkStrategy, create_outbound_route,
        set_outbound_rules,
    };
    use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
    use yggdrasil_telephony::trunk::{
        TariffLine, create_trunk_with_options, list_trunks, order_by_cost, set_trunk_limit,
        set_trunk_tariff,
    };

    // Interprete del sottoinsieme di dialplan che generano le rotte, con la
    // semantica verificata su Asterisk 22.11 (vedi il report del Task 4):
    // `GROUP(categoria)=gruppo` sostituisce il gruppo del canale nella
    // categoria e il valore vuoto lo toglie; `GROUP_COUNT(gruppo@categoria)`
    // conta i canali; l'opzione `b(ygg-trunk-group^s^1(gruppo))` di `Dial`
    // mette in quel gruppo il canale del trunk, non quello che chiama; dopo
    // un `Dial` con risposta il dialplan non prosegue; `CHANNEL(endpoint)`
    // su un canale `Local` è un errore.

    type Steps = Vec<(Option<String>, String)>;

    /// Per ogni context, i passi di ogni exten.
    fn parse_dialplan(text: &str) -> HashMap<String, HashMap<String, Steps>> {
        let mut contexts: HashMap<String, HashMap<String, Steps>> = HashMap::new();
        let mut current: Option<(String, String)> = None;
        for line in text.lines() {
            if line.is_empty() || line.starts_with(';') || line.starts_with("include => ") {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                assert!(
                    contexts.insert(name.to_string(), HashMap::new()).is_none(),
                    "context doppio {name}"
                );
                current = Some((name.to_string(), String::new()));
                continue;
            }
            let (context, exten) = current.as_mut().expect("riga fuori da un context");
            let extens = contexts.get_mut(context.as_str()).unwrap();
            if let Some(rest) = line.strip_prefix("exten => ") {
                let (name, app) = rest.split_once(",1,").unwrap_or_else(|| panic!("{line}"));
                *exten = name.to_string();
                assert!(
                    extens
                        .insert(name.to_string(), vec![(None, app.to_string())])
                        .is_none(),
                    "exten doppio {name} in {context}"
                );
            } else if let Some(app) = line.strip_prefix("same => n,") {
                extens
                    .get_mut(exten.as_str())
                    .unwrap()
                    .push((None, app.to_string()));
            } else if let Some(rest) = line.strip_prefix("same => n(") {
                let (label, app) = rest.split_once("),").unwrap();
                extens
                    .get_mut(exten.as_str())
                    .unwrap()
                    .push((Some(label.to_string()), app.to_string()));
            } else {
                panic!("riga inattesa: {line}");
            }
        }
        contexts
    }

    /// Una chiamata da far girare nell'interprete.
    #[derive(Default)]
    struct Call {
        /// `${EXTEN}`.
        number: String,
        /// Variabili del canale (`YGG_CALLER`, `YGG_OUT_CID`,
        /// `CALLERID(num)`…).
        vars: HashMap<String, String>,
        /// `CHANNEL(endpoint)`; `None` per un canale `Local`.
        endpoint: Option<String>,
        /// Esito di ogni subroutine degli orari, per context.
        schedules: HashMap<String, bool>,
        /// `DIALSTATUS` per endpoint, eventualmente con `/HANGUPCAUSE`
        /// (`CHANUNAVAIL/28`; senza, la causa è 0); senza voce, `ANSWER`.
        outcomes: HashMap<String, String>,
        /// Canali (altri) di ogni `gruppo@categoria`.
        counts: HashMap<String, i64>,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum End {
        Hangup,
        Congestion,
        Busy,
        Answered,
    }

    #[derive(Debug)]
    struct Outcome {
        /// Endpoint, numero, CallerID e gruppo del canale del trunk (opzione
        /// `b()`) di ogni `Dial`.
        dials: Vec<(String, String, String, Option<String>)>,
        events: Vec<String>,
        end: End,
        /// `GROUP` del canale che chiama per categoria, alla fine.
        groups: HashMap<String, String>,
    }

    impl Outcome {
        fn endpoints(&self) -> Vec<&str> {
            self.dials.iter().map(|(ep, ..)| ep.as_str()).collect()
        }
    }

    struct Machine<'a> {
        call: &'a Call,
        vars: HashMap<String, String>,
        groups: HashMap<String, String>,
    }

    fn matching(text: &str, start: usize, open: char, close: char) -> usize {
        let mut depth = 0;
        for (offset, c) in text[start..].char_indices() {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return start + offset;
                }
            }
        }
        panic!("parentesi non chiusa in {text}");
    }

    fn filter(spec: &str, value: &str) -> String {
        let spec: Vec<char> = spec.chars().collect();
        let mut allowed: Vec<(char, char)> = Vec::new();
        let mut index = 0;
        while index < spec.len() {
            if index + 2 < spec.len() && spec[index + 1] == '-' {
                allowed.push((spec[index], spec[index + 2]));
                index += 3;
            } else {
                allowed.push((spec[index], spec[index]));
                index += 1;
            }
        }
        value
            .chars()
            .filter(|c| allowed.iter().any(|(a, b)| (*a..=*b).contains(c)))
            .collect()
    }

    fn substring(value: &str, spec: &str) -> String {
        let mut parts = spec.split(':');
        let offset: usize = parts.next().unwrap().parse().unwrap();
        let chars: Vec<char> = value.chars().collect();
        let start = offset.min(chars.len());
        let end = match parts.next() {
            Some(length) => (start + length.parse::<usize>().unwrap()).min(chars.len()),
            None => chars.len(),
        };
        chars[start..end].iter().collect()
    }

    // Espressioni `$[…]`: `|`, `&`, confronti, `+`, `!` e parentesi, con
    // le precedenze di Asterisk; numeri confrontati come numeri.
    fn tokens(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        let mut index = 0;
        while index < chars.len() {
            let c = chars[index];
            if c == ' ' {
                index += 1;
            } else if c == '"' {
                let end = chars[index + 1..].iter().position(|c| *c == '"').unwrap();
                out.push(format!(
                    "\"{}",
                    chars[index + 1..index + 1 + end].iter().collect::<String>()
                ));
                index += end + 2;
            } else if index + 1 < chars.len()
                && ["!=", "<=", ">="].contains(&format!("{c}{}", chars[index + 1]).as_str())
            {
                out.push(format!("{c}{}", chars[index + 1]));
                index += 2;
            } else if "=<>|&+!()".contains(c) {
                out.push(c.to_string());
                index += 1;
            } else {
                let start = index;
                while index < chars.len() && !" \"=<>|&+!()".contains(chars[index]) {
                    index += 1;
                }
                out.push(format!(
                    "\"{}",
                    chars[start..index].iter().collect::<String>()
                ));
            }
        }
        out
    }

    struct Expr {
        tokens: Vec<String>,
        pos: usize,
    }

    impl Expr {
        fn peek(&self) -> Option<&str> {
            self.tokens.get(self.pos).map(String::as_str)
        }
        fn next(&mut self) -> String {
            self.pos += 1;
            self.tokens[self.pos - 1].clone()
        }
        fn or(&mut self) -> String {
            let mut left = self.and();
            while self.peek() == Some("|") {
                self.next();
                let right = self.and();
                left = bool_value(truthy(&left) || truthy(&right));
            }
            left
        }
        fn and(&mut self) -> String {
            let mut left = self.compare();
            while self.peek() == Some("&") {
                self.next();
                let right = self.compare();
                left = bool_value(truthy(&left) && truthy(&right));
            }
            left
        }
        fn compare(&mut self) -> String {
            let left = self.add();
            let Some(op) = self
                .peek()
                .filter(|op| ["=", "!=", "<", "<=", ">", ">="].contains(op))
                .map(str::to_string)
            else {
                return left;
            };
            self.next();
            let right = self.add();
            let ordering = match (left.parse::<i64>(), right.parse::<i64>()) {
                (Ok(l), Ok(r)) => l.cmp(&r),
                _ => left.cmp(&right),
            };
            bool_value(match op.as_str() {
                "=" => ordering.is_eq(),
                "!=" => !ordering.is_eq(),
                "<" => ordering.is_lt(),
                "<=" => ordering.is_le(),
                ">" => ordering.is_gt(),
                _ => ordering.is_ge(),
            })
        }
        fn add(&mut self) -> String {
            let mut left = self.unary();
            while self.peek() == Some("+") {
                self.next();
                let right = self.unary();
                left = (left.parse::<i64>().unwrap() + right.parse::<i64>().unwrap()).to_string();
            }
            left
        }
        fn unary(&mut self) -> String {
            match self.peek() {
                Some("!") => {
                    self.next();
                    bool_value(!truthy(&self.unary()))
                }
                Some("(") => {
                    self.next();
                    let value = self.or();
                    assert_eq!(self.next(), ")");
                    value
                }
                _ => {
                    let token = self.next();
                    token.strip_prefix('"').expect("operando").to_string()
                }
            }
        }
    }

    fn truthy(value: &str) -> bool {
        !(value.is_empty() || value == "0")
    }

    fn bool_value(value: bool) -> String {
        if value { "1" } else { "0" }.to_string()
    }

    fn eval_expr(text: &str) -> String {
        let mut expr = Expr {
            tokens: tokens(text),
            pos: 0,
        };
        let value = expr.or();
        assert_eq!(expr.pos, expr.tokens.len(), "espressione {text}");
        value
    }

    impl Machine<'_> {
        fn subst(&self, text: &str) -> String {
            let mut out = String::new();
            let mut index = 0;
            while index < text.len() {
                let rest = &text[index..];
                if rest.starts_with("${") {
                    let end = matching(text, index + 1, '{', '}');
                    let inner = self.subst(&text[index + 2..end]);
                    out.push_str(&self.variable(&inner));
                    index = end + 1;
                } else if rest.starts_with("$[") {
                    let end = matching(text, index + 1, '[', ']');
                    let inner = self.subst(&text[index + 2..end]);
                    out.push_str(&eval_expr(&inner));
                    index = end + 1;
                } else {
                    let c = rest.chars().next().unwrap();
                    out.push(c);
                    index += c.len_utf8();
                }
            }
            out
        }

        fn variable(&self, inner: &str) -> String {
            let call = |name: &str| {
                inner
                    .strip_prefix(name)
                    .and_then(|r| r.strip_prefix('('))
                    .and_then(|r| r.strip_suffix(')'))
            };
            if let Some(args) = call("FILTER") {
                let (spec, value) = args.split_once(',').unwrap();
                return filter(spec, value);
            }
            if let Some(args) = call("IF") {
                let (condition, branches) = args.split_once('?').unwrap();
                let (yes, no) = branches.split_once(':').unwrap();
                return if truthy(condition) { yes } else { no }.to_string();
            }
            if let Some(name) = call("GROUP_COUNT") {
                let (group, category) = name.split_once('@').unwrap();
                let own = self
                    .groups
                    .get(category)
                    .is_some_and(|g| g.eq_ignore_ascii_case(group));
                let others = self.call.counts.get(name).copied().unwrap_or(0);
                return (others + i64::from(own)).to_string();
            }
            if inner == "CHANNEL(endpoint)" {
                return self
                    .call
                    .endpoint
                    .clone()
                    .expect("CHANNEL(endpoint) su un canale Local");
            }
            let (name, spec) = match inner.split_once(':') {
                Some((name, spec)) => (name, Some(spec)),
                None => (inner, None),
            };
            let value = if name == "EXTEN" {
                self.call.number.clone()
            } else {
                self.vars.get(name).cloned().unwrap_or_default()
            };
            match spec {
                Some(spec) => substring(&value, spec),
                None => value,
            }
        }
    }

    /// Fa girare `exten` di `context` (`EXTEN` = `call.number`).
    fn run(
        contexts: &HashMap<String, HashMap<String, Steps>>,
        context: &str,
        exten: &str,
        call: &Call,
    ) -> Outcome {
        let mut machine = Machine {
            call,
            vars: call.vars.clone(),
            groups: HashMap::new(),
        };
        let mut dials = Vec::new();
        let mut events = Vec::new();
        let mut steps: &Steps = contexts
            .get(context)
            .and_then(|extens| extens.get(exten))
            .unwrap_or_else(|| panic!("exten {exten} assente in {context}"));
        let label = |steps: &Steps, name: &str| {
            let found: Vec<usize> = steps
                .iter()
                .enumerate()
                .filter(|(_, (label, _))| label.as_deref() == Some(name))
                .map(|(index, _)| index)
                .collect();
            assert_eq!(found.len(), 1, "etichetta {name}");
            found[0]
        };
        let mut pc = 0;
        for _ in 0..10_000 {
            let (_, app) = steps
                .get(pc)
                .unwrap_or_else(|| panic!("fine dell'exten {exten} senza chiusura"));
            pc += 1;
            let (app, args) = app.split_once('(').unwrap();
            let args = args.strip_suffix(')').unwrap();
            let end = match app {
                "NoOp" => None,
                "Hangup" => Some(End::Hangup),
                "Congestion" => Some(End::Congestion),
                "Busy" => Some(End::Busy),
                "Queue" => Some(End::Answered),
                "UserEvent" => {
                    events.push(machine.subst(args));
                    None
                }
                "Set" => {
                    let (var, value) = args.split_once('=').unwrap();
                    let value = machine.subst(value);
                    if let Some(category) =
                        var.strip_prefix("GROUP(").and_then(|v| v.strip_suffix(')'))
                    {
                        if value.is_empty() {
                            machine.groups.remove(category);
                        } else {
                            machine.groups.insert(category.to_string(), value);
                        }
                    } else {
                        machine.vars.insert(var.to_string(), value);
                    }
                    None
                }
                "Gosub" => {
                    let target = args.strip_suffix(",s,1").unwrap();
                    assert!(contexts.contains_key(target), "Gosub verso {target}");
                    let matched = call.schedules.get(target).copied().unwrap_or(false);
                    machine
                        .vars
                        .insert("YGG_SCH".to_string(), bool_value(matched));
                    None
                }
                "GotoIf" | "Goto" => {
                    let args = machine.subst(args);
                    let target = if app == "Goto" {
                        Some(args.as_str())
                    } else {
                        let (condition, target) = args.rsplit_once('?').unwrap();
                        truthy(condition).then_some(target)
                    };
                    match target.map(|t| t.split(',').collect::<Vec<_>>()) {
                        Some(parts) if parts.len() == 3 => {
                            steps = contexts
                                .get(parts[0])
                                .and_then(|extens| extens.get(parts[1]))
                                .unwrap_or_else(|| panic!("salto verso {args}"));
                            pc = 0;
                        }
                        Some(parts) => pc = label(steps, parts[0]),
                        None => {}
                    }
                    None
                }
                "Dial" => {
                    let args = machine.subst(args);
                    let (target, options) = args.split_once(",,").unwrap_or((&args, ""));
                    let group = (!options.is_empty()).then(|| {
                        options
                            .strip_prefix("b(ygg-trunk-group^s^1(")
                            .and_then(|o| o.strip_suffix("))"))
                            .unwrap_or_else(|| panic!("opzioni inattese {options}"))
                            .to_string()
                    });
                    assert!(
                        group.is_none() || contexts.contains_key("ygg-trunk-group"),
                        "manca [ygg-trunk-group]"
                    );
                    let target = target.strip_prefix("PJSIP/").unwrap();
                    let (number, endpoint) = match target.split_once('@') {
                        Some((number, endpoint)) => (number.to_string(), endpoint.to_string()),
                        None => (String::new(), target.to_string()),
                    };
                    let callerid = machine
                        .vars
                        .get("CALLERID(num)")
                        .cloned()
                        .unwrap_or_default();
                    let status = call
                        .outcomes
                        .get(&endpoint)
                        .cloned()
                        .unwrap_or_else(|| "ANSWER".to_string());
                    dials.push((endpoint, number, callerid, group));
                    if status == "ANSWER" {
                        Some(End::Answered)
                    } else {
                        let (status, cause) = status.split_once('/').unwrap_or((&status, "0"));
                        machine
                            .vars
                            .insert("DIALSTATUS".to_string(), status.to_string());
                        machine
                            .vars
                            .insert("HANGUPCAUSE".to_string(), cause.to_string());
                        None
                    }
                }
                other => panic!("applicazione inattesa {other}"),
            };
            if let Some(end) = end {
                return Outcome {
                    dials,
                    events,
                    end,
                    groups: machine.groups,
                };
            }
        }
        panic!("ciclo nel dialplan");
    }

    fn call(number: &str, endpoint: &str) -> Call {
        Call {
            number: number.to_string(),
            endpoint: Some(endpoint.to_string()),
            vars: HashMap::from([("CALLERID(num)".to_string(), "100".to_string())]),
            ..Call::default()
        }
    }

    fn group(trunks: &[&str], strategy: TrunkStrategy) -> TrunkGroup {
        TrunkGroup {
            trunks: trunks.iter().map(|t| t.to_string()).collect(),
            strategy,
        }
    }

    fn rule(conditions: OutboundConditions, trunks: &[&str]) -> OutboundRule {
        OutboundRule {
            conditions,
            group: group(trunks, TrunkStrategy::Ordered),
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    async fn tenant(mongo: &common::TestMongo, slug: &str, trunks: &[&str]) -> mongodb::Database {
        make_active_tenant(&mongo.ctx, slug, slug).await;
        let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
        for (index, name) in trunks.iter().enumerate() {
            create_trunk(
                &db,
                name,
                name,
                &format!("sip{index}.{slug}.test"),
                5060,
                "u",
                "p",
            )
            .await
            .unwrap();
        }
        db
    }

    async fn route(
        db: &mongodb::Database,
        name: &str,
        priority: u32,
        pattern: &str,
        fallback: &TrunkGroup,
    ) {
        create_outbound_route(db, name, priority, pattern, 0, "", fallback, None)
            .await
            .unwrap();
    }

    const PHASE1: &str = "exten => _0X.,1,UserEvent(YggStep,kind: outbound_route,route: nazionali,trunk: prov)\n\
         same => n,Set(CALLERID(num)=${IF($[\"${YGG_OUT_CID}\"!=\"\"]?${YGG_OUT_CID}:${FILTER(0123456789+,${CALLERID(num)})})})\n\
         same => n,Dial(PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-prov)\n\
         same => n,Hangup()\n";

    /// Una rotta della Fase 1 (documento con `trunk`, migrato a un gruppo
    /// «altrimenti» di un solo trunk) dà lo stesso testo di prima; così
    /// anche una rotta con le regole tutte saltate.
    #[tokio::test]
    async fn phase1_route_keeps_the_phase1_text() {
        use mongodb::bson::doc;
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["prov", "altro"]).await;
        db.collection::<mongodb::bson::Document>("outbound_routes")
            .insert_one(doc! {
                "_id": "nazionali", "priority": 10, "pattern": "_0X.", "strip": 0,
                "prepend": "", "trunk": "prov", "created_at": mongodb::bson::DateTime::now(),
            })
            .await
            .unwrap();

        let (_, dialplan) = generate(&mongo).await;
        assert_eq!(
            context(&dialplan, "tenant-acme-out_10"),
            format!("{PHASE1}\n")
        );
        assert!(!dialplan.contains("trunk_try"), "{dialplan}");
        assert!(!dialplan.contains("GROUP"), "{dialplan}");

        // Regola con un orario cancellato: saltata, testo invariato.
        create_schedule(&db, "Ufficio", None, &[ScheduleRule::default()])
            .await
            .unwrap();
        let conditions = OutboundConditions {
            schedule: Some("Ufficio".to_string()),
            ..OutboundConditions::default()
        };
        assert!(
            set_outbound_rules(&db, "nazionali", &[rule(conditions, &["altro"])])
                .await
                .unwrap()
        );
        db.collection::<mongodb::bson::Document>("schedules")
            .delete_one(doc! { "_id": "Ufficio" })
            .await
            .unwrap();
        let (_, dialplan, logs) = generate_logged(&mongo).await;
        assert_eq!(
            context(&dialplan, "tenant-acme-out_10"),
            format!("{PHASE1}\n")
        );
        assert!(logs.contains("WARN") && logs.contains("Ufficio"), "{logs}");
    }

    /// Le regole si valutano in ordine (orario, chi chiama per classe o
    /// interno, prefisso), le condizioni di una regola in AND; poi
    /// «altrimenti».
    #[tokio::test]
    async fn rules_are_evaluated_in_order_then_otherwise() {
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["a", "b", "c", "d", "e"]).await;
        for number in ["100", "101", "102"] {
            create_extension(&db, number, "Interno", "acme")
                .await
                .unwrap();
        }
        route(
            &db,
            "nazionali",
            10,
            "_0X.",
            &group(&["e"], TrunkStrategy::Ordered),
        )
        .await;
        create_class_of_service(&db, "base", None, &["nazionali".to_string()])
            .await
            .unwrap();
        set_options(&db, "100", Some("base"), 1, None, false).await;
        let together = mobile("0333123456", MobileMode::Together);
        set_options(&db, "101", None, 1, together, false).await;
        create_schedule(&db, "Ufficio", None, &[ScheduleRule::default()])
            .await
            .unwrap();
        let rules = [
            rule(
                OutboundConditions {
                    schedule: Some("Ufficio".to_string()),
                    prefixes: strings(&["02"]),
                    ..OutboundConditions::default()
                },
                &["a"],
            ),
            rule(
                OutboundConditions {
                    classes: strings(&["base"]),
                    ..OutboundConditions::default()
                },
                &["b"],
            ),
            rule(
                OutboundConditions {
                    extensions: strings(&["101"]),
                    ..OutboundConditions::default()
                },
                &["c"],
            ),
            rule(
                OutboundConditions {
                    prefixes: strings(&["06", "07"]),
                    ..OutboundConditions::default()
                },
                &["d"],
            ),
        ];
        assert!(set_outbound_rules(&db, "nazionali", &rules).await.unwrap());

        let (_, dialplan) = generate(&mongo).await;
        let body = context(&dialplan, "tenant-acme-out_10");
        // Rami nell'ordine delle regole.
        let positions: Vec<usize> = [
            "Gosub(tenant-acme-sch_Ufficio,s,1)",
            "\"acme-100\"",
            "\"acme-101\"",
            "=\"x06\"",
            "@acme-e)",
        ]
        .iter()
        .map(|needle| {
            body.find(needle)
                .unwrap_or_else(|| panic!("{needle}\n{body}"))
        })
        .collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]), "{body}");
        assert!(
            body.starts_with(
                "exten => _0X.,1,UserEvent(YggStep,kind: outbound_route,route: nazionali,trunk: )\n"
            ),
            "{body}"
        );

        let contexts = parse_dialplan(&dialplan);
        let ctx = "tenant-acme-out_10";
        let office = |open: bool| HashMap::from([("tenant-acme-sch_Ufficio".to_string(), open)]);
        let dial = |call: Call| run(&contexts, ctx, "_0X.", &call).endpoints().join(",");
        // Orario e prefisso: tutte e due servono.
        let mut open = call("0212345", "acme-102");
        open.schedules = office(true);
        assert_eq!(dial(open), "acme-a");
        let mut closed = call("0212345", "acme-102");
        closed.schedules = office(false);
        assert_eq!(dial(closed), "acme-e");
        let mut other = call("0312345", "acme-102");
        other.schedules = office(true);
        assert_eq!(dial(other), "acme-e");
        // Classe del chiamante (100 è in `base`), poi l'interno 101.
        assert_eq!(dial(call("0312345", "acme-100")), "acme-b");
        assert_eq!(dial(call("0312345", "acme-101")), "acme-c");
        // Dal cellulare (canale `Local`) chiama l'interno di `YGG_CALLER`.
        let mut mobile = call("0312345", "x");
        mobile.endpoint = None;
        mobile
            .vars
            .insert("YGG_CALLER".to_string(), "101".to_string());
        assert_eq!(dial(mobile), "acme-c");
        // Prefissi del numero composto (uno qualunque).
        assert_eq!(dial(call("0612345", "acme-102")), "acme-d");
        assert_eq!(dial(call("0712345", "acme-102")), "acme-d");
        assert_eq!(dial(call("0812345", "acme-102")), "acme-e");
        // Un `+` in testa non conta, come per il costo (`trunk_cost`).
        assert_eq!(dial(call("+0612345", "acme-102")), "acme-d");
        assert_eq!(dial(call("+0812345", "acme-102")), "acme-e");
        assert_eq!(dial(call("+6012345", "acme-102")), "acme-e");
        // Il numero composto è un dato del chiamante: arriva filtrato.
        assert_eq!(dial(call("0\"|1", "acme-102")), "acme-e");
        assert!(!body.contains("\"${EXTEN"), "{body}");
        // `YGG_CALLER` lo impostano il cellulare e la postazione occupata.
        assert!(dialplan.contains("Set(YGG_CALLER=101)"), "{dialplan}");
    }

    /// Gruppo in ordine: il trunk successivo solo se il primo non ha
    /// portato la chiamata (non disponibile, congestione), mai dopo
    /// occupato, nessuna risposta o annullata. Ogni tentativo lascia un
    /// marcatore con l'esito.
    #[tokio::test]
    async fn ordered_group_fails_over_only_when_the_trunk_cannot_carry_the_call() {
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["a", "b"]).await;
        route(
            &db,
            "nazionali",
            10,
            "_0X.",
            &group(&["a", "b"], TrunkStrategy::Ordered),
        )
        .await;

        let (_, dialplan) = generate(&mongo).await;
        let body = context(&dialplan, "tenant-acme-out_10");
        assert!(
            body.contains(
                "same => n,Dial(PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-a)\n\
                 same => n,UserEvent(YggStep,kind: trunk_try,trunk: a,status: ${DIALSTATUS},cause: ${HANGUPCAUSE})\n\
                 same => n,GotoIf($[\"${DIALSTATUS}\"!=\"CHANUNAVAIL\" & \"${DIALSTATUS}\"!=\"CONGESTION\"]?done)\n\
                 same => n,GotoIf($[\"${DIALSTATUS}\"=\"CHANUNAVAIL\" & (\"${HANGUPCAUSE}\"=\"1\" | \"${HANGUPCAUSE}\"=\"3\" | \"${HANGUPCAUSE}\"=\"28\")]?done)\n\
                 same => n,Dial(PJSIP/${FILTER(0123456789*#+,${EXTEN:0})}@acme-b)\n"
            ),
            "{body}"
        );
        let contexts = parse_dialplan(&dialplan);
        for (status, expected) in [
            ("CHANUNAVAIL", "acme-a,acme-b"),
            ("CHANUNAVAIL/18", "acme-a,acme-b"),
            ("CHANUNAVAIL/38", "acme-a,acme-b"),
            ("CONGESTION/34", "acme-a,acme-b"),
            ("CONGESTION/28", "acme-a,acme-b"),
            // Numero rifiutato dal trunk (inesistente, nessuna rotta, formato
            // non valido): un altro trunk non lo porterebbe.
            ("CHANUNAVAIL/1", "acme-a"),
            ("CHANUNAVAIL/3", "acme-a"),
            ("CHANUNAVAIL/28", "acme-a"),
            ("BUSY/17", "acme-a"),
            ("NOANSWER", "acme-a"),
            ("CANCEL", "acme-a"),
        ] {
            let mut first = call("0612345", "acme-100");
            first
                .outcomes
                .insert("acme-a".to_string(), status.to_string());
            first
                .outcomes
                .insert("acme-b".to_string(), "CHANUNAVAIL".to_string());
            let outcome = run(&contexts, "tenant-acme-out_10", "_0X.", &first);
            assert_eq!(outcome.endpoints().join(","), expected, "{status}");
            assert_eq!(outcome.end, End::Hangup, "{status}");
            let (dialstatus, cause) = status.split_once('/').unwrap_or((status, "0"));
            assert_eq!(
                outcome.events[1],
                format!("YggStep,kind: trunk_try,trunk: a,status: {dialstatus},cause: {cause}")
            );
            assert_eq!(outcome.dials[0].1, "0612345");
        }
    }

    async fn tariff(db: &mongodb::Database, trunk: &str, lines: &[(&str, u32, u32)]) {
        let lines: Vec<TariffLine> = lines
            .iter()
            .map(|(prefix, per_minute, setup)| TariffLine {
                prefix: prefix.to_string(),
                per_minute: *per_minute,
                setup: *setup,
            })
            .collect();
        assert!(set_trunk_tariff(db, trunk, &lines).await.unwrap());
    }

    /// Gruppo per costo (Review Focus 4): l'ordine per ogni prefisso
    /// rilevante è quello di `order_by_cost` sul numero come esce verso il
    /// trunk; prefissi annidati, costi pari o assenti, numeri senza prefisso.
    #[tokio::test]
    async fn cost_group_orders_trunks_by_the_tariff_of_the_number() {
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["A", "B", "C"]).await;
        tariff(&db, "A", &[("39", 10, 0), ("393", 50, 0)]).await;
        tariff(&db, "B", &[("39", 20, 0)]).await;
        route(
            &db,
            "tutte",
            10,
            "_X.",
            &group(&["A", "B"], TrunkStrategy::Cost),
        )
        .await;

        let (_, dialplan) = generate(&mongo).await;
        let contexts = parse_dialplan(&dialplan);
        let order = |contexts: &HashMap<String, HashMap<String, Steps>>,
                     ctx: &str,
                     exten: &str,
                     number: &str| {
            let mut c = call(number, "acme-100");
            for t in ["acme-A", "acme-B", "acme-C"] {
                c.outcomes.insert(t.to_string(), "CHANUNAVAIL".to_string());
            }
            run(contexts, ctx, exten, &c).endpoints().join(",")
        };
        assert_eq!(
            order(&contexts, "tenant-acme-out_10", "_X.", "39331234567"),
            "acme-B,acme-A"
        );
        assert_eq!(
            order(&contexts, "tenant-acme-out_10", "_X.", "3921234567"),
            "acme-A,acme-B"
        );
        assert_eq!(
            order(&contexts, "tenant-acme-out_10", "_X.", "441234567"),
            "acme-A,acme-B"
        );

        // Prefissi annidati 39, 393, 3933, costi pari (ordine dell'elenco),
        // un trunk senza listino (costo 0), strip e prepend.
        tariff(
            &db,
            "A",
            &[("39", 10, 0), ("393", 50, 0), ("3933", 5, 9), ("44", 7, 1)],
        )
        .await;
        tariff(
            &db,
            "B",
            &[("39", 20, 0), ("3933", 5, 3), ("44", 7, 1), ("1", 3, 0)],
        )
        .await;
        let lists: [&[&str]; 3] = [&["A", "B"], &["B", "A"], &["A", "B", "C"]];
        for (index, list) in lists.iter().enumerate() {
            create_outbound_route(
                &db,
                &format!("costo{index}"),
                20 + index as u32,
                "_00X.",
                2,
                "+",
                &group(list, TrunkStrategy::Cost),
                None,
            )
            .await
            .unwrap();
        }
        // Le rotte con lo stesso pattern si sovrappongono: ognuna è provata
        // nel suo context.
        let (_, dialplan) = generate(&mongo).await;
        let contexts = parse_dialplan(&dialplan);
        let trunks = list_trunks(&db).await.unwrap();
        let numbers = [
            "0039331234",
            "003933",
            "0039391234",
            "0039321234",
            "00391",
            "0044123",
            "004",
            "00123",
            "00",
            "001",
            "0099",
            "0039",
            "00393",
        ];
        for (index, list) in lists.iter().enumerate() {
            let ctx = format!("tenant-acme-out_{}", 20 + index);
            for number in numbers {
                let out = format!("+{}", &number[2..]);
                let expected: Vec<String> =
                    order_by_cost(&group(list, TrunkStrategy::Cost), &trunks, &out)
                        .iter()
                        .map(|t| format!("acme-{t}"))
                        .collect();
                assert_eq!(
                    order(&contexts, &ctx, "_00X.", number),
                    expected.join(","),
                    "{ctx} {number}"
                );
            }
        }
        // Un caso scritto a mano: 3933 → B (5+3) prima di A (5+9).
        assert_eq!(
            order(&contexts, "tenant-acme-out_20", "_00X.", "00393312"),
            "acme-B,acme-A"
        );
        assert_eq!(
            order(&contexts, "tenant-acme-out_21", "_00X.", "0044123"),
            "acme-B,acme-A"
        );
        assert_eq!(
            order(&contexts, "tenant-acme-out_22", "_00X.", "0039212"),
            "acme-C,acme-A,acme-B"
        );
    }

    /// Prefissi con lo zero in testa: `$[…]` di Asterisk confronta come
    /// numeri due stringhe di cifre (anche con un `+`), quindi «+6» e «06»
    /// sarebbero uguali. Il confronto dei prefissi è sempre fra stringhe,
    /// nel gruppo per costo come nelle condizioni delle regole.
    #[tokio::test]
    async fn prefixes_with_a_leading_zero_are_compared_as_strings() {
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["A", "B"]).await;
        tariff(&db, "A", &[("06", 50, 0)]).await;
        tariff(&db, "B", &[("06", 10, 0)]).await;
        route(
            &db,
            "tutte",
            10,
            "_X.",
            &group(&["A", "B"], TrunkStrategy::Cost),
        )
        .await;

        let (_, dialplan) = generate(&mongo).await;
        let contexts = parse_dialplan(&dialplan);
        let order = |number: &str| {
            let mut c = call(number, "acme-100");
            for t in ["acme-A", "acme-B"] {
                c.outcomes.insert(t.to_string(), "CHANUNAVAIL".to_string());
            }
            run(&contexts, "tenant-acme-out_10", "_X.", &c)
                .endpoints()
                .join(",")
        };
        assert_eq!(order("0612345"), "acme-B,acme-A");
        assert_eq!(order("+0612345"), "acme-B,acme-A");
        // Nessuna riga del listino corrisponde: costo 0, ordine dell'elenco.
        assert_eq!(order("+6012345"), "acme-A,acme-B");
        assert_eq!(order("6"), "acme-A,acme-B");
    }

    /// Limite di canali in uscita: oltre il limite (entrata + uscita) il
    /// trunk è saltato con un marcatore e si passa al successivo; il canale
    /// entra nel gruppo del trunk solo mentre lo prova.
    #[tokio::test]
    async fn channel_limit_skips_to_the_next_trunk() {
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["a", "b"]).await;
        assert!(set_trunk_limit(&db, "a", Some(2)).await.unwrap());
        route(
            &db,
            "nazionali",
            10,
            "_0X.",
            &group(&["a", "b"], TrunkStrategy::Ordered),
        )
        .await;
        route(
            &db,
            "solo",
            20,
            "_1X.",
            &group(&["a"], TrunkStrategy::Ordered),
        )
        .await;

        let (_, dialplan) = generate(&mongo).await;
        let body = context(&dialplan, "tenant-acme-out_10");
        assert!(
            body.contains("GotoIf($[${GROUP_COUNT(acme_a@ygg_trunk)} < 2]?"),
            "{body}"
        );
        assert!(
            body.contains("@acme-a,,b(ygg-trunk-group^s^1(acme_a)))\n"),
            "{body}"
        );
        assert!(!body.contains("Set(GROUP"), "{body}");
        assert_eq!(
            context(&dialplan, "ygg-trunk-group"),
            "exten => s,1,Set(GROUP(ygg_trunk)=${ARG1})\nsame => n,Return()\n\n"
        );
        assert!(
            !body.contains("acme_b"),
            "il trunk senza limite non conta: {body}"
        );
        let contexts = parse_dialplan(&dialplan);
        let attempt = |inbound: i64, outbound: i64, status: &str, ctx: &str, exten: &str| {
            let mut c = call("0612345", "acme-100");
            c.number = if exten == "_1X." {
                "1612345".to_string()
            } else {
                c.number
            };
            c.counts
                .insert("acme_a@ygg_trunk".to_string(), inbound + outbound);
            c.outcomes.insert("acme-a".to_string(), status.to_string());
            c.outcomes.insert("acme-b".to_string(), "BUSY".to_string());
            run(&contexts, ctx, exten, &c)
        };
        let ctx = "tenant-acme-out_10";
        // Pieno (1 in entrata + 1 in uscita): solo b.
        let full = attempt(1, 1, "ANSWER", ctx, "_0X.");
        assert_eq!(full.endpoints(), ["acme-b"]);
        assert!(
            full.events
                .contains(&"YggStep,kind: trunk_try,trunk: a,status: FULL".to_string()),
            "{:?}",
            full.events
        );
        assert!(full.groups.is_empty(), "{:?}", full.groups);
        let full = attempt(2, 0, "ANSWER", ctx, "_0X.");
        assert_eq!(full.endpoints(), ["acme-b"]);
        // Sotto il limite: a, con il canale del trunk nel gruppo di a; chi
        // chiama non entra in nessun gruppo.
        let free = attempt(1, 0, "ANSWER", ctx, "_0X.");
        assert_eq!(free.endpoints(), ["acme-a"]);
        assert_eq!(free.dials[0].3.as_deref(), Some("acme_a"));
        assert!(free.groups.is_empty(), "{:?}", free.groups);
        // a non disponibile: b, il cui canale non conta (b senza limite).
        let failover = attempt(0, 0, "CHANUNAVAIL", ctx, "_0X.");
        assert_eq!(failover.endpoints(), ["acme-a", "acme-b"]);
        assert_eq!(failover.dials[1].3, None);
        assert!(failover.groups.is_empty(), "{:?}", failover.groups);
        // L'unico trunk pieno: congestione.
        let only = attempt(2, 0, "ANSWER", "tenant-acme-out_20", "_1X.");
        assert!(only.dials.is_empty());
        assert_eq!(only.end, End::Congestion);
        // Il trunk con limite ha il suo marcatore anche da solo.
        assert!(context(&dialplan, "tenant-acme-out_20").contains("trunk_try"));
    }

    /// Limite di canali in entrata: oltre il limite la chiamata è rifiutata
    /// come occupato, con il marcatore `trunk_full`; sotto, il canale entra
    /// nel gruppo del trunk e la rotta prosegue come prima.
    #[tokio::test]
    async fn inbound_call_over_the_limit_is_refused_as_busy() {
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["prov", "free"]).await;
        create_extension(&db, "100", "Uno", "acme").await.unwrap();
        create_inbound_route(
            &db,
            "ufficio",
            "prov",
            "111",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
        create_inbound_route(
            &db,
            "libero",
            "free",
            "222",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
        assert!(set_trunk_limit(&db, "prov", Some(3)).await.unwrap());

        let (_, dialplan) = generate(&mongo).await;
        let contexts = parse_dialplan(&dialplan);
        let inbound = |inbound: i64, outbound: i64| {
            let mut c = call("111", "acme-prov");
            c.counts
                .insert("acme_prov@ygg_trunk".to_string(), inbound + outbound);
            run(&contexts, "from-trunk-acme-prov", "111", &c)
        };
        let busy = inbound(2, 1);
        assert_eq!(busy.end, End::Busy);
        assert!(busy.dials.is_empty());
        assert_eq!(
            busy.events,
            ["YggStep,kind: trunk_full,trunk: prov,did: 111"]
        );
        let ok = inbound(1, 1);
        assert_eq!(ok.endpoints(), ["acme-100"]);
        assert_eq!(
            ok.groups.get("ygg_trunk").map(String::as_str),
            Some("acme_prov")
        );
        assert!(ok.events[0].starts_with("YggStep,kind: inbound_route,route: ufficio"));
        // Senza limite il trunk resta come prima.
        let free = context(&dialplan, "from-trunk-acme-free");
        assert!(
            free.starts_with("exten => 222,1,UserEvent(YggStep,kind: inbound_route,route: libero,trunk: free,did: ${FILTER(0-9+,${EXTEN})})\nsame => n,Dial(PJSIP/acme-100)\n"),
            "{free}"
        );
        assert!(!free.contains("GROUP"), "{free}");
    }

    /// Review Focus 3: un trunk cancellato o un trunk per IP non approvato
    /// è tolto dal gruppo con un `warn`; una regola rimasta senza trunk è
    /// saltata; un «altrimenti» rimasto vuoto termina in congestione con un
    /// `warn`, anche se una regola ha ancora trunk (la rotta resta).
    #[tokio::test]
    async fn missing_trunks_are_removed_and_an_empty_otherwise_is_congestion() {
        use mongodb::bson::doc;
        let mongo = common::start().await;
        let db = tenant(&mongo, "acme", &["a", "gone", "gone2"]).await;
        create_trunk_with_options(
            &db,
            "pending",
            "In attesa",
            "203.0.113.9",
            5060,
            "",
            "",
            &ip_trunk(None),
        )
        .await
        .unwrap();
        create_extension(&db, "100", "Uno", "acme").await.unwrap();
        route(
            &db,
            "nazionali",
            10,
            "_0X.",
            &group(&["gone"], TrunkStrategy::Ordered),
        )
        .await;
        let only = |prefix: &str| OutboundConditions {
            prefixes: strings(&[prefix]),
            ..OutboundConditions::default()
        };
        let rules = [
            rule(only("02"), &["gone2"]),
            rule(only("03"), &["pending", "gone", "a"]),
        ];
        assert!(set_outbound_rules(&db, "nazionali", &rules).await.unwrap());
        for name in ["gone", "gone2"] {
            db.collection::<mongodb::bson::Document>("trunks")
                .delete_one(doc! { "_id": name })
                .await
                .unwrap();
        }

        let (_, dialplan, logs) = generate_logged(&mongo).await;
        assert!(
            context(&dialplan, "tenant-acme").contains("include => tenant-acme-out_10\n"),
            "{dialplan}"
        );
        let body = context(&dialplan, "tenant-acme-out_10");
        assert!(
            !body.contains("gone") && !body.contains("pending"),
            "{body}"
        );
        assert!(
            !body.contains("\"02\""),
            "regola senza trunk saltata: {body}"
        );
        let contexts = parse_dialplan(&dialplan);
        let run_number = |number: &str| {
            run(
                &contexts,
                "tenant-acme-out_10",
                "_0X.",
                &call(number, "acme-100"),
            )
        };
        assert_eq!(run_number("0312345").endpoints(), ["acme-a"]);
        let empty = run_number("0212345");
        assert!(empty.dials.is_empty());
        assert_eq!(empty.end, End::Congestion);
        for needle in ["gone2", "pending", "«altrimenti»", "congestione"] {
            assert!(logs.contains(needle), "{needle}: {logs}");
        }
        assert!(logs.contains("WARN"), "{logs}");
    }

    /// I nomi di `GROUP` sono `{slug}_{trunk}`: lo slug non ha `_`, quindi
    /// due tenant non si contano mai a vicenda. Asterisk li tronca a 79
    /// caratteri e non distingue le maiuscole: oltre, o con maiuscole, il
    /// nome porta un hash del nome intero.
    #[tokio::test]
    async fn channel_groups_never_leak_between_tenants() {
        let mongo = common::start().await;
        let long = "t".repeat(63);
        let long_a = format!("{long}a");
        let long_b = format!("{long}b");
        let slug = "s".repeat(32);
        for (tenant_slug, names) in [
            ("acme", vec!["x_y", "Prov", "prov"]),
            ("acme-x", vec!["y"]),
            (slug.as_str(), vec![long_a.as_str(), long_b.as_str()]),
        ] {
            let db = tenant(&mongo, tenant_slug, &names).await;
            for name in &names {
                assert!(set_trunk_limit(&db, name, Some(1)).await.unwrap());
            }
            route(
                &db,
                "tutte",
                10,
                "_0X.",
                &group(&names, TrunkStrategy::Ordered),
            )
            .await;
        }

        let (_, dialplan) = generate(&mongo).await;
        let mut seen: Vec<String> = Vec::new();
        for (tenant_slug, count) in [("acme", 3), ("acme-x", 1), (slug.as_str(), 2)] {
            let body = context(&dialplan, &format!("tenant-{tenant_slug}-out_10"));
            let groups: Vec<String> = body
                .lines()
                .filter_map(|line| line.split(",,b(ygg-trunk-group^s^1(").nth(1))
                .filter_map(|rest| rest.strip_suffix(")))"))
                .map(str::to_string)
                .collect();
            assert_eq!(groups.len(), count, "{body}");
            for name in groups {
                assert!(name.len() <= 79, "{name}");
                assert!(name.starts_with(&format!("{tenant_slug}_")), "{name}");
                assert!(
                    !seen.iter().any(|other| other.eq_ignore_ascii_case(&name)),
                    "{name} doppio"
                );
                seen.push(name);
            }
        }
        assert!(seen.contains(&"acme_x_y".to_string()), "{seen:?}");
        assert!(seen.contains(&"acme-x_y".to_string()), "{seen:?}");
        assert!(seen.contains(&"acme_prov".to_string()), "{seen:?}");
        assert!(
            seen.iter().any(|name| name.starts_with("acme_Prov-")),
            "{seen:?}"
        );

        // In entrata lo stesso nome dell'uscita.
        let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
        create_extension(&db, "100", "Uno", "acme").await.unwrap();
        create_inbound_route(
            &db,
            "ufficio",
            "Prov",
            "111",
            &to(DestinationKind::Extension, "100"),
        )
        .await
        .unwrap();
        let (_, dialplan) = generate(&mongo).await;
        let outbound = context(&dialplan, "tenant-acme-out_10");
        let name = outbound
            .lines()
            .find_map(|line| line.split("^s^1(acme_Prov-").nth(1))
            .and_then(|rest| rest.strip_suffix(")))"))
            .unwrap();
        assert!(
            outbound.contains(&format!("GROUP_COUNT(acme_Prov-{name}@ygg_trunk)")),
            "{outbound}"
        );
        let inbound = context(&dialplan, "from-trunk-acme-Prov");
        assert!(
            inbound.contains(&format!("Set(GROUP(ygg_trunk)=acme_Prov-{name})\n")),
            "{inbound}"
        );
        assert!(
            inbound.contains(&format!("GROUP_COUNT(acme_Prov-{name}@ygg_trunk)")),
            "{inbound}"
        );
    }
}
