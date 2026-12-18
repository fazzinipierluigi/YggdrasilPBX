//! Sicurezza della piattaforma nella v1 (`/api/v1/platform/security/…`,
//! Fase 4, pezzo 8b, spec §8): reti, accesso per servizio, blocchi, eventi,
//! regole e controllo, con audit di piattaforma e controllo anti-chiusura
//! fuori; i servizi `patch_access`, `patch_settings` e `ban`. Fixture comune:
//! `crate::config_v1`; l'IP del client è `x-test-ip` ([`OWN_IP`], fuori dalle
//! zone implicite). Con MongoDB: uno alla volta, sotto `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, config_fixture, send, send_raw};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::net::IpAddr;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::AppState;
use yggdrasil_server::security::{Observation, apply_ban};
use yggdrasil_server::services::platform_audit;
use yggdrasil_server::services::security::{self as service, PlatformCtx};
use yggdrasil_telephony::security::{
    Access, BanRule, BanScope, Cidr, MAX_NETWORKS, NetworkEntry, Service, ServiceAccess, Zone,
    load_settings, save_settings,
};

const OWN_IP: &str = "198.51.100.7";
const BASE: &str = "/api/v1/platform/security";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn lockout(ip: &str) -> String {
    format!("Il salvataggio escluderebbe il tuo indirizzo {ip} dal pannello della piattaforma.")
}

struct Fx {
    cfx: ConfigFx,
    admin_id: String,
    cookie: String,
}

async fn fixture() -> Fx {
    let cfx = config_fixture().await;
    let (admin_id, cookie) = cfx.platform_admin().await;
    Fx {
        cfx,
        admin_id,
        cookie,
    }
}

impl Fx {
    fn state(&self) -> &AppState {
        self.cfx.state()
    }

    fn router(&self) -> Router {
        self.cfx.router_with_client()
    }

    fn auth(&self) -> Auth {
        Auth::Cookie(self.cookie.clone())
    }

    /// Richiesta col cookie della piattaforma e `x-test-ip` = [`OWN_IP`].
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> Reply {
        self.call_from(OWN_IP, method, uri, body).await
    }

    /// Come [`Fx::call`], dall'IP `client`.
    async fn call_from(&self, client: &str, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send_raw(
            &self.router(),
            method,
            uri,
            &self.auth(),
            &[("x-test-ip", client)],
            body.map(|body| body.to_string()),
        )
        .await
    }

    async fn audit(&self) -> Vec<platform_audit::PlatformAuditEntry> {
        platform_audit::list(&self.state().mongo.control())
            .await
            .unwrap()
    }

    fn ctx(&self, client: Option<&str>) -> PlatformCtx {
        PlatformCtx {
            admin: yggdrasil_server::platform_auth::PlatformAdminId(self.admin_id.clone()),
            ip: client.map(ip),
        }
    }
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

/// 422 `validation` su `field`.
fn expect_invalid(reply: &Reply, field: &str, what: &str) {
    expect(reply, StatusCode::UNPROCESSABLE_ENTITY, what);
    assert_eq!(reply.code(), "validation", "{what}");
    assert_eq!(reply.field(), Some(field), "{what}: {}", reply.body);
}

fn items(reply: &Reply) -> Vec<Value> {
    reply.body["items"].as_array().unwrap().clone()
}

fn networks_of(reply: &Reply) -> Vec<String> {
    items(reply)
        .iter()
        .map(|row| row["network"].as_str().unwrap().to_string())
        .collect()
}

fn entry(network: &str, zone: Zone) -> NetworkEntry {
    NetworkEntry {
        network: Cidr::parse(network).unwrap(),
        zone,
        note: None,
    }
}

fn rfc3339(value: &Value) -> jiff::Timestamp {
    let text = value.as_str().unwrap();
    assert!(text.ends_with('Z'), "{text}: non in UTC");
    text.parse().unwrap()
}

fn test_config(logs: &std::path::Path) -> yggdrasil_server::Config {
    yggdrasil_server::Config {
        mode: yggdrasil_server::Mode::BehindProxy,
        bind_addr: ip("127.0.0.1"),
        http_port: 8080,
        domain: None,
        logging: yggdrasil_server::LoggingConfig {
            path: logs.to_path_buf(),
            level: tracing::level_filters::LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: logs.join("tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: vec![Cidr::parse("127.0.0.1/32").unwrap()],
    }
}

// ------------------------------------------------------------- accesso ----

/// Le 14 rotte, con un corpo d'esempio; il blocco `ban` e la rete
/// `192.0.2.0/24` esistono già.
fn matrix(ban: &str) -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        ("GET", format!("{BASE}/networks"), None),
        (
            "POST",
            format!("{BASE}/networks"),
            Some(json!({"network": "198.18.0.0/24", "zone": "fidata"})),
        ),
        ("GET", format!("{BASE}/networks/192.0.2.0%2F24"), None),
        ("GET", format!("{BASE}/access"), None),
        (
            "PATCH",
            format!("{BASE}/access"),
            Some(json!({"provisioning": "solo_fidate"})),
        ),
        ("GET", format!("{BASE}/bans"), None),
        (
            "POST",
            format!("{BASE}/bans"),
            Some(json!({"ip": "203.0.113.10", "duration_s": 600})),
        ),
        ("GET", format!("{BASE}/bans/{ban}"), None),
        ("GET", format!("{BASE}/events"), None),
        ("GET", format!("{BASE}/rules"), None),
        (
            "PATCH",
            format!("{BASE}/rules"),
            Some(json!({"ban_base_s": 1800})),
        ),
        ("GET", format!("{BASE}/check"), None),
        ("DELETE", format!("{BASE}/bans/{ban}"), None),
        ("DELETE", format!("{BASE}/networks/192.0.2.0%2F24"), None),
    ]
}

/// Ogni rotta vuole la sessione della piattaforma: senza credenziale, col
/// Bearer di un'applicazione e con la sessione di un tenant è 401
/// `unauthenticated`; col cookie della piattaforma risponde.
#[tokio::test]
async fn platform_session_only() {
    let fx = fixture().await;
    let logs = tempfile::tempdir().unwrap();
    yggdrasil_server::security::check::set_config(test_config(logs.path()));
    let tenant = fx.cfx.admin().await.1;
    let app = fx
        .cfx
        .app("bot", &[(Module::Extensions, Level::Scrittura)])
        .await
        .auth;
    let created = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "192.0.2.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&created, StatusCode::CREATED, "rete");
    let ban = fx
        .call(
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": "203.0.113.9", "duration_s": 600})),
        )
        .await;
    expect(&ban, StatusCode::CREATED, "blocco");
    let ban = ban.body["id"].as_str().unwrap().to_string();
    let rows = matrix(&ban);
    assert_eq!(rows.len(), 14);
    for (method, uri, body) in &rows {
        for (what, auth) in [
            ("senza credenziali", Auth::None),
            ("col Bearer di un'applicazione", app.clone()),
            ("con la sessione di un tenant", tenant.clone()),
        ] {
            let reply = send_raw(
                &fx.router(),
                method,
                uri,
                &auth,
                &[("x-test-ip", OWN_IP)],
                body.as_ref().map(Value::to_string),
            )
            .await;
            expect(
                &reply,
                StatusCode::UNAUTHORIZED,
                &format!("{method} {uri} {what}"),
            );
            assert_eq!(reply.code(), "unauthenticated", "{method} {uri} {what}");
        }
    }
    assert_eq!(fx.audit().await.len(), 2);
    for (method, uri, body) in &rows {
        let reply = fx.call(method, uri, body.clone()).await;
        assert!(
            reply.status.is_success(),
            "{method} {uri}: {} {}",
            reply.status,
            reply.body
        );
    }
}

/// Una scrittura senza `ClientAddr` è 403 `forbidden` col corpo d'errore
/// unico e non cambia nulla; senza sessione resta 401; le letture passano.
#[tokio::test]
async fn write_without_client_addr_403() {
    let fx = fixture().await;
    let router = fx.cfx.router();
    let cases = [
        (
            "POST",
            format!("{BASE}/networks"),
            json!({"network": "203.0.113.0/24", "zone": "fidata"}),
        ),
        (
            "PATCH",
            format!("{BASE}/access"),
            json!({"web_platform": "solo_fidate"}),
        ),
        (
            "POST",
            format!("{BASE}/bans"),
            json!({"ip": "203.0.113.9", "duration_s": 600}),
        ),
        (
            "PATCH",
            format!("{BASE}/rules"),
            json!({"ban_base_s": 1800}),
        ),
    ];
    for (method, uri, body) in &cases {
        let reply = send(&router, method, uri, &fx.auth(), Some(body.clone())).await;
        expect(&reply, StatusCode::FORBIDDEN, &format!("{method} {uri}"));
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        assert!(reply.body["error"]["message"].is_string(), "{method} {uri}");
        let reply = send(&router, method, uri, &Auth::None, Some(body.clone())).await;
        expect(&reply, StatusCode::UNAUTHORIZED, &format!("{method} {uri}"));
    }
    let reply = send(
        &router,
        "DELETE",
        &format!("{BASE}/networks/203.0.113.0%2F24"),
        &fx.auth(),
        None,
    )
    .await;
    expect(&reply, StatusCode::FORBIDDEN, "DELETE senza ClientAddr");
    let read = send(
        &router,
        "GET",
        &format!("{BASE}/networks"),
        &fx.auth(),
        None,
    )
    .await;
    expect(&read, StatusCode::OK, "lettura");
    let settings = load_settings(&fx.state().mongo.control()).await.unwrap();
    assert!(settings.networks.is_empty());
    assert_eq!(settings.access, ServiceAccess::default());
    assert_eq!(settings.ban_base_s, 3600);
    assert!(fx.state().security.snapshot().networks.is_empty());
    assert!(fx.state().security.snapshot().web_bans.is_empty());
    assert!(fx.audit().await.is_empty());
}

// ---------------------------------------------------------------- reti ----

#[tokio::test]
async fn add_and_remove_network_are_audited_with_ip() {
    let fx = fixture().await;
    let created = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "203.0.113.0/24", "zone": "fidata", "note": "ufficio"})),
        )
        .await;
    expect(&created, StatusCode::CREATED, "creazione");
    assert_eq!(created.body["network"], "203.0.113.0/24");
    assert_eq!(created.body["implicit"], false);
    assert!(created.body["reason"].is_null());

    let listed = fx.call("GET", &format!("{BASE}/networks"), None).await;
    expect(&listed, StatusCode::OK, "elenco");
    let first = &items(&listed)[0];
    assert_eq!(first["network"], "203.0.113.0/24");
    assert_eq!(first["zone"], "fidata");
    assert_eq!(first["note"], "ufficio");
    assert_eq!(first["implicit"], false);
    // L'istantanea del firewall segue subito.
    assert_eq!(fx.state().security.snapshot().networks.len(), 1);

    let removed = fx
        .call("DELETE", &format!("{BASE}/networks/203.0.113.0%2F24"), None)
        .await;
    expect(&removed, StatusCode::NO_CONTENT, "cancellazione");
    assert!(fx.state().security.snapshot().networks.is_empty());
    let again = fx
        .call("DELETE", &format!("{BASE}/networks/203.0.113.0%2F24"), None)
        .await;
    expect(&again, StatusCode::NOT_FOUND, "di nuovo");
    assert_eq!(again.code(), "not_found");

    let entries = fx.audit().await;
    let actions: Vec<_> = entries
        .iter()
        .map(|e| (e.action.as_str(), e.subject.as_str()))
        .collect();
    assert_eq!(
        actions,
        [
            ("security.network.add", "203.0.113.0/24"),
            ("security.network.remove", "203.0.113.0/24"),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.user, fx.admin_id);
        assert_eq!(entry.ip.as_deref(), Some(OWN_IP));
    }
}

