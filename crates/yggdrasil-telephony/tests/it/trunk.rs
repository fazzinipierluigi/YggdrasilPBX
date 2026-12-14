use crate::common;

use mongodb::bson::{DateTime, doc};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::route::{
    Destination, DestinationKind, create_inbound_route, create_outbound_route,
    delete_outbound_route,
};
use yggdrasil_telephony::trunk::{
    TRUNKS_COLLECTION, TrunkApproval, TrunkAuthMode, TrunkOptions, approve_trunk, create_trunk,
    create_trunk_with_options, delete_trunk, find_trunk, list_trunks, reject_trunk,
    request_trunk_approval, update_trunk, update_trunk_with_options,
    update_trunk_with_options_from,
};

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(
        &db,
        "provider1",
        "Provider Uno",
        "sip.provider.test",
        5060,
        "user1",
        "secret1",
    )
    .await
    .unwrap();

    let found = find_trunk(&db, "provider1")
        .await
        .unwrap()
        .expect("deve esistere");
    assert_eq!(found.host, "sip.provider.test");
    assert_eq!(found.port, 5060);
    assert_eq!(found.username, "user1");
    assert_eq!(found.password, "secret1");
}

#[tokio::test]
async fn create_with_duplicate_name_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host", 5060, "u", "p")
        .await
        .unwrap();
    let second = create_trunk(&db, "provider1", "Due", "host2", 5060, "u2", "p2").await;

    assert!(matches!(
        second,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn list_returns_all_trunks_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host1", 5060, "u1", "p1")
        .await
        .unwrap();
    create_trunk(&db, "provider2", "Due", "host2", 5060, "u2", "p2")
        .await
        .unwrap();

    assert_eq!(list_trunks(&db).await.unwrap().len(), 2);
}

#[tokio::test]
async fn update_replaces_mutable_fields_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Vecchio", "host-vecchio", 5060, "u", "p")
        .await
        .unwrap();
    let updated = update_trunk(&db, "provider1", "Nuovo", "host-nuovo", 5061, "u2", "p2")
        .await
        .unwrap();

    assert!(updated);
    let found = find_trunk(&db, "provider1").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
    assert_eq!(found.host, "host-nuovo");
    assert_eq!(found.port, 5061);
    assert_eq!(found.username, "u2");
    assert_eq!(found.password, "p2");
}

#[tokio::test]
async fn update_unknown_name_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_trunk(&db, "assente", "X", "h", 5060, "u", "p")
        .await
        .unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_trunk_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host", 5060, "u", "p")
        .await
        .unwrap();
    assert!(delete_trunk(&db, "provider1").await.unwrap());
    assert!(find_trunk(&db, "provider1").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_name_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    assert!(!delete_trunk(&db, "assente").await.unwrap());
}

#[tokio::test]
async fn create_with_injected_host_fails_and_writes_nothing() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let malicious_host = "host.test;type=endpoint";
    let result = create_trunk(&db, "provider1", "Uno", malicious_host, 5060, "u", "p").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
    ));
    assert!(find_trunk(&db, "provider1").await.unwrap().is_none());
    assert!(list_trunks(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn ip_trunk_needs_no_credentials() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let options = TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: Some("+390612345".to_string()),
    };
    create_trunk_with_options(
        &db,
        "prov",
        "Provider",
        "203.0.113.5",
        5060,
        "",
        "",
        &options,
    )
    .await
    .unwrap();

    let found = find_trunk(&db, "prov").await.unwrap().unwrap();
    assert_eq!(found.auth_mode, TrunkAuthMode::Ip);
    assert_eq!(found.caller_id.as_deref(), Some("+390612345"));
    assert_eq!(found.username, "");
    assert_eq!(found.password, "");

    // Con `registration` le credenziali restano obbligatorie.
    let registration = TrunkOptions {
        auth_mode: TrunkAuthMode::Registration,
        caller_id: None,
    };
    let missing = create_trunk_with_options(
        &db,
        "prov2",
        "Provider",
        "sip.provider.test",
        5060,
        "",
        "",
        &registration,
    )
    .await;
    assert!(matches!(
        missing,
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
    ));

    // Il CallerID del trunk passa dal validatore.
    let bad_cid = TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: Some("12;x".to_string()),
    };
    let rejected =
        create_trunk_with_options(&db, "prov3", "P", "203.0.113.6", 5060, "", "", &bad_cid).await;
    assert!(matches!(
        rejected,
        Err(yggdrasil_telephony::TelephonyError::InvalidValue(_))
    ));

    // Il passaggio a `registration` richiede le credenziali; poi le conserva.
    assert!(
        update_trunk_with_options(
            &db,
            "prov",
            "Provider",
            "sip.provider.test",
            5060,
            "u",
            "p",
            &registration,
        )
        .await
        .unwrap()
    );
    let found = find_trunk(&db, "prov").await.unwrap().unwrap();
    assert_eq!(found.auth_mode, TrunkAuthMode::Registration);
    assert_eq!(found.caller_id, None);
    assert_eq!(found.username, "u");
}

