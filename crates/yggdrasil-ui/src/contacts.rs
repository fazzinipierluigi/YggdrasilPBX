//! Testi, etichette e tipi condivisi della rubrica del tenant (Fase 3,
//! pezzo 6), per il pannello web, la TUI e il server. Nessuna dipendenza dal
//! server: si compila anche per il browser, quindi i tipi qui sono copie dei
//! valori serde del dominio (`yggdrasil_telephony::contacts`): il server e la
//! TUI li convertono con [`NumberType::from_value`] e
//! [`CallerNameMode::from_value`].

use serde::{Deserialize, Serialize};

// ------------------------------------------------------------ limiti ----

/// Numeri al massimo per contatto.
pub const MAX_NUMBERS: usize = 8;
/// Contatti al massimo per tenant.
pub const MAX_CONTACTS: u64 = 20_000;
/// Contatti per pagina dell'elenco.
pub const PAGE_SIZE: u64 = 50;
/// Caratteri al massimo della ricerca.
pub const MAX_QUERY_CHARS: usize = 100;
/// Byte al massimo del file importato.
pub const MAX_IMPORT_BYTES: u64 = 5 * 1024 * 1024;
/// Contatti al massimo di una cancellazione multipla.
pub const MAX_DELETE_IDS: usize = 1000;
/// Attesa della ricerca dopo l'ultimo tasto, in millisecondi.
pub const SEARCH_DELAY_MS: u32 = 300;

// ------------------------------------------------------------- tipi ----

/// Tipo di un numero del contatto (valori serde del dominio).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NumberType {
    Ufficio,
    Cellulare,
    Casa,
    Fax,
    Altro,
}

impl NumberType {
    /// Tutti i tipi, nell'ordine dei menu e delle colonne del CSV.
    pub const ALL: [NumberType; 5] = [
        NumberType::Ufficio,
        NumberType::Cellulare,
        NumberType::Casa,
        NumberType::Fax,
        NumberType::Altro,
    ];

    /// Il valore serde (`ufficio`, `cellulare`, …).
    pub const fn value(self) -> &'static str {
        match self {
            NumberType::Ufficio => "ufficio",
            NumberType::Cellulare => "cellulare",
            NumberType::Casa => "casa",
            NumberType::Fax => "fax",
            NumberType::Altro => "altro",
        }
    }

    /// Il tipo di un valore serde.
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.value() == value)
    }
}

/// Etichetta di un tipo di numero.
pub fn number_type_label(kind: NumberType) -> &'static str {
    match kind {
        NumberType::Ufficio => "Ufficio",
        NumberType::Cellulare => "Cellulare",
        NumberType::Casa => "Casa",
        NumberType::Fax => "Fax",
        NumberType::Altro => "Altro",
    }
}

/// Quando il nome della rubrica sostituisce quello del provider (valori serde
/// del dominio).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerNameMode {
    #[default]
    Sempre,
    SeManca,
    Mai,
}

impl CallerNameMode {
    pub const ALL: [CallerNameMode; 3] = [
        CallerNameMode::Sempre,
        CallerNameMode::SeManca,
        CallerNameMode::Mai,
    ];

    /// Il valore serde (`sempre`, `se_manca`, `mai`).
    pub const fn value(self) -> &'static str {
        match self {
            CallerNameMode::Sempre => "sempre",
            CallerNameMode::SeManca => "se_manca",
            CallerNameMode::Mai => "mai",
        }
    }

    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.value() == value)
    }
}

/// Etichetta e spiegazione del modo del nome del chiamante.
pub fn caller_name_label(mode: CallerNameMode) -> (&'static str, &'static str) {
    match mode {
        CallerNameMode::Sempre => (
            "Sempre dalla rubrica",
            "Se il numero di chi chiama è in rubrica, il telefono mostra il nome della rubrica al posto di quello mandato dal provider.",
        ),
        CallerNameMode::SeManca => (
            "Solo se il provider non lo manda",
            "Il nome della rubrica compare solo quando il provider non manda un nome, o manda soltanto il numero.",
        ),
        CallerNameMode::Mai => (
            "Mai",
            "Il telefono mostra sempre il nome del provider. La rubrica resta comunque nel registro delle chiamate.",
        ),
    }
}

/// Modo dell'importazione (valori del parametro `mode` della REST).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    Aggiungi,
    Sostituisci,
}

