//! Registro delle esecuzioni di un attuatore (Fase 5, pezzo 2, spec §14 e
//! §18) o di un instradamento dinamico (pezzo 3, spec §17): la scheda
//! «Esecuzioni» di `/{t}/admin/actuators/{id}` e di
//! `/{t}/admin/dynamic-routes/{id}`. Per gli instradamenti c'è in più la
//! colonna «Ripiego» e la destinazione finale nell'esecuzione aperta.
//!
//! L'elenco (dalla più recente, per sette giorni) si filtra per esito; una
//! riga apre l'esecuzione sopra l'elenco (`?scheda=esecuzioni&esecuzione=…`)
//! con i passi eseguiti. Numeri, URL, corpi e valori delle variabili ci sono solo
//! con `PersonalData: Lettura`: senza, il server li maschera o li toglie e
//! la pagina lo dice.

use crate::actuators as texts;
use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::dynamic_routes as route_texts;
use crate::pages::dashboard::format_restart;
use crate::pages::flow_steps::FlowKind;
use crate::pages::manage::{
    EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, SectionCard, encode_query,
    link_button_class,
};
use crate::scripts as script_texts;
use crate::server::{
    DestinationType, RunDetailView, RunRow, RunStepRow, RunsPage, ui_actuator_run,
    ui_actuator_runs, ui_dynamic_route_run, ui_dynamic_route_runs,
};
use leptos::prelude::*;
use std::sync::Arc;
use yggdrasil_wire::actuators::ScriptRunRow;

/// Valori ammessi del filtro «esito» dell'URL: i codici degli esiti.
pub fn outcome_filter(value: Option<String>) -> String {
    value
        .filter(|value| texts::OUTCOMES.iter().any(|(code, _)| code == value))
        .unwrap_or_default()
}

/// Identificatore di un'esecuzione dall'URL (esadecimale).
pub fn run_id_param(value: Option<String>) -> Option<String> {
    value.filter(|value| {
        !value.is_empty() && value.len() <= 24 && value.chars().all(|c| c.is_ascii_hexdigit())
    })
}

/// La pagina del flusso: `/{t}/admin/actuators/{id}` o
/// `/{t}/admin/dynamic-routes/{id}`.
fn flow_href(kind: FlowKind, tenant: &str, id: &str) -> String {
    match kind {
        FlowKind::Actuator => format!("/{tenant}/admin/actuators/{id}"),
        FlowKind::DynamicRoute => format!("/{tenant}/admin/dynamic-routes/{id}"),
    }
}

fn runs_href(kind: FlowKind, tenant: &str, id: &str, outcome: &str) -> String {
    let mut href = format!("{}?scheda=esecuzioni", flow_href(kind, tenant, id));
    if !outcome.is_empty() {
        href.push_str(&format!("&stato={outcome}"));
    }
    href
}

fn next_href(kind: FlowKind, tenant: &str, id: &str, outcome: &str, cursor: &str) -> String {
    format!(
        "{}&dopo={}",
        runs_href(kind, tenant, id, outcome),
        encode_query(cursor)
    )
}

fn open_href(kind: FlowKind, tenant: &str, id: &str, outcome: &str, run: &str) -> String {
    format!("{}&esecuzione={run}", runs_href(kind, tenant, id, outcome))
}

fn outcome_badge(code: &str) -> AnyView {
    let variant = if texts::outcome_is_bad(code) {
        BadgeVariant::Destructive
    } else {
        BadgeVariant::Secondary
    };
    let label = texts::outcome_label(code);
    view! { <Badge variant=variant>{label}</Badge> }.into_any()
}

fn duration_label(millis: Option<i64>) -> String {
    match millis {
        None => texts::NONE.to_string(),
        Some(millis) if millis < 1000 => format!("{millis} ms"),
        Some(millis) => format!("{:.1} s", millis as f64 / 1000.0),
    }
}

