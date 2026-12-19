//! Servizio degli script (spec degli script, §13, §14.2, §19, §22): CRUD
//! con audit (mai il codice), verifica della sintassi con `muspell check`
//! vero (`YGGDRASIL_TEST_MUSPELL`, impostata da `packaging/dev/test.sh`:
//! senza, i test falliscono), salvataggio senza isolamento o con il
//! limitatore pieno, `Vault: Scrittura` (Ruling P8), i 422 dedicati, il 409
//! `in_use`, i riferimenti ai segreti e la voce `script` del registro
//! mascherata. Con MongoDB: sotto `flock`.

use crate::users_service::{Fx, actor, add_user, fixture};

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mongodb::bson::{DateTime, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_heimdall::runs::{
    FlowRef, FlowRun, RunOutcome, ScriptErrorRecord, ScriptHttpRecord, ScriptLogRecord,
    ScriptRecord, StepRecord, StepResult, VarRecord, start_run,
};
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::limiter::ScriptLimiter;
use yggdrasil_server::scripts::sandbox::SandboxState;
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::scripts::{self, Language, ScriptInput, ScriptPatchInput};
use yggdrasil_server::services::vault::{self, NewVaultSecret};
use yggdrasil_server::services::{
    FlowSecretReferences, ServiceError, actuators, audit, dynamic_routes, secret_in_use_users,
};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_vault::{SecretKind, VAULT_MIGRATIONS, Vault};
use zeroize::Zeroizing;

const LONG: &str = "abcdefghij0123456789";
const CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";
const CODE_MARK: &str = "MARCATORE-DEL-CODICE-7f31";

fn muspell() -> PathBuf {
    PathBuf::from(
        std::env::var("YGGDRASIL_TEST_MUSPELL")
            .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
    )
}

pub(crate) struct Sx {
    pub(crate) fx: Fx,
    pub(crate) state: AppState,
    pub(crate) admin: Actor,
    data: tempfile::TempDir,
}

/// Il servizio con il portafoglio e, con `isolated`, l'isolamento confermato
/// da una sonda vera di `muspell`; senza, lo stato predefinito (mai
/// verificato: gli script non girano).
pub(crate) async fn sfx(isolated: bool) -> Sx {
    let fx = fixture().await;
    yggdrasil_db::apply_pending(&fx.tenant.db, &VAULT_MIGRATIONS)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let vault = Vault::load(data.path()).unwrap();
    let scripts = if isolated {
        probed(data.path().join("vault/master.key")).await
    } else {
        ScriptsShared::default()
    };
    let state = AppState {
        vault,
        scripts,
        ..fx.state.clone()
    }
    .with_secret_references(std::sync::Arc::new(FlowSecretReferences));
    let id = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &id).await;
    Sx {
        fx,
        state,
        admin,
        data,
    }
}

/// La sonda prova la chiave maestra del portafoglio (se c'è già) e
/// `/etc/passwd`.
async fn probed(master_key: PathBuf) -> ScriptsShared {
    let sandbox = SandboxState::new(muspell(), master_key);
    let status = sandbox.probe_now().await;
    assert!(status.available, "sonda non riuscita: {status:?}");
    ScriptsShared {
        sandbox,
        limiter: ScriptLimiter::default(),
        ..Default::default()
    }
}

impl Sx {
    pub(crate) fn tenant(&self) -> &TenantContext {
        &self.fx.tenant
    }

    async fn secret(&self, name: &str, kind: SecretKind) -> String {
        vault::create(
            &self.state,
            self.tenant(),
            &self.admin,
            NewVaultSecret {
                name: name.to_string(),
                description: String::new(),
                kind,
                username: (kind == SecretKind::Basic).then(|| "utente".to_string()),
                value: Zeroizing::new(LONG.to_string()),
            },
        )
        .await
        .unwrap()
        .id
    }

    pub(crate) async fn create(
        &self,
        input: ScriptInput,
        may_use_secrets: bool,
    ) -> Result<scripts::ScriptDetail, ServiceError> {
        scripts::create(
            &self.state,
            self.tenant(),
            &self.admin,
            input,
            may_use_secrets,
        )
        .await
    }

    async fn update(
        &self,
        id: &str,
        patch: Value,
        may_use_secrets: bool,
    ) -> Result<scripts::ScriptDetail, ServiceError> {
        scripts::update(
            &self.state,
            self.tenant(),
            &self.admin,
            id,
            serde_json::from_value::<ScriptPatchInput>(patch).unwrap(),
            may_use_secrets,
        )
        .await
    }
}

pub(crate) fn input(value: Value) -> ScriptInput {
    serde_json::from_value(value).unwrap()
}

fn simple(name: &str, code: &str) -> ScriptInput {
    input(json!({"name": name, "code": code,
                 "network": [{"host": "crm.example.com", "scheme": "https"}]}))
}

fn page() -> PageRequest {
    PageRequest {
        limit: 50,
        after: None,
    }
}

fn with_credential(secret: &str) -> Value {
    json!({
        "name": "crm_moroso",
        "code": CODE,
        "network": [{"host": "crm.example.com", "scheme": "https"},
                    {"host": "erp.example.com", "scheme": "https", "port": 8443}],
        "credentials": [{"name": "crm", "secret_id": secret, "mode": "bearer",
                         "hosts": ["crm.example.com"]}]
    })
}

