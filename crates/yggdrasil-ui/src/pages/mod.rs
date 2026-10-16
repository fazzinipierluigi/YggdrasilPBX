//! Pagine della UI. Ogni percorso ha una voce in
//! `yggdrasil_server::ui_auth::UI_PAGES` con il suo accesso.

pub mod dashboard;
pub mod errors;
pub mod login;
pub mod setup;

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::layout::AppShell;
use crate::pages::dashboard::SystemStatusPanel;
use crate::server::{PlatformLogout, TenantLogout};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;

/// Dashboard del tenant (richiede `Stato: Lettura`).
#[component]
pub fn TenantDashboard() -> impl IntoView {
    let tenant = use_params_map()
        .read_untracked()
        .get("tenant")
        .unwrap_or_default();
    let logout = view! { <TenantLogoutForm tenant=tenant.clone() /> }.into_any();
    view! {
        <AppShell home=format!("/{tenant}/") nav_label="Dashboard" logout=logout>
            <div class="flex flex-col gap-6">
                <h1 class="text-2xl font-semibold">"Dashboard"</h1>
                <SystemStatusPanel tenant=Some(tenant) />
            </div>
        </AppShell>
    }
}

/// Dashboard della piattaforma (richiede la sessione di piattaforma).
#[component]
pub fn PlatformDashboard() -> impl IntoView {
    let logout = view! { <PlatformLogoutForm /> }.into_any();
    view! {
        <AppShell home="/platform/" nav_label="Piattaforma" logout=logout>
            <div class="flex flex-col gap-6">
                <h1 class="text-2xl font-semibold">"Piattaforma"</h1>
                <SystemStatusPanel tenant=None />
            </div>
        </AppShell>
    }
}

/// Pulsante "Esci" del tenant: form verso `tenant_logout`.
#[component]
fn TenantLogoutForm(tenant: String) -> impl IntoView {
    let action = ServerAction::<TenantLogout>::new();
    view! {
        <ActionForm action=action>
            <input type="hidden" name="tenant" value=tenant />
            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm>
                "Esci"
            </Button>
        </ActionForm>
    }
}

/// Pulsante "Esci" della piattaforma: form verso `platform_logout`.
#[component]
fn PlatformLogoutForm() -> impl IntoView {
    let action = ServerAction::<PlatformLogout>::new();
    view! {
        <ActionForm action=action>
            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm>
                "Esci"
            </Button>
        </ActionForm>
    }
}
