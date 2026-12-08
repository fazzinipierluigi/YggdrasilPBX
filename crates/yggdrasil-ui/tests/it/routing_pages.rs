//! Fase 2, pezzo 2 (Task 7): pagine degli orari, regole delle rotte con il
//! trascinamento, listino e limite dei trunk e fuso orario, renderizzati dal
//! server con i componenti del registro rust-ui.

use leptos::prelude::*;
use yggdrasil_ui::layout::{NavIcon, tenant_nav, tenant_nav_groups};
use yggdrasil_ui::pages::inbound_rules::{InboundRuleChoices, InboundRulesCard};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::outbound_rules::{FallbackCard, OutboundRuleChoices, OutboundRulesCard};
use yggdrasil_ui::pages::route_rules::{is_new_order, moved};
use yggdrasil_ui::pages::schedule_rules::ScheduleRulesEditor;
use yggdrasil_ui::pages::schedules::{
    HolidaysCard, ScheduleEditor, ScheduleGrid, ScheduleNewForm, rules_summary,
};
use yggdrasil_ui::pages::settings::TimezoneCard;
use yggdrasil_ui::pages::trunk_pricing::TrunkPricingCards;
use yggdrasil_ui::routing::parse_weekdays;
use yggdrasil_ui::server::{
    AccessLevel, Day, DestinationOption, DestinationType, InboundRule, InboundRulesView,
    ManageError, OutboundConditions, OutboundRule, OutboundRulesView, Permissions, PreviewDay,
    RouteTrunkState, RuleDestination, SCHEDULE_RULE_FIELDS, ScheduleDetail, ScheduleRow,
    ScheduleRule, TariffLine, TimeRange, TrunkGroup, TrunkOption, TrunkPricingView, TrunkStrategy,
};

fn ssr(render: impl FnOnce() -> String + 'static) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(render)
}

/// Componente renderizzato con i permessi `level` su tutto.
fn with_level(level: AccessLevel, render: impl FnOnce() -> AnyView + 'static) -> String {
    ssr(move || {
        provide_context(Permissions::all(level));
        render().to_html()
    })
}

/// Il primo elemento con `data-name="{name}"`, fino alla fine dell'HTML.
fn from_marker<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("data-name=\"{name}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("{marker}: {html}"));
    let start = html[..at].rfind('<').unwrap_or(0);
    &html[start..]
}

/// Nessun controllo nativo scritto a mano.
fn assert_no_native_controls(html: &str) {
    for (at, _) in html.match_indices("<select") {
        let tag = &html[at..at + html[at..].find('>').unwrap()];
        assert!(
            tag.contains("data-name=\"SelectNativeRoot\""),
            "select nativo: {tag}"
        );
    }
    assert!(!html.contains("type=\"checkbox\""), "{html}");
    assert!(!html.contains("type=\"radio\""), "{html}");
}

fn office() -> ScheduleRule {
    ScheduleRule {
        times: vec![TimeRange {
            start: "09:00".to_string(),
            end: "18:00".to_string(),
        }],
        weekdays: parse_weekdays("lun-ven").unwrap(),
        ..ScheduleRule::default()
    }
}

// --- Navigazione ---------------------------------------------------------------

/// "Orari" sta nel gruppo Telefonia e richiede `Routes: Elenco`.
#[test]
fn schedule_entry_needs_routes_elenco() {
    let with_routes = Permissions {
        routes: AccessLevel::Elenco,
        ..Permissions::default()
    };
    let nav = tenant_nav_groups("acme", &with_routes);
    let telephony = nav
        .iter()
        .find(|group| group.label == "Telefonia")
        .expect("gruppo Telefonia");
    let schedules = telephony
        .items
        .iter()
        .find(|item| item.label == "Orari")
        .expect("voce Orari");
    assert_eq!(schedules.href, "/acme/admin/schedules");
    assert_eq!(schedules.icon, NavIcon::Schedules);
    let without = Permissions {
        extensions: AccessLevel::Scrittura,
        trunks: AccessLevel::Scrittura,
        ..Permissions::default()
    };
    assert!(
        !tenant_nav("acme", &without)
            .iter()
            .any(|item| item.label == "Orari")
    );
}

// --- Orari ---------------------------------------------------------------------

fn schedule_grid(rows: Vec<ScheduleRow>, level: AccessLevel) -> String {
    with_level(level, move || {
        let can_write = level >= AccessLevel::Scrittura;
        view! {
            <ScheduleGrid
                rows=rows
                search=RwSignal::new(String::new())
                sort=RwSignal::new(Sort::from_query(None))
                tenant="acme".to_string()
                new_href="/acme/admin/schedules/new".to_string()
                can_write=can_write
            />
        }
        .into_any()
    })
}

