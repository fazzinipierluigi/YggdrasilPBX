//! Servizio degli script con i permessi di database (Task 4 del piano dei
//! database, spec `2026-12-19-phase5-db-design.md` §12.4, §13, §24, §25):
//! stringa di connessione validata nel portafoglio senza ripeterla,
//! `Vault: Scrittura` per i permessi e per gli host che citano, host della
//! stringa coperti dal permesso e da `network`, limiti, `problems`,
//! riferimenti del portafoglio, loopback ammesso solo dalla lista della
//! piattaforma, limiti nella vista della sandbox e OpenAPI. Con MongoDB:
//! sotto `flock`.

use crate::scripts_service::{Sx, input, sfx};

use std::sync::Arc;

use mongodb::bson::{Document, doc, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::scripts::db::ScriptDbNetwork;
use yggdrasil_server::services::scripts::{self, ScriptDetail, ScriptPatchInput};
use yggdrasil_server::services::vault::{self, NewVaultSecret};
use yggdrasil_server::services::{ServiceError, secret_in_use_users};
use yggdrasil_telephony::security::Cidr;
use yggdrasil_vault::store::StoredValue;
use yggdrasil_vault::{SecretKind, VAULT_SECRETS_COLLECTION};
use zeroize::Zeroizing;

const CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";
/// Password di prova: non deve comparire in nessun errore.
const PASSWORD_MARK: &str = "PW-MARCATORE-3b9e";
const PG_URI: &str = "postgres://crm:PW-MARCATORE-3b9e@db.example.com/crm?sslmode=verify-full";

async fn add_secret(sx: &Sx, name: &str, kind: SecretKind, value: &str) -> String {
    try_secret(sx, name, kind, value).await.unwrap()
}

async fn try_secret(
    sx: &Sx,
    name: &str,
    kind: SecretKind,
    value: &str,
) -> Result<String, ServiceError> {
    vault::create(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        NewVaultSecret {
            name: name.to_string(),
            description: String::new(),
            kind,
            username: (kind == SecretKind::Basic).then(|| "utente".to_string()),
            value: Zeroizing::new(value.to_string()),
        },
    )
    .await
    .map(|view| view.id)
}

async fn update(
    sx: &Sx,
    id: &str,
    patch: Value,
    may_use_secrets: bool,
) -> Result<ScriptDetail, ServiceError> {
    scripts::update(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        id,
        serde_json::from_value::<ScriptPatchInput>(patch).unwrap(),
        may_use_secrets,
    )
    .await
}

/// Uno script con il permesso `crm` sul segreto `secret` e l'host
/// `db.example.com` in `network` con lo schema di PostgreSQL.
fn with_db(name: &str, secret: &str) -> Value {
    json!({
        "name": name,
        "code": CODE,
        "network": [{"host": "db.example.com", "scheme": "postgres"},
                    {"host": "crm.example.com", "scheme": "https"}],
        "databases": [{"name": "crm", "secret_id": secret, "hosts": ["db.example.com"]}]
    })
}

/// Le righe di un 422 `FieldRows` sul campo atteso.
fn rows_of(error: ServiceError, expected: &str) -> Vec<(String, String)> {
    let ServiceError::FieldRows { field, rows, .. } = error else {
        panic!("atteso FieldRows su {expected}: {error:?}");
    };
    assert_eq!(field, expected);
    rows.into_iter()
        .map(|row| (row.path, row.message))
        .collect()
}

fn set_db_networks(sx: &Sx, networks: Vec<ScriptDbNetwork>) {
    *sx.state.scripts.db_networks.write().unwrap() = Arc::new(networks);
}

#[tokio::test]
async fn vault_database_value_invalid_is_422_without_value() {
    let sx = sfx(false).await;
    for bad in [
        format!("mongodb+srv://crm:{PASSWORD_MARK}@cluster.example.com/crm"),
        format!("postgres://crm:{PASSWORD_MARK}@db.example.com/crm?sslmode={PASSWORD_MARK}"),
        format!("postgres://crm:{PASSWORD_MARK}@db.example.com,db2.example.com/crm"),
        format!("mysql://crm:{PASSWORD_MARK}@db.example.com/x?prefer_socket=true"),
        format!("crm:{PASSWORD_MARK}@db.example.com"),
    ] {
        let error = try_secret(&sx, "db", SecretKind::Database, &bad)
            .await
            .unwrap_err();
        let ServiceError::Invalid { field, message } = &error else {
            panic!("atteso Invalid: {error:?}");
        };
        assert_eq!(*field, "value");
        assert!(!message.contains(PASSWORD_MARK), "{message}");
        assert!(!message.contains("db.example.com"), "{message}");
        assert!(!format!("{error:?}").contains(PASSWORD_MARK));
    }
    // Il nome dell'opzione sì, il valore no.
    let error = try_secret(
        &sx,
        "db",
        SecretKind::Database,
        "mysql://db.example.com/x?sslmode=disable",
    )
    .await
    .unwrap_err();
    let ServiceError::Invalid { message, .. } = &error else {
        panic!("atteso Invalid: {error:?}");
    };
    assert!(message.contains("`sslmode`"), "{message}");
    assert!(!message.contains("disable"), "{message}");

    // Una stringa valida si salva; la sostituzione con una non valida è 422.
    let id = add_secret(&sx, "db", SecretKind::Database, PG_URI).await;
    let error = vault::set_value(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        &id,
        Zeroizing::new(format!("redis://x:{PASSWORD_MARK}@db.example.com/0")),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, ServiceError::Invalid { field: "value", message }
            if !message.contains(PASSWORD_MARK)),
        "{error:?}"
    );
    // Gli altri tipi non passano dal parser.
    add_secret(&sx, "tok", SecretKind::Token, "qualunque-valore").await;
    // Nessuna voce d'audit porta la password.
    let entries = yggdrasil_server::services::audit::list(&sx.tenant().db)
        .await
        .unwrap();
    assert!(!format!("{entries:?}").contains(PASSWORD_MARK));
}

