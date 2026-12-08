use crate::common;

use jiff::Zoned;
use jiff::civil::date;
use std::collections::HashMap;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::schedule::{
    DateRange, DateSpec, Day, Schedule, ScheduleRule, TimeRange, WeekdaySpec, create_schedule,
    delete_schedule, easter, find_schedule, italian_holidays, list_schedules, schedule_matches,
    schedules_using, update_schedule, validate_rules,
};
use yggdrasil_telephony::settings::{TenantSettings, get_settings, update_settings};

const ROME: &str = "Europe/Rome";

fn range(start: &str, end: &str) -> TimeRange {
    TimeRange {
        start: start.to_string(),
        end: end.to_string(),
    }
}

fn day(day: Day) -> WeekdaySpec {
    WeekdaySpec { ordinal: None, day }
}

fn spec(year: Option<i16>, month: u8, day: u8) -> DateSpec {
    DateSpec { year, month, day }
}

fn schedule(name: &str, rules: Vec<ScheduleRule>) -> Schedule {
    Schedule {
        name: name.to_string(),
        description: None,
        rules,
        created_at: mongodb::bson::DateTime::now(),
    }
}

fn map(schedules: Vec<Schedule>) -> HashMap<String, Schedule> {
    schedules.into_iter().map(|s| (s.name.clone(), s)).collect()
}

/// Ora locale di Roma.
fn at(year: i16, month: i8, d: i8, hour: i8, minute: i8) -> Zoned {
    date(year, month, d)
        .at(hour, minute, 0, 0)
        .in_tz(ROME)
        .unwrap()
}

/// Istante UTC visto da Roma (per i giorni del cambio d'ora).
fn utc(text: &str) -> Zoned {
    text.parse::<jiff::Timestamp>()
        .unwrap()
        .in_tz(ROME)
        .unwrap()
}

/// «Festività» + «Ufficio» lun–ven 09:00–13:00 e 14:00–18:00 tranne «Festività».
fn office() -> HashMap<String, Schedule> {
    let weekdays = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri]
        .into_iter()
        .map(day)
        .collect();
    map(vec![
        schedule("Festivita", italian_holidays()),
        schedule(
            "Ufficio",
            vec![
                ScheduleRule {
                    times: vec![range("09:00", "13:00"), range("14:00", "18:00")],
                    weekdays,
                    ..ScheduleRule::default()
                },
                ScheduleRule {
                    exclude: true,
                    schedule_ref: Some("Festivita".to_string()),
                    ..ScheduleRule::default()
                },
            ],
        ),
    ])
}

fn one(rule: ScheduleRule) -> HashMap<String, Schedule> {
    map(vec![schedule("s", vec![rule])])
}

#[test]
fn easter_dates() {
    assert_eq!(easter(2026), date(2026, 4, 5));
    assert_eq!(easter(2027), date(2027, 3, 28));
    assert_eq!(easter(2030), date(2030, 4, 21));
}

#[test]
fn italian_holidays_match() {
    let all = map(vec![schedule("f", italian_holidays())]);
    for (m, d) in [(10, 4), (4, 6), (12, 25), (4, 5), (1, 1), (8, 15)] {
        assert!(
            schedule_matches("f", &all, at(2026, m, d, 12, 0)),
            "{m}-{d}"
        );
    }
    assert!(!schedule_matches("f", &all, at(2026, 4, 7, 12, 0)));
    assert!(!schedule_matches("f", &all, at(2026, 11, 10, 12, 0)));
    // Il 4 ottobre è festa nazionale solo dal 2026.
    assert!(!schedule_matches("f", &all, at(2025, 10, 4, 12, 0)));
    assert!(schedule_matches("f", &all, at(2030, 10, 4, 12, 0)));
    validate_rules(&italian_holidays()).unwrap();
}

#[test]
fn office_hours_except_holidays() {
    let all = office();
    // Martedì 10 novembre 2026.
    assert!(schedule_matches("Ufficio", &all, at(2026, 11, 10, 10, 0)));
    assert!(!schedule_matches("Ufficio", &all, at(2026, 11, 10, 13, 30)));
    assert!(schedule_matches("Ufficio", &all, at(2026, 11, 10, 14, 0)));
    assert!(!schedule_matches("Ufficio", &all, at(2026, 11, 10, 18, 0)));
    // Sabato 14 novembre.
    assert!(!schedule_matches("Ufficio", &all, at(2026, 11, 14, 10, 0)));
    // Martedì 8 dicembre, Immacolata.
    assert!(!schedule_matches("Ufficio", &all, at(2026, 12, 8, 10, 0)));
    assert!(!schedule_matches("manca", &all, at(2026, 11, 10, 10, 0)));
}

