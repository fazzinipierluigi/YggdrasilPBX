//! Pezzi comuni del disegno: misura minima, barra dei tasti, riquadri
//! centrati, indicatori di stato.

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

use yggdrasil_ui::pages::dashboard::{asterisk_state_label, mongo_label};

use crate::protocol::Identity;
use crate::ui::app::{Ctx, Focus, FormOverlay, Main, Notice};
use crate::ui::form::wrapped_rows;

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;
/// Testo mostrato sotto la misura minima.
pub const TOO_SMALL: &str = "Terminale troppo piccolo (minimo 80×24)";

/// Un tasto e cosa fa, per la barra in basso e per l'aiuto.
pub type KeyHint = (&'static str, &'static str);

pub fn too_small(area: Rect) -> bool {
    area.width < MIN_WIDTH || area.height < MIN_HEIGHT
}

pub fn render_too_small(frame: &mut Frame) {
    let area = frame.area();
    let rows = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(2),
        Constraint::Fill(1),
    ])
    .split(area);
    if let Some(row) = rows.get(1) {
        frame.render_widget(
            Paragraph::new(TOO_SMALL)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            *row,
        );
    }
}

/// Riquadro di `width`×`height` al centro di `area`, mai più grande di essa.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

pub fn key_style() -> Style {
    Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
}

pub fn error_style() -> Style {
    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)
}

pub fn ok_style() -> Style {
    Style::new().fg(Color::Green)
}

pub fn muted_style() -> Style {
    Style::new().fg(Color::DarkGray)
}

/// Spans di una lista di tasti: tasto evidenziato e descrizione.
pub fn hint_spans(hints: &[KeyHint]) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for (index, (key, label)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(
            *key,
            Style::new().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(format!(" {label}")));
    }
    spans
}

/// Riga dei tasti con `right` allineati a destra.
pub fn render_key_line(frame: &mut Frame, area: Rect, left: &[KeyHint], right: &[KeyHint]) {
    let right_line = Line::from(hint_spans(right));
    let right_width = u16::try_from(right_line.width()).unwrap_or(u16::MAX);
    let [left_area, right_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(right_width.saturating_add(1)),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(Line::from(hint_spans(left))), left_area);
    frame.render_widget(
        Paragraph::new(right_line).alignment(Alignment::Right),
        right_area,
    );
}

/// Pallino colorato seguito dall'etichetta: lo stato non è mai affidato al
/// solo colore.
pub fn status_spans(label: &str, ok: Option<bool>) -> Vec<Span<'static>> {
    let color = match ok {
        Some(true) => Color::Green,
        Some(false) => Color::Red,
        None => Color::Yellow,
    };
    vec![
        Span::styled("●", Style::new().fg(color)),
        Span::raw(format!(" {label}")),
    ]
}

/// Finestra sopra il contenuto: pulisce l'area e disegna il bordo con il
/// titolo; restituisce l'area interna.
pub fn popup(frame: &mut Frame, area: Rect, title: &str) -> Rect {
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(format!(" {title} "));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

/// Testo a capo automatico.
pub fn wrapped<'a>(text: impl Into<Text<'a>>) -> Paragraph<'a> {
    Paragraph::new(text).wrap(Wrap { trim: false })
}

/// Finestra d'aiuto con l'elenco dei tasti.
pub fn render_help(frame: &mut Frame, sections: &[(&str, Vec<KeyHint>)]) {
    let mut lines: Vec<Line> = Vec::new();
    for (title, hints) in sections {
        if hints.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }
        lines.push(Line::styled(
            (*title).to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        ));
        for (key, label) in hints {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {key:<16}"),
                    Style::new().add_modifier(Modifier::BOLD),
                ),
                Span::raw(*label),
            ]));
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled("Esc chiude l'aiuto", muted_style()));
    let height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    let area = centered(frame.area(), 64, height);
    let inner = popup(frame, area, "Aiuto");
    frame.render_widget(wrapped(lines), inner);
}

/// Schermata con un titolo e qualche riga, uscita con `q`.
pub fn render_message(frame: &mut Frame, title: &str, lines: &[String]) {
    let lines: Vec<Line> = lines.iter().map(|l| Line::raw(l.clone())).collect();
    crate::ui::service_down::render_screen(frame, title, lines, &[]);
}

fn identity_label(identity: &Identity) -> String {
    match identity {
        Identity::Platform { username } => format!("piattaforma ({username})"),
        Identity::Tenant {
            tenant, username, ..
        } => format!("{tenant} ({username})"),
    }
}

