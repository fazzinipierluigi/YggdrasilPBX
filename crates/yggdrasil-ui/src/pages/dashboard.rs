//! Dashboard: stato di Asterisk e di MongoDB.
//!
//! [`SystemStatusPanel`] carica `system_status` in SSR (`Resource`) e lo
//! aggiorna ogni [`REFRESH_SECONDS`] secondi dal client. L'intervallo si
//! ferma quando il componente viene smontato (`on_cleanup`): nessun timer
//! sopravvive alla navigazione. [`StatusView`] disegna i dati ed è
//! indipendente dalla server function.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::card::{Card, CardContent, CardHeader, CardTitle};
use crate::server::{AsteriskState, SystemStatus, error_message, system_status};
use leptos::prelude::*;
use std::time::Duration;

/// Ogni quanti secondi il client chiede di nuovo lo stato.
pub const REFRESH_SECONDS: u64 = 5;

/// Stato del sistema per il tenant `tenant` (`Stato: Lettura`) o per la
/// piattaforma (`None`).
#[component]
pub fn SystemStatusPanel(tenant: Option<String>) -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let status = Resource::new(
        move || refresh.get(),
        move |_| system_status(tenant.clone()),
    );
    refresh_periodically(refresh);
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
                            view! {
                                <Alert
                                    class="border-destructive/50 text-destructive"
                                    attr:role="alert"
                                >
                                    <AlertDescription>{error_message(&error)}</AlertDescription>
                                </Alert>
                            }
                                .into_any()
                        }
                    })
            }}
        </Transition>
    }
}

/// Incrementa `refresh` ogni [`REFRESH_SECONDS`] secondi, solo nel browser
/// (gli effetti non girano durante l'SSR), e ferma l'intervallo allo
/// smontaggio del componente.
fn refresh_periodically(refresh: RwSignal<u32>) {
    let handle: StoredValue<Option<IntervalHandle>, LocalStorage> = StoredValue::new_local(None);
    Effect::new(move |_| {
        let started = set_interval_with_handle(
            move || refresh.update(|count| *count = count.wrapping_add(1)),
            Duration::from_secs(REFRESH_SECONDS),
        );
        if let Ok(started) = started {
            handle.set_value(Some(started));
        }
    });
    on_cleanup(move || {
        if let Some(started) = handle.get_value() {
            started.clear();
        }
    });
}

/// Card di Asterisk e di MongoDB.
#[component]
pub fn StatusView(status: SystemStatus) -> impl IntoView {
    let asterisk = status.asterisk;
    let running = asterisk.state == AsteriskState::Running;
    let (state_label, state_ok) = match asterisk.state {
        AsteriskState::Installing => ("In installazione", None),
        AsteriskState::Starting => ("In avvio", None),
        AsteriskState::Running => ("In esecuzione", Some(true)),
        AsteriskState::Restarting => ("In riavvio", None),
        AsteriskState::Stopped => ("Fermo", Some(false)),
    };
    // L'esito conservato dal processo precedente non dice nulla su quello
    // nuovo: si mostra solo con Asterisk in esecuzione.
    let health_label = match asterisk.last_health_ok {
        Some(true) => "Superato",
        Some(false) => "Non superato",
        None => "Non ancora eseguito",
    };
    let health = running.then_some(health_label);
    let last_restart = asterisk
        .last_restart_unix
        .map_or_else(|| "Mai riavviato".to_string(), format_restart);
    let (mongo_label, mongo_ok) = if status.mongo_ok {
        ("Raggiungibile", true)
    } else {
        ("Non raggiungibile", false)
    };
    view! {
        <div class="grid gap-4 md:grid-cols-2">
            <Card>
                <CardHeader>
                    <CardTitle>"Asterisk"</CardTitle>
                </CardHeader>
                <CardContent>
                    <div class="flex flex-col gap-2 text-sm">
                        <StatusBadge label=state_label ok=state_ok />
                        {health
                            .map(|health| {
                                view! {
                                    <p>
                                        <span class="text-muted-foreground">"Health check: "</span>
                                        <span>{health}</span>
                                    </p>
                                }
                            })}
                        <p>
                            <span class="text-muted-foreground">"Ultimo riavvio: "</span>
                            <span>{last_restart}</span>
                        </p>
                        <p>
                            <span class="text-muted-foreground">"Riavvii: "</span>
                            <span>{asterisk.restarts}</span>
                        </p>
                    </div>
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>"MongoDB"</CardTitle>
                </CardHeader>
                <CardContent>
                    <StatusBadge label=mongo_label ok=Some(mongo_ok) />
                </CardContent>
            </Card>
        </div>
    }
}

/// Etichetta di stato con un indicatore colorato (`ok`: verde, rosso, o
/// neutro se `None`).
#[component]
fn StatusBadge(label: &'static str, ok: Option<bool>) -> impl IntoView {
    let dot = match ok {
        Some(true) => "bg-green-500",
        Some(false) => "bg-destructive",
        None => "bg-muted-foreground",
    };
    view! {
        <p class="flex items-center gap-2 text-sm font-medium">
            <span class=format!("inline-block size-2 rounded-full {dot}") aria-hidden="true"></span>
            <span>{label}</span>
        </p>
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
