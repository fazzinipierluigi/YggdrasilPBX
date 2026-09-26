use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use thiserror::Error;
use yggdrasil_db::{DbError, TenantStatus};

#[derive(Debug, Error)]
pub enum TenantResolutionError {
    #[error("tenant non trovato")]
    NotFound,

    #[error("tenant non attivo (stato: {0:?})")]
    NotActive(TenantStatus),

    #[error("nessun tenant di default disponibile (nessun tenant attivo nel sistema)")]
    NoDefaultTenant,

    #[error("errore database: {0}")]
    Db(#[from] DbError),
}

impl IntoResponse for TenantResolutionError {
    fn into_response(self) -> Response {
        let status = match &self {
            TenantResolutionError::NotFound => StatusCode::NOT_FOUND,
            TenantResolutionError::NotActive(_) => StatusCode::FORBIDDEN,
            TenantResolutionError::NoDefaultTenant => StatusCode::SERVICE_UNAVAILABLE,
            TenantResolutionError::Db(_) => {
                eprintln!("errore di risoluzione tenant: {self}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        status.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_found_maps_to_404() {
        let response = TenantResolutionError::NotFound.into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn not_active_maps_to_403() {
        let response = TenantResolutionError::NotActive(TenantStatus::Suspended).into_response();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn no_default_tenant_maps_to_503() {
        let response = TenantResolutionError::NoDefaultTenant.into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
