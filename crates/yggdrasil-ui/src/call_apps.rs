//! Testi e validazioni di audio, IVR, ring group, code, follow-me,
//! parcheggio, paging e filtro segretaria, condivisi fra pannello web e TUI.

use crate::server::{DestinationType, RefusedExit};

/// Dove si sceglie una destinazione: decide quali tipi hanno senso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationContext {
    /// Rotte in entrata e regole orarie.
    Route,
    /// Opzioni e uscite dell'IVR.
    Ivr,
    /// Uscita del ring group.
    RingGroup,
    /// Uscite della coda: mai `external` (Ruling 6).
    QueueExit,
    /// Passi del follow-me.
    FollowMeStep,
    /// Riserva e uscita al timeout del parcheggio: mai `external` (il lotto
    /// non ha una classe per le uscite esterne).
    Parking,
    /// Uscita del filtro segretaria se nessuno risponde.
    SecretaryFilter,
}

/// Tipi di destinazione offerti in `context`.
pub fn destination_kinds(context: DestinationContext) -> Vec<DestinationType> {
    match context {
        DestinationContext::Route
        | DestinationContext::Ivr
        | DestinationContext::RingGroup
        | DestinationContext::SecretaryFilter => DestinationType::ALL.to_vec(),
        DestinationContext::QueueExit | DestinationContext::Parking => DestinationType::ALL
            .into_iter()
            .filter(|kind| *kind != DestinationType::External)
            .collect(),
        DestinationContext::FollowMeStep => vec![
            DestinationType::Extension,
            DestinationType::External,
            DestinationType::RingGroup,
            DestinationType::Queue,
        ],
    }
}

/// Quantità con il nome al singolare o al plurale («1 opzione», «2 opzioni»).
pub fn count_label(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Nome leggibile di chi usa un elemento (`"ivr menu"` → `"IVR menu"`); un
/// nome senza tipo (una rotta in entrata) resta com'è.
pub fn in_use_label(raw: &str) -> String {
    let Some((kind, name)) = raw.split_once(' ') else {
        return raw.to_string();
    };
    let label = match kind {
        "sound" => "Audio",
        "ivr" => "IVR",
        "ring_group" => "Ring group",
        "queue" => "Coda",
        "extension" => "Interno",
        "class" => "Classe",
        "schedule" => "Orario",
        "inbound_route" => "Rotta in entrata",
        "outbound_route" => "Rotta in uscita",
        "parking_lot" => "Lotto di parcheggio",
        "page_group" => "Gruppo di paging",
        "slot" => "Slot",
        "voicemail" => "Casella vocale",
        "conference" => "Conferenza",
        _ => return raw.to_string(),
    };
    format!("{label} {name}")
}

/// Avvisi per i tasti dell'IVR che sono l'inizio di un numero di interno:
/// con la composizione diretta l'IVR aspetta le cifre successive.
pub fn ivr_digit_overlaps(
    keys: &[String],
    extensions: &[String],
    direct_dial: bool,
) -> Vec<String> {
    if !direct_dial {
        return Vec::new();
    }
    keys.iter()
        .filter_map(|key| {
            extensions
                .iter()
                .find(|number| number.len() > key.len() && number.starts_with(key.as_str()))
                .map(|number| format!("l'opzione {key} è l'inizio dell'interno {number}"))
        })
        .collect()
}

/// Durata leggibile: `"1:05"` (vedi [`crate::utils::clock`]).
pub fn duration_label(ms: u32) -> String {
    crate::utils::clock(i64::from(ms / 1000))
}

/// Dimensione massima di un file audio (come il server).
pub const MAX_SOUND_FILE: u64 = 20 * 1024 * 1024;
/// File di un tipo non accettato.
pub const SOUND_WRONG_TYPE: &str = "Formato non accettato: scegli un file WAV o MP3.";
/// File oltre il limite.
pub const SOUND_TOO_LARGE: &str = "Il file supera i 20 MB.";

/// File che non si riesce a convertire.
pub const SOUND_INVALID: &str = "File non valido: servono un WAV o un MP3 di al massimo 10 minuti.";

/// Errore di un file scelto per il caricamento, prima di inviarlo.
pub fn sound_file_error(name: &str, size: u64) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    if !(name.ends_with(".wav") || name.ends_with(".mp3")) {
        return Some(SOUND_WRONG_TYPE);
    }
    (size > MAX_SOUND_FILE).then_some(SOUND_TOO_LARGE)
}

