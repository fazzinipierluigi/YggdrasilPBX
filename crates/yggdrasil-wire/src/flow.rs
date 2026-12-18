//! Modello dei passi di un attuatore: la sequenza che il motore
//! (`yggdrasil-heimdall`) esegue quando qualcuno chiama il suo numero.
//!
//! Forma JSON della spec `2026-12-17-phase5-engine-actuators-design.md`
//! (§8.1-§8.2 e Ruling P1 del piano), la stessa per v1, pannello, TUI e
//! documenti MongoDB. Ovunque `deny_unknown_fields`: un tipo di passo o un
//! campo sconosciuto non si legge (la v1 risponde 422). Qui solo la forma
//! e la visita; limiti, nomi, modelli e destinazioni si controllano nella
//! compilazione di heimdall e nei servizi.

use crate::destination::Destination;
use serde::{Deserialize, Serialize};

/// Un passo della sequenza.
///
/// Si legge attraverso [`StepIn`], che ha gli stessi tipi con `hangup` come
/// struttura vuota: una variante unitaria di un'enum con tag accetterebbe
/// campi in più, e qui nessun campo sconosciuto si legge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[serde(from = "StepIn")]
pub enum Step {
    Http(HttpStep),
    If(IfStep),
    Set(SetStep),
    Wait(WaitStep),
    Play(PlayStep),
    ReadDigits(ReadDigitsStep),
    Goto(GotoStep),
    /// Termina: riaggancio.
    Hangup,
    /// Esegue uno script del tenant in isolamento (spec degli script, §14).
    Script(ScriptStep),
}

/// Forma di lettura di [`Step`].
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum StepIn {
    Http(HttpStep),
    If(IfStep),
    Set(SetStep),
    Wait(WaitStep),
    Play(PlayStep),
    ReadDigits(ReadDigitsStep),
    Goto(GotoStep),
    Hangup(HangupStep),
    Script(ScriptStep),
}

/// `hangup` non ha campi.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HangupStep {}

impl From<StepIn> for Step {
    fn from(step: StepIn) -> Self {
        match step {
            StepIn::Http(step) => Step::Http(step),
            StepIn::If(step) => Step::If(step),
            StepIn::Set(step) => Step::Set(step),
            StepIn::Wait(step) => Step::Wait(step),
            StepIn::Play(step) => Step::Play(step),
            StepIn::ReadDigits(step) => Step::ReadDigits(step),
            StepIn::Goto(step) => Step::Goto(step),
            StepIn::Hangup(HangupStep {}) => Step::Hangup,
            StepIn::Script(step) => Step::Script(step),
        }
    }
}

/// Metodo di una richiesta `http`, in maiuscolo come nel JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

/// Come una credenziale del portafoglio entra nella richiesta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// `Authorization: Bearer <valore>`.
    Bearer,
    /// `Authorization: Basic <base64>`.
    Basic,
    /// Intestazione di nome `header_name`.
    Header,
    /// Parametro di query di nome `param`.
    Query,
}

/// Credenziale del portafoglio usata da un passo `http`. Porta solo
/// l'identificatore: il valore si risolve al momento del passo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct HttpAuth {
    pub secret_id: String,
    pub mode: AuthMode,
    /// Solo per `mode: header`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
    /// Solo per `mode: query`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
}

/// Intestazione della richiesta: il valore è un modello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct HeaderTemplate {
    pub name: String,
    pub value: String,
}

/// Coppia di un corpo `form`: il valore è un modello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct FormField {
    pub name: String,
    pub value: String,
}

/// Corpo della richiesta (Ruling P1). `content_type` solo per `text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HttpBody {
    Json {
        template: String,
    },
    Form {
        fields: Vec<FormField>,
    },
    Text {
        content_type: String,
        template: String,
    },
}

/// Valore estratto dalla risposta JSON con un JSON Pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct Extract {
    pub var: String,
    pub pointer: String,
}

