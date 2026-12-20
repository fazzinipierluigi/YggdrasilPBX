//! Editor dei passi comune ad attuatori e instradamenti dinamici (Fase 5,
//! pezzo 2 spec §18 e pezzo 3 spec §17, Ruling 12): la scheda «Passi» di
//! `/{t}/admin/actuators/{id}` e di `/{t}/admin/dynamic-routes/{id}`.
//! Riceve i passi, le scelte, la funzione di salvataggio e la modalità
//! ([`FlowKind`]); in modalità instradamento mostra in più l'avviso del
//! §17.1 (sempre visibile, non chiudibile), i rami che finiscono senza
//! destinazione (con il bordo d'avviso sull'ultimo passo del ramo), il segno
//! «Scrive?» sulle richieste che non sono `GET`/`HEAD` e la nota del passo
//! «Riaggancia».
//!
//! I passi sono una lista con i rami annidati (`Allora` e `Altrimenti` di
//! una condizione, `In caso di errore` di una richiesta HTTP). La lista
//! mostra una riga per passo (tipo e riassunto) con i pulsanti per
//! spostarlo, modificarlo e toglierlo, e in fondo a ogni lista il pulsante
//! «Aggiungi passo»; i campi di un passo si scrivono in un solo `Sheet`
//! (uno per tipo di passo), che «Applica» chiude riscrivendo il passo nella
//! lista. «Salva» invia la lista intera: con passi non validi il server
//! risponde le righe d'errore col percorso del passo
//! («Passo 3 → Allora → passo 1: …»), mostrate sopra la lista.
//!
//! Il valore di una credenziale non è mai nella pagina: un passo porta solo
//! l'identificatore, e la lista delle credenziali mostra nome e tipo.

use crate::actuators as texts;
use crate::actuators::{
    add_step, format_conditions, format_extracts, format_fields, format_headers, move_step,
    parse_conditions, parse_extracts, parse_fields, parse_headers, remove_step, replace_step,
    step_at, step_kind, step_kind_label, step_summary,
};
use crate::components::ui::alert::{AlertDescription, AlertTitle};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::sheet::{
    Sheet, SheetBody, SheetClose, SheetContent, SheetContext, SheetDescription, SheetHeader,
    SheetTitle, SheetTrigger,
};
use crate::components::ui::switch::Switch;
use crate::components::ui::textarea::Textarea;
use crate::dynamic_routes as route_texts;
use crate::pages::destination::DestinationEditor;
use crate::pages::go;
use crate::pages::manage::{
    DestructiveAlert, ErrorAlert, WARNING_ALERT_CLASS, WarningAlert, general_error, use_hydrated,
};
use crate::pages::scripts::SandboxAlert;
use crate::scripts as script_texts;
use crate::server::{
    AccessLevel, DestinationChoices, ManageError, ScriptChoices, SecretChoice, StepIssueRow,
    current_permissions, ui_script_choices,
};
use icons::{ArrowDown, ArrowUp, Pencil, Plus, Trash2};
use leptos::prelude::*;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use yggdrasil_wire::flow::{
    AuthMode, HttpAuth, HttpBody, HttpStep, IfStep, Match, PlayStep, ReadDigitsStep, ScriptStep,
    SetStep, Step, Terminator, WaitStep,
};

/// Il tipo di flusso dell'editor: cambia il significato della fine di una
/// sequenza e quindi gli avvisi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowKind {
    /// Attuatore: la fine della sequenza riaggancia (o l'audio d'errore).
    Actuator,
    /// Instradamento dinamico: la fine senza «Vai a» porta al ripiego.
    DynamicRoute,
}

impl FlowKind {
    /// La lista principale vuota.
    fn no_steps(self) -> &'static str {
        match self {
            FlowKind::Actuator => texts::NO_STEPS,
            FlowKind::DynamicRoute => route_texts::NO_STEPS,
        }
    }
}

/// Esito di un salvataggio dei passi: righe vuote se salvati, altrimenti le
/// righe del 422.
pub type SaveFuture = Pin<Box<dyn Future<Output = Result<Vec<StepIssueRow>, ManageError>> + Send>>;

/// Salva la lista intera dei passi: tenant, id del flusso e passi.
pub type SaveSteps = fn(String, String, Vec<Step>) -> SaveFuture;

/// Chiave del pannello laterale dei campi di un passo, aperto da «Modifica»
/// di ogni riga (un solo pannello, fuori dalla lista).
const SHEET_KEY: &str = "sheet:step";

/// Come un passo nuovo torna alla lista dopo «Applica».
type BuildFn = Arc<dyn Fn() -> Result<Step, String> + Send + Sync>;

/// Gli script da scegliere nel passo `script` e lo stato dell'isolamento,
/// solo a chi ha `Scripts: Elenco` (altrimenti l'identificatore si
/// scrive).
type ScriptsData = Option<OnceResource<Result<ScriptChoices, ManageError>>>;

/// Dati per scegliere gli elementi dei passi: credenziali, audio, interni,
/// classi, destinazioni e script.
#[derive(Clone)]
struct EditorData {
    secrets: Option<Vec<SecretChoice>>,
    choices: DestinationChoices,
    scripts: ScriptsData,
}

/// La lista contiene un passo `script`, anche in un ramo.
fn has_script_step(steps: &[Step]) -> bool {
    let mut found = false;
    yggdrasil_wire::flow::walk_steps(steps, &mut |_, step| {
        found |= matches!(step, Step::Script(_));
    });
    found
}

/// Il pannello dei campi, visto da una riga della lista.
#[derive(Clone, Copy)]
struct ListCtx {
    steps: RwSignal<Vec<Step>>,
    /// Percorso del passo in modifica e numero progressivo dell'apertura (il
    /// pannello si ricostruisce a ogni apertura, anche dello stesso passo).
    selected: RwSignal<Option<(String, u32)>>,
    can_write: bool,
    kind: FlowKind,
}

/// Apre il pannello dei campi (il `SheetTrigger` nascosto con la chiave).
fn open_sheet() {
    use wasm_bindgen::JsCast;
    let trigger = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector(&format!("[data-row-dialog=\"{SHEET_KEY}\"]"))
                .ok()
                .flatten()
        })
        .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok());
    if let Some(trigger) = trigger {
        trigger.click();
    }
}

/// Chiude il pannello `target` (il suo pulsante di chiusura).
fn close_sheet(target: &str) {
    use wasm_bindgen::JsCast;
    let close = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector(&format!("[data-sheet-close=\"{target}\"]"))
                .ok()
                .flatten()
        })
        .and_then(|close| close.dyn_into::<web_sys::HtmlElement>().ok());
    if let Some(close) = close {
        close.click();
    }
}

// ------------------------------------------------------- campi comuni ----

