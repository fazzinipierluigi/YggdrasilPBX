//! Pagine degli orari del tenant: elenco con ricerca, «Crea festività
//! italiane», creazione e modifica con l'editor delle regole
//! ([`ScheduleRulesEditor`]), anteprima dei prossimi giorni, chi usa
//! l'orario ed eliminazione. Gli orari si vedono con `Routes: Elenco` e si
//! gestiscono con `Routes: Scrittura`.

use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::extensions::EDIT_LAYOUT;
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    InfoNotice, ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField, RowEditButton,
    SearchBox, SectionCard, Sort, SortColumn, SuccessNotice, TextField, clear_search_href,
    count_label, general_error, grid_sort, matches_search, notice_identifier, shown_label,
    use_hydrated,
};
use crate::pages::schedule_rules::ScheduleRulesEditor;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::routing::{day_short, schedule_rule_sentence, times_label};
use crate::server::{
    AccessLevel, HOLIDAYS_NAME, ManageError, PreviewDay, ScheduleCreate, ScheduleCreateHolidays,
    ScheduleDelete, ScheduleDetail, ScheduleRow, ScheduleUpdate, current_permissions, schedule_get,
    schedule_preview, schedules_list,
};
use icons::CalendarClock;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Campi del modulo di un orario.
const FIELDS: &[&str] = &["name", "description", "rules"];

/// Id del modulo di un orario (il pulsante "Salva" dell'intestazione lo
/// invia da fuori).
const FORM: &str = "schedule-form";

pub const NAME_HINT: &str = "Un nome breve, per esempio ufficio: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare: rotte e orari lo citano per nome.";
pub const DESCRIPTION_HINT: &str = "Per chi lo sceglie, per esempio «Lun–ven 9–18».";
pub const HOLIDAYS_HINT: &str = "Crea un orario con le festività nazionali italiane: date fisse (compreso il 4 ottobre dal 2026), Pasqua e Pasquetta. Il patrono e le altre feste si aggiungono poi come date.";

/// Riassunto delle regole in una riga dell'elenco: "2 regole: lun, mar, …".
pub fn rules_summary(row: &ScheduleRow) -> String {
    match row.rules.as_slice() {
        [] => "Nessuna regola: non vale mai".to_string(),
        [rule] => schedule_rule_sentence(rule),
        [first, ..] => format!(
            "{}: {} …",
            count_label(row.rules.len(), "regola", "regole"),
            schedule_rule_sentence(first)
        ),
    }
}

/// Righe da mostrare: quelle che corrispondono alla ricerca (nome,
/// descrizione), in ordine di nome.
pub fn visible_schedules(rows: &[ScheduleRow], query: &str, sort: Sort) -> Vec<ScheduleRow> {
    let mut visible: Vec<ScheduleRow> = rows
        .iter()
        .filter(|row| {
            matches_search(
                query,
                &[&row.name, row.description.as_deref().unwrap_or_default()],
            )
        })
        .cloned()
        .collect();
    // Nomi di testo: ordinamento alfabetico in ogni caso.
    let sort = Sort {
        column: SortColumn::Name,
        ..sort
    };
    visible.sort_by(|a, b| sort.compare((&a.name, &a.name), (&b.name, &b.name)));
    visible
}

