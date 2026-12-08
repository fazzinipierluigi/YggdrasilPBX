//! Strato di servizio condiviso fra API REST e server function della UI
//! (`yggdrasil_server::services`): esiti e codici per entità (valido,
//! invalido, duplicato, riferimento mancante, in uso con i nomi delle rotte,
//! host non disponibile), rigenerazione della password SIP e riordino delle
//! rotte in uscita. Le stesse regole passano dagli handler REST, provati in
//! `tests/{extensions,queues,trunks,call_routes}.rs`.

use crate::common;

use axum::http::StatusCode;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::extensions::{
    ExtensionChanges, NewExtension, create_extension, delete_extension, get_extension,
    list_extensions, regenerate_sip_password, update_extension,
};
use yggdrasil_server::services::queues::{
    NewQueue, QueueChanges, create_queue, delete_queue, list_queues, update_queue,
};
use yggdrasil_server::services::routes::{
    InboundRouteChanges, NewInboundRoute, NewOutboundRoute, OutboundRouteChanges,
    create_inbound_route, create_outbound_route, delete_outbound_route, list_outbound_routes,
    move_outbound_route, update_inbound_route, update_outbound_route,
};
use yggdrasil_server::services::trunks::{
    NewTrunk, TrunkChanges, create_trunk, delete_trunk, get_trunk, update_trunk,
};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::queue::QueueStrategy;
use yggdrasil_telephony::route::{Destination, DestinationKind, MoveDirection};
use yggdrasil_telephony::trunk::TrunkAuthMode;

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

/// Tenant attivo con le migrazioni di telefonia (indici unici).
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

/// Consuma un'eventuale notifica di reload rimasta in sospeso (il permesso
/// di `notify_one`), così la prossima `reload_notified` prova solo
/// l'operazione che segue.
async fn forget_reload(state: &AppState) {
    reload_notified(state).await;
}

/// Vero se il reload è stato notificato dopo l'ultima attesa.
async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

fn read(dir: &std::path::Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

fn new_extension(number: &str) -> NewExtension {
    NewExtension {
        number: number.to_string(),
        display_name: format!("Interno {number}"),
        outbound_caller_id: None,
    }
}

fn registration_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: host.to_string(),
        port: 5060,
        username: Some("utente".to_string()),
        password: Some("segreto".to_string()),
        auth_mode: None,
        caller_id: None,
    }
}

fn ip_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        username: None,
        password: None,
        auth_mode: Some(TrunkAuthMode::Ip),
        ..registration_trunk(name, host)
    }
}

fn outbound(name: &str, priority: u32, trunk: &str) -> NewOutboundRoute {
    NewOutboundRoute {
        name: name.to_string(),
        priority,
        pattern: "_0X.".to_string(),
        strip: 0,
        prepend: String::new(),
        trunk: trunk.to_string(),
        caller_id: None,
    }
}

fn to_extension(number: &str) -> Destination {
    Destination {
        kind: DestinationKind::Extension,
        number: number.to_string(),
        priority: None,
        greeting: None,
    }
}

fn inbound(name: &str, trunk: &str, did: &str, destination: Destination) -> NewInboundRoute {
    NewInboundRoute {
        name: name.to_string(),
        trunk: trunk.to_string(),
        did: did.to_string(),
        destination,
        external_class: None,
    }
}

fn names(by: &[&str]) -> Vec<String> {
    by.iter().map(|name| name.to_string()).collect()
}

#[test]
fn status_reproduces_the_rest_codes() {
    let cases = [
        (
            ServiceError::Invalid {
                field: "pattern",
                message: "x".to_string(),
            },
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            ServiceError::Malformed {
                field: "number",
                message: "x".to_string(),
            },
            StatusCode::BAD_REQUEST,
        ),
        (ServiceError::NotFound, StatusCode::NOT_FOUND),
        (
            ServiceError::ReferenceMissing {
                field: "trunk",
                message: "x".to_string(),
            },
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            ServiceError::Duplicate { field: "number" },
            StatusCode::CONFLICT,
        ),
        (
            ServiceError::InUse {
                by: names(&["entrata"]),
            },
            StatusCode::CONFLICT,
        ),
        (
            ServiceError::HostUnavailable {
                message: "x".to_string(),
            },
            StatusCode::CONFLICT,
        ),
        (ServiceError::HostHeld { by: vec![] }, StatusCode::CONFLICT),
        (ServiceError::Modified, StatusCode::CONFLICT),
        (ServiceError::Internal, StatusCode::INTERNAL_SERVER_ERROR),
    ];
    for (error, status) in cases {
        assert_eq!(error.status(), status, "{error:?}");
    }
}

