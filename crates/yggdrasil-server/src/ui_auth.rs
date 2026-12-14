//! Permessi espliciti della UI web e guardia delle pagine.
//!
//! Ogni pagina di [`yggdrasil_ui::App`] ha una voce in [`UI_PAGES`] e ogni
//! server function una voce in [`UI_SERVER_FNS`], con il loro accesso
//! dichiarato (kickoff §4.4: nessuna inferenza dal nome). Un test
//! (`tests/ui_routes_declared.rs`) fallisce se una pagina o una server
//! function manca, e la guardia [`ui_guard`] rifiuta a runtime ciò che non
//! trova (fail-closed).
//!
//! La valutazione del permesso è quella di `yggdrasil_acl::Authorized`
//! (ruoli effettivi, breakglass), tramite [`yggdrasil_acl::check_permission`];
//! la sessione si risolve come nel middleware [`crate::auth::authenticate_tenant_user`].

use crate::auth::{SESSION_COOKIE_NAME, tenant_principal};
use crate::platform_auth::{PLATFORM_SESSION_COOKIE_NAME, PlatformAdminId};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{FromRequestParts, MatchedPath, RawPathParams, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::SignedCookieJar;
use leptos::prelude::{RenderHtml, ServerFnError, use_context};
use mongodb::bson::doc;
use yggdrasil_acl::{
    Level, Module, PermissionDeclaration, RequiredPermission, Role, check_permission,
    effective_level,
};
use yggdrasil_auth::platform_admin::{PLATFORM_ADMINS_COLLECTION, PlatformAdmin};
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, validate_session};
use yggdrasil_auth::user::{USERS_COLLECTION, User};
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};
use yggdrasil_ui::server::AccessLevel;

/// Chi può aprire una pagina (o chiamare una server function).
#[derive(Debug, Clone, Copy)]
pub enum UiAccess {
    /// Chiunque, senza sessione (pagine di login).
    Public,
    /// Amministratore della piattaforma con sessione valida.
    PlatformSession,
    /// Utente del tenant del percorso con almeno questo permesso.
    Tenant(RequiredPermission),
    /// Utente autenticato del tenant, qualunque permesso abbia: solo per
    /// chiudere la propria sessione (logout), che non espone dati.
    TenantSession,
    /// Utente autenticato del tenant, qualunque ruolo abbia, solo sui propri
    /// dati (contatti personali): la funzione ricava il proprietario dalla
    /// sessione con [`require_tenant_self`], mai da un argomento. Distinto da
    /// `TenantSession`, che resta del solo logout.
    TenantSelf,
    /// Chiunque, ma solo in modalità setup (piattaforma non ancora
    /// inizializzata): il wizard di primo avvio. Il router della modalità
    /// normale lo rifiuta sempre (pagina → redirect a `/`, server function →
    /// 403); in modalità setup lo serve `crate::setup::setup_app`.
    SetupMode,
}

/// Pagina della UI: percorso nel formato di axum (quello di
/// `leptos_axum::generate_route_list`), accesso e nome dell'operazione.
#[derive(Debug, Clone, Copy)]
pub struct UiPage {
    pub path: &'static str,
    pub access: UiAccess,
    pub operation: &'static str,
}

/// Server function della UI: percorso completo (prefisso compreso, `/api/…`
/// o `/setup/api/…`), accesso dichiarato e nome dell'operazione.
///
/// - `PlatformSession`: la guardia verifica la sessione prima della funzione
///   (401 senza sessione); la funzione chiama comunque [`require_platform`].
/// - `Tenant(..)`, `TenantSession` e `TenantSelf`: il tenant è un argomento
///   della funzione, non un segmento del percorso, quindi la funzione stessa
///   chiama [`require_tenant`], [`require_tenant_session`] o
///   [`require_tenant_self`].
///
/// `probe_body` è un corpo `application/x-www-form-urlencoded` con argomenti
/// validi nella forma (tenant `acme` per le voci `Tenant`): la sonda di
/// `tests/ui_server_fn_access.rs` chiama ogni voce non pubblica senza cookie
/// e con un utente senza permesso, e fallisce se la funzione risponde.
#[derive(Debug, Clone, Copy)]
pub struct UiServerFn {
    pub path: &'static str,
    pub access: UiAccess,
    pub operation: &'static str,
    pub probe_body: &'static str,
}

/// Permesso della Web CTI, la pagina «Il mio telefono» (Fase 4, pezzo 11):
/// solo `Scrittura` ha effetto.
pub const WEB_CTI_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::WebCti,
    level: Level::Scrittura,
};

/// Permesso della dashboard del tenant.
pub const STATO_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Stato,
    level: Level::Lettura,
};

pub const UI_PAGES: &[UiPage] = &[
    UiPage {
        path: "/",
        access: UiAccess::Public,
        operation: "ui.root_redirect",
    },
    UiPage {
        path: "/{tenant}/",
        access: UiAccess::Tenant(STATO_LETTURA),
        operation: "ui.tenant_dashboard",
    },
    UiPage {
        path: "/{tenant}/login",
        access: UiAccess::Public,
        operation: "ui.tenant_login",
    },
    UiPage {
        path: "/platform/",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_dashboard",
    },
    UiPage {
        path: "/platform/login",
        access: UiAccess::Public,
        operation: "ui.platform_login",
    },
    UiPage {
        path: "/setup",
        access: UiAccess::SetupMode,
        operation: "ui.setup_wizard",
    },
    // Pagine di gestione: elenco `Elenco`, creazione `Scrittura`, dettaglio
    // `Lettura` (la modifica dal dettaglio la controlla la server function,
    // con `Scrittura`).
    UiPage {
        path: "/{tenant}/admin/extensions",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Extensions,
            level: Level::Elenco,
        }),
        operation: "ui.extensions_list",
    },
    UiPage {
        path: "/{tenant}/admin/extensions/new",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Extensions,
            level: Level::Scrittura,
        }),
        operation: "ui.extension_new",
    },
    UiPage {
        path: "/{tenant}/admin/extensions/{number}",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Extensions,
            level: Level::Lettura,
        }),
        operation: "ui.extension_detail",
    },
    // Audio, IVR e ring group (Fase 2, pezzo 3).
    UiPage {
        path: "/{tenant}/admin/sounds",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_ELENCO),
        operation: "ui.sounds_list",
    },
    UiPage {
        path: "/{tenant}/admin/sounds/new",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
        operation: "ui.sound_new",
    },
    UiPage {
        path: "/{tenant}/admin/sounds/{name}",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_ELENCO),
        operation: "ui.sound_detail",
    },
    UiPage {
        path: "/{tenant}/admin/ivrs",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_ELENCO),
        operation: "ui.ivrs_list",
    },
    UiPage {
        path: "/{tenant}/admin/ivrs/new",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_SCRITTURA),
        operation: "ui.ivr_new",
    },
    UiPage {
        path: "/{tenant}/admin/ivrs/{name}",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_ELENCO),
        operation: "ui.ivr_detail",
    },
    UiPage {
        path: "/{tenant}/admin/ring-groups",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_ELENCO),
        operation: "ui.ring_groups_list",
    },
    UiPage {
        path: "/{tenant}/admin/ring-groups/new",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
        operation: "ui.ring_group_new",
    },
    UiPage {
        path: "/{tenant}/admin/ring-groups/{name}",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_ELENCO),
        operation: "ui.ring_group_detail",
    },
    // Parcheggio e paging (Fase 2, pezzo 4).
    // Caselle vocali e conferenze (Fase 2, pezzo 5).
    UiPage {
        path: "/{tenant}/admin/voicemail",
        access: UiAccess::Tenant(crate::ui_voicemail::VOICEMAIL_ELENCO),
        operation: "ui.voicemail_list",
    },
    UiPage {
        path: "/{tenant}/admin/voicemail/{number}",
        access: UiAccess::Tenant(crate::ui_voicemail::VOICEMAIL_ELENCO),
        operation: "ui.voicemail_box",
    },
    UiPage {
        path: "/{tenant}/admin/conferences",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
        operation: "ui.conferences_list",
    },
    UiPage {
        path: "/{tenant}/admin/conferences/new",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
        operation: "ui.conference_new",
    },
    UiPage {
        path: "/{tenant}/admin/conferences/{number}",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
        operation: "ui.conference_detail",
    },
    UiPage {
        path: "/{tenant}/admin/parking",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_ELENCO),
        operation: "ui.parking_list",
    },
    UiPage {
        path: "/{tenant}/admin/parking/new",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_SCRITTURA),
        operation: "ui.parking_new",
    },
    UiPage {
        path: "/{tenant}/admin/parking/{name}",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_ELENCO),
        operation: "ui.parking_detail",
    },
    UiPage {
        path: "/{tenant}/admin/paging",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_ELENCO),
        operation: "ui.paging_list",
    },
    UiPage {
        path: "/{tenant}/admin/paging/new",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_SCRITTURA),
        operation: "ui.paging_new",
    },
    UiPage {
        path: "/{tenant}/admin/paging/{name}",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_ELENCO),
        operation: "ui.paging_detail",
    },
    UiPage {
        path: "/{tenant}/admin/queues",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Queues,
            level: Level::Elenco,
        }),
        operation: "ui.queues_list",
    },
    UiPage {
        path: "/{tenant}/admin/queues/new",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Queues,
            level: Level::Scrittura,
        }),
        operation: "ui.queue_new",
    },
    UiPage {
        path: "/{tenant}/admin/queues/{number}",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Queues,
            level: Level::Lettura,
        }),
        operation: "ui.queue_detail",
    },
    // Orari: elenco e dettaglio `Routes: Elenco`, creazione `Scrittura`
    // (spec Fase 2 pezzo 2, decisione 6).
    UiPage {
        path: "/{tenant}/admin/schedules",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.schedules_list",
    },
    UiPage {
        path: "/{tenant}/admin/schedules/new",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.schedule_new",
    },
    UiPage {
        path: "/{tenant}/admin/schedules/{name}",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.schedule_detail",
    },
    UiPage {
        path: "/{tenant}/admin/classes",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.classes_list",
    },
    UiPage {
        path: "/{tenant}/admin/classes/new",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.class_new",
    },
    // Il dettaglio di una classe si vede con `Elenco` (spec, decisione 1).
    UiPage {
        path: "/{tenant}/admin/classes/{name}",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.class_detail",
    },
    UiPage {
        path: "/{tenant}/admin/trunks",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Trunks,
            level: Level::Elenco,
        }),
        operation: "ui.trunks_list",
    },
    UiPage {
        path: "/{tenant}/admin/trunks/new",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Trunks,
            level: Level::Scrittura,
        }),
        operation: "ui.trunk_new",
    },
    UiPage {
        path: "/{tenant}/admin/trunks/{name}",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Trunks,
            level: Level::Lettura,
        }),
        operation: "ui.trunk_detail",
    },
    UiPage {
        path: "/{tenant}/admin/outbound-routes",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Routes,
            level: Level::Elenco,
        }),
        operation: "ui.outbound_routes_list",
    },
    UiPage {
        path: "/{tenant}/admin/outbound-routes/new",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Routes,
            level: Level::Scrittura,
        }),
        operation: "ui.outbound_route_new",
    },
    UiPage {
        path: "/{tenant}/admin/outbound-routes/{name}",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Routes,
            level: Level::Lettura,
        }),
        operation: "ui.outbound_route_detail",
    },
    UiPage {
        path: "/{tenant}/admin/inbound-routes",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Routes,
            level: Level::Elenco,
        }),
        operation: "ui.inbound_routes_list",
    },
    UiPage {
        path: "/{tenant}/admin/inbound-routes/new",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Routes,
            level: Level::Scrittura,
        }),
        operation: "ui.inbound_route_new",
    },
    UiPage {
        path: "/{tenant}/admin/inbound-routes/{name}",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::Routes,
            level: Level::Lettura,
        }),
        operation: "ui.inbound_route_detail",
    },
    UiPage {
        path: "/{tenant}/admin/calls",
        access: UiAccess::Tenant(RequiredPermission {
            module: Module::ActiveCalls,
            level: Level::Elenco,
        }),
        operation: "ui.active_calls",
    },
    UiPage {
        path: "/{tenant}/admin/recordings",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
        operation: "ui.recordings",
    },
    UiPage {
        path: "/{tenant}/admin/cdr",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.cdr",
    },
    UiPage {
        path: "/{tenant}/admin/settings",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.tenant_settings",
    },
    UiPage {
        path: "/platform/admin/trunks",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_trunks",
    },
    UiPage {
        path: "/platform/admin/calls",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_active_calls",
    },
    UiPage {
        path: "/platform/admin/security",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_security",
    },
    UiPage {
        path: "/platform/admin/backup",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_backup",
    }, // Telefoni (Fase 3, pezzo 1): elenco `Phones: Elenco`, creazione
    // `Scrittura`, pagina del telefono `Lettura`.
    UiPage {
        path: "/{tenant}/admin/phones",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_ELENCO),
        operation: "ui.phones_list",
    },
    UiPage {
        path: "/{tenant}/admin/phones/new",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.phone_new",
    },
    UiPage {
        path: "/{tenant}/admin/phones/{mac}",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.phone_detail",
    },
    // Editor del modello dei tasti (Fase 3, pezzo 2): `Lettura`, salvataggio
    // con `Scrittura`.
    UiPage {
        path: "/{tenant}/admin/phones/templates/{vendor}/{model}",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.phone_key_template",
    },
    UiPage {
        path: "/platform/admin/provisioning",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_provisioning",
    },
    // File personalizzati e firmware (Fase 3, pezzo 3): l'editor porta la
    // sorgente, quindi `Scrittura`; la libreria è della piattaforma.
    UiPage {
        path: "/{tenant}/admin/phones/files/{vendor}/{model}",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.phone_file",
    },
    UiPage {
        path: "/platform/admin/firmware",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_firmware",
    },
    // Rubrica (Fase 3, pezzo 6): elenco `Contacts: Elenco`, creazione
    // `Scrittura`, pagina del contatto `Lettura`.
    UiPage {
        path: "/{tenant}/admin/contacts",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_ELENCO),
        operation: "ui.contacts",
    },
    UiPage {
        path: "/{tenant}/admin/contacts/new",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
        operation: "ui.contact_new",
    },
    UiPage {
        path: "/{tenant}/admin/contacts/{id}",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_LETTURA),
        operation: "ui.contact_detail",
    },
    // Contatti personali (Fase 3, pezzo 7): ogni utente del tenant, sui
    // propri dati.
    UiPage {
        path: "/{tenant}/admin/me/contacts",
        access: UiAccess::TenantSelf,
        operation: "ui.personal_contacts",
    },
    UiPage {
        path: "/{tenant}/admin/me/contacts/new",
        access: UiAccess::TenantSelf,
        operation: "ui.personal_contact_new",
    },
    UiPage {
        path: "/{tenant}/admin/me/contacts/{id}",
        access: UiAccess::TenantSelf,
        operation: "ui.personal_contact_detail",
    },
    // Token personali (Fase 4, pezzo 10): «I miei token» per ogni utente
    // del tenant, sui propri token; l'elenco del tenant con `Users: Elenco`
    // (le scritture le controllano le server function).
    UiPage {
        path: "/{tenant}/admin/me/tokens",
        access: UiAccess::TenantSelf,
        operation: "ui.my_tokens",
    },
    // Web CTI (Fase 4, pezzo 11): «Il mio telefono», la pagina dell'utente
    // per il proprio interno; l'interno viene dalla sessione.
    UiPage {
        path: "/{tenant}/admin/me/phone",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.my_phone",
    },
    UiPage {
        path: "/{tenant}/admin/personal-tokens",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.personal_tokens",
    },
    // Utenti e ruoli (Fase 4, pezzo 1): elenchi con `Users: Elenco` (le
    // scritture le controllano le server function), il cambio della propria
    // password per ogni utente (anche con la sessione limitata), gli utenti
    // dei tenant per la piattaforma.
    UiPage {
        path: "/{tenant}/admin/users",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.users",
    },
    UiPage {
        path: "/{tenant}/admin/roles",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.roles",
    },
    // Applicazioni e token (Fase 4, pezzo 2): elenco con `Applications:
    // Elenco`, scheda con `Lettura`; le scritture le controllano le server
    // function.
    UiPage {
        path: "/{tenant}/admin/applications",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_ELENCO),
        operation: "ui.applications",
    },
    UiPage {
        path: "/{tenant}/admin/applications/{id}",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.application_detail",
    },
    // Webhook delle applicazioni (Fase 4, pezzo 9): la pagina del webhook
    // chiede `Lettura` come la scheda; le scritture le controllano le
    // server function.
    UiPage {
        path: "/{tenant}/admin/applications/{id}/webhooks/{webhook_id}",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.application_webhook",
    },
    UiPage {
        path: "/{tenant}/password",
        access: UiAccess::TenantSelf,
        operation: "ui.password",
    },
    UiPage {
        path: "/platform/admin/tenants",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_tenants",
    },
    // SIP cifrato (Fase 3, pezzo 4): solo la piattaforma.
    UiPage {
        path: "/platform/admin/sip-tls",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_sip_tls",
    },
];

