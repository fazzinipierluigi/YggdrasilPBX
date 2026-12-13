//! Testi e piccole conversioni della Web CTI, la pagina «Il mio telefono»
//! dell'utente (Fase 4, pezzo 11, spec §8, §10.6 e §19). Nessuna dipendenza
//! dal server, quindi si compila anche per il browser.
//!
//! Al browser vanno solo questi testi chiusi: gli errori del servizio che non
//! hanno una riga in [`ERROR_TEXTS`] diventano il messaggio generico di
//! `SERVICE_UNAVAILABLE` e il dettaglio resta nel log del server.

// ------------------------------------------------------------ pagina ----

/// Titolo della pagina e voce del gruppo «Personale».
pub const PAGE_TITLE: &str = "Il mio telefono";
/// Descrizione senza interno collegato.
pub const NO_EXTENSION_SUBTITLE: &str = "Nessun interno collegato";
/// Titolo dello stato vuoto senza interno (§8.9).
pub const NO_EXTENSION_TITLE: &str = "Nessun interno collegato";
/// Spiegazione dello stato vuoto senza interno (§8.9).
pub const NO_EXTENSION_DESCRIPTION: &str = "Chiedi all'amministratore di collegare un interno al tuo utente: poi qui vedrai le chiamate, potrai telefonare con un clic e ascoltare la segreteria.";

// ------------------------------------------------- «Il mio interno» ----

pub const CARD_EXTENSION: &str = "Il mio interno";
pub const PHONE_LABEL: &str = "Telefono";
pub const PHONE_REGISTERED: &str = "Registrato";
pub const PHONE_NOT_REGISTERED: &str = "Non registrato";
/// `{}`: la postazione.
pub const DESK_OCCUPIED: &str = "Occupi la postazione {}";
pub const STALE_BADGE: &str = "Stato non aggiornato";
pub const STALE_TOOLTIP: &str = "Il centralino non risponde: lo stato potrebbe essere vecchio.";

pub const STATUS_IDLE: &str = "Libero";
pub const STATUS_RINGING: &str = "Squilla";
pub const STATUS_BUSY: &str = "Occupato";
pub const STATUS_OFFLINE: &str = "Non raggiungibile";

// ------------------------------------------------------- «Presenza» ----

pub const CARD_PRESENCE: &str = "Presenza";
pub const DND_LABEL: &str = "Non disturbare";
pub const DND_DESCRIPTION: &str =
    "Le chiamate vanno alla destinazione di \"nessuna risposta\" del tuo interno.";
pub const DND_ON: &str = "Non disturbare attivato.";
pub const DND_OFF: &str = "Non disturbare disattivato.";
pub const STATUS_FIELD: &str = "Stato";
pub const STATUS_UPDATED: &str = "Stato aggiornato.";
/// `{}` nell'ordine: data relativa e origine.
pub const CHANGED_BY: &str = "Cambiato {} da {}";

pub const SOURCE_PHONE: &str = "telefono";
pub const SOURCE_API: &str = "API";
pub const SOURCE_PANEL: &str = "pannello";
pub const SOURCE_TUI: &str = "TUI";
pub const SOURCE_SYNC: &str = "sincronizzazione";

// -------------------------------------------------- «Chiamate in corso» ----

pub const CARD_CALLS: &str = "Chiamate in corso";
pub const COL_WITH: &str = "Con";
pub const COL_DIRECTION: &str = "Verso";
pub const COL_STATE: &str = "Stato";
pub const COL_DURATION: &str = "Durata";
pub const COL_ACTIONS: &str = "Azioni";
pub const DIRECTION_IN: &str = "In arrivo";
pub const DIRECTION_OUT: &str = "In uscita";
pub const CALL_RINGING: &str = "Squilla";
pub const CALL_TALKING: &str = "In conversazione";
pub const CALL_HELD: &str = "In attesa";
pub const CALL_CONSULTING: &str = "In consultazione";
pub const CALL_TRANSFERRING: &str = "Trasferimento in corso";
/// Durata prima della risposta.
pub const NO_DURATION: &str = "—";
pub const NO_CALLS_TITLE: &str = "Nessuna chiamata in corso";
pub const NO_CALLS_DESCRIPTION: &str = "Componi un numero o scegli un contatto per chiamare.";
pub const NOT_CONTROLLABLE_BADGE: &str = "Non comandabile";
/// `{}`: il numero della consultazione.
pub const CONSULTATION_WITH: &str = "Consultazione con {}";
pub const CONSULTATION_ANSWERED: &str = "risponde";
/// `{}` nell'ordine: numero e nome dell'interno.
pub const INTERNAL_PARTY: &str = "Interno {} · {}";

