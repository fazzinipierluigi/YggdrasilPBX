//! Rotta pubblica `/_prov/{token}/{file}`: i telefoni scaricano qui la loro
//! configurazione, senza sessione. Autenticano la richiesta il token del
//! tenant e il MAC nell'inventario.
//!
//! Qui la traduzione della `Decision` in risposta HTTP; le decisioni stesse
//! (`decide`, comuni a HTTP e TFTP) stanno in [`super::fetch`].
//!
//! Ordine delle decisioni (spec §9, Ruling 2-4 del piano):
//! 1. schema `Http` senza permesso e IP fidato → 403, prima di guardare il
//!    token (un token arrivato in chiaro non si elabora);
//! 2. token o nome del file malformati → 404 (evento per il token);
//! 3. token sconosciuto → 404 ed evento;
//! 4. tenant non attivo, provisioning spento, IP fuori dalle reti del tenant,
//!    nome non riconosciuto → 404 senza evento;
//! 5. file comune → 200; file con MAC: telefono assente → 404 (sconosciuto
//!    annotato, oltre 50 MAC per IP un evento), produttore del telefono non
//!    fra i candidati del nome → 404 senza evento (nomi ambigui, §8.2);
//! 6. altrimenti 200 con il file del telefono e `last_fetch`: per un Poly
//!    `<mac>.cfg` è il master senza segreti e `<mac>-yggdrasil.cfg` il file
//!    con le registrazioni.
//!
//! 7. firmware `fw-<short_id>-…` (spec §9.3, Task 1 V5 e V8): voce assente
//!    o non effettiva per nessun modello del tenant → 404 senza evento; file
//!    assente dal disco → 404 e un `error` nel log; oltre i 16 scaricamenti
//!    insieme → 503 con `Retry-After: 120`, senza evento né limitatore;
//!    altrimenti 200 con il corpo intero in streaming (`Range` ignorato), il
//!    permesso tenuto dal corpo fino alla fine o alla chiusura del client;
//!    `HEAD` senza aprire il file né prendere il permesso;
//! 8. stato del firmware Snom `snom<modello>-firmware.htm`: 404 senza evento
//!    se il modello non ha un firmware effettivo;
//! 9. file con MAC con il file personalizzato del modello (spec §8.7): un
//!    errore del template serve il file generato, scrive un `warn` e
//!    `last_error`; un rendering riuscito toglie il `last_error` di quel
//!    telefono; il rendering occupato (tutti i permessi presi per 3 s, o il
//!    figlio che non parte) → 503 con `Retry-After: 5`, senza evento,
//!    limitatore né `last_error` (revisione finale, I3);
//! 10. configurazione cifrata mai in chiaro (SIP su TLS, spec §11): dopo
//!     aver costruito il profilo di un file con MAC (token, tenant, reti e
//!     telefono già controllati; vale per i due file Poly e con il file
//!     personalizzato), se lo schema è `Http` (passato per
//!     `allow_plain_http` e IP fidato) e una linea ha trasporto `tls` o SRTP
//!     → 403 [`SECURE_CONFIG_REFUSED`], `last_refused` con il motivo
//!     `secure_config_over_http` (`secure_config_over_tftp` per il TFTP) e un `warn` con tenant e MAC; nessun evento
//!     `prov_scan` e nessun limitatore (il telefono è noto). I file comuni e
//!     i firmware restano serviti in chiaro (nessuna password).
//!
//! 11. directory per i telefoni (pezzo 8): `dir/{mac}/{name}` e la
//!     directory Poly `<mac>-directory.xml` seguono gli stessi passi, poi
//!     quelli di [`super::directory`] (spec §9.2 del pezzo 8).
//!
//! Il limitatore da 60 al minuto per IP e gli eventi `prov_scan` contano solo
//! le risposte negative (404/403): un file servito a un token e a un MAC
//! validi non è mai limitato né contato. Gli IP fidati non sono limitati.
//! Nei log il percorso è sempre [`masked_path`]: mai il token né il corpo.

use crate::provisioning::fetch::{
    Asked, Channel, Decision, FirmwareFile, Refusal, apply_refusal, decide, record_secure_refused,
    record_served,
};
use crate::proxy::{ClientAddr, ClientScheme};
use crate::security::http_firewall;
use crate::tenant::AppState;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use futures::StreamExt;
use std::time::Instant;
use yggdrasil_telephony::provisioning::{FirmwareEntry, Vendor, is_valid_file_name};
use yggdrasil_telephony::security::{Verdict, canonical_ip, verdict};

/// Percorso della rotta pubblica.
pub const PROV_ROUTE: &str = "/_prov/{token}/{file}";

/// Percorso della directory per i telefoni (pezzo 8).
pub const DIR_ROUTE: &str = "/_prov/{token}/dir/{mac}/{name}";

/// Corpo del 403 per lo schema HTTP rifiutato.
pub const PLAIN_HTTP_REFUSED: &str = "Provisioning solo in HTTPS";

