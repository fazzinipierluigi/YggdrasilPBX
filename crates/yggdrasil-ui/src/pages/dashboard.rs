//! Dashboard: card compatte con icona e conteggio che portano alle pagine
//! (solo quelle che l'utente può aprire), stato di Asterisk e di MongoDB con
//! l'indicatore `Status` del registro.
//!
//! [`SystemStatusPanel`] carica `system_status` in SSR (`Resource`) e lo
//! aggiorna ogni [`REFRESH_SECONDS`] secondi dal client. L'intervallo si
//! ferma quando il componente viene smontato (`on_cleanup`): nessun timer
//! sopravvive alla navigazione. [`StatusView`] disegna i dati ed è
//! indipendente dalla server function.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::card::{Card, CardContent, CardHeader, CardSize, CardTitle};
use crate::components::ui::status::{Status, StatusIndactorVariant};
use crate::pages::extensions::registered_label;
use crate::pages::manage::{ErrorAlert, Loading, polled};
use crate::server::{
    ACCESS_DENIED, AsteriskState, Counted, ExtensionCounts, PlatformCounts, PlatformTrunkCounts,
    RouteCounts, SESSION_MISSING, SystemStatus, TenantCounts, TrunkCounts, error_message,
    platform_dashboard_counts, platform_system_status, tenant_dashboard_counts,
    tenant_system_status,
};
use icons::{Database, ListOrdered, Network, Phone, PhoneCall, Route, Server};
use leptos::prelude::*;
use std::time::Duration;

/// Ogni quanti secondi il client chiede di nuovo lo stato.
pub const REFRESH_SECONDS: u64 = 5;

/// Stato del sistema per il tenant `tenant` (`Stato: Lettura`) o per la
/// piattaforma (`None`).
///
/// Errori del polling:
/// - sessione assente o scaduta, accesso negato: l'aggiornamento si ferma
///   (inutile ripetere) e l'avviso sostituisce lo stato, che non è più
///   autorizzato;
/// - qualunque altro errore (per esempio un servizio che non risponde per un
///   istante): l'avviso compare sopra l'ultimo stato valido, che resta, e il
///   polling continua.
///
/// Il client delle server function invia `Accept: application/json` (il tipo
/// del codec di uscita), non `text/html`: un 401 resta un 401 e non diventa un
/// redirect.
#[component]
pub fn SystemStatusPanel(tenant: Option<String>) -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let stopped = RwSignal::new(false);
    let last_valid: RwSignal<Option<SystemStatus>> = RwSignal::new(None);
    let status = Resource::new(
        move || refresh.get(),
        move |_| {
            let tenant = tenant.clone();
            async move {
                match tenant {
                    Some(tenant) => tenant_system_status(tenant).await,
                    None => platform_system_status().await,
                }
            }
        },
    );
    // Solo nel browser (gli effetti non girano durante l'SSR).
    Effect::new(move |_| match status.get() {
        Some(Ok(status)) => last_valid.set(Some(status)),
        Some(Err(error)) if is_session_error(&error) => stopped.set(true),
        _ => {}
    });
    refresh_every(refresh, stopped, Duration::from_secs(REFRESH_SECONDS));
    view! {
        <Transition fallback=|| {
            view! { <p class="text-sm text-muted-foreground">"Caricamento dello stato…"</p> }
        }>
            {move || {
                status
                    .get()
                    .map(|outcome| match outcome {
                        Ok(status) => view! { <StatusView status=status /> }.into_any(),
                        Err(error) => {
                            let previous = if is_session_error(&error) {
                                None
                            } else {
                                last_valid.get()
                            };
                            view! {
                                <div class="flex flex-col gap-4">
                                    <Alert
                                        class="border-destructive/50 text-destructive"
                                        attr:role="alert"
                                    >
                                        <AlertDescription>{error_message(&error)}</AlertDescription>
                                    </Alert>
                                    {previous.map(|status| view! { <StatusView status=status /> })}
                                </div>
                            }
                                .into_any()
                        }
                    })
            }}
        </Transition>
    }
}

