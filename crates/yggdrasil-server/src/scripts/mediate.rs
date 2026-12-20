//! Rete degli script mediata dal server (spec degli script, §15, ADR-0008).
//!
//! Per ogni messaggio `http` di `muspell`, nell'ordine del §15.1:
//!
//! 1. limiti: richieste per corsa, intestazioni, lunghezza dell'URL, corpo;
//! 2. URL normalizzato (schema, host in minuscolo senza punto finale, IDN
//!    in punycode, IPv6 canonico, porta implicita), niente credenziali
//!    nell'URL, e un `NetworkGrant` con schema, host e porta **uguali**;
//! 3. credenziale: permesso esistente e host fra i suoi `hosts`;
//!    un'intestazione (o un parametro) con lo stesso nome di quella della
//!    credenziale è rifiutata;
//! 4. invio con [`send_script`] (la protezione SSRF dei webhook, le reti
//!    aperte del tenant, nessun redirect, al più 256 KiB) e il tempo
//!    `min(timeout_ms, tempo rimasto)`; il valore del segreto si ottiene
//!    solo qui ed entra solo nella [`PreparedRequest`], che si azzera alla
//!    caduta;
//! 5. `Accept-Encoding: identity` sempre (lo script non lo sceglie) e una
//!    risposta con un `Content-Encoding` diverso è rifiutata (`network`):
//!    la maschera vede solo testo non compresso;
//! 6. corpo e intestazioni della risposta passano per `mask_secrets` con
//!    **ogni** credenziale risolta nella corsa (§15.2) prima di arrivare
//!    allo script.
//!
//! Gli errori sono i codici di `HttpError` del §15.3, mai testo di
//! `reqwest`. Nel registro l'URL va senza query né frammento.

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::header::{HeaderName, HeaderValue};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::http::PreparedRequest;
use yggdrasil_heimdall::limits::{
    MAX_HEADERS, MAX_SCRIPT_HTTP_REQUESTS, MAX_SCRIPT_REQUEST_BODY, MAX_URL_CHARS,
};
use yggdrasil_heimdall::mask::mask_secrets;
use yggdrasil_heimdall::ports::SecretPort;
use yggdrasil_heimdall::runs::ScriptHttpRecord;
use yggdrasil_heimdall::scripts::Script;
use yggdrasil_sandbox::proto::HttpResponse;
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::flow::HttpMethod;
use yggdrasil_wire::scripts::{CredentialGrant, CredentialMode, NetworkGrant, Scheme};
use zeroize::Zeroizing;

use crate::webhooks::WebhooksShared;
use crate::webhooks::net::send_script;

/// Uguale a `heimdall::template::UNRESERVED`: la forma percent-encoded che
/// `mask_secret` cerca.
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Margine fra il tempo di una richiesta e quello del passo (vedi
/// [`Mediator::request`]).
const STEP_DEADLINE_SLACK: Duration = Duration::from_millis(100);

/// Intestazioni che lo script non sceglie: le compone il client.
/// `accept-encoding` la mette il server (`identity`) e `te` non si manda:
/// una risposta compressa sfuggirebbe alla maschera dei segreti.
const RESERVED_HEADERS: [&str; 6] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "accept-encoding",
    "te",
];

/// Una richiesta `http` dello script, come arriva da `muspell`.
pub(crate) struct HttpAsk {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub credential: Option<String>,
    pub timeout_ms: u64,
}

/// La rete di una corsa: permessi dello script, credenziali risolte fin qui
/// (per la maschera) e richieste fatte.
pub(crate) struct Mediator<'a> {
    shared: &'a WebhooksShared,
    tenant: &'a str,
    script: &'a Script,
    secrets: &'a dyn SecretPort,
    /// `secret_id` → valore, per ogni credenziale usata nella corsa.
    resolved: Vec<(String, SecretValue)>,
    /// Valori mascherati solo nei testi (messaggi d'errore, `log`, registro),
    /// mai nei dati: l'utente dei permessi di database (P6, §20.3).
    text_only: Vec<SecretValue>,
    sent: usize,
    /// La richiesta in attesa (secret o rete) con il suo inizio: se il
    /// passo scade, va nel registro come `timeout` ([`Mediator::interrupted`]).
    pending: Option<(Instant, ScriptHttpRecord)>,
}

