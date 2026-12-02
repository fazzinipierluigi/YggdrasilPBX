//! Sicurezza di piattaforma sul canale locale (Fase 2, pezzo 7).
//!
//! Chiamano direttamente i servizi di `services::security`, gli stessi della
//! REST `/platform/security/...` e delle pagine, con l'amministratore della
//! sessione e `ip: None`: dalla TUI il controllo anti-chiusura fuori non si
//! applica, perché la TUI è la via di recupero se una regola chiude
//! l'accesso al pannello. L'audit parte comunque, senza IP.
//!
//! Solo con una sessione di piattaforma (`require_platform`, come le server
//! function della pagina). Nessun valore delle richieste finisce nel log.

use crate::security::detector::{EventRow, Outcome};
use crate::services::ServiceError;
use crate::services::security::{self as service, PlatformCtx, RulesInput};
use crate::tenant::AppState;
use crate::ui_manage::{Entity, app_state, manage_error, require_platform};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_telephony::security::{
    Access, Ban, BanScope, Cidr, NetworkEntry, RuleSettings, ServiceAccess, Zone,
};
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::{
    AccessView, BanRow, BansView, CheckRow, DetectionSettings, EventView, ImplicitRow, NOT_FOUND,
    NetworkInput, NetworkRow, NetworksView, RuleView,
};

/// Messaggio mostrato per un errore del servizio: il testo del dominio per
/// i valori non validi, il resto come nella web.
fn failure(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { message, .. } => ManageError::general(&message),
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        other => manage_error(other, Entity::Settings).1,
    }
}

fn json<T: Serialize>(value: T) -> Result<Value, ServiceError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("risposta della sicurezza non serializzabile");
        ServiceError::Internal
    })
}

/// Nome (come nella REST) di un valore con `serde(rename)`.
fn name<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

fn zone(text: &str) -> Result<Zone, ServiceError> {
    match text {
        "fidata" => Ok(Zone::Trusted),
        "bloccata" => Ok(Zone::Blocked),
        _ => Err(invalid("zone", "Zona non valida")),
    }
}

fn access(text: &str) -> Result<Access, ServiceError> {
    match text {
        "tutti" => Ok(Access::All),
        "solo_fidate" => Ok(Access::TrustedOnly),
        _ => Err(invalid("access", "Accesso non valido")),
    }
}

fn scope(text: &str) -> Result<BanScope, ServiceError> {
    match text {
        "sip" => Ok(BanScope::Sip),
        "web" => Ok(BanScope::Web),
        "tutti" => Ok(BanScope::All),
        _ => Err(invalid("scope", "Ambito non valido")),
    }
}

fn access_view(access: ServiceAccess) -> AccessView {
    AccessView {
        sip: name(&access.sip),
        web_tenant: name(&access.web_tenant),
        web_piattaforma: name(&access.web_platform),
    }
}

fn ban_row(ban: Ban) -> BanRow {
    BanRow {
        id: ban.id.to_hex(),
        ip: ban.ip,
        rule: name(&ban.rule),
        scope: name(&ban.scope),
        start_unix: ban.start.timestamp_millis().div_euclid(1000),
        end_unix: ban.end.timestamp_millis().div_euclid(1000),
        recidive: ban.recidive,
        by: ban.by,
    }
}

fn rule_view(rule: RuleSettings) -> RuleView {
    RuleView {
        enabled: rule.enabled,
        threshold: rule.threshold,
        window_min: rule.window_min,
    }
}

fn rule_settings(rule: &RuleView) -> RuleSettings {
    RuleSettings {
        enabled: rule.enabled,
        threshold: rule.threshold,
        window_min: rule.window_min,
    }
}

fn detection(rules: RulesInput) -> DetectionSettings {
    DetectionSettings {
        sip_password: rule_view(rules.sip_password),
        sip_scan: rule_view(rules.sip_scan),
        web_login: rule_view(rules.web_login),
        ban_base_s: rules.ban_base_s,
        ban_max_s: rules.ban_max_s,
        recidive_s: rules.recidive_s,
    }
}

fn outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Counted => "contato",
        Outcome::IgnoredTrusted => "ignorato_fidato",
        Outcome::IgnoredGlobalAcl => "ignorato_acl",
        Outcome::Remembered => "ricordato",
        Outcome::Ban { .. } => "blocco",
    }
}

fn event_view(row: EventRow) -> EventView {
    EventView {
        at_unix: row.at.as_second(),
        source: row.source.to_string(),
        rule: row.rule.as_ref().map(name),
        ip: row.ip.to_string(),
        outcome: outcome_name(row.outcome).to_string(),
    }
}

