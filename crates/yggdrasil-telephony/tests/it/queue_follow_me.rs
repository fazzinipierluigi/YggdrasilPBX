//! Code complete, follow-me e migrazione del cellulare «dopo» (Fase 2
//! pezzo 3, Task 4).

use crate::common;

use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::extension::{
    EXTENSIONS_COLLECTION, MobileForward, MobileMode, create_extension, delete_extension,
    find_extension, set_can_record_sounds, set_extension_options,
};
use yggdrasil_telephony::follow_me::{
    FollowMe, FollowMeStep, set_follow_me, set_follow_me_active_copy,
};
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::queue::{
    MusicOnHold, QUEUES_COLLECTION, Queue, QueueAgentCopy, QueueStrategy, create_queue,
    delete_queue, find_queue, insert_queue, list_queue_agent_copies, remove_queue_agent_copy,
    replace_queue, save_queue_agent_copy,
};
use yggdrasil_telephony::references::{Ref, uses};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound, delete_sound};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn hangup() -> Destination {
    Destination::new(DestinationKind::Hangup, "")
}

fn step(kind: DestinationKind, number: &str) -> FollowMeStep {
    FollowMeStep {
        destination: to(kind, number),
        ring_s: 20,
    }
}

/// Tenant con l'audio `attesa`, gli interni 100 e 101, la coda 600 e la
/// classe `locali`.
async fn furnished(mongo: &common::TestMongo) -> Database {
    let db = tenant(mongo).await;
    create_sound(&db, "attesa", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_extension(&db, "101", "Luigi", "acme").await.unwrap();
    create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    create_class_of_service(&db, "locali", None, &[])
        .await
        .unwrap();
    db
}

fn invalid(result: Result<impl std::fmt::Debug, TelephonyError>) -> String {
    match result {
        Err(TelephonyError::InvalidValue(message)) => message,
        other => panic!("atteso InvalidValue, ottenuto {other:?}"),
    }
}

fn not_found(result: Result<impl std::fmt::Debug, TelephonyError>) -> String {
    match result {
        Err(TelephonyError::NotFound(message)) => message,
        other => panic!("atteso NotFound, ottenuto {other:?}"),
    }
}

// --- Code ---

/// Un documento di coda del pezzo 1 si legge con i valori nuovi
/// predefiniti, che non cambiano la coda: strategia e membri fissi come
/// prima, musica di sistema, nessun annuncio né uscita.
#[tokio::test]
async fn phase1_queue_documents_read_with_defaults() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    db.collection::<Document>(QUEUES_COLLECTION)
        .insert_one(doc! {
            "_id": "600", "display_name": "Supporto", "strategy": "least_recent",
            "members": ["100", "101"], "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let queue = find_queue(&db, "600").await.unwrap().unwrap();
    assert_eq!(queue.strategy, QueueStrategy::LeastRecent);
    assert_eq!(queue.members, ["100", "101"]);
    assert_eq!(queue.moh, MusicOnHold::System);
    assert_eq!(queue.join_sound, None);
    assert_eq!(queue.announce_every_s, 60);
    assert!(!queue.announce_position);
    assert!(!queue.announce_holdtime);
    assert_eq!(queue.periodic_sound, None);
    assert_eq!(queue.max_wait_s, None);
    assert_eq!(queue.on_timeout, None);
    assert_eq!(queue.max_len, None);
    assert_eq!(queue.on_full, None);
    assert_eq!(queue.on_no_agents, None);
    assert_eq!(queue.agent_ring_s, 15);
    assert_eq!(queue.retry_s, 5);
    assert_eq!(queue.wrapup_s, 0);
    assert!(queue.dynamic_agents.is_empty());
    let fresh = Queue::new("601", "Altra", QueueStrategy::RingAll, vec![]);
    assert_eq!(
        Queue {
            number: "600".to_string(),
            display_name: "Supporto".to_string(),
            strategy: QueueStrategy::LeastRecent,
            members: queue.members.clone(),
            created_at: queue.created_at,
            ..fresh
        },
        queue
    );
}

#[test]
fn new_strategies_are_snake_case_and_map_to_asterisk() {
    for (strategy, stored, asterisk) in [
        (QueueStrategy::RrMemory, "rr_memory", "rrmemory"),
        (QueueStrategy::Linear, "linear", "linear"),
        (QueueStrategy::FewestCalls, "fewest_calls", "fewestcalls"),
        (QueueStrategy::WRandom, "w_random", "wrandom"),
    ] {
        assert_eq!(
            serde_json::to_value(strategy).unwrap(),
            serde_json::json!(stored)
        );
        assert_eq!(strategy.as_storage_str(), stored);
        assert_eq!(strategy.as_asterisk_str(), asterisk);
        let back: QueueStrategy = serde_json::from_value(serde_json::json!(stored)).unwrap();
        assert_eq!(back, strategy);
    }
}

#[test]
fn music_on_hold_is_tagged_by_kind() {
    assert_eq!(
        serde_json::to_value(MusicOnHold::System).unwrap(),
        serde_json::json!({ "kind": "system" })
    );
    assert_eq!(
        serde_json::to_value(MusicOnHold::Sounds {
            names: vec!["attesa".to_string()],
            random: true,
        })
        .unwrap(),
        serde_json::json!({ "kind": "sounds", "names": ["attesa"], "random": true })
    );
}

#[tokio::test]
async fn full_queue_roundtrips() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut queue = Queue::new(
        "610",
        "Vendite",
        QueueStrategy::RrMemory,
        vec!["100".into()],
    );
    queue.moh = MusicOnHold::Sounds {
        names: vec!["attesa".to_string()],
        random: false,
    };
    queue.join_sound = Some("attesa".to_string());
    queue.announce_position = true;
    queue.max_wait_s = Some(300);
    queue.on_timeout = Some(to(DestinationKind::Extension, "101"));
    queue.max_len = Some(10);
    queue.on_full = Some(hangup());
    queue.on_no_agents = Some(to(DestinationKind::Queue, "600"));
    queue.dynamic_agents = vec!["101".to_string()];
    let created = insert_queue(&db, &queue).await.unwrap();
    assert_eq!(find_queue(&db, "610").await.unwrap(), Some(created.clone()));

    let changed = Queue {
        wrapup_s: 30,
        strategy: QueueStrategy::FewestCalls,
        ..created.clone()
    };
    assert!(replace_queue(&db, &changed).await.unwrap());
    let found = find_queue(&db, "610").await.unwrap().unwrap();
    assert_eq!(found.wrapup_s, 30);
    assert_eq!(found.strategy, QueueStrategy::FewestCalls);
    assert_eq!(found.created_at, created.created_at);

    // Il numero resta nello spazio di interni e code.
    let taken = Queue::new("100", "Doppia", QueueStrategy::RingAll, vec![]);
    assert!(matches!(
        insert_queue(&db, &taken).await,
        Err(TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn queue_exits_to_missing_destinations_are_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let base = Queue::new("610", "Vendite", QueueStrategy::RingAll, vec![]);
    let cases = [
        Queue {
            max_wait_s: Some(60),
            on_timeout: Some(to(DestinationKind::Ivr, "sparito")),
            ..base.clone()
        },
        Queue {
            max_len: Some(5),
            on_full: Some(to(DestinationKind::RingGroup, "sparito")),
            ..base.clone()
        },
        Queue {
            on_no_agents: Some(to(DestinationKind::Extension, "999")),
            ..base.clone()
        },
    ];
    for queue in cases {
        not_found(insert_queue(&db, &queue).await);
    }
    assert!(find_queue(&db, "610").await.unwrap().is_none());

    // Uscita senza il suo limite, numero esterno senza classe, valori fuori
    // dai limiti.
    let cases = [
        Queue {
            on_timeout: Some(hangup()),
            ..base.clone()
        },
        Queue {
            on_full: Some(hangup()),
            ..base.clone()
        },
        Queue {
            on_no_agents: Some(to(DestinationKind::Extension, "100")),
            agent_ring_s: 2,
            ..base.clone()
        },
        Queue {
            agent_ring_s: 2,
            ..base.clone()
        },
        Queue {
            retry_s: 0,
            ..base.clone()
        },
        Queue {
            announce_every_s: 5,
            ..base.clone()
        },
        Queue {
            max_len: Some(0),
            ..base.clone()
        },
    ];
    for queue in cases {
        invalid(insert_queue(&db, &queue).await);
    }
    // Un'uscita esterna: rifiutata, con il ring group come via d'uscita.
    let external = Queue {
        on_no_agents: Some(to(DestinationKind::External, "3331234567")),
        ..base
    };
    let message = invalid(insert_queue(&db, &external).await);
    assert!(message.contains("ring group"), "{message}");
}

#[tokio::test]
async fn queue_sounds_must_exist() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let base = Queue::new("610", "Vendite", QueueStrategy::RingAll, vec![]);
    let cases = [
        Queue {
            moh: MusicOnHold::Sounds {
                names: vec!["attesa".to_string(), "sparito".to_string()],
                random: true,
            },
            ..base.clone()
        },
        Queue {
            join_sound: Some("sparito".to_string()),
            ..base.clone()
        },
        Queue {
            periodic_sound: Some("sparito".to_string()),
            ..base.clone()
        },
    ];
    for queue in cases {
        let message = not_found(insert_queue(&db, &queue).await);
        assert!(message.contains("sparito"), "{message}");
    }
    let empty = Queue {
        moh: MusicOnHold::Sounds {
            names: vec![],
            random: false,
        },
        ..base
    };
    invalid(insert_queue(&db, &empty).await);
}

#[tokio::test]
async fn dynamic_agents_must_be_existing_extensions() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let queue = Queue {
        dynamic_agents: vec!["100".to_string(), "999".to_string()],
        ..Queue::new("610", "Vendite", QueueStrategy::RingAll, vec![])
    };
    let message = not_found(insert_queue(&db, &queue).await);
    assert!(message.contains("999"), "{message}");
    let repeated = Queue {
        dynamic_agents: vec!["100".to_string(), "100".to_string()],
        ..queue
    };
    invalid(insert_queue(&db, &repeated).await);
}

#[tokio::test]
async fn queue_exit_loops_are_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    // 600 → (nessun operatore) 610 → (nessun operatore) 600.
    let other = Queue {
        on_no_agents: Some(to(DestinationKind::Queue, "600")),
        ..Queue::new("610", "Vendite", QueueStrategy::RingAll, vec![])
    };
    insert_queue(&db, &other).await.unwrap();
    let mut first = find_queue(&db, "600").await.unwrap().unwrap();
    first.on_no_agents = Some(to(DestinationKind::Queue, "610"));
    match replace_queue(&db, &first).await {
        Err(TelephonyError::Cycle(path)) => {
            assert_eq!(path, ["queue 600", "queue 610", "queue 600"]);
        }
        other => panic!("atteso Cycle, ottenuto {other:?}"),
    }
    // Una coda verso sé stessa.
    first.on_no_agents = Some(to(DestinationKind::Queue, "600"));
    assert!(matches!(
        replace_queue(&db, &first).await,
        Err(TelephonyError::Cycle(_))
    ));
}

#[tokio::test]
async fn queue_sounds_and_exits_block_deletion() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let queue = Queue {
        periodic_sound: Some("attesa".to_string()),
        on_no_agents: Some(to(DestinationKind::Extension, "101")),
        dynamic_agents: vec!["100".to_string()],
        ..Queue::new("610", "Vendite", QueueStrategy::RingAll, vec![])
    };
    insert_queue(&db, &queue).await.unwrap();
    let in_use = |result: Result<bool, TelephonyError>| match result {
        Err(TelephonyError::InUse(by)) => by,
        other => panic!("atteso InUse, ottenuto {other:?}"),
    };
    assert_eq!(in_use(delete_sound(&db, "attesa").await), ["queue 610"]);
    assert_eq!(in_use(delete_extension(&db, "101").await), ["queue 610"]);
    // Un operatore autorizzato non blocca.
    assert!(delete_extension(&db, "100").await.unwrap());
}

