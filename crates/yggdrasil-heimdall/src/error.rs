//! Codici d'errore dei passi (spec §8.4, più `invalid_flow` del Ruling P4 e
//! `script`, `memory`, `sandbox` della spec degli script, §14.4) e
//! riga di un errore di validazione dei passi.

use serde::{Deserialize, Serialize};

/// Codice con cui un passo fallisce: lo vede `error.code` nel ramo
/// `on_error` e il registro delle esecuzioni.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepErrorCode {
    /// La richiesta ha superato `timeout_s`.
    Timeout,
    /// Connessione, DNS o altro errore di rete.
    Network,
    /// Indirizzo non ammesso.
    Blocked,
    /// HTTP in chiaro fuori dalle reti interne aperte.
    Insecure,
    /// Errore TLS.
    Tls,
    /// Risposta non 2xx senza `any_status`.
    Status,
    /// Risposta oltre il limite.
    TooLarge,
    /// Risposta non JSON con `extract` presente.
    InvalidJson,
    /// Segreto cancellato, non decifrabile o chiave assente.
    SecretUnavailable,
    /// Audio sparito dalla libreria.
    SoundMissing,
    /// Errore ARI.
    Call,
    /// L'attuatore salvato non compila più (Ruling P4).
    InvalidFlow,
    /// Lo script è fallito: eccezione non catturata, risultato non valido,
    /// `main` mancante, script cancellato, protocollo violato, uscita per un
    /// segnale diverso da SIGSYS (spec degli script, §14.4).
    Script,
    /// Limite di memoria dello script.
    Memory,
    /// Isolamento non disponibile o violato (SIGSYS), `ready` mancante,
    /// `muspell` mancante.
    Sandbox,
}

impl StepErrorCode {
    /// Il testo del codice: quello di serde, in snake_case.
    pub fn as_str(self) -> &'static str {
        match self {
            StepErrorCode::Timeout => "timeout",
            StepErrorCode::Network => "network",
            StepErrorCode::Blocked => "blocked",
            StepErrorCode::Insecure => "insecure",
            StepErrorCode::Tls => "tls",
            StepErrorCode::Status => "status",
            StepErrorCode::TooLarge => "too_large",
            StepErrorCode::InvalidJson => "invalid_json",
            StepErrorCode::SecretUnavailable => "secret_unavailable",
            StepErrorCode::SoundMissing => "sound_missing",
            StepErrorCode::Call => "call",
            StepErrorCode::InvalidFlow => "invalid_flow",
            StepErrorCode::Script => "script",
            StepErrorCode::Memory => "memory",
            StepErrorCode::Sandbox => "sandbox",
        }
    }
}

/// Un errore di validazione dei passi: dove (`steps.2.then.0.url`) e
/// perché, in italiano e senza valori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepIssue {
    pub path: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_have_stable_names() {
        let all = [
            (StepErrorCode::Timeout, "timeout"),
            (StepErrorCode::Network, "network"),
            (StepErrorCode::Blocked, "blocked"),
            (StepErrorCode::Insecure, "insecure"),
            (StepErrorCode::Tls, "tls"),
            (StepErrorCode::Status, "status"),
            (StepErrorCode::TooLarge, "too_large"),
            (StepErrorCode::InvalidJson, "invalid_json"),
            (StepErrorCode::SecretUnavailable, "secret_unavailable"),
            (StepErrorCode::SoundMissing, "sound_missing"),
            (StepErrorCode::Call, "call"),
            (StepErrorCode::InvalidFlow, "invalid_flow"),
            (StepErrorCode::Script, "script"),
            (StepErrorCode::Memory, "memory"),
            (StepErrorCode::Sandbox, "sandbox"),
        ];
        for (code, name) in all {
            assert_eq!(code.as_str(), name);
            assert_eq!(serde_json::to_string(&code).unwrap(), format!("\"{name}\""));
        }
    }
}