async fn networks(state: &AppState) -> Result<NetworksView, ServiceError> {
    let view = service::networks(state).await?;
    let current = service::access(state).await?;
    Ok(NetworksView {
        entries: view
            .entries
            .into_iter()
            .map(|entry| NetworkRow {
                network: entry.network.to_string(),
                zone: name(&entry.zone),
                note: entry.note.unwrap_or_default(),
            })
            .collect(),
        implicit: view
            .implicit
            .into_iter()
            .map(|row| ImplicitRow {
                network: row.network,
                reason: row.reason,
            })
            .collect(),
        access: access_view(current),
    })
}

async fn bans(state: &AppState, history: bool) -> Result<BansView, ServiceError> {
    let active = service::bans(state, false).await?;
    let past = if history {
        let ids: Vec<_> = active.iter().map(|ban| ban.id).collect();
        service::bans(state, true)
            .await?
            .into_iter()
            .filter(|ban| !ids.contains(&ban.id))
            .collect()
    } else {
        Vec::new()
    };
    Ok(BansView {
        active: active.into_iter().map(ban_row).collect(),
        history: past.into_iter().map(ban_row).collect(),
        settings: detection(service::settings(state).await?),
    })
}

async fn add_network(
    state: &AppState,
    ctx: &PlatformCtx,
    input: NetworkInput,
) -> Result<(), ServiceError> {
    let network = Cidr::parse(input.network.trim()).map_err(|error| ServiceError::Invalid {
        field: "network",
        message: error.to_string(),
    })?;
    let note = input.note.trim();
    let entry = NetworkEntry {
        network,
        zone: zone(&input.zone)?,
        note: (!note.is_empty()).then(|| note.to_string()),
    };
    service::add_network(state, ctx, entry).await
}

async fn execute(state: &AppState, ctx: &PlatformCtx, op: Op) -> Result<Value, ServiceError> {
    match op {
        Op::PlatformSecurityNetworks => json(networks(state).await?),
        Op::PlatformSecurityNetworkAdd { entry } => {
            add_network(state, ctx, entry).await?;
            Ok(Value::Null)
        }
        Op::PlatformSecurityNetworkRemove { network } => {
            service::remove_network(state, ctx, &network).await?;
            Ok(Value::Null)
        }
        Op::PlatformSecurityAccessSet { access: view } => {
            let new = ServiceAccess {
                sip: access(&view.sip)?,
                web_tenant: access(&view.web_tenant)?,
                web_platform: access(&view.web_piattaforma)?,
            };
            service::set_access(state, ctx, new).await?;
            Ok(Value::Null)
        }
        Op::PlatformSecurityBans { history } => json(bans(state, history).await?),
        Op::PlatformSecurityBanAdd {
            ip,
            duration_s,
            scope: text,
        } => {
            service::add_ban(state, ctx, &ip, duration_s, scope(&text)?).await?;
            Ok(Value::Null)
        }
        Op::PlatformSecurityBanRemove { id } => {
            service::remove_ban(state, ctx, &id).await?;
            Ok(Value::Null)
        }
        Op::PlatformSecurityEvents => {
            let rows: Vec<EventView> = service::events(state).into_iter().map(event_view).collect();
            json(rows)
        }
        Op::PlatformSecuritySettingsSet { input } => {
            let rules = RulesInput {
                sip_password: rule_settings(&input.sip_password),
                sip_scan: rule_settings(&input.sip_scan),
                web_login: rule_settings(&input.web_login),
                ban_base_s: input.ban_base_s,
                ban_max_s: input.ban_max_s,
                recidive_s: input.recidive_s,
            };
            service::set_settings(state, ctx, rules).await?;
            Ok(Value::Null)
        }
        Op::PlatformSecurityCheck => {
            let rows: Vec<CheckRow> = service::check(state)
                .await?
                .into_iter()
                .map(|result| CheckRow {
                    id: result.id,
                    level: name(&result.level),
                    title: result.title,
                    remedy: result.remedy,
                })
                .collect();
            json(rows)
        }
        // Le altre operazioni non passano di qui.
        _ => Err(ServiceError::Internal),
    }
}

/// Esegue una `Op` della sicurezza con la sessione di piattaforma del
/// contesto; `ip: None`, quindi nessun controllo anti-chiusura.
pub(super) async fn run(op: Op) -> Result<Value, ManageError> {
    let admin = require_platform().await?;
    let state = app_state()?;
    let ctx = PlatformCtx { admin, ip: None };
    execute(&state, &ctx, op).await.map_err(failure)
}
