//! Proxy SIP su WebSocket del telefono nel browser (Fase 4, pezzo 12a,
//! spec §11): rotta `GET /{tenant}/cti/sip`, montata da
//! [`crate::cti_routes::router`] accanto alle rotte della Web CTI, fuori dal
//! middleware che rimanda al login.
//!
//! Qui stanno la [`PanelRoute`], i limiti, i testi chiusi del §20 e i codici
//! di chiusura. Il gestore di oggi fa i controlli d'accesso del §10.2 del
//! pezzo 11 (punti 1-5, [`crate::cti_routes::authorize`]) e risponde 503: il
//! proxy vero arriva con il Task 5 del pezzo 12a.

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::routing::get;
use axum_extra::extract::cookie::SignedCookieJar;
use yggdrasil_acl::PanelRoute;

use crate::cti_routes::{authorize, refuse};
use crate::tenant::AppState;

inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cti/sip",
        reason: "SIP su WebSocket del telefono nel browser, solo con la sessione",
    }
}

/// Frame più lungo accettato dal browser (§11.4): oltre, chiusura 1009.
pub const MAX_FRAME: usize = 16 * 1024;
/// Intestazioni al più in un messaggio SIP (§11.5): oltre, `malformed`.
pub const MAX_HEADERS: usize = 100;
/// Finestra della frequenza delle richieste, in secondi (§11.5).
pub const RATE_WINDOW_S: u64 = 10;
/// Richieste al più per connessione in [`RATE_WINDOW_S`] (§11.5).
pub const RATE_MAX: usize = 30;
/// `INVITE` iniziali al più al minuto per connessione (§11.5).
pub const INVITES_PER_MIN: usize = 10;
/// Aperture al più al minuto per utente (§11.2 punto 10).
pub const OPENS_PER_MIN: usize = 10;
/// Connessioni SIP aperte al più per utente, chiave `sip:<user_id>` (§11.2
/// punto 10).
pub const MAX_SIP_PER_USER: usize = 5;
/// Ping WebSocket verso il browser e verso Asterisk, in secondi (§11.4).
pub const PING_S: u64 = 25;
/// Nessun frame dal browser per tanto, in secondi: chiusura 1001 (§11.4).
pub const IDLE_S: u64 = 90;
/// Attesa massima della connessione verso Asterisk, in secondi (§11.3).
pub const UPSTREAM_TIMEOUT_S: u64 = 5;
/// Passo della rilettura di sessione, permesso e interno, in secondi
/// (§11.8).
pub const RECHECK_S: u64 = 30;

/// Richiesta senza il sottoprotocollo `sip` (§11.2 punto 6).
pub const BAD_REQUEST: &str = "Richiesta non valida.";
/// Richiesta non in TLS e non da loopback (§11.2 punto 7).
pub const NOT_SECURE: &str = "Serve il pannello in HTTPS.";
/// Richiesta che non è un upgrade WebSocket (§11.2 punto 11).
pub const ONLY_WEBSOCKET: &str = "Questa rotta accetta solo connessioni WebSocket.";
/// Risposta del gestore provvisorio, finché il proxy non c'è.
const UNAVAILABLE: &str = "Servizio non disponibile.";

/// Chiusura per una connessione più recente dello stesso utente (§11.7).
/// 4401 e 4403 sono quelli del pezzo 11.
pub const CLOSE_REPLACED: u16 = 4409;
/// Chiusura per interno scollegato, browser spento o postazione (§11.8).
pub const CLOSE_DEVICE_GONE: u16 = 4410;

/// La rotta del proxy, solo sotto `/{tenant}/cti/sip`.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/{tenant}/cti/sip", get(sip))
        .with_state(state)
}

/// `GET /{tenant}/cti/sip`, gestore provvisorio: i controlli d'accesso dei
/// punti 1-5, poi 503.
async fn sip(
    State(state): State<AppState>,
    Path(tenant): Path<String>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Err(response) = authorize(&state, &tenant, &jar, &headers, &uri).await {
        return *response;
    }
    refuse(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_route_declared() {
        let declared: Vec<&PanelRoute> = inventory::iter::<PanelRoute>()
            .filter(|route| route.route == "GET /{tenant}/cti/sip")
            .collect();
        assert_eq!(declared.len(), 1);
        assert_eq!(
            declared[0].reason,
            "SIP su WebSocket del telefono nel browser, solo con la sessione"
        );
    }

    #[test]
    fn texts_match_spec() {
        assert_eq!(BAD_REQUEST, "Richiesta non valida.");
        assert_eq!(NOT_SECURE, "Serve il pannello in HTTPS.");
        assert_eq!(
            ONLY_WEBSOCKET,
            "Questa rotta accetta solo connessioni WebSocket."
        );
        assert_eq!(MAX_FRAME, 16 * 1024);
        assert_eq!(MAX_HEADERS, 100);
        assert_eq!(RATE_WINDOW_S, 10);
        assert_eq!(RATE_MAX, 30);
        assert_eq!(INVITES_PER_MIN, 10);
        assert_eq!(OPENS_PER_MIN, 10);
        assert_eq!(MAX_SIP_PER_USER, 5);
        assert_eq!(PING_S, 25);
        assert_eq!(IDLE_S, 90);
        assert_eq!(UPSTREAM_TIMEOUT_S, 5);
        assert_eq!(RECHECK_S, 30);
        assert_eq!(CLOSE_REPLACED, 4409);
        assert_eq!(CLOSE_DEVICE_GONE, 4410);
    }
}
