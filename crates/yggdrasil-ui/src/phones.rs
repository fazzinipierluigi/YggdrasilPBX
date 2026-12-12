//! Testi, etichette e validazioni dei telefoni e del provisioning (Fase 3,
//! pezzi 1 e 2: tasti programmabili, modelli dei tasti, linee in più e
//! impostazioni), condivisi fra il pannello web, la TUI e il server. Nessuna
//! dipendenza dal server: si compila anche per il browser.
//!
//! Il catalogo dei modelli non è copiato qui: la UI lo riceve dal server
//! (`server::phones::phone_models`). [`parse_mac`] accetta le stesse forme
//! di `Mac::parse`.

// ------------------------------------------------------------ titoli ----

/// Titolo della pagina dei telefoni del tenant.
pub const PAGE_TITLE: &str = "Telefoni";
/// Titolo della pagina di piattaforma del provisioning.
pub const PLATFORM_TITLE: &str = "Provisioning";
/// Schede della pagina dei telefoni.
pub const TAB_PHONES: &str = "Telefoni";
pub const TAB_UNKNOWN: &str = "Sconosciuti";
pub const TAB_SETTINGS: &str = "Impostazioni";
pub const TAB_TEMPLATES: &str = "Modelli dei tasti";
/// Scheda dei tasti nella pagina del telefono.
pub const TAB_KEYS: &str = "Tasti";

// ------------------------------------------------------------- testi ----

/// La piattaforma non ha ancora impostato l'URL pubblico (o l'host SIP).
pub const NOT_CONFIGURED: &str = "Il provisioning non è ancora configurato dalla piattaforma";

/// Conferma della rotazione dell'URL: spiega il periodo di grazia.
pub const ROTATE_CONFIRM: &str = "Viene creato un URL nuovo per il provisioning. Il vecchio URL resta valido ancora 7 giorni, così i telefoni già configurati continuano a scaricare la configurazione mentre aggiorni l'opzione 66 del DHCP o l'URL scritto nei telefoni. Dopo i 7 giorni il vecchio URL smette di funzionare.";

/// Opzione della rotazione: niente periodo di grazia.
pub const ROTATE_IMMEDIATE: &str = "Disattiva subito il vecchio URL";

/// Avviso dell'opzione immediata.
pub const ROTATE_IMMEDIATE_WARNING: &str = "Con questa opzione i telefoni che usano ancora il vecchio URL non scaricano più la configurazione finché non ricevono quello nuovo.";

/// Avviso (rosso) prima di attivare l'HTTP in chiaro sulla piattaforma.
pub const PLAIN_HTTP_WARNING: &str = "Con l'HTTP in chiaro la configurazione dei telefoni, password SIP comprese, viaggia leggibile da chiunque si trovi sul percorso di rete. Attivalo solo se i telefoni non supportano HTTPS e solo su reti fidate.";

/// Come collegare un telefono all'URL del provisioning.
pub const HOW_TO_CONNECT: &str = "Per collegare un telefono hai due strade: imposta l'opzione 66 del DHCP con questo URL, così ogni telefono della rete lo trova da solo all'accensione, oppure scrivi l'URL nella pagina di auto provisioning del telefono. Il telefono deve essere già nell'elenco: quelli che chiedono la configurazione senza esserci compaiono nella scheda Sconosciuti.";

/// URL copiato negli appunti.
pub const URL_COPIED: &str = "URL copiato";
/// Testo del pulsante di copia.
pub const COPY: &str = "Copia";
/// Telefono senza interno assegnato.
pub const NO_EXTENSION: &str = "Nessun interno";
/// Telefono che non ha mai scaricato la configurazione (colonna).
pub const NEVER: &str = "Mai";
/// Elenco vuoto dei telefoni.
pub const NO_PHONES: &str =
    "Nessun telefono: aggiungine uno o collega un telefono all'URL del provisioning";
/// Elenco vuoto degli sconosciuti.
pub const NO_UNKNOWN: &str = "Nessun telefono sconosciuto negli ultimi 7 giorni";
/// Esiti delle operazioni (toast).
pub const PHONE_SAVED: &str = "Telefono salvato";
pub const PHONE_DELETED: &str = "Telefono eliminato";
pub const UNKNOWN_DELETED: &str = "Telefono sconosciuto tolto dall'elenco";
pub const SETTINGS_SAVED: &str = "Impostazioni del provisioning salvate";
pub const URL_ROTATED: &str = "Nuovo URL del provisioning creato";
pub const PLATFORM_SAVED: &str = "Provisioning della piattaforma salvato";
/// Dati in arrivo dal server.
pub const READING: &str = "Lettura in corso…";
/// Tasto che conferma l'HTTP in chiaro.
pub const ALLOW_PLAIN_HTTP: &str = "consenti";

/// Domanda della conferma di eliminazione di un telefono (MAC già
/// formattato).
pub fn delete_phone_question(mac: &str) -> String {
    format!("Eliminare il telefono {mac}?")
}

/// Domanda della conferma che toglie uno sconosciuto dall'elenco (MAC già
/// formattato).
pub fn remove_unknown_question(mac: &str) -> String {
    format!("Togliere {mac} dall'elenco?")
}

// --------------------------------------------------------- etichette ----

pub const MAC_LABEL: &str = "Indirizzo MAC";
pub const VENDOR_LABEL: &str = "Produttore";
pub const MODEL_LABEL: &str = "Modello";
pub const EXTENSION_LABEL: &str = "Interno";
pub const TRANSPORT_LABEL: &str = "Trasporto";
pub const LABEL_LABEL: &str = "Etichetta";
pub const LAST_FETCH_LABEL: &str = "Ultimo scaricamento";
pub const LAST_REFUSED_LABEL: &str = "Ultima richiesta rifiutata";
pub const PREVIEW_LABEL: &str = "Anteprima della configurazione";
/// Anteprima del telefono per chi ha solo `Phones: Lettura` con un file
/// personalizzato attivo: il file generato, senza il template (Ruling 14).
pub const PREVIEW_WITHOUT_TEMPLATE: &str = "File personalizzato attivo: l'anteprima con il template richiede il permesso Scrittura sui telefoni";
pub const URL_LABEL: &str = "URL del provisioning";
pub const PREVIOUS_UNTIL_LABEL: &str = "Il vecchio URL vale fino al";
pub const SIP_HOST_LABEL: &str = "Host SIP";
pub const RESYNC_LABEL: &str = "Risincronizzazione (minuti)";
pub const LANGUAGE_LABEL: &str = "Lingua dei telefoni";
pub const NETWORKS_LABEL: &str = "Reti ammesse";
pub const PUBLIC_URL_LABEL: &str = "URL pubblico";
pub const PLAIN_HTTP_LABEL: &str = "Consenti l'HTTP in chiaro";
pub const IP_LABEL: &str = "IP";
pub const USER_AGENT_LABEL: &str = "User-Agent";
pub const FIRST_SEEN_LABEL: &str = "Visto la prima volta";
pub const LAST_SEEN_LABEL: &str = "Visto l'ultima volta";
pub const COUNT_LABEL: &str = "Richieste";
/// Marca di un interno con postazione (hot desk) nel select.
pub const DESK_MARK: &str = "postazione";

/// Produttori: valore (serde del dominio) ed etichetta.
pub const VENDORS: [(&str, &str); 6] = [
    ("yealink", "Yealink"),
    ("snom", "Snom"),
    ("grandstream", "Grandstream"),
    ("fanvil", "Fanvil"),
    ("poly", "Poly"),
    ("gigaset", "Gigaset"),
];

/// Trasporti SIP: valore ed etichetta.
pub const TRANSPORTS: [(&str, &str); 3] = [("udp", "UDP"), ("tcp", "TCP"), ("tls", TRANSPORT_TLS)];
/// Trasporto cifrato di un telefono (valore serde `tls`).
pub const TRANSPORT_TLS: &str = "TLS";

/// Linee effettive nel dettaglio del telefono (SIP cifrato): trasporto,
/// porta e SRTP che il file scrive per ogni linea con un interno.
pub const EFFECTIVE_LINES_LABEL: &str = "Linee effettive";
pub const LINE_LABEL: &str = "Linea";
pub const LINE_PORT_LABEL: &str = "Porta";
pub const LINE_SRTP_LABEL: &str = "SRTP";
/// Livelli SRTP di una linea: valore (serde di `SrtpView`) ed etichetta.
pub const SRTP_LEVELS: [(&str, &str); 3] = [
    ("off", "Spento"),
    ("optional", "Facoltativo"),
    ("mandatory", "Obbligatorio"),
];
/// Motivi dell'ultimo rifiuto: valore (serde di `RefusedReason`) ed
/// etichetta.
pub const REFUSED_REASONS: [(&str, &str); 3] = [
    ("plain_http", "HTTP in chiaro non ammesso"),
    (
        "secure_config_over_http",
        "Configurazione cifrata richiesta in HTTP in chiaro",
    ),
    (
        "secure_config_over_tftp",
        "Configurazione cifrata richiesta in TFTP",
    ),
];

/// Motivo dell'ultimo rifiuto dal suo valore serde; il valore stesso se
/// sconosciuto.
pub fn refused_reason_label(value: &str) -> String {
    label_of(&REFUSED_REASONS, value)
}

/// Lingue dei telefoni: valore ed etichetta.
pub const LANGUAGES: [(&str, &str); 2] = [("it", "Italiano"), ("en", "Inglese")];

/// Schema dell'ultimo scaricamento: valore ed etichetta.
pub const SCHEMES: [(&str, &str); 3] = [
    ("https", "HTTPS"),
    ("http", "HTTP in chiaro"),
    ("tftp", "TFTP"),
];

/// Avvisi della pagina del telefono: valore (serde di `PhoneWarning`, per
/// i tasti il `type` di `KeyWarning`) ed etichetta, nell'ordine in cui il
/// servizio li dà. Il testo con la posizione dei tasti: [`key_warning_text`].
pub const WARNINGS: [(&str, &str); 14] = [
    ("provisioning_spento", WARNING_PROVISIONING_OFF),
    ("scaricato_in_http", WARNING_FETCHED_OVER_HTTP),
    ("fuori_reti_ammesse", WARNING_OUTSIDE_NETWORKS),
    ("mai_scaricato", WARNING_NEVER_FETCHED),
    ("tasto_orfano", WARNING_ORPHAN_KEY),
    ("linea_senza_interno", WARNING_LINE_WITHOUT_EXTENSION),
    ("modulo_non_montato", WARNING_MODULE_NOT_MOUNTED),
    ("codice_coda_senza_code", WARNING_QUEUE_CODE_WITHOUT_QUEUES),
    ("file_personalizzato_non_valido", WARNING_TEMPLATE_INVALID),
    ("firmware_mancante", WARNING_FIRMWARE_MISSING),
    ("cifrato_rifiutato_in_chiaro", WARNING_SECURE_REFUSED),
    ("certificato_non_copre_host", WARNING_CERT_HOST_MISMATCH),
    ("rubrica_tagliata", DIRECTORY_TRUNCATED_WARNING),
    ("rubrica_mai_scaricata", DIRECTORY_NEVER_WARNING),
];
/// Il file cifrato del telefono è stato chiesto in HTTP in chiaro e rifiutato.
pub const WARNING_SECURE_REFUSED: &str = "Il telefono ha chiesto la configurazione cifrata in HTTP in chiaro e il server l'ha rifiutata: serve un URL di provisioning in HTTPS";
/// Nessun SAN del certificato attivo copre l'host SIP di una linea TLS.
pub const WARNING_CERT_HOST_MISMATCH: &str = "Il certificato del SIP cifrato non copre l'host SIP del telefono: il telefono rifiuterà il server. Usa un host elencato nei nomi del certificato";
pub const WARNING_PROVISIONING_OFF: &str =
    "Il provisioning è spento: la piattaforma non ha impostato l'URL pubblico o manca l'host SIP";
