//! Editor delle regole di un orario: una scheda per regola con i campi di
//! testo letti da [`crate::routing::RuleDraft`] (gli stessi della TUI),
//! l'esclusione con la `Checkbox` del registro, l'orario richiamato con
//! `SelectNative` e la frase della regola che si aggiorna mentre si scrive.
//! Ogni campo porta in `data-field` il nome del campo della regola
//! (`SCHEDULE_RULE_FIELDS`); le regole viaggiano come JSON nel campo
//! nascosto `rules`.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::field::{
    Field, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
};
use crate::components::ui::input::Input;
use crate::components::ui::select_native::SelectNative;
use crate::pages::manage::field_error;
use crate::routing::{RuleDraft, schedule_rule_sentence, to_json};
use crate::server::{ManageError, ScheduleRule};
use icons::{Plus, Trash2};
use leptos::prelude::*;

/// Spiegazione dell'editor.
pub const RULES_HINT: &str = "L'orario vale quando vale almeno una regola normale e nessuna regola di esclusione. In una regola i campi compilati valgono tutti insieme; un campo vuoto non limita.";

/// Campo di testo di una regola: nome del campo della bozza
/// ([`RuleDraft`]), etichetta, esempio e spiegazione breve.
struct TextSpec {
    field: &'static str,
    label: &'static str,
    placeholder: &'static str,
    hint: &'static str,
}

const TEXT_FIELDS: [TextSpec; 8] = [
    TextSpec {
        field: "times",
        label: "Fasce orarie",
        placeholder: "09:00-13:00, 14:00-18:00",
        hint: "HH:MM-HH:MM; una fascia come 22:00-02:00 passa la mezzanotte.",
    },
    TextSpec {
        field: "weekdays",
        label: "Giorni della settimana",
        placeholder: "lun-ven",
        hint: "lun … dom, intervalli (lun-ven), 2lun = secondo lunedì, -1ven = ultimo venerdì.",
    },
    TextSpec {
        field: "monthdays",
        label: "Giorni del mese",
        placeholder: "1, 15, -1",
        hint: "Da 1 a 31; -1 è l'ultimo giorno del mese.",
    },
    TextSpec {
        field: "months",
        label: "Mesi",
        placeholder: "lug, ago",
        hint: "Numeri o abbreviazioni: gen, feb, … dic.",
    },
    TextSpec {
        field: "date_from",
        label: "Dal",
        placeholder: "01/07",
        hint: "Intervallo di date compreso: GG/MM ogni anno oppure GG/MM/AAAA una volta.",
    },
    TextSpec {
        field: "date_to",
        label: "Al",
        placeholder: "31/08",
        hint: "Fine dell'intervallo, compresa, nella stessa forma dell'inizio.",
    },
    TextSpec {
        field: "dates",
        label: "Date",
        placeholder: "25/12, 10/08/2027",
        hint: "Date singole: senza anno ogni anno.",
    },
    TextSpec {
        field: "easter_offsets",
        label: "Distanza dalla Pasqua",
        placeholder: "0, 1",
        hint: "Giorni: 0 = Pasqua, 1 = Pasquetta, -2 = Venerdì santo.",
    },
];

/// Come si scrivono i campi, una volta sola sopra le regole (in ogni campo
/// resta nel `title`).
#[component]
fn SyntaxGuide() -> impl IntoView {
    let items = TEXT_FIELDS
        .iter()
        .filter(|spec| spec.field != "date_to")
        .map(|spec| {
            let label = if spec.field == "date_from" {
                "Dal / Al"
            } else {
                spec.label
            };
            view! {
                <li>
                    <span class="font-medium text-foreground">{label}</span>
                    ": "
                    {spec.hint}
                </li>
            }
        })
        .collect_view();
    view! {
        <ul data-name="RuleSyntax" class="grid gap-x-4 gap-y-0.5 text-xs text-muted-foreground lg:grid-cols-2">
            {items}
            <li>
                <span class="font-medium text-foreground">"Orario richiamato"</span>
                ": deve valere anche quest'altro orario, per esempio «tranne festività» con l'esclusione."
            </li>
        </ul>
    }
    .into_any()
}

