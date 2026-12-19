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
    DropdownMenuItem, DropdownMenuLabel, DropdownMenuPosition, DropdownMenuRadioGroup,
    DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger,
};
use crate::components::ui::separator::{Separator, SeparatorOrientation};
use crate::components::ui::sheet::{
    Sheet, SheetContent, SheetContext, SheetDirection, SheetTrigger,
};
use crate::components::ui::sidenav::{
    Sidenav, SidenavCollapsible, SidenavContent, SidenavFooter, SidenavGroup, SidenavGroupContent,
    SidenavGroupLabel, SidenavHeader, SidenavInset, SidenavLink, SidenavMenu, SidenavMenuItem,
    SidenavTrigger, SidenavVariant, SidenavWrapper,
};
use crate::components::ui::sonner::{SonnerContainer, SonnerList, SonnerPosition};
use crate::pages::manage::Toast;
use crate::server::{
    AccessLevel, CdrViewSettings, CurrentUser, ManageError, PathViewChoice, Permissions,
    cdr_clear_view, cdr_set_view, cdr_view_settings,
};
use crate::theme_toggle::{THEME_TOGGLE_SCRIPT, ThemeScript};
use icons::{
    ArrowLeft, AudioLines, BellRing, Blocks, BookUser, Building2, CalendarClock, ChartNoAxesGantt,
    ChevronsUpDown, DatabaseBackup, FileCheck, FileCode, FileCog, HardDriveDownload, Headset,
    History, KeyRound, LayoutDashboard, ListOrdered, LockKeyhole, Megaphone, Mic, Moon, Network,
    PanelLeft, Phone, PhoneCall, PhoneIncoming, PhoneOutgoing, Presentation, Server, Settings,
    ShieldAlert, ShieldCheck, ShieldUser, Signpost, Smartphone, SquareParking, Sun,
    Table as TableIcon, UserRound, Users, Vault, Voicemail, Workflow, Zap,
};
use leptos::prelude::*;

/// Nome del prodotto, mostrato in ogni pagina.
pub const PRODUCT_NAME: &str = "Yggdrasil PBX";

/// Logo di Yggdrasil servito dal binario (`assets/brand/yggdrasil.svg`):
/// icona della scheda del browser e maschera di [`BrandMark`].
pub const BRAND_LOGO_PATH: &str = "/brand/yggdrasil.svg";

/// Marchio: il logo come maschera CSS su uno sfondo `bg-sidenav-primary`
/// (`--sidebar-primary` del tema, più chiaro del primario nel tema scuro,
/// dove `bg-primary` si leggeva appena), senza copiare i tracciati nella
/// pagina. `class` dà la dimensione (per esempio `size-8`).
#[component]
pub fn BrandMark(#[prop(into)] class: String) -> impl IntoView {
    let mask = format!("url({BRAND_LOGO_PATH}) center / contain no-repeat");
    view! {
        <span
            data-name="BrandMark"
            aria-hidden="true"
            class=format!("inline-block shrink-0 bg-sidenav-primary {class}")
            style=format!("mask: {mask}; -webkit-mask: {mask};")
        ></span>
    }
}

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
        <link rel="icon" type="image/svg+xml" href=BRAND_LOGO_PATH />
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
    Recordings,
    Extensions,
    /// Telefoni fisici e provisioning del tenant.
    Phones,
    /// Rubrica condivisa del tenant.
    Contacts,
    Queues,
    Sounds,
    Ivr,
    RingGroups,
    Parking,
    Paging,
    Voicemail,
    Conferences,
    Trunks,
    OutboundRoutes,
    InboundRoutes,
    Schedules,
    Classes,
    Settings,
    IpTrunks,
    /// Sicurezza della piattaforma (reti, blocchi, eventi, controllo).
    Security,
    /// Backup della piattaforma.
    Backup,
    /// Provisioning dei telefoni della piattaforma.
    Provisioning,
    /// Libreria dei firmware dei telefoni.
    Firmware,
    /// SIP cifrato (TLS e SRTP) della piattaforma.
    SipTls,
    /// «Il mio telefono», la Web CTI dell'utente (gruppo «Personale»).
    MyPhone,
    /// I contatti personali dell'utente (gruppo «Personale»).
    PersonalContacts,
    /// I token personali dell'utente (gruppo «Personale»).
    MyTokens,
    /// Utenti del tenant (gruppo «Utenti e ruoli»).
    Users,
    /// Ruoli del tenant (gruppo «Utenti e ruoli»).
    Roles,
    /// Token personali degli utenti del tenant (gruppo «Utenti e ruoli»).
    PersonalTokens,
    /// Applicazioni del tenant e loro token (gruppo «Utenti e ruoli»).
    Applications,
    /// Portafoglio credenziali (gruppo «Automazioni»).
    Vault,
    /// Attuatori (gruppo «Automazioni»).
    Actuators,
    /// Instradamenti dinamici (gruppo «Automazioni»).
    DynamicRoutes,
    /// Script (gruppo «Automazioni»).
    Scripts,
    /// Tenant della piattaforma e i loro utenti.
    Tenants,
    /// Approvazioni degli script dei tenant (piattaforma).
    ScriptApprovals,
}