/// Server function della UI (`yggdrasil_ui::server`). Login: pubblico. Logout:
/// la sessione che chiude (del tenant indicato o della piattaforma). Stato del
/// sistema: `Stato: Lettura` del tenant (o la piattaforma, vedi la voce).
/// Wizard di setup (`/setup/api/*`): solo in modalità setup.
pub const UI_SERVER_FNS: &[UiServerFn] = &[
    UiServerFn {
        path: "/api/tenant_login",
        access: UiAccess::Public,
        operation: "ui.tenant_session_create",
        probe_body: "tenant=acme&username=sonda&password=sonda",
    },
    UiServerFn {
        path: "/api/tenant_logout",
        access: UiAccess::TenantSession,
        operation: "ui.tenant_session_delete",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/platform_login",
        access: UiAccess::Public,
        operation: "ui.platform_session_create",
        probe_body: "username=sonda&password=sonda",
    },
    UiServerFn {
        path: "/api/platform_logout",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_session_delete",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/tenant_system_status",
        access: UiAccess::Tenant(STATO_LETTURA),
        operation: "ui.tenant_system_status",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/platform_system_status",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_system_status",
        probe_body: "",
    },
    UiServerFn {
        path: "/setup/api/setup_create_platform_admin",
        access: UiAccess::SetupMode,
        operation: "ui.setup_platform_admin_create",
        probe_body: "display_name=Sonda&username=sonda&email=&password=password123",
    },
    UiServerFn {
        path: "/setup/api/setup_create_tenant",
        access: UiAccess::SetupMode,
        operation: "ui.setup_tenant_create",
        probe_body: "tenant_slug=sonda&tenant_name=Sonda&display_name=Sonda&username=sonda&email=&password=password123",
    },
    UiServerFn {
        path: "/setup/api/setup_save_config",
        access: UiAccess::SetupMode,
        operation: "ui.setup_config_save",
        probe_body: "",
    },
    // Pagine degli interni e delle code: elenco `Elenco`, dettaglio
    // `Lettura`, modifiche (e dati che servono solo a modificare) `Scrittura`.
    UiServerFn {
        path: "/api/extensions_list",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_ELENCO),
        operation: "ui.manage.extensions_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/extension_get",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
        operation: "ui.manage.extension_get",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/extension_blockers",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_blockers",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/extension_create",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_create",
        probe_body: "tenant=acme&number=100&display_name=Sonda&outbound_caller_id=",
    },
    UiServerFn {
        path: "/api/extension_update",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_update",
        probe_body: "tenant=acme&number=100&display_name=Sonda&outbound_caller_id=",
    },
    UiServerFn {
        path: "/api/extension_delete",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_delete",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/extension_regenerate_password",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_regenerate_password",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/queues_list",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_ELENCO),
        operation: "ui.manage.queues_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/queue_get",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_LETTURA),
        operation: "ui.manage.queue_get",
        probe_body: "tenant=acme&number=500",
    },
    UiServerFn {
        path: "/api/queue_blockers",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_blockers",
        probe_body: "tenant=acme&number=500",
    },
    UiServerFn {
        path: "/api/queue_member_options",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_member_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/queue_create",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_create",
        probe_body: "tenant=acme&number=500&display_name=Sonda&strategy=ring_all&members=100",
    },
    UiServerFn {
        path: "/api/queue_update",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_update",
        probe_body: "tenant=acme&number=500&display_name=Sonda&strategy=ring_all&members=100",
    },
    UiServerFn {
        path: "/api/queue_delete",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_delete",
        probe_body: "tenant=acme&number=500",
    },
    // Dispositivi e reperibilità degli interni e postazioni condivise: tutto
    // con `Extensions: Scrittura`.
    // Audio, IVR, ring group, operatori e follow-me (Fase 2, pezzo 3).
    UiServerFn {
        path: "/api/sounds_list",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_ELENCO),
        operation: "ui.manage.sounds_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/sound_get",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_ELENCO),
        operation: "ui.manage.sound_get",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/sound_create",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
        operation: "ui.manage.sound_create",
        probe_body: "tenant=acme&name=sonda&description=&phone_code=",
    },
    UiServerFn {
        path: "/api/sound_update",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
        operation: "ui.manage.sound_update",
        probe_body: "tenant=acme&name=sonda&description=&phone_code=",
    },
    UiServerFn {
        path: "/api/sound_delete",
        access: UiAccess::Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
        operation: "ui.manage.sound_delete",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/ivrs_list",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_ELENCO),
        operation: "ui.manage.ivrs_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ivr_get",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_ELENCO),
        operation: "ui.manage.ivr_get",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/ivr_options",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_SCRITTURA),
        operation: "ui.manage.ivr_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ivr_save",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_SCRITTURA),
        operation: "ui.manage.ivr_save",
        probe_body: "tenant=acme&creating=true&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/ivr_delete",
        access: UiAccess::Tenant(crate::ui_call_apps::IVR_SCRITTURA),
        operation: "ui.manage.ivr_delete",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/ring_groups_list",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_ELENCO),
        operation: "ui.manage.ring_groups_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ring_group_get",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_ELENCO),
        operation: "ui.manage.ring_group_get",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/ring_group_options",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
        operation: "ui.manage.ring_group_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ring_group_save",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
        operation: "ui.manage.ring_group_save",
        probe_body: "tenant=acme&creating=true&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/ring_group_delete",
        access: UiAccess::Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
        operation: "ui.manage.ring_group_delete",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/queue_app_get",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_LETTURA),
        operation: "ui.manage.queue_app_get",
        probe_body: "tenant=acme&number=500",
    },
    UiServerFn {
        path: "/api/queue_app_options",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_app_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/queue_app_save",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_app_save",
        probe_body: "tenant=acme&number=500&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/queue_live",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_ELENCO),
        operation: "ui.manage.queue_live",
        probe_body: "tenant=acme&number=500",
    },
    UiServerFn {
        path: "/api/queue_agent_action",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.queue_agent_action",
        probe_body: "tenant=acme&number=500&extension=100&action=login",
    },
    UiServerFn {
        path: "/api/follow_me_get",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_ELENCO),
        operation: "ui.manage.follow_me_get",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/follow_me_options",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.follow_me_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/follow_me_save",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.follow_me_save",
        probe_body: "tenant=acme&number=100&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/follow_me_clear",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.follow_me_clear",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/follow_me_set_active",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.follow_me_set_active",
        probe_body: "tenant=acme&number=100&active=true",
    },
    UiServerFn {
        path: "/api/presence_list",
        access: UiAccess::Tenant(crate::ui_presence::PRESENCE_ELENCO),
        operation: "ui.manage.presence_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/presence_get",
        access: UiAccess::Tenant(crate::ui_presence::PRESENCE_LETTURA),
        operation: "ui.manage.presence_get",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/presence_set_dnd",
        access: UiAccess::Tenant(crate::ui_presence::PRESENCE_SCRITTURA),
        operation: "ui.manage.presence_set_dnd",
        probe_body: "tenant=acme&number=100&dnd=true",
    },
    UiServerFn {
        path: "/api/presence_set_status",
        access: UiAccess::Tenant(crate::ui_presence::PRESENCE_SCRITTURA),
        operation: "ui.manage.presence_set_status",
        probe_body: "tenant=acme&number=100&status=away",
    },
    UiServerFn {
        path: "/api/voicemail_box_get",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
        operation: "ui.manage.voicemail_box_get",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/voicemail_box_save",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.voicemail_box_save",
        probe_body: "tenant=acme&number=100&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/voicemail_box_clear_pin",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.voicemail_box_clear_pin",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/voicemail_boxes_list",
        access: UiAccess::Tenant(crate::ui_voicemail::VOICEMAIL_ELENCO),
        operation: "ui.manage.voicemail_boxes_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/voicemail_messages",
        access: UiAccess::Tenant(crate::ui_voicemail::VOICEMAIL_ELENCO),
        operation: "ui.manage.voicemail_messages",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/voicemail_message_move",
        access: UiAccess::Tenant(crate::ui_voicemail::VOICEMAIL_SCRITTURA),
        operation: "ui.manage.voicemail_message_move",
        probe_body: "tenant=acme&number=100&folder=inbox&index=0&id=x&target=old",
    },
    UiServerFn {
        path: "/api/voicemail_message_delete",
        access: UiAccess::Tenant(crate::ui_voicemail::VOICEMAIL_SCRITTURA),
        operation: "ui.manage.voicemail_message_delete",
        probe_body: "tenant=acme&number=100&folder=inbox&index=0&id=x",
    },
    UiServerFn {
        path: "/api/conference_rooms_list",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
        operation: "ui.manage.conference_rooms_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/conference_room_get",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
        operation: "ui.manage.conference_room_get",
        probe_body: "tenant=acme&number=800",
    },
    UiServerFn {
        path: "/api/conference_room_save",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
        operation: "ui.manage.conference_room_save",
        probe_body: "tenant=acme&creating=true&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/conference_room_delete",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
        operation: "ui.manage.conference_room_delete",
        probe_body: "tenant=acme&number=800",
    },
    UiServerFn {
        path: "/api/conference_live",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
        operation: "ui.manage.conference_live",
        probe_body: "tenant=acme&number=800",
    },
    UiServerFn {
        path: "/api/conference_participant_command",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
        operation: "ui.manage.conference_participant_command",
        probe_body: "tenant=acme&number=800&channel=c1&command=mute",
    },
    UiServerFn {
        path: "/api/conference_room_command",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
        operation: "ui.manage.conference_room_command",
        probe_body: "tenant=acme&number=800&command=lock",
    },
    UiServerFn {
        path: "/api/email_settings_get",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_LETTURA),
        operation: "ui.manage.email_settings_get",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/smtp_save",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_SCRITTURA),
        operation: "ui.manage.smtp_save",
        probe_body: "tenant=acme&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/smtp_clear",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_SCRITTURA),
        operation: "ui.manage.smtp_clear",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/smtp_test",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_SCRITTURA),
        operation: "ui.manage.smtp_test",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/email_template_save",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_SCRITTURA),
        operation: "ui.manage.email_template_save",
        probe_body: "tenant=acme&subject=x&body=y",
    },
    UiServerFn {
        path: "/api/parking_lots_list",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_ELENCO),
        operation: "ui.manage.parking_lots_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/parking_lot_get",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_ELENCO),
        operation: "ui.manage.parking_lot_get",
        probe_body: "tenant=acme&name=principale",
    },
    UiServerFn {
        path: "/api/parking_lot_options",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_SCRITTURA),
        operation: "ui.manage.parking_lot_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/parking_lot_save",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_SCRITTURA),
        operation: "ui.manage.parking_lot_save",
        probe_body: "tenant=acme&creating=true&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/parking_lot_delete",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_SCRITTURA),
        operation: "ui.manage.parking_lot_delete",
        probe_body: "tenant=acme&name=principale",
    },
    UiServerFn {
        path: "/api/parking_live",
        access: UiAccess::Tenant(crate::ui_call_services::PARKING_ELENCO),
        operation: "ui.manage.parking_live",
        probe_body: "tenant=acme&name=principale",
    },
    UiServerFn {
        path: "/api/page_groups_list",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_ELENCO),
        operation: "ui.manage.page_groups_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/page_group_get",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_ELENCO),
        operation: "ui.manage.page_group_get",
        probe_body: "tenant=acme&name=tutti",
    },
    UiServerFn {
        path: "/api/page_group_options",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_SCRITTURA),
        operation: "ui.manage.page_group_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/page_group_save",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_SCRITTURA),
        operation: "ui.manage.page_group_save",
        probe_body: "tenant=acme&creating=true&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/page_group_delete",
        access: UiAccess::Tenant(crate::ui_call_services::PAGING_SCRITTURA),
        operation: "ui.manage.page_group_delete",
        probe_body: "tenant=acme&name=tutti",
    },
    UiServerFn {
        path: "/api/secretary_filter_get",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_ELENCO),
        operation: "ui.manage.secretary_filter_get",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/secretary_filter_save",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.secretary_filter_save",
        probe_body: "tenant=acme&number=100&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/secretary_filter_clear",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.secretary_filter_clear",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/secretary_filter_set_active",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.secretary_filter_set_active",
        probe_body: "tenant=acme&number=100&active=true",
    },
    UiServerFn {
        path: "/api/trunk_foreign_cli_set",
        access: UiAccess::Tenant(crate::ui_call_apps::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_foreign_cli_set",
        probe_body: "tenant=acme&name=sonda&accepts=true",
    },
    UiServerFn {
        path: "/api/tenant_language_get",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_LETTURA),
        operation: "ui.manage.tenant_language_get",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/tenant_language_set",
        access: UiAccess::Tenant(crate::ui_call_apps::CDR_SCRITTURA),
        operation: "ui.manage.tenant_language_set",
        probe_body: "tenant=acme&language=it",
    },
    UiServerFn {
        path: "/api/inbound_route_refused",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_LETTURA),
        operation: "ui.manage.inbound_route_refused",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/extension_form_options",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_form_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/extension_save",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_save",
        probe_body: "tenant=acme&number=100&display_name=Sonda&outbound_caller_id=&class_of_service=&max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false",
    },
    UiServerFn {
        path: "/api/extension_set_pin",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_set_pin",
        probe_body: "tenant=acme&number=100&pin=1234",
    },
    UiServerFn {
        path: "/api/extension_clear_pin",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_clear_pin",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/desk_login",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.desk_login",
        probe_body: "tenant=acme&desk=200&user=100",
    },
    UiServerFn {
        path: "/api/desk_logout",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.desk_logout",
        probe_body: "tenant=acme&desk=200",
    },
    // Classi di servizio: elenco e dettaglio `Routes: Elenco`, modifiche (e
    // rotte da proporre) `Routes: Scrittura`.
    UiServerFn {
        path: "/api/classes_list",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.classes_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/class_get",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.class_get",
        probe_body: "tenant=acme&name=base",
    },
    UiServerFn {
        path: "/api/class_route_options",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.class_route_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/class_create",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.class_create",
        probe_body: "tenant=acme&name=base&description=&allowed_routes=",
    },
    UiServerFn {
        path: "/api/class_update",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.class_update",
        probe_body: "tenant=acme&name=base&description=&allowed_routes=",
    },
    UiServerFn {
        path: "/api/class_delete",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.class_delete",
        probe_body: "tenant=acme&name=base",
    },
    // Pagine di trunk e rotte: elenco `Elenco`, dettaglio `Lettura`,
    // modifiche (e dati che servono solo a modificare) `Scrittura`.
    UiServerFn {
        path: "/api/trunks_list",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_ELENCO),
        operation: "ui.manage.trunks_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/trunk_get",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_LETTURA),
        operation: "ui.manage.trunk_get",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/trunk_form_options",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_form_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/trunk_blockers",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_blockers",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/trunk_create",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_create",
        probe_body: "tenant=acme&name=sonda&display_name=Sonda&host=sip.example.it&port=5060&auth_mode=registration&username=sonda&password=sonda&caller_id=",
    },
    UiServerFn {
        path: "/api/trunk_update",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_update",
        probe_body: "tenant=acme&name=sonda&display_name=Sonda&host=sip.example.it&port=5060&auth_mode=registration&username=sonda&password=&caller_id=",
    },
    UiServerFn {
        path: "/api/trunk_delete",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_delete",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/trunk_request_approval",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_request_approval",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/outbound_routes_list",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.outbound_routes_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/outbound_route_get",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_LETTURA),
        operation: "ui.manage.outbound_route_get",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/outbound_route_options",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_route_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/outbound_route_create",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_route_create",
        probe_body: "tenant=acme&name=sonda&priority=10&pattern=_0X.&strip=0&prepend=&trunk=sonda&caller_id=",
    },
    UiServerFn {
        path: "/api/outbound_route_update",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_route_update",
        probe_body: "tenant=acme&name=sonda&priority=10&pattern=_0X.&strip=0&prepend=&trunk=sonda&caller_id=",
    },
    UiServerFn {
        path: "/api/outbound_route_delete",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_route_delete",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/outbound_route_move",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_route_move",
        probe_body: "tenant=acme&name=sonda&direction=up",
    },
    UiServerFn {
        path: "/api/inbound_routes_list",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.inbound_routes_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/inbound_route_get",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_LETTURA),
        operation: "ui.manage.inbound_route_get",
        probe_body: "tenant=acme&name=sonda",
    },
    UiServerFn {
        path: "/api/inbound_route_options",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.inbound_route_options",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/inbound_route_create",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.inbound_route_create",
        probe_body: "tenant=acme&name=sonda&trunk=sonda&did=any&destination_type=extension&destination_number=100",
    },
    UiServerFn {
        path: "/api/inbound_route_update",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.inbound_route_update",
        probe_body: "tenant=acme&name=sonda&trunk=sonda&did=any&destination_type=extension&destination_number=100",
    },
    UiServerFn {
        path: "/api/inbound_route_delete",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.inbound_route_delete",
        probe_body: "tenant=acme&name=sonda",
    },
    // Chiamate attive e dashboard: i canali del tenant con `ActiveCalls:
    // Elenco`; i conteggi con `Stato: Lettura` come la dashboard (ogni
    // riquadro solo con `Elenco` sul suo modulo).
    UiServerFn {
        path: "/api/active_calls_list",
        access: UiAccess::Tenant(crate::ui_calls::ACTIVE_CALLS_ELENCO),
        operation: "ui.manage.active_calls_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/tenant_dashboard_counts",
        access: UiAccess::Tenant(STATO_LETTURA),
        operation: "ui.tenant_dashboard_counts",
        probe_body: "tenant=acme",
    },
    // Piattaforma: chiamate di tutti i tenant, conteggi, trunk IP.
    UiServerFn {
        path: "/api/platform_active_calls",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.active_calls",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_dashboard_counts",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.dashboard_counts",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_ip_trunks",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.ip_trunks",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_trunk_approve",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.trunk_approve",
        probe_body: "tenant=acme&name=sonda&host=203.0.113.1&port=5060",
    },
    UiServerFn {
        path: "/api/platform_trunk_reject",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.trunk_reject",
        probe_body: "tenant=acme&name=sonda&host=203.0.113.1&port=5060&reason=",
    },
    UiServerFn {
        path: "/api/platform_trunk_revoke",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.trunk_revoke",
        probe_body: "tenant=acme&name=sonda&host=203.0.113.1&port=5060&reason=",
    },
    UiServerFn {
        path: "/api/platform_security_networks",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_networks",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_security_network_add",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_network_add",
        probe_body: "network=203.0.113.0%2F24&zone=fidata&note=",
    },
    UiServerFn {
        path: "/api/platform_security_network_remove",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_network_remove",
        probe_body: "network=203.0.113.0%2F24",
    },
    UiServerFn {
        path: "/api/platform_security_access_set",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_access_set",
        probe_body: "service=sip&access=tutti",
    },
    UiServerFn {
        path: "/api/platform_security_bans",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_bans",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_security_ban_add",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_ban_add",
        probe_body: "ip=203.0.113.9&duration_s=3600&scope=tutti",
    },
    UiServerFn {
        path: "/api/platform_security_ban_remove",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_ban_remove",
        probe_body: "id=000000000000000000000000",
    },
    UiServerFn {
        path: "/api/platform_security_settings_save",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_settings_save",
        probe_body: "sip_password_enabled=true&sip_password_threshold=10&sip_password_window=10&sip_scan_enabled=true&sip_scan_threshold=10&sip_scan_window=10&web_login_enabled=true&web_login_threshold=10&web_login_window=10&ban_base_min=15&ban_max_min=1440&recidive_min=1440",
    },
    UiServerFn {
        path: "/api/platform_security_events",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_events",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_security_check",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_check",
        probe_body: "",
    },
    // Backup della piattaforma (Fase 2, pezzo 8): la chiave di recupero solo
    // con la conferma del dialogo.
    UiServerFn {
        path: "/api/platform_backup_status",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_status",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_backup_settings_save",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_settings_save",
        probe_body: "pianificato=true&ora=02%3A30&conserva=7&includi_segreterie=true",
    },
    UiServerFn {
        path: "/api/platform_backup_run",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_run",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_backup_delete",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_delete",
        probe_body: "nome=yggdrasil-20200101-000000-manuale.yggbak",
    },
    UiServerFn {
        path: "/api/platform_backup_restore",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_restore",
        probe_body: "nome=yggdrasil-20200101-000000-manuale.yggbak&tenant=acme&conferma=acme",
    },
    UiServerFn {
        path: "/api/platform_backup_key_saved",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_key_saved",
        probe_body: "salvata=false",
    },
    UiServerFn {
        path: "/api/platform_backup_reveal_key",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.backup_reveal_key",
        probe_body: "conferma=",
    },
    // Registro chiamate: ricerca e vista con `Cdr: Lettura` (numeri completi
    // solo con anche `PersonalData: Lettura`, controllato dalla funzione);
    // impostazioni del tenant in lettura con `Cdr: Lettura`, in modifica con
    // `Cdr: Scrittura`.
    UiServerFn {
        path: "/api/cdr_search",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.manage.cdr_search",
        probe_body: "tenant=acme&number=&from=&to=&direction=&outcome=&page=0",
    },
    UiServerFn {
        path: "/api/cdr_set_view",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.manage.cdr_set_view",
        probe_body: "tenant=acme&view=Table",
    },
    UiServerFn {
        path: "/api/cdr_clear_view",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.manage.cdr_clear_view",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/cdr_view_settings",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.manage.cdr_view_settings",
        probe_body: "tenant=acme",
    },
    // Vista del percorso predefinita del tenant: un'impostazione del
    // registro, si cambia con `Cdr: Scrittura` come le altre.
    UiServerFn {
        path: "/api/cdr_set_default_view",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_SCRITTURA),
        operation: "ui.manage.cdr_set_default_view",
        probe_body: "tenant=acme&view=Table",
    },
    UiServerFn {
        path: "/api/tenant_settings_get",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.manage.tenant_settings_get",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/tenant_settings_update",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_SCRITTURA),
        operation: "ui.manage.tenant_settings_update",
        probe_body: "tenant=acme&retention_months=3&mask_external_names=on&default_country=IT",
    },
    // Orari, regole delle rotte, listini e limite dei trunk, fuso orario
    // (Fase 2, pezzo 2): vedere con `Elenco` (listino `Trunks: Lettura`,
    // fuso `Cdr: Lettura`), modificare con `Scrittura`.
    UiServerFn {
        path: "/api/schedules_list",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.schedules_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/schedule_get",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.schedule_get",
        probe_body: "tenant=acme&name=ufficio",
    },
    UiServerFn {
        path: "/api/schedule_preview",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.schedule_preview",
        probe_body: "tenant=acme&name=ufficio",
    },
    UiServerFn {
        path: "/api/schedule_create",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.schedule_create",
        probe_body: "tenant=acme&name=ufficio&description=&rules=%5B%5D",
    },
    UiServerFn {
        path: "/api/schedule_update",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.schedule_update",
        probe_body: "tenant=acme&name=ufficio&description=&rules=%5B%5D",
    },
    UiServerFn {
        path: "/api/schedule_delete",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.schedule_delete",
        probe_body: "tenant=acme&name=ufficio",
    },
    UiServerFn {
        path: "/api/schedule_create_holidays",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.schedule_create_holidays",
        probe_body: "tenant=acme&name=festivita",
    },
    UiServerFn {
        path: "/api/inbound_route_rules",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.inbound_route_rules",
        probe_body: "tenant=acme&name=principale",
    },
    UiServerFn {
        path: "/api/inbound_rules_set",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.inbound_rules_set",
        probe_body: "tenant=acme&name=principale&rules=%5B%5D",
    },
    UiServerFn {
        path: "/api/inbound_rules_reorder",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.inbound_rules_reorder",
        probe_body: "tenant=acme&name=principale&rules=%5B%5D",
    },
    UiServerFn {
        path: "/api/outbound_route_rules",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_ELENCO),
        operation: "ui.manage.outbound_route_rules",
        probe_body: "tenant=acme&name=nazionali",
    },
    UiServerFn {
        path: "/api/outbound_rules_set",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_rules_set",
        probe_body: "tenant=acme&name=nazionali&rules=%5B%5D",
    },
    UiServerFn {
        path: "/api/outbound_rules_reorder",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_rules_reorder",
        probe_body: "tenant=acme&name=nazionali&rules=%5B%5D",
    },
    UiServerFn {
        path: "/api/outbound_fallback_set",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.outbound_fallback_set",
        probe_body: "tenant=acme&name=nazionali&trunks=sede&strategy=ordered",
    },
    UiServerFn {
        path: "/api/trunk_pricing",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_LETTURA),
        operation: "ui.manage.trunk_pricing",
        probe_body: "tenant=acme&name=sede",
    },
    UiServerFn {
        path: "/api/trunk_tariff_set",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_tariff_set",
        probe_body: "tenant=acme&name=sede&tariff=%5B%5D",
    },
    UiServerFn {
        path: "/api/trunk_limit_set",
        access: UiAccess::Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
        operation: "ui.manage.trunk_limit_set",
        probe_body: "tenant=acme&name=sede&max_channels=",
    },
    UiServerFn {
        path: "/api/tenant_timezone_get",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_LETTURA),
        operation: "ui.manage.tenant_timezone_get",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/tenant_timezone_set",
        access: UiAccess::Tenant(crate::ui_cdr::CDR_SCRITTURA),
        operation: "ui.manage.tenant_timezone_set",
        probe_body: "tenant=acme&timezone=Europe%2FRome",
    },
    UiServerFn {
        path: "/api/recordings_list",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
        operation: "ui.manage.recordings_list",
        probe_body: "tenant=acme&number=&from=&to=&extension=&origin=&page=0",
    },
    UiServerFn {
        path: "/api/recording_delete",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_SCRITTURA),
        operation: "ui.manage.recording_delete",
        probe_body: "tenant=acme&id=x",
    },
    UiServerFn {
        path: "/api/recording_settings_get",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
        operation: "ui.manage.recording_settings_get",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/recording_retention_preview",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_SCRITTURA),
        operation: "ui.manage.recording_retention_preview",
        probe_body: "tenant=acme&days=30",
    },
    UiServerFn {
        path: "/api/recording_settings_save",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_SCRITTURA),
        operation: "ui.manage.recording_settings_save",
        probe_body: "tenant=acme&days=30&announce_sound=",
    },
    UiServerFn {
        path: "/api/cdr_call_recordings",
        access: UiAccess::Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
        operation: "ui.manage.cdr_call_recordings",
        probe_body: "tenant=acme&call_id=x",
    },
    UiServerFn {
        path: "/api/record_route_get",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_LETTURA),
        operation: "ui.manage.record_route_get",
        probe_body: "tenant=acme&direction=inbound&name=x",
    },
    UiServerFn {
        path: "/api/record_route_save",
        access: UiAccess::Tenant(crate::ui_routes::ROUTES_SCRITTURA),
        operation: "ui.manage.record_route_save",
        probe_body: "tenant=acme&direction=inbound&name=x&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/record_queue_get",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_LETTURA),
        operation: "ui.manage.record_queue_get",
        probe_body: "tenant=acme&number=800",
    },
    UiServerFn {
        path: "/api/record_queue_save",
        access: UiAccess::Tenant(crate::ui_queues::QUEUES_SCRITTURA),
        operation: "ui.manage.record_queue_save",
        probe_body: "tenant=acme&number=800&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/record_extension_get",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
        operation: "ui.manage.record_extension_get",
        probe_body: "tenant=acme&number=100",
    },
    UiServerFn {
        path: "/api/record_extension_save",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.record_extension_save",
        probe_body: "tenant=acme&number=100&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/record_room_get",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
        operation: "ui.manage.record_room_get",
        probe_body: "tenant=acme&number=800",
    },
    UiServerFn {
        path: "/api/record_room_save",
        access: UiAccess::Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
        operation: "ui.manage.record_room_save",
        probe_body: "tenant=acme&number=800&payload=%7B%7D",
    }, // Telefoni e provisioning del tenant (modulo `Phones`).
    UiServerFn {
        path: "/api/phones_list",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_ELENCO),
        operation: "ui.manage.phones_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_get",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_get",
        probe_body: "tenant=acme&mac=805ec0aa1601",
    },
    UiServerFn {
        path: "/api/phone_connect_url",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_connect_url",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_choices",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_choices",
        probe_body: "tenant=acme&mac=",
    },
    UiServerFn {
        path: "/api/phone_create",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_create",
        probe_body: "tenant=acme&mac=805ec0aa1601&vendor=yealink&model=T54W&extension=&transport=udp&label=",
    },
    UiServerFn {
        path: "/api/phone_update",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_update",
        probe_body: "tenant=acme&mac=805ec0aa1601&vendor=yealink&model=T54W&extension=&transport=udp&label=",
    },
    UiServerFn {
        path: "/api/phone_delete",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_delete",
        probe_body: "tenant=acme&mac=805ec0aa1601",
    },
    UiServerFn {
        path: "/api/phones_unknown",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phones_unknown",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_unknown_delete",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_unknown_delete",
        probe_body: "tenant=acme&mac=805ec0aa1601",
    },
    UiServerFn {
        path: "/api/provisioning_settings",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.provisioning_settings",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/provisioning_settings_save",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.provisioning_settings_save",
        probe_body: "tenant=acme&sip_host=&resync_min=60&language=it&networks=",
    },
    UiServerFn {
        path: "/api/directory_settings",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.directory_settings",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/directory_settings_save",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.directory_settings_save",
        probe_body: "tenant=acme&enabled=false&extensions=true&shared=true&personal=true&max_entries=1000&refresh_min=60&outside_prefix=",
    },
    UiServerFn {
        path: "/api/provisioning_rotate",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.provisioning_rotate",
        probe_body: "tenant=acme&immediate=false",
    },
    UiServerFn {
        path: "/api/extension_phones",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_ELENCO),
        operation: "ui.manage.extension_phones",
        probe_body: "tenant=acme&number=100",
    },
    // Catalogo, tasti e modelli dei tasti (Fase 3, pezzo 2).
    UiServerFn {
        path: "/api/phone_models",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_ELENCO),
        operation: "ui.manage.phone_models",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_keys",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_keys",
        probe_body: "tenant=acme&mac=805ec0aa1601",
    },
    UiServerFn {
        path: "/api/phone_keys_save",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_keys_save",
        probe_body: "tenant=acme&mac=805ec0aa1601&mode=inherit&payload=",
    },
    UiServerFn {
        path: "/api/phone_key_templates",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_key_templates",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_key_template",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_key_template",
        probe_body: "tenant=acme&vendor=yealink&model=T54W",
    },
    UiServerFn {
        path: "/api/phone_key_template_save",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_key_template_save",
        probe_body: "tenant=acme&vendor=yealink&model=T54W&payload=%5B%5D",
    },
    UiServerFn {
        path: "/api/phone_key_template_delete",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_key_template_delete",
        probe_body: "tenant=acme&vendor=yealink&model=T54W",
    },
    // Provisioning della piattaforma.
    UiServerFn {
        path: "/api/platform_provisioning",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.provisioning",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_provisioning_save",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.provisioning_save",
        probe_body: "public_url=&sip_host=&allow_plain_http=false",
    },
    // TFTP integrato della piattaforma (Fase 3, pezzo 5).
    UiServerFn {
        path: "/api/platform_tftp",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tftp",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_tftp_save",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tftp_save",
        probe_body: "enabled=false&port=6969",
    },
    // File personalizzati e firmware del tenant (Fase 3, pezzo 3): la
    // sorgente e le scritture con `Scrittura`.
    UiServerFn {
        path: "/api/phone_files",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_files",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_file",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_file",
        probe_body: "tenant=acme&vendor=yealink&model=T54W",
    },
    UiServerFn {
        path: "/api/phone_file_save",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_file_save",
        probe_body: "tenant=acme&vendor=yealink&model=T54W&mode=extra&source=%23",
    },
    UiServerFn {
        path: "/api/phone_file_preview",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_file_preview",
        probe_body: "tenant=acme&vendor=yealink&model=T54W&mode=extra&source=%23&mac=",
    },
    UiServerFn {
        path: "/api/phone_file_delete",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_file_delete",
        probe_body: "tenant=acme&vendor=yealink&model=T54W",
    },
    UiServerFn {
        path: "/api/phone_firmware",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_LETTURA),
        operation: "ui.manage.phone_firmware",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/phone_firmware_choice",
        access: UiAccess::Tenant(crate::ui_phones::PHONES_SCRITTURA),
        operation: "ui.manage.phone_firmware_choice",
        probe_body: "tenant=acme&vendor=yealink&model=T54W&choice=platform",
    },
    // Rubrica del tenant (modulo `Contacts`).
    UiServerFn {
        path: "/api/contacts_list",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_ELENCO),
        operation: "ui.manage.contacts_list",
        probe_body: "tenant=acme&q=&page=0",
    },
    UiServerFn {
        path: "/api/contact_get",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_LETTURA),
        operation: "ui.manage.contact_get",
        probe_body: "tenant=acme&id=65a1b2c3d4e5f60718293a4b",
    },
    UiServerFn {
        path: "/api/contact_save",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
        operation: "ui.manage.contact_save",
        probe_body: "tenant=acme&id=&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/contact_delete",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
        operation: "ui.manage.contact_delete",
        probe_body: "tenant=acme&id=65a1b2c3d4e5f60718293a4b",
    },
    UiServerFn {
        path: "/api/contacts_delete",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
        operation: "ui.manage.contacts_delete",
        probe_body: "tenant=acme&ids=",
    },
    UiServerFn {
        path: "/api/contacts_settings",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_LETTURA),
        operation: "ui.manage.contacts_settings",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/contacts_settings_save",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
        operation: "ui.manage.contacts_settings_save",
        probe_body: "tenant=acme&caller_name=sempre",
    },
    UiServerFn {
        path: "/api/contact_lookup",
        access: UiAccess::Tenant(crate::ui_contacts::CONTACTS_ELENCO),
        operation: "ui.manage.contact_lookup",
        probe_body: "tenant=acme&number=0612345",
    },
    // Contatti personali (Fase 3, pezzo 7): `TenantSelf`, sempre sull'utente
    // della sessione.
    UiServerFn {
        path: "/api/personal_me",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_me",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/personal_settings_save",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_settings_save",
        probe_body: "tenant=acme&caller_name=true",
    },
    UiServerFn {
        path: "/api/personal_phone_directory_save",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_phone_directory_save",
        probe_body: "tenant=acme&phone_directory=false",
    },
    UiServerFn {
        path: "/api/personal_contacts_list",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contacts_list",
        probe_body: "tenant=acme&q=&page=0",
    },
    UiServerFn {
        path: "/api/personal_contact_get",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contact_get",
        probe_body: "tenant=acme&id=000000000000000000000000",
    },
    UiServerFn {
        path: "/api/personal_contact_save",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contact_save",
        probe_body: "tenant=acme&id=&payload=%7B%7D",
    },
    UiServerFn {
        path: "/api/personal_contact_delete",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contact_delete",
        probe_body: "tenant=acme&id=000000000000000000000000",
    },
    UiServerFn {
        path: "/api/personal_contacts_delete",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contacts_delete",
        probe_body: "tenant=acme&ids=000000000000000000000000",
    },
    UiServerFn {
        path: "/api/personal_contacts_delete_all",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contacts_delete_all",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/personal_contact_lookup",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.personal_contact_lookup",
        probe_body: "tenant=acme&number=0612345",
    },
    // Legame utente-interno (Fase 3, pezzo 7): `Extensions: Scrittura`.
    UiServerFn {
        path: "/api/extension_linkable_users",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_linkable_users",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/extension_link_set",
        access: UiAccess::Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
        operation: "ui.manage.extension_link_set",
        probe_body: "tenant=acme&number=100&user_id=u1",
    },
    // SIP cifrato della piattaforma.
    UiServerFn {
        path: "/api/platform_sip_tls",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.sip_tls",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_sip_tls_set",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.sip_tls_set",
        probe_body: "enabled=false",
    },
    UiServerFn {
        path: "/api/platform_sip_tls_reload",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.sip_tls_reload",
        probe_body: "",
    },
    // Libreria dei firmware della piattaforma.
    UiServerFn {
        path: "/api/platform_firmware",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.firmware",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/platform_firmware_update",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.firmware_update",
        probe_body: "short_id=0123456789abcdef&models=T54W&note=",
    },
    UiServerFn {
        path: "/api/platform_firmware_delete",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.firmware_delete",
        probe_body: "short_id=0123456789abcdef",
    },
    UiServerFn {
        path: "/api/platform_firmware_default",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.firmware_default",
        probe_body: "vendor=yealink&model=T54W&version=",
    },
    // Utenti, ruoli e cambio password (Fase 4, pezzo 1): `Users` del
    // tenant, `TenantSelf` per il cambio della propria password (ammesso
    // con la sessione limitata), la piattaforma per gli utenti dei tenant.
    UiServerFn {
        path: "/api/ui_users_list",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.manage.users_list",
        probe_body: "tenant=acme&q=&after=",
    },
    UiServerFn {
        path: "/api/ui_users_get",
        access: UiAccess::Tenant(crate::ui_users::USERS_LETTURA),
        operation: "ui.manage.users_get",
        probe_body: "tenant=acme&id=u1",
    },
    UiServerFn {
        path: "/api/ui_users_create",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.users_create",
        probe_body: "tenant=acme&username=sonda&display_name=Sonda&email=&password=&roles=",
    },
    UiServerFn {
        path: "/api/ui_users_update",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.users_update",
        probe_body: "tenant=acme&id=u1&display_name=Sonda&email=&active=true",
    },
    UiServerFn {
        path: "/api/ui_users_delete",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.users_delete",
        probe_body: "tenant=acme&id=u1",
    },
    UiServerFn {
        path: "/api/ui_users_set_roles",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.users_set_roles",
        probe_body: "tenant=acme&id=u1&roles=",
    },
    UiServerFn {
        path: "/api/ui_users_reset_password",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.users_reset_password",
        probe_body: "tenant=acme&id=u1&password=",
    },
    UiServerFn {
        path: "/api/ui_roles_list",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.manage.roles_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ui_roles_get",
        access: UiAccess::Tenant(crate::ui_users::USERS_LETTURA),
        operation: "ui.manage.roles_get",
        probe_body: "tenant=acme&slug=sonda",
    },
    UiServerFn {
        path: "/api/ui_roles_create",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.roles_create",
        probe_body: "tenant=acme&slug=sonda&name=Sonda&description=&priority=10&grants=",
    },
    UiServerFn {
        path: "/api/ui_roles_update",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.roles_update",
        probe_body: "tenant=acme&slug=sonda&name=Sonda&description=&priority=10&grants=",
    },
    UiServerFn {
        path: "/api/ui_roles_delete",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.roles_delete",
        probe_body: "tenant=acme&slug=sonda",
    },
    UiServerFn {
        path: "/api/ui_roles_modules",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.manage.roles_modules",
        probe_body: "tenant=acme",
    },
    // Token personali (Fase 4, pezzo 10): le «mie» sono `TenantSelf`, sempre
    // sull'utente della sessione; quelle dell'amministratore `Users`.
    UiServerFn {
        path: "/api/ui_my_tokens",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.my_tokens",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ui_my_token_get",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.my_token_get",
        probe_body: "tenant=acme&id=sonda",
    },
    UiServerFn {
        path: "/api/ui_my_token_create",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.my_token_create",
        probe_body: "tenant=acme&label=&days=30&all_permissions=true&grants=&me_access=true",
    },
    UiServerFn {
        path: "/api/ui_my_token_revoke",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.my_token_revoke",
        probe_body: "tenant=acme&id=sonda",
    },
    UiServerFn {
        path: "/api/ui_personal_tokens",
        access: UiAccess::Tenant(crate::ui_users::USERS_ELENCO),
        operation: "ui.manage.personal_tokens_list",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ui_personal_token_get",
        access: UiAccess::Tenant(crate::ui_users::USERS_LETTURA),
        operation: "ui.manage.personal_token_get",
        probe_body: "tenant=acme&id=sonda",
    },
    UiServerFn {
        path: "/api/ui_personal_token_revoke",
        access: UiAccess::Tenant(crate::ui_users::USERS_SCRITTURA),
        operation: "ui.manage.personal_token_revoke",
        probe_body: "tenant=acme&id=sonda",
    },
    // Applicazioni e token (Fase 4, pezzo 2): `Applications` del tenant.
    UiServerFn {
        path: "/api/ui_applications_list",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_ELENCO),
        operation: "ui.manage.applications_list",
        probe_body: "tenant=acme&q=&after=",
    },
    UiServerFn {
        path: "/api/ui_applications_get",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.manage.applications_get",
        probe_body: "tenant=acme&id=a1",
    },
    UiServerFn {
        path: "/api/ui_applications_create",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.applications_create",
        probe_body: "tenant=acme&name=Sonda&description=&grants=",
    },
    UiServerFn {
        path: "/api/ui_applications_update",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.applications_update",
        probe_body: "tenant=acme&id=a1&name=Sonda&description=&grants=&active=true",
    },
    UiServerFn {
        path: "/api/ui_applications_set_active",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.applications_set_active",
        probe_body: "tenant=acme&id=a1&active=true",
    },
    UiServerFn {
        path: "/api/ui_applications_delete",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.applications_delete",
        probe_body: "tenant=acme&id=a1",
    },
    UiServerFn {
        path: "/api/ui_applications_token_create",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.applications_token_create",
        probe_body: "tenant=acme&id=a1&label=&expires_on=",
    },
    UiServerFn {
        path: "/api/ui_applications_token_revoke",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.applications_token_revoke",
        probe_body: "tenant=acme&id=a1&token_id=0123456789abcdef",
    },
    // Webhook delle applicazioni (Fase 4, pezzo 9): `Applications` del tenant.
    UiServerFn {
        path: "/api/ui_webhooks_list",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.manage.webhooks_list",
        probe_body: "tenant=acme&app_id=a1",
    },
    UiServerFn {
        path: "/api/ui_webhooks_get",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.manage.webhooks_get",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1",
    },
    UiServerFn {
        path: "/api/ui_webhooks_create",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.webhooks_create",
        probe_body: "tenant=acme&app_id=a1&url=https%3A%2F%2Fcrm.example.com%2F&description=&events=call.*",
    },
    UiServerFn {
        path: "/api/ui_webhooks_update",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.webhooks_update",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1&url=https%3A%2F%2Fcrm.example.com%2F&description=&events=call.*&enabled=",
    },
    UiServerFn {
        path: "/api/ui_webhooks_delete",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.webhooks_delete",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1",
    },
    UiServerFn {
        path: "/api/ui_webhooks_rotate_secret",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.webhooks_rotate_secret",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1&keep_previous=true",
    },
    UiServerFn {
        path: "/api/ui_webhooks_ping",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.webhooks_ping",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1",
    },
    UiServerFn {
        path: "/api/ui_webhooks_deliveries",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.manage.webhooks_deliveries",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1&status=&after=",
    },
    UiServerFn {
        path: "/api/ui_webhooks_delivery",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
        operation: "ui.manage.webhooks_delivery",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1&delivery_id=d1",
    },
    UiServerFn {
        path: "/api/ui_webhooks_delivery_retry",
        access: UiAccess::Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
        operation: "ui.manage.webhooks_delivery_retry",
        probe_body: "tenant=acme&app_id=a1&webhook_id=w1&delivery_id=d1",
    },
    // Reti interne dei webhook (Fase 4, pezzo 9): sessione di piattaforma.
    UiServerFn {
        path: "/api/ui_security_webhook_networks",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_webhook_networks",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/ui_security_webhook_networks_set",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.security_webhook_networks_set",
        probe_body: "networks=",
    },
    UiServerFn {
        path: "/api/ui_change_password",
        access: UiAccess::TenantSelf,
        operation: "ui.manage.change_password",
        probe_body: "tenant=acme&current_password=sonda123&new_password=sonda456",
    },
    UiServerFn {
        path: "/api/ui_platform_tenants_list",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tenants_list",
        probe_body: "",
    },
    UiServerFn {
        path: "/api/ui_platform_tenant_users_list",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tenant_users_list",
        probe_body: "slug=acme",
    },
    UiServerFn {
        path: "/api/ui_platform_tenant_users_create",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tenant_users_create",
        probe_body: "slug=acme&username=sonda&display_name=Sonda&email=&password=&roles=",
    },
    UiServerFn {
        path: "/api/ui_platform_tenant_users_set_roles",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tenant_users_set_roles",
        probe_body: "slug=acme&id=u1&roles=",
    },
    UiServerFn {
        path: "/api/ui_platform_tenant_users_reset_password",
        access: UiAccess::PlatformSession,
        operation: "ui.platform.tenant_users_reset_password",
        probe_body: "slug=acme&id=u1&password=",
    },
    // Web CTI (Fase 4, pezzo 11, §17): `WebCti: Scrittura`, sempre sull'interno
    // della sessione (nessun argomento con il numero dell'interno).
    UiServerFn {
        path: "/api/ui_cti_overview",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.overview",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ui_cti_set_dnd",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.set_dnd",
        probe_body: "tenant=acme&dnd=true",
    },
    UiServerFn {
        path: "/api/ui_cti_set_status",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.set_status",
        probe_body: "tenant=acme&status=away",
    },
    UiServerFn {
        path: "/api/ui_cti_dial",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.dial",
        probe_body: "tenant=acme&to=100",
    },
    UiServerFn {
        path: "/api/ui_cti_hangup",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.hangup",
        probe_body: "tenant=acme&call_id=sonda",
    },
    UiServerFn {
        path: "/api/ui_cti_hold",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.hold",
        probe_body: "tenant=acme&call_id=sonda",
    },
    UiServerFn {
        path: "/api/ui_cti_resume",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.resume",
        probe_body: "tenant=acme&call_id=sonda",
    },
    UiServerFn {
        path: "/api/ui_cti_transfer",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.transfer",
        probe_body: "tenant=acme&call_id=sonda&to=100&mode=blind",
    },
    UiServerFn {
        path: "/api/ui_cti_transfer_complete",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.transfer_complete",
        probe_body: "tenant=acme&call_id=sonda",
    },
    UiServerFn {
        path: "/api/ui_cti_transfer_cancel",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.transfer_cancel",
        probe_body: "tenant=acme&call_id=sonda",
    },
    UiServerFn {
        path: "/api/ui_cti_contacts",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.contacts",
        probe_body: "tenant=acme&source=shared&search=&after=",
    },
    UiServerFn {
        path: "/api/ui_cti_history",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.history",
        probe_body: "tenant=acme&period=7d&direction=&outcome=&search=&after=",
    },
    UiServerFn {
        path: "/api/ui_cti_voicemail",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.voicemail",
        probe_body: "tenant=acme",
    },
    UiServerFn {
        path: "/api/ui_cti_voicemail_mark",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.voicemail_mark",
        probe_body: "tenant=acme&id=sonda&read=true",
    },
    UiServerFn {
        path: "/api/ui_cti_voicemail_delete",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.voicemail_delete",
        probe_body: "tenant=acme&id=sonda",
    },
    // Telefono nel browser (Fase 4, pezzo 12b, spec 12 §17.2).
    UiServerFn {
        path: "/api/ui_webrtc_config",
        access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
        operation: "ui.cti.webrtc_config",
        probe_body: "tenant=acme",
    },
];

