//! Servizio degli script (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §13, §20-§22): elenco,
//! dettaglio, creazione, modifica, cancellazione, verifica della sintassi
//! (`muspell check`) e stato dell'isolamento, per v1, pannello e TUI.
//!
//! I tipi sono quelli di `yggdrasil_wire::scripts`. Chi cambia le
//! credenziali (o toglie un host citato da una credenziale) ha bisogno anche
//! di `Vault: Scrittura` (`may_use_secrets`, Ruling P8); il solo codice no.
//! Nei log e nell'audit mai il codice, i valori né gli URL oltre l'origine.
//!
//! La verifica della sintassi avvia `muspell check` con lo stesso
//! isolamento delle corse (`ready` controllato prima di leggere l'esito),
//! al più 2 secondi, con un posto del limitatore atteso al più 2 secondi.
//! Senza isolamento confermato dalla sonda nessun processo parte: lo script
//! si salva senza verifica (`problems: ["sandbox_unavailable"]`, §10.6);
//! con il limitatore pieno si salva con `not_checked`. Nessuna di queste
//! vie esegue il codice: `check` compila soltanto.
//!
//! Database (pezzo 6, spec `2026-12-19-phase5-db-design.md` §13): i
//! permessi `databases` come le credenziali (`Vault: Scrittura` per
//! cambiarli o per togliere da `network` un host che citano); al
//! salvataggio la stringa di connessione si risolve dal portafoglio (in
//! `Zeroizing`, mai nel log) e ogni suo host con la sua porta deve stare
//! fra gli `hosts` del permesso e in `network` con lo schema del motore. Un
//! loopback o un link-local in `network` con lo schema di un database si
//! salva solo se la lista della piattaforma lo ammette per il tenant con
//! quella porta (§13.1).
//!
//! Python (pezzo 5, spec `2026-12-19-phase5-python-design.md` §14, §22): la
//! verifica usa il linguaggio dello script; il linguaggio si sceglie alla
//! creazione e non si cambia (`PATCH` con `language` è 422 col messaggio
//! dedicato); l'audit `script.create` lo registra accanto al nome.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use mongodb::bson::doc;
use mongodb::bson::oid::ObjectId;
use serde_json::Value;
use yggdrasil_heimdall::error::StepIssue;
use yggdrasil_heimdall::exec_approvals as approvals_store;
use yggdrasil_heimdall::exec_rules::{request_sha256, validate_requests};
use yggdrasil_heimdall::limits::{
    DB_CONNECT_TIMEOUT_S, DEFAULT_DB_ROWS, DEFAULT_DB_TIMEOUT_MS, DEFAULT_SCRIPT_TIMEOUT_S,
    MAX_CREDENTIAL_HOSTS, MAX_DB_BATCH, MAX_DB_DOC_BYTES, MAX_DB_GRANT_HOSTS, MAX_DB_INSERT_DOCS,
    MAX_DB_PARAMS, MAX_DB_PARAMS_BYTES, MAX_DB_RESPONSE_BYTES, MAX_DB_ROWS, MAX_DB_RUN_BYTES,
    MAX_DB_SQL_BYTES, MAX_DB_WIRE_BYTES, MAX_SCRIPT_CODE_BYTES, MAX_SCRIPT_CREDENTIAL_GRANTS,
    MAX_SCRIPT_DB_CONNECTS, MAX_SCRIPT_DB_GRANTS, MAX_SCRIPT_DB_OPS, MAX_SCRIPT_DESTINATIONS,
    MAX_SCRIPT_EXEC_GRANTS, MAX_SCRIPT_HTTP_REQUESTS, MAX_SCRIPT_LOG_CHARS, MAX_SCRIPT_LOG_LINES,
    MAX_SCRIPT_NETWORK_GRANTS, MAX_SCRIPT_OUTPUTS, MAX_SCRIPT_PROCESSES_PER_TENANT,
    MAX_SCRIPT_PROCESSES_PLATFORM, MAX_SCRIPT_REQUEST_BODY, MAX_SCRIPT_RESPONSE_BODY,
    MAX_SCRIPT_RESULT_BYTES, MAX_SCRIPTS_PER_TENANT, PYTHON_MODULES, PYTHON_VERSION,
    SCRIPT_CHECK_TIMEOUT_S, SCRIPT_HEAP_MB, SCRIPT_STACK_KB, SCRIPT_TIMEOUT_S,
};
use yggdrasil_heimdall::scripts::{
    self as store, Script, ScriptDraft, ScriptHead, ScriptsError, update_script_from,
};
use yggdrasil_sandbox::client::ScriptChild;
use yggdrasil_sandbox::proto::{self, ChildMsg, ErrorKind, Init, Mode, PROTOCOL_VERSION};
use yggdrasil_telephony::references::{Ref, script_users};
use yggdrasil_vault::{SecretDoc, SecretKind, VAULT_SECRETS_COLLECTION};

use super::actor::Actor;
use super::actuators::{parse_id, timestamp};
use super::page::{Page, PageRequest};
use super::users::{record_audit, with_admin_lock};
use super::{ServiceError, audit, vault};
use crate::scripts::child_language;
use crate::scripts::db::{ScriptDbNetwork, uri};
use crate::scripts::sandbox::child_limits;
use crate::tenant::{AppState, TenantContext};
use crate::webhooks::net::{AddressClass, classify};
use yggdrasil_ui::scripts::{language_code, language_of};

pub use yggdrasil_wire::scripts::{
    ApprovalStatus, ArgRule, CredentialGrant, CredentialMode, DatabaseGrant, DbEngine, ExecGrant,
    ExecGrantView, GrantStatus, Language, NetworkGrant, SandboxView, Scheme, ScriptDbLimitsView,
    ScriptDetail, ScriptInput, ScriptLimitsView, ScriptPatchInput, ScriptSummary,
};

/// Il tipo dei riferimenti a un segreto che vengono da uno script (vault,
/// `Reference { kind: "script", id, name }`).
pub const REFERENCE_KIND: &str = "script";

/// Segnalazioni del dettaglio (§13.1).
pub const PROBLEM_SANDBOX_UNAVAILABLE: &str = "sandbox_unavailable";
pub const PROBLEM_NOT_CHECKED: &str = "not_checked";
pub const PROBLEM_SECRET_MISSING: &str = "secret_missing";
pub const PROBLEM_HOST_WITHOUT_NETWORK: &str = "host_without_network";
/// Segnalazioni dei permessi di database (§13.5 della spec dei database).
pub const PROBLEM_DB_SECRET_MISSING: &str = "db_secret_missing";
pub const PROBLEM_DB_SECRET_INVALID: &str = "db_secret_invalid";
pub const PROBLEM_DB_HOST_NOT_GRANTED: &str = "db_host_not_granted";

/// Voci per pagina: massimo.
const MAX_PAGE: u32 = 200;
/// Caratteri della descrizione.
const MAX_DESCRIPTION_CHARS: usize = 500;
/// Byte di stderr di `muspell check` letti per misurarli nel log.
const STDERR_CAP: usize = 16 * 1024;
/// Attesa dell'uscita di `muspell check` dopo l'esito.
const EXIT_GRACE: Duration = Duration::from_millis(200);

const DUPLICATE_NAME: &str = "Esiste già uno script con questo nome.";
const MODE_READ: &str = "Modalità «read» non ammessa: le credenziali non sono leggibili dagli \
script (si usano solo come intestazione, «basic» o parametro).";
const PBX_API: &str = "Le API del centralino per gli script arrivano con gli agenti (Fase 6).";
const FS: &str = "L'accesso ai file non è disponibile per gli script.";
const EXEC_REQUESTS_UNAVAILABLE: &str = "Lo script è salvato, ma le richieste di programmi non sono \
registrate: apri lo script e salvalo di nuovo.";
const EXEC_STATE_UNAVAILABLE: &str = "Lo stato delle richieste di programmi non è disponibile: \
riprova fra poco.";
const CHECK_BUSY: &str = "Troppi script in esecuzione: riprova la verifica fra poco.";
const SANDBOX_BROKEN: &str = "La verifica del codice non è riuscita: l'isolamento degli script \
non ha risposto come previsto.";
const LANGUAGE_IMMUTABLE: &str = "Il linguaggio di uno script non si cambia: crea un nuovo script";
const LANGUAGE_INVALID: &str = "Linguaggio non valido: «javascript» o «python».";
/// Il 422 di un host della stringa fuori dal permesso: senza dire quale
/// (l'host fa parte del valore del segreto, Ruling 8).
const DB_HOST_NOT_GRANTED: &str =
    "un host della stringa di connessione non è fra gli host del permesso";