impl ImportMode {
    pub const fn value(self) -> &'static str {
        match self {
            ImportMode::Aggiungi => "aggiungi",
            ImportMode::Sostituisci => "sostituisci",
        }
    }

    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "aggiungi" => Some(ImportMode::Aggiungi),
            "sostituisci" => Some(ImportMode::Sostituisci),
            _ => None,
        }
    }
}

// ------------------------------------------------------------ titoli ----

pub const PAGE_TITLE: &str = "Rubrica";
pub const PAGE_DESCRIPTION: &str =
    "I contatti condivisi del tenant: il nome compare sul telefono e nel registro delle chiamate.";
pub const TAB_CONTACTS: &str = "Contatti";
pub const TAB_IMPORT_EXPORT: &str = "Importa ed esporta";
pub const TAB_SETTINGS: &str = "Impostazioni";
pub const NEW_CONTACT: &str = "Nuovo contatto";
pub const EDIT_CONTACT: &str = "Contatto";

// ----------------------------------------------------------- elenco ----

pub const SEARCH_LABEL: &str = "Cerca";
pub const SEARCH_PLACEHOLDER: &str = "Cerca per nome, azienda, email o numero";
pub const COLUMN_NAME: &str = "Nome";
pub const COLUMN_COMPANY: &str = "Azienda";
pub const COLUMN_NUMBERS: &str = "Numeri";
pub const COLUMN_EMAIL: &str = "Email";
pub const NO_CONTACTS: &str = "La rubrica è vuota: aggiungi un contatto o importa un file";
pub const NO_RESULTS: &str = "Nessun contatto corrisponde alla ricerca";
pub const READING: &str = "Lettura in corso…";
pub const DELETE_SELECTED: &str = "Cancella selezionati";
pub const NO_SELECTION: &str = "Nessun contatto selezionato";
pub const SELECT_ALL: &str = "Seleziona tutti i contatti della pagina";
pub const PREVIOUS_PAGE: &str = "Pagina precedente";
pub const NEXT_PAGE: &str = "Pagina successiva";

/// Contatti trovati, sotto l'elenco.
pub fn total_text(total: u64) -> String {
    match total {
        0 => "Nessun contatto".to_string(),
        1 => "1 contatto".to_string(),
        n => format!("{n} contatti"),
    }
}

/// Posizione nell'elenco (`page` parte da 0).
pub fn page_text(page: u64, page_size: u64, total: u64) -> String {
    if total == 0 {
        return String::new();
    }
    let first = page * page_size + 1;
    let last = ((page + 1) * page_size).min(total);
    format!("{first}-{last} di {total}")
}

/// Domanda dell'AlertDialog della cancellazione multipla.
pub fn delete_selected_question(count: usize) -> String {
    if count == 1 {
        "Cancellare il contatto selezionato?".to_string()
    } else {
        format!("Cancellare i {count} contatti selezionati?")
    }
}

/// Spiegazione dell'AlertDialog della cancellazione.
pub const DELETE_DESCRIPTION: &str = "I contatti si tolgono dalla rubrica. I record già scritti nel registro delle chiamate non cambiano.";

// ------------------------------------------------------------- form ----

pub const FIRST_NAME: &str = "Nome";
pub const LAST_NAME: &str = "Cognome";
pub const COMPANY: &str = "Azienda";
pub const EMAIL: &str = "Email";
pub const NOTES: &str = "Note";
pub const NUMBERS: &str = "Numeri";
pub const NUMBER: &str = "Numero";
pub const NUMBER_TYPE: &str = "Tipo";
pub const NUMBER_PLACEHOLDER: &str = "+39 06 1234567";
pub const ADD_NUMBER: &str = "Aggiungi numero";
pub const REMOVE_NUMBER: &str = "Togli";
pub const NUMBERS_HINT: &str = "Fino a 8 numeri. Un + facoltativo all'inizio e da 2 a 20 cifre; spazi, trattini e parentesi si ignorano.";
pub const NAME_HINT: &str = "Serve almeno uno fra nome, cognome e azienda.";
pub const SAVE: &str = "Salva";
pub const CANCEL: &str = "Annulla";
pub const DELETE_CONTACT: &str = "Cancella";
pub const BACK_TO_LIST: &str = "Torna alla rubrica";
pub const DETAILS_CARD: &str = "Dati del contatto";
pub const NUMBERS_CARD: &str = "Numeri di telefono";
pub const NOTES_HIDDEN_NOTE: &str =
    "Email e note si vedono solo con il permesso di lettura della rubrica.";

