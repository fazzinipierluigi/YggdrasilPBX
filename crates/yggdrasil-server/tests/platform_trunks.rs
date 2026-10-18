//! Approvazione dei trunk `ip` da parte della piattaforma
//! (`yggdrasil_server::services::platform_trunks`): un tenant li crea in
//! attesa, solo gli approvati entrano nella configurazione di Asterisk;
//! l'approvazione controlla l'unicità dell'host sulla piattaforma; il
//! messaggio verso il tenant non nomina altri tenant.

mod common;

use axum::http::StatusCode;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::platform_trunks::{
    PlatformIpTrunk, approve, list_ip_trunks, reject, revoke,
};
use yggdrasil_server::services::trunks::{
    NewTrunk, TrunkChanges, create_trunk, get_trunk, update_trunk,
};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::trunk::{
    TrunkApproval, TrunkAuthMode, TrunkOptions, create_trunk_with_options,
};

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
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
        asterisk_config_dir: config_dir.to_path_buf(),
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

/// All'approvazione l'host deve essere libero sulla piattaforma: un altro
/// trunk (qui scritto direttamente nel database di un altro tenant, come
/// farebbero due creazioni concorrenti) sullo stesso host dà 409 e il
/// trunk resta in attesa. Né questo messaggio né quello della creazione
/// verso il tenant nominano l'altro tenant o il suo trunk.
#[tokio::test]
async fn approval_conflict_and_message_without_other_tenants() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let beta = tenant(&state, "beta").await;

    create_trunk(&state, &acme, ip_trunk("gw", "2001:db8::1"))
        .await
        .unwrap();
    create_trunk_with_options(
        &beta.db,
        "segreto_beta",
        "B",
        "2001:db8:0::1",
        5060,
        "",
        "",
        &TrunkOptions {
            auth_mode: TrunkAuthMode::Ip,
            caller_id: None,
        },
    )
    .await
    .unwrap();

    let error = approve(&state, "acme", "gw").await.unwrap_err();
    assert!(
        matches!(error, ServiceError::HostUnavailable { .. }),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(
        get_trunk(&state, &acme, "gw").await.unwrap().approval,
        Some(TrunkApproval::Pending)
    );

    // Verso il tenant (creazione e modifica): nessun nome dell'altro tenant.
    let messages = [
        create_trunk(&state, &acme, ip_trunk("gw2", "2001:db8::1"))
            .await
            .unwrap_err(),
        update_trunk(&state, &acme, "gw", changes("2001:db8::1", 5070))
            .await
            .unwrap_err(),
    ];
    for error in messages {
        let ServiceError::HostUnavailable { message } = &error else {
            panic!("{error:?}");
        };
        assert!(
            !message.contains("beta") && !message.contains("segreto_beta"),
            "{message}"
        );
    }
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
