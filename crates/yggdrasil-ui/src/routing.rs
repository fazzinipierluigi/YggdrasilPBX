//! Testi e conversioni di orari, regole delle rotte e listini, gli stessi
//! nel pannello web e nella TUI: etichette dei giorni e dei mesi, frasi
//! delle regole, strategie dei gruppi di trunk, importi in decimillesimi e
//! la lettura dei campi di testo dell'editor delle regole.
//!
//! I limiti ricalcano quelli del dominio (`yggdrasil_telephony::schedule`,
//! `route`, `trunk`), che non si compila per il browser; un test del server
//! li confronta. Il controllo finale resta del server: qui si leggono i
//! campi per mostrare l'errore accanto al campo mentre si scrive.

use crate::server::{
    DateRange, DateSpec, Day, DestinationType, INVALID_MAX_CHANNELS, InboundRule,
    OutboundConditions, OutboundRule, RuleDestination, ScheduleRule, TariffLine, TimeRange,
    TrunkGroup, TrunkStrategy, WeekdaySpec,
};
use std::ops::RangeInclusive;

/// Esito della lettura di un campo: il valore o il messaggio da mostrare.
pub type ParseResult<T> = Result<T, &'static str>;

/// Ordinali ammessi di un giorno della settimana («2lun», «-1ven»), zero
/// escluso.
pub const ORDINAL_RANGE: RangeInclusive<i8> = -5..=5;
/// Giorni del mese ammessi (negativi dalla fine), zero escluso.
pub const MONTHDAY_RANGE: RangeInclusive<i8> = -31..=31;
/// Distanza ammessa dalla Pasqua, in giorni.
pub const EASTER_OFFSET_RANGE: RangeInclusive<i16> = -100..=100;
/// Massimo di regole di una rotta.
pub const MAX_RULES: usize = 100;
/// Massimo di trunk di un gruppo.
pub const MAX_GROUP_TRUNKS: usize = 20;
/// Importo massimo di una riga del listino, in decimillesimi (1000 unità).
pub const MAX_TARIFF_AMOUNT: u32 = 10_000_000;
/// Limite di chiamate contemporanee ammesso per un trunk.
pub const MAX_CHANNELS_RANGE: RangeInclusive<u32> = 1..=1000;
/// Decimillesimi in un'unità della valuta.
const AMOUNT_UNIT: u32 = 10_000;

pub const INVALID_TIMES: &str = "Fasce non valide: HH:MM-HH:MM separate da virgole o spazi, per esempio 09:00-13:00, 14:00-18:00 (inizio e fine diversi)";
pub const INVALID_WEEKDAYS: &str = "Giorni non validi: lun, mar, mer, gio, ven, sab, dom, anche come intervallo (lun-ven) o con l'ordinale nel mese (2lun = secondo lunedì, -1ven = ultimo venerdì, da -5 a 5)";
pub const INVALID_MONTHDAYS: &str =
    "Giorni del mese non validi: numeri da 1 a 31, o negativi dalla fine (-1 = ultimo giorno)";
pub const INVALID_MONTHS: &str =
    "Mesi non validi: numeri da 1 a 12 o abbreviazioni (gen, feb, mar, …, dic)";
pub const INVALID_DATE: &str = "Data non valida: GG/MM (ogni anno) oppure GG/MM/AAAA";
pub const INVALID_DATE_RANGE: &str = "Intervallo non valido: due date GG/MM oppure due date GG/MM/AAAA, la prima non dopo la seconda";
pub const INVALID_EASTER: &str =
    "Distanze non valide: giorni da -100 a 100 (0 = Pasqua, 1 = Pasquetta)";
pub const INVALID_AMOUNT: &str =
    "Importo non valido: da 0 a 1000, con al massimo quattro decimali (per esempio 0,0150)";
pub const INVALID_PREFIXES: &str =
    "Prefissi non validi: solo cifre, separati da virgole (per esempio 39, 3)";

/// Abbreviazioni italiane dei giorni, da lunedì.
const DAY_SHORT: [&str; 7] = ["lun", "mar", "mer", "gio", "ven", "sab", "dom"];
const DAY_LABEL: [&str; 7] = [
    "lunedì",
    "martedì",
    "mercoledì",
    "giovedì",
    "venerdì",
    "sabato",
    "domenica",
];
/// Abbreviazioni italiane dei mesi, da gennaio.
const MONTH_SHORT: [&str; 12] = [
    "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
];

fn day_index(day: Day) -> usize {
    match day {
        Day::Mon => 0,
        Day::Tue => 1,
        Day::Wed => 2,
        Day::Thu => 3,
        Day::Fri => 4,
        Day::Sat => 5,
        Day::Sun => 6,
    }
}