/// Una casella con la sua etichetta (`label for`) e la spiegazione: `Checkbox`
/// e `FieldLabel` di rust-ui, nessun `<label>` nativo. La usano i webhook e
/// gli script.
#[component]
pub fn CheckRow(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    #[prop(optional, into)] description: String,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] disabled: Signal<bool>,
    on_change: Callback<bool>,
) -> impl IntoView {
    view! {
        <div class="flex items-start gap-2 rounded-md px-2 py-1">
            <Checkbox
                attr:id=id.clone()
                aria_label=label.clone()
                checked=checked
                disabled=disabled
                on_checked_change=on_change
            />
            <div class="flex min-w-0 flex-col">
                <FieldLabel html_for=id class="font-mono">{label}</FieldLabel>
                {(!description.is_empty())
                    .then(|| view! { <FieldDescription class="text-xs">{description}</FieldDescription> })}
            </div>
        </div>
    }
    .into_any()
}

/// Campo di testo di una riga: etichetta, suggerimento ed errore.
#[component]
pub fn TextRow(
    #[prop(into)] id: String,
    label: &'static str,
    value: RwSignal<String>,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional)] required: bool,
    #[prop(default = InputType::Text)] kind: InputType,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional, into)] error: Signal<Option<String>>,
) -> impl IntoView {
    let invalid = move || {
        if error.get().is_some() {
            "true"
        } else {
            "false"
        }
    };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Input
                id=id
                r#type=kind
                required=required
                autocomplete="off"
                placeholder=placeholder.unwrap_or_default()
                bind_value=value
                attr:aria-invalid=invalid
            />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || error.get().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Campo di testo su più righe.
#[component]
pub fn AreaRow(
    #[prop(into)] id: String,
    label: &'static str,
    value: RwSignal<String>,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(default = 4)] rows: u32,
    #[prop(optional, into)] error: Signal<Option<String>>,
) -> impl IntoView {
    let invalid = move || {
        if error.get().is_some() {
            "true"
        } else {
            "false"
        }
    };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Textarea id=id rows=rows bind_value=value attr:aria-invalid=invalid />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || error.get().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Menu a tendina (`SelectNative`) legato a un segnale.
#[component]
pub fn ChoiceRow(
    #[prop(into)] id: String,
    label: &'static str,
    options: Vec<(String, String)>,
    value: RwSignal<String>,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional, into)] error: Signal<Option<String>>,
) -> impl IntoView {
    let current = value.get_untracked();
    let on_change =
        Callback::new(move |event: leptos::ev::Event| value.set(event_target_value(&event)));
    let items = options
        .into_iter()
        .map(|(option, text)| {
            let chosen = option == current;
            view! {
                <option value=option selected=chosen>
                    {text}
                </option>
            }
        })
        .collect_view();
    let invalid = move || {
        if error.get().is_some() {
            "true"
        } else {
            "false"
        }
    };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <SelectNative id=id value=value.read_only() on_change=on_change>
                {items}
            </SelectNative>
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || error.get().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Interruttore con etichetta e spiegazione, legato a un segnale.
#[component]
pub fn SwitchRow(
    #[prop(into)] id: String,
    label: &'static str,
    description: &'static str,
    value: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <Field class="gap-1.5">
            <span class="flex items-center gap-3">
                // Il gestore sta solo attorno all'interruttore: il clic
                // sull'etichetta arriva qui una volta sola, come clic
                // sintetico del pulsante, e non anche dall'etichetta.
                <span data-name="SwitchToggle" on:click=move |_| value.update(|on| *on = !*on)>
                    <Switch id=id.clone() checked=value.get_untracked() aria_label=label />
                </span>
                <FieldLabel html_for=id>{label}</FieldLabel>
            </span>
            <FieldDescription class="text-xs">{description}</FieldDescription>
        </Field>
    }
    .into_any()
}

/// Un elenco di opzioni più la voce vuota; il valore attuale resta fra le
/// scelte, segnato se non esiste più.
pub fn with_empty(
    empty: &str,
    options: Vec<(String, String)>,
    current: &str,
) -> Vec<(String, String)> {
    let mut list = vec![(String::new(), empty.to_string())];
    if !current.is_empty() && !options.iter().any(|(value, _)| value == current) {
        list.push((current.to_string(), format!("{current} (non esiste)")));
    }
    list.extend(options);
    list
}

/// Scelta di un audio della libreria: un menu se chi guarda vede la
/// libreria, altrimenti il nome da scrivere.
#[component]
fn SoundRow(
    #[prop(into)] id: String,
    label: &'static str,
    value: RwSignal<String>,
    choices: StoredValue<DestinationChoices>,
    #[prop(optional)] optional: bool,
    hint: &'static str,
) -> impl IntoView {
    let sounds = choices.with_value(|choices| choices.sounds.clone());
    match sounds {
        Some(sounds) => {
            let current = value.get_untracked();
            let options: Vec<(String, String)> = sounds
                .into_iter()
                .map(|sound| (sound.number.clone(), sound.label()))
                .collect();
            let options = if optional {
                with_empty(texts::CHOICE_NONE, options, &current)
            } else {
                let mut list = options;
                if !current.is_empty() && !list.iter().any(|(value, _)| *value == current) {
                    list.insert(0, (current.clone(), format!("{current} (non esiste)")));
                }
                if current.is_empty() {
                    list.insert(0, (String::new(), "Scegli un audio".to_string()));
                }
                list
            };
            view! { <ChoiceRow id=id label=label options=options value=value hint=hint /> }
                .into_any()
        }
        None => view! { <TextRow id=id label=label value=value hint=hint /> }.into_any(),
    }
}

// -------------------------------------------------------------- editor ----

