//! Interprete del sottoinsieme di dialplan che genera `config_gen`, per i
//! test delle rotte (`tests/config_gen.rs`) e delle applicazioni di chiamata
//! (`tests/call_apps_dialplan.rs`). Ogni binario di test ne usa una parte.
//!
//! Semantica verificata su Asterisk 22.11 (report del Task 4 del pezzo 2 e
//! del Task 5 del pezzo 3):
//! - `GROUP(categoria)=gruppo` sostituisce il gruppo del canale nella
//!   categoria e il valore vuoto lo toglie; `GROUP_COUNT(gruppo@categoria)`
//!   conta i canali; l'opzione `b(ygg-trunk-group^s^1(gruppo))` di `Dial`
//!   mette in quel gruppo il canale del trunk, non quello che chiama;
//! - dopo un `Dial` con risposta il dialplan non prosegue;
//! - `CHANNEL(endpoint)` su un canale `Local` è un errore;
//! - `WaitExten` con cifre che sono l'inizio di un exten più lungo aspetta
//!   `TIMEOUT(digit)` secondi prima di prendere l'exten corto; senza cifre
//!   va a `t`, con cifre che non corrispondono a nessun exten va a `i`;
//! - `Dial(Local/x@ctx…)` fa girare `x@ctx` su un canale nuovo, che eredita
//!   le variabili scritte con `__`; l'opzione `U(ctx^arg1^…)` esegue
//!   `s@ctx` sul canale chiamato dopo la risposta, e `GOSUB_RESULT=ABORT`
//!   la annulla (il `Dial` di chi chiama dà `NOANSWER`);
//! - `Queue` senza risposta prosegue con `QUEUESTATUS`; `AddQueueMember`,
//!   `RemoveQueueMember`, `PauseQueueMember` (coda vuota = tutte) e
//!   `UnpauseQueueMember` cambiano i membri, letti con `QUEUE_MEMBER_LIST`,
//!   `QUEUE_MEMBER(…,paused,…)` e `FIELDNUM` (Task 6 del pezzo 3);
//! - `Stasis` con l'applicazione non connessa prosegue al passo seguente con
//!   `STASISSTATUS=FAILED` (Task 1 del pezzo 4);
//! - `Gosub(tenant-…-sys_dial,s,1(…))` esegue la subroutine con gli
//!   argomenti in `ARG1`…`ARG5` (divisi alle virgole fuori dalle parentesi,
//!   dopo la sostituzione delle variabili) e riprende al passo seguente
//!   dopo il `Return`; `Stasis(yggdrasil-calls,…)` prosegue come se il
//!   server non avesse preso la chiamata (la guardia scade), quindi il
//!   `Dial` classico; `CHANNEL(channeltype)` è `Local` per un canale `Local`
//!   e `PJSIP` per gli altri (Fase 4, pezzo 4).
//! - `DIALPLAN_EXISTS(context,exten,1)` vale anche per un exten che
//!   corrisponde a un pattern del context; `CUT(var,delim,n)` è il campo
//!   `n` (da 1) di `var`.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};

pub type Steps = Vec<(Option<String>, String)>;
pub type Dialplan = HashMap<String, HashMap<String, Steps>>;

/// Chiave dei context inclusi (`include =>`) fra gli exten di un context:
/// con lo spazio non è mai il nome di un exten.
pub const INCLUDES: &str = " include";

/// `true` se `number` corrisponde al pattern `pattern` come in Asterisk
/// (`X`, `Z`, `N`, `[…]`, `.` e `!`); senza `_`, il numero esatto.
pub fn pattern_matches(pattern: &str, number: &str) -> bool {
    let Some(pattern) = pattern.strip_prefix('_') else {
        return pattern == number;
    };
    let pattern: Vec<char> = pattern.chars().collect();
    let mut digits = number.chars();
    let mut index = 0;
    while let Some(&token) = pattern.get(index) {
        match token {
            '.' => return digits.next().is_some(),
            '!' => return true,
            _ => {}
        }
        let Some(digit) = digits.next() else {
            return false;
        };
        let matched = match token {
            'X' => digit.is_ascii_digit(),
            'Z' => ('1'..='9').contains(&digit),
            'N' => ('2'..='9').contains(&digit),
            '[' => {
                let length = pattern[index + 1..].iter().position(|c| *c == ']').unwrap();
                let set: String = pattern[index + 1..index + 1 + length].iter().collect();
                index += length + 1;
                let set: Vec<char> = set.chars().collect();
                let mut found = false;
                let mut at = 0;
                while at < set.len() {
                    if at + 2 < set.len() && set[at + 1] == '-' {
                        found |= (set[at]..=set[at + 2]).contains(&digit);
                        at += 3;
                    } else {
                        found |= set[at] == digit;
                        at += 1;
                    }
                }
                found
            }
            literal => literal == digit,
        };
        if !matched {
            return false;
        }
        index += 1;
    }
    digits.next().is_none()
}

