//! Pagine della UI. Ogni percorso ha una voce in
//! `yggdrasil_server::ui_auth::UI_PAGES` con il suo accesso.

pub mod actuator_runs;
pub mod actuator_steps;
pub mod actuators;
pub mod applications;
pub mod backup;
pub mod calls;
pub mod cdr;
pub mod cdr_path;
pub mod classes;
pub mod conferences;
pub mod contacts;
pub mod cti;
pub mod dashboard;
pub mod destination;
pub mod dynamic_route_runs;
pub mod dynamic_routes;
pub mod encryption;
pub mod errors;
pub mod extension_link;
pub mod extensions;
pub mod firmware;
pub mod flow_steps;
pub mod follow_me;
pub mod inbound_routes;
pub mod inbound_rules;
pub mod ivrs;
pub mod login;
pub mod manage;
pub mod outbound_routes;
pub mod outbound_rules;
pub mod paging;
pub mod parking;
pub mod password;
pub mod personal_contacts;
pub mod personal_tokens;
pub mod phone_directory;
pub mod phone_files;
pub mod phone_keys;
pub mod phones;
pub mod platform_scripts;
pub mod platform_tenants;
pub mod platform_trunks;
pub mod presence;
pub mod provisioning;
pub mod queue_apps;
pub mod queues;
pub mod record_option;
pub mod recordings;
pub mod ring_groups;
pub mod roles;
pub mod route_rules;
pub mod schedule_rules;
pub mod schedules;
pub mod scripts;
pub mod secretary_filter;
pub mod security;
pub mod settings;
pub mod setup;
pub mod sip_tls;
pub mod sounds;
pub mod trunk_pricing;
pub mod trunks;
pub mod users;
pub mod vault;
pub mod voicemail;
pub mod voicemail_box;
pub mod webhooks;
pub mod webphone;

use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::layout::{AppShell, PathViewMenuState, platform_nav, tenant_nav_groups};
use crate::pages::dashboard::{PlatformCountsPanel, SystemStatusPanel, TenantCountsPanel};
use crate::pages::manage::{ErrorAlert, use_hydrated};
use crate::server::{AccessLevel, ManageError, PlatformLogout, TenantLogout, current_permissions};
use icons::LogOut;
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

/// Va alla pagina `path` caricandola dal server.
pub fn go(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
}

/// Errore di un'azione confermata, sotto la domanda.
#[component]
pub fn ActionError(
    #[prop(into)] error: Signal<Option<ManageError>>,
    tenant: String,
) -> impl IntoView {
    move || {
        error
            .get()
            .map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
    }
}

