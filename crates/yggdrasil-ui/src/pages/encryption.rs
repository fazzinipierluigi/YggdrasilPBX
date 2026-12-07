//! Scelta della «Cifratura» di un interno o di un trunk (SIP cifrato, Fase 3,
//! pezzo 4): RadioGroup con le «choice card» del registro rust-ui, una per
//! livello con la sua spiegazione. Con il SIP cifrato spento sulla
//! piattaforma le scelte sono disabilitate e una nota lo dice; il valore
//! salvato resta quello inviato.

use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
    FieldSet, FieldTitle, FieldVariant,
};
use crate::components::ui::radio_button::{RadioGroup, RadioGroupItem};
use crate::pages::manage::field_error;
use crate::security::{ENCRYPTION_CHOICES, ENCRYPTION_LABEL, TLS_OFF_NOTE};
use crate::server::ManageError;
use leptos::prelude::*;

/// Campo «Cifratura» del modulo (`name="encryption"`). `trunk_tls` è un
/// segnale con «il trasporto TLS è scelto» per i trunk (con un altro
/// trasporto la cifratura non si sceglie); `None` per gli interni.
#[component]
pub fn EncryptionChoice(
    /// Valore salvato (`nessuna`, `preferita` o `obbligatoria`).
    #[prop(into)]
    value: String,
    /// Il SIP cifrato è acceso sulla piattaforma.
    #[prop(into)]
    tls_available: Signal<bool>,
    #[prop(into)] error: Signal<Option<ManageError>>,
    /// Prefisso degli id (due moduli nella stessa pagina non li ripetono).
    #[prop(default = "encryption")]
    prefix: &'static str,
    /// Solo per i trunk: la cifratura è scelta solo con il trasporto TLS.
    #[prop(optional)]
    needs_transport: Option<Signal<bool>>,
) -> impl IntoView {
    let selected = RwSignal::new(value.clone());
    // Con un trasporto senza TLS la cifratura non si sceglie e viaggia
    // «nessuna»: il valore salvato non deve bloccare il salvataggio.
    let sent_now = move || {
        if needs_transport.is_some_and(|tls| !tls.get()) {
            "nessuna".to_string()
        } else {
            selected.get()
        }
    };
    let sent = sent_now();
    let blocked = move || !tls_available.get() || needs_transport.is_some_and(|tls| !tls.get());
    let cards = move || {
        ENCRYPTION_CHOICES
            .iter()
            .map(|(choice, label, hint)| {
                let id = format!("{prefix}-{choice}");
                view! {
                    <FieldLabel html_for=id.clone()>
                        <Field variant=FieldVariant::Horizontal>
                            <FieldContent>
                                <FieldTitle>{*label}</FieldTitle>
                                <FieldDescription>{*hint}</FieldDescription>
                            </FieldContent>
                            <RadioGroupItem
                                value=*choice
                                id=id
                                disabled=Signal::derive(blocked)
                            />
                        </Field>
                    </FieldLabel>
                }
            })
            .collect_view()
    };
    view! {
        <FieldSet class="w-full md:col-span-2" attr:data-name="EncryptionChoice">
            <FieldLegend variant=FieldLegendVariant::Label>{ENCRYPTION_LABEL}</FieldLegend>
            <RadioGroup value=selected class="grid w-full gap-3 lg:grid-cols-3">
                {cards()}
            </RadioGroup>
            <input type="hidden" name="encryption" value=sent.clone() prop:value=sent_now />
            <p
                data-name="EncryptionOffNote"
                class="text-sm text-muted-foreground"
                class:hidden=move || tls_available.get()
            >
                {TLS_OFF_NOTE}
            </p>
            {move || {
                field_error(error.get(), "encryption")
                    .map(|message| view! { <FieldError>{message}</FieldError> })
            }}
        </FieldSet>
    }
    .into_any()
}
