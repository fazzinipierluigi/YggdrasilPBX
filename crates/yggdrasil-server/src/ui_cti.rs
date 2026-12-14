//! Backend delle server function della Web CTI
//! (`yggdrasil_ui::server::cti`, Fase 4, pezzo 11, spec §7, §11-§14, §17-§19).
//!
//! Ognuna delle 16 funzioni passa dalla guardia `WebCti: Scrittura`
//! ([`crate::ui_auth::require_web_cti`]: 401 senza sessione, 403 senza
//! permesso) e poi legge **in quella richiesta** l'interno dell'utente
//! ([`cti::own_extension`]): nessun argomento porta il numero dell'interno e
//! ogni chiamata ai servizi usa l'ambito `Only(<interno>)` con
//! `extension: None`, anche per chi ha `CallControl` o `Presence` sul tenant.
//! Id malformati (`cti::valid_id`) e valori sconosciuti dei filtri non
//! arrivano mai ai servizi.
//!
//! `ui_webrtc_config` (pezzo 12b, spec 12 §17.2) passa dalla stessa guardia
//! e risponde con i dati del telefono nel browser o con il motivo per cui
//! non c'è: mai la password del dispositivo né il realm.
//!
//! Al browser vanno solo i testi chiusi del §19 (`yggdrasil_ui::cti`): ogni
//! altro errore diventa `SERVICE_UNAVAILABLE` e il dettaglio (variante e
//! codice, mai numeri, nomi o id) va nel log. `NotFound` e `not_a_party`
//! hanno lo stesso testo e lo stesso stato (404): la risposta non dice se la
//! chiamata o il messaggio di un altro esistono. Le date verso il browser
//! sono in RFC 3339.

use crate::auth::TenantPrincipal;
use crate::calls::TransferMode;
use crate::services::ServiceError;
use crate::services::call_control::{self, CallScope};
use crate::services::cti::{
    self, ContactSource, CtiCall, CtiCallState, CtiDirection, CtiHistoryRow, CtiMessage,
    CtiOverview, CtiParty, CtiVoicemail, HistoryQuery, MAX_SEARCH, OwnExtension, Period,
};
use crate::services::presence::{self, PRESENCE_UNAVAILABLE, PresenceScope};
use crate::tenant::{AppState, TenantContext};
use crate::ui_auth::require_web_cti;
use crate::ui_cdr::{DIRECTIONS, OUTCOMES, choice};
use crate::ui_manage::with_status;
use crate::webrtc;
use crate::{ClientAddr, ClientScheme};
use axum::http::StatusCode;
use mongodb::bson::DateTime;
use yggdrasil_acl::{Level, Module, effective_level};
use yggdrasil_telephony::contacts::{Contact, NumberType};
use yggdrasil_telephony::extension::is_numeric_number;
use yggdrasil_telephony::presence::{PresenceSource, PresenceStatus};
use yggdrasil_ui::cti as text;
use yggdrasil_ui::server::{
    CtiBackend, CtiCallView, CtiConsultationView, CtiContactRow, CtiContactsView, CtiDevicesView,
    CtiExtensionView, CtiHistoryRowView, CtiHistoryView, CtiMessageView, CtiNumberView,
    CtiOverviewView, CtiPartyView, CtiPresenceView, CtiStateView, CtiVoicemailView, ManageError,
    ManageFuture, SERVICE_UNAVAILABLE, WebPhoneConfigView, WebPhoneSetup, WebPhoneUnavailable,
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

inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.cti.webrtc_config", route: "POST /api/ui_webrtc_config" }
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
    ui_webrtc_config,
};

// ------------------------------------------------------------ errori ----

/// Un testo chiuso del §19 con il suo stato HTTP (solo nelle chiamate `/api/…`).
fn closed(status: StatusCode, message: &str) -> ManageError {
    with_status(status, ManageError::general(message))
}

/// «La chiamata è già terminata.»: chiamata assente, di altri, `not_a_party`
/// o id malformato, sempre con lo stesso stato.
fn call_gone() -> ManageError {
    closed(StatusCode::NOT_FOUND, text::ERR_CALL_GONE)
}

