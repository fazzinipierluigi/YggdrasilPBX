//! Variabili di un'esecuzione (spec §9.1): le predefinite, in sola lettura
//! (salvo `error.code`, che scrive il motore), e quelle dell'utente.

use crate::limits::{MAX_VAR_BYTES, MAX_VARS};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Nomi delle variabili predefinite.
pub const PREDEFINED_NAMES: [&str; 14] = [
    "caller.number",
    "caller.name",
    "caller.extension",
    "call.dialed",
    "call.id",
    "flow.kind",
    "flow.name",
    "flow.number",
    "tenant.slug",
    "now.date",
    "now.time",
    "now.weekday",
    "now.iso",
    "error.code",
];

/// Se `name` è una variabile predefinita.
pub fn is_predefined(name: &str) -> bool {
    PREDEFINED_NAMES.contains(&name)
}

/// Valori di partenza dell'esecuzione. `Debug` a mano: portano il numero e
/// il nome del chiamante, che non vanno in un log.
#[derive(Clone)]
pub struct Predefined {
    pub caller_number: String,
    pub caller_name: String,
    pub caller_extension: String,
    pub dialed: String,
    pub call_id: String,
    pub flow_kind: String,
    pub flow_name: String,
    pub flow_number: String,
    pub tenant_slug: String,
    /// Istante d'inizio, nel fuso del tenant.
    pub now: jiff::Zoned,
}

/// Esito di [`Vars::set`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetNote {
    Stored,
    /// Valore oltre 4 KiB: tagliato (il registro lo annota).
    Truncated,
    /// Già 64 nomi distinti: non assegnata.
    TooMany,
    /// Nome predefinito non assegnabile.
    ReadOnly,
}

/// Le variabili di un'esecuzione. `Debug` a mano: solo i nomi, mai i
/// valori (numeri del chiamante, cifre digitate, valori estratti).
#[derive(Clone)]
pub struct Vars {
    values: BTreeMap<String, String>,
    /// Nomi distinti assegnati da `set` (predefinita `error.code` compresa).
    assigned: BTreeSet<String>,
    user_count: usize,
}

impl fmt::Debug for Predefined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Predefined")
            .field("flow_kind", &self.flow_kind)
            .field("flow_number", &self.flow_number)
            .field("tenant_slug", &self.tenant_slug)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Vars {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vars")
            .field("names", &self.values.keys().collect::<Vec<_>>())
            .field("user_count", &self.user_count)
            .finish_non_exhaustive()
    }
}

impl Vars {
    pub fn new(predefined: Predefined) -> Vars {
        let now = &predefined.now;
        let mut values = BTreeMap::new();
        let mut put = |name: &str, value: String| {
            values.insert(name.to_string(), value);
        };
        put("caller.number", predefined.caller_number);
        put("caller.name", predefined.caller_name);
        put("caller.extension", predefined.caller_extension);
        put("call.dialed", predefined.dialed);
        put("call.id", predefined.call_id);
        put("flow.kind", predefined.flow_kind);
        put("flow.name", predefined.flow_name);
        put("flow.number", predefined.flow_number);
        put("tenant.slug", predefined.tenant_slug);
        put("now.date", now.strftime("%Y-%m-%d").to_string());
        put("now.time", now.strftime("%H:%M").to_string());
        put(
            "now.weekday",
            now.weekday().to_monday_one_offset().to_string(),
        );
        put("now.iso", now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string());
        put("error.code", String::new());
        Vars {
            values,
            assigned: BTreeSet::new(),
            user_count: 0,
        }
    }

    /// Valore della variabile, vuoto se non assegnata.
    pub fn get(&self, name: &str) -> &str {
        self.values.get(name).map(String::as_str).unwrap_or("")
    }

