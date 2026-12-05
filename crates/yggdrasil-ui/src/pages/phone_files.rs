//! File personalizzati e firmware del tenant (Fase 3, pezzo 3):
//! - scheda «File personalizzati» della pagina dei telefoni ([`FilesTab`],
//!   `Phones: Lettura`): i modelli in uso o con un template, mai la
//!   sorgente; «Modifica» solo con `Scrittura`;
//! - editor (`/{t}/admin/phones/files/{vendor}/{model}`, `Scrittura`): modo,
//!   sorgente, variabili, anteprima mascherata per il telefono di esempio o
//!   per un telefono vero, errori per riga, avvisi, «Ripristina il
//!   predefinito»;
//! - scheda «Firmware» ([`FirmwareTab`]): firmware per modello con la scelta
//!   del tenant (`Scrittura`).
//!
//! La sorgente arriva solo nell'editor, che richiede `Scrittura`. Dopo
//! un'azione riuscita la pagina si ricarica con l'avviso e il toast
//! dell'esito (`?esito=…`).

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
    FieldSet, FieldTitle, FieldVariant,
};
use crate::components::ui::radio_button::{RadioGroup, RadioGroupItem};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::textarea::Textarea;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CellFn, EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SectionCard,
    SuccessNotice, general_error, link_button_class, use_hydrated,
};
use crate::pages::phones::model_label;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::phones::{
    CANCEL, CHOICE_LABEL, CHOICE_OFF, CHOICE_PLATFORM, EDIT_FILE, EFFECTIVE_FIRMWARE_LABEL,
    ERROR_BADGE, ESCAPE_HELP, FILE_MODES, FILES_DESCRIPTION, FIRMWARE_DESCRIPTION,
    FIRMWARE_SOURCES, GENERATED_SOURCE, LAST_ERROR_TITLE, MODE_GENERATED, MODE_LABEL, MODE_REPLACE,
    MODEL_LABEL, MODEL_MISSING_TITLE, NO_FILES, NO_FIRMWARE_ROWS, NO_FIRMWARE_VENDOR, NO_VERSION,
    OUTDATED_LABEL, PHONES_COUNT_LABEL, PLATFORM_DEFAULT_LABEL, PREVIEW_BUTTON, PREVIEW_FOR_LABEL,
    PREVIEW_MASKED_NOTE, PREVIEWING, REPLACE_HINT, RESET_TEMPLATE, RESET_TEMPLATE_DESCRIPTION,
    SAMPLE_PHONE, SAVE_FILE, SAVING, SOURCE_LABEL, START_FROM_GENERATED, TAB_FILES, TAB_FIRMWARE,
    TEMPLATE_ERRORS_TITLE, TEMPLATE_WARNINGS_TITLE, UPDATED_LABEL, VARIABLES, VARIABLES_LABEL,
    VARIABLES_NOTE, choice_label, choice_value, file_editor_title, firmware_missing_text,
    format_mac, insertion_point, label_of, last_error_phone, line_error_text,
    reset_template_question,
};
use crate::server::{
    FileTemplateEditorView, FileTemplateRowView, FirmwareRowView, PhoneFileDelete,
    PhoneFilePreview, PhoneFileSave, PhoneFirmwareChoice, TemplateErrorRow, TemplateSaveOutcome,
    phone_file,
};
use icons::{ChevronRight, FileCode};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Pagina dell'editor del file personalizzato di `vendor`/`model`.
pub fn file_href(tenant: &str, vendor: &str, model: &str) -> String {
    format!("/{tenant}/admin/phones/files/{vendor}/{model}")
}

/// Testo di un errore della sorgente: «Riga 3: …».
pub fn template_error_text(error: &TemplateErrorRow) -> String {
    line_error_text(error.line, &error.message)
}

/// «Ripristina il predefinito» c'è se il file personalizzato era già
/// salvato all'apertura o se un salvataggio di questa pagina è riuscito
/// (anche con avvisi, quando la pagina non si ricarica).
pub fn shows_reset(saved: bool, outcome: Option<&TemplateSaveOutcome>) -> bool {
    saved || outcome.is_some_and(|outcome| outcome.errors.is_empty())
}