#[tokio::test]
async fn schedule_list_uses_list_grid_with_the_rules_in_words() {
    let row = ScheduleRow {
        name: "ufficio".to_string(),
        description: Some("Lun–ven 9–18".to_string()),
        rules: vec![office()],
    };
    assert_eq!(rules_summary(&row), "lun, mar, mer, gio, ven · 09:00–18:00");
    let html = schedule_grid(vec![row], AccessLevel::Scrittura);
    for expected in [
        "data-name=\"ListGrid\"",
        "data-key=\"ufficio\"",
        "Lun–ven 9–18",
        "lun, mar, mer, gio, ven · 09:00–18:00",
        "href=\"/acme/admin/schedules/ufficio\" rel=\"external\"",
        "data-name=\"RowEditButton\"",
        "1 orario",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let empty = schedule_grid(Vec::new(), AccessLevel::Elenco);
    assert!(empty.contains("Nessun orario"), "{empty}");
    assert!(!empty.contains("data-name=\"NewButton\""), "{empty}");
}

#[tokio::test]
async fn holidays_are_created_with_a_name() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <HolidaysCard tenant="acme".to_string() /> }.into_any()
    });
    let card = from_marker(&html, "HolidaysCard");
    assert!(card.contains("Crea festività italiane"), "{card}");
    assert!(card.contains("name=\"name\""), "{card}");
    assert!(card.contains("value=\"festivita\""), "{card}");
    assert!(card.contains("4 ottobre"), "{card}");
}

/// L'editor usa i nomi documentati dei campi di una regola (`data-field`)
/// e manda le regole come JSON nel campo `rules`.
#[tokio::test]
async fn the_rule_editor_uses_the_documented_field_names() {
    let html = ssr(|| {
        let valid = RwSignal::new(true);
        let error = Signal::stored(None::<ManageError>);
        view! {
            <ScheduleRulesEditor
                initial=vec![office()]
                others=vec!["festivita".to_string()]
                valid=valid
                error=error
            />
        }
        .to_html()
    });
    let editor = from_marker(&html, "ScheduleRulesEditor");
    for field in SCHEDULE_RULE_FIELDS {
        assert!(
            editor.contains(&format!("data-field=\"{field}\"")),
            "{field}: {editor}"
        );
    }
    assert!(editor.contains("name=\"rules\""), "{editor}");
    assert!(
        editor.contains("&quot;times&quot;:[{&quot;start&quot;:&quot;09:00&quot;"),
        "{editor}"
    );
    assert!(
        editor.contains("value=\"lun, mar, mer, gio, ven\""),
        "{editor}"
    );
    assert!(editor.contains("data-name=\"Checkbox\""), "{editor}");
    assert!(editor.contains(">festivita<"), "{editor}");
    assert!(editor.contains("Si legge: "), "{editor}");
    assert!(editor.contains("Aggiungi regola"), "{editor}");
    assert_no_native_controls(&html);
}

fn preview() -> Vec<PreviewDay> {
    vec![
        PreviewDay {
            date: "2026-11-16".to_string(),
            weekday: Day::Mon,
            ranges: vec![TimeRange {
                start: "09:00".to_string(),
                end: "18:00".to_string(),
            }],
        },
        PreviewDay {
            date: "2026-11-22".to_string(),
            weekday: Day::Sun,
            ranges: Vec::new(),
        },
    ]
}

fn schedule_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let detail = ScheduleDetail {
            name: "ufficio".to_string(),
            description: Some("Lun–ven".to_string()),
            rules: vec![office()],
            used_by: vec!["principale".to_string()],
        };
        let others = (level >= AccessLevel::Scrittura).then(|| Ok(vec!["festivita".to_string()]));
        view! { <ScheduleEditor detail=detail others=others preview=Ok(preview()) tenant="acme".to_string() /> }
            .into_any()
    })
}

