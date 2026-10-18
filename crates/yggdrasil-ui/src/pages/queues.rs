//! Pagine delle code del tenant.

use crate::pages::{PageHeader, TenantShell, path_param};
use leptos::prelude::*;

/// Elenco (`Queues: Elenco`).
#[component]
pub fn QueuesPage() -> impl IntoView {
    let title = "Code".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Creazione (`Queues: Scrittura`).
#[component]
pub fn QueueNewPage() -> impl IntoView {
    let title = "Nuova coda".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Dettaglio e modifica (`Queues: Lettura`; la modifica richiede `Scrittura`).
#[component]
pub fn QueueDetailPage() -> impl IntoView {
    let title = format!("Coda {}", path_param("number"));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}
