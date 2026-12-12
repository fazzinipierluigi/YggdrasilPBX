//! Orari del tenant: elenchi di regole ispirate alle RRULE, riusabili da rotte
//! e (più avanti) code e instradamento dinamico. Un orario corrisponde in un
//! istante se corrisponde almeno una regola di inclusione e nessuna di
//! esclusione; senza regole di inclusione non corrisponde mai.
//!
//! In una regola ogni campo è facoltativo e un campo vuoto non limita; i campi
//! presenti valgono in AND, i valori di uno stesso campo in OR. Le regole si
//! valutano nell'ora locale dell'istante ricevuto, che il chiamante porta nel
//! fuso del tenant (`TenantSettings::timezone`): l'ora legale segue così il
//! fuso, come `GotoIfTime` nel dialplan.
//!
//! Le fasce orarie sono semiaperte (`09:00–13:00` comprende le 12:59, non le
//! 13:00). Una fascia con inizio maggiore della fine passa la mezzanotte e si
//! spezza sui due giorni: la parte dopo la mezzanotte appartiene al giorno in
//! cui la fascia è cominciata, per cui «venerdì 22:00–02:00» comprende sabato
//! alle 01:30 e non venerdì alle 01:30.

use crate::error::TelephonyError;
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use jiff::civil::{Date, Weekday};
use jiff::{Span, Zoned};
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc, to_bson};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const SCHEDULES_COLLECTION: &str = "schedules";

/// Ordinali ammessi di un giorno della settimana («2MO», «-1FR»), zero escluso.
pub const ORDINAL_RANGE: RangeInclusive<i8> = -5..=5;
/// Giorni del mese ammessi (negativi dalla fine: −1 = ultimo), zero escluso.
pub const MONTHDAY_RANGE: RangeInclusive<i8> = -31..=31;
/// Distanza ammessa dalla Pasqua, in giorni.
pub const EASTER_OFFSET_RANGE: RangeInclusive<i16> = -100..=100;
/// Anni ammessi nelle date (quelli che `jiff` rappresenta).
const YEAR_RANGE: RangeInclusive<i16> = 1..=9999;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Schedule {
    #[serde(rename = "_id")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub rules: Vec<ScheduleRule>,
    /// `DateTime` di BSON: nella v1 la risorsa non lo espone.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub created_at: DateTime,
}

/// Una regola dell'orario. I nomi dei campi sono quelli salvati in MongoDB e
/// scambiati con REST, pannello e TUI: non vanno cambiati.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct ScheduleRule {
    /// Regola di esclusione: se corrisponde, l'orario non corrisponde.
    pub exclude: bool,
    /// Fasce orarie del giorno.
    pub times: Vec<TimeRange>,
    /// Giorni della settimana, anche con ordinale nel mese.
    pub weekdays: Vec<WeekdaySpec>,
    /// Giorni del mese (negativi dalla fine).
    pub monthdays: Vec<i8>,
    /// Mesi, 1–12.
    pub months: Vec<u8>,
    /// Intervallo di date, estremi compresi.
    pub date_range: Option<DateRange>,
    /// Date singole.
    pub dates: Vec<DateSpec>,
    /// Distanze dalla Pasqua in giorni (0 = Pasqua, 1 = Pasquetta).
    pub easter_offsets: Vec<i16>,
    /// Nome di un altro orario che deve corrispondere nello stesso istante.
    pub schedule_ref: Option<String>,
}

/// Fascia oraria `HH:MM`–`HH:MM`, semiaperta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TimeRange {
    pub start: String,
    pub end: String,
}

/// Giorno della settimana, salvato con le stesse abbreviazioni di `GotoIfTime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl From<Day> for Weekday {
    fn from(day: Day) -> Self {
        match day {
            Day::Mon => Weekday::Monday,
            Day::Tue => Weekday::Tuesday,
            Day::Wed => Weekday::Wednesday,
            Day::Thu => Weekday::Thursday,
            Day::Fri => Weekday::Friday,
            Day::Sat => Weekday::Saturday,
            Day::Sun => Weekday::Sunday,
        }
    }
}

/// Giorno della settimana; con `ordinal` solo quello n-esimo del mese
/// (negativo dalla fine), come BYDAY delle RRULE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WeekdaySpec {
    #[serde(default)]
    pub ordinal: Option<i8>,
    pub day: Day,
}

