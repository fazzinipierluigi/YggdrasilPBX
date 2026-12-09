//! Login e logout del tenant e della piattaforma.
//!
//! Il corpo di ogni funzione delega a [`super::SessionBackend`]
//! (`yggdrasil-server`), che riusa la logica degli handler esistenti
//! (`login::create_tenant_session`, `platform_auth::create_platform_session`).
//! In caso di successo la risposta imposta il cookie e redirige: 303 per un
//! form inviato senza JavaScript, header `serverfnredirect` per il client.

use super::secret::SecretString;
use leptos::prelude::*;

/// Accesso di un utente del tenant `tenant`. Accesso dichiarato: pubblico.
#[server(prefix = "/api", endpoint = "tenant_login")]
pub async fn tenant_login(
    tenant: String,
    username: String,
    password: SecretString,
) -> Result<(), ServerFnError> {
    (super::backend::session_backend()?.tenant_login)(tenant, username, password.into_inner()).await
}

/// Chiude la sessione del tenant `tenant`. Accesso dichiarato: sessione di
/// quel tenant.
#[server(prefix = "/api", endpoint = "tenant_logout")]
pub async fn tenant_logout(tenant: String) -> Result<(), ServerFnError> {
    (super::backend::session_backend()?.tenant_logout)(tenant).await
}

/// Accesso di un amministratore della piattaforma. Accesso dichiarato:
/// pubblico.
#[server(prefix = "/api", endpoint = "platform_login")]
pub async fn platform_login(username: String, password: SecretString) -> Result<(), ServerFnError> {
    (super::backend::session_backend()?.platform_login)(username, password.into_inner()).await
}

/// Chiude la sessione della piattaforma. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_logout")]
pub async fn platform_logout() -> Result<(), ServerFnError> {
    (super::backend::session_backend()?.platform_logout)().await
}
