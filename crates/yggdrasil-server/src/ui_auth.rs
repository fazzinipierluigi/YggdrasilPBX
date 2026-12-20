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
use yggdrasil_db::TenantSlug;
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
    /// sessione con [`crate::ui_manage::tenant_guard`], mai da un argomento.
    /// Distinto da `TenantSession`, che resta del solo logout.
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
///   chiama [`crate::ui_manage::tenant_guard`] (con il permesso, o senza per
///   `TenantSession` e `TenantSelf`).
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

/// Tabella delle server function della UI: per ogni voce genera la
/// [`UiServerFn`] e, per le voci `Tenant(PERM)`, la [`PermissionDeclaration`]
/// dell'inventario dei permessi, con l'operazione della voce, la rotta
/// `"POST " + path` e il modulo e il livello di `PERM`. Il permesso si
/// scrive così una volta sola (S1-04); il test
/// `ui_server_fns_match_declarations` controlla la corrispondenza.
///
/// Voce: `{ path: "/api/x", access: Tenant(PERM), op: "ui.manage.x", probe: "tenant=acme" }`,
/// con `access` uno dei casi di [`UiAccess`] (`Public`, `PlatformSession`,
/// `Tenant(..)`, `TenantSession`, `TenantSelf`, `SetupMode`).
macro_rules! ui_server_fns {
    (
        $(#[$meta:meta])*
        $vis:vis const $name:ident = [
            $({
                path: $path:literal,
                access: $access:ident $(($permission:expr))?,
                op: $operation:literal,
                probe: $probe:literal $(,)?
            }),* $(,)?
        ];
    ) => {
        $(#[$meta])*
        $vis const $name: &[UiServerFn] = &[
            $(UiServerFn {
                path: $path,
                access: UiAccess::$access $(($permission))?,
                operation: $operation,
                probe_body: $probe,
            },)*
        ];
        $(ui_server_fns!(@declaration $path, $operation, $access $(($permission))?);)*
    };
    (@declaration $path:literal, $operation:literal, Tenant($permission:expr)) => {
        inventory::submit! {
            PermissionDeclaration {
                module: $permission.module,
                level: $permission.level,
                operation: $operation,
                route: concat!("POST ", $path),
            }
        }
    };
    (@declaration $path:literal, $operation:literal, $access:ident) => {};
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
        path: "/platform/admin/script-approvals",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_script_approvals",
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
    // Portafoglio credenziali (Fase 5, pezzo 1): elenco con `Vault: Elenco`;
    // le scritture le controllano le server function.
    UiPage {
        path: "/{tenant}/admin/vault",
        access: UiAccess::Tenant(crate::ui_vault::VAULT_ELENCO),
        operation: "ui.vault",
    },
    // Attuatori (Fase 5, pezzo 2): elenco con `Actuators: Elenco`, pagina di
    // un attuatore con `Lettura`; le scritture le controllano le server
    // function.
    UiPage {
        path: "/{tenant}/admin/actuators",
        access: UiAccess::Tenant(crate::ui_actuators::ACTUATORS_ELENCO),
        operation: "ui.actuators",
    },
    UiPage {
        path: "/{tenant}/admin/actuators/{id}",
        access: UiAccess::Tenant(crate::ui_actuators::ACTUATORS_LETTURA),
        operation: "ui.actuator_detail",
    },
    // Instradamenti dinamici (Fase 5, pezzo 3): elenco con `DynamicRoutes:
    // Elenco`, pagina di un instradamento (dall'id o dal nome) con
    // `Lettura`; le scritture le controllano le server function.
    UiPage {
        path: "/{tenant}/admin/dynamic-routes",
        access: UiAccess::Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_ELENCO),
        operation: "ui.dynamic_routes",
    },
    UiPage {
        path: "/{tenant}/admin/dynamic-routes/{id}",
        access: UiAccess::Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_LETTURA),
        operation: "ui.dynamic_route_detail",
    },
    // Script (Fase 5, pezzo 4a): elenco con `Scripts: Elenco`, pagina di uno
    // script (anche `new`) con `Lettura`; le scritture le controllano le
    // server function.
    UiPage {
        path: "/{tenant}/admin/scripts",
        access: UiAccess::Tenant(crate::ui_scripts::SCRIPTS_ELENCO),
        operation: "ui.scripts",
    },
    UiPage {
        path: "/{tenant}/admin/scripts/{id}",
        access: UiAccess::Tenant(crate::ui_scripts::SCRIPTS_LETTURA),
        operation: "ui.script_detail",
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

ui_server_fns! {
    /// Server function della UI (`yggdrasil_ui::server`). Login: pubblico. Logout:
    /// la sessione che chiude (del tenant indicato o della piattaforma). Stato del
    /// sistema: `Stato: Lettura` del tenant (o la piattaforma, vedi la voce).
    /// Wizard di setup (`/setup/api/*`): solo in modalità setup.
    pub const UI_SERVER_FNS = [
        {
            path: "/api/tenant_login",
            access: Public,
            op: "ui.tenant_session_create",
            probe: "tenant=acme&username=sonda&password=sonda",
        },
        {
            path: "/api/tenant_logout",
            access: TenantSession,
            op: "ui.tenant_session_delete",
            probe: "tenant=acme",
        },
        {
            path: "/api/platform_login",
            access: Public,
            op: "ui.platform_session_create",
            probe: "username=sonda&password=sonda",
        },
        {
            path: "/api/platform_logout",
            access: PlatformSession,
            op: "ui.platform_session_delete",
            probe: "",
        },
        {
            path: "/api/tenant_system_status",
            access: Tenant(STATO_LETTURA),
            op: "ui.tenant_system_status",
            probe: "tenant=acme",
        },
        {
            path: "/api/platform_system_status",
            access: PlatformSession,
            op: "ui.platform_system_status",
            probe: "",
        },
        {
            path: "/setup/api/setup_create_platform_admin",
            access: SetupMode,
            op: "ui.setup_platform_admin_create",
            probe: "display_name=Sonda&username=sonda&email=&password=password123",
        },
        {
            path: "/setup/api/setup_create_tenant",
            access: SetupMode,
            op: "ui.setup_tenant_create",
            probe: "tenant_slug=sonda&tenant_name=Sonda&display_name=Sonda&username=sonda&email=&password=password123",
        },
        {
            path: "/setup/api/setup_save_config",
            access: SetupMode,
            op: "ui.setup_config_save",
            probe: "",
        },
        // Pagine degli interni e delle code: elenco `Elenco`, dettaglio
        // `Lettura`, modifiche (e dati che servono solo a modificare) `Scrittura`.
        {
            path: "/api/extensions_list",
            access: Tenant(crate::ui_extensions::EXTENSIONS_ELENCO),
            op: "ui.manage.extensions_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/extension_get",
            access: Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
            op: "ui.manage.extension_get",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/extension_status",
            access: Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
            op: "ui.manage.extension_status",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/extension_blockers",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_blockers",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/extension_create",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_create",
            probe: "tenant=acme&number=100&display_name=Sonda&outbound_caller_id=",
        },
        {
            path: "/api/extension_update",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_update",
            probe: "tenant=acme&number=100&display_name=Sonda&outbound_caller_id=",
        },
        {
            path: "/api/extension_delete",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_delete",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/extension_regenerate_password",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_regenerate_password",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/queues_list",
            access: Tenant(crate::ui_queues::QUEUES_ELENCO),
            op: "ui.manage.queues_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/queue_get",
            access: Tenant(crate::ui_queues::QUEUES_LETTURA),
            op: "ui.manage.queue_get",
            probe: "tenant=acme&number=500",
        },
        {
            path: "/api/queue_blockers",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_blockers",
            probe: "tenant=acme&number=500",
        },
        {
            path: "/api/queue_member_options",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_member_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/queue_create",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_create",
            probe: "tenant=acme&number=500&display_name=Sonda&strategy=ring_all&members=100",
        },
        {
            path: "/api/queue_update",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_update",
            probe: "tenant=acme&number=500&display_name=Sonda&strategy=ring_all&members=100",
        },
        {
            path: "/api/queue_delete",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_delete",
            probe: "tenant=acme&number=500",
        },
        // Dispositivi e reperibilità degli interni e postazioni condivise: tutto
        // con `Extensions: Scrittura`.
        // Audio, IVR, ring group, operatori e follow-me (Fase 2, pezzo 3).
        {
            path: "/api/sounds_list",
            access: Tenant(crate::ui_call_apps::SOUNDS_ELENCO),
            op: "ui.manage.sounds_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/sound_get",
            access: Tenant(crate::ui_call_apps::SOUNDS_ELENCO),
            op: "ui.manage.sound_get",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/sound_create",
            access: Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
            op: "ui.manage.sound_create",
            probe: "tenant=acme&name=sonda&description=&phone_code=",
        },
        {
            path: "/api/sound_update",
            access: Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
            op: "ui.manage.sound_update",
            probe: "tenant=acme&name=sonda&description=&phone_code=",
        },
        {
            path: "/api/sound_delete",
            access: Tenant(crate::ui_call_apps::SOUNDS_SCRITTURA),
            op: "ui.manage.sound_delete",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/ivrs_list",
            access: Tenant(crate::ui_call_apps::IVR_ELENCO),
            op: "ui.manage.ivrs_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/ivr_get",
            access: Tenant(crate::ui_call_apps::IVR_ELENCO),
            op: "ui.manage.ivr_get",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/ivr_options",
            access: Tenant(crate::ui_call_apps::IVR_SCRITTURA),
            op: "ui.manage.ivr_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/ivr_save",
            access: Tenant(crate::ui_call_apps::IVR_SCRITTURA),
            op: "ui.manage.ivr_save",
            probe: "tenant=acme&creating=true&payload=%7B%7D",
        },
        {
            path: "/api/ivr_delete",
            access: Tenant(crate::ui_call_apps::IVR_SCRITTURA),
            op: "ui.manage.ivr_delete",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/ring_groups_list",
            access: Tenant(crate::ui_call_apps::RING_GROUPS_ELENCO),
            op: "ui.manage.ring_groups_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/ring_group_get",
            access: Tenant(crate::ui_call_apps::RING_GROUPS_ELENCO),
            op: "ui.manage.ring_group_get",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/ring_group_options",
            access: Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
            op: "ui.manage.ring_group_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/ring_group_save",
            access: Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
            op: "ui.manage.ring_group_save",
            probe: "tenant=acme&creating=true&payload=%7B%7D",
        },
        {
            path: "/api/ring_group_delete",
            access: Tenant(crate::ui_call_apps::RING_GROUPS_SCRITTURA),
            op: "ui.manage.ring_group_delete",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/queue_app_get",
            access: Tenant(crate::ui_queues::QUEUES_LETTURA),
            op: "ui.manage.queue_app_get",
            probe: "tenant=acme&number=500",
        },
        {
            path: "/api/queue_app_options",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_app_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/queue_app_save",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_app_save",
            probe: "tenant=acme&number=500&payload=%7B%7D",
        },
        {
            path: "/api/queue_live",
            access: Tenant(crate::ui_queues::QUEUES_ELENCO),
            op: "ui.manage.queue_live",
            probe: "tenant=acme&number=500",
        },
        {
            path: "/api/queue_agent_action",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.queue_agent_action",
            probe: "tenant=acme&number=500&extension=100&action=login",
        },
        {
            path: "/api/follow_me_get",
            access: Tenant(crate::ui_extensions::EXTENSIONS_ELENCO),
            op: "ui.manage.follow_me_get",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/follow_me_options",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.follow_me_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/follow_me_save",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.follow_me_save",
            probe: "tenant=acme&number=100&payload=%7B%7D",
        },
        {
            path: "/api/follow_me_clear",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.follow_me_clear",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/follow_me_set_active",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.follow_me_set_active",
            probe: "tenant=acme&number=100&active=true",
        },
        {
            path: "/api/presence_list",
            access: Tenant(crate::ui_presence::PRESENCE_ELENCO),
            op: "ui.manage.presence_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/presence_get",
            access: Tenant(crate::ui_presence::PRESENCE_LETTURA),
            op: "ui.manage.presence_get",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/presence_set_dnd",
            access: Tenant(crate::ui_presence::PRESENCE_SCRITTURA),
            op: "ui.manage.presence_set_dnd",
            probe: "tenant=acme&number=100&dnd=true",
        },
        {
            path: "/api/presence_set_status",
            access: Tenant(crate::ui_presence::PRESENCE_SCRITTURA),
            op: "ui.manage.presence_set_status",
            probe: "tenant=acme&number=100&status=away",
        },
        {
            path: "/api/voicemail_box_get",
            access: Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
            op: "ui.manage.voicemail_box_get",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/voicemail_box_save",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.voicemail_box_save",
            probe: "tenant=acme&number=100&payload=%7B%7D",
        },
        {
            path: "/api/voicemail_box_clear_pin",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.voicemail_box_clear_pin",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/voicemail_boxes_list",
            access: Tenant(crate::ui_voicemail::VOICEMAIL_ELENCO),
            op: "ui.manage.voicemail_boxes_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/voicemail_messages",
            access: Tenant(crate::ui_voicemail::VOICEMAIL_ELENCO),
            op: "ui.manage.voicemail_messages",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/voicemail_message_move",
            access: Tenant(crate::ui_voicemail::VOICEMAIL_SCRITTURA),
            op: "ui.manage.voicemail_message_move",
            probe: "tenant=acme&number=100&folder=inbox&index=0&id=x&target=old",
        },
        {
            path: "/api/voicemail_message_delete",
            access: Tenant(crate::ui_voicemail::VOICEMAIL_SCRITTURA),
            op: "ui.manage.voicemail_message_delete",
            probe: "tenant=acme&number=100&folder=inbox&index=0&id=x",
        },
        {
            path: "/api/conference_rooms_list",
            access: Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
            op: "ui.manage.conference_rooms_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/conference_room_get",
            access: Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
            op: "ui.manage.conference_room_get",
            probe: "tenant=acme&number=800",
        },
        {
            path: "/api/conference_room_save",
            access: Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
            op: "ui.manage.conference_room_save",
            probe: "tenant=acme&creating=true&payload=%7B%7D",
        },
        {
            path: "/api/conference_room_delete",
            access: Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
            op: "ui.manage.conference_room_delete",
            probe: "tenant=acme&number=800",
        },
        {
            path: "/api/conference_live",
            access: Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
            op: "ui.manage.conference_live",
            probe: "tenant=acme&number=800",
        },
        {
            path: "/api/conference_participant_command",
            access: Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
            op: "ui.manage.conference_participant_command",
            probe: "tenant=acme&number=800&channel=c1&command=mute",
        },
        {
            path: "/api/conference_room_command",
            access: Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
            op: "ui.manage.conference_room_command",
            probe: "tenant=acme&number=800&command=lock",
        },
        {
            path: "/api/email_settings_get",
            access: Tenant(crate::ui_call_apps::CDR_LETTURA),
            op: "ui.manage.email_settings_get",
            probe: "tenant=acme",
        },
        {
            path: "/api/smtp_save",
            access: Tenant(crate::ui_call_apps::CDR_SCRITTURA),
            op: "ui.manage.smtp_save",
            probe: "tenant=acme&payload=%7B%7D",
        },
        {
            path: "/api/smtp_clear",
            access: Tenant(crate::ui_call_apps::CDR_SCRITTURA),
            op: "ui.manage.smtp_clear",
            probe: "tenant=acme",
        },
        {
            path: "/api/smtp_test",
            access: Tenant(crate::ui_call_apps::CDR_SCRITTURA),
            op: "ui.manage.smtp_test",
            probe: "tenant=acme",
        },
        {
            path: "/api/email_template_save",
            access: Tenant(crate::ui_call_apps::CDR_SCRITTURA),
            op: "ui.manage.email_template_save",
            probe: "tenant=acme&subject=x&body=y",
        },
        {
            path: "/api/parking_lots_list",
            access: Tenant(crate::ui_call_services::PARKING_ELENCO),
            op: "ui.manage.parking_lots_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/parking_lot_get",
            access: Tenant(crate::ui_call_services::PARKING_ELENCO),
            op: "ui.manage.parking_lot_get",
            probe: "tenant=acme&name=principale",
        },
        {
            path: "/api/parking_lot_options",
            access: Tenant(crate::ui_call_services::PARKING_SCRITTURA),
            op: "ui.manage.parking_lot_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/parking_lot_save",
            access: Tenant(crate::ui_call_services::PARKING_SCRITTURA),
            op: "ui.manage.parking_lot_save",
            probe: "tenant=acme&creating=true&payload=%7B%7D",
        },
        {
            path: "/api/parking_lot_delete",
            access: Tenant(crate::ui_call_services::PARKING_SCRITTURA),
            op: "ui.manage.parking_lot_delete",
            probe: "tenant=acme&name=principale",
        },
        {
            path: "/api/parking_live",
            access: Tenant(crate::ui_call_services::PARKING_ELENCO),
            op: "ui.manage.parking_live",
            probe: "tenant=acme&name=principale",
        },
        {
            path: "/api/page_groups_list",
            access: Tenant(crate::ui_call_services::PAGING_ELENCO),
            op: "ui.manage.page_groups_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/page_group_get",
            access: Tenant(crate::ui_call_services::PAGING_ELENCO),
            op: "ui.manage.page_group_get",
            probe: "tenant=acme&name=tutti",
        },
        {
            path: "/api/page_group_options",
            access: Tenant(crate::ui_call_services::PAGING_SCRITTURA),
            op: "ui.manage.page_group_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/page_group_save",
            access: Tenant(crate::ui_call_services::PAGING_SCRITTURA),
            op: "ui.manage.page_group_save",
            probe: "tenant=acme&creating=true&payload=%7B%7D",
        },
        {
            path: "/api/page_group_delete",
            access: Tenant(crate::ui_call_services::PAGING_SCRITTURA),
            op: "ui.manage.page_group_delete",
            probe: "tenant=acme&name=tutti",
        },
        {
            path: "/api/secretary_filter_get",
            access: Tenant(crate::ui_extensions::EXTENSIONS_ELENCO),
            op: "ui.manage.secretary_filter_get",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/secretary_filter_save",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.secretary_filter_save",
            probe: "tenant=acme&number=100&payload=%7B%7D",
        },
        {
            path: "/api/secretary_filter_clear",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.secretary_filter_clear",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/secretary_filter_set_active",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.secretary_filter_set_active",
            probe: "tenant=acme&number=100&active=true",
        },
        {
            path: "/api/trunk_foreign_cli_set",
            access: Tenant(crate::ui_call_apps::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_foreign_cli_set",
            probe: "tenant=acme&name=sonda&accepts=true",
        },
        {
            path: "/api/tenant_language_get",
            access: Tenant(crate::ui_call_apps::CDR_LETTURA),
            op: "ui.manage.tenant_language_get",
            probe: "tenant=acme",
        },
        {
            path: "/api/tenant_language_set",
            access: Tenant(crate::ui_call_apps::CDR_SCRITTURA),
            op: "ui.manage.tenant_language_set",
            probe: "tenant=acme&language=it",
        },
        {
            path: "/api/inbound_route_refused",
            access: Tenant(crate::ui_routes::ROUTES_LETTURA),
            op: "ui.manage.inbound_route_refused",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/extension_form_options",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_form_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/extension_save",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_save",
            probe: "tenant=acme&number=100&display_name=Sonda&outbound_caller_id=&class_of_service=&max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false",
        },
        {
            path: "/api/extension_set_pin",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_set_pin",
            probe: "tenant=acme&number=100&pin=1234",
        },
        {
            path: "/api/extension_clear_pin",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_clear_pin",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/desk_login",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.desk_login",
            probe: "tenant=acme&desk=200&user=100",
        },
        {
            path: "/api/desk_logout",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.desk_logout",
            probe: "tenant=acme&desk=200",
        },
        // Classi di servizio: elenco e dettaglio `Routes: Elenco`, modifiche (e
        // rotte da proporre) `Routes: Scrittura`.
        {
            path: "/api/classes_list",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.classes_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/class_get",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.class_get",
            probe: "tenant=acme&name=base",
        },
        {
            path: "/api/class_route_options",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.class_route_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/class_create",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.class_create",
            probe: "tenant=acme&name=base&description=&allowed_routes=",
        },
        {
            path: "/api/class_update",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.class_update",
            probe: "tenant=acme&name=base&description=&allowed_routes=",
        },
        {
            path: "/api/class_delete",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.class_delete",
            probe: "tenant=acme&name=base",
        },
        // Pagine di trunk e rotte: elenco `Elenco`, dettaglio `Lettura`,
        // modifiche (e dati che servono solo a modificare) `Scrittura`.
        {
            path: "/api/trunks_list",
            access: Tenant(crate::ui_trunks::TRUNKS_ELENCO),
            op: "ui.manage.trunks_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/trunk_get",
            access: Tenant(crate::ui_trunks::TRUNKS_LETTURA),
            op: "ui.manage.trunk_get",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/trunk_form_options",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_form_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/trunk_blockers",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_blockers",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/trunk_create",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_create",
            probe: "tenant=acme&name=sonda&display_name=Sonda&host=sip.example.it&port=5060&auth_mode=registration&username=sonda&password=sonda&caller_id=",
        },
        {
            path: "/api/trunk_update",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_update",
            probe: "tenant=acme&name=sonda&display_name=Sonda&host=sip.example.it&port=5060&auth_mode=registration&username=sonda&password=&caller_id=",
        },
        {
            path: "/api/trunk_delete",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_delete",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/trunk_request_approval",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_request_approval",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/outbound_routes_list",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.outbound_routes_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/outbound_route_get",
            access: Tenant(crate::ui_routes::ROUTES_LETTURA),
            op: "ui.manage.outbound_route_get",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/outbound_route_options",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_route_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/outbound_route_create",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_route_create",
            probe: "tenant=acme&name=sonda&priority=10&pattern=_0X.&strip=0&prepend=&trunk=sonda&caller_id=",
        },
        {
            path: "/api/outbound_route_update",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_route_update",
            probe: "tenant=acme&name=sonda&priority=10&pattern=_0X.&strip=0&prepend=&trunk=sonda&caller_id=",
        },
        {
            path: "/api/outbound_route_delete",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_route_delete",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/outbound_route_move",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_route_move",
            probe: "tenant=acme&name=sonda&direction=up",
        },
        {
            path: "/api/inbound_routes_list",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.inbound_routes_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/inbound_route_get",
            access: Tenant(crate::ui_routes::ROUTES_LETTURA),
            op: "ui.manage.inbound_route_get",
            probe: "tenant=acme&name=sonda",
        },
        {
            path: "/api/inbound_route_options",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.inbound_route_options",
            probe: "tenant=acme",
        },
        {
            path: "/api/inbound_route_create",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.inbound_route_create",
            probe: "tenant=acme&name=sonda&trunk=sonda&did=any&destination_type=extension&destination_number=100",
        },
        {
            path: "/api/inbound_route_update",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.inbound_route_update",
            probe: "tenant=acme&name=sonda&trunk=sonda&did=any&destination_type=extension&destination_number=100",
        },
        {
            path: "/api/inbound_route_delete",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.inbound_route_delete",
            probe: "tenant=acme&name=sonda",
        },
        // Chiamate attive e dashboard: i canali del tenant con `ActiveCalls:
        // Elenco`; i conteggi con `Stato: Lettura` come la dashboard (ogni
        // riquadro solo con `Elenco` sul suo modulo).
        {
            path: "/api/active_calls_list",
            access: Tenant(crate::ui_calls::ACTIVE_CALLS_ELENCO),
            op: "ui.manage.active_calls_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/tenant_dashboard_counts",
            access: Tenant(STATO_LETTURA),
            op: "ui.tenant_dashboard_counts",
            probe: "tenant=acme",
        },
        // Piattaforma: chiamate di tutti i tenant, conteggi, trunk IP.
        {
            path: "/api/platform_active_calls",
            access: PlatformSession,
            op: "ui.platform.active_calls",
            probe: "",
        },
        {
            path: "/api/platform_dashboard_counts",
            access: PlatformSession,
            op: "ui.platform.dashboard_counts",
            probe: "",
        },
        {
            path: "/api/platform_ip_trunks",
            access: PlatformSession,
            op: "ui.platform.ip_trunks",
            probe: "",
        },
        {
            path: "/api/platform_trunk_approve",
            access: PlatformSession,
            op: "ui.platform.trunk_approve",
            probe: "tenant=acme&name=sonda&host=203.0.113.1&port=5060",
        },
        {
            path: "/api/platform_trunk_reject",
            access: PlatformSession,
            op: "ui.platform.trunk_reject",
            probe: "tenant=acme&name=sonda&host=203.0.113.1&port=5060&reason=",
        },
        {
            path: "/api/platform_trunk_revoke",
            access: PlatformSession,
            op: "ui.platform.trunk_revoke",
            probe: "tenant=acme&name=sonda&host=203.0.113.1&port=5060&reason=",
        },
        // Approvazioni degli script (Fase 5, pezzo 4b).
        {
            path: "/api/platform_script_approvals",
            access: PlatformSession,
            op: "ui.platform.script_approvals",
            probe: "tab=pending&after=",
        },
        {
            path: "/api/platform_script_approval",
            access: PlatformSession,
            op: "ui.platform.script_approval",
            probe: "id=000000000000000000000000",
        },
        {
            path: "/api/platform_script_approve",
            access: PlatformSession,
            op: "ui.platform.script_approve",
            probe: "id=000000000000000000000000&note=",
        },
        {
            path: "/api/platform_script_refuse",
            access: PlatformSession,
            op: "ui.platform.script_refuse",
            probe: "id=000000000000000000000000&note=no",
        },
        {
            path: "/api/platform_script_revoke",
            access: PlatformSession,
            op: "ui.platform.script_revoke",
            probe: "id=000000000000000000000000&note=",
        },
        {
            path: "/api/platform_security_networks",
            access: PlatformSession,
            op: "ui.platform.security_networks",
            probe: "",
        },
        {
            path: "/api/platform_security_network_add",
            access: PlatformSession,
            op: "ui.platform.security_network_add",
            probe: "network=203.0.113.0%2F24&zone=fidata&note=",
        },
        {
            path: "/api/platform_security_network_remove",
            access: PlatformSession,
            op: "ui.platform.security_network_remove",
            probe: "network=203.0.113.0%2F24",
        },
        {
            path: "/api/platform_security_access_set",
            access: PlatformSession,
            op: "ui.platform.security_access_set",
            probe: "service=sip&access=tutti",
        },
        {
            path: "/api/platform_security_bans",
            access: PlatformSession,
            op: "ui.platform.security_bans",
            probe: "",
        },
        {
            path: "/api/platform_security_ban_add",
            access: PlatformSession,
            op: "ui.platform.security_ban_add",
            probe: "ip=203.0.113.9&duration_s=3600&scope=tutti",
        },
        {
            path: "/api/platform_security_ban_remove",
            access: PlatformSession,
            op: "ui.platform.security_ban_remove",
            probe: "id=000000000000000000000000",
        },
        {
            path: "/api/platform_security_settings_save",
            access: PlatformSession,
            op: "ui.platform.security_settings_save",
            probe: "sip_password_enabled=true&sip_password_threshold=10&sip_password_window=10&sip_scan_enabled=true&sip_scan_threshold=10&sip_scan_window=10&web_login_enabled=true&web_login_threshold=10&web_login_window=10&ban_base_min=15&ban_max_min=1440&recidive_min=1440",
        },
        {
            path: "/api/platform_security_events",
            access: PlatformSession,
            op: "ui.platform.security_events",
            probe: "",
        },
        {
            path: "/api/platform_security_check",
            access: PlatformSession,
            op: "ui.platform.security_check",
            probe: "",
        },
        // Backup della piattaforma (Fase 2, pezzo 8): la chiave di recupero solo
        // con la conferma del dialogo.
        {
            path: "/api/platform_backup_status",
            access: PlatformSession,
            op: "ui.platform.backup_status",
            probe: "",
        },
        {
            path: "/api/platform_backup_settings_save",
            access: PlatformSession,
            op: "ui.platform.backup_settings_save",
            probe: "pianificato=true&ora=02%3A30&conserva=7&includi_segreterie=true",
        },
        {
            path: "/api/platform_backup_run",
            access: PlatformSession,
            op: "ui.platform.backup_run",
            probe: "",
        },
        {
            path: "/api/platform_backup_delete",
            access: PlatformSession,
            op: "ui.platform.backup_delete",
            probe: "nome=yggdrasil-20200101-000000-manuale.yggbak",
        },
        {
            path: "/api/platform_backup_restore",
            access: PlatformSession,
            op: "ui.platform.backup_restore",
            probe: "nome=yggdrasil-20200101-000000-manuale.yggbak&tenant=acme&conferma=acme",
        },
        {
            path: "/api/platform_backup_key_saved",
            access: PlatformSession,
            op: "ui.platform.backup_key_saved",
            probe: "salvata=false",
        },
        {
            path: "/api/platform_backup_reveal_key",
            access: PlatformSession,
            op: "ui.platform.backup_reveal_key",
            probe: "conferma=",
        },
        // Registro chiamate: ricerca e vista con `Cdr: Lettura` (numeri completi
        // solo con anche `PersonalData: Lettura`, controllato dalla funzione);
        // impostazioni del tenant in lettura con `Cdr: Lettura`, in modifica con
        // `Cdr: Scrittura`.
        {
            path: "/api/cdr_search",
            access: Tenant(crate::ui_cdr::CDR_LETTURA),
            op: "ui.manage.cdr_search",
            probe: "tenant=acme&number=&from=&to=&direction=&outcome=&page=0",
        },
        {
            path: "/api/cdr_set_view",
            access: Tenant(crate::ui_cdr::CDR_LETTURA),
            op: "ui.manage.cdr_set_view",
            probe: "tenant=acme&view=Table",
        },
        {
            path: "/api/cdr_clear_view",
            access: Tenant(crate::ui_cdr::CDR_LETTURA),
            op: "ui.manage.cdr_clear_view",
            probe: "tenant=acme",
        },
        {
            path: "/api/cdr_view_settings",
            access: Tenant(crate::ui_cdr::CDR_LETTURA),
            op: "ui.manage.cdr_view_settings",
            probe: "tenant=acme",
        },
        // Vista del percorso predefinita del tenant: un'impostazione del
        // registro, si cambia con `Cdr: Scrittura` come le altre.
        {
            path: "/api/cdr_set_default_view",
            access: Tenant(crate::ui_cdr::CDR_SCRITTURA),
            op: "ui.manage.cdr_set_default_view",
            probe: "tenant=acme&view=Table",
        },
        {
            path: "/api/tenant_settings_get",
            access: Tenant(crate::ui_cdr::CDR_LETTURA),
            op: "ui.manage.tenant_settings_get",
            probe: "tenant=acme",
        },
        {
            path: "/api/tenant_settings_update",
            access: Tenant(crate::ui_cdr::CDR_SCRITTURA),
            op: "ui.manage.tenant_settings_update",
            probe: "tenant=acme&retention_months=3&mask_external_names=on&default_country=IT",
        },
        // Orari, regole delle rotte, listini e limite dei trunk, fuso orario
        // (Fase 2, pezzo 2): vedere con `Elenco` (listino `Trunks: Lettura`,
        // fuso `Cdr: Lettura`), modificare con `Scrittura`.
        {
            path: "/api/schedules_list",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.schedules_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/schedule_get",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.schedule_get",
            probe: "tenant=acme&name=ufficio",
        },
        {
            path: "/api/schedule_preview",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.schedule_preview",
            probe: "tenant=acme&name=ufficio",
        },
        {
            path: "/api/schedule_create",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.schedule_create",
            probe: "tenant=acme&name=ufficio&description=&rules=%5B%5D",
        },
        {
            path: "/api/schedule_update",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.schedule_update",
            probe: "tenant=acme&name=ufficio&description=&rules=%5B%5D",
        },
        {
            path: "/api/schedule_delete",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.schedule_delete",
            probe: "tenant=acme&name=ufficio",
        },
        {
            path: "/api/schedule_create_holidays",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.schedule_create_holidays",
            probe: "tenant=acme&name=festivita",
        },
        {
            path: "/api/inbound_route_rules",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.inbound_route_rules",
            probe: "tenant=acme&name=principale",
        },
        {
            path: "/api/inbound_rules_set",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.inbound_rules_set",
            probe: "tenant=acme&name=principale&rules=%5B%5D",
        },
        {
            path: "/api/inbound_rules_reorder",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.inbound_rules_reorder",
            probe: "tenant=acme&name=principale&rules=%5B%5D",
        },
        {
            path: "/api/outbound_route_rules",
            access: Tenant(crate::ui_routes::ROUTES_ELENCO),
            op: "ui.manage.outbound_route_rules",
            probe: "tenant=acme&name=nazionali",
        },
        {
            path: "/api/outbound_rules_set",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_rules_set",
            probe: "tenant=acme&name=nazionali&rules=%5B%5D",
        },
        {
            path: "/api/outbound_rules_reorder",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_rules_reorder",
            probe: "tenant=acme&name=nazionali&rules=%5B%5D",
        },
        {
            path: "/api/outbound_fallback_set",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.outbound_fallback_set",
            probe: "tenant=acme&name=nazionali&trunks=sede&strategy=ordered",
        },
        {
            path: "/api/trunk_pricing",
            access: Tenant(crate::ui_trunks::TRUNKS_LETTURA),
            op: "ui.manage.trunk_pricing",
            probe: "tenant=acme&name=sede",
        },
        {
            path: "/api/trunk_tariff_set",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_tariff_set",
            probe: "tenant=acme&name=sede&tariff=%5B%5D",
        },
        {
            path: "/api/trunk_limit_set",
            access: Tenant(crate::ui_trunks::TRUNKS_SCRITTURA),
            op: "ui.manage.trunk_limit_set",
            probe: "tenant=acme&name=sede&max_channels=",
        },
        {
            path: "/api/tenant_timezone_get",
            access: Tenant(crate::ui_cdr::CDR_LETTURA),
            op: "ui.manage.tenant_timezone_get",
            probe: "tenant=acme",
        },
        {
            path: "/api/tenant_timezone_set",
            access: Tenant(crate::ui_cdr::CDR_SCRITTURA),
            op: "ui.manage.tenant_timezone_set",
            probe: "tenant=acme&timezone=Europe%2FRome",
        },
        {
            path: "/api/recordings_list",
            access: Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
            op: "ui.manage.recordings_list",
            probe: "tenant=acme&number=&from=&to=&extension=&origin=&page=0",
        },
        {
            path: "/api/recording_delete",
            access: Tenant(crate::ui_recordings::CALL_RECORDINGS_SCRITTURA),
            op: "ui.manage.recording_delete",
            probe: "tenant=acme&id=x",
        },
        {
            path: "/api/recording_settings_get",
            access: Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
            op: "ui.manage.recording_settings_get",
            probe: "tenant=acme",
        },
        {
            path: "/api/recording_retention_preview",
            access: Tenant(crate::ui_recordings::CALL_RECORDINGS_SCRITTURA),
            op: "ui.manage.recording_retention_preview",
            probe: "tenant=acme&days=30",
        },
        {
            path: "/api/recording_settings_save",
            access: Tenant(crate::ui_recordings::CALL_RECORDINGS_SCRITTURA),
            op: "ui.manage.recording_settings_save",
            probe: "tenant=acme&days=30&announce_sound=",
        },
        {
            path: "/api/cdr_call_recordings",
            access: Tenant(crate::ui_recordings::CALL_RECORDINGS_LETTURA),
            op: "ui.manage.cdr_call_recordings",
            probe: "tenant=acme&call_id=x",
        },
        {
            path: "/api/record_route_get",
            access: Tenant(crate::ui_routes::ROUTES_LETTURA),
            op: "ui.manage.record_route_get",
            probe: "tenant=acme&direction=inbound&name=x",
        },
        {
            path: "/api/record_route_save",
            access: Tenant(crate::ui_routes::ROUTES_SCRITTURA),
            op: "ui.manage.record_route_save",
            probe: "tenant=acme&direction=inbound&name=x&payload=%7B%7D",
        },
        {
            path: "/api/record_queue_get",
            access: Tenant(crate::ui_queues::QUEUES_LETTURA),
            op: "ui.manage.record_queue_get",
            probe: "tenant=acme&number=800",
        },
        {
            path: "/api/record_queue_save",
            access: Tenant(crate::ui_queues::QUEUES_SCRITTURA),
            op: "ui.manage.record_queue_save",
            probe: "tenant=acme&number=800&payload=%7B%7D",
        },
        {
            path: "/api/record_extension_get",
            access: Tenant(crate::ui_extensions::EXTENSIONS_LETTURA),
            op: "ui.manage.record_extension_get",
            probe: "tenant=acme&number=100",
        },
        {
            path: "/api/record_extension_save",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.record_extension_save",
            probe: "tenant=acme&number=100&payload=%7B%7D",
        },
        {
            path: "/api/record_room_get",
            access: Tenant(crate::ui_voicemail::CONFERENCES_ELENCO),
            op: "ui.manage.record_room_get",
            probe: "tenant=acme&number=800",
        },
        {
            path: "/api/record_room_save",
            access: Tenant(crate::ui_voicemail::CONFERENCES_SCRITTURA),
            op: "ui.manage.record_room_save",
            probe: "tenant=acme&number=800&payload=%7B%7D",
        }, // Telefoni e provisioning del tenant (modulo `Phones`).
        {
            path: "/api/phones_list",
            access: Tenant(crate::ui_phones::PHONES_ELENCO),
            op: "ui.manage.phones_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_get",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_get",
            probe: "tenant=acme&mac=805ec0aa1601",
        },
        {
            path: "/api/phone_connect_url",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_connect_url",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_choices",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_choices",
            probe: "tenant=acme&mac=",
        },
        {
            path: "/api/phone_create",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_create",
            probe: "tenant=acme&mac=805ec0aa1601&vendor=yealink&model=T54W&extension=&transport=udp&label=",
        },
        {
            path: "/api/phone_update",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_update",
            probe: "tenant=acme&mac=805ec0aa1601&vendor=yealink&model=T54W&extension=&transport=udp&label=",
        },
        {
            path: "/api/phone_delete",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_delete",
            probe: "tenant=acme&mac=805ec0aa1601",
        },
        {
            path: "/api/phones_unknown",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phones_unknown",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_unknown_delete",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_unknown_delete",
            probe: "tenant=acme&mac=805ec0aa1601",
        },
        {
            path: "/api/provisioning_settings",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.provisioning_settings",
            probe: "tenant=acme",
        },
        {
            path: "/api/provisioning_settings_save",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.provisioning_settings_save",
            probe: "tenant=acme&sip_host=&resync_min=60&language=it&networks=",
        },
        {
            path: "/api/directory_settings",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.directory_settings",
            probe: "tenant=acme",
        },
        {
            path: "/api/directory_settings_save",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.directory_settings_save",
            probe: "tenant=acme&enabled=false&extensions=true&shared=true&personal=true&max_entries=1000&refresh_min=60&outside_prefix=",
        },
        {
            path: "/api/provisioning_rotate",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.provisioning_rotate",
            probe: "tenant=acme&immediate=false",
        },
        {
            path: "/api/extension_phones",
            access: Tenant(crate::ui_phones::PHONES_ELENCO),
            op: "ui.manage.extension_phones",
            probe: "tenant=acme&number=100",
        },
        // Catalogo, tasti e modelli dei tasti (Fase 3, pezzo 2).
        {
            path: "/api/phone_models",
            access: Tenant(crate::ui_phones::PHONES_ELENCO),
            op: "ui.manage.phone_models",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_keys",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_keys",
            probe: "tenant=acme&mac=805ec0aa1601",
        },
        {
            path: "/api/phone_keys_save",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_keys_save",
            probe: "tenant=acme&mac=805ec0aa1601&mode=inherit&payload=",
        },
        {
            path: "/api/phone_key_templates",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_key_templates",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_key_template",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_key_template",
            probe: "tenant=acme&vendor=yealink&model=T54W",
        },
        {
            path: "/api/phone_key_template_save",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_key_template_save",
            probe: "tenant=acme&vendor=yealink&model=T54W&payload=%5B%5D",
        },
        {
            path: "/api/phone_key_template_delete",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_key_template_delete",
            probe: "tenant=acme&vendor=yealink&model=T54W",
        },
        // Provisioning della piattaforma.
        {
            path: "/api/platform_provisioning",
            access: PlatformSession,
            op: "ui.platform.provisioning",
            probe: "",
        },
        {
            path: "/api/platform_provisioning_save",
            access: PlatformSession,
            op: "ui.platform.provisioning_save",
            probe: "public_url=&sip_host=&allow_plain_http=false",
        },
        // TFTP integrato della piattaforma (Fase 3, pezzo 5).
        {
            path: "/api/platform_tftp",
            access: PlatformSession,
            op: "ui.platform.tftp",
            probe: "",
        },
        {
            path: "/api/platform_tftp_save",
            access: PlatformSession,
            op: "ui.platform.tftp_save",
            probe: "enabled=false&port=6969",
        },
        // File personalizzati e firmware del tenant (Fase 3, pezzo 3): la
        // sorgente e le scritture con `Scrittura`.
        {
            path: "/api/phone_files",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_files",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_file",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_file",
            probe: "tenant=acme&vendor=yealink&model=T54W",
        },
        {
            path: "/api/phone_file_save",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_file_save",
            probe: "tenant=acme&vendor=yealink&model=T54W&mode=extra&source=%23",
        },
        {
            path: "/api/phone_file_preview",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_file_preview",
            probe: "tenant=acme&vendor=yealink&model=T54W&mode=extra&source=%23&mac=",
        },
        {
            path: "/api/phone_file_delete",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_file_delete",
            probe: "tenant=acme&vendor=yealink&model=T54W",
        },
        {
            path: "/api/phone_firmware",
            access: Tenant(crate::ui_phones::PHONES_LETTURA),
            op: "ui.manage.phone_firmware",
            probe: "tenant=acme",
        },
        {
            path: "/api/phone_firmware_choice",
            access: Tenant(crate::ui_phones::PHONES_SCRITTURA),
            op: "ui.manage.phone_firmware_choice",
            probe: "tenant=acme&vendor=yealink&model=T54W&choice=platform",
        },
        // Rubrica del tenant (modulo `Contacts`).
        {
            path: "/api/contacts_list",
            access: Tenant(crate::ui_contacts::CONTACTS_ELENCO),
            op: "ui.manage.contacts_list",
            probe: "tenant=acme&q=&page=0",
        },
        {
            path: "/api/contact_get",
            access: Tenant(crate::ui_contacts::CONTACTS_LETTURA),
            op: "ui.manage.contact_get",
            probe: "tenant=acme&id=65a1b2c3d4e5f60718293a4b",
        },
        {
            path: "/api/contact_save",
            access: Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
            op: "ui.manage.contact_save",
            probe: "tenant=acme&id=&payload=%7B%7D",
        },
        {
            path: "/api/contact_delete",
            access: Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
            op: "ui.manage.contact_delete",
            probe: "tenant=acme&id=65a1b2c3d4e5f60718293a4b",
        },
        {
            path: "/api/contacts_delete",
            access: Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
            op: "ui.manage.contacts_delete",
            probe: "tenant=acme&ids=",
        },
        {
            path: "/api/contacts_settings",
            access: Tenant(crate::ui_contacts::CONTACTS_LETTURA),
            op: "ui.manage.contacts_settings",
            probe: "tenant=acme",
        },
        {
            path: "/api/contacts_settings_save",
            access: Tenant(crate::ui_contacts::CONTACTS_SCRITTURA),
            op: "ui.manage.contacts_settings_save",
            probe: "tenant=acme&caller_name=sempre",
        },
        {
            path: "/api/contact_lookup",
            access: Tenant(crate::ui_contacts::CONTACTS_ELENCO),
            op: "ui.manage.contact_lookup",
            probe: "tenant=acme&number=0612345",
        },
        // Contatti personali (Fase 3, pezzo 7): `TenantSelf`, sempre sull'utente
        // della sessione.
        {
            path: "/api/personal_me",
            access: TenantSelf,
            op: "ui.manage.personal_me",
            probe: "tenant=acme",
        },
        {
            path: "/api/personal_settings_save",
            access: TenantSelf,
            op: "ui.manage.personal_settings_save",
            probe: "tenant=acme&caller_name=true",
        },
        {
            path: "/api/personal_phone_directory_save",
            access: TenantSelf,
            op: "ui.manage.personal_phone_directory_save",
            probe: "tenant=acme&phone_directory=false",
        },
        {
            path: "/api/personal_contacts_list",
            access: TenantSelf,
            op: "ui.manage.personal_contacts_list",
            probe: "tenant=acme&q=&page=0",
        },
        {
            path: "/api/personal_contact_get",
            access: TenantSelf,
            op: "ui.manage.personal_contact_get",
            probe: "tenant=acme&id=000000000000000000000000",
        },
        {
            path: "/api/personal_contact_save",
            access: TenantSelf,
            op: "ui.manage.personal_contact_save",
            probe: "tenant=acme&id=&payload=%7B%7D",
        },
        {
            path: "/api/personal_contact_delete",
            access: TenantSelf,
            op: "ui.manage.personal_contact_delete",
            probe: "tenant=acme&id=000000000000000000000000",
        },
        {
            path: "/api/personal_contacts_delete",
            access: TenantSelf,
            op: "ui.manage.personal_contacts_delete",
            probe: "tenant=acme&ids=000000000000000000000000",
        },
        {
            path: "/api/personal_contacts_delete_all",
            access: TenantSelf,
            op: "ui.manage.personal_contacts_delete_all",
            probe: "tenant=acme",
        },
        {
            path: "/api/personal_contact_lookup",
            access: TenantSelf,
            op: "ui.manage.personal_contact_lookup",
            probe: "tenant=acme&number=0612345",
        },
        // Legame utente-interno (Fase 3, pezzo 7): `Extensions: Scrittura`.
        {
            path: "/api/extension_linkable_users",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_linkable_users",
            probe: "tenant=acme",
        },
        {
            path: "/api/extension_link_set",
            access: Tenant(crate::ui_extensions::EXTENSIONS_SCRITTURA),
            op: "ui.manage.extension_link_set",
            probe: "tenant=acme&number=100&user_id=u1",
        },
        // SIP cifrato della piattaforma.
        {
            path: "/api/platform_sip_tls",
            access: PlatformSession,
            op: "ui.platform.sip_tls",
            probe: "",
        },
        {
            path: "/api/platform_sip_tls_set",
            access: PlatformSession,
            op: "ui.platform.sip_tls_set",
            probe: "enabled=false",
        },
        {
            path: "/api/platform_sip_tls_reload",
            access: PlatformSession,
            op: "ui.platform.sip_tls_reload",
            probe: "",
        },
        // Libreria dei firmware della piattaforma.
        {
            path: "/api/platform_firmware",
            access: PlatformSession,
            op: "ui.platform.firmware",
            probe: "",
        },
        {
            path: "/api/platform_firmware_update",
            access: PlatformSession,
            op: "ui.platform.firmware_update",
            probe: "short_id=0123456789abcdef&models=T54W&note=",
        },
        {
            path: "/api/platform_firmware_delete",
            access: PlatformSession,
            op: "ui.platform.firmware_delete",
            probe: "short_id=0123456789abcdef",
        },
        {
            path: "/api/platform_firmware_default",
            access: PlatformSession,
            op: "ui.platform.firmware_default",
            probe: "vendor=yealink&model=T54W&version=",
        },
        // Utenti, ruoli e cambio password (Fase 4, pezzo 1): `Users` del
        // tenant, `TenantSelf` per il cambio della propria password (ammesso
        // con la sessione limitata), la piattaforma per gli utenti dei tenant.
        {
            path: "/api/ui_users_list",
            access: Tenant(crate::ui_users::USERS_ELENCO),
            op: "ui.manage.users_list",
            probe: "tenant=acme&q=&after=",
        },
        {
            path: "/api/ui_users_get",
            access: Tenant(crate::ui_users::USERS_LETTURA),
            op: "ui.manage.users_get",
            probe: "tenant=acme&id=u1",
        },
        {
            path: "/api/ui_users_create",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.users_create",
            probe: "tenant=acme&username=sonda&display_name=Sonda&email=&password=&roles=",
        },
        {
            path: "/api/ui_users_update",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.users_update",
            probe: "tenant=acme&id=u1&display_name=Sonda&email=&active=true",
        },
        {
            path: "/api/ui_users_delete",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.users_delete",
            probe: "tenant=acme&id=u1",
        },
        {
            path: "/api/ui_users_set_roles",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.users_set_roles",
            probe: "tenant=acme&id=u1&roles=",
        },
        {
            path: "/api/ui_users_reset_password",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.users_reset_password",
            probe: "tenant=acme&id=u1&password=",
        },
        {
            path: "/api/ui_roles_list",
            access: Tenant(crate::ui_users::USERS_ELENCO),
            op: "ui.manage.roles_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/ui_roles_get",
            access: Tenant(crate::ui_users::USERS_LETTURA),
            op: "ui.manage.roles_get",
            probe: "tenant=acme&slug=sonda",
        },
        {
            path: "/api/ui_roles_create",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.roles_create",
            probe: "tenant=acme&slug=sonda&name=Sonda&description=&priority=10&grants=",
        },
        {
            path: "/api/ui_roles_update",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.roles_update",
            probe: "tenant=acme&slug=sonda&name=Sonda&description=&priority=10&grants=",
        },
        {
            path: "/api/ui_roles_delete",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.roles_delete",
            probe: "tenant=acme&slug=sonda",
        },
        {
            path: "/api/ui_roles_modules",
            access: Tenant(crate::ui_users::USERS_ELENCO),
            op: "ui.manage.roles_modules",
            probe: "tenant=acme",
        },
        // Token personali (Fase 4, pezzo 10): le «mie» sono `TenantSelf`, sempre
        // sull'utente della sessione; quelle dell'amministratore `Users`.
        {
            path: "/api/ui_my_tokens",
            access: TenantSelf,
            op: "ui.manage.my_tokens",
            probe: "tenant=acme",
        },
        {
            path: "/api/ui_my_token_get",
            access: TenantSelf,
            op: "ui.manage.my_token_get",
            probe: "tenant=acme&id=sonda",
        },
        {
            path: "/api/ui_my_token_create",
            access: TenantSelf,
            op: "ui.manage.my_token_create",
            probe: "tenant=acme&label=&days=30&all_permissions=true&grants=&me_access=true",
        },
        {
            path: "/api/ui_my_token_revoke",
            access: TenantSelf,
            op: "ui.manage.my_token_revoke",
            probe: "tenant=acme&id=sonda",
        },
        {
            path: "/api/ui_personal_tokens",
            access: Tenant(crate::ui_users::USERS_ELENCO),
            op: "ui.manage.personal_tokens_list",
            probe: "tenant=acme",
        },
        {
            path: "/api/ui_personal_token_get",
            access: Tenant(crate::ui_users::USERS_LETTURA),
            op: "ui.manage.personal_token_get",
            probe: "tenant=acme&id=sonda",
        },
        {
            path: "/api/ui_personal_token_revoke",
            access: Tenant(crate::ui_users::USERS_SCRITTURA),
            op: "ui.manage.personal_token_revoke",
            probe: "tenant=acme&id=sonda",
        },
        // Applicazioni e token (Fase 4, pezzo 2): `Applications` del tenant.
        {
            path: "/api/ui_applications_list",
            access: Tenant(crate::ui_applications::APPLICATIONS_ELENCO),
            op: "ui.manage.applications_list",
            probe: "tenant=acme&q=&after=",
        },
        {
            path: "/api/ui_applications_get",
            access: Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
            op: "ui.manage.applications_get",
            probe: "tenant=acme&id=a1",
        },
        {
            path: "/api/ui_applications_create",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.applications_create",
            probe: "tenant=acme&name=Sonda&description=&grants=",
        },
        {
            path: "/api/ui_applications_update",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.applications_update",
            probe: "tenant=acme&id=a1&name=Sonda&description=&grants=&active=true",
        },
        {
            path: "/api/ui_applications_set_active",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.applications_set_active",
            probe: "tenant=acme&id=a1&active=true",
        },
        {
            path: "/api/ui_applications_delete",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.applications_delete",
            probe: "tenant=acme&id=a1",
        },
        {
            path: "/api/ui_applications_token_create",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.applications_token_create",
            probe: "tenant=acme&id=a1&label=&expires_on=",
        },
        {
            path: "/api/ui_applications_token_revoke",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.applications_token_revoke",
            probe: "tenant=acme&id=a1&token_id=0123456789abcdef",
        },
        // Webhook delle applicazioni (Fase 4, pezzo 9): `Applications` del tenant.
        {
            path: "/api/ui_webhooks_list",
            access: Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
            op: "ui.manage.webhooks_list",
            probe: "tenant=acme&app_id=a1",
        },
        {
            path: "/api/ui_webhooks_get",
            access: Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
            op: "ui.manage.webhooks_get",
            probe: "tenant=acme&app_id=a1&webhook_id=w1",
        },
        {
            path: "/api/ui_webhooks_create",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.webhooks_create",
            probe: "tenant=acme&app_id=a1&url=https%3A%2F%2Fcrm.example.com%2F&description=&events=call.*",
        },
        {
            path: "/api/ui_webhooks_update",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.webhooks_update",
            probe: "tenant=acme&app_id=a1&webhook_id=w1&url=https%3A%2F%2Fcrm.example.com%2F&description=&events=call.*&enabled=",
        },
        {
            path: "/api/ui_webhooks_delete",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.webhooks_delete",
            probe: "tenant=acme&app_id=a1&webhook_id=w1",
        },
        {
            path: "/api/ui_webhooks_rotate_secret",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.webhooks_rotate_secret",
            probe: "tenant=acme&app_id=a1&webhook_id=w1&keep_previous=true",
        },
        {
            path: "/api/ui_webhooks_ping",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.webhooks_ping",
            probe: "tenant=acme&app_id=a1&webhook_id=w1",
        },
        {
            path: "/api/ui_webhooks_deliveries",
            access: Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
            op: "ui.manage.webhooks_deliveries",
            probe: "tenant=acme&app_id=a1&webhook_id=w1&status=&after=",
        },
        {
            path: "/api/ui_webhooks_delivery",
            access: Tenant(crate::ui_applications::APPLICATIONS_LETTURA),
            op: "ui.manage.webhooks_delivery",
            probe: "tenant=acme&app_id=a1&webhook_id=w1&delivery_id=d1",
        },
        {
            path: "/api/ui_webhooks_delivery_retry",
            access: Tenant(crate::ui_applications::APPLICATIONS_SCRITTURA),
            op: "ui.manage.webhooks_delivery_retry",
            probe: "tenant=acme&app_id=a1&webhook_id=w1&delivery_id=d1",
        },
        // Reti interne dei webhook (Fase 4, pezzo 9): sessione di piattaforma.
        {
            path: "/api/ui_security_webhook_networks",
            access: PlatformSession,
            op: "ui.platform.security_webhook_networks",
            probe: "",
        },
        {
            path: "/api/ui_security_webhook_networks_set",
            access: PlatformSession,
            op: "ui.platform.security_webhook_networks_set",
            probe: "networks=",
        },
        // Lista dei database degli script (Fase 5, pezzo 6): sessione di
        // piattaforma.
        {
            path: "/api/ui_script_db_networks",
            access: PlatformSession,
            op: "ui.platform.script_db_networks",
            probe: "",
        },
        {
            path: "/api/ui_set_script_db_networks",
            access: PlatformSession,
            op: "ui.platform.set_script_db_networks",
            probe: "networks=",
        },
        // Portafoglio credenziali (Fase 5, pezzo 1): `Vault` del tenant.
        {
            path: "/api/ui_vault_list",
            access: Tenant(crate::ui_vault::VAULT_ELENCO),
            op: "ui.manage.vault_list",
            probe: "tenant=acme&after=",
        },
        {
            path: "/api/ui_vault_get",
            access: Tenant(crate::ui_vault::VAULT_LETTURA),
            op: "ui.manage.vault_get",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_vault_create",
            access: Tenant(crate::ui_vault::VAULT_SCRITTURA),
            op: "ui.manage.vault_create",
            probe: "tenant=acme&name=sonda&description=&kind=token&username=&value=sonda",
        },
        {
            path: "/api/ui_vault_update",
            access: Tenant(crate::ui_vault::VAULT_SCRITTURA),
            op: "ui.manage.vault_update",
            probe: "tenant=acme&id=0123456789abcdef01234567&name=sonda&description=&username=",
        },
        {
            path: "/api/ui_vault_set_value",
            access: Tenant(crate::ui_vault::VAULT_SCRITTURA),
            op: "ui.manage.vault_set_value",
            probe: "tenant=acme&id=0123456789abcdef01234567&value=sonda",
        },
        {
            path: "/api/ui_vault_delete",
            access: Tenant(crate::ui_vault::VAULT_SCRITTURA),
            op: "ui.manage.vault_delete",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        // Attuatori (Fase 5, pezzo 2): `Actuators` del tenant. Nessuna di
        // queste funzioni esegue un passo.
        {
            path: "/api/ui_actuators_list",
            access: Tenant(crate::ui_actuators::ACTUATORS_ELENCO),
            op: "ui.manage.actuators_list",
            probe: "tenant=acme&after=",
        },
        {
            path: "/api/ui_actuator_get",
            access: Tenant(crate::ui_actuators::ACTUATORS_LETTURA),
            op: "ui.manage.actuator_get",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_actuator_create",
            access: Tenant(crate::ui_actuators::ACTUATORS_SCRITTURA),
            op: "ui.manage.actuator_create",
            probe: "tenant=acme&number=sonda&name=sonda&description=",
        },
        {
            path: "/api/ui_actuator_update",
            access: Tenant(crate::ui_actuators::ACTUATORS_SCRITTURA),
            op: "ui.manage.actuator_update",
            probe: "tenant=acme&id=0123456789abcdef01234567&payload=%7B%7D",
        },
        {
            path: "/api/ui_actuator_delete",
            access: Tenant(crate::ui_actuators::ACTUATORS_SCRITTURA),
            op: "ui.manage.actuator_delete",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_actuator_runs",
            access: Tenant(crate::ui_actuators::ACTUATORS_LETTURA),
            op: "ui.manage.actuator_runs",
            probe: "tenant=acme&id=0123456789abcdef01234567&after=&outcome=",
        },
        {
            path: "/api/ui_actuator_run",
            access: Tenant(crate::ui_actuators::ACTUATORS_LETTURA),
            op: "ui.manage.actuator_run",
            probe: "tenant=acme&id=0123456789abcdef01234567&run_id=0123456789abcdef01234567",
        },
        // Instradamenti dinamici (Fase 5, pezzo 3): `DynamicRoutes` del
        // tenant. Nessuna di queste funzioni esegue un passo.
        {
            path: "/api/ui_dynamic_routes_list",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_ELENCO),
            op: "ui.manage.dynamic_routes_list",
            probe: "tenant=acme&after=",
        },
        {
            path: "/api/ui_dynamic_route_get",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_LETTURA),
            op: "ui.manage.dynamic_route_get",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_dynamic_route_create",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_SCRITTURA),
            op: "ui.manage.dynamic_route_create",
            probe: "tenant=acme&payload=%7B%7D",
        },
        {
            path: "/api/ui_dynamic_route_update",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_SCRITTURA),
            op: "ui.manage.dynamic_route_update",
            probe: "tenant=acme&id=0123456789abcdef01234567&payload=%7B%7D",
        },
        {
            path: "/api/ui_dynamic_route_delete",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_SCRITTURA),
            op: "ui.manage.dynamic_route_delete",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_dynamic_route_runs",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_LETTURA),
            op: "ui.manage.dynamic_route_runs",
            probe: "tenant=acme&id=0123456789abcdef01234567&after=&outcome=",
        },
        {
            path: "/api/ui_dynamic_route_run",
            access: Tenant(crate::ui_dynamic_routes::DYNAMIC_ROUTES_LETTURA),
            op: "ui.manage.dynamic_route_run",
            probe: "tenant=acme&id=0123456789abcdef01234567&run_id=0123456789abcdef01234567",
        },
        // Script (Fase 5, pezzo 4a): `Scripts` del tenant. Nessuna di queste
        // funzioni esegue uno script: la verifica compila soltanto.
        {
            path: "/api/ui_scripts_list",
            access: Tenant(crate::ui_scripts::SCRIPTS_ELENCO),
            op: "ui.manage.scripts_list",
            probe: "tenant=acme&after=",
        },
        {
            path: "/api/ui_script_choices",
            access: Tenant(crate::ui_scripts::SCRIPTS_ELENCO),
            op: "ui.manage.script_choices",
            probe: "tenant=acme",
        },
        {
            path: "/api/ui_script_get",
            access: Tenant(crate::ui_scripts::SCRIPTS_LETTURA),
            op: "ui.manage.script_get",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_script_create",
            access: Tenant(crate::ui_scripts::SCRIPTS_SCRITTURA),
            op: "ui.manage.script_create",
            probe: "tenant=acme&payload=%7B%7D",
        },
        {
            path: "/api/ui_script_update",
            access: Tenant(crate::ui_scripts::SCRIPTS_SCRITTURA),
            op: "ui.manage.script_update",
            probe: "tenant=acme&id=0123456789abcdef01234567&payload=%7B%7D",
        },
        {
            path: "/api/ui_script_delete",
            access: Tenant(crate::ui_scripts::SCRIPTS_SCRITTURA),
            op: "ui.manage.script_delete",
            probe: "tenant=acme&id=0123456789abcdef01234567",
        },
        {
            path: "/api/ui_script_check",
            access: Tenant(crate::ui_scripts::SCRIPTS_SCRITTURA),
            op: "ui.manage.script_check",
            probe: "tenant=acme&code=x",
        },
        {
            path: "/api/ui_change_password",
            access: TenantSelf,
            op: "ui.manage.change_password",
            probe: "tenant=acme&current_password=sonda123&new_password=sonda456",
        },
        {
            path: "/api/ui_platform_tenants_list",
            access: PlatformSession,
            op: "ui.platform.tenants_list",
            probe: "",
        },
        {
            path: "/api/ui_platform_tenant_users_list",
            access: PlatformSession,
            op: "ui.platform.tenant_users_list",
            probe: "slug=acme",
        },
        {
            path: "/api/ui_platform_tenant_users_create",
            access: PlatformSession,
            op: "ui.platform.tenant_users_create",
            probe: "slug=acme&username=sonda&display_name=Sonda&email=&password=&roles=",
        },
        {
            path: "/api/ui_platform_tenant_users_set_roles",
            access: PlatformSession,
            op: "ui.platform.tenant_users_set_roles",
            probe: "slug=acme&id=u1&roles=",
        },
        {
            path: "/api/ui_platform_tenant_users_reset_password",
            access: PlatformSession,
            op: "ui.platform.tenant_users_reset_password",
            probe: "slug=acme&id=u1&password=",
        },
        // Web CTI (Fase 4, pezzo 11, §17): `WebCti: Scrittura`, sempre sull'interno
        // della sessione (nessun argomento con il numero dell'interno).
        {
            path: "/api/ui_cti_overview",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.overview",
            probe: "tenant=acme",
        },
        {
            path: "/api/ui_cti_set_dnd",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.set_dnd",
            probe: "tenant=acme&dnd=true",
        },
        {
            path: "/api/ui_cti_set_status",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.set_status",
            probe: "tenant=acme&status=away",
        },
        {
            path: "/api/ui_cti_dial",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.dial",
            probe: "tenant=acme&to=100",
        },
        {
            path: "/api/ui_cti_hangup",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.hangup",
            probe: "tenant=acme&call_id=sonda",
        },
        {
            path: "/api/ui_cti_hold",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.hold",
            probe: "tenant=acme&call_id=sonda",
        },
        {
            path: "/api/ui_cti_resume",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.resume",
            probe: "tenant=acme&call_id=sonda",
        },
        {
            path: "/api/ui_cti_transfer",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.transfer",
            probe: "tenant=acme&call_id=sonda&to=100&mode=blind",
        },
        {
            path: "/api/ui_cti_transfer_complete",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.transfer_complete",
            probe: "tenant=acme&call_id=sonda",
        },
        {
            path: "/api/ui_cti_transfer_cancel",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.transfer_cancel",
            probe: "tenant=acme&call_id=sonda",
        },
        {
            path: "/api/ui_cti_contacts",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.contacts",
            probe: "tenant=acme&source=shared&search=&after=",
        },
        {
            path: "/api/ui_cti_history",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.history",
            probe: "tenant=acme&period=7d&direction=&outcome=&search=&after=",
        },
        {
            path: "/api/ui_cti_voicemail",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.voicemail",
            probe: "tenant=acme",
        },
        {
            path: "/api/ui_cti_voicemail_mark",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.voicemail_mark",
            probe: "tenant=acme&id=sonda&read=true",
        },
        {
            path: "/api/ui_cti_voicemail_delete",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.voicemail_delete",
            probe: "tenant=acme&id=sonda",
        },
        // Telefono nel browser (Fase 4, pezzo 12b, spec 12 §17.2).
        {
            path: "/api/ui_webrtc_config",
            access: Tenant(WEB_CTI_SCRITTURA),
            op: "ui.cti.webrtc_config",
            probe: "tenant=acme",
        },
    ];
}

