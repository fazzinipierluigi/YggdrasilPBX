//! Follow-me nella pagina dell'interno: attivo/non attivo, squillo iniziale
//! e catena di passi.

use crate::call_apps::DestinationContext;
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::pages::destination::{DestinationEditor, NumberInput, RefusedExitsNotice, ToggleField};
use crate::pages::ivrs::destination_summary;
use crate::pages::manage::{
    ErrorAlert, FORM_GRID, SectionCard, SuccessNotice, field_error, use_hydrated,
};
use crate::server::{
    DestinationChoices, DestinationType, FollowMeClear, FollowMeForm, FollowMeSave,
    FollowMeSetActive, FollowMeStepForm, FollowMeView, ManageError, RuleDestination,
};
use icons::{Plus, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Spiegazione del follow-me.
pub const FOLLOW_ME_DESCRIPTION: &str = "Se l'interno non risponde, la chiamata prova i passi in ordine. Si attiva anche dal telefono con *21.";

/// Dati della scheda, letti dalla pagina dell'interno.
#[derive(Debug, Clone)]
pub struct FollowMeData {
    pub view: Result<FollowMeView, ManageError>,
    /// Scelte del modulo: `Some` solo con `Extensions: Scrittura`.
    pub choices: Option<Result<DestinationChoices, ManageError>>,
}

/// Scheda del follow-me.
#[component]
pub fn FollowMeCard(data: FollowMeData, tenant: String, number: String) -> impl IntoView {
    let body = match (data.view, data.choices) {
        (Ok(view), Some(Ok(choices))) => {
            view! { <FollowMeEditor data=view choices=choices tenant=tenant number=number /> }
                .into_any()
        }
        (Ok(view), None) => view! { <FollowMeRead data=view /> }.into_any(),
        (Err(error), _) | (_, Some(Err(error))) => {
            view! { <ErrorAlert error=error tenant=tenant /> }.into_any()
        }
    };
    view! {
        <div data-name="FollowMeCard">
            <SectionCard title="Follow-me" description=FOLLOW_ME_DESCRIPTION>
                {body}
            </SectionCard>
        </div>
    }
    .into_any()
}

fn state_badge(active: bool) -> impl IntoView {
    let (variant, text) = if active {
        (BadgeVariant::Default, "Attivo")
    } else {
        (BadgeVariant::Secondary, "Non attivo")
    };
    view! { <span data-name="FollowMeState"><Badge variant=variant>{text}</Badge></span> }
}

#[component]
fn FollowMeRead(data: FollowMeView) -> impl IntoView {
    let Some(form) = data.form else {
        return view! { <p class="text-sm text-muted-foreground">"Nessun follow-me configurato."</p> }.into_any();
    };
    let steps = form
        .steps
        .iter()
        .map(|step| view! { <li>{format!("{} ({} s)", destination_summary(&step.destination), step.ring_s)}</li> })
        .collect_view();
    view! {
        <div class="flex flex-col gap-2 text-sm">
            <div>{state_badge(data.active)}</div>
            <RefusedExitsNotice refused=data.refused />
            <p>{format!("Squillo iniziale: {} secondi", form.initial_ring_s)}</p>
            <ol class="flex list-decimal flex-col gap-1 pl-5">{steps}</ol>
        </div>
    }
    .into_any()
}

#[derive(Clone, Copy)]
struct StepRow {
    id: usize,
    destination: RwSignal<RuleDestination>,
    ring: RwSignal<String>,
}

#[component]
fn FollowMeEditor(
    data: FollowMeView,
    choices: DestinationChoices,
    tenant: String,
    number: String,
) -> impl IntoView {
    let save = ServerAction::<FollowMeSave>::new();
    let clear = ServerAction::<FollowMeClear>::new();
    let activate = ServerAction::<FollowMeSetActive>::new();
    let hydrated = use_hydrated();
    let configured = RwSignal::new(data.form.is_some());
    Effect::new(move |_| {
        if matches!(save.value().get(), Some(Ok(()))) {
            configured.set(true);
        }
    });
    Effect::new(move |_| {
        if matches!(clear.value().get(), Some(Ok(()))) {
            configured.set(false);
        }
    });
    let active = RwSignal::new(data.active);
    Effect::new(move |_| {
        if matches!(activate.value().get(), Some(Ok(()))) {
            active.update(|on| *on = !*on);
        }
    });
    let error = Signal::derive(move || {
        save.value()
            .get()
            .and_then(Result::err)
            .or_else(|| activate.value().get().and_then(Result::err))
            .or_else(|| clear.value().get().and_then(Result::err))
    });
    let steps_error = Signal::derive(move || field_error(error.get(), "steps"));
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("steps"))
    };
    let form = data.form.clone().unwrap_or(FollowMeForm {
        initial_ring_s: 15,
        steps: Vec::new(),
        confirm_external: true,
    });
    let choices = StoredValue::new(choices);
    let initial_ring = RwSignal::new(form.initial_ring_s.to_string());
    let confirm = RwSignal::new(form.confirm_external);
    let next = StoredValue::new(form.steps.len());
    let rows = RwSignal::new(
        form.steps
            .iter()
            .enumerate()
            .map(|(id, step)| StepRow {
                id,
                destination: RwSignal::new(step.destination.clone()),
                ring: RwSignal::new(step.ring_s.to_string()),
            })
            .collect::<Vec<_>>(),
    );
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        rows.update(|rows| {
            rows.push(StepRow {
                id,
                destination: RwSignal::new(RuleDestination::new(DestinationType::External, "")),
                ring: RwSignal::new("20".to_string()),
            })
        });
    };
    let payload = move || {
        serde_json::to_string(&FollowMeForm {
            initial_ring_s: initial_ring.get().trim().parse().unwrap_or(0),
            steps: rows.with(|rows| {
                rows.iter()
                    .map(|row| FollowMeStepForm {
                        destination: row.destination.get(),
                        ring_s: row.ring.get().trim().parse().unwrap_or(0),
                    })
                    .collect()
            }),
            confirm_external: confirm.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let saved = move || !save.pending().get() && matches!(save.value().get(), Some(Ok(())));
    let (activate_tenant, activate_number) = (tenant.clone(), number.clone());
    let (clear_tenant, clear_number) = (tenant.clone(), number.clone());
    let alert_tenant = tenant.clone();
    let toggle_active = move || {
        let on = active.get();
        let (tenant, number) = (activate_tenant.clone(), activate_number.clone());
        configured.get().then(move || view! {
            <ActionForm action=activate>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="number" value=number />
                <input type="hidden" name="active" value=(!on).to_string() />
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || activate.pending().get()>
                    {if on { "Disattiva" } else { "Attiva" }}
                </Button>
            </ActionForm>
        })
    };
    let remove_all = move || {
        let (tenant, number) = (clear_tenant.clone(), clear_number.clone());
        configured.get().then(move || view! {
            <ActionForm action=clear>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="number" value=number />
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || clear.pending().get()>
                    "Togli il follow-me"
                </Button>
            </ActionForm>
        })
    };
    view! {
        <div class="flex flex-col gap-4">
            <div class="flex flex-wrap items-center gap-2">
                {move || state_badge(active.get())}
                {toggle_active}
                {remove_all}
            </div>
            <RefusedExitsNotice refused=data.refused.clone() />
            {move || saved().then(|| view! { <SuccessNotice message="Follow-me salvato." /> })}
            {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <ActionForm action=save>
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="number" value=number.clone() />
                <input type="hidden" name="payload" value=initial prop:value=payload />
                <div class="flex flex-col gap-4">
                    <div class=FORM_GRID>
                        <NumberInput id="field-follow-initial" label="Squillo iniziale (secondi)" value=initial_ring min="1" max="120" />
                        <ToggleField id="field-follow-confirm" label="Conferma «premi 1» sui passi esterni" value=confirm
                            description="Evita che la segreteria del cellulare prenda la chiamata." />
                    </div>
                    <For each=move || rows.get() key=|row| row.id let:row>
                        <FollowMeStepRow row=row rows=rows choices=choices />
                    </For>
                    {move || steps_error.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                    <div class="flex flex-wrap gap-2">
                        <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                            <Plus />
                            "Aggiungi passo"
                        </Button>
                        <Button size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || save.pending().get()>
                            "Salva follow-me"
                        </Button>
                    </div>
                </div>
            </ActionForm>
        </div>
    }
    .into_any()
}

#[component]
fn FollowMeStepRow(
    row: StepRow,
    rows: RwSignal<Vec<StepRow>>,
    choices: StoredValue<DestinationChoices>,
) -> impl IntoView {
    let id = row.id;
    let position = move || {
        rows.with(|rows| rows.iter().position(|other| other.id == id))
            .map_or(0, |index| index + 1)
    };
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    let ring_field = move || {
        let kind = row.destination.with(|destination| destination.kind.clone());
        let last =
            kind == DestinationType::Queue.value() || kind == DestinationType::RingGroup.value();
        if last {
            view! { <p class="text-xs text-muted-foreground">"Passo finale: valgono i tempi della coda o del ring group."</p> }.into_any()
        } else {
            view! { <NumberInput id=format!("follow-step-{id}-ring") label="Squillo (secondi)" value=row.ring min="5" max="120" /> }.into_any()
        }
    };
    view! {
        <div class="flex flex-col gap-3 rounded-md border p-3" data-name="FollowMeStep">
            <div class="flex items-center justify-between gap-2">
                <span class="text-sm font-semibold">{move || format!("Passo {}", position())}</span>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                    <Trash2 />
                    "Rimuovi"
                </Button>
            </div>
            <DestinationEditor id=format!("follow-step-{id}") label="Destinazione" context=DestinationContext::FollowMeStep value=row.destination choices=choices />
            {ring_field}
        </div>
    }
}
