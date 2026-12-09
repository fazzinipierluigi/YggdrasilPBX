use crate::{
    module::{Level, Module},
    role::{Role, effective_level},
};
use axum::{
    extract::{Extension, FromRequestParts},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};

#[derive(Debug, Clone, Copy)]
pub struct RequiredPermission {
    pub module: Module,
    pub level: Level,
}

#[derive(Debug, Clone)]
pub struct EffectiveRoles(pub Vec<Role>);

/// Esito della consultazione di un grant breakglass attivo (vedi
/// `yggdrasil_acl::is_elevated`) per l'utente/tenant della request corrente.
/// A differenza di [`EffectiveRoles`], la sua assenza NON è un errore: un
/// contesto senza questa `Extension` è semplicemente "non elevato" — il
/// breakglass è un bonus opzionale, non un prerequisito per determinare un
/// permesso di base.
#[derive(Debug, Clone, Copy)]
pub struct Elevated(pub bool);

pub struct Authorized;

#[derive(Debug)]
pub enum AclRejection {
    MissingContext,
    Forbidden {
        module: Module,
        required: Level,
        actual: Level,
    },
}

impl IntoResponse for AclRejection {
    fn into_response(self) -> Response {
        match self {
            AclRejection::MissingContext => {
                (StatusCode::INTERNAL_SERVER_ERROR, "contesto RBAC mancante").into_response()
            }
            AclRejection::Forbidden { .. } => StatusCode::FORBIDDEN.into_response(),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Authorized {
    type Rejection = AclRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Extension(required) = Extension::<RequiredPermission>::from_request_parts(parts, state)
            .await
            .map_err(|_| AclRejection::MissingContext)?;
        let Extension(EffectiveRoles(roles)) =
            Extension::<EffectiveRoles>::from_request_parts(parts, state)
                .await
                .map_err(|_| AclRejection::MissingContext)?;

        let elevated = Extension::<Elevated>::from_request_parts(parts, state)
            .await
            .map(|Extension(Elevated(value))| value)
            .unwrap_or(false);

        check_permission(&roles, elevated, required).map(|()| Authorized)
    }
}

/// Valutazione di un permesso, condivisa da [`Authorized`] e dalla guardia
/// della UI: un grant breakglass attivo vale `Scrittura` su ogni modulo,
/// altrimenti conta il livello effettivo dei ruoli (il massimo tra quelli
/// concessi).
pub fn check_permission(
    roles: &[Role],
    elevated: bool,
    required: RequiredPermission,
) -> Result<(), AclRejection> {
    let actual = if elevated {
        Level::Scrittura
    } else {
        effective_level(roles, required.module)
    };
    if actual >= required.level {
        Ok(())
    } else {
        Err(AclRejection::Forbidden {
            module: required.module,
            required: required.level,
            actual,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::role::GrantEntry;

    fn role_with(module: Module, level: Level) -> Role {
        Role {
            slug: "r".to_string(),
            name: "R".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module, level }],
        }
    }

    const STATO_LETTURA: RequiredPermission = RequiredPermission {
        module: Module::Stato,
        level: Level::Lettura,
    };

    #[test]
    fn sufficient_level_is_allowed() {
        let roles = [role_with(Module::Stato, Level::Scrittura)];
        assert!(check_permission(&roles, false, STATO_LETTURA).is_ok());
    }

    #[test]
    fn insufficient_level_reports_the_actual_level() {
        let roles = [role_with(Module::Stato, Level::Elenco)];
        match check_permission(&roles, false, STATO_LETTURA) {
            Err(AclRejection::Forbidden {
                module,
                required,
                actual,
            }) => {
                assert_eq!(module, Module::Stato);
                assert_eq!(required, Level::Lettura);
                assert_eq!(actual, Level::Elenco);
            }
            other => panic!("atteso Forbidden, ottenuto {other:?}"),
        }
    }

    #[test]
    fn grant_on_another_module_does_not_count() {
        let roles = [role_with(Module::Extensions, Level::Scrittura)];
        assert!(check_permission(&roles, false, STATO_LETTURA).is_err());
    }

    #[test]
    fn breakglass_allows_without_roles() {
        assert!(check_permission(&[], true, STATO_LETTURA).is_ok());
    }
}
