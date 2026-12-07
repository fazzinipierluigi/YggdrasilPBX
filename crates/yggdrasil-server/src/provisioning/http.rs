//! Rotta pubblica `/_prov/{token}/{file}`: i telefoni scaricano qui la loro
//! configurazione, senza sessione. Autenticano la richiesta il token del
//! tenant e il MAC nell'inventario.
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
//!     `secure_config_over_http` e un `warn` con tenant e MAC; nessun evento
//!     `prov_scan` e nessun limitatore (il telefono è noto). I file comuni e
//!     i firmware restano serviti in chiaro (nessuna password).
//!
//! Il limitatore da 60 al minuto per IP e gli eventi `prov_scan` contano solo
//! le risposte negative (404/403): un file servito a un token e a un MAC
//! validi non è mai limitato né contato. Gli IP fidati non sono limitati.
//! Nei log il percorso è sempre [`masked_path`]: mai il token né il corpo.

use crate::provisioning::profile::{
    FirmwareContext, PhoneFileError, TenantNames, build_profile, common_firmware, firmware_ref,
    note_template_failure, note_template_success, render_phone_file,
};
use crate::proxy::{ClientAddr, ClientScheme};
use crate::security::ProvScanNote;
use crate::security::http_firewall;
use crate::security::runner::spawn_prov_scan;
use crate::tenant::AppState;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use futures::StreamExt;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Instant;
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};
use yggdrasil_telephony::provisioning::file_templates::get_firmware_choices;
use yggdrasil_telephony::provisioning::firmware_store::{find_firmware_by_short_id, get_defaults};
use yggdrasil_telephony::provisioning::{
    CommonProfile, FetchScheme, FetchWrite, FilePart, FirmwareEntry, GeneratedFile, LastFetch, Mac,
    PhoneOverrides, RefusedReason, RequestedFile, Vendor, clean_user_agent, effective,
    effective_firmware, effective_settings, find_model, find_phone, firmware_path, generate_common,
    is_valid_file_name, is_valid_token, mark_secure_provisioned, models_of, note_unknown,
    parse_file_name, peek_settings, provisioning_url, record_fetch, record_refused, snom,
    template_id,
};
use yggdrasil_telephony::security::{Cidr, Verdict, canonical_ip, verdict};
use yggdrasil_telephony::settings::get_settings;

/// Percorso della rotta pubblica.
pub const PROV_ROUTE: &str = "/_prov/{token}/{file}";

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

/// La rotta pubblica, solo `GET` (`HEAD` incluso da axum; gli altri metodi
/// 405). Va dentro lo strato di `ClientAddr` e del firewall.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(PROV_ROUTE, get(serve))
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

/// Che cosa fare dopo una risposta negativa, se il limitatore la lascia
/// passare.
enum Effect {
    None,
    /// Richiesta da fuori le reti del tenant: si segna sul telefono (se c'è).
    Refused {
        db: Database,
        mac: Mac,
    },
    /// Telefono non in inventario: si annota, o oltre la soglia diventa un
    /// evento.
    Unknown {
        db: Database,
        mac: Mac,
        tenant: String,
    },
}

/// Risposta negativa (404 vuoto o 403 per lo schema).
struct Refusal {
    plain_http: bool,
    event: Option<ProvScanNote>,
    effect: Effect,
}

impl Refusal {
    fn not_found() -> Self {
        Self {
            plain_http: false,
            event: None,
            effect: Effect::None,
        }
    }

    fn event(note: ProvScanNote) -> Self {
        Self {
            event: Some(note),
            ..Self::not_found()
        }
    }

    fn effect(effect: Effect) -> Self {
        Self {
            effect,
            ..Self::not_found()
        }
    }
}

/// Scaricamento da annotare dopo un 200.
struct Fetch {
    db: Database,
    mac: Mac,
    last: LastFetch,
    /// Il file porta TLS o SRTP e il telefono non è ancora segnato
    /// (`secure_provisioned`): da allora riceve anche i valori di «spento».
    mark_secure: bool,
}

/// Firmware da servire: la voce e il file sul disco.
struct FirmwareFile {
    entry: FirmwareEntry,
    path: PathBuf,
}

enum Decision {
    Serve(GeneratedFile, Option<Fetch>),
    Firmware(FirmwareFile),
    Refuse(Refusal),
    /// File con MAC di un telefono con TLS o SRTP chiesto in HTTP in
    /// chiaro: 403, `last_refused` con il motivo, senza evento né
    /// limitatore.
    SecureRefused {
        db: Database,
        mac: Mac,
    },
    /// Rendering del file personalizzato occupato: 503 con
    /// `Retry-After: 5`, senza evento né limitatore.
    Busy,
    /// Errore del database: 500, dettagli nel log.
    Failed,
}

