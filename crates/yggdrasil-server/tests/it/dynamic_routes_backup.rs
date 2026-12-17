//! Backup e ripristino degli instradamenti dinamici: `dynamic_routes`
//! incluso (configurazione), `flow_runs` escluso (dati di esercizio).

use yggdrasil_server::backup::catalog::{Classification, DbKind, classify};

#[test]
fn dynamic_routes_backed_up() {
    for name in [
        yggdrasil_telephony::dynamic_route::DYNAMIC_ROUTES_COLLECTION,
        "dynamic_routes",
    ] {
        assert_eq!(
            classify(DbKind::Tenant, name),
            Classification::Included,
            "{name}"
        );
    }
    assert_eq!(
        classify(
            DbKind::Tenant,
            yggdrasil_heimdall::runs::FLOW_RUNS_COLLECTION
        ),
        Classification::Excluded
    );
}
