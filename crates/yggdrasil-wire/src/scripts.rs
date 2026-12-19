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

/// Linguaggio di uno script: JavaScript (pezzo 4) o Python (pezzo 5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Javascript,
    Python,
}

/// Schema di un permesso di rete. Gli schemi dei database (pezzo 6, spec
/// `2026-12-19-phase5-db-design.md` §13.1) valgono solo per i permessi di
/// database: una richiesta `http` verso di loro non trova corrispondenza
/// (`not_granted`). MariaDB usa `mysql`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    Https,
    /// Si salva, ma a tempo di esecuzione vale solo verso le reti interne
    /// aperte al tenant (`insecure` altrimenti).
    Http,
    /// PostgreSQL.
    Postgres,
    /// MySQL e MariaDB.
    Mysql,
    /// SQL Server.
    Mssql,
    /// MongoDB.
    Mongodb,
}

impl Scheme {
    /// La porta di un permesso di rete senza `port`.
    pub fn default_port(self) -> u16 {
        match self {
            Scheme::Https => 443,
            Scheme::Http => 80,
            Scheme::Postgres => 5432,
            Scheme::Mysql => 3306,
            Scheme::Mssql => 1433,
            Scheme::Mongodb => 27017,
        }
    }

    /// Lo schema è quello di un motore di database.
    pub fn is_database(self) -> bool {
        matches!(
            self,
            Scheme::Postgres | Scheme::Mysql | Scheme::Mssql | Scheme::Mongodb
        )
    }
}

/// Motore di database di una stringa di connessione (lo dice lo schema
/// della stringa, non un campo del permesso).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbEngine {
    Postgres,
    /// MySQL e MariaDB.
    Mysql,
    Mssql,
    Mongodb,
}

impl DbEngine {
    /// Tutti i motori, nell'ordine della spec.
    pub const ALL: [DbEngine; 4] = [
        DbEngine::Postgres,
        DbEngine::Mysql,
        DbEngine::Mssql,
        DbEngine::Mongodb,
    ];

    /// Lo schema dei permessi di rete del motore.
    pub fn scheme(self) -> Scheme {
        match self {
            DbEngine::Postgres => Scheme::Postgres,
            DbEngine::Mysql => Scheme::Mysql,
            DbEngine::Mssql => Scheme::Mssql,
            DbEngine::Mongodb => Scheme::Mongodb,
        }
    }

    /// Il nome nel JSON, nel registro e nell'audit.
    pub fn as_str(self) -> &'static str {
        match self {
            DbEngine::Postgres => "postgres",
            DbEngine::Mysql => "mysql",
            DbEngine::Mssql => "mssql",
            DbEngine::Mongodb => "mongodb",
        }
    }
}

/// Permesso di database (§13.2 della spec dei database): lo script cita
/// `name`; la stringa di connessione è il valore del segreto `secret_id`
/// (tipo `database`), mai visibile allo script; ogni host della stringa sta
/// in `hosts`, e ognuno di questi in `network` con lo schema del motore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseGrant {
    /// Identificatore con cui lo script lo cita, unico fra i permessi di
    /// database dello script.
    pub name: String,
    pub secret_id: String,
    pub hosts: Vec<String>,
}

/// Permesso di rete: corrispondenza esatta di schema, host e porta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkGrant {
    /// Nome DNS in minuscolo senza punto finale, o IP letterale.
    pub host: String,
    pub scheme: Scheme,
    /// Assente: [`Scheme::default_port`] (443 per `https`, 80 per `http`,
    /// la porta del motore per i database).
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

/// Stato di un'approvazione `exec` nel database di controllo (pezzo 4b,
/// §16.2): il tenant ne vede quattro ([`GrantStatus`]), la piattaforma tutti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Refused,
    Revoked,
    /// Il codice o la richiesta sono cambiati: la coppia non è più corrente.
    Superseded,
    /// La richiesta è stata tolta o lo script cancellato.
    Withdrawn,
}

/// Un file registrato all'approvazione (interprete `#!` o caricatore
/// `PT_INTERP`). L'impronta è solo informativa (§16.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedFile {
    pub written_path: String,
    pub canonical_path: String,
    pub sha256_at_approval: String,
}

/// Il programma com'era all'approvazione (P3). Nessuna delle impronte
/// ferma l'esecuzione: sono mostrate accanto a quelle attuali.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedProgram {
    pub canonical_path: String,
    pub sha256_at_approval: String,
    pub size: u64,
    pub owner_uid: u32,
    pub mode: u32,
    #[serde(default)]
    pub interpreter: Option<ApprovedFile>,
    #[serde(default)]
    pub loader: Option<ApprovedFile>,
}

