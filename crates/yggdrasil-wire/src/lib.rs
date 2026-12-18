//! Tipi che viaggiano fra server, UI e TUI, definiti una volta sola.
//!
//! Crate foglia (solo `serde`, `time` e, con la feature `openapi`,
//! `utoipa`): server, telephony, UI e TUI dipendono da lui e ri-esportano i
//! tipi dal percorso di prima. I moduli per dominio hanno gli stessi nomi
//! di `yggdrasil-ui/src/server/`.

pub mod actuators;
pub mod call_apps;
pub mod classes;
pub mod conferences;
pub mod contacts;
pub mod cti;
pub mod destination;
pub mod dynamic_routes;
pub mod extensions;
pub mod firmware;
pub mod flow;
pub mod mac;
pub mod personal_contacts;
pub mod phone_files;
pub mod phone_keys;
pub mod phones;
pub mod provisioning;
pub mod recordings;
pub mod scripts;
pub mod security;
pub mod sip_tls;
pub mod status;
mod timestamp;
pub mod users;
pub mod voicemail;
pub mod wire_name;

pub use timestamp::Timestamp;

use serde::{Deserialize, Deserializer};

/// Elenco in lettura: un elemento che questa versione non conosce (servizio
/// più nuovo della TUI) si scarta, gli altri restano, come facevano le copie
/// della TUI. Agisce solo in lettura e non cambia lo schema OpenAPI (utoipa
/// non legge `deserialize_with`).
pub(crate) fn known_only<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Read<T> {
        Known(T),
        Unknown(serde::de::IgnoredAny),
    }
    Ok(Vec::<Read<T>>::deserialize(d)?
        .into_iter()
        .filter_map(|item| match item {
            Read::Known(item) => Some(item),
            Read::Unknown(_) => None,
        })
        .collect())
}