// ---------------------------------------------------------------------------
// Forma del corpo (serde): i 422 dedicati
// ---------------------------------------------------------------------------

/// Campi della risorsa, per attribuire un errore di forma al suo campo.
const FIELDS: [&str; 8] = [
    "credentials",
    "databases",
    "network",
    "exec",
    "description",
    "language",
    "code",
    "name",
];

/// Il campo citato da un errore di serde (il testo non esce di qui).
fn field_of(error: &serde_json::Error) -> &'static str {
    let text = error.to_string();
    FIELDS
        .iter()
        .copied()
        .find(|field| text.contains(&format!("`{field}`")))
        .or_else(|| FIELDS.iter().copied().find(|field| text.contains(field)))
        .unwrap_or("body")
}

/// I 422 dedicati prima di serde (§13.2, §17): `pbx_api`, `fs` e una
/// credenziale con `mode: read`.
fn dedicated(value: &Value) -> Result<(), ServiceError> {
    let Some(object) = value.as_object() else {
        return Ok(());
    };
    if object.contains_key("pbx_api") {
        return Err(ServiceError::invalid("pbx_api", PBX_API));
    }
    if object.contains_key("fs") {
        return Err(ServiceError::invalid("fs", FS));
    }
    let read = object
        .get("credentials")
        .and_then(Value::as_array)
        .is_some_and(|grants| {
            grants.iter().any(|grant| {
                grant
                    .get("mode")
                    .and_then(Value::as_str)
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("read"))
            })
        });
    if read {
        return Err(ServiceError::invalid("credentials", MODE_READ));
    }
    Ok(())
}

/// Il 422 di un `language` diverso da `javascript`/`python` (§22): serde
/// direbbe solo «unknown variant», senza il campo.
pub fn check_language(value: &Value) -> Result<(), ServiceError> {
    match value.get("language") {
        None => Ok(()),
        Some(Value::String(name)) if language_of(name).is_some() => Ok(()),
        Some(_) => Err(ServiceError::invalid("language", LANGUAGE_INVALID)),
    }
}

fn shape_error(error: &serde_json::Error) -> ServiceError {
    tracing::debug!("script: corpo non valido: {error}");
    let field = field_of(error);
    ServiceError::invalid(
        field,
        format!("Il corpo della richiesta non è valido ({field})."),
    )
}

/// Il corpo di una creazione, con i 422 dedicati di `pbx_api`, `fs` e
/// `mode: read`; ogni altro errore di forma è un 422 sul campo, senza il
/// testo di serde.
pub fn parse_input(value: Value) -> Result<ScriptInput, ServiceError> {
    dedicated(&value)?;
    check_language(&value)?;
    serde_json::from_value(value).map_err(|error| shape_error(&error))
}

/// Come [`parse_input`], per una modifica; `language` non si cambia
/// (§14.2): 422 col messaggio dedicato, qualunque sia il valore.
pub fn parse_patch(value: Value) -> Result<ScriptPatchInput, ServiceError> {
    dedicated(&value)?;
    if value.get("language").is_some() {
        return Err(ServiceError::invalid("language", LANGUAGE_IMMUTABLE));
    }
    serde_json::from_value(value).map_err(|error| shape_error(&error))
}

// ---------------------------------------------------------------------------
// Validazione (§13.1, §13.2, §13.4)
// ---------------------------------------------------------------------------

fn row(path: String, message: &str) -> StepIssue {
    StepIssue {
        path,
        message: message.to_string(),
    }
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn validate_name(name: &str) -> Result<(), ServiceError> {
    if !valid_identifier(name) || name == yggdrasil_telephony::validation::RESERVED_NAME {
        return Err(ServiceError::invalid(
            "name",
            "Il nome dello script va da 1 a 64 caratteri fra lettere ASCII, cifre e «_», \
             diverso da «new».",
        ));
    }
    Ok(())
}

fn validate_code(code: &str) -> Result<(), ServiceError> {
    if code.is_empty() {
        return Err(ServiceError::invalid("code", "Il codice è vuoto."));
    }
    if code.len() > MAX_SCRIPT_CODE_BYTES {
        return Err(ServiceError::invalid("code", "Il codice supera i 64 KiB."));
    }
    if code.contains('\0') {
        return Err(ServiceError::invalid(
            "code",
            "Il codice contiene un byte NUL.",
        ));
    }
    Ok(())
}

/// Un nome DNS in minuscolo senza punto finale: etichette di 1-63
/// caratteri fra `a-z`, `0-9` e `-` (non in testa né in coda), al più 253
/// caratteri.
fn valid_dns_name(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// Il problema dell'host di un permesso di rete, se ce n'è uno.
fn host_issue(host: &str) -> Option<&'static str> {
    if host.contains('*') {
        return Some("caratteri jolly non ammessi: un permesso per ogni host");
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return (classify(ip) == AddressClass::Forbidden).then_some(
            "indirizzo in una classe vietata (loopback, link-local, multicast, non specificato)",
        );
    }
    if host.is_empty() {
        return Some("host vuoto");
    }
    // `127.1`, `2130706433`, `0x7f.0.0.1`: il risolutore li leggerebbe come
    // IPv4, il controllo come nomi (stessa regola delle stringhe di
    // connessione).
    if uri::numeric_host(host) {
        return Some("indirizzo IPv4 in forma abbreviata o numerica: scrivilo come a.b.c.d");
    }
    if !valid_dns_name(host) {
        return Some(
            "host non valido: un nome DNS in minuscolo senza punto finale, o un indirizzo IP",
        );
    }
    None
}

fn effective_port(grant: &NetworkGrant) -> u16 {
    grant.port.unwrap_or(grant.scheme.default_port())
}

/// Loopback (`127.0.0.0/8`, `::1`) o link-local (`169.254.0.0/16`,
/// `fe80::/10`), anche dentro un IPv6 mappato: le sole classi vietate che
/// la lista dei database della piattaforma può aprire (§11.2).
fn loopback_or_link_local(ip: IpAddr) -> bool {
    match yggdrasil_telephony::security::canonical_ip(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// Indirizzi non pubblici ammessi dalla piattaforma per i database degli
/// script, visti dal tenant che salva (§13.1, §14).
pub struct DbAdmissions<'a> {
    pub networks: &'a [ScriptDbNetwork],
    pub tenant: &'a str,
    /// Permessi di rete già salvati che restano ammessi senza rileggere la
    /// lista: in una modifica che non tocca `network` né `databases` (il
    /// solo codice, il nome, la descrizione), così una voce tolta dalla
    /// lista non blocca il salvataggio. La barriera vera è l'ammissione a
    /// tempo di esecuzione. Vuoto alla creazione e quando cambiano.
    pub saved: &'a [NetworkGrant],
}

impl DbAdmissions<'_> {
    /// Una voce della lista ammette `ip` con `port` per il tenant.
    fn admits(&self, ip: IpAddr, port: u16) -> bool {
        let ip = yggdrasil_telephony::security::canonical_ip(ip);
        self.networks.iter().any(|entry| {
            entry.network.contains(ip)
                && entry.ports.contains(&port)
                && entry
                    .tenants
                    .as_ref()
                    .is_none_or(|tenants| tenants.iter().any(|slug| slug == self.tenant))
        })
    }

    /// Un permesso di rete con lo schema di un database verso un IP
    /// letterale di loopback o link-local che la lista ammette con la sua
    /// porta.
    fn opens(&self, grant: &NetworkGrant) -> bool {
        grant.scheme.is_database()
            && grant.host.parse::<IpAddr>().is_ok_and(|ip| {
                loopback_or_link_local(ip)
                    && (self.saved.contains(grant) || self.admits(ip, effective_port(grant)))
            })
    }
}

fn network_rows(network: &[NetworkGrant], admissions: &DbAdmissions<'_>) -> Vec<StepIssue> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for (index, grant) in network.iter().enumerate() {
        if grant.port == Some(0) {
            rows.push(row(format!("network.{index}.port"), "porta non valida"));
            continue;
        }
        if let Some(message) = host_issue(&grant.host)
            && !admissions.opens(grant)
        {
            rows.push(row(format!("network.{index}.host"), message));
            continue;
        }
        if !seen.insert((grant.scheme, grant.host.clone(), effective_port(grant))) {
            rows.push(row(format!("network.{index}"), "permesso ripetuto"));
        }
    }
    rows
}