fn database_secret(value: Zeroizing<String>) -> SecretValue {
    SecretValue {
        kind: SecretKind::Database,
        username: None,
        value,
    }
}

/// Esito di una richiesta per lo script: risposta mascherata o codice.
pub(crate) type Reply = Result<HttpResponse, &'static str>;

impl<'a> Mediator<'a> {
    pub(crate) fn new(
        shared: &'a WebhooksShared,
        tenant: &'a str,
        script: &'a Script,
        secrets: &'a dyn SecretPort,
    ) -> Self {
        Self {
            shared,
            tenant,
            script,
            secrets,
            resolved: Vec::new(),
            text_only: Vec::new(),
            sent: 0,
            pending: None,
        }
    }

    /// Richieste arrivate al server in questa corsa.
    pub(crate) fn sent(&self) -> usize {
        self.sent
    }

    /// La voce del registro della richiesta interrotta dallo scadere del
    /// passo (il futuro di [`Mediator::request`] è caduto): metodo, URL
    /// mascherato senza query e credenziale, con errore `timeout`.
    pub(crate) fn interrupted(&mut self) -> Option<ScriptHttpRecord> {
        let (started, mut record) = self.pending.take()?;
        record.status = None;
        record.bytes = None;
        record.error = Some("timeout".to_string());
        record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        Some(record)
    }

    /// Segna `record` come la richiesta in attesa, prima di ogni `await`.
    fn arm(&mut self, started: Instant, record: &ScriptHttpRecord) {
        self.pending = Some((started, record.clone()));
    }

    /// `text` con ogni credenziale risolta nella corsa sostituita da `***`
    /// (tutte le forme di `mask_secrets`), in un solo giro: una credenziale
    /// contenuta in un'altra non lascia scoperto il resto della più lunga.
    pub(crate) fn mask(&self, text: &str) -> String {
        mask_secrets(text, self.resolved.iter().map(|(_, secret)| secret))
    }

    /// Come [`Mediator::mask`], più i valori mascherati solo nei testi
    /// ([`Mediator::add_masked_in_text`]): per messaggi d'errore, righe di
    /// `log` e registro, mai per i dati.
    pub(crate) fn mask_text(&self, text: &str) -> String {
        mask_secrets(
            text,
            self.resolved
                .iter()
                .map(|(_, secret)| secret)
                .chain(&self.text_only),
        )
    }

    /// Il testo coincide per intero con una credenziale risolta nella
    /// corsa? Per i valori delle righe dei database (§20.3): una cella
    /// uguale alla password diventa `***`, una che la contiene resta com'è
    /// (i dati restituiti allo script non si alterano in silenzio).
    pub(crate) fn is_secret(&self, text: &str) -> bool {
        !text.is_empty() && self.resolved.iter().any(|(_, s)| *s.value == *text)
    }

    /// Aggiunge `value` alla maschera della corsa (P6 del piano dei
    /// database): stringa di connessione e password (com'è e
    /// percent-decodificata) di ogni permesso di database usato. Un valore
    /// vuoto o già presente non si aggiunge.
    pub(crate) fn add_masked(&mut self, value: Zeroizing<String>) {
        if value.is_empty() || self.resolved.iter().any(|(_, s)| *s.value == *value) {
            return;
        }
        self.resolved.push((String::new(), database_secret(value)));
    }

    /// Aggiunge `value` alla maschera dei soli testi (messaggi d'errore,
    /// `log`, registro): l'utente di ogni permesso di database usato, che
    /// nei dati resta com'è (`current_user`, una colonna `whatsapp` con
    /// l'utente `app`).
    pub(crate) fn add_masked_in_text(&mut self, value: Zeroizing<String>) {
        if value.is_empty() || self.text_only.iter().any(|s| *s.value == *value) {
            return;
        }
        self.text_only.push(database_secret(value));
    }

    /// Media la richiesta (vedi il commento del modulo). `remaining` è il
    /// tempo che resta al passo.
    pub(crate) async fn request(
        &mut self,
        ask: HttpAsk,
        remaining: Duration,
    ) -> (Reply, ScriptHttpRecord) {
        let started = Instant::now();
        let method = parse_method(&ask.method);
        let mut record = ScriptHttpRecord {
            method: method.map_or_else(|| "?".to_string(), |m| method_name(m).to_string()),
            url: None,
            status: None,
            error: None,
            bytes: None,
            duration_ms: 0,
            credential: None,
        };
        let reply = self
            .exchange(&ask, method, remaining, started, &mut record)
            .await;
        self.pending = None;
        record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        match &reply {
            Ok(response) => {
                record.status = Some(response.status);
                record.bytes = Some(u32::try_from(response.body.len()).unwrap_or(u32::MAX));
            }
            Err(code) => record.error = Some((*code).to_string()),
        }
        (reply, record)
    }

