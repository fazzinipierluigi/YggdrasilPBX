//! Rete in uscita dei webhook (spec §11): classi degli indirizzi, reti
//! aperte dalla piattaforma, politica di destinazione, risolutore, client per
//! tenant e invio di un tentativo ([`deliver`]). Gli stessi controlli valgono
//! per i passi HTTP degli attuatori ([`send_step`]).

use std::collections::HashMap;
use std::error::Error as StdError;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::http::{HttpReply, PreparedRequest};
use yggdrasil_heimdall::limits::MAX_RESPONSE_BYTES;
use yggdrasil_telephony::security::Cidr;
use yggdrasil_wire::flow::HttpMethod;

use super::policy::{AttemptError, AttemptOutcome, parse_retry_after};
use super::sign::SignedRequest;
use super::{RESPONSE_READ_LIMIT, WebhooksShared};

/// Classe di un indirizzo di destinazione (§11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressClass {
    /// Mai raggiungibile, nemmeno con una rete aperta.
    Forbidden,
    /// Raggiungibile solo in una rete aperta per il tenant.
    Internal,
    /// Raggiungibile (con HTTPS).
    Public,
}

/// Rete interna aperta dalla piattaforma: per tutti i tenant (`tenants:
/// None`) o per quelli elencati.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenNetwork {
    pub network: Cidr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenants: Option<Vec<String>>,
}

/// Perché una destinazione non è ammessa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationError {
    /// Un indirizzo non è ammesso per il tenant (`blocked_address`).
    Blocked,
    /// `http://` verso un indirizzo che non è interno e aperto
    /// (`insecure_url`).
    Insecure,
}

/// Politica di destinazione iniettabile nello stato condiviso (§11.5). In
/// produzione è vuota; con `test-fixtures` (o nei test del crate) i test
/// ammettono il loopback, aggiungono una radice TLS di prova e risolvono i
/// nomi a mano.
#[derive(Clone, Default)]
pub struct DestinationPolicy {
    /// Il loopback conta come rete interna aperta per ogni tenant, anche per
    /// `http://`. Non apre gli altri indirizzi `forbidden`.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub allow_loopback: bool,
    /// Il loopback conta come indirizzo `internal`: ammesso solo in una rete
    /// aperta che lo contiene (`127.0.0.0/8` nei test). Serve a provare
    /// l'apertura e la chiusura delle reti con un destinatario locale.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub loopback_as_internal: bool,
    /// Radice (PEM) da fidare oltre al verificatore della piattaforma.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub extra_root_pem: Option<Arc<Vec<u8>>>,
    /// Risoluzione dei nomi a mano: `None` come risposta lascia il
    /// risolutore del sistema, un elenco vuoto vale «nome non risolto».
    #[cfg(any(test, feature = "test-fixtures"))]
    #[allow(clippy::type_complexity)]
    pub lookup: Option<Arc<dyn Fn(&str) -> Option<Vec<IpAddr>> + Send + Sync>>,
}

/// Client `reqwest` per (tenant, schema), costruiti alla prima richiesta.
#[derive(Clone, Default)]
pub struct ClientCache {
    pub(crate) clients: Arc<Mutex<HashMap<(String, bool), reqwest::Client>>>,
}

/// Coefficienti di una rete IPv4: base e lunghezza del prefisso.
type V4Net = (Ipv4Addr, u8);
/// Coefficienti di una rete IPv6: base e lunghezza del prefisso.
type V6Net = (Ipv6Addr, u8);

const V4_FORBIDDEN: &[V4Net] = &[
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(255, 255, 255, 255), 32),
];

const V4_INTERNAL: &[V4Net] = &[
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];

const V6_FORBIDDEN: &[V6Net] = &[
    (Ipv6Addr::UNSPECIFIED, 128),
    (Ipv6Addr::LOCALHOST, 128),
    (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
    // Teredo.
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32),
    // NAT64 locale (RFC 8215): traduce verso reti che non conosciamo.
    (Ipv6Addr::new(0x64, 0xff9b, 1, 0, 0, 0, 0, 0), 48),
];

const V6_INTERNAL: &[V6Net] = &[
    (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
    (Ipv6Addr::new(0xfec0, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64),
];

fn in_v4(ip: Ipv4Addr, nets: &[V4Net]) -> bool {
    nets.iter().any(|(base, prefix)| {
        let mask = u32::MAX.checked_shl(32 - u32::from(*prefix)).unwrap_or(0);
        u32::from(ip) & mask == u32::from(*base)
    })
}

fn in_v6(ip: Ipv6Addr, nets: &[V6Net]) -> bool {
    nets.iter().any(|(base, prefix)| {
        let mask = u128::MAX.checked_shl(128 - u32::from(*prefix)).unwrap_or(0);
        u128::from(ip) & mask == u128::from(*base)
    })
}

/// L'IPv4 contenuto in un IPv6 mappato (`::ffff:0:0/96`), tradotto SIIT
/// (`::ffff:0:0:0/96`), IPv4-compatibile (`::/96`, deprecato), NAT64
/// (`64:ff9b::/96`) o 6to4 (`2002::/16`).
pub(crate) fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let segments = ip.segments();
    let octets = ip.octets();
    if segments[..6] == [0; 6] {
        return Some(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ));
    }
    if segments[..6] == [0, 0, 0, 0, 0xffff, 0] || segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return Some(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ));
    }
    if segments[0] == 0x2002 {
        return Some(Ipv4Addr::new(octets[2], octets[3], octets[4], octets[5]));
    }
    None
}