pub const WARNING_FETCHED_OVER_HTTP: &str = "L'ultima configurazione è stata scaricata in HTTP in chiaro: la password SIP è passata leggibile";
pub const WARNING_OUTSIDE_NETWORKS: &str = "L'ultimo scaricamento viene da un IP fuori dalle «Reti ammesse» dell'interno: il telefono non potrà registrarsi";
pub const WARNING_NEVER_FETCHED: &str = "Il telefono non ha ancora scaricato la configurazione";
/// Il file personalizzato del modello non funziona per il telefono: riceve
/// il file generato (spec §8.7). Nessun dettaglio: la sorgente si vede solo
/// con `Phones: Scrittura`.
pub const WARNING_TEMPLATE_INVALID: &str = "Il file personalizzato del modello non funziona per questo telefono: riceve il file generato da YggdrasilPBX";
/// La versione desiderata del firmware non è nella libreria.
pub const WARNING_FIRMWARE_MISSING: &str =
    "La versione del firmware scelta non è nella libreria: il telefono non riceve firmware";

/// Testo dell'avviso `firmware_mancante` con la versione: «La versione
/// 96.86.0.70 del firmware…».
pub fn firmware_missing_text(version: &str) -> String {
    format!(
        "La versione {version} del firmware scelta non è nella libreria: il telefono non riceve firmware"
    )
}

/// Etichetta di un valore di una delle tabelle sopra; il valore stesso se
/// sconosciuto.
pub fn label_of(table: &[(&str, &str)], value: &str) -> String {
    crate::security::label_of(table, value)
}

/// Testo di un avviso dal suo valore serde; il valore stesso se sconosciuto.
pub fn warning_label(value: &str) -> String {
    label_of(&WARNINGS, value)
}

// ------------------------------------------- tasti e impostazioni ----
//
// Fase 3, pezzo 2: tasti programmabili, modelli dei tasti del tenant, linee
// in più, moduli di espansione e impostazioni dei telefoni. I valori sono
// quelli serde del dominio (`yggdrasil_telephony::provisioning`).

/// Radio Group della scheda «Tasti»: i tasti seguono il modello del tenant.
pub const KEYS_INHERIT: &str = "Come il modello del tenant";
/// Radio Group della scheda «Tasti»: tasti propri del telefono.
pub const KEYS_CUSTOM: &str = "Tasti propri";
/// Copia i tasti del modello del tenant nei tasti propri del telefono.
pub const KEYS_COPY_TEMPLATE: &str = "Personalizza partendo dal modello";
/// Mostra anche le posizioni senza tasto nell'editor.
pub const SHOW_ALL_POSITIONS: &str = "Mostra tutte le posizioni";
/// Torna a mostrare solo le posizioni con un tasto.
pub const SHOW_USED_POSITIONS: &str = "Mostra solo i tasti configurati";

/// Modo dei tasti del telefono: valore (serde di `KeysMode`) ed etichetta.
pub const KEYS_MODES: [(&str, &str); 2] = [("inherit", KEYS_INHERIT), ("custom", KEYS_CUSTOM)];

/// Origine dei tasti nel dettaglio del telefono: valore (serde di
/// `KeysSource`) ed etichetta.
pub const KEYS_SOURCES: [(&str, &str); 3] = [
    ("template", "Modello dei tasti del tenant"),
    ("custom", "Tasti propri del telefono"),
    ("none", "Nessun tasto gestito"),
];

/// Tipi di tasto: valore (serde di `KeyKind`) ed etichetta.
pub const KEY_KINDS: [(&str, &str); 6] = [
    ("line", "Linea"),
    ("blf", "BLF interno"),
    ("park", "Parcheggio"),
    ("speed_dial", "Chiamata rapida"),
    ("service", "Codice di servizio"),
    ("directory", KEY_DIRECTORY),
];
/// Posizione senza tasto (primo valore del Select del tipo, valore vuoto).
pub const KEY_EMPTY: &str = "Nessun tasto";

/// Azioni dei tasti effettivi (quelli che il file scrive): valore (serde di
/// `KeyAction`) ed etichetta.
pub const KEY_ACTIONS: [(&str, &str); 4] = [
    ("line", "Linea"),
    ("blf", "BLF"),
    ("speed_dial", "Chiamata rapida"),
    ("directory", KEY_DIRECTORY),
];

/// Codici di servizio: valore (serde di `ServiceCode`), numero da comporre
/// ed etichetta predefinita del tasto (le stesse del dominio).
///
/// Il tasto «Non disturbare» compone `*76` seguito dal numero della linea 1
/// (spec della Fase 4, pezzo 6, §8.2): la sua spia è il non disturbare
/// dell'interno.
pub const SERVICE_CODES: [(&str, &str, &str); 6] = [
    ("hotdesk_login", "*11", "Accedi postazione"),
    ("hotdesk_logout", "*12", "Esci postazione"),
    ("queue_toggle", "*45", "Code"),
    ("queue_pause", "*46", "Pausa code"),
    ("voicemail", "*97", "Segreteria"),
    ("dnd", "*76", "Non disturbare"),
];

/// Formato dell'ora: valore (serde di `TimeFormat`) ed etichetta. Il valore
/// vuoto è [`NOT_MANAGED`].
pub const TIME_FORMATS: [(&str, &str); 2] = [("h24", "24 ore"), ("h12", "12 ore")];

/// Suonerie: valore (serde di `Ringtone`) ed etichetta.
pub const RINGTONES: [(&str, &str); 6] = [
    ("default", "Quella del telefono"),
    ("ring1", "Suoneria 1"),
    ("ring2", "Suoneria 2"),
    ("ring3", "Suoneria 3"),
    ("ring4", "Suoneria 4"),
    ("ring5", "Suoneria 5"),
];

/// Override del telefono non impostato (valore vuoto dei Select).
pub const INHERIT_FROM_TENANT: &str = "Come il tenant";
/// Formato dell'ora non scritto nel file: il telefono tiene il suo.
pub const NOT_MANAGED: &str = "Non gestito";
/// Linea di una base DECT: «Portatile N».
pub const HANDSET: &str = "Portatile";
/// Linea di un telefono fisso: «Linea N».
pub const LINE: &str = "Linea";

pub const POSITION_LABEL: &str = "Posizione";
pub const KEY_KIND_LABEL: &str = "Tipo";
pub const KEY_VALUE_LABEL: &str = "Valore";
pub const KEY_LABEL_LABEL: &str = "Etichetta del tasto";
pub const KEY_LINE_LABEL: &str = "Linea";
pub const KEY_EXTENSION_LABEL: &str = "Interno";
pub const KEY_SLOT_LABEL: &str = "Slot di parcheggio";
pub const KEY_NUMBER_LABEL: &str = "Numero";
pub const KEY_SERVICE_LABEL: &str = "Codice di servizio";
pub const KEYS_MODE_LABEL: &str = "Tasti del telefono";
pub const KEYS_SOURCE_LABEL: &str = "Origine dei tasti";
pub const EFFECTIVE_KEYS_LABEL: &str = "Tasti scritti nel file";
pub const KEYS_COUNT_LABEL: &str = "Tasti configurati";
pub const TEMPLATE_PHONES_LABEL: &str = "Telefoni che lo usano";
pub const MODEL_LINES_LABEL: &str = "Linee";
pub const MODEL_KEYS_LABEL: &str = "Tasti";
pub const EXTRA_LINES_LABEL: &str = "Linee in più";
pub const EXPANSION_LABEL: &str = "Moduli di espansione";
pub const OVERRIDES_LABEL: &str = "Impostazioni del telefono";
pub const EFFECTIVE_LABEL: &str = "Impostazioni effettive";
pub const TIMEZONE_LABEL: &str = "Fuso orario dei telefoni";
pub const PHONE_TIMEZONE_LABEL: &str = "Fuso orario";
pub const PHONE_LANGUAGE_LABEL: &str = "Lingua";
pub const TIME_FORMAT_LABEL: &str = "Formato dell'ora";
pub const RINGTONE_LABEL: &str = "Suoneria";
pub const WARNINGS_LABEL: &str = "Avvisi";

/// Esiti delle operazioni sui tasti (toast).
pub const KEYS_SAVED: &str = "Tasti del telefono salvati";
pub const TEMPLATE_SAVED: &str = "Modello dei tasti salvato";
pub const TEMPLATE_DELETED: &str = "Modello dei tasti eliminato";
/// Nessun tasto configurato (editor e tabella dei tasti effettivi).
pub const NO_KEYS: &str = "Nessun tasto configurato";
/// Nessun modello fisso nel catalogo per la scheda «Modelli dei tasti».
pub const NO_TEMPLATES: &str = "Nessun modello di telefono con tasti programmabili";
/// Una base DECT non ha tasti: la scheda «Tasti» lo dice.
pub const DECT_NO_KEYS: &str =
    "Una base DECT non ha tasti programmabili: i tasti si scelgono sul portatile";
/// Origine `none`: il file non scrive tasti.
pub const KEYS_NOT_MANAGED: &str =
    "Nessun tasto gestito: il file non scrive tasti e il telefono tiene quelli che ha";
/// Le posizioni 1…N del telefono che accettano un tasto «linea».
pub const LINE_KEYS_NOTE: &str =
    "Su questo modello un tasto «Linea» è ammesso solo nelle prime posizioni del telefono";

/// Scheda dei dati nella pagina del telefono (accanto a «Tasti»).
pub const TAB_PHONE: &str = "Telefono";
/// Pulsante che aggiunge una riga alle linee in più.
pub const ADD_LINE: &str = "Aggiungi una linea";
/// Primo valore dei Select del valore di un tasto.
pub const CHOOSE: &str = "Scegli…";
pub const SAVE_KEYS: &str = "Salva i tasti";
pub const SAVE_TEMPLATE: &str = "Salva il modello dei tasti";
pub const DELETE_TEMPLATE: &str = "Elimina il modello dei tasti";
pub const EDIT_TEMPLATE: &str = "Modifica";
/// Titolo dell'editor del modello dei tasti («Modello dei tasti: Yealink T54W»).
pub fn template_title(model: &str) -> String {
    format!("Modello dei tasti: {model}")
}
pub const TEMPLATES_DESCRIPTION: &str = "Un modello dei tasti per ogni modello di telefono fisso: i telefoni di quel modello che seguono il modello del tenant ricevono questi tasti al prossimo scaricamento.";
pub const TEMPLATE_EDITOR_DESCRIPTION: &str = "Una riga per posizione del telefono e dei moduli di espansione; le righe senza tipo restano vuote nel file.";
pub const TEMPLATE_DELETE_DESCRIPTION: &str = "I telefoni di questo modello che seguono il modello del tenant restano senza tasti gestiti: il file non ne scrive.";
pub const TEMPLATE_NOT_FOUND: &str =
    "Modello inesistente: i modelli dei tasti valgono solo per i telefoni fissi del catalogo.";
pub const KEYS_INHERIT_HINT: &str =
    "Il telefono riceve i tasti del modello dei tasti del tenant per il suo modello.";
pub const KEYS_CUSTOM_HINT: &str =
    "Il telefono ha tasti suoi, che non cambiano quando cambia il modello del tenant.";
pub const KEYS_COPY_HINT: &str =
    "Copia i tasti del modello del tenant nei tasti propri del telefono, da modificare poi qui.";
pub const EFFECTIVE_KEYS_DESCRIPTION: &str = "I tasti che il file del telefono scrive davvero, con le etichette predefinite al posto di quelle vuote.";
pub const EXTRA_LINES_HINT: &str = "Un interno per linea; «Nessun interno» toglie la linea.";
pub const EXPANSION_HINT: &str = "Quanti moduli sono montati sul telefono.";
pub const OVERRIDES_DESCRIPTION: &str = "Valori di questo telefono al posto di quelli del tenant.";
pub const TIMEZONE_HINT: &str = "Vuoto: il fuso orario del tenant.";
pub const TIME_FORMAT_HINT: &str =
    "«Non gestito»: il file non scrive il formato e ogni telefono tiene il suo.";
pub const RINGTONE_HINT: &str = "Le basi DECT e i Grandstream non la ricevono.";

