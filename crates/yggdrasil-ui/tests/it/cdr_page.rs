//! Registro chiamate (Task 7): filtri con i controlli del registro rust-ui,
//! elenco in Data Grid con righe espandibili (`Collapsible`), percorso nella
//! sola vista effettiva (linea del tempo con diagramma di Gantt, o tabella in
//! Data Grid), paginazione e campo data.

use leptos::prelude::*;
use yggdrasil_ui::pages::cdr::{CdrPanel, CdrPath, gantt_scale};
use yggdrasil_ui::pages::manage::DateField;
use yggdrasil_ui::server::{
    CdrPage, CdrPartyRow, CdrQuery, CdrRow, CdrStepRow, PathViewChoice, step_columns, step_sentence,
};

fn step(offset_ms: i64, kind: &str, subject: &str) -> CdrStepRow {
    CdrStepRow {
        offset_ms,
        kind: kind.to_string(),
        subject: subject.to_string(),
        external: false,
        outcome: None,
        duration_ms: None,
        detail: None,
        from: None,
        name: None,
    }
}

/// Chiamata della bozza: entrata, rotta, coda, uno squillo senza risposta,
/// uno con risposta, uscita dalla coda, chiusura. 42 s, 32 s di
/// conversazione.
fn row(incomplete: bool) -> CdrRow {
    CdrRow {
        id: "1700000000.1".to_string(),
        started: "2026-10-31 10:42:07".to_string(),
        caller: CdrPartyRow {
            number: "+39065678XXXX".to_string(),
            name: Some("•••".to_string()),
            external: true,
            contact: None,
        },
        callee: CdrPartyRow {
            number: "0612345678".to_string(),
            name: None,
            external: false,
            contact: None,
        },
        country: Some(("IT".to_string(), "Italia".to_string())),
        talk_ms: 32_000,
        total_ms: 42_000,
        direction: "Entrata".to_string(),
        outcome: "Risposta".to_string(),
        answered_by: Some("102".to_string()),
        incomplete,
        steps: vec![
            CdrStepRow {
                detail: Some("0612345678".to_string()),
                ..step(0, "inbound_trunk", "provider_demo")
            },
            step(500, "inbound_route", "Ufficio"),
            step(1_000, "queue_enter", "800"),
            CdrStepRow {
                outcome: Some("nessuna risposta".to_string()),
                duration_ms: Some(5_000),
                ..step(3_000, "ring", "101")
            },
            CdrStepRow {
                outcome: Some("risposto".to_string()),
                duration_ms: Some(2_000),
                ..step(8_000, "ring", "102")
            },
            CdrStepRow {
                outcome: Some("risposta".to_string()),
                duration_ms: Some(9_000),
                ..step(10_000, "queue_leave", "800")
            },
            CdrStepRow {
                detail: Some("16 Normal Clearing".to_string()),
                ..step(42_000, "hangup", "chiamante")
            },
        ],
    }
}

fn page(view: PathViewChoice, numbers_visible: bool) -> CdrPage {
    CdrPage {
        rows: vec![row(false)],
        page: 0,
        has_more: true,
        view,
        numbers_visible,
    }
}

fn render_panel(page: CdrPage, query: CdrQuery) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(move || {
        view! { <CdrPanel page=page query=query tenant="acme".to_string() /> }.to_html()
    })
}

fn render_path(row: CdrRow, view: PathViewChoice) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(move || view! { <CdrPath row=row view=view /> }.to_html())
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// Attributi (`class`, `style`) di ogni elemento `data-name=name`.
fn elements(html: &str, name: &str) -> Vec<(String, String)> {
    let attribute = |tag: &str, key: &str| {
        tag.split(&format!(" {key}=\""))
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("")
            .to_string()
    };
    html.split(&format!("data-name=\"{name}\""))
        .skip(1)
        .map(|rest| {
            let tag = rest.split('>').next().unwrap_or("");
            // Leptos chiude lo stile con `;`.
            let style = attribute(tag, "style").trim_end_matches(';').to_string();
            (attribute(tag, "class"), style)
        })
        .collect()
}

/// Classi del segmento del Gantt con questo `style`.
fn segment_class(html: &str, style: &str) -> Option<String> {
    elements(html, "GanttSegment")
        .into_iter()
        .find(|(_, candidate)| candidate == style)
        .map(|(class, _)| class)
}