#[tokio::test]
async fn script_databases_need_vault_write() {
    let sx = sfx(false).await;
    let secret = add_secret(&sx, "db", SecretKind::Database, PG_URI).await;
    let other = add_secret(
        &sx,
        "db2",
        SecretKind::Database,
        "postgres://crm:pw@db.example.com/altro",
    )
    .await;
    // Creazione con `databases`: 403 senza `Vault: Scrittura`.
    assert!(matches!(
        sx.create(input(with_db("con_db", &secret)), false).await,
        Err(ServiceError::Forbidden)
    ));
    let created = sx
        .create(input(with_db("con_db", &secret)), true)
        .await
        .unwrap();
    assert_eq!(created.databases.len(), 1);
    assert_eq!(created.databases[0].name, "crm");
    assert_eq!(created.databases[0].secret_id, secret);
    let id = created.id.clone();
    let grant = |secret: &str| {
        json!([{"name": "crm", "secret_id": secret,
                                       "hosts": ["db.example.com"]}])
    };
    // Aggiunta, cambio, rimozione: 403 senza `Vault: Scrittura`.
    let two = json!([{"name": "crm", "secret_id": secret, "hosts": ["db.example.com"]},
                     {"name": "crm2", "secret_id": other, "hosts": ["db.example.com"]}]);
    for patch in [
        json!({"databases": two}),
        json!({"databases": grant(&other)}),
        json!({"databases": []}),
    ] {
        assert!(
            matches!(
                update(&sx, &id, patch.clone(), false).await,
                Err(ServiceError::Forbidden)
            ),
            "{patch}"
        );
    }
    // Rimozione da `network` di un host citato da un permesso di database:
    // 403 (anche se poi sarebbe un 422).
    assert!(matches!(
        update(
            &sx,
            &id,
            json!({"network": [{"host": "crm.example.com", "scheme": "https"}]}),
            false
        )
        .await,
        Err(ServiceError::Forbidden)
    ));
    // Cambio della porta dell'host citato: 403.
    assert!(matches!(
        update(
            &sx,
            &id,
            json!({"network": [{"host": "db.example.com", "scheme": "postgres", "port": 6543},
                               {"host": "crm.example.com", "scheme": "https"}]}),
            false
        )
        .await,
        Err(ServiceError::Forbidden)
    ));
    // Il solo codice, o un host non citato, no.
    let changed = update(
        &sx,
        &id,
        json!({"code": format!("// nuovo\n{CODE}")}),
        false,
    )
    .await
    .unwrap();
    assert_eq!(changed.revision, 2);
    update(
        &sx,
        &id,
        json!({"network": [{"host": "db.example.com", "scheme": "postgres"}]}),
        false,
    )
    .await
    .unwrap();
    // Con `Vault: Scrittura` il cambio passa.
    let changed = update(&sx, &id, json!({"databases": grant(&other)}), true)
        .await
        .unwrap();
    assert_eq!(changed.databases[0].secret_id, other);
    let entries = yggdrasil_server::services::audit::list(&sx.tenant().db)
        .await
        .unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == "script.update" && entry.subject == "con_db: databases"),
        "{entries:?}"
    );
    assert!(!format!("{entries:?}").contains(PASSWORD_MARK));
}

