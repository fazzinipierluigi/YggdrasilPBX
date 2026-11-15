//! Listino e limite di chiamate nel dettaglio del trunk, come le schede
//! della pagina web: si vedono con `Trunks: Lettura` e si cambiano con
//! `Trunks: Scrittura`. ↑↓ sceglie una riga del listino; `n`, `m` e `x`
//! aggiungono, modificano e tolgono una riga salvando il listino intero
//! (`trunk_tariff_set`), `l` cambia il limite (`trunk_limit_set`). Importi
//! e controlli sono quelli della web (`yggdrasil_ui::routing`).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;

use yggdrasil_ui::pages::trunk_pricing::{LIMIT_DESCRIPTION, LIMIT_HINT, TARIFF_DESCRIPTION};
use yggdrasil_ui::routing::{
    CONCURRENT_CALLS_LABEL, LIMIT_TITLE, NO_LIMIT, NO_TARIFF, TariffDraft, format_amount,
    parse_amount, parse_max_channels, parse_tariff, to_json,
};
use yggdrasil_ui::server::{ManageError, TariffLine, TrunkPricingView};

use crate::protocol::Op;
use crate::ui::app::{Effects, Overlay, Submit};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DetailKey, fit, form_overlay, heading, item};

/// Che cosa salva un modulo del listino o del limite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PricingSave {
    /// Una riga del listino: `index` quella modificata, `None` una nuova;
    /// le altre restano come sono.
    Tariff {
        trunk: String,
        lines: Vec<TariffLine>,
        index: Option<usize>,
    },
    Limit {
        trunk: String,
    },
}

const AMOUNT_HINT: &str =
    "In unità della valuta, con al massimo quattro decimali, per esempio 0,0150.";

/// Limite e intestazione del listino, prima delle righe.
pub fn lines(pricing: Option<&TrunkPricingView>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    let Some(pricing) = pricing else {
        lines.push(Line::styled("Lettura di listino e limite…", muted_style()));
        return lines;
    };
    lines.push(heading(LIMIT_TITLE));
    lines.push(Line::styled(LIMIT_DESCRIPTION, muted_style()));
    lines.push(item(
        &format!("  {CONCURRENT_CALLS_LABEL}"),
        pricing
            .max_channels
            .map_or_else(|| NO_LIMIT.to_string(), |limit| limit.to_string()),
    ));
    lines.push(Line::raw(""));
    lines.push(heading(&format!("Listino ({})", pricing.tariff.len())));
    lines.push(Line::styled(TARIFF_DESCRIPTION, muted_style()));
    if pricing.tariff.is_empty() {
        lines.push(Line::raw(NO_TARIFF));
    } else {
        lines.push(Line::styled(
            format!("  {} {} Scatto", fit("Prefisso", 10), fit("Al minuto", 10)),
            muted_style(),
        ));
    }
    lines
}