#[tokio::test]
async fn extensions_service_outcomes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;

    // Valido: credenziali SIP nella risposta, configurazione rigenerata.
    forget_reload(&state).await;
    let created = create_extension(
        &state,
        &acme,
        NewExtension {
            outbound_caller_id: Some(String::new()),
            ..new_extension("100")
        },
    )
    .await
    .unwrap();
    assert_eq!(created.number, "100");
    assert_eq!(created.sip_username, "acme-100");
    assert!(!created.sip_password.is_empty());
    assert_eq!(
        created.outbound_caller_id, None,
        "vuoto equivale ad assente"
    );
    assert!(reload_notified(&state).await);
    assert!(read(tmp.path(), "pjsip.conf").contains("[acme-100]"));

    // Invalido: numero (400, come oggi) e CallerID (422).
    let error = create_extension(&state, &acme, new_extension("1-0"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Malformed {
                field: "number",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    let error = create_extension(
        &state,
        &acme,
        NewExtension {
            outbound_caller_id: Some("abc".to_string()),
            ..new_extension("101")
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "outbound_caller_id",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(get_extension(&state, &acme, "101").await.is_err());

    // Duplicato, anche con una coda dello stesso numero.
    let error = create_extension(&state, &acme, new_extension("100"))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "number" }));
    create_queue(
        &state,
        &acme,
        NewQueue {
            number: "600".to_string(),
            display_name: "Vendite".to_string(),
            strategy: QueueStrategy::RingAll,
            members: vec![],
        },
    )
    .await
    .unwrap();
    let error = create_extension(&state, &acme, new_extension("600"))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "number" }));

    // Modifica: inesistente 404, CallerID invalido 422 senza toccare il nome.
    let error = update_extension(
        &state,
        &acme,
        "999",
        ExtensionChanges {
            display_name: "X".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
    let error = update_extension(
        &state,
        &acme,
        "100",
        ExtensionChanges {
            display_name: "Nuovo".to_string(),
            outbound_caller_id: Some("abc".to_string()),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Invalid {
            field: "outbound_caller_id",
            ..
        }
    ));
    forget_reload(&state).await;
    update_extension(
        &state,
        &acme,
        "100",
        ExtensionChanges {
            display_name: "Reception".to_string(),
            outbound_caller_id: Some("+390612345".to_string()),
        },
    )
    .await
    .unwrap();
    assert!(reload_notified(&state).await, "reload dopo la modifica");
    assert!(read(tmp.path(), "pjsip.conf").contains("+390612345"));
    let info = get_extension(&state, &acme, "100").await.unwrap();
    assert_eq!(info.display_name, "Reception");
    assert_eq!(info.outbound_caller_id.as_deref(), Some("+390612345"));
    assert_eq!(list_extensions(&state, &acme).await.unwrap().len(), 1);

    // In uso: i nomi delle rotte in entrata che lo hanno come destinazione.
    create_trunk(&state, &acme, registration_trunk("prov", "sip.prov.test"))
        .await
        .unwrap();
    for (name, did) in [("entrata_sede", "any"), ("entrata_ufficio", "0612")] {
        create_inbound_route(
            &state,
            &acme,
            inbound(name, "prov", did, to_extension("100")),
        )
        .await
        .unwrap();
    }
    let error = delete_extension(&state, &acme, "100").await.unwrap_err();
    match &error {
        ServiceError::InUse { by } => assert_eq!(by, &names(&["entrata_sede", "entrata_ufficio"])),
        other => panic!("atteso InUse, ottenuto {other:?}"),
    }
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert!(get_extension(&state, &acme, "100").await.is_ok());

    let error = delete_extension(&state, &acme, "999").await.unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
    create_extension(&state, &acme, new_extension("102"))
        .await
        .unwrap();
    assert!(read(tmp.path(), "pjsip.conf").contains("[acme-102]"));
    forget_reload(&state).await;
    delete_extension(&state, &acme, "102").await.unwrap();
    assert!(
        reload_notified(&state).await,
        "reload dopo la cancellazione"
    );
    assert!(!read(tmp.path(), "pjsip.conf").contains("[acme-102]"));
    assert!(matches!(
        get_extension(&state, &acme, "102").await,
        Err(ServiceError::NotFound)
    ));
}

#[tokio::test]
async fn regenerate_sip_password_changes_password_and_config() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let created = create_extension(&state, &acme, new_extension("100"))
        .await
        .unwrap();
    assert!(reload_notified(&state).await);
    assert!(read(tmp.path(), "pjsip.conf").contains(&created.sip_password));

    forget_reload(&state).await;
    let regenerated = regenerate_sip_password(&state, &acme, "100").await.unwrap();

    assert_ne!(regenerated.sip_password, created.sip_password);
    assert_eq!(regenerated.sip_username, created.sip_username);
    assert_eq!(regenerated.number, "100");
    assert_eq!(regenerated.display_name, "Interno 100");
    assert!(reload_notified(&state).await);
    let pjsip = read(tmp.path(), "pjsip.conf");
    assert!(pjsip.contains(&regenerated.sip_password), "{pjsip}");
    assert!(!pjsip.contains(&created.sip_password), "{pjsip}");

    let error = regenerate_sip_password(&state, &acme, "999")
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
    assert_eq!(error.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn queues_service_outcomes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    create_extension(&state, &acme, new_extension("100"))
        .await
        .unwrap();
    let queue = |number: &str, members: &[&str]| NewQueue {
        number: number.to_string(),
        display_name: "Vendite".to_string(),
        strategy: QueueStrategy::RingAll,
        members: names(members),
    };

    forget_reload(&state).await;
    let created = create_queue(&state, &acme, queue("600", &["100"]))
        .await
        .unwrap();
    assert_eq!(created.members, names(&["100"]));
    assert!(reload_notified(&state).await);
    assert!(read(tmp.path(), "queues.conf").contains("[acme-600]"));

    let error = create_queue(&state, &acme, queue("6 0", &["100"]))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Malformed {
            field: "number",
            ..
        }
    ));
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    let error = create_queue(&state, &acme, queue("601", &["1-0"]))
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Malformed {
                field: "members",
                ..
            }
        ),
        "{error:?}"
    );
    let error = create_queue(&state, &acme, queue("600", &[]))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "number" }));
    let error = create_queue(&state, &acme, queue("100", &[]))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "number" }));

    let changes = |members: &[&str]| QueueChanges {
        display_name: "Vendite Nord".to_string(),
        strategy: QueueStrategy::Random,
        members: names(members),
    };
    let error = update_queue(&state, &acme, "600", changes(&["x-y"]))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Malformed {
            field: "members",
            ..
        }
    ));
    let error = update_queue(&state, &acme, "999", changes(&[]))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
    forget_reload(&state).await;
    update_queue(&state, &acme, "600", changes(&[]))
        .await
        .unwrap();
    assert!(reload_notified(&state).await, "reload dopo la modifica");
    let listed = list_queues(&state, &acme).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].strategy, QueueStrategy::Random);

    create_trunk(&state, &acme, registration_trunk("prov", "sip.prov.test"))
        .await
        .unwrap();
    let to_queue = Destination {
        kind: DestinationKind::Queue,
        number: "600".to_string(),
        priority: None,
        greeting: None,
    };
    create_inbound_route(
        &state,
        &acme,
        inbound("entrata_vendite", "prov", "any", to_queue),
    )
    .await
    .unwrap();
    let error = delete_queue(&state, &acme, "600").await.unwrap_err();
    match error {
        ServiceError::InUse { by } => assert_eq!(by, names(&["entrata_vendite"])),
        other => panic!("atteso InUse, ottenuto {other:?}"),
    }
    let error = delete_queue(&state, &acme, "999").await.unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
}