/// I passi con cui Asterisk esegue `number` in `context`: l'exten esatto,
/// poi un pattern del context, poi i context inclusi in ordine.
pub fn find_exten<'d>(contexts: &'d Dialplan, context: &str, number: &str) -> Option<&'d Steps> {
    let extens = contexts.get(context)?;
    if let Some(steps) = extens.get(number) {
        return Some(steps);
    }
    if let Some(steps) = extens
        .iter()
        .find(|(name, _)| name.starts_with('_') && pattern_matches(name, number))
        .map(|(_, steps)| steps)
    {
        return Some(steps);
    }
    extens
        .get(INCLUDES)
        .into_iter()
        .flatten()
        .find_map(|(_, included)| find_exten(contexts, included, number))
}

/// Per ogni context, i passi di ogni exten.
pub fn parse_dialplan(text: &str) -> Dialplan {
    let mut contexts: Dialplan = HashMap::new();
    let mut current: Option<(String, String)> = None;
    for line in text.lines() {
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(included) = line.strip_prefix("include => ") {
            let (context, _) = current.as_ref().expect("include fuori da un context");
            contexts
                .get_mut(context.as_str())
                .unwrap()
                .entry(INCLUDES.to_string())
                .or_default()
                .push((None, included.to_string()));
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            assert!(
                contexts.insert(name.to_string(), HashMap::new()).is_none(),
                "context doppio {name}"
            );
            current = Some((name.to_string(), String::new()));
            continue;
        }
        let (context, exten) = current.as_mut().expect("riga fuori da un context");
        let extens = contexts.get_mut(context.as_str()).unwrap();
        if let Some(rest) = line.strip_prefix("exten => ") {
            // Un hint non è una priorità: non entra nei passi.
            if rest.split(',').nth(1) == Some("hint") {
                continue;
            }
            let (name, app) = rest.split_once(",1,").unwrap_or_else(|| panic!("{line}"));
            *exten = name.to_string();
            assert!(
                extens
                    .insert(name.to_string(), vec![(None, app.to_string())])
                    .is_none(),
                "exten doppio {name} in {context}"
            );
        } else if let Some(app) = line.strip_prefix("same => n,") {
            extens
                .get_mut(exten.as_str())
                .unwrap()
                .push((None, app.to_string()));
        } else if let Some(rest) = line.strip_prefix("same => n(") {
            let (label, app) = rest.split_once("),").unwrap();
            extens
                .get_mut(exten.as_str())
                .unwrap()
                .push((Some(label.to_string()), app.to_string()));
        } else {
            panic!("riga inattesa: {line}");
        }
    }
    contexts
}