#[tokio::test]
async fn script_db_host_not_covered_is_422_without_host() {
    let sx = sfx(false).await;
    let uri = format!("postgres://crm:{PASSWORD_MARK}@segreto-host.example.com:6543/crm");
    let secret = add_secret(&sx, "db", SecretKind::Database, &uri).await;
    let check = |error: ServiceError| {
        let rows = rows_of(error, "databases");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "databases.0.hosts");
        assert_eq!(
            rows[0].1,
            "un host della stringa di connessione non è fra gli host del permesso"
        );
        assert!(!rows[0].1.contains("segreto-host"));
    };
    // L'host della stringa non è fra gli `hosts` del permesso.
    let body = json!({"name": "fuori", "code": CODE,
        "network": [{"host": "db.example.com", "scheme": "postgres"},
                    {"host": "segreto-host.example.com", "scheme": "postgres", "port": 6543}],
        "databases": [{"name": "crm", "secret_id": secret, "hosts": ["db.example.com"]}]});
    check(sx.create(input(body), true).await.unwrap_err());
    // In `hosts` ma in `network` con un'altra porta.
    let body = json!({"name": "porta", "code": CODE,
        "network": [{"host": "segreto-host.example.com", "scheme": "postgres"}],
        "databases": [{"name": "crm", "secret_id": secret,
                       "hosts": ["segreto-host.example.com"]}]});
    check(sx.create(input(body), true).await.unwrap_err());
    // In `network` con lo schema di un altro motore.
    let body = json!({"name": "schema", "code": CODE,
        "network": [{"host": "segreto-host.example.com", "scheme": "mysql", "port": 6543}],
        "databases": [{"name": "crm", "secret_id": secret,
                       "hosts": ["segreto-host.example.com"]}]});
    check(sx.create(input(body), true).await.unwrap_err());
    // Coperto: si salva.
    let body = json!({"name": "giusto", "code": CODE,
        "network": [{"host": "segreto-host.example.com", "scheme": "postgres", "port": 6543}],
        "databases": [{"name": "crm", "secret_id": secret,
                       "hosts": ["segreto-host.example.com"]}]});
    let created = sx.create(input(body), true).await.unwrap();
    assert!(
        !created
            .problems
            .iter()
            .any(|problem| problem.starts_with("db_")),
        "{:?}",
        created.problems
    );
    // MongoDB: ogni host della stringa, IPv6 compreso, nella forma del
    // permesso.
    let mongo = add_secret(
        &sx,
        "mongo",
        SecretKind::Database,
        "mongodb://app:pw@m1.example.com,[2001:DB8::5]:27018/crm?replicaSet=rs0",
    )
    .await;
    let body = json!({"name": "mongo", "code": CODE,
        "network": [{"host": "m1.example.com", "scheme": "mongodb"},
                    {"host": "2001:db8::5", "scheme": "mongodb", "port": 27018}],
        "databases": [{"name": "crm", "secret_id": mongo,
                       "hosts": ["m1.example.com", "2001:db8::5"]}]});
    sx.create(input(body), true).await.unwrap();
    let body = json!({"name": "mongo_meta", "code": CODE,
        "network": [{"host": "m1.example.com", "scheme": "mongodb"}],
        "databases": [{"name": "crm", "secret_id": mongo, "hosts": ["m1.example.com"]}]});
    let rows = rows_of(sx.create(input(body), true).await.unwrap_err(), "databases");
    assert_eq!(rows[0].0, "databases.0.hosts");
}

