//! Testi e validazioni delle registrazioni delle chiamate (Fase 2, pezzo 6),
//! condivisi con la TUI: etichette delle origini, conservazione, avvisi e
//! indirizzo dell'esportazione del registro. Nessuna dipendenza dal server:
//! si compila anche per il browser.

/// Origini di una registrazione: valore del filtro (quello salvato nei
/// metadati) ed etichetta.
pub const ORIGINS: [(&str, &str); 6] = [
    ("inbound_route", "Rotta in entrata"),
    ("outbound_route", "Rotta in uscita"),
    ("queue", "Coda"),
    ("extension", "Interno"),
    ("on_demand", "Tasto in chiamata"),
    ("conference", "Sala"),
];

/// Etichetta di un tipo di origine; il valore stesso se sconosciuto.
pub fn origin_label(kind: &str) -> String {
    ORIGINS
        .iter()
        .find(|(value, _)| *value == kind)
        .map_or(kind, |(_, label)| label)
        .to_string()
}

/// Origine di un tratto in una frase: `Rotta in entrata Ufficio`, `Coda
/// Vendite`, `Interno 201`, `Tasto in chiamata dell'interno 201`.
pub fn origin_text(kind: &str, subject: &str) -> String {
    match kind {
        "on_demand" => format!("Tasto in chiamata dell'interno {subject}"),
        _ => format!("{} {subject}", origin_label(kind)),
    }
}

/// Giorni di conservazione ammessi.
pub const RETENTION_MIN_DAYS: u32 = 1;
pub const RETENTION_MAX_DAYS: u32 = 3650;
/// Conservazione predefinita del tenant.
pub const RETENTION_DEFAULT_DAYS: u32 = 30;

/// Errore del campo dei giorni di conservazione.
pub const INVALID_RETENTION_DAYS: &str = "Conservazione non valida: da 1 a 3650 giorni";

/// Sotto il campo dei giorni.
pub const RETENTION_HINT: &str = "Per quanti giorni si conservano le registrazioni, da 1 a 3650, contati dalla fine della registrazione. Le più vecchie si cancellano da sole, file compreso. Il registro delle chiamate ha una conservazione sua.";

/// I giorni del campo, se sono un numero intero ammesso.
pub fn parse_retention_days(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|days| (RETENTION_MIN_DAYS..=RETENTION_MAX_DAYS).contains(days))
}

/// Il testo dell'errore del campo dei giorni, se non è ammesso.
pub fn retention_error(text: &str) -> Option<&'static str> {
    parse_retention_days(text)
        .is_none()
        .then_some(INVALID_RETENTION_DAYS)
}

/// Domanda di conferma prima di salvare una conservazione più corta:
/// quante registrazioni verranno cancellate al prossimo giro. `None` se
/// nessuna.
pub fn retention_confirmation(count: u64) -> Option<String> {
    match count {
        0 => None,
        1 => Some(
            "Con questa conservazione verrà cancellata 1 registrazione, file compreso. L'operazione non si può annullare."
                .to_string(),
        ),
        count => Some(format!(
            "Con questa conservazione verranno cancellate {count} registrazioni, file compresi. L'operazione non si può annullare."
        )),
    }
}

/// Passo successivo della scheda della conservazione, dopo l'anteprima o
/// dopo «Conferma e salva».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionStep {
    /// Salva questi giorni.
    Save(u32),
    /// Chiede conferma per questi giorni, con le registrazioni che si
    /// cancellerebbero.
    Confirm(u32, u64),
    /// Il campo è cambiato: rifà l'anteprima con il nuovo valore.
    Preview(u32),
    /// Il campo non è più valido: nessuna azione.
    Nothing,
}

/// Dopo l'anteprima di `previewed` giorni (`count` registrazioni da
/// cancellare), con il campo che ora dice `current`: si salva o si chiede
/// conferma solo per i giorni dell'anteprima; se il campo è cambiato
/// nel frattempo si rifà l'anteprima.
pub fn after_retention_preview(previewed: u32, count: u64, current: &str) -> RetentionStep {
    match parse_retention_days(current) {
        Some(days) if days == previewed => {
            if retention_confirmation(count).is_some() {
                RetentionStep::Confirm(days, count)
            } else {
                RetentionStep::Save(days)
            }
        }
        Some(days) => RetentionStep::Preview(days),
        None => RetentionStep::Nothing,
    }
}