#[tokio::test]
async fn agent_copies_roundtrip_and_go_with_the_queue() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let copy = |queue: &str, extension: &str, paused| QueueAgentCopy {
        queue: queue.to_string(),
        extension: extension.to_string(),
        paused,
    };
    save_queue_agent_copy(&db, &copy("600", "100", false))
        .await
        .unwrap();
    save_queue_agent_copy(&db, &copy("600", "101", false))
        .await
        .unwrap();
    // Di nuovo: sostituisce, non duplica.
    save_queue_agent_copy(&db, &copy("600", "100", true))
        .await
        .unwrap();
    assert_eq!(
        list_queue_agent_copies(&db).await.unwrap(),
        [copy("600", "100", true), copy("600", "101", false)]
    );
    assert!(remove_queue_agent_copy(&db, "600", "101").await.unwrap());
    assert!(!remove_queue_agent_copy(&db, "600", "101").await.unwrap());
    assert!(delete_queue(&db, "600").await.unwrap());
    assert!(list_queue_agent_copies(&db).await.unwrap().is_empty());
}

// --- Follow-me ---

#[tokio::test]
async fn follow_me_roundtrips_with_defaults() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let raw: FollowMe = serde_json::from_value(serde_json::json!({
        "steps": [{ "destination": { "kind": "extension", "number": "101" }, "ring_s": 20 }],
    }))
    .unwrap();
    assert_eq!(raw.initial_ring_s, 15);
    assert!(raw.confirm_external);
    assert!(!raw.active_copy);
    assert_eq!(
        raw,
        FollowMe::new(vec![step(DestinationKind::Extension, "101")])
    );

    assert!(
        set_extension_options(&db, "100", Some("locali"), 1, None, false)
            .await
            .unwrap()
    );
    let follow_me = FollowMe::new(vec![
        step(DestinationKind::Extension, "101"),
        step(DestinationKind::External, "3331234567"),
        step(DestinationKind::Queue, "600"),
    ]);
    assert!(set_follow_me(&db, "100", Some(&follow_me)).await.unwrap());
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.follow_me, Some(follow_me.clone()));
    assert!(set_follow_me_active_copy(&db, "100", true).await.unwrap());
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert!(found.follow_me.unwrap().active_copy);
    // Senza follow-me non c'è copia da aggiornare.
    assert!(!set_follow_me_active_copy(&db, "101", true).await.unwrap());
    assert!(!set_follow_me(&db, "999", Some(&follow_me)).await.unwrap());

    assert!(set_follow_me(&db, "100", None).await.unwrap());
    assert_eq!(
        find_extension(&db, "100").await.unwrap().unwrap().follow_me,
        None
    );
}

