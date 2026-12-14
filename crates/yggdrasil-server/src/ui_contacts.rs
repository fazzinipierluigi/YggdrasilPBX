//! Backend delle server function della rubrica
//! (`yggdrasil_ui::server::contacts`, Fase 3, pezzo 6): controllo d'accesso
//! sul tenant dell'argomento (modulo `Contacts`), poi lo stesso servizio
//! della REST ([`crate::services::contacts`]) con il livello vero di chi
//! chiede: sotto `Lettura` email e note non lasciano il servizio.
//!
//! Gli esiti del servizio diventano messaggi dell'elenco chiuso
//! (`MANAGE_MESSAGES`), mai il testo del dominio così com'è. L'importazione
//! e l'esportazione passano dalla REST (richiesta XHR e link del browser),
//! non da qui.

use crate::services::ServiceError;
use crate::services::contacts::{self as service, LookupResult, SettingsView};
use crate::ui_manage::{
    Entity, TenantGuard, fail, redirect_to, rejected_field, tenant_guard, with_status,
};
use mongodb::bson::DateTime;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::contacts::{
    CallerNameMode, Contact, ContactFields, ContactNumber, ContactPatch, ContactsSettings,
    NumberType, contact_label,
};
use yggdrasil_ui::contacts as texts;
use yggdrasil_ui::server::{
    self as ui, ContactDetail, ContactForm, ContactRow, ContactSettingsView, ContactsBackend,
    ContactsView, DuplicateView, LookupOutcome, LookupStatsView, ManageError, ManageFuture,
    NumberView, SavedContact, is_manage_message,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Contacts,
        level,
    }
}

pub const CONTACTS_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const CONTACTS_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const CONTACTS_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

pub const BACKEND: ContactsBackend = ContactsBackend {
    contacts_list,
    contact_get,
    contact_save,
    contact_delete,
    contacts_delete,
    contacts_settings,
    contacts_settings_save,
    contact_lookup,
};

/// Livello vero dell'utente sul modulo dei contatti (la guardia ha già
/// verificato almeno quello richiesto).
fn contacts_level(guard: &TenantGuard) -> Level {
    if guard.allowed(CONTACTS_SCRITTURA) {
        Level::Scrittura
    } else if guard.allowed(CONTACTS_LETTURA) {
        Level::Lettura
    } else {
        Level::Elenco
    }
}

/// Errore di un servizio della rubrica: il testo del dominio passa solo se
/// è uno dei testi condivisi (citano il campo, mai il valore).
pub(crate) fn service_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, message } | ServiceError::TooLarge { field, message } => {
            if is_manage_message(&message) {
                with_status(
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                    ManageError::at(field, &message),
                )
            } else {
                tracing::info!("valore non valido nel campo {field}");
                with_status(
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                    ManageError::at(field, ui::INVALID_VALUE),
                )
            }
        }
        other => fail(other, Entity::Settings),
    }
}

pub(crate) fn unix(at: DateTime) -> i64 {
    at.timestamp_millis().div_euclid(1000)
}

pub(crate) fn number_views(contact: &Contact) -> Vec<NumberView> {
    contact
        .numbers
        .iter()
        .filter_map(|number| {
            Some(NumberView {
                r#type: ui_type(number.r#type)?,
                number: number.number.clone(),
            })
        })
        .collect()
}

fn ui_type(kind: NumberType) -> Option<texts::NumberType> {
    texts::NumberType::from_value(match kind {
        NumberType::Ufficio => "ufficio",
        NumberType::Cellulare => "cellulare",
        NumberType::Casa => "casa",
        NumberType::Fax => "fax",
        NumberType::Altro => "altro",
    })
}

fn domain_type(kind: texts::NumberType) -> NumberType {
    match kind {
        texts::NumberType::Ufficio => NumberType::Ufficio,
        texts::NumberType::Cellulare => NumberType::Cellulare,
        texts::NumberType::Casa => NumberType::Casa,
        texts::NumberType::Fax => NumberType::Fax,
        texts::NumberType::Altro => NumberType::Altro,
    }
}

pub(crate) fn label_of(contact: &Contact) -> String {
    contact_label(&contact.fields())
}

pub(crate) fn row(contact: Contact) -> ContactRow {
    ContactRow {
        id: contact.id.to_hex(),
        label: label_of(&contact),
        numbers: number_views(&contact),
        first_name: contact.first_name,
        last_name: contact.last_name,
        company: contact.company,
        email: contact.email,
    }
}

pub(crate) fn parse_form(payload: &str) -> Result<ContactForm, ManageError> {
    serde_json::from_str(payload)
        .map_err(|_| rejected_field("payload", texts::INVALID_FORM_PAYLOAD))
}

pub(crate) fn fields_of(form: ContactForm) -> ContactFields {
    ContactFields {
        first_name: form.first_name,
        last_name: form.last_name,
        company: form.company,
        email: form.email,
        notes: form.notes,
        numbers: form
            .numbers
            .into_iter()
            .map(|number| ContactNumber {
                r#type: domain_type(number.r#type),
                number: number.number,
            })
            .collect(),
    }
}

