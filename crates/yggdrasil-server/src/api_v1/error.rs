//! Errore unico dell'API v1: `{"error": {"code", "message", "field"?,
//! "users"?}}` (spec Fase 4 §10.1). Il solo punto in cui un [`ServiceError`]
//! diventa una risposta v1 è `From<ServiceError> for ApiError`.

use crate::services::ServiceError;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

/// Errore di una rotta v1: stato HTTP, codice stabile (in inglese), messaggio
/// per l'utente (in italiano) e, dove serve, il campo e gli utenti coinvolti.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    /// Campo del corpo o della query a cui l'errore si riferisce.
    pub field: Option<&'static str>,
    /// Solo per `in_use`: chi usa l'elemento.
    pub users: Option<Vec<String>>,
}

/// Corpo di ogni risposta d'errore della v1.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorDetail {
    /// Codice stabile: `unauthenticated`, `forbidden`, `tenant_mismatch`,
    /// `password_change_required`, `not_found`, `validation`, `conflict`,
    /// `duplicate`, `in_use`, `last_user_manager`, `unsupported_auth_source`,
    /// `method_not_allowed`, `internal`.
    pub code: String,
    /// Messaggio in italiano per chi legge.
    pub message: String,
    /// Campo a cui l'errore si riferisce (solo validazione e duplicati).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Chi usa l'elemento (solo `in_use`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub users: Option<Vec<String>>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            field: None,
            users: None,
        }
    }

    #[must_use]
    pub fn with_field(mut self, field: &'static str) -> Self {
        self.field = Some(field);
        self
    }

    /// 401: nessuna sessione valida.
    pub fn unauthenticated() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "Sessione assente o scaduta.",
        )
    }

    /// 403: sessione valida senza il permesso richiesto.
    pub fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Non hai il permesso per questa operazione.",
        )
    }

    /// 403: `Yggdrasil-Tenant` diverso dal tenant della sessione.
    pub fn tenant_mismatch() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "tenant_mismatch",
            "Il tenant indicato non è quello della sessione.",
        )
    }

    /// 403: sessione limitata, va prima cambiata la password.
    pub fn password_change_required() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "password_change_required",
            "Devi prima cambiare la password.",
        )
    }

    /// 404: percorso sconosciuto sotto `/api/v1`.
    pub fn route_not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "Percorso sconosciuto.")
    }

    /// 405: il percorso esiste ma non con questo metodo.
    pub fn method_not_allowed() -> Self {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Metodo non ammesso per questo percorso.",
        )
    }

    /// 400: valore non ammesso in `field`.
    pub fn validation(field: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "validation", message).with_field(field)
    }

    /// 500: dettagli solo nel log.
    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Errore interno.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code.to_string(),
                message: self.message,
                field: self.field.map(str::to_string),
                users: self.users,
            },
        };
        (self.status, Json(body)).into_response()
    }
}

impl From<ServiceError> for ApiError {
    fn from(error: ServiceError) -> Self {
        let status = error.status();
        match error {
            ServiceError::Invalid { field, message }
            | ServiceError::Malformed { field, message }
            | ServiceError::ReferenceMissing { field, message }
            | ServiceError::TooLarge { field, message } => {
                Self::new(status, "validation", message).with_field(field)
            }
            ServiceError::TooMany { message } => Self::new(status, "validation", message),
            ServiceError::KeyErrors(_) => {
                Self::new(status, "validation", "Alcuni tasti non sono validi.")
            }
            ServiceError::TemplateErrors(_) => {
                Self::new(status, "validation", "Il file personalizzato non è valido.")
            }
            ServiceError::NotFound => Self::new(status, "not_found", "Elemento non trovato."),
            ServiceError::FileMissing { message } => Self::new(status, "not_found", message),
            ServiceError::Duplicate { field } => Self::new(
                status,
                "duplicate",
                "Esiste già un elemento con questo valore.",
            )
            .with_field(field),
            ServiceError::Conflict { message, .. }
            | ServiceError::HostUnavailable { message }
            | ServiceError::Busy { message } => Self::new(status, "conflict", message),
            ServiceError::InUse { by } => {
                let mut api = Self::new(status, "in_use", "L'elemento è in uso.");
                api.users = Some(by);
                api
            }
            ServiceError::HostHeld { .. } => {
                Self::new(status, "conflict", "L'host è già usato da un altro trunk.")
            }
            ServiceError::LockOut { .. } => Self::new(
                status,
                "conflict",
                "Il salvataggio escluderebbe questo indirizzo dal servizio.",
            ),
            ServiceError::Modified => Self::new(
                status,
                "conflict",
                "L'elemento è cambiato nel frattempo: ricaricalo e riprova.",
            ),
            ServiceError::Forbidden => Self::new(
                status,
                "forbidden",
                "Non puoi eseguire questa operazione: supera i tuoi permessi o riguarda un utente più forte.",
            ),
            ServiceError::LastUserManager => Self::new(
                status,
                "last_user_manager",
                "Il tenant resterebbe senza utenti attivi che gestiscono utenti e ruoli.",
            ),
            ServiceError::PasswordChangeRequired => Self::password_change_required(),
            ServiceError::UnsupportedAuthSource => Self::new(
                status,
                "unsupported_auth_source",
                "L'operazione vale solo per gli utenti locali.",
            ),
            ServiceError::Unavailable { .. }
            | ServiceError::RenderBusy
            | ServiceError::NoSpace { .. }
            | ServiceError::Failed { .. }
            | ServiceError::Internal => Self::new(status, "internal", "Errore interno."),
        }
    }
}
