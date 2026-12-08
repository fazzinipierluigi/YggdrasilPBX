//! Directory per i telefoni (pezzo 8): rotta `GET|HEAD
//! /_prov/{token}/dir/{mac}/{name}`, montata da [`super::http::router`]
//! dentro lo stesso strato di `ClientAddr` e firewall della configurazione,
//! la costruzione della risposta ([`respond`], anche per `<mac>-directory.xml`
//! di Poly sulla rotta principale) e il secchiello delle richieste per
//! telefono.
//!
//! Le decisioni sono quelle di [`super::fetch::decide_with`] (spec §9.2):
//! passi comuni con la configurazione, poi TFTP, directory o elenco spenti,
//! telefono assente, produttore, canale sicuro, costruzioni contemporanee
//! (503) e secchiello (429). Qui la query (`q`, `page`, `list`), il corpo, le
//! intestazioni (§9.3), `ETag` e 304 (§9.4), `last_directory` e
//! `last_personal` (§11). Nei log solo [`masked_path_dir`]: mai la query,
//! nomi, numeri o il token.

use super::ProvisioningShared;
use super::fetch::{Asked, Channel, decide_with};
use super::http::{answer, masked_path_dir};
use crate::proxy::{ClientAddr, ClientScheme};
use crate::tenant::AppState;
use axum::body::Body;
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use mongodb::Database;
use mongodb::bson::DateTime;
use sha2::Digest;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::OwnedSemaphorePermit;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::contacts::linked_user;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::directory::formats::{RenderCtx, render};
use yggdrasil_telephony::provisioning::directory::store::{
    build_lists, record_directory, record_personal,
};
use yggdrasil_telephony::provisioning::directory::{
    DirectoryFormat, DirectoryList, DirectoryQuery, DirectorySettings, JsonList, LastDirectory,
    LastPersonal, MAX_PAGE, PER_PHONE_PER_MIN, PHONE_BUCKET_CAP,
};
use yggdrasil_telephony::provisioning::{Mac, Phone, RequestedFile};
use yggdrasil_telephony::security::{Verdict, canonical_ip, verdict};

/// `Cache-Control` della directory: il telefono può riconvalidare con
/// l'`ETag` (spec §9.3).
pub const DIRECTORY_CACHE_CONTROL: &str = "private, no-cache";

/// Directory da costruire, dopo tutte le decisioni: il permesso di
/// costruzione resta preso fino alla fine del rendering.
pub struct DirectoryJob {
    pub db: Database,
    pub slug: String,
    pub phone: Phone,
    pub format: DirectoryFormat,
    pub query: DirectoryQuery,
    pub settings: DirectorySettings,
    /// Proprietario dei personali, già filtrato per canale e tenant.
    pub owner: Option<String>,
    /// Elenchi del profilo (menu Snom).
    pub lists: Vec<DirectoryList>,
    /// Paese del tenant per il numero da comporre.
    pub country: String,
    /// `{public_url}/_prov/{token}/dir/{mac}` con il token attuale.
    pub dir_url: String,
    pub permit: OwnedSemaphorePermit,
}

// Mai il token, la query o il proprietario nei log.
impl std::fmt::Debug for DirectoryJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryJob")
            .field("tenant", &self.slug)
            .field("mac", &self.phone.mac.display())
            .field("format", &self.format.log_name())
            .finish()
    }
}

/// Esegue `f` sul secchiello dei telefoni, senza mai attendere.
pub(crate) fn lock_bucket<T>(
    shared: &ProvisioningShared,
    f: impl FnOnce(&mut PhoneBucket) -> T,
) -> T {
    match shared.directory_bucket.lock() {
        Ok(mut bucket) => f(&mut bucket),
        Err(poisoned) => f(&mut poisoned.into_inner()),
    }
}

/// Elenchi della directory nel profilo del telefono e nel menu Snom (spec
/// §7.3, Ruling 11): quelli accesi dal tenant; «personali» solo se la linea
/// 1 è un interno non postazione legato a un utente esistente,
/// **indipendentemente dalla sua scelta** (accenderla o spegnerla non cambia
/// il file di configurazione).
pub async fn profile_lists(
    db: &Database,
    settings: &DirectorySettings,
    phone: &Phone,
) -> Result<Vec<DirectoryList>, TelephonyError> {
    let mut lists = Vec::with_capacity(3);
    for list in DirectoryList::ALL {
        if !settings.list_enabled(list) {
            continue;
        }
        if list == DirectoryList::Personali && !personal_line(db, phone).await? {
            continue;
        }
        lists.push(list);
    }
    Ok(lists)
}

