//! Primitiva riusabile di download, verifica firma e installazione versionata —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod error;
mod install;

pub use error::UpdaterError;
pub use install::{InstalledVersion, VersionedInstall, current_version, install_from_url};
