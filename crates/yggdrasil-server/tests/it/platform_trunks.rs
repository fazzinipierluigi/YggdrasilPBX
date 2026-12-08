//! Approvazione dei trunk `ip` da parte della piattaforma
//! (`yggdrasil_server::services::platform_trunks`): un tenant li crea in
//! attesa, solo gli approvati entrano nella configurazione di Asterisk;
//! l'approvazione controlla l'unicità dell'host sulla piattaforma; il
//! messaggio verso il tenant non nomina altri tenant.

use crate::common;

use axum::http::StatusCode;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::platform_trunks::{
    PlatformIpTrunk, approve, list_ip_trunks, reject, revoke,
};
use yggdrasil_server::services::trunks::{
    NewTrunk, TrunkChanges, create_trunk, delete_trunk, get_trunk, request_approval, update_trunk,
};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::trunk::{HostHolder, TrunkApproval, TrunkAuthMode};

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

/// Tenant attivo con le migrazioni di telefonia.
async fn tenant(state: &AppState, slug: &str) -> TenantContext {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    TenantContext { slug, db }
}

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

fn pjsip(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("pjsip.conf")).unwrap_or_default()
}

fn ip_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: host.to_string(),
        port: 5060,
        username: None,
        password: None,
        auth_mode: Some(TrunkAuthMode::Ip),
        caller_id: None,
    }
}

fn changes(host: &str, port: u16) -> TrunkChanges {
    TrunkChanges {
        display_name: "Provider".to_string(),
        host: host.to_string(),
        port,
        username: None,
        password: None,
        auth_mode: None,
        caller_id: None,
    }
}

fn find<'a>(list: &'a [PlatformIpTrunk], tenant: &str, name: &str) -> &'a PlatformIpTrunk {
    list.iter()
        .find(|trunk| trunk.tenant == tenant && trunk.name == name)
        .unwrap_or_else(|| panic!("{tenant}/{name} non in elenco: {list:?}"))
}

/// Creato in attesa e non generato; approvato, generato con la identify e
/// reload notificato; host cambiato dal tenant, di nuovo in attesa e fuori
/// dalla configurazione; revocato, rifiutato e fuori.
#[tokio::test]
async fn ip_trunk_lifecycle_pending_approved_pending_revoked() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;

    let info = create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    assert_eq!(info.approval, Some(TrunkApproval::Pending));
    assert_eq!(info.rejection_reason, None);
    assert!(
        !pjsip(tmp.path()).contains("acme-gw"),
        "{}",
        pjsip(tmp.path())
    );

    let list = list_ip_trunks(&state).await.unwrap();
    let listed = find(&list, "acme", "gw");
    assert_eq!(listed.host, "192.0.2.10");
    assert_eq!(listed.port, 5060);
    assert_eq!(listed.approval, TrunkApproval::Pending);
    assert_eq!(listed.reason, None);

    reload_notified(&state).await;
    approve(&state, "acme", "gw").await.unwrap();
    assert!(reload_notified(&state).await, "reload dopo l'approvazione");
    assert!(pjsip(tmp.path()).contains("match = 192.0.2.10\n"));
    assert_eq!(
        get_trunk(&state, &acme, "gw").await.unwrap().approval,
        Some(TrunkApproval::Approved)
    );

    // Il nome visualizzato non tocca l'approvazione; l'host sì.
    update_trunk(&state, &acme, "gw", changes("192.0.2.10", 5060))
        .await
        .unwrap();
    assert_eq!(
        get_trunk(&state, &acme, "gw").await.unwrap().approval,
        Some(TrunkApproval::Approved)
    );
    update_trunk(&state, &acme, "gw", changes("192.0.2.11", 5060))
        .await
        .unwrap();
    assert_eq!(
        get_trunk(&state, &acme, "gw").await.unwrap().approval,
        Some(TrunkApproval::Pending)
    );
    assert!(
        !pjsip(tmp.path()).contains("acme-gw"),
        "{}",
        pjsip(tmp.path())
    );

    approve(&state, "acme", "gw").await.unwrap();
    assert!(pjsip(tmp.path()).contains("match = 192.0.2.11\n"));
    reload_notified(&state).await;
    revoke(&state, "acme", "gw").await.unwrap();
    assert!(reload_notified(&state).await, "reload dopo la revoca");
    assert!(
        !pjsip(tmp.path()).contains("acme-gw"),
        "{}",
        pjsip(tmp.path())
    );
    let info = get_trunk(&state, &acme, "gw").await.unwrap();
    assert_eq!(info.approval, Some(TrunkApproval::Rejected));
    assert_eq!(info.rejection_reason, None);

    // Revoca solo di un trunk approvato.
    let error = revoke(&state, "acme", "gw").await.unwrap_err();
    assert!(matches!(error, ServiceError::Invalid { .. }), "{error:?}");
}

