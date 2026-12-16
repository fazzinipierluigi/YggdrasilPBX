//! Servizio del portafoglio credenziali (Fase 5, pezzo 1): per ora solo i
//! tipi del servizio, che i Task successivi riempiono con le operazioni
//! (spec `2026-12-16-phase5-vault-design.md`, §7).
//!
//! Il valore di un segreto non esce mai: le viste portano `value_set`,
//! `value_hint` e `value_updated_at`. I tipi che portano un valore
//! ([`NewVaultSecret`]) hanno un `Debug` scritto a mano che scrive `***`.

use mongodb::bson::DateTime;
use yggdrasil_vault::{Reference, SecretKind};
use zeroize::Zeroizing;

/// Al più 500 segreti per tenant (409 `limit_reached`).
pub const MAX_SECRETS_PER_TENANT: u64 = 500;

/// Lunghezza massima del valore, in byte.
pub const MAX_VALUE_BYTES: usize = 8192;

/// Segreto come lo vedono API, pannello e TUI: mai il valore. `Debug` a
/// mano: `value_hint` non va in un log.
#[derive(Clone, PartialEq)]
pub struct VaultSecretView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: SecretKind,
    pub username: Option<String>,
    /// Sempre vero dopo la creazione.
    pub value_set: bool,
    /// Ultimi 4 caratteri se il valore ha almeno 16 caratteri, altrimenti
    /// vuoto. Mai nei log.
    pub value_hint: String,
    pub value_updated_at: DateTime,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

impl std::fmt::Debug for VaultSecretView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultSecretView")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value_set", &self.value_set)
            .field("value_hint", &"***")
            .finish_non_exhaustive()
    }
}

/// Dettaglio: la vista più `decryptable` (il valore si decifra con la chiave
/// corrente) e chi usa il segreto.
#[derive(Debug, Clone, PartialEq)]
pub struct VaultSecretDetail {
    pub view: VaultSecretView,
    pub decryptable: bool,
    pub used_by: Vec<Reference>,
}

/// Nuovo segreto: il valore è in memoria azzerata.
pub struct NewVaultSecret {
    pub name: String,
    pub description: String,
    pub kind: SecretKind,
    pub username: Option<String>,
    pub value: Zeroizing<String>,
}

impl std::fmt::Debug for NewVaultSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewVaultSecret")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value", &"***")
            .finish_non_exhaustive()
    }
}

/// Modifica: mai `kind` né `value`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultSecretPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub username: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_secret_debug_hides_the_value() {
        let new = NewVaultSecret {
            name: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value: Zeroizing::new("valore-segreto-MARKER".to_string()),
        };
        let text = format!("{new:?} {new:#?}");
        assert!(!text.contains("MARKER"), "{text}");
        assert!(text.contains("crm") && text.contains("***"), "{text}");
    }

    #[test]
    fn view_and_detail_debug_hide_the_hint() {
        let view = VaultSecretView {
            id: "i".into(),
            name: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value_set: true,
            value_hint: "H1NT".into(),
            value_updated_at: DateTime::now(),
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
        };
        let detail = VaultSecretDetail {
            view: view.clone(),
            decryptable: true,
            used_by: vec![],
        };
        let text = format!("{view:?} {view:#?} {detail:?} {detail:#?}");
        assert!(!text.contains("H1NT"), "{text}");
        assert!(text.contains("crm") && text.contains("***"), "{text}");
    }

    #[test]
    fn limits_are_the_documented_ones() {
        assert_eq!(MAX_SECRETS_PER_TENANT, 500);
        assert_eq!(MAX_VALUE_BYTES, 8192);
    }
}
