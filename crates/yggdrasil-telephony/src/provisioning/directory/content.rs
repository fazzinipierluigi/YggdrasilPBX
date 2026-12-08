//! Funzioni pure della directory: numero da comporre, ricerca negli interni,
//! unione degli elenchi con il limite (spec §7.1, §7.9, §7.10).
//!
//! Task 2: firme; i corpi li scrive il Task 3.

use super::{DirectoryEntry, DirectoryList};
use crate::extension::Extension;

/// Numero da comporre di un numero esterno (spec §7.1): E.164 del Paese del
/// tenant → nazionale in cifre, altro E.164 → `00` e le cifre, breve → le
/// cifre; poi `outside_prefix`. `key` è la chiave del pezzo 6
/// (`number_key`); `None` se non resta nulla da comporre.
pub fn dial_form(
    number: &str,
    key: Option<&str>,
    country: &str,
    outside_prefix: &str,
) -> Option<String> {
    let _ = (number, key, country, outside_prefix);
    None
}

/// Voci dell'elenco «interni», per numero, con la ricerca `q` (spec §7.10);
/// il flag dice se `limit` ha tagliato qualcosa.
pub fn extension_entries(
    extensions: &[Extension],
    q: Option<&str>,
    limit: usize,
) -> (Vec<DirectoryEntry>, bool) {
    let _ = (extensions, q, limit);
    (Vec::new(), false)
}

/// Unisce gli elenchi nell'ordine interni, personali, rubrica fino a
/// `limit` voci (spec §7.9); il flag dice se il limite ha tagliato.
pub fn merge(
    lists: Vec<(DirectoryList, Vec<DirectoryEntry>)>,
    limit: usize,
) -> (Vec<DirectoryEntry>, bool) {
    let _ = (lists, limit);
    (Vec::new(), false)
}