#[tokio::test]
async fn create_get_update_delete_with_audit() {
    let sx = sfx(true).await;
    let created = sx
        .create(
            simple("crm_moroso", &format!("// {CODE_MARK}\n{CODE}")),
            false,
        )
        .await
        .unwrap();
    assert_eq!(created.revision, 1);
    assert_eq!(created.language, Language::Javascript);
    assert_eq!(created.code_sha256.len(), 64);
    assert!(created.problems.is_empty(), "{:?}", created.problems);
    assert!(created.used_by.is_empty());
    assert_eq!(created.network[0].host, "crm.example.com");

    let got = scripts::get(&sx.state, sx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got, created);

    let listed = scripts::list(&sx.state, sx.tenant(), page(), Some("MOROSO".into()))
        .await
        .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].name, "crm_moroso");
    assert_eq!(listed.items[0].network_count, 1);
    assert_eq!(listed.items[0].used_by_count, 0);
    let none = scripts::list(&sx.state, sx.tenant(), page(), Some("altro".into()))
        .await
        .unwrap();
    assert!(none.items.is_empty());

    // Il codice cambia: revisione 2; la sola descrizione non la cambia.
    let updated = sx
        .update(
            &created.id,
            json!({"description": "chiede al CRM", "code": format!("// {CODE_MARK} 2\n{CODE}")}),
            false,
        )
        .await
        .unwrap();
    assert_eq!(updated.revision, 2);
    assert_ne!(updated.code_sha256, created.code_sha256);
    let renamed = sx
        .update(&created.id, json!({"name": "crm_cliente"}), false)
        .await
        .unwrap();
    assert_eq!(renamed.revision, 2);
    assert_eq!(renamed.name, "crm_cliente");

    // Un nome già preso è un conflitto.
    sx.create(simple("altro", CODE), false).await.unwrap();
    assert!(matches!(
        sx.update(&created.id, json!({"name": "altro"}), false)
            .await,
        Err(ServiceError::Conflict { field: "name", .. })
    ));
    assert!(matches!(
        sx.create(simple("altro", CODE), false).await,
        Err(ServiceError::Conflict { field: "name", .. })
    ));

    scripts::delete(&sx.state, sx.tenant(), &sx.admin, &created.id)
        .await
        .unwrap();
    assert!(matches!(
        scripts::get(&sx.state, sx.tenant(), &created.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        scripts::delete(&sx.state, sx.tenant(), &sx.admin, &created.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        scripts::get(&sx.state, sx.tenant(), "non-un-id").await,
        Err(ServiceError::NotFound)
    ));

    let entries = audit::list(&sx.tenant().db).await.unwrap();
    for entry in &entries {
        assert!(!entry.subject.contains(CODE_MARK), "{}", entry.subject);
        assert!(!entry.subject.contains("function"), "{}", entry.subject);
    }
    let created_entry = entries
        .iter()
        .find(|entry| entry.action == "script.create")
        .unwrap();
    assert_eq!(created_entry.subject, "crm_moroso (javascript)");
    let updates: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.action == "script.update")
        .map(|entry| entry.subject.as_str())
        .collect();
    assert!(
        updates.contains(&"crm_moroso: description, codice, revisione 2"),
        "{updates:?}"
    );
    assert!(updates.contains(&"crm_cliente: name"), "{updates:?}");
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == "script.delete" && entry.subject == "crm_cliente")
    );
}

#[tokio::test]
async fn syntax_error_has_line_and_column() {
    let sx = sfx(true).await;
    let bad = "function main(vars) {\n  return 1 +;\n}";
    let error = sx.create(simple("rotto", bad), false).await.unwrap_err();
    let ServiceError::Invalid { field, message } = &error else {
        panic!("atteso Invalid: {error:?}");
    };
    assert_eq!(*field, "code");
    assert!(message.starts_with("riga 2, colonna "), "{message}");
    assert!(
        scripts::list(&sx.state, sx.tenant(), page(), None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    // La stessa verifica su un codice non salvato.
    let error = scripts::check(&sx.state, sx.tenant(), Language::Javascript, bad)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Invalid { field: "code", .. }));
    scripts::check(&sx.state, sx.tenant(), Language::Javascript, CODE)
        .await
        .unwrap();
    // `check` non esegue: un `main` che lancerebbe resta valido.
    scripts::check(
        &sx.state,
        sx.tenant(),
        Language::Javascript,
        "throw new Error('mai eseguito');",
    )
    .await
    .unwrap();
    // Anche la modifica verifica il codice.
    let ok = sx.create(simple("buono", CODE), false).await.unwrap();
    assert!(matches!(
        sx.update(&ok.id, json!({"code": bad}), false).await,
        Err(ServiceError::Invalid { field: "code", .. })
    ));
}

/// Stato provvisorio fino al Task 4 del piano dei database: un permesso di
/// rete con lo schema di un database non si salva ancora. Il Task 4 lo
/// ammette con le regole della §13.1 e cambia questo test.
#[tokio::test]
async fn network_database_scheme_rejected_until_task_4() {
    let sx = sfx(true).await;
    for scheme in ["postgres", "mysql", "mssql", "mongodb"] {
        let body = json!({"name": "rete_db", "code": CODE, "network": [
            {"host": "crm.example.com", "scheme": "https"},
            {"host": "db.example.com", "scheme": scheme}]});
        let error = sx.create(input(body), false).await.unwrap_err();
        let ServiceError::FieldRows { field, rows, .. } = error else {
            panic!("atteso FieldRows per {scheme}");
        };
        assert_eq!(field, "network");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].path, "network.1.scheme");
        assert!(
            rows[0].message.contains("disponibile con il pezzo 6"),
            "{rows:?}"
        );
    }
    // Anche in modifica.
    let ok = sx.create(simple("solo_https", CODE), false).await.unwrap();
    assert!(matches!(
        sx.update(
            &ok.id,
            json!({"network": [{"host": "db.example.com", "scheme": "postgres"}]}),
            false
        )
        .await,
        Err(ServiceError::FieldRows {
            field: "network",
            ..
        })
    ));
}

