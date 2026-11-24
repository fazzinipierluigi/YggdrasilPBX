//! Gruppi di paging del tenant: elenco, creazione e modifica (numero,
//! membri, modalità, risposta automatica, durata, classi autorizzate).

use crate::call_apps::{
    AUTO_ANSWERS, CALL_APP_NAME_HINT, PAGE_DEFAULT_SECONDS, PAGE_MODES, PAGING_CLASSES_DESCRIPTION,
    PAGING_DELETE_DESCRIPTION, PAGING_DESCRIPTION, PAGING_MEMBERS_DESCRIPTION, PAGING_NUMBER_HINT,
    PAGING_SECONDS_HINT, PAGING_SKIP_BUSY_HINT, QUEUE_AGENTS_TEXT_HINT, auto_answer_label,
    page_form_errors, page_mode_label,
};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::destination::{ChoiceField, NumberInput, TextInput, ToggleField};
use crate::pages::ivrs::CallAppGrid;
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, Loading, NewButton,
    NoScriptNotice, SectionCard, Sort, SuccessNotice, field_error, general_error,
    notice_identifier, use_hydrated,
};
use crate::pages::queues::{MEMBER_MISSING, NumberPicker, PickerTexts};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ManageError, MemberOption, PageGroupChoices, PageGroupDelete, PageGroupForm,
    PageGroupSave, current_permissions, page_group_get, page_group_options, page_groups_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

const FORM: &str = "page-group-form";
const FIELDS: &[&str] = &[
    "name",
    "number",
    "members",
    "max_seconds",
    "allowed_classes",
];

const MEMBERS_TEXTS: PickerTexts = PickerTexts {
    legend: "Membri",
    description: PAGING_MEMBERS_DESCRIPTION,
    search: "Cerca fra gli interni",
    empty: "Non ci sono interni da aggiungere: ",
    empty_link: "crea prima gli interni",
    empty_section: "extensions",
    missing: MEMBER_MISSING,
    none: "Nessun membro scelto",
    one: "1 membro scelto",
    many: "membri scelti",
};

const CLASSES_TEXTS: PickerTexts = PickerTexts {
    legend: "Classi autorizzate a chiamare",
    description: PAGING_CLASSES_DESCRIPTION,
    search: "Cerca fra le classi",
    empty: "Non ci sono classi di servizio: ",
    empty_link: "creane una",
    empty_section: "classes",
    missing: "classe inesistente",
    none: "Tutti gli interni",
    one: "1 classe scelta",
    many: "classi scelte",
};

/// Elenco (`Paging: Elenco`).
#[component]
pub fn PagingPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().paging >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| page_groups_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/paging/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo gruppo" /> }.into_any());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="Paging" description=PAGING_DESCRIPTION actions=actions />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Gruppo {name} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! {
                                <CallAppGrid rows=rows search=search sort=sort tenant=tenant section="paging" label="Gruppi di paging" singular="gruppo" plural="gruppi" empty_title="Nessun gruppo di paging"
                                    empty_text="Crea il primo gruppo: un numero e gli interni che ascoltano l'annuncio." />
                            }.into_any(),
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Gruppo nuovo con i predefiniti del dominio: a senso unico, occupati
/// saltati, risposta automatica, 120 s, tutti gli interni.
fn empty_form() -> PageGroupForm {
    PageGroupForm {
        name: String::new(),
        number: String::new(),
        members: Vec::new(),
        mode: "one_way".to_string(),
        skip_busy: true,
        auto_answer: "auto".to_string(),
        max_seconds: PAGE_DEFAULT_SECONDS,
        allowed_classes: Vec::new(),
    }
}

