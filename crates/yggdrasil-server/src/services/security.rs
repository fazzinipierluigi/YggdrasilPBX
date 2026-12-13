//! Sicurezza di piattaforma: reti e zone, accesso per servizio, blocchi,
//! eventi, impostazioni del rilevamento e controllo dell'hardening. Lo usano
//! la REST (`/platform/security/...`), la v1 (`/api/v1/platform/security/…`),
//! le pagine e la TUI.
//!
//! Il chiamante ha già verificato l'accesso di piattaforma e passa chi è
//! (`PlatformCtx`). Ogni scrittura fa, in ordine: la validazione; il
//! controllo anti-chiusura fuori (solo con un IP: dalla TUI, che ha `ip:
//! None`, non si applica); il salvataggio; l'audit di piattaforma; la
//! ricostruzione dell'istantanea del firewall; la rigenerazione se cambia
//! l'ACL SIP.

use super::{ServiceError, platform_audit, regenerate_and_reload};
use crate::platform_auth::PlatformAdminId;
use crate::security::check::{self, CheckResult};
use crate::security::{EventRow, FirewallSnapshot, apply_ban, lift_ban, rebuild_snapshot};
use crate::tenant::AppState;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use yggdrasil_telephony::security::{
    Access, BAN_HISTORY_DAYS, Ban, BanRule, BanScope, Cidr, NetworkEntry, RuleSettings,
    SecurityError, SecuritySettings, Service, ServiceAccess, active_bans, admitted, ban_history,
    canonical_ip, load_settings, save_settings,
};

/// Testi condivisi con la UI e con la TUI: blocco manuale di un IP fidato ed
/// errore anti-chiusura fuori.
pub use yggdrasil_ui::security::{BAN_TRUSTED_REFUSED, lockout_message};

/// Durata di un blocco manuale: da un minuto a 30 giorni.
pub const MANUAL_BAN_RANGE_S: std::ops::RangeInclusive<u64> = 60..=2_592_000;

/// Chi sta facendo la modifica: l'amministratore e l'IP della richiesta.
/// `ip` è `None` dalla TUI (nessun controllo anti-chiusura, audit senza IP).
#[derive(Debug, Clone)]
pub struct PlatformCtx {
    pub admin: PlatformAdminId,
    pub ip: Option<IpAddr>,
}

/// Rete implicita, in sola lettura, con il motivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImplicitNetwork {
    pub network: String,
    pub reason: String,
}

/// Elenco delle reti: le voci modificabili e le zone implicite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetworksView {
    pub entries: Vec<NetworkEntry>,
    pub implicit: Vec<ImplicitNetwork>,
}

/// Regole e durate del rilevamento, senza reti né accesso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesInput {
    pub sip_password: RuleSettings,
    pub sip_scan: RuleSettings,
    pub web_login: RuleSettings,
    /// Assente nei documenti vecchi: predefinito (attiva, 10 eventi in 10
    /// minuti).
    #[serde(default = "default_prov_scan")]
    pub prov_scan: RuleSettings,
    pub ban_base_s: u64,
    pub ban_max_s: u64,
    pub recidive_s: u64,
}

fn default_prov_scan() -> RuleSettings {
    SecuritySettings::default().prov_scan
}

impl RulesInput {
    fn of(settings: &SecuritySettings) -> Self {
        Self {
            sip_password: settings.sip_password,
            sip_scan: settings.sip_scan,
            web_login: settings.web_login,
            prov_scan: settings.prov_scan,
            ban_base_s: settings.ban_base_s,
            ban_max_s: settings.ban_max_s,
            recidive_s: settings.recidive_s,
        }
    }
}

/// Serializza le scritture delle impostazioni (lettura, modifica, scrittura
/// del documento intero): due amministratori non si perdono le modifiche.
static WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn current(state: &AppState) -> Result<SecuritySettings, ServiceError> {
    load_settings(&state.mongo.control())
        .await
        .map_err(ServiceError::internal)
}

fn invalid(field: &'static str, error: SecurityError) -> ServiceError {
    // Il campo dice di che errore si tratta (le pagine scelgono il testo da
    // qui, non dal messaggio del dominio).
    let field = match &error {
        SecurityError::TooManyNetworks => NETWORK_LIST_FULL_FIELD,
        SecurityError::NoteTooLong => NOTE_FIELD,
        SecurityError::DuplicateNetwork(_) => DUPLICATE_NETWORK_FIELD,
        _ => field,
    };
    ServiceError::Invalid {
        field,
        message: error.to_string(),
    }
}