/// "lun", "mar", …
pub fn day_short(day: Day) -> &'static str {
    DAY_SHORT[day_index(day)]
}

/// "lunedì", "martedì", …
pub fn day_label(day: Day) -> &'static str {
    DAY_LABEL[day_index(day)]
}

/// "gen", "feb", … (`None` fuori da 1–12).
pub fn month_short(month: u8) -> Option<&'static str> {
    MONTH_SHORT.get(usize::from(month).checked_sub(1)?).copied()
}

/// Elementi di un campo separati da virgole o spazi, senza i vuoti; una
/// virgola finale o doppia è un errore (`None`).
fn items(text: &str) -> Option<Vec<&str>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        out.extend(part.split_whitespace());
    }
    Some(out)
}

/// Minuti di un `HH:MM` valido (00:00–23:59).
fn hhmm(value: &str) -> Option<u16> {
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let hour: u16 = value.get(0..2)?.parse().ok()?;
    let minute: u16 = value.get(3..5)?.parse().ok()?;
    (bytes[..2].iter().chain(&bytes[3..]).all(u8::is_ascii_digit) && hour < 24 && minute < 60)
        .then_some(hour * 60 + minute)
}

/// Fasce `HH:MM-HH:MM` separate da virgole o spazi (anche con il trattino
/// lungo).
pub fn parse_times(text: &str) -> ParseResult<Vec<TimeRange>> {
    items(text)
        .ok_or(INVALID_TIMES)?
        .into_iter()
        .map(|item| {
            let item = item.replace('–', "-");
            let (start, end) = item.split_once('-').ok_or(INVALID_TIMES)?;
            match (hhmm(start), hhmm(end)) {
                (Some(a), Some(b)) if a != b => Ok(TimeRange {
                    start: start.to_string(),
                    end: end.to_string(),
                }),
                _ => Err(INVALID_TIMES),
            }
        })
        .collect()
}

/// Testo del campo delle fasce: "09:00-13:00, 14:00-18:00".
pub fn format_times(ranges: &[TimeRange]) -> String {
    join(
        ranges
            .iter()
            .map(|range| format!("{}-{}", range.start, range.end)),
    )
}

/// Fasce come si leggono: "09:00–13:00, 14:00–18:00".
pub fn times_label(ranges: &[TimeRange]) -> String {
    join(
        ranges
            .iter()
            .map(|range| format!("{}–{}", range.start, range.end)),
    )
}

fn join(values: impl Iterator<Item = String>) -> String {
    values.collect::<Vec<_>>().join(", ")
}

fn day_from_short(text: &str) -> Option<Day> {
    let text = text.to_lowercase();
    Day::ALL.into_iter().find(|day| day_short(*day) == text)
}

/// Giorni della settimana: abbreviazioni (`lun`), intervalli (`lun-ven`) e
/// ordinali nel mese (`2lun`, `-1ven`).
pub fn parse_weekdays(text: &str) -> ParseResult<Vec<WeekdaySpec>> {
    let mut out = Vec::new();
    for item in items(text).ok_or(INVALID_WEEKDAYS)? {
        // Un intervallo ha lettere ai due lati del trattino.
        if let Some((from, to)) = item.split_once('-')
            && !from.is_empty()
        {
            let (Some(from), Some(to)) = (day_from_short(from), day_from_short(to)) else {
                return Err(INVALID_WEEKDAYS);
            };
            let (from, to) = (day_index(from), day_index(to));
            if from > to {
                return Err(INVALID_WEEKDAYS);
            }
            out.extend(Day::ALL[from..=to].iter().map(|day| WeekdaySpec {
                ordinal: None,
                day: *day,
            }));
            continue;
        }
        let split = item
            .char_indices()
            .find(|(_, c)| c.is_alphabetic())
            .map(|(at, _)| at)
            .ok_or(INVALID_WEEKDAYS)?;
        let (ordinal, day) = item.split_at(split);
        let day = day_from_short(day).ok_or(INVALID_WEEKDAYS)?;
        let ordinal = match ordinal {
            "" => None,
            text => {
                let value: i8 = text.parse().map_err(|_| INVALID_WEEKDAYS)?;
                if value == 0 || !ORDINAL_RANGE.contains(&value) {
                    return Err(INVALID_WEEKDAYS);
                }
                Some(value)
            }
        };
        out.push(WeekdaySpec { ordinal, day });
    }
    Ok(out)
}

