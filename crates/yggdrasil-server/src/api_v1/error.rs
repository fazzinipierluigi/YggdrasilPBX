//! Errore unico dell'API v1: `{"error": {"code", "message", "field"?,
//! "users"?, "rows"?}}` (spec Fase 4 §10.1). Ogni 401 porta
//! `WWW-Authenticate: Bearer`, un 429 `Retry-After`. Il solo punto in cui un [`ServiceError`]
//! diventa una risposta v1 è `From<ServiceError> for ApiError`.

use crate::services::PASSWORD_UNCHANGED;
use crate::services::ServiceError;
use crate::services::call_control::ScopeDenied;
use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

/// Errore di una rotta v1: stato HTTP, codice stabile (in inglese), messaggio
/// per l'utente (in italiano) e, dove serve, il campo e gli utenti coinvolti.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    /// Campo del corpo o della query a cui l'errore si riferisce.
    pub field: Option<&'static str>,
    /// Solo per `in_use` (chi usa l'elemento) e `chain_too_long` (la catena).
    pub users: Option<Vec<String>>,
    /// Solo per `import_rejected` e per i 422 di tasti e file personalizzati:
    /// le righe rifiutate (in una scatola: il tipo resta sotto i 128 byte di
    /// `clippy::result_large_err`).
    pub rows: Option<Box<[serde_json::Value]>>,
    /// Solo per `rate_limited`: secondi da aspettare (`Retry-After`).
    pub retry_after: Option<u64>,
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
    /// `method_not_allowed`, `user_required`, `token_expired`,
    /// `token_revoked`, `application_disabled`, `rate_limited`,
    /// `limit_reached`, `cycle`, `chain_too_long`, `program_invalid`,
    /// `superseded`, `not_pending`, `import_rejected`,
    /// `too_many_connections`,
    /// `unavailable`, `insufficient_storage`, `operation_failed`,
    /// `restart_required`, `sandbox_unavailable`, `internal`; dei comandi sulle chiamate
    /// `extension_not_allowed`, `call_not_controllable`,
    /// `call_not_answered`, `not_a_party`, `already_held`, `not_held`,
    /// `transfer_in_progress`, `no_transfer`, `click_to_call_pending`,
    /// `too_many_pending`, `call_control_unavailable`; della presenza
    /// `presence_unavailable`.
    pub code: String,
    /// Messaggio in italiano per chi legge.
    pub message: String,
    /// Campo a cui l'errore si riferisce (solo validazione e duplicati).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Chi usa l'elemento (`in_use`); per `chain_too_long` gli elementi
    /// della catena, in ordine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub users: Option<Vec<String>>,
    /// Righe rifiutate: `import_rejected` (una per riga importata), tasti non
    /// validi (`{"module", "index", "message"}`) e file personalizzato non
    /// valido (`{"line", "message"}`, `line` può essere `null`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<Object>>)]
    pub rows: Option<Vec<serde_json::Value>>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            field: None,
            users: None,
            rows: None,
            retry_after: None,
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

    /// 403: la rotta è solo per gli utenti, non per le applicazioni.
    pub fn user_required() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "user_required",
            "Questa operazione è riservata agli utenti: un'applicazione non può usarla.",
        )
    }

    /// 401: token scaduto (segreto giusto).
    pub fn token_expired() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "token_expired",
            "Il token è scaduto.",
        )
    }

    /// 401: token revocato (segreto giusto).
    pub fn token_revoked() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "token_revoked",
            "Il token è stato revocato.",
        )
    }

    /// 401: utente del token personale disattivato (segreto giusto).
    pub fn user_disabled() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "user_disabled",
            "L'utente del token è disattivato.",
        )
    }

    /// 401: l'utente del token personale non ha più `PersonalTokens:
    /// Scrittura` (segreto giusto).
    pub fn token_not_allowed() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "token_not_allowed",
            "L'utente non ha più il permesso Token personali.",
        )
    }

    /// 403: la rotta è della sola sessione, un token non la apre.
    pub fn session_required() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "session_required",
            "Questa operazione richiede l'accesso con la password.",
        )
    }

    /// 403: un token personale senza interno legato non può agire sulle
    /// chiamate né sulla presenza.
    pub fn extension_required() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "extension_required",
            "Nessun interno legato all'utente.",
        )
    }

    /// 401: applicazione sospesa (segreto giusto).
    pub fn application_disabled() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "application_disabled",
            "L'applicazione è sospesa.",
        )
    }

    /// 429: troppe richieste con lo stesso token; `Retry-After` con i
    /// secondi da aspettare (almeno 1).
    pub fn rate_limited(secs: u64) -> Self {
        let secs = secs.max(1);
        let mut error = Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            format!("Troppe richieste: riprova fra {secs} secondi."),
        );
        error.retry_after = Some(secs);
        error
    }

    /// 429: troppe connessioni aperte del WebSocket degli eventi con la
    /// stessa credenziale o nello stesso tenant.
    pub fn too_many_connections() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_connections",
            "Troppe connessioni aperte: chiudine una e riprova.",
        )
    }

    /// 503: troppe connessioni del WebSocket degli eventi in attesa del
    /// primo messaggio.
    pub fn unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "Servizio momentaneamente non disponibile: riprova fra poco.",
        )
    }

    /// 409 `in_use`: la risorsa è usata da altre (il pezzo 1 della Fase 5: una
    /// credenziale usata da attuatori e instradamenti), con l'elenco nel
    /// messaggio.
    pub fn in_use(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "in_use", message)
    }

    /// 503 `vault_unavailable`: manca la chiave maestra del portafoglio e
    /// ci sono segreti cifrati (spec del portafoglio §9.2).
    pub fn vault_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "vault_unavailable",
            "Chiave del portafoglio mancante: ripristinala dal backup.",
        )
    }

    /// 422: importazione rifiutata, con le righe sbagliate.
    pub fn import_rejected(rows: Vec<serde_json::Value>) -> Self {
        let mut error = Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "import_rejected",
            "Importazione rifiutata: correggi le righe indicate.",
        );
        error.rows = Some(rows.into_boxed_slice());
        error
    }

    /// 404 `not_found` con il messaggio dell'elemento che manca.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    /// `NotFound` del servizio come 404 con `message`; ogni altro errore
    /// come `From<ServiceError>`.
    pub fn or_not_found(error: ServiceError, message: &str) -> Self {
        match error {
            ServiceError::NotFound => Self::not_found(message),
            error => error.into(),
        }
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

    /// 422 `validation` su `field`: un valore dei dati sbagliato che il
    /// handler controlla da sé (filtri dell'elenco, parametri dell'anteprima,
    /// un corpo `PATCH` vuoto), con lo stesso codice di un `Invalid` del
    /// servizio.
    pub fn invalid_field(field: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "validation", message).with_field(field)
    }

    /// 500 `operation_failed`: un'operazione lunga (backup, ripristino,
    /// installazione del certificato) non riuscita, con un messaggio nostro
    /// che dice cosa è successo e cosa resta da fare (spec 8b §17.1).
    pub fn operation_failed(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "operation_failed",
            message,
        )
    }

    /// 409 `restart_required` su `field`: l'operazione vuole la conferma di
    /// un riavvio (spec 8b §10, §17.1).
    pub fn restart_required(field: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "restart_required", message).with_field(field)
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
                rows: self.rows.map(<[serde_json::Value]>::into_vec),
            },
        };
        let mut response = (self.status, Json(body)).into_response();
        if self.status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(secs) = self.retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(secs));
        }
        response
    }
}