/// Dati della richiesta che servono alle decisioni.
struct Asked<'a> {
    ip: IpAddr,
    trusted: bool,
    scheme: ClientScheme,
    token: &'a str,
    file: &'a str,
    user_agent: &'a str,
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
    let scheme = scheme.map_or(ClientScheme::Http, |axum::Extension(scheme)| scheme);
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
        scheme,
        token: &token,
        file: &file,
        user_agent,
    };

    let response = match decide(&state, &asked).await {
        Decision::Serve(generated, fetch) => {
            let mut response = with_safe_headers(StatusCode::OK, Body::from(generated.body));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(generated.content_type),
            );
            if let Some(fetch) = fetch {
                note_fetch(&fetch, &masked).await;
                if fetch.mark_secure
                    && let Err(error) = mark_secure_provisioned(&fetch.db, &fetch.mac).await
                {
                    tracing::error!("file cifrato di {masked} non annotato sul telefono: {error}");
                }
            }
            response
        }
        Decision::Firmware(firmware) => {
            serve_firmware(&state, &asked, firmware, method == Method::HEAD).await
        }
        Decision::Refuse(refusal) => refuse(&state, &asked, refusal).await,
        Decision::SecureRefused { db, mac } => {
            let reason = Some(RefusedReason::SecureConfigOverHttp);
            let at = DateTime::now();
            if let Err(error) = record_refused(&db, &mac, &ip.to_string(), reason, at).await {
                tracing::error!("rifiuto di {masked} non annotato sul telefono: {error}");
            }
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
        Decision::Failed => with_safe_headers(StatusCode::INTERNAL_SERVER_ERROR, Body::empty()),
    };
    tracing::debug!(
        "provisioning {} {masked} da {ip}",
        response.status().as_u16()
    );
    response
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

/// Annota lo scaricamento e scrive nel log un cambio di IP del telefono.
async fn note_fetch(fetch: &Fetch, masked: &str) {
    match record_fetch(&fetch.db, &fetch.mac, &fetch.last).await {
        Ok(FetchWrite::Written {
            previous_ip: Some(old),
        }) if old != fetch.last.ip => {
            tracing::info!(
                "il telefono {} scarica la configurazione da un IP nuovo: {old} → {}",
                fetch.mac.display(),
                fetch.last.ip
            );
        }
        Ok(_) => {}
        Err(error) => {
            tracing::error!("scaricamento di {masked} non annotato sul telefono: {error}");
        }
    }
}

/// Risposta negativa: prima il limitatore (IP non fidati), poi gli effetti
/// e l'evento. Una richiesta limitata (429) non scrive e non è un evento.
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

    let mut event = refusal.event;
    match refusal.effect {
        Effect::None => {}
        Effect::Refused { db, mac } => {
            let ip = asked.ip.to_string();
            if let Err(error) = record_refused(&db, &mac, &ip, None, DateTime::now()).await {
                tracing::error!(
                    "rifiuto di {} non annotato sul telefono: {error}",
                    masked_path(asked.file)
                );
            }
        }
        Effect::Unknown { db, mac, tenant } => {
            let window = std::time::Duration::from_secs(
                u64::from(state.security.snapshot().settings.prov_scan.window_min) * 60,
            );
            let over = !asked.trusted
                && state
                    .provisioning
                    .with_guard(|guard| guard.unknown.over_threshold(asked.ip, &mac, now, window));
            if over {
                event = Some(ProvScanNote::UnknownMacs { tenant });
            } else if let Err(error) = note_unknown(
                &db,
                &mac,
                &asked.ip.to_string(),
                asked.file,
                asked.user_agent,
                DateTime::now(),
            )
            .await
            {
                tracing::error!(
                    "telefono sconosciuto di {} non annotato: {error}",
                    masked_path(asked.file)
                );
            }
        }
    }
    if let Some(note) = event {
        spawn_prov_scan(state, asked.ip, note);
    }
    if refusal.plain_http {
        text_response(StatusCode::FORBIDDEN, PLAIN_HTTP_REFUSED)
    } else {
        with_safe_headers(StatusCode::NOT_FOUND, Body::empty())
    }
}

/// Errore del database: nel log (senza token), 500 al telefono.
fn failed(asked: &Asked<'_>, error: impl std::fmt::Display) -> Decision {
    tracing::error!(
        "provisioning {}: errore del database: {error}",
        masked_path(asked.file)
    );
    Decision::Failed
}

/// `ip` sta in una delle reti (già validate al salvataggio; una rete
/// illeggibile non ammette nessuno).
fn inside(networks: &[String], ip: IpAddr) -> bool {
    networks
        .iter()
        .filter_map(|network| Cidr::parse(network).ok())
        .any(|network| network.contains(ip))
}