pub const ACTION_HANGUP: &str = "Riaggancia";
pub const ACTION_HOLD: &str = "Metti in attesa";
pub const ACTION_RESUME: &str = "Riprendi";
pub const ACTION_TRANSFER: &str = "Trasferisci";
pub const ACTION_TRANSFER_COMPLETE: &str = "Completa il trasferimento";
pub const ACTION_TRANSFER_CANCEL: &str = "Annulla il trasferimento";

// ------------------------------------------------------ composizione ----

pub const DIAL_PLACEHOLDER: &str = "Numero o interno";
pub const DIAL_BUTTON: &str = "Chiama";
pub const DIAL_STARTED: &str = "Chiamata avviata: risponde prima il tuo telefono.";

// --------------------------------------------------------- contatti ----

pub const TAB_CONTACTS: &str = "Contatti";
pub const TAB_HISTORY: &str = "Storico";
pub const TAB_VOICEMAIL: &str = "Segreteria";
pub const CONTACTS_SHARED: &str = "Rubrica aziendale";
pub const CONTACTS_PERSONAL: &str = "I miei contatti";
pub const SEARCH_CONTACTS: &str = "Cerca per nome, azienda o numero";
pub const COL_NAME: &str = "Nome";
pub const COL_COMPANY: &str = "Azienda";
pub const COL_NUMBERS: &str = "Numeri";
pub const LOAD_MORE: &str = "Carica altri";
pub const NO_SHARED_CONTACTS: &str = "Nessun contatto in rubrica.";
pub const NO_PERSONAL_CONTACTS: &str = "Non hai contatti personali.";
pub const GO_TO_PERSONAL: &str = "Vai a I miei contatti";
/// `{}`: la ricerca.
pub const NO_CONTACTS_MATCH: &str = "Nessun contatto corrisponde a «{}».";
/// La rubrica aziendale non è letta dalla pagina (§19, Ruling 1 del piano).
pub const SHARED_NOT_PUBLISHED: &str =
    "La rubrica aziendale non è pubblicata sui telefoni: chiedi all'amministratore.";

// ----------------------------------------------------------- storico ----

pub const PERIOD_7D: &str = "Ultimi 7 giorni";
pub const PERIOD_30D: &str = "Ultimi 30 giorni";
pub const PERIOD_90D: &str = "Ultimi 90 giorni";
pub const PERIOD_ALL: &str = "Tutto";
pub const DIRECTION_FILTER_ALL: &str = "Tutte";
pub const DIRECTION_FILTER_INBOUND: &str = "In entrata";
pub const DIRECTION_FILTER_OUTBOUND: &str = "In uscita";
pub const DIRECTION_FILTER_INTERNAL: &str = "Interne";
pub const OUTCOME_FILTER_ALL: &str = "Tutti gli esiti";
pub const SEARCH_HISTORY: &str = "Cerca un numero";
pub const COL_WHEN: &str = "Quando";
pub const COL_OUTCOME: &str = "Esito";
pub const HISTORY_RECEIVED: &str = "Ricevuta";
pub const HISTORY_MADE: &str = "Fatta";
pub const CALL_BACK: &str = "Richiama";
pub const NO_HISTORY: &str = "Nessuna chiamata nel periodo.";
pub const NO_HISTORY_MATCH: &str = "Nessuna chiamata corrisponde ai filtri.";

// -------------------------------------------------------- segreteria ----

