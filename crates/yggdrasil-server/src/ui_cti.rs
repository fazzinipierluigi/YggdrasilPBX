//! Backend provvisorio delle server function della Web CTI
//! (`yggdrasil_ui::server::cti`, Fase 4, pezzo 11, spec §17).
//!
//! Il Task 1 fissa il contratto: ognuna delle 15 funzioni passa dalla guardia
//! `WebCti: Scrittura` ([`crate::ui_auth::require_web_cti`], quindi 401 senza
//! sessione e 403 senza permesso, come dichiara `UI_SERVER_FNS`) e poi
//! risponde «servizio non disponibile». Le regole (interno dalla sessione in
//! ogni richiesta, ambito `Only`, testi del §19) le scrive il Task 3 al posto
//! di questi corpi, senza cambiare le firme.

use crate::ui_auth::require_web_cti;
use yggdrasil_acl::{Level, Module};
use yggdrasil_ui::server::{
    CtiBackend, CtiContactsView, CtiHistoryView, CtiOverviewView, CtiPresenceView,
    CtiVoicemailView, ManageError, ManageFuture, SERVICE_UNAVAILABLE,
};

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.overview", route: "POST /api/ui_cti_overview" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.set_dnd", route: "POST /api/ui_cti_set_dnd" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.set_status", route: "POST /api/ui_cti_set_status" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.dial", route: "POST /api/ui_cti_dial" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.hangup", route: "POST /api/ui_cti_hangup" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.hold", route: "POST /api/ui_cti_hold" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.resume", route: "POST /api/ui_cti_resume" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.transfer", route: "POST /api/ui_cti_transfer" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.transfer_complete", route: "POST /api/ui_cti_transfer_complete" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.transfer_cancel", route: "POST /api/ui_cti_transfer_cancel" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.contacts", route: "POST /api/ui_cti_contacts" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.history", route: "POST /api/ui_cti_history" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.voicemail", route: "POST /api/ui_cti_voicemail" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.voicemail_mark", route: "POST /api/ui_cti_voicemail_mark" }
}

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.voicemail_delete", route: "POST /api/ui_cti_voicemail_delete" }
}

pub const BACKEND: CtiBackend = CtiBackend {
    ui_cti_overview,
    ui_cti_set_dnd,
    ui_cti_set_status,
    ui_cti_dial,
    ui_cti_hangup,
    ui_cti_hold,
    ui_cti_resume,
    ui_cti_transfer,
    ui_cti_transfer_complete,
    ui_cti_transfer_cancel,
    ui_cti_contacts,
    ui_cti_history,
    ui_cti_voicemail,
    ui_cti_voicemail_mark,
    ui_cti_voicemail_delete,
};

/// La guardia della Web CTI, poi il rifiuto provvisorio.
async fn guarded<T>(tenant: &str) -> Result<T, ManageError> {
    require_web_cti(tenant).await.map_err(ManageError::from)?;
    Err(ManageError::general(SERVICE_UNAVAILABLE))
}

fn ui_cti_overview(tenant: String) -> ManageFuture<CtiOverviewView> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_set_dnd(tenant: String, _dnd: bool) -> ManageFuture<CtiPresenceView> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_set_status(tenant: String, _status: String) -> ManageFuture<CtiPresenceView> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_dial(tenant: String, _to: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_hangup(tenant: String, _call_id: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_hold(tenant: String, _call_id: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_resume(tenant: String, _call_id: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_transfer(
    tenant: String,
    _call_id: String,
    _to: String,
    _mode: String,
) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_transfer_complete(tenant: String, _call_id: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_transfer_cancel(tenant: String, _call_id: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_contacts(
    tenant: String,
    _source: String,
    _search: String,
    _after: String,
) -> ManageFuture<CtiContactsView> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_history(
    tenant: String,
    _period: String,
    _direction: String,
    _outcome: String,
    _search: String,
    _after: String,
) -> ManageFuture<CtiHistoryView> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_voicemail(tenant: String) -> ManageFuture<CtiVoicemailView> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_voicemail_mark(tenant: String, _id: String, _read: bool) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}

fn ui_cti_voicemail_delete(tenant: String, _id: String) -> ManageFuture<()> {
    Box::pin(async move { guarded(&tenant).await })
}