/// Fino al Task 4 del piano dei database una lista `databases` non vuota
/// non si salva (422 su `databases`); quella vuota sì, e una modifica senza
/// il campo lascia lo script com'è.
#[tokio::test]
async fn databases_rejected_until_task_4() {
    let sx = sfx(true).await;
    let grants = json!([{"name": "anagrafe", "secret_id": "6760a1b2c3d4e5f607182933",
                         "hosts": ["crm.example.com"]}]);
    let mut body = json!({"name": "con_db", "code": CODE, "databases": grants});
    let error = sx.create(input(body.clone()), true).await.unwrap_err();
    let ServiceError::Invalid { field, message } = &error else {
        panic!("atteso Invalid: {error:?}");
    };
    assert_eq!(*field, "databases");
    assert!(message.contains("disponibile con il pezzo 6"), "{message}");
    body["databases"] = json!([]);
    let ok = sx.create(input(body), false).await.unwrap();
    assert!(matches!(
        sx.update(&ok.id, json!({"databases": grants}), true).await,
        Err(ServiceError::Invalid {
            field: "databases",
            ..
        })
    ));
    sx.update(&ok.id, json!({"description": "senza database"}), false)
        .await
        .unwrap();
}

#[tokio::test]
async fn sandbox_unavailable_saves_with_problem() {
    let sx = sfx(false).await;
    // Senza isolamento la sintassi non si verifica: si salva comunque.
    let created = sx
        .create(simple("senza_isolamento", "function main( {"), false)
        .await
        .unwrap();
    assert_eq!(created.problems, vec!["sandbox_unavailable".to_string()]);
    let got = scripts::get(&sx.state, sx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got.problems, vec!["sandbox_unavailable".to_string()]);
    let error = scripts::check(&sx.state, sx.tenant(), Language::Javascript, CODE)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::SandboxUnavailable { .. }),
        "{error:?}"
    );
    let view = scripts::sandbox(&sx.state);
    assert!(!view.available);
    assert!(view.reason.is_some());
    assert_eq!(view.limits.max_code_bytes, 65_536);
    assert_eq!(view.limits.max_scripts, 200);
    assert_eq!(view.limits.max_processes_per_tenant, 8);
}

#[tokio::test]
async fn limiter_full_saves_not_checked() {
    let sx = sfx(true).await;
    let full = AppState {
        scripts: ScriptsShared {
            sandbox: sx.state.scripts.sandbox.clone(),
            limiter: ScriptLimiter::new(32, 0),
            ..Default::default()
        },
        ..sx.state.clone()
    };
    let started = Instant::now();
    let created = scripts::create(
        &full,
        sx.tenant(),
        &sx.admin,
        simple("in_coda", "function main( {"),
        false,
    )
    .await
    .unwrap();
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(1900), "{waited:?}");
    assert!(waited < Duration::from_secs(5), "{waited:?}");
    assert_eq!(created.problems, vec!["not_checked".to_string()]);
    let got = scripts::get(&sx.state, sx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(got.problems, vec!["not_checked".to_string()]);
    let error = scripts::check(&full, sx.tenant(), Language::Javascript, CODE)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Unavailable { .. }),
        "{error:?}"
    );
    // Con un posto libero il codice nuovo si verifica: la segnalazione sparisce.
    let checked = sx
        .update(&created.id, json!({"code": CODE}), false)
        .await
        .unwrap();
    assert!(checked.problems.is_empty(), "{:?}", checked.problems);
}

