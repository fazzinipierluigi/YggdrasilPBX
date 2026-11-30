//! Opzione «Registra» di rotte in entrata e in uscita, code, interni e sale
//! (Fase 2, pezzo 6): una scheda che si carica e si salva da sola, con
//! il permesso dell'oggetto (decidere di registrare non dà accesso ai file).
//!
//! Rotte e code: interruttore, avviso e audio dell'avviso. Interni: la regola
//! (nessuna, in entrata, in uscita, tutte) e «Può registrare a richiesta»
//! con la nota sul tasto `*1`. Sale: interruttore e audio detto a chi
//! entra. Finché il tenant non sceglie l'audio dell'avviso, accanto a ogni
//! regola con l'avviso acceso c'è l'avviso del bip.

use crate::components::ui::button::{Button, ButtonVariant};
use crate::pages::destination::{ChoiceField, SoundField, ToggleField};
use crate::pages::manage::{
    DetailItem, ErrorAlert, InfoNotice, Loading, SectionCard, SuccessNotice, use_hydrated,
};
use crate::recordings::{
    ANNOUNCE_BEEP_WARNING, ANNOUNCE_TENANT_DEFAULT, EXTENSION_MODE_HINT, EXTENSION_MODES,
    ON_DEMAND_NOTE, RECORD_HINT, ROOM_RECORD_HINT, ROOM_SOUND_HINT,
};
use crate::server::{
    DestinationChoices, DestinationOption, ManageError, RecordOptionForm, RecordOptionView,
    record_extension_get, record_extension_save, record_queue_get, record_queue_save,
    record_room_get, record_room_save, record_route_get, record_route_save,
};
use leptos::prelude::*;

/// A che cosa si riferisce la scheda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    InboundRoute,
    OutboundRoute,
    Queue,
    Extension,
    Room,
}

impl RecordKind {
    fn description(self) -> &'static str {
        match self {
            Self::InboundRoute => {
                "Le chiamate che entrano da questa rotta si registrano dalla prossima chiamata."
            }
            Self::OutboundRoute => {
                "Le chiamate che escono da questa rotta si registrano dalla prossima chiamata."
            }
            Self::Queue => "Si registra la conversazione con l'operatore, non l'attesa in coda.",
            Self::Extension => {
                "Quali chiamate dell'interno si registrano e se può avviare la registrazione durante la chiamata."
            }
            Self::Room => "Le sale registrate producono un file per ogni apertura.",
        }
    }
}

/// Opzione dell'oggetto dal server.
async fn load(
    kind: RecordKind,
    tenant: String,
    name: String,
) -> Result<RecordOptionView, ManageError> {
    match kind {
        RecordKind::InboundRoute => record_route_get(tenant, "inbound".to_string(), name).await,
        RecordKind::OutboundRoute => record_route_get(tenant, "outbound".to_string(), name).await,
        RecordKind::Queue => record_queue_get(tenant, name).await,
        RecordKind::Extension => record_extension_get(tenant, name).await,
        RecordKind::Room => record_room_get(tenant, name).await,
    }
}

async fn save(
    kind: RecordKind,
    tenant: String,
    name: String,
    payload: String,
) -> Result<(), ManageError> {
    match kind {
        RecordKind::InboundRoute => {
            record_route_save(tenant, "inbound".to_string(), name, payload).await
        }
        RecordKind::OutboundRoute => {
            record_route_save(tenant, "outbound".to_string(), name, payload).await
        }
        RecordKind::Queue => record_queue_save(tenant, name, payload).await,
        RecordKind::Extension => record_extension_save(tenant, name, payload).await,
        RecordKind::Room => record_room_save(tenant, name, payload).await,
    }
}

