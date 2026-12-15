//! Tipi che viaggiano fra server, UI e TUI, definiti una volta sola.
//!
//! Crate foglia (solo `serde`, `time` e, con la feature `openapi`,
//! `utoipa`): server, telephony, UI e TUI dipendono da lui e ri-esportano i
//! tipi dal percorso di prima. I moduli per dominio hanno gli stessi nomi
//! di `yggdrasil-ui/src/server/`.

pub mod mac;
mod timestamp;

pub use timestamp::Timestamp;

// `utoipa` serve ai `ToSchema` dei tipi dei corpi della v1, che arrivano coi
// domini (task W2-W6). `Timestamp` non ne ha uno: i campi data tengono il
// loro `#[schema(value_type = Option<String>, format = DateTime)]`.
#[cfg(feature = "openapi")]
use utoipa as _;
