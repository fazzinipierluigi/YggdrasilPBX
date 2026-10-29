//! Console di amministrazione locale: protocollo del canale locale (socket
//! Unix) e lettura dei log, condivisi dal server e dalla TUI.

pub mod logtail;
pub mod protocol;

pub use logtail::{LogChunk, LogFollower, tail_lines};
pub use protocol::*;
