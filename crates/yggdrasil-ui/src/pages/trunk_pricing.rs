//! Listino e limite di chiamate contemporanee nella pagina di un trunk
//! (spec, decisione 4): si vedono con `Trunks: Lettura` e si modificano con
//! `Trunks: Scrittura`. Gli importi si scrivono in unità della valuta con
//! fino a quattro decimali e si salvano in decimillesimi
//! ([`crate::routing::parse_amount`]).

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::pages::manage::{
    DetailItem, ErrorAlert, NoScriptNotice, SectionCard, TextField, field_error, use_hydrated,
};
use crate::routing::{format_amount, parse_amount, parse_max_channels, to_json};
use crate::server::{TariffLine, TrunkLimitSet, TrunkPricingView, TrunkTariffSet};
use icons::{Plus, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;

pub const TARIFF_DESCRIPTION: &str = "Costo delle chiamate per prefisso del numero come esce verso il trunk: vale la riga col prefisso più lungo. Serve alla strategia «per costo» delle rotte; un numero senza riga costa 0.";
pub const LIMIT_DESCRIPTION: &str = "Quante chiamate contemporanee, in entrata e in uscita insieme, può portare il trunk. Raggiunto il limite, le chiamate in uscita passano al trunk successivo del gruppo e quelle in entrata sono rifiutate come occupato.";
pub const LIMIT_HINT: &str = "Da 1 a 1000; vuoto per nessun limite.";

/// Una riga del listino nell'editor.
#[derive(Clone, Copy)]
struct LineRow {
    id: usize,
    prefix: RwSignal<String>,
    per_minute: RwSignal<String>,
    setup: RwSignal<String>,
}

impl LineRow {
    fn new(id: usize, line: &TariffLine) -> Self {
        Self {
            id,
            prefix: RwSignal::new(line.prefix.clone()),
            per_minute: RwSignal::new(format_amount(line.per_minute)),
            setup: RwSignal::new(format_amount(line.setup)),
        }
    }
}

/// Messaggio del prefisso di una riga.
const INVALID_PREFIX: &str = "Prefisso non valido: solo cifre, diverso da quelli delle altre righe";

/// Le righe del listino scritte, o il primo messaggio d'errore.
fn parse_lines(rows: &[LineRow]) -> Result<Vec<TariffLine>, &'static str> {
    let mut lines: Vec<TariffLine> = Vec::with_capacity(rows.len());
    for row in rows {
        let prefix = row.prefix.get().trim().to_string();
        if prefix.is_empty()
            || !prefix.chars().all(|c| c.is_ascii_digit())
            || lines.iter().any(|line| line.prefix == prefix)
        {
            return Err(INVALID_PREFIX);
        }
        lines.push(TariffLine {
            prefix,
            per_minute: parse_amount(&row.per_minute.get())?,
            setup: parse_amount(&row.setup.get())?,
        });
    }
    Ok(lines)
}

/// Schede «Listino» e «Limite di chiamate».
#[component]
pub fn TrunkPricingCards(
    pricing: TrunkPricingView,
    trunk: String,
    tenant: String,
    can_write: bool,
) -> impl IntoView {
    if !can_write {
        let lines = if pricing.tariff.is_empty() {
            view! { <p class="text-sm text-muted-foreground">"Nessun listino: le chiamate di questo trunk costano 0."</p> }
                .into_any()
        } else {
            let items = pricing
                .tariff
                .iter()
                .map(|line| {
                    view! {
                        <li class="grid grid-cols-3 gap-2 border-b py-1 last:border-b-0">
                            <span class="font-mono">{line.prefix.clone()}</span>
                            <span>{format_amount(line.per_minute)}</span>
                            <span>{format_amount(line.setup)}</span>
                        </li>
                    }
                })
                .collect_view();
            view! {
                <ul class="flex flex-col text-sm">
                    <li class="grid grid-cols-3 gap-2 pb-1 text-xs font-medium text-muted-foreground">
                        <span>"Prefisso"</span>
                        <span>"Al minuto"</span>
                        <span>"Scatto"</span>
                    </li>
                    {items}
                </ul>
            }
            .into_any()
        };
        let limit = pricing
            .max_channels
            .map_or_else(|| "Nessun limite".to_string(), |limit| limit.to_string());
        return view! {
            <div data-name="TrunkTariff">
                <SectionCard title="Listino" description=TARIFF_DESCRIPTION>
                    {lines}
                </SectionCard>
            </div>
            <div data-name="TrunkLimit">
                <SectionCard title="Limite di chiamate" description=LIMIT_DESCRIPTION>
                    <dl>
                        <DetailItem label="Chiamate contemporanee">{limit}</DetailItem>
                    </dl>
                </SectionCard>
            </div>
        }
        .into_any();
    }
    view! {
        <TariffEditor tariff=pricing.tariff trunk=trunk.clone() tenant=tenant.clone() />
        <LimitEditor max_channels=pricing.max_channels trunk=trunk tenant=tenant />
    }
    .into_any()
}

