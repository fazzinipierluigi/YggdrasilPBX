//! Presenza nella pagina dell'interno (Fase 4, pezzo 6, spec §13): scheda
//! «Presenza» sotto il follow-me con l'interruttore «Non disturbare», la
//! scelta dello stato manuale, il momento e l'origine dell'ultimo cambio e
//! la spiegazione dei codici e del tasto. In sola lettura con
//! `Presence: Lettura`, nascosta senza; si cambia con `Presence:
//! Scrittura`. I testi servono anche alla TUI.

use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::pages::destination::ToggleField;
use crate::pages::manage::{ErrorAlert, Loading, SectionCard, SelectField, use_hydrated};
use crate::server::{
    AccessLevel, PresenceSetDnd, PresenceSetStatus, PresenceView, current_permissions, presence_get,
};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Titolo della scheda.
pub const PRESENCE_TITLE: &str = "Presenza";
/// Spiegazione della scheda.
pub const PRESENCE_DESCRIPTION: &str = "Non disturbare e stato manuale dell'interno. Lo stato è solo informativo: non cambia dove squillano le chiamate.";
/// Interruttore, distintivo dell'elenco e riga della TUI.
pub const DND_LABEL: &str = "Non disturbare";
/// Spiegazione dell'interruttore.
pub const DND_DESCRIPTION: &str = "Le chiamate dirette non squillano e vanno dove andrebbero senza risposta: l'ultimo passo del follow-me, la casella vocale o occupato. Gruppi e code saltano l'interno.";
/// Scelta dello stato manuale e riga della TUI.
pub const STATUS_LABEL: &str = "Stato";
/// Codici dal telefono e tasto.
pub const PRESENCE_CODES: &str = "Dal telefono: *76 inverte, *78 attiva, *79 disattiva. Il tasto «Non disturbare» dei tasti del telefono (codice di servizio) lo inverte e si accende quando è attivo.";
/// Colonna della TUI.
pub const DND_COLUMN: &str = "DND";

/// Stati manuali: valore (serde di `PresenceStatus`) ed etichetta, nell'ordine
/// delle scelte (le stesse del dominio).
pub const PRESENCE_STATUSES: [(&str, &str); 5] = [
    ("available", "Disponibile"),
    ("away", "Assente"),
    ("meeting", "In riunione"),
    ("break", "In pausa"),
    ("out_of_office", "Fuori ufficio"),
];

/// Origini di un cambio del non disturbare: valore (serde di
/// `PresenceSource`) e testo dopo «cambiato» (le stesse del dominio).
pub const PRESENCE_SOURCES: [(&str, &str); 5] = [
    ("phone", "dal telefono"),
    ("api", "dall'API"),
    ("panel", "dal pannello"),
    ("tui", "dalla TUI"),
    ("sync", "riallineamento"),
];

fn label_in(table: &[(&'static str, &'static str)], value: &str) -> String {
    table
        .iter()
        .find(|(candidate, _)| *candidate == value)
        .map_or_else(|| value.to_string(), |(_, label)| (*label).to_string())
}

/// Etichetta dello stato manuale; il valore stesso se sconosciuto.
pub fn status_label(value: &str) -> String {
    label_in(&PRESENCE_STATUSES, value)
}

/// Testo dell'origine; il valore stesso se sconosciuta.
pub fn source_label(value: &str) -> String {
    label_in(&PRESENCE_SOURCES, value)
}

/// «Attivo» o «Non attivo».
pub fn dnd_state_label(dnd: bool) -> &'static str {
    if dnd { "Attivo" } else { "Non attivo" }
}

/// «Cambiato il 2026-12-10 09:15:02 dal telefono»; `None` se mai cambiato.
pub fn dnd_change_label(view: &PresenceView) -> Option<String> {
    let at = view.dnd_changed_at.as_deref()?;
    Some(match view.dnd_source.as_deref() {
        Some(source) => format!("Cambiato il {at} {}", source_label(source)),
        None => format!("Cambiato il {at}"),
    })
}

/// «Cambiato il 2026-12-10 09:00:00»; `None` se mai cambiato.
pub fn status_change_label(view: &PresenceView) -> Option<String> {
    view.status_changed_at
        .as_deref()
        .map(|at| format!("Cambiato il {at}"))
}

/// Distintivo «Non disturbare» accanto a un interno dell'elenco.
#[component]
pub fn DndBadge() -> impl IntoView {
    view! {
        <span data-name="DndBadge">
            <Badge variant=BadgeVariant::Warning>{DND_LABEL}</Badge>
        </span>
    }
}

