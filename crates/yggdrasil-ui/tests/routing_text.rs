//! Fase 2, pezzo 2 (Task 7): testi e conversioni condivisi fra pannello web
//! e TUI per orari, regole delle rotte e listini (`yggdrasil_ui::routing`).

use yggdrasil_ui::routing::{
    MAX_GROUP_TRUNKS, RuleDraft, TariffDraft, day_label, day_short, easter_label, format_amount,
    format_dates, format_months, format_times, format_weekdays, group_error, inbound_rule_sentence,
    outbound_rule_sentence, parse_amount, parse_date, parse_dates, parse_easter_offsets,
    parse_max_channels, parse_monthdays, parse_months, parse_prefixes, parse_tariff, parse_times,
    parse_weekdays, schedule_rule_sentence, strategy_description, strategy_label,
};
use yggdrasil_ui::server::{
    DateRange, DateSpec, Day, DestinationType, InboundRule, OutboundConditions, OutboundRule,
    RuleDestination, ScheduleRule, TimeRange, TrunkGroup, TrunkStrategy, WeekdaySpec,
};

fn range(start: &str, end: &str) -> TimeRange {
    TimeRange {
        start: start.to_string(),
        end: end.to_string(),
    }
}

fn date(day: u8, month: u8, year: Option<i16>) -> DateSpec {
    DateSpec { year, month, day }
}

#[test]
fn days_have_short_and_long_italian_labels() {
    assert_eq!(day_short(Day::Mon), "lun");
    assert_eq!(day_short(Day::Sun), "dom");
    assert_eq!(day_label(Day::Wed), "mercoledì");
    assert_eq!(day_label(Day::Fri), "venerdì");
}

#[test]
fn time_ranges_round_trip_and_reject_bad_values() {
    let ranges = parse_times("09:00-13:00, 14:00–18:00").unwrap();
    assert_eq!(
        ranges,
        vec![range("09:00", "13:00"), range("14:00", "18:00")]
    );
    assert_eq!(format_times(&ranges), "09:00-13:00, 14:00-18:00");
    // Anche separate da spazi, come gli altri campi.
    assert_eq!(parse_times("09:00-13:00 14:00-18:00").unwrap(), ranges);
    // A cavallo della mezzanotte è ammessa, vuota no.
    assert_eq!(
        parse_times("22:00-02:00").unwrap(),
        vec![range("22:00", "02:00")]
    );
    assert!(parse_times("").unwrap().is_empty());
    for bad in [
        "9-13",
        "09:00-09:00",
        "25:00-26:00",
        "09:00",
        "09:00-13:00,",
    ] {
        assert!(parse_times(bad).is_err(), "{bad}");
    }
}

#[test]
fn weekdays_accept_abbreviations_ranges_and_ordinals() {
    let days = parse_weekdays("lun-ven").unwrap();
    assert_eq!(days.len(), 5);
    assert_eq!(
        days[0],
        WeekdaySpec {
            ordinal: None,
            day: Day::Mon
        }
    );
    assert_eq!(days[4].day, Day::Fri);
    assert_eq!(
        parse_weekdays("2lun, -1ven sab").unwrap(),
        vec![
            WeekdaySpec {
                ordinal: Some(2),
                day: Day::Mon
            },
            WeekdaySpec {
                ordinal: Some(-1),
                day: Day::Fri
            },
            WeekdaySpec {
                ordinal: None,
                day: Day::Sat
            },
        ]
    );
    assert_eq!(
        format_weekdays(&parse_weekdays("2lun, -1ven, sab").unwrap()),
        "2lun, -1ven, sab"
    );
    for bad in ["lunedi", "0lun", "6lun", "ven-lun", "x"] {
        assert!(parse_weekdays(bad).is_err(), "{bad}");
    }
}