/// Rifiuto con motivo (vuoto equivale ad assente); il tenant lo legge nel
/// proprio trunk. Approvazione, rifiuto e revoca di trunk inesistenti, con
/// registrazione o di un tenant non valido: 404.
#[tokio::test]
async fn reject_with_reason_and_not_found_cases() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    create_trunk(
        &state,
        &acme,
        NewTrunk {
            username: Some("u".to_string()),
            password: Some("p".to_string()),
            auth_mode: None,
            ..ip_trunk("reg", "sip.provider.test")
        },
    )
    .await
    .unwrap();

    reject(
        &state,
        "acme",
        "gw",
        Some("Host non del provider".to_string()),
    )
    .await
    .unwrap();
    let info = get_trunk(&state, &acme, "gw").await.unwrap();
    assert_eq!(info.approval, Some(TrunkApproval::Rejected));
    assert_eq!(
        info.rejection_reason.as_deref(),
        Some("Host non del provider")
    );
    let list = list_ip_trunks(&state).await.unwrap();
    assert_eq!(
        find(&list, "acme", "gw").reason.as_deref(),
        Some("Host non del provider")
    );
    // Solo i trunk ip compaiono nell'elenco della piattaforma.
    assert!(list.iter().all(|trunk| trunk.name != "reg"), "{list:?}");

    reject(&state, "acme", "gw", Some(String::new()))
        .await
        .unwrap();
    assert_eq!(
        get_trunk(&state, &acme, "gw")
            .await
            .unwrap()
            .rejection_reason,
        None
    );
    let error = reject(&state, "acme", "gw", Some("x".repeat(501)))
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "reason",
                ..
            }
        ),
        "{error:?}"
    );

    for (tenant, name) in [
        ("acme", "assente"),
        ("acme", "reg"),
        ("beta", "gw"),
        ("Non Valido", "gw"),
    ] {
        let error = approve(&state, tenant, name).await.unwrap_err();
        assert_eq!(error, ServiceError::NotFound, "approve {tenant}/{name}");
        let error = reject(&state, tenant, name, None).await.unwrap_err();
        assert_eq!(error, ServiceError::NotFound, "reject {tenant}/{name}");
        let error = revoke(&state, tenant, name).await.unwrap_err();
        assert_eq!(error, ServiceError::NotFound, "revoke {tenant}/{name}");
    }
    assert_eq!(
        get_trunk(&state, &acme, "reg").await.unwrap().approval,
        None
    );
}

fn registration_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        username: Some("u".to_string()),
        password: Some("p".to_string()),
        auth_mode: None,
        ..ip_trunk(name, host)
    }
}

fn holder(tenant: &str, name: &str, auth_mode: TrunkAuthMode) -> HostHolder {
    HostHolder {
        tenant: tenant.to_string(),
        name: name.to_string(),
        auth_mode,
    }
}