/// Testo del campo dei giorni: "2lun, -1ven, sab".
pub fn format_weekdays(days: &[WeekdaySpec]) -> String {
    join(days.iter().map(|spec| match spec.ordinal {
        Some(ordinal) => format!("{ordinal}{}", day_short(spec.day)),
        None => day_short(spec.day).to_string(),
    }))
}

/// Un giorno della settimana come si legge: "sabato", "2° lunedì del
/// mese", "ultimo venerdì del mese", "2° venerdì dalla fine del mese".
pub fn weekday_label(spec: WeekdaySpec) -> String {
    match spec.ordinal {
        None => day_short(spec.day).to_string(),
        Some(-1) => format!("ultimo {} del mese", day_label(spec.day)),
        Some(ordinal) if ordinal < 0 => format!(
            "{}° {} dalla fine del mese",
            -i16::from(ordinal),
            day_label(spec.day)
        ),
        Some(ordinal) => format!("{ordinal}° {} del mese", day_label(spec.day)),
    }
}

fn parse_numbers<T: std::str::FromStr + Copy>(
    text: &str,
    valid: impl Fn(T) -> bool,
    message: &'static str,
) -> ParseResult<Vec<T>> {
    items(text)
        .ok_or(message)?
        .into_iter()
        .map(|item| {
            item.parse::<T>()
                .ok()
                .filter(|value| valid(*value))
                .ok_or(message)
        })
        .collect()
}

/// Giorni del mese: "1, 15, -1".
pub fn parse_monthdays(text: &str) -> ParseResult<Vec<i8>> {
    parse_numbers(
        text,
        |day: i8| day != 0 && MONTHDAY_RANGE.contains(&day),
        INVALID_MONTHDAYS,
    )
}

/// Testo del campo dei giorni del mese.
pub fn format_numbers<T: ToString>(values: &[T]) -> String {
    join(values.iter().map(ToString::to_string))
}

/// Mesi: numeri (1–12) o abbreviazioni ("lug, ago").
pub fn parse_months(text: &str) -> ParseResult<Vec<u8>> {
    items(text)
        .ok_or(INVALID_MONTHS)?
        .into_iter()
        .map(|item| {
            if let Ok(month) = item.parse::<u8>() {
                return (1..=12).contains(&month).then_some(month);
            }
            let item = item.to_lowercase();
            MONTH_SHORT
                .iter()
                .position(|short| *short == item)
                .and_then(|index| u8::try_from(index + 1).ok())
        })
        .map(|month| month.ok_or(INVALID_MONTHS))
        .collect()
}

/// Testo del campo dei mesi, con le abbreviazioni: "lug, ago".
pub fn format_months(months: &[u8]) -> String {
    join(months.iter().map(|month| {
        month_short(*month)
            .map(str::to_string)
            .unwrap_or_else(|| month.to_string())
    }))
}

/// Distanze dalla Pasqua in giorni: "0, 1".
pub fn parse_easter_offsets(text: &str) -> ParseResult<Vec<i16>> {
    parse_numbers(
        text,
        |offset: i16| EASTER_OFFSET_RANGE.contains(&offset),
        INVALID_EASTER,
    )
}

/// "Pasqua", "Pasquetta", "2 giorni prima di Pasqua", "49 giorni dopo
/// Pasqua".
pub fn easter_label(offset: i16) -> String {
    match offset {
        0 => "Pasqua".to_string(),
        1 => "Pasquetta".to_string(),
        -1 => "il giorno prima di Pasqua".to_string(),
        offset if offset < 0 => format!("{} giorni prima di Pasqua", -offset),
        offset => format!("{offset} giorni dopo Pasqua"),
    }
}

/// Giorni di un mese (29 per febbraio senza anno: il 29 febbraio ogni anno
/// in cui c'è).
fn days_in_month(month: u8, year: Option<i16>) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 => match year {
            Some(year) if !(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)) => 28,
            _ => 29,
        },
        _ => 31,
    }
}

/// Data `GG/MM` (ogni anno) o `GG/MM/AAAA`, esistente.
pub fn parse_date(text: &str) -> ParseResult<DateSpec> {
    let parts: Vec<&str> = text.trim().split('/').collect();
    let number = |part: &str| -> ParseResult<u16> {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(INVALID_DATE);
        }
        part.parse().map_err(|_| INVALID_DATE)
    };
    let (day, month, year) = match parts.as_slice() {
        [day, month] => (number(day)?, number(month)?, None),
        [day, month, year] if year.len() == 4 => {
            (number(day)?, number(month)?, Some(number(year)?))
        }
        _ => return Err(INVALID_DATE),
    };
    let year = match year {
        Some(year) => Some(
            i16::try_from(year)
                .ok()
                .filter(|year| *year >= 1)
                .ok_or(INVALID_DATE)?,
        ),
        None => None,
    };
    let month = u8::try_from(month)
        .ok()
        .filter(|month| (1..=12).contains(month))
        .ok_or(INVALID_DATE)?;
    let day = u8::try_from(day)
        .ok()
        .filter(|day| *day >= 1 && *day <= days_in_month(month, year))
        .ok_or(INVALID_DATE)?;
    Ok(DateSpec { year, month, day })
}

