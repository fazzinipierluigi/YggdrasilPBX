//! Sale di conferenza del tenant: elenco, creazione e modifica (PIN solo in
//! scrittura), con la vista dal vivo di chi è in sala e i comandi silenzia,
//! riattiva, espelli, blocca e chiudi (`Conferences: Scrittura`; espelli e
//! chiudi chiedono conferma).

use crate::call_apps::{
    CONFERENCES_DESCRIPTION, ROOM_DEFAULT_MEMBERS, ROOM_DELETE_DESCRIPTION, ROOM_LIVE_DESCRIPTION,
    ROOM_NUMBER_HINT, ROOM_PIN_HINT, ROOM_TRUNK_HINT, RoomPin, room_form_errors, room_role_label,
    seconds_label,
};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::destination::{NumberInput, TextInput, ToggleField};
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    ListGrid, Loading, NewButton, NoScriptNotice, Polled, RowEditButton, SectionCard,
    SuccessNotice, field_error, general_error, notice_identifier, polled_every, use_hydrated,
};
use crate::pages::record_option::{RecordKind, RecordOptionCard};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ConferenceLiveView, ConferenceParticipantCommand, ConferenceParticipantRow,
    ConferenceRoomCommand, ConferenceRoomDelete, ConferenceRoomDetail, ConferenceRoomForm,
    ConferenceRoomRow, ConferenceRoomSave, ManageError, conference_live, conference_room_get,
    conference_rooms_list, current_permissions,
};
use icons::{Lock, LockOpen, Presentation};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use std::time::Duration;

const FORM: &str = "conference-form";
const FIELDS: &[&str] = &[
    "name",
    "number",
    "user_pin",
    "admin_pin",
    "max_members",
    "music_class",
    "trunk_reachable",
];
/// Ogni quanti secondi si rilegge chi è in sala.
const LIVE_SECONDS: u64 = 3;

