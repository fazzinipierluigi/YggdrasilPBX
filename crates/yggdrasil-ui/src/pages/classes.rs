//! Pagine delle classi di servizio del tenant: elenco con ricerca e
//! ordinamento; modulo con la descrizione e le rotte in uscita permesse,
//! scelte con le `Checkbox` del registro; interni che usano la classe;
//! eliminazione con conferma. Le classi si vedono con `Routes: Elenco` e si
//! gestiscono con `Routes: Scrittura`.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardSize};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{FieldDescription, FieldError, FieldLegend, FieldLegendVariant};
use crate::pages::extensions::EDIT_LAYOUT;
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField, RowEditButton, SearchBox,
    SectionCard, Sort, SortColumn, SuccessNotice, TextField, clear_search_href, count_label,
    field_error, general_error, grid_sort, matches_search, notice_identifier, shown_label,
    use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ClassCreate, ClassDelete, ClassDetail, ClassRow, ClassUpdate, ManageError,
    RouteOption, class_get, class_route_options, classes_list, current_permissions, join_members,
};
use icons::ShieldCheck;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Campi del modulo di una classe.
const FIELDS: &[&str] = &["name", "description", "allowed_routes"];

/// Id del modulo di una classe (il pulsante "Salva" dell'intestazione lo
/// invia da fuori).
const FORM: &str = "class-form";

pub const NAME_HINT: &str = "Un nome breve, per esempio italia: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare: gli interni citano la classe per nome.";
pub const DESCRIPTION_HINT: &str =
    "Per chi la sceglie, per esempio «Chiamate in Italia, niente estero».";

/// Rotte mostrate per esteso in una riga dell'elenco; oltre, "…".
const ROUTES_PREVIEW: usize = 5;

/// Classe senza rotte permesse.
pub const NO_ROUTES: &str = "Nessuna rotta: solo chiamate interne";

/// Righe da mostrare: quelle che corrispondono alla ricerca (nome,
/// descrizione, rotte), nell'ordine scelto.
pub fn visible_classes(rows: &[ClassRow], query: &str, sort: Sort) -> Vec<ClassRow> {
    let mut visible: Vec<ClassRow> = rows
        .iter()
        .filter(|row| {
            let routes = row.allowed_routes.join(" ");
            matches_search(
                query,
                &[
                    &row.name,
                    row.description.as_deref().unwrap_or_default(),
                    &routes,
                ],
            )
        })
        .cloned()
        .collect();
    visible.sort_by(|a, b| sort.compare((&a.name, &a.name), (&b.name, &b.name)));
    visible
}

/// Anteprima delle rotte permesse: "2 rotte: nazionali, cellulari".
pub fn routes_preview(routes: &[String]) -> String {
    if routes.is_empty() {
        return NO_ROUTES.to_string();
    }
    let mut shown: Vec<&str> = routes
        .iter()
        .take(ROUTES_PREVIEW)
        .map(String::as_str)
        .collect();
    if routes.len() > ROUTES_PREVIEW {
        shown.push("…");
    }
    format!(
        "{}: {}",
        count_label(routes.len(), "rotta", "rotte"),
        shown.join(", ")
    )
}

