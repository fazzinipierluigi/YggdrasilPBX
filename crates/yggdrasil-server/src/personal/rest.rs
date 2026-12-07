//! Rotte REST dei contatti personali (spec §10). Contratto del Task 1: ogni
//! rotta è dichiarata come [`yggdrasil_acl::SelfRoute`] e risponde 501; gli
//! handler veri arrivano nel Task 3. Tutte dietro
//! [`crate::auth::authenticate_tenant_user`], senza `RequiredPermission`: il
//! proprietario è sempre l'utente della sessione (`TenantUser`), mai un
//! parametro.

use crate::tenant::AppState;
use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{get, post, put};

inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me",
        reason: "utente autenticato del tenant, solo sui propri dati: legge il proprio profilo, il proprio interno e le proprie scelte",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "PUT /{tenant}/me/settings",
        reason: "utente autenticato del tenant, solo sui propri dati: cambia le proprie scelte",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts",
        reason: "utente autenticato del tenant, solo sui propri dati: elenca i propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts",
        reason: "utente autenticato del tenant, solo sui propri dati: crea un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts/{id}",
        reason: "utente autenticato del tenant, solo sui propri dati: legge un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "PUT /{tenant}/me/contacts/{id}",
        reason: "utente autenticato del tenant, solo sui propri dati: modifica un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "DELETE /{tenant}/me/contacts/{id}",
        reason: "utente autenticato del tenant, solo sui propri dati: cancella un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts/delete",
        reason: "utente autenticato del tenant, solo sui propri dati: cancella più propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts/delete-all",
        reason: "utente autenticato del tenant, solo sui propri dati: cancella tutti i propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts/lookup",
        reason: "utente autenticato del tenant, solo sui propri dati: cerca un numero fra i propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts/export",
        reason: "utente autenticato del tenant, solo sui propri dati: esporta i propri contatti in CSV",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts/import",
        reason: "utente autenticato del tenant, solo sui propri dati: importa propri contatti da CSV",
    }
}

async fn not_implemented() -> StatusCode {
    StatusCode::NOT_IMPLEMENTED
}

pub fn router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/me", get(not_implemented))
        .route("/me/settings", put(not_implemented))
        .route("/me/contacts", get(not_implemented).post(not_implemented))
        .route(
            "/me/contacts/{id}",
            get(not_implemented)
                .put(not_implemented)
                .delete(not_implemented),
        )
        .route("/me/contacts/delete", post(not_implemented))
        .route("/me/contacts/delete-all", post(not_implemented))
        .route("/me/contacts/lookup", get(not_implemented))
        .route("/me/contacts/export", get(not_implemented))
        .route("/me/contacts/import", post(not_implemented));
    crate::mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}