#[tokio::test]
async fn trunks_service_outcomes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    let other = tenant(&state, "other").await;

    forget_reload(&state).await;
    let created = create_trunk(&state, &acme, registration_trunk("prov", "sip.prov.test"))
        .await
        .unwrap();
    assert_eq!(created.username, "utente");
    assert!(reload_notified(&state).await);
    assert!(read(tmp.path(), "pjsip.conf").contains("[acme-prov]"));

    // Invalidi: nome e host 400 come oggi, CallerID 422, credenziali
    // mancanti 422.
    let error = create_trunk(&state, &acme, registration_trunk("p-1", "sip.prov.test"))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Malformed { field: "name", .. }
    ));
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    let error = create_trunk(&state, &acme, registration_trunk("p2", "sip prov"))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Malformed { field: "host", .. }
    ));
    let error = create_trunk(&state, &acme, ip_trunk("p3", "sip.prov.test"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Malformed { field: "host", .. }),
        "un trunk ip vuole un indirizzo IP: {error:?}"
    );
    let error = create_trunk(
        &state,
        &acme,
        NewTrunk {
            caller_id: Some("abc".to_string()),
            ..registration_trunk("p4", "sip.prov.test")
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Invalid {
            field: "caller_id",
            ..
        }
    ));
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let error = create_trunk(
        &state,
        &acme,
        NewTrunk {
            password: None,
            ..registration_trunk("p5", "sip.prov.test")
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Invalid {
            field: "password",
            ..
        }
    ));
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let error = create_trunk(
        &state,
        &acme,
        NewTrunk {
            username: Some("a;b".to_string()),
            ..registration_trunk("p6", "sip.prov.test")
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Malformed {
            field: "username",
            ..
        }
    ));

    // Duplicato.
    let error = create_trunk(&state, &acme, registration_trunk("prov", "sip.altro.test"))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "name" }));

    // Host non disponibile: trunk con registrazione sull'host di un trunk ip
    // approvato di un altro tenant (fix round 1 del task 2: fra tenant un
    // trunk ip in attesa non occupa l'host, e un trunk ip non è controllato
    // contro gli altri tenant fino all'approvazione).
    create_trunk(&state, &other, ip_trunk("gw", "192.0.2.10"))
        .await
        .unwrap();
    yggdrasil_server::services::platform_trunks::approve(&state, "other", "gw")
        .await
        .unwrap();
    let error = create_trunk(&state, &acme, registration_trunk("gw", "192.0.2.10"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::HostUnavailable { .. }),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::CONFLICT);

    // Modifica: inesistente 404, valori come in creazione, campi di Fase 1
    // assenti invariati.
    let changes = |host: &str| TrunkChanges {
        display_name: "Provider".to_string(),
        host: host.to_string(),
        port: 5061,
        username: Some("utente".to_string()),
        password: Some("segreto".to_string()),
        auth_mode: None,
        caller_id: None,
    };
    let error = update_trunk(&state, &acme, "assente", changes("sip.prov.test"))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
    let error = update_trunk(&state, &acme, "prov", changes("a b"))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Malformed { field: "host", .. }
    ));
    let error = update_trunk(&state, &acme, "prov", changes("192.0.2.10"))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::HostUnavailable { .. }));
    update_trunk(&state, &acme, "prov", changes("sip.nuovo.test"))
        .await
        .unwrap();
    let info = get_trunk(&state, &acme, "prov").await.unwrap();
    assert_eq!(info.host, "sip.nuovo.test");
    assert_eq!(info.port, 5061);
    assert_eq!(info.auth_mode, TrunkAuthMode::Registration);

    // In uso: rotte in uscita e in entrata, per nome.
    create_extension(&state, &acme, new_extension("100"))
        .await
        .unwrap();
    create_outbound_route(&state, &acme, outbound("uscita_mobile", 10, "prov"))
        .await
        .unwrap();
    create_inbound_route(
        &state,
        &acme,
        inbound("entrata_sede", "prov", "any", to_extension("100")),
    )
    .await
    .unwrap();
    let error = delete_trunk(&state, &acme, "prov").await.unwrap_err();
    match &error {
        ServiceError::InUse { by } => assert_eq!(by, &names(&["entrata_sede", "uscita_mobile"])),
        other => panic!("atteso InUse, ottenuto {other:?}"),
    }
    assert_eq!(error.status(), StatusCode::CONFLICT);
    let error = delete_trunk(&state, &acme, "assente").await.unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
}