/// Istruzioni per registrare dal telefono con il codice `code`.
pub fn phone_record_instructions(code: &str) -> String {
    format!(
        "Da un interno autorizzato componi *77{code}: dopo il bip parla e chiudi con #, riascolta, poi premi 1 per salvare o 2 per ripetere."
    )
}

/// Nome di una strategia del ring group.
pub fn ring_strategy_label(value: &str) -> &'static str {
    match value {
        "all" => "Tutti insieme",
        "ordered" => "Uno alla volta, in ordine",
        "memory" => "A turno, dal successivo",
        _ => "Sconosciuta",
    }
}

/// Frase dell'avviso di un'uscita esterna rifiutata (Ruling 7): rotta e
/// trunk solo a chi può vederli.
pub fn refused_exit_text(exit: &RefusedExit) -> String {
    let route = exit.route.as_ref().map_or_else(
        || "su una rotta in uscita".to_string(),
        |route| format!("sulla rotta {route}"),
    );
    let trunk = exit.trunk.as_ref().map_or_else(
        || "il suo trunk".to_string(),
        |trunk| format!("il trunk {trunk}"),
    );
    format!(
        "{}: il numero {} verrebbe rifiutato {route}, perché {trunk} non accetta numeri non suoi e manca un CallerID. Attiva «Accetta numeri non miei» sul trunk o imposta un CallerID sulla rotta.",
        exit.step, exit.number
    )
}

/// Tasti usati da più di un'opzione dell'IVR, una volta ciascuno.
pub fn ivr_duplicate_keys(keys: &[String]) -> Vec<String> {
    let mut repeated: Vec<String> = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        if keys[..index].contains(key) && !repeated.contains(key) {
            repeated.push(key.clone());
        }
    }
    repeated
}

/// Cartella del server da cui la TUI importa gli audio: una sottocartella
/// per tenant, `<questa>/<slug>/`, fuori dai dati del servizio.
pub const SOUND_IMPORT_DIR: &str = "/srv/yggdrasil-import";
/// Unico errore per un file da importare mancante, illeggibile, non normale
/// o riservato: non dice se un percorso esiste.
pub const SOUND_IMPORT_UNAVAILABLE: &str =
    "File non disponibile: controlla il nome e che sia nella cartella di importazione del tenant.";
/// Spiegazione del campo del file da importare.
pub const SOUND_IMPORT_HINT: &str = "Solo il nome di un file WAV o MP3 (al massimo 20 MB e 10 minuti) nella cartella /srv/yggdrasil-import/<tenant>/ del server, leggibile dall'utente yggdrasil.";

/// Il nome di un file da importare è un nome solo: niente `/`, `..` o NUL.
pub fn sound_import_name_ok(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\0') && !name.contains("..")
}

pub const CALL_APP_NAME_HINT: &str = "Lettere, cifre e _. Non si potrà cambiare.";
pub const SOUND_NAME_HINT: &str =
    "Lettere, cifre e _, al massimo 64 caratteri. Non si potrà cambiare.";
pub const SOUND_CODE_HINT: &str =
    "Da 1 a 4 cifre: serve per registrare l'audio dal telefono con *77.";
pub const SOUND_NO_CODE: &str =
    "Dai un codice telefono all'audio per registrarlo da un interno autorizzato con *77.";
pub const SOUND_DELETE_DESCRIPTION: &str =
    "Il file e la voce spariscono. Un audio in uso non si può eliminare.";
pub const IVR_NUMBER_HINT: &str = "Senza numero l'IVR si raggiunge solo come destinazione.";
pub const IVR_DIRECT_HINT: &str =
    "Chi chiama può comporre il numero di un interno. Attesa fra le cifre: 2 secondi.";