// La pagina «Il mio telefono» (Web CTI, Fase 4, pezzo 11); le server
// function sono dichiarate in `ui_cti.rs`.
inventory::submit! {
    PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.my_phone", route: "GET /{tenant}/admin/me/phone" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "ui.manage.phones_list", route: "POST /api/phones_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_get", route: "POST /api/phone_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_connect_url", route: "POST /api/phone_connect_url" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_choices", route: "POST /api/phone_choices" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_create", route: "POST /api/phone_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_update", route: "POST /api/phone_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_delete", route: "POST /api/phone_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phones_unknown", route: "POST /api/phones_unknown" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_unknown_delete", route: "POST /api/phone_unknown_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.provisioning_settings", route: "POST /api/provisioning_settings" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.provisioning_settings_save", route: "POST /api/provisioning_settings_save" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.provisioning_rotate", route: "POST /api/provisioning_rotate" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.directory_settings", route: "POST /api/directory_settings" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.directory_settings_save", route: "POST /api/directory_settings_save" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "ui.manage.extension_phones", route: "POST /api/extension_phones" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "ui.phones_list", route: "GET /{tenant}/admin/phones" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.phone_new", route: "GET /{tenant}/admin/phones/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.phone_detail", route: "GET /{tenant}/admin/phones/{mac}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "ui.manage.phone_models", route: "POST /api/phone_models" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_keys", route: "POST /api/phone_keys" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_keys_save", route: "POST /api/phone_keys_save" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_key_templates", route: "POST /api/phone_key_templates" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_key_template", route: "POST /api/phone_key_template" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_key_template_save", route: "POST /api/phone_key_template_save" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_key_template_delete", route: "POST /api/phone_key_template_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_files", route: "POST /api/phone_files" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_file", route: "POST /api/phone_file" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_file_save", route: "POST /api/phone_file_save" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_file_preview", route: "POST /api/phone_file_preview" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_file_delete", route: "POST /api/phone_file_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.manage.phone_firmware", route: "POST /api/phone_firmware" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.manage.phone_firmware_choice", route: "POST /api/phone_firmware_choice" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.phone_file", route: "GET /{tenant}/admin/phones/files/{vendor}/{model}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.phone_key_template", route: "GET /{tenant}/admin/phones/templates/{vendor}/{model}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.schedules_list", route: "POST /api/schedules_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.schedule_get", route: "POST /api/schedule_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.schedule_preview", route: "POST /api/schedule_preview" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.schedule_create", route: "POST /api/schedule_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.schedule_update", route: "POST /api/schedule_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.schedule_delete", route: "POST /api/schedule_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.schedule_create_holidays", route: "POST /api/schedule_create_holidays" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.inbound_route_rules", route: "POST /api/inbound_route_rules" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.inbound_rules_set", route: "POST /api/inbound_rules_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.inbound_rules_reorder", route: "POST /api/inbound_rules_reorder" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.outbound_route_rules", route: "POST /api/outbound_route_rules" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_rules_set", route: "POST /api/outbound_rules_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_rules_reorder", route: "POST /api/outbound_rules_reorder" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_fallback_set", route: "POST /api/outbound_fallback_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Lettura, operation: "ui.manage.trunk_pricing", route: "POST /api/trunk_pricing" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_tariff_set", route: "POST /api/trunk_tariff_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_limit_set", route: "POST /api/trunk_limit_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.tenant_timezone_get", route: "POST /api/tenant_timezone_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.tenant_timezone_set", route: "POST /api/tenant_timezone_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.schedules_list", route: "GET /{tenant}/admin/schedules" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.schedule_new", route: "GET /{tenant}/admin/schedules/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.schedule_detail", route: "GET /{tenant}/admin/schedules/{name}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.cdr_search", route: "POST /api/cdr_search" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.cdr_set_view", route: "POST /api/cdr_set_view" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.cdr_clear_view", route: "POST /api/cdr_clear_view" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.cdr_view_settings", route: "POST /api/cdr_view_settings" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.cdr_set_default_view", route: "POST /api/cdr_set_default_view" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.tenant_settings_get", route: "POST /api/tenant_settings_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.tenant_settings_update", route: "POST /api/tenant_settings_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::ActiveCalls, level: Level::Elenco, operation: "ui.manage.active_calls_list", route: "POST /api/active_calls_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Stato, level: Level::Lettura, operation: "ui.tenant_dashboard_counts", route: "POST /api/tenant_dashboard_counts" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Stato, level: Level::Lettura, operation: "ui.tenant_dashboard", route: "GET /{tenant}/" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Stato, level: Level::Lettura, operation: "ui.tenant_system_status", route: "POST /api/tenant_system_status" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "ui.extensions_list", route: "GET /{tenant}/admin/extensions" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.extension_new", route: "GET /{tenant}/admin/extensions/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "ui.extension_detail", route: "GET /{tenant}/admin/extensions/{number}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Elenco, operation: "ui.queues_list", route: "GET /{tenant}/admin/queues" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.queue_new", route: "GET /{tenant}/admin/queues/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Lettura, operation: "ui.queue_detail", route: "GET /{tenant}/admin/queues/{number}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.classes_list", route: "GET /{tenant}/admin/classes" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.class_new", route: "GET /{tenant}/admin/classes/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.class_detail", route: "GET /{tenant}/admin/classes/{name}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_form_options", route: "POST /api/extension_form_options" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_save", route: "POST /api/extension_save" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_set_pin", route: "POST /api/extension_set_pin" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_clear_pin", route: "POST /api/extension_clear_pin" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.desk_login", route: "POST /api/desk_login" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.desk_logout", route: "POST /api/desk_logout" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_linkable_users", route: "POST /api/extension_linkable_users" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_link_set", route: "POST /api/extension_link_set" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.classes_list", route: "POST /api/classes_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.class_get", route: "POST /api/class_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.class_route_options", route: "POST /api/class_route_options" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.class_create", route: "POST /api/class_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.class_update", route: "POST /api/class_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.class_delete", route: "POST /api/class_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Elenco, operation: "ui.trunks_list", route: "GET /{tenant}/admin/trunks" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.trunk_new", route: "GET /{tenant}/admin/trunks/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Lettura, operation: "ui.trunk_detail", route: "GET /{tenant}/admin/trunks/{name}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.outbound_routes_list", route: "GET /{tenant}/admin/outbound-routes" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.outbound_route_new", route: "GET /{tenant}/admin/outbound-routes/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "ui.outbound_route_detail", route: "GET /{tenant}/admin/outbound-routes/{name}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.inbound_routes_list", route: "GET /{tenant}/admin/inbound-routes" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.inbound_route_new", route: "GET /{tenant}/admin/inbound-routes/new" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "ui.inbound_route_detail", route: "GET /{tenant}/admin/inbound-routes/{name}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::ActiveCalls, level: Level::Elenco, operation: "ui.active_calls", route: "GET /{tenant}/admin/calls" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.cdr", route: "GET /{tenant}/admin/cdr" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.tenant_settings", route: "GET /{tenant}/admin/settings" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "ui.manage.extensions_list", route: "POST /api/extensions_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "ui.manage.extension_get", route: "POST /api/extension_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_blockers", route: "POST /api/extension_blockers" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_create", route: "POST /api/extension_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_update", route: "POST /api/extension_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_delete", route: "POST /api/extension_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.extension_regenerate_password", route: "POST /api/extension_regenerate_password" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Elenco, operation: "ui.manage.queues_list", route: "POST /api/queues_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Lettura, operation: "ui.manage.queue_get", route: "POST /api/queue_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_blockers", route: "POST /api/queue_blockers" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_member_options", route: "POST /api/queue_member_options" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_create", route: "POST /api/queue_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_update", route: "POST /api/queue_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_delete", route: "POST /api/queue_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Elenco, operation: "ui.manage.trunks_list", route: "POST /api/trunks_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Lettura, operation: "ui.manage.trunk_get", route: "POST /api/trunk_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_blockers", route: "POST /api/trunk_blockers" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_form_options", route: "POST /api/trunk_form_options" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_create", route: "POST /api/trunk_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_update", route: "POST /api/trunk_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_delete", route: "POST /api/trunk_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_request_approval", route: "POST /api/trunk_request_approval" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.outbound_routes_list", route: "POST /api/outbound_routes_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "ui.manage.outbound_route_get", route: "POST /api/outbound_route_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_route_options", route: "POST /api/outbound_route_options" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_route_create", route: "POST /api/outbound_route_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_route_update", route: "POST /api/outbound_route_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_route_delete", route: "POST /api/outbound_route_delete" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.outbound_route_move", route: "POST /api/outbound_route_move" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "ui.manage.inbound_routes_list", route: "POST /api/inbound_routes_list" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "ui.manage.inbound_route_get", route: "POST /api/inbound_route_get" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.inbound_route_options", route: "POST /api/inbound_route_options" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.inbound_route_create", route: "POST /api/inbound_route_create" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.inbound_route_update", route: "POST /api/inbound_route_update" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.inbound_route_delete", route: "POST /api/inbound_route_delete" }
}

