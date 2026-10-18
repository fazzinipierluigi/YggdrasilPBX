//! Chiamate attive del tenant e della piattaforma.

use crate::pages::{PageHeader, PlatformShell, TenantShell};
use leptos::prelude::*;

/// Chiamate attive del tenant (`ActiveCalls: Elenco`).
#[component]
pub fn TenantCallsPage() -> impl IntoView {
    let title = "Chiamate attive".to_string();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </TenantShell>
    }
}

/// Chiamate attive di tutti i tenant (sessione di piattaforma).
#[component]
pub fn PlatformCallsPage() -> impl IntoView {
    let title = "Chiamate attive".to_string();
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </PlatformShell>
    }
}