#[test]
fn ordinal_weekday() {
    let all = one(ScheduleRule {
        weekdays: vec![WeekdaySpec {
            ordinal: Some(2),
            day: Day::Mon,
        }],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2026, 11, 9, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 11, 2, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 11, 16, 10, 0)));

    let last_friday = one(ScheduleRule {
        weekdays: vec![WeekdaySpec {
            ordinal: Some(-1),
            day: Day::Fri,
        }],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &last_friday, at(2026, 11, 27, 10, 0)));
    assert!(!schedule_matches(
        "s",
        &last_friday,
        at(2026, 11, 20, 10, 0)
    ));
}

#[test]
fn negative_monthday() {
    let all = one(ScheduleRule {
        monthdays: vec![-1],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2026, 2, 28, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 2, 27, 10, 0)));
    assert!(schedule_matches("s", &all, at(2028, 2, 29, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2028, 2, 28, 10, 0)));
}

#[test]
fn months_filter() {
    let all = one(ScheduleRule {
        months: vec![8],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2026, 8, 3, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 9, 3, 10, 0)));
}

#[test]
fn yearly_date_range() {
    let all = one(ScheduleRule {
        date_range: Some(DateRange {
            from: spec(None, 7, 1),
            to: spec(None, 8, 31),
        }),
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2027, 8, 15, 10, 0)));
    assert!(schedule_matches("s", &all, at(2026, 7, 1, 0, 0)));
    assert!(schedule_matches("s", &all, at(2026, 8, 31, 23, 59)));
    assert!(!schedule_matches("s", &all, at(2026, 9, 1, 0, 0)));

    // Intervallo a cavallo di fine anno.
    let winter = one(ScheduleRule {
        date_range: Some(DateRange {
            from: spec(None, 12, 20),
            to: spec(None, 1, 6),
        }),
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &winter, at(2026, 12, 31, 10, 0)));
    assert!(schedule_matches("s", &winter, at(2027, 1, 6, 10, 0)));
    assert!(!schedule_matches("s", &winter, at(2027, 1, 7, 10, 0)));
}

#[test]
fn dated_range_and_dates() {
    let all = one(ScheduleRule {
        date_range: Some(DateRange {
            from: spec(Some(2027), 8, 10),
            to: spec(Some(2027), 8, 20),
        }),
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2027, 8, 15, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2028, 8, 15, 10, 0)));

    let dated = one(ScheduleRule {
        dates: vec![spec(Some(2027), 6, 24)],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &dated, at(2027, 6, 24, 10, 0)));
    assert!(!schedule_matches("s", &dated, at(2028, 6, 24, 10, 0)));

    let yearly = one(ScheduleRule {
        dates: vec![spec(None, 6, 24)],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &yearly, at(2028, 6, 24, 10, 0)));
}

#[test]
fn easter_offsets_cross_year() {
    // 100 giorni prima della Pasqua 2027 (28 marzo) = 18 dicembre 2026.
    let all = one(ScheduleRule {
        easter_offsets: vec![-100],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2026, 12, 18, 10, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 12, 19, 10, 0)));
}

#[test]
fn overnight_range_split_on_two_days() {
    // Venerdì 22:00–02:00: copre venerdì sera e la notte fra venerdì e sabato.
    let all = one(ScheduleRule {
        times: vec![range("22:00", "02:00")],
        weekdays: vec![day(Day::Fri)],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &all, at(2026, 11, 13, 23, 0)));
    assert!(schedule_matches("s", &all, at(2026, 11, 14, 1, 59)));
    assert!(!schedule_matches("s", &all, at(2026, 11, 14, 2, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 11, 13, 1, 0)));
    assert!(!schedule_matches("s", &all, at(2026, 11, 14, 23, 0)));
}

