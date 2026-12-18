//! Compilazione di una sequenza di passi (spec §8-§11, Ruling P3): struttura,
//! limiti, nomi, modelli, regex, URL, corpo e intestazioni. Tutti gli errori
//! in una volta, con il percorso del campo (`steps.2.then.0.url`) e un
//! messaggio senza valori. Audio, destinazioni e segreti si controllano negli
//! strati successivi (telephony e servizio), che li leggono da
//! [`CompiledFlow::sounds`], [`CompiledFlow::destinations`],
//! [`CompiledFlow::secret_ids`] e [`CompiledFlow::script_ids`].

use crate::condition::CompiledCondition;
use crate::error::StepIssue;
use crate::limits::*;
use crate::template::Template;
use crate::vars::is_predefined;
use regex::RegexBuilder;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::{
    AuthMode, CondOp, HttpAuth, HttpBody, HttpMethod, IfStep, Match, ScriptStep, Step, Terminator,
    walk_steps,
};

/// Dove gira la sequenza. La modalità non cambia la validazione: cambia
/// solo il significato della fine, che decide la sessione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Attuatore: arrivare in fondo equivale a `hangup` (§8.3).
    Actuator,
    /// Instradamento dinamico: arrivare in fondo porta al ripiego (exten
    /// `err`; spec del pezzo 3, §8.2-§8.3). Il ripiego non entra nel motore.
    DynamicRoute,
}

/// Una sequenza già controllata, pronta per il motore.
#[derive(Debug, Clone)]
pub struct CompiledFlow {
    pub steps: Vec<CStep>,
    secrets: Vec<(String, String)>,
    sounds: Vec<(String, String)>,
    destinations: Vec<(String, Destination)>,
    scripts: Vec<(String, String)>,
}

impl CompiledFlow {
    /// `(percorso, secret_id)` di ogni `auth`, per il controllo dei segreti.
    pub fn secret_ids(&self) -> &[(String, String)] {
        &self.secrets
    }

    /// `(percorso, nome)` di ogni audio (`play.sound`, `read_digits.prompt`).
    pub fn sounds(&self) -> &[(String, String)] {
        &self.sounds
    }

    /// `(percorso, destinazione)` di ogni `goto` e di ogni destinazione dei
    /// passi `script`.
    pub fn destinations(&self) -> &[(String, Destination)] {
        &self.destinations
    }

    /// `(percorso, script_id)` di ogni passo `script`, per il controllo
    /// dell'esistenza degli script (servizio).
    pub fn script_ids(&self) -> &[(String, String)] {
        &self.scripts
    }
}

/// Passo compilato. Il percorso di un passo è la sua posizione, come nel
/// registro (`2.then.0`): lo conosce il motore percorrendo l'albero.
#[derive(Debug, Clone)]
pub enum CStep {
    Http(Box<CHttp>),
    If(CIf),
    Set {
        var: String,
        value: Template,
    },
    Wait {
        seconds: u8,
    },
    Play {
        sound: String,
    },
    ReadDigits(CReadDigits),
    Goto(Destination),
    Hangup,
    /// Passo `script` (spec degli script, §14.2): lo script si legge al
    /// momento del passo, per `script_id`.
    Script {
        script_id: String,
        /// `timeout_s` del passo: avvio del processo, rete ed `exec` compresi.
        timeout: Duration,
        /// Variabili che lo script può assegnare.
        outputs: Vec<String>,
        /// `(chiave, destinazione)` che lo script può scegliere.
        destinations: Vec<(String, Destination)>,
        /// Presente (anche vuoto): un errore lo esegue con `error.code` e la
        /// sequenza prosegue. Assente: l'errore chiude la sequenza.
        on_error: Option<Vec<CStep>>,
    },
}

#[derive(Debug, Clone)]
pub struct CHttp {
    pub method: HttpMethod,
    pub url: Template,
    pub headers: Vec<(String, Template)>,
    /// Solo identificatori e modo: il valore si risolve al momento del passo.
    pub auth: Option<HttpAuth>,
    pub body: Option<CBody>,
    pub timeout_s: u8,
    pub any_status: bool,
    pub status_var: Option<String>,
    /// `(var, pointer)`.
    pub extract: Vec<(String, String)>,
    pub on_error: Vec<CStep>,
}

#[derive(Debug, Clone)]
pub enum CBody {
    Json(Template),
    /// `(nome statico, valore modello)`.
    Form(Vec<(String, Template)>),
    Text {
        content_type: String,
        template: Template,
    },
}

#[derive(Debug, Clone)]
pub struct CIf {
    pub match_: Match,
    pub conditions: Vec<CompiledCondition>,
    pub then: Vec<CStep>,
    pub else_: Vec<CStep>,
}

#[derive(Debug, Clone)]
pub struct CReadDigits {
    pub var: String,
    pub prompt: Option<String>,
    pub max_digits: u8,
    /// Attesa per ogni cifra (anche la prima), non per l'insieme.
    pub timeout_s: u8,
    pub terminator: Option<Terminator>,
}

/// Compila `steps`; in caso di errore li restituisce tutti, con i percorsi
/// che cominciano per `steps`.
pub fn compile(steps: &[Step], mode: Mode) -> Result<CompiledFlow, Vec<StepIssue>> {
    match mode {
        Mode::Actuator | Mode::DynamicRoute => {}
    }
    let mut assigned = BTreeSet::new();
    let mut total = 0usize;
    walk_steps(steps, &mut |_, step| {
        total += 1;
        match step {
            Step::Set(set) => {
                assigned.insert(set.var.clone());
            }
            Step::ReadDigits(digits) => {
                assigned.insert(digits.var.clone());
            }
            Step::Http(http) => {
                assigned.extend(http.status_var.iter().cloned());
                assigned.extend(http.extract.iter().map(|e| e.var.clone()));
            }
            Step::Script(script) => {
                assigned.extend(script.outputs.iter().cloned());
            }
            _ => {}
        }
    });
    let mut compiler = Compiler {
        issues: Vec::new(),
        assigned,
        secrets: Vec::new(),
        sounds: Vec::new(),
        destinations: Vec::new(),
        scripts: Vec::new(),
    };
    if total > MAX_STEPS {
        compiler.issue("steps", format!("al più {MAX_STEPS} passi, rami compresi"));
    }
    let user_names = compiler
        .assigned
        .iter()
        .filter(|name| !name.contains('.'))
        .count();
    if user_names > MAX_VARS {
        compiler.issue("steps", format!("al più {MAX_VARS} variabili distinte"));
    }
    let compiled = compiler.list(steps, "steps", 0);
    if compiler.issues.is_empty() {
        Ok(CompiledFlow {
            steps: compiled,
            secrets: compiler.secrets,
            sounds: compiler.sounds,
            destinations: compiler.destinations,
            scripts: compiler.scripts,
        })
    } else {
        Err(compiler.issues)
    }
}

