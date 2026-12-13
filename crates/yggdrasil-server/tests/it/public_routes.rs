//! Inventario delle rotte pubbliche: ogni rotta servita senza sessione e
//! senza permesso del tenant ha una `PublicRoute` con il motivo. Il test
//! fissa l'insieme esatto, così una rotta pubblica nuova non passa senza
//! dichiararla qui.

use std::collections::BTreeSet;
use yggdrasil_acl::PublicRoute;

#[test]
fn public_routes_are_exactly_the_declared_ones() {
    // Riferimento al modulo che dichiara `/healthz`: il linker tiene il suo
    // oggetto e con lui la voce dell'inventario.
    let _ = yggdrasil_server::health_router();
    let _ = yggdrasil_server::provisioning::PROV_ROUTE;
    let _ = yggdrasil_server::provisioning::DIR_ROUTE;
    let _ = yggdrasil_server::api_v1::router;

    let routes: BTreeSet<&str> = inventory::iter::<PublicRoute>()
        .map(|public| {
            assert!(
                !public.reason.trim().is_empty(),
                "{} senza motivo",
                public.route
            );
            public.route
        })
        .collect();
    assert_eq!(
        routes,
        BTreeSet::from([
            "GET /api/v1/docs",
            "GET /api/v1/docs/{asset}",
            "GET /api/v1/openapi.json",
            "GET /healthz",
            "GET|HEAD /_prov/{token}/{file}",
            "GET|HEAD /_prov/{token}/dir/{mac}/{name}",
        ])
    );
}