fn message_gone() -> ManageError {
    closed(StatusCode::NOT_FOUND, text::ERR_MESSAGE_GONE)
}

fn invalid_filter() -> ManageError {
    closed(StatusCode::UNPROCESSABLE_ENTITY, text::ERR_INVALID_FILTER)
}

fn no_extension() -> ManageError {
    closed(StatusCode::CONFLICT, text::ERR_NO_EXTENSION)
}

fn pbx_down() -> ManageError {
    closed(StatusCode::SERVICE_UNAVAILABLE, text::ERR_PBX_DOWN)
}

/// Un errore che il §19 non elenca: il messaggio generico, e nel log solo la
/// variante, il codice o il campo (mai un messaggio, che può portare numeri).
fn unexpected(error: &ServiceError, what: &str) -> ManageError {
    let kind = match error {
        ServiceError::CallRefused { code, .. } => format!("rifiuto {code}"),
        ServiceError::Invalid { field, .. } | ServiceError::Malformed { field, .. } => {
            format!("valore non valido in {field}")
        }
        other => format!("stato {}", other.status().as_u16()),
    };
    tracing::error!("web cti: {what}: {kind}");
    with_status(error.status(), ManageError::general(SERVICE_UNAVAILABLE))
}

/// Errore di un comando sulle chiamate o di un click-to-call. `invalid_to` è
/// il testo di una destinazione non valida (numero o trasferimento).
fn call_error(error: ServiceError, invalid_to: &'static str, what: &str) -> ManageError {
    match &error {
        ServiceError::NotFound => call_gone(),
        ServiceError::Invalid { field: "to", .. } => {
            closed(StatusCode::UNPROCESSABLE_ENTITY, invalid_to)
        }
        ServiceError::Invalid {
            field: "extension", ..
        } => closed(
            StatusCode::UNPROCESSABLE_ENTITY,
            text::ERR_EXTENSION_CANNOT_DIAL,
        ),
        ServiceError::Unavailable { .. } => pbx_down(),
        ServiceError::CallRefused { code, .. } => match *code {
            "not_a_party" => call_gone(),
            "click_to_call_pending" => closed(StatusCode::CONFLICT, text::ERR_DIAL_PENDING),
            "too_many_pending" => closed(StatusCode::CONFLICT, text::ERR_TOO_MANY_PENDING),
            "call_not_controllable" => closed(StatusCode::CONFLICT, text::ERR_NOT_CONTROLLABLE),
            "call_control_unavailable" => pbx_down(),
            _ => unexpected(&error, what),
        },
        _ => unexpected(&error, what),
    }
}

/// Errore del non disturbare o dello stato manuale.
fn presence_error(error: ServiceError, what: &str) -> ManageError {
    match &error {
        ServiceError::CallRefused { code, .. } if *code == PRESENCE_UNAVAILABLE => pbx_down(),
        ServiceError::NotFound => no_extension(),
        _ => unexpected(&error, what),
    }
}

/// Errore di un messaggio della segreteria.
fn voicemail_error(error: ServiceError, what: &str) -> ManageError {
    match &error {
        ServiceError::NotFound => message_gone(),
        ServiceError::Modified => closed(StatusCode::CONFLICT, text::ERR_MESSAGE_MODIFIED),
        _ => unexpected(&error, what),
    }
}

/// Errore di una lettura con filtri: un cursore illeggibile o una ricerca non
/// ammessa è «Filtro non valido.».
fn filtered_error(error: ServiceError, what: &str) -> ManageError {
    match &error {
        ServiceError::Invalid { .. } | ServiceError::Malformed { .. } => invalid_filter(),
        _ => unexpected(&error, what),
    }
}

// ----------------------------------------------------------- sessione ----

/// La guardia (`WebCti: Scrittura`) e basta: per le funzioni che non usano
/// l'interno.
async fn guard(tenant: &str) -> Result<(AppState, TenantContext, TenantPrincipal), ManageError> {
    let crate::ui_manage::TenantGuard {
        state,
        ctx,
        principal,
    } = require_web_cti(tenant).await?;
    Ok((state, ctx, principal))
}

