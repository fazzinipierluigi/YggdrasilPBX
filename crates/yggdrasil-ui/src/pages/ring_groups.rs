//! Ring group del tenant: strategia, membri (interni e numeri esterni),
//! destinazione se nessuno risponde, classe per le uscite esterne.

use crate::call_apps::{DestinationContext, ring_strategy_label};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::destination::{
    ChoiceField, DestinationEditor, ExternalClassField, NumberInput, RefusedExitsNotice, TextInput,
    ToggleField, UsedByList,
};
use crate::pages::ivrs::{CallAppGrid, destination_summary};
use crate::pages::manage::{
    DeleteCard, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, Loading, NewButton,
    NoScriptNotice, SectionCard, Sort, SuccessNotice, field_error, general_error,
    notice_identifier, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::RefusedExit;
use crate::server::{
    AccessLevel, DestinationChoices, DestinationType, ManageError, RingGroupDelete,
    RingGroupDetail, RingGroupForm, RingGroupSave, RingMemberForm, RuleDestination,
    current_permissions, ring_group_get, ring_group_options, ring_groups_list,
};
use icons::{Plus, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

const FORM: &str = "ring-group-form";
const FIELDS: &[&str] = &[
    "name",
    "number",
    "strategy",
    "members",
    "no_answer",
    "external_class",
];

/// Elenco (`RingGroups: Elenco`).
#[component]
pub fn RingGroupsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().ring_groups >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ring_groups_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/ring-groups/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo ring group" /> }.into_any());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="Ring group" description="Fa squillare più interni o numeri esterni, insieme o uno alla volta." actions=actions />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Ring group {name} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! {
                                <CallAppGrid rows=rows search=search sort=sort tenant=tenant section="ring-groups" label="Ring group" singular="ring group" plural="ring group" empty_title="Nessun ring group"
                                    empty_text="Crea il primo ring group e scegli chi deve squillare." />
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

fn empty_form() -> RingGroupForm {
    RingGroupForm {
        name: String::new(),
        number: String::new(),
        strategy: "all".to_string(),
        members: Vec::new(),
        ring_s: 20,
        no_answer: RuleDestination::new(DestinationType::Hangup, ""),
        cid_prefix: String::new(),
        confirm_external: false,
        external_class: String::new(),
    }
}

/// Creazione (`RingGroups: Scrittura`).
#[component]
pub fn RingGroupNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ring_group_options(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(choices) => view! { <RingGroupEditor form=empty_form() creating=true choices=choices tenant=tenant /> }.into_any(),
                                Err(error) => view! { <PageHeader title="Nuovo ring group" /><ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio (`RingGroups: Elenco`; modifica con `Scrittura`).
#[component]
pub fn RingGroupDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().ring_groups >= AccessLevel::Scrittura;
    let saved = use_query_map().read_untracked().get("salvato").is_some();
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| ring_group_get(tenant.clone(), name.clone()))
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ring_group_options(tenant.clone()))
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
                                (Ok(Some(detail)), Some(Ok(choices))) => {
                                    let RingGroupDetail { form, used_by, refused } = detail;
                                    view! {
                                        <RingGroupEditor form=form creating=false choices=choices tenant=tenant.clone() refused=refused saved=saved />
                                        <UsedByList names=used_by.clone() />
                                        <RingGroupDeleteCard name=name tenant=tenant used_by=used_by />
                                    }.into_any()
                                }
                                (Ok(Some(detail)), None) => {
                                    let form = detail.form.clone();
                                    let members = form.members.iter().map(|member| view! { <li>{member.number.clone()}</li> }).collect_view();
                                    view! {
                                        <PageHeader title=format!("Ring group {name}") />
                                        <RefusedExitsNotice refused=detail.refused />
                                        <SectionCard title="Dati del ring group">
                                            <div class="flex flex-col gap-2 text-sm">
                                                <p>{ring_strategy_label(&form.strategy)}</p>
                                                <ul class="flex list-disc flex-col gap-1 pl-5">{members}</ul>
                                                <p>{format!("Nessuna risposta → {}", destination_summary(&form.no_answer))}</p>
                                            </div>
                                        </SectionCard>
                                        <UsedByList names=detail.used_by />
                                    }.into_any()
                                }
                                (Ok(None), _) => view! {
                                    <PageHeader title=format!("Ring group {name}") />
                                    <EmptyState title="Ring group inesistente" description="Potrebbe essere stato eliminato." />
                                }.into_any(),
                                (Err(error), _) | (_, Some(Err(error))) => view! {
                                    <PageHeader title=format!("Ring group {name}") />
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

#[derive(Clone, Copy)]
struct MemberRow {
    id: usize,
    kind: RwSignal<String>,
    number: RwSignal<String>,
}

const MEMBER_EXTENSION: &str = "extension";
const MEMBER_EXTERNAL: &str = "external";

#[component]
fn RingGroupEditor(
    #[prop(optional)] refused: Vec<RefusedExit>,
    #[prop(optional)] saved: bool,
    form: RingGroupForm,
    creating: bool,
    choices: DestinationChoices,
    tenant: String,
) -> impl IntoView {
    let save = ServerAction::<RingGroupSave>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let at = move |field: &'static str| Signal::derive(move || field_error(error.get(), field));
    let classes = choices.classes.clone();
    let extensions: Option<Vec<(String, String)>> = choices.extensions.as_ref().map(|list| {
        list.iter()
            .map(|option| (option.number.clone(), option.label()))
            .collect()
    });
    let extensions = StoredValue::new(extensions);
    let choices = StoredValue::new(choices);
    let name = RwSignal::new(form.name.clone());
    let number = RwSignal::new(form.number.clone());
    let strategy = RwSignal::new(form.strategy.clone());
    let ring = RwSignal::new(form.ring_s.to_string());
    let prefix = RwSignal::new(form.cid_prefix.clone());
    let confirm = RwSignal::new(form.confirm_external);
    let no_answer = RwSignal::new(form.no_answer.clone());
    let class = RwSignal::new(form.external_class.clone());
    let next = StoredValue::new(form.members.len());
    let rows = RwSignal::new(
        form.members
            .iter()
            .enumerate()
            .map(|(id, member)| MemberRow {
                id,
                kind: RwSignal::new(
                    if member.external {
                        MEMBER_EXTERNAL
                    } else {
                        MEMBER_EXTENSION
                    }
                    .to_string(),
                ),
                number: RwSignal::new(member.number.clone()),
            })
            .collect::<Vec<_>>(),
    );
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        // Senza l'elenco l'interno si scrive; con un elenco vuoto resta il
        // numero esterno.
        let (first, kind) = extensions.with_value(|list| match list {
            None => (None, MEMBER_EXTENSION),
            Some(list) => match list.first() {
                Some((number, _)) => (Some(number.clone()), MEMBER_EXTENSION),
                None => (None, MEMBER_EXTERNAL),
            },
        });
        rows.update(|rows| {
            rows.push(MemberRow {
                id,
                kind: RwSignal::new(kind.to_string()),
                number: RwSignal::new(first.unwrap_or_default()),
            })
        });
    };
    let external = Signal::derive(move || {
        no_answer.with(|d| d.kind == DestinationType::External.value())
            || rows.with(|rows| rows.iter().any(|row| row.kind.get() == MEMBER_EXTERNAL))
    });
    let class_missing = Signal::derive(move || external.get() && class.with(String::is_empty));
    let payload = move || {
        serde_json::to_string(&RingGroupForm {
            name: name.get().trim().to_string(),
            number: number.get().trim().to_string(),
            strategy: strategy.get(),
            members: rows.with(|rows| {
                rows.iter()
                    .map(|row| RingMemberForm {
                        external: row.kind.get() == MEMBER_EXTERNAL,
                        number: row.number.get().trim().to_string(),
                    })
                    .collect()
            }),
            ring_s: ring.get().trim().parse().unwrap_or(0),
            no_answer: no_answer.get(),
            cid_prefix: prefix.get(),
            confirm_external: confirm.get(),
            external_class: class.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let strategies: Vec<(String, String)> = ["all", "ordered", "memory"]
        .iter()
        .map(|value| ((*value).to_string(), ring_strategy_label(value).to_string()))
        .collect();
    let title = if creating {
        "Nuovo ring group".to_string()
    } else {
        format!("Modifica ring group {}", form.name)
    };
    let alert_tenant = tenant.clone();
    let members_message = at("members");
    view! {
        <EditPageHeader
            title=title
            form=FORM
            cancel_href=format!("/{tenant}/admin/ring-groups")
            pending=save.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        {saved.then(|| view! { <SuccessNotice message="Ring group salvato." /> })}
        <RefusedExitsNotice refused=refused />
        <NoScriptNotice />
        <ActionForm action=save attr:id=FORM>
            <input type="hidden" name="tenant" value=tenant.clone() />
            <input type="hidden" name="creating" value=creating.to_string() />
            <input type="hidden" name="payload" value=initial prop:value=payload />
            <div class="flex flex-col gap-3">
                {move || general_error(error.get(), FIELDS).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <SectionCard title="Dati del ring group">
                    <div class=FORM_GRID>
                        <TextInput id="field-name" label="Nome" value=name readonly=!creating placeholder="commerciale"
                            hint="Lettere, cifre e _. Non si potrà cambiare." message=at("name") />
                        <TextInput id="field-number" label="Numero interno (facoltativo)" value=number placeholder="800"
                            hint="Senza numero si raggiunge solo come destinazione." message=at("number") />
                        <ChoiceField id="field-strategy" label="Strategia" value=strategy options=strategies message=at("strategy") />
                        <NumberInput id="field-ring" label="Squillo (secondi)" value=ring min="1" max="120"
                            hint="Per membro se uno alla volta, totale se tutti insieme." />
                        <TextInput id="field-prefix" label="Prefisso del nome chiamante (facoltativo)" value=prefix placeholder="Vendite: " />
                        <ToggleField id="field-confirm" label="Conferma sui numeri esterni" value=confirm
                            description="Chi risponde da un numero esterno preme 1: la segreteria del cellulare non prende la chiamata." />
                    </div>
                </SectionCard>
                <SectionCard title="Membri" description="Interni del tenant e numeri esterni, nell'ordine in cui squillano.">
                    <div class="flex flex-col gap-3" data-name="RingMembers">
                        <For each=move || rows.get() key=|row| row.id let:row>
                            <RingMemberRow row=row rows=rows extensions=extensions />
                        </For>
                        {move || members_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        <div>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                                <Plus />
                                "Aggiungi membro"
                            </Button>
                        </div>
                    </div>
                </SectionCard>
                <SectionCard title="Se nessuno risponde">
                    <DestinationEditor id="field-no-answer" label="Destinazione" context=DestinationContext::RingGroup value=no_answer choices=choices message=at("no_answer") class_missing=class_missing />
                </SectionCard>
                <SectionCard title="Uscite esterne">
                    <ExternalClassField value=class classes=classes needed=external message=at("external_class") />
                </SectionCard>
            </div>
        </ActionForm>
    }
    .into_any()
}

#[component]
fn RingMemberRow(
    row: MemberRow,
    rows: RwSignal<Vec<MemberRow>>,
    extensions: StoredValue<Option<Vec<(String, String)>>>,
) -> impl IntoView {
    let id = row.id;
    let kinds = vec![
        (MEMBER_EXTENSION.to_string(), "Interno".to_string()),
        (MEMBER_EXTERNAL.to_string(), "Numero esterno".to_string()),
    ];
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    let number_id = format!("ring-member-{id}-number");
    let target = move || {
        if row.kind.get() == MEMBER_EXTERNAL {
            view! { <TextInput id=number_id.clone() label="Numero" value=row.number placeholder="0212345678" /> }.into_any()
        } else {
            match extensions.get_value() {
                Some(options) => view! { <ChoiceField id=number_id.clone() label="Interno" value=row.number options=options /> }.into_any(),
                None => view! {
                    <TextInput id=number_id.clone() label="Interno" value=row.number placeholder="100"
                        hint="Non hai accesso all'elenco degli interni: scrivi il numero." />
                }.into_any(),
            }
        }
    };
    view! {
        <div class="grid items-end gap-3 rounded-md border p-3 sm:grid-cols-[11rem_minmax(0,1fr)_auto]" data-name="RingMemberRow">
            <ChoiceField id=format!("ring-member-{id}-kind") label="Tipo" value=row.kind options=kinds />
            <div class="min-w-0">{target}</div>
            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                <Trash2 />
                "Rimuovi"
            </Button>
        </div>
    }
}

#[component]
fn RingGroupDeleteCard(name: String, tenant: String, used_by: Vec<String>) -> impl IntoView {
    let delete = ServerAction::<RingGroupDelete>::new();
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
                        "Elimina ring group"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina ring group"
            description="Gli interni restano. Un ring group in uso non si può eliminare."
            question=format!("Eliminare il ring group {name}?")
            blockers=Vec::new()
            other_blockers=used_by
            link_routes=false
            tenant=tenant
            subject="il ring group"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
