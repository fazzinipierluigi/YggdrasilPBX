//! Testi e conversioni pure degli attuatori (Fase 5, pezzo 2, spec §13-§14 e
//! §18), condivisi fra il pannello web, la TUI e il server. Nessuna
//! dipendenza dal server, quindi si compila anche per il browser.
//!
//! Qui stanno anche le regole dell'editor dei passi che non toccano la
//! pagina: i percorsi dei passi (`2.then.0`), le operazioni sulla lista
//! (aggiungi, sposta, togli) e la traduzione dei percorsi degli errori del
//! 422 in testo («Passo 3 → Allora → passo 1: …»).

use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::{
    AuthMode, CondOp, Condition, Extract, FormField, GotoStep, HeaderTemplate, HttpMethod, IfStep,
    Match, PlayStep, ReadDigitsStep, SetStep, Step, WaitStep,
};

// ------------------------------------------------------------ titoli ----

/// Voce della barra e titolo della pagina.
pub const TITLE: &str = "Attuatori";
pub const DESCRIPTION: &str =
    "Interni che eseguono una sequenza di passi: chiamate HTTP, audio, cifre, destinazioni.";

// ----------------------------------------------------------- colonne ----

pub const COL_NUMBER: &str = "Numero";
pub const COL_NAME: &str = "Nome";
pub const COL_STATE: &str = "Stato";
pub const COL_STEPS: &str = "Passi";
pub const COL_LAST: &str = "Ultima esecuzione";
pub const COL_STARTED: &str = "Inizio";
pub const COL_DURATION: &str = "Durata";
pub const COL_OUTCOME: &str = "Esito";
pub const COL_CALLER: &str = "Chiamante";
pub const COL_DIALED: &str = "Chiamato";

pub const STATE_ON: &str = "Attivo";
pub const STATE_OFF: &str = "Spento";
/// Cella vuota.
pub const NONE: &str = "—";
/// Numero nascosto a chi non ha `PersonalData: Lettura`.
pub const MASKED: &str = "Nascosto";

// -------------------------------------------------------- stato vuoto ----

pub const EMPTY_TITLE: &str = "Nessun attuatore";
pub const EMPTY_DESCRIPTION: &str =
    "Gli attuatori che crei compaiono qui: ognuno ha un numero che si può chiamare.";
pub const LOAD_MORE: &str = "Carica altri";
pub const NO_RUNS_TITLE: &str = "Nessuna esecuzione";
pub const NO_RUNS_DESCRIPTION: &str =
    "Le chiamate che raggiungono l'attuatore compaiono qui per sette giorni.";

// ----------------------------------------------------------- schede ----

/// Schede della pagina di un attuatore: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 3] = [
    ("passi", "Passi"),
    ("impostazioni", "Impostazioni"),
    ("esecuzioni", "Esecuzioni"),
];

// ----------------------------------------------------------- azioni ----

pub const NEW_ACTUATOR: &str = "Nuovo attuatore";
pub const NEW_DESCRIPTION: &str =
    "Parte con un solo passo, il riaggancio: i passi si scrivono nella pagina dell'attuatore.";
pub const DELETE: &str = "Elimina";
pub const DELETE_DESCRIPTION: &str = "L'attuatore e il suo registro spariscono. Se una rotta, un IVR o altro porta a questo numero, l'eliminazione è rifiutata.";
pub const CANCEL: &str = "Annulla";
pub const CREATE: &str = "Crea";
pub const SAVE: &str = "Salva";
pub const APPLY: &str = "Applica";
pub const EDIT_STEP: &str = "Modifica il passo";
pub const ADD_STEP: &str = "Aggiungi passo";
pub const MOVE_UP: &str = "Sposta in su";
pub const MOVE_DOWN: &str = "Sposta in giù";
pub const REMOVE_STEP: &str = "Togli il passo";
pub const LOAD_RUN: &str = "Apri";
pub const BACK_TO_RUNS: &str = "Torna alle esecuzioni";

// ------------------------------------------------------------- campi ----

pub const FIELD_NUMBER: &str = "Numero";
pub const FIELD_NUMBER_HINT: &str =
    "Lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare.";
pub const FIELD_NAME: &str = "Nome";
pub const FIELD_NAME_HINT: &str = "Da 1 a 64 caratteri, unico nel tenant (maiuscole ignorate).";
pub const FIELD_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_ENABLED: &str = "Attivo";
pub const FIELD_ENABLED_HINT: &str = "Spento, l'attuatore non risponde: nessuna esecuzione parte.";
pub const FIELD_EXTENSIONS: &str = "Interni ammessi";
pub const FIELD_EXTENSIONS_HINT: &str = "Numeri degli interni che possono chiamarlo, uno per riga o separati da virgola. Vuoto: lo raggiunge chiunque lo chiami dal dialplan.";
pub const FIELD_CLASS: &str = "Classe per le uscite esterne";
pub const FIELD_CLASS_HINT: &str = "Serve se un passo manda la chiamata a un numero esterno.";
pub const FIELD_ERROR_SOUND: &str = "Audio d'errore";
pub const FIELD_ERROR_SOUND_HINT: &str =
    "Riprodotto se la sequenza fallisce. Vuoto: l'audio di sistema «ss-noservice».";
