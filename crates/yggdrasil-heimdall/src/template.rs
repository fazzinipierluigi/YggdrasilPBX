//! Modelli `{{nome}}` (spec §9.2): sintassi propria, senza espressioni, filtri
//! né cicli. Il valore di una variabile si sostituisce con l'escaping del campo
//! in cui il modello sta; il testo scritto dall'amministratore resta com'è
//! (con l'unica eccezione di [`Escape::FormValue`], che codifica tutto il
//! risultato).
//!
//! Il valore di un'intestazione perde i caratteri di controllo e porta il
//! non-ASCII in percent-encoding (sempre valido come `http::HeaderValue`).
//! L'URL ha una via a parte, [`Template::render_url`]: percent-encoding dei
//! valori dopo l'host e rifiuto dei segmenti `.` e `..`. Non c'è un
//! [`Escape`] per l'URL, quindi [`Template::render`] non può saltare quel
//! controllo.
//!
//! Il corpo `text` ([`Escape::None`]) non si protegge: un'iniezione XML o di
//! altro formato è responsabilità dell'amministratore, come da spec.

use crate::vars::Vars;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// Come si tratta il valore sostituito, per campo (§9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escape {
    /// `headers[].value`: caratteri di controllo tolti (niente CR/LF) e
    /// non-ASCII in percent-encoding.
    HeaderValue,
    /// Corpo `json`: escaping di stringa JSON, senza virgolette.
    JsonString,
    /// Corpo `form`: `application/x-www-form-urlencoded`, applicato a tutto
    /// il risultato (testo scritto compreso).
    FormValue,
    /// Nessuno (`text`, `set.value`, `conditions[].value`).
    None,
}

/// Tutto tranne i caratteri non riservati (`A-Z a-z 0-9 - . _ ~`): l'URL e
/// la credenziale in modo `query`.
pub(crate) const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Solo i byte non ASCII (i controlli sono già tolti).
const NON_ASCII: &AsciiSet = percent_encoding::CONTROLS;

const FORM_SAFE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'*');

/// Codifica `application/x-www-form-urlencoded` di un testo (spazio → `+`).
pub fn form_encode(text: &str) -> String {
    utf8_percent_encode(text, FORM_SAFE)
        .to_string()
        .replace("%20", "+")
}

/// Un segmento di percorso, decodificato, è `.` o `..`.
fn has_dot_segment(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let Some(slash) = rest.find(['/', '?', '#']) else {
        return false;
    };
    let after = &rest[slash..];
    let path = &after[..after.find(['?', '#']).unwrap_or(after.len())];
    path.split('/').any(|segment| {
        let decoded = segment.replace("%2e", ".").replace("%2E", ".");
        decoded == "." || decoded == ".."
    })
}

