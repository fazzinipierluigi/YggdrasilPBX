//! Guscio delle pagine: `<head>` comune e layout delle pagine autenticate,
//! dal blocco rust-ui sidenav07 ("Collapsible Sidenav with Icons"): sidebar
//! a gruppi con icone e menu utente, barra superiore con trigger e
//! breadcrumb, Sheet con lo stesso contenuto sugli schermi stretti.

use crate::components::ui::avatar::{Avatar, AvatarFallback};
use crate::components::ui::breadcrumb::{
    Breadcrumb, BreadcrumbItem, BreadcrumbLink, BreadcrumbList, BreadcrumbPage, BreadcrumbSeparator,
};
use crate::components::ui::button::{ButtonSize, ButtonVariant};
use crate::components::ui::dropdown_menu::{
    DropdownMenu, DropdownMenuAction, DropdownMenuAlign, DropdownMenuContent, DropdownMenuGroup,
    DropdownMenuItem, DropdownMenuLabel, DropdownMenuPosition, DropdownMenuSeparator,
    DropdownMenuTrigger,
};
use crate::components::ui::separator::{Separator, SeparatorOrientation};
use crate::components::ui::sonner::{SonnerContainer, SonnerList, SonnerPosition};
use crate::components::ui::sheet::{
    Sheet, SheetContent, SheetContext, SheetDirection, SheetTrigger,
};
use crate::components::ui::sidenav::{
    Sidenav, SidenavCollapsible, SidenavContent, SidenavFooter, SidenavGroup, SidenavGroupContent,
    SidenavGroupLabel, SidenavHeader, SidenavInset, SidenavLink, SidenavMenu, SidenavMenuItem,
    SidenavTrigger, SidenavVariant, SidenavWrapper,
};
use crate::server::{AccessLevel, CurrentUser, Permissions};
use crate::theme_toggle::{THEME_TOGGLE_SCRIPT, ThemeScript};
use icons::{
    ChevronsUpDown, History, LayoutDashboard, ListOrdered, Moon, Network, PanelLeft, Phone,
    PhoneCall, PhoneIncoming, PhoneOutgoing, Server, Settings, Sun, TreePine,
};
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

/// Icona di una voce della navigazione (set Lucide del crate `icons`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    Dashboard,
    ActiveCalls,
    CallLog,
    Extensions,
    Queues,
    Trunks,
    OutboundRoutes,
    InboundRoutes,
    Settings,
    IpTrunks,
}

impl NavIcon {
    /// Il gruppo della sidebar della voce con questa icona.
    pub fn group(self) -> &'static str {
        match self {
            Self::Dashboard | Self::ActiveCalls | Self::CallLog => "Panoramica",
            Self::Extensions
            | Self::Queues
            | Self::Trunks
            | Self::OutboundRoutes
            | Self::InboundRoutes => "Telefonia",
            Self::Settings => "Sistema",
            Self::IpTrunks => "Piattaforma",
        }
    }

    /// L'icona come vista.
    pub fn view(self) -> AnyView {
        match self {
            Self::Dashboard => view! { <LayoutDashboard /> }.into_any(),
            Self::ActiveCalls => view! { <PhoneCall /> }.into_any(),
            Self::CallLog => view! { <History /> }.into_any(),
            Self::Extensions => view! { <Phone /> }.into_any(),
            Self::Queues => view! { <ListOrdered /> }.into_any(),
            Self::Trunks => view! { <Network /> }.into_any(),
            Self::OutboundRoutes => view! { <PhoneOutgoing /> }.into_any(),
            Self::InboundRoutes => view! { <PhoneIncoming /> }.into_any(),
            Self::Settings => view! { <Settings /> }.into_any(),
            Self::IpTrunks => view! { <Server /> }.into_any(),
        }
    }
}

/// Voce della navigazione: destinazione, testo, icona e se è la pagina
/// corrente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavItem {
    pub href: String,
    pub label: &'static str,
    pub icon: NavIcon,
    pub active: bool,
}