/// Limiti dei produttori sulle impostazioni (spec §8.4, prova del Task 1).
pub const GRANDSTREAM_NO_RINGTONE: &str =
    "I Grandstream non hanno suonerie numerate: la suoneria scelta non viene scritta nel loro file";
pub const FANVIL_NO_TIMEZONE: &str =
    "I Fanvil non ricevono il fuso orario dal provisioning: si imposta sul telefono";
pub const GIGASET_NO_LANGUAGE: &str =
    "I Gigaset non ricevono la lingua dal provisioning: si imposta sulla base";
pub const DECT_NO_RINGTONE: &str = "Le basi DECT ignorano la suoneria: si sceglie sul portatile";

/// Note sulle impostazioni che il produttore (o una base DECT) non scrive
/// nel file, da mostrare accanto alle impostazioni del telefono.
pub fn settings_notes(vendor: &str, dect: bool) -> Vec<&'static str> {
    let mut notes = Vec::new();
    match vendor {
        "grandstream" => notes.push(GRANDSTREAM_NO_RINGTONE),
        "fanvil" => notes.push(FANVIL_NO_TIMEZONE),
        "gigaset" => notes.push(GIGASET_NO_LANGUAGE),
        _ => {}
    }
    if dect {
        notes.push(DECT_NO_RINGTONE);
    }
    notes
}

/// Domanda della conferma di eliminazione del modello dei tasti di un
/// modello di telefono.
pub fn delete_template_question(model: &str) -> String {
    format!(
        "Eliminare il modello dei tasti del {model}? I telefoni che lo seguono restano senza tasti gestiti"
    )
}

/// Posizione di un tasto: «Tasto 5» sul telefono (`module` 0), «Modulo 1,
/// tasto 12» su un modulo di espansione.
pub fn position_label(module: u8, index: u16) -> String {
    if module == 0 {
        format!("Tasto {index}")
    } else {
        format!("Modulo {module}, tasto {index}")
    }
}

/// Nome della linea `line` (da 1): «Portatile N» per una base DECT,
/// altrimenti «Linea N».
pub fn line_label(dect: bool, line: u8) -> String {
    format!("{} {line}", if dect { HANDSET } else { LINE })
}

/// Etichetta di un codice di servizio con il numero: «Segreteria (*97)»;
/// il valore stesso se sconosciuto.
pub fn service_code_label(value: &str) -> String {
    SERVICE_CODES
        .iter()
        .find(|(v, _, _)| *v == value)
        .map_or_else(
            || value.to_string(),
            |(_, code, label)| format!("{label} ({code})"),
        )
}

/// Etichetta del formato dell'ora; [`NOT_MANAGED`] per il valore vuoto.
pub fn time_format_label(value: &str) -> String {
    if value.is_empty() {
        NOT_MANAGED.to_string()
    } else {
        label_of(&TIME_FORMATS, value)
    }
}

// ------------------------------------------------- avvisi dei tasti ----

pub const WARNING_ORPHAN_KEY: &str = "Tasto saltato: non viene scritto nel file";
pub const WARNING_LINE_WITHOUT_EXTENSION: &str =
    "Tasto «Linea» su una linea senza interno: non viene scritto nel file";
pub const WARNING_MODULE_NOT_MOUNTED: &str =
    "Tasti su un modulo di espansione non montato: non vengono scritti nel file";
pub const WARNING_QUEUE_CODE_WITHOUT_QUEUES: &str =
    "Codice delle code senza code nel tenant: il tasto c'è ma non fa nulla";

/// Testo di un avviso dei tasti con la sua posizione (`type` serde di
/// `KeyWarning` e i suoi campi): «Tasto 5: tasto saltato (interno
/// cancellato)». Il tipo stesso se sconosciuto.
pub fn key_warning_text(
    kind: &str,
    module: Option<u8>,
    index: Option<u16>,
    line: Option<u8>,
    reason: Option<&str>,
) -> String {
    let at = |text: &str| match index {
        Some(index) => format!("{}: {text}", position_label(module.unwrap_or(0), index)),
        None => text.to_string(),
    };
    match kind {
        "tasto_orfano" => {
            let text = match reason.filter(|r| !r.is_empty()) {
                Some(reason) => format!("{WARNING_ORPHAN_KEY} ({reason})"),
                None => WARNING_ORPHAN_KEY.to_string(),
            };
            at(&text)
        }
        "linea_senza_interno" => match line {
            Some(line) => at(&format!("{WARNING_LINE_WITHOUT_EXTENSION} (linea {line})")),
            None => at(WARNING_LINE_WITHOUT_EXTENSION),
        },
        "modulo_non_montato" => match module {
            Some(module) => format!("Modulo {module}: {WARNING_MODULE_NOT_MOUNTED}"),
            None => WARNING_MODULE_NOT_MOUNTED.to_string(),
        },
        "codice_coda_senza_code" => at(WARNING_QUEUE_CODE_WITHOUT_QUEUES),
        other => other.to_string(),
    }
}

/// Etichetta di un tasto: al massimo 20 caratteri (senza gli spazi ai
/// bordi), nessun carattere di controllo. Vuota: `None` (l'etichetta
/// predefinita del tipo).
pub fn validate_key_label(text: &str) -> Result<Option<String>, &'static str> {
    let label = text.trim();
    if label.chars().any(char::is_control) || label.chars().count() > MAX_KEY_LABEL {
        return Err(INVALID_KEY_LABEL);
    }
    Ok((!label.is_empty()).then(|| label.to_string()))
}

/// Numero di una chiamata rapida: da 1 a 32 caratteri fra cifre, `*`, `#`
/// e `+` (senza gli spazi ai bordi).
pub fn validate_speed_dial(text: &str) -> Result<String, &'static str> {
    let number = text.trim();
    let valid = (1..=32).contains(&number.len())
        && number
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b'#' | b'+'));
    valid.then(|| number.to_string()).ok_or(INVALID_SPEED_DIAL)
}

/// Moduli di espansione montati: da 0 a `max` (quelli del modello).
pub fn validate_expansion_modules(text: &str, max: u8) -> Result<u8, &'static str> {
    text.trim()
        .parse::<u8>()
        .ok()
        .filter(|modules| *modules <= max)
        .ok_or(INVALID_EXPANSION)
}

/// Lunghezza massima dell'etichetta di un tasto (`MAX_LABEL` del dominio).
pub const MAX_KEY_LABEL: usize = 20;

// ------------------------------------- file personalizzati e firmware ----
//
// Fase 3, pezzo 3: file personalizzati (template) per modello e firmware.
// I valori sono quelli serde del dominio e della REST (`extra`, `replace`,
// `platform`, `off`, `version`, `aggiornato`, `da_aggiornare`,
// `sconosciuto`).

/// Schede nuove della pagina dei telefoni.
pub const TAB_FILES: &str = "File personalizzati";
pub const TAB_FIRMWARE: &str = "Firmware";

/// Modi del file personalizzato.
pub const MODE_EXTRA: &str = "Aggiunte";
pub const MODE_REPLACE: &str = "File intero";
/// Modo del file personalizzato: valore (serde di `TemplateMode`) ed
/// etichetta.
pub const FILE_MODES: [(&str, &str); 2] = [("extra", MODE_EXTRA), ("replace", MODE_REPLACE)];
/// Modello senza file personalizzato: riceve il file generato.
pub const MODE_GENERATED: &str = "File generato";

/// Spiegazione del modo «Aggiunte» per il produttore (valore serde): dove
/// finisce il frammento e se può cambiare una chiave già scritta (Task 1,
/// V7: per Fanvil e Poly serve il «File intero»).
pub fn insertion_point(vendor: &str) -> &'static str {
    match vendor {
        "yealink" => {
            "Le aggiunte vanno in fondo al file .cfg: nei file Yealink vince l'ultima riga di una chiave, quindi un'aggiunta può anche cambiare una chiave già scritta da YggdrasilPBX."
        }
        "snom" => {
            "Le aggiunte vanno prima di </phone-settings>: un elemento ripetuto più avanti vince sul precedente, quindi un'aggiunta può anche cambiare un valore già scritto."
        }
        "grandstream" => {
            "Le aggiunte vanno prima di </config>: un parametro ripetuto più avanti vince sul precedente, quindi un'aggiunta può anche cambiare un valore già scritto."
        }
        "gigaset" => {
            "Le aggiunte vanno prima di </nvm>: un parametro ripetuto più avanti vince sul precedente, quindi un'aggiunta può anche cambiare un valore già scritto."
        }
        "fanvil" => {
            "Le aggiunte vanno prima di </sysConf>, ma i Fanvil non ammettono di ripetere una chiave già scritta nel file: le aggiunte servono solo per chiavi nuove. Per cambiare una chiave che YggdrasilPBX scrive già usa «File intero»."
        }
        "poly" => {
            "Le aggiunte vanno prima di </polycomConfig> nel file <mac>-yggdrasil.cfg, ma i Poly non ammettono di ripetere una chiave già scritta: le aggiunte servono solo per chiavi nuove. Per cambiare una chiave che YggdrasilPBX scrive già usa «File intero»."
        }
        _ => "",
    }
}

/// Spiegazione del modo «File intero».
pub const REPLACE_HINT: &str = "L'uscita del template è il file intero che riceve il telefono. «Parti dal file generato» scrive {{ generated }}, il file di YggdrasilPBX, da completare o da sostituire.";
/// Mette `{{ generated }}` nella sorgente con il modo «File intero».
pub const START_FROM_GENERATED: &str = "Parti dal file generato";
/// Sorgente scritta da «Parti dal file generato».
pub const GENERATED_SOURCE: &str = "{{ generated }}";
/// Toglie il file personalizzato: i telefoni ricevono il file generato.
pub const RESET_TEMPLATE: &str = "Ripristina il predefinito";
/// Spiegazione della conferma di «Ripristina il predefinito».
pub const RESET_TEMPLATE_DESCRIPTION: &str = "Dalla prossima richiesta i telefoni di questo modello ricevono il file generato da YggdrasilPBX. La sorgente del template viene cancellata.";

/// Domanda della conferma di «Ripristina il predefinito» («Yealink T54W»).
pub fn reset_template_question(model: &str) -> String {
    format!("Tornare al file generato per il {model}?")
}

/// Titolo dell'editor («File personalizzato: Yealink T54W»).
pub fn file_editor_title(model: &str) -> String {
    format!("File personalizzato: {model}")
}

/// Variabili del template (spec §8.3): nome ed elenco del contenuto, in
/// sola lettura.
pub const VARIABLES_LABEL: &str = "Variabili";
pub const VARIABLES: [(&str, &str); 15] = [
    ("phone.mac", "MAC in 12 cifre minuscole (805ec0aa1601)"),
    ("phone.mac_colon", "MAC con i due punti, minuscolo"),
    (
        "phone.vendor, phone.model, phone.family",
        "Produttore, modello e famiglia dal catalogo",
    ),
    ("phone.label", "Etichetta del telefono, o testo vuoto"),
    ("phone.expansion_modules", "Moduli di espansione montati"),
    (
        "lines",
        "Elenco ordinato per linea: line, number, display_name, username, password, transport (udp, tcp, tls)",
    ),
    (
        "lines[i].port, lines[i].srtp",
        "Porta SIP effettiva della linea (5060, 5061 con TLS) e livello SRTP: off, optional o mandatory",
    ),
    ("sip.host, sip.port", "Registrar dei telefoni"),
    (
        "provisioning.url",
        "URL di provisioning del tenant, con il token",
    ),
    (
        "provisioning.resync_min",
        "Minuti fra due risincronizzazioni",
    ),
    (
        "settings.language, settings.timezone, settings.time_format, settings.ringtone",
        "Impostazioni effettive del telefono; time_format può essere none",
    ),
    (
        "keys",
        "Tasti risolti: module, index, action (line, blf, speed_dial), value (numero o linea), label; elenco vuoto senza tasti gestiti",
    ),
    ("firmware", "none, oppure version, url, sha256, file_name"),
    ("tenant.slug, tenant.name", "Slug e nome del tenant"),
    (
        "generated",
        "Il file generato da YggdrasilPBX, come testo; non passa dall'escape",
    ),
];
/// Escape per formato (spec §8.4) e il caso di un a capo unito a
/// `generated`.
pub const ESCAPE_HELP: &str = "Ogni {{ … }} passa dall'escape del formato: nei file .cfg via gli a capo e i caratteri di controllo, nei file XML via i caratteri di controllo e l'escape di & < > \" '. Solo generated e il filtro |safe saltano l'escape: un a capo unito a generated (per esempio {{ (generated ~ \"\\n\")|safe }}) ha bisogno di |safe, altrimenti l'escape lo toglie. I blocchi {% autoescape %} sono rifiutati. Con |safe il testo arriva al telefono così com'è.";
/// Il motore non ha l'ora corrente: anteprime stabili.
pub const VARIABLES_NOTE: &str = "Nessuna variabile ha l'ora corrente: lo stesso telefono riceve sempre lo stesso file. Niente include, import, extends né macro.";