/// Scheda «Registrazione» dell'oggetto `name` (nome della rotta, numero
/// della coda, dell'interno o della sala). Senza `can_write` mostra solo i
/// valori.
#[component]
pub fn RecordOptionCard(
    kind: RecordKind,
    #[prop(into)] tenant: String,
    #[prop(into)] name: String,
    can_write: bool,
) -> impl IntoView {
    let data = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| load(kind, tenant.clone(), name.clone()))
    };
    view! {
        <div data-name="RecordOption">
            <Transition fallback=Loading>
                {move || {
                    let (tenant, name) = (tenant.clone(), name.clone());
                    data.get()
                        .map(|outcome| match outcome {
                            Ok(view) => {
                                view! {
                                    <RecordOptionBody kind=kind view=view tenant=tenant name=name can_write=can_write />
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        })
                }}
            </Transition>
        </div>
    }
    .into_any()
}

/// L'avviso del bip va mostrato: la regola avvisa e né lei né il tenant
/// hanno scelto un audio. Gli interni avvisano sempre con l'audio del
/// tenant; le sale hanno il loro suono di sistema.
pub fn beep_warning_applies(
    kind: RecordKind,
    enabled: bool,
    announce: bool,
    rule_sound: &str,
    mode: &str,
    tenant_sound_set: bool,
) -> bool {
    if tenant_sound_set {
        return false;
    }
    match kind {
        RecordKind::InboundRoute | RecordKind::OutboundRoute | RecordKind::Queue => {
            enabled && announce && rule_sound.trim().is_empty()
        }
        RecordKind::Extension => mode != "none",
        RecordKind::Room => false,
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "Sì" } else { "No" }
}

fn mode_label(mode: &str) -> String {
    EXTENSION_MODES
        .iter()
        .find(|(value, _)| *value == mode)
        .map_or(mode, |(_, label)| label)
        .to_string()
}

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

#[component]
pub fn RecordOptionBody(
    kind: RecordKind,
    view: RecordOptionView,
    tenant: String,
    name: String,
    can_write: bool,
) -> impl IntoView {
    let RecordOptionView {
        form,
        tenant_sound_set,
        sounds,
    } = view;
    if !can_write {
        return view! { <RecordOptionRead kind=kind form=form tenant_sound_set=tenant_sound_set /> }
            .into_any();
    }
    let enabled = RwSignal::new(form.enabled);
    let announce = RwSignal::new(form.announce);
    let sound = RwSignal::new(form.announce_sound.clone());
    let mode = RwSignal::new(form.mode.clone());
    let on_demand = RwSignal::new(form.on_demand);
    let choices = StoredValue::new(sound_choices(sounds));
    let hydrated = use_hydrated();
    let action = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Action::new(move |payload: &String| {
            let (tenant, name, payload) = (tenant.clone(), name.clone(), payload.clone());
            async move { save(kind, tenant, name, payload).await }
        })
    };
    let payload = move || {
        serde_json::to_string(&RecordOptionForm {
            enabled: enabled.get(),
            announce: announce.get(),
            announce_sound: sound.get(),
            mode: mode.get(),
            on_demand: on_demand.get(),
        })
        .unwrap_or_default()
    };
    let warning = move || {
        beep_warning_applies(
            kind,
            enabled.get(),
            announce.get(),
            &sound.get(),
            &mode.get(),
            tenant_sound_set,
        )
        .then(|| view! { <InfoNotice message=ANNOUNCE_BEEP_WARNING /> })
    };
    let saved = move || !action.pending().get() && matches!(action.value().get(), Some(Ok(())));
    let error = move || action.value().get().and_then(Result::err);
    let alert_tenant = tenant.clone();
    let fields = match kind {
        RecordKind::InboundRoute | RecordKind::OutboundRoute | RecordKind::Queue => view! {
            <ToggleField id="field-record" label="Registra le chiamate" value=enabled description=RECORD_HINT />
            <div class:hidden=move || !enabled.get() class="flex flex-col gap-3">
                <ToggleField
                    id="field-record-announce"
                    label="Avvisa chi viene registrato"
                    value=announce
                    description="Prima di collegare la chiamata parte l'audio dell'avviso, una sola volta anche se più regole valgono."
                />
                <div class:hidden=move || !announce.get()>
                    <SoundField id="field-record-sound" label="Audio dell'avviso" value=sound choices=choices none=ANNOUNCE_TENANT_DEFAULT />
                </div>
            </div>
        }
        .into_any(),
        RecordKind::Extension => view! {
            <ChoiceField
                id="field-record-mode"
                label="Registra le chiamate"
                value=mode
                options=EXTENSION_MODES
                    .iter()
                    .map(|(value, label)| (value.to_string(), label.to_string()))
                    .collect()
                hint=EXTENSION_MODE_HINT
            />
            <ToggleField
                id="field-record-on-demand"
                label="Può registrare a richiesta"
                value=on_demand
                description=ON_DEMAND_NOTE
            />
        }
        .into_any(),
        RecordKind::Room => view! {
            <ToggleField id="field-record" label="Registra la sala" value=enabled description=ROOM_RECORD_HINT />
            <div class:hidden=move || !enabled.get()>
                <SoundField id="field-record-sound" label="Audio dell'avviso" value=sound choices=choices none="Suono di sistema" />
                <p class="mt-1 text-xs text-muted-foreground">{ROOM_SOUND_HINT}</p>
            </div>
        }
        .into_any(),
    };
    view! {
        <SectionCard title="Registrazione" description=kind.description()>
            <div class="flex flex-col gap-3">
                {move || saved().then(|| view! { <SuccessNotice message="Opzioni di registrazione salvate." /> })}
                {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                {fields}
                {warning}
                <div>
                    <Button
                        variant=ButtonVariant::Outline
                        attr:r#type="button"
                        attr:disabled=move || !hydrated.get() || action.pending().get()
                        on:click=move |_| {
                            action.dispatch(payload());
                        }
                    >
                        "Salva registrazione"
                    </Button>
                </div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Valori in sola lettura.
#[component]
fn RecordOptionRead(
    kind: RecordKind,
    form: RecordOptionForm,
    tenant_sound_set: bool,
) -> impl IntoView {
    let warning = beep_warning_applies(
        kind,
        form.enabled,
        form.announce,
        &form.announce_sound,
        &form.mode,
        tenant_sound_set,
    )
    .then(|| view! { <InfoNotice message=ANNOUNCE_BEEP_WARNING /> });
    let sound = if form.announce_sound.is_empty() {
        "Quello del tenant".to_string()
    } else {
        form.announce_sound.clone()
    };
    let items = match kind {
        RecordKind::Extension => view! {
            <DetailItem label="Registra le chiamate">{mode_label(&form.mode)}</DetailItem>
            <DetailItem label="Può registrare a richiesta">{yes_no(form.on_demand)}</DetailItem>
        }
        .into_any(),
        RecordKind::Room => view! {
            <DetailItem label="Registra la sala">{yes_no(form.enabled)}</DetailItem>
            <DetailItem label="Audio dell'avviso">{sound}</DetailItem>
        }
        .into_any(),
        _ => view! {
            <DetailItem label="Registra le chiamate">{yes_no(form.enabled)}</DetailItem>
            <DetailItem label="Avviso">{yes_no(form.announce)}</DetailItem>
            <DetailItem label="Audio dell'avviso">{sound}</DetailItem>
        }
        .into_any(),
    };
    view! {
        <SectionCard title="Registrazione" description=kind.description()>
            <div class="flex flex-col gap-3">
                <dl class="grid gap-3 sm:grid-cols-3">{items}</dl>
                {warning}
            </div>
        </SectionCard>
    }
    .into_any()
}
