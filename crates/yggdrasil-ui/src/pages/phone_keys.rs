//! Tasti programmabili dei telefoni (Fase 3, pezzo 2):
//! - [`KeysEditor`], l'editor unico per il modello dei tasti del tenant e
//!   per i tasti propri di un telefono: una riga per posizione del telefono
//!   e dei moduli («Tasto 5», «Modulo 1, tasto 12»), Select del tipo, campo
//!   del valore che segue il tipo, Input dell'etichetta, righe vuote dietro
//!   «Mostra tutte le posizioni», errori sulla riga;
//! - [`KeysTab`], la scheda «Tasti» della pagina del telefono (Radio Group
//!   «Come il modello del tenant» / «Tasti propri», «Personalizza partendo
//!   dal modello», tasti effettivi e avvisi);
//! - [`KeyTemplatePage`], la pagina dell'editor di un modello dei tasti.
//!
//! Le righe viaggiano come JSON nel campo `payload` del modulo: le scelte
//! vivono in segnali, quindi un errore del server lascia ogni Select sulla
//! scelta dell'utente.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
    FieldSet, FieldTitle, FieldVariant,
};
use crate::components::ui::input::Input;
use crate::components::ui::radio_button::{RadioGroup, RadioGroupItem};
use crate::components::ui::select_native::SelectNative;
use crate::pages::manage::{
    DeleteCard, EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SectionCard,
    SuccessNotice, link_button_class, use_hydrated,
};
use crate::pages::phones::model_label;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::phones::{
    CHOOSE, DECT_NO_KEYS, DELETE_TEMPLATE, EFFECTIVE_KEYS_DESCRIPTION, EFFECTIVE_KEYS_LABEL,
    INVALID_KEYS, KEY_ACTIONS, KEY_EMPTY, KEY_KIND_LABEL, KEY_KINDS, KEY_LABEL_LABEL,
    KEY_VALUE_LABEL, KEYS_COPY_FAILED, KEYS_COPY_HINT, KEYS_COPY_TEMPLATE, KEYS_CUSTOM,
    KEYS_CUSTOM_HINT, KEYS_INHERIT, KEYS_INHERIT_HINT, KEYS_MODE_LABEL, KEYS_NOT_COPIED,
    KEYS_NOT_MANAGED, LINE_KEYS_NOTE, MAX_KEY_LABEL, NO_KEYS, POSITION_LABEL, SAVE_KEYS,
    SAVE_TEMPLATE, SERVICE_CODES, SHOW_ALL_POSITIONS, SHOW_USED_POSITIONS,
    TEMPLATE_DELETE_DESCRIPTION, TEMPLATE_EDITOR_DESCRIPTION, TEMPLATE_NOT_FOUND, TEMPLATE_SAVED,
    WARNINGS_LABEL, key_error_text, key_warning_text, label_of, line_label, position_label,
    service_code_label,
};
use crate::server::{
    AccessLevel, EffectiveKeyRow, KeyChoices, KeyErrorRow, KeyRow, KeyTemplateView, KeyWarningRow,
    ManageError, ModelView, PhoneKeyTemplateDelete, PhoneKeyTemplateSave, PhoneKeysSave,
    PhoneKeysView, current_permissions, phone_key_template,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Posizioni del telefono e dei moduli montati, nell'ordine del file.
pub fn positions(model: &ModelView, modules: u8) -> Vec<(u8, u16)> {
    let mut out: Vec<(u8, u16)> = (1..=model.keys).map(|index| (0, index)).collect();
    if let Some(expansion) = &model.expansion {
        for module in 1..=modules.min(expansion.max_modules) {
            out.extend((1..=expansion.keys).map(|index| (module, index)));
        }
    }
    out
}

/// Un tasto «Linea» è ammesso nella posizione (V3: i Grandstream solo sui
/// VPK fissi del telefono; sui moduli solo dove il produttore ammette la
/// linea ovunque).
pub fn line_allowed(model: &ModelView, module: u8, index: u16) -> bool {
    if module == 0 {
        index <= model.line_keys
    } else {
        model.line_keys == model.keys
    }
}

/// Testo del valore di un tasto salvato, per le tabelle in sola lettura.
pub fn key_value_label(kind: &str, value: &str, choices: &KeyChoices) -> String {
    match kind {
        "line" => value
            .parse::<u8>()
            .map_or_else(|_| value.to_string(), |line| line_label(false, line)),
        "blf" => choices
            .extensions
            .iter()
            .find(|e| e.number == value)
            .map_or_else(
                || value.to_string(),
                |e| format!("{} · {}", e.number, e.display_name),
            ),
        "service" => service_code_label(value),
        _ => value.to_string(),
    }
}

/// Riga dell'editor: la posizione e le tre scelte in segnali.
#[derive(Debug, Clone, Copy)]
struct KeyLine {
    module: u8,
    index: u16,
    kind: RwSignal<String>,
    value: RwSignal<String>,
    label: RwSignal<String>,
}

impl KeyLine {
    fn row(&self) -> KeyRow {
        KeyRow {
            module: self.module,
            index: self.index,
            kind: self.kind.get(),
            value: self.value.get(),
            label: self.label.get(),
        }
    }
}

/// Valore di partenza quando cambia il tipo: la prima scelta, o vuoto.
fn first_value(kind: &str, model: &ModelView, choices: &KeyChoices) -> String {
    match kind {
        "line" => "1".to_string(),
        "blf" => choices
            .extensions
            .first()
            .map(|e| e.number.clone())
            .unwrap_or_default(),
        "park" => choices
            .park_slots
            .first()
            .map(u32::to_string)
            .unwrap_or_default(),
        "service" => SERVICE_CODES[0].0.to_string(),
        _ => {
            let _ = model;
            String::new()
        }
    }
}

/// Opzioni del Select del valore per `kind`; il valore salvato resta fra
/// le opzioni anche se non esiste più (interno o slot spariti).
fn value_options(
    kind: &str,
    current: &str,
    model: &ModelView,
    choices: &KeyChoices,
) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> = match kind {
        "line" => (1..=model.lines)
            .map(|line| (line.to_string(), line_label(false, line)))
            .collect(),
        "blf" => choices
            .extensions
            .iter()
            .map(|e| {
                (
                    e.number.clone(),
                    format!("{} · {}", e.number, e.display_name),
                )
            })
            .collect(),
        "park" => choices
            .park_slots
            .iter()
            .map(|slot| (slot.to_string(), slot.to_string()))
            .collect(),
        "service" => SERVICE_CODES
            .iter()
            .map(|(value, _, _)| (value.to_string(), service_code_label(value)))
            .collect(),
        _ => Vec::new(),
    };
    if !current.is_empty() && !options.iter().any(|(value, _)| value == current) {
        options.insert(0, (current.to_string(), current.to_string()));
    }
    if current.is_empty() {
        options.insert(0, (String::new(), CHOOSE.to_string()));
    }
    options
}