pub const FIELD_TOTAL: &str = "Tempo complessivo (secondi)";
pub const FIELD_TOTAL_HINT: &str =
    "Da 10 a 900. Passato questo tempo la chiamata va all'audio d'errore.";
/// Scelta vuota di un `Select`.
pub const CHOICE_NONE: &str = "Nessuno";

// -------------------------------------------------------------- passi ----

pub const STEPS_TITLE: &str = "Sequenza dei passi";
/// L'editor dei passi aperto da chi non ha `Scrittura`.
pub const STEPS_READ_ONLY: &str =
    "Sola lettura: per cambiare i passi serve il permesso di scrittura.";
pub const STEPS_DESCRIPTION: &str = "I passi si eseguono in ordine. Una condizione ha due rami; una richiesta HTTP può avere i passi da fare se fallisce.";
pub const NO_STEPS: &str = "Nessun passo: la chiamata cade subito sull'audio d'errore.";
pub const NO_BRANCH_STEPS: &str = "Nessun passo.";
pub const BRANCH_THEN: &str = "Allora";
pub const BRANCH_ELSE: &str = "Altrimenti";
pub const BRANCH_ON_ERROR: &str = "In caso di errore";
pub const STEPS_SAVED_DONE: &str = "Passi salvati.";
pub const SETTINGS_SAVED_DONE: &str = "Impostazioni salvate.";
pub const CREATED_DONE: &str = "Attuatore creato.";
pub const DELETED_DONE: &str = "Attuatore eliminato.";
pub const PROBLEMS_TITLE: &str = "Credenziali da sistemare";
pub const ROWS_TITLE: &str = "I passi non sono validi";
pub const ROWS_DESCRIPTION: &str = "Correggi le righe seguenti e salva di nuovo.";
pub const STEP_FORM_ERROR_TITLE: &str = "Il passo non è completo";
pub const NO_SECRETS_LIST: &str = "Per usare una credenziale servono i permessi «Credenziali: Elenco» (per sceglierla) e «Credenziali: Scrittura» (per salvare). La credenziale già impostata resta com'è.";
pub const NO_SECRETS: &str = "Nessuna credenziale nel portafoglio.";
pub const SECRET_MISSING_MARK: &str = "(non esiste)";

/// Tipi di passo: codice dell'URL e del JSON, etichetta.
pub const STEP_KINDS: [(&str, &str); 9] = [
    ("http", "Richiesta HTTP"),
    ("if", "Condizione"),
    ("set", "Variabile"),
    ("wait", "Attesa"),
    ("play", "Audio"),
    ("read_digits", "Cifre digitate"),
    ("goto", "Vai a"),
    ("hangup", "Riaggancia"),
    ("script", crate::scripts::STEP_LABEL),
];

/// Codice del tipo di un passo (quello del JSON).
pub fn step_kind(step: &Step) -> &'static str {
    match step {
        Step::Http(_) => "http",
        Step::If(_) => "if",
        Step::Set(_) => "set",
        Step::Wait(_) => "wait",
        Step::Play(_) => "play",
        Step::ReadDigits(_) => "read_digits",
        Step::Goto(_) => "goto",
        Step::Hangup => "hangup",
        Step::Script(_) => "script",
    }
}

/// Etichetta italiana di un tipo di passo; il codice stesso se è
/// sconosciuto.
pub fn step_kind_label(kind: &str) -> String {
    STEP_KINDS
        .iter()
        .find(|(code, _)| *code == kind)
        .map_or_else(|| kind.to_string(), |(_, label)| (*label).to_string())
}

/// Un passo nuovo del tipo `kind`, con valori che si salvano subito.
pub fn new_step(kind: &str) -> Option<Step> {
    Some(match kind {
        "http" => Step::Http(yggdrasil_wire::flow::HttpStep {
            method: HttpMethod::Get,
            url: "https://".to_string(),
            headers: Vec::new(),
            auth: None,
            body: None,
            timeout_s: None,
            any_status: false,
            status_var: None,
            extract: Vec::new(),
            on_error: Vec::new(),
        }),
        "if" => Step::If(IfStep {
            match_: Match::All,
            conditions: vec![Condition {
                var: String::new(),
                op: CondOp::Eq,
                value: Some(String::new()),
            }],
            then: Vec::new(),
            else_: Vec::new(),
        }),
        "set" => Step::Set(SetStep {
            var: String::new(),
            value: String::new(),
        }),
        "wait" => Step::Wait(WaitStep { seconds: 1 }),
        "play" => Step::Play(PlayStep {
            sound: String::new(),
        }),
        "read_digits" => Step::ReadDigits(ReadDigitsStep {
            var: String::new(),
            prompt: None,
            max_digits: 4,
            timeout_s: 10,
            terminator: None,
        }),
        "goto" => Step::Goto(GotoStep {
            destination: Destination::new(yggdrasil_wire::destination::DestinationKind::Hangup, ""),
        }),
        "hangup" => Step::Hangup,
        // Lo script si sceglie nel pannello del passo: senza, il salvataggio
        // lo segnala sulla riga.
        "script" => Step::Script(yggdrasil_wire::flow::ScriptStep {
            script_id: String::new(),
            timeout_s: yggdrasil_wire::flow::DEFAULT_SCRIPT_TIMEOUT_S,
            outputs: Vec::new(),
            destinations: Vec::new(),
            on_error: None,
        }),
        _ => return None,
    })
}

