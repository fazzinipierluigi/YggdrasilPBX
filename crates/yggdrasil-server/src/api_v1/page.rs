//! Paginazione a cursore delle collezioni v1: `?limit=` (default 50, massimo
//! 200) e `?cursor=` (base64url senza padding dell'ultima chiave di
//! ordinamento); risposta `{"items": [...], "next_cursor": "..." | null}`.

use super::error::ApiError;
use crate::services::users::PageRequest;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

pub const DEFAULT_LIMIT: u32 = 50;
pub const MAX_LIMIT: u32 = 200;

/// Cursore opaco: la chiave dell'ultima voce, in base64url senza padding.
pub struct Cursor;

impl Cursor {
    pub fn encode(key: &str) -> String {
        URL_SAFE_NO_PAD.encode(key.as_bytes())
    }

    /// Chiave del cursore; un cursore illeggibile è `validation` su `cursor`.
    pub fn decode(cursor: &str) -> Result<String, ApiError> {
        URL_SAFE_NO_PAD
            .decode(cursor)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| ApiError::validation("cursor", "Il cursore non è valido."))
    }
}

/// Parametri di paginazione della query.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
pub struct ListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
}

impl ListQuery {
    pub fn to_page_request(self) -> Result<PageRequest, ApiError> {
        let limit = self.limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(ApiError::validation(
                "limit",
                "Il limite deve essere fra 1 e 200.",
            ));
        }
        let after = self.cursor.as_deref().map(Cursor::decode).transpose()?;
        Ok(PageRequest { limit, after })
    }
}

/// Pagina di una collezione.
#[derive(Debug, Serialize, ToSchema)]
pub struct ListResponse<T> {
    pub items: Vec<T>,
    /// Cursore della pagina successiva; `null` in fondo.
    pub next_cursor: Option<String>,
}

impl<T> ListResponse<T> {
    /// Da una pagina dello strato di servizio.
    pub fn from_page(page: crate::services::users::Page<T>) -> Self {
        Self {
            items: page.items,
            next_cursor: page.next_after.as_deref().map(Cursor::encode),
        }
    }
}