/// Alla conferma di `confirmed` giorni, con il campo che ora dice
/// `current`: si salvano esattamente i giorni dell'avviso; con un campo
/// cambiato si rifà l'anteprima, mai un salvataggio con un altro valore.
pub fn after_retention_confirm(confirmed: u32, current: &str) -> RetentionStep {
    match parse_retention_days(current) {
        Some(days) if days == confirmed => RetentionStep::Save(confirmed),
        Some(days) => RetentionStep::Preview(days),
        None => RetentionStep::Nothing,
    }
}

/// L'audio dell'avviso non è stato scelto: chi viene registrato sente un
/// bip. Compare nella pagina Registrazioni e accanto a ogni regola con
/// l'avviso acceso.
pub const ANNOUNCE_BEEP_WARNING: &str = "Nessun audio scelto per l'avviso: chi viene registrato sente un bip. Scegli un audio della libreria nella pagina Registrazioni.";

/// La frase dell'avviso senza il suggerimento: la TUI ci aggiunge il suo.
pub const ANNOUNCE_BEEP_BASE: &str =
    "Nessun audio scelto per l'avviso: chi viene registrato sente un bip.";

/// Suggerimento del pannello web (dopo [`ANNOUNCE_BEEP_BASE`]).
pub const ANNOUNCE_BEEP_WEB_HINT: &str =
    "Scegli un audio della libreria nella pagina Registrazioni.";

/// Suggerimento della TUI, che non sceglie l'audio dell'avviso.
pub const ANNOUNCE_BEEP_TUI_HINT: &str = "Si sceglie dal pannello web, nella pagina Registrazioni.";

/// Sotto la scelta dell'audio dell'avviso del tenant.
pub const ANNOUNCE_HINT: &str = "L'audio che si sente prima di collegare una chiamata registrata per regola. Ogni regola può usarne un altro.";

/// Etichetta del valore vuoto della scelta dell'audio.
pub const ANNOUNCE_NONE: &str = "Nessuno (un bip)";

/// Etichetta del valore vuoto nelle regole.
pub const ANNOUNCE_TENANT_DEFAULT: &str = "Quello del tenant";

/// Accanto all'opzione «Può registrare a richiesta» dell'interno.
pub const ON_DEMAND_NOTE: &str = "Durante la chiamata *1 avvia la registrazione e un secondo *1 la ferma, con un bip a entrambe le parti. Attenzione: chi digita *1 verso un risponditore esterno, per esempio un menu bancario, avvia la registrazione invece di mandare le cifre.";

/// Sotto la regola di registrazione dell'interno.
pub const EXTENSION_MODE_HINT: &str =
    "Quali chiamate dell'interno si registrano da sole, comprese quelle fra interni.";

/// Regole di registrazione di un interno: valore ed etichetta.
pub const EXTENSION_MODES: [(&str, &str); 4] = [
    ("none", "Nessuna"),
    ("inbound", "In entrata"),
    ("outbound", "In uscita"),
    ("all", "Tutte"),
];

/// Sotto l'interruttore «Registra» di una rotta o di una coda.
pub const RECORD_HINT: &str = "Si registra solo la conversazione, senza musica d'attesa né menu. Decidere di registrare non dà accesso ai file: servono i permessi sulle registrazioni.";

/// Sotto l'interruttore «Registra» di una sala.
pub const ROOM_RECORD_HINT: &str = "La registrazione parte con il primo partecipante e finisce quando la sala si svuota. A ognuno che entra la sala dice che è registrata.";

/// Sotto la scelta dell'audio di una sala.
pub const ROOM_SOUND_HINT: &str = "Vuoto: il suono di sistema «la conferenza è ora registrata». Altrimenti un audio della libreria.";

/// Elenco vuoto.
pub const EMPTY_TITLE: &str = "Nessuna registrazione";
pub const EMPTY_DESCRIPTION: &str = "Nessuna registrazione corrisponde ai filtri. Le chiamate si registrano con le opzioni «Registra» di rotte, code, interni e sale.";

/// Sotto il titolo della pagina.
pub const PAGE_DESCRIPTION: &str = "Le registrazioni delle chiamate, dalla più recente: ascolto, download e cancellazione. Ogni ascolto e ogni download lasciano una traccia nel registro delle operazioni.";

/// Il file non c'è più sul disco.
pub const FILE_MISSING: &str = "File mancante";