/// La linea 1 può portare personali: interno esistente, non postazione,
/// legato a un utente che esiste.
async fn personal_line(db: &Database, phone: &Phone) -> Result<bool, TelephonyError> {
    let Some(number) = phone.extension.as_deref() else {
        return Ok(false);
    };
    let Some(extension) = find_extension(db, number).await? else {
        return Ok(false);
    };
    if extension.hot_desk {
        return Ok(false);
    }
    Ok(linked_user(db, number).await?.is_some())
}

/// Decodifica un valore della query: `+` è uno spazio, `%XX` il suo byte;
/// una sequenza `%` non valida resta com'è (il minibrowser Snom sostituisce
/// `__X__` con il testo grezzo, vincolo 6 del Task 1).
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok());
                match hex {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parametri della richiesta (spec §7.2): `q`, `page` da 0 a [`MAX_PAGE`],
/// `list` del JSON; gli altri ignorati. `None`: `page` o `list` non validi
/// (404 senza evento).
fn parse_query(raw: Option<&str>) -> Option<DirectoryQuery> {
    let mut query = DirectoryQuery::default();
    for pair in raw.unwrap_or_default().split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "q" => query.q = Some(decode(value)),
            "page" => {
                let page: u16 = decode(value).parse().ok()?;
                if page > MAX_PAGE {
                    return None;
                }
                query.page = page;
            }
            "list" => query.list = JsonList::parse(&decode(value))?,
            _ => {}
        }
    }
    Some(query)
}

/// MAC del percorso: 12 cifre esadecimali (maiuscole ammesse).
fn path_mac(text: &str) -> Option<Mac> {
    if text.len() == 12 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        Mac::parse(text).ok()
    } else {
        None
    }
}

/// Gestore della rotta `dir/{mac}/{name}`.
pub(crate) async fn serve(
    State(state): State<AppState>,
    method: Method,
    Path((token, mac, name)): Path<(String, String, String)>,
    RawQuery(raw): RawQuery,
    addr: Option<axum::Extension<ClientAddr>>,
    scheme: Option<axum::Extension<ClientScheme>>,
    headers: HeaderMap,
) -> Response {
    let masked = masked_path_dir(&mac, &name);
    let Some(axum::Extension(ClientAddr(ip))) = addr else {
        return super::http::empty_response(StatusCode::NOT_FOUND);
    };
    let ip = canonical_ip(ip);
    let channel = match scheme {
        Some(axum::Extension(ClientScheme::Https)) => Channel::Https,
        _ => Channel::Http,
    };
    let snapshot = state.security.snapshot();
    let banned = snapshot.web_bans.contains(&ip);
    let trusted = verdict(ip, &snapshot.networks, &[], banned) == Verdict::Trusted;
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let asked = Asked {
        ip,
        trusted,
        channel,
        token: &token,
        file: &name,
        user_agent,
    };
    let query = parse_query(raw.as_deref());
    let requested = match (path_mac(&mac), DirectoryFormat::parse(&name), &query) {
        (Some(mac), Some(format), Some(_)) => Some(RequestedFile::Directory { mac, format }),
        _ => None,
    };
    let query = query.unwrap_or_default();
    let decision = decide_with(&state, &asked, requested, &query).await;
    let response = answer(&state, &asked, decision, &masked, &method, &headers).await;
    tracing::debug!(
        "provisioning {} {masked} da {ip}",
        response.status().as_u16()
    );
    response
}

/// `ETag` forte: 16 cifre esadecimali del SHA-256 del corpo (spec §9.4).
fn etag_of(body: &[u8]) -> String {
    let digest = sha2::Sha256::digest(body);
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// `If-None-Match` comprende l'`ETag` (o `*`).
fn not_modified(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag == etag || tag == "*")
}

/// Intestazioni di una risposta della directory.
fn directory_headers(response: &mut Response, etag: &str) {
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(DIRECTORY_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(value) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, value);
    }
}

