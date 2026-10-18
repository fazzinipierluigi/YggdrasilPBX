//! Pagine delle rotte in entrata del tenant.

use crate::pages::{PageHeader, TenantShell, path_param};
use leptos::prelude::*;

/// Elenco (`Routes: Elenco`).
#[component]
pub fn InboundRoutesPage() -> impl IntoView {
    let title = "Rotte in entrata".to_string();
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
pub fn InboundRouteNewPage() -> impl IntoView {
    let title = "Nuova rotta in entrata".to_string();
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
pub fn InboundRouteDetailPage() -> impl IntoView {
    let title = format!("Rotta in entrata {}", path_param("name"));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}
