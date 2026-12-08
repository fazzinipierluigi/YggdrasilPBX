//! Testi del legame utente-interno (Fase 3, pezzo 7), per il pannello web e
//! la TUI: il campo «Utente collegato» del form e del dettaglio dell'interno.
//! Nessuna dipendenza dal server.

/// Etichetta del campo.
pub const LINKED_USER: &str = "Utente collegato";
/// Spiegazione sotto il campo.
pub const LINKED_USER_HINT: &str = "L'utente collegato vede i propri contatti personali e il loro nome compare sulle chiamate dirette a questo interno. Un utente ha un solo interno.";
/// Scelta che scollega, e valore del dettaglio senza utente.
pub const LINKED_USER_NONE: &str = "Nessuno";
/// Una postazione condivisa non si collega a un utente.
pub const LINKED_USER_HOT_DESK_NOTE: &str =
    "Una postazione condivisa è di chi la occupa: non si collega a un utente.";
/// Una voce non selezionabile: l'utente è già di un altro interno.
pub fn linked_elsewhere(extension: &str) -> String {
    format!("già all'interno {extension}")
}
/// Esito del salvataggio del legame (toast).
pub const LINK_SAVED: &str = "Utente collegato salvato";
pub const LINK_REMOVED: &str = "Utente scollegato";
pub const LINK_SAVE: &str = "Salva il collegamento";

// ------------------------------------------- messaggi dal server ----
//
// Uguali a quelli del dominio (`yggdrasil_telephony::contacts::LinkError`):
// un 409 cita solo il numero dell'altro interno. Tutti in `MANAGE_MESSAGES`.

/// Utente già legato a un altro interno (`{}`: il numero dell'interno).
pub const LINK_ALREADY_USED: &str = "Utente già legato all'interno {}";
/// Interno già legato a un altro utente (va scollegato prima).
pub const LINK_EXTENSION_TAKEN: &str = "Interno già legato a un altro utente";
/// Interno postazione.
pub const LINK_HOT_DESK: &str = "Una postazione condivisa non si lega a un utente";
/// Utente inesistente.
pub const LINK_UNKNOWN_USER: &str = "Utente inesistente";

/// Ogni messaggio del legame che il browser può ricevere.
pub const MESSAGES: &[&str] = &[
    LINK_ALREADY_USED,
    LINK_EXTENSION_TAKEN,
    LINK_HOT_DESK,
    LINK_UNKNOWN_USER,
];

/// Il testo del dominio per un rifiuto del legame, se è uno di quelli noti
/// (con il numero dell'interno per [`LINK_ALREADY_USED`]).
pub fn known_link_message(message: &str) -> Option<String> {
    if [LINK_EXTENSION_TAKEN, LINK_HOT_DESK, LINK_UNKNOWN_USER].contains(&message) {
        return Some(message.to_string());
    }
    let number = message.strip_prefix("Utente già legato all'interno ")?;
    (!number.is_empty() && number.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| message.to_string())
}