/// Classe di un indirizzo (tabella del §11.1). Un IPv6 che contiene un IPv4
/// prende la classe dell'IPv4.
pub fn classify(ip: IpAddr) -> AddressClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => match embedded_v4(v6) {
            Some(v4) => classify_v4(v4),
            None if in_v6(v6, V6_FORBIDDEN) => AddressClass::Forbidden,
            None if in_v6(v6, V6_INTERNAL) => AddressClass::Internal,
            None => AddressClass::Public,
        },
    }
}

fn classify_v4(ip: Ipv4Addr) -> AddressClass {
    if in_v4(ip, V4_FORBIDDEN) {
        AddressClass::Forbidden
    } else if in_v4(ip, V4_INTERNAL) {
        AddressClass::Internal
    } else {
        AddressClass::Public
    }
}

/// Esito del controllo di un indirizzo per un tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    /// Non ammesso.
    Denied,
    /// Ammesso perché interno in una rete aperta (o loopback di prova):
    /// va bene anche in chiaro.
    OpenInternal,
    /// Pubblico: solo HTTPS.
    Public,
}

/// L'indirizzo (o l'IPv4 che contiene) sta in una rete aperta per `tenant`.
pub(crate) fn in_open_network(ip: IpAddr, tenant: &str, networks: &[OpenNetwork]) -> bool {
    let embedded = match ip {
        IpAddr::V6(v6) => embedded_v4(v6).map(IpAddr::V4),
        IpAddr::V4(_) => None,
    };
    networks.iter().any(|open| {
        open.tenants
            .as_ref()
            .is_none_or(|list| list.iter().any(|t| t == tenant))
            && (open.network.contains(ip) || embedded.is_some_and(|v4| open.network.contains(v4)))
    })
}

/// Il loopback secondo la politica dei test: `None` se la politica non lo
/// tocca (sempre in produzione).
fn test_loopback(
    ip: IpAddr,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> Option<Admission> {
    #[cfg(any(test, feature = "test-fixtures"))]
    {
        let loopback = match ip {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || embedded_v4(v6).is_some_and(|v4| v4.is_loopback())
            }
        };
        if !loopback {
            return None;
        }
        if policy.allow_loopback {
            return Some(Admission::OpenInternal);
        }
        if policy.loopback_as_internal {
            return Some(if in_open_network(ip, tenant, networks) {
                Admission::OpenInternal
            } else {
                Admission::Denied
            });
        }
        None
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    {
        let _ = (ip, tenant, networks, policy);
        None
    }
}

fn admission(
    ip: IpAddr,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> Admission {
    if let Some(admission) = test_loopback(ip, tenant, networks, policy) {
        return admission;
    }
    match classify(ip) {
        AddressClass::Forbidden => Admission::Denied,
        AddressClass::Internal if in_open_network(ip, tenant, networks) => Admission::OpenInternal,
        AddressClass::Internal => Admission::Denied,
        AddressClass::Public => Admission::Public,
    }
}

/// `ip` è una destinazione ammessa per `tenant`: `Public` sì, `Internal` solo
/// in una rete aperta per il tenant (o per tutti), `Forbidden` mai (salvo il
/// loopback della politica dei test).
pub fn admitted(
    ip: IpAddr,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> bool {
    admission(ip, tenant, networks, policy) != Admission::Denied
}

/// Controlla tutti gli indirizzi di una destinazione. Prima `Blocked` se anche
/// uno solo non è ammesso (nessun filtro silenzioso: una risposta mista è
/// sospetta; con nessun indirizzo non c'è dove connettersi), poi `Insecure`
/// se `!https` e un indirizzo non è interno e aperto.
pub fn check_addresses(
    addrs: &[IpAddr],
    https: bool,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> Result<(), DestinationError> {
    if addrs.is_empty() {
        return Err(DestinationError::Blocked);
    }
    let admissions: Vec<Admission> = addrs
        .iter()
        .map(|ip| admission(*ip, tenant, networks, policy))
        .collect();
    if admissions.contains(&Admission::Denied) {
        return Err(DestinationError::Blocked);
    }
    if !https && admissions.contains(&Admission::Public) {
        return Err(DestinationError::Insecure);
    }
    Ok(())
}

/// Origine di un URL (`schema://host[:porta]`): l'unica parte che finisce nei
/// log e nell'audit, mai credenziali, percorso, query né frammento.
pub fn origin(url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

impl fmt::Display for DestinationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blocked => f.write_str("destinazione non ammessa"),
            Self::Insecure => f.write_str("destinazione in chiaro non ammessa"),
        }
    }
}

impl StdError for DestinationError {}

/// Il sistema non ha risolto il nome.
#[derive(Debug, Clone, Copy)]
struct LookupFailed;

impl fmt::Display for LookupFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nome non risolto")
    }
}

