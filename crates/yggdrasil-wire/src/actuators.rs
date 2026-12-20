//! Attuatori e registro delle esecuzioni come li vedono pannello e TUI
//! (Ruling P10 del piano `2026-12-17-phase5-engine-actuators.md`): solo
//! forme, nessuna logica. Le forme sono quelle della spec (§13.1 la
//! risorsa, §14 il registro). Gli identificatori sono testo esadecimale.

use crate::Timestamp;
use crate::destination::Destination;
use crate::flow::Step;
use serde::{Deserialize, Serialize};

/// Tempo complessivo di un attuatore, in secondi (`limits.total_s`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ActuatorLimits {
    pub total_s: u32,
}

/// Limiti di un flusso, attuatore o instradamento dinamico: la stessa forma
/// (spec dell'instradamento dinamico, §6).
pub type FlowLimits = ActuatorLimits;

/// Una riga dell'elenco degli attuatori: senza passi né segnalazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActuatorSummary {
    pub id: String,
    pub number: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Passi di primo livello, per l'elenco.
    pub steps_count: u32,
    /// Esito dell'ultima esecuzione registrata (`completed`, `failed`, …).
    pub last_outcome: Option<String>,
}

/// Un attuatore per intero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActuatorDetail {
    pub id: String,
    pub number: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub allowed_extensions: Vec<String>,
    pub external_class: Option<String>,
    pub error_sound: Option<String>,
    pub limits: ActuatorLimits,
    pub steps: Vec<Step>,
    /// Segreti mancanti o non decifrabili citati dai passi: testo senza
    /// valori.
    pub problems: Vec<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

/// Creazione di un attuatore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActuatorInput {
    pub number: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub allowed_extensions: Vec<String>,
    #[serde(default)]
    pub external_class: Option<String>,
    #[serde(default)]
    pub error_sound: Option<String>,
    #[serde(default)]
    pub limits: Option<ActuatorLimits>,
    pub steps: Vec<Step>,
}

fn default_enabled() -> bool {
    true
}

/// Modifica parziale: un campo assente resta com'è; `external_class` ed
/// `error_sound` con `null` si svuotano. Il numero non si cambia.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActuatorPatchInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_extensions: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_class: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_sound: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<ActuatorLimits>,
    /// La lista intera dei passi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Step>>,
}

/// Distingue un campo assente (`None`) da uno `null` (`Some(None)`).
pub(crate) fn double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Una riga del registro delle esecuzioni, senza i passi. Numeri e valori
/// sono mascherati o `None` senza `PersonalData: Lettura`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRunSummary {
    pub id: String,
    pub started_at: Option<Timestamp>,
    pub duration_ms: Option<i64>,
    /// `running`, `completed`, `hangup`, `goto`, `caller_hangup`,
    /// `failed`, `timed_out`, `rejected`, `interrupted`.
    pub outcome: String,
    pub caller_number: Option<String>,
    pub dialed: Option<String>,
    /// Vero quando la chiamata è uscita verso il ripiego di un
    /// instradamento dinamico; sempre falso per gli attuatori. Assente nei
    /// documenti del pezzo 2.
    #[serde(default)]
    pub fallback: bool,
}

/// Errore che ha chiuso un'esecuzione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FlowRunError {
    pub code: String,
    /// Percorso del passo (`2.then.0`); vuoto se non c'è un passo.
    pub step: String,
}

/// Una variabile dopo un passo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct VarRow {
    pub name: String,
    pub value: Option<String>,
}

/// La richiesta HTTP di un passo, come si registra.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HttpRunRow {
    pub method: String,
    /// Origine e percorso, senza query né frammento; `null` senza
    /// `PersonalData: Lettura` (il percorso può portare valori di variabili).
    pub url: Option<String>,
    pub status: Option<u16>,
    pub bytes: Option<u64>,
    pub request_body: Option<String>,
    pub response_body: Option<String>,
}

/// Un passo eseguito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RunStepRow {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub started_ms: i64,
    pub duration_ms: i64,
    /// `ok`, `error`, `handled_error`, `cancelled`.
    pub result: String,
    pub error: Option<String>,
    pub http: Option<HttpRunRow>,
    /// `then` o `else`, solo per un `if`.
    pub branch: Option<String>,
    pub condition_results: Vec<bool>,
    pub vars: Vec<VarRow>,
    /// Solo per un passo `script` (spec degli script, §19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<ScriptRunRow>,
}

/// La voce `script` di un passo (spec degli script, §19): nome, revisione e
/// impronta corta al momento della corsa, richieste, righe di log ed
/// errore. URL, righe di log e messaggio d'errore sono `null` senza
/// `PersonalData: Lettura` (possono portare numeri e dati del CRM); ogni
/// testo è già mascherato dai segreti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScriptRunRow {
    pub id: String,
    pub name: String,
    pub revision: u32,
    /// `javascript` o `python`.
    #[serde(default = "default_script_language")]
    pub language: String,
    /// Primi 12 caratteri esadecimali dell'impronta del codice.
    pub sha: String,
    pub http: Vec<ScriptHttpRow>,
    pub logs: Option<Vec<ScriptLogRow>>,
    pub error: Option<ScriptErrorRow>,
    /// Operazioni sui database (pezzo 6, spec dei database §22).
    #[serde(default)]
    pub db: Vec<ScriptDbRow>,
}