/// Etichetta di un metodo HTTP.
pub fn method_name(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Head => "HEAD",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

/// Metodi scelti nel modulo: codice ed etichetta.
pub const METHODS: [&str; 6] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];

/// Metodo dal codice.
pub fn parse_method(code: &str) -> Option<HttpMethod> {
    Some(match code {
        "GET" => HttpMethod::Get,
        "HEAD" => HttpMethod::Head,
        "POST" => HttpMethod::Post,
        "PUT" => HttpMethod::Put,
        "PATCH" => HttpMethod::Patch,
        "DELETE" => HttpMethod::Delete,
        _ => return None,
    })
}

/// Modi dell'autenticazione: codice ed etichetta.
pub const AUTH_MODES: [(&str, &str); 5] = [
    ("", "Nessuna"),
    ("bearer", "Bearer (Authorization)"),
    ("basic", "Basic (utente e password)"),
    ("header", "Intestazione a scelta"),
    ("query", "Parametro dell'URL"),
];

pub fn auth_mode_code(mode: AuthMode) -> &'static str {
    match mode {
        AuthMode::Bearer => "bearer",
        AuthMode::Basic => "basic",
        AuthMode::Header => "header",
        AuthMode::Query => "query",
    }
}

pub fn parse_auth_mode(code: &str) -> Option<AuthMode> {
    Some(match code {
        "bearer" => AuthMode::Bearer,
        "basic" => AuthMode::Basic,
        "header" => AuthMode::Header,
        "query" => AuthMode::Query,
        _ => return None,
    })
}

/// Corpi: codice ed etichetta.
pub const BODY_KINDS: [(&str, &str); 4] = [
    ("", "Nessun corpo"),
    ("json", "JSON"),
    ("form", "Modulo (nome=valore)"),
    ("text", "Testo"),
];

/// Operatori delle condizioni: codice ed etichetta.
pub const COND_OPS: [(&str, &str); 9] = [
    ("eq", "è uguale a"),
    ("ne", "è diverso da"),
    ("contains", "contiene"),
    ("gt", "è maggiore di"),
    ("ge", "è maggiore o uguale a"),
    ("lt", "è minore di"),
    ("le", "è minore o uguale a"),
    ("exists", "esiste"),
    ("regex", "corrisponde all'espressione"),
];

pub fn cond_op_code(op: CondOp) -> &'static str {
    match op {
        CondOp::Eq => "eq",
        CondOp::Ne => "ne",
        CondOp::Contains => "contains",
        CondOp::Gt => "gt",
        CondOp::Ge => "ge",
        CondOp::Lt => "lt",
        CondOp::Le => "le",
        CondOp::Exists => "exists",
        CondOp::Regex => "regex",
    }
}

pub fn parse_cond_op(code: &str) -> Option<CondOp> {
    Some(match code {
        "eq" => CondOp::Eq,
        "ne" => CondOp::Ne,
        "contains" => CondOp::Contains,
        "gt" => CondOp::Gt,
        "ge" => CondOp::Ge,
        "lt" => CondOp::Lt,
        "le" => CondOp::Le,
        "exists" => CondOp::Exists,
        "regex" => CondOp::Regex,
        _ => return None,
    })
}

/// Riassunto di un passo per la riga della lista: una riga, senza valori
/// segreti (un passo non ne porta: solo l'identificatore).
pub fn step_summary(step: &Step) -> String {
    match step {
        Step::Http(http) => format!("{} {}", method_name(http.method), http.url),
        Step::If(branch) => {
            let how = match branch.match_ {
                Match::All => "tutte",
                Match::Any => "almeno una",
            };
            format!(
                "Se {}: {} {}",
                how,
                branch.conditions.len(),
                if branch.conditions.len() == 1 {
                    "condizione"
                } else {
                    "condizioni"
                }
            )
        }
        Step::Set(set) => format!("{} = {}", set.var, set.value),
        Step::Wait(wait) => format!("Attende {} s", wait.seconds),
        Step::Play(play) => format!("Riproduce «{}»", play.sound),
        Step::ReadDigits(digits) => {
            format!("Legge fino a {} cifre in {}", digits.max_digits, digits.var)
        }
        Step::Goto(goto) => {
            if goto.destination.number.is_empty() {
                format!("Vai a {}", goto.destination.kind.as_storage_str())
            } else {
                format!(
                    "Vai a {} {}",
                    goto.destination.kind.as_storage_str(),
                    goto.destination.number
                )
            }
        }
        Step::Hangup => "Riaggancia".to_string(),
        Step::Script(script) if script.script_id.is_empty() => "Script da scegliere".to_string(),
        Step::Script(script) => format!("Script {}", script.script_id),
    }
}

