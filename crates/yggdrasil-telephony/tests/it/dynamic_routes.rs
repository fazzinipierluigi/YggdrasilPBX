//! Prove degli instradamenti dinamici in telephony (Fase 5, pezzo 3, spec
//! `2026-12-17-phase5-dynamic-routes-design.md`): tipo di destinazione,
//! follow-me; il CRUD, le catene e il dialplan arrivano col Task 3 del piano.

use crate::common;
use futures::TryStreamExt;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::dynamic_route::DYNAMIC_ROUTES_COLLECTION;
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, validate_follow_me};
use yggdrasil_telephony::references::{Ref, target_of};
use yggdrasil_telephony::route::{Destination, DestinationKind, validate_destination};
use yggdrasil_telephony::{TELEPHONY_MIGRATIONS, TelephonyError};

fn to_route(name: &str) -> Destination {
    Destination::new(DestinationKind::DynamicRoute, name)
}

/// Un passo del follow-me non può essere un instradamento dinamico (Ruling
/// 9): sono gambe da far squillare, non instradamenti.
#[test]
fn follow_me_rejects_dynamic_route() {
    let follow_me = FollowMe {
        initial_ring_s: 15,
        steps: vec![FollowMeStep {
            destination: to_route("cattivi_pagatori"),
            ring_s: 20,
        }],
        confirm_external: true,
        active_copy: false,
    };
    let error = validate_follow_me("100", &follow_me).unwrap_err();
    let TelephonyError::InvalidValue(message) = error else {
        panic!("atteso InvalidValue, avuto {error:?}");
    };
    assert!(message.contains("dynamic_route"), "{message}");
}

/// Il `number` di una destinazione `dynamic_route` è il nome
/// dell'instradamento: un identificatore. Porta al nodo
/// `Ref::DynamicRoute`, scritto `dynamic_route <nome>`.
#[test]
fn dynamic_route_destination_validated() {
    assert!(validate_destination(&to_route("cattivi_pagatori")).is_ok());
    assert!(validate_destination(&to_route("Clienti2")).is_ok());
    for bad in ["", "a-b", "con spazio", "è", &"a".repeat(65)] {
        assert!(validate_destination(&to_route(bad)).is_err(), "{bad:?}");
    }
    let mut prioritized = to_route("cattivi_pagatori");
    prioritized.priority = Some(3);
    assert!(validate_destination(&prioritized).is_err());

    let node = target_of(&to_route("cattivi_pagatori"));
    assert_eq!(
        node,
        Some(Ref::DynamicRoute("cattivi_pagatori".to_string()))
    );
    assert_eq!(
        Ref::DynamicRoute("cattivi_pagatori".to_string()).to_string(),
        "dynamic_route cattivi_pagatori"
    );
}

/// Versione 22: indice unico `name_1` su `dynamic_routes`; `down` lo toglie
/// e i documenti restano; di nuovo su lo rimette.
#[tokio::test]
async fn migration_22_unique_name_index() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&TenantSlug::parse("instradamenti").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    let last = TELEPHONY_MIGRATIONS.steps.last().map(|step| step.version);
    assert_eq!(last, Some(22));
    assert_eq!(DYNAMIC_ROUTES_COLLECTION, "dynamic_routes");

    let routes = db.collection::<Document>(DYNAMIC_ROUTES_COLLECTION);
    let names = |models: Vec<mongodb::IndexModel>| -> Vec<(String, bool)> {
        models
            .into_iter()
            .map(|model| {
                let options = model.options.unwrap_or_default();
                (
                    options.name.unwrap_or_default(),
                    options.unique.unwrap_or(false),
                )
            })
            .collect()
    };
    let found = names(
        routes
            .list_indexes()
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap(),
    );
    assert!(found.contains(&("name_1".to_string(), true)), "{found:?}");

    routes.insert_one(doc! { "name": "morosi" }).await.unwrap();
    assert!(routes.insert_one(doc! { "name": "morosi" }).await.is_err());

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 21).await.unwrap();
    let after = names(
        routes
            .list_indexes()
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap(),
    );
    assert!(after.iter().all(|entry| entry.0 == "_id_"), "{after:?}");
    assert_eq!(routes.count_documents(doc! {}).await.unwrap(), 1);

    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![22]
    );
}