struct Compiler {
    issues: Vec<StepIssue>,
    assigned: BTreeSet<String>,
    secrets: Vec<(String, String)>,
    sounds: Vec<(String, String)>,
    destinations: Vec<(String, Destination)>,
    scripts: Vec<(String, String)>,
}

/// Chiave di una destinazione di uno script: un identificatore (1-64
/// caratteri fra lettere ASCII, cifre e `_`).
fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 64 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn valid_user_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 32
        && matches!(chars.next(), Some('a'..='z'))
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Carattere di un `token` HTTP (RFC 9110).
fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

/// Intestazioni che il client gestisce da sé.
fn denied_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "upgrade"
            | "te"
            | "trailer"
    ) || lower.starts_with("proxy-")
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(is_token_char)
}

impl Compiler {
    fn issue(&mut self, path: &str, message: impl Into<String>) {
        self.issues.push(StepIssue {
            path: path.to_string(),
            message: message.into(),
        });
    }

    fn list(&mut self, steps: &[Step], path: &str, depth: usize) -> Vec<CStep> {
        if depth > MAX_DEPTH {
            if !steps.is_empty() {
                self.issue(path, format!("rami annidati al più {MAX_DEPTH} livelli"));
            }
            return Vec::new();
        }
        steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| self.step(step, &format!("{path}.{index}"), depth))
            .collect()
    }

    /// Un nome assegnato da un passo.
    fn check_assignable(&mut self, name: &str, path: &str) {
        if name.contains('.') {
            self.issue(path, "i nomi col punto sono predefiniti e non assegnabili");
        } else if !valid_user_name(name) {
            self.issue(
                path,
                "nome di variabile non valido: lettera minuscola, poi minuscole, cifre o `_`, al più 32",
            );
        }
    }

    fn known(&self, name: &str) -> bool {
        is_predefined(name) || self.assigned.contains(name)
    }

    fn template(&mut self, text: &str, path: &str) -> Option<Template> {
        let template = match Template::parse(text) {
            Ok(template) => template,
            Err(message) => {
                self.issue(path, message);
                return None;
            }
        };
        let unknown: Vec<String> = template
            .names()
            .filter(|name| !self.known(name))
            .map(str::to_string)
            .collect();
        let mut reported = BTreeSet::new();
        for name in unknown {
            if reported.insert(name.clone()) {
                self.issue(
                    path,
                    format!("la variabile `{name}` non è predefinita né assegnata da alcun passo"),
                );
            }
        }
        Some(template)
    }

    fn timeout(&mut self, value: Option<u8>, path: &str) -> u8 {
        match value {
            None => DEFAULT_STEP_TIMEOUT_S,
            Some(seconds) if STEP_TIMEOUT_S.contains(&seconds) => seconds,
            Some(_) => {
                self.issue(
                    path,
                    format!(
                        "`timeout_s` da {} a {}",
                        STEP_TIMEOUT_S.start(),
                        STEP_TIMEOUT_S.end()
                    ),
                );
                DEFAULT_STEP_TIMEOUT_S
            }
        }
    }

    fn step(&mut self, step: &Step, path: &str, depth: usize) -> Option<CStep> {
        Some(match step {
            Step::Http(http) => CStep::Http(Box::new(self.http(http, path, depth))),
            Step::If(branch) => CStep::If(self.branch(branch, path, depth)),
            Step::Set(set) => {
                self.check_assignable(&set.var, &format!("{path}.var"));
                let value = self.template(&set.value, &format!("{path}.value"))?;
                CStep::Set {
                    var: set.var.clone(),
                    value,
                }
            }
            Step::Wait(wait) => {
                if !WAIT_S.contains(&wait.seconds) {
                    self.issue(
                        &format!("{path}.seconds"),
                        format!("`seconds` da {} a {}", WAIT_S.start(), WAIT_S.end()),
                    );
                }
                CStep::Wait {
                    seconds: wait.seconds,
                }
            }
            Step::Play(play) => {
                if play.sound.trim().is_empty() {
                    self.issue(&format!("{path}.sound"), "audio mancante");
                }
                self.sounds
                    .push((format!("{path}.sound"), play.sound.clone()));
                CStep::Play {
                    sound: play.sound.clone(),
                }
            }
            Step::ReadDigits(digits) => {
                self.check_assignable(&digits.var, &format!("{path}.var"));
                if !MAX_DIGITS.contains(&digits.max_digits) {
                    self.issue(
                        &format!("{path}.max_digits"),
                        format!(
                            "`max_digits` da {} a {}",
                            MAX_DIGITS.start(),
                            MAX_DIGITS.end()
                        ),
                    );
                }
                if !READ_DIGITS_TIMEOUT_S.contains(&digits.timeout_s) {
                    self.issue(
                        &format!("{path}.timeout_s"),
                        format!(
                            "`timeout_s` da {} a {}",
                            READ_DIGITS_TIMEOUT_S.start(),
                            READ_DIGITS_TIMEOUT_S.end()
                        ),
                    );
                }
                if let Some(prompt) = &digits.prompt {
                    if prompt.trim().is_empty() {
                        self.issue(&format!("{path}.prompt"), "audio mancante");
                    }
                    self.sounds.push((format!("{path}.prompt"), prompt.clone()));
                }
                CStep::ReadDigits(CReadDigits {
                    var: digits.var.clone(),
                    prompt: digits.prompt.clone(),
                    max_digits: digits.max_digits,
                    timeout_s: digits.timeout_s,
                    terminator: digits.terminator,
                })
            }
            Step::Goto(goto) => {
                self.destinations
                    .push((format!("{path}.destination"), goto.destination.clone()));
                CStep::Goto(goto.destination.clone())
            }
            Step::Hangup => CStep::Hangup,
            Step::Script(script) => self.script(script, path, depth),
        })
    }

    /// Passo `script` (spec degli script, §14.1): `timeout_s`, `outputs`
    /// assegnabili e distinti, chiavi delle destinazioni uniche. L'esistenza
    /// dello script e delle destinazioni la controllano servizio e
    /// telephony.
    fn script(&mut self, script: &ScriptStep, path: &str, depth: usize) -> CStep {
        if script.script_id.trim().is_empty() {
            self.issue(&format!("{path}.script_id"), "script mancante");
        }
        self.scripts
            .push((format!("{path}.script_id"), script.script_id.clone()));
        let timeout_s = if SCRIPT_TIMEOUT_S.contains(&script.timeout_s) {
            script.timeout_s
        } else {
            self.issue(
                &format!("{path}.timeout_s"),
                format!(
                    "`timeout_s` da {} a {}",
                    SCRIPT_TIMEOUT_S.start(),
                    SCRIPT_TIMEOUT_S.end()
                ),
            );
            DEFAULT_SCRIPT_TIMEOUT_S
        };

        if script.outputs.len() > MAX_SCRIPT_OUTPUTS {
            self.issue(
                &format!("{path}.outputs"),
                format!("al più {MAX_SCRIPT_OUTPUTS} variabili in `outputs`"),
            );
        }
        let mut seen = BTreeSet::new();
        for (index, name) in script.outputs.iter().enumerate() {
            let opath = format!("{path}.outputs.{index}");
            if !seen.insert(name.as_str()) {
                self.issue(&opath, "variabile già presente in `outputs`");
            } else {
                self.check_assignable(name, &opath);
            }
        }

        if script.destinations.len() > MAX_SCRIPT_DESTINATIONS {
            self.issue(
                &format!("{path}.destinations"),
                format!("al più {MAX_SCRIPT_DESTINATIONS} destinazioni"),
            );
        }
        let mut keys = BTreeSet::new();
        let mut destinations = Vec::new();
        for (index, item) in script.destinations.iter().enumerate() {
            let dpath = format!("{path}.destinations.{index}");
            if !valid_key(&item.key) {
                self.issue(
                    &format!("{dpath}.key"),
                    "chiave non valida: da 1 a 64 lettere ASCII, cifre o `_`",
                );
            } else if !keys.insert(item.key.as_str()) {
                self.issue(&format!("{dpath}.key"), "chiave già usata nel passo");
            }
            self.destinations
                .push((format!("{dpath}.destination"), item.destination.clone()));
            destinations.push((item.key.clone(), item.destination.clone()));
        }

        let on_error = script
            .on_error
            .as_ref()
            .map(|steps| self.list(steps, &format!("{path}.on_error"), depth + 1));
        CStep::Script {
            script_id: script.script_id.clone(),
            timeout: Duration::from_secs(u64::from(timeout_s)),
            outputs: script.outputs.clone(),
            destinations,
            on_error,
        }
    }

    fn branch(&mut self, branch: &IfStep, path: &str, depth: usize) -> CIf {
        let count = branch.conditions.len();
        if count == 0 || count > MAX_CONDITIONS {
            self.issue(
                &format!("{path}.conditions"),
                format!("da 1 a {MAX_CONDITIONS} condizioni"),
            );
        }
        let mut conditions = Vec::new();
        for (index, cond) in branch.conditions.iter().enumerate() {
            let cpath = format!("{path}.conditions.{index}");
            if let Some(compiled) = self.condition(cond, &cpath) {
                conditions.push(compiled);
            }
        }
        CIf {
            match_: branch.match_,
            conditions,
            then: self.list(&branch.then, &format!("{path}.then"), depth + 1),
            else_: self.list(&branch.else_, &format!("{path}.else"), depth + 1),
        }
    }

    fn condition(
        &mut self,
        cond: &yggdrasil_wire::flow::Condition,
        path: &str,
    ) -> Option<CompiledCondition> {
        if !self.known(&cond.var) {
            self.issue(
                &format!("{path}.var"),
                format!(
                    "la variabile `{}` non è predefinita né assegnata da alcun passo",
                    cond.var
                ),
            );
        }
        let vpath = format!("{path}.value");
        match (cond.op, &cond.value) {
            (CondOp::Exists, Some(_)) => {
                self.issue(&vpath, "`exists` non vuole `value`");
                None
            }
            (CondOp::Exists, None) => Some(CompiledCondition {
                var: cond.var.clone(),
                op: cond.op,
                value: None,
                regex: None,
            }),
            (_, None) => {
                self.issue(&vpath, "`value` è obbligatorio per questo operatore");
                None
            }
            (CondOp::Regex, Some(pattern)) => {
                if pattern.chars().count() > MAX_REGEX_CHARS {
                    self.issue(
                        &vpath,
                        format!("regex lunga al più {MAX_REGEX_CHARS} caratteri"),
                    );
                    return None;
                }
                match RegexBuilder::new(pattern)
                    .size_limit(REGEX_SIZE_LIMIT)
                    .build()
                {
                    Ok(regex) => Some(CompiledCondition {
                        var: cond.var.clone(),
                        op: cond.op,
                        value: None,
                        regex: Some(regex),
                    }),
                    Err(_) => {
                        self.issue(&vpath, "regex non valida o troppo complessa");
                        None
                    }
                }
            }
            (_, Some(value)) => {
                let template = self.template(value, &vpath)?;
                Some(CompiledCondition {
                    var: cond.var.clone(),
                    op: cond.op,
                    value: Some(template),
                    regex: None,
                })
            }
        }
    }

    fn http(&mut self, http: &yggdrasil_wire::flow::HttpStep, path: &str, depth: usize) -> CHttp {
        let url_path = format!("{path}.url");
        let url = self.url(&http.url, &url_path);
        let timeout_s = self.timeout(http.timeout_s, &format!("{path}.timeout_s"));

        if http.headers.len() > MAX_HEADERS {
            self.issue(
                &format!("{path}.headers"),
                format!("al più {MAX_HEADERS} intestazioni"),
            );
        }
        let auth_header = http.auth.as_ref().and_then(|auth| match auth.mode {
            AuthMode::Bearer | AuthMode::Basic => Some("authorization".to_string()),
            AuthMode::Header => auth.header_name.as_ref().map(|name| name.to_lowercase()),
            AuthMode::Query => None,
        });
        let mut headers = Vec::new();
        for (index, header) in http.headers.iter().enumerate() {
            let hpath = format!("{path}.headers.{index}");
            if header.name.is_empty() || !valid_header_name(&header.name) {
                self.issue(&format!("{hpath}.name"), "nome d'intestazione non valido");
            } else if auth_header.as_deref() == Some(&header.name.to_lowercase()) {
                self.issue(
                    &format!("{hpath}.name"),
                    "l'intestazione è già impostata da `auth`",
                );
            }
            if denied_header(&header.name) {
                self.issue(
                    &format!("{hpath}.name"),
                    "intestazione gestita dal client: non ammessa",
                );
            }
            if let Some(value) = self.template(&header.value, &format!("{hpath}.value")) {
                if value.literal_has_control() {
                    self.issue(
                        &format!("{hpath}.value"),
                        "il valore non può contenere caratteri di controllo",
                    );
                }
                headers.push((header.name.clone(), value));
            }
        }

        if let Some(auth) = &http.auth {
            self.auth(auth, &format!("{path}.auth"));
            self.secrets
                .push((format!("{path}.auth.secret_id"), auth.secret_id.clone()));
        }

        let body = self.body(http, path);

        if let Some(var) = &http.status_var {
            self.check_assignable(var, &format!("{path}.status_var"));
        }
        let mut extract = Vec::new();
        for (index, item) in http.extract.iter().enumerate() {
            let epath = format!("{path}.extract.{index}");
            self.check_assignable(&item.var, &format!("{epath}.var"));
            if !item.pointer.is_empty() && !item.pointer.starts_with('/') {
                self.issue(
                    &format!("{epath}.pointer"),
                    "il puntatore JSON è vuoto o comincia con `/`",
                );
            }
            extract.push((item.var.clone(), item.pointer.clone()));
        }
        let on_error = self.list(&http.on_error, &format!("{path}.on_error"), depth + 1);
        CHttp {
            method: http.method,
            url: url.unwrap_or_else(Template::empty),
            headers,
            auth: http.auth.clone(),
            body,
            timeout_s,
            any_status: http.any_status,
            status_var: http.status_var.clone(),
            extract,
            on_error,
        }
    }

    fn auth(&mut self, auth: &HttpAuth, path: &str) {
        if auth.secret_id.trim().is_empty() {
            self.issue(&format!("{path}.secret_id"), "credenziale mancante");
        }
        match auth.mode {
            AuthMode::Header => {
                match &auth.header_name {
                    Some(name) if valid_header_name(name) => {}
                    Some(_) => self.issue(
                        &format!("{path}.header_name"),
                        "nome d'intestazione non valido",
                    ),
                    None => self.issue(
                        &format!("{path}.header_name"),
                        "`header_name` è obbligatorio con `mode: header`",
                    ),
                }
                if auth.param.is_some() {
                    self.issue(&format!("{path}.param"), "`param` solo con `mode: query`");
                }
            }
            AuthMode::Query => {
                match &auth.param {
                    Some(name) if !name.is_empty() => {}
                    _ => self.issue(
                        &format!("{path}.param"),
                        "`param` è obbligatorio con `mode: query`",
                    ),
                }
                if auth.header_name.is_some() {
                    self.issue(
                        &format!("{path}.header_name"),
                        "`header_name` solo con `mode: header`",
                    );
                }
            }
            AuthMode::Bearer | AuthMode::Basic => {
                if auth.header_name.is_some() {
                    self.issue(
                        &format!("{path}.header_name"),
                        "`header_name` solo con `mode: header`",
                    );
                }
                if auth.param.is_some() {
                    self.issue(&format!("{path}.param"), "`param` solo con `mode: query`");
                }
            }
        }
    }

    fn body(&mut self, http: &yggdrasil_wire::flow::HttpStep, path: &str) -> Option<CBody> {
        let body = http.body.as_ref()?;
        let bpath = format!("{path}.body");
        if matches!(http.method, HttpMethod::Get | HttpMethod::Head) {
            self.issue(&bpath, "`GET` e `HEAD` non portano un corpo");
            return None;
        }
        let too_big = |size: usize| size > MAX_BODY_BYTES;
        match body {
            HttpBody::Json { template } => {
                if too_big(template.len()) {
                    self.issue(&format!("{bpath}.template"), "corpo oltre 16 KiB");
                    return None;
                }
                let compiled = self.template(template, &format!("{bpath}.template"))?;
                if serde_json::from_str::<serde_json::Value>(&compiled.with_placeholders()).is_err()
                {
                    self.issue(
                        &format!("{bpath}.template"),
                        "il corpo non è JSON valido (con ogni variabile sostituita da `x`)",
                    );
                }
                Some(CBody::Json(compiled))
            }
            HttpBody::Form { fields } => {
                let size: usize = fields.iter().map(|f| f.name.len() + f.value.len()).sum();
                if too_big(size) {
                    self.issue(&format!("{bpath}.fields"), "corpo oltre 16 KiB");
                    return None;
                }
                let mut compiled = Vec::new();
                for (index, field) in fields.iter().enumerate() {
                    let fpath = format!("{bpath}.fields.{index}");
                    if field.name.is_empty() {
                        self.issue(&format!("{fpath}.name"), "nome del campo mancante");
                    }
                    if let Some(value) = self.template(&field.value, &format!("{fpath}.value")) {
                        compiled.push((field.name.clone(), value));
                    }
                }
                Some(CBody::Form(compiled))
            }
            HttpBody::Text {
                content_type,
                template,
            } => {
                if content_type.is_empty() || content_type.chars().any(char::is_control) {
                    self.issue(
                        &format!("{bpath}.content_type"),
                        "`content_type` non valido",
                    );
                }
                if too_big(template.len()) {
                    self.issue(&format!("{bpath}.template"), "corpo oltre 16 KiB");
                    return None;
                }
                let compiled = self.template(template, &format!("{bpath}.template"))?;
                Some(CBody::Text {
                    content_type: content_type.clone(),
                    template: compiled,
                })
            }
        }
    }

    /// Controlla la forma dell'URL e restituisce il modello.
    fn url(&mut self, raw: &str, path: &str) -> Option<Template> {
        if raw.chars().count() > MAX_URL_CHARS {
            self.issue(path, format!("URL lungo al più {MAX_URL_CHARS} caratteri"));
            return None;
        }
        let Some(scheme_end) = raw.find("://") else {
            self.issue(
                path,
                "URL non valido: manca lo schema `http://` o `https://`",
            );
            return None;
        };
        let scheme = &raw[..scheme_end];
        if scheme.contains("{{") {
            self.issue(path, "lo schema non può contenere variabili");
            return None;
        }
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            self.issue(path, "schema non ammesso: solo `http` e `https`");
            return None;
        }
        let rest = &raw[scheme_end + 3..];
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if authority.contains("{{") {
            self.issue(
                path,
                "host e porta non possono contenere variabili: solo percorso e query",
            );
            return None;
        }
        if authority.contains('\\') || authority.contains('%') || !authority.is_ascii() {
            self.issue(
                path,
                "host non valido: niente `\\`, `%` o caratteri non ASCII",
            );
            return None;
        }
        if authority.contains('@') {
            self.issue(path, "l'URL non può contenere credenziali: usare `auth`");
            return None;
        }
        match split_host_port(authority) {
            None => {
                self.issue(path, "host o porta non validi");
                return None;
            }
            Some(host) => {
                if let Some(ip) = parse_literal_ip(&host) {
                    if forbidden_literal(ip) {
                        self.issue(
                            path,
                            "indirizzo IP non ammesso (locale, privato o non specificato)",
                        );
                        return None;
                    }
                } else if looks_numeric(&host) {
                    self.issue(path, "host numerico non ammesso: scrivere un nome o un IP");
                    return None;
                }
            }
        }
        self.template(raw, path)
    }
}