#[tokio::test]
async fn follow_me_steps_are_checked() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_ring_group(
        &db,
        &RingGroup::new(
            "vendite",
            vec![RingMember::Extension("101".to_string())],
            hangup(),
        ),
    )
    .await
    .unwrap();
    create_sound(&db, "menu", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    create_ivr(&db, &Ivr::new("principale", "menu", hangup(), hangup()))
        .await
        .unwrap();
    let chain = |steps| FollowMe::new(steps);

    // Un passo coda o ring group va per ultimo.
    for last in [
        step(DestinationKind::Queue, "600"),
        step(DestinationKind::RingGroup, "vendite"),
    ] {
        let message = invalid(
            set_follow_me(
                &db,
                "100",
                Some(&chain(vec![
                    last.clone(),
                    step(DestinationKind::Extension, "101"),
                ])),
            )
            .await,
        );
        assert!(message.contains("ultimo"), "{message}");
        assert!(
            set_follow_me(
                &db,
                "100",
                Some(&chain(vec![step(DestinationKind::Extension, "101"), last,]))
            )
            .await
            .unwrap()
        );
    }
    // Tipi non ammessi.
    for kind in [
        to(DestinationKind::Ivr, "principale"),
        to(DestinationKind::Sound, "menu"),
        hangup(),
    ] {
        let message = invalid(
            set_follow_me(
                &db,
                "100",
                Some(&chain(vec![FollowMeStep {
                    destination: kind,
                    ring_s: 20,
                }])),
            )
            .await,
        );
        assert!(message.contains("tipo"), "{message}");
    }
    // Interno stesso, passi ripetuti, nessun passo, squilli fuori dai limiti.
    let bad = [
        chain(vec![step(DestinationKind::Extension, "100")]),
        chain(vec![
            step(DestinationKind::Extension, "101"),
            step(DestinationKind::Extension, "101"),
        ]),
        chain(vec![]),
        FollowMe {
            initial_ring_s: 2,
            ..chain(vec![step(DestinationKind::Extension, "101")])
        },
        chain(vec![FollowMeStep {
            destination: to(DestinationKind::Extension, "101"),
            ring_s: 200,
        }]),
    ];
    for follow_me in bad {
        invalid(set_follow_me(&db, "100", Some(&follow_me)).await);
    }
    // Passo verso un elemento inesistente.
    not_found(
        set_follow_me(
            &db,
            "100",
            Some(&chain(vec![step(DestinationKind::Queue, "699")])),
        )
        .await,
    );
    // Lo squillo di un passo finale non si applica: qualunque valore è
    // accettato; su un passo non finale vale il limite.
    for kind in [
        to(DestinationKind::Queue, "600"),
        to(DestinationKind::RingGroup, "vendite"),
    ] {
        let follow_me = chain(vec![FollowMeStep {
            destination: kind,
            ring_s: 0,
        }]);
        assert!(set_follow_me(&db, "100", Some(&follow_me)).await.unwrap());
    }
    invalid(
        set_follow_me(
            &db,
            "100",
            Some(&chain(vec![FollowMeStep {
                destination: to(DestinationKind::Extension, "101"),
                ring_s: 0,
            }])),
        )
        .await,
    );
}