fn default_script_language() -> String {
    "javascript".to_string()
}

/// Una richiesta HTTP di uno script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScriptHttpRow {
    pub method: String,
    /// Senza query né frammento; `null` senza `PersonalData: Lettura`.
    pub url: Option<String>,
    pub status: Option<u16>,
    /// Codice di `HttpError` se la richiesta è fallita.
    pub error: Option<String>,
    pub bytes: Option<u32>,
    pub duration_ms: i64,
    /// Nome del permesso di credenziale usato.
    pub credential: Option<String>,
}

/// Un'operazione sui database di uno script (pezzo 6, spec dei database
/// §22): mai i valori dei parametri, mai righe o documenti. `sql` (testo
/// mascherato, o il filtro di MongoDB) e `message` sono `null` senza
/// `PersonalData: Lettura`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScriptDbRow {
    /// Nome del permesso di database.
    pub grant: String,
    /// `postgres`, `mysql`, `mssql`, `mongodb`.
    pub engine: String,
    /// `query`, `execute`, `batch`, `find`, `count`, `insert`, `update`,
    /// `delete`.
    pub op: String,
    /// Prima parola dell'SQL in maiuscolo, o la collezione per MongoDB.
    pub verb: String,
    /// 12 caratteri esadecimali dell'impronta del testo.
    pub sha: String,
    pub sql: Option<String>,
    /// Numero dei parametri.
    pub params: u32,
    pub rows: Option<u32>,
    pub affected: Option<i64>,
    pub count: Option<i64>,
    pub truncated: bool,
    pub bytes: u32,
    pub duration_ms: i64,
    /// Codice di `DbError` se l'operazione è fallita.
    pub error: Option<String>,
    pub message: Option<String>,
}

/// Una riga di `log` dello script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScriptLogRow {
    /// `info` o `warn`.
    pub level: String,
    pub text: String,
}

/// L'errore dello script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScriptErrorRow {
    /// `exception`, `memory`, `interrupted`, `invalid_result`, `sandbox`, …
    pub kind: String,
    /// `null` senza `PersonalData: Lettura`.
    pub message: Option<String>,
    pub line: Option<u32>,
}

/// Un'esecuzione per intero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRunDetail {
    #[serde(flatten)]
    pub summary: FlowRunSummary,
    pub call_id: String,
    pub ended_at: Option<Timestamp>,
    /// La destinazione dell'esito `goto` o, con `fallback`, il ripiego
    /// letto all'ammissione.
    #[serde(default)]
    pub destination: Option<Destination>,
    /// Solo per l'esito `failed`.
    pub error: Option<FlowRunError>,
    pub steps: Vec<RunStepRow>,
}

/// Una riga del 422 dei passi: dove (`steps.2.then.0.url`) e perché.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepIssueRow {
    pub path: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patch_distinguishes_absent_from_null() {
        let patch: ActuatorPatchInput = serde_json::from_value(json!({"name": "x"})).unwrap();
        assert_eq!(patch.external_class, None);
        let patch: ActuatorPatchInput =
            serde_json::from_value(json!({"external_class": null})).unwrap();
        assert_eq!(patch.external_class, Some(None));
        let patch: ActuatorPatchInput =
            serde_json::from_value(json!({"error_sound": "ko"})).unwrap();
        assert_eq!(patch.error_sound, Some(Some("ko".into())));
        assert!(serde_json::from_value::<ActuatorPatchInput>(json!({"number": "1"})).is_err());
    }

    /// I documenti del registro scritti prima del pezzo 3 non hanno
    /// `fallback` né, fuori dall'esito `goto`, `destination`.
    #[test]
    fn flow_run_fallback_defaults_false() {
        let summary: FlowRunSummary = serde_json::from_value(json!({
            "id": "a", "started_at": null, "duration_ms": 12, "outcome": "completed",
            "caller_number": null, "dialed": null
        }))
        .unwrap();
        assert!(!summary.fallback);
        let detail: FlowRunDetail = serde_json::from_value(json!({
            "id": "a", "started_at": null, "duration_ms": 12, "outcome": "completed",
            "caller_number": null, "dialed": null, "call_id": "1.1", "ended_at": null,
            "error": null, "steps": []
        }))
        .unwrap();
        assert!(!detail.summary.fallback);
        assert_eq!(detail.destination, None);
        let back = serde_json::to_value(&detail).unwrap();
        assert_eq!(back["fallback"], json!(false));
    }

    #[test]
    fn input_defaults() {
        let input: ActuatorInput = serde_json::from_value(
            json!({"number": "600", "name": "Cancello", "steps": [{"type": "hangup"}]}),
        )
        .unwrap();
        assert!(input.enabled);
        assert_eq!(input.limits, None);
        assert!(input.allowed_extensions.is_empty());
    }
}