/// La scheda «Passi»: elenco con rami, pannello dei campi e «Salva».
#[component]
pub fn FlowStepsEditor(
    tenant: String,
    /// Identificatore del flusso, per il salvataggio.
    id: String,
    steps: Vec<Step>,
    /// Segnalazioni sulle credenziali (testo senza valori).
    problems: Vec<String>,
    can_write: bool,
    /// Chi guarda ha `Vault: Scrittura`.
    can_use_secrets: bool,
    secrets: Option<Vec<SecretChoice>>,
    choices: DestinationChoices,
    kind: FlowKind,
    save: SaveSteps,
    done_href: String,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let steps = RwSignal::new(steps);
    let selected: RwSignal<Option<(String, u32)>> = RwSignal::new(None);
    let ctx = ListCtx {
        steps,
        selected,
        can_write,
        kind,
    };
    let scripts: ScriptsData = (current_permissions().scripts >= AccessLevel::Elenco)
        .then(|| OnceResource::new(ui_script_choices(tenant.clone())));
    let data = StoredValue::new(EditorData {
        secrets,
        choices,
        scripts,
    });
    // L'avviso dell'isolamento (§10.6) in cima, se un passo `script` c'è e
    // gli script non possono girare.
    let sandbox_alert = scripts.map(|resource| {
        view! {
            <Suspense fallback=|| ()>
                {move || {
                    let present = steps.with(|steps| has_script_step(steps));
                    Suspend::new(async move {
                        match resource.await {
                            Ok(choices) if present => {
                                view! { <SandboxAlert sandbox=choices.sandbox /> }.into_any()
                            }
                            _ => ().into_any(),
                        }
                    })
                }}
            </Suspense>
        }
    });
    let save = {
        let (tenant, id) = (tenant.clone(), id.clone());
        Action::new(move |_: &()| save(tenant.clone(), id.clone(), steps.get_untracked()))
    };
    let pending = save.pending();
    let outcome = move || save.value().get();
    let rows = Signal::derive(move || match outcome() {
        Some(Ok(rows)) => rows,
        _ => Vec::new(),
    });
    let error = Signal::derive(move || outcome().and_then(Result::err));
    Effect::new(move |_| {
        if let Some(Ok(rows)) = save.value().get()
            && rows.is_empty()
        {
            go(&done_href);
        }
    });
    let problems_alert = (!problems.is_empty()).then(|| {
        let items = problems
            .into_iter()
            .map(|problem| view! { <li>{problem}</li> })
            .collect_view();
        view! {
            <WarningAlert attr:role="status" attr:data-name="ActuatorProblems">
                <AlertTitle>{texts::PROBLEMS_TITLE}</AlertTitle>
                <ul class="col-start-2 mt-1 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
            </WarningAlert>
        }
    });
    // In modalità instradamento: l'avviso del §17.1, sempre visibile e
    // senza chiusura, e i rami aperti ricalcolati a ogni modifica.
    let route = kind == FlowKind::DynamicRoute;
    let notice = route.then(|| {
        view! {
            <WarningAlert attr:role="note" attr:data-name="RouteNotice">
                <AlertTitle>{route_texts::NOTICE_TITLE}</AlertTitle>
                <AlertDescription>{route_texts::NOTICE_TEXT}</AlertDescription>
            </WarningAlert>
        }
    });
    let open_alert = move || {
        if !route {
            return None;
        }
        let open = steps.with(|steps| route_texts::open_ends(steps));
        (!open.is_empty()).then(|| {
            let items = open
                .iter()
                .map(|path| view! { <li>{route_texts::open_end_label(path)}</li> })
                .collect_view();
            view! {
                <WarningAlert attr:role="status" attr:data-name="OpenEnds">
                    <AlertTitle>{route_texts::OPEN_ENDS_TITLE}</AlertTitle>
                    <ul class="col-start-2 mt-1 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
                </WarningAlert>
            }
        })
    };
    let login = tenant.clone();
    let list = move || {
        let snapshot = steps.get();
        let open = if route {
            route_texts::open_ends(&snapshot)
        } else {
            Vec::new()
        };
        if snapshot.is_empty() {
            return view! {
                <p class="text-sm text-muted-foreground" data-name="NoSteps">
                    {kind.no_steps()}
                </p>
                {add_control(ctx, String::new())}
            }
            .into_any();
        }
        view! { {render_list(&snapshot, "", ctx, &open)} {add_control(ctx, String::new())} }
            .into_any()
    };
    // Senza `Vault: Scrittura` i passi con una credenziale non si salvano
    // (Ruling P6): la nota lo dice anche a chi vede l'elenco.
    let secrets_note = (can_write && !can_use_secrets).then(|| {
        view! {
            <p class="text-xs text-muted-foreground" data-name="NoSecretsList">
                {texts::NO_SECRETS_LIST}
            </p>
        }
    });
    let save_button = can_write.then(|| {
        view! {
            <div class="flex justify-end">
                <Button
                    attr:r#type="button"
                    attr:data-name="SaveSteps"
                    attr:disabled=move || !hydrated.get() || pending.get()
                    on:click=move |_| {
                        save.dispatch(());
                    }
                >
                    {texts::SAVE}
                </Button>
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-3" data-name="StepsEditor">
            {notice}
            {sandbox_alert}
            <div class="flex flex-col gap-1">
                <h2 class="text-base font-semibold">{texts::STEPS_TITLE}</h2>
                <p class="text-sm text-muted-foreground">{texts::STEPS_DESCRIPTION}</p>
            </div>
            {problems_alert}
            {open_alert}
            <IssueRows rows=rows />
            {move || {
                general_error(error.get(), &["steps"])
                    .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
            }}
            {secrets_note}
            {list}
            {save_button}
            <StepSheet ctx=ctx data=data />
        </div>
    }
    .into_any()
}

/// Le righe del 422 dei passi, ognuna al suo percorso.
#[component]
fn IssueRows(#[prop(into)] rows: Signal<Vec<StepIssueRow>>) -> impl IntoView {
    move || {
        let rows = rows.get();
        (!rows.is_empty()).then(|| {
            let items = rows
                .into_iter()
                .map(|row| view! { <li>{texts::issue_label(&row.path, &row.message)}</li> })
                .collect_view();
            view! {
                <DestructiveAlert attr:role="alert" attr:data-name="StepIssues">
                    <AlertTitle>{texts::ROWS_TITLE}</AlertTitle>
                    <AlertDescription>{texts::ROWS_DESCRIPTION}</AlertDescription>
                    <ul class="col-start-2 mt-1 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
                </DestructiveAlert>
            }
        })
    }
}

/// Una lista di passi: una riga per passo, con i rami annidati. `open`: le
/// liste che finiscono senza destinazione (solo in modalità instradamento);
/// l'ultimo passo di una di queste porta il bordo d'avviso.
fn render_list(items: &[Step], list: &str, ctx: ListCtx, open: &[String]) -> AnyView {
    let open_list = open.iter().any(|path| path == list);
    let rows = items
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let path = if list.is_empty() {
                index.to_string()
            } else {
                format!("{list}.{index}")
            };
            let open_end = open_list && index + 1 == items.len();
            render_row(step, &path, index + 1, ctx, open, open_end)
        })
        .collect_view();
    view! { <ol class="flex flex-col gap-2" data-name="StepList">{rows}</ol> }.into_any()
}