/// Il follow-me usa la classe dell'interno: senza classe tutte le rotte
/// (come le sue chiamate), con una classe le rotte di quella classe, che
/// deve esistere.
#[tokio::test]
async fn external_steps_use_the_extension_class() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let external = FollowMe::new(vec![step(DestinationKind::External, "3331234567")]);

    // Senza classe: ammesso.
    assert!(set_follow_me(&db, "101", Some(&external)).await.unwrap());
    // Con una classe esistente: ammesso, e la classe resta quella
    // dell'interno.
    assert!(
        set_extension_options(&db, "100", Some("locali"), 1, None, false)
            .await
            .unwrap()
    );
    assert!(set_follow_me(&db, "100", Some(&external)).await.unwrap());
    assert_eq!(
        find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .class_of_service
            .as_deref(),
        Some("locali")
    );
    // Togliere la classe a un interno con un passo esterno è ammesso.
    assert!(
        set_extension_options(&db, "100", None, 1, None, false)
            .await
            .unwrap()
    );
    // Una classe citata che non esiste (documento scritto a mano): rifiutato.
    db.collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "class_of_service": "sparita" } },
        )
        .await
        .unwrap();
    let message = not_found(set_follow_me(&db, "100", Some(&external)).await);
    assert!(message.contains("sparita"), "{message}");
}

