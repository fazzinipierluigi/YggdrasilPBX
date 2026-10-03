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

        let actual = if elevated {
            Level::Scrittura
        } else {
            effective_level(&roles, required.module)
        };
        if actual >= required.level {
            Ok(Authorized)
        } else {
            Err(AclRejection::Forbidden {
                module: required.module,
                required: required.level,
                actual,
            })
        }
    }
}