/// "25/12" o "10/08/2027".
pub fn format_date(date: &DateSpec) -> String {
    match date.year {
        Some(year) => format!("{:02}/{:02}/{year}", date.day, date.month),
        None => format!("{:02}/{:02}", date.day, date.month),
    }
}

/// Date separate da virgole.
pub fn parse_dates(text: &str) -> ParseResult<Vec<DateSpec>> {
    items(text)
        .ok_or(INVALID_DATE)?
        .into_iter()
        .map(parse_date)
        .collect()
}

/// Testo del campo delle date.
pub fn format_dates(dates: &[DateSpec]) -> String {
    join(dates.iter().map(format_date))
}

/// Intervallo di date dai due campi "dal" e "al": tutti e due vuoti, nessun
/// intervallo; tutti e due con l'anno o tutti e due senza, il primo non dopo
/// il secondo (senza anno può passare la fine dell'anno).
pub fn parse_date_range(from: &str, to: &str) -> ParseResult<Option<DateRange>> {
    match (from.trim().is_empty(), to.trim().is_empty()) {
        (true, true) => return Ok(None),
        (false, false) => {}
        _ => return Err(INVALID_DATE_RANGE),
    }
    let from = parse_date(from).map_err(|_| INVALID_DATE_RANGE)?;
    let to = parse_date(to).map_err(|_| INVALID_DATE_RANGE)?;
    match (from.year, to.year) {
        (Some(a), Some(b)) if (a, from.month, from.day) > (b, to.month, to.day) => {
            Err(INVALID_DATE_RANGE)
        }
        (Some(_), None) | (None, Some(_)) => Err(INVALID_DATE_RANGE),
        _ => Ok(Some(DateRange { from, to })),
    }
}

/// Campi di testo di una regola dell'orario, come li mostra l'editor (web e
/// TUI). Ogni campo porta il nome del campo della regola che legge
/// (`SCHEDULE_RULE_FIELDS`); l'intervallo di date ha due campi.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct RuleDraft {
    pub exclude: bool,
    pub times: String,
    pub weekdays: String,
    pub monthdays: String,
    pub months: String,
    pub date_from: String,
    pub date_to: String,
    pub dates: String,
    pub easter_offsets: String,
    /// Vuoto: nessun orario richiamato.
    pub schedule_ref: String,
}

impl RuleDraft {
    pub fn from_rule(rule: &ScheduleRule) -> Self {
        Self {
            exclude: rule.exclude,
            times: format_times(&rule.times),
            weekdays: format_weekdays(&rule.weekdays),
            monthdays: format_numbers(&rule.monthdays),
            months: format_months(&rule.months),
            date_from: rule
                .date_range
                .map(|range| format_date(&range.from))
                .unwrap_or_default(),
            date_to: rule
                .date_range
                .map(|range| format_date(&range.to))
                .unwrap_or_default(),
            dates: format_dates(&rule.dates),
            easter_offsets: format_numbers(&rule.easter_offsets),
            schedule_ref: rule.schedule_ref.clone().unwrap_or_default(),
        }
    }

    /// La regola, o il primo campo che non si legge con il suo messaggio
    /// (il campo è il nome di `SCHEDULE_RULE_FIELDS`).
    pub fn to_rule(&self) -> Result<ScheduleRule, (&'static str, &'static str)> {
        let at = |field: &'static str| move |message: &'static str| (field, message);
        let schedule_ref = self.schedule_ref.trim();
        Ok(ScheduleRule {
            exclude: self.exclude,
            times: parse_times(&self.times).map_err(at("times"))?,
            weekdays: parse_weekdays(&self.weekdays).map_err(at("weekdays"))?,
            monthdays: parse_monthdays(&self.monthdays).map_err(at("monthdays"))?,
            months: parse_months(&self.months).map_err(at("months"))?,
            date_range: parse_date_range(&self.date_from, &self.date_to)
                .map_err(at("date_range"))?,
            dates: parse_dates(&self.dates).map_err(at("dates"))?,
            easter_offsets: parse_easter_offsets(&self.easter_offsets)
                .map_err(at("easter_offsets"))?,
            schedule_ref: (!schedule_ref.is_empty()).then(|| schedule_ref.to_string()),
        })
    }
}

