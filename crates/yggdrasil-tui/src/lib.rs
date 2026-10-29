//! Console di amministrazione locale: protocollo del canale locale (socket
//! Unix) e lettura dei log, condivisi dal server e dalla TUI.

pub mod cli;
pub mod client;
pub mod invocation;
pub mod logtail;
pub mod offline;
pub mod protocol;
pub mod service;
pub mod ui;

pub use logtail::{LogChunk, LogFollower, tail_lines};
pub use protocol::*;

pub use cli::{CliMode, TuiOptions, run};
pub use client::{Client, ClientError, Connect, LoginFailure, connect};
pub use invocation::{denied_text, shell_quote, sudo_command};
pub use service::{InitSystem, ServiceAction, detect_init, is_root, run_service, service_command};