/// Host di `authority` (`host`, `host:porta`, `[v6]`, `[v6]:porta`); `None`
/// se host o porta non sono validi.
fn split_host_port(authority: &str) -> Option<String> {
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let close = inner.find(']')?;
        let after = &inner[close + 1..];
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':')?),
        };
        (inner[..close].to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), Some(port)),
            None => (authority.to_string(), None),
        }
    };
    if host.is_empty() {
        return None;
    }
    if let Some(port) = port {
        match port.parse::<u16>() {
            Ok(n) if n > 0 && port.chars().all(|c| c.is_ascii_digit()) => {}
            _ => return None,
        }
    }
    Some(host)
}

fn parse_literal_ip(host: &str) -> Option<IpAddr> {
    host.parse::<IpAddr>().ok()
}

/// Host fatto solo di cifre, punti ed esadecimali (`2130706433`, `0x7f.1`):
/// forme che un risolutore può leggere come IP.
fn looks_numeric(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower.starts_with("0x")
        || (!lower.is_empty() && lower.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Classi vietate nel solo controllo di forma (Ruling P12): loopback,
/// link-local, privato, non specificato, più condivisi e broadcast.
fn forbidden_literal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => forbidden_v4(v4),
        IpAddr::V6(v6) => forbidden_v6(v6),
    }
}