#[tokio::test]
async fn routes_service_outcomes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    create_trunk(&state, &acme, registration_trunk("prov", "sip.prov.test"))
        .await
        .unwrap();
    create_extension(&state, &acme, new_extension("100"))
        .await
        .unwrap();
    assert!(reload_notified(&state).await);

    forget_reload(&state).await;
    let created = create_outbound_route(&state, &acme, outbound("nazionali", 10, "prov"))
        .await
        .unwrap();
    assert_eq!(created.priority, 10);
    assert!(reload_notified(&state).await);
    assert!(read(tmp.path(), "extensions.conf").contains("[tenant-acme-out_10]"));

    // Invalidi: tutti 422 per le rotte, con il campo.
    let invalid = [
        (
            NewOutboundRoute {
                name: "a-b".to_string(),
                ..outbound("x", 20, "prov")
            },
            "name",
        ),
        (
            NewOutboundRoute {
                pattern: "abc".to_string(),
                ..outbound("x", 20, "prov")
            },
            "pattern",
        ),
        (
            NewOutboundRoute {
                strip: 21,
                ..outbound("x", 20, "prov")
            },
            "strip",
        ),
        (
            NewOutboundRoute {
                prepend: "a".to_string(),
                ..outbound("x", 20, "prov")
            },
            "prepend",
        ),
        (
            NewOutboundRoute {
                caller_id: Some("abc".to_string()),
                ..outbound("x", 20, "prov")
            },
            "caller_id",
        ),
    ];
    for (input, expected) in invalid {
        let error = create_outbound_route(&state, &acme, input)
            .await
            .unwrap_err();
        match &error {
            ServiceError::Invalid { field, .. } => assert_eq!(*field, expected),
            other => panic!("atteso Invalid su {expected}, ottenuto {other:?}"),
        }
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    // Riferimento mancante e duplicati.
    let error = create_outbound_route(&state, &acme, outbound("x", 20, "assente"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::ReferenceMissing { field: "trunk", .. }),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let error = create_outbound_route(&state, &acme, outbound("nazionali", 20, "prov"))
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "name" }));
    let error = create_outbound_route(&state, &acme, outbound("altra", 10, "prov"))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Duplicate { field: "priority" }
    ));
    create_outbound_route(&state, &acme, outbound("mobile", 20, "prov"))
        .await
        .unwrap();
    let update = OutboundRouteChanges {
        priority: 10,
        pattern: "_3X.".to_string(),
        strip: 0,
        prepend: String::new(),
        trunk: "prov".to_string(),
        caller_id: None,
    };
    let error = update_outbound_route(&state, &acme, "mobile", update.clone())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Duplicate { field: "priority" }
    ));
    let error = update_outbound_route(&state, &acme, "assente", update.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
    let error = update_outbound_route(
        &state,
        &acme,
        "mobile",
        OutboundRouteChanges {
            priority: 20,
            trunk: "assente".to_string(),
            ..update.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::ReferenceMissing { field: "trunk", .. }
    ));

    // Rotte in entrata.
    let error = create_inbound_route(
        &state,
        &acme,
        inbound("e1", "prov", "any", to_extension("555")),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::ReferenceMissing {
                field: "destination_number",
                ..
            }
        ),
        "{error:?}"
    );
    let error = create_inbound_route(
        &state,
        &acme,
        inbound("e1", "assente", "any", to_extension("100")),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::ReferenceMissing { field: "trunk", .. }
    ));
    let error = create_inbound_route(
        &state,
        &acme,
        inbound("e1", "prov", "abc", to_extension("100")),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::Invalid { field: "did", .. }));
    let error = create_inbound_route(
        &state,
        &acme,
        inbound("e1", "prov", "any", to_extension("1-0")),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "destination_number",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    create_inbound_route(
        &state,
        &acme,
        inbound("e1", "prov", "any", to_extension("100")),
    )
    .await
    .unwrap();
    let error = create_inbound_route(
        &state,
        &acme,
        inbound("e1", "prov", "0612", to_extension("100")),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "name" }));
    let error = create_inbound_route(
        &state,
        &acme,
        inbound("e2", "prov", "any", to_extension("100")),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "did" }));
    create_inbound_route(
        &state,
        &acme,
        inbound("e2", "prov", "0612", to_extension("100")),
    )
    .await
    .unwrap();
    let error = update_inbound_route(
        &state,
        &acme,
        "e2",
        InboundRouteChanges {
            trunk: "prov".to_string(),
            did: "any".to_string(),
            destination: to_extension("100"),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::Duplicate { field: "did" }));

    let error = delete_outbound_route(&state, &acme, "assente")
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
}

