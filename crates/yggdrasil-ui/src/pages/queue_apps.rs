//! Coda completa nella sua pagina: musica, annunci, uscite, operatori
//! autorizzati e vista dal vivo con entra, esci e pausa.

use crate::call_apps::DestinationContext;
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::pages::destination::{
    DestinationEditor, NumberInput, SoundField, TextInput, ToggleField,
};
use crate::pages::manage::{
    ErrorAlert, FORM_GRID, Polled, SectionCard, SuccessNotice, field_error, use_hydrated,
};
use crate::server::{
    DestinationChoices, DestinationType, ManageError, QueueAgentAction, QueueAgentRow,
    QueueAppForm, QueueAppSave, QueueLiveView, RuleDestination,
};
use crate::server::{join_members, parse_members};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Stato di un operatore in italiano.
pub fn agent_state_label(agent: &QueueAgentRow) -> &'static str {
    match (agent.logged_in, agent.paused, agent.in_call) {
        (false, _, _) => "Fuori",
        (true, _, true) => "In chiamata",
        (true, true, false) => "In pausa",
        (true, false, false) => "Disponibile",
    }
}

/// Dati della sezione, letti dalla pagina della coda.
#[derive(Clone)]
pub struct QueueAppData {
    pub form: Result<Option<QueueAppForm>, ManageError>,
    /// Scelte del modulo: `Some` solo con `Queues: Scrittura`.
    pub choices: Option<Result<DestinationChoices, ManageError>>,
    pub live: Result<QueueLiveView, ManageError>,
    /// `Queues: Scrittura`, letto dalla pagina.
    pub can_write: bool,
    /// Aggiornamento periodico, creato dalla pagina.
    pub poll: Polled<QueueLiveView>,
}

/// Impostazioni complete e vista dal vivo.
#[component]
pub fn QueueAppSection(data: QueueAppData, tenant: String, number: String) -> impl IntoView {
    let can_write = data.can_write;
    let live = match data.live {
        Ok(initial) => view! { <QueueLiveCard initial=initial live=data.poll tenant=tenant.clone() number=number.clone() can_write=can_write /> }.into_any(),
        Err(error) => view! {
            <div data-name="QueueLive"><ErrorAlert error=error tenant=tenant.clone() /></div>
        }.into_any(),
    };
    let editor = match (data.form, data.choices) {
        (Ok(Some(form)), Some(Ok(choices))) => {
            view! { <QueueAppEditor form=form choices=choices tenant=tenant number=number /> }
                .into_any()
        }
        (Ok(_), None) | (Ok(None), _) => ().into_any(),
        (Err(error), _) | (_, Some(Err(error))) => {
            view! { <ErrorAlert error=error tenant=tenant /> }.into_any()
        }
    };
    view! { {live} {editor} }.into_any()
}

