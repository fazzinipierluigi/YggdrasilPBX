//! Token personali degli utenti (spec Fase 4, pezzo 10, §8): documento
//! salvato in `personal_tokens` e nomi degli indici. Forma del token, hash del
//! segreto e lettura stanno in [`crate::app_token`], generalizzati sul
//! prefisso (`yggp`); le regole (chi crea, limiti, stato) nei servizi del
//! server.
//!
//! Il valore del token e il segreto non si salvano mai e non compaiono in
//! nessun `Debug`: nel DB c'è solo `secret_hash`.

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use yggdrasil_acl::GrantEntry;

/// Collezione dei token personali nel DB del tenant (`_id` = id del token).
pub const PERSONAL_TOKENS_COLLECTION: &str = "personal_tokens";
/// Indice dei token di un utente, dal più recente (migrazione 6 degli
/// utenti).
pub const PERSONAL_TOKEN_USER_INDEX: &str = "user_id_1_created_at_-1__id_-1";
/// Indice dei token del tenant, dal più recente (migrazione 6 degli utenti).
pub const PERSONAL_TOKEN_TENANT_INDEX: &str = "created_at_-1__id_-1";

/// Token personale: solo l'hash del segreto, mai il valore.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalTokenDoc {
    /// 16 esadecimali minuscoli, parte del token.
    #[serde(rename = "_id")]
    pub id: String,
    /// Utente proprietario.
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// SHA-256 esadecimale minuscolo del segreto.
    pub secret_hash: String,
    /// `None` (salvato come `null`): il token segue i permessi dell'utente;
    /// `Some`: al più queste voci, mai sopra i livelli propri.
    #[serde(default)]
    pub grants: Option<Vec<GrantEntry>>,
    /// Il token apre le rotte `me` (contatti e scelte personali).
    pub me_access: bool,
    pub created_at: DateTime,
    /// Obbligatoria.
    pub expires_at: DateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<DateTime>,
    /// Nome d'attore di chi l'ha revocato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_by: Option<String>,
}

/// Senza `secret_hash`.
impl std::fmt::Debug for PersonalTokenDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalTokenDoc")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("label", &self.label)
            .field("secret_hash", &"<omesso>")
            .field("grants", &self.grants)
            .field("me_access", &self.me_access)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("last_used_at", &self.last_used_at)
            .field("revoked_at", &self.revoked_at)
            .field("revoked_by", &self.revoked_by)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_acl::{Level, Module};

    fn doc(grants: Option<Vec<GrantEntry>>) -> PersonalTokenDoc {
        PersonalTokenDoc {
            id: "0123456789abcdef".to_string(),
            user_id: "u1".to_string(),
            label: Some("script".to_string()),
            secret_hash: "f".repeat(64),
            grants,
            me_access: true,
            created_at: DateTime::now(),
            expires_at: DateTime::now(),
            last_used_at: None,
            revoked_at: None,
            revoked_by: None,
        }
    }

    #[test]
    fn debug_hides_secret_hash() {
        let token = doc(None);
        let text = format!("{token:?}");
        assert!(!text.contains(&token.secret_hash), "{text}");
        assert!(text.contains("<omesso>"), "{text}");
        assert!(text.contains(&token.id), "{text}");
    }

    /// `grants: None` si salva come `null`, non omesso; la lista si salva
    /// com'è e entrambe le forme tornano uguali.
    #[test]
    fn grants_none_serializes_as_null() {
        let all = doc(None);
        let stored = mongodb::bson::to_document(&all).unwrap();
        assert_eq!(stored.get("grants"), Some(&mongodb::bson::Bson::Null));
        assert_eq!(stored.get_str("_id").unwrap(), all.id);
        assert!(!stored.contains_key("last_used_at"));
        let back: PersonalTokenDoc = mongodb::bson::from_document(stored).unwrap();
        assert_eq!(back, all);

        let some = doc(Some(vec![GrantEntry {
            module: Module::Extensions,
            level: Level::Lettura,
        }]));
        let stored = mongodb::bson::to_document(&some).unwrap();
        assert!(stored.get_array("grants").is_ok());
        let back: PersonalTokenDoc = mongodb::bson::from_document(stored).unwrap();
        assert_eq!(back, some);
    }
}