/// Un ramo (`Allora`, `Altrimenti`, `In caso di errore`) con i suoi passi e
/// il pulsante per aggiungerne.
fn render_branch(
    title: &'static str,
    items: &[Step],
    list: String,
    ctx: ListCtx,
    open: &[String],
) -> AnyView {
    // Un ramo vuoto e aperto: il bordo d'avviso sta sul ramo stesso.
    let empty_open = items.is_empty() && open.contains(&list);
    let body = if items.is_empty() {
        view! { <p class="text-xs text-muted-foreground">{texts::NO_BRANCH_STEPS}</p> }.into_any()
    } else {
        render_list(items, &list, ctx, open)
    };
    let class = if empty_open {
        format!("flex flex-col gap-2 border-l-2 pl-3 {WARNING_ALERT_CLASS}")
    } else {
        "flex flex-col gap-2 border-l-2 border-border pl-3".to_string()
    };
    view! {
        <div
            class=class
            data-name="StepBranch"
            data-branch=title
            data-open-end=empty_open.then_some("true")
        >
            <span class="text-xs font-medium text-muted-foreground">{title}</span>
            {body}
            {add_control(ctx, list)}
        </div>
    }
    .into_any()
}

fn render_row(
    step: &Step,
    path: &str,
    number: usize,
    ctx: ListCtx,
    open: &[String],
    open_end: bool,
) -> AnyView {
    let kind = step_kind(step);
    let summary = step_summary(step);
    let title_text = summary.clone();
    let branches = match step {
        Step::If(branch) => Some(
            view! {
                {render_branch(texts::BRANCH_THEN, &branch.then, format!("{path}.then"), ctx, open)}
                {render_branch(texts::BRANCH_ELSE, &branch.else_, format!("{path}.else"), ctx, open)}
            }
            .into_any(),
        ),
        Step::Http(http) => Some(render_branch(
            texts::BRANCH_ON_ERROR,
            &http.on_error,
            format!("{path}.on_error"),
            ctx,
            open,
        )),
        // Il ramo c'è solo con il gestore acceso (`on_error` presente).
        Step::Script(script) => script.on_error.as_ref().map(|on_error| {
            render_branch(
                texts::BRANCH_ON_ERROR,
                on_error,
                format!("{path}.on_error"),
                ctx,
                open,
            )
        }),
        _ => None,
    };
    // In un instradamento una richiesta che può scrivere è segnata.
    let writes = (ctx.kind == FlowKind::DynamicRoute && route_texts::writes(step)).then(|| {
        view! {
            <Badge
                variant=BadgeVariant::Outline
                class=WARNING_ALERT_CLASS
                attr:title=route_texts::WRITES_BADGE_HINT
                attr:data-name="WritesBadge"
            >
                {route_texts::WRITES_BADGE}
            </Badge>
        }
    });
    let row_class = if open_end {
        format!("flex flex-col gap-2 rounded-lg border bg-card p-2 {WARNING_ALERT_CLASS}")
    } else {
        "flex flex-col gap-2 rounded-lg border bg-card p-2".to_string()
    };
    let controls = ctx.can_write.then(|| {
        let (up, down, edit, remove) = (
            path.to_string(),
            path.to_string(),
            path.to_string(),
            path.to_string(),
        );
        view! {
            <div class="flex shrink-0 items-center gap-1">
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Icon
                    attr:r#type="button"
                    attr:title=texts::MOVE_UP
                    on:click=move |_| {
                        ctx.steps.update(|steps| {
                            move_step(steps, &up, true);
                        })
                    }
                >
                    <ArrowUp />
                    <span class="sr-only">{texts::MOVE_UP}</span>
                </Button>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Icon
                    attr:r#type="button"
                    attr:title=texts::MOVE_DOWN
                    on:click=move |_| {
                        ctx.steps.update(|steps| {
                            move_step(steps, &down, false);
                        })
                    }
                >
                    <ArrowDown />
                    <span class="sr-only">{texts::MOVE_DOWN}</span>
                </Button>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Icon
                    attr:r#type="button"
                    attr:title=texts::EDIT_STEP
                    on:click=move |_| {
                        let next = ctx
                            .selected
                            .with_untracked(|selected| selected.as_ref().map_or(0, |(_, n)| *n))
                            + 1;
                        ctx.selected.set(Some((edit.clone(), next)));
                        open_sheet();
                    }
                >
                    <Pencil />
                    <span class="sr-only">{texts::EDIT_STEP}</span>
                </Button>
                <Button
                    variant=ButtonVariant::Destructive
                    size=ButtonSize::Icon
                    attr:r#type="button"
                    attr:title=texts::REMOVE_STEP
                    on:click=move |_| {
                        ctx.steps.update(|steps| {
                            remove_step(steps, &remove);
                        })
                    }
                >
                    <Trash2 />
                    <span class="sr-only">{texts::REMOVE_STEP}</span>
                </Button>
            </div>
        }
    });
    view! {
        <li
            class=row_class
            data-name="StepRow"
            data-path=path.to_string()
            data-kind=kind
            data-open-end=open_end.then_some("true")
        >
            <div class="flex items-center gap-2">
                <Badge variant=BadgeVariant::Outline>{number}</Badge>
                <Badge variant=BadgeVariant::Secondary>{step_kind_label(kind)}</Badge>
                {writes}
                <span class="min-w-0 flex-1 truncate text-sm" title=title_text>
                    {summary}
                </span>
                {controls}
            </div>
            {branches}
        </li>
    }
    .into_any()
}

/// «Aggiungi passo» in fondo a una lista: il tipo e il pulsante.
fn add_control(ctx: ListCtx, list: String) -> AnyView {
    if !ctx.can_write {
        return ().into_any();
    }
    view! { <AddStep ctx=ctx list=list /> }.into_any()
}

#[component]
fn AddStep(ctx: ListCtx, list: String) -> impl IntoView {
    let kind = RwSignal::new(texts::STEP_KINDS[0].0.to_string());
    let on_change =
        Callback::new(move |event: leptos::ev::Event| kind.set(event_target_value(&event)));
    let options = texts::STEP_KINDS
        .iter()
        .map(|(code, label)| view! { <option value=*code>{*label}</option> })
        .collect_view();
    let id = format!("add-step-{}", if list.is_empty() { "root" } else { &list });
    // In un instradamento «Riaggancia» chiude la chiamata senza
    // destinazione: la nota compare quando lo si sceglie.
    let route = ctx.kind == FlowKind::DynamicRoute;
    let hangup_note = move || {
        (route && kind.with(|kind| kind == "hangup")).then(|| {
            view! {
                <span class="text-xs text-muted-foreground" data-name="HangupNote">
                    {route_texts::HANGUP_NOTE}
                </span>
            }
        })
    };
    view! {
        <div class="flex flex-wrap items-center gap-2" data-name="AddStep">
            <div class="w-52">
                <SelectNative id=id value=kind.read_only() on_change=on_change>
                    {options}
                </SelectNative>
            </div>
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                on:click=move |_| {
                    let chosen = kind.get_untracked();
                    ctx.steps.update(|steps| {
                        add_step(steps, &list, &chosen);
                    })
                }
            >
                <Plus />
                {texts::ADD_STEP}
            </Button>
            {hangup_note}
        </div>
    }
    .into_any()
}

// --------------------------------------------------- pannello dei campi ----

