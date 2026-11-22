//! IVR del tenant: elenco, creazione e modifica con le opzioni a tasti, le
//! uscite «nessuna scelta» e «non valida» e la classe per le uscite esterne.

use crate::call_apps::{DestinationContext, ivr_digit_overlaps, ivr_duplicate_keys};
use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::destination::{
    ChoiceField, DestinationEditor, ExternalClassField, NumberInput, RefusedExitsNotice,
    SoundField, TextInput, ToggleField, UsedByList,
};
use crate::pages::manage::{
    DeleteCard, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn, ListGrid, Loading,
    NewButton, NoScriptNotice, RowEditButton, SearchBox, SectionCard, Sort, SortColumn,
    SuccessNotice, field_error, general_error, grid_sort, matches_search, notice_identifier,
    shown_label, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::RefusedExit;
use crate::server::{
    AccessLevel, CallAppRow, DUPLICATE_IVR_KEY, DestinationChoices, DestinationType, IvrDelete,
    IvrDetail, IvrForm, IvrOptionForm, IvrSave, ManageError, RuleDestination, current_permissions,
    ivr_get, ivr_options, ivrs_list,
};
use icons::{Plus, Trash2, Workflow};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

const FORM: &str = "ivr-form";
const FIELDS: &[&str] = &[
    "name",
    "number",
    "greeting",
    "options",
    "no_input",
    "invalid",
    "invalid_sound",
    "external_class",
];
/// Tasti di un IVR.
pub const IVR_KEYS: [&str; 12] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "*", "#"];

/// Righe che corrispondono alla ricerca, in ordine di nome.
pub fn visible_call_apps(rows: &[CallAppRow], query: &str, sort: Sort) -> Vec<CallAppRow> {
    let mut visible: Vec<CallAppRow> = rows
        .iter()
        .filter(|row| matches_search(query, &[&row.name, &row.number, &row.summary]))
        .cloned()
        .collect();
    visible.sort_by(|a, b| sort.compare((&a.name, &a.number), (&b.name, &b.number)));
    visible
}

/// Griglia comune di IVR e ring group.
#[component]
pub fn CallAppGrid(
    rows: Vec<CallAppRow>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
    /// `ivrs`, `ring-groups`.
    section: &'static str,
    label: &'static str,
    singular: &'static str,
    plural: &'static str,
    empty_title: &'static str,
    #[prop(into)] empty_text: String,
) -> impl IntoView {
    let total = rows.len();
    if total == 0 {
        return view! {
            <EmptyState title=empty_title description=empty_text icon=view! { <Workflow /> }.into_any() />
        }
        .into_any();
    }
    let all = StoredValue::new(rows);
    let rows = Signal::derive(move || {
        all.with_value(|rows| visible_call_apps(rows, &search.get(), sort.get()))
    });
    let shown = move || shown_label(rows.with(Vec::len), total, singular, plural);
    let columns = vec![
        GridColumn::new("name", "Nome", 200)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("number", "Numero", 120)
            .hideable()
            .class("font-mono"),
        GridColumn::new("summary", "Dettagli", 280)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(|row: &CallAppRow, column: &'static str| match column {
        "name" => row.name.clone().into_any(),
        "number" => row.number.clone().into_any(),
        _ => row.summary.clone().into_any(),
    });
    let detail = move |row: &CallAppRow| format!("/{tenant}/admin/{section}/{}", row.name);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &CallAppRow| Some(detail(row)))
    };
    let actions =
        Arc::new(move |row: &CallAppRow| view! { <RowEditButton href=detail(row) /> }.into_any());
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per nome, numero o dettagli" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty =
        move || view! { <span>{format!("Nessun risultato per «{}».", search.get().trim())}</span> };
    let row_key = Arc::new(|row: &CallAppRow| row.name.clone());
    view! {
        <ListGrid label=label columns=columns rows=rows row_key=row_key cell=cell row_href=row_href actions=actions toolbar=toolbar empty=empty />
    }
    .into_any()
}