/// Scheda «Presenza» dell'interno `number`: si legge da sola; niente per una
/// postazione (il servizio risponde `None`).
#[component]
pub fn PresenceCard(tenant: String, number: String) -> impl IntoView {
    let can_write = current_permissions().presence >= AccessLevel::Scrittura;
    let presence = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(|| (), move |_| presence_get(tenant.clone(), number.clone()))
    };
    view! {
        <Suspense fallback=Loading>
            {move || {
                let (tenant, number) = (tenant.clone(), number.clone());
                Suspend::new(async move {
                    let body = match presence.await {
                        Ok(None) => return ().into_any(),
                        Ok(Some(view)) if can_write => {
                            view! { <PresenceEditor data=view tenant=tenant number=number /> }
                                .into_any()
                        }
                        Ok(Some(view)) => view! { <PresenceRead data=view /> }.into_any(),
                        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                    };
                    view! {
                        <div data-name="PresenceCard" id="presenza" class="scroll-mt-16">
                            <SectionCard title=PRESENCE_TITLE description=PRESENCE_DESCRIPTION>
                                <div class="flex flex-col gap-4">
                                    {body}
                                    <p data-name="PresenceCodes" class="text-xs text-muted-foreground">
                                        {PRESENCE_CODES}
                                    </p>
                                </div>
                            </SectionCard>
                        </div>
                    }
                    .into_any()
                })
            }}
        </Suspense>
    }
}

fn dnd_badge(dnd: bool) -> impl IntoView {
    let variant = if dnd {
        BadgeVariant::Warning
    } else {
        BadgeVariant::Secondary
    };
    view! {
        <span data-name="PresenceDndState">
            <Badge variant=variant>{format!("{DND_LABEL}: {}", dnd_state_label(dnd).to_lowercase())}</Badge>
        </span>
    }
}

/// Momento e origine degli ultimi cambi.
fn changes(view: &PresenceView) -> impl IntoView + use<> {
    let dnd = dnd_change_label(view);
    let status = status_change_label(view);
    view! {
        {dnd.map(|text| view! { <p data-name="PresenceDndChange" class="text-xs text-muted-foreground">{format!("{DND_LABEL}: {}", lowercase_first(&text))}</p> })}
        {status.map(|text| view! { <p data-name="PresenceStatusChange" class="text-xs text-muted-foreground">{format!("{STATUS_LABEL}: {}", lowercase_first(&text))}</p> })}
    }
}

fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[component]
fn PresenceRead(data: PresenceView) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-2 text-sm">
            <div>{dnd_badge(data.dnd)}</div>
            <p data-name="PresenceStatus">{format!("{STATUS_LABEL}: {}", status_label(&data.status))}</p>
            {changes(&data)}
        </div>
    }
}

#[component]
fn PresenceEditor(data: PresenceView, tenant: String, number: String) -> impl IntoView {
    let set_dnd = ServerAction::<PresenceSetDnd>::new();
    let set_status = ServerAction::<PresenceSetStatus>::new();
    let hydrated = use_hydrated();
    let selected = data.status.clone();
    // Ultima presenza confermata dal server.
    let current = RwSignal::new(data);
    // Valore dell'interruttore; l'interruttore si ridisegna con quello
    // confermato dopo ogni risposta (`round`).
    let dnd = RwSignal::new(current.with_untracked(|view| view.dnd));
    let round = RwSignal::new(0u32);
    {
        let (tenant, number) = (tenant.clone(), number.clone());
        Effect::new(move |_| {
            let wanted = dnd.get();
            if wanted != current.with_untracked(|view| view.dnd)
                && !set_dnd.pending().get_untracked()
            {
                set_dnd.dispatch(PresenceSetDnd {
                    tenant: tenant.clone(),
                    number: number.clone(),
                    dnd: wanted,
                });
            }
        });
    }
    Effect::new(move |_| {
        match set_dnd.value().get() {
            Some(Ok(view)) => current.set(view),
            Some(Err(_)) => {}
            None => return,
        }
        let confirmed = current.with_untracked(|view| view.dnd);
        if dnd.get_untracked() != confirmed {
            dnd.set(confirmed);
            round.update(|round| *round += 1);
        }
    });
    Effect::new(move |_| {
        if let Some(Ok(view)) = set_status.value().get() {
            current.set(view);
        }
    });
    let error = Signal::derive(move || {
        set_dnd
            .value()
            .get()
            .and_then(Result::err)
            .or_else(|| set_status.value().get().and_then(Result::err))
    });
    let alert_tenant = tenant.clone();
    let options = PRESENCE_STATUSES
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect::<Vec<_>>();
    view! {
        <div class="flex flex-col gap-4">
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <div data-name="PresenceDndToggle">
                {move || {
                    round.get();
                    view! {
                        <ToggleField
                            id="field-presence-dnd"
                            label=DND_LABEL
                            value=dnd
                            description=DND_DESCRIPTION
                        />
                    }
                }}
            </div>
            <ActionForm action=set_status>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="number" value=number />
                <div data-name="PresenceStatusChoice" class="flex flex-wrap items-end gap-2">
                    <div class="min-w-48">
                        <SelectField name="status" label=STATUS_LABEL options=options selected=selected />
                    </div>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="submit"
                        attr:disabled=move || !hydrated.get() || set_status.pending().get()
                    >
                        "Cambia stato"
                    </Button>
                </div>
            </ActionForm>
            {move || current.with(changes)}
        </div>
    }
}
