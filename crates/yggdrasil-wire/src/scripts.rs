//! Script del tenant come li vedono v1, pannello e TUI (spec
//! `2026-12-17-phase5-muspell-js-design.md`, §13, §16, §17, §22): forme e
//! permessi tipizzati (ADR-0002, ADR-0008), nessuna logica. Limiti, host,
//! segreti e sintassi si controllano nel servizio.
//!
//! Ovunque in scrittura `deny_unknown_fields`: `pbx_api` e `fs` (§17) non
//! sono campi della risorsa, `"mode": "read"` (§13.2, §31.2) non è una
//! modalità di credenziale. I messaggi dedicati arrivano col servizio.

use crate::Timestamp;
use serde::{Deserialize, Serialize};

/// Linguaggio di uno script: solo JavaScript nel pezzo 4.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Javascript,
}

/// Schema di un permesso di rete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    Https,
    /// Si salva, ma a tempo di esecuzione vale solo verso le reti interne
    /// aperte al tenant (`insecure` altrimenti).
    Http,
}

/// Permesso di rete: corrispondenza esatta di schema, host e porta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkGrant {
    /// Nome DNS in minuscolo senza punto finale, o IP letterale.
    pub host: String,
    pub scheme: Scheme,
    /// Assente: 443 per `https`, 80 per `http`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// Come il valore di una credenziale entra in una richiesta. Lo script non
/// legge mai il valore: nessuna modalità `read`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialMode {
    /// `Authorization: Bearer <valore>`.
    Bearer,
    /// `Authorization: Basic <base64>`.
    Basic,
    /// Intestazione di nome `header_name`.
    Header { header_name: String },
    /// Parametro di query di nome `param`.
    Query { param: String },
}

/// Permesso di credenziale: il valore del segreto `secret_id` si inserisce
/// solo nelle richieste verso `hosts` (ognuno presente in `network`).
///
/// In JSON la modalità è piatta, come `HttpAuth` dei passi `http`:
/// `{"mode": "header", "header_name": "X-Api-Key", …}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CredentialGrantWire", into = "CredentialGrantWire")]
pub struct CredentialGrant {
    /// Identificatore con cui lo script la nomina, unico nello script.
    pub name: String,
    pub secret_id: String,
    pub mode: CredentialMode,
    pub hosts: Vec<String>,
}

/// Nome della modalità nel JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CredentialModeName {
    Bearer,
    Basic,
    Header,
    Query,
}

/// Forma JSON di [`CredentialGrant`].
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialGrantWire {
    name: String,
    secret_id: String,
    mode: CredentialModeName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    header_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    param: Option<String>,
    hosts: Vec<String>,
}

impl TryFrom<CredentialGrantWire> for CredentialGrant {
    type Error = &'static str;

    fn try_from(wire: CredentialGrantWire) -> Result<Self, Self::Error> {
        let mode = match (wire.mode, wire.header_name, wire.param) {
            (CredentialModeName::Bearer, None, None) => CredentialMode::Bearer,
            (CredentialModeName::Basic, None, None) => CredentialMode::Basic,
            (CredentialModeName::Header, Some(header_name), None) => {
                CredentialMode::Header { header_name }
            }
            (CredentialModeName::Query, None, Some(param)) => CredentialMode::Query { param },
            (CredentialModeName::Header, ..) => {
                return Err("la modalità header vuole header_name e nient'altro");
            }
            (CredentialModeName::Query, ..) => {
                return Err("la modalità query vuole param e nient'altro");
            }
            (CredentialModeName::Bearer | CredentialModeName::Basic, ..) => {
                return Err("le modalità bearer e basic non hanno header_name né param");
            }
        };
        Ok(CredentialGrant {
            name: wire.name,
            secret_id: wire.secret_id,
            mode,
            hosts: wire.hosts,
        })
    }
}

