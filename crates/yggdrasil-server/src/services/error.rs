//! Esiti di errore dello strato di servizio, con il codice HTTP che le API
//! REST restituivano già prima che esistesse (vedi [`ServiceError::status`]).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use yggdrasil_heimdall::error::StepIssue;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::provisioning::KeyError;
use yggdrasil_telephony::provisioning::custom::TemplateError;
use yggdrasil_telephony::trunk::HostHolder;
use yggdrasil_vault::Reference;

/// Messaggio di [`ServiceError::PasswordUnchanged`] verso la REST.
pub const PASSWORD_UNCHANGED: &str = "la nuova password deve essere diversa da quella attuale";

/// Messaggio di un segreto in uso: i nomi di chi lo usa.
pub fn secret_in_use_message(references: &[Reference]) -> String {
    let names: Vec<&str> = references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect();
    format!("La credenziale è usata da: {}.", names.join(", "))
}

/// Chi usa un segreto, uno per riga, come `<tipo> <nome>` (per esempio
/// `actuator 600 Cancello`): l'elenco `users` del 409 `in_use` della v1.
pub fn secret_in_use_users(references: &[Reference]) -> Vec<String> {
    references
        .iter()
        .map(|reference| format!("{} {}", reference.kind, reference.name))
        .collect()
}

/// Messaggio di [`ServiceError::ChainTooLong`]: il percorso della catena.
pub fn chain_too_long_message(path: &[String]) -> String {
    format!(
        "Catena di instradamenti dinamici troppo lunga: {}.",
        path.join(" → ")
    )
}

