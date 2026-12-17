//! Instradamenti dinamici come li vedono v1, pannello e TUI (Ruling P4 del
//! piano `2026-12-17-phase5-dynamic-routes.md`): solo forme, nessuna logica.
//! Le forme sono quelle della spec (§8.1 la risorsa); il registro delle
//! esecuzioni usa i tipi di [`crate::actuators`] (`FlowRunSummary`,
//! `FlowRunDetail`), comuni ai due tipi di flusso. Gli identificatori sono
//! testo esadecimale.

use crate::Timestamp;
use crate::actuators::double_option;
use crate::destination::Destination;
use crate::flow::Step;
use serde::{Deserialize, Serialize};

pub use crate::actuators::FlowLimits;

/// Una riga dell'elenco degli instradamenti: senza passi né segnalazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRouteSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub fallback: Destination,
    /// Passi di primo livello, per l'elenco.
    pub step_count: u32,
    /// Esito dell'ultima esecuzione registrata (`completed`, `failed`, …).
    pub last_outcome: Option<String>,
}

/// Un instradamento per intero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRouteDetail {
    pub id: String,
    /// Identificatore non modificabile: è il `number` delle destinazioni
    /// `dynamic_route` e il nome del context.
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Dove va la chiamata quando la sequenza non decide (exten `err`).
    pub fallback: Destination,
    pub external_class: Option<String>,
    pub limits: FlowLimits,
    pub steps: Vec<Step>,
    /// Segreti mancanti o non decifrabili citati dai passi: testo senza
    /// valori.
    pub problems: Vec<String>,
    /// Percorsi delle liste che finiscono senza `goto` né `hangup` (`""` la
    /// lista principale, `"2.else"` un ramo): lì la chiamata va al ripiego.
    pub open_ends: Vec<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

/// Creazione di un instradamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicRouteInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub fallback: Destination,
    #[serde(default)]
    pub external_class: Option<String>,
    #[serde(default)]
    pub limits: Option<FlowLimits>,
    pub steps: Vec<Step>,
}

fn default_enabled() -> bool {
    true
}

/// Modifica parziale: un campo assente resta com'è; `external_class` con
/// `null` si svuota. Il nome non si cambia.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicRoutePatchInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Destination>,
    #[serde(default, deserialize_with = "double_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_class: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<FlowLimits>,
    /// La lista intera dei passi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Step>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::destination::DestinationKind;
    use serde_json::json;

    /// Il dettaglio va su JSON e torna uguale, con le stesse chiavi della
    /// spec (§8.1); `name` non si cambia con un `PATCH`.
    #[test]
    fn dynamic_route_detail_roundtrip() {
        let detail = DynamicRouteDetail {
            id: "0123456789abcdef01234567".into(),
            name: "cattivi_pagatori".into(),
            description: "Morosi al recupero crediti".into(),
            enabled: true,
            fallback: Destination::new(DestinationKind::Queue, "600"),
            external_class: None,
            limits: FlowLimits { total_s: 120 },
            steps: serde_json::from_value(json!([{"type": "hangup"}])).unwrap(),
            problems: vec![],
            open_ends: vec!["0.else".into()],
            created_at: None,
            updated_at: None,
        };
        let value = serde_json::to_value(&detail).unwrap();
        assert_eq!(value["fallback"], json!({"kind": "queue", "number": "600"}));
        assert_eq!(value["limits"], json!({"total_s": 120}));
        assert_eq!(value["open_ends"], json!(["0.else"]));
        let back: DynamicRouteDetail = serde_json::from_value(value).unwrap();
        assert_eq!(back, detail);

        let input: DynamicRouteInput = serde_json::from_value(json!({
            "name": "cattivi_pagatori",
            "fallback": {"kind": "queue", "number": "600"},
            "steps": [{"type": "hangup"}]
        }))
        .unwrap();
        assert!(input.enabled);
        assert_eq!(input.limits, None);
        assert_eq!(input.external_class, None);
        assert!(input.description.is_empty());

        let patch: DynamicRoutePatchInput =
            serde_json::from_value(json!({"external_class": null})).unwrap();
        assert_eq!(patch.external_class, Some(None));
        assert_eq!(patch.fallback, None);
        assert!(
            serde_json::from_value::<DynamicRoutePatchInput>(json!({"name": "altro"})).is_err()
        );

        let summary = DynamicRouteSummary {
            id: "a".into(),
            name: "cattivi_pagatori".into(),
            description: String::new(),
            enabled: false,
            fallback: Destination::new(DestinationKind::Hangup, ""),
            step_count: 3,
            last_outcome: Some("completed".into()),
        };
        let back: DynamicRouteSummary =
            serde_json::from_value(serde_json::to_value(&summary).unwrap()).unwrap();
        assert_eq!(back, summary);
    }
}
