//! Caselle vocali del tenant (`Voicemail: Elenco`): elenco delle caselle con
//! i contatori e, per casella, i messaggi con data, chiamante, durata e
//! cartella. Ascolto e download (lettore della libreria di audio) solo con
//! `PersonalData: Lettura`; «Segna letto» e «Cancella» con `Voicemail:
//! Scrittura`. La configurazione della casella sta nella pagina
//! dell'interno.

use crate::call_apps::{
    VOICEMAIL_DESCRIPTION, VOICEMAIL_LISTEN_HIDDEN, folder_label, message_counts_label,
    seconds_label,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::pages::manage::{
    EmptyState, ErrorAlert, GridColumn, InfoNotice, ListGrid, Loading, SectionCard, SuccessNotice,
    link_button_class, use_hydrated,
};
use crate::pages::sounds::ListenButton;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ManageError, VoicemailBoxRow, VoicemailMessageDelete, VoicemailMessageMove,
    VoicemailMessageRow, VoicemailMessagesView, current_permissions, voicemail_boxes_list,
    voicemail_messages,
};
use icons::{Download, Voicemail};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Elenco delle caselle (`Voicemail: Elenco`).
#[component]
pub fn VoicemailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| voicemail_boxes_list(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="Caselle vocali" description=VOICEMAIL_DESCRIPTION />
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! { <BoxesGrid rows=rows tenant=tenant /> }.into_any(),
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

fn state_badge(enabled: bool) -> AnyView {
    let (variant, text) = if enabled {
        (BadgeVariant::Default, "Attiva")
    } else {
        (BadgeVariant::Secondary, "Spenta")
    };
    view! { <Badge variant=variant>{text}</Badge> }.into_any()
}

#[component]
fn BoxesGrid(rows: Vec<VoicemailBoxRow>, tenant: String) -> impl IntoView {
    if rows.is_empty() {
        return view! {
            <EmptyState
                title="Nessuna casella vocale"
                description="Una casella si attiva dalla pagina dell'interno, nella sezione «Casella vocale»."
                icon=view! { <Voicemail /> }.into_any()
            />
        }
        .into_any();
    }
    let total = rows.len();
    let rows = Signal::stored(rows);
    let columns = vec![
        GridColumn::new("extension", "Interno", 140)
            .primary()
            .pinned()
            .class("font-mono"),
        GridColumn::new("state", "Stato", 120),
        GridColumn::new("messages", "Messaggi", 220)
            .grow()
            .class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &VoicemailBoxRow, column: &'static str| match column {
        "extension" => row.extension.clone().into_any(),
        "state" => state_badge(row.enabled),
        _ => message_counts_label(row.new, row.old).into_any(),
    });
    let href = move |row: &VoicemailBoxRow| format!("/{tenant}/admin/voicemail/{}", row.extension);
    let row_href = Arc::new(move |row: &VoicemailBoxRow| Some(href(row)));
    let toolbar = move || {
        let text = crate::call_apps::count_label(total, "casella", "caselle");
        view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{text}</span> }
    };
    view! {
        <ListGrid
            label="Caselle vocali"
            columns=columns
            rows=rows
            row_key=Arc::new(|row: &VoicemailBoxRow| row.extension.clone())
            cell=cell
            row_href=row_href
            toolbar=toolbar
            empty=|| view! { <span>"Nessuna casella."</span> }
        />
    }
    .into_any()
}