#[tokio::test]
async fn trunk_used_by_route_cannot_be_deleted() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();

    create_outbound_route(
        &db,
        "uscita",
        10,
        "_0X.",
        1,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    assert!(matches!(
        delete_trunk(&db, "prov").await,
        Err(yggdrasil_telephony::TelephonyError::Conflict(_))
    ));

    delete_outbound_route(&db, "uscita").await.unwrap();
    yggdrasil_telephony::extension::create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    create_inbound_route(
        &db,
        "ingresso",
        "prov",
        "any",
        &Destination {
            kind: DestinationKind::Extension,
            number: "100".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        delete_trunk(&db, "prov").await,
        Err(yggdrasil_telephony::TelephonyError::Conflict(_))
    ));
    assert!(find_trunk(&db, "prov").await.unwrap().is_some());
}

#[tokio::test]
async fn legacy_trunk_without_auth_mode_reads_as_registration() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    db.collection::<mongodb::bson::Document>(TRUNKS_COLLECTION)
        .insert_one(doc! {
            "_id": "vecchio",
            "display_name": "Vecchio",
            "host": "sip.provider.test",
            "port": 5060,
            "username": "u",
            "password": "p",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();

    let found = find_trunk(&db, "vecchio").await.unwrap().unwrap();
    assert_eq!(found.auth_mode, TrunkAuthMode::Registration);
    assert_eq!(found.caller_id, None);
    assert_eq!(list_trunks(&db).await.unwrap().len(), 1);
}

/// L'host finisce in `match =` della sezione `identify`: una rete, un
/// elenco o un carattere estraneo farebbero riconoscere come trunk di un
/// tenant chiamate di chiunque. Solo un hostname o un singolo IP.
#[tokio::test]
async fn host_must_be_a_hostname_or_a_single_ip() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let ip = TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: None,
    };
    let invalid = [
        "0.0.0.0/0",
        "1.2.3.4,0.0.0.0/0",
        "10.0.0.0/8",
        "1.2.3.4 5.6.7.8",
        "sip.provider.test/24",
        "-bad.example",
        "a..b",
        "host_name",
    ];
    for host in invalid {
        let created = create_trunk(&db, "prov", "P", host, 5060, "u", "p").await;
        assert!(
            matches!(
                created,
                Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
            ),
            "create_trunk {host}: {created:?}"
        );
        let created = create_trunk_with_options(&db, "prov", "P", host, 5060, "", "", &ip).await;
        assert!(
            matches!(
                created,
                Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
            ),
            "create_trunk_with_options {host}: {created:?}"
        );
    }
    assert!(list_trunks(&db).await.unwrap().is_empty());

    // Un nome è ammesso solo con registrazione (fix-wave I3).
    for (index, host) in ["203.0.113.5", "2001:db8::1"].into_iter().enumerate() {
        create_trunk_with_options(&db, &format!("ok{index}"), "P", host, 5060, "", "", &ip)
            .await
            .unwrap();
    }
    for (index, host) in ["sip.provider.example", "host-vecchio"]
        .into_iter()
        .enumerate()
    {
        create_trunk(&db, &format!("name{index}"), "P", host, 5060, "u", "p")
            .await
            .unwrap();
    }

    for host in invalid {
        let updated = update_trunk(&db, "ok0", "P", host, 5060, "u", "p").await;
        assert!(
            matches!(
                updated,
                Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
            ),
            "update_trunk {host}: {updated:?}"
        );
        let updated = update_trunk_with_options(&db, "ok0", "P", host, 5060, "", "", &ip).await;
        assert!(
            matches!(
                updated,
                Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
            ),
            "update_trunk_with_options {host}: {updated:?}"
        );
    }
    assert_eq!(
        find_trunk(&db, "ok0").await.unwrap().unwrap().host,
        "203.0.113.5"
    );
}