#[tokio::test]
async fn schedule_page_edits_rules_with_preview_and_users() {
    let html = schedule_editor(AccessLevel::Scrittura);
    let header = from_marker(&html, "EditPageHeader");
    assert!(header.contains(">Modifica orario ufficio</h1>"), "{header}");
    assert!(header.contains("form=\"schedule-form\""), "{header}");
    assert!(
        header.contains("href=\"/acme/admin/schedules\""),
        "{header}"
    );
    assert!(html.contains("id=\"schedule-form\""), "{html}");
    assert!(html.contains("data-name=\"ScheduleRulesEditor\""), "{html}");
    let preview = from_marker(&html, "SchedulePreview");
    assert!(preview.contains("lun 16/11"), "{preview}");
    assert!(preview.contains("09:00–18:00"), "{preview}");
    assert!(preview.contains("dom 22/11"), "{preview}");
    let users = from_marker(&html, "ScheduleUsers");
    assert!(users.contains("principale"), "{users}");
    // Usato da una rotta: niente eliminazione.
    assert!(html.contains("L'orario è usato da principale"), "{html}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn schedule_page_is_read_only_with_elenco() {
    let html = schedule_editor(AccessLevel::Elenco);
    assert!(!html.contains("data-name=\"EditPageHeader\""), "{html}");
    assert!(
        !html.contains("data-name=\"ScheduleRulesEditor\""),
        "{html}"
    );
    let rules = from_marker(&html, "ScheduleRules");
    assert!(
        rules.contains("lun, mar, mer, gio, ven · 09:00–18:00"),
        "{rules}"
    );
    assert!(html.contains("data-name=\"SchedulePreview\""), "{html}");
}

#[tokio::test]
async fn new_schedule_page_has_the_edit_header() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <ScheduleNewForm others=Vec::new() tenant="acme".to_string() /> }.into_any()
    });
    let header = from_marker(&html, "EditPageHeader");
    assert!(header.contains(">Nuovo orario</h1>"), "{header}");
    assert!(html.contains("name=\"name\""), "{html}");
    assert!(
        html.contains("Nessuna regola: l'orario non vale mai"),
        "{html}"
    );
}

// --- Regole delle rotte --------------------------------------------------------

fn inbound_view(missing: bool) -> InboundRulesView {
    InboundRulesView {
        rules: vec![
            InboundRule {
                schedule: "ufficio".to_string(),
                destination: RuleDestination::new(DestinationType::Queue, "600"),
            },
            InboundRule {
                schedule: "sparito".to_string(),
                destination: RuleDestination::new(DestinationType::Extension, "100"),
            },
        ],
        fallback: RuleDestination::new(DestinationType::Extension, "101"),
        missing_schedules: if missing {
            vec!["sparito".to_string()]
        } else {
            Vec::new()
        },
    }
}

fn inbound_card(level: AccessLevel) -> String {
    with_level(level, move || {
        let choices = (level >= AccessLevel::Scrittura).then(|| InboundRuleChoices {
            schedules: vec!["ufficio".to_string()],
            destinations: yggdrasil_ui::server::DestinationChoices {
                extensions: Some(vec![DestinationOption {
                    number: "100".to_string(),
                    display_name: "Reception".to_string(),
                }]),
                ..Default::default()
            },
        });
        view! {
            <InboundRulesCard
                rules=inbound_view(true)
                route="principale".to_string()
                tenant="acme".to_string()
                choices=choices
            />
        }
        .into_any()
    })
}

/// Le righe dell'editor dopo `marker` (`data-name` della riga), una per
/// elemento: ognuna fino alla successiva.
fn rows<'a>(html: &'a str, marker: &str) -> Vec<&'a str> {
    html.split(&format!("data-name=\"{marker}\""))
        .skip(1)
        .collect()
}

/// Con `Scrittura`: le regole una volta sola, nelle righe dell'editor, che
/// si riordinano con le frecce (la prima senza «su», l'ultima senza «giù»)
/// o trascinando (righe `draggable` con l'indice in `data-key`, nella zona
/// del componente `drag_and_drop`); la regola che cita un orario cancellato
/// è segnalata.
#[tokio::test]
async fn inbound_rules_reorder_with_buttons_or_drag_and_flag_missing_schedules() {
    let html = inbound_card(AccessLevel::Scrittura);
    let card = from_marker(&html, "InboundRules");
    assert!(!card.contains("RuleOrderList"), "{card}");
    let editor = from_marker(card, "InboundRulesEditor");
    assert!(editor.contains("data-name=\"Draggable\""), "{editor}");
    assert!(editor.contains("data-name=\"DraggableZone\""), "{editor}");
    assert!(
        editor.contains("Cambia l'ordine con le frecce o trascinando"),
        "{editor}"
    );
    let rows = rows(editor, "InboundRuleRow");
    assert_eq!(rows.len(), 2, "{editor}");
    for (index, row) in rows.iter().enumerate() {
        assert!(row.contains(&format!("data-key=\"{index}\"")), "{row}");
        assert!(row.contains("draggable=\"true\""), "{row}");
        assert!(row.contains("class=\"draggable "), "{row}");
    }
    assert!(!rows[0].contains("Sposta su"), "{}", rows[0]);
    assert!(rows[0].contains("aria-label=\"Sposta giù\""), "{}", rows[0]);
    assert!(rows[1].contains("aria-label=\"Sposta su\""), "{}", rows[1]);
    assert!(!rows[1].contains("Sposta giù"), "{}", rows[1]);
    assert!(
        rows[0].contains("Se vale ufficio → Coda 600"),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].contains("Se vale sparito → Interno 100 — riferimento inesistente: regola saltata"),
        "{}",
        rows[1]
    );
    // Ogni regola compare una volta sola.
    assert_eq!(
        card.matches("Se vale ufficio → Coda 600").count(),
        1,
        "{card}"
    );
    let missing = from_marker(card, "MissingReferences");
    assert!(missing.contains("sparito"), "{missing}");
    assert!(editor.contains("name=\"rules\""), "{editor}");
    assert!(editor.contains("sparito (non esiste)"), "{editor}");
    assert!(editor.contains("100 · Reception"), "{editor}");
    assert!(editor.contains("Salva regole"), "{editor}");
    assert!(card.contains("Altrimenti → Interno 101"), "{card}");
    assert_no_native_controls(&html);
}