impl NavItem {
    fn new(href: String, label: &'static str, icon: NavIcon) -> Self {
        Self {
            href,
            label,
            icon,
            active: false,
        }
    }
}

/// Gruppo di voci della sidebar, con la sua etichetta (`SidenavGroupLabel`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavGroup {
    pub label: &'static str,
    pub items: Vec<NavItem>,
}

/// Voci del tenant `tenant` che l'utente può aprire, in ordine, senza
/// gruppi (le usa anche la TUI). Ogni voce richiede lo stesso permesso della
/// sua pagina in `UI_PAGES` (la dashboard `Stato: Lettura`, gli elenchi
/// `Elenco` sul loro modulo), così nessuna voce porta a una pagina "Accesso
/// negato". Eccezione voluta: "Impostazioni" richiede `Cdr: Scrittura` nella
/// barra, mentre la pagina si apre già con `Cdr: Lettura` (in sola lettura).
pub fn tenant_nav(tenant: &str, permissions: &Permissions) -> Vec<NavItem> {
    let entries: [(&str, &'static str, NavIcon, AccessLevel, AccessLevel); 9] = [
        (
            "",
            "Dashboard",
            NavIcon::Dashboard,
            permissions.stato,
            AccessLevel::Lettura,
        ),
        (
            "admin/extensions",
            "Interni",
            NavIcon::Extensions,
            permissions.extensions,
            AccessLevel::Elenco,
        ),
        (
            "admin/queues",
            "Code",
            NavIcon::Queues,
            permissions.queues,
            AccessLevel::Elenco,
        ),
        (
            "admin/trunks",
            "Trunk",
            NavIcon::Trunks,
            permissions.trunks,
            AccessLevel::Elenco,
        ),
        (
            "admin/outbound-routes",
            "Rotte in uscita",
            NavIcon::OutboundRoutes,
            permissions.routes,
            AccessLevel::Elenco,
        ),
        (
            "admin/inbound-routes",
            "Rotte in entrata",
            NavIcon::InboundRoutes,
            permissions.routes,
            AccessLevel::Elenco,
        ),
        (
            "admin/calls",
            "Chiamate attive",
            NavIcon::ActiveCalls,
            permissions.active_calls,
            AccessLevel::Elenco,
        ),
        (
            "admin/cdr",
            "Registro chiamate",
            NavIcon::CallLog,
            permissions.cdr,
            AccessLevel::Lettura,
        ),
        (
            "admin/settings",
            "Impostazioni",
            NavIcon::Settings,
            permissions.cdr,
            AccessLevel::Scrittura,
        ),
    ];
    entries
        .into_iter()
        .filter(|(_, _, _, level, required)| level >= required)
        .map(|(path, label, icon, _, _)| NavItem::new(format!("/{tenant}/{path}"), label, icon))
        .collect()
}

/// Gruppi della sidebar del tenant, nell'ordine in cui compaiono.
const TENANT_GROUPS: [&str; 3] = ["Panoramica", "Telefonia", "Sistema"];

/// Le voci di [`tenant_nav`] (stessi permessi) nei gruppi della sidebar
/// web: Panoramica, Telefonia, Sistema. Un gruppo senza voci non compare.
pub fn tenant_nav_groups(tenant: &str, permissions: &Permissions) -> Vec<NavGroup> {
    let items = tenant_nav(tenant, permissions);
    TENANT_GROUPS
        .into_iter()
        .map(|label| NavGroup {
            label,
            items: items
                .iter()
                .filter(|item| item.icon.group() == label)
                .cloned()
                .collect(),
        })
        .filter(|group| !group.items.is_empty())
        .collect()
}

/// Voci della piattaforma, in un solo gruppo (la sessione di piattaforma le
/// apre tutte).
pub fn platform_nav() -> Vec<NavGroup> {
    vec![NavGroup {
        label: "Piattaforma",
        items: vec![
            NavItem::new("/platform/".to_string(), "Dashboard", NavIcon::Dashboard),
            NavItem::new(
                "/platform/admin/trunks".to_string(),
                "Trunk IP",
                NavIcon::IpTrunks,
            ),
            NavItem::new(
                "/platform/admin/calls".to_string(),
                "Chiamate attive",
                NavIcon::ActiveCalls,
            ),
        ],
    }]
}

/// Segna come attiva la voce della pagina `path`: lo stesso percorso o una
/// pagina sotto di esso (`/acme/admin/extensions/new` per "Interni"). La
/// stessa regola di `SidenavLink`; la dashboard (`/acme/`) è attiva solo sul
/// suo percorso.
pub fn mark_active(groups: Vec<NavGroup>, path: &str) -> Vec<NavGroup> {
    groups
        .into_iter()
        .map(|group| NavGroup {
            items: group
                .items
                .into_iter()
                .map(|item| {
                    let active = path == item.href || path.starts_with(&format!("{}/", item.href));
                    NavItem { active, ..item }
                })
                .collect(),
            ..group
        })
        .collect()
}

/// Briciole della pagina `path` nella navigazione `groups` (già passata da
/// [`mark_active`]): gruppo e voce attiva, più "Nuovo" (`…/new`) o
/// "Modifica" (qualunque altra pagina sotto la voce). Vuote se nessuna voce
/// è attiva.
fn crumbs(
    groups: &[NavGroup],
    path: &str,
) -> Option<(&'static str, NavItem, Option<&'static str>)> {
    groups.iter().find_map(|group| {
        let item = group.items.iter().find(|item| item.active)?;
        let child = if path == item.href {
            None
        } else if path.ends_with("/new") {
            Some("Nuovo")
        } else {
            Some("Modifica")
        };
        Some((group.label, item.clone(), child))
    })
}

/// Breadcrumb della barra superiore: Sezione › Pagina (› Nuovo/Modifica).
/// La pagina è un collegamento solo sulle pagine figlie.
#[component]
fn ShellBreadcrumb(groups: Vec<NavGroup>, path: String) -> impl IntoView {
    let items = crumbs(&groups, &path).map(|(section, item, child)| {
        let page = match child {
            Some(child) => view! {
                <BreadcrumbItem>
                    <BreadcrumbLink attr:href=item.href attr:rel="external">
                        {item.label}
                    </BreadcrumbLink>
                </BreadcrumbItem>
                <BreadcrumbSeparator />
                <BreadcrumbItem>
                    <BreadcrumbPage>{child}</BreadcrumbPage>
                </BreadcrumbItem>
            }
            .into_any(),
            None => view! {
                <BreadcrumbItem>
                    <BreadcrumbPage>{item.label}</BreadcrumbPage>
                </BreadcrumbItem>
            }
            .into_any(),
        };
        view! {
            <BreadcrumbItem>{section}</BreadcrumbItem>
            <BreadcrumbSeparator />
            {page}
        }
    });
    view! {
        <Breadcrumb attr:aria-label="Percorso">
            <BreadcrumbList>{items}</BreadcrumbList>
        </Breadcrumb>
    }
}

/// Contenuto della sidebar, uguale nella sidebar e nello Sheet (come
/// `Sidenav07Content` del blocco): marchio, gruppi di voci, menu utente.
/// Dentro lo Sheet ogni voce lo chiude al clic (`data-sheet-close`).
#[component]
fn ShellSidenavContent(groups: Vec<NavGroup>, scope: String, user_menu: AnyView) -> impl IntoView {
    let sheet_target_id = use_context::<SheetContext>().map(|ctx| ctx.target_id);
    let groups = groups
        .into_iter()
        .map(|group| {
            let items = group
                .items
                .into_iter()
                .map(|item| {
                    let link = view! {
                        <SidenavLink href=item.href attr:rel="external">
                            {item.icon.view()}
                            <span>{item.label}</span>
                        </SidenavLink>
                    };
                    match sheet_target_id.clone() {
                        Some(target_id) => view! {
                            <SidenavMenuItem>
                                <div data-sheet-close=target_id>{link}</div>
                            </SidenavMenuItem>
                        }
                        .into_any(),
                        None => view! { <SidenavMenuItem>{link}</SidenavMenuItem> }.into_any(),
                    }
                })
                .collect_view();
            view! {
                <SidenavGroup>
                    <SidenavGroupLabel>{group.label}</SidenavGroupLabel>
                    <SidenavGroupContent>
                        <SidenavMenu>{items}</SidenavMenu>
                    </SidenavGroupContent>
                </SidenavGroup>
            }
        })
        .collect_view();
    view! {
        <SidenavHeader>
            <div class="flex items-center gap-2 p-1 group-data-[collapsible=Icon]:p-0">
                <span class="flex aspect-square size-8 shrink-0 items-center justify-center rounded-lg bg-sidenav-primary text-sidenav-primary-foreground [&>svg]:size-4">
                    <TreePine />
                </span>
                <div class="grid flex-1 leading-tight group-data-[collapsible=Icon]:hidden">
                    <span class="truncate text-base font-semibold">{PRODUCT_NAME}</span>
                    <span class="truncate text-xs text-muted-foreground">{scope}</span>
                </div>
            </div>
        </SidenavHeader>
        <SidenavContent>{groups}</SidenavContent>
        <SidenavFooter>{user_menu}</SidenavFooter>
    }
}

/// Menu utente del piede della sidebar (dalla demo `demo_dropdown_menu_user`
/// del blocco): avatar con l'iniziale e nome, cambio del tema, "Esci" con
/// il form di logout `logout`. Il contenuto resta nell'HTML del server (niente
/// `Portal`) e si apre sopra il trigger.
#[component]
fn UserMenu(user: Option<String>, logout: AnyView) -> impl IntoView {
    let name = user.unwrap_or_default();
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let label = name.clone();
    view! {
        <DropdownMenu align=DropdownMenuAlign::Start>
            <DropdownMenuTrigger class="flex h-12 w-full justify-between gap-2 border-0 bg-transparent px-2 hover:bg-sidenav-accent hover:text-sidenav-accent-foreground group-data-[collapsible=Icon]:size-8 group-data-[collapsible=Icon]:p-0">
                <span class="flex min-w-0 items-center gap-2">
                    <Avatar class="rounded-lg">
                        <AvatarFallback class="rounded-lg">{initial}</AvatarFallback>
                    </Avatar>
                    <span
                        class="truncate text-sm font-medium group-data-[collapsible=Icon]:hidden"
                        data-name="CurrentUser"
                    >
                        {name}
                    </span>
                </span>
                <span class="group-data-[collapsible=Icon]:hidden">
                    <ChevronsUpDown />
                </span>
            </DropdownMenuTrigger>
            <DropdownMenuContent class="w-56" position=DropdownMenuPosition::Top>
                <DropdownMenuLabel class="truncate">{label}</DropdownMenuLabel>
                <DropdownMenuGroup>
                    <DropdownMenuItem>
                        <DropdownMenuAction attr:onclick=THEME_TOGGLE_SCRIPT>
                            <Moon class="dark:hidden" />
                            <Sun class="hidden dark:block" />
                            <span class="dark:hidden">"Tema scuro"</span>
                            <span class="hidden dark:inline">"Tema chiaro"</span>
                        </DropdownMenuAction>
                    </DropdownMenuItem>
                </DropdownMenuGroup>
                <DropdownMenuSeparator class="my-1" />
                <DropdownMenuGroup>
                    <DropdownMenuItem>{logout}</DropdownMenuItem>
                </DropdownMenuGroup>
            </DropdownMenuContent>
        </DropdownMenu>
    }
}

/// Layout delle pagine autenticate (blocco sidenav07): sidebar a tutta
/// altezza con le voci `nav` a gruppi, marchio con `scope` (il tenant o
/// "Piattaforma") e menu utente con il form di logout `logout`; barra
/// superiore con il trigger della sidebar (che la riduce alle icone), il
/// trigger dello Sheet sugli schermi stretti e il breadcrumb; contenuto a
/// tutta larghezza con padding compatto (lo spazio dello schermo è usato,
/// nessun contenitore centrato).
///
/// `logout` è una funzione di vista e non una vista: il menu utente compare
/// due volte (sidebar e Sheet) e ogni copia ha il suo form.
///
/// I collegamenti sono `rel="external"`: la navigazione ricarica la pagina
/// dal server, così ogni pagina protetta passa sempre dalla guardia.
#[component]
pub fn AppShell(
    nav: Vec<NavGroup>,
    #[prop(into)] scope: String,
    #[prop(into)] logout: ViewFn,
    children: Children,
) -> impl IntoView {
    let user = current_user_name();
    let path = leptos_router::hooks::use_location()
        .pathname
        .get_untracked();
    let nav = mark_active(nav, &path);
    let user_menu = move || view! { <UserMenu user=user.clone() logout=logout.run() /> }.into_any();
    let desktop = view! {
        <ShellSidenavContent groups=nav.clone() scope=scope.clone() user_menu=user_menu() />
    };
    // Il contenuto dello Sheet si costruisce dentro lo Sheet, che ne
    // fornisce il contesto (`data-sheet-close` sulle voci).
    let mobile_nav = nav.clone();
    let hydrated = crate::pages::manage::use_hydrated();
    view! {
        <div class="bg-background">
            <SidenavWrapper class="min-h-svh">
                <Sidenav data_collapsible=SidenavCollapsible::Icon variant=SidenavVariant::Sidenav>
                    {desktop}
                </Sidenav>
                <SidenavInset class="min-w-0">
                    <header class="flex h-12 shrink-0 items-center gap-2 border-b px-3 md:px-4">
                        <div class="hidden md:flex">
                            <SidenavTrigger>
                                <PanelLeft />
                                <span class="sr-only">"Mostra o riduci la barra laterale"</span>
                            </SidenavTrigger>
                        </div>
                        <Sheet class="md:hidden">
                            <SheetTrigger class="size-7" variant=ButtonVariant::Ghost size=ButtonSize::Icon>
                                <PanelLeft class="size-4" />
                                <span class="sr-only">"Apri la navigazione"</span>
                            </SheetTrigger>
                            <SheetContent
                                direction=SheetDirection::Left
                                class="w-[18rem] bg-sidenav p-0 text-sidenav-foreground"
                                show_close_button=false
                            >
                                <div class="flex h-full flex-col">
                                    <ShellSidenavContent
                                        groups=mobile_nav
                                        scope=scope
                                        user_menu=user_menu()
                                    />
                                </div>
                            </SheetContent>
                        </Sheet>
                        <Separator orientation=SeparatorOrientation::Vertical class="mr-2 h-4" />
                        <ShellBreadcrumb groups=nav path=path />
                    </header>
                    <main class="w-full min-w-0 flex-1 p-3 md:p-4">{children()}</main>
                </SidenavInset>
            </SidenavWrapper>
            // Toast di Sonner (rust-ui): il caricatore, che scarica sonner.js
            // quando serve (vedi `Toast`), e il contenitore, una volta per
            // pagina. Il contenitore si monta dopo l'idratazione: sonner.js vi
            // aggiunge i toast fuori da Leptos, e un toast arrivato prima
            // farebbe fallire l'idratazione (albero diverso da quello del server).
            <script src="/app_components/lazy_load_sonner.js"></script>
            // Composizione di `SonnerToaster` con la larghezza adattata agli
            // schermi stretti (il registro e sonner.css la fissano a 400 px;
            // `!` perché sonner.css sta fuori dai layer di Tailwind). L'elenco
            // è `fixed` a 0,75rem dal bordo destro: largo lo schermo meno i
            // due margini.
            {move || {
                hydrated
                    .get()
                    .then(|| {
                        view! {
                            <SonnerContainer class="right-6 bottom-6" position=SonnerPosition::BottomRight>
                                <SonnerList position=SonnerPosition::BottomRight class="w-[calc(100vw-1.5rem)]! sm:w-[400px]!">
                                    ""
                                </SonnerList>
                            </SonnerContainer>
                        }
                    })
            }}
        </div>
    }
}