/// Una regola dell'orario a parole, le parti separate da «·»: "lun, mar,
/// mer, gio, ven · 09:00–13:00", "Tranne: il 25/12", "Sempre" se nessun
/// campo limita.
pub fn schedule_rule_sentence(rule: &ScheduleRule) -> String {
    let mut parts = Vec::new();
    if !rule.weekdays.is_empty() {
        parts.push(join(rule.weekdays.iter().map(|spec| weekday_label(*spec))));
    }
    if !rule.monthdays.is_empty() {
        let days = join(rule.monthdays.iter().map(|day| match day {
            -1 => "ultimo".to_string(),
            day if *day < 0 => format!("{}° dalla fine", -i16::from(*day)),
            day => day.to_string(),
        }));
        let noun = if rule.monthdays.len() == 1 {
            "giorno"
        } else {
            "giorni"
        };
        parts.push(format!("{noun} {days} del mese"));
    }
    if !rule.months.is_empty() {
        parts.push(format!("mesi {}", format_months(&rule.months)));
    }
    if let Some(range) = rule.date_range {
        parts.push(format!(
            "dal {} al {}",
            format_date(&range.from),
            format_date(&range.to)
        ));
    }
    if !rule.dates.is_empty() {
        parts.push(format!("il {}", format_dates(&rule.dates)));
    }
    if !rule.easter_offsets.is_empty() {
        parts.push(join(
            rule.easter_offsets
                .iter()
                .map(|offset| easter_label(*offset)),
        ));
    }
    if let Some(name) = &rule.schedule_ref {
        parts.push(format!("quando vale l'orario {name}"));
    }
    if !rule.times.is_empty() {
        parts.push(times_label(&rule.times));
    }
    let body = if parts.is_empty() {
        "Sempre".to_string()
    } else {
        parts.join(" · ")
    };
    if rule.exclude {
        format!("Tranne: {}", lowercase_first(&body))
    } else {
        body
    }
}

fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "In ordine", "Per costo".
pub fn strategy_label(strategy: TrunkStrategy) -> &'static str {
    match strategy {
        TrunkStrategy::Ordered => "In ordine",
        TrunkStrategy::Cost => "Per costo",
    }
}

/// Spiegazione della strategia per chi sceglie.
pub fn strategy_description(strategy: TrunkStrategy) -> &'static str {
    match strategy {
        TrunkStrategy::Ordered => {
            "Prova i trunk nell'ordine dell'elenco: il successivo solo se il precedente non può portare la chiamata (non disponibile, congestionato o al limite di canali)."
        }
        TrunkStrategy::Cost => {
            "Prova prima il trunk più economico per il numero composto secondo il listino di ogni trunk (prezzo al minuto, poi scatto, poi ordine dell'elenco); un trunk senza listino costa 0."
        }
    }
}

/// Destinazione di una regola in entrata a parole: "Interno 100", "Coda
/// 600" (il tipo sconosciuto così com'è).
pub fn destination_text(kind: &str, number: &str) -> String {
    match DestinationType::from_value(kind) {
        Some(kind) if number.is_empty() => kind.label().to_string(),
        Some(kind) => format!("{} {number}", kind.label()),
        None => format!("{kind} {number}"),
    }
}

/// "Se vale ufficio → Coda 600".
pub fn inbound_rule_sentence(rule: &InboundRule) -> String {
    format!(
        "Se vale {} → {}",
        rule.schedule,
        destination_text(&rule.destination.kind, &rule.destination.number)
    )
}

/// Gruppo di trunk a parole: "a, b (per costo)".
pub fn group_text(trunks: &[String], strategy: TrunkStrategy) -> String {
    let trunks = if trunks.is_empty() {
        "nessun trunk".to_string()
    } else {
        trunks.join(", ")
    };
    format!("{trunks} ({})", lowercase_first(strategy_label(strategy)))
}

