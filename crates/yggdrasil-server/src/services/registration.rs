//! Stato di registrazione degli endpoint PJSIP di un tenant, letto da ARI
//! (`GET /ari/endpoints/PJSIP`) per le pagine di interni e trunk. Una
//! lettura puntuale a ogni richiesta: ARI non raggiungibile, non
//! autorizzato o troppo lento non è mai un errore della pagina ma
//! [`RegistrationStates::Unavailable`], che la UI mostra come "stato non
//! disponibile".

use std::collections::HashMap;

use crate::tenant::AppState;

/// Stato di registrazione di un endpoint, come lo riporta Asterisk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    Online,
    Offline,
    Unknown,
}

impl Registration {
    fn from_ari(state: Option<&str>) -> Self {
        match state {
            Some("online") => Self::Online,
            Some("offline") => Self::Offline,
            _ => Self::Unknown,
        }
    }
}

/// Esito della lettura: stati per identificatore (`100`, `trunk1`) degli
/// endpoint del tenant, oppure ARI non disponibile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationStates {
    Unavailable,
    Known(HashMap<String, Registration>),
}

/// Stati degli endpoint `{tenant}-{identificatore}` (regola di
/// [`yggdrasil_ari::tenant_of`]: slug uguale al tenant, mai un prefisso).
/// Il browser di un interno resta sotto il suo identificatore (`166.web`):
/// le pagine cercano il numero, cioè la registrazione del telefono, che il
/// browser non deve coprire (pezzo 12a, Task 4).
pub async fn states(state: &AppState, tenant: &str) -> RegistrationStates {
    let Some(ari) = &state.ari else {
        return RegistrationStates::Unavailable;
    };
    match ari.endpoints().await {
        Ok(endpoints) => RegistrationStates::Known(
            endpoints
                .iter()
                .filter(|endpoint| endpoint.technology == "PJSIP")
                .filter_map(|endpoint| {
                    let identifier =
                        yggdrasil_ari::endpoint_identifier(&endpoint.resource, tenant)?;
                    Some((
                        identifier.to_string(),
                        Registration::from_ari(endpoint.state.as_deref()),
                    ))
                })
                .collect(),
        ),
        Err(error) => {
            tracing::debug!("stato di registrazione non disponibile: {error}");
            RegistrationStates::Unavailable
        }
    }
}