/// Data di un aggiornamento, o «—».
fn date_label(at: Option<i64>) -> String {
    at.map_or_else(|| "—".to_string(), format_restart)
}

// ------------------------------------------------- scheda dei file ----

/// Scheda «File personalizzati»: Data Grid dei modelli in uso o con un
/// template, con modo, data, telefoni e Badge «Errore».
#[component]
pub fn FilesTab(rows: Vec<FileTemplateRowView>, tenant: String, can_write: bool) -> impl IntoView {
    if rows.is_empty() {
        return view! {
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="FilesTab">
                <p class="text-sm text-muted-foreground">{FILES_DESCRIPTION}</p>
                <EmptyState
                    title=TAB_FILES
                    description=NO_FILES
                    icon=view! { <FileCode /> }.into_any()
                />
            </div>
        }
        .into_any();
    }
    let columns = vec![
        GridColumn::new("model", MODEL_LABEL, 170)
            .primary()
            .pinned(),
        GridColumn::new("mode", MODE_LABEL, 200).grow(),
        GridColumn::new("updated", UPDATED_LABEL, 230).hideable(),
        GridColumn::new("phones", PHONES_COUNT_LABEL, 110).class("tabular-nums"),
    ];
    let cell: CellFn<FileTemplateRowView> = Arc::new(
        |row: &FileTemplateRowView, column: &'static str| match column {
            "model" => model_label(&row.vendor, &row.model).into_any(),
            "mode" => {
                let label = row
                    .mode
                    .as_deref()
                    .map_or_else(|| MODE_GENERATED.to_string(), |m| label_of(&FILE_MODES, m));
                let error = row.error.then(|| {
                    view! { <Badge variant=BadgeVariant::Destructive>{ERROR_BADGE}</Badge> }
                });
                view! {
                    <span class="flex items-center gap-2">
                        <span class=if row.mode.is_some() { "" } else { "text-muted-foreground" }>{label}</span>
                        {error}
                    </span>
                }
                .into_any()
            }
            "updated" => date_label(row.updated_at_unix).into_any(),
            _ => row.phones.to_string().into_any(),
        },
    );
    let href = {
        let tenant = tenant.clone();
        move |row: &FileTemplateRowView| file_href(&tenant, &row.vendor, &row.model)
    };
    let row_href = {
        let href = href.clone();
        Arc::new(move |row: &FileTemplateRowView| can_write.then(|| href(row)))
    };
    let actions = can_write.then(|| {
        Arc::new(move |row: &FileTemplateRowView| {
            view! {
                <a href=href(row) rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {EDIT_FILE}
                </a>
            }
            .into_any()
        }) as crate::pages::manage::RowFn<FileTemplateRowView, AnyView>
    });
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="FilesTab">
            <p class="text-sm text-muted-foreground">{FILES_DESCRIPTION}</p>
            <ListGrid
                label=TAB_FILES
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &FileTemplateRowView| format!("{}/{}", row.vendor, row.model))
                cell=cell
                row_href=row_href
                actions=actions.unwrap_or_else(|| Arc::new(|_: &FileTemplateRowView| ().into_any()))
                actions_width=130
                empty=|| NO_FILES
                unbounded=true
            />
        </div>
    }
    .into_any()
}

// ---------------------------------------------- scheda dei firmware ----

/// Opzioni del Select della scelta: «Come la piattaforma», «Non gestire» e
/// le versioni della libreria per il modello.
pub fn choice_options(row: &FirmwareRowView) -> Vec<(String, String)> {
    let mut options = vec![
        ("platform".to_string(), CHOICE_PLATFORM.to_string()),
        ("off".to_string(), CHOICE_OFF.to_string()),
    ];
    let mut versions = row.available.clone();
    if let Some(version) = &row.choice_version
        && !versions.contains(version)
    {
        versions.push(version.clone());
    }
    options.extend(
        versions
            .into_iter()
            .map(|version| (choice_value("version", Some(&version)), version)),
    );
    options
}

