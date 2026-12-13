//! Inventario della REST vecchia tolta (Fase 4, pezzo 8b, spec §13.3): le
//! liste delle rotte tolte dai pezzi 7a, 7b e 8a, esposte dai loro moduli.
//! Il Task 5 aggiunge la lista di 8b e le prove contro `app_router`.

use crate::{api_v1_call_apps_inventory, api_v1_config_inventory, api_v1_provisioning_inventory};
use std::collections::HashSet;

/// Le liste esposte hanno le lunghezze delle spec (71, 60, 27 + 9) e,
/// concretizzate con la funzione del loro modulo, nessun doppione.
#[test]
fn old_lists_have_expected_sizes() {
    let config: HashSet<String> = api_v1_config_inventory::OLD_ROUTES
        .iter()
        .map(|route| api_v1_config_inventory::concrete(route))
        .collect();
    assert_eq!(api_v1_config_inventory::OLD_ROUTES.len(), 71);
    assert_eq!(config.len(), 71, "doppioni nella lista di 7a");

    let call_apps: HashSet<String> = api_v1_call_apps_inventory::OLD_ROUTES
        .iter()
        .map(|route| api_v1_call_apps_inventory::concrete(route))
        .collect();
    assert_eq!(api_v1_call_apps_inventory::OLD_ROUTES.len(), 60);
    assert_eq!(call_apps.len(), 60, "doppioni nella lista di 7b");

    let provisioning: HashSet<String> = api_v1_provisioning_inventory::TENANT_GONE
        .iter()
        .chain(api_v1_provisioning_inventory::PLATFORM_GONE.iter())
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    assert_eq!(api_v1_provisioning_inventory::TENANT_GONE.len(), 27);
    assert_eq!(api_v1_provisioning_inventory::PLATFORM_GONE.len(), 9);
    assert_eq!(provisioning.len(), 36, "doppioni nelle liste di 8a");
}