/// Campi di `ServiceError::Invalid` che distinguono gli errori di una rete.
pub const NETWORK_LIST_FULL_FIELD: &str = "network_list_full";
pub const NOTE_FIELD: &str = "note";
pub const DUPLICATE_NETWORK_FIELD: &str = "network_duplicate";
/// Blocco manuale di un IP fidato.
pub const BAN_TRUSTED_FIELD: &str = "ip_trusted";

/// `true` se, con `new_settings`, `ip` non potrebbe più usare il pannello di
/// piattaforma (il servizio con cui si salva). `snap` dà i blocchi web attivi.
pub fn would_lock_out(
    ip: IpAddr,
    new_settings: &SecuritySettings,
    snap: &FirewallSnapshot,
) -> bool {
    let ip = canonical_ip(ip);
    !admitted(
        ip,
        Service::WebPlatform,
        &new_settings.access,
        &new_settings.networks,
        &[],
        snap.web_bans.contains(&ip),
    )
}

fn check_lockout(
    state: &AppState,
    ctx: &PlatformCtx,
    new_settings: &SecuritySettings,
) -> Result<(), ServiceError> {
    match ctx.ip {
        Some(ip) if would_lock_out(ip, new_settings, &state.security.snapshot()) => {
            Err(ServiceError::LockOut {
                ip: canonical_ip(ip).to_string(),
            })
        }
        _ => Ok(()),
    }
}

/// Scrive l'audit dopo che la modifica è già valida e applicata: se la
/// scrittura fallisce resta un `warn` (azione e utente, mai valori segreti) e
/// la modifica vale comunque.
async fn audit(state: &AppState, ctx: &PlatformCtx, action: &str, subject: &str) {
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        action,
        subject,
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto ({action}, utente {}): {error:?}",
            ctx.admin.0
        );
    }
}