pub const IVR_OPTIONS_DESCRIPTION: &str =
    "Ogni tasto porta a una destinazione; un tasto può anche tornare a questo menu.";
pub const IVR_DELETE_DESCRIPTION: &str =
    "Chi lo raggiunge non sentirà più il menu. Un IVR in uso non si può eliminare.";
pub const RING_NUMBER_HINT: &str = "Senza numero si raggiunge solo come destinazione.";
pub const RING_TIME_HINT: &str = "Per membro se uno alla volta, totale se tutti insieme.";
pub const RING_CONFIRM_HINT: &str = "Chi risponde da un numero esterno preme 1: la segreteria del cellulare non prende la chiamata.";
pub const RING_MEMBERS_DESCRIPTION: &str =
    "Interni del tenant e numeri esterni, nell'ordine in cui squillano.";
pub const RING_DELETE_DESCRIPTION: &str =
    "Gli interni restano. Un ring group in uso non si può eliminare.";
/// Strategie del ring group, nell'ordine in cui si offrono.
pub const RING_STRATEGIES: [&str; 3] = ["all", "ordered", "memory"];
pub const FOLLOW_ME_CONFIRM_HINT: &str =
    "Evita che la segreteria del cellulare prenda la chiamata.";
pub const QUEUE_LIVE_DESCRIPTION: &str = "Stato letto da Asterisk, aggiornato ogni pochi secondi.";
pub const QUEUE_NO_AGENTS: &str = "Nessun operatore: aggiungi membri o interni autorizzati.";
pub const QUEUE_EXITS_DESCRIPTION: &str = "Una coda non esce direttamente verso un numero esterno: per farlo usa un ring group con un membro esterno.";
pub const QUEUE_AGENTS_TEXT_HINT: &str =
    "Non hai accesso all'elenco degli interni: scrivi i numeri separati da virgole.";
pub const DESTINATION_FOREIGN_HINT: &str =
    "Questa destinazione resta com'è finché non ne scegli un'altra.";
pub const DESTINATION_NO_ITEMS: &str = "Nessun elemento di questo tipo: creane prima uno.";
pub const DESTINATION_NO_LIST: &str = "Non hai accesso all'elenco: scrivi il nome o il numero.";
pub const SOUND_NO_LIST: &str =
    "Non hai accesso all'elenco degli audio: scrivi il nome dell'audio.";
pub const EXTERNAL_CLASS_HINT: &str = "Decide da quali rotte in uscita può partire una chiamata mandata a un numero esterno. Non c'è un valore predefinito: senza classe l'uscita è rifiutata.";

/// Lingue dei messaggi di sistema: codice e nome.
pub const SYSTEM_LANGUAGES: [(&str, &str); 2] = [("it", "Italiano"), ("en", "Inglese")];

/// Nome di una lingua (il codice se non è fra quelle note).
pub fn language_label(code: &str) -> &str {
    SYSTEM_LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or(code, |(_, name)| name)
}

// --- Parcheggio, paging e filtro segretaria (Fase 2, pezzo 4) ---------------
//
// Gli intervalli sono quelli del dominio (`yggdrasil_telephony`), che non si
// compila per il browser: un test del server controlla che coincidano.

/// Slot di un lotto: da 1 a 100.
pub const LOT_SLOT_RANGE: (u32, u32) = (1, 100);
/// Secondi di parcheggio prima dell'uscita al timeout.
pub const LOT_TIMEOUT_RANGE: (u32, u32) = (10, 3600);
/// Numero di slot più alto ammesso.
pub const MAX_SLOT_NUMBER: u32 = 999_999;
/// Timeout predefinito di un lotto.
pub const LOT_DEFAULT_TIMEOUT: u32 = 120;
/// Slot di un lotto nuovo.
pub const LOT_DEFAULT_SLOTS: u32 = 10;
/// Membri di un gruppo di paging.
pub const PAGE_MEMBERS_RANGE: (usize, usize) = (1, 100);
/// Durata massima di un annuncio.
pub const PAGE_SECONDS_RANGE: (u32, u32) = (10, 3600);
/// Durata predefinita di un annuncio.
pub const PAGE_DEFAULT_SECONDS: u32 = 120;
/// Squillo di ogni segretaria.
pub const FILTER_RING_RANGE: (u32, u32) = (5, 120);
/// Squillo predefinito delle segretarie.
pub const FILTER_DEFAULT_RING: u32 = 20;
/// Segretarie di un interno, al massimo.
pub const MAX_SECRETARIES: usize = 20;

