//! Ricerca del nome del chiamante per il dialplan (spec §9). Il servizio
//! apre un listener HTTP solo su `127.0.0.1` (porta scelta dal sistema), con
//! un router a sé e un'unica rotta, `GET /cnam/{slug}?n=…&c=…&d=…`, che la
//! subroutine `tenant-{slug}-cnam` chiama con `CURL()`
//! (`yggdrasil_telephony::config_gen_contacts`).
//!
//! - La chiave sta solo nell'intestazione `X-Ygg-Key`: `func_curl` scrive
//!   l'URL nel `WARNING` di Asterisk a ogni errore, quindi una chiave nel
//!   percorso o nella query è rifiutata anche se l'intestazione è giusta.
//!   Chiave sbagliata o assente: 403 a corpo vuoto, mai un log sopra
//!   `debug`.
//! - La risposta è sempre 200 `text/plain; charset=utf-8` con
//!   `Content-Length` e il corpo in una sola scrittura (un corpo parziale
//!   allo scadere di `httptimeout` diventerebbe il nome): il nome già
//!   ripulito da `dialplan_safe_name`, oppure vuota. Mai un nome in un URL.
//! - Tempo massimo lato server [`LOOKUP_TIMEOUT`], contro 1 s di
//!   `httptimeout` della subroutine.
//! - Il log non porta mai numeri, nomi né la chiave.
//! - Con `d=extension:N` cerca prima nei contatti personali dell'utente
//!   legato a `N` (pezzo 7, spec §7.1 e §7.2): utente esistente, scelta
//!   personale attiva, poi `ContactStore::personal`; altrimenti la rubrica
//!   condivisa. Ogni altra destinazione usa solo la condivisa (spec §7.5).
//!   La risposta non dice da quale fonte arriva il nome; il log non porta
//!   mai l'utente né il contatto.
//!
//! Indirizzo e chiave arrivano ad Asterisk come variabili globali
//! (`YGG_LOOKUP_KEY` e poi `YGG_LOOKUP`, spec §9.3) scritte via ARI
//! all'avvio, a ogni connessione di ARI (il passaggio di
//! `AppState::active_calls` da `Unavailable` a `Known`, pubblicato da
//! `yggdrasil_ari::run_events` dopo l'istantanea di ogni sessione) e ogni
//! [`GLOBALS_INTERVAL`].

use crate::tenant::AppState;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use mongodb::bson::DateTime;
use serde::Deserialize;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use yggdrasil_ari::{ActiveCalls, AriClient};
use yggdrasil_db::{MongoContext, TenantSlug, TenantStatus, get_tenant};
use yggdrasil_telephony::contacts::{
    CallerNameMode, ContactStore, caller_label, dialplan_safe_name, linked_user,
    load_contacts_settings, load_personal_settings, lookup_keys,
};
use yggdrasil_telephony::route::{Destination, DestinationKind, validate_destination};
use yggdrasil_telephony::settings::get_settings;

/// Intestazione con la chiave del listener.
pub const KEY_HEADER: &str = "X-Ygg-Key";
/// Tempo massimo di una ricerca lato server: oltre, risposta vuota.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_millis(500);
/// Ogni quanto si riscrivono le variabili globali di Asterisk.
pub const GLOBALS_INTERVAL: Duration = Duration::from_secs(30);
/// Variabile globale con la chiave (scritta per prima).
pub const KEY_VARIABLE: &str = "YGG_LOOKUP_KEY";
/// Variabile globale con l'indirizzo, `http://127.0.0.1:<porta>`.
pub const ADDRESS_VARIABLE: &str = "YGG_LOOKUP";

/// Stato del listener interno, dentro `AppState`: indirizzo (assente finché
/// non è aperto), chiave dell'intestazione `X-Ygg-Key` e contatori.
pub struct LookupShared {
    /// Indirizzo del listener su `127.0.0.1`; `None` se non è aperto.
    pub addr: Mutex<Option<SocketAddr>>,
    /// Chiave generata all'avvio, solo in memoria e mai nei log.
    pub key: String,
    pub hits: AtomicU64,
    /// Nomi trovati nei contatti personali (anche contati in `hits`).
    pub personal_hits: AtomicU64,
    pub misses: AtomicU64,
    pub refused: AtomicU64,
    pub errors: AtomicU64,
    pub last_hit: Mutex<Option<DateTime>>,
}