pub(crate) fn patch_of(form: ContactForm) -> ContactPatch {
    let fields = fields_of(form);
    ContactPatch {
        first_name: Some(fields.first_name),
        last_name: Some(fields.last_name),
        company: Some(fields.company),
        email: Some(fields.email),
        notes: Some(fields.notes),
        numbers: Some(fields.numbers),
    }
}

pub(crate) fn saved(result: service::Saved) -> SavedContact {
    SavedContact {
        id: result.contact.id.to_hex(),
        duplicates: result
            .duplicates
            .into_iter()
            .map(|other| DuplicateView {
                id: other.id.to_hex(),
                label: other.label,
            })
            .collect(),
    }
}

fn contacts_list(tenant: String, q: String, page: u64) -> ManageFuture<ContactsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONTACTS_ELENCO)).await?;
        let level = contacts_level(&guard);
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let found = service::list(&state, &context, level, &q, page)
            .await
            .map_err(service_error)?;
        Ok(ContactsView {
            rows: found.items.into_iter().map(row).collect(),
            total: found.total,
            page: found.page,
            page_size: found.page_size,
            details_visible: level >= Level::Lettura,
        })
    })
}

fn contact_get(tenant: String, id: String) -> ManageFuture<ContactDetail> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONTACTS_LETTURA)).await?;
        let level = contacts_level(&guard);
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let contact = service::get(&state, &context, level, &id)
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

fn contact_save(tenant: String, id: String, payload: String) -> ManageFuture<SavedContact> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONTACTS_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let form = parse_form(&payload)?;
        let result = if id.trim().is_empty() {
            service::create(&state, &context, &user, fields_of(form)).await
        } else {
            service::update(&state, &context, &user, &id, patch_of(form)).await
        };
        result.map(saved).map_err(service_error)
    })
}

fn contact_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONTACTS_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        service::delete(&state, &context, &user, &id)
            .await
            .map_err(service_error)?;
        redirect_to(&format!(
            "/{}/admin/contacts?esito=cancellato",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn contacts_delete(tenant: String, ids: String) -> ManageFuture<u64> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONTACTS_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let ids: Vec<String> = ids
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect();
        service::delete_many(&state, &context, &user, &ids)
            .await
            .map_err(service_error)
    })
}

fn settings_view(view: SettingsView) -> ContactSettingsView {
    ContactSettingsView {
        caller_name: match view.caller_name {
            CallerNameMode::Sempre => texts::CallerNameMode::Sempre,
            CallerNameMode::SeManca => texts::CallerNameMode::SeManca,
            CallerNameMode::Mai => texts::CallerNameMode::Mai,
        },
        lookup: LookupStatsView {
            active: view.lookup.active,
            hits: view.lookup.hits,
            misses: view.lookup.misses,
            refused: view.lookup.refused,
            errors: view.lookup.errors,
            last_hit: view.lookup.last_hit,
        },
    }
}

fn contacts_settings(tenant: String) -> ManageFuture<ContactSettingsView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONTACTS_LETTURA)).await?;
        service::settings_get(&state, &context)
            .await
            .map(settings_view)
            .map_err(service_error)
    })
}

fn contacts_settings_save(
    tenant: String,
    caller_name: String,
) -> ManageFuture<ContactSettingsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONTACTS_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let mode = texts::CallerNameMode::from_value(&caller_name)
            .ok_or_else(|| rejected_field("caller_name", texts::INVALID_CALLER_NAME))?;
        let settings = ContactsSettings {
            caller_name: match mode {
                texts::CallerNameMode::Sempre => CallerNameMode::Sempre,
                texts::CallerNameMode::SeManca => CallerNameMode::SeManca,
                texts::CallerNameMode::Mai => CallerNameMode::Mai,
            },
        };
        service::settings_set(&state, &context, &user, settings)
            .await
            .map(settings_view)
            .map_err(service_error)
    })
}

fn contact_lookup(tenant: String, number: String) -> ManageFuture<LookupOutcome> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONTACTS_ELENCO)).await?;
        let LookupResult {
            keys,
            matched,
            name,
        } = service::lookup(&state, &context, number.trim())
            .await
            .map_err(service_error)?;
        Ok(LookupOutcome {
            keys,
            matched: matched.map(|found| DuplicateView {
                id: found.id.to_hex(),
                label: found.label,
            }),
            name,
        })
    })
}

// Accessi dichiarati della pagina e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "ui.contacts", route: "GET /{tenant}/admin/contacts" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "ui.contact_new", route: "GET /{tenant}/admin/contacts/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "ui.contact_detail", route: "GET /{tenant}/admin/contacts/{id}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "ui.manage.contacts_list", route: "POST /api/contacts_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "ui.manage.contact_get", route: "POST /api/contact_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "ui.manage.contact_save", route: "POST /api/contact_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "ui.manage.contact_delete", route: "POST /api/contact_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "ui.manage.contacts_delete", route: "POST /api/contacts_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "ui.manage.contacts_settings", route: "POST /api/contacts_settings" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "ui.manage.contacts_settings_save", route: "POST /api/contacts_settings_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "ui.manage.contact_lookup", route: "POST /api/contact_lookup" }
}