/// Fix I3 (review finale): un trunk `ip` è riconosciuto dall'indirizzo da
/// cui arrivano le richieste. Con un nome DNS il controllo degli host
/// condivisi (`ensure_host_available`, confronto testuale) si aggira con
/// due nomi che risolvono allo stesso IP. Solo un IP letterale; i trunk con
/// registrazione accettano ancora un nome.
#[tokio::test]
async fn ip_trunk_host_must_be_a_literal_ip() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let ip = TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: None,
    };
    for host in ["sip.provider.test", "localhost", "host-vecchio"] {
        let created = create_trunk_with_options(&db, "prov", "P", host, 5060, "", "", &ip).await;
        assert!(
            matches!(
                created,
                Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
            ),
            "{host}: {created:?}"
        );
    }
    assert!(list_trunks(&db).await.unwrap().is_empty());

    create_trunk(&db, "reg", "R", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    create_trunk_with_options(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip)
        .await
        .unwrap();
    // Un trunk ip non passa a un nome; uno con registrazione non diventa ip
    // restando su un nome.
    for name in ["ip", "reg"] {
        let updated =
            update_trunk_with_options(&db, name, "P", "sip.other.test", 5060, "", "", &ip).await;
        assert!(
            matches!(
                updated,
                Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
            ),
            "{name}: {updated:?}"
        );
    }
    assert_eq!(
        find_trunk(&db, "reg").await.unwrap().unwrap().auth_mode,
        TrunkAuthMode::Registration
    );
    assert_eq!(
        find_trunk(&db, "ip").await.unwrap().unwrap().host,
        "203.0.113.5"
    );
}

fn ip_options() -> TrunkOptions {
    TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: None,
    }
}

fn registration_options() -> TrunkOptions {
    TrunkOptions {
        auth_mode: TrunkAuthMode::Registration,
        caller_id: None,
    }
}

async fn approval(db: &mongodb::Database, name: &str) -> (Option<TrunkApproval>, Option<String>) {
    let trunk = find_trunk(db, name).await.unwrap().unwrap();
    (trunk.approval, trunk.rejection_reason)
}

/// Un trunk `ip` nasce in attesa dell'approvazione della piattaforma; un
/// trunk con registrazione non ha approvazione (nemmeno il campo).
#[tokio::test]
async fn ip_trunk_is_created_pending_and_registration_has_no_approval() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let created =
        create_trunk_with_options(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_options())
            .await
            .unwrap();
    assert_eq!(created.approval, Some(TrunkApproval::Pending));
    assert_eq!(
        approval(&db, "ip").await,
        (Some(TrunkApproval::Pending), None)
    );

    create_trunk(&db, "reg", "R", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    assert_eq!(approval(&db, "reg").await, (None, None));
    let raw = db
        .collection::<mongodb::bson::Document>(TRUNKS_COLLECTION)
        .find_one(doc! { "_id": "reg" })
        .await
        .unwrap()
        .unwrap();
    assert!(!raw.contains_key("approval"), "{raw:?}");
    assert!(!raw.contains_key("rejection_reason"), "{raw:?}");
}