/// Sotto il salvataggio, quando un numero è già di altri contatti.
pub const DUPLICATES_NOTE: &str =
    "Contatto salvato. Alcuni numeri sono già in rubrica anche in questi contatti:";

/// Domanda dell'AlertDialog della cancellazione di un contatto.
pub fn delete_contact_question(label: &str) -> String {
    format!("Cancellare {label}?")
}

// ------------------------------------------------- importa ed esporta ----

pub const IMPORT_CARD: &str = "Importa";
pub const EXPORT_CARD: &str = "Esporta";
pub const IMPORT_FILE: &str = "File CSV";
pub const IMPORT_FILE_HINT: &str = "CSV con la riga d'intestazione (Nome, Cognome, Azienda, Email, Ufficio, Cellulare, Casa, Fax, Altro, Note), separatore ; , o tabulazione, al massimo 5 MiB. Una colonna ID aggiorna i contatti esistenti.";
pub const IMPORT_MODE_LABEL: &str = "Modo";
pub const IMPORT_MODE_ADD: &str = "Aggiungi";
pub const IMPORT_MODE_ADD_HINT: &str =
    "I contatti del file si aggiungono; quelli con un ID già in rubrica si aggiornano.";
pub const IMPORT_MODE_REPLACE: &str = "Sostituisci la rubrica";
pub const IMPORT_MODE_REPLACE_HINT: &str =
    "I contatti che non sono nel file si tolgono dalla rubrica.";
pub const PREVIEW: &str = "Anteprima";
pub const IMPORT: &str = "Importa";
pub const EXPORT: &str = "Esporta";
pub const EXPORT_HINT: &str = "Scarica la rubrica in un file CSV (UTF-8, separatore ;). Con una ricerca nell'elenco si esportano solo i contatti trovati.";
/// Cartella delle esportazioni della TUI: il servizio scrive il file in
/// `<CONTACTS_EXPORT_DIR>/<slug>/` (cartelle `0700` create da lui, file
/// `0600`).
pub const CONTACTS_EXPORT_DIR: &str = "/var/lib/yggdrasil/exports";
/// Errore unico della TUI quando il file di esportazione non si scrive: la
/// cartella non si può creare o scrivere, o al suo posto c'è un collegamento.
pub const EXPORT_UNAVAILABLE: &str = "Impossibile scrivere il file: controlla che /var/lib/yggdrasil/exports sia una cartella dell'utente yggdrasil, senza collegamenti.";
/// Giorni dopo i quali il giro notturno cancella un file esportato.
pub const EXPORT_RETENTION_DAYS: u64 = 7;
/// Avviso della TUI sotto la cartella dell'esportazione.
pub const EXPORT_RETENTION_HINT: &str =
    "Il file contiene email e note: copialo altrove, dopo 7 giorni si cancella da solo.";
pub const PREVIEW_FIRST: &str =
    "Fai prima l'anteprima del file: l'importazione si abilita senza errori.";
pub const NO_FILE: &str = "Scegli prima un file";
pub const SENDING: &str = "Invio in corso…";
pub const REPLACE_CONFIRM: &str = "Sostituire la rubrica?";
pub const REPLACE_CONFIRM_DESCRIPTION: &str = "I contatti che non sono nel file saranno tolti dalla rubrica. L'operazione non si può annullare.";
pub const REPLACE_CONFIRM_ACTION: &str = "Sostituisci";
pub const PREVIEW_DONE: &str = "Anteprima: nulla è stato scritto";
pub const PREVIEW_ERRORS: &str = "Il file ha errori: correggili e riprova, nulla è stato scritto";
pub const ERRORS_TITLE: &str = "Errori del file";
pub const WARNINGS_TITLE: &str = "Avvisi";
pub const COLUMN_ROW: &str = "Riga";
pub const COLUMN_FIELD: &str = "Colonna";
pub const COLUMN_PROBLEM: &str = "Problema";
pub const IMPORT_DONE: &str = "Importazione completata";
pub const IMPORT_FAILED: &str = "Importazione non riuscita, riprova";
pub const UPLOAD_EXPIRED: &str = "Sessione scaduta o permesso mancante";
pub const UPLOAD_TOO_LARGE: &str = "Il file supera i 5 MiB";

/// Riepilogo di un'importazione o di un'anteprima.
pub fn report_text(created: u64, updated: u64, deleted: u64) -> String {
    let mut text = format!("{created} nuovi, {updated} aggiornati");
    if deleted > 0 {
        text.push_str(&format!(", {deleted} tolti"));
    }
    text
}

