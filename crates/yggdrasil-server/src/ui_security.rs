//! Backend delle server function della pagina «Sicurezza» della piattaforma
//! (`yggdrasil_ui::server::security`, Fase 2, pezzo 7): sessione di
//! piattaforma, poi i servizi della REST (`services::security`). Qui si
//! convalidano i campi del modulo con i testi condivisi
//! (`yggdrasil_ui::security`) e si traducono gli errori in messaggi
//! dell'elenco chiuso.
//!
//! Le modifiche richiedono l'indirizzo del client (`ClientAddr`), come la
//! REST: senza, 403 (chiuso per difetto). `ip: None` vale solo per la TUI.

use crate::login::server_fn_client_ip;
use crate::platform_auth::PlatformAdminId;
use crate::security::detector::EventRow;
use crate::services::ServiceError;
use crate::services::security::{self as service, PlatformCtx, RulesInput};
use crate::ui_manage::{
    Entity, app_state, fail, redirect_to, rejected_field, require_platform, with_status,
};
use axum::http::StatusCode;
use yggdrasil_telephony::security::{
    Access, Ban, BanScope, Cidr, NetworkEntry, RuleSettings, Service, ServiceAccess, Zone,
};
use yggdrasil_ui::pages::security::done_path;
use yggdrasil_ui::security::{
    BAN_TRUSTED_REFUSED, CHECK_UNAVAILABLE, DUPLICATE_NETWORK, INVALID_BAN_DURATION,
    INVALID_CHOICE, INVALID_IP, INVALID_NETWORK, INVALID_SETTINGS, NETWORK_LIST_FULL,
    NOTE_TOO_LONG, parse_ban_duration, parse_ip, parse_network,
};
use yggdrasil_ui::server::{
    self as ui, AccessView, BanInput, BanRow, BansView, CheckRow, DetectionSettings, EventView,
    ManageError, ManageFuture, NetworkInput, NetworkRow, NetworksView, ScriptDbNetworkRow,
    SecurityBackend, SettingsForm, WebhookNetworkRow,
};

pub const BACKEND: SecurityBackend = SecurityBackend {
    networks,
    network_add,
    network_remove,
    access_set,
    access_set_all,
    bans,
    ban_add,
    ban_remove,
    settings_save,
    events,
    check,
    ui_security_webhook_networks,
    ui_security_webhook_networks_set,
    ui_script_db_networks,
    ui_set_script_db_networks,
};

/// Marca le `Parts` sintetiche del canale locale della TUI: da lì, e solo
/// da lì, una modifica della sicurezza non ha un IP di richiesta
/// (`ip: None`, nessun controllo anti-chiusura: la TUI è la via di
/// recupero). Una richiesta HTTP non può portare questa estensione.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LocalChannelCall;

/// Amministratore e IP della richiesta. Senza `ClientAddr`: 403, salvo che
/// la chiamata arrivi dal canale locale della TUI.
pub(crate) async fn platform_ctx() -> Result<PlatformCtx, ManageError> {
    let admin: PlatformAdminId = require_platform().await?;
    let local = leptos::prelude::use_context::<axum::http::request::Parts>()
        .is_some_and(|parts| parts.extensions.get::<LocalChannelCall>().is_some());
    if local {
        return Ok(PlatformCtx { admin, ip: None });
    }
    let Some(ip) = server_fn_client_ip() else {
        tracing::warn!("modifica di piattaforma senza l'indirizzo del client: rifiutata");
        return Err(with_status(
            StatusCode::FORBIDDEN,
            ManageError::general(ui::ACCESS_DENIED),
        ));
    };
    Ok(PlatformCtx {
        admin,
        ip: Some(ip),
    })
}