    /// Assegna; oltre 4 KiB il valore si taglia (su un confine di carattere).
    pub fn set(&mut self, name: &str, value: &str) -> SetNote {
        if name.contains('.') && name != "error.code" {
            return SetNote::ReadOnly;
        }
        let user = !name.contains('.');
        if user && !self.values.contains_key(name) && self.user_count >= MAX_VARS {
            return SetNote::TooMany;
        }
        let (stored, note) = if value.len() > MAX_VAR_BYTES {
            let mut end = MAX_VAR_BYTES;
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            (&value[..end], SetNote::Truncated)
        } else {
            (value, SetNote::Stored)
        };
        if user && !self.values.contains_key(name) {
            self.user_count += 1;
        }
        self.values.insert(name.to_string(), stored.to_string());
        self.assigned.insert(name.to_string());
        note
    }

    /// Le variabili assegnate nell'esecuzione (non le predefinite), ordinate
    /// per nome.
    pub fn snapshot(&self) -> Vec<(String, String)> {
        self.assigned
            .iter()
            .map(|name| (name.clone(), self.get(name).to_string()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::tests::test_vars;

    #[test]
    fn var_truncated_at_4k_and_noted() {
        let mut vars = test_vars();
        assert_eq!(vars.set("a", &"x".repeat(4096)), SetNote::Stored);
        assert_eq!(vars.get("a").len(), 4096);
        assert_eq!(vars.set("a", &"y".repeat(4097)), SetNote::Truncated);
        assert_eq!(vars.get("a").len(), 4096);
        // confine di carattere: 'é' occupa 2 byte
        let text = format!("{}é", "z".repeat(4095));
        assert_eq!(vars.set("b", &text), SetNote::Truncated);
        assert_eq!(vars.get("b").len(), 4095);
    }

    /// Numeri e valori del chiamante non escono da `Debug`: solo i nomi.
    #[test]
    fn debug_hides_values() {
        let mut vars = test_vars();
        vars.set("pin", "segreto-1234");
        let printed = format!("{vars:?}");
        assert!(!printed.contains("+39333"), "{printed}");
        assert!(!printed.contains("segreto-1234"), "{printed}");
        assert!(printed.contains("pin"), "{printed}");
        let mut predefined = test_predefined();
        predefined.caller_number = "+39333".into();
        predefined.caller_name = "Mario".into();
        let printed = format!("{predefined:?}");
        assert!(!printed.contains("+39333"), "{printed}");
        assert!(!printed.contains("Mario"), "{printed}");
    }

    #[test]
    fn predefined_now_in_tenant_zone() {
        // domenica 20 dicembre 2026, 10:05 a Roma (UTC+1)
        let vars = test_vars();
        assert_eq!(vars.get("now.weekday"), "7");
        assert_eq!(vars.get("now.date"), "2026-12-20");
        assert_eq!(vars.get("now.time"), "10:00");
        assert_eq!(vars.get("now.iso"), "2026-12-20T10:00:00+01:00");
        assert_eq!(vars.get("caller.number"), "+39333");
        assert_eq!(vars.get("missing"), "");
        let monday = jiff::civil::date(2026, 12, 21)
            .at(0, 30, 0, 0)
            .in_tz("Europe/Rome")
            .unwrap();
        let mut predefined = test_predefined();
        predefined.now = monday;
        assert_eq!(Vars::new(predefined).get("now.weekday"), "1");
    }

    fn test_predefined() -> Predefined {
        Predefined {
            caller_number: String::new(),
            caller_name: String::new(),
            caller_extension: String::new(),
            dialed: String::new(),
            call_id: String::new(),
            flow_kind: String::new(),
            flow_name: String::new(),
            flow_number: String::new(),
            tenant_slug: String::new(),
            now: jiff::Zoned::now(),
        }
    }

    #[test]
    fn set_rules() {
        let mut vars = test_vars();
        assert_eq!(vars.set("caller.number", "x"), SetNote::ReadOnly);
        assert_eq!(vars.get("caller.number"), "+39333");
        assert_eq!(vars.set("error.code", "timeout"), SetNote::Stored);
        for i in 0..64 {
            assert_eq!(vars.set(&format!("v{i}"), "1"), SetNote::Stored);
        }
        assert_eq!(vars.set("v64", "1"), SetNote::TooMany);
        assert_eq!(vars.set("v0", "2"), SetNote::Stored);
        let snapshot = vars.snapshot();
        assert_eq!(snapshot.len(), 65);
        assert!(snapshot.contains(&("error.code".into(), "timeout".into())));
    }
}
