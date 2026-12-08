//! CSV della rubrica (Fase 3, pezzo 6, Task 3): esportazione, lettura e
//! piano dell'importazione.

use mongodb::bson::{DateTime, oid::ObjectId};
use std::collections::{HashMap, HashSet};
use yggdrasil_telephony::contacts::{
    Contact, ContactFields, ContactNumber, ImportMode, MAX_CONTACTS, MAX_IMPORT_BYTES,
    MAX_IMPORT_ROWS, MAX_REPORTED_ERRORS, NumberType, StoredNumber, export_header, export_row,
    parse_import, plan_import,
};

fn stored(kind: NumberType, number: &str) -> StoredNumber {
    StoredNumber {
        r#type: kind,
        number: number.into(),
        key: String::new(),
        digits: String::new(),
    }
}

fn contact(first: &str, notes: &str, numbers: Vec<StoredNumber>) -> Contact {
    Contact {
        id: ObjectId::new(),
        first_name: first.into(),
        last_name: "Rossi".into(),
        company: "ACME".into(),
        email: "m@acme.it".into(),
        notes: notes.into(),
        numbers,
        sort_key: String::new(),
        search: String::new(),
        created_at: DateTime::now(),
        updated_at: DateTime::now(),
        updated_by: "u".into(),
    }
}

/// Campi salvati qualsiasi per gli id dati (con un nome, quindi validi).
fn known(ids: &HashSet<ObjectId>) -> HashMap<ObjectId, ContactFields> {
    ids.iter()
        .map(|id| {
            let fields = ContactFields {
                first_name: "Salvato".into(),
                ..ContactFields::default()
            };
            (*id, fields)
        })
        .collect()
}

fn number(kind: NumberType, value: &str) -> ContactNumber {
    ContactNumber {
        r#type: kind,
        number: value.into(),
    }
}

/// Contatto salvato con tutti i campi e tre tipi di numero.
fn full_stored() -> ContactFields {
    ContactFields {
        first_name: "Mario".into(),
        last_name: "Rossi".into(),
        company: "ACME".into(),
        email: "m@acme.it".into(),
        notes: "cliente storico".into(),
        numbers: vec![
            number(NumberType::Ufficio, "02 1234567"),
            number(NumberType::Cellulare, "333 1112222"),
            number(NumberType::Casa, "06 7654321"),
        ],
    }
}

fn parse(text: &str) -> yggdrasil_telephony::contacts::ParsedFile {
    parse_import(text.as_bytes()).unwrap()
}

fn rejected(text: &str) -> String {
    parse_import(text.as_bytes()).unwrap_err().message
}

#[test]
fn export_header_and_row() {
    assert_eq!(
        export_header(),
        "\u{feff}ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note\r\n"
    );
    let c = contact(
        "Mario",
        "riga 1\nriga 2",
        vec![
            stored(NumberType::Ufficio, "02 1234567"),
            stored(NumberType::Cellulare, "333 1112222"),
            stored(NumberType::Ufficio, "02 7654321"),
        ],
    );
    let row = export_row(&c);
    assert_eq!(
        row,
        format!(
            "{};Mario;Rossi;ACME;m@acme.it;02 1234567, 02 7654321;333 1112222;;;;\"riga 1\nriga 2\"\r\n",
            c.id.to_hex()
        )
    );
}

#[test]
fn export_neutralizes_formulas() {
    let c = contact(
        "=SUM(A1)",
        "",
        vec![stored(NumberType::Ufficio, "+39 02 1234567")],
    );
    let row = export_row(&c);
    assert!(row.contains(";'=SUM(A1);"), "{row}");
    assert!(row.contains(";'+39 02 1234567;"), "{row}");
}

#[test]
fn import_utf8_bom_semicolon() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice("Nome;Cognome;Cellulare\r\nNicolò;D'Amico;333 1\r\n".as_bytes());
    let file = parse_import(&bytes).unwrap();
    assert!(file.warnings.is_empty());
    assert_eq!(file.rows.len(), 1);
    assert_eq!(file.rows[0].line, 2);
    assert_eq!(file.rows[0].fields.first_name, "Nicolò");
    assert_eq!(file.rows[0].fields.numbers[0].r#type, NumberType::Cellulare);
}