/// Fix round 1, I1: un trunk `ip` in attesa o rifiutato di un tenant non
/// occupa l'host per gli altri. Prima di questo fix (task 2) un trunk `ip`
/// di `beta` sullo stesso host, in qualunque stato, rendeva 409 sia la
/// creazione di `acme` sia la sua approvazione.
#[tokio::test]
async fn pending_or_rejected_trunks_of_other_tenants_do_not_hold_the_host() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let beta = tenant(&state, "beta").await;
    create_trunk(&state, &beta, ip_trunk("rifiutato", "2001:db8::1"))
        .await
        .unwrap();
    reject(&state, "beta", "rifiutato", Some("no".to_string()))
        .await
        .unwrap();
    create_trunk(&state, &beta, ip_trunk("attesa", "192.0.2.10"))
        .await
        .unwrap();

    // Stesso IP in un'altra forma: è lo stesso host.
    create_trunk(&state, &acme, ip_trunk("gw", "2001:db8:0::1"))
        .await
        .unwrap();
    create_trunk(&state, &acme, ip_trunk("gw2", "192.0.2.10"))
        .await
        .unwrap();
    approve(&state, "acme", "gw").await.unwrap();
    approve(&state, "acme", "gw2").await.unwrap();
    for name in ["gw", "gw2"] {
        assert_eq!(
            get_trunk(&state, &acme, name).await.unwrap().approval,
            Some(TrunkApproval::Approved)
        );
        assert!(pjsip(tmp.path()).contains(&format!("[acme-{name}]")));
    }

    // Ora l'host è di acme: beta lo trova occupato all'approvazione, con il
    // trunk che lo occupa (solo verso la piattaforma).
    let error = approve(&state, "beta", "attesa").await.unwrap_err();
    assert_eq!(
        error,
        ServiceError::HostHeld {
            by: vec![holder("acme", "gw2", TrunkAuthMode::Ip)]
        }
    );
    assert_eq!(error.status(), StatusCode::CONFLICT);
    // Un trunk ip di un tenant non è controllato contro gli altri tenant in
    // creazione, nemmeno contro un trunk approvato: nasce in attesa e il
    // conflitto emerge all'approvazione.
    // (Un terzo tenant: in beta l'host è già del suo trunk rifiutato.)
    let gamma = tenant(&state, "gamma").await;
    create_trunk(&state, &gamma, ip_trunk("tardi", "2001:db8::1"))
        .await
        .unwrap();
    let error = approve(&state, "gamma", "tardi").await.unwrap_err();
    assert_eq!(
        error,
        ServiceError::HostHeld {
            by: vec![holder("acme", "gw", TrunkAuthMode::Ip)]
        }
    );
}

/// Un trunk con registrazione di `beta` creato mentre il trunk `ip` di
/// `acme` è in attesa è ammesso; l'approvazione di `acme` risponde 409 con
/// il trunk di `beta`, e il trunk resta in attesa.
#[tokio::test]
async fn registration_created_while_ip_is_pending_blocks_the_approval() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let beta = tenant(&state, "beta").await;
    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    create_trunk(&state, &beta, registration_trunk("reg", "192.0.2.10"))
        .await
        .unwrap();

    let error = approve(&state, "acme", "gw").await.unwrap_err();
    assert_eq!(
        error,
        ServiceError::HostHeld {
            by: vec![holder("beta", "reg", TrunkAuthMode::Registration)]
        }
    );
    assert_eq!(
        get_trunk(&state, &acme, "gw").await.unwrap().approval,
        Some(TrunkApproval::Pending)
    );
    assert!(!pjsip(tmp.path()).contains("[acme-gw]"));
}

/// Verso il tenant: un trunk con registrazione sull'host di un trunk `ip`
/// approvato di un altro tenant è 409 in creazione e in modifica, con un
/// messaggio che non nomina l'altro tenant né il suo trunk. Nello stesso
/// tenant il controllo resta su ogni trunk, anche in attesa.
#[tokio::test]
async fn tenant_conflicts_and_message_without_other_tenants() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let beta = tenant(&state, "beta").await;
    create_trunk(&state, &acme, ip_trunk("segreto_acme", "2001:db8::1"))
        .await
        .unwrap();
    approve(&state, "acme", "segreto_acme").await.unwrap();
    create_trunk(&state, &beta, registration_trunk("reg", "sip.beta.test"))
        .await
        .unwrap();

    let errors = [
        create_trunk(&state, &beta, registration_trunk("reg2", "2001:db8:0::1"))
            .await
            .unwrap_err(),
        update_trunk(
            &state,
            &beta,
            "reg",
            TrunkChanges {
                username: Some("u".to_string()),
                password: Some("p".to_string()),
                ..changes("2001:db8::1", 5060)
            },
        )
        .await
        .unwrap_err(),
    ];
    for error in errors {
        let ServiceError::HostUnavailable { message } = &error else {
            panic!("{error:?}");
        };
        assert_eq!(error.status(), StatusCode::CONFLICT);
        assert!(
            !message.contains("acme") && !message.contains("segreto_acme"),
            "{message}"
        );
    }

    // Nello stesso tenant: anche un trunk in attesa occupa l'host.
    create_trunk(&state, &beta, ip_trunk("attesa", "192.0.2.50"))
        .await
        .unwrap();
    let error = create_trunk(&state, &beta, ip_trunk("doppio", "192.0.2.50"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::HostUnavailable { .. }),
        "{error:?}"
    );
}