/// Secondi di `Retry-After` di un rendering occupato (come il 503 del
/// provisioning pubblico).
const RENDER_RETRY_AFTER_S: u64 = 5;

/// Le righe di un errore per riga (tasti, file personalizzato): i campi di
/// oggi, un valore JSON ciascuna. Un valore che non si serializza (non
/// succede: sono numeri e testo) diventa `null`.
fn rows_of<T: Serialize>(errors: &[T]) -> Box<[serde_json::Value]> {
    errors
        .iter()
        .map(|error| serde_json::to_value(error).unwrap_or(serde_json::Value::Null))
        .collect()
}

impl From<ServiceError> for ApiError {
    fn from(error: ServiceError) -> Self {
        let status = error.status();
        match error {
            // Un cursore che si decodifica ma non è una chiave dell'elenco è un
            // parametro sbagliato come uno illeggibile: 400 `validation` su
            // `cursor` su ogni rotta v1 a cursore (unico punto di mappatura).
            ServiceError::Invalid {
                field: "cursor",
                message,
            } => Self::validation("cursor", message),
            // Nella v1 un identificatore o un valore di configurazione mal
            // formato è un errore dei dati come gli altri: 422, non il 400
            // della REST di oggi (spec 7a §6.4).
            ServiceError::Malformed { field, message } => Self::invalid_field(field, message),
            ServiceError::Invalid { field, message }
            | ServiceError::ReferenceMissing { field, message }
            | ServiceError::TooLarge { field, message } => {
                Self::new(status, "validation", message).with_field(field)
            }
            ServiceError::PasswordUnchanged => {
                Self::new(status, "validation", PASSWORD_UNCHANGED).with_field("new_password")
            }
            ServiceError::ExternalClassRequired { field } => Self::new(
                status,
                "validation",
                yggdrasil_telephony::TelephonyError::ExternalClassRequired.to_string(),
            )
            .with_field(field),
            ServiceError::TooMany { message } => Self::new(status, "validation", message),
            // Il dettaglio per tasto e per riga sta in `rows` (spec 8a §19),
            // con i campi di oggi; il messaggio resta generico.
            ServiceError::KeyErrors(errors) => {
                let mut api = Self::new(status, "validation", "Alcuni tasti non sono validi.");
                api.rows = Some(rows_of(&errors));
                api
            }
            ServiceError::TemplateErrors(errors) => {
                let mut api =
                    Self::new(status, "validation", "Il file personalizzato non è valido.");
                api.rows = Some(rows_of(&errors));
                api
            }
            // I passi di un attuatore: una riga per ogni errore (heimdall,
            // telephony e segreti), con il percorso del campo.
            ServiceError::StepsInvalid { rows } => {
                let mut api = Self::new(status, "validation", "Alcuni passi non sono validi.")
                    .with_field("steps");
                api.rows = Some(rows_of(&rows));
                api
            }
            // I permessi di uno script e simili: una riga per errore, con il
            // percorso del campo (`network.1.host`).
            ServiceError::FieldRows {
                field,
                message,
                rows,
            } => {
                let mut api = Self::new(status, "validation", message).with_field(field);
                api.rows = Some(rows_of(&rows));
                api
            }
            ServiceError::NotFound => Self::new(status, "not_found", "Elemento non trovato."),
            ServiceError::FileMissing { message } => Self::new(status, "not_found", message),
            ServiceError::Duplicate { field } => Self::new(
                status,
                "duplicate",
                "Esiste già un elemento con questo valore.",
            )
            .with_field(field),
            // Un giro chiuso fra le destinazioni (spec degli attuatori §17).
            ServiceError::Conflict {
                field: "cycle",
                message,
            } => Self::new(status, "cycle", message),
            // Le approvazioni degli `exec` degli script (pezzo 4b): il codice
            // è il nome del conflitto.
            ServiceError::Conflict {
                field: field @ ("program_invalid" | "superseded" | "not_pending"),
                message,
            } => Self::new(status, field, message),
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
            // Il messaggio dice quale indirizzo resterebbe fuori, come il
            // pannello (spec 8b §17.1).
            ServiceError::LockOut { ip } => Self::new(
                status,
                "conflict",
                format!(
                    "Il salvataggio escluderebbe il tuo indirizzo {ip} dal pannello della piattaforma."
                ),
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
            ServiceError::LimitReached { message } | ServiceError::TokenLimit { message, .. } => {
                Self::new(status, "limit_reached", message)
            }
            ServiceError::CallRefused { code, message, .. } => Self::new(status, code, message),
            ServiceError::UnsupportedAuthSource => Self::new(
                status,
                "unsupported_auth_source",
                "L'operazione vale solo per gli utenti locali.",
            ),
            // Asterisk non raggiungibile per AstDB: nulla è cambiato, si può
            // riprovare (spec 7a §6.4).
            ServiceError::Unavailable { message } => Self::new(status, "unavailable", message),
            // Isolamento degli script non confermato (spec degli script §10.6).
            ServiceError::SandboxUnavailable { message } => {
                Self::new(status, "sandbox_unavailable", message)
            }
            ServiceError::VaultUnavailable => Self::vault_unavailable(),
            // La catena di instradamenti dinamici troppo lunga, col percorso
            // in `users` (spec del pezzo 3 §16).
            ServiceError::ChainTooLong { path } => {
                let mut api = Self::new(
                    status,
                    "chain_too_long",
                    crate::services::chain_too_long_message(&path),
                );
                api.users = Some(path);
                api
            }
            ServiceError::SecretInUse { references } => {
                let mut api = Self::in_use(crate::services::secret_in_use_message(&references));
                api.users = Some(crate::services::secret_in_use_users(&references));
                api
            }
            // Lo spazio della libreria è finito: il messaggio del servizio dice
            // quanto serve e quanto resta, senza percorsi (spec 8a §19).
            ServiceError::NoSpace { message } => Self::new(status, "insufficient_storage", message),
            // Troppi rendering insieme: si riprova fra poco (`Retry-After: 5`).
            ServiceError::RenderBusy => {
                let mut api = Self::new(
                    status,
                    "unavailable",
                    "Troppi rendering in corso: riprova fra poco.",
                );
                api.retry_after = Some(RENDER_RETRY_AFTER_S);
                api
            }
            ServiceError::Failed { .. } | ServiceError::Internal => {
                Self::new(status, "internal", "Errore interno.")
            }
        }
    }
}

impl From<ScopeDenied> for ApiError {
    fn from(denied: ScopeDenied) -> Self {
        match denied {
            ScopeDenied::Forbidden => Self::forbidden(),
            ScopeDenied::ExtensionRequired => Self::extension_required(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::provisioning::KeyError;
    use yggdrasil_telephony::provisioning::custom::TemplateError;

    #[test]
    fn malformed_is_422_with_field() {
        let error = ApiError::from(ServiceError::Malformed {
            field: "number",
            message: "numero non valido".to_string(),
        });
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "validation");
        assert_eq!(error.field, Some("number"));
        assert_eq!(error.message, "numero non valido");
    }

    #[test]
    fn unavailable_is_503_unavailable() {
        let error = ApiError::from(ServiceError::Unavailable {
            message: "Asterisk non raggiungibile".to_string(),
        });
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.code, "unavailable");
        assert_eq!(error.message, "Asterisk non raggiungibile");
        assert_eq!(error.field, None);
    }

    #[test]
    fn invalid_field_is_422_validation() {
        let error =
            ApiError::invalid_field("hot_desk", "Il filtro «hot_desk» vale «true» o «false».");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "validation");
        assert_eq!(error.field, Some("hot_desk"));
    }