/// La guardia e l'interno dell'utente, letto in questa richiesta; senza
/// interno, «Nessun interno collegato al tuo utente.».
async fn with_extension(
    tenant: &str,
) -> Result<(AppState, TenantContext, TenantPrincipal, OwnExtension), ManageError> {
    let (state, ctx, principal) = guard(tenant).await?;
    let own = cti::own_extension(&ctx, &principal.user_id)
        .await
        .map_err(|error| unexpected(&error, "interno"))?
        .ok_or_else(no_extension)?;
    Ok((state, ctx, principal, own))
}

/// L'ambito dei comandi: sempre e solo il proprio interno.
fn scope_of(own: &OwnExtension) -> CallScope {
    CallScope::Only(own.number.clone())
}

/// L'id di una chiamata, se ben formato.
fn call_id(id: &str) -> Result<&str, ManageError> {
    if cti::valid_id(id) {
        Ok(id)
    } else {
        Err(call_gone())
    }
}

// ------------------------------------------------------------- viste ----

fn rfc3339(at: DateTime) -> String {
    at.try_to_rfc3339_string().unwrap_or_default()
}

fn party_view(party: CtiParty) -> CtiPartyView {
    CtiPartyView {
        kind: party.kind,
        number: party.number,
        name: party.name,
    }
}

fn direction_str(direction: CtiDirection) -> &'static str {
    match direction {
        CtiDirection::In => "in",
        CtiDirection::Out => "out",
    }
}

fn state_str(state: CtiCallState) -> &'static str {
    match state {
        CtiCallState::Ringing => "ringing",
        CtiCallState::Talking => "talking",
        CtiCallState::Held => "held",
        CtiCallState::Consulting => "consulting",
        CtiCallState::Transferring => "transferring",
    }
}

fn call_view(call: CtiCall) -> CtiCallView {
    CtiCallView {
        id: call.id,
        direction: direction_str(call.direction).to_string(),
        other: party_view(call.other),
        state: state_str(call.state).to_string(),
        held_by_me: call.held_by_me,
        consultation: call.consultation.map(|consultation| CtiConsultationView {
            to: consultation.to,
            answered: consultation.answered,
        }),
        started_at: rfc3339(call.started_at),
        answered_at: call.answered_at.map(rfc3339),
        controllable: call.controllable,
    }
}

fn presence_view(view: presence::PresenceView) -> CtiPresenceView {
    CtiPresenceView {
        dnd: view.dnd,
        dnd_changed_at: view.dnd_changed_at.map(rfc3339),
        dnd_source: view.dnd_source.map(|source| source.as_str().to_string()),
        status: view.status.as_str().to_string(),
        status_changed_at: view.status_changed_at.map(rfc3339),
    }
}

fn overview_view(overview: CtiOverview) -> CtiOverviewView {
    use crate::events::model::ExtensionStatus;
    CtiOverviewView {
        extension: overview.extension.map(|own| CtiExtensionView {
            number: own.number,
            name: own.name,
        }),
        state: overview.state.map(|state| CtiStateView {
            status: match state.status {
                ExtensionStatus::Offline => "offline",
                ExtensionStatus::Idle => "idle",
                ExtensionStatus::Ringing => "ringing",
                ExtensionStatus::Busy => "busy",
            }
            .to_string(),
            registered: state.registered,
            devices: CtiDevicesView {
                phone: state.devices.phone,
                browser: state.devices.browser,
            },
            ringing: state.ringing,
            desk: state.desk,
        }),
        available: overview.available,
        presence: overview.presence.map(presence_view),
        calls: overview.calls.into_iter().map(call_view).collect(),
        voicemail_new: overview.voicemail_new,
        browser_enabled: overview.browser_enabled,
    }
}