/// Nome di un'intestazione HTTP (token del RFC 9110), non fra quelle che
/// decide il client.
fn valid_header_name(name: &str) -> bool {
    const RESERVED: [&str; 4] = ["host", "content-length", "transfer-encoding", "connection"];
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
        && !RESERVED.contains(&name.to_ascii_lowercase().as_str())
}

fn valid_param(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-~".contains(c))
}

/// Le righe della forma delle credenziali (senza leggere il portafoglio).
fn credential_rows(credentials: &[CredentialGrant], network: &[NetworkGrant]) -> Vec<StepIssue> {
    let hosts: HashSet<&str> = network.iter().map(|grant| grant.host.as_str()).collect();
    let mut rows = Vec::new();
    let mut names = HashSet::new();
    for (index, grant) in credentials.iter().enumerate() {
        let base = format!("credentials.{index}");
        if !valid_identifier(&grant.name) {
            rows.push(row(
                format!("{base}.name"),
                "nome non valido: da 1 a 64 caratteri fra lettere ASCII, cifre e «_»",
            ));
        } else if !names.insert(grant.name.as_str()) {
            rows.push(row(format!("{base}.name"), "nome ripetuto"));
        }
        match &grant.mode {
            CredentialMode::Header { header_name } if !valid_header_name(header_name) => {
                rows.push(row(
                    format!("{base}.header_name"),
                    "nome dell'intestazione non valido",
                ));
            }
            CredentialMode::Query { param } if !valid_param(param) => {
                rows.push(row(
                    format!("{base}.param"),
                    "nome del parametro non valido",
                ));
            }
            _ => {}
        }
        if grant.hosts.is_empty() {
            rows.push(row(format!("{base}.hosts"), "almeno un host"));
        } else if grant.hosts.len() > MAX_CREDENTIAL_HOSTS {
            rows.push(row(
                format!("{base}.hosts"),
                &format!("al più {MAX_CREDENTIAL_HOSTS} host"),
            ));
        }
        let mut seen = HashSet::new();
        for (position, host) in grant.hosts.iter().enumerate() {
            let path = format!("{base}.hosts.{position}");
            if !hosts.contains(host.as_str()) {
                rows.push(row(path, "host non presente fra i permessi di rete"));
            } else if !seen.insert(host.as_str()) {
                rows.push(row(path, "host ripetuto"));
            }
        }
    }
    rows
}

/// Le righe della forma dei permessi di database (senza leggere il
/// portafoglio): nome unico, 1-10 host, ognuno presente in `network` con lo
/// schema di un database (quello del motore lo controlla
/// [`database_secret_rows`], che legge la stringa).
fn database_rows(databases: &[DatabaseGrant], network: &[NetworkGrant]) -> Vec<StepIssue> {
    let mut rows = Vec::new();
    let mut names = HashSet::new();
    for (index, grant) in databases.iter().enumerate() {
        let base = format!("databases.{index}");
        if !valid_identifier(&grant.name) {
            rows.push(row(
                format!("{base}.name"),
                "nome non valido: da 1 a 64 caratteri fra lettere ASCII, cifre e «_»",
            ));
        } else if !names.insert(grant.name.as_str()) {
            rows.push(row(format!("{base}.name"), "nome ripetuto"));
        }
        if grant.hosts.is_empty() {
            rows.push(row(format!("{base}.hosts"), "almeno un host"));
        } else if grant.hosts.len() > MAX_DB_GRANT_HOSTS {
            rows.push(row(
                format!("{base}.hosts"),
                &format!("al più {MAX_DB_GRANT_HOSTS} host"),
            ));
        }
        let mut seen = HashSet::new();
        for (position, host) in grant.hosts.iter().enumerate() {
            let path = format!("{base}.hosts.{position}");
            let granted = network
                .iter()
                .any(|rule| rule.scheme.is_database() && same_host(&rule.host, host));
            if !granted {
                rows.push(row(
                    path,
                    "host non presente fra i permessi di rete con lo schema di un database",
                ));
            } else if !seen.insert(host.as_str()) {
                rows.push(row(path, "host ripetuto"));
            }
        }
    }
    rows
}

fn databases_invalid(rows: Vec<StepIssue>) -> Result<(), ServiceError> {
    if rows.is_empty() {
        return Ok(());
    }
    Err(ServiceError::FieldRows {
        field: "databases",
        message: "Alcuni permessi di database non sono validi.".to_string(),
        rows,
    })
}

/// I campi di uno script prima di ogni lettura del database: 422 sul
/// primo campo sbagliato, con le righe per le liste.
fn validate_draft(draft: &ScriptDraft, admissions: &DbAdmissions<'_>) -> Result<(), ServiceError> {
    validate_name(&draft.name)?;
    if draft.description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(ServiceError::invalid(
            "description",
            "La descrizione è lunga al più 500 caratteri.",
        ));
    }
    validate_code(&draft.code)?;
    let exec_rows: Vec<StepIssue> = validate_requests(&draft.exec)
        .into_iter()
        .map(|issue| row(issue.path, issue.message))
        .collect();
    if !exec_rows.is_empty() {
        return Err(ServiceError::FieldRows {
            field: "exec",
            message: "Alcune richieste di programmi non sono valide.".to_string(),
            rows: exec_rows,
        });
    }
    if draft.network.len() > MAX_SCRIPT_NETWORK_GRANTS {
        return Err(ServiceError::invalid(
            "network",
            format!("Al più {MAX_SCRIPT_NETWORK_GRANTS} permessi di rete."),
        ));
    }
    let rows = network_rows(&draft.network, admissions);
    if !rows.is_empty() {
        return Err(ServiceError::FieldRows {
            field: "network",
            message: "Alcuni permessi di rete non sono validi.".to_string(),
            rows,
        });
    }
    if draft.credentials.len() > MAX_SCRIPT_CREDENTIAL_GRANTS {
        return Err(ServiceError::invalid(
            "credentials",
            format!("Al più {MAX_SCRIPT_CREDENTIAL_GRANTS} permessi di credenziale."),
        ));
    }
    credentials_invalid(credential_rows(&draft.credentials, &draft.network))?;
    if draft.databases.len() > MAX_SCRIPT_DB_GRANTS {
        return Err(ServiceError::invalid(
            "databases",
            format!("Al più {MAX_SCRIPT_DB_GRANTS} permessi di database."),
        ));
    }
    databases_invalid(database_rows(&draft.databases, &draft.network))
}

fn credentials_invalid(rows: Vec<StepIssue>) -> Result<(), ServiceError> {
    if rows.is_empty() {
        return Ok(());
    }
    Err(ServiceError::FieldRows {
        field: "credentials",
        message: "Alcuni permessi di credenziale non sono validi.".to_string(),
        rows,
    })
}

async fn vault_secret(
    tenant: &TenantContext,
    oid: &ObjectId,
) -> Result<Option<SecretDoc>, ServiceError> {
    tenant
        .db
        .collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
        .find_one(doc! { "_id": oid })
        .await
        .map_err(ServiceError::internal)
}

/// Ogni `secret_id` esiste nel portafoglio del tenant ed è compatibile con
/// `mode` (`basic` solo con `basic`; gli altri solo con `token`; `database`
/// mai), come i passi `http`.
async fn secret_rows(
    tenant: &TenantContext,
    credentials: &[CredentialGrant],
) -> Result<Vec<StepIssue>, ServiceError> {
    let mut rows = Vec::new();
    for (index, grant) in credentials.iter().enumerate() {
        let path = format!("credentials.{index}.secret_id");
        let found = match ObjectId::parse_str(&grant.secret_id) {
            Ok(oid) => vault_secret(tenant, &oid).await?,
            Err(_) => None,
        };
        let Some(secret) = found else {
            rows.push(row(path, "la credenziale non esiste"));
            continue;
        };
        let basic = grant.mode == CredentialMode::Basic;
        let message = match secret.kind {
            SecretKind::Database => {
                Some("una credenziale di tipo «database» non si usa in uno script")
            }
            SecretKind::Basic if !basic => {
                Some("questa modalità richiede una credenziale di tipo «token»")
            }
            SecretKind::Token if basic => {
                Some("la modalità «basic» richiede una credenziale di tipo «basic»")
            }
            SecretKind::Basic | SecretKind::Token => None,
        };
        if let Some(message) = message {
            rows.push(row(path, message));
        }
    }
    Ok(rows)
}