/// Un'approvazione per la piattaforma (elenco e dettaglio, senza codice).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecApprovalView {
    pub id: String,
    pub tenant: String,
    pub script_id: String,
    pub script_name: String,
    pub exec_name: String,
    pub revision: u32,
    pub code_sha256: String,
    pub request_sha256: String,
    pub request: ExecGrant,
    pub status: ApprovalStatus,
    #[serde(default)]
    pub program: Option<ApprovedProgram>,
    pub requested_at: Timestamp,
    pub requested_by: String,
    #[serde(default)]
    pub decided_at: Option<Timestamp>,
    #[serde(default)]
    pub decided_by: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// Nome di un controllo sul file del programma (P4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCheckName {
    AllowedDir,
    RegularFile,
    OwnerRoot,
    NotWritable,
    Ancestors,
    Format,
    Interpreter,
    Loader,
    ReadPaths,
}

/// Esito di un controllo sul file; `detail` è un testo nostro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCheck {
    pub name: FileCheckName,
    pub ok: bool,
    #[serde(default)]
    pub detail: Option<String>,
}

/// Il file com'è adesso, accanto a quello dell'approvazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramNow {
    pub canonical_path: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub interpreter_sha256: Option<String>,
    #[serde(default)]
    pub loader_sha256: Option<String>,
}

/// Dettaglio di un'approvazione: con il codice completo dello script se è
/// ancora quello della richiesta (§16.3, P10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecApprovalDetail {
    pub approval: ExecApprovalView,
    /// `None` se il codice dello script è cambiato.
    #[serde(default)]
    pub code: Option<String>,
    pub code_current: bool,
    /// Il linguaggio dello script, con il codice (`None` se il codice non
    /// è più quello della richiesta).
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(default)]
    pub checks: Vec<FileCheck>,
    #[serde(default)]
    pub current: Option<ProgramNow>,
}

/// Corpo di `approve`, `refuse` e `revoke`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDecision {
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
    /// Permessi di database (pezzo 6).
    #[serde(default)]
    pub database_count: u32,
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
    /// Permessi di database (pezzo 6).
    #[serde(default)]
    pub databases: Vec<DatabaseGrant>,
    /// `actuator <numero> <nome>`, `dynamic_route <nome>`.
    pub used_by: Vec<String>,
    /// `sandbox_unavailable`, `not_checked`, `secret_missing:<nome>`,
    /// `host_without_network:<nome>`, `db_secret_missing:<nome>`,
    /// `db_secret_invalid:<nome>`, `db_host_not_granted:<nome>`.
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
    /// Permessi di database (pezzo 6).
    #[serde(default)]
    pub databases: Vec<DatabaseGrant>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub databases: Option<Vec<DatabaseGrant>>,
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
    /// Moduli che uno script Python può importare (spec Python, §13.1).
    pub python_modules: Vec<String>,
    /// Versione del linguaggio Python degli script.
    pub python_version: String,
    /// Database degli script (pezzo 6): limiti della §19, motori, regole TLS.
    #[serde(default)]
    pub db: ScriptDbLimitsView,
}

