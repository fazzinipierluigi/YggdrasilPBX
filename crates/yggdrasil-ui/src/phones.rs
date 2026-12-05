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
pub const TRANSPORTS: [(&str, &str); 2] = [("udp", "UDP"), ("tcp", "TCP")];

/// Lingue dei telefoni: valore ed etichetta.
pub const LANGUAGES: [(&str, &str); 2] = [("it", "Italiano"), ("en", "Inglese")];

/// Schema dell'ultimo scaricamento: valore ed etichetta.
pub const SCHEMES: [(&str, &str); 2] = [("https", "HTTPS"), ("http", "HTTP in chiaro")];

/// Avvisi della pagina del telefono: valore (serde di `PhoneWarning`, per
/// i tasti il `type` di `KeyWarning`) ed etichetta, nell'ordine in cui il
/// servizio li dà. Il testo con la posizione dei tasti: [`key_warning_text`].
pub const WARNINGS: [(&str, &str); 8] = [
    ("provisioning_spento", WARNING_PROVISIONING_OFF),
    ("scaricato_in_http", WARNING_FETCHED_OVER_HTTP),
    ("fuori_reti_ammesse", WARNING_OUTSIDE_NETWORKS),
    ("mai_scaricato", WARNING_NEVER_FETCHED),
    ("tasto_orfano", WARNING_ORPHAN_KEY),
    ("linea_senza_interno", WARNING_LINE_WITHOUT_EXTENSION),
    ("modulo_non_montato", WARNING_MODULE_NOT_MOUNTED),
    ("codice_coda_senza_code", WARNING_QUEUE_CODE_WITHOUT_QUEUES),
];
pub const WARNING_PROVISIONING_OFF: &str =
    "Il provisioning è spento: la piattaforma non ha impostato l'URL pubblico o manca l'host SIP";
pub const WARNING_FETCHED_OVER_HTTP: &str = "L'ultima configurazione è stata scaricata in HTTP in chiaro: la password SIP è passata leggibile";
pub const WARNING_OUTSIDE_NETWORKS: &str = "L'ultimo scaricamento viene da un IP fuori dalle «Reti ammesse» dell'interno: il telefono non potrà registrarsi";
pub const WARNING_NEVER_FETCHED: &str = "Il telefono non ha ancora scaricato la configurazione";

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
pub const KEY_KINDS: [(&str, &str); 5] = [
    ("line", "Linea"),
    ("blf", "BLF interno"),
    ("park", "Parcheggio"),
    ("speed_dial", "Chiamata rapida"),
    ("service", "Codice di servizio"),
];
/// Posizione senza tasto (primo valore del Select del tipo, valore vuoto).
pub const KEY_EMPTY: &str = "Nessun tasto";

/// Azioni dei tasti effettivi (quelli che il file scrive): valore (serde di
/// `KeyAction`) ed etichetta.
pub const KEY_ACTIONS: [(&str, &str); 3] = [
    ("line", "Linea"),
    ("blf", "BLF"),
    ("speed_dial", "Chiamata rapida"),
];

/// Codici di servizio: valore (serde di `ServiceCode`), numero da comporre
/// ed etichetta predefinita del tasto (le stesse del dominio).
pub const SERVICE_CODES: [(&str, &str, &str); 5] = [
    ("hotdesk_login", "*11", "Accedi postazione"),
    ("hotdesk_logout", "*12", "Esci postazione"),
    ("queue_toggle", "*45", "Code"),
    ("queue_pause", "*46", "Pausa code"),
    ("voicemail", "*97", "Segreteria"),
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

// ------------------------------------------------------------ errori ----

pub const INVALID_MAC: &str =
    "MAC non valido: 12 cifre esadecimali, con o senza i separatori : - o .";
pub const INVALID_VENDOR: &str = "Produttore non valido: sceglierne uno dell'elenco";
pub const INVALID_MODEL: &str =
    "Modello non valido: sceglierne uno del catalogo per il produttore scelto";
pub const INVALID_TRANSPORT: &str = "Trasporto non valido: UDP o TCP";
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

/// Tutti i messaggi d'errore dei telefoni che la UI può mostrare (elenco
/// chiuso: confluiscono in `MANAGE_MESSAGES`).
pub const MESSAGES: [&str; 35] = [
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
];

/// Campi dei moduli dei telefoni e del provisioning (gli stessi di
/// `ServiceError` del servizio e della REST).
pub const FIELDS: [&str; 20] = [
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

#[cfg(test)]
mod tests {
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
}