/// Una collezione sola: prima le reti salvate nell'ordine d'inserimento, poi
/// le zone implicite con il motivo; filtri `zone` e `implicit`.
#[tokio::test]
async fn networks_collection_with_implicit() {
    let fx = fixture().await;
    fx.state()
        .security
        .update_runtime(|runtime| runtime.trunk_ips = vec![ip("203.0.113.50")]);
    for (network, zone) in [("192.0.2.0/24", "bloccata"), ("10.0.0.0/8", "fidata")] {
        let reply = fx
            .call(
                "POST",
                &format!("{BASE}/networks"),
                Some(json!({"network": network, "zone": zone})),
            )
            .await;
        expect(&reply, StatusCode::CREATED, network);
    }
    let listed = fx.call("GET", &format!("{BASE}/networks"), None).await;
    expect(&listed, StatusCode::OK, "elenco");
    assert_eq!(
        networks_of(&listed),
        [
            "192.0.2.0/24",
            "10.0.0.0/8",
            "127.0.0.0/8",
            "::1/128",
            "203.0.113.50/32"
        ]
    );
    assert!(listed.body["next_cursor"].is_null());
    let rows = items(&listed);
    for row in &rows[..2] {
        assert_eq!(row["implicit"], false, "{row}");
        assert!(row["reason"].is_null(), "{row}");
    }
    for row in &rows[2..] {
        assert_eq!(row["implicit"], true, "{row}");
        assert_eq!(row["zone"], "fidata", "{row}");
        assert!(row["note"].is_null(), "{row}");
    }
    assert_eq!(rows[2]["reason"], "loopback: sempre fidato");
    assert_eq!(rows[3]["reason"], "loopback: sempre fidato");
    assert_eq!(
        rows[4]["reason"],
        "host di un trunk approvato: fidato per il rilevamento e per SIP"
    );

    let blocked = fx
        .call("GET", &format!("{BASE}/networks?zone=bloccata"), None)
        .await;
    expect(&blocked, StatusCode::OK, "zona bloccata");
    assert_eq!(networks_of(&blocked), ["192.0.2.0/24"]);
    let saved = fx
        .call("GET", &format!("{BASE}/networks?implicit=false"), None)
        .await;
    assert_eq!(networks_of(&saved), ["192.0.2.0/24", "10.0.0.0/8"]);
    let implicit = fx
        .call(
            "GET",
            &format!("{BASE}/networks?implicit=true&zone=fidata"),
            None,
        )
        .await;
    assert_eq!(
        networks_of(&implicit),
        ["127.0.0.0/8", "::1/128", "203.0.113.50/32"]
    );
    let bad = fx
        .call("GET", &format!("{BASE}/networks?implicit=forse"), None)
        .await;
    expect_invalid(&bad, "implicit", "implicit=forse");

    // Pagine di due voci: tutte, nell'ordine dell'elenco.
    let mut seen = Vec::new();
    let mut uri = format!("{BASE}/networks?limit=2");
    for _ in 0..5 {
        let page = fx.call("GET", &uri, None).await;
        expect(&page, StatusCode::OK, &uri);
        seen.extend(networks_of(&page));
        match page.body["next_cursor"].as_str() {
            Some(cursor) => uri = format!("{BASE}/networks?limit=2&cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(seen, networks_of(&listed));

    // Sola lettura: nessuna rotta toglie una zona implicita.
    let removed = fx
        .call("DELETE", &format!("{BASE}/networks/127.0.0.0%2F8"), None)
        .await;
    expect(&removed, StatusCode::NOT_FOUND, "zona implicita");
}

#[tokio::test]
async fn network_create_errors() {
    let fx = fixture().await;
    let uri = format!("{BASE}/networks");
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"network": "non-una-rete", "zone": "fidata"})),
        )
        .await;
    expect_invalid(&reply, "network", "CIDR illeggibile");

    let body = json!({"network": "203.0.113.0/24", "zone": "fidata"});
    let reply = fx.call("POST", &uri, Some(body.clone())).await;
    expect(&reply, StatusCode::CREATED, "prima");
    let reply = fx.call("POST", &uri, Some(body)).await;
    expect(&reply, StatusCode::CONFLICT, "ripetuta");
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("network"));

    let long = "n".repeat(201);
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"network": "192.0.2.0/24", "zone": "fidata", "note": long})),
        )
        .await;
    expect_invalid(&reply, "note", "nota troppo lunga");
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"network": "192.0.2.0/24", "zone": "aperta"})),
        )
        .await;
    expect_invalid(&reply, "zone", "zona sconosciuta");
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"network": "192.0.2.0/24", "zone": "fidata", "colore": "blu"})),
        )
        .await;
    expect(
        &reply,
        StatusCode::UNPROCESSABLE_ENTITY,
        "campo sconosciuto",
    );

    // Una nota vuota vale assente.
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"network": "192.0.2.0/24", "zone": "fidata", "note": ""})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "nota vuota");
    assert!(reply.body["note"].is_null());
    assert_eq!(fx.audit().await.len(), 2);

    // Elenco pieno.
    let control = fx.state().mongo.control();
    let mut settings = load_settings(&control).await.unwrap();
    settings.networks = (0..MAX_NETWORKS)
        .map(|n| entry(&format!("10.{}.{}.0/24", n / 256, n % 256), Zone::Trusted))
        .collect();
    save_settings(&control, &settings).await.unwrap();
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"network": "172.16.0.0/12", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CONFLICT, "elenco pieno");
    assert_eq!(reply.code(), "limit_reached");
    assert_eq!(fx.audit().await.len(), 2);
}