/// `SelectNative` del registro con le opzioni e il segnale della scelta.
fn select_view(
    id: String,
    label: String,
    options: Vec<(String, String)>,
    bind: RwSignal<String>,
    on_change: Option<Callback<String>>,
) -> AnyView {
    let selected = bind.get_untracked();
    let change = Callback::new(move |event: leptos::ev::Event| {
        let value = event_target_value(&event);
        bind.set(value.clone());
        if let Some(on_change) = on_change {
            on_change.run(value);
        }
    });
    let options = options
        .into_iter()
        .map(|(value, text)| {
            let chosen = value == selected;
            view! {
                <option value=value selected=chosen>
                    {text}
                </option>
            }
        })
        .collect_view();
    view! {
        <div class="w-full" aria-label=label>
            <SelectNative id=id value=bind.read_only() on_change=change>
                {options}
            </SelectNative>
        </div>
    }
    .into_any()
}

/// Editor dei tasti: una riga per posizione (telefono e `modules` moduli),
/// il campo nascosto `payload` con le righe configurate. Con `editable`
/// falso le righe sono in sola lettura e il campo non c'è.
#[component]
pub fn KeysEditor(
    model: ModelView,
    modules: u8,
    keys: Vec<KeyRow>,
    choices: KeyChoices,
    editable: bool,
    #[prop(into)] errors: Signal<Vec<KeyErrorRow>>,
) -> impl IntoView {
    let lines: Vec<KeyLine> = positions(&model, modules)
        .into_iter()
        .map(|(module, index)| {
            let saved = keys.iter().find(|k| k.module == module && k.index == index);
            KeyLine {
                module,
                index,
                kind: RwSignal::new(saved.map(|k| k.kind.clone()).unwrap_or_default()),
                value: RwSignal::new(saved.map(|k| k.value.clone()).unwrap_or_default()),
                label: RwSignal::new(saved.map(|k| k.label.clone()).unwrap_or_default()),
            }
        })
        .collect();
    // Tasti salvati fuori dalle posizioni (modulo smontato): restano nel
    // salvataggio così come sono, senza riga.
    let outside: Vec<KeyRow> = keys
        .iter()
        .filter(|k| {
            !lines
                .iter()
                .any(|l| l.module == k.module && l.index == k.index)
        })
        .cloned()
        .collect();
    let show_all = RwSignal::new(keys.is_empty() && editable);
    let all_lines = StoredValue::new(lines.clone());
    let initial_payload = serde_json::to_string(&keys).unwrap_or_else(|_| "[]".to_string());
    let payload = {
        let outside = outside.clone();
        move || {
            let mut rows: Vec<KeyRow> = all_lines
                .get_value()
                .iter()
                .map(KeyLine::row)
                .filter(|row| !row.kind.is_empty())
                .collect();
            rows.extend(outside.iter().cloned());
            serde_json::to_string(&rows).unwrap_or_else(|_| "[]".to_string())
        }
    };
    let configured = move || {
        all_lines
            .get_value()
            .iter()
            .filter(|line| !line.kind.get().is_empty())
            .count()
    };
    let error_of = move |module: u8, index: u16| {
        errors.with(|errors| {
            errors
                .iter()
                .find(|e| e.module == module && e.index == index)
                .map(|e| e.message.clone())
        })
    };
    let columns = vec![
        GridColumn::new("position", POSITION_LABEL, 170).pinned(),
        GridColumn::new("kind", KEY_KIND_LABEL, 190),
        GridColumn::new("value", KEY_VALUE_LABEL, 240).grow(),
        GridColumn::new("label", KEY_LABEL_LABEL, 200),
    ];
    let model = Arc::new(model);
    let choices = Arc::new(choices);
    let cell = {
        let model = model.clone();
        let choices = choices.clone();
        Arc::new(move |line: &KeyLine, column: &'static str| -> AnyView {
            let line = *line;
            let id = format!("key-{}-{}", line.module, line.index);
            match column {
                "position" => {
                    let message = move || error_of(line.module, line.index);
                    view! {
                        <span class="flex flex-col leading-tight">
                            <span>{position_label(line.module, line.index)}</span>
                            {move || message().map(|text| view! {
                                <span class="text-xs text-destructive" role="alert">{text}</span>
                            })}
                        </span>
                    }
                    .into_any()
                }
                "kind" if editable => {
                    let mut options = vec![(String::new(), KEY_EMPTY.to_string())];
                    options.extend(
                        KEY_KINDS
                            .iter()
                            .filter(|(kind, _)| {
                                *kind != "line"
                                    || line_allowed(&model, line.module, line.index)
                                    || line.kind.get_untracked() == "line"
                            })
                            .map(|(kind, label)| (kind.to_string(), label.to_string())),
                    );
                    let model = model.clone();
                    let choices = choices.clone();
                    let reset = Callback::new(move |kind: String| {
                        line.value.set(first_value(&kind, &model, &choices));
                    });
                    select_view(
                        format!("{id}-kind"),
                        format!("{KEY_KIND_LABEL}, {}", position_label(line.module, line.index)),
                        options,
                        line.kind,
                        Some(reset),
                    )
                }
                "kind" => {
                    let kind = line.kind.get_untracked();
                    if kind.is_empty() {
                        view! { <span class="text-muted-foreground">"—"</span> }.into_any()
                    } else {
                        label_of(&KEY_KINDS, &kind).into_any()
                    }
                }
                "value" if editable => {
                    let model = model.clone();
                    let choices = choices.clone();
                    let id = id.clone();
                    (move || {
                        let kind = line.kind.get();
                        let name = format!(
                            "{KEY_VALUE_LABEL}, {}",
                            position_label(line.module, line.index)
                        );
                        match kind.as_str() {
                            // La rubrica non ha valore (pezzo 8).
                            "" | "directory" => {
                                view! { <span class="text-muted-foreground">"—"</span> }.into_any()
                            }
                            "speed_dial" => view! {
                                <Input
                                    id=format!("{id}-value")
                                    bind_value=line.value
                                    placeholder="+390212345678"
                                    attr:aria-label=name
                                    attr:maxlength="32"
                                    attr:value=line.value.get_untracked()
                                />
                            }
                            .into_any(),
                            other => select_view(
                                format!("{id}-value"),
                                name,
                                value_options(other, &line.value.get_untracked(), &model, &choices),
                                line.value,
                                None,
                            ),
                        }
                    })
                    .into_any()
                }
                "value" => key_value_label(&line.kind.get_untracked(), &line.value.get_untracked(), &choices)
                    .into_any(),
                _ if editable => view! {
                    <Input
                        id=format!("{id}-label")
                        bind_value=line.label
                        attr:aria-label=format!("{KEY_LABEL_LABEL}, {}", position_label(line.module, line.index))
                        attr:maxlength=MAX_KEY_LABEL.to_string()
                        attr:value=line.label.get_untracked()
                    />
                }
                .into_any(),
                _ => line.label.get_untracked().into_any(),
            }
        })
    };
    let row_hidden = Arc::new(move |line: &KeyLine| {
        !show_all.get() && line.kind.get().is_empty() && error_of(line.module, line.index).is_none()
    });
    let note = (model.line_keys < model.keys).then(|| {
        view! { <p class="text-xs text-muted-foreground">{LINE_KEYS_NOTE}</p> }
    });
    let hidden_payload = editable.then(|| {
        view! { <input type="hidden" name="payload" value=initial_payload prop:value=payload /> }
    });
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="KeysEditor">
            {hidden_payload}
            <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-sm text-muted-foreground" data-name="KeysCount">
                    {move || match configured() {
                        0 => NO_KEYS.to_string(),
                        1 => "1 tasto configurato".to_string(),
                        n => format!("{n} tasti configurati"),
                    }}
                </span>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    on:click=move |_| show_all.update(|all| *all = !*all)
                >
                    {move || if show_all.get() { SHOW_USED_POSITIONS } else { SHOW_ALL_POSITIONS }}
                </Button>
            </div>
            {note}
            <ListGrid
                label=KEY_KIND_LABEL
                columns=columns
                rows=Signal::stored(lines)
                row_key=Arc::new(|line: &KeyLine| format!("{}-{}", line.module, line.index))
                cell=cell
                row_href=Arc::new(|_: &KeyLine| None)
                row_hidden=row_hidden
                empty=|| NO_KEYS
                unbounded=true
            />
        </div>
    }
    .into_any()
}

