//! Pagine della UI. Ogni percorso ha una voce in
//! `yggdrasil_server::ui_auth::UI_PAGES` con il suo accesso.

pub mod calls;
pub mod cdr;
pub mod dashboard;
pub mod errors;
pub mod extensions;
pub mod inbound_routes;
pub mod login;
pub mod manage;
pub mod outbound_routes;
pub mod platform_trunks;
pub mod queues;
pub mod settings;
pub mod setup;
pub mod trunks;

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::layout::{AppShell, platform_nav, tenant_nav};
use crate::pages::dashboard::{PlatformCountsPanel, SystemStatusPanel, TenantCountsPanel};
use crate::server::{PlatformLogout, TenantLogout, current_permissions};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;

/// Segmento `name` del percorso della pagina corrente (vuoto se manca).
pub fn path_param(name: &str) -> String {
    use_params_map()
        .read_untracked()
        .get(name)
        .unwrap_or_default()
}

/// Guscio delle pagine del tenant del percorso: navigazione filtrata per i
/// permessi dell'utente (dal contesto, messi dalla guardia) e "Esci".
#[component]
pub fn TenantShell(children: Children) -> impl IntoView {
    let tenant = path_param("tenant");
    let nav = tenant_nav(&tenant, &current_permissions());
    let logout = view! { <TenantLogoutForm tenant=tenant /> }.into_any();
    view! {
        <AppShell nav=nav logout=logout>
            {children()}
        </AppShell>
    }
}

/// Guscio delle pagine della piattaforma.
#[component]
pub fn PlatformShell(children: Children) -> impl IntoView {
    let logout = view! { <PlatformLogoutForm /> }.into_any();
    view! {
        <AppShell nav=platform_nav() logout=logout>
            {children()}
        </AppShell>
    }
}

/// Intestazione di una pagina: titolo e, a destra, le azioni.
#[component]
pub fn PageHeader(
    #[prop(into)] title: String,
    #[prop(optional_no_strip)] actions: Option<AnyView>,
) -> impl IntoView {
    view! {
        <div class="flex flex-wrap items-center justify-between gap-3">
            <h1 class="text-2xl font-semibold">{title}</h1>
            {actions}
        </div>
    }
}

/// Dashboard del tenant (richiede `Stato: Lettura`).
#[component]
pub fn TenantDashboard() -> impl IntoView {
    let tenant = path_param("tenant");
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <h1 class="text-2xl font-semibold">"Dashboard"</h1>
                <TenantCountsPanel tenant=tenant.clone() />
                <h2 class="text-lg font-semibold">"Stato del sistema"</h2>
                <SystemStatusPanel tenant=Some(tenant) />
            </div>
        </TenantShell>
    }
}

/// Dashboard della piattaforma (richiede la sessione di piattaforma).
#[component]
pub fn PlatformDashboard() -> impl IntoView {
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-6">
                <h1 class="text-2xl font-semibold">"Piattaforma"</h1>
                <PlatformCountsPanel />
                <h2 class="text-lg font-semibold">"Stato del sistema"</h2>
                <SystemStatusPanel tenant=None />
            </div>
        </PlatformShell>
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