/// Una chiamata da far girare nell'interprete.
#[derive(Default, Clone)]
pub struct Call {
    /// `${EXTEN}`.
    pub number: String,
    /// Variabili del canale (`YGG_CALLER`, `YGG_OUT_CID`,
    /// `CALLERID(num)`…).
    pub vars: HashMap<String, String>,
    /// `CHANNEL(endpoint)`; `None` per un canale `Local`.
    pub endpoint: Option<String>,
    /// Esito di ogni subroutine degli orari, per context.
    pub schedules: HashMap<String, bool>,
    /// `DIALSTATUS` per endpoint, eventualmente con `/HANGUPCAUSE`
    /// (`CHANUNAVAIL/28`; senza, la causa è 0); senza voce, `ANSWER`.
    pub outcomes: HashMap<String, String>,
    /// Canali (altri) di ogni `gruppo@categoria`.
    pub counts: HashMap<String, i64>,
    /// Cifre premute da chi chiama a ogni `WaitExten`, in ordine; `None` (o
    /// la fine dell'elenco) = nessuna cifra fino al timeout.
    pub inputs: Vec<Option<String>>,
    /// Tasto premuto da chi risponde a un `Read` (la conferma), per exten
    /// del canale `Local` chiamato o per endpoint.
    pub confirms: HashMap<String, String>,
    /// AstDB all'inizio.
    pub db: HashMap<String, String>,
    /// `QUEUESTATUS` per coda; senza voce la coda risponde.
    pub queue_status: HashMap<String, String>,
    /// Membri di ogni coda all'inizio (interfacce).
    pub queue_members: HashMap<String, Vec<String>>,
    /// `(coda, interfaccia)` in pausa all'inizio.
    pub paused: HashSet<(String, String)>,
    /// Stato dei device (`PJSIP/…`, `Custom:…`); senza voce `NOT_INUSE`.
    pub device_states: HashMap<String, String>,
    /// L'applicazione Stasis non è connessa: `Stasis` prosegue con
    /// `STASISSTATUS=FAILED` invece di prendere la chiamata.
    pub stasis_fails: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum End {
    Hangup,
    Congestion,
    Busy,
    Answered,
    /// `Return` di una subroutine.
    Returned,
}

#[derive(Debug)]
pub struct Outcome {
    /// Endpoint, numero, CallerID e gruppo del canale del trunk (opzione
    /// `b()`) di ogni `Dial` verso PJSIP, anche dentro i canali `Local`.
    pub dials: Vec<(String, String, String, Option<String>)>,
    /// Argomenti (sostituiti) di ogni `Dial`, anche dentro i canali `Local`.
    pub dial_args: Vec<String>,
    pub events: Vec<String>,
    pub end: End,
    /// `GROUP` del canale che chiama per categoria, alla fine.
    pub groups: HashMap<String, String>,
    /// File di `Background`, `Playback` e `Read`, in ordine.
    pub played: Vec<String>,
    /// Attese fra le cifre di `WaitExten` (valore di `TIMEOUT(digit)`) e le
    /// cifre dopo cui sono avvenute.
    pub digit_waits: Vec<(String, String)>,
    /// AstDB alla fine.
    pub db: HashMap<String, String>,
    /// Variabili del canale che chiama alla fine.
    pub vars: HashMap<String, String>,
    /// Argomenti di ogni `Queue` e `QUEUE_PRIO` in quel momento.
    pub queues: Vec<(String, Option<String>)>,
    /// Membri delle code alla fine.
    pub queue_members: HashMap<String, Vec<String>>,
    /// `(coda, interfaccia)` in pausa alla fine.
    pub paused: HashSet<(String, String)>,
    /// Argomenti di ogni `Stasis`.
    pub stasis: Vec<String>,
    /// Stato dei device alla fine.
    pub device_states: HashMap<String, String>,
    /// `VoiceMail(…)` e `VoiceMailMain(…)` eseguiti, con gli argomenti.
    pub voicemail: Vec<String>,
    /// Argomenti di ogni `Stasis` dell'applicazione `yggdrasil-calls`.
    pub calls: Vec<String>,
}

impl Outcome {
    pub fn endpoints(&self) -> Vec<&str> {
        self.dials.iter().map(|(ep, ..)| ep.as_str()).collect()
    }
}

/// Stato comune a tutti i canali di una chiamata.
#[derive(Default)]
struct Shared {
    dials: Vec<(String, String, String, Option<String>)>,
    dial_args: Vec<String>,
    events: Vec<String>,
    played: Vec<String>,
    digit_waits: Vec<(String, String)>,
    db: HashMap<String, String>,
    inputs: VecDeque<Option<String>>,
    steps: usize,
    /// Context del dialplan, per `DIALPLAN_EXISTS`.
    context_names: HashSet<String>,
    /// `(context, exten)` del dialplan, per `DIALPLAN_EXISTS` con l'exten.
    extens: HashSet<(String, String)>,
    queues: Vec<(String, Option<String>)>,
    queue_members: HashMap<String, Vec<String>>,
    paused: HashSet<(String, String)>,
    stasis: Vec<String>,
    device_states: HashMap<String, String>,
    voicemail: Vec<String>,
    calls: Vec<String>,
}

struct Machine<'a> {
    call: &'a Call,
    number: String,
    /// `${CONTEXT}`.
    context: String,
    endpoint: Option<String>,
    vars: HashMap<String, String>,
    /// Variabili che passano ai canali creati dal `Dial` (`__`).
    inherit: HashSet<String>,
    groups: HashMap<String, String>,
    /// Chiave in `Call::confirms` di questo canale (canale chiamato).
    callee: Option<String>,
}

/// Argomenti di un'applicazione divisi alle virgole fuori dalle parentesi,
/// come `AST_STANDARD_RAW_ARGS`.
fn split_args(text: &str) -> Vec<String> {
    let mut args = vec![String::new()];
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 {
            args.push(String::new());
        } else {
            args.last_mut().unwrap().push(c);
        }
    }
    args
}

fn matching(text: &str, start: usize, open: char, close: char) -> usize {
    let mut depth = 0;
    for (offset, c) in text[start..].char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return start + offset;
            }
        }
    }
    panic!("parentesi non chiusa in {text}");
}

fn filter(spec: &str, value: &str) -> String {
    let spec: Vec<char> = spec.chars().collect();
    let mut allowed: Vec<(char, char)> = Vec::new();
    let mut index = 0;
    while index < spec.len() {
        if index + 2 < spec.len() && spec[index + 1] == '-' {
            allowed.push((spec[index], spec[index + 2]));
            index += 3;
        } else {
            allowed.push((spec[index], spec[index]));
            index += 1;
        }
    }
    value
        .chars()
        .filter(|c| allowed.iter().any(|(a, b)| (*a..=*b).contains(c)))
        .collect()
}

fn substring(value: &str, spec: &str) -> String {
    let mut parts = spec.split(':');
    let offset: usize = parts.next().unwrap().parse().unwrap();
    let chars: Vec<char> = value.chars().collect();
    let start = offset.min(chars.len());
    let end = match parts.next() {
        Some(length) => (start + length.parse::<usize>().unwrap()).min(chars.len()),
        None => chars.len(),
    };
    chars[start..end].iter().collect()
}

