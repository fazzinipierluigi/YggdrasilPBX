//! Cache dei webhook per tenant (spec §10.7): i webhook attivi con il loro
//! segreto e le applicazioni cui appartengono, riletti ogni 60 secondi e a
//! ogni scrittura (`invalidate`).

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use futures::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use yggdrasil_acl::{GrantEntry, Level, Module, grantable_to_applications};
use yggdrasil_auth::app_token::{APPLICATIONS_COLLECTION, ApplicationDoc};
use yggdrasil_auth::webhook::{WEBHOOKS_COLLECTION, WebhookDoc};
use yggdrasil_db::TenantSlug;

use crate::events::catalog::{self, CATALOG};
use crate::services::ServiceError;
use crate::tenant::AppState;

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

/// Livello di `module` per un'applicazione con questi permessi: come
/// `V1Caller::level` per un `Application` (il massimo fra le voci del modulo,
/// `Nessuno` se assente e sui moduli che non si concedono alle applicazioni).
pub fn app_level(grants: &[GrantEntry], module: Module) -> Level {
    if !grantable_to_applications(module) {
        return Level::Nessuno;
    }
    grants
        .iter()
        .filter(|grant| grant.module == module)
        .map(|grant| grant.level)
        .max()
        .unwrap_or(Level::Nessuno)
}

/// I tipi del catalogo che `events` indica **e** che i permessi `grants`
/// concedono adesso, nell'ordine del catalogo.
pub fn effective_events(events: &[String], grants: &[GrantEntry]) -> Vec<&'static str> {
    CATALOG
        .iter()
        .filter(|kind| {
            app_level(grants, kind.module) >= kind.level
                && events.iter().any(|name| {
                    catalog::expand(name)
                        .is_some_and(|types| types.iter().any(|found| found.name == kind.name))
                })
        })
        .map(|kind| kind.name)
        .collect()
}

/// `PersonalData: Lettura` dell'applicazione: busta `full` con i numeri.
pub fn numbers_visible(app: &CachedApp) -> bool {
    app_level(&app.grants, Module::PersonalData) >= Level::Lettura
}

impl TenantWebhooks {
    /// Webhook che ricevono un evento di tipo `event_type`: accesi, non
    /// sospesi, con l'applicazione attiva e il tipo fra gli `effective_events`.
    pub fn targets(&self, event_type: &str) -> Vec<(&CachedWebhook, &CachedApp)> {
        self.webhooks
            .iter()
            .filter(|webhook| webhook.enabled && !webhook.suspended)
            .filter_map(|webhook| {
                let app = self.apps.get(&webhook.app_id)?;
                (app.active && effective_events(&webhook.events, &app.grants).contains(&event_type))
                    .then_some((webhook, app))
            })
            .collect()
    }

    /// Il webhook `id` e, se c'è ancora, la sua applicazione.
    pub fn webhook(&self, id: &str) -> Option<(&CachedWebhook, Option<&CachedApp>)> {
        let webhook = self.webhooks.iter().find(|webhook| webhook.id == id)?;
        Some((webhook, self.apps.get(&webhook.app_id)))
    }

    /// Cache dai documenti letti: un segreto precedente scaduto non si
    /// carica; un URL che non si legge salta il webhook (mai l'URL nel log).
    pub(crate) fn build(
        webhooks: Vec<WebhookDoc>,
        apps: Vec<ApplicationDoc>,
        now: DateTime,
    ) -> TenantWebhooks {
        let cached = webhooks
            .into_iter()
            .filter_map(|webhook| {
                let Ok(url) = reqwest::Url::parse(&webhook.url) else {
                    tracing::warn!("webhook {} con un URL illeggibile: saltato", webhook.id);
                    return None;
                };
                let previous_secret =
                    match (webhook.previous_secret, webhook.previous_secret_expires_at) {
                        (Some(secret), Some(expires)) if expires > now => Some((secret, expires)),
                        _ => None,
                    };
                Some(CachedWebhook {
                    id: webhook.id,
                    app_id: webhook.app_id,
                    url,
                    events: webhook.events,
                    enabled: webhook.enabled,
                    suspended: webhook.suspended_at.is_some(),
                    secret: webhook.secret,
                    previous_secret,
                })
            })
            .collect();
        let apps = apps
            .into_iter()
            .map(|app| {
                (
                    app.id,
                    CachedApp {
                        name: app.name,
                        active: app.active,
                        grants: app.grants,
                    },
                )
            })
            .collect();
        TenantWebhooks {
            webhooks: cached,
            apps,
        }
    }
}

