//! Funzioni pure della rubrica (Fase 3, pezzo 6, Task 3).

use mongodb::bson::{DateTime, oid::ObjectId};
use yggdrasil_telephony::contacts::{
    ContactFields, ContactMatch, ContactNumber, NumberType, caller_label, dialplan_safe_name, fold,
    lookup_keys, number_key, regex_escape, validate_contact,
};

fn person() -> ContactFields {
    ContactFields {
        first_name: "Mario".into(),
        last_name: "Rossi".into(),
        ..Default::default()
    }
}

fn num(number: &str) -> ContactNumber {
    ContactNumber {
        r#type: NumberType::Ufficio,
        number: number.into(),
    }
}

fn message(fields: &ContactFields) -> String {
    validate_contact(fields).unwrap_err().message
}

#[test]
fn validate_contact_rules() {
    assert!(validate_contact(&person()).is_ok());
    // Basta l'azienda, non basta niente.
    let company = ContactFields {
        company: "ACME".into(),
        ..Default::default()
    };
    assert!(validate_contact(&company).is_ok());
    let empty = ContactFields {
        first_name: "  ".into(),
        ..Default::default()
    };
    assert_eq!(message(&empty), "Serve un nome, un cognome o un'azienda");
    // Lunghezze in caratteri, non in byte.
    let ok = ContactFields {
        first_name: "è".repeat(100),
        ..Default::default()
    };
    assert!(validate_contact(&ok).is_ok());
    let long = ContactFields {
        first_name: "è".repeat(101),
        ..Default::default()
    };
    assert_eq!(validate_contact(&long).unwrap_err().field, "first_name");
    let long_company = ContactFields {
        company: "a".repeat(151),
        ..Default::default()
    };
    assert_eq!(
        validate_contact(&long_company).unwrap_err().field,
        "company"
    );
    let long_notes = ContactFields {
        notes: "a".repeat(2001),
        ..person()
    };
    assert_eq!(validate_contact(&long_notes).unwrap_err().field, "notes");
    // Controlli: a capo solo nelle note.
    let control = ContactFields {
        last_name: "Ros\nsi".into(),
        ..person()
    };
    assert_eq!(validate_contact(&control).unwrap_err().field, "last_name");
    let notes = ContactFields {
        notes: "riga 1\r\nriga 2".into(),
        ..person()
    };
    assert!(validate_contact(&notes).is_ok());
    let bell = ContactFields {
        notes: "a\u{7}b".into(),
        ..person()
    };
    assert_eq!(validate_contact(&bell).unwrap_err().field, "notes");
    // Numeri.
    let with = |numbers: Vec<ContactNumber>| ContactFields {
        numbers,
        ..person()
    };
    assert!(validate_contact(&with(vec![num("+39 (02) 123-4567"), num("0039.02/99")])).is_ok());
    for bad in ["12a", "1", "+", "*123", "#12", "+39 02 +1", &"1".repeat(21)] {
        let error = validate_contact(&with(vec![num(bad)])).unwrap_err();
        assert_eq!(error.field, "numbers", "{bad}");
        assert!(
            bad.len() < 4 || !error.message.contains(bad),
            "cita il valore"
        );
    }
    let nine: Vec<_> = (0..9).map(|n| num(&format!("0212345{n}0"))).collect();
    assert_eq!(validate_contact(&with(nine)).unwrap_err().field, "numbers");
    let eight: Vec<_> = (0..8).map(|n| num(&format!("0212345{n}0"))).collect();
    assert!(validate_contact(&with(eight)).is_ok());
    let twice = with(vec![num("02 1234567"), num("02-1234567")]);
    assert_eq!(validate_contact(&twice).unwrap_err().field, "numbers");
    // Email.
    for good in ["", "m@acme.it"] {
        let fields = ContactFields {
            email: good.into(),
            ..person()
        };
        assert!(validate_contact(&fields).is_ok(), "{good}");
    }
    for bad in [
        "m",
        "m@acme",
        "@acme.it",
        "m@",
        "m@@acme.it",
        "m a@acme.it",
        "m@.it",
    ] {
        let fields = ContactFields {
            email: bad.into(),
            ..person()
        };
        assert_eq!(
            validate_contact(&fields).unwrap_err().field,
            "email",
            "{bad}"
        );
    }
}

#[test]
fn number_key_forms() {
    assert_eq!(
        number_key("02 1234567", "IT").as_deref(),
        Some("+39021234567")
    );
    assert_eq!(
        number_key("+39 02 1234567", "IT").as_deref(),
        Some("+39021234567")
    );
    assert_eq!(
        number_key("0039 02 1234567", "IT").as_deref(),
        Some("+39021234567")
    );
    assert_eq!(number_key("112", "IT").as_deref(), Some("#112"));
    assert_eq!(number_key("---", "IT"), None);
}