/// Guscio dopo il login: barra in alto con identità e stato di Asterisk e
/// MongoDB, menu a sinistra, contenuto a destra, avviso e tasti in basso.
pub fn render_main(frame: &mut Frame, main: &Main, now: Instant, notice: Option<&Notice>) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let [top, body, notice_area, keys_a, keys_b] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    // Barra in alto.
    let identity = identity_label(&main.identity);
    let status_line = |compact: bool| -> Line<'static> {
        let mut right: Vec<Span> = Vec::new();
        if let Some(status) = &main.system.status {
            let (label, ok) = asterisk_state_label(&status.asterisk.state);
            right.push(Span::raw("Asterisk "));
            right.extend(status_spans(label, ok));
            // Compatto come nella bozza della spec ("Mongo ● ok").
            let (name, mongo) = match (compact, status.mongo_ok) {
                (false, ok) => ("  MongoDB ", mongo_label(ok)),
                (true, true) => ("  Mongo ", "ok"),
                (true, false) => ("  Mongo ", "non raggiungibile"),
            };
            right.push(Span::raw(name));
            right.extend(status_spans(mongo, Some(status.mongo_ok)));
        } else if main.system.enabled && main.system.error.is_some() {
            right.push(Span::styled("Stato non disponibile", error_style()));
        }
        Line::from(right)
    };
    let full = Line::from(vec![
        Span::styled("Yggdrasil PBX", bold),
        Span::raw(format!(" ─ {identity}")),
    ]);
    let short = Line::styled(identity, bold);
    let width = usize::from(top.width);
    let fits = |left: &Line, right: &Line| left.width() + right.width() + 2 <= width;
    // Senza spazio per tutto, prima il nome del prodotto e poi le parole
    // lunghe dello stato lasciano il posto; l'identità resta.
    let (left, right) = {
        let wide = status_line(false);
        if fits(&full, &wide) {
            (full, wide)
        } else if fits(&short, &wide) {
            (short, wide)
        } else {
            (short, status_line(true))
        }
    };
    let right_width = u16::try_from(right.width()).unwrap_or(u16::MAX);
    let [left_area, right_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(right_width.saturating_add(1)),
    ])
    .areas(top);
    frame.render_widget(Paragraph::new(left), left_area);
    frame.render_widget(
        Paragraph::new(right).alignment(Alignment::Right),
        right_area,
    );

    // Menu e contenuto.
    let [menu_area, content_area] =
        Layout::horizontal([Constraint::Length(16), Constraint::Fill(1)]).areas(body);
    let menu_lines: Vec<Line> = main
        .menu
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let open = *section == main.open;
            let marker = if open { "▸ " } else { "  " };
            let mut style = Style::new();
            if open {
                style = style.add_modifier(Modifier::BOLD);
            }
            if index == main.cursor && main.focus == Focus::Menu {
                style = style.add_modifier(Modifier::REVERSED);
            }
            Line::styled(format!("{marker}{}", section.label()), style)
        })
        .collect();
    frame.render_widget(
        Paragraph::new(menu_lines).block(Block::new().borders(Borders::RIGHT)),
        menu_area,
    );
    // Una colonna di margine dal bordo del menu.
    let [_, content_area] =
        Layout::horizontal([Constraint::Length(1), Constraint::Fill(1)]).areas(content_area);
    let [title_area, inner] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(content_area);
    let mut title_style = bold;
    if main.focus == Focus::Content {
        title_style = title_style.add_modifier(Modifier::UNDERLINED);
    }
    frame.render_widget(
        Paragraph::new(Line::styled(main.open.title(), title_style)),
        title_area,
    );
    let ctx = Ctx {
        identity: &main.identity,
        now,
        can_stop_service: main.can_stop_service,
        system: &main.system,
    };
    main.content.render(frame, inner, &ctx);

    // Avviso e tasti.
    if let Some(notice) = notice {
        let style = if notice.error {
            error_style()
        } else {
            ok_style()
        };
        frame.render_widget(
            Paragraph::new(Line::styled(notice.shown(), style)),
            notice_area,
        );
    }
    let section_keys = main.content.keys(&ctx);
    if main.content.captures_input() {
        render_key_line(frame, keys_a, &section_keys, &[]);
        return;
    }
    let nav: &[KeyHint] = match main.focus {
        Focus::Menu => &[("↑↓", "muovi"), ("Invio", "apri"), ("Tab", "contenuto")],
        Focus::Content => &[("Tab", "menu")],
    };
    render_key_line(frame, keys_a, nav, &[("?", "aiuto"), ("q", "esci")]);
    render_key_line(frame, keys_b, &section_keys, &[]);
}