// Espressioni `$[…]`: `|`, `&`, confronti, `+`, `%`, `!` e parentesi, con
// le precedenze di Asterisk; numeri confrontati come numeri.
fn tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == ' ' {
            index += 1;
        } else if c == '"' {
            let end = chars[index + 1..].iter().position(|c| *c == '"').unwrap();
            out.push(format!(
                "\"{}",
                chars[index + 1..index + 1 + end].iter().collect::<String>()
            ));
            index += end + 2;
        } else if index + 1 < chars.len()
            && ["!=", "<=", ">="].contains(&format!("{c}{}", chars[index + 1]).as_str())
        {
            out.push(format!("{c}{}", chars[index + 1]));
            index += 2;
        } else if "=<>|&+%!()".contains(c) {
            out.push(c.to_string());
            index += 1;
        } else {
            let start = index;
            while index < chars.len() && !" \"=<>|&+%!()".contains(chars[index]) {
                index += 1;
            }
            out.push(format!(
                "\"{}",
                chars[start..index].iter().collect::<String>()
            ));
        }
    }
    out
}

struct Expr {
    tokens: Vec<String>,
    pos: usize,
}

impl Expr {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.pos).map(String::as_str)
    }
    fn next(&mut self) -> String {
        self.pos += 1;
        self.tokens[self.pos - 1].clone()
    }
    fn or(&mut self) -> String {
        let mut left = self.and();
        while self.peek() == Some("|") {
            self.next();
            let right = self.and();
            left = bool_value(truthy(&left) || truthy(&right));
        }
        left
    }
    fn and(&mut self) -> String {
        let mut left = self.compare();
        while self.peek() == Some("&") {
            self.next();
            let right = self.compare();
            left = bool_value(truthy(&left) && truthy(&right));
        }
        left
    }
    fn compare(&mut self) -> String {
        let left = self.add();
        let Some(op) = self
            .peek()
            .filter(|op| ["=", "!=", "<", "<=", ">", ">="].contains(op))
            .map(str::to_string)
        else {
            return left;
        };
        self.next();
        let right = self.add();
        let ordering = match (left.parse::<i64>(), right.parse::<i64>()) {
            (Ok(l), Ok(r)) => l.cmp(&r),
            _ => left.cmp(&right),
        };
        bool_value(match op.as_str() {
            "=" => ordering.is_eq(),
            "!=" => !ordering.is_eq(),
            "<" => ordering.is_lt(),
            "<=" => ordering.is_le(),
            ">" => ordering.is_gt(),
            _ => ordering.is_ge(),
        })
    }
    fn add(&mut self) -> String {
        let mut left = self.multiply();
        while self.peek() == Some("+") {
            self.next();
            let right = self.multiply();
            left = (left.parse::<i64>().unwrap() + right.parse::<i64>().unwrap()).to_string();
        }
        left
    }
    fn multiply(&mut self) -> String {
        let mut left = self.unary();
        while self.peek() == Some("%") {
            self.next();
            let right = self.unary();
            left = (left.parse::<i64>().unwrap() % right.parse::<i64>().unwrap()).to_string();
        }
        left
    }
    fn unary(&mut self) -> String {
        match self.peek() {
            Some("!") => {
                self.next();
                bool_value(!truthy(&self.unary()))
            }
            Some("(") => {
                self.next();
                let value = self.or();
                assert_eq!(self.next(), ")");
                value
            }
            _ => {
                let token = self.next();
                token.strip_prefix('"').expect("operando").to_string()
            }
        }
    }
}

fn truthy(value: &str) -> bool {
    !(value.is_empty() || value == "0")
}

fn bool_value(value: bool) -> String {
    if value { "1" } else { "0" }.to_string()
}

fn eval_expr(text: &str) -> String {
    let mut expr = Expr {
        tokens: tokens(text),
        pos: 0,
    };
    let value = expr.or();
    assert_eq!(expr.pos, expr.tokens.len(), "espressione {text}");
    value
}

