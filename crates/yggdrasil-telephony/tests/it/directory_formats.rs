//! Formati della directory per i telefoni (pezzo 8, Task 4): funzioni pure
//! dagli elenchi costruiti al corpo del file, contro gli esempi del Task 1.

use std::collections::BTreeSet;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::GeneratedFile;
use yggdrasil_telephony::provisioning::directory::formats::{self, JSON, RenderCtx, XML};
use yggdrasil_telephony::provisioning::directory::store::Built;
use yggdrasil_telephony::provisioning::directory::{
    DialNumber, DirectoryEntry, DirectoryFormat, DirectoryList, DirectoryQuery, JsonList,
    NumberKind,
};

const TOKEN: &str = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
const HOSTILE: &str = "Studio \"Bianchi\" <b>&amp; 100% è€ 日本\n\u{7}fine";

fn dir_url() -> String {
    format!("https://pbx.example.it/_prov/{TOKEN}/dir/000413a1b2c3")
}

fn number(kind: NumberKind, dial: &str) -> DialNumber {
    DialNumber {
        kind,
        dial: dial.into(),
    }
}

fn entry(
    list: DirectoryList,
    name: &str,
    first: &str,
    last: &str,
    numbers: Vec<DialNumber>,
) -> DirectoryEntry {
    DirectoryEntry {
        list,
        name: name.into(),
        first_name: first.into(),
        last_name: last.into(),
        company: String::new(),
        numbers,
    }
}

/// Un interno, un contatto con un nome ostile e quattro numeri, un
/// contatto personale.
fn hostile() -> Built {
    let mut contact = entry(
        DirectoryList::Rubrica,
        HOSTILE,
        "",
        "",
        vec![
            number(NumberKind::Ufficio, "027654321"),
            number(NumberKind::Cellulare, "3331234567"),
            number(NumberKind::Casa, "0612345678"),
            number(NumberKind::Fax, "027654322"),
        ],
    );
    contact.company = HOSTILE.into();
    Built {
        entries: vec![
            entry(
                DirectoryList::Interni,
                "Mario Rossi",
                "",
                "",
                vec![number(NumberKind::Interno, "101")],
            ),
            entry(
                DirectoryList::Personali,
                "Anna Verdi",
                "Anna",
                "Verdi",
                vec![number(NumberKind::Casa, "0033123456789")],
            ),
            contact,
        ],
        truncated: false,
        personal: 1,
    }
}

/// Come l'esempio del Task 1: «Studio Bianchi» con ufficio e cellulare.
fn like_fixture(list: DirectoryList) -> Built {
    Built {
        entries: vec![entry(
            list,
            "Studio Bianchi",
            "Studio",
            "Bianchi",
            vec![
                number(NumberKind::Ufficio, "027654321"),
                number(NumberKind::Cellulare, "3331234567"),
            ],
        )],
        truncated: false,
        personal: 0,
    }
}

fn ctx(lists: &[DirectoryList], q: Option<&str>, page: u16) -> RenderCtx {
    RenderCtx {
        dir_url: dir_url(),
        lists: lists.to_vec(),
        query: DirectoryQuery {
            q: q.map(str::to_string),
            page,
            list: JsonList::Tutte,
        },
    }
}

fn all_ctx() -> RenderCtx {
    ctx(&DirectoryList::ALL, None, 0)
}

fn render(format: DirectoryFormat, built: &Built, ctx: &RenderCtx) -> String {
    let file = formats::render(format, built, ctx);
    let expected = if format == DirectoryFormat::Json {
        JSON
    } else {
        XML
    };
    assert_eq!(file.content_type, expected, "{format:?}");
    body(&file)
}