impl StdError for LookupFailed {}

/// Risolutore di `reqwest` di un tenant: risolve col sistema (o con la
/// politica dei test), controlla **tutti** gli indirizzi con le reti aperte
/// del momento e restituisce solo quelli controllati: la connessione non può
/// andare altrove (nessun *rebinding*).
struct TenantResolver {
    shared: WebhooksShared,
    tenant: String,
    https: bool,
}

impl TenantResolver {
    async fn addresses(&self, host: &str) -> Result<Vec<IpAddr>, LookupFailed> {
        #[cfg(any(test, feature = "test-fixtures"))]
        if let Some(lookup) = &self.shared.policy().lookup
            && let Some(addrs) = lookup(host)
        {
            if addrs.is_empty() {
                return Err(LookupFailed);
            }
            return Ok(addrs);
        }
        let found = tokio::net::lookup_host((host, 0))
            .await
            .map_err(|_| LookupFailed)?;
        Ok(found.map(|addr| addr.ip()).collect())
    }
}

impl Resolve for TenantResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = TenantResolver {
            shared: self.shared.clone(),
            tenant: self.tenant.clone(),
            https: self.https,
        };
        Box::pin(async move {
            let ips = resolver.addresses(name.as_str()).await?;
            let networks = resolver.shared.networks();
            let policy = resolver.shared.policy();
            check_addresses(&ips, resolver.https, &resolver.tenant, &networks, &policy)?;
            let addrs: Addrs = Box::new(
                ips.into_iter()
                    .map(|ip| SocketAddr::new(ip, 0))
                    .collect::<Vec<_>>()
                    .into_iter(),
            );
            Ok(addrs)
        })
    }
}

fn build_client(
    shared: &WebhooksShared,
    tenant: &str,
    https: bool,
) -> Result<reqwest::Client, AttemptError> {
    let timings = shared.timings();
    let resolver = TenantResolver {
        shared: shared.clone(),
        tenant: tenant.to_string(),
        https,
    };
    let builder = reqwest::Client::builder()
        .dns_resolver(resolver)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(timings.connect)
        .timeout(timings.request)
        .pool_max_idle_per_host(2)
        .pool_idle_timeout(Duration::from_secs(30));
    #[cfg(any(test, feature = "test-fixtures"))]
    let builder = match &shared.policy().extra_root_pem {
        Some(pem) => {
            let root = reqwest::Certificate::from_pem(pem).map_err(|_| AttemptError::Internal)?;
            builder.tls_certs_merge([root])
        }
        None => builder,
    };
    // Il verificatore della piattaforma non si carica (nessuna radice di
    // sistema): per il destinatario è un errore di TLS.
    builder.build().map_err(|_| AttemptError::Tls)
}

impl ClientCache {
    /// Toglie tutti i client: i successivi si ricostruiscono alla prima
    /// richiesta, con un pool vuoto.
    pub fn clear(&self) {
        crate::util::lock_unpoisoned(&self.clients).clear();
    }

    /// Il client del tenant per lo schema dato (`https`), costruito alla
    /// prima richiesta: risolutore del tenant (reti aperte lette a ogni
    /// risoluzione), nessun redirect, nessun proxy, tempi di `WebhookTimings`,
    /// verificatore TLS della piattaforma (più la radice di prova della
    /// politica dei test). I tempi e le radici si leggono alla costruzione.
    pub fn client_for(
        &self,
        shared: &WebhooksShared,
        tenant: &str,
        https: bool,
    ) -> Result<reqwest::Client, AttemptError> {
        let mut clients = crate::util::lock_unpoisoned(&self.clients);
        let key = (tenant.to_string(), https);
        if let Some(client) = clients.get(&key) {
            return Ok(client.clone());
        }
        let client = build_client(shared, tenant, https)?;
        clients.insert(key, client.clone());
        Ok(client)
    }
}