impl Machine<'_> {
    fn subst(&self, text: &str, shared: &Shared) -> String {
        let mut out = String::new();
        let mut index = 0;
        while index < text.len() {
            let rest = &text[index..];
            if rest.starts_with("${") {
                let end = matching(text, index + 1, '{', '}');
                let inner = self.subst(&text[index + 2..end], shared);
                out.push_str(&self.variable(&inner, shared));
                index = end + 1;
            } else if rest.starts_with("$[") {
                let end = matching(text, index + 1, '[', ']');
                let inner = self.subst(&text[index + 2..end], shared);
                out.push_str(&eval_expr(&inner));
                index = end + 1;
            } else {
                let c = rest.chars().next().unwrap();
                out.push(c);
                index += c.len_utf8();
            }
        }
        out
    }

    fn variable(&self, inner: &str, shared: &Shared) -> String {
        let call = |name: &str| {
            inner
                .strip_prefix(name)
                .and_then(|r| r.strip_prefix('('))
                .and_then(|r| r.strip_suffix(')'))
        };
        if let Some(args) = call("FILTER") {
            let (spec, value) = args.split_once(',').unwrap();
            return filter(spec, value);
        }
        if let Some(args) = call("IF") {
            let (condition, branches) = args.split_once('?').unwrap();
            let (yes, no) = branches.split_once(':').unwrap();
            return if truthy(condition) { yes } else { no }.to_string();
        }
        if let Some(name) = call("GROUP_COUNT") {
            let (group, category) = name.split_once('@').unwrap();
            let own = self
                .groups
                .get(category)
                .is_some_and(|g| g.eq_ignore_ascii_case(group));
            let others = self.call.counts.get(name).copied().unwrap_or(0);
            return (others + i64::from(own)).to_string();
        }
        if let Some(args) = call("DIALPLAN_EXISTS") {
            let parts: Vec<&str> = args.split(',').collect();
            return bool_value(match parts.as_slice() {
                [context] => shared.context_names.contains(*context),
                // Come Asterisk (`ast_exists_extension`), anche i pattern
                // del context: i numeri che passano il filtro segretaria.
                [context, exten, _] => {
                    shared
                        .extens
                        .contains(&(context.to_string(), exten.to_string()))
                        || shared.extens.iter().any(|(known, name)| {
                            known == context
                                && name.starts_with('_')
                                && !exten.is_empty()
                                && pattern_matches(name, exten)
                        })
                }
                _ => panic!("DIALPLAN_EXISTS({args})"),
            });
        }
        if let Some(queue) = call("QUEUE_MEMBER_LIST") {
            return shared
                .queue_members
                .get(queue)
                .map(|members| members.join(","))
                .unwrap_or_default();
        }
        if let Some(args) = call("QUEUE_MEMBER") {
            let parts: Vec<&str> = args.split(',').collect();
            let [queue, "paused", interface] = parts.as_slice() else {
                panic!("QUEUE_MEMBER({args})");
            };
            assert!(
                shared
                    .queue_members
                    .get(*queue)
                    .is_some_and(|members| members.iter().any(|m| m == interface)),
                "QUEUE_MEMBER su un non membro scrive un errore nel log: {args}"
            );
            return bool_value(
                shared
                    .paused
                    .contains(&(queue.to_string(), interface.to_string())),
            );
        }
        if let Some(device) = call("DEVICE_STATE") {
            return shared
                .device_states
                .get(device)
                .cloned()
                .unwrap_or_else(|| "NOT_INUSE".to_string());
        }
        if let Some(args) = call("FIELDNUM") {
            let (name, value) = args.split_once(",\\,,").expect("FIELDNUM con la virgola");
            let list = self.vars.get(name).cloned().unwrap_or_default();
            let position = list.split(',').position(|field| field == value);
            return position.map_or(0, |index| index + 1).to_string();
        }
        if let Some(args) = call("CUT") {
            let parts: Vec<&str> = match args.split_once(",\\,,") {
                Some((name, field)) => vec![name, ",", field],
                None => args.splitn(3, ',').collect(),
            };
            let [name, delimiter, field] = parts.as_slice() else {
                panic!("CUT({args})");
            };
            let index: usize = field.parse().unwrap();
            let value = self.vars.get(*name).cloned().unwrap_or_default();
            return value
                .split(*delimiter)
                .nth(index - 1)
                .unwrap_or_default()
                .to_string();
        }
        if let Some(value) = call("LEN") {
            return value.chars().count().to_string();
        }
        if let Some(key) = call("DB_EXISTS") {
            return u8::from(shared.db.contains_key(key)).to_string();
        }
        if let Some(key) = call("DB") {
            return shared.db.get(key).cloned().unwrap_or_default();
        }
        if inner == "CHANNEL(channeltype)" {
            return if self.endpoint.is_some() {
                "PJSIP"
            } else {
                "Local"
            }
            .to_string();
        }
        if inner == "CHANNEL(endpoint)" {
            return self
                .endpoint
                .clone()
                .expect("CHANNEL(endpoint) su un canale Local");
        }
        let (name, spec) = match inner.split_once(':') {
            Some((name, spec)) => (name, Some(spec)),
            None => (inner, None),
        };
        let value = if name == "EXTEN" {
            self.number.clone()
        } else if name == "CONTEXT" {
            self.context.clone()
        } else {
            self.vars.get(name).cloned().unwrap_or_default()
        };
        match spec {
            Some(spec) => substring(&value, spec),
            None => value,
        }
    }

    /// Variabili per un canale creato dal `Dial`: quelle scritte con `__`
    /// e il CallerID.
    fn inherited(&self) -> (HashMap<String, String>, HashSet<String>) {
        let vars: HashMap<String, String> = self
            .vars
            .iter()
            .filter(|(name, _)| self.inherit.contains(*name) || name.starts_with("CALLERID("))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        (vars, self.inherit.clone())
    }
}

