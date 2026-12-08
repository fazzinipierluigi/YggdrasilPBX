//! Testi e limiti dei contatti personali dell'utente (Fase 3, pezzo 7), per
//! il pannello web e il server. Campi, tipi di numero e colonne del CSV sono
//! quelli della rubrica condivisa ([`crate::contacts`]): qui solo ciò che è
//! diverso. Nessuna dipendenza dal server, quindi si compila anche per il
//! browser.
//!
//! La TUI non ha operazioni sui contatti personali: i testi del legame
//! utente-interno sono in [`crate::extensions`].

// ------------------------------------------------------------ limiti ----

/// Contatti al massimo per utente.
pub const MAX_PERSONAL_CONTACTS: u64 = 2000;
/// Byte al massimo del file importato (1 MiB).
pub const MAX_PERSONAL_IMPORT_BYTES: u64 = 1024 * 1024;
/// Righe di contatti al massimo del file importato.
pub const MAX_PERSONAL_IMPORT_ROWS: u64 = 2000;

// ------------------------------------------------------------ titoli ----

pub const PAGE_TITLE: &str = "I miei contatti";
pub const PAGE_DESCRIPTION: &str =
    "I tuoi contatti: li vedi solo tu e danno il nome alle chiamate dirette al tuo interno.";
/// Gruppo della barra, in fondo a quelli del tenant.
pub const NAV_GROUP: &str = "Personale";
pub const NEW_CONTACT: &str = "Nuovo contatto personale";
pub const BACK_TO_LIST: &str = "Torna ai miei contatti";
pub const TAB_CONTACTS: &str = "Contatti";
pub const TAB_IMPORT_EXPORT: &str = "Importa ed esporta";

// -------------------------------------------------- interno e nome ----

pub const YOUR_EXTENSION: &str = "Il tuo interno";
pub const NO_EXTENSION: &str = "Nessun interno collegato: chiedi all'amministratore";
pub const EXTENSION_NUMBER: &str = "Interno";
pub const CALLER_NAME_SWITCH: &str = "Usa i miei contatti per il nome del chiamante";
pub const CALLER_NAME_HELP: &str = "Vale solo per le chiamate dirette al tuo interno: il telefono mostra il nome del tuo contatto al posto di quello del provider.";
pub const CALLER_NAME_NO_EXTENSION: &str =
    "Serve un interno collegato: finché non c'è, la scelta non ha effetto.";
pub const CALLER_NAME_SAVED: &str = "Scelta salvata";
// ------------------------------------------- rubrica sul telefono ----
//
// Fase 3, pezzo 8: la scelta personale «Mostra i miei contatti sul
// telefono» (spenta di predefinito) e l'ultimo scaricamento (spec §8.2 e
// §8.6).

/// Titolo della scheda della pagina.
pub const PHONE_DIRECTORY_TITLE: &str = "I miei contatti sul telefono";
pub const PHONE_DIRECTORY_SWITCH: &str = "Mostra i miei contatti sul telefono";
pub const PHONE_DIRECTORY_HELP: &str = "I tuoi contatti compaiono sui telefoni del tuo interno. Chi gestisce i telefoni del centralino può tecnicamente scaricare la rubrica di un telefono: accendi solo se ti va bene.";
/// Etichetta dell'ultimo scaricamento: «Ultimo scaricamento sul telefono:
/// 7 dicembre 2026, 10:42 UTC da 192.0.2.10».
pub const PHONE_DIRECTORY_LAST: &str = "Ultimo scaricamento sul telefono";
pub const PHONE_DIRECTORY_NEVER: &str = "Nessun telefono ha ancora scaricato i tuoi contatti.";
pub const PHONE_DIRECTORY_SAVED: &str = "Scelta salvata";
/// Badge della scelta che non può valere.
pub const PHONE_DIRECTORY_UNAVAILABLE: &str = "Non disponibile";
pub const PHONE_DIRECTORY_NO_EXTENSION: &str =
    "Serve un interno collegato: chiedi all'amministratore.";
pub const PHONE_DIRECTORY_HOT_DESK: &str = "Il tuo interno è una postazione condivisa: i contatti personali non vanno mai sui telefoni delle postazioni.";
pub const PHONE_DIRECTORY_TENANT_OFF: &str =
    "Il centralino non manda i contatti personali ai telefoni.";

/// Motivi per cui la scelta non può valere (`PersonalMeView::
/// phone_directory_unavailable`) e il loro testo.
pub const PHONE_DIRECTORY_REASONS: [(&str, &str); 3] = [
    ("senza_interno", PHONE_DIRECTORY_NO_EXTENSION),
    ("postazione", PHONE_DIRECTORY_HOT_DESK),
    ("spenti", PHONE_DIRECTORY_TENANT_OFF),
];

/// Testo del motivo; il valore stesso se sconosciuto.
pub fn phone_directory_reason(value: &str) -> String {
    crate::security::label_of(&PHONE_DIRECTORY_REASONS, value)
}

