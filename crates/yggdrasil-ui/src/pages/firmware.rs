//! Pagina di piattaforma «Firmware» (`/platform/admin/firmware`, Fase 3,
//! pezzo 3):
//! - occupazione della libreria (Progress, somma sul massimo);
//! - caricamento: produttore, modelli (Checkbox), versione, file, SHA-256
//!   facoltativo e nota; prima la dimensione nel client e il controllo
//!   preventivo senza corpo `POST /platform/firmware/check` (revisione
//!   finale I4: un rifiuto del caricamento prima del corpo arriva al
//!   browser come errore di rete), poi il file va come corpo a `POST
//!   /platform/firmware` con un `XmlHttpRequest` (stessa rotta e stessi
//!   errori della REST), con il Progress dell'invio;
//! - libreria (Data Grid) con «File mancante», chi usa ogni voce, modifica
//!   di modelli e nota in un Dialog e cancellazione con AlertDialog (un 409
//!   torna con i riferimenti);
//! - predefiniti per modello con un Select.
//!
//! Dopo un'azione riuscita la pagina si ricarica con l'avviso e il toast
//! (`?esito=…`).

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::dialog::{
    Dialog, DialogClose, DialogContent, DialogTrigger, use_dialog_trigger_id,
};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::progress::Progress;
use crate::components::ui::select_native::SelectNative;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CellFn, CopyButton, EmptyState, ErrorAlert, FORM_GRID, GridColumn, ListGrid, Loading,
    NoScriptNotice, RowFn, SectionCard, SuccessNotice, encode_query, general_error, use_hydrated,
};
use crate::pages::phones::model_label;
use crate::pages::{PageHeader, PlatformShell};
use crate::phones::{
    CANCEL, DEFAULTS_DESCRIPTION, DEFAULTS_TITLE, DELETE_FIRMWARE, EDIT_FIRMWARE, FILE_LABEL,
    FILE_MISSING_BADGE, FIRMWARE_IN_USE, FIRMWARE_IN_USE_TITLE, FIRMWARE_PAGE_DESCRIPTION,
    FIRMWARE_PAGE_TITLE, LIBRARY_EMPTY, LIBRARY_TITLE, MODEL_LABEL, MODELS_LABEL,
    NO_FIRMWARE_VENDOR, NO_VERSION, NOT_USED, NOTE_LABEL, SAVE_FIRMWARE, SHA256_HINT, SHA256_LABEL,
    SHA256_OPTIONAL_LABEL, SIZE_LABEL, UPLOAD_BUTTON, UPLOAD_NO_FILE, UPLOAD_NO_MODELS,
    UPLOAD_TITLE, UPLOADED_LABEL, UPLOADING, USAGE_LABEL, USED_BY_LABEL, VENDOR_LABEL, VENDORS,
    VERSION_LABEL, delete_firmware_question, edit_firmware_title, firmware_size_label, label_of,
    library_usage_label, library_usage_percent, upload_error, validate_firmware_note,
    validate_sha256, validate_version, vendor_has_firmware,
};
use crate::server::{
    FirmwareDefaultRow, FirmwareEntryView, FirmwareLibraryView, ManageError, ModelView,
    PlatformFirmwareDefault, PlatformFirmwareDelete, PlatformFirmwareUpdate, platform_firmware,
};
use icons::HardDriveDownload;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi.
const LOGIN: &str = "platform";
/// Rotta REST del caricamento.
pub const UPLOAD_URL: &str = "/platform/firmware";
/// Rotta REST del controllo preventivo del caricamento, senza corpo.
pub const CHECK_URL: &str = "/platform/firmware/check";

/// Avviso dell'esito dall'URL (`?esito=…`): solo valori noti, testo fisso.
pub fn firmware_notice(outcome: Option<String>) -> Option<&'static str> {
    let text = match outcome.as_deref()? {
        "firmware_caricato" => crate::phones::FIRMWARE_UPLOADED,
        "firmware_aggiornato" => crate::phones::FIRMWARE_UPDATED,
        "firmware_eliminato" => crate::phones::FIRMWARE_DELETED,
        "predefinito_salvato" => crate::phones::DEFAULT_SAVED,
        _ => return None,
    };
    Some(text)
}

