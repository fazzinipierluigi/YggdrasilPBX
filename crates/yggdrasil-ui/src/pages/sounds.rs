//! Libreria di audio del tenant: elenco, voce nuova, modifica, caricamento
//! con avanzamento, ascolto senza controlli nativi, codice telefono.

use crate::call_apps::{
    SOUND_CODE_HINT as CODE_HINT, SOUND_DELETE_DESCRIPTION, SOUND_NAME_HINT as NAME_HINT,
    SOUND_NO_CODE, duration_label, phone_record_instructions, sound_file_error,
};
use crate::components::ui::attachment::{
    Attachment, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::progress::Progress;
use crate::pages::destination::UsedByList;
use crate::pages::manage::{
    DeleteCard, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn, ListGrid, Loading,
    NewButton, NoScriptNotice, RowEditButton, SearchBox, SectionCard, Sort, SortColumn,
    SuccessNotice, TextField, general_error, grid_sort, link_button_class, matches_search,
    notice_identifier, shown_label, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ManageError, SoundCreate, SoundDelete, SoundRow, SoundState, SoundUpdate,
    current_permissions, sound_get, sounds_list,
};
use icons::{AudioLines, Download, Pause, Play};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

const FORM: &str = "sound-form";
const FIELDS: &[&str] = &["name", "description", "phone_code"];

/// Righe che corrispondono alla ricerca, in ordine di nome.
pub fn visible_sounds(rows: &[SoundRow], query: &str, sort: Sort) -> Vec<SoundRow> {
    let mut visible: Vec<SoundRow> = rows
        .iter()
        .filter(|row| matches_search(query, &[&row.name, &row.description, row.state.label()]))
        .cloned()
        .collect();
    visible.sort_by(|a, b| sort.compare((&a.name, &a.description), (&b.name, &b.description)));
    visible
}

/// Elenco (`Sounds: Elenco`).
#[component]
pub fn SoundsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().sounds >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| sounds_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/sounds/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo audio" /> }.into_any());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Audio"
                    description="I messaggi usati da IVR, code e destinazioni: caricati come WAV o MP3 o registrati dal telefono."
                    actions=actions
                />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Audio {name} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! { <SoundGrid rows=rows search=search sort=sort tenant=tenant /> }.into_any(),
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

#[component]
fn SoundGrid(
    rows: Vec<SoundRow>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
) -> impl IntoView {
    let total = rows.len();
    if total == 0 {
        return view! {
            <EmptyState
                title="Nessun audio"
                description="Crea il primo audio: potrai caricare un file o registrarlo dal telefono."
                icon=view! { <AudioLines /> }.into_any()
            />
        }
        .into_any();
    }
    let all = StoredValue::new(rows);
    let rows = Signal::derive(move || {
        all.with_value(|rows| visible_sounds(rows, &search.get(), sort.get()))
    });
    let shown = move || shown_label(rows.with(Vec::len), total, "audio", "audio");
    let columns = vec![
        GridColumn::new("name", "Nome", 200)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("description", "Descrizione", 220)
            .grow()
            .hideable(),
        GridColumn::new("duration", "Durata", 120).hideable(),
        GridColumn::new("state", "Stato", 180).hideable(),
        GridColumn::new("used", "Usato da", 200)
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(|row: &SoundRow, column: &'static str| match column {
        "name" => row.name.clone().into_any(),
        "description" => row.description.clone().into_any(),
        "duration" => match row.state {
            SoundState::Pending => "—".to_string().into_any(),
            _ => duration_label(row.duration_ms).into_any(),
        },
        "state" => row.state.label().into_any(),
        _ => row.used_by.join(", ").into_any(),
    });
    let detail = move |row: &SoundRow| format!("/{tenant}/admin/sounds/{}", row.name);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &SoundRow| Some(detail(row)))
    };
    let actions =
        Arc::new(move |row: &SoundRow| view! { <RowEditButton href=detail(row) /> }.into_any());
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per nome, descrizione o stato" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty = move || view! { <span>{format!("Nessun audio corrisponde a «{}».", search.get().trim())}</span> };
    let row_key = Arc::new(|row: &SoundRow| row.name.clone());
    view! {
        <ListGrid
            label="Audio"
            columns=columns
            rows=rows
            row_key=row_key
            cell=cell
            row_href=row_href
            actions=actions
            toolbar=toolbar
            empty=empty
        />
    }
    .into_any()
}