#[tokio::test]
async fn network_get_and_delete() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "192.0.2.0/24", "zone": "bloccata", "note": "spam"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "creazione");
    let one = fx
        .call("GET", &format!("{BASE}/networks/192.0.2.0%2F24"), None)
        .await;
    expect(&one, StatusCode::OK, "lettura");
    assert_eq!(
        one.body,
        json!({"network": "192.0.2.0/24", "zone": "bloccata", "note": "spam",
               "implicit": false, "reason": null})
    );
    let implicit = fx
        .call("GET", &format!("{BASE}/networks/127.0.0.0%2F8"), None)
        .await;
    expect(&implicit, StatusCode::OK, "zona implicita");
    assert_eq!(implicit.body["implicit"], true);
    assert_eq!(implicit.body["reason"], "loopback: sempre fidato");
    for missing in ["non-una-rete", "10.0.0.0%2F8"] {
        let reply = fx
            .call("GET", &format!("{BASE}/networks/{missing}"), None)
            .await;
        expect(&reply, StatusCode::NOT_FOUND, missing);
        assert_eq!(reply.code(), "not_found");
    }
    let removed = fx
        .call("DELETE", &format!("{BASE}/networks/192.0.2.0%2F24"), None)
        .await;
    expect(&removed, StatusCode::NO_CONTENT, "cancellazione");
    let again = fx
        .call("DELETE", &format!("{BASE}/networks/192.0.2.0%2F24"), None)
        .await;
    expect(&again, StatusCode::NOT_FOUND, "di nuovo");
    let gone = fx
        .call("GET", &format!("{BASE}/networks/192.0.2.0%2F24"), None)
        .await;
    expect(&gone, StatusCode::NOT_FOUND, "dopo la cancellazione");
    let implicit = fx
        .call("DELETE", &format!("{BASE}/networks/127.0.0.0%2F8"), None)
        .await;
    expect(&implicit, StatusCode::NOT_FOUND, "zona implicita");
}

/// I filtri di testo della query (`zone`, `ip`, `scope`, …) danno 422 sul
/// loro campo, e un parametro illeggibile accanto a loro resta del suo campo
/// (Parked Minor del Task 1: il ripiego di `query_field` cerca `<campo>: `).
#[tokio::test]
async fn query_filter_errors_on_their_field() {
    let fx = fixture().await;
    let cases = [
        ("networks?zone=aperta", "zone"),
        ("networks?implicit=1", "implicit"),
        ("bans?scope=fax", "scope"),
        ("bans?history=forse", "history"),
        ("events?ip=non-un-ip", "ip"),
        ("events?source=fax", "source"),
        ("events?outcome=boh", "outcome"),
    ];
    for (query, field) in cases {
        let reply = fx.call("GET", &format!("{BASE}/{query}"), None).await;
        expect_invalid(&reply, field, query);
    }
    for query in [
        "networks?zone=fidata&limit=abc",
        "events?ip=192.0.2.1&limit=abc",
        "bans?scope=sip&limit=abc",
    ] {
        let reply = fx.call("GET", &format!("{BASE}/{query}"), None).await;
        expect(&reply, StatusCode::BAD_REQUEST, query);
        assert_eq!(reply.field(), Some("limit"), "{query}");
    }
}

// ------------------------------------------------- anti-chiusura fuori ----

#[tokio::test]
async fn trusted_only_platform_without_own_network_is_refused_with_the_message() {
    let fx = fixture().await;
    let uri = format!("{BASE}/access");
    let solo = json!({"web_platform": "solo_fidate"});
    let reply = fx.call("PATCH", &uri, Some(solo.clone())).await;
    expect(&reply, StatusCode::CONFLICT, "senza rete propria");
    assert_eq!(reply.code(), "conflict");
    assert_eq!(reply.body["error"]["message"], lockout(OWN_IP));
    assert!(fx.audit().await.is_empty());
    let current = fx.call("GET", &uri, None).await;
    assert_eq!(current.body["web_platform"], "tutti");

    // Con la propria rete fra le fidate il salvataggio passa.
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "198.51.100.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "rete propria");
    let reply = fx.call("PATCH", &uri, Some(solo)).await;
    expect(&reply, StatusCode::OK, "con la rete propria");
    assert_eq!(reply.body["web_platform"], "solo_fidate");
    let entries = fx.audit().await;
    let last = entries.last().unwrap();
    assert_eq!(last.action, "security.access.set");
    assert_eq!(last.subject, "web_piattaforma");
}