/// Costruisce la directory, risponde 200 o 304 e annota lo scaricamento.
pub(crate) async fn respond(
    asked: &Asked<'_>,
    job: DirectoryJob,
    headers: &HeaderMap,
    masked: &str,
) -> Response {
    let DirectoryJob {
        db,
        slug,
        phone,
        format,
        query,
        settings,
        owner,
        lists,
        country,
        dir_url,
        permit,
    } = job;
    let built = match build_lists(
        &db,
        &settings,
        &phone,
        owner.as_deref(),
        format,
        &query,
        &country,
    )
    .await
    {
        Ok(built) => built,
        Err(error) => {
            tracing::error!(
                "rubrica del telefono {} del tenant {slug} non costruita: {error}",
                phone.mac.display()
            );
            return super::http::empty_response(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let ctx = RenderCtx {
        dir_url,
        lists,
        query,
    };
    let file = render(format, &built, &ctx);
    drop(permit);
    let etag = etag_of(&file.body);
    let unchanged = not_modified(headers, &etag);

    let at = DateTime::now();
    let ip = asked.ip.to_string();
    let personal = u32::try_from(built.personal).unwrap_or(u32::MAX);
    let total = u32::try_from(built.entries.len()).unwrap_or(u32::MAX);
    let last = LastDirectory {
        at,
        ip: ip.clone(),
        format: format.log_name().to_string(),
        scheme: asked.channel.fetch_scheme(),
        entries: total.saturating_sub(personal),
        truncated: built.truncated,
        search: ctx.query.q.as_deref().is_some_and(|q| !q.trim().is_empty()),
        unchanged,
    };
    if let Err(error) = record_directory(&db, &phone.mac, &last).await {
        tracing::error!("scaricamento di {masked} non annotato sul telefono: {error}");
    }
    if personal > 0
        && let Some(user_id) = owner
    {
        let last = LastPersonal {
            at,
            ip,
            user_id,
            entries: personal,
        };
        if let Err(error) = record_personal(&db, &phone.mac, &last).await {
            tracing::error!("scaricamento di {masked} non annotato sul telefono: {error}");
        }
    }

    let mut response = if unchanged {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        response
    } else {
        let mut response = Response::new(Body::from(file.body));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(file.content_type),
        );
        response
    };
    directory_headers(&mut response, &etag);
    response
}

/// Richieste di directory per telefono (tenant, MAC) nel minuto in corso:
/// al massimo [`PER_PHONE_PER_MIN`], poi 429 senza evento (spec §9.5). Al
/// massimo [`PHONE_BUCKET_CAP`] telefoni: oltre, via quello con la finestra
/// più vecchia.
#[derive(Debug, Default)]
pub struct PhoneBucket {
    windows: HashMap<(String, Mac), (Instant, u32)>,
}

const WINDOW: Duration = Duration::from_secs(60);

impl PhoneBucket {
    /// Conta una richiesta; `Err` con l'attesa se il telefono ha finito le
    /// richieste del minuto.
    pub fn check(&mut self, tenant: &str, mac: &Mac, now: Instant) -> Result<(), Duration> {
        let key = (tenant.to_string(), mac.clone());
        if !self.windows.contains_key(&key)
            && self.windows.len() >= PHONE_BUCKET_CAP
            && let Some(oldest) = self
                .windows
                .iter()
                .min_by_key(|(_, (start, _))| *start)
                .map(|(key, _)| key.clone())
        {
            self.windows.remove(&oldest);
        }
        let (start, count) = self.windows.entry(key).or_insert((now, 0));
        if now.duration_since(*start) >= WINDOW {
            *start = now;
            *count = 0;
        }
        if *count >= PER_PHONE_PER_MIN {
            return Err(WINDOW.saturating_sub(now.duration_since(*start)));
        }
        *count += 1;
        Ok(())
    }

    /// Telefoni nel secchiello.
    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(text: &str) -> Mac {
        Mac::parse(text).unwrap()
    }

    #[test]
    fn bucket_limits_each_phone_per_minute() {
        let mut bucket = PhoneBucket::default();
        let start = Instant::now();
        let a = mac("805ec0aa1601");
        for _ in 0..PER_PHONE_PER_MIN {
            assert!(bucket.check("acme", &a, start).is_ok());
        }
        let wait = bucket.check("acme", &a, start).unwrap_err();
        assert!(wait > Duration::ZERO && wait <= WINDOW);
        // Un altro telefono e lo stesso MAC in un altro tenant non sono toccati.
        assert!(bucket.check("acme", &mac("805ec0aa1602"), start).is_ok());
        assert!(bucket.check("beta", &a, start).is_ok());
        // Il minuto dopo si riparte.
        assert!(bucket.check("acme", &a, start + WINDOW).is_ok());
    }

    #[test]
    fn bucket_is_capped() {
        let mut bucket = PhoneBucket::default();
        let start = Instant::now();
        for i in 0..PHONE_BUCKET_CAP {
            let m = mac(&format!("{i:012x}"));
            bucket
                .check("acme", &m, start + Duration::from_millis(i as u64))
                .unwrap();
        }
        assert_eq!(bucket.len(), PHONE_BUCKET_CAP);
        let late = start + Duration::from_secs(30);
        bucket.check("acme", &mac("ffffffffffff"), late).unwrap();
        assert_eq!(bucket.len(), PHONE_BUCKET_CAP);
        // Via il più vecchio (il primo).
        assert!(
            !bucket
                .windows
                .contains_key(&("acme".to_string(), mac("000000000000")))
        );
    }
}
