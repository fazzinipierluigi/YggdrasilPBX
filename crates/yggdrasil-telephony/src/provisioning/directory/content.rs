//! Funzioni pure della directory: numero da comporre, ricerca negli interni,
//! unione degli elenchi con il limite (spec §7.1, §7.9, §7.10).

use std::cmp::Ordering;

use phonenumber::Mode;

use super::{DialNumber, DirectoryEntry, DirectoryList, MAX_NAME, NumberKind};
use crate::contacts::fold;
use crate::extension::Extension;

/// Cifre minime di una parola di ricerca per cercare anche nei numeri (come
/// la rubrica, spec 6 §8.2).
const MIN_SEARCH_DIGITS: usize = 3;

fn only_digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Prefisso internazionale del Paese (ISO alpha-2), se noto.
fn country_code(country: &str) -> Option<u16> {
    phonenumber::metadata::DATABASE
        .by_id(&country.to_ascii_uppercase())
        .map(|meta| meta.country_code())
}

/// Numero da comporre di un numero esterno (spec §7.1): E.164 del Paese del
/// tenant → nazionale in cifre, altro E.164 → `00` e le cifre, breve → le
/// cifre; poi `outside_prefix`. `key` è la chiave del pezzo 6
/// (`number_key`); `None` se non resta nulla da comporre.
pub fn dial_form(
    number: &str,
    key: Option<&str>,
    country: &str,
    outside_prefix: &str,
) -> Option<String> {
    let dial = match key.and_then(|key| key.strip_prefix('+')) {
        Some(international) => {
            let parsed = phonenumber::parse(None, format!("+{international}")).ok();
            match parsed {
                Some(parsed) if Some(parsed.code().value()) == country_code(country) => {
                    only_digits(&parsed.format().mode(Mode::National).to_string())
                }
                _ => format!("00{}", only_digits(international)),
            }
        }
        None => only_digits(number),
    };
    if dial.is_empty() || dial == "00" {
        return None;
    }
    Some(format!("{outside_prefix}{dial}"))
}

/// Nome di una voce: senza caratteri di controllo né separatori di riga,
/// spazi ridotti, al più [`MAX_NAME`] caratteri.
pub fn clean_name(text: &str) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let collapsed = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .chars()
        .take(MAX_NAME)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Parole della ricerca, piegate; vuoto: nessun filtro.
