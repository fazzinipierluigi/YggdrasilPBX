//! Chiamate attive del tenant e della piattaforma: tabella dei canali con
//! endpoint, chiamante, chiamato, stato in italiano e durata che avanza,
//! aggiornata ogni [`CALLS_POLL_SECONDS`] secondi (con arresto su sessione
//! scaduta o accesso negato, come la dashboard). Con ARI non raggiungibile
//! la pagina dice "Chiamate attive non disponibili", non "nessuna
//! chiamata".
//!
//! Una chiamata compare come canali, uno per ogni parte collegata al
//! centralino (per esempio l'interno e il trunk): l'istantanea di ARI non
//! dice quali canali sono collegati fra loro (nessun bridge né `linkedid`),
//! e accoppiarli per chiamante e chiamato sbaglierebbe con due chiamate
//! dallo stesso numero. Per questo la tabella mostra i canali, ciascuno con
//! chiamante e chiamato, e lo spiega.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::dashboard::refresh_every;
use crate::pages::manage::{
    EmptyState, ErrorAlert, Loading, SearchBox, count_label, is_session_error, matches_search,
    polled_every, shown_label,
};
use crate::pages::{PageHeader, PlatformShell, TenantShell, path_param};
use crate::server::{
    CallRow, CallsSnapshot, EndpointKind, ManageError, active_calls_list, platform_active_calls,
};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::time::Duration;

/// Ogni quanti secondi la pagina rilegge i canali.
pub const CALLS_POLL_SECONDS: u64 = 2;

/// Stato ARI di un canale in italiano. Uno stato che Asterisk aggiungesse
/// in futuro è "Sconosciuto".
pub fn call_state_label(state: &str) -> &'static str {
    match state {
        "Down" => "Inattivo",
        "Rsrvd" => "Riservato",
        "OffHook" => "Ricevitore sollevato",
        "Dialing" | "Dialing Offhook" => "In composizione",
        "Ring" => "In attesa di risposta",
        "Ringing" => "Squilla",
        "Up" => "In conversazione",
        "Busy" => "Occupato",
        "Pre-ring" => "Prima dello squillo",
        _ => "Sconosciuto",
    }
}

/// Secondi da `since` a `now`, mai negativi (orologi non allineati).
pub fn call_duration(since: i64, now: i64) -> i64 {
    now.saturating_sub(since).max(0)
}

/// Durata come "m:ss" sotto l'ora, "h:mm:ss" da un'ora in su.
pub fn format_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// L'endpoint a parole: "Interno 100", "Trunk sede", oppure l'endpoint
/// com'è ("—" se vuoto).
pub fn endpoint_label(call: &CallRow) -> String {
    match call.endpoint_kind {
        _ if call.endpoint.is_empty() => "—".to_string(),
        EndpointKind::Extension => format!("Interno {}", call.endpoint),
        EndpointKind::Trunk => format!("Trunk {}", call.endpoint),
        EndpointKind::Other => call.endpoint.clone(),
    }
}

/// Canali che corrispondono alla ricerca (endpoint anche a parole,
/// chiamante, chiamato, stato in italiano, tenant, canale), dal più vecchio
/// (la chiamata più lunga) al più recente.
pub fn visible_calls(calls: &[CallRow], query: &str) -> Vec<CallRow> {
    let mut visible: Vec<CallRow> = calls
        .iter()
        .filter(|call| {
            let endpoint = endpoint_label(call);
            matches_search(
                query,
                &[
                    &endpoint,
                    &call.caller,
                    &call.connected,
                    call_state_label(&call.state),
                    call.tenant.as_deref().unwrap_or_default(),
                    &call.channel,
                ],
            )
        })
        .cloned()
        .collect();
    visible.sort_by(|a, b| {
        a.since_unix
            .cmp(&b.since_unix)
            .then_with(|| a.channel.cmp(&b.channel))
    });
    visible
}

const EXPLANATION: &str = "Ogni chiamata compare con un canale per ogni parte collegata al centralino: per esempio una chiamata dall'interno 100 verso l'esterno ha il canale dell'interno e quello del trunk. Chiamante e chiamato sono quelli che Asterisk associa a ciascun canale. L'elenco si aggiorna da solo ogni 2 secondi.";