/// Percorsi di `paths` (le pagine dell'app) senza una voce in [`UI_PAGES`].
pub fn undeclared_pages(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| !UI_PAGES.iter().any(|page| page.path == path.as_str()))
        .cloned()
        .collect()
}

/// Server function registrate (inventario di `server_fn`, lo stesso che
/// `leptos_routes_with_context` monta nel router) senza una voce in
/// [`UI_SERVER_FNS`]. Ordinate per percorso.
pub fn undeclared_server_fns() -> Vec<String> {
    let mut naked: Vec<String> = leptos::server_fn::axum::server_fn_paths()
        .map(|(path, _method)| path)
        .filter(|path| declared_server_fn(path).is_none())
        .map(str::to_string)
        .collect();
    naked.sort();
    naked.dedup();
    naked
}

pub(crate) fn declared_server_fn(path: &str) -> Option<&'static UiServerFn> {
    UI_SERVER_FNS.iter().find(|function| function.path == path)
}

/// Esito negativo di un controllo d'accesso della UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAuthError {
    /// Nessuna sessione valida per quel tenant (o per la piattaforma):
    /// le pagine rimandano al login, le server function rispondono 401.
    Unauthenticated,
    /// Sessione valida senza il permesso richiesto: 403.
    Forbidden,
    /// Sessione limitata (password da cambiare) fuori dalle
    /// [`crate::auth::PASSWORD_CHANGE_ROUTES`]: le pagine portano alla
    /// pagina del cambio, le server function rispondono 403.
    PasswordChangeRequired,
    /// Errore interno (MongoDB): 500, dettagli solo nel log.
    Internal,
}