/// La scheda «Esecuzioni»: filtro, elenco e, se scelta, l'esecuzione
/// aperta.
#[component]
pub fn RunsTab(
    tenant: String,
    id: String,
    outcome: String,
    after: String,
    run: Option<String>,
    #[prop(default = FlowKind::Actuator)] kind: FlowKind,
) -> impl IntoView {
    let (t, i, o) = (tenant.clone(), id.clone(), outcome.clone());
    let data = match kind {
        FlowKind::Actuator => OnceResource::new(ui_actuator_runs(t, i, after, o)),
        FlowKind::DynamicRoute => OnceResource::new(ui_dynamic_route_runs(t, i, after, o)),
    };
    let detail = run.clone().map(|run_id| {
        let (t, i) = (tenant.clone(), id.clone());
        match kind {
            FlowKind::Actuator => OnceResource::new(ui_actuator_run(t, i, run_id)),
            FlowKind::DynamicRoute => OnceResource::new(ui_dynamic_route_run(t, i, run_id)),
        }
    });
    let detail_context = (tenant.clone(), id.clone(), outcome.clone());
    view! {
        <div class="flex flex-col gap-3" data-name="RunsTab">
            <Suspense fallback=Loading>
                {move || {
                    let (tenant, id, outcome) = (tenant.clone(), id.clone(), outcome.clone());
                    Suspend::new(async move {
                        match data.await {
                            Ok(page) => {
                                view! { <RunsBody page=page tenant=tenant id=id outcome=outcome kind=kind /> }
                                    .into_any()
                            }
                            Err(error) => {
                                view! { <ErrorAlert error=error tenant=tenant /> }.into_any()
                            }
                        }
                    })
                }}
            </Suspense>
            {detail
                .map(|detail| {
                    let (tenant, id, outcome) = detail_context;
                    view! {
                        <Suspense fallback=Loading>
                            {move || {
                                let (tenant, id, outcome) = (tenant.clone(), id.clone(), outcome.clone());
                                Suspend::new(async move {
                                    match detail.await {
                                        Ok(view) => {
                                            view! { <RunDetail view=view tenant=tenant id=id outcome=outcome kind=kind /> }
                                                .into_any()
                                        }
                                        Err(error) => {
                                            view! { <ErrorAlert error=error tenant=tenant /> }.into_any()
                                        }
                                    }
                                })
                            }}
                        </Suspense>
                    }
                })}
        </div>
    }
    .into_any()
}