#[test]
fn lookup_keys_tries_plus_digits() {
    // Provider che manda 3902… senza `+`.
    let keys = lookup_keys("39021234567", "IT");
    assert_eq!(keys.last().map(String::as_str), Some("+39021234567"));
    assert!(keys.len() <= 2);
    // Con `+` o `00` una sola chiave; sotto 8 cifre una sola.
    assert_eq!(lookup_keys("+39021234567", "IT"), vec!["+39021234567"]);
    assert_eq!(lookup_keys("0039021234567", "IT"), vec!["+39021234567"]);
    assert_eq!(lookup_keys("112", "IT"), vec!["#112"]);
    assert!(lookup_keys("anonymous", "IT").is_empty());
}

#[test]
fn same_key_everywhere() {
    let forms = [
        "02 1234567",
        "+39 02 1234567",
        "0039 02 1234567",
        "+39-02/1234567",
    ];
    let keys: Vec<_> = forms.iter().map(|f| number_key(f, "IT")).collect();
    assert!(keys.iter().all(|k| k == &keys[0]), "{keys:?}");
    // Il numero del provider senza `+` ha fra le chiavi quella salvata.
    let stored = number_key("+39 02 1234567", "IT").unwrap();
    assert!(lookup_keys("39021234567", "IT").contains(&stored));
    assert!(lookup_keys("02 1234567", "IT").contains(&stored));
}

#[test]
fn fold_strips_accents_and_case() {
    assert_eq!(fold("Nicolò  D'AMICO"), "nicolo d'amico");
    assert_eq!(fold("  Ünï\tcode "), "uni code");
    assert_eq!(fold(""), "");
}

#[test]
fn regex_escape_covers_metacharacters() {
    let meta = r".^$*+?()[]{}|\-#&~ /";
    let escaped = regex_escape(meta);
    let mut chars = escaped.chars();
    let mut count = 0;
    while let Some(c) = chars.next() {
        assert_eq!(c, '\\', "{escaped}");
        assert!(meta.contains(chars.next().unwrap()));
        count += 1;
    }
    assert_eq!(count, meta.chars().count());
    assert_eq!(regex_escape("abc123"), "abc123");
    assert_eq!(regex_escape("è"), "è");
}

fn found(label: &str, company: &str, secs: i64) -> ContactMatch {
    ContactMatch {
        id: ObjectId::new(),
        label: label.into(),
        company: company.into(),
        created_at: DateTime::from_millis(secs * 1000),
    }
}

#[test]
fn caller_label_rules() {
    assert_eq!(caller_label(&[]), None);
    assert_eq!(
        caller_label(&[found("Mario Rossi", "ACME", 5)]).as_deref(),
        Some("Mario Rossi")
    );
    // Stessa azienda: il nome dell'azienda.
    let same = [
        found("Mario Rossi", "ACME", 5),
        found("Anna Verdi", " acme ", 1),
    ];
    assert_eq!(caller_label(&same).as_deref(), Some("ACME"));
    // Aziende diverse o vuote: il più vecchio.
    let different = [
        found("Mario Rossi", "ACME", 5),
        found("Anna Verdi", "Beta", 1),
    ];
    assert_eq!(caller_label(&different).as_deref(), Some("Anna Verdi"));
    let empty = [found("Mario Rossi", "", 5), found("Anna Verdi", "", 9)];
    assert_eq!(caller_label(&empty).as_deref(), Some("Mario Rossi"));
    // Stesso istante: decide l'_id.
    let a = found("A", "x", 1);
    let mut b = found("B", "y", 1);
    b.created_at = a.created_at;
    let expected = if a.id < b.id { "A" } else { "B" };
    assert_eq!(caller_label(&[b, a]).as_deref(), Some(expected));
}

#[test]
fn dialplan_safe_name_rules() {
    for hostile in ["a\"b", "a;b", "a,b", "a\nb", "a$b", "a{b}", "a\\b", "a=b"] {
        let safe = dialplan_safe_name(hostile).unwrap();
        assert!(
            !safe.contains(['"', ';', ',', '\n', '$', '{', '}', '\\', '=']),
            "{hostile} -> {safe}"
        );
    }
    let shell = dialplan_safe_name("${SHELL(id)}").unwrap();
    assert!(!shell.contains(['$', '{', '}']));
    assert_eq!(dialplan_safe_name("a \t\n  b").as_deref(), Some("a b"));
    let long = dialplan_safe_name(&"a".repeat(60)).unwrap();
    assert_eq!(long.chars().count(), 50);
    assert_eq!(dialplan_safe_name("!!! ;;; $$$"), None);
    assert_eq!(dialplan_safe_name(""), None);
    assert_eq!(
        dialplan_safe_name("Nicolò D'Amico").as_deref(),
        Some("Nicolò D'Amico")
    );
    assert_eq!(
        dialplan_safe_name("A&B (x) +39").as_deref(),
        Some("A&B (x) +39")
    );
}