pub const COL_FROM: &str = "Da";
pub const COL_RECEIVED: &str = "Ricevuto";
pub const NEW_BADGE: &str = "Nuovo";
pub const HIDDEN_NUMBER: &str = "Numero nascosto";
pub const MARK_NEW: &str = "Segna come nuovo";
pub const MARK_READ: &str = "Segna come ascoltato";
pub const DELETE: &str = "Cancella";
pub const DELETE_CONFIRM: &str = "Cancellare il messaggio? Non si potrà recuperare.";
pub const CANCEL: &str = "Annulla";
pub const MESSAGE_DELETED: &str = "Messaggio cancellato.";
pub const VOICEMAIL_OFF_TITLE: &str = "La segreteria del tuo interno non è attiva.";
pub const VOICEMAIL_OFF_DESCRIPTION: &str = "La attiva l'amministratore nella pagina dell'interno.";
pub const NO_MESSAGES: &str = "Nessun messaggio in segreteria.";

// --------------------------------------------- collegamento in tempo reale ----

/// `{}`: i secondi al nuovo tentativo.
pub const REALTIME_LOST: &str =
    "Aggiornamento in tempo reale interrotto: nuovo tentativo fra {} secondi.";
pub const TOO_MANY_WINDOWS: &str = "Hai troppe finestre della Web CTI aperte: chiudine una.";

// ------------------------------------------------------ errori (§19) ----

pub const ERR_NO_EXTENSION: &str = "Nessun interno collegato al tuo utente.";
pub const ERR_INVALID_NUMBER: &str =
    "Numero non valido: usa cifre, «*» e «#» (al più 32), con un «+» iniziale se serve.";
pub const ERR_EXTENSION_CANNOT_DIAL: &str =
    "Il tuo interno non può avviare chiamate dal centralino: chiedi all'amministratore.";
pub const ERR_DIAL_PENDING: &str =
    "C'è già una chiamata in partenza dal tuo interno: rispondi al telefono o attendi.";
pub const ERR_TOO_MANY_PENDING: &str =
    "Troppe chiamate in partenza nel centralino: riprova fra poco.";
pub const ERR_CALL_GONE: &str = "La chiamata è già terminata.";
pub const ERR_NOT_CONTROLLABLE: &str =
    "Questa chiamata non passa dal centralino: si comanda solo dal telefono.";
pub const ERR_INVALID_TRANSFER: &str = "Numero di trasferimento non valido.";
pub const ERR_PBX_DOWN: &str = "Il centralino non risponde: riprova fra poco.";
pub const ERR_INVALID_STATUS: &str = "Stato non valido.";
pub const ERR_INVALID_FILTER: &str = "Filtro non valido.";
pub const ERR_MESSAGE_GONE: &str = "Il messaggio non c'è più.";
pub const ERR_MESSAGE_MODIFIED: &str =
    "Il messaggio è cambiato nel frattempo: l'elenco è stato aggiornato.";
pub const ERR_NO_ACCESS: &str = "Non hai più accesso alla Web CTI.";

/// I 14 testi di errore del §19, nell'ordine della spec, che il backend
/// mappa (`SHARED_NOT_PUBLISHED` non è un errore: lo mostra la pagina). Sono anche in
/// `MANAGE_MESSAGES`, così `ManageError::sanitized` non li riduce al
/// messaggio generico.
pub const ERROR_TEXTS: [&str; 14] = [
    ERR_NO_EXTENSION,
    ERR_INVALID_NUMBER,
    ERR_EXTENSION_CANNOT_DIAL,
    ERR_DIAL_PENDING,
    ERR_TOO_MANY_PENDING,
    ERR_CALL_GONE,
    ERR_NOT_CONTROLLABLE,
    ERR_INVALID_TRANSFER,
    ERR_PBX_DOWN,
    ERR_INVALID_STATUS,
    ERR_INVALID_FILTER,
    ERR_MESSAGE_GONE,
    ERR_MESSAGE_MODIFIED,
    ERR_NO_ACCESS,
];

// ------------------------------------------------------ conversioni ----

/// Etichetta dello stato di un interno (`idle`, `ringing`, `busy`,
/// `offline`); `ringing` (anche mentre è occupato) vale «Squilla».
pub fn ext_status_label(status: &str, ringing: bool) -> &'static str {
    if ringing {
        return STATUS_RINGING;
    }
    match status {
        "idle" => STATUS_IDLE,
        "ringing" => STATUS_RINGING,
        "busy" => STATUS_BUSY,
        _ => STATUS_OFFLINE,
    }
}

