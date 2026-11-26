//! Casella vocale nella pagina dell'interno, dopo il filtro segretaria:
//! attiva o spenta, PIN solo in scrittura («impostato» o «non impostato»,
//! «Togli il PIN»), avviso email, lingua, limiti, stato dei saluti e numero
//! dei messaggi nuovi e vecchi. Sotto, le opzioni dell'interno: quando la
//! chiamata va nella casella (non risponde, occupato, non registrato) e i
//! secondi di squillo prima. Si legge con `Extensions: Lettura`, si
//! modifica con `Extensions: Scrittura`.

use crate::call_apps::{
    SYSTEM_LANGUAGES, VM_RING_RANGE, VOICEMAIL_ASK_PIN_HINT, VOICEMAIL_ATTACH_HINT,
    VOICEMAIL_BOX_DESCRIPTION, VOICEMAIL_BUSY_HINT, VOICEMAIL_DELETE_AFTER_HINT,
    VOICEMAIL_EMAIL_HINT, VOICEMAIL_FALLBACKS_DESCRIPTION, VOICEMAIL_GREETINGS_HINT,
    VOICEMAIL_NO_ANSWER_HINT, VOICEMAIL_PIN_HINT, VOICEMAIL_RING_HINT, VOICEMAIL_UNAVAILABLE_HINT,
    language_label, message_counts_label, voicemail_box_errors,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::field::{FieldDescription, FieldError, FieldLegend, FieldLegendVariant};
use crate::pages::destination::{ChoiceField, NumberInput, TextInput, ToggleField};
use crate::pages::manage::{
    DetailItem, ErrorAlert, FORM_GRID, SectionCard, SuccessNotice, field_error, link_button_class,
    use_hydrated,
};
use crate::server::{
    ManageError, VoicemailBoxClearPin, VoicemailBoxForm, VoicemailBoxSave, VoicemailBoxView,
    VoicemailGreetings,
};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Dati della scheda, letti dalla pagina dell'interno.
#[derive(Debug, Clone)]
pub struct VoicemailBoxData {
    pub view: Result<VoicemailBoxView, ManageError>,
    pub can_write: bool,
    /// L'utente vede l'elenco dei messaggi (`Voicemail: Elenco`).
    pub can_open_messages: bool,
    /// Esito dall'URL dopo il salvataggio.
    pub notice: Option<&'static str>,
}

/// Campi del modulo con l'errore accanto.
const FIELDS: &[&str] = &[
    "pin",
    "email",
    "max_seconds",
    "max_messages",
    "ring_seconds",
];

/// Scheda della casella vocale.
#[component]
pub fn VoicemailBoxCard(data: VoicemailBoxData, tenant: String, number: String) -> impl IntoView {
    let notice = data.notice;
    let body = match data.view {
        Ok(view) => {
            let summary = view! {
                <BoxSummary view=view.clone() tenant=tenant.clone() number=number.clone() can_open=data.can_open_messages />
            };
            let form = if data.can_write {
                view! { <BoxEditor view=view tenant=tenant number=number /> }.into_any()
            } else {
                view! { <BoxRead view=view /> }.into_any()
            };
            view! { {summary}{form} }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
    };
    view! {
        <div data-name="VoicemailBoxCard" id="casella-vocale" class="scroll-mt-16">
            <SectionCard title="Casella vocale" description=VOICEMAIL_BOX_DESCRIPTION>
                <div class="flex flex-col gap-4">
                    {notice.map(|message| view! { <SuccessNotice message=message /> })}
                    {body}
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

fn greetings_text(greetings: VoicemailGreetings) -> String {
    let recorded: Vec<&str> = [
        (greetings.unavailable, "non disponibile"),
        (greetings.busy, "occupato"),
        (greetings.name, "nome"),
    ]
    .into_iter()
    .filter_map(|(present, name)| present.then_some(name))
    .collect();
    if recorded.is_empty() {
        "Nessun saluto registrato: si sente quello di sistema.".to_string()
    } else {
        format!("Registrati: {}.", recorded.join(", "))
    }
}

fn pin_text(set: bool) -> &'static str {
    if set {
        "PIN impostato"
    } else {
        "PIN non impostato"
    }
}

/// Stato, messaggi e saluti.
#[component]
fn BoxSummary(
    view: VoicemailBoxView,
    tenant: String,
    number: String,
    can_open: bool,
) -> impl IntoView {
    let (variant, state) = if view.form.enabled {
        (BadgeVariant::Default, "Attiva")
    } else {
        (BadgeVariant::Secondary, "Spenta")
    };
    let messages = can_open.then(|| {
        view! {
            <a class=link_button_class(ButtonVariant::Outline) href=format!("/{tenant}/admin/voicemail/{number}") rel="external">
                "Apri i messaggi"
            </a>
        }
    });
    view! {
        <div class="flex flex-col gap-2 text-sm" data-name="VoicemailBoxSummary">
            <div class="flex flex-wrap items-center gap-2">
                <Badge variant=variant>{state}</Badge>
                <span class="tabular-nums">{message_counts_label(view.new, view.old)}</span>
                {messages}
            </div>
            <p>
                <span class="font-medium">"Saluti: "</span>
                {greetings_text(view.greetings)}
                " "
                <span class="text-muted-foreground">{VOICEMAIL_GREETINGS_HINT}</span>
            </p>
        </div>
    }
}

#[component]
fn BoxRead(view: VoicemailBoxView) -> impl IntoView {
    let form = view.form;
    let email = if form.email.is_empty() {
        "Nessun avviso".to_string()
    } else {
        form.email.clone()
    };
    let language = if form.language.is_empty() {
        "Quella del tenant".to_string()
    } else {
        language_label(&form.language).to_string()
    };
    let yes_no = |value: bool| if value { "Sì" } else { "No" };
    view! {
        <dl class=FORM_GRID>
            <DetailItem label="PIN">{pin_text(view.pin_set)}</DetailItem>
            <DetailItem label="Avviso email">{email}</DetailItem>
            <DetailItem label="Allega l'audio">{yes_no(form.attach)}</DetailItem>
            <DetailItem label="Cancella dopo l'invio">{yes_no(form.delete_after_email)}</DetailItem>
            <DetailItem label="Lingua dei messaggi">{language}</DetailItem>
            <DetailItem label="Durata massima">{format!("{} secondi", form.max_seconds)}</DetailItem>
            <DetailItem label="Messaggi al massimo">{form.max_messages.to_string()}</DetailItem>
            <DetailItem label="PIN dal proprio telefono">{if form.skip_pin_on_own_phone { "Non chiesto" } else { "Chiesto" }}</DetailItem>
            <DetailItem label="Se non risponde">{yes_no(form.on_no_answer)}</DetailItem>
            <DetailItem label="Se è occupato">{yes_no(form.on_busy)}</DetailItem>
            <DetailItem label="Se non è registrato">{yes_no(form.on_unavailable)}</DetailItem>
            <DetailItem label="Squillo prima della casella">{format!("{} secondi", form.ring_seconds)}</DetailItem>
        </dl>
    }
}

#[component]
fn BoxEditor(view: VoicemailBoxView, tenant: String, number: String) -> impl IntoView {
    let save = ServerAction::<VoicemailBoxSave>::new();
    let clear = ServerAction::<VoicemailBoxClearPin>::new();
    let hydrated = use_hydrated();
    let pin_set = view.pin_set;
    let form = view.form.clone();
    let error = Signal::derive(move || {
        save.value()
            .get()
            .and_then(Result::err)
            .or_else(|| clear.value().get().and_then(Result::err))
    });
    let enabled = RwSignal::new(form.enabled);
    let pin = RwSignal::new(String::new());
    let email = RwSignal::new(form.email.clone());
    let attach = RwSignal::new(form.attach);
    let delete_after = RwSignal::new(form.delete_after_email);
    let language = RwSignal::new(form.language.clone());
    let seconds = RwSignal::new(form.max_seconds.to_string());
    let messages = RwSignal::new(form.max_messages.to_string());
    let ask_pin = RwSignal::new(!form.skip_pin_on_own_phone);
    let on_no_answer = RwSignal::new(form.on_no_answer);
    let on_busy = RwSignal::new(form.on_busy);
    let on_unavailable = RwSignal::new(form.on_unavailable);
    let ring = RwSignal::new(form.ring_seconds.to_string());
    let parse = |value: RwSignal<String>| move || value.get().trim().parse::<u32>().unwrap_or(0);
    let (seconds_n, messages_n, ring_n) = (parse(seconds), parse(messages), parse(ring));
    let errors = move || {
        voicemail_box_errors(
            enabled.get(),
            pin.get().trim(),
            pin_set,
            &email.get(),
            seconds_n(),
            messages_n(),
            ring_n(),
        )
    };
    let at = move |field: &'static str| {
        Signal::derive(move || {
            field_error(error.get(), field).or_else(|| {
                errors()
                    .into_iter()
                    .find(|(name, _)| *name == field)
                    .filter(|_| hydrated.get())
                    .map(|(_, message)| message.to_string())
            })
        })
    };
    let payload = move || {
        serde_json::to_string(&VoicemailBoxForm {
            enabled: enabled.get(),
            pin: pin.get().trim().to_string(),
            email: email.get().trim().to_string(),
            attach: attach.get(),
            delete_after_email: delete_after.get(),
            language: language.get(),
            max_seconds: seconds_n(),
            max_messages: messages_n(),
            skip_pin_on_own_phone: !ask_pin.get(),
            on_no_answer: on_no_answer.get(),
            on_busy: on_busy.get(),
            on_unavailable: on_unavailable.get(),
            ring_seconds: ring_n(),
        })
        .unwrap_or_default()
    };
    // Il PIN non c'è mai nel modulo, nemmeno nel valore iniziale.
    let initial = serde_json::to_string(&VoicemailBoxForm {
        pin: String::new(),
        ..form
    })
    .unwrap_or_default();
    let mut languages = vec![(String::new(), "Quella del tenant".to_string())];
    languages.extend(
        SYSTEM_LANGUAGES
            .iter()
            .map(|(code, name)| ((*code).to_string(), (*name).to_string())),
    );
    let general = move || {
        error.get().filter(|error| {
            error
                .field
                .as_deref()
                .is_none_or(|field| !FIELDS.contains(&field))
        })
    };
    let alert_tenant = tenant.clone();
    let (clear_tenant, clear_number) = (tenant.clone(), number.clone());
    let remove_pin = pin_set.then(move || {
        view! {
            <ActionForm action=clear>
                <input type="hidden" name="tenant" value=clear_tenant />
                <input type="hidden" name="number" value=clear_number />
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="submit"
                    attr:disabled=move || !hydrated.get() || clear.pending().get()>
                    "Togli il PIN"
                </Button>
            </ActionForm>
        }
    });
    let seconds_message = at("max_seconds");
    let messages_message = at("max_messages");
    let ring_message = at("ring_seconds");
    let (ring_min, ring_max) = (VM_RING_RANGE.0.to_string(), VM_RING_RANGE.1.to_string());
    let invalid = Signal::derive(move || !errors().is_empty());
    view! {
        <div class="flex flex-col gap-4">
            {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <div class="flex flex-wrap items-center gap-2 text-sm">
                <span data-name="VoicemailPinState" class="text-muted-foreground">{pin_text(pin_set)}</span>
                {remove_pin}
            </div>
            <ActionForm action=save>
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="number" value=number.clone() />
                <input type="hidden" name="payload" value=initial prop:value=payload />
                <div class="flex flex-col gap-4">
                    <div class=FORM_GRID>
                        <ToggleField id="field-vm-enabled" label="Casella attiva" value=enabled
                            description="Spenta, la casella non riceve messaggi; quelli già lasciati restano." />
                        <TextInput id="field-vm-pin" label="PIN nuovo" value=pin placeholder=if pin_set { "lascia vuoto per tenerlo" } else { "da 4 a 10 cifre" }
                            hint=VOICEMAIL_PIN_HINT message=at("pin") />
                        <TextInput id="field-vm-email" label="Email per l'avviso (facoltativa)" value=email placeholder="anna@example.it"
                            hint=VOICEMAIL_EMAIL_HINT message=at("email") />
                        <ChoiceField id="field-vm-language" label="Lingua dei messaggi" value=language options=languages />
                        <ToggleField id="field-vm-attach" label="Allega l'audio" value=attach description=VOICEMAIL_ATTACH_HINT />
                        <ToggleField id="field-vm-delete" label="Cancella dopo l'invio" value=delete_after description=VOICEMAIL_DELETE_AFTER_HINT />
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-vm-seconds" label="Durata massima (secondi)" value=seconds min="10" max="600" hint="Da 10 a 600." />
                            {move || seconds_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-vm-messages" label="Messaggi al massimo" value=messages min="1" max="1000" hint="Da 1 a 1000." />
                            {move || messages_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                        <ToggleField id="field-vm-ask-pin" label="Chiedi il PIN dal proprio telefono" value=ask_pin description=VOICEMAIL_ASK_PIN_HINT />
                    </div>
                    <fieldset class="flex flex-col gap-3" data-name="VoicemailFallbacks">
                        <FieldLegend variant=FieldLegendVariant::Label class="mb-0">"Quando la chiamata va nella casella"</FieldLegend>
                        <FieldDescription class="text-xs">{VOICEMAIL_FALLBACKS_DESCRIPTION}</FieldDescription>
                        <div class=FORM_GRID>
                            <ToggleField id="field-vm-no-answer" label="Se non risponde" value=on_no_answer description=VOICEMAIL_NO_ANSWER_HINT />
                            <div class="flex flex-col gap-1">
                                <NumberInput id="field-vm-ring" label="Squillo prima della casella (secondi)" value=ring min=ring_min max=ring_max hint=VOICEMAIL_RING_HINT />
                                {move || ring_message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
                            </div>
                            <ToggleField id="field-vm-busy" label="Se è occupato" value=on_busy description=VOICEMAIL_BUSY_HINT />
                            <ToggleField id="field-vm-unavailable" label="Se non è registrato" value=on_unavailable description=VOICEMAIL_UNAVAILABLE_HINT />
                        </div>
                    </fieldset>
                    <div>
                        <Button size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || invalid.get() || save.pending().get()>
                            "Salva casella"
                        </Button>
                    </div>
                </div>
            </ActionForm>
        </div>
    }
    .into_any()
}