/// Errori oltre quelli elencati.
pub fn more_errors_text(more: u64) -> String {
    format!("… e altri {more} errori")
}

/// Dice quanti contatti toglie la sostituzione (anteprima già fatta).
pub fn replace_removes_text(deleted: u64) -> String {
    match deleted {
        0 => "Nessun contatto sarà tolto.".to_string(),
        1 => "Sarà tolto 1 contatto dalla rubrica.".to_string(),
        n => format!("Saranno tolti {n} contatti dalla rubrica."),
    }
}

/// Errore del file scelto prima dell'invio (peso).
pub fn import_file_error(size: u64) -> Option<&'static str> {
    (size > MAX_IMPORT_BYTES).then_some(UPLOAD_TOO_LARGE)
}

// ------------------------------------------------------ impostazioni ----

pub const CALLER_NAME_LABEL: &str = "Nome del chiamante";
pub const CALLER_NAME_HINT: &str = "Vale per le chiamate in entrata. Il nome non cambia i numeri e non arriva a chi ha la rubrica vuota.";
pub const LOOKUP_CARD: &str = "Ricerca del nome";
pub const LOOKUP_ACTIVE: &str = "Attiva";
pub const LOOKUP_INACTIVE: &str = "Non attiva";
pub const LOOKUP_INACTIVE_HINT: &str =
    "Il servizio che cerca il nome non è in ascolto: il nome non arriva ai telefoni.";
pub const LOOKUP_HITS: &str = "Trovati";
pub const LOOKUP_MISSES: &str = "Non trovati";
pub const LOOKUP_REFUSED: &str = "Rifiutati";
pub const LOOKUP_ERRORS: &str = "Errori";
pub const LOOKUP_LAST: &str = "Ultima ricerca riuscita";
pub const LOOKUP_NEVER: &str = "Mai";
pub const LOOKUP_STATS_HINT: &str =
    "I contatori ripartono a ogni avvio del server e contano le ricerche di tutti i tenant.";
pub const LOOKUP_TEST_CARD: &str = "Prova un numero";
pub const LOOKUP_TEST_LABEL: &str = "Numero";
pub const LOOKUP_TEST_PLACEHOLDER: &str = "+39 06 1234567";
pub const LOOKUP_TEST_BUTTON: &str = "Prova";
pub const LOOKUP_TEST_NAME: &str = "Nome mostrato";
pub const LOOKUP_TEST_MATCH: &str = "Contatto trovato";
pub const LOOKUP_TEST_NONE: &str = "Nessun contatto con questo numero";
pub const LOOKUP_TEST_NO_NAME: &str =
    "Il numero è in rubrica ma il nome non si può mostrare sul telefono";
pub const LOOKUP_TEST_KEYS: &str = "Chiavi cercate";
pub const SETTINGS_SAVED: &str = "Impostazioni della rubrica salvate";
pub const CONTACT_SAVED: &str = "Contatto salvato";
pub const CONTACT_DELETED: &str = "Contatto cancellato";

/// Esito della cancellazione multipla (toast).
pub fn deleted_text(count: u64) -> String {
    match count {
        0 => "Nessun contatto cancellato".to_string(),
        1 => "1 contatto cancellato".to_string(),
        n => format!("{n} contatti cancellati"),
    }
}

// ----------------------------------------------------- registro ----

/// Titolo del link al contatto nel registro delle chiamate.
pub const CDR_CONTACT_LINK: &str = "Apri il contatto";

// ------------------------------------------- messaggi dal server ----
//
// Ogni testo che un 422 o una riga dell'importazione porta al browser, uguale
// a quello del dominio (`yggdrasil_telephony::contacts`, che cita il campo e
// mai il valore). Tutti in `MANAGE_MESSAGES`.

