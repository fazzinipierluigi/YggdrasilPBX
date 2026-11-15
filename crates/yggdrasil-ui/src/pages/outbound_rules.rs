//! Instradamento di una rotta in uscita nella pagina della rotta: il gruppo
//! «altrimenti» (trunk in ordine e strategia, `outbound_fallback_set`) e le
//! regole (condizioni → gruppo di trunk, `outbound_rules_set`) con l'elenco
//! che si riordina trascinando. In sola lettura con `Routes: Elenco`.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::Input;
use crate::pages::manage::{ErrorAlert, NoScriptNotice, SectionCard, field_error, use_hydrated};
use crate::pages::route_rules::{
    ChoiceSelect, GroupText, MissingReferences, MoveButtons, RULE_ROW_CLASS, Reorder, RuleZone,
    TrunkGroupEditor, flagged, order_hint, outbound_rule_dangling, row_draggable, schedule_choices,
};
use crate::routing::{
    CONDITION_FIELD_TEXTS, FieldText, MAX_RULES, group_error, outbound_rule_sentence, parse_names,
    parse_prefixes, to_json,
};
use crate::server::{
    OutboundConditions, OutboundFallbackSet, OutboundRule, OutboundRulesReorder, OutboundRulesSet,
    OutboundRulesView, TrunkGroup, TrunkOption,
};
use icons::{Plus, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Spiegazione delle regole in uscita.
pub const RULES_DESCRIPTION: &str = "Vince la prima regola le cui condizioni valgono tutte; se nessuna vale, la chiamata esce dal gruppo «altrimenti».";
/// Spiegazione del gruppo «altrimenti».
pub const FALLBACK_DESCRIPTION: &str = "I trunk da cui esce la chiamata se nessuna regola vale (senza regole, sempre). Il primo è il trunk dei dati della rotta.";

/// Dati per modificare le regole (con `Routes: Scrittura`): gli orari del
/// tenant e i trunk (solo con `Trunks: Elenco`, altrimenti i nomi si
/// scrivono).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundRuleChoices {
    pub schedules: Vec<String>,
    pub trunks: Option<Vec<TrunkOption>>,
}