#[test]
fn monthdays_months_and_easter_offsets() {
    assert_eq!(parse_monthdays("1, 15, -1").unwrap(), vec![1, 15, -1]);
    assert!(parse_monthdays("0").is_err());
    assert!(parse_monthdays("32").is_err());
    assert_eq!(parse_months("7, ago, dic").unwrap(), vec![7, 8, 12]);
    assert_eq!(format_months(&[7, 8]), "lug, ago");
    assert!(parse_months("13").is_err());
    assert_eq!(parse_easter_offsets("0, 1, -2").unwrap(), vec![0, 1, -2]);
    assert!(parse_easter_offsets("101").is_err());
    assert_eq!(easter_label(0), "Pasqua");
    assert_eq!(easter_label(1), "Pasquetta");
    assert_eq!(easter_label(-2), "2 giorni prima di Pasqua");
    assert_eq!(easter_label(49), "49 giorni dopo Pasqua");
}

#[test]
fn dates_with_and_without_year() {
    assert_eq!(parse_date("25/12").unwrap(), date(25, 12, None));
    assert_eq!(parse_date("10/08/2027").unwrap(), date(10, 8, Some(2027)));
    assert_eq!(parse_date("29/02").unwrap(), date(29, 2, None));
    for bad in ["31/02", "29/02/2027", "1/13", "25-12", "aa/bb"] {
        assert!(parse_date(bad).is_err(), "{bad}");
    }
    let dates = parse_dates("25/12, 26/12, 10/08/2027").unwrap();
    assert_eq!(format_dates(&dates), "25/12, 26/12, 10/08/2027");
}

#[test]
fn a_rule_draft_round_trips_every_field() {
    let rule = ScheduleRule {
        exclude: true,
        times: vec![range("09:00", "13:00")],
        weekdays: vec![WeekdaySpec {
            ordinal: None,
            day: Day::Mon,
        }],
        monthdays: vec![-1],
        months: vec![7, 8],
        date_range: Some(DateRange {
            from: date(1, 7, None),
            to: date(31, 8, None),
        }),
        dates: vec![date(15, 8, None)],
        easter_offsets: vec![0, 1],
        schedule_ref: Some("festivita".to_string()),
    };
    let draft = RuleDraft::from_rule(&rule);
    assert_eq!(draft.times, "09:00-13:00");
    assert_eq!(draft.date_from, "01/07");
    assert_eq!(draft.to_rule(), Ok(rule));
    // Un estremo dell'intervallo senza l'altro è un errore del campo
    // `date_range`.
    let half = RuleDraft {
        date_from: "01/07".to_string(),
        ..RuleDraft::default()
    };
    assert_eq!(
        half.to_rule().map_err(|(field, _)| field),
        Err("date_range")
    );
    let bad = RuleDraft {
        times: "9-13".to_string(),
        ..RuleDraft::default()
    };
    assert_eq!(bad.to_rule().map_err(|(field, _)| field), Err("times"));
}

#[test]
fn schedule_rules_read_as_sentences() {
    let office = ScheduleRule {
        times: vec![range("09:00", "13:00"), range("14:00", "18:00")],
        weekdays: parse_weekdays("lun-ven").unwrap(),
        ..ScheduleRule::default()
    };
    assert_eq!(
        schedule_rule_sentence(&office),
        "lun, mar, mer, gio, ven · 09:00–13:00, 14:00–18:00"
    );
    let holidays = ScheduleRule {
        exclude: true,
        schedule_ref: Some("festivita".to_string()),
        ..ScheduleRule::default()
    };
    assert_eq!(
        schedule_rule_sentence(&holidays),
        "Tranne: quando vale l'orario festivita"
    );
    assert_eq!(schedule_rule_sentence(&ScheduleRule::default()), "Sempre");
    let mobile = ScheduleRule {
        weekdays: vec![WeekdaySpec {
            ordinal: Some(-1),
            day: Day::Fri,
        }],
        easter_offsets: vec![1],
        dates: vec![date(25, 12, None)],
        ..ScheduleRule::default()
    };
    assert_eq!(
        schedule_rule_sentence(&mobile),
        "ultimo venerdì del mese · il 25/12 · Pasquetta"
    );
}