/// Nessuno fra nome, cognome e azienda.
pub const NAME_REQUIRED: &str = "Serve un nome, un cognome o un'azienda";
pub const FIELD_TOO_LONG_100: &str = "Il campo {} supera i 100 caratteri";
pub const FIELD_TOO_LONG_150: &str = "Il campo {} supera i 150 caratteri";
pub const FIELD_TOO_LONG_254: &str = "Il campo {} supera i 254 caratteri";
pub const FIELD_TOO_LONG_2000: &str = "Il campo {} supera i 2000 caratteri";
pub const FIELD_BAD_CHARS: &str = "Il campo {} contiene caratteri non ammessi";
pub const INVALID_CONTACT_EMAIL: &str = "L'email non è un indirizzo valido";
pub const TOO_MANY_NUMBERS: &str = "Al massimo 8 numeri per contatto";
pub const INVALID_CONTACT_NUMBER: &str = "Un numero ammette solo un + iniziale e da 2 a 20 cifre";
pub const DUPLICATE_CONTACT_NUMBER: &str = "Lo stesso numero compare due volte nel contatto";
pub const CONTACTS_FULL: &str = "Rubrica piena: al massimo 20000 contatti";
pub const QUERY_TOO_LONG: &str = "La ricerca può avere al massimo 100 caratteri";
pub const PAGE_OUT_OF_RANGE: &str = "Pagina fuori intervallo";
pub const TOO_MANY_IDS: &str = "Al massimo 1000 contatti per cancellazione";
pub const INVALID_CONTACT_ID: &str = "Identificativo non valido";
pub const INVALID_NUMBER_TYPE: &str = "Tipo di numero non valido: sceglierne uno dell'elenco";
pub const INVALID_CALLER_NAME: &str = "Modo del nome non valido: sceglierne uno dell'elenco";
pub const INVALID_FORM_PAYLOAD: &str = "Il modulo del contatto non è valido: ricaricare la pagina";
// Righe e avvisi dell'importazione.
pub const FILE_TOO_BIG: &str = "Il file supera i 5 MiB";
pub const FILE_EMPTY: &str = "Il file non contiene contatti";
pub const FILE_NO_COLUMNS: &str = "L'intestazione non ha colonne riconosciute";
pub const FILE_UNREADABLE: &str = "Il file non è un CSV leggibile";
pub const FILE_TOO_MANY_ROWS: &str = "Il file supera le 20000 righe di contatti";
pub const COLUMN_REPEATED: &str = "La colonna {} è ripetuta nell'intestazione";
pub const ROW_TOO_WIDE: &str = "La riga ha più colonne dell'intestazione";
pub const ID_INVALID: &str = "L'ID non è valido";
pub const ID_REPEATED: &str = "L'ID è ripetuto nel file";
pub const ID_UNKNOWN: &str = "L'ID non corrisponde a nessun contatto";
pub const UNKNOWN_COLUMN: &str = "Colonna sconosciuta ignorata: {}";
/// Avviso di colonna sconosciuta quando il nome non è un parametro ammesso.
pub const UNKNOWN_COLUMN_ANY: &str = "Colonna sconosciuta ignorata";
pub const NOT_UTF8: &str = "Il file non è UTF-8: letto come Windows-1252";

/// Ogni messaggio del dominio che il browser può ricevere.
pub const MESSAGES: &[&str] = &[
    NAME_REQUIRED,
    FIELD_TOO_LONG_100,
    FIELD_TOO_LONG_150,
    FIELD_TOO_LONG_254,
    FIELD_TOO_LONG_2000,
    FIELD_BAD_CHARS,
    INVALID_CONTACT_EMAIL,
    TOO_MANY_NUMBERS,
    INVALID_CONTACT_NUMBER,
    DUPLICATE_CONTACT_NUMBER,
    CONTACTS_FULL,
    QUERY_TOO_LONG,
    PAGE_OUT_OF_RANGE,
    TOO_MANY_IDS,
    INVALID_CONTACT_ID,
    INVALID_NUMBER_TYPE,
    INVALID_CALLER_NAME,
    INVALID_FORM_PAYLOAD,
    FILE_TOO_BIG,
    FILE_EMPTY,
    FILE_NO_COLUMNS,
    FILE_UNREADABLE,
    FILE_TOO_MANY_ROWS,
    COLUMN_REPEATED,
    ROW_TOO_WIDE,
    ID_INVALID,
    ID_REPEATED,
    ID_UNKNOWN,
    UNKNOWN_COLUMN,
    UNKNOWN_COLUMN_ANY,
    NOT_UTF8,
];

/// Il testo di una riga o di un avviso dell'importazione se è uno di quelli
/// noti (anche con il parametro di un modello), altrimenti `None`.
/// L'avviso di una colonna con un nome che non è un parametro ammesso
/// diventa [`UNKNOWN_COLUMN_ANY`].
pub fn known_row_message(message: &str, is_known: impl Fn(&str) -> bool) -> Option<String> {
    if is_known(message) {
        return Some(message.to_string());
    }
    message
        .starts_with("Colonna sconosciuta ignorata: ")
        .then(|| UNKNOWN_COLUMN_ANY.to_string())
}