use crate::server::{
    INVALID_FILTER_RING, INVALID_FIRST_SLOT, INVALID_PAGE_MEMBERS, INVALID_PAGE_SECONDS,
    INVALID_PARK_TIMEOUT, INVALID_SECRETARIES, INVALID_SLOT_COUNT,
};

fn within(value: u32, (low, high): (u32, u32)) -> bool {
    (low..=high).contains(&value)
}

/// Errori `(campo, messaggio)` dei numeri di un lotto, nell'ordine dei campi.
pub fn lot_form_errors(
    first_slot: u32,
    slot_count: u32,
    timeout_s: u32,
) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    let last = u64::from(first_slot) + u64::from(slot_count.max(1)) - 1;
    if first_slot < 1 || last > u64::from(MAX_SLOT_NUMBER) {
        errors.push(("first_slot", INVALID_FIRST_SLOT));
    }
    if !within(slot_count, LOT_SLOT_RANGE) {
        errors.push(("slot_count", INVALID_SLOT_COUNT));
    }
    if !within(timeout_s, LOT_TIMEOUT_RANGE) {
        errors.push(("timeout_s", INVALID_PARK_TIMEOUT));
    }
    errors
}

/// Errori di un gruppo di paging con `members` membri.
pub fn page_form_errors(members: usize, max_seconds: u32) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    if !(PAGE_MEMBERS_RANGE.0..=PAGE_MEMBERS_RANGE.1).contains(&members) {
        errors.push(("members", INVALID_PAGE_MEMBERS));
    }
    if !within(max_seconds, PAGE_SECONDS_RANGE) {
        errors.push(("max_seconds", INVALID_PAGE_SECONDS));
    }
    errors
}

/// Errori di un filtro con `secretaries` segretarie.
pub fn filter_form_errors(
    secretaries: usize,
    ring_seconds: u32,
) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    if secretaries == 0 || secretaries > MAX_SECRETARIES {
        errors.push(("secretaries", INVALID_SECRETARIES));
    }
    if !within(ring_seconds, FILTER_RING_RANGE) {
        errors.push(("ring_seconds", INVALID_FILTER_RING));
    }
    errors
}

/// Slot di un lotto: `"701-710"`, o lo slot da solo.
pub fn slot_range_label(first_slot: u32, slot_count: u32) -> String {
    if slot_count <= 1 {
        return first_slot.to_string();
    }
    format!("{first_slot}-{}", first_slot.saturating_add(slot_count - 1))
}

/// Stato di uno slot nella vista dal vivo: `free`, `reserved`, `parked`,
/// `connected`.
pub fn park_state_label(state: &str) -> &'static str {
    match state {
        "free" => "Libero",
        "reserved" => "Prenotato",
        "parked" => "In attesa",
        "connected" => "Ripreso",
        _ => "Sconosciuto",
    }
}

/// Modalità di un gruppo di paging, nell'ordine in cui si offrono.
pub const PAGE_MODES: [&str; 2] = ["one_way", "two_way"];

pub fn page_mode_label(value: &str) -> &'static str {
    match value {
        "one_way" => "A senso unico: i membri ascoltano",
        "two_way" => "A due vie: tutti parlano",
        _ => "Sconosciuta",
    }
}

/// Risposte automatiche, nell'ordine in cui si offrono.
pub const AUTO_ANSWERS: [&str; 5] = ["auto", "call_info", "alert_info", "intercom", "none"];