#[tokio::test]
async fn move_outbound_route_reorders_and_regenerates() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    let acme = tenant(&state, "acme").await;
    create_trunk(&state, &acme, registration_trunk("prov", "sip.prov.test"))
        .await
        .unwrap();
    for (name, priority, pattern) in [
        ("primo", 10, "_1X."),
        ("secondo", 20, "_2X."),
        ("terzo", 30, "_3X."),
    ] {
        let route = NewOutboundRoute {
            pattern: pattern.to_string(),
            ..outbound(name, priority, "prov")
        };
        create_outbound_route(&state, &acme, route).await.unwrap();
    }
    assert!(reload_notified(&state).await);
    let order = |state: AppState, acme: TenantContext| async move {
        list_outbound_routes(&state, &acme)
            .await
            .unwrap()
            .into_iter()
            .map(|route| (route.name, route.priority))
            .collect::<Vec<_>>()
    };

    forget_reload(&state).await;
    move_outbound_route(&state, &acme, "terzo", MoveDirection::Up)
        .await
        .unwrap();
    assert!(reload_notified(&state).await);
    assert_eq!(
        order(state.clone(), acme.clone()).await,
        [
            ("primo".to_string(), 10),
            ("terzo".to_string(), 20),
            ("secondo".to_string(), 30)
        ]
    );
    // Il dialplan segue il nuovo ordine: il pattern di `terzo` è ora nel
    // context della priorità 20.
    let dialplan = read(tmp.path(), "extensions.conf");
    let section = |priority: u32| {
        let header = format!("[tenant-acme-out_{priority}]");
        let start = dialplan.find(&header).unwrap();
        let rest = &dialplan[start + header.len()..];
        rest[..rest.find("\n[").unwrap_or(rest.len())].to_string()
    };
    assert!(section(20).contains("_3X."), "{dialplan}");
    assert!(section(30).contains("_2X."), "{dialplan}");

    move_outbound_route(&state, &acme, "primo", MoveDirection::Down)
        .await
        .unwrap();
    assert_eq!(
        order(state.clone(), acme.clone()).await,
        [
            ("terzo".to_string(), 10),
            ("primo".to_string(), 20),
            ("secondo".to_string(), 30)
        ]
    );

    // Estremi: nessun cambiamento, nessun errore d'indice.
    move_outbound_route(&state, &acme, "terzo", MoveDirection::Up)
        .await
        .unwrap();
    move_outbound_route(&state, &acme, "secondo", MoveDirection::Down)
        .await
        .unwrap();
    assert_eq!(
        order(state.clone(), acme.clone()).await,
        [
            ("terzo".to_string(), 10),
            ("primo".to_string(), 20),
            ("secondo".to_string(), 30)
        ]
    );

    let error = move_outbound_route(&state, &acme, "assente", MoveDirection::Up)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound));
}