#[test]
fn import_windows_1252_comma_warns() {
    // "è" in Windows-1252 è 0xE8, non UTF-8 valido.
    let mut bytes = b"Nome,Cognome\r\nNicol".to_vec();
    bytes.push(0xF2);
    bytes.extend_from_slice(b",Bianchi\r\n");
    let file = parse_import(&bytes).unwrap();
    assert_eq!(file.warnings.len(), 1);
    assert_eq!(file.rows[0].fields.first_name, "Nicolò");
    assert_eq!(file.rows[0].fields.last_name, "Bianchi");
}

#[test]
fn import_tab_separator() {
    let file = parse("Nome\tCognome\tNote\nMario\tRossi\t\"a\nb\"\n");
    assert_eq!(file.rows[0].fields.last_name, "Rossi");
    assert_eq!(file.rows[0].fields.notes, "a\nb");
}

#[test]
fn header_synonyms_and_unknown_column_warning() {
    let file = parse(
        "First name;LAST NAME;Società;E-mail;Telefono;Mobile;Home;Fax;Other;Notes;Colore\n\
         Mario;Rossi;ACME;m@a.it;1111;2222;3333;4444;5555;n;blu\n",
    );
    assert_eq!(file.warnings.len(), 1);
    assert!(file.warnings[0].contains("Colore"));
    let f = &file.rows[0].fields;
    assert_eq!(f.company, "ACME");
    assert_eq!(f.email, "m@a.it");
    assert_eq!(f.notes, "n");
    let kinds: Vec<_> = f.numbers.iter().map(|n| n.r#type).collect();
    assert_eq!(
        kinds,
        vec![
            NumberType::Ufficio,
            NumberType::Cellulare,
            NumberType::Casa,
            NumberType::Fax,
            NumberType::Altro
        ]
    );
}

#[test]
fn duplicate_column_is_error() {
    assert!(rejected("Nome;Cognome;First name\nA;B;C\n").contains("Nome"));
    assert!(rejected("Colore;Forma\nA;B\n").contains("intestazione"));
}

#[test]
fn apostrophe_before_formula_is_stripped() {
    let file = parse("Nome;Ufficio;Note\n'=x;'+39 02 1234567, 02 7654321;'ciao\n");
    let f = &file.rows[0].fields;
    assert_eq!(f.first_name, "=x");
    assert_eq!(f.numbers[0].number, "+39 02 1234567");
    assert_eq!(f.numbers[1].number, "02 7654321");
    assert_eq!(f.notes, "'ciao");
}

#[test]
fn row_errors_carry_row_and_column_never_value() {
    let file = parse(
        "Nome;Email;Ufficio;ID\n\
         Mario;SEGRETO;1111;\n\
         ;;;\n\
         Anna;a@b.it;12abcSEGRETO;\n\
         Luca;l@b.it;1111;nonunid\n\
         Zoe;z@b.it;1111;;extra\n",
    );
    let plan = plan_import(
        &HashSet::new(),
        &HashMap::new(),
        0,
        file,
        ImportMode::Aggiungi,
    );
    let rows: Vec<_> = plan
        .errors
        .iter()
        .map(|e| (e.row, e.column.as_str()))
        .collect();
    // Riga 2 email, riga 4 numero, riga 5 ID, riga 6 colonne in più.
    assert_eq!(rows, vec![(2, "Email"), (4, "Ufficio"), (5, "ID"), (6, "")]);
    for error in &plan.errors {
        assert!(!error.message.contains("SEGRETO"), "{error:?}");
    }
    assert!(plan.create.is_empty() || plan.errors.len() == 4);
}

#[test]
fn errors_capped_at_100() {
    let mut text = String::from("Nome;Email\n");
    for _ in 0..150 {
        text.push_str("Mario;sbagliata\n");
    }
    let plan = plan_import(
        &HashSet::new(),
        &HashMap::new(),
        0,
        parse(&text),
        ImportMode::Aggiungi,
    );
    assert_eq!(plan.errors.len(), MAX_REPORTED_ERRORS);
    assert_eq!(plan.errors[0].row, 2);
    assert_eq!(plan.more, 50);
}

#[test]
fn only_header_is_rejected() {
    assert_eq!(
        rejected("Nome;Cognome\r\n"),
        "Il file non contiene contatti"
    );
    assert_eq!(
        rejected("Nome;Cognome\n;\n\n"),
        "Il file non contiene contatti"
    );
    assert_eq!(rejected(""), "Il file non contiene contatti");
}

#[test]
fn too_many_rows() {
    let mut text = String::from("Nome\n");
    for n in 0..=MAX_IMPORT_ROWS {
        text.push_str(&format!("a{n}\n"));
    }
    assert!(rejected(&text).contains("20000"));
    let mut ok = String::from("Nome\n");
    for n in 0..MAX_IMPORT_ROWS {
        ok.push_str(&format!("a{n}\n"));
    }
    assert_eq!(parse(&ok).rows.len(), MAX_IMPORT_ROWS);
    let big = vec![b'a'; MAX_IMPORT_BYTES + 1];
    assert!(parse_import(&big).unwrap_err().message.contains("MiB"));
}

#[test]
fn plan_aggiungi_and_sostituisci() {
    let a = ObjectId::new();
    let b = ObjectId::new();
    let c = ObjectId::new();
    let existing: HashSet<_> = [a, b, c].into_iter().collect();
    let text = format!(
        "ID;Nome\n{a};Aggiornato\n;Nuovo\n{};Sconosciuto\n{a};Ripetuto\n",
        ObjectId::new()
    );
    let plan = plan_import(
        &existing,
        &known(&existing),
        3,
        parse(&text),
        ImportMode::Aggiungi,
    );
    assert_eq!(plan.update.len(), 1);
    assert_eq!(plan.update[0].0, a);
    assert_eq!(plan.create.len(), 1);
    assert!(plan.delete.is_empty());
    let errors: Vec<_> = plan
        .errors
        .iter()
        .map(|e| (e.row, e.column.clone()))
        .collect();
    assert_eq!(errors, vec![(4, "ID".to_string()), (5, "ID".to_string())]);

    // Senza errori, «sostituisci» toglie i mancanti.
    let text = format!("ID;Nome\n{a};Aggiornato\n;Nuovo\n");
    let plan = plan_import(
        &existing,
        &known(&existing),
        3,
        parse(&text),
        ImportMode::Sostituisci,
    );
    assert!(plan.errors.is_empty());
    assert_eq!((plan.create.len(), plan.update.len()), (1, 1));
    let mut gone = plan.delete.clone();
    gone.sort();
    let mut expected = vec![b, c];
    expected.sort();
    assert_eq!(gone, expected);
    // Con «aggiungi» no.
    let plan = plan_import(
        &existing,
        &known(&existing),
        3,
        parse(&text),
        ImportMode::Aggiungi,
    );
    assert!(plan.delete.is_empty());

    // Limite del tenant.
    let plan = plan_import(
        &HashSet::new(),
        &HashMap::new(),
        MAX_CONTACTS,
        parse("Nome\nA\n"),
        ImportMode::Aggiungi,
    );
    assert_eq!(plan.errors.len(), 1);
    assert!(plan.errors[0].message.contains("Rubrica piena"));
    // «sostituisci» libera posto prima di contare.
    let plan = plan_import(
        &existing,
        &known(&existing),
        MAX_CONTACTS,
        parse("Nome\nA\n"),
        ImportMode::Sostituisci,
    );
    assert!(plan.errors.is_empty());
    assert_eq!(plan.delete.len(), 3);
}

#[test]
fn export_then_import_is_a_no_op() {
    let contacts = vec![
        contact(
            "Mario",
            "riga 1\nriga 2",
            vec![
                stored(NumberType::Ufficio, "+39 02 1234567"),
                stored(NumberType::Ufficio, "02 7654321"),
                stored(NumberType::Cellulare, "333 1112222"),
            ],
        ),
        contact("=Anna", "'x", vec![]),
    ];
    let mut text = export_header();
    for c in &contacts {
        text.push_str(&export_row(c));
    }
    let file = parse(&text);
    assert!(file.warnings.is_empty());
    let existing: HashSet<_> = contacts.iter().map(|c| c.id).collect();
    let plan = plan_import(
        &existing,
        &known(&existing),
        2,
        file,
        ImportMode::Sostituisci,
    );
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    assert!(plan.create.is_empty() && plan.delete.is_empty());
    assert_eq!(plan.update.len(), 2);
    for (id, fields) in &plan.update {
        let original = contacts.iter().find(|c| &c.id == id).unwrap();
        let expected: ContactFields = ContactFields {
            numbers: original
                .numbers
                .iter()
                .map(|n| ContactNumber {
                    r#type: n.r#type,
                    number: n.number.clone(),
                })
                .collect(),
            ..original.fields()
        };
        assert_eq!(fields, &expected);
    }
}

#[test]
fn import_crlf_line_numbers() {
    let file = parse("Nome;Note\r\nA;\"x\r\ny\"\r\n\r\nB;z\r\nC;w\r\n");
    let lines: Vec<_> = file.rows.iter().map(|r| r.line).collect();
    assert_eq!(lines, vec![2, 5, 6]);
}

/// Colonne assenti dal file: per una riga con ID restano i valori salvati
/// (email, note, azienda, numeri degli altri tipi); l'anteprima lo dice.
#[test]
fn partial_header_keeps_the_stored_fields() {
    let id = ObjectId::new();
    let existing: HashSet<_> = [id].into_iter().collect();
    let stored: HashMap<_, _> = [(id, full_stored())].into_iter().collect();
    let text = format!("ID;Nome;Cellulare\n{id};Marco;333 9998888\n");
    let plan = plan_import(&existing, &stored, 1, parse(&text), ImportMode::Aggiungi);
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    assert_eq!(plan.update.len(), 1);
    let fields = &plan.update[0].1;
    assert_eq!(fields.first_name, "Marco");
    assert_eq!(fields.last_name, "Rossi");
    assert_eq!(fields.company, "ACME");
    assert_eq!(fields.email, "m@acme.it");
    assert_eq!(fields.notes, "cliente storico");
    assert_eq!(
        fields.numbers,
        vec![
            number(NumberType::Ufficio, "02 1234567"),
            number(NumberType::Casa, "06 7654321"),
            number(NumberType::Cellulare, "333 9998888"),
        ]
    );
    assert!(
        plan.warnings.iter().any(|w| w.contains("Colonne assenti")
            && w.contains("Email")
            && w.contains("Note")
            && w.contains("Azienda")
            && !w.contains("Cellulare")),
        "{:?}",
        plan.warnings
    );

    // Solo ID e un numero: il nome salvato basta, nessun errore.
    let text = format!("ID;Casa\n{id};06 1111111\n");
    let plan = plan_import(&existing, &stored, 1, parse(&text), ImportMode::Aggiungi);
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    let fields = &plan.update[0].1;
    assert_eq!(fields.first_name, "Mario");
    assert_eq!(fields.email, "m@acme.it");
    assert_eq!(fields.numbers.len(), 3);
    assert_eq!(fields.numbers[2], number(NumberType::Casa, "06 1111111"));

    // Le righe senza ID nascono solo con i campi del file.
    let plan = plan_import(
        &existing,
        &stored,
        1,
        parse("Nome;Cellulare\nNuovo;333 1\n"),
        ImportMode::Aggiungi,
    );
    assert_eq!(plan.create.len(), 1);
    assert_eq!(plan.create[0].email, "");
    // Senza aggiornamenti nessun avviso sulle colonne.
    assert!(
        !plan.warnings.iter().any(|w| w.contains("Colonne assenti")),
        "{:?}",
        plan.warnings
    );
}

/// Colonna presente ma vuota: il campo si svuota (anche i numeri del tipo).
#[test]
fn present_but_empty_column_clears_the_field() {
    let id = ObjectId::new();
    let existing: HashSet<_> = [id].into_iter().collect();
    let stored: HashMap<_, _> = [(id, full_stored())].into_iter().collect();
    let text = format!("ID;Nome;Azienda;Email;Note;Casa\n{id};Mario;;;;\n");
    let plan = plan_import(&existing, &stored, 1, parse(&text), ImportMode::Aggiungi);
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    let fields = &plan.update[0].1;
    assert_eq!(fields.first_name, "Mario");
    assert_eq!(fields.last_name, "Rossi");
    assert_eq!(fields.company, "");
    assert_eq!(fields.email, "");
    assert_eq!(fields.notes, "");
    assert_eq!(
        fields.numbers,
        vec![
            number(NumberType::Ufficio, "02 1234567"),
            number(NumberType::Cellulare, "333 1112222"),
        ]
    );

    // Il file esportato intero ha tutte le colonne: nessun avviso.
    let mut text = export_header();
    text.push_str(&format!("{id};Mario;;;;;;;;;\r\n"));
    let plan = plan_import(&existing, &stored, 1, parse(&text), ImportMode::Aggiungi);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let fields = &plan.update[0].1;
    assert_eq!((fields.last_name.as_str(), fields.email.as_str()), ("", ""));
    assert!(fields.numbers.is_empty());
}