/// Dopo il salvataggio: ricostruisce l'istantanea, con `sip_acl` rigenera
/// l'ACL SIP (subito e con una richiesta distanziata) e sveglia la scadenza
/// dei blocchi.
async fn applied(state: &AppState, sip_acl: bool) -> Result<(), ServiceError> {
    state.security.ban_wake.notify_one();
    if sip_acl {
        state.security.acl_refresh.request();
    }
    rebuild_snapshot(state).await?;
    if sip_acl {
        regenerate_and_reload(state).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- reti ----

/// Reti dell'elenco e zone implicite (loopback e host dei trunk approvati).
pub async fn networks(state: &AppState) -> Result<NetworksView, ServiceError> {
    let settings = current(state).await?;
    let mut implicit = vec![
        ImplicitNetwork {
            network: "127.0.0.0/8".to_string(),
            reason: "loopback: sempre fidato".to_string(),
        },
        ImplicitNetwork {
            network: "::1/128".to_string(),
            reason: "loopback: sempre fidato".to_string(),
        },
    ];
    implicit.extend(
        state
            .security
            .trunk_ips()
            .into_iter()
            .map(|ip| ImplicitNetwork {
                network: Cidr::host(ip).to_string(),
                reason: "host di un trunk approvato: fidato per il rilevamento e per SIP"
                    .to_string(),
            }),
    );
    Ok(NetworksView {
        entries: settings.networks,
        implicit,
    })
}

/// Aggiunge una rete. `Invalid` se è già in elenco, se la nota è troppo lunga
/// o se l'elenco è pieno; `LockOut` se con la rete l'IP della richiesta non
/// potrebbe più usare il pannello.
pub async fn add_network(
    state: &AppState,
    ctx: &PlatformCtx,
    entry: NetworkEntry,
) -> Result<(), ServiceError> {
    let _guard = WRITE_LOCK.lock().await;
    let mut settings = current(state).await?;
    let subject = entry.network.to_string();
    settings.networks.push(entry);
    settings
        .validate()
        .map_err(|error| invalid("network", error))?;
    check_lockout(state, ctx, &settings)?;
    save_settings(&state.mongo.control(), &settings)
        .await
        .map_err(ServiceError::internal)?;
    applied(state, true).await?;
    audit(state, ctx, platform_audit::NETWORK_ADD, &subject).await;
    Ok(())
}

/// Toglie una rete dall'elenco. `NotFound` se non c'è; `LockOut` se è la rete
/// che dà accesso all'IP della richiesta.
pub async fn remove_network(
    state: &AppState,
    ctx: &PlatformCtx,
    network: &str,
) -> Result<(), ServiceError> {
    let Ok(network) = Cidr::parse(network) else {
        return Err(ServiceError::NotFound);
    };
    let _guard = WRITE_LOCK.lock().await;
    let mut settings = current(state).await?;
    let before = settings.networks.len();
    settings.networks.retain(|entry| entry.network != network);
    if settings.networks.len() == before {
        return Err(ServiceError::NotFound);
    }
    check_lockout(state, ctx, &settings)?;
    save_settings(&state.mongo.control(), &settings)
        .await
        .map_err(ServiceError::internal)?;
    applied(state, true).await?;
    audit(
        state,
        ctx,
        platform_audit::NETWORK_REMOVE,
        &network.to_string(),
    )
    .await;
    Ok(())
}

// -------------------------------------------------------------- accesso ----

pub async fn access(state: &AppState) -> Result<ServiceAccess, ServiceError> {
    Ok(current(state).await?.access)
}

/// Cambia l'accesso dei tre servizi. `LockOut` se «solo fidate» sul pannello
/// di piattaforma lascerebbe fuori l'IP della richiesta. Un audit per ogni
/// servizio cambiato, con il nome del servizio come soggetto.
pub async fn set_access(
    state: &AppState,
    ctx: &PlatformCtx,
    new: ServiceAccess,
) -> Result<(), ServiceError> {
    let _guard = WRITE_LOCK.lock().await;
    let settings = current(state).await?;
    write_access(state, ctx, settings, new).await
}

/// Campi dell'accesso da cambiare: `None` resta com'è.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccessPatch {
    pub sip: Option<Access>,
    pub web_tenant: Option<Access>,
    pub web_platform: Option<Access>,
    pub provisioning: Option<Access>,
}

/// Cambia solo i servizi presenti in `patch` (v1, spec 8b §8.2): lettura,
/// unione e scrittura sotto lo stesso lucchetto, con l'anti-chiusura e
/// l'audit di [`set_access`]. Restituisce l'accesso dopo la modifica.
pub async fn patch_access(
    state: &AppState,
    ctx: &PlatformCtx,
    patch: AccessPatch,
) -> Result<ServiceAccess, ServiceError> {
    let _guard = WRITE_LOCK.lock().await;
    let settings = current(state).await?;
    let old = settings.access;
    let new = ServiceAccess {
        sip: patch.sip.unwrap_or(old.sip),
        web_tenant: patch.web_tenant.unwrap_or(old.web_tenant),
        web_platform: patch.web_platform.unwrap_or(old.web_platform),
        provisioning: patch.provisioning.unwrap_or(old.provisioning),
    };
    write_access(state, ctx, settings, new).await?;
    Ok(new)
}

/// Corpo comune di [`set_access`] e [`patch_access`], con `WRITE_LOCK` già
/// preso dal chiamante (il lucchetto non è rientrante).
async fn write_access(
    state: &AppState,
    ctx: &PlatformCtx,
    mut settings: SecuritySettings,
    new: ServiceAccess,
) -> Result<(), ServiceError> {
    let changed: Vec<&'static str> = [
        (Service::Sip, "sip"),
        (Service::WebTenant, "web_tenant"),
        (Service::WebPlatform, "web_piattaforma"),
        (Service::Provisioning, "provisioning"),
    ]
    .into_iter()
    .filter(|(service, _)| settings.access.get(*service) != new.get(*service))
    .map(|(_, name)| name)
    .collect();
    if changed.is_empty() {
        return Ok(());
    }
    let sip_changed = settings.access.sip != new.sip;
    settings.access = new;
    check_lockout(state, ctx, &settings)?;
    save_settings(&state.mongo.control(), &settings)
        .await
        .map_err(ServiceError::internal)?;
    applied(state, sip_changed).await?;
    for name in changed {
        audit(state, ctx, platform_audit::ACCESS_SET, name).await;
    }
    Ok(())
}

// --------------------------------------------------------------- blocchi ----

/// Blocchi attivi, o con `history` quelli iniziati negli ultimi 30 giorni
/// (anche finiti), dal più recente.
pub async fn bans(state: &AppState, history: bool) -> Result<Vec<Ban>, ServiceError> {
    let control = state.mongo.control();
    let now = DateTime::now();
    let found = if history {
        let since =
            DateTime::from_millis(now.timestamp_millis() - BAN_HISTORY_DAYS * 24 * 60 * 60 * 1000);
        ban_history(&control, since).await
    } else {
        active_bans(&control, now).await
    };
    found.map_err(ServiceError::internal)
}

