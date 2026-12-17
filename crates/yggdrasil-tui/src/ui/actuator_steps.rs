//! Editor dei passi di un attuatore nella TUI (Fase 5, pezzo 2, spec §19).
//! L'editor sta in [`crate::ui::flow_steps`], comune agli instradamenti
//! dinamici (pezzo 3, spec §18): qui restano i nomi di prima, nella
//! modalità degli attuatori.

pub use crate::ui::flow_steps::{
    FlowMode, RowKind, StepsScreen, TreeRow, pack, tree_lines, tree_rows, unpack,
};
