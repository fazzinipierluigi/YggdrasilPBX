//! Porte del motore (spec §7, §12): chiamata, rete in uscita, portafoglio e
//! script (spec degli script, §14.3, Ruling P5 del piano).
//! Il motore non conosce ARI né `webhooks::net`: il server le implementa e i
//! test le sostituiscono con porte finte. I futuri sono `BoxFuture`, come
//! `SecretReferences`.

use crate::error::StepErrorCode;
use crate::http::{HttpReply, PreparedRequest};
use crate::runs::{FlowKind, FlowRef, ScriptRecord};
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;
use yggdrasil_vault::SecretValue;

/// Errore della porta della chiamata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallError {
    /// L'audio non c'è più nella libreria.
    SoundMissing,
    /// Qualunque altro errore ARI.
    Call,
}

impl CallError {
    /// Il codice con cui il passo fallisce.
    pub fn code(self) -> StepErrorCode {
        match self {
            CallError::SoundMissing => StepErrorCode::SoundMissing,
            CallError::Call => StepErrorCode::Call,
        }
    }
}

/// Il canale del chiamante. Un futuro lasciato cadere deve fermare
/// l'operazione in corso (audio fermato): il motore annulla così i passi al
/// riaggancio e allo scadere del tempo complessivo.
pub trait CallPort: Send + Sync {
    fn answer(&self) -> BoxFuture<'_, Result<(), CallError>>;
    /// Riproduce `sound`; con `stop_on_digit` si ferma alla prima cifra e la
    /// restituisce.
    fn play(
        &self,
        sound: &str,
        stop_on_digit: bool,
    ) -> BoxFuture<'_, Result<Option<char>, CallError>>;
    /// Prossima cifra, `None` allo scadere di `timeout`.
    fn next_digit(&self, timeout: Duration) -> BoxFuture<'_, Result<Option<char>, CallError>>;
    /// Si risolve quando il chiamante riaggancia.
    fn hung_up(&self) -> BoxFuture<'_, ()>;
}

/// La rete in uscita. Non segue i reindirizzamenti; risposta al più
/// [`crate::limits::MAX_RESPONSE_BYTES`], oltre `too_large`.
pub trait HttpPort: Send + Sync {
    fn send(
        &self,
        request: PreparedRequest,
        timeout: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, StepErrorCode>>;
}

/// Il portafoglio: il valore si ottiene al momento del passo.
pub trait SecretPort: Send + Sync {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>>;
}

/// Da dove parte una corsa di uno script (P8 del piano dei database, §21.2
/// della spec): entra nel soggetto dell'audit delle scritture. La Fase 6
/// aggiunge `agent_tool`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptOrigin {
    /// Un attuatore, con il suo nome e l'id dell'esecuzione.
    Actuator { name: String, run_id: String },
    /// Un instradamento dinamico, con il suo nome e l'id dell'esecuzione.
    DynamicRoute { name: String, run_id: String },
}

impl ScriptOrigin {
    /// L'origine del flusso `flow` nell'esecuzione `run_id`. Il `match` su
    /// [`FlowKind`] è completo: un tipo nuovo (Fase 6) è un errore di
    /// compilazione qui, non un'etichetta sbagliata nell'audit. Un `kind`
    /// sconosciuto (solo da un documento corrotto) vale `actuator`.
    ///
    /// Il nome del flusso può contenere spazi: il soggetto dell'audit si
    /// legge da destra (`run <id>` è sempre l'ultima coppia).
    pub fn from_flow(flow: &FlowRef, run_id: &ObjectId) -> ScriptOrigin {
        let name = flow.name.clone();
        let run_id = run_id.to_hex();
        let kind = [FlowKind::Actuator, FlowKind::DynamicRoute]
            .into_iter()
            .find(|kind| kind.as_str() == flow.kind);
        match kind {
            Some(FlowKind::DynamicRoute) => ScriptOrigin::DynamicRoute { name, run_id },
            Some(FlowKind::Actuator) | None => ScriptOrigin::Actuator { name, run_id },
        }
    }

    /// Il testo dell'audit: `actuator <nome> run <id>`,
    /// `dynamic_route <nome> run <id>`.
    pub fn audit_text(&self) -> String {
        match self {
            ScriptOrigin::Actuator { name, run_id } => format!("actuator {name} run {run_id}"),
            ScriptOrigin::DynamicRoute { name, run_id } => {
                format!("dynamic_route {name} run {run_id}")
            }
        }
    }
}

/// Una corsa di uno script chiesta dal motore. `Debug` scritto a mano: mai
/// i valori né i nomi delle variabili (numeri, dati del CRM).
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptRun {
    pub script_id: String,
    /// Le variabili della sequenza al momento del passo.
    pub vars: BTreeMap<String, String>,
    /// Variabili che lo script può assegnare.
    pub outputs: Vec<String>,
    /// Chiavi delle destinazioni che lo script può scegliere.
    pub destinations: Vec<String>,
    /// Da dove parte la corsa (audit delle scritture sui database).
    pub origin: ScriptOrigin,
}