/// Le frecce spostano una riga di un posto, mai fuori dall'elenco: il
/// nuovo ordine (gli indici delle regole salvate) va al riordino.
#[test]
fn the_arrows_move_a_rule_by_one_place() {
    assert_eq!(moved(&[0, 1, 2], 0, false), Some(vec![1, 0, 2]));
    assert_eq!(moved(&[0, 1, 2], 2, true), Some(vec![0, 2, 1]));
    assert_eq!(moved(&[1, 0, 2], 1, true), Some(vec![0, 1, 2]));
    assert_eq!(moved(&[0, 1, 2], 0, true), None);
    assert_eq!(moved(&[0, 1, 2], 2, false), None);
    assert_eq!(moved(&[0, 1, 2], 5, true), None);
    // Ogni spostamento è un nuovo ordine che il riordino accetta.
    for (index, up) in [(0, false), (1, true), (1, false), (2, true)] {
        let order = moved(&[0, 1, 2], index, up).unwrap();
        assert!(is_new_order(&order, 3), "{order:?}");
    }
}

#[tokio::test]
async fn inbound_rules_are_read_only_without_write() {
    let html = inbound_card(AccessLevel::Lettura);
    let card = from_marker(&html, "InboundRules");
    assert!(!card.contains("data-name=\"Draggable\""), "{card}");
    assert!(!card.contains("Sposta su"), "{card}");
    assert!(!card.contains("name=\"rules\""), "{card}");
    assert!(card.contains("Se vale ufficio → Coda 600"), "{card}");
    assert!(card.contains("data-name=\"MissingReferences\""), "{card}");
}

fn trunk_options() -> Vec<TrunkOption> {
    ["sede_a", "sede_b"]
        .into_iter()
        .map(|name| TrunkOption {
            name: name.to_string(),
            display_name: String::new(),
            state: RouteTrunkState::Active,
        })
        .collect()
}

fn outbound_view() -> OutboundRulesView {
    OutboundRulesView {
        rules: vec![
            OutboundRule {
                conditions: OutboundConditions {
                    prefixes: vec!["3".to_string()],
                    ..OutboundConditions::default()
                },
                group: TrunkGroup {
                    trunks: vec!["sede_b".to_string(), "sede_a".to_string()],
                    strategy: TrunkStrategy::Cost,
                },
            },
            OutboundRule {
                conditions: OutboundConditions {
                    schedule: Some("ufficio".to_string()),
                    ..OutboundConditions::default()
                },
                group: TrunkGroup {
                    trunks: vec!["sparito".to_string()],
                    strategy: TrunkStrategy::Ordered,
                },
            },
        ],
        fallback: TrunkGroup {
            trunks: vec!["sede_a".to_string()],
            strategy: TrunkStrategy::Ordered,
        },
        missing_schedules: Vec::new(),
        missing_trunks: vec!["sparito".to_string()],
    }
}

