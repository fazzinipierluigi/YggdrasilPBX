//! Pagine degli interni del tenant (riempite con le server function di gestione).

use crate::pages::{PageHeader, TenantShell, path_param};
use leptos::prelude::*;

/// Elenco (`Extensions: Elenco`).
#[component]
pub fn ExtensionsPage() -> impl IntoView {
    let title = "Interni".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Creazione (`Extensions: Scrittura`).
#[component]
pub fn ExtensionNewPage() -> impl IntoView {
    let title = "Nuovo interno".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Dettaglio e modifica (`Extensions: Lettura`; la modifica richiede `Scrittura`).
#[component]
pub fn ExtensionDetailPage() -> impl IntoView {
    let title = format!("Interno {}", path_param("number"));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}
