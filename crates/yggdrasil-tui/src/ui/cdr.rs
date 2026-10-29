//! Sezione CDR: posto riservato, arriva con il pezzo 4 della Fase 1.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;

use crate::ui::layout::{muted_style, wrapped};

pub const CDR_PLACEHOLDER: &str = "CDR — disponibile in un prossimo aggiornamento";

pub fn render(frame: &mut Frame, area: Rect) {
    frame.render_widget(
        wrapped(vec![
            Line::raw(CDR_PLACEHOLDER),
            Line::raw(""),
            Line::styled(
                "Registro delle chiamate per tenant, con ricerca, visibile nella UI web e qui.",
                muted_style(),
            ),
        ]),
        area,
    );
}