pub fn auto_answer_label(value: &str) -> &'static str {
    match value {
        "auto" => "Automatica (Call-Info e Alert-Info)",
        "call_info" => "Solo Call-Info",
        "alert_info" => "Solo Alert-Info",
        "intercom" => "Intercom (Alert-Info: intercom)",
        "none" => "Nessuna: il telefono squilla",
        _ => "Sconosciuta",
    }
}

/// Strategie del filtro, nell'ordine in cui si offrono.
pub const FILTER_STRATEGIES: [&str; 2] = ["ring_all", "ordered"];

pub fn filter_strategy_label(value: &str) -> &'static str {
    match value {
        "ring_all" => "Tutte insieme",
        "ordered" => "Una alla volta, in ordine",
        _ => "Sconosciuta",
    }
}

/// Uscite del filtro se nessuna segretaria risponde.
pub const FILTER_EXITS: [&str; 3] = ["ring_target", "destination", "hangup"];

pub fn filter_exit_label(value: &str) -> &'static str {
    match value {
        "ring_target" => "Fa squillare l'interno filtrato",
        "destination" => "Va a una destinazione",
        "hangup" => "Riaggancia",
        _ => "Sconosciuta",
    }
}

/// Secondi leggibili: `"1:05"` (vedi [`crate::utils::clock`]).
pub fn seconds_label(seconds: u64) -> String {
    crate::utils::clock(i64::try_from(seconds).unwrap_or(i64::MAX))
}

pub const PARKING_DESCRIPTION: &str = "Chi trasferisce una chiamata al numero del lotto la mette in attesa sul primo slot libero; un interno la riprende componendo il numero dello slot.";
pub const PARKING_NUMBER_HINT: &str =
    "Si chiama con un trasferimento: la chiamata va sul primo slot libero.";
pub const PARKING_SLOTS_HINT: &str =
    "Numeri consecutivi a partire dal primo slot, da 1 a 100 slot.";
pub const PARKING_TIMEOUT_HINT: &str =
    "Da 10 a 3600 secondi; poi la chiamata esce come scelto qui sotto.";
pub const PARKING_RETURN_HINT: &str = "Se chi ha parcheggiato non risponde entro 30 secondi, o non è un interno, la chiamata va alla destinazione di riserva.";
pub const PARKING_FALLBACK_HINT: &str = "Obbligatoria: qui va la chiamata a lotto pieno o se chi ha parcheggiato non risponde. Mai un numero esterno.";
pub const PARKING_MUSIC_HINT: &str =
    "Classe di musica d'attesa di Asterisk; vuoto per quella predefinita.";
pub const PARKING_ANNOUNCE_HINT: &str = "Chi parcheggia sente il numero dello slot.";
pub const PARKING_SLOTS_DESCRIPTION: &str = "Assegna a un tasto BLF del telefono il numero dello slot: si accende quando lo slot è occupato e lo riprende con un tocco. Stato letto ogni pochi secondi.";
pub const PARKING_DELETE_DESCRIPTION: &str =
    "Gli slot spariscono. Un lotto con chiamate in attesa non si può eliminare.";
pub const PAGING_DESCRIPTION: &str =
    "Un numero che fa parlare chi chiama dagli altoparlanti dei telefoni dei membri.";
pub const PAGING_NUMBER_HINT: &str = "Si compone da un interno del tenant, mai da un trunk.";
pub const PAGING_SKIP_BUSY_HINT: &str = "Un membro già in chiamata non riceve l'annuncio.";
pub const PAGING_SECONDS_HINT: &str = "Da 10 a 3600 secondi: poi l'annuncio si chiude.";
pub const PAGING_MEMBERS_DESCRIPTION: &str =
    "Da 1 a 100 interni: squillano tutti i loro telefoni registrati, tranne quello di chi chiama.";
pub const PAGING_CLASSES_DESCRIPTION: &str =
    "Nessuna classe scelta: tutti gli interni del tenant possono chiamare il gruppo.";
