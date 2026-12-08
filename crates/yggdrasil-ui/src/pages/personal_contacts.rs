//! Pagine dei contatti personali dell'utente (`/{t}/admin/me/contacts`, Fase 3,
//! pezzo 7), aperte a ogni sessione del tenant (accesso `TenantSelf`):
//! - **I miei contatti**: la scheda «Il tuo interno» con l'interruttore del
//!   nome del chiamante, la nota sulla riservatezza e due schede,
//!   «Contatti» (ricerca, Data Grid, selezione multipla, «Cancella tutti i
//!   miei contatti», prova di un numero) e «Importa ed esporta»;
//! - **Nuovo contatto** e **modifica**: lo stesso modulo della rubrica
//!   condivisa, con le server function personali.
//!
//! Nessuna server function riceve un proprietario: l'utente è quello della
//! sessione. I componenti sono quelli della rubrica condivisa
//! ([`crate::pages::contacts`]) con [`Scope::Personal`].

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::switch::Switch;
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::pages::contacts::{
    ContactFormView, ContactsTab, ImportExportTab, LookupTest, Scope, contacts_notice,
};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    ErrorAlert, Loading, NewButton, NoScriptNotice, SectionCard, Toast, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::personal_contacts::{self as texts};
use crate::server::{
    ManageError, PersonalMeView, PersonalPhoneDirectorySave, PersonalSettingsSave,
    personal_contact_get, personal_me,
};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

/// Schede della pagina: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 2] = [
    ("contatti", texts::TAB_CONTACTS),
    ("importa", texts::TAB_IMPORT_EXPORT),
];

/// La scheda dall'URL (`?scheda=…`); la prima se manca o non è nota.
pub fn tab_of(value: Option<String>) -> &'static str {
    value
        .and_then(|value| {
            TABS.iter()
                .find(|(tab, _)| *tab == value)
                .map(|(tab, _)| *tab)
        })
        .unwrap_or(TABS[0].0)
}