/// Errore di un'operazione dello strato di servizio.
///
/// `field` è il nome del campo del modulo (lo stesso del form REST) a cui
/// l'errore si riferisce; `message` è il messaggio del dominio, restituito
/// come corpo dalle API REST e mai mostrato così com'è dalla UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    /// Valore non ammesso (422).
    Invalid {
        field: &'static str,
        message: String,
    },
    /// Identificatore o valore di configurazione non valido di interni, code
    /// e trunk: 400, come in Fase 0 (per le rotte lo stesso caso è
    /// `Invalid`, 422).
    Malformed {
        field: &'static str,
        message: String,
    },
    /// L'entità dell'operazione non esiste (404).
    NotFound,
    /// Un'entità riferita (trunk, interno o coda di una rotta) non esiste
    /// (422).
    ReferenceMissing {
        field: &'static str,
        message: String,
    },
    /// Identificatore, priorità o `(trunk, DID)` già usati (409).
    Duplicate { field: &'static str },
    /// Conflitto con lo stato attuale, con un messaggio per
    /// l'amministratore (409): per ora solo dei telefoni (MAC già
    /// nell'inventario, interno con tutti i telefoni già assegnati).
    Conflict {
        field: &'static str,
        message: String,
    },
    /// Cancellazione bloccata dalle rotte elencate (409).
    InUse { by: Vec<String> },
    /// Host del trunk già usato da un altro trunk della piattaforma con uno
    /// dei due autenticato per IP (409). Il messaggio non nomina altri
    /// tenant.
    HostUnavailable { message: String },
    /// Solo verso la piattaforma: all'approvazione di un trunk `ip` l'host è
    /// occupato dai trunk elencati, di qualunque tenant (409).
    HostHeld { by: Vec<HostHolder> },
    /// L'entità è cambiata (o è sparita) fra la lettura e la scrittura: la
    /// modifica non è applicata, va ricaricata (409).
    Modified,
    /// Asterisk non raggiungibile per un'operazione che deve scrivere
    /// o leggere AstDB: nulla è stato cambiato nello specchio (503).
    Unavailable { message: String },
    /// File oltre il limite di dimensione (413).
    TooLarge {
        field: &'static str,
        message: String,
    },
    /// Solo dalla libreria dei firmware: lo spazio libero sul disco non
    /// basta per il caricamento (507, con il messaggio).
    NoSpace { message: String },
    /// L'esportazione supera il numero massimo di righe: va ristretto il
    /// filtro (422).
    TooMany { message: String },
    /// Il file di una registrazione non c'è più sul disco: 404 con un
    /// messaggio chiaro (la registrazione resta nell'elenco).
    FileMissing { message: String },
    /// Solo dalla sicurezza di piattaforma: il salvataggio renderebbe l'IP
    /// della richiesta non ammesso al servizio usato per salvare (409).
    LockOut { ip: String },
    /// Solo dai backup: un backup o un ripristino è già in corso (409, con
    /// il messaggio).
    Busy { message: String },
    /// Solo dai backup: operazione non riuscita, con un messaggio per
    /// l'amministratore senza segreti (per esempio quale backup usare a mano
    /// dopo un ripristino fallito) (500).
    Failed { message: String },
    /// Tasti non validi, con la posizione di ognuno (422, corpo
    /// `{"errors": [{"module", "index", "message"}]}`).
    KeyErrors(Vec<KeyError>),
    /// File personalizzato non valido, con la riga di ogni errore (422,
    /// corpo `{"errors": [{"line", "message"}]}`; messaggi già ripuliti dai
    /// segreti).
    TemplateErrors(Vec<TemplateError>),
    /// Solo dei file personalizzati: il rendering è occupato (tutti i
    /// permessi presi) o il processo figlio non parte; non è un errore del
    /// template (503 con `Retry-After: 5`).
    RenderBusy,
    /// Chi agisce non può farlo: livelli o priorità sopra i propri, un
    /// utente più forte, se stesso, un ruolo di sistema (403).
    Forbidden,
    /// L'operazione lascerebbe il tenant senza alcun utente attivo con
    /// `Users: Scrittura` dai propri ruoli (409).
    LastUserManager,
    /// Sessione limitata: l'utente deve prima cambiare la password (403).
    PasswordChangeRequired,
    /// L'operazione vale solo per gli utenti locali (409).
    UnsupportedAuthSource,
    /// Limite raggiunto (applicazioni del tenant, token attivi di
    /// un'applicazione): 409, `limit_reached` nella v1.
    LimitReached { message: String },
    /// Limite dei token personali attivi: per utente o, con `per_tenant`,
    /// per tenant. Come `LimitReached` (409, `limit_reached` nella v1).
    TokenLimit { per_tenant: bool, message: String },
    /// La nuova password è uguale a quella attuale: come `Invalid` su
    /// `new_password` (422, messaggio [`PASSWORD_UNCHANGED`]).
    PasswordUnchanged,
    /// Manca la classe di servizio per le uscite esterne
    /// ([`TelephonyError::ExternalClassRequired`]): come `Invalid` su
    /// `field` (422, con il messaggio del dominio).
    ExternalClassRequired { field: &'static str },
    /// Comando sulle chiamate rifiutato (spec §9.5 dei comandi sulle
    /// chiamate): stato, `code` stabile della v1 e messaggio.
    CallRefused {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    /// Portafoglio credenziali: la chiave maestra manca (o il suo file non è
    /// valido) e non si può cifrare né decifrare (503, `vault_unavailable`
    /// nella v1).
    VaultUnavailable,
    /// Portafoglio credenziali: il segreto è usato da altre risorse (409,
    /// `in_use` nella v1 con `users`). Chi risponde legge l'elenco, non un
    /// testo: [`secret_in_use_message`] e [`secret_in_use_users`] ne
    /// ricavano le forme per la REST e per la v1.
    SecretInUse { references: Vec<Reference> },
    /// Passi di un attuatore non validi, con la riga di ogni errore (422,
    /// `validation` su `steps` con `rows` nella v1): heimdall, telephony e
    /// il servizio (segreti) sommano le loro righe (Ruling P3 e P11).
    StepsInvalid { rows: Vec<StepIssue> },
    /// Una lista di un corpo con righe non valide (per esempio i permessi
    /// di uno script, `network.1.host`): 422, `validation` su `field` con
    /// `rows` nella v1.
    FieldRows {
        field: &'static str,
        message: String,
        rows: Vec<StepIssue>,
    },
    /// Gli script non possono girare: l'isolamento (Landlock, seccomp,
    /// `no_new_privs`) non è confermato dalla sonda (503,
    /// `sandbox_unavailable` nella v1).
    SandboxUnavailable { message: String },
    /// Il salvataggio allungherebbe oltre il massimo una catena di
    /// instradamenti dinamici collegati da passi automatici (spec del pezzo 3
    /// §11): 409, `chain_too_long` nella v1 con il percorso in `users`.
    ChainTooLong { path: Vec<String> },
    /// Errore interno, dettagli solo nel log (500).
    Internal,
}

impl ServiceError {
    /// Codice HTTP restituito dalle API REST per questo esito.
    pub fn status(&self) -> StatusCode {
        match self {
            ServiceError::Invalid { .. }
            | ServiceError::PasswordUnchanged
            | ServiceError::ExternalClassRequired { .. }
            | ServiceError::ReferenceMissing { .. }
            | ServiceError::TooMany { .. }
            | ServiceError::KeyErrors(_)
            | ServiceError::StepsInvalid { .. }
            | ServiceError::FieldRows { .. }
            | ServiceError::TemplateErrors(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ServiceError::Malformed { .. } => StatusCode::BAD_REQUEST,
            ServiceError::NotFound | ServiceError::FileMissing { .. } => StatusCode::NOT_FOUND,
            ServiceError::Duplicate { .. }
            | ServiceError::Conflict { .. }
            | ServiceError::InUse { .. }
            | ServiceError::HostUnavailable { .. }
            | ServiceError::HostHeld { .. }
            | ServiceError::LockOut { .. }
            | ServiceError::Busy { .. }
            | ServiceError::Modified
            | ServiceError::LastUserManager
            | ServiceError::UnsupportedAuthSource
            | ServiceError::LimitReached { .. }
            | ServiceError::SecretInUse { .. }
            | ServiceError::ChainTooLong { .. }
            | ServiceError::TokenLimit { .. } => StatusCode::CONFLICT,
            ServiceError::Forbidden | ServiceError::PasswordChangeRequired => StatusCode::FORBIDDEN,
            ServiceError::Unavailable { .. }
            | ServiceError::SandboxUnavailable { .. }
            | ServiceError::VaultUnavailable
            | ServiceError::RenderBusy => StatusCode::SERVICE_UNAVAILABLE,
            ServiceError::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            ServiceError::NoSpace { .. } => StatusCode::INSUFFICIENT_STORAGE,
            ServiceError::Failed { .. } | ServiceError::Internal => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
            ServiceError::CallRefused { status, .. } => *status,
        }
    }

    /// Valore non ammesso su `field` (422).
    pub(crate) fn invalid(field: &'static str, message: impl Into<String>) -> Self {
        ServiceError::Invalid {
            field,
            message: message.into(),
        }
    }

    /// Errore interno: il dettaglio va nel log, mai al chiamante.
    pub(crate) fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!("errore interno: {error}");
        ServiceError::Internal
    }

    /// Errore di formato del dominio attribuito a `field`: `InvalidIdentifier`
    /// diventa `malformed` (400 per le entità di Fase 0, 422 per le rotte),
    /// `InvalidValue` e `Cycle` sempre `Invalid` (422),
    /// `ExternalClassRequired` la sua variante (422), `InUse` resta `InUse`
    /// (409), `ChainTooLong` la sua variante (409), `InvalidFallback`
    /// `Invalid` su `fallback` (422); il resto è interno.
    pub(crate) fn from_validation(
        error: TelephonyError,
        field: &'static str,
        identifier_is_malformed: bool,
    ) -> Self {
        match error {
            TelephonyError::InvalidIdentifier(message) if identifier_is_malformed => {
                ServiceError::Malformed { field, message }
            }
            TelephonyError::InvalidIdentifier(message) | TelephonyError::InvalidValue(message) => {
                ServiceError::Invalid { field, message }
            }
            TelephonyError::ExternalClassRequired => ServiceError::ExternalClassRequired { field },
            error @ TelephonyError::Cycle(_) => ServiceError::Invalid {
                field,
                message: error.to_string(),
            },
            TelephonyError::InUse(by) => ServiceError::InUse { by },
            TelephonyError::ChainTooLong(path) => ServiceError::ChainTooLong { path },
            error @ TelephonyError::InvalidFallback(_) => ServiceError::Invalid {
                field: "fallback",
                message: error.to_string(),
            },
            error => ServiceError::internal(error),
        }
    }
}

/// Risposta REST: lo stesso codice e lo stesso corpo di prima dello strato
/// di servizio (il messaggio del dominio per valori non validi, riferimenti
/// mancanti e host non disponibile; corpo vuoto per il resto), tranne `InUse`
/// che porta l'elenco di chi usa l'elemento in `{"in_use_by": […]}`.
impl IntoResponse for ServiceError {
    fn into_response(self) -> Response {
        let status = self.status();
        match self {
            ServiceError::Invalid { message, .. }
            | ServiceError::Malformed { message, .. }
            | ServiceError::ReferenceMissing { message, .. }
            | ServiceError::HostUnavailable { message }
            | ServiceError::TooLarge { message, .. }
            | ServiceError::TooMany { message }
            | ServiceError::FileMissing { message }
            | ServiceError::Busy { message }
            | ServiceError::Conflict { message, .. }
            | ServiceError::Failed { message }
            | ServiceError::NoSpace { message }
            | ServiceError::LimitReached { message }
            | ServiceError::TokenLimit { message, .. }
            | ServiceError::CallRefused { message, .. }
            | ServiceError::SandboxUnavailable { message }
            | ServiceError::Unavailable { message } => (status, message).into_response(),
            ServiceError::PasswordUnchanged => (status, PASSWORD_UNCHANGED).into_response(),
            ServiceError::ExternalClassRequired { .. } => {
                (status, TelephonyError::ExternalClassRequired.to_string()).into_response()
            }
            ServiceError::LockOut { ip } => {
                (status, super::security::lockout_message(&ip)).into_response()
            }
            ServiceError::KeyErrors(errors) => {
                (status, axum::Json(serde_json::json!({ "errors": errors }))).into_response()
            }
            ServiceError::TemplateErrors(errors) => {
                (status, axum::Json(serde_json::json!({ "errors": errors }))).into_response()
            }
            ServiceError::StepsInvalid { rows } | ServiceError::FieldRows { rows, .. } => {
                (status, axum::Json(serde_json::json!({ "errors": rows }))).into_response()
            }
            ServiceError::RenderBusy => (
                status,
                [(
                    axum::http::header::RETRY_AFTER,
                    crate::provisioning::http::RENDER_RETRY_AFTER,
                )],
                crate::provisioning::render::BUSY_MESSAGE,
            )
                .into_response(),
            ServiceError::SecretInUse { references } => {
                (status, secret_in_use_message(&references)).into_response()
            }
            ServiceError::ChainTooLong { path } => {
                (status, chain_too_long_message(&path)).into_response()
            }
            ServiceError::InUse { by } => {
                tracing::info!("cancellazione rifiutata: in uso da {}", by.join(", "));
                (status, axum::Json(serde_json::json!({ "in_use_by": by }))).into_response()
            }
            ServiceError::NotFound
            | ServiceError::Duplicate { .. }
            | ServiceError::HostHeld { .. }
            | ServiceError::Modified
            | ServiceError::Forbidden
            | ServiceError::LastUserManager
            | ServiceError::PasswordChangeRequired
            | ServiceError::UnsupportedAuthSource
            | ServiceError::VaultUnavailable
            | ServiceError::Internal => status.into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Errori delle applicazioni di chiamata: errori del chiamante (422 o
    /// 409), mai 500.
    #[test]
    fn call_app_errors_are_client_errors() {
        let by = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        let cases = [
            (
                TelephonyError::ExternalClassRequired,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                TelephonyError::Cycle(by(&["ivr A", "ivr A"])),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                TelephonyError::InUse(by(&["ivr menu"])),
                StatusCode::CONFLICT,
            ),
        ];
        for (error, status) in cases {
            assert_eq!(
                ServiceError::from_validation(error, "rules", false).status(),
                status
            );
        }
    }
}
