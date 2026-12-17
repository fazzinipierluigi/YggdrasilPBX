//! Editor unico della destinazione (tipo + elemento, priorità per la coda),
//! riusato in rotte, regole orarie, IVR, ring group, code e follow-me; la
//! classe per le uscite esterne e l'avviso delle uscite rifiutate.

use crate::call_apps::{
    DESTINATION_FOREIGN_HINT, DESTINATION_NO_ITEMS, DESTINATION_NO_LIST, DestinationContext,
    EXTERNAL_CLASS_HINT, GREETING_KEPT, SOUND_NO_LIST, VOICEMAIL_GREETINGS, destination_kinds,
    greeting_label, refused_exit_text,
};
use crate::components::ui::alert::AlertTitle;
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldVariant,
};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::switch::Switch;
use crate::pages::manage::WarningAlert;
use crate::server::{
    DestinationChoices, DestinationOption, DestinationType, EXTERNAL_CLASS_REQUIRED, RefusedExit,
    RuleDestination,
};
use leptos::prelude::*;

/// Elenco del tipo `kind`; `None` se l'utente non vede il modulo.
fn options_of(
    choices: &DestinationChoices,
    kind: DestinationType,
) -> Option<Vec<DestinationOption>> {
    match kind {
        DestinationType::Extension => choices.extensions.clone(),
        DestinationType::Queue => choices.queues.clone(),
        DestinationType::Ivr => choices.ivrs.clone(),
        DestinationType::RingGroup => choices.ring_groups.clone(),
        DestinationType::Sound => choices.sounds.clone(),
        DestinationType::Voicemail => choices.voicemail.clone(),
        DestinationType::Conference => choices.conferences.clone(),
        DestinationType::Actuator => choices.actuators.clone(),
        // L'elenco arriva col Task 6 del piano: fino ad allora il nome si
        // scrive.
        DestinationType::DynamicRoute => None,
        DestinationType::Hangup
        | DestinationType::External
        | DestinationType::VoicemailMain
        | DestinationType::Unsupported => Some(Vec::new()),
    }
}

/// Scelte `(valore, etichetta)`; il valore attuale resta fra le scelte,
/// segnato se non esiste più.
fn labelled(options: &[DestinationOption], current: &str) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = options
        .iter()
        .map(|option| (option.number.clone(), option.label()))
        .collect();
    if !current.is_empty() && !options.iter().any(|option| option.number == current) {
        list.insert(0, (current.to_string(), format!("{current} (non esiste)")));
    }
    list
}

/// Il tipo ha bisogno di un elemento o di un numero.
fn needs_target(kind: DestinationType) -> bool {
    !matches!(
        kind,
        DestinationType::Hangup | DestinationType::VoicemailMain | DestinationType::Unsupported
    )
}