/// Voci della cache e generazioni per slug, sotto un solo lucchetto.
#[derive(Default)]
pub(crate) struct Entries {
    pub(crate) tenants: HashMap<String, Arc<TenantWebhooks>>,
    /// Cresce a ogni `invalidate`: una rilettura partita prima non installa
    /// la sua istantanea, ormai vecchia.
    generations: HashMap<String, u64>,
}

/// Cache per slug del tenant.
#[derive(Clone, Default)]
pub struct WebhookRegistry {
    pub(crate) entries: Arc<RwLock<Entries>>,
}

/// Tentativi di `ensure` quando una scrittura invalida durante la lettura.
const ENSURE_TRIES: usize = 3;

impl WebhookRegistry {
    /// Rilegge i webhook e le applicazioni del tenant. Prima toglie dal
    /// documento, con un `update_many`, i segreti precedenti scaduti. Se nel
    /// frattempo una scrittura ha invalidato il tenant, la lettura non si
    /// installa (la prossima `ensure` rilegge).
    pub async fn reload(&self, state: &AppState, slug: &str) -> Result<(), ServiceError> {
        self.load(state, slug).await.map(|_| ())
    }

    /// Come [`reload`](Self::reload), ma restituisce la lettura appena fatta,
    /// installata o no: chi deve decidere su questa lettura non la rilegge
    /// dalla cache, dove un `invalidate` arrivato nel frattempo la toglie.
    pub(crate) async fn reload_snapshot(
        &self,
        state: &AppState,
        slug: &str,
    ) -> Result<Arc<TenantWebhooks>, ServiceError> {
        self.load(state, slug).await.map(|(loaded, _)| loaded)
    }

