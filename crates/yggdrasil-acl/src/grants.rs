//! Confronti fra livelli di permesso: i livelli propri di chi agisce (il
//! massimo per modulo fra i suoi ruoli, senza breakglass) e le regole «non
//! oltre i propri livelli» con cui si concedono ruoli e si agisce su altri
//! utenti (spec della Fase 4, pezzo 1, §6).

use crate::module::{Level, Module};
use crate::role::{GrantEntry, Role};
use std::collections::BTreeMap;

/// Livelli propri: per ogni modulo nominato dai ruoli il livello più alto
/// fra le loro voci. Il breakglass non c'entra: chi lo chiama passa solo i
/// ruoli assegnati. Un modulo assente vale `Nessuno`.
pub fn own_levels(roles: &[Role]) -> BTreeMap<Module, Level> {
    let mut own = BTreeMap::new();
    for grant in roles.iter().flat_map(|role| role.grants.iter()) {
        let level = own.entry(grant.module).or_insert(grant.level);
        if grant.level > *level {
            *level = grant.level;
        }
    }
    own
}

/// Livello di `module` in `levels` (`Nessuno` se assente).
fn level_of(levels: &BTreeMap<Module, Level>, module: Module) -> Level {
    levels.get(&module).copied().unwrap_or(Level::Nessuno)
}

/// Ogni voce di `grants` ha livello ≤ al livello proprio dello stesso
/// modulo (le voci `Nessuno` passano sempre).
pub fn grants_within(grants: &[GrantEntry], own: &BTreeMap<Module, Level>) -> bool {
    grants
        .iter()
        .all(|grant| grant.level <= level_of(own, grant.module))
}

/// Ogni livello di `target` è ≤ al livello proprio dello stesso modulo:
/// chi agisce può toccare pari e inferiori, non chi ha anche un solo modulo
/// più alto.
pub fn levels_within(target: &BTreeMap<Module, Level>, own: &BTreeMap<Module, Level>) -> bool {
    target
        .iter()
        .all(|(module, level)| *level <= level_of(own, *module))
}

/// Il modulo si può concedere a un'applicazione del tenant: mai `Users`,
/// `Applications`, `PersonalTokens` né `WebCti`, perché un'applicazione non
/// crea identità, non allarga il proprio perimetro, non ha token personali e
/// non è una persona con un interno (spec Fase 4, pezzo 2, §6.2; pezzo 10,
/// §6.3; pezzo 11, §6.1).
pub fn grantable_to_applications(module: Module) -> bool {
    !matches!(
        module,
        Module::Users | Module::Applications | Module::PersonalTokens | Module::WebCti
    )
}