/// Accesso, rete bloccata e blocco che chiuderebbero fuori l'IP della
/// richiesta: 409 `conflict` con l'IP nel messaggio, nulla scritto.
#[tokio::test]
async fn lockout_409_with_ip() {
    let fx = fixture().await;
    let client = "203.0.113.77";
    let cases = [
        (
            "PATCH",
            format!("{BASE}/access"),
            json!({"web_platform": "solo_fidate"}),
        ),
        (
            "POST",
            format!("{BASE}/networks"),
            json!({"network": "203.0.113.0/24", "zone": "bloccata"}),
        ),
        (
            "POST",
            format!("{BASE}/bans"),
            json!({"ip": client, "duration_s": 3600}),
        ),
    ];
    for (method, uri, body) in cases {
        let reply = fx.call_from(client, method, &uri, Some(body)).await;
        expect(&reply, StatusCode::CONFLICT, &format!("{method} {uri}"));
        assert_eq!(reply.code(), "conflict");
        assert_eq!(reply.body["error"]["message"], lockout(client));
        assert!(
            reply.body["error"]["message"]
                .as_str()
                .unwrap()
                .contains(client)
        );
    }
    let settings = load_settings(&fx.state().mongo.control()).await.unwrap();
    assert!(settings.networks.is_empty());
    assert_eq!(settings.access.web_platform, Access::All);
    let snap = fx.state().security.snapshot();
    assert!(snap.networks.is_empty());
    assert!(snap.web_bans.is_empty());
    assert!(fx.audit().await.is_empty());
}

#[tokio::test]
async fn adding_a_blocked_network_with_own_ip_is_refused() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "198.51.100.0/24", "zone": "bloccata"})),
        )
        .await;
    expect(&reply, StatusCode::CONFLICT, "rete propria bloccata");
    assert_eq!(reply.body["error"]["message"], lockout(OWN_IP));
    assert!(fx.state().security.snapshot().networks.is_empty());
    assert!(fx.audit().await.is_empty());
    // Una rete bloccata che non contiene l'IP passa.
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "192.0.2.0/24", "zone": "bloccata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "altra rete");
}

#[tokio::test]
async fn removing_the_trusted_network_in_use_is_refused() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "198.51.100.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "rete propria");
    let reply = fx
        .call(
            "PATCH",
            &format!("{BASE}/access"),
            Some(json!({"web_platform": "solo_fidate"})),
        )
        .await;
    expect(&reply, StatusCode::OK, "accesso");
    let reply = fx
        .call(
            "DELETE",
            &format!("{BASE}/networks/198.51.100.0%2F24"),
            None,
        )
        .await;
    expect(&reply, StatusCode::CONFLICT, "togliere la rete in uso");
    assert_eq!(reply.body["error"]["message"], lockout(OWN_IP));
    assert_eq!(fx.state().security.snapshot().networks.len(), 1);
}

#[tokio::test]
async fn manual_ban_of_own_ip_is_refused() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": OWN_IP, "duration_s": 3600})),
        )
        .await;
    expect(&reply, StatusCode::CONFLICT, "blocco del proprio IP");
    assert_eq!(reply.body["error"]["message"], lockout(OWN_IP));
    assert!(fx.state().security.snapshot().web_bans.is_empty());
    assert!(fx.audit().await.is_empty());
    // Un blocco solo SIP del proprio IP non chiude fuori dal pannello.
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": OWN_IP, "duration_s": 3600, "scope": "sip"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "solo SIP");
}

#[tokio::test]
async fn tui_has_no_lockout_check() {
    let fx = fixture().await;
    let tui = fx.ctx(None);
    let access = ServiceAccess {
        web_platform: Access::TrustedOnly,
        ..ServiceAccess::default()
    };
    service::set_access(fx.state(), &tui, access).await.unwrap();
    assert!(
        fx.state()
            .security
            .snapshot()
            .is_trusted_only(Service::WebPlatform)
    );
    service::add_network(fx.state(), &tui, entry("198.51.100.0/24", Zone::Blocked))
        .await
        .unwrap();
    let ban = service::add_ban(fx.state(), &tui, OWN_IP, 3600, BanScope::All)
        .await
        .unwrap();
    assert_eq!(ban.ip, OWN_IP);
    // Registrato senza IP.
    let entries = fx.audit().await;
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|e| e.ip.is_none()));
}

/// Con un blocco web attivo sul proprio IP ogni modifica che non lo rende di
/// nuovo ammesso è rifiutata; una propria rete fidata lo supera.
#[tokio::test]
async fn active_ban_on_own_ip_triggers_the_lockout_check() {
    let fx = fixture().await;
    let now = mongodb::bson::DateTime::now();
    let end = mongodb::bson::DateTime::from_millis(now.timestamp_millis() + 3_600_000);
    yggdrasil_telephony::security::insert_ban(
        &fx.state().mongo.control(),
        &yggdrasil_telephony::security::Ban {
            id: mongodb::bson::oid::ObjectId::new(),
            ip: OWN_IP.to_string(),
            rule: BanRule::WebLogin,
            scope: BanScope::Web,
            start: now,
            end,
            purge_at: end,
            recidive: 0,
            by: None,
        },
    )
    .await
    .unwrap();
    yggdrasil_server::security::rebuild_snapshot(fx.state())
        .await
        .unwrap();
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "203.0.113.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CONFLICT, "altra rete");
    assert_eq!(reply.body["error"]["message"], lockout(OWN_IP));
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "198.51.100.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "rete propria");
}

// --------------------------------------------------- accesso ai servizi ----

/// Un `PATCH` cambia solo i campi presenti: `sip` salvato a `solo_fidate`
/// resta quando si cambia `provisioning` (il `PUT` di oggi lo riapriva). Una
/// voce `security.access.set` per servizio cambiato, nessuna se non cambia
/// nulla.
#[tokio::test]
async fn access_patch_keeps_absent() {
    let fx = fixture().await;
    let uri = format!("{BASE}/access");
    let reply = fx
        .call("PATCH", &uri, Some(json!({"sip": "solo_fidate"})))
        .await;
    expect(&reply, StatusCode::OK, "sip");
    assert_eq!(reply.body["sip"], "solo_fidate");
    assert_eq!(fx.audit().await.len(), 1);

    let reply = fx
        .call("PATCH", &uri, Some(json!({"provisioning": "solo_fidate"})))
        .await;
    expect(&reply, StatusCode::OK, "provisioning");
    assert_eq!(
        reply.body,
        json!({"sip": "solo_fidate", "web_tenant": "tutti", "web_platform": "tutti",
               "provisioning": "solo_fidate"})
    );
    let entries = fx.audit().await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].action, "security.access.set");
    assert_eq!(entries[1].subject, "provisioning");
    assert_eq!(entries[1].ip.as_deref(), Some(OWN_IP));
    let current = fx.call("GET", &uri, None).await;
    expect(&current, StatusCode::OK, "lettura");
    assert_eq!(current.body, reply.body);
    let saved = load_settings(&fx.state().mongo.control()).await.unwrap();
    assert_eq!(saved.access.sip, Access::TrustedOnly);
    assert_eq!(saved.access.provisioning, Access::TrustedOnly);

    // Lo stesso valore: 200, nessuna voce.
    let reply = fx
        .call("PATCH", &uri, Some(json!({"provisioning": "solo_fidate"})))
        .await;
    expect(&reply, StatusCode::OK, "nessun cambio");
    assert_eq!(fx.audit().await.len(), 2);
    // Esplicito, si riapre come gli altri.
    let reply = fx
        .call("PATCH", &uri, Some(json!({"provisioning": "tutti"})))
        .await;
    expect(&reply, StatusCode::OK, "riapertura");
    assert_eq!(reply.body["provisioning"], "tutti");
    assert_eq!(reply.body["sip"], "solo_fidate");
}

