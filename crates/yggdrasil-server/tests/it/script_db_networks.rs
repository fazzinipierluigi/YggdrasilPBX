//! Lista della piattaforma per i database degli script (Task 5 del piano dei
//! database, spec §14 e §25): rotte 13 e 14 della v1, validazione, rifiuto
//! del MongoDB del centralino, cache in `ScriptsShared.db_networks`, audit
//! `script_db.networks.set`, documento in `platform_config`. Con MongoDB:
//! sotto `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, TEST_IP, config_fixture, send, send_raw};

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::scripts::db::own_mongo;
use yggdrasil_server::services::platform_audit;
use yggdrasil_server::services::script_db_networks;
use yggdrasil_telephony::security::Cidr;
use yggdrasil_telephony::settings::PLATFORM_CONFIG_COLLECTION;

const URI: &str = "/api/v1/platform/script-db-networks";

struct Env {
    cfx: ConfigFx,
    router: Router,
    platform: Auth,
}

/// Il MongoDB del centralino già risolto (senza coppie), come dopo il primo
/// giro dell'avvio: la lista accetta voci.
async fn env() -> Env {
    let env = unresolved_env().await;
    own_mongo::set(&env.cfx.state().scripts, Vec::new());
    env
}

/// Il MongoDB del centralino mai risolto: chiuso per difetto.
async fn unresolved_env() -> Env {
    let cfx = config_fixture().await;
    let router = cfx.router_with_client();
    let platform = Auth::Cookie(cfx.platform_cookie().await);
    Env {
        cfx,
        router,
        platform,
    }
}

impl Env {
    async fn call_as(&self, auth: &Auth, method: &str, body: Option<Value>) -> Reply {
        send_raw(
            &self.router,
            method,
            URI,
            auth,
            &[("x-test-ip", TEST_IP)],
            body.map(|body| body.to_string()),
        )
        .await
    }

    async fn put(&self, body: Value) -> Reply {
        self.call_as(&self.platform, "PUT", Some(body)).await
    }

    async fn get(&self) -> Reply {
        send(&self.router, "GET", URI, &self.platform, None).await
    }

    fn cached(&self) -> Vec<(String, Vec<u16>, Option<Vec<String>>)> {
        self.cfx
            .state()
            .scripts
            .db_networks
            .read()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry.network.to_string(),
                    entry.ports.clone(),
                    entry.tenants.clone(),
                )
            })
            .collect()
    }
}

#[tokio::test]
async fn platform_db_networks_roundtrip() {
    let env = env().await;
    let empty = env.get().await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert_eq!(empty.body, json!({"networks": []}));

    let saved = env
        .put(json!({"networks": [
            {"network": "127.0.0.1/32", "ports": [3306], "tenants": ["acme"]},
            {"network": "10.20.0.9/24", "ports": [5432, 1433, 5432], "tenants": null},
            {"network": "169.254.10.0/24", "ports": [27017], "tenants": null},
            {"network": "fe80::/64", "ports": [5432], "tenants": null},
            {"network": "::1", "ports": [3306], "tenants": null},
        ]}))
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    // Bit dell'host azzerati, porte senza doppioni.
    let expected = json!({"networks": [
        {"network": "127.0.0.1/32", "ports": [3306], "tenants": ["acme"]},
        {"network": "10.20.0.0/24", "ports": [5432, 1433], "tenants": null},
        {"network": "169.254.10.0/24", "ports": [27017], "tenants": null},
        {"network": "fe80::/64", "ports": [5432], "tenants": null},
        {"network": "::1/128", "ports": [3306], "tenants": null},
    ]});
    assert_eq!(saved.body, expected);
    assert_eq!(env.get().await.body, expected);

    // Documento `_id: "script_db_networks"` di `platform_config` (§14.1).
    let stored = env
        .cfx
        .state()
        .mongo
        .control()
        .collection::<Document>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": "script_db_networks" })
        .await
        .unwrap()
        .expect("documento della lista");
    let stored: Value = serde_json::to_value(&stored).unwrap();
    assert_eq!(stored["networks"][0]["network"], "127.0.0.1/32");
    assert_eq!(stored["networks"][0]["ports"], json!([3306]));
    assert_eq!(stored["networks"][0]["tenants"], json!(["acme"]));
    assert_eq!(stored["networks"][1]["tenants"], Value::Null);

    // Audit con il soggetto `rete porte tenant; …` e l'IP.
    let audit = platform_audit::list(&env.cfx.state().mongo.control())
        .await
        .unwrap();
    let entry = audit
        .iter()
        .find(|entry| entry.action == "script_db.networks.set")
        .expect("voce d'audit");
    assert_eq!(entry.action, platform_audit::SCRIPT_DB_NETWORKS_SET);
    assert_eq!(entry.ip.as_deref(), Some(TEST_IP));
    assert_eq!(
        entry.subject,
        "127.0.0.1/32 3306 [acme]; 10.20.0.0/24 5432,1433 [tutti]; \
         169.254.10.0/24 27017 [tutti]; fe80::/64 5432 [tutti]; ::1/128 3306 [tutti]"
    );

    // Un elenco vuoto toglie tutto.
    let closed = env.put(json!({"networks": []})).await;
    assert_eq!(closed.status, StatusCode::OK, "{}", closed.body);
    assert_eq!(closed.body, json!({"networks": []}));
    let audit = platform_audit::list(&env.cfx.state().mongo.control())
        .await
        .unwrap();
    assert!(
        audit
            .iter()
            .any(|entry| entry.action == "script_db.networks.set" && entry.subject == "nessuna")
    );
}

