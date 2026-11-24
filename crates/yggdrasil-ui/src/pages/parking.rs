//! Lotti di parcheggio del tenant: elenco, creazione e modifica (numero,
//! slot, timeout e sua uscita, destinazione di riserva), con la vista dal
//! vivo degli slot e il numero da assegnare ai tasti BLF.

use crate::call_apps::{
    CALL_APP_NAME_HINT, DestinationContext, LOT_DEFAULT_SLOTS, LOT_DEFAULT_TIMEOUT,
    PARKING_ANNOUNCE_HINT, PARKING_DELETE_DESCRIPTION, PARKING_DESCRIPTION, PARKING_FALLBACK_HINT,
    PARKING_MUSIC_HINT, PARKING_NUMBER_HINT, PARKING_RETURN_HINT, PARKING_SLOTS_DESCRIPTION,
    PARKING_SLOTS_HINT, PARKING_TIMEOUT_HINT, lot_form_errors, park_state_label, seconds_label,
    slot_range_label,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::destination::{DestinationEditor, NumberInput, TextInput, ToggleField};
use crate::pages::ivrs::{CallAppGrid, destination_summary};
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    ListGrid, Loading, NewButton, NoScriptNotice, Polled, SectionCard, Sort, SuccessNotice,
    field_error, general_error, notice_identifier, polled_every, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, DestinationChoices, DestinationType, ManageError, ParkingLiveView,
    ParkingLotDelete, ParkingLotForm, ParkingLotSave, ParkingSlotRow, RuleDestination,
    current_permissions, parking_live, parking_lot_get, parking_lot_options, parking_lots_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use std::time::Duration;

const FORM: &str = "parking-form";
const FIELDS: &[&str] = &[
    "name",
    "number",
    "first_slot",
    "slot_count",
    "timeout_s",
    "on_timeout",
    "fallback",
    "music_class",
];
/// Ogni quanti secondi si rilegge lo stato degli slot.
const LIVE_SECONDS: u64 = 3;

/// Elenco (`Parking: Elenco`).
#[component]
pub fn ParkingPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().parking >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| parking_lots_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/parking/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo lotto" /> }.into_any());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader title="Parcheggio" description=PARKING_DESCRIPTION actions=actions />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Lotto {name} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        data.get().map(|outcome| match outcome {
                            Ok(rows) => view! {
                                <CallAppGrid rows=rows search=search sort=sort tenant=tenant section="parking" label="Lotti di parcheggio" singular="lotto" plural="lotti" empty_title="Nessun lotto di parcheggio"
                                    empty_text="Crea il primo lotto: un numero per parcheggiare e gli slot da cui riprendere le chiamate." />
                            }.into_any(),
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

fn hangup() -> RuleDestination {
    RuleDestination::new(DestinationType::Hangup, "")
}

/// Lotto nuovo con i predefiniti del dominio: 10 slot, 120 s, ritorno a chi
/// ha parcheggiato, annuncio dello slot.
fn empty_form() -> ParkingLotForm {
    ParkingLotForm {
        name: String::new(),
        number: String::new(),
        first_slot: 0,
        slot_count: LOT_DEFAULT_SLOTS,
        timeout_s: LOT_DEFAULT_TIMEOUT,
        return_to_parker: true,
        on_timeout: hangup(),
        fallback: hangup(),
        music_class: String::new(),
        announce_slot: true,
    }
}

/// Creazione (`Parking: Scrittura`).
#[component]
pub fn ParkingNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| parking_lot_options(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(choices) => view! { <ParkingEditor form=empty_form() creating=true choices=choices tenant=tenant /> }.into_any(),
                                Err(error) => view! { <PageHeader title="Nuovo lotto di parcheggio" /><ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio con gli slot dal vivo (`Parking: Elenco`; modifica con
/// `Scrittura`).
#[component]
pub fn ParkingDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().parking >= AccessLevel::Scrittura;
    let saved = use_query_map().read_untracked().get("salvato").is_some();
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(
            || (),
            move |_| parking_lot_get(tenant.clone(), name.clone()),
        )
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| parking_lot_options(tenant.clone()))
    });
    // Lo stato per la pagina del server, letto una volta: la `Suspense` non
    // segue gli aggiornamenti, che arrivano solo alla griglia degli slot.
    let first_live = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| parking_live(tenant.clone(), name.clone()))
    };
    let live = {
        let (tenant, name) = (tenant.clone(), name.clone());
        polled_every(
            move || parking_live(tenant.clone(), name.clone()),
            Duration::from_secs(LIVE_SECONDS),
        )
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, name) = (tenant.clone(), name.clone());
                        Suspend::new(async move {
                            let detail = detail.await;
                            let choices = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            let initial = first_live.await.unwrap_or_default();
                            match (detail, choices) {
                                (Ok(Some(form)), Some(Ok(choices))) => view! {
                                    <ParkingEditor form=form creating=false choices=choices tenant=tenant.clone() saved=saved />
                                    <ParkingSlotsCard initial=initial live=live />
                                    <ParkingDeleteCard name=name tenant=tenant />
                                }.into_any(),
                                (Ok(Some(form)), None) => view! {
                                    <PageHeader title=format!("Lotto {name}") />
                                    <ParkingRead form=form />
                                    <ParkingSlotsCard initial=initial live=live />
                                }.into_any(),
                                (Ok(None), _) => view! {
                                    <PageHeader title=format!("Lotto {name}") />
                                    <EmptyState title="Lotto inesistente" description="Potrebbe essere stato eliminato." />
                                }.into_any(),
                                (Err(error), _) | (_, Some(Err(error))) => view! {
                                    <PageHeader title=format!("Lotto {name}") />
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

/// Uscita al timeout in italiano.
fn timeout_exit(form: &ParkingLotForm) -> String {
    if form.return_to_parker {
        "Torna a chi ha parcheggiato".to_string()
    } else {
        destination_summary(&form.on_timeout)
    }
}

#[component]
fn ParkingRead(form: ParkingLotForm) -> impl IntoView {
    let slots = slot_range_label(form.first_slot, form.slot_count);
    let timeout = format!("{} secondi", form.timeout_s);
    let exit = timeout_exit(&form);
    let fallback = destination_summary(&form.fallback);
    let announce = if form.announce_slot { "Sì" } else { "No" };
    view! {
        <SectionCard title="Dati del lotto">
            <dl class=FORM_GRID>
                <DetailItem label="Numero del lotto"><span class="font-mono">{form.number}</span></DetailItem>
                <DetailItem label="Slot"><span class="font-mono">{slots}</span></DetailItem>
                <DetailItem label="Timeout">{timeout}</DetailItem>
                <DetailItem label="Al timeout">{exit}</DetailItem>
                <DetailItem label="Destinazione di riserva">{fallback}</DetailItem>
                <DetailItem label="Annuncio dello slot">{announce}</DetailItem>
            </dl>
        </SectionCard>
    }
}

#[component]
fn ParkingEditor(
    #[prop(optional)] saved: bool,
    form: ParkingLotForm,
    creating: bool,
    choices: DestinationChoices,
    tenant: String,
) -> impl IntoView {
    let save = ServerAction::<ParkingLotSave>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let choices = StoredValue::new(choices);
    let name = RwSignal::new(form.name.clone());
    let number = RwSignal::new(form.number.clone());
    let first = RwSignal::new(if form.first_slot == 0 {
        String::new()
    } else {
        form.first_slot.to_string()
    });
    let count = RwSignal::new(form.slot_count.to_string());
    let timeout = RwSignal::new(form.timeout_s.to_string());
    let return_to_parker = RwSignal::new(form.return_to_parker);
    let on_timeout = RwSignal::new(form.on_timeout.clone());
    let fallback = RwSignal::new(form.fallback.clone());
    let music = RwSignal::new(form.music_class.clone());
    let announce = RwSignal::new(form.announce_slot);
    let parse = |value: RwSignal<String>| move || value.get().trim().parse::<u32>().unwrap_or(0);
    let (first_n, count_n, timeout_n) = (parse(first), parse(count), parse(timeout));
    // Le stesse validazioni del server, accanto al campo mentre si scrive;
    // dopo un invio vale l'errore del server.
    let at = move |field: &'static str| {
        Signal::derive(move || {
            field_error(error.get(), field).or_else(|| {
                lot_form_errors(first_n(), count_n(), timeout_n())
                    .into_iter()
                    .find(|(name, _)| *name == field)
                    // Un campo ancora vuoto non è un errore da mostrare
                    // (Salva resta comunque spento).
                    .filter(|_| {
                        hydrated.get()
                            && !(field == "first_slot" && first.with(|text| text.trim().is_empty()))
                    })
                    .map(|(_, message)| message.to_string())
            })
        })
    };
    let payload = move || {
        serde_json::to_string(&ParkingLotForm {
            name: name.get().trim().to_string(),
            number: number.get().trim().to_string(),
            first_slot: first_n(),
            slot_count: count_n(),
            timeout_s: timeout_n(),
            return_to_parker: return_to_parker.get(),
            on_timeout: on_timeout.get(),
            fallback: fallback.get(),
            music_class: music.get().trim().to_string(),
            announce_slot: announce.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let title = if creating {
        "Nuovo lotto di parcheggio".to_string()
    } else {
        format!("Modifica lotto {}", form.name)
    };
    let alert_tenant = tenant.clone();
    let invalid =
        Signal::derive(move || !lot_form_errors(first_n(), count_n(), timeout_n()).is_empty());
    let slots = move || {
        let (first, count) = (first_n(), count_n());
        (first > 0 && count > 0).then(|| format!("Slot {}", slot_range_label(first, count)))
    };
    let first_message = at("first_slot");
    let count_message = at("slot_count");
    let timeout_message = at("timeout_s");
    view! {
        <EditPageHeader
            title=title
            form=FORM
            cancel_href=format!("/{tenant}/admin/parking")
            pending=save.pending()
            disabled=Signal::derive(move || !hydrated.get() || invalid.get())
        />
        {saved.then(|| view! { <SuccessNotice message="Lotto salvato." /> })}
        <NoScriptNotice />
        <ActionForm action=save attr:id=FORM>
            <input type="hidden" name="tenant" value=tenant.clone() />
            <input type="hidden" name="creating" value=creating.to_string() />
            <input type="hidden" name="payload" value=initial prop:value=payload />
            <div class="flex flex-col gap-3">
                {move || general_error(error.get(), FIELDS).map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <SectionCard title="Dati del lotto">
                    <div class=FORM_GRID>
                        <TextInput id="field-name" label="Nome" value=name readonly=!creating placeholder="principale"
                            hint=CALL_APP_NAME_HINT message=Signal::derive(move || field_error(error.get(), "name")) />
                        <TextInput id="field-number" label="Numero del lotto" value=number placeholder="700"
                            hint=PARKING_NUMBER_HINT message=Signal::derive(move || field_error(error.get(), "number")) />
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-first-slot" label="Primo slot" value=first min="1" max="999999" hint="Il numero del primo slot, per esempio 701: è anche il numero del tasto BLF." />
                            {move || first_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-slot-count" label="Numero di slot" value=count min="1" max="100" hint=PARKING_SLOTS_HINT />
                            {move || count_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                            {move || slots().map(|text| view! { <p class="font-mono text-xs text-muted-foreground" data-name="SlotRange">{text}</p> })}
                        </div>
                        <TextInput id="field-music" label="Musica d'attesa (facoltativa)" value=music placeholder="default"
                            hint=PARKING_MUSIC_HINT message=Signal::derive(move || field_error(error.get(), "music_class")) />
                        <ToggleField id="field-announce" label="Annuncia lo slot" value=announce description=PARKING_ANNOUNCE_HINT />
                    </div>
                </SectionCard>
                <SectionCard title="Timeout">
                    <div class="flex flex-col gap-4">
                        <div class=FORM_GRID>
                            <div class="flex flex-col gap-1">
                                <NumberInput id="field-timeout" label="Timeout (secondi)" value=timeout min="10" max="3600" hint=PARKING_TIMEOUT_HINT />
                                {move || timeout_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                            </div>
                            <ToggleField id="field-return" label="Torna a chi ha parcheggiato" value=return_to_parker description=PARKING_RETURN_HINT />
                        </div>
                        <Show when=move || !return_to_parker.get()>
                            <DestinationEditor id="field-on-timeout" label="Al timeout va a" context=DestinationContext::Parking value=on_timeout choices=choices
                                message=Signal::derive(move || field_error(error.get(), "on_timeout")) />
                        </Show>
                    </div>
                </SectionCard>
                <SectionCard title="Destinazione di riserva" description=PARKING_FALLBACK_HINT>
                    <DestinationEditor id="field-fallback" label="Destinazione" context=DestinationContext::Parking value=fallback choices=choices
                        message=Signal::derive(move || field_error(error.get(), "fallback")) />
                </SectionCard>
            </div>
        </ActionForm>
    }
    .into_any()
}

/// Stato di uno slot come `Badge`: in attesa pieno, prenotato e ripreso con
/// il contorno, libero neutro.
fn state_badge(state: &str) -> AnyView {
    let (variant, class) = match state {
        "parked" => (BadgeVariant::Default, "font-medium"),
        "reserved" => (
            BadgeVariant::Outline,
            "font-medium border-amber-500/60 text-amber-700 dark:text-amber-300",
        ),
        "connected" => (BadgeVariant::Outline, "font-medium"),
        _ => (BadgeVariant::Muted, "font-medium"),
    };
    let (value, label) = (state.to_string(), park_state_label(state));
    view! { <Badge variant=variant class=class attr:data-slot-state=value>{label}</Badge> }
        .into_any()
}

fn or_dash(value: Option<String>) -> String {
    value
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "—".to_string())
}

/// Tutti gli slot del lotto con il numero per il tasto BLF, lo stato, chi
/// chiama, chi ha parcheggiato e il tempo; si aggiorna da solo.
#[component]
fn ParkingSlotsCard(initial: ParkingLiveView, live: Polled<ParkingLiveView>) -> impl IntoView {
    let current = Signal::derive(move || live.last_valid.get().unwrap_or_else(|| initial.clone()));
    let rows = Signal::derive(move || current.with(|view| view.slots.clone()));
    let busy = move || {
        let busy = rows.with(|rows| rows.iter().filter(|row| row.state != "free").count());
        let total = rows.with(Vec::len);
        format!("{busy} occupati su {total}")
    };
    let columns = vec![
        GridColumn::new("slot", "Tasto BLF", 120).pinned(),
        GridColumn::new("state", "Stato", 120),
        GridColumn::new("caller", "Chiamante", 180)
            .hideable()
            .class("font-mono"),
        GridColumn::new("parked_by", "Parcheggiata da", 170)
            .hideable()
            .class("font-mono"),
        GridColumn::new("time", "Tempo", 160)
            .grow()
            .class("font-mono tabular-nums"),
    ];
    let cell = Arc::new(|row: &ParkingSlotRow, column: &'static str| match column {
        "slot" => view! { <span class="font-mono font-semibold">{row.slot}</span> }.into_any(),
        "state" => state_badge(&row.state),
        "caller" => or_dash(row.caller.clone()).into_any(),
        "parked_by" => or_dash(row.parked_by.clone()).into_any(),
        _ => match (row.state.as_str(), row.remaining_s) {
            ("free", _) => "—".to_string().into_any(),
            (_, Some(remaining)) => format!(
                "{} · scade fra {}",
                seconds_label(row.parked_s),
                seconds_label(remaining)
            )
            .into_any(),
            _ => seconds_label(row.parked_s).into_any(),
        },
    });
    let toolbar = move || {
        view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{busy}</span> }
    };
    view! {
        <div data-name="ParkingSlots">
            <SectionCard title="Slot e tasti BLF" description=PARKING_SLOTS_DESCRIPTION>
                <ListGrid
                    label="Slot del lotto"
                    columns=columns
                    rows=rows
                    row_key=Arc::new(|row: &ParkingSlotRow| row.slot.to_string())
                    cell=cell
                    row_href=Arc::new(|_: &ParkingSlotRow| None)
                    toolbar=toolbar
                    empty=|| view! { <span>"Nessuno slot."</span> }
                    unbounded=true
                />
            </SectionCard>
        </div>
    }
    .into_any()
}

#[component]
fn ParkingDeleteCard(name: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<ParkingLotDelete>::new();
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
                        "Elimina lotto"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina lotto"
            description=PARKING_DELETE_DESCRIPTION
            question=format!("Eliminare il lotto {name}?")
            blockers=Vec::new()
            other_blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="il lotto"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
