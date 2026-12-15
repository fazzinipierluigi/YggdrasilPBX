//! Editor delle regole di un orario: una scheda per regola con i campi di
//! testo letti da [`crate::routing::RuleDraft`] (gli stessi della TUI),
//! l'esclusione con la `Checkbox` del registro, l'orario richiamato con
//! `ChoiceSelect` (`SelectNative`) e la frase della regola che si aggiorna mentre si scrive.
//! Ogni campo porta in `data-field` il nome del campo della regola
//! (`SCHEDULE_RULE_FIELDS`); le regole viaggiano come JSON nel campo
//! nascosto `rules`.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardSize};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::field::{
    Field, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
};
use crate::components::ui::input::Input;
use crate::pages::manage::{RepeatableRows, RowList, field_error};
use crate::pages::route_rules::{ChoiceSelect, schedule_choices};
use crate::routing::{
    EXCLUDE_LABEL, FIX_RULE_FIELDS, NO_SCHEDULE_REF, RULE_FIELD_TEXTS, RULE_SENTENCE_LABEL,
    RuleDraft, SCHEDULE_REF_HINT, SCHEDULE_REF_LABEL, schedule_rule_sentence, to_json,
};
use crate::server::{ManageError, ScheduleRule};
use icons::{Plus, Trash2};
use leptos::prelude::*;
use serde::Serialize;

/// Spiegazione dell'editor.
pub const RULES_HINT: &str = "L'orario vale quando vale almeno una regola normale e nessuna regola di esclusione. In una regola i campi compilati valgono tutti insieme; un campo vuoto non limita.";

/// Come si scrivono i campi, una volta sola sopra le regole (in ogni campo
/// resta nel `title`).
#[component]
fn SyntaxGuide() -> impl IntoView {
    let items = RULE_FIELD_TEXTS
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
                <span class="font-medium text-foreground">{SCHEDULE_REF_LABEL}</span>
                ": "
                {SCHEDULE_REF_HINT}
            </li>
        </ul>
    }
    .into_any()
}

/// Una regola nell'editor: un id stabile per l'elenco e un segnale per
/// campo.
#[derive(Clone, Copy)]
struct DraftRow {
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
    fn new(draft: RuleDraft) -> Self {
        Self {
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

    /// Il segnale del campo di testo `field` (vedi [`RULE_FIELD_TEXTS`]).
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

impl Serialize for DraftRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.draft().serialize(serializer)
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
    let rows = RowList::new(
        initial
            .iter()
            .map(|rule| DraftRow::new(RuleDraft::from_rule(rule)))
            .collect(),
    );
    let parsed = Memo::new(move |_| {
        rows.values()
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
    let add = move |_| rows.add(DraftRow::new(RuleDraft::default()));
    let message = move || field_error(error.get(), "rules");
    view! {
        <fieldset class="flex flex-col gap-3" data-name="ScheduleRulesEditor">
            // Il titolo «Regole» è quello della scheda che contiene l'editor.
            <FieldLegend variant=FieldLegendVariant::Label class="sr-only">"Regole"</FieldLegend>
            <input type="hidden" name="rules" value=initial_json prop:value=json />
            <FieldDescription class="text-xs">{RULES_HINT}</FieldDescription>
            <SyntaxGuide />
            <Show when=move || rows.is_empty()>
                <p class="text-sm text-muted-foreground">
                    "Nessuna regola: l'orario non vale mai. Aggiungi una regola, per esempio lun-ven dalle 09:00 alle 18:00."
                </p>
            </Show>
            <RepeatableRows list=rows row=move |id, row| view! { <RuleCard id=id row=row rows=rows others=others.get_value() /> } />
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
fn RuleCard(
    id: usize,
    row: DraftRow,
    rows: RowList<DraftRow>,
    others: Vec<String>,
) -> impl IntoView {
    let number = move || rows.number(id);
    let outcome = Memo::new(move |_| row.draft().to_rule());
    let sentence = move || match outcome.get() {
        Ok(rule) => schedule_rule_sentence(&rule),
        Err(_) => FIX_RULE_FIELDS.to_string(),
    };
    let remove = move |_| rows.remove(id);
    let fields = RULE_FIELD_TEXTS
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
                        placeholder=format!("es. {}", spec.example)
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
    let ref_choices = schedule_choices(
        &others,
        &row.schedule_ref.get_untracked(),
        Some(NO_SCHEDULE_REF),
    );
    let ref_id = format!("rule-{id}-schedule_ref");
    let exclude_id = format!("rule-{id}-exclude");
    let exclude_label = exclude_id.clone();
    view! {
        <div data-name="ScheduleRuleCard">
            <Card size=CardSize::Sm class="gap-3 rounded-md p-3 shadow-none">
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
                            {EXCLUDE_LABEL}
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
                        <FieldLabel html_for=ref_id.clone()>{SCHEDULE_REF_LABEL}</FieldLabel>
                        <ChoiceSelect id=ref_id choices=ref_choices value=row.schedule_ref />
                    </Field>
                </div>
                <p data-name="RuleSentence" class="text-sm text-muted-foreground">
                    <span class="font-medium text-foreground">{RULE_SENTENCE_LABEL}</span>
                    {sentence}
                </p>
            </Card>
        </div>
    }
    .into_any()
}
