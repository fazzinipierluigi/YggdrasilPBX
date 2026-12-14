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
    fields_of, label_of, number_views, parse_form, patch_of, row, saved, service_error,
};
use crate::ui_manage::{TenantGuard, redirect_to, tenant_guard};
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::directory::store::load_directory_settings;
use yggdrasil_ui::server::{
    ContactDetail, ContactForm, ContactsView, DuplicateView, LookupOutcome, ManageError,
    ManageFuture, PersonalContactsBackend, PersonalExtensionView, PersonalMeView,
    PhoneDirectoryLastView, SavedContact,
};

pub const BACKEND: PersonalContactsBackend = PersonalContactsBackend {
    personal_me,
    personal_settings_save,
    personal_phone_directory_save,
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
    let TenantGuard {
        state,
        ctx,
        principal,
    } = tenant_guard(tenant, None).await?;
    Ok((state, ctx, principal.user_id))
}

/// Perché «Mostra i miei contatti sul telefono» non può valere (spec §15):
/// nessun interno legato, interno postazione, o tenant che non manda i
/// personali ai telefoni (rubrica spenta o elenco personale spento).
async fn phone_directory_unavailable(
    context: &TenantContext,
    me: &Me,
) -> Result<Option<&'static str>, ManageError> {
    let Some(extension) = &me.extension else {
        return Ok(Some("senza_interno"));
    };
    let hot_desk = find_extension(&context.db, &extension.number)
        .await
        .map_err(|_| unavailable())?
        .is_some_and(|extension| extension.hot_desk);
    if hot_desk {
        return Ok(Some("postazione"));
    }
    let settings = load_directory_settings(&context.db)
        .await
        .map_err(|_| unavailable())?;
    if !settings.enabled || !settings.personal {
        return Ok(Some("spenti"));
    }
    Ok(None)
}

fn unavailable() -> ManageError {
    tracing::error!("lettura della rubrica sui telefoni non riuscita");
    ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE)
}

async fn me_view(context: &TenantContext, me: Me) -> Result<PersonalMeView, ManageError> {
    let unavailable = phone_directory_unavailable(context, &me).await?;
    Ok(PersonalMeView {
        username: me.username,
        display_name: me.display_name,
        extension: me.extension.map(|extension| PersonalExtensionView {
            number: extension.number,
            display_name: extension.display_name,
        }),
        caller_name: me.settings.caller_name,
        phone_directory: me.settings.phone_directory,
        phone_directory_last: me.phone_directory_last.and_then(|last| {
            let at = mongodb::bson::DateTime::parse_rfc3339_str(&last.at).ok()?;
            Some(PhoneDirectoryLastView {
                at_unix: crate::ui_manage::unix_seconds(at),
                ip: last.ip,
            })
        }),
        phone_directory_unavailable: unavailable.map(str::to_string),
    })
}

/// L'utente della sessione, dopo un salvataggio o una lettura.
async fn me_of(
    state: &AppState,
    context: &TenantContext,
    owner: &str,
) -> Result<PersonalMeView, ManageError> {
    let me = service::me(state, context, owner)
        .await
        .map_err(service_error)?;
    me_view(context, me).await
}

fn personal_me(tenant: String) -> ManageFuture<PersonalMeView> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        me_of(&state, &context, &owner).await
    })
}

fn personal_settings_save(tenant: String, caller_name: bool) -> ManageFuture<PersonalMeView> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::settings_set(
            &state,
            &context,
            &owner,
            &owner,
            service::PersonalSettingsPatch {
                caller_name: Some(caller_name),
                phone_directory: None,
            },
        )
        .await
        .map_err(service_error)?;
        me_of(&state, &context, &owner).await
    })
}

/// «Mostra i miei contatti sul telefono»: il nome del chiamante resta.
/// Salvata anche quando non può valere (la pagina tiene lo Switch spento):
/// vale appena l'interno o il tenant lo permettono.
fn personal_phone_directory_save(
    tenant: String,
    phone_directory: bool,
) -> ManageFuture<PersonalMeView> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::settings_set(
            &state,
            &context,
            &owner,
            &owner,
            service::PersonalSettingsPatch {
                caller_name: None,
                phone_directory: Some(phone_directory),
            },
        )
        .await
        .map_err(service_error)?;
        me_of(&state, &context, &owner).await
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
            created_unix: crate::ui_manage::unix_seconds(contact.created_at),
            updated_unix: crate::ui_manage::unix_seconds(contact.updated_at),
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
            service::create(&state, &context, &owner, &owner, fields_of(form)).await
        } else {
            service::update(&state, &context, &owner, &owner, &id, patch_of(form)).await
        };
        result.map(saved).map_err(service_error)
    })
}

fn personal_contact_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::delete(&state, &context, &owner, &owner, &id)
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
        service::delete_many(&state, &context, &owner, &owner, &ids)
            .await
            .map_err(service_error)
    })
}

fn personal_contacts_delete_all(tenant: String) -> ManageFuture<u64> {
    Box::pin(async move {
        let (state, context, owner) = self_call(&tenant).await?;
        service::delete_all(&state, &context, &owner, &owner)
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