/// Scheda «Firmware»: per ogni modello il predefinito della piattaforma, la
/// scelta del tenant (Select con `Scrittura`), il firmware effettivo, i
/// telefoni e quelli da aggiornare.
#[component]
pub fn FirmwareTab(rows: Vec<FirmwareRowView>, tenant: String, can_write: bool) -> impl IntoView {
    let choose = ServerAction::<PhoneFirmwareChoice>::new();
    let hydrated = use_hydrated();
    let pending = choose.pending();
    let error = Signal::derive(move || choose.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let vendor_alert = view! {
        <Alert attr:role="status" class="text-muted-foreground">
            <AlertDescription>{NO_FIRMWARE_VENDOR}</AlertDescription>
        </Alert>
    };
    if rows.is_empty() {
        return view! {
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="FirmwareTab">
                <p class="text-sm text-muted-foreground">{FIRMWARE_DESCRIPTION}</p>
                {vendor_alert}
                <EmptyState title=TAB_FIRMWARE description=NO_FIRMWARE_ROWS />
            </div>
        }
        .into_any();
    }
    let columns = vec![
        GridColumn::new("model", MODEL_LABEL, 170)
            .primary()
            .pinned(),
        GridColumn::new("default", PLATFORM_DEFAULT_LABEL, 200).hideable(),
        GridColumn::new("choice", CHOICE_LABEL, if can_write { 320 } else { 200 }).grow(),
        GridColumn::new("effective", EFFECTIVE_FIRMWARE_LABEL, 220),
        GridColumn::new("phones", PHONES_COUNT_LABEL, 100).class("tabular-nums"),
        GridColumn::new("outdated", OUTDATED_LABEL, 130).class("tabular-nums"),
    ];
    let cell_tenant = tenant.clone();
    let cell: CellFn<FirmwareRowView> = Arc::new(
        move |row: &FirmwareRowView, column: &'static str| match column {
            "model" => model_label(&row.vendor, &row.model).into_any(),
            "default" => row
                .platform_default
                .clone()
                .unwrap_or_else(|| NO_VERSION.to_string())
                .into_any(),
            "choice" if can_write => {
                let id = format!("firmware-{}-{}", row.vendor, row.model);
                let selected = choice_value(&row.choice, row.choice_version.as_deref());
                let options = choice_options(row)
                    .into_iter()
                    .map(|(value, text)| {
                        let chosen = value == selected;
                        view! { <option value=value selected=chosen>{text}</option> }
                    })
                    .collect_view();
                let label = format!("{CHOICE_LABEL} {}", model_label(&row.vendor, &row.model));
                let (tenant, vendor, model) =
                    (cell_tenant.clone(), row.vendor.clone(), row.model.clone());
                view! {
                    <ActionForm action=choose attr:class="flex w-full items-center gap-2">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="vendor" value=vendor />
                        <input type="hidden" name="model" value=model />
                        <SelectNative id=id name="choice" class="h-8 min-w-0 flex-1" value=RwSignal::new(selected).read_only() attr:aria-label=label>
                            {options}
                        </SelectNative>
                        <Button
                            attr:r#type="submit"
                            size=ButtonSize::Sm
                            variant=ButtonVariant::Outline
                            attr:disabled=move || !hydrated.get() || pending.get()
                        >
                            {SAVE_FILE}
                        </Button>
                    </ActionForm>
                }
                .into_any()
            }
            "choice" => choice_label(&row.choice, row.choice_version.as_deref()).into_any(),
            "effective" => {
                let text = row
                    .effective
                    .clone()
                    .unwrap_or_else(|| NO_VERSION.to_string());
                let source = label_of(&FIRMWARE_SOURCES, &row.source);
                let missing = row.missing.clone().map(|version| {
                    let title = firmware_missing_text(&version);
                    view! { <Badge variant=BadgeVariant::Destructive attr:title=title>{version}</Badge> }
                });
                view! {
                    <span class="flex flex-col">
                        <span class="flex items-center gap-2">{text}{missing}</span>
                        <span class="text-xs text-muted-foreground">{source}</span>
                    </span>
                }
                .into_any()
            }
            "phones" => row.phones.to_string().into_any(),
            _ => {
                if row.outdated > 0 {
                    let outdated = row.outdated.to_string();
                    view! { <Badge variant=BadgeVariant::Secondary>{outdated}</Badge> }.into_any()
                } else {
                    "0".into_any()
                }
            }
        },
    );
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="FirmwareTab">
            <p class="text-sm text-muted-foreground">{FIRMWARE_DESCRIPTION}</p>
            {vendor_alert}
            {move || general_error(error.get(), &[]).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <ListGrid
                label=TAB_FIRMWARE
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &FirmwareRowView| format!("{}/{}", row.vendor, row.model))
                cell=cell
                row_href=Arc::new(|_: &FirmwareRowView| None)
                empty=|| NO_FIRMWARE_ROWS
                unbounded=true
            />
        </div>
    }
    .into_any()
}