// --- Applicazioni di chiamata (Fase 2 pezzo 3) ---

/// Tenant con l'interno 100, la coda 600, l'audio `benvenuto`, la classe
/// `locali` e il trunk `prov`.
async fn call_apps_tenant(state: &AppState) -> TenantContext {
    let acme = tenant(state, "acme").await;
    create_extension(state, &acme, new_extension("100"))
        .await
        .unwrap();
    create_queue(
        state,
        &acme,
        NewQueue {
            number: "600".to_string(),
            display_name: "Supporto".to_string(),
            strategy: QueueStrategy::RingAll,
            members: Vec::new(),
        },
    )
    .await
    .unwrap();
    yggdrasil_telephony::sound::create_sound(
        &acme.db,
        "benvenuto",
        None,
        yggdrasil_telephony::sound::SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::class_of_service::create_class_of_service(&acme.db, "locali", None, &[])
        .await
        .unwrap();
    create_trunk(state, &acme, registration_trunk("prov", "sip.prov.test"))
        .await
        .unwrap();
    acme
}

fn hangup() -> Destination {
    Destination::new(DestinationKind::Hangup, "")
}

/// Le regole e le rotte in entrata accettano i tipi nuovi di destinazione;
/// un'uscita esterna senza classe è 422 su `rules`, mai salvata né 500.
#[tokio::test]
async fn inbound_rules_accept_the_new_destinations() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = call_apps_tenant(&state).await;
    yggdrasil_telephony::schedule::create_schedule(
        &acme.db,
        "ufficio",
        None,
        &[yggdrasil_telephony::schedule::ScheduleRule::default()],
    )
    .await
    .unwrap();
    yggdrasil_telephony::ivr::create_ivr(
        &acme.db,
        &yggdrasil_telephony::ivr::Ivr::new("menu", "benvenuto", hangup(), hangup()),
    )
    .await
    .unwrap();
    create_inbound_route(
        &state,
        &acme,
        inbound("entrata", "prov", "any", to_extension("100")),
    )
    .await
    .unwrap();
    let rule = |destination| yggdrasil_telephony::route::InboundRule {
        schedule: "ufficio".to_string(),
        destination,
    };
    let accepted = [
        rule(Destination::new(DestinationKind::Ivr, "menu")),
        rule(hangup()),
    ];
    yggdrasil_server::services::routes::set_inbound_rules(&state, &acme, "entrata", &accepted)
        .await
        .unwrap();

    let refused = [rule(Destination::new(
        DestinationKind::External,
        "3331234567",
    ))];
    let error =
        yggdrasil_server::services::routes::set_inbound_rules(&state, &acme, "entrata", &refused)
            .await
            .unwrap_err();
    assert!(
        matches!(&error, ServiceError::Invalid { field: "rules", .. }),
        "{error:?}"
    );
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let route = yggdrasil_telephony::route::find_inbound_route(&acme.db, "entrata")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(route.rules, accepted);

    create_inbound_route(
        &state,
        &acme,
        inbound(
            "menu",
            "prov",
            "0612",
            Destination::new(DestinationKind::Ivr, "menu"),
        ),
    )
    .await
    .unwrap();
}