/// Cerca nella catena degli errori (anche dentro `io::Error`) quello che ci
/// dice il motivo.
fn scan_chain(error: &(dyn StdError + 'static)) -> Option<AttemptError> {
    let mut current: Option<&(dyn StdError + 'static)> = Some(error);
    while let Some(err) = current {
        if let Some(found) = err.downcast_ref::<DestinationError>() {
            return Some(match found {
                DestinationError::Blocked => AttemptError::BlockedAddress,
                DestinationError::Insecure => AttemptError::InsecureUrl,
            });
        }
        if err.downcast_ref::<LookupFailed>().is_some() {
            return Some(AttemptError::Dns);
        }
        if err.downcast_ref::<rustls::Error>().is_some() {
            return Some(AttemptError::Tls);
        }
        if let Some(io) = err.downcast_ref::<std::io::Error>()
            && let Some(inner) = io.get_ref()
            && let Some(found) = scan_chain(inner)
        {
            return Some(found);
        }
        current = err.source();
    }
    None
}

/// Errore di `reqwest` → codice del tentativo; il testo della libreria resta
/// nel log a livello `debug` (senza URL) e non arriva mai ai clienti.
fn translate(error: reqwest::Error, origin: &str) -> AttemptError {
    let error = error.without_url();
    let code = scan_chain(&error).unwrap_or_else(|| {
        if error.is_timeout() {
            AttemptError::Timeout
        } else if error.is_redirect() {
            AttemptError::Redirect
        } else if error.is_connect() || error.is_request() {
            AttemptError::Connect
        } else {
            AttemptError::Internal
        }
    });
    // Il timeout di reqwest passa da un errore che non ha altra radice: ha
    // la precedenza su una causa generica di connessione.
    let code = if code == AttemptError::Connect && error.is_timeout() {
        AttemptError::Timeout
    } else {
        code
    };
    tracing::debug!(
        origin,
        code = code.code(),
        detail = error_chain(&error),
        "tentativo di webhook non riuscito"
    );
    code
}

fn error_chain(error: &(dyn StdError + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(next) = source {
        parts.push(next.to_string());
        source = next.source();
    }
    parts.join(": ")
}

/// Legge al più [`RESPONSE_READ_LIMIT`] byte del corpo e scarta il resto
/// (chiudendo la connessione).
async fn drain_limited(mut response: reqwest::Response) -> Result<(), reqwest::Error> {
    let mut read = 0usize;
    while read < RESPONSE_READ_LIMIT {
        match response.chunk().await? {
            Some(chunk) => read += chunk.len(),
            None => break,
        }
    }
    Ok(())
}

fn literal_ip(url: &reqwest::Url) -> Option<IpAddr> {
    let host = url.host_str()?;
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()
}

/// Un tentativo di consegna: controllo dell'IP letterale, client del tenant
/// (risolutore compreso), invio, stato e corpo (al più 4 KiB, scartato). Mai
/// un redirect, mai un proxy. L'esito porta solo codici nostri.
pub async fn deliver(
    shared: &WebhooksShared,
    tenant: &str,
    url: &reqwest::Url,
    request: &SignedRequest,
    body: &str,
) -> AttemptOutcome {
    let started = Instant::now();
    let failed = |error: AttemptError, status_code: Option<u16>| AttemptOutcome {
        duration: started.elapsed(),
        status_code,
        error: Some(error),
        retry_after: None,
    };
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return failed(AttemptError::InsecureUrl, None),
    };
    // Credenziali nell'URL: `reqwest` le manderebbe come `Authorization`.
    // La scrittura le rifiuta già; qui non si invia nulla.
    if !url.username().is_empty() || url.password().is_some() {
        return failed(AttemptError::Internal, None);
    }
    if let Some(ip) = literal_ip(url)
        && let Err(error) =
            check_addresses(&[ip], https, tenant, &shared.networks(), &shared.policy())
    {
        let code = match error {
            DestinationError::Blocked => AttemptError::BlockedAddress,
            DestinationError::Insecure => AttemptError::InsecureUrl,
        };
        return failed(code, None);
    }
    let client = match shared.clients().client_for(shared, tenant, https) {
        Ok(client) => client,
        Err(error) => return failed(error, None),
    };
    let origin = origin(url);
    let response = match client
        .post(url.clone())
        .headers(request.headers.clone())
        .body(body.to_string())
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => return failed(translate(error, &origin), None),
    };
    let status = response.status().as_u16();
    let retry_after = parse_retry_after(
        status,
        response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok()),
    );
    if let Err(error) = drain_limited(response).await {
        return failed(translate(error, &origin), Some(status));
    }
    let error = match status {
        200..=299 => None,
        300..=399 => Some(AttemptError::Redirect),
        _ => Some(AttemptError::HttpStatus),
    };
    AttemptOutcome {
        duration: started.elapsed(),
        status_code: Some(status),
        error,
        retry_after,
    }
}

/// Codice d'errore di un tentativo → codice d'errore di un passo (§8.4).
fn step_code(error: AttemptError) -> StepErrorCode {
    match error {
        AttemptError::Timeout => StepErrorCode::Timeout,
        AttemptError::Tls => StepErrorCode::Tls,
        AttemptError::BlockedAddress => StepErrorCode::Blocked,
        AttemptError::InsecureUrl => StepErrorCode::Insecure,
        AttemptError::Connect
        | AttemptError::Dns
        | AttemptError::Redirect
        | AttemptError::HttpStatus
        | AttemptError::Internal => StepErrorCode::Network,
    }
}