fn forbidden_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_link_local()
        || ip.is_private()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
}

fn forbidden_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return forbidden_v4(v4);
    }
    let segments = ip.segments();
    // `::/96` (compatibile IPv4) e NAT64 `64:ff9b::/96`
    if segments[..6] == [0; 6] || segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return true;
    }
    let first = segments[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || (first & 0xffc0) == 0xfe80
        || (first & 0xfe00) == 0xfc00
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn steps(value: Value) -> Vec<Step> {
        serde_json::from_value(value).unwrap()
    }

    fn issues(value: Value) -> Vec<StepIssue> {
        compile(&steps(value), Mode::Actuator).unwrap_err()
    }

    fn paths(issues: &[StepIssue]) -> Vec<&str> {
        issues.iter().map(|i| i.path.as_str()).collect()
    }

    fn http(url: &str) -> Value {
        json!({"type": "http", "method": "GET", "url": url})
    }

    /// `Mode::DynamicRoute` valida come `Mode::Actuator` (spec del pezzo 3,
    /// §8.2): stesso risultato su una sequenza valida e stessi errori su una
    /// non valida.
    #[test]
    fn route_mode_compiles_like_actuator() {
        let valid = steps(json!([
            { "type": "http", "method": "GET", "url": "https://crm.example/morosi/{{caller.number}}",
              "extract": [{ "var": "moroso", "pointer": "/moroso" }],
              "timeout_s": 2 },
            { "type": "if", "match": "all",
              "conditions": [{ "var": "moroso", "op": "eq", "value": "true" }],
              "then": [{ "type": "goto", "destination": { "kind": "queue", "number": "600" } }],
              "else": [{ "type": "hangup" }] }
        ]));
        let actuator = compile(&valid, Mode::Actuator).unwrap();
        let route = compile(&valid, Mode::DynamicRoute).unwrap();
        assert_eq!(format!("{route:?}"), format!("{actuator:?}"));
        let invalid = steps(json!([
            { "type": "http", "method": "GET", "url": "ftp://x" },
            { "type": "set", "var": "", "value": "1" }
        ]));
        let actuator = compile(&invalid, Mode::Actuator).unwrap_err();
        let route = compile(&invalid, Mode::DynamicRoute).unwrap_err();
        assert!(!route.is_empty());
        assert_eq!(route, actuator);
    }

    #[test]
    fn valid_example_compiles() {
        let flow = compile(
            &steps(json!([
                { "type": "http", "method": "POST",
                  "url": "https://cancello.example/api/apri?varco={{varco}}",
                  "headers": [{ "name": "X-Chiamante", "value": "{{caller.number}}" }],
                  "auth": { "secret_id": "6760a1b2c3d4e5f607182930", "mode": "bearer" },
                  "body": { "kind": "json", "template": "{\"da\": \"{{caller.number}}\"}" },
                  "extract": [{ "var": "stato", "pointer": "/status" }],
                  "on_error": [{ "type": "play", "sound": "guasto" }, { "type": "hangup" }] },
                { "type": "set", "var": "varco", "value": "1" },
                { "type": "if", "match": "all",
                  "conditions": [{ "var": "stato", "op": "eq", "value": "open" }],
                  "else": [{ "type": "goto", "destination": { "kind": "extension", "number": "201" } }] },
                { "type": "read_digits", "var": "codice", "prompt": "chiedi",
                  "max_digits": 6, "timeout_s": 10 }
            ])),
            Mode::Actuator,
        )
        .unwrap();
        assert_eq!(flow.secret_ids().len(), 1);
        assert_eq!(flow.secret_ids()[0].0, "steps.0.auth.secret_id");
        let sounds: Vec<&str> = flow.sounds().iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(sounds, ["steps.0.on_error.0.sound", "steps.3.prompt"]);
        assert_eq!(flow.destinations()[0].0, "steps.2.else.0.destination");
        // la variabile `varco` è assegnata dopo l'uso: basta che esista
        assert_eq!(flow.steps.len(), 4);
    }

    #[test]
    fn host_template_rejected() {
        let found = issues(json!([
            http("https://{{h}}/x"),
            http("https://a.example:{{p}}/"),
            http("{{s}}://a.example/"),
            http("https://a.example/{{h}}?q={{h}}"),
            {"type": "set", "var": "h", "value": "x"},
            {"type": "set", "var": "p", "value": "x"},
            {"type": "set", "var": "s", "value": "x"},
        ]));
        assert_eq!(paths(&found), ["steps.0.url", "steps.1.url", "steps.2.url"]);
    }

    #[test]
    fn all_errors_at_once_with_paths() {
        let found = issues(json!([
            http("ftp://a.example/"),
            {"type": "if", "match": "any",
             "conditions": [{"var": "caller.number", "op": "exists"}],
             "then": [{"type": "set", "var": "Bad", "value": "x"}]},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "on_error": [{"type": "play", "sound": " "}, {"type": "wait", "seconds": 0}]},
        ]));
        assert_eq!(
            paths(&found),
            [
                "steps.0.url",
                "steps.1.then.0.var",
                "steps.2.on_error.0.sound",
                "steps.2.on_error.1.seconds",
            ]
        );
        assert!(found.iter().all(|i| !i.message.is_empty()));
    }

    #[test]
    fn limits_enforced() {
        // 101 passi
        let many: Vec<Value> = (0..101).map(|_| json!({"type": "hangup"})).collect();
        assert_eq!(paths(&issues(json!(many))), ["steps"]);
        let hundred: Vec<Value> = (0..100).map(|_| json!({"type": "hangup"})).collect();
        assert!(compile(&steps(json!(hundred)), Mode::Actuator).is_ok());

        // profondità 6 (cinque livelli sono ammessi)
        let nest = |levels: usize| {
            let mut inner = json!([{"type": "hangup"}]);
            for _ in 0..levels {
                inner = json!([{"type": "if", "match": "all",
                    "conditions": [{"var": "caller.number", "op": "exists"}],
                    "then": inner}]);
            }
            inner
        };
        assert!(compile(&steps(nest(5)), Mode::Actuator).is_ok());
        assert_eq!(
            paths(&issues(nest(6))),
            ["steps.0.then.0.then.0.then.0.then.0.then.0.then"]
        );

        // 11 condizioni
        let conds: Vec<Value> = (0..11)
            .map(|_| json!({"var": "caller.number", "op": "exists"}))
            .collect();
        assert_eq!(
            paths(&issues(
                json!([{"type": "if", "match": "all", "conditions": conds}])
            )),
            ["steps.0.conditions"]
        );
        assert_eq!(
            paths(&issues(
                json!([{"type": "if", "match": "all", "conditions": []}])
            )),
            ["steps.0.conditions"]
        );

        // 21 intestazioni
        let headers: Vec<Value> = (0..21)
            .map(|i| json!({"name": format!("X-{i}"), "value": "v"}))
            .collect();
        assert_eq!(
            paths(&issues(json!([{"type": "http", "method": "GET",
                "url": "https://a.example/", "headers": headers}]))),
            ["steps.0.headers"]
        );

        // URL 2049 (2048 passa)
        let base = "https://a.example/";
        let ok = format!("{base}{}", "a".repeat(2048 - base.len()));
        assert!(compile(&steps(json!([http(&ok)])), Mode::Actuator).is_ok());
        let long = format!("{ok}a");
        assert_eq!(paths(&issues(json!([http(&long)]))), ["steps.0.url"]);

        // corpo 16 KiB + 1
        let body = |len: usize| {
            json!([{"type": "http", "method": "POST", "url": "https://a.example/",
                "body": {"kind": "text", "content_type": "text/plain",
                         "template": "a".repeat(len)}}])
        };
        assert!(compile(&steps(body(16 * 1024)), Mode::Actuator).is_ok());
        assert_eq!(
            paths(&issues(body(16 * 1024 + 1))),
            ["steps.0.body.template"]
        );

        // timeout_s 0 e 31, wait 61, max_digits 33
        for timeout in [0, 31] {
            assert_eq!(
                paths(&issues(json!([{"type": "http", "method": "GET",
                    "url": "https://a.example/", "timeout_s": timeout}]))),
                ["steps.0.timeout_s"]
            );
        }
        for ok in [1, 30] {
            assert!(
                compile(
                    &steps(json!([{"type": "http", "method": "GET",
                        "url": "https://a.example/", "timeout_s": ok}])),
                    Mode::Actuator
                )
                .is_ok()
            );
        }
        assert_eq!(
            paths(&issues(json!([{"type": "wait", "seconds": 61}]))),
            ["steps.0.seconds"]
        );
        assert_eq!(
            paths(&issues(json!([{"type": "read_digits", "var": "a",
                "max_digits": 33, "timeout_s": 5}]))),
            ["steps.0.max_digits"]
        );
        assert_eq!(
            paths(&issues(json!([{"type": "read_digits", "var": "a",
                "max_digits": 3, "timeout_s": 61}]))),
            ["steps.0.timeout_s"]
        );

        // 65 variabili distinte
        let sets: Vec<Value> = (0..65)
            .map(|i| json!({"type": "set", "var": format!("v{i}"), "value": "1"}))
            .collect();
        assert_eq!(paths(&issues(json!(sets))), ["steps"]);
    }

    #[test]
    fn unassigned_variable_rejected() {
        let found = issues(json!([
            {"type": "set", "var": "a", "value": "{{mai}} e {{mai}}"},
            {"type": "if", "match": "all",
             "conditions": [{"var": "altra", "op": "eq", "value": "{{caller.number}}"}]},
        ]));
        assert_eq!(paths(&found), ["steps.0.value", "steps.1.conditions.0.var"]);
        // assegnata più avanti, da un ramo o da `extract`/`status_var`: ammessa
        assert!(
            compile(
                &steps(json!([
                    {"type": "set", "var": "a", "value": "{{b}}{{c}}{{d}}{{error.code}}"},
                    {"type": "http", "method": "GET", "url": "https://a.example/",
                     "status_var": "b", "extract": [{"var": "c", "pointer": "/c"}]},
                    {"type": "read_digits", "var": "d", "max_digits": 1, "timeout_s": 1}
                ])),
                Mode::Actuator
            )
            .is_ok()
        );
    }

    #[test]
    fn dotted_name_not_assignable() {
        let found = issues(json!([
            {"type": "set", "var": "caller.number", "value": "x"},
            {"type": "read_digits", "var": "now.date", "max_digits": 1, "timeout_s": 1},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "status_var": "error.code", "extract": [{"var": "a.b", "pointer": "/x"}]},
            {"type": "set", "var": "9x", "value": "x"},
            {"type": "set", "var": "x23456789012345678901234567890123", "value": "x"},
        ]));
        assert_eq!(
            paths(&found),
            [
                "steps.0.var",
                "steps.1.var",
                "steps.2.status_var",
                "steps.2.extract.0.var",
                "steps.3.var",
                "steps.4.var",
            ]
        );
        assert!(found[0].message.contains("punto"));
    }

    #[test]
    fn regex_too_long_or_invalid() {
        let cond = |pattern: &str| {
            json!([{"type": "if", "match": "all",
                "conditions": [{"var": "caller.number", "op": "regex", "value": pattern}]}])
        };
        assert!(compile(&steps(cond("^\\+39[0-9]+$")), Mode::Actuator).is_ok());
        assert!(compile(&steps(cond(&"a".repeat(256))), Mode::Actuator).is_ok());
        let path = "steps.0.conditions.0.value";
        assert_eq!(paths(&issues(cond(&"a".repeat(257)))), [path]);
        assert_eq!(paths(&issues(cond("(unclosed"))), [path]);
        assert_eq!(paths(&issues(cond("(?=lookahead)x"))), [path]);
        // oltre il size_limit di 64 KiB
        assert_eq!(paths(&issues(cond("(a{100}){100}"))), [path]);
        // `value` e `exists`
        let found = issues(json!([{"type": "if", "match": "all", "conditions": [
            {"var": "caller.number", "op": "exists", "value": "x"},
            {"var": "caller.number", "op": "eq"},
        ]}]));
        assert_eq!(
            paths(&found),
            ["steps.0.conditions.0.value", "steps.0.conditions.1.value"]
        );
    }

    #[test]
    fn auth_header_duplicate_rejected() {
        let call = |mode: Value, header: &str| {
            let mut auth = json!({"secret_id": "6760a1b2c3d4e5f607182930"});
            auth.as_object_mut()
                .unwrap()
                .extend(mode.as_object().unwrap().clone());
            json!([{"type": "http", "method": "GET", "url": "https://a.example/",
                "headers": [{"name": header, "value": "x"}], "auth": auth}])
        };
        for (mode, header) in [
            (json!({"mode": "bearer"}), "authorization"),
            (json!({"mode": "basic"}), "AUTHORIZATION"),
            (
                json!({"mode": "header", "header_name": "X-Api-Key"}),
                "x-api-key",
            ),
        ] {
            assert_eq!(
                paths(&issues(call(mode, header))),
                ["steps.0.headers.0.name"]
            );
        }
        assert!(
            compile(
                &steps(call(
                    json!({"mode": "header", "header_name": "X-Api-Key"}),
                    "X-Other"
                )),
                Mode::Actuator
            )
            .is_ok()
        );
        // header_name / param solo col modo giusto
        let found = issues(json!([
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "auth": {"secret_id": "s", "mode": "bearer", "header_name": "X"}},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "auth": {"secret_id": "s", "mode": "header"}},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "auth": {"secret_id": "s", "mode": "query"}},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "auth": {"secret_id": "s", "mode": "header", "header_name": "X", "param": "p"}},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "auth": {"secret_id": "s", "mode": "query", "param": "p", "header_name": "X"}},
        ]));
        assert_eq!(
            paths(&found),
            [
                "steps.0.auth.header_name",
                "steps.1.auth.header_name",
                "steps.2.auth.param",
                "steps.3.auth.param",
                "steps.4.auth.header_name",
            ]
        );
    }

    #[test]
    fn literal_private_ip_rejected() {
        for url in [
            "http://127.0.0.1/x",
            "https://127.1.2.3:8443/x",
            "http://[::1]/x",
            "http://169.254.169.254/latest",
            "http://[fe80::1]/",
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://172.16.0.1/",
            "http://[fd00::1]/",
            "http://0.0.0.0/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://2130706433/",
            "http://0x7f.1/",
        ] {
            assert_eq!(paths(&issues(json!([http(url)]))), ["steps.0.url"], "{url}");
        }
        for url in [
            "https://8.8.8.8/x",
            "http://[2001:4860:4860::8888]:8080/x",
            "https://cancello.example:8443/x?y=1",
            "HTTPS://A.example/",
            "https://a.example",
        ] {
            assert!(
                compile(&steps(json!([http(url)])), Mode::Actuator).is_ok(),
                "{url}"
            );
        }
        // credenziali, schema, porta
        for url in [
            "https://user:pw@a.example/",
            "https://a.example:0/",
            "https://a.example:99999/",
            "https://a.example:x/",
            "file:///etc/passwd",
            "a.example/x",
            "https:///x",
        ] {
            assert_eq!(paths(&issues(json!([http(url)]))), ["steps.0.url"], "{url}");
        }
    }

    #[test]
    fn authority_tricks_rejected() {
        for url in [
            "http://127.0.0.1\\x/",
            "http://%31%32%37.0.0.1/",
            "http://１２７．０．０．１/",
            "http://[::127.0.0.1]/",
            "http://[64:ff9b::7f00:1]/",
            "http://[::7f00:1]/",
        ] {
            assert_eq!(paths(&issues(json!([http(url)]))), ["steps.0.url"], "{url}");
        }
    }

    #[test]
    fn header_literals_and_names_checked() {
        let found = issues(json!([
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "headers": [{"name": "X-A", "value": "a\r\nX-Evil: 1"},
                         {"name": "X-B", "value": "ok{{caller.name}}"}]},
        ]));
        assert_eq!(paths(&found), ["steps.0.headers.0.value"]);
        for name in [
            "Host",
            "content-length",
            "Transfer-Encoding",
            "CONNECTION",
            "Upgrade",
            "te",
            "Trailer",
            "Proxy-Authorization",
            "proxy-x",
        ] {
            let found = issues(json!([{"type": "http", "method": "GET",
                "url": "https://a.example/", "headers": [{"name": name, "value": "x"}]}]));
            assert_eq!(paths(&found), ["steps.0.headers.0.name"], "{name}");
        }
        assert!(
            compile(
                &steps(
                    json!([{"type": "http", "method": "POST", "url": "https://a.example/",
                    "headers": [{"name": "Content-Type", "value": "application/json"}]}])
                ),
                Mode::Actuator
            )
            .is_ok()
        );
    }

    #[test]
    fn json_body_must_be_valid_json() {
        let body = |template: &str| {
            json!([{"type": "http", "method": "POST", "url": "https://a.example/",
                "body": {"kind": "json", "template": template}}])
        };
        assert!(
            compile(
                &steps(body("{\"a\": \"{{caller.number}}\"}")),
                Mode::Actuator
            )
            .is_ok()
        );
        assert_eq!(
            paths(&issues(body("{\"a\": {{caller.number}}}"))),
            ["steps.0.body.template"]
        );
        assert_eq!(paths(&issues(body("{\"a\": "))), ["steps.0.body.template"]);
    }

    fn script(extra: Value) -> Value {
        let mut step = json!({"type": "script", "script_id": "6761a1b2c3d4e5f607182931"});
        step.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        step
    }

    fn script_destinations(count: usize) -> Value {
        json!(
            (0..count)
                .map(|i| json!({"key": format!("d{i}"),
                    "destination": {"kind": "extension", "number": format!("20{i}")}}))
                .collect::<Vec<_>>()
        )
    }

    /// Gli `outputs` di uno script contano come assegnati per i passi
    /// successivi e nel tetto di 64 variabili.
    #[test]
    fn script_outputs_count_as_assigned() {
        let flow = compile(
            &steps(json!([
                {"type": "set", "var": "prima", "value": "{{moroso}}"},
                script(json!({"outputs": ["moroso", "nota"]})),
                {"type": "if", "match": "all",
                 "conditions": [{"var": "nota", "op": "eq", "value": "x"}]}
            ])),
            Mode::Actuator,
        )
        .unwrap();
        let CStep::Script {
            script_id,
            timeout,
            outputs,
            on_error,
            ..
        } = &flow.steps[1]
        else {
            panic!("passo script atteso");
        };
        assert_eq!(script_id, "6761a1b2c3d4e5f607182931");
        assert_eq!(outputs, &["moroso", "nota"]);
        assert_eq!(*timeout, std::time::Duration::from_secs(5));
        assert!(on_error.is_none());
        assert_eq!(
            flow.script_ids(),
            [(
                "steps.1.script_id".to_string(),
                "6761a1b2c3d4e5f607182931".to_string()
            )]
        );

        // 60 `set` più 5 `outputs`: 65 nomi distinti
        let mut many: Vec<Value> = (0..60)
            .map(|i| json!({"type": "set", "var": format!("v{i}"), "value": "1"}))
            .collect();
        many.push(script(json!({"outputs": ["a", "b", "c", "d", "e"]})));
        assert_eq!(paths(&issues(json!(many.clone()))), ["steps"]);
        many.pop();
        many.push(script(json!({"outputs": ["a", "b", "c", "d"]})));
        assert!(compile(&steps(json!(many)), Mode::Actuator).is_ok());
    }

    /// Nomi doppi o non assegnabili negli `outputs`.
    #[test]
    fn script_rejects_duplicate_outputs() {
        let found = issues(json!([script(
            json!({"outputs": ["moroso", "nota", "moroso", "caller.number", "Bad"]})
        )]));
        assert_eq!(
            paths(&found),
            [
                "steps.0.outputs.2",
                "steps.0.outputs.3",
                "steps.0.outputs.4"
            ]
        );
    }

    #[test]
    fn script_17_outputs_rejected() {
        let names = |count: usize| (0..count).map(|i| format!("o{i}")).collect::<Vec<_>>();
        assert!(
            compile(
                &steps(json!([script(json!({"outputs": names(16)}))])),
                Mode::Actuator
            )
            .is_ok()
        );
        assert_eq!(
            paths(&issues(json!([script(json!({"outputs": names(17)}))]))),
            ["steps.0.outputs"]
        );
    }

    #[test]
    fn script_11_destinations_rejected() {
        assert!(
            compile(
                &steps(json!([script(
                    json!({"destinations": script_destinations(10)})
                )])),
                Mode::Actuator
            )
            .is_ok()
        );
        assert_eq!(
            paths(&issues(json!([script(
                json!({"destinations": script_destinations(11)})
            )]))),
            ["steps.0.destinations"]
        );
    }

    /// Chiavi doppie o non identificatori; `script_id` vuoto.
    #[test]
    fn script_duplicate_keys_rejected() {
        let destination = json!({"kind": "extension", "number": "201"});
        let found = issues(json!([
            script(json!({"destinations": [
                {"key": "amministrazione", "destination": destination},
                {"key": "amministrazione", "destination": destination},
                {"key": "con-trattino", "destination": destination},
                {"key": "", "destination": destination},
            ]})),
            {"type": "script", "script_id": " "}
        ]));
        assert_eq!(
            paths(&found),
            [
                "steps.0.destinations.1.key",
                "steps.0.destinations.2.key",
                "steps.0.destinations.3.key",
                "steps.1.script_id",
            ]
        );
    }

    #[test]
    fn script_timeout_0_and_31_rejected() {
        for timeout in [0, 31] {
            assert_eq!(
                paths(&issues(json!([script(json!({"timeout_s": timeout}))]))),
                ["steps.0.timeout_s"]
            );
        }
        for ok in [1u64, 30] {
            let flow = compile(
                &steps(json!([script(json!({"timeout_s": ok}))])),
                Mode::Actuator,
            )
            .unwrap();
            let CStep::Script { timeout, .. } = &flow.steps[0] else {
                panic!("passo script atteso");
            };
            assert_eq!(*timeout, std::time::Duration::from_secs(ok));
        }
    }

    /// Le destinazioni di uno script entrano in `destinations()` (exten
    /// `g…`, giri e catene) come quelle dei `goto`; `on_error` si compila e
    /// i suoi `goto` compaiono anche loro.
    #[test]
    fn script_destinations_collected() {
        let flow = compile(
            &steps(json!([script(json!({
                "destinations": [
                    {"key": "amministrazione",
                     "destination": {"kind": "extension", "number": "201"}},
                    {"key": "coda", "destination": {"kind": "queue", "number": "600"}}
                ],
                "on_error": [
                    {"type": "goto", "destination": {"kind": "extension", "number": "202"}}
                ]
            }))])),
            Mode::Actuator,
        )
        .unwrap();
        let found: Vec<(&str, &str)> = flow
            .destinations()
            .iter()
            .map(|(path, destination)| (path.as_str(), destination.number.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("steps.0.destinations.0.destination", "201"),
                ("steps.0.destinations.1.destination", "600"),
                ("steps.0.on_error.0.destination", "202"),
            ]
        );
        let CStep::Script {
            destinations,
            on_error,
            ..
        } = &flow.steps[0]
        else {
            panic!("passo script atteso");
        };
        let keys: Vec<&str> = destinations.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["amministrazione", "coda"]);
        assert_eq!(on_error.as_ref().map(Vec::len), Some(1));
        // un `on_error` presente ma vuoto resta presente
        let flow = compile(
            &steps(json!([script(json!({"on_error": []}))])),
            Mode::Actuator,
        )
        .unwrap();
        let CStep::Script { on_error, .. } = &flow.steps[0] else {
            panic!("passo script atteso");
        };
        assert_eq!(on_error.as_ref().map(Vec::len), Some(0));
    }

    #[test]
    fn body_on_get_and_pointer_rules() {
        let found = issues(json!([
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "body": {"kind": "text", "content_type": "text/plain", "template": "x"}},
            {"type": "http", "method": "HEAD", "url": "https://a.example/",
             "body": {"kind": "form", "fields": []}},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "extract": [{"var": "a", "pointer": "status"}]},
            {"type": "http", "method": "GET", "url": "https://a.example/",
             "headers": [{"name": "Bad Name", "value": "x"}, {"name": "", "value": "x"}]},
        ]));
        assert_eq!(
            paths(&found),
            [
                "steps.0.body",
                "steps.1.body",
                "steps.2.extract.0.pointer",
                "steps.3.headers.0.name",
                "steps.3.headers.1.name",
            ]
        );
        assert!(
            compile(
                &steps(
                    json!([{"type": "http", "method": "GET", "url": "https://a.example/",
                    "extract": [{"var": "a", "pointer": ""}, {"var": "b", "pointer": "/x"}]}])
                ),
                Mode::Actuator
            )
            .is_ok()
        );
    }
}