#[test]
fn route_rules_read_as_sentences() {
    let inbound = InboundRule {
        schedule: "ufficio".to_string(),
        destination: RuleDestination::new(DestinationType::Queue, "600"),
    };
    assert_eq!(
        inbound_rule_sentence(&inbound),
        "Se vale ufficio → Coda 600"
    );
    let outbound = OutboundRule {
        conditions: OutboundConditions {
            schedule: Some("ufficio".to_string()),
            classes: vec!["italia".to_string()],
            extensions: Vec::new(),
            prefixes: vec!["3".to_string()],
        },
        group: TrunkGroup {
            trunks: vec!["a".to_string(), "b".to_string()],
            strategy: TrunkStrategy::Cost,
        },
    };
    assert_eq!(
        outbound_rule_sentence(&outbound),
        "Se vale ufficio, classe italia, prefisso 3 → a, b (per costo)"
    );
    let always = OutboundRule {
        group: TrunkGroup {
            trunks: vec!["a".to_string()],
            strategy: TrunkStrategy::Ordered,
        },
        ..OutboundRule::default()
    };
    assert_eq!(outbound_rule_sentence(&always), "Sempre → a (in ordine)");
    assert_eq!(strategy_label(TrunkStrategy::Ordered), "In ordine");
    assert_eq!(strategy_label(TrunkStrategy::Cost), "Per costo");
    assert!(strategy_description(TrunkStrategy::Cost).contains("listino"));
}

#[test]
fn amounts_are_ten_thousandths() {
    assert_eq!(format_amount(150), "0,0150");
    assert_eq!(format_amount(12_345), "1,2345");
    assert_eq!(format_amount(0), "0,0000");
    assert_eq!(parse_amount("0,015"), Ok(150));
    assert_eq!(parse_amount("1.2345"), Ok(12_345));
    assert_eq!(parse_amount("2"), Ok(20_000));
    assert_eq!(parse_amount("1000"), Ok(10_000_000));
    for bad in ["", "0,00001", "1000,0001", "-1", "abc", "1,2,3"] {
        assert!(parse_amount(bad).is_err(), "{bad}");
    }
}

#[test]
fn limits_and_prefixes() {
    assert_eq!(parse_max_channels(""), Ok(None));
    assert_eq!(parse_max_channels(" 30 "), Ok(Some(30)));
    for bad in ["0", "1001", "x", "-3"] {
        assert!(parse_max_channels(bad).is_err(), "{bad}");
    }
    assert_eq!(
        parse_prefixes("39, 3 ,0039").unwrap(),
        vec!["39".to_string(), "3".to_string(), "0039".to_string()]
    );
    assert!(parse_prefixes("+39").is_err());
}

#[test]
fn groups_and_tariff_lines_are_checked_like_the_domain() {
    let names = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(group_error(&names(&["a", "b"])), None);
    let message = group_error(&[]).unwrap();
    assert_eq!(
        message,
        format!("Il gruppo vuole da 1 a {MAX_GROUP_TRUNKS} trunk diversi.")
    );
    assert_eq!(group_error(&names(&["a", "a"])), Some(message.clone()));
    let many: Vec<String> = (0..=MAX_GROUP_TRUNKS).map(|n| format!("t{n}")).collect();
    assert_eq!(group_error(&many), Some(message));
    let row = |prefix: &str, per_minute: &str, setup: &str| TariffDraft {
        prefix: prefix.to_string(),
        per_minute: per_minute.to_string(),
        setup: setup.to_string(),
    };
    let lines = parse_tariff(&[row("39", "0,015", "0"), row("393", "0,09", "0,01")]).unwrap();
    assert_eq!(lines[0].per_minute, 150);
    assert_eq!(lines[1].setup, 100);
    assert_eq!(
        parse_tariff(&[row("39", "1", "0"), row("39", "2", "0")]),
        Err(yggdrasil_ui::routing::INVALID_TARIFF_PREFIX)
    );
    assert!(parse_tariff(&[row("+39", "1", "0")]).is_err());
    assert!(parse_tariff(&[row("39", "x", "0")]).is_err());
    assert_eq!(
        parse_max_channels("0"),
        Err(yggdrasil_ui::server::INVALID_MAX_CHANNELS)
    );
}