#[tokio::test]
async fn hot_desks_have_no_follow_me() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    assert!(
        set_extension_options(&db, "100", None, 1, None, true)
            .await
            .unwrap()
    );
    invalid(
        set_follow_me(
            &db,
            "100",
            Some(&FollowMe::new(vec![step(
                DestinationKind::Extension,
                "101",
            )])),
        )
        .await,
    );
}

/// Coda → (nessun operatore) interno 100 → (follow-me) coda: rifiutato da
/// entrambi i lati.
#[tokio::test]
async fn queue_follow_me_queue_loop_is_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut queue = find_queue(&db, "600").await.unwrap().unwrap();
    queue.on_no_agents = Some(to(DestinationKind::Extension, "100"));
    assert!(replace_queue(&db, &queue).await.unwrap());
    let follow_me = FollowMe::new(vec![
        step(DestinationKind::Extension, "101"),
        step(DestinationKind::Queue, "600"),
    ]);
    match set_follow_me(&db, "100", Some(&follow_me)).await {
        Err(TelephonyError::Cycle(path)) => {
            assert_eq!(path, ["extension 100", "queue 600", "extension 100"]);
        }
        other => panic!("atteso Cycle, ottenuto {other:?}"),
    }

    // Dall'altro lato: prima il follow-me, poi l'uscita della coda.
    queue.on_no_agents = None;
    assert!(replace_queue(&db, &queue).await.unwrap());
    assert!(set_follow_me(&db, "100", Some(&follow_me)).await.unwrap());
    queue.on_no_agents = Some(to(DestinationKind::Extension, "100"));
    assert!(matches!(
        replace_queue(&db, &queue).await,
        Err(TelephonyError::Cycle(_))
    ));
}

/// Due interni che si coprono a vicenda con un passo `extension` non sono
/// un giro: il passo fa squillare l'altro interno senza il suo follow-me.
#[tokio::test]
async fn extensions_covering_each_other_are_not_a_loop() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    for (from, other) in [("100", "101"), ("101", "100")] {
        assert!(
            set_follow_me(
                &db,
                from,
                Some(&FollowMe::new(vec![step(
                    DestinationKind::Extension,
                    other
                )])),
            )
            .await
            .unwrap()
        );
    }
}