/// Il tenant chiede di nuovo l'approvazione di un trunk rifiutato: torna in
/// attesa senza motivo. Solo da rifiutato e solo per un trunk `ip`.
#[tokio::test]
async fn tenant_requests_approval_again_after_a_rejection() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    create_trunk(
        &state,
        &acme,
        registration_trunk("reg", "sip.provider.test"),
    )
    .await
    .unwrap();

    // In attesa: non è rifiutato.
    let error = request_approval(&state, &acme, "gw").await.unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "approval",
                ..
            }
        ),
        "{error:?}"
    );
    reject(&state, "acme", "gw", Some("no".to_string()))
        .await
        .unwrap();
    request_approval(&state, &acme, "gw").await.unwrap();
    let info = get_trunk(&state, &acme, "gw").await.unwrap();
    assert_eq!(info.approval, Some(TrunkApproval::Pending));
    assert_eq!(info.rejection_reason, None);

    let error = request_approval(&state, &acme, "reg").await.unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "approval",
                ..
            }
        ),
        "{error:?}"
    );
    let error = request_approval(&state, &acme, "assente")
        .await
        .unwrap_err();
    assert_eq!(error, ServiceError::NotFound);
}

/// `created_at` dell'elenco della piattaforma è in secondi Unix.
#[tokio::test]
async fn platform_list_created_at_is_in_unix_seconds() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    let list = list_ip_trunks(&state).await.unwrap();
    let created_at = find(&list, "acme", "gw").created_at;
    assert!(
        (before - 1..=before + 60).contains(&created_at),
        "{created_at} vs {before}"
    );
}

/// Lo stesso nome di trunk in due tenant: approvare quello di `acme` non
/// tocca quello di `beta`; l'elenco della piattaforma li distingue per
/// tenant.
#[tokio::test]
async fn approval_is_isolated_per_tenant() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let beta = tenant(&state, "beta").await;
    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    create_trunk(&state, &beta, ip_trunk("gw", "192.0.2.20"))
        .await
        .unwrap();

    approve(&state, "acme", "gw").await.unwrap();

    assert_eq!(
        get_trunk(&state, &acme, "gw").await.unwrap().approval,
        Some(TrunkApproval::Approved)
    );
    assert_eq!(
        get_trunk(&state, &beta, "gw").await.unwrap().approval,
        Some(TrunkApproval::Pending)
    );
    let list = list_ip_trunks(&state).await.unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!(find(&list, "acme", "gw").approval, TrunkApproval::Approved);
    assert_eq!(find(&list, "beta", "gw").approval, TrunkApproval::Pending);
    assert_eq!(find(&list, "beta", "gw").host, "192.0.2.20");
    let config = pjsip(tmp.path());
    assert!(config.contains("[acme-gw]"), "{config}");
    assert!(!config.contains("[beta-gw]"), "{config}");
}