/// «Ultimo scaricamento sul telefono: {quando} da {ip}».
pub fn phone_directory_last_text(when: &str, ip: &str) -> String {
    format!("{PHONE_DIRECTORY_LAST}: {when} da {ip}")
}

pub const PRIVACY_NOTE: &str = "Questi contatti li vedi solo tu. Il nome di un contatto può comparire sui telefoni che ricevono la chiamata dal tuo interno.";

// ----------------------------------------------------------- elenco ----

pub const NO_CONTACTS: &str = "Non hai ancora contatti personali: aggiungine uno o importa un file";
pub const DELETE_ALL: &str = "Cancella tutti i miei contatti";
pub const DELETE_ALL_DESCRIPTION: &str =
    "I contatti si cancellano per sempre. L'operazione non si può annullare.";
pub const DELETE_ALL_ACTION: &str = "Cancella tutto";
pub const DELETE_DESCRIPTION: &str = "I contatti si tolgono dai tuoi contatti personali.";

/// Domanda dell'AlertDialog di «Cancella tutti i miei contatti».
pub fn delete_all_confirm(count: u64) -> String {
    match count {
        0 => "Non hai contatti da cancellare.".to_string(),
        1 => "Cancellare il tuo unico contatto?".to_string(),
        n => format!("Cancellare tutti i tuoi {n} contatti?"),
    }
}

/// Esito di «Cancella tutti i miei contatti» (toast).
pub fn delete_all_done(count: u64) -> String {
    match count {
        0 => "Nessun contatto da cancellare".to_string(),
        1 => "1 contatto cancellato".to_string(),
        n => format!("{n} contatti cancellati"),
    }
}

/// Contatti usati sul totale ammesso, sotto l'elenco.
pub fn usage_text(count: u64) -> String {
    format!("{count} di {MAX_PERSONAL_CONTACTS} contatti")
}

pub const CONTACT_SAVED: &str = "Contatto salvato";
pub const CONTACT_DELETED: &str = "Contatto cancellato";

// ------------------------------------------------- importa ed esporta ----

pub const IMPORT_FILE_HINT: &str = "CSV con la riga d'intestazione (Nome, Cognome, Azienda, Email, Ufficio, Cellulare, Casa, Fax, Altro, Note), separatore ; , o tabulazione, al massimo 1 MiB e 2000 righe. Una colonna ID aggiorna i tuoi contatti esistenti.";
pub const IMPORT_MODE_ADD_HINT: &str =
    "I contatti del file si aggiungono; quelli con un ID già tuo si aggiornano.";
pub const IMPORT_MODE_REPLACE_HINT: &str =
    "I contatti che non sono nel file si tolgono dai tuoi contatti.";
pub const EXPORT_HINT: &str = "Scarica i tuoi contatti in un file CSV (UTF-8, separatore ;). Con una ricerca nell'elenco si esportano solo i contatti trovati.";
pub const REPLACE_CONFIRM: &str = "Sostituire i tuoi contatti?";
pub const REPLACE_CONFIRM_DESCRIPTION: &str = "I contatti che non sono nel file saranno tolti dai tuoi contatti. L'operazione non si può annullare.";
pub const UPLOAD_TOO_LARGE: &str = "Il file supera 1 MiB";

/// Dice quanti contatti toglie la sostituzione (anteprima già fatta).
pub fn replace_removes_text(deleted: u64) -> String {
    match deleted {
        0 => "Nessun contatto sarà tolto.".to_string(),
        1 => "Sarà tolto 1 tuo contatto.".to_string(),
        n => format!("Saranno tolti {n} tuoi contatti."),
    }
}

/// Errore del file scelto prima dell'invio (peso).
pub fn import_file_error(size: u64) -> Option<&'static str> {
    (size > MAX_PERSONAL_IMPORT_BYTES).then_some(UPLOAD_TOO_LARGE)
}

// ------------------------------------------- messaggi dal server ----
//
// Testi del dominio che il browser può ricevere in più rispetto a quelli di
// [`crate::contacts::MESSAGES`], uguali a quelli di
// `yggdrasil_telephony::contacts` e dei servizi. Tutti in `MANAGE_MESSAGES`.

/// Contatti personali al massimo.
pub const LIMIT_REACHED: &str = "Contatti personali pieni: al massimo 2000 contatti";
/// File personale oltre il limite di peso.
pub const FILE_TOO_BIG: &str = "Il file supera 1 MiB";
/// File personale oltre il limite di righe.
pub const FILE_TOO_MANY_ROWS: &str = "Il file supera le 2000 righe di contatti";

/// Ogni messaggio del dominio personale che il browser può ricevere.
pub const MESSAGES: &[&str] = &[LIMIT_REACHED, FILE_TOO_BIG, FILE_TOO_MANY_ROWS];