/// Fa girare `exten` di `context` (`EXTEN` = `call.number`).
pub fn run(contexts: &Dialplan, context: &str, exten: &str, call: &Call) -> Outcome {
    let mut shared = Shared {
        db: call.db.clone(),
        inputs: call.inputs.iter().cloned().collect(),
        context_names: contexts.keys().cloned().collect(),
        extens: contexts
            .iter()
            .flat_map(|(context, extens)| {
                extens.keys().map(|exten| (context.clone(), exten.clone()))
            })
            .collect(),
        queue_members: call.queue_members.clone(),
        paused: call.paused.clone(),
        device_states: call.device_states.clone(),
        ..Shared::default()
    };
    let mut machine = Machine {
        call,
        number: call.number.clone(),
        context: context.to_string(),
        endpoint: call.endpoint.clone(),
        vars: call.vars.clone(),
        inherit: HashSet::new(),
        groups: HashMap::new(),
        callee: None,
    };
    let end = execute(contexts, context, exten, &mut machine, &mut shared, false);
    Outcome {
        dials: shared.dials,
        dial_args: shared.dial_args,
        events: shared.events,
        end,
        groups: machine.groups,
        played: shared.played,
        digit_waits: shared.digit_waits,
        db: shared.db,
        vars: machine.vars,
        queues: shared.queues,
        queue_members: shared.queue_members,
        paused: shared.paused,
        stasis: shared.stasis,
        device_states: shared.device_states,
        voicemail: shared.voicemail,
        calls: shared.calls,
    }
}

