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
/// Un interno senza nome; `{}`: il numero.
pub const INTERNAL_NUMBER: &str = "Interno {}";

pub const ACTION_HANGUP: &str = "Riaggancia";
pub const ACTION_HOLD: &str = "Metti in attesa";
pub const ACTION_RESUME: &str = "Riprendi";
pub const ACTION_TRANSFER: &str = "Trasferisci";
pub const ACTION_TRANSFER_COMPLETE: &str = "Completa il trasferimento";
pub const ACTION_TRANSFER_CANCEL: &str = "Annulla il trasferimento";

// ------------------------------------------------------- trasferimento ----

pub const TRANSFER_TITLE: &str = "Trasferisci la chiamata";
pub const TRANSFER_TO: &str = "Trasferisci a";
pub const TRANSFER_DESCRIPTION: &str =
    "Scrivi il numero o l'interno a cui passare la chiamata, poi scegli quando.";
/// Trasferimento `blind`, la scelta predefinita.
pub const TRANSFER_BLIND: &str = "Subito";
/// Trasferimento `attended`: prima si parla con la destinazione.
pub const TRANSFER_ATTENDED: &str = "Dopo aver parlato";

// ------------------------------------------------------ composizione ----

pub const DIAL_PLACEHOLDER: &str = "Numero o interno";
pub const DIAL_BUTTON: &str = "Chiama";
/// Titolo del tastierino.
pub const CARD_DIAL: &str = "Tastierino";
/// Tasto che cancella l'ultima cifra del display.
pub const DIAL_DELETE: &str = "Cancella l'ultima cifra";
/// Toni mandati durante la chiamata del browser: `{}` sono le cifre.
pub const DTMF_SENT: &str = "Toni inviati: {}";
/// Collegamento dal telefono al resto del pannello.
pub const PANEL_LINK: &str = "Pannello";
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
/// Etichette dei filtri dello storico (§13.4).
pub const FILTER_PERIOD: &str = "Periodo";
pub const FILTER_DIRECTION: &str = "Direzione";
/// Esito `no_answer` nel `Badge` dello storico, in evidenza (§13.4); il
/// filtro «Esito» tiene le etichette di oggi.
pub const OUTCOME_NO_ANSWER: &str = "Senza risposta";
pub const SEARCH_HISTORY: &str = "Cerca un numero";
pub const COL_WHEN: &str = "Quando";
/// Quando di oggi e di ieri; `{}`: l'ora («10:42»).
pub const TODAY_AT: &str = "oggi {}";
pub const YESTERDAY_AT: &str = "ieri {}";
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

/// Durata come orologio ([`crate::utils::clock`]: `m:ss`, `h:mm:ss` da
/// un'ora in su); [`NO_DURATION`] senza durata (chiamata non ancora
/// risposta). Un valore negativo (orologio del browser indietro) vale zero.
pub fn format_duration(seconds: Option<i64>) -> String {
    seconds.map_or_else(|| NO_DURATION.to_string(), crate::utils::clock)
}

/// Secondi dal 1970-01-01 e scostamento dal tempo universale (in secondi)
/// di una data RFC 3339 (`2026-12-13T10:42:05Z`, con i decimali facoltativi
/// e `Z` o `±hh:mm`); `None` se non lo è.
pub fn parse_rfc3339(text: &str) -> Option<(i64, i64)> {
    let bytes = text.as_bytes();
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut rest = &text[19..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = &fraction[digits..];
    }
    let offset = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let zone = rest.get(1..)?;
            if zone.len() != 5 || zone.as_bytes()[2] != b':' {
                return None;
            }
            let hours: i64 = zone[0..2].parse().ok()?;
            let minutes: i64 = zone[3..5].parse().ok()?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            sign * (hours * 3600 + minutes * 60)
        }
    };
    let local = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some((local - offset, offset))
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Giorni dal 1970-01-01 di una data civile (algoritmo di Howard Hinnant).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Data civile (anno, mese, giorno) dai giorni dal 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Quando, rispetto a `now`, nel fuso di `now` (le date del server sono in
/// UTC, `now` è l'ora del browser): «oggi 10:42», «ieri 18:03», poi data e
/// ora («10/12/2026 09:05»). [`NO_DURATION`] se una delle due non è una data
/// RFC 3339.
pub fn relative_day(ts: &str, now: &str) -> String {
    let (Some((at, _)), Some((current, offset))) = (parse_rfc3339(ts), parse_rfc3339(now)) else {
        return NO_DURATION.to_string();
    };
    let local = at + offset;
    let (day, seconds) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let today = (current + offset).div_euclid(86_400);
    let time = format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60);
    match today - day {
        0 => fill(TODAY_AT, &[&time]),
        1 => fill(YESTERDAY_AT, &[&time]),
        _ => {
            let (year, month, date) = civil_from_days(day);
            format!("{date:02}/{month:02}/{year} {time}")
        }
    }
}

