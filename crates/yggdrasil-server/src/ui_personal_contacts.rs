//! Backend delle server function dei contatti personali
//! (`yggdrasil_ui::server::personal_contacts`, Fase 3, pezzo 7).
//!
//! Accesso `TenantSelf`: ogni utente del tenant, qualunque ruolo abbia, e
//! solo sui propri dati. Il proprietario viene da
//! [`crate::ui_auth::require_tenant_self`] (l'utente della sessione), mai da
//! un argomento: nessuna funzione qui ne accetta uno. Gli esiti del servizio
//! diventano messaggi dell'elenco chiuso (`MANAGE_MESSAGES`); un id altrui
//! risponde come uno inesistente. L'importazione e l'esportazione passano
//! dalla REST (`/{t}/me/contacts/import` e `/export`), non da qui.

use crate::services::personal_contacts::{self as service, Me};
use crate::tenant::{AppState, TenantContext};
use crate::ui_contacts::{
    fields_of, label_of, number_views, parse_form, patch_of, row, saved, service_error, unix,
};
use crate::ui_manage::redirect_to;
use yggdrasil_telephony::contacts::PersonalSettings;
use yggdrasil_ui::server::{
    ContactDetail, ContactForm, ContactsView, DuplicateView, LookupOutcome, ManageError,
    ManageFuture, PersonalContactsBackend, PersonalExtensionView, PersonalMeView, SavedContact,
};

pub const BACKEND: PersonalContactsBackend = PersonalContactsBackend {
    personal_me,
    personal_settings_save,
    personal_contacts_list,
    personal_contact_get,
    personal_contact_save,
    personal_contact_delete,
    personal_contacts_delete,
    personal_contacts_delete_all,
    personal_contact_lookup,
};

/// Stato dell'app, contesto del tenant e id dell'utente della sessione
/// (l'unico proprietario ammesso).
async fn self_call(tenant: &str) -> Result<(AppState, TenantContext, String), ManageError> {
    crate::ui_auth::require_tenant_self(tenant)
        .await
        .map_err(ManageError::from)
}

fn me_view(me: Me) -> PersonalMeView {
    PersonalMeView {
        username: me.username,
        display_name: me.display_name,
        extension: me.extension.map(|extension| PersonalExtensionView {
            number: extension.number,
            display_name: extension.display_name,
        }),
        caller_name: me.settings.caller_name,
    }
}

fn personal_me(tenant: String) -> ManageFuture<PersonalMeView> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::me(&state, &context, &owner)
            .await
            .map(me_view)
            .map_err(service_error)
    })
}

fn personal_settings_save(tenant: String, caller_name: bool) -> ManageFuture<PersonalMeView> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::settings_set(
            &state,
            &context,
            &owner,
            PersonalSettings {
                caller_name,
                ..PersonalSettings::default()
            },
        )
        .await
        .map_err(service_error)?;
        service::me(&state, &context, &owner)
            .await
            .map(me_view)
            .map_err(service_error)
    })
}

fn personal_contacts_list(tenant: String, q: String, page: u64) -> ManageFuture<ContactsView> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        let found = service::list(&state, &context, &owner, &q, page)
            .await
            .map_err(service_error)?;
        Ok(ContactsView {
            rows: found.items.into_iter().map(row).collect(),
            total: found.total,
            page: found.page,
            page_size: found.page_size,
            details_visible: true,
        })
    })
}

fn personal_contact_get(tenant: String, id: String) -> ManageFuture<ContactDetail> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        let contact = service::get(&state, &context, &owner, &id)
            .await
            .map_err(service_error)?;
        Ok(ContactDetail {
            id: contact.id.to_hex(),
            label: label_of(&contact),
            created_unix: unix(contact.created_at),
            updated_unix: unix(contact.updated_at),
            form: ContactForm {
                first_name: contact.first_name.clone(),
                last_name: contact.last_name.clone(),
                company: contact.company.clone(),
                email: contact.email.clone(),
                notes: contact.notes.clone(),
                numbers: number_views(&contact),
            },
        })
    })
}

fn personal_contact_save(
    tenant: String,
    id: String,
    payload: String,
) -> ManageFuture<SavedContact> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        let form = parse_form(&payload)?;
        let result = if id.trim().is_empty() {
            service::create(&state, &context, &owner, fields_of(form)).await
        } else {
            service::update(&state, &context, &owner, &id, patch_of(form)).await
        };
        result.map(saved).map_err(service_error)
    })
}

fn personal_contact_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::delete(&state, &context, &owner, &id)
            .await
            .map_err(service_error)?;
        redirect_to(&format!(
            "/{}/admin/me/contacts?esito=cancellato",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn personal_contacts_delete(tenant: String, ids: String) -> ManageFuture<u64> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        let ids: Vec<String> = ids
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect();
        service::delete_many(&state, &context, &owner, &ids)
            .await
            .map_err(service_error)
    })
}

fn personal_contacts_delete_all(tenant: String) -> ManageFuture<u64> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::delete_all(&state, &context, &owner)
            .await
            .map_err(service_error)
    })
}

fn personal_contact_lookup(tenant: String, number: String) -> ManageFuture<LookupOutcome> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        let found = service::lookup(&state, &context, &owner, number.trim())
            .await
            .map_err(service_error)?;
        Ok(LookupOutcome {
            keys: found.keys,
            matched: found.matched.map(|found| DuplicateView {
                id: found.id.to_hex(),
                label: found.label,
            }),
            name: found.name,
        })
    })
}