    async fn exchange(
        &mut self,
        ask: &HttpAsk,
        method: Option<HttpMethod>,
        remaining: Duration,
        started: Instant,
        record: &mut ScriptHttpRecord,
    ) -> Reply {
        let script = self.script;
        // 1. Limiti.
        if self.sent >= MAX_SCRIPT_HTTP_REQUESTS {
            return Err("limit");
        }
        self.sent += 1;
        if ask.headers.len() > MAX_HEADERS
            || ask.url.chars().count() > MAX_URL_CHARS
            || ask
                .body
                .as_ref()
                .is_some_and(|b| b.len() > MAX_SCRIPT_REQUEST_BODY)
        {
            return Err("limit");
        }
        let method = method.ok_or("invalid_request")?;
        // 2. URL e permesso di rete.
        let target = Target::parse(&ask.url)?;
        record.url = Some(self.mask(&target.loggable()));
        if !script.network.iter().any(|grant| target.matches(grant)) {
            return Err("not_granted");
        }
        // 3. Credenziale.
        let credential = match &ask.credential {
            None => None,
            Some(name) => {
                let grant = script
                    .credentials
                    .iter()
                    .find(|grant| grant.name == *name)
                    .ok_or("not_granted")?;
                record.credential = Some(grant.name.clone());
                if !grant
                    .hosts
                    .iter()
                    .any(|host| normal_host(host).as_deref() == Some(target.host.as_str()))
                {
                    return Err("not_granted");
                }
                Some(grant)
            }
        };
        let headers = checked_headers(&ask.headers, credential.map(|g| &g.mode))?;
        if let Some(CredentialMode::Query { param }) = credential.map(|g| &g.mode)
            && target.has_query_param(param)
        {
            return Err("invalid_request");
        }
        // 4. Invio, con il valore del segreto solo nella richiesta.
        let mut headers = headers;
        headers.push(("Accept-Encoding".to_string(), "identity".to_string()));
        let mut request = PreparedRequest {
            method,
            url: target.url.to_string(),
            headers,
            body: ask.body.as_ref().map(|b| b.clone().into_bytes()),
            content_type: None,
        };
        if let Some(grant) = credential {
            self.arm(started, record);
            let secret = self.resolve(grant).await?;
            apply_credential(&mut request, &grant.mode, secret);
        }
        // Se il limite è il tempo del passo, la richiesta non scade prima
        // del passo: lo ferma il server allo scadere (`timeout` del passo,
        // con il registro), non un'eccezione nello script.
        let asked = Duration::from_millis(ask.timeout_ms);
        if remaining.is_zero() {
            return Err("timeout");
        }
        let timeout = if asked + STEP_DEADLINE_SLACK < remaining {
            asked
        } else {
            remaining + STEP_DEADLINE_SLACK
        };
        self.arm(started, record);
        let reply = send_script(self.shared, self.tenant, &request, timeout).await;
        drop(request);
        let reply = reply.map_err(http_code)?;
        // Un corpo codificato (gzip e simili) nonostante `identity`: la
        // maschera non vi troverebbe il segreto, quindi non passa.
        if reply.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("content-encoding")
                && value
                    .split(',')
                    .any(|coding| !coding.trim().eq_ignore_ascii_case("identity"))
        }) {
            return Err("network");
        }
        // 5. Maschera di ogni eco.
        let body = self.mask(&String::from_utf8_lossy(&reply.body));
        let headers = reply
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), self.mask(value)))
            .collect();
        Ok(HttpResponse {
            status: reply.status,
            headers,
            body,
        })
    }

    /// Il valore della credenziale, risolto una volta per corsa.
    async fn resolve(&mut self, grant: &CredentialGrant) -> Result<&SecretValue, &'static str> {
        let index = match self
            .resolved
            .iter()
            .position(|(id, _)| *id == grant.secret_id)
        {
            Some(index) => index,
            None => {
                let secret = self
                    .secrets
                    .resolve(&grant.secret_id)
                    .await
                    .map_err(|()| "secret_unavailable")?;
                self.resolved.push((grant.secret_id.clone(), secret));
                self.resolved.len() - 1
            }
        };
        Ok(&self.resolved[index].1)
    }
}