/// Limiti dei database degli script (§19 della spec dei database), motori
/// ammessi e regole di TLS, come li mostra `GET /api/v1/scripts/sandbox`.
/// I valori vengono da `heimdall::limits`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDbLimitsView {
    /// Permessi di database per script.
    pub max_grants: u32,
    /// Host di un permesso di database.
    pub max_grant_hosts: u32,
    /// Operazioni `db` per corsa.
    pub max_ops: u32,
    /// Aperture di connessione per corsa.
    pub max_connects: u32,
    /// Righe per operazione se lo script non lo dice.
    pub default_rows: u32,
    /// Righe per operazione, al più.
    pub max_rows: u32,
    /// Byte della risposta allo script per operazione.
    pub max_response_bytes: u32,
    /// Byte di risposta allo script per corsa.
    pub max_run_bytes: u32,
    /// Byte ricevuti dal database per operazione.
    pub max_wire_bytes: u32,
    /// Testo SQL, in byte.
    pub max_sql_bytes: u32,
    /// Parametri di un enunciato.
    pub max_params: u32,
    /// Parametri di un enunciato, in tutto, in byte.
    pub max_params_bytes: u32,
    /// Enunciati di un `batch`.
    pub max_batch: u32,
    /// Documenti di un `insert`.
    pub max_insert_docs: u32,
    /// Filtro, modifica o documento, in byte.
    pub max_doc_bytes: u32,
    /// Tempo di un'operazione se lo script non lo dice, in millisecondi.
    pub default_timeout_ms: u32,
    /// Tempo di connessione, in secondi.
    pub connect_timeout_s: u32,
    /// Motori ammessi.
    pub engines: Vec<DbEngine>,
    /// Regole di TLS e di rete, una per voce (testo nostro).
    pub tls_rules: Vec<String>,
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
                        "reason": "Apre il varco con il relè della centralina" } ],
            "databases": [ { "name": "anagrafe", "secret_id": "6760a1b2c3d4e5f607182933",
                             "hosts": ["crm.example.com"] } ]
        })
    }

    #[test]
    fn script_language_wire_names() {
        assert_eq!(
            serde_json::to_value(Language::Javascript).unwrap(),
            json!("javascript")
        );
        assert_eq!(
            serde_json::to_value(Language::Python).unwrap(),
            json!("python")
        );
        assert!(serde_json::from_value::<Language>(json!("bash")).is_err());
        assert_eq!(Language::default(), Language::Javascript);
    }

    #[test]
    fn script_input_python_roundtrip() {
        let mut value = input();
        value["language"] = json!("python");
        let parsed: ScriptInput = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(parsed.language, Language::Python);
        assert_eq!(serde_json::to_value(&parsed).unwrap(), value);
    }

    /// Il linguaggio non si cambia con una modifica.
    #[test]
    fn script_patch_rejects_language() {
        assert!(serde_json::from_value::<ScriptPatchInput>(json!({"language": "python"})).is_err());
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
            databases: parsed.databases.clone(),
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

    fn approval_view() -> ExecApprovalView {
        let parsed: ScriptInput = serde_json::from_value(input()).unwrap();
        ExecApprovalView {
            id: "6761a1b2c3d4e5f607182940".into(),
            tenant: "acme".into(),
            script_id: "6761a1b2c3d4e5f607182931".into(),
            script_name: "crm_moroso".into(),
            exec_name: "cancello".into(),
            revision: 3,
            code_sha256: "ab".repeat(32),
            request_sha256: "cd".repeat(32),
            request: parsed.exec[0].clone(),
            status: ApprovalStatus::Approved,
            program: Some(ApprovedProgram {
                canonical_path: "/usr/local/bin/apri-varco".into(),
                sha256_at_approval: "ef".repeat(32),
                size: 4096,
                owner_uid: 0,
                mode: 0o755,
                interpreter: Some(ApprovedFile {
                    written_path: "/bin/sh".into(),
                    canonical_path: "/usr/bin/dash".into(),
                    sha256_at_approval: "01".repeat(32),
                }),
                loader: None,
            }),
            requested_at: Timestamp(1_700_000_000_000),
            requested_by: "mario".into(),
            decided_at: Some(Timestamp(1_700_000_100_000)),
            decided_by: Some("admin".into()),
            note: None,
        }
    }

    /// I sei stati delle approvazioni in snake_case sulla v1.
    #[test]
    fn approval_status_wire_names() {
        let all = [
            (ApprovalStatus::Pending, "pending"),
            (ApprovalStatus::Approved, "approved"),
            (ApprovalStatus::Refused, "refused"),
            (ApprovalStatus::Revoked, "revoked"),
            (ApprovalStatus::Superseded, "superseded"),
            (ApprovalStatus::Withdrawn, "withdrawn"),
        ];
        for (status, name) in all {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(name));
            let back: ApprovalStatus = serde_json::from_value(json!(name)).unwrap();
            assert_eq!(back, status);
        }
        assert!(serde_json::from_value::<ApprovalStatus>(json!("changed")).is_err());
        for (name, wire) in [
            (FileCheckName::AllowedDir, "allowed_dir"),
            (FileCheckName::RegularFile, "regular_file"),
            (FileCheckName::OwnerRoot, "owner_root"),
            (FileCheckName::NotWritable, "not_writable"),
            (FileCheckName::Ancestors, "ancestors"),
            (FileCheckName::Format, "format"),
            (FileCheckName::Interpreter, "interpreter"),
            (FileCheckName::Loader, "loader"),
            (FileCheckName::ReadPaths, "read_paths"),
        ] {
            assert_eq!(serde_json::to_value(name).unwrap(), json!(wire));
        }
    }

    /// Vista e dettaglio di un'approvazione vanno e tornano identici.
    #[test]
    fn approval_view_roundtrip() {
        let view = approval_view();
        let value = serde_json::to_value(&view).unwrap();
        assert_eq!(value["status"], json!("approved"));
        assert_eq!(value["request"]["path"], json!("/usr/local/bin/apri-varco"));
        assert_eq!(
            value["program"]["sha256_at_approval"],
            json!("ef".repeat(32))
        );
        assert_eq!(value["requested_at"], json!("2023-11-14T22:13:20Z"));
        let back: ExecApprovalView = serde_json::from_value(value).unwrap();
        assert_eq!(back, view);

        let detail = ExecApprovalDetail {
            approval: view,
            code: Some("function main() {}".into()),
            code_current: true,
            language: Some(Language::Javascript),
            checks: vec![
                FileCheck {
                    name: FileCheckName::OwnerRoot,
                    ok: true,
                    detail: None,
                },
                FileCheck {
                    name: FileCheckName::Format,
                    ok: false,
                    detail: Some("formato non ammesso".into()),
                },
            ],
            current: Some(ProgramNow {
                canonical_path: "/usr/local/bin/apri-varco".into(),
                sha256: "ef".repeat(32),
                size: 4096,
                interpreter_sha256: None,
                loader_sha256: Some("23".repeat(32)),
            }),
        };
        let value = serde_json::to_value(&detail).unwrap();
        assert_eq!(value["checks"][1]["name"], json!("format"));
        let back: ExecApprovalDetail = serde_json::from_value(value).unwrap();
        assert_eq!(back, detail);
    }

    #[test]
    fn approval_decision_rejects_unknown_fields() {
        let ok: ApprovalDecision = serde_json::from_value(json!({"note": "ok"})).unwrap();
        assert_eq!(ok.note.as_deref(), Some("ok"));
        let empty: ApprovalDecision = serde_json::from_value(json!({})).unwrap();
        assert_eq!(empty.note, None);
        assert!(
            serde_json::from_value::<ApprovalDecision>(json!({"note": "x", "extra": 1})).is_err()
        );
    }

    #[test]
    fn scheme_wire_names_and_default_ports() {
        for (scheme, name, port, database) in [
            (Scheme::Https, "https", 443, false),
            (Scheme::Http, "http", 80, false),
            (Scheme::Postgres, "postgres", 5432, true),
            (Scheme::Mysql, "mysql", 3306, true),
            (Scheme::Mssql, "mssql", 1433, true),
            (Scheme::Mongodb, "mongodb", 27017, true),
        ] {
            assert_eq!(serde_json::to_value(scheme).unwrap(), json!(name));
            assert_eq!(
                serde_json::from_value::<Scheme>(json!(name)).unwrap(),
                scheme
            );
            assert_eq!(scheme.default_port(), port, "{name}");
            assert_eq!(scheme.is_database(), database, "{name}");
        }
        // MariaDB usa `mysql`; gli alias delle stringhe non sono schemi di rete.
        for name in ["mariadb", "postgresql", "sqlserver", "mongodb+srv", "ftp"] {
            assert!(
                serde_json::from_value::<Scheme>(json!(name)).is_err(),
                "{name} accettato"
            );
        }
        for (engine, name) in DbEngine::ALL
            .into_iter()
            .zip(["postgres", "mysql", "mssql", "mongodb"])
        {
            assert_eq!(serde_json::to_value(engine).unwrap(), json!(name));
            assert_eq!(engine.as_str(), name);
            assert_eq!(serde_json::to_value(engine.scheme()).unwrap(), json!(name));
            assert!(engine.scheme().is_database());
        }
        let grant: NetworkGrant =
            serde_json::from_value(json!({"host": "db.example.com", "scheme": "postgres"}))
                .unwrap();
        assert_eq!(grant.scheme, Scheme::Postgres);
        assert_eq!(grant.port, None);
    }

    #[test]
    fn script_input_databases_default_empty() {
        let minimal: ScriptInput =
            serde_json::from_value(json!({"name": "a", "code": "x"})).unwrap();
        assert!(minimal.databases.is_empty());
        let parsed: ScriptInput = serde_json::from_value(input()).unwrap();
        assert_eq!(
            parsed.databases,
            vec![DatabaseGrant {
                name: "anagrafe".into(),
                secret_id: "6760a1b2c3d4e5f607182933".into(),
                hosts: vec!["crm.example.com".into()],
            }]
        );
        let patch: ScriptPatchInput = serde_json::from_value(json!({"code": "y"})).unwrap();
        assert_eq!(patch.databases, None);
        assert!(
            serde_json::to_value(&patch)
                .unwrap()
                .get("databases")
                .is_none()
        );
        let patch: ScriptPatchInput = serde_json::from_value(json!({"databases": []})).unwrap();
        assert_eq!(patch.databases, Some(vec![]));
        // Campo sconosciuto nel permesso (il motore non è un campo).
        let mut value = input();
        value["databases"][0]["engine"] = json!("postgres");
        assert!(serde_json::from_value::<ScriptInput>(value).is_err());
        // La vista dei limiti senza `db` si legge con i predefiniti.
        let mut limits = serde_json::to_value(ScriptLimitsView::default()).unwrap();
        limits.as_object_mut().unwrap().remove("db");
        let back: ScriptLimitsView = serde_json::from_value(limits).unwrap();
        assert_eq!(back.db, ScriptDbLimitsView::default());
    }
}
