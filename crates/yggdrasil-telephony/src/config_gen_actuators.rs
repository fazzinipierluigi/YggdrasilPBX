//! Dialplan degli attuatori (spec §7.2, ADR-0007): costanti condivise con il
//! server, che esegue la sessione Stasis, e nome del context. La
//! generazione dei context (`s`, `g…`, `err`, `T`) arriva con il Task 4.

use crate::context_names::context_name;

/// Applicazione Stasis che esegue i passi (`Stasis(yggdrasil-heimdall,…)`).
pub const FLOWS_APP: &str = "yggdrasil-heimdall";
/// Variabile di canale che il server scrive a `1` prima del `continue`
/// verso un exten `g…`; il dialplan la azzera in `s`.
pub const FLOW_HANDLED_VAR: &str = "YGG_FLOW_HANDLED";
/// Exten del context di un attuatore che suona l'audio d'errore.
pub const ERR_EXTEN: &str = "err";
/// Primo argomento di `Stasis()`: il tipo di flusso.
pub const ACTUATOR_ARG: &str = "actuator";

/// Context `tenant-{slug}-act_{numero}` dell'attuatore `number` (abbreviato
/// con `context_name` se lungo).
pub fn actuator_context(slug: &str, number: &str) -> String {
    context_name(format!("tenant-{slug}-act_{number}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_are_the_documented_ones() {
        assert_eq!(FLOWS_APP, "yggdrasil-heimdall");
        assert_eq!(FLOW_HANDLED_VAR, "YGG_FLOW_HANDLED");
        assert_eq!(ERR_EXTEN, "err");
        assert_eq!(ACTUATOR_ARG, "actuator");
    }

    #[test]
    fn actuator_context_names() {
        assert_eq!(actuator_context("acme", "600"), "tenant-acme-act_600");
        let long = actuator_context(&"a".repeat(60), "600123456789012345");
        assert_eq!(long.len(), crate::context_names::MAX_CONTEXT_LEN);
    }
}
