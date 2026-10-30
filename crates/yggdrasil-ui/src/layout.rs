//! Guscio delle pagine: `<head>` comune e layout delle pagine autenticate
//! (sidebar, barra superiore con utente, tema e logout).

use crate::components::ui::sidenav::{
    Sidenav, SidenavCollapsible, SidenavContent, SidenavGroup, SidenavGroupContent, SidenavHeader,
    SidenavInset, SidenavLink, SidenavMenu, SidenavMenuItem,
};
use crate::server::{AccessLevel, CurrentUser, Permissions};
use crate::theme_toggle::{ThemeScript, ThemeToggle};
use leptos::prelude::*;

/// Nome del prodotto, mostrato in ogni pagina.
pub const PRODUCT_NAME: &str = "Yggdrasil PBX";

/// Contenuto comune dell'`<head>`: codifica, viewport, foglio di stile del
/// sito e script del tema. Usato dalla shell e dai documenti d'errore.
///
/// Il foglio di stile è un `<link>` scritto qui e non il componente
/// `Stylesheet` di `leptos_meta`: quest'ultimo compare nell'HTML solo quando
/// l'integrazione con Axum raccoglie i meta (`ServerMetaContext`), mentre il
/// CSS deve esserci in ogni documento. Il markup è lo stesso (`id="leptos"`).
#[component]
pub fn HeadCommon() -> impl IntoView {
    view! {
        <meta charset="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <link id="leptos" rel="stylesheet" href="/pkg/yggdrasil.css" />
        <ThemeScript />
        <ScrollLockStub />
    }
}

/// Stub di `window.ScrollLock` (gli script inline dei componenti rust-ui
/// `dialog` e `select` lo chiamano): senza, un clic prima dell'idratazione
/// lancerebbe un'eccezione e il dialogo non si aprirebbe. Segnato con
/// `__stub`: `hydrate()` lo toglie prima di registrare quello vero
/// (`use_scroll_lock::init`, che non sostituisce un valore già presente).
#[component]
fn ScrollLockStub() -> impl IntoView {
    view! { <script inner_html=SCROLL_LOCK_STUB></script> }
}

const SCROLL_LOCK_STUB: &str = "if(!window.ScrollLock){window.ScrollLock={__stub:true,lock:function(){},unlock:function(){},isLocked:function(){return false;}};}";

/// Nome dell'utente della richiesta ([`CurrentUser`], messo nel contesto dal
/// server dopo la guardia). Calcolato sul server e serializzato nella pagina
/// per l'idratazione: il client non ha il contesto della richiesta.
fn current_user_name() -> Option<String> {
    SharedValue::new(|| use_context::<CurrentUser>().map(|user| user.name)).into_inner()
}

/// Voce della navigazione: destinazione, testo e se è la pagina corrente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavItem {
    pub href: String,
    pub label: &'static str,
    pub active: bool,
}

impl NavItem {
    fn new(href: String, label: &'static str) -> Self {
        Self {
            href,
            label,
            active: false,
        }
    }
}