impl From<CredentialGrant> for CredentialGrantWire {
    fn from(grant: CredentialGrant) -> Self {
        let (mode, header_name, param) = match grant.mode {
            CredentialMode::Bearer => (CredentialModeName::Bearer, None, None),
            CredentialMode::Basic => (CredentialModeName::Basic, None, None),
            CredentialMode::Header { header_name } => {
                (CredentialModeName::Header, Some(header_name), None)
            }
            CredentialMode::Query { param } => (CredentialModeName::Query, None, Some(param)),
        };
        CredentialGrantWire {
            name: grant.name,
            secret_id: grant.secret_id,
            mode,
            header_name,
            param,
            hosts: grant.hosts,
        }
    }
}

/// Regola di un argomento di un programma: testo fisso o regex (ancorata
/// dal server). Nessun argomento libero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ArgRule {
    Literal(String),
    Pattern(String),
}

/// Richiesta di lanciare un programma (pezzo 4b, §16.1). Nel pezzo 4a la
/// lista resta vuota: il servizio rifiuta ogni richiesta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecGrant {
    pub name: String,
    /// Percorso assoluto normalizzato sotto le cartelle ammesse.
    pub path: String,
    /// Arità esatta.
    pub args: Vec<ArgRule>,
    #[serde(default)]
    pub read_paths: Vec<String>,
    /// Motivo, per la piattaforma.
    pub reason: String,
}

/// Stato di una richiesta `exec` visto dal tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantStatus {
    Pending,
    Approved,
    Refused,
    Revoked,
}

/// Una richiesta `exec` nel dettaglio, con lo stato e la nota della
/// piattaforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecGrantView {
    #[serde(flatten)]
    pub request: ExecGrant,
    pub status: GrantStatus,
    #[serde(default)]
    pub note: Option<String>,
}

/// Una riga dell'elenco: senza codice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub language: Language,
    pub revision: u32,
    pub network_count: u32,
    pub credential_count: u32,
    pub exec_count: u32,
    /// Lo stato peggiore fra le richieste `exec`, se ce ne sono.
    pub exec_status: Option<GrantStatus>,
    /// Attuatori e instradamenti che lo usano.
    pub used_by_count: u32,
    pub updated_at: Option<Timestamp>,
}

/// Uno script per intero (`Scripts: Lettura`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDetail {
    pub id: String,
    pub name: String,
    pub description: String,
    pub language: Language,
    pub code: String,
    /// SHA-256 esadecimale dei byte esatti di `code`.
    pub code_sha256: String,
    /// +1 a ogni modifica del codice.
    pub revision: u32,
    pub network: Vec<NetworkGrant>,
    pub credentials: Vec<CredentialGrant>,
    pub exec: Vec<ExecGrantView>,
    /// `actuator <numero> <nome>`, `dynamic_route <nome>`.
    pub used_by: Vec<String>,
    /// `sandbox_unavailable`, `not_checked`, `secret_missing:<nome>`,
    /// `host_without_network:<nome>`.
    pub problems: Vec<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub updated_by: Option<String>,
}

/// Creazione di uno script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub language: Language,
    pub code: String,
    #[serde(default)]
    pub network: Vec<NetworkGrant>,
    #[serde(default)]
    pub credentials: Vec<CredentialGrant>,
    #[serde(default)]
    pub exec: Vec<ExecGrant>,
}

/// Modifica parziale: un campo assente resta com'è; le liste si
/// sostituiscono per intero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptPatchInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Vec<NetworkGrant>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<Vec<CredentialGrant>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<Vec<ExecGrant>>,
}

/// Limiti degli script (§18), come li mostra `GET /api/v1/scripts/sandbox`.
/// I valori vengono da `heimdall::limits`: questo crate non li conosce.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptLimitsView {
    pub max_scripts: u32,
    pub max_code_bytes: u32,
    pub max_network_grants: u32,
    pub max_credential_grants: u32,
    pub max_exec_grants: u32,
    pub max_credential_hosts: u32,
    pub timeout_s_min: u32,
    pub timeout_s_max: u32,
    pub timeout_s_default: u32,
    pub check_timeout_s: u32,
    pub heap_mb: u32,
    pub stack_kb: u32,
    pub max_http_requests: u32,
    pub max_request_body_bytes: u32,
    pub max_response_body_bytes: u32,
    pub max_log_lines: u32,
    pub max_log_chars: u32,
    pub max_outputs: u32,
    pub max_destinations: u32,
    pub max_result_bytes: u32,
    pub max_processes_platform: u32,
    pub max_processes_per_tenant: u32,
}