/// Host, porta o modo cambiati riportano un trunk `ip` in attesa (e tolgono
/// il motivo di un rifiuto); gli altri campi non toccano l'approvazione; il
/// passaggio a registrazione la toglie.
#[tokio::test]
async fn changing_host_port_or_mode_of_an_ip_trunk_resets_approval() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk_with_options(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_options())
        .await
        .unwrap();
    assert!(approve_trunk(&db, "ip", "203.0.113.5", 5060).await.unwrap());
    assert_eq!(
        approval(&db, "ip").await,
        (Some(TrunkApproval::Approved), None)
    );

    // Nome visualizzato e CallerID: resta approvato.
    let with_cid = TrunkOptions {
        caller_id: Some("+390612345".to_string()),
        ..ip_options()
    };
    update_trunk_with_options(&db, "ip", "Altro", "203.0.113.5", 5060, "", "", &with_cid)
        .await
        .unwrap();
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Approved));

    // Host: in attesa.
    update_trunk_with_options(
        &db,
        "ip",
        "Altro",
        "203.0.113.6",
        5060,
        "",
        "",
        &ip_options(),
    )
    .await
    .unwrap();
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Pending));

    // Porta: in attesa.
    assert!(approve_trunk(&db, "ip", "203.0.113.6", 5060).await.unwrap());
    update_trunk_with_options(
        &db,
        "ip",
        "Altro",
        "203.0.113.6",
        5070,
        "",
        "",
        &ip_options(),
    )
    .await
    .unwrap();
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Pending));

    // `update_trunk` (senza i campi di Fase 1) segue la stessa regola.
    assert!(approve_trunk(&db, "ip", "203.0.113.6", 5070).await.unwrap());
    update_trunk(&db, "ip", "Altro", "203.0.113.7", 5070, "u", "p")
        .await
        .unwrap();
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Pending));

    // Rifiutato con motivo, poi host cambiato: in attesa, motivo tolto.
    assert!(
        reject_trunk(&db, "ip", Some("host non nostro"))
            .await
            .unwrap()
    );
    assert_eq!(
        approval(&db, "ip").await,
        (
            Some(TrunkApproval::Rejected),
            Some("host non nostro".to_string())
        )
    );
    update_trunk_with_options(
        &db,
        "ip",
        "Altro",
        "203.0.113.8",
        5070,
        "",
        "",
        &ip_options(),
    )
    .await
    .unwrap();
    assert_eq!(
        approval(&db, "ip").await,
        (Some(TrunkApproval::Pending), None)
    );

    // Passaggio a registrazione: nessuna approvazione; ritorno a ip: in attesa.
    update_trunk_with_options(
        &db,
        "ip",
        "Altro",
        "sip.provider.test",
        5070,
        "u",
        "p",
        &registration_options(),
    )
    .await
    .unwrap();
    assert_eq!(approval(&db, "ip").await, (None, None));
    update_trunk_with_options(
        &db,
        "ip",
        "Altro",
        "203.0.113.8",
        5070,
        "",
        "",
        &ip_options(),
    )
    .await
    .unwrap();
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Pending));
}

/// L'approvazione vale per l'host e la porta controllati: se il trunk è
/// cambiato nel frattempo non si applica. Approvazione e rifiuto non toccano
/// i trunk con registrazione.
#[tokio::test]
async fn approval_applies_only_to_the_checked_ip_trunk() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk_with_options(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_options())
        .await
        .unwrap();
    create_trunk(&db, "reg", "R", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();

    assert!(!approve_trunk(&db, "ip", "203.0.113.9", 5060).await.unwrap());
    assert!(!approve_trunk(&db, "ip", "203.0.113.5", 5061).await.unwrap());
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Pending));
    assert!(
        !approve_trunk(&db, "reg", "sip.provider.test", 5060)
            .await
            .unwrap()
    );
    assert!(!reject_trunk(&db, "reg", None).await.unwrap());
    assert!(!reject_trunk(&db, "assente", None).await.unwrap());
    assert_eq!(approval(&db, "reg").await, (None, None));

    // L'approvazione toglie il motivo di un rifiuto precedente.
    assert!(reject_trunk(&db, "ip", Some("no")).await.unwrap());
    assert!(approve_trunk(&db, "ip", "203.0.113.5", 5060).await.unwrap());
    assert_eq!(
        approval(&db, "ip").await,
        (Some(TrunkApproval::Approved), None)
    );
}