fn words(q: Option<&str>) -> Vec<String> {
    q.map(fold)
        .unwrap_or_default()
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Ogni parola compare nel testo o, con almeno 3 cifre, nelle cifre.
fn matches(words: &[String], text: &str, digits: &str) -> bool {
    words.iter().all(|word| {
        if text.contains(word.as_str()) {
            return true;
        }
        let wanted = only_digits(word);
        wanted.len() >= MIN_SEARCH_DIGITS && digits.contains(&wanted)
    })
}

/// Ordine dei numeri degli interni: numerico, poi il testo (come le pagine
/// degli interni).
fn compare_numbers(a: &str, b: &str) -> Ordering {
    let numeric = |value: &str| !value.is_empty() && value.chars().all(|c| c.is_ascii_digit());
    match (numeric(a), numeric(b)) {
        (true, true) => {
            let (ta, tb) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
            ta.len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(tb))
                .then_with(|| a.len().cmp(&b.len()))
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

/// Voci dell'elenco «interni», per numero, con la ricerca `q` (spec §7.10);
/// il flag dice se `limit` ha tagliato qualcosa.
pub fn extension_entries(
    extensions: &[Extension],
    q: Option<&str>,
    limit: usize,
) -> (Vec<DirectoryEntry>, bool) {
    let words = words(q);
    let mut found: Vec<&Extension> = extensions
        .iter()
        .filter(|extension| {
            matches(
                &words,
                &fold(&extension.display_name),
                &only_digits(&extension.number),
            )
        })
        .collect();
    found.sort_by(|a, b| compare_numbers(&a.number, &b.number));
    let truncated = found.len() > limit;
    let entries = found
        .into_iter()
        .take(limit)
        .map(|extension| {
            let name = clean_name(&extension.display_name);
            DirectoryEntry {
                list: DirectoryList::Interni,
                name: if name.is_empty() {
                    clean_name(&extension.number)
                } else {
                    name
                },
                first_name: String::new(),
                last_name: String::new(),
                company: String::new(),
                numbers: vec![DialNumber {
                    kind: NumberKind::Interno,
                    dial: extension.number.clone(),
                }],
            }
        })
        .collect();
    (entries, truncated)
}

/// Voce di un elenco di contatti (rubrica o personali), con i numeri da
/// comporre; `None` se nessun numero è componibile.
pub fn contact_entry(
    list: DirectoryList,
    entry: &crate::contacts::DirectoryEntry,
    country: &str,
    outside_prefix: &str,
) -> Option<DirectoryEntry> {
    let numbers: Vec<DialNumber> = entry
        .numbers
        .iter()
        .filter_map(|number| {
            let key = (!number.key.is_empty()).then_some(number.key.as_str());
            dial_form(&number.number, key, country, outside_prefix).map(|dial| DialNumber {
                kind: NumberKind::from(number.r#type),
                dial,
            })
        })
        .collect();
    let first = numbers.first()?;
    let name = clean_name(&entry.label);
    Some(DirectoryEntry {
        list,
        name: if name.is_empty() {
            first.dial.clone()
        } else {
            name
        },
        first_name: clean_name(&entry.first_name),
        last_name: clean_name(&entry.last_name),
        company: clean_name(&entry.company),
        numbers,
    })
}

/// Posto di un elenco nei formati uniti: interni, personali, rubrica.
fn merge_rank(list: DirectoryList) -> u8 {
    match list {
        DirectoryList::Interni => 0,
        DirectoryList::Personali => 1,
        DirectoryList::Rubrica => 2,
    }
}

/// Unisce gli elenchi nell'ordine interni, personali, rubrica fino a
/// `limit` voci (spec §7.9); il flag dice se il limite ha tagliato.
pub fn merge(
    mut lists: Vec<(DirectoryList, Vec<DirectoryEntry>)>,
    limit: usize,
) -> (Vec<DirectoryEntry>, bool) {
    lists.sort_by_key(|(list, _)| merge_rank(*list));
    let total: usize = lists.iter().map(|(_, entries)| entries.len()).sum();
    let merged: Vec<DirectoryEntry> = lists
        .into_iter()
        .flat_map(|(_, entries)| entries)
        .take(limit)
        .collect();
    (merged, total > limit)
}

/// Come [`merge`], ma il limite conta i **numeri** (una voce `item` per
/// numero: tbook Snom e Poly, vincolo 10 del Task 1); una voce che non ci
/// sta intera resta fuori, e con lei le seguenti.
pub fn merge_items(
    mut lists: Vec<(DirectoryList, Vec<DirectoryEntry>)>,
    limit: usize,
) -> (Vec<DirectoryEntry>, bool) {
    lists.sort_by_key(|(list, _)| merge_rank(*list));
    let mut merged = Vec::new();
    let mut items = 0usize;
    for entry in lists.into_iter().flat_map(|(_, entries)| entries) {
        let count = entry.numbers.len();
        if items + count > limit {
            return (merged, true);
        }
        items += count;
        merged.push(entry);
    }
    (merged, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contacts::{NumberType, StoredNumber, number_key};
    use crate::provisioning::directory::{DialNumber, NumberKind};

    fn extension(number: &str, name: &str) -> Extension {
        mongodb::bson::from_document(mongodb::bson::doc! {
            "_id": number, "display_name": name, "sip_username": "s", "sip_password": "p",
            "created_at": mongodb::bson::DateTime::now(),
        })
        .unwrap()
    }

    fn stored(kind: NumberType, number: &str) -> StoredNumber {
        StoredNumber {
            r#type: kind,
            number: number.into(),
            key: number_key(number, "IT").unwrap_or_default(),
            digits: number.chars().filter(char::is_ascii_digit).collect(),
        }
    }

    fn contact(label: &str, numbers: Vec<StoredNumber>) -> crate::contacts::DirectoryEntry {
        crate::contacts::DirectoryEntry {
            label: label.into(),
            first_name: String::new(),
            last_name: String::new(),
            company: label.into(),
            numbers,
        }
    }

    fn entry(list: DirectoryList, name: &str) -> DirectoryEntry {
        DirectoryEntry {
            list,
            name: name.into(),
            first_name: String::new(),
            last_name: String::new(),
            company: String::new(),
            numbers: vec![DialNumber {
                kind: NumberKind::Interno,
                dial: "1".into(),
            }],
        }
    }

    #[test]
    fn dial_form_rules() {
        let key = |n: &str| number_key(n, "IT");
        let dial = |n: &str, prefix: &str| dial_form(n, key(n).as_deref(), "IT", prefix);
        // E.164 del Paese del tenant: numero nazionale in cifre.
        assert_eq!(dial("+39 02 7654321", ""), Some("027654321".into()));
        assert_eq!(dial("02 7654321", ""), Some("027654321".into()));
        assert_eq!(dial("333 1234567", ""), Some("3331234567".into()));
        // Altro Paese: 00 e le cifre.
        assert_eq!(dial("+33 1 23456789", ""), Some("0033123456789".into()));
        assert_eq!(dial("0033 1 23456789", ""), Some("0033123456789".into()));
        // Breve o non riconosciuto: le cifre.
        assert_eq!(dial("112", ""), Some("112".into()));
        assert_eq!(dial("#1234", ""), Some("1234".into()));
        assert_eq!(dial_form("12-34", None, "IT", ""), Some("1234".into()));
        // Il prefisso per l'esterno va davanti a ogni numero esterno.
        assert_eq!(dial("+39 02 7654321", "0"), Some("0027654321".into()));
        assert_eq!(dial("+33 1 23456789", "0"), Some("00033123456789".into()));
        assert_eq!(dial("112", "9"), Some("9112".into()));
        // Nessuna cifra: niente da comporre.
        assert_eq!(dial_form("abc", None, "IT", "0"), None);
        assert_eq!(dial_form("", Some(""), "IT", ""), None);
        // Mai `+` in uscita.
        for n in [
            "+39 02 7654321",
            "+1 212 555 0100",
            "+44 20 7946 0958",
            "112",
        ] {
            let out = dial(n, "").unwrap();
            assert!(out.chars().all(|c| c.is_ascii_digit()), "{n} → {out}");
        }
        // Un Paese diverso del tenant cambia la forma.
        let fr = number_key("+33 1 23456789", "FR");
        assert_eq!(
            dial_form("+33 1 23456789", fr.as_deref(), "FR", ""),
            Some("0123456789".into())
        );

        // Interni: il numero com'è, senza prefisso.
        let (entries, _) = extension_entries(&[extension("101", "Mario Rossi")], None, 10);
        assert_eq!(entries[0].numbers[0].dial, "101");
        assert_eq!(entries[0].numbers[0].kind, NumberKind::Interno);
        // Contatti: il prefisso sì.
        let got = contact_entry(
            DirectoryList::Rubrica,
            &contact(
                "Studio",
                vec![stored(NumberType::Ufficio, "+39 02 7654321")],
            ),
            "IT",
            "0",
        )
        .unwrap();
        assert_eq!(got.numbers[0].dial, "0027654321");
        assert_eq!(got.numbers[0].kind, NumberKind::Ufficio);
    }

    #[test]
    fn extension_search_by_name_and_digits() {
        let extensions = [
            extension("1000", "Centralino"),
            extension("102", "Luca Bianchi"),
            extension("101", "Mario Rossi"),
            extension("20", "Àngela Verdi"),
            extension("110", "Mario Neri"),
        ];
        // Ordine per numero (numerico), poi la ricerca.
        let (all, cut) = extension_entries(&extensions, None, 100);
        let numbers: Vec<&str> = all.iter().map(|e| e.numbers[0].dial.as_str()).collect();
        assert_eq!(numbers, ["20", "101", "102", "110", "1000"]);
        assert!(!cut);
        assert!(all.iter().all(|e| e.list == DirectoryList::Interni));
        let names = |q: &str| -> Vec<String> {
            extension_entries(&extensions, Some(q), 100)
                .0
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        assert_eq!(names("mario"), ["Mario Rossi", "Mario Neri"]);
        assert_eq!(names("MARIO  rossi"), ["Mario Rossi"]);
        assert_eq!(names("angela"), ["Àngela Verdi"]);
        assert_eq!(names("rossi luca"), Vec::<String>::new());
        // Con almeno 3 cifre anche sul numero; meno di 3 solo sul nome.
        assert_eq!(names("102"), ["Luca Bianchi"]);
        assert_eq!(names("10"), Vec::<String>::new());
        assert_eq!(names("100"), ["Centralino"]);
        // Testo vuoto o di soli spazi: tutti.
        assert_eq!(names("  ").len(), 5);
        // Metacaratteri: testo letterale.
        assert_eq!(names(".*"), Vec::<String>::new());
        // Il limite taglia e lo dice.
        let (two, cut) = extension_entries(&extensions, None, 2);
        assert_eq!(two.len(), 2);
        assert!(cut);
        let (five, cut) = extension_entries(&extensions, None, 5);
        assert_eq!(five.len(), 5);
        assert!(!cut);
        // Nome vuoto: il numero.
        let (blank, _) = extension_entries(&[extension("105", "  ")], None, 5);
        assert_eq!(blank[0].name, "105");
    }

    #[test]
    fn truncation_order_and_flag() {
        use DirectoryList::{Interni, Personali, Rubrica};
        let lists = || {
            vec![
                (Rubrica, vec![entry(Rubrica, "r1"), entry(Rubrica, "r2")]),
                (Interni, vec![entry(Interni, "i1"), entry(Interni, "i2")]),
                (Personali, vec![entry(Personali, "p1")]),
            ]
        };
        let names = |entries: &[DirectoryEntry]| -> Vec<String> {
            entries.iter().map(|e| e.name.clone()).collect()
        };
        let (all, cut) = merge(lists(), 10);
        assert_eq!(names(&all), ["i1", "i2", "p1", "r1", "r2"]);
        assert!(!cut);
        let (exact, cut) = merge(lists(), 5);
        assert_eq!(exact.len(), 5);
        assert!(!cut);
        let (three, cut) = merge(lists(), 3);
        assert_eq!(names(&three), ["i1", "i2", "p1"]);
        assert!(cut);
        let (one, cut) = merge(lists(), 1);
        assert_eq!(names(&one), ["i1"]);
        assert!(cut);
        let (none, cut) = merge(Vec::new(), 3);
        assert!(none.is_empty() && !cut);
    }

    #[test]
    fn tbook_limit_counts_numbers() {
        use DirectoryList::{Interni, Rubrica};
        let with = |name: &str, list: DirectoryList, numbers: usize| {
            let mut e = entry(list, name);
            e.numbers = vec![e.numbers[0].clone(); numbers];
            e
        };
        let lists = || {
            vec![
                (
                    Rubrica,
                    vec![with("r1", Rubrica, 3), with("r2", Rubrica, 1)],
                ),
                (Interni, vec![with("i1", Interni, 1)]),
            ]
        };
        let names = |entries: &[DirectoryEntry]| -> Vec<String> {
            entries.iter().map(|e| e.name.clone()).collect()
        };
        let (all, cut) = merge_items(lists(), 5);
        assert_eq!(names(&all), ["i1", "r1", "r2"]);
        assert!(!cut);
        // r1 non ci sta intera: fuori lei e le seguenti.
        let (part, cut) = merge_items(lists(), 3);
        assert_eq!(names(&part), ["i1"]);
        assert!(cut);
        let (exact, cut) = merge_items(lists(), 4);
        assert_eq!(names(&exact), ["i1", "r1"]);
        assert!(cut);
    }

    #[test]
    fn entry_without_dialable_number_is_dropped() {
        let none = contact("Nessuno", vec![stored(NumberType::Ufficio, "abc")]);
        assert_eq!(contact_entry(DirectoryList::Rubrica, &none, "IT", ""), None);
        assert_eq!(
            contact_entry(DirectoryList::Rubrica, &contact("Vuoto", vec![]), "IT", ""),
            None
        );
        // Un numero non componibile cade, gli altri restano nell'ordine.
        let mixed = contact(
            "Misto",
            vec![
                stored(NumberType::Fax, "—"),
                stored(NumberType::Cellulare, "333 1234567"),
                stored(NumberType::Casa, "+33 1 23456789"),
            ],
        );
        let got = contact_entry(DirectoryList::Personali, &mixed, "IT", "").unwrap();
        assert_eq!(got.list, DirectoryList::Personali);
        assert_eq!(
            got.numbers,
            vec![
                DialNumber {
                    kind: NumberKind::Cellulare,
                    dial: "3331234567".into()
                },
                DialNumber {
                    kind: NumberKind::Casa,
                    dial: "0033123456789".into()
                },
            ]
        );
        // Senza nome né azienda: il primo numero come nome.
        let anonymous = contact("", vec![stored(NumberType::Altro, "112")]);
        let got = contact_entry(DirectoryList::Rubrica, &anonymous, "IT", "").unwrap();
        assert_eq!(got.name, "112");
    }

    #[test]
    fn names_are_capped_and_control_free() {
        assert_eq!(clean_name("  Mario\tRossi \u{7}\n "), "Mario Rossi");
        assert_eq!(clean_name("A\u{0}B\u{1b}[31mC"), "AB[31mC");
        assert_eq!(clean_name("<b>&\"'</b>"), "<b>&\"'</b>");
        let long = "è".repeat(100);
        assert_eq!(
            clean_name(&long).chars().count(),
            crate::provisioning::directory::MAX_NAME
        );
        assert_eq!(clean_name("\u{85}\u{2028}x"), "x");
        // Campi del contatto puliti allo stesso modo.
        let mut hostile = contact(
            "Nome\u{0}\r\nlungo",
            vec![stored(NumberType::Ufficio, "112")],
        );
        hostile.first_name = "Pri\u{7}mo".into();
        hostile.last_name = "x".repeat(200);
        let got = contact_entry(DirectoryList::Rubrica, &hostile, "IT", "").unwrap();
        assert_eq!(got.name, "Nome lungo");
        assert_eq!(got.first_name, "Primo");
        assert_eq!(got.last_name.chars().count(), 64);
        assert!(got.company.chars().all(|c| !c.is_control()));
        // Interni allo stesso modo.
        let (entries, _) = extension_entries(
            &[extension("101", &format!("Ma\u{0}rio {}", "y".repeat(80)))],
            None,
            1,
        );
        assert!(entries[0].name.starts_with("Mario "));
        assert_eq!(entries[0].name.chars().count(), 64);
    }
}