/// Errori per riga dell'ultimo salvataggio, ed errore generale.
fn save_outcome(
    value: Option<Result<Vec<KeyErrorRow>, ManageError>>,
) -> (Vec<KeyErrorRow>, Option<ManageError>) {
    match value {
        Some(Ok(rows)) => (rows, None),
        Some(Err(error)) => (Vec::new(), Some(error)),
        None => (Vec::new(), None),
    }
}

/// Avviso degli errori per riga (il dettaglio è nelle righe).
#[component]
fn RowErrorsNotice(#[prop(into)] errors: Signal<Vec<KeyErrorRow>>) -> impl IntoView {
    move || {
        (!errors.with(Vec::is_empty)).then(|| {
            view! {
                <Alert class="border-destructive/50 text-destructive" attr:role="alert">
                    <AlertDescription>{INVALID_KEYS}</AlertDescription>
                </Alert>
            }
        })
    }
}

/// Errori della copia dal modello, con la posizione di ogni tasto: possono
/// riguardare posizioni che l'editor del telefono non mostra (tasti sui
/// moduli di un telefono senza moduli).
#[component]
pub fn CopyErrorsNotice(#[prop(into)] errors: Signal<Vec<KeyErrorRow>>) -> impl IntoView {
    move || {
        let rows = errors.get();
        (!rows.is_empty()).then(|| {
            let items = rows
                .iter()
                .map(|row| view! { <li>{key_error_text(row.module, row.index, &row.message)}</li> })
                .collect_view();
            view! {
                <Alert
                    class="border-destructive/50 text-destructive"
                    attr:role="alert"
                    attr:data-name="CopyErrorsNotice"
                >
                    <AlertTitle>{KEYS_COPY_FAILED}</AlertTitle>
                    <AlertDescription>
                        <ul class="list-disc pl-4">{items}</ul>
                    </AlertDescription>
                </Alert>
            }
        })
    }
}