fn history_row_view(row: CtiHistoryRow) -> CtiHistoryRowView {
    CtiHistoryRowView {
        id: row.id,
        started_at: rfc3339(row.started_at),
        direction_for_me: direction_str(row.direction_for_me).to_string(),
        other: party_view(row.other),
        outcome: row.outcome.as_storage_str().to_string(),
        talk_s: row.talk_s,
        dialable: row.dialable,
    }
}

fn message_view(message: CtiMessage) -> CtiMessageView {
    CtiMessageView {
        id: message.id,
        new: message.new,
        caller: message.caller.map(party_view),
        received_at: rfc3339(DateTime::from_millis(message.received_ms)),
        duration_s: message.duration_s,
        dialable: message.dialable,
    }
}

fn voicemail_view(voicemail: CtiVoicemail) -> CtiVoicemailView {
    CtiVoicemailView {
        enabled: voicemail.enabled,
        messages: voicemail.messages.into_iter().map(message_view).collect(),
    }
}

fn number_label(kind: NumberType) -> &'static str {
    match kind {
        NumberType::Ufficio => "Ufficio",
        NumberType::Cellulare => "Cellulare",
        NumberType::Casa => "Casa",
        NumberType::Fax => "Fax",
        NumberType::Altro => "Altro",
    }
}

fn contact_row(contact: Contact) -> CtiContactRow {
    let name = format!("{} {}", contact.first_name, contact.last_name);
    let name = name.trim();
    CtiContactRow {
        name: if name.is_empty() {
            contact.company.clone()
        } else {
            name.to_string()
        },
        company: contact.company,
        numbers: contact
            .numbers
            .into_iter()
            .map(|number| CtiNumberView {
                label: number_label(number.r#type).to_string(),
                dialable: cti::dialable(&number.number).ok(),
                number: number.number,
            })
            .collect(),
    }
}

/// Un cursore vuoto è «dall'inizio». Il valore arriva dal client così come
/// il servizio l'ha dato e non si ripulisce dagli spazi, a differenza del
/// cursore dei token personali (`ui_personal_tokens::cursor`), che viene da
/// un campo del modulo.
fn cursor(after: String) -> Option<String> {
    (!after.is_empty()).then_some(after)
}

// -------------------------------------------------- server function ----

fn ui_cti_overview(tenant: String) -> ManageFuture<CtiOverviewView> {
    Box::pin(async move {
        let (state, ctx, principal) = guard(&tenant).await?;
        cti::overview(&state, &ctx, &principal.user_id)
            .await
            .map(overview_view)
            .map_err(|error| unexpected(&error, "panoramica"))
    })
}

fn ui_cti_set_dnd(tenant: String, dnd: bool) -> ManageFuture<CtiPresenceView> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        presence::set_dnd(
            &state,
            &ctx,
            &principal.user_id,
            &PresenceScope::Only(own.number.clone()),
            &own.number,
            dnd,
            PresenceSource::Panel,
        )
        .await
        .map(presence_view)
        .map_err(|error| presence_error(error, "non disturbare"))
    })
}

fn ui_cti_set_status(tenant: String, status: String) -> ManageFuture<CtiPresenceView> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let Some(status) = PresenceStatus::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == status)
        else {
            return Err(closed(
                StatusCode::UNPROCESSABLE_ENTITY,
                text::ERR_INVALID_STATUS,
            ));
        };
        presence::set_status(
            &state,
            &ctx,
            &principal.user_id,
            &PresenceScope::Only(own.number.clone()),
            &own.number,
            status,
            PresenceSource::Panel,
        )
        .await
        .map(presence_view)
        .map_err(|error| presence_error(error, "stato manuale"))
    })
}

fn ui_cti_dial(tenant: String, to: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let number = cti::dialable(&to)
            .map_err(|_| closed(StatusCode::UNPROCESSABLE_ENTITY, text::ERR_INVALID_NUMBER))?;
        call_control::click_to_call(
            &state,
            &ctx,
            &principal.user_id,
            &scope_of(&own),
            None,
            &number,
            true,
        )
        .await
        .map(|_| ())
        .map_err(|error| call_error(error, text::ERR_INVALID_NUMBER, "click-to-call"))
    })
}