/// Le decisioni nell'ordine della spec, senza effetti: quelli delle risposte
/// negative li applica [`refuse`] dopo il limitatore.
async fn decide(state: &AppState, asked: &Asked<'_>) -> Decision {
    let platform = state.provisioning.platform();

    // 1. Schema: prima del token.
    if asked.scheme == ClientScheme::Http && !(platform.allow_plain_http && asked.trusted) {
        return Decision::Refuse(Refusal {
            plain_http: true,
            ..Refusal::not_found()
        });
    }

    // 2. Forma del token e del nome.
    if !is_valid_token(asked.token) {
        return Decision::Refuse(Refusal::event(ProvScanNote::InvalidToken));
    }
    if !is_valid_file_name(asked.file) {
        return Decision::Refuse(Refusal::not_found());
    }

    // 3. Indice dei token.
    let now = DateTime::now();
    let Some(slug) = state
        .provisioning
        .read_index(|index| index.lookup(asked.token, now).map(str::to_string))
    else {
        return Decision::Refuse(Refusal::event(ProvScanNote::UnknownToken));
    };

    // 4. Tenant attivo, letto a ogni richiesta (Ruling 3).
    let Ok(tenant) = TenantSlug::parse(&slug) else {
        return Decision::Refuse(Refusal::not_found());
    };
    let tenant_name = match get_tenant(&state.mongo, &tenant).await {
        Ok(Some(document)) if document.status == TenantStatus::Active => document.display_name,
        Ok(_) => return Decision::Refuse(Refusal::not_found()),
        Err(error) => return failed(asked, error),
    };
    let db = state.mongo.tenant(&tenant);
    let settings = match peek_settings(&db).await {
        Ok(Some(settings)) => settings,
        Ok(None) => return Decision::Refuse(Refusal::event(ProvScanNote::UnknownToken)),
        Err(error) => return failed(asked, error),
    };
    // L'indice può essere vecchio fino a 60 s: il token deve essere ancora
    // l'attuale o il precedente in grazia.
    let current = settings.token == asked.token;
    let previous = settings.previous_token.as_deref() == Some(asked.token)
        && settings.previous_until.is_some_and(|until| until > now);
    if !current && !previous {
        return Decision::Refuse(Refusal::event(ProvScanNote::UnknownToken));
    }

    // 5. Provisioning configurato dalla piattaforma.
    let Some(effective) = effective(&platform, &settings) else {
        return Decision::Refuse(Refusal::not_found());
    };

    let requested = parse_file_name(asked.file);

    // 6. Reti del tenant.
    if !settings.networks.is_empty() && !inside(&settings.networks, asked.ip) {
        return Decision::Refuse(match requested {
            Some(RequestedFile::MacFile { mac, .. }) => {
                Refusal::effect(Effect::Refused { db, mac })
            }
            _ => Refusal::not_found(),
        });
    }

    // 7. Nome riconosciuto.
    let Some(requested) = requested else {
        return Decision::Refuse(Refusal::not_found());
    };
    let url = provisioning_url(&effective.public_url, &settings.token);

    let control = state.mongo.control();
    match requested {
        // 8. Firmware: la voce, effettiva per almeno un modello del tenant.
        RequestedFile::Firmware { short_id } => {
            let entry = match find_firmware_by_short_id(&control, &short_id).await {
                Ok(Some(entry)) => entry,
                Ok(None) => return Decision::Refuse(Refusal::not_found()),
                Err(error) => return failed(asked, error),
            };
            let (choices, defaults) = match (
                get_firmware_choices(&db).await,
                get_defaults(&control).await,
            ) {
                (Ok(choices), Ok(defaults)) => (choices, defaults),
                (Err(error), _) | (_, Err(error)) => return failed(asked, error),
            };
            let library = std::slice::from_ref(&entry);
            let effective_somewhere = models_of(entry.vendor)
                .filter(|model| entry.models.iter().any(|m| m == model.model))
                .any(|model| {
                    let key = template_id(model.vendor, model.model);
                    effective_firmware(
                        model,
                        choices.choices.get(&key),
                        defaults.defaults.get(&key).map(String::as_str),
                        library,
                    )
                    .0
                    .is_some()
                });
            if !effective_somewhere {
                return Decision::Refuse(Refusal::not_found());
            }
            let Some(path) = firmware_path(&state.provisioning.firmware_dir, &entry.sha256) else {
                tracing::error!(
                    "firmware sha256:{}: SHA-256 non valido nella libreria",
                    entry.short_id
                );
                return Decision::Refuse(Refusal::not_found());
            };
            Decision::Firmware(FirmwareFile { entry, path })
        }
        // 9. Stato del firmware Snom: solo con un firmware effettivo.
        RequestedFile::FirmwareStatus { model } => {
            let firmware = match FirmwareContext::load(&control, &db).await {
                Ok(firmware) => firmware,
                Err(error) => return failed(asked, error),
            };
            match firmware.effective(model).0 {
                Some(entry) => Decision::Serve(
                    snom::firmware_status_file(model, &firmware_ref(entry, &url)),
                    None,
                ),
                None => Decision::Refuse(Refusal::not_found()),
            }
        }
        // 10. File comune: basta il token.
        RequestedFile::Common { model } => {
            let timezone = match get_settings(&db).await {
                Ok(tenant_settings) => tenant_settings.timezone,
                Err(error) => return failed(asked, error),
            };
            let firmware = match FirmwareContext::load(&control, &db).await {
                Ok(firmware) => common_firmware(&firmware, model, &url),
                Err(error) => return failed(asked, error),
            };
            let common = CommonProfile {
                provisioning_url: url,
                settings: effective_settings(&timezone, &settings, &PhoneOverrides::default()),
                resync_min: settings.resync_min,
                firmware,
            };
            Decision::Serve(generate_common(model, &common), None)
        }
        // 11. File del telefono.
        RequestedFile::MacFile {
            candidates,
            part,
            mac,
        } => {
            let phone = match find_phone(&db, &mac).await {
                Ok(Some(phone)) => phone,
                Ok(None) => {
                    return Decision::Refuse(Refusal::effect(Effect::Unknown {
                        db,
                        mac,
                        tenant: slug,
                    }));
                }
                Err(error) => return failed(asked, error),
            };
            // Il nome deve essere uno di quelli che il produttore del
            // telefono chiede: il file nel formato sbagliato non esce mai.
            if !candidates.contains(&phone.vendor) {
                return Decision::Refuse(Refusal::not_found());
            }
            let Some(model) = find_model(phone.vendor, &phone.model) else {
                tracing::warn!(
                    "il telefono {} ha un modello fuori catalogo",
                    phone.mac.display()
                );
                return Decision::Refuse(Refusal::not_found());
            };
            if part == FilePart::PolyPhone && phone.vendor != Vendor::Poly {
                return Decision::Refuse(Refusal::not_found());
            }
            // 12. Linee, tasti, impostazioni e firmware; un interno assente
            // lascia la sua linea senza account, un tasto orfano si salta.
            let firmware = match FirmwareContext::load(&control, &db).await {
                Ok(firmware) => firmware,
                Err(error) => return failed(asked, error),
            };
            let built = match build_profile(
                &db,
                &firmware,
                &phone,
                model,
                &effective.sip_host,
                url,
                &settings,
            )
            .await
            {
                Ok(built) => built,
                Err(error) => return failed(asked, error),
            };
            // 13. Configurazione cifrata: mai in HTTP in chiaro (spec §11),
            // prima del file personalizzato, che non può togliere TLS o
            // SRTP dal profilo.
            if asked.scheme == ClientScheme::Http && built.profile.needs_secure_channel() {
                tracing::warn!(
                    "configurazione cifrata del telefono {} del tenant {slug} chiesta in HTTP \
                     in chiaro da {}: 403",
                    phone.mac.display(),
                    asked.ip
                );
                return Decision::SecureRefused { db, mac: phone.mac };
            }
            // 14. File personalizzato; con un errore il file generato.
            let names = TenantNames {
                slug: &slug,
                name: &tenant_name,
            };
            let rendered =
                match render_phone_file(&state.provisioning, &db, &built, part, names).await {
                    Ok(rendered) => rendered,
                    // Rendering occupato: non è colpa del template, il
                    // telefono riprova (mai il file generato al posto del
                    // personalizzato, nessun `last_error`).
                    Err(PhoneFileError::Busy) => {
                        tracing::info!(
                            "rendering del file personalizzato occupato per il telefono {} \
                             del tenant {slug}: 503",
                            phone.mac.display()
                        );
                        return Decision::Busy;
                    }
                    Err(PhoneFileError::Store(error)) => return failed(asked, error),
                };
            match (&rendered.template, &rendered.error) {
                (Some(template), Some(error)) => {
                    note_template_failure(&db, &slug, &built.profile, template, error).await;
                }
                (Some(template), None) => {
                    note_template_success(&db, &built.profile, template).await;
                }
                (None, _) => {}
            }
            let generated = rendered.file;
            let fetch = Fetch {
                mark_secure: built.profile.needs_secure_channel() && !phone.secure_provisioned,
                db,
                mac: phone.mac,
                last: LastFetch {
                    at: now,
                    ip: asked.ip.to_string(),
                    file: asked.file.to_string(),
                    user_agent: clean_user_agent(asked.user_agent),
                    scheme: match asked.scheme {
                        ClientScheme::Http => FetchScheme::Http,
                        ClientScheme::Https => FetchScheme::Https,
                    },
                },
            };
            Decision::Serve(generated, Some(fetch))
        }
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