/// Una regola nell'editor: un id stabile per l'elenco e un segnale per
/// campo.
#[derive(Clone, Copy)]
struct DraftRow {
    id: usize,
    exclude: RwSignal<bool>,
    times: RwSignal<String>,
    weekdays: RwSignal<String>,
    monthdays: RwSignal<String>,
    months: RwSignal<String>,
    date_from: RwSignal<String>,
    date_to: RwSignal<String>,
    dates: RwSignal<String>,
    easter_offsets: RwSignal<String>,
    schedule_ref: RwSignal<String>,
}

impl DraftRow {
    fn new(id: usize, draft: RuleDraft) -> Self {
        Self {
            id,
            exclude: RwSignal::new(draft.exclude),
            times: RwSignal::new(draft.times),
            weekdays: RwSignal::new(draft.weekdays),
            monthdays: RwSignal::new(draft.monthdays),
            months: RwSignal::new(draft.months),
            date_from: RwSignal::new(draft.date_from),
            date_to: RwSignal::new(draft.date_to),
            dates: RwSignal::new(draft.dates),
            easter_offsets: RwSignal::new(draft.easter_offsets),
            schedule_ref: RwSignal::new(draft.schedule_ref),
        }
    }

    /// Il segnale del campo di testo `field` (vedi [`TEXT_FIELDS`]).
    fn text(&self, field: &str) -> RwSignal<String> {
        match field {
            "times" => self.times,
            "weekdays" => self.weekdays,
            "monthdays" => self.monthdays,
            "months" => self.months,
            "date_from" => self.date_from,
            "date_to" => self.date_to,
            "dates" => self.dates,
            _ => self.easter_offsets,
        }
    }

    fn draft(&self) -> RuleDraft {
        RuleDraft {
            exclude: self.exclude.get(),
            times: self.times.get(),
            weekdays: self.weekdays.get(),
            monthdays: self.monthdays.get(),
            months: self.months.get(),
            date_from: self.date_from.get(),
            date_to: self.date_to.get(),
            dates: self.dates.get(),
            easter_offsets: self.easter_offsets.get(),
            schedule_ref: self.schedule_ref.get(),
        }
    }
}

/// Editor delle regole: il campo nascosto `rules` segue le regole scritte;
/// `valid` è falso finché un campo non si legge (il pulsante Salva aspetta).
/// `others` sono gli altri orari che una regola può richiamare.
#[component]
pub fn ScheduleRulesEditor(
    initial: Vec<ScheduleRule>,
    others: Vec<String>,
    valid: RwSignal<bool>,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let initial_json = to_json(&initial);
    let next = StoredValue::new(initial.len());
    let rows = RwSignal::new(
        initial
            .iter()
            .enumerate()
            .map(|(id, rule)| DraftRow::new(id, RuleDraft::from_rule(rule)))
            .collect::<Vec<_>>(),
    );
    let parsed = Memo::new(move |_| {
        rows.get()
            .iter()
            .map(|row| row.draft().to_rule())
            .collect::<Result<Vec<_>, _>>()
    });
    Effect::new(move |_| valid.set(parsed.with(Result::is_ok)));
    let json = move || {
        parsed.with(|parsed| match parsed {
            Ok(rules) => to_json(rules),
            Err(_) => String::new(),
        })
    };
    let others = StoredValue::new(others);
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        rows.update(|rows| rows.push(DraftRow::new(id, RuleDraft::default())));
    };
    let message = move || field_error(error.get(), "rules");
    view! {
        <fieldset class="flex flex-col gap-3" data-name="ScheduleRulesEditor">
            // Il titolo «Regole» è quello della scheda che contiene l'editor.
            <FieldLegend variant=FieldLegendVariant::Label class="sr-only">"Regole"</FieldLegend>
            <input type="hidden" name="rules" value=initial_json prop:value=json />
            <FieldDescription class="text-xs">{RULES_HINT}</FieldDescription>
            <SyntaxGuide />
            <Show when=move || rows.with(Vec::is_empty)>
                <p class="text-sm text-muted-foreground">
                    "Nessuna regola: l'orario non vale mai. Aggiungi una regola, per esempio lun-ven dalle 09:00 alle 18:00."
                </p>
            </Show>
            <For each=move || rows.get() key=|row| row.id let:row>
                <RuleCard row=row rows=rows others=others.get_value() />
            </For>
            <div>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                    <Plus />
                    "Aggiungi regola"
                </Button>
            </div>
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </fieldset>
    }
    .into_any()
}

