//! Testi, etichette e validazioni dei telefoni e del provisioning (Fase 3,
//! pezzo 1), condivisi fra il pannello web, la TUI e il server. Nessuna
//! dipendenza dal server: si compila anche per il browser.
//!
//! [`MODELS`] è una copia del catalogo del dominio
//! (`yggdrasil_telephony::provisioning::MODELS`): un test del server
//! verifica che coincidano. [`parse_mac`] accetta le stesse forme di
//! `Mac::parse`.

// ------------------------------------------------------------ titoli ----

/// Titolo della pagina dei telefoni del tenant.
pub const PAGE_TITLE: &str = "Telefoni";
/// Titolo della pagina di piattaforma del provisioning.
pub const PLATFORM_TITLE: &str = "Provisioning";
/// Schede della pagina dei telefoni.
pub const TAB_PHONES: &str = "Telefoni";
pub const TAB_UNKNOWN: &str = "Sconosciuti";
pub const TAB_SETTINGS: &str = "Impostazioni";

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

/// Catalogo dei modelli: (produttore, modello), nell'ordine del dominio.
pub const MODELS: [(&str, &str); 47] = [
    ("yealink", "T31P"),
    ("yealink", "T31G"),
    ("yealink", "T33G"),
    ("yealink", "T43U"),
    ("yealink", "T44U"),
    ("yealink", "T46U"),
    ("yealink", "T48U"),
    ("yealink", "T53"),
    ("yealink", "T53W"),
    ("yealink", "T54W"),
    ("yealink", "T57W"),
    ("yealink", "W60B"),
    ("yealink", "W70B"),
    ("yealink", "W80B"),
    ("snom", "D713"),
    ("snom", "D717"),
    ("snom", "D735"),
    ("snom", "D785"),
    ("snom", "D862"),
    ("snom", "D865"),
    ("grandstream", "GRP2602"),
    ("grandstream", "GRP2612"),
    ("grandstream", "GRP2613"),
    ("grandstream", "GRP2614"),
    ("grandstream", "GRP2615"),
    ("grandstream", "GRP2616"),
    ("grandstream", "GXP1628"),
    ("grandstream", "GXP1630"),
    ("grandstream", "GXP2135"),
    ("grandstream", "GXP2160"),
    ("grandstream", "GXP2170"),
    ("fanvil", "X3U"),
    ("fanvil", "X4U"),
    ("fanvil", "X5U"),
    ("fanvil", "X6U"),
    ("fanvil", "X210"),
    ("poly", "VVX150"),
    ("poly", "VVX250"),
    ("poly", "VVX350"),
    ("poly", "VVX450"),
    ("poly", "EdgeE220"),
    ("poly", "EdgeE350"),
    ("poly", "EdgeE450"),
    ("poly", "EdgeE550"),
    ("gigaset", "N610"),
    ("gigaset", "N670"),
    ("gigaset", "N870"),
];

/// Trasporti SIP: valore ed etichetta.
pub const TRANSPORTS: [(&str, &str); 2] = [("udp", "UDP"), ("tcp", "TCP")];

/// Lingue dei telefoni: valore ed etichetta.
pub const LANGUAGES: [(&str, &str); 2] = [("it", "Italiano"), ("en", "Inglese")];

/// Schema dell'ultimo scaricamento: valore ed etichetta.
pub const SCHEMES: [(&str, &str); 2] = [("https", "HTTPS"), ("http", "HTTP in chiaro")];

/// Avvisi della pagina del telefono: valore (serde di `PhoneWarning`) ed
/// etichetta, nell'ordine in cui il servizio li dà.
pub const WARNINGS: [(&str, &str); 4] = [
    ("provisioning_spento", WARNING_PROVISIONING_OFF),
    ("scaricato_in_http", WARNING_FETCHED_OVER_HTTP),
    ("fuori_reti_ammesse", WARNING_OUTSIDE_NETWORKS),
    ("mai_scaricato", WARNING_NEVER_FETCHED),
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

/// Modelli di un produttore, nell'ordine del catalogo.
pub fn models_of(vendor: &str) -> impl Iterator<Item = &'static str> + '_ {
    MODELS
        .iter()
        .filter(move |(v, _)| *v == vendor)
        .map(|(_, model)| *model)
}

/// Il modello è nel catalogo per quel produttore.
pub fn is_known_model(vendor: &str, model: &str) -> bool {
    MODELS.iter().any(|(v, m)| *v == vendor && *m == model)
}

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

/// Tutti i messaggi d'errore dei telefoni che la UI può mostrare (elenco
/// chiuso: confluiscono in `MANAGE_MESSAGES`).
pub const MESSAGES: [&str; 13] = [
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
];

/// Campi dei moduli dei telefoni e del provisioning (gli stessi di
/// `ServiceError` del servizio e della REST).
pub const FIELDS: [&str; 12] = [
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
        assert_eq!(models_of("snom").count(), 6);
        assert_eq!(models_of("yealink").count(), 14);
        assert_eq!(models_of("grandstream").count(), 11);
        assert_eq!(models_of("fanvil").count(), 5);
        assert_eq!(models_of("poly").count(), 8);
        assert_eq!(models_of("gigaset").count(), 3);
        assert!(is_known_model("yealink", "T54W"));
        assert!(!is_known_model("snom", "T54W"));
        for (vendor, _) in MODELS {
            assert!(VENDORS.iter().any(|(v, _)| *v == vendor), "{vendor}");
        }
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