/// Elenco (`Conferences: Elenco`).
#[component]
pub fn ConferencesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().conferences >= AccessLevel::Scrittura;
    let deleted = notice_identifier(use_query_map().read_untracked().get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| conference_rooms_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/conferences/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuova sala" /> }.into_any());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="Conferenze" description=CONFERENCES_DESCRIPTION actions=actions />
                {deleted.map(|number| view! { <SuccessNotice message=format!("Sala {number} eliminata.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! { <RoomsGrid rows=rows tenant=tenant /> }.into_any(),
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
fn RoomsGrid(rows: Vec<ConferenceRoomRow>, tenant: String) -> impl IntoView {
    if rows.is_empty() {
        return view! {
            <EmptyState
                title="Nessuna sala di conferenza"
                description="Crea la prima sala: un numero da comporre per parlare in più persone."
                icon=view! { <Presentation /> }.into_any()
            />
        }
        .into_any();
    }
    let total = rows.len();
    let rows = Signal::stored(rows);
    let columns = vec![
        GridColumn::new("number", "Numero", 120)
            .primary()
            .pinned()
            .class("font-mono"),
        GridColumn::new("name", "Nome", 200),
        GridColumn::new("summary", "Dettagli", 280)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(
        |row: &ConferenceRoomRow, column: &'static str| match column {
            "number" => row.number.clone().into_any(),
            "name" => row.name.clone().into_any(),
            _ => row.summary.clone().into_any(),
        },
    );
    let detail =
        move |row: &ConferenceRoomRow| format!("/{tenant}/admin/conferences/{}", row.number);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &ConferenceRoomRow| Some(detail(row)))
    };
    let actions = Arc::new(move |row: &ConferenceRoomRow| {
        view! { <RowEditButton href=detail(row) /> }.into_any()
    });
    let toolbar = move || {
        let text = crate::call_apps::count_label(total, "sala", "sale");
        view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{text}</span> }
    };
    view! {
        <ListGrid
            label="Sale di conferenza"
            columns=columns
            rows=rows
            row_key=Arc::new(|row: &ConferenceRoomRow| row.number.clone())
            cell=cell
            row_href=row_href
            actions=actions
            toolbar=toolbar
            empty=|| view! { <span>"Nessuna sala."</span> }
        />
    }
    .into_any()
}

/// Sala nuova con i predefiniti del dominio: 50 partecipanti, annuncio dei
/// presenti, senza PIN.
fn empty_detail() -> ConferenceRoomDetail {
    ConferenceRoomDetail {
        form: ConferenceRoomForm {
            name: String::new(),
            number: String::new(),
            user_pin: String::new(),
            admin_pin: String::new(),
            clear_user_pin: false,
            clear_admin_pin: false,
            max_members: ROOM_DEFAULT_MEMBERS,
            wait_for_admin: false,
            end_on_admin_leave: false,
            muted_on_join: false,
            announce_count: true,
            join_leave_sound: false,
            music_class: String::new(),
            trunk_reachable: false,
        },
        user_pin_set: false,
        admin_pin_set: false,
    }
}

/// Creazione (`Conferences: Scrittura`).
#[component]
pub fn ConferenceNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <RoomEditor detail=empty_detail() creating=true tenant=tenant />
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio con la vista dal vivo (`Conferences: Elenco`; modifica e
/// comandi con `Scrittura`).
#[component]
pub fn ConferenceDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let number = path_param("number");
    let can_write = current_permissions().conferences >= AccessLevel::Scrittura;
    let saved = use_query_map().read_untracked().get("salvato").is_some();
    let detail = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| conference_room_get(tenant.clone(), number.clone()),
        )
    };
    let first_live = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| conference_live(tenant.clone(), number.clone()),
        )
    };
    let live = {
        let (tenant, number) = (tenant.clone(), number.clone());
        polled_every(
            move || conference_live(tenant.clone(), number.clone()),
            Duration::from_secs(LIVE_SECONDS),
        )
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, number) = (tenant.clone(), number.clone());
                        Suspend::new(async move {
                            let detail = detail.await;
                            let initial = first_live.await.unwrap_or_default();
                            match detail {
                                Ok(Some(detail)) if can_write => view! {
                                    <RoomEditor detail=detail creating=false tenant=tenant.clone() saved=saved />
                                    <LiveCard initial=initial live=live tenant=tenant.clone() number=number.clone() can_write=true />
                                    <RecordOptionCard kind=RecordKind::Room tenant=tenant.clone() name=number.clone() can_write=true />
                                    <RoomDeleteCard number=number tenant=tenant />
                                }.into_any(),
                                Ok(Some(detail)) => view! {
                                    <PageHeader title=format!("Sala {number}") description=detail.form.name.clone() />
                                    <RoomRead detail=detail />
                                    <RecordOptionCard kind=RecordKind::Room tenant=tenant.clone() name=number.clone() can_write=false />
                                    <LiveCard initial=initial live=live tenant=tenant number=number can_write=false />
                                }.into_any(),
                                Ok(None) => view! {
                                    <PageHeader title=format!("Sala {number}") />
                                    <EmptyState title="Sala inesistente" description="Potrebbe essere stata eliminata." />
                                }.into_any(),
                                Err(error) => view! {
                                    <PageHeader title=format!("Sala {number}") />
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

fn yes_no(value: bool) -> &'static str {
    if value { "Sì" } else { "No" }
}

fn pin_state(set: bool) -> &'static str {
    if set {
        "PIN impostato"
    } else {
        "PIN non impostato"
    }
}

#[component]
fn RoomRead(detail: ConferenceRoomDetail) -> impl IntoView {
    let form = detail.form;
    let music = if form.music_class.is_empty() {
        "Predefinita".to_string()
    } else {
        form.music_class.clone()
    };
    view! {
        <SectionCard title="Dati della sala">
            <dl class=FORM_GRID>
                <DetailItem label="Numero"><span class="font-mono">{form.number}</span></DetailItem>
                <DetailItem label="Partecipanti al massimo">{form.max_members.to_string()}</DetailItem>
                <DetailItem label="PIN partecipanti">{pin_state(detail.user_pin_set)}</DetailItem>
                <DetailItem label="PIN moderatori">{pin_state(detail.admin_pin_set)}</DetailItem>
                <DetailItem label="Attende il moderatore">{yes_no(form.wait_for_admin)}</DetailItem>
                <DetailItem label="Chiude quando esce l'ultimo moderatore">{yes_no(form.end_on_admin_leave)}</DetailItem>
                <DetailItem label="Entra silenziato">{yes_no(form.muted_on_join)}</DetailItem>
                <DetailItem label="Annuncia i presenti">{yes_no(form.announce_count)}</DetailItem>
                <DetailItem label="Suono di ingresso e uscita">{yes_no(form.join_leave_sound)}</DetailItem>
                <DetailItem label="Musica d'attesa">{music}</DetailItem>
                <DetailItem label="Raggiungibile da trunk">{yes_no(form.trunk_reachable)}</DetailItem>
            </dl>
        </SectionCard>
    }
}

/// Campo di un PIN solo in scrittura: stato, campo vuoto e «Togli il PIN».
#[component]
fn PinField(
    id: &'static str,
    label: &'static str,
    value: RwSignal<String>,
    clear: RwSignal<bool>,
    set: bool,
    message: Signal<Option<String>>,
) -> impl IntoView {
    let state = move || {
        if clear.get() {
            "Il PIN verrà tolto al salvataggio"
        } else {
            pin_state(set)
        }
    };
    view! {
        <div class="flex flex-col gap-2" data-name="PinField">
            <TextInput id=id label=label value=value placeholder="nuovo PIN" hint=ROOM_PIN_HINT message=message />
            <div class="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
                <span data-name="PinState">{state}</span>
                {set.then(|| view! {
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button"
                        on:click=move |_| { clear.update(|on| *on = !*on); value.set(String::new()); }>
                        {move || if clear.get() { "Tieni il PIN" } else { "Togli il PIN" }}
                    </Button>
                })}
            </div>
        </div>
    }
}

#[component]
fn RoomEditor(
    #[prop(optional)] saved: bool,
    detail: ConferenceRoomDetail,
    creating: bool,
    tenant: String,
) -> impl IntoView {
    let save = ServerAction::<ConferenceRoomSave>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let form = detail.form.clone();
    let (user_set, admin_set) = (detail.user_pin_set, detail.admin_pin_set);
    let name = RwSignal::new(form.name.clone());
    let number = RwSignal::new(form.number.clone());
    let user_pin = RwSignal::new(String::new());
    let admin_pin = RwSignal::new(String::new());
    let clear_user = RwSignal::new(false);
    let clear_admin = RwSignal::new(false);
    let members = RwSignal::new(form.max_members.to_string());
    let wait = RwSignal::new(form.wait_for_admin);
    let end = RwSignal::new(form.end_on_admin_leave);
    let muted = RwSignal::new(form.muted_on_join);
    let announce = RwSignal::new(form.announce_count);
    let sound = RwSignal::new(form.join_leave_sound);
    let music = RwSignal::new(form.music_class.clone());
    let trunk = RwSignal::new(form.trunk_reachable);
    let members_n = move || members.get().trim().parse::<u32>().unwrap_or(0);
    let errors = move || {
        let (user, admin) = (user_pin.get(), admin_pin.get());
        room_form_errors(
            &number.get(),
            &name.get(),
            RoomPin {
                typed: user.trim(),
                clear: clear_user.get(),
                set: user_set,
            },
            RoomPin {
                typed: admin.trim(),
                clear: clear_admin.get(),
                set: admin_set,
            },
            members_n(),
            trunk.get(),
        )
    };
    let at = move |field: &'static str| {
        Signal::derive(move || {
            field_error(error.get(), field).or_else(|| {
                errors()
                    .into_iter()
                    .find(|(name, _)| *name == field)
                    // Nome e numero ancora vuoti non sono un errore da
                    // mostrare (Salva resta spento).
                    .filter(|_| {
                        hydrated.get()
                            && !(field == "number" && number.with(|n| n.trim().is_empty()))
                            && !(field == "name" && name.with(|n| n.trim().is_empty()))
                    })
                    .map(|(_, message)| message.to_string())
            })
        })
    };
    let payload = move || {
        serde_json::to_string(&ConferenceRoomForm {
            name: name.get().trim().to_string(),
            number: number.get().trim().to_string(),
            user_pin: user_pin.get().trim().to_string(),
            admin_pin: admin_pin.get().trim().to_string(),
            clear_user_pin: clear_user.get(),
            clear_admin_pin: clear_admin.get(),
            max_members: members_n(),
            wait_for_admin: wait.get(),
            end_on_admin_leave: end.get(),
            muted_on_join: muted.get(),
            announce_count: announce.get(),
            join_leave_sound: sound.get(),
            music_class: music.get().trim().to_string(),
            trunk_reachable: trunk.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let title = if creating {
        "Nuova sala di conferenza".to_string()
    } else {
        format!("Modifica sala {}", form.number)
    };
    let alert_tenant = tenant.clone();
    let invalid = Signal::derive(move || !errors().is_empty());
    let members_message = at("max_members");
    view! {
        <EditPageHeader
            title=title
            subtitle=Signal::derive(move || name.get())
            form=FORM
            cancel_href=format!("/{tenant}/admin/conferences")
            pending=save.pending()
            disabled=Signal::derive(move || !hydrated.get() || invalid.get())
        />
        {saved.then(|| view! { <SuccessNotice message="Sala salvata." /> })}
        <NoScriptNotice />
        <ActionForm action=save attr:id=FORM>
            <input type="hidden" name="tenant" value=tenant.clone() />
            <input type="hidden" name="creating" value=creating.to_string() />
            <input type="hidden" name="payload" value=initial prop:value=payload />
            <div class="flex flex-col gap-3">
                {move || general_error(error.get(), FIELDS).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <SectionCard title="Dati della sala">
                    <div class=FORM_GRID>
                        <TextInput id="field-name" label="Nome" value=name placeholder="Riunione del lunedì" message=at("name") />
                        <TextInput id="field-number" label="Numero" value=number readonly=!creating placeholder="800"
                            hint=ROOM_NUMBER_HINT message=at("number") />
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-max-members" label="Partecipanti al massimo" value=members min="2" max="200" hint="Da 2 a 200." />
                            {move || members_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                        <TextInput id="field-music" label="Musica d'attesa (facoltativa)" value=music placeholder="default"
                            hint="Quando si è soli o si attende il moderatore. Vuota: la classe predefinita." message=at("music_class") />
                    </div>
                </SectionCard>
                <SectionCard title="PIN" description="Senza PIN si entra subito come partecipante; con il PIN dei moderatori si entra come moderatore.">
                    <div class=FORM_GRID>
                        <PinField id="field-user-pin" label="PIN partecipanti" value=user_pin clear=clear_user set=user_set message=at("user_pin") />
                        <PinField id="field-admin-pin" label="PIN moderatori" value=admin_pin clear=clear_admin set=admin_set message=at("admin_pin") />
                    </div>
                </SectionCard>
                <SectionCard title="Regole della sala">
                    <div class=FORM_GRID>
                        <ToggleField id="field-wait" label="Attendi il moderatore" value=wait description="I partecipanti ascoltano la musica finché non entra un moderatore." />
                        <ToggleField id="field-end" label="Chiudi quando esce l'ultimo moderatore" value=end description="Chi resta viene messo fuori." />
                        <ToggleField id="field-muted" label="I partecipanti entrano silenziati" value=muted description="Si riattivano con 1 dal telefono o dal pannello." />
                        <ToggleField id="field-announce" label="Annuncia i presenti" value=announce description="Chi entra sente quante persone ci sono." />
                        <ToggleField id="field-sound" label="Suono di ingresso e uscita" value=sound description="Un segnale quando qualcuno entra o esce." />
                        <ToggleField id="field-trunk" label="Raggiungibile da trunk" value=trunk description=ROOM_TRUNK_HINT />
                    </div>
                    {move || field_error(error.get(), "trunk_reachable").map(|text| view! { <p class="pt-2 text-sm text-destructive">{text}</p> })}
                </SectionCard>
            </div>
        </ActionForm>
    }
    .into_any()
}

/// Comando come modulo con un pulsante.
fn command_form(
    action: ServerAction<ConferenceParticipantCommand>,
    fields: (String, String, String),
    command: &'static str,
    label: &'static str,
    variant: ButtonVariant,
) -> impl IntoView {
    let (tenant, number, channel) = fields;
    view! {
        <ActionForm action=action>
            <input type="hidden" name="tenant" value=tenant />
            <input type="hidden" name="number" value=number />
            <input type="hidden" name="channel" value=channel />
            <input type="hidden" name="command" value=command />
            <Button variant=variant size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || action.pending().get()>
                {label}
            </Button>
        </ActionForm>
    }
}

/// Comandi di un partecipante: silenzia o riattiva, espelli con conferma
/// nella riga (le righe si ricreano a ogni aggiornamento: un dialogo del
/// registro non vi partirebbe).
#[component]
fn ParticipantActions(
    row: ConferenceParticipantRow,
    tenant: String,
    number: String,
    action: ServerAction<ConferenceParticipantCommand>,
) -> impl IntoView {
    let confirming = RwSignal::new(false);
    let fields = (tenant, number, row.channel.clone());
    let toggle = if row.muted {
        command_form(
            action,
            fields.clone(),
            "unmute",
            "Riattiva",
            ButtonVariant::Outline,
        )
        .into_any()
    } else {
        command_form(
            action,
            fields.clone(),
            "mute",
            "Silenzia",
            ButtonVariant::Outline,
        )
        .into_any()
    };
    let kick = move || {
        if confirming.get() {
            view! {
                {command_form(action, fields.clone(), "kick", "Espelli ora", ButtonVariant::Destructive)}
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=move |_| confirming.set(false)>
                    "Annulla"
                </Button>
            }
            .into_any()
        } else {
            view! {
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=move |_| confirming.set(true)>
                    "Espelli"
                </Button>
            }
            .into_any()
        }
    };
    view! { <div class="flex flex-wrap items-center gap-1.5">{toggle}{kick}</div> }
}

/// Chi è in sala ora, con i comandi; si aggiorna da solo.
#[component]
fn LiveCard(
    initial: ConferenceLiveView,
    live: Polled<ConferenceLiveView>,
    tenant: String,
    number: String,
    can_write: bool,
) -> impl IntoView {
    let current = Signal::derive(move || live.last_valid.get().unwrap_or_else(|| initial.clone()));
    let rows = Signal::derive(move || current.with(|view| view.participants.clone()));
    let locked = Signal::derive(move || current.with(|view| view.locked));
    let participant = ServerAction::<ConferenceParticipantCommand>::new();
    let room = ServerAction::<ConferenceRoomCommand>::new();
    let error: Signal<Option<ManageError>> = Signal::derive(move || {
        participant
            .value()
            .get()
            .and_then(Result::err)
            .or_else(|| room.value().get().and_then(Result::err))
    });
    // I comandi subito dopo chi è in sala, in una colonna normale: su un
    // telefono (390 px) nome e comandi stanno nella larghezza della scheda,
    // il resto si legge scorrendo la griglia.
    let mut columns = vec![GridColumn::new("caller", "Chi", 130).class("font-mono")];
    if can_write {
        columns.push(GridColumn::new("commands", "Comandi", 200));
    }
    columns.extend([
        GridColumn::new("role", "Ruolo", 120),
        GridColumn::new("muted", "Audio", 110),
        GridColumn::new("time", "In sala da", 110)
            .grow()
            .class("font-mono tabular-nums"),
    ]);
    let (cell_tenant, cell_number) = (tenant.clone(), number.clone());
    let cell = Arc::new(
        move |row: &ConferenceParticipantRow, column: &'static str| {
            match column {
            "caller" => row
                .caller
                .clone()
                .unwrap_or_else(|| "Sconosciuto".to_string())
                .into_any(),
            "role" => room_role_label(&row.role).into_any(),
            "muted" => {
                let (variant, text) = if row.muted {
                    (BadgeVariant::Secondary, "Silenziato")
                } else {
                    (BadgeVariant::Outline, "Attivo")
                };
                view! { <Badge variant=variant>{text}</Badge> }.into_any()
            }
            "commands" => view! {
                <ParticipantActions row=row.clone() tenant=cell_tenant.clone() number=cell_number.clone() action=participant />
            }
            .into_any(),
            _ => seconds_label(row.joined_s).into_any(),
        }
        },
    );
    let count = move || {
        let count = rows.with(Vec::len);
        crate::call_apps::count_label(count, "persona in sala", "persone in sala")
    };
    let toolbar = move || {
        view! {
            <span data-name="ListCount" class="text-sm text-muted-foreground">{count}</span>
            {move || locked.get().then(|| view! { <Badge variant=BadgeVariant::Default>"Bloccata"</Badge> })}
        }
    };
    let empty = || view! { <span>"Nessuno in sala."</span> };
    let row_key = Arc::new(|row: &ConferenceParticipantRow| row.channel.clone());
    let grid = view! {
        <ListGrid label="Chi è in sala" columns=columns rows=rows row_key=row_key cell=cell
            row_href=Arc::new(|_: &ConferenceParticipantRow| None)
            toolbar=toolbar empty=empty />
    };
    let room_commands = can_write.then(|| {
        let (lock_tenant, lock_number) = (tenant.clone(), number.clone());
        let (end_tenant, end_number) = (tenant.clone(), number.clone());
        let lock = move || {
            let on = locked.get();
            let (tenant, number) = (lock_tenant.clone(), lock_number.clone());
            view! {
                <ActionForm action=room>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="number" value=number />
                    <input type="hidden" name="command" value=if on { "unlock" } else { "lock" } />
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || room.pending().get()>
                        {if on { view! { <LockOpen /> "Sblocca la sala" }.into_any() } else { view! { <Lock /> "Blocca la sala" }.into_any() }}
                    </Button>
                </ActionForm>
            }
        };
        let end_confirm = move || {
            view! {
                <ActionForm action=room>
                    <input type="hidden" name="tenant" value=end_tenant.clone() />
                    <input type="hidden" name="number" value=end_number.clone() />
                    <input type="hidden" name="command" value="end" />
                    <Button variant=ButtonVariant::Destructive attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id() attr:disabled=move || room.pending().get()>
                        "Chiudi la sala"
                    </Button>
                </ActionForm>
            }
        };
        view! {
            <div class="flex flex-wrap items-center gap-2">
                {lock}
                <AlertDialog>
                    <AlertDialogTrigger variant=ButtonVariant::Destructive>"Chiudi la sala"</AlertDialogTrigger>
                    <AlertDialogContent class="max-w-lg">
                        <AlertDialogBody>
                            <AlertDialogHeader>
                                <AlertDialogTitle>{format!("Chiudere la sala {number}?")}</AlertDialogTitle>
                                <AlertDialogDescription>"Tutti i presenti vengono messi fuori. La sala resta: si potrà rientrare."</AlertDialogDescription>
                            </AlertDialogHeader>
                            <AlertDialogFooter>
                                <AlertDialogClose>"Annulla"</AlertDialogClose>
                                {end_confirm()}
                            </AlertDialogFooter>
                        </AlertDialogBody>
                    </AlertDialogContent>
                </AlertDialog>
            </div>
        }
    });
    let alert_tenant = tenant.clone();
    view! {
        <div data-name="ConferenceLive">
            <SectionCard title="Dal vivo" description=ROOM_LIVE_DESCRIPTION>
                <div class="flex flex-col gap-3">
                    {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                    {room_commands}
                    {grid}
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

#[component]
fn RoomDeleteCard(number: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<ConferenceRoomDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error: Signal<Option<ManageError>> =
        Signal::derive(move || delete.value().get().and_then(Result::err));
    let confirm = {
        let (tenant, number) = (tenant.clone(), number.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="number" value=number />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Elimina sala"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina sala"
            description=ROOM_DELETE_DESCRIPTION
            question=format!("Eliminare la sala {number}?")
            blockers=Vec::new()
            other_blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="la sala"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