#[tokio::test]
async fn outbound_rules_and_fallback_group_with_registry_controls() {
    let html = with_level(AccessLevel::Scrittura, || {
        let choices = OutboundRuleChoices {
            schedules: vec!["ufficio".to_string()],
            trunks: Some(trunk_options()),
        };
        let view = outbound_view();
        view! {
            <FallbackCard
                fallback=view.fallback.clone()
                route="nazionali".to_string()
                tenant="acme".to_string()
                choices=Some(Some(trunk_options()))
            />
            <OutboundRulesCard rules=view route="nazionali".to_string() tenant="acme".to_string() choices=Some(choices) />
        }
        .into_any()
    });
    let fallback = from_marker(&html, "OutboundFallback");
    assert!(
        fallback.contains("name=\"trunks\" value=\"sede_a\""),
        "{fallback}"
    );
    assert!(
        fallback.contains("name=\"strategy\" value=\"ordered\""),
        "{fallback}"
    );
    assert!(
        fallback.contains("data-name=\"TrunkGroupEditor\""),
        "{fallback}"
    );
    assert!(fallback.contains("Salva gruppo"), "{fallback}");
    // Il trunk da aggiungere mostrato è quello che «Aggiungi» aggiunge.
    assert!(
        fallback.contains("<option value=\"sede_b\" selected"),
        "{fallback}"
    );
    let rules = from_marker(&html, "OutboundRules");
    let editor = from_marker(rules, "OutboundRulesEditor");
    let rows = rows(editor, "OutboundRuleRow");
    assert_eq!(rows.len(), 2, "{editor}");
    assert!(
        rows[0].contains("Se prefisso 3 → sede_b, sede_a (per costo)"),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].contains("Se vale ufficio → sparito (in ordine) — riferimento inesistente"),
        "{}",
        rows[1]
    );
    assert!(
        !rows[0].contains("Sposta su") && rows[0].contains("Sposta giù"),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].contains("Sposta su") && !rows[1].contains("Sposta giù"),
        "{}",
        rows[1]
    );
    for field in ["schedule", "classes", "extensions", "prefixes", "group"] {
        assert!(
            editor.contains(&format!("data-field=\"{field}\"")),
            "{field}: {editor}"
        );
    }
    assert!(editor.contains("Per costo"), "{editor}");
    assert!(editor.contains("sparito (non esiste)"), "{editor}");
    assert_no_native_controls(&html);
}

#[test]
fn a_drop_saves_only_a_new_permutation() {
    assert!(is_new_order(&[1, 0, 2], 3));
    assert!(!is_new_order(&[0, 1, 2], 3));
    assert!(!is_new_order(&[0, 0, 2], 3));
    assert!(!is_new_order(&[0, 1], 3));
}

// --- Trunk e impostazioni ------------------------------------------------------

fn pricing() -> TrunkPricingView {
    TrunkPricingView {
        tariff: vec![TariffLine {
            prefix: "39".to_string(),
            per_minute: 150,
            setup: 0,
        }],
        max_channels: Some(4),
    }
}

#[tokio::test]
async fn trunk_tariff_and_limit_are_edited_with_write() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <TrunkPricingCards pricing=pricing() trunk="sede".to_string() tenant="acme".to_string() can_write=true /> }
            .into_any()
    });
    let tariff = from_marker(&html, "TariffEditor");
    assert!(tariff.contains("name=\"tariff\""), "{tariff}");
    assert!(tariff.contains("value=\"0,0150\""), "{tariff}");
    assert!(tariff.contains("value=\"39\""), "{tariff}");
    assert!(tariff.contains("Salva listino"), "{tariff}");
    let limit = from_marker(&html, "TrunkLimit");
    assert!(limit.contains("name=\"max_channels\""), "{limit}");
    assert!(limit.contains("value=\"4\""), "{limit}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn trunk_tariff_is_read_only_without_write() {
    let html = with_level(AccessLevel::Lettura, || {
        view! { <TrunkPricingCards pricing=pricing() trunk="sede".to_string() tenant="acme".to_string() can_write=false /> }
            .into_any()
    });
    let tariff = from_marker(&html, "TrunkTariff");
    assert!(tariff.contains("0,0150"), "{tariff}");
    assert!(!html.contains("name=\"tariff\""), "{html}");
    assert!(from_marker(&html, "TrunkLimit").contains(">4<"), "{html}");
}

#[tokio::test]
async fn the_timezone_has_its_own_field() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <TimezoneCard tenant="acme".to_string() timezone="Europe/Rome".to_string() can_write=true /> }
            .into_any()
    });
    assert!(html.contains("id=\"field-timezone\""), "{html}");
    assert!(html.contains("name=\"timezone\""), "{html}");
    assert!(html.contains("value=\"Europe/Rome\""), "{html}");
    let read = with_level(AccessLevel::Lettura, || {
        view! { <TimezoneCard tenant="acme".to_string() timezone="Europe/Rome".to_string() can_write=false /> }
            .into_any()
    });
    assert!(!read.contains("name=\"timezone\""), "{read}");
    assert!(read.contains("Europe/Rome"), "{read}");
}