#[tokio::test]
async fn access_patch_errors() {
    let fx = fixture().await;
    let uri = format!("{BASE}/access");
    let reply = fx.call("PATCH", &uri, Some(json!({}))).await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "corpo vuoto");
    assert_eq!(reply.code(), "validation");
    let reply = fx.call("PATCH", &uri, Some(json!({"sip": null}))).await;
    expect_invalid(&reply, "sip", "null");
    let reply = fx
        .call("PATCH", &uri, Some(json!({"sip": "a_volte"})))
        .await;
    expect_invalid(&reply, "sip", "valore sconosciuto");
    let reply = fx
        .call("PATCH", &uri, Some(json!({"web_piattaforma": "tutti"})))
        .await;
    expect(
        &reply,
        StatusCode::UNPROCESSABLE_ENTITY,
        "campo sconosciuto",
    );
    assert_eq!(reply.code(), "validation");
    for field in ["web_tenant", "web_platform", "provisioning"] {
        let reply = fx.call("PATCH", &uri, Some(json!({field: "mai"}))).await;
        expect_invalid(&reply, field, field);
    }
    let saved = load_settings(&fx.state().mongo.control()).await.unwrap();
    assert_eq!(saved.access, ServiceAccess::default());
    assert!(fx.audit().await.is_empty());
}

/// Reti e accesso SIP rigenerano `pjsip.conf` subito, con l'ACL aggiornata.
#[tokio::test]
async fn networks_and_sip_access_regenerate_the_acl() {
    let fx = fixture().await;
    let pjsip = || {
        std::fs::read_to_string(fx.state().asterisk_config_dir.join("pjsip.conf"))
            .unwrap_or_default()
    };
    assert!(!pjsip().contains("deny = 192.0.2.0/24"));
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "192.0.2.0/24", "zone": "bloccata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "rete");
    assert!(pjsip().contains("deny = 192.0.2.0/24"), "{}", pjsip());

    let reply = fx
        .call(
            "PATCH",
            &format!("{BASE}/access"),
            Some(json!({"sip": "solo_fidate"})),
        )
        .await;
    expect(&reply, StatusCode::OK, "accesso");
    assert!(pjsip().contains("deny = 0.0.0.0/0"), "{}", pjsip());

    let reply = fx
        .call("DELETE", &format!("{BASE}/networks/192.0.2.0%2F24"), None)
        .await;
    expect(&reply, StatusCode::NO_CONTENT, "cancellazione");
    assert!(!pjsip().contains("deny = 192.0.2.0/24"), "{}", pjsip());
}

// ------------------------------------------------------------- blocchi ----

#[tokio::test]
async fn ban_create_view() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": "203.0.113.9", "duration_s": 600})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "blocco");
    let created = reply.body;
    let mut keys: Vec<_> = created.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "active",
            "created_by",
            "ends_at",
            "id",
            "ip",
            "repeat_count",
            "rule",
            "scope",
            "started_at"
        ]
    );
    assert_eq!(created["scope"], "tutti");
    assert_eq!(created["rule"], "manuale");
    assert_eq!(created["ip"], "203.0.113.9");
    assert_eq!(created["created_by"], fx.admin_id);
    assert_eq!(created["repeat_count"], 0);
    assert_eq!(created["active"], true);
    let started = rfc3339(&created["started_at"]);
    let ends = rfc3339(&created["ends_at"]);
    assert_eq!(ends.as_second() - started.as_second(), 600);
    assert!(
        fx.state()
            .security
            .snapshot()
            .web_bans
            .contains(&ip("203.0.113.9"))
    );

    let listed = fx.call("GET", &format!("{BASE}/bans"), None).await;
    expect(&listed, StatusCode::OK, "elenco");
    let active = items(&listed);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0], created);

    let entries = fx.audit().await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "security.ban.add");
    assert_eq!(entries[0].subject, "203.0.113.9");
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));

    // Filtro `scope`.
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": "203.0.113.10", "duration_s": 600, "scope": "sip"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "blocco SIP");
    let sip = fx
        .call("GET", &format!("{BASE}/bans?scope=sip"), None)
        .await;
    let rows = items(&sip);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["ip"], "203.0.113.10");
    let all = fx.call("GET", &format!("{BASE}/bans?limit=1"), None).await;
    assert_eq!(items(&all).len(), 1);
    // Dal più recente.
    assert_eq!(items(&all)[0]["ip"], "203.0.113.10");
    assert!(all.body["next_cursor"].is_string());
}

#[tokio::test]
async fn ban_create_errors() {
    let fx = fixture().await;
    let uri = format!("{BASE}/bans");
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "192.0.2.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "rete fidata");
    for trusted in ["192.0.2.9", "127.0.0.1"] {
        let reply = fx
            .call(
                "POST",
                &uri,
                Some(json!({"ip": trusted, "duration_s": 3600})),
            )
            .await;
        expect_invalid(&reply, "ip", trusted);
        let message = reply.body["error"]["message"].as_str().unwrap();
        assert!(message.contains("fidato"), "{message}");
    }
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"ip": "non-un-ip", "duration_s": 3600})),
        )
        .await;
    expect_invalid(&reply, "ip", "IP illeggibile");
    for duration in [59, 2_592_001] {
        let reply = fx
            .call(
                "POST",
                &uri,
                Some(json!({"ip": "203.0.113.9", "duration_s": duration})),
            )
            .await;
        expect_invalid(&reply, "duration_s", &duration.to_string());
    }
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"ip": "203.0.113.9", "duration_s": 600, "scope": "fax"})),
        )
        .await;
    expect_invalid(&reply, "scope", "ambito sconosciuto");
    let reply = fx
        .call(
            "POST",
            &uri,
            Some(json!({"ip": "203.0.113.9", "duration_s": 600, "scope": null})),
        )
        .await;
    expect_invalid(&reply, "scope", "ambito null");
    assert_eq!(fx.audit().await.len(), 1);
    assert!(fx.state().security.snapshot().web_bans.is_empty());
}

#[tokio::test]
async fn ban_get_delete_history() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": "203.0.113.9", "duration_s": 3600, "scope": "web"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "blocco");
    let id = reply.body["id"].as_str().unwrap().to_string();
    let one = fx.call("GET", &format!("{BASE}/bans/{id}"), None).await;
    expect(&one, StatusCode::OK, "lettura");
    assert_eq!(one.body, reply.body);
    let unreadable = fx
        .call("GET", &format!("{BASE}/bans/non-un-id"), None)
        .await;
    expect(&unreadable, StatusCode::NOT_FOUND, "id illeggibile");
    assert_eq!(unreadable.code(), "not_found");
    assert!(
        !fx.state()
            .security
            .snapshot()
            .web_admitted(ip("203.0.113.9"), Service::WebTenant)
    );

    let removed = fx.call("DELETE", &format!("{BASE}/bans/{id}"), None).await;
    expect(&removed, StatusCode::NO_CONTENT, "sblocco");
    assert!(
        fx.state()
            .security
            .snapshot()
            .web_admitted(ip("203.0.113.9"), Service::WebTenant)
    );
    let again = fx.call("DELETE", &format!("{BASE}/bans/{id}"), None).await;
    expect(&again, StatusCode::NOT_FOUND, "di nuovo");
    let unreadable = fx
        .call("DELETE", &format!("{BASE}/bans/non-un-id"), None)
        .await;
    expect(&unreadable, StatusCode::NOT_FOUND, "id illeggibile");

    // Non più fra gli attivi, ma nello storico, e ancora leggibile.
    let active = fx.call("GET", &format!("{BASE}/bans"), None).await;
    assert!(items(&active).is_empty());
    let history = fx
        .call("GET", &format!("{BASE}/bans?history=true"), None)
        .await;
    let rows = items(&history);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["active"], false);
    let ended = fx.call("GET", &format!("{BASE}/bans/{id}"), None).await;
    expect(&ended, StatusCode::OK, "blocco finito");
    assert_eq!(ended.body["active"], false);
    let explicit = fx
        .call("GET", &format!("{BASE}/bans?history=false"), None)
        .await;
    assert!(items(&explicit).is_empty());
    let bad = fx
        .call("GET", &format!("{BASE}/bans?history=forse"), None)
        .await;
    expect_invalid(&bad, "history", "history=forse");

    let entries = fx.audit().await;
    assert_eq!(entries.last().unwrap().action, "security.ban.remove");
    assert_eq!(entries.last().unwrap().subject, "203.0.113.9");
}