/// Intestazione della dimensione del file, uguale nel pannello e nella TUI.
pub const SIZE_LABEL: &str = "Peso";

/// Nel dettaglio di una chiamata registrata, se la registrazione non c'è più.
pub const DELETED_NOTE: &str = "Registrazione cancellata o scaduta.";

/// Sul pulsante «Esporta» del registro chiamate.
pub const EXPORT_HINT: &str = "Scarica la ricerca corrente in un file CSV, fino a 100.000 righe. Se ce ne sono di più, restringi i filtri.";

/// Spazio occupato, in byte, come `12,3 MB`.
pub fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
}

/// Indirizzo dell'esportazione CSV con i filtri della ricerca corrente (solo
/// quelli non vuoti): `GET /{tenant}/cdr/export`.
pub fn export_href(tenant: &str, filters: &[(&str, &str)]) -> String {
    let parts: Vec<String> = filters
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(name, value)| format!("{name}={}", encode(value.trim())))
        .collect();
    if parts.is_empty() {
        format!("/{tenant}/cdr/export")
    } else {
        format!("/{tenant}/cdr/export?{}", parts.join("&"))
    }
}

/// Codifica di un valore nell'indirizzo (percent-encoding dei byte non
/// sicuri).
fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_accepts_only_whole_days_in_range() {
        assert_eq!(parse_retention_days(" 30 "), Some(30));
        assert_eq!(parse_retention_days("1"), Some(1));
        assert_eq!(parse_retention_days("3650"), Some(3650));
        for wrong in ["0", "3651", "-1", "", "a", "1.5"] {
            assert_eq!(
                retention_error(wrong),
                Some(INVALID_RETENTION_DAYS),
                "{wrong}"
            );
        }
        assert_eq!(retention_error("30"), None);
    }

    /// M-b (revisione finale): la conferma salva i giorni dell'anteprima;
    /// un campo cambiato dopo l'anteprima ne chiede un'altra.
    #[test]
    fn retention_confirm_saves_only_the_previewed_days() {
        assert_eq!(after_retention_preview(7, 0, "7"), RetentionStep::Save(7));
        assert_eq!(
            after_retention_preview(7, 50, " 7 "),
            RetentionStep::Confirm(7, 50)
        );
        // L'anteprima di 7 arriva quando il campo dice già 1.
        assert_eq!(
            after_retention_preview(7, 50, "1"),
            RetentionStep::Preview(1)
        );
        assert_eq!(
            after_retention_preview(7, 50, "zero"),
            RetentionStep::Nothing
        );
        // Avviso per 7 giorni, campo cambiato in 1 prima di confermare.
        assert_eq!(after_retention_confirm(7, "7"), RetentionStep::Save(7));
        assert_eq!(after_retention_confirm(7, "1"), RetentionStep::Preview(1));
        assert_eq!(after_retention_confirm(7, ""), RetentionStep::Nothing);
    }

    #[test]
    fn beep_warning_is_base_plus_web_hint() {
        assert_eq!(
            ANNOUNCE_BEEP_WARNING,
            format!("{ANNOUNCE_BEEP_BASE} {ANNOUNCE_BEEP_WEB_HINT}")
        );
    }

    #[test]
    fn confirmation_names_the_count() {
        assert_eq!(retention_confirmation(0), None);
        assert!(
            retention_confirmation(1)
                .unwrap()
                .contains("1 registrazione,")
        );
        assert!(
            retention_confirmation(12)
                .unwrap()
                .contains("12 registrazioni")
        );
    }

    #[test]
    fn sizes_use_the_italian_comma() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(999), "999 B");
        assert_eq!(size_label(1_500), "1,5 kB");
        assert_eq!(size_label(12_300_000), "12,3 MB");
    }

    #[test]
    fn export_link_keeps_only_the_filled_filters() {
        assert_eq!(export_href("acme", &[("number", "")]), "/acme/cdr/export");
        assert_eq!(
            export_href(
                "acme",
                &[("number", "+39 06"), ("from", "2026-11-01"), ("to", "")]
            ),
            "/acme/cdr/export?number=%2B39%2006&from=2026-11-01"
        );
    }

    #[test]
    fn origin_texts_name_the_object() {
        assert_eq!(origin_text("queue", "Vendite"), "Coda Vendite");
        assert_eq!(
            origin_text("on_demand", "201"),
            "Tasto in chiamata dell'interno 201"
        );
        assert_eq!(origin_label("altro"), "altro");
    }
}