fn push_escaped(out: &mut String, text: &str, escape: Escape) {
    match escape {
        Escape::None => out.push_str(text),
        Escape::HeaderValue => {
            // Controlli tolti; il non-ASCII in percent-encoding, così il
            // valore è sempre valido per `http::HeaderValue`.
            let clean: String = text.chars().filter(|c| !c.is_control()).collect();
            out.push_str(&utf8_percent_encode(&clean, NON_ASCII).to_string());
        }
        Escape::FormValue => out.push_str(&form_encode(text)),
        Escape::JsonString => {
            for c in text.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => out.push(c),
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Lit(String),
    Var(String),
}

/// Modello già analizzato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    parts: Vec<Part>,
}

fn valid_template_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z'))
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

impl Template {
    /// Analizza `text`. Errori: `{{` senza `}}`, nome vuoto o con caratteri
    /// non ammessi (gli spazi interni alle parentesi sono ammessi).
    pub fn parse(text: &str) -> Result<Template, String> {
        let mut parts = Vec::new();
        let mut rest = text;
        while let Some(open) = rest.find("{{") {
            if open > 0 {
                parts.push(Part::Lit(rest[..open].to_string()));
            }
            let after = &rest[open + 2..];
            let Some(close) = after.find("}}") else {
                return Err("modello non chiuso: manca `}}`".to_string());
            };
            let name = after[..close].trim();
            if name.is_empty() {
                return Err("nome di variabile vuoto nel modello".to_string());
            }
            if !valid_template_name(name) {
                return Err("nome di variabile non valido nel modello".to_string());
            }
            parts.push(Part::Var(name.to_string()));
            rest = &after[close + 2..];
        }
        if !rest.is_empty() {
            parts.push(Part::Lit(rest.to_string()));
        }
        Ok(Template { parts })
    }

    /// L'URL (`url`, i valori solo dopo l'host, che la compilazione tiene
    /// senza variabili): percent-encoding dei valori, tranne i caratteri non
    /// riservati (`A-Z a-z 0-9 - . _ ~`). Rifiuta un percorso con un segmento
    /// `.` o `..` (anche percent-encoded, in qualunque maiuscola): il client
    /// lo collasserebbe e la richiesta uscirebbe dal percorso scelto
    /// dall'amministratore. L'errore non cita il valore.
    pub fn render_url(&self, vars: &Vars) -> Result<String, String> {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit(text) => out.push_str(text),
                Part::Var(name) => {
                    out.push_str(&utf8_percent_encode(vars.get(name), UNRESERVED).to_string());
                }
            }
        }
        if has_dot_segment(&out) {
            return Err("il valore di una variabile forma un segmento `.` o `..` nell'URL".into());
        }
        Ok(out)
    }

    /// Se il testo scritto (non le variabili) contiene caratteri di controllo.
    pub fn literal_has_control(&self) -> bool {
        self.parts.iter().any(|part| match part {
            Part::Lit(text) => text.chars().any(char::is_control),
            Part::Var(_) => false,
        })
    }

    /// Modello senza testo (segnaposto per i rami già in errore).
    pub fn empty() -> Template {
        Template { parts: Vec::new() }
    }

    /// Nomi citati, in ordine e con ripetizioni.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().filter_map(|part| match part {
            Part::Var(name) => Some(name.as_str()),
            Part::Lit(_) => None,
        })
    }

    /// Sostituisce le variabili (vuote se non assegnate). Per l'URL c'è
    /// [`Template::render_url`].
    pub fn render(&self, vars: &Vars, escape: Escape) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit(text) if escape == Escape::FormValue => {
                    out.push_str(&form_encode(text));
                }
                Part::Lit(text) => out.push_str(text),
                Part::Var(name) => push_escaped(&mut out, vars.get(name), escape),
            }
        }
        out
    }

    /// Il modello con ogni variabile sostituita da `x` (controllo del corpo
    /// JSON al salvataggio).
    pub fn with_placeholders(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit(text) => out.push_str(text),
                Part::Var(_) => out.push('x'),
            }
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::vars::{Predefined, Vars};

    pub(crate) fn test_vars() -> Vars {
        let now = "2026-12-20T10:00:00[Europe/Rome]".parse().unwrap();
        Vars::new(Predefined {
            caller_number: "+39333".into(),
            caller_name: String::new(),
            caller_extension: String::new(),
            dialed: "600".into(),
            call_id: "c1".into(),
            flow_kind: "actuator".into(),
            flow_name: "cancello".into(),
            flow_number: "600".into(),
            tenant_slug: "acme".into(),
            now,
        })
    }

    fn render(template: &str, escape: Escape, vars: &Vars) -> String {
        Template::parse(template).unwrap().render(vars, escape)
    }

    #[test]
    fn header_value_strips_control_chars() {
        let mut vars = test_vars();
        vars.set("n", "a\r\nX-Evil: 1");
        assert_eq!(render("{{n}}", Escape::HeaderValue, &vars), "aX-Evil: 1");
    }

    #[test]
    fn json_body_escapes_quotes_and_backslash() {
        let mut vars = test_vars();
        let hostile = "a\"b\\c\nd";
        vars.set("n", hostile);
        let body = render("{\"da\": \"{{n}}\"}", Escape::JsonString, &vars);
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["da"], hostile);
    }

    fn render_url(template: &str, vars: &Vars) -> String {
        Template::parse(template).unwrap().render_url(vars).unwrap()
    }

    #[test]
    fn url_template_encodes_reserved() {
        let mut vars = test_vars();
        vars.set("n", "a&b/c?d e");
        assert_eq!(
            render_url("https://h.example/p?x={{n}}", &vars),
            "https://h.example/p?x=a%26b%2Fc%3Fd%20e"
        );
        vars.set("n", "Az09-._~");
        assert_eq!(render_url("{{n}}", &vars), "Az09-._~");
    }

    #[test]
    fn url_dot_segments_rejected() {
        let mut vars = test_vars();
        let template = Template::parse("https://h.example/api/doors/{{n}}/open").unwrap();
        for hostile in ["..", "."] {
            vars.set("n", hostile);
            assert!(template.render_url(&vars).is_err(), "{hostile}");
        }
        // un `%2e%2E` nel valore si ricodifica (`%252e…`): resta testo
        vars.set("n", "%2e%2E");
        assert_eq!(
            template.render_url(&vars).unwrap(),
            "https://h.example/api/doors/%252e%252E/open"
        );
        // valore ottenuto da `extract` (stessa via: `Vars::set`)
        vars.set("n", "ok.x");
        assert_eq!(
            template.render_url(&vars).unwrap(),
            "https://h.example/api/doors/ok.x/open"
        );
        // un segmento `..` nella query non conta
        let query = Template::parse("https://h.example/p?x={{n}}").unwrap();
        vars.set("n", "..");
        assert!(query.render_url(&vars).is_ok());
        // due variabili che compongono `..`
        let pair = Template::parse("https://h.example/{{n}}{{n}}/z").unwrap();
        vars.set("n", ".");
        assert!(pair.render_url(&vars).is_err());
    }

    #[test]
    fn header_value_is_always_valid_for_http() {
        let mut vars = test_vars();
        vars.set("n", "Jos\u{e9}\r\n X\t");
        let out = render("{{n}}", Escape::HeaderValue, &vars);
        assert_eq!(out, "Jos%C3%A9 X");
        assert!(out.bytes().all(|b| (0x20..0x7f).contains(&b)));
    }

    #[test]
    fn literal_control_chars_detected() {
        assert!(
            Template::parse("a\r\nb{{x}}")
                .unwrap()
                .literal_has_control()
        );
        assert!(!Template::parse("a b{{x}}").unwrap().literal_has_control());
    }

    #[test]
    fn form_body_urlencoded() {
        let mut vars = test_vars();
        vars.set("n", "a b&c=d/é");
        assert_eq!(
            render("{{n}}", Escape::FormValue, &vars),
            "a+b%26c%3Dd%2F%C3%A9"
        );
        assert_eq!(form_encode("x y"), "x+y");
    }

    #[test]
    fn template_spaces_inside_braces() {
        let vars = test_vars();
        assert_eq!(
            render("a{{  caller.number }}b{{call.id}}", Escape::None, &vars),
            "a+39333bc1"
        );
        let template = Template::parse("{{ a }}-{{b}}-{{a}}").unwrap();
        assert_eq!(template.names().collect::<Vec<_>>(), ["a", "b", "a"]);
        assert!(Template::parse("{{a").is_err());
        assert!(Template::parse("{{}}").is_err());
        assert!(Template::parse("{{A}}").is_err());
        assert!(Template::parse("{{a b}}").is_err());
        assert_eq!(
            render("lone }} brace", Escape::None, &vars),
            "lone }} brace"
        );
    }
}