fn ui_cti_hangup(tenant: String, call: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let id = call_id(&call)?;
        call_control::hangup(&state, &ctx, &principal.user_id, &scope_of(&own), id)
            .await
            .map_err(|error| call_error(error, text::ERR_INVALID_TRANSFER, "riaggancio"))
    })
}

fn ui_cti_hold(tenant: String, call: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let id = call_id(&call)?;
        call_control::hold(
            &state,
            &ctx,
            &principal.user_id,
            &scope_of(&own),
            None,
            id,
            true,
        )
        .await
        .map(|_| ())
        .map_err(|error| call_error(error, text::ERR_INVALID_TRANSFER, "attesa"))
    })
}

fn ui_cti_resume(tenant: String, call: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let id = call_id(&call)?;
        call_control::resume(
            &state,
            &ctx,
            &principal.user_id,
            &scope_of(&own),
            None,
            id,
            true,
        )
        .await
        .map(|_| ())
        .map_err(|error| call_error(error, text::ERR_INVALID_TRANSFER, "ripresa"))
    })
}

fn ui_cti_transfer(tenant: String, call: String, to: String, mode: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let id = call_id(&call)?;
        let mode = match mode.as_str() {
            "blind" => TransferMode::Blind,
            "attended" => TransferMode::Attended,
            _ => return Err(invalid_filter()),
        };
        let to = cti::dialable(&to)
            .map_err(|_| closed(StatusCode::UNPROCESSABLE_ENTITY, text::ERR_INVALID_TRANSFER))?;
        call_control::transfer(
            &state,
            &ctx,
            &principal.user_id,
            &scope_of(&own),
            None,
            id,
            &to,
            mode,
            true,
        )
        .await
        .map(|_| ())
        .map_err(|error| call_error(error, text::ERR_INVALID_TRANSFER, "trasferimento"))
    })
}

fn ui_cti_transfer_complete(tenant: String, call: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let id = call_id(&call)?;
        call_control::complete(&state, &ctx, &principal.user_id, &scope_of(&own), id, true)
            .await
            .map(|_| ())
            .map_err(|error| call_error(error, text::ERR_INVALID_TRANSFER, "completamento"))
    })
}

fn ui_cti_transfer_cancel(tenant: String, call: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, principal, own) = with_extension(&tenant).await?;
        let id = call_id(&call)?;
        call_control::cancel(&state, &ctx, &principal.user_id, &scope_of(&own), id, true)
            .await
            .map(|_| ())
            .map_err(|error| call_error(error, text::ERR_INVALID_TRANSFER, "annullamento"))
    })
}

fn ui_cti_contacts(
    tenant: String,
    source: String,
    search: String,
    after: String,
) -> ManageFuture<CtiContactsView> {
    Box::pin(async move {
        let (state, ctx, principal) = guard(&tenant).await?;
        let source = ContactSource::parse(&source).ok_or_else(invalid_filter)?;
        if search.chars().count() > MAX_SEARCH {
            return Err(invalid_filter());
        }
        let level = if principal.elevated {
            Level::Scrittura
        } else {
            effective_level(&principal.roles, Module::Contacts)
        };
        cti::contacts(
            &state,
            &ctx,
            &principal.user_id,
            level,
            source,
            search.trim(),
            cursor(after),
        )
        .await
        .map(|found| CtiContactsView {
            available: found.available,
            items: found.items.into_iter().map(contact_row).collect(),
            next_after: found.next_after,
        })
        .map_err(|error| filtered_error(error, "contatti"))
    })
}