/// Migrazione v2: i trunk `ip` esistenti (senza approvazione) diventano
/// approvati, quelli già in attesa restano tali, i trunk con registrazione
/// non ricevono il campo; `down` toglie approvazione e motivo.
#[tokio::test]
async fn telephony_migration_v2_approves_existing_ip_trunks() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    yggdrasil_db::rollback_to(&db, &TELEPHONY_MIGRATIONS, 1)
        .await
        .unwrap();
    let trunks = db.collection::<mongodb::bson::Document>(TRUNKS_COLLECTION);
    let now = DateTime::now();
    trunks
        .insert_many([
            doc! {
                "_id": "vecchio_ip", "display_name": "V", "host": "203.0.113.5", "port": 5060,
                "username": "", "password": "", "auth_mode": "ip", "created_at": now,
            },
            doc! {
                "_id": "reg", "display_name": "R", "host": "sip.provider.test", "port": 5060,
                "username": "u", "password": "p", "auth_mode": "registration", "created_at": now,
            },
        ])
        .await
        .unwrap();
    create_trunk_with_options(
        &db,
        "nuovo_ip",
        "N",
        "203.0.113.6",
        5060,
        "",
        "",
        &ip_options(),
    )
    .await
    .unwrap();
    assert!(reject_trunk(&db, "nuovo_ip", Some("no")).await.unwrap());

    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(
        approval(&db, "vecchio_ip").await,
        (Some(TrunkApproval::Approved), None)
    );
    assert_eq!(
        approval(&db, "nuovo_ip").await,
        (Some(TrunkApproval::Rejected), Some("no".to_string()))
    );
    assert_eq!(approval(&db, "reg").await, (None, None));

    yggdrasil_db::rollback_to(&db, &TELEPHONY_MIGRATIONS, 1)
        .await
        .unwrap();
    for name in ["vecchio_ip", "nuovo_ip", "reg"] {
        let raw = trunks
            .find_one(doc! { "_id": name })
            .await
            .unwrap()
            .unwrap();
        assert!(!raw.contains_key("approval"), "{raw:?}");
        assert!(!raw.contains_key("rejection_reason"), "{raw:?}");
        assert!(raw.contains_key("auth_mode"), "{raw:?}");
    }
}

/// Fix round 1, M1: la modifica vale solo se host, porta e modo sono ancora
/// quelli letti. Due modifiche in sequenza a partire dalla stessa lettura
/// simulano la corsa: la seconda è `Modified` e non tocca il trunk (che
/// altrimenti, con l'host della prima appena approvato, resterebbe
/// approvato con un host mai controllato).
#[tokio::test]
async fn update_from_a_stale_read_is_refused_as_modified() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk_with_options(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_options())
        .await
        .unwrap();
    let stale = find_trunk(&db, "ip").await.unwrap().unwrap();

    update_trunk_with_options_from(&db, &stale, "I", "203.0.113.6", 5060, "", "", &ip_options())
        .await
        .unwrap();
    assert!(approve_trunk(&db, "ip", "203.0.113.6", 5060).await.unwrap());

    let result = update_trunk_with_options_from(
        &db,
        &stale,
        "Rinominato",
        "203.0.113.5",
        5060,
        "",
        "",
        &ip_options(),
    )
    .await;
    assert!(
        matches!(result, Err(yggdrasil_telephony::TelephonyError::Modified)),
        "{result:?}"
    );
    let found = find_trunk(&db, "ip").await.unwrap().unwrap();
    assert_eq!(found.host, "203.0.113.6");
    assert_eq!(found.display_name, "I");
    assert_eq!(found.approval, Some(TrunkApproval::Approved));

    // Una lettura aggiornata funziona; un trunk sparito è `Modified`.
    let fresh = find_trunk(&db, "ip").await.unwrap().unwrap();
    update_trunk_with_options_from(
        &db,
        &fresh,
        "Nuovo",
        "203.0.113.6",
        5060,
        "",
        "",
        &ip_options(),
    )
    .await
    .unwrap();
    delete_trunk(&db, "ip").await.unwrap();
    let result = update_trunk_with_options_from(
        &db,
        &fresh,
        "X",
        "203.0.113.6",
        5060,
        "",
        "",
        &ip_options(),
    )
    .await;
    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::Modified)
    ));
}

/// Fix round 1, M3: solo un trunk `ip` rifiutato torna in attesa su
/// richiesta del tenant, con il motivo tolto.
#[tokio::test]
async fn request_trunk_approval_only_from_rejected() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk_with_options(&db, "ip", "I", "203.0.113.5", 5060, "", "", &ip_options())
        .await
        .unwrap();
    create_trunk(&db, "reg", "R", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();

    assert!(!request_trunk_approval(&db, "ip").await.unwrap());
    assert!(approve_trunk(&db, "ip", "203.0.113.5", 5060).await.unwrap());
    assert!(!request_trunk_approval(&db, "ip").await.unwrap());
    assert_eq!(approval(&db, "ip").await.0, Some(TrunkApproval::Approved));
    assert!(reject_trunk(&db, "ip", Some("no")).await.unwrap());
    assert!(request_trunk_approval(&db, "ip").await.unwrap());
    assert_eq!(
        approval(&db, "ip").await,
        (Some(TrunkApproval::Pending), None)
    );
    assert!(!request_trunk_approval(&db, "reg").await.unwrap());
    assert!(!request_trunk_approval(&db, "assente").await.unwrap());
}