#[tokio::test]
async fn vault_write_rules() {
    let sx = sfx(true).await;
    let secret = sx.secret("crm", SecretKind::Token).await;
    let other = sx.secret("crm2", SecretKind::Token).await;
    let body = with_credential(&secret);
    assert!(matches!(
        sx.create(input(body.clone()), false).await,
        Err(ServiceError::Forbidden)
    ));
    let created = sx.create(input(body.clone()), true).await.unwrap();
    assert!(created.problems.is_empty(), "{:?}", created.problems);

    // Il solo codice, nome, descrizione e un host in più: niente Vault.
    let id = created.id.clone();
    sx.update(&id, json!({"code": format!("{CODE}\n")}), false)
        .await
        .unwrap();
    sx.update(&id, json!({"description": "x", "name": "crm_due"}), false)
        .await
        .unwrap();
    let mut network = body["network"].clone();
    network
        .as_array_mut()
        .unwrap()
        .push(json!({"host": "mappe.example.com", "scheme": "https"}));
    sx.update(&id, json!({"network": network}), false)
        .await
        .unwrap();
    // Le stesse credenziali (uguali per valore) non sono un cambio.
    sx.update(&id, json!({"credentials": body["credentials"]}), false)
        .await
        .unwrap();

    // Ogni cambio di `credentials`: 403 senza `Vault: Scrittura`.
    let changes = [
        json!([]),
        json!([{"name": "crm", "secret_id": other, "mode": "bearer",
                "hosts": ["crm.example.com"]}]),
        json!([{"name": "crm", "secret_id": secret, "mode": "header",
                "header_name": "X-Api-Key", "hosts": ["crm.example.com"]}]),
        json!([{"name": "crm", "secret_id": secret, "mode": "bearer",
                "hosts": ["crm.example.com", "erp.example.com"]}]),
        json!([{"name": "crm_bis", "secret_id": secret, "mode": "bearer",
                "hosts": ["crm.example.com"]}]),
    ];
    for credentials in changes {
        assert!(
            matches!(
                sx.update(&id, json!({"credentials": credentials}), false)
                    .await,
                Err(ServiceError::Forbidden)
            ),
            "{credentials}"
        );
        sx.update(&id, json!({"credentials": credentials}), true)
            .await
            .unwrap();
        sx.update(&id, json!({"credentials": body["credentials"]}), true)
            .await
            .unwrap();
    }
    // Togliere un host citato da una credenziale: 403; uno non citato no.
    let without_crm = json!([{"host": "erp.example.com", "scheme": "https", "port": 8443}]);
    assert!(matches!(
        sx.update(&id, json!({"network": without_crm}), false).await,
        Err(ServiceError::Forbidden)
    ));
    let without_erp = json!([{"host": "crm.example.com", "scheme": "https"}]);
    sx.update(&id, json!({"network": without_erp}), false)
        .await
        .unwrap();

    // Su un host citato conta la terna (schema, host, porta): https→http,
    // un'altra porta o una seconda regola sullo stesso host chiedono
    // `Vault: Scrittura` (la credenziale viaggerebbe altrove o in chiaro).
    let cited_changes = [
        json!([{"host": "crm.example.com", "scheme": "http"}]),
        json!([{"host": "crm.example.com", "scheme": "https", "port": 8443}]),
        json!([{"host": "crm.example.com", "scheme": "https"},
               {"host": "crm.example.com", "scheme": "http", "port": 80}]),
    ];
    for network in cited_changes {
        assert!(
            matches!(
                sx.update(&id, json!({"network": network}), false).await,
                Err(ServiceError::Forbidden)
            ),
            "{network}"
        );
    }
    // La porta esplicita uguale a quella implicita non è un cambio.
    let explicit = json!([{"host": "crm.example.com", "scheme": "https", "port": 443}]);
    sx.update(&id, json!({"network": explicit}), false)
        .await
        .unwrap();
    let to_http = json!([{"host": "crm.example.com", "scheme": "http"}]);
    sx.update(&id, json!({"network": to_http}), true)
        .await
        .unwrap();
}

/// Ogni 422 dedicato dei Produces: quelli di serde arrivano da
/// [`scripts::parse_input`] e [`scripts::parse_patch`], il resto dal
/// salvataggio.
#[tokio::test]
async fn dedicated_422_messages() {
    let sx = sfx(true).await;
    let message_of = |error: ServiceError| -> (String, String) {
        match error {
            ServiceError::Invalid { field, message } => (field.to_string(), message),
            ServiceError::FieldRows {
                field,
                message,
                rows,
            } => {
                assert!(!rows.is_empty(), "{message}");
                (
                    field.to_string(),
                    format!("{message} {}: {}", rows[0].path, rows[0].message),
                )
            }
            other => panic!("atteso un 422: {other:?}"),
        }
    };

    // Forma: `mode: read`, `pbx_api`, `fs`.
    let mut read = with_credential("6760a1b2c3d4e5f607182930");
    read["credentials"][0]["mode"] = json!("read");
    let (field, message) = message_of(scripts::parse_input(read.clone()).unwrap_err());
    assert_eq!(field, "credentials");
    assert!(
        message.contains("le credenziali non sono leggibili dagli script"),
        "{message}"
    );
    let (field, message) =
        message_of(scripts::parse_patch(json!({"credentials": read["credentials"]})).unwrap_err());
    assert_eq!(field, "credentials");
    assert!(message.contains("non sono leggibili"), "{message}");
    for (key, text) in [
        (
            "pbx_api",
            "Le API del centralino per gli script arrivano con gli agenti (Fase 6)",
        ),
        ("fs", "L'accesso ai file non è disponibile per gli script"),
    ] {
        let mut body = json!({"name": "x", "code": CODE});
        body[key] = json!([]);
        let (field, message) = message_of(scripts::parse_input(body).unwrap_err());
        assert_eq!(field, key);
        assert!(message.contains(text), "{message}");
        let (field, message) = message_of(scripts::parse_patch(json!({ key: [] })).unwrap_err());
        assert_eq!(field, key);
        assert!(message.contains(text), "{message}");
    }
    // Un campo sconosciuto qualunque resta un 422 generico, senza il testo
    // di serde.
    let (_, message) = message_of(
        scripts::parse_input(json!({"name": "x", "code": CODE, "altro": 1})).unwrap_err(),
    );
    assert!(!message.contains("unknown field"), "{message}");
    assert!(scripts::parse_input(json!({"name": "x", "code": CODE})).is_ok());

    // Salvataggio.
    let token = sx.secret("tk", SecretKind::Token).await;
    let basic = sx.secret("bs", SecretKind::Basic).await;
    let net = json!([{"host": "crm.example.com", "scheme": "https"}]);
    let cases: Vec<(Value, &str, &str)> = vec![
        (
            json!({"exec": [{"name": "a", "path": "/tmp/true", "args": [],
                             "reason": "prova"}]}),
            "exec",
            "Alcune richieste",
        ),
        (
            json!({"network": [{"host": "*.example.com", "scheme": "https"}]}),
            "network",
            "network.0.host",
        ),
        (
            json!({"network": [{"host": "crm.example.com", "scheme": "https"},
                               {"host": "169.254.169.254", "scheme": "http"}]}),
            "network",
            "network.1.host",
        ),
        (
            json!({"network": [{"host": "127.0.0.1", "scheme": "http", "port": 8080}]}),
            "network",
            "network.0.host",
        ),
        (
            json!({"network": [{"host": "CRM.example.com", "scheme": "https"}]}),
            "network",
            "network.0.host",
        ),
        (
            json!({"network": net, "credentials": [{"name": "crm", "secret_id": token,
                    "mode": "bearer", "hosts": ["altro.example.com"]}]}),
            "credentials",
            "credentials.0.hosts.0",
        ),
        (
            json!({"network": net, "credentials": [{"name": "crm",
                    "secret_id": ObjectId::new().to_hex(), "mode": "bearer",
                    "hosts": ["crm.example.com"]}]}),
            "credentials",
            "credentials.0.secret_id",
        ),
        (
            json!({"network": net, "credentials": [{"name": "crm", "secret_id": basic,
                    "mode": "bearer", "hosts": ["crm.example.com"]}]}),
            "credentials",
            "credentials.0.secret_id",
        ),
        (
            json!({"network": net, "credentials": [{"name": "crm", "secret_id": "zzz",
                    "mode": "basic", "hosts": ["crm.example.com"]}]}),
            "credentials",
            "credentials.0.secret_id",
        ),
        (json!({"code": "x".repeat(64 * 1024 + 1)}), "code", "64 KiB"),
        (json!({"code": "let a = 1;\u{0}"}), "code", "NUL"),
        (json!({"code": ""}), "code", "vuoto"),
        (json!({"name": "con spazio"}), "name", ""),
        (json!({"name": "new"}), "name", ""),
        (
            json!({"description": "d".repeat(501)}),
            "description",
            "500",
        ),
    ];
    for (extra, field, needle) in cases {
        let mut body = json!({"name": "prova", "code": CODE});
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let error = sx.create(input(body.clone()), true).await.unwrap_err();
        let (got_field, message) = message_of(error);
        assert_eq!(got_field, field, "{extra}: {message}");
        assert!(message.contains(needle), "{extra}: {message}");
        assert!(!message.contains("x".repeat(100).as_str()));
    }
    // Il 422 della modifica con gli stessi messaggi.
    let ok = sx.create(simple("buono", CODE), true).await.unwrap();
    let (field, message) = message_of(
        sx.update(
            &ok.id,
            json!({"exec": [{"name": "a", "path": "/tmp/true",
                                            "args": [], "reason": "prova"}]}),
            true,
        )
        .await
        .unwrap_err(),
    );
    assert_eq!(field, "exec");
    assert!(message.contains("Alcune richieste"), "{message}");
    // Un host tolto mentre una credenziale lo cita: 422 su `credentials`.
    let with = sx
        .create(
            input(json!({"name": "cred", "code": CODE, "network": net,
                         "credentials": [{"name": "crm", "secret_id": token, "mode": "bearer",
                                          "hosts": ["crm.example.com"]}]})),
            true,
        )
        .await
        .unwrap();
    let (field, _) = message_of(
        sx.update(&with.id, json!({"network": []}), true)
            .await
            .unwrap_err(),
    );
    assert_eq!(field, "credentials");
}