/// Etichetta dello stato di una chiamata (`ringing`, `talking`, `held`,
/// `consulting`, `transferring`).
pub fn call_state_label(state: &str) -> &'static str {
    match state {
        "ringing" => CALL_RINGING,
        "talking" => CALL_TALKING,
        "held" => CALL_HELD,
        "consulting" => CALL_CONSULTING,
        "transferring" => CALL_TRANSFERRING,
        _ => NO_DURATION,
    }
}

/// Etichetta dell'origine dell'ultimo cambio della presenza (`phone`, `api`,
/// `panel`, `tui`, `sync`).
pub fn source_label(source: &str) -> &'static str {
    match source {
        "phone" => SOURCE_PHONE,
        "api" => SOURCE_API,
        "panel" => SOURCE_PANEL,
        "tui" => SOURCE_TUI,
        "sync" => SOURCE_SYNC,
        _ => NO_DURATION,
    }
}

/// Secondi di attesa prima del tentativo `attempt` (da 0) di riaprire il
/// WebSocket: 1, 2, 4, 8, 15, 30 e poi sempre 30. La variazione casuale di
/// ±20% la mette la pagina.
pub fn reconnect_delay_s(attempt: u32) -> u32 {
    match attempt {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 15,
        _ => 30,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_cover_every_state() {
        for (status, label) in [
            ("idle", "Libero"),
            ("busy", "Occupato"),
            ("offline", "Non raggiungibile"),
            ("ringing", "Squilla"),
        ] {
            assert_eq!(ext_status_label(status, false), label, "{status}");
        }
        // Un canale che squilla vale «Squilla» anche con l'interno occupato.
        assert_eq!(ext_status_label("busy", true), "Squilla");
        assert_eq!(ext_status_label("idle", true), "Squilla");
        for (state, label) in [
            ("ringing", "Squilla"),
            ("talking", "In conversazione"),
            ("held", "In attesa"),
            ("consulting", "In consultazione"),
            ("transferring", "Trasferimento in corso"),
        ] {
            assert_eq!(call_state_label(state), label, "{state}");
        }
        for (source, label) in [
            ("phone", "telefono"),
            ("api", "API"),
            ("panel", "pannello"),
            ("tui", "TUI"),
            ("sync", "sincronizzazione"),
        ] {
            assert_eq!(source_label(source), label, "{source}");
        }
    }

    #[test]
    fn reconnect_delays() {
        let delays: Vec<u32> = (0..7).map(reconnect_delay_s).collect();
        assert_eq!(delays, [1, 2, 4, 8, 15, 30, 30]);
        assert_eq!(reconnect_delay_s(1000), 30);
    }

    /// I testi del §19, carattere per carattere, e la loro presenza
    /// nell'elenco chiuso dei messaggi verso il browser.
    #[test]
    fn error_texts_match_spec() {
        let spec = [
            "Nessun interno collegato al tuo utente.",
            "Numero non valido: usa cifre, «*» e «#» (al più 32), con un «+» iniziale se serve.",
            "Il tuo interno non può avviare chiamate dal centralino: chiedi all'amministratore.",
            "C'è già una chiamata in partenza dal tuo interno: rispondi al telefono o attendi.",
            "Troppe chiamate in partenza nel centralino: riprova fra poco.",
            "La chiamata è già terminata.",
            "Questa chiamata non passa dal centralino: si comanda solo dal telefono.",
            "Numero di trasferimento non valido.",
            "Il centralino non risponde: riprova fra poco.",
            "Stato non valido.",
            "Filtro non valido.",
            "Il messaggio non c'è più.",
            "Il messaggio è cambiato nel frattempo: l'elenco è stato aggiornato.",
            "Non hai più accesso alla Web CTI.",
        ];
        assert_eq!(ERROR_TEXTS, spec);
        assert_eq!(
            SHARED_NOT_PUBLISHED,
            "La rubrica aziendale non è pubblicata sui telefoni: chiedi all'amministratore."
        );
        assert_eq!(PAGE_TITLE, "Il mio telefono");
        // `SHARED_NOT_PUBLISHED` non è un errore: lo mostra la pagina quando
        // `available` è falso.
        for text in spec {
            assert!(crate::server::is_manage_message(text), "{text}");
        }
    }
}