#[tokio::test]
async fn follow_me_steps_block_deletion() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let follow_me = FollowMe::new(vec![
        step(DestinationKind::Extension, "101"),
        step(DestinationKind::Queue, "600"),
    ]);
    assert!(set_follow_me(&db, "100", Some(&follow_me)).await.unwrap());
    assert_eq!(
        uses(&db, &Ref::Queue("600".to_string())).await.unwrap(),
        [Ref::Extension("100".to_string())]
    );
    let in_use = |result: Result<bool, TelephonyError>| match result {
        Err(TelephonyError::InUse(by)) => by,
        other => panic!("atteso InUse, ottenuto {other:?}"),
    };
    assert_eq!(in_use(delete_queue(&db, "600").await), ["extension 100"]);
    assert_eq!(
        in_use(delete_extension(&db, "101").await),
        ["extension 100"]
    );
}

#[tokio::test]
async fn can_record_sounds_defaults_to_false() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    assert!(
        !find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .can_record_sounds
    );
    assert!(set_can_record_sounds(&db, "100", true).await.unwrap());
    assert!(
        find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .can_record_sounds
    );
    assert!(!set_can_record_sounds(&db, "999", true).await.unwrap());
}

// --- Cellulare e migrazione 8 ---

#[tokio::test]
async fn mobile_after_is_no_longer_written() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let after = MobileForward {
        number: "3331234567".to_string(),
        mode: MobileMode::After { seconds: 20 },
    };
    let message = invalid(set_extension_options(&db, "100", None, 1, Some(&after), false).await);
    assert!(message.contains("follow-me"), "{message}");
    let together = MobileForward {
        mode: MobileMode::Together,
        ..after
    };
    assert!(
        set_extension_options(&db, "100", None, 1, Some(&together), false)
            .await
            .unwrap()
    );
}

fn phase1_extension(number: &str, mobile: Option<Document>) -> Document {
    let mut extension = doc! {
        "_id": number, "display_name": "X", "sip_username": format!("acme-{number}"),
        "sip_password": "p", "max_devices": 1, "hot_desk": false,
        "created_at": DateTime::now(),
    };
    if let Some(mobile) = mobile {
        extension.insert("mobile", mobile);
    }
    extension
}

#[tokio::test]
async fn migration_8_turns_mobile_after_into_follow_me() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    rollback_to(&db, &TELEPHONY_MIGRATIONS, 7).await.unwrap();
    db.collection::<Document>(EXTENSIONS_COLLECTION)
        .insert_many([
            phase1_extension(
                "100",
                Some(doc! { "number": "3331234567", "mode": { "mode": "after", "seconds": 20 } }),
            ),
            phase1_extension(
                "101",
                Some(doc! { "number": "3339999999", "mode": { "mode": "together" } }),
            ),
            phase1_extension("102", None),
        ])
        .await
        .unwrap();

    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    let migrated = FollowMe {
        initial_ring_s: 20,
        steps: vec![FollowMeStep {
            destination: to(DestinationKind::External, "3331234567"),
            ring_s: 30,
        }],
        confirm_external: false,
        active_copy: true,
    };
    let check = |db: Database| {
        let migrated = migrated.clone();
        async move {
            let after = find_extension(&db, "100").await.unwrap().unwrap();
            assert_eq!(after.mobile, None);
            assert_eq!(after.follow_me, Some(migrated));
            let together = find_extension(&db, "101").await.unwrap().unwrap();
            assert_eq!(
                together.mobile,
                Some(MobileForward {
                    number: "3339999999".to_string(),
                    mode: MobileMode::Together,
                })
            );
            assert_eq!(together.follow_me, None);
            let none = find_extension(&db, "102").await.unwrap().unwrap();
            assert_eq!((none.mobile, none.follow_me), (None, None));
        }
    };
    check(db.clone()).await;
    // Il follow-me migrato (interno senza classe, passo esterno) è valido:
    // riscritto così com'è, non cambia.
    assert!(set_follow_me(&db, "100", Some(&migrated)).await.unwrap());
    check(db.clone()).await;

    // Di nuovo su: nulla cambia. Giù rimette il cellulare «dopo», su lo
    // migra di nuovo uguale.
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    check(db.clone()).await;
    rollback_to(&db, &TELEPHONY_MIGRATIONS, 7).await.unwrap();
    let back = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(
        back.mobile,
        Some(MobileForward {
            number: "3331234567".to_string(),
            mode: MobileMode::After { seconds: 20 },
        })
    );
    assert_eq!(back.follow_me, None);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    check(db.clone()).await;

    let names = db
        .collection::<Document>("queue_agents")
        .list_index_names()
        .await
        .unwrap();
    assert!(
        names.iter().any(|name| name == "queue_1_extension_1"),
        "{names:?}"
    );
}