fn ui_cti_history(
    tenant: String,
    period: String,
    direction: String,
    outcome: String,
    search: String,
    after: String,
) -> ManageFuture<CtiHistoryView> {
    Box::pin(async move {
        let (state, ctx, _, own) = with_extension(&tenant).await?;
        // Il periodo vuoto vale il predefinito (7 giorni).
        let period = if period.is_empty() {
            Period::Days7
        } else {
            Period::parse(&period).ok_or_else(invalid_filter)?
        };
        let direction = choice(&direction, &DIRECTIONS, |d| d.as_storage_str())
            .map_err(|()| invalid_filter())?;
        let outcome =
            choice(&outcome, &OUTCOMES, |o| o.as_storage_str()).map_err(|()| invalid_filter())?;
        if search.chars().count() > MAX_SEARCH {
            return Err(invalid_filter());
        }
        cti::history(
            &state,
            &ctx,
            &own,
            HistoryQuery {
                period,
                direction,
                outcome,
                search,
                after: cursor(after),
            },
        )
        .await
        .map(|page| CtiHistoryView {
            items: page.items.into_iter().map(history_row_view).collect(),
            next: page.next_after,
        })
        .map_err(|error| filtered_error(error, "storico"))
    })
}

fn ui_cti_voicemail(tenant: String) -> ManageFuture<CtiVoicemailView> {
    Box::pin(async move {
        let (state, ctx, _, own) = with_extension(&tenant).await?;
        cti::voicemail_view(&state, &ctx, &own.number)
            .await
            .map(voicemail_view)
            .map_err(|error| unexpected(&error, "segreteria"))
    })
}

fn ui_cti_voicemail_mark(tenant: String, id: String, read: bool) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, _, own) = with_extension(&tenant).await?;
        cti::voicemail_mark(&state, &ctx, &own.number, &id, read)
            .await
            .map_err(|error| voicemail_error(error, "segna messaggio"))
    })
}

fn ui_cti_voicemail_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, ctx, _, own) = with_extension(&tenant).await?;
        cti::voicemail_delete(&state, &ctx, &own.number, &id)
            .await
            .map_err(|error| voicemail_error(error, "cancella messaggio"))
    })
}

/// Indirizzo e schema del client della richiesta, dalle parti nel contesto
/// di Leptos (li mette `client_addr_layer`, anche nell'SSR della pagina).
fn client_of_request() -> (Option<ClientAddr>, Option<ClientScheme>) {
    leptos::prelude::use_context::<axum::http::request::Parts>().map_or((None, None), |parts| {
        (
            parts.extensions.get::<ClientAddr>().copied(),
            parts.extensions.get::<ClientScheme>().copied(),
        )
    })
}

/// Il motivo per cui il telefono nel browser dell'interno non c'è, con i
/// controlli nell'ordine di [`WebPhoneUnavailable`]; `None`: c'è.
fn web_phone_unavailable(
    own: &OwnExtension,
    addr: Option<ClientAddr>,
    scheme: Option<ClientScheme>,
) -> Option<WebPhoneUnavailable> {
    if own.hot_desk {
        Some(WebPhoneUnavailable::Desk)
    } else if !is_numeric_number(&own.number) {
        Some(WebPhoneUnavailable::NotNumeric)
    } else if !own.browser_enabled() {
        Some(WebPhoneUnavailable::NotEnabled)
    } else if !webrtc::secure(addr, scheme) {
        Some(WebPhoneUnavailable::NotSecure)
    } else if !webrtc::network_allowed(&own.allowed_networks, addr) {
        Some(WebPhoneUnavailable::Network)
    } else {
        None
    }
}

