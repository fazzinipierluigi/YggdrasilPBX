//! Tipi che viaggiano fra server, UI e TUI, definiti una volta sola.
//!
//! Crate foglia (solo `serde`, `time` e, con la feature `openapi`,
//! `utoipa`): server, telephony, UI e TUI dipendono da lui e ri-esportano i
//! tipi dal percorso di prima. I moduli per dominio hanno gli stessi nomi
//! di `yggdrasil-ui/src/server/`.

pub mod mac;
pub mod phone_files;
pub mod phone_keys;
pub mod phones;
mod timestamp;
pub mod wire_name;

pub use timestamp::Timestamp;