/// Secondi fra due date RFC 3339 (`to` meno `from`); `None` se una delle
/// due non lo è.
pub fn seconds_between(from: &str, to: &str) -> Option<i64> {
    Some(parse_rfc3339(to)?.0 - parse_rfc3339(from)?.0)
}

/// L'altra parte di una chiamata: per un interno «Interno 167 · Anna
/// Bianchi» (o «Interno 167»), altrimenti nome e numero («Mario Rossi ·
/// +390212345678»), il solo numero o il solo nome; [`HIDDEN_NUMBER`] senza
/// nessuno dei due.
pub fn other_label(kind: &str, number: Option<&str>, name: Option<&str>) -> String {
    let number = number.map(str::trim).filter(|value| !value.is_empty());
    let name = name.map(str::trim).filter(|value| !value.is_empty());
    match (kind, number, name) {
        ("extension", Some(number), Some(name)) => fill(INTERNAL_PARTY, &[number, name]),
        ("extension", Some(number), None) => fill(INTERNAL_NUMBER, &[number]),
        (_, Some(number), Some(name)) => format!("{name} · {number}"),
        (_, Some(number), None) => number.to_string(),
        (_, None, Some(name)) => name.to_string(),
        (_, None, None) => HIDDEN_NUMBER.to_string(),
    }
}

/// Un messaggio del WebSocket degli avvisi (§10.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    /// L'interno legato alla sessione (`None`: nessuno).
    Hello(Option<String>),
    /// Gli argomenti toccati (`calls`, `extension`, `presence`).
    Changed(Vec<String>),
    /// Eventi persi o disponibilità del bus cambiata: rileggere tutto.
    Resync,
    Heartbeat,
}

/// Il messaggio del testo `text`; `None` per JSON rotto, tipo sconosciuto o
/// campi della forma sbagliata.
pub fn ws_message(text: &str) -> Option<WsMessage> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    match object.get("type")?.as_str()? {
        "hello" => match object.get("extension")? {
            serde_json::Value::Null => Some(WsMessage::Hello(None)),
            serde_json::Value::String(number) => Some(WsMessage::Hello(Some(number.clone()))),
            _ => None,
        },
        "changed" => {
            let topics = object.get("topics")?.as_array()?;
            topics
                .iter()
                .map(|topic| topic.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .map(WsMessage::Changed)
        }
        "resync" => Some(WsMessage::Resync),
        "heartbeat" => Some(WsMessage::Heartbeat),
        _ => None,
    }
}

/// Data RFC 3339 dei secondi `unix` nel fuso con lo scostamento `offset`
/// (secondi), per esempio `2026-12-13T10:42:05+01:00`: l'ora del browser
/// per [`relative_day`].
pub fn rfc3339_at(unix: i64, offset: i64) -> String {
    let local = unix + offset;
    let (year, month, day) = civil_from_days(local.div_euclid(86_400));
    let seconds = local.rem_euclid(86_400);
    let sign = if offset < 0 { '-' } else { '+' };
    let zone = offset.abs();
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60,
        zone / 3600,
        zone % 3600 / 60
    )
}

// ------------------------------------------------ numeri componibili ----

/// Lunghezza massima di un numero componibile senza il `+` iniziale.
pub const MAX_TARGET_DIGITS: usize = 32;

