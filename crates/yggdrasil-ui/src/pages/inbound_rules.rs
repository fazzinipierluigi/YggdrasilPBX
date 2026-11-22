//! Regole orarie di una rotta in entrata (orario → destinazione), nella
//! pagina della rotta: in sola lettura con `Routes: Elenco`; con
//! `Scrittura` l'editor delle regole (`inbound_rules_set`), le cui righe si
//! riordinano con le frecce o trascinando (`inbound_rules_reorder`). La destinazione «altrimenti» è quella del modulo
//! della rotta.

use crate::call_apps::DestinationContext;
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::field::{Field, FieldError, FieldLabel};
use crate::pages::destination::DestinationEditor;
use crate::pages::manage::{ErrorAlert, NoScriptNotice, SectionCard, field_error, use_hydrated};
use crate::pages::route_rules::{
    ChoiceSelect, MissingReferences, MoveButtons, RULE_ROW_CLASS, Reorder, RuleZone, flagged,
    order_hint, row_draggable, schedule_choices,
};
use crate::routing::{
    INBOUND_RULE_INCOMPLETE, INBOUND_RULES_TITLE, MAX_RULES, RULE_SENTENCE_LABEL,
    inbound_fallback_sentence, inbound_rule_gap, inbound_rule_sentence, to_json,
};
use crate::server::{
    DestinationChoices, DestinationType, InboundRule, InboundRulesReorder, InboundRulesSet,
    InboundRulesView, RuleDestination,
};
use icons::{Plus, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Id del modulo delle regole.
const FORM: &str = "inbound-rules-form";

/// Spiegazione delle regole orarie.
pub const RULES_DESCRIPTION: &str = "Vince la prima regola il cui orario vale in quel momento; se nessuna vale, la chiamata va alla destinazione «altrimenti» dei dati della rotta.";

/// Dati per modificare le regole (con `Routes: Scrittura`): gli orari del
/// tenant e interni e code da scegliere (ognuno solo con `Elenco` sul suo
/// modulo, altrimenti il numero si scrive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundRuleChoices {
    pub schedules: Vec<String>,
    pub destinations: DestinationChoices,
}

/// Una regola nell'editor.
#[derive(Clone, Copy)]
struct RuleRow {
    id: usize,
    schedule: RwSignal<String>,
    destination: RwSignal<RuleDestination>,
}

impl RuleRow {
    fn new(id: usize, rule: &InboundRule) -> Self {
        Self {
            id,
            schedule: RwSignal::new(rule.schedule.clone()),
            destination: RwSignal::new(rule.destination.clone()),
        }
    }

    fn rule(&self) -> InboundRule {
        InboundRule {
            schedule: self.schedule.get(),
            destination: {
                let mut destination = self.destination.get();
                destination.number = destination.number.trim().to_string();
                destination
            },
        }
    }
}

/// Regole complete: ogni regola ha un orario e un numero.
pub fn inbound_rules_complete(rules: &[InboundRule]) -> bool {
    rules.len() <= MAX_RULES && rules.iter().all(|rule| inbound_rule_gap(rule).is_none())
}