/// Un trunk con nome DNS (solo quelli con registrazione: per IP serve un
/// indirizzo) si risolve subito alla creazione e alla modifica, fuori dal lock
/// della generazione: gli IP entrano nello stato osservato e nell'istantanea
/// senza aspettare il giro dei 10 minuti. Un nome che non si risolve resta
/// fra i non risolti.
#[tokio::test]
async fn a_dns_trunk_is_resolved_before_generation() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    assert!(state.security.runtime().trunk_ips.is_empty());

    create_trunk(&state, &acme, registration_trunk("gw", "localhost"))
        .await
        .unwrap();
    let runtime = state.security.runtime();
    assert!(
        runtime
            .trunk_ips
            .contains(&"127.0.0.1".parse::<std::net::IpAddr>().unwrap()),
        "{runtime:?}"
    );
    assert!(runtime.unresolved_trunks.is_empty());
    assert!(
        state
            .security
            .snapshot()
            .implicit_trusted_sip
            .iter()
            .any(|cidr| cidr.to_string() == "127.0.0.1/32")
    );

    // Modifica verso un nome che non si risolve.
    update_trunk(
        &state,
        &acme,
        "gw",
        TrunkChanges {
            username: Some("utente".to_string()),
            password: Some("segreto".to_string()),
            ..changes("non-esiste.invalid", 5060)
        },
    )
    .await
    .unwrap();
    assert_eq!(
        state.security.runtime().unresolved_trunks,
        ["non-esiste.invalid"]
    );
}

/// `true` se `ip` è fra gli IP dei trunk nello stato osservato e fra le zone
/// implicite fidate dell'istantanea.
fn trusted_as_trunk(state: &AppState, ip: &str) -> bool {
    let addr: std::net::IpAddr = ip.parse().unwrap();
    let in_runtime = state.security.runtime().trunk_ips.contains(&addr);
    let in_snapshot = state
        .security
        .snapshot()
        .implicit_trusted_sip
        .iter()
        .any(|cidr| cidr.to_string() == format!("{ip}/32"));
    assert_eq!(
        in_runtime, in_snapshot,
        "stato e istantanea discordi per {ip}"
    );
    in_runtime
}

/// Un trunk revocato o cancellato esce subito dalle zone implicite: il suo
/// host non resta fidato (escluso dai blocchi, ammesso con «solo fidate»)
/// fino al giro dei 10 minuti o al riavvio.
#[tokio::test]
async fn a_revoked_or_deleted_trunk_leaves_the_implicit_zones() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;

    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    approve(&state, "acme", "gw").await.unwrap();
    assert!(trusted_as_trunk(&state, "192.0.2.10"));
    revoke(&state, "acme", "gw").await.unwrap();
    assert!(!trusted_as_trunk(&state, "192.0.2.10"));

    create_trunk(&state, &acme, registration_trunk("reg", "192.0.2.30"))
        .await
        .unwrap();
    assert!(trusted_as_trunk(&state, "192.0.2.30"));
    delete_trunk(&state, &acme, "reg").await.unwrap();
    assert!(!trusted_as_trunk(&state, "192.0.2.30"));
}

/// Il rifiuto di un trunk approvato lo toglie dalle zone implicite come la
/// revoca; un host condiviso da due trunk con registrazione resta fidato
/// finché ne resta uno.
#[tokio::test]
async fn a_rejected_trunk_leaves_and_a_shared_host_stays_in_the_implicit_zones() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;

    create_trunk(&state, &acme, ip_trunk("gw", "192.0.2.50"))
        .await
        .unwrap();
    approve(&state, "acme", "gw").await.unwrap();
    assert!(trusted_as_trunk(&state, "192.0.2.50"));
    reject(&state, "acme", "gw", Some("provider cambiato".to_string()))
        .await
        .unwrap();
    assert!(!trusted_as_trunk(&state, "192.0.2.50"));

    for name in ["reg1", "reg2"] {
        create_trunk(&state, &acme, registration_trunk(name, "192.0.2.40"))
            .await
            .unwrap();
    }
    assert!(trusted_as_trunk(&state, "192.0.2.40"));
    delete_trunk(&state, &acme, "reg1").await.unwrap();
    assert!(trusted_as_trunk(&state, "192.0.2.40"));
    delete_trunk(&state, &acme, "reg2").await.unwrap();
    assert!(!trusted_as_trunk(&state, "192.0.2.40"));
}
