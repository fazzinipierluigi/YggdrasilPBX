//! Chi agisce su utenti e ruoli: un utente del tenant, con i suoi livelli
//! propri (spec della Fase 4, pezzo 1, §6.1), o l'amministratore della
//! piattaforma (§6.6). Le regole stanno in `services::users` e
//! `services::roles`.

use std::collections::BTreeMap;
use yggdrasil_acl::{Level, Module, Role, own_levels};

/// Chi agisce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// Utente del tenant: livelli propri (massimo per modulo fra i ruoli
    /// assegnati, senza breakglass) e priorità propria (la più alta fra i
    /// ruoli).
    Tenant {
        user_id: String,
        own: BTreeMap<Module, Level>,
        priority: u8,
    },
    /// Amministratore della piattaforma.
    Platform { admin_id: String },
}

impl Actor {
    /// Utente del tenant con i ruoli assegnati `roles`. Il breakglass non
    /// conta: chi chiama passa i ruoli, mai l'elevazione.
    pub fn tenant(user_id: &str, roles: &[Role]) -> Actor {
        Actor::Tenant {
            user_id: user_id.to_string(),
            own: own_levels(roles),
            priority: roles.iter().map(|role| role.priority).max().unwrap_or(0),
        }
    }

    /// Nome di chi agisce nell'audit del tenant: lo `user_id`, oppure
    /// `piattaforma:<id amministratore>`.
    pub fn audit_name(&self) -> String {
        match self {
            Actor::Tenant { user_id, .. } => user_id.clone(),
            Actor::Platform { admin_id } => format!("piattaforma:{admin_id}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_acl::GrantEntry;

    fn role(priority: u8, grants: &[(Module, Level)]) -> Role {
        Role {
            slug: "ruolo".to_string(),
            name: "Ruolo".to_string(),
            description: None,
            priority,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        }
    }

    #[test]
    fn tenant_takes_own_levels_and_highest_priority() {
        let actor = Actor::tenant(
            "u1",
            &[
                role(10, &[(Module::Users, Level::Elenco)]),
                role(90, &[(Module::Users, Level::Scrittura)]),
            ],
        );
        let Actor::Tenant { own, priority, .. } = &actor else {
            panic!("attore del tenant atteso");
        };
        assert_eq!(own.get(&Module::Users), Some(&Level::Scrittura));
        assert_eq!(*priority, 90);
        assert_eq!(actor.audit_name(), "u1");
        assert_eq!(
            Actor::Platform {
                admin_id: "a1".to_string()
            }
            .audit_name(),
            "piattaforma:a1"
        );
    }
}
