//! Cache dei webhook per tenant (spec §10.7): i webhook attivi con il loro
//! segreto e le applicazioni cui appartengono, riletti ogni 60 secondi e a
//! ogni scrittura (`invalidate`). Il Task 1 fissa i tipi; letture, rilettura
//! e `invalidate` sono del Task 3.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use mongodb::bson::DateTime;
use yggdrasil_acl::GrantEntry;

/// Webhook in cache. Niente `Debug` derivato: porta i segreti e l'URL intero.
#[derive(Clone)]
pub struct CachedWebhook {
    pub id: String,
    pub app_id: String,
    pub url: reqwest::Url,
    pub events: Vec<String>,
    pub enabled: bool,
    pub suspended: bool,
    pub secret: String,
    /// Segreto precedente e scadenza.
    pub previous_secret: Option<(String, DateTime)>,
}

/// Senza segreti e con la sola origine dell'URL.
impl std::fmt::Debug for CachedWebhook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedWebhook")
            .field("id", &self.id)
            .field("app_id", &self.app_id)
            .field("origin", &super::net::origin(&self.url))
            .field("events", &self.events)
            .field("enabled", &self.enabled)
            .field("suspended", &self.suspended)
            .field("secret", &"***")
            .field(
                "previous_secret",
                &self.previous_secret.as_ref().map(|_| "***"),
            )
            .finish()
    }
}

/// Applicazione di un webhook: nome, stato e livelli, per il controllo del
/// tipo di evento a ogni consegna.
#[derive(Debug, Clone)]
pub struct CachedApp {
    pub name: String,
    pub active: bool,
    pub grants: Vec<GrantEntry>,
}

/// Webhook e applicazioni di un tenant, come letti dal DB.
#[derive(Debug, Clone, Default)]
pub struct TenantWebhooks {
    pub webhooks: Vec<CachedWebhook>,
    /// Per `app_id`.
    pub apps: HashMap<String, CachedApp>,
}

/// Cache per slug del tenant.
#[derive(Clone, Default)]
pub struct WebhookRegistry {
    #[allow(dead_code)]
    pub(crate) tenants: Arc<RwLock<HashMap<String, Arc<TenantWebhooks>>>>,
}