fn step_method(method: HttpMethod) -> reqwest::Method {
    match method {
        HttpMethod::Get => reqwest::Method::GET,
        HttpMethod::Head => reqwest::Method::HEAD,
        HttpMethod::Post => reqwest::Method::POST,
        HttpMethod::Put => reqwest::Method::PUT,
        HttpMethod::Patch => reqwest::Method::PATCH,
        HttpMethod::Delete => reqwest::Method::DELETE,
    }
}

/// Intestazioni della richiesta preparata. I valori sono marcati sensibili
/// (possono portare il segreto): `reqwest` e `hyper` non li mostrano.
fn step_headers(request: &PreparedRequest) -> Result<HeaderMap, StepErrorCode> {
    let mut headers = HeaderMap::new();
    for (name, value) in &request.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| StepErrorCode::Network)?;
        let mut value = HeaderValue::from_str(value).map_err(|_| StepErrorCode::Network)?;
        value.set_sensitive(true);
        headers.append(name, value);
    }
    if let Some(content_type) = &request.content_type
        && !headers.contains_key(CONTENT_TYPE)
    {
        let value = HeaderValue::from_str(content_type).map_err(|_| StepErrorCode::Network)?;
        headers.insert(CONTENT_TYPE, value);
    }
    Ok(headers)
}

/// Legge il corpo fino a [`MAX_RESPONSE_BYTES`]; oltre smette di leggere
/// (la connessione si chiude) e dà `too_large`.
async fn read_limited(
    mut response: reqwest::Response,
    origin: &str,
) -> Result<Vec<u8>, StepErrorCode> {
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                    return Err(StepErrorCode::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(body),
            Err(error) => return Err(step_code(translate(error, origin))),
        }
    }
}

/// La richiesta di un passo `http` degli attuatori (spec §12): gli stessi
/// controlli di [`deliver`] (IP letterale, client del tenant con il
/// risolutore che controlla tutti gli indirizzi a ogni connessione, reti
/// aperte del momento), mai un redirect né un proxy, `timeout` sull'intera
/// richiesta compresa la lettura, corpo al più 256 KiB. La richiesta si
/// legge per riferimento: i suoi campi non si spostano (il suo `Drop` li
/// azzera). Nessun valore della richiesta nei log: dell'URL solo l'origine,
/// e il testo di `reqwest` solo a `debug`.
///
/// Copie non azzerate (rischio residuo accettato): `reqwest::Url` (query con
/// il segreto in modo `query`), i `HeaderValue` di `http` (intestazione di
/// `auth`, marcate sensibili), il corpo copiato in `reqwest::Body` e i
/// buffer di `hyper` durante l'invio. Vivono quanto la richiesta e nessuna
/// finisce in un log o in un errore: le librerie non le azzerano alla
/// caduta.
///
/// L'origine nel log di `debug` di [`translate`] è statica: la compilazione
/// rifiuta variabili in schema, host e porta (`host_template_rejected`) e qui
/// si rifiutano credenziali nell'URL, quindi schema, host e porta vengono
/// solo dal testo salvato del passo, mai da un modello.
pub async fn send_step(
    shared: &WebhooksShared,
    tenant: &str,
    request: &PreparedRequest,
    timeout: Duration,
) -> Result<HttpReply, StepErrorCode> {
    let (status, _, body) = send_prepared(shared, tenant, request, timeout).await?;
    Ok(HttpReply { status, body })
}

/// Risposta a una richiesta di uno script (spec degli script, §15.1):
/// come [`HttpReply`] più le intestazioni, che lo script legge. Il server
/// le maschera prima di passarle allo script. `Debug` senza valori.
pub struct ScriptReply {
    pub status: u16,
    /// Nome in minuscolo e valore (byte non UTF-8 sostituiti).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for ScriptReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptReply")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("bytes", &self.body.len())
            .finish()
    }
}

/// La richiesta HTTP di uno script (spec degli script, §15.1, punto 4):
/// gli stessi controlli e limiti di [`send_step`] (IP letterale, client del
/// tenant con il risolutore che controlla tutti gli indirizzi, reti aperte,
/// nessun redirect né proxy, risposta al più 256 KiB), con le intestazioni
/// della risposta.
pub async fn send_script(
    shared: &WebhooksShared,
    tenant: &str,
    request: &PreparedRequest,
    timeout: Duration,
) -> Result<ScriptReply, StepErrorCode> {
    let (status, headers, body) = send_prepared(shared, tenant, request, timeout).await?;
    let headers = headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    Ok(ScriptReply {
        status,
        headers,
        body,
    })
}

