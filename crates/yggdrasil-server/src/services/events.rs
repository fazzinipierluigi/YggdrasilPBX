//! Regole degli eventi in tempo reale (Fase 4, pezzo 3, spec §9.3, §10.8,
//! §11.3): catalogo per il chiamante, sottoscrizione (tipo → permesso) e
//! vista dei numeri. Usate dalla v1 (WebSocket e `GET /api/v1/events/types`)
//! e, nel pezzo 11, dalla Web CTI. L'handler WebSocket non decide permessi:
//! chiede qui.

use std::collections::BTreeSet;

use yggdrasil_acl::{Level, Module};

use crate::api_v1::V1Caller;
use crate::events::catalog::{self, CATALOG};

/// Un tipo del catalogo con il permesso che chiede e se il chiamante ce l'ha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub module: Module,
    pub level: Level,
    pub allowed: bool,
}

/// Il catalogo, nell'ordine della spec, con `allowed` per `caller`.
pub fn types_for(caller: &V1Caller) -> Vec<TypeInfo> {
    CATALOG
        .iter()
        .map(|t| TypeInfo {
            name: t.name,
            description: t.description,
            module: t.module,
            level: t.level,
            allowed: caller.permits(t.module, t.level),
        })
        .collect()
}

/// I tipi indicati da `patterns` (tipo esatto, `<gruppo>.*`, `*`), divisi
/// fra quelli che `caller` può ricevere e quelli negati, ciascuno una volta
/// e nell'ordine del catalogo. `Err(nome)` per il primo nome che non indica
/// alcun tipo.
pub fn subscription(
    caller: &V1Caller,
    patterns: &[String],
) -> Result<(BTreeSet<&'static str>, Vec<&'static str>), String> {
    let mut wanted = BTreeSet::new();
    for pattern in patterns {
        let types = catalog::expand(pattern).ok_or_else(|| pattern.clone())?;
        wanted.extend(types.into_iter().map(|t| t.name));
    }
    let mut allowed = BTreeSet::new();
    let mut denied = Vec::new();
    for t in CATALOG.iter().filter(|t| wanted.contains(t.name)) {
        if caller.permits(t.module, t.level) {
            allowed.insert(t.name);
        } else {
            denied.push(t.name);
        }
    }
    Ok((allowed, denied))
}

/// I numeri esterni in chiaro solo con `PersonalData: Lettura` (la stessa
/// regola dello storico).
pub fn numbers_visible(caller: &V1Caller) -> bool {
    caller.permits(Module::PersonalData, Level::Lettura)
}

#[cfg(test)]
mod tests {
    use yggdrasil_acl::GrantEntry;

    use super::*;
    use crate::services::applications::AppPrincipal;

    fn app(grants: &[(Module, Level)]) -> V1Caller {
        V1Caller::Application(AppPrincipal {
            app_id: "a".to_string(),
            app_name: "App".to_string(),
            token_id: "t".to_string(),
            prefix: "yggt_acme_t".to_string(),
            expires_at: None,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
    }

    #[test]
    fn types_follow_grants() {
        let caller = app(&[(Module::ActiveCalls, Level::Elenco)]);
        let types = types_for(&caller);
        assert_eq!(types.len(), CATALOG.len());
        for t in &types {
            assert_eq!(t.allowed, t.name.starts_with("call."), "{}", t.name);
        }
    }

    #[test]
    fn subscription_splits_and_rejects_unknown() {
        let caller = app(&[(Module::ActiveCalls, Level::Elenco)]);
        let (allowed, denied) =
            subscription(&caller, &["*".to_string(), "call.ended".to_string()]).unwrap();
        assert_eq!(allowed.len(), 7);
        assert!(allowed.iter().all(|name| name.starts_with("call.")));
        assert_eq!(denied, ["extension.state", "presence.changed"]);
        assert_eq!(
            subscription(&caller, &["call.*".to_string(), "call.nope".to_string()]),
            Err("call.nope".to_string())
        );
        let (allowed, denied) = subscription(&app(&[]), &["extension.*".to_string()]).unwrap();
        assert!(allowed.is_empty());
        assert_eq!(denied, ["extension.state"]);
    }

    #[test]
    fn numbers_need_personal_data_read() {
        assert!(!numbers_visible(&app(&[(
            Module::ActiveCalls,
            Level::Elenco
        )])));
    }

    /// Un token personale (pezzo 10): tipi e vista dei numeri dai livelli
    /// effettivi, cioè le voci del token entro i livelli propri dell'utente.
    #[test]
    fn personal_token_uses_effective_levels() {
        let personal = |grants: Option<Vec<GrantEntry>>| {
            V1Caller::Personal(crate::services::personal_tokens::PersonalPrincipal {
                user_id: "u1".to_string(),
                username: "mario".to_string(),
                token_id: "0123456789abcdef".to_string(),
                prefix: "yggp_acme_0123456789abcdef".to_string(),
                expires_at: mongodb::bson::DateTime::now(),
                grants,
                own: [
                    (Module::ActiveCalls, Level::Elenco),
                    (Module::PersonalData, Level::Lettura),
                ]
                .into_iter()
                .collect(),
                me_access: true,
                extension: None,
            })
        };
        let all = personal(None);
        assert!(numbers_visible(&all));
        let (allowed, _) = subscription(&all, &["call.*".to_string()]).unwrap();
        assert_eq!(allowed.len(), 7);
        // Voce sopra il livello proprio: vale il proprio.
        let narrow = personal(Some(vec![GrantEntry {
            module: Module::Extensions,
            level: Level::Elenco,
        }]));
        assert!(!numbers_visible(&narrow));
        let (allowed, denied) = subscription(&narrow, &["*".to_string()]).unwrap();
        assert!(allowed.is_empty(), "{allowed:?}");
        assert_eq!(denied.len(), CATALOG.len());
    }
}