/// "Se vale ufficio, classe italia, prefisso 3 → a, b (per costo)";
/// senza condizioni "Sempre → …".
pub fn outbound_rule_sentence(rule: &OutboundRule) -> String {
    let conditions = &rule.conditions;
    let mut parts = Vec::new();
    if let Some(schedule) = &conditions.schedule {
        parts.push(format!("vale {schedule}"));
    }
    let listed = |values: &[String], one: &str, many: &str| {
        let noun = if values.len() == 1 { one } else { many };
        format!("{noun} {}", values.join(", "))
    };
    if !conditions.classes.is_empty() {
        parts.push(listed(&conditions.classes, "classe", "classi"));
    }
    if !conditions.extensions.is_empty() {
        parts.push(listed(&conditions.extensions, "interno", "interni"));
    }
    if !conditions.prefixes.is_empty() {
        parts.push(listed(&conditions.prefixes, "prefisso", "prefissi"));
    }
    let when = if parts.is_empty() {
        "Sempre".to_string()
    } else {
        format!("Se {}", parts.join(", "))
    };
    format!(
        "{when} → {}",
        group_text(&rule.group.trunks, rule.group.strategy)
    )
}

/// Importo in decimillesimi come si scrive: "0,0150".
pub fn format_amount(amount: u32) -> String {
    format!("{},{:04}", amount / AMOUNT_UNIT, amount % AMOUNT_UNIT)
}

/// Importo scritto con la virgola o il punto, al massimo quattro decimali,
/// da 0 a [`MAX_TARIFF_AMOUNT`] decimillesimi.
pub fn parse_amount(text: &str) -> ParseResult<u32> {
    let text = text.trim().replace(',', ".");
    let (units, decimals) = text.split_once('.').unwrap_or((&text, ""));
    let digits = |part: &str| part.chars().all(|c| c.is_ascii_digit());
    if units.is_empty() || !digits(units) || !digits(decimals) || decimals.len() > 4 {
        return Err(INVALID_AMOUNT);
    }
    let units: u32 = units.parse().map_err(|_| INVALID_AMOUNT)?;
    let decimals: u32 = format!("{decimals:0<4}")
        .parse()
        .map_err(|_| INVALID_AMOUNT)?;
    units
        .checked_mul(AMOUNT_UNIT)
        .and_then(|amount| amount.checked_add(decimals))
        .filter(|amount| *amount <= MAX_TARIFF_AMOUNT)
        .ok_or(INVALID_AMOUNT)
}

/// Limite di chiamate contemporanee: vuoto nessuno, altrimenti 1–1000.
pub fn parse_max_channels(text: &str) -> ParseResult<Option<u32>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<u32>()
        .ok()
        .filter(|limit| MAX_CHANNELS_RANGE.contains(limit))
        .map(Some)
        .ok_or(INVALID_MAX_CHANNELS)
}

/// Prefissi di sole cifre separati da virgole o spazi.
pub fn parse_prefixes(text: &str) -> ParseResult<Vec<String>> {
    items(text)
        .ok_or(INVALID_PREFIXES)?
        .into_iter()
        .map(|item| {
            item.chars()
                .all(|c| c.is_ascii_digit())
                .then(|| item.to_string())
                .ok_or(INVALID_PREFIXES)
        })
        .collect()
}

/// Nomi separati da virgole o spazi (classi, interni, trunk), senza vuoti.
pub fn parse_names(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// JSON di un elenco (regole, righe del listino) per il campo nascosto di
/// un modulo; vuoto se non si serializza (non succede con questi tipi).
pub fn to_json<T: serde::Serialize>(values: &[T]) -> String {
    serde_json::to_string(values).unwrap_or_default()
}

/// Testi di un campo di testo di un editor (web e TUI): nome del campo,
/// etichetta, esempio e spiegazione breve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldText {
    pub field: &'static str,
    pub label: &'static str,
    pub example: &'static str,
    pub hint: &'static str,
}

/// Campi di testo di una regola dell'orario, con i nomi di [`RuleDraft`]
/// (`date_from` e `date_to` sono i due estremi di `date_range`).
pub const RULE_FIELD_TEXTS: [FieldText; 8] = [
    FieldText {
        field: "times",
        label: "Fasce orarie",
        example: "09:00-13:00, 14:00-18:00",
        hint: "HH:MM-HH:MM; una fascia come 22:00-02:00 passa la mezzanotte.",
    },
    FieldText {
        field: "weekdays",
        label: "Giorni della settimana",
        example: "lun-ven",
        hint: "lun … dom, intervalli (lun-ven), 2lun = secondo lunedì, -1ven = ultimo venerdì.",
    },
    FieldText {
        field: "monthdays",
        label: "Giorni del mese",
        example: "1, 15, -1",
        hint: "Da 1 a 31; -1 è l'ultimo giorno del mese.",
    },
    FieldText {
        field: "months",
        label: "Mesi",
        example: "lug, ago",
        hint: "Numeri o abbreviazioni: gen, feb, … dic.",
    },
    FieldText {
        field: "date_from",
        label: "Dal",
        example: "01/07",
        hint: "Intervallo di date compreso: GG/MM ogni anno oppure GG/MM/AAAA una volta.",
    },
    FieldText {
        field: "date_to",
        label: "Al",
        example: "31/08",
        hint: "Fine dell'intervallo, compresa, nella stessa forma dell'inizio.",
    },
    FieldText {
        field: "dates",
        label: "Date",
        example: "25/12",
        hint: "Date singole: senza anno ogni anno.",
    },
    FieldText {
        field: "easter_offsets",
        label: "Distanza dalla Pasqua",
        example: "0, 1",
        hint: "Giorni: 0 = Pasqua, 1 = Pasquetta, -2 = Venerdì santo.",
    },
];