/// Un interno o una coda destinazione di un IVR o di un ring group non si
/// cancellano (`InUse` con il loro nome); un interno solo membro di un ring
/// group sì, come il membro di una coda.
#[tokio::test]
async fn extensions_and_queues_used_by_call_apps_are_not_deleted() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = state(&mongo, tmp.path()).await;
    let acme = call_apps_tenant(&state).await;
    create_extension(&state, &acme, new_extension("101"))
        .await
        .unwrap();
    create_extension(&state, &acme, new_extension("102"))
        .await
        .unwrap();
    let mut menu = yggdrasil_telephony::ivr::Ivr::new(
        "menu",
        "benvenuto",
        Destination::new(DestinationKind::Queue, "600"),
        hangup(),
    );
    menu.options.insert("1".to_string(), to_extension("100"));
    yggdrasil_telephony::ivr::create_ivr(&acme.db, &menu)
        .await
        .unwrap();
    yggdrasil_telephony::ring_group::create_ring_group(
        &acme.db,
        &yggdrasil_telephony::ring_group::RingGroup::new(
            "vendite",
            vec![yggdrasil_telephony::ring_group::RingMember::Extension(
                "102".to_string(),
            )],
            to_extension("101"),
        ),
    )
    .await
    .unwrap();

    for (number, by) in [("100", "ivr menu"), ("101", "ring_group vendite")] {
        match delete_extension(&state, &acme, number).await {
            Err(ServiceError::InUse { by: found }) => assert_eq!(found, names(&[by])),
            other => panic!("{number}: atteso InUse, ottenuto {other:?}"),
        }
    }
    match delete_queue(&state, &acme, "600").await {
        Err(ServiceError::InUse { by }) => assert_eq!(by, names(&["ivr menu"])),
        other => panic!("atteso InUse, ottenuto {other:?}"),
    }
    assert_eq!(
        yggdrasil_server::services::extensions::extension_references(&state, &acme, "100")
            .await
            .unwrap(),
        names(&["ivr menu"])
    );
    delete_extension(&state, &acme, "102").await.unwrap();
}