/// Una riga per prefisso.
pub fn items(pricing: Option<&TrunkPricingView>) -> Vec<Line<'static>> {
    pricing
        .map(|pricing| {
            pricing
                .tariff
                .iter()
                .map(|line| {
                    Line::raw(format!(
                        "{} {} {}",
                        fit(&line.prefix, 10),
                        fit(&format_amount(line.per_minute), 10),
                        format_amount(line.setup)
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn hints(cursor: Option<usize>) -> Vec<KeyHint> {
    let mut hints = vec![("l", "limite"), ("n", "nuova riga")];
    if cursor.is_some() {
        hints.push(("m", "modifica riga"));
        hints.push(("x", "togli riga"));
    }
    hints
}

fn tariff_form(trunk: &str, lines: &[TariffLine], index: Option<usize>) -> Overlay {
    let current = index
        .and_then(|index| lines.get(index))
        .map(TariffDraft::from_line)
        .unwrap_or_default();
    let title = match index {
        Some(_) => format!("Riga {} del listino di {trunk}", current.prefix),
        None => format!("Nuova riga del listino di {trunk}"),
    };
    Overlay::Form(form_overlay(
        vec![TARIFF_DESCRIPTION.to_string()],
        Form::new(
            &title,
            vec![
                Field::text("prefix", "Prefisso")
                    .with_value(current.prefix)
                    .max_chars(20)
                    .hint("Solo cifre, per esempio 39 o 393: vale il prefisso più lungo."),
                Field::text("per_minute", "Al minuto")
                    .with_value(current.per_minute)
                    .max_chars(12)
                    .hint(AMOUNT_HINT),
                Field::text("setup", "Scatto")
                    .with_value(current.setup)
                    .max_chars(12)
                    .hint(AMOUNT_HINT),
            ],
        ),
        Submit::Pricing(PricingSave::Tariff {
            trunk: trunk.to_string(),
            lines: lines.to_vec(),
            index,
        }),
    ))
}

fn limit_form(trunk: &str, limit: Option<u32>) -> Overlay {
    Overlay::Form(form_overlay(
        vec![LIMIT_DESCRIPTION.to_string()],
        Form::new(
            &format!("{LIMIT_TITLE} di {trunk}"),
            vec![
                Field::text("max_channels", CONCURRENT_CALLS_LABEL)
                    .with_value(limit.map(|limit| limit.to_string()).unwrap_or_default())
                    .max_chars(4)
                    .hint(LIMIT_HINT),
            ],
        ),
        Submit::Pricing(PricingSave::Limit {
            trunk: trunk.to_string(),
        }),
    ))
}

/// Tasti del listino e del limite del trunk `trunk`.
pub fn key(
    key: KeyEvent,
    trunk: &str,
    pricing: &TrunkPricingView,
    cursor: Option<usize>,
) -> Option<DetailKey> {
    let overlay = |overlay: Overlay| Some(DetailKey::Effects(Box::new(Effects::overlay(overlay))));
    match (key.code, cursor) {
        (KeyCode::Char('l'), _) => overlay(limit_form(trunk, pricing.max_channels)),
        (KeyCode::Char('n'), _) => overlay(tariff_form(trunk, &pricing.tariff, None)),
        (KeyCode::Char('m'), Some(index)) => {
            overlay(tariff_form(trunk, &pricing.tariff, Some(index)))
        }
        (KeyCode::Char('x'), Some(index)) => {
            let line = pricing.tariff.get(index)?;
            let mut rest = pricing.tariff.clone();
            rest.remove(index);
            overlay(Overlay::Confirm(Confirm::new(
                format!("Togliere la riga {} dal listino di {trunk}?", line.prefix),
                vec![format!(
                    "Al minuto {}, scatto {}.",
                    format_amount(line.per_minute),
                    format_amount(line.setup)
                )],
                "togli",
                Then::Call {
                    op: Box::new(Op::TrunkTariffSet {
                        name: trunk.to_string(),
                        tariff: to_json(&rest),
                    }),
                    done: format!("Riga tolta dal listino di {trunk}"),
                },
            )))
        }
        _ => None,
    }
}

pub fn op(save: &PricingSave, form: &Form) -> Result<Op, ManageError> {
    Ok(match save {
        PricingSave::Tariff {
            trunk,
            lines,
            index,
        } => {
            let at = |field: &'static str| move |message: &str| ManageError::at(field, message);
            // Prima gli importi della riga scritta, ognuno sul suo campo; poi
            // il listino intero (i prefissi ripetuti), come la web.
            parse_amount(form.value("per_minute")).map_err(at("per_minute"))?;
            parse_amount(form.value("setup")).map_err(at("setup"))?;
            let row = TariffDraft {
                prefix: form.value("prefix").to_string(),
                per_minute: form.value("per_minute").to_string(),
                setup: form.value("setup").to_string(),
            };
            let mut drafts: Vec<TariffDraft> = lines.iter().map(TariffDraft::from_line).collect();
            match index.and_then(|index| drafts.get_mut(index)) {
                Some(old) => *old = row,
                None => drafts.push(row),
            }
            let tariff = parse_tariff(&drafts).map_err(at("prefix"))?;
            Op::TrunkTariffSet {
                name: trunk.clone(),
                tariff: to_json(&tariff),
            }
        }
        PricingSave::Limit { trunk } => {
            let value = form.value("max_channels").trim();
            parse_max_channels(value)
                .map_err(|message| ManageError::at("max_channels", message))?;
            Op::TrunkLimitSet {
                name: trunk.clone(),
                max_channels: value.to_string(),
            }
        }
    })
}

pub fn done(save: &PricingSave) -> String {
    match save {
        PricingSave::Tariff { trunk, .. } => format!("Listino di {trunk} salvato"),
        PricingSave::Limit { trunk } => format!("{LIMIT_TITLE} di {trunk} salvato"),
    }
}