/// Esito della lettura della stringa di un permesso di database.
enum DbSecret {
    /// Il segreto non c'è o non si decifra con la chiave corrente.
    Missing,
    /// Il segreto non è di tipo `database`.
    WrongKind,
    /// La stringa non è valida (§12.2): il motivo, senza il valore.
    Invalid(uri::UriError),
    Valid(uri::DbUri),
}

/// La stringa di connessione del segreto, letta e scartata dal chiamante
/// (valore in `Zeroizing`, mai nel log). Senza chiave maestra: 503.
async fn read_db_secret(
    state: &AppState,
    tenant: &TenantContext,
    secret_id: &str,
) -> Result<DbSecret, ServiceError> {
    let resolved = state
        .vault
        .resolve(&tenant.db, tenant.slug.as_str(), secret_id)
        .await;
    let secret = match resolved {
        Ok(secret) => secret,
        Err(
            yggdrasil_vault::VaultError::KeyMissing | yggdrasil_vault::VaultError::KeyFileInvalid,
        ) => {
            return Err(ServiceError::VaultUnavailable);
        }
        Err(yggdrasil_vault::VaultError::Db(error)) => {
            tracing::debug!("script: segreto di database non letto: {error}");
            return Err(ServiceError::Internal);
        }
        Err(_) => return Ok(DbSecret::Missing),
    };
    if secret.kind != SecretKind::Database {
        return Ok(DbSecret::WrongKind);
    }
    Ok(match uri::parse(&secret.value) {
        Ok(parsed) => DbSecret::Valid(parsed),
        Err(error) => DbSecret::Invalid(error),
    })
}

/// Due host uguali: lo stesso IP (in qualunque forma testuale) o lo stesso
/// nome.
fn same_host(a: &str, b: &str) -> bool {
    match (a.parse::<IpAddr>(), b.parse::<IpAddr>()) {
        (Ok(x), Ok(y)) => {
            yggdrasil_telephony::security::canonical_ip(x)
                == yggdrasil_telephony::security::canonical_ip(y)
        }
        _ => a == b,
    }
}

/// Ogni host della stringa, con la sua porta, sta fra gli `hosts` del
/// permesso e in `network` con lo schema del motore; e ogni host del
/// permesso ha in `network` lo schema del motore.
pub(crate) fn db_hosts_covered(
    grant: &DatabaseGrant,
    parsed: &uri::DbUri,
    network: &[NetworkGrant],
) -> bool {
    let scheme = parsed.engine.scheme();
    let in_network = |host: &str, port: Option<u16>| {
        network.iter().any(|rule| {
            rule.scheme == scheme
                && same_host(&rule.host, host)
                && port.is_none_or(|port| effective_port(rule) == port)
        })
    };
    let uri_hosts = parsed.hosts.iter().all(|(host, port)| {
        grant.hosts.iter().any(|granted| same_host(granted, host)) && in_network(host, Some(*port))
    });
    uri_hosts && grant.hosts.iter().all(|host| in_network(host, None))
}

/// Ogni `secret_id` dei permessi di database esiste, è di tipo `database`,
/// ha una stringa valida e i suoi host sono coperti (§13.4). Le righe non
/// ripetono mai il valore né un suo host.
async fn database_secret_rows(
    state: &AppState,
    tenant: &TenantContext,
    databases: &[DatabaseGrant],
    network: &[NetworkGrant],
) -> Result<Vec<StepIssue>, ServiceError> {
    let mut rows = Vec::new();
    for (index, grant) in databases.iter().enumerate() {
        let path = format!("databases.{index}.secret_id");
        match read_db_secret(state, tenant, &grant.secret_id).await? {
            DbSecret::Missing => rows.push(row(path, "la credenziale non esiste")),
            DbSecret::WrongKind => rows.push(row(
                path,
                "un permesso di database richiede una credenziale di tipo «database»",
            )),
            DbSecret::Invalid(error) => rows.push(StepIssue {
                path,
                message: format!(
                    "la stringa di connessione non è valida: {}",
                    error.message()
                ),
            }),
            DbSecret::Valid(parsed) => {
                if !db_hosts_covered(grant, &parsed, network) {
                    rows.push(row(format!("databases.{index}.hosts"), DB_HOST_NOT_GRANTED));
                }
            }
        }
    }
    Ok(rows)
}

/// I permessi di database di uno script (§13.2, §13.4): forma e limiti,
/// poi il portafoglio (segreto `database` con stringa valida, ogni host
/// coperto). 422 `field: "databases"` con le righe `databases.N.…`.
pub async fn validate_databases(
    state: &AppState,
    tenant: &TenantContext,
    databases: &[DatabaseGrant],
    network: &[NetworkGrant],
) -> Result<(), ServiceError> {
    if databases.len() > MAX_SCRIPT_DB_GRANTS {
        return Err(ServiceError::invalid(
            "databases",
            format!("Al più {MAX_SCRIPT_DB_GRANTS} permessi di database."),
        ));
    }
    databases_invalid(database_rows(databases, network))?;
    databases_invalid(database_secret_rows(state, tenant, databases, network).await?)
}

