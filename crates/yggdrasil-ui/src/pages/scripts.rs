//! Script (Fase 5, pezzo 4a, spec degli script §23): `/{t}/admin/scripts`
//! (elenco, gruppo «Automazioni», `Scripts: Elenco`) e
//! `/{t}/admin/scripts/{id}` (pagina di uno script, anche `new`, con le
//! schede «Codice», «Permessi» e «Uso»).
//!
//! In cima a entrambe, se l'ultima sonda non ha confermato l'isolamento,
//! l'avviso non chiudibile [`SandboxAlert`] (lo stesso dell'editor dei
//! passi). Le credenziali e gli host che citano si cambiano solo con
//! `Vault: Scrittura`: senza, si vedono in sola lettura con una nota. La
//! «Card» «Programmi» (pezzo 4b) ha una riga per richiesta, con lo stato e
//! la nota della piattaforma.
//!
//! La card «Database» (pezzo 6, spec dei database §26) ha una riga per
//! permesso: nome, segreto di tipo `database` e host presi dalle righe di
//! rete con lo schema di un motore. Come le credenziali, si cambia solo con
//! `Vault: Scrittura`. Il riquadro «Libreria» documenta `db` in breve.
//!
//! Nessuna pagina esegue uno script («Verifica» compila soltanto) né
//! mostra il valore di una credenziale: un permesso porta solo
//! l'identificatore del segreto.

use crate::actuators as step_texts;
use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::components::ui::textarea::Textarea;
use crate::pages::flow_steps::{AreaRow, ChoiceRow, TextRow};
use crate::pages::manage::{
    DestructiveAlert, EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice,
    SectionCard, SuccessNotice, WarningAlert, encode_query, field_error, general_error,
    link_button_class, notice, tab_of, use_hydrated,
};
use crate::pages::users::{RowDialogButton, RowDialogKey};
use crate::pages::{ConfirmActionDialog, PageHeader, TenantShell, go, path_param};
use crate::scripts as texts;
use crate::server::{
    ArgRule, CredentialGrant, CredentialMode, DatabaseGrant, ExecGrant, ExecGrantView, GrantStatus,
    NetworkGrant, SandboxView, Scheme, ScriptCheck, ScriptEditorView, ScriptInput,
    ScriptPatchInput, ScriptRow, ScriptSaved, ScriptsPage, SecretChoice, StepIssueRow,
    ui_script_check, ui_script_create, ui_script_delete, ui_script_get, ui_script_update,
    ui_scripts_list,
};
use icons::{Plus, Trash2};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use yggdrasil_wire::scripts::Language;

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn scripts_notice(outcome: Option<String>) -> Option<&'static str> {
    notice(
        outcome,
        &[
            ("creato", "Script creato."),
            ("salvato", "Script salvato."),
            ("eliminato", "Script eliminato."),
        ],
    )
}

fn list_href(tenant: &str) -> String {
    format!("/{tenant}/admin/scripts")
}

fn detail_href(tenant: &str, id: &str, tab: &str, outcome: &str) -> String {
    format!("{}/{id}?scheda={tab}&esito={outcome}", list_href(tenant))
}

fn next_href(tenant: &str, cursor: &str) -> String {
    format!("{}?dopo={}", list_href(tenant), encode_query(cursor))
}

fn row_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

// ------------------------------------------------------------ isolamento ----

/// L'avviso dell'isolamento (§10.6): sempre visibile, senza chiusura,
/// quando l'ultima sonda non ha confermato Landlock e seccomp.
#[component]
pub fn SandboxAlert(sandbox: SandboxView) -> impl IntoView {
    (!sandbox.available).then(|| {
        let reason = sandbox
            .reason
            .as_deref()
            .map(|reason| view! { <p class="text-xs">{texts::sandbox_reason(reason)}</p> });
        view! {
            <DestructiveAlert attr:role="alert" attr:data-name="SandboxAlert">
                <AlertTitle>{texts::SANDBOX_TITLE}</AlertTitle>
                <AlertDescription>{texts::SANDBOX_TEXT}</AlertDescription>
                {reason}
            </DestructiveAlert>
        }
    })
}

// ---------------------------------------------------------------- elenco ----

