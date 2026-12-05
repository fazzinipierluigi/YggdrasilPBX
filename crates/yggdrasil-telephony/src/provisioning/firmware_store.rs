//! Libreria dei firmware nel database di controllo: collezione `firmware`
//! e predefiniti di piattaforma in `platform_config/_id: "firmware"`
//! (spec §7.3, §7.4, §7.6). Le funzioni dell'archivio arrivano nel Task 5.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use yggdrasil_db::MigrationSet;

/// Collezione della libreria nel database di controllo (esclusa dal backup).
pub const FIRMWARE_COLLECTION: &str = "firmware";
/// `_id` del documento dei predefiniti in `platform_config`.
pub const PLATFORM_FIRMWARE_ID: &str = "firmware";

/// Versione predefinita per modello (`"<vendor>/<modello>"` → versione).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareDefaults {
    #[serde(default)]
    pub defaults: BTreeMap<String, String>,
}

/// Migrazioni del database di controllo per la libreria dei firmware; i
/// passi (versione 1: indice unico su `short_id`, indice su `vendor`)
/// arrivano nel Task 5.
pub const FIRMWARE_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-firmware",
    steps: &[],
};