/// Data con o senza anno: senza anno si ripete ogni anno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DateSpec {
    #[serde(default)]
    pub year: Option<i16>,
    pub month: u8,
    pub day: u8,
}

/// Intervallo di date con estremi compresi: tutti e due con l'anno o tutti e
/// due senza. Senza anno si ripete ogni anno e può passare la fine dell'anno
/// (dal 20 dicembre al 6 gennaio).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DateRange {
    pub from: DateSpec,
    pub to: DateSpec,
}

fn invalid(message: String) -> TelephonyError {
    TelephonyError::InvalidValue(message)
}

/// Minuti dalla mezzanotte di un `HH:MM` (00:00–23:59, due cifre ciascuno).
pub(crate) fn parse_hhmm(value: &str) -> Option<u16> {
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let digits = [bytes[0], bytes[1], bytes[3], bytes[4]];
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let [h1, h2, m1, m2] = digits.map(|b| u16::from(b - b'0'));
    let (hour, minute) = (h1 * 10 + h2, m1 * 10 + m2);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// Mese e giorno validi; con l'anno, data esistente in quell'anno, senza
/// anno esistente in almeno un anno (il 29 febbraio è ammesso).
fn validate_date(spec: &DateSpec) -> Result<(), TelephonyError> {
    let year = match spec.year {
        Some(year) if !YEAR_RANGE.contains(&year) => {
            return Err(invalid(format!("anno {year} fuori intervallo")));
        }
        Some(year) => year,
        None => 2000,
    };
    let valid = (1..=12).contains(&spec.month)
        && (1..=31).contains(&spec.day)
        && Date::new(year, spec.month as i8, spec.day as i8).is_ok();
    if valid {
        Ok(())
    } else {
        Err(invalid(format!(
            "data inesistente: {:02}-{:02}{}",
            spec.day,
            spec.month,
            spec.year.map(|y| format!("-{y}")).unwrap_or_default()
        )))
    }
}

fn validate_rule(rule: &ScheduleRule) -> Result<(), TelephonyError> {
    for range in &rule.times {
        let (Some(start), Some(end)) = (parse_hhmm(&range.start), parse_hhmm(&range.end)) else {
            return Err(invalid(format!(
                "fascia oraria non valida: {}–{} (formato HH:MM)",
                range.start, range.end
            )));
        };
        if start == end {
            return Err(invalid(format!(
                "fascia oraria vuota: {}–{}",
                range.start, range.end
            )));
        }
    }
    for weekday in &rule.weekdays {
        if let Some(ordinal) = weekday.ordinal
            && (ordinal == 0 || !ORDINAL_RANGE.contains(&ordinal))
        {
            return Err(invalid(format!(
                "ordinale del giorno della settimana non valido: {ordinal} (da −5 a 5, zero escluso)"
            )));
        }
    }
    for &monthday in &rule.monthdays {
        if monthday == 0 || !MONTHDAY_RANGE.contains(&monthday) {
            return Err(invalid(format!(
                "giorno del mese non valido: {monthday} (da −31 a 31, zero escluso)"
            )));
        }
    }
    for &month in &rule.months {
        if !(1..=12).contains(&month) {
            return Err(invalid(format!("mese non valido: {month} (da 1 a 12)")));
        }
    }
    if let Some(range) = &rule.date_range {
        validate_date(&range.from)?;
        validate_date(&range.to)?;
        match (range.from.year, range.to.year) {
            (Some(_), Some(_)) if dated(&range.from) > dated(&range.to) => {
                return Err(invalid(
                    "intervallo di date: l'inizio è dopo la fine".to_string(),
                ));
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(invalid(
                    "intervallo di date: gli estremi vanno tutti e due con l'anno o tutti e due senza"
                        .to_string(),
                ));
            }
            _ => {}
        }
    }
    rule.dates.iter().try_for_each(validate_date)?;
    for &offset in &rule.easter_offsets {
        if !EASTER_OFFSET_RANGE.contains(&offset) {
            return Err(invalid(format!(
                "distanza dalla Pasqua non valida: {offset} (da −100 a 100 giorni)"
            )));
        }
    }
    if let Some(name) = &rule.schedule_ref {
        validate_identifier(name)?;
    }
    Ok(())
}

/// Controlla il formato di ogni campo delle regole (non l'esistenza degli
/// orari richiamati).
pub fn validate_rules(rules: &[ScheduleRule]) -> Result<(), TelephonyError> {
    rules.iter().try_for_each(validate_rule)
}

/// Chiave ordinabile (anno, mese, giorno) di una data.
fn dated(spec: &DateSpec) -> (i16, u8, u8) {
    (spec.year.unwrap_or(0), spec.month, spec.day)
}

/// Domenica di Pasqua (calendario gregoriano, algoritmo anonimo di
/// Meeus/Jones/Butcher). Vale per gli anni dal 1583, il primo intero del
/// calendario gregoriano; per quelli prima il risultato non ha significato.
pub fn easter(year: i16) -> Date {
    let y = i32::from(year);
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    // Mese 3 o 4 e giorno 1–31 per costruzione: l'errore non si verifica.
    Date::new(year, month as i8, day as i8).unwrap_or_default()
}

/// Festività nazionali italiane secondo la legge in vigore, con Pasqua e
/// Pasquetta. Tre regole, perché i campi di una regola stanno in AND: le
/// date fisse, le distanze dalla Pasqua e il 4 ottobre (San Francesco
/// d'Assisi, patrono d'Italia), festa nazionale solo dal 2026.
pub fn italian_holidays() -> Vec<ScheduleRule> {
    let fixed = [
        (1, 1),   // Capodanno
        (1, 6),   // Epifania
        (4, 25),  // Liberazione
        (5, 1),   // Festa del lavoro
        (6, 2),   // Festa della Repubblica
        (8, 15),  // Ferragosto
        (11, 1),  // Ognissanti
        (12, 8),  // Immacolata
        (12, 25), // Natale
        (12, 26), // Santo Stefano
    ];
    vec![
        ScheduleRule {
            dates: fixed
                .into_iter()
                .map(|(month, day)| DateSpec {
                    year: None,
                    month,
                    day,
                })
                .collect(),
            ..ScheduleRule::default()
        },
        ScheduleRule {
            easter_offsets: vec![0, 1],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            dates: vec![DateSpec {
                year: None,
                month: 10,
                day: 4,
            }],
            date_range: Some(DateRange {
                from: DateSpec {
                    year: Some(2026),
                    month: 1,
                    day: 1,
                },
                to: DateSpec {
                    year: Some(9999),
                    month: 12,
                    day: 31,
                },
            }),
            ..ScheduleRule::default()
        },
    ]
}

fn weekday_matches(spec: &WeekdaySpec, date: Date) -> bool {
    if date.weekday() != Weekday::from(spec.day) {
        return false;
    }
    match spec.ordinal {
        None => true,
        Some(n) if n > 0 => (date.day() - 1) / 7 + 1 == n,
        // In i16: `-n` su `i8::MIN` andrebbe fuori intervallo.
        Some(n) => i16::from((date.days_in_month() - date.day()) / 7 + 1) == -i16::from(n),
    }
}

fn monthday_matches(monthday: i8, date: Date) -> bool {
    if monthday > 0 {
        date.day() == monthday
    } else {
        date.day() - date.days_in_month() - 1 == monthday
    }
}

fn date_spec_matches(spec: &DateSpec, date: Date) -> bool {
    spec.year.is_none_or(|year| year == date.year())
        && i8::try_from(spec.month).is_ok_and(|m| m == date.month())
        && i8::try_from(spec.day).is_ok_and(|d| d == date.day())
}

fn date_range_matches(range: &DateRange, date: Date) -> bool {
    let at = (date.year(), date.month() as u8, date.day() as u8);
    match (range.from.year, range.to.year) {
        (Some(_), Some(_)) => dated(&range.from) <= at && at <= dated(&range.to),
        (None, None) => {
            let at = (at.1, at.2);
            let from = (range.from.month, range.from.day);
            let to = (range.to.month, range.to.day);
            if from <= to {
                from <= at && at <= to
            } else {
                at >= from || at <= to
            }
        }
        // Escluso dalla validazione.
        _ => false,
    }
}

/// La Pasqua dell'anno prima o dopo conta per le distanze che passano la
/// fine dell'anno (100 giorni prima del 22 marzo cade a dicembre).
fn easter_matches(offset: i16, date: Date) -> bool {
    let year = date.year();
    [year.checked_sub(1), Some(year), year.checked_add(1)]
        .into_iter()
        .flatten()
        .filter(|y| YEAR_RANGE.contains(y))
        .any(|y| {
            Span::new()
                .try_days(i64::from(offset))
                .ok()
                .and_then(|span| easter(y).checked_add(span).ok())
                == Some(date)
        })
}

/// Le condizioni di calendario della regola (tutto tranne fasce e
/// riferimento) in un giorno. La generazione del dialplan la usa per
/// espandere in date concrete quello che `GotoIfTime` non sa valutare.
pub(crate) fn day_matches(rule: &ScheduleRule, date: Date) -> bool {
    (rule.weekdays.is_empty() || rule.weekdays.iter().any(|w| weekday_matches(w, date)))
        && (rule.monthdays.is_empty() || rule.monthdays.iter().any(|&m| monthday_matches(m, date)))
        && (rule.months.is_empty() || rule.months.iter().any(|&m| m == date.month() as u8))
        && rule
            .date_range
            .as_ref()
            .is_none_or(|range| date_range_matches(range, date))
        && (rule.dates.is_empty() || rule.dates.iter().any(|d| date_spec_matches(d, date)))
        && (rule.easter_offsets.is_empty()
            || rule.easter_offsets.iter().any(|&o| easter_matches(o, date)))
}

/// Fasce e calendario: una fascia che passa la mezzanotte vale, dopo la
/// mezzanotte, con il calendario del giorno prima.
fn time_and_day_match(rule: &ScheduleRule, at: &Zoned) -> bool {
    let date = at.date();
    if rule.times.is_empty() {
        return day_matches(rule, date);
    }
    let minute = i32::from(at.hour()) * 60 + i32::from(at.minute());
    rule.times.iter().any(|range| {
        let (Some(start), Some(end)) = (parse_hhmm(&range.start), parse_hhmm(&range.end)) else {
            return false;
        };
        let (start, end) = (i32::from(start), i32::from(end));
        // Inizio uguale alla fine: rifiutata in scrittura, mai vera in un
        // documento modificato a mano (come nel dialplan).
        if start == end {
            return false;
        }
        if start < end {
            start <= minute && minute < end && day_matches(rule, date)
        } else {
            (minute >= start && day_matches(rule, date))
                || (minute < end && date.yesterday().is_ok_and(|d| day_matches(rule, d)))
        }
    })
}

/// Stato di una valutazione: gli orari aperti e se si è incontrato un ciclo
/// (che la scrittura rifiuta, ma un documento modificato a mano può
/// contenere).
#[derive(Default)]
struct Evaluation<'a> {
    stack: Vec<&'a str>,
    cycle: bool,
}