/// Elenco (`Routes: Elenco`).
#[component]
pub fn SchedulesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    // Senza `ordine`: per nome crescente (l'unica colonna ordinabile).
    let sort = RwSignal::new(match query.get("ordine") {
        Some(value) => Sort::from_query(Some(&value)),
        None => Sort {
            column: SortColumn::Name,
            descending: false,
        },
    });
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| schedules_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/schedules/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo orario" /> }.into_any());
    let grid_tenant = tenant.clone();
    let holidays = can_write.then(|| view! { <HolidaysCard tenant=tenant.clone() /> });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Orari"
                    description="Quando valgono le regole delle rotte: fasce orarie, giorni, date e festività. Le regole si valutano nel fuso orario del tenant (Impostazioni)."
                    actions=actions
                />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Orario {name} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = grid_tenant.clone();
                        let new_href = new_href.clone();
                        data
                            .get()
                            .map(|outcome| match outcome {
                                Ok(rows) => {
                                    view! {
                                        <ScheduleGrid
                                            rows=rows
                                            search=search
                                            sort=sort
                                            tenant=tenant
                                            new_href=new_href
                                            can_write=can_write
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            })
                    }}
                </Transition>
                {holidays}
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Griglia degli orari (o lo stato vuoto con "Nuovo orario").
#[component]
pub fn ScheduleGrid(
    rows: Vec<ScheduleRow>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
    new_href: String,
    can_write: bool,
) -> impl IntoView {
    let total = rows.len();
    if total == 0 {
        let action = can_write
            .then(|| view! { <NewButton href=new_href label="Nuovo orario" /> }.into_any());
        let description = if can_write {
            "Crea un orario, per esempio «ufficio» dal lunedì al venerdì, oppure le festività italiane qui sotto, e usalo nelle regole delle rotte."
        } else {
            "Non ci sono orari: le rotte instradano sempre allo stesso modo."
        };
        return view! {
            <EmptyState
                title="Nessun orario"
                description=description
                icon=view! { <CalendarClock /> }.into_any()
                action=action
            />
        }
        .into_any();
    }
    let all = StoredValue::new(rows);
    let rows = Signal::derive(move || {
        all.with_value(|rows| visible_schedules(rows, &search.get(), sort.get()))
    });
    let shown = move || shown_label(rows.with(Vec::len), total, "orario", "orari");
    let columns = vec![
        GridColumn::new("name", "Nome", 160)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Name))
            .class("font-mono"),
        GridColumn::new("description", "Descrizione", 200)
            .grow()
            .hideable(),
        GridColumn::new("rules", "Regole", 320)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(|row: &ScheduleRow, column: &'static str| match column {
        "name" => row.name.clone().into_any(),
        "description" => row
            .description
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into_any(),
        _ => rules_summary(row).into_any(),
    });
    let detail = move |row: &ScheduleRow| format!("/{tenant}/admin/schedules/{}", row.name);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &ScheduleRow| Some(detail(row)))
    };
    let actions =
        Arc::new(move |row: &ScheduleRow| view! { <RowEditButton href=detail(row) /> }.into_any());
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per nome o descrizione" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
                <span>{format!("Nessun orario corrisponde a «{}».", query.trim())}</span>
                <a
                    href=clear_search_href(sort.get())
                    class="font-medium text-foreground underline underline-offset-4"
                    on:click=move |event| {
                        event.prevent_default();
                        search.set(String::new());
                    }
                >
                    "Cancella la ricerca"
                </a>
            </div>
        }
    };
    view! {
        <ListGrid
            label="Orari"
            columns=columns
            rows=rows
            row_key=Arc::new(|row: &ScheduleRow| row.name.clone())
            cell=cell
            row_href=row_href
            actions=actions
            toolbar=toolbar
            empty=empty
        />
    }
    .into_any()
}

