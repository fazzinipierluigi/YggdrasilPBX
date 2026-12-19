//! Valori dei database verso JSON (§17.1 della spec dei database): la stessa
//! tabella per i quattro motori e i due linguaggi. Qui le forme comuni (tipi
//! delle colonne, nomi, interi, numeri, date e ore, binari, decimali esatti);
//! ogni motore legge i suoi valori e li porta in queste forme.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::Value;

use super::connect::DbCode;

/// Il più grande intero che JavaScript rappresenta senza perdita: 2⁵³ − 1.
pub const MAX_SAFE_INT: i128 = (1 << 53) - 1;

/// Tipo di una colonna (`columns[].type`, §17.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColType {
    Bool,
    Int,
    Float,
    Decimal,
    Text,
    Uuid,
    Date,
    Time,
    Datetime,
    DatetimeTz,
    Json,
    Binary,
    Array,
    Other,
}

/// Una colonna del risultato di `query`: nome (già reso unico) e tipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ColType,
}

/// I nomi delle colonne come li vede lo script: una colonna senza nome si
/// chiama `col<N>` con N la posizione da 1; due colonne con lo stesso nome →
/// `invalid_request` (Ruling 11: lo script usa un alias).
pub fn column_names(names: &[Option<String>]) -> Result<Vec<String>, DbCode> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        let name = match name {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("col{}", index + 1),
        };
        if out.contains(&name) {
            return Err(DbCode::InvalidRequest);
        }
        out.push(name);
    }
    Ok(out)
}

/// Messaggio di `invalid_request` per le colonne omonime (§16.2).
pub const DUPLICATE_COLUMNS: &str = "colonne con lo stesso nome: usa un alias";

/// Un intero: numero fino a ±(2⁵³ − 1), oltre testo decimale (nessuna
/// perdita silenziosa di precisione in JavaScript).
pub fn int_json(v: i128) -> Value {
    if (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&v)
        && let Ok(small) = i64::try_from(v)
    {
        return Value::from(small);
    }
    Value::String(v.to_string())
}

/// Un numero in virgola mobile: finito come numero, `NaN` e `±Infinity` come
/// testo.
pub fn float_json(v: f64) -> Value {
    if v.is_nan() {
        return Value::String("NaN".to_string());
    }
    if v.is_infinite() {
        let text = if v > 0.0 { "Infinity" } else { "-Infinity" };
        return Value::String(text.to_string());
    }
    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
}

/// Un `real` a 32 bit come lo scrive il database (`1.1`, non
/// `1.100000023841858`): la forma più corta del valore a 32 bit, riletta a
/// 64 bit.
pub fn float32_json(v: f32) -> Value {
    if !v.is_finite() {
        return float_json(f64::from(v));
    }
    float_json(v.to_string().parse::<f64>().unwrap_or(f64::from(v)))
}

/// `YYYY-MM-DD` (anni fuori da 0-9999 con il segno, come ISO 8601 esteso).
pub fn date_text(year: i32, month: u8, day: u8) -> String {
    if (0..=9999).contains(&year) {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("{year:+07}-{month:02}-{day:02}")
    }
}

