//! Dialplan degli instradamenti dinamici (spec del pezzo 3, §7, ADR-0007):
//! costanti condivise con il server e nome del context. La composizione del
//! context (`s`, `g…`, `err` verso il ripiego, `T`, `i`) arriva in
//! `config_gen_apps.rs` col Task 3 del piano; le costanti comuni ai due tipi
//! di flusso stanno in [`crate::config_gen_actuators`].

use crate::context_names::context_name;

/// Primo argomento di `Stasis()` per un instradamento dinamico:
/// `Stasis(yggdrasil-heimdall,route,{slug},{id})`.
pub const ROUTE_ARG: &str = "route";

/// Context `tenant-{slug}-dyn_{nome}` dell'instradamento `name` (abbreviato
/// con `context_name` se lungo).
pub fn dynamic_route_context(slug: &str, name: &str) -> String {
    context_name(format!("tenant-{slug}-dyn_{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_are_the_documented_ones() {
        assert_eq!(ROUTE_ARG, "route");
        assert_eq!(
            ROUTE_ARG,
            yggdrasil_heimdall::runs::FlowKind::DynamicRoute.stasis_arg()
        );
    }

    #[test]
    fn dynamic_route_context_names() {
        assert_eq!(
            dynamic_route_context("acme", "cattivi_pagatori"),
            "tenant-acme-dyn_cattivi_pagatori"
        );
        let long = dynamic_route_context(&"a".repeat(60), &"b".repeat(64));
        assert_eq!(long.len(), crate::context_names::MAX_CONTEXT_LEN);
    }
}