/// Messaggi di una casella (`Voicemail: Elenco`).
#[component]
pub fn VoicemailBoxPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let number = path_param("number");
    let can_write = current_permissions().voicemail >= AccessLevel::Scrittura;
    let notice = match use_query_map().read_untracked().get("messaggio").as_deref() {
        Some("letto") => Some("Messaggio segnato come letto."),
        Some("cancellato") => Some("Messaggio cancellato."),
        _ => None,
    };
    let data = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| voicemail_messages(tenant.clone(), number.clone()),
        )
    };
    let title = format!("Casella {number}");
    let description = format!("I messaggi lasciati all'interno {number}, prima i nuovi.");
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title=title description=description />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <Transition fallback=Loading>
                    {move || {
                        let (tenant, number) = (tenant.clone(), number.clone());
                        data.get().map(|outcome| match outcome {
                            Ok(view) => view! { <MessagesCard view=view tenant=tenant number=number can_write=can_write /> }.into_any(),
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Indirizzo REST dell'audio di una riga (`audio` o `download`).
fn audio_url(tenant: &str, number: &str, row: &VoicemailMessageRow, kind: &str) -> String {
    format!(
        "/{tenant}/voicemail-boxes/{number}/messages/{}/{}/{}/{kind}",
        row.folder, row.index, row.id
    )
}

fn caller_text(row: &VoicemailMessageRow) -> String {
    match (&row.caller, &row.caller_name) {
        (Some(number), Some(name)) => format!("{name} · {number}"),
        (Some(number), None) => number.clone(),
        (None, Some(name)) => name.clone(),
        (None, None) => "Sconosciuto".to_string(),
    }
}

#[component]
fn MessagesCard(
    view: VoicemailMessagesView,
    tenant: String,
    number: String,
    can_write: bool,
) -> impl IntoView {
    let can_listen = view.can_listen;
    let disabled = (!view.enabled).then(|| {
        view! { <InfoNotice message="La casella è spenta: non riceve messaggi nuovi. I messaggi già lasciati restano qui." /> }
    });
    let hidden = (!can_listen).then(|| view! { <InfoNotice message=VOICEMAIL_LISTEN_HIDDEN /> });
    if view.messages.is_empty() {
        return view! {
            {disabled}
            <div data-name="VoicemailMessages">
                <EmptyState
                    title="Nessun messaggio"
                    description="Quando qualcuno lascia un messaggio, compare qui."
                    icon=view! { <Voicemail /> }.into_any()
                />
            </div>
        }
        .into_any();
    }
    let total = view.messages.len();
    let rows = Signal::stored(view.messages);
    // Le azioni stanno in una colonna normale, non in quella fissa a
    // destra: su un telefono scorrono con il resto della riga e non coprono
    // data e chiamante.
    let width = match (can_listen, can_write) {
        (true, true) => 400,
        (true, false) => 210,
        (false, true) => 230,
        (false, false) => 0,
    };
    let mut columns = vec![
        GridColumn::new("received", "Ricevuto", 180).class("font-mono tabular-nums"),
        GridColumn::new("folder", "Cartella", 100),
        GridColumn::new("caller", "Chiamante", 200)
            .grow()
            .hideable(),
        GridColumn::new("duration", "Durata", 90)
            .hideable()
            .class("font-mono tabular-nums"),
    ];
    if width > 0 {
        columns.push(GridColumn::new("commands", "Azioni", width));
    }
    let cell = Arc::new(move |row: &VoicemailMessageRow, column: &'static str| {
        match column {
            "received" => row.received.clone().into_any(),
            "folder" => {
                let variant = if row.folder == "old" {
                    BadgeVariant::Secondary
                } else {
                    BadgeVariant::Default
                };
                let label = folder_label(&row.folder);
                view! { <Badge variant=variant>{label}</Badge> }.into_any()
            }
            "caller" => view! { <span class="font-mono">{caller_text(row)}</span> }.into_any(),
            "commands" => view! {
                <MessageActions row=row.clone() tenant=tenant.clone() number=number.clone() can_listen=can_listen can_write=can_write />
            }
            .into_any(),
            _ => seconds_label(u64::from(row.duration_s)).into_any(),
        }
    });
    let toolbar = move || {
        let text = crate::call_apps::count_label(total, "messaggio", "messaggi");
        view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{text}</span> }
    };
    let grid = view! {
        <ListGrid label="Messaggi" columns=columns rows=rows
            row_key=Arc::new(|row: &VoicemailMessageRow| format!("{}-{}", row.folder, row.index))
            cell=cell row_href=Arc::new(|_: &VoicemailMessageRow| None)
            toolbar=toolbar
            empty=|| view! { <span>"Nessun messaggio."</span> } />
    };
    view! {
        {disabled}
        {hidden}
        <div data-name="VoicemailMessages">
            <SectionCard title="Messaggi">{grid}</SectionCard>
        </div>
    }
    .into_any()
}

/// Ascolta, scarica, segna letto e cancella (con conferma) di una riga.
#[component]
fn MessageActions(
    row: VoicemailMessageRow,
    tenant: String,
    number: String,
    can_listen: bool,
    can_write: bool,
) -> impl IntoView {
    let move_action = ServerAction::<VoicemailMessageMove>::new();
    let delete = ServerAction::<VoicemailMessageDelete>::new();
    let hydrated = use_hydrated();
    let confirming = RwSignal::new(false);
    let error: Signal<Option<ManageError>> = Signal::derive(move || {
        move_action
            .value()
            .get()
            .and_then(Result::err)
            .or_else(|| delete.value().get().and_then(Result::err))
    });
    let listen = can_listen.then(|| {
        let listen_url = audio_url(&tenant, &number, &row, "audio");
        let download_url = audio_url(&tenant, &number, &row, "download");
        view! {
            <span data-name="VoicemailPlayer" class="contents">
                <ListenButton url=listen_url />
                <a class=link_button_class(ButtonVariant::Outline) href=download_url rel="external" download="">
                    <Download />
                    "Scarica"
                </a>
            </span>
        }
    });
    let fields = StoredValue::new(MessageFields {
        tenant: tenant.clone(),
        number: number.clone(),
        folder: row.folder.clone(),
        index: row.index.to_string(),
        id: row.id.clone(),
    });
    let write = can_write.then(|| {
        let mark = (row.folder == "inbox").then(|| {
            view! {
                <ActionForm action=move_action>
                    {fields.with_value(MessageFields::hidden)}
                    <input type="hidden" name="target" value="old" />
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="submit"
                        attr:disabled=move || !hydrated.get() || move_action.pending().get()>
                        "Segna letto"
                    </Button>
                </ActionForm>
            }
        });
        let remove = view! {
            <Show
                when=move || confirming.get()
                fallback=move || view! {
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button"
                        attr:disabled=move || !hydrated.get() on:click=move |_| confirming.set(true)>
                        "Cancella"
                    </Button>
                }
            >
                <ActionForm action=delete>
                    {fields.with_value(MessageFields::hidden)}
                    <Button variant=ButtonVariant::Destructive size=ButtonSize::Sm attr:r#type="submit"
                        attr:disabled=move || delete.pending().get()>
                        "Conferma"
                    </Button>
                </ActionForm>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=move |_| confirming.set(false)>
                    "Annulla"
                </Button>
            </Show>
        };
        view! { {mark}{remove} }
    });
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-wrap items-center gap-1.5">
            {listen}
            {write}
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
        </div>
    }
}

/// Campi nascosti che indicano la riga di un messaggio.
#[derive(Debug, Clone)]
struct MessageFields {
    tenant: String,
    number: String,
    folder: String,
    index: String,
    id: String,
}

impl MessageFields {
    fn hidden(&self) -> impl IntoView + use<> {
        let (tenant, number, folder, index, id) = (
            self.tenant.clone(),
            self.number.clone(),
            self.folder.clone(),
            self.index.clone(),
            self.id.clone(),
        );
        view! {
            <input type="hidden" name="tenant" value=tenant />
            <input type="hidden" name="number" value=number />
            <input type="hidden" name="folder" value=folder />
            <input type="hidden" name="index" value=index />
            <input type="hidden" name="id" value=id />
        }
    }
}