/// Pagina «Script».
#[component]
pub fn ScriptsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = scripts_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let data = OnceResource::new(ui_scripts_list(tenant.clone(), after));
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! { <ScriptsBody view=view tenant=tenant notice=notice /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::TITLE description=texts::DESCRIPTION />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

fn grant_badges(row: &ScriptRow) -> AnyView {
    let badge = |label: String, count: u32| {
        let variant = if count == 0 {
            BadgeVariant::Outline
        } else {
            BadgeVariant::Secondary
        };
        view! { <Badge variant=variant>{label}</Badge> }
    };
    view! {
        <span class="flex flex-wrap gap-1">
            {badge(texts::network_badge(row.network_count), row.network_count)}
            {badge(texts::credentials_badge(row.credential_count), row.credential_count)}
            {badge(texts::programs_badge(row.exec_count), row.exec_count)}
            {badge(texts::databases_badge(row.database_count), row.database_count)}
        </span>
    }
    .into_any()
}

#[component]
fn ScriptsBody(view: ScriptsPage, tenant: String, notice: Option<&'static str>) -> impl IntoView {
    let can_write = view.can_write;
    let actions = can_write.then(|| {
        view! {
            <a
                href=format!("{}/new", list_href(&tenant))
                rel="external"
                class=link_button_class(ButtonVariant::Default)
                data-script-action="new"
            >
                <Plus />
                {texts::NEW_SCRIPT}
            </a>
        }
        .into_any()
    });
    let dialogs = can_write.then(|| {
        view.items
            .iter()
            .map(|row| view! { <DeleteScriptDialog tenant=tenant.clone() row=row.clone() /> })
            .collect_view()
    });
    let next = view.next_after.clone().map(|cursor| {
        let href = next_href(&tenant, &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {step_texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let columns = vec![
        GridColumn::new("name", texts::COL_NAME, 240)
            .primary()
            .class("font-mono")
            .grow(),
        GridColumn::new("language", texts::COL_LANGUAGE, 120),
        GridColumn::new("grants", texts::COL_GRANTS, 330),
        GridColumn::new("used", texts::COL_USED_BY, 120),
    ];
    let cell = Arc::new(|row: &ScriptRow, column: &'static str| match column {
        "name" => {
            let (name, description) = (row.name.clone(), row.description.clone());
            view! {
                <span class="truncate font-medium" title=description>
                    {name}
                </span>
            }
            .into_any()
        }
        "language" => {
            let name = texts::language_name(row.language);
            view! { <Badge variant=BadgeVariant::Outline>{name}</Badge> }.into_any()
        }
        "grants" => grant_badges(row),
        _ => {
            let variant = if row.used_by_count == 0 {
                BadgeVariant::Outline
            } else {
                BadgeVariant::Secondary
            };
            let label = texts::used_by_badge(row.used_by_count);
            view! { <Badge variant=variant>{label}</Badge> }.into_any()
        }
    });
    let key = Arc::new(|row: &ScriptRow| row.id.clone());
    let href = {
        let tenant = tenant.clone();
        Arc::new(move |row: &ScriptRow| Some(format!("{}/{}", list_href(&tenant), row.id)))
    };
    let actions_cell = Arc::new(|row: &ScriptRow| {
        view! {
            <div class="flex items-center justify-end gap-1">
                <RowDialogButton
                    key=row_key("delete", &row.id)
                    title=step_texts::DELETE
                    variant=ButtonVariant::Destructive
                >
                    <Trash2 />
                </RowDialogButton>
            </div>
        }
        .into_any()
    });
    let grid = if view.items.is_empty() {
        view! { <EmptyState title=texts::EMPTY_TITLE description=texts::EMPTY_DESCRIPTION /> }
            .into_any()
    } else if can_write {
        view! {
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(view.items)
                row_key=key
                cell=cell
                row_href=href
                actions=actions_cell
                actions_width=70
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(view.items)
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
        <PageHeader title=texts::TITLE description=texts::DESCRIPTION actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <SandboxAlert sandbox=view.sandbox />
        <NoScriptNotice />
        <div class="-mt-3 h-0" data-name="ScriptDialogs">{dialogs}</div>
        {grid}
        {next}
    }
    .into_any()
}

/// «Elimina» dall'elenco, con conferma; chi usa lo script arriva
/// nell'avviso come elenco.
#[component]
fn DeleteScriptDialog(tenant: String, row: ScriptRow) -> impl IntoView {
    let delete = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            async move { ui_script_delete(tenant, id).await }
        })
    };
    let href = format!("{}?esito=eliminato", list_href(&tenant));
    let question = format!("{} {}?", step_texts::DELETE, row.name);
    view! {
        <ConfirmActionDialog
            title=question
            description=Some(texts::DELETE_DESCRIPTION)
            action=delete
            done_href=href
            tenant=tenant
            confirm=step_texts::DELETE
        >
            <RowDialogKey key=row_key("delete", &row.id) />
        </ConfirmActionDialog>
    }
    .into_any()
}

// -------------------------------------------------------------- dettaglio ----

/// Pagina di uno script (o di uno nuovo, `new`).
#[component]
pub fn ScriptDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let id = path_param("id");
    let query = use_query_map().read_untracked();
    let notice = scripts_notice(query.get("esito"));
    let tab = tab_of(&texts::TABS, query.get("scheda").as_deref(), |_| true);
    let data = OnceResource::new(ui_script_get(tenant.clone(), id));
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! { <ScriptEditor view=view tenant=tenant tab=tab notice=notice /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::TITLE description=texts::DESCRIPTION />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Una riga dei permessi di rete.
#[derive(Clone, Copy)]
struct NetRow {
    key: u32,
    scheme: RwSignal<String>,
    host: RwSignal<String>,
    port: RwSignal<String>,
    /// Host citato da una credenziale, senza `Vault: Scrittura`: non si
    /// cambia né si toglie.
    locked: bool,
}

impl NetRow {
    fn new(key: u32, grant: &NetworkGrant, locked: bool) -> Self {
        Self {
            key,
            scheme: RwSignal::new(scheme_code(grant.scheme).to_string()),
            host: RwSignal::new(grant.host.clone()),
            port: RwSignal::new(grant.port.map(|port| port.to_string()).unwrap_or_default()),
            locked,
        }
    }
}

/// Una regola di argomento di un programma.
#[derive(Clone, Copy)]
struct ArgRow {
    key: u32,
    kind: RwSignal<String>,
    value: RwSignal<String>,
}

impl ArgRow {
    fn new(key: u32, rule: &ArgRule) -> Self {
        let (kind, value) = match rule {
            ArgRule::Literal(text) => ("literal", text.clone()),
            ArgRule::Pattern(pattern) => ("pattern", pattern.clone()),
        };
        Self {
            key,
            kind: RwSignal::new(kind.to_string()),
            value: RwSignal::new(value),
        }
    }
}

/// Un percorso in lettura di un programma.
#[derive(Clone, Copy)]
struct PathRow {
    key: u32,
    value: RwSignal<String>,
}

/// Una richiesta di programma: i campi della riga e, per una già salvata,
/// lo stato e la nota della piattaforma.
#[derive(Clone, Copy)]
struct ExecRow {
    key: u32,
    name: RwSignal<String>,
    path: RwSignal<String>,
    reason: RwSignal<String>,
    args: RwSignal<Vec<ArgRow>>,
    read_paths: RwSignal<Vec<PathRow>>,
    /// Stato letto dal server (`None`: riga nuova, non ancora salvata).
    status: Option<GrantStatus>,
    note: StoredValue<Option<String>>,
    /// La richiesta com'è salvata, per accorgersi di una modifica.
    original: StoredValue<Option<ExecGrant>>,
}

impl ExecRow {
    fn new(take_key: &impl Fn() -> u32, view: &ExecGrantView) -> Self {
        let grant = &view.request;
        Self {
            key: take_key(),
            name: RwSignal::new(grant.name.clone()),
            path: RwSignal::new(grant.path.clone()),
            reason: RwSignal::new(grant.reason.clone()),
            args: RwSignal::new(
                grant
                    .args
                    .iter()
                    .map(|rule| ArgRow::new(take_key(), rule))
                    .collect(),
            ),
            read_paths: RwSignal::new(
                grant
                    .read_paths
                    .iter()
                    .map(|path| PathRow {
                        key: take_key(),
                        value: RwSignal::new(path.clone()),
                    })
                    .collect(),
            ),
            status: Some(view.status),
            note: StoredValue::new(view.note.clone()),
            original: StoredValue::new(Some(view.request.clone())),
        }
    }

    fn blank(key: u32) -> Self {
        Self {
            key,
            name: RwSignal::new(String::new()),
            path: RwSignal::new(String::new()),
            reason: RwSignal::new(String::new()),
            args: RwSignal::new(Vec::new()),
            read_paths: RwSignal::new(Vec::new()),
            status: None,
            note: StoredValue::new(None),
            original: StoredValue::new(None),
        }
    }

    fn grant(&self) -> ExecGrant {
        self.read(false)
    }

    /// I campi come richiesta; con `tracked` la lettura è reattiva.
    fn read(&self, tracked: bool) -> ExecGrant {
        let text = |signal: RwSignal<String>| {
            if tracked {
                signal.get()
            } else {
                signal.get_untracked()
            }
        };
        let args = if tracked {
            self.args.get()
        } else {
            self.args.get_untracked()
        };
        let read_paths = if tracked {
            self.read_paths.get()
        } else {
            self.read_paths.get_untracked()
        };
        ExecGrant {
            name: text(self.name).trim().to_string(),
            path: text(self.path).trim().to_string(),
            args: args
                .iter()
                .map(|arg| {
                    let value = text(arg.value);
                    if text(arg.kind) == "pattern" {
                        ArgRule::Pattern(value)
                    } else {
                        ArgRule::Literal(value)
                    }
                })
                .collect(),
            read_paths: read_paths
                .iter()
                .map(|row| text(row.value).trim().to_string())
                .filter(|path| !path.is_empty())
                .collect(),
            reason: text(self.reason).trim().to_string(),
        }
    }

    /// La riga salvata è stata cambiata (l'approvazione decadrà al salvataggio).
    fn edited(&self) -> bool {
        self.original
            .get_value()
            .is_some_and(|original| original != self.read(true))
    }
}

/// Le richieste di programmi dai campi.
fn exec_of(rows: &[ExecRow]) -> Vec<ExecGrant> {
    rows.iter().map(ExecRow::grant).collect()
}

/// Una riga dei permessi di credenziale.
#[derive(Clone, Copy)]
struct CredRow {
    key: u32,
    name: RwSignal<String>,
    secret_id: RwSignal<String>,
    mode: RwSignal<String>,
    header_name: RwSignal<String>,
    param: RwSignal<String>,
    hosts: RwSignal<Vec<String>>,
}

impl CredRow {
    fn new(key: u32, grant: &CredentialGrant) -> Self {
        let (mode, header_name, param) = match &grant.mode {
            CredentialMode::Bearer => ("bearer", String::new(), String::new()),
            CredentialMode::Basic => ("basic", String::new(), String::new()),
            CredentialMode::Header { header_name } => {
                ("header", header_name.clone(), String::new())
            }
            CredentialMode::Query { param } => ("query", String::new(), param.clone()),
        };
        Self {
            key,
            name: RwSignal::new(grant.name.clone()),
            secret_id: RwSignal::new(grant.secret_id.clone()),
            mode: RwSignal::new(mode.to_string()),
            header_name: RwSignal::new(header_name),
            param: RwSignal::new(param),
            hosts: RwSignal::new(grant.hosts.clone()),
        }
    }

    fn grant(&self) -> CredentialGrant {
        let mode = match self.mode.get_untracked().as_str() {
            "basic" => CredentialMode::Basic,
            "header" => CredentialMode::Header {
                header_name: self.header_name.get_untracked().trim().to_string(),
            },
            "query" => CredentialMode::Query {
                param: self.param.get_untracked().trim().to_string(),
            },
            _ => CredentialMode::Bearer,
        };
        CredentialGrant {
            name: self.name.get_untracked().trim().to_string(),
            secret_id: self.secret_id.get_untracked().trim().to_string(),
            mode,
            hosts: self.hosts.get_untracked(),
        }
    }
}

/// Una riga dei permessi di database (pezzo 6).
#[derive(Clone, Copy)]
struct DbRow {
    key: u32,
    name: RwSignal<String>,
    secret_id: RwSignal<String>,
    hosts: RwSignal<Vec<String>>,
}

impl DbRow {
    fn new(key: u32, grant: &DatabaseGrant) -> Self {
        Self {
            key,
            name: RwSignal::new(grant.name.clone()),
            secret_id: RwSignal::new(grant.secret_id.clone()),
            hosts: RwSignal::new(grant.hosts.clone()),
        }
    }

    fn grant(&self) -> DatabaseGrant {
        DatabaseGrant {
            name: self.name.get_untracked().trim().to_string(),
            secret_id: self.secret_id.get_untracked().trim().to_string(),
            hosts: self.hosts.get_untracked(),
        }
    }
}

/// Lo schema dal nome del JSON, l'inverso di [`scheme_code`]: un permesso si
/// rilegge sempre con lo schema che aveva, mai riscritto in `https`.
fn scheme_of(code: &str) -> Option<Scheme> {
    serde_json::from_value(serde_json::Value::String(code.to_string())).ok()
}

fn scheme_code(scheme: Scheme) -> &'static str {
    match scheme {
        Scheme::Https => "https",
        Scheme::Http => "http",
        // Schemi dei database (pezzo 6).
        Scheme::Postgres => "postgres",
        Scheme::Mysql => "mysql",
        Scheme::Mssql => "mssql",
        Scheme::Mongodb => "mongodb",
    }
}

/// I permessi di rete dai campi; una porta non numerica è una riga
/// d'errore, come quelle del server.
fn network_of(rows: &[NetRow]) -> Result<Vec<NetworkGrant>, Vec<StepIssueRow>> {
    let mut grants = Vec::new();
    let mut issues = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let port = row.port.get_untracked();
        let port = port.trim();
        let port = if port.is_empty() {
            None
        } else if let Ok(port) = port.parse::<u16>() {
            Some(port)
        } else {
            issues.push(StepIssueRow {
                path: format!("network.{index}.port"),
                message: "porta non valida".to_string(),
            });
            continue;
        };
        let Some(scheme) = scheme_of(&row.scheme.get_untracked()) else {
            issues.push(StepIssueRow {
                path: format!("network.{index}.scheme"),
                message: "schema non valido".to_string(),
            });
            continue;
        };
        grants.push(NetworkGrant {
            host: row.host.get_untracked().trim().to_string(),
            scheme,
            port,
        });
    }
    if issues.is_empty() {
        Ok(grants)
    } else {
        Err(issues)
    }
}

/// La descrizione di un permesso di rete in sola lettura.
fn network_text(grant: &NetworkGrant) -> String {
    match grant.port {
        Some(port) => format!("{}://{}:{port}", scheme_code(grant.scheme), grant.host),
        None => format!("{}://{}", scheme_code(grant.scheme), grant.host),
    }
}

/// Un permesso di database in sola lettura: nome, segreto (per nome, se
/// chi guarda vede il portafoglio) e host. Mai il valore.
fn database_text(grant: &DatabaseGrant, secrets: Option<&[SecretChoice]>) -> String {
    let secret = secrets
        .and_then(|secrets| secrets.iter().find(|secret| secret.id == grant.secret_id))
        .map_or_else(|| grant.secret_id.clone(), |secret| secret.name.clone());
    texts::database_text(&grant.name, &secret, &grant.hosts)
}

/// La porta proposta per lo schema di una riga (segnaposto del campo).
fn port_placeholder(scheme: &str) -> String {
    scheme_of(scheme)
        .map(texts::scheme_port)
        .unwrap_or_default()
}

/// Una credenziale in sola lettura: nome, modalità, segreto e host.
fn credential_text(grant: &CredentialGrant, secrets: Option<&[SecretChoice]>) -> String {
    let mode = match &grant.mode {
        CredentialMode::Bearer => "bearer".to_string(),
        CredentialMode::Basic => "basic".to_string(),
        CredentialMode::Header { header_name } => format!("intestazione {header_name}"),
        CredentialMode::Query { param } => format!("parametro {param}"),
    };
    let secret = secrets
        .and_then(|secrets| secrets.iter().find(|secret| secret.id == grant.secret_id))
        .map_or_else(|| grant.secret_id.clone(), |secret| secret.name.clone());
    format!(
        "{}: {mode}, credenziale {secret}, host {}",
        grant.name,
        grant.hosts.join(", ")
    )
}

/// L'editor di uno script: intestazione, avvisi e le schede «Codice»,
/// «Permessi» e «Uso». Pubblico per le prove di resa con dati già pronti.
#[component]
pub fn ScriptEditor(
    view: ScriptEditorView,
    tenant: String,
    tab: &'static str,
    notice: Option<&'static str>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let ScriptEditorView {
        detail,
        can_write,
        can_use_secrets,
        secrets,
        sandbox,
    } = view;
    let is_new = detail.is_none();
    let id = detail.as_ref().map(|detail| detail.id.clone());
    let name = RwSignal::new(detail.as_ref().map(|d| d.name.clone()).unwrap_or_default());
    let description = RwSignal::new(
        detail
            .as_ref()
            .map(|d| d.description.clone())
            .unwrap_or_default(),
    );
    let initial_language = detail.as_ref().map(|d| d.language).unwrap_or_default();
    let language = RwSignal::new(initial_language);
    let code = RwSignal::new(
        detail
            .as_ref()
            .map(|d| d.code.clone())
            .unwrap_or_else(|| texts::template(initial_language).to_string()),
    );
    let original_credentials: Vec<CredentialGrant> = detail
        .as_ref()
        .map(|d| d.credentials.clone())
        .unwrap_or_default();
    let original_databases: Vec<DatabaseGrant> = detail
        .as_ref()
        .map(|d| d.databases.clone())
        .unwrap_or_default();
    // Host citati da una credenziale o da un database: senza `Vault:
    // Scrittura` non si cambiano né si tolgono.
    let cited: Vec<String> = original_credentials
        .iter()
        .flat_map(|grant| grant.hosts.iter().cloned())
        .chain(
            original_databases
                .iter()
                .flat_map(|grant| grant.hosts.iter().cloned()),
        )
        .collect();
    let next_key = StoredValue::new(0u32);
    let take_key = move || {
        let key = next_key.get_value();
        next_key.set_value(key + 1);
        key
    };
    let net_rows = RwSignal::new(
        detail
            .as_ref()
            .map(|d| d.network.clone())
            .unwrap_or_default()
            .iter()
            .map(|grant| {
                NetRow::new(
                    take_key(),
                    grant,
                    !can_use_secrets && cited.contains(&grant.host),
                )
            })
            .collect::<Vec<_>>(),
    );
    let cred_rows = RwSignal::new(
        original_credentials
            .iter()
            .map(|grant| CredRow::new(take_key(), grant))
            .collect::<Vec<_>>(),
    );

    let db_rows = RwSignal::new(
        original_databases
            .iter()
            .map(|grant| DbRow::new(take_key(), grant))
            .collect::<Vec<_>>(),
    );

    let exec_rows = RwSignal::new(
        detail
            .as_ref()
            .map(|d| d.exec.clone())
            .unwrap_or_default()
            .iter()
            .map(|view| ExecRow::new(&take_key, view))
            .collect::<Vec<_>>(),
    );

    // Salvataggio: creazione o modifica, con i permessi di rete e, solo a
    // chi ha `Vault: Scrittura`, le credenziali.
    let save = {
        let (tenant, id) = (tenant.clone(), id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let network = net_rows.with_untracked(|rows| network_of(rows));
            let credentials: Vec<CredentialGrant> =
                cred_rows.with_untracked(|rows| rows.iter().map(CredRow::grant).collect());
            let exec = exec_rows.with_untracked(|rows| exec_of(rows));
            let databases: Vec<DatabaseGrant> =
                db_rows.with_untracked(|rows| rows.iter().map(DbRow::grant).collect());
            let (name, description, code) = (
                name.get_untracked().trim().to_string(),
                description.get_untracked(),
                code.get_untracked(),
            );
            async move {
                let network = match network {
                    Ok(network) => network,
                    Err(rows) => {
                        return Ok(ScriptSaved {
                            id: None,
                            rows,
                            code_error: None,
                        });
                    }
                };
                match id {
                    None => {
                        let input = ScriptInput {
                            name,
                            description,
                            language: language.get_untracked(),
                            code,
                            network,
                            credentials: if can_use_secrets {
                                credentials
                            } else {
                                Vec::new()
                            },
                            exec,
                            // Come le credenziali: solo con `Vault: Scrittura`.
                            databases: if can_use_secrets {
                                databases
                            } else {
                                Vec::new()
                            },
                        };
                        // Uno `ScriptInput` si scrive sempre in JSON.
                        let payload = serde_json::to_string(&input).unwrap_or_default();
                        ui_script_create(tenant, payload).await
                    }
                    Some(id) => {
                        let patch = ScriptPatchInput {
                            name: Some(name),
                            description: Some(description),
                            code: Some(code),
                            network: Some(network),
                            credentials: can_use_secrets.then_some(credentials),
                            exec: Some(exec),
                            // Senza `Vault: Scrittura` assente: i permessi di
                            // database restano com'erano.
                            databases: can_use_secrets.then_some(databases),
                        };
                        // Uno `ScriptPatchInput` si scrive sempre in JSON.
                        let payload = serde_json::to_string(&patch).unwrap_or_default();
                        ui_script_update(tenant, id, payload).await
                    }
                }
            }
        })
    };
    let pending = save.pending();
    let outcome = move || save.value().get();
    let error = Signal::derive(move || outcome().and_then(Result::err));
    let rows = Signal::derive(move || match outcome() {
        Some(Ok(saved)) => saved.rows,
        _ => Vec::new(),
    });
    let code_error = Signal::derive(move || match outcome() {
        Some(Ok(saved)) => saved.code_error,
        _ => None,
    });
    {
        let tenant = tenant.clone();
        Effect::new(move |_| {
            if let Some(Ok(ScriptSaved { id: Some(id), .. })) = save.value().get() {
                let outcome = if is_new { "creato" } else { "salvato" };
                go(&detail_href(&tenant, &id, "codice", outcome));
            }
        });
    }
    let field = move |field: &'static str| Signal::derive(move || field_error(error.get(), field));

    let title = detail
        .as_ref()
        .map_or_else(|| texts::NEW_SCRIPT.to_string(), |d| d.name.clone());
    let header_description = detail.as_ref().map_or_else(
        || texts::NEW_DESCRIPTION.to_string(),
        |d| {
            format!(
                "{}, revisione {}",
                texts::language_name(d.language),
                d.revision
            )
        },
    );
    let delete = match (&detail, can_write) {
        (Some(detail), true) => {
            let action = {
                let (tenant, id) = (tenant.clone(), detail.id.clone());
                Action::new(move |_: &()| {
                    let (tenant, id) = (tenant.clone(), id.clone());
                    async move { ui_script_delete(tenant, id).await }
                })
            };
            Some(
                view! {
                    <ConfirmActionDialog
                        title=format!("{} {}?", step_texts::DELETE, detail.name)
                        description=Some(texts::DELETE_DESCRIPTION)
                        action=action
                        done_href=format!("{}?esito=eliminato", list_href(&tenant))
                        tenant=tenant.clone()
                        confirm=step_texts::DELETE
                    >
                        <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>
                            <Trash2 />
                            {step_texts::DELETE}
                        </AlertDialogTrigger>
                    </ConfirmActionDialog>
                }
                .into_any(),
            )
        }
        _ => None,
    };
    let problems = detail
        .as_ref()
        .map(|d| d.problems.clone())
        .unwrap_or_default();
    let db_problems: Vec<String> = problems
        .iter()
        .filter(|problem| texts::is_database_problem(problem))
        .cloned()
        .collect();
    let problems_alert = (!problems.is_empty()).then(|| {
        let items = problems
            .iter()
            .map(|problem| view! { <li>{texts::problem_label(problem)}</li> })
            .collect_view();
        view! {
            <WarningAlert attr:role="status" attr:data-name="ScriptProblems">
                <AlertTitle>{texts::PROBLEMS_TITLE}</AlertTitle>
                <ul class="col-start-2 mt-1 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
            </WarningAlert>
        }
    });
    let issues = move || {
        let rows = rows.get();
        (!rows.is_empty()).then(|| {
            let items = rows
                .into_iter()
                .map(|row| view! { <li>{texts::grant_issue_label(&row.path, &row.message)}</li> })
                .collect_view();
            view! {
                <DestructiveAlert attr:role="alert" attr:data-name="GrantIssues">
                    <AlertTitle>{texts::ROWS_TITLE}</AlertTitle>
                    <ul class="col-start-2 mt-1 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
                </DestructiveAlert>
            }
        })
    };
    let code_alert = move || {
        code_error.get().map(|message| {
            view! {
                <DestructiveAlert attr:role="alert" attr:data-name="CodeError">
                    <AlertTitle>{texts::CHECK_FAILED_TITLE}</AlertTitle>
                    <AlertDescription>{message}</AlertDescription>
                </DestructiveAlert>
            }
        })
    };
    let login = tenant.clone();
    let general = move || {
        general_error(error.get(), &["name", "description"])
            .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
    };
    let save_button = can_write.then(|| {
        view! {
            <div class="flex justify-end">
                <Button
                    attr:r#type="button"
                    attr:data-name="SaveScript"
                    attr:disabled=move || !hydrated.get() || pending.get()
                    on:click=move |_| {
                        save.dispatch(());
                    }
                >
                    {texts::SAVE}
                </Button>
            </div>
        }
    });
    let used_by = detail
        .as_ref()
        .map(|d| d.used_by.clone())
        .unwrap_or_default();
    let secrets = StoredValue::new(secrets);
    let (code_tenant, usage_tenant) = (tenant.clone(), tenant.clone());
    view! {
        <PageHeader title=title description=header_description actions=delete />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <SandboxAlert sandbox=sandbox />
        <NoScriptNotice />
        {problems_alert}
        {general}
        {code_alert}
        {issues}
        <div class="flex flex-col gap-3" data-name="ScriptEditor">
            <Tabs default_value=tab class="w-full gap-3">
                <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                    {texts::TABS
                        .iter()
                        .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                        .collect_view()}
                </TabsList>
                <TabsContent value="codice" class="w-full">
                    <CodeTab
                        tenant=code_tenant
                        name=name
                        description=description
                        code=code
                        language=language
                        is_new=is_new
                        can_write=can_write
                        name_error=field("name")
                        description_error=field("description")
                        code_error=code_error
                    />
                </TabsContent>
                <TabsContent value="permessi" class="w-full">
                    <div class="grid gap-3 xl:grid-cols-2">
                        <NetworkCard rows=net_rows can_write=can_write take_key=Arc::new(take_key) />
                        <CredentialsCard
                            rows=cred_rows
                            network=net_rows
                            original=original_credentials
                            can_edit=can_write && can_use_secrets
                            can_use_secrets=can_use_secrets
                            secrets=secrets
                            take_key=Arc::new(take_key)
                        />
                        <DatabasesCard
                            rows=db_rows
                            network=net_rows
                            original=original_databases
                            can_edit=can_write && can_use_secrets
                            can_use_secrets=can_use_secrets
                            secrets=secrets
                            problems=db_problems
                            take_key=Arc::new(take_key)
                        />
                        <ProgramsCard rows=exec_rows can_write=can_write take_key=Arc::new(take_key) />
                    </div>
                </TabsContent>
                <TabsContent value="uso" class="w-full">
                    <UsageTab tenant=usage_tenant used_by=used_by />
                </TabsContent>
            </Tabs>
            {save_button}
        </div>
    }
    .into_any()
}

