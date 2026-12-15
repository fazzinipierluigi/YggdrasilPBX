//! Rigenerazione accorpata della configurazione (revisione del codice,
//! T-01): le richieste che arrivano mentre una generazione gira aspettano
//! la successiva, che parte una volta sola per tutte e legge le loro
//! scritture. Ogni rigenerazione lascia il suo esito in
//! `AppState.regeneration` (`asterisk.last_regeneration`).

use crate::common;

use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{AsteriskState, AsteriskStatus, ReloadOutcome};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::RegenerationOutcome;
use yggdrasil_server::services::extensions::{
    ExtensionChanges, NewExtension, create_extension, update_extension,
};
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
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        ..AppState::for_tests(yggdrasil_db::MongoContext::from_client(client))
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

/// Un supervisore finto ancora in `Starting` (come prima del primo health
/// check, quando i reload arrivano già): a ogni notifica di reload conta un
/// reload riuscito.
fn fake_supervisor(state: &AppState) -> tokio::sync::watch::Sender<AsteriskStatus> {
    let (status, _) = yggdrasil_asterisk_supervisor::status_channel();
    assert_eq!(status.borrow().state, AsteriskState::Starting);
    let reload = state.asterisk_reload.clone();
    let publisher = status.clone();
    tokio::spawn(async move {
        loop {
            reload.notified().await;
            publisher.send_modify(|current| {
                current.reloads_started += 1;
                current.reloads += 1;
                current.last_reload = Some(ReloadOutcome {
                    at_unix: 1,
                    ok: true,
                });
            });
        }
    });
    status
}

/// Aspetta un esito di rigenerazione diverso da `previous`.
async fn next_regeneration(
    state: &AppState,
    previous: Option<RegenerationOutcome>,
) -> RegenerationOutcome {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(outcome) = state.regeneration.last()
            && Some(outcome) != previous
        {
            return outcome;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "nessuna rigenerazione registrata"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `last_regeneration`: una rigenerazione con un file cambiato chiede il
/// reload (reloaded, ok dopo il reload, `reloads` + 1); una senza file
/// cambiati è registrata (ok, non reloaded) e non tocca `reloads`.
#[tokio::test]
async fn regeneration_outcome_with_and_without_changes() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let (base, _) = state(&mongo, dir.path()).await;
    let status = fake_supervisor(&base);
    let state = AppState {
        asterisk_status: status.subscribe(),
        ..base
    };
    let acme = tenant(&state).await;
    assert_eq!(state.regeneration.last(), None);

    create_extension(
        &state,
        &acme,
        NewExtension {
            number: "101".to_string(),
            display_name: "Interno 101".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    let changed = next_regeneration(&state, None).await;
    assert!(changed.reloaded && changed.ok, "{changed:?}");
    let reloads = status.borrow().reloads;
    assert_eq!(reloads, 1);

    // Stessi dati: i file non cambiano.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    update_extension(
        &state,
        &acme,
        "101",
        ExtensionChanges {
            display_name: "Interno 101".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    let unchanged = next_regeneration(&state, Some(changed)).await;
    assert!(!unchanged.reloaded && unchanged.ok, "{unchanged:?}");
    assert!(
        unchanged.at_unix > changed.at_unix,
        "{unchanged:?} {changed:?}"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        status.borrow().reloads,
        reloads,
        "nessun reload senza file cambiati"
    );
}