/// Chiamate attive del tenant (`ActiveCalls: Elenco`).
#[component]
pub fn TenantCallsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let data = {
        let tenant = tenant.clone();
        polled_every(
            move || active_calls_list(tenant.clone()),
            Duration::from_secs(CALLS_POLL_SECONDS),
        )
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Chiamate attive" />
                <p class="max-w-prose text-sm text-muted-foreground">{EXPLANATION}</p>
                <CallsPanel
                    resource=data.resource
                    last_valid=data.last_valid
                    login=tenant
                    platform=false
                />
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Chiamate attive di tutti i tenant (sessione di piattaforma), con la
/// colonna del tenant.
#[component]
pub fn PlatformCallsPage() -> impl IntoView {
    let data = polled_every(
        platform_active_calls,
        Duration::from_secs(CALLS_POLL_SECONDS),
    );
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Chiamate attive" />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Canali attivi di tutti i tenant. Il tenant di un canale si riconosce dal suo endpoint; i canali senza un tenant (per esempio canali locali di Asterisk o di endpoint non configurati) hanno «—». "
                    {EXPLANATION}
                </p>
                <CallsPanel
                    resource=data.resource
                    last_valid=data.last_valid
                    login="platform"
                    platform=true
                />
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Ricerca, canali e avvisi d'errore, con la durata che avanza ogni secondo
/// fra un aggiornamento e l'altro (contata dall'ora del server dell'ultimo
/// aggiornamento, non dall'orologio del browser).
#[component]
fn CallsPanel(
    resource: Resource<Result<CallsSnapshot, ManageError>>,
    last_valid: RwSignal<Option<CallsSnapshot>>,
    /// Tenant per il collegamento "Accedi di nuovo" (`platform` per la
    /// piattaforma: `/platform/login`).
    #[prop(into)]
    login: String,
    platform: bool,
) -> impl IntoView {
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let tick = RwSignal::new(0u32);
    let at_refresh = RwSignal::new(0u32);
    let stopped = RwSignal::new(false);
    Effect::new(move |_| match resource.get() {
        Some(Ok(_)) => at_refresh.set(tick.get_untracked()),
        Some(Err(error)) if is_session_error(&error) => stopped.set(true),
        _ => {}
    });
    refresh_every(tick, stopped, Duration::from_secs(1));
    let elapsed = Signal::derive(move || i64::from(tick.get().wrapping_sub(at_refresh.get())));
    view! {
        <SearchBox search=search placeholder="Cerca per interno, trunk, numero o stato" />
        <Transition fallback=Loading>
            {move || {
                let login = login.clone();
                resource
                    .get()
                    .map(|outcome| match outcome {
                        Ok(snapshot) => {
                            view! {
                                <CallsView snapshot=snapshot search=search elapsed=elapsed platform=platform />
                            }
                                .into_any()
                        }
                        Err(error) => {
                            let previous = if is_session_error(&error) {
                                None
                            } else {
                                last_valid.get()
                            };
                            view! {
                                <div class="flex flex-col gap-4">
                                    <ErrorAlert error=error tenant=login />
                                    {previous
                                        .map(|snapshot| {
                                            view! {
                                                <CallsView
                                                    snapshot=snapshot
                                                    search=search
                                                    elapsed=elapsed
                                                    platform=platform
                                                />
                                            }
                                        })}
                                </div>
                            }
                                .into_any()
                        }
                    })
            }}
        </Transition>
    }
    .into_any()
}

/// Canali di un'istantanea (o "non disponibili", o lo stato vuoto).
/// `elapsed`: secondi passati dalla lettura. Con `platform` la colonna del
/// tenant.
#[component]
pub fn CallsView(
    snapshot: CallsSnapshot,
    search: RwSignal<String>,
    #[prop(into)] elapsed: Signal<i64>,
    platform: bool,
) -> impl IntoView {
    if !snapshot.available {
        return view! {
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
                <AlertTitle>"Chiamate attive non disponibili"</AlertTitle>
                <AlertDescription>
                    "Asterisk non risponde: le chiamate in corso non si possono leggere. La pagina riprova da sola ogni 2 secondi."
                </AlertDescription>
            </Alert>
        }
        .into_any();
    }
    let total = snapshot.calls.len();
    if total == 0 {
        return view! {
            <EmptyState
                title="Nessuna chiamata in corso"
                description="Quando un interno o un trunk è in chiamata, i suoi canali compaiono qui entro un paio di secondi."
            />
        }
        .into_any();
    }
    let talking = snapshot
        .calls
        .iter()
        .filter(|call| call.state == "Up")
        .count();
    let now = snapshot.now_unix;
    let calls = StoredValue::new(snapshot.calls);
    let visible = move || calls.with_value(|calls| visible_calls(calls, &search.get()));
    let shown = move || shown_label(visible().len(), total, "canale attivo", "canali attivi");
    let talking = format!(
        "{} in conversazione",
        count_label(talking, "canale", "canali")
    );
    let columns = if platform { "7" } else { "6" };
    let body = move || {
        let visible = visible();
        if visible.is_empty() {
            let query = search.get();
            return view! {
                <TableRow>
                    <TableCell attr:colspan=columns>
                        <div class="flex flex-col items-start gap-2 text-sm text-muted-foreground">
                            <span>{format!("Nessun canale corrisponde a «{}».", query.trim())}</span>
                            <a
                                href="?"
                                class="font-medium text-foreground underline underline-offset-4"
                                on:click=move |event| {
                                    event.prevent_default();
                                    search.set(String::new());
                                }
                            >
                                "Cancella la ricerca"
                            </a>
                        </div>
                    </TableCell>
                </TableRow>
            }
            .into_any();
        }
        visible
            .into_iter()
            .map(|call| {
                let since = call.since_unix;
                let duration = move || format_duration(call_duration(since, now + elapsed.get()));
                let tenant = platform.then(|| {
                    let tenant = call.tenant.clone().unwrap_or_else(|| "—".to_string());
                    view! { <TableCell class="font-mono">{tenant}</TableCell> }
                });
                let caller = non_empty(&call.caller);
                let connected = non_empty(&call.connected);
                let endpoint = endpoint_label(&call);
                let CallRow { channel_id, channel, state, .. } = call;
                view! {
                    <TableRow attr:data-channel=channel_id>
                        {tenant}
                        <TableCell class="font-medium">{endpoint}</TableCell>
                        <TableCell class="font-mono">{caller}</TableCell>
                        <TableCell class="font-mono">{connected}</TableCell>
                        <TableCell>
                            <CallStateBadge state=state />
                        </TableCell>
                        <TableCell class="font-mono tabular-nums">{duration}</TableCell>
                        <TableCell class="font-mono text-xs text-muted-foreground">{channel}</TableCell>
                    </TableRow>
                }
                .into_any()
            })
            .collect_view()
            .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            <p class="text-sm text-muted-foreground">
                <span data-name="ListCount">{shown}</span>
                " · "
                <span>{talking}</span>
            </p>
            <TableWrapper class="max-h-none">
                <Table>
                    <TableHeader>
                        <TableRow>
                            {platform.then(|| view! { <TableHead>"Tenant"</TableHead> })}
                            <TableHead>"Endpoint"</TableHead>
                            <TableHead>"Chiamante"</TableHead>
                            <TableHead>"Chiamato"</TableHead>
                            <TableHead>"Stato"</TableHead>
                            <TableHead>"Durata"</TableHead>
                            <TableHead>"Canale"</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
        </div>
    }
    .into_any()
}

/// Testo o "—" se vuoto.
pub fn non_empty(value: &str) -> String {
    if value.is_empty() {
        "—".to_string()
    } else {
        value.to_string()
    }
}

/// Stato del canale come pallino colorato più testo.
#[component]
fn CallStateBadge(state: String) -> impl IntoView {
    let dot = match state.as_str() {
        "Up" => "bg-green-500",
        "Ring" | "Ringing" | "Dialing" | "Dialing Offhook" | "Pre-ring" => "bg-amber-500",
        "Busy" => "bg-destructive",
        _ => "bg-muted-foreground",
    };
    view! {
        <span data-name="CallState" class="inline-flex items-center gap-2 text-sm">
            <span class=format!("inline-block size-2 rounded-full {dot}") aria-hidden="true"></span>
            <span>{call_state_label(&state)}</span>
        </span>
    }
    .into_any()
}