/// Utente del tenant autorizzato da [`authorize_tenant`]; la guardia lo
/// aggiunge alle estensioni della richiesta.
#[derive(Debug, Clone)]
pub struct TenantUser {
    pub user_id: String,
    pub username: String,
    pub tenant: TenantSlug,
}

/// Sessione del tenant `tenant` → ruoli effettivi → breakglass → livello.
///
/// La sessione è cercata nel database del tenant indicato: il cookie di un
/// altro tenant non vi esiste e dà `Unauthenticated`, come un tenant
/// inesistente o non attivo e un utente cancellato.
///
/// Si chiama dentro una server function: la sessione limitata vale solo per
/// la server function della richiesta ([`server_fn_route`]).
pub async fn authorize_tenant(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    required: RequiredPermission,
) -> Result<TenantUser, UiAuthError> {
    let route = server_fn_route();
    let (user, principal) = authenticate_tenant(state, tenant, jar, Some(route.pair())).await?;
    check_permission(&principal.roles, principal.elevated, required)
        .map_err(|_| UiAuthError::Forbidden)?;
    Ok(user)
}

/// Come [`authorize_tenant`] (senza controllo se `required` è `None`), con
/// i livelli dei moduli dell'utente per la navigazione della pagina
/// ([`ui_permissions`]).
/// `route` è la rotta della richiesta per la sessione limitata (`None`:
/// solo l'identità, per la TUI dopo il login).
async fn authorize_tenant_page(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    required: Option<RequiredPermission>,
    route: Option<(&str, &str)>,
) -> Result<(TenantUser, yggdrasil_ui::server::Permissions), UiAuthError> {
    authorize_tenant_page_with_password(state, tenant, jar, required, route)
        .await
        .map(|(user, permissions, _)| (user, permissions))
}