#[tokio::test]
async fn platform_db_networks_validation() {
    let env = env().await;
    let many: Vec<Value> = (0..51)
        .map(|n| json!({"network": format!("10.{n}.0.0/16"), "ports": [5432], "tenants": null}))
        .collect();
    let eleven: Vec<u16> = (5000..5011).collect();
    let bad = [
        // Non è un CIDR.
        json!({"networks": [{"network": "boh", "ports": [5432], "tenants": null}]}),
        // Pubblico: già raggiungibile.
        json!({"networks": [{"network": "8.8.8.0/24", "ports": [5432], "tenants": null}]}),
        // Gli altri `Forbidden`: mai.
        json!({"networks": [{"network": "0.0.0.0/8", "ports": [5432], "tenants": null}]}),
        json!({"networks": [{"network": "224.0.0.0/4", "ports": [5432], "tenants": null}]}),
        json!({"networks": [{"network": "::/128", "ports": [5432], "tenants": null}]}),
        // Reti miste: interna e loopback, loopback e pubblica, interna e
        // pubblica, link-local e pubblica, loopback IPv6 e indirizzo nullo.
        json!({"networks": [{"network": "96.0.0.0/3", "ports": [5432], "tenants": null}]}),
        json!({"networks": [{"network": "126.0.0.0/7", "ports": [5432], "tenants": null}]}),
        json!({"networks": [{"network": "10.0.0.0/7", "ports": [5432], "tenants": null}]}),
        json!({"networks": [{"network": "169.254.0.0/15", "ports": [5432], "tenants": null}]}),
        json!({"networks": [{"network": "::/127", "ports": [5432], "tenants": null}]}),
        // Porte: mancanti, vuote, 11, zero.
        json!({"networks": [{"network": "10.0.0.0/8", "tenants": null}]}),
        json!({"networks": [{"network": "10.0.0.0/8", "ports": [], "tenants": null}]}),
        json!({"networks": [{"network": "10.0.0.0/8", "ports": eleven, "tenants": null}]}),
        json!({"networks": [{"network": "10.0.0.0/8", "ports": [0], "tenants": null}]}),
        // Tenant: sconosciuto o elenco vuoto.
        json!({"networks": [{"network": "10.0.0.0/8", "ports": [5432], "tenants": ["inesistente"]}]}),
        json!({"networks": [{"network": "10.0.0.0/8", "ports": [5432], "tenants": []}]}),
        // Voce ripetuta.
        json!({"networks": [
            {"network": "10.0.0.0/8", "ports": [5432], "tenants": null},
            {"network": "10.0.0.0/8", "ports": [5432], "tenants": null},
        ]}),
        // 51 voci.
        json!({"networks": many}),
        // Corpo: campo sconosciuto, `networks` assente o nullo, porta
        // fuori dall'intervallo.
        json!({"networks": [{"network": "10.0.0.0/8", "ports": [5432], "tenants": null, "x": 1}]}),
        json!({}),
        json!({"networks": null}),
        json!({"networks": [{"network": "10.0.0.0/8", "ports": [70000], "tenants": null}]}),
    ];
    for body in bad {
        let reply = env.put(body.clone()).await;
        let shown = body.to_string().chars().take(100).collect::<String>();
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{shown}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{shown}");
    }
    assert_eq!(
        env.get().await.body,
        json!({"networks": []}),
        "nessun rifiuto ha scritto"
    );
    assert!(env.cached().is_empty());
    // Una voce con lo stesso CIDR ma porte o tenant diversi non è un
    // doppione.
    let ok = env
        .put(json!({"networks": [
            {"network": "10.0.0.0/8", "ports": [5432], "tenants": null},
            {"network": "10.0.0.0/8", "ports": [3306], "tenants": ["acme"]},
        ]}))
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
}