/// Righe di `text` a capo in una finestra larga 66 colonne utili (stima).
fn text_rows(text: &str) -> usize {
    wrapped_rows(text, 66)
}

/// Modulo in una finestra: spiegazione, campi (che scorrono), suggerimento
/// del campo con il fuoco, anteprima, tasti. Spiegazione, suggerimento e
/// tasti restano sempre visibili.
pub fn render_form_overlay(frame: &mut Frame, overlay: &FormOverlay) {
    let intro_rows: usize = overlay.intro.iter().map(|l| text_rows(l)).sum();
    let field_rows: usize = overlay
        .form
        .fields()
        .iter()
        .map(|f| {
            let row = format!("{}  {}  ", f.label, f.shown());
            // Un campo multilinea ha in più la sua finestra di righe.
            text_rows(&row)
                + f.multiline_rows().map_or(0, usize::from)
                + f.error
                    .as_deref()
                    .map_or(0, |e| text_rows(&format!("   ↳ {e}")))
        })
        .sum::<usize>()
        + overlay.form.error().map_or(0, |e| text_rows(e) + 1);
    // Spazio per il suggerimento più lungo: il fuoco si sposta.
    let hint_rows = overlay
        .form
        .fields()
        .iter()
        .flat_map(|f| {
            f.hint
                .iter()
                .chain(f.option_hints.iter().map(|(_, hint)| hint))
                .map(|hint| text_rows(hint) + 1)
        })
        .max()
        .unwrap_or(0);
    let preview = overlay.submit.preview(&overlay.form);
    let preview_rows: usize = preview.iter().map(|l| text_rows(l)).sum();
    let rows = intro_rows + field_rows + hint_rows + preview_rows + 3;
    let height = u16::try_from(rows).unwrap_or(u16::MAX).saturating_add(2);
    let area = centered(frame.area(), 72, height);
    let inner = popup(frame, area, &overlay.form.title);
    let width = usize::from(inner.width);
    let to_height = |rows: usize| u16::try_from(rows).unwrap_or(u16::MAX);
    let intro_height = if intro_rows == 0 { 0 } else { intro_rows + 1 };
    let hint = overlay.form.focused_hint();
    let hint_height = hint.map_or(0, |h| wrapped_rows(h, width) + 1);
    let preview_height: usize = preview.iter().map(|l| wrapped_rows(l, width)).sum();
    let [intro, fields, hint_area, preview_area, keys] = Layout::vertical([
        Constraint::Length(to_height(intro_height)),
        Constraint::Min(1),
        Constraint::Length(to_height(hint_height)),
        Constraint::Length(to_height(preview_height)),
        Constraint::Length(1),
    ])
    .areas(inner);
    let intro_lines: Vec<Line> = overlay
        .intro
        .iter()
        .map(|l| Line::styled(l.clone(), muted_style()))
        .collect();
    frame.render_widget(wrapped(intro_lines), intro);
    overlay.form.render(frame, fields);
    if let Some(hint) = hint {
        frame.render_widget(
            wrapped(vec![
                Line::raw(""),
                Line::styled(hint.to_string(), muted_style()),
            ]),
            hint_area,
        );
    }
    let preview_lines: Vec<Line> = preview.into_iter().map(Line::raw).collect();
    frame.render_widget(wrapped(preview_lines), preview_area);
    if overlay.busy {
        frame.render_widget(Paragraph::new("Invio in corso…"), keys);
    } else {
        // Nel campo multilinea `Invio` va a capo: si conferma con Ctrl+S.
        let multiline = overlay
            .form
            .focused()
            .and_then(|name| overlay.form.field(name))
            .is_some_and(|field| field.multiline_rows().is_some());
        let hints: &[KeyHint] = if multiline {
            &[
                ("Ctrl+S", "conferma"),
                ("Invio", "a capo"),
                ("Tab", "campo dopo"),
                ("Esc", "annulla"),
            ]
        } else {
            &[("Invio", "conferma"), ("Esc", "annulla")]
        };
        render_key_line(frame, keys, hints, &[]);
    }
}