/// Spiegazione dell'orario richiamato da una regola.
pub const SCHEDULE_REF_HINT: &str =
    "Deve valere anche quest'altro orario, per esempio «tranne festività» con l'esclusione.";

/// Campi di testo delle condizioni di una regola in uscita.
pub const CONDITION_FIELD_TEXTS: [FieldText; 3] = [
    FieldText {
        field: "classes",
        label: "Classi di servizio di chi chiama",
        example: "italia",
        hint: "Nomi separati da virgole: basta una delle classi.",
    },
    FieldText {
        field: "extensions",
        label: "Interni che chiamano",
        example: "100, 101",
        hint: "Numeri separati da virgole: basta uno degli interni.",
    },
    FieldText {
        field: "prefixes",
        label: "Prefissi del numero composto",
        example: "3, 00",
        hint: "Solo cifre, separati da virgole: basta uno dei prefissi.",
    },
];

/// Perché un gruppo di trunk non si può salvare (vuoto, oltre
/// [`MAX_GROUP_TRUNKS`] o con un trunk ripetuto); `None` se va bene.
pub fn group_error(trunks: &[String]) -> Option<String> {
    let mut names = trunks.to_vec();
    names.sort();
    names.dedup();
    let valid =
        !trunks.is_empty() && trunks.len() <= MAX_GROUP_TRUNKS && names.len() == trunks.len();
    (!valid).then(|| format!("Il gruppo vuole da 1 a {MAX_GROUP_TRUNKS} trunk diversi."))
}

pub const INVALID_TARIFF_PREFIX: &str =
    "Prefisso non valido: solo cifre, diverso da quelli delle altre righe";

/// Una riga del listino come si scrive: prefisso e importi in unità della
/// valuta (vedi [`parse_amount`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct TariffDraft {
    pub prefix: String,
    pub per_minute: String,
    pub setup: String,
}

impl TariffDraft {
    pub fn from_line(line: &TariffLine) -> Self {
        Self {
            prefix: line.prefix.clone(),
            per_minute: format_amount(line.per_minute),
            setup: format_amount(line.setup),
        }
    }
}

/// Le righe del listino scritte, o il primo messaggio d'errore: prefissi di
/// sole cifre e senza ripetizioni, importi leggibili.
pub fn parse_tariff(rows: &[TariffDraft]) -> ParseResult<Vec<TariffLine>> {
    let mut lines: Vec<TariffLine> = Vec::with_capacity(rows.len());
    for row in rows {
        let prefix = row.prefix.trim().to_string();
        if prefix.is_empty()
            || !prefix.chars().all(|c| c.is_ascii_digit())
            || lines.iter().any(|line| line.prefix == prefix)
        {
            return Err(INVALID_TARIFF_PREFIX);
        }
        lines.push(TariffLine {
            prefix,
            per_minute: parse_amount(&row.per_minute)?,
            setup: parse_amount(&row.setup)?,
        });
    }
    Ok(lines)
}

/// Prima della frase di una regola nell'editor: "Si legge: …".
pub const RULE_SENTENCE_LABEL: &str = "Si legge: ";
/// Al posto della frase, se un campo della regola non si legge.
pub const FIX_RULE_FIELDS: &str = "Correggi i campi segnati per leggere la regola.";
/// Al posto della frase di una regola in entrata incompleta.
pub const INBOUND_RULE_INCOMPLETE: &str = "Scegli un orario e una destinazione.";
/// Scelta dell'orario di una regola in uscita senza orario.
pub const ANY_SCHEDULE: &str = "Qualsiasi momento";
/// Scelta dell'orario richiamato da una regola dell'orario: nessuno.
pub const NO_SCHEDULE_REF: &str = "Nessuno";
pub const SCHEDULE_REF_LABEL: &str = "Orario richiamato";
/// L'esclusione di una regola dell'orario.
pub const EXCLUDE_LABEL: &str = "Esclusione: quando vale, l'orario non vale";
pub const NO_SCHEDULE_RULES: &str = "Nessuna regola: l'orario non vale mai.";
pub const NO_OUTBOUND_RULES: &str = "Nessuna regola: le chiamate escono dal gruppo «altrimenti».";
pub const NO_TARIFF: &str = "Nessun listino: le chiamate di questo trunk costano 0.";
pub const NO_LIMIT: &str = "Nessun limite";
/// Spiegazione dell'anteprima di un orario.
pub const PREVIEW_DESCRIPTION: &str = "Quando vale l'orario salvato, nel fuso orario del tenant.";

