//! Parte comune dei token delle applicazioni ([`super::applications`]) e dei
//! token personali ([`super::personal_tokens`]): la prima parte
//! dell'autenticazione del Bearer, l'ultimo uso e la regola dell'etichetta.

use super::ServiceError;
use crate::tenant::AppState;
use mongodb::bson::{DateTime, doc};
use mongodb::{Collection, Database};
use serde::de::DeserializeOwned;
use std::time::Instant;
use yggdrasil_auth::app_token::{AppTokenDoc, TokenKind, parse_token_of};
use yggdrasil_auth::personal_token::PersonalTokenDoc;
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};

/// Lunghezza massima dell'etichetta di un token.
pub const MAX_LABEL: usize = 60;

/// Documento di un token: quello che serve all'autenticazione comune.
pub(crate) trait TokenDoc: DeserializeOwned + Send + Sync + Unpin {
    /// Collezione dei token di questo tipo.
    const COLLECTION: &'static str;
    fn id(&self) -> &str;
    fn secret_hash(&self) -> &str;
    fn revoked(&self) -> bool;
    /// Scaduto all'istante `now`.
    fn expired(&self, now: DateTime) -> bool;
}

impl TokenDoc for AppTokenDoc {
    const COLLECTION: &'static str = yggdrasil_auth::app_token::APP_TOKENS_COLLECTION;

    fn id(&self) -> &str {
        &self.id
    }

    fn secret_hash(&self) -> &str {
        &self.secret_hash
    }

    fn revoked(&self) -> bool {
        self.revoked_at.is_some()
    }

    fn expired(&self, now: DateTime) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }
}

impl TokenDoc for PersonalTokenDoc {
    const COLLECTION: &'static str = yggdrasil_auth::personal_token::PERSONAL_TOKENS_COLLECTION;

    fn id(&self) -> &str {
        &self.id
    }

    fn secret_hash(&self) -> &str {
        &self.secret_hash
    }

    fn revoked(&self) -> bool {
        self.revoked_at.is_some()
    }

    fn expired(&self, now: DateTime) -> bool {
        self.expires_at <= now
    }
}

/// Rifiuto della parte comune: `Revoked` ed `Expired` solo con il segreto
/// giusto e portano l'id del token; `Internal` è un errore di MongoDB, già
/// nel log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BearerRejection {
    Unknown,
    Revoked { token_id: String },
    Expired { token_id: String },
    Internal,
}

/// Prima parte dell'autenticazione di un Bearer di `kind`: forma, slug,
/// tenant attivo, documento, hash, poi revoca e scadenza. `what` nomina il
/// tipo di token nel log degli errori interni. Restituisce slug, database
/// del tenant e documento del token.
pub(crate) async fn authenticate_bearer<T: TokenDoc>(
    state: &AppState,
    raw: &str,
    kind: TokenKind,
    what: &str,
) -> Result<(TenantSlug, Database, T), BearerRejection> {
    let internal = |error: &dyn std::fmt::Display| {
        tracing::warn!("lettura di un token {what} non riuscita: {error}");
        BearerRejection::Internal
    };
    let parsed = parse_token_of(kind, raw).ok_or(BearerRejection::Unknown)?;
    let slug = TenantSlug::parse(parsed.slug).map_err(|_| BearerRejection::Unknown)?;
    let tenant = get_tenant(&state.mongo, &slug)
        .await
        .map_err(|error| internal(&error))?;
    if tenant.is_none_or(|tenant| tenant.status != TenantStatus::Active) {
        return Err(BearerRejection::Unknown);
    }
    let db = state.mongo.tenant(&slug);
    let token = db
        .collection::<T>(T::COLLECTION)
        .find_one(doc! { "_id": parsed.id })
        .await
        .map_err(|error| internal(&error))?
        .ok_or(BearerRejection::Unknown)?;
    if !parsed.matches(token.secret_hash()) {
        return Err(BearerRejection::Unknown);
    }
    let token_id = token.id().to_string();
    if token.revoked() {
        return Err(BearerRejection::Revoked { token_id });
    }
    if token.expired(DateTime::now()) {
        return Err(BearerRejection::Expired { token_id });
    }
    Ok((slug, db, token))
}

/// Scrive `last_used_at` del token `id` alla prima richiesta accettata e
/// poi al più una volta al minuto per la chiave `key` dei limiti. Un errore
/// resta nel log (`what` nomina il tipo di token): la richiesta non
/// fallisce per questo.
pub(crate) async fn touch_last_used<T: Send + Sync>(
    state: &AppState,
    coll: Collection<T>,
    key: &str,
    id: &str,
    what: &str,
) {
    let due =
        crate::util::lock_unpoisoned(&state.security.api_limits).should_touch(key, Instant::now());
    if !due {
        return;
    }
    if let Err(error) = coll
        .update_one(
            doc! { "_id": id },
            doc! { "$set": { "last_used_at": DateTime::now() } },
        )
        .await
    {
        tracing::warn!("ultimo uso del token {what}{id} non scritto: {error}");
    }
}

/// Etichetta facoltativa di un token (decisione 6 della revisione, regola
/// della spec dei token personali): assente resta assente; presente, dopo
/// il `trim` deve avere 1-60 caratteri, altrimenti 422 `validation` su
/// `label`.
pub(crate) fn validate_label(label: Option<&str>) -> Result<Option<String>, ServiceError> {
    let Some(label) = label else {
        return Ok(None);
    };
    let trimmed = label.trim();
    if (1..=MAX_LABEL).contains(&trimmed.chars().count()) {
        Ok(Some(trimmed.to_string()))
    } else {
        Err(ServiceError::invalid(
            "label",
            "etichetta di 1-60 caratteri",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_rule() {
        assert_eq!(validate_label(None), Ok(None));
        assert_eq!(
            validate_label(Some(" ufficio ")),
            Ok(Some("ufficio".into()))
        );
        assert_eq!(
            validate_label(Some(&"a".repeat(60))),
            Ok(Some("a".repeat(60)))
        );
        for bad in ["", "   ", &"a".repeat(61)] {
            let result = validate_label(Some(bad));
            assert!(
                matches!(result, Err(ServiceError::Invalid { field: "label", .. })),
                "{bad:?}: {result:?}"
            );
        }
    }
}