/// Script nei passi: il dettaglio dice chi lo usa, la cancellazione è
/// rifiutata (409 `in_use` con `users`); i passi validano `script_id` nel
/// tenant.
#[tokio::test]
async fn in_use_lists_users() {
    let sx = sfx(true).await;
    let script = sx.create(simple("crm_moroso", CODE), false).await.unwrap();
    let step = json!([{"type": "script", "script_id": script.id}]);
    let actuator = actuators::create(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        serde_json::from_value(json!({"number": "600", "name": "Cancello", "steps": step}))
            .unwrap(),
        false,
    )
    .await
    .unwrap();
    let route = dynamic_routes::create(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        serde_json::from_value(
            json!({"name": "moroso", "fallback": {"kind": "hangup", "number": ""},
                                      "steps": step}),
        )
        .unwrap(),
        false,
    )
    .await
    .unwrap();
    let users = vec![
        "actuator 600 Cancello".to_string(),
        "dynamic_route moroso".to_string(),
    ];
    let detail = scripts::get(&sx.state, sx.tenant(), &script.id)
        .await
        .unwrap();
    assert_eq!(detail.used_by, users);
    let listed = scripts::list(&sx.state, sx.tenant(), page(), None)
        .await
        .unwrap();
    assert_eq!(listed.items[0].used_by_count, 2);
    let error = scripts::delete(&sx.state, sx.tenant(), &sx.admin, &script.id)
        .await
        .unwrap_err();
    assert_eq!(error, ServiceError::InUse { by: users });

    // Uno `script_id` che non c'è (o d'altro tenant): riga del 422.
    let missing = json!([{"type": "script", "script_id": ObjectId::new().to_hex()}]);
    let error = actuators::create(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        serde_json::from_value(json!({"number": "601", "name": "Altro", "steps": missing}))
            .unwrap(),
        false,
    )
    .await
    .unwrap_err();
    let ServiceError::StepsInvalid { rows } = &error else {
        panic!("atteso StepsInvalid: {error:?}");
    };
    assert_eq!(rows[0].path, "steps.0.script_id");

    actuators::delete(&sx.state, sx.tenant(), &sx.admin, &actuator.id)
        .await
        .unwrap();
    dynamic_routes::delete(&sx.state, sx.tenant(), &sx.admin, &route.id)
        .await
        .unwrap();
    scripts::delete(&sx.state, sx.tenant(), &sx.admin, &script.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn secret_in_use_lists_script() {
    let sx = sfx(true).await;
    let secret = sx.secret("crm", SecretKind::Token).await;
    let script = sx
        .create(input(with_credential(&secret)), true)
        .await
        .unwrap();
    let detail = vault::get(&sx.state, sx.tenant(), &secret).await.unwrap();
    assert_eq!(detail.used_by.len(), 1);
    assert_eq!(detail.used_by[0].kind, "script");
    assert_eq!(detail.used_by[0].id, script.id);
    assert_eq!(detail.used_by[0].name, "crm_moroso");
    let error = vault::delete(&sx.state, sx.tenant(), &sx.admin, &secret)
        .await
        .unwrap_err();
    let ServiceError::SecretInUse { references } = &error else {
        panic!("atteso SecretInUse: {error:?}");
    };
    assert_eq!(
        secret_in_use_users(references),
        vec!["script crm_moroso".to_string()]
    );
    // Segreto sparito dal database: segnalazione nel dettaglio dello script.
    sx.update(&script.id, json!({"credentials": []}), true)
        .await
        .unwrap();
    vault::delete(&sx.state, sx.tenant(), &sx.admin, &secret)
        .await
        .unwrap();
    let _ = &sx.data;
}

#[tokio::test]
async fn problems_list_missing_secret() {
    let sx = sfx(true).await;
    let secret = sx.secret("crm", SecretKind::Token).await;
    let script = sx
        .create(input(with_credential(&secret)), true)
        .await
        .unwrap();
    sx.tenant()
        .db
        .collection::<mongodb::bson::Document>(yggdrasil_vault::VAULT_SECRETS_COLLECTION)
        .delete_many(mongodb::bson::doc! {})
        .await
        .unwrap();
    let detail = scripts::get(&sx.state, sx.tenant(), &script.id)
        .await
        .unwrap();
    assert_eq!(detail.problems, vec!["secret_missing:crm".to_string()]);
}

fn script_run(kind: &str, id: &str, number: &str, name: &str) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: kind.to_string(),
            id: ObjectId::parse_str(id).unwrap(),
            number: number.to_string(),
            name: name.to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "600".to_string(),
        started_at: DateTime::from_millis(1_700_000_000_000),
        ended_at: Some(DateTime::from_millis(1_700_000_000_500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Completed,
        destination: None,
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "script".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::HandledError,
            error: Some("script".to_string()),
            http: None,
            branch: None,
            condition_results: Vec::new(),
            vars: vec![VarRecord {
                name: "moroso".to_string(),
                value: "si-+393331234567".to_string(),
            }],
            script: Some(ScriptRecord {
                id: ObjectId::new().to_hex(),
                name: "crm_moroso".to_string(),
                revision: 3,
                language: Language::Javascript,
                sha: "0123456789ab".to_string(),
                db: Vec::new(),
                http: vec![ScriptHttpRecord {
                    method: "GET".to_string(),
                    url: Some("https://crm.example.com/clienti/+393331234567".to_string()),
                    status: Some(200),
                    error: None,
                    bytes: Some(42),
                    duration_ms: 12,
                    credential: Some("crm".to_string()),
                }],
                exec: Vec::new(),
                logs: vec![ScriptLogRecord {
                    level: "info".to_string(),
                    text: "cliente +393331234567".to_string(),
                }],
                error: Some(ScriptErrorRecord {
                    kind: "exception".to_string(),
                    message: Some("Error: +393331234567".to_string()),
                    line: Some(4),
                }),
            }),
        }],
        fallback: false,
    }
}

