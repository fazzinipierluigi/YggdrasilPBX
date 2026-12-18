//! Rami che possono finire senza `goto` né `hangup` (spec del pezzo 3, §8.2,
//! Ruling P3). Non sono errori: l'instradamento li annota e a tempo di
//! chiamata il ripiego li copre.

use yggdrasil_wire::flow::Step;

/// Percorsi dei rami aperti di `steps`. La lista principale ha percorso `""`;
/// i rami di un `if` finale `"{i}.then"` e `"{i}.else"`, prefissati da quello
/// della lista padre. Un `if` che non è l'ultimo passo non produce voci e
/// `on_error` non si visita.
pub fn open_ends(steps: &[Step]) -> Vec<String> {
    let mut out = Vec::new();
    collect(steps, "", &mut out);
    out
}

fn join(prefix: &str, tail: &str) -> String {
    if prefix.is_empty() {
        tail.to_string()
    } else {
        format!("{prefix}.{tail}")
    }
}

fn collect(steps: &[Step], path: &str, out: &mut Vec<String>) {
    match steps.last() {
        None => out.push(path.to_string()),
        Some(Step::Goto(_) | Step::Hangup) => {}
        Some(Step::If(branch)) => {
            let index = steps.len() - 1;
            collect(&branch.then, &join(path, &format!("{index}.then")), out);
            collect(&branch.else_, &join(path, &format!("{index}.else")), out);
        }
        Some(_) => out.push(path.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn steps(value: Value) -> Vec<Step> {
        serde_json::from_value(value).expect("passi di prova")
    }

    fn goto() -> Value {
        json!({"type": "goto", "destination": {"kind": "hangup", "number": ""}})
    }

    fn http() -> Value {
        json!({"type": "http", "method": "GET", "url": "https://example.com/x"})
    }

    fn set() -> Value {
        json!({"type": "set", "var": "a", "value": "b"})
    }

    fn cond_if(then: Vec<Value>, else_: Vec<Value>) -> Value {
        json!({"type": "if", "match": "all",
            "conditions": [{"var": "a", "op": "exists"}],
            "then": then, "else": else_})
    }

    fn ends(value: Value) -> Vec<String> {
        open_ends(&steps(value))
    }

    /// Uno `script` può non scegliere una destinazione: non chiude mai una
    /// lista, nemmeno con un `goto` nel suo `on_error`.
    #[test]
    fn open_ends_script_last_is_open() {
        let script = json!({"type": "script", "script_id": "6761a1b2c3d4e5f607182931",
            "destinations": [{"key": "a", "destination": {"kind": "hangup", "number": ""}}],
            "on_error": [goto()]});
        assert_eq!(ends(json!([script.clone()])), vec![""]);
        assert_eq!(
            ends(json!([cond_if(vec![script.clone()], vec![goto()])])),
            vec!["0.then"]
        );
        assert_eq!(ends(json!([script, goto()])), Vec::<String>::new());
    }

    #[test]
    fn open_ends_rules() {
        assert_eq!(ends(json!([http(), goto()])), Vec::<String>::new());
        assert_eq!(ends(json!([http()])), vec![""]);
        assert_eq!(ends(json!([])), vec![""]);
        assert_eq!(ends(json!([cond_if(vec![goto()], vec![])])), vec!["0.else"]);
        assert_eq!(
            ends(json!([
                http(),
                cond_if(vec![json!({"type": "hangup"})], vec![set()])
            ])),
            vec!["1.else"]
        );
        assert_eq!(
            ends(json!([cond_if(vec![goto()], vec![goto()]), set()])),
            vec![""]
        );
        let mut with_handler = http();
        with_handler["on_error"] = json!([goto()]);
        assert_eq!(ends(json!([with_handler])), vec![""]);

        // il ramo più interno aperto è l'else dell'if più profondo
        let mut deep = cond_if(vec![goto()], vec![]);
        for _ in 0..4 {
            deep = cond_if(vec![deep], vec![goto()]);
        }
        assert_eq!(
            ends(json!([deep])),
            vec!["0.then.0.then.0.then.0.then.0.else"]
        );

        assert_eq!(
            ends(json!([cond_if(
                vec![cond_if(vec![goto()], vec![goto()])],
                vec![goto()]
            )])),
            Vec::<String>::new()
        );
    }
}