/// Esito dello strato di servizio nei messaggi della sicurezza. I messaggi
/// del dominio non escono: si sceglie il testo fisso dal campo dell'errore,
/// mai dal messaggio né dal valore inserito.
fn fail_security(error: ServiceError) -> ManageError {
    let ServiceError::Invalid { field, .. } = &error else {
        return fail(error, Entity::Settings);
    };
    let (field, text) = match *field {
        service::NETWORK_LIST_FULL_FIELD => ("network", NETWORK_LIST_FULL),
        service::NOTE_FIELD => ("note", NOTE_TOO_LONG),
        service::DUPLICATE_NETWORK_FIELD => ("network", DUPLICATE_NETWORK),
        "network" => ("network", INVALID_NETWORK),
        service::BAN_TRUSTED_FIELD => ("ip", BAN_TRUSTED_REFUSED),
        "ip" => ("ip", INVALID_IP),
        "duration_s" => ("duration_s", INVALID_BAN_DURATION),
        "settings" => ("settings", INVALID_SETTINGS),
        "networks" => return webhook_networks_error(&error),
        _ => return fail(error, Entity::Settings),
    };
    with_status(
        StatusCode::UNPROCESSABLE_ENTITY,
        ManageError::at(field, text),
    )
}

/// Errore delle reti dei webhook: il testo nostro scelto dal tipo di
/// rifiuto, con la rete come parametro quando il servizio la nomina; mai il
/// messaggio del dominio.
fn webhook_networks_error(error: &ServiceError) -> ManageError {
    use yggdrasil_ui::webhooks as texts;
    let ServiceError::Invalid { message, .. } = error else {
        return fail(error.clone(), Entity::Settings);
    };
    let network = message
        .split_whitespace()
        .map(|word| word.trim_end_matches(&[',', ':'][..]))
        .find(|word| {
            word.contains('/') && word.chars().next().is_some_and(|c| c.is_ascii_hexdigit())
        });
    let template = if message.contains("non si apre mai") {
        Some(texts::NETWORK_NEVER_TEMPLATE)
    } else if message.contains("pubblica") {
        Some(texts::NETWORK_PUBLIC_TEMPLATE)
    } else if message.contains("ripetuta") {
        Some(texts::NETWORK_DUPLICATE_TEMPLATE)
    } else if message.contains("tenant sconosciuto") {
        Some(texts::NETWORK_TENANT_TEMPLATE)
    } else {
        None
    };
    let shown = match (template, network) {
        (Some(template), Some(network)) => {
            ManageError::with_params(Some("networks"), template, &[network])
        }
        _ if message.contains("al più") => ManageError::at("networks", texts::NETWORKS_LIMIT),
        _ => ManageError::at("networks", texts::INVALID_NETWORKS),
    };
    with_status(StatusCode::UNPROCESSABLE_ENTITY, shown)
}

fn ban_row(ban: Ban) -> BanRow {
    BanRow {
        id: ban.id.to_hex(),
        ip: ban.ip,
        rule: ban.rule.as_str().to_string(),
        scope: ban.scope.as_str().to_string(),
        start_unix: crate::ui_manage::unix_seconds(ban.start),
        end_unix: crate::ui_manage::unix_seconds(ban.end),
        recidive: ban.recidive,
        by: ban.by,
    }
}

fn detection(rules: RulesInput) -> DetectionSettings {
    DetectionSettings {
        sip_password: rules.sip_password,
        sip_scan: rules.sip_scan,
        web_login: rules.web_login,
        prov_scan: rules.prov_scan,
        ban_base_s: rules.ban_base_s,
        ban_max_s: rules.ban_max_s,
        recidive_s: rules.recidive_s,
    }
}

fn event_view(row: EventRow) -> EventView {
    EventView {
        at_unix: row.at.as_second(),
        source: row.source.to_string(),
        rule: row.rule.map(|rule| rule.as_str().to_string()),
        ip: row.ip.to_string(),
        outcome: row.outcome.name().to_string(),
        detail: row.detail,
    }
}