/// Creazione (`Paging: Scrittura`).
#[component]
pub fn PagingNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| page_group_options(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(choices) => view! { <PageGroupEditor form=empty_form() creating=true choices=choices tenant=tenant /> }.into_any(),
                                Err(error) => view! { <PageHeader title="Nuovo gruppo di paging" /><ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio (`Paging: Elenco`; modifica con `Scrittura`).
#[component]
pub fn PagingDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().paging >= AccessLevel::Scrittura;
    let saved = use_query_map().read_untracked().get("salvato").is_some();
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| page_group_get(tenant.clone(), name.clone()))
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| page_group_options(tenant.clone()))
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, name) = (tenant.clone(), name.clone());
                        Suspend::new(async move {
                            let detail = detail.await;
                            let choices = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            match (detail, choices) {
                                (Ok(Some(form)), Some(Ok(choices))) => view! {
                                    <PageGroupEditor form=form creating=false choices=choices tenant=tenant.clone() saved=saved />
                                    <PageGroupDeleteCard name=name tenant=tenant />
                                }.into_any(),
                                (Ok(Some(form)), None) => view! {
                                    <PageHeader title=format!("Gruppo di paging {name}") />
                                    <PageGroupRead form=form />
                                }.into_any(),
                                (Ok(None), _) => view! {
                                    <PageHeader title=format!("Gruppo di paging {name}") />
                                    <EmptyState title="Gruppo inesistente" description="Potrebbe essere stato eliminato." />
                                }.into_any(),
                                (Err(error), _) | (_, Some(Err(error))) => view! {
                                    <PageHeader title=format!("Gruppo di paging {name}") />
                                    <ErrorAlert error=error tenant=tenant />
                                }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

#[component]
fn PageGroupRead(form: PageGroupForm) -> impl IntoView {
    let classes = if form.allowed_classes.is_empty() {
        "Tutti gli interni".to_string()
    } else {
        form.allowed_classes.join(", ")
    };
    view! {
        <SectionCard title="Dati del gruppo">
            <dl class=FORM_GRID>
                <DetailItem label="Numero"><span class="font-mono">{form.number.clone()}</span></DetailItem>
                <DetailItem label="Membri"><span class="font-mono">{form.members.join(", ")}</span></DetailItem>
                <DetailItem label="Modalità">{page_mode_label(&form.mode)}</DetailItem>
                <DetailItem label="Risposta automatica">{auto_answer_label(&form.auto_answer)}</DetailItem>
                <DetailItem label="Durata massima">{format!("{} secondi", form.max_seconds)}</DetailItem>
                <DetailItem label="Chi può chiamare">{classes}</DetailItem>
            </dl>
        </SectionCard>
    }
}

fn options(values: &[&str], label: fn(&str) -> &'static str) -> Vec<(String, String)> {
    values
        .iter()
        .map(|value| ((*value).to_string(), label(value).to_string()))
        .collect()
}

#[component]
fn PageGroupEditor(
    #[prop(optional)] saved: bool,
    form: PageGroupForm,
    creating: bool,
    choices: PageGroupChoices,
    tenant: String,
) -> impl IntoView {
    let save = ServerAction::<PageGroupSave>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let name = RwSignal::new(form.name.clone());
    let number = RwSignal::new(form.number.clone());
    let members = RwSignal::new(form.members.clone());
    // Senza l'elenco degli interni i membri si scrivono, separati da virgole.
    let members_text = RwSignal::new(form.members.join(", "));
    let typed = choices.extensions.is_none();
    let mode = RwSignal::new(form.mode.clone());
    let skip_busy = RwSignal::new(form.skip_busy);
    let auto_answer = RwSignal::new(form.auto_answer.clone());
    let seconds = RwSignal::new(form.max_seconds.to_string());
    let classes = RwSignal::new(form.allowed_classes.clone());
    let chosen = move || {
        if typed {
            members_text.with(|text| {
                text.split(',')
                    .map(|member| member.trim().to_string())
                    .filter(|member| !member.is_empty())
                    .collect::<Vec<_>>()
            })
        } else {
            members.get()
        }
    };
    let seconds_n = move || seconds.get().trim().parse::<u32>().unwrap_or(0);
    let at = move |field: &'static str| {
        Signal::derive(move || {
            field_error(error.get(), field).or_else(|| {
                page_form_errors(chosen().len(), seconds_n())
                    .into_iter()
                    .find(|(name, _)| *name == field)
                    // Una scelta ancora vuota non è un errore da mostrare: lo dice
                    // il server al salvataggio.
                    .filter(|_| hydrated.get() && !(field == "members" && chosen().is_empty()))
                    .map(|(_, message)| message.to_string())
            })
        })
    };
    let payload = move || {
        serde_json::to_string(&PageGroupForm {
            name: name.get().trim().to_string(),
            number: number.get().trim().to_string(),
            members: chosen(),
            mode: mode.get(),
            skip_busy: skip_busy.get(),
            auto_answer: auto_answer.get(),
            max_seconds: seconds_n(),
            allowed_classes: classes.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let title = if creating {
        "Nuovo gruppo di paging".to_string()
    } else {
        format!("Modifica gruppo di paging {}", form.name)
    };
    let alert_tenant = tenant.clone();
    let members_message = at("members");
    let seconds_message = at("max_seconds");
    let extension_options: Vec<MemberOption> = choices
        .extensions
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|option| MemberOption {
            number: option.number,
            display_name: option.display_name,
        })
        .collect();
    let class_options: Vec<MemberOption> = choices
        .classes
        .iter()
        .map(|class| MemberOption {
            number: class.clone(),
            display_name: String::new(),
        })
        .collect();
    let members_field = if typed {
        view! {
            <div class="flex flex-col gap-1" data-name="MembersPicker">
                <TextInput id="field-members" label="Membri" value=members_text placeholder="101, 102, 103"
                    hint=QUEUE_AGENTS_TEXT_HINT message=members_message />
            </div>
        }
        .into_any()
    } else {
        view! {
            <NumberPicker options=extension_options selected=members tenant=tenant.clone() id_prefix="page-member"
                texts=MEMBERS_TEXTS message=members_message />
        }
        .into_any()
    };
    view! {
        <EditPageHeader
            title=title
            form=FORM
            cancel_href=format!("/{tenant}/admin/paging")
            pending=save.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        {saved.then(|| view! { <SuccessNotice message="Gruppo di paging salvato." /> })}
        <NoScriptNotice />
        <ActionForm action=save attr:id=FORM>
            <input type="hidden" name="tenant" value=tenant.clone() />
            <input type="hidden" name="creating" value=creating.to_string() />
            <input type="hidden" name="payload" value=initial prop:value=payload />
            <div class="flex flex-col gap-3">
                {move || general_error(error.get(), FIELDS).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <SectionCard title="Dati del gruppo">
                    <div class=FORM_GRID>
                        <TextInput id="field-name" label="Nome" value=name readonly=!creating placeholder="tutti"
                            hint=CALL_APP_NAME_HINT message=Signal::derive(move || field_error(error.get(), "name")) />
                        <TextInput id="field-number" label="Numero" value=number placeholder="790"
                            hint=PAGING_NUMBER_HINT message=Signal::derive(move || field_error(error.get(), "number")) />
                        <ChoiceField id="field-mode" label="Modalità" value=mode options=options(&PAGE_MODES, page_mode_label) />
                        <ChoiceField id="field-auto-answer" label="Risposta automatica" value=auto_answer
                            options=options(&AUTO_ANSWERS, auto_answer_label) />
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-max-seconds" label="Durata massima (secondi)" value=seconds min="10" max="3600" hint=PAGING_SECONDS_HINT />
                            {move || seconds_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                        <ToggleField id="field-skip-busy" label="Salta gli occupati" value=skip_busy description=PAGING_SKIP_BUSY_HINT />
                    </div>
                </SectionCard>
                <SectionCard title="Chi ascolta l'annuncio">
                    {members_field}
                </SectionCard>
                <SectionCard title="Chi può chiamare il gruppo">
                    <NumberPicker options=class_options selected=classes tenant=tenant.clone() id_prefix="page-class"
                        texts=CLASSES_TEXTS data_name="ClassesPicker"
                        message=Signal::derive(move || field_error(error.get(), "allowed_classes")) />
                </SectionCard>
            </div>
        </ActionForm>
    }
    .into_any()
}

#[component]
fn PageGroupDeleteCard(name: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<PageGroupDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error: Signal<Option<ManageError>> =
        Signal::derive(move || delete.value().get().and_then(Result::err));
    let confirm = {
        let (tenant, name) = (tenant.clone(), name.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="name" value=name />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Elimina gruppo"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina gruppo"
            description=PAGING_DELETE_DESCRIPTION
            question=format!("Eliminare il gruppo di paging {name}?")
            blockers=Vec::new()
            other_blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="il gruppo"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