// ------------------------------------------------------------ percorsi ----

/// Una lista di passi nell'albero: la radice (`""`), un ramo (`"2.then"`,
/// `"2.else"`, `"0.on_error"`).
pub fn list_mut<'a>(steps: &'a mut Vec<Step>, list: &str) -> Option<&'a mut Vec<Step>> {
    if list.is_empty() {
        return Some(steps);
    }
    let parts: Vec<&str> = list.split('.').collect();
    list_at(steps, &parts)
}

fn list_at<'a>(steps: &'a mut [Step], parts: &[&str]) -> Option<&'a mut Vec<Step>> {
    let (index, branch, rest) = match parts {
        [index, branch] => (*index, *branch, &[][..]),
        [index, branch, tail @ ..] => (*index, *branch, tail),
        _ => return None,
    };
    let index: usize = index.parse().ok()?;
    let step = steps.get_mut(index)?;
    let list = match (step, branch) {
        (Step::If(branch_step), "then") => &mut branch_step.then,
        (Step::If(branch_step), "else") => &mut branch_step.else_,
        (Step::Http(http), "on_error") => &mut http.on_error,
        // Un passo `script` ha il ramo solo con il gestore acceso: senza,
        // non c'è lista da creare (mai `[]` per «nessun gestore»).
        (Step::Script(script), "on_error") => script.on_error.as_mut()?,
        _ => return None,
    };
    if rest.is_empty() {
        Some(list)
    } else {
        list_at(list, rest)
    }
}

/// Divide un percorso di passo (`"2.then.0"`) nella lista che lo contiene
/// (`"2.then"`) e nella sua posizione (`0`).
pub fn split_path(path: &str) -> Option<(String, usize)> {
    let (list, index) = match path.rsplit_once('.') {
        Some((list, index)) => (list.to_string(), index),
        None => (String::new(), path),
    };
    Some((list, index.parse().ok()?))
}

/// Il passo al percorso `path`.
pub fn step_at<'a>(steps: &'a [Step], path: &str) -> Option<&'a Step> {
    let mut found = None;
    yggdrasil_wire::flow::walk_steps(steps, &mut |at, step| {
        if at == path {
            found = Some(step);
        }
    });
    found
}

/// Sostituisce il passo al percorso `path`; falso se non c'è.
pub fn replace_step(steps: &mut Vec<Step>, path: &str, step: Step) -> bool {
    let Some((list, index)) = split_path(path) else {
        return false;
    };
    match list_mut(steps, &list).and_then(|items| items.get_mut(index)) {
        Some(slot) => {
            *slot = step;
            true
        }
        None => false,
    }
}

/// Aggiunge in fondo alla lista `list` un passo nuovo del tipo `kind`.
pub fn add_step(steps: &mut Vec<Step>, list: &str, kind: &str) -> bool {
    let Some(step) = new_step(kind) else {
        return false;
    };
    match list_mut(steps, list) {
        Some(items) => {
            items.push(step);
            true
        }
        None => false,
    }
}

/// Toglie il passo al percorso `path`.
pub fn remove_step(steps: &mut Vec<Step>, path: &str) -> bool {
    let Some((list, index)) = split_path(path) else {
        return false;
    };
    match list_mut(steps, &list) {
        Some(items) if index < items.len() => {
            items.remove(index);
            true
        }
        _ => false,
    }
}

/// Sposta il passo di una posizione (`up`: verso l'inizio).
pub fn move_step(steps: &mut Vec<Step>, path: &str, up: bool) -> bool {
    let Some((list, index)) = split_path(path) else {
        return false;
    };
    let Some(items) = list_mut(steps, &list) else {
        return false;
    };
    let target = if up {
        match index.checked_sub(1) {
            Some(target) => target,
            None => return false,
        }
    } else {
        index + 1
    };
    if index >= items.len() || target >= items.len() {
        return false;
    }
    items.swap(index, target);
    true
}

// ---------------------------------------------- elenchi di una riga per voce ----

/// Messaggi dei campi a righe dell'editor (intestazioni, coppie, estrazioni,
/// condizioni): `riga` è il numero (da 1).
fn line_error(line: usize, what: &str) -> String {
    format!("Riga {line}: {what}")
}

/// Righe non vuote con il loro numero (da 1), senza toccare la fine della
/// riga: i valori conservano gli spazi (si tolgono solo quelli iniziali, che
/// appartengono al nome).
fn raw_lines_of(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim_start()))
        .filter(|(_, line)| !line.trim().is_empty())
}

/// Righe non vuote di un testo, con il loro numero (da 1).
fn lines_of(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty())
}

/// «Nome: valore» → intestazioni.
pub fn parse_headers(text: &str) -> Result<Vec<HeaderTemplate>, String> {
    raw_lines_of(text)
        .map(|(line, entry)| {
            let (name, value) = entry
                .split_once(':')
                .ok_or_else(|| line_error(line, "scrivi «Nome: valore»"))?;
            Ok(HeaderTemplate {
                name: name.trim().to_string(),
                // Lo spazio dopo i due punti è il separatore.
                value: value.strip_prefix(' ').unwrap_or(value).to_string(),
            })
        })
        .collect()
}