/// Editor del listino: una riga per prefisso, «Aggiungi riga», «Salva
/// listino».
#[component]
fn TariffEditor(tariff: Vec<TariffLine>, trunk: String, tenant: String) -> impl IntoView {
    let save = ServerAction::<TrunkTariffSet>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let initial_json = to_json(&tariff);
    let next = StoredValue::new(tariff.len());
    let rows = RwSignal::new(
        tariff
            .iter()
            .enumerate()
            .map(|(id, line)| LineRow::new(id, line))
            .collect::<Vec<_>>(),
    );
    let parsed = Memo::new(move |_| parse_lines(&rows.get()));
    let json = move || {
        parsed.with(|lines| match lines {
            Ok(lines) => to_json(lines),
            Err(_) => String::new(),
        })
    };
    let local_error = move || parsed.with(|lines| lines.as_ref().err().copied());
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        let line = TariffLine {
            prefix: String::new(),
            per_minute: 0,
            setup: 0,
        };
        rows.update(|rows| rows.push(LineRow::new(id, &line)));
    };
    let message = move || field_error(error.get(), "tariff");
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("tariff"))
    };
    let alert_tenant = tenant.clone();
    view! {
        <div data-name="TrunkTariff">
            <SectionCard title="Listino" description=TARIFF_DESCRIPTION>
                <ActionForm action=save>
                    <div class="flex flex-col gap-3" data-name="TariffEditor">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="name" value=trunk />
                        <input type="hidden" name="tariff" value=initial_json prop:value=json />
                        <Show when=move || rows.with(Vec::is_empty)>
                            <p class="text-sm text-muted-foreground">"Nessun listino: le chiamate di questo trunk costano 0."</p>
                        </Show>
                        <For each=move || rows.get() key=|row| row.id let:row>
                            <TariffRow row=row rows=rows />
                        </For>
                        {move || local_error().map(|message| view! { <FieldError>{message}</FieldError> })}
                        {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
                        {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                        <div class="flex flex-wrap gap-2">
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                                <Plus />
                                "Aggiungi riga"
                            </Button>
                            <Button
                                size=ButtonSize::Sm
                                attr:r#type="submit"
                                attr:disabled=move || !hydrated.get() || pending.get() || local_error().is_some()
                            >
                                {move || if pending.get() { "Salvataggio…" } else { "Salva listino" }}
                            </Button>
                        </div>
                        <NoScriptNotice />
                    </div>
                </ActionForm>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Una riga del listino: prefisso, prezzo al minuto, scatto, «Rimuovi».
#[component]
fn TariffRow(row: LineRow, rows: RwSignal<Vec<LineRow>>) -> impl IntoView {
    let id = row.id;
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    let fields = [
        ("prefix", "Prefisso", "39", row.prefix),
        ("per_minute", "Al minuto", "0,0150", row.per_minute),
        ("setup", "Scatto", "0,0000", row.setup),
    ]
    .into_iter()
    .map(|(field, label, placeholder, signal)| {
        let input_id = format!("tariff-{id}-{field}");
        view! {
            <Field class="gap-1.5" attr:data-field=field>
                <FieldLabel html_for=input_id.clone()>{label}</FieldLabel>
                <Input
                    id=input_id
                    autocomplete="off"
                    placeholder=placeholder
                    bind_value=signal
                    attr:value=signal.get_untracked()
                    attr:inputmode=if field == "prefix" { "numeric" } else { "decimal" }
                />
            </Field>
        }
    })
    .collect_view();
    view! {
        <div data-name="TariffRow" class="grid items-end gap-2 rounded-md border p-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,1fr)_auto] sm:border-0 sm:p-0">
            {fields}
            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                <Trash2 />
                "Rimuovi"
            </Button>
        </div>
    }
    .into_any()
}

/// Limite di chiamate contemporanee: un numero, vuoto per nessun limite.
#[component]
fn LimitEditor(max_channels: Option<u32>, trunk: String, tenant: String) -> impl IntoView {
    let save = ServerAction::<TrunkLimitSet>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let value = max_channels
        .map(|limit| limit.to_string())
        .unwrap_or_default();
    let text = RwSignal::new(value.clone());
    let local_error = move || parse_max_channels(&text.get()).err();
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("max_channels"))
    };
    let alert_tenant = tenant.clone();
    view! {
        <div data-name="TrunkLimit">
            <SectionCard title="Limite di chiamate" description=LIMIT_DESCRIPTION>
                <ActionForm action=save>
                    <div class="flex flex-col gap-3">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="name" value=trunk />
                        <div class="sm:w-64">
                            <TextField
                                name="max_channels"
                                label="Chiamate contemporanee"
                                value=value
                                input_type=InputType::Number
                                min="1"
                                max="1000"
                                placeholder="Nessun limite"
                                hint=LIMIT_HINT
                                bind=text
                                error=error
                            />
                        </div>
                        {move || local_error().map(|message| view! { <FieldError>{message}</FieldError> })}
                        {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                        <FieldDescription class="text-xs">
                            "Di solito anche il provider rifiuta le chiamate oltre i canali del contratto."
                        </FieldDescription>
                        <div>
                            <Button
                                size=ButtonSize::Sm
                                attr:r#type="submit"
                                attr:disabled=move || !hydrated.get() || pending.get() || local_error().is_some()
                            >
                                {move || if pending.get() { "Salvataggio…" } else { "Salva limite" }}
                            </Button>
                        </div>
                        <NoScriptNotice />
                    </div>
                </ActionForm>
            </SectionCard>
        </div>
    }
    .into_any()
}