/// Una richiesta HTTP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct HttpStep {
    pub method: HttpMethod,
    /// Modello: solo percorso e query possono contenere variabili.
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<HeaderTemplate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<HttpAuth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<HttpBody>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u8>,
    /// Qualunque codice di risposta è un successo.
    #[serde(default)]
    pub any_status: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_var: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extract: Vec<Extract>,
    /// Eseguito se il passo fallisce; poi la sequenza prosegue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "openapi", schema(no_recursion))]
    pub on_error: Vec<Step>,
}

/// Come si combinano le condizioni di un `if`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Match {
    All,
    Any,
}

/// Operatore di una condizione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum CondOp {
    Eq,
    Ne,
    Contains,
    Gt,
    Ge,
    Lt,
    Le,
    Exists,
    Regex,
}

/// Una condizione di un `if`: `value` manca solo per `exists`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub var: String,
    pub op: CondOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Esegue un ramo o l'altro, poi prosegue col passo successivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct IfStep {
    #[serde(rename = "match")]
    pub match_: Match,
    pub conditions: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "openapi", schema(no_recursion))]
    pub then: Vec<Step>,
    #[serde(rename = "else", default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "openapi", schema(no_recursion))]
    pub else_: Vec<Step>,
}

/// Assegna una variabile; `value` è un modello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct SetStep {
    pub var: String,
    pub value: String,
}

/// Attesa, da 1 a 60 secondi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct WaitStep {
    pub seconds: u8,
}

/// Riproduce un audio della libreria del tenant (nome statico).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct PlayStep {
    pub sound: String,
}

/// Terminatore di `read_digits`: `#` o `*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum Terminator {
    #[serde(rename = "#")]
    Hash,
    #[serde(rename = "*")]
    Star,
}

/// Legge le cifre digitate da chi chiama.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ReadDigitsStep {
    pub var: String,
    /// Audio facoltativo, interrotto dalla prima cifra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    pub max_digits: u8,
    pub timeout_s: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminator: Option<Terminator>,
}

/// Termina la sequenza e torna al dialplan verso `destination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct GotoStep {
    pub destination: Destination,
}

/// `timeout_s` di un passo `script` se non lo dice (spec degli script,
/// §14.1; lo stesso valore di `heimdall::limits::DEFAULT_SCRIPT_TIMEOUT_S`).
pub const DEFAULT_SCRIPT_TIMEOUT_S: u32 = 5;

fn default_script_timeout_s() -> u32 {
    DEFAULT_SCRIPT_TIMEOUT_S
}

/// Una destinazione che lo script può scegliere, per chiave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ScriptDestination {
    /// Identificatore unico nel passo: lo script restituisce questa chiave.
    pub key: String,
    pub destination: Destination,
}

/// Esegue uno script del tenant (spec degli script, §14.1): legge le
/// variabili, può assegnare quelle di `outputs` e scegliere una delle
/// `destinations` (allora termina come un `goto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ScriptStep {
    /// Identificatore (esadecimale) dello script del tenant.
    pub script_id: String,
    /// Tempo del passo, avvio del processo e rete compresi.
    #[serde(default = "default_script_timeout_s")]
    pub timeout_s: u32,
    /// Variabili che lo script può assegnare.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub destinations: Vec<ScriptDestination>,
    /// Eseguito se il passo fallisce (con `error.code`); poi la sequenza
    /// prosegue. Assente: l'errore chiude la sequenza.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(no_recursion))]
    pub on_error: Option<Vec<Step>>,
}

/// Visita ogni passo di `steps`, rami compresi, in ordine: prima il passo,
/// poi i suoi rami (`on_error`; `then` ed `else`). Il percorso è quello dei
/// campi del JSON: `"2"`, `"2.then.0"`, `"0.on_error.1"`, `"1.else.0"`.
pub fn walk_steps<'a>(steps: &'a [Step], visit: &mut dyn FnMut(&str, &'a Step)) {
    walk_list(steps, "", visit);
}