/// Errore che ripetere non risolve: nessuna sessione valida o nessun permesso.
pub fn is_session_error(error: &ServerFnError) -> bool {
    matches!(
        error,
        ServerFnError::ServerError(message)
            if message == SESSION_MISSING || message == ACCESS_DENIED
    )
}

/// Incrementa `refresh` ogni `period`, solo nel browser, e ferma
/// l'intervallo quando `stopped` diventa vero o il componente viene
/// smontato. Lo usano anche le pagine di gestione.
///
/// Sul server non fa nulla: lì non c'è intervallo da avviare (gli effetti non
/// girano durante l'SSR), e `on_cleanup` verrebbe eseguito dal thread che
/// chiude la risposta in streaming, spesso diverso da quello che ha creato il
/// valore `LocalStorage`: leggerlo da lì è un panic che interrompe la
/// risposta prima del frammento con lo stato.
pub(crate) fn refresh_every(refresh: RwSignal<u32>, stopped: RwSignal<bool>, period: Duration) {
    if !cfg!(target_arch = "wasm32") {
        return;
    }
    let handle: StoredValue<Option<IntervalHandle>, LocalStorage> = StoredValue::new_local(None);
    let stop = move || {
        if let Some(started) = handle.get_value() {
            started.clear();
            handle.set_value(None);
        }
    };
    Effect::new(move |_| {
        if stopped.get() {
            stop();
        } else if handle.get_value().is_none()
            && let Ok(started) = set_interval_with_handle(
                move || refresh.update(|count| *count = count.wrapping_add(1)),
                period,
            )
        {
            handle.set_value(Some(started));
        }
    });
    on_cleanup(stop);
}

/// Stato di Asterisk a parole e il colore del suo indicatore (`Some(true)`
/// verde, `Some(false)` rosso, `None` neutro).
pub fn asterisk_state_label(state: &AsteriskState) -> (&'static str, Option<bool>) {
    match state {
        AsteriskState::Installing => ("In installazione", None),
        AsteriskState::Starting => ("In avvio", None),
        AsteriskState::Running => ("In esecuzione", Some(true)),
        AsteriskState::Restarting => ("In riavvio", None),
        AsteriskState::StoppedByOperator => ("Fermato dall'operatore", Some(false)),
        AsteriskState::Stopped => ("Fermo", Some(false)),
    }
}

/// Esito dell'ultima verifica ARI a parole.
pub fn health_label(last_health_ok: Option<bool>) -> &'static str {
    match last_health_ok {
        Some(true) => "Superato",
        Some(false) => "Non superato",
        None => "Non ancora eseguito",
    }
}

/// Raggiungibilità di MongoDB a parole.
pub fn mongo_label(mongo_ok: bool) -> &'static str {
    if mongo_ok {
        "Raggiungibile"
    } else {
        "Non raggiungibile"
    }
}

/// Ultimo riavvio di Asterisk a parole ("Mai riavviato" se nessuno).
pub fn last_restart_label(last_restart_unix: Option<i64>) -> String {
    last_restart_unix.map_or_else(|| "Mai riavviato".to_string(), format_restart)
}