/// Editor di una destinazione. Un tipo che in questo punto non si può
/// scegliere (o che il pannello non conosce) è mostrato com'è e non si
/// riscrive finché l'utente non ne sceglie un altro.
#[component]
pub fn DestinationEditor(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    context: DestinationContext,
    value: RwSignal<RuleDestination>,
    choices: StoredValue<DestinationChoices>,
    /// Errore del server su questa destinazione.
    #[prop(optional, into)]
    message: Signal<Option<String>>,
    /// L'elemento non ha la classe per le uscite esterne.
    #[prop(optional, into)]
    class_missing: Signal<bool>,
    /// Il modulo non salva il saluto della casella (rotte in entrata): al
    /// posto della scelta, l'avviso che resta quello salvato.
    #[prop(optional)]
    keeps_greeting: bool,
) -> impl IntoView {
    let kinds = destination_kinds(context);
    let current_kind = value.with_untracked(|destination| destination.kind.clone());
    let foreign = !kinds
        .iter()
        .any(|kind| kind.value() == current_kind.as_str());
    let mut kind_options: Vec<(String, String)> = kinds
        .iter()
        .map(|kind| (kind.value().to_string(), kind.label().to_string()))
        .collect();
    if foreign {
        let text = DestinationType::from_value(&current_kind).map_or_else(
            || DestinationType::Unsupported.label().to_string(),
            |kind| format!("{} (qui non ammesso)", kind.label()),
        );
        kind_options.insert(0, (current_kind.clone(), text));
    }
    let kind_value = RwSignal::new(current_kind.clone());
    let type_id = format!("{id}-type");
    let target_id = format!("{id}-target");
    let kind_items = kind_options
        .into_iter()
        .map(|(option, text)| {
            let selected = option == current_kind;
            view! { <option value=option selected=selected>{text}</option> }
        })
        .collect_view();
    let change_kind = Callback::new(move |event: leptos::ev::Event| {
        let chosen = event_target_value(&event);
        kind_value.set(chosen.clone());
        let first = DestinationType::from_value(&chosen)
            .and_then(|kind| choices.with_value(|choices| options_of(choices, kind)))
            .and_then(|options| options.first().map(|option| option.number.clone()))
            .unwrap_or_default();
        let greeting = (chosen == DestinationType::Voicemail.value())
            .then(|| VOICEMAIL_GREETINGS[0].to_string());
        value.set(RuleDestination {
            kind: chosen,
            number: first,
            priority: None,
            greeting,
        });
    });
    let kind_now = Memo::new(move |_| value.with(|destination| destination.kind.clone()));
    let target = {
        move || {
            let kind = DestinationType::from_value(&kind_now.get())?;
            if !needs_target(kind) {
                return None;
            }
            let id = target_id.clone();
            let current = value.with_untracked(|destination| destination.number.clone());
            let set = move |number: String| value.update(|destination| destination.number = number);
            let list = choices.with_value(|choices| options_of(choices, kind));
            Some(match list.filter(|_| kind != DestinationType::External) {
                Some(options) if !options.is_empty() || !current.is_empty() => {
                    let shown = RwSignal::new(current.clone());
                    let items = labelled(&options, &current)
                        .into_iter()
                        .map(|(option, text)| {
                            let selected = option == current;
                            view! { <option value=option selected=selected>{text}</option> }
                        })
                        .collect_view();
                    let change = Callback::new(move |event: leptos::ev::Event| {
                        let chosen = event_target_value(&event);
                        shown.set(chosen.clone());
                        set(chosen);
                    });
                    view! {
                        <Field class="gap-1.5">
                            <FieldLabel html_for=id.clone()>{kind.label()}</FieldLabel>
                            <SelectNative id=id value=shown.read_only() on_change=change>
                                {items}
                            </SelectNative>
                        </Field>
                    }
                    .into_any()
                }
                Some(_) => view! {
                    <Field class="gap-1.5">
                        <FieldLabel>{kind.label()}</FieldLabel>
                        <p class="flex min-h-9 items-center text-sm text-muted-foreground">
                            {DESTINATION_NO_ITEMS}
                        </p>
                    </Field>
                }
                .into_any(),
                None => {
                    let text = RwSignal::new(current);
                    Effect::new(move |_| set(text.get()));
                    let (title, placeholder) = if kind == DestinationType::External {
                        ("Numero esterno", "0212345678")
                    } else {
                        ("Nome o numero", "")
                    };
                    view! {
                        <Field class="gap-1.5">
                            <FieldLabel html_for=id.clone()>{title}</FieldLabel>
                            <Input id=id r#type=InputType::Tel autocomplete="off" placeholder=placeholder bind_value=text />
                            {(kind != DestinationType::External).then(|| view! {
                                <FieldDescription class="text-xs">{DESTINATION_NO_LIST}</FieldDescription>
                            })}
                        </Field>
                    }
                    .into_any()
                }
            })
        }
    };
    let priority_id = format!("{id}-priority");
    let priority = move || {
        let id = priority_id.clone();
        (kind_now.get() == DestinationType::Queue.value()).then(move || {
            let text = RwSignal::new(
                value
                    .with_untracked(|destination| destination.priority)
                    .map(|priority| priority.to_string())
                    .unwrap_or_default(),
            );
            Effect::new(move |_| {
                let parsed = text.get().trim().parse::<u8>().ok();
                value.update(|destination| destination.priority = parsed);
            });
            view! {
                <Field class="gap-1.5">
                    <FieldLabel html_for=id.clone()>"Priorità in coda (0-10)"</FieldLabel>
                    <Input id=id r#type=InputType::Number min="0" max="10" placeholder="0" bind_value=text />
                </Field>
            }
        })
    };
    let greeting_id = format!("{id}-greeting");
    let greeting = move || {
        let id = greeting_id.clone();
        (kind_now.get() == DestinationType::Voicemail.value()).then(move || {
            if keeps_greeting {
                return view! {
                    <FieldDescription class="pt-6 text-xs" attr:data-name="GreetingKept">
                        {GREETING_KEPT}
                    </FieldDescription>
                }
                .into_any();
            }
            let current = value
                .with_untracked(|destination| destination.greeting.clone())
                .unwrap_or_else(|| VOICEMAIL_GREETINGS[0].to_string());
            let shown = RwSignal::new(current.clone());
            let items = VOICEMAIL_GREETINGS
                .iter()
                .map(|option| {
                    let selected = *option == current;
                    view! { <option value=*option selected=selected>{greeting_label(option)}</option> }
                })
                .collect_view();
            let change = Callback::new(move |event: leptos::ev::Event| {
                let chosen = event_target_value(&event);
                shown.set(chosen.clone());
                value.update(|destination| destination.greeting = Some(chosen));
            });
            view! {
                <Field class="gap-1.5">
                    <FieldLabel html_for=id.clone()>"Saluto"</FieldLabel>
                    <SelectNative id=id value=shown.read_only() on_change=change>
                        {items}
                    </SelectNative>
                </Field>
            }
            .into_any()
        })
    };
    let warning = move || {
        (class_missing.get() && kind_now.get() == DestinationType::External.value()).then(|| {
            view! { <FieldError>{EXTERNAL_CLASS_REQUIRED}</FieldError> }
        })
    };
    view! {
        <fieldset class="flex min-w-0 flex-col gap-2" data-name="DestinationEditor" data-kind=move || kind_now.get()>
            <span class="text-sm font-medium">{label}</span>
            <div class="grid gap-3 sm:grid-cols-[11rem_minmax(0,1fr)_9rem]">
                <Field class="gap-1.5">
                    <FieldLabel html_for=type_id.clone()>"Tipo"</FieldLabel>
                    <SelectNative id=type_id value=kind_value.read_only() on_change=change_kind>
                        {kind_items}
                    </SelectNative>
                </Field>
                <div class="min-w-0">{target}</div>
                <div>{priority}{greeting}</div>
            </div>
            {foreign.then(|| view! {
                <FieldDescription class="text-xs" attr:data-name="DestinationForeign">
                    {DESTINATION_FOREIGN_HINT}
                </FieldDescription>
            })}
            {warning}
            {move || message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
        </fieldset>
    }
    .into_any()
}

/// Classe per le uscite esterne: obbligatoria con un'uscita esterna, senza
/// valore predefinito.
#[component]
pub fn ExternalClassField(
    value: RwSignal<String>,
    classes: Vec<String>,
    /// L'elemento ha un'uscita esterna.
    #[prop(into)]
    needed: Signal<bool>,
    #[prop(optional, into)] message: Signal<Option<String>>,
) -> impl IntoView {
    let current = value.get_untracked();
    let mut list = vec![(String::new(), "Scegli una classe".to_string())];
    list.extend(classes.iter().map(|class| (class.clone(), class.clone())));
    if !current.is_empty() && !classes.contains(&current) {
        list.push((current.clone(), format!("{current} (non esiste)")));
    }
    let items = list
        .into_iter()
        .map(|(option, text)| {
            let selected = option == current;
            view! { <option value=option selected=selected>{text}</option> }
        })
        .collect_view();
    let shown = RwSignal::new(current);
    let change = Callback::new(move |event: leptos::ev::Event| {
        let chosen = event_target_value(&event);
        shown.set(chosen.clone());
        value.set(chosen);
    });
    let missing = move || needed.get() && value.with(String::is_empty);
    view! {
        <Field class="gap-2" attr:data-name="ExternalClassField" attr:data-invalid=move || if missing() { "true" } else { "false" }>
            <FieldLabel html_for="field-external_class">
                "Classe per le uscite esterne"
                {move || (!needed.get()).then(|| view! { <span class="font-normal text-muted-foreground">"(facoltativa)"</span> })}
            </FieldLabel>
            <SelectNative id="field-external_class" value=shown.read_only() on_change=change>
                {items}
            </SelectNative>
            <FieldDescription class="text-xs">
                {EXTERNAL_CLASS_HINT}
            </FieldDescription>
            {move || missing().then(|| view! { <FieldError>{EXTERNAL_CLASS_REQUIRED}</FieldError> })}
            {move || message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Avviso delle uscite esterne che verrebbero rifiutate (Ruling 7), passo
/// per passo.
#[component]
pub fn RefusedExitsNotice(refused: Vec<RefusedExit>) -> impl IntoView {
    (!refused.is_empty()).then(|| {
        let items = refused
            .iter()
            .map(|exit| view! { <li>{refused_exit_text(exit)}</li> })
            .collect_view();
        view! {
            <div data-name="RefusedExits">
                <WarningAlert attr:role="alert">
                    <AlertTitle>"Uscite esterne che verranno rifiutate"</AlertTitle>
                    <ul class="col-start-2 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
                </WarningAlert>
            </div>
        }
    })
}

/// Numero in un modulo a segnali.
#[component]
pub fn NumberInput(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(optional, into)] hint: Option<String>,
    #[prop(optional, into)] min: Option<String>,
    #[prop(optional, into)] max: Option<String>,
) -> impl IntoView {
    view! {
        <Field class="gap-2">
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Input id=id r#type=InputType::Number min=min.unwrap_or_default() max=max.unwrap_or_default() bind_value=value />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
        </Field>
    }
}

/// Testo in un modulo a segnali, con l'errore del campo.
#[component]
pub fn TextInput(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(optional, into)] hint: Option<String>,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional)] readonly: bool,
    #[prop(optional, into)] message: Signal<Option<String>>,
) -> impl IntoView {
    view! {
        <Field class="gap-2">
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Input id=id autocomplete="off" readonly=readonly placeholder=placeholder.unwrap_or_default() bind_value=value />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
        </Field>
    }
}