#[component]
fn RunsBody(
    page: RunsPage,
    tenant: String,
    id: String,
    outcome: String,
    kind: FlowKind,
) -> impl IntoView {
    let filter = {
        let action = flow_href(kind, &tenant, &id);
        let current = outcome.clone();
        let value = RwSignal::new(outcome.clone());
        let on_change =
            Callback::new(move |event: leptos::ev::Event| value.set(event_target_value(&event)));
        let mut options = vec![(String::new(), texts::RUN_FILTER_ALL.to_string())];
        options.extend(
            texts::OUTCOMES
                .iter()
                .map(|(code, label)| ((*code).to_string(), (*label).to_string())),
        );
        let items = options
            .into_iter()
            .map(|(code, label)| {
                let chosen = code == current;
                view! {
                    <option value=code selected=chosen>
                        {label}
                    </option>
                }
            })
            .collect_view();
        view! {
            <form method="get" action=action class="flex items-center gap-2" data-name="RunsFilter">
                <input type="hidden" name="scheda" value="esecuzioni" />
                <div class="w-64">
                    <SelectNative id="runs-outcome" name="stato" value=value.read_only() on_change=on_change>
                        {items}
                    </SelectNative>
                </div>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="submit">
                    "Filtra"
                </Button>
            </form>
        }
    };
    let note = (!page.personal_data).then(|| {
        view! {
            <Alert attr:role="status" attr:data-name="RunsMasked">
                <AlertDescription>{texts::RUN_PERSONAL_NOTE}</AlertDescription>
            </Alert>
        }
    });
    let next = page.next_after.clone().map(|cursor| {
        let href = next_href(kind, &tenant, &id, &outcome, &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let grid = if page.items.is_empty() {
        view! { <EmptyState title=texts::NO_RUNS_TITLE description=texts::NO_RUNS_DESCRIPTION /> }
            .into_any()
    } else {
        let mut columns = vec![
            GridColumn::new("started", texts::COL_STARTED, 200)
                .primary()
                .class("tabular-nums"),
            GridColumn::new("outcome", texts::COL_OUTCOME, 220),
        ];
        // Gli instradamenti dicono se la chiamata è andata al ripiego.
        if kind == FlowKind::DynamicRoute {
            columns.push(GridColumn::new("fallback", route_texts::COL_FALLBACK, 100));
        }
        columns.extend([
            GridColumn::new("duration", texts::COL_DURATION, 100).class("tabular-nums"),
            GridColumn::new("caller", texts::COL_CALLER, 170).class("font-mono"),
            GridColumn::new("dialed", texts::COL_DIALED, 170).class("font-mono"),
        ]);
        let cell = Arc::new(|row: &RunRow, column: &'static str| match column {
            "started" => format_restart(row.started_at).into_any(),
            "outcome" => outcome_badge(&row.outcome),
            "fallback" if row.fallback => view! {
                <Badge variant=BadgeVariant::Outline>{route_texts::FALLBACK_YES}</Badge>
            }
            .into_any(),
            "fallback" => texts::NONE.into_any(),
            "duration" => duration_label(row.duration_ms).into_any(),
            "caller" => row
                .caller_number
                .clone()
                .unwrap_or_else(|| texts::NONE.to_string())
                .into_any(),
            _ => row
                .dialed
                .clone()
                .unwrap_or_else(|| texts::NONE.to_string())
                .into_any(),
        });
        let key = Arc::new(|row: &RunRow| row.id.clone());
        let href = {
            let (tenant, id, outcome) = (tenant.clone(), id.clone(), outcome.clone());
            Arc::new(move |row: &RunRow| Some(open_href(kind, &tenant, &id, &outcome, &row.id)))
        };
        view! {
            <ListGrid
                label="Esecuzioni"
                columns=columns
                rows=Signal::stored(page.items)
                row_key=key
                cell=cell
                row_href=href
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        {filter}
        {note}
        {grid}
        {next}
    }
    .into_any()
}

/// Una voce di sola lettura: etichetta e valore.
#[component]
fn Fact(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-0.5">
            <span class="text-xs text-muted-foreground">{label}</span>
            <span class="text-sm">{children()}</span>
        </div>
    }
    .into_any()
}

/// L'esecuzione aperta: dati generali e passi eseguiti.
#[component]
fn RunDetail(
    view: RunDetailView,
    tenant: String,
    id: String,
    outcome: String,
    kind: FlowKind,
) -> impl IntoView {
    let run = view.run;
    let summary = run.summary;
    let fallback = summary.fallback;
    let destination = run.destination.map(|destination| {
        view! {
            <Fact label=texts::RUN_DESTINATION>
                {destination_text(destination.kind.as_storage_str(), &destination.number)}
            </Fact>
        }
    });
    let fallback = (kind == FlowKind::DynamicRoute).then(|| {
        let label = if fallback {
            route_texts::FALLBACK_YES
        } else {
            texts::NONE
        };
        view! { <Fact label=route_texts::COL_FALLBACK>{label}</Fact> }
    });
    let error = run.error.map(|error| {
        let step = texts::step_path_label(&error.step);
        view! {
            <Fact label=texts::RUN_ERROR>
                {format!("{} ({})", texts::error_label(&error.code), step)}
            </Fact>
        }
    });
    let ended = run.ended_at.map(|at| {
        view! { <Fact label=texts::RUN_ENDED>{format_restart(at.0.div_euclid(1000))}</Fact> }
    });
    let started = summary.started_at.map_or_else(
        || texts::NONE.to_string(),
        |at| format_restart(at.0.div_euclid(1000)),
    );
    let steps = if run.steps.is_empty() {
        view! { <p class="text-sm text-muted-foreground">{texts::RUN_NO_STEPS}</p> }.into_any()
    } else {
        let rows = run
            .steps
            .iter()
            .map(|step| step_row(step, view.personal_data, &tenant))
            .collect_view();
        view! {
            <TableWrapper>
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{texts::RUN_COL_STEP}</TableHead>
                            <TableHead>{texts::RUN_COL_TYPE}</TableHead>
                            <TableHead>{texts::RUN_COL_RESULT}</TableHead>
                            <TableHead>{texts::RUN_COL_DURATION}</TableHead>
                            <TableHead>{texts::RUN_COL_DETAIL}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            </TableWrapper>
        }
        .into_any()
    };
    let close = runs_href(kind, &tenant, &id, &outcome);
    view! {
        <div data-name="RunDetail">
            <SectionCard title=texts::RUN_TITLE>
                <div class="flex flex-col gap-4">
                    <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                        <Fact label=texts::COL_OUTCOME>{outcome_badge(&summary.outcome)}</Fact>
                        <Fact label=texts::COL_STARTED>{started}</Fact>
                        {ended}
                        <Fact label=texts::COL_DURATION>{duration_label(summary.duration_ms)}</Fact>
                        <Fact label=texts::COL_CALLER>
                            {summary.caller_number.unwrap_or_else(|| texts::NONE.to_string())}
                        </Fact>
                        <Fact label=texts::COL_DIALED>
                            {summary.dialed.unwrap_or_else(|| texts::NONE.to_string())}
                        </Fact>
                        <Fact label=texts::RUN_CALL_ID>{run.call_id}</Fact>
                        {fallback}
                        {destination}
                        {error}
                    </div>
                    <h3 class="text-sm font-semibold">{texts::RUN_STEPS_TITLE}</h3>
                    {steps}
                    <div>
                        <a href=close rel="external" class=link_button_class(ButtonVariant::Outline)>
                            {texts::BACK_TO_RUNS}
                        </a>
                    </div>
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Una destinazione del registro in italiano («Coda 600»); un tipo che il
/// pannello non conosce resta col suo codice.
fn destination_text(kind: &str, number: &str) -> String {
    let label = DestinationType::from_value(kind).map_or(kind, |kind| kind.label());
    if number.is_empty() {
        label.to_string()
    } else {
        format!("{label} {number}")
    }
}

/// La voce `script` di un passo eseguito (spec degli script, §19): nome e
/// revisione con il collegamento allo script, richieste, operazioni sui
/// database (pezzo 6, §22), righe di log ed errore. URL, righe, testo SQL e
/// messaggi arrivano `null` senza `PersonalData: Lettura`: la pagina lo
/// dice.
fn script_detail(script: &ScriptRunRow, tenant: &str) -> AnyView {
    let href = format!("/{tenant}/admin/scripts/{}", script.id);
    let label = script_texts::run_script_label(&script.name, script.revision);
    let language = script_texts::run_language_label(&script.language);
    let requests = (!script.http.is_empty()).then(|| {
        let items = script
            .http
            .iter()
            .map(|http| {
                let outcome = match (http.status, &http.error) {
                    (Some(status), _) => format!(" → {status}"),
                    (None, Some(code)) => format!(" → {}", texts::error_label(code)),
                    (None, None) => String::new(),
                };
                let bytes = http
                    .bytes
                    .map_or_else(String::new, |bytes| format!(", {bytes} byte"));
                let credential = http
                    .credential
                    .as_deref()
                    .map_or_else(String::new, |name| format!(", credenziale {name}"));
                let url = http.url.as_deref().unwrap_or(texts::RUN_URL_HIDDEN);
                view! {
                    <li class="font-mono text-xs">
                        {format!("{} {url}{outcome}{bytes}{credential}", http.method)}
                    </li>
                }
            })
            .collect_view();
        view! {
            <div>
                <span class="text-xs text-muted-foreground">{script_texts::RUN_HTTP}</span>
                <ul class="flex flex-col gap-0.5">{items}</ul>
            </div>
        }
    });
    let database = (!script.db.is_empty()).then(|| db_operations(&script.db));
    let logs = match &script.logs {
        Some(logs) if logs.is_empty() => None,
        Some(logs) => {
            let text = logs
                .iter()
                .map(|line| format!("[{}] {}", line.level, line.text))
                .collect::<Vec<_>>()
                .join("\n");
            Some(
                view! {
                    <div>
                        <span class="text-xs text-muted-foreground">{script_texts::RUN_LOGS}</span>
                        <pre class="max-h-40 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-xs whitespace-pre-wrap">
                            {text}
                        </pre>
                    </div>
                }
                .into_any(),
            )
        }
        None => Some(
            view! { <p class="text-xs text-muted-foreground">{script_texts::RUN_LOGS_HIDDEN}</p> }
                .into_any(),
        ),
    };
    let error = script.error.as_ref().map(|error| {
        let mut text = script_texts::error_kind_label(&error.kind);
        if let Some(line) = error.line {
            text.push_str(&format!(" (riga {line})"));
        }
        if let Some(message) = &error.message {
            text.push_str(&format!(": {message}"));
        }
        view! { <p class="text-xs">{format!("{}: {text}", script_texts::RUN_SCRIPT_ERROR)}</p> }
    });
    view! {
        <div class="flex flex-col gap-1" data-name="ScriptRun">
            <div class="flex flex-wrap items-center gap-2">
                <a href=href rel="external" class="text-sm underline underline-offset-4">
                    {label}
                </a>
                <Badge variant=BadgeVariant::Outline attr:data-name="ScriptLanguage">
                    {language}
                </Badge>
            </div>
            {requests}
            {database}
            {logs}
            {error}
        </div>
    }
    .into_any()
}

/// La tabella delle operazioni `db` di uno script: permesso e motore,
/// operazione con il verbo, esito senza valori, durata e, solo con
/// `PersonalData: Lettura`, il testo mascherato e il messaggio del
/// database.
fn db_operations(ops: &[yggdrasil_wire::actuators::ScriptDbRow]) -> AnyView {
    let hidden = ops
        .iter()
        .all(|op| op.sql.is_none() && op.message.is_none());
    let rows = ops
        .iter()
        .map(|op| {
            let text = [op.sql.clone(), op.message.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" — ");
            let grant = format!("{} ({})", op.grant, script_texts::engine_name(&op.engine));
            let operation = format!("{} {}", op.op, op.verb);
            let result = script_texts::db_result_label(op);
            let duration = format!("{} ms", op.duration_ms);
            view! {
                <TableRow>
                    <TableCell>{grant}</TableCell>
                    <TableCell class="font-mono text-xs">{operation}</TableCell>
                    <TableCell class="text-xs">{result}</TableCell>
                    <TableCell class="tabular-nums">{duration}</TableCell>
                    <TableCell class="max-w-80 font-mono text-xs whitespace-pre-wrap break-all">{text}</TableCell>
                </TableRow>
            }
        })
        .collect_view();
    let note = hidden.then(|| {
        view! { <p class="text-xs text-muted-foreground">{script_texts::RUN_DB_HIDDEN}</p> }
    });
    view! {
        <div class="flex flex-col gap-1" data-name="ScriptDbOps">
            <span class="text-xs text-muted-foreground">{script_texts::RUN_DB}</span>
            <TableWrapper>
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{script_texts::COL_DB_GRANT}</TableHead>
                            <TableHead>{script_texts::COL_DB_OPERATION}</TableHead>
                            <TableHead>{script_texts::COL_DB_RESULT}</TableHead>
                            <TableHead>{script_texts::COL_DB_DURATION}</TableHead>
                            <TableHead>{script_texts::COL_DB_TEXT}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            </TableWrapper>
            {note}
        </div>
    }
    .into_any()
}

/// Una riga di un passo eseguito, con richiesta, risposta e variabili.
fn step_row(step: &RunStepRow, personal_data: bool, tenant: &str) -> AnyView {
    let result_variant = match step.result.as_str() {
        "ok" => BadgeVariant::Secondary,
        "handled_error" | "cancelled" => BadgeVariant::Outline,
        _ => BadgeVariant::Destructive,
    };
    let mut detail: Vec<AnyView> = Vec::new();
    if let Some(error) = &step.error {
        detail.push(view! { <p>{texts::error_label(error)}</p> }.into_any());
    }
    if let Some(branch) = &step.branch {
        let label = if branch == "then" {
            texts::BRANCH_THEN
        } else {
            texts::BRANCH_ELSE
        };
        let results = step
            .condition_results
            .iter()
            .map(|ok| if *ok { "vera" } else { "falsa" })
            .collect::<Vec<_>>()
            .join(", ");
        detail.push(
            view! { <p>{format!("{}: {label} ({results})", texts::RUN_BRANCH)}</p> }.into_any(),
        );
    }
    if let Some(http) = &step.http {
        let status = http
            .status
            .map_or_else(String::new, |status| format!(" → {status}"));
        let bytes = http
            .bytes
            .map_or_else(String::new, |bytes| format!(", {bytes} byte"));
        detail.push(
            view! { <p class="font-mono text-xs">{format!("{} {}{status}{bytes}", http.method, http.url.as_deref().unwrap_or(texts::RUN_URL_HIDDEN))}</p> }
                .into_any(),
        );
        if personal_data {
            for (title, body) in [
                (texts::RUN_REQUEST, &http.request_body),
                (texts::RUN_RESPONSE, &http.response_body),
            ] {
                if let Some(body) = body {
                    detail.push(
                        view! {
                            <div>
                                <span class="text-xs text-muted-foreground">{title}</span>
                                <pre class="max-h-40 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-xs whitespace-pre-wrap">
                                    {body.clone()}
                                </pre>
                            </div>
                        }
                        .into_any(),
                    );
                }
            }
        }
    }
    if let Some(script) = &step.script {
        detail.push(script_detail(script, tenant));
    }
    if !step.vars.is_empty() {
        let vars = step
            .vars
            .iter()
            .map(|var| {
                format!(
                    "{} = {}",
                    var.name,
                    var.value
                        .clone()
                        .unwrap_or_else(|| texts::MASKED.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        detail.push(
            view! { <p class="text-xs">{format!("{}: {vars}", texts::RUN_VARS)}</p> }.into_any(),
        );
    }
    let path = texts::step_path_label(&step.path);
    let kind = texts::step_kind_label(&step.kind);
    let result = texts::result_label(&step.result);
    let duration = duration_label(Some(step.duration_ms));
    view! {
        <TableRow>
            <TableCell>{path}</TableCell>
            <TableCell>{kind}</TableCell>
            <TableCell>
                <Badge variant=result_variant>{result}</Badge>
            </TableCell>
            <TableCell class="tabular-nums">{duration}</TableCell>
            <TableCell>{detail}</TableCell>
        </TableRow>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_come_from_closed_lists() {
        assert_eq!(outcome_filter(Some("failed".to_string())), "failed");
        assert_eq!(outcome_filter(Some("<x>".to_string())), "");
        assert_eq!(outcome_filter(None), "");
        assert_eq!(
            run_id_param(Some("6760a1b2c3d4e5f607182930".to_string())).as_deref(),
            Some("6760a1b2c3d4e5f607182930")
        );
        assert_eq!(run_id_param(Some("zz".to_string())), None);
        assert_eq!(run_id_param(Some(String::new())), None);
    }

    #[test]
    fn links_keep_the_filter() {
        let actuator = FlowKind::Actuator;
        assert_eq!(
            runs_href(actuator, "acme", "a1", "failed"),
            "/acme/admin/actuators/a1?scheda=esecuzioni&stato=failed"
        );
        assert_eq!(
            open_href(actuator, "acme", "a1", "", "r1"),
            "/acme/admin/actuators/a1?scheda=esecuzioni&esecuzione=r1"
        );
        assert_eq!(
            next_href(actuator, "acme", "a1", "", "1 2"),
            "/acme/admin/actuators/a1?scheda=esecuzioni&dopo=1%202"
        );
        assert_eq!(
            runs_href(FlowKind::DynamicRoute, "acme", "r1", ""),
            "/acme/admin/dynamic-routes/r1?scheda=esecuzioni"
        );
    }

    #[test]
    fn destinations_read_in_italian() {
        assert_eq!(destination_text("queue", "600"), "Coda 600");
        assert_eq!(destination_text("hangup", ""), "Riaggancia");
        assert_eq!(destination_text("altro", "1"), "altro 1");
    }

    #[test]
    fn durations_read_in_ms_or_seconds() {
        assert_eq!(duration_label(None), "—");
        assert_eq!(duration_label(Some(250)), "250 ms");
        assert_eq!(duration_label(Some(1500)), "1.5 s");
    }
}