/// Codice del passo di `webhooks::net` → codice di `HttpError` (§15.3).
fn http_code(code: StepErrorCode) -> &'static str {
    match code {
        StepErrorCode::Timeout => "timeout",
        StepErrorCode::Blocked => "blocked",
        StepErrorCode::Insecure => "insecure",
        StepErrorCode::Tls => "tls",
        StepErrorCode::TooLarge => "too_large",
        _ => "network",
    }
}

fn parse_method(text: &str) -> Option<HttpMethod> {
    Some(match text {
        "GET" => HttpMethod::Get,
        "HEAD" => HttpMethod::Head,
        "POST" => HttpMethod::Post,
        "PUT" => HttpMethod::Put,
        "PATCH" => HttpMethod::Patch,
        "DELETE" => HttpMethod::Delete,
        _ => return None,
    })
}

fn method_name(method: HttpMethod) -> &'static str {
    yggdrasil_heimdall::http::method_str(method)
}

/// Host confrontabile: minuscolo, senza punto finale né parentesi, IP in
/// forma canonica. `None` se vuoto.
pub(crate) fn normal_host(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.is_empty() {
        return None;
    }
    Some(match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) => bare.to_string(),
    })
}

/// Porta di un permesso: quella scritta o la predefinita dello schema.
fn grant_port(grant: &NetworkGrant) -> u16 {
    grant.port.unwrap_or(grant.scheme.default_port())
}

/// L'URL di una richiesta, normalizzato.
struct Target {
    /// Da spedire: host normalizzato, senza frammento.
    url: reqwest::Url,
    scheme: Scheme,
    host: String,
    port: u16,
}

impl Target {
    fn parse(text: &str) -> Result<Self, &'static str> {
        let mut url = reqwest::Url::parse(text).map_err(|_| "invalid_request")?;
        let scheme = match url.scheme() {
            "https" => Scheme::Https,
            "http" => Scheme::Http,
            _ => return Err("invalid_request"),
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err("invalid_request");
        }
        let raw_host = url.host_str().ok_or("invalid_request")?.to_string();
        let host = normal_host(&raw_host).ok_or("invalid_request")?;
        // Punto finale tolto anche nella richiesta: il nome risolto è
        // quello del permesso.
        if raw_host.ends_with('.') && url.set_host(Some(&host)).is_err() {
            return Err("invalid_request");
        }
        let port = url.port_or_known_default().ok_or("invalid_request")?;
        url.set_fragment(None);
        Ok(Self {
            url,
            scheme,
            host,
            port,
        })
    }

    fn matches(&self, grant: &NetworkGrant) -> bool {
        grant.scheme == self.scheme
            && grant_port(grant) == self.port
            && normal_host(&grant.host).as_deref() == Some(self.host.as_str())
    }

    /// Schema, host, porta e percorso: niente query né frammento.
    fn loggable(&self) -> String {
        let mut url = self.url.clone();
        url.set_query(None);
        url.set_fragment(None);
        url.to_string()
    }

    fn has_query_param(&self, param: &str) -> bool {
        self.url.query_pairs().any(|(name, _)| name == param)
    }
}

/// Le intestazioni dello script, validate: nomi e valori HTTP validi,
/// nessuna di quelle che compone il client, nessuna con il nome di quella
/// della credenziale.
fn checked_headers(
    headers: &[(String, String)],
    mode: Option<&CredentialMode>,
) -> Result<Vec<(String, String)>, &'static str> {
    let reserved = match mode {
        Some(CredentialMode::Bearer | CredentialMode::Basic) => Some("authorization"),
        Some(CredentialMode::Header { header_name }) => Some(header_name.as_str()),
        Some(CredentialMode::Query { .. }) | None => None,
    };
    headers
        .iter()
        .map(|(name, value)| {
            let parsed = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "invalid_request")?;
            HeaderValue::from_str(value).map_err(|_| "invalid_request")?;
            if RESERVED_HEADERS.contains(&parsed.as_str())
                || reserved.is_some_and(|r| r.eq_ignore_ascii_case(parsed.as_str()))
            {
                return Err("invalid_request");
            }
            Ok((name.clone(), value.clone()))
        })
        .collect()
}

