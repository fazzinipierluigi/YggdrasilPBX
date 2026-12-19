//! Esecuzione di una `Op` con le funzioni dei backend della UI web, nel
//! contesto di Leptos sintetico.
//!
//! Le funzioni `ui_*` leggono lo stato dell'app e i cookie dal contesto di
//! Leptos: qui ogni chiamata ha un `Owner` nuovo con `AppState`, i backend e
//! le `Parts` di una richiesta `POST /tui/<op>` con l'intestazione `Cookie`
//! della sessione (firmata come la manda il browser). Il percorso non è
//! `/api/…`: nessuno stato HTTP viene impostato e le `ResponseOptions`
//! messe nel contesto (per i redirect dopo un'operazione riuscita) vengono
//! scartate. Senza `Host` nessun server SIP proposto nelle credenziali.

use super::link;
use super::session::Auth;
use crate::tenant::AppState;
use crate::ui::STATUS_BACKEND;
use crate::ui_manage::MANAGE_BACKEND;
use axum::http::{HeaderValue, Method, Request, header};
use leptos::prelude::provide_context;
use leptos::reactive::computed::ScopedFuture;
use leptos::reactive::owner::Owner;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_asterisk_supervisor::AsteriskDesired;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::{ACCESS_DENIED, SERVICE_UNAVAILABLE};

/// Esegue `op` per la sessione `auth`. Un'operazione della piattaforma con
/// una sessione di tenant, o viceversa, è `ACCESS_DENIED` senza chiamare
/// nulla; il resto dei controlli lo fanno le funzioni della web.
pub(super) async fn call(state: &AppState, auth: &Auth, op: Op) -> Result<Value, ManageError> {
    let tenant = auth.tenant().map(str::to_string);
    if op.is_platform() == tenant.is_some() {
        return Err(ManageError::general(ACCESS_DENIED));
    }
    let parts = synthetic_parts(op.name(), auth.cookie())?;
    let owner = Owner::new();
    let future = owner.with(|| {
        provide_context(state.clone());
        provide_context(MANAGE_BACKEND);
        provide_context(STATUS_BACKEND);
        provide_context(parts);
        provide_context(leptos_axum::ResponseOptions::default());
        ScopedFuture::new_untracked(run(op, tenant.unwrap_or_default()))
    });
    let result = future.await;
    drop(owner);
    result
}