/// Scheda «Codice»: nome, descrizione, codice con il conteggio dei byte,
/// «Verifica» e la libreria in breve.
#[component]
fn CodeTab(
    tenant: String,
    name: RwSignal<String>,
    description: RwSignal<String>,
    code: RwSignal<String>,
    language: RwSignal<Language>,
    is_new: bool,
    can_write: bool,
    name_error: Signal<Option<String>>,
    description_error: Signal<Option<String>>,
    code_error: Signal<Option<String>>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let check = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let code = code.get_untracked();
            let language = texts::language_code(language.get_untracked()).to_string();
            async move { ui_script_check(tenant, code, Some(language)).await }
        })
    };
    let checking = check.pending();
    let login = tenant;
    let check_result = move || {
        check.value().get().map(|result| match result {
            Ok(ScriptCheck { ok: true, .. }) => view! {
                <Alert attr:role="status" attr:data-name="CheckOk">
                    <AlertTitle>{texts::CHECK_OK_TITLE}</AlertTitle>
                    <AlertDescription>{texts::CHECK_OK}</AlertDescription>
                </Alert>
            }
            .into_any(),
            Ok(ScriptCheck { message, .. }) => view! {
                <DestructiveAlert attr:role="alert" attr:data-name="CheckFailed">
                    <AlertTitle>{texts::CHECK_FAILED_TITLE}</AlertTitle>
                    <AlertDescription>{message.unwrap_or_default()}</AlertDescription>
                </DestructiveAlert>
            }
            .into_any(),
            Err(error) => view! { <ErrorAlert error=error tenant=login.clone() /> }.into_any(),
        })
    };
    let check_button = can_write.then(|| {
        view! {
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:data-name="CheckScript"
                attr:disabled=move || !hydrated.get() || checking.get()
                on:click=move |_| {
                    check.dispatch(());
                }
            >
                {texts::CHECK}
            </Button>
        }
    });
    let invalid = move || {
        if code_error.get().is_some() {
            "true"
        } else {
            "false"
        }
    };
    let library = move || {
        let (lines, exec): (&[&str], &[&str]) = match language.get() {
            Language::Javascript => (&texts::LIBRARY, &texts::EXEC_LIBRARY),
            Language::Python => (&texts::PYTHON_LIBRARY, &texts::PYTHON_EXEC_LIBRARY),
        };
        lines
            .iter()
            .chain(exec.iter())
            .map(|line| view! { <li>{*line}</li> })
            .collect_view()
    };
    let note = move || match language.get() {
        Language::Javascript => texts::CONSOLE_NOTE,
        Language::Python => texts::PYTHON_NOTE,
    };
    // La libreria `db` (pezzo 6, §16-§18): funzioni, esempio della §16.2,
    // segnaposto per motore, consigli e tabella dei tipi.
    let db_library = move || {
        let (lines, example): (&[&str], &str) = match language.get() {
            Language::Javascript => (&texts::DB_LIBRARY, texts::DB_EXAMPLE_JAVASCRIPT),
            Language::Python => (&texts::PYTHON_DB_LIBRARY, texts::DB_EXAMPLE_PYTHON),
        };
        let lines = lines
            .iter()
            .map(|line| view! { <li>{*line}</li> })
            .collect_view();
        let tips = [
            texts::DB_PLACEHOLDERS,
            texts::DB_NO_INTERPOLATION,
            texts::DB_QUERY_READ_ONLY,
            texts::REPLICA_SET_HINT,
        ]
        .into_iter()
        .map(|tip| view! { <li>{tip}</li> })
        .collect_view();
        let types = texts::DB_TYPES
            .iter()
            .map(|line| view! { <li>{*line}</li> })
            .collect_view();
        view! {
            <div class="flex flex-col gap-2" data-name="LibraryDb">
                <p class="text-xs font-medium">{texts::DB_LIBRARY_TITLE}</p>
                <ul class="flex list-disc flex-col gap-1.5 pl-5 text-xs">{lines}</ul>
                <pre class="max-h-64 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-xs whitespace-pre">
                    <code>{example}</code>
                </pre>
                <ul class="flex list-disc flex-col gap-1.5 pl-5 text-xs">{tips}</ul>
                <p class="text-xs font-medium">{texts::DB_TYPES_TITLE}</p>
                <ul class="flex list-disc flex-col gap-1 pl-5 text-xs" data-name="DbTypes">{types}</ul>
                <p class="text-xs text-muted-foreground">{texts::DB_TYPES_NOTE}</p>
            </div>
        }
    };
    let python_limits = move || {
        (language.get() == Language::Python).then(|| {
            let items = texts::python_limits()
                .into_iter()
                .map(|line| view! { <li>{line}</li> })
                .collect_view();
            view! {
                <SectionCard title=texts::PYTHON_LIMITS_TITLE>
                    <ul class="flex list-disc flex-col gap-1.5 pl-5 text-xs" data-name="PythonLimits">
                        {items}
                    </ul>
                </SectionCard>
            }
        })
    };
    let selected = RwSignal::new(texts::language_code(language.get_untracked()).to_string());
    let holder = NodeRef::<leptos::html::Div>::new();
    // Cambiato il linguaggio, il codice ancora uguale al modello (o vuoto)
    // passa al modello nuovo; altrimenti il dialogo chiede se sostituirlo
    // (P11). Il linguaggio cambia subito: chiuso il dialogo senza scelta,
    // il codice resta com'è.
    Effect::new(move |_| {
        let Some(target) = texts::language_of(&selected.get()) else {
            return;
        };
        let current = language.get_untracked();
        if target == current {
            return;
        }
        language.set(target);
        let untouched = code.with_untracked(|code| {
            code.trim().is_empty() || code.as_str() == texts::template(current)
        });
        if untouched {
            code.set(texts::template(target).to_string());
        } else if let Some(trigger) = holder.get_untracked().and_then(|holder| {
            use wasm_bindgen::JsCast;
            holder
                .query_selector("[data-language-switch]")
                .ok()
                .flatten()
                .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
        }) {
            trigger.click();
        }
    });
    let language_field = if is_new && can_write {
        view! {
            <ChoiceRow
                id="script-language"
                label=texts::LANGUAGE_LABEL
                hint=texts::LANGUAGE_HINT
                options=texts::language_options()
                value=selected
            />
        }
        .into_any()
    } else {
        view! {
            <Field class="gap-2">
                <FieldLabel>{texts::LANGUAGE_LABEL}</FieldLabel>
                <div>
                    <Badge variant=BadgeVariant::Outline attr:data-name="LanguageBadge">
                        {move || texts::language_name(language.get())}
                    </Badge>
                </div>
                <FieldDescription class="text-xs">{texts::LANGUAGE_HINT}</FieldDescription>
            </Field>
        }
        .into_any()
    };
    let switch_dialog = (is_new && can_write).then(|| {
        view! {
            <div node_ref=holder data-name="LanguageSwitch">
                <AlertDialog>
                    <AlertDialogTrigger
                        class="hidden"
                        attr:data-language-switch=""
                        attr:tabindex="-1"
                        attr:aria-hidden="true"
                    >
                        ""
                    </AlertDialogTrigger>
                    <AlertDialogContent class="max-w-lg">
                        <AlertDialogBody>
                            <AlertDialogHeader>
                                <AlertDialogTitle>{texts::SWITCH_TITLE}</AlertDialogTitle>
                                <AlertDialogDescription>
                                    {move || texts::switch_description(language.get())}
                                </AlertDialogDescription>
                            </AlertDialogHeader>
                            <AlertDialogFooter>
                                <AlertDialogClose attr:data-name="KeepCode">
                                    {texts::SWITCH_KEEP}
                                </AlertDialogClose>
                                <AlertDialogClose
                                    variant=ButtonVariant::Destructive
                                    attr:data-name="ReplaceCode"
                                    on:click=move |_| {
                                        code.set(texts::template(language.get_untracked()).to_string());
                                    }
                                >
                                    {texts::SWITCH_REPLACE}
                                </AlertDialogClose>
                            </AlertDialogFooter>
                        </AlertDialogBody>
                    </AlertDialogContent>
                </AlertDialog>
            </div>
        }
    });
    view! {
        <div class="grid gap-4 xl:grid-cols-[minmax(0,1fr)_22rem]" data-name="CodeTab">
            <div class="flex min-w-0 flex-col gap-4">
                <TextRow
                    id="script-name"
                    label=texts::FIELD_NAME
                    hint=texts::FIELD_NAME_HINT
                    required=true
                    value=name
                    error=name_error
                />
                <TextRow
                    id="script-description"
                    label=texts::FIELD_DESCRIPTION
                    value=description
                    error=description_error
                />
                {language_field}
                {switch_dialog}
                <Field class="gap-2" attr:data-invalid=invalid>
                    <FieldLabel html_for="script-code">{texts::FIELD_CODE}</FieldLabel>
                    <Textarea
                        id="script-code"
                        rows=24u32
                        readonly=!can_write
                        class="min-h-96 font-mono text-xs"
                        bind_value=code
                        attr:spellcheck="false"
                        attr:aria-invalid=invalid
                    />
                    <FieldDescription class="text-xs">
                        {move || texts::code_hint(language.get())}
                    </FieldDescription>
                    {move || code_error.get().map(|message| view! { <FieldError>{message}</FieldError> })}
                </Field>
                <div class="flex flex-wrap items-center gap-3">
                    {check_button}
                    <span class="text-xs tabular-nums text-muted-foreground" data-name="CodeBytes">
                        {move || texts::code_bytes_label(code.with(String::len))}
                    </span>
                </div>
                {check_result}
            </div>
            <div class="flex min-w-0 flex-col gap-4">
                <SectionCard title=texts::LIBRARY_TITLE description=texts::LIBRARY_DESCRIPTION>
                    <div class="flex flex-col gap-2" data-name="LibraryCard">
                        <ul class="flex list-disc flex-col gap-1.5 pl-5 text-xs">{library}</ul>
                        <p class="text-xs text-muted-foreground">{note}</p>
                        {db_library}
                    </div>
                </SectionCard>
                {python_limits}
            </div>
        </div>
    }
    .into_any()
}