/// Elenco (`Ivr: Elenco`).
#[component]
pub fn IvrsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().ivr >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ivrs_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/ivrs/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo IVR" /> }.into_any());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="IVR" description="Un messaggio con un menu a tasti: ogni tasto porta a una destinazione." actions=actions />
                {deleted.map(|name| view! { <SuccessNotice message=format!("IVR {name} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! {
                                <CallAppGrid rows=rows search=search sort=sort tenant=tenant section="ivrs" label="IVR" singular="IVR" plural="IVR" empty_title="Nessun IVR"
                                    empty_text="Crea il primo IVR: serve almeno un audio d'apertura." />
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

fn hangup() -> RuleDestination {
    RuleDestination::new(DestinationType::Hangup, "")
}

fn empty_form() -> IvrForm {
    IvrForm {
        name: String::new(),
        number: String::new(),
        greeting: String::new(),
        options: Vec::new(),
        timeout_s: 5,
        timeout_repeats: 2,
        no_input: hangup(),
        invalid_sound: String::new(),
        invalid_attempts: 3,
        invalid: hangup(),
        direct_dial: false,
        external_class: String::new(),
    }
}

/// Creazione (`Ivr: Scrittura`).
#[component]
pub fn IvrNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ivr_options(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(choices) => view! { <IvrEditor form=empty_form() creating=true choices=choices tenant=tenant /> }.into_any(),
                                Err(error) => view! { <PageHeader title="Nuovo IVR" /><ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio (`Ivr: Elenco`; modifica con `Scrittura`).
#[component]
pub fn IvrDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().ivr >= AccessLevel::Scrittura;
    let saved = use_query_map().read_untracked().get("salvato").is_some();
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| ivr_get(tenant.clone(), name.clone()))
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ivr_options(tenant.clone()))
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
                                    let IvrDetail { form, used_by, refused } = detail;
                                    view! {
                                        <IvrEditor form=form creating=false choices=choices tenant=tenant.clone() refused=refused saved=saved />
                                        <UsedByList names=used_by.clone() />
                                        <IvrDeleteCard name=name tenant=tenant used_by=used_by />
                                    }.into_any()
                                }
                                (Ok(Some(detail)), None) => view! {
                                    <PageHeader title=format!("IVR {name}") />
                                    <RefusedExitsNotice refused=detail.refused.clone() />
                                    <IvrReadCard detail=detail />
                                }.into_any(),
                                (Ok(None), _) => view! {
                                    <PageHeader title=format!("IVR {name}") />
                                    <EmptyState title="IVR inesistente" description="Potrebbe essere stato eliminato." />
                                }.into_any(),
                                (Err(error), _) | (_, Some(Err(error))) => view! {
                                    <PageHeader title=format!("IVR {name}") />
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

/// Testo di una destinazione in sola lettura.
pub fn destination_summary(destination: &RuleDestination) -> String {
    crate::routing::destination_text(&destination.kind, &destination.number)
}

#[component]
fn IvrReadCard(detail: IvrDetail) -> impl IntoView {
    let form = detail.form;
    let options = form
        .options
        .iter()
        .map(|option| view! { <li>{format!("Tasto {} → {}", option.key, destination_summary(&option.destination))}</li> })
        .collect_view();
    view! {
        <SectionCard title="Dati dell'IVR">
            <div class="flex flex-col gap-2 text-sm">
                <p>{format!("Audio d'apertura: {}", form.greeting)}</p>
                <ul class="flex list-disc flex-col gap-1 pl-5">{options}</ul>
                <p>{format!("Nessuna scelta → {}", destination_summary(&form.no_input))}</p>
                <p>{format!("Opzione non valida → {}", destination_summary(&form.invalid))}</p>
            </div>
        </SectionCard>
        <UsedByList names=detail.used_by />
    }
}

/// Riga del modulo: un tasto e la sua destinazione.
#[derive(Clone, Copy)]
struct OptionRow {
    id: usize,
    key: RwSignal<String>,
    destination: RwSignal<RuleDestination>,
}

#[component]
fn IvrEditor(
    #[prop(optional)] refused: Vec<RefusedExit>,
    #[prop(optional)] saved: bool,
    form: IvrForm,
    creating: bool,
    choices: DestinationChoices,
    tenant: String,
) -> impl IntoView {
    let save = ServerAction::<IvrSave>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let at = move |field: &'static str| Signal::derive(move || field_error(error.get(), field));
    let classes = choices.classes.clone();
    let extension_numbers: Vec<String> = choices
        .extensions
        .iter()
        .flatten()
        .map(|option| option.number.clone())
        .collect();
    let choices = StoredValue::new(choices);
    let name = RwSignal::new(form.name.clone());
    let number = RwSignal::new(form.number.clone());
    let greeting = RwSignal::new(form.greeting.clone());
    let timeout = RwSignal::new(form.timeout_s.to_string());
    let repeats = RwSignal::new(form.timeout_repeats.to_string());
    let attempts = RwSignal::new(form.invalid_attempts.to_string());
    let invalid_sound = RwSignal::new(form.invalid_sound.clone());
    let no_input = RwSignal::new(form.no_input.clone());
    let invalid = RwSignal::new(form.invalid.clone());
    let direct = RwSignal::new(form.direct_dial);
    let class = RwSignal::new(form.external_class.clone());
    let next = StoredValue::new(form.options.len());
    let rows = RwSignal::new(
        form.options
            .iter()
            .enumerate()
            .map(|(id, option)| OptionRow {
                id,
                key: RwSignal::new(option.key.clone()),
                destination: RwSignal::new(option.destination.clone()),
            })
            .collect::<Vec<_>>(),
    );
    let add = move |_| {
        let used: Vec<String> = rows.with(|rows| rows.iter().map(|row| row.key.get()).collect());
        let Some(free) = IVR_KEYS
            .iter()
            .find(|key| !used.iter().any(|other| other == *key))
        else {
            return;
        };
        let id = next.get_value();
        next.set_value(id + 1);
        rows.update(|rows| {
            rows.push(OptionRow {
                id,
                key: RwSignal::new((*free).to_string()),
                destination: RwSignal::new(hangup()),
            })
        });
    };
    let external = Signal::derive(move || {
        let is_external = |d: &RuleDestination| d.kind == DestinationType::External.value();
        no_input.with(is_external)
            || invalid.with(is_external)
            || rows.with(|rows| rows.iter().any(|row| row.destination.with(is_external)))
    });
    let class_missing = Signal::derive(move || external.get() && class.with(String::is_empty));
    let payload = move || {
        serde_json::to_string(&IvrForm {
            name: name.get().trim().to_string(),
            number: number.get().trim().to_string(),
            greeting: greeting.get(),
            options: rows.with(|rows| {
                rows.iter()
                    .map(|row| IvrOptionForm {
                        key: row.key.get(),
                        destination: row.destination.get(),
                    })
                    .collect()
            }),
            timeout_s: timeout.get().trim().parse().unwrap_or(0),
            timeout_repeats: repeats.get().trim().parse().unwrap_or(0),
            no_input: no_input.get(),
            invalid_sound: invalid_sound.get(),
            invalid_attempts: attempts.get().trim().parse().unwrap_or(0),
            invalid: invalid.get(),
            direct_dial: direct.get(),
            external_class: class.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let overlaps = move || {
        let keys: Vec<String> = rows.with(|rows| rows.iter().map(|row| row.key.get()).collect());
        ivr_digit_overlaps(&keys, &extension_numbers, direct.get())
    };
    let title = if creating {
        "Nuovo IVR".to_string()
    } else {
        format!("Modifica IVR {}", form.name)
    };
    let alert_tenant = tenant.clone();
    let duplicated = Signal::derive(move || {
        let keys: Vec<String> = rows.with(|rows| rows.iter().map(|row| row.key.get()).collect());
        !ivr_duplicate_keys(&keys).is_empty()
    });
    let options_message = Signal::derive(move || {
        if duplicated.get() {
            Some(DUPLICATE_IVR_KEY.to_string())
        } else {
            field_error(error.get(), "options")
        }
    });
    view! {
        <EditPageHeader
            title=title
            form=FORM
            cancel_href=format!("/{tenant}/admin/ivrs")
            pending=save.pending()
            disabled=Signal::derive(move || !hydrated.get() || duplicated.get())
        />
        {saved.then(|| view! { <SuccessNotice message="IVR salvato." /> })}
        <RefusedExitsNotice refused=refused />
        <NoScriptNotice />
        <ActionForm action=save attr:id=FORM>
            <input type="hidden" name="tenant" value=tenant.clone() />
            <input type="hidden" name="creating" value=creating.to_string() />
            <input type="hidden" name="payload" value=initial prop:value=payload />
            <div class="flex flex-col gap-3">
                {move || general_error(error.get(), FIELDS).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <SectionCard title="Dati dell'IVR">
                    <div class=FORM_GRID>
                        <TextInput id="field-name" label="Nome" value=name readonly=!creating placeholder="benvenuto"
                            hint="Lettere, cifre e _. Non si potrà cambiare." message=at("name") />
                        <TextInput id="field-number" label="Numero interno (facoltativo)" value=number placeholder="700"
                            hint="Senza numero l'IVR si raggiunge solo come destinazione." message=at("number") />
                        <SoundField id="field-greeting" label="Audio d'apertura" value=greeting choices=choices none="Scegli un audio" message=at("greeting") />
                        <ToggleField id="field-direct" label="Composizione diretta" value=direct
                            description="Chi chiama può comporre il numero di un interno. Attesa fra le cifre: 2 secondi." />
                    </div>
                </SectionCard>
                <SectionCard title="Opzioni" description="Ogni tasto porta a una destinazione; un tasto può anche tornare a questo menu.">
                    <div class="flex flex-col gap-3" data-name="IvrOptions">
                        {move || {
                            let warnings = overlaps();
                            (!warnings.is_empty()).then(|| view! {
                                <div data-name="IvrOverlap">
                                    <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300">
                                        <AlertDescription>
                                            {format!("{}: l'IVR aspetterà le cifre successive prima di decidere.", warnings.join("; "))}
                                        </AlertDescription>
                                    </Alert>
                                </div>
                            })
                        }}
                        <For each=move || rows.get() key=|row| row.id let:row>
                            <IvrOptionRow row=row rows=rows choices=choices class_missing=class_missing />
                        </For>
                        {move || options_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        <div>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                                <Plus />
                                "Aggiungi opzione"
                            </Button>
                        </div>
                    </div>
                </SectionCard>
                <SectionCard title="Se nessuno sceglie" description="Il messaggio si ripete, poi la chiamata va alla destinazione.">
                    <div class="flex flex-col gap-4">
                        <div class=FORM_GRID>
                            <NumberInput id="field-timeout" label="Attesa (secondi)" value=timeout min="1" max="30" />
                            <NumberInput id="field-repeats" label="Ripetizioni" value=repeats min="0" max="10" />
                        </div>
                        <DestinationEditor id="field-no-input" label="Nessuna scelta" context=DestinationContext::Ivr value=no_input choices=choices message=at("no_input") class_missing=class_missing />
                    </div>
                </SectionCard>
                <SectionCard title="Se il tasto non è valido">
                    <div class="flex flex-col gap-4">
                        <div class=FORM_GRID>
                            <SoundField id="field-invalid-sound" label="Messaggio" value=invalid_sound choices=choices none="Messaggio di sistema" message=at("invalid_sound") />
                            <NumberInput id="field-attempts" label="Tentativi" value=attempts min="1" max="10" />
                        </div>
                        <DestinationEditor id="field-invalid" label="Opzione non valida" context=DestinationContext::Ivr value=invalid choices=choices message=at("invalid") class_missing=class_missing />
                    </div>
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
fn IvrOptionRow(
    row: OptionRow,
    rows: RwSignal<Vec<OptionRow>>,
    choices: StoredValue<DestinationChoices>,
    class_missing: Signal<bool>,
) -> impl IntoView {
    let id = row.id;
    let keys: Vec<(String, String)> = IVR_KEYS
        .iter()
        .map(|key| ((*key).to_string(), format!("Tasto {key}")))
        .collect();
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    view! {
        <div class="flex flex-col gap-3 rounded-md border p-3" data-name="IvrOptionRow">
            <div class="flex items-end justify-between gap-2">
                <div class="w-36">
                    <ChoiceField id=format!("ivr-option-{id}-key") label="Tasto" value=row.key options=keys />
                </div>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                    <Trash2 />
                    "Rimuovi"
                </Button>
            </div>
            <DestinationEditor
                id=format!("ivr-option-{id}")
                label="Va a"
                context=DestinationContext::Ivr
                value=row.destination
                choices=choices
                class_missing=class_missing
            />
        </div>
    }
}

#[component]
fn IvrDeleteCard(name: String, tenant: String, used_by: Vec<String>) -> impl IntoView {
    let delete = ServerAction::<IvrDelete>::new();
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
                        "Elimina IVR"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina IVR"
            description="Chi lo raggiunge non sentirà più il menu. Un IVR in uso non si può eliminare."
            question=format!("Eliminare l'IVR {name}?")
            blockers=Vec::new()
            other_blockers=used_by
            link_routes=false
            tenant=tenant
            subject="l'IVR"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