/// Esegue da `exten@context` fino a una chiusura (o al `Return` di una
/// subroutine, con `gosub`).
fn execute(
    contexts: &Dialplan,
    context: &str,
    exten: &str,
    machine: &mut Machine<'_>,
    shared: &mut Shared,
    gosub: bool,
) -> End {
    let mut context = context.to_string();
    let mut steps: &Steps = find_exten(contexts, &context, exten)
        .unwrap_or_else(|| panic!("exten {exten} assente in {context}"));
    let label = |steps: &Steps, name: &str| {
        let found: Vec<usize> = steps
            .iter()
            .enumerate()
            .filter(|(_, (label, _))| label.as_deref() == Some(name))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(found.len(), 1, "etichetta {name}");
        found[0]
    };
    machine.context = context.clone();
    let mut pc = 0;
    loop {
        shared.steps += 1;
        assert!(shared.steps < 20_000, "ciclo nel dialplan");
        // Oltre l'ultimo passo Asterisk chiude la chiamata.
        let Some((_, app)) = steps.get(pc) else {
            return End::Hangup;
        };
        pc += 1;
        let (app, args) = app.split_once('(').unwrap();
        let args = args.strip_suffix(')').unwrap();
        let end = match app {
            "NoOp" | "Answer" | "Wait" | "Log" => None,
            "Hangup" => Some(End::Hangup),
            "Congestion" => Some(End::Congestion),
            "Busy" => Some(End::Busy),
            "Queue" => {
                let args = machine.subst(args, shared);
                let queue = args.split(',').next().unwrap().to_string();
                shared
                    .queues
                    .push((args.clone(), machine.vars.get("QUEUE_PRIO").cloned()));
                match machine.call.queue_status.get(&queue) {
                    Some(status) => {
                        machine
                            .vars
                            .insert("QUEUESTATUS".to_string(), status.clone());
                        None
                    }
                    None => Some(End::Answered),
                }
            }
            "AddQueueMember" => {
                let args = machine.subst(args, shared);
                let parts: Vec<&str> = args.split(',').collect();
                let members = shared
                    .queue_members
                    .entry(parts[0].to_string())
                    .or_default();
                assert!(
                    !members.iter().any(|member| member == parts[1]),
                    "AddQueueMember su un membro: {args}"
                );
                members.push(parts[1].to_string());
                None
            }
            "RemoveQueueMember" => {
                let args = machine.subst(args, shared);
                let (queue, interface) = args.split_once(',').unwrap();
                let members = shared.queue_members.entry(queue.to_string()).or_default();
                let before = members.len();
                members.retain(|member| member != interface);
                assert_ne!(before, members.len(), "RemoveQueueMember su un non membro");
                shared
                    .paused
                    .remove(&(queue.to_string(), interface.to_string()));
                None
            }
            "PauseQueueMember" | "UnpauseQueueMember" => {
                let args = machine.subst(args, shared);
                let (queue, interface) = args.split_once(',').unwrap();
                let queues: Vec<String> = shared
                    .queue_members
                    .iter()
                    .filter(|(name, members)| {
                        (queue.is_empty() || name.as_str() == queue)
                            && members.iter().any(|member| member == interface)
                    })
                    .map(|(name, _)| name.clone())
                    .collect();
                for name in queues {
                    let key = (name, interface.to_string());
                    if app == "PauseQueueMember" {
                        shared.paused.insert(key);
                    } else {
                        shared.paused.remove(&key);
                    }
                }
                None
            }
            "Stasis" if args.starts_with("yggdrasil-calls,") => {
                let args = machine.subst(args, shared);
                shared.calls.push(args);
                None
            }
            "Stasis" => {
                let args = machine.subst(args, shared);
                shared.stasis.push(args);
                if machine.call.stasis_fails {
                    machine
                        .vars
                        .insert("STASISSTATUS".to_string(), "FAILED".to_string());
                    None
                } else {
                    Some(End::Answered)
                }
            }
            "VoiceMail" | "VoiceMailMain" => {
                let args = machine.subst(args, shared);
                shared.voicemail.push(format!("{app}({args})"));
                Some(End::Answered)
            }
            "Return" => {
                assert!(gosub, "Return fuori da una subroutine");
                return End::Returned;
            }
            "UserEvent" => {
                let event = machine.subst(args, shared);
                shared.events.push(event);
                None
            }
            "Background" | "Playback" => {
                let file = machine.subst(args, shared);
                shared.played.push(file);
                None
            }
            "Read" => {
                let args = machine.subst(args, shared);
                let mut parts = args.split(',');
                let var = parts.next().unwrap().to_string();
                shared.played.push(parts.next().unwrap().to_string());
                let key = machine
                    .callee
                    .clone()
                    .expect("Read fuori da un canale chiamato");
                let digit = machine.call.confirms.get(&key).cloned().unwrap_or_default();
                machine.vars.insert(var, digit);
                None
            }
            "WaitExten" => {
                let extens = &contexts[&context];
                let target = match shared.inputs.pop_front().flatten() {
                    None => "t".to_string(),
                    Some(digits) if extens.contains_key(&digits) => {
                        if extens
                            .keys()
                            .any(|other| other.len() > digits.len() && other.starts_with(&digits))
                        {
                            let wait = machine
                                .vars
                                .get("TIMEOUT(digit)")
                                .cloned()
                                .unwrap_or_else(|| "5".to_string());
                            shared.digit_waits.push((digits.clone(), wait));
                        }
                        digits
                    }
                    Some(digits) => {
                        machine.vars.insert("INVALID_EXTEN".to_string(), digits);
                        "i".to_string()
                    }
                };
                steps = extens
                    .get(&target)
                    .unwrap_or_else(|| panic!("WaitExten verso {target} assente in {context}"));
                machine.number = target;
                pc = 0;
                None
            }
            "Set" => {
                let (var, value) = args.split_once('=').unwrap();
                let value = machine.subst(value, shared);
                let var = machine.subst(var, shared);
                if let Some(category) = var.strip_prefix("GROUP(").and_then(|v| v.strip_suffix(')'))
                {
                    if value.is_empty() {
                        machine.groups.remove(category);
                    } else {
                        machine.groups.insert(category.to_string(), value);
                    }
                } else if let Some(key) = var.strip_prefix("DB(").and_then(|v| v.strip_suffix(')'))
                {
                    shared.db.insert(key.to_string(), value);
                } else if let Some(device) = var
                    .strip_prefix("DEVICE_STATE(")
                    .and_then(|v| v.strip_suffix(')'))
                {
                    shared.device_states.insert(device.to_string(), value);
                } else if let Some(name) = var.strip_prefix("__") {
                    machine.inherit.insert(name.to_string());
                    machine.vars.insert(name.to_string(), value);
                } else {
                    machine.vars.insert(var, value);
                }
                None
            }
            "Gosub" if args.contains("-sys_dial,s,1(") => {
                let full = machine.subst(args, shared);
                let (target, rest) = full.split_once(",s,1(").unwrap();
                let values = split_args(rest.strip_suffix(')').unwrap());
                let names: Vec<String> = (1..=values.len()).map(|i| format!("ARG{i}")).collect();
                let saved: Vec<Option<String>> =
                    names.iter().map(|name| machine.vars.remove(name)).collect();
                for (name, value) in names.iter().zip(values) {
                    machine.vars.insert(name.clone(), value);
                }
                let number = std::mem::replace(&mut machine.number, "s".to_string());
                let end = execute(contexts, target, "s", machine, shared, true);
                machine.number = number;
                machine.context = context.clone();
                for (name, value) in names.into_iter().zip(saved) {
                    match value {
                        Some(value) => machine.vars.insert(name, value),
                        None => machine.vars.remove(&name),
                    };
                }
                (end != End::Returned).then_some(end)
            }
            "Gosub" => {
                let target = args.strip_suffix(",s,1").unwrap();
                assert!(contexts.contains_key(target), "Gosub verso {target}");
                let matched = machine.call.schedules.get(target).copied().unwrap_or(false);
                machine
                    .vars
                    .insert("YGG_SCH".to_string(), bool_value(matched));
                None
            }
            "GotoIf" | "Goto" => {
                let args = machine.subst(args, shared);
                let target = if app == "Goto" {
                    Some(args.as_str())
                } else {
                    let (condition, target) = args.rsplit_once('?').unwrap();
                    truthy(condition).then_some(target)
                };
                match target.map(|t| t.split(',').collect::<Vec<_>>()) {
                    Some(parts) if parts.len() == 3 => {
                        context = parts[0].to_string();
                        machine.context = context.clone();
                        steps = find_exten(contexts, parts[0], parts[1])
                            .unwrap_or_else(|| panic!("salto verso {args}"));
                        machine.number = parts[1].to_string();
                        pc = 0;
                    }
                    Some(parts) if parts.len() == 2 => {
                        steps = contexts[&context]
                            .get(parts[0])
                            .unwrap_or_else(|| panic!("salto verso {args} in {context}"));
                        machine.number = parts[0].to_string();
                        pc = if parts[1] == "1" {
                            0
                        } else {
                            label(steps, parts[1])
                        };
                    }
                    Some(parts) => pc = label(steps, parts[0]),
                    None => {}
                }
                None
            }
            "Dial" => dial(contexts, machine, shared, args),
            other => panic!("applicazione inattesa {other}"),
        };
        if let Some(end) = end {
            return end;
        }
    }
}

