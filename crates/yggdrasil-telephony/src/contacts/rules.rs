//! Funzioni pure della rubrica: validazione, chiavi dei numeri, nome
//! mostrato (spec §6.2, §6.3, §7.3, §7.4 e §8.2).

use super::model::{
    ContactFields, ContactMatch, ContactNumber, FieldError, NumberType, StoredNumber,
};
use super::{MAX_CALLER_NAME_CHARS, MAX_NUMBERS};
use crate::cdr::number::normalize;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

const MAX_NAME_CHARS: usize = 100;
const MAX_COMPANY_CHARS: usize = 150;
const MAX_EMAIL_CHARS: usize = 254;
const MAX_NOTES_CHARS: usize = 2000;
/// Cifre ammesse in un numero (spec §7.3).
const MIN_NUMBER_DIGITS: usize = 2;
const MAX_NUMBER_DIGITS: usize = 20;
/// Cifre minime perché `lookup_keys` provi anche `+<cifre>`.
const MIN_PLUS_GUESS_DIGITS: usize = 8;

fn error(field: &'static str, message: impl Into<String>) -> FieldError {
    FieldError {
        field,
        message: message.into(),
    }
}

fn check_text(
    field: &'static str,
    label: &str,
    value: &str,
    max: usize,
    multiline: bool,
) -> Result<(), FieldError> {
    if value.trim().chars().count() > max {
        return Err(error(
            field,
            format!("Il campo {label} supera i {max} caratteri"),
        ));
    }
    let bad = |c: char| c.is_control() && !(multiline && matches!(c, '\n' | '\r'));
    if value.chars().any(bad) {
        return Err(error(
            field,
            format!("Il campo {label} contiene caratteri non ammessi"),
        ));
    }
    Ok(())
}

/// Il numero senza gli spazi e i separatori `-`, `.`, `/`, `(`, `)`.
pub fn compact_number(raw: &str) -> String {
    raw.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '/' | '(' | ')'))
        .collect()
}

/// `+` facoltativo e 2-20 cifre, nient'altro.
pub fn number_is_valid(compact: &str) -> bool {
    let digits = compact.strip_prefix('+').unwrap_or(compact);
    (MIN_NUMBER_DIGITS..=MAX_NUMBER_DIGITS).contains(&digits.chars().count())
        && digits.chars().all(|c| c.is_ascii_digit())
}

fn email_is_valid(email: &str) -> bool {
    if email.chars().any(char::is_whitespace) || email.matches('@').count() != 1 {
        return false;
    }
    match email.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    }
}

/// Valida i campi di un contatto (spec §7.3). I messaggi citano il campo,
/// mai il valore.
pub fn validate_contact(fields: &ContactFields) -> Result<(), FieldError> {
    check_text(
        "first_name",
        "nome",
        &fields.first_name,
        MAX_NAME_CHARS,
        false,
    )?;
    check_text(
        "last_name",
        "cognome",
        &fields.last_name,
        MAX_NAME_CHARS,
        false,
    )?;
    check_text(
        "company",
        "azienda",
        &fields.company,
        MAX_COMPANY_CHARS,
        false,
    )?;
    check_text("email", "email", &fields.email, MAX_EMAIL_CHARS, false)?;
    check_text("notes", "note", &fields.notes, MAX_NOTES_CHARS, true)?;
    if fields.first_name.trim().is_empty()
        && fields.last_name.trim().is_empty()
        && fields.company.trim().is_empty()
    {
        return Err(error(
            "first_name",
            "Serve un nome, un cognome o un'azienda",
        ));
    }
    let email = fields.email.trim();
    if !email.is_empty() && !email_is_valid(email) {
        return Err(error("email", "L'email non è un indirizzo valido"));
    }
    if fields.numbers.len() > MAX_NUMBERS {
        return Err(error(
            "numbers",
            format!("Al massimo {MAX_NUMBERS} numeri per contatto"),
        ));
    }
    let mut seen: Vec<String> = Vec::new();
    for number in &fields.numbers {
        let compact = compact_number(number.number.trim());
        if !number_is_valid(&compact) {
            return Err(error(
                "numbers",
                "Un numero ammette solo un + iniziale e da 2 a 20 cifre",
            ));
        }
        if seen.contains(&compact) {
            return Err(error(
                "numbers",
                "Lo stesso numero compare due volte nel contatto",
            ));
        }
        seen.push(compact);
    }
    Ok(())
}

fn only_digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Chiave di un numero: l'E.164 se si riconosce, altrimenti `#` e le cifre.
/// `None` se il numero non ha cifre.
pub fn number_key(raw: &str, country: &str) -> Option<String> {
    let digits = only_digits(raw);
    if digits.is_empty() {
        return None;
    }
    match normalize(raw, country).e164 {
        Some(e164) => Some(e164),
        None => Some(format!("#{digits}")),
    }
}