/// Voce nuova (`Sounds: Scrittura`): il file si carica dalla sua pagina.
#[component]
pub fn SoundNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let create = ServerAction::<SoundCreate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <EditPageHeader
                    title="Nuovo audio"
                    form=FORM
                    cancel_href=format!("/{tenant}/admin/sounds")
                    pending=create.pending()
                    disabled=Signal::derive(move || !hydrated.get())
                />
                <NoScriptNotice />
                <ActionForm action=create attr:id=FORM>
                    <SectionCard title="Dati dell'audio" description="Dopo il salvataggio potrai caricare il file o registrarlo dal telefono.">
                        <div class=FORM_GRID>
                            <input type="hidden" name="tenant" value=tenant.clone() />
                            {move || general_error(error.get(), FIELDS).map(|error| view! {
                                <div class="md:col-span-2"><ErrorAlert error=error tenant=alert_tenant.clone() /></div>
                            })}
                            <TextField name="name" label="Nome" required=true autofocus=true pattern="[A-Za-z0-9_]{1,64}" maxlength=64 placeholder="benvenuto" hint=NAME_HINT error=error />
                            <TextField name="description" label="Descrizione" maxlength=200 placeholder="Messaggio di benvenuto" error=error />
                            <TextField name="phone_code" label="Codice telefono" pattern="[0-9]{1,4}" maxlength=4 placeholder="12" hint=CODE_HINT error=error />
                        </div>
                    </SectionCard>
                </ActionForm>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio (`Sounds: Elenco`; modifica con `Scrittura`).