/// Come [`authorize_tenant_page`], con lo stato della password della
/// sessione (limitata: da cambiare), per la pagina del cambio.
async fn authorize_tenant_page_with_password(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    required: Option<RequiredPermission>,
    route: Option<(&str, &str)>,
) -> Result<
    (
        TenantUser,
        yggdrasil_ui::server::Permissions,
        yggdrasil_ui::server::PasswordChange,
    ),
    UiAuthError,
> {
    let (user, principal) = authenticate_tenant(state, tenant, jar, route).await?;
    if let Some(required) = required {
        check_permission(&principal.roles, principal.elevated, required)
            .map_err(|_| UiAuthError::Forbidden)?;
    }
    Ok((
        user,
        ui_permissions(&principal.roles, principal.elevated),
        yggdrasil_ui::server::PasswordChange {
            required: principal.must_change_password,
        },
    ))
}

/// Livelli dei moduli della UI con la stessa valutazione di
/// [`check_permission`]: con il breakglass attivo `Scrittura` ovunque,
/// altrimenti il massimo dei ruoli effettivi.
pub fn ui_permissions(roles: &[Role], elevated: bool) -> yggdrasil_ui::server::Permissions {
    let level = |module| {
        let level = if elevated {
            Level::Scrittura
        } else {
            effective_level(roles, module)
        };
        match level {
            Level::Nessuno => AccessLevel::Nessuno,
            Level::Elenco => AccessLevel::Elenco,
            Level::Lettura => AccessLevel::Lettura,
            Level::Scrittura => AccessLevel::Scrittura,
        }
    };
    yggdrasil_ui::server::Permissions {
        stato: level(Module::Stato),
        extensions: level(Module::Extensions),
        queues: level(Module::Queues),
        trunks: level(Module::Trunks),
        routes: level(Module::Routes),
        active_calls: level(Module::ActiveCalls),
        cdr: level(Module::Cdr),
        sounds: level(Module::Sounds),
        ivr: level(Module::Ivr),
        ring_groups: level(Module::RingGroups),
        parking: level(Module::Parking),
        paging: level(Module::Paging),
        voicemail: level(Module::Voicemail),
        conferences: level(Module::Conferences),
        call_recordings: level(Module::CallRecordings),
        phones: level(Module::Phones),
        contacts: level(Module::Contacts),
        users: level(Module::Users),
        applications: level(Module::Applications),
        personal_tokens: level(Module::PersonalTokens),
        presence: level(Module::Presence),
        web_cti: level(Module::WebCti),
    }
}

/// Come [`authorize_tenant`] senza il controllo del permesso: utente
/// autenticato di quel tenant (accesso `TenantSession`). Anche questa si
/// chiama dentro una server function.
pub async fn authenticate_tenant_session(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
) -> Result<TenantUser, UiAuthError> {
    let route = server_fn_route();
    authenticate_tenant(state, tenant, jar, Some(route.pair()))
        .await
        .map(|(user, _)| user)
}

/// Metodo e percorso della server function della richiesta corrente (dal
/// contesto di Leptos), per la sessione limitata. Senza contesto un
/// percorso vuoto, che nessuna rotta ammessa contiene (rifiuto).
fn server_fn_route() -> ServerFnRoute {
    match use_context::<axum::http::request::Parts>() {
        Some(parts) => ServerFnRoute {
            method: parts.method.as_str().to_string(),
            path: parts.uri.path().to_string(),
        },
        None => ServerFnRoute {
            method: String::new(),
            path: String::new(),
        },
    }
}

/// Rotta di una server function: metodo e percorso.
struct ServerFnRoute {
    method: String,
    path: String,
}

impl ServerFnRoute {
    fn pair(&self) -> (&str, &str) {
        (&self.method, &self.path)
    }
}

/// Sessione del cookie per il tenant `tenant` → utente e principale. Con
/// `route` (metodo e percorso della rotta) una sessione limitata vale solo
/// sulle [`crate::auth::PASSWORD_CHANGE_ROUTES`] (`PasswordChangeRequired`
/// altrove); senza, si cerca solo l'identità.
async fn authenticate_tenant(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    route: Option<(&str, &str)>,
) -> Result<(TenantUser, crate::auth::TenantPrincipal), UiAuthError> {
    let Ok(slug) = TenantSlug::parse(tenant) else {
        return Err(UiAuthError::Unauthenticated);
    };
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err(UiAuthError::Unauthenticated);
    };
    match get_tenant(&state.mongo, &slug).await {
        Ok(Some(document)) if document.status == TenantStatus::Active => {}
        Ok(_) => return Err(UiAuthError::Unauthenticated),
        Err(error) => return Err(internal(error)),
    }
    let db = state.mongo.tenant(&slug);
    let Some(principal) = tenant_principal(state, &slug, &db, cookie.value())
        .await
        .map_err(|_| UiAuthError::Internal)?
    else {
        return Err(UiAuthError::Unauthenticated);
    };
    if let Some((method, path)) = route
        && principal.must_change_password
        && !crate::auth::password_change_route(method, path)
    {
        return Err(UiAuthError::PasswordChangeRequired);
    }
    let Some(user) = db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": &principal.user_id })
        .await
        .map_err(internal)?
    else {
        return Err(UiAuthError::Unauthenticated);
    };
    Ok((
        TenantUser {
            user_id: user.user_id,
            username: user.username,
            tenant: slug,
        },
        principal,
    ))
}

/// Utente e livelli dei moduli ([`ui_permissions`], gli stessi ruoli
/// effettivi della guardia) della sessione del tenant nel cookie di `jar`:
/// l'identità mostrata dal canale locale della TUI dopo il login.
pub async fn tenant_identity(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
) -> Result<(TenantUser, yggdrasil_ui::server::Permissions), UiAuthError> {
    authorize_tenant_page(state, tenant, jar, None, None).await
}

/// Amministratore e nome utente della sessione di piattaforma nel cookie di
/// `jar` (come [`authorize_platform`]).
pub async fn platform_identity(
    state: &AppState,
    jar: &SignedCookieJar,
) -> Result<(PlatformAdminId, String), UiAuthError> {
    authenticate_platform(state, jar).await
}

/// Sessione di piattaforma valida di un amministratore che esiste ancora →
/// id dell'amministratore. Una sessione rimasta dopo la cancellazione
/// dell'amministratore vale come nessuna sessione (`Unauthenticated`).
/// Usata dalla guardia (pagine e server function), da [`require_platform`]
/// e dal middleware [`crate::platform_auth::authenticate_platform_admin`].
pub async fn authorize_platform(
    state: &AppState,
    jar: &SignedCookieJar,
) -> Result<PlatformAdminId, UiAuthError> {
    authenticate_platform(state, jar)
        .await
        .map(|(admin, _)| admin)
}

/// Come [`authorize_platform`], con il nome utente dell'amministratore (per
/// la barra superiore delle pagine).
async fn authenticate_platform(
    state: &AppState,
    jar: &SignedCookieJar,
) -> Result<(PlatformAdminId, String), UiAuthError> {
    let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) else {
        return Err(UiAuthError::Unauthenticated);
    };
    let control = state.mongo.control();
    let Some(session) = validate_session(&control, PLATFORM_SESSIONS_COLLECTION, cookie.value())
        .await
        .map_err(internal)?
    else {
        return Err(UiAuthError::Unauthenticated);
    };
    let Some(admin) = control
        .collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
        .find_one(doc! { "_id": &session.subject_id })
        .await
        .map_err(internal)?
    else {
        return Err(UiAuthError::Unauthenticated);
    };
    Ok((PlatformAdminId(session.subject_id), admin.username))
}

/// Controllo d'accesso all'inizio di una server function con accesso
/// `Tenant(..)`: [`authorize_tenant`] con lo stato dell'app (contesto di
/// Leptos) e i cookie della richiesta. In caso di rifiuto imposta lo stato
/// HTTP della risposta (401, 403, 503) e restituisce un errore con un
/// messaggio in italiano, senza dettagli interni.
pub async fn require_tenant(
    tenant: &str,
    required: RequiredPermission,
) -> Result<TenantUser, ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    authorize_tenant(&state, tenant, &jar, required)
        .await
        .map_err(|error| server_fn_rejection(error, login))
}

/// Come [`require_tenant`], con i livelli dei moduli dell'utente
/// ([`ui_permissions`]): per le server function che mostrano parti di altri
/// moduli solo a chi li può aprire (i riquadri della dashboard).
pub async fn require_tenant_with_permissions(
    tenant: &str,
    required: RequiredPermission,
) -> Result<(TenantUser, yggdrasil_ui::server::Permissions), ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    let route = server_fn_route();
    authorize_tenant_page(&state, tenant, &jar, Some(required), Some(route.pair()))
        .await
        .map_err(|error| server_fn_rejection(error, login))
}