// --- Fase 3, pezzo 4, Task 5: trunk su TLS ---

use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::sip_tls::{Encryption, TrunkTransport};
use yggdrasil_telephony::trunk::{check_trunk_tls, proposed_port, set_trunk_tls};

#[test]
fn tls_trunk_needs_platform_tls() {
    assert!(check_trunk_tls(TrunkTransport::Tls, Encryption::Nessuna, false).is_err());
    assert!(check_trunk_tls(TrunkTransport::Tls, Encryption::Nessuna, true).is_ok());
    assert!(check_trunk_tls(TrunkTransport::Udp, Encryption::Nessuna, false).is_ok());
    assert_eq!(proposed_port(TrunkTransport::Udp), 5060);
    assert_eq!(proposed_port(TrunkTransport::Tls), 5061);
}

#[test]
fn encryption_needs_tls_transport() {
    for e in [Encryption::Preferita, Encryption::Obbligatoria] {
        let error = check_trunk_tls(TrunkTransport::Udp, e, true).unwrap_err();
        assert!(matches!(error, TelephonyError::InvalidValue(_)));
        assert!(check_trunk_tls(TrunkTransport::Tls, e, true).is_ok());
    }
}

#[tokio::test]
async fn input_without_transport_keeps_it() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov", "Prov", "sip.provider.test", 5061, "u", "p")
        .await
        .unwrap();
    assert!(
        set_trunk_tls(
            &db,
            "prov",
            Some(TrunkTransport::Tls),
            Some(Encryption::Obbligatoria),
            true
        )
        .await
        .unwrap()
    );
    // Assenti: tiene, anche con il TLS spento.
    assert!(set_trunk_tls(&db, "prov", None, None, false).await.unwrap());
    let t = find_trunk(&db, "prov").await.unwrap().unwrap();
    assert_eq!(
        (t.transport, t.encryption),
        (TrunkTransport::Tls, Encryption::Obbligatoria)
    );
    // Una modifica ordinaria non li tocca.
    update_trunk(&db, "prov", "Nuovo", "sip.provider.test", 5061, "u", "p")
        .await
        .unwrap();
    let t = find_trunk(&db, "prov").await.unwrap().unwrap();
    assert_eq!(
        (t.transport, t.encryption),
        (TrunkTransport::Tls, Encryption::Obbligatoria)
    );
    // Solo la cifratura, su un trunk udp.
    assert!(
        set_trunk_tls(&db, "prov", Some(TrunkTransport::Udp), None, true)
            .await
            .is_err()
    );
    assert!(!set_trunk_tls(&db, "nope", None, None, true).await.unwrap());
}