/// Il pannello laterale dei campi del passo scelto.
#[component]
fn StepSheet(ctx: ListCtx, data: StoredValue<EditorData>) -> impl IntoView {
    view! {
        <Sheet>
            <SheetTrigger
                class="hidden"
                attr:tabindex="-1"
                attr:aria-hidden="true"
                attr:data-row-dialog=SHEET_KEY
            >
                ""
            </SheetTrigger>
            <SheetContent class="w-full max-w-xl">
                <SheetHeader class="px-0 pt-0">
                    <SheetTitle>{texts::EDIT_STEP}</SheetTitle>
                    <SheetDescription>{texts::STEPS_DESCRIPTION}</SheetDescription>
                </SheetHeader>
                <SheetBody>
                    {move || {
                        let (path, _) = ctx.selected.get()?;
                        let step = ctx.steps.with_untracked(|steps| step_at(steps, &path).cloned())?;
                        Some(view! { <StepForm path=path step=step ctx=ctx data=data /> })
                    }}
                </SheetBody>
            </SheetContent>
        </Sheet>
    }
    .into_any()
}

/// I campi del tipo di passo.
#[component]
fn StepForm(
    path: String,
    step: Step,
    ctx: ListCtx,
    data: StoredValue<EditorData>,
) -> impl IntoView {
    let id = format!("step-{}", path.replace('.', "-"));
    let kind = step_kind(&step);
    let title = step_kind_label(kind);
    let (form, build): (AnyView, BuildFn) = match step {
        Step::Http(step) => http_form(&id, step, data),
        Step::If(step) => if_form(&id, step),
        Step::Set(step) => set_form(&id, step),
        Step::Wait(step) => wait_form(&id, step),
        Step::Play(step) => play_form(&id, step, data),
        Step::ReadDigits(step) => digits_form(&id, step, data),
        Step::Goto(step) => goto_form(&id, step, data),
        Step::Hangup => {
            let note = match ctx.kind {
                FlowKind::Actuator => "Riaggancia la chiamata: nessun campo.",
                FlowKind::DynamicRoute => route_texts::HANGUP_NOTE,
            };
            (
                view! { <p class="text-sm text-muted-foreground">{note}</p> }.into_any(),
                Arc::new(|| Ok(Step::Hangup)),
            )
        }
        Step::Script(step) => script_form(&id, step, data),
    };
    view! {
        <div class="flex flex-col gap-4" data-name="StepForm" data-kind=kind>
            <h3 class="text-sm font-semibold">{title}</h3>
            {form}
            <ApplyBar path=path steps=ctx.steps make=build />
        </div>
    }
    .into_any()
}

/// Errore del passo, «Annulla» e «Applica».
#[component]
fn ApplyBar(path: String, steps: RwSignal<Vec<Step>>, make: BuildFn) -> impl IntoView {
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let target = use_context::<SheetContext>().map(|sheet| sheet.target_id);
    view! {
        {move || {
            error
                .get()
                .map(|message| {
                    view! {
                        <DestructiveAlert attr:role="alert" attr:data-name="StepFormError">
                            <AlertTitle>{texts::STEP_FORM_ERROR_TITLE}</AlertTitle>
                            <AlertDescription>{message}</AlertDescription>
                        </DestructiveAlert>
                    }
                })
        }}
        <div class="flex justify-end gap-2">
            <SheetClose>{texts::CANCEL}</SheetClose>
            <Button
                attr:r#type="button"
                attr:data-name="ApplyStep"
                on:click=move |_| match make() {
                    Ok(step) => {
                        steps.update(|steps| {
                            replace_step(steps, &path, step);
                        });
                        error.set(None);
                        if let Some(target) = &target {
                            close_sheet(target);
                        }
                    }
                    Err(message) => error.set(Some(message)),
                }
            >
                {texts::APPLY}
            </Button>
        </div>
    }
    .into_any()
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect()
}

fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn http_form(id: &str, step: HttpStep, data: StoredValue<EditorData>) -> (AnyView, BuildFn) {
    let method = RwSignal::new(texts::method_name(step.method).to_string());
    let url = RwSignal::new(step.url.clone());
    let headers = RwSignal::new(format_headers(&step.headers));
    let auth = step.auth.clone();
    let auth_mode = RwSignal::new(
        auth.as_ref()
            .map(|auth| texts::auth_mode_code(auth.mode).to_string())
            .unwrap_or_default(),
    );
    let secret_id = RwSignal::new(
        auth.as_ref()
            .map(|auth| auth.secret_id.clone())
            .unwrap_or_default(),
    );
    let header_name = RwSignal::new(
        auth.as_ref()
            .and_then(|auth| auth.header_name.clone())
            .unwrap_or_default(),
    );
    let param = RwSignal::new(
        auth.as_ref()
            .and_then(|auth| auth.param.clone())
            .unwrap_or_default(),
    );
    let equals_in_name = match &step.body {
        Some(HttpBody::Form { fields }) => texts::form_name_with_equals(fields),
        _ => None,
    };
    let (body_kind, body_text, content_type) = match &step.body {
        None => (String::new(), String::new(), "text/plain".to_string()),
        Some(HttpBody::Json { template }) => (
            "json".to_string(),
            template.clone(),
            "text/plain".to_string(),
        ),
        Some(HttpBody::Form { fields }) => (
            "form".to_string(),
            format_fields(fields),
            "text/plain".to_string(),
        ),
        Some(HttpBody::Text {
            content_type,
            template,
        }) => ("text".to_string(), template.clone(), content_type.clone()),
    };
    let body_kind = RwSignal::new(body_kind);
    let body_text = RwSignal::new(body_text);
    let content_type = RwSignal::new(content_type);
    let timeout = RwSignal::new(
        step.timeout_s
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
    let any_status = RwSignal::new(step.any_status);
    let status_var = RwSignal::new(step.status_var.clone().unwrap_or_default());
    let extract = RwSignal::new(format_extracts(&step.extract));
    let on_error = step.on_error.clone();
    let secret_options = move |mode: &str| -> Option<Vec<(String, String)>> {
        let current = secret_id.get_untracked();
        data.with_value(|data| {
            data.secrets.as_ref().map(|secrets| {
                let wanted = if mode == "basic" { "basic" } else { "token" };
                let list: Vec<(String, String)> = secrets
                    .iter()
                    .filter(|secret| secret.kind == wanted)
                    .map(|secret| (secret.id.clone(), secret.name.clone()))
                    .collect();
                let mut options = vec![(String::new(), "Scegli una credenziale".to_string())];
                if !current.is_empty() && !list.iter().any(|(value, _)| *value == current) {
                    options.push((
                        current.clone(),
                        format!("{current} {}", texts::SECRET_MISSING_MARK),
                    ));
                }
                options.extend(list);
                options
            })
        })
    };
    let auth_fields = {
        let id = id.to_string();
        move || {
            let mode = auth_mode.get();
            if mode.is_empty() {
                return ().into_any();
            }
            let credential = match secret_options(&mode) {
                Some(options) => view! {
                    <ChoiceRow
                        id=format!("{id}-secret-{mode}")
                        label="Credenziale"
                        options=options
                        value=secret_id
                    />
                }
                .into_any(),
                None => view! {
                    <p class="text-xs text-muted-foreground">{texts::NO_SECRETS_LIST}</p>
                }
                .into_any(),
            };
            let extra = match mode.as_str() {
                "header" => view! {
                    <TextRow
                        id=format!("{id}-header-name")
                        label="Nome dell'intestazione"
                        value=header_name
                    />
                }
                .into_any(),
                "query" => view! {
                    <TextRow
                        id=format!("{id}-param")
                        label="Nome del parametro"
                        value=param
                    />
                }
                .into_any(),
                _ => ().into_any(),
            };
            view! { {credential} {extra} }.into_any()
        }
    };
    let body_fields = {
        let id = id.to_string();
        move || {
            let kind = body_kind.get();
            match kind.as_str() {
                "" => ().into_any(),
                "form" => view! {
                    <AreaRow
                        id=format!("{id}-body-form")
                        label="Campi del modulo"
                        value=body_text
                        hint="Uno per riga, «nome=valore»; il valore può contenere variabili come {{caller.number}}."
                    />
                }
                .into_any(),
                other => {
                    let content = (other == "text").then(|| {
                        view! {
                            <TextRow
                                id=format!("{id}-content-type")
                                label="Content-Type"
                                value=content_type
                            />
                        }
                    });
                    view! {
                        {content}
                        <AreaRow
                            id=format!("{id}-body-text")
                            label="Corpo"
                            value=body_text
                            hint="Può contenere variabili come {{caller.number}}."
                        />
                    }
                    .into_any()
                }
            }
        }
    };
    let methods: Vec<(String, String)> = texts::METHODS
        .iter()
        .map(|method| ((*method).to_string(), (*method).to_string()))
        .collect();
    let form = view! {
        <ChoiceRow
            id=format!("{id}-method")
            label="Metodo"
            options=methods
            value=method
        />
        <TextRow
            id=format!("{id}-url")
            label="URL"
            value=url
            required=true
            hint="Solo https (o http verso reti ammesse). Percorso e query possono contenere variabili, per esempio {{caller.number}}."
        />
        <AreaRow
            id=format!("{id}-headers")
            label="Intestazioni"
            value=headers
            rows=3
            hint="Una per riga, «Nome: valore»."
        />
        <ChoiceRow
            id=format!("{id}-auth")
            label="Autenticazione"
            options=pairs(&texts::AUTH_MODES)
            value=auth_mode
            hint="La credenziale viene dal portafoglio e non compare mai qui."
        />
        {auth_fields}
        <ChoiceRow
            id=format!("{id}-body-kind")
            label="Corpo"
            options=pairs(&texts::BODY_KINDS)
            value=body_kind
        />
        {body_fields}
        <TextRow
            id=format!("{id}-timeout")
            label="Tempo massimo (secondi)"
            value=timeout
            kind=InputType::Number
            hint="Da 1 a 30; vuoto: 5."
        />
        <SwitchRow
            id=format!("{id}-any-status")
            label="Accetta ogni codice di risposta"
            description="Spento, un codice d'errore (4xx, 5xx) fa fallire il passo."
            value=any_status
        />
        <TextRow
            id=format!("{id}-status-var")
            label="Variabile del codice di risposta"
            value=status_var
            hint="Facoltativa: nome di una variabile, per esempio codice_http."
        />
        <AreaRow
            id=format!("{id}-extract")
            label="Valori dalla risposta JSON"
            value=extract
            rows=3
            hint="Uno per riga, «variabile = /puntatore»: il puntatore è un JSON Pointer, per esempio /stato."
        />
        <p class="text-xs text-muted-foreground">
            "I passi «In caso di errore» si aggiungono dalla lista, sotto questo passo."
        </p>
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        let method = texts::parse_method(&method.get_untracked()).ok_or("Metodo non valido")?;
        let mode = texts::parse_auth_mode(&auth_mode.get_untracked());
        let auth = match mode {
            None => None,
            Some(mode) => {
                let secret = secret_id.get_untracked();
                if secret.trim().is_empty() {
                    return Err("Scegli la credenziale dell'autenticazione".to_string());
                }
                Some(HttpAuth {
                    secret_id: secret,
                    mode,
                    header_name: (mode == AuthMode::Header)
                        .then(|| non_empty(&header_name.get_untracked()))
                        .flatten(),
                    param: (mode == AuthMode::Query)
                        .then(|| non_empty(&param.get_untracked()))
                        .flatten(),
                })
            }
        };
        let text = body_text.get_untracked();
        let body = match body_kind.get_untracked().as_str() {
            "json" => Some(HttpBody::Json { template: text }),
            "text" => Some(HttpBody::Text {
                content_type: content_type.get_untracked().trim().to_string(),
                template: text,
            }),
            "form" => {
                if let Some(name) = &equals_in_name {
                    return Err(format!(
                        "Il campo «{name}» ha un «=» nel nome: in questa pagina non si può scrivere, toglilo dal corpo o usa l'API"
                    ));
                }
                Some(HttpBody::Form {
                    fields: parse_fields(&text)?,
                })
            }
            _ => None,
        };
        Ok(Step::Http(HttpStep {
            method,
            url: url.get_untracked().trim().to_string(),
            headers: parse_headers(&headers.get_untracked())?,
            auth,
            body,
            timeout_s: texts::parse_number_field(&timeout.get_untracked(), "Tempo massimo")?,
            any_status: any_status.get_untracked(),
            status_var: non_empty(&status_var.get_untracked()),
            extract: parse_extracts(&extract.get_untracked())?,
            on_error: on_error.clone(),
        }))
    });
    (form, build)
}