/// Tasti del modello che «Personalizza partendo dal modello» non ha copiato
/// (il telefono non li usa), con la posizione e il motivo: i tasti propri
/// sono salvati, l'avviso dice cosa manca.
#[component]
pub fn CopySkippedNotice(rows: Vec<KeyErrorRow>) -> impl IntoView {
    (!rows.is_empty()).then(|| {
        let items = rows
            .iter()
            .map(|row| view! { <li>{key_error_text(row.module, row.index, &row.message)}</li> })
            .collect_view();
        view! {
            <Alert
                class="border-amber-500/60 text-amber-800 dark:text-amber-300"
                attr:role="status"
                attr:data-name="CopySkippedNotice"
            >
                <AlertTitle>{KEYS_NOT_COPIED}</AlertTitle>
                <AlertDescription>
                    <ul class="list-disc pl-4">{items}</ul>
                </AlertDescription>
            </Alert>
        }
    })
}

/// Tasti che il file scrive, in sola lettura.
#[component]
pub fn EffectiveKeys(rows: Vec<EffectiveKeyRow>) -> impl IntoView {
    let columns = vec![
        GridColumn::new("position", POSITION_LABEL, 170).pinned(),
        GridColumn::new("action", KEY_KIND_LABEL, 160),
        GridColumn::new("value", KEY_VALUE_LABEL, 160).class("font-mono"),
        GridColumn::new("label", KEY_LABEL_LABEL, 200).grow(),
    ];
    let cell = Arc::new(|row: &EffectiveKeyRow, column: &'static str| match column {
        "position" => position_label(row.module, row.index).into_any(),
        "action" => label_of(&KEY_ACTIONS, &row.action).into_any(),
        "value" => row.value.clone().into_any(),
        _ => row.label.clone().into_any(),
    });
    view! {
        <SectionCard title=EFFECTIVE_KEYS_LABEL description=EFFECTIVE_KEYS_DESCRIPTION>
            <div data-name="EffectiveKeys" class="w-full min-w-0">
                <ListGrid
                    label=EFFECTIVE_KEYS_LABEL
                    columns=columns
                    rows=Signal::stored(rows)
                    row_key=Arc::new(|row: &EffectiveKeyRow| format!("{}-{}", row.module, row.index))
                    cell=cell
                    row_href=Arc::new(|_: &EffectiveKeyRow| None)
                    empty=|| NO_KEYS
                    unbounded=true
                />
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Avvisi dei tasti con la posizione (nessuno: niente).
#[component]
pub fn KeyWarnings(warnings: Vec<KeyWarningRow>) -> impl IntoView {
    if warnings.is_empty() {
        return ().into_any();
    }
    let items = warnings
        .into_iter()
        .map(|w| {
            let text = key_warning_text(&w.kind, w.module, w.index, w.line, w.reason.as_deref());
            view! {
                <Alert
                    class="border-amber-500/60 text-amber-800 dark:text-amber-300"
                    attr:role="status"
                    attr:data-warning=w.kind.clone()
                >
                    <AlertDescription>{text}</AlertDescription>
                </Alert>
            }
        })
        .collect_view();
    view! {
        <div data-name="KeyWarnings" class="flex flex-col gap-2" aria-label=WARNINGS_LABEL>
            {items}
        </div>
    }
    .into_any()
}

/// Scelta del modo dei tasti con le «choice card» del registro rust-ui:
/// `FieldSet` con la legenda e, nel `RadioGroup`, un `FieldLabel` per
/// scelta con dentro il `Field` orizzontale (titolo, descrizione e
/// `RadioGroupItem`). Il bordo e lo sfondo della scelta attiva sono quelli
/// di `FieldLabel`.
#[component]
fn KeysModeChoice(mode: RwSignal<String>) -> impl IntoView {
    // Dentro il `RadioGroup`, che dà il segnale ai `RadioGroupItem`.
    let cards = || {
        [
            ("inherit", KEYS_INHERIT, KEYS_INHERIT_HINT),
            ("custom", KEYS_CUSTOM, KEYS_CUSTOM_HINT),
        ]
        .into_iter()
        .map(|(value, label, hint)| {
            let id = format!("keys-mode-{value}");
            view! {
                <FieldLabel html_for=id.clone()>
                    <Field variant=FieldVariant::Horizontal>
                        <FieldContent>
                            <FieldTitle>{label}</FieldTitle>
                            <FieldDescription>{hint}</FieldDescription>
                        </FieldContent>
                        <RadioGroupItem value=value id=id />
                    </Field>
                </FieldLabel>
            }
        })
        .collect_view()
    };
    view! {
        <FieldSet class="w-full">
            <FieldLegend variant=FieldLegendVariant::Label>{KEYS_MODE_LABEL}</FieldLegend>
            <RadioGroup value=mode class="grid w-full gap-3 sm:grid-cols-2">
                {cards()}
            </RadioGroup>
        </FieldSet>
    }
}

/// Scheda «Tasti» della pagina del telefono.
#[component]
pub fn KeysTab(
    view: PhoneKeysView,
    tenant: String,
    mac: String,
    can_write: bool,
    /// Tasti del modello non copiati dall'ultima copia (`?non_copiati=`).
    #[prop(optional)]
    skipped: Vec<KeyErrorRow>,
) -> impl IntoView {
    if view.model.dect {
        return view! {
            <EmptyState title=crate::phones::TAB_KEYS description=DECT_NO_KEYS />
        }
        .into_any();
    }
    let save = ServerAction::<PhoneKeysSave>::new();
    let copy = ServerAction::<PhoneKeysSave>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let errors = Signal::derive(move || save_outcome(save.value().get()).0);
    // La copia dal modello torna gli errori per posizione come il
    // salvataggio: senza mostrarli, il pulsante non farebbe niente.
    let copy_errors = Signal::derive(move || save_outcome(copy.value().get()).0);
    let general = Signal::derive(move || {
        save_outcome(save.value().get())
            .1
            .or_else(|| save_outcome(copy.value().get()).1)
    });
    let mode = RwSignal::new(view.mode.clone());
    let alert_tenant = tenant.clone();
    let editor = {
        let view = view.clone();
        move || {
            let custom = mode.get() == "custom";
            let keys = match (custom, view.mode.as_str()) {
                (true, "custom") | (false, "inherit") => view.keys.clone(),
                (true, _) => Vec::new(),
                (false, _) => view.template.clone(),
            };
            let inherit_note = (!custom && keys.is_empty())
                .then(|| view! { <p class="text-sm text-muted-foreground">{KEYS_NOT_MANAGED}</p> });
            view! {
                {inherit_note}
                <KeysEditor
                    model=view.model.clone()
                    modules=view.modules
                    keys=keys
                    choices=view.choices.clone()
                    editable=custom && can_write
                    errors=errors
                />
            }
            .into_any()
        }
    };
    let mode_field = if can_write {
        view! {
            <div class="w-full">
                <input type="hidden" name="mode" value=view.mode.clone() prop:value=move || mode.get() />
                <KeysModeChoice mode=mode />
            </div>
        }
        .into_any()
    } else {
        let text = if view.mode == "custom" {
            KEYS_CUSTOM
        } else {
            KEYS_INHERIT
        };
        view! {
            <p class="text-sm">
                <span class="text-muted-foreground">{KEYS_MODE_LABEL} ": "</span>
                {text}
            </p>
        }
        .into_any()
    };
    let save_button = can_write.then(|| {
        view! {
            <div>
                <Button
                    attr:r#type="submit"
                    size=ButtonSize::Sm
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    {move || if pending.get() { "Salvataggio…" } else { SAVE_KEYS }}
                </Button>
            </div>
        }
    });
    let copy_form = can_write.then(|| {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        view! {
            <ActionForm action=copy>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="mac" value=mac />
                <input type="hidden" name="mode" value="copy" />
                <div class="flex flex-wrap items-center gap-3">
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="submit"
                        attr:disabled=move || !hydrated.get() || copy.pending().get()
                    >
                        {KEYS_COPY_TEMPLATE}
                    </Button>
                    <span class="text-xs text-muted-foreground">{KEYS_COPY_HINT}</span>
                </div>
            </ActionForm>
        }
    });
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="KeysTab">
            <CopySkippedNotice rows=skipped />
            <KeyWarnings warnings=view.warnings.clone() />
            <SectionCard title=crate::phones::TAB_KEYS>
                <div class="flex flex-col gap-4">
                    {move || general.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                    <RowErrorsNotice errors=errors />
                    <CopyErrorsNotice errors=copy_errors />
                    <ActionForm action=save>
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        <input type="hidden" name="mac" value=mac.clone() />
                        <div class="flex flex-col gap-4">
                            {mode_field}
                            {editor}
                            {save_button}
                        </div>
                    </ActionForm>
                    {copy_form}
                    <NoScriptNotice />
                </div>
            </SectionCard>
            <EffectiveKeys rows=view.effective.clone() />
        </div>
    }
    .into_any()
}

// --------------------------------------------- editor del modello ----

/// Esito dall'URL (`?esito=modello_salvato`): solo valori noti.
pub fn template_notice(outcome: Option<String>) -> Option<&'static str> {
    (outcome.as_deref() == Some("modello_salvato")).then_some(TEMPLATE_SAVED)
}