/// Scheda «Gruppo «altrimenti»».
#[component]
pub fn FallbackCard(
    fallback: TrunkGroup,
    route: String,
    tenant: String,
    /// `Some` solo con `Routes: Scrittura`: i trunk da scegliere.
    choices: Option<Option<Vec<TrunkOption>>>,
) -> impl IntoView {
    let Some(trunks) = choices else {
        return view! {
            <div data-name="OutboundFallback">
                <SectionCard title="Gruppo «altrimenti»" description=FALLBACK_DESCRIPTION>
                    <p class="text-sm"><GroupText group=fallback /></p>
                </SectionCard>
            </div>
        }
        .into_any();
    };
    let save = ServerAction::<OutboundFallbackSet>::new();
    let hydrated = use_hydrated();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let initial_trunks = fallback.trunks.join(",");
    let initial_strategy = fallback.strategy.value();
    let group = RwSignal::new(fallback);
    let message = move || field_error(error.get(), "fallback");
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("fallback"))
    };
    let alert_tenant = tenant.clone();
    view! {
        <div data-name="OutboundFallback">
            <SectionCard title="Gruppo «altrimenti»" description=FALLBACK_DESCRIPTION>
                <ActionForm action=save>
                    <div class="flex flex-col gap-3">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="name" value=route />
                        <input type="hidden" name="trunks" value=initial_trunks prop:value=move || group.with(|group| group.trunks.join(",")) />
                        <input type="hidden" name="strategy" value=initial_strategy prop:value=move || group.with(|group| group.strategy.value()) />
                        <TrunkGroupEditor id="fallback" group=group trunks=trunks />
                        {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
                        {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                        <div>
                            <Button
                                size=ButtonSize::Sm
                                attr:r#type="submit"
                                attr:disabled=move || !hydrated.get() || pending.get() || group.with(|group| group_error(&group.trunks).is_some())
                            >
                                {move || if pending.get() { "Salvataggio…" } else { "Salva gruppo" }}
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

/// Una regola in uscita nell'editor.
#[derive(Clone, Copy)]
struct RuleRow {
    id: usize,
    schedule: RwSignal<String>,
    classes: RwSignal<String>,
    extensions: RwSignal<String>,
    prefixes: RwSignal<String>,
    group: RwSignal<TrunkGroup>,
}

impl RuleRow {
    fn new(id: usize, rule: &OutboundRule) -> Self {
        let conditions = &rule.conditions;
        Self {
            id,
            schedule: RwSignal::new(conditions.schedule.clone().unwrap_or_default()),
            classes: RwSignal::new(conditions.classes.join(", ")),
            extensions: RwSignal::new(conditions.extensions.join(", ")),
            prefixes: RwSignal::new(conditions.prefixes.join(", ")),
            group: RwSignal::new(rule.group.clone()),
        }
    }

    /// La regola, o il messaggio del primo campo che non va.
    fn rule(&self) -> Result<OutboundRule, String> {
        let schedule = self.schedule.get();
        let group = self.group.get();
        if let Some(message) = group_error(&group.trunks) {
            return Err(message);
        }
        Ok(OutboundRule {
            conditions: OutboundConditions {
                schedule: (!schedule.is_empty()).then_some(schedule),
                classes: parse_names(&self.classes.get()),
                extensions: parse_names(&self.extensions.get()),
                prefixes: parse_prefixes(&self.prefixes.get()).map_err(str::to_string)?,
            },
            group,
        })
    }
}

/// Scheda «Regole» di una rotta in uscita.
#[component]
pub fn OutboundRulesCard(
    rules: OutboundRulesView,
    route: String,
    tenant: String,
    /// `Some` solo con `Routes: Scrittura`.
    choices: Option<OutboundRuleChoices>,
) -> impl IntoView {
    let missing_schedules = rules.missing_schedules.clone();
    let missing_trunks = rules.missing_trunks.clone();
    let sentences: Vec<String> = rules
        .rules
        .iter()
        .map(|rule| {
            let gone = outbound_rule_dangling(rule, &missing_schedules, &missing_trunks);
            flagged(outbound_rule_sentence(rule), gone)
        })
        .collect();
    let notice = view! { <MissingReferences schedules=missing_schedules.clone() trunks=missing_trunks.clone() /> };
    let Some(choices) = choices else {
        let empty = rules.rules.is_empty();
        let items = sentences
            .into_iter()
            .map(|sentence| view! { <li>{sentence}</li> })
            .collect_view();
        return view! {
            <div data-name="OutboundRules">
                <SectionCard title="Regole" description=RULES_DESCRIPTION>
                    <div class="flex flex-col gap-2 text-sm">
                        {notice}
                        {if empty {
                            view! { <p class="text-muted-foreground">"Nessuna regola: le chiamate escono dal gruppo «altrimenti»."</p> }.into_any()
                        } else {
                            view! { <ol class="flex list-decimal flex-col gap-1 pl-5">{items}</ol> }.into_any()
                        }}
                    </div>
                </SectionCard>
            </div>
        }
        .into_any();
    };
    view! {
        <div data-name="OutboundRules">
            <SectionCard title="Regole" description=RULES_DESCRIPTION>
                <div class="flex flex-col gap-3">
                    {notice}
                    <OutboundRulesForm
                        initial=rules.rules
                        route=route
                        tenant=tenant
                        choices=choices
                        missing_schedules=missing_schedules
                        missing_trunks=missing_trunks
                    />
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Modulo delle regole in uscita: una scheda per regola con le condizioni,
/// il gruppo, su/giù e «Rimuovi», poi «Aggiungi regola» e «Salva regole».
/// Con le regole salvate invariate le schede si riordinano (frecce o
/// trascinamento) e l'ordine si salva subito.
#[component]
fn OutboundRulesForm(
    initial: Vec<OutboundRule>,
    route: String,
    tenant: String,
    choices: OutboundRuleChoices,
    missing_schedules: Vec<String>,
    missing_trunks: Vec<String>,
) -> impl IntoView {
    let save = ServerAction::<OutboundRulesSet>::new();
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
    let parsed = Memo::new(move |_| {
        rows.get()
            .iter()
            .map(RuleRow::rule)
            .collect::<Result<Vec<_>, _>>()
    });
    let complete =
        move || parsed.with(|rules| rules.as_ref().is_ok_and(|rules| rules.len() <= MAX_RULES));
    let json = move || {
        parsed.with(|rules| match rules {
            Ok(rules) => to_json(rules),
            Err(_) => String::new(),
        })
    };
    let saved = StoredValue::new(initial.clone());
    let reorder_action = ServerAction::<OutboundRulesReorder>::new();
    let (reorder_tenant, reorder_route) = (tenant.clone(), route.clone());
    let reorder = Reorder {
        ids: Signal::derive(move || rows.with(|rows| rows.iter().map(|row| row.id).collect())),
        dirty: Signal::derive(move || {
            parsed.with(|rules| saved.with_value(|saved| rules.as_ref() != Ok(saved)))
        }),
        pending: reorder_action.pending().into(),
        run: Callback::new(move |order: Vec<usize>| {
            let rules: Vec<OutboundRule> = saved.with_value(|rules| {
                order
                    .iter()
                    .filter_map(|index| rules.get(*index).cloned())
                    .collect()
            });
            reorder_action.dispatch(OutboundRulesReorder {
                tenant: reorder_tenant.clone(),
                name: reorder_route.clone(),
                rules: to_json(&rules),
            });
        }),
    };
    let reorder_error = move || reorder_action.value().get().and_then(Result::err);
    let missing = StoredValue::new((missing_schedules, missing_trunks));
    let choices = StoredValue::new(choices);
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        rows.update(|rows| rows.push(RuleRow::new(id, &OutboundRule::default())));
    };
    let message = move || field_error(error.get(), "rules");
    let general = move || {
        error
            .get()
            .filter(|error| error.field.as_deref() != Some("rules"))
    };
    let alert_tenant = tenant.clone();
    let reorder_tenant = tenant.clone();
    view! {
        <ActionForm action=save>
            <div class="flex flex-col gap-3" data-name="OutboundRulesEditor">
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="name" value=route />
                <input type="hidden" name="rules" value=initial_json prop:value=json />
                <p class="text-xs text-muted-foreground">{order_hint(reorder)}</p>
                {move || reorder_error().map(|error| view! { <ErrorAlert error=error tenant=reorder_tenant.clone() /> })}
                <RuleZone reorder=reorder>
                    <For each=move || rows.get() key=|row| row.id let:row>
                        <OutboundRuleRow
                            row=row
                            rows=rows
                            choices=choices.get_value()
                            reorder=reorder
                            missing=missing.get_value()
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

/// Scheda di una regola in uscita: condizioni e gruppo di trunk.
#[component]
fn OutboundRuleRow(
    row: RuleRow,
    rows: RwSignal<Vec<RuleRow>>,
    choices: OutboundRuleChoices,
    reorder: Reorder,
    /// Orari e trunk citati che non esistono più.
    missing: (Vec<String>, Vec<String>),
) -> impl IntoView {
    let id = row.id;
    let number = move || {
        rows.with(|rows| rows.iter().position(|other| other.id == id))
            .map_or(0, |index| index + 1)
    };
    let schedule_id = format!("outbound-rule-{id}-schedule");
    let schedules = schedule_choices(
        &choices.schedules,
        &row.schedule.get_untracked(),
        Some("Qualsiasi momento"),
    );
    let text_fields = CONDITION_FIELD_TEXTS
        .iter()
        .map(|FieldText { field, label, example, hint }| {
            let signal = match *field {
                "classes" => row.classes,
                "extensions" => row.extensions,
                _ => row.prefixes,
            };
            let input_id = format!("outbound-rule-{id}-{field}");
            let prefixes = *field == "prefixes";
            let error = move || {
                prefixes
                    .then(|| parse_prefixes(&signal.get()).err())
                    .flatten()
            };
            view! {
                <Field class="gap-1.5" attr:data-field=*field>
                    <FieldLabel html_for=input_id.clone()>{*label}</FieldLabel>
                    <Input id=input_id autocomplete="off" placeholder=format!("es. {example}") bind_value=signal attr:value=signal.get_untracked() />
                    <FieldDescription class="text-xs">{*hint}</FieldDescription>
                    {move || error().map(|message| view! { <FieldError>{message}</FieldError> })}
                </Field>
            }
        })
        .collect_view();
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    let group_message = move || row.group.with(|group| group_error(&group.trunks));
    let (missing_schedules, missing_trunks) = missing;
    let sentence = move || match row.rule() {
        Ok(rule) => {
            let gone = outbound_rule_dangling(&rule, &missing_schedules, &missing_trunks);
            flagged(outbound_rule_sentence(&rule), gone)
        }
        Err(_) => "Correggi i campi segnati per leggere la regola.".to_string(),
    };
    view! {
        <div
            data-name="OutboundRuleRow"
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
            <div class="grid gap-3 md:grid-cols-2">
                <div class="flex flex-col gap-3">
                    <span class="text-sm font-medium">"Se (tutte le condizioni compilate)"</span>
                    <Field class="gap-1.5" attr:data-field="schedule">
                        <FieldLabel html_for=schedule_id.clone()>"Orario"</FieldLabel>
                        <ChoiceSelect id=schedule_id choices=schedules value=row.schedule />
                    </Field>
                    {text_fields}
                </div>
                <div class="flex flex-col gap-3" data-field="group">
                    <span class="text-sm font-medium">"Allora esce da"</span>
                    <TrunkGroupEditor id=format!("outbound-rule-{id}-group") group=row.group trunks=choices.trunks.clone() />
                    {move || group_message().map(|message| view! { <FieldError>{message}</FieldError> })}
                </div>
            </div>
            <p data-name="RuleSentence" class="text-sm text-muted-foreground">
                <span class="font-medium text-foreground">"Si legge: "</span>
                {sentence}
            </p>
        </div>
    }
    .into_any()
}
