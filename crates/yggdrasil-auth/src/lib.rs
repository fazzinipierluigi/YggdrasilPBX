//! Autenticazione utente (sessione + cookie firmato) e wiring del RBAC
//! esistente in `yggdrasil-acl`. Vedi
//! `docs/superpowers/specs/2026-09-26-auth-rbac-wizard-design.md`.

pub mod app_token;
pub mod bootstrap;
mod error;
mod password;
pub mod personal_token;
pub mod platform_admin;
pub mod session;
pub mod user;
pub mod webhook;

pub use error::AuthError;
pub use password::{DUMMY_PASSWORD_HASH, hash_password, verify_password};
pub use user::{PathView, cdr_path_view, clear_cdr_path_view, set_cdr_path_view};