pub const PAGING_DELETE_DESCRIPTION: &str = "Gli interni restano; il numero del gruppo si libera.";
pub const FILTER_DESCRIPTION: &str = "Le chiamate dirette all'interno passano prima dalle segretarie. Si attiva e si spegne anche dal telefono dell'interno con *47; la segretaria passa la chiamata trasferendola a *48 seguito dal numero dell'interno.";
pub const FILTER_SECRETARIES_DESCRIPTION: &str =
    "Da 1 a 20 interni. Le segretarie e l'interno stesso passano sempre, senza filtro.";
pub const FILTER_PASS_NUMBERS_DESCRIPTION: &str =
    "Numeri esterni o pattern (come _02X.) che arrivano direttamente all'interno.";
pub const FILTER_PASS_NUMBERS_HIDDEN: &str = "Numeri nascosti: solo chi ha il permesso sui dati personali li vede e li modifica. Salvando restano come sono.";
pub const FILTER_PASS_EXTENSIONS_DESCRIPTION: &str =
    "Interni del tenant che chiamano direttamente, senza passare dalle segretarie.";

// --- Caselle vocali, conferenze ed email (Fase 2, pezzo 5) -----------------

use crate::server::{
    INVALID_EMAIL, INVALID_ROOM_MEMBERS, INVALID_ROOM_NAME, INVALID_ROOM_NUMBER, INVALID_SMTP_FROM,
    INVALID_SMTP_HOST, INVALID_TEMPLATE, INVALID_VM_MESSAGES, INVALID_VM_PIN, INVALID_VM_SECONDS,
    ROOM_PIN_REQUIRED, VM_PIN_REQUIRED,
};

/// Durata massima di un messaggio, in secondi (come il dominio).
pub const VM_SECONDS_RANGE: (u32, u32) = (10, 600);
/// Messaggi che una casella tiene al massimo.
pub const VM_MESSAGES_RANGE: (u32, u32) = (1, 1000);
/// Cifre di un PIN di casella o di sala.
pub const VM_PIN_DIGITS: (usize, usize) = (4, 10);
pub const VM_DEFAULT_SECONDS: u32 = 180;
/// Squillo dell'interno prima della casella, in secondi (come il dominio).
pub const VM_RING_RANGE: (u32, u32) = (5, 120);
pub const VM_DEFAULT_RING: u32 = 20;
pub const VM_DEFAULT_MESSAGES: u32 = 100;
/// Partecipanti di una sala.
pub const ROOM_MEMBERS_RANGE: (u32, u32) = (2, 200);
pub const ROOM_DEFAULT_MEMBERS: u32 = 50;

/// Saluti di una destinazione `voicemail`, il predefinito per primo.
pub const VOICEMAIL_GREETINGS: [&str; 3] = ["unavailable", "busy", "none"];

/// Rotte in entrata: il modulo non cambia il saluto della casella.
pub const GREETING_KEPT: &str = "Il saluto resta quello salvato per questa rotta.";

/// Saluto in italiano.
pub fn greeting_label(value: &str) -> &'static str {
    match value {
        "busy" => "Occupato",
        "none" => "Nessuno, solo il bip",
        _ => "Non disponibile",
    }
}

/// `true` per un PIN di 4-10 cifre.
pub fn pin_text_valid(pin: &str) -> bool {
    (VM_PIN_DIGITS.0..=VM_PIN_DIGITS.1).contains(&pin.len())
        && pin.chars().all(|c| c.is_ascii_digit())
}

/// Indirizzo email accettato dal dominio: uno solo, senza spazi né
/// separatori.
pub fn email_text_valid(email: &str) -> bool {
    email.len() <= 254
        && email
            .chars()
            .all(|c| !c.is_control() && !c.is_whitespace() && c != ',' && c != ';')
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
}