impl LookupShared {
    /// Stato nuovo con una chiave casuale di 32 byte in esadecimale.
    pub fn new() -> Self {
        let key = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        Self {
            addr: Mutex::new(None),
            key,
            hits: AtomicU64::new(0),
            personal_hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            last_hit: Mutex::new(None),
        }
    }

    fn set_addr(&self, addr: Option<SocketAddr>) {
        *crate::util::lock_unpoisoned(&self.addr) = addr;
    }
}

impl Default for LookupShared {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LookupShared {
    /// Senza la chiave.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LookupShared")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

/// Apre il listener interno su `127.0.0.1:0`, pubblica l'indirizzo in
/// `AppState::contacts_lookup`, scrive le variabili globali e serve fino a
/// `shutdown`. Se il listener non si apre lo dice nel log e ritorna: le
/// chiamate tengono il nome del provider.
pub async fn run(state: AppState, shutdown: tokio_util::sync::CancellationToken) {
    let listener = match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(
                "rubrica: listener del nome del chiamante non aperto ({error}); nessun nome dalla rubrica"
            );
            return;
        }
    };
    let addr = match listener.local_addr() {
        Ok(addr) => addr,
        Err(error) => {
            tracing::error!(
                "rubrica: indirizzo del listener del nome del chiamante non letto ({error})"
            );
            return;
        }
    };
    state.contacts_lookup.set_addr(Some(addr));
    tracing::info!("rubrica: listener del nome del chiamante su {addr}");
    let globals = tokio::spawn(write_globals(state.clone(), addr, shutdown.clone()));
    let served = axum::serve(listener, router(state.clone()))
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await;
    if let Err(error) = served {
        tracing::error!("rubrica: listener del nome del chiamante fermo ({error})");
    }
    globals.abort();
    state.contacts_lookup.set_addr(None);
}

/// Router del listener: solo `GET /cnam/{slug}`; il resto è 404 o 405 a
/// corpo vuoto.
fn router(state: AppState) -> Router {
    Router::new()
        .route("/cnam/{slug}", get(cnam))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(state)
}

/// Parametri della ricerca, già decodificati: numero, nome attuale e
/// destinazione del ramo (`<tipo>:<numero>`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CnamQuery {
    n: String,
    c: String,
    d: String,
}

async fn cnam(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let shared = &state.contacts_lookup;
    let query_text = uri.query().unwrap_or_default();
    let header_ok = headers
        .get(KEY_HEADER)
        .is_some_and(|value| same_key(value.as_bytes(), shared.key.as_bytes()));
    // La chiave nel percorso o nella query finirebbe nei log di Asterisk:
    // rifiutata anche con l'intestazione giusta.
    let leaked = slug.contains(&shared.key) || query_text.contains(&shared.key);
    if !header_ok || leaked {
        shared.refused.fetch_add(1, Ordering::Relaxed);
        tracing::debug!("rubrica: richiesta del nome del chiamante rifiutata");
        return StatusCode::FORBIDDEN.into_response();
    }
    let query = axum::extract::Query::<CnamQuery>::try_from_uri(&uri)
        .map(|query| query.0)
        .unwrap_or_default();
    let found = tokio::time::timeout(
        LOOKUP_TIMEOUT,
        resolve(&state.mongo, &slug, &query.n, &query.c, &query.d),
    )
    .await;
    let name = match found {
        Ok(Ok(Some(Found { name, source }))) => {
            shared.hits.fetch_add(1, Ordering::Relaxed);
            if source == Source::Personal {
                shared.personal_hits.fetch_add(1, Ordering::Relaxed);
            }
            *crate::util::lock_unpoisoned(&shared.last_hit) = Some(DateTime::now());
            name
        }
        Ok(Ok(None)) => {
            shared.misses.fetch_add(1, Ordering::Relaxed);
            String::new()
        }
        Ok(Err(Failed)) | Err(_) => {
            shared.errors.fetch_add(1, Ordering::Relaxed);
            // Lo slug qui è già valido (vedi `resolve`).
            tracing::warn!(
                "rubrica: ricerca del nome del chiamante non riuscita per il tenant {} (database o tempo scaduto)",
                slug.escape_debug()
            );
            String::new()
        }
    };
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], name).into_response()
}