/// Elenco (`Routes: Elenco`).
#[component]
pub fn ClassesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminata"));
    // Le classi cambiano solo per mano degli utenti: nessun aggiornamento
    // periodico.
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| classes_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/classes/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuova classe" /> }.into_any());
    let grid_tenant = tenant;
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Classi di servizio"
                    description="Quali rotte in uscita può usare un interno. Un interno senza classe le usa tutte."
                    actions=actions
                />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Classe {name} eliminata.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = grid_tenant.clone();
                        let new_href = new_href.clone();
                        data
                            .get()
                            .map(|outcome| match outcome {
                                Ok(rows) => {
                                    view! {
                                        <ClassGrid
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
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Griglia delle classi (o lo stato vuoto con "Nuova classe").
#[component]
pub fn ClassGrid(
    rows: Vec<ClassRow>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
    new_href: String,
    can_write: bool,
) -> impl IntoView {
    let total = rows.len();
    if total == 0 {
        let action = can_write
            .then(|| view! { <NewButton href=new_href label="Nuova classe" /> }.into_any());
        let description = if can_write {
            "Crea una classe per limitare le rotte in uscita di alcuni interni, per esempio per togliere l'estero."
        } else {
            "Non ci sono classi di servizio: ogni interno può usare tutte le rotte in uscita."
        };
        return view! {
            <EmptyState
                title="Nessuna classe di servizio"
                description=description
                icon=view! { <ShieldCheck /> }.into_any()
                action=action
            />
        }
        .into_any();
    }
    let all = StoredValue::new(rows);
    let rows = Signal::derive(move || {
        all.with_value(|rows| visible_classes(rows, &search.get(), sort.get()))
    });
    let shown = move || shown_label(rows.with(Vec::len), total, "classe", "classi");
    let columns = vec![
        GridColumn::new("name", "Nome", 160)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("description", "Descrizione", 240)
            .grow()
            .hideable(),
        GridColumn::new("routes", "Rotte permesse", 280)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(|row: &ClassRow, column: &'static str| match column {
        "name" => row.name.clone().into_any(),
        "description" => row
            .description
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into_any(),
        _ => routes_preview(&row.allowed_routes).into_any(),
    });
    // Il dettaglio si apre con `Routes: Elenco`, lo stesso permesso
    // dell'elenco.
    let detail = move |row: &ClassRow| format!("/{tenant}/admin/classes/{}", row.name);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &ClassRow| Some(detail(row)))
    };
    let actions =
        Arc::new(move |row: &ClassRow| view! { <RowEditButton href=detail(row) /> }.into_any());
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per nome, descrizione o rotta" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
                <span>{format!("Nessuna classe corrisponde a «{}».", query.trim())}</span>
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
            label="Classi di servizio"
            columns=columns
            rows=rows
            row_key=Arc::new(|row: &ClassRow| row.name.clone())
            cell=cell
            row_href=row_href
            actions=actions
            toolbar=toolbar
            empty=empty
        />
    }
    .into_any()
}

/// Valori iniziali del modulo di una classe.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ClassValues {
    name: String,
    description: String,
    allowed_routes: Vec<String>,
}

/// Campi del modulo di una classe (comuni a creazione e modifica): nome e
/// descrizione affiancati, le rotte a tutta larghezza. In modifica il nome
/// è di sola lettura e viaggia in un campo nascosto.
#[component]
fn ClassFields(
    values: ClassValues,
    options: Vec<RouteOption>,
    editing: bool,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let name = if editing {
        view! {
            <input type="hidden" name="name" value=values.name.clone() />
            <ReadOnlyField
                label="Nome"
                value=values.name.clone()
                hint="Il nome non si può cambiare: per un nome diverso crea una nuova classe."
            />
        }
        .into_any()
    } else {
        view! {
            <TextField
                name="name"
                label="Nome"
                required=true
                autofocus=true
                pattern="[A-Za-z0-9_]{1,64}"
                maxlength=64
                placeholder="italia"
                hint=NAME_HINT
                error=error
            />
        }
        .into_any()
    };
    view! {
        {name}
        <TextField
            name="description"
            label="Descrizione"
            value=values.description
            placeholder="Chiamate in Italia"
            hint=DESCRIPTION_HINT
            error=error
        />
        <div class="md:col-span-2">
            <RoutesPicker options=options initial=values.allowed_routes tenant=tenant error=error />
        </div>
    }
    .into_any()
}