/// Scelta fra valori `(valore, etichetta)` in un modulo a segnali.
#[component]
pub fn ChoiceField(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    value: RwSignal<String>,
    options: Vec<(String, String)>,
    #[prop(optional, into)] hint: Option<String>,
    #[prop(optional, into)] message: Signal<Option<String>>,
) -> impl IntoView {
    let current = value.get_untracked();
    let mut options = options;
    if !options.iter().any(|(option, _)| *option == current) {
        let text = if current.is_empty() {
            "Scegli".to_string()
        } else {
            format!("{current} (non esiste)")
        };
        options.insert(0, (current.clone(), text));
    }
    let items = options
        .into_iter()
        .map(|(option, text)| {
            let selected = option == current;
            view! { <option value=option selected=selected>{text}</option> }
        })
        .collect_view();
    let change =
        Callback::new(move |event: leptos::ev::Event| value.set(event_target_value(&event)));
    view! {
        <Field class="gap-2">
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <SelectNative id=id value=value.read_only() on_change=change>
                {items}
            </SelectNative>
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
        </Field>
    }
}

/// Interruttore in un modulo a segnali (nessun campo del modulo).
#[component]
pub fn ToggleField(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    #[prop(into)] description: String,
    value: RwSignal<bool>,
) -> impl IntoView {
    let checked = value.get_untracked();
    let aria = label.clone();
    view! {
        <Field variant=FieldVariant::Horizontal class="items-start gap-3">
            <span class="flex pt-0.5" on:click=move |_| value.update(|on| *on = !*on)>
                <Switch id=id.clone() checked=checked aria_label=aria />
            </span>
            <FieldContent>
                <FieldLabel html_for=id>{label}</FieldLabel>
                <FieldDescription class="text-xs">{description}</FieldDescription>
            </FieldContent>
        </Field>
    }
}

