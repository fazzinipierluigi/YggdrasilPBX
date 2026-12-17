//! Modelli `{{nome}}` (spec §9.2): sintassi propria, senza espressioni, filtri
//! né cicli. Il valore di una variabile si sostituisce con l'escaping del campo
//! in cui il modello sta; il testo scritto dall'amministratore resta com'è
//! (con l'unica eccezione di [`Escape::FormValue`], che codifica tutto il
//! risultato).

use crate::vars::Vars;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// Come si tratta il valore sostituito, per campo (§9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escape {
    /// `url`, solo dopo l'host: percent-encoding di tutto tranne i caratteri
    /// non riservati (`A-Z a-z 0-9 - . _ ~`).
    UrlAfterHost,
    /// `headers[].value`: caratteri di controllo tolti (niente CR/LF).
    HeaderValue,
    /// Corpo `json`: escaping di stringa JSON, senza virgolette.
    JsonString,
    /// Corpo `form`: `application/x-www-form-urlencoded`, applicato a tutto
    /// il risultato (testo scritto compreso).
    FormValue,
    /// Nessuno (`text`, `set.value`, `conditions[].value`).
    None,
}

const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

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

fn push_escaped(out: &mut String, text: &str, escape: Escape) {
    match escape {
        Escape::None => out.push_str(text),
        Escape::UrlAfterHost => out.push_str(&utf8_percent_encode(text, UNRESERVED).to_string()),
        Escape::HeaderValue => out.extend(text.chars().filter(|c| !c.is_control())),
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

    /// Sostituisce le variabili (vuote se non assegnate).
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

    #[test]
    fn url_template_encodes_reserved() {
        let mut vars = test_vars();
        vars.set("n", "a&b/c?d e");
        assert_eq!(
            render("https://h.example/p?x={{n}}", Escape::UrlAfterHost, &vars),
            "https://h.example/p?x=a%26b%2Fc%3Fd%20e"
        );
        vars.set("n", "Az09-._~");
        assert_eq!(render("{{n}}", Escape::UrlAfterHost, &vars), "Az09-._~");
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