#[tokio::test]
async fn automatic_bans_are_not_audited() {
    let fx = fixture().await;
    let ban = apply_ban(
        fx.state(),
        ip("203.0.113.77"),
        BanRule::WebLogin,
        BanScope::Web,
        None,
        None,
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
    assert!(ban.is_some());
    assert!(fx.audit().await.is_empty());
    // Nella v1 `created_by` è `null` per il rilevamento.
    let listed = fx.call("GET", &format!("{BASE}/bans"), None).await;
    assert!(items(&listed)[0]["created_by"].is_null());
}

/// Blocco inesistente (id valido) 404; lo storico tiene gli ultimi 30 giorni
/// e lascia fuori i più vecchi, anche alla lettura singola.
#[tokio::test]
async fn unknown_ban_is_404_and_history_keeps_thirty_days() {
    let fx = fixture().await;
    let unknown = mongodb::bson::oid::ObjectId::new().to_hex();
    let reply = fx
        .call("DELETE", &format!("{BASE}/bans/{unknown}"), None)
        .await;
    expect(&reply, StatusCode::NOT_FOUND, "sblocco inesistente");
    let reply = fx
        .call("GET", &format!("{BASE}/bans/{unknown}"), None)
        .await;
    expect(&reply, StatusCode::NOT_FOUND, "lettura inesistente");

    let day = 86_400_000;
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let mut ids = Vec::new();
    for (address, started_days_ago) in [("203.0.113.1", 10), ("203.0.113.2", 40)] {
        let start = mongodb::bson::DateTime::from_millis(now - started_days_ago * day);
        let end = mongodb::bson::DateTime::from_millis(start.timestamp_millis() + 3_600_000);
        let id = mongodb::bson::oid::ObjectId::new();
        ids.push(id.to_hex());
        yggdrasil_telephony::security::insert_ban(
            &fx.state().mongo.control(),
            &yggdrasil_telephony::security::Ban {
                id,
                ip: address.to_string(),
                rule: BanRule::WebLogin,
                scope: BanScope::Web,
                start,
                end,
                purge_at: end,
                recidive: 0,
                by: None,
            },
        )
        .await
        .unwrap();
    }
    let active = fx.call("GET", &format!("{BASE}/bans"), None).await;
    assert!(items(&active).is_empty());
    let history = fx
        .call("GET", &format!("{BASE}/bans?history=true"), None)
        .await;
    let ips: Vec<_> = items(&history)
        .iter()
        .map(|row| row["ip"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ips, ["203.0.113.1"]);
    let recent = fx
        .call("GET", &format!("{BASE}/bans/{}", ids[0]), None)
        .await;
    expect(&recent, StatusCode::OK, "finito da 10 giorni");
    let old = fx
        .call("GET", &format!("{BASE}/bans/{}", ids[1]), None)
        .await;
    expect(&old, StatusCode::NOT_FOUND, "finito da 40 giorni");
}

/// `security::ban` legge un blocco attivo o degli ultimi 30 giorni.
#[tokio::test]
async fn ban_service_reads_one() {
    let fx = fixture().await;
    let created = service::add_ban(
        fx.state(),
        &fx.ctx(Some(OWN_IP)),
        "203.0.113.9",
        600,
        BanScope::Sip,
    )
    .await
    .unwrap();
    let read = service::ban(fx.state(), &created.id.to_hex())
        .await
        .unwrap();
    assert_eq!(read, created);
    assert!(matches!(
        service::ban(fx.state(), "non-un-id").await,
        Err(yggdrasil_server::services::ServiceError::NotFound)
    ));
}

// -------------------------------------------------------------- eventi ----

#[tokio::test]
async fn events_endpoint_has_no_account_ids() {
    let fx = fixture().await;
    yggdrasil_server::security::runner::handle_observation(
        fx.state(),
        Observation::Sip(yggdrasil_server::security::SecEvent {
            kind: yggdrasil_server::security::SecEventKind::BadPassword,
            ip: ip("203.0.113.30"),
            account_hash: 424242,
        }),
    )
    .await;
    let reply = fx.call("GET", &format!("{BASE}/events"), None).await;
    expect(&reply, StatusCode::OK, "eventi");
    let rows = items(&reply);
    assert_eq!(rows.len(), 1);
    let mut keys: Vec<_> = rows[0].as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["at", "detail", "ip", "outcome", "rule", "seq", "source"]
    );
    assert!(rows[0]["detail"].is_null());
    assert_eq!(rows[0]["ip"], "203.0.113.30");
    assert_eq!(rows[0]["source"], "sip");
    assert_eq!(rows[0]["rule"], "sip_password");
    assert_eq!(rows[0]["outcome"], "contato");
    assert_eq!(rows[0]["seq"], 1);
    let text = reply.body.to_string();
    assert!(!text.contains("424242"));
    assert!(!text.to_lowercase().contains("account"));
}

#[tokio::test]
async fn events_have_detail() {
    let fx = fixture().await;
    yggdrasil_server::security::runner::report_prov_scan(
        fx.state(),
        ip("203.0.113.31"),
        yggdrasil_server::security::ProvScanNote::UnknownMacs {
            tenant: "acme".into(),
        },
    )
    .await;
    let reply = fx.call("GET", &format!("{BASE}/events"), None).await;
    expect(&reply, StatusCode::OK, "eventi");
    let rows = items(&reply);
    assert_eq!(rows[0]["source"], "provisioning");
    assert_eq!(rows[0]["rule"], "prov_scan");
    assert_eq!(rows[0]["detail"], "tenant acme");
}

/// Cursore sul `seq`: pagine dal più recente; un `seq` uscito dall'anello
/// dà la pagina vuota; filtri `source`, `outcome`, `ip`.
#[tokio::test]
async fn events_seq_cursor() {
    let fx = fixture().await;
    let before = std::time::SystemTime::now();
    yggdrasil_server::security::runner::handle_observation(
        fx.state(),
        Observation::Sip(yggdrasil_server::security::SecEvent {
            kind: yggdrasil_server::security::SecEventKind::BadPassword,
            ip: ip("203.0.113.30"),
            account_hash: 777_777,
        }),
    )
    .await;
    yggdrasil_server::security::runner::report_prov_scan(
        fx.state(),
        ip("203.0.113.31"),
        yggdrasil_server::security::ProvScanNote::UnknownMacs {
            tenant: "acme".into(),
        },
    )
    .await;
    yggdrasil_server::security::runner::handle_observation(
        fx.state(),
        Observation::WebLogin(ip("127.0.0.1")),
    )
    .await;

    let first = fx
        .call("GET", &format!("{BASE}/events?limit=2"), None)
        .await;
    expect(&first, StatusCode::OK, "prima pagina");
    let rows = items(&first);
    let seqs: Vec<u64> = rows
        .iter()
        .map(|row| row["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, [3, 2]);
    let at = rfc3339(&rows[0]["at"]);
    assert!(at.as_second() >= jiff::Timestamp::try_from(before).unwrap().as_second());
    let cursor = first.body["next_cursor"].as_str().unwrap().to_string();
    let second = fx
        .call(
            "GET",
            &format!("{BASE}/events?limit=2&cursor={cursor}"),
            None,
        )
        .await;
    expect(&second, StatusCode::OK, "seconda pagina");
    let rows = items(&second);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["seq"], 1);
    assert_eq!(rows[0]["ip"], "203.0.113.30");
    assert!(second.body["next_cursor"].is_null());

    let sip = fx
        .call("GET", &format!("{BASE}/events?source=sip"), None)
        .await;
    let rows = items(&sip);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["ip"], "203.0.113.30");
    let trusted = fx
        .call(
            "GET",
            &format!("{BASE}/events?outcome=ignorato_fidato"),
            None,
        )
        .await;
    let rows = items(&trusted);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["ip"], "127.0.0.1");
    assert_eq!(rows[0]["source"], "web");
    let by_ip = fx
        .call("GET", &format!("{BASE}/events?ip=203.0.113.31"), None)
        .await;
    let rows = items(&by_ip);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["source"], "provisioning");
    let remembered = fx
        .call("GET", &format!("{BASE}/events?outcome=ricordato"), None)
        .await;
    expect(&remembered, StatusCode::OK, "ricordato");
    assert!(items(&remembered).is_empty());
    let bad = fx
        .call("GET", &format!("{BASE}/events?outcome=boh"), None)
        .await;
    expect_invalid(&bad, "outcome", "outcome=boh");
    let text = first.body.to_string() + &second.body.to_string();
    assert!(!text.contains("777777"));
    assert!(!text.to_lowercase().contains("token"));

    // L'anello si riempie: il cursore della prima pagina (seq 2) è uscito.
    for _ in 0..yggdrasil_server::security::detector::MAX_EVENTS {
        yggdrasil_server::security::runner::handle_observation(
            fx.state(),
            Observation::WebLogin(ip("127.0.0.1")),
        )
        .await;
    }
    let gone = fx
        .call(
            "GET",
            &format!("{BASE}/events?limit=2&cursor={cursor}"),
            None,
        )
        .await;
    expect(&gone, StatusCode::OK, "cursore uscito");
    assert!(items(&gone).is_empty());
    assert!(gone.body["next_cursor"].is_null());
    let bad = fx
        .call("GET", &format!("{BASE}/events?cursor=non-base64!"), None)
        .await;
    expect(&bad, StatusCode::BAD_REQUEST, "cursore illeggibile");
    assert_eq!(bad.field(), Some("cursor"));
}

