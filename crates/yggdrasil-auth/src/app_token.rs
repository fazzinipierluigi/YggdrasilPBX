//! Applicazioni del tenant e loro token per l'API v1 (spec Fase 4, pezzo 2,
//! §7-§8): documenti salvati, forma del token `yggt_<slug>_<id>_<segreto>`,
//! hash del segreto e confronto a tempo costante. Le regole (chi crea, limiti,
//! stato) stanno nei servizi del server.
//!
//! Il valore del token e il segreto non si salvano mai e non compaiono in
//! nessun `Debug`: nel DB c'è solo `secret_hash`.

use mongodb::bson::DateTime;
use rand::Rng;
use rand::distributions::Alphanumeric;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use yggdrasil_acl::GrantEntry;
use yggdrasil_db::TenantSlug;

/// Collezione delle applicazioni nel DB del tenant.
pub const APPLICATIONS_COLLECTION: &str = "applications";
/// Collezione dei token nel DB del tenant (`_id` = id del token).
pub const APP_TOKENS_COLLECTION: &str = "app_tokens";

/// Prefisso fisso dei token delle applicazioni, riconoscibile da chi cerca
/// segreti finiti in un repository.
const TOKEN_PREFIX: &str = "yggt";
/// Prefisso fisso dei token personali (spec Fase 4, pezzo 10, §8.1).
const PERSONAL_TOKEN_PREFIX: &str = "yggp";
/// Lunghezza dell'id del token: esadecimali minuscoli.
const ID_LEN: usize = 16;
/// Lunghezza del segreto: alfanumerici (≈ 256 bit).
const SECRET_LEN: usize = 43;

/// Applicazione del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationDoc {
    /// Uuid v4 come stringa.
    #[serde(rename = "_id")]
    pub id: String,
    /// 1-60 caratteri, unico nel tenant (indice `name_1`).
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Un livello per modulo; i moduli assenti valgono `Nessuno`.
    #[serde(default)]
    pub grants: Vec<GrantEntry>,
    /// `false` sospende tutti i token senza revocarli.
    pub active: bool,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    /// Nome d'attore di chi l'ha creata.
    pub created_by: String,
}

/// Token di un'applicazione: solo l'hash del segreto, mai il valore.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppTokenDoc {
    /// 16 esadecimali minuscoli, parte del token.
    #[serde(rename = "_id")]
    pub id: String,
    pub app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// SHA-256 esadecimale minuscolo del segreto.
    pub secret_hash: String,
    pub created_at: DateTime,
    pub created_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_by: Option<String>,
}

/// Senza `secret_hash`.
impl std::fmt::Debug for AppTokenDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppTokenDoc")
            .field("id", &self.id)
            .field("app_id", &self.app_id)
            .field("label", &self.label)
            .field("secret_hash", &"<omesso>")
            .field("created_at", &self.created_at)
            .field("created_by", &self.created_by)
            .field("expires_at", &self.expires_at)
            .field("last_used_at", &self.last_used_at)
            .field("revoked_at", &self.revoked_at)
            .field("revoked_by", &self.revoked_by)
            .finish()
    }
}

/// Token appena generato: `value` è il token intero, da mostrare una volta
/// sola; si salvano solo `id` e `secret_hash`.
#[derive(Clone, PartialEq, Eq)]
pub struct NewTokenValue {
    pub id: String,
    pub value: String,
    pub secret_hash: String,
}

/// Senza il valore né l'hash.
impl std::fmt::Debug for NewTokenValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewTokenValue")
            .field("id", &self.id)
            .field("value", &"<omesso>")
            .field("secret_hash", &"<omesso>")
            .finish()
    }
}

/// Token letto da una richiesta: slug e id in chiaro, segreto privato.
#[derive(Clone, Copy)]
pub struct ParsedToken<'a> {
    pub slug: &'a str,
    pub id: &'a str,
    secret: &'a str,
}

/// Senza il segreto.
impl std::fmt::Debug for ParsedToken<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParsedToken")
            .field("slug", &self.slug)
            .field("id", &self.id)
            .field("secret", &"<omesso>")
            .finish()
    }
}

impl ParsedToken<'_> {
    /// Il segreto ha hash `secret_hash`; confronto a tempo costante sui byte
    /// dell'esadecimale.
    pub fn matches(&self, secret_hash: &str) -> bool {
        bool::from(
            hash_secret(self.secret)
                .as_bytes()
                .ct_eq(secret_hash.as_bytes()),
        )
    }
}