/// Un audio della libreria: dall'elenco o, senza `Sounds: Elenco`, scritto
/// a mano (senza elenco non si può dire che un nome non esiste).
#[component]
pub fn SoundField(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    value: RwSignal<String>,
    choices: StoredValue<DestinationChoices>,
    /// Etichetta del valore vuoto.
    #[prop(optional)]
    none: Option<&'static str>,
    #[prop(optional, into)] message: Signal<Option<String>>,
) -> impl IntoView {
    if choices.with_value(|choices| choices.sounds.is_none()) {
        return view! {
            <TextInput
                id=id
                label=label
                value=value
                hint=SOUND_NO_LIST
                message=message
            />
        }
        .into_any();
    }
    let options = choices.with_value(|choices| sound_options(choices, none));
    view! { <ChoiceField id=id label=label value=value options=options message=message /> }
        .into_any()
}

/// Scelte di un audio della libreria; `none`: l'etichetta del valore vuoto.
pub fn sound_options(choices: &DestinationChoices, none: Option<&str>) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = none
        .map(|text| (String::new(), text.to_string()))
        .into_iter()
        .collect();
    list.extend(
        choices
            .sounds
            .iter()
            .flatten()
            .map(|option| (option.number.clone(), option.label())),
    );
    list
}

/// Chi usa l'elemento, già in italiano.
#[component]
pub fn UsedByList(names: Vec<String>) -> impl IntoView {
    (!names.is_empty()).then(|| {
        let items = names
            .into_iter()
            .map(|name| view! { <li>{name}</li> })
            .collect_view();
        view! {
            <div data-name="UsedBy" class="flex flex-col gap-1 text-sm">
                <span class="font-medium">"Usato da"</span>
                <ul class="flex list-disc flex-col gap-0.5 pl-5 text-muted-foreground">{items}</ul>
            </div>
        }
    })
}