    /// Legge e, se nessuna `invalidate` è arrivata nel frattempo, installa;
    /// restituisce la lettura e se è stata installata.
    async fn load(
        &self,
        state: &AppState,
        slug: &str,
    ) -> Result<(Arc<TenantWebhooks>, bool), ServiceError> {
        let slug = TenantSlug::parse(slug).map_err(|_| ServiceError::NotFound)?;
        let generation = self.generation(slug.as_str());
        let db = state.mongo.tenant(&slug);
        let now = DateTime::now();
        db.collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
            .update_many(
                doc! { "previous_secret_expires_at": { "$lte": now } },
                doc! { "$unset": { "previous_secret": "", "previous_secret_expires_at": "" } },
            )
            .await
            .map_err(ServiceError::internal)?;
        let webhooks: Vec<WebhookDoc> = db
            .collection(WEBHOOKS_COLLECTION)
            .find(doc! {})
            .await
            .map_err(ServiceError::internal)?
            .try_collect()
            .await
            .map_err(ServiceError::internal)?;
        let apps: Vec<ApplicationDoc> = if webhooks.is_empty() {
            Vec::new()
        } else {
            db.collection(APPLICATIONS_COLLECTION)
                .find(doc! {})
                .await
                .map_err(ServiceError::internal)?
                .try_collect()
                .await
                .map_err(ServiceError::internal)?
        };
        let loaded = Arc::new(TenantWebhooks::build(webhooks, apps, now));
        let installed = self.install(slug.as_str(), generation, loaded.clone());
        Ok((loaded, installed))
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Entries> {
        self.entries.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Generazione corrente del tenant: da leggere prima di una rilettura.
    pub(crate) fn generation(&self, slug: &str) -> u64 {
        self.entries
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .generations
            .get(slug)
            .copied()
            .unwrap_or(0)
    }

    /// Installa una lettura fatta alla generazione `generation`; `false` (e
    /// nulla cambia) se da allora il tenant è stato invalidato.
    pub(crate) fn install(&self, slug: &str, generation: u64, loaded: Arc<TenantWebhooks>) -> bool {
        let mut entries = self.write();
        if entries.generations.get(slug).copied().unwrap_or(0) != generation {
            return false;
        }
        entries.tenants.insert(slug.to_string(), loaded);
        true
    }

    /// Toglie la voce del tenant: la prossima `ensure` la rilegge, e una
    /// rilettura già partita non la rimette.
    pub fn invalidate(&self, slug: &str) {
        let mut entries = self.write();
        entries.tenants.remove(slug);
        *entries.generations.entry(slug.to_string()).or_default() += 1;
    }

    /// La voce in cache, se c'è.
    pub fn tenant(&self, slug: &str) -> Option<Arc<TenantWebhooks>> {
        self.entries
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .tenants
            .get(slug)
            .cloned()
    }

    /// La voce in cache, riletta se manca. `None` se la lettura non riesce
    /// (l'errore resta nel log). Se una scrittura invalida durante la
    /// lettura si rilegge; dopo qualche giro si usa l'ultima lettura senza
    /// installarla.
    pub async fn ensure(&self, state: &AppState, slug: &str) -> Option<Arc<TenantWebhooks>> {
        let mut last = None;
        for _ in 0..ENSURE_TRIES {
            if let Some(found) = self.tenant(slug) {
                return Some(found);
            }
            match self.load(state, slug).await {
                Ok((loaded, true)) => return Some(loaded),
                Ok((loaded, false)) => last = Some(loaded),
                Err(error) => {
                    tracing::warn!("cache dei webhook del tenant {slug} non letta: {error:?}");
                    return None;
                }
            }
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn grant(module: Module, level: Level) -> GrantEntry {
        GrantEntry { module, level }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn at(secs: i64) -> DateTime {
        let now = SystemTime::now();
        DateTime::from_system_time(if secs >= 0 {
            now + Duration::from_secs(secs.unsigned_abs())
        } else {
            now - Duration::from_secs(secs.unsigned_abs())
        })
    }

    fn webhook_doc(id: &str, app: &str, events: &[&str]) -> WebhookDoc {
        WebhookDoc {
            id: id.to_string(),
            app_id: app.to_string(),
            url: "https://crm.example.com/hook?k=1".to_string(),
            description: None,
            events: names(events),
            enabled: true,
            secret: "whsec_corrente".to_string(),
            previous_secret: None,
            previous_secret_expires_at: None,
            suspended_at: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: DateTime::now(),
            created_by: "u1".to_string(),
            updated_at: DateTime::now(),
        }
    }

    fn app_doc(id: &str, active: bool, grants: Vec<GrantEntry>) -> ApplicationDoc {
        ApplicationDoc {
            id: id.to_string(),
            name: format!("App {id}"),
            description: None,
            grants,
            active,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
            created_by: "u1".to_string(),
        }
    }

    #[test]
    fn effective_events_follow_grants() {
        let all = names(&["*"]);
        // Nessun permesso: nessun tipo.
        assert!(effective_events(&all, &[]).is_empty());
        // Solo Presence: solo `presence.changed`.
        let presence = [grant(Module::Presence, Level::Elenco)];
        assert_eq!(effective_events(&all, &presence), ["presence.changed"]);
        // Livello sotto quello richiesto: niente.
        let low = [grant(Module::ActiveCalls, Level::Nessuno)];
        assert!(effective_events(&names(&["call.*"]), &low).is_empty());
        // Famiglia e nome esatto, nell'ordine del catalogo e senza doppioni.
        let calls = [
            grant(Module::ActiveCalls, Level::Lettura),
            grant(Module::Extensions, Level::Elenco),
        ];
        assert_eq!(
            effective_events(&names(&["extension.state", "call.ended", "call.*"]), &calls),
            [
                "call.started",
                "call.ringing",
                "call.answered",
                "call.held",
                "call.resumed",
                "call.transferred",
                "call.ended",
                "extension.state",
            ]
        );
        // Un nome sconosciuto non indica nulla.
        assert!(effective_events(&names(&["call.nope"]), &calls).is_empty());
        // I moduli che non si concedono alle applicazioni valgono `Nessuno`.
        assert_eq!(
            app_level(&[grant(Module::Users, Level::Scrittura)], Module::Users),
            Level::Nessuno
        );
    }

    #[test]
    fn targets_skip_disabled_suspended_and_inactive_apps() {
        let calls = vec![grant(Module::ActiveCalls, Level::Elenco)];
        let mut off = webhook_doc("off", "a1", &["call.*"]);
        off.enabled = false;
        let mut suspended = webhook_doc("sus", "a1", &["call.*"]);
        suspended.suspended_at = Some(DateTime::now());
        let docs = vec![
            webhook_doc("ok", "a1", &["call.*"]),
            off,
            suspended,
            webhook_doc("inactive-app", "a2", &["call.*"]),
            webhook_doc("other-type", "a1", &["presence.changed"]),
            webhook_doc("missing-app", "zz", &["call.*"]),
        ];
        let apps = vec![
            app_doc("a1", true, calls.clone()),
            app_doc("a2", false, calls),
        ];
        let cache = TenantWebhooks::build(docs, apps, DateTime::now());
        let ids: Vec<&str> = cache
            .targets("call.started")
            .into_iter()
            .map(|(webhook, app)| {
                assert_eq!(app.name, "App a1");
                webhook.id.as_str()
            })
            .collect();
        assert_eq!(ids, ["ok"]);
        assert!(cache.targets("presence.changed").is_empty());
        let (found, app) = cache.webhook("inactive-app").unwrap();
        assert_eq!(found.id, "inactive-app");
        assert!(!app.unwrap().active);
        let (_, app) = cache.webhook("missing-app").unwrap();
        assert!(app.is_none());
        assert!(cache.webhook("nope").is_none());
    }

    #[test]
    fn expired_previous_secret_not_loaded() {
        let mut valid = webhook_doc("valid", "a1", &["*"]);
        valid.previous_secret = Some("whsec_vecchio".to_string());
        valid.previous_secret_expires_at = Some(at(3600));
        let mut expired = webhook_doc("expired", "a1", &["*"]);
        expired.previous_secret = Some("whsec_scaduto".to_string());
        expired.previous_secret_expires_at = Some(at(-5));
        let cache = TenantWebhooks::build(vec![valid, expired], Vec::new(), DateTime::now());
        let (valid, _) = cache.webhook("valid").unwrap();
        assert_eq!(valid.previous_secret.as_ref().unwrap().0, "whsec_vecchio");
        let (expired, _) = cache.webhook("expired").unwrap();
        assert!(expired.previous_secret.is_none());
    }

    /// Corsa rilettura/scrittura: una lettura partita prima di `invalidate`
    /// non si installa; una lettura nuova sì.
    #[test]
    fn stale_reload_not_installed_after_invalidate() {
        let registry = WebhookRegistry::default();
        let before = registry.generation("acme");
        registry.invalidate("acme");
        assert!(!registry.install("acme", before, Arc::default()));
        assert!(registry.tenant("acme").is_none());
        let current = registry.generation("acme");
        assert_ne!(current, before);
        assert!(registry.install("acme", current, Arc::default()));
        assert!(registry.tenant("acme").is_some());
        // Un altro tenant non risente delle invalidazioni di acme.
        assert!(registry.install("beta", registry.generation("beta"), Arc::default()));
        registry.invalidate("acme");
        assert!(registry.tenant("acme").is_none());
        assert!(registry.tenant("beta").is_some());
    }

    #[test]
    fn numbers_visible_needs_personal_data() {
        let app = |level| CachedApp {
            name: "n".to_string(),
            active: true,
            grants: vec![grant(Module::PersonalData, level)],
        };
        assert!(numbers_visible(&app(Level::Lettura)));
        assert!(!numbers_visible(&app(Level::Elenco)));
        assert!(!numbers_visible(&CachedApp {
            name: "n".to_string(),
            active: true,
            grants: Vec::new(),
        }));
    }
}