#[tokio::test]
async fn platform_db_networks_reject_own_mongo() {
    let env = env().await;
    own_mongo::set(
        &env.cfx.state().scripts,
        vec![
            (IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9)), 27017),
            (IpAddr::V4(Ipv4Addr::LOCALHOST), 27018),
        ],
    );
    for body in [
        json!({"networks": [{"network": "10.9.9.0/24", "ports": [5432, 27017], "tenants": null}]}),
        json!({"networks": [{"network": "127.0.0.0/8", "ports": [27018], "tenants": ["acme"]}]}),
        json!({"networks": [{"network": "::ffff:127.0.0.1", "ports": [27018], "tenants": null}]}),
        // Forme IPv6 che contengono l'IPv4 del MongoDB.
        json!({"networks": [{"network": "::a09:909/128", "ports": [27017], "tenants": null}]}),
        json!({"networks": [{"network": "64:ff9b::a09:900/120", "ports": [27017], "tenants": null}]}),
        json!({"networks": [{"network": "2002:a09:909::/48", "ports": [27017], "tenants": null}]}),
    ] {
        let reply = env.put(body.clone()).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field(), Some("networks"));
        let message = reply.body["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("comprende il MongoDB del centralino"),
            "{message}"
        );
    }
    // La stessa rete con un'altra porta, o un altro indirizzo con la porta
    // del MongoDB, va bene.
    let ok = env
        .put(json!({"networks": [
            {"network": "10.9.9.0/24", "ports": [5432], "tenants": null},
            {"network": "10.9.8.0/24", "ports": [27017], "tenants": null},
            {"network": "127.0.0.1", "ports": [27017], "tenants": null},
        ]}))
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
}

#[tokio::test]
async fn platform_db_networks_tenant_session_forbidden() {
    let env = env().await;
    let (_, admin) = env.cfx.admin().await;
    // Come le reti dei webhook: senza sessione della piattaforma, o con
    // quella di un tenant, 401.
    for auth in [&Auth::None, &admin] {
        for (method, body) in [
            ("GET", None),
            (
                "PUT",
                Some(
                    json!({"networks": [{"network": "10.0.0.0/8", "ports": [5432], "tenants": null}]}),
                ),
            ),
        ] {
            let reply = env.call_as(auth, method, body).await;
            assert_eq!(
                reply.status,
                StatusCode::UNAUTHORIZED,
                "{method}: {}",
                reply.body
            );
            assert_eq!(reply.code(), "unauthenticated");
        }
    }
    // Senza `ClientAddr`: 403 sulla scrittura.
    let plain = env.cfx.router();
    let no_client = send(
        &plain,
        "PUT",
        URI,
        &env.platform,
        Some(json!({"networks": []})),
    )
    .await;
    assert_eq!(
        no_client.status,
        StatusCode::FORBIDDEN,
        "{}",
        no_client.body
    );
    assert_eq!(env.get().await.body, json!({"networks": []}));
}