pub const MODE_LABEL: &str = "Modo";
pub const SOURCE_LABEL: &str = "Sorgente del template";
pub const UPDATED_LABEL: &str = "Modificato";
pub const PHONES_COUNT_LABEL: &str = "Telefoni";
/// Badge della riga con un errore su un telefono vero.
pub const ERROR_BADGE: &str = "Errore";
/// Badge della pagina del telefono con un file personalizzato.
pub const FILE_TEMPLATE_BADGE: &str = "File personalizzato";
/// Select dell'anteprima: il profilo d'esempio del modello.
pub const SAMPLE_PHONE: &str = "Telefono di esempio";
pub const PREVIEW_FOR_LABEL: &str = "Anteprima per";
pub const PREVIEW_BUTTON: &str = "Anteprima";
/// Pulsante dell'anteprima mentre aspetta la risposta.
pub const PREVIEWING: &str = "Anteprima…";
/// Pulsante di salvataggio mentre aspetta la risposta.
pub const SAVING: &str = "Salvataggio…";
/// Chiude un dialogo senza fare nulla.
pub const CANCEL: &str = "Annulla";
/// Titolo dell'editor per un modello fuori catalogo.
pub const MODEL_MISSING_TITLE: &str = "Modello inesistente";

/// Errore della sorgente con la riga: «Riga 3: …» (senza riga, il
/// messaggio).
pub fn line_error_text(line: Option<u32>, message: &str) -> String {
    match line {
        Some(line) => format!("Riga {line}: {message}"),
        None => message.to_string(),
    }
}
pub const SAVE_FILE: &str = "Salva";
pub const EDIT_FILE: &str = "Modifica";
/// Titolo dell'Alert con gli errori della sorgente.
pub const TEMPLATE_ERRORS_TITLE: &str = "Il template non è valido";
/// Titolo dell'Alert con gli avvisi del salvataggio.
pub const TEMPLATE_WARNINGS_TITLE: &str = "Salvato, con avvisi";
/// Titolo dell'Alert dell'ultimo errore su un telefono vero.
pub const LAST_ERROR_TITLE: &str = "Ultimo errore su un telefono";
/// Anteprima con password e token mascherati.
pub const PREVIEW_MASKED_NOTE: &str =
    "Anteprima con le password e il token mascherati: il telefono riceve i valori veri.";
/// Esiti (toast).
pub const FILE_SAVED: &str = "File personalizzato salvato";
pub const FILE_RESET: &str = "Ripristinato il file generato";
pub const FIRMWARE_CHOICE_SAVED: &str = "Scelta del firmware salvata";
/// Elenchi vuoti.
pub const NO_FILES: &str =
    "Nessun modello in uso e nessun file personalizzato: aggiungi prima un telefono";
pub const NO_FIRMWARE_ROWS: &str = "Nessun modello con firmware: la piattaforma non ha ancora caricato firmware per i telefoni del catalogo";
pub const FILES_DESCRIPTION: &str = "Un file personalizzato per modello: un template che aggiunge righe al file generato da YggdrasilPBX o lo sostituisce. Se non funziona per un telefono, quel telefono riceve il file generato e la riga mostra «Errore».";
pub const FIRMWARE_DESCRIPTION: &str = "Il firmware che i telefoni scaricano con la configurazione: quello predefinito dalla piattaforma, una versione della libreria scelta qui, oppure nessuno.";

/// Titolo dell'ultimo errore con MAC: «Telefono 80:5e:c0:aa:16:01».
pub fn last_error_phone(mac: &str) -> String {
    format!("Telefono {mac}")
}

/// Lunghezza massima della sorgente (64 KiB, come il dominio).
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;

/// Scelta del firmware del tenant: segue il predefinito della piattaforma.
pub const CHOICE_PLATFORM: &str = "Come la piattaforma";
/// Scelta del firmware del tenant: il provisioning non scrive firmware.
pub const CHOICE_OFF: &str = "Non gestire";
/// Prefisso del valore del Select di una versione (`version:96.86.0.70`):
/// `:` non è ammesso in una versione, quindi i valori non si confondono.
pub const CHOICE_VERSION_PREFIX: &str = "version:";

/// Valore del Select della scelta: `platform`, `off` o
/// `version:<versione>`.
pub fn choice_value(kind: &str, version: Option<&str>) -> String {
    match (kind, version) {
        ("version", Some(version)) => format!("{CHOICE_VERSION_PREFIX}{version}"),
        (kind, _) => kind.to_string(),
    }
}

/// Scelta dal valore del Select: (`platform` | `off` | `version`, versione).
pub fn parse_choice(value: &str) -> Result<(&'static str, Option<String>), &'static str> {
    match value.trim() {
        "platform" => Ok(("platform", None)),
        "off" => Ok(("off", None)),
        other => {
            let version = other
                .strip_prefix(CHOICE_VERSION_PREFIX)
                .ok_or(INVALID_FIRMWARE_CHOICE)?;
            validate_version(version).map_err(|_| INVALID_FIRMWARE_CHOICE)?;
            Ok(("version", Some(version.to_string())))
        }
    }
}

/// Etichetta della scelta salvata del tenant.
pub fn choice_label(kind: &str, version: Option<&str>) -> String {
    match (kind, version) {
        ("off", _) => CHOICE_OFF.to_string(),
        ("version", Some(version)) => version.to_string(),
        _ => CHOICE_PLATFORM.to_string(),
    }
}

/// Stato del firmware sul telefono: valore (serde di `FirmwareStatus`) ed
/// etichetta.
pub const FIRMWARE_STATUS: [(&str, &str); 3] = [
    ("aggiornato", "Aggiornato"),
    ("da_aggiornare", "Da aggiornare"),
    ("sconosciuto", "Sconosciuto"),
];
/// Origine del firmware desiderato: valore (serde di `FirmwareSource`) ed
/// etichetta.
pub const FIRMWARE_SOURCES: [(&str, &str); 4] = [
    ("platform", "Predefinito della piattaforma"),
    ("tenant", "Scelta del tenant"),
    ("off", "Non gestito dal tenant"),
    ("none", "Nessun firmware"),
];
/// Produttori senza firmware dal provisioning (Task 1, V6).
pub const NO_FIRMWARE_VENDOR: &str = "Fanvil: aggiornamento dalla pagina web del telefono";
/// Il produttore riceve firmware dal provisioning (Fanvil no).
pub fn vendor_has_firmware(vendor: &str) -> bool {
    vendor != "fanvil"
}

pub const FIRMWARE_LABEL: &str = "Firmware";
pub const CURRENT_FIRMWARE_LABEL: &str = "Attuale";
pub const DESIRED_FIRMWARE_LABEL: &str = "Desiderato";
pub const FIRMWARE_STATUS_LABEL: &str = "Stato";
pub const FIRMWARE_SOURCE_LABEL: &str = "Origine";
pub const PLATFORM_DEFAULT_LABEL: &str = "Predefinito della piattaforma";
pub const CHOICE_LABEL: &str = "Scelta";
pub const EFFECTIVE_FIRMWARE_LABEL: &str = "Firmware effettivo";
pub const OUTDATED_LABEL: &str = "Da aggiornare";
/// Nessuna versione (predefinito, effettivo, attuale).
pub const NO_VERSION: &str = "Nessuno";

// ------------------------------------- firmware: pagina di piattaforma ----

pub const FIRMWARE_PAGE_TITLE: &str = "Firmware";
pub const FIRMWARE_PAGE_DESCRIPTION: &str = "La libreria dei firmware dei telefoni, condivisa da tutti i tenant: i telefoni li scaricano dall'URL di provisioning del loro tenant. Dietro un reverse proxy serve un limite del corpo adeguato (client_max_body_size 600m per nginx).";
pub const UPLOAD_TITLE: &str = "Carica un firmware";
pub const LIBRARY_TITLE: &str = "Libreria";
pub const DEFAULTS_TITLE: &str = "Predefiniti per modello";
pub const DEFAULTS_DESCRIPTION: &str = "La versione che ricevono i telefoni di ogni tenant che non ha fatto una scelta per quel modello.";
pub const USAGE_LABEL: &str = "Occupazione della libreria";
pub const VERSION_LABEL: &str = "Versione";
pub const MODELS_LABEL: &str = "Modelli";
pub const FILE_LABEL: &str = "File";
pub const SHA256_LABEL: &str = "SHA-256";
pub const SHA256_OPTIONAL_LABEL: &str = "SHA-256 (facoltativo)";
pub const SHA256_HINT: &str =
    "Se lo scrivi, il caricamento si ferma quando il file arrivato è diverso.";
pub const NOTE_LABEL: &str = "Nota";
pub const SIZE_LABEL: &str = "Dimensione";
pub const UPLOADED_LABEL: &str = "Caricato il";
pub const USED_BY_LABEL: &str = "Usato da";
pub const NOT_USED: &str = "Nessuno";
/// Badge della voce senza file sul disco.
pub const FILE_MISSING_BADGE: &str = "File mancante";
pub const UPLOAD_BUTTON: &str = "Carica";
pub const UPLOADING: &str = "Caricamento in corso…";
pub const EDIT_FIRMWARE: &str = "Modifica";
pub const DELETE_FIRMWARE: &str = "Elimina";
pub const SAVE_FIRMWARE: &str = "Salva";
pub const LIBRARY_EMPTY: &str = "Nessun firmware nella libreria";
pub const SHA_COPIED: &str = "SHA-256 copiato";
/// Esiti (toast).
pub const FIRMWARE_UPLOADED: &str = "Firmware caricato";
pub const FIRMWARE_UPDATED: &str = "Firmware aggiornato";
pub const FIRMWARE_DELETED: &str = "Firmware eliminato";
pub const DEFAULT_SAVED: &str = "Predefinito salvato";
/// Titolo dell'Alert del firmware in uso (409).
pub const FIRMWARE_IN_USE_TITLE: &str = "Il firmware è in uso";
pub const FIRMWARE_IN_USE: &str =
    "Prima cambia i predefiniti e le scelte dei tenant che usano questa versione:";
/// Titolo del Dialog di modifica di una voce.
pub fn edit_firmware_title(vendor: &str, version: &str) -> String {
    format!("Firmware {vendor} {version}")
}
/// Domanda della conferma di eliminazione.
pub fn delete_firmware_question(vendor: &str, version: &str) -> String {
    format!("Eliminare il firmware {vendor} {version}? Il file viene cancellato dal disco")
}
/// Chi usa una voce: `piattaforma yealink/T54W` o `tenant acme
/// (yealink/T54W)` (come il 409 della REST).
pub fn firmware_reference_text(tenant: Option<&str>, model: &str) -> String {
    match tenant {
        Some(slug) => format!("tenant {slug} ({model})"),
        None => format!("piattaforma {model}"),
    }
}

/// Dimensione leggibile: `830 byte`, `12,5 KiB`, `512 MiB`, `1,5 GiB`.
pub fn firmware_size_label(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KiB", "MiB", "GiB"];
    if bytes < 1024 {
        return format!("{bytes} byte");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let text = format!("{value:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text).replace('.', ",");
    format!("{text} {}", UNITS[unit])
}

/// Occupazione della libreria: «1,5 GiB su 8 GiB».
pub fn library_usage_label(total: u64, quota: u64) -> String {
    format!(
        "{} su {}",
        firmware_size_label(total),
        firmware_size_label(quota)
    )
}

/// Percentuale (0-100) dell'occupazione, per il Progress.
pub fn library_usage_percent(total: u64, quota: u64) -> f64 {
    if quota == 0 {
        return 100.0;
    }
    (total as f64 / quota as f64 * 100.0).clamp(0.0, 100.0)
}

/// Versione di un firmware: da 1 a 40 caratteri fra lettere, cifre, `.`,
/// `_` e `-` (come il dominio).
pub fn validate_version(text: &str) -> Result<(), &'static str> {
    let valid = (1..=40).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    valid.then_some(()).ok_or(INVALID_VERSION)
}

/// SHA-256 facoltativo del caricamento: vuoto → `None`, altrimenti 64 cifre
/// esadecimali (maiuscole ammesse), restituite minuscole.
pub fn validate_sha256(text: &str) -> Result<Option<String>, &'static str> {
    let sha = text.trim();
    if sha.is_empty() {
        return Ok(None);
    }
    (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Some(sha.to_ascii_lowercase()))
        .ok_or(INVALID_SHA256)
}

/// Nota di un firmware: al massimo 200 caratteri, nessun carattere di
/// controllo.
pub fn validate_firmware_note(text: &str) -> Result<(), &'static str> {
    let note = text.trim();
    if note.chars().count() > 200 || note.chars().any(char::is_control) {
        return Err(INVALID_FIRMWARE_NOTE);
    }
    Ok(())
}