/// "Altrimenti → Interno 100": la destinazione «altrimenti» di una rotta in
/// entrata.
pub fn inbound_fallback_sentence(destination: &RuleDestination) -> String {
    format!(
        "Altrimenti → {}",
        destination_text(&destination.kind, &destination.number)
    )
}

/// Avvisi dei riferimenti spariti di una rotta: orari (la regola si salta)
/// e trunk (si tolgono dal gruppo); vuoto se non ce ne sono.
pub fn missing_references(schedules: &[String], trunks: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if !schedules.is_empty() {
        lines.push(format!(
            "{} {}: le regole che lo citano vengono saltate.",
            if schedules.len() == 1 {
                "Questo orario non esiste più:"
            } else {
                "Questi orari non esistono più:"
            },
            schedules.join(", ")
        ));
    }
    if !trunks.is_empty() {
        lines.push(format!(
            "{} {}: viene tolto dai gruppi, e una regola rimasta senza trunk viene saltata.",
            if trunks.len() == 1 {
                "Questo trunk non esiste più:"
            } else {
                "Questi trunk non esistono più:"
            },
            trunks.join(", ")
        ));
    }
    lines
}

/// Che cosa manca a una regola in entrata per salvarla: `"schedule"`
/// (nessun orario) o `"number"` (nessun numero della destinazione); `None`
/// se è completa. Il messaggio è [`INBOUND_RULE_INCOMPLETE`].
pub fn inbound_rule_gap(rule: &InboundRule) -> Option<&'static str> {
    if rule.schedule.trim().is_empty() {
        Some("schedule")
    } else if rule.destination.number.trim().is_empty()
        && rule.destination.kind != DestinationType::Hangup.value()
    {
        Some("number")
    } else {
        None
    }
}

/// Campi di testo di una regola in uscita, come li mostra l'editor (web e
/// TUI); il gruppo si sceglie a parte.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct OutboundRuleDraft {
    /// Vuoto: qualsiasi momento.
    pub schedule: String,
    pub classes: String,
    pub extensions: String,
    pub prefixes: String,
    pub group: TrunkGroup,
}

impl OutboundRuleDraft {
    pub fn from_rule(rule: &OutboundRule) -> Self {
        let conditions = &rule.conditions;
        Self {
            schedule: conditions.schedule.clone().unwrap_or_default(),
            classes: conditions.classes.join(", "),
            extensions: conditions.extensions.join(", "),
            prefixes: conditions.prefixes.join(", "),
            group: rule.group.clone(),
        }
    }

    /// La regola, o il primo campo che non va con il suo messaggio:
    /// `"prefixes"` ([`parse_prefixes`]) o `"group"` ([`group_error`]).
    pub fn to_rule(&self) -> Result<OutboundRule, (&'static str, String)> {
        let prefixes =
            parse_prefixes(&self.prefixes).map_err(|message| ("prefixes", message.to_string()))?;
        if let Some(message) = group_error(&self.group.trunks) {
            return Err(("group", message));
        }
        let schedule = self.schedule.trim();
        Ok(OutboundRule {
            conditions: OutboundConditions {
                schedule: (!schedule.is_empty()).then(|| schedule.to_string()),
                classes: parse_names(&self.classes),
                extensions: parse_names(&self.extensions),
                prefixes,
            },
            group: self.group.clone(),
        })
    }
}

/// Titoli e testi delle schede, gli stessi nella web e nella TUI.
pub const INBOUND_RULES_TITLE: &str = "Regole orarie";
pub const FALLBACK_GROUP_TITLE: &str = "Gruppo «altrimenti»";
pub const LIMIT_TITLE: &str = "Limite di chiamate";
pub const CONCURRENT_CALLS_LABEL: &str = "Chiamate contemporanee";
pub const NO_SCHEDULE_USERS: &str = "Nessuna rotta e nessun orario lo usano.";
pub const TIMEZONE_SAVED: &str = "Fuso orario salvato.";