// ---------------------------------------------------------- editor ----

/// Avviso dell'esito dall'URL dell'editor.
pub fn file_notice(outcome: Option<String>) -> Option<&'static str> {
    (outcome.as_deref() == Some("file_salvato")).then_some(crate::phones::FILE_SAVED)
}

/// Editor del file personalizzato (`Phones: Scrittura`).
#[component]
pub fn FileEditorPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let vendor = path_param("vendor");
    let model = path_param("model");
    let notice = file_notice(use_query_map().read_untracked().get("esito"));
    let title = file_editor_title(&model_label(&vendor, &model));
    let data = {
        let (tenant, vendor, model) = (tenant.clone(), vendor.clone(), model.clone());
        Resource::new(
            || (),
            move |_| phone_file(tenant.clone(), vendor.clone(), model.clone()),
        )
    };
    let back = format!("/{tenant}/admin/phones?scheda=file");
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader
                    title=title
                    description=FILES_DESCRIPTION
                    actions=Some(view! {
                        <a href=back rel="external" class=link_button_class(ButtonVariant::Outline)>
                            {TAB_FILES}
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
                            match data.await {
                                Ok(Some(view)) => view! {
                                    <FileEditor view=view tenant=tenant vendor=vendor model=model />
                                }
                                .into_any(),
                                Ok(None) => view! {
                                    <EmptyState title=MODEL_MISSING_TITLE description=crate::phones::INVALID_FILE_MODEL />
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

/// Scelta del modo con le «choice card» del registro, con la spiegazione
/// del punto d'inserimento per il produttore.
#[component]
fn FileModeChoice(mode: RwSignal<String>, vendor: String) -> impl IntoView {
    let extra_hint = insertion_point(&vendor);
    let cards = move || {
        [
            ("extra", crate::phones::MODE_EXTRA, extra_hint),
            ("replace", MODE_REPLACE, REPLACE_HINT),
        ]
        .into_iter()
        .map(|(value, label, hint)| {
            let id = format!("file-mode-{value}");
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
            <FieldLegend variant=FieldLegendVariant::Label>{MODE_LABEL}</FieldLegend>
            <RadioGroup value=mode class="grid w-full gap-3 lg:grid-cols-2">
                {cards()}
            </RadioGroup>
        </FieldSet>
    }
}

/// Tabella delle variabili (§8.3) in un `Collapsible`, con l'escape.
#[component]
fn VariablesHelp() -> impl IntoView {
    let rows = VARIABLES
        .iter()
        .map(|(name, text)| {
            view! {
                <div class="grid gap-1 border-b py-2 last:border-b-0 md:grid-cols-[minmax(0,2fr)_minmax(0,3fr)] md:gap-4">
                    <dt class="font-mono text-xs break-words">{*name}</dt>
                    <dd class="text-sm text-muted-foreground">{*text}</dd>
                </div>
            }
        })
        .collect_view();
    view! {
        <Collapsible class="w-full rounded-md border px-3 py-2" attr:data-name="TemplateVariables">
            <CollapsibleTrigger class="flex w-full items-center gap-2 text-sm font-medium data-[state=open]:[&_svg]:rotate-90 [&_svg]:size-4 [&_svg]:transition-transform">
                <ChevronRight />
                {VARIABLES_LABEL}
            </CollapsibleTrigger>
            <CollapsibleContent>
                <div class="flex flex-col gap-3 pt-2">
                    <dl class="flex flex-col">{rows}</dl>
                    <p class="text-xs text-muted-foreground">{ESCAPE_HELP}</p>
                    <p class="text-xs text-muted-foreground">{VARIABLES_NOTE}</p>
                </div>
            </CollapsibleContent>
        </Collapsible>
    }
}

/// L'editor: modo, sorgente, variabili, anteprima, salvataggio e
/// ripristino.
#[component]
fn FileEditor(
    view: FileTemplateEditorView,
    tenant: String,
    vendor: String,
    model: String,
) -> impl IntoView {
    let mode = RwSignal::new(view.mode.clone());
    let source = RwSignal::new(view.source.clone());
    let preview_mac = RwSignal::new(String::new());
    let save = ServerAction::<PhoneFileSave>::new();
    let preview = ServerAction::<PhoneFilePreview>::new();
    let hydrated = use_hydrated();
    let saving = save.pending();
    let previewing = preview.pending();
    let save_error = Signal::derive(move || save.value().get().and_then(Result::err));
    let outcome = Signal::derive(move || save.value().get().and_then(Result::ok));
    let errors = Signal::derive(move || outcome.get().map(|o| o.errors).unwrap_or_default());
    let warnings = Signal::derive(move || outcome.get().map(|o| o.warnings).unwrap_or_default());
    let alert_tenant = tenant.clone();
    let preview_tenant = tenant.clone();
    let start_from_generated = move |_| {
        mode.set("replace".to_string());
        source.update(|text| {
            if !text.contains("generated") {
                *text = if text.trim().is_empty() {
                    GENERATED_SOURCE.to_string()
                } else {
                    format!("{GENERATED_SOURCE}\n{text}")
                };
            }
        });
    };
    let run_preview = {
        let (tenant, vendor, model) = (tenant.clone(), vendor.clone(), model.clone());
        move |_| {
            preview.dispatch(PhoneFilePreview {
                tenant: tenant.clone(),
                vendor: vendor.clone(),
                model: model.clone(),
                mode: mode.get_untracked(),
                source: source.get_untracked(),
                mac: preview_mac.get_untracked(),
            });
        }
    };
    let phone_options = view
        .phones
        .iter()
        .map(|mac| {
            let shown = format_mac(mac);
            view! { <option value=mac.clone()>{shown}</option> }
        })
        .collect_view();
    let last_error = view.last_error.clone().map(|failure| {
        let title = format!(
            "{LAST_ERROR_TITLE} · {} · {}",
            last_error_phone(&format_mac(&failure.mac)),
            date_label(failure.at_unix)
        );
        view! {
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status" attr:data-name="TemplateLastError">
                <AlertTitle>{title}</AlertTitle>
                <AlertDescription class="font-mono text-xs break-words">{failure.message}</AlertDescription>
            </Alert>
        }
    });
    // Dopo il primo salvataggio con avvisi la pagina non si ricarica: il
    // ripristino compare lo stesso (revisione finale, M4).
    let already_saved = view.saved;
    let reset = {
        let (tenant, vendor, model) = (tenant.clone(), vendor.clone(), model.clone());
        move || {
            shows_reset(already_saved, outcome.get().as_ref()).then(|| {
                view! {
                    <ResetCard
                        tenant=tenant.clone()
                        vendor=vendor.clone()
                        model=model.clone()
                    />
                }
            })
        }
    };
    let preview_result = move || {
        let tenant = preview_tenant.clone();
        match preview.value().get() {
            None => None,
            Some(Err(error)) => Some(view! { <ErrorAlert error=error tenant=tenant /> }.into_any()),
            Some(Ok(result)) => {
                let errors = (!result.errors.is_empty()).then(|| {
                    let items = result
                        .errors
                        .clone()
                        .iter()
                        .map(|error| view! { <li>{template_error_text(error)}</li> })
                        .collect_view();
                    view! {
                        <Alert class="border-destructive/50 text-destructive">
                            <AlertTitle>{TEMPLATE_ERRORS_TITLE}</AlertTitle>
                            <ul class="list-disc pl-4 text-sm">{items}</ul>
                        </Alert>
                    }
                });
                let warnings = result
                    .warnings
                    .into_iter()
                    .map(|text| {
                        view! {
                            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
                                <AlertDescription>{text}</AlertDescription>
                            </Alert>
                        }
                    })
                    .collect_view();
                Some(
                    view! {
                        {errors}
                        {warnings}
                        <pre
                            id="file-preview"
                            data-name="FilePreview"
                            class="max-h-[32rem] w-full overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre"
                        >
                            {result.text}
                        </pre>
                        <div>
                            <crate::pages::manage::CopyButton target="file-preview" label=crate::phones::COPY />
                        </div>
                    }
                    .into_any(),
                )
            }
        }
    };
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="FileEditor">
            {last_error}
            {move || general_error(save_error.get(), &["source"]).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            {move || {
                let warnings = warnings.get();
                (!warnings.is_empty())
                    .then(|| {
                        let items = warnings
                            .into_iter()
                            .map(|text| view! { <li>{text}</li> })
                            .collect_view();
                        view! {
                            <SuccessNotice message=crate::phones::FILE_SAVED />
                            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status" attr:data-name="TemplateWarnings">
                                <AlertTitle>{TEMPLATE_WARNINGS_TITLE}</AlertTitle>
                                <ul class="list-disc pl-4 text-sm">{items}</ul>
                            </Alert>
                        }
                    })
            }}
            <ActionForm action=save attr:class="w-full">
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="vendor" value=vendor.clone() />
                <input type="hidden" name="model" value=model.clone() />
                <input type="hidden" name="mode" prop:value=move || mode.get() value=view.mode.clone() />
                <div class="flex w-full min-w-0 flex-col gap-3">
                    <SectionCard title=MODE_LABEL class="w-full">
                        <FileModeChoice mode=mode vendor=vendor.clone() />
                    </SectionCard>
                    <SectionCard title=SOURCE_LABEL class="w-full">
                        <div class="flex w-full min-w-0 flex-col gap-3">
                            <Field class="gap-2" attr:data-invalid=move || if errors.get().is_empty() { "false" } else { "true" }>
                                <FieldLabel html_for="field-source">{SOURCE_LABEL}</FieldLabel>
                                <Textarea
                                    id="field-source"
                                    name="source"
                                    rows=18u32
                                    class="min-h-64 w-full font-mono text-xs leading-relaxed"
                                    bind_value=source
                                />
                                {move || {
                                    errors
                                        .get()
                                        .into_iter()
                                        .map(|error| view! { <FieldError>{template_error_text(&error)}</FieldError> })
                                        .collect_view()
                                }}
                            </Field>
                            <div class="flex flex-wrap gap-2">
                                <Button
                                    attr:r#type="button"
                                    size=ButtonSize::Sm
                                    variant=ButtonVariant::Outline
                                    attr:disabled=move || !hydrated.get()
                                    on:click=start_from_generated
                                >
                                    {START_FROM_GENERATED}
                                </Button>
                            </div>
                            <VariablesHelp />
                            <div>
                                <Button
                                    attr:r#type="submit"
                                    size=ButtonSize::Sm
                                    attr:disabled=move || !hydrated.get() || saving.get()
                                >
                                    {move || if saving.get() { SAVING } else { SAVE_FILE }}
                                </Button>
                            </div>
                        </div>
                    </SectionCard>
                </div>
            </ActionForm>
            <SectionCard title=PREVIEW_BUTTON description=PREVIEW_MASKED_NOTE class="w-full">
                <div class="flex w-full min-w-0 flex-col gap-3" data-name="FilePreviewCard">
                    <div class="flex w-full flex-col gap-2 sm:flex-row sm:items-end">
                        <Field class="gap-2 sm:max-w-sm">
                            <FieldLabel html_for="field-preview-mac">{PREVIEW_FOR_LABEL}</FieldLabel>
                            <SelectNative
                                id="field-preview-mac"
                                value=preview_mac.read_only()
                                on_change=Callback::new(move |event: leptos::ev::Event| preview_mac.set(event_target_value(&event)))
                            >
                                <option value="">{SAMPLE_PHONE}</option>
                                {phone_options}
                            </SelectNative>
                        </Field>
                        <Button
                            attr:r#type="button"
                            size=ButtonSize::Sm
                            variant=ButtonVariant::Outline
                            attr:disabled=move || !hydrated.get() || previewing.get()
                            on:click=run_preview
                        >
                            {move || if previewing.get() { PREVIEWING } else { PREVIEW_BUTTON }}
                        </Button>
                    </div>
                    {preview_result}
                </div>
            </SectionCard>
            {reset}
        </div>
    }
    .into_any()
}

/// «Ripristina il predefinito» con conferma.
#[component]
fn ResetCard(tenant: String, vendor: String, model: String) -> impl IntoView {
    let reset = ServerAction::<PhoneFileDelete>::new();
    let hydrated = use_hydrated();
    let pending = reset.pending();
    let error = Signal::derive(move || reset.value().get().and_then(Result::err));
    let question = reset_template_question(&model_label(&vendor, &model));
    let alert_tenant = tenant.clone();
    view! {
        <SectionCard title=RESET_TEMPLATE description=RESET_TEMPLATE_DESCRIPTION class="w-full">
            <div class="flex flex-col gap-2">
                {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <AlertDialog>
                    <AlertDialogTrigger variant=ButtonVariant::Destructive size=ButtonSize::Sm>
                        {RESET_TEMPLATE}
                    </AlertDialogTrigger>
                    <AlertDialogContent class="max-w-lg">
                        <AlertDialogBody>
                            <ActionForm action=reset>
                                <input type="hidden" name="tenant" value=tenant.clone() />
                                <input type="hidden" name="vendor" value=vendor.clone() />
                                <input type="hidden" name="model" value=model.clone() />
                                <div class="flex flex-col gap-4">
                                    <AlertDialogHeader>
                                        <AlertDialogTitle>{question}</AlertDialogTitle>
                                        <AlertDialogDescription>{RESET_TEMPLATE_DESCRIPTION}</AlertDialogDescription>
                                    </AlertDialogHeader>
                                    <AlertDialogFooter>
                                        <AlertDialogClose>{CANCEL}</AlertDialogClose>
                                        <Button
                                            variant=ButtonVariant::Destructive
                                            attr:r#type="submit"
                                            attr:data-dialog-close=use_dialog_trigger_id()
                                            attr:disabled=move || !hydrated.get() || pending.get()
                                        >
                                            {RESET_TEMPLATE}
                                        </Button>
                                    </AlertDialogFooter>
                                </div>
                            </ActionForm>
                        </AlertDialogBody>
                    </AlertDialogContent>
                </AlertDialog>
            </div>
        </SectionCard>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revisione finale, M4: il ripristino compare dopo il primo
    /// salvataggio riuscito con avvisi, senza ricaricare la pagina.
    #[test]
    fn reset_shows_after_a_save_with_warnings() {
        let with_warnings = TemplateSaveOutcome {
            errors: Vec::new(),
            warnings: vec!["avviso".into()],
        };
        let refused = TemplateSaveOutcome {
            errors: vec![TemplateErrorRow {
                line: Some(2),
                message: "errore".into(),
            }],
            warnings: Vec::new(),
        };
        assert!(!shows_reset(false, None));
        assert!(shows_reset(false, Some(&with_warnings)));
        assert!(!shows_reset(false, Some(&refused)));
        assert!(shows_reset(true, None));
        assert!(shows_reset(true, Some(&refused)));
        assert_eq!(template_error_text(&refused.errors[0]), "Riga 2: errore");
    }
}