/// Rotte in uscita permesse: `Checkbox` del registro, una per rotta, con il
/// pattern accanto, più "Seleziona tutte" e "Deseleziona tutte". Il valore
/// viaggia nel campo nascosto `allowed_routes` (nomi separati da virgole).
#[component]
fn RoutesPicker(
    options: Vec<RouteOption>,
    initial: Vec<String>,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let initial_value = join_members(&initial);
    let selected = RwSignal::new(initial);
    let message = move || field_error(error.get(), "allowed_routes");
    let toggle = move |name: String, on: bool| {
        selected.update(|routes| {
            routes.retain(|route| *route != name);
            if on {
                routes.push(name);
            }
        });
    };
    let names: Vec<String> = options.iter().map(|option| option.name.clone()).collect();
    let list = options
        .into_iter()
        .map(|option| {
            let id = format!("route-{}", option.name);
            let label_id = id.clone();
            let name = option.name.clone();
            let checked_name = option.name.clone();
            let label = format!("{} {}", option.name, option.pattern);
            view! {
                <li>
                    <label for=label_id class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-accent">
                        <Checkbox
                            attr:id=id
                            aria_label=label
                            checked=Signal::derive(move || selected.with(|routes| routes.contains(&checked_name)))
                            on_checked_change=Callback::new(move |on: bool| toggle(name.clone(), on))
                        />
                        <span class="font-mono text-sm">{option.name.clone()}</span>
                        <span class="truncate font-mono text-xs text-muted-foreground">{option.pattern}</span>
                    </label>
                </li>
            }
        })
        .collect_view();
    let has_options = !names.is_empty();
    let all_names = StoredValue::new(names);
    // Le rotte scelte nell'ordine dell'elenco (la priorità delle rotte).
    let ordered = move || {
        all_names.with_value(|names| {
            selected.with(|routes| {
                names
                    .iter()
                    .filter(|name| routes.contains(name))
                    .cloned()
                    .collect::<Vec<_>>()
            })
        })
    };
    let count = move || match selected.with(Vec::len) {
        0 => NO_ROUTES.to_string(),
        1 => "1 rotta scelta".to_string(),
        count => format!("{count} rotte scelte"),
    };
    let routes_href = format!("/{tenant}/admin/outbound-routes");
    view! {
        <fieldset class="flex flex-col gap-2" data-name="RoutesPicker">
            <FieldLegend variant=FieldLegendVariant::Label class="mb-0">"Rotte in uscita permesse"</FieldLegend>
            <input type="hidden"
                name="allowed_routes"
                value=initial_value
                prop:value=move || join_members(&ordered())
            />
            <FieldDescription class="text-xs">
                "Gli interni con questa classe possono chiamare solo i numeri di queste rotte. Senza rotte restano le chiamate interne (interni, code, codici di servizio)."
            </FieldDescription>
            <span class="text-sm" data-name="RoutesCount">{count}</span>
            {if has_options {
                view! {
                    <Card size=CardSize::Sm class="gap-2 rounded-md p-2 shadow-none">
                        <div class="flex flex-wrap items-center gap-2">
                            <Button
                                variant=ButtonVariant::Outline
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| selected.set(all_names.get_value())
                            >
                                "Seleziona tutte"
                            </Button>
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| selected.set(Vec::new())
                            >
                                "Deseleziona tutte"
                            </Button>
                        </div>
                        <ul class="grid max-h-64 overflow-auto sm:grid-cols-2 xl:grid-cols-3">{list}</ul>
                    </Card>
                }
                    .into_any()
            } else {
                view! {
                    <p class="text-sm text-muted-foreground">
                        "Non ci sono rotte in uscita da permettere: "
                        <a class="underline underline-offset-4" href=routes_href rel="external">
                            "crea prima le rotte"
                        </a>
                        "."
                    </p>
                }
                    .into_any()
            }}
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </fieldset>
    }
    .into_any()
}