/// SHA-256 esadecimale minuscolo del segreto.
pub fn hash_secret(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Di chi è il token: l'applicazione (`yggt`) o una persona (`yggp`). Il
/// prefisso dice all'ingresso in quale collezione cercarlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Application,
    Personal,
}

impl TokenKind {
    /// Prefisso fisso del valore del token.
    pub fn prefix(self) -> &'static str {
        match self {
            TokenKind::Application => TOKEN_PREFIX,
            TokenKind::Personal => PERSONAL_TOKEN_PREFIX,
        }
    }
}

/// Parte pubblica del token, mostrata negli elenchi: `yggt_<slug>_<id>`.
pub fn token_prefix(slug: &str, id: &str) -> String {
    token_prefix_of(TokenKind::Application, slug, id)
}

/// Parte pubblica di un token di `kind`: `yggt_<slug>_<id>` o
/// `yggp_<slug>_<id>`.
pub fn token_prefix_of(kind: TokenKind, slug: &str, id: &str) -> String {
    format!("{}_{slug}_{id}", kind.prefix())
}

/// Token nuovo di un'applicazione del tenant `slug`: id e segreto da un
/// generatore crittografico.
pub fn generate_token(slug: &TenantSlug) -> NewTokenValue {
    generate_token_of(TokenKind::Application, slug)
}