// -------------------------------------------------------------- regole ----

#[tokio::test]
async fn rules_view_has_v1_names() {
    let fx = fixture().await;
    let reply = fx.call("GET", &format!("{BASE}/rules"), None).await;
    expect(&reply, StatusCode::OK, "regole");
    let current = reply.body;
    assert_eq!(current["sip_password"]["threshold"], 5);
    assert_eq!(current["ban_base_s"], 3600);
    assert_eq!(current["repeat_memory_s"], 86_400);
    assert!(current.get("recidive_s").is_none());
    assert!(current.get("networks").is_none());
    assert!(current.get("access").is_none());
}

/// Ogni variante di `SecurityError` sul campo che la causa; nulla scritto.
#[tokio::test]
async fn rules_patch_errors_on_field() {
    let fx = fixture().await;
    let uri = format!("{BASE}/rules");
    let mut cases = Vec::new();
    for rule in ["sip_password", "sip_scan", "web_login", "prov_scan"] {
        cases.push((
            json!({rule: {"enabled": true, "threshold": 0, "window_min": 10}}),
            format!("{rule}.threshold"),
        ));
        cases.push((
            json!({rule: {"enabled": true, "threshold": 1001, "window_min": 10}}),
            format!("{rule}.threshold"),
        ));
        cases.push((
            json!({rule: {"enabled": true, "threshold": 3, "window_min": 1441}}),
            format!("{rule}.window_min"),
        ));
    }
    cases.push((json!({"ban_base_s": 59}), "ban_base_s".to_string()));
    cases.push((json!({"ban_max_s": 3599}), "ban_max_s".to_string()));
    cases.push((
        json!({"repeat_memory_s": 2_592_001}),
        "repeat_memory_s".to_string(),
    ));
    cases.push((
        json!({"ban_base_s": 604_800, "ban_max_s": 3600}),
        "ban_base_s".to_string(),
    ));
    cases.push((json!({"ban_base_s": null}), "ban_base_s".to_string()));
    cases.push((json!({"sip_scan": null}), "sip_scan".to_string()));
    for (body, field) in &cases {
        let reply = fx.call("PATCH", &uri, Some(body.clone())).await;
        expect_invalid(&reply, field, &body.to_string());
    }
    let reply = fx.call("PATCH", &uri, Some(json!({}))).await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "corpo vuoto");
    let reply = fx
        .call("PATCH", &uri, Some(json!({"sip_scan": {"enabled": true}})))
        .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "regola parziale");
    let reply = fx
        .call("PATCH", &uri, Some(json!({"recidive_s": 3600})))
        .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "nome di oggi");
    let saved = load_settings(&fx.state().mongo.control()).await.unwrap();
    assert_eq!(
        saved,
        yggdrasil_telephony::security::SecuritySettings::default()
    );
    assert!(fx.audit().await.is_empty());
}

/// Solo `ban_base_s`: il resto resta com'era (anche `prov_scan` cambiato
/// prima); una voce `security.settings.set` per `PATCH`.
#[tokio::test]
async fn rules_patch_keeps_absent() {
    let fx = fixture().await;
    let uri = format!("{BASE}/rules");
    let reply = fx
        .call(
            "PATCH",
            &uri,
            Some(json!({"prov_scan": {"enabled": false, "threshold": 4, "window_min": 30}})),
        )
        .await;
    expect(&reply, StatusCode::OK, "prov_scan");
    assert_eq!(reply.body["prov_scan"]["threshold"], 4);
    let before = fx.call("GET", &uri, None).await.body;

    let reply = fx
        .call("PATCH", &uri, Some(json!({"ban_base_s": 1800})))
        .await;
    expect(&reply, StatusCode::OK, "ban_base_s");
    let mut expected = before.clone();
    expected["ban_base_s"] = json!(1800);
    assert_eq!(reply.body, expected);
    assert_eq!(fx.call("GET", &uri, None).await.body, expected);
    let saved = fx.state().security.snapshot().settings.clone();
    assert_eq!(saved.ban_base_s, 1800);
    assert_eq!(saved.prov_scan.threshold, 4);
    assert!(!saved.prov_scan.enabled);
    let entries = fx.audit().await;
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|e| e.action == "security.settings.set" && e.subject == "regole")
    );
}