/// Creazione (`Routes: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn ClassNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| class_route_options(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => view! { <ClassNewForm options=options tenant=tenant /> }.into_any(),
                                Err(error) => {
                                    view! {
                                        <PageHeader title="Nuova classe" />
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

/// Pagina "Nuova classe": intestazione con Salva e Annulla e il modulo.
#[component]
pub fn ClassNewForm(options: Vec<RouteOption>, tenant: String) -> impl IntoView {
    let create = ServerAction::<ClassCreate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let list_href = format!("/{tenant}/admin/classes");
    let alert_tenant = tenant.clone();
    let values = ClassValues {
        name: String::new(),
        description: String::new(),
        allowed_routes: Vec::new(),
    };
    view! {
        <EditPageHeader
            title="Nuova classe"
            form=FORM
            cancel_href=list_href
            pending=create.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        <NoScriptNotice />
        <ActionForm action=create attr:id=FORM>
            <SectionCard title="Dati della classe">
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
                    <ClassFields values=values options=options editing=false tenant=tenant error=error />
                </div>
            </SectionCard>
        </ActionForm>
    }
    .into_any()
}

/// Dettaglio e modifica (`Routes: Elenco`; modifica ed eliminazione
/// richiedono `Scrittura`).
#[component]
pub fn ClassDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let created = use_query_map().read_untracked().get("creata").is_some();
    let title = format!("Classe {name}");
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| class_get(tenant.clone(), name.clone()))
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| class_route_options(tenant.clone()))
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
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <ClassEditor
                                            detail=detail
                                            options=options
                                            tenant=tenant
                                            created=created
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Classe inesistente"
                                            description=format!(
                                                "La classe {name} non esiste: potrebbe essere stata eliminata.",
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

/// Pagina di una classe esistente: con `Scrittura` (e le rotte da
/// scegliere) "Modifica classe …" con Salva e Annulla in alto e
/// l'eliminazione in fondo; altrimenti la classe in sola lettura. Accanto,
/// gli interni che la usano.
#[component]
pub fn ClassEditor(
    detail: ClassDetail,
    /// Rotte per il modulo: `Some` solo con `Scrittura`.
    options: Option<Result<Vec<RouteOption>, ManageError>>,
    tenant: String,
    /// Appena creata (`?creata`): l'avviso.
    #[prop(optional)]
    created: bool,
) -> impl IntoView {
    let name = detail.name.clone();
    let notice = move || created.then(|| view! { <SuccessNotice message="Classe creata." /> });
    let side = view! {
        <div class="flex flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <ClassExtensionsCard detail=detail.clone() tenant=tenant.clone() />
        </div>
    };
    let options = match options {
        Some(Ok(options)) => options,
        other => {
            let error = other.and_then(Result::err);
            return view! {
                <PageHeader title=format!("Classe {name}") description=detail.description.clone().unwrap_or_default() />
                {notice()}
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                <div class=EDIT_LAYOUT>
                    <ClassReadCard detail=detail />
                    {side}
                </div>
            }
            .into_any();
        }
    };
    let update = ServerAction::<ClassUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    // La descrizione accanto al titolo segue l'ultimo salvataggio.
    let subtitle = RwSignal::new(detail.description.clone().unwrap_or_default());
    let sent: StoredValue<Option<String>> = StoredValue::new(None);
    Effect::new(move |_| {
        if let Some(input) = update.input().get() {
            sent.set_value(Some(input.description));
        }
    });
    Effect::new(move |_| {
        if matches!(update.value().get(), Some(Ok(())))
            && let Some(saved) = sent.get_value()
        {
            subtitle.set(saved.trim().to_string());
        }
    });
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    let list_href = format!("/{tenant}/admin/classes");
    let (fields_tenant, delete_tenant) = (tenant.clone(), tenant.clone());
    let values = ClassValues {
        name: detail.name.clone(),
        description: detail.description.clone().unwrap_or_default(),
        allowed_routes: detail.allowed_routes,
    };
    view! {
        <EditPageHeader
            title=format!("Modifica classe {name}")
            subtitle=Signal::derive(move || subtitle.get())
            form=FORM
            cancel_href=list_href
            pending=pending
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice()}
        <div class=EDIT_LAYOUT>
            <ActionForm action=update attr:id=FORM>
                <SectionCard title="Dati della classe" description="Le modifiche valgono dalla prossima chiamata.">
                    <div class=FORM_GRID>
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            saved()
                                .then(|| {
                                    view! {
                                        <div class="md:col-span-2">
                                            <SuccessNotice message="Modifiche salvate." />
                                        </div>
                                    }
                                })
                        }}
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
                        <ClassFields values=values options=options editing=true tenant=fields_tenant error=error />
                    </div>
                </SectionCard>
                <NoScriptNotice />
            </ActionForm>
            {side}
            <div class="xl:col-start-1">
                <ClassDeleteCard name=name tenant=delete_tenant />
            </div>
        </div>
    }
    .into_any()
}