/// Chiavi da provare, in ordine, per cercare il contatto di un numero.
pub fn lookup_keys(raw: &str, country: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(key) = number_key(raw, country) {
        keys.push(key);
    }
    let trimmed = raw.trim();
    let digits = only_digits(trimmed);
    let international = trimmed.starts_with('+') || trimmed.starts_with("00");
    let guess = (!international && digits.len() >= MIN_PLUS_GUESS_DIGITS)
        .then(|| number_key(&format!("+{digits}"), country))
        .flatten();
    if let Some(key) = guess
        && !keys.contains(&key)
    {
        keys.push(key);
    }
    keys
}

/// Minuscole senza accenti e con gli spazi ridotti a uno, per ordinare e
/// cercare.
pub fn fold(text: &str) -> String {
    let stripped: String = text
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Mette un `\` davanti a ogni carattere ASCII che non è lettera o cifra:
/// il testo entra nel `$regex` di MongoDB (PCRE) solo come testo letterale.
pub fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `nome cognome` se c'è, altrimenti l'azienda.
pub fn contact_label(fields: &ContactFields) -> String {
    let person = [fields.first_name.trim(), fields.last_name.trim()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    if person.is_empty() {
        fields.company.trim().to_string()
    } else {
        person
    }
}

/// Nome da mostrare per i contatti trovati con lo stesso numero (spec §6.3).
pub fn caller_label(matches: &[ContactMatch]) -> Option<String> {
    let first = matches.first()?;
    if matches.len() == 1 {
        return Some(first.label.clone());
    }
    let company = fold(&first.company);
    if !company.is_empty() && matches.iter().all(|m| fold(&m.company) == company) {
        return Some(first.company.trim().to_string());
    }
    matches
        .iter()
        .min_by_key(|m| (m.created_at, m.id))
        .map(|m| m.label.clone())
}

/// Nome adatto al `From` del telefono (spec §7.4); `None` se non resta nulla.
pub fn dialplan_safe_name(name: &str) -> Option<String> {
    let kept: String = name
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '\'' | '&' | '/' | '(' | ')' | '+') {
                Some(c)
            } else if c.is_whitespace() {
                Some(' ')
            } else {
                None
            }
        })
        .collect();
    let collapsed = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(MAX_CALLER_NAME_CHARS).collect();
    let cut = cut.trim();
    cut.chars()
        .any(char::is_alphanumeric)
        .then(|| cut.to_string())
}

/// Numero come si salva: spazi ai lati tolti, spazi interni ridotti a uno.
pub fn clean_number_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Numeri come si salvano, con chiave e cifre. I numeri senza cifre
/// (non validi) non arrivano qui: `validate_contact` li ha respinti.
pub fn stored_numbers(numbers: &[ContactNumber], country: &str) -> Vec<StoredNumber> {
    numbers
        .iter()
        .map(|n| {
            let number = clean_number_text(&n.number);
            StoredNumber {
                r#type: n.r#type,
                key: number_key(&number, country).unwrap_or_default(),
                digits: only_digits(&number),
                number,
            }
        })
        .collect()
}

/// `sort_key` del documento (spec §7.1).
pub fn sort_key(fields: &ContactFields) -> String {
    fold(&format!(
        "{} {} {}",
        fields.last_name, fields.first_name, fields.company
    ))
}

/// `search` del documento (spec §7.1).
pub fn search_text(fields: &ContactFields) -> String {
    fold(&format!(
        "{} {} {} {}",
        fields.first_name, fields.last_name, fields.company, fields.email
    ))
}

/// I campi con i testi puliti (spazi ai lati tolti), come si salvano.
pub fn clean_fields(fields: &ContactFields) -> ContactFields {
    ContactFields {
        first_name: fields.first_name.trim().to_string(),
        last_name: fields.last_name.trim().to_string(),
        company: fields.company.trim().to_string(),
        email: fields.email.trim().to_string(),
        notes: fields.notes.trim().to_string(),
        numbers: fields
            .numbers
            .iter()
            .map(|n| ContactNumber {
                r#type: n.r#type,
                number: clean_number_text(&n.number),
            })
            .collect(),
    }
}

/// Tipi di numero nell'ordine delle colonne del CSV.
pub const NUMBER_TYPES: [NumberType; 5] = [
    NumberType::Ufficio,
    NumberType::Cellulare,
    NumberType::Casa,
    NumberType::Fax,
    NumberType::Altro,
];