/// Card di Asterisk e di MongoDB, compatte: icona con l'indicatore
/// `Status` (verde, arancione o neutro), stato a parole e i dettagli su
/// righe brevi.
#[component]
pub fn StatusView(status: SystemStatus) -> impl IntoView {
    let asterisk = status.asterisk;
    let running = asterisk.state == AsteriskState::Running;
    let (state_label, state_ok) = asterisk_state_label(&asterisk.state);
    // L'esito conservato dal processo precedente non dice nulla su quello
    // nuovo: si mostra solo con Asterisk in esecuzione.
    let health = running.then_some(health_label(asterisk.last_health_ok));
    let last_restart = last_restart_label(asterisk.last_restart_unix);
    let (mongo_label, mongo_ok) = (mongo_label(status.mongo_ok), status.mongo_ok);
    view! {
        <div class="grid items-start gap-3 md:grid-cols-2">
            <Card size=CardSize::Sm class="gap-2 py-3">
                <StatusHeader title="Asterisk" label=state_label ok=state_ok icon=view! { <Server /> }.into_any() />
                <CardContent>
                    <dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-sm">
                        {health
                            .map(|health| {
                                view! {
                                    <dt class="text-muted-foreground">"Verifica ARI"</dt>
                                    <dd>{health}</dd>
                                }
                            })}
                        <dt class="text-muted-foreground">"Ultimo riavvio"</dt>
                        <dd>{last_restart}</dd>
                        <dt class="text-muted-foreground">"Riavvii"</dt>
                        <dd class="tabular-nums">{asterisk.restarts}</dd>
                    </dl>
                </CardContent>
            </Card>
            <Card size=CardSize::Sm class="gap-2 py-3">
                <StatusHeader title="MongoDB" label=mongo_label ok=Some(mongo_ok) icon=view! { <Database /> }.into_any() />
            </Card>
        </div>
    }
}

/// Intestazione di una card di stato: icona con l'indicatore `Status` del
/// registro (`ok`: verde, arancione, o neutro se `None`), nome e stato.
#[component]
fn StatusHeader(
    title: &'static str,
    label: &'static str,
    ok: Option<bool>,
    icon: AnyView,
) -> impl IntoView {
    let variant = match ok {
        Some(true) => StatusIndactorVariant::Active,
        Some(false) => StatusIndactorVariant::Inactive,
        None => StatusIndactorVariant::Default,
    };
    view! {
        // `sm:flex`: la `CardHeader` del registro diventa una griglia da `sm`.
        <CardHeader class="flex flex-row items-center gap-3 sm:flex">
            <Status variant=variant class="w-fit shrink-0" attr:data-name="Status">
                <span class="flex size-8 items-center justify-center rounded-md bg-muted text-muted-foreground [&>svg]:size-4">
                    {icon}
                </span>
            </Status>
            <div class="flex min-w-0 flex-col gap-0.5">
                <CardTitle class="text-sm">{title}</CardTitle>
                <span class="text-sm font-medium">{label}</span>
            </div>
        </CardHeader>
    }
}

const MONTHS: [&str; 12] = [
    "gennaio",
    "febbraio",
    "marzo",
    "aprile",
    "maggio",
    "giugno",
    "luglio",
    "agosto",
    "settembre",
    "ottobre",
    "novembre",
    "dicembre",
];

/// Data e ora di `unix` (secondi Unix) in italiano e in UTC, per esempio
/// "16 ottobre 2026, 14:03 UTC". Il fuso dell'utente non è noto al server.
pub fn format_restart(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let seconds = unix.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let month = MONTHS
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("");
    format!(
        "{day} {month} {year}, {:02}:{:02} UTC",
        seconds / 3600,
        seconds % 3600 / 60
    )
}

/// Data civile (anno, mese 1-12, giorno) dal numero di giorni dal
/// 1970-01-01 (algoritmo di Howard Hinnant, calendario gregoriano).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

// --- Conteggi (Fase 1, pezzo 2) ---------------------------------------------