/// Scheda di una regola: numero, esclusione, «Rimuovi», i campi e la frase.
#[component]
fn RuleCard(row: DraftRow, rows: RwSignal<Vec<DraftRow>>, others: Vec<String>) -> impl IntoView {
    let id = row.id;
    let number = move || {
        rows.with(|rows| rows.iter().position(|other| other.id == id))
            .map_or(0, |index| index + 1)
    };
    let outcome = Memo::new(move |_| row.draft().to_rule());
    let sentence = move || match outcome.get() {
        Ok(rule) => schedule_rule_sentence(&rule),
        Err(_) => "Correggi i campi segnati per leggere la regola.".to_string(),
    };
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    let fields = TEXT_FIELDS
        .iter()
        .map(|spec| {
            let signal = row.text(spec.field);
            // Dal e Al sono i due estremi del campo `date_range`.
            let rule_field = match spec.field {
                "date_from" | "date_to" => "date_range",
                field => field,
            };
            let input_id = format!("rule-{id}-{}", spec.field);
            let error = move || match outcome.get() {
                Err((field, message)) if field == rule_field => Some(message),
                _ => None,
            };
            let invalid = move || if error().is_some() { "true" } else { "false" };
            // L'errore dell'intervallo una volta sola, sotto «Al».
            let show_error = spec.field != "date_from";
            // Fasce e giorni della settimana sono i campi più lunghi.
            let class = if matches!(spec.field, "times" | "weekdays") {
                "gap-1.5 xl:col-span-2"
            } else {
                "gap-1.5"
            };
            view! {
                <Field class=class attr:data-invalid=invalid>
                    <FieldLabel html_for=input_id.clone()>{spec.label}</FieldLabel>
                    <Input
                        id=input_id
                        autocomplete="off"
                        placeholder=format!("es. {}", spec.placeholder)
                        attr:title=spec.hint
                        bind_value=signal
                        attr:value=signal.get_untracked()
                        attr:data-field=rule_field
                        attr:aria-invalid=invalid
                    />
                    {move || {
                        error()
                            .filter(|_| show_error)
                            .map(|message| view! { <FieldError>{message}</FieldError> })
                    }}
                </Field>
            }
        })
        .collect_view();
    let current = row.schedule_ref.get_untracked();
    let missing = !current.is_empty() && !others.contains(&current);
    let mut choices: Vec<(String, String)> = vec![(String::new(), "Nessuno".to_string())];
    if missing {
        choices.push((current.clone(), format!("{current} (non esiste)")));
    }
    choices.extend(others.iter().map(|name| (name.clone(), name.clone())));
    let options = choices
        .into_iter()
        .map(|(value, label)| {
            let selected = value == current;
            view! { <option value=value selected=selected>{label}</option> }
        })
        .collect_view();
    let ref_id = format!("rule-{id}-schedule_ref");
    let ref_value = RwSignal::new(current);
    let change_ref = Callback::new(move |event: leptos::ev::Event| {
        let chosen = event_target_value(&event);
        row.schedule_ref.set(chosen.clone());
        ref_value.set(chosen);
    });
    let exclude_id = format!("rule-{id}-exclude");
    let exclude_label = exclude_id.clone();
    view! {
        <div data-name="ScheduleRuleCard" class="flex flex-col gap-3 rounded-md border p-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-sm font-semibold">{move || format!("Regola {}", number())}</span>
                <div class="flex flex-wrap items-center gap-3">
                    <label for=exclude_label class="flex cursor-pointer items-center gap-2 text-sm">
                        <Checkbox
                            attr:id=exclude_id
                            attr:data-field="exclude"
                            aria_label="Regola di esclusione"
                            checked=Signal::derive(move || row.exclude.get())
                            on_checked_change=Callback::new(move |on: bool| row.exclude.set(on))
                        />
                        "Esclusione: quando vale, l'orario non vale"
                    </label>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                        <Trash2 />
                        "Rimuovi"
                    </Button>
                </div>
            </div>
            <div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                {fields}
                <Field class="gap-1.5" attr:data-field="schedule_ref">
                    <FieldLabel html_for=ref_id.clone()>"Orario richiamato"</FieldLabel>
                    <SelectNative id=ref_id value=ref_value.read_only() on_change=change_ref>
                        {options}
                    </SelectNative>
                </Field>
            </div>
            <p data-name="RuleSentence" class="text-sm text-muted-foreground">
                <span class="font-medium text-foreground">"Si legge: "</span>
                {sentence}
            </p>
        </div>
    }
    .into_any()
}
