//! Chiamate attive del tenant e della piattaforma: griglia dei canali (Data
//! Grid del registro) con endpoint, chiamante, chiamato, stato in italiano
//! come `Badge` e durata che avanza,
//! aggiornata ogni [`CALLS_POLL_SECONDS`] secondi (con arresto su sessione
//! scaduta o accesso negato, come la dashboard). Con ARI non raggiungibile
//! la pagina dice "Chiamate attive non disponibili", non "nessuna
//! chiamata".
//!
//! Una chiamata compare come canali, uno per ogni parte collegata al
//! centralino (per esempio l'interno e il trunk): l'istantanea di ARI non
//! dice quali canali sono collegati fra loro (nessun bridge né `linkedid`),
//! e accoppiarli per chiamante e chiamato sbaglierebbe con due chiamate
//! dallo stesso numero. Per questo la griglia mostra i canali, ciascuno con
//! chiamante e chiamato, e lo spiega.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::pages::dashboard::refresh_every;
use crate::pages::manage::{
    EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, SearchBox, count_label,
    is_session_error, matches_search, polled_every, shown_label,
};
use crate::pages::{PageHeader, PlatformShell, TenantShell, path_param};
use crate::server::{
    CallRow, CallsSnapshot, EndpointKind, ManageError, active_calls_list, platform_active_calls,
};
use icons::PhoneCall;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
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

const PLATFORM_EXPLANATION: &str = "Canali attivi di tutti i tenant. Il tenant di un canale si riconosce dal suo endpoint; i canali senza un tenant (per esempio canali locali di Asterisk o di endpoint non configurati) hanno «—».";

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
            <div class="flex flex-col gap-3">
                <PageHeader title="Chiamate attive" description=EXPLANATION />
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
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Chiamate attive"
                    description=format!("{PLATFORM_EXPLANATION} {EXPLANATION}")
                />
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

/// Canali e avvisi d'errore, con la durata che avanza ogni secondo fra un
/// aggiornamento e l'altro (contata dall'ora del server dell'ultimo
/// aggiornamento, non dall'orologio del browser).
///
/// La griglia si costruisce una volta, con la prima istantanea: gli
/// aggiornamenti cambiano solo le righe, così i menu delle colonne (con il
/// loro script, che parte solo nell'HTML del server) e le colonne nascoste
/// restano come sono.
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
    // L'istantanea da mostrare: l'ultima arrivata o, se l'aggiornamento è
    // fallito per un motivo passeggero, l'ultima valida. Con la sessione
    // scaduta o l'accesso negato nessuna: i dati non sono più autorizzati.
    let snapshot = Signal::derive(move || match resource.get() {
        Some(Ok(snapshot)) => Some(snapshot),
        Some(Err(error)) if is_session_error(&error) => None,
        _ => last_valid.get(),
    });
    let shown = Signal::derive(move || {
        snapshot.get().unwrap_or(CallsSnapshot {
            available: true,
            now_unix: 0,
            calls: Vec::new(),
        })
    });
    view! {
        <Transition fallback=Loading>
            {move || {
                let login = login.clone();
                resource
                    .get()
                    .and_then(Result::err)
                    .map(|error| view! { <ErrorAlert error=error tenant=login /> })
            }}
            <Show when=move || snapshot.with(Option::is_some)>
                <CallsView snapshot=shown search=search elapsed=elapsed platform=platform />
            </Show>
        </Transition>
    }
    .into_any()
}