    #[test]
    fn key_errors_have_rows() {
        let error = ApiError::from(ServiceError::KeyErrors(vec![KeyError {
            module: 1,
            index: 3,
            message: "numero non valido".to_string(),
        }]));
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "validation");
        assert_eq!(error.message, "Alcuni tasti non sono validi.");
        let rows = error.rows.expect("righe");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0],
            serde_json::json!({"module": 1, "index": 3, "message": "numero non valido"})
        );
    }

    #[test]
    fn template_errors_have_rows() {
        let error = ApiError::from(ServiceError::TemplateErrors(vec![
            TemplateError {
                line: Some(4),
                message: "parentesi non chiusa".to_string(),
            },
            TemplateError {
                line: None,
                message: "file troppo lungo".to_string(),
            },
        ]));
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "validation");
        assert_eq!(error.message, "Il file personalizzato non è valido.");
        let rows = error.rows.expect("righe");
        assert_eq!(
            rows[0],
            serde_json::json!({"line": 4, "message": "parentesi non chiusa"})
        );
        assert_eq!(
            rows[1],
            serde_json::json!({"line": null, "message": "file troppo lungo"})
        );
    }

    #[test]
    fn no_space_is_507() {
        let error = ApiError::from(ServiceError::NoSpace {
            message: "Servono 10 MiB, ne restano 2.".to_string(),
        });
        assert_eq!(error.status, StatusCode::INSUFFICIENT_STORAGE);
        assert_eq!(error.code, "insufficient_storage");
        assert_eq!(error.message, "Servono 10 MiB, ne restano 2.");
        assert_eq!(error.field, None);
    }

    #[test]
    fn lockout_message_has_ip() {
        let error = ApiError::from(ServiceError::LockOut {
            ip: "198.51.100.7".to_string(),
        });
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "conflict");
        assert_eq!(
            error.message,
            "Il salvataggio escluderebbe il tuo indirizzo 198.51.100.7 dal pannello della piattaforma."
        );
        assert_eq!(error.field, None);
    }

    #[test]
    fn operation_failed_is_500() {
        let error = ApiError::operation_failed("Backup non riuscito.");
        assert_eq!(error.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code, "operation_failed");
        assert_eq!(error.message, "Backup non riuscito.");
        assert_eq!(error.field, None);
    }

    #[test]
    fn restart_required_is_409_with_field() {
        let error = ApiError::restart_required("confirm_restart", "Serve il riavvio.");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "restart_required");
        assert_eq!(error.field, Some("confirm_restart"));
        assert_eq!(error.message, "Serve il riavvio.");
    }

    /// I due codici del portafoglio: stato, codice e testo dei Valori.
    #[test]
    fn vault_codes_map_status_and_message() {
        let in_use = ApiError::in_use("La credenziale è usata da: CRM.");
        assert_eq!(in_use.status, StatusCode::CONFLICT);
        assert_eq!(in_use.code, "in_use");
        assert_eq!(in_use.message, "La credenziale è usata da: CRM.");
        assert_eq!(in_use.field, None);

        let unavailable = ApiError::vault_unavailable();
        assert_eq!(unavailable.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.code, "vault_unavailable");
        assert_eq!(
            unavailable.message,
            "Chiave del portafoglio mancante: ripristinala dal backup."
        );
        assert_eq!(unavailable.retry_after, None);
        assert_eq!(
            unavailable.into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn render_busy_is_503_retry_after_5() {
        let error = ApiError::from(ServiceError::RenderBusy);
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.code, "unavailable");
        assert_eq!(error.retry_after, Some(5));
        let response = error.into_response();
        assert_eq!(
            response.headers().get(header::RETRY_AFTER),
            Some(&HeaderValue::from_static("5"))
        );
    }

    /// I quattro costruttori dell'ingresso dei token personali: stato,
    /// codice e testo dei Valori; i 401 portano `WWW-Authenticate: Bearer`;
    /// `ScopeDenied` si traduce nei due 403.
    #[test]
    fn new_codes_map_status_and_header() {
        let cases = [
            (
                ApiError::user_disabled(),
                StatusCode::UNAUTHORIZED,
                "user_disabled",
                "L'utente del token è disattivato.",
            ),
            (
                ApiError::token_not_allowed(),
                StatusCode::UNAUTHORIZED,
                "token_not_allowed",
                "L'utente non ha più il permesso Token personali.",
            ),
            (
                ApiError::session_required(),
                StatusCode::FORBIDDEN,
                "session_required",
                "Questa operazione richiede l'accesso con la password.",
            ),
            (
                ApiError::extension_required(),
                StatusCode::FORBIDDEN,
                "extension_required",
                "Nessun interno legato all'utente.",
            ),
        ];
        for (error, status, code, message) in cases {
            assert_eq!(error.status, status, "{code}");
            assert_eq!(error.code, code);
            assert_eq!(error.message, message);
            assert_eq!(error.field, None, "{code}");
            let response = error.into_response();
            assert_eq!(response.status(), status, "{code}");
            let header = response.headers().get(header::WWW_AUTHENTICATE);
            if status == StatusCode::UNAUTHORIZED {
                assert_eq!(header, Some(&HeaderValue::from_static("Bearer")), "{code}");
            } else {
                assert_eq!(header, None, "{code}");
            }
        }

        let forbidden = ApiError::from(ScopeDenied::Forbidden);
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
        assert_eq!(forbidden.code, "forbidden");
        let missing = ApiError::from(ScopeDenied::ExtensionRequired);
        assert_eq!(missing.status, StatusCode::FORBIDDEN);
        assert_eq!(missing.code, "extension_required");
    }
}
