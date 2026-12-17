//! Condizioni di un `if` (spec §10).

use crate::template::{Escape, Template};
use crate::vars::Vars;
use regex::Regex;
use yggdrasil_wire::flow::{CondOp, Match};

/// Condizione compilata: il valore è un modello già analizzato (la regex è
/// statica e già compilata).
#[derive(Debug, Clone)]
pub struct CompiledCondition {
    pub var: String,
    pub op: CondOp,
    /// Assente solo per `exists` e `regex`.
    pub value: Option<Template>,
    /// Solo per `regex`.
    pub regex: Option<Regex>,
}

/// Nota per il registro: un lato di un confronto numerico non è un numero.
pub const NOT_NUMERIC: &str = "operando non numerico";

enum Number {
    Int(i64),
    Float(f64),
}

fn parse_number(text: &str) -> Option<Number> {
    if let Ok(int) = text.parse::<i64>() {
        return Some(Number::Int(int));
    }
    match text.parse::<f64>() {
        Ok(float) if float.is_finite() => Some(Number::Float(float)),
        _ => None,
    }
}

fn compare(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    match (parse_number(left)?, parse_number(right)?) {
        (Number::Int(a), Number::Int(b)) => Some(a.cmp(&b)),
        (Number::Int(a), Number::Float(b)) => (a as f64).partial_cmp(&b),
        (Number::Float(a), Number::Int(b)) => a.partial_cmp(&(b as f64)),
        (Number::Float(a), Number::Float(b)) => a.partial_cmp(&b),
    }
}

/// Valuta una condizione. Il secondo elemento è una nota per il registro
/// (confronto numerico con un lato non numerico: la condizione è falsa).
pub fn evaluate(cond: &CompiledCondition, vars: &Vars) -> (bool, Option<&'static str>) {
    use std::cmp::Ordering::{Greater, Less};
    let left = vars.get(&cond.var);
    let right = cond
        .value
        .as_ref()
        .map(|template| template.render(vars, Escape::None))
        .unwrap_or_default();
    match cond.op {
        CondOp::Eq => (left == right, None),
        CondOp::Ne => (left != right, None),
        CondOp::Contains => (left.contains(right.as_str()), None),
        CondOp::Exists => (!left.is_empty(), None),
        CondOp::Regex => (
            cond.regex.as_ref().is_some_and(|re| re.is_match(left)),
            None,
        ),
        CondOp::Gt | CondOp::Ge | CondOp::Lt | CondOp::Le => match compare(left, &right) {
            None => (false, Some(NOT_NUMERIC)),
            Some(order) => (
                match cond.op {
                    CondOp::Gt => order == Greater,
                    CondOp::Ge => order != Less,
                    CondOp::Lt => order == Less,
                    _ => order != Greater,
                },
                None,
            ),
        },
    }
}

/// Esito di un `if`: il risultato, quello di ogni condizione (per il
/// registro) e le note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfOutcome {
    pub result: bool,
    pub results: Vec<bool>,
    pub notes: Vec<&'static str>,
}