fn synthetic_parts(
    name: &str,
    cookie: &HeaderValue,
) -> Result<axum::http::request::Parts, ManageError> {
    Request::builder()
        .method(Method::POST)
        .uri(format!("/tui/{name}"))
        .header(header::COOKIE, cookie.clone())
        .extension(crate::ui_security::LocalChannelCall)
        .body(())
        .map(|request| request.into_parts().0)
        .map_err(|error| {
            tracing::error!("richiesta sintetica del canale locale non costruita: {error}");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
}

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    super::json(result?, "risposta del canale locale")
}

/// Avvio o arresto di Asterisk: sessione di piattaforma (come
/// `require_platform` delle server function), poi il comando al
/// supervisore. Senza supervisore (ricevitore caduto) il valore resta
/// comunque scritto: non è un errore dell'operatore.
async fn asterisk(desired: AsteriskDesired) -> Result<Value, ManageError> {
    crate::ui_manage::require_platform().await?;
    let state = crate::ui_manage::app_state()?;
    state.asterisk_control.send_replace(desired);
    tracing::info!("canale locale della TUI: Asterisk {desired:?} richiesto dall'operatore");
    Ok(Value::Null)
}

/// Stessa funzione della web per ogni `Op`, con il tenant della sessione
/// (`t`) per quelle del tenant.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let m = MANAGE_BACKEND;
    let s = STATUS_BACKEND;
    let a = m.call_apps;
    let c = m.call_services;
    let p = m.presence;
    match op {
        Op::TenantSystemStatus => json((s.tenant_system_status)(t).await.map_err(Into::into)),
        Op::PlatformSystemStatus => json((s.platform_system_status)().await.map_err(Into::into)),
        Op::AsteriskStart => asterisk(AsteriskDesired::Running).await,
        Op::AsteriskStop => asterisk(AsteriskDesired::Stopped).await,
        Op::ExtensionsList => json((m.extensions_list)(t).await),
        Op::ExtensionGet { number } => json((m.extension_get)(t, number).await),
        Op::ExtensionBlockers { number } => json((m.extension_blockers)(t, number).await),
        Op::ExtensionCreate { input } => json((m.extension_create)(t, input).await),
        Op::ExtensionUpdate { input } => json((m.extension_update)(t, input).await),
        Op::ExtensionDelete { number } => json((m.extension_delete)(t, number).await),
        Op::ExtensionRegeneratePassword { number } => {
            json((m.extension_regenerate_password)(t, number).await)
        }
        Op::ExtensionFormOptions => json((m.extension_form_options)(t).await),
        Op::ExtensionSave { input } => json((m.extension_save)(t, *input).await),
        Op::ExtensionSetPin { number, pin } => json((m.extension_set_pin)(t, number, pin.0).await),
        Op::ExtensionClearPin { number } => json((m.extension_clear_pin)(t, number).await),
        op @ (Op::ExtensionLinkableUsers
        | Op::ExtensionLinkSet { .. }
        | Op::ExtensionSaveLinked { .. }) => link::run(op, t).await,
        Op::DeskLogin { desk, user } => json((m.desk_login)(t, desk, user).await),
        Op::DeskLogout { desk } => json((m.desk_logout)(t, desk).await),
        Op::ClassesList => json((m.classes_list)(t).await),
        Op::ClassGet { name } => json((m.class_get)(t, name).await),
        Op::ClassRouteOptions => json((m.class_route_options)(t).await),
        Op::ClassCreate { input } => json((m.class_create)(t, input).await),
        Op::ClassUpdate { input } => json((m.class_update)(t, input).await),
        Op::ClassDelete { name } => json((m.class_delete)(t, name).await),
        Op::QueuesList => json((m.queues_list)(t).await),
        Op::QueueGet { number } => json((m.queue_get)(t, number).await),
        Op::QueueBlockers { number } => json((m.queue_blockers)(t, number).await),
        Op::QueueMemberOptions => json((m.queue_member_options)(t).await),
        Op::QueueCreate { input } => json((m.queue_create)(t, input).await),
        Op::QueueUpdate { input } => json((m.queue_update)(t, input).await),
        Op::QueueDelete { number } => json((m.queue_delete)(t, number).await),
        Op::TrunksList => json((m.trunks_list)(t).await),
        Op::TrunkGet { name } => json((m.trunk_get)(t, name).await),
        Op::TrunkBlockers { name } => json((m.trunk_blockers)(t, name).await),
        Op::TrunkCreate { input } => json((m.trunk_create)(t, input).await),
        Op::TrunkUpdate { input } => json((m.trunk_update)(t, input).await),
        Op::TrunkDelete { name } => json((m.trunk_delete)(t, name).await),
        Op::TrunkRequestApproval { name } => json((m.trunk_request_approval)(t, name).await),
        Op::TrunkPricing { name } => json((m.trunk_pricing)(t, name).await),
        Op::TrunkTariffSet { name, tariff } => json((m.trunk_tariff_set)(t, name, tariff).await),
        Op::TrunkLimitSet { name, max_channels } => {
            json((m.trunk_limit_set)(t, name, max_channels).await)
        }
        Op::SchedulesList => json((m.schedules_list)(t).await),
        Op::ScheduleGet { name } => json((m.schedule_get)(t, name).await),
        Op::SchedulePreview { name } => json((m.schedule_preview)(t, name).await),
        Op::ScheduleCreate { input } => json((m.schedule_create)(t, input).await),
        Op::ScheduleUpdate { input } => json((m.schedule_update)(t, input).await),
        Op::ScheduleDelete { name } => json((m.schedule_delete)(t, name).await),
        Op::ScheduleCreateHolidays { name } => json((m.schedule_create_holidays)(t, name).await),
        Op::OutboundRoutesList => json((m.outbound_routes_list)(t).await),
        Op::OutboundRouteGet { name } => json((m.outbound_route_get)(t, name).await),
        Op::OutboundRouteOptions => json((m.outbound_route_options)(t).await),
        Op::OutboundRouteCreate { input } => json((m.outbound_route_create)(t, input).await),
        Op::OutboundRouteUpdate { input } => json((m.outbound_route_update)(t, input).await),
        Op::OutboundRouteDelete { name } => json((m.outbound_route_delete)(t, name).await),
        Op::OutboundRouteMove { name, direction } => {
            json((m.outbound_route_move)(t, name, direction).await)
        }
        Op::InboundRoutesList => json((m.inbound_routes_list)(t).await),
        Op::InboundRouteGet { name } => json((m.inbound_route_get)(t, name).await),
        Op::InboundRouteOptions => json((m.inbound_route_options)(t).await),
        Op::InboundRouteCreate { input } => json((m.inbound_route_create)(t, input).await),
        Op::InboundRouteUpdate { input } => json((m.inbound_route_update)(t, input).await),
        Op::InboundRouteDelete { name } => json((m.inbound_route_delete)(t, name).await),
        Op::InboundRouteRules { name } => json((m.inbound_route_rules)(t, name).await),
        Op::InboundRulesSet { name, rules } => json((m.inbound_rules_set)(t, name, rules).await),
        Op::InboundRulesReorder { name, rules } => {
            json((m.inbound_rules_reorder)(t, name, rules).await)
        }
        Op::OutboundRouteRules { name } => json((m.outbound_route_rules)(t, name).await),
        Op::OutboundRulesSet { name, rules } => json((m.outbound_rules_set)(t, name, rules).await),
        Op::OutboundRulesReorder { name, rules } => {
            json((m.outbound_rules_reorder)(t, name, rules).await)
        }
        Op::OutboundFallbackSet {
            name,
            trunks,
            strategy,
        } => json((m.outbound_fallback_set)(t, name, trunks, strategy).await),
        Op::ActiveCallsList => json((m.active_calls_list)(t).await),
        Op::PlatformActiveCalls => json((m.platform_active_calls)().await),
        Op::TenantDashboardCounts => json((m.tenant_dashboard_counts)(t).await),
        Op::PlatformDashboardCounts => json((m.platform_dashboard_counts)().await),
        Op::PlatformIpTrunks => json((m.platform_ip_trunks)().await),
        Op::PlatformTrunkApprove { target } => json((m.platform_trunk_approve)(target).await),
        Op::PlatformTrunkReject { target, reason } => {
            json((m.platform_trunk_reject)(target, reason).await)
        }
        Op::PlatformTrunkRevoke { target, reason } => {
            json((m.platform_trunk_revoke)(target, reason).await)
        }
        op @ (Op::PlatformSecurityNetworks
        | Op::PlatformSecurityNetworkAdd { .. }
        | Op::PlatformSecurityNetworkRemove { .. }
        | Op::PlatformSecurityAccessSet { .. }
        | Op::PlatformSecurityBans { .. }
        | Op::PlatformSecurityBanAdd { .. }
        | Op::PlatformSecurityBanRemove { .. }
        | Op::PlatformSecurityEvents
        | Op::PlatformSecuritySettingsSet { .. }
        | Op::PlatformSecurityCheck
        | Op::PlatformWebhookNetworksGet
        | Op::PlatformWebhookNetworksSet { .. }
        | Op::ScriptDbNetworksGet
        | Op::ScriptDbNetworksSet { .. }) => super::security::run(op).await,
        op @ (Op::SipTlsGet | Op::SipTlsSet { .. } | Op::SipTlsReload) => {
            super::sip_tls::run(op).await
        }
        op @ (Op::PlatformBackupStatus
        | Op::PlatformBackupSettingsSet { .. }
        | Op::PlatformBackupRun
        | Op::PlatformBackupDelete { .. }
        | Op::PlatformBackupRestore { .. }) => super::backup::run(op).await,
        Op::CdrSearch { query } => json((m.cdr_search)(t, query).await),
        Op::CdrSetView { view } => json((m.cdr_set_view)(t, view).await),
        Op::TenantSettingsGet => json((m.tenant_settings_get)(t).await),
        Op::TenantSettingsUpdate { input } => json((m.tenant_settings_update)(t, input).await),
        Op::TenantTimezoneGet => json((m.tenant_timezone_get)(t).await),
        Op::TenantTimezoneSet { timezone } => json((m.tenant_timezone_set)(t, timezone).await),
        Op::SoundsList => json((a.sounds_list)(t).await),
        Op::SoundGet { name } => json((a.sound_get)(t, name).await),
        Op::SoundCreate {
            name,
            description,
            phone_code,
        } => json((a.sound_create)(t, name, description, phone_code).await),
        Op::SoundUpdate {
            name,
            description,
            phone_code,
        } => json((a.sound_update)(t, name, description, phone_code).await),
        Op::SoundDelete { name } => json((a.sound_delete)(t, name).await),
        Op::SoundUploadPath { name, file } => {
            json(crate::ui_call_apps::sound_upload_path(t, name, file).await)
        }
        Op::IvrsList => json((a.ivrs_list)(t).await),
        Op::IvrGet { name } => json((a.ivr_get)(t, name).await),
        Op::IvrOptions => json((a.ivr_options)(t).await),
        Op::IvrSave { creating, payload } => json((a.ivr_save)(t, creating, payload).await),
        Op::IvrDelete { name } => json((a.ivr_delete)(t, name).await),
        Op::RingGroupsList => json((a.ring_groups_list)(t).await),
        Op::RingGroupGet { name } => json((a.ring_group_get)(t, name).await),
        Op::RingGroupOptions => json((a.ring_group_options)(t).await),
        Op::RingGroupSave { creating, payload } => {
            json((a.ring_group_save)(t, creating, payload).await)
        }
        Op::RingGroupDelete { name } => json((a.ring_group_delete)(t, name).await),
        Op::QueueAppGet { number } => json((a.queue_app_get)(t, number).await),
        Op::QueueAppOptions => json((a.queue_app_options)(t).await),
        Op::QueueAppSave { number, payload } => json((a.queue_app_save)(t, number, payload).await),
        Op::QueueLive { number } => json((a.queue_live)(t, number).await),
        Op::QueueAgentAction {
            number,
            extension,
            action,
        } => json((a.queue_agent_action)(t, number, extension, action).await),
        Op::FollowMeGet { number } => json((a.follow_me_get)(t, number).await),
        Op::FollowMeOptions => json((a.follow_me_options)(t).await),
        Op::FollowMeSave { number, payload } => json((a.follow_me_save)(t, number, payload).await),
        Op::FollowMeClear { number } => json((a.follow_me_clear)(t, number).await),
        Op::FollowMeSetActive { number, active } => {
            json((a.follow_me_set_active)(t, number, active).await)
        }
        Op::PresenceList => json((p.presence_list)(t).await),
        Op::PresenceGet { number } => json((p.presence_get)(t, number).await),
        Op::PresenceSetDnd { number, dnd } => json((p.presence_set_dnd)(t, number, dnd).await),
        Op::PresenceSetStatus { number, status } => {
            json((p.presence_set_status)(t, number, status).await)
        }
        Op::ParkingLotsList => json((c.parking_lots_list)(t).await),
        Op::ParkingLotGet { name } => json((c.parking_lot_get)(t, name).await),
        Op::ParkingLotOptions => json((c.parking_lot_options)(t).await),
        Op::ParkingLotSave { creating, payload } => {
            json((c.parking_lot_save)(t, creating, payload).await)
        }
        Op::ParkingLotDelete { name } => json((c.parking_lot_delete)(t, name).await),
        Op::ParkingLive { name } => json((c.parking_live)(t, name).await),
        Op::PageGroupsList => json((c.page_groups_list)(t).await),
        Op::PageGroupGet { name } => json((c.page_group_get)(t, name).await),
        Op::PageGroupOptions => json((c.page_group_options)(t).await),
        Op::PageGroupSave { creating, payload } => {
            json((c.page_group_save)(t, creating, payload).await)
        }
        Op::PageGroupDelete { name } => json((c.page_group_delete)(t, name).await),
        Op::SecretaryFilterGet { number } => json((c.secretary_filter_get)(t, number).await),
        Op::SecretaryFilterSave { number, payload } => {
            json((c.secretary_filter_save)(t, number, payload).await)
        }
        Op::SecretaryFilterClear { number } => json((c.secretary_filter_clear)(t, number).await),
        Op::SecretaryFilterSetActive { number, active } => {
            json((c.secretary_filter_set_active)(t, number, active).await)
        }
        Op::TrunkForeignCliSet { name, accepts } => {
            json((a.trunk_foreign_cli_set)(t, name, accepts).await)
        }
        Op::TenantLanguageGet => json((a.tenant_language_get)(t).await),
        Op::TenantLanguageSet { language } => json((a.tenant_language_set)(t, language).await),
        Op::InboundRouteRefused { name } => json((a.inbound_route_refused)(t, name).await),
        op @ (Op::VoicemailBoxesList
        | Op::VoicemailMessages { .. }
        | Op::VoicemailMarkRead { .. }
        | Op::VoicemailMessageDelete { .. }
        | Op::ConferenceRoomsList
        | Op::ConferenceLive { .. }
        | Op::ConferenceParticipant { .. }
        | Op::ConferenceRoomAction { .. }) => super::voice::run(op, t).await,
        op @ (Op::PhonesList
        | Op::PhoneGet { .. }
        | Op::PhoneCreate { .. }
        | Op::PhoneUpdate { .. }
        | Op::PhoneDelete { .. }
        | Op::ProvisioningGet
        | Op::ProvisioningSet { .. }
        | Op::ProvisioningRotate { .. }
        | Op::ProvisioningUnknownList
        | Op::ProvisioningUnknownDelete { .. }
        | Op::PhoneModels
        | Op::PhoneKeysGet { .. }
        | Op::PhoneKeysSet { .. }
        | Op::PhoneTemplatesList
        | Op::PhoneTemplateGet { .. }
        | Op::PhoneTemplateSet { .. }
        | Op::PhoneTemplateDelete { .. }
        | Op::PhoneFilesList
        | Op::PhoneFileGet { .. }
        | Op::PhoneFilePreview { .. }
        | Op::PhoneFileDelete { .. }
        | Op::FirmwareList
        | Op::FirmwareChoiceSet { .. }
        | Op::DirectorySettingsGet
        | Op::DirectorySettingsSet { .. }) => super::phones::run(op, t).await,
        op @ (Op::PlatformProvisioningGet
        | Op::PlatformProvisioningSet { .. }
        | Op::TftpGet
        | Op::TftpSet { .. }
        | Op::FirmwareLibrary
        | Op::FirmwareDefaultSet { .. }
        | Op::FirmwareDelete { .. }) => super::phones::run(op, t).await,
        op @ (Op::ContactsList { .. }
        | Op::ContactGet { .. }
        | Op::ContactSave { .. }
        | Op::ContactDelete { .. }
        | Op::ContactsDelete { .. }
        | Op::ContactLookup { .. }
        | Op::ContactsImportPath { .. }
        | Op::ContactsExportPath { .. }
        | Op::ContactsSettingsGet
        | Op::ContactsSettingsSet { .. }) => super::contacts::run(op, t).await,
        op @ (Op::UsersList { .. }
        | Op::UserGet { .. }
        | Op::UserCreate { .. }
        | Op::UserUpdate { .. }
        | Op::UserDelete { .. }
        | Op::UserSetRoles { .. }
        | Op::UserResetPassword { .. }
        | Op::RolesList
        | Op::RoleGet { .. }
        | Op::RoleCreate { .. }
        | Op::RoleUpdate { .. }
        | Op::RoleDelete { .. }
        | Op::ModuleCatalog
        | Op::PasswordChange { .. }
        | Op::PlatformTenantUsersList { .. }
        | Op::PlatformTenantUserCreate { .. }
        | Op::PlatformTenantUserSetRoles { .. }
        | Op::PlatformTenantUserResetPassword { .. }) => super::users::run(op, t).await,
        op @ (Op::ApplicationsList { .. }
        | Op::ApplicationGet { .. }
        | Op::ApplicationCreate { .. }
        | Op::ApplicationUpdate { .. }
        | Op::ApplicationDelete { .. }
        | Op::ApplicationTokenCreate { .. }
        | Op::ApplicationTokenRevoke { .. }) => super::applications::run(op, t).await,
        op @ (Op::MyTokensList { .. }
        | Op::MyTokenGet { .. }
        | Op::MyTokenCreate { .. }
        | Op::MyTokenRevoke { .. }
        | Op::PersonalTokensList { .. }
        | Op::PersonalTokenGet { .. }
        | Op::PersonalTokenRevoke { .. }) => super::personal_tokens::run(op, t).await,
        op @ (Op::WebhooksList { .. }
        | Op::WebhookGet { .. }
        | Op::WebhookCreate { .. }
        | Op::WebhookUpdate { .. }
        | Op::WebhookDelete { .. }
        | Op::WebhookRotateSecret { .. }
        | Op::WebhookPing { .. }
        | Op::WebhookDeliveries { .. }
        | Op::WebhookDelivery { .. }
        | Op::WebhookDeliveryRetry { .. }) => super::webhooks::run(op, t).await,
        op @ (Op::VaultSecretsList { .. }
        | Op::VaultSecretGet { .. }
        | Op::VaultSecretCreate { .. }
        | Op::VaultSecretUpdate { .. }
        | Op::VaultSecretSetValue { .. }
        | Op::VaultSecretDelete { .. }) => super::vault::run(op, t).await,
        op @ (Op::ActuatorsList { .. }
        | Op::ActuatorGet { .. }
        | Op::ActuatorCreate { .. }
        | Op::ActuatorUpdate { .. }
        | Op::ActuatorDelete { .. }
        | Op::ActuatorRunsList { .. }
        | Op::ActuatorRunGet { .. }) => super::actuators::run(op, t).await,
        op @ (Op::DynamicRoutesList { .. }
        | Op::DynamicRouteGet { .. }
        | Op::DynamicRouteCreate { .. }
        | Op::DynamicRouteUpdate { .. }
        | Op::DynamicRouteDelete { .. }
        | Op::DynamicRouteRunsList { .. }
        | Op::DynamicRouteRunGet { .. }) => super::dynamic_routes::run(op, t).await,
        op @ (Op::PlatformScriptApprovals { .. }
        | Op::PlatformScriptApproval { .. }
        | Op::PlatformScriptApprove { .. }
        | Op::PlatformScriptRefuse { .. }
        | Op::PlatformScriptRevoke { .. }) => super::script_approvals::run(op).await,
        op @ (Op::ScriptsList { .. }
        | Op::ScriptGet { .. }
        | Op::ScriptCreate { .. }
        | Op::ScriptUpdate { .. }
        | Op::ScriptDelete { .. }
        | Op::ScriptCheck { .. }
        | Op::ScriptSandbox) => super::scripts::run(op, t).await,
        op @ (Op::RecordingsList
        | Op::RecordingGet { .. }
        | Op::RecordingDelete { .. }
        | Op::RecordOptionsGet { .. }
        | Op::RecordOptionsSet { .. }
        | Op::RecordedSave { .. }) => super::recordings::run(op, t).await,
    }
}
