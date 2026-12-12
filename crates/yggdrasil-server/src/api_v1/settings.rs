//! Impostazioni del tenant (generali, SMTP, modello dell'email) nella v1
//! (Fase 4, pezzo 7a, spec §14). Le rotte stanno in [`ROUTES`], montate da
//! [`super::all_routes`]; ogni rotta ha la guardia [`super::v1_permission`],
//! la sua `PermissionDeclaration` (con `declare!`, definita in
//! `api_v1/mod.rs` prima dei moduli) e il suo `#[utoipa::path]` in [`Doc`],
//! unito da [`super::openapi`].
//!
//! `/api/v1/settings/recordings` è riservato a 7b.
//!
//! Gli handler sono sottili: regole e scritture sono dei servizi del
//! pannello (`services::cdr`, `services::settings`); qui si leggono i corpi
//! (con `deny_unknown_fields`), si scrive l'audit della v1 dopo il servizio
//! (`services::config_audit`) e si danno le risorse con tipi della v1. La
//! password SMTP entra solo da [`SmtpBody`] (`writeOnly`, oscurata nel
//! `Debug`) e non esce mai: [`SmtpInfo`] ha solo `password_set`.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Tenant};
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::cdr::{self, SettingsPatch};
use crate::services::config_audit::{self, ConfigAction};
use crate::services::settings::{self as service, SmtpInput, SmtpTestOutcome, SmtpView};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use serde::{Deserialize, Serialize};
use utoipa::{OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::settings::{
    DefaultPathView, EmailTemplate, SmtpSecurity, SystemLanguage, TenantSettings,
};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/settings",
        handler: || get(get_settings).route_layer(v1_permission(Module::Cdr, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/settings",
        handler: || patch(patch_settings).route_layer(v1_permission(Module::Cdr, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/settings/smtp",
        handler: || get(get_smtp).route_layer(v1_permission(Module::Cdr, Level::Lettura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/settings/smtp",
        handler: || put(put_smtp).route_layer(v1_permission(Module::Cdr, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/settings/smtp",
        handler: || delete(delete_smtp).route_layer(v1_permission(Module::Cdr, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/settings/smtp/test",
        handler: || post(test_smtp).route_layer(v1_permission(Module::Cdr, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/settings/email-template",
        handler: || get(get_email_template).route_layer(v1_permission(Module::Cdr, Level::Lettura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/settings/email-template",
        handler: || {
            put(put_email_template).route_layer(v1_permission(Module::Cdr, Level::Scrittura))
        },
    },
];

declare!(Cdr, Lettura, "api_v1.settings.read", "GET /api/v1/settings");
declare!(
    Cdr,
    Scrittura,
    "api_v1.settings.update",
    "PATCH /api/v1/settings"
);
declare!(
    Cdr,
    Lettura,
    "api_v1.settings.smtp.read",
    "GET /api/v1/settings/smtp"
);
declare!(
    Cdr,
    Scrittura,
    "api_v1.settings.smtp.update",
    "PUT /api/v1/settings/smtp"
);
declare!(
    Cdr,
    Scrittura,
    "api_v1.settings.smtp.delete",
    "DELETE /api/v1/settings/smtp"
);
declare!(
    Cdr,
    Scrittura,
    "api_v1.settings.smtp.test",
    "POST /api/v1/settings/smtp/test"
);
declare!(
    Cdr,
    Lettura,
    "api_v1.settings.email_template.read",
    "GET /api/v1/settings/email-template"
);
declare!(
    Cdr,
    Scrittura,
    "api_v1.settings.email_template.update",
    "PUT /api/v1/settings/email-template"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        get_settings,
        patch_settings,
        get_smtp,
        put_smtp,
        delete_smtp,
        test_smtp,
        get_email_template,
        put_email_template
    ),
    components(schemas(
        Settings,
        SettingsPatchBody,
        SmtpInfo,
        SmtpBody,
        SmtpTestResult,
        EmailTemplateInfo,
        EmailTemplateBody
    ))
)]
pub struct Doc;

// --- Risorse ---

/// Impostazioni generali del tenant. I campi delle registrazioni non ci
/// sono: stanno in `/api/v1/settings/recordings` (pezzo 7b).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Settings {
    /// Fuso orario IANA (per esempio `Europe/Rome`).
    pub timezone: String,
    /// Lingua dei messaggi di sistema.
    pub language: SystemLanguage,
    /// Paese predefinito dei numeri (ISO 3166-1 alpha-2).
    pub default_country: String,
    /// Mesi di conservazione del registro chiamate.
    pub cdr_retention_months: u8,
    /// Nomi esterni censurati per chi non vede i dati personali.
    pub mask_external_names: bool,
    /// Vista del percorso predefinita del registro chiamate.
    pub cdr_default_path_view: DefaultPathView,
}

impl From<TenantSettings> for Settings {
    fn from(settings: TenantSettings) -> Self {
        Self {
            timezone: settings.timezone,
            language: settings.language,
            default_country: settings.default_country,
            cdr_retention_months: settings.cdr_retention_months,
            mask_external_names: settings.mask_external_names,
            cdr_default_path_view: settings.cdr_default_path_view,
        }
    }
}

/// Server SMTP del tenant: mai la password, solo se c'è.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SmtpInfo {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub user: String,
    /// `true` se una password è salvata.
    pub password_set: bool,
    /// Mittente degli avvisi.
    pub from: String,
}

impl From<SmtpView> for SmtpInfo {
    fn from(view: SmtpView) -> Self {
        Self {
            host: view.host,
            port: view.port,
            security: view.security,
            user: view.user,
            password_set: view.password_set,
            from: view.from,
        }
    }
}

/// Errore della prova di invio nella v1, uguale per ogni guasto (nessun
/// server, timeout, connessione rifiutata, codice SMTP): con un `PUT` di host
/// e porta liberi, un errore che distingue i casi farebbe della prova una
/// sonda di porte e banner della rete interna. Il dettaglio va solo nel log.
pub const SMTP_TEST_FAILED: &str =
    "invio di prova non riuscito: controlla la configurazione del server SMTP";

/// Esito della prova di invio: `error`, se l'invio non riesce, è sempre
/// [`SMTP_TEST_FAILED`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SmtpTestResult {
    pub sent: bool,
    pub error: Option<String>,
}

impl From<SmtpTestOutcome> for SmtpTestResult {
    fn from(outcome: SmtpTestOutcome) -> Self {
        Self {
            sent: outcome.sent,
            error: outcome.error,
        }
    }
}

/// Modello dell'email degli avvisi della casella vocale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct EmailTemplateInfo {
    /// Oggetto, con i segnaposti (`{mailbox}`, `{caller}`, …).
    pub subject: String,
    /// Corpo, con gli stessi segnaposti.
    pub body: String,
}

impl From<EmailTemplate> for EmailTemplateInfo {
    fn from(template: EmailTemplate) -> Self {
        Self {
            subject: template.subject,
            body: template.body,
        }
    }
}

// --- Corpi ---

/// Corpo del `PATCH`: almeno un campo; assente resta com'è.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatchBody {
    /// Fuso orario IANA, anche minuscolo (si salva canonico).
    pub timezone: Option<String>,
    pub language: Option<SystemLanguage>,
    /// ISO 3166-1 alpha-2, anche minuscolo.
    pub default_country: Option<String>,
    /// Da 1 a 24 mesi.
    pub cdr_retention_months: Option<u8>,
    pub mask_external_names: Option<bool>,
    pub cdr_default_path_view: Option<DefaultPathView>,
}

impl From<SettingsPatchBody> for SettingsPatch {
    fn from(body: SettingsPatchBody) -> Self {
        Self {
            timezone: body.timezone,
            language: body.language,
            default_country: body.default_country,
            cdr_retention_months: body.cdr_retention_months,
            mask_external_names: body.mask_external_names,
            cdr_default_path_view: body.cdr_default_path_view,
        }
    }
}

/// Server SMTP da salvare. `password` assente: resta quella salvata, ma solo
/// se host, porta, utente e sicurezza non cambiano (altrimenti 422 su
/// `password`); vuota: nessuna password.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SmtpBody {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: SmtpSecurity,
    #[serde(default)]
    pub user: String,
    /// Solo in scrittura: non compare mai in una risposta.
    #[serde(default)]
    #[schema(write_only)]
    pub password: Option<String>,
    /// Mittente degli avvisi (e destinatario della prova).
    pub from: String,
}

impl std::fmt::Debug for SmtpBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpBody")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

impl From<SmtpBody> for SmtpInput {
    fn from(body: SmtpBody) -> Self {
        Self {
            host: body.host,
            port: body.port,
            security: body.security,
            user: body.user,
            password: body.password,
            from: body.from,
        }
    }
}

/// Modello dell'email da salvare; l'oggetto non può essere vuoto.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EmailTemplateBody {
    pub subject: String,
    pub body: String,
}

/// Soggetto dell'audit senza un oggetto da nominare.
const NO_SUBJECT: &str = "-";

/// 404 del server SMTP mancante.
fn smtp_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "Il server SMTP del tenant non è configurato.",
    )
}

// --- Handler ---

/// Impostazioni generali del tenant.
#[utoipa::path(
    get, path = "/api/v1/settings", tag = "settings",
    responses(
        (status = 200, body = Settings),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn get_settings(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Json<Settings>, ApiError> {
    Ok(Json(cdr::settings_get(&state, &session.ctx).await?.into()))
}

/// Cambia i campi presenti: tutti validati prima di scrivere, una
/// rigenerazione solo se cambiano fuso o lingua.
#[utoipa::path(
    patch, path = "/api/v1/settings", tag = "settings",
    request_body = SettingsPatchBody,
    responses(
        (status = 200, body = Settings),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn patch_settings(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<SettingsPatchBody>,
) -> Result<Json<Settings>, ApiError> {
    let changes = SettingsPatch::from(body);
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let fields = changes.changed_fields().join(", ");
    let settings = cdr::settings_patch(&state, &session.ctx, changes).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SettingsUpdate,
        &fields,
    )
    .await;
    Ok(Json(settings.into()))
}

/// Server SMTP del tenant, senza password; 404 se non ne ha uno.
#[utoipa::path(
    get, path = "/api/v1/settings/smtp", tag = "settings",
    responses(
        (status = 200, body = SmtpInfo),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn get_smtp(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Json<SmtpInfo>, ApiError> {
    service::smtp_get(&state, &session.ctx)
        .await?
        .map(|view| Json(view.into()))
        .ok_or_else(smtp_not_found)
}

/// Salva il server SMTP del tenant (vedi [`SmtpBody`] per la password).
#[utoipa::path(
    put, path = "/api/v1/settings/smtp", tag = "settings",
    request_body = SmtpBody,
    responses(
        (status = 200, body = SmtpInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn put_smtp(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<SmtpBody>,
) -> Result<Json<SmtpInfo>, ApiError> {
    let view = service::smtp_set(&state, &session.ctx, body.into()).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SettingsSmtp,
        &view.host,
    )
    .await;
    Ok(Json(view.into()))
}

/// Toglie il server SMTP del tenant: gli avvisi useranno quello della
/// piattaforma, se c'è.
#[utoipa::path(
    delete, path = "/api/v1/settings/smtp", tag = "settings",
    responses(
        (status = 204, description = "Server SMTP tolto"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn delete_smtp(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<StatusCode, ApiError> {
    let host = service::smtp_get(&state, &session.ctx)
        .await?
        .map(|view| view.host)
        .ok_or_else(smtp_not_found)?;
    service::smtp_clear(&state, &session.ctx)
        .await
        .map_err(|error| match error {
            ServiceError::NotFound => smtp_not_found(),
            error => error.into(),
        })?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SettingsSmtpDelete,
        &host,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Spedisce l'email di prova al mittente con il server che userebbero gli
/// avvisi (del tenant, altrimenti della piattaforma). Sempre 200: l'esito è
/// nel corpo.
#[utoipa::path(
    post, path = "/api/v1/settings/smtp/test", tag = "settings",
    responses(
        (status = 200, body = SmtpTestResult),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn test_smtp(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Json<SmtpTestResult>, ApiError> {
    let host = service::smtp_get(&state, &session.ctx)
        .await?
        .map(|view| view.host);
    // Il servizio scrive già il dettaglio nel log (livello `info`, senza
    // password); qui il chiamante riceve solo il messaggio generico.
    let mut outcome = service::smtp_test(&state, &session.ctx).await?;
    if !outcome.sent {
        outcome.error = Some(SMTP_TEST_FAILED.to_string());
    }
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SettingsSmtpTest,
        host.as_deref().unwrap_or(NO_SUBJECT),
    )
    .await;
    Ok(Json(outcome.into()))
}

/// Modello dell'email degli avvisi; il predefinito se mai salvato.
#[utoipa::path(
    get, path = "/api/v1/settings/email-template", tag = "settings",
    responses(
        (status = 200, body = EmailTemplateInfo),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn get_email_template(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Json<EmailTemplateInfo>, ApiError> {
    Ok(Json(
        service::email_template_get(&state, &session.ctx)
            .await?
            .into(),
    ))
}

/// Salva il modello dell'email: 200 con il modello salvato.
#[utoipa::path(
    put, path = "/api/v1/settings/email-template", tag = "settings",
    request_body = EmailTemplateBody,
    responses(
        (status = 200, body = EmailTemplateInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn put_email_template(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<EmailTemplateBody>,
) -> Result<Json<EmailTemplateInfo>, ApiError> {
    let template = EmailTemplate {
        subject: body.subject,
        body: body.body,
    };
    service::email_template_set(&state, &session.ctx, template).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SettingsEmailTemplate,
        NO_SUBJECT,
    )
    .await;
    Ok(Json(
        service::email_template_get(&state, &session.ctx)
            .await?
            .into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::SmtpBody;

    #[test]
    fn smtp_body_debug_hides_the_password() {
        let body: SmtpBody = serde_json::from_value(serde_json::json!({
            "host": "smtp.acme.test",
            "port": 587,
            "user": "utente-riservato",
            "password": "parola-riservata",
            "from": "avvisi@acme.test",
        }))
        .unwrap();
        let text = format!("{body:?}");
        assert!(!text.contains("parola-riservata"), "{text}");
        assert!(!text.contains("utente-riservato"), "{text}");
        assert!(text.contains("***"), "{text}");
    }
}