#[component]
pub fn SoundDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let query = use_query_map().read_untracked();
    let notice = if query.get("creato").is_some() {
        Some("Audio creato.")
    } else if query.get("caricato").is_some() {
        Some("File caricato e convertito.")
    } else {
        None
    };
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| sound_get(tenant.clone(), name.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, name) = (tenant.clone(), name.clone());
                        Suspend::new(async move {
                            match detail.await {
                                Ok(Some(row)) => view! { <SoundEditor row=row tenant=tenant notice=notice /> }.into_any(),
                                Ok(None) => view! {
                                    <PageHeader title=format!("Audio {name}") />
                                    <EmptyState title="Audio inesistente" description="Potrebbe essere stato eliminato." />
                                }.into_any(),
                                Err(error) => view! {
                                    <PageHeader title=format!("Audio {name}") />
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
fn SoundEditor(row: SoundRow, tenant: String, notice: Option<&'static str>) -> impl IntoView {
    let can_write = current_permissions().sounds >= AccessLevel::Scrittura;
    let update = ServerAction::<SoundUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let name = row.name.clone();
    let alert_tenant = tenant.clone();
    let code = RwSignal::new(row.phone_code.clone());
    let instructions = move || {
        let code = code.get();
        if code.trim().is_empty() {
            SOUND_NO_CODE.to_string()
        } else {
            phone_record_instructions(code.trim())
        }
    };
    let header = if can_write {
        view! {
            <EditPageHeader
                title=format!("Modifica audio {name}")
                subtitle=Signal::stored(row.description.clone())
                form=FORM
                cancel_href=format!("/{tenant}/admin/sounds")
                pending=pending
                disabled=Signal::derive(move || !hydrated.get())
            />
        }
        .into_any()
    } else {
        view! { <PageHeader title=format!("Audio {name}") description=row.description.clone() /> }
            .into_any()
    };
    let (form_tenant, form_name) = (tenant.clone(), name.clone());
    let (form_description, form_code) = (row.description.clone(), row.phone_code.clone());
    let form = can_write.then(move || {
        view! {
            <ActionForm action=update attr:id=FORM>
                <SectionCard title="Dati dell'audio">
                    <div class=FORM_GRID>
                        <input type="hidden" name="tenant" value=form_tenant />
                        <input type="hidden" name="name" value=form_name />
                        {move || saved().then(|| view! { <div class="md:col-span-2"><SuccessNotice message="Modifiche salvate." /></div> })}
                        {move || general_error(error.get(), FIELDS).map(|error| view! {
                            <div class="md:col-span-2"><ErrorAlert error=error tenant=alert_tenant.clone() /></div>
                        })}
                        <TextField name="description" label="Descrizione" value=form_description maxlength=200 error=error />
                        <TextField name="phone_code" label="Codice telefono" value=form_code pattern="[0-9]{1,4}" maxlength=4 hint=CODE_HINT bind=code error=error />
                    </div>
                </SectionCard>
            </ActionForm>
        }
    });
    let (delete_name, delete_tenant, delete_used) =
        (name.clone(), tenant.clone(), row.used_by.clone());
    let delete = can_write.then(move || {
        view! { <SoundDeleteCard name=delete_name tenant=delete_tenant used_by=delete_used /> }
    });
    view! {
        {header}
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        {form}
        <SoundFileCard row=row.clone() tenant=tenant.clone() can_write=can_write />
        <SectionCard title="Registra dal telefono">
            <p class="text-sm text-muted-foreground" data-name="PhoneInstructions">{instructions}</p>
        </SectionCard>
        <UsedByList names=row.used_by.clone() />
        {delete}
    }
    .into_any()
}

/// Stato del caricamento.
#[derive(Debug, Clone, PartialEq)]
enum Upload {
    Idle,
    Sending,
    Failed(String),
}

/// Messaggio per l'esito HTTP del caricamento.
fn upload_failure(status: u16) -> String {
    match status {
        413 => crate::call_apps::SOUND_TOO_LARGE.to_string(),
        400 | 422 => crate::call_apps::SOUND_INVALID.to_string(),
        401 | 403 => "Sessione scaduta o permesso mancante.".to_string(),
        _ => "Caricamento non riuscito, riprova.".to_string(),
    }
}

/// Invia il file con l'avanzamento; finito, ricarica la pagina con l'avviso.
fn send_file(url: String, file: web_sys::File, progress: RwSignal<f64>, state: RwSignal<Upload>) {
    let fail = move |text: String| state.set(Upload::Failed(text));
    let (Ok(request), Ok(form)) = (web_sys::XmlHttpRequest::new(), web_sys::FormData::new()) else {
        fail(upload_failure(0));
        return;
    };
    if form.append_with_blob("file", &file).is_err() || request.open("PUT", &url).is_err() {
        fail(upload_failure(0));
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
                let location = window.location();
                let path = location.pathname().unwrap_or_default();
                let _ = location.set_href(&format!("{path}?caricato=1"));
            }
        } else {
            state.set(Upload::Failed(upload_failure(status)));
        }
    });
    request.set_onloadend(Some(on_done.as_ref().unchecked_ref()));
    on_done.forget();
    state.set(Upload::Sending);
    if request.send_with_opt_form_data(Some(&form)).is_err() {
        fail(upload_failure(0));
    }
}

/// File dell'audio: stato, ascolto, scaricamento e caricamento.
#[component]
fn SoundFileCard(row: SoundRow, tenant: String, can_write: bool) -> impl IntoView {
    let file_url = format!("/{tenant}/sounds/{}/file", row.name);
    let has_file = row.state != SoundState::Pending;
    let progress = RwSignal::new(0.0);
    let state = RwSignal::new(Upload::Idle);
    let input = NodeRef::<leptos::html::Input>::new();
    let upload_url = file_url.clone();
    let choose = move |_| {
        let Some(file) = input
            .get()
            .and_then(|input| input.files())
            .and_then(|files| files.get(0))
        else {
            return;
        };
        if let Some(problem) = sound_file_error(&file.name(), file.size() as u64) {
            state.set(Upload::Failed(problem.to_string()));
            return;
        }
        progress.set(0.0);
        send_file(upload_url.clone(), file, progress, state);
    };
    let description = if has_file {
        format!(
            "{} · {}",
            row.state.label(),
            duration_label(row.duration_ms)
        )
    } else {
        "Nessun file: caricalo o registralo dal telefono.".to_string()
    };
    let listen = has_file.then(|| view! { <ListenButton url=file_url.clone() /> });
    let download = has_file.then(|| {
        view! {
            <a class=link_button_class(ButtonVariant::Outline) href=file_url.clone() download=format!("{}.wav", row.name) rel="external">
                <Download />
                "Scarica"
            </a>
        }
    });
    let upload = can_write.then(|| {
        view! {
            <Field class="gap-2" attr:data-name="SoundUpload">
                <FieldLabel html_for="field-sound-file">
                    {if has_file { "Sostituisci il file" } else { "Carica il file" }}
                </FieldLabel>
                <Input
                    id="field-sound-file"
                    r#type=InputType::File
                    node_ref=input
                    attr:accept=".wav,.mp3,audio/wav,audio/mpeg"
                    on:change=choose
                />
                <FieldDescription class="text-xs">
                    "WAV o MP3, al massimo 20 MB e 10 minuti. Chi usa l'audio non va toccato."
                </FieldDescription>
                {move || (state.get() == Upload::Sending).then(|| view! { <Progress value=Signal::derive(move || progress.get()) /> })}
                {move || match state.get() {
                    Upload::Failed(text) => Some(view! { <FieldError>{text}</FieldError> }),
                    _ => None,
                }}
            </Field>
        }
    });
    view! {
        <SectionCard title="File audio">
            <div class="flex flex-col gap-4">
                <Attachment>
                    <AttachmentMedia><AudioLines /></AttachmentMedia>
                    <AttachmentContent>
                        <AttachmentTitle>{format!("{}.wav", row.name)}</AttachmentTitle>
                        <AttachmentDescription>{description}</AttachmentDescription>
                    </AttachmentContent>
                </Attachment>
                <div class="flex flex-wrap gap-2">{listen}{download}</div>
                {upload}
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Il lettore della pagina: l'indirizzo che suona, l'elemento audio e lo
/// stato del pulsante che l'ha avviato.
type Player = (String, web_sys::HtmlAudioElement, RwSignal<bool>);

thread_local! {
    /// Il lettore della pagina: creato al primo clic, solo nel browser (un
    /// elemento del DOM non può stare in un valore che il server condivide
    /// fra i thread). Uno per pagina: un altro «Ascolta» ferma quello che
    /// suonava (i messaggi della casella hanno un pulsante per riga).
    static PLAYER: std::cell::RefCell<Option<Player>> = const { std::cell::RefCell::new(None) };
}

/// «Ascolta»: riproduce l'audio di `url` senza controlli nativi a vista. Lo
/// usano la libreria di audio, i messaggi delle caselle vocali e la
/// segreteria della Web CTI. `on_start`, se c'è, si chiama a ogni avvio
/// riuscito della riproduzione (la Web CTI segna il messaggio come
/// ascoltato).
#[component]
pub fn ListenButton(
    #[prop(into)] url: String,
    #[prop(optional)] on_start: Option<Callback<()>>,
) -> impl IntoView {
    let playing = RwSignal::new(false);
    let toggle = move |_| {
        // Fuori dal prestito del lettore: la richiamata può cambiare la pagina.
        let started = PLAYER.with(|player| {
            let mut player = player.borrow_mut();
            if player
                .as_ref()
                .is_some_and(|(current, _, _)| *current != url)
                && let Some((_, audio, other)) = player.take()
            {
                let _ = audio.pause();
                other.set(false);
            }
            if player.is_none() {
                let Ok(audio) = web_sys::HtmlAudioElement::new_with_src(&url) else {
                    return false;
                };
                let ended = Closure::<dyn FnMut()>::new(move || playing.set(false));
                audio.set_onended(Some(ended.as_ref().unchecked_ref()));
                ended.forget();
                *player = Some((url.clone(), audio, playing));
            }
            let Some((_, audio, _)) = player.as_ref() else {
                return false;
            };
            if playing.get_untracked() {
                let _ = audio.pause();
                playing.set(false);
                false
            } else if audio.play().is_ok() {
                playing.set(true);
                true
            } else {
                false
            }
        });
        if started && let Some(on_start) = on_start {
            on_start.run(());
        }
    };
    view! {
        <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=toggle>
            {move || if playing.get() {
                view! { <Pause /> "Ferma" }.into_any()
            } else {
                view! { <Play /> "Ascolta" }.into_any()
            }}
        </Button>
    }
}

#[component]
fn SoundDeleteCard(name: String, tenant: String, used_by: Vec<String>) -> impl IntoView {
    let delete = ServerAction::<SoundDelete>::new();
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
                        "Elimina audio"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina audio"
            description=SOUND_DELETE_DESCRIPTION
            question=format!("Eliminare l'audio {name}?")
            blockers=Vec::new()
            other_blockers=used_by
            link_routes=false
            tenant=tenant
            subject="l'audio"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