/// Confronto della chiave senza uscire al primo byte diverso.
fn same_key(given: &[u8], key: &[u8]) -> bool {
    given.len() == key.len()
        && given
            .iter()
            .zip(key)
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// Errore del database durante una ricerca (il dettaglio non va nel log).
struct Failed;

/// Da dove arriva il nome trovato.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Personal,
    Shared,
}

/// Nome trovato, già ripulito, con la sua fonte.
struct Found {
    name: String,
    source: Source,
}

/// Nome da mostrare, già ripulito; `None` per ogni caso «nessun nome»
/// (destinazione malformata, slug non valido, tenant non attivo o
/// inesistente, `mai`, `se_manca` con un nome del provider, numero senza
/// cifre, nessun contatto).
async fn resolve(
    mongo: &MongoContext,
    slug: &str,
    number: &str,
    current_name: &str,
    destination: &str,
) -> Result<Option<Found>, Failed> {
    if !destination_is_valid(destination) {
        return Ok(None);
    }
    let Ok(slug) = TenantSlug::parse(slug) else {
        return Ok(None);
    };
    let tenant = get_tenant(mongo, &slug).await.map_err(|_| Failed)?;
    if !tenant.is_some_and(|tenant| tenant.status == TenantStatus::Active) {
        return Ok(None);
    }
    let db = mongo.tenant(&slug);
    let settings = load_contacts_settings(&db).await.map_err(|_| Failed)?;
    match settings.caller_name {
        CallerNameMode::Mai => return Ok(None),
        CallerNameMode::SeManca if !provider_name_missing(current_name, number) => {
            return Ok(None);
        }
        CallerNameMode::SeManca | CallerNameMode::Sempre => {}
    }
    let country = get_settings(&db).await.map_err(|_| Failed)?.default_country;
    let keys = lookup_keys(number, &country);
    if keys.is_empty() {
        return Ok(None);
    }
    if let Some(extension) = destination.strip_prefix("extension:")
        && let Some(name) = personal_name(&db, extension, &keys).await?
    {
        return Ok(Some(Found {
            name,
            source: Source::Personal,
        }));
    }
    let matches = ContactStore::shared(&db)
        .find_by_keys(&keys)
        .await
        .map_err(|_| Failed)?;
    Ok(caller_label(&matches)
        .and_then(|label| dialplan_safe_name(&label))
        .map(|name| Found {
            name,
            source: Source::Shared,
        }))
}

/// Nome dai contatti personali dell'utente legato all'interno `extension`
/// (spec §7.2): solo se l'utente esiste e la sua scelta è attiva. Fra più
/// contatti con lo stesso numero vale la regola dei duplicati, dentro i soli
/// contatti dell'utente.
async fn personal_name(
    db: &mongodb::Database,
    extension: &str,
    keys: &[String],
) -> Result<Option<String>, Failed> {
    let Some(user_id) = linked_user(db, extension).await.map_err(|_| Failed)? else {
        return Ok(None);
    };
    if !load_personal_settings(db, &user_id)
        .await
        .map_err(|_| Failed)?
        .caller_name
    {
        return Ok(None);
    }
    let matches = ContactStore::personal(db, &user_id)
        .find_by_keys(keys)
        .await
        .map_err(|_| Failed)?;
    Ok(caller_label(&matches).and_then(|label| dialplan_safe_name(&label)))
}

/// `d` vuoto, oppure `<tipo>:<numero>` con un tipo di destinazione e un
/// numero che il generatore accetterebbe.
fn destination_is_valid(destination: &str) -> bool {
    if destination.is_empty() {
        return true;
    }
    let Some((kind, number)) = destination.split_once(':') else {
        return false;
    };
    let Ok(kind) =
        serde_json::from_value::<DestinationKind>(serde_json::Value::String(kind.to_string()))
    else {
        return false;
    };
    validate_destination(&Destination::new(kind, number)).is_ok()
}

/// Il provider non manda un nome (spec §6.4): vuoto, `anonymous` o
/// `unknown` (senza badare alle maiuscole), oppure solo il numero (stesse
/// cifre, nessuna lettera).
fn provider_name_missing(name: &str, number: &str) -> bool {
    let name = name.trim();
    if name.is_empty()
        || name.eq_ignore_ascii_case("anonymous")
        || name.eq_ignore_ascii_case("unknown")
    {
        return true;
    }
    let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    let name_digits = digits(name);
    !name_digits.is_empty()
        && !name.chars().any(char::is_alphabetic)
        && name_digits == digits(number)
}