/// Pagina «I miei contatti».
#[component]
pub fn PersonalContactsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = contacts_notice(query.get("esito"));
    let tab = tab_of(query.get("scheda"));
    let initial_q = query.get("q").unwrap_or_default();
    let initial_page = query
        .get("pagina")
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(0, |page| page.saturating_sub(1));
    let search = RwSignal::new(initial_q.clone());
    let me = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| personal_me(tenant.clone()))
    };
    let actions = Some(
        view! { <NewButton href=Scope::Personal.new_path(&tenant) label=texts::NEW_CONTACT /> }
            .into_any(),
    );
    let body_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader
                    title=texts::PAGE_TITLE
                    description=texts::PAGE_DESCRIPTION
                    actions=actions
                />
                {notice.map(|message| view! { <Toast message=message /> })}
                <NoScriptNotice />
                <Alert attr:role="note" attr:data-name="PrivacyNote">
                    <AlertDescription>{texts::PRIVACY_NOTE}</AlertDescription>
                </Alert>
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, initial_q) = (body_tenant.clone(), initial_q.clone());
                        Suspend::new(async move {
                            match me.await {
                                Ok(me) => {
                                    view! {
                                        <MeCard me=me.clone() tenant=tenant.clone() />
                                        <PhoneDirectoryCard me=me tenant=tenant.clone() />
                                        <PersonalTabs
                                            tab=tab
                                            tenant=tenant
                                            initial_q=initial_q
                                            initial_page=initial_page
                                            search=search
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! { <ErrorAlert error=error tenant=tenant /> }.into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// «Il tuo interno»: numero e nome dell'interno collegato e l'interruttore
/// «Usa i miei contatti per il nome del chiamante» (spento e spiegato se non
/// c'è un interno).
#[component]
fn MeCard(me: PersonalMeView, tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let has_extension = me.extension.is_some();
    let caller_name = RwSignal::new(me.caller_name);
    let save = ServerAction::<PersonalSettingsSave>::new();
    let toast = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if let Some(result) = save.value().get() {
            toast.set(Some(match result {
                Ok(_) => texts::CALLER_NAME_SAVED.to_string(),
                Err(error) => error.sanitized().message,
            }));
        }
    });
    let toggle = move |_| {
        if !has_extension || !hydrated.get_untracked() {
            return;
        }
        caller_name.update(|value| *value = !*value);
        save.dispatch(PersonalSettingsSave {
            tenant: tenant.clone(),
            caller_name: caller_name.get_untracked(),
        });
    };
    let extension = match me.extension.clone() {
        Some(extension) => view! {
            <p class="flex flex-wrap items-center gap-2 text-sm" data-name="YourExtension">
                <Badge variant=BadgeVariant::Outline>
                    {texts::EXTENSION_NUMBER}" "{extension.number}
                </Badge>
                <span class="font-medium">{extension.display_name}</span>
            </p>
        }
        .into_any(),
        None => view! {
            <p class="text-sm text-muted-foreground" data-name="NoExtension">
                {texts::NO_EXTENSION}
            </p>
        }
        .into_any(),
    };
    let switch = if has_extension {
        view! {
            <Switch
                id="personal-caller-name"
                checked=me.caller_name
                aria_label=texts::CALLER_NAME_SWITCH
            />
        }
        .into_any()
    } else {
        view! {
            <Switch
                id="personal-caller-name"
                checked=me.caller_name
                aria_label=texts::CALLER_NAME_SWITCH
                attr:disabled=true
            />
        }
        .into_any()
    };
    let help = if has_extension {
        texts::CALLER_NAME_HELP
    } else {
        texts::CALLER_NAME_NO_EXTENSION
    };
    view! {
        <SectionCard title=texts::YOUR_EXTENSION class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-4" data-name="MeCard">
                {move || toast.get().map(|message| view! { <Toast message=message /> })}
                {extension}
                <div class="flex items-start gap-3">
                    <span class="flex pt-0.5" on:click=toggle>
                        {switch}
                    </span>
                    <div class="flex flex-col gap-1">
                        <label for="personal-caller-name" class="text-sm font-medium">
                            {texts::CALLER_NAME_SWITCH}
                        </label>
                        <p class="text-xs text-muted-foreground">{help}</p>
                    </div>
                </div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// «Mostra i miei contatti sul telefono» (Fase 3, pezzo 8): lo Switch con
/// il testo della spec §8.2, disattivato e spiegato se la scelta non può
/// valere, e l'ultimo scaricamento dei propri contatti (§8.6).
#[component]
fn PhoneDirectoryCard(me: PersonalMeView, tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let available = me.phone_directory_unavailable.is_none();
    let chosen = RwSignal::new(me.phone_directory);
    let save = ServerAction::<PersonalPhoneDirectorySave>::new();
    let toast = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if let Some(result) = save.value().get() {
            toast.set(Some(match result {
                Ok(_) => texts::PHONE_DIRECTORY_SAVED.to_string(),
                Err(error) => error.sanitized().message,
            }));
        }
    });
    let toggle = move |_| {
        if !available || !hydrated.get_untracked() {
            return;
        }
        chosen.update(|value| *value = !*value);
        save.dispatch(PersonalPhoneDirectorySave {
            tenant: tenant.clone(),
            phone_directory: chosen.get_untracked(),
        });
    };
    let switch = if available {
        view! {
            <Switch
                id="personal-phone-directory"
                checked=me.phone_directory
                aria_label=texts::PHONE_DIRECTORY_SWITCH
            />
        }
        .into_any()
    } else {
        view! {
            <Switch
                id="personal-phone-directory"
                checked=me.phone_directory
                aria_label=texts::PHONE_DIRECTORY_SWITCH
                attr:disabled=true
            />
        }
        .into_any()
    };
    let reason = me.phone_directory_unavailable.as_deref().map(|reason| {
        view! {
            <div class="flex flex-wrap items-center gap-2" data-name="PhoneDirectoryUnavailable">
                <Badge variant=BadgeVariant::Secondary>{texts::PHONE_DIRECTORY_UNAVAILABLE}</Badge>
                <span class="text-xs text-muted-foreground">
                    {texts::phone_directory_reason(reason)}
                </span>
            </div>
        }
    });
    let last = match &me.phone_directory_last {
        Some(last) => texts::phone_directory_last_text(&format_restart(last.at_unix), &last.ip),
        None => texts::PHONE_DIRECTORY_NEVER.to_string(),
    };
    view! {
        <SectionCard title=texts::PHONE_DIRECTORY_TITLE class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="PhoneDirectoryCard">
                {move || toast.get().map(|message| view! { <Toast message=message /> })}
                <div class="flex items-start gap-3">
                    <span class="flex pt-0.5" on:click=toggle>
                        {switch}
                    </span>
                    <div class="flex min-w-0 flex-col gap-1">
                        <label for="personal-phone-directory" class="text-sm font-medium">
                            {texts::PHONE_DIRECTORY_SWITCH}
                        </label>
                        <p class="text-xs text-muted-foreground">{texts::PHONE_DIRECTORY_HELP}</p>
                    </div>
                </div>
                {reason}
                <p class="text-sm" data-name="PhoneDirectoryLast">{last}</p>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Le due schede della pagina.
#[component]
fn PersonalTabs(
    tab: &'static str,
    tenant: String,
    initial_q: String,
    initial_page: u64,
    search: RwSignal<String>,
) -> impl IntoView {
    let import_tenant = tenant.clone();
    let lookup_tenant = tenant.clone();
    view! {
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="contatti" class="w-full">
                <div class="flex w-full min-w-0 flex-col gap-3">
                    <ContactsTab
                        tenant=tenant
                        can_write=true
                        initial_q=initial_q
                        initial_page=initial_page
                        search=search
                        scope=Scope::Personal
                    />
                    <LookupTest tenant=lookup_tenant scope=Scope::Personal />
                </div>
            </TabsContent>
            <TabsContent value="importa" class="w-full">
                <ImportExportTab
                    tenant=import_tenant
                    can_write=true
                    search=search
                    scope=Scope::Personal
                />
            </TabsContent>
        </Tabs>
    }
    .into_any()
}

/// «Nuovo contatto personale».
#[component]
pub fn PersonalContactNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <ContactFormView tenant=tenant detail=None scope=Scope::Personal />
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Pagina di un contatto personale. Un id altrui o inesistente dà lo stesso
/// errore «non trovato».
#[component]
pub fn PersonalContactDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let id = path_param("id");
    let data = {
        let (tenant, id) = (tenant.clone(), id.clone());
        Resource::new(
            || (),
            move |_| personal_contact_get(tenant.clone(), id.clone()),
        )
    };
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(detail) => {
                                    view! {
                                        <ContactFormView
                                            tenant=tenant
                                            detail=Some((detail, true))
                                            scope=Scope::Personal
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => personal_error(error, tenant),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

fn personal_error(error: ManageError, tenant: String) -> AnyView {
    view! {
        <PageHeader title=crate::contacts::EDIT_CONTACT />
        <ErrorAlert error=error tenant=tenant />
    }
    .into_any()
}