/// Come [`require_tenant`] senza permesso: utente autenticato del tenant
/// (accesso `TenantSession`).
pub async fn require_tenant_session(tenant: &str) -> Result<TenantUser, ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    authenticate_tenant_session(&state, tenant, &jar)
        .await
        .map_err(|error| server_fn_rejection(error, login))
}

/// Come [`require_tenant_session`], per le server function che lavorano sui
/// dati dell'utente stesso (accesso `TenantSelf`): stato dell'app, contesto
/// del tenant e id dell'utente della sessione, che è l'unico proprietario
/// ammesso dei dati personali.
pub async fn require_tenant_self(
    tenant: &str,
) -> Result<(AppState, TenantContext, String), ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    let user = authenticate_tenant_session(&state, tenant, &jar)
        .await
        .map_err(|error| server_fn_rejection(error, login))?;
    let context = TenantContext {
        db: state.mongo.tenant(&user.tenant),
        slug: user.tenant,
    };
    Ok((state, context, user.user_id))
}

/// Come [`require_tenant_self`], con il principale della sessione (ruoli
/// assegnati e breakglass): i token personali costruiscono da lì chi agisce
/// (`services::actor::Actor::tenant`, senza il breakglass) per le funzioni
/// aperte a ogni utente del tenant (accesso `TenantSelf`).
pub async fn require_tenant_self_principal(
    tenant: &str,
) -> Result<(AppState, TenantContext, crate::auth::TenantPrincipal), ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    let route = server_fn_route();
    let (user, principal) = authenticate_tenant(&state, tenant, &jar, Some(route.pair()))
        .await
        .map_err(|error| server_fn_rejection(error, login))?;
    let context = TenantContext {
        db: state.mongo.tenant(&user.tenant),
        slug: user.tenant,
    };
    Ok((state, context, principal))
}

/// Come [`require_tenant`], con il contesto del tenant e il principale
/// della sessione (ruoli assegnati e breakglass): per i servizi che
/// costruiscono chi agisce (`services::actor::Actor::tenant`, senza il
/// breakglass).
pub async fn require_tenant_principal(
    tenant: &str,
    required: RequiredPermission,
) -> Result<(AppState, TenantContext, crate::auth::TenantPrincipal), ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    let route = server_fn_route();
    let (user, principal) = authenticate_tenant(&state, tenant, &jar, Some(route.pair()))
        .await
        .map_err(|error| server_fn_rejection(error, login))?;
    check_permission(&principal.roles, principal.elevated, required)
        .map_err(|_| server_fn_rejection(UiAuthError::Forbidden, login))?;
    let context = TenantContext {
        db: state.mongo.tenant(&user.tenant),
        slug: user.tenant,
    };
    Ok((state, context, principal))
}

/// Guardia delle server function della Web CTI (accesso
/// `Tenant(WEB_CTI_SCRITTURA)`): stato dell'app, contesto del tenant e
/// principale della sessione. L'interno non è qui: ogni funzione lo legge in
/// quella richiesta con `services::cti::own_extension`, mai da un argomento.
pub async fn require_web_cti(
    tenant: &str,
) -> Result<(AppState, TenantContext, crate::auth::TenantPrincipal), ServerFnError> {
    require_tenant_principal(tenant, WEB_CTI_SCRITTURA).await
}

/// Come [`require_tenant_self`], con il token della sessione della
/// richiesta: il cambio della propria password chiude le altre sessioni e
/// tiene questa.
pub async fn require_tenant_self_session(
    tenant: &str,
) -> Result<(AppState, TenantContext, String, String), ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    let user = authenticate_tenant_session(&state, tenant, &jar)
        .await
        .map_err(|error| server_fn_rejection(error, login))?;
    let token = jar
        .get(SESSION_COOKIE_NAME)
        .map(|cookie| {
            yggdrasil_auth::session::split_session_cookie(cookie.value())
                .1
                .to_string()
        })
        .ok_or_else(|| server_fn_rejection(UiAuthError::Unauthenticated, login))?;
    let context = TenantContext {
        db: state.mongo.tenant(&user.tenant),
        slug: user.tenant,
    };
    Ok((state, context, user.user_id, token))
}

/// Come [`require_tenant`], per le server function di piattaforma.
pub async fn require_platform() -> Result<PlatformAdminId, ServerFnError> {
    let (state, jar) = server_fn_request(LoginPage::Platform).await?;
    authorize_platform(&state, &jar)
        .await
        .map_err(|error| server_fn_rejection(error, LoginPage::Platform))
}

/// Pagina di login verso cui un form senza JavaScript torna con l'errore.
#[derive(Debug, Clone, Copy)]
pub enum LoginPage<'a> {
    /// Login del tenant indicato (argomento della server function); uno
    /// slug non valido porta a `/`, che rimanda al login del tenant di
    /// default.
    Tenant(&'a str),
    /// Login della piattaforma.
    Platform,
    /// Wizard di setup (`/setup`), con il percorso della server function
    /// del passo che ha dato l'errore.
    Setup(&'a str),
}

impl<'a> LoginPage<'a> {
    fn path(self) -> String {
        match self {
            LoginPage::Tenant(tenant) => match TenantSlug::parse(tenant) {
                Ok(slug) => format!("/{}/login", slug.as_str()),
                Err(_) => "/".to_string(),
            },
            LoginPage::Platform => "/platform/login".to_string(),
            LoginPage::Setup(_) => crate::setup::SETUP_PATH_PREFIX.to_string(),
        }
    }

    /// Server function del form di quella pagina: l'errore nell'URL porta
    /// questo percorso (`__path`), perché la pagina lo mostra solo se è il
    /// suo (`ServerAction` confronta il percorso).
    fn form_function(self) -> &'a str {
        match self {
            LoginPage::Tenant(_) => "/api/tenant_login",
            LoginPage::Platform => "/api/platform_login",
            LoginPage::Setup(function) => function,
        }
    }
}

/// Stato dell'app (contesto di Leptos) e cookie firmati della richiesta di
/// una server function; `login` è la pagina a cui torna un form senza
/// JavaScript se manca qualcosa.
pub(crate) async fn server_fn_request(
    login: LoginPage<'_>,
) -> Result<(AppState, SignedCookieJar), ServerFnError> {
    let Some(state) = use_context::<AppState>() else {
        tracing::error!("AppState assente dal contesto della server function");
        return Err(server_fn_rejection(UiAuthError::Internal, login));
    };
    let jar = leptos_axum::extract_with_state::<SignedCookieJar, AppState>(&state)
        .await
        .map_err(|error| server_fn_rejection(internal(error), login))?;
    Ok((state, jar))
}

fn server_fn_rejection(error: UiAuthError, login: LoginPage<'_>) -> ServerFnError {
    let (status, message) = match error {
        UiAuthError::Unauthenticated => (StatusCode::UNAUTHORIZED, SESSION_MISSING),
        UiAuthError::Forbidden | UiAuthError::PasswordChangeRequired => {
            (StatusCode::FORBIDDEN, ACCESS_DENIED)
        }
        UiAuthError::Internal => (StatusCode::SERVICE_UNAVAILABLE, SERVICE_UNAVAILABLE),
    };
    server_fn_failure(status, message, login)
}

/// Messaggi d'errore verso il browser: quelli che la UI mostra
/// (`yggdrasil_ui::server::KNOWN_ERROR_MESSAGES`), senza dettagli interni.
pub use yggdrasil_ui::server::{ACCESS_DENIED, SERVICE_UNAVAILABLE, SESSION_MISSING};

/// La richiesta della server function è il POST di un form HTML senza
/// JavaScript (accetta `text/html`), non una chiamata del client WASM.
pub(crate) fn plain_form_post() -> bool {
    use_context::<axum::http::request::Parts>().is_some_and(|parts| accepts_html(&parts.headers))
}

/// Richiesta a una server function partita da un'altra origine (CSRF, per
/// esempio un form di un altro sito che invia il login con le credenziali
/// dell'attaccante: il cookie `SameSite=Strict` della risposta verrebbe
/// comunque memorizzato).
///
/// - `Sec-Fetch-Site` presente e diverso da `same-origin` e `none`: sì.
/// - `Origin` presente e con host:porta diversi da quelli della richiesta
///   (`Host`, altrimenti l'autorità dell'URI), oppure non interpretabile
///   (`null`): sì.
/// - Nessuno dei due (client che non sono browser, test): no.
pub fn cross_site_request(request: &Request) -> bool {
    cross_site_headers(request.headers(), request.uri())
}

/// [`cross_site_request`] su intestazioni e URI già estratti: per gli handler
/// POST che accettano un form fuori dalla guardia (login esistenti, passi del
/// wizard).
pub fn cross_site_headers(headers: &axum::http::HeaderMap, uri: &axum::http::Uri) -> bool {
    if let Some(site) = headers.get("sec-fetch-site")
        && !matches!(site.to_str(), Ok("same-origin" | "none"))
    {
        return true;
    }
    let Some(origin) = headers.get(header::ORIGIN) else {
        return false;
    };
    let Some((scheme, origin_authority)) = origin
        .to_str()
        .ok()
        .and_then(|origin| origin.parse::<axum::http::Uri>().ok())
        .and_then(|uri| {
            let scheme = uri.scheme_str()?.to_ascii_lowercase();
            let authority = uri.authority()?.as_str().to_ascii_lowercase();
            Some((scheme, authority))
        })
    else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .map(str::to_ascii_lowercase)
        .or_else(|| {
            uri.authority()
                .map(|authority| authority.as_str().to_ascii_lowercase())
        });
    let Some(host) = host else {
        return true;
    };
    let default_port = match scheme.as_str() {
        "https" => ":443",
        "http" => ":80",
        _ => return true,
    };
    let strip = |authority: &str| {
        authority
            .strip_suffix(default_port)
            .unwrap_or(authority)
            .to_string()
    };
    strip(&origin_authority) != strip(&host)
}

fn accepts_html(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/html"))
}

/// Errore di una server function con il suo stato HTTP e un messaggio in
/// italiano (uno di `KNOWN_ERROR_MESSAGES`).
///
/// - Dal client: lo stato (401, 403, 503…), il client legge il messaggio.
/// - Da un form senza JavaScript: 303 verso la pagina `login` con l'errore
///   nell'URL (`__path`, `__err`), che la pagina mostra. Non si usa il
///   `Referer`, che può mancare o venire da un'altra pagina, e non lo stato
///   d'errore, che al posto del redirect mostrerebbe una pagina vuota.
pub(crate) fn server_fn_failure(
    status: StatusCode,
    message: &str,
    login: LoginPage<'_>,
) -> ServerFnError {
    let error: ServerFnError = ServerFnError::ServerError(message.to_string());
    let Some(options) = use_context::<leptos_axum::ResponseOptions>() else {
        tracing::error!("ResponseOptions assente dal contesto della server function");
        return error;
    };
    let parts = use_context::<axum::http::request::Parts>();
    let form = parts
        .as_ref()
        .is_some_and(|parts| accepts_html(&parts.headers));
    if !form {
        options.set_status(status);
        return error;
    }
    match error_location(message, login) {
        Some(location) => {
            options.insert_header(header::LOCATION, location);
            options.set_status(StatusCode::SEE_OTHER);
        }
        None => {
            tracing::error!("redirect d'errore non costruibile per {}", login.path());
            options.set_status(status);
        }
    }
    error
}

/// `Location` della pagina `login` con l'errore `message` nell'URL
/// (`__path`, `__err`), nel formato che `ServerAction` legge nell'SSR.
fn error_location(message: &str, login: LoginPage<'_>) -> Option<axum::http::HeaderValue> {
    let error: ServerFnError = ServerFnError::ServerError(message.to_string());
    let base = format!("http://localhost{}", login.path());
    let url = leptos::server_fn::error::ServerFnUrlError::new(login.form_function(), error)
        .to_url(&base)
        .ok()?;
    let location = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };
    axum::http::HeaderValue::from_str(&location).ok()
}

/// Aggiunge alla risposta della server function i `Set-Cookie` di `jar`
/// (cookie aggiunti o rimossi, firmati con la chiave di `AppState`).
pub(crate) fn set_response_cookies(jar: SignedCookieJar) {
    let Some(options) = use_context::<leptos_axum::ResponseOptions>() else {
        tracing::error!("ResponseOptions assente dal contesto della server function");
        return;
    };
    let response = jar.into_response();
    for value in response.headers().get_all(header::SET_COOKIE) {
        options.append_header(header::SET_COOKIE, value.clone());
    }
}

/// Redirect dopo una server function riuscita: 303 verso `path` per un form
/// senza JavaScript; per il client `Location` più l'header di server_fn
/// (`serverfnredirect`), con cui il client naviga verso `path`.
pub(crate) fn redirect_after(path: &str) {
    let Some(options) = use_context::<leptos_axum::ResponseOptions>() else {
        tracing::error!("ResponseOptions assente dal contesto della server function");
        return;
    };
    let Ok(location) = axum::http::HeaderValue::from_str(path) else {
        tracing::error!("percorso di redirect non valido: {path}");
        return;
    };
    options.insert_header(header::LOCATION, location);
    if plain_form_post() {
        options.set_status(StatusCode::SEE_OTHER);
    } else {
        options.insert_header(
            axum::http::HeaderName::from_static(leptos::server_fn::redirect::REDIRECT_HEADER),
            axum::http::HeaderValue::from_static(""),
        );
    }
}

/// Ramo della guardia per una server function dichiarata: con accesso
/// `PlatformSession` verifica la sessione (401 senza, 503 se MongoDB non
/// risponde) e restituisce l'amministratore; le altre passano (`None`).
pub async fn server_fn_access(
    state: &AppState,
    jar: &SignedCookieJar,
    function: &UiServerFn,
) -> Result<Option<PlatformAdminId>, StatusCode> {
    match function.access {
        UiAccess::PlatformSession => match authorize_platform(state, jar).await {
            Ok(admin) => Ok(Some(admin)),
            Err(UiAuthError::Internal) => Err(StatusCode::SERVICE_UNAVAILABLE),
            Err(
                UiAuthError::Unauthenticated
                | UiAuthError::Forbidden
                | UiAuthError::PasswordChangeRequired,
            ) => Err(StatusCode::UNAUTHORIZED),
        },
        // Il router di questa guardia è quello della modalità normale: il
        // wizard di setup non esiste più.
        UiAccess::SetupMode => Err(StatusCode::FORBIDDEN),
        UiAccess::Public | UiAccess::Tenant(_) | UiAccess::TenantSession | UiAccess::TenantSelf => {
            Ok(None)
        }
    }
}