/// La `Card` «Rete»: una riga per host, con schema, host e porta.
#[component]
fn NetworkCard(
    rows: RwSignal<Vec<NetRow>>,
    can_write: bool,
    take_key: Arc<dyn Fn() -> u32 + Send + Sync>,
) -> impl IntoView {
    let schemes: Vec<(String, String)> = texts::SCHEMES
        .iter()
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
        .collect();
    let list = move || {
        let snapshot = rows.get();
        if snapshot.is_empty() {
            return view! { <p class="text-sm text-muted-foreground">{texts::NO_HOSTS}</p> }
                .into_any();
        }
        snapshot
            .into_iter()
            .map(|row| {
                if row.locked || !can_write {
                    // La riga viene da un permesso salvato: lo schema si
                    // rilegge sempre; `https` solo per un testo impossibile.
                    let grant = NetworkGrant {
                        host: row.host.get_untracked(),
                        scheme: scheme_of(&row.scheme.get_untracked()).unwrap_or(Scheme::Https),
                        port: row.port.get_untracked().trim().parse().ok(),
                    };
                    let note = if row.locked {
                        format!(" ({})", texts::HOST_LOCKED)
                    } else {
                        String::new()
                    };
                    return view! {
                        <p class="font-mono text-sm" data-name="NetworkRowReadOnly">
                            {network_text(&grant)}
                            <span class="font-sans text-xs text-muted-foreground">{note}</span>
                        </p>
                    }
                    .into_any();
                }
                let id = format!("script-network-{}", row.key);
                let key = row.key;
                // Cambiato lo schema, la porta ancora vuota o uguale a quella
                // proposta per lo schema di prima passa a quella del nuovo
                // (5432 per PostgreSQL, …); una porta scritta a mano resta.
                let previous = StoredValue::new(row.scheme.get_untracked());
                Effect::new(move |_| {
                    let scheme = row.scheme.get();
                    let before = previous.get_value();
                    if scheme == before {
                        return;
                    }
                    previous.set_value(scheme.clone());
                    let port = row.port.get_untracked();
                    let port = port.trim();
                    if port.is_empty() || port == port_placeholder(&before) {
                        let proposed = match scheme_of(&scheme) {
                            Some(scheme) if scheme.is_database() => texts::scheme_port(scheme),
                            _ => String::new(),
                        };
                        row.port.set(proposed);
                    }
                });
                let placeholder = port_placeholder(&row.scheme.get_untracked());
                view! {
                    <div class="grid items-end gap-2 sm:grid-cols-[9rem_minmax(0,1fr)_6rem_auto]" data-name="NetworkRow">
                        <ChoiceRow
                            id=format!("{id}-scheme")
                            label=texts::FIELD_SCHEME
                            options=schemes.clone()
                            value=row.scheme
                        />
                        <TextRow id=format!("{id}-host") label=texts::FIELD_HOST value=row.host />
                        <TextRow
                            id=format!("{id}-port")
                            label=texts::FIELD_PORT
                            value=row.port
                            placeholder=placeholder
                        />
                        <Button
                            variant=ButtonVariant::Outline
                            size=ButtonSize::Icon
                            attr:r#type="button"
                            attr:title=texts::REMOVE_ROW
                            on:click=move |_| rows.update(|rows| rows.retain(|row| row.key != key))
                        >
                            <Trash2 />
                            <span class="sr-only">{texts::REMOVE_ROW}</span>
                        </Button>
                    </div>
                }
                .into_any()
            })
            .collect_view()
            .into_any()
    };
    let add = can_write.then(|| {
        view! {
            <div>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    on:click=move |_| {
                        let key = take_key();
                        rows.update(|rows| {
                            rows.push(NetRow::new(
                                key,
                                &NetworkGrant {
                                    host: String::new(),
                                    scheme: Scheme::Https,
                                    port: None,
                                },
                                false,
                            ))
                        })
                    }
                >
                    <Plus />
                    {texts::ADD_HOST}
                </Button>
            </div>
        }
    });
    view! {
        <SectionCard title=texts::NETWORK_TITLE description=texts::NETWORK_DESCRIPTION>
            <div class="flex flex-col gap-3" data-name="NetworkCard">
                {list}
                <p class="text-xs text-muted-foreground">
                    {format!("{} {}", texts::FIELD_HOST_HINT, texts::FIELD_PORT_HINT)}
                </p>
                {add}
            </div>
        </SectionCard>
    }
    .into_any()
}

