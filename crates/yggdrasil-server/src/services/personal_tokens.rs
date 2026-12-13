//! Servizio dei token personali (Fase 4, pezzo 10): tipi e costanti comuni a
//! ingresso, rotte, pannello e TUI. Le funzioni (creazione, elenchi, revoca,
//! `authenticate`, `effective_level`) arrivano con il Task 2.
//!
//! Il valore del token, il segreto e l'hash non compaiono mai in questi tipi:
//! [`PersonalPrincipal`] porta l'id e il prefisso pubblico, niente altro.

use mongodb::bson::DateTime;
use std::collections::BTreeMap;
use yggdrasil_acl::{GrantEntry, Level, Module};

/// Token personali attivi (non revocati, non scaduti) per utente.
pub const MAX_ACTIVE_PER_USER: u64 = 10;
/// Token personali attivi per tenant.
pub const MAX_ACTIVE_PER_TENANT: u64 = 500;
/// Durata massima di un token dalla creazione, in giorni.
pub const MAX_LIFETIME_DAYS: i64 = 366;
/// Lunghezza massima dell'etichetta, dopo il `trim`.
pub const MAX_LABEL: usize = 60;

/// Chi agisce con un token personale valido, riletto a ogni richiesta (spec
/// §11.2). `own` sono i livelli propri dell'utente dai ruoli assegnati
/// adesso, mai il breakglass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalPrincipal {
    pub user_id: String,
    pub username: String,
    pub token_id: String,
    /// Prefisso pubblico `yggp_<slug>_<id>`.
    pub prefix: String,
    pub expires_at: DateTime,
    /// `None`: il token segue l'utente; `Some`: al più queste voci.
    pub grants: Option<Vec<GrantEntry>>,
    pub own: BTreeMap<Module, Level>,
    pub me_access: bool,
    /// Numero del proprio interno (legato da `extensions.user_id`), se c'è.
    pub extension: Option<String>,
}

/// Perché un token personale non entra (spec §11.3). Il segreto sbagliato, il
/// tenant e l'utente cancellato sono tutti `Unknown`; i casi con `token_id`
/// valgono solo dopo il segreto giusto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonalTokenRejection {
    Unknown,
    Expired { token_id: String },
    Revoked { token_id: String },
    UserDisabled { token_id: String },
    NotAllowed { token_id: String },
    PasswordChangeRequired { token_id: String },
    Internal,
}

/// Chiave del secchiello e del registro dell'ultimo uso in `ApiLimits` per un
/// token personale: `personal:<id>` (le chiavi dei token delle applicazioni
/// restano l'id nudo).
pub fn limit_key(token_id: &str) -> String {
    format!("personal:{token_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_key_is_prefixed() {
        assert_eq!(limit_key("0123456789abcdef"), "personal:0123456789abcdef");
    }
}
