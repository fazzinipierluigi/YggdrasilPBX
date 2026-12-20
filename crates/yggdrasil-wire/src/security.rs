//! Sicurezza: le zone implicite, le regole del rilevamento e le reti
//! interne aperte ai webhook e gli indirizzi ammessi per i database degli
//! script, come le mandano la v1, il pannello e la TUI.

use serde::{Deserialize, Serialize};

/// Una zona implicita, in sola lettura, con il motivo.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImplicitRow {
    pub network: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RuleSettings {
    pub enabled: bool,
    /// Eventi (o account distinti, per `sip_scan`) che fanno scattare il blocco.
    pub threshold: u32,
    /// Finestra di conteggio, in minuti.
    pub window_min: u32,
}

impl Default for RuleSettings {
    /// Come le regole nuove della piattaforma: attiva, 10 eventi in 10 minuti.
    fn default() -> Self {
        Self {
            enabled: true,
            threshold: 10,
            window_min: 10,
        }
    }
}

/// Una rete interna aperta ai webhook (Fase 4, pezzo 9), come la vedono
/// API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WebhookNetworkRow {
    pub network: String,
    /// `None`: tutti i tenant.
    pub tenants: Option<Vec<String>>,
}

/// Una voce della lista della piattaforma per i database degli script
/// (pezzo 6, spec `2026-12-19-phase5-db-design.md` §14.1), come la vedono
/// API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptDbNetworkRow {
    /// CIDR tutto interno, tutto nel loopback o tutto nel link-local.
    pub network: String,
    /// 1-10 porte, obbligatorie.
    pub ports: Vec<u16>,
    /// `None`: tutti i tenant.
    pub tenants: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn script_db_network_row_roundtrip() {
        let value = json!([
            { "network": "127.0.0.1/32", "ports": [3306], "tenants": ["acme"] },
            { "network": "10.20.0.0/24", "ports": [5432, 1433], "tenants": null }
        ]);
        let rows: Vec<ScriptDbNetworkRow> = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(
            rows[0],
            ScriptDbNetworkRow {
                network: "127.0.0.1/32".into(),
                ports: vec![3306],
                tenants: Some(vec!["acme".into()]),
            }
        );
        assert_eq!(rows[1].tenants, None);
        assert_eq!(serde_json::to_value(&rows).unwrap(), value);
        assert!(
            serde_json::from_value::<ScriptDbNetworkRow>(json!({
                "network": "10.0.0.0/8", "ports": [5432], "tenants": null, "intruso": 1
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<ScriptDbNetworkRow>(json!({
                "network": "10.0.0.0/8", "ports": [70000], "tenants": null
            }))
            .is_err()
        );
    }
}