fn ui_webrtc_config(tenant: String) -> ManageFuture<WebPhoneConfigView> {
    Box::pin(async move {
        let (_, ctx, principal) = guard(&tenant).await?;
        let unavailable = |reason| WebPhoneConfigView::Unavailable { reason };
        let Some(own) = cti::own_extension(&ctx, &principal.user_id)
            .await
            .map_err(|error| unexpected(&error, "interno"))?
        else {
            return Ok(unavailable(WebPhoneUnavailable::NoExtension));
        };
        let (addr, scheme) = client_of_request();
        if let Some(reason) = web_phone_unavailable(&own, addr, scheme) {
            return Ok(unavailable(reason));
        }
        let slug = ctx.slug.as_str();
        Ok(WebPhoneConfigView::Ok(WebPhoneSetup {
            ws_path: format!("/{slug}/cti/sip"),
            user: yggdrasil_ari::web_endpoint(slug, &own.number),
            extension: own.number,
            display_name: own.name,
            register_expires: yggdrasil_ui::webphone::REGISTER_EXPIRES,
            user_id: principal.user_id,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(code: &'static str, status: StatusCode) -> ServiceError {
        ServiceError::CallRefused {
            status,
            code,
            message: "testo della libreria".to_string(),
        }
    }

    fn message(error: ManageError) -> String {
        error.message
    }

    /// Ogni rifiuto elencato nel §19 ha il suo testo; il resto è generico e
    /// non porta mai il messaggio del servizio.
    #[test]
    fn call_errors_map_to_closed_texts() {
        let map = |error| message(call_error(error, text::ERR_INVALID_TRANSFER, "prova"));
        assert_eq!(map(ServiceError::NotFound), text::ERR_CALL_GONE);
        assert_eq!(
            map(refused("not_a_party", StatusCode::CONFLICT)),
            text::ERR_CALL_GONE
        );
        assert_eq!(
            map(refused("click_to_call_pending", StatusCode::CONFLICT)),
            text::ERR_DIAL_PENDING
        );
        assert_eq!(
            map(refused("too_many_pending", StatusCode::CONFLICT)),
            text::ERR_TOO_MANY_PENDING
        );
        assert_eq!(
            map(refused("call_not_controllable", StatusCode::CONFLICT)),
            text::ERR_NOT_CONTROLLABLE
        );
        assert_eq!(
            map(refused(
                "call_control_unavailable",
                StatusCode::SERVICE_UNAVAILABLE
            )),
            text::ERR_PBX_DOWN
        );
        assert_eq!(
            map(ServiceError::Unavailable {
                message: "ARI: connection refused".to_string()
            }),
            text::ERR_PBX_DOWN
        );
        assert_eq!(
            map(ServiceError::Invalid {
                field: "to",
                message: "numero 0612".to_string()
            }),
            text::ERR_INVALID_TRANSFER
        );
        assert_eq!(
            map(ServiceError::Invalid {
                field: "extension",
                message: "x".to_string()
            }),
            text::ERR_EXTENSION_CANNOT_DIAL
        );
        for other in [
            refused("already_held", StatusCode::CONFLICT),
            refused("extension_not_allowed", StatusCode::FORBIDDEN),
            ServiceError::Internal,
            ServiceError::Forbidden,
        ] {
            assert_eq!(map(other), SERVICE_UNAVAILABLE);
        }
    }

    #[test]
    fn dial_uses_the_number_text_for_invalid_to() {
        let error = call_error(
            ServiceError::Invalid {
                field: "to",
                message: "x".to_string(),
            },
            text::ERR_INVALID_NUMBER,
            "prova",
        );
        assert_eq!(message(error), text::ERR_INVALID_NUMBER);
    }

    #[test]
    fn voicemail_and_filter_errors() {
        assert_eq!(
            message(voicemail_error(ServiceError::NotFound, "prova")),
            text::ERR_MESSAGE_GONE
        );
        assert_eq!(
            message(voicemail_error(ServiceError::Modified, "prova")),
            text::ERR_MESSAGE_MODIFIED
        );
        assert_eq!(
            message(voicemail_error(ServiceError::Internal, "prova")),
            SERVICE_UNAVAILABLE
        );
        let cursor = ServiceError::Invalid {
            field: "cursor",
            message: "Il cursore non è valido.".to_string(),
        };
        assert_eq!(
            message(filtered_error(cursor, "prova")),
            text::ERR_INVALID_FILTER
        );
        assert_eq!(
            message(filtered_error(ServiceError::Internal, "prova")),
            SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn presence_errors() {
        assert_eq!(
            message(presence_error(
                refused(PRESENCE_UNAVAILABLE, StatusCode::SERVICE_UNAVAILABLE),
                "prova"
            )),
            text::ERR_PBX_DOWN
        );
        assert_eq!(
            message(presence_error(ServiceError::NotFound, "prova")),
            text::ERR_NO_EXTENSION
        );
        assert_eq!(
            message(presence_error(ServiceError::Internal, "prova")),
            SERVICE_UNAVAILABLE
        );
    }
}