/// Voci del tenant `tenant` che l'utente può aprire: ognuna richiede lo
/// stesso permesso della sua pagina in `UI_PAGES` (la dashboard
/// `Stato: Lettura`, gli elenchi `Elenco` sul loro modulo), così nessuna voce
/// porta a una pagina "Accesso negato". Eccezione voluta: "Impostazioni"
/// richiede `Cdr: Scrittura` nella barra, mentre la pagina si apre già con
/// `Cdr: Lettura` (in sola lettura).
pub fn tenant_nav(tenant: &str, permissions: &Permissions) -> Vec<NavItem> {
    let entries: [(&str, &'static str, AccessLevel, AccessLevel); 9] = [
        ("", "Dashboard", permissions.stato, AccessLevel::Lettura),
        (
            "admin/extensions",
            "Interni",
            permissions.extensions,
            AccessLevel::Elenco,
        ),
        (
            "admin/queues",
            "Code",
            permissions.queues,
            AccessLevel::Elenco,
        ),
        (
            "admin/trunks",
            "Trunk",
            permissions.trunks,
            AccessLevel::Elenco,
        ),
        (
            "admin/outbound-routes",
            "Rotte in uscita",
            permissions.routes,
            AccessLevel::Elenco,
        ),
        (
            "admin/inbound-routes",
            "Rotte in entrata",
            permissions.routes,
            AccessLevel::Elenco,
        ),
        (
            "admin/calls",
            "Chiamate attive",
            permissions.active_calls,
            AccessLevel::Elenco,
        ),
        (
            "admin/cdr",
            "Registro chiamate",
            permissions.cdr,
            AccessLevel::Lettura,
        ),
        (
            "admin/settings",
            "Impostazioni",
            permissions.cdr,
            AccessLevel::Scrittura,
        ),
    ];
    entries
        .into_iter()
        .filter(|(_, _, level, required)| level >= required)
        .map(|(path, label, _, _)| NavItem::new(format!("/{tenant}/{path}"), label))
        .collect()
}

/// Voci della piattaforma (la sessione di piattaforma le apre tutte).
pub fn platform_nav() -> Vec<NavItem> {
    vec![
        NavItem::new("/platform/".to_string(), "Dashboard"),
        NavItem::new("/platform/admin/trunks".to_string(), "Trunk IP"),
        NavItem::new("/platform/admin/calls".to_string(), "Chiamate attive"),
    ]
}

/// Segna come attiva la voce della pagina `path`: lo stesso percorso o una
/// pagina sotto di esso (`/acme/admin/extensions/new` per "Interni"). La
/// stessa regola di `SidenavLink`; la dashboard (`/acme/`) è attiva solo sul
/// suo percorso.
pub fn mark_active(items: Vec<NavItem>, path: &str) -> Vec<NavItem> {
    items
        .into_iter()
        .map(|item| {
            let active = path == item.href || path.starts_with(&format!("{}/", item.href));
            NavItem { active, ..item }
        })
        .collect()
}

/// Layout delle pagine autenticate: sidebar con le voci `nav`, barra
/// superiore con il menu per schermi stretti (le stesse voci), nome utente,
/// interruttore del tema e il form di logout `logout`, contenuto della
/// pagina.
///
/// I collegamenti sono `rel="external"`: la navigazione ricarica la pagina
/// dal server, così ogni pagina protetta passa sempre dalla guardia.
///
/// Il menu per schermi stretti è un `<details>`: si apre senza JavaScript e
/// senza `SidenavTrigger` (vietato, vedi `clippy.toml`).
#[component]
pub fn AppShell(nav: Vec<NavItem>, logout: AnyView, children: Children) -> impl IntoView {
    let user = current_user_name();
    let path = leptos_router::hooks::use_location()
        .pathname
        .get_untracked();
    let nav = mark_active(nav, &path);
    // Senza voci (nessun permesso) niente menu per schermi stretti.
    let nav_is_empty = nav.is_empty();
    let sidebar = nav
        .clone()
        .into_iter()
        .map(|item| {
            view! {
                <SidenavMenuItem>
                    <SidenavLink href=item.href attr:rel="external">
                        {item.label}
                    </SidenavLink>
                </SidenavMenuItem>
            }
        })
        .collect_view();
    let mobile = nav
        .into_iter()
        .map(|item| {
            view! {
                <li>
                    <a
                        data-name="MobileNavLink"
                        href=item.href
                        rel="external"
                        aria-current=if item.active { "page" } else { "false" }
                        class="flex h-9 items-center rounded-md px-3 text-sm hover:bg-accent hover:text-accent-foreground aria-[current=page]:bg-accent aria-[current=page]:font-semibold aria-[current=page]:text-accent-foreground"
                    >
                        {item.label}
                    </a>
                </li>
            }
        })
        .collect_view();
    view! {
        // Non `SidenavWrapper`: registra un ascoltatore di tastiera su
        // `window` anche durante l'SSR, dove wasm-bindgen non è implementato
        // e il panic interromperebbe il processo. Queste sono le sue classi.
        <div class="group/sidenav-wrapper flex min-h-svh w-full" data-name="SidenavWrapper">
            <Sidenav data_collapsible=SidenavCollapsible::None class="hidden md:flex border-r">
                <SidenavHeader>
                    <span class="px-2 py-1 text-sm font-semibold text-primary">{PRODUCT_NAME}</span>
                </SidenavHeader>
                <SidenavContent>
                    <SidenavGroup>
                        <SidenavGroupContent>
                            <SidenavMenu>{sidebar}</SidenavMenu>
                        </SidenavGroupContent>
                    </SidenavGroup>
                </SidenavContent>
            </Sidenav>
            <SidenavInset>
                <header class="relative flex h-14 items-center gap-2 border-b px-4">
                    {(!nav_is_empty)
                        .then(|| {
                            view! {
                                <details data-name="MobileNav" class="group md:hidden">
                                    <summary class="flex h-9 cursor-pointer list-none items-center gap-2 rounded-md border px-3 text-sm font-medium hover:bg-accent [&::-webkit-details-marker]:hidden">
                                        "Menu"
                                    </summary>
                                    <nav
                                        aria-label="Navigazione"
                                        class="absolute left-2 right-2 top-14 z-50 rounded-md border bg-background p-2 shadow-lg"
                                    >
                                        <ul class="flex flex-col gap-1">{mobile}</ul>
                                    </nav>
                                </details>
                            }
                        })}
                    <span class="text-sm font-semibold text-primary md:hidden">{PRODUCT_NAME}</span>
                    <div class="ml-auto flex items-center gap-2">
                        {user
                            .map(|name| {
                                view! {
                                    <span class="text-sm text-muted-foreground" data-name="CurrentUser">
                                        {name}
                                    </span>
                                }
                            })}
                        <ThemeToggle />
                        {logout}
                    </div>
                </header>
                <main class="flex-1 p-4 md:p-6">{children()}</main>
            </SidenavInset>
        </div>
    }
}