/// Classe in sola lettura.
#[component]
fn ClassReadCard(detail: ClassDetail) -> impl IntoView {
    let routes = if detail.allowed_routes.is_empty() {
        view! { <span class="text-muted-foreground">{NO_ROUTES}</span> }.into_any()
    } else {
        let items = detail
            .allowed_routes
            .into_iter()
            .map(|route| view! { <li class="font-mono">{route}</li> })
            .collect_view();
        view! { <ul class="flex flex-col gap-1">{items}</ul> }.into_any()
    };
    view! {
        <SectionCard title="Dati della classe">
            <dl class="grid gap-3 sm:grid-cols-3">
                <DetailItem label="Nome">
                    <span class="font-mono">{detail.name}</span>
                </DetailItem>
                <DetailItem label="Descrizione">{detail.description.unwrap_or_else(|| "—".to_string())}</DetailItem>
                <DetailItem label="Rotte in uscita permesse">{routes}</DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Interni che usano la classe: i numeri (collegati con
/// `Extensions: Lettura`) o, a chi non vede gli interni, quanti sono.
#[component]
fn ClassExtensionsCard(detail: ClassDetail, tenant: String) -> impl IntoView {
    let link = current_permissions().extensions >= AccessLevel::Lettura;
    let content = if !detail.extensions.is_empty() {
        let items = detail
            .extensions
            .into_iter()
            .map(|number| {
                if link {
                    let href = format!("/{tenant}/admin/extensions/{number}");
                    view! {
                        <li>
                            <a class="font-mono underline-offset-4 hover:underline" href=href rel="external">
                                {number}
                            </a>
                        </li>
                    }
                    .into_any()
                } else {
                    view! { <li class="font-mono">{number}</li> }.into_any()
                }
            })
            .collect_view();
        view! { <ul class="flex flex-wrap gap-x-3 gap-y-1 text-sm">{items}</ul> }.into_any()
    } else if detail.hidden_extensions > 0 {
        view! {
            <p class="text-sm text-muted-foreground">
                {format!(
                    "{} che non puoi vedere.",
                    count_label(detail.hidden_extensions as usize, "interno", "interni"),
                )}
            </p>
        }
        .into_any()
    } else {
        view! { <p class="text-sm text-muted-foreground">"Nessun interno usa questa classe."</p> }
            .into_any()
    };
    view! {
        <SectionCard
            title="Interni con questa classe"
            description="La classe si assegna dalla pagina dell'interno, nella sezione «Dispositivi e reperibilità»."
        >
            <div data-name="ClassExtensions">{content}</div>
        </SectionCard>
    }
    .into_any()
}

/// Conseguenze dell'eliminazione di una classe.
pub const DELETE_DESCRIPTION: &str = "Una classe assegnata a degli interni non si può eliminare: togli prima la classe dagli interni che la usano.";

/// Eliminazione con conferma; il server la rifiuta se degli interni usano
/// la classe, con il loro elenco.
#[component]
fn ClassDeleteCard(name: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<ClassDelete>::new();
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
                        "Elimina classe"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina classe"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare la classe {name}?")
            blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="la classe"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