pub fn format_headers(headers: &[HeaderTemplate]) -> String {
    headers
        .iter()
        .map(|header| format!("{}: {}", header.name, header.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// «nome=valore» → coppie di un corpo `form`.
pub fn parse_fields(text: &str) -> Result<Vec<FormField>, String> {
    raw_lines_of(text)
        .map(|(line, entry)| {
            let (name, value) = entry
                .split_once('=')
                .ok_or_else(|| line_error(line, "scrivi «nome=valore»"))?;
            Ok(FormField {
                name: name.trim().to_string(),
                value: value.to_string(),
            })
        })
        .collect()
}

/// Il primo nome di campo con un «=» dentro: una riga «nome=valore» non lo
/// sa scrivere (si legge al primo «=»), quindi l'editor non lo salva.
pub fn form_name_with_equals(fields: &[FormField]) -> Option<String> {
    fields
        .iter()
        .find(|field| field.name.contains('='))
        .map(|field| field.name.clone())
}

pub fn format_fields(fields: &[FormField]) -> String {
    fields
        .iter()
        .map(|field| format!("{}={}", field.name, field.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// «variabile = /puntatore» → estrazioni dalla risposta JSON.
pub fn parse_extracts(text: &str) -> Result<Vec<Extract>, String> {
    lines_of(text)
        .map(|(line, entry)| {
            let (var, pointer) = entry
                .split_once('=')
                .ok_or_else(|| line_error(line, "scrivi «variabile = /puntatore»"))?;
            Ok(Extract {
                var: var.trim().to_string(),
                pointer: pointer.trim().to_string(),
            })
        })
        .collect()
}

pub fn format_extracts(extracts: &[Extract]) -> String {
    extracts
        .iter()
        .map(|extract| format!("{} = {}", extract.var, extract.pointer))
        .collect::<Vec<_>>()
        .join("\n")
}

/// «variabile operatore valore» → condizioni; `exists` non ha valore.
pub fn parse_conditions(text: &str) -> Result<Vec<Condition>, String> {
    raw_lines_of(text)
        .map(|(line, entry)| {
            let mut words = entry.splitn(3, ' ');
            let var = words.next().unwrap_or_default();
            let op = words
                .next()
                .ok_or_else(|| line_error(line, "scrivi «variabile operatore valore»"))?;
            let op = parse_cond_op(op).ok_or_else(|| {
                line_error(
                    line,
                    "operatore sconosciuto (eq, ne, contains, gt, ge, lt, le, exists, regex)",
                )
            })?;
            let value = words.next().filter(|value| !value.is_empty());
            Ok(Condition {
                var: var.to_string(),
                op,
                value: if op == CondOp::Exists {
                    None
                } else {
                    Some(value.unwrap_or_default().to_string())
                },
            })
        })
        .collect()
}

pub fn format_conditions(conditions: &[Condition]) -> String {
    conditions
        .iter()
        .map(|condition| {
            let op = cond_op_code(condition.op);
            match &condition.value {
                Some(value) if !value.is_empty() => format!("{} {op} {value}", condition.var),
                _ => format!("{} {op}", condition.var),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Numeri degli interni da un testo: uno per riga o separati da virgola.
pub fn parse_numbers(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|number| !number.is_empty())
        .map(str::to_string)
        .collect()
}

/// Numero intero senza segno di un campo; vuoto è `None`.
pub fn parse_number_field(text: &str, label: &str) -> Result<Option<u8>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<u8>()
        .map(Some)
        .map_err(|_| format!("{label}: scrivi un numero intero da 0 a 255"))
}

/// Destinazione dei passi `goto` dal valore del selettore condiviso: stessa
/// forma JSON (`kind`, `number`, `priority`, `greeting`).
pub fn destination_of(value: &crate::server::RuleDestination) -> Result<Destination, String> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|_| "Destinazione non valida".to_string())
}

/// Il valore del selettore condiviso per una destinazione dei passi.
pub fn rule_destination_of(destination: &Destination) -> crate::server::RuleDestination {
    serde_json::to_value(destination)
        .and_then(serde_json::from_value)
        .unwrap_or_else(|_| {
            crate::server::RuleDestination::new(crate::server::DestinationType::Hangup, "")
        })
}

// ------------------------------------------------------- righe d'errore ----

/// Testo di un errore del 422 dei passi nel percorso in cui sta, in italiano
/// (`steps.2.then.0.url` → «Passo 3 → Allora → passo 1 (url): …»). Un
/// percorso che non riguarda i passi (`steps`, vuoto o un campo
/// dell'attuatore) lascia il solo messaggio con il nome del campo.
pub fn issue_label(path: &str, message: &str) -> String {
    let mut parts: Vec<&str> = path.split('.').filter(|part| !part.is_empty()).collect();
    if parts.first() == Some(&"steps") {
        parts.remove(0);
    }
    let mut text = String::new();
    let mut field: Option<&str> = None;
    for part in &parts {
        if let Ok(number) = part.parse::<usize>() {
            let word = if text.is_empty() { "Passo" } else { "passo" };
            if !text.is_empty() {
                text.push_str(" → ");
            }
            text.push_str(&format!("{word} {}", number + 1));
            continue;
        }
        match *part {
            "then" => push_branch(&mut text, BRANCH_THEN),
            "else" => push_branch(&mut text, BRANCH_ELSE),
            "on_error" => push_branch(&mut text, BRANCH_ON_ERROR),
            other => {
                field = Some(other);
                break;
            }
        }
    }
    if text.is_empty() {
        return match field {
            Some(field) => format!("{field}: {message}"),
            None => message.to_string(),
        };
    }
    match field {
        Some(field) => format!("{text} ({field}): {message}"),
        None => format!("{text}: {message}"),
    }
}

fn push_branch(text: &mut String, label: &str) {
    if !text.is_empty() {
        text.push_str(" → ");
    }
    text.push_str(label);
}

/// Percorso di un passo del registro (`2.then.0`) letto come nelle righe
/// d'errore: «Passo 3 → Allora → passo 1».
pub fn step_path_label(path: &str) -> String {
    if path.is_empty() {
        return NONE.to_string();
    }
    issue_label(path, "")
        .trim_end_matches(": ")
        .trim_end_matches(':')
        .to_string()
}

// ------------------------------------------------------------ registro ----

pub const RUN_TITLE: &str = "Esecuzione";
pub const RUN_STEPS_TITLE: &str = "Passi eseguiti";
pub const RUN_NO_STEPS: &str = "Nessun passo eseguito.";
pub const RUN_PERSONAL_NOTE: &str = "Numeri, URL, corpi e valori delle variabili sono nascosti a chi non ha «Dati personali: Lettura».";
pub const RUN_CALL_ID: &str = "Chiamata";
pub const RUN_ENDED: &str = "Fine";
pub const RUN_DESTINATION: &str = "Destinazione";
pub const RUN_ERROR: &str = "Errore";
pub const RUN_COL_STEP: &str = "Passo";
pub const RUN_COL_TYPE: &str = "Tipo";
pub const RUN_COL_RESULT: &str = "Risultato";
pub const RUN_COL_DURATION: &str = "Durata";
pub const RUN_COL_DETAIL: &str = "Dettaglio";
pub const RUN_REQUEST: &str = "Richiesta";
/// Al posto dell'URL di un passo senza `PersonalData: Lettura`.
pub const RUN_URL_HIDDEN: &str = "(URL nascosto)";
pub const RUN_RESPONSE: &str = "Risposta";
pub const RUN_VARS: &str = "Variabili";
pub const RUN_BRANCH: &str = "Ramo";
pub const RUN_FILTER_ALL: &str = "Tutti gli esiti";

/// Esiti di un'esecuzione: codice ed etichetta.
pub const OUTCOMES: [(&str, &str); 9] = [
    ("running", "In corso"),
    ("completed", "Completata"),
    ("hangup", "Riagganciata dal passo"),
    ("goto", "Passata a una destinazione"),
    ("caller_hangup", "Riagganciata da chi chiama"),
    ("failed", "Fallita"),
    ("timed_out", "Tempo scaduto"),
    ("rejected", "Rifiutata"),
    ("interrupted", "Interrotta"),
];

pub fn outcome_label(code: &str) -> String {
    OUTCOMES
        .iter()
        .find(|(value, _)| *value == code)
        .map_or_else(|| code.to_string(), |(_, label)| (*label).to_string())
}

/// L'esito è un errore (da mostrare in rosso).
pub fn outcome_is_bad(code: &str) -> bool {
    matches!(code, "failed" | "timed_out" | "rejected" | "interrupted")
}

/// Codici d'errore di un passo, in italiano.
pub fn error_label(code: &str) -> String {
    match code {
        "timeout" => "Tempo scaduto",
        "network" => "Errore di rete",
        "blocked" => "Indirizzo non ammesso",
        "insecure" => "Connessione non sicura",
        "tls" => "Errore del certificato",
        "status" => "Risposta con un codice d'errore",
        "too_large" => "Risposta troppo grande",
        "invalid_json" => "Risposta non è un JSON valido",
        "secret_unavailable" => "Credenziale non disponibile",
        "sound_missing" => "Audio mancante",
        "call" => "Errore sulla chiamata",
        "invalid_flow" => "I passi non sono più validi",
        "script" => "Errore dello script",
        "memory" => "Memoria dello script esaurita",
        "sandbox" => "Isolamento degli script non disponibile",
        other => return other.to_string(),
    }
    .to_string()
}

/// Risultato di un passo registrato, in italiano.
pub fn result_label(code: &str) -> String {
    match code {
        "ok" => "Riuscito",
        "error" => "Errore",
        "handled_error" => "Errore gestito",
        "cancelled" => "Annullato",
        other => return other.to_string(),
    }
    .to_string()
}

// -------------------------------------------------------------- errori ----

pub const NOT_FOUND: &str = "Attuatore non trovato";
pub const INVALID_NUMBER: &str =
    "Numero non valido: solo lettere, cifre e _, al massimo 64 caratteri, e diverso da new";
pub const INVALID_NAME: &str = "Nome non valido: da 1 a 64 caratteri";
pub const INVALID_DESCRIPTION: &str = "La descrizione è di al più 500 caratteri";
pub const INVALID_EXTENSIONS: &str =
    "Interni non validi: ogni voce è il numero di un interno del tenant";
pub const INVALID_ERROR_SOUND: &str = "L'audio d'errore non esiste nella libreria";
pub const INVALID_TOTAL: &str = "Il tempo complessivo va da 10 a 900 secondi";
pub const INVALID_CLASS: &str = "La classe per le uscite esterne non esiste";
pub const CLASS_REQUIRED: &str =
    "Un passo manda la chiamata a un numero esterno: scegli la classe per le uscite esterne";
pub const DUPLICATE_NUMBER: &str = "Esiste già un interno o un servizio con questo numero.";
pub const DUPLICATE_NAME: &str = "Esiste già un attuatore con questo nome.";
pub const LIMIT_REACHED: &str = "Al massimo 200 attuatori per tenant.";
/// Passi non validi (422) senza le righe: la pagina le mostra una a una.
pub const INVALID_STEPS: &str = "I passi non sono validi: correggili e riprova";
/// Corpo della richiesta di salvataggio non leggibile.
pub const INVALID_PAYLOAD: &str = "I dati inviati non sono leggibili: ricarica la pagina e riprova";
/// Un passo usa una credenziale e chi salva non ha `Vault: Scrittura`.
pub const VAULT_WRITE_REQUIRED: &str =
    "Per salvare passi con una credenziale serve il permesso «Credenziali: Scrittura».";
/// Giro chiuso fra le destinazioni (409 `cycle`).
pub const CYCLE: &str = crate::server::DESTINATION_CYCLE;

/// Messaggi dell'elenco chiuso di questa pagina.
pub const MESSAGES: &[&str] = &[
    NOT_FOUND,
    INVALID_NUMBER,
    INVALID_NAME,
    INVALID_DESCRIPTION,
    INVALID_EXTENSIONS,
    INVALID_ERROR_SOUND,
    INVALID_TOTAL,
    INVALID_CLASS,
    CLASS_REQUIRED,
    DUPLICATE_NUMBER,
    DUPLICATE_NAME,
    LIMIT_REACHED,
    INVALID_STEPS,
    INVALID_PAYLOAD,
    VAULT_WRITE_REQUIRED,
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree() -> Vec<Step> {
        serde_json::from_value(json!([
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "on_error": [{"type": "hangup"}]},
            {"type": "if", "match": "all",
             "conditions": [{"var": "a", "op": "eq", "value": "1"}],
             "then": [{"type": "wait", "seconds": 2}, {"type": "hangup"}],
             "else": [{"type": "set", "var": "x", "value": "y"}]},
            {"type": "hangup"}
        ]))
        .unwrap()
    }

    #[test]
    fn issue_paths_become_step_trails() {
        assert_eq!(
            issue_label("steps.2.then.0.url", "non è valido"),
            "Passo 3 → Allora → passo 1 (url): non è valido"
        );
        assert_eq!(
            issue_label("steps.2.then.0", "manca l'audio"),
            "Passo 3 → Allora → passo 1: manca l'audio"
        );
        assert_eq!(
            issue_label("steps.0.on_error.1", "x"),
            "Passo 1 → In caso di errore → passo 2: x"
        );
        assert_eq!(
            issue_label("steps.1.else.0.sound", "x"),
            "Passo 2 → Altrimenti → passo 1 (sound): x"
        );
        assert_eq!(issue_label("steps", "troppi passi"), "troppi passi");
        assert_eq!(issue_label("", "troppi passi"), "troppi passi");
        assert_eq!(issue_label("name", "x"), "name: x");
    }

    #[test]
    fn run_paths_read_like_issue_paths() {
        assert_eq!(step_path_label("2.then.0"), "Passo 3 → Allora → passo 1");
        assert_eq!(step_path_label(""), "—");
    }

    #[test]
    fn list_operations_work_at_any_depth() {
        let mut steps = tree();
        assert!(add_step(&mut steps, "1.then", "play"));
        let Step::If(branch) = &steps[1] else {
            panic!()
        };
        assert_eq!(branch.then.len(), 3);
        assert!(add_step(&mut steps, "0.on_error", "wait"));
        assert!(!add_step(&mut steps, "9.then", "wait"));
        assert!(!add_step(&mut steps, "", "sconosciuto"));
        assert!(move_step(&mut steps, "1.then.1", true));
        assert_eq!(step_kind(step_at(&steps, "1.then.0").unwrap()), "hangup");
        assert!(!move_step(&mut steps, "1.then.0", true));
        assert!(remove_step(&mut steps, "1.then.0"));
        assert!(replace_step(&mut steps, "2", new_step("wait").unwrap()));
        assert_eq!(step_kind(&steps[2]), "wait");
        assert!(!remove_step(&mut steps, "7"));
        assert!(!replace_step(&mut steps, "x", Step::Hangup));
    }

    #[test]
    fn every_kind_has_a_label_and_a_new_step() {
        for (code, label) in STEP_KINDS {
            assert_eq!(step_kind_label(code), label);
            let step = new_step(code).unwrap();
            assert_eq!(step_kind(&step), code);
        }
        assert!(new_step("sconosciuto").is_none());
    }

    #[test]
    fn summaries_never_carry_secrets() {
        let steps: Vec<Step> = serde_json::from_value(json!([
            {"type": "http", "method": "POST", "url": "https://a.example/x",
             "auth": {"secret_id": "6760a1b2c3d4e5f607182930", "mode": "bearer"}}
        ]))
        .unwrap();
        let summary = step_summary(&steps[0]);
        assert_eq!(summary, "POST https://a.example/x");
        assert!(!summary.contains("6760a1b2"));
    }

    #[test]
    fn line_lists_roundtrip_and_report_the_line() {
        let headers = parse_headers("X-A: uno\n\nX-B: due: tre").unwrap();
        assert_eq!(headers[1].value, "due: tre");
        assert_eq!(format_headers(&headers), "X-A: uno\nX-B: due: tre");
        assert_eq!(
            parse_headers("X-A uno").unwrap_err(),
            "Riga 1: scrivi «Nome: valore»"
        );
        let fields = parse_fields("a={{b}}\nc=").unwrap();
        assert_eq!(format_fields(&fields), "a={{b}}\nc=");
        assert!(parse_fields("a\nb=1").unwrap_err().starts_with("Riga 1"));
        let extracts = parse_extracts("stato = /status").unwrap();
        assert_eq!(extracts[0].pointer, "/status");
        assert_eq!(format_extracts(&extracts), "stato = /status");
    }

    #[test]
    fn values_keep_their_spaces_and_only_names_are_trimmed() {
        let headers = parse_headers("  X-A :  due spazi  \nX-B:senza").unwrap();
        assert_eq!(headers[0].name, "X-A");
        // Un solo spazio dopo i due punti è il separatore che scrive
        // `format_headers`; il resto del valore resta com'è.
        assert_eq!(headers[0].value, " due spazi  ");
        assert_eq!(headers[1].value, "senza");
        assert_eq!(parse_headers(&format_headers(&headers)).unwrap(), headers);
        let fields = parse_fields(" a = x \nb=  ").unwrap();
        assert_eq!(fields[0].name, "a");
        assert_eq!(fields[0].value, " x ");
        assert_eq!(fields[1].value, "  ");
        assert_eq!(parse_fields(&format_fields(&fields)).unwrap(), fields);
        let conditions = parse_conditions("stato eq  due  \nx contains a ").unwrap();
        assert_eq!(conditions[0].value.as_deref(), Some(" due  "));
        assert_eq!(conditions[1].value.as_deref(), Some("a "));
        assert_eq!(
            parse_conditions(&format_conditions(&conditions)).unwrap(),
            conditions
        );
    }

    #[test]
    fn field_names_with_an_equals_sign_cannot_be_written_as_lines() {
        let field = |name: &str| FormField {
            name: name.to_string(),
            value: "1".to_string(),
        };
        assert_eq!(
            form_name_with_equals(&[field("ok"), field("a=b")]).as_deref(),
            Some("a=b")
        );
        assert_eq!(form_name_with_equals(&[field("ok")]), None);
    }

    #[test]
    fn conditions_are_one_per_line() {
        let text = "stato eq open now\ncodice exists\nx regex ^a+$";
        let conditions = parse_conditions(text).unwrap();
        assert_eq!(conditions[0].value.as_deref(), Some("open now"));
        assert_eq!(conditions[1].op, CondOp::Exists);
        assert_eq!(conditions[1].value, None);
        assert_eq!(format_conditions(&conditions), text);
        assert!(
            parse_conditions("a eq 1\nb come 2")
                .unwrap_err()
                .starts_with("Riga 2: operatore sconosciuto")
        );
        assert!(parse_conditions("solo").unwrap_err().starts_with("Riga 1"));
    }

    #[test]
    fn numbers_split_on_commas_and_lines() {
        assert_eq!(
            parse_numbers("100, 101\n102;103"),
            ["100", "101", "102", "103"]
        );
        assert!(parse_numbers("  ").is_empty());
        assert_eq!(parse_number_field(" ", "x"), Ok(None));
        assert_eq!(parse_number_field("7", "x"), Ok(Some(7)));
        assert!(parse_number_field("-1", "x").is_err());
    }

    #[test]
    fn destinations_roundtrip_through_the_shared_selector() {
        let destination =
            Destination::new(yggdrasil_wire::destination::DestinationKind::Queue, "500");
        let value = rule_destination_of(&destination);
        assert_eq!(value.kind, "queue");
        assert_eq!(destination_of(&value).unwrap(), destination);
        let mut bad = value;
        bad.kind = "sip".to_string();
        assert!(destination_of(&bad).is_err());
    }

    #[test]
    fn messages_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for message in MESSAGES {
            assert!(seen.insert(*message), "{message}");
        }
    }
}