fn rule_matches<'a>(
    rule: &'a ScheduleRule,
    all: &'a HashMap<String, Schedule>,
    at: &Zoned,
    eval: &mut Evaluation<'a>,
) -> bool {
    time_and_day_match(rule, at)
        && rule
            .schedule_ref
            .as_deref()
            .is_none_or(|name| matches_in(name, all, at, eval))
}

fn matches_in<'a>(
    name: &'a str,
    all: &'a HashMap<String, Schedule>,
    at: &Zoned,
    eval: &mut Evaluation<'a>,
) -> bool {
    if eval.cycle || eval.stack.contains(&name) {
        eval.cycle = true;
        return false;
    }
    let Some(schedule) = all.get(name) else {
        return false;
    };
    eval.stack.push(name);
    let (excludes, includes): (Vec<_>, Vec<_>) = schedule.rules.iter().partition(|r| r.exclude);
    let result = includes
        .into_iter()
        .any(|rule| rule_matches(rule, all, at, eval))
        && !excludes
            .into_iter()
            .any(|rule| rule_matches(rule, all, at, eval));
    eval.stack.pop();
    result
}

/// Se l'orario `name` corrisponde nell'istante `at`, letto nell'ora locale
/// del suo fuso (quello del tenant). `all` contiene gli orari del tenant per
/// nome, per i riferimenti; un orario assente non corrisponde. Un ciclo
/// incontrato nella valutazione la rende falsa tutta: un'esclusione che
/// finisse nel ciclo, non corrispondendo, renderebbe vero l'orario.
///
/// Un orario da cui i riferimenti raggiungono un ciclo non corrisponde mai,
/// in nessun istante ([`reaches_cycle`]): così il dialplan, che per lui non
/// genera la subroutine, dà lo stesso esito anche quando la valutazione di
/// un istante non attraverserebbe il ciclo.
pub fn schedule_matches(name: &str, all: &HashMap<String, Schedule>, at: Zoned) -> bool {
    if reaches_cycle(name, all) {
        return false;
    }
    let mut eval = Evaluation::default();
    let result = matches_in(name, all, &at, &mut eval);
    result && !eval.cycle
}

