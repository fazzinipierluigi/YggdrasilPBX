//! Catalogo dei tipi di evento: nome, permesso (modulo e livello del RBAC)
//! e descrizione. Da qui nascono `GET /api/v1/events/types`, il controllo
//! della sottoscrizione e gli schemi dell'OpenAPI. Un pezzo che aggiunge un
//! tipo lo aggiunge qui con il suo permesso. `presence.changed` è del
//! pezzo 6 della Fase 4.

use yggdrasil_acl::{Level, Module};

/// Un tipo di evento del catalogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventType {
    /// Nome sul filo, per esempio `call.ringing`.
    pub name: &'static str,
    /// Modulo del RBAC che protegge il dato.
    pub module: Module,
    /// Livello minimo sul modulo.
    pub level: Level,
    /// Quando esce l'evento.
    pub description: &'static str,
}

const fn call(name: &'static str, description: &'static str) -> EventType {
    EventType {
        name,
        module: Module::ActiveCalls,
        level: Level::Elenco,
        description,
    }
}

/// I tipi di evento, nell'ordine della spec.
pub const CATALOG: [EventType; 9] = [
    call(
        "call.started",
        "Prima apparizione di una chiamata (nuovo linkedid).",
    ),
    call(
        "call.ringing",
        "Inizia uno squillo (nuovo passo ring del percorso).",
    ),
    call(
        "call.answered",
        "La chiamata è risposta per la prima volta.",
    ),
    call("call.held", "Un canale della chiamata va in attesa."),
    call(
        "call.resumed",
        "Un canale della chiamata torna dall'attesa.",
    ),
    call(
        "call.transferred",
        "Nuovo passo transfer, cieco o assistito.",
    ),
    call("call.ended", "La chiamata si chiude, anche interrotta."),
    EventType {
        name: "extension.state",
        module: Module::Extensions,
        level: Level::Elenco,
        description: "Cambia la registrazione (telefono o browser), l'attività, il non disturbare o la postazione di un interno.",
    },
    EventType {
        name: "presence.changed",
        module: Module::Presence,
        level: Level::Elenco,
        description: "Cambia il non disturbare o lo stato manuale di un interno.",
    },
];

/// Il tipo con questo nome esatto.
pub fn find(name: &str) -> Option<&'static EventType> {
    CATALOG.iter().find(|t| t.name == name)
}

/// I tipi indicati da un nome della sottoscrizione: un tipo esatto,
/// `<gruppo>.*` o `*`. `None` se il nome non indica alcun tipo del catalogo
/// (sconosciuto o vuoto).
pub fn expand(pattern: &str) -> Option<Vec<&'static EventType>> {
    if pattern == "*" {
        return Some(CATALOG.iter().collect());
    }
    if let Some(group) = pattern.strip_suffix('*') {
        if !group.ends_with('.') || group.len() < 2 || group.contains('*') {
            return None;
        }
        let types: Vec<&'static EventType> = CATALOG
            .iter()
            .filter(|t| t.name.starts_with(group))
            .collect();
        return (!types.is_empty()).then_some(types);
    }
    find(pattern).map(|t| vec![t])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(types: &[&EventType]) -> Vec<&'static str> {
        types.iter().map(|t| t.name).collect()
    }

    #[test]
    fn catalog_values() {
        let calls = [
            "call.started",
            "call.ringing",
            "call.answered",
            "call.held",
            "call.resumed",
            "call.transferred",
            "call.ended",
        ];
        assert_eq!(CATALOG.len(), 9);
        for (t, name) in CATALOG.iter().zip(calls) {
            assert_eq!(t.name, name);
            assert_eq!(t.module, Module::ActiveCalls);
            assert_eq!(t.level, Level::Elenco);
            assert!(!t.description.is_empty());
        }
        assert_eq!(CATALOG[7].name, "extension.state");
        assert_eq!(CATALOG[7].module, Module::Extensions);
        assert_eq!(CATALOG[7].level, Level::Elenco);
        assert_eq!(CATALOG[8].name, "presence.changed");
        assert_eq!(CATALOG[8].module, Module::Presence);
        assert_eq!(CATALOG[8].level, Level::Elenco);
        assert_eq!(find("call.held").map(|t| t.name), Some("call.held"));
        assert!(find("call.*").is_none());
    }

    #[test]
    fn expand_patterns() {
        assert_eq!(expand("*").unwrap().len(), 9);
        let calls = expand("call.*").unwrap();
        assert_eq!(calls.len(), 7);
        assert!(calls.iter().all(|t| t.name.starts_with("call.")));
        assert_eq!(names(&expand("extension.*").unwrap()), ["extension.state"]);
        assert_eq!(names(&expand("call.ended").unwrap()), ["call.ended"]);
        assert_eq!(names(&expand("presence.*").unwrap()), ["presence.changed"]);
        for bad in [
            "presence.x",
            "call.nope",
            "",
            "call",
            "call*",
            ".*",
            "**",
            "*.*",
            "call.**",
        ] {
            assert!(expand(bad).is_none(), "{bad:?}");
        }
    }
}
