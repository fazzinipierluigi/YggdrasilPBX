//! Testi e conversioni pure del portafoglio credenziali (Fase 5, pezzo 1,
//! spec §7 e §14), condivisi fra il pannello web, la TUI e il server.
//! Nessuna dipendenza dal server, quindi si compila anche per il browser.
//!
//! Il valore di un segreto non passa mai da qui verso il browser: le viste
//! portano solo `value_set` e l'indizio ([`hint_display`]).

// ------------------------------------------------------------ titoli ----

/// Gruppo della barra del tenant: ospita anche gli attuatori e gli
/// instradamenti dinamici dei pezzi successivi.
pub const NAV_GROUP: &str = "Automazioni";
/// Voce della barra e titolo della pagina.
pub const TITLE: &str = "Credenziali";
pub const DESCRIPTION: &str = "Segreti usati da attuatori, instradamenti dinamici e script. Il valore si scrive una volta e non si può più rileggere: si può solo sostituire.";

// ----------------------------------------------------------- colonne ----

pub const COL_NAME: &str = "Nome";
pub const COL_KIND: &str = "Tipo";
pub const COL_USERNAME: &str = "Utente";
pub const COL_HINT: &str = "Indizio";
pub const COL_VALUE_UPDATED: &str = "Valore aggiornato";

/// Cella vuota: nessun utente o nessun indizio.
pub const NONE: &str = "—";
/// Etichetta della riga il cui valore non si decifra con la chiave corrente.
pub const NOT_DECRYPTABLE: &str = "Non decifrabile";

// -------------------------------------------------------- stato vuoto ----

pub const EMPTY_TITLE: &str = "Nessuna credenziale";
pub const EMPTY_DESCRIPTION: &str =
    "Le credenziali che aggiungi compaiono qui; i loro valori non si rileggono.";
pub const LOAD_MORE: &str = "Carica altri";
/// Elenco o dettaglio con almeno un segreto che non si decifra.
pub const UNDECRYPTABLE_ALERT_TITLE: &str = "Alcune credenziali non si decifrano";
pub const UNDECRYPTABLE_ALERT: &str = "La chiave del portafoglio manca o non è quella che ha cifrato questi valori. Ripristina la chiave dal backup oppure sostituisci il valore delle credenziali segnalate.";

// ----------------------------------------------------------- azioni ----

pub const NEW_SECRET: &str = "Nuova credenziale";
pub const EDIT: &str = "Modifica";
pub const SET_VALUE: &str = "Sostituisci valore";
pub const DELETE: &str = "Elimina";
pub const CANCEL: &str = "Annulla";
pub const CREATE: &str = "Crea";
pub const SAVE: &str = "Salva";
pub const REPLACE: &str = "Sostituisci";
pub const NEW_DESCRIPTION: &str =
    "Il valore si scrive adesso e non si potrà più rileggere: si potrà solo sostituire.";
pub const EDIT_DESCRIPTION: &str =
    "Nome, descrizione e utente. Il tipo e il valore non cambiano da qui.";
pub const SET_VALUE_DESCRIPTION: &str =
    "Il nuovo valore prende il posto del vecchio, che non si potrà recuperare.";
pub const DELETE_DESCRIPTION: &str = "La credenziale sparisce e il suo valore non si può recuperare. Se qualcosa la usa, l'eliminazione è rifiutata.";

// ------------------------------------------------------------- campi ----

pub const FIELD_NAME: &str = "Nome";
pub const FIELD_NAME_HINT: &str = "Da 1 a 64 caratteri: lettere, cifre, spazio, trattino, punto e trattino basso. Unico nel tenant.";
pub const FIELD_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_KIND: &str = "Tipo";
pub const FIELD_USERNAME: &str = "Utente";
pub const FIELD_USERNAME_HINT: &str = "Visibile a chi apre la credenziale: non è un segreto.";
pub const FIELD_VALUE: &str = "Valore";
pub const FIELD_VALUE_TOKEN_HINT: &str =
    "Anche su più righe, per esempio una chiave PEM. Il valore non si potrà più rileggere.";
pub const FIELD_VALUE_BASIC_HINT: &str = "La password. Il valore non si potrà più rileggere.";
pub const FIELD_VALUE_DATABASE_HINT: &str = "L'indirizzo di connessione con le credenziali dentro (postgres://, mysql://, mssql://, mongodb://). Il valore non si potrà più rileggere.";

/// Nome del tipo nel modulo e nel filtro: `token`, `basic`, `database`.
pub const KIND_TOKEN: &str = "token";
pub const KIND_BASIC: &str = "basic";
pub const KIND_DATABASE: &str = "database";
/// Tipo predefinito del dialogo «Nuova credenziale».
pub const DEFAULT_KIND: &str = KIND_TOKEN;

/// Tipi scelti nel modulo: codice e nome italiano.
pub const KINDS: [(&str, &str); 3] = [
    (KIND_TOKEN, "Token"),
    (KIND_BASIC, "Utente e password"),
    (KIND_DATABASE, "Database"),
];

/// Nome italiano di un tipo; il codice stesso se è sconosciuto.
pub fn kind_label(kind: &str) -> String {
    KINDS
        .iter()
        .find(|(code, _)| *code == kind)
        .map_or_else(|| kind.to_string(), |(_, label)| (*label).to_string())
}

