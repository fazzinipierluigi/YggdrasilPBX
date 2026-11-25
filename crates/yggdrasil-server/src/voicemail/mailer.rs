//! Spedizione delle email degli avvisi con `lettre` (SMTP asincrono su
//! tokio, rustls). Il server è quello del tenant se c'è, altrimenti quello
//! della piattaforma ([`resolve_smtp`]). Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §2.
//!
//! La password SMTP è un [`yggdrasil_telephony::voicemail::Secret`]: esce
//! solo verso il server SMTP, mai nei log né negli errori. Gli errori non
//! portano indirizzi né contenuti dell'email.

use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::{Attachment as MailAttachment, Body, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::time::Duration;
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_telephony::settings::{
    SmtpSecurity, SmtpSettings, get_platform_smtp, get_tenant_smtp,
};

/// Attesa massima di ogni passo della conversazione SMTP.
pub const SMTP_TIMEOUT: Duration = Duration::from_secs(30);

/// Oggetto dell'email di prova.
pub const TEST_SUBJECT: &str = "Email di prova di Yggdrasil";
/// Corpo dell'email di prova.
pub const TEST_BODY: &str =
    "Questa è un'email di prova: il server SMTP degli avvisi dei messaggi vocali funziona.\n";

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    /// Nessun server SMTP, né del tenant né della piattaforma.
    #[error("nessun server SMTP configurato")]
    NotConfigured,
    /// Indirizzo del mittente o del destinatario non valido (l'indirizzo non
    /// compare nel messaggio).
    #[error("indirizzo email del {0} non valido")]
    Address(&'static str),
    /// Messaggio o parametri TLS non costruibili.
    #[error("composizione dell'email non riuscita: {0}")]
    Build(String),
    /// Il server SMTP non è raggiungibile o ha rifiutato: solo tipo e codice,
    /// mai il testo della risposta.
    #[error("invio SMTP non riuscito: {0}")]
    Smtp(String),
    #[error("errore del database: {0}")]
    Db(String),
}

/// Allegato di un'email.
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// Email da spedire. `Debug` non mostra destinatario né contenuti.
pub struct OutgoingMail {
    pub to: String,
    pub subject: String,
    pub body: String,
    pub attachment: Option<Attachment>,
}

impl std::fmt::Debug for OutgoingMail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutgoingMail")
            .field("attachment", &self.attachment.is_some())
            .finish_non_exhaustive()
    }
}

/// Server SMTP del tenant, altrimenti quello della piattaforma; `None` se
/// mancano entrambi.
pub async fn resolve_smtp(
    mongo: &MongoContext,
    tenant: &TenantSlug,
) -> Result<Option<SmtpSettings>, MailError> {
    let db_error = |error: yggdrasil_telephony::TelephonyError| MailError::Db(error.to_string());
    if let Some(settings) = get_tenant_smtp(&mongo.tenant(tenant))
        .await
        .map_err(db_error)?
    {
        return Ok(Some(settings));
    }
    get_platform_smtp(&mongo.control()).await.map_err(db_error)
}

fn build_message(settings: &SmtpSettings, mail: OutgoingMail) -> Result<Message, MailError> {
    let from: Mailbox = settings
        .from
        .parse()
        .map_err(|_| MailError::Address("mittente"))?;
    let to: Mailbox = mail
        .to
        .parse()
        .map_err(|_| MailError::Address("destinatario"))?;
    let builder = Message::builder().from(from).to(to).subject(mail.subject);
    let built = match mail.attachment {
        None => builder.header(ContentType::TEXT_PLAIN).body(mail.body),
        Some(attachment) => {
            let content_type = ContentType::parse(&attachment.content_type)
                .map_err(|error| MailError::Build(error.to_string()))?;
            // Base64 sempre: l'audio è binario.
            let data = Body::new_with_encoding(attachment.data, ContentTransferEncoding::Base64)
                .map_err(|_| MailError::Build("allegato non codificabile".to_string()))?;
            builder.multipart(
                MultiPart::mixed()
                    .singlepart(SinglePart::plain(mail.body))
                    .singlepart(MailAttachment::new(attachment.filename).body(data, content_type)),
            )
        }
    };
    built.map_err(|error| MailError::Build(error.to_string()))
}

fn transport(settings: &SmtpSettings) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
    let tls_parameters = || {
        TlsParameters::new(settings.host.clone())
            .map_err(|error| MailError::Build(error.to_string()))
    };
    let tls = match settings.security {
        SmtpSecurity::None => Tls::None,
        SmtpSecurity::StartTls => Tls::Required(tls_parameters()?),
        SmtpSecurity::Tls => Tls::Wrapper(tls_parameters()?),
    };
    let mut builder =
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(settings.host.as_str())
            .port(settings.port)
            .tls(tls)
            .timeout(Some(SMTP_TIMEOUT));
    if !settings.user.is_empty() {
        builder = builder.credentials(Credentials::new(
            settings.user.clone(),
            settings.password.expose().to_string(),
        ));
    }
    Ok(builder.build())
}

/// Spedisce `mail` con il server `settings`.
pub async fn send_mail(settings: &SmtpSettings, mail: OutgoingMail) -> Result<(), MailError> {
    let message = build_message(settings, mail)?;
    transport(settings)?
        .send(message)
        .await
        .map(|_| ())
        .map_err(|error| MailError::Smtp(smtp_error_kind(&error)))
}

/// Tipo e codice di un errore SMTP, senza il testo della risposta del
/// server: un MTA ripete spesso l'indirizzo del destinatario
/// (`550 5.1.1 <utente@dominio>: Recipient address rejected`), che non deve
/// finire nei log.
fn smtp_error_kind(error: &lettre::transport::smtp::Error) -> String {
    match error.status() {
        Some(code) if error.is_permanent() => format!("rifiuto permanente del server ({code})"),
        Some(code) => format!("rifiuto temporaneo del server ({code})"),
        None if error.is_timeout() => "tempo scaduto".to_string(),
        None if error.is_tls() => "errore TLS".to_string(),
        None if error.is_response() => "risposta del server non valida".to_string(),
        None if error.is_client() => "errore del client SMTP".to_string(),
        None => "connessione al server non riuscita".to_string(),
    }
}

/// «Invia una email di prova» del pannello: un'email al mittente stesso con
/// il server che userebbero gli avvisi del tenant (il suo o quello della
/// piattaforma).
pub async fn send_test(mongo: &MongoContext, tenant: &TenantSlug) -> Result<(), MailError> {
    let settings = resolve_smtp(mongo, tenant)
        .await?
        .ok_or(MailError::NotConfigured)?;
    let mail = OutgoingMail {
        to: settings.from.clone(),
        subject: TEST_SUBJECT.to_string(),
        body: TEST_BODY.to_string(),
        attachment: None,
    };
    send_mail(&settings, mail).await
}