/// Canali di un'istantanea (o "non disponibili", o lo stato vuoto) in una
/// griglia costruita una volta. `elapsed`: secondi passati dalla lettura.
/// Con `platform` la colonna del tenant.
#[component]
pub fn CallsView(
    #[prop(into)] snapshot: Signal<CallsSnapshot>,
    search: RwSignal<String>,
    #[prop(into)] elapsed: Signal<i64>,
    platform: bool,
) -> impl IntoView {
    let available = move || snapshot.with(|snapshot| snapshot.available);
    let total = move || snapshot.with(|snapshot| snapshot.calls.len());
    let rows = Signal::derive(move || {
        snapshot.with(|snapshot| visible_calls(&snapshot.calls, &search.get()))
    });
    let now = Signal::derive(move || snapshot.with(|snapshot| snapshot.now_unix));
    let shown = move || {
        shown_label(
            rows.with(Vec::len),
            total(),
            "canale attivo",
            "canali attivi",
        )
    };
    let talking = move || {
        let talking = snapshot.with(|snapshot| {
            snapshot
                .calls
                .iter()
                .filter(|call| call.state == "Up")
                .count()
        });
        format!(
            "{} in conversazione",
            count_label(talking, "canale", "canali")
        )
    };
    let mut columns = Vec::new();
    if platform {
        columns.push(
            GridColumn::new("tenant", "Tenant", 110)
                .hideable()
                .class("font-mono"),
        );
    }
    columns.extend([
        GridColumn::new("endpoint", "Endpoint", 150)
            .pinned()
            .class("font-medium"),
        GridColumn::new("caller", "Chiamante", 160)
            .hideable()
            .class("font-mono"),
        GridColumn::new("connected", "Chiamato", 160)
            .hideable()
            .class("font-mono"),
        GridColumn::new("state", "Stato", 170),
        GridColumn::new("duration", "Durata", 90).class("font-mono tabular-nums"),
        GridColumn::new("channel", "Canale", 260)
            .grow()
            .hideable()
            .class("font-mono text-xs text-muted-foreground"),
    ]);
    let cell = Arc::new(move |call: &CallRow, column: &'static str| match column {
        "tenant" => call
            .tenant
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into_any(),
        "endpoint" => endpoint_label(call).into_any(),
        "caller" => non_empty(&call.caller).into_any(),
        "connected" => non_empty(&call.connected).into_any(),
        "state" => view! { <CallStateBadge state=call.state.clone() /> }.into_any(),
        "duration" => {
            let since = call.since_unix;
            (move || format_duration(call_duration(since, now.get() + elapsed.get()))).into_any()
        }
        _ => call.channel.clone().into_any(),
    });
    let toolbar = move || {
        view! {
            <SearchBox search=search placeholder="Cerca per interno, trunk, numero o stato" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
            <span class="text-sm text-muted-foreground">{talking}</span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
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
        }
    };
    view! {
        <div class="flex flex-col gap-3">
            {move || {
                (!available())
                    .then(|| {
                        view! {
                            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
                                <AlertTitle>"Chiamate attive non disponibili"</AlertTitle>
                                <AlertDescription>
                                    "Asterisk non risponde: le chiamate in corso non si possono leggere. La pagina riprova da sola ogni 2 secondi."
                                </AlertDescription>
                            </Alert>
                        }
                    })
            }}
            {move || {
                (available() && total() == 0)
                    .then(|| {
                        view! {
                            <EmptyState
                                title="Nessuna chiamata in corso"
                                description="Quando un interno o un trunk è in chiamata, i suoi canali compaiono qui entro un paio di secondi."
                                icon=view! { <PhoneCall /> }.into_any()
                            />
                        }
                    })
            }}
            // La griglia resta nella pagina anche senza canali (nascosta): si
            // costruisce una volta sola.
            <div class:hidden=move || !available() || total() == 0>
                <ListGrid
                    label="Chiamate attive"
                    columns=columns
                    rows=rows
                    row_key=Arc::new(|call: &CallRow| call.channel_id.clone())
                    cell=cell
                    row_href=Arc::new(|_: &CallRow| None)
                    toolbar=toolbar
                    empty=empty
                />
            </div>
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

/// Stato del canale come `Badge`: in conversazione pieno, squillo e
/// composizione con il contorno ambra, occupato con il contorno del colore
/// `destructive`, il resto neutro.
#[component]
fn CallStateBadge(state: String) -> impl IntoView {
    let (variant, class) = match state.as_str() {
        "Up" => (BadgeVariant::Default, "font-medium"),
        "Ring" | "Ringing" | "Dialing" | "Dialing Offhook" | "Pre-ring" => (
            BadgeVariant::Outline,
            "font-medium border-amber-500/60 text-amber-700 dark:text-amber-300",
        ),
        "Busy" => (
            BadgeVariant::Outline,
            "font-medium border-destructive/50 text-destructive",
        ),
        _ => (BadgeVariant::Muted, "font-medium"),
    };
    let label = call_state_label(&state);
    view! {
        <Badge variant=variant class=class attr:data-call-state=state>
            {label}
        </Badge>
    }
    .into_any()
}