/// Riquadri dei conteggi del tenant `tenant`, caricati con la pagina e
/// aggiornati come lo stato; un errore (non di sessione) compare sopra gli
/// ultimi conteggi validi.
#[component]
pub fn TenantCountsPanel(#[prop(into)] tenant: String) -> impl IntoView {
    let data = {
        let tenant = tenant.clone();
        polled(move || tenant_dashboard_counts(tenant.clone()))
    };
    view! {
        <Transition fallback=Loading>
            {move || {
                let tenant = tenant.clone();
                data.resource
                    .get()
                    .map(|outcome| match outcome {
                        Ok(counts) => view! { <TenantTiles counts=counts tenant=tenant /> }.into_any(),
                        Err(error) => {
                            let previous = (!crate::pages::manage::is_session_error(&error))
                                .then(|| data.last_valid.get())
                                .flatten();
                            view! {
                                <div class="flex flex-col gap-4">
                                    <ErrorAlert error=error tenant=tenant.clone() />
                                    {previous.map(|counts| view! { <TenantTiles counts=counts tenant=tenant /> })}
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

/// Riquadri dei conteggi della piattaforma.
#[component]
pub fn PlatformCountsPanel() -> impl IntoView {
    let data = polled(platform_dashboard_counts);
    view! {
        <Transition fallback=Loading>
            {move || {
                data.resource
                    .get()
                    .map(|outcome| match outcome {
                        Ok(counts) => view! { <PlatformTiles counts=counts /> }.into_any(),
                        Err(error) => {
                            let previous = (!crate::pages::manage::is_session_error(&error))
                                .then(|| data.last_valid.get())
                                .flatten();
                            view! {
                                <div class="flex flex-col gap-4">
                                    <ErrorAlert error=error tenant="platform" />
                                    {previous.map(|counts| view! { <PlatformTiles counts=counts /> })}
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

/// "1 rifiutato", "2 approvati": participio con l'accordo.
fn agreed(count: u32, stem: &str) -> String {
    let ending = if count == 1 { "o" } else { "i" };
    format!("{count} {stem}{ending}")
}

/// Dettaglio del riquadro degli interni: quanti sono registrati.
pub fn extensions_detail(counts: &ExtensionCounts) -> String {
    match counts.registered {
        Some(registered) => registered_label(registered as usize, counts.total as usize),
        None => "Registrazione non disponibile: Asterisk non risponde".to_string(),
    }
}

/// Dettaglio del riquadro dei trunk: richieste in attesa e rifiuti, se ce
/// ne sono.
pub fn trunks_detail(counts: &TrunkCounts) -> Option<String> {
    let mut parts = Vec::new();
    if counts.pending > 0 {
        parts.push(format!("{} in attesa di approvazione", counts.pending));
    }
    if counts.rejected > 0 {
        parts.push(agreed(counts.rejected, "rifiutat"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Dettaglio del riquadro delle rotte: quante per verso.
pub fn routes_detail(counts: &RouteCounts) -> String {
    format!(
        "{} in uscita, {} in entrata",
        counts.outbound, counts.inbound
    )
}

/// Dettaglio del riquadro dei trunk IP della piattaforma.
pub fn platform_trunks_detail(trunks: &PlatformTrunkCounts) -> String {
    format!(
        "In attesa di approvazione; {}, {}",
        agreed(trunks.approved, "approvat"),
        agreed(trunks.rejected, "rifiutat")
    )
}

/// Dettaglio del riquadro delle chiamate del tenant.
pub const TENANT_CALLS_DETAIL: &str = "Canali attivi: una chiamata fra due parti ne usa due";
/// Dettaglio del riquadro delle chiamate della piattaforma.
pub const PLATFORM_CALLS_DETAIL: &str = "Canali attivi di tutti i tenant";

/// Riquadri del tenant: solo quelli presenti (permesso `Elenco` sul
/// modulo), ognuno porta alla sua pagina.
#[component]
pub fn TenantTiles(counts: TenantCounts, #[prop(into)] tenant: String) -> impl IntoView {
    let href = |section: &str| format!("/{tenant}/admin/{section}");
    let extensions = counts.extensions.map(|counted| {
        let (value, detail) = match counted {
            Counted::Known(counts) => (
                Some(counts.total.to_string()),
                Some(extensions_detail(&counts)),
            ),
            Counted::Unavailable => (None, None),
        };
        view! { <CountTile href=href("extensions") title="Interni" value=value detail=detail icon=view! { <Phone /> }.into_any() /> }
    });
    let queues = counts.queues.map(|counted| {
        let value = known(counted).map(|count| count.to_string());
        view! { <CountTile href=href("queues") title="Code" value=value detail=None icon=view! { <ListOrdered /> }.into_any() /> }
    });
    let trunks = counts.trunks.map(|counted| {
        let (value, detail) = match counted {
            Counted::Known(counts) => (Some(counts.total.to_string()), trunks_detail(&counts)),
            Counted::Unavailable => (None, None),
        };
        view! { <CountTile href=href("trunks") title="Trunk" value=value detail=detail icon=view! { <Network /> }.into_any() /> }
    });
    let routes = counts.routes.map(|counted| {
        let (value, detail) = match counted {
            Counted::Known(counts) => (
                Some((counts.outbound + counts.inbound).to_string()),
                Some(routes_detail(&counts)),
            ),
            Counted::Unavailable => (None, None),
        };
        view! { <CountTile href=href("outbound-routes") title="Rotte" value=value detail=detail icon=view! { <Route /> }.into_any() /> }
    });
    let calls = counts.calls.map(|counted| {
        let value = known(counted).map(|count| count.to_string());
        let detail = value
            .is_some()
            .then(|| TENANT_CALLS_DETAIL.to_string());
        view! { <CountTile href=href("calls") title="Chiamate in corso" value=value detail=detail icon=view! { <PhoneCall /> }.into_any() /> }
    });
    view! {
        <div data-name="DashboardTiles" class=TILES_CLASS>
            {extensions}
            {queues}
            {trunks}
            {routes}
            {calls}
        </div>
    }
    .into_any()
}

/// Riquadri della piattaforma: richieste di trunk IP e chiamate in corso.
#[component]
pub fn PlatformTiles(counts: PlatformCounts) -> impl IntoView {
    let (value, detail) = match counts.ip_trunks {
        Counted::Known(trunks) => (
            Some(trunks.pending.to_string()),
            Some(platform_trunks_detail(&trunks)),
        ),
        Counted::Unavailable => (None, None),
    };
    let calls = known(counts.calls).map(|count| count.to_string());
    let calls_detail = calls.is_some().then(|| PLATFORM_CALLS_DETAIL.to_string());
    view! {
        <div data-name="DashboardTiles" class=TILES_CLASS>
            <CountTile
                href="/platform/admin/trunks".to_string()
                title="Richieste di trunk IP"
                value=value
                detail=detail
                icon=view! { <Server /> }.into_any()
            />
            <CountTile
                href="/platform/admin/calls".to_string()
                title="Chiamate in corso"
                value=calls
                detail=calls_detail
                icon=view! { <PhoneCall /> }.into_any()
            />
        </div>
    }
    .into_any()
}

fn known<T>(counted: Counted<T>) -> Option<T> {
    match counted {
        Counted::Known(value) => Some(value),
        Counted::Unavailable => None,
    }
}

/// Griglia densa delle card dei conteggi: due colonne sui telefoni, fino a
/// cinque (una riga per il tenant) sugli schermi larghi.
const TILES_CLASS: &str = "grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-5";

/// Card compatta con icona, titolo e conteggio (`None`: "Non disponibile")
/// che porta alla pagina `href`.
#[component]
fn CountTile(
    href: String,
    title: &'static str,
    value: Option<String>,
    detail: Option<String>,
    icon: AnyView,
) -> impl IntoView {
    let value = match value {
        Some(value) => view! { <span class="text-2xl font-semibold leading-none tabular-nums">{value}</span> }.into_any(),
        None => view! { <span class="text-sm font-medium text-muted-foreground">"Non disponibile"</span> }
            .into_any(),
    };
    view! {
        <a
            href=href
            rel="external"
            data-name="CountTile"
            class="group block rounded-xl outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
        >
            <Card size=CardSize::Sm class="h-full gap-2 py-3 transition-colors group-hover:bg-accent/50">
                <CardHeader class="flex flex-row items-center justify-between gap-2 sm:flex">
                    <CardTitle class="text-sm font-medium text-muted-foreground">{title}</CardTitle>
                    <span class="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted text-muted-foreground [&>svg]:size-4">
                        {icon}
                    </span>
                </CardHeader>
                <CardContent>
                    <div class="flex flex-col gap-1">
                        {value}
                        {detail.map(|detail| view! { <span class="text-xs text-muted-foreground">{detail}</span> })}
                    </div>
                </CardContent>
            </Card>
        </a>
    }
    .into_any()
}