/// Errori `(campo, messaggio)` della casella. `pin`: il PIN scritto ora
/// (vuoto: resta quello salvato); `pin_set`: ne esiste già uno;
/// `ring_seconds`: lo squillo dell'interno prima della casella.
pub fn voicemail_box_errors(
    enabled: bool,
    pin: &str,
    pin_set: bool,
    email: &str,
    max_seconds: u32,
    max_messages: u32,
    ring_seconds: u32,
) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    if !pin.is_empty() && !pin_text_valid(pin) {
        errors.push(("pin", INVALID_VM_PIN));
    } else if enabled && pin.is_empty() && !pin_set {
        errors.push(("pin", VM_PIN_REQUIRED));
    }
    let email = email.trim();
    if !email.is_empty() && !email_text_valid(email) {
        errors.push(("email", INVALID_EMAIL));
    }
    if !within(max_seconds, VM_SECONDS_RANGE) {
        errors.push(("max_seconds", INVALID_VM_SECONDS));
    }
    if !within(max_messages, VM_MESSAGES_RANGE) {
        errors.push(("max_messages", INVALID_VM_MESSAGES));
    }
    if !within(ring_seconds, VM_RING_RANGE) {
        errors.push(("ring_seconds", INVALID_FILTER_RING));
    }
    errors
}

/// PIN di una sala nel modulo: scritto ora, tolto o lasciato com'è.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomPin<'a> {
    pub typed: &'a str,
    pub clear: bool,
    pub set: bool,
}

impl RoomPin<'_> {
    /// Ci sarà un PIN dopo il salvataggio.
    pub fn present(self) -> bool {
        !self.typed.is_empty() || (self.set && !self.clear)
    }
}

/// Errori `(campo, messaggio)` di una sala.
pub fn room_form_errors(
    number: &str,
    name: &str,
    user_pin: RoomPin<'_>,
    admin_pin: RoomPin<'_>,
    max_members: u32,
    trunk_reachable: bool,
) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    let number = number.trim();
    if number.is_empty() || number.len() > 64 || !number.chars().all(|c| c.is_ascii_digit()) {
        errors.push(("number", INVALID_ROOM_NUMBER));
    }
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        errors.push(("name", INVALID_ROOM_NAME));
    }
    if !user_pin.typed.is_empty() && !pin_text_valid(user_pin.typed) {
        errors.push(("user_pin", INVALID_VM_PIN));
    } else if trunk_reachable && !user_pin.present() {
        errors.push(("user_pin", ROOM_PIN_REQUIRED));
    }
    if !admin_pin.typed.is_empty() && !pin_text_valid(admin_pin.typed) {
        errors.push(("admin_pin", INVALID_VM_PIN));
    }
    if !within(max_members, ROOM_MEMBERS_RANGE) {
        errors.push(("max_members", INVALID_ROOM_MEMBERS));
    }
    errors
}

/// Errori `(campo, messaggio)` del server SMTP.
pub fn smtp_form_errors(host: &str, port: u32, from: &str) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    let host = host.trim();
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    if !host_ok {
        errors.push(("host", INVALID_SMTP_HOST));
    }
    if !within(port, (1, 65535)) {
        errors.push(("port", crate::server::INVALID_PORT));
    }
    if !email_text_valid(from.trim()) {
        errors.push(("from", INVALID_SMTP_FROM));
    }
    errors
}

/// Errori del modello dell'email.
pub fn template_form_errors(subject: &str) -> Vec<(&'static str, &'static str)> {
    if subject.trim().is_empty() {
        vec![("subject", INVALID_TEMPLATE)]
    } else {
        Vec::new()
    }
}

/// Sicurezza della connessione SMTP, la predefinita per prima.
pub const SMTP_SECURITIES: [&str; 3] = ["starttls", "tls", "none"];

pub fn smtp_security_label(value: &str) -> &'static str {
    match value {
        "tls" => "TLS dalla connessione (di solito porta 465)",
        "none" => "Nessuna cifratura",
        _ => "STARTTLS (di solito porta 587)",
    }
}

/// «1 nuovo · 2 vecchi».
pub fn message_counts_label(new: usize, old: usize) -> String {
    format!(
        "{} · {}",
        count_label(new, "nuovo", "nuovi"),
        count_label(old, "vecchio", "vecchi")
    )
}

/// Cartella di un messaggio in italiano.
pub fn folder_label(folder: &str) -> &'static str {
    if folder == "old" { "Vecchio" } else { "Nuovo" }
}