#[tokio::test]
async fn script_db_secret_of_kind_token_is_422() {
    let sx = sfx(false).await;
    let token = add_secret(&sx, "tok", SecretKind::Token, "abcdefghij0123456789").await;
    let rows = rows_of(
        sx.create(input(with_db("tok", &token)), true)
            .await
            .unwrap_err(),
        "databases",
    );
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "databases.0.secret_id");
    assert!(rows[0].1.contains("«database»"), "{rows:?}");
    // Un segreto che non c'è.
    let rows = rows_of(
        sx.create(input(with_db("manca", &ObjectId::new().to_hex())), true)
            .await
            .unwrap_err(),
        "databases",
    );
    assert_eq!(rows[0].0, "databases.0.secret_id");
    // E un segreto `database` resta vietato nelle credenziali.
    let database = add_secret(&sx, "db", SecretKind::Database, PG_URI).await;
    let body = json!({"name": "cred", "code": CODE,
        "network": [{"host": "crm.example.com", "scheme": "https"}],
        "credentials": [{"name": "crm", "secret_id": database, "mode": "bearer",
                         "hosts": ["crm.example.com"]}]});
    let rows = rows_of(
        sx.create(input(body), true).await.unwrap_err(),
        "credentials",
    );
    assert_eq!(rows[0].0, "credentials.0.secret_id");
}

#[tokio::test]
async fn script_db_limits_422() {
    let sx = sfx(false).await;
    let secret = add_secret(&sx, "db", SecretKind::Database, PG_URI).await;
    let grant = |name: &str| {
        json!({"name": name, "secret_id": secret,
                                    "hosts": ["db.example.com"]})
    };
    // 5 permessi.
    let mut body = with_db("cinque", &secret);
    body["databases"] = json!(
        ["a", "b", "c", "d", "e"]
            .iter()
            .map(|name| grant(name))
            .collect::<Vec<_>>()
    );
    let error = sx.create(input(body), true).await.unwrap_err();
    assert!(
        matches!(&error, ServiceError::Invalid { field: "databases", message }
            if message.contains('4')),
        "{error:?}"
    );
    // 4 sì.
    let mut body = with_db("quattro", &secret);
    body["databases"] = json!(
        ["a", "b", "c", "d"]
            .iter()
            .map(|name| grant(name))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        sx.create(input(body), true).await.unwrap().databases.len(),
        4
    );
    // 11 host.
    let hosts: Vec<String> = (1..=11).map(|n| format!("m{n}.example.com")).collect();
    let network: Vec<Value> = hosts
        .iter()
        .take(10)
        .map(|host| json!({"host": host, "scheme": "postgres"}))
        .collect();
    let body = json!({"name": "undici", "code": CODE, "network": network,
        "databases": [{"name": "crm", "secret_id": secret, "hosts": hosts}]});
    let rows = rows_of(sx.create(input(body), true).await.unwrap_err(), "databases");
    assert!(
        rows.iter()
            .any(|(path, message)| path == "databases.0.hosts" && message.contains("10")),
        "{rows:?}"
    );
    // Nome doppio, nome non valido, nessun host, host fuori da `network`.
    let mut body = with_db("doppio", &secret);
    body["databases"] = json!([grant("crm"), grant("crm"),
        {"name": "no-trattini", "secret_id": secret, "hosts": ["db.example.com"]},
        {"name": "vuoto", "secret_id": secret, "hosts": []}]);
    let rows = rows_of(sx.create(input(body), true).await.unwrap_err(), "databases");
    let paths: Vec<&str> = rows.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["databases.1.name", "databases.2.name", "databases.3.hosts"],
        "{rows:?}"
    );
    let mut body = with_db("fuori_rete", &secret);
    body["databases"][0]["hosts"] = json!(["crm.example.com"]);
    let rows = rows_of(sx.create(input(body), true).await.unwrap_err(), "databases");
    assert_eq!(rows[0].0, "databases.0.hosts.0");
}