fn walk_list<'a>(steps: &'a [Step], prefix: &str, visit: &mut dyn FnMut(&str, &'a Step)) {
    for (index, step) in steps.iter().enumerate() {
        let path = if prefix.is_empty() {
            index.to_string()
        } else {
            format!("{prefix}.{index}")
        };
        step.walk(&path, visit);
    }
}

impl Step {
    /// Visita questo passo (con il percorso `path`) e i suoi rami, come
    /// [`walk_steps`].
    pub fn walk<'a>(&'a self, path: &str, visit: &mut dyn FnMut(&str, &'a Step)) {
        visit(path, self);
        match self {
            Step::Http(http) => walk_list(&http.on_error, &format!("{path}.on_error"), visit),
            Step::Script(script) => {
                if let Some(on_error) = &script.on_error {
                    walk_list(on_error, &format!("{path}.on_error"), visit);
                }
            }
            Step::If(branch) => {
                walk_list(&branch.then, &format!("{path}.then"), visit);
                walk_list(&branch.else_, &format!("{path}.else"), visit);
            }
            Step::Set(_)
            | Step::Wait(_)
            | Step::Play(_)
            | Step::ReadDigits(_)
            | Step::Goto(_)
            | Step::Hangup => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::destination::DestinationKind;
    use serde_json::{Value, json};

    fn example() -> Value {
        json!([
          { "type": "http", "method": "POST",
            "url": "https://cancello.example/api/apri?varco={{varco}}",
            "headers": [{ "name": "X-Chiamante", "value": "{{caller.number}}" }],
            "auth": { "secret_id": "6760a1b2c3d4e5f607182930", "mode": "bearer" },
            "body": { "kind": "json", "template": "{\"da\": \"{{caller.number}}\"}" },
            "timeout_s": 5, "any_status": false, "status_var": "codice_http",
            "extract": [{ "var": "stato", "pointer": "/status" }],
            "on_error": [{ "type": "play", "sound": "cancello-guasto" }, { "type": "hangup" }] },
          { "type": "if", "match": "all",
            "conditions": [{ "var": "stato", "op": "eq", "value": "open" }],
            "then": [{ "type": "play", "sound": "cancello-aperto" }],
            "else": [{ "type": "goto", "destination": { "kind": "extension", "number": "201" } }] },
          { "type": "set", "var": "nota", "value": "{{caller.name}} alle {{now.time}}" },
          { "type": "wait", "seconds": 2 },
          { "type": "read_digits", "var": "codice", "prompt": "chiedi-codice",
            "max_digits": 6, "timeout_s": 10, "terminator": "#" },
          { "type": "hangup" }
        ])
    }

    /// L'esempio del §8.1 si legge e si riscrive identico.
    #[test]
    fn step_json_roundtrip() {
        let steps: Vec<Step> = serde_json::from_value(example()).unwrap();
        assert_eq!(steps.len(), 6);
        assert_eq!(serde_json::to_value(&steps).unwrap(), example());
        let Step::Http(http) = &steps[0] else {
            panic!("il primo passo è http");
        };
        assert_eq!(http.method, HttpMethod::Post);
        assert_eq!(http.auth.as_ref().unwrap().mode, AuthMode::Bearer);
        assert!(matches!(http.body, Some(HttpBody::Json { .. })));
        let Step::If(branch) = &steps[1] else {
            panic!("il secondo passo è if");
        };
        assert_eq!(branch.match_, Match::All);
        assert_eq!(branch.conditions[0].op, CondOp::Eq);
        assert_eq!(
            branch.else_,
            vec![Step::Goto(GotoStep {
                destination: Destination::new(DestinationKind::Extension, "201")
            })]
        );
        let Step::ReadDigits(digits) = &steps[4] else {
            panic!("il quinto passo è read_digits");
        };
        assert_eq!(digits.terminator, Some(Terminator::Hash));
    }

    /// Metodi in maiuscolo, terminatori `#` e `*`, corpi `form` e `text`.
    #[test]
    fn serde_names() {
        for (method, name) in [
            (HttpMethod::Get, "GET"),
            (HttpMethod::Head, "HEAD"),
            (HttpMethod::Post, "POST"),
            (HttpMethod::Put, "PUT"),
            (HttpMethod::Patch, "PATCH"),
            (HttpMethod::Delete, "DELETE"),
        ] {
            assert_eq!(serde_json::to_value(method).unwrap(), json!(name));
        }
        assert_eq!(serde_json::to_value(Terminator::Star).unwrap(), json!("*"));
        let form = HttpBody::Form {
            fields: vec![FormField {
                name: "a".into(),
                value: "{{b}}".into(),
            }],
        };
        assert_eq!(
            serde_json::to_value(&form).unwrap(),
            json!({"kind": "form", "fields": [{"name": "a", "value": "{{b}}"}]})
        );
        let text = HttpBody::Text {
            content_type: "text/plain".into(),
            template: "x".into(),
        };
        assert_eq!(
            serde_json::to_value(&text).unwrap(),
            json!({"kind": "text", "content_type": "text/plain", "template": "x"})
        );
        for op in [
            "eq", "ne", "contains", "gt", "ge", "lt", "le", "exists", "regex",
        ] {
            let parsed: CondOp = serde_json::from_value(json!(op)).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), json!(op));
        }
        for mode in ["bearer", "basic", "header", "query"] {
            let parsed: AuthMode = serde_json::from_value(json!(mode)).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), json!(mode));
        }
    }

    /// Tipo di passo o campo sconosciuto (a ogni livello): errore.
    #[test]
    fn unknown_step_type_or_field_rejected() {
        let cases = [
            json!({"type": "script", "source": "x"}),
            json!({"type": "wait", "seconds": 1, "extra": true}),
            json!({"type": "hangup", "extra": true}),
            json!({"type": "play"}),
            json!({"seconds": 1}),
            json!({"type": "http", "method": "GET", "url": "https://a.example/", "retries": 3}),
            json!({"type": "http", "method": "get", "url": "https://a.example/"}),
            json!({"type": "http", "method": "GET", "url": "https://a.example/",
                   "auth": {"secret_id": "x", "mode": "bearer", "extra": 1}}),
            json!({"type": "http", "method": "GET", "url": "https://a.example/",
                   "body": {"kind": "xml", "template": "x"}}),
            json!({"type": "http", "method": "GET", "url": "https://a.example/",
                   "body": {"kind": "json", "template": "x", "content_type": "a/b"}}),
            json!({"type": "if", "match": "all", "conditions": [], "elif": []}),
            json!({"type": "if", "match": "all",
                   "conditions": [{"var": "a", "op": "like", "value": "x"}]}),
            json!({"type": "read_digits", "var": "a", "max_digits": 1, "timeout_s": 1,
                   "terminator": "@"}),
            json!({"type": "goto", "destination": {"kind": "extension", "number": "1"},
                   "extra": 1}),
            json!({"type": "goto", "destination": {"kind": "sip", "number": "1"}}),
        ];
        for case in cases {
            assert!(
                serde_json::from_value::<Step>(case.clone()).is_err(),
                "{case}"
            );
        }
    }

    fn script_example() -> Value {
        json!({ "type": "script", "script_id": "6761a1b2c3d4e5f607182931", "timeout_s": 5,
          "outputs": ["moroso", "nota"],
          "destinations": [
            { "key": "amministrazione",
              "destination": { "kind": "extension", "number": "201" } } ],
          "on_error": [ { "type": "set", "var": "moroso", "value": "sconosciuto" } ] })
    }

    /// L'esempio del §14.1 della spec degli script si legge e si riscrive
    /// identico; senza `timeout_s` vale 5, senza liste restano vuote.
    #[test]
    fn script_step_roundtrip() {
        let step: Step = serde_json::from_value(script_example()).unwrap();
        let Step::Script(script) = &step else {
            panic!("il passo è script");
        };
        assert_eq!(script.script_id, "6761a1b2c3d4e5f607182931");
        assert_eq!(script.timeout_s, 5);
        assert_eq!(script.outputs, ["moroso", "nota"]);
        assert_eq!(
            script.destinations,
            vec![ScriptDestination {
                key: "amministrazione".into(),
                destination: Destination::new(DestinationKind::Extension, "201"),
            }]
        );
        assert_eq!(script.on_error.as_ref().map(Vec::len), Some(1));
        assert_eq!(serde_json::to_value(&step).unwrap(), script_example());

        let bare: Step =
            serde_json::from_value(json!({"type": "script", "script_id": "x"})).unwrap();
        assert_eq!(
            bare,
            Step::Script(ScriptStep {
                script_id: "x".into(),
                timeout_s: 5,
                outputs: vec![],
                destinations: vec![],
                on_error: None,
            })
        );
        assert_eq!(
            serde_json::to_value(&bare).unwrap(),
            json!({"type": "script", "script_id": "x", "timeout_s": 5})
        );

        let mut paths = Vec::new();
        step.walk("3", &mut |path, _| paths.push(path.to_string()));
        assert_eq!(paths, ["3", "3.on_error.0"]);
    }

    /// Un campo sconosciuto nel passo, in una destinazione o nel ramo
    /// `on_error` non si legge.
    #[test]
    fn script_step_rejects_unknown_fields() {
        let mut extra = script_example();
        extra["code"] = json!("export function main() {}");
        let mut destination = script_example();
        destination["destinations"][0]["label"] = json!("x");
        let mut branch = script_example();
        branch["on_error"][0]["extra"] = json!(1);
        let cases = [
            extra,
            destination,
            branch,
            json!({"type": "script"}),
            json!({"type": "script", "script_id": "x", "timeout_s": "5"}),
            json!({"type": "script", "script_id": "x", "destinations": [{"key": "a"}]}),
        ];
        for case in cases {
            assert!(
                serde_json::from_value::<Step>(case.clone()).is_err(),
                "{case}"
            );
        }
    }

    /// La visita è in ordine: prima il passo, poi `on_error`, `then`, `else`.
    #[test]
    fn walk_visits_branches_in_order() {
        let steps: Vec<Step> = serde_json::from_value(example()).unwrap();
        let mut seen: Vec<(String, &'static str)> = Vec::new();
        walk_steps(&steps, &mut |path, step| {
            let kind = match step {
                Step::Http(_) => "http",
                Step::If(_) => "if",
                Step::Set(_) => "set",
                Step::Wait(_) => "wait",
                Step::Play(_) => "play",
                Step::ReadDigits(_) => "read_digits",
                Step::Goto(_) => "goto",
                Step::Script(_) => "script",
                Step::Hangup => "hangup",
            };
            seen.push((path.to_string(), kind));
        });
        let expected = [
            ("0", "http"),
            ("0.on_error.0", "play"),
            ("0.on_error.1", "hangup"),
            ("1", "if"),
            ("1.then.0", "play"),
            ("1.else.0", "goto"),
            ("2", "set"),
            ("3", "wait"),
            ("4", "read_digits"),
            ("5", "hangup"),
        ];
        let expected: Vec<(String, &str)> = expected
            .iter()
            .map(|(path, kind)| (path.to_string(), *kind))
            .collect();
        assert_eq!(seen, expected);
    }

    /// `Step::walk` parte dal percorso dato e annida i rami.
    #[test]
    fn walk_from_a_path() {
        let nested = Step::If(IfStep {
            match_: Match::Any,
            conditions: vec![],
            then: vec![Step::If(IfStep {
                match_: Match::All,
                conditions: vec![],
                then: vec![],
                else_: vec![Step::Hangup],
            })],
            else_: vec![],
        });
        let mut paths = Vec::new();
        nested.walk("7", &mut |path, _| paths.push(path.to_string()));
        assert_eq!(paths, ["7", "7.then.0", "7.then.0.else.0"]);
    }
}