/// Messaggi del caricamento (dalla risposta della REST): il testo della
/// risposta, quando c'è, si mostra sotto.
pub const UPLOAD_BUSY_OR_PRESENT: &str = "Caricamento rifiutato: un altro caricamento è in corso, il file è già nella libreria o la libreria è piena";
pub const UPLOAD_TOO_LARGE: &str = "File troppo grande: al massimo 512 MiB per firmware";
pub const UPLOAD_INVALID: &str = "Dati del firmware non validi";
pub const UPLOAD_NO_SPACE: &str = "Spazio libero insufficiente sul disco per questo firmware";
pub const UPLOAD_INTERRUPTED: &str = "Caricamento interrotto: il file non è arrivato per intero";
pub const UPLOAD_FAILED: &str = "Caricamento non riuscito, riprovare";
pub const UPLOAD_NO_FILE: &str = "Scegli il file del firmware";
pub const UPLOAD_NO_MODELS: &str = "Scegli almeno un modello";

/// Messaggio del caricamento dal codice HTTP della REST.
pub fn upload_error(status: u16) -> &'static str {
    match status {
        409 => UPLOAD_BUSY_OR_PRESENT,
        413 => UPLOAD_TOO_LARGE,
        422 => UPLOAD_INVALID,
        507 => UPLOAD_NO_SPACE,
        400 => UPLOAD_INTERRUPTED,
        401 => crate::server::SESSION_MISSING,
        403 => crate::server::ACCESS_DENIED,
        _ => UPLOAD_FAILED,
    }
}

// ------------------------------------------------------------ errori ----

pub const INVALID_MAC: &str =
    "MAC non valido: 12 cifre esadecimali, con o senza i separatori : - o .";
pub const INVALID_VENDOR: &str = "Produttore non valido: sceglierne uno dell'elenco";
pub const INVALID_MODEL: &str =
    "Modello non valido: sceglierne uno del catalogo per il produttore scelto";
pub const INVALID_TRANSPORT: &str = "Trasporto non valido: UDP, TCP o TLS";
pub const INVALID_LABEL: &str =
    "Etichetta non valida: al massimo 100 caratteri, senza a capo né caratteri di controllo";
pub const INVALID_RESYNC: &str = "Risincronizzazione non valida: da 15 a 1440 minuti";
pub const INVALID_LANGUAGE: &str = "Lingua non valida: sceglierne una dell'elenco";
pub const INVALID_NETWORKS: &str =
    "Reti non valide: al massimo 20, ognuna un indirizzo IP o una rete CIDR";
pub const INVALID_SIP_HOST: &str = "Host SIP non valido: un nome o un indirizzo IP, senza porta";
pub const INVALID_PUBLIC_URL: &str = "URL pubblico non valido: https://host o https://host:porta, senza percorso né query; http:// solo con l'HTTP in chiaro consentito";
/// L'interno scelto non esiste (più).
pub const MISSING_EXTENSION: &str = "L'interno scelto non esiste più: sceglierne un altro";
/// L'interno ha già tutti i telefoni che può registrare.
pub const EXTENSION_FULL: &str = "L'interno ha già tutti i telefoni che può registrare: aumenta “Telefoni registrabili” nella pagina dell'interno";
/// Il MAC è già nell'inventario dei telefoni.
pub const MAC_TAKEN: &str =
    "Questo telefono è già nell'inventario: cercalo nell'elenco per modificarlo";

/// Linee in più non valide.
pub const INVALID_EXTRA_LINES: &str = "Linee in più non valide: ogni linea al massimo una volta, entro le linee del modello, con un interno esistente";
/// Moduli di espansione non validi.
pub const INVALID_EXPANSION: &str =
    "Moduli di espansione non validi: da 0 al massimo ammesso dal modello";
/// Override del telefono non validi (per ora solo il fuso può esserlo).
pub const INVALID_OVERRIDES: &str =
    "Impostazioni del telefono non valide: sceglierle dagli elenchi";
pub const INVALID_TIMEZONE: &str = "Fuso orario non valido: sceglierne uno dell'elenco";
pub const INVALID_TIME_FORMAT: &str = "Formato dell'ora non valido: 24 ore, 12 ore o non gestito";
pub const INVALID_RINGTONE: &str = "Suoneria non valida: sceglierne una dell'elenco";
/// Modo dei tasti né `inherit` né `custom`.
pub const INVALID_KEYS_MODE: &str = "Scegliere «Come il modello del tenant» o «Tasti propri»";
/// Riassunto degli errori dei tasti: il dettaglio è sulle righe.
pub const INVALID_KEYS: &str = "Alcuni tasti non sono validi: correggere le righe segnate";
/// «Personalizza partendo dal modello» rifiutato: il dettaglio è per
/// posizione (i tasti del modello possono stare su moduli che il telefono
/// non ha, quindi fuori dalle righe dell'editor).
pub const KEYS_COPY_FAILED: &str = "I tasti del modello non entrano in questo telefono: correggere il modello dei tasti o i moduli montati";

/// Errore di un tasto con la sua posizione: «Tasto N: messaggio».
pub fn key_error_text(module: u8, index: u16, message: &str) -> String {
    format!("{}: {message}", position_label(module, index))
}

/// «Personalizza partendo dal modello» riuscito senza alcuni tasti del
/// modello: quelli che il telefono non usa (moduli non montati, interni o
/// slot che non esistono più) non si copiano.
pub const KEYS_NOT_COPIED: &str = "Tasti del modello non copiati: questo telefono non li usa";

/// Al massimo tante posizioni non copiate nell'URL della pagina.
const MAX_SKIPPED: usize = 256;

/// Posizioni non copiate dal modello per l'URL della pagina del telefono
/// (`non_copiati`): `modulo-tasto-messaggio` separati da `,`, con il
/// messaggio come indice in [`MESSAGES`] (un messaggio fuori elenco non si
/// scrive).
pub fn skipped_query(rows: &[crate::server::KeyErrorRow]) -> String {
    rows.iter()
        .filter_map(|row| {
            let message = MESSAGES.iter().position(|m| *m == row.message)?;
            Some(format!("{}-{}-{message}", row.module, row.index))
        })
        .take(MAX_SKIPPED)
        .collect::<Vec<_>>()
        .join(",")
}

/// Posizioni non copiate lette dall'URL (`non_copiati`): solo voci ben
/// formate con un messaggio dell'elenco chiuso.
pub fn parse_skipped(value: Option<&str>) -> Vec<crate::server::KeyErrorRow> {
    value
        .unwrap_or_default()
        .split(',')
        .take(MAX_SKIPPED)
        .filter_map(|entry| {
            let mut parts = entry.split('-');
            let module = parts.next()?.parse::<u8>().ok()?;
            let index = parts.next()?.parse::<u16>().ok()?;
            let message = MESSAGES.get(parts.next()?.parse::<usize>().ok()?)?;
            parts.next().is_none().then(|| crate::server::KeyErrorRow {
                module,
                index,
                message: (*message).to_string(),
            })
        })
        .collect()
}

/// Modello dei tasti per un modello fuori catalogo o una base DECT.
pub const INVALID_TEMPLATE_MODEL: &str =
    "Modello non valido: i modelli dei tasti valgono solo per i telefoni fissi del catalogo";
/// Il modello dei tasti non esiste (più).
pub const TEMPLATE_MISSING: &str =
    "Il modello dei tasti non esiste: potrebbe essere stato eliminato";

/// Errori di una riga dell'editor dei tasti.
pub const INVALID_KEY_LABEL: &str =
    "Etichetta non valida: al massimo 20 caratteri, senza a capo né caratteri di controllo";
pub const INVALID_SPEED_DIAL: &str = "Numero non valido: solo cifre, *, # e +, da 1 a 32 caratteri";
pub const KEY_POSITION_MISSING: &str = "Posizione inesistente sul modello o sui moduli montati";
pub const KEY_DUPLICATE: &str = "Due tasti nella stessa posizione";
pub const KEY_LINE_MISSING: &str = "La linea scelta non esiste su questo modello";
pub const KEY_LINE_NOT_ALLOWED: &str = "Un tasto «Linea» non è ammesso in questa posizione";
pub const KEY_EXTENSION_MISSING: &str = "L'interno scelto non esiste più: sceglierne un altro";
pub const KEY_SLOT_MISSING: &str =
    "Lo slot scelto non appartiene a nessun lotto di parcheggio: sceglierne un altro";
pub const KEY_VALUE_MISSING: &str = "Scegliere il valore del tasto";
pub const KEY_SERVICE_INVALID: &str = "Codice di servizio non valido: sceglierne uno dell'elenco";
pub const KEY_KIND_INVALID: &str = "Tipo di tasto non valido: sceglierne uno dell'elenco";

/// File personalizzati e firmware (Fase 3, pezzo 3).
pub const INVALID_FILE_MODE: &str = "Modo non valido: «Aggiunte» o «File intero»";
pub const INVALID_FILE_MODEL: &str =
    "Modello non valido: i file personalizzati valgono solo per i modelli del catalogo";
pub const FILE_TEMPLATE_MISSING: &str =
    "Il file personalizzato non esiste: forse è già stato ripristinato il file generato";
pub const SOURCE_TOO_LONG: &str = "Sorgente troppo lunga: al massimo 64 KiB";
pub const PREVIEW_PHONE_INVALID: &str = "Il telefono scelto non è di questo modello";
pub const PREVIEW_PHONE_MISSING: &str = "Il telefono scelto non è più nell'inventario";
pub const INVALID_FIRMWARE_CHOICE: &str = "Scelta del firmware non valida: «Come la piattaforma», «Non gestire» o una versione della libreria per il modello";
pub const INVALID_VERSION: &str =
    "Versione non valida: da 1 a 40 caratteri fra lettere, cifre, punto, trattino e trattino basso";
pub const INVALID_SHA256: &str = "SHA-256 non valido: 64 cifre esadecimali";
pub const INVALID_FIRMWARE_NOTE: &str =
    "Nota non valida: al massimo 200 caratteri, senza caratteri di controllo";
pub const INVALID_FIRMWARE_MODELS: &str =
    "Modelli non validi: sceglierne almeno uno del produttore, fra quelli del catalogo";
pub const FIRMWARE_ENTRY_MISSING: &str =
    "Il firmware non è più nella libreria: ricaricare la pagina";
pub const DEFAULT_VERSION_MISSING: &str =
    "Versione non presente nella libreria per questo modello: sceglierne una dell'elenco";