/// Ruolo di chi è in sala.
pub fn room_role_label(role: &str) -> &'static str {
    if role == "admin" {
        "Moderatore"
    } else {
        "Partecipante"
    }
}

pub const VOICEMAIL_DESCRIPTION: &str = "Le caselle vocali degli interni, con i messaggi nuovi e vecchi. Ogni casella si configura dalla pagina del suo interno.";
pub const VOICEMAIL_BOX_DESCRIPTION: &str = "La segreteria dell'interno: chi chiama lascia un messaggio, l'interno lo ascolta con *97 dal suo telefono o con *98 da qualunque telefono del tenant.";
pub const VOICEMAIL_PIN_HINT: &str = "Da 4 a 10 cifre. Il PIN non si mostra mai: scrivine uno nuovo per cambiarlo, lascia vuoto per tenerlo.";
pub const VOICEMAIL_EMAIL_HINT: &str =
    "Un indirizzo a cui mandare l'avviso di ogni messaggio nuovo. Vuoto: nessun avviso.";
pub const VOICEMAIL_ATTACH_HINT: &str = "L'avviso porta il messaggio come allegato.";
pub const VOICEMAIL_DELETE_AFTER_HINT: &str =
    "Il messaggio si cancella dalla casella solo a invio riuscito con l'audio allegato.";
pub const VOICEMAIL_ASK_PIN_HINT: &str =
    "Con *97 dal telefono dell'interno chiede il PIN; spento, entra subito.";
pub const VOICEMAIL_FALLBACKS_DESCRIPTION: &str =
    "Quando una chiamata all'interno finisce nella casella. Valgono con la casella attiva.";
pub const VOICEMAIL_NO_ANSWER_HINT: &str =
    "Squilla per il tempo scelto, poi il saluto «non disponibile».";
pub const VOICEMAIL_BUSY_HINT: &str = "L'interno è già in chiamata: il saluto «occupato».";
pub const VOICEMAIL_UNAVAILABLE_HINT: &str =
    "Nessun telefono registrato: il saluto «non disponibile».";
pub const VOICEMAIL_RING_HINT: &str = "Da 5 a 120 secondi, con «Se non risponde» acceso.";
pub const VOICEMAIL_GREETINGS_HINT: &str =
    "I saluti si registrano dal telefono, entrando nella casella con *97.";
pub const VOICEMAIL_LISTEN_HIDDEN: &str =
    "Ascolto e download sono solo per chi ha il permesso sui dati personali.";
pub const CONFERENCES_DESCRIPTION: &str = "Sale in cui più persone parlano insieme: si entra componendo il numero della sala, con il PIN se ne ha uno.";
pub const ROOM_NUMBER_HINT: &str = "Solo cifre: si compone da un telefono. Non si potrà cambiare.";
pub const ROOM_PIN_HINT: &str = "Facoltativo, da 4 a 10 cifre. Il PIN non si mostra mai: scrivine uno nuovo per cambiarlo, lascia vuoto per tenerlo.";
pub const ROOM_TRUNK_HINT: &str =
    "Una rotta in entrata può portare qui chiamate da fuori: serve il PIN dei partecipanti.";
pub const ROOM_LIVE_DESCRIPTION: &str = "Chi è in sala ora, letto ogni pochi secondi. Dal telefono: 1 silenzia o riattiva, * (moderatore) blocca la sala, # esce.";
pub const ROOM_DELETE_DESCRIPTION: &str =
    "Il numero della sala si libera. Una sala usata come destinazione non si può eliminare.";
pub const SMTP_DESCRIPTION: &str = "Il server che spedisce gli avvisi dei messaggi vocali. Senza, si usa quello della piattaforma, se c'è.";
pub const SMTP_PASSWORD_HINT: &str = "La password non si mostra mai: scrivine una nuova per cambiarla, lascia vuoto per tenerla. Se cambi host, porta, utente o sicurezza va scritta di nuovo.";
pub const TEMPLATE_DESCRIPTION: &str =
    "Oggetto e testo dell'avviso. Segnaposti: {mailbox}, {caller}, {duration}, {date}.";