/// Pagina «Firmware» (sessione di piattaforma).
#[component]
pub fn FirmwarePage() -> impl IntoView {
    let notice = firmware_notice(use_query_map().read_untracked().get("esito"));
    let data = Resource::new(|| (), |_| platform_firmware());
    view! {
        <PlatformShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader title=FIRMWARE_PAGE_TITLE description=FIRMWARE_PAGE_DESCRIPTION />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => view! { <FirmwareSections view=view /> }.into_any(),
                                Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Le sezioni della pagina.
#[component]
fn FirmwareSections(view: FirmwareLibraryView) -> impl IntoView {
    let percent = library_usage_percent(view.total_size, view.quota);
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3">
            <SectionCard title=USAGE_LABEL class="w-full">
                <div class="flex flex-col gap-2" data-name="FirmwareUsage">
                    <Progress value=Signal::stored(percent) />
                    <span class="text-sm text-muted-foreground tabular-nums">
                        {library_usage_label(view.total_size, view.quota)}
                    </span>
                </div>
            </SectionCard>
            <UploadCard models=view.models.clone() max_file=view.max_file />
            <LibraryCard entries=view.entries.clone() models=view.models.clone() />
            <DefaultsCard rows=view.defaults.clone() />
        </div>
    }
}

// ------------------------------------------------------ caricamento ----

/// Stato del caricamento: in corso, o fallito con il messaggio e il testo
/// della risposta della REST.
#[derive(Debug, Clone, PartialEq)]
enum Upload {
    Idle,
    Sending,
    Failed(String, Option<String>),
}

/// Query del caricamento (`vendor`, `version`, `models`, `file_name`,
/// `sha256`, `note`), codificata.
pub fn upload_query(
    vendor: &str,
    version: &str,
    models: &[String],
    file_name: &str,
    sha256: Option<&str>,
    note: &str,
) -> String {
    let mut query = format!(
        "vendor={}&version={}&models={}&file_name={}",
        encode_query(vendor),
        encode_query(version),
        encode_query(&models.join(",")),
        encode_query(file_name)
    );
    if let Some(sha) = sha256 {
        query.push_str(&format!("&sha256={}", encode_query(sha)));
    }
    if !note.trim().is_empty() {
        query.push_str(&format!("&note={}", encode_query(note.trim())));
    }
    query
}

/// Testo della risposta della REST da mostrare: solo per i rifiuti che ne
/// hanno uno (409, 413, 422, 507), corto e su una riga.
fn response_detail(status: u16, text: String) -> Option<String> {
    let text = text.trim().to_string();
    (matches!(status, 409 | 413 | 422 | 507)
        && !text.is_empty()
        && text.chars().count() <= 300
        && !text.contains('<'))
    .then_some(text)
}

/// Manda il file come corpo della rotta REST, con l'avanzamento; finito,
/// ricarica la pagina con l'avviso.
fn send_firmware(
    url: String,
    file: web_sys::File,
    progress: RwSignal<f64>,
    state: RwSignal<Upload>,
) {
    let fail = move |status: u16, detail: Option<String>| {
        state.set(Upload::Failed(upload_error(status).to_string(), detail));
    };
    let Ok(request) = web_sys::XmlHttpRequest::new() else {
        fail(0, None);
        return;
    };
    if request.open("POST", &url).is_err()
        || request
            .set_request_header("Content-Type", "application/octet-stream")
            .is_err()
    {
        fail(0, None);
        return;
    }
    if let Ok(upload) = request.upload() {
        let on_progress = Closure::<dyn FnMut(web_sys::ProgressEvent)>::new(
            move |event: web_sys::ProgressEvent| {
                if event.length_computable() && event.total() > 0.0 {
                    progress.set(event.loaded() / event.total() * 100.0);
                }
            },
        );
        upload.set_onprogress(Some(on_progress.as_ref().unchecked_ref()));
        on_progress.forget();
    }
    let finished = request.clone();
    let on_done = Closure::<dyn FnMut()>::new(move || {
        let status = finished.status().unwrap_or(0);
        if (200..300).contains(&status) {
            if let Some(window) = web_sys::window() {
                let _ = window
                    .location()
                    .set_href("/platform/admin/firmware?esito=firmware_caricato");
            }
        } else {
            let text = finished.response_text().ok().flatten().unwrap_or_default();
            state.set(Upload::Failed(
                upload_error(status).to_string(),
                response_detail(status, text),
            ));
        }
    });
    request.set_onloadend(Some(on_done.as_ref().unchecked_ref()));
    on_done.forget();
    state.set(Upload::Sending);
    if request.send_with_opt_blob(Some(&file)).is_err() {
        fail(0, None);
    }
}

/// Controllo preventivo senza corpo (`check_url`): con 204 manda il file
/// ([`send_firmware`]); altrimenti lo stesso testo che il caricamento
/// avrebbe dato prima di leggere il corpo.
fn check_then_send(
    check_url: String,
    url: String,
    file: web_sys::File,
    progress: RwSignal<f64>,
    state: RwSignal<Upload>,
) {
    let fail = move |status: u16, detail: Option<String>| {
        state.set(Upload::Failed(upload_error(status).to_string(), detail));
    };
    let Ok(request) = web_sys::XmlHttpRequest::new() else {
        fail(0, None);
        return;
    };
    if request.open("POST", &check_url).is_err() {
        fail(0, None);
        return;
    }
    let finished = request.clone();
    let file = std::cell::RefCell::new(Some(file));
    let on_done = Closure::<dyn FnMut()>::new(move || {
        let status = finished.status().unwrap_or(0);
        if (200..300).contains(&status) {
            if let Some(file) = file.borrow_mut().take() {
                send_firmware(url.clone(), file, progress, state);
            }
        } else {
            let text = finished.response_text().ok().flatten().unwrap_or_default();
            state.set(Upload::Failed(
                upload_error(status).to_string(),
                response_detail(status, text),
            ));
        }
    });
    request.set_onloadend(Some(on_done.as_ref().unchecked_ref()));
    on_done.forget();
    state.set(Upload::Sending);
    if request.send().is_err() {
        fail(0, None);
    }
}

/// Riquadro del caricamento.
#[component]
fn UploadCard(models: Vec<ModelView>, max_file: u64) -> impl IntoView {
    let hydrated = use_hydrated();
    let vendors: Vec<(&str, &str)> = VENDORS
        .iter()
        .copied()
        .filter(|(value, _)| vendor_has_firmware(value))
        .collect();
    let vendor = RwSignal::new(
        vendors
            .first()
            .map(|(v, _)| v.to_string())
            .unwrap_or_default(),
    );
    let chosen = RwSignal::new(Vec::<String>::new());
    let version = RwSignal::new(String::new());
    let sha256 = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let progress = RwSignal::new(0.0);
    let state = RwSignal::new(Upload::Idle);
    let input = NodeRef::<leptos::html::Input>::new();
    let models = StoredValue::new(models);
    let vendor_options = vendors
        .iter()
        .map(|(value, label)| view! { <option value=*value>{*label}</option> })
        .collect_view();
    let checkboxes = move || {
        let current = vendor.get();
        models.with_value(|models| {
            models
                .iter()
                .filter(|m| m.vendor == current)
                .map(|m| {
                    let name = m.model.clone();
                    let id = format!("firmware-model-{}", m.model);
                    let label_for = id.clone();
                    let checked_name = name.clone();
                    let toggled = name.clone();
                    view! {
                        <label for=label_for class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-accent">
                            <Checkbox
                                attr:id=id
                                aria_label=name.clone()
                                checked=Signal::derive(move || chosen.with(|c| c.contains(&checked_name)))
                                on_checked_change=Callback::new(move |on: bool| {
                                    chosen.update(|c| {
                                        c.retain(|m| *m != toggled);
                                        if on {
                                            c.push(toggled.clone());
                                        }
                                    });
                                })
                            />
                            <span class="font-mono text-sm">{name}</span>
                        </label>
                    }
                })
                .collect_view()
        })
    };
    let send = move |_| {
        let Some(file) = input
            .get()
            .and_then(|input| input.files())
            .and_then(|files| files.get(0))
        else {
            state.set(Upload::Failed(UPLOAD_NO_FILE.to_string(), None));
            return;
        };
        let models = chosen.get_untracked();
        if models.is_empty() {
            state.set(Upload::Failed(UPLOAD_NO_MODELS.to_string(), None));
            return;
        }
        // Oltre il limite: rifiutato qui, senza inviare nulla.
        let size = file.size().max(0.0) as u64;
        if max_file > 0 && size > max_file {
            state.set(Upload::Failed(upload_error(413).to_string(), None));
            return;
        }
        let version = version.get_untracked().trim().to_string();
        let checks = validate_version(&version)
            .and_then(|()| validate_sha256(&sha256.get_untracked()))
            .and_then(|sha| validate_firmware_note(&note.get_untracked()).map(|()| sha));
        let sha = match checks {
            Ok(sha) => sha,
            Err(message) => {
                state.set(Upload::Failed(message.to_string(), None));
                return;
            }
        };
        let query = upload_query(
            &vendor.get_untracked(),
            &version,
            &models,
            &file.name(),
            sha.as_deref(),
            &note.get_untracked(),
        );
        progress.set(0.0);
        check_then_send(
            format!("{CHECK_URL}?{query}&size={size}"),
            format!("{UPLOAD_URL}?{query}"),
            file,
            progress,
            state,
        );
    };
    view! {
        <SectionCard title=UPLOAD_TITLE class="w-full">
            <div
                class="flex w-full min-w-0 flex-col gap-4"
                data-name="FirmwareUpload"
                data-upload-url=UPLOAD_URL
                data-check-url=CHECK_URL
                data-max-file=max_file.to_string()
            >
                <div class=FORM_GRID>
                    <Field class="gap-2">
                        <FieldLabel html_for="field-firmware-vendor">{VENDOR_LABEL}</FieldLabel>
                        <SelectNative
                            id="field-firmware-vendor"
                            value=vendor.read_only()
                            on_change=Callback::new(move |event: leptos::ev::Event| {
                                vendor.set(event_target_value(&event));
                                chosen.set(Vec::new());
                            })
                        >
                            {vendor_options}
                        </SelectNative>
                        <FieldDescription class="text-xs">{NO_FIRMWARE_VENDOR}</FieldDescription>
                    </Field>
                    <Field class="gap-2">
                        <FieldLabel html_for="field-firmware-version">{VERSION_LABEL}</FieldLabel>
                        <Input id="field-firmware-version" bind_value=version placeholder="96.86.0.70" />
                    </Field>
                    <Field class="gap-2 md:col-span-2">
                        <span class="text-sm font-medium">{MODELS_LABEL}</span>
                        <div class="grid max-h-64 overflow-auto rounded-md border p-1 sm:grid-cols-2 xl:grid-cols-4" data-name="FirmwareModels">
                            {checkboxes}
                        </div>
                    </Field>
                    <Field class="gap-2">
                        <FieldLabel html_for="field-firmware-file">{FILE_LABEL}</FieldLabel>
                        <Input id="field-firmware-file" r#type=InputType::File node_ref=input />
                    </Field>
                    <Field class="gap-2">
                        <FieldLabel html_for="field-firmware-sha">{SHA256_OPTIONAL_LABEL}</FieldLabel>
                        <Input id="field-firmware-sha" bind_value=sha256 class="font-mono" />
                        <FieldDescription class="text-xs">{SHA256_HINT}</FieldDescription>
                    </Field>
                    <Field class="gap-2 md:col-span-2">
                        <FieldLabel html_for="field-firmware-note">{NOTE_LABEL}</FieldLabel>
                        <Input id="field-firmware-note" bind_value=note />
                    </Field>
                </div>
                {move || (state.get() == Upload::Sending).then(|| view! {
                    <div class="flex flex-col gap-1" data-name="FirmwareUploadProgress">
                        <Progress value=Signal::derive(move || progress.get()) />
                        <span class="text-xs text-muted-foreground">{UPLOADING}</span>
                    </div>
                })}
                {move || match state.get() {
                    Upload::Failed(text, detail) => Some(view! {
                        <Alert class="border-destructive/50 text-destructive" attr:role="alert" attr:data-name="FirmwareUploadError">
                            <AlertTitle>{text}</AlertTitle>
                            {detail.map(|detail| view! { <AlertDescription>{detail}</AlertDescription> })}
                        </Alert>
                    }),
                    _ => None,
                }}
                <div>
                    <Button
                        attr:r#type="button"
                        size=ButtonSize::Sm
                        attr:disabled=move || !hydrated.get() || state.get() == Upload::Sending
                        on:click=send
                    >
                        {move || if state.get() == Upload::Sending { UPLOADING } else { UPLOAD_BUTTON }}
                    </Button>
                </div>
            </div>
        </SectionCard>
    }
}

// --------------------------------------------------------- libreria ----

/// Riferimenti di un 409 (versione in uso) in un Alert.
#[component]
fn InUseAlert(by: Vec<String>) -> impl IntoView {
    let items = by
        .into_iter()
        .map(|text| view! { <li class="font-mono text-xs">{text}</li> })
        .collect_view();
    view! {
        <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="alert" attr:data-name="FirmwareInUse">
            <AlertTitle>{FIRMWARE_IN_USE_TITLE}</AlertTitle>
            <AlertDescription>{FIRMWARE_IN_USE}</AlertDescription>
            <ul class="mt-1 list-disc pl-4">{items}</ul>
        </Alert>
    }
}

/// Esito di modifica o cancellazione: errore, oppure i riferimenti del 409.
fn in_use(value: Option<Result<Vec<String>, ManageError>>) -> Option<Vec<String>> {
    value
        .and_then(Result::ok)
        .filter(|by: &Vec<String>| !by.is_empty())
}

/// Data Grid della libreria.
#[component]
fn LibraryCard(entries: Vec<FirmwareEntryView>, models: Vec<ModelView>) -> impl IntoView {
    if entries.is_empty() {
        return view! {
            <SectionCard title=LIBRARY_TITLE class="w-full">
                <div data-name="FirmwareLibrary">
                    <EmptyState
                        title=LIBRARY_TITLE
                        description=LIBRARY_EMPTY
                        icon=view! { <HardDriveDownload /> }.into_any()
                    />
                </div>
            </SectionCard>
        }
        .into_any();
    }
    let update = ServerAction::<PlatformFirmwareUpdate>::new();
    let delete = ServerAction::<PlatformFirmwareDelete>::new();
    let error = Signal::derive(move || {
        delete
            .value()
            .get()
            .and_then(Result::err)
            .or_else(|| update.value().get().and_then(Result::err))
    });
    let columns = vec![
        GridColumn::new("version", VERSION_LABEL, 190)
            .primary()
            .pinned(),
        GridColumn::new("models", MODELS_LABEL, 200).grow(),
        GridColumn::new("size", SIZE_LABEL, 110).class("tabular-nums"),
        GridColumn::new("sha", SHA256_LABEL, 230).hideable(),
        GridColumn::new("uploaded", UPLOADED_LABEL, 220).hideable(),
        GridColumn::new("used", USED_BY_LABEL, 240)
            .grow()
            .hideable(),
    ];
    let cell: CellFn<FirmwareEntryView> = Arc::new(
        |row: &FirmwareEntryView, column: &'static str| match column {
            "version" => {
                let missing = (!row.file_present).then(|| {
                    view! { <Badge variant=BadgeVariant::Destructive>{FILE_MISSING_BADGE}</Badge> }
                });
                view! {
                    <span class="flex flex-col">
                        <span class="flex items-center gap-2">
                            <span>{format!("{} {}", label_of(&VENDORS, &row.vendor), row.version)}</span>
                            {missing}
                        </span>
                        <span class="truncate text-xs text-muted-foreground">{row.file_name.clone()}</span>
                    </span>
                }
                .into_any()
            }
            "models" => {
                let note = (!row.note.is_empty()).then(|| {
                    view! { <span class="truncate text-xs text-muted-foreground">{row.note.clone()}</span> }
                });
                view! {
                    <span class="flex flex-col">
                        <span class="font-mono text-xs">{row.models.join(", ")}</span>
                        {note}
                    </span>
                }
                .into_any()
            }
            "size" => firmware_size_label(row.size).into_any(),
            "sha" => {
                let id = format!("sha-{}", row.short_id);
                view! {
                    <span class="flex items-center gap-1">
                        <span class="font-mono text-xs">{row.short_id.clone()}</span>
                        <span id=id.clone() class="sr-only">{row.sha256.clone()}</span>
                        <CopyButton target=id label=crate::phones::COPY inline=true />
                    </span>
                }
                .into_any()
            }
            "uploaded" => row
                .uploaded_at_unix
                .map_or_else(|| "—".to_string(), format_restart)
                .into_any(),
            _ => {
                if row.used_by.is_empty() {
                    view! { <span class="text-muted-foreground">{NOT_USED}</span> }.into_any()
                } else {
                    view! { <span class="text-xs">{row.used_by.join("; ")}</span> }.into_any()
                }
            }
        },
    );
    let models = StoredValue::new(models);
    let actions: RowFn<FirmwareEntryView, AnyView> = Arc::new(move |row: &FirmwareEntryView| {
        let vendor_models: Vec<String> = models.with_value(|models| {
            models
                .iter()
                .filter(|m| m.vendor == row.vendor)
                .map(|m| m.model.clone())
                .collect()
        });
        view! {
            <div class="flex items-center gap-1">
                <EditDialog row=row.clone() models=vendor_models update=update />
                <DeleteDialog row=row.clone() delete=delete />
            </div>
        }
        .into_any()
    });
    view! {
        <SectionCard title=LIBRARY_TITLE class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="FirmwareLibrary">
                {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
                {move || in_use(delete.value().get()).map(|by| view! { <InUseAlert by=by /> })}
                {move || in_use(update.value().get()).map(|by| view! { <InUseAlert by=by /> })}
                <ListGrid
                    label=LIBRARY_TITLE
                    columns=columns
                    rows=Signal::stored(entries)
                    row_key=Arc::new(|row: &FirmwareEntryView| row.short_id.clone())
                    cell=cell
                    row_href=Arc::new(|_: &FirmwareEntryView| None)
                    actions=actions
                    actions_width=210
                    empty=|| LIBRARY_EMPTY
                    unbounded=true
                />
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Modifica di modelli e nota in un Dialog.
#[component]
fn EditDialog(
    row: FirmwareEntryView,
    models: Vec<String>,
    update: ServerAction<PlatformFirmwareUpdate>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let pending = update.pending();
    let chosen = RwSignal::new(row.models.clone());
    let joined = Signal::derive(move || chosen.get().join(","));
    let checkboxes = models
        .into_iter()
        .map(|name| {
            let id = format!("edit-{}-{name}", row.short_id);
            let label_for = id.clone();
            let checked_name = name.clone();
            let toggled = name.clone();
            view! {
                <label for=label_for class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-accent">
                    <Checkbox
                        attr:id=id
                        aria_label=name.clone()
                        checked=Signal::derive(move || chosen.with(|c| c.contains(&checked_name)))
                        on_checked_change=Callback::new(move |on: bool| {
                            chosen.update(|c| {
                                c.retain(|m| *m != toggled);
                                if on {
                                    c.push(toggled.clone());
                                }
                            });
                        })
                    />
                    <span class="font-mono text-sm">{name}</span>
                </label>
            }
        })
        .collect_view();
    let title = edit_firmware_title(&label_of(&VENDORS, &row.vendor), &row.version);
    let note_id = format!("edit-note-{}", row.short_id);
    view! {
        <Dialog>
            <DialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>{EDIT_FIRMWARE}</DialogTrigger>
            <DialogContent class="max-w-lg">
                <ActionForm action=update>
                    <input type="hidden" name="short_id" value=row.short_id.clone() />
                    <input type="hidden" name="models" prop:value=move || joined.get() value=row.models.join(",") />
                    <div class="flex flex-col gap-4">
                        <h2 class="text-lg font-semibold">{title}</h2>
                        <Field class="gap-2">
                            <span class="text-sm font-medium">{MODELS_LABEL}</span>
                            <div class="grid max-h-64 overflow-auto rounded-md border p-1 sm:grid-cols-2">{checkboxes}</div>
                        </Field>
                        <Field class="gap-2">
                            <FieldLabel html_for=note_id.clone()>{NOTE_LABEL}</FieldLabel>
                            <Input id=note_id name="note" attr:value=row.note.clone() />
                        </Field>
                        <div class="flex justify-end gap-2">
                            <DialogClose>{CANCEL}</DialogClose>
                            <Button
                                attr:r#type="submit"
                                attr:data-dialog-close=use_dialog_trigger_id()
                                attr:disabled=move || !hydrated.get() || pending.get()
                            >
                                {SAVE_FIRMWARE}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </DialogContent>
        </Dialog>
    }
}

/// Cancellazione con conferma.
#[component]
fn DeleteDialog(
    row: FirmwareEntryView,
    delete: ServerAction<PlatformFirmwareDelete>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let question = delete_firmware_question(&label_of(&VENDORS, &row.vendor), &row.version);
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Destructive size=ButtonSize::Sm>
                {DELETE_FIRMWARE}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <ActionForm action=delete>
                        <input type="hidden" name="short_id" value=row.short_id.clone() />
                        <div class="flex flex-col gap-4">
                            <AlertDialogHeader>
                                <AlertDialogTitle>{question}</AlertDialogTitle>
                                <AlertDialogDescription>{FIRMWARE_IN_USE}</AlertDialogDescription>
                            </AlertDialogHeader>
                            <AlertDialogFooter>
                                <AlertDialogClose>{CANCEL}</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                >
                                    {DELETE_FIRMWARE}
                                </Button>
                            </AlertDialogFooter>
                        </div>
                    </ActionForm>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
}

// ------------------------------------------------------- predefiniti ----

/// Data Grid dei predefiniti per modello, con il Select della versione.
#[component]
fn DefaultsCard(rows: Vec<FirmwareDefaultRow>) -> impl IntoView {
    let save = ServerAction::<PlatformFirmwareDefault>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let columns = vec![
        GridColumn::new("model", MODEL_LABEL, 190)
            .primary()
            .pinned(),
        GridColumn::new("version", VERSION_LABEL, 320).grow(),
    ];
    let cell: CellFn<FirmwareDefaultRow> = Arc::new(
        move |row: &FirmwareDefaultRow, column: &'static str| match column {
            "model" => model_label(&row.vendor, &row.model).into_any(),
            _ => {
                let selected = row.version.clone().unwrap_or_default();
                let mut versions = row.available.clone();
                if !selected.is_empty() && !versions.contains(&selected) {
                    versions.push(selected.clone());
                }
                let options = std::iter::once((String::new(), NO_VERSION.to_string()))
                    .chain(versions.into_iter().map(|v| (v.clone(), v)))
                    .map(|(value, text)| {
                        let chosen = value == selected;
                        view! { <option value=value selected=chosen>{text}</option> }
                    })
                    .collect_view();
                let id = format!("default-{}-{}", row.vendor, row.model);
                let label = format!("{VERSION_LABEL} {}", model_label(&row.vendor, &row.model));
                let (vendor, model) = (row.vendor.clone(), row.model.clone());
                view! {
                    <ActionForm action=save attr:class="flex w-full items-center gap-2">
                        <input type="hidden" name="vendor" value=vendor />
                        <input type="hidden" name="model" value=model />
                        <SelectNative id=id name="version" class="h-8 min-w-0 flex-1" value=RwSignal::new(selected).read_only() attr:aria-label=label>
                            {options}
                        </SelectNative>
                        <Button
                            attr:r#type="submit"
                            size=ButtonSize::Sm
                            variant=ButtonVariant::Outline
                            attr:disabled=move || !hydrated.get() || pending.get()
                        >
                            {SAVE_FIRMWARE}
                        </Button>
                    </ActionForm>
                }
                .into_any()
            }
        },
    );
    view! {
        <SectionCard title=DEFAULTS_TITLE description=DEFAULTS_DESCRIPTION class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="FirmwareDefaults">
                {move || general_error(error.get(), &[]).map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
                <ListGrid
                    label=DEFAULTS_TITLE
                    columns=columns
                    rows=Signal::stored(rows)
                    row_key=Arc::new(|row: &FirmwareDefaultRow| format!("{}/{}", row.vendor, row.model))
                    cell=cell
                    row_href=Arc::new(|_: &FirmwareDefaultRow| None)
                    empty=|| LIBRARY_EMPTY
                    unbounded=true
                />
            </div>
        </SectionCard>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_query_encodes_every_value() {
        assert_eq!(
            upload_query(
                "yealink",
                "96.86.0.70",
                &["T54W".to_string(), "T57W".to_string()],
                "T54W 96.rom",
                Some("ab"),
                " nota & prova "
            ),
            "vendor=yealink&version=96.86.0.70&models=T54W%2CT57W&file_name=T54W%2096.rom&sha256=ab&note=nota%20%26%20prova"
        );
        assert_eq!(
            upload_query("snom", "1", &["D785".to_string()], "f.bin", None, ""),
            "vendor=snom&version=1&models=D785&file_name=f.bin"
        );
    }

    #[test]
    fn notices_and_details() {
        assert_eq!(
            firmware_notice(Some("firmware_eliminato".into())),
            Some(crate::phones::FIRMWARE_DELETED)
        );
        assert_eq!(firmware_notice(Some("altro".into())), None);
        assert_eq!(
            response_detail(409, "Un caricamento è già in corso".into()),
            Some("Un caricamento è già in corso".into())
        );
        assert_eq!(response_detail(500, "boh".into()), None);
        assert_eq!(response_detail(422, "<html>".into()), None);
    }
}