fn assert_masked(step: &yggdrasil_wire::actuators::RunStepRow) {
    let entry = step.script.as_ref().unwrap();
    assert_eq!(entry.name, "crm_moroso");
    assert_eq!(entry.revision, 3);
    assert_eq!(entry.sha, "0123456789ab");
    assert_eq!(entry.http[0].url, None);
    assert_eq!(entry.http[0].method, "GET");
    assert_eq!(entry.http[0].status, Some(200));
    assert_eq!(entry.http[0].credential.as_deref(), Some("crm"));
    assert_eq!(entry.logs, None);
    let error = entry.error.as_ref().unwrap();
    assert_eq!(error.kind, "exception");
    assert_eq!(error.message, None);
    assert_eq!(error.line, Some(4));
    assert_eq!(step.vars[0].value, None);
    let text = serde_json::to_string(step).unwrap();
    assert!(!text.contains("3331234567"), "{text}");
}

fn assert_full(step: &yggdrasil_wire::actuators::RunStepRow) {
    let entry = step.script.as_ref().unwrap();
    assert_eq!(
        entry.http[0].url.as_deref(),
        Some("https://crm.example.com/clienti/+393331234567")
    );
    assert_eq!(
        entry.logs.as_ref().unwrap()[0].text,
        "cliente +393331234567"
    );
    assert_eq!(entry.logs.as_ref().unwrap()[0].level, "info");
    assert_eq!(
        entry.error.as_ref().unwrap().message.as_deref(),
        Some("Error: +393331234567")
    );
    assert_eq!(step.vars[0].value.as_deref(), Some("si-+393331234567"));
}