/// Vista dal vivo: si aggiorna come le chiamate attive.
#[component]
fn QueueLiveCard(
    initial: QueueLiveView,
    live: Polled<QueueLiveView>,
    tenant: String,
    number: String,
    can_write: bool,
) -> impl IntoView {
    let act = ServerAction::<QueueAgentAction>::new();
    let error = Signal::derive(move || act.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let body = move || {
        let current = live.last_valid.get().unwrap_or_else(|| initial.clone());
        let waiting = current.waiting;
        let no_agents = current.agents.is_empty();
        let rows = current
            .agents
            .into_iter()
            .map(|agent| {
                let variant = if agent.logged_in && !agent.paused {
                    BadgeVariant::Default
                } else {
                    BadgeVariant::Secondary
                };
                let state = agent_state_label(&agent);
                let shown = agent.extension.clone();
                let QueueAgentRow { extension: agent_number, logged_in, paused, static_member, .. } = agent;
                let actions = can_write.then(|| {
                    let button = |action: &'static str, text: &'static str| {
                        let (tenant, number, extension) = (tenant.clone(), number.clone(), agent_number.clone());
                        view! {
                            <Button
                                variant=ButtonVariant::Outline
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| {
                                    act.dispatch(QueueAgentAction {
                                        tenant: tenant.clone(),
                                        number: number.clone(),
                                        extension: extension.clone(),
                                        action: action.to_string(),
                                    });
                                }
                            >
                                {text}
                            </Button>
                        }
                    };
                    let entry = (!static_member).then(|| {
                        if logged_in { button("logout", "Esci") } else { button("login", "Entra") }
                    });
                    let pause = logged_in.then(|| {
                        if paused { button("resume", "Riprendi") } else { button("pause", "Pausa") }
                    });
                    view! { <span class="flex flex-wrap gap-1">{entry}{pause}</span> }
                });
                view! {
                    <li class="flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-2" data-name="QueueAgent">
                        <span class="flex items-center gap-2">
                            <span class="font-mono text-sm">{shown}</span>
                            <Badge variant=variant>{state}</Badge>
                            {static_member.then(|| view! { <span class="text-xs text-muted-foreground">"fisso"</span> })}
                        </span>
                        {actions}
                    </li>
                }
                .into_any()
            })
            .collect_view();
        let empty = no_agents.then(|| {
            view! { <p class="text-sm text-muted-foreground">"Nessun operatore: aggiungi membri o interni autorizzati."</p> }
        });
        view! {
            <p class="text-sm" data-name="QueueWaiting">{format!("Chiamate in attesa: {waiting}")}</p>
            {empty}
            <ul class="flex flex-col gap-2">{rows}</ul>
        }
        .into_any()
    };
    view! {
        <div data-name="QueueLive">
            <SectionCard title="Operatori dal vivo" description="Stato letto da Asterisk, aggiornato ogni pochi secondi.">
                <div class="flex flex-col gap-3">
                    {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                    {body}
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Un'uscita facoltativa della coda.
#[component]
fn QueueExit(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    enabled: RwSignal<bool>,
    value: RwSignal<RuleDestination>,
    choices: StoredValue<DestinationChoices>,
) -> impl IntoView {
    let toggle_id = format!("{id}-on");
    view! {
        <div class="flex flex-col gap-2 rounded-md border p-3">
            <ToggleField id=toggle_id label=label.clone() value=enabled description="Spenta: si riaggancia o si continua ad attendere." />
            <div class:hidden=move || !enabled.get()>
                <DestinationEditor id=id label=label context=DestinationContext::QueueExit value=value choices=choices />
            </div>
        </div>
    }
}

#[component]
fn QueueAppEditor(
    form: QueueAppForm,
    choices: DestinationChoices,
    tenant: String,
    number: String,
) -> impl IntoView {
    let save = ServerAction::<QueueAppSave>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let saved = move || !save.pending().get() && matches!(save.value().get(), Some(Ok(())));
    let exits_error = Signal::derive(move || field_error(error.get(), "queue_exits"));
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("queue_exits"))
    };
    let extensions: Option<Vec<(String, String)>> = choices.extensions.as_ref().map(|list| {
        list.iter()
            .map(|option| (option.number.clone(), option.label()))
            .collect()
    });
    let choices = StoredValue::new(choices);
    let moh = RwSignal::new(form.moh_sounds.first().cloned().unwrap_or_default());
    let extra_moh = form.moh_sounds.iter().skip(1).cloned().collect::<Vec<_>>();
    let moh_random = RwSignal::new(form.moh_random);
    let join = RwSignal::new(form.join_sound.clone());
    let every = RwSignal::new(form.announce_every_s.to_string());
    let position = RwSignal::new(form.announce_position);
    let holdtime = RwSignal::new(form.announce_holdtime);
    let periodic = RwSignal::new(form.periodic_sound.clone());
    let max_wait = RwSignal::new(form.max_wait_s.clone());
    let max_len = RwSignal::new(form.max_len.clone());
    let exit = |value: &Option<RuleDestination>| {
        (
            RwSignal::new(value.is_some()),
            RwSignal::new(
                value
                    .clone()
                    .unwrap_or_else(|| RuleDestination::new(DestinationType::Hangup, "")),
            ),
        )
    };
    let (timeout_on, timeout) = exit(&form.on_timeout);
    let (full_on, full) = exit(&form.on_full);
    let (none_on, none) = exit(&form.on_no_agents);
    let ring = RwSignal::new(form.agent_ring_s.to_string());
    let retry = RwSignal::new(form.retry_s.to_string());
    let wrapup = RwSignal::new(form.wrapup_s.to_string());
    let agents = RwSignal::new(form.dynamic_agents.clone());
    let payload = move || {
        let mut moh_sounds: Vec<String> = Vec::new();
        if !moh.with(String::is_empty) {
            moh_sounds.push(moh.get());
            moh_sounds.extend(extra_moh.iter().cloned());
        }
        serde_json::to_string(&QueueAppForm {
            moh_sounds,
            moh_random: moh_random.get(),
            join_sound: join.get(),
            announce_every_s: every.get().trim().parse().unwrap_or(0),
            announce_position: position.get(),
            announce_holdtime: holdtime.get(),
            periodic_sound: periodic.get(),
            max_wait_s: max_wait.get(),
            on_timeout: timeout_on.get().then(|| timeout.get()),
            max_len: max_len.get(),
            on_full: full_on.get().then(|| full.get()),
            on_no_agents: none_on.get().then(|| none.get()),
            agent_ring_s: ring.get().trim().parse().unwrap_or(0),
            retry_s: retry.get().trim().parse().unwrap_or(0),
            wrapup_s: wrapup.get().trim().parse().unwrap_or(0),
            dynamic_agents: agents.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let alert_tenant = tenant.clone();
    let agent_view = move |extensions: Vec<(String, String)>| {
        extensions
        .into_iter()
        .map(|(value, text)| {
            let checked = value.clone();
            let toggled = value.clone();
            let id = format!("queue-agent-{value}");
            let label_id = id.clone();
            let aria = text.clone();
            view! {
                <li>
                    <label for=label_id class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-accent">
                        <Checkbox
                            attr:id=id
                            aria_label=aria
                            checked=Signal::derive(move || agents.with(|list| list.contains(&checked)))
                            on_checked_change=Callback::new(move |on: bool| {
                                agents.update(|list| {
                                    list.retain(|agent| *agent != toggled);
                                    if on {
                                        list.push(toggled.clone());
                                    }
                                });
                            })
                        />
                        <span class="truncate text-sm">{text}</span>
                    </label>
                </li>
            }
        })
        .collect_view();
    };
    let agent_field = match extensions {
        Some(list) => {
            view! { <ul class="grid max-h-64 overflow-auto sm:grid-cols-2 xl:grid-cols-3" data-name="QueueDynamicAgents">{agent_view(list)}</ul> }
                .into_any()
        }
        None => {
            let text = RwSignal::new(join_members(&agents.get_untracked()));
            Effect::new(move |_| agents.set(parse_members(&text.get())));
            view! {
                <TextInput
                    id="field-dynamic-agents"
                    label="Interni autorizzati"
                    value=text
                    placeholder="101,102"
                    hint="Non hai accesso all'elenco degli interni: scrivi i numeri separati da virgole."
                />
            }
                .into_any()
        }
    };
    view! {
        <ActionForm action=save>
            <input type="hidden" name="tenant" value=tenant />
            <input type="hidden" name="number" value=number />
            <input type="hidden" name="payload" value=initial prop:value=payload />
            <div class="flex flex-col gap-3" data-name="QueueSettings">
                {move || saved().then(|| view! { <SuccessNotice message="Impostazioni della coda salvate." /> })}
                {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <SectionCard title="Musica e annunci">
                    <div class=FORM_GRID>
                        <SoundField id="field-moh" label="Musica d'attesa" value=moh choices=choices none="Musica d'attesa di sistema" />
                        <ToggleField id="field-moh-random" label="Ordine casuale" value=moh_random description="Vale con più audio della libreria." />
                        <SoundField id="field-join" label="Messaggio d'ingresso" value=join choices=choices none="Nessuno" />
                        <SoundField id="field-periodic" label="Messaggio periodico" value=periodic choices=choices none="Nessuno" />
                        <NumberInput id="field-every" label="Annuncio ogni (secondi)" value=every min="0" hint="0 = spenti." />
                        <div class="flex flex-col gap-3">
                            <ToggleField id="field-position" label="Annuncia la posizione" value=position description="Con i suoni di sistema." />
                            <ToggleField id="field-holdtime" label="Annuncia l'attesa stimata" value=holdtime description="Con i suoni di sistema." />
                        </div>
                    </div>
                </SectionCard>
                <SectionCard title="Tempi degli operatori">
                    <div class="grid gap-4 md:grid-cols-3">
                        <NumberInput id="field-agent-ring" label="Squillo (secondi)" value=ring min="1" />
                        <NumberInput id="field-retry" label="Pausa fra i tentativi" value=retry min="0" />
                        <NumberInput id="field-wrapup" label="Riordino dopo la chiamata" value=wrapup min="0" />
                    </div>
                </SectionCard>
                <SectionCard title="Operatori autorizzati" description="Possono entrare e uscire con *45 o dal pannello.">
                    {agent_field}
                </SectionCard>
                <div data-name="QueueExits">
                    <SectionCard title="Uscite" description="Una coda non esce direttamente verso un numero esterno: per farlo usa un ring group con un membro esterno.">
                        <div class="flex flex-col gap-3">
                            <div class=FORM_GRID>
                                <NumberInput id="field-max-wait" label="Attesa massima (secondi)" value=max_wait min="1" hint="Vuoto: senza limite." />
                                <NumberInput id="field-max-len" label="Chiamate in attesa al massimo" value=max_len min="1" hint="Vuoto: senza limite." />
                            </div>
                            <QueueExit id="field-on-timeout" label="A tempo scaduto" enabled=timeout_on value=timeout choices=choices />
                            <QueueExit id="field-on-full" label="A coda piena" enabled=full_on value=full choices=choices />
                            <QueueExit id="field-on-none" label="Nessun operatore disponibile" enabled=none_on value=none choices=choices />
                            {move || exits_error.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                    </SectionCard>
                </div>
                <div>
                    <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || save.pending().get()>
                        "Salva impostazioni"
                    </Button>
                </div>
            </div>
        </ActionForm>
    }
    .into_any()
}
