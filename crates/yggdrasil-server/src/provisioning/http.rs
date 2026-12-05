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
//!    annotato, oltre 50 MAC per IP un evento), produttore diverso → 404;
//! 6. altrimenti 200 con il file del telefono e `last_fetch`.
//!
//! Il limitatore da 60 al minuto per IP e gli eventi `prov_scan` contano solo
//! le risposte negative (404/403): un file servito a un token e a un MAC
//! validi non è mai limitato né contato. Gli IP fidati non sono limitati.
//! Nei log il percorso è sempre [`masked_path`]: mai il token né il corpo.

use crate::proxy::{ClientAddr, ClientScheme};
use crate::security::ProvScanNote;
use crate::security::http_firewall;
use crate::security::runner::spawn_prov_scan;
use crate::tenant::AppState;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::net::IpAddr;
use std::time::Instant;
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, FetchScheme, FetchWrite, FilePart, GeneratedFile, LastFetch,
    LineAccount, Mac, PhoneOverrides, PhoneProfile, RequestedFile, clean_user_agent, effective,
    effective_settings, find_model, find_phone, generate, generate_common, is_valid_file_name,
    is_valid_token, note_unknown, parse_file_name, peek_settings, provisioning_url, record_fetch,
    record_refused,
};
use yggdrasil_telephony::security::{Cidr, Verdict, canonical_ip, verdict};
use yggdrasil_telephony::settings::get_settings;

/// Percorso della rotta pubblica.
pub const PROV_ROUTE: &str = "/_prov/{token}/{file}";

/// Porta SIP dei telefoni: fissa.
const SIP_PORT: u16 = 5060;

/// Corpo del 403 per lo schema HTTP rifiutato.
pub const PLAIN_HTTP_REFUSED: &str = "Provisioning solo in HTTPS";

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
}

enum Decision {
    Serve(GeneratedFile, Option<Fetch>),
    Refuse(Refusal),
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
            }
            response
        }
        Decision::Refuse(refusal) => refuse(&state, &asked, refusal).await,
        Decision::Failed => with_safe_headers(StatusCode::INTERNAL_SERVER_ERROR, Body::empty()),
    };
    tracing::debug!(
        "provisioning {} {masked} da {ip}",
        response.status().as_u16()
    );
    response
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
            if let Err(error) = record_refused(&db, &mac, &ip, DateTime::now()).await {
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
    match get_tenant(&state.mongo, &tenant).await {
        Ok(Some(document)) if document.status == TenantStatus::Active => {}
        Ok(_) => return Decision::Refuse(Refusal::not_found()),
        Err(error) => return failed(asked, error),
    }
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
    let timezone = match get_settings(&db).await {
        Ok(tenant_settings) => tenant_settings.timezone,
        Err(error) => return failed(asked, error),
    };

    match requested {
        // 8. File comune: basta il token.
        RequestedFile::Common { model } => {
            let common = CommonProfile {
                provisioning_url: url,
                settings: effective_settings(&timezone, &settings, &PhoneOverrides::default()),
                resync_min: settings.resync_min,
            };
            Decision::Serve(generate_common(model, &common), None)
        }
        // 9. File del telefono.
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
            if !candidates.contains(&phone.vendor) {
                return Decision::Refuse(Refusal::not_found());
            }
            // `<mac>-yggdrasil.cfg`: il file del telefono Poly arriva con il Task 11.
            if part == FilePart::PolyPhone {
                return Decision::Refuse(Refusal::not_found());
            }
            let Some(model) = find_model(phone.vendor, &phone.model) else {
                tracing::warn!(
                    "il telefono {} ha un modello fuori catalogo",
                    phone.mac.display()
                );
                return Decision::Refuse(Refusal::not_found());
            };
            // 10. Interno assente o non assegnato: file senza account.
            // Solo la linea 1 e nessun tasto: linee in più e tasti arrivano con il Task 11.
            let account = match &phone.extension {
                Some(number) => match find_extension(&db, number).await {
                    Ok(extension) => extension.map(|extension| LineAccount {
                        line: 1,
                        account: Account {
                            number: extension.number,
                            display_name: extension.display_name,
                            sip_username: extension.sip_username,
                            sip_password: extension.sip_password,
                        },
                        transport: phone.transport,
                    }),
                    Err(error) => return failed(asked, error),
                },
                None => None,
            };
            let profile = PhoneProfile {
                mac: phone.mac.clone(),
                model,
                accounts: account.into_iter().collect(),
                sip_host: effective.sip_host,
                sip_port: SIP_PORT,
                provisioning_url: url,
                settings: effective_settings(&timezone, &settings, &phone.overrides),
                resync_min: settings.resync_min,
                keys: None,
                expansion_modules: phone.expansion_modules,
            };
            let fetch = Fetch {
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
            Decision::Serve(generate(&profile), Some(fetch))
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