fn internal(error: impl std::fmt::Display) -> UiAuthError {
    tracing::error!("errore interno: {error}");
    UiAuthError::Internal
}

/// Guardia delle pagine e delle server function della UI, montata con
/// `route_layer` da [`crate::ui::router`]: il percorso della rotta
/// (`MatchedPath`, per esempio `/{tenant}/`) si cerca in [`UI_PAGES`].
///
/// - Pagina con un metodo diverso da GET/HEAD: 405.
/// - Segmento `{tenant}` non canonico (percent-encoding, non UTF-8) o non
///   valido come slug: 404 temato, mai nel `Location`.
/// - `Public`: passa.
/// - `PlatformSession`: senza sessione 303 verso `/platform/login`.
/// - `Tenant(..)`: senza sessione per quel tenant 303 verso `/{t}/login`;
///   senza permesso 403 con la pagina "Accesso negato".
/// - MongoDB che non risponde: 503 con la pagina "Servizio non disponibile".
/// - Server function dichiarata in [`UI_SERVER_FNS`]: [`server_fn_access`].
///   Qualunque altro percorso: 403 e un errore nel log.
pub async fn ui_guard(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    request: Request,
    next: Next,
) -> Response {
    let Some(path) = request
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| matched.as_str().to_string())
    else {
        tracing::error!("guardia della UI senza percorso della rotta");
        return forbidden_response();
    };
    let Some(page) = UI_PAGES.iter().find(|page| page.path == path) else {
        let Some(function) = declared_server_fn(&path) else {
            tracing::error!("percorso della UI senza permesso dichiarato: {path}");
            return forbidden_response();
        };
        if cross_site_request(&request) {
            tracing::warn!("server function {path} chiamata da un'altra origine: rifiutata");
            return forbidden_response();
        }
        let mut request = request;
        return match server_fn_access(&state, &jar, function).await {
            Ok(admin) => {
                if let Some(admin) = admin {
                    request.extensions_mut().insert(admin);
                }
                next.run(request).await
            }
            // Form senza JavaScript (per esempio "Esci" con la sessione
            // scaduta): al login con l'errore, non una pagina 401 vuota.
            Err(StatusCode::UNAUTHORIZED) if accepts_html(request.headers()) => {
                match error_location(SESSION_MISSING, LoginPage::Platform) {
                    Some(location) => {
                        (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response()
                    }
                    None => Redirect::to("/platform/login").into_response(),
                }
            }
            // Form senza JavaScript verso il wizard fuori dalla modalità
            // setup: 303 con l'errore nell'URL, come le altre server function.
            Err(StatusCode::FORBIDDEN) if accepts_html(request.headers()) => {
                match error_location(ACCESS_DENIED, LoginPage::Setup(function.path)) {
                    Some(location) => {
                        (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response()
                    }
                    None => forbidden_response(),
                }
            }
            Err(status) => status.into_response(),
        };
    };

    // Le pagine rispondono solo a GET (e HEAD). La guardia avvolge anche il
    // 405 del router: senza questo controllo `POST /{t}/` riceverebbe il
    // redirect al login invece di 405.
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response();
    }

    let (mut parts, body) = request.into_parts();
    let tenant = match tenant_segment(&mut parts, &state).await {
        Ok(tenant) => tenant,
        Err(()) => return not_found_response(),
    };
    let mut request = Request::from_parts(parts, body);

    match page.access {
        UiAccess::Public => next.run(request).await,
        // Wizard di setup in modalità normale: la piattaforma è già
        // inizializzata, si torna alla pagina iniziale.
        UiAccess::SetupMode => Redirect::to("/").into_response(),
        UiAccess::PlatformSession => {
            let (admin, name) = match authenticate_platform(&state, &jar).await {
                Ok(admin) => admin,
                Err(error) => return rejection(error, "/platform/login"),
            };
            request.extensions_mut().insert(admin);
            request
                .extensions_mut()
                .insert(yggdrasil_ui::server::CurrentUser { name });
            next.run(request).await
        }
        UiAccess::Tenant(_) | UiAccess::TenantSession | UiAccess::TenantSelf => {
            let Some(slug) = tenant else {
                tracing::error!("pagina del tenant senza segmento {{tenant}}: {path}");
                return forbidden_response();
            };
            let required = match page.access {
                UiAccess::Tenant(required) => Some(required),
                _ => None,
            };
            let outcome = authorize_tenant_page_with_password(
                &state,
                slug.as_str(),
                &jar,
                required,
                // HEAD vale come GET (la guardia serve entrambi).
                Some(("GET", &path)),
            )
            .await;
            match outcome {
                Ok((user, permissions, password)) => {
                    request.extensions_mut().insert(password);
                    request
                        .extensions_mut()
                        .insert(yggdrasil_ui::server::CurrentUser {
                            name: user.username.clone(),
                        });
                    request.extensions_mut().insert(permissions);
                    request.extensions_mut().insert(user);
                    next.run(request).await
                }
                // Sessione limitata: alla pagina del cambio della password.
                Err(UiAuthError::PasswordChangeRequired) => {
                    Redirect::to(&format!("/{}/password", slug.as_str())).into_response()
                }
                Err(error) => rejection(error, &format!("/{}/login", slug.as_str())),
            }
        }
    }
}

/// Slug del segmento `{tenant}` della rotta, se c'è. `Err` (→ 404) se il
/// segmento non è canonico — il primo segmento grezzo dell'URI differisce
/// da quello decodificato (`/%61cme/`), oppure non è UTF-8 valido
/// (`/%FF/`) — o non è uno slug valido. Sono richieste del client, non
/// errori del server: al più un log `debug`.
async fn tenant_segment(
    parts: &mut axum::http::request::Parts,
    state: &AppState,
) -> Result<Option<TenantSlug>, ()> {
    let params = match RawPathParams::from_request_parts(parts, state).await {
        Ok(params) => params,
        Err(rejection) => {
            tracing::debug!("segmento del percorso non valido: {rejection}");
            return Err(());
        }
    };
    let Some(decoded) = params
        .iter()
        .find(|(name, _)| *name == "tenant")
        .map(|(_, value)| value.to_string())
    else {
        return Ok(None);
    };
    let raw = parts.uri.path().split('/').nth(1).unwrap_or_default();
    if raw != decoded {
        tracing::debug!("segmento del tenant non canonico: {raw}");
        return Err(());
    }
    TenantSlug::parse(&decoded).map(Some).map_err(|_| ())
}

/// `GET /`: 303 verso il login del tenant di default (il più vecchio tenant
/// attivo, come `resolve_tenant`), altrimenti verso il login della
/// piattaforma. Dichiarata in [`UI_PAGES`] come pagina pubblica.
pub async fn root_redirect(State(state): State<AppState>) -> Response {
    match yggdrasil_db::default_tenant(&state.mongo).await {
        Ok(Some(document)) => match TenantSlug::parse(&document.slug) {
            Ok(slug) => Redirect::to(&format!("/{}/login", slug.as_str())).into_response(),
            Err(error) => {
                tracing::error!("slug del tenant di default non valido: {error}");
                Redirect::to("/platform/login").into_response()
            }
        },
        Ok(None) => Redirect::to("/platform/login").into_response(),
        Err(error) => {
            tracing::error!("errore interno: {error}");
            unavailable_response()
        }
    }
}

fn rejection(error: UiAuthError, login: &str) -> Response {
    match error {
        UiAuthError::Unauthenticated => Redirect::to(login).into_response(),
        UiAuthError::Forbidden | UiAuthError::PasswordChangeRequired => forbidden_response(),
        UiAuthError::Internal => unavailable_response(),
    }
}

/// 403 con la pagina temata "Accesso negato" ([`yggdrasil_ui::forbidden_document`]).
pub fn forbidden_response() -> Response {
    let html = yggdrasil_ui::render_ssr(|| yggdrasil_ui::forbidden_document().to_html());
    document_response(StatusCode::FORBIDDEN, html)
}

/// 404 con la pagina temata "Pagina non trovata"
/// ([`yggdrasil_ui::not_found_document`]): documento statico, mai `App`
/// (che renderizzerebbe la pagina protetta aggirando la guardia).
pub fn not_found_response() -> Response {
    let html = yggdrasil_ui::render_ssr(|| yggdrasil_ui::not_found_document().to_html());
    document_response(StatusCode::NOT_FOUND, html)
}

/// 503 con la pagina temata "Servizio non disponibile"
/// ([`yggdrasil_ui::unavailable_document`]); il dettaglio resta nel log.
pub fn unavailable_response() -> Response {
    let html = yggdrasil_ui::render_ssr(|| yggdrasil_ui::unavailable_document().to_html());
    document_response(StatusCode::SERVICE_UNAVAILABLE, html)
}

fn document_response(status: StatusCode, html: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_acl::GrantEntry;

    fn role(grants: &[(Module, Level)]) -> Role {
        Role {
            slug: "ruolo".to_string(),
            name: "ruolo".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        }
    }

    /// `PersonalTokens` segue i ruoli come ogni altro modulo.
    #[test]
    fn personal_tokens_level_follows_the_roles() {
        let permissions = ui_permissions(
            &[role(&[(Module::PersonalTokens, Level::Scrittura)])],
            false,
        );
        assert_eq!(permissions.personal_tokens, AccessLevel::Scrittura);
        assert_eq!(
            ui_permissions(&[], false).personal_tokens,
            AccessLevel::Nessuno
        );
    }

    /// `WebCti` segue i ruoli come ogni altro modulo e `Scrittura` è l'unico
    /// livello che la pagina riconosce (lo decide `Permissions` della UI).
    #[test]
    fn web_cti_level_follows_the_roles() {
        let permissions = ui_permissions(&[role(&[(Module::WebCti, Level::Scrittura)])], false);
        assert_eq!(permissions.web_cti, AccessLevel::Scrittura);
        assert_eq!(ui_permissions(&[], false).web_cti, AccessLevel::Nessuno);
    }

    /// Le 15 server function della Web CTI hanno ciascuna la propria voce
    /// `ui.cti.<azione>`, con `WebCti: Scrittura`, e nessuna prende il numero
    /// dell'interno come argomento.
    #[test]
    fn cti_server_fns_declared() {
        let cti: Vec<&UiServerFn> = UI_SERVER_FNS
            .iter()
            .filter(|function| function.operation.starts_with("ui.cti."))
            .collect();
        assert_eq!(cti.len(), 16);
        for function in &cti {
            let action = function.operation.trim_start_matches("ui.cti.");
            // `ui_webrtc_config` (12b) non ha il prefisso `ui_cti_`.
            let expected = if action == "webrtc_config" {
                "/api/ui_webrtc_config".to_string()
            } else {
                format!("/api/ui_cti_{action}")
            };
            assert_eq!(function.path, expected);
            assert!(
                matches!(
                    function.access,
                    UiAccess::Tenant(required)
                        if required.module == Module::WebCti && required.level == Level::Scrittura
                ),
                "{}",
                function.operation
            );
            assert!(function.probe_body.starts_with("tenant=acme"));
            for forbidden in ["number=", "extension=", "ext="] {
                assert!(
                    !function.probe_body.contains(forbidden),
                    "{}",
                    function.operation
                );
            }
        }
        assert_eq!(WEB_CTI_SCRITTURA.module, Module::WebCti);
        assert_eq!(WEB_CTI_SCRITTURA.level, Level::Scrittura);
    }

    /// Breakglass attivo: `Scrittura` su ogni modulo, anche senza ruoli.
    #[test]
    fn breakglass_grants_scrittura_everywhere() {
        let permissions = ui_permissions(&[], true);
        assert_eq!(
            permissions,
            yggdrasil_ui::server::Permissions::all(AccessLevel::Scrittura)
        );
        let permissions = ui_permissions(&[role(&[(Module::Stato, Level::Elenco)])], true);
        assert_eq!(
            permissions,
            yggdrasil_ui::server::Permissions::all(AccessLevel::Scrittura)
        );
    }

    /// Ruoli misti: per ogni modulo il livello più alto fra i ruoli; i moduli
    /// senza grant restano `Nessuno`.
    #[test]
    fn mixed_roles_take_the_highest_level_per_module() {
        let roles = [
            role(&[
                (Module::Extensions, Level::Elenco),
                (Module::Routes, Level::Scrittura),
            ]),
            role(&[
                (Module::Extensions, Level::Lettura),
                (Module::Queues, Level::Elenco),
                (Module::Routes, Level::Nessuno),
            ]),
        ];
        assert_eq!(
            ui_permissions(&roles, false),
            yggdrasil_ui::server::Permissions {
                stato: AccessLevel::Nessuno,
                extensions: AccessLevel::Lettura,
                queues: AccessLevel::Elenco,
                trunks: AccessLevel::Nessuno,
                routes: AccessLevel::Scrittura,
                active_calls: AccessLevel::Nessuno,
                cdr: AccessLevel::Nessuno,
                sounds: AccessLevel::Nessuno,
                ivr: AccessLevel::Nessuno,
                ring_groups: AccessLevel::Nessuno,
                parking: AccessLevel::Nessuno,
                paging: AccessLevel::Nessuno,
                voicemail: AccessLevel::Nessuno,
                conferences: AccessLevel::Nessuno,
                call_recordings: AccessLevel::Nessuno,
                phones: AccessLevel::Nessuno,
                contacts: AccessLevel::Nessuno,
                users: AccessLevel::Nessuno,
                applications: AccessLevel::Nessuno,
                personal_tokens: AccessLevel::Nessuno,
                presence: AccessLevel::Nessuno,
                web_cti: AccessLevel::Nessuno,
            }
        );
        assert_eq!(
            ui_permissions(&[], false),
            yggdrasil_ui::server::Permissions::default()
        );
    }
}
