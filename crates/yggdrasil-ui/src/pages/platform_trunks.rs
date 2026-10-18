//! Trunk autenticati per IP visti dalla piattaforma: richieste e approvati.

use crate::pages::{PageHeader, PlatformShell};
use leptos::prelude::*;

/// Trunk IP (sessione di piattaforma).
#[component]
pub fn PlatformTrunksPage() -> impl IntoView {
    let title = "Trunk IP".to_string();
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-6">
                <PageHeader title=title />
            </div>
        </PlatformShell>
    }
}