/// `HH:MM:SS[.ffffff]`: la frazione in microsecondi solo se non è zero.
pub fn time_text(hour: u8, minute: u8, second: u8, micros: u32) -> String {
    if micros == 0 {
        format!("{hour:02}:{minute:02}:{second:02}")
    } else {
        format!("{hour:02}:{minute:02}:{second:02}.{micros:06}")
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.ffffff]` (senza fuso).
pub fn datetime_text(date: &str, time: &str) -> String {
    format!("{date}T{time}")
}

/// RFC 3339 in UTC con `Z` da microsecondi dall'epoca Unix; `None` fuori
/// dall'intervallo delle date.
pub fn datetime_tz_text(unix_micros: i64) -> Option<String> {
    let at = jiff::Timestamp::from_microsecond(unix_micros).ok()?;
    let dt = at.to_zoned(jiff::tz::TimeZone::UTC).datetime();
    let date = date_text(i32::from(dt.year()), dt.month() as u8, dt.day() as u8);
    let micros = u32::try_from(dt.subsec_nanosecond() / 1000).unwrap_or(0);
    let time = time_text(
        dt.hour() as u8,
        dt.minute() as u8,
        dt.second() as u8,
        micros,
    );
    Some(format!("{}Z", datetime_text(&date, &time)))
}

/// Base64 standard di un valore binario.
pub fn binary_json(bytes: &[u8]) -> Value {
    Value::String(STANDARD.encode(bytes))
}

/// Segno di un decimale in base 10000 (forma di `numeric` di PostgreSQL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecimalSign {
    Positive,
    Negative,
    NaN,
    Infinity,
    NegInfinity,
}

/// Testo decimale esatto di un numero in base 10000: `digits[i]` vale
/// `10000^(weight − i)`; `scale` cifre dopo la virgola (`"12.30"`).
pub fn base10000_text(sign: DecimalSign, weight: i16, scale: u16, digits: &[i16]) -> String {
    match sign {
        DecimalSign::NaN => return "NaN".to_string(),
        DecimalSign::Infinity => return "Infinity".to_string(),
        DecimalSign::NegInfinity => return "-Infinity".to_string(),
        DecimalSign::Positive | DecimalSign::Negative => {}
    }
    let group = |index: i32| -> i16 {
        usize::try_from(index)
            .ok()
            .and_then(|i| digits.get(i).copied())
            .unwrap_or(0)
    };
    let weight = i32::from(weight);
    let mut text = String::new();
    if weight < 0 {
        text.push('0');
    } else {
        for index in 0..=weight {
            if index == 0 {
                text.push_str(&group(index).to_string());
            } else {
                text.push_str(&format!("{:04}", group(index)));
            }
        }
    }
    let scale = usize::from(scale);
    if scale > 0 {
        let mut fraction = String::with_capacity(scale + 4);
        let mut k = 1;
        while fraction.len() < scale {
            fraction.push_str(&format!("{:04}", group(weight + k)));
            k += 1;
        }
        fraction.truncate(scale);
        text.push('.');
        text.push_str(&fraction);
    }
    let zero = text.chars().all(|c| c == '0' || c == '.');
    if sign == DecimalSign::Negative && !zero {
        text.insert(0, '-');
    }
    text
}

/// Un decimale letto da testo o da un numero JSON: segno, cifre senza zeri
/// iniziali inutili e numero di cifre dopo la virgola. `None` se il testo
/// non è un decimale (`12`, `-0.5`, `1e3`, `.5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decimal {
    pub negative: bool,
    /// Parte intera in cifre decimali (almeno `"0"`).
    pub int: String,
    /// Parte frazionaria in cifre decimali (anche vuota).
    pub frac: String,
}

/// Cifre al più in un decimale letto: oltre, non è un numero ragionevole.
const MAX_DECIMAL_DIGITS: usize = 1000;

impl Decimal {
    pub fn parse(text: &str) -> Option<Decimal> {
        let text = text.trim();
        let (negative, body) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (mantissa, exponent) = match body.find(['e', 'E']) {
            Some(at) => (&body[..at], body[at + 1..].parse::<i32>().ok()?),
            None => (body, 0),
        };
        let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if int.is_empty() && frac.is_empty() {
            return None;
        }
        if !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        if exponent.unsigned_abs() as usize > MAX_DECIMAL_DIGITS
            || int.len() + frac.len() > MAX_DECIMAL_DIGITS
        {
            return None;
        }
        let mut all = format!("{int}{frac}");
        let mut point = i64::try_from(int.len()).ok()? + i64::from(exponent);
        if point < 0 {
            all.insert_str(0, &"0".repeat(usize::try_from(-point).ok()?));
            point = 0;
        }
        let point = usize::try_from(point).ok()?;
        if point > all.len() {
            all.push_str(&"0".repeat(point - all.len()));
        }
        let (int, frac) = all.split_at(point);
        let int = int.trim_start_matches('0');
        Some(Decimal {
            negative,
            int: if int.is_empty() { "0" } else { int }.to_string(),
            frac: frac.to_string(),
        })
    }

    /// Forma in base 10000: (peso, cifre senza gruppi nulli ai bordi,
    /// scala).
    pub fn base10000(&self) -> (i16, Vec<i16>, u16) {
        let int = self.int.trim_start_matches('0');
        let int_pad = (4 - int.len() % 4) % 4;
        let frac_pad = (4 - self.frac.len() % 4) % 4;
        let padded = format!(
            "{}{int}{}{}",
            "0".repeat(int_pad),
            self.frac,
            "0".repeat(frac_pad)
        );
        let int_groups = (int.len() + int_pad) / 4;
        let mut groups: Vec<i16> = padded
            .as_bytes()
            .chunks(4)
            .map(|chunk| {
                chunk
                    .iter()
                    .fold(0i16, |acc, b| acc * 10 + i16::from(b - b'0'))
            })
            .collect();
        let mut weight = i32::try_from(int_groups).unwrap_or(0) - 1;
        while groups.first() == Some(&0) {
            groups.remove(0);
            weight -= 1;
        }
        while groups.last() == Some(&0) {
            groups.pop();
        }
        if groups.is_empty() {
            weight = 0;
        }
        let scale = u16::try_from(self.frac.len()).unwrap_or(u16::MAX);
        (i16::try_from(weight).unwrap_or(0), groups, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn type_table_from_constructed_values() {
        // Interi ai bordi di 2⁵³.
        assert_eq!(
            int_json(9_007_199_254_740_991),
            json!(9_007_199_254_740_991_i64)
        );
        assert_eq!(
            int_json(-9_007_199_254_740_991),
            json!(-9_007_199_254_740_991_i64)
        );
        assert_eq!(int_json(9_007_199_254_740_992), json!("9007199254740992"));
        assert_eq!(int_json(-9_007_199_254_740_992), json!("-9007199254740992"));
        assert_eq!(
            int_json(i128::from(u64::MAX)),
            json!("18446744073709551615")
        );
        assert_eq!(int_json(0), json!(0));
        // Virgola mobile, `NaN` e infiniti.
        assert_eq!(float_json(1.5), json!(1.5));
        assert_eq!(float_json(f64::NAN), json!("NaN"));
        assert_eq!(float_json(f64::INFINITY), json!("Infinity"));
        assert_eq!(float_json(f64::NEG_INFINITY), json!("-Infinity"));
        assert_eq!(float32_json(1.1), json!(1.1));
        // Decimali esatti dalla forma in base 10000.
        assert_eq!(
            base10000_text(DecimalSign::Positive, 0, 2, &[12, 3000]),
            "12.30"
        );
        assert_eq!(
            base10000_text(DecimalSign::Negative, 1, 0, &[1, 0]),
            "-10000"
        );
        assert_eq!(base10000_text(DecimalSign::Positive, -1, 4, &[5]), "0.0005");
        assert_eq!(
            base10000_text(DecimalSign::Positive, -2, 6, &[1200]),
            "0.000012"
        );
        assert_eq!(base10000_text(DecimalSign::Positive, 0, 0, &[]), "0");
        assert_eq!(base10000_text(DecimalSign::NaN, 0, 0, &[]), "NaN");
        assert_eq!(
            base10000_text(DecimalSign::NegInfinity, 0, 0, &[]),
            "-Infinity"
        );
        // Andata e ritorno di un decimale letto.
        for text in [
            "12.30",
            "-0.0005",
            "123456789.000001",
            "0",
            "10000",
            "0.000012",
        ] {
            let decimal = Decimal::parse(text).unwrap();
            let (weight, digits, scale) = decimal.base10000();
            let sign = if decimal.negative {
                DecimalSign::Negative
            } else {
                DecimalSign::Positive
            };
            assert_eq!(base10000_text(sign, weight, scale, &digits), text, "{text}");
        }
        assert_eq!(Decimal::parse("1e3").unwrap().int, "1000");
        assert_eq!(Decimal::parse("1.5e-2").unwrap().frac, "015");
        assert!(Decimal::parse("abc").is_none());
        assert!(Decimal::parse("1.2.3").is_none());
        assert!(Decimal::parse("").is_none());
        // Date e ore.
        assert_eq!(date_text(2026, 12, 19), "2026-12-19");
        assert_eq!(date_text(33, 1, 2), "0033-01-02");
        assert_eq!(time_text(7, 5, 9, 0), "07:05:09");
        assert_eq!(time_text(23, 59, 59, 120), "23:59:59.000120");
        assert_eq!(
            datetime_text("2026-12-19", "10:00:00.500000"),
            "2026-12-19T10:00:00.500000"
        );
        // 2026-12-19T09:30:00.25Z in microsecondi dall'epoca.
        assert_eq!(
            datetime_tz_text(1_797_672_600_250_000).as_deref(),
            Some("2026-12-19T09:30:00.250000Z")
        );
        assert_eq!(datetime_tz_text(0).as_deref(), Some("1970-01-01T00:00:00Z"));
        // Binari in base64 standard.
        assert_eq!(binary_json(&[0xff, 0x00, 0x10]), json!("/wAQ"));
        // Tipi nel JSON.
        assert_eq!(
            serde_json::to_value(ColType::DatetimeTz).unwrap(),
            json!("datetime_tz")
        );
        assert_eq!(
            serde_json::to_value(Column {
                name: "id".to_string(),
                ty: ColType::Int
            })
            .unwrap(),
            json!({ "name": "id", "type": "int" })
        );
    }

    #[test]
    fn column_names_rules() {
        let names = column_names(&[Some("id".to_string()), None, Some(String::new())]).unwrap();
        assert_eq!(names, ["id", "col2", "col3"]);
        assert_eq!(
            column_names(&[Some("a".to_string()), Some("a".to_string())]),
            Err(DbCode::InvalidRequest)
        );
        // Un nome dato uguale a quello generato è un doppio anche lui.
        assert_eq!(
            column_names(&[Some("col2".to_string()), None]),
            Err(DbCode::InvalidRequest)
        );
        assert_eq!(column_names(&[]).unwrap(), Vec::<String>::new());
    }
}