/// `true` se dai riferimenti di `name` (lui compreso) si arriva a un ciclo.
/// La scrittura rifiuta i cicli: succede solo con documenti modificati a mano.
pub fn reaches_cycle(name: &str, all: &HashMap<String, Schedule>) -> bool {
    fn visit<'a>(
        name: &'a str,
        all: &'a HashMap<String, Schedule>,
        open: &mut Vec<&'a str>,
        done: &mut HashSet<&'a str>,
    ) -> bool {
        if open.contains(&name) {
            return true;
        }
        if done.contains(name) {
            return false;
        }
        let Some(schedule) = all.get(name) else {
            return false;
        };
        open.push(name);
        if references(schedule).any(|next| visit(next, all, open, done)) {
            return true;
        }
        open.pop();
        done.insert(name);
        false
    }
    visit(name, all, &mut Vec::new(), &mut HashSet::new())
}

fn references(schedule: &Schedule) -> impl Iterator<Item = &str> {
    schedule
        .rules
        .iter()
        .filter_map(|rule| rule.schedule_ref.as_deref())
}

/// Percorso da `start` di nuovo a `start` lungo i riferimenti, se c'è.
fn cycle_from(start: &str, all: &HashMap<String, Schedule>) -> Option<Vec<String>> {
    fn walk<'a>(
        current: &'a str,
        start: &str,
        all: &'a HashMap<String, Schedule>,
        path: &mut Vec<&'a str>,
        visited: &mut HashSet<&'a str>,
    ) -> bool {
        let Some(schedule) = all.get(current) else {
            return false;
        };
        for next in references(schedule) {
            if next == start {
                path.push(next);
                return true;
            }
            if visited.insert(next) {
                path.push(next);
                if walk(next, start, all, path, visited) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let (key, _) = all.get_key_value(start)?;
    let mut path = vec![key.as_str()];
    let mut visited = HashSet::new();
    walk(key, start, all, &mut path, &mut visited)
        .then(|| path.into_iter().map(str::to_string).collect())
}

/// Passaggi massimi di una catena di riferimenti fra orari (A → B è un
/// passaggio).
pub const MAX_REFERENCE_DEPTH: usize = 16;

/// Passaggi della catena più lunga che parte da `name` seguendo `edges`.
/// `open` tiene il percorso in corso: un ciclo fra altri orari (solo in un
/// documento modificato a mano) si interrompe invece di non finire.
fn longest_chain<'a>(
    name: &'a str,
    edges: &HashMap<&'a str, Vec<&'a str>>,
    memo: &mut HashMap<&'a str, usize>,
    open: &mut HashSet<&'a str>,
) -> usize {
    if let Some(&depth) = memo.get(name) {
        return depth;
    }
    if !open.insert(name) {
        return 0;
    }
    let depth = edges.get(name).map_or(0, |next| {
        next.iter()
            .map(|&n| 1 + longest_chain(n, edges, memo, open))
            .max()
            .unwrap_or(0)
    });
    open.remove(name);
    memo.insert(name, depth);
    depth
}

/// Passaggi della catena più lunga che attraversa `name`: quella dei suoi
/// richiamanti più quella dei suoi richiamati.
fn chain_through(name: &str, all: &HashMap<String, Schedule>) -> usize {
    let mut down: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut up: HashMap<&str, Vec<&str>> = HashMap::new();
    for schedule in all.values() {
        for reference in references(schedule) {
            down.entry(schedule.name.as_str())
                .or_default()
                .push(reference);
            up.entry(reference)
                .or_default()
                .push(schedule.name.as_str());
        }
    }
    let below = longest_chain(name, &down, &mut HashMap::new(), &mut HashSet::new());
    let above = longest_chain(name, &up, &mut HashMap::new(), &mut HashSet::new());
    below + above
}

/// Gli orari richiamati da `rules` esistono e, con `name` che diventa
/// `rules`, nessun riferimento torna a `name` e nessuna catena che lo
/// attraversa supera [`MAX_REFERENCE_DEPTH`] passaggi.
async fn check_references(
    db: &Database,
    name: &str,
    description: Option<&str>,
    rules: &[ScheduleRule],
) -> Result<(), TelephonyError> {
    if rules.iter().all(|rule| rule.schedule_ref.is_none()) {
        return Ok(());
    }
    let mut all: HashMap<String, Schedule> = list_schedules(db)
        .await?
        .into_iter()
        .map(|schedule| (schedule.name.clone(), schedule))
        .collect();
    let candidate = Schedule {
        name: name.to_string(),
        description: description.map(str::to_string),
        rules: rules.to_vec(),
        created_at: DateTime::now(),
    };
    for reference in references(&candidate) {
        if reference != name && !all.contains_key(reference) {
            return Err(TelephonyError::NotFound(format!(
                "l'orario '{reference}' non esiste"
            )));
        }
    }
    all.insert(name.to_string(), candidate);
    if let Some(path) = cycle_from(name, &all) {
        return Err(TelephonyError::ScheduleCycle(path));
    }
    let depth = chain_through(name, &all);
    if depth > MAX_REFERENCE_DEPTH {
        return Err(invalid(format!(
            "catena di riferimenti fra orari troppo lunga: {depth} passaggi (al massimo {MAX_REFERENCE_DEPTH})"
        )));
    }
    Ok(())
}

/// Crea l'orario. `NotFound` se richiama un orario inesistente,
/// `ScheduleCycle` se i riferimenti tornerebbero a lui.
pub async fn create_schedule(
    db: &Database,
    name: &str,
    description: Option<&str>,
    rules: &[ScheduleRule],
) -> Result<Schedule, TelephonyError> {
    validate_name(name)?;
    validate_rules(rules)?;
    check_references(db, name, description, rules).await?;
    let schedule = Schedule {
        name: name.to_string(),
        description: description.map(str::to_string),
        rules: rules.to_vec(),
        created_at: DateTime::now(),
    };
    db.collection::<Schedule>(SCHEDULES_COLLECTION)
        .insert_one(schedule.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(schedule)
}

pub async fn find_schedule(db: &Database, name: &str) -> Result<Option<Schedule>, TelephonyError> {
    Ok(db
        .collection::<Schedule>(SCHEDULES_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Orari in ordine alfabetico di nome.
pub async fn list_schedules(db: &Database) -> Result<Vec<Schedule>, TelephonyError> {
    let mut cursor = db
        .collection::<Schedule>(SCHEDULES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(schedule) = cursor.try_next().await? {
        result.push(schedule);
    }
    Ok(result)
}

/// Sostituisce descrizione e regole; il nome non cambia. Stessi controlli di
/// [`create_schedule`]; `false` se l'orario non esiste.
pub async fn update_schedule(
    db: &Database,
    name: &str,
    description: Option<&str>,
    rules: &[ScheduleRule],
) -> Result<bool, TelephonyError> {
    validate_rules(rules)?;
    check_references(db, name, description, rules).await?;
    let rules = to_bson(rules).map_err(|error| invalid(error.to_string()))?;
    let result = db
        .collection::<Schedule>(SCHEDULES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "description": description, "rules": rules } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Nomi degli altri orari che richiamano `name`, in ordine alfabetico.
pub async fn schedules_using(db: &Database, name: &str) -> Result<Vec<String>, TelephonyError> {
    let mut cursor = db
        .collection::<Document>(SCHEDULES_COLLECTION)
        .find(doc! { "rules.schedule_ref": name, "_id": { "$ne": name } })
        .sort(doc! { "_id": 1 })
        .await?;
    let mut names = Vec::new();
    while let Some(document) = cursor.try_next().await? {
        if let Ok(user) = document.get_str("_id") {
            names.push(user.to_string());
        }
    }
    Ok(names)
}

/// Cancella l'orario. `ScheduleInUse` (con i nomi) se altri orari lo
/// richiamano; `false` se non esiste.
pub async fn delete_schedule(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users = schedules_using(db, name).await?;
    if !users.is_empty() {
        return Err(TelephonyError::ScheduleInUse(users));
    }
    let result = db
        .collection::<Schedule>(SCHEDULES_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