#[tokio::test]
async fn runs_script_entry_masked_without_personal_data() {
    let sx = sfx(false).await;
    let actuator = actuators::create(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        serde_json::from_value(json!({"number": "600", "name": "Cancello",
                                      "steps": [{"type": "hangup"}]}))
        .unwrap(),
        false,
    )
    .await
    .unwrap();
    let run = script_run("actuator", &actuator.id, "600", "Cancello");
    start_run(&sx.tenant().db, &run).await.unwrap();
    let masked = actuators::run(
        &sx.state,
        sx.tenant(),
        &actuator.id,
        &run.id.to_hex(),
        false,
    )
    .await
    .unwrap();
    assert_masked(&masked.steps[0]);
    let full = actuators::run(&sx.state, sx.tenant(), &actuator.id, &run.id.to_hex(), true)
        .await
        .unwrap();
    assert_full(&full.steps[0]);

    let route = dynamic_routes::create(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        serde_json::from_value(
            json!({"name": "moroso", "fallback": {"kind": "hangup", "number": ""},
                                      "steps": [{"type": "hangup"}]}),
        )
        .unwrap(),
        false,
    )
    .await
    .unwrap();
    let run = script_run("dynamic_route", &route.id, "", "moroso");
    start_run(&sx.tenant().db, &run).await.unwrap();
    let masked = dynamic_routes::run(&sx.state, sx.tenant(), &route.id, &run.id.to_hex(), false)
        .await
        .unwrap();
    assert_masked(&masked.steps[0]);
    let full = dynamic_routes::run(&sx.state, sx.tenant(), &route.id, &run.id.to_hex(), true)
        .await
        .unwrap();
    assert_full(&full.steps[0]);
}

// ---------------------------------------------------------------------------
// Richieste `exec` (pezzo 4b, P9, P19, P20)
// ---------------------------------------------------------------------------

fn exec_body(name: &str, path: &str, args: Value) -> Value {
    json!({"name": "apri", "code": CODE, "exec": [
        {"name": name, "path": path, "args": args, "reason": "apre il varco"}
    ]})
}

fn prog() -> Value {
    exec_body("prog", "/usr/bin/echo", json!([{"literal": "--varco"}]))
}

