//! Dialplan degli attuatori (spec §7.2, ADR-0007): costanti condivise con il
//! server, che esegue la sessione Stasis, nome del context e passi fissi
//! dei suoi exten. La composizione dei context (`s`, `g…`, `err`, `T`, `i`,
//! l'exten del numero) sta in `config_gen_apps.rs`, che conosce le
//! destinazioni (`AppTargets::actuator_dialplan`).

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

/// Secondi di `TIMEOUT(absolute)` in `s`: se il server non risponde, `T`
/// manda a `err` (ADR-0007).
pub const ENTRY_TIMEOUT_S: u32 = 3;
/// Audio di sistema di `err` se l'attuatore non ne sceglie uno.
pub const DEFAULT_ERROR_SOUND: &str = "ss-noservice";

/// Passi di `s` dopo il controllo dei salti: azzera `YGG_FLOW_HANDLED`,
/// scrive la scadenza breve, entra in Stasis (il tenant e l'attuatore
/// viaggiano solo negli argomenti scritti qui) e manda a `err` se
/// l'applicazione non è connessa (`STASISSTATUS=FAILED`) o se il server ha
/// lasciato il canale senza `continue` né riaggancio (variabile vuota). Il
/// primo passo porta l'etichetta `go` dove punta il controllo dei salti.
pub fn entry_steps(slug: &str, id: &str) -> Vec<String> {
    flow_entry_steps(ACTUATOR_ARG, slug, id)
}

/// Come [`entry_steps`] per un flusso di tipo `kind_arg` (primo argomento
/// di `Stasis()`: [`ACTUATOR_ARG`] o
/// [`crate::config_gen_dynamic_routes::ROUTE_ARG`]).
pub fn flow_entry_steps(kind_arg: &str, slug: &str, id: &str) -> Vec<String> {
    vec![
        format!("(go)Set({FLOW_HANDLED_VAR}=)"),
        format!("Set(TIMEOUT(absolute)={ENTRY_TIMEOUT_S})"),
        format!("Stasis({FLOWS_APP},{kind_arg},{slug},{id})"),
        format!("GotoIf($[\"${{STASISSTATUS}}\"=\"FAILED\"]?{ERR_EXTEN},1)"),
        format!("GotoIf($[\"${{{FLOW_HANDLED_VAR}}}\"=\"\"]?{ERR_EXTEN},1)"),
        "Hangup()".to_string(),
    ]
}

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
    fn entry_steps_are_the_proven_ones() {
        let steps = entry_steps("acme", "0123456789abcdef01234567");
        assert_eq!(steps[0], "(go)Set(YGG_FLOW_HANDLED=)");
        assert_eq!(steps[1], "Set(TIMEOUT(absolute)=3)");
        assert_eq!(
            steps[2],
            "Stasis(yggdrasil-heimdall,actuator,acme,0123456789abcdef01234567)"
        );
        assert!(steps[3].contains("STASISSTATUS") && steps[3].ends_with("?err,1)"));
        assert!(steps[4].contains("YGG_FLOW_HANDLED") && steps[4].ends_with("?err,1)"));
    }

    #[test]
    fn actuator_context_names() {
        assert_eq!(actuator_context("acme", "600"), "tenant-acme-act_600");
        let long = actuator_context(&"a".repeat(60), "600123456789012345");
        assert_eq!(long.len(), crate::context_names::MAX_CONTEXT_LEN);
    }
}