/// L'istantanea letta una volta e le regole pure (`host_holders`) danno gli
/// stessi trunk di `ensure_host_available`, per ogni trunk, modo e ambito, su
/// 3 tenant con lo stesso host in trunk `ip` in attesa, approvati e
/// rifiutati e in trunk con registrazione.
#[tokio::test]
async fn host_holders_matches_ensure_host_available() {
    use yggdrasil_db::{TenantDocument, TenantStatus};
    use yggdrasil_telephony::trunk::{
        HostHolder, HostScope, ensure_host_available, host_holders, trunk_snapshot,
    };

    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    for (slug, status) in [
        ("alfa", TenantStatus::Active),
        ("beta", TenantStatus::Active),
        ("gamma", TenantStatus::Suspended),
    ] {
        ctx.control()
            .collection::<TenantDocument>("tenants")
            .insert_one(TenantDocument {
                slug: slug.to_string(),
                display_name: slug.to_string(),
                status,
                created_at: DateTime::now(),
            })
            .await
            .unwrap();
    }
    let alfa = ctx.tenant(&TenantSlug::parse("alfa").unwrap());
    let beta = ctx.tenant(&TenantSlug::parse("beta").unwrap());
    let gamma = ctx.tenant(&TenantSlug::parse("gamma").unwrap());
    let host = "203.0.113.5";
    let ip = ip_options();
    // alfa: ip in attesa sull'host, registrazione sull'host.
    create_trunk_with_options(&alfa, "attesa", "A", host, 5060, "", "", &ip)
        .await
        .unwrap();
    create_trunk(&alfa, "reg", "R", host, 5060, "u", "p")
        .await
        .unwrap();
    // beta: ip approvato sull'host, ip su un altro host, registrazione
    // altrove con il nome in maiuscolo.
    create_trunk_with_options(&beta, "approvato", "B", host, 5060, "", "", &ip)
        .await
        .unwrap();
    assert!(approve_trunk(&beta, "approvato", host, 5060).await.unwrap());
    create_trunk_with_options(&beta, "altro", "B2", "203.0.113.9", 5060, "", "", &ip)
        .await
        .unwrap();
    create_trunk(&beta, "prov", "P", "SIP.Provider.test", 5060, "u", "p")
        .await
        .unwrap();
    // gamma: ip rifiutato sull'host, registrazione sullo stesso provider.
    create_trunk_with_options(&gamma, "rifiutato", "G", host, 5060, "", "", &ip)
        .await
        .unwrap();
    assert!(reject_trunk(&gamma, "rifiutato", Some("no")).await.unwrap());
    create_trunk(&gamma, "prov", "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();

    let snapshot = trunk_snapshot(ctx).await.unwrap();
    assert_eq!(snapshot.len(), 3);
    let holder = |tenant: &str, name: &str, auth_mode: TrunkAuthMode| HostHolder {
        tenant: tenant.to_string(),
        name: name.to_string(),
        auth_mode,
    };
    let mut checked = 0;
    for (tenant, trunks) in &snapshot {
        for trunk in trunks {
            for auth_mode in [TrunkAuthMode::Ip, TrunkAuthMode::Registration] {
                for scope in [HostScope::TenantWrite, HostScope::Approval] {
                    let expected = ensure_host_available(
                        ctx,
                        tenant,
                        &trunk.name,
                        &trunk.host,
                        auth_mode,
                        scope,
                    )
                    .await
                    .unwrap();
                    let pure = host_holders(
                        &snapshot,
                        tenant,
                        &trunk.name,
                        &trunk.host,
                        auth_mode,
                        scope,
                    );
                    assert_eq!(
                        pure,
                        expected,
                        "{}/{} {auth_mode:?} {scope:?}",
                        tenant.as_str(),
                        trunk.name
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 7 * 4);

    // Approvazione del trunk in attesa di alfa: lo bloccano il suo trunk con
    // registrazione e l'ip approvato di beta, non il rifiutato di gamma.
    let alfa_slug = TenantSlug::parse("alfa").unwrap();
    assert_eq!(
        host_holders(
            &snapshot,
            &alfa_slug,
            "attesa",
            host,
            TrunkAuthMode::Ip,
            HostScope::Approval,
        ),
        vec![
            holder("alfa", "reg", TrunkAuthMode::Registration),
            holder("beta", "approvato", TrunkAuthMode::Ip),
        ]
    );
    // Il tenant che scrive un trunk `ip` vede solo i suoi.
    assert_eq!(
        host_holders(
            &snapshot,
            &alfa_slug,
            "nuovo",
            host,
            TrunkAuthMode::Ip,
            HostScope::TenantWrite,
        ),
        vec![
            holder("alfa", "attesa", TrunkAuthMode::Ip),
            holder("alfa", "reg", TrunkAuthMode::Registration),
        ]
    );
    // Con registrazione, fra tenant, solo gli ip approvati.
    assert_eq!(
        host_holders(
            &snapshot,
            &TenantSlug::parse("gamma").unwrap(),
            "prov",
            host,
            TrunkAuthMode::Registration,
            HostScope::TenantWrite,
        ),
        vec![
            holder("beta", "approvato", TrunkAuthMode::Ip),
            holder("gamma", "rifiutato", TrunkAuthMode::Ip),
        ]
    );
}
