//! Testi e validazioni di audio, IVR, ring group, code e follow-me, condivisi
//! fra pannello web e TUI.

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
}

/// Tipi di destinazione offerti in `context`.
pub fn destination_kinds(context: DestinationContext) -> Vec<DestinationType> {
    match context {
        DestinationContext::Route | DestinationContext::Ivr | DestinationContext::RingGroup => {
            DestinationType::ALL.to_vec()
        }
        DestinationContext::QueueExit => DestinationType::ALL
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

/// Durata leggibile: `"1:05"`.
pub fn duration_label(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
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