// La pagina «Il mio telefono» (Web CTI, Fase 4, pezzo 11); le server
// function sono dichiarate in `ui_cti.rs`.
inventory::submit! {
    PermissionDeclaration { module: Module::WebCti, level: Level::Scrittura, operation: "ui.my_phone", route: "GET /{tenant}/admin/me/phone" }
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
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "ui.phone_file", route: "GET /{tenant}/admin/phones/files/{vendor}/{model}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "ui.phone_key_template", route: "GET /{tenant}/admin/phones/templates/{vendor}/{model}" }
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
    PermissionDeclaration { module: Module::Stato, level: Level::Lettura, operation: "ui.tenant_dashboard", route: "GET /{tenant}/" }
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

/// Utente del tenant autorizzato dalla guardia delle pagine, che lo
/// aggiunge alle estensioni della richiesta.
#[derive(Debug, Clone)]
pub struct TenantUser {
    pub user_id: String,
    pub username: String,
    pub tenant: TenantSlug,
}

/// Sessione del tenant `tenant` → ruoli effettivi → breakglass → livello
/// (senza controllo se `required` è `None`), con i livelli dei moduli
/// dell'utente per la navigazione della pagina ([`ui_permissions`]).
///
/// La sessione è cercata nel database del tenant indicato: il cookie di un
/// altro tenant non vi esiste e dà `Unauthenticated`, come un tenant
/// inesistente o non attivo e un utente cancellato.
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
        vault: level(Module::Vault),
        actuators: level(Module::Actuators),
        dynamic_routes: level(Module::DynamicRoutes),
        scripts: level(Module::Scripts),
    }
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
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err(UiAuthError::Unauthenticated);
    };
    let TenantContext { slug, db } = match crate::tenant::active_tenant(state, tenant).await {
        Ok(context) => context,
        Err(crate::tenant::ActiveTenantError::NotFound) => {
            return Err(UiAuthError::Unauthenticated);
        }
        Err(crate::tenant::ActiveTenantError::Db(error)) => return Err(internal(error)),
    };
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
    Ok((
        TenantUser {
            user_id: principal.user_id.clone(),
            username: principal.username.clone(),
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

/// Controllo d'accesso all'inizio di una server function del tenant: la
/// sessione del cookie per `tenant`, verificata una volta (sessione
/// limitata ammessa solo sulla rotta del cambio della password), e, con
/// `required`, il permesso. In caso di rifiuto imposta lo stato HTTP della
/// risposta (401, 403, 503) e restituisce un errore con un messaggio in
/// italiano, senza dettagli interni. Restituisce anche i cookie, per chi
/// deve leggere il token della sessione.
/// Lo usa [`crate::ui_manage::tenant_guard`].
pub(crate) async fn tenant_request(
    tenant: &str,
    required: Option<RequiredPermission>,
) -> Result<
    (
        AppState,
        SignedCookieJar,
        TenantContext,
        crate::auth::TenantPrincipal,
    ),
    ServerFnError,
> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar) = server_fn_request(login).await?;
    let route = server_fn_route();
    let (user, principal) = authenticate_tenant(&state, tenant, &jar, Some(route.pair()))
        .await
        .map_err(|error| server_fn_rejection(error, login))?;
    if let Some(required) = required {
        check_permission(&principal.roles, principal.elevated, required)
            .map_err(|_| server_fn_rejection(UiAuthError::Forbidden, login))?;
    }
    let context = TenantContext::new(&state, user.tenant);
    Ok((state, jar, context, principal))
}

/// Guardia delle server function della Web CTI (accesso
/// `Tenant(WEB_CTI_SCRITTURA)`): la guardia del tenant con quel permesso.
/// L'interno non è qui: ogni funzione lo legge in quella richiesta con
/// `services::cti::own_extension`, mai da un argomento.
pub async fn require_web_cti(tenant: &str) -> Result<crate::ui_manage::TenantGuard, ServerFnError> {
    crate::ui_manage::tenant_guard(tenant, Some(WEB_CTI_SCRITTURA)).await
}

/// La guardia del tenant senza permesso (accesso `TenantSelf`), con il
/// token della sessione della richiesta: il cambio della propria password
/// chiude le altre sessioni e tiene questa.
pub async fn require_tenant_self_session(
    tenant: &str,
) -> Result<(AppState, TenantContext, String, String), ServerFnError> {
    let login = LoginPage::Tenant(tenant);
    let (state, jar, context, principal) = tenant_request(tenant, None).await?;
    let token = jar
        .get(SESSION_COOKIE_NAME)
        .map(|cookie| {
            yggdrasil_auth::session::split_session_cookie(cookie.value())
                .1
                .to_string()
        })
        .ok_or_else(|| server_fn_rejection(UiAuthError::Unauthenticated, login))?;
    Ok((state, context, principal.user_id, token))
}

/// Come [`crate::ui_manage::tenant_guard`], per le server function di
/// piattaforma.
///
/// La guardia della UI ([`ui_guard`]) ha già verificato la sessione di una
/// server function o di una pagina con accesso `PlatformSession` e ha messo
/// l'amministratore nelle estensioni della richiesta: se c'è, si usa quello
/// senza rileggere la sessione. Altrimenti (per esempio le chiamate del
/// canale locale della TUI) si verifica qui.
pub async fn require_platform() -> Result<PlatformAdminId, ServerFnError> {
    let verified = use_context::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<PlatformAdminId>().cloned());
    if let Some(admin) = verified {
        return Ok(admin);
    }
    let (state, jar) = server_fn_request(LoginPage::Platform).await?;
    authorize_platform(&state, &jar)
        .await
        .map_err(|error| server_fn_rejection(error, LoginPage::Platform))
}

/// Come [`require_platform`], con lo stato e i cookie della richiesta
/// estratti una volta sola (il logout li usa entrambi).
pub(crate) async fn platform_request() -> Result<(AppState, SignedCookieJar), ServerFnError> {
    let (state, jar) = server_fn_request(LoginPage::Platform).await?;
    let verified = use_context::<axum::http::request::Parts>()
        .is_some_and(|parts| parts.extensions.get::<PlatformAdminId>().is_some());
    if !verified {
        authorize_platform(&state, &jar)
            .await
            .map_err(|error| server_fn_rejection(error, LoginPage::Platform))?;
    }
    Ok((state, jar))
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
                vault: AccessLevel::Nessuno,
                actuators: AccessLevel::Nessuno,
                dynamic_routes: AccessLevel::Nessuno,
                scripts: AccessLevel::Nessuno,
            }
        );
        assert_eq!(
            ui_permissions(&[], false),
            yggdrasil_ui::server::Permissions::default()
        );
    }
}