fn if_form(id: &str, step: IfStep) -> (AnyView, BuildFn) {
    let how = RwSignal::new(
        match step.match_ {
            Match::All => "all",
            Match::Any => "any",
        }
        .to_string(),
    );
    let conditions = RwSignal::new(format_conditions(&step.conditions));
    let (then, else_) = (step.then.clone(), step.else_.clone());
    let op_help = texts::COND_OPS
        .iter()
        .map(|(code, label)| view! { <li><code>{*code}</code>" — "{*label}</li> })
        .collect_view();
    let form = view! {
        <ChoiceRow
            id=format!("{id}-match")
            label="Condizioni"
            options=vec![
                ("all".to_string(), "Tutte devono essere vere".to_string()),
                ("any".to_string(), "Basta una vera".to_string()),
            ]
            value=how
        />
        <AreaRow
            id=format!("{id}-conditions")
            label="Elenco delle condizioni"
            value=conditions
            rows=4
            hint="Una per riga: «variabile operatore valore» (con exists senza valore). Per esempio: stato eq open."
        />
        <ul class="flex list-disc flex-col gap-0.5 pl-5 text-xs text-muted-foreground">{op_help}</ul>
        <p class="text-xs text-muted-foreground">
            "I passi di «Allora» e «Altrimenti» si aggiungono dalla lista, sotto questo passo."
        </p>
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        let conditions = parse_conditions(&conditions.get_untracked())?;
        if conditions.is_empty() {
            return Err("Scrivi almeno una condizione".to_string());
        }
        Ok(Step::If(IfStep {
            match_: if how.get_untracked() == "any" {
                Match::Any
            } else {
                Match::All
            },
            conditions,
            then: then.clone(),
            else_: else_.clone(),
        }))
    });
    (form, build)
}

fn set_form(id: &str, step: SetStep) -> (AnyView, BuildFn) {
    let var = RwSignal::new(step.var);
    let value = RwSignal::new(step.value);
    let form = view! {
        <TextRow
            id=format!("{id}-var")
            label="Variabile"
            value=var
            required=true
            hint="Minuscole, cifre e _, che comincia con una lettera (al massimo 32 caratteri)."
        />
        <AreaRow
            id=format!("{id}-value")
            label="Valore"
            value=value
            rows=3
            hint="Può contenere variabili come {{caller.number}}."
        />
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        Ok(Step::Set(SetStep {
            var: var.get_untracked().trim().to_string(),
            value: value.get_untracked(),
        }))
    });
    (form, build)
}

fn wait_form(id: &str, step: WaitStep) -> (AnyView, BuildFn) {
    let seconds = RwSignal::new(step.seconds.to_string());
    let form = view! {
        <TextRow
            id=format!("{id}-seconds")
            label="Secondi"
            value=seconds
            kind=InputType::Number
            required=true
            hint="Da 1 a 60."
        />
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        let seconds = texts::parse_number_field(&seconds.get_untracked(), "Secondi")?
            .ok_or("Scrivi i secondi di attesa")?;
        Ok(Step::Wait(WaitStep { seconds }))
    });
    (form, build)
}

fn play_form(id: &str, step: PlayStep, data: StoredValue<EditorData>) -> (AnyView, BuildFn) {
    let sound = RwSignal::new(step.sound);
    let choices = StoredValue::new(data.with_value(|data| data.choices.clone()));
    let form = view! {
        <SoundRow
            id=format!("{id}-sound")
            label="Audio"
            value=sound
            choices=choices
            hint="Un audio della libreria del tenant."
        />
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        let sound = sound.get_untracked();
        if sound.trim().is_empty() {
            return Err("Scegli l'audio da riprodurre".to_string());
        }
        Ok(Step::Play(PlayStep { sound }))
    });
    (form, build)
}

fn digits_form(
    id: &str,
    step: ReadDigitsStep,
    data: StoredValue<EditorData>,
) -> (AnyView, BuildFn) {
    let var = RwSignal::new(step.var);
    let prompt = RwSignal::new(step.prompt.unwrap_or_default());
    let max_digits = RwSignal::new(step.max_digits.to_string());
    let timeout = RwSignal::new(step.timeout_s.to_string());
    let terminator = RwSignal::new(
        match step.terminator {
            None => "",
            Some(Terminator::Hash) => "#",
            Some(Terminator::Star) => "*",
        }
        .to_string(),
    );
    let choices = StoredValue::new(data.with_value(|data| data.choices.clone()));
    let form = view! {
        <TextRow
            id=format!("{id}-var")
            label="Variabile che riceve le cifre"
            value=var
            required=true
        />
        <SoundRow
            id=format!("{id}-prompt")
            label="Audio da riprodurre (facoltativo)"
            value=prompt
            choices=choices
            optional=true
            hint="Si interrompe alla prima cifra."
        />
        <TextRow
            id=format!("{id}-max")
            label="Cifre al massimo"
            value=max_digits
            kind=InputType::Number
            hint="Da 1 a 32."
        />
        <TextRow
            id=format!("{id}-timeout")
            label="Tempo massimo (secondi)"
            value=timeout
            kind=InputType::Number
            hint="Da 1 a 60."
        />
        <ChoiceRow
            id=format!("{id}-terminator")
            label="Tasto che termina"
            options=vec![
                (String::new(), "Nessuno".to_string()),
                ("#".to_string(), "Cancelletto (#)".to_string()),
                ("*".to_string(), "Asterisco (*)".to_string()),
            ]
            value=terminator
        />
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        Ok(Step::ReadDigits(ReadDigitsStep {
            var: var.get_untracked().trim().to_string(),
            prompt: non_empty(&prompt.get_untracked()),
            max_digits: texts::parse_number_field(&max_digits.get_untracked(), "Cifre al massimo")?
                .ok_or("Scrivi quante cifre al massimo")?,
            timeout_s: texts::parse_number_field(&timeout.get_untracked(), "Tempo massimo")?
                .ok_or("Scrivi il tempo massimo")?,
            terminator: match terminator.get_untracked().as_str() {
                "#" => Some(Terminator::Hash),
                "*" => Some(Terminator::Star),
                _ => None,
            },
        }))
    });
    (form, build)
}

fn goto_form(
    id: &str,
    step: yggdrasil_wire::flow::GotoStep,
    data: StoredValue<EditorData>,
) -> (AnyView, BuildFn) {
    let destination = RwSignal::new(texts::rule_destination_of(&step.destination));
    let choices = StoredValue::new(data.with_value(|data| data.choices.clone()));
    let form = view! {
        <DestinationEditor
            id=format!("{id}-destination")
            label="Destinazione"
            context=crate::call_apps::DestinationContext::Route
            value=destination
            choices=choices
        />
        <p class="text-xs text-muted-foreground">
            "La sequenza finisce qui: la chiamata prosegue verso la destinazione."
        </p>
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        let destination = texts::destination_of(&destination.get_untracked())?;
        Ok(Step::Goto(yggdrasil_wire::flow::GotoStep { destination }))
    });
    (form, build)
}

/// Una destinazione che lo script può scegliere: chiave e destinazione.
type ScriptDestinationRow = (
    u32,
    RwSignal<String>,
    RwSignal<crate::server::RuleDestination>,
);