/// Il modulo si può concedere a un token personale: mai `Users`,
/// `Applications` né `PersonalTokens`, perché un token non gestisce
/// identità, applicazioni né altri token (spec Fase 4, pezzo 10, §6.3).
pub fn grantable_to_personal_tokens(module: Module) -> bool {
    !matches!(
        module,
        Module::Users | Module::Applications | Module::PersonalTokens
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(module: Module, level: Level) -> GrantEntry {
        GrantEntry { module, level }
    }

    fn role(grants: &[(Module, Level)]) -> Role {
        Role {
            slug: "ruolo".to_string(),
            name: "Ruolo".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| grant(*module, *level))
                .collect(),
        }
    }

    fn levels(entries: &[(Module, Level)]) -> BTreeMap<Module, Level> {
        entries.iter().copied().collect()
    }

    /// Per ogni modulo il livello più alto fra i ruoli; un modulo nominato
    /// solo con `Nessuno` resta `Nessuno`.
    #[test]
    fn own_levels_takes_the_maximum_per_module() {
        let roles = [
            role(&[
                (Module::Extensions, Level::Elenco),
                (Module::Users, Level::Scrittura),
                (Module::Cdr, Level::Nessuno),
            ]),
            role(&[
                (Module::Extensions, Level::Lettura),
                (Module::Users, Level::Elenco),
            ]),
        ];
        let own = own_levels(&roles);
        assert_eq!(own.get(&Module::Extensions), Some(&Level::Lettura));
        assert_eq!(own.get(&Module::Users), Some(&Level::Scrittura));
        assert_eq!(
            own.get(&Module::Cdr).copied().unwrap_or(Level::Nessuno),
            Level::Nessuno
        );
        assert!(!own.contains_key(&Module::Trunks));
        assert!(own_levels(&[]).is_empty());
    }

    /// Una voce oltre il livello proprio basta a rifiutare; voci `Nessuno`
    /// su moduli che chi agisce non ha sono ammesse.
    #[test]
    fn grants_within_rejects_any_entry_above_own() {
        let own = levels(&[
            (Module::Extensions, Level::Scrittura),
            (Module::Users, Level::Lettura),
        ]);
        assert!(grants_within(
            &[
                grant(Module::Extensions, Level::Scrittura),
                grant(Module::Users, Level::Elenco),
                grant(Module::PersonalData, Level::Nessuno),
                grant(Module::CallRecordings, Level::Nessuno),
            ],
            &own
        ));
        assert!(!grants_within(
            &[
                grant(Module::Extensions, Level::Elenco),
                grant(Module::Users, Level::Scrittura),
            ],
            &own
        ));
        assert!(!grants_within(
            &[grant(Module::PersonalData, Level::Elenco)],
            &own
        ));
        assert!(grants_within(&[], &own));
    }

    /// Solo `Users`, `Applications`, `PersonalTokens` e `WebCti` non si
    /// concedono a un'applicazione.
    #[test]
    fn applications_and_users_not_grantable() {
        for module in Module::ALL {
            let expected = !matches!(
                module,
                Module::Users | Module::Applications | Module::PersonalTokens | Module::WebCti
            );
            assert_eq!(grantable_to_applications(module), expected, "{module:?}");
        }
    }

    /// Un'applicazione non riceve mai `PersonalTokens`.
    #[test]
    fn applications_never_get_personal_tokens() {
        assert!(!grantable_to_applications(Module::PersonalTokens));
    }

    /// Un token personale non riceve i tre moduli di identità: falso
    /// esattamente per quelli, vero per gli altri venticinque.
    #[test]
    fn grantable_to_personal_tokens_excludes_identity_modules() {
        let denied = [Module::Users, Module::Applications, Module::PersonalTokens];
        for module in Module::ALL {
            assert_eq!(
                grantable_to_personal_tokens(module),
                !denied.contains(&module),
                "{module:?}"
            );
        }
        assert_eq!(
            Module::ALL
                .iter()
                .filter(|module| grantable_to_personal_tokens(**module))
                .count(),
            25
        );
    }

    /// `WebCti`: non concedibile alle applicazioni, concedibile ai token
    /// personali.
    #[test]
    fn web_cti_grantable_flags() {
        assert!(!grantable_to_applications(Module::WebCti));
        assert!(grantable_to_personal_tokens(Module::WebCti));
    }

    /// `Vault`: concedibile sia alle applicazioni sia ai token personali
    /// (spec del portafoglio, §6, Ruling 3).
    #[test]
    fn vault_module_listed_and_grantable() {
        assert!(Module::ALL.contains(&Module::Vault));
        assert!(grantable_to_applications(Module::Vault));
        assert!(grantable_to_personal_tokens(Module::Vault));
    }

    /// `Actuators`: concedibile sia alle applicazioni sia ai token personali
    /// (spec degli attuatori, §15, Ruling 21).
    #[test]
    fn actuators_module_listed_and_grantable() {
        assert!(Module::ALL.contains(&Module::Actuators));
        assert!(grantable_to_applications(Module::Actuators));
        assert!(grantable_to_personal_tokens(Module::Actuators));
    }

    /// `DynamicRoutes`: concedibile sia alle applicazioni sia ai token
    /// personali, come `Actuators` (spec dell'instradamento dinamico, §14).
    #[test]
    fn dynamic_routes_module_listed_and_grantable() {
        assert!(Module::ALL.contains(&Module::DynamicRoutes));
        assert!(grantable_to_applications(Module::DynamicRoutes));
        assert!(grantable_to_personal_tokens(Module::DynamicRoutes));
    }

    /// `Scripts`: concedibile sia alle applicazioni sia ai token personali,
    /// come `Actuators` (spec degli script, §20, Ruling 16): 28 moduli, 24
    /// concedibili alle applicazioni.
    #[test]
    fn scripts_module_listed_and_grantable() {
        assert_eq!(Module::ALL.len(), 28);
        assert!(Module::ALL.contains(&Module::Scripts));
        assert!(grantable_to_applications(Module::Scripts));
        assert!(grantable_to_personal_tokens(Module::Scripts));
        assert_eq!(
            Module::ALL
                .iter()
                .filter(|module| grantable_to_applications(**module))
                .count(),
            24
        );
    }

    /// Un'applicazione può ricevere `Presence`, a differenza di `Users` e
    /// `Applications`.
    #[test]
    fn presence_grantable_to_applications() {
        assert!(grantable_to_applications(Module::Presence));
        assert!(!grantable_to_applications(Module::Users));
        assert!(!grantable_to_applications(Module::Applications));
    }

    /// Un'applicazione può ricevere `CallControl`, a differenza di `Users`
    /// e `Applications`.
    #[test]
    fn call_control_grantable_to_applications() {
        assert!(grantable_to_applications(Module::CallControl));
        assert!(!grantable_to_applications(Module::Users));
        assert!(!grantable_to_applications(Module::Applications));
    }

    /// Insiemi uguali (un pari) sono ammessi; un solo modulo oltre basta a
    /// rifiutare.
    #[test]
    fn levels_within_accepts_peers_and_rejects_a_single_excess() {
        let own = levels(&[
            (Module::Extensions, Level::Scrittura),
            (Module::Users, Level::Scrittura),
        ]);
        assert!(levels_within(&own.clone(), &own));
        assert!(levels_within(
            &levels(&[
                (Module::Extensions, Level::Lettura),
                (Module::Trunks, Level::Nessuno),
            ]),
            &own
        ));
        assert!(!levels_within(
            &levels(&[
                (Module::Extensions, Level::Scrittura),
                (Module::Users, Level::Scrittura),
                (Module::PersonalData, Level::Elenco),
            ]),
            &own
        ));
        assert!(levels_within(&BTreeMap::new(), &BTreeMap::new()));
    }
}