/// La lista dei database della piattaforma vista dal tenant (presa una
/// volta per salvataggio).
fn db_networks(state: &AppState) -> std::sync::Arc<Vec<ScriptDbNetwork>> {
    match state.scripts.db_networks.read() {
        Ok(list) => list.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

// ---------------------------------------------------------------------------
// Verifica della sintassi (`muspell check`)
// ---------------------------------------------------------------------------

/// Esito di una verifica.
enum Checked {
    Ok,
    /// Errore di sintassi: messaggio per il 422 su `code`.
    Syntax(String),
    /// Isolamento non confermato dalla sonda: nessun processo.
    Unavailable,
    /// Limitatore pieno per 2 secondi.
    Busy,
    /// `muspell` non avviato, isolamento non confermato da `ready`, tempo
    /// scaduto o risposta fuori protocollo.
    Broken,
}

/// `muspell check` su `code` nel linguaggio `language` (vedi il commento
/// del modulo).
async fn run_check(
    state: &AppState,
    tenant: &TenantContext,
    language: Language,
    code: &str,
) -> Checked {
    let scripts = &state.scripts;
    if !scripts.sandbox.status().available {
        return Checked::Unavailable;
    }
    let limit = Duration::from_secs(u64::from(SCRIPT_CHECK_TIMEOUT_S));
    let Some(_permit) = scripts
        .limiter
        .acquire(tenant.slug.as_str(), Instant::now() + limit)
        .await
    else {
        return Checked::Busy;
    };
    let mut child = match ScriptChild::spawn(scripts.sandbox.muspell(), Mode::Check) {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!(
                tenant = tenant.slug.as_str(),
                "script: muspell check non avviato: {error}"
            );
            return Checked::Broken;
        }
    };
    let outcome = tokio::time::timeout(limit, check_dialogue(&mut child, language, code)).await;
    let checked = match outcome {
        Ok(checked) => checked,
        Err(_) => {
            child.kill_group();
            Checked::Broken
        }
    };
    let exit = child.wait_exit(EXIT_GRACE).await;
    if exit.signal == Some(libc::SIGSYS) {
        tracing::warn!(
            tenant = tenant.slug.as_str(),
            "script: muspell check ucciso da seccomp (SIGSYS), violazione dell'isolamento"
        );
        return Checked::Broken;
    }
    if matches!(checked, Checked::Broken)
        && let Ok(stderr) =
            tokio::time::timeout(EXIT_GRACE, child.read_stderr_capped(STDERR_CAP)).await
        && !stderr.is_empty()
    {
        // Solo la misura, come per le corse: mai il testo.
        tracing::debug!(
            tenant = tenant.slug.as_str(),
            stderr_bytes = stderr.len(),
            "script: stderr di muspell check non registrato"
        );
    }
    checked
}

async fn check_dialogue(child: &mut ScriptChild, language: Language, code: &str) -> Checked {
    let init = proto::ServerMsg::Init(Init {
        v: PROTOCOL_VERSION,
        mode: Mode::Check,
        language: child_language(language),
        code: code.to_string(),
        vars: BTreeMap::new(),
        deadline_ms: u64::from(SCRIPT_CHECK_TIMEOUT_S) * 1000,
        limits: child_limits(),
        outputs: Vec::new(),
        destinations: Vec::new(),
        http_grants: Vec::new(),
        exec_grants: Vec::new(),
        db_grants: Vec::new(),
        exec: None,
    });
    if child.send(&init).await.is_err() {
        return Checked::Broken;
    }
    // Nient'altro finché `ready` non conferma l'isolamento.
    match child.recv().await {
        Ok(ChildMsg::Ready {
            landlock_abi,
            seccomp,
            no_new_privs,
            probe: None,
        }) if landlock_abi >= 1 && seccomp && no_new_privs => {}
        // `error` di tipo `sandbox`, `ready` incompleto, flusso chiuso.
        _ => return Checked::Broken,
    }
    match child.recv().await {
        Ok(ChildMsg::Checked(_)) => Checked::Ok,
        Ok(ChildMsg::Error {
            kind: ErrorKind::Syntax,
            message,
            line,
            column,
        }) => {
            // Il testo dell'interprete resta nel log: la risposta dice dove.
            tracing::debug!("script: errore di sintassi: {message}");
            Checked::Syntax(match (line, column) {
                (Some(line), Some(column)) => {
                    format!("riga {line}, colonna {column}: errore di sintassi.")
                }
                (Some(line), None) => format!("riga {line}: errore di sintassi."),
                _ => "Errore di sintassi nel codice.".to_string(),
            })
        }
        Ok(ChildMsg::Error {
            kind: ErrorKind::Memory,
            ..
        }) => Checked::Syntax(
            "Il codice non si compila entro la memoria concessa agli script.".to_string(),
        ),
        _ => Checked::Broken,
    }
}

/// Verifica del codice di un salvataggio: `Ok(unchecked)`; un errore di
/// sintassi è il 422 su `code`.
async fn check_for_save(
    state: &AppState,
    tenant: &TenantContext,
    language: Language,
    code: &str,
) -> Result<bool, ServiceError> {
    match run_check(state, tenant, language, code).await {
        Checked::Ok => Ok(false),
        Checked::Syntax(message) => Err(ServiceError::invalid("code", message)),
        Checked::Unavailable | Checked::Busy | Checked::Broken => Ok(true),
    }
}

/// Verifica la sintassi di un codice non salvato (`POST
/// /api/v1/scripts/check`): compila senza eseguire. 422 su `code` per un
/// errore; 503 `sandbox_unavailable` senza isolamento; 503 `unavailable`
/// con il limitatore pieno per 2 secondi.
pub async fn check(
    state: &AppState,
    tenant: &TenantContext,
    language: Language,
    code: &str,
) -> Result<(), ServiceError> {
    validate_code(code)?;
    match run_check(state, tenant, language, code).await {
        Checked::Ok => Ok(()),
        Checked::Syntax(message) => Err(ServiceError::invalid("code", message)),
        Checked::Unavailable => Err(sandbox_unavailable(state)),
        Checked::Busy => Err(ServiceError::Unavailable {
            message: CHECK_BUSY.to_string(),
        }),
        Checked::Broken => Err(ServiceError::SandboxUnavailable {
            message: SANDBOX_BROKEN.to_string(),
        }),
    }
}

fn sandbox_unavailable(state: &AppState) -> ServiceError {
    let reason = state.scripts.sandbox.status().reason.unwrap_or_default();
    ServiceError::SandboxUnavailable {
        message: format!("Gli script non possono girare su questo server: {reason}."),
    }
}

// ---------------------------------------------------------------------------
// Viste
// ---------------------------------------------------------------------------

fn limits_view() -> ScriptLimitsView {
    let n = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    ScriptLimitsView {
        max_scripts: n(MAX_SCRIPTS_PER_TENANT),
        max_code_bytes: n(MAX_SCRIPT_CODE_BYTES),
        max_network_grants: n(MAX_SCRIPT_NETWORK_GRANTS),
        max_credential_grants: n(MAX_SCRIPT_CREDENTIAL_GRANTS),
        max_exec_grants: n(MAX_SCRIPT_EXEC_GRANTS),
        max_credential_hosts: n(MAX_CREDENTIAL_HOSTS),
        timeout_s_min: *SCRIPT_TIMEOUT_S.start(),
        timeout_s_max: *SCRIPT_TIMEOUT_S.end(),
        timeout_s_default: DEFAULT_SCRIPT_TIMEOUT_S,
        check_timeout_s: SCRIPT_CHECK_TIMEOUT_S,
        heap_mb: SCRIPT_HEAP_MB,
        stack_kb: SCRIPT_STACK_KB,
        max_http_requests: n(MAX_SCRIPT_HTTP_REQUESTS),
        max_request_body_bytes: n(MAX_SCRIPT_REQUEST_BODY),
        max_response_body_bytes: n(MAX_SCRIPT_RESPONSE_BODY),
        max_log_lines: n(MAX_SCRIPT_LOG_LINES),
        max_log_chars: n(MAX_SCRIPT_LOG_CHARS),
        max_outputs: n(MAX_SCRIPT_OUTPUTS),
        max_destinations: n(MAX_SCRIPT_DESTINATIONS),
        max_result_bytes: n(MAX_SCRIPT_RESULT_BYTES),
        max_processes_platform: n(MAX_SCRIPT_PROCESSES_PLATFORM),
        max_processes_per_tenant: n(MAX_SCRIPT_PROCESSES_PER_TENANT),
        python_modules: PYTHON_MODULES.iter().map(|m| (*m).to_owned()).collect(),
        python_version: PYTHON_VERSION.to_owned(),
        db: db_limits_view(),
    }
}

/// Limiti, motori e regole di TLS dei database degli script (§19, §11.2,
/// §12.3 della spec dei database).
fn db_limits_view() -> ScriptDbLimitsView {
    let n = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    let n64 = |value: u64| u32::try_from(value).unwrap_or(u32::MAX);
    ScriptDbLimitsView {
        max_grants: n(MAX_SCRIPT_DB_GRANTS),
        max_grant_hosts: n(MAX_DB_GRANT_HOSTS),
        max_ops: n(MAX_SCRIPT_DB_OPS),
        max_connects: n(MAX_SCRIPT_DB_CONNECTS),
        default_rows: n(DEFAULT_DB_ROWS),
        max_rows: n(MAX_DB_ROWS),
        max_response_bytes: n(MAX_DB_RESPONSE_BYTES),
        max_run_bytes: n(MAX_DB_RUN_BYTES),
        max_wire_bytes: n(MAX_DB_WIRE_BYTES),
        max_sql_bytes: n(MAX_DB_SQL_BYTES),
        max_params: n(MAX_DB_PARAMS),
        max_params_bytes: n(MAX_DB_PARAMS_BYTES),
        max_batch: n(MAX_DB_BATCH),
        max_insert_docs: n(MAX_DB_INSERT_DOCS),
        max_doc_bytes: n(MAX_DB_DOC_BYTES),
        default_timeout_ms: n64(DEFAULT_DB_TIMEOUT_MS),
        connect_timeout_s: n64(DB_CONNECT_TIMEOUT_S),
        engines: DbEngine::ALL.to_vec(),
        tls_rules: DB_TLS_RULES.iter().map(|rule| (*rule).to_owned()).collect(),
    }
}

/// Regole di rete e di TLS dei database degli script, come le mostra
/// `GET /api/v1/scripts/sandbox` (§11.2, §11.5, §12.3 della spec dei
/// database).
const DB_TLS_RULES: &[&str] = &[
    "Verso un indirizzo pubblico: TLS con verifica di certificato e nome, sempre; \
     una stringa che chiede meno riceve «insecure» prima di mandare un byte.",
    "Verso un indirizzo interno o locale ammesso: vale la stringa di connessione \
     (anche senza TLS o con certificato autofirmato).",
    "Indirizzi interni: solo nelle reti aperte al tenant per i webhook o nella lista \
     dei database della piattaforma, con la porta.",
    "Loopback e link-local: solo nella lista dei database della piattaforma, con la porta.",
    "Il MongoDB del centralino non è mai raggiungibile dagli script.",
];

/// Stato dell'isolamento (esito dell'ultima sonda) e limiti (§22).
pub fn sandbox(state: &AppState) -> SandboxView {
    let status = state.scripts.sandbox.status();
    SandboxView {
        available: status.available,
        landlock_abi: status.abi,
        reason: status.reason,
        checked_at: status
            .checked_at
            .map(|at| yggdrasil_wire::Timestamp(at.as_millisecond())),
        limits: limits_view(),
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn summary_of(
    script: &ScriptHead,
    used_by_count: u32,
    exec_status: Option<GrantStatus>,
) -> ScriptSummary {
    ScriptSummary {
        id: script.id.to_hex(),
        name: script.name.clone(),
        description: script.description.clone(),
        language: script.language,
        revision: script.revision,
        network_count: count(script.network.len()),
        credential_count: count(script.credentials.len()),
        exec_count: count(script.exec.len()),
        database_count: count(script.databases.len()),
        exec_status,
        used_by_count,
        updated_at: timestamp(script.updated_at),
    }
}

/// Le segnalazioni del dettaglio, senza valori: isolamento, verifica
/// mancata, segreti spariti (o non più decifrabili) e host di una
/// credenziale fuori dai permessi di rete.
async fn problems_of(
    state: &AppState,
    tenant: &TenantContext,
    script: &Script,
) -> Result<Vec<String>, ServiceError> {
    let mut problems = Vec::new();
    let available = state.scripts.sandbox.status().available;
    if !available {
        problems.push(PROBLEM_SANDBOX_UNAVAILABLE.to_string());
    } else if script.unchecked {
        problems.push(PROBLEM_NOT_CHECKED.to_string());
    }
    for grant in &script.credentials {
        let usable = match vault::decryptable(state, tenant, &grant.secret_id).await {
            Ok(usable) => usable,
            Err(ServiceError::NotFound) => false,
            Err(error) => return Err(error),
        };
        if !usable {
            problems.push(format!("{PROBLEM_SECRET_MISSING}:{}", grant.name));
        }
    }
    let hosts: HashSet<&str> = script
        .network
        .iter()
        .map(|grant| grant.host.as_str())
        .collect();
    for grant in &script.credentials {
        if grant
            .hosts
            .iter()
            .any(|host| !hosts.contains(host.as_str()))
        {
            problems.push(format!("{PROBLEM_HOST_WITHOUT_NETWORK}:{}", grant.name));
        }
    }
    // Permessi di database (§13.5): la stringa si rilegge a ogni dettaglio,
    // così una sostituzione del valore dopo il salvataggio si vede qui. Senza
    // chiave maestra il segreto non si legge: «missing», come le credenziali.
    for grant in &script.databases {
        let problem = match read_db_secret(state, tenant, &grant.secret_id).await {
            Ok(DbSecret::Missing) | Err(ServiceError::VaultUnavailable) => {
                Some(PROBLEM_DB_SECRET_MISSING)
            }
            Ok(DbSecret::WrongKind | DbSecret::Invalid(_)) => Some(PROBLEM_DB_SECRET_INVALID),
            Ok(DbSecret::Valid(parsed)) => (!db_hosts_covered(grant, &parsed, &script.network))
                .then_some(PROBLEM_DB_HOST_NOT_GRANTED),
            Err(error) => return Err(error),
        };
        if let Some(problem) = problem {
            problems.push(format!("{problem}:{}", grant.name));
        }
    }
    Ok(problems)
}

/// Lo stato di una richiesta visto dal tenant (P19): `superseded` e
/// `withdrawn` non sono suoi, la coppia corrente senza un record vivo vale
/// `pending`.
fn grant_status(status: Option<ApprovalStatus>) -> GrantStatus {
    match status {
        Some(ApprovalStatus::Approved) => GrantStatus::Approved,
        Some(ApprovalStatus::Refused) => GrantStatus::Refused,
        Some(ApprovalStatus::Revoked) => GrantStatus::Revoked,
        Some(ApprovalStatus::Pending | ApprovalStatus::Superseded | ApprovalStatus::Withdrawn)
        | None => GrantStatus::Pending,
    }
}

/// Peso di uno stato per «lo stato peggiore» (P19): `revoked` > `refused` >
/// `pending` > `approved`.
fn grant_weight(status: GrantStatus) -> u8 {
    match status {
        GrantStatus::Approved => 0,
        GrantStatus::Pending => 1,
        GrantStatus::Refused => 2,
        GrantStatus::Revoked => 3,
    }
}

/// Le richieste di uno script con stato e nota dal record della coppia
/// corrente (codice e richiesta di adesso), nello stesso ordine di `exec`.
/// Insieme a ogni vista, lo stato.
async fn exec_views(
    state: &AppState,
    tenant: &TenantContext,
    script_id: &ObjectId,
    code_sha256: &str,
    exec: &[ExecGrant],
) -> Result<Vec<(ExecGrantView, GrantStatus)>, ServiceError> {
    let mut views = Vec::with_capacity(exec.len());
    if exec.is_empty() {
        return Ok(views);
    }
    let control = state.mongo.control();
    for grant in exec {
        let record = approvals_store::status_for(
            &control,
            tenant.slug.as_str(),
            script_id,
            &grant.name,
            code_sha256,
            &request_sha256(grant),
        )
        .await
        .map_err(|error| {
            tracing::error!("stato delle richieste exec non letto: {error}");
            ServiceError::Unavailable {
                message: EXEC_STATE_UNAVAILABLE.to_string(),
            }
        })?;
        let status = grant_status(record.as_ref().map(|record| record.status));
        // La nota è della decisione: solo per gli stati che il tenant vede.
        let note = record
            .filter(|record| {
                matches!(
                    record.status,
                    ApprovalStatus::Approved | ApprovalStatus::Refused | ApprovalStatus::Revoked
                )
            })
            .and_then(|record| record.note);
        views.push((
            ExecGrantView {
                request: grant.clone(),
                status,
                note,
            },
            status,
        ));
    }
    Ok(views)
}

/// Dopo il salvataggio (P9, P20): crea o riporta a `pending` i record delle
/// richieste di adesso e scrive `script.exec_request` per ognuno. Se il
/// database di controllo non risponde lo script resta salvato e la risposta
/// è 503: lo stesso salvataggio ripetuto rifà la sincronizzazione.
async fn sync_exec(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    script: &Script,
) -> Result<(), ServiceError> {
    let outcome = approvals_store::sync_requests(
        &state.mongo.control(),
        tenant.slug.as_str(),
        script,
        &actor.audit_name(),
    )
    .await
    .map_err(|error| {
        tracing::error!(
            "richieste exec non registrate: tenant {}, script {}: {error}",
            tenant.slug.as_str(),
            script.id.to_hex()
        );
        ServiceError::Unavailable {
            message: EXEC_REQUESTS_UNAVAILABLE.to_string(),
        }
    })?;
    for name in &outcome.requested {
        record_audit(
            state,
            tenant,
            actor,
            audit::SCRIPT_EXEC_REQUEST,
            &format!("{} {name}", script.name),
        )
        .await;
        tracing::info!(
            "richiesta exec in attesa: tenant {}, script {}, nome {name}",
            tenant.slug.as_str(),
            script.id.to_hex()
        );
    }
    Ok(())
}

async fn users_of(tenant: &TenantContext, id: &ObjectId) -> Result<Vec<String>, ServiceError> {
    script_users(&tenant.db, id)
        .await
        .map_err(ServiceError::internal)
}

async fn detail_of(
    state: &AppState,
    tenant: &TenantContext,
    script: Script,
) -> Result<ScriptDetail, ServiceError> {
    let used_by = users_of(tenant, &script.id).await?;
    let problems = problems_of(state, tenant, &script).await?;
    let exec = exec_views(state, tenant, &script.id, &script.code_sha256, &script.exec)
        .await?
        .into_iter()
        .map(|(view, _)| view)
        .collect();
    Ok(ScriptDetail {
        id: script.id.to_hex(),
        name: script.name,
        description: script.description,
        language: script.language,
        code: script.code,
        code_sha256: script.code_sha256,
        revision: script.revision,
        network: script.network,
        credentials: script.credentials,
        exec,
        databases: script.databases,
        used_by,
        problems,
        created_at: timestamp(script.created_at),
        updated_at: timestamp(script.updated_at),
        updated_by: Some(script.updated_by),
    })
}

/// Errore del CRUD come esito del servizio: il testo di MongoDB solo a
/// `debug`.
fn store_error(error: ScriptsError) -> ServiceError {
    match error {
        ScriptsError::NameTaken => ServiceError::Conflict {
            field: "name",
            message: DUPLICATE_NAME.to_string(),
        },
        ScriptsError::Limit => ServiceError::LimitReached {
            message: format!("Al massimo {MAX_SCRIPTS_PER_TENANT} script per tenant."),
        },
        ScriptsError::Modified => ServiceError::Modified,
        ScriptsError::Db(error) => {
            tracing::debug!("script: errore del database: {error}");
            tracing::error!("script: errore del database degli script");
            ServiceError::Internal
        }
    }
}

fn db_error(error: yggdrasil_db::DbError) -> ServiceError {
    store_error(ScriptsError::Db(error))
}

/// Il nome non è di un altro script del tenant (oltre all'indice unico
/// della migrazione 2, che resta l'ultima difesa).
async fn ensure_name_free(
    tenant: &TenantContext,
    name: &str,
    except: Option<&ObjectId>,
) -> Result<(), ServiceError> {
    let taken = store::find_script_by_name(&tenant.db, name)
        .await
        .map_err(db_error)?
        .is_some_and(|other| Some(&other.id) != except);
    if taken {
        return Err(store_error(ScriptsError::NameTaken));
    }
    Ok(())
}

async fn find(tenant: &TenantContext, id: &ObjectId) -> Result<Script, ServiceError> {
    store::find_script(&tenant.db, id)
        .await
        .map_err(db_error)?
        .ok_or(ServiceError::NotFound)
}

// ---------------------------------------------------------------------------
// Operazioni
// ---------------------------------------------------------------------------

/// Quanti passi `script` di attuatori e instradamenti citano ogni script.
async fn usage_counts(tenant: &TenantContext) -> Result<HashMap<ObjectId, u32>, ServiceError> {
    let (actuators, routes) = futures::try_join!(
        yggdrasil_telephony::actuator::list_actuators(&tenant.db),
        yggdrasil_telephony::dynamic_route::list_dynamic_routes(&tenant.db)
    )
    .map_err(ServiceError::internal)?;
    let mut counts: HashMap<ObjectId, u32> = HashMap::new();
    let references = actuators
        .iter()
        .map(|actuator| actuator.references())
        .chain(routes.iter().map(|route| route.references()));
    for refs in references {
        let mut seen = HashSet::new();
        for reference in refs {
            if let Ref::Script(id) = reference
                && seen.insert(id)
            {
                *counts.entry(id).or_default() += 1;
            }
        }
    }
    Ok(counts)
}

/// Elenco per nome, a cursore (il nome dell'ultima voce), con filtro per
/// testo (nome o descrizione, maiuscole ignorate). Senza codice.
pub async fn list(
    state: &AppState,
    tenant: &TenantContext,
    page: PageRequest,
    q: Option<String>,
) -> Result<Page<ScriptSummary>, ServiceError> {
    let limit = page.limit.clamp(1, MAX_PAGE);
    let needle = q
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_lowercase);
    let mut found: Vec<ScriptHead> = store::list_script_heads(&tenant.db, doc! {})
        .await
        .map_err(db_error)?
        .into_iter()
        .filter(|script| {
            needle.as_deref().is_none_or(|needle| {
                script.name.to_lowercase().contains(needle)
                    || script.description.to_lowercase().contains(needle)
            })
        })
        .filter(|script| {
            page.after
                .as_deref()
                .is_none_or(|after| script.name.as_str() > after)
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.truncate(usize::try_from(limit).unwrap_or(usize::MAX) + 1);
    let page = Page::from_overfetch(found, limit, |script: &ScriptHead| script.name.clone());
    let counts = usage_counts(tenant).await?;
    let mut items = Vec::with_capacity(page.items.len());
    for script in &page.items {
        let worst = exec_views(state, tenant, &script.id, &script.code_sha256, &script.exec)
            .await?
            .into_iter()
            .map(|(_, status)| status)
            .max_by_key(|status| grant_weight(*status));
        items.push(summary_of(
            script,
            counts.get(&script.id).copied().unwrap_or(0),
            worst,
        ));
    }
    Ok(Page {
        items,
        next_after: page.next_after,
    })
}

/// Dettaglio con codice, permessi, `used_by` e `problems`.
pub async fn get(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<ScriptDetail, ServiceError> {
    let script = find(tenant, &parse_id(id)?).await?;
    detail_of(state, tenant, script).await
}

/// Crea uno script (revisione 1). `may_use_secrets`: l'attore ha `Vault:
/// Scrittura` (403 con `credentials` e senza). Il codice si verifica prima
/// di salvarlo (vedi il commento del modulo).
pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    input: ScriptInput,
    may_use_secrets: bool,
) -> Result<ScriptDetail, ServiceError> {
    if (!input.credentials.is_empty() || !input.databases.is_empty()) && !may_use_secrets {
        return Err(ServiceError::Forbidden);
    }
    let mut draft = ScriptDraft {
        name: input.name,
        description: input.description,
        language: input.language,
        code: input.code,
        network: input.network,
        credentials: input.credentials,
        exec: input.exec,
        databases: input.databases,
        unchecked: false,
    };
    let networks = db_networks(state);
    let admissions = DbAdmissions {
        networks: &networks,
        tenant: tenant.slug.as_str(),
        saved: &[],
    };
    validate_draft(&draft, &admissions)?;
    draft.unchecked = check_for_save(state, tenant, draft.language, &draft.code).await?;
    let by = actor.audit_name();
    // La sincronizzazione delle richieste sta nello stesso lock del
    // salvataggio: due salvataggi insieme non lasciano il codice corrente
    // senza il suo record. Il suo errore si rende dopo l'audit.
    let (created, synced) = with_admin_lock(&tenant.db, async {
        ensure_name_free(tenant, &draft.name, None).await?;
        credentials_invalid(secret_rows(tenant, &draft.credentials).await?)?;
        validate_databases(state, tenant, &draft.databases, &draft.network).await?;
        let created = store::create_script(&tenant.db, &draft, &by)
            .await
            .map_err(store_error)?;
        let synced = sync_exec(state, tenant, actor, &created).await;
        Ok((created, synced))
    })
    .await?;
    let subject = format!("{} ({})", created.name, language_code(created.language));
    record_audit(state, tenant, actor, audit::SCRIPT_CREATE, &subject).await;
    tracing::info!(
        "script creato: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        created.id.to_hex(),
        created.name
    );
    synced?;
    detail_of(state, tenant, created).await
}

/// I campi cambiati, per l'audit: `code` come «codice, revisione N», mai
/// il contenuto.
fn changed_fields(before: &Script, after: &Script) -> Vec<String> {
    let mut changed = Vec::new();
    if before.name != after.name {
        changed.push("name".to_string());
    }
    if before.description != after.description {
        changed.push("description".to_string());
    }
    if before.code != after.code {
        changed.push(format!("codice, revisione {}", after.revision));
    }
    if before.network != after.network {
        changed.push("network".to_string());
    }
    if before.credentials != after.credentials {
        changed.push("credentials".to_string());
    }
    if before.exec != after.exec {
        changed.push("exec".to_string());
    }
    if before.databases != after.databases {
        changed.push("databases".to_string());
    }
    changed
}

/// La modifica chiede `Vault: Scrittura` (Ruling P8): `credentials` o
/// `databases` diverse (confronto per valore della lista intera), oppure un
/// permesso di `network` cambiato, aggiunto o tolto su un host che una
/// credenziale o un permesso di database cita (§13.3 della spec dei
/// database).
fn needs_vault_write(before: &Script, after: &ScriptDraft) -> bool {
    // Permessi di database come le credenziali (§13.3 della spec dei
    // database).
    if after.credentials != before.credentials || after.databases != before.databases {
        return true;
    }
    // Sugli host citati da una credenziale conta la terna (schema, host,
    // porta effettiva): un cambio, un'aggiunta o una rimozione sposterebbe
    // la credenziale altrove o in chiaro (https→http).
    let cited: HashSet<&str> = before
        .credentials
        .iter()
        .flat_map(|grant| grant.hosts.iter().map(String::as_str))
        .chain(
            before
                .databases
                .iter()
                .flat_map(|grant| grant.hosts.iter().map(String::as_str)),
        )
        .collect();
    let rules = |network: &'_ [NetworkGrant]| -> HashSet<(Scheme, String, u16)> {
        network
            .iter()
            .filter(|grant| cited.contains(grant.host.as_str()))
            .map(|grant| (grant.scheme, grant.host.clone(), effective_port(grant)))
            .collect()
    };
    rules(&before.network) != rules(&after.network)
}

/// Modifica parziale: un campo assente resta com'è, le liste si
/// sostituiscono per intero. Il codice nuovo si verifica; `credentials` e
/// gli host citati chiedono `may_use_secrets`.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    patch: ScriptPatchInput,
    may_use_secrets: bool,
) -> Result<ScriptDetail, ServiceError> {
    let oid = parse_id(id)?;
    let before = find(tenant, &oid).await?;
    let mut draft = ScriptDraft {
        name: patch.name.unwrap_or_else(|| before.name.clone()),
        description: patch
            .description
            .unwrap_or_else(|| before.description.clone()),
        language: before.language,
        code: patch.code.unwrap_or_else(|| before.code.clone()),
        network: patch.network.unwrap_or_else(|| before.network.clone()),
        credentials: patch
            .credentials
            .unwrap_or_else(|| before.credentials.clone()),
        exec: patch.exec.unwrap_or_else(|| before.exec.clone()),
        databases: patch.databases.unwrap_or_else(|| before.databases.clone()),
        unchecked: before.unchecked,
    };
    if !may_use_secrets && needs_vault_write(&before, &draft) {
        return Err(ServiceError::Forbidden);
    }
    let networks = db_networks(state);
    // La lista della piattaforma si rilegge solo se cambiano `network` o
    // `databases`.
    let untouched = draft.network == before.network && draft.databases == before.databases;
    let admissions = DbAdmissions {
        networks: &networks,
        tenant: tenant.slug.as_str(),
        saved: if untouched { &before.network } else { &[] },
    };
    validate_draft(&draft, &admissions)?;
    if draft.code != before.code {
        draft.unchecked = check_for_save(state, tenant, draft.language, &draft.code).await?;
    }
    let by = actor.audit_name();
    let credentials_changed = draft.credentials != before.credentials;
    // La stringa si rilegge se cambiano i permessi di database o la rete:
    // il solo codice (o il nome, la descrizione) non la tocca, anche se il
    // valore del segreto nel frattempo non è più coperto (lo dice
    // `problems`).
    let databases_touched = draft.databases != before.databases || draft.network != before.network;
    let (after, synced) = with_admin_lock(&tenant.db, async {
        if draft.name != before.name {
            ensure_name_free(tenant, &draft.name, Some(&before.id)).await?;
        }
        if credentials_changed {
            credentials_invalid(secret_rows(tenant, &draft.credentials).await?)?;
        }
        if databases_touched {
            validate_databases(state, tenant, &draft.databases, &draft.network).await?;
        }
        let after = update_script_from(&tenant.db, &before, &draft, &by)
            .await
            .map_err(store_error)?
            .ok_or(ServiceError::NotFound)?;
        let synced = sync_exec(state, tenant, actor, &after).await;
        Ok((after, synced))
    })
    .await?;
    let changed = changed_fields(&before, &after);
    if !changed.is_empty() {
        let subject = format!("{}: {}", after.name, changed.join(", "));
        record_audit(state, tenant, actor, audit::SCRIPT_UPDATE, &subject).await;
        tracing::info!(
            "script modificato: tenant {}, id {}, revisione {}",
            tenant.slug.as_str(),
            after.id.to_hex(),
            after.revision
        );
    }
    synced?;
    detail_of(state, tenant, after).await
}

/// Cancella lo script, salvo che un passo lo usi (409 `in_use` con
/// `actuator <numero> <nome>` e `dynamic_route <nome>`).
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
) -> Result<(), ServiceError> {
    let oid = parse_id(id)?;
    let current = with_admin_lock(&tenant.db, async {
        let current = find(tenant, &oid).await?;
        let users = users_of(tenant, &oid).await?;
        if !users.is_empty() {
            return Err(ServiceError::InUse { by: users });
        }
        if !store::delete_script(&tenant.db, &oid)
            .await
            .map_err(db_error)?
        {
            return Err(ServiceError::NotFound);
        }
        Ok(current)
    })
    .await?;
    record_audit(state, tenant, actor, audit::SCRIPT_DELETE, &current.name).await;
    // Le richieste `pending` e `approved` passano a `withdrawn`. Lo script è
    // già cancellato, quindi nessun record può più servire a una corsa: se il
    // database di controllo non risponde resta un `warn` e la cancellazione
    // vale.
    if let Err(error) =
        approvals_store::withdraw_script(&state.mongo.control(), tenant.slug.as_str(), &oid).await
    {
        tracing::warn!(
            "richieste exec non ritirate: tenant {}, script {}: {error}",
            tenant.slug.as_str(),
            oid.to_hex()
        );
    }
    tracing::info!(
        "script cancellato: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        oid.to_hex(),
        current.name
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hosts() {
        for ok in [
            "crm.example.com",
            "192.168.10.5",
            "intranet",
            "a-b.c1",
            "2001:db8::1",
        ] {
            assert_eq!(host_issue(ok), None, "{ok}");
        }
        for bad in [
            "*.example.com",
            "CRM.example.com",
            "crm.example.com.",
            "127.0.0.1",
            "169.254.169.254",
            "::1",
            "0.0.0.0",
            "",
            "-a.com",
            "a..b",
            "[::1]",
            "crm.example.com:443",
            // Forme numeriche che `inet_aton` leggerebbe come IPv4.
            "127.1",
            "2130706433",
            "0x7f.0.0.1",
            "0177.0.0.1",
        ] {
            assert!(host_issue(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn dedicated_before_serde() {
        assert!(matches!(
            parse_input(json!({"name": "a", "code": "x", "pbx_api": []})),
            Err(ServiceError::Invalid {
                field: "pbx_api",
                ..
            })
        ));
        assert!(matches!(
            parse_patch(json!({"fs": []})),
            Err(ServiceError::Invalid { field: "fs", .. })
        ));
        assert!(matches!(
            parse_patch(json!({"name": 3})),
            Err(ServiceError::Invalid { .. })
        ));
        assert!(matches!(
            parse_patch(json!({"nome": "x"})),
            Err(ServiceError::Invalid { .. })
        ));
    }

    #[test]
    fn vault_write_needed() {
        let grant = |host: &str| NetworkGrant {
            host: host.to_string(),
            scheme: Scheme::Https,
            port: None,
        };
        let credential = CredentialGrant {
            name: "crm".into(),
            secret_id: "s".into(),
            mode: CredentialMode::Bearer,
            hosts: vec!["a.example".into()],
        };
        let before = Script {
            id: ObjectId::new(),
            name: "x".into(),
            description: String::new(),
            language: Language::Javascript,
            code: "c".into(),
            code_sha256: String::new(),
            revision: 1,
            network: vec![grant("a.example"), grant("b.example")],
            credentials: vec![credential.clone()],
            exec: vec![],
            databases: vec![],
            unchecked: false,
            created_at: mongodb::bson::DateTime::now(),
            updated_at: mongodb::bson::DateTime::now(),
            updated_by: String::new(),
        };
        let draft = |network: Vec<NetworkGrant>, credentials: Vec<CredentialGrant>| ScriptDraft {
            name: "x".into(),
            description: String::new(),
            language: Language::Javascript,
            code: "d".into(),
            network,
            credentials,
            exec: vec![],
            databases: vec![],
            unchecked: false,
        };
        let same = draft(before.network.clone(), vec![credential.clone()]);
        assert!(!needs_vault_write(&before, &same));
        assert!(!needs_vault_write(
            &before,
            &draft(vec![grant("a.example")], vec![credential.clone()])
        ));
        assert!(needs_vault_write(
            &before,
            &draft(vec![grant("b.example")], vec![credential.clone()])
        ));
        assert!(needs_vault_write(
            &before,
            &draft(before.network.clone(), vec![])
        ));
        // Un permesso di database cambiato chiede `Vault: Scrittura` come le
        // credenziali (§13.3 della spec dei database).
        let mut with_db = same.clone();
        with_db.databases = vec![DatabaseGrant {
            name: "anagrafe".into(),
            secret_id: "s".into(),
            hosts: vec!["a.example".into()],
        }];
        assert!(needs_vault_write(&before, &with_db));
    }
}
