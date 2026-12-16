//! Telefono nel browser (Fase 4, pezzo 12b, spec §16): la `Card` «Telefono
//! nel browser» di «Il mio telefono» ([`WebPhoneCard`]) e la barra del
//! telefono delle altre pagine del tenant ([`PhoneBar`]).
//!
//! Lo stato viene dal contesto [`WebPhone`] del guscio del tenant; senza
//! contesto (fuori dal guscio) la `Card` mostra quello che il server sa dalla
//! risposta di `ui_webrtc_config`. Solo componenti di rust-ui. I componenti
//! con uno script nascono con la pagina dal server e si nascondono con una
//! classe finché non servono (PF6, Dubbio J6): la «Tastiera» (`Popover`)
//! e i comandi della chiamata. Il `Select` «Microfono» non può: le opzioni
//! esistono solo nel browser. Si ricrea a ogni cambio dell'elenco, con id
//! nuovi, e il suo script si avvia con [`arm_scripts`].

use crate::components::ui::alert::AlertDescription;
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardHeader, CardSize, CardTitle};
use crate::components::ui::field::{Field, FieldLabel};
use crate::components::ui::popover::{Popover, PopoverAlign, PopoverContent, PopoverTrigger};
use crate::components::ui::select::{
    Select, SelectContent, SelectGroup, SelectOption, SelectTrigger,
};
use crate::components::ui::spinner::Spinner;
use crate::components::ui::status::{Status, StatusIndactorVariant};
use crate::cti::{fill, format_duration, other_label};
use crate::pages::manage::{DestructiveAlert, WarningAlert};
use crate::pages::manage::{SectionCard, Toast, link_button_class, use_hydrated};
use crate::pages::{arm_scripts, path_param};
use crate::server::WebPhoneConfigView;
use crate::webphone::{
    self as texts, PhoneError, PhoneState, WebPhone, unavailable_text, use_web_phone,
};
use leptos::leptos_dom::helpers::{
    IntervalHandle, request_animation_frame, set_interval_with_handle,
};
use leptos::prelude::*;
use std::time::Duration;

/// I 12 tasti della tastiera DTMF (§15.5), nell'ordine della griglia.
const KEYS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '*', '0', '#'];

/// Classi della barra del telefono: `Card` piccola fissa in basso a destra.
const BAR_CLASS: &str = "fixed right-4 bottom-4 z-40 w-80 max-w-[calc(100vw-2rem)]";

// ------------------------------------------------------------- funzioni ----

/// Testo di un errore del telefono (§15.6, §15.7, §20). La registrazione
/// rifiutata dopo tutti i tentativi usa il testo del 1008: il telefono si è
/// fermato e la pagina, ricaricata, lo riaccende.
fn error_text(error: &PhoneError) -> &'static str {
    match error {
        PhoneError::MicDenied => texts::MIC_DENIED,
        PhoneError::MicMissing => texts::MIC_MISSING,
        PhoneError::Forbidden => texts::FORBIDDEN,
        PhoneError::Replaced => texts::REPLACED,
        PhoneError::DeviceGone(reason) => unavailable_text(*reason),
        PhoneError::Broken | PhoneError::Failed => texts::BROKEN,
    }
}

