//! Impostazioni email del tenant per REST, pannello e TUI: server SMTP degli
//! avvisi (password solo in scrittura), modello dell'email e prova di invio.
//! La lingua del tenant è in [`super::cdr::set_language`]. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §2.
//!
//! [`SmtpSettings`] serializza la password (serve a MongoDB): verso l'esterno
//! esce solo [`SmtpView`], con `password_set`. Nessun log riporta la
//! password, l'utente o il mittente.

use super::ServiceError;
use crate::tenant::{AppState, TenantContext};
use crate::voicemail::mailer::{self, MailError};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::settings::{self as domain, EmailTemplate, SmtpSecurity, SmtpSettings};
use yggdrasil_telephony::voicemail::Secret;

/// Server SMTP come lo vedono REST, pannello e TUI: senza password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SmtpView {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub user: String,
    pub password_set: bool,
    pub from: String,
}

impl From<&SmtpSettings> for SmtpView {
    fn from(settings: &SmtpSettings) -> Self {
        Self {
            host: settings.host.clone(),
            port: settings.port,
            security: settings.security,
            user: settings.user.clone(),
            password_set: !settings.password.is_empty(),
            from: settings.from.clone(),
        }
    }
}

/// Server SMTP in un salvataggio. `password` assente: resta quella salvata,
/// ma solo se host, porta, utente e sicurezza non cambiano (altrimenti
/// [`smtp_set`] rifiuta il salvataggio); vuota: nessuna password.
#[derive(Clone, Deserialize)]
pub struct SmtpInput {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: SmtpSecurity,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: Option<String>,
    pub from: String,
}

impl std::fmt::Debug for SmtpInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpInput")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

/// Esito della prova di invio: `error` dice il tipo (e il codice SMTP), mai
/// il testo della risposta del server né gli indirizzi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SmtpTestOutcome {
    pub sent: bool,
    pub error: Option<String>,
}

fn smtp_field(message: &str) -> &'static str {
    if message.contains("host") {
        "host"
    } else if message.contains("porta") {
        "port"
    } else if message.contains("mittente") {
        "from"
    } else if message.contains("utente") {
        "user"
    } else {
        "host"
    }
}

fn smtp_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::InvalidValue(message) => ServiceError::Invalid {
            field: smtp_field(&message),
            message,
        },
        error => ServiceError::internal(error),
    }
}

/// Il server SMTP del tenant, senza password; `None` se non ne ha uno.
pub async fn smtp_get(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Option<SmtpView>, ServiceError> {
    Ok(domain::get_tenant_smtp(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .as_ref()
        .map(SmtpView::from))
}

/// `true` se il salvataggio punta allo stesso server con lo stesso utente:
/// solo allora la password salvata resta senza riscriverla.
fn same_server(current: &SmtpSettings, next: &SmtpSettings) -> bool {
    current.host == next.host
        && current.port == next.port
        && current.user == next.user
        && current.security == next.security
}

/// Salva il server SMTP del tenant (vedi [`SmtpInput`] per la password).
///
/// Senza password nuova, quella salvata resta solo per lo stesso server:
/// con host, porta, utente o sicurezza cambiati il salvataggio si rifiuta
/// (`Invalid` sul campo `password`). Così chi cambia l'host verso un server
/// suo non riceve la password con la prova di invio.
pub async fn smtp_set(
    _state: &AppState,
    tenant: &TenantContext,
    input: SmtpInput,
) -> Result<SmtpView, ServiceError> {
    let mut settings = SmtpSettings {
        host: input.host.trim().to_string(),
        port: input.port,
        security: input.security,
        user: input.user,
        password: Secret::default(),
        from: input.from.trim().to_string(),
    };
    match input.password {
        Some(password) => settings.password = Secret::new(&password),
        None => {
            let current = domain::get_tenant_smtp(&tenant.db)
                .await
                .map_err(ServiceError::internal)?;
            if let Some(current) = current.filter(|current| !current.password.is_empty()) {
                if !same_server(&current, &settings) {
                    return Err(ServiceError::Invalid {
                        field: "password",
                        message: yggdrasil_ui::server::SMTP_PASSWORD_REQUIRED.to_string(),
                    });
                }
                settings.password = current.password;
            }
        }
    }
    domain::set_tenant_smtp(&tenant.db, &settings)
        .await
        .map_err(smtp_error)?;
    Ok(SmtpView::from(&settings))
}

/// Toglie il server SMTP del tenant: gli avvisi useranno quello della
/// piattaforma, se c'è. `NotFound` se non ne aveva uno.
pub async fn smtp_clear(_state: &AppState, tenant: &TenantContext) -> Result<(), ServiceError> {
    if domain::clear_tenant_smtp(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
    {
        Ok(())
    } else {
        Err(ServiceError::NotFound)
    }
}

/// Testo dell'errore della prova per l'utente: per un errore SMTP solo tipo
/// e codice (già così in [`MailError::Smtp`]), niente dettagli di
/// composizione né del database.
fn test_error(error: &MailError) -> String {
    match error {
        MailError::NotConfigured | MailError::Address(_) | MailError::Smtp(_) => error.to_string(),
        MailError::Build(_) => "composizione dell'email non riuscita".to_string(),
        MailError::Db(_) => "errore interno".to_string(),
    }
}

/// Spedisce l'email di prova al mittente con il server che userebbero gli
/// avvisi (del tenant, altrimenti della piattaforma).
pub async fn smtp_test(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<SmtpTestOutcome, ServiceError> {
    match mailer::send_test(&state.mongo, &tenant.slug).await {
        Ok(()) => Ok(SmtpTestOutcome {
            sent: true,
            error: None,
        }),
        Err(error) => {
            tracing::info!(
                tenant = tenant.slug.as_str(),
                "prova SMTP non riuscita: {}",
                test_error(&error)
            );
            Ok(SmtpTestOutcome {
                sent: false,
                error: Some(test_error(&error)),
            })
        }
    }
}

/// Il modello dell'email degli avvisi; il predefinito se mai salvato.
pub async fn email_template_get(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<EmailTemplate, ServiceError> {
    domain::get_email_template(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

/// Salva il modello dell'email degli avvisi.
pub async fn email_template_set(
    _state: &AppState,
    tenant: &TenantContext,
    template: EmailTemplate,
) -> Result<(), ServiceError> {
    domain::set_email_template(&tenant.db, &template)
        .await
        .map_err(|error| match error {
            TelephonyError::InvalidValue(message) => ServiceError::Invalid {
                field: "subject",
                message,
            },
            error => ServiceError::internal(error),
        })
}