/// Token nuovo di `kind` del tenant `slug`.
pub fn generate_token_of(kind: TokenKind, slug: &TenantSlug) -> NewTokenValue {
    let mut rng = rand::rngs::OsRng;
    let id: String = (0..ID_LEN / 2)
        .map(|_| format!("{:02x}", rng.r#gen::<u8>()))
        .collect();
    let secret: String = (&mut rng)
        .sample_iter(&Alphanumeric)
        .take(SECRET_LEN)
        .map(char::from)
        .collect();
    NewTokenValue {
        value: format!("{}_{secret}", token_prefix_of(kind, slug.as_str(), &id)),
        secret_hash: hash_secret(&secret),
        id,
    }
}

/// Legge un token di un'applicazione: `None` se la forma non è quella dei
/// Valori (prefisso, slug valido, id di 16 esadecimali minuscoli, segreto di
/// 43 alfanumerici, niente parti in più).
pub fn parse_token(raw: &str) -> Option<ParsedToken<'_>> {
    parse_token_of(TokenKind::Application, raw)
}

/// Legge un token di `kind`: un token dell'altro tipo non si legge.
pub fn parse_token_of(kind: TokenKind, raw: &str) -> Option<ParsedToken<'_>> {
    let mut parts = raw.split('_');
    let (prefix, slug, id, secret) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || prefix != kind.prefix() {
        return None;
    }
    TenantSlug::parse(slug).ok()?;
    let id_ok = id.len() == ID_LEN
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    let secret_ok =
        secret.len() == SECRET_LEN && secret.bytes().all(|byte| byte.is_ascii_alphanumeric());
    (id_ok && secret_ok).then_some(ParsedToken { slug, id, secret })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_db::TenantSlug;

    fn slug() -> TenantSlug {
        TenantSlug::parse("acme-corp").unwrap()
    }

    /// Forma dei Valori: `yggt_<slug>_<id>_<segreto>`, id di 16 esadecimali
    /// minuscoli, segreto di 43 alfanumerici; l'hash è lo SHA-256
    /// esadecimale del segreto e combacia.
    #[test]
    fn generate_parse_roundtrip() {
        let token = generate_token(&slug());
        let parts: Vec<&str> = token.value.split('_').collect();
        assert_eq!(parts.len(), 4, "{}", token.id);
        assert_eq!(parts[0], "yggt");
        assert_eq!(parts[1], "acme-corp");
        assert_eq!(parts[2], token.id);
        assert_eq!(token.id.len(), 16);
        assert!(
            token
                .id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_eq!(parts[3].len(), 43);
        assert!(parts[3].bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_eq!(token.secret_hash, hash_secret(parts[3]));
        assert_eq!(token.secret_hash.len(), 64);
        assert!(
            token
                .secret_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );

        let parsed = parse_token(&token.value).unwrap();
        assert_eq!(parsed.slug, "acme-corp");
        assert_eq!(parsed.id, token.id);
        assert!(parsed.matches(&token.secret_hash));
        assert_eq!(
            token_prefix(parsed.slug, parsed.id),
            format!("yggt_acme-corp_{}", token.id)
        );

        let other = generate_token(&slug());
        assert_ne!(other.id, token.id);
        assert_ne!(other.value, token.value);
    }

    /// Un token personale (`yggp_`) si legge solo come `Personal`, uno di
    /// applicazione solo come `Application`; il prefisso pubblico segue il
    /// tipo.
    #[test]
    fn token_kind_roundtrip_and_no_cross_parse() {
        assert_eq!(TokenKind::Application.prefix(), "yggt");
        assert_eq!(TokenKind::Personal.prefix(), "yggp");

        let personal = generate_token_of(TokenKind::Personal, &slug());
        assert!(personal.value.starts_with("yggp_acme-corp_"));
        assert_eq!(personal.value.split('_').count(), 4);
        assert!(parse_token(&personal.value).is_none());
        assert!(parse_token_of(TokenKind::Application, &personal.value).is_none());
        let parsed = parse_token_of(TokenKind::Personal, &personal.value).unwrap();
        assert_eq!(parsed.slug, "acme-corp");
        assert_eq!(parsed.id, personal.id);
        assert!(parsed.matches(&personal.secret_hash));
        assert_eq!(
            token_prefix_of(TokenKind::Personal, parsed.slug, parsed.id),
            format!("yggp_acme-corp_{}", personal.id)
        );

        let application = generate_token(&slug());
        assert!(application.value.starts_with("yggt_acme-corp_"));
        assert!(parse_token_of(TokenKind::Personal, &application.value).is_none());
        assert!(parse_token_of(TokenKind::Application, &application.value).is_some());
        assert_eq!(
            token_prefix(slug().as_str(), &application.id),
            token_prefix_of(TokenKind::Application, "acme-corp", &application.id)
        );
    }

    #[test]
    fn parse_rejects_bad_shapes() {
        let id = "0123456789abcdef";
        let secret = "A".repeat(43);
        assert!(parse_token(&format!("yggt_acme_{id}_{secret}")).is_some());
        let bad = [
            // Prefisso diverso.
            format!("yggx_acme_{id}_{secret}"),
            format!("YGGT_acme_{id}_{secret}"),
            format!("acme_{id}_{secret}"),
            // Slug non valido.
            format!("yggt_Acme_{id}_{secret}"),
            format!("yggt_ac_{id}_{secret}"),
            format!("yggt_api_{id}_{secret}"),
            format!("yggt__{id}_{secret}"),
            // Id di 15 o 17 caratteri, maiuscolo, non esadecimale.
            format!("yggt_acme_{}_{secret}", &id[..15]),
            format!("yggt_acme_{id}0_{secret}"),
            format!("yggt_acme_0123456789ABCDEF_{secret}"),
            format!("yggt_acme_0123456789abcdeg_{secret}"),
            // Segreto di 42 o 44 caratteri, con `-`.
            format!("yggt_acme_{id}_{}", "A".repeat(42)),
            format!("yggt_acme_{id}_{}", "A".repeat(44)),
            format!("yggt_acme_{id}_{}-", "A".repeat(42)),
            // Parti mancanti o in più.
            format!("yggt_acme_{id}"),
            format!("yggt_acme_{secret}"),
            format!("yggt_acme_{id}_{secret}_x"),
            format!("yggt_x_acme_{id}_{secret}"),
            String::new(),
            "yggt_".to_string(),
        ];
        for raw in bad {
            assert!(parse_token(&raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn wrong_secret_does_not_match() {
        let token = generate_token(&slug());
        let other = generate_token(&slug());
        let parsed = parse_token(&token.value).unwrap();
        assert!(!parsed.matches(&other.secret_hash));
        assert!(!parsed.matches(""));
        assert!(!parsed.matches(&token.secret_hash.to_uppercase()));
        assert!(!parsed.matches(&token.secret_hash[..63]));
    }

    #[test]
    fn parsed_token_debug_hides_secret() {
        let token = generate_token(&slug());
        let secret = token.value.rsplit('_').next().unwrap().to_string();
        let parsed = parse_token(&token.value).unwrap();
        let doc = AppTokenDoc {
            id: token.id.clone(),
            app_id: "app".to_string(),
            label: Some("gestionale".to_string()),
            secret_hash: token.secret_hash.clone(),
            created_at: DateTime::now(),
            created_by: "u1".to_string(),
            expires_at: None,
            last_used_at: None,
            revoked_at: None,
            revoked_by: None,
        };
        for text in [
            format!("{parsed:?}"),
            format!("{token:?}"),
            format!("{doc:?}"),
        ] {
            assert!(!text.contains(&secret), "{text}");
            assert!(!text.contains(&token.value), "{text}");
            assert!(!text.contains(&token.secret_hash), "{text}");
            assert!(text.contains(&token.id), "{text}");
        }
    }
}