impl fmt::Debug for ScriptRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptRun")
            .field("script_id", &self.script_id)
            .field("vars", &format_args!("<{} variabili>", self.vars.len()))
            .field("outputs", &self.outputs)
            .field("destinations", &self.destinations)
            .field("origin", &self.origin)
            .finish()
    }
}

/// Esito riuscito: variabili da assegnare (solo fra `outputs`) e, se lo
/// script l'ha scelta, la chiave della destinazione. `Debug` senza le
/// variabili.
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptOutcome {
    pub vars: BTreeMap<String, String>,
    pub destination: Option<String>,
    pub record: ScriptRecord,
}

impl fmt::Debug for ScriptOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptOutcome")
            .field("vars", &format_args!("<{} variabili>", self.vars.len()))
            .field("destination", &self.destination)
            .field("script", &self.record.id)
            .field("revision", &self.record.revision)
            .finish()
    }
}

/// Esito fallito: il codice del passo e il registro (scritto anche per gli
/// errori).
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptFailure {
    pub code: StepErrorCode,
    pub record: ScriptRecord,
}

impl fmt::Debug for ScriptFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptFailure")
            .field("code", &self.code)
            .field("script", &self.record.id)
            .field("revision", &self.record.revision)
            .finish()
    }
}

/// Gli script del tenant. Il server legge lo script al momento del passo,
/// lo esegue in `muspell run` e media rete e credenziali; un futuro lasciato
/// cadere (tempo del passo, tempo complessivo, riaggancio) deve uccidere il
/// processo. Senza isolamento disponibile la porta fallisce subito con
/// [`StepErrorCode::Sandbox`] (fail closed, ADR-0008).
pub trait ScriptPort: Send + Sync {
    fn run(
        &self,
        request: ScriptRun,
        timeout: Duration,
    ) -> BoxFuture<'_, Result<ScriptOutcome, ScriptFailure>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::ScriptRecord;
    use std::collections::BTreeMap;

    fn record() -> ScriptRecord {
        ScriptRecord {
            id: "6761a1b2c3d4e5f607182931".into(),
            name: "crm_moroso".into(),
            revision: 2,
            language: yggdrasil_wire::scripts::Language::Javascript,
            sha: "0123456789ab".into(),
            http: vec![],
            exec: vec![],
            logs: vec![],
            error: None,
            db: vec![],
        }
    }

    /// `Debug` di richiesta ed esito non mostra mai i valori delle
    /// variabili (numeri di telefono, dati del CRM): solo quante sono.
    #[test]
    fn script_run_debug_hides_vars() {
        let vars = BTreeMap::from([
            ("caller.number".to_string(), "0612000800".to_string()),
            ("nota".to_string(), "segreto-del-crm".to_string()),
        ]);
        let run = ScriptRun {
            script_id: "6761a1b2c3d4e5f607182931".into(),
            vars: vars.clone(),
            outputs: vec!["moroso".into()],
            destinations: vec!["amministrazione".into()],
            origin: ScriptOrigin::Actuator {
                name: "a1".into(),
                run_id: "6760a1b2c3d4e5f607182930".into(),
            },
        };
        let text = format!("{run:?}");
        assert!(text.contains("6761a1b2c3d4e5f607182931"), "{text}");
        assert!(text.contains("moroso"), "{text}");
        for hidden in ["0612000800", "segreto-del-crm", "caller.number"] {
            assert!(!text.contains(hidden), "{text}");
        }
        let outcome = ScriptOutcome {
            vars,
            destination: Some("amministrazione".into()),
            record: record(),
        };
        let text = format!("{outcome:?}");
        assert!(text.contains("amministrazione"), "{text}");
        for hidden in ["0612000800", "segreto-del-crm", "caller.number"] {
            assert!(!text.contains(hidden), "{text}");
        }
        let failure = ScriptFailure {
            code: StepErrorCode::Sandbox,
            record: record(),
        };
        assert!(format!("{failure:?}").contains("Sandbox"));
    }

    #[test]
    fn script_origin_audit_text() {
        let run_id = ObjectId::parse_str("6760a1b2c3d4e5f607182930").unwrap();
        let mut flow = FlowRef {
            kind: FlowKind::Actuator.as_str().into(),
            id: ObjectId::new(),
            number: "600".into(),
            name: "a1".into(),
        };
        let origin = ScriptOrigin::from_flow(&flow, &run_id);
        assert_eq!(
            origin,
            ScriptOrigin::Actuator {
                name: "a1".into(),
                run_id: "6760a1b2c3d4e5f607182930".into(),
            }
        );
        assert_eq!(
            origin.audit_text(),
            "actuator a1 run 6760a1b2c3d4e5f607182930"
        );
        flow.kind = FlowKind::DynamicRoute.as_str().into();
        flow.name = "r1".into();
        let origin = ScriptOrigin::from_flow(&flow, &run_id);
        assert!(matches!(origin, ScriptOrigin::DynamicRoute { .. }));
        assert_eq!(
            origin.audit_text(),
            "dynamic_route r1 run 6760a1b2c3d4e5f607182930"
        );
    }
}