/// Dialogo di conferma di un'azione: la domanda `title`, la spiegazione
/// facoltativa, l'errore dell'azione e i pulsanti «Annulla» e `confirm`
/// (spento prima dell'idratazione e durante l'azione). Riuscita l'azione,
/// carica `done_href` dal server. `children` è il pulsante o la chiave che
/// apre il dialogo: si costruisce dentro il dialogo, di cui legge il
/// contesto.
#[component]
pub fn ConfirmActionDialog(
    children: Children,
    #[prop(into)] title: String,
    #[prop(default = None)] description: Option<&'static str>,
    action: Action<(), Result<(), ManageError>>,
    #[prop(into)] done_href: String,
    #[prop(into)] tenant: String,
    confirm: &'static str,
    #[prop(default = ButtonVariant::Destructive)] variant: ButtonVariant,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let pending = action.pending();
    let error = Signal::derive(move || action.value().get().and_then(Result::err));
    Effect::new(move |_| {
        if let Some(Ok(())) = action.value().get() {
            go(&done_href);
        }
    });
    view! {
        <AlertDialog>
            {children()}
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{title}</AlertDialogTitle>
                        {description.map(|text| view! { <AlertDialogDescription>{text}</AlertDialogDescription> })}
                    </AlertDialogHeader>
                    <ActionError error=error tenant=tenant />
                    <AlertDialogFooter>
                        <AlertDialogClose>"Annulla"</AlertDialogClose>
                        <Button
                            variant=variant
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending.get()
                            on:click=move |_| {
                                action.dispatch(());
                            }
                        >
                            {confirm}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

/// Avvia gli script dei componenti di rust-ui sotto `root` creati dal
/// client (i menu delle righe della segreteria di «Il mio telefono», il
/// `Select` «Microfono» del telefono nel browser): una copia di ciascuno,
/// inserita e tolta subito, li esegue una volta. Gli script si proteggono da
/// un secondo avvio (`data-initialized`), quindi una copia in più non fa
/// danni.
pub(crate) fn arm_scripts(root: &web_sys::Element) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(body) = document.body() else {
        return;
    };
    let Ok(scripts) = root.query_selector_all("script:not([data-cti-armed])") else {
        return;
    };
    for index in 0..scripts.length() {
        let Some(node) = scripts.item(index) else {
            continue;
        };
        let code = node.text_content().unwrap_or_default();
        if let Ok(element) = wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(node) {
            let _ = element.set_attribute("data-cti-armed", "");
        }
        if let Ok(copy) = document.create_element("script") {
            copy.set_text_content(Some(&code));
            if body.append_child(&copy).is_ok() {
                copy.remove();
            }
        }
    }
}

/// Guscio delle pagine del tenant del percorso: navigazione filtrata per i
/// permessi dell'utente (dal contesto, messi dalla guardia), il tenant sotto
/// il marchio e "Esci". Con `WebCti: Scrittura` crea il contesto del
/// telefono nel browser ([`crate::webphone::WebPhone`]).
#[component]
pub fn TenantShell(children: Children) -> impl IntoView {
    let tenant = path_param("tenant");
    let permissions = current_permissions();
    let nav = tenant_nav_groups(&tenant, &permissions);
    let scope = tenant.clone();
    // La vista del percorso nel menu utente, per chi legge il registro.
    let path_view =
        (permissions.cdr >= AccessLevel::Lettura).then(|| PathViewMenuState::new(tenant.clone()));
    // Nel contesto per le pagine (il registro chiamate segue la scelta fatta
    // dal menu senza ricaricare).
    if let Some(state) = path_view {
        provide_context(state);
    }
    // Il telefono nel browser vive nel guscio del tenant (spec 12 §15.1),
    // solo per chi può usare la Web CTI, con la sua barra (§16.3).
    if permissions.web_cti >= AccessLevel::Scrittura {
        crate::webphone::provide_web_phone(tenant.clone());
    }
    let password_href = Some(format!("/{tenant}/password"));
    let logout = move || view! { <TenantLogoutForm tenant=tenant.clone() /> };
    view! {
        <AppShell nav=nav scope=scope logout=logout path_view=path_view password_href=password_href>
            {children()}
            <webphone::PhoneBar />
        </AppShell>
    }
}

/// Guscio di «Il mio telefono»: pagina a sé senza sidebar
/// ([`crate::layout::PhoneShell`]). Come [`TenantShell`] crea il telefono
/// nel browser, ma senza la barra del telefono: la pagina è il telefono.
#[component]
pub fn TenantPhoneShell(children: Children) -> impl IntoView {
    let tenant = path_param("tenant");
    let permissions = current_permissions();
    if permissions.web_cti >= AccessLevel::Scrittura {
        crate::webphone::provide_web_phone(tenant.clone());
    }
    let panel_href = crate::layout::panel_href(&tenant, &permissions);
    let password_href = Some(format!("/{tenant}/password"));
    let logout = move || view! { <TenantLogoutForm tenant=tenant.clone() /> };
    view! {
        <crate::layout::PhoneShell panel_href=panel_href logout=logout password_href=password_href>
            {children()}
        </crate::layout::PhoneShell>
    }
}

/// Guscio delle pagine della piattaforma.
#[component]
pub fn PlatformShell(children: Children) -> impl IntoView {
    view! {
        <AppShell nav=platform_nav() scope="Piattaforma" logout=|| view! { <PlatformLogoutForm /> }>
            {children()}
        </AppShell>
    }
}

/// Intestazione compatta di una pagina: titolo e descrizione facoltativa
/// sulla stessa fascia, le azioni a destra.
#[component]
pub fn PageHeader(
    #[prop(into)] title: String,
    #[prop(optional, into)] description: Option<String>,
    #[prop(optional_no_strip)] actions: Option<AnyView>,
) -> impl IntoView {
    view! {
        <div class="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <div class="flex min-w-0 flex-1 basis-80 flex-wrap items-baseline gap-x-3 gap-y-1">
                <h1 class="text-xl font-semibold tracking-tight">{title}</h1>
                {description.map(|text| view! { <p class="text-sm text-muted-foreground">{text}</p> })}
            </div>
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
            <div class="flex flex-col gap-3">
                <PageHeader title="Dashboard" />
                <TenantCountsPanel tenant=tenant.clone() />
                <h2 class="text-sm font-semibold text-muted-foreground">"Stato del sistema"</h2>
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
            <div class="flex flex-col gap-3">
                <PageHeader title="Piattaforma" />
                <PlatformCountsPanel />
                <h2 class="text-sm font-semibold text-muted-foreground">"Stato del sistema"</h2>
                <SystemStatusPanel tenant=None />
            </div>
        </PlatformShell>
    }
}

/// Classi del pulsante "Esci" nel menu utente: una voce del Dropdown Menu
/// (`DropdownMenuAction` è `type="button"` e non invierebbe il form).
const LOGOUT_BUTTON_CLASS: &str =
    "h-auto w-full justify-start gap-2 px-0 py-0 font-normal hover:bg-transparent";

/// Voce "Esci" del tenant: form verso `tenant_logout`.
#[component]
pub(crate) fn TenantLogoutForm(tenant: String) -> impl IntoView {
    let action = ServerAction::<TenantLogout>::new();
    view! {
        <ActionForm action=action attr:class="w-full">
            <input type="hidden" name="tenant" value=tenant />
            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm class=LOGOUT_BUTTON_CLASS>
                <LogOut />
                <span>"Esci"</span>
            </Button>
        </ActionForm>
    }
}

/// Voce "Esci" della piattaforma: form verso `platform_logout`.
#[component]
fn PlatformLogoutForm() -> impl IntoView {
    let action = ServerAction::<PlatformLogout>::new();
    view! {
        <ActionForm action=action attr:class="w-full">
            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm class=LOGOUT_BUTTON_CLASS>
                <LogOut />
                <span>"Esci"</span>
            </Button>
        </ActionForm>
    }
}