fn script_form(id: &str, step: ScriptStep, data: StoredValue<EditorData>) -> (AnyView, BuildFn) {
    let script_id = RwSignal::new(step.script_id.clone());
    let timeout = RwSignal::new(step.timeout_s.to_string());
    let outputs = RwSignal::new(script_texts::format_outputs(&step.outputs));
    let handle_errors = RwSignal::new(step.on_error.is_some());
    let on_error = step.on_error.clone();
    let on_error_steps = on_error.as_ref().map_or(0, Vec::len);
    // Spento con passi nel ramo: si perdono al salvataggio, lo si dice prima.
    let on_error_drop = move || {
        (!handle_errors.get())
            .then(|| script_texts::on_error_drop_warning(on_error_steps))
            .flatten()
            .map(|text| {
                view! {
                    <WarningAlert attr:role="status" attr:data-name="OnErrorDrop">
                        <AlertTitle>{script_texts::ON_ERROR_DROP_TITLE}</AlertTitle>
                        <AlertDescription>{text}</AlertDescription>
                    </WarningAlert>
                }
            })
    };
    let choices = StoredValue::new(data.with_value(|data| data.choices.clone()));
    let scripts = data.with_value(|data| data.scripts);
    let next = StoredValue::new(0u32);
    let take = move || {
        let key = next.get_value();
        next.set_value(key + 1);
        key
    };
    let destinations: RwSignal<Vec<ScriptDestinationRow>> = RwSignal::new(
        step.destinations
            .iter()
            .map(|item| {
                (
                    take(),
                    RwSignal::new(item.key.clone()),
                    RwSignal::new(texts::rule_destination_of(&item.destination)),
                )
            })
            .collect(),
    );
    // Lo script: un menu con `Scripts: Elenco`, altrimenti l'identificatore;
    // sopra, l'avviso dell'isolamento se gli script non girano.
    let picker = {
        let id = id.to_string();
        move || match scripts.and_then(|resource| resource.get()) {
            Some(Ok(list)) => {
                let current = script_id.get_untracked();
                let options = with_empty(
                    script_texts::CHOOSE_SCRIPT,
                    list.scripts
                        .iter()
                        .map(|script| (script.id.clone(), script.name.clone()))
                        .collect(),
                    &current,
                );
                view! {
                    <SandboxAlert sandbox=list.sandbox />
                    <ChoiceRow
                        id=format!("{id}-script")
                        label=script_texts::FIELD_STEP_SCRIPT
                        options=options
                        value=script_id
                        hint=script_texts::FIELD_STEP_SCRIPT_HINT
                    />
                }
                .into_any()
            }
            _ => view! {
                <TextRow
                    id=format!("{id}-script")
                    label=script_texts::FIELD_STEP_SCRIPT
                    value=script_id
                    required=true
                    hint=script_texts::FIELD_STEP_SCRIPT_HINT
                />
            }
            .into_any(),
        }
    };
    let destination_rows = {
        let id = id.to_string();
        move || {
            destinations
                .get()
                .into_iter()
                .map(|(key, name, destination)| {
                    let row_id = format!("{id}-destination-{key}");
                    view! {
                        <div class="flex flex-col gap-2 rounded-lg border p-2" data-name="ScriptDestination">
                            <TextRow
                                id=format!("{row_id}-key")
                                label=script_texts::FIELD_DESTINATION_KEY
                                value=name
                            />
                            <DestinationEditor
                                id=format!("{row_id}-target")
                                label="Destinazione"
                                context=crate::call_apps::DestinationContext::Route
                                value=destination
                                choices=choices
                            />
                            <div>
                                <Button
                                    variant=ButtonVariant::Outline
                                    size=ButtonSize::Sm
                                    attr:r#type="button"
                                    on:click=move |_| {
                                        destinations.update(|rows| rows.retain(|row| row.0 != key))
                                    }
                                >
                                    <Trash2 />
                                    {script_texts::REMOVE_ROW}
                                </Button>
                            </div>
                        </div>
                    }
                })
                .collect_view()
        }
    };
    let form = view! {
        {picker}
        <TextRow
            id=format!("{id}-timeout")
            label=script_texts::FIELD_STEP_TIMEOUT
            value=timeout
            kind=InputType::Number
            hint=script_texts::FIELD_STEP_TIMEOUT_HINT
        />
        <AreaRow
            id=format!("{id}-outputs")
            label=script_texts::FIELD_STEP_OUTPUTS
            value=outputs
            rows=3
            hint=script_texts::FIELD_STEP_OUTPUTS_HINT
        />
        <div class="flex flex-col gap-2" data-name="ScriptDestinations">
            <span class="text-sm font-medium">{script_texts::FIELD_STEP_DESTINATIONS}</span>
            <span class="text-xs text-muted-foreground">
                {script_texts::FIELD_STEP_DESTINATIONS_HINT}
            </span>
            {destination_rows}
            <div>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    on:click=move |_| {
                        let key = take();
                        destinations.update(|rows| {
                            rows.push((
                                key,
                                RwSignal::new(String::new()),
                                RwSignal::new(crate::server::RuleDestination::new(
                                    crate::server::DestinationType::Hangup,
                                    "",
                                )),
                            ))
                        })
                    }
                >
                    <Plus />
                    {script_texts::ADD_DESTINATION}
                </Button>
            </div>
        </div>
        <SwitchRow
            id=format!("{id}-on-error")
            label=script_texts::FIELD_STEP_ON_ERROR
            description=script_texts::FIELD_STEP_ON_ERROR_HINT
            value=handle_errors
        />
        {on_error_drop}
        <p class="text-xs text-muted-foreground">{script_texts::CONSOLE_NOTE}</p>
    }
    .into_any();
    let build: BuildFn = Arc::new(move || {
        let targets = destinations
            .get_untracked()
            .into_iter()
            .map(|(_, key, destination)| {
                Ok((
                    key.get_untracked(),
                    texts::destination_of(&destination.get_untracked())?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        script_texts::script_step(
            &script_id.get_untracked(),
            &timeout.get_untracked(),
            &outputs.get_untracked(),
            targets,
            handle_errors.get_untracked(),
            on_error.clone(),
        )
    });
    (form, build)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Il gestore del clic sta solo attorno all'interruttore: l'etichetta
    /// (che clicca il pulsante da sola) non deve essere dentro, o il valore
    /// si invertirebbe due volte. Un test nel DOM non è possibile qui: si
    /// controlla la struttura resa.
    #[test]
    fn switch_toggle_handler_does_not_wrap_the_label() {
        let html = crate::render_ssr(|| {
            let value = RwSignal::new(false);
            view! { <SwitchRow id="s" label="Etichetta" description="d" value=value /> }.to_html()
        });
        let toggle = html
            .find("data-name=\"SwitchToggle\"")
            .unwrap_or_else(|| panic!("nessun SwitchToggle: {html}"));
        let button_end = html
            .find("</button></span>")
            .unwrap_or_else(|| panic!("il gestore non chiude subito dopo il pulsante: {html}"));
        let label = html
            .find("<label")
            .unwrap_or_else(|| panic!("nessuna etichetta: {html}"));
        assert!(toggle < button_end && button_end < label, "{html}");
    }
}
