//! Primitiva riusabile di download, verifica firma (ed25519 via `zipsign-api`) e
//! installazione versionata (directory `versions/<component>/<version>/` +
//! symlink `current`, rename atomico). Pensata per essere riusata sia dal
//! provisioning iniziale di Asterisk ([`yggdrasil-asterisk-supervisor`]) sia
//! dal futuro self-update di `yggdrasil` stesso (ADR-0004). Vedi
//! `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod error;
mod install;

pub use error::UpdaterError;
pub use install::{InstalledVersion, VersionedInstall, current_version, install_from_url};