/// «Crea festività italiane» (`Routes: Scrittura`): il nome dell'orario e
/// il pulsante; riuscito, porta all'orario creato.
#[component]
pub fn HolidaysCard(tenant: String) -> impl IntoView {
    let create = ServerAction::<ScheduleCreateHolidays>::new();
    let hydrated = use_hydrated();
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    view! {
        <div data-name="HolidaysCard">
            <SectionCard title="Festività italiane" description=HOLIDAYS_HINT>
                <ActionForm action=create>
                    <div class="flex flex-col gap-3 sm:flex-row sm:items-end">
                        <input type="hidden" name="tenant" value=tenant />
                        <div class="sm:w-72">
                            <TextField
                                name="name"
                                label="Nome dell'orario"
                                required=true
                                value=HOLIDAYS_NAME
                                pattern="[A-Za-z0-9_]{1,64}"
                                maxlength=64
                                error=error
                            />
                        </div>
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Creazione…" } else { "Crea festività italiane" }}
                            </Button>
                        </div>
                    </div>
                    {move || {
                        general_error(error.get(), &["name"])
                            .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                    }}
                    <NoScriptNotice />
                </ActionForm>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Nomi degli altri orari (che una regola può richiamare), senza `name`.
fn other_names(rows: &[ScheduleRow], name: &str) -> Vec<String> {
    rows.iter()
        .filter(|row| row.name != name)
        .map(|row| row.name.clone())
        .collect()
}

/// Creazione (`Routes: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn ScheduleNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let others = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| schedules_list(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match others.await {
                                Ok(rows) => {
                                    view! { <ScheduleNewForm others=other_names(&rows, "") tenant=tenant /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title="Nuovo orario" />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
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

/// Pagina "Nuovo orario": intestazione con Salva e Annulla e il modulo.
#[component]
pub fn ScheduleNewForm(others: Vec<String>, tenant: String) -> impl IntoView {
    let create = ServerAction::<ScheduleCreate>::new();
    let hydrated = use_hydrated();
    let valid = RwSignal::new(true);
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let list_href = format!("/{tenant}/admin/schedules");
    let alert_tenant = tenant.clone();
    view! {
        <EditPageHeader
            title="Nuovo orario"
            form=FORM
            cancel_href=list_href
            pending=create.pending()
            disabled=Signal::derive(move || !hydrated.get() || !valid.get())
        />
        <NoScriptNotice />
        <ActionForm action=create attr:id=FORM>
            <div class="flex flex-col gap-3">
                <SectionCard title="Dati dell'orario">
                    <div class=FORM_GRID>
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| {
                                    view! {
                                        <div class="md:col-span-2">
                                            <ErrorAlert error=error tenant=alert_tenant.clone() />
                                        </div>
                                    }
                                })
                        }}
                        <TextField
                            name="name"
                            label="Nome"
                            required=true
                            autofocus=true
                            pattern="[A-Za-z0-9_]{1,64}"
                            maxlength=64
                            placeholder="ufficio"
                            hint=NAME_HINT
                            error=error
                        />
                        <TextField
                            name="description"
                            label="Descrizione"
                            placeholder="Lun–ven 9–18"
                            hint=DESCRIPTION_HINT
                            error=error
                        />
                    </div>
                </SectionCard>
                <SectionCard title="Regole">
                    <ScheduleRulesEditor initial=Vec::new() others=others valid=valid error=error />
                </SectionCard>
            </div>
        </ActionForm>
    }
    .into_any()
}

/// Dettaglio e modifica (`Routes: Elenco`; modifica ed eliminazione
/// richiedono `Scrittura`).
#[component]
pub fn ScheduleDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let notice = if query.get("creato").is_some() {
        Some("Orario creato.")
    } else if query.get("salvato").is_some() {
        Some("Modifiche salvate.")
    } else {
        None
    };
    let title = format!("Orario {name}");
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| schedule_get(tenant.clone(), name.clone()))
    };
    let preview = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(
            || (),
            move |_| schedule_preview(tenant.clone(), name.clone()),
        )
    };
    let others = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| schedules_list(tenant.clone()))
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let name = name.clone();
                        let title = title.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let preview = preview.await;
                            let others = match others {
                                Some(others) => {
                                    Some(others.await.map(|rows| other_names(&rows, &name)))
                                }
                                None => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <ScheduleEditor
                                            detail=detail
                                            others=others
                                            preview=preview
                                            tenant=tenant
                                            notice=notice
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Orario inesistente"
                                            description=format!(
                                                "L'orario {name} non esiste: potrebbe essere stato eliminato.",
                                            )
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=title />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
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

/// Pagina di un orario esistente: con `Scrittura` (e gli altri orari da
/// richiamare) "Modifica orario …" con Salva e Annulla in alto, le regole e
/// l'eliminazione; altrimenti le regole in sola lettura. Accanto,
/// l'anteprima e chi usa l'orario.
#[component]
pub fn ScheduleEditor(
    detail: ScheduleDetail,
    /// Altri orari per le regole: `Some` solo con `Scrittura`.
    others: Option<Result<Vec<String>, ManageError>>,
    preview: Result<Vec<PreviewDay>, ManageError>,
    tenant: String,
    /// Esito dall'URL (creato, salvato).
    #[prop(optional_no_strip)]
    notice: Option<&'static str>,
) -> impl IntoView {
    let name = detail.name.clone();
    let notice = notice.map(|message| view! { <SuccessNotice message=message /> });
    let side = view! {
        <div class="flex flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <SchedulePreviewCard preview=preview tenant=tenant.clone() />
            <ScheduleUsersCard used_by=detail.used_by.clone() />
        </div>
    };
    let others = match others {
        Some(Ok(others)) => others,
        other => {
            let error = other.and_then(Result::err);
            return view! {
                <PageHeader title=format!("Orario {name}") description=detail.description.clone().unwrap_or_default() />
                {notice}
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                <div class=EDIT_LAYOUT>
                    <ScheduleReadCard detail=detail.clone() />
                    {side}
                </div>
            }
            .into_any();
        }
    };
    let update = ServerAction::<ScheduleUpdate>::new();
    let hydrated = use_hydrated();
    let valid = RwSignal::new(true);
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let list_href = format!("/{tenant}/admin/schedules");
    let (form_tenant, form_name) = (tenant.clone(), name.clone());
    view! {
        <EditPageHeader
            title=format!("Modifica orario {name}")
            subtitle=Signal::stored(detail.description.clone().unwrap_or_default())
            form=FORM
            cancel_href=list_href
            pending=update.pending()
            disabled=Signal::derive(move || !hydrated.get() || !valid.get())
        />
        {notice}
        <div class=EDIT_LAYOUT>
            <ActionForm action=update attr:id=FORM>
                <div class="flex flex-col gap-3">
                    <SectionCard title="Dati dell'orario" description="Le modifiche valgono dopo il salvataggio, dalla prossima chiamata.">
                        <div class=FORM_GRID>
                            <input type="hidden" name="tenant" value=form_tenant />
                            <input type="hidden" name="name" value=form_name.clone() />
                            {move || {
                                general_error(error.get(), FIELDS)
                                    .map(|error| {
                                        view! {
                                            <div class="md:col-span-2">
                                                <ErrorAlert error=error tenant=alert_tenant.clone() />
                                            </div>
                                        }
                                    })
                            }}
                            <ReadOnlyField
                                label="Nome"
                                value=form_name
                                hint="Il nome non si può cambiare: per un nome diverso crea un nuovo orario."
                            />
                            <TextField
                                name="description"
                                label="Descrizione"
                                value=detail.description.clone().unwrap_or_default()
                                placeholder="Lun–ven 9–18"
                                hint=DESCRIPTION_HINT
                                error=error
                            />
                        </div>
                    </SectionCard>
                    <SectionCard title="Regole">
                        <ScheduleRulesEditor initial=detail.rules.clone() others=others valid=valid error=error />
                    </SectionCard>
                </div>
                <NoScriptNotice />
            </ActionForm>
            {side}
            <div class="xl:col-start-1">
                <ScheduleDeleteCard name=name.clone() used_by=detail.used_by.clone() tenant=tenant.clone() />
            </div>
        </div>
    }
    .into_any()
}

/// Regole in sola lettura, una frase per regola.
#[component]
fn ScheduleReadCard(detail: ScheduleDetail) -> impl IntoView {
    let rules = if detail.rules.is_empty() {
        view! { <p class="text-sm text-muted-foreground">"Nessuna regola: l'orario non vale mai."</p> }
            .into_any()
    } else {
        let items = detail
            .rules
            .iter()
            .map(|rule| view! { <li>{schedule_rule_sentence(rule)}</li> })
            .collect_view();
        view! { <ol class="flex list-decimal flex-col gap-1 pl-5 text-sm">{items}</ol> }.into_any()
    };
    view! {
        <SectionCard title="Regole">
            <dl class="mb-3 grid gap-3 sm:grid-cols-2">
                <DetailItem label="Nome">
                    <span class="font-mono">{detail.name.clone()}</span>
                </DetailItem>
                <DetailItem label="Descrizione">{detail.description.clone().unwrap_or_else(|| "—".to_string())}</DetailItem>
            </dl>
            <div data-name="ScheduleRules">{rules}</div>
        </SectionCard>
    }
    .into_any()
}

/// "lun 16/11".
pub fn preview_day_label(day: &PreviewDay) -> String {
    let date = day
        .date
        .get(8..10)
        .zip(day.date.get(5..7))
        .map(|(dd, mm)| format!("{dd}/{mm}"))
        .unwrap_or_else(|| day.date.clone());
    format!("{} {date}", day_short(day.weekday))
}

/// Anteprima dei prossimi giorni (salvati): giorno e fasce in cui l'orario
/// vale, "—" nei giorni in cui non vale.
#[component]
pub fn SchedulePreviewCard(
    preview: Result<Vec<PreviewDay>, ManageError>,
    tenant: String,
) -> impl IntoView {
    let content = match preview {
        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
        Ok(days) => {
            let items = days
                .into_iter()
                .map(|day| {
                    let label = preview_day_label(&day);
                    let (ranges, class) = if day.ranges.is_empty() {
                        ("—".to_string(), "text-muted-foreground")
                    } else {
                        (times_label(&day.ranges), "font-medium")
                    };
                    view! {
                        <li class="flex justify-between gap-3 border-b py-1 last:border-b-0">
                            <span class="font-mono text-muted-foreground">{label}</span>
                            <span class=class>{ranges}</span>
                        </li>
                    }
                })
                .collect_view();
            view! { <ul class="flex flex-col text-sm">{items}</ul> }.into_any()
        }
    };
    view! {
        <SectionCard
            title="Prossimi 14 giorni"
            description="Quando vale l'orario salvato, nel fuso orario del tenant."
        >
            <div data-name="SchedulePreview">{content}</div>
        </SectionCard>
    }
    .into_any()
}

/// Rotte e orari che usano l'orario.
#[component]
fn ScheduleUsersCard(used_by: Vec<String>) -> impl IntoView {
    let content = if used_by.is_empty() {
        view! { <p class="text-sm text-muted-foreground">"Nessuna rotta e nessun orario lo usano."</p> }
            .into_any()
    } else {
        let items = used_by
            .into_iter()
            .map(|name| view! { <li class="font-mono">{name}</li> })
            .collect_view();
        view! { <ul class="flex flex-wrap gap-x-3 gap-y-1 text-sm">{items}</ul> }.into_any()
    };
    view! {
        <SectionCard title="Usato da" description="Rotte con una regola su questo orario e orari che lo richiamano.">
            <div data-name="ScheduleUsers">{content}</div>
        </SectionCard>
    }
    .into_any()
}

/// Conseguenze dell'eliminazione di un orario.
pub const DELETE_DESCRIPTION: &str = "Un orario usato da rotte o da altri orari non si può eliminare: togli prima le regole che lo citano.";

/// Eliminazione con conferma; usato, solo la spiegazione.
#[component]
fn ScheduleDeleteCard(name: String, used_by: Vec<String>, tenant: String) -> impl IntoView {
    if !used_by.is_empty() {
        return view! {
            <SectionCard title="Elimina orario">
                <InfoNotice message=format!(
                    "L'orario è usato da {}: togli prima le regole che lo citano.",
                    used_by.join(", "),
                ) />
            </SectionCard>
        }
        .into_any();
    }
    let delete = ServerAction::<ScheduleDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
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
                        "Elimina orario"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina orario"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare l'orario {name}?")
            blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="l'orario"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