/// Rendering dei file personalizzati occupato (503): non è un errore del
/// template.
pub const RENDER_BUSY: &str =
    "Troppi file personalizzati in elaborazione in questo momento: riprovare fra qualche secondo";

// ---------------------------------------------------- TFTP e guida DHCP ----
//
// Fase 3, pezzo 5: TFTP integrato della piattaforma e guida DHCP del tenant
// (spec §11, §12, §14). Condivisi con la TUI.

/// Scheda «TFTP» della pagina di piattaforma.
pub const TAB_TFTP: &str = "TFTP";
/// Scheda «Impostazioni» della pagina di piattaforma (le impostazioni di oggi).
pub const TAB_PLATFORM_SETTINGS: &str = "Indirizzi";
pub const TFTP_TITLE: &str = "TFTP integrato";
pub const TFTP_DESCRIPTION: &str = "Un server TFTP in sola lettura per i telefoni che scaricano la configurazione dall'opzione 66 del DHCP. Risponde solo alle reti fidate della pagina Sicurezza.";
pub const TFTP_ENABLE_LABEL: &str = "Attiva il TFTP";
pub const TFTP_PORT_LABEL: &str = "Porta TFTP";
pub const TFTP_PORT_HINT: &str = "Da 1024 a 65535, diversa da 5060 e 5061. La porta 69 non si apre: si reindirizza sull'host (vedi sotto).";
pub const TFTP_SAVED: &str = "TFTP salvato";
pub const TFTP_STATE_LABEL: &str = "Stato";
pub const TFTP_SINCE_LABEL: &str = "Da";
pub const TFTP_TRANSFERS_LABEL: &str = "Trasferimenti in corso";
pub const TFTP_REFUSED_LABEL: &str = "Richieste scartate (rete non fidata)";
pub const TFTP_ERROR_TITLE: &str = "Il TFTP non riesce ad ascoltare";
pub const LISTENER_ON: &str = "In ascolto";
pub const LISTENER_OFF: &str = "Spento";
pub const LISTENER_ERROR: &str = "Errore";
pub const PORT_69_TITLE: &str = "Reindirizzare la porta 69";
/// Guida al reindirizzamento della 69 sulla porta del TFTP: il servizio non
/// ha privilegi e non apre la 69, la regola la scrive l'amministratore
/// dell'host. `{port}` è la porta TFTP configurata ([`port_69_help`]).
pub const PORT_69_HELP: &str = "Il servizio non apre la porta 69: la regola di reindirizzamento la scrive l'amministratore dell'host. Con nftables:\n\nnft add table inet ygg_tftp\nnft add chain inet ygg_tftp prerouting '{ type nat hook prerouting priority dstnat; }'\nnft add rule inet ygg_tftp prerouting udp dport 69 redirect to :{port}\n\nCon iptables:\n\niptables -t nat -A PREROUTING -p udp --dport 69 -j REDIRECT --to-ports {port}\n\nApri la porta TFTP nel firewall dell'host solo verso la LAN.";
/// [`PORT_69_HELP`] con la porta del TFTP.
pub fn port_69_help(port: u16) -> String {
    PORT_69_HELP.replace("{port}", &port.to_string())
}
/// Il TFTP porta il token del tenant in chiaro sulla rete fidata.
pub const TOKEN_IN_LAN_NOTE: &str = "Il percorso TFTP porta il token del tenant in chiaro sulla rete locale, come l'opzione 66 del DHCP: chi può leggere la rete lo vede. Per un file con password serve comunque il MAC registrato. Se non ti fidi della rete, lascia il TFTP spento e usa l'HTTPS.";
/// Più indirizzi sull'host: la risposta esce dall'indirizzo scelto dal routing.
pub const MULTI_ADDRESS_NOTE: &str = "Su un host con più indirizzi la risposta esce dall'indirizzo scelto dal routing: se è diverso da quello a cui il telefono ha scritto, il telefono la scarta.";
/// Nessuna configurazione cifrata in TFTP.
pub const TFTP_NO_ENCRYPTED_NOTE: &str = "Le configurazioni con linee cifrate (password SIP in chiaro nel file) non si scaricano in TFTP: il telefono riceve l'errore 2 e deve usare l'HTTPS.";

/// Card «Rete locale» del tenant (scheda «Impostazioni»).
pub const LAN_CARD_TITLE: &str = "Rete locale";
pub const LAN_CARD_DESCRIPTION: &str =
    "Come i telefoni della rete locale trovano la configurazione, dal DHCP o dal TFTP.";
pub const TFTP_URL_LABEL: &str = "URL TFTP";
pub const TFTP_OFF_NOTE: &str = "Il TFTP è spento dalla piattaforma";
pub const TFTP_URL_MASKED_NOTE: &str =
    "Il token è nascosto: lo vede solo chi può modificare i telefoni.";
pub const DHCP_GUIDE_TITLE: &str = "Guida DHCP";
pub const DHCP_GUIDE_DESCRIPTION: &str = "I valori da mettere nelle opzioni del server DHCP, per produttore. Il token nell'opzione è visibile a tutta la rete locale.";
pub const DHCP_NO_GUIDE: &str =
    "La guida compare quando il provisioning è acceso e c'è un host SIP.";
pub const DHCP_OPTION_LABEL: &str = "Opzione";
pub const DHCP_VENDORS_LABEL: &str = "Produttori";
pub const DHCP_VALUE_LABEL: &str = "Valore";
pub const DHCP_NOTE_LABEL: &str = "Nota";
/// Badge delle righe della guida che la documentazione del produttore non
/// conferma.
pub const TO_VERIFY: &str = "Da verificare";
/// Porta TFTP non valida (fuori da 1024-65535 o non numerica).
pub const INVALID_TFTP_PORT: &str =
    "Porta TFTP non valida: un numero da 1024 a 65535 (la 69 si reindirizza sull'host)";
/// Porta TFTP uguale a una del SIP.
pub const TFTP_PORT_IS_SIP: &str = "Porta TFTP non valida: 5060 e 5061 sono le porte del SIP";

/// Stato del listener: «In ascolto», «Errore» o «Spento».
pub fn listener_label(status: &crate::server::ListenerStatusView) -> &'static str {
    if status.listening {
        LISTENER_ON
    } else if status.error.is_some() {
        LISTENER_ERROR
    } else {
        LISTENER_OFF
    }
}

/// Porta TFTP dal modulo; i messaggi sono quelli dei 422 della REST.
pub fn parse_tftp_port(text: &str) -> Result<u16, &'static str> {
    let port: u16 = text.trim().parse().map_err(|_| INVALID_TFTP_PORT)?;
    if port < 1024 {
        return Err(INVALID_TFTP_PORT);
    }
    if port == 5060 || port == 5061 {
        return Err(TFTP_PORT_IS_SIP);
    }
    Ok(port)
}

/// Produttori di una riga della guida, dai valori serde, separati da virgola.
pub fn dhcp_vendors_label(vendors: &[String]) -> String {
    vendors
        .iter()
        .map(|vendor| label_of(&VENDORS, vendor))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Messaggi del TFTP (confluiscono in `MANAGE_MESSAGES`).
pub const TFTP_MESSAGES: [&str; 2] = [INVALID_TFTP_PORT, TFTP_PORT_IS_SIP];

/// Tutti i messaggi d'errore dei telefoni che la UI può mostrare (elenco
/// chiuso: confluiscono in `MANAGE_MESSAGES`).
pub const MESSAGES: [&str; 53] = [
    INVALID_MAC,
    INVALID_VENDOR,
    INVALID_MODEL,
    INVALID_TRANSPORT,
    INVALID_LABEL,
    INVALID_RESYNC,
    INVALID_LANGUAGE,
    INVALID_NETWORKS,
    INVALID_SIP_HOST,
    INVALID_PUBLIC_URL,
    MISSING_EXTENSION,
    EXTENSION_FULL,
    MAC_TAKEN,
    INVALID_EXTRA_LINES,
    INVALID_EXPANSION,
    INVALID_OVERRIDES,
    INVALID_TIMEZONE,
    INVALID_TIME_FORMAT,
    INVALID_RINGTONE,
    INVALID_KEYS_MODE,
    INVALID_KEYS,
    INVALID_TEMPLATE_MODEL,
    TEMPLATE_MISSING,
    INVALID_KEY_LABEL,
    INVALID_SPEED_DIAL,
    KEY_POSITION_MISSING,
    KEY_DUPLICATE,
    KEY_LINE_MISSING,
    KEY_LINE_NOT_ALLOWED,
    KEY_EXTENSION_MISSING,
    KEY_SLOT_MISSING,
    KEY_VALUE_MISSING,
    KEY_SERVICE_INVALID,
    KEY_KIND_INVALID,
    DECT_NO_KEYS,
    INVALID_FILE_MODE,
    INVALID_FILE_MODEL,
    FILE_TEMPLATE_MISSING,
    SOURCE_TOO_LONG,
    PREVIEW_PHONE_INVALID,
    PREVIEW_PHONE_MISSING,
    INVALID_FIRMWARE_CHOICE,
    INVALID_VERSION,
    INVALID_SHA256,
    INVALID_FIRMWARE_NOTE,
    INVALID_FIRMWARE_MODELS,
    FIRMWARE_ENTRY_MISSING,
    NO_FIRMWARE_VENDOR,
    UPLOAD_NO_MODELS,
    DEFAULT_VERSION_MISSING,
    RENDER_BUSY,
    INVALID_TFTP_PORT,
    TFTP_PORT_IS_SIP,
];

/// Campi dei moduli dei telefoni e del provisioning (gli stessi di
/// `ServiceError` del servizio e della REST).
pub const FIELDS: [&str; 27] = [
    "mac",
    "vendor",
    "model",
    "extension",
    "transport",
    "label",
    "resync_min",
    "language",
    "networks",
    "sip_host",
    "public_url",
    "allow_plain_http",
    "extra_lines",
    "expansion_modules",
    "overrides",
    "timezone",
    "time_format",
    "ringtone",
    "mode",
    "keys",
    "source",
    "choice",
    "version",
    "models",
    "note",
    "sha256",
    "port",
];

/// Testo di un `ServiceError::Invalid` del servizio dei telefoni, dal campo.
pub fn invalid_message(field: &str) -> &'static str {
    match field {
        "mac" => INVALID_MAC,
        "vendor" => INVALID_VENDOR,
        "model" => INVALID_MODEL,
        "transport" => INVALID_TRANSPORT,
        "label" => INVALID_LABEL,
        "resync_min" => INVALID_RESYNC,
        "language" => INVALID_LANGUAGE,
        "networks" => INVALID_NETWORKS,
        "sip_host" => INVALID_SIP_HOST,
        "public_url" => INVALID_PUBLIC_URL,
        "extension" => MISSING_EXTENSION,
        "extra_lines" => INVALID_EXTRA_LINES,
        "expansion_modules" => INVALID_EXPANSION,
        "overrides" => INVALID_OVERRIDES,
        "timezone" => INVALID_TIMEZONE,
        "time_format" => INVALID_TIME_FORMAT,
        "ringtone" => INVALID_RINGTONE,
        "mode" => INVALID_KEYS_MODE,
        "keys" => INVALID_KEYS,
        "source" => SOURCE_TOO_LONG,
        "choice" => INVALID_FIRMWARE_CHOICE,
        "version" => INVALID_VERSION,
        "models" => INVALID_FIRMWARE_MODELS,
        "note" => INVALID_FIRMWARE_NOTE,
        "sha256" => INVALID_SHA256,
        "port" => INVALID_TFTP_PORT,
        _ => crate::server::INVALID_VALUE,
    }
}

/// Testo di un `ServiceError::Conflict` del servizio dei telefoni, dal
/// campo: `extension` è l'interno pieno, altrimenti il MAC già presente.
pub fn conflict_message(field: &str) -> &'static str {
    match field {
        "extension" => EXTENSION_FULL,
        _ => MAC_TAKEN,
    }
}

// --------------------------------------------- rubrica sui telefoni ----
//
// Fase 3, pezzo 8: directory servita ai telefoni dal provisioning (card
// della scheda «Impostazioni», riquadro del telefono, tasto «Rubrica»).
// Gli stessi testi nella TUI.

