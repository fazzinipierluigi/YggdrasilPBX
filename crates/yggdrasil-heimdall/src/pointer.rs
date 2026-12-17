//! Estrazione di un valore da una risposta JSON con un JSON Pointer
//! (RFC 6901).

use serde_json::Value;

/// Il valore a `pointer` come testo: stringhe senza virgolette, numeri e
/// booleani come testo, oggetti e array come JSON compatto. Assente o
/// `null`: `None`. Il puntatore vuoto indica la radice.
pub fn extract(json: &Value, pointer: &str) -> Option<String> {
    match json.pointer(pointer)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(number.to_string()),
        other @ (Value::Object(_) | Value::Array(_)) => serde_json::to_string(other).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pointer_extract_rules() {
        let doc = json!({
            "status": "open", "n": 42, "f": 1.5, "ok": true, "none": null,
            "obj": {"a": [1, "x"]}, "list": [1, 2], "a/b": "slash", "m~n": "tilde",
            "items": [{"id": "z"}]
        });
        assert_eq!(extract(&doc, "/status").as_deref(), Some("open"));
        assert_eq!(extract(&doc, "/n").as_deref(), Some("42"));
        assert_eq!(extract(&doc, "/f").as_deref(), Some("1.5"));
        assert_eq!(extract(&doc, "/ok").as_deref(), Some("true"));
        assert_eq!(extract(&doc, "/none"), None);
        assert_eq!(extract(&doc, "/missing"), None);
        assert_eq!(extract(&doc, "/obj").as_deref(), Some("{\"a\":[1,\"x\"]}"));
        assert_eq!(extract(&doc, "/list").as_deref(), Some("[1,2]"));
        assert_eq!(extract(&doc, "/a~1b").as_deref(), Some("slash"));
        assert_eq!(extract(&doc, "/m~0n").as_deref(), Some("tilde"));
        assert_eq!(extract(&doc, "/items/0/id").as_deref(), Some("z"));
        assert_eq!(extract(&doc, "/list/9"), None);
        assert_eq!(extract(&json!("root"), "").as_deref(), Some("root"));
        assert!(extract(&doc, "").unwrap().starts_with('{'));
    }
}