/// La credenziale nella richiesta, come `heimdall::http::prepare`. Le copie
/// intermedie si azzerano alla caduta; il resto vive solo nella richiesta.
fn apply_credential(request: &mut PreparedRequest, mode: &CredentialMode, secret: &SecretValue) {
    let value: &str = &secret.value;
    match mode {
        CredentialMode::Bearer => {
            let line = Zeroizing::new(format!("Bearer {value}"));
            request
                .headers
                .push(("Authorization".into(), line.to_string()));
        }
        CredentialMode::Basic => {
            let user = secret.username.as_deref().unwrap_or("");
            let raw = Zeroizing::new(format!("{user}:{value}"));
            let token = Zeroizing::new(STANDARD.encode(raw.as_bytes()));
            let line = Zeroizing::new(format!("Basic {}", token.as_str()));
            request
                .headers
                .push(("Authorization".into(), line.to_string()));
        }
        CredentialMode::Header { header_name } => {
            request
                .headers
                .push((header_name.clone(), value.to_string()));
        }
        CredentialMode::Query { param } => {
            let pair = Zeroizing::new(format!(
                "{}={}",
                utf8_percent_encode(param, UNRESERVED),
                utf8_percent_encode(value, UNRESERVED)
            ));
            let sep = if request.url.contains('?') { '&' } else { '?' };
            let base = Zeroizing::new(std::mem::take(&mut request.url));
            request.url = format!("{}{sep}{}", base.as_str(), pair.as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(host: &str, scheme: Scheme, port: Option<u16>) -> NetworkGrant {
        NetworkGrant {
            host: host.to_string(),
            scheme,
            port,
        }
    }

    #[test]
    fn hosts_normalise() {
        assert_eq!(
            normal_host("CRM.Example.COM.").as_deref(),
            Some("crm.example.com")
        );
        assert_eq!(normal_host("[::1]").as_deref(), Some("::1"));
        assert_eq!(normal_host("0:0:0:0:0:0:0:1").as_deref(), Some("::1"));
        assert_eq!(normal_host(""), None);
    }

    #[test]
    fn targets_match_exactly() {
        let target = Target::parse("HTTPS://Crm.Example.com./a?b=1#c").unwrap();
        assert!(target.matches(&grant("crm.example.com", Scheme::Https, None)));
        assert!(target.matches(&grant("crm.example.com", Scheme::Https, Some(443))));
        assert!(!target.matches(&grant("crm.example.com", Scheme::Http, None)));
        assert!(!target.matches(&grant("crm.example.com", Scheme::Https, Some(8443))));
        assert!(!target.matches(&grant("example.com", Scheme::Https, None)));
        assert_eq!(target.loggable(), "https://crm.example.com/a");
        assert_eq!(target.url.as_str(), "https://crm.example.com/a?b=1");
        assert_eq!(
            Target::parse("http://u:p@crm.example.com/").err(),
            Some("invalid_request")
        );
        assert_eq!(
            Target::parse("file:///etc/passwd").err(),
            Some("invalid_request")
        );
        let idn = Target::parse("https://bücher.example/").unwrap();
        assert!(idn.matches(&grant("xn--bcher-kva.example", Scheme::Https, None)));
    }

    #[test]
    fn credential_header_conflicts_rejected() {
        let headers = vec![("Authorization".to_string(), "x".to_string())];
        assert!(checked_headers(&headers, None).is_ok());
        assert_eq!(
            checked_headers(&headers, Some(&CredentialMode::Bearer)).err(),
            Some("invalid_request")
        );
        let key = CredentialMode::Header {
            header_name: "X-Api-Key".to_string(),
        };
        let mine = vec![("x-api-key".to_string(), "x".to_string())];
        assert_eq!(
            checked_headers(&mine, Some(&key)).err(),
            Some("invalid_request")
        );
        let host = vec![("Host".to_string(), "altro".to_string())];
        assert_eq!(checked_headers(&host, None).err(), Some("invalid_request"));
        for name in ["Accept-Encoding", "TE", "te"] {
            let coding = vec![(name.to_string(), "gzip".to_string())];
            assert_eq!(
                checked_headers(&coding, None).err(),
                Some("invalid_request"),
                "{name}"
            );
        }
    }
}
