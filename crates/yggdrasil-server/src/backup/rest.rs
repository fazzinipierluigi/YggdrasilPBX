//! REST dei backup di piattaforma, in JSON, sotto `/platform/backup` (§8.2
//! della spec). Solo con una sessione di piattaforma
//! (`authenticate_platform_admin`); le modifiche senza `ClientAddr` sono
//! rifiutate con 403, come nella sicurezza (l'IP va nell'audit).
//!
//! - `GET /platform/backup` → `{impostazioni, chiave_salvata, ultimo_esito,
//!   prossimo, file: [{nome, tipo, creato, dimensione, versione, tenants,
//!   segreterie, leggibile}]}`;
//! - `PUT /platform/backup/impostazioni` `{pianificato, ora, conserva,
//!   includi_segreterie}` → le impostazioni salvate;
//! - `POST /platform/backup/esegui` → 202 `{nome}`; il backup gira in un task;
//! - `GET /platform/backup/file/{nome}` → il file, in streaming, come
//!   allegato;
//! - `DELETE /platform/backup/file/{nome}` → 204;
//! - `POST /platform/backup/file/{nome}/ripristina` `{tenant}` →
//!   `{tenant, nome, backup_di_sicurezza}`.
//!
//! Errori: 400 per un nome di file non valido (prima di toccare il disco),
//! 404 per un backup che non c'è, 409 «backup o ripristino già in corso»,
//! 422 per impostazioni non valide, tenant non valido o assente dal backup e
//! migrazioni sconosciute (con i nomi), 500 con il messaggio per un backup o
//! un ripristino non riuscito. La chiave di recupero non esce mai da qui.

use axum::body::Body;
use axum::extract::{Extension, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio_util::io::ReaderStream;

use crate::ClientAddr;
use crate::backup::settings::BackupSettings;
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::backup::{self as service, PlatformCtx};
use crate::tenant::AppState;

#[derive(Debug, Deserialize)]
struct RestoreInput {
    tenant: String,
}

/// Amministratore e IP della richiesta.
fn ctx(admin: PlatformAdminId, client: Extension<ClientAddr>) -> PlatformCtx {
    PlatformCtx {
        admin,
        ip: Some(client.0.0),
    }
}

async fn get_status(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::status(&state).await?).into_response())
}

async fn put_settings(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Json(input): Json<BackupSettings>,
) -> Result<Response, ServiceError> {
    service::save_settings(&state, &ctx(admin, client), input.clone()).await?;
    Ok(Json(input).into_response())
}

async fn run_now(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
) -> Result<Response, ServiceError> {
    let name = service::run_now(&state, &ctx(admin, client)).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "nome": name }))).into_response())
}

async fn download(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Option<Extension<ClientAddr>>,
    Path(name): Path<String>,
) -> Result<Response, ServiceError> {
    // Un `GET` passa anche senza `ClientAddr`: l'audit resta senza IP.
    let ctx = PlatformCtx {
        admin,
        ip: client.map(|client| client.0.0),
    };
    let found = service::download(&state, &ctx, &name).await?;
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

async fn delete_file(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Path(name): Path<String>,
) -> Result<Response, ServiceError> {
    service::delete(&state, &ctx(admin, client), &name).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn restore(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Path(name): Path<String>,
    Json(input): Json<RestoreInput>,
) -> Result<Response, ServiceError> {
    let done = service::restore_tenant(&state, &ctx(admin, client), &name, &input.tenant).await?;
    Ok(Json(done).into_response())
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/platform/backup", get(get_status))
        .route("/platform/backup/impostazioni", put(put_settings))
        .route("/platform/backup/esegui", post(run_now))
        .route(
            "/platform/backup/file/{nome}",
            get(download).delete(delete_file),
        )
        .route("/platform/backup/file/{nome}/ripristina", post(restore))
        .layer(axum::middleware::from_fn(
            crate::security::rest::require_client_addr,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::platform_auth::authenticate_platform_admin,
        ))
        .with_state(state)
}