#[tokio::test]
async fn script_db_problems() {
    let sx = sfx(false).await;
    let secret = add_secret(&sx, "db", SecretKind::Database, PG_URI).await;
    let created = sx
        .create(input(with_db("problemi", &secret)), true)
        .await
        .unwrap();
    let id = created.id.clone();
    let db_problems = |detail: &ScriptDetail| -> Vec<String> {
        detail
            .problems
            .iter()
            .filter(|problem| problem.starts_with("db_"))
            .cloned()
            .collect()
    };
    assert!(db_problems(&created).is_empty(), "{:?}", created.problems);

    // Host non più coperto dopo la sostituzione del valore.
    vault::set_value(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        &secret,
        Zeroizing::new("postgres://crm:pw@altro.example.com/crm".to_string()),
    )
    .await
    .unwrap();
    let got = scripts::get(&sx.state, sx.tenant(), &id).await.unwrap();
    assert_eq!(
        db_problems(&got),
        vec!["db_host_not_granted:crm".to_string()]
    );
    // Il solo codice si cambia comunque, senza `Vault: Scrittura`.
    let changed = update(&sx, &id, json!({"code": format!("// due\n{CODE}")}), false)
        .await
        .unwrap();
    assert_eq!(
        db_problems(&changed),
        vec!["db_host_not_granted:crm".to_string()]
    );

    // Segreto non valido salvato prima della validazione del pezzo 6: un
    // valore cifrato scritto senza passare dal servizio.
    let sealed = sx
        .state
        .vault
        .seal(sx.tenant().slug.as_str(), &secret, b"non-una-stringa")
        .unwrap();
    let stored = mongodb::bson::to_bson(&StoredValue::from_sealed(&sealed)).unwrap();
    let oid = ObjectId::parse_str(&secret).unwrap();
    let secrets = sx
        .tenant()
        .db
        .collection::<Document>(VAULT_SECRETS_COLLECTION);
    secrets
        .update_one(doc! {"_id": oid}, doc! {"$set": {"value": stored}})
        .await
        .unwrap();
    let got = scripts::get(&sx.state, sx.tenant(), &id).await.unwrap();
    assert_eq!(db_problems(&got), vec!["db_secret_invalid:crm".to_string()]);

    // Segreto sparito.
    secrets.delete_one(doc! {"_id": oid}).await.unwrap();
    let got = scripts::get(&sx.state, sx.tenant(), &id).await.unwrap();
    assert_eq!(db_problems(&got), vec!["db_secret_missing:crm".to_string()]);
    assert!(!format!("{got:?}").contains(PASSWORD_MARK));
}

#[tokio::test]
async fn script_db_secret_reference_blocks_delete() {
    let sx = sfx(false).await;
    let secret = add_secret(&sx, "db", SecretKind::Database, PG_URI).await;
    let script = sx
        .create(input(with_db("usa_db", &secret)), true)
        .await
        .unwrap();
    let detail = vault::get(&sx.state, sx.tenant(), &secret).await.unwrap();
    assert_eq!(detail.used_by.len(), 1);
    assert_eq!(detail.used_by[0].kind, "script");
    assert_eq!(detail.used_by[0].id, script.id);
    let error = vault::delete(&sx.state, sx.tenant(), &sx.admin, &secret)
        .await
        .unwrap_err();
    let ServiceError::SecretInUse { references } = &error else {
        panic!("atteso SecretInUse: {error:?}");
    };
    assert_eq!(
        secret_in_use_users(references),
        vec!["script usa_db".to_string()]
    );
    // Tolto il permesso, il segreto si cancella.
    update(&sx, &script.id, json!({"databases": []}), true)
        .await
        .unwrap();
    vault::delete(&sx.state, sx.tenant(), &sx.admin, &secret)
        .await
        .unwrap();
}