fn networks() -> ManageFuture<NetworksView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let view = service::networks(&state).await.map_err(fail_security)?;
        let access = service::access(&state).await.map_err(fail_security)?;
        Ok(NetworksView {
            entries: view
                .entries
                .into_iter()
                .map(|entry| NetworkRow {
                    network: entry.network.to_string(),
                    zone: entry.zone.as_str().to_string(),
                    note: entry.note.unwrap_or_default(),
                })
                .collect(),
            implicit: view.implicit,
            access: AccessView {
                sip: access.sip.as_str().to_string(),
                web_tenant: access.web_tenant.as_str().to_string(),
                web_piattaforma: access.web_platform.as_str().to_string(),
                provisioning: access.provisioning.as_str().to_string(),
            },
        })
    })
}

fn network_add(input: NetworkInput) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let network =
            parse_network(&input.network).map_err(|text| rejected_field("network", text))?;
        let network =
            Cidr::parse(&network).map_err(|_| rejected_field("network", INVALID_NETWORK))?;
        let zone: Zone = input
            .zone
            .parse()
            .map_err(|_| rejected_field("zone", INVALID_CHOICE))?;
        let note = input.note.trim();
        let entry = NetworkEntry {
            network,
            zone,
            note: (!note.is_empty()).then(|| note.to_string()),
        };
        service::add_network(&state, &ctx, entry)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("reti", "rete_aggiunta"));
        Ok(())
    })
}

fn network_remove(network: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::remove_network(&state, &ctx, &network)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("reti", "rete_tolta"));
        Ok(())
    })
}

fn access_set(service_name: String, access: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let service_id = match service_name.as_str() {
            "sip" => Service::Sip,
            "web_tenant" => Service::WebTenant,
            "web_piattaforma" => Service::WebPlatform,
            "provisioning" => Service::Provisioning,
            _ => return Err(rejected_field("service", INVALID_CHOICE)),
        };
        let access: Access = access
            .parse()
            .map_err(|_| rejected_field("access", INVALID_CHOICE))?;
        let current = service::access(&state).await.map_err(fail_security)?;
        let mut next: ServiceAccess = current;
        match service_id {
            Service::Sip => next.sip = access,
            Service::WebTenant => next.web_tenant = access,
            Service::WebPlatform => next.web_platform = access,
            Service::Provisioning => next.provisioning = access,
        }
        service::set_access(&state, &ctx, next)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("reti", "accesso_cambiato"));
        Ok(())
    })
}

/// Accesso dei servizi in un solo salvataggio: o cambia tutto o niente.
fn access_set_all(view: AccessView) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let choice = |text: &str| {
            text.parse::<Access>()
                .map_err(|_| rejected_field("access", INVALID_CHOICE))
        };
        // Un client che non conosce il provisioning lo lascia vuoto: resta
        // com'è.
        let provisioning = if view.provisioning.is_empty() {
            service::access(&state)
                .await
                .map_err(fail_security)?
                .provisioning
        } else {
            choice(&view.provisioning)?
        };
        let next = ServiceAccess {
            sip: choice(&view.sip)?,
            web_tenant: choice(&view.web_tenant)?,
            web_platform: choice(&view.web_piattaforma)?,
            provisioning,
        };
        service::set_access(&state, &ctx, next)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("reti", "accesso_cambiato"));
        Ok(())
    })
}

fn bans() -> ManageFuture<BansView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let active = service::bans(&state, false).await.map_err(fail_security)?;
        let history = service::bans(&state, true).await.map_err(fail_security)?;
        let settings = service::settings(&state).await.map_err(fail_security)?;
        Ok(BansView {
            active: active.into_iter().map(ban_row).collect(),
            history: history.into_iter().map(ban_row).collect(),
            settings: detection(settings),
        })
    })
}

fn ban_add(input: BanInput) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let ip = parse_ip(&input.ip).map_err(|text| rejected_field("ip", text))?;
        let duration = parse_ban_duration(&input.duration_s)
            .map_err(|text| rejected_field("duration_s", text))?;
        let scope: BanScope = input
            .scope
            .parse()
            .map_err(|_| rejected_field("scope", INVALID_CHOICE))?;
        service::add_ban(&state, &ctx, &ip, duration, scope)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("blocchi", "blocco_messo"));
        Ok(())
    })
}