/// Corpo del 403 per il file di un telefono cifrato chiesto in HTTP in
/// chiaro (spec §11).
pub const SECURE_CONFIG_REFUSED: &str = "Configurazione cifrata: solo in HTTPS";

/// Secondi di `Retry-After` con tutti gli scaricamenti di firmware occupati.
pub const FIRMWARE_RETRY_AFTER: &str = "120";

/// Secondi di `Retry-After` con il rendering dei file personalizzati
/// occupato.
pub const RENDER_RETRY_AFTER: &str = "5";

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET|HEAD /_prov/{token}/{file}",
        reason: "provisioning dei telefoni: autenticato dal token del tenant e dal MAC nell'inventario",
    }
}

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET|HEAD /_prov/{token}/dir/{mac}/{name}",
        reason: "rubrica dei telefoni: autenticata dal token del tenant e dal MAC nell'inventario",
    }
}

/// Le rotte pubbliche (configurazione e directory), solo `GET` (`HEAD`
/// incluso da axum; gli altri metodi 405). Vanno dentro lo strato di
/// `ClientAddr` e del firewall.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(PROV_ROUTE, get(serve))
        .route(DIR_ROUTE, get(super::directory::serve))
        .with_state(state)
}

/// La rotta pubblica con il firewall HTTP, come la serve il listener HTTP di
/// `direct_tls` (`plain_app` di `run_with_plain`).
pub fn plain_app(state: AppState) -> Router {
    router(state.clone()).layer(middleware::from_fn_with_state(state, http_firewall))
}

/// Percorso da scrivere nei log: il token sempre mascherato, il nome del
/// file solo se valido (non contiene caratteri di controllo).
pub fn masked_path(file: &str) -> String {
    if is_valid_file_name(file) {
        format!("/_prov/***/{file}")
    } else {
        "/_prov/***/<nome non valido>".to_string()
    }
}

/// Percorso della directory da scrivere nei log: token mascherato, MAC
/// normalizzato e nome solo se validi, **mai la query** (`q` è testo
/// dell'utente).
pub fn masked_path_dir(mac: &str, name: &str) -> String {
    // 12 caratteri senza separatori: con questa lunghezza `Mac::parse`
    // accetta solo 12 cifre esadecimali.
    let mac = match yggdrasil_telephony::provisioning::Mac::parse(mac) {
        Ok(parsed) if mac.len() == 12 => parsed.as_str().to_string(),
        _ => "<mac non valido>".to_string(),
    };
    let name = if is_valid_file_name(name) {
        name
    } else {
        "<nome non valido>"
    };
    format!("/_prov/***/dir/{mac}/{name}")
}

/// Risposta senza corpo con le intestazioni sicure.
pub(crate) fn empty_response(status: StatusCode) -> Response {
    with_safe_headers(status, Body::empty())
}

