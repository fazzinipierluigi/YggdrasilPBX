//! Pagine dei trunk del tenant.

use crate::pages::{PageHeader, TenantShell, path_param};
use leptos::prelude::*;

/// Elenco (`Trunks: Elenco`).
#[component]
pub fn TrunksPage() -> impl IntoView {
    let title = "Trunk".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Creazione (`Trunks: Scrittura`).
#[component]
pub fn TrunkNewPage() -> impl IntoView {
    let title = "Nuovo trunk".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Dettaglio e modifica (`Trunks: Lettura`; la modifica richiede `Scrittura`).
#[component]
pub fn TrunkDetailPage() -> impl IntoView {
    let title = format!("Trunk {}", path_param("name"));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}