fn ban_remove(id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::remove_ban(&state, &ctx, &id)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("blocchi", "blocco_tolto"));
        Ok(())
    })
}

/// Una regola dai suoi tre campi: `true`/`false`, soglia e finestra.
fn rule_from(
    enabled: &str,
    threshold: (&'static str, &str),
    window: (&'static str, &str),
) -> Result<RuleSettings, ManageError> {
    let enabled = match enabled {
        "true" => true,
        "false" => false,
        _ => return Err(rejected_field(threshold.0, INVALID_SETTINGS)),
    };
    let number = |(field, text): (&'static str, &str)| {
        text.trim()
            .parse::<u32>()
            .map_err(|_| rejected_field(field, INVALID_SETTINGS))
    };
    Ok(RuleSettings {
        enabled,
        threshold: number(threshold)?,
        window_min: number(window)?,
    })
}

/// Minuti del campo in secondi. Un campo non toccato (i minuti mostrati,
/// cioè il valore salvato diviso 60) si risalva con il valore originale:
/// un valore salvato di 90 s non diventa 60 s a ogni salvataggio. Solo un
/// campo modificato passa da minuti a secondi.
fn seconds_of(field: &'static str, text: &str, saved_s: u64) -> Result<u64, ManageError> {
    let minutes = text
        .trim()
        .parse::<u64>()
        .map_err(|_| rejected_field(field, INVALID_SETTINGS))?;
    if minutes == saved_s / 60 {
        return Ok(saved_s);
    }
    minutes
        .checked_mul(60)
        .ok_or_else(|| rejected_field(field, INVALID_SETTINGS))
}

fn settings_save(form: SettingsForm) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let saved = service::settings(&state).await.map_err(fail_security)?;
        let rules = RulesInput {
            sip_password: rule_from(
                &form.sip_password_enabled,
                ("sip_password_threshold", &form.sip_password_threshold),
                ("sip_password_window", &form.sip_password_window),
            )?,
            sip_scan: rule_from(
                &form.sip_scan_enabled,
                ("sip_scan_threshold", &form.sip_scan_threshold),
                ("sip_scan_window", &form.sip_scan_window),
            )?,
            web_login: rule_from(
                &form.web_login_enabled,
                ("web_login_threshold", &form.web_login_threshold),
                ("web_login_window", &form.web_login_window),
            )?,
            // Un client che non manda la regola la lascia com'è.
            prov_scan: if form.prov_scan_enabled.is_empty() {
                saved.prov_scan
            } else {
                rule_from(
                    &form.prov_scan_enabled,
                    ("prov_scan_threshold", &form.prov_scan_threshold),
                    ("prov_scan_window", &form.prov_scan_window),
                )?
            },
            ban_base_s: seconds_of("ban_base_min", &form.ban_base_min, saved.ban_base_s)?,
            ban_max_s: seconds_of("ban_max_min", &form.ban_max_min, saved.ban_max_s)?,
            recidive_s: seconds_of("recidive_min", &form.recidive_min, saved.recidive_s)?,
        };
        service::set_settings(&state, &ctx, rules)
            .await
            .map_err(fail_security)?;
        redirect_to(&done_path("blocchi", "impostazioni_salvate"));
        Ok(())
    })
}

fn events() -> ManageFuture<Vec<EventView>> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        Ok(service::events(&state)
            .into_iter()
            .map(event_view)
            .collect())
    })
}

/// Reti interne che i webhook possono raggiungere (Fase 4, pezzo 9).
fn ui_security_webhook_networks() -> ManageFuture<Vec<WebhookNetworkRow>> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let networks = crate::services::webhooks::webhook_networks(&state)
            .await
            .map_err(fail_security)?;
        Ok(networks)
    })
}