/// Blocco manuale di `ip` per `duration_s` secondi (da 60 a 30 giorni) con
/// l'ambito dato. `Invalid` per un IP o una durata non validi e per un IP
/// fidato ([`BAN_TRUSTED_REFUSED`]); `LockOut` se bloccherebbe il pannello
/// all'IP della richiesta.
pub async fn add_ban(
    state: &AppState,
    ctx: &PlatformCtx,
    ip: &str,
    duration_s: u64,
    scope: BanScope,
) -> Result<Ban, ServiceError> {
    let target: IpAddr = ip.trim().parse().map_err(|_| ServiceError::Invalid {
        field: "ip",
        message: "indirizzo IP non valido".to_string(),
    })?;
    if !MANUAL_BAN_RANGE_S.contains(&duration_s) {
        return Err(ServiceError::Invalid {
            field: "duration_s",
            message: "durata del blocco: da 1 minuto a 30 giorni".to_string(),
        });
    }
    let target = canonical_ip(target);
    // Stesso lucchetto delle modifiche di reti e accesso: l'istantanea letta
    // per il controllo non cambia fino al blocco.
    let _guard = WRITE_LOCK.lock().await;
    if scope.covers_web() && ctx.ip.map(canonical_ip) == Some(target) {
        let snap = state.security.snapshot();
        // Con il blocco l'IP non potrebbe più usare il pannello (a meno che
        // sia fidato: allora il blocco non si crea, vedi sotto).
        let locked = !admitted(
            target,
            Service::WebPlatform,
            &snap.access,
            &snap.networks,
            &[],
            true,
        );
        if locked {
            return Err(ServiceError::LockOut {
                ip: target.to_string(),
            });
        }
    }
    let ban = apply_ban(
        state,
        target,
        BanRule::Manual,
        scope,
        Some(duration_s),
        Some(ctx.admin.0.clone()),
        DateTime::now(),
    )
    .await?
    .ok_or_else(|| ServiceError::Invalid {
        field: BAN_TRUSTED_FIELD,
        message: BAN_TRUSTED_REFUSED.to_string(),
    })?;
    audit(state, ctx, platform_audit::BAN_ADD, &ban.ip).await;
    Ok(ban)
}

/// Toglie il blocco `id`. `NotFound` se non c'è o è già finito.
pub async fn remove_ban(state: &AppState, ctx: &PlatformCtx, id: &str) -> Result<(), ServiceError> {
    let id = ObjectId::parse_str(id).map_err(|_| ServiceError::NotFound)?;
    let ban = lift_ban(state, id).await?.ok_or(ServiceError::NotFound)?;
    audit(state, ctx, platform_audit::BAN_REMOVE, &ban.ip).await;
    Ok(())
}

/// Un blocco, attivo o iniziato negli ultimi 30 giorni (come lo storico di
/// [`bans`]). `NotFound` per un id illeggibile o un blocco che non c'è.
pub async fn ban(state: &AppState, id: &str) -> Result<Ban, ServiceError> {
    let id = ObjectId::parse_str(id).map_err(|_| ServiceError::NotFound)?;
    for history in [true, false] {
        if let Some(found) = bans(state, history)
            .await?
            .into_iter()
            .find(|ban| ban.id == id)
        {
            return Ok(found);
        }
    }
    Err(ServiceError::NotFound)
}

// ----------------------------------------------------- eventi e regole ----

/// Ultimi eventi del rilevamento (al massimo 500), dal più recente. Niente
/// AccountID: il rilevatore non li conserva.
pub fn events(state: &AppState) -> Vec<EventRow> {
    state.security.recent_events()
}

pub async fn settings(state: &AppState) -> Result<RulesInput, ServiceError> {
    Ok(RulesInput::of(&current(state).await?))
}

/// Cambia regole e durate; reti e accesso restano come sono. L'audit non
/// porta i valori: il soggetto è `regole`.
pub async fn set_settings(
    state: &AppState,
    ctx: &PlatformCtx,
    rules: RulesInput,
) -> Result<(), ServiceError> {
    let _guard = WRITE_LOCK.lock().await;
    let mut settings = current(state).await?;
    settings.sip_password = rules.sip_password;
    settings.sip_scan = rules.sip_scan;
    settings.web_login = rules.web_login;
    settings.prov_scan = rules.prov_scan;
    settings.ban_base_s = rules.ban_base_s;
    settings.ban_max_s = rules.ban_max_s;
    settings.recidive_s = rules.recidive_s;
    settings
        .validate()
        .map_err(|error| invalid("settings", error))?;
    write_rules(state, ctx, &settings).await
}