/// Il corpo comune di [`send_step`] e [`send_script`].
async fn send_prepared(
    shared: &WebhooksShared,
    tenant: &str,
    request: &PreparedRequest,
    timeout: Duration,
) -> Result<(u16, HeaderMap, Vec<u8>), StepErrorCode> {
    let url = reqwest::Url::parse(&request.url).map_err(|_| StepErrorCode::Blocked)?;
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err(StepErrorCode::Blocked),
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err(StepErrorCode::Blocked);
    }
    if let Some(ip) = literal_ip(&url) {
        check_addresses(&[ip], https, tenant, &shared.networks(), &shared.policy()).map_err(
            |error| match error {
                DestinationError::Blocked => StepErrorCode::Blocked,
                DestinationError::Insecure => StepErrorCode::Insecure,
            },
        )?;
    }
    let client = shared
        .clients()
        .client_for(shared, tenant, https)
        .map_err(step_code)?;
    let origin = origin(&url);
    let mut builder = client
        .request(step_method(request.method), url)
        .headers(step_headers(request)?)
        .timeout(timeout);
    if let Some(body) = &request.body {
        builder = builder.body(body.clone());
    }
    let exchange = async {
        let response = builder
            .send()
            .await
            .map_err(|error| step_code(translate(error, &origin)))?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = read_limited(response, &origin).await?;
        Ok((status, headers, body))
    };
    tokio::time::timeout(timeout, exchange)
        .await
        .unwrap_or(Err(StepErrorCode::Timeout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::security::Cidr;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn net(cidr: &str, tenants: Option<&[&str]>) -> OpenNetwork {
        OpenNetwork {
            network: Cidr::parse(cidr).unwrap(),
            tenants: tenants.map(|list| list.iter().map(|t| (*t).to_string()).collect()),
        }
    }

    /// Una riga per ogni rete del §11.1: primo e ultimo indirizzo nella classe
    /// attesa, più un indirizzo pubblico per famiglia.
    #[test]
    fn classify_table() {
        use AddressClass::{Forbidden, Internal, Public};
        let rows: &[(&str, &str, AddressClass)] = &[
            ("0.0.0.0", "0.255.255.255", Forbidden),
            ("127.0.0.0", "127.255.255.255", Forbidden),
            ("169.254.0.0", "169.254.255.255", Forbidden),
            ("224.0.0.0", "239.255.255.255", Forbidden),
            ("255.255.255.255", "255.255.255.255", Forbidden),
            ("10.0.0.0", "10.255.255.255", Internal),
            ("172.16.0.0", "172.31.255.255", Internal),
            ("192.168.0.0", "192.168.255.255", Internal),
            ("100.64.0.0", "100.127.255.255", Internal),
            ("192.0.0.0", "192.0.0.255", Internal),
            ("192.0.2.0", "192.0.2.255", Internal),
            ("198.18.0.0", "198.19.255.255", Internal),
            ("198.51.100.0", "198.51.100.255", Internal),
            ("203.0.113.0", "203.0.113.255", Internal),
            ("240.0.0.0", "255.255.255.254", Internal),
            ("::", "::", Forbidden),
            ("::1", "::1", Forbidden),
            (
                "fe80::",
                "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Forbidden,
            ),
            (
                "ff00::",
                "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Forbidden,
            ),
            ("2001::", "2001:0:ffff:ffff:ffff:ffff:ffff:ffff", Forbidden),
            (
                "fc00::",
                "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Internal,
            ),
            (
                "fec0::",
                "feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Internal,
            ),
            (
                "2001:db8::",
                "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff",
                Internal,
            ),
            ("100::", "100::ffff:ffff:ffff:ffff", Internal),
            ("8.8.8.8", "8.8.8.8", Public),
            ("2606:4700::1111", "2606:4700::1111", Public),
        ];
        for (first, last, class) in rows {
            assert_eq!(classify(ip(first)), *class, "primo {first}");
            assert_eq!(classify(ip(last)), *class, "ultimo {last}");
        }
        // Appena fuori dai bordi.
        assert_eq!(classify(ip("9.255.255.255")), Public);
        assert_eq!(classify(ip("11.0.0.0")), Public);
        assert_eq!(classify(ip("172.15.255.255")), Public);
        assert_eq!(classify(ip("172.32.0.0")), Public);
        assert_eq!(classify(ip("100.63.255.255")), Public);
        assert_eq!(classify(ip("100.128.0.0")), Public);
        assert_eq!(classify(ip("198.17.255.255")), Public);
        assert_eq!(classify(ip("198.20.0.0")), Public);
        assert_eq!(classify(ip("2001:db9::")), Public);
        assert_eq!(classify(ip("100:0:0:1::")), Public);
    }

    #[test]
    fn mapped_addresses_take_ipv4_class() {
        use AddressClass::{Forbidden, Internal, Public};
        assert_eq!(classify(ip("::ffff:127.0.0.1")), Forbidden);
        assert_eq!(classify(ip("::ffff:10.0.0.1")), Internal);
        assert_eq!(classify(ip("::ffff:8.8.8.8")), Public);
        assert_eq!(classify(ip("::ffff:169.254.169.254")), Forbidden);
        assert_eq!(classify(ip("64:ff9b::808:808")), Public);
        assert_eq!(classify(ip("64:ff9b::7f00:1")), Forbidden);
        assert_eq!(classify(ip("64:ff9b::a00:1")), Internal);
        assert_eq!(classify(ip("2002:7f00:1::")), Forbidden);
        assert_eq!(classify(ip("2002:a00:1::")), Internal);
        assert_eq!(classify(ip("2002:808:808::")), Public);
    }

    /// IPv6 «IPv4-compatibile» (`::a.b.c.d`, deprecato): prende la classe
    /// dell'IPv4 contenuto (ruling T1-d).
    #[test]
    fn ipv4_compatible_addresses_take_ipv4_class() {
        use AddressClass::{Forbidden, Internal, Public};
        assert_eq!(classify(ip("::127.0.0.1")), Forbidden);
        assert_eq!(classify(ip("::169.254.169.254")), Forbidden);
        assert_eq!(classify(ip("::10.0.0.1")), Internal);
        assert_eq!(classify(ip("::8.8.8.8")), Public);
        // `::` e `::1` restano vietati (0.0.0.0 e 0.0.0.1 sono in 0.0.0.0/8).
        assert_eq!(classify(ip("::")), Forbidden);
        assert_eq!(classify(ip("::1")), Forbidden);
        let policy = DestinationPolicy::default();
        assert!(!admitted(ip("::127.0.0.1"), "acme", &[], &policy));
        assert!(!admitted(ip("::ffff:127.0.0.1"), "acme", &[], &policy));
        assert!(!admitted(ip("::10.0.0.1"), "acme", &[], &policy));
        assert!(admitted(
            ip("::10.0.0.1"),
            "acme",
            &[net("10.0.0.0/8", None)],
            &policy
        ));
    }

    /// NAT64 locale (`64:ff9b:1::/48`, RFC 8215) sempre vietato, anche con
    /// una rete aperta che conterrebbe l'IPv4 dentro; SIIT
    /// (`::ffff:0:a.b.c.d`) prende la classe dell'IPv4 contenuto (ruling
    /// T2-a).
    #[test]
    fn local_nat64_forbidden_and_siit_takes_ipv4_class() {
        use AddressClass::{Forbidden, Internal, Public};
        assert_eq!(classify(ip("64:ff9b:1::")), Forbidden);
        assert_eq!(classify(ip("64:ff9b:1::a00:1")), Forbidden);
        assert_eq!(
            classify(ip("64:ff9b:1:ffff:ffff:ffff:ffff:ffff")),
            Forbidden
        );
        // Il NAT64 ben noto resta come prima.
        assert_eq!(classify(ip("64:ff9b::808:808")), Public);
        assert_eq!(classify(ip("64:ff9b:2::")), Public);
        assert_eq!(classify(ip("::ffff:0:127.0.0.1")), Forbidden);
        assert_eq!(classify(ip("::ffff:0:169.254.169.254")), Forbidden);
        assert_eq!(classify(ip("::ffff:0:10.0.0.1")), Internal);
        assert_eq!(classify(ip("::ffff:0:8.8.8.8")), Public);
        let policy = DestinationPolicy::default();
        let open = [net("10.0.0.0/8", None)];
        assert!(!admitted(ip("64:ff9b:1::a00:1"), "acme", &open, &policy));
        assert!(!admitted(ip("::ffff:0:10.0.0.1"), "acme", &[], &policy));
        assert!(admitted(ip("::ffff:0:10.0.0.1"), "acme", &open, &policy));
        assert!(!admitted(ip("::ffff:0:127.0.0.1"), "acme", &open, &policy));
    }

    #[test]
    fn check_addresses_order() {
        let policy = DestinationPolicy::default();
        let open = [net("10.0.0.0/8", Some(&["acme"]))];
        let all = [net("192.168.0.0/16", None)];
        // Misto pubblico + loopback: mai.
        assert_eq!(
            check_addresses(
                &[ip("8.8.8.8"), ip("127.0.0.1")],
                true,
                "acme",
                &open,
                &policy
            ),
            Err(DestinationError::Blocked)
        );
        // Interno non aperto.
        assert_eq!(
            check_addresses(&[ip("10.1.2.3")], true, "acme", &[], &policy),
            Err(DestinationError::Blocked)
        );
        // Interno aperto per acme: anche in chiaro; per beta no.
        assert_eq!(
            check_addresses(&[ip("10.1.2.3")], false, "acme", &open, &policy),
            Ok(())
        );
        assert_eq!(
            check_addresses(&[ip("10.1.2.3")], false, "beta", &open, &policy),
            Err(DestinationError::Blocked)
        );
        // Rete senza elenco di tenant: aperta a tutti.
        assert_eq!(
            check_addresses(&[ip("192.168.1.9")], false, "beta", &all, &policy),
            Ok(())
        );
        // Pubblico in chiaro: Insecure; con HTTPS va.
        assert_eq!(
            check_addresses(&[ip("8.8.8.8")], false, "acme", &open, &policy),
            Err(DestinationError::Insecure)
        );
        assert_eq!(
            check_addresses(&[ip("8.8.8.8")], true, "acme", &open, &policy),
            Ok(())
        );
        // Misto pubblico + interno aperto: in chiaro non basta.
        assert_eq!(
            check_addresses(
                &[ip("10.0.0.1"), ip("8.8.8.8")],
                false,
                "acme",
                &open,
                &policy
            ),
            Err(DestinationError::Insecure)
        );
        // Un forbidden vince su ogni rete aperta e su Insecure.
        let everything = [net("0.0.0.0/0", None)];
        assert_eq!(
            check_addresses(&[ip("127.0.0.1")], false, "acme", &everything, &policy),
            Err(DestinationError::Blocked)
        );
        assert_eq!(
            check_addresses(&[ip("169.254.169.254")], true, "acme", &everything, &policy),
            Err(DestinationError::Blocked)
        );
        // Nessun indirizzo: nessuna connessione.
        assert_eq!(
            check_addresses(&[], true, "acme", &open, &policy),
            Err(DestinationError::Blocked)
        );
        // Un interno mappato segue le reti aperte dell'IPv4 contenuto.
        assert_eq!(
            check_addresses(&[ip("::ffff:10.1.2.3")], true, "acme", &open, &policy),
            Ok(())
        );
        assert!(admitted(ip("8.8.8.8"), "acme", &[], &policy));
        assert!(!admitted(ip("10.0.0.1"), "acme", &[], &policy));
        assert!(!admitted(ip("127.0.0.1"), "acme", &everything, &policy));
    }

    /// La politica dei test fa contare il loopback come rete interna aperta
    /// per ogni tenant (anche per `http://`); gli altri `forbidden` restano
    /// chiusi.
    #[test]
    fn test_policy_admits_loopback_only() {
        let policy = DestinationPolicy {
            allow_loopback: true,
            ..DestinationPolicy::default()
        };
        assert!(admitted(ip("127.0.0.1"), "acme", &[], &policy));
        assert!(admitted(ip("::1"), "beta", &[], &policy));
        assert!(admitted(ip("::ffff:127.0.0.1"), "beta", &[], &policy));
        assert_eq!(
            check_addresses(&[ip("127.0.0.1")], false, "acme", &[], &policy),
            Ok(())
        );
        assert!(!admitted(ip("169.254.169.254"), "acme", &[], &policy));
        assert!(!admitted(ip("0.0.0.0"), "acme", &[], &policy));
        assert!(!admitted(ip("10.0.0.1"), "acme", &[], &policy));
        // Il loopback non apre per sbaglio i pubblici in chiaro.
        assert_eq!(
            check_addresses(&[ip("8.8.8.8")], false, "acme", &[], &policy),
            Err(DestinationError::Insecure)
        );
    }

    #[test]
    fn test_policy_loopback_as_internal_needs_network() {
        let policy = DestinationPolicy {
            loopback_as_internal: true,
            ..DestinationPolicy::default()
        };
        let open = [net("127.0.0.0/8", Some(&["acme"]))];
        assert!(!admitted(ip("127.0.0.1"), "acme", &[], &policy));
        assert!(admitted(ip("127.0.0.1"), "acme", &open, &policy));
        assert!(!admitted(ip("127.0.0.1"), "beta", &open, &policy));
        assert_eq!(
            check_addresses(&[ip("127.0.0.1")], false, "acme", &open, &policy),
            Ok(())
        );
        // Gli altri `forbidden` restano chiusi.
        assert!(!admitted(ip("169.254.169.254"), "acme", &open, &policy));
    }

    #[test]
    fn origin_drops_path_and_query() {
        let url = reqwest::Url::parse("https://u:p@crm.example.com:8443/a/b?k=x#f").unwrap();
        assert_eq!(origin(&url), "https://crm.example.com:8443");
        let url = reqwest::Url::parse("http://crm.example.com/a?k=x").unwrap();
        assert_eq!(origin(&url), "http://crm.example.com");
        let url = reqwest::Url::parse("https://[2606:4700::1111]:444/x").unwrap();
        assert_eq!(origin(&url), "https://[2606:4700::1111]:444");
    }

    #[test]
    fn open_network_round_trips_through_serde() {
        let original = net("10.0.0.0/8", Some(&["acme", "beta"]));
        let bson = mongodb::bson::to_bson(&original).unwrap();
        let back: OpenNetwork = mongodb::bson::from_bson(bson).unwrap();
        assert_eq!(back, original);
    }
}