#[test]
fn no_include_rule_never_matches() {
    let empty = map(vec![schedule("s", vec![])]);
    assert!(!schedule_matches("s", &empty, at(2026, 11, 10, 10, 0)));
    let only_exclude = one(ScheduleRule {
        exclude: true,
        months: vec![1],
        ..ScheduleRule::default()
    });
    assert!(!schedule_matches(
        "s",
        &only_exclude,
        at(2026, 11, 10, 10, 0)
    ));
}

#[test]
fn cyclic_map_does_not_loop() {
    let all = map(vec![
        schedule(
            "a",
            vec![ScheduleRule {
                schedule_ref: Some("b".into()),
                ..ScheduleRule::default()
            }],
        ),
        schedule(
            "b",
            vec![ScheduleRule {
                schedule_ref: Some("a".into()),
                ..ScheduleRule::default()
            }],
        ),
    ]);
    assert!(!schedule_matches("a", &all, at(2026, 11, 10, 10, 0)));
}

/// Un ciclo trovato durante la valutazione rende falso l'orario di partenza,
/// anche quando passa per un'esclusione (che altrimenti, non corrispondendo,
/// renderebbe vero l'orario).
#[test]
fn cycle_through_exclusion_is_false() {
    let all = map(vec![
        schedule(
            "a",
            vec![
                ScheduleRule::default(),
                ScheduleRule {
                    exclude: true,
                    schedule_ref: Some("b".into()),
                    ..ScheduleRule::default()
                },
            ],
        ),
        schedule(
            "b",
            vec![ScheduleRule {
                schedule_ref: Some("a".into()),
                ..ScheduleRule::default()
            }],
        ),
        schedule(
            "c",
            vec![ScheduleRule {
                schedule_ref: Some("a".into()),
                ..ScheduleRule::default()
            }],
        ),
    ]);
    for name in ["a", "b", "c"] {
        assert!(
            !schedule_matches(name, &all, at(2026, 11, 10, 10, 0)),
            "{name}"
        );
    }
}

#[test]
fn extreme_ordinal_does_not_overflow() {
    // Valore che la validazione rifiuta ma un documento modificato a mano può avere.
    let all = one(ScheduleRule {
        weekdays: vec![WeekdaySpec {
            ordinal: Some(i8::MIN),
            day: Day::Mon,
        }],
        ..ScheduleRule::default()
    });
    assert!(!schedule_matches("s", &all, at(2026, 11, 9, 10, 0)));
}