/// Regole e durate da cambiare: `None` resta com'è; una regola si sostituisce
/// intera.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RulesPatch {
    pub sip_password: Option<RuleSettings>,
    pub sip_scan: Option<RuleSettings>,
    pub web_login: Option<RuleSettings>,
    pub prov_scan: Option<RuleSettings>,
    pub ban_base_s: Option<u64>,
    pub ban_max_s: Option<u64>,
    pub recidive_s: Option<u64>,
}

/// Cambia solo le regole e le durate presenti in `patch` (v1, spec 8b §8.5):
/// lettura, unione, validazione e scrittura sotto lo stesso lucchetto, con
/// l'audit di [`set_settings`] una volta. Un valore fuori limite è `Invalid`
/// sul campo della v1 che lo causa ([`rules_field`]). Restituisce le regole
/// dopo la modifica.
pub async fn patch_settings(
    state: &AppState,
    ctx: &PlatformCtx,
    patch: RulesPatch,
) -> Result<RulesInput, ServiceError> {
    let _guard = WRITE_LOCK.lock().await;
    let mut settings = current(state).await?;
    if let Some(rule) = patch.sip_password {
        settings.sip_password = rule;
    }
    if let Some(rule) = patch.sip_scan {
        settings.sip_scan = rule;
    }
    if let Some(rule) = patch.web_login {
        settings.web_login = rule;
    }
    if let Some(rule) = patch.prov_scan {
        settings.prov_scan = rule;
    }
    if let Some(value) = patch.ban_base_s {
        settings.ban_base_s = value;
    }
    if let Some(value) = patch.ban_max_s {
        settings.ban_max_s = value;
    }
    if let Some(value) = patch.recidive_s {
        settings.recidive_s = value;
    }
    settings.validate().map_err(|error| ServiceError::Invalid {
        field: rules_field(&error),
        message: error.to_string(),
    })?;
    write_rules(state, ctx, &settings).await?;
    Ok(RulesInput::of(&settings))
}

/// Campo della v1 di un errore delle regole: la soglia o la finestra della
/// regola, la durata che lo causa (`recidive_s` si chiama `repeat_memory_s`).
/// Gli errori delle reti non nascono qui (le reti non cambiano): `settings`.
fn rules_field(error: &SecurityError) -> &'static str {
    match error {
        SecurityError::Threshold("sip_password") => "sip_password.threshold",
        SecurityError::Threshold("sip_scan") => "sip_scan.threshold",
        SecurityError::Threshold("web_login") => "web_login.threshold",
        SecurityError::Threshold("prov_scan") => "prov_scan.threshold",
        SecurityError::Window("sip_password") => "sip_password.window_min",
        SecurityError::Window("sip_scan") => "sip_scan.window_min",
        SecurityError::Window("web_login") => "web_login.window_min",
        SecurityError::Window("prov_scan") => "prov_scan.window_min",
        SecurityError::BanBase | SecurityError::BanBaseAboveMax => "ban_base_s",
        SecurityError::BanMax => "ban_max_s",
        SecurityError::Recidive => "repeat_memory_s",
        _ => "settings",
    }
}

/// Corpo comune di [`set_settings`] e [`patch_settings`], con `WRITE_LOCK`
/// già preso e le impostazioni già valide: salvataggio, istantanea, audit.
async fn write_rules(
    state: &AppState,
    ctx: &PlatformCtx,
    settings: &SecuritySettings,
) -> Result<(), ServiceError> {
    save_settings(&state.mongo.control(), settings)
        .await
        .map_err(ServiceError::internal)?;
    applied(state, false).await?;
    audit(state, ctx, platform_audit::SETTINGS_SET, "regole").await;
    Ok(())
}

// ------------------------------------------------------------ controllo ----

/// I controlli dell'hardening sullo stato del processo.
pub async fn check(state: &AppState) -> Result<Vec<CheckResult>, ServiceError> {
    let Some(config) = check::runtime_config() else {
        return Err(ServiceError::Unavailable {
            message: "configurazione del servizio non disponibile".to_string(),
        });
    };
    let input = check::gather_in_process(state, &config).await;
    Ok(check::run_checks(&input))
}