/// Sostituisce l'elenco intero; risponde con quello riletto. Senza
/// `ClientAddr` 403, come le altre modifiche della piattaforma.
fn ui_security_webhook_networks_set(
    rows: Vec<WebhookNetworkRow>,
) -> ManageFuture<Vec<WebhookNetworkRow>> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let saved = crate::services::webhooks::set_webhook_networks(&state, &ctx, rows)
            .await
            .map_err(fail_security)?;
        Ok(saved)
    })
}

/// Errore della lista dei database degli script: il testo nostro scelto dal
/// tipo di rifiuto, con la rete come parametro quando il servizio la nomina
/// (scritta da `Cidr`); mai il messaggio del dominio.
fn script_db_networks_error(error: ServiceError) -> ManageError {
    use yggdrasil_ui::webhooks as texts;
    let ServiceError::Invalid { message, .. } = &error else {
        return fail(error, Entity::Settings);
    };
    if message == crate::services::script_db_networks::OWN_MONGO_UNKNOWN_TEXT {
        return with_status(
            StatusCode::UNPROCESSABLE_ENTITY,
            ManageError::at("networks", texts::DB_NETWORKS_OWN_MONGO_UNKNOWN),
        );
    }
    let network = message
        .strip_prefix("la rete ")
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|word| word.contains('/'));
    let template = if message.contains(crate::services::script_db_networks::OWN_MONGO_TEXT) {
        Some(texts::DB_NETWORK_OWN_MONGO_TEMPLATE)
    } else if message.contains("ripetuta") {
        Some(texts::DB_NETWORK_DUPLICATE_TEMPLATE)
    } else if message.contains("porte") || message.contains("porta 0") {
        Some(texts::DB_NETWORK_PORTS_TEMPLATE)
    } else if message.contains("tenant sconosciuto") {
        Some(texts::NETWORK_TENANT_TEMPLATE)
    } else if message.contains("pubblica")
        || message.contains("non si ammette")
        || message.contains("classe ammessa")
    {
        Some(texts::DB_NETWORK_CLASS_TEMPLATE)
    } else {
        None
    };
    let shown = match (template, network) {
        (Some(template), Some(network)) => {
            ManageError::with_params(Some("networks"), template, &[network])
        }
        _ if message.contains("al più") => ManageError::at("networks", texts::DB_NETWORKS_LIMIT),
        _ => ManageError::at("networks", texts::DB_NETWORKS_INVALID),
    };
    with_status(StatusCode::UNPROCESSABLE_ENTITY, shown)
}

/// Indirizzi non pubblici ammessi per i database degli script (Fase 5,
/// pezzo 6).
fn ui_script_db_networks() -> ManageFuture<Vec<ScriptDbNetworkRow>> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        crate::services::script_db_networks::script_db_networks(&state)
            .await
            .map_err(script_db_networks_error)
    })
}

/// Sostituisce la lista intera; risponde con quella riletta. Senza
/// `ClientAddr` 403, come le altre modifiche della piattaforma.
fn ui_set_script_db_networks(
    rows: Vec<ScriptDbNetworkRow>,
) -> ManageFuture<Vec<ScriptDbNetworkRow>> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        crate::services::script_db_networks::set_script_db_networks(&state, &ctx, rows)
            .await
            .map_err(script_db_networks_error)
    })
}

fn check() -> ManageFuture<Vec<CheckRow>> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        match service::check(&state).await {
            Ok(results) => Ok(results
                .into_iter()
                .map(|result| CheckRow {
                    id: result.id,
                    level: match result.level {
                        crate::security::check::CheckLevel::Ok => "ok",
                        crate::security::check::CheckLevel::Warning => "avviso",
                        crate::security::check::CheckLevel::Error => "errore",
                    }
                    .to_string(),
                    title: result.title,
                    remedy: result.remedy,
                })
                .collect()),
            Err(ServiceError::Unavailable { .. }) => Err(with_status(
                StatusCode::SERVICE_UNAVAILABLE,
                ManageError::general(CHECK_UNAVAILABLE),
            )),
            Err(error) => Err(fail_security(error)),
        }
    })
}