/// Stato dell'isolamento (esito dell'ultima sonda) e limiti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxView {
    pub available: bool,
    pub landlock_abi: Option<u8>,
    /// Perché gli script non possono girare (testo nostro, senza dettagli
    /// del kernel).
    pub reason: Option<String>,
    pub checked_at: Option<Timestamp>,
    pub limits: ScriptLimitsView,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn input() -> Value {
        json!({
            "name": "crm_moroso",
            "description": "Chiede al CRM se il chiamante è moroso",
            "language": "javascript",
            "code": "function main(vars) { return { vars: { moroso: \"no\" } }; }",
            "network": [ { "host": "crm.example.com", "scheme": "https", "port": 443 },
                         { "host": "192.168.10.5", "scheme": "http", "port": 8080 } ],
            "credentials": [ { "name": "crm", "secret_id": "6760a1b2c3d4e5f607182930",
                               "mode": "bearer", "hosts": ["crm.example.com"] },
                             { "name": "erp", "secret_id": "6760a1b2c3d4e5f607182931",
                               "mode": "header", "header_name": "X-Api-Key",
                               "hosts": ["192.168.10.5"] },
                             { "name": "mappe", "secret_id": "6760a1b2c3d4e5f607182932",
                               "mode": "query", "param": "key",
                               "hosts": ["crm.example.com"] } ],
            "exec": [ { "name": "cancello", "path": "/usr/local/bin/apri-varco",
                        "args": [ { "literal": "--varco" }, { "pattern": "[0-9]{1,3}" } ],
                        "read_paths": ["/etc/apri-varco.conf"],
                        "reason": "Apre il varco con il relè della centralina" } ]
        })
    }

    /// La creazione del §13.2 (e del §16.1) si legge e si riscrive identica;
    /// le modalità `header` e `query` portano il proprio campo accanto a
    /// `mode`, come `HttpAuth`.
    #[test]
    fn script_input_roundtrip() {
        let parsed: ScriptInput = serde_json::from_value(input()).unwrap();
        assert_eq!(parsed.language, Language::Javascript);
        assert_eq!(parsed.network[0].scheme, Scheme::Https);
        assert_eq!(parsed.network[1].port, Some(8080));
        assert_eq!(parsed.credentials[0].mode, CredentialMode::Bearer);
        assert_eq!(
            parsed.credentials[1].mode,
            CredentialMode::Header {
                header_name: "X-Api-Key".into()
            }
        );
        assert_eq!(
            parsed.credentials[2].mode,
            CredentialMode::Query {
                param: "key".into()
            }
        );
        assert_eq!(
            parsed.exec[0].args,
            vec![
                ArgRule::Literal("--varco".into()),
                ArgRule::Pattern("[0-9]{1,3}".into())
            ]
        );
        assert_eq!(serde_json::to_value(&parsed).unwrap(), input());

        let minimal: ScriptInput =
            serde_json::from_value(json!({"name": "a", "code": "x"})).unwrap();
        assert_eq!(minimal.language, Language::Javascript);
        assert!(minimal.network.is_empty() && minimal.credentials.is_empty());
        assert!(minimal.exec.is_empty() && minimal.description.is_empty());

        let patch: ScriptPatchInput =
            serde_json::from_value(json!({"code": "y", "network": []})).unwrap();
        assert_eq!(patch.code.as_deref(), Some("y"));
        assert_eq!(patch.network, Some(vec![]));
        assert_eq!(patch.name, None);
        assert_eq!(patch.credentials, None);
    }

    /// `"mode": "read"` non esiste (§13.2, §31.2): nessuna credenziale è
    /// leggibile dallo script. Una modalità senza il suo campo, o con il
    /// campo di un'altra, non si legge.
    #[test]
    fn credential_mode_read_rejected() {
        let grant = |extra: Value| {
            let mut value = json!({"name": "crm", "secret_id": "6760a1b2c3d4e5f607182930",
                                   "hosts": ["crm.example.com"]});
            for (key, item) in extra.as_object().unwrap() {
                value[key] = item.clone();
            }
            serde_json::from_value::<CredentialGrant>(value)
        };
        assert!(grant(json!({"mode": "bearer"})).is_ok());
        assert!(grant(json!({"mode": "basic"})).is_ok());
        for bad in [
            json!({"mode": "read"}),
            json!({"mode": "Read"}),
            json!({"mode": "header"}),
            json!({"mode": "query"}),
            json!({"mode": "bearer", "header_name": "X"}),
            json!({"mode": "header", "header_name": "X", "param": "p"}),
            json!({"mode": "bearer", "value": "segreto"}),
            json!({}),
        ] {
            assert!(grant(bad.clone()).is_err(), "{bad}");
        }
        let mut whole = input();
        whole["credentials"][0]["mode"] = json!("read");
        assert!(serde_json::from_value::<ScriptInput>(whole).is_err());
    }

    /// `pbx_api` e `fs` (§17) non sono campi della risorsa: creazione e
    /// modifica li rifiutano come ogni campo sconosciuto, anche dentro un
    /// permesso.
    #[test]
    fn grant_fields_pbx_api_and_fs_rejected() {
        for field in ["pbx_api", "fs"] {
            let mut create = input();
            create[field] = json!([]);
            assert!(
                serde_json::from_value::<ScriptInput>(create).is_err(),
                "{field}"
            );
            assert!(
                serde_json::from_value::<ScriptPatchInput>(json!({ field: [] })).is_err(),
                "{field}"
            );
        }
        for (list, extra) in [
            (
                "network",
                json!({"host": "a.example", "scheme": "https", "fs": true}),
            ),
            (
                "exec",
                json!({"name": "a", "path": "/usr/bin/a", "args": [],
                            "read_paths": [], "reason": "r", "write_paths": []}),
            ),
            ("network", json!({"host": "a.example", "scheme": "ftp"})),
            (
                "exec",
                json!({"name": "a", "path": "/usr/bin/a",
                            "args": [{"free": true}], "read_paths": [], "reason": "r"}),
            ),
        ] {
            let mut create = input();
            create[list] = json!([extra]);
            assert!(
                serde_json::from_value::<ScriptInput>(create.clone()).is_err(),
                "{create}"
            );
        }
    }

    /// Stati di una richiesta `exec`, vista della sandbox e dettaglio.
    #[test]
    fn views_roundtrip() {
        for (status, name) in [
            (GrantStatus::Pending, "pending"),
            (GrantStatus::Approved, "approved"),
            (GrantStatus::Refused, "refused"),
            (GrantStatus::Revoked, "revoked"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(name));
        }
        let parsed: ScriptInput = serde_json::from_value(input()).unwrap();
        let detail = ScriptDetail {
            id: "6761a1b2c3d4e5f607182931".into(),
            name: parsed.name.clone(),
            description: parsed.description.clone(),
            language: parsed.language,
            code: parsed.code.clone(),
            code_sha256: "ab".repeat(32),
            revision: 3,
            network: parsed.network.clone(),
            credentials: parsed.credentials.clone(),
            exec: vec![ExecGrantView {
                request: parsed.exec[0].clone(),
                status: GrantStatus::Pending,
                note: None,
            }],
            used_by: vec!["actuator 600 cancello".into()],
            problems: vec!["sandbox_unavailable".into()],
            created_at: None,
            updated_at: None,
            updated_by: Some("mario".into()),
        };
        let value = serde_json::to_value(&detail).unwrap();
        assert_eq!(value["exec"][0]["path"], json!("/usr/local/bin/apri-varco"));
        assert_eq!(value["exec"][0]["status"], json!("pending"));
        let back: ScriptDetail = serde_json::from_value(value).unwrap();
        assert_eq!(back, detail);

        let sandbox = SandboxView {
            available: false,
            landlock_abi: None,
            reason: Some("Landlock non attivo".into()),
            checked_at: None,
            limits: ScriptLimitsView::default(),
        };
        let back: SandboxView =
            serde_json::from_value(serde_json::to_value(&sandbox).unwrap()).unwrap();
        assert_eq!(back, sandbox);
    }
}
