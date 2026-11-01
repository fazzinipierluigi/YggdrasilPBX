//! Trunk autenticati per IP visti dalla piattaforma: richieste in attesa
//! (con "Approva" e "Rifiuta"), approvati (con "Revoca") e rifiutati (con
//! il motivo e "Approva"), di tutti i tenant.
//!
//! Ogni azione chiede conferma in un dialogo renderizzato dal server con la
//! pagina (modalità `Async`): l'elenco si carica una volta e dopo ogni
//! azione riuscita la pagina si ricarica con l'avviso dell'esito. La
//! ricerca nasconde le righe senza ricrearle, così i dialoghi restano
//! quelli del server.
//!
//! Il motivo del rifiuto è facoltativo (come nello strato di servizio): il
//! tenant lo legge nella pagina del trunk. Il conflitto d'host (trunk vivi
//! che occupano già l'host) è mostrato solo qui, con tenant e nome.

use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::textarea::Textarea;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SearchBox, SuccessNotice,
    matches_search, notice_identifier, shown_label, use_hydrated,
};
use crate::pages::{PageHeader, PlatformShell};
use crate::server::{
    IpApproval, MAX_REASON_CHARS, ManageError, PlatformTrunkApprove, PlatformTrunkReject,
    PlatformTrunkRevoke, PlatformTrunkRow, platform_ip_trunks,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Tenant per il collegamento "Accedi di nuovo" degli avvisi:
/// `/platform/login`.
const LOGIN: &str = "platform";

/// Lo slug di un tenant nell'URL: lettere minuscole ASCII, cifre e `-`, al
/// più 63 caratteri. Altrimenti niente avviso.
fn notice_slug(value: Option<String>) -> Option<String> {
    value.filter(|value| {
        !value.is_empty()
            && value.len() <= 63
            && value
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

/// Avviso dell'esito dall'URL (`?esito=approvato|rifiutato|revocato&tenant=…&trunk=…`),
/// solo con un tenant e un trunk che sono identificatori validi: l'URL lo
/// può scrivere chiunque.
pub fn platform_notice(
    outcome: Option<String>,
    tenant: Option<String>,
    trunk: Option<String>,
) -> Option<String> {
    let tenant = notice_slug(tenant)?;
    let trunk = notice_identifier(trunk)?;
    let text = match outcome.as_deref()? {
        "approvato" => format!(
            "Trunk {trunk} di {tenant} approvato: è nella configurazione e accetta le chiamate dal suo host."
        ),
        "rifiutato" => format!(
            "Trunk {trunk} di {tenant} rifiutato: il tenant vedrà il rifiuto (e il motivo, se indicato) nella pagina del trunk."
        ),
        "revocato" => format!(
            "Approvazione del trunk {trunk} di {tenant} revocata: il trunk è uscito dalla configurazione."
        ),
        _ => return None,
    };
    Some(text)
}

/// Il trunk corrisponde alla ricerca (tenant, nome, descrizione, host,
/// porta, motivo, trunk che occupano l'host).
fn row_matches(row: &PlatformTrunkRow, query: &str) -> bool {
    let host = format!("{}:{}", row.host, row.port);
    let holders = row.holders.join(" ");
    matches_search(
        query,
        &[
            &row.tenant,
            &row.name,
            &row.display_name,
            &host,
            row.reason.as_deref().unwrap_or_default(),
            &holders,
        ],
    )
}

/// Trunk nello stato `approval` che corrispondono alla ricerca, per tenant
/// e nome.
pub fn visible_platform_trunks(
    rows: &[PlatformTrunkRow],
    query: &str,
    approval: IpApproval,
) -> Vec<PlatformTrunkRow> {
    let mut visible: Vec<PlatformTrunkRow> = rows
        .iter()
        .filter(|row| row.approval == approval && row_matches(row, query))
        .cloned()
        .collect();
    visible.sort_by(|a, b| (&a.tenant, &a.name).cmp(&(&b.tenant, &b.name)));
    visible
}

/// Trunk IP (sessione di piattaforma).
#[component]
pub fn PlatformTrunksPage() -> impl IntoView {
    let query = use_query_map().read_untracked();
    let notice = platform_notice(query.get("esito"), query.get("tenant"), query.get("trunk"));
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let rows = Resource::new(|| (), |_| platform_ip_trunks());
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Trunk IP"
                    description="Un trunk per indirizzo IP accetta senza password le chiamate che arrivano dal suo host: per questo entra nella configurazione solo dopo la tua approvazione. Approva solo se l'indirizzo è davvero quello del provider del tenant. Se il tenant cambia host, porta o modo di autenticazione di un trunk approvato, il trunk torna fra le richieste in attesa."
                />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <SearchBox search=search placeholder="Cerca per tenant, trunk, host o motivo" />
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            match rows.await {
                                Ok(rows) => view! { <PlatformTrunkSections rows=rows search=search /> }.into_any(),
                                Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Errore dell'ultima azione (approvazione, rifiuto, revoca) di una riga,
/// mostrato sopra le sezioni: una riga della griglia è alta una riga di
/// testo e non ha posto per un avviso.
#[derive(Clone, Copy)]
struct ActionError(RwSignal<Option<ManageError>>);

/// Riporta nell'avviso della pagina l'errore di `action`.
fn report_errors<A>(action: ServerAction<A>)
where
    A: leptos::server_fn::ServerFn<Output = (), Error = ManageError>
        + Send
        + Sync
        + Clone
        + 'static,
    A::Output: Send + Sync,
{
    let Some(ActionError(error)) = use_context::<ActionError>() else {
        return;
    };
    Effect::new(move |_| {
        if let Some(Err(failure)) = action.value().get() {
            error.set(Some(failure));
        }
    });
}

/// Le tre sezioni (in attesa, approvati, rifiutati), ciascuna con la sua
/// griglia, e l'avviso dell'ultima azione fallita.
#[component]
pub fn PlatformTrunkSections(
    rows: Vec<PlatformTrunkRow>,
    search: RwSignal<String>,
) -> impl IntoView {
    let error = RwSignal::new(None::<ManageError>);
    provide_context(ActionError(error));
    let sections = [
        (
            IpApproval::Pending,
            "Richieste in attesa",
            "Trunk per IP che i tenant hanno creato o modificato e che aspettano la tua verifica. Finché non li approvi non ricevono né inviano chiamate.",
            "Nessuna richiesta in attesa",
            "Quando un tenant crea un trunk per indirizzo IP, o ne cambia host, porta o modo, la richiesta compare qui.",
            ("richiesta", "richieste"),
        ),
        (
            IpApproval::Approved,
            "Approvati",
            "Trunk per IP attivi nella configurazione. La revoca li toglie subito: il tenant li vedrà rifiutati e potrà chiedere una nuova verifica.",
            "Nessun trunk approvato",
            "I trunk per IP che approvi compaiono qui.",
            ("trunk approvato", "trunk approvati"),
        ),
        (
            IpApproval::Rejected,
            "Rifiutati",
            "Trunk per IP rifiutati o revocati, con il motivo che il tenant legge nella pagina del trunk. Il tenant può correggerli e chiedere una nuova verifica; puoi anche approvarli da qui.",
            "Nessun trunk rifiutato",
            "I trunk per IP che rifiuti o revochi compaiono qui.",
            ("trunk rifiutato", "trunk rifiutati"),
        ),
    ];
    let sections = sections
        .into_iter()
        .map(
            |(approval, title, description, empty_title, empty_description, words)| {
                let section: Vec<PlatformTrunkRow> = visible_platform_trunks(&rows, "", approval);
                view! {
                    <TrunkSection
                        approval=approval
                        title=title
                        description=description
                        empty_title=empty_title
                        empty_description=empty_description
                        words=words
                        rows=section
                        search=search
                    />
                }
            },
        )
        .collect_view();
    view! {
        {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
        {sections}
    }
    .into_any()
}

#[component]
fn TrunkSection(
    approval: IpApproval,
    title: &'static str,
    description: &'static str,
    empty_title: &'static str,
    empty_description: &'static str,
    words: (&'static str, &'static str),
    rows: Vec<PlatformTrunkRow>,
    search: RwSignal<String>,
) -> impl IntoView {
    let total = rows.len();
    let content = if total == 0 {
        // Stato vuoto su una riga: tre sezioni vuote non devono riempire la pagina.
        view! {
            <Empty class="items-start gap-0 p-3 text-left">
                <EmptyHeader class="items-start gap-1">
                    <EmptyTitle class="text-sm">{empty_title}</EmptyTitle>
                    <EmptyDescription class="text-xs">{empty_description}</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any()
    } else {
        let stored = StoredValue::new(rows.clone());
        let shown = move || {
            let query = search.get();
            stored.with_value(|rows| rows.iter().filter(|row| row_matches(row, &query)).count())
        };
        let count = move || shown_label(shown(), total, words.0, words.1);
        let mut columns = vec![
            // Il trunk per primo: sugli schermi stretti resta visibile accanto
            // alle azioni.
            GridColumn::new("name", "Trunk", 170).class("font-mono font-medium"),
            GridColumn::new("tenant", "Tenant", 130).class("font-mono"),
            GridColumn::new("display_name", "Descrizione", 180).grow(),
            GridColumn::new("host", "Host", 260),
            GridColumn::new("created", "Creato il", 220).class("tabular-nums"),
        ];
        if approval == IpApproval::Rejected {
            columns.push(GridColumn::new("reason", "Motivo", 260));
        }
        let cell = Arc::new(
            |row: &PlatformTrunkRow, column: &'static str| {
                match column {
            "tenant" => row.tenant.clone().into_any(),
            "name" => row.name.clone().into_any(),
            "display_name" => row.display_name.clone().into_any(),
            "host" => host_cell(row),
            "created" => format_restart(row.created_unix).into_any(),
            _ => match row.reason.clone() {
                Some(reason) => {
                    let title = reason.clone();
                    view! { <span class="truncate" title=title>{reason}</span> }.into_any()
                }
                None => view! { <span class="text-muted-foreground">"Nessun motivo indicato"</span> }
                    .into_any(),
            },
        }
            },
        );
        let actions = Arc::new(|row: &PlatformTrunkRow| match row.approval {
            IpApproval::Pending => view! {
                <ApproveDialog row=row.clone() />
                <RejectDialog row=row.clone() />
            }
            .into_any(),
            IpApproval::Approved => view! { <RevokeDialog row=row.clone() /> }.into_any(),
            IpApproval::Rejected => view! { <ApproveDialog row=row.clone() /> }.into_any(),
        });
        let width = if approval == IpApproval::Pending {
            176
        } else {
            96
        };
        view! {
            <ListGrid
                label=title
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &PlatformTrunkRow| format!("{}/{}", row.tenant, row.name))
                cell=cell
                row_href=Arc::new(|_: &PlatformTrunkRow| None)
                actions=actions
                actions_width=width
                row_hidden=Arc::new(move |row: &PlatformTrunkRow| !row_matches(row, &search.get()))
                toolbar=move || view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{count}</span> }
                empty=move || format!("Nessun trunk corrisponde a «{}».", search.get().trim())
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <section data-approval=format!("{approval:?}") aria-label=title class="flex flex-col gap-2">
            <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                <h2 class="flex items-center gap-2 text-base font-semibold">
                    {title}
                    <Badge variant=BadgeVariant::Secondary>{total.to_string()}</Badge>
                </h2>
                <p class="text-sm text-muted-foreground">{description}</p>
            </div>
            {content}
        </section>
    }
    .into_any()
}

/// Host e porta e, per un trunk non approvato, i trunk vivi che occupano
/// già l'host (su una riga, per intero nel `title`).
fn host_cell(row: &PlatformTrunkRow) -> AnyView {
    let host = format!("{}:{}", row.host, row.port);
    let conflict = (!row.holders.is_empty() && row.approval != IpApproval::Approved).then(|| {
        let text = format!("Host già usato da: {}", row.holders.join(", "));
        let title = text.clone();
        view! {
            <span data-name="HostHeld" class="truncate text-xs text-amber-700 dark:text-amber-400" title=title>
                {text}
            </span>
        }
    });
    view! {
        <span class="flex min-w-0 items-baseline gap-2">
            <span class="font-mono">{host}</span>
            {conflict}
        </span>
    }
    .into_any()
}

/// Campi nascosti del trunk su cui agisce un modulo: host e porta mostrati
/// (il server rifiuta se il tenant li ha cambiati).
#[component]
fn TargetFields(row: PlatformTrunkRow) -> impl IntoView {
    view! {
        <input type="hidden" name="tenant" value=row.tenant />
        <input type="hidden" name="name" value=row.name />
        <input type="hidden" name="host" value=row.host />
        <input type="hidden" name="port" value=row.port.to_string() />
    }
    .into_any()
}

/// "Approva": con trunk che occupano già l'host spiega che non si può e li
/// elenca; altrimenti chiede conferma.
#[component]
fn ApproveDialog(row: PlatformTrunkRow) -> impl IntoView {
    let approve = ServerAction::<PlatformTrunkApprove>::new();
    let hydrated = use_hydrated();
    let pending = approve.pending();
    report_errors(approve);
    let blocked = !row.holders.is_empty();
    let question = format!("Approvare il trunk {} di {}?", row.name, row.tenant);
    let description = if blocked {
        format!(
            "Non si può approvare: l'host {} è già usato da questi trunk attivi. Due trunk non possono condividere l'host se uno dei due è per indirizzo IP: revoca o fai cambiare prima quei trunk.",
            row.host
        )
    } else {
        format!(
            "Il centralino accetterà come chiamate del tenant {} quelle che arrivano da {}:{}, senza password, e le rotte del tenant potranno usare il trunk. Approva solo se l'indirizzo è davvero quello del provider del tenant.",
            row.tenant, row.host, row.port
        )
    };
    let holders = blocked.then(|| {
        row.holders
            .iter()
            .map(|holder| view! { <li class="font-mono">{holder.clone()}</li> })
            .collect_view()
    });
    // Costruito dentro il dialogo (`use_dialog_trigger_id`).
    let form = {
        let row = row.clone();
        move || {
            view! {
                <ActionForm action=approve>
                    <TargetFields row=row />
                    <Button
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Approva trunk"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Default size=ButtonSize::Sm>
                {move || if pending.get() { "Approvazione…" } else { "Approva" }}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{description}</AlertDialogDescription>
                    </AlertDialogHeader>
                    {holders.map(|holders| {
                        view! { <ul data-name="HostHolders" class="flex list-disc flex-col gap-1 pl-6 text-sm">{holders}</ul> }
                    })}
                    <AlertDialogFooter>
                        <AlertDialogClose>{if blocked { "Chiudi" } else { "Annulla" }}</AlertDialogClose>
                        {(!blocked).then(form)}
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

/// Campo del motivo (facoltativo) di un rifiuto o di una revoca.
#[component]
fn ReasonField(#[prop(into)] id: String) -> impl IntoView {
    let hint_id = format!("{id}-hint");
    view! {
        <Field class="gap-2">
            <FieldLabel html_for=id.clone()>
                "Motivo "
                <span class="font-normal text-muted-foreground">"(facoltativo)"</span>
            </FieldLabel>
            <Textarea
                id=id
                name="reason"
                rows=3u32
                placeholder="Per esempio: l'indirizzo non è del provider indicato"
                attr:maxlength=MAX_REASON_CHARS.to_string()
                attr:aria-describedby=hint_id.clone()
            />
            <FieldDescription attr:id=hint_id class="text-xs">
                {format!(
                    "Il tenant lo leggerà nella pagina del trunk: spiega che cosa correggere. Al massimo {MAX_REASON_CHARS} caratteri."
                )}
            </FieldDescription>
        </Field>
    }
    .into_any()
}

/// "Rifiuta" con il motivo facoltativo.
#[component]
fn RejectDialog(row: PlatformTrunkRow) -> impl IntoView {
    let reject = ServerAction::<PlatformTrunkReject>::new();
    let hydrated = use_hydrated();
    let pending = reject.pending();
    report_errors(reject);
    let question = format!("Rifiutare il trunk {} di {}?", row.name, row.tenant);
    let field_id = format!("reason-reject-{}-{}", row.tenant, row.name);
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>
                {move || if pending.get() { "Rifiuto…" } else { "Rifiuta" }}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <ActionForm action=reject>
                        <div class="flex flex-col gap-4">
                            <AlertDialogHeader>
                                <AlertDialogTitle>{question}</AlertDialogTitle>
                                <AlertDialogDescription>
                                    "Il trunk resta fuori dalla configurazione: non riceve né invia chiamate. Il tenant vedrà il rifiuto nella pagina del trunk e potrà correggerlo e chiedere una nuova verifica."
                                </AlertDialogDescription>
                            </AlertDialogHeader>
                            <TargetFields row=row.clone() />
                            <ReasonField id=field_id />
                            <AlertDialogFooter>
                                <AlertDialogClose>"Annulla"</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                >
                                    "Rifiuta trunk"
                                </Button>
                            </AlertDialogFooter>
                        </div>
                    </ActionForm>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

/// "Revoca" di un trunk approvato, con il motivo facoltativo.
#[component]
fn RevokeDialog(row: PlatformTrunkRow) -> impl IntoView {
    let revoke = ServerAction::<PlatformTrunkRevoke>::new();
    let hydrated = use_hydrated();
    let pending = revoke.pending();
    report_errors(revoke);
    let question = format!(
        "Revocare l'approvazione del trunk {} di {}?",
        row.name, row.tenant
    );
    let field_id = format!("reason-revoke-{}-{}", row.tenant, row.name);
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Destructive size=ButtonSize::Sm>
                {move || if pending.get() { "Revoca…" } else { "Revoca" }}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <ActionForm action=revoke>
                        <div class="flex flex-col gap-4">
                            <AlertDialogHeader>
                                <AlertDialogTitle>{question}</AlertDialogTitle>
                                <AlertDialogDescription>
                                    "Il trunk esce subito dalla configurazione: le chiamate in arrivo dal suo host non sono più accettate e le rotte che lo usano smettono di instradare. Il tenant lo vedrà rifiutato e potrà chiedere una nuova verifica."
                                </AlertDialogDescription>
                            </AlertDialogHeader>
                            <TargetFields row=row.clone() />
                            <ReasonField id=field_id />
                            <AlertDialogFooter>
                                <AlertDialogClose>"Annulla"</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                >
                                    "Revoca approvazione"
                                </Button>
                            </AlertDialogFooter>
                        </div>
                    </ActionForm>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}