/// `left`/`width` di segmenti e marcatori: numeri finiti fra 0 e 100.
fn assert_geometry_in_range(html: &str) {
    assert!(!html.contains("NaN%") && !html.contains("inf%"), "{html}");
    for name in ["GanttSegment", "GanttMark"] {
        for (_, style) in elements(html, name) {
            for part in style.split(';').filter(|part| !part.is_empty()) {
                let value: f64 = part
                    .split(':')
                    .nth(1)
                    .and_then(|value| value.strip_suffix('%'))
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(|| panic!("{name} {style}"));
                assert!((0.0..=100.0).contains(&value), "{name} {style}");
            }
            let number = |key: &str| {
                style
                    .split(';')
                    .find_map(|part| part.strip_prefix(&format!("{key}:")))
                    .and_then(|value| value.strip_suffix('%'))
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(0.0)
            };
            assert!(number("left") + number("width") <= 100.01, "{name} {style}");
        }
    }
}

#[test]
fn cdr_filters_use_registry_controls() {
    let query = CdrQuery {
        number: "201".to_string(),
        from: "2026-10-01".to_string(),
        direction: "inbound".to_string(),
        ..CdrQuery::default()
    };
    let html = render_panel(page(PathViewChoice::Timeline, false), query);
    // Direzione ed esito: `SelectNative` del registro, stessi nomi dei campi.
    for name in ["direction", "outcome"] {
        let at = html
            .find(&format!("name=\"{name}\""))
            .unwrap_or_else(|| panic!("{name}: {html}"));
        let open = html[..at].rfind('<').unwrap_or(0);
        assert!(html[open..].starts_with("<select"), "{name}: {html}");
        assert!(
            html[open..at].contains("data-name=\"SelectNativeRoot\""),
            "{name}: {html}"
        );
    }
    assert!(html.contains("value=\"inbound\" selected"), "{html}");
    // Date: campi nascosti AAAA-MM-GG, trigger e PopoverContent dal server.
    assert!(
        html.contains("type=\"hidden\" name=\"from\" value=\"2026-10-01\""),
        "{html}"
    );
    assert!(
        html.contains("type=\"hidden\" name=\"to\" value=\"\""),
        "{html}"
    );
    assert!(html.contains("popovertarget="), "{html}");
    assert!(html.contains("popover=\"auto\""), "{html}");
    assert!(!html.contains("type=\"date\""), "{html}");
    // Numero (solo interni senza `PersonalData: Lettura`), Cerca, Azzera.
    assert!(html.contains("name=\"number\""), "{html}");
    assert!(html.contains("placeholder=\"Interno\""), "{html}");
    assert!(html.contains("method=\"get\""), "{html}");
    assert!(html.contains(">Cerca<"), "{html}");
    assert!(html.contains("href=\"/acme/admin/cdr\""), "{html}");
    assert!(html.contains(">Azzera<"), "{html}");
}