/// Pagina dell'editor del modello dei tasti (`Phones: Lettura`;
/// salvataggio ed eliminazione con `Scrittura`).
#[component]
pub fn KeyTemplatePage() -> impl IntoView {
    let tenant = path_param("tenant");
    let vendor = path_param("vendor");
    let model = path_param("model");
    let can_write = current_permissions().phones >= AccessLevel::Scrittura;
    let notice = template_notice(use_query_map().read_untracked().get("esito"));
    let title = crate::phones::template_title(&model_label(&vendor, &model));
    let template = {
        let (tenant, vendor, model) = (tenant.clone(), vendor.clone(), model.clone());
        Resource::new(
            || (),
            move |_| phone_key_template(tenant.clone(), vendor.clone(), model.clone()),
        )
    };
    let back = format!("/{tenant}/admin/phones?scheda=modelli");
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title=title
                    description=TEMPLATE_EDITOR_DESCRIPTION
                    actions=Some(view! {
                        <a href=back rel="external" class=link_button_class(ButtonVariant::Outline)>
                            {crate::phones::TAB_TEMPLATES}
                        </a>
                    }
                        .into_any())
                />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, vendor, model) = (tenant.clone(), vendor.clone(), model.clone());
                        Suspend::new(async move {
                            match template.await {
                                Ok(Some(view)) => view! {
                                    <TemplateEditor view=view tenant=tenant vendor=vendor model=model can_write=can_write />
                                }
                                .into_any(),
                                Ok(None) => view! {
                                    <EmptyState title="Modello inesistente" description=TEMPLATE_NOT_FOUND />
                                }
                                .into_any(),
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Editor del modello dei tasti e, se salvato, la sua eliminazione.
#[component]
fn TemplateEditor(
    view: KeyTemplateView,
    tenant: String,
    vendor: String,
    model: String,
    can_write: bool,
) -> impl IntoView {
    let save = ServerAction::<PhoneKeyTemplateSave>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let errors = Signal::derive(move || save_outcome(save.value().get()).0);
    let general = Signal::derive(move || save_outcome(save.value().get()).1);
    let alert_tenant = tenant.clone();
    let modules = view.model.expansion.as_ref().map_or(0, |e| e.max_modules);
    let save_button = can_write.then(|| {
        view! {
            <div>
                <Button
                    attr:r#type="submit"
                    size=ButtonSize::Sm
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    {move || if pending.get() { "Salvataggio…" } else { SAVE_TEMPLATE }}
                </Button>
            </div>
        }
    });
    let delete = (can_write && view.updated_at_unix.is_some()).then(|| {
        view! {
            <TemplateDeleteCard
                tenant=tenant.clone()
                vendor=vendor.clone()
                model=model.clone()
            />
        }
    });
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="TemplateEditor">
            {move || general.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <RowErrorsNotice errors=errors />
            <ActionForm action=save>
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="vendor" value=vendor.clone() />
                <input type="hidden" name="model" value=model.clone() />
                <div class="flex flex-col gap-3">
                    <KeysEditor
                        model=view.model.clone()
                        modules=modules
                        keys=view.keys.clone()
                        choices=view.choices.clone()
                        editable=can_write
                        errors=errors
                    />
                    {save_button}
                </div>
            </ActionForm>
            {delete}
        </div>
    }
    .into_any()
}

/// Eliminazione del modello dei tasti, con conferma (Dialog del registro).
#[component]
fn TemplateDeleteCard(tenant: String, vendor: String, model: String) -> impl IntoView {
    let delete = ServerAction::<PhoneKeyTemplateDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let shown = model_label(&vendor, &model);
    let confirm = {
        let (tenant, vendor, model) = (tenant.clone(), vendor.clone(), model.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant.clone() />
                    <input type="hidden" name="vendor" value=vendor.clone() />
                    <input type="hidden" name="model" value=model.clone() />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        {DELETE_TEMPLATE}
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title=DELETE_TEMPLATE
            description=TEMPLATE_DELETE_DESCRIPTION
            question=crate::phones::delete_template_question(&shown)
            blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="il modello dei tasti"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}

/// Etichetta di un campo con il suo aiuto (per i campi senza `name` nel
/// modulo, come le righe delle linee in più).
#[component]
pub fn PlainField(
    label: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional_no_strip)] error: Option<String>,
    children: Children,
) -> impl IntoView {
    view! {
        <Field class="gap-2">
            <FieldLabel>{label}</FieldLabel>
            {children()}
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {error.map(|error| view! { <FieldError>{error}</FieldError> })}
        </Field>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::ExpansionView;

    fn model(keys: u16, line_keys: u16, expansion: Option<(u16, u8)>) -> ModelView {
        ModelView {
            vendor: "grandstream".into(),
            model: "GRP2614".into(),
            dect: false,
            lines: 4,
            keys,
            line_keys,
            expansion: expansion.map(|(keys, max_modules)| ExpansionView {
                name: "GBX20".into(),
                keys,
                max_modules,
            }),
        }
    }

    #[test]
    fn positions_cover_phone_and_mounted_modules() {
        let m = model(27, 27, Some((20, 3)));
        assert_eq!(positions(&m, 0).len(), 27);
        assert_eq!(positions(&m, 2).len(), 67);
        assert_eq!(positions(&m, 9).len(), 87);
        assert_eq!(positions(&m, 1)[27], (1, 1));
    }

    #[test]
    fn line_only_on_line_keys() {
        let m = model(16, 4, Some((20, 4)));
        assert!(line_allowed(&m, 0, 4));
        assert!(!line_allowed(&m, 0, 5));
        assert!(!line_allowed(&m, 1, 1));
        let m = model(27, 27, Some((20, 3)));
        assert!(line_allowed(&m, 1, 1));
    }

    #[test]
    fn value_options_keep_a_vanished_value() {
        let m = model(27, 27, None);
        let choices = KeyChoices::default();
        let options = value_options("blf", "999", &m, &choices);
        assert_eq!(options[0], ("999".to_string(), "999".to_string()));
        let options = value_options("service", "", &m, &choices);
        assert_eq!(options[0].1, CHOOSE);
        assert_eq!(options.len(), 7);
    }

    /// I1: la copia dal modello rifiutata mostra ogni posizione con il suo
    /// errore, anche fuori dalle righe dell'editor (modulo 1 su un
    /// telefono senza moduli).
    #[cfg(feature = "ssr")]
    #[test]
    fn copy_errors_show_each_position() {
        use crate::phones::{KEY_EXTENSION_MISSING, KEY_POSITION_MISSING};
        let rows = vec![
            KeyErrorRow {
                module: 1,
                index: 3,
                message: KEY_POSITION_MISSING.to_string(),
            },
            KeyErrorRow {
                module: 0,
                index: 2,
                message: KEY_EXTENSION_MISSING.to_string(),
            },
        ];
        let html = crate::render_ssr(move || {
            let errors = Signal::stored(rows);
            view! { <CopyErrorsNotice errors=errors /> }.to_html()
        });
        let html = html.replace("&#x27;", "'");
        for expected in [
            "data-name=\"CopyErrorsNotice\"".to_string(),
            KEYS_COPY_FAILED.to_string(),
            key_error_text(1, 3, KEY_POSITION_MISSING),
            key_error_text(0, 2, KEY_EXTENSION_MISSING),
        ] {
            assert!(html.contains(&expected), "{expected}: {html}");
        }
        let empty = crate::render_ssr(|| {
            view! { <CopyErrorsNotice errors=Signal::stored(Vec::new()) /> }.to_html()
        });
        assert!(!empty.contains("CopyErrorsNotice"), "{empty}");
    }

    /// Tasti del modello non copiati (dall'URL della pagina): un avviso con
    /// la posizione e il motivo di ognuno, non un errore.
    #[cfg(feature = "ssr")]
    #[test]
    fn skipped_keys_show_each_position_as_a_notice() {
        use crate::phones::{KEY_POSITION_MISSING, KEYS_NOT_COPIED, parse_skipped};
        let rows = parse_skipped(Some(&crate::phones::skipped_query(&[KeyErrorRow {
            module: 1,
            index: 3,
            message: KEY_POSITION_MISSING.to_string(),
        }])));
        assert_eq!(rows.len(), 1);
        let html = crate::render_ssr(move || view! { <CopySkippedNotice rows=rows /> }.to_html());
        let html = html.replace("&#x27;", "'");
        for expected in [
            "data-name=\"CopySkippedNotice\"".to_string(),
            "role=\"status\"".to_string(),
            KEYS_NOT_COPIED.to_string(),
            key_error_text(1, 3, KEY_POSITION_MISSING),
        ] {
            assert!(html.contains(&expected), "{expected}: {html}");
        }
        let empty = crate::render_ssr(|| view! { <CopySkippedNotice rows=Vec::new() /> }.to_html());
        assert!(!empty.contains("CopySkippedNotice"), "{empty}");
    }

    /// Scelta del modo dei tasti (m-UI1): le «choice card» del registro
    /// rust-ui, `FieldLabel` con dentro un `Field` orizzontale,
    /// `FieldContent` (titolo e descrizione) e il `RadioGroupItem`, senza
    /// una card fatta a mano.
    #[cfg(feature = "ssr")]
    #[test]
    fn keys_mode_uses_the_registry_choice_cards() {
        use crate::phones::{KEYS_CUSTOM_HINT, KEYS_INHERIT_HINT, KEYS_MODE_LABEL};
        let html = crate::render_ssr(|| {
            let mode = RwSignal::new("inherit".to_string());
            view! { <KeysModeChoice mode=mode /> }.to_html()
        });
        let html = html.replace("&#x27;", "'");
        assert!(html.contains("data-name=\"FieldSet\""), "{html}");
        assert!(html.contains("data-slot=\"field-legend\""), "{html}");
        assert!(html.contains(KEYS_MODE_LABEL), "{html}");
        assert!(html.contains("data-name=\"RadioGroup\""), "{html}");
        assert_eq!(
            html.matches("data-slot=\"field-label\"").count(),
            2,
            "{html}"
        );
        assert_eq!(html.matches("data-name=\"Field\"").count(), 2, "{html}");
        assert_eq!(
            html.matches("data-name=\"FieldContent\"").count(),
            2,
            "{html}"
        );
        assert_eq!(
            html.matches("data-name=\"FieldTitle\"").count(),
            2,
            "{html}"
        );
        assert_eq!(
            html.matches("data-name=\"RadioGroupItem\"").count(),
            2,
            "{html}"
        );
        for text in [
            KEYS_INHERIT,
            KEYS_CUSTOM,
            KEYS_INHERIT_HINT,
            KEYS_CUSTOM_HINT,
        ] {
            assert!(html.contains(text), "{text}: {html}");
        }
        for id in ["keys-mode-inherit", "keys-mode-custom"] {
            assert!(html.contains(&format!("for=\"{id}\"")), "{id}: {html}");
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}: {html}");
        }
        // Niente card a mano: nessuna classe di stato scritta nella pagina.
        assert!(!html.contains("has-[[data-state=checked]]"), "{html}");
    }
}