/// `to` è un numero componibile: `^\+?[0-9*#]{1,32}$` (spec del pezzo 5,
/// §7.2). È la prima difesa: il valore finisce in `Local/{to}@…`. La usa
/// anche il server (`services::call_control` la riesporta).
pub fn valid_target(to: &str) -> bool {
    let digits = to.strip_prefix('+').unwrap_or(to);
    (1..=MAX_TARGET_DIGITS).contains(&digits.len())
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'*' || b == b'#')
}

/// Il numero digitato com'è, ripulito (spec del pezzo 11, §11.2): `trim`,
/// via spazi, `-`, `.`, `/`, `(` e `)`; `None` se il risultato non è
/// componibile ([`valid_target`]). Nessuna traduzione di prefissi. La stessa
/// funzione nel browser (telefono nel browser, spec 12 §15.4) e nel server.
pub fn dialable(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.' | '/' | '(' | ')'))
        .collect();
    valid_target(&cleaned).then_some(cleaned)
}

/// Testo di una costante con `{}` riempito, nell'ordine, con `values`.
pub fn fill(template: &str, values: &[&str]) -> String {
    values.iter().fold(template.to_string(), |text, value| {
        text.replacen("{}", value, 1)
    })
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
    fn format_duration_cases() {
        assert_eq!(format_duration(None), "—");
        assert_eq!(format_duration(Some(0)), "0:00");
        assert_eq!(format_duration(Some(5)), "0:05");
        assert_eq!(format_duration(Some(65)), "1:05");
        assert_eq!(format_duration(Some(600)), "10:00");
        // Da un'ora in su: ore, minuti e secondi (U-11).
        assert_eq!(format_duration(Some(3725)), "1:02:05");
        // Un orologio del browser indietro rispetto al server: mai negativo.
        assert_eq!(format_duration(Some(-3)), "0:00");
    }

    #[test]
    fn relative_day_cases() {
        let now = "2026-12-13T15:00:00+01:00";
        assert_eq!(relative_day("2026-12-13T10:42:00+01:00", now), "oggi 10:42");
        // Le date del server sono in UTC: si leggono nel fuso di `now`.
        assert_eq!(relative_day("2026-12-13T09:42:00Z", now), "oggi 10:42");
        assert_eq!(relative_day("2026-12-13T09:42:00.250Z", now), "oggi 10:42");
        assert_eq!(relative_day("2026-12-12T17:03:00Z", now), "ieri 18:03");
        // Mezzanotte locale: il giorno è quello del fuso di `now`.
        assert_eq!(relative_day("2026-12-12T23:30:00Z", now), "oggi 00:30");
        assert_eq!(
            relative_day("2026-12-10T08:05:00Z", now),
            "10/12/2026 09:05"
        );
        // Un anno prima e il passaggio d'anno.
        assert_eq!(
            relative_day("2025-12-31T22:00:00Z", "2026-01-01T12:00:00+01:00"),
            "ieri 23:00"
        );
        assert_eq!(
            relative_day("2025-12-30T22:59:00Z", "2026-01-01T12:00:00+01:00"),
            "30/12/2025 23:59"
        );
        // Una data nel futuro (orologi disallineati) mostra data e ora.
        assert_eq!(
            relative_day("2026-12-14T10:00:00Z", now),
            "14/12/2026 11:00"
        );
        // Testo non valido: il trattino, mai un panic.
        assert_eq!(relative_day("ieri", now), "—");
        assert_eq!(relative_day("2026-12-13T10:42:00Z", "x"), "—");
        assert_eq!(relative_day("2026-13-40T10:42:00Z", now), "—");
    }

    #[test]
    fn rfc3339_round_trip() {
        assert_eq!(rfc3339_at(0, 0), "1970-01-01T00:00:00+00:00");
        let text = rfc3339_at(1_797_158_525, 3600);
        assert_eq!(text, "2026-12-13T11:42:05+01:00");
        assert_eq!(parse_rfc3339(&text), Some((1_797_158_525, 3600)));
        assert_eq!(
            rfc3339_at(1_797_158_525, -16_200),
            "2026-12-13T06:12:05-04:30"
        );
        assert_eq!(
            parse_rfc3339("2026-12-13T10:42:05Z"),
            Some((1_797_158_525, 0))
        );
        assert_eq!(
            seconds_between("2026-12-13T10:42:05Z", "2026-12-13T11:43:10+01:00"),
            Some(65)
        );
        assert_eq!(seconds_between("x", "2026-12-13T10:42:05Z"), None);
        for bad in [
            "2026-12-13",
            "2026-12-13T10:42:05",
            "2026-02-30T10:42:05Z",
            "2026-12-13T24:00:00Z",
            "2026-12-13T10:42:05.Z",
            "2026-12-13T10:42:05+0100",
            "2026-12-13T10:42:05+01:00x",
            "2026-1a-13T10:42:05Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn other_label_cases() {
        assert_eq!(
            other_label("extension", Some("167"), Some("Anna Bianchi")),
            "Interno 167 · Anna Bianchi"
        );
        assert_eq!(other_label("extension", Some("167"), None), "Interno 167");
        // Nome vuoto: nessun separatore in coda (intestazione della pagina).
        assert_eq!(
            other_label("extension", Some("100"), Some("")),
            "Interno 100"
        );
        assert_eq!(
            other_label("extension", Some("100"), Some("  ")),
            "Interno 100"
        );
        assert_eq!(
            other_label("external", Some("+390212345678"), Some("Mario Rossi")),
            "Mario Rossi · +390212345678"
        );
        assert_eq!(
            other_label("external", Some("+390212345678"), None),
            "+390212345678"
        );
        assert_eq!(
            other_label("tenant_number", Some("0212345678"), Some("")),
            "0212345678"
        );
        assert_eq!(other_label("external", None, Some("Mario")), "Mario");
        assert_eq!(other_label("external", None, None), "Numero nascosto");
        assert_eq!(other_label("extension", Some(""), None), "Numero nascosto");
    }

    #[test]
    fn ws_message_parsing() {
        assert_eq!(
            ws_message(r#"{"type":"hello","extension":"166"}"#),
            Some(WsMessage::Hello(Some("166".to_string())))
        );
        assert_eq!(
            ws_message(r#"{"type":"hello","extension":null}"#),
            Some(WsMessage::Hello(None))
        );
        assert_eq!(
            ws_message(r#"{"type":"changed","topics":["calls","presence"]}"#),
            Some(WsMessage::Changed(vec![
                "calls".to_string(),
                "presence".to_string()
            ]))
        );
        assert_eq!(ws_message(r#"{"type":"resync"}"#), Some(WsMessage::Resync));
        assert_eq!(
            ws_message(r#"{"type":"heartbeat"}"#),
            Some(WsMessage::Heartbeat)
        );
        // JSON rotto, tipo sconosciuto o forme sbagliate: nessun messaggio.
        for text in [
            "",
            "{",
            "null",
            "[]",
            r#"{"type":"hello"}"#,
            r#"{"type":"hello","extension":166}"#,
            r#"{"type":"changed"}"#,
            r#"{"type":"changed","topics":"calls"}"#,
            r#"{"type":"changed","topics":[1]}"#,
            r#"{"type":"bye"}"#,
            r#"{"kind":"resync"}"#,
        ] {
            assert_eq!(ws_message(text), None, "{text}");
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

    /// Pulizia e regola del §11.2 del pezzo 11, la stessa del server
    /// (`services::cti::dialable`, test `dialable_same_as_ui`).
    #[test]
    fn dialable_cases() {
        for (raw, expected) in [
            (" 06 1234-5678 ", Some("0612345678")),
            ("06.12/34", Some("061234")),
            ("(+39) 06 1234", Some("+39061234")),
            ("+39 333 1234567", Some("+393331234567")),
            ("*76", Some("*76")),
            ("*76#", Some("*76#")),
            ("12ab", None),
            ("", None),
            ("   ", None),
            ("+", None),
            ("06+12", None),
        ] {
            assert_eq!(dialable(raw).as_deref(), expected, "{raw:?}");
        }
        let max = "1".repeat(MAX_TARGET_DIGITS);
        assert_eq!(dialable(&max), Some(max.clone()));
        assert_eq!(dialable(&format!("+{max}")), Some(format!("+{max}")));
        assert_eq!(dialable(&"1".repeat(33)), None);
        assert!(valid_target("+39061234"));
        assert!(!valid_target("06 12"));
    }
}