pub(crate) async fn control_records(
    sx: &Sx,
    script: &str,
) -> Vec<yggdrasil_heimdall::exec_approvals::ExecApproval> {
    use futures::TryStreamExt;
    sx.state
        .mongo
        .control()
        .collection::<yggdrasil_heimdall::exec_approvals::ExecApproval>(
            yggdrasil_heimdall::exec_approvals::SCRIPT_EXEC_APPROVALS,
        )
        .find(doc! { "script_id": script })
        .sort(doc! { "_id": 1 })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

pub(crate) async fn decide(
    sx: &Sx,
    record: &yggdrasil_heimdall::exec_approvals::ExecApproval,
    to: yggdrasil_wire::scripts::ApprovalStatus,
    note: Option<&str>,
) {
    assert!(
        yggdrasil_heimdall::exec_approvals::transition(
            &sx.state.mongo.control(),
            &record.id,
            record.status,
            to,
            "test",
            note.map(str::to_string),
            None,
        )
        .await
        .unwrap()
    );
}

use mongodb::bson::doc;
use yggdrasil_wire::scripts::{ApprovalStatus, GrantStatus};

#[tokio::test]
async fn exec_validation_rows() {
    let sx = sfx(true).await;
    let body = json!({"name": "apri", "code": CODE, "exec": [
        {"name": "prog", "path": "/tmp/x", "args": [{"pattern": "(("}],
         "read_paths": ["/etc"], "reason": ""},
        {"name": "prog", "path": "/usr/bin/echo", "args": [], "reason": "ok"},
    ]});
    let error = sx.create(input(body), false).await.unwrap_err();
    let ServiceError::FieldRows {
        field,
        message,
        rows,
    } = error
    else {
        panic!("atteso FieldRows");
    };
    assert_eq!(field, "exec");
    assert!(!message.contains("regex"), "{message}");
    let paths: Vec<&str> = rows.iter().map(|row| row.path.as_str()).collect();
    for wanted in [
        "exec.0.path",
        "exec.0.args.0",
        "exec.0.read_paths.0",
        "exec.0.reason",
        "exec.1.name",
    ] {
        assert!(paths.contains(&wanted), "{wanted} in {paths:?}");
    }
    assert!(rows.iter().all(|row| !row.message.is_empty()));
    // Nulla è stato salvato né richiesto.
    assert!(
        scripts::list(&sx.state, sx.tenant(), page(), None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn exec_request_creates_pending_and_audit() {
    let sx = sfx(true).await;
    let created = sx.create(input(prog()), false).await.unwrap();
    assert_eq!(created.exec.len(), 1);
    assert_eq!(created.exec[0].status, GrantStatus::Pending);
    assert_eq!(created.exec[0].note, None);
    let records = control_records(&sx, &created.id).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, ApprovalStatus::Pending);
    assert_eq!(records[0].exec_name, "prog");
    assert_eq!(records[0].code_sha256, created.code_sha256);
    assert_eq!(records[0].tenant, "acme");

    let requests = |entries: &[yggdrasil_server::services::audit::AuditEntry]| {
        entries
            .iter()
            .filter(|entry| entry.action == "script.exec_request")
            .map(|entry| entry.subject.clone())
            .collect::<Vec<_>>()
    };
    let entries = audit::list(&sx.tenant().db).await.unwrap();
    assert_eq!(requests(&entries), vec!["apri prog".to_string()]);

    // Un salvataggio senza cambi non ripete la richiesta né l'audit.
    sx.update(&created.id, json!({"description": "x"}), false)
        .await
        .unwrap();
    assert_eq!(control_records(&sx, &created.id).await.len(), 1);
    let entries = audit::list(&sx.tenant().db).await.unwrap();
    assert_eq!(requests(&entries).len(), 1);

    // Una richiesta cambiata: la vecchia diventa `superseded`, la nuova è
    // `pending` e scrive di nuovo l'audit.
    let changed = sx
        .update(
            &created.id,
            json!({"exec": [{"name": "prog", "path": "/usr/bin/echo",
                             "args": [{"literal": "--altro"}], "reason": "x"}]}),
            false,
        )
        .await
        .unwrap();
    assert_eq!(changed.exec[0].status, GrantStatus::Pending);
    let records = control_records(&sx, &created.id).await;
    let statuses: Vec<ApprovalStatus> = records.iter().map(|record| record.status).collect();
    assert_eq!(
        statuses,
        vec![ApprovalStatus::Superseded, ApprovalStatus::Pending]
    );
    let entries = audit::list(&sx.tenant().db).await.unwrap();
    assert_eq!(requests(&entries).len(), 2);
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == "script.update" && entry.subject.contains("exec")),
        "{entries:?}"
    );
    // L'audit non riporta percorsi né argomenti.
    for entry in &entries {
        assert!(!entry.subject.contains("/usr/bin"), "{}", entry.subject);
        assert!(!entry.subject.contains("--varco"), "{}", entry.subject);
    }
}

#[tokio::test]
async fn exec_status_in_detail_and_summary() {
    let sx = sfx(true).await;
    let body = json!({"name": "apri", "code": CODE, "exec": [
        {"name": "a", "path": "/usr/bin/echo", "args": [], "reason": "uno"},
        {"name": "b", "path": "/usr/bin/true", "args": [], "reason": "due"},
    ]});
    let created = sx.create(input(body), false).await.unwrap();
    let records = control_records(&sx, &created.id).await;
    let of = |name: &str| {
        records
            .iter()
            .find(|r| r.exec_name == name)
            .unwrap()
            .clone()
    };
    let summary = |sx: &Sx| {
        let state = sx.state.clone();
        let tenant = sx.fx.tenant.clone();
        async move {
            scripts::list(&state, &tenant, page(), None)
                .await
                .unwrap()
                .items
                .remove(0)
                .exec_status
        }
    };
    assert_eq!(summary(&sx).await, Some(GrantStatus::Pending));

    decide(&sx, &of("a"), ApprovalStatus::Approved, Some("va bene")).await;
    // `pending` pesa più di `approved`.
    assert_eq!(summary(&sx).await, Some(GrantStatus::Pending));
    decide(&sx, &of("b"), ApprovalStatus::Refused, Some("no")).await;
    assert_eq!(summary(&sx).await, Some(GrantStatus::Refused));
    let detail = scripts::get(&sx.state, sx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(detail.exec[0].status, GrantStatus::Approved);
    assert_eq!(detail.exec[0].note.as_deref(), Some("va bene"));
    assert_eq!(detail.exec[1].status, GrantStatus::Refused);
    assert_eq!(detail.exec[1].note.as_deref(), Some("no"));
    let mut approved = of("a");
    approved.status = ApprovalStatus::Approved;
    decide(&sx, &approved, ApprovalStatus::Revoked, None).await;
    assert_eq!(summary(&sx).await, Some(GrantStatus::Revoked));

    // Uno script senza richieste non ha stato.
    sx.create(simple("senza", CODE), false).await.unwrap();
    let listed = scripts::list(&sx.state, sx.tenant(), page(), Some("senza".into()))
        .await
        .unwrap();
    assert_eq!(listed.items[0].exec_status, None);

    // Il codice cambia: la coppia corrente è nuova, il tenant la vede
    // `pending` (P19) e il vecchio record resta `superseded` o com'è.
    let new_code = sx
        .update(
            &created.id,
            json!({"code": format!("// v2\n{CODE}")}),
            false,
        )
        .await
        .unwrap();
    assert!(
        new_code
            .exec
            .iter()
            .all(|e| e.status == GrantStatus::Pending)
    );
}

#[tokio::test]
async fn delete_withdraws() {
    let sx = sfx(true).await;
    let created = sx.create(input(prog()), false).await.unwrap();
    let records = control_records(&sx, &created.id).await;
    decide(&sx, &records[0], ApprovalStatus::Approved, None).await;
    scripts::delete(&sx.state, sx.tenant(), &sx.admin, &created.id)
        .await
        .unwrap();
    let records = control_records(&sx, &created.id).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, ApprovalStatus::Withdrawn);
}

#[tokio::test]
async fn sync_failure_is_503_and_retry_resyncs() {
    let sx = sfx(true).await;
    let created = sx.create(simple("apri", CODE), false).await.unwrap();
    let patch = json!({"exec": [{"name": "prog", "path": "/usr/bin/echo",
                                 "args": [], "reason": "apre"}]});
    // Il database di controllo non risponde: il tenant sì.
    let dead =
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=200")
            .await
            .unwrap();
    let broken = AppState {
        mongo: std::sync::Arc::new(dead),
        ..sx.state.clone()
    };
    let error = scripts::update(
        &broken,
        sx.tenant(),
        &sx.admin,
        &created.id,
        serde_json::from_value::<ScriptPatchInput>(patch.clone()).unwrap(),
        false,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, ServiceError::Unavailable { .. }),
        "{error:?}"
    );
    assert_eq!(error.status().as_u16(), 503);
    // Il messaggio manda a salvare di nuovo lo script, non a ripetere la
    // creazione.
    let ServiceError::Unavailable { message } = &error else {
        unreachable!()
    };
    assert!(message.contains("salvalo di nuovo"), "{message}");
    // Lo script è salvato, senza record.
    let saved = scripts::get(&sx.state, sx.tenant(), &created.id)
        .await
        .unwrap();
    assert_eq!(saved.exec.len(), 1);
    assert!(control_records(&sx, &created.id).await.is_empty());
    // Lo stesso PATCH con lo stato normale crea il record.
    let again = sx.update(&created.id, patch, false).await.unwrap();
    assert_eq!(again.exec[0].status, GrantStatus::Pending);
    assert_eq!(control_records(&sx, &created.id).await.len(), 1);
}
