//! Pagine delle rotte in uscita del tenant.

use crate::pages::{PageHeader, TenantShell, path_param};
use leptos::prelude::*;

/// Elenco (`Routes: Elenco`).
#[component]
pub fn OutboundRoutesPage() -> impl IntoView {
    let title = "Rotte in uscita".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Creazione (`Routes: Scrittura`).
#[component]
pub fn OutboundRouteNewPage() -> impl IntoView {
    let title = "Nuova rotta in uscita".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Dettaglio e modifica (`Routes: Lettura`; la modifica richiede `Scrittura`).
#[component]
pub fn OutboundRouteDetailPage() -> impl IntoView {
    let title = format!("Rotta in uscita {}", path_param("name"));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}
