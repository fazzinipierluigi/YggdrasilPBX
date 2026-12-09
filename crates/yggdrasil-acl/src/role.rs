use crate::module::{Level, Module};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantEntry {
    pub module: Module,
    pub level: Level,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Role {
    #[serde(rename = "_id")]
    pub slug: String,
    pub name: String,
    /// Descrizione facoltativa (≤ 200 caratteri): assente nei ruoli scritti
    /// prima della Fase 4 e nei ruoli di sistema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub priority: u8,
    pub grants: Vec<GrantEntry>,
    pub is_system: bool,
}

impl Role {
    pub fn level_for(&self, module: Module) -> Level {
        self.grants
            .iter()
            .filter(|g| g.module == module)
            .map(|g| g.level)
            .max()
            .unwrap_or(Level::Nessuno)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleAssignment {
    #[serde(rename = "_id")]
    pub user_id: String,
    pub role_slugs: Vec<String>,
}

pub fn effective_level(roles: &[Role], module: Module) -> Level {
    roles
        .iter()
        .map(|r| r.level_for(module))
        .max()
        .unwrap_or(Level::Nessuno)
}