/// Titolo della card e del form della TUI.
pub const DIRECTORY_CARD: &str = "Rubrica sui telefoni";
pub const DIRECTORY_CARD_DESCRIPTION: &str = "Interni, rubrica condivisa e contatti personali che i telefoni scaricano con lo stesso URL della configurazione.";
/// Switch principale.
pub const DIRECTORY_ENABLE: &str = "Servi la rubrica ai telefoni";
pub const DIRECTORY_ENABLE_HINT: &str =
    "Accenderla cambia i file di configurazione di tutti i telefoni, dal prossimo scaricamento.";
/// Gruppo dei tre elenchi.
pub const DIRECTORY_LISTS: &str = "Elenchi";
pub const DIRECTORY_LIST_EXTENSIONS: &str = "Interni";
pub const DIRECTORY_LIST_EXTENSIONS_HINT: &str = "Gli interni del centralino, per numero.";
pub const DIRECTORY_LIST_SHARED: &str = "Rubrica condivisa";
pub const DIRECTORY_LIST_SHARED_HINT: &str = "I contatti della rubrica del tenant.";
pub const DIRECTORY_LIST_PERSONAL: &str = "Contatti personali";
pub const DIRECTORY_LIST_PERSONAL_HINT: &str = "Solo per chi lo sceglie nella pagina «I miei contatti», solo sul telefono del suo interno e solo in HTTPS; mai sulle postazioni.";
pub const DIRECTORY_MAX_ENTRIES: &str = "Voci al massimo";
pub const DIRECTORY_MAX_ENTRIES_HINT: &str =
    "Da 50 a 5000 per elenco; alcuni telefoni ne tengono meno (Fanvil e Poly 500).";
pub const DIRECTORY_REFRESH: &str = "Aggiornamento (minuti)";
pub const DIRECTORY_REFRESH_HINT: &str =
    "Ogni quanti minuti i telefoni che lo permettono riscaricano la rubrica, da 15 a 1440.";
pub const DIRECTORY_OUTSIDE_PREFIX: &str = "Prefisso per l'esterno";
pub const DIRECTORY_OUTSIDE_PREFIX_HINT: &str =
    "Da 0 a 4 cifre davanti ai numeri esterni (per esempio 0); vuoto: nessuno.";
/// Alert sempre visibile con la directory accesa.
pub const DIRECTORY_SNOM_TBOOK_WARNING: &str =
    "Sui telefoni Snom la rubrica locale viene sostituita";
/// Alert con un URL pubblico `http://`.
pub const DIRECTORY_PLAIN_HTTP_WARNING: &str = "I contatti personali arrivano solo in HTTPS";
pub const DIRECTORY_PLAIN_HTTP_DETAIL: &str = "L'URL pubblico della piattaforma è in HTTP: i telefoni ricevono interni e rubrica condivisa, mai i contatti personali.";
/// Accesa con tutti gli elenchi spenti (422 sul campo `enabled`).
pub const DIRECTORY_NO_LISTS: &str = "Scegli almeno un elenco";
pub const INVALID_DIRECTORY_MAX_ENTRIES: &str = "Le voci vanno da 50 a 5000";
pub const INVALID_DIRECTORY_REFRESH: &str = "L'intervallo va da 15 a 1440 minuti";
pub const INVALID_OUTSIDE_PREFIX: &str = "Il prefisso per l'esterno ha al massimo 4 cifre";
pub const DIRECTORY_SAVED: &str = "Rubrica sui telefoni salvata";
/// Tabella dei formati.
pub const DIRECTORY_FORMATS: &str = "Formati per produttore";
pub const DIRECTORY_FORMATS_HINT: &str = "Gli URL entrano da soli nei file di configurazione; <mac> è il MAC del telefono, senza separatori.";
pub const DIRECTORY_FORMAT_VENDOR: &str = "Produttore";
pub const DIRECTORY_FORMAT_URL: &str = "URL d'esempio";
/// Riga del JSON generico nella tabella (servito a tutti).
pub const DIRECTORY_JSON: &str = "JSON (tutti i produttori)";
/// Fanvil non cambia il file di configurazione: l'URL si digita a mano.
pub const DIRECTORY_FANVIL_NOTE: &str =
    "Fanvil: l'URL non entra nel file di configurazione, va inserito a mano nel telefono.";
pub const DIRECTORY_TOKEN_MASKED: &str =
    "Il token è nascosto: lo vede solo chi può modificare i telefoni.";
pub const DIRECTORY_PROVISIONING_OFF: &str =
    "Gli URL compaiono quando la piattaforma ha configurato il provisioning.";
pub const DIRECTORY_UPDATED: &str = "Ultimo salvataggio";

/// Riquadro «Rubrica» della pagina del telefono e voce della TUI.
pub const DIRECTORY_PHONE_CARD: &str = "Rubrica";
pub const DIRECTORY_LAST: &str = "Ultimo scaricamento della rubrica";
pub const DIRECTORY_NEVER: &str = "Mai scaricata";
pub const DIRECTORY_OFF: &str = "La rubrica sui telefoni è spenta.";
pub const DIRECTORY_FORMAT_LABEL: &str = "Formato";
pub const DIRECTORY_ENTRIES: &str = "Voci";
/// Badge dell'ultimo scaricamento.
pub const DIRECTORY_TRUNCATED: &str = "Tagliata";
pub const DIRECTORY_SEARCH: &str = "Ricerca";
pub const DIRECTORY_UNCHANGED: &str = "Invariata";
pub const DIRECTORY_PHONE_URLS: &str = "URL della rubrica";
/// Avvisi del telefono (`rubrica_tagliata`, `rubrica_mai_scaricata`).
pub const DIRECTORY_TRUNCATED_WARNING: &str = "L'ultima rubrica scaricata era tagliata dal limite di voci: alcuni contatti non sono sul telefono";
pub const DIRECTORY_NEVER_WARNING: &str = "Il telefono ha scaricato la configurazione ma mai la rubrica: il firmware non supporta il formato o l'URL è bloccato";

/// Formati della directory: valore (`last_directory.format`) ed etichetta.
pub const DIRECTORY_FORMAT_NAMES: [(&str, &str); 7] = [
    ("yealink", "Yealink"),
    ("snom_tbook", "Snom (tbook)"),
    ("snom_minibrowser", "Snom (minibrowser)"),
    ("grandstream", "Grandstream"),
    ("fanvil", "Fanvil"),
    ("poly", "Poly"),
    ("json", "JSON"),
];

/// Tipo ed etichetta predefinita del tasto della rubrica.
pub const KEY_DIRECTORY: &str = "Rubrica";

/// Testo di un errore sul campo `field` delle impostazioni della directory.
pub fn directory_invalid_message(field: &str) -> &'static str {
    match field {
        "enabled" => DIRECTORY_NO_LISTS,
        "max_entries" => INVALID_DIRECTORY_MAX_ENTRIES,
        "refresh_min" => INVALID_DIRECTORY_REFRESH,
        "outside_prefix" => INVALID_OUTSIDE_PREFIX,
        _ => crate::server::INVALID_VALUE,
    }
}

/// Etichetta del produttore di un URL d'esempio; `None`: il JSON.
pub fn directory_vendor_label(vendor: Option<&str>) -> String {
    match vendor {
        Some(vendor) => label_of(&VENDORS, vendor),
        None => DIRECTORY_JSON.to_string(),
    }
}

// ------------------------------------------------------- validazioni ----

/// Le 12 cifre esadecimali minuscole del MAC, se il testo è un MAC (come
/// `Mac::parse`: separatori `:`, `-`, `.` e maiuscole ammessi).
fn mac_digits(text: &str) -> Option<String> {
    let digits: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.'))
        .collect();
    (digits.len() == 12 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| digits.to_ascii_lowercase())
}

fn with_colons(digits: &str) -> String {
    digits
        .as_bytes()
        .chunks(2)
        .map(|pair| std::str::from_utf8(pair).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(":")
}

/// MAC come lo mostrano pannello e TUI: `80:5e:c0:aa:16:01`. Un testo che
/// non è un MAC resta com'è (senza spazi ai bordi).
pub fn format_mac(text: &str) -> String {
    mac_digits(text).map_or_else(|| text.trim().to_string(), |digits| with_colons(&digits))
}

/// MAC del modulo, normalizzato in `80:5e:c0:aa:16:01`.
pub fn parse_mac(text: &str) -> Result<String, &'static str> {
    mac_digits(text)
        .map(|digits| with_colons(&digits))
        .ok_or(INVALID_MAC)
}

/// Etichetta del telefono: al massimo 100 caratteri (senza gli spazi ai
/// bordi), nessun carattere di controllo. Vuota è ammessa.
pub fn validate_label(text: &str) -> Result<(), &'static str> {
    if text.trim().chars().count() > 100 || text.chars().any(char::is_control) {
        return Err(INVALID_LABEL);
    }
    Ok(())
}

/// Minuti fra due risincronizzazioni: da 15 a 1440.
pub fn validate_resync(text: &str) -> Result<u32, &'static str> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|minutes| (15..=1440).contains(minutes))
        .ok_or(INVALID_RESYNC)
}

/// Reti ammesse del provisioning: una per riga (anche separate da virgole
/// o spazi), normalizzate, al massimo 20.
pub fn parse_networks(text: &str) -> Result<Vec<String>, &'static str> {
    crate::security::parse_networks_lines(text).map_err(|_| INVALID_NETWORKS)
}

// ------------------------------------------ file e firmware nella TUI ----
//
// Fase 3, pezzo 3, Task 9: la TUI non modifica la sorgente dei template e
// non carica firmware (spec §14).

/// Nota sopra la sorgente del template nella TUI.
pub const TUI_SOURCE_READ_ONLY: &str = "Sola lettura: la sorgente si modifica dal pannello web o con la REST (PUT /api/v1/phone-files/{vendor}/{model}).";
/// Nota della sezione di piattaforma «Firmware» nella TUI.
pub const TUI_UPLOAD_ELSEWHERE: &str = "I firmware si caricano dal pannello web o con la REST (POST /api/v1/platform/firmware): il file sta sulla macchina dell'amministratore.";

#[cfg(test)]
mod tests {
    #[test]
    fn line_error_text_puts_the_line_first() {
        assert_eq!(line_error_text(Some(3), "errore"), "Riga 3: errore");
        assert_eq!(line_error_text(None, "errore"), "errore");
    }

    use super::*;

    #[test]
    fn skipped_positions_round_trip_through_the_url() {
        use crate::server::KeyErrorRow;
        let rows = vec![
            KeyErrorRow {
                module: 1,
                index: 3,
                message: KEY_POSITION_MISSING.to_string(),
            },
            KeyErrorRow {
                module: 0,
                index: 7,
                message: KEY_EXTENSION_MISSING.to_string(),
            },
        ];
        let query = skipped_query(&rows);
        let position = MESSAGES
            .iter()
            .position(|m| *m == KEY_POSITION_MISSING)
            .unwrap();
        assert!(
            query.starts_with(&format!("1-3-{position},0-7-")),
            "{query}"
        );
        assert_eq!(parse_skipped(Some(&query)), rows);
        // Voci malformate o con un messaggio fuori elenco: scartate.
        assert_eq!(
            parse_skipped(Some(&format!(
                "1-3-999,x-1-{position},1-2,1-2-{position}-9,0-4-{position}"
            ))),
            vec![KeyErrorRow {
                module: 0,
                index: 4,
                message: KEY_POSITION_MISSING.to_string(),
            }]
        );
        assert!(parse_skipped(None).is_empty());
        // Un messaggio fuori elenco non si scrive.
        let other = KeyErrorRow {
            module: 0,
            index: 1,
            message: "altro".to_string(),
        };
        assert_eq!(skipped_query(&[other]), "");
    }