#[tokio::test]
async fn script_db_loopback_network_grant_needs_platform_list() {
    let sx = sfx(false).await;
    let slug = sx.tenant().slug.as_str().to_string();
    let loopback = |name: &str, scheme: &str, port: u16| {
        input(json!({"name": name, "code": CODE,
            "network": [{"host": "127.0.0.1", "scheme": scheme, "port": port}]}))
    };
    let refused = |error: ServiceError| {
        let rows = rows_of(error, "network");
        assert_eq!(rows[0].0, "network.0.host", "{rows:?}");
    };
    // Forme numeriche del loopback: mai come nomi, nemmeno con la lista.
    set_db_networks(
        &sx,
        vec![ScriptDbNetwork {
            network: Cidr::parse("127.0.0.0/8").unwrap(),
            ports: vec![3306],
            tenants: None,
        }],
    );
    for host in ["127.1", "2130706433", "0x7f.0.0.1", "0177.0.0.1"] {
        refused(
            sx.create(
                input(json!({"name": "numerico", "code": CODE,
                    "network": [{"host": host, "scheme": "mysql"}]})),
                false,
            )
            .await
            .unwrap_err(),
        );
        let error = try_secret(
            &sx,
            "numerico",
            SecretKind::Database,
            &format!("mysql://u:pw@{host}/x"),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&error, ServiceError::Invalid { field: "value", .. }),
            "{host}: {error:?}"
        );
    }
    set_db_networks(&sx, Vec::new());
    // Senza lista: rifiutato.
    refused(
        sx.create(loopback("senza", "mysql", 3306), false)
            .await
            .unwrap_err(),
    );
    // La lista ammette 127.0.0.1:3306 per un altro tenant: rifiutato.
    let entry = |tenants: Option<Vec<String>>, ports: Vec<u16>| ScriptDbNetwork {
        network: Cidr::parse("127.0.0.0/30").unwrap(),
        ports,
        tenants,
    };
    set_db_networks(&sx, vec![entry(Some(vec!["altro".into()]), vec![3306])]);
    refused(
        sx.create(loopback("altro", "mysql", 3306), false)
            .await
            .unwrap_err(),
    );
    // Per il tenant, ma con un'altra porta: rifiutato.
    set_db_networks(&sx, vec![entry(Some(vec![slug.clone()]), vec![3307])]);
    refused(
        sx.create(loopback("porta", "mysql", 3306), false)
            .await
            .unwrap_err(),
    );
    // Per il tenant con quella porta: ammesso; non per HTTP.
    set_db_networks(&sx, vec![entry(Some(vec![slug.clone()]), vec![3306, 443])]);
    sx.create(loopback("ammesso", "mysql", 3306), false)
        .await
        .unwrap();
    refused(
        sx.create(loopback("https", "https", 443), false)
            .await
            .unwrap_err(),
    );
    // `tenants: null` vale per tutti; anche il link-local e l'IPv6.
    set_db_networks(
        &sx,
        vec![
            entry(None, vec![5432]),
            ScriptDbNetwork {
                network: Cidr::parse("169.254.0.0/16").unwrap(),
                ports: vec![5432],
                tenants: None,
            },
            ScriptDbNetwork {
                network: Cidr::parse("::1/128").unwrap(),
                ports: vec![5432],
                tenants: None,
            },
        ],
    );
    for (name, host) in [
        ("tutti", "127.0.0.2"),
        ("link", "169.254.1.1"),
        ("v6", "::1"),
    ] {
        sx.create(
            input(json!({"name": name, "code": CODE,
                "network": [{"host": host, "scheme": "postgres"}]})),
            false,
        )
        .await
        .unwrap();
    }
    // Gli altri vietati restano vietati, qualunque lista.
    set_db_networks(
        &sx,
        vec![ScriptDbNetwork {
            network: Cidr::parse("0.0.0.0/0").unwrap(),
            ports: vec![5432],
            tenants: None,
        }],
    );
    refused(
        sx.create(
            input(json!({"name": "zero", "code": CODE,
                "network": [{"host": "0.0.0.0", "scheme": "postgres"}]})),
            false,
        )
        .await
        .unwrap_err(),
    );
    // Il permesso di database con la stringa verso il loopback ammesso.
    set_db_networks(&sx, vec![entry(Some(vec![slug]), vec![3306])]);
    let secret = add_secret(
        &sx,
        "locale",
        SecretKind::Database,
        "mysql://app:pw@127.0.0.1/gestionale?ssl-mode=disabled",
    )
    .await;
    let created = sx
        .create(
            input(json!({"name": "locale", "code": CODE,
                "network": [{"host": "127.0.0.1", "scheme": "mysql"}],
                "databases": [{"name": "gest", "secret_id": secret, "hosts": ["127.0.0.1"]}]})),
            true,
        )
        .await
        .unwrap();
    assert_eq!(created.databases[0].name, "gest");
    // Tolta l'ammissione, il solo codice (o la descrizione) si salva
    // ancora, anche senza `Vault: Scrittura`: la barriera vera è
    // l'ammissione a tempo di esecuzione.
    set_db_networks(&sx, Vec::new());
    let changed = update(
        &sx,
        &created.id,
        json!({"code": format!("// altro\n{CODE}"), "description": "solo il codice"}),
        false,
    )
    .await
    .unwrap();
    assert_eq!(changed.network[0].host, "127.0.0.1");
    // Una modifica della rete non si salva più.
    refused(
        update(
            &sx,
            &created.id,
            json!({"network": [{"host": "127.0.0.1", "scheme": "mysql"},
                               {"host": "crm.example.com", "scheme": "https"}]}),
            true,
        )
        .await
        .unwrap_err(),
    );
}

