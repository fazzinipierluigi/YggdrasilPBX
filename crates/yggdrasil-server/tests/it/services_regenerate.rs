//! Rigenerazione accorpata della configurazione (revisione del codice,
//! T-01): le richieste che arrivano mentre una generazione gira aspettano
//! la successiva, che parte una volta sola per tutte e legge le loro
//! scritture.

use crate::common;

use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::{AppState, TenantContext};

/// Richieste concorrenti della prova.
const REQUESTS: usize = 10;

/// Stato con un client che conta le generazioni: ognuna legge una volta
/// l'elenco dei tenant attivi (`find` su `tenants` con `status`).
async fn state(
    mongo: &common::TestMongo,
    config_dir: &std::path::Path,
) -> (AppState, Arc<AtomicUsize>) {
    let generations = Arc::new(AtomicUsize::new(0));
    let mut options = ClientOptions::parse(&mongo.uri).await.unwrap();
    let seen = generations.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event: CommandEvent| {
        if let CommandEvent::Started(started) = event
            && started.command_name == "find"
            && started.command.get_str("find") == Ok("tenants")
            && started
                .command
                .get_document("filter")
                .is_ok_and(|filter| filter.get_str("status") == Ok("active"))
        {
            seen.fetch_add(1, Ordering::SeqCst);
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(yggdrasil_db::MongoContext::from_client(client)),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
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
    };
    (state, generations)
}

/// Tenant `acme` attivo con le migrazioni di telefonia.
async fn tenant(state: &AppState) -> TenantContext {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    TenantContext { slug, db }
}

/// Dieci creazioni concorrenti mentre una generazione è ferma sul suo
/// lucchetto: al più due generazioni (quella già partita e una per tutte
/// le altre), e ogni chiamante, quando torna, trova il proprio interno nei
/// file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_requests_coalesce() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let (state, generations) = state(&mongo, dir.path()).await;
    let acme = tenant(&state).await;
    let before = generations.load(Ordering::SeqCst);

    // Le generazioni restano ferme finché tutte le scritture non sono fatte.
    let held = yggdrasil_telephony::config_gen::lock_generation().await;
    let mut tasks = Vec::new();
    for index in 0..REQUESTS {
        let state = state.clone();
        let acme = acme.clone();
        tasks.push(tokio::spawn(async move {
            let number = format!("1{index:02}");
            create_extension(
                &state,
                &acme,
                NewExtension {
                    number: number.clone(),
                    display_name: format!("Interno {number}"),
                    outbound_caller_id: None,
                },
            )
            .await
            .unwrap();
            let pjsip =
                std::fs::read_to_string(state.asterisk_config_dir.join("pjsip.conf")).unwrap();
            assert!(
                pjsip.contains(&format!("[acme-{number}]")),
                "l'interno {number} manca dalla generazione che lo ha servito"
            );
        }));
    }
    let extensions = acme.db.collection::<mongodb::bson::Document>("extensions");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while extensions
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
        < REQUESTS as u64
    {
        assert!(tokio::time::Instant::now() < deadline, "creazioni ferme");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Il tempo di entrare nella rigenerazione dopo la scrittura.
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(held);
    for task in tasks {
        task.await.unwrap();
    }

    let generated = generations.load(Ordering::SeqCst) - before;
    assert!(
        (1..=2).contains(&generated),
        "{generated} generazioni per {REQUESTS} richieste"
    );
}