/// Scrive le variabili globali all'avvio, a ogni nuova connessione di ARI
/// e ogni [`GLOBALS_INTERVAL`], fino a `shutdown`. Senza client ARI
/// (modalità setup, test) non fa nulla.
async fn write_globals(
    state: AppState,
    addr: SocketAddr,
    shutdown: tokio_util::sync::CancellationToken,
) {
    let Some(ari) = state.ari.clone() else {
        return;
    };
    let address = format!("http://{addr}");
    let mut calls = state.active_calls.clone();
    let mut connected = matches!(*calls.borrow_and_update(), ActiveCalls::Known(_));
    let mut calls_open = true;
    // Il primo tick è immediato: la scrittura dell'avvio.
    let mut tick = tokio::time::interval(GLOBALS_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = tick.tick() => {}
            changed = calls.changed(), if calls_open => {
                if changed.is_err() {
                    // Nessuno pubblica più le chiamate: resta il timer.
                    calls_open = false;
                    continue;
                }
                let now = matches!(*calls.borrow_and_update(), ActiveCalls::Known(_));
                let reconnected = now && !connected;
                connected = now;
                if !reconnected {
                    continue;
                }
            }
        }
        publish_globals(&ari, &state.contacts_lookup.key, &address).await;
    }
}

/// Prima la chiave, poi l'indirizzo: una chiamata non trova mai l'indirizzo
/// senza la chiave. Se la chiave non si scrive, l'indirizzo non si tocca.
/// Gli errori vanno nel log senza l'URL (la query porta la chiave).
async fn publish_globals(ari: &AriClient, key: &str, address: &str) {
    if let Err(error) = ari.set_global_variable(KEY_VARIABLE, key).await {
        tracing::debug!(
            "rubrica: variabile {KEY_VARIABLE} non scritta ({})",
            error.without_url()
        );
        return;
    }
    if let Err(error) = ari.set_global_variable(ADDRESS_VARIABLE, address).await {
        tracing::debug!(
            "rubrica: variabile {ADDRESS_VARIABLE} non scritta ({})",
            error.without_url()
        );
    }
}

/// Nome da mostrare per `number` nel tenant `slug` secondo `caller_name`
/// (spec §6.4), già ripulito per il dialplan; `None` se non c'è o se la
/// ricerca non riesce entro [`LOOKUP_TIMEOUT`]. `current_name` è il nome del
/// provider, `destination` la destinazione effettiva (`extension:101`):
/// con un interno legato decide se cercare prima nei contatti personali.
pub async fn lookup_name(
    state: &AppState,
    slug: &str,
    number: &str,
    current_name: &str,
    destination: &str,
) -> Option<String> {
    lookup_name_in(&state.mongo, slug, number, current_name, destination).await
}

/// Come [`lookup_name`], per chi ha solo MongoDB (l'applicazione Stasis
/// degli attuatori, che gira fuori dallo stato HTTP).
pub async fn lookup_name_in(
    mongo: &MongoContext,
    slug: &str,
    number: &str,
    current_name: &str,
    destination: &str,
) -> Option<String> {
    tokio::time::timeout(
        LOOKUP_TIMEOUT,
        resolve(mongo, slug, number, current_name, destination),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .flatten()
    .map(|found| found.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_name_rules() {
        for missing in [
            "",
            "  ",
            "anonymous",
            "Unknown",
            "+39 02 1234 5678",
            "390212345678",
        ] {
            assert!(
                provider_name_missing(missing, "+390212345678"),
                "{missing:?}"
            );
        }
        for present in ["Mario", "Rossi 0212345678", "0299999999"] {
            assert!(
                !provider_name_missing(present, "+390212345678"),
                "{present:?}"
            );
        }
    }

    #[test]
    fn destinations() {
        for valid in ["", "extension:101", "hangup:", "external:+390611111111"] {
            assert!(destination_is_valid(valid), "{valid}");
        }
        for invalid in ["extension", "x:1", "hangup:1", "extension:1,2)"] {
            assert!(!destination_is_valid(invalid), "{invalid}");
        }
    }

    #[test]
    fn key_comparison() {
        assert!(same_key(b"abc", b"abc"));
        assert!(!same_key(b"abd", b"abc"));
        assert!(!same_key(b"ab", b"abc"));
        assert!(!same_key(b"", b"abc"));
    }
}