/// La `Card` «Programmi»: una riga per richiesta, con nome, percorso,
/// regole degli argomenti, percorsi in lettura e motivo; per una già
/// salvata anche lo stato e la nota della piattaforma. Senza `Scripts:
/// Scrittura` le righe sono in sola lettura.
#[component]
fn ProgramsCard(
    rows: RwSignal<Vec<ExecRow>>,
    can_write: bool,
    take_key: Arc<dyn Fn() -> u32 + Send + Sync>,
) -> impl IntoView {
    let take_row = take_key.clone();
    let list = move || {
        let snapshot = rows.get();
        if snapshot.is_empty() {
            return view! { <p class="text-sm text-muted-foreground">{texts::NO_PROGRAMS}</p> }
                .into_any();
        }
        snapshot
            .into_iter()
            .map(|row| {
                let take_key = take_key.clone();
                view! { <ProgramRow row=row rows=rows can_write=can_write take_key=take_key /> }
            })
            .collect_view()
            .into_any()
    };
    let add = can_write.then(|| {
        view! {
            <div>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:data-name="AddProgram"
                    on:click=move |_| {
                        let key = take_row();
                        rows.update(|rows| rows.push(ExecRow::blank(key)))
                    }
                >
                    <Plus />
                    {texts::ADD_PROGRAM}
                </Button>
            </div>
        }
    });
    view! {
        <SectionCard title=texts::PROGRAMS_TITLE description=texts::PROGRAMS_DESCRIPTION>
            <div class="flex flex-col gap-3" data-name="ProgramsCard">
                {list}
                <p class="text-xs text-muted-foreground">{texts::OTHER_GRANTS}</p>
                {add}
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Il `Badge` dello stato di una richiesta e la nota della piattaforma.
#[component]
fn ProgramStatus(row: ExecRow) -> impl IntoView {
    let edited = move || {
        row.edited().then(|| {
            view! {
                <Badge variant=BadgeVariant::Outline attr:data-name="ProgramEdited">
                    {texts::PROGRAM_EDITED}
                </Badge>
            }
        })
    };
    let status = row.status.map(|status| {
        let variant = match status {
            GrantStatus::Approved => BadgeVariant::Default,
            GrantStatus::Pending => BadgeVariant::Secondary,
            GrantStatus::Refused | GrantStatus::Revoked => BadgeVariant::Destructive,
        };
        view! {
            <Badge variant=variant attr:data-name="ProgramStatus">
                {texts::grant_status_label(status)}
            </Badge>
        }
    });
    let note = row.note.get_value().map(|note| {
        view! {
            <p class="text-xs text-muted-foreground" data-name="ProgramNote">
                {format!("{}: {note}", texts::PLATFORM_NOTE)}
            </p>
        }
    });
    view! {
        <div class="flex flex-wrap items-center gap-2">{status} {edited}</div>
        {note}
    }
    .into_any()
}

/// Una richiesta di programma, modificabile o in sola lettura.
#[component]
fn ProgramRow(
    row: ExecRow,
    rows: RwSignal<Vec<ExecRow>>,
    can_write: bool,
    take_key: Arc<dyn Fn() -> u32 + Send + Sync>,
) -> impl IntoView {
    let id = format!("script-exec-{}", row.key);
    if !can_write {
        let grant = row.grant();
        let args = grant
            .args
            .iter()
            .map(|rule| match rule {
                ArgRule::Literal(text) => format!("«{text}»"),
                ArgRule::Pattern(pattern) => format!("/{pattern}/"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let args = if args.is_empty() {
            texts::NO_ARGS.to_string()
        } else {
            args
        };
        return view! {
            <div class="flex flex-col gap-1 rounded-md border p-3 text-sm" data-name="ProgramRowReadOnly">
                <p class="font-medium">{grant.name}</p>
                <p class="font-mono text-xs">{grant.path}</p>
                <p class="font-mono text-xs">{args}</p>
                <p class="text-xs text-muted-foreground">{grant.reason}</p>
                <ProgramStatus row=row />
            </div>
        }
        .into_any();
    }
    let key = row.key;
    let (add_arg_key, add_path_key) = (take_key.clone(), take_key);
    let kinds: Vec<(String, String)> = texts::ARG_KINDS
        .iter()
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
        .collect();
    let args = move || {
        let snapshot = row.args.get();
        if snapshot.is_empty() {
            return view! { <p class="text-xs text-muted-foreground">{texts::NO_ARGS}</p> }
                .into_any();
        }
        snapshot
            .into_iter()
            .map(|arg| {
                let arg_id = format!("script-exec-{key}-arg-{}", arg.key);
                let arg_key = arg.key;
                view! {
                    <div class="grid items-end gap-2 sm:grid-cols-[9rem_minmax(0,1fr)_auto]" data-name="ArgRow">
                        <ChoiceRow
                            id=format!("{arg_id}-kind")
                            label=texts::FIELD_ARG_KIND
                            options=kinds.clone()
                            value=arg.kind
                        />
                        <TextRow
                            id=format!("{arg_id}-value")
                            label=texts::FIELD_ARG_VALUE
                            value=arg.value
                        />
                        <Button
                            variant=ButtonVariant::Outline
                            size=ButtonSize::Icon
                            attr:r#type="button"
                            attr:title=texts::REMOVE_ROW
                            on:click=move |_| {
                                row.args.update(|args| args.retain(|arg| arg.key != arg_key))
                            }
                        >
                            <Trash2 />
                            <span class="sr-only">{texts::REMOVE_ROW}</span>
                        </Button>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };
    let paths = move || {
        row.read_paths
            .get()
            .into_iter()
            .map(|path| {
                let path_key = path.key;
                view! {
                    <div class="grid items-end gap-2 sm:grid-cols-[minmax(0,1fr)_auto]" data-name="ReadPathRow">
                        <TextRow
                            id=format!("script-exec-{key}-read-{path_key}")
                            label=texts::FIELD_READ_PATH
                            value=path.value
                        />
                        <Button
                            variant=ButtonVariant::Outline
                            size=ButtonSize::Icon
                            attr:r#type="button"
                            attr:title=texts::REMOVE_ROW
                            on:click=move |_| {
                                row.read_paths
                                    .update(|paths| paths.retain(|path| path.key != path_key))
                            }
                        >
                            <Trash2 />
                            <span class="sr-only">{texts::REMOVE_ROW}</span>
                        </Button>
                    </div>
                }
            })
            .collect_view()
    };
    view! {
        <div class="flex flex-col gap-3 rounded-md border p-3" data-name="ProgramRow">
            <div class="flex flex-wrap items-start justify-between gap-2">
                <ProgramStatus row=row />
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:title=texts::REMOVE_ROW
                    on:click=move |_| rows.update(|rows| rows.retain(|row| row.key != key))
                >
                    <Trash2 />
                    {texts::REMOVE_ROW}
                </Button>
            </div>
            <div class="grid gap-3 sm:grid-cols-2">
                <TextRow
                    id=format!("{id}-name")
                    label=texts::FIELD_PROGRAM_NAME
                    hint=texts::FIELD_PROGRAM_NAME_HINT
                    value=row.name
                />
                <TextRow
                    id=format!("{id}-path")
                    label=texts::FIELD_PROGRAM_PATH
                    hint=texts::FIELD_PROGRAM_PATH_HINT
                    value=row.path
                />
            </div>
            <div class="flex flex-col gap-2">
                <p class="text-sm font-medium">{texts::FIELD_PROGRAM_ARGS}</p>
                <p class="text-xs text-muted-foreground">{texts::FIELD_PROGRAM_ARGS_HINT}</p>
                {args}
                <div>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="button"
                        on:click=move |_| {
                            let arg_key = add_arg_key();
                            row.args.update(|args| {
                                args.push(ArgRow::new(arg_key, &ArgRule::Literal(String::new())))
                            })
                        }
                    >
                        <Plus />
                        {texts::ADD_ARG}
                    </Button>
                </div>
            </div>
            <div class="flex flex-col gap-2">
                <p class="text-sm font-medium">{texts::FIELD_READ_PATHS}</p>
                <p class="text-xs text-muted-foreground">{texts::FIELD_READ_PATHS_HINT}</p>
                {paths}
                <div>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="button"
                        on:click=move |_| {
                            let path_key = add_path_key();
                            row.read_paths.update(|paths| {
                                paths.push(PathRow {
                                    key: path_key,
                                    value: RwSignal::new(String::new()),
                                })
                            })
                        }
                    >
                        <Plus />
                        {texts::ADD_READ_PATH}
                    </Button>
                </div>
            </div>
            <AreaRow
                id=format!("{id}-reason")
                label=texts::FIELD_PROGRAM_REASON
                hint=texts::FIELD_PROGRAM_REASON_HINT
                rows=3u32
                value=row.reason
            />
        </div>
    }
    .into_any()
}

/// La `Card` «Credenziali»: nome nello script, segreto del portafoglio,
/// modalità e host ammessi; in sola lettura senza `Vault: Scrittura`.
#[component]
fn CredentialsCard(
    rows: RwSignal<Vec<CredRow>>,
    network: RwSignal<Vec<NetRow>>,
    original: Vec<CredentialGrant>,
    can_edit: bool,
    can_use_secrets: bool,
    secrets: StoredValue<Option<Vec<SecretChoice>>>,
    take_key: Arc<dyn Fn() -> u32 + Send + Sync>,
) -> impl IntoView {
    if !can_edit {
        let items = if original.is_empty() {
            view! { <p class="text-sm text-muted-foreground">{texts::NO_CREDENTIALS}</p> }
                .into_any()
        } else {
            let items = original
                .iter()
                .map(|grant| {
                    let text =
                        secrets.with_value(|secrets| credential_text(grant, secrets.as_deref()));
                    view! { <li class="font-mono text-sm">{text}</li> }
                })
                .collect_view();
            view! { <ul class="flex flex-col gap-1">{items}</ul> }.into_any()
        };
        let note = (!can_use_secrets).then(|| {
            view! {
                <p class="text-xs text-muted-foreground" data-name="CredentialsReadOnlyNote">
                    {texts::CREDENTIALS_READ_ONLY}
                </p>
            }
        });
        return view! {
            <SectionCard title=texts::CREDENTIALS_TITLE description=texts::CREDENTIALS_DESCRIPTION>
                <div class="flex flex-col gap-3" data-name="CredentialsReadOnly">
                    {items}
                    {note}
                </div>
            </SectionCard>
        }
        .into_any();
    }
    let secret_options = secrets.with_value(|secrets| {
        secrets.as_ref().map(|secrets| {
            secrets
                .iter()
                .map(|secret| {
                    (
                        secret.id.clone(),
                        format!("{} ({})", secret.name, secret.kind),
                    )
                })
                .collect::<Vec<_>>()
        })
    });
    let modes: Vec<(String, String)> = texts::MODES
        .iter()
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
        .collect();
    let hosts = move || network.with(|rows| distinct_hosts(rows.iter().map(|row| row.host.get())));
    let list = move || {
        let snapshot = rows.get();
        if snapshot.is_empty() {
            return view! { <p class="text-sm text-muted-foreground">{texts::NO_CREDENTIALS}</p> }
                .into_any();
        }
        snapshot
            .into_iter()
            .map(|row| {
                let id = format!("script-credential-{}", row.key);
                let key = row.key;
                let secret = match secret_options.clone() {
                    Some(options) => {
                        let current = row.secret_id.get_untracked();
                        let options = crate::pages::flow_steps::with_empty(
                            "Scegli una credenziale",
                            options,
                            &current,
                        );
                        view! {
                            <ChoiceRow
                                id=format!("{id}-secret")
                                label=texts::FIELD_SECRET
                                options=options
                                value=row.secret_id
                            />
                        }
                        .into_any()
                    }
                    None => view! {
                        <TextRow id=format!("{id}-secret") label=texts::FIELD_SECRET_ID value=row.secret_id />
                        <p class="text-xs text-muted-foreground">{step_texts::NO_SECRETS_LIST}</p>
                    }
                    .into_any(),
                };
                let extra = {
                    let id = id.clone();
                    move || match row.mode.get().as_str() {
                        "header" => view! {
                            <TextRow id=format!("{id}-header") label=texts::FIELD_HEADER_NAME value=row.header_name />
                        }
                        .into_any(),
                        "query" => view! {
                            <TextRow id=format!("{id}-param") label=texts::FIELD_PARAM value=row.param />
                        }
                        .into_any(),
                        _ => ().into_any(),
                    }
                };
                let host_boxes = {
                    let id = id.clone();
                    move || {
                        let hosts = hosts();
                        if hosts.is_empty() {
                            return view! {
                                <p class="text-xs text-muted-foreground">{texts::NO_NETWORK_FOR_HOSTS}</p>
                            }
                            .into_any();
                        }
                        hosts
                            .into_iter()
                            .enumerate()
                            .map(|(index, host)| {
                                let box_id = format!("{id}-host-{index}");
                                let label_for = box_id.clone();
                                let (checked_host, toggled) = (host.clone(), host.clone());
                                view! {
                                    <label for=label_for class="flex cursor-pointer items-center gap-2 text-sm">
                                        <Checkbox
                                            attr:id=box_id
                                            aria_label=host.clone()
                                            checked=Signal::derive(move || {
                                                row.hosts.with(|list| list.contains(&checked_host))
                                            })
                                            on_checked_change=Callback::new(move |on: bool| {
                                                row.hosts.update(|list| {
                                                    list.retain(|item| *item != toggled);
                                                    if on {
                                                        list.push(toggled.clone());
                                                    }
                                                })
                                            })
                                        />
                                        <span class="font-mono">{host}</span>
                                    </label>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }
                };
                view! {
                    <div class="flex flex-col gap-3 rounded-lg border p-3" data-name="CredentialRow">
                        <TextRow id=format!("{id}-name") label=texts::FIELD_CREDENTIAL_NAME value=row.name />
                        {secret}
                        <ChoiceRow id=format!("{id}-mode") label=texts::FIELD_MODE options=modes.clone() value=row.mode />
                        {extra}
                        <div class="flex flex-col gap-1.5">
                            <span class="text-sm font-medium">{texts::FIELD_CREDENTIAL_HOSTS}</span>
                            {host_boxes}
                        </div>
                        <div>
                            <Button
                                variant=ButtonVariant::Outline
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| rows.update(|rows| rows.retain(|row| row.key != key))
                            >
                                <Trash2 />
                                {texts::REMOVE_ROW}
                            </Button>
                        </div>
                    </div>
                }
                .into_any()
            })
            .collect_view()
            .into_any()
    };
    view! {
        <SectionCard title=texts::CREDENTIALS_TITLE description=texts::CREDENTIALS_DESCRIPTION>
            <div class="flex flex-col gap-3" data-name="CredentialsCard">
                {list}
                <div>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="button"
                        on:click=move |_| {
                            let key = take_key();
                            rows.update(|rows| {
                                rows.push(CredRow::new(
                                    key,
                                    &CredentialGrant {
                                        name: String::new(),
                                        secret_id: String::new(),
                                        mode: CredentialMode::Bearer,
                                        hosts: Vec::new(),
                                    },
                                ))
                            })
                        }
                    >
                        <Plus />
                        {texts::ADD_CREDENTIAL}
                    </Button>
                </div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// La `Card` «Database» (pezzo 6, §13.2, §26): una riga per permesso, con
/// il nome nello script, il segreto (solo quelli di tipo `database`) e gli
/// host fra le righe di rete con lo schema di un database. Senza `Vault:
/// Scrittura` in sola lettura con una nota; i problemi `db_…` del dettaglio
/// in un `Alert`.
#[component]
#[allow(clippy::too_many_arguments)]
fn DatabasesCard(
    rows: RwSignal<Vec<DbRow>>,
    network: RwSignal<Vec<NetRow>>,
    original: Vec<DatabaseGrant>,
    can_edit: bool,
    can_use_secrets: bool,
    secrets: StoredValue<Option<Vec<SecretChoice>>>,
    problems: Vec<String>,
    take_key: Arc<dyn Fn() -> u32 + Send + Sync>,
) -> impl IntoView {
    let problems_alert = (!problems.is_empty()).then(|| {
        let items = problems
            .iter()
            .map(|problem| view! { <li>{texts::problem_label(problem)}</li> })
            .collect_view();
        view! {
            <DestructiveAlert attr:role="alert" attr:data-name="DatabaseProblems">
                <AlertTitle>{texts::DATABASE_PROBLEMS_TITLE}</AlertTitle>
                <ul class="col-start-2 mt-1 flex list-disc flex-col gap-1 pl-5 text-sm">{items}</ul>
            </DestructiveAlert>
        }
    });
    let hints = view! {
        <p class="text-xs text-muted-foreground">{texts::REPLICA_SET_HINT}</p>
        <p class="text-xs text-muted-foreground">{texts::DATABASES_LIMITS_HINT}</p>
    };
    if !can_edit {
        let items = if original.is_empty() {
            view! { <p class="text-sm text-muted-foreground">{texts::NO_DATABASES}</p> }.into_any()
        } else {
            let items = original
                .iter()
                .map(|grant| {
                    let text =
                        secrets.with_value(|secrets| database_text(grant, secrets.as_deref()));
                    view! { <li class="font-mono text-sm">{text}</li> }
                })
                .collect_view();
            view! { <ul class="flex flex-col gap-1">{items}</ul> }.into_any()
        };
        let note = (!can_use_secrets).then(|| {
            view! {
                <p class="text-xs text-muted-foreground" data-name="DatabasesReadOnlyNote">
                    {texts::DATABASES_READ_ONLY}
                </p>
            }
        });
        return view! {
            <SectionCard title=texts::DATABASES_TITLE description=texts::DATABASES_DESCRIPTION>
                <div class="flex flex-col gap-3" data-name="DatabasesReadOnly">
                    {problems_alert}
                    {items}
                    {note}
                    {hints}
                </div>
            </SectionCard>
        }
        .into_any();
    }
    // Solo i segreti di tipo `database`: il valore non arriva mai qui.
    let secret_options = secrets.with_value(|secrets| {
        secrets.as_ref().map(|secrets| {
            secrets
                .iter()
                .filter(|secret| secret.kind == "database")
                .map(|secret| (secret.id.clone(), secret.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    // Gli host delle righe di rete con lo schema di un database.
    let hosts = move || {
        network.with(|rows| {
            distinct_hosts(
                rows.iter()
                    .filter(|row| scheme_of(&row.scheme.get()).is_some_and(Scheme::is_database))
                    .map(|row| row.host.get()),
            )
        })
    };
    let list = move || {
        let snapshot = rows.get();
        if snapshot.is_empty() {
            return view! { <p class="text-sm text-muted-foreground">{texts::NO_DATABASES}</p> }
                .into_any();
        }
        snapshot
            .into_iter()
            .map(|row| {
                let id = format!("script-database-{}", row.key);
                let key = row.key;
                let secret = match secret_options.clone() {
                    Some(options) => {
                        let empty_hint = options.is_empty().then(|| {
                            view! {
                                <p class="text-xs text-muted-foreground">{texts::NO_DATABASE_SECRETS}</p>
                            }
                        });
                        let current = row.secret_id.get_untracked();
                        let options = crate::pages::flow_steps::with_empty(
                            texts::CHOOSE_DATABASE_SECRET,
                            options,
                            &current,
                        );
                        view! {
                            <ChoiceRow
                                id=format!("{id}-secret")
                                label=texts::FIELD_DATABASE_SECRET
                                options=options
                                value=row.secret_id
                            />
                            {empty_hint}
                        }
                        .into_any()
                    }
                    None => view! {
                        <TextRow
                            id=format!("{id}-secret")
                            label=texts::FIELD_DATABASE_SECRET_ID
                            value=row.secret_id
                        />
                        <p class="text-xs text-muted-foreground">{step_texts::NO_SECRETS_LIST}</p>
                    }
                    .into_any(),
                };
                let host_boxes = {
                    let id = id.clone();
                    move || {
                        let hosts = hosts();
                        if hosts.is_empty() {
                            return view! {
                                <p class="text-xs text-muted-foreground">{texts::NO_DATABASE_NETWORK}</p>
                            }
                            .into_any();
                        }
                        hosts
                            .into_iter()
                            .enumerate()
                            .map(|(index, host)| {
                                let box_id = format!("{id}-host-{index}");
                                let label_for = box_id.clone();
                                let (checked_host, toggled) = (host.clone(), host.clone());
                                view! {
                                    <label for=label_for class="flex cursor-pointer items-center gap-2 text-sm">
                                        <Checkbox
                                            attr:id=box_id
                                            aria_label=host.clone()
                                            checked=Signal::derive(move || {
                                                row.hosts.with(|list| list.contains(&checked_host))
                                            })
                                            on_checked_change=Callback::new(move |on: bool| {
                                                row.hosts.update(|list| {
                                                    list.retain(|item| *item != toggled);
                                                    if on {
                                                        list.push(toggled.clone());
                                                    }
                                                })
                                            })
                                        />
                                        <span class="font-mono">{host}</span>
                                    </label>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }
                };
                view! {
                    <div class="flex flex-col gap-3 rounded-lg border p-3" data-name="DatabaseRow">
                        <TextRow
                            id=format!("{id}-name")
                            label=texts::FIELD_DATABASE_NAME
                            hint=texts::FIELD_DATABASE_NAME_HINT
                            value=row.name
                        />
                        {secret}
                        <div class="flex flex-col gap-1.5" data-name="DatabaseHosts">
                            <span class="text-sm font-medium">{texts::FIELD_DATABASE_HOSTS}</span>
                            {host_boxes}
                        </div>
                        <div>
                            <Button
                                variant=ButtonVariant::Outline
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| rows.update(|rows| rows.retain(|row| row.key != key))
                            >
                                <Trash2 />
                                {texts::REMOVE_ROW}
                            </Button>
                        </div>
                    </div>
                }
                .into_any()
            })
            .collect_view()
            .into_any()
    };
    view! {
        <SectionCard title=texts::DATABASES_TITLE description=texts::DATABASES_DESCRIPTION>
            <div class="flex flex-col gap-3" data-name="DatabasesCard">
                {problems_alert}
                {list}
                {hints}
                <div>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:r#type="button"
                        on:click=move |_| {
                            let key = take_key();
                            rows.update(|rows| {
                                rows.push(DbRow::new(
                                    key,
                                    &DatabaseGrant {
                                        name: String::new(),
                                        secret_id: String::new(),
                                        hosts: Vec::new(),
                                    },
                                ))
                            })
                        }
                    >
                        <Plus />
                        {texts::ADD_DATABASE}
                    </Button>
                </div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Scheda «Uso»: attuatori e instradamenti che usano lo script, con i
/// collegamenti alle loro pagine.
#[component]
fn UsageTab(tenant: String, used_by: Vec<String>) -> impl IntoView {
    if used_by.is_empty() {
        return view! {
            <p class="text-sm text-muted-foreground" data-name="ScriptUsage">
                {texts::NO_USERS}
            </p>
        }
        .into_any();
    }
    let items = used_by
        .iter()
        .map(|raw| {
            let (label, href) = texts::user_link(&tenant, raw);
            match href {
                Some(href) => view! {
                    <li>
                        <a href=href rel="external" class="underline underline-offset-4">
                            {label}
                        </a>
                    </li>
                }
                .into_any(),
                None => view! { <li>{label}</li> }.into_any(),
            }
        })
        .collect_view();
    view! {
        <SectionCard title=texts::USAGE_TITLE>
            <ul class="flex list-disc flex-col gap-1 pl-5 text-sm" data-name="ScriptUsage">
                {items}
            </ul>
        </SectionCard>
    }
    .into_any()
}

/// Gli host dei permessi di rete per il selettore delle credenziali: senza
/// spazi né vuoti, ognuno una volta (anche se ripetuto non di seguito, per
/// esempio con schemi diversi).
fn distinct_hosts(hosts: impl Iterator<Item = String>) -> Vec<String> {
    let mut hosts: Vec<String> = hosts
        .map(|host| host.trim().to_string())
        .filter(|host| !host.is_empty())
        .collect();
    hosts.sort();
    hosts.dedup();
    hosts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ogni schema si rilegge com'è: una modifica dal pannello non riscrive in
    /// `https` un permesso con lo schema di un database.
    #[test]
    fn scheme_codes_roundtrip() {
        for scheme in [
            Scheme::Https,
            Scheme::Http,
            Scheme::Postgres,
            Scheme::Mysql,
            Scheme::Mssql,
            Scheme::Mongodb,
        ] {
            assert_eq!(scheme_of(scheme_code(scheme)), Some(scheme));
        }
        assert_eq!(scheme_of("ftp"), None);
        assert_eq!(scheme_of("mariadb"), None);
    }

    #[test]
    fn credential_hosts_listed_once() {
        let rows = ["a.example", "b.example", " a.example ", "", "b.example"];
        assert_eq!(
            distinct_hosts(rows.iter().map(|h| (*h).to_string())),
            vec!["a.example".to_string(), "b.example".to_string()]
        );
    }

    #[test]
    fn notices_and_links() {
        assert_eq!(
            scripts_notice(Some("creato".to_string())),
            Some("Script creato.")
        );
        assert_eq!(scripts_notice(Some("altro".to_string())), None);
        assert_eq!(
            detail_href("acme", "s1", "codice", "salvato"),
            "/acme/admin/scripts/s1?scheda=codice&esito=salvato"
        );
        assert_eq!(next_href("acme", "a b"), "/acme/admin/scripts?dopo=a%20b");
    }

    #[test]
    fn read_only_texts_never_carry_values() {
        let grant = CredentialGrant {
            name: "crm".to_string(),
            secret_id: "6760".to_string(),
            mode: CredentialMode::Header {
                header_name: "X-Api-Key".to_string(),
            },
            hosts: vec!["crm.example.com".to_string()],
        };
        assert_eq!(
            credential_text(&grant, None),
            "crm: intestazione X-Api-Key, credenziale 6760, host crm.example.com"
        );
        assert_eq!(
            network_text(&NetworkGrant {
                host: "a.example".to_string(),
                scheme: Scheme::Http,
                port: Some(8080),
            }),
            "http://a.example:8080"
        );
    }
}