/// `Dial`: ogni destinazione (`&`) in ordine; la prima con risposta (dopo
/// l'eventuale subroutine `U()`) chiude la chiamata.
fn dial(
    contexts: &Dialplan,
    machine: &mut Machine<'_>,
    shared: &mut Shared,
    args: &str,
) -> Option<End> {
    let args = machine.subst(args, shared);
    // Gli argomenti vuoti in coda (`Dial(${ARG1},${ARG2},${ARG3})` della
    // subroutine) come il `Dial` scritto senza.
    let args = args.trim_end_matches(',').to_string();
    shared.dial_args.push(args.clone());
    let mut fields = args.splitn(3, ',');
    let targets = fields.next().unwrap().to_string();
    let _timeout = fields.next().unwrap_or("");
    let options = fields.next().unwrap_or("").to_string();
    let mut group = None;
    let mut gosub = None;
    if !options.is_empty() {
        if let Some(name) = options
            .strip_prefix("b(ygg-trunk-group^s^1(")
            .and_then(|o| o.strip_suffix("))"))
        {
            assert!(
                contexts.contains_key("ygg-trunk-group"),
                "manca [ygg-trunk-group]"
            );
            group = Some(name.to_string());
        } else if let Some(routine) = options.strip_prefix("U(").and_then(|o| o.strip_suffix(')')) {
            gosub = Some(routine.to_string());
        } else {
            panic!("opzioni inattese {options}");
        }
    }
    let mut last_status = "NOANSWER".to_string();
    let mut last_cause = "0".to_string();
    for target in targets.split('&') {
        let (status, callee) = if let Some(local) = target.strip_prefix("Local/") {
            let (exten, context) = local.split_once('@').unwrap();
            let (vars, inherit) = machine.inherited();
            let mut child = Machine {
                call: machine.call,
                number: exten.to_string(),
                context: context.to_string(),
                endpoint: None,
                vars,
                inherit,
                groups: HashMap::new(),
                callee: Some(exten.to_string()),
            };
            let end = execute(contexts, context, exten, &mut child, shared, false);
            let status = if end == End::Answered {
                "ANSWER".to_string()
            } else {
                child
                    .vars
                    .get("DIALSTATUS")
                    .cloned()
                    .unwrap_or_else(|| "CHANUNAVAIL".to_string())
            };
            (status, exten.to_string())
        } else {
            let pjsip = target.strip_prefix("PJSIP/").unwrap();
            let (number, endpoint) = match pjsip.split_once('@') {
                Some((number, endpoint)) => (number.to_string(), endpoint.to_string()),
                None => (String::new(), pjsip.to_string()),
            };
            let callerid = machine
                .vars
                .get("CALLERID(num)")
                .cloned()
                .unwrap_or_default();
            shared
                .dials
                .push((endpoint.clone(), number, callerid, group.clone()));
            let status = machine
                .call
                .outcomes
                .get(&endpoint)
                .cloned()
                .unwrap_or_else(|| "ANSWER".to_string());
            (status, endpoint)
        };
        let (status, cause) = match status.split_once('/') {
            Some((status, cause)) => (status.to_string(), cause.to_string()),
            None => (status, "0".to_string()),
        };
        if status == "ANSWER" {
            let accepted = match &gosub {
                None => true,
                Some(routine) => {
                    let mut parts = routine.split('^');
                    let context = parts.next().unwrap().to_string();
                    let mut vars: HashMap<String, String> = HashMap::new();
                    for (index, arg) in parts.enumerate() {
                        vars.insert(format!("ARG{}", index + 1), arg.to_string());
                    }
                    let mut callee_machine = Machine {
                        call: machine.call,
                        number: "s".to_string(),
                        context: context.clone(),
                        endpoint: None,
                        vars,
                        inherit: HashSet::new(),
                        groups: HashMap::new(),
                        callee: Some(callee.clone()),
                    };
                    execute(contexts, &context, "s", &mut callee_machine, shared, true);
                    callee_machine.vars.get("GOSUB_RESULT").map(String::as_str) != Some("ABORT")
                }
            };
            if accepted {
                return Some(End::Answered);
            }
            last_status = "NOANSWER".to_string();
            last_cause = "0".to_string();
        } else {
            last_status = status;
            last_cause = cause;
        }
    }
    machine.vars.insert("DIALSTATUS".to_string(), last_status);
    machine.vars.insert("HANGUPCAUSE".to_string(), last_cause);
    None
}
