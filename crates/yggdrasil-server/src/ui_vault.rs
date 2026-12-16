//! Backend delle server function del portafoglio credenziali
//! (`yggdrasil_ui::server::vault`, Fase 5, pezzo 1), per il pannello web e la
//! TUI.
//!
//! Le regole (spec §7-§9) stanno solo in `services::vault`: qui la guardia di
//! rotta (`Vault` del tenant: il servizio non controlla il modulo), chi
//! agisce (`Actor::tenant` dai ruoli assegnati, mai il breakglass), la
//! conversione dei campi e le viste.
//!
//! Il valore di un segreto non torna mai al browser dopo la scrittura:
//! nessuna server function chiama `Vault::resolve` e nessuna vista ha un
//! campo per il valore. Verso il browser vanno solo i messaggi dell'elenco
//! chiuso (`yggdrasil_ui::vault`), mai il testo del servizio.

use crate::services::ServiceError;
use crate::services::page::PageRequest;
use crate::services::vault::{
    self, NewVaultSecret, VaultSecretDetail, VaultSecretPatch, VaultSecretView,
};
use crate::ui_manage::{TenantGuard, fail_as, non_empty, tenant_guard, unix_seconds};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ui::server::{
    INVALID_VALUE, ManageError, ManageFuture, NewSecretInput, SERVICE_UNAVAILABLE,
    SecretDetailView, SecretRow, SecretUpdateInput, SecretUsage, VaultBackend, VaultPage,
};
use yggdrasil_ui::vault as texts;
use yggdrasil_vault::SecretKind;
use zeroize::Zeroizing;

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Vault,
        level,
    }
}

pub const VAULT_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const VAULT_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const VAULT_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Voci per pagina dell'elenco.
const PAGE_LIMIT: u32 = 50;

pub const BACKEND: VaultBackend = VaultBackend {
    ui_vault_list,
    ui_vault_get,
    ui_vault_create,
    ui_vault_update,
    ui_vault_set_value,
    ui_vault_delete,
};

// -------------------------------------------------------------- errori ----

/// Il messaggio del servizio per un segreto in uso, «La credenziale è usata
/// da: <elenco>.», diventa il testo con i nomi come parametri se tutti
/// ammessi; altrimenti (nomi con spazi) il testo senza elenco.
pub(crate) fn in_use_error(message: &str) -> ManageError {
    let names: Vec<&str> = message
        .strip_prefix("La credenziale è usata da: ")
        .and_then(|rest| rest.strip_suffix('.'))
        .map(|list| list.split(", ").collect())
        .unwrap_or_default();
    if names.is_empty() {
        return ManageError::general(texts::IN_USE);
    }
    let error = ManageError::with_params(None, texts::IN_USE_TEMPLATE, &names);
    // Un nome non ammesso come parametro dà il messaggio generico di
    // `with_params`: qui il testo nostro senza elenco.
    if error.message == SERVICE_UNAVAILABLE {
        ManageError::general(texts::IN_USE)
    } else {
        error
    }
}

/// Messaggio dell'elenco chiuso (con il campo) per un esito del servizio del
/// portafoglio: mai il testo del dominio.
pub(crate) fn vault_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } => match field {
            "name" => ManageError::at("name", texts::INVALID_NAME),
            "description" => ManageError::at("description", texts::INVALID_DESCRIPTION),
            "username" => ManageError::at("username", texts::INVALID_USERNAME),
            "value" => ManageError::at("value", texts::INVALID_VALUE),
            "kind" => ManageError::at("kind", texts::INVALID_KIND),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::NotFound => ManageError::general(texts::NOT_FOUND),
        ServiceError::Conflict { field: "name", .. } => {
            ManageError::at("name", texts::DUPLICATE_NAME)
        }
        ServiceError::LimitReached { .. } => ManageError::general(texts::LIMIT_REACHED),
        ServiceError::VaultUnavailable => ManageError::general(texts::VAULT_UNAVAILABLE),
        ServiceError::SecretInUse { message } => in_use_error(&message),
        ServiceError::Forbidden => ManageError::general(yggdrasil_ui::users::FORBIDDEN),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// [`vault_error`] con lo stato HTTP sulla risposta.
fn fail(error: ServiceError) -> ManageError {
    fail_as(error, vault_error)
}

// --------------------------------------------------------------- viste ----

/// Riga di un segreto: mai il valore.
fn row_of(view: &VaultSecretView, decryptable: bool) -> SecretRow {
    SecretRow {
        id: view.id.clone(),
        name: view.name.clone(),
        description: view.description.clone(),
        kind: view.kind.as_str().to_string(),
        username: view.username.clone(),
        value_set: view.value_set,
        value_hint: view.value_hint.clone(),
        value_updated_at: unix_seconds(view.value_updated_at),
        created_at: unix_seconds(view.created_at),
        updated_at: unix_seconds(view.updated_at),
        decryptable,
    }
}

/// Il tipo del campo `kind`: uno sconosciuto è un errore sul campo.
fn parse_kind(kind: &str) -> Result<SecretKind, ManageError> {
    SecretKind::parse(kind.trim()).ok_or_else(|| {
        crate::ui_manage::with_status(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            ManageError::at("kind", texts::INVALID_KIND),
        )
    })
}

fn detail_view(detail: VaultSecretDetail, can_write: bool) -> SecretDetailView {
    SecretDetailView {
        row: row_of(&detail.view, detail.decryptable),
        used_by: detail
            .used_by
            .into_iter()
            .map(|reference| SecretUsage {
                kind: reference.kind.to_string(),
                name: reference.name,
            })
            .collect(),
        can_write,
    }
}

// ----------------------------------------------------------- funzioni ----

fn ui_vault_list(tenant: String, after: String) -> ManageFuture<VaultPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VAULT_ELENCO)).await?;
        let can_write = guard.allowed(VAULT_SCRITTURA);
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let page = vault::list(
            &state,
            &context,
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(&after),
            },
            None,
            None,
        )
        .await
        .map_err(fail)?;
        // «Decifrabile» si calcola qui, solo sul tenant: il servizio lo dà nel
        // dettaglio. Un segreto sparito nel frattempo vale come non
        // decifrabile.
        let mut items = Vec::with_capacity(page.items.len());
        for view in &page.items {
            let decryptable = vault::get(&state, &context, &view.id)
                .await
                .is_ok_and(|detail| detail.decryptable);
            items.push(row_of(view, decryptable));
        }
        let undecryptable = items.iter().any(|row| !row.decryptable);
        Ok(VaultPage {
            items,
            next_after: page.next_after,
            can_write,
            undecryptable,
        })
    })
}