/// Scheda «Regole orarie».
#[component]
pub fn InboundRulesCard(
    rules: InboundRulesView,
    route: String,
    tenant: String,
    /// `Some` solo con `Routes: Scrittura`.
    choices: Option<InboundRuleChoices>,
    /// La rotta non ha una classe salvata per le uscite esterne.
    #[prop(optional)]
    class_missing: bool,
    /// Segue le regole del modulo: una è verso un numero esterno.
    #[prop(optional)]
    rules_external: Option<RwSignal<bool>>,
) -> impl IntoView {
    let missing = rules.missing_schedules.clone();
    let sentences: Vec<String> = rules
        .rules
        .iter()
        .map(|rule| {
            flagged(
                inbound_rule_sentence(rule),
                missing.contains(&rule.schedule),
            )
        })
        .collect();
    let fallback = inbound_fallback_sentence(&rules.fallback);
    let notice = view! { <MissingReferences schedules=missing.clone() trunks=Vec::new() /> };
    let Some(choices) = choices else {
        let items = sentences
            .into_iter()
            .map(|sentence| view! { <li>{sentence}</li> })
            .collect_view();
        return view! {
            <div data-name="InboundRules">
                <SectionCard title=INBOUND_RULES_TITLE description=RULES_DESCRIPTION>
                    <div class="flex flex-col gap-2 text-sm">
                        {notice}
                        {(!rules.rules.is_empty()).then(|| view! { <ol class="flex list-decimal flex-col gap-1 pl-5">{items}</ol> })}
                        <p class="font-medium">{fallback}</p>
                    </div>
                </SectionCard>
            </div>
        }
        .into_any();
    };
    view! {
        <div data-name="InboundRules">
            <SectionCard title=INBOUND_RULES_TITLE description=RULES_DESCRIPTION>
                <div class="flex flex-col gap-3">
                    {notice}
                    <InboundRulesForm initial=rules.rules route=route tenant=tenant choices=choices missing=missing class_missing=class_missing rules_external=rules_external />
                    <p class="text-sm font-medium">{fallback}</p>
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Modulo delle regole: una riga per regola (orario, tipo e numero della
/// destinazione, su/giù, «Rimuovi»), «Aggiungi regola» e «Salva regole».
/// Con le regole salvate invariate le righe si riordinano (frecce o
/// trascinamento) e l'ordine si salva subito.
#[component]
fn InboundRulesForm(
    initial: Vec<InboundRule>,
    route: String,
    tenant: String,
    choices: InboundRuleChoices,
    /// Orari citati che non esistono più.
    missing: Vec<String>,
    class_missing: bool,
    rules_external: Option<RwSignal<bool>>,
) -> impl IntoView {
    let save = ServerAction::<InboundRulesSet>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let initial_json = to_json(&initial);
    let next = StoredValue::new(initial.len());
    let rows = RwSignal::new(
        initial
            .iter()
            .enumerate()
            .map(|(id, rule)| RuleRow::new(id, rule))
            .collect::<Vec<_>>(),
    );
    let current = Memo::new(move |_| rows.get().iter().map(RuleRow::rule).collect::<Vec<_>>());
    let saved = StoredValue::new(initial.clone());
    let reorder_action = ServerAction::<InboundRulesReorder>::new();
    let (reorder_tenant, reorder_route) = (tenant.clone(), route.clone());
    let reorder = Reorder {
        ids: Signal::derive(move || rows.with(|rows| rows.iter().map(|row| row.id).collect())),
        dirty: Signal::derive(move || {
            current.with(|rules| saved.with_value(|saved| rules != saved))
        }),
        pending: reorder_action.pending().into(),
        run: Callback::new(move |order: Vec<usize>| {
            let rules: Vec<InboundRule> = saved.with_value(|rules| {
                order
                    .iter()
                    .filter_map(|index| rules.get(*index).cloned())
                    .collect()
            });
            reorder_action.dispatch(InboundRulesReorder {
                tenant: reorder_tenant.clone(),
                name: reorder_route.clone(),
                rules: to_json(&rules),
            });
        }),
    };
    let reorder_error = move || reorder_action.value().get().and_then(Result::err);
    let missing = StoredValue::new(missing);
    let has_external = move || {
        current.with(|rules| {
            rules
                .iter()
                .any(|rule| rule.destination.kind == DestinationType::External.value())
        })
    };
    if let Some(shared) = rules_external {
        Effect::new(move |_| shared.set(has_external()));
    }
    // Il dominio controlla la classe salvata: senza, le regole esterne non
    // si possono salvare.
    let complete = move || {
        current.with(|rules| inbound_rules_complete(rules)) && !(class_missing && has_external())
    };
    let json = move || current.with(|rules| to_json(rules));
    let choices = StoredValue::new(choices);
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        let first_schedule = choices.with_value(|choices| choices.schedules.first().cloned());
        let rule = InboundRule {
            schedule: first_schedule.unwrap_or_default(),
            destination: RuleDestination::new(DestinationType::Extension, ""),
        };
        rows.update(|rows| rows.push(RuleRow::new(id, &rule)));
    };
    let message = move || field_error(error.get(), "rules");
    let alert_tenant = tenant.clone();
    let reorder_tenant = tenant.clone();
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("rules"))
    };
    let no_schedules = choices.with_value(|choices| choices.schedules.is_empty());
    let schedules_href = format!("/{tenant}/admin/schedules/new");
    view! {
        <ActionForm action=save attr:id=FORM>
            <div class="flex flex-col gap-3" data-name="InboundRulesEditor">
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="name" value=route />
                <input type="hidden" name="rules" value=initial_json prop:value=json />
                {no_schedules
                    .then(|| {
                        view! {
                            <p class="text-sm text-muted-foreground">
                                "Non ci sono orari: "
                                <a class="underline underline-offset-4" href=schedules_href.clone() rel="external">
                                    "crea prima un orario"
                                </a>
                                "."
                            </p>
                        }
                    })}
                <p class="text-xs text-muted-foreground">{order_hint(reorder)}</p>
                {move || reorder_error().map(|error| view! { <ErrorAlert error=error tenant=reorder_tenant.clone() /> })}
                <RuleZone reorder=reorder>
                    <For each=move || rows.get() key=|row| row.id let:row>
                        <InboundRuleRow
                            row=row
                            rows=rows
                            choices=choices.get_value()
                            reorder=reorder
                            missing=missing.get_value()
                            class_missing=class_missing
                        />
                    </For>
                </RuleZone>
                {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
                {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <div class="flex flex-wrap gap-2">
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                        <Plus />
                        "Aggiungi regola"
                    </Button>
                    <Button
                        size=ButtonSize::Sm
                        attr:r#type="submit"
                        attr:disabled=move || !hydrated.get() || pending.get() || !complete()
                    >
                        {move || if pending.get() { "Salvataggio…" } else { "Salva regole" }}
                    </Button>
                </div>
                <NoScriptNotice />
            </div>
        </ActionForm>
    }
    .into_any()
}

/// Una riga dell'editor: orario, tipo e numero della destinazione.
#[component]
fn InboundRuleRow(
    row: RuleRow,
    rows: RwSignal<Vec<RuleRow>>,
    choices: InboundRuleChoices,
    reorder: Reorder,
    missing: Vec<String>,
    class_missing: bool,
) -> impl IntoView {
    let id = row.id;
    let number = move || {
        rows.with(|rows| rows.iter().position(|other| other.id == id))
            .map_or(0, |index| index + 1)
    };
    let schedule_id = format!("inbound-rule-{id}-schedule");
    let destination_id = format!("inbound-rule-{id}-destination");
    let schedules = schedule_choices(&choices.schedules, &row.schedule.get_untracked(), None);
    let destinations = StoredValue::new(choices.destinations.clone());
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    let sentence = move || {
        let rule = row.rule();
        if inbound_rule_gap(&rule).is_some() {
            return INBOUND_RULE_INCOMPLETE.to_string();
        }
        let gone = missing.contains(&rule.schedule);
        flagged(inbound_rule_sentence(&rule), gone)
    };
    view! {
        <div
            data-name="InboundRuleRow"
            data-key=id.to_string()
            class=RULE_ROW_CLASS
            draggable=row_draggable(reorder)
        >
            <div class="flex items-center justify-between gap-2">
                <span class="text-sm font-semibold">{move || format!("Regola {}", number())}</span>
                <span class="flex items-center gap-1">
                    <MoveButtons id=id reorder=reorder />
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                        <Trash2 />
                        "Rimuovi"
                    </Button>
                </span>
            </div>
            <div class="flex flex-col gap-3">
                <Field class="gap-1.5" attr:data-field="schedule">
                    <FieldLabel html_for=schedule_id.clone()>"Se vale l'orario"</FieldLabel>
                    <ChoiceSelect id=schedule_id choices=schedules value=row.schedule />
                </Field>
                <DestinationEditor
                    id=destination_id
                    label="Va a"
                    context=DestinationContext::Route
                    value=row.destination
                    choices=destinations
                    class_missing=Signal::stored(class_missing)
                />
            </div>
            <p data-name="RuleSentence" class="text-sm text-muted-foreground">
                <span class="font-medium text-foreground">{RULE_SENTENCE_LABEL}</span>
                {sentence}
            </p>
        </div>
    }
    .into_any()
}