impl NavIcon {
    /// Il gruppo della sidebar della voce con questa icona.
    pub fn group(self) -> &'static str {
        match self {
            Self::Dashboard | Self::ActiveCalls | Self::CallLog | Self::Recordings => "Panoramica",
            Self::Extensions
            | Self::Phones
            | Self::Contacts
            | Self::Queues
            | Self::Sounds
            | Self::Ivr
            | Self::RingGroups
            | Self::Parking
            | Self::Paging
            | Self::Voicemail
            | Self::Conferences
            | Self::Trunks
            | Self::OutboundRoutes
            | Self::InboundRoutes
            | Self::Schedules
            | Self::Classes => "Telefonia",
            Self::Settings => "Sistema",
            Self::IpTrunks
            | Self::Security
            | Self::Backup
            | Self::Provisioning
            | Self::Firmware
            | Self::SipTls
            | Self::Tenants
            | Self::ScriptApprovals => "Piattaforma",
            Self::MyPhone | Self::PersonalContacts | Self::MyTokens => {
                crate::personal_contacts::NAV_GROUP
            }
            Self::Users | Self::Roles | Self::PersonalTokens | Self::Applications => {
                crate::users::NAV_GROUP
            }
            Self::Vault | Self::Actuators | Self::DynamicRoutes | Self::Scripts => {
                crate::vault::NAV_GROUP
            }
        }
    }

    /// L'icona come vista.
    pub fn view(self) -> AnyView {
        match self {
            Self::Dashboard => view! { <LayoutDashboard /> }.into_any(),
            Self::ActiveCalls => view! { <PhoneCall /> }.into_any(),
            Self::CallLog => view! { <History /> }.into_any(),
            Self::Recordings => view! { <Mic /> }.into_any(),
            Self::Extensions => view! { <Phone /> }.into_any(),
            Self::Phones => view! { <Smartphone /> }.into_any(),
            Self::Contacts => view! { <BookUser /> }.into_any(),
            Self::Queues => view! { <ListOrdered /> }.into_any(),
            Self::Sounds => view! { <AudioLines /> }.into_any(),
            Self::Ivr => view! { <Workflow /> }.into_any(),
            Self::RingGroups => view! { <BellRing /> }.into_any(),
            Self::Parking => view! { <SquareParking /> }.into_any(),
            Self::Paging => view! { <Megaphone /> }.into_any(),
            Self::Voicemail => view! { <Voicemail /> }.into_any(),
            Self::Conferences => view! { <Presentation /> }.into_any(),
            Self::Trunks => view! { <Network /> }.into_any(),
            Self::OutboundRoutes => view! { <PhoneOutgoing /> }.into_any(),
            Self::InboundRoutes => view! { <PhoneIncoming /> }.into_any(),
            Self::Schedules => view! { <CalendarClock /> }.into_any(),
            Self::Classes => view! { <ShieldCheck /> }.into_any(),
            Self::Settings => view! { <Settings /> }.into_any(),
            Self::IpTrunks => view! { <Server /> }.into_any(),
            Self::Security => view! { <ShieldAlert /> }.into_any(),
            Self::Backup => view! { <DatabaseBackup /> }.into_any(),
            Self::Provisioning => view! { <FileCog /> }.into_any(),
            Self::Firmware => view! { <HardDriveDownload /> }.into_any(),
            Self::SipTls => view! { <LockKeyhole /> }.into_any(),
            Self::MyPhone => view! { <Headset /> }.into_any(),
            Self::PersonalContacts => view! { <UserRound /> }.into_any(),
            Self::MyTokens | Self::PersonalTokens => view! { <KeyRound /> }.into_any(),
            Self::Users => view! { <Users /> }.into_any(),
            Self::Roles => view! { <ShieldUser /> }.into_any(),
            Self::Applications => view! { <Blocks /> }.into_any(),
            Self::Vault => view! { <Vault /> }.into_any(),
            Self::Actuators => view! { <Zap /> }.into_any(),
            Self::DynamicRoutes => view! { <Signpost /> }.into_any(),
            Self::Scripts => view! { <FileCode /> }.into_any(),
            Self::Tenants => view! { <Building2 /> }.into_any(),
            Self::ScriptApprovals => view! { <FileCheck /> }.into_any(),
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
    let entries: [(&str, &'static str, NavIcon, AccessLevel, AccessLevel); 21] = [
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
            "admin/phones",
            "Telefoni",
            NavIcon::Phones,
            permissions.phones,
            AccessLevel::Elenco,
        ),
        (
            "admin/contacts",
            "Rubrica",
            NavIcon::Contacts,
            permissions.contacts,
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
            "admin/sounds",
            "Audio",
            NavIcon::Sounds,
            permissions.sounds,
            AccessLevel::Elenco,
        ),
        (
            "admin/ivrs",
            "IVR",
            NavIcon::Ivr,
            permissions.ivr,
            AccessLevel::Elenco,
        ),
        (
            "admin/ring-groups",
            "Ring group",
            NavIcon::RingGroups,
            permissions.ring_groups,
            AccessLevel::Elenco,
        ),
        (
            "admin/parking",
            "Parcheggio",
            NavIcon::Parking,
            permissions.parking,
            AccessLevel::Elenco,
        ),
        (
            "admin/paging",
            "Paging",
            NavIcon::Paging,
            permissions.paging,
            AccessLevel::Elenco,
        ),
        (
            "admin/voicemail",
            "Caselle vocali",
            NavIcon::Voicemail,
            permissions.voicemail,
            AccessLevel::Elenco,
        ),
        (
            "admin/conferences",
            "Conferenze",
            NavIcon::Conferences,
            permissions.conferences,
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
            "admin/schedules",
            "Orari",
            NavIcon::Schedules,
            permissions.routes,
            AccessLevel::Elenco,
        ),
        (
            "admin/classes",
            "Classi di servizio",
            NavIcon::Classes,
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
            "admin/recordings",
            "Registrazioni",
            NavIcon::Recordings,
            permissions.call_recordings,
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

/// La voce del gruppo «Personale»: la pagina dei contatti personali, aperta
/// a ogni sessione del tenant (accesso `TenantSelf`, nessun permesso).
fn personal_nav_item(tenant: &str) -> NavItem {
    NavItem::new(
        format!("/{tenant}/admin/me/contacts"),
        crate::personal_contacts::PAGE_TITLE,
        NavIcon::PersonalContacts,
    )
}

/// La voce «Il mio telefono» in cima al gruppo «Personale»: la Web CTI
/// dell'utente, solo con `WebCti: Scrittura` (lo stesso permesso della
/// pagina in `UI_PAGES`).
fn my_phone_nav_item(tenant: &str, permissions: &Permissions) -> Option<NavItem> {
    (permissions.web_cti >= AccessLevel::Scrittura).then(|| {
        NavItem::new(
            format!("/{tenant}/admin/me/phone"),
            crate::cti::PAGE_TITLE,
            NavIcon::MyPhone,
        )
    })
}

/// La voce «I miei token» del gruppo «Personale»: i token personali
/// dell'utente, aperti a ogni sessione del tenant (accesso `TenantSelf`).
fn my_tokens_nav_item(tenant: &str) -> NavItem {
    NavItem::new(
        format!("/{tenant}/admin/me/tokens"),
        crate::personal_tokens::PAGE_TITLE_MINE,
        NavIcon::MyTokens,
    )
}

/// Il gruppo «Utenti e ruoli» (Fase 4): utenti, ruoli e token personali con
/// `Users: Elenco`, applicazioni con `Applications: Elenco` (gli stessi permessi delle
/// pagine). Senza voci non compare.
fn users_nav_group(tenant: &str, permissions: &Permissions) -> Option<NavGroup> {
    let mut items = Vec::new();
    if permissions.users >= AccessLevel::Elenco {
        items.push(NavItem::new(
            format!("/{tenant}/admin/users"),
            crate::users::USERS_TITLE,
            NavIcon::Users,
        ));
        items.push(NavItem::new(
            format!("/{tenant}/admin/roles"),
            crate::users::ROLES_TITLE,
            NavIcon::Roles,
        ));
        items.push(NavItem::new(
            format!("/{tenant}/admin/personal-tokens"),
            crate::personal_tokens::PAGE_TITLE_ADMIN,
            NavIcon::PersonalTokens,
        ));
    }
    if permissions.applications >= AccessLevel::Elenco {
        items.push(NavItem::new(
            format!("/{tenant}/admin/applications"),
            crate::applications::TITLE,
            NavIcon::Applications,
        ));
    }
    (!items.is_empty()).then_some(NavGroup {
        label: crate::users::NAV_GROUP,
        items,
    })
}

/// Il gruppo «Automazioni» (Fase 5): «Credenziali» con `Vault: Elenco`,
/// «Attuatori» con `Actuators: Elenco`, «Instradamenti dinamici» con
/// `DynamicRoutes: Elenco` e «Script» con `Scripts: Elenco` (gli stessi
/// permessi delle pagine). Senza voci
/// non compare; la TUI non ha i gruppi, quindi [`tenant_nav`] non cambia.
fn automations_nav_group(tenant: &str, permissions: &Permissions) -> Option<NavGroup> {
    let mut items = Vec::new();
    if permissions.vault >= AccessLevel::Elenco {
        items.push(NavItem::new(
            format!("/{tenant}/admin/vault"),
            crate::vault::TITLE,
            NavIcon::Vault,
        ));
    }
    if permissions.actuators >= AccessLevel::Elenco {
        items.push(NavItem::new(
            format!("/{tenant}/admin/actuators"),
            crate::actuators::TITLE,
            NavIcon::Actuators,
        ));
    }
    if permissions.dynamic_routes >= AccessLevel::Elenco {
        items.push(NavItem::new(
            format!("/{tenant}/admin/dynamic-routes"),
            crate::dynamic_routes::TITLE,
            NavIcon::DynamicRoutes,
        ));
    }
    if permissions.scripts >= AccessLevel::Elenco {
        items.push(NavItem::new(
            format!("/{tenant}/admin/scripts"),
            crate::scripts::TITLE,
            NavIcon::Scripts,
        ));
    }
    (!items.is_empty()).then_some(NavGroup {
        label: crate::vault::NAV_GROUP,
        items,
    })
}

/// Le voci di [`tenant_nav`] (stessi permessi) nei gruppi della sidebar
/// web: Panoramica, Telefonia, Sistema, poi «Automazioni» con `Vault:
/// Elenco` o `Actuators: Elenco` e «Utenti e ruoli» con
/// `Users: Elenco` o `Applications: Elenco`. Un gruppo senza voci non compare. In fondo il gruppo
/// «Personale» con «I miei contatti» e «I miei token», per ogni sessione del tenant (la TUI non lo ha: [`tenant_nav`] non cambia),
/// preceduti da «Il mio telefono» con `WebCti: Scrittura`.
pub fn tenant_nav_groups(tenant: &str, permissions: &Permissions) -> Vec<NavGroup> {
    let items = tenant_nav(tenant, permissions);
    let mut groups: Vec<NavGroup> = TENANT_GROUPS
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
        .collect();
    groups.extend(automations_nav_group(tenant, permissions));
    groups.extend(users_nav_group(tenant, permissions));
    groups.push(NavGroup {
        label: crate::personal_contacts::NAV_GROUP,
        items: my_phone_nav_item(tenant, permissions)
            .into_iter()
            .chain([personal_nav_item(tenant), my_tokens_nav_item(tenant)])
            .collect(),
    });
    groups
}

/// Voci della piattaforma, in un solo gruppo (la sessione di piattaforma le
/// apre tutte).
pub fn platform_nav() -> Vec<NavGroup> {
    vec![NavGroup {
        label: "Piattaforma",
        items: vec![
            NavItem::new("/platform/".to_string(), "Dashboard", NavIcon::Dashboard),
            NavItem::new(
                "/platform/admin/tenants".to_string(),
                crate::users::PLATFORM_TENANTS_TITLE,
                NavIcon::Tenants,
            ),
            NavItem::new(
                "/platform/admin/trunks".to_string(),
                "Trunk IP",
                NavIcon::IpTrunks,
            ),
            NavItem::new(
                crate::platform_scripts::PATH.to_string(),
                crate::platform_scripts::TITLE,
                NavIcon::ScriptApprovals,
            ),
            NavItem::new(
                "/platform/admin/calls".to_string(),
                "Chiamate attive",
                NavIcon::ActiveCalls,
            ),
            NavItem::new(
                "/platform/admin/security".to_string(),
                "Sicurezza",
                NavIcon::Security,
            ),
            NavItem::new(
                "/platform/admin/backup".to_string(),
                "Backup",
                NavIcon::Backup,
            ),
            NavItem::new(
                "/platform/admin/provisioning".to_string(),
                "Provisioning",
                NavIcon::Provisioning,
            ),
            NavItem::new(
                "/platform/admin/firmware".to_string(),
                "Firmware",
                NavIcon::Firmware,
            ),
            NavItem::new(
                "/platform/admin/sip-tls".to_string(),
                crate::security::SIP_TLS_TITLE,
                NavIcon::SipTls,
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

/// Briciola delle pagine raggiunte fuori dalla navigazione (il cambio
/// password `/{tenant}/password`, dal menu utente).
fn outside_nav_crumb(path: &str) -> Option<&'static str> {
    path.ends_with("/password")
        .then_some(crate::users::PASSWORD_TITLE)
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
    // Pagine fuori dalla navigazione (cambio password, dal menu utente).
    let outside = items
        .is_none()
        .then(|| outside_nav_crumb(&path))
        .flatten()
        .map(|label| {
            view! {
                <BreadcrumbItem>
                    <BreadcrumbPage>{label}</BreadcrumbPage>
                </BreadcrumbItem>
            }
        });
    view! {
        <Breadcrumb attr:aria-label="Percorso">
            <BreadcrumbList>{items}{outside}</BreadcrumbList>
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
                <BrandMark class="size-8" />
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

// --- Vista del percorso del registro chiamate -------------------------------

/// Scelta della vista del percorso nel menu utente: seguire il default del
/// tenant o una vista per sé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserPathView {
    Tenant,
    Timeline,
    Table,
}

impl UserPathView {
    /// La voce attiva per le impostazioni lette dal server.
    pub fn from_settings(settings: CdrViewSettings) -> Self {
        match settings.user_choice {
            None => Self::Tenant,
            Some(PathViewChoice::Timeline) => Self::Timeline,
            Some(PathViewChoice::Table) => Self::Table,
        }
    }
}

/// Un salvataggio alla volta della vista del percorso: i clic rapidi del
/// menu non spediscono richieste concorrenti (potrebbero arrivare, e
/// applicarsi al server, in ordine inverso). Mentre una richiesta è in
/// corso l'ultima scelta resta in coda e parte alla risposta.
#[derive(Debug, Default)]
struct SaveGate {
    busy: bool,
    queued: Option<UserPathView>,
}

impl SaveGate {
    /// `Some(view)` se va spedita ora; `None` se un salvataggio è in corso
    /// (la scelta va in coda, sostituendo quella in coda).
    fn request(&mut self, view: UserPathView) -> Option<UserPathView> {
        if self.busy {
            self.queued = Some(view);
            None
        } else {
            self.busy = true;
            Some(view)
        }
    }

    /// Alla risposta: la scelta in coda da spedire dopo (diversa da
    /// `saved`, l'ultima nota al server), oppure `None` e il gate si libera.
    fn finish(&mut self, saved: Option<UserPathView>) -> Option<UserPathView> {
        match self.queued.take() {
            Some(next) if Some(next) != saved => Some(next),
            _ => {
                self.busy = false;
                None
            }
        }
    }
}

#[cfg(test)]
mod save_gate_tests {
    use super::{SaveGate, UserPathView};

    #[test]
    fn first_request_goes_out_then_only_the_last_click_is_queued() {
        let mut gate = SaveGate::default();
        assert_eq!(gate.request(UserPathView::Table), Some(UserPathView::Table));
        assert_eq!(gate.request(UserPathView::Timeline), None);
        assert_eq!(gate.request(UserPathView::Tenant), None);
        // Risposta della prima: parte solo l'ultima scelta.
        assert_eq!(
            gate.finish(Some(UserPathView::Table)),
            Some(UserPathView::Tenant)
        );
        // Risposta dell'ultima: niente in coda, il gate si libera.
        assert_eq!(gate.finish(Some(UserPathView::Tenant)), None);
        assert_eq!(gate.request(UserPathView::Table), Some(UserPathView::Table));
    }

    #[test]
    fn queued_choice_equal_to_the_saved_one_is_not_sent() {
        let mut gate = SaveGate::default();
        assert_eq!(gate.request(UserPathView::Table), Some(UserPathView::Table));
        assert_eq!(gate.request(UserPathView::Timeline), None);
        assert_eq!(gate.request(UserPathView::Table), None);
        assert_eq!(gate.finish(Some(UserPathView::Table)), None);
    }
}

/// Stato della scelta della vista, uno per pagina: le due copie del menu
/// utente (sidebar e Sheet) lo condividono, così una scelta fatta in una si
/// vede anche nell'altra e si salva una volta sola.
///
/// `selected` è la scelta corrente (`None` finché `cdr_view_settings` non
/// risponde). Ogni copia del menu ha il suo segnale per il
/// `DropdownMenuRadioGroup`, creato con il valore letto dal server (nessun
/// segnale si scrive durante il rendering) e allineato a `selected` da due
/// effetti (solo nel browser): il clic in una copia aggiorna `selected` e
/// salva (`cdr_clear_view` per "Predefinita del tenant", `cdr_set_view`
/// altrimenti), l'altra copia segue. Se il salvataggio fallisce la scelta
/// torna all'ultima salvata.
#[derive(Clone, Copy)]
pub struct PathViewMenuState {
    settings: Resource<Result<CdrViewSettings, ManageError>>,
    selected: RwSignal<Option<UserPathView>>,
    saved: StoredValue<Option<UserPathView>>,
    save: Action<UserPathView, Result<(), ManageError>>,
    gate: StoredValue<SaveGate>,
}

impl PathViewMenuState {
    pub fn new(tenant: String) -> Self {
        let settings = {
            let tenant = tenant.clone();
            Resource::new(|| (), move |_| cdr_view_settings(tenant.clone()))
        };
        let selected: RwSignal<Option<UserPathView>> = RwSignal::new(None);
        // L'ultima scelta che il server conosce.
        let saved: StoredValue<Option<UserPathView>> = StoredValue::new(None);
        let gate: StoredValue<SaveGate> = StoredValue::new(SaveGate::default());
        // Una richiesta alla volta (vedi `SaveGate`): se alla risposta c'è
        // una scelta in coda, parte subito e il risultato mostrato è quello
        // dell'ultima.
        let save = Action::new(move |view: &UserPathView| {
            let mut view = *view;
            let tenant = tenant.clone();
            async move {
                loop {
                    let result = match view {
                        UserPathView::Tenant => cdr_clear_view(tenant.clone()).await,
                        UserPathView::Timeline => {
                            cdr_set_view(tenant.clone(), PathViewChoice::Timeline).await
                        }
                        UserPathView::Table => {
                            cdr_set_view(tenant.clone(), PathViewChoice::Table).await
                        }
                    };
                    if result.is_ok() {
                        saved.set_value(Some(view));
                    }
                    let next = gate
                        .try_update_value(|gate| gate.finish(saved.get_value()))
                        .flatten();
                    match next {
                        Some(next) => view = next,
                        None => {
                            if result.is_err() && selected.get_untracked() != saved.get_value() {
                                selected.set(saved.get_value());
                            }
                            return result;
                        }
                    }
                }
            }
        });
        Self {
            settings,
            selected,
            saved,
            save,
            gate,
        }
    }

    /// Rilegge le impostazioni dal server (dopo che l'amministratore cambia il
    /// default del tenant): l'etichetta "Predefinita del tenant" e la vista
    /// effettiva si aggiornano senza ricaricare la pagina.
    pub fn refresh(self) {
        self.settings.refetch();
    }

    /// Spedisce il salvataggio di `view` se nessun altro è in corso, altrimenti
    /// lo mette in coda.
    fn request_save(self, view: UserPathView) {
        if let Some(view) = self
            .gate
            .try_update_value(|gate| gate.request(view))
            .flatten()
        {
            self.save.dispatch(view);
        }
    }

    /// Vista effettiva secondo il menu: `None` finché il menu non ha letto
    /// la scelta (la pagina usa allora la vista calcolata dal server), poi la
    /// scelta corrente, con "Predefinita del tenant" risolta nel default del
    /// tenant. Cambia appena l'utente sceglie (torna indietro se il
    /// salvataggio fallisce), così il registro aperto segue senza ricaricare.
    pub fn effective(self) -> Signal<Option<PathViewChoice>> {
        Signal::derive(move || match self.selected.get()? {
            UserPathView::Timeline => Some(PathViewChoice::Timeline),
            UserPathView::Table => Some(PathViewChoice::Table),
            UserPathView::Tenant => self
                .settings
                .get()
                .and_then(Result::ok)
                .map(|settings| settings.tenant_default),
        })
    }

    /// Allinea il segnale `local` di una copia del menu a `selected`: un
    /// cambio fatto dall'utente in questa copia diventa la scelta (e si
    /// salva), un cambio di `selected` (dall'altra copia o da un errore)
    /// arriva qui. Gli effetti girano solo nel browser.
    ///
    /// Invariante: il primo giro del primo effetto non salva mai. `selected`
    /// parte da `None` e diventa `Some` solo qui, al primo giro, con il
    /// valore che `local` ha ricevuto dal server (o dalla scelta già fatta in
    /// questa pagina); da lì in poi si salva solo un valore diverso da
    /// `selected`, cioè un clic dell'utente. Senza la guardia
    /// `current.is_none()` ogni caricamento della pagina (e ogni copia del
    /// menu) manderebbe al server un salvataggio della scelta appena letta.
    /// Non scrivere `selected` altrove prima di questo effetto.
    fn bind(self, local: RwSignal<Option<UserPathView>>) {
        Effect::new(move |_| {
            let value = local.get();
            let current = self.selected.get_untracked();
            if current.is_none() {
                // Il primo valore arriva dal server: niente da salvare
                // (vedi l'invariante sopra).
                self.saved.set_value(value);
                self.selected.set(value);
            } else if value != current {
                self.selected.set(value);
                if let Some(view) = value {
                    self.request_save(view);
                }
            }
        });
        Effect::new(move |_| {
            let value = self.selected.get();
            if value.is_some() && value != local.get_untracked() {
                local.set(value);
            }
        });
    }
}

/// Voci della vista del percorso (`DropdownMenuRadioGroup` del registro):
/// "Predefinita del tenant" (con la vista del tenant sotto), "Linea del
/// tempo", "Tabella"; la voce di `choice` è segnata. Il clic cambia
/// `choice` e chiude il menu.
#[component]
pub fn PathViewItems(
    choice: RwSignal<Option<UserPathView>>,
    tenant_default: PathViewChoice,
) -> impl IntoView {
    view! {
        <DropdownMenuRadioGroup value=choice>
            <DropdownMenuRadioItem value=Some(UserPathView::Tenant)>
                <Users class="text-muted-foreground" />
                <span class="flex min-w-0 flex-col">
                    <span>"Predefinita del tenant"</span>
                    <span class="text-xs text-muted-foreground">{tenant_default.label()}</span>
                </span>
            </DropdownMenuRadioItem>
            <DropdownMenuRadioItem value=Some(UserPathView::Timeline)>
                <ChartNoAxesGantt class="text-muted-foreground" />
                <span>{PathViewChoice::Timeline.label()}</span>
            </DropdownMenuRadioItem>
            <DropdownMenuRadioItem value=Some(UserPathView::Table)>
                <TableIcon class="text-muted-foreground" />
                <span>{PathViewChoice::Table.label()}</span>
            </DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
    }
}

/// Sezione del menu utente con la vista del percorso: le voci compaiono
/// quando il server ha risposto, con il segnale di questa copia del menu
/// legato allo stato condiviso ([`PathViewMenuState::bind`]).
#[component]
fn PathViewMenu(state: PathViewMenuState) -> impl IntoView {
    view! {
        <DropdownMenuSeparator class="my-1" />
        <DropdownMenuLabel class="text-xs font-normal text-muted-foreground">
            "Vista del percorso"
        </DropdownMenuLabel>
        <Transition fallback=|| ()>
            {move || {
                state
                    .settings
                    .get()
                    .map(|outcome| match outcome {
                        Ok(settings) => {
                            // La scelta già fatta in questa pagina, altrimenti
                            // quella letta dal server.
                            let initial = state
                                .selected
                                .get_untracked()
                                .unwrap_or(UserPathView::from_settings(settings));
                            let local = RwSignal::new(Some(initial));
                            state.bind(local);
                            view! { <PathViewItems choice=local tenant_default=settings.tenant_default /> }
                                .into_any()
                        }
                        Err(_) => {
                            view! {
                                <p class="px-2 py-1.5 text-xs text-muted-foreground">"Non disponibile"</p>
                            }
                                .into_any()
                        }
                    })
            }}
        </Transition>
    }
}

/// Toast dell'esito del salvataggio della vista (uno per pagina, fuori dai
/// menu): un toast nuovo per ogni risposta del server.
#[component]
fn PathViewToast(state: PathViewMenuState) -> impl IntoView {
    move || {
        state.save.value().get().map(|outcome| {
            let message = match outcome {
                Ok(()) => "Vista del percorso salvata.".to_string(),
                Err(error) => error.sanitized().message,
            };
            view! { <Toast message=message /> }
        })
    }
}

/// Menu utente del piede della sidebar (dalla demo `demo_dropdown_menu_user`
/// del blocco): avatar con l'iniziale e nome, cambio del tema, vista del
/// percorso del registro chiamate (se `path_view`), "Esci" con il form di
/// logout `logout`. Il contenuto resta nell'HTML del server (niente
/// `Portal`) e si apre sopra il trigger.
#[component]
fn UserMenu(
    user: Option<String>,
    logout: AnyView,
    path_view: Option<PathViewMenuState>,
    password_href: Option<String>,
    /// Nell'intestazione di [`PhoneShell`]: allineato a destra, si apre
    /// verso il basso, senza i colori della sidebar.
    #[prop(optional)]
    in_header: bool,
) -> impl IntoView {
    let name = user.unwrap_or_default();
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let label = name.clone();
    view! {
        <DropdownMenu align=if in_header { DropdownMenuAlign::End } else { DropdownMenuAlign::Start }>
            <DropdownMenuTrigger class=if in_header {
                "flex h-10 justify-between gap-2 border-0 bg-transparent px-2 hover:bg-accent hover:text-accent-foreground"
            } else {
                "flex h-12 w-full justify-between gap-2 border-0 bg-transparent px-2 hover:bg-sidenav-accent hover:text-sidenav-accent-foreground group-data-[collapsible=Icon]:size-8 group-data-[collapsible=Icon]:p-0"
            }>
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
            // Chiuso non occupa spazio: nello Sheet (il cui `translate` fa da
            // riferimento al `fixed` del menu) allungava lo Sheet sotto il
            // trigger, e senza animazione d'apertura lo script del registro
            // misura l'altezza vera (con `scale-95` il menu copriva il trigger).
            <DropdownMenuContent
                class="w-56 data-[state=closed]:hidden"
                position=if in_header { DropdownMenuPosition::Bottom } else { DropdownMenuPosition::Top }
            >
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
                {path_view.map(|state| view! { <PathViewMenu state=state /> })}
                // Profilo: il cambio della propria password (pagine del tenant).
                {password_href
                    .map(|href| {
                        view! {
                            <DropdownMenuGroup>
                                <DropdownMenuItem>
                                    <DropdownMenuAction href=href attr:rel="external">
                                        <KeyRound />
                                        <span>{crate::users::CHANGE_PASSWORD}</span>
                                    </DropdownMenuAction>
                                </DropdownMenuItem>
                            </DropdownMenuGroup>
                        }
                    })}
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
/// `path_view`: la scelta della vista del percorso nel menu utente (pagine
/// del tenant, con `Cdr: Lettura`), condivisa dalle due copie.
///
/// I collegamenti sono `rel="external"`: la navigazione ricarica la pagina
/// dal server, così ogni pagina protetta passa sempre dalla guardia.
#[component]
pub fn AppShell(
    nav: Vec<NavGroup>,
    #[prop(into)] scope: String,
    #[prop(into)] logout: ViewFn,
    #[prop(optional_no_strip)] path_view: Option<PathViewMenuState>,
    /// Il cambio della propria password nel menu utente (pagine del tenant).
    #[prop(optional_no_strip)]
    password_href: Option<String>,
    children: Children,
) -> impl IntoView {
    let user = current_user_name();
    let path = leptos_router::hooks::use_location()
        .pathname
        .get_untracked();
    let nav = mark_active(nav, &path);
    let user_menu = move || {
        view! { <UserMenu
                user=user.clone()
                logout=logout.run()
                path_view=path_view
                password_href=password_href.clone()
            />
        }
        .into_any()
    };
    let desktop = view! {
        <ShellSidenavContent groups=nav.clone() scope=scope.clone() user_menu=user_menu() />
    };
    // Il contenuto dello Sheet si costruisce dentro lo Sheet, che ne
    // fornisce il contesto (`data-sheet-close` sulle voci).
    let mobile_nav = nav.clone();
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
            <ToastHost path_view=path_view />
        </div>
    }
}

/// Toast di sonner in fondo a ogni guscio: caricatore, toast della vista
/// del percorso e contenitore (montato dopo l'idratazione).
#[component]
fn ToastHost(path_view: Option<PathViewMenuState>) -> impl IntoView {
    let hydrated = crate::pages::manage::use_hydrated();
    view! {
        // Toast di Sonner (rust-ui): il caricatore, che scarica sonner.js
        // quando serve (vedi `Toast`), e il contenitore, una volta per
        // pagina. Il contenitore si monta dopo l'idratazione: sonner.js vi
        // aggiunge i toast fuori da Leptos, e un toast arrivato prima
        // farebbe fallire l'idratazione (albero diverso da quello del server).
        <script src="/app_components/lazy_load_sonner.js"></script>
        {path_view.map(|state| view! { <PathViewToast state=state /> })}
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
    }
}

/// La prima pagina del pannello che l'utente può aprire, diversa da «Il
/// mio telefono»: il collegamento «Pannello» di [`PhoneShell`]. `None`
/// senza altre pagine.
pub fn panel_href(tenant: &str, permissions: &Permissions) -> Option<String> {
    let phone = format!("/{tenant}/admin/me/phone");
    tenant_nav_groups(tenant, permissions)
        .into_iter()
        .flat_map(|group| group.items)
        .map(|item| item.href)
        .find(|href| *href != phone)
}

/// Guscio di «Il mio telefono»: pagina a sé senza sidebar. Intestazione
/// sottile con il collegamento «Pannello» (`panel_href`, se c'è) e il menu
/// utente; contenuto centrato.
#[component]
pub fn PhoneShell(
    panel_href: Option<String>,
    #[prop(into)] logout: ViewFn,
    password_href: Option<String>,
    children: Children,
) -> impl IntoView {
    let user = current_user_name();
    let back = panel_href.map(|href| {
        view! {
            <a
                href=href
                rel="external"
                class=crate::pages::manage::link_button_class(ButtonVariant::Ghost)
                data-name="PhonePanelLink"
            >
                <ArrowLeft />
                {crate::cti::PANEL_LINK}
            </a>
        }
    });
    view! {
        <div class="flex min-h-svh flex-col bg-background" data-name="PhoneShell">
            <header class="flex h-12 shrink-0 items-center justify-between gap-2 border-b px-3 md:px-4">
                <div class="flex min-w-0 items-center gap-2">
                    <BrandMark class="size-6" />
                    {back}
                </div>
                <UserMenu
                    user=user
                    logout=logout.run()
                    path_view=None
                    password_href=password_href
                    in_header=true
                />
            </header>
            <main class="mx-auto w-full max-w-7xl min-w-0 flex-1 p-3 md:p-4">{children()}</main>
            <ToastHost path_view=None />
        </div>
    }
}

#[cfg(test)]
mod nav_tests {
    use super::{NavIcon, tenant_nav_groups};
    use crate::server::{AccessLevel, Permissions};

    fn personal(permissions: &Permissions) -> Vec<(String, &'static str, NavIcon)> {
        tenant_nav_groups("acme", permissions)
            .into_iter()
            .find(|group| group.label == "Personale")
            .map(|group| {
                group
                    .items
                    .into_iter()
                    .map(|item| (item.href, item.label, item.icon))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// «Il mio telefono» in cima a «Personale» solo con `WebCti:
    /// Scrittura` (spec §8.1): con un livello più basso la pagina sarebbe
    /// vietata.
    #[test]
    fn personal_group_has_my_phone_first_only_with_web_cti() {
        let without = vec![
            (
                "/acme/admin/me/contacts".to_string(),
                "I miei contatti",
                NavIcon::PersonalContacts,
            ),
            (
                "/acme/admin/me/tokens".to_string(),
                "I miei token",
                NavIcon::MyTokens,
            ),
        ];
        assert_eq!(personal(&Permissions::default()), without);
        for level in [AccessLevel::Elenco, AccessLevel::Lettura] {
            let permissions = Permissions {
                web_cti: level,
                ..Permissions::default()
            };
            assert_eq!(personal(&permissions), without);
        }
        let permissions = Permissions {
            web_cti: AccessLevel::Scrittura,
            ..Permissions::default()
        };
        let mut with = vec![(
            "/acme/admin/me/phone".to_string(),
            "Il mio telefono",
            NavIcon::MyPhone,
        )];
        with.extend(without);
        assert_eq!(personal(&permissions), with);
        assert_eq!(NavIcon::MyPhone.group(), "Personale");
        // La TUI non cambia: la voce non è fra quelle senza gruppi.
        assert!(
            super::tenant_nav("acme", &Permissions::all(AccessLevel::Scrittura))
                .iter()
                .all(|item| item.icon != NavIcon::MyPhone)
        );
    }

    /// Il gruppo «Automazioni» ha «Credenziali» solo con `Vault: Elenco`; la
    /// TUI (voci piatte) non lo vede.
    #[test]
    fn automations_group_has_credentials_only_with_vault_list() {
        let group = |permissions: &Permissions| {
            tenant_nav_groups("acme", permissions)
                .into_iter()
                .find(|group| group.label == "Automazioni")
        };
        assert!(group(&Permissions::default()).is_none());
        let permissions = Permissions {
            vault: AccessLevel::Elenco,
            ..Permissions::default()
        };
        let items = group(&permissions).unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].href, "/acme/admin/vault");
        assert_eq!(items[0].label, "Credenziali");
        assert_eq!(items[0].icon.group(), "Automazioni");
        assert!(
            super::tenant_nav("acme", &Permissions::all(AccessLevel::Scrittura))
                .iter()
                .all(|item| item.icon != NavIcon::Vault)
        );
    }

    /// «Attuatori» segue «Credenziali» nel gruppo «Automazioni», con
    /// `Actuators: Elenco`.
    #[test]
    fn actuators_follow_credentials_in_the_automations_group() {
        let group = |permissions: &Permissions| {
            tenant_nav_groups("acme", permissions)
                .into_iter()
                .find(|group| group.label == "Automazioni")
        };
        let only = Permissions {
            actuators: AccessLevel::Elenco,
            ..Permissions::default()
        };
        let items = group(&only).unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].href, "/acme/admin/actuators");
        assert_eq!(items[0].label, "Attuatori");
        let both = Permissions {
            vault: AccessLevel::Elenco,
            actuators: AccessLevel::Elenco,
            ..Permissions::default()
        };
        let labels: Vec<&str> = group(&both)
            .unwrap()
            .items
            .iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(labels, ["Credenziali", "Attuatori"]);
        assert!(
            super::tenant_nav("acme", &Permissions::all(AccessLevel::Scrittura))
                .iter()
                .all(|item| item.icon != NavIcon::Actuators)
        );
    }

    /// «Instradamenti dinamici» segue «Attuatori» nel gruppo «Automazioni»,
    /// con `DynamicRoutes: Elenco`.
    #[test]
    fn dynamic_routes_follow_actuators_in_the_automations_group() {
        let group = |permissions: &Permissions| {
            tenant_nav_groups("acme", permissions)
                .into_iter()
                .find(|group| group.label == "Automazioni")
        };
        let only = Permissions {
            dynamic_routes: AccessLevel::Elenco,
            ..Permissions::default()
        };
        let items = group(&only).unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].href, "/acme/admin/dynamic-routes");
        assert_eq!(items[0].label, "Instradamenti dinamici");
        let labels: Vec<&str> = group(&Permissions::all(AccessLevel::Elenco))
            .unwrap()
            .items
            .iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(
            labels,
            [
                "Credenziali",
                "Attuatori",
                "Instradamenti dinamici",
                "Script"
            ]
        );
        assert!(
            super::tenant_nav("acme", &Permissions::all(AccessLevel::Scrittura))
                .iter()
                .all(|item| item.icon != NavIcon::DynamicRoutes)
        );
    }

    /// «Pannello» della pagina del telefono: la prima voce diversa dalla
    /// pagina stessa.
    #[test]
    fn panel_href_skips_my_phone() {
        assert_eq!(
            super::panel_href("acme", &Permissions::all(AccessLevel::Scrittura)).as_deref(),
            Some("/acme/")
        );
        let only_phone = Permissions {
            web_cti: AccessLevel::Scrittura,
            ..Permissions::default()
        };
        assert_eq!(
            super::panel_href("acme", &only_phone).as_deref(),
            Some("/acme/admin/me/contacts")
        );
    }
}