#[tokio::test]
async fn platform_db_networks_cache_updates() {
    let env = env().await;
    assert!(env.cached().is_empty());
    let saved = env
        .put(json!({"networks": [
            {"network": "127.0.0.1/32", "ports": [3306], "tenants": ["acme"]},
            {"network": "192.168.1.0/24", "ports": [5432], "tenants": null},
        ]}))
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(
        env.cached(),
        vec![
            (
                "127.0.0.1/32".to_string(),
                vec![3306],
                Some(vec!["acme".to_string()])
            ),
            ("192.168.1.0/24".to_string(), vec![5432], None),
        ]
    );
    // Lettura all'avvio: la cache svuotata si riempie dal documento.
    *env.cfx.state().scripts.db_networks.write().unwrap() = Arc::new(Vec::new());
    yggdrasil_server::services::script_db_networks::load(env.cfx.state()).await;
    assert_eq!(env.cached().len(), 2);
    assert_eq!(
        env.cfx.state().scripts.db_networks.read().unwrap()[0].network,
        Cidr::parse("127.0.0.1/32").unwrap()
    );
    let closed = env.put(json!({"networks": []})).await;
    assert_eq!(closed.status, StatusCode::OK);
    assert!(env.cached().is_empty());
}

#[tokio::test]
async fn platform_db_networks_openapi() {
    let document = serde_json::to_value(openapi()).unwrap();
    for method in ["get", "put"] {
        let operation = &document["paths"][URI][method];
        assert_eq!(operation["tags"], json!(["platform"]), "{method}");
        assert_eq!(operation["security"], json!([{"platform_session": []}]));
    }
    let schemas = &document["components"]["schemas"];
    for name in ["ScriptDbNetworksBody", "ScriptDbNetworkBody"] {
        assert!(schemas[name].is_object(), "schema {name}");
    }
}

#[tokio::test]
async fn platform_db_networks_never_resolved_fails_closed() {
    let env = unresolved_env().await;
    assert!(!own_mongo::resolved(&env.cfx.state().scripts));
    for network in ["10.0.0.0/8", "127.0.0.1", "169.254.0.0/16", "fd00::/8"] {
        let reply = env
            .put(json!({"networks": [{"network": network, "ports": [5432], "tenants": null}]}))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{network}: {}",
            reply.body
        );
        assert_eq!(reply.field(), Some("networks"));
        assert_eq!(
            reply.body["error"]["message"],
            script_db_networks::OWN_MONGO_UNKNOWN_TEXT
        );
    }
    // La lista vuota chiude e quindi si accetta.
    let empty = env.put(json!({"networks": []})).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    // Ogni destinazione è `Unknown` finché il MongoDB non si risolve.
    let scripts = &env.cfx.state().scripts;
    assert_eq!(
        own_mongo::check(scripts, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), 5432),
        own_mongo::OwnMongoCheck::Unknown
    );
    // Il primo giro con un URI risolvibile apre la lista.
    assert!(script_db_networks::refresh_once(env.cfx.state(), "mongodb://10.9.9.9:27017/x").await);
    assert_eq!(
        own_mongo::check(scripts, IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9)), 27017),
        own_mongo::OwnMongoCheck::Own
    );
    let ok = env
        .put(json!({"networks": [{"network": "10.0.0.0/8", "ports": [5432], "tenants": null}]}))
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
}

/// `first_refresh` e `run`: il primo giro riempie la cache e `own_mongo`,
/// `run` si ferma con lo spegnimento.
#[tokio::test]
async fn platform_db_networks_run_refreshes_and_stops() {
    let env = unresolved_env().await;
    let state = env.cfx.state().clone();
    let uri = "mongodb://utente:segreto@10.9.9.9:27017,[fd00::9]:27018/x".to_string();
    script_db_networks::first_refresh(&state, &uri).await;
    assert!(own_mongo::resolved(&state.scripts));
    assert_eq!(
        *own_mongo::current(&state.scripts),
        vec![
            (IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9)), 27017),
            ("fd00::9".parse::<IpAddr>().unwrap(), 27018),
        ]
    );
    let task = tokio::spawn(script_db_networks::run(state.clone(), uri));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    state.shutdown.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .expect("run si ferma con lo spegnimento")
        .unwrap();
}
