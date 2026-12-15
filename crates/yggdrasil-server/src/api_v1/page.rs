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
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
}

impl ListQuery {
    /// Paginazione dai campi `limit` e `cursor` di una query più ampia.
    pub fn new(limit: Option<u32>, cursor: Option<String>) -> Self {
        ListQuery { limit, cursor }
    }

    /// Pagina richiesta dai campi `limit` e `cursor` di una query più
    /// ampia, come [`ListQuery::to_page_request`].
    pub fn page(limit: Option<u32>, cursor: Option<String>) -> Result<PageRequest, ApiError> {
        Self::new(limit, cursor).to_page_request()
    }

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

/// Pagina in memoria di un elenco piccolo che il servizio dà intero (le
/// risorse di configurazione del pezzo 7a, spec §6.3). `items` deve essere
/// già ordinato per `key`, in ordine lessicale crescente e senza chiavi
/// ripetute: il cursore è la chiave dell'ultima voce della pagina, e la
/// pagina dopo riparte dalla prima voce con una chiave maggiore, anche se
/// quella del cursore non c'è più. Una chiave numerica va resa con lo stesso
/// ordine del numero (per esempio `format!("{:010}\u{0}{}", priority, name)`
/// per le rotte in uscita). `limit` fuori da 1-200 e cursore illeggibile:
/// 400 `validation` su `limit` o `cursor`, come [`ListQuery::to_page_request`].
pub(crate) fn paginate<T>(
    items: Vec<T>,
    key: impl Fn(&T) -> String,
    query: ListQuery,
) -> Result<ListResponse<T>, ApiError> {
    let page = query.to_page_request()?;
    let limit = page.limit as usize;
    let mut rest = items.into_iter().filter(|item| {
        page.after
            .as_deref()
            .is_none_or(|after| key(item).as_str() > after)
    });
    let items: Vec<T> = rest.by_ref().take(limit).collect();
    let next_cursor = match (rest.next(), items.last()) {
        (Some(_), Some(last)) => Some(Cursor::encode(&key(last))),
        _ => None,
    };
    Ok(ListResponse { items, next_cursor })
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    fn query(limit: Option<u32>, cursor: Option<&str>) -> ListQuery {
        ListQuery {
            limit,
            cursor: cursor.map(str::to_string),
        }
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn paginate_walks_all() {
        let all = names(&["a", "b", "c", "d", "e"]);
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            let page = paginate(
                all.clone(),
                String::clone,
                query(Some(2), cursor.as_deref()),
            )
            .unwrap();
            pages += 1;
            seen.extend(page.items);
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
            assert!(pages < 10, "il cursore non finisce");
        }
        assert_eq!(pages, 3);
        assert_eq!(seen, all);
    }

    #[test]
    fn paginate_without_cursor_stops_on_exact_fit() {
        // Due voci con `limit` 2: una pagina sola, senza cursore.
        let page = paginate(names(&["a", "b"]), String::clone, query(Some(2), None)).unwrap();
        assert_eq!(page.items, names(&["a", "b"]));
        assert_eq!(page.next_cursor, None);
        // Predefinito 50.
        let many: Vec<String> = (0..60).map(|n| format!("{n:03}")).collect();
        let page = paginate(many, String::clone, query(None, None)).unwrap();
        assert_eq!(page.items.len(), 50);
        assert_eq!(page.next_cursor, Some(Cursor::encode("049")));
    }

    #[test]
    fn paginate_resumes_after_deleted_key() {
        let first = paginate(
            names(&["a", "b", "c", "d"]),
            String::clone,
            query(Some(2), None),
        )
        .unwrap();
        assert_eq!(first.items, names(&["a", "b"]));
        let cursor = first.next_cursor.unwrap();
        // «b» sparisce prima della pagina dopo: si riparte da «c».
        let second = paginate(
            names(&["a", "c", "d"]),
            String::clone,
            query(Some(2), Some(&cursor)),
        )
        .unwrap();
        assert_eq!(second.items, names(&["c", "d"]));
        assert_eq!(second.next_cursor, None);
    }

    #[test]
    fn paginate_rejects_bad_cursor() {
        let error = paginate(
            names(&["a"]),
            String::clone,
            query(None, Some("non base64!")),
        )
        .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
        assert_eq!(error.code, "validation");
        assert_eq!(error.field, Some("cursor"));
    }

    #[test]
    fn paginate_limit_bounds() {
        for limit in [0, MAX_LIMIT + 1] {
            let error =
                paginate(names(&["a"]), String::clone, query(Some(limit), None)).unwrap_err();
            assert_eq!(error.status, StatusCode::BAD_REQUEST, "{limit}");
            assert_eq!(error.code, "validation");
            assert_eq!(error.field, Some("limit"));
        }
        for limit in [1, MAX_LIMIT] {
            let page =
                paginate(names(&["a", "b"]), String::clone, query(Some(limit), None)).unwrap();
            assert_eq!(page.items.len(), (limit as usize).min(2), "{limit}");
        }
    }
}