#[test]
fn overnight_tail_uses_previous_day_calendar() {
    let new_year_eve = one(ScheduleRule {
        times: vec![range("22:00", "02:00")],
        dates: vec![spec(None, 12, 31)],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches(
        "s",
        &new_year_eve,
        at(2026, 12, 31, 23, 0)
    ));
    assert!(schedule_matches("s", &new_year_eve, at(2027, 1, 1, 1, 0)));
    assert!(!schedule_matches(
        "s",
        &new_year_eve,
        at(2026, 12, 31, 1, 0)
    ));
    assert!(!schedule_matches("s", &new_year_eve, at(2027, 1, 1, 23, 0)));

    let month_end = one(ScheduleRule {
        times: vec![range("22:00", "02:00")],
        monthdays: vec![-1],
        ..ScheduleRule::default()
    });
    assert!(schedule_matches("s", &month_end, at(2026, 2, 28, 23, 0)));
    assert!(schedule_matches("s", &month_end, at(2026, 3, 1, 1, 0)));
    assert!(!schedule_matches("s", &month_end, at(2026, 2, 28, 1, 0)));
    assert!(!schedule_matches("s", &month_end, at(2026, 3, 1, 2, 0)));
}

/// Fascia notturna sabato 22:00–03:00 nelle notti del cambio d'ora.
#[test]
fn overnight_range_on_dst_change_days() {
    let all = one(ScheduleRule {
        times: vec![range("22:00", "03:00")],
        weekdays: vec![day(Day::Sat)],
        ..ScheduleRule::default()
    });
    // 28→29 marzo 2026: 01:59 CET e poi subito 03:00 CEST.
    assert!(schedule_matches("s", &all, utc("2026-03-28T21:00:00Z"))); // sab 22:00 CET
    assert!(schedule_matches("s", &all, utc("2026-03-29T00:59:00Z"))); // dom 01:59 CET
    assert!(!schedule_matches("s", &all, utc("2026-03-29T01:00:00Z"))); // dom 03:00 CEST
    // 24→25 ottobre 2026: l'ora 02:xx si ripete, tutte e due dentro.
    assert!(schedule_matches("s", &all, utc("2026-10-24T20:00:00Z"))); // sab 22:00 CEST
    assert!(schedule_matches("s", &all, utc("2026-10-25T00:30:00Z"))); // dom 02:30 CEST
    assert!(schedule_matches("s", &all, utc("2026-10-25T01:30:00Z"))); // dom 02:30 CET
    assert!(!schedule_matches("s", &all, utc("2026-10-25T02:00:00Z"))); // dom 03:00 CET
}

/// Review Focus 1: giorni del cambio d'ora in `Europe/Rome`.
#[test]
fn dst_change_days() {
    let night = one(ScheduleRule {
        times: vec![range("02:00", "03:00")],
        ..ScheduleRule::default()
    });
    let work = one(ScheduleRule {
        times: vec![range("08:00", "18:00")],
        ..ScheduleRule::default()
    });
    // 29 marzo 2026: dalle 02:00 CET si passa alle 03:00 CEST, l'ora 02:xx non esiste.
    assert!(!schedule_matches("s", &night, utc("2026-03-29T00:59:00Z"))); // 01:59 CET
    assert!(!schedule_matches("s", &night, utc("2026-03-29T01:00:00Z"))); // 03:00 CEST
    assert!(!schedule_matches("s", &night, utc("2026-03-29T01:30:00Z"))); // 03:30 CEST
    assert!(!schedule_matches("s", &work, utc("2026-03-29T05:59:00Z"))); // 07:59 CEST
    assert!(schedule_matches("s", &work, utc("2026-03-29T06:00:00Z"))); // 08:00 CEST
    assert!(schedule_matches("s", &work, utc("2026-03-29T15:59:00Z"))); // 17:59 CEST
    assert!(!schedule_matches("s", &work, utc("2026-03-29T16:00:00Z"))); // 18:00 CEST
    // 25 ottobre 2026: l'ora 02:xx si ripete, prima in CEST e poi in CET.
    assert!(!schedule_matches("s", &night, utc("2026-10-24T23:59:00Z"))); // 01:59 CEST
    assert!(schedule_matches("s", &night, utc("2026-10-25T00:30:00Z"))); // 02:30 CEST
    assert!(schedule_matches("s", &night, utc("2026-10-25T01:30:00Z"))); // 02:30 CET
    assert!(!schedule_matches("s", &night, utc("2026-10-25T02:00:00Z"))); // 03:00 CET
    assert!(!schedule_matches("s", &work, utc("2026-10-25T06:59:00Z"))); // 07:59 CET
    assert!(schedule_matches("s", &work, utc("2026-10-25T07:00:00Z"))); // 08:00 CET
    assert!(!schedule_matches("s", &work, utc("2026-10-25T17:00:00Z"))); // 18:00 CET
}

#[test]
fn validation_rejects_bad_fields() {
    let bad = [
        ScheduleRule {
            times: vec![range("9:00", "13:00")],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            times: vec![range("09:00", "24:30")],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            times: vec![range("10:00", "10:00")],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            times: vec![range("10:60", "11:00")],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            weekdays: vec![WeekdaySpec {
                ordinal: Some(0),
                day: Day::Mon,
            }],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            weekdays: vec![WeekdaySpec {
                ordinal: Some(6),
                day: Day::Mon,
            }],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            weekdays: vec![WeekdaySpec {
                ordinal: Some(-6),
                day: Day::Mon,
            }],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            monthdays: vec![0],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            monthdays: vec![32],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            monthdays: vec![-32],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            months: vec![0],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            months: vec![13],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            dates: vec![spec(Some(2026), 2, 29)],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            dates: vec![spec(None, 4, 31)],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            dates: vec![spec(None, 13, 1)],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            date_range: Some(DateRange {
                from: spec(Some(2027), 8, 20),
                to: spec(Some(2027), 8, 10),
            }),
            ..ScheduleRule::default()
        },
        ScheduleRule {
            date_range: Some(DateRange {
                from: spec(Some(2027), 8, 10),
                to: spec(None, 8, 20),
            }),
            ..ScheduleRule::default()
        },
        ScheduleRule {
            easter_offsets: vec![101],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            easter_offsets: vec![-101],
            ..ScheduleRule::default()
        },
        ScheduleRule {
            schedule_ref: Some("a-b".into()),
            ..ScheduleRule::default()
        },
    ];
    for rule in bad {
        assert!(
            matches!(
                validate_rules(std::slice::from_ref(&rule)),
                Err(TelephonyError::InvalidValue(_) | TelephonyError::InvalidIdentifier(_))
            ),
            "{rule:?}"
        );
    }
    let good = [
        ScheduleRule {
            times: vec![range("00:00", "23:59"), range("22:00", "00:00")],
            weekdays: vec![WeekdaySpec {
                ordinal: Some(-5),
                day: Day::Sun,
            }],
            monthdays: vec![-31, 31],
            months: vec![1, 12],
            dates: vec![spec(None, 2, 29), spec(Some(2028), 2, 29)],
            easter_offsets: vec![-100, 100],
            ..ScheduleRule::default()
        },
        ScheduleRule::default(),
    ];
    validate_rules(&good).unwrap();
}

#[test]
fn rule_field_names_are_stable() {
    let rule = ScheduleRule {
        exclude: true,
        times: vec![range("09:00", "13:00")],
        weekdays: vec![WeekdaySpec {
            ordinal: Some(2),
            day: Day::Mon,
        }],
        monthdays: vec![-1],
        months: vec![8],
        date_range: Some(DateRange {
            from: spec(None, 7, 1),
            to: spec(None, 8, 31),
        }),
        dates: vec![spec(Some(2027), 6, 24)],
        easter_offsets: vec![1],
        schedule_ref: Some("Festivita".into()),
    };
    let json = serde_json::to_value(&rule).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "exclude": true,
            "times": [{"start": "09:00", "end": "13:00"}],
            "weekdays": [{"ordinal": 2, "day": "mon"}],
            "monthdays": [-1],
            "months": [8],
            "date_range": {"from": {"year": null, "month": 7, "day": 1},
                           "to": {"year": null, "month": 8, "day": 31}},
            "dates": [{"year": 2027, "month": 6, "day": 24}],
            "easter_offsets": [1],
            "schedule_ref": "Festivita",
        })
    );
    // Un documento con i soli campi usati è valido.
    let partial: ScheduleRule = serde_json::from_value(serde_json::json!({"months": [8]})).unwrap();
    assert_eq!(
        partial,
        ScheduleRule {
            months: vec![8],
            ..ScheduleRule::default()
        }
    );
}