fn body(file: &GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

/// Percorsi degli elementi e degli attributi (`a/b`, `a/b@c`); errore se
/// l'XML non è ben formato.
fn structure(xml: &str) -> BTreeSet<String> {
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<String> = Vec::new();
    let mut paths = BTreeSet::new();
    let mut add = |stack: &[String], e: &quick_xml::events::BytesStart| -> String {
        let name = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
        let mut path = stack.to_vec();
        path.push(name.clone());
        let path = path.join("/");
        paths.insert(path.clone());
        for attr in e.attributes() {
            let attr = attr.unwrap();
            paths.insert(format!(
                "{path}@{}",
                String::from_utf8(attr.key.as_ref().to_vec()).unwrap()
            ));
        }
        name
    };
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) => {
                let name = add(&stack, &e);
                stack.push(name);
            }
            Event::Empty(e) => {
                add(&stack, &e);
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    paths
}

/// Elementi aperti, nell'ordine (per contare).
fn elements(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) | Event::Empty(e) => {
                out.push(String::from_utf8(e.name().as_ref().to_vec()).unwrap());
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// Testo di tutti gli elementi `name`, decodificato.
fn texts(xml: &str, name: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut buf = String::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(_) => buf.clear(),
            Event::Empty(e) if e.name().as_ref() == name.as_bytes() => out.push(String::new()),
            Event::Text(t) => buf.push_str(&t.decode().unwrap()),
            Event::GeneralRef(r) => {
                let entity = r.decode().unwrap();
                if let Some(ch) = r.resolve_char_ref().unwrap() {
                    buf.push(ch);
                } else {
                    buf.push_str(quick_xml::escape::resolve_predefined_entity(&entity).unwrap());
                }
            }
            Event::End(e) => {
                if e.name().as_ref() == name.as_bytes() {
                    out.push(buf.clone());
                }
                buf.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/directory")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// Ogni formato XML del caso ostile.
fn xml_cases() -> Vec<(&'static str, DirectoryFormat, Built, RenderCtx)> {
    use DirectoryList::{Interni, Personali, Rubrica};
    let only = |list: DirectoryList| Built {
        entries: hostile()
            .entries
            .into_iter()
            .filter(|e| e.list == list)
            .collect(),
        ..hostile()
    };
    vec![
        (
            "yealink_rubrica",
            DirectoryFormat::YealinkList(Rubrica),
            only(Rubrica),
            all_ctx(),
        ),
        (
            "yealink_interni",
            DirectoryFormat::YealinkList(Interni),
            only(Interni),
            all_ctx(),
        ),
        (
            "snom_tbook",
            DirectoryFormat::SnomTbook,
            hostile(),
            all_ctx(),
        ),
        (
            "snom_menu",
            DirectoryFormat::SnomMenu,
            Built::default(),
            all_ctx(),
        ),
        (
            "snom_dir_rubrica",
            DirectoryFormat::SnomDir(Rubrica),
            only(Rubrica),
            ctx(&DirectoryList::ALL, Some("bianchi & c"), 0),
        ),
        (
            "snom_dir_personali",
            DirectoryFormat::SnomDir(Personali),
            only(Personali),
            all_ctx(),
        ),
        (
            "snom_search_rubrica",
            DirectoryFormat::SnomSearch(Rubrica),
            Built::default(),
            all_ctx(),
        ),
        (
            "grandstream",
            DirectoryFormat::Grandstream,
            hostile(),
            all_ctx(),
        ),
        ("fanvil", DirectoryFormat::Fanvil, hostile(), all_ctx()),
        ("poly", DirectoryFormat::Poly, hostile(), all_ctx()),
    ]
}

#[test]
fn hostile_snapshots_per_format() {
    for (name, format, built, ctx) in xml_cases() {
        let xml = render(format, &built, &ctx);
        // Ben formato, nessun carattere di controllo oltre l'a capo.
        structure(&xml);
        assert!(
            xml.chars().all(|c| c == '\n' || !c.is_control()),
            "{name}: {xml}"
        );
        assert!(!xml.contains("<b>"), "{name}: {xml}");
        insta::assert_snapshot!(name, xml);
    }
    let json = render(DirectoryFormat::Json, &hostile(), &all_ctx());
    insta::assert_snapshot!("json", json);
}

#[test]
fn formats_match_task1_fixtures() {
    use DirectoryList::Rubrica;
    let snom_rows = Built {
        entries: (0..21)
            .map(|i| {
                entry(
                    Rubrica,
                    &format!("Studio {i}"),
                    "",
                    "",
                    vec![number(NumberKind::Ufficio, "027654321")],
                )
            })
            .collect(),
        ..Built::default()
    };
    let cases = [
        (
            "yealink.xml",
            DirectoryFormat::YealinkList(Rubrica),
            like_fixture(Rubrica),
        ),
        (
            "snom-tbook.xml",
            DirectoryFormat::SnomTbook,
            like_fixture(Rubrica),
        ),
        ("snom-menu.xml", DirectoryFormat::SnomMenu, Built::default()),
        (
            "snom-directory.xml",
            DirectoryFormat::SnomDir(Rubrica),
            snom_rows,
        ),
        (
            "snom-input.xml",
            DirectoryFormat::SnomSearch(Rubrica),
            Built::default(),
        ),
        (
            "grandstream.xml",
            DirectoryFormat::Grandstream,
            like_fixture(Rubrica),
        ),
        ("fanvil.xml", DirectoryFormat::Fanvil, like_fixture(Rubrica)),
        ("poly.xml", DirectoryFormat::Poly, like_fixture(Rubrica)),
    ];
    for (file, format, built) in cases {
        let ours = structure(&render(format, &built, &all_ctx()));
        let theirs = structure(&fixture(file));
        assert_eq!(ours, theirs, "{file}");
    }

    // JSON: stessi campi dell'esempio (senza `_comment`).
    let example: serde_json::Value = serde_json::from_str(&fixture("json.json")).unwrap();
    let ours: serde_json::Value =
        serde_json::from_str(&render(DirectoryFormat::Json, &hostile(), &all_ctx())).unwrap();
    let keys = |v: &serde_json::Value| -> BTreeSet<String> {
        v.as_object()
            .unwrap()
            .keys()
            .filter(|k| *k != "_comment")
            .cloned()
            .collect()
    };
    assert_eq!(keys(&ours), keys(&example));
    assert_eq!(keys(&ours["entries"][0]), keys(&example["entries"][0]));
    assert_eq!(
        keys(&ours["entries"][0]["numbers"][0]),
        keys(&example["entries"][0]["numbers"][0])
    );
}

#[test]
fn hostile_names_cannot_add_elements() {
    let injection = "</Name><Name>x</Name></DirectoryEntry><DirectoryEntry><item><ln>]]><![CDATA[";
    let with_name = |name: &str| {
        let mut built = hostile();
        for e in &mut built.entries {
            e.name = name.into();
            e.first_name = name.into();
            e.last_name = name.into();
            e.company = name.into();
        }
        built
    };
    for (label, format, _, ctx) in xml_cases() {
        let plain = elements(&render(format, &with_name("Mario"), &ctx));
        let attacked = render(format, &with_name(injection), &ctx);
        assert_eq!(elements(&attacked), plain, "{label}");
    }
    // Il nome torna intero, come testo.
    let xml = render(
        DirectoryFormat::YealinkList(DirectoryList::Rubrica),
        &with_name(injection),
        &all_ctx(),
    );
    assert_eq!(texts(&xml, "Name")[0], injection);
    // JSON: il nome è una stringa.
    let json: serde_json::Value = serde_json::from_str(&render(
        DirectoryFormat::Json,
        &with_name(injection),
        &all_ctx(),
    ))
    .unwrap();
    assert_eq!(json["entries"][0]["name"], injection);
}

#[test]
fn snom_pages_and_next_key() {
    use DirectoryList::Rubrica;
    let rows = |n: usize| Built {
        entries: (0..n)
            .map(|i| {
                entry(
                    Rubrica,
                    &format!("Contatto {i:02}"),
                    "",
                    "",
                    vec![number(NumberKind::Ufficio, &format!("0200000{i:02}"))],
                )
            })
            .collect(),
        ..Built::default()
    };
    let format = DirectoryFormat::SnomDir(Rubrica);
    let page = |built: &Built, q: Option<&str>, page: u16| {
        render(format, built, &ctx(&DirectoryList::ALL, q, page))
    };
    let first = page(&rows(45), None, 0);
    assert_eq!(texts(&first, "Telephone").len(), 20);
    assert_eq!(texts(&first, "Name")[0], "Contatto 00 (Ufficio)");
    assert_eq!(texts(&first, "Label"), ["Avanti"]);
    assert_eq!(
        texts(&first, "URL"),
        [format!("{}/snom-dir-rubrica.xml?page=1", dir_url())]
    );
    let second = page(&rows(45), None, 1);
    assert_eq!(texts(&second, "Name")[0], "Contatto 20 (Ufficio)");
    assert_eq!(
        texts(&second, "URL"),
        [format!("{}/snom-dir-rubrica.xml?page=2", dir_url())]
    );
    let last = page(&rows(45), None, 2);
    assert_eq!(texts(&last, "Telephone").len(), 5);
    assert!(texts(&last, "Label").is_empty());
    // Esattamente 20: nessun «Avanti».
    assert!(texts(&page(&rows(20), None, 0), "Label").is_empty());
    // Oltre la fine: vuota, ben formata.
    let beyond = page(&rows(45), None, 9);
    assert!(texts(&beyond, "Telephone").is_empty());
    // `q` ripetuto e codificato.
    let searched = page(&rows(45), Some("rossi & c/ò"), 0);
    assert_eq!(
        texts(&searched, "URL"),
        [format!(
            "{}/snom-dir-rubrica.xml?q=rossi%20%26%20c%2F%C3%B2&page=1",
            dir_url()
        )]
    );
    // Una voce per numero: i numeri di un contatto riempiono le righe.
    let many = Built {
        entries: vec![entry(
            Rubrica,
            "Studio",
            "",
            "",
            (0..25)
                .map(|i| number(NumberKind::Altro, &format!("06{i:06}")))
                .collect(),
        )],
        ..Built::default()
    };
    assert_eq!(texts(&page(&many, None, 0), "Telephone").len(), 20);
    assert_eq!(texts(&page(&many, None, 1), "Telephone").len(), 5);
}

#[test]
fn snom_menu_lists_only_present_lists() {
    use DirectoryList::{Interni, Personali, Rubrica};
    let names = |lists: &[DirectoryList]| -> Vec<String> {
        let xml = render(
            DirectoryFormat::SnomMenu,
            &Built::default(),
            &ctx(lists, None, 0),
        );
        let mut reader = Reader::from_str(&xml);
        let mut out = Vec::new();
        loop {
            match reader.read_event().unwrap() {
                Event::Start(e) if e.name().as_ref() == b"MenuItem" => {
                    let name = e
                        .attributes()
                        .map(|a| a.unwrap())
                        .find(|a| a.key.as_ref() == b"name")
                        .unwrap();
                    out.push(String::from_utf8(name.value.to_vec()).unwrap());
                }
                Event::Eof => break,
                _ => {}
            }
        }
        out
    };
    assert_eq!(
        names(&[Interni, Rubrica, Personali]),
        [
            "Interni",
            "Rubrica",
            "I miei contatti",
            "Cerca nella rubrica"
        ]
    );
    assert_eq!(
        names(&[Interni, Rubrica]),
        ["Interni", "Rubrica", "Cerca nella rubrica"]
    );
    assert_eq!(names(&[Interni]), ["Interni"]);
    assert_eq!(names(&[Personali, Interni]), ["Interni", "I miei contatti"]);
    let xml = render(DirectoryFormat::SnomMenu, &Built::default(), &all_ctx());
    assert_eq!(
        texts(&xml, "URL"),
        [
            format!("{}/snom-dir-interni.xml", dir_url()),
            format!("{}/snom-dir-rubrica.xml", dir_url()),
            format!("{}/snom-dir-personali.xml", dir_url()),
            format!("{}/snom-search-rubrica.xml", dir_url()),
        ]
    );
    // La maschera di ricerca rimanda all'elenco con il segnaposto.
    let input = render(
        DirectoryFormat::SnomSearch(Interni),
        &Built::default(),
        &all_ctx(),
    );
    assert_eq!(
        texts(&input, "Url"),
        [format!("{}/snom-dir-interni.xml?q=__X__", dir_url())]
    );
    assert_eq!(texts(&input, "InputToken"), ["__X__"]);
}

#[test]
fn json_schema_fields_and_no_email() {
    let json: serde_json::Value =
        serde_json::from_str(&render(DirectoryFormat::Json, &hostile(), &all_ctx())).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["list"], "tutte");
    assert_eq!(json["page"], 0);
    assert_eq!(json["page_size"], 200);
    assert_eq!(json["total"], 3);
    assert_eq!(json["truncated"], false);
    let entries = json["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["list"], "interni");
    assert_eq!(entries[0]["numbers"][0]["type"], "interno");
    assert_eq!(entries[0]["numbers"][0]["dial"], "101");
    assert_eq!(entries[2]["name"], HOSTILE);
    assert_eq!(entries[2]["numbers"].as_array().unwrap().len(), 4);
    let text = json.to_string();
    for field in ["email", "notes", "\"id\"", "_id", "owner", "user_id"] {
        assert!(!text.contains(field), "{field}");
    }

    // Pagine di 200; `list` e `truncated` dalla richiesta e dal taglio.
    let many = Built {
        entries: (0..250)
            .map(|i| {
                entry(
                    DirectoryList::Rubrica,
                    &format!("C{i}"),
                    "",
                    "",
                    vec![number(NumberKind::Ufficio, "021")],
                )
            })
            .collect(),
        truncated: true,
        personal: 0,
    };
    let mut second = ctx(&DirectoryList::ALL, None, 1);
    second.query.list = JsonList::Rubrica;
    let json: serde_json::Value =
        serde_json::from_str(&render(DirectoryFormat::Json, &many, &second)).unwrap();
    assert_eq!(json["list"], "rubrica");
    assert_eq!(json["page"], 1);
    assert_eq!(json["total"], 250);
    assert_eq!(json["truncated"], true);
    assert_eq!(json["entries"].as_array().unwrap().len(), 50);
    assert_eq!(json["entries"][0]["name"], "C200");
    second.query.page = 5;
    let json: serde_json::Value =
        serde_json::from_str(&render(DirectoryFormat::Json, &many, &second)).unwrap();
    assert!(json["entries"].as_array().unwrap().is_empty());
}

#[test]
fn one_item_per_number_where_required() {
    let built = hostile();
    // tbook: un item per numero (1 + 1 + 4), con il tipo nel nome se il
    // contatto ha più numeri.
    let tbook = render(DirectoryFormat::SnomTbook, &built, &all_ctx());
    assert_eq!(texts(&tbook, "number").len(), 6);
    let last_names = texts(&tbook, "last_name");
    assert_eq!(last_names[0], "Mario Rossi");
    assert!(last_names[2].ends_with("(Ufficio)"), "{last_names:?}");
    assert!(last_names[3].ends_with("(Cellulare)"), "{last_names:?}");
    assert_eq!(
        texts(&tbook, "number_type"),
        ["business", "home", "business", "mobile", "home", "fax"]
    );
    // Ordine del formato unito: interni, personali, rubrica.
    assert_eq!(texts(&tbook, "number")[1], "0033123456789");
    // Poly: un item per numero, mai lo stesso `ct` due volte.
    let mut dup = hostile();
    dup.entries[1]
        .numbers
        .push(number(NumberKind::Altro, "101"));
    let poly = render(DirectoryFormat::Poly, &dup, &all_ctx());
    assert_eq!(
        texts(&poly, "ct"),
        [
            "101",
            "0033123456789",
            "027654321",
            "3331234567",
            "0612345678",
            "027654322"
        ]
    );
    // Interni: `fn` = nome, `ln` vuoto.
    assert_eq!(texts(&poly, "fn")[0], "Mario Rossi");
    // Minibrowser: una riga per numero.
    let snom = render(
        DirectoryFormat::SnomDir(DirectoryList::Rubrica),
        &built,
        &all_ctx(),
    );
    assert_eq!(texts(&snom, "Telephone").len(), 6);
    // Yealink e Grandstream: un contatto con più numeri.
    let yealink = render(
        DirectoryFormat::YealinkList(DirectoryList::Rubrica),
        &built,
        &all_ctx(),
    );
    assert_eq!(texts(&yealink, "Name").len(), 3);
    assert_eq!(texts(&yealink, "Telephone").len(), 6);
    let grandstream = render(DirectoryFormat::Grandstream, &built, &all_ctx());
    assert_eq!(
        elements(&grandstream)
            .iter()
            .filter(|e| *e == "Contact")
            .count(),
        3
    );
    assert_eq!(texts(&grandstream, "phonenumber").len(), 6);
    assert!(texts(&grandstream, "accountindex").iter().all(|a| a == "0"));
    // Fanvil: un contatto con quattro numeri usa Telephone, Mobile e Other,
    // il quarto in una seconda voce con lo stesso nome.
    let fanvil = render(DirectoryFormat::Fanvil, &built, &all_ctx());
    let names = texts(&fanvil, "Name");
    assert_eq!(names.len(), 4);
    assert_eq!(names[2], names[3]);
    assert_eq!(
        texts(&fanvil, "Telephone").len()
            + texts(&fanvil, "Mobile").len()
            + texts(&fanvil, "Other").len(),
        6
    );
}
