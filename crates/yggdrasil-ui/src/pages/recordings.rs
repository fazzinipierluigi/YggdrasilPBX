//! Registrazioni delle chiamate (`CallRecordings: Lettura`): filtri come
//! parametri GET dell'URL, elenco in Data Grid con ascolto, download e
//! cancellazione (`Scrittura`), spazio usato, conservazione con conferma e
//! audio dell'avviso. L'audio non passa dalle server function: il lettore (lo
//! stesso della libreria di audio) e il download usano le rotte REST, che
//! controllano il permesso e scrivono l'audit.
//!
//! Numeri e nomi esterni arrivano già censurati dal server, come nel
//! registro chiamate.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonClass, ButtonSize, ButtonVariant};
use crate::components::ui::field::{Field, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::pages::destination::{NumberInput, SoundField};
use crate::pages::manage::{
    DateField, DetailItem, EmptyState, ErrorAlert, GridColumn, InfoNotice, ListGrid, Loading,
    PaginationBar, SectionCard, SelectField, SuccessNotice, encode_query, field_error,
    general_error, use_hydrated,
};
use crate::pages::sounds::ListenButton;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::recordings::{
    ANNOUNCE_BEEP_WARNING, ANNOUNCE_HINT, ANNOUNCE_NONE, EMPTY_DESCRIPTION, EMPTY_TITLE,
    FILE_MISSING, ORIGINS, PAGE_DESCRIPTION, RETENTION_HINT, RetentionStep, SIZE_LABEL,
    after_retention_confirm, after_retention_preview, parse_retention_days, retention_confirmation,
    retention_error, size_label,
};
use crate::server::{
    AccessLevel, DestinationChoices, DestinationOption, ManageError, RecordingDelete, RecordingRow,
    RecordingSettingsView, RecordingsQuery, RecordingsView, current_permissions, format_duration,
    recording_retention_preview, recording_settings_get, recording_settings_save, recordings_list,
};
use icons::{Download, Mic, Search, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::rc::Rc;
use std::sync::Arc;
use tw_merge::IntoTailwindClass;

/// Campi dei filtri che il server può segnalare.
const FIELDS: &[&str] = &["number", "from", "to", "extension", "origin"];

/// Filtri dai parametri dell'URL.
fn query_from_url() -> RecordingsQuery {
    let params = use_query_map().read_untracked();
    let get = |name: &str| params.get(name).unwrap_or_default();
    RecordingsQuery {
        number: get("number"),
        from: get("from"),
        to: get("to"),
        extension: get("extension"),
        origin: get("origin"),
        page: get("page").trim().parse().unwrap_or(0),
    }
}

/// Collegamento alla pagina `page` con gli stessi filtri (solo quelli non
/// vuoti).
pub fn page_href(tenant: &str, query: &RecordingsQuery, page: u32) -> String {
    let mut parts = Vec::new();
    for (name, value) in [
        ("number", &query.number),
        ("from", &query.from),
        ("to", &query.to),
        ("extension", &query.extension),
        ("origin", &query.origin),
    ] {
        if !value.is_empty() {
            parts.push(format!("{name}={}", encode_query(value)));
        }
    }
    if page > 0 {
        parts.push(format!("page={page}"));
    }
    if parts.is_empty() {
        format!("/{tenant}/admin/recordings")
    } else {
        format!("/{tenant}/admin/recordings?{}", parts.join("&"))
    }
}

/// Indirizzo REST dell'audio di una registrazione (`audio` o `download`).
pub fn audio_url(tenant: &str, id: &str, kind: &str) -> String {
    format!("/{tenant}/recordings/{id}/{kind}")
}

/// Registrazioni (`CallRecordings: Lettura`).
#[component]
pub fn RecordingsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = query_from_url();
    let deleted = use_query_map().read_untracked().get("eliminata").is_some();
    let data = {
        let (tenant, query) = (tenant.clone(), query.clone());
        Resource::new(
            || (),
            move |_| {
                let query = query.clone();
                recordings_list(
                    tenant.clone(),
                    query.number,
                    query.from,
                    query.to,
                    query.extension,
                    query.origin,
                    query.page,
                )
            },
        )
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="Registrazioni" description=PAGE_DESCRIPTION />
                {deleted.then(|| view! { <SuccessNotice message="Registrazione cancellata." /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let query = query.clone();
                        data.get()
                            .map(|outcome| match outcome {
                                Ok(view) => {
                                    view! { <RecordingsPanel view=view query=query tenant=tenant /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    let general = general_error(Some(error.clone()), FIELDS);
                                    view! {
                                        <RecordingFilters query=query numbers_visible=true error=Some(error) tenant=tenant.clone() />
                                        {general.map(|error| view! { <ErrorAlert error=error tenant=tenant /> })}
                                    }
                                        .into_any()
                                }
                            })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Filtri, spazio usato, elenco, paginazione e impostazioni di una pagina già
/// letta.
#[component]
pub fn RecordingsPanel(
    view: RecordingsView,
    query: RecordingsQuery,
    tenant: String,
) -> impl IntoView {
    let RecordingsView {
        rows,
        page,
        has_more,
        used_bytes,
        numbers_visible,
        settings,
    } = view;
    let can_write = current_permissions().call_recordings >= AccessLevel::Scrittura;
    let href: Rc<dyn Fn(u32) -> String> = {
        let (tenant, query) = (tenant.clone(), query.clone());
        Rc::new(move |index| page_href(&tenant, &query, index))
    };
    let pagination = (page > 0 || has_more).then(|| {
        view! { <PaginationBar page=page has_next=has_more href=href /> }
    });
    let list = if rows.is_empty() {
        view! {
            <EmptyState
                title=EMPTY_TITLE
                description=EMPTY_DESCRIPTION
                icon=view! { <Mic /> }.into_any()
            />
        }
        .into_any()
    } else {
        view! { <RecordingsGrid rows=rows tenant=tenant.clone() can_write=can_write /> }.into_any()
    };
    view! {
        <RecordingFilters query=query numbers_visible=numbers_visible error=None tenant=tenant.clone() />
        <p data-name="RecordingsUsed" class="text-sm text-muted-foreground">
            "Spazio usato dalle registrazioni del tenant: "
            <span class="font-medium text-foreground">{size_label(used_bytes)}</span>
        </p>
        {list}
        {pagination}
        <RecordingSettingsCard tenant=tenant settings=settings can_write=can_write />
    }
    .into_any()
}

/// Modulo dei filtri su una riga (da `xl`): GET verso la stessa pagina,
/// quindi anche senza JavaScript.
#[component]
pub fn RecordingFilters(
    query: RecordingsQuery,
    tenant: String,
    /// Senza `PersonalData: Lettura` si cercano solo gli interni.
    numbers_visible: bool,
    error: Option<ManageError>,
) -> impl IntoView {
    let message = |field: &str| field_error(error.clone(), field);
    let placeholder = if numbers_visible { "Numero" } else { "Interno" };
    let origins = std::iter::once((String::new(), "Tutte".to_string()))
        .chain(
            ORIGINS
                .iter()
                .map(|(value, text)| (value.to_string(), text.to_string())),
        )
        .collect::<Vec<_>>();
    let text_filter = |id: &'static str,
                       name: &'static str,
                       label: &'static str,
                       value: String,
                       hint: &'static str| {
        let error = message(name);
        let invalid = if error.is_some() { "true" } else { "false" };
        view! {
            <Field class="gap-2" attr:data-invalid=invalid>
                <FieldLabel html_for=id>{label}</FieldLabel>
                <Input
                    id=id
                    name=name
                    r#type=InputType::Search
                    autocomplete="off"
                    attr:value=value
                    attr:placeholder=hint
                    attr:aria-invalid=invalid
                />
                {error.map(|error| view! { <FieldError>{error}</FieldError> })}
            </Field>
        }
    };
    view! {
        <form
            method="get"
            data-name="RecordingFilters"
            class="grid grid-cols-2 items-start gap-x-3 gap-y-2 lg:grid-cols-3 xl:grid-cols-[repeat(5,minmax(8.5rem,1fr))_auto]"
        >
            {text_filter("filter-number", "number", "Numero", query.number.clone(), placeholder)}
            {text_filter("filter-extension", "extension", "Interno", query.extension.clone(), "Interno")}
            <DateField name="from" label="Dal" value=query.from.clone() error=message("from") />
            <DateField name="to" label="Al" value=query.to.clone() error=message("to") />
            <SelectField
                name="origin"
                label="Origine"
                options=origins
                selected=query.origin.clone()
                error=message("origin")
            />
            <div class="col-span-2 flex items-center gap-3 lg:col-span-1 lg:pt-7">
                <Button attr:r#type="submit">
                    <Search />
                    "Cerca"
                </Button>
                <a
                    href=format!("/{tenant}/admin/recordings")
                    rel="external"
                    class="text-sm font-medium text-muted-foreground underline-offset-4 hover:text-foreground hover:underline"
                >
                    "Azzera"
                </a>
            </div>
        </form>
    }
    .into_any()
}

/// Numero di una parte della chiamata.
fn party(number: &str) -> AnyView {
    view! { <span class="font-mono">{number.to_string()}</span> }.into_any()
}

/// Elenco in Data Grid.
#[component]
fn RecordingsGrid(rows: Vec<RecordingRow>, tenant: String, can_write: bool) -> impl IntoView {
    let columns = vec![
        GridColumn::new("started", "Inizio", 196).class("font-mono tabular-nums"),
        GridColumn::new("caller", "Da", 148).grow().hideable(),
        GridColumn::new("called", "A", 148).grow().hideable(),
        GridColumn::new("origin", "Origine", 190).grow(),
        GridColumn::new("duration", "Durata", 100)
            .hideable()
            .class("font-mono tabular-nums"),
        GridColumn::new("size", SIZE_LABEL, 90)
            .hideable()
            .class("tabular-nums"),
        GridColumn::new("commands", "Azioni", if can_write { 234 } else { 190 }),
    ];
    let rows = Signal::stored(rows);
    let cell = {
        let tenant = tenant.clone();
        Arc::new(move |row: &RecordingRow, column: &'static str| {
            match column {
            "started" => row.started.clone().into_any(),
            "caller" => party(&row.caller),
            "called" => party(&row.called),
            "origin" => {
                    // Fino a due righe: il nome dell'origine non si taglia.
                    view! { <span class="line-clamp-2 whitespace-normal break-words leading-tight">{row.origin.clone()}</span> }.into_any()
                }
            "duration" => format_duration(i64::from(row.duration_s) * 1000).into_any(),
            "size" => size_label(row.size_bytes).into_any(),
            _ => view! { <RecordingActions row=row.clone() tenant=tenant.clone() can_write=can_write /> }
                .into_any(),
        }
        })
    };
    view! {
        <div data-name="RecordingsList">
            <ListGrid
                label="Registrazioni"
                columns=columns
                rows=rows
                row_key=Arc::new(|row: &RecordingRow| row.id.clone())
                cell=cell
                row_href=Arc::new(|_: &RecordingRow| None)
                unbounded=true
                empty=|| view! { <span>"Nessuna registrazione."</span> }
            />
        </div>
    }
    .into_any()
}

/// Ascolta, scarica e cancella (con conferma) una registrazione. Un file
/// mancante si segna e non si può ascoltare né scaricare.
#[component]
fn RecordingActions(row: RecordingRow, tenant: String, can_write: bool) -> impl IntoView {
    let delete = ServerAction::<RecordingDelete>::new();
    let hydrated = use_hydrated();
    let confirming = RwSignal::new(false);
    let error: Signal<Option<ManageError>> =
        Signal::derive(move || delete.value().get().and_then(Result::err));
    let listen = if row.missing {
        view! { <Badge variant=BadgeVariant::Secondary>{FILE_MISSING}</Badge> }.into_any()
    } else {
        let listen_url = audio_url(&tenant, &row.id, "audio");
        let download_url = audio_url(&tenant, &row.id, "download");
        view! {
            <span data-name="RecordingPlayer" class="contents">
                <ListenButton url=listen_url />
                <a
                    class=ButtonClass { variant: ButtonVariant::Outline, size: ButtonSize::IconSm }.to_class()
                    href=download_url
                    rel="external"
                    download=""
                    title="Scarica"
                >
                    <Download />
                    <span class="sr-only">"Scarica"</span>
                </a>
            </span>
        }
        .into_any()
    };
    let write = can_write.then(|| {
        let fields = StoredValue::new((tenant.clone(), row.id.clone()));
        view! {
            <Show
                when=move || confirming.get()
                fallback=move || view! {
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::IconSm attr:r#type="button" attr:title="Cancella"
                        attr:disabled=move || !hydrated.get() on:click=move |_| confirming.set(true)>
                        <Trash2 />
                        <span class="sr-only">"Cancella"</span>
                    </Button>
                }
            >
                <ActionForm action=delete>
                    {fields
                        .with_value(|(tenant, id)| {
                            view! {
                                <input type="hidden" name="tenant" value=tenant.clone() />
                                <input type="hidden" name="id" value=id.clone() />
                            }
                        })}
                    <Button variant=ButtonVariant::Destructive size=ButtonSize::Sm attr:r#type="submit"
                        attr:disabled=move || delete.pending().get()>
                        "Conferma"
                    </Button>
                </ActionForm>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=move |_| confirming.set(false)>
                    "Annulla"
                </Button>
            </Show>
        }
    });
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-wrap items-center gap-1.5">
            <div class:contents=move || !confirming.get() class:hidden=move || confirming.get()>{listen}</div>
            {write}
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
        </div>
    }
}

/// Le scelte dell'audio dell'avviso: l'elenco della libreria, se l'utente lo
/// vede.
fn sound_choices(sounds: Option<Vec<String>>) -> DestinationChoices {
    DestinationChoices {
        sounds: sounds.map(|names| {
            names
                .into_iter()
                .map(|name| DestinationOption {
                    number: name,
                    display_name: String::new(),
                })
                .collect()
        }),
        ..DestinationChoices::default()
    }
}

/// Conservazione e audio dell'avviso nella loro pagina (`/admin/settings`
/// e Registrazioni).
#[component]
pub fn RecordingSettingsSection(tenant: String) -> impl IntoView {
    let can_write = current_permissions().call_recordings >= AccessLevel::Scrittura;
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| recording_settings_get(tenant.clone()))
    };
    view! {
        <Transition fallback=Loading>
            {move || {
                let tenant = tenant.clone();
                data.get()
                    .map(|outcome| match outcome {
                        Ok(settings) => {
                            view! { <RecordingSettingsCard tenant=tenant settings=settings can_write=can_write /> }
                                .into_any()
                        }
                        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                    })
            }}
        </Transition>
    }
}

/// Domanda di conferma quando la nuova conservazione cancella delle
/// registrazioni: quante sono, con «Conferma e salva» e «Annulla».
#[component]
pub fn RetentionConfirm(
    count: u64,
    on_confirm: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    retention_confirmation(count).map(|text| {
        view! {
            <div data-name="RetentionConfirm">
                <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="alert">
                    <AlertDescription>
                        <div class="flex flex-col gap-3">
                            <p>{text}</p>
                            <div class="flex flex-wrap gap-2">
                                <Button
                                    variant=ButtonVariant::Destructive
                                    size=ButtonSize::Sm
                                    attr:r#type="button"
                                    on:click=move |_| on_confirm.run(())
                                >
                                    "Conferma e salva"
                                </Button>
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Sm
                                    attr:r#type="button"
                                    on:click=move |_| on_cancel.run(())
                                >
                                    "Annulla"
                                </Button>
                            </div>
                        </div>
                    </AlertDescription>
                </Alert>
            </div>
        }
    })
}

/// Avviso del bip: l'audio dell'avviso non è stato scelto.
#[component]
pub fn AnnounceWarning(#[prop(into)] missing: Signal<bool>) -> impl IntoView {
    view! {
        <div data-name="AnnounceWarning">
            {move || missing.get().then(|| view! { <InfoNotice message=ANNOUNCE_BEEP_WARNING /> })}
        </div>
    }
}

/// Scheda della conservazione e dell'audio dell'avviso: modulo con
/// `can_write`, altrimenti i valori. Una conservazione che cancella delle
/// registrazioni chiede conferma, con il numero.
#[component]
pub fn RecordingSettingsCard(
    tenant: String,
    settings: RecordingSettingsView,
    can_write: bool,
) -> impl IntoView {
    if !can_write {
        let sound = if settings.announce_sound.is_empty() {
            "Un bip".to_string()
        } else {
            settings.announce_sound.clone()
        };
        let missing = settings.announce_sound.is_empty();
        return view! {
            <div data-name="RecordingSettings">
                <SectionCard title="Conservazione e avviso" description=ANNOUNCE_HINT>
                    <div class="flex flex-col gap-3">
                        <dl class="grid gap-3 sm:grid-cols-2">
                            <DetailItem label="Conservazione">
                                {format!("{} giorni", settings.retention_days)}
                            </DetailItem>
                            <DetailItem label="Audio dell'avviso">{sound}</DetailItem>
                        </dl>
                        <AnnounceWarning missing=missing />
                    </div>
                </SectionCard>
            </div>
        }
        .into_any();
    }
    let days = RwSignal::new(settings.retention_days.to_string());
    let sound = RwSignal::new(settings.announce_sound.clone());
    let choices = StoredValue::new(sound_choices(settings.sounds.clone()));
    let hydrated = use_hydrated();
    let days_error = RwSignal::new(None::<&'static str>);
    // Giorni dell'anteprima e registrazioni che cancellerebbero.
    let confirm = RwSignal::new(None::<(u32, u64)>);
    let preview = {
        let tenant = tenant.clone();
        Action::new(move |days: &u32| {
            let (tenant, days) = (tenant.clone(), *days);
            async move {
                recording_retention_preview(tenant, days)
                    .await
                    .map(|count| (days, count))
            }
        })
    };
    let save = {
        let tenant = tenant.clone();
        Action::new(move |input: &(u32, String)| {
            let (tenant, (days, sound)) = (tenant.clone(), input.clone());
            async move { recording_settings_save(tenant, days, sound).await }
        })
    };
    // L'anteprima dice quante registrazioni cancellerebbe: nessuna, si salva;
    // altrimenti si chiede conferma. Sempre per i giorni dell'anteprima: se
    // il campo è cambiato nel frattempo, si rifà l'anteprima.
    Effect::new(move |_| {
        let Some(Ok((previewed, count))) = preview.value().get() else {
            return;
        };
        match after_retention_preview(previewed, count, &days.get_untracked()) {
            RetentionStep::Save(value) => {
                save.dispatch((value, sound.get_untracked()));
            }
            RetentionStep::Confirm(value, count) => confirm.set(Some((value, count))),
            RetentionStep::Preview(value) => {
                preview.dispatch(value);
            }
            RetentionStep::Nothing => {}
        }
    });
    // Un cambio del campo chiude l'avviso: confermava un altro valore.
    Effect::new(move |_| {
        let current = parse_retention_days(&days.get());
        if confirm
            .get_untracked()
            .is_some_and(|(confirmed, _)| current != Some(confirmed))
        {
            confirm.set(None);
        }
    });
    let submit = move |_| {
        confirm.set(None);
        if let Some(text) = retention_error(&days.get_untracked()) {
            days_error.set(Some(text));
            return;
        }
        days_error.set(None);
        if let Some(value) = parse_retention_days(&days.get_untracked()) {
            preview.dispatch(value);
        }
    };
    // Si salvano esattamente i giorni mostrati nell'avviso.
    let confirmed = Callback::new(move |()| {
        let Some((value, _)) = confirm.get_untracked() else {
            return;
        };
        confirm.set(None);
        match after_retention_confirm(value, &days.get_untracked()) {
            RetentionStep::Save(value) => {
                save.dispatch((value, sound.get_untracked()));
            }
            RetentionStep::Preview(value) => {
                preview.dispatch(value);
            }
            RetentionStep::Confirm(..) | RetentionStep::Nothing => {}
        }
    });
    let cancelled = Callback::new(move |()| confirm.set(None));
    let error = move || {
        preview
            .value()
            .get()
            .and_then(Result::err)
            .or_else(|| save.value().get().and_then(Result::err))
    };
    let saved = move || !save.pending().get() && matches!(save.value().get(), Some(Ok(())));
    let missing = Signal::derive(move || sound.with(String::is_empty));
    let alert_tenant = tenant.clone();
    let pending = move || preview.pending().get() || save.pending().get();
    view! {
        <div data-name="RecordingSettings">
            <SectionCard title="Conservazione e avviso" description=ANNOUNCE_HINT>
                <div class="flex flex-col gap-3">
                    {move || saved().then(|| view! { <SuccessNotice message="Impostazioni delle registrazioni salvate." /> })}
                    {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                    <div class="grid gap-4 md:grid-cols-2">
                        <NumberInput
                            id="field-retention-days"
                            label="Conservazione (giorni)"
                            value=days
                            hint=RETENTION_HINT
                            min="1"
                            max="3650"
                        />
                        <SoundField
                            id="field-announce-sound"
                            label="Audio dell'avviso"
                            value=sound
                            choices=choices
                            none=ANNOUNCE_NONE
                        />
                    </div>
                    {move || days_error.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                    <AnnounceWarning missing=missing />
                    {move || {
                        confirm
                            .get()
                            .map(|(_, count)| {
                                view! { <RetentionConfirm count=count on_confirm=confirmed on_cancel=cancelled /> }
                            })
                    }}
                    <div>
                        <Button
                            variant=ButtonVariant::Outline
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending()
                            on:click=submit
                        >
                            "Salva conservazione e avviso"
                        </Button>
                    </div>
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}
