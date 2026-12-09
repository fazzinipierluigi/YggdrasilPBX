//! Tenant visti dalla piattaforma (`/platform/admin/tenants`, Fase 4,
//! pezzo 1, spec §6.6 e §11): l'elenco dei tenant e, scelto un tenant
//! (`?tenant=…`), la sua sezione «Utenti» con la creazione, la
//! reimpostazione della password e l'assegnazione dei ruoli (anche quelli
//! della privacy). La piattaforma non modifica, disattiva o elimina utenti:
//! le righe portano solo le azioni che il servizio le permette.

use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::ButtonVariant;
use crate::pages::manage::{
    ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SearchBox, SuccessNotice,
    link_button_class,
};
use crate::pages::users::{NewUserDialog, UserGrid, UsersTarget, users_notice};
use crate::pages::{PageHeader, PlatformShell};
use crate::server::{
    PlatformTenantRow, PlatformTenantUsersView, ui_platform_tenant_users_list,
    ui_platform_tenants_list,
};
use crate::users::{self as texts};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi.
const LOGIN: &str = "platform";

/// Pagina «Tenant» della piattaforma.
#[component]
pub fn PlatformTenantsPage() -> impl IntoView {
    let query = use_query_map().read_untracked();
    let chosen = query.get("tenant").filter(|slug| !slug.is_empty());
    let notice = users_notice(query.get("esito"));
    let users_search = RwSignal::new(String::new());
    let tenants = Resource::new(|| (), |_| ui_platform_tenants_list());
    let users = chosen
        .clone()
        .map(|slug| Resource::new(|| (), move |_| ui_platform_tenant_users_list(slug.clone())));
    let section = users.map(|users| {
        view! {
            <Suspense fallback=Loading>
                {move || {
                    Suspend::new(async move {
                        match users.await {
                            Ok(view) => {
                                view! { <TenantUsers view=view notice=notice search=users_search /> }
                                    .into_any()
                            }
                            Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                        }
                    })
                }}
            </Suspense>
        }
    });
    view! {
        <PlatformShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader
                    title=texts::PLATFORM_TENANTS_TITLE
                    description=texts::PLATFORM_TENANTS_DESCRIPTION
                />
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        let chosen = chosen.clone();
                        Suspend::new(async move {
                            match tenants.await {
                                Ok(rows) => {
                                    view! { <TenantGrid rows=rows chosen=chosen /> }.into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
                {section}
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Griglia dei tenant (pochi: senza ricerca, che la sezione degli utenti
/// ha già), con «Utenti» che apre la sezione del tenant.
#[component]
fn TenantGrid(rows: Vec<PlatformTenantRow>, chosen: Option<String>) -> impl IntoView {
    let columns = vec![
        GridColumn::new("slug", texts::COL_TENANT, 160).class("font-mono font-medium"),
        GridColumn::new("name", texts::COL_TENANT_NAME, 220).grow(),
        GridColumn::new("status", texts::COL_STATUS, 120),
    ];
    let cell = Arc::new(
        |row: &PlatformTenantRow, column: &'static str| match column {
            "slug" => row.slug.clone().into_any(),
            "name" => row.display_name.clone().into_any(),
            _ => {
                if row.active {
                    view! { <Badge variant=BadgeVariant::Secondary>{texts::TENANT_ACTIVE}</Badge> }
                        .into_any()
                } else {
                    view! { <Badge variant=BadgeVariant::Outline>{texts::TENANT_SUSPENDED}</Badge> }
                        .into_any()
                }
            }
        },
    );
    let actions = Arc::new(move |row: &PlatformTenantRow| {
        let current = chosen.as_deref() == Some(row.slug.as_str());
        let variant = if current {
            ButtonVariant::Default
        } else {
            ButtonVariant::Outline
        };
        let href = format!("/platform/admin/tenants?tenant={}", row.slug);
        view! {
            <a
                href=href
                rel="external"
                class=format!("{} h-8 px-3", link_button_class(variant))
                aria-current=current.then_some("true")
            >
                {texts::SHOW_USERS}
            </a>
        }
        .into_any()
    });
    view! {
        <ListGrid
            label=texts::PLATFORM_TENANTS_TITLE
            columns=columns
            rows=Signal::stored(rows)
            row_key=Arc::new(|row: &PlatformTenantRow| row.slug.clone())
            cell=cell
            row_href=Arc::new(|_: &PlatformTenantRow| None)
            actions=actions
            actions_width=120
            empty=|| texts::NO_TENANTS
            unbounded=true
        />
    }
    .into_any()
}

/// Sezione «Utenti» del tenant scelto.
#[component]
fn TenantUsers(
    view: PlatformTenantUsersView,
    notice: Option<&'static str>,
    search: RwSignal<String>,
) -> impl IntoView {
    let target = UsersTarget::Platform(view.tenant.clone());
    let title = format!("{} — {}", texts::PLATFORM_TENANT_USERS_TITLE, view.tenant);
    let label = title.clone();
    view! {
        <section data-name="TenantUsers" aria-label=label class="flex flex-col gap-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <h2 class="text-base font-semibold">{title}</h2>
                <NewUserDialog target=target.clone() roles=view.roles.clone() />
            </div>
            {notice.map(|message| view! { <SuccessNotice message=message /> })}
            <SearchBox search=search placeholder=texts::SEARCH_USERS />
            <UserGrid rows=view.users roles=view.roles target=target search=search />
        </section>
    }
    .into_any()
}