    #[test]
    fn mac_forms() {
        for text in [
            "805EC0AA1601",
            "80:5e:c0:aa:16:01",
            "80-5E-C0-AA-16-01",
            "805e.c0aa.1601",
            " 805ec0aa1601 ",
        ] {
            assert_eq!(
                parse_mac(text),
                Ok("80:5e:c0:aa:16:01".to_string()),
                "{text}"
            );
            assert_eq!(format_mac(text), "80:5e:c0:aa:16:01", "{text}");
        }
        for text in [
            "",
            "805ec0aa160",
            "805ec0aa16011",
            "805ec0aa16zz",
            "80 5e c0 aa 16 01",
        ] {
            assert_eq!(parse_mac(text), Err(INVALID_MAC), "{text}");
        }
        assert_eq!(format_mac(" boh "), "boh");
    }

    #[test]
    fn label_and_resync() {
        assert_eq!(validate_label(""), Ok(()));
        assert_eq!(validate_label(&"a".repeat(100)), Ok(()));
        assert_eq!(validate_label(&format!("  {}  ", "a".repeat(100))), Ok(()));
        assert_eq!(validate_label(&"a".repeat(101)), Err(INVALID_LABEL));
        assert_eq!(validate_label("riga\nnuova"), Err(INVALID_LABEL));
        assert_eq!(validate_resync("15"), Ok(15));
        assert_eq!(validate_resync(" 1440 "), Ok(1440));
        for text in ["14", "1441", "", "abc", "-5"] {
            assert_eq!(validate_resync(text), Err(INVALID_RESYNC), "{text}");
        }
    }

    #[test]
    fn catalog_and_tables() {
        assert_eq!(label_of(&VENDORS, "grandstream"), "Grandstream");
        assert_eq!(warning_label("mai_scaricato"), WARNING_NEVER_FETCHED);
        assert_eq!(warning_label("altro"), "altro");
    }

    #[test]
    fn networks() {
        assert_eq!(
            parse_networks("10.0.0.0/8\n192.168.1.7"),
            Ok(vec!["10.0.0.0/8".to_string(), "192.168.1.7/32".to_string()])
        );
        assert_eq!(parse_networks("boh"), Err(INVALID_NETWORKS));
    }

    #[test]
    fn positions_and_lines() {
        assert_eq!(position_label(0, 5), "Tasto 5");
        assert_eq!(position_label(1, 12), "Modulo 1, tasto 12");
        assert_eq!(line_label(true, 2), "Portatile 2");
        assert_eq!(line_label(false, 3), "Linea 3");
    }

    #[test]
    fn key_label_and_speed_dial() {
        assert_eq!(validate_key_label(""), Ok(None));
        assert_eq!(validate_key_label("   "), Ok(None));
        assert_eq!(
            validate_key_label(" Reception "),
            Ok(Some("Reception".to_string()))
        );
        assert_eq!(
            validate_key_label(&"è".repeat(20)),
            Ok(Some("è".repeat(20)))
        );
        assert_eq!(validate_key_label(&"a".repeat(21)), Err(INVALID_KEY_LABEL));
        assert_eq!(validate_key_label("a\tb"), Err(INVALID_KEY_LABEL));
        assert_eq!(validate_speed_dial(" +39*0#1 "), Ok("+39*0#1".to_string()));
        assert_eq!(validate_speed_dial(&"1".repeat(32)), Ok("1".repeat(32)));
        for text in ["", "  ", "12a", "1 2", &"1".repeat(33)] {
            assert_eq!(validate_speed_dial(text), Err(INVALID_SPEED_DIAL), "{text}");
        }
        assert_eq!(validate_expansion_modules("0", 0), Ok(0));
        assert_eq!(validate_expansion_modules(" 3 ", 3), Ok(3));
        for text in ["4", "", "-1", "x"] {
            assert_eq!(
                validate_expansion_modules(text, 3),
                Err(INVALID_EXPANSION),
                "{text}"
            );
        }
    }

    #[test]
    fn key_tables_and_labels() {
        for table in [
            &KEY_KINDS[..],
            &KEY_ACTIONS[..],
            &TIME_FORMATS[..],
            &RINGTONES[..],
        ] {
            for (i, (value, _)) in table.iter().enumerate() {
                assert!(!value.is_empty());
                assert!(table[..i].iter().all(|(v, _)| v != value), "{value}");
            }
        }
        assert_eq!(label_of(&KEY_KINDS, "blf"), "BLF interno");
        assert_eq!(service_code_label("voicemail"), "Segreteria (*97)");
        assert_eq!(service_code_label("altro"), "altro");
        for (_, code, label) in SERVICE_CODES {
            assert!(code.starts_with('*'), "{code}");
            assert!(label.chars().count() <= MAX_KEY_LABEL, "{label}");
        }
        assert_eq!(time_format_label(""), NOT_MANAGED);
        assert_eq!(time_format_label("h12"), "12 ore");
        assert_eq!(settings_notes("yealink", false), Vec::<&str>::new());
        assert_eq!(settings_notes("yealink", true), vec![DECT_NO_RINGTONE]);
        assert_eq!(
            settings_notes("gigaset", true),
            vec![GIGASET_NO_LANGUAGE, DECT_NO_RINGTONE]
        );
        assert_eq!(
            settings_notes("grandstream", false),
            vec![GRANDSTREAM_NO_RINGTONE]
        );
        assert_eq!(settings_notes("fanvil", false), vec![FANVIL_NO_TIMEZONE]);
    }

    #[test]
    fn key_warnings() {
        assert_eq!(
            key_warning_text(
                "tasto_orfano",
                Some(1),
                Some(12),
                None,
                Some("interno cancellato")
            ),
            format!("Modulo 1, tasto 12: {WARNING_ORPHAN_KEY} (interno cancellato)")
        );
        assert_eq!(
            key_warning_text("linea_senza_interno", None, Some(2), Some(2), None),
            format!("Tasto 2: {WARNING_LINE_WITHOUT_EXTENSION} (linea 2)")
        );
        assert_eq!(
            key_warning_text("modulo_non_montato", Some(2), None, None, None),
            format!("Modulo 2: {WARNING_MODULE_NOT_MOUNTED}")
        );
        assert_eq!(
            key_warning_text("codice_coda_senza_code", None, Some(7), None, None),
            format!("Tasto 7: {WARNING_QUEUE_CODE_WITHOUT_QUEUES}")
        );
        assert_eq!(key_warning_text("altro", None, None, None, None), "altro");
        assert_eq!(warning_label("tasto_orfano"), WARNING_ORPHAN_KEY);
    }

    #[test]
    fn file_and_firmware_texts() {
        for vendor in [
            "yealink",
            "snom",
            "grandstream",
            "gigaset",
            "fanvil",
            "poly",
        ] {
            assert!(!insertion_point(vendor).is_empty(), "{vendor}");
        }
        for vendor in ["fanvil", "poly"] {
            assert!(insertion_point(vendor).contains(MODE_REPLACE), "{vendor}");
        }
        for vendor in ["yealink", "snom", "grandstream", "gigaset"] {
            assert!(!insertion_point(vendor).contains(MODE_REPLACE), "{vendor}");
        }
        assert_eq!(insertion_point("altro"), "");
        assert!(ESCAPE_HELP.contains("|safe") && ESCAPE_HELP.contains("generated"));
        assert!(VARIABLES.iter().any(|(name, _)| *name == "generated"));
        assert_eq!(label_of(&FILE_MODES, "replace"), MODE_REPLACE);
        assert_eq!(label_of(&FIRMWARE_STATUS, "da_aggiornare"), "Da aggiornare");
        assert_eq!(
            warning_label("file_personalizzato_non_valido"),
            WARNING_TEMPLATE_INVALID
        );
        assert_eq!(warning_label("firmware_mancante"), WARNING_FIRMWARE_MISSING);
        assert!(firmware_missing_text("1.2").contains("1.2"));
        assert!(!vendor_has_firmware("fanvil") && vendor_has_firmware("yealink"));
    }

    #[test]
    fn versions_sizes_and_choices() {
        assert_eq!(validate_version("96.86.0.70"), Ok(()));
        assert_eq!(validate_version("a_b-C.1"), Ok(()));
        assert_eq!(validate_version(&"1".repeat(40)), Ok(()));
        for text in ["", "1 2", "1/2", "v:1", &"1".repeat(41), "è"] {
            assert_eq!(validate_version(text), Err(INVALID_VERSION), "{text}");
        }
        assert_eq!(firmware_size_label(0), "0 byte");
        assert_eq!(firmware_size_label(1023), "1023 byte");
        assert_eq!(firmware_size_label(1024), "1 KiB");
        assert_eq!(firmware_size_label(12 * 1024 + 512), "12,5 KiB");
        assert_eq!(firmware_size_label(512 * 1024 * 1024), "512 MiB");
        assert_eq!(firmware_size_label(3 * 1024 * 1024 * 1024 / 2), "1,5 GiB");
        assert_eq!(
            library_usage_label(1024 * 1024, 8 * 1024 * 1024 * 1024),
            "1 MiB su 8 GiB"
        );
        assert_eq!(library_usage_percent(1, 4), 25.0);
        assert_eq!(library_usage_percent(9, 4), 100.0);
        assert_eq!(library_usage_percent(0, 0), 100.0);
        assert_eq!(parse_choice("platform"), Ok(("platform", None)));
        assert_eq!(parse_choice("off"), Ok(("off", None)));
        assert_eq!(
            parse_choice(&choice_value("version", Some("1.0"))),
            Ok(("version", Some("1.0".to_string())))
        );
        for value in ["", "version:", "version:1 0", "1.0", "altro"] {
            assert_eq!(parse_choice(value), Err(INVALID_FIRMWARE_CHOICE), "{value}");
        }
        assert_eq!(choice_value("off", None), "off");
        assert_eq!(choice_label("platform", None), CHOICE_PLATFORM);
        assert_eq!(choice_label("version", Some("2.0")), "2.0");
        assert_eq!(validate_sha256(" "), Ok(None));
        let sha = "AB".repeat(32);
        assert_eq!(validate_sha256(&sha), Ok(Some("ab".repeat(32))));
        assert_eq!(validate_sha256("abc"), Err(INVALID_SHA256));
        assert_eq!(validate_firmware_note(&"a".repeat(200)), Ok(()));
        assert_eq!(
            validate_firmware_note(&"a".repeat(201)),
            Err(INVALID_FIRMWARE_NOTE)
        );
        assert_eq!(upload_error(409), UPLOAD_BUSY_OR_PRESENT);
        assert_eq!(upload_error(413), UPLOAD_TOO_LARGE);
        assert_eq!(upload_error(422), UPLOAD_INVALID);
        assert_eq!(upload_error(507), UPLOAD_NO_SPACE);
        assert_eq!(upload_error(500), UPLOAD_FAILED);
        assert_eq!(
            firmware_reference_text(Some("acme"), "yealink/T54W"),
            "tenant acme (yealink/T54W)"
        );
        assert_eq!(
            firmware_reference_text(None, "yealink/T54W"),
            "piattaforma yealink/T54W"
        );
    }

    /// I testi passano dalla pulizia di `ManageError` (pannello e TUI).
    #[test]
    fn messages_and_fields_reach_the_ui() {
        use crate::server::{MANAGE_FIELDS, MANAGE_MESSAGES, ManageError};
        for message in MESSAGES {
            assert!(!message.contains("{}"), "{message}");
            assert!(MANAGE_MESSAGES.contains(&message), "{message}");
        }
        for field in FIELDS {
            assert!(MANAGE_FIELDS.contains(&field), "{field}");
            let error = ManageError::at(field, invalid_message(field));
            assert_eq!(error.sanitized(), error);
        }
        let error = ManageError::at("extension", conflict_message("extension"));
        assert_eq!(error.sanitized(), error);
        assert_eq!(conflict_message("mac"), MAC_TAKEN);
    }

    /// Badge dell'ultimo scaricamento con la maiuscola, come gli altri Badge
    /// del pannello («Accesa», «Da verificare»).
    #[test]
    fn directory_badges_are_capitalized() {
        for text in [DIRECTORY_TRUNCATED, DIRECTORY_SEARCH, DIRECTORY_UNCHANGED] {
            assert!(text.starts_with(char::is_uppercase), "{text}");
        }
    }
}