fn ui_vault_get(tenant: String, id: String) -> ManageFuture<SecretDetailView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VAULT_LETTURA)).await?;
        let can_write = guard.allowed(VAULT_SCRITTURA);
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let detail = vault::get(&state, &context, &id).await.map_err(fail)?;
        Ok(detail_view(detail, can_write))
    })
}

fn ui_vault_create(tenant: String, input: NewSecretInput) -> ManageFuture<SecretRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VAULT_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let new = NewVaultSecret {
            name: input.name,
            description: input.description,
            kind: parse_kind(&input.kind)?,
            username: non_empty(&input.username),
            value: Zeroizing::new(input.value),
        };
        let created = vault::create(&state, &context, &actor, new)
            .await
            .map_err(fail)?;
        Ok(row_of(&created, true))
    })
}

fn ui_vault_update(
    tenant: String,
    id: String,
    input: SecretUpdateInput,
) -> ManageFuture<SecretRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VAULT_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let patch = VaultSecretPatch {
            name: Some(input.name),
            description: Some(input.description),
            username: Some(input.username),
        };
        let updated = vault::update(&state, &context, &actor, &id, patch)
            .await
            .map_err(fail)?;
        let decryptable = vault::get(&state, &context, &updated.id)
            .await
            .is_ok_and(|detail| detail.decryptable);
        Ok(row_of(&updated, decryptable))
    })
}

fn ui_vault_set_value(tenant: String, id: String, value: String) -> ManageFuture<SecretRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VAULT_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let updated = vault::set_value(&state, &context, &actor, &id, Zeroizing::new(value))
            .await
            .map_err(fail)?;
        Ok(row_of(&updated, true))
    })
}

fn ui_vault_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(VAULT_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        vault::delete(&state, &context, &actor, &id)
            .await
            .map_err(fail)
    })
}

// Accesso dichiarato della pagina qui sopra (le server function sono
// dichiarate con `UI_SERVER_FNS`).
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Vault, level: Level::Elenco, operation: "ui.vault", route: "GET /{tenant}/admin/vault" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_use_message_keeps_safe_names_only() {
        let error = in_use_error("La credenziale è usata da: Notifica, Backup.");
        assert_eq!(
            error.message,
            "La credenziale è usata da: Notifica, Backup."
        );
        // Nomi con spazi: il testo senza elenco.
        assert_eq!(
            in_use_error("La credenziale è usata da: Notifica CRM.").message,
            texts::IN_USE
        );
        // Un messaggio che non ha la forma attesa non esce.
        assert_eq!(in_use_error("altro").message, texts::IN_USE);
    }

    #[test]
    fn domain_text_never_reaches_the_browser() {
        let error = vault_error(ServiceError::invalid("value", "contiene il valore segreto"));
        assert_eq!(error.message, texts::INVALID_VALUE);
        assert_eq!(error.field.as_deref(), Some("value"));
        let error = vault_error(ServiceError::Internal);
        assert_eq!(error.message, SERVICE_UNAVAILABLE);
    }
}
