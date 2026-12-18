use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::collections::HashMap;
use thiserror::Error;
use yggdrasil_db::{DbError, MongoContext, TenantSlug, TenantStatus, default_tenant, get_tenant};

#[derive(Debug, Error)]
pub enum TenantResolutionError {
    #[error("tenant non trovato")]
    NotFound,

    #[error("tenant non attivo (stato: {0:?})")]
    NotActive(TenantStatus),

    #[error("nessun tenant di default disponibile (nessun tenant attivo nel sistema)")]
    NoDefaultTenant,

    #[error("errore database: {0}")]
    Db(#[from] DbError),
}

impl IntoResponse for TenantResolutionError {
    fn into_response(self) -> Response {
        let status = match &self {
            TenantResolutionError::NotFound => StatusCode::NOT_FOUND,
            TenantResolutionError::NotActive(_) => StatusCode::FORBIDDEN,
            TenantResolutionError::NoDefaultTenant => StatusCode::SERVICE_UNAVAILABLE,
            TenantResolutionError::Db(_) => {
                tracing::error!("errore di risoluzione tenant: {self}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        status.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_found_maps_to_404() {
        let response = TenantResolutionError::NotFound.into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn not_active_maps_to_403() {
        let response = TenantResolutionError::NotActive(TenantStatus::Suspended).into_response();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn no_default_tenant_maps_to_503() {
        let response = TenantResolutionError::NoDefaultTenant.into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[derive(Clone)]
pub struct AppState {
    pub mongo: std::sync::Arc<MongoContext>,
    pub key: axum_extra::extract::cookie::Key,
    pub shutdown: tokio_util::sync::CancellationToken,
    pub asterisk_reload: std::sync::Arc<tokio::sync::Notify>,
    pub asterisk_config_dir: std::path::PathBuf,
    /// Cartella dei dati di Asterisk (`SupervisorConfig::data_dir`): gli
    /// audio dei tenant stanno in `sounds/{slug}` (vedi
    /// `yggdrasil_telephony::sound::sound_dir`).
    pub asterisk_data_dir: std::path::PathBuf,
    /// Comando dell'operatore sul processo Asterisk (avvio/arresto). In
    /// modalità setup il ricevitore è lasciato cadere: i comandi non hanno
    /// effetto.
    pub asterisk_control:
        tokio::sync::watch::Sender<yggdrasil_asterisk_supervisor::AsteriskDesired>,
    /// Stato del supervisore di Asterisk, pubblicato dal supervisore stesso.
    pub asterisk_status:
        tokio::sync::watch::Receiver<yggdrasil_asterisk_supervisor::AsteriskStatus>,
    /// Chiamate attive osservate via ARI, pubblicate da
    /// `yggdrasil_ari::run_events` (`Unavailable` finché ARI non risponde).
    pub active_calls: tokio::sync::watch::Receiver<yggdrasil_ari::ActiveCalls>,
    /// Client ARI per le letture puntuali (stato di registrazione degli
    /// endpoint). `None` in modalità setup, quando Asterisk non gira, e nei
    /// test senza ARI: le letture si comportano come ARI non raggiungibile.
    pub ari: Option<yggdrasil_ari::AriClient>,
    /// Postazioni condivise: accesso ad AstDB (via ARI e `ygg-astdb`;
    /// `None` in modalità setup e nei test senza Asterisk, e allora le
    /// operazioni che devono toccare AstDB rispondono che Asterisk non è
    /// raggiungibile), lucchetto che serializza le operazioni su AstDB (due
    /// sequenze intrecciate lascerebbero un utente in due postazioni) e
    /// chiavi orfane. Lo stesso valore va a `run_with_asterisk`.
    pub hotdesk: crate::services::astdb::HotDesk,
    /// Sale di conferenza aperte e collegamento all'applicazione ARI dei
    /// servizi di chiamata: lo stesso valore va a `run_with_asterisk`, così
    /// i comandi REST agiscono sulle sale vive. Senza applicazione collegata
    /// (modalità setup, test senza Asterisk) i comandi rispondono 503.
    pub services: crate::call_services::ServicesShared,
    /// Sicurezza di rete: istantanea del firewall HTTP, stato osservato a
    /// runtime e proxy fidati. Il firewall con `Default` ammette tutti.
    pub security: crate::security::SecurityShared,
    /// Backup: cartella e contesto (chiavi, percorsi di Asterisk) costruito
    /// al primo uso. Il predefinito usa la cartella dell'installazione.
    pub backup: crate::backup::ops::BackupShared,
    /// Provisioning dei telefoni: indice dei token, impostazioni di
    /// piattaforma in memoria, limitatore e contatore dei MAC sconosciuti
    /// della rotta `/_prov/`. Il predefinito ha l'indice vuoto e il
    /// provisioning spento.
    pub provisioning: crate::provisioning::ProvisioningShared,
    /// SIP su TLS: fonte del certificato, controllo periodico e listener
    /// HTTPS ricaricabile. Il predefinito non ha fonte.
    pub sip_tls: std::sync::Arc<crate::sip_tls::SipTlsShared>,
    /// Nome del chiamante dalla rubrica: indirizzo del listener interno,
    /// chiave e contatori. Il predefinito non ha un listener aperto.
    pub contacts_lookup: std::sync::Arc<crate::contacts::lookup::LookupShared>,
    /// TFTP integrato: configurazione, stato del listener e contatori. Il
    /// predefinito è spento.
    pub tftp: std::sync::Arc<crate::tftp::TftpShared>,
    /// Rigenerazioni della configurazione: ultimo esito (stato del sistema,
    /// `asterisk.last_regeneration`) e reload atteso.
    pub regeneration: std::sync::Arc<crate::services::RegenerationShared>,
    /// Portafoglio credenziali: chiave maestra caricata (se il file c'è) e
    /// percorso del file. Mai generata all'avvio.
    pub vault: yggdrasil_vault::Vault,
    /// Chi usa i segreti del portafoglio: vuoto finché attuatori e
    /// instradamenti non lo registrano (pezzi 2-3); la cancellazione di un
    /// segreto in uso è rifiutata.
    pub secret_references: std::sync::Arc<dyn yggdrasil_vault::SecretReferences>,
    /// Isolamento degli script (esito della sonda) e limitatore dei processi
    /// `muspell`: il predefinito non ha sondato, nessuno script gira.
    pub scripts: crate::scripts::ScriptsShared,
}

impl AppState {
    /// Lo stato con il registro dei riferimenti ai segreti `references`.
    pub fn with_secret_references(
        self,
        references: std::sync::Arc<dyn yggdrasil_vault::SecretReferences>,
    ) -> Self {
        Self {
            secret_references: references,
            ..self
        }
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
impl AppState {
    /// Stato per i test: ogni parte condivisa nel suo valore di riposo
    /// (nessun Asterisk, nessun ARI, cartelle temporanee, canali con il solo
    /// ricevitore). I test sostituiscono i campi che servono con
    /// `AppState { campo: x, ..AppState::for_tests(mongo) }`. `mongo` è un
    /// `MongoContext` o un `Arc<MongoContext>` già condiviso.
    pub fn for_tests(mongo: impl Into<std::sync::Arc<MongoContext>>) -> Self {
        Self {
            mongo: mongo.into(),
            key: axum_extra::extract::cookie::Key::generate(),
            shutdown: tokio_util::sync::CancellationToken::new(),
            asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
            asterisk_config_dir: std::env::temp_dir(),
            asterisk_data_dir: std::env::temp_dir(),
            asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
            asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
            active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
            ari: None,
            hotdesk: Default::default(),
            services: Default::default(),
            security: Default::default(),
            backup: Default::default(),
            provisioning: Default::default(),
            sip_tls: Default::default(),
            contacts_lookup: Default::default(),
            tftp: Default::default(),
            regeneration: Default::default(),
            // Cartella propria e mai creata: nessun test condivide una chiave.
            vault: yggdrasil_vault::Vault::without_key(
                &std::env::temp_dir().join(format!("yggdrasil-vault-{}", uuid::Uuid::new_v4())),
            ),
            secret_references: std::sync::Arc::new(crate::services::FlowSecretReferences),
            scripts: Default::default(),
        }
    }
}

impl axum::extract::FromRef<AppState> for axum_extra::extract::cookie::Key {
    fn from_ref(state: &AppState) -> Self {
        state.key.clone()
    }
}

#[derive(Clone)]
pub struct TenantContext {
    pub slug: TenantSlug,
    pub db: mongodb::Database,
}

impl TenantContext {
    /// Il tenant `slug` con il suo database.
    pub fn new(state: &AppState, slug: TenantSlug) -> Self {
        TenantContext {
            db: state.mongo.tenant(&slug),
            slug,
        }
    }
}

pub async fn resolve_tenant(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    mut request: Request,
    next: Next,
) -> Result<Response, TenantResolutionError> {
    let tenant_context = match params.get("tenant") {
        Some(raw_slug) => {
            let slug = TenantSlug::parse(raw_slug).map_err(|_| TenantResolutionError::NotFound)?;
            let document = get_tenant(&state.mongo, &slug)
                .await?
                .ok_or(TenantResolutionError::NotFound)?;
            if document.status != TenantStatus::Active {
                return Err(TenantResolutionError::NotActive(document.status));
            }
            TenantContext::new(&state, slug)
        }
        None => {
            let document = default_tenant(&state.mongo)
                .await?
                .ok_or(TenantResolutionError::NoDefaultTenant)?;
            let slug = TenantSlug::parse(&document.slug).map_err(TenantResolutionError::Db)?;
            TenantContext::new(&state, slug)
        }
    };

    request.extensions_mut().insert(tenant_context);
    Ok(next.run(request).await)
}

/// Perché [`active_tenant`] non dà un tenant.
#[derive(Debug, Error)]
pub enum ActiveTenantError {
    /// Slug non valido, tenant inesistente o non attivo.
    #[error("tenant inesistente o non attivo")]
    NotFound,

    #[error("errore database: {0}")]
    Db(#[from] DbError),
}

/// Il tenant `slug` se lo slug è valido e il tenant esiste ed è attivo (come
/// [`resolve_tenant`]), con il suo database. Condivisa dal login, dalla
/// guardia delle server function della UI e dalla Web CTI, che danno ognuna
/// il proprio esito a [`ActiveTenantError::NotFound`].
pub async fn active_tenant(
    state: &AppState,
    slug: &str,
) -> Result<TenantContext, ActiveTenantError> {
    let slug = TenantSlug::parse(slug).map_err(|_| ActiveTenantError::NotFound)?;
    match get_tenant(&state.mongo, &slug).await? {
        Some(document) if document.status == TenantStatus::Active => {
            Ok(TenantContext::new(state, slug))
        }
        _ => Err(ActiveTenantError::NotFound),
    }
}

pub fn mount_with_tenant_prefix(routes: Router<AppState>) -> Router<AppState> {
    Router::new()
        .nest("/{tenant}", routes.clone())
        .merge(routes)
}