fn with_safe_headers(status: StatusCode, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

pub(crate) fn text_response(status: StatusCode, text: &'static str) -> Response {
    let mut response = with_safe_headers(status, Body::from(text));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

/// Gestore della rotta.
async fn serve(
    State(state): State<AppState>,
    method: Method,
    Path((token, file)): Path<(String, String)>,
    addr: Option<axum::Extension<ClientAddr>>,
    scheme: Option<axum::Extension<ClientScheme>>,
    headers: HeaderMap,
) -> Response {
    let masked = masked_path(&file);
    // Senza `ClientAddr` il firewall avrebbe già rifiutato: per sicurezza,
    // un 404 senza altro.
    let Some(axum::Extension(ClientAddr(ip))) = addr else {
        return with_safe_headers(StatusCode::NOT_FOUND, Body::empty());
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
        file: &file,
        user_agent,
    };

    let decision = decide(&state, &asked).await;
    let response = answer(&state, &asked, decision, &masked, &method, &headers).await;
    tracing::debug!(
        "provisioning {} {masked} da {ip}",
        response.status().as_u16()
    );
    response
}

/// Traduce la decisione in risposta HTTP (rotta della configurazione e
/// della directory).
pub(crate) async fn answer(
    state: &AppState,
    asked: &Asked<'_>,
    decision: Decision,
    masked: &str,
    method: &Method,
    headers: &HeaderMap,
) -> Response {
    match decision {
        Decision::Serve(generated, fetch) => {
            let mut response = with_safe_headers(StatusCode::OK, Body::from(generated.body));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(generated.content_type),
            );
            if let Some(fetch) = fetch {
                record_served(&fetch, masked).await;
            }
            response
        }
        Decision::Directory(job) => super::directory::respond(asked, *job, headers, masked).await,
        Decision::Firmware(firmware) => {
            serve_firmware(state, asked, firmware, *method == Method::HEAD).await
        }
        Decision::Refuse(refusal) => refuse(state, asked, refusal).await,
        Decision::SecureRefused { db, mac } => {
            record_secure_refused(&db, &mac, asked).await;
            text_response(StatusCode::FORBIDDEN, SECURE_CONFIG_REFUSED)
        }
        Decision::Busy => {
            let mut response = with_safe_headers(StatusCode::SERVICE_UNAVAILABLE, Body::empty());
            response.headers_mut().insert(
                header::RETRY_AFTER,
                HeaderValue::from_static(RENDER_RETRY_AFTER),
            );
            response
        }
        Decision::Throttled(wait) => {
            let seconds = wait.as_secs_f64().ceil().max(1.0) as u64;
            let mut response = with_safe_headers(StatusCode::TOO_MANY_REQUESTS, Body::empty());
            if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            response
        }
        Decision::Failed => with_safe_headers(StatusCode::INTERNAL_SERVER_ERROR, Body::empty()),
    }
}

/// Nome del produttore come nel JSON (`yealink`).
fn vendor_name(vendor: Vendor) -> String {
    format!("{vendor:?}").to_lowercase()
}

/// File del firmware assente o illeggibile: 404 (contato dal limitatore)
/// e un `error` nel log, mai un 500 (spec §9.3, Review Focus 5).
async fn firmware_missing(
    state: &AppState,
    asked: &Asked<'_>,
    entry: &FirmwareEntry,
    error: &std::io::Error,
) -> Response {
    tracing::error!(
        "firmware {} {} (sha256:{}): file non leggibile nella libreria: {error}",
        vendor_name(entry.vendor),
        entry.version,
        entry.short_id
    );
    refuse(state, asked, Refusal::not_found()).await
}

/// Intestazioni del firmware (spec §9.3); `Range` ignorato, nessun
/// `Accept-Ranges` (Task 1, V8).
fn firmware_response(entry: &FirmwareEntry, len: u64, body: Body) -> Response {
    let mut response = with_safe_headers(StatusCode::OK, body);
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    if let Ok(etag) = HeaderValue::from_str(&format!("\"{}\"", entry.sha256)) {
        headers.insert(header::ETAG, etag);
    }
    response
}

/// Serve il firmware: `HEAD` legge solo la dimensione; `GET` prende un
/// permesso degli scaricamenti (altrimenti 503, senza evento né limitatore)
/// e lo lascia nel corpo, che lo rilascia alla fine o quando il client
/// chiude.
async fn serve_firmware(
    state: &AppState,
    asked: &Asked<'_>,
    firmware: FirmwareFile,
    head: bool,
) -> Response {
    let FirmwareFile { entry, path } = firmware;
    if head {
        return match tokio::fs::metadata(&path).await {
            Ok(meta) => firmware_response(&entry, meta.len(), Body::empty()),
            Err(error) => firmware_missing(state, asked, &entry, &error).await,
        };
    }
    let Ok(permit) = state.provisioning.downloads.clone().try_acquire_owned() else {
        let mut response = with_safe_headers(StatusCode::SERVICE_UNAVAILABLE, Body::empty());
        response.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from_static(FIRMWARE_RETRY_AFTER),
        );
        return response;
    };
    let opened = match tokio::fs::File::open(&path).await {
        Ok(file) => file.metadata().await.map(|meta| (file, meta.len())),
        Err(error) => Err(error),
    };
    let (file, len) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            drop(permit);
            return firmware_missing(state, asked, &entry, &error).await;
        }
    };
    tracing::info!(
        "firmware {} {} scaricato da {}",
        vendor_name(entry.vendor),
        entry.version,
        asked.ip
    );
    // Il permesso vive quanto lo stream: alla fine del corpo o alla
    // chiusura del client lo stream cade e il permesso torna.
    let stream = tokio_util::io::ReaderStream::new(file).map(move |chunk| {
        let _held = &permit;
        chunk
    });
    firmware_response(&entry, len, Body::from_stream(stream))
}

/// Risposta negativa: prima il limitatore (IP non fidati), poi gli effetti
/// e l'evento ([`apply_refusal`]). Una richiesta limitata (429) non scrive e
/// non è un evento.
async fn refuse(state: &AppState, asked: &Asked<'_>, refusal: Refusal) -> Response {
    let now = Instant::now();
    if !asked.trusted
        && let Err(wait) = state
            .provisioning
            .with_guard(|guard| guard.rate.check(asked.ip, now))
    {
        let seconds = wait.as_secs_f64().ceil().max(1.0) as u64;
        let mut response = with_safe_headers(StatusCode::TOO_MANY_REQUESTS, Body::empty());
        if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        return response;
    }

    let plain_http = refusal.plain_http;
    apply_refusal(state, asked, refusal).await;
    if plain_http {
        text_response(StatusCode::FORBIDDEN, PLAIN_HTTP_REFUSED)
    } else {
        with_safe_headers(StatusCode::NOT_FOUND, Body::empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_path_hides_the_token_and_bad_names() {
        assert_eq!(
            masked_path("805ec0aa1601.cfg"),
            "/_prov/***/805ec0aa1601.cfg"
        );
        assert_eq!(masked_path("a\nb"), "/_prov/***/<nome non valido>");
        assert_eq!(masked_path("../x"), "/_prov/***/<nome non valido>");
    }
}