#[tokio::test]
async fn rules_change_is_audited_without_values_in_subject() {
    let fx = fixture().await;
    let reply = fx
        .call(
            "POST",
            &format!("{BASE}/networks"),
            Some(json!({"network": "203.0.113.0/24", "zone": "fidata"})),
        )
        .await;
    expect(&reply, StatusCode::CREATED, "rete");
    let reply = fx
        .call(
            "PATCH",
            &format!("{BASE}/rules"),
            Some(json!({
                "sip_password": {"enabled": true, "threshold": 8, "window_min": 10},
                "ban_base_s": 7200,
                "repeat_memory_s": 7200,
            })),
        )
        .await;
    expect(&reply, StatusCode::OK, "regole");
    assert_eq!(reply.body["sip_password"]["threshold"], 8);
    assert_eq!(reply.body["repeat_memory_s"], 7200);
    // Le regole non toccano reti e accesso.
    assert_eq!(fx.state().security.snapshot().networks.len(), 1);
    let snap = fx.state().security.snapshot();
    assert_eq!(snap.settings.sip_password.threshold, 8);
    assert_eq!(snap.settings.recidive_s, 7200);

    let entries = fx.audit().await;
    let last = entries.last().unwrap();
    assert_eq!(last.action, "security.settings.set");
    assert_eq!(last.subject, "regole");
    assert_eq!(last.ip.as_deref(), Some(OWN_IP));
}

/// `patch_settings` dà le regole riscritte e il campo v1 dell'errore.
#[tokio::test]
async fn patch_settings_service_maps_fields() {
    let fx = fixture().await;
    let ctx = fx.ctx(Some(OWN_IP));
    let rules = service::patch_settings(
        fx.state(),
        &ctx,
        service::RulesPatch {
            ban_max_s: Some(7200),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(rules.ban_max_s, 7200);
    assert_eq!(rules.ban_base_s, 3600);
    let error = service::patch_settings(
        fx.state(),
        &ctx,
        service::RulesPatch {
            recidive_s: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            yggdrasil_server::services::ServiceError::Invalid {
                field: "repeat_memory_s",
                ..
            }
        ),
        "{error:?}"
    );
    let access = service::patch_access(
        fx.state(),
        &ctx,
        service::AccessPatch {
            web_tenant: Some(Access::TrustedOnly),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(access.web_tenant, Access::TrustedOnly);
    assert_eq!(access.sip, Access::All);
}

// ------------------------------------------------------------ controllo ----

#[tokio::test]
async fn check_report_object() {
    let fx = fixture().await;
    let uri = format!("{BASE}/check");
    if yggdrasil_server::security::check::runtime_config().is_none() {
        let reply = fx.call("GET", &uri, None).await;
        expect(
            &reply,
            StatusCode::SERVICE_UNAVAILABLE,
            "senza configurazione",
        );
        assert_eq!(reply.code(), "unavailable");
    }
    let logs = tempfile::tempdir().unwrap();
    yggdrasil_server::security::check::set_config(test_config(logs.path()));
    let reply = fx.call("GET", &uri, None).await;
    expect(&reply, StatusCode::OK, "controllo");
    assert_eq!(reply.body.as_object().unwrap().len(), 1);
    let list = reply.body["checks"].as_array().unwrap();
    assert!(list.len() >= 12, "{list:?}");
    for row in list {
        assert!(row["id"].is_number());
        assert!(["ok", "avviso", "errore"].contains(&row["level"].as_str().unwrap()));
        assert!(!row["title"].as_str().unwrap().is_empty());
        assert!(row["remedy"].is_string());
    }
    let ids: Vec<u64> = list.iter().map(|r| r["id"].as_u64().unwrap()).collect();
    assert_eq!(&ids[..10], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
}

// --------------------------------------------------------------- comuni ----

/// Le sei voci `security.*` con l'amministratore e l'IP di `x-test-ip`.
#[tokio::test]
async fn audit_platform_entries() {
    let fx = fixture().await;
    let client = "192.0.2.200";
    let created = fx
        .call_from(
            client,
            "POST",
            &format!("{BASE}/bans"),
            Some(json!({"ip": "203.0.113.9", "duration_s": 600})),
        )
        .await;
    expect(&created, StatusCode::CREATED, "blocco");
    let id = created.body["id"].as_str().unwrap().to_string();
    let steps = [
        (
            "POST",
            format!("{BASE}/networks"),
            Some(json!({"network": "203.0.113.0/24", "zone": "fidata"})),
        ),
        ("DELETE", format!("{BASE}/networks/203.0.113.0%2F24"), None),
        (
            "PATCH",
            format!("{BASE}/access"),
            Some(json!({"web_tenant": "solo_fidate"})),
        ),
        ("DELETE", format!("{BASE}/bans/{id}"), None),
        (
            "PATCH",
            format!("{BASE}/rules"),
            Some(json!({"ban_max_s": 7200})),
        ),
    ];
    for (method, uri, body) in steps {
        let reply = fx.call_from(client, method, &uri, body).await;
        assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
    }
    let entries = fx.audit().await;
    let actions: Vec<_> = entries
        .iter()
        .map(|e| (e.action.as_str(), e.subject.as_str()))
        .collect();
    assert_eq!(
        actions,
        [
            ("security.ban.add", "203.0.113.9"),
            ("security.network.add", "203.0.113.0/24"),
            ("security.network.remove", "203.0.113.0/24"),
            ("security.access.set", "web_tenant"),
            ("security.ban.remove", "203.0.113.9"),
            ("security.settings.set", "regole"),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.user, fx.admin_id);
        assert_eq!(entry.ip.as_deref(), Some(client));
    }
    // Le letture non scrivono audit.
    for path in ["networks", "access", "bans", "events", "rules"] {
        let reply = fx.call("GET", &format!("{BASE}/{path}"), None).await;
        expect(&reply, StatusCode::OK, path);
    }
    assert_eq!(fx.audit().await.len(), 6);
}

#[test]
fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let paths = document["paths"].as_object().unwrap();
    let routes = [
        ("get", "/networks", false),
        ("post", "/networks", true),
        ("get", "/networks/{network}", false),
        ("delete", "/networks/{network}", true),
        ("get", "/access", false),
        ("patch", "/access", true),
        ("get", "/bans", false),
        ("post", "/bans", true),
        ("get", "/bans/{id}", false),
        ("delete", "/bans/{id}", true),
        ("get", "/events", false),
        ("get", "/rules", false),
        ("patch", "/rules", true),
        ("get", "/check", false),
    ];
    let documented: usize = paths
        .iter()
        .filter(|(path, _)| path.starts_with(BASE))
        .map(|(_, item)| item.as_object().unwrap().len())
        .sum();
    assert_eq!(documented, routes.len());
    for (method, suffix, write) in routes {
        let path = format!("{BASE}{suffix}");
        let operation = &paths[&path][method];
        assert!(operation.is_object(), "{method} {path} assente");
        assert_eq!(operation["tags"], json!(["platform"]), "{method} {path}");
        assert_eq!(
            operation["security"],
            json!([{"platform_session": []}]),
            "{method} {path}"
        );
        let responses = &operation["responses"];
        assert!(responses.get("401").is_some(), "{method} {path} senza 401");
        assert!(responses.get("429").is_none(), "{method} {path} con 429");
        assert_eq!(
            responses.get("403").is_some(),
            write,
            "{method} {path}: 403 solo sulle scritture"
        );
    }
    let schemas = document["components"]["schemas"].as_object().unwrap();
    for name in [
        "NetworkView",
        "AccessView",
        "BanView",
        "SecurityEventView",
        "RulesView",
        "CheckReport",
        "CheckResult",
        "CheckLevel",
        "RuleSettings",
        "NetworkCreateBody",
        "AccessPatchBody",
        "BanCreateBody",
        "RulesPatchBody",
        "Zone",
        "Access",
        "BanScope",
        "BanRule",
        "RuleId",
    ] {
        assert!(schemas.contains_key(name), "schema {name} assente");
    }
}