/// Il tipo ammette un utente visibile (`basic`).
pub fn has_username(kind: &str) -> bool {
    kind == KIND_BASIC
}

/// Il valore del tipo ammette più righe (`token`).
pub fn is_multiline(kind: &str) -> bool {
    kind == KIND_TOKEN
}

/// Suggerimento sotto il campo del valore per il tipo.
pub fn value_hint_text(kind: &str) -> &'static str {
    match kind {
        KIND_BASIC => FIELD_VALUE_BASIC_HINT,
        KIND_DATABASE => FIELD_VALUE_DATABASE_HINT,
        _ => FIELD_VALUE_TOKEN_HINT,
    }
}

/// Indizio come lo mostra la tabella: `…abcd` o «—» se vuoto. L'indizio di
/// una stringa di connessione (`postgres://…@db`) si mostra com'è.
pub fn hint_display(hint: &str) -> String {
    if hint.is_empty() {
        NONE.to_string()
    } else if hint.contains("://") {
        hint.to_string()
    } else {
        format!("…{hint}")
    }
}

// ------------------------------------------------------------ esiti ----

pub const CREATED_DONE: &str = "Credenziale creata.";
pub const SAVED_DONE: &str = "Credenziale salvata.";
pub const VALUE_REPLACED_DONE: &str = "Valore sostituito.";
pub const DELETED_DONE: &str = "Credenziale eliminata.";

// ----------------------------------------------------------- errori ----

pub const NOT_FOUND: &str = "Credenziale non trovata";
pub const INVALID_NAME: &str = "Nome non valido: da 1 a 64 caratteri fra lettere, cifre, spazio, trattino, punto e trattino basso";
pub const INVALID_DESCRIPTION: &str = "La descrizione è di al più 500 caratteri";
pub const INVALID_USERNAME: &str =
    "Utente non valido: al più 256 caratteri, e solo per il tipo Utente e password";
pub const INVALID_VALUE: &str =
    "Valore non valido: da 1 a 8192 byte, senza caratteri di controllo (a capo solo nei token)";
pub const INVALID_KIND: &str = "Tipo non valido: scegli Token, Utente e password o Database";
/// Nome già usato (409 `conflict`).
pub const DUPLICATE_NAME: &str = "Esiste già una credenziale con questo nome.";
/// Limite per tenant (409 `limit_reached`).
pub const LIMIT_REACHED: &str = "Al massimo 500 credenziali per tenant.";
/// Chiave del portafoglio mancante (503 `vault_unavailable`).
pub const VAULT_UNAVAILABLE: &str = "Chiave del portafoglio mancante: ripristinala dal backup.";
/// Credenziale usata (409 `in_use`): il messaggio sta sopra l'elenco di chi
/// la usa (`ManageError::users`, una voce per riga, mai nel testo: i nomi
/// possono avere spazi).
pub const IN_USE: &str = "La credenziale è usata da altri elementi: toglila prima da lì.";
/// Intestazione dell'elenco di chi usa la credenziale.
pub const IN_USE_LIST: &str = "Usata da";

/// Chi usa un segreto come voce dell'elenco: «Attuatore 600 Cancello»,
/// «Instradamento dinamico cattivi_pagatori», «Script crm_moroso». Un
/// tipo che il pannello non conosce lascia il codice.
pub fn usage_label(kind: &str, name: &str) -> String {
    match kind {
        "actuator" => format!("Attuatore {name}"),
        "dynamic_route" => crate::dynamic_routes::usage_label(name),
        "script" => format!("{} {name}", crate::scripts::STEP_LABEL),
        other => format!("{other} {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_have_italian_labels() {
        assert_eq!(kind_label("token"), "Token");
        assert_eq!(kind_label("basic"), "Utente e password");
        assert_eq!(kind_label("database"), "Database");
        assert_eq!(kind_label("altro"), "altro");
    }

    #[test]
    fn usage_labels_name_the_kind() {
        assert_eq!(
            usage_label("actuator", "600 Cancello"),
            "Attuatore 600 Cancello"
        );
        assert_eq!(
            usage_label("dynamic_route", "f5c_moroso"),
            "Instradamento dinamico f5c_moroso"
        );
        assert_eq!(usage_label("script", "crm_moroso"), "Script crm_moroso");
        assert_eq!(usage_label("altro", "x"), "altro x");
    }

    #[test]
    fn hint_shows_dots_or_dash() {
        assert_eq!(hint_display(""), "—");
        assert_eq!(hint_display("abcd"), "…abcd");
        assert_eq!(hint_display("postgres://…@db"), "postgres://…@db");
    }

    #[test]
    fn only_basic_has_username_and_only_token_is_multiline() {
        assert!(has_username("basic"));
        assert!(!has_username("token"));
        assert!(is_multiline("token"));
        assert!(!is_multiline("database"));
    }

    #[test]
    fn value_hint_text_follows_kind() {
        assert_eq!(value_hint_text("basic"), FIELD_VALUE_BASIC_HINT);
        assert_eq!(value_hint_text("database"), FIELD_VALUE_DATABASE_HINT);
        assert_eq!(value_hint_text("token"), FIELD_VALUE_TOKEN_HINT);
    }
}