/// Un'azione proposta con un errore: etichetta e metodo del telefono.
type ErrorAction = (&'static str, fn(WebPhone));

/// L'azione proposta con l'errore: «Riprova» o «Usa questa finestra».
fn error_action(error: &PhoneError) -> Option<ErrorAction> {
    match error {
        PhoneError::MicDenied | PhoneError::MicMissing | PhoneError::Failed => {
            Some((texts::RETRY, WebPhone::activate))
        }
        PhoneError::Replaced => Some((texts::USE_THIS_WINDOW, WebPhone::take_over)),
        PhoneError::Forbidden | PhoneError::DeviceGone(_) | PhoneError::Broken => None,
    }
}

/// Numero e nome dell'altra parte, come nelle righe della Web CTI.
fn caller(number: &str, name: &str) -> String {
    other_label("external", Some(number), Some(name))
}

/// Durata della chiamata dalla risposta; «—» finché l'orologio non parte.
fn call_duration(state: &PhoneState, now_ms: f64) -> String {
    match state {
        PhoneState::InCall { answered_at_ms, .. } if now_ms > 0.0 => {
            format_duration(Some(((now_ms - answered_at_ms) / 1000.0).floor() as i64))
        }
        _ => format_duration(None),
    }
}

/// Lo stato da mostrare: quello del telefono o, senza contesto, quello che
/// dice la risposta del server.
fn shown_state(phone: Option<WebPhone>, view: &WebPhoneConfigView) -> Signal<PhoneState> {
    match phone {
        Some(phone) => Signal::derive(move || phone.state.get()),
        None => {
            let state = match view {
                WebPhoneConfigView::Unavailable { reason } => PhoneState::Unavailable(*reason),
                WebPhoneConfigView::Ok(_) => PhoneState::Off,
            };
            Signal::stored(state)
        }
    }
}

/// `Date.now()` ogni secondo mentre il telefono è in chiamata (solo nel
/// browser); zero sul server e prima della prima chiamata.
fn use_clock(state: Signal<PhoneState>) -> RwSignal<f64> {
    let now = RwSignal::new(0.0);
    if !cfg!(target_arch = "wasm32") {
        return now;
    }
    let clock: StoredValue<Option<IntervalHandle>, LocalStorage> = StoredValue::new_local(None);
    Effect::new(move |_| {
        let calling = matches!(state.get(), PhoneState::InCall { .. });
        match clock.get_value() {
            None if calling => {
                now.set(js_sys::Date::now());
                if let Ok(handle) = set_interval_with_handle(
                    move || now.set(js_sys::Date::now()),
                    Duration::from_secs(1),
                ) {
                    clock.set_value(Some(handle));
                }
            }
            Some(handle) if !calling => {
                handle.clear();
                clock.set_value(None);
            }
            _ => {}
        }
    });
    on_cleanup(move || {
        if let Some(handle) = clock.try_get_value().flatten() {
            handle.clear();
        }
    });
    now
}

// ---------------------------------------------------------------- «Card» ----

/// «Telefono nel browser» (§16.2), terza `Card` della prima riga di «Il mio
/// telefono». `phone` è la risposta di `ui_webrtc_config` letta con la
/// pagina: passa al contesto con [`WebPhone::set_config`].
#[component]
pub fn WebPhoneCard(
    phone: WebPhoneConfigView,
    /// La «Tastiera» a comparsa fra i comandi; spenta in «Il mio telefono»,
    /// dove i toni li manda il tastierino della pagina.
    #[prop(default = true)]
    keypad: bool,
) -> impl IntoView {
    let ctx = use_web_phone();
    if let Some(ctx) = ctx {
        ctx.set_config(phone.clone());
    }
    let state = shown_state(ctx, &phone);
    let hydrated = use_hydrated();
    let now = use_clock(state);
    let run = move |action: fn(WebPhone)| {
        if let Some(ctx) = ctx {
            action(ctx);
        }
    };
    // «Telefono nel browser attivo.» dopo un'accensione chiesta da qui.
    let announce = StoredValue::new(false);
    if let Some(ctx) = ctx {
        Effect::new(move |_| {
            let state = ctx.state.get();
            if announce.get_value() {
                match state {
                    PhoneState::Ready => {
                        announce.set_value(false);
                        ctx.notify(texts::TOAST_ON);
                    }
                    PhoneState::Connecting => {}
                    _ => announce.set_value(false),
                }
            }
        });
    }
    let activate = move |_| {
        announce.set_value(true);
        run(WebPhone::activate);
    };
    let stop = move |_| {
        if let Some(ctx) = ctx {
            ctx.stop();
            ctx.notify(texts::TOAST_OFF);
        }
    };
    let disabled = move || !hydrated.get();
    let main = move || {
        match state.get() {
        PhoneState::Unavailable(reason) => view! {
            <p class="text-sm text-muted-foreground">{unavailable_text(reason)}</p>
        }
        .into_any(),
        PhoneState::Unsupported => view! {
            <p class="text-sm text-muted-foreground">{texts::UNSUPPORTED_BROWSER}</p>
        }
        .into_any(),
        PhoneState::Off => view! {
            <p class="text-sm text-muted-foreground">{texts::CARD_DESCRIPTION}</p>
            <div data-name="WebPhoneActivate">
                <Button size=ButtonSize::Sm attr:r#type="button" attr:disabled=disabled on:click=activate>
                    {texts::ACTIVATE}
                </Button>
            </div>
        }
        .into_any(),
        PhoneState::Connecting => view! {
            <p class="flex items-center gap-2 text-sm text-muted-foreground">
                <Spinner />
                {texts::CONNECTING}
            </p>
        }
        .into_any(),
        PhoneState::Ready => view! {
            <div class="flex flex-wrap items-center gap-3">
                <Status variant=StatusIndactorVariant::Active class="w-fit">
                    <Badge variant=BadgeVariant::Outline class="px-3 py-1 text-sm">{texts::READY}</Badge>
                </Status>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:disabled=disabled
                    on:click=stop
                >
                    {texts::STOP}
                </Button>
            </div>
        }
        .into_any(),
        PhoneState::Incoming { number, name } => view! {
            <p class="font-medium">{caller(&number, &name)}</p>
            <IncomingButtons phone=ctx hydrated=hydrated />
        }
        .into_any(),
        PhoneState::Outgoing { number } => view! {
            <p class="text-sm">{fill(texts::OUTGOING, &[&number])}</p>
            <HangupButton phone=ctx hydrated=hydrated />
        }
        .into_any(),
        PhoneState::InCall { .. } => view! { <CallLine state=state now=now /> }.into_any(),
        PhoneState::Error(error) => {
            let action = error_action(&error).map(|(label, action)| {
                view! {
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="button"
                        attr:disabled=disabled
                        on:click=move |_| {
                            announce.set_value(true);
                            run(action);
                        }
                    >
                        {label}
                    </Button>
                }
            });
            view! {
                <DestructiveAlert attr:role="alert">
                    <AlertDescription>{error_text(&error)}</AlertDescription>
                </DestructiveAlert>
                {action.map(|action| view! { <div>{action}</div> })}
            }
            .into_any()
        }
    }
    };
    view! {
        <SectionCard title=texts::CARD_TITLE class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="WebPhoneCard">
                {ctx.map(|phone| view! { <PhoneNotices phone=phone hydrated=hydrated /> })}
                {main}
                {ctx.map(|phone| view! { <MicSelect phone=phone /> })}
                <CallControls phone=ctx state=state hydrated=hydrated keypad=keypad />
            </div>
        </SectionCard>
    }
}

/// Avvisi del telefono sopra lo stato: scollegato, suoneria bloccata,
/// specchio (§15.6, §15.2, Ruling 2 del piano).
#[component]
fn PhoneNotices(phone: WebPhone, hydrated: ReadSignal<bool>) -> impl IntoView {
    let retrying = move || {
        phone.retrying.get().then(|| {
            view! {
                <WarningAlert attr:role="status">
                    <AlertDescription>{texts::DISCONNECTED}</AlertDescription>
                </WarningAlert>
            }
        })
    };
    let ringer = move || {
        phone.ringer_blocked.get().then(|| {
            view! {
                <WarningAlert attr:role="status">
                    <AlertDescription>{texts::RINGER_BLOCKED}</AlertDescription>
                </WarningAlert>
            }
        })
    };
    // Dopo un 4409 l'errore dice già che il telefono è passato altrove.
    let mirror = move || {
        (phone.mirror.get() && phone.state.get() != PhoneState::Error(PhoneError::Replaced)).then(
            || {
                view! {
                    <WarningAlert attr:role="status" attr:data-name="WebPhoneMirror">
                        <AlertDescription>{texts::MIRROR}</AlertDescription>
                    </WarningAlert>
                    <div>
                        <Button
                            variant=ButtonVariant::Outline
                            size=ButtonSize::Sm
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get()
                            on:click=move |_| phone.take_over()
                        >
                            {texts::USE_THIS_WINDOW}
                        </Button>
                    </div>
                }
            },
        )
    };
    view! {
        {retrying}
        {ringer}
        {mirror}
    }
}

/// «Microfono» (§15.7): `Select` con le etichette dei dispositivi, solo con
/// il telefono pronto e più di un microfono. Nasce nel client: si ricrea a
/// ogni cambio dell'elenco (id nuovi) e il suo script si avvia qui.
#[component]
fn MicSelect(phone: WebPhone) -> impl IntoView {
    let root = NodeRef::<leptos::html::Div>::new();
    let built = StoredValue::new(0u32);
    Effect::new(move |_| {
        phone.mics.track();
        if let Some(root) = root.get() {
            let root: web_sys::Element = root.into();
            request_animation_frame(move || arm_scripts(&root));
        }
    });
    let select = move || {
        let mics = phone.mics.get();
        if mics.len() < 2 {
            return None;
        }
        built.update_value(|count| *count = count.wrapping_add(1));
        let id = format!("webphone-mic-{}", built.get_value());
        let current = {
            let mics = mics.clone();
            move || {
                let chosen = phone.mic.get();
                mics.iter()
                    .find(|(device, _)| chosen.as_deref() == Some(device.as_str()))
                    .or_else(|| mics.first())
                    .map(|(_, label)| label.clone())
                    .unwrap_or_default()
            }
        };
        // Le opzioni leggono il contesto del `Select`: si creano dentro di lui.
        let options = move || {
            mics.into_iter()
                .map(|(device, label)| {
                    let selected = device.clone();
                    view! {
                        <SelectOption
                            aria_selected=Signal::derive(move || {
                                phone.mic.get().as_deref() == Some(selected.as_str())
                            })
                            on:click=move |_| phone.set_mic(device.clone())
                        >
                            {label}
                        </SelectOption>
                    }
                })
                .collect_view()
        };
        Some(view! {
            <Field class="gap-1.5">
                <FieldLabel html_for=id.clone()>{texts::MICROPHONE}</FieldLabel>
                <Select class="w-full max-w-64">
                    <SelectTrigger id=id>
                        <span class="truncate">{current}</span>
                    </SelectTrigger>
                    <SelectContent class="w-64">
                        <SelectGroup aria_label=texts::MICROPHONE>{options()}</SelectGroup>
                    </SelectContent>
                </Select>
            </Field>
        })
    };
    let class = move || {
        if phone.state.get() == PhoneState::Ready {
            "flex flex-col"
        } else {
            "hidden"
        }
    };
    view! {
        <div node_ref=root class=class data-name="WebPhoneMic">
            {select}
        </div>
    }
}

// ----------------------------------------------------- parti in comune ----

/// «Rispondi» e «Rifiuta» (variante `destructive`) di una chiamata in arrivo.
#[component]
fn IncomingButtons(phone: Option<WebPhone>, hydrated: ReadSignal<bool>) -> impl IntoView {
    view! {
        <div class="flex flex-wrap items-center gap-2">
            <Button
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:disabled=move || !hydrated.get()
                on:click=move |_| {
                    if let Some(phone) = phone {
                        phone.answer();
                    }
                }
            >
                {texts::ANSWER}
            </Button>
            <Button
                variant=ButtonVariant::Destructive
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:disabled=move || !hydrated.get()
                on:click=move |_| {
                    if let Some(phone) = phone {
                        phone.reject();
                    }
                }
            >
                {texts::REJECT}
            </Button>
        </div>
    }
}

/// «Riaggancia» (`BYE` o `CANCEL`).
#[component]
fn HangupButton(phone: Option<WebPhone>, hydrated: ReadSignal<bool>) -> impl IntoView {
    view! {
        <Button
            variant=ButtonVariant::Destructive
            size=ButtonSize::Sm
            class="w-fit"
            attr:r#type="button"
            attr:disabled=move || !hydrated.get()
            on:click=move |_| {
                if let Some(phone) = phone {
                    phone.hangup();
                }
            }
        >
            {texts::HANGUP}
        </Button>
    }
}

/// Numero, durata e, con il muto, il `Badge` «Microfono spento».
#[component]
fn CallLine(state: Signal<PhoneState>, now: RwSignal<f64>) -> impl IntoView {
    let party = move || match state.get() {
        PhoneState::InCall { number, name, .. } => caller(&number, &name),
        _ => String::new(),
    };
    let muted = move || {
        matches!(state.get(), PhoneState::InCall { muted: true, .. })
            .then(|| view! { <Badge variant=BadgeVariant::Warning>{texts::MIC_MUTED}</Badge> })
    };
    view! {
        <div class="flex flex-wrap items-center gap-2">
            <p class="font-medium">{party}</p>
            <span class="font-mono text-sm tabular-nums">{move || call_duration(&state.get(), now.get())}</span>
            {muted}
        </div>
    }
}

/// Comandi della chiamata risposta: «Muto»/«Riattiva microfono», «Tastiera»
/// e «Riaggancia». Resi dal server sempre e nascosti fuori dalla chiamata
/// (PF6): la «Tastiera» è un `Popover` con uno script.
#[component]
fn CallControls(
    phone: Option<WebPhone>,
    state: Signal<PhoneState>,
    hydrated: ReadSignal<bool>,
    /// Con la «Tastiera» a comparsa (la barra del telefono sì).
    #[prop(default = true)]
    keypad: bool,
) -> impl IntoView {
    let muted = move || matches!(state.get(), PhoneState::InCall { muted: true, .. });
    let class = move || {
        if matches!(state.get(), PhoneState::InCall { .. }) {
            "flex flex-wrap items-center gap-2"
        } else {
            "hidden"
        }
    };
    view! {
        <div class=class data-name="WebPhoneControls">
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:disabled=move || !hydrated.get()
                on:click=move |_| {
                    if let Some(phone) = phone {
                        phone.mute(!muted());
                    }
                }
            >
                {move || if muted() { texts::UNMUTE } else { texts::MUTE }}
            </Button>
            {keypad.then(|| view! { <Keypad phone=phone /> })}
            <HangupButton phone=phone hydrated=hydrated />
        </div>
    }
}

/// «Tastiera» (§15.5): `Popover` con i 12 tasti DTMF.
#[component]
fn Keypad(phone: Option<WebPhone>) -> impl IntoView {
    let keys = KEYS
        .iter()
        .map(|key| {
            let key = *key;
            view! {
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    class="w-12 font-mono"
                    attr:r#type="button"
                    attr:data-dtmf=key.to_string()
                    on:click=move |_| {
                        if let Some(phone) = phone {
                            phone.dtmf(key);
                        }
                    }
                >
                    {key.to_string()}
                </Button>
            }
        })
        .collect_view();
    view! {
        <div data-name="WebPhoneKeypad">
            <Popover align=PopoverAlign::Start>
                <PopoverTrigger class="h-8 px-3">{texts::KEYPAD}</PopoverTrigger>
                <PopoverContent class="w-auto min-h-0 p-2">
                    <div class="grid grid-cols-3 gap-1.5">{keys}</div>
                </PopoverContent>
            </Popover>
        </div>
    }
}

// ------------------------------------------------- barra del telefono ----

/// Barra del telefono (§16.3) nel guscio del tenant, per chi ha `WebCti:
/// Scrittura`: `Card` piccola fissa in basso a destra, resa dal server e
/// nascosta finché il browser non squilla o non è in chiamata, e sempre in
/// «Il mio telefono» (lì c'è la `Card`). Mostra anche le notifiche del
/// telefono (esito delle chiamate in uscita, audio, accensione).
#[component]
pub fn PhoneBar() -> impl IntoView {
    let Some(phone) = use_web_phone() else {
        return ().into_any();
    };
    let tenant = path_param("tenant");
    let href = format!("/{tenant}/admin/me/phone");
    let pathname = leptos_router::hooks::use_location().pathname;
    let on_phone_page = {
        let href = href.clone();
        move || pathname.with(|path| path.trim_end_matches('/') == href)
    };
    let hydrated = use_hydrated();
    let state = Signal::derive(move || phone.state.get());
    let now = use_clock(state);
    let class = move || {
        if state.get().busy() && !on_phone_page() {
            BAR_CLASS.to_string()
        } else {
            format!("{BAR_CLASS} hidden")
        }
    };
    let main = move || match state.get() {
        PhoneState::Incoming { number, name } => view! {
            <p class="font-medium">{caller(&number, &name)}</p>
            <IncomingButtons phone=Some(phone) hydrated=hydrated />
        }
        .into_any(),
        PhoneState::Outgoing { number } => view! {
            <p class="text-sm">{fill(texts::OUTGOING, &[&number])}</p>
            <HangupButton phone=Some(phone) hydrated=hydrated />
        }
        .into_any(),
        PhoneState::InCall { .. } => view! { <CallLine state=state now=now /> }.into_any(),
        _ => ().into_any(),
    };
    let notice = move || {
        phone
            .notice
            .get()
            .map(|(_, message)| view! { <Toast message=message /> })
    };
    view! {
        <div class=class data-name="PhoneBar">
            <Card size=CardSize::Sm class="shadow-lg">
                <CardHeader>
                    <CardTitle class="text-xs font-normal text-muted-foreground">
                        {texts::CARD_TITLE}
                    </CardTitle>
                </CardHeader>
                <CardContent class="flex flex-col gap-3">
                    {main}
                    <CallControls phone=Some(phone) state=state hydrated=hydrated />
                    <a href=href rel="external" class=link_button_class(ButtonVariant::Ghost)>
                        {texts::OPEN_PHONE}
                    </a>
                </CardContent>
            </Card>
        </div>
        {notice}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::WebPhoneUnavailable;

    #[test]
    fn every_error_has_closed_text() {
        let errors = [
            PhoneError::MicDenied,
            PhoneError::MicMissing,
            PhoneError::Forbidden,
            PhoneError::Replaced,
            PhoneError::DeviceGone(WebPhoneUnavailable::Network),
            PhoneError::Broken,
            PhoneError::Failed,
        ];
        let texts_ok = [
            texts::MIC_DENIED,
            texts::MIC_MISSING,
            texts::FORBIDDEN,
            texts::REPLACED,
            texts::UNAVAILABLE_NETWORK,
            texts::BROKEN,
            texts::BROKEN,
        ];
        for (error, text) in errors.iter().zip(texts_ok) {
            assert_eq!(error_text(error), text, "{error:?}");
        }
        let actions: Vec<Option<&str>> = errors
            .iter()
            .map(|error| error_action(error).map(|(label, _)| label))
            .collect();
        assert_eq!(
            actions,
            [
                Some(texts::RETRY),
                Some(texts::RETRY),
                None,
                Some(texts::USE_THIS_WINDOW),
                None,
                None,
                Some(texts::RETRY),
            ]
        );
    }

    #[test]
    fn duration_from_answer() {
        let call = PhoneState::InCall {
            number: "201".to_string(),
            name: String::new(),
            answered_at_ms: 1_000.0,
            muted: false,
        };
        assert_eq!(call_duration(&call, 0.0), format_duration(None));
        assert_eq!(call_duration(&call, 66_500.0), "1:05");
        assert_eq!(
            call_duration(&PhoneState::Ready, 66_500.0),
            format_duration(None)
        );
    }
}
