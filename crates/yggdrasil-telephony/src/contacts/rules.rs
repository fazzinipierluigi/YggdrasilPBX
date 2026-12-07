//! Funzioni pure della rubrica: validazione, chiavi dei numeri, nome
//! mostrato. Contratti del Task 2 (firme); il comportamento arriva nel
//! Task 3.

use super::model::{ContactFields, ContactMatch, FieldError};

/// Valida i campi di un contatto (spec §7.3).
pub fn validate_contact(_fields: &ContactFields) -> Result<(), FieldError> {
    Ok(())
}

/// Chiave di un numero: l'E.164 se si riconosce, altrimenti `#` e le cifre.
pub fn number_key(_raw: &str, _country: &str) -> Option<String> {
    None
}

/// Chiavi da provare, in ordine, per cercare il contatto di un numero.
pub fn lookup_keys(_raw: &str, _country: &str) -> Vec<String> {
    Vec::new()
}

/// Minuscole senza accenti, per ordinare e cercare.
pub fn fold(_text: &str) -> String {
    String::new()
}

/// `nome cognome` se c'è, altrimenti l'azienda.
pub fn contact_label(_fields: &ContactFields) -> String {
    String::new()
}

/// Nome da mostrare per i contatti trovati con lo stesso numero (spec §6.3).
pub fn caller_label(_matches: &[ContactMatch]) -> Option<String> {
    None
}

/// Nome adatto al `From` del telefono (spec §7.4); `None` se non resta nulla.
pub fn dialplan_safe_name(_name: &str) -> Option<String> {
    None
}
