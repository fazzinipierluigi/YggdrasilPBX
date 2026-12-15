//! Pagine a cursore dei servizi, condivise da API v1, pannello e TUI: la
//! richiesta (`limit` e chiave dopo cui continuare) e il risultato. Le chiavi
//! composte (per esempio `sort_key` + `_id`) si uniscono con [`join_key`] e
//! si separano con [`split_key`].

/// Separatore delle chiavi composte: un carattere di controllo che non
/// compare nei valori ordinati.
const KEY_SEPARATOR: char = '\u{1f}';

/// Pagina richiesta: al più `limit` voci dopo la chiave `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: u32,
    pub after: Option<String>,
}

/// Pagina di un elenco: `next_after` è la chiave dell'ultima voce se ce ne
/// sono altre, `None` in fondo.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_after: Option<String>,
}

impl<T> Page<T> {
    /// Pagina da una lettura di al più `limit + 1` voci: la voce in più dice
    /// che ce ne sono altre e non si restituisce; `next_after` è allora la
    /// chiave `key` dell'ultima voce restituita.
    pub fn from_overfetch(mut items: Vec<T>, limit: u32, key: impl Fn(&T) -> String) -> Self {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = items.len() > limit;
        items.truncate(limit);
        let next_after = if more { items.last().map(key) } else { None };
        Page { items, next_after }
    }
}

/// Chiave composta da due parti.
pub fn join_key(a: &str, b: &str) -> String {
    format!("{a}{KEY_SEPARATOR}{b}")
}

/// Le due parti di una chiave di [`join_key`]; `None` senza separatore.
pub fn split_key(key: &str) -> Option<(&str, &str)> {
    key.split_once(KEY_SEPARATOR)
}

/// Errore di un cursore che non si legge: la chiave non viene da una
/// pagina di questo elenco.
pub(crate) fn invalid_cursor() -> super::ServiceError {
    super::ServiceError::Invalid {
        field: "cursor",
        message: "Il cursore non è valido.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_overfetch_cuts_the_extra_item() {
        let page = Page::from_overfetch(vec![1, 2, 3], 2, |n| n.to_string());
        assert_eq!(page.items, vec![1, 2]);
        assert_eq!(page.next_after.as_deref(), Some("2"));
        let last = Page::from_overfetch(vec![1, 2], 2, |n| n.to_string());
        assert_eq!(last.items, vec![1, 2]);
        assert_eq!(last.next_after, None);
    }

    #[test]
    fn join_and_split_roundtrip() {
        let key = join_key("rossi mario", "64f0c1");
        assert_eq!(key, "rossi mario\u{1f}64f0c1");
        assert_eq!(split_key(&key), Some(("rossi mario", "64f0c1")));
        assert_eq!(split_key(&join_key("", "")), Some(("", "")));
        assert_eq!(split_key("senza separatore"), None);
    }
}