#[tokio::test]
async fn sandbox_view_lists_db_limits() {
    let sx = sfx(false).await;
    let db = scripts::sandbox(&sx.state).limits.db;
    assert_eq!(db.max_grants, 4);
    assert_eq!(db.max_grant_hosts, 10);
    assert_eq!(db.max_ops, 20);
    assert_eq!(db.max_connects, 4);
    assert_eq!(db.default_rows, 100);
    assert_eq!(db.max_rows, 1000);
    assert_eq!(db.max_response_bytes, 256 * 1024);
    assert_eq!(db.max_run_bytes, 1024 * 1024);
    assert_eq!(db.max_wire_bytes, 4 * 1024 * 1024);
    assert_eq!(db.max_sql_bytes, 16 * 1024);
    assert_eq!(db.max_params, 100);
    assert_eq!(db.max_params_bytes, 64 * 1024);
    assert_eq!(db.max_batch, 16);
    assert_eq!(db.max_insert_docs, 100);
    assert_eq!(db.max_doc_bytes, 64 * 1024);
    assert_eq!(db.default_timeout_ms, 5000);
    assert_eq!(db.connect_timeout_s, 3);
    let engines = serde_json::to_value(&db.engines).unwrap();
    assert_eq!(engines, json!(["postgres", "mysql", "mssql", "mongodb"]));
    let rules = db.tls_rules.join("\n");
    for needle in ["pubblico", "Loopback", "MongoDB del centralino"] {
        assert!(rules.contains(needle), "{needle}: {rules}");
    }
}

#[test]
fn openapi_documents_database_grant() {
    let document = serde_json::to_value(openapi()).unwrap();
    let schemas = &document["components"]["schemas"];
    let grant = &schemas["DatabaseGrantBody"]["properties"];
    for field in ["name", "secret_id", "hosts"] {
        assert!(grant[field].is_object(), "DatabaseGrantBody.{field}");
    }
    assert!(schemas["ScriptDbLimitsBody"]["properties"]["max_grants"].is_object());
    for body in ["ScriptDetailBody", "NewScriptBody", "ScriptPatchBody"] {
        assert!(
            schemas[body]["properties"]["databases"].is_object(),
            "{body}.databases"
        );
    }
    let tags = document["tags"].as_array().unwrap();
    let text = tags
        .iter()
        .find(|tag| tag["name"] == "scripts")
        .and_then(|tag| tag["description"].as_str())
        .unwrap();
    for needle in [
        "db.query",
        "db.execute",
        "db.batch",
        "db.find",
        "DatabaseGrant",
        "DbError",
        "invalid_secret",
        "insecure",
        "datetime_tz",
        "mongodb+srv://",
        "script.db_write",
        "limits.db",
        "Loopback",
    ] {
        assert!(text.contains(needle), "{needle}");
    }
}