#[tokio::test]
async fn schedule_crud_cycles_and_in_use() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();

    let holidays = create_schedule(&db, "Festivita", Some("Nazionali"), &italian_holidays())
        .await
        .unwrap();
    assert_eq!(
        find_schedule(&db, "Festivita").await.unwrap().unwrap(),
        holidays
    );
    assert!(find_schedule(&db, "manca").await.unwrap().is_none());
    assert!(matches!(
        create_schedule(&db, "Festivita", None, &[]).await,
        Err(TelephonyError::AlreadyExists)
    ));
    assert!(matches!(
        create_schedule(&db, "new", None, &[]).await,
        Err(TelephonyError::InvalidIdentifier(_))
    ));
    assert!(matches!(
        create_schedule(&db, "a-b", None, &[]).await,
        Err(TelephonyError::InvalidIdentifier(_))
    ));
    assert!(matches!(
        create_schedule(
            &db,
            "bad",
            None,
            &[ScheduleRule {
                months: vec![13],
                ..ScheduleRule::default()
            }]
        )
        .await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Riferimento a un orario inesistente.
    let refers = |name: &str| ScheduleRule {
        exclude: true,
        schedule_ref: Some(name.to_string()),
        ..ScheduleRule::default()
    };
    assert!(matches!(
        create_schedule(&db, "Ufficio", None, &[refers("manca")]).await,
        Err(TelephonyError::NotFound(_))
    ));

    let office_rules = office().remove("Ufficio").unwrap().rules;
    create_schedule(&db, "Ufficio", None, &office_rules)
        .await
        .unwrap();
    let names: Vec<_> = list_schedules(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["Festivita", "Ufficio"]);
    assert_eq!(
        schedules_using(&db, "Festivita").await.unwrap(),
        ["Ufficio"]
    );

    // Festivita → Ufficio → Festivita: ciclo rifiutato, documento invariato.
    match update_schedule(&db, "Festivita", None, &[refers("Ufficio")]).await {
        Err(TelephonyError::ScheduleCycle(path)) => {
            assert_eq!(path, ["Festivita", "Ufficio", "Festivita"]);
        }
        other => panic!("atteso ScheduleCycle, ottenuto {other:?}"),
    }
    assert!(matches!(
        update_schedule(&db, "Ufficio", None, &[refers("Ufficio")]).await,
        Err(TelephonyError::ScheduleCycle(_))
    ));
    assert_eq!(
        find_schedule(&db, "Festivita").await.unwrap().unwrap(),
        holidays
    );

    // Cancellare un orario usato da un altro è rifiutato.
    match delete_schedule(&db, "Festivita").await {
        Err(TelephonyError::ScheduleInUse(users)) => assert_eq!(users, ["Ufficio"]),
        other => panic!("atteso ScheduleInUse, ottenuto {other:?}"),
    }

    assert!(
        update_schedule(&db, "Ufficio", Some("Sede"), &office_rules[..1])
            .await
            .unwrap()
    );
    let updated = find_schedule(&db, "Ufficio").await.unwrap().unwrap();
    assert_eq!(updated.description.as_deref(), Some("Sede"));
    assert_eq!(updated.rules, office_rules[..1]);
    assert!(!update_schedule(&db, "manca", None, &[]).await.unwrap());

    assert!(delete_schedule(&db, "Festivita").await.unwrap());
    assert!(!delete_schedule(&db, "Festivita").await.unwrap());
}

/// Catene di riferimenti lunghe al massimo 16 passaggi, in tutte e due le
/// direzioni a partire dall'orario scritto.
#[tokio::test]
async fn reference_depth_is_limited() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let refers = |name: String| ScheduleRule {
        schedule_ref: Some(name),
        ..ScheduleRule::default()
    };
    // s0 → s1 → … → s16: 16 passaggi, ammessi.
    create_schedule(&db, "s16", None, &[]).await.unwrap();
    for i in (0..16).rev() {
        create_schedule(
            &db,
            &format!("s{i}"),
            None,
            &[refers(format!("s{}", i + 1))],
        )
        .await
        .unwrap();
    }
    // Un orario sopra s0 porta la catena a 17.
    assert!(matches!(
        create_schedule(&db, "top", None, &[refers("s0".into())]).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Un orario sotto s16 anche.
    create_schedule(&db, "leaf", None, &[]).await.unwrap();
    assert!(matches!(
        update_schedule(&db, "s16", None, &[refers("leaf".into())]).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Accorciata la catena, lo stesso riferimento passa.
    assert!(update_schedule(&db, "s0", None, &[]).await.unwrap());
    assert!(
        update_schedule(&db, "s16", None, &[refers("leaf".into())])
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn tenant_timezone_default_and_validation() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    assert_eq!(TenantSettings::default().timezone, ROME);
    assert_eq!(get_settings(&db).await.unwrap().timezone, ROME);

    // Documento salvato prima del campo: letto con `Europe/Rome`.
    db.collection::<mongodb::bson::Document>("tenant_settings")
        .insert_one(mongodb::bson::doc! {
            "_id": "tenant",
            "cdr_retention_months": 3,
            "mask_external_names": true,
            "default_country": "IT",
        })
        .await
        .unwrap();
    assert_eq!(get_settings(&db).await.unwrap().timezone, ROME);

    let changed = TenantSettings {
        timezone: "America/New_York".to_string(),
        ..TenantSettings::default()
    };
    update_settings(&db, &changed).await.unwrap();
    assert_eq!(get_settings(&db).await.unwrap(), changed);

    // Il nome si salva nella forma canonica: Asterisk distingue le maiuscole.
    let lower = TenantSettings {
        timezone: "europe/rome".to_string(),
        ..TenantSettings::default()
    };
    update_settings(&db, &lower).await.unwrap();
    assert_eq!(get_settings(&db).await.unwrap().timezone, ROME);
    update_settings(&db, &changed).await.unwrap();

    for bad in ["Europe/Atlantide", "", "../etc/passwd", "Etc/Unknown"] {
        let s = TenantSettings {
            timezone: bad.to_string(),
            ..TenantSettings::default()
        };
        assert!(
            matches!(
                update_settings(&db, &s).await,
                Err(TelephonyError::InvalidValue(_))
            ),
            "{bad}"
        );
    }
    assert_eq!(get_settings(&db).await.unwrap(), changed);
}
