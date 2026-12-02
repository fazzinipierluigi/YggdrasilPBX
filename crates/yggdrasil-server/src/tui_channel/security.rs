//! Sicurezza di piattaforma sul canale locale (Fase 2, pezzo 7).
//!
//! Passa dalle stesse funzioni della pagina web (`SecurityBackend` di
//! `ManageBackend`, in `ui_security`): sessione di piattaforma, convalide,
//! servizi, audit e messaggi d'errore sono quelli della web. Qui si
//! traducono solo le forme delle `Op` in quelle del backend.
//!
//! Le `Parts` sintetiche del canale portano `LocalChannelCall`: il backend
//! allora lavora con `ip: None`, quindi il controllo anti-chiusura fuori non
//! si applica (la TUI è la via di recupero se una regola chiude l'accesso al
//! pannello). L'audit parte comunque, senza IP.
//!
//! Nessun valore delle richieste finisce nel log.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::security::INVALID_SETTINGS;
use yggdrasil_ui::server::{BanInput, BansView, DetectionSettings, RuleView, SettingsForm};

fn json<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("risposta della sicurezza non serializzabile");
        ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE)
    })
}

/// Con `history` anche lo storico dei 30 giorni, senza i blocchi attivi (il
/// backend li ripete); senza, solo i blocchi attivi.
fn bans_view(mut view: BansView, history: bool) -> BansView {
    if history {
        let active: Vec<String> = view.active.iter().map(|ban| ban.id.clone()).collect();
        view.history.retain(|ban| !active.contains(&ban.id));
    } else {
        view.history.clear();
    }
    view
}

/// Minuti di un valore in secondi: solo multipli di 60, come i campi della
/// web.
fn minutes(seconds: u64) -> Result<String, ManageError> {
    if seconds.is_multiple_of(60) {
        Ok((seconds / 60).to_string())
    } else {
        Err(ManageError::general(INVALID_SETTINGS))
    }
}

fn settings_form(input: &DetectionSettings) -> Result<SettingsForm, ManageError> {
    let rule = |rule: &RuleView| {
        (
            rule.enabled.to_string(),
            rule.threshold.to_string(),
            rule.window_min.to_string(),
        )
    };
    let (sip_password_enabled, sip_password_threshold, sip_password_window) =
        rule(&input.sip_password);
    let (sip_scan_enabled, sip_scan_threshold, sip_scan_window) = rule(&input.sip_scan);
    let (web_login_enabled, web_login_threshold, web_login_window) = rule(&input.web_login);
    Ok(SettingsForm {
        sip_password_enabled,
        sip_password_threshold,
        sip_password_window,
        sip_scan_enabled,
        sip_scan_threshold,
        sip_scan_window,
        web_login_enabled,
        web_login_threshold,
        web_login_window,
        ban_base_min: minutes(input.ban_base_s)?,
        ban_max_min: minutes(input.ban_max_s)?,
        recidive_min: minutes(input.recidive_s)?,
    })
}

/// Esegue una `Op` della sicurezza con le funzioni della web.
pub(super) async fn run(op: Op) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.security;
    match op {
        Op::PlatformSecurityNetworks => json((b.networks)().await?),
        Op::PlatformSecurityNetworkAdd { entry } => json((b.network_add)(entry).await?),
        Op::PlatformSecurityNetworkRemove { network } => json((b.network_remove)(network).await?),
        Op::PlatformSecurityAccessSet { access } => {
            // Il backend cambia un servizio alla volta: solo quelli che
            // differiscono dall'accesso attuale.
            let current = (b.networks)().await?.access;
            let wanted = [
                ("sip", current.sip, access.sip),
                ("web_tenant", current.web_tenant, access.web_tenant),
                (
                    "web_piattaforma",
                    current.web_piattaforma,
                    access.web_piattaforma,
                ),
            ];
            for (service, now, next) in wanted {
                if now != next {
                    (b.access_set)(service.to_string(), next).await?;
                }
            }
            Ok(Value::Null)
        }
        Op::PlatformSecurityBans { history } => json(bans_view((b.bans)().await?, history)),
        Op::PlatformSecurityBanAdd {
            ip,
            duration_s,
            scope,
        } => json(
            (b.ban_add)(BanInput {
                ip,
                duration_s: duration_s.to_string(),
                scope,
            })
            .await?,
        ),
        Op::PlatformSecurityBanRemove { id } => json((b.ban_remove)(id).await?),
        Op::PlatformSecurityEvents => json((b.events)().await?),
        Op::PlatformSecuritySettingsSet { input } => {
            json((b.settings_save)(settings_form(&input)?).await?)
        }
        Op::PlatformSecurityCheck => json((b.check)().await?),
        // Le altre operazioni non passano di qui.
        _ => Err(ManageError::general(
            yggdrasil_ui::server::SERVICE_UNAVAILABLE,
        )),
    }
}
