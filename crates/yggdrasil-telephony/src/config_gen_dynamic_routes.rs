//! Dialplan degli instradamenti dinamici (spec del pezzo 3, §7, ADR-0007):
//! costanti condivise con il server, nome del context e passi di ingresso.
//! La composizione del context (`s`, `g…`, `err` verso il ripiego, `T`, `i`)
//! sta in `config_gen_apps.rs` (`AppTargets::dynamic_route_dialplan`), che
//! conosce le destinazioni; le costanti comuni ai due tipi di flusso stanno
//! in [`crate::config_gen_actuators`].

use crate::context_names::context_name;

/// Primo argomento di `Stasis()` per un instradamento dinamico:
/// `Stasis(yggdrasil-heimdall,route,{slug},{id})`.
pub const ROUTE_ARG: &str = "route";

/// Passi di `s` dopo il controllo dei salti, come quelli di un attuatore
/// ([`crate::config_gen_actuators::entry_steps`]) con `route` come primo
/// argomento di `Stasis()`: `Stasis(yggdrasil-heimdall,route,{slug},{id})`.
pub fn entry_steps(slug: &str, id: &str) -> Vec<String> {
    crate::config_gen_actuators::flow_entry_steps(ROUTE_ARG, slug, id)
}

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
    fn entry_steps_enter_stasis_as_route() {
        let steps = entry_steps("acme", "0123456789abcdef01234567");
        assert_eq!(steps[0], "(go)Set(YGG_FLOW_HANDLED=)");
        assert_eq!(steps[1], "Set(TIMEOUT(absolute)=3)");
        assert_eq!(
            steps[2],
            "Stasis(yggdrasil-heimdall,route,acme,0123456789abcdef01234567)"
        );
        assert_eq!(
            steps[3..],
            crate::config_gen_actuators::entry_steps("acme", "x")[3..]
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
