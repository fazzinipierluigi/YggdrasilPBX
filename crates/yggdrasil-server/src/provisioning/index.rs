//! Indice dei token del provisioning: da SHA-256 del token al tenant. Il
//! token non si confronta mai carattere per carattere: si cerca il suo hash
//! nella mappa. Si ricostruisce all'avvio, a ogni rotazione o salvataggio
//! ([`refresh_tenant`]) e ogni 60 s ([`run_index_refresh`]), che copre i
//! ripristini e le modifiche fatte da altri processi.

use crate::services::ServiceError;
use crate::tenant::AppState;
use mongodb::bson::DateTime;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Duration;
use yggdrasil_db::{TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::provisioning::{ProvisioningSettings, load_platform, peek_settings};

/// Ogni quanto [`run_index_refresh`] ricostruisce l'indice.
pub const REFRESH_EVERY: Duration = Duration::from_secs(60);

/// Tenant di un token e fine della sua validità (`None`: il token attuale).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub slug: String,
    pub valid_until: Option<DateTime>,
}

/// Token di tutti i tenant per hash SHA-256.
#[derive(Debug, Clone, Default)]
pub struct TokenIndex {
    entries: HashMap<[u8; 32], IndexEntry>,
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

impl TokenIndex {
    /// Tenant del token, se il token è noto e ancora valido a `now` (il
    /// token precedente vale fino a `previous_until` escluso, anche se
    /// l'indice non è stato ricostruito).
    pub fn lookup(&self, token: &str, now: DateTime) -> Option<&str> {
        let entry = self.entries.get(&digest(token))?;
        match entry.valid_until {
            Some(until) if now >= until => None,
            _ => Some(entry.slug.as_str()),
        }
    }

    /// Mette i token di `slug` dalle sue impostazioni: l'attuale sempre,
    /// il precedente solo se la grazia non è finita a `now`.
    pub fn insert_tenant(&mut self, slug: &str, settings: &ProvisioningSettings, now: DateTime) {
        self.entries.insert(
            digest(&settings.token),
            IndexEntry {
                slug: slug.to_string(),
                valid_until: None,
            },
        );
        if let (Some(previous), Some(until)) = (&settings.previous_token, settings.previous_until)
            && until > now
        {
            self.entries.insert(
                digest(previous),
                IndexEntry {
                    slug: slug.to_string(),
                    valid_until: Some(until),
                },
            );
        }
    }

    /// Toglie tutti i token di `slug`.
    pub fn remove_tenant(&mut self, slug: &str) {
        self.entries.retain(|_, entry| entry.slug != slug);
    }

    /// Token nell'indice.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Indice vuoto.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Impostazioni del tenant `slug` senza crearle: un tenant che non le ha
/// non ha token.
async fn tenant_settings(
    state: &AppState,
    slug: &str,
) -> Result<Option<ProvisioningSettings>, ServiceError> {
    let Ok(parsed) = TenantSlug::parse(slug) else {
        return Ok(None);
    };
    peek_settings(&state.mongo.tenant(&parsed))
        .await
        .map_err(ServiceError::internal)
}

/// Ricostruisce l'indice da tutti i tenant registrati (anche sospesi: la
/// rotta risponde 404 senza evento) e rilegge le impostazioni di
/// piattaforma.
pub async fn rebuild_index(state: &AppState) -> Result<(), ServiceError> {
    // Dalla lettura alla scrittura: vedi `ProvisioningShared::refresh_lock`.
    let _refresh = state.provisioning.refresh_lock.lock().await;
    let platform = load_platform(&state.mongo.control())
        .await
        .map_err(ServiceError::internal)?;
    let slugs = list_tenant_slugs(&state.mongo)
        .await
        .map_err(ServiceError::internal)?;
    let now = DateTime::now();
    let mut index = TokenIndex::default();
    for slug in slugs {
        if let Some(settings) = tenant_settings(state, &slug).await? {
            index.insert_tenant(&slug, &settings, now);
        }
    }
    state.provisioning.write_index(|current| *current = index);
    state.provisioning.set_platform(platform);
    Ok(())
}

/// Aggiorna nell'indice i token del solo tenant `slug` (dopo una rotazione
/// o un salvataggio delle impostazioni).
pub async fn refresh_tenant(state: &AppState, slug: &str) -> Result<(), ServiceError> {
    // Dalla lettura alla scrittura: vedi `ProvisioningShared::refresh_lock`.
    let _refresh = state.provisioning.refresh_lock.lock().await;
    let settings = tenant_settings(state, slug).await?;
    let now = DateTime::now();
    state.provisioning.write_index(|index| {
        index.remove_tenant(slug);
        if let Some(settings) = &settings {
            index.insert_tenant(slug, settings, now);
        }
    });
    Ok(())
}

/// Ricostruisce l'indice ogni [`REFRESH_EVERY`] fino a `state.shutdown`. Un
/// errore lascia l'indice com'era e finisce nel log.
pub async fn run_index_refresh(state: AppState) {
    let shutdown = state.shutdown.clone();
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(REFRESH_EVERY) => {
                if let Err(error) = rebuild_index(&state).await {
                    tracing::error!("indice dei token del provisioning non aggiornato: {error:?}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::provisioning::ProvLanguage;

    fn settings(token: &str, previous: Option<(&str, i64)>) -> ProvisioningSettings {
        ProvisioningSettings {
            token: token.to_string(),
            previous_token: previous.map(|(t, _)| t.to_string()),
            previous_until: previous.map(|(_, until)| DateTime::from_millis(until)),
            sip_host: None,
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec![],
            timezone: None,
            time_format: None,
            ringtone: Default::default(),
        }
    }

    #[test]
    fn lookup_is_by_hash_and_respects_valid_until() {
        let current = "A".repeat(32);
        let previous = "B".repeat(32);
        let mut index = TokenIndex::default();
        index.insert_tenant(
            "acme",
            &settings(&current, Some((&previous, 10_000))),
            DateTime::from_millis(1_000),
        );
        // La mappa ha solo hash: nessun token in chiaro.
        assert!(!format!("{index:?}").contains(&current));
        assert!(index.entries.contains_key(&digest(&current)));
        assert_eq!(index.len(), 2);

        assert_eq!(
            index.lookup(&current, DateTime::from_millis(1_000_000)),
            Some("acme")
        );
        assert_eq!(
            index.lookup(&previous, DateTime::from_millis(9_999)),
            Some("acme")
        );
        // Grazia finita: vale come sconosciuto anche senza ricostruire.
        assert_eq!(index.lookup(&previous, DateTime::from_millis(10_000)), None);
        assert_eq!(
            index.lookup(&"C".repeat(32), DateTime::from_millis(1)),
            None
        );
        // Un prefisso o un token simile non bastano.
        assert_eq!(
            index.lookup(&"A".repeat(31), DateTime::from_millis(1)),
            None
        );

        // Il precedente già scaduto alla costruzione non entra.
        let mut index = TokenIndex::default();
        index.insert_tenant(
            "acme",
            &settings(&current, Some((&previous, 10_000))),
            DateTime::from_millis(20_000),
        );
        assert_eq!(index.len(), 1);

        // Togliere un tenant toglie solo i suoi token.
        index.insert_tenant(
            "beta",
            &settings(&"D".repeat(32), None),
            DateTime::from_millis(1),
        );
        index.remove_tenant("acme");
        assert_eq!(index.lookup(&current, DateTime::from_millis(1)), None);
        assert_eq!(
            index.lookup(&"D".repeat(32), DateTime::from_millis(1)),
            Some("beta")
        );
    }
}