/// Valuta tutte le condizioni di un `if` e le combina con `match_`.
pub fn evaluate_all(match_: Match, conds: &[CompiledCondition], vars: &Vars) -> IfOutcome {
    let mut results = Vec::with_capacity(conds.len());
    let mut notes = Vec::new();
    for cond in conds {
        let (value, note) = evaluate(cond, vars);
        results.push(value);
        notes.extend(note);
    }
    let result = match match_ {
        Match::All => results.iter().all(|r| *r),
        Match::Any => results.iter().any(|r| *r),
    };
    IfOutcome {
        result,
        results,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{CStep, Mode, compile};
    use crate::template::tests::test_vars;
    use serde_json::json;
    use yggdrasil_wire::flow::Step;

    fn cond(var: &str, op: &str, value: Option<&str>) -> CompiledCondition {
        let mut condition = json!({"var": var, "op": op});
        if let Some(value) = value {
            condition["value"] = json!(value);
        }
        let steps: Vec<Step> = serde_json::from_value(json!([
            {"type": "set", "var": "a", "value": "1"},
            {"type": "set", "var": "b", "value": "1"},
            {"type": "if", "match": "all", "conditions": [condition]}
        ]))
        .unwrap();
        let flow = compile(&steps, Mode::Actuator).unwrap();
        let Some(CStep::If(branch)) = flow.steps.into_iter().nth(2) else {
            panic!("manca l'if");
        };
        branch.conditions.into_iter().next().unwrap()
    }

    fn eval(var_value: &str, op: &str, value: Option<&str>) -> (bool, Option<&'static str>) {
        let mut vars = test_vars();
        vars.set("a", var_value);
        vars.set("b", "other");
        evaluate(&cond("a", op, value), &vars)
    }

    #[test]
    fn condition_operators() {
        assert_eq!(eval("open", "eq", Some("open")), (true, None));
        assert_eq!(eval("open", "eq", Some("Open")), (false, None));
        assert_eq!(eval("open", "ne", Some("Open")), (true, None));
        assert_eq!(eval("open", "ne", Some("open")), (false, None));
        assert_eq!(eval("abcdef", "contains", Some("cde")), (true, None));
        assert_eq!(eval("abcdef", "contains", Some("CDE")), (false, None));
        assert_eq!(eval("", "exists", None), (false, None));
        assert_eq!(eval("x", "exists", None), (true, None));
        assert_eq!(eval("10", "gt", Some("9")), (true, None));
        assert_eq!(eval("9", "gt", Some("9")), (false, None));
        assert_eq!(eval("9", "ge", Some("9")), (true, None));
        assert_eq!(eval("8", "ge", Some("9")), (false, None));
        assert_eq!(eval("8", "lt", Some("9")), (true, None));
        assert_eq!(eval("9", "lt", Some("9")), (false, None));
        assert_eq!(eval("9", "le", Some("9")), (true, None));
        assert_eq!(eval("10", "le", Some("9")), (false, None));
        assert_eq!(eval("1.5", "lt", Some("2")), (true, None));
        assert_eq!(eval("2", "ge", Some("1.5")), (true, None));
        assert_eq!(eval("1.5", "le", Some("1.5")), (true, None));
        // `gt` con un non numero: falso con nota
        assert_eq!(eval("abc", "gt", Some("1")), (false, Some(NOT_NUMERIC)));
        assert_eq!(eval("1", "le", Some("abc")), (false, Some(NOT_NUMERIC)));
        assert_eq!(eval("", "lt", Some("1")), (false, Some(NOT_NUMERIC)));
        assert_eq!(eval("NaN", "gt", Some("1")), (false, Some(NOT_NUMERIC)));
        // regex: maiuscole distinte, `(?i)` le ignora
        assert_eq!(eval("Hello", "regex", Some("^hel")), (false, None));
        assert_eq!(eval("Hello", "regex", Some("(?i)^hel")), (true, None));
        assert_eq!(eval("Hello", "regex", Some("l+o$")), (true, None));
        // il valore è un modello
        assert_eq!(eval("other", "eq", Some("{{b}}")), (true, None));
    }

    #[test]
    fn condition_all_and_any() {
        let mut vars = test_vars();
        vars.set("a", "1");
        vars.set("b", "2");
        let conds = [cond("a", "eq", Some("1")), cond("b", "gt", Some("x"))];
        let all = evaluate_all(Match::All, &conds, &vars);
        assert_eq!(all.results, [true, false]);
        assert!(!all.result);
        assert_eq!(all.notes, [NOT_NUMERIC]);
        assert!(evaluate_all(Match::Any, &conds, &vars).result);
        assert!(evaluate_all(Match::All, &conds[..1], &vars).result);
        assert!(!evaluate_all(Match::Any, &conds[1..], &vars).result);
    }
}
