//! Download di un backup in streaming, comune alla v1
//! (`GET /api/v1/platform/backup/files/{name}/file`) e alla rotta interna del
//! pannello (`GET /platform/backup/file/{nome}`, link «Scarica»), spec 8b §9 e
//! §12. Ciascun chiamante traduce gli errori a modo suo: la v1 in JSON, il
//! pannello in testo semplice come prima.

use axum::body::Body;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use tokio_util::io::ReaderStream;

use crate::services::ServiceError;
use crate::services::backup::{self as service, PlatformCtx};
use crate::tenant::AppState;

/// Apre il backup `name` e lo restituisce come allegato: corpo in streaming,
/// `application/octet-stream`, `Content-Length`, `Content-Disposition` con il
/// nome e `Cache-Control: no-store`. L'audit `backup.download` lo scrive il
/// servizio, con l'IP di `ctx` se c'è. Nome non valido, file assente e
/// backup non disponibili sono errori del servizio.
pub async fn stream_backup(
    state: &AppState,
    ctx: &PlatformCtx,
    name: &str,
) -> Result<Response, ServiceError> {
    let found = service::download(state, ctx, name).await?;
    // Il nome è già validato: solo lettere, cifre, `-`, `_` e `.`.
    let disposition = format!("attachment; filename=\"{}\"", found.nome);
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, found.dimensione.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        Body::from_stream(ReaderStream::new(found.file)),
    )
        .into_response())
}