#[test]
fn cdr_list_uses_data_grid() {
    let html = render_panel(page(PathViewChoice::Timeline, true), CdrQuery::default());
    for text in [
        "data-name=\"ListGrid\"",
        "data-name=\"DataGrid\"",
        "aria-label=\"Registro chiamate\"",
        "data-key=\"1700000000.1\"",
        "2026-10-31 10:42:07",
        "+39065678XXXX",
        "Italia",
        "0:32",
        "Entrata",
        "data-name=\"Badge\"",
        "Risposta",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    for title in ["Inizio", "Da", "A", "Paese", "Durata", "Esito"] {
        assert!(html.contains(&format!(">{title}<")), "{title}: {html}");
    }
    // I dati sono già censurati dal server: nulla oltre `CdrRow`.
    assert!(!html.contains("+390656781234"), "{html}");
}

#[test]
fn cdr_row_expands_with_collapsible() {
    let html = render_panel(page(PathViewChoice::Timeline, true), CdrQuery::default());
    for text in [
        "data-name=\"Collapsible\"",
        "data-name=\"CollapsibleTrigger\"",
        "data-name=\"CollapsibleContent\"",
        "aria-expanded=\"false\"",
        "Mostra il percorso",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    // Il percorso si costruisce solo quando la riga si apre: 50 righe chiuse
    // non portano 50 diagrammi nell'HTML.
    assert!(!html.contains("data-name=\"PathTimeline\""), "{html}");
    assert!(!html.contains("data-name=\"PathTable\""), "{html}");
    // Niente interruttore della vista nella pagina, niente vecchio <details>.
    assert!(!html.contains("aria-pressed"), "{html}");
    assert!(!html.contains("<details"), "{html}");
    assert!(!html.contains("Più vecchie"), "{html}");
}

#[test]
fn cdr_shows_only_the_chosen_view() {
    let timeline = render_path(row(false), PathViewChoice::Timeline);
    assert!(
        timeline.contains("data-name=\"PathTimeline\""),
        "{timeline}"
    );
    assert!(timeline.contains("data-name=\"PathGantt\""), "{timeline}");
    assert!(!timeline.contains("data-name=\"PathTable\""), "{timeline}");
    assert!(!timeline.contains("role=\"tablist\""), "{timeline}");
    assert!(!timeline.contains("aria-pressed"), "{timeline}");
    assert!(!timeline.contains(">Tabella<"), "{timeline}");

    let table = render_path(row(false), PathViewChoice::Table);
    assert!(table.contains("data-name=\"PathTable\""), "{table}");
    assert!(table.contains("data-name=\"DataGrid\""), "{table}");
    for text in [
        ">Tempo<",
        ">Passaggio<",
        ">Oggetto<",
        ">Esito<",
        ">Durata<",
        "Squillo",
        "interno 101",
        "+3s",
    ] {
        assert!(table.contains(text), "{text}: {table}");
    }
    assert!(!table.contains("data-name=\"PathTimeline\""), "{table}");
    assert!(!table.contains("data-name=\"PathGantt\""), "{table}");
    assert!(!table.contains("aria-pressed"), "{table}");
    assert!(!table.contains(">Linea del tempo<"), "{table}");
}

#[test]
fn cdr_timeline_is_a_gantt() {
    let html = render_path(row(false), PathViewChoice::Timeline);
    // Intestazione: chi → chi, esito come Badge con chi ha risposto, durate.
    for text in [
        "+39065678XXXX",
        "0612345678",
        "data-name=\"Badge\"",
        "Risposta da 102",
        "Entrata",
        "2026-10-31 10:42:07",
        "durata 0:42",
        "conversazione 0:32",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    // Un passaggio per riga (7 dal CDR + la conversazione ricavata da
    // talk_ms), con tempo, icona e frase con l'oggetto in grassetto.
    assert_eq!(count(&html, "data-name=\"PathStep\""), 8, "{html}");
    assert_eq!(count(&html, "data-name=\"PathIcon\""), 8, "{html}");
    for text in [
        "+0s",
        "+3s",
        "+42s",
        "Entrata dal trunk",
        "<strong class=\"font-semibold\">provider_demo</strong>",
        "DID 0612345678",
        "Squilla",
        "<strong class=\"font-semibold\">interno 101</strong>",
        "nessuna risposta",
        "dopo 5s",
        "Conversazione con",
        "<strong class=\"font-semibold\">102</strong>",
        "Chiusa dal",
        "causa 16",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    // Un solo pannello del Gantt con la scala (passo 5 s, etichette ogni 10
    // s fino a 45 s) e una corsia per passaggio.
    assert_eq!(count(&html, "data-name=\"PathGantt\""), 1, "{html}");
    for label in [">0s<", ">10s<", ">20s<", ">30s<", ">40s<"] {
        assert!(html.contains(label), "{label}: {html}");
    }
    assert_eq!(count(&html, "data-name=\"GanttLane\""), 8, "{html}");
    // Segmenti sulla durata della scala (45 s): trunk = tutta la chiamata,
    // attesa in coda dall'ingresso all'uscita, squilli, conversazione.
    for style in [
        "left:0.00%;width:93.33%",
        "left:2.22%;width:20.00%",
        "left:6.67%;width:11.11%",
        "left:17.78%;width:4.44%",
        "left:22.22%;width:71.11%",
    ] {
        assert!(html.contains(style), "{style}: {html}");
    }
    // Marcatori per i passaggi istantanei: rotta, uscita dalla coda, chiusura.
    assert_eq!(count(&html, "data-name=\"GanttMark\""), 3, "{html}");
    assert!(html.contains("left:1.11%"), "{html}");
    assert!(html.contains("left:93.33%"), "{html}");
    // Colori solo dai token del tema, sul segmento stesso (la legenda ha gli
    // stessi colori: cercarli nell'HTML intero non proverebbe nulla).
    for (style, color) in [
        ("left:0.00%;width:93.33%", "bg-primary/35"),
        ("left:2.22%;width:20.00%", "bg-muted-foreground/55"),
        ("left:6.67%;width:11.11%", "bg-destructive/75"),
        ("left:17.78%;width:4.44%", "bg-(--chart-3)"),
        ("left:22.22%;width:71.11%", "bg-primary"),
    ] {
        let class = segment_class(&html, style).unwrap_or_else(|| panic!("{style}: {html}"));
        assert!(
            class.split_whitespace().any(|token| token == color),
            "{style} {color}: {class}"
        );
    }
    // Legenda.
    for text in [
        "attesa",
        "squillo",
        "squillo senza risposta",
        "conversazione",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
}

#[test]
fn incomplete_path_is_labelled() {
    let html = render_path(row(true), PathViewChoice::Timeline);
    let label = html.find("percorso incompleto").expect("etichetta");
    let first = html.find("provider_demo</strong>").expect("percorso");
    assert!(label < first, "{html}");
}

#[test]
fn gantt_scale_step() {
    let scale = gantt_scale(42_000);
    assert_eq!(
        (scale.minor_ms, scale.major_ms, scale.end_ms),
        (5_000, 10_000, 45_000)
    );
    assert_eq!(gantt_scale(8 * 60_000).minor_ms, 60_000);
    assert_eq!(gantt_scale(3_600_000).minor_ms, 600_000);
    // Durate minime e nulle: almeno un passo, nessuna divisione per zero.
    let tiny = gantt_scale(0);
    assert!(tiny.minor_ms > 0 && tiny.end_ms >= tiny.minor_ms);
    let short = gantt_scale(4_000);
    assert_eq!((short.minor_ms, short.end_ms), (1_000, 4_000));
}

#[test]
fn cdr_pagination() {
    let mut second = page(PathViewChoice::Timeline, true);
    second.page = 1;
    let query = CdrQuery {
        outcome: "answered".to_string(),
        page: 1,
        ..CdrQuery::default()
    };
    let html = render_panel(second, query);
    assert!(html.contains("aria-label=\"Pagine\""), "{html}");
    assert!(html.contains("aria-current=\"page\""), "{html}");
    assert!(
        html.contains("href=\"/acme/admin/cdr?outcome=answered\""),
        "{html}"
    );
    assert!(
        html.contains("href=\"/acme/admin/cdr?outcome=answered&amp;page=2\""),
        "{html}"
    );
    assert!(html.contains("Pagina successiva"), "{html}");
}

#[test]
fn date_field_keeps_iso_value() {
    let _ = any_spawner::Executor::init_tokio();
    let html = yggdrasil_ui::render_ssr(|| {
        view! { <DateField name="from" label="Dal" value="2026-10-30".to_string() error=None /> }
            .to_html()
    });
    assert!(
        html.contains("type=\"hidden\" name=\"from\" value=\"2026-10-30\""),
        "{html}"
    );
    assert!(html.contains("30/10/2026"), "{html}");
    assert!(html.contains(">Dal<"), "{html}");
    assert!(html.contains("Cancella"), "{html}");
    assert!(html.contains("ottobre 2026"), "{html}");
    let empty = yggdrasil_ui::render_ssr(|| {
        view! {
            <DateField
                name="to"
                label="Al"
                value=String::new()
                error=Some("Data non valida.".to_string())
            />
        }
        .to_html()
    });
    assert!(empty.contains("Scegli una data"), "{empty}");
    assert!(
        empty.contains("type=\"hidden\" name=\"to\" value=\"\""),
        "{empty}"
    );
    assert!(empty.contains("Data non valida."), "{empty}");
    // Un valore che non è una data resta com'è (lo valida il server).
    let wrong = yggdrasil_ui::render_ssr(|| {
        view! { <DateField name="from" label="Dal" value="31-02".to_string() error=None /> }
            .to_html()
    });
    assert!(wrong.contains("value=\"31-02\""), "{wrong}");
    assert!(wrong.contains("Scegli una data"), "{wrong}");
}

/// Chiamata non risposta: nessuna conversazione né la sua barra.
#[test]
fn unanswered_call_has_no_conversation() {
    let mut call = row(false);
    call.talk_ms = 0;
    call.answered_by = None;
    call.outcome = "Non risposta".to_string();
    call.steps.truncate(4);
    let html = render_path(call, PathViewChoice::Timeline);
    assert!(!html.contains("Conversazione con"), "{html}");
    assert!(!html.contains("conversazione 0:00"), "{html}");
    assert_eq!(count(&html, "data-name=\"PathStep\""), 4, "{html}");
    assert_eq!(count(&html, "data-name=\"GanttLane\""), 4, "{html}");
    assert!(
        elements(&html, "GanttSegment")
            .iter()
            .all(|(class, _)| !class.split_whitespace().any(|token| token == "bg-primary")),
        "{html}"
    );
    assert_geometry_in_range(&html);
}

/// Trasferimento con chi ha trasferito, modo e insuccesso.
#[test]
fn transfer_shows_who_transferred() {
    let mut call = row(false);
    call.steps = vec![
        CdrStepRow {
            from: Some("102".to_string()),
            detail: Some("cieco".to_string()),
            ..step(20_000, "transfer", "103")
        },
        CdrStepRow {
            from: Some("103".to_string()),
            outcome: Some("Fail".to_string()),
            ..step(30_000, "transfer", "104")
        },
    ];
    let html = render_path(call, PathViewChoice::Timeline);
    for text in [
        "Trasferita da 102 a ",
        "<strong class=\"font-semibold\">103</strong>",
        "cieco",
        "Trasferita da 103 a ",
        "non riuscito",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    // Istantanei: rombi sulla scala (45 s).
    let marks = elements(&html, "GanttMark");
    assert_eq!(marks.len(), 2, "{html}");
    assert_eq!(marks[0].1, "left:44.44%", "{html}");
    assert_eq!(marks[1].1, "left:66.67%", "{html}");
}

/// Passo `click_to_call`: frase, colonne della tabella (condivise con la
/// TUI) e linea del tempo con l'icona dello squillo, mai il ramo generico
/// `click_to_call: 156`.
#[test]
fn click_to_call_step_has_its_label() {
    let answered = CdrStepRow {
        outcome: Some("risposto".to_string()),
        duration_ms: Some(4_000),
        ..step(0, "click_to_call", "156")
    };
    let busy = CdrStepRow {
        outcome: Some("occupato".to_string()),
        duration_ms: Some(3_000),
        ..step(0, "click_to_call", "156")
    };
    let not_started = CdrStepRow {
        outcome: Some("non riuscito".to_string()),
        ..step(0, "click_to_call", "156")
    };
    let open = step(0, "click_to_call", "156");
    assert_eq!(
        step_sentence(&answered),
        "Click-to-call dall'interno 156 → risposto"
    );
    assert_eq!(
        step_sentence(&busy),
        "Click-to-call dall'interno 156 → occupato dopo 3s"
    );
    assert_eq!(
        step_sentence(&not_started),
        "Click-to-call dall'interno 156 → non riuscito"
    );
    assert_eq!(step_sentence(&open), "Click-to-call dall'interno 156");
    let [_, kind, object, result, _] = step_columns(&not_started);
    assert_eq!(
        [kind.as_str(), object.as_str(), result.as_str()],
        ["Click-to-call", "interno 156", "non riuscito"]
    );

    let mut call = row(false);
    call.steps = vec![answered];
    let html = render_path(call, PathViewChoice::Timeline);
    let text = visible_text(&html);
    assert!(text.contains("Click-to-call dall'interno 156"), "{text}");
    assert!(!text.contains("click_to_call:"), "{text}");
    assert!(
        html.contains("<strong class=\"font-semibold\">156</strong>"),
        "{html}"
    );
    // Icona dello squillo con il tono dell'esito: verde se risposto, rossa
    // se no, con il segmento dello squillo.
    let icons = elements(&html, "PathIcon");
    assert!(icons[0].0.contains("border-primary"), "{icons:?}");
    let mut call = row(false);
    call.steps = vec![busy];
    let html = render_path(call, PathViewChoice::Timeline);
    assert!(visible_text(&html).contains("occupato"), "{html}");
    let icons = elements(&html, "PathIcon");
    assert!(icons[0].0.contains("border-destructive"), "{icons:?}");
}

/// Passo `dnd`: frase, colonne della tabella (condivise con la TUI) e linea
/// del tempo con l'icona del non disturbare (campana sbarrata), mai il ramo
/// generico `dnd: 101` né l'esito grezzo `Success`.
#[test]
fn dnd_step_phrase() {
    let dnd = CdrStepRow {
        outcome: Some("Success".to_string()),
        ..step(0, "dnd", "101")
    };
    assert_eq!(step_sentence(&dnd), "L'interno 101 era in non disturbare");
    let [_, kind, object, result, _] = step_columns(&dnd);
    assert_eq!(
        [kind.as_str(), object.as_str(), result.as_str()],
        ["Non disturbare", "interno 101", ""]
    );

    let mut call = row(false);
    call.steps = vec![dnd.clone()];
    let html = render_path(call, PathViewChoice::Timeline);
    let text = visible_text(&html);
    assert!(
        text.contains("L'interno 101 era in non disturbare"),
        "{text}"
    );
    assert!(!text.contains("dnd:"), "{text}");
    assert!(!text.contains("Success"), "{text}");
    assert!(
        html.contains("<strong class=\"font-semibold\">101</strong>"),
        "{html}"
    );
    // La barra della campana sbarrata (`BellOff`).
    assert!(html.contains("m2 2 20 20"), "{html}");
    let icons = elements(&html, "PathIcon");
    assert!(!icons[0].0.contains("border-destructive"), "{icons:?}");

    let mut call = row(false);
    call.steps = vec![dnd];
    let html = render_path(call, PathViewChoice::Table);
    let text = visible_text(&html);
    for cell in ["Non disturbare", "interno 101"] {
        assert!(text.contains(cell), "{cell}: {text}");
    }
    assert!(!text.contains("Success"), "{text}");
}

/// Passaggi oltre la fine della chiamata e chiamata lunga 0: stili sempre
/// finiti e dentro il pannello.
#[test]
fn geometry_stays_inside_the_panel() {
    let mut late = row(false);
    late.steps.push(CdrStepRow {
        outcome: Some("risposto".to_string()),
        duration_ms: Some(10_000),
        ..step(60_000, "ring", "105")
    });
    late.steps.push(step(-5_000, "inbound_route", "Prima"));
    let html = render_path(late, PathViewChoice::Timeline);
    assert_geometry_in_range(&html);
    // Il passaggio tardivo resta in fondo alla scala, largo 0.
    assert!(
        segment_class(&html, "left:100.00%;width:0.00%").is_some(),
        "{html}"
    );
    assert!(
        elements(&html, "GanttMark")
            .iter()
            .any(|(_, style)| style == "left:0.00%"),
        "{html}"
    );

    let mut empty = row(false);
    empty.total_ms = 0;
    empty.talk_ms = 0;
    empty.answered_by = None;
    let html = render_path(empty, PathViewChoice::Timeline);
    assert_geometry_in_range(&html);
    assert!(html.contains("durata 0:00"), "{html}");
    // Scala minima di un secondo, etichetta solo all'inizio.
    assert!(html.contains(">0s<"), "{html}");
}

/// Scala con valori esatti agli estremi.
#[test]
fn gantt_scale_extremes() {
    let zero = gantt_scale(0);
    assert_eq!(
        (zero.minor_ms, zero.major_ms, zero.end_ms),
        (1_000, 2_000, 1_000)
    );
    // Al limite delle 10 linee: 10,5 s con passo 1 s ne vorrebbe 11.
    let edge = gantt_scale(10_500);
    assert_eq!((edge.minor_ms, edge.end_ms), (2_000, 12_000));
    assert_eq!(gantt_scale(10_000).minor_ms, 1_000);
    let negative = gantt_scale(-5_000);
    assert_eq!(negative, zero);
    // Tre giorni: passo di 12 ore, linee marcate ogni giorno.
    let days = gantt_scale(3 * 86_400_000);
    assert_eq!(
        (days.minor_ms, days.major_ms, days.end_ms),
        (43_200_000, 86_400_000, 259_200_000)
    );
    // Oltre i passi previsti: un giorno, fine arrotondata al giorno.
    let month = gantt_scale(30 * 86_400_000 + 1);
    assert_eq!(
        (month.minor_ms, month.end_ms),
        (86_400_000, 31 * 86_400_000)
    );
}

/// Testo visibile dell'HTML: senza tag (né i commenti di Leptos).
fn visible_text(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    text
}

/// Fase 2: orari, tentativi sui trunk, trunk pieno e postazione nella linea
/// del tempo, con le frasi condivise con la TUI e l'oggetto in grassetto.
#[test]
fn timeline_shows_routing_and_desk_steps() {
    let detailed =
        |offset_ms, kind: &str, subject: &str, outcome: Option<&str>, detail| CdrStepRow {
            outcome: outcome.map(str::to_string),
            detail: Some(detail)
                .filter(|d: &&str| !d.is_empty())
                .map(str::to_string),
            ..step(offset_ms, kind, subject)
        };
    let mut call = row(false);
    call.steps = vec![
        detailed(0, "hotdesk", "200", None, "100"),
        detailed(10, "schedule", "Chiuso", Some("no"), "interno 101"),
        detailed(20, "schedule", "Ufficio", Some("sì"), "coda 600"),
        detailed(30, "schedule", "", Some("sì"), "interno 100"),
        detailed(40, "trunk_try", "dead", Some("non disponibile"), "prov"),
        detailed(50, "trunk_full", "prov", None, ""),
    ];
    let html = render_path(call, PathViewChoice::Timeline);
    let text = visible_text(&html);
    for sentence in [
        "Dalla postazione 200, occupata da 100",
        "Orario Chiuso: no",
        "Orario Ufficio: sì → coda 600",
        "Altrimenti → interno 100",
        "Trunk dead non disponibile → trunk prov",
        "Trunk prov pieno: rifiutata come occupato",
    ] {
        assert!(text.contains(sentence), "{sentence}: {text}");
    }
    for object in ["Ufficio", "interno 100", "dead", "prov"] {
        let bold = format!("<strong class=\"font-semibold\">{object}</strong>");
        assert!(html.contains(&bold), "{bold}: {html}");
    }
    // Nessun passaggio nel ramo generico `{kind}: …`.
    for raw in ["schedule:", "trunk_try:", "trunk_full:", "hotdesk:"] {
        assert!(!text.contains(raw), "{raw}: {text}");
    }
}

fn app_step(kind: &str, subject: &str, outcome: Option<&str>, detail: Option<&str>) -> CdrStepRow {
    CdrStepRow {
        outcome: outcome.map(str::to_string),
        detail: detail.map(str::to_string),
        ..step(1_000, kind, subject)
    }
}

fn named(mut step: CdrStepRow, name: &str) -> CdrStepRow {
    step.name = Some(name.to_string());
    step
}

/// Passaggi delle applicazioni di chiamata con la frase attesa (spec §7).
fn app_steps() -> Vec<(CdrStepRow, &'static str)> {
    let waited = CdrStepRow {
        duration_ms: Some(45_000),
        ..named(
            app_step("queue_leave", "600", Some("risposta"), Some("interno 102")),
            "Vendite",
        )
    };
    vec![
        (
            app_step("ivr", "Benvenuto", Some("premuto 2"), Some("coda Vendite")),
            "IVR Benvenuto: premuto 2 → coda Vendite",
        ),
        (
            app_step(
                "ivr",
                "Benvenuto",
                Some("nessuna scelta"),
                Some("interno 100"),
            ),
            "IVR Benvenuto: nessuna scelta → interno 100",
        ),
        (
            app_step(
                "ivr",
                "Benvenuto",
                Some("opzione non valida"),
                Some("riaggancio"),
            ),
            "IVR Benvenuto: opzione non valida → riaggancio",
        ),
        (
            app_step(
                "ring_group",
                "Commerciale",
                Some("risposto"),
                Some("interno 101"),
            ),
            "Ring group Commerciale: risposto da interno 101",
        ),
        (
            app_step(
                "ring_group",
                "Commerciale",
                Some("nessuna risposta"),
                Some("coda Vendite"),
            ),
            "Ring group Commerciale: nessuna risposta → coda Vendite",
        ),
        (
            named(app_step("queue_enter", "600", None, None), "Vendite"),
            "Coda Vendite: in attesa",
        ),
        (
            waited,
            "Coda Vendite: attesa 45 s → risposto da interno 102",
        ),
        (
            named(
                app_step(
                    "queue_leave",
                    "600",
                    Some("tempo massimo"),
                    Some("riaggancio"),
                ),
                "Vendite",
            ),
            "Coda Vendite: tempo massimo → riaggancio",
        ),
        (
            named(
                app_step(
                    "queue_leave",
                    "600",
                    Some("nessun operatore"),
                    Some("interno 100"),
                ),
                "Vendite",
            ),
            "Coda Vendite: nessun operatore → interno 100",
        ),
        (
            named(
                app_step(
                    "follow_me",
                    "100",
                    Some("risposto"),
                    Some("numero 333 ••• •567"),
                ),
                "passo 2",
            ),
            "Follow-me di 100: passo 2 (cellulare) → risposto",
        ),
        (
            named(
                app_step("follow_me", "100", None, Some("interno 102")),
                "passo 1",
            ),
            "Follow-me di 100: passo 1 (interno 102)",
        ),
        (
            app_step("follow_me", "100", Some("nessuna risposta"), None),
            "Follow-me di 100: nessuna risposta",
        ),
        (
            app_step("sound", "Chiusura", None, None),
            "Audio Chiusura e riaggancio",
        ),
        (
            CdrStepRow {
                external: true,
                ..app_step("external_refused", "333 ••• •567", None, Some("base"))
            },
            "Uscita esterna verso 333 ••• •567 rifiutata (classe base)",
        ),
        (
            app_step("hop_limit", "Vendite", None, Some("queue")),
            "Limite di salti raggiunto: coda Vendite",
        ),
    ]
}

#[test]
fn app_steps_have_the_spec_sentences() {
    for (step, expected) in app_steps() {
        assert_eq!(step_sentence(&step), expected);
    }
}

#[test]
fn app_steps_have_named_columns() {
    let columns = |step: &CdrStepRow| {
        let [_, kind, object, result, _] = step_columns(step);
        (kind, object, result)
    };
    let expected = [
        ("IVR", "Benvenuto", "premuto 2 → coda Vendite"),
        ("IVR", "Benvenuto", "nessuna scelta → interno 100"),
        ("IVR", "Benvenuto", "opzione non valida → riaggancio"),
        ("Ring group", "Commerciale", "risposto da interno 101"),
        (
            "Ring group",
            "Commerciale",
            "nessuna risposta → coda Vendite",
        ),
        ("Ingresso in coda", "Vendite (600)", ""),
        (
            "Uscita dalla coda",
            "Vendite (600)",
            "risposto da interno 102",
        ),
        (
            "Uscita dalla coda",
            "Vendite (600)",
            "tempo massimo → riaggancio",
        ),
        (
            "Uscita dalla coda",
            "Vendite (600)",
            "nessun operatore → interno 100",
        ),
        ("Follow-me", "100, passo 2 (cellulare)", "risposto"),
        ("Follow-me", "100, passo 1 (interno 102)", ""),
        ("Follow-me", "100", "nessuna risposta"),
        ("Audio", "Chiusura", "riaggancio"),
        ("Uscita esterna rifiutata", "333 ••• •567", "classe base"),
        ("Limite di salti", "coda Vendite", ""),
    ];
    let steps = app_steps();
    assert_eq!(steps.len(), expected.len());
    for ((step, _), (kind, object, result)) in steps.iter().zip(expected) {
        assert_eq!(
            columns(step),
            (kind.to_string(), object.to_string(), result.to_string())
        );
    }
}

/// La linea del tempo usa la frase condivisa, non il ramo generico
/// `kind: subject`.
#[test]
fn timeline_shows_app_steps_with_their_sentence() {
    for (step, expected) in app_steps() {
        let kind = step.kind.clone();
        let mut call = row(false);
        call.steps = vec![step];
        let html = render_path(call, PathViewChoice::Timeline);
        let text = visible_text(&html);
        assert!(text.contains(expected), "{expected}: {text}");
        assert!(!text.contains(&format!("{kind}:")), "{kind}: {text}");
    }
}

/// Un record precedente, senza nome della coda, si legge come prima.
#[test]
fn queue_steps_without_a_name_are_unchanged() {
    let enter = step(0, "queue_enter", "600");
    assert_eq!(step_sentence(&enter), "Coda 600: in attesa");
    let leave = CdrStepRow {
        outcome: Some("risposta".to_string()),
        duration_ms: Some(9_000),
        ..step(9_000, "queue_leave", "600")
    };
    assert_eq!(step_sentence(&leave), "Uscita dalla coda: attesa totale 9s");
    assert_eq!(step_columns(&leave)[2], "600");
    assert_eq!(step_columns(&leave)[3], "risposta");
}

/// Senza il nome (coda sparita) restano motivo, destinazione, chi ha risposto
/// e il tono dell'uscita: decide l'esito, non la presenza del nome.
#[test]
fn queue_exit_without_a_name_keeps_reason_and_tone() {
    let timeout = app_step(
        "queue_leave",
        "600",
        Some("tempo massimo"),
        Some("riaggancio"),
    );
    assert_eq!(
        step_sentence(&timeout),
        "Coda 600: tempo massimo → riaggancio"
    );
    assert_eq!(step_columns(&timeout)[3], "tempo massimo → riaggancio");
    let answered = CdrStepRow {
        duration_ms: Some(45_000),
        ..app_step("queue_leave", "600", Some("risposta"), Some("interno 102"))
    };
    assert_eq!(
        step_sentence(&answered),
        "Coda 600: attesa 45 s → risposto da interno 102"
    );
    let render = |step: CdrStepRow| {
        let mut call = row(false);
        call.steps = vec![step];
        render_path(call, PathViewChoice::Timeline)
    };
    let unnamed = render(timeout.clone());
    let with_name = render(named(timeout, "Vendite")).replace("Vendite", "600");
    assert_eq!(unnamed, with_name);
}

/// Passaggi di parcheggio, paging e filtro segretaria (Fase 2, pezzo 4).
fn service_steps() -> Vec<(CdrStepRow, &'static str, [&'static str; 3])> {
    let lot = |kind: &str| named(step(1_000, kind, "701"), "auto");
    vec![
        (
            lot("parked"),
            "Parcheggiata nello slot 701 (lotto auto)",
            ["Parcheggiata", "slot 701 (lotto auto)", ""],
        ),
        (
            CdrStepRow {
                from: Some("102".to_string()),
                ..lot("retrieved")
            },
            "Ripresa dallo slot 701 da 102",
            ["Ripresa", "slot 701 (lotto auto)", "da 102"],
        ),
        (
            lot("park_timeout"),
            "Timeout parcheggio: slot 701 (lotto auto)",
            ["Timeout parcheggio", "slot 701 (lotto auto)", ""],
        ),
        (
            step(1_000, "paging", "tutti"),
            "Paging tutti",
            ["Paging", "tutti", ""],
        ),
        (
            step(1_000, "screened", "102"),
            "Filtrata: filtro segretaria dell'interno 102",
            ["Filtrata", "interno 102", ""],
        ),
        (
            CdrStepRow {
                from: Some("103".to_string()),
                ..step(1_000, "passed_by_secretary", "102")
            },
            "Passata dalla segretaria 103 all'interno 102",
            ["Passata dalla segretaria", "interno 102", "da 103"],
        ),
    ]
}

#[test]
fn call_service_steps_have_sentences_and_columns() {
    for (step, sentence, [kind, object, result]) in service_steps() {
        assert_eq!(step_sentence(&step), sentence);
        let [_, label, shown, outcome, _] = step_columns(&step);
        assert_eq!(
            (label.as_str(), shown.as_str(), outcome.as_str()),
            (kind, object, result)
        );
    }
}

#[test]
fn timeline_shows_call_service_steps_with_their_sentence() {
    for (step, expected, _) in service_steps() {
        let kind = step.kind.clone();
        let mut call = row(false);
        call.steps = vec![step];
        let html = render_path(call, PathViewChoice::Timeline);
        let text = visible_text(&html);
        assert!(text.contains(expected), "{expected}: {text}");
        assert!(!text.contains(&format!("{kind}:")), "{kind}: {text}");
    }
}
