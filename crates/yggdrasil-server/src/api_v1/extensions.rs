//! Interni (con PIN, password SIP, legame utente, follow-me e filtro
//! segretaria) e postazioni condivise nella v1 (Fase 4, pezzo 7a, spec
//! §7-§8). Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`];
//! ogni rotta ha la guardia [`super::v1_permission`], la sua
//! `PermissionDeclaration` (con `declare!`, definita in `api_v1/mod.rs` prima
//! dei moduli) e il suo `#[utoipa::path]` in [`Doc`], unito da
//! [`super::openapi`].
//!
//! Elenchi: `super::page::paginate`, interni per `number`, postazioni per
//! `desk`, utenti legabili per `username`.
//!
//! Gli handler sono sottili: regole e scritture sono dei servizi del
//! pannello (`services::{extensions, follow_me, secretary, hotdesk}`); qui
//! si leggono i corpi, si scrive l'audit della v1 dopo il servizio
//! (`services::config_audit`) e si danno le risorse. La password SIP esce
//! solo dalla creazione e dalla rigenerazione; il PIN mai.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant, V1User};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::extensions::{self as service, ExtensionInfo, ExtensionPatch, NewExtension};
use crate::services::{follow_me, hotdesk, secretary};
use crate::tenant::{AppState, TenantContext};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::follow_me::FollowMeStep;
use yggdrasil_telephony::recording::ExtensionRecordMode;
use yggdrasil_telephony::secretary_filter::{FilterExit, FilterStrategy, SecretaryFilter};
use yggdrasil_telephony::sip_tls::Encryption;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/extensions",
        handler: || get(list).route_layer(v1_permission(Module::Extensions, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/extensions",
        handler: || post(create).route_layer(v1_permission(Module::Extensions, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/extensions/linkable-users",
        handler: || {
            get(linkable_users).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/extensions/{number}",
        handler: || get(get_one).route_layer(v1_permission(Module::Extensions, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/extensions/{number}",
        handler: || {
            patch(patch_one).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/extensions/{number}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/extensions/{number}/pin",
        handler: || put(set_pin).route_layer(v1_permission(Module::Extensions, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/extensions/{number}/pin",
        handler: || {
            delete(clear_pin).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/extensions/{number}/sip-password",
        handler: || {
            post(sip_password).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/extensions/{number}/user",
        handler: || put(set_user).route_layer(v1_permission(Module::Extensions, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/extensions/{number}/follow-me",
        handler: || {
            get(get_follow_me).route_layer(v1_permission(Module::Extensions, Level::Elenco))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/extensions/{number}/follow-me",
        handler: || {
            put(put_follow_me).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/extensions/{number}/follow-me",
        handler: || {
            patch(patch_follow_me).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/extensions/{number}/follow-me",
        handler: || {
            delete(delete_follow_me)
                .route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/extensions/{number}/secretary-filter",
        handler: || {
            get(get_secretary_filter).route_layer(v1_permission(Module::Extensions, Level::Elenco))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/extensions/{number}/secretary-filter",
        handler: || {
            put(put_secretary_filter)
                .route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/extensions/{number}/secretary-filter",
        handler: || {
            patch(patch_secretary_filter)
                .route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/extensions/{number}/secretary-filter",
        handler: || {
            delete(delete_secretary_filter)
                .route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/hot-desks",
        handler: || get(list_desks).route_layer(v1_permission(Module::Extensions, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/hot-desks/{desk}",
        handler: || get(get_desk).route_layer(v1_permission(Module::Extensions, Level::Elenco)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/hot-desks/{desk}/occupant",
        handler: || {
            put(set_occupant).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/hot-desks/{desk}/occupant",
        handler: || {
            delete(free_desk).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
];

declare!(
    Extensions,
    Elenco,
    "api_v1.extensions.list",
    "GET /api/v1/extensions"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.create",
    "POST /api/v1/extensions"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.linkable_users",
    "GET /api/v1/extensions/linkable-users"
);
declare!(
    Extensions,
    Lettura,
    "api_v1.extensions.read",
    "GET /api/v1/extensions/{number}"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.update",
    "PATCH /api/v1/extensions/{number}"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.delete",
    "DELETE /api/v1/extensions/{number}"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.pin.set",
    "PUT /api/v1/extensions/{number}/pin"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.pin.clear",
    "DELETE /api/v1/extensions/{number}/pin"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.sip_password",
    "POST /api/v1/extensions/{number}/sip-password"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.user",
    "PUT /api/v1/extensions/{number}/user"
);
declare!(
    Extensions,
    Elenco,
    "api_v1.extensions.follow_me.read",
    "GET /api/v1/extensions/{number}/follow-me"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.follow_me.set",
    "PUT /api/v1/extensions/{number}/follow-me"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.follow_me.active",
    "PATCH /api/v1/extensions/{number}/follow-me"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.follow_me.delete",
    "DELETE /api/v1/extensions/{number}/follow-me"
);
declare!(
    Extensions,
    Elenco,
    "api_v1.extensions.secretary_filter.read",
    "GET /api/v1/extensions/{number}/secretary-filter"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.secretary_filter.set",
    "PUT /api/v1/extensions/{number}/secretary-filter"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.secretary_filter.active",
    "PATCH /api/v1/extensions/{number}/secretary-filter"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.secretary_filter.delete",
    "DELETE /api/v1/extensions/{number}/secretary-filter"
);
declare!(
    Extensions,
    Elenco,
    "api_v1.hot_desks.list",
    "GET /api/v1/hot-desks"
);
declare!(
    Extensions,
    Elenco,
    "api_v1.hot_desks.read",
    "GET /api/v1/hot-desks/{desk}"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.hot_desks.login",
    "PUT /api/v1/hot-desks/{desk}/occupant"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.hot_desks.logout",
    "DELETE /api/v1/hot-desks/{desk}/occupant"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list,
        create,
        linkable_users,
        get_one,
        patch_one,
        delete_one,
        set_pin,
        clear_pin,
        sip_password,
        set_user,
        get_follow_me,
        put_follow_me,
        patch_follow_me,
        delete_follow_me,
        get_secretary_filter,
        put_secretary_filter,
        patch_secretary_filter,
        delete_secretary_filter,
        list_desks,
        get_desk,
        set_occupant,
        free_desk,
    ),
    components(schemas(
        Extension,
        ExtensionDetail,
        ExtensionUser,
        CreatedExtension,
        NewExtensionBody,
        ExtensionPatchBody,
        PinBody,
        SipPassword,
        LinkableUser,
        UserLinkBody,
        UserLink,
        FollowMe,
        FollowMeBody,
        ActiveBody,
        SecretaryFilterView,
        SecretaryFilterBody,
        HotDesk,
        OccupantBody,
    ))
)]
pub struct Doc;

// --- Risorse ---

/// Interno (spec §7.2): mai la password SIP né il PIN.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Extension {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    /// Numero presentato in uscita; `null` se assente.
    pub outbound_caller_id: Option<String>,
    /// Classe di servizio; `null` = tutte le rotte.
    pub class_of_service: Option<String>,
    /// Dispositivi registrabili, da 1 a 5.
    pub max_devices: u8,
    /// Cellulare che squilla insieme ai telefoni; `null` se assente.
    pub mobile_number: Option<String>,
    /// Postazione condivisa.
    pub hot_desk: bool,
    /// Può registrare gli audio dal telefono (`*77`).
    pub can_record_sounds: bool,
    /// Quali chiamate si registrano per regola.
    pub record_mode: ExtensionRecordMode,
    /// Può avviare e fermare la registrazione con `*1`.
    pub record_on_demand: bool,
    /// Reti (CIDR) da cui può registrarsi; vuota = da ovunque.
    pub allowed_networks: Vec<String>,
    /// Ha un PIN di accesso alle postazioni.
    pub has_pin: bool,
    /// Solo postazioni: l'interno che la occupa, `null` se libera.
    pub occupant: Option<String>,
    /// Cifratura del tratto fra telefono e PBX.
    pub encryption: Encryption,
    /// Telefono nel browser (WebRTC) dell'interno: lo usa l'utente legato dalla pagina «Il mio telefono». La credenziale non è mai esposta.
    pub webrtc: bool,
}

impl From<ExtensionInfo> for Extension {
    fn from(info: ExtensionInfo) -> Self {
        Self {
            number: info.number,
            display_name: info.display_name,
            sip_username: info.sip_username,
            outbound_caller_id: info.outbound_caller_id,
            class_of_service: info.class_of_service,
            max_devices: info.max_devices,
            mobile_number: info.mobile_number,
            hot_desk: info.hot_desk,
            can_record_sounds: info.can_record_sounds,
            record_mode: info.record_mode,
            record_on_demand: info.record_on_demand,
            allowed_networks: info.allowed_networks,
            has_pin: info.has_pin,
            occupant: info.occupant,
            encryption: info.encryption,
            webrtc: info.webrtc,
        }
    }
}

/// Utente legato a un interno.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ExtensionUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

impl From<service::LinkedUser> for ExtensionUser {
    fn from(user: service::LinkedUser) -> Self {
        Self {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
        }
    }
}

/// Dettaglio dell'interno: la risorsa più l'utente legato.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ExtensionDetail {
    #[serde(flatten)]
    pub extension: Extension,
    /// Utente legato; `null` senza.
    pub user: Option<ExtensionUser>,
}

/// Interno appena creato: l'unica risposta, con la rigenerazione, in cui
/// esce la password SIP. `Debug` la oscura.
#[derive(Clone, Serialize, ToSchema)]
pub struct CreatedExtension {
    #[serde(flatten)]
    pub extension: Extension,
    /// Password SIP: non la si rilegge più.
    pub sip_password: String,
}

impl std::fmt::Debug for CreatedExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedExtension")
            .field("extension", &self.extension)
            .field("sip_password", &"<oscurata>")
            .finish()
    }
}

/// Password SIP appena rigenerata. `Debug` la oscura.
#[derive(Clone, Serialize, ToSchema)]
pub struct SipPassword {
    pub sip_password: String,
}

impl std::fmt::Debug for SipPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SipPassword")
            .field("sip_password", &"<oscurata>")
            .finish()
    }
}

/// Utente che si può legare a un interno.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LinkableUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
    /// Interno a cui è già legato; `null` se libero.
    pub extension: Option<String>,
}

/// Esito del legame: l'interno e l'utente legato (`null` dopo lo scollegamento).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UserLink {
    pub number: String,
    pub user: Option<ExtensionUser>,
}

/// Follow-me dell'interno con lo stato «attivo».
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FollowMe {
    /// Secondi di squillo dei telefoni prima del primo passo.
    pub initial_ring_s: u8,
    pub steps: Vec<FollowMeStep>,
    /// Conferma «premi 1» sui passi esterni.
    pub confirm_external: bool,
    /// Attivo (AstDB; se non risponde, la copia).
    pub active: bool,
}

/// Filtro segretaria dell'interno con lo stato «attivo». Senza
/// `PersonalData: Lettura` i numeri di `pass_numbers` sono mascherati.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SecretaryFilterView {
    pub secretaries: Vec<String>,
    pub strategy: FilterStrategy,
    pub ring_seconds: u8,
    pub pass_numbers: Vec<String>,
    pub pass_extensions: Vec<String>,
    pub no_answer: FilterExit,
    /// Attivo (la copia dello stato di AstDB).
    pub active: bool,
}

impl From<SecretaryFilter> for SecretaryFilterView {
    fn from(filter: SecretaryFilter) -> Self {
        Self {
            secretaries: filter.secretaries,
            strategy: filter.strategy,
            ring_seconds: filter.ring_seconds,
            pass_numbers: filter.pass_numbers,
            pass_extensions: filter.pass_extensions,
            no_answer: filter.no_answer,
            active: filter.active_copy,
        }
    }
}

/// Postazione condivisa (spec §8).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HotDesk {
    pub desk: String,
    pub display_name: String,
    /// Interno che la occupa; `null` se libera.
    pub occupant: Option<String>,
    /// Nome dell'occupante, se l'interno esiste ancora.
    pub occupant_name: Option<String>,
}

impl From<hotdesk::DeskStatus> for HotDesk {
    fn from(status: hotdesk::DeskStatus) -> Self {
        Self {
            desk: status.desk,
            display_name: status.display_name,
            occupant: status.occupant,
            occupant_name: status.occupant_name,
        }
    }
}

// --- Corpi ---

/// Corpo della creazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewExtensionBody {
    pub number: String,
    pub display_name: String,
    /// Facoltativo; vuoto equivale ad assente.
    pub outbound_caller_id: Option<String>,
    /// Assente: `nessuna`.
    pub encryption: Option<Encryption>,
    /// Telefono nel browser (WebRTC) dell'interno: lo usa l'utente legato dalla pagina «Il mio telefono». La credenziale non è mai esposta.
    pub webrtc: Option<bool>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionPatchBody {
    pub display_name: Option<String>,
    /// `null` toglie il numero presentato.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub outbound_caller_id: Option<Option<String>>,
    /// Solo con il SIP su TLS acceso per `preferita` e `obbligatoria`.
    pub encryption: Option<Encryption>,
    /// Classe esistente; `null` toglie (tutte le rotte).
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub class_of_service: Option<Option<String>>,
    /// Da 1 a 5.
    pub max_devices: Option<u8>,
    /// `null` toglie il cellulare.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub mobile_number: Option<Option<String>>,
    pub hot_desk: Option<bool>,
    pub can_record_sounds: Option<bool>,
    pub record_mode: Option<ExtensionRecordMode>,
    pub record_on_demand: Option<bool>,
    /// CIDR, al più 20; `[]` = da ovunque.
    pub allowed_networks: Option<Vec<String>>,
    /// Telefono nel browser (WebRTC) dell'interno: lo usa l'utente legato dalla pagina «Il mio telefono». La credenziale non è mai esposta.
    pub webrtc: Option<bool>,
}

impl From<ExtensionPatchBody> for ExtensionPatch {
    fn from(body: ExtensionPatchBody) -> Self {
        Self {
            display_name: body.display_name,
            outbound_caller_id: body.outbound_caller_id,
            encryption: body.encryption,
            class_of_service: body.class_of_service,
            max_devices: body.max_devices,
            mobile_number: body.mobile_number,
            hot_desk: body.hot_desk,
            can_record_sounds: body.can_record_sounds,
            record_mode: body.record_mode,
            record_on_demand: body.record_on_demand,
            allowed_networks: body.allowed_networks,
            webrtc: body.webrtc,
        }
    }
}

/// PIN di accesso alle postazioni. `Debug` lo oscura.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PinBody {
    pub pin: String,
}

impl std::fmt::Debug for PinBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinBody")
            .field("pin", &"<oscurato>")
            .finish()
    }
}

/// Legame utente-interno: `user_id` obbligatorio, `null` scollega.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UserLinkBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub user_id: Option<Option<String>>,
}

/// Catena del follow-me; lo stato «attivo» non cambia.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowMeBody {
    /// Assente: il predefinito.
    pub initial_ring_s: Option<u8>,
    pub steps: Vec<FollowMeStep>,
    /// Assente: il predefinito.
    pub confirm_external: Option<bool>,
}

impl From<FollowMeBody> for follow_me::FollowMeInput {
    fn from(body: FollowMeBody) -> Self {
        Self {
            initial_ring_s: body.initial_ring_s,
            steps: body.steps,
            confirm_external: body.confirm_external,
        }
    }
}

/// Stato «attivo» di follow-me e filtro segretaria.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ActiveBody {
    pub active: bool,
}

/// Filtro segretaria; lo stato «attivo» non cambia.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretaryFilterBody {
    pub secretaries: Vec<String>,
    #[serde(default)]
    pub strategy: FilterStrategy,
    /// Assente: il predefinito.
    pub ring_seconds: Option<u8>,
    #[serde(default)]
    pub pass_numbers: Vec<String>,
    #[serde(default)]
    pub pass_extensions: Vec<String>,
    #[serde(default)]
    pub no_answer: FilterExit,
}

impl From<SecretaryFilterBody> for secretary::SecretaryFilterInput {
    fn from(body: SecretaryFilterBody) -> Self {
        Self {
            secretaries: body.secretaries,
            strategy: body.strategy,
            ring_seconds: body.ring_seconds,
            pass_numbers: body.pass_numbers,
            pass_extensions: body.pass_extensions,
            no_answer: body.no_answer,
        }
    }
}

/// Interno che entra nella postazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OccupantBody {
    pub extension: String,
}

// --- Query degli elenchi ---

/// Query dell'elenco degli interni. I filtri sono testo, letto qui: un
/// valore sbagliato è 422 `validation` sul suo campo.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ExtensionListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del numero o del nome, senza distinguere maiuscole.
    pub q: Option<String>,
    /// Solo postazioni (`true`) o solo interni (`false`).
    pub hot_desk: Option<String>,
    /// Solo con questa classe; vuoto: solo senza classe.
    pub class_of_service: Option<String>,
}

/// Query dell'elenco delle postazioni.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeskListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Solo occupate (`true`) o libere (`false`).
    pub occupied: Option<String>,
}

/// `true`/`false` di un filtro; altro è 422 sul campo.
fn bool_filter(field: &'static str, value: Option<&str>) -> Result<Option<bool>, ApiError> {
    match value {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(ApiError::invalid_field(
            field,
            format!("Il filtro «{field}» vale «true» o «false»."),
        )),
    }
}

fn not_found(message: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", message)
}

/// `NotFound` del servizio con il messaggio dell'interno.
fn extension_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => not_found("L'interno non esiste."),
        error => error.into(),
    }
}

// --- Interni ---

/// Soggetto d'audit di una scrittura dell'interno: il numero, più
/// `webrtc true|false` quando la richiesta accende o spegne il telefono nel
/// browser (Ruling P7 del pezzo 12a). Mai la password.
fn webrtc_subject(number: &str, webrtc: Option<bool>) -> String {
    match webrtc {
        Some(on) => format!("{number} webrtc {on}"),
        None => number.to_string(),
    }
}

/// Interni del tenant, per numero.
#[utoipa::path(
    get, path = "/api/v1/extensions", tag = "extensions",
    params(ExtensionListQuery),
    responses(
        (status = 200, body = ListResponse<Extension>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<ExtensionListQuery>,
) -> Result<Json<ListResponse<Extension>>, ApiError> {
    let hot_desk = bool_filter("hot_desk", query.hot_desk.as_deref())?;
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<Extension> = service::list_extensions(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|extension| hot_desk.is_none_or(|wanted| extension.hot_desk == wanted))
        .filter(|extension| match query.class_of_service.as_deref() {
            None => true,
            Some("") => extension.class_of_service.is_none(),
            Some(class) => extension.class_of_service.as_deref() == Some(class),
        })
        .filter(|extension| {
            needle.as_deref().is_none_or(|needle| {
                extension.number.to_lowercase().contains(needle)
                    || extension.display_name.to_lowercase().contains(needle)
            })
        })
        .map(Extension::from)
        .collect();
    items.sort_by(|a, b| a.number.cmp(&b.number));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.number.clone(), page)?))
}

/// Crea un interno: 201 con la password SIP, unica volta.
#[utoipa::path(
    post, path = "/api/v1/extensions", tag = "extensions",
    request_body = NewExtensionBody,
    responses(
        (status = 201, body = CreatedExtension),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<NewExtensionBody>,
) -> Result<(StatusCode, Json<CreatedExtension>), ApiError> {
    let input = NewExtension {
        number: body.number,
        display_name: body.display_name,
        outbound_caller_id: body.outbound_caller_id,
    };
    let webrtc = body.webrtc.unwrap_or(false);
    let created =
        service::create_extension_full(&state, &session.ctx, input, body.encryption, webrtc)
            .await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionCreate,
        &webrtc_subject(&created.number, webrtc.then_some(true)),
    )
    .await;
    let extension = service::get_extension(&state, &session.ctx, &created.number).await?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedExtension {
            extension: extension.into(),
            sip_password: created.sip_password,
        }),
    ))
}

/// Dettaglio dell'interno, con l'utente legato.
#[utoipa::path(
    get, path = "/api/v1/extensions/{number}", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 200, body = ExtensionDetail),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<ExtensionDetail>, ApiError> {
    Ok(Json(detail(&state, &session.ctx, &number).await?))
}

async fn detail(
    state: &AppState,
    ctx: &TenantContext,
    number: &str,
) -> Result<ExtensionDetail, ApiError> {
    let extension = service::get_extension(state, ctx, number)
        .await
        .map_err(extension_not_found)?;
    let user = service::linked_user(state, ctx, number)
        .await
        .map_err(extension_not_found)?;
    Ok(ExtensionDetail {
        extension: extension.into(),
        user: user.map(Into::into),
    })
}

/// Modifica l'interno: solo i campi presenti, tutti validati prima di
/// scrivere, una rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/extensions/{number}", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = ExtensionPatchBody,
    responses(
        (status = 200, body = Extension),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<ExtensionPatchBody>,
) -> Result<Json<Extension>, ApiError> {
    let changes = ExtensionPatch::from(body);
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let webrtc = changes.webrtc;
    let info = service::patch(&state, &session.ctx, &number, changes)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionUpdate,
        &webrtc_subject(&number, webrtc),
    )
    .await;
    Ok(Json(info.into()))
}

/// Cancella l'interno; 409 `in_use` se è la destinazione di qualcosa.
#[utoipa::path(
    delete, path = "/api/v1/extensions/{number}", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 204, description = "Interno cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete_extension(&state, &session.ctx, &number)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionDelete,
        &number,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Imposta il PIN di accesso alle postazioni (si conserva solo l'hash).
#[utoipa::path(
    put, path = "/api/v1/extensions/{number}/pin", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = PinBody,
    responses(
        (status = 200, body = Extension),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_pin(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<PinBody>,
) -> Result<Json<Extension>, ApiError> {
    service::set_pin(&state, &session.ctx, &number, &body.pin)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionPinSet,
        &number,
    )
    .await;
    let info = service::get_extension(&state, &session.ctx, &number)
        .await
        .map_err(extension_not_found)?;
    Ok(Json(info.into()))
}

/// Toglie il PIN.
#[utoipa::path(
    delete, path = "/api/v1/extensions/{number}/pin", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 204, description = "PIN tolto"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn clear_pin(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::clear_pin(&state, &session.ctx, &number)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionPinClear,
        &number,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Rigenera la password SIP e la restituisce (il telefono va
/// riconfigurato).
#[utoipa::path(
    post, path = "/api/v1/extensions/{number}/sip-password", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 200, body = SipPassword),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn sip_password(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<SipPassword>, ApiError> {
    let created = service::regenerate_sip_password(&state, &session.ctx, &number)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionSipPassword,
        &number,
    )
    .await;
    Ok(Json(SipPassword {
        sip_password: created.sip_password,
    }))
}

/// Utenti che si possono legare a un interno, per `username`. Solo con la
/// sessione: un'applicazione riceve 403 `user_required`.
#[utoipa::path(
    get, path = "/api/v1/extensions/linkable-users", tag = "extensions",
    params(ListQuery),
    responses(
        (status = 200, body = ListResponse<LinkableUser>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn linkable_users(
    State(state): State<AppState>,
    user: V1User,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<LinkableUser>>, ApiError> {
    let mut items: Vec<LinkableUser> = service::linkable_users(&state, &user.ctx)
        .await?
        .into_iter()
        .map(|user| LinkableUser {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            extension: user.extension,
        })
        .collect();
    items.sort_by(|a, b| a.username.cmp(&b.username));
    Ok(Json(paginate(items, |item| item.username.clone(), query)?))
}

/// Lega l'interno a un utente (`user_id`) o lo scollega (`null`). Solo con
/// la sessione; l'audit lo scrive il servizio.
#[utoipa::path(
    put, path = "/api/v1/extensions/{number}/user", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = UserLinkBody,
    responses(
        (status = 200, body = UserLink),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn set_user(
    State(state): State<AppState>,
    user: V1User,
    Path(number): Path<String>,
    V1Json(body): V1Json<UserLinkBody>,
) -> Result<Json<UserLink>, ApiError> {
    let Some(user_id) = body.user_id else {
        return Err(ApiError::invalid_field(
            "user_id",
            "Indica «user_id»: l'utente da legare o null per scollegare.",
        ));
    };
    service::set_user_link(
        &state,
        &user.ctx,
        &user.principal.user_id,
        &number,
        user_id.as_deref(),
    )
    .await
    .map_err(extension_not_found)?;
    let linked = service::linked_user(&state, &user.ctx, &number)
        .await
        .map_err(extension_not_found)?;
    Ok(Json(UserLink {
        number,
        user: linked.map(Into::into),
    }))
}

// --- Follow-me ---

async fn follow_me_view(
    state: &AppState,
    ctx: &TenantContext,
    number: &str,
) -> Result<FollowMe, ApiError> {
    let found = follow_me::get(state, ctx, number)
        .await
        .map_err(extension_not_found)?
        .ok_or_else(|| not_found("L'interno non ha un follow-me."))?;
    let active = follow_me::active(state, ctx, number).await?;
    Ok(FollowMe {
        initial_ring_s: found.initial_ring_s,
        steps: found.steps,
        confirm_external: found.confirm_external,
        active,
    })
}

fn on_off(number: &str, active: bool) -> String {
    format!("{number}: {}", if active { "on" } else { "off" })
}

/// Follow-me dell'interno; 404 se l'interno non esiste o non ne ha uno.
#[utoipa::path(
    get, path = "/api/v1/extensions/{number}/follow-me", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 200, body = FollowMe),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_follow_me(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<FollowMe>, ApiError> {
    Ok(Json(follow_me_view(&state, &session.ctx, &number).await?))
}

/// Imposta la catena del follow-me (lo stato «attivo» non cambia).
#[utoipa::path(
    put, path = "/api/v1/extensions/{number}/follow-me", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = FollowMeBody,
    responses(
        (status = 200, body = FollowMe),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn put_follow_me(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<FollowMeBody>,
) -> Result<Json<FollowMe>, ApiError> {
    follow_me::set(&state, &session.ctx, &number, Some(body.into()))
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionFollowMe,
        &number,
    )
    .await;
    Ok(Json(follow_me_view(&state, &session.ctx, &number).await?))
}

/// Attiva o disattiva il follow-me (AstDB): 404 senza follow-me, 503 con
/// Asterisk non raggiungibile (nulla cambia).
#[utoipa::path(
    patch, path = "/api/v1/extensions/{number}/follow-me", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = ActiveBody,
    responses(
        (status = 200, body = FollowMe),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_follow_me(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<ActiveBody>,
) -> Result<Json<FollowMe>, ApiError> {
    follow_me_view(&state, &session.ctx, &number).await?;
    follow_me::set_active(&state, &session.ctx, &number, body.active)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionFollowMeActive,
        &on_off(&number, body.active),
    )
    .await;
    Ok(Json(follow_me_view(&state, &session.ctx, &number).await?))
}

/// Toglie il follow-me (e la sua chiave in AstDB).
#[utoipa::path(
    delete, path = "/api/v1/extensions/{number}/follow-me", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 204, description = "Follow-me tolto"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_follow_me(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    follow_me::set(&state, &session.ctx, &number, None)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionFollowMeDelete,
        &number,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

// --- Filtro segretaria ---

async fn filter_view(
    state: &AppState,
    session: &V1Tenant,
    number: &str,
) -> Result<SecretaryFilterView, ApiError> {
    let numbers_visible = session.caller.permits(Module::PersonalData, Level::Lettura);
    secretary::get_for_viewer(state, &session.ctx, number, numbers_visible)
        .await
        .map_err(extension_not_found)?
        .map(SecretaryFilterView::from)
        .ok_or_else(|| not_found("L'interno non ha un filtro segretaria."))
}

/// Filtro segretaria dell'interno; i numeri di `pass_numbers` sono
/// mascherati senza `PersonalData: Lettura`.
#[utoipa::path(
    get, path = "/api/v1/extensions/{number}/secretary-filter", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 200, body = SecretaryFilterView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_secretary_filter(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<SecretaryFilterView>, ApiError> {
    Ok(Json(filter_view(&state, &session, &number).await?))
}

/// Imposta il filtro segretaria (lo stato «attivo» non cambia).
#[utoipa::path(
    put, path = "/api/v1/extensions/{number}/secretary-filter", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = SecretaryFilterBody,
    responses(
        (status = 200, body = SecretaryFilterView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn put_secretary_filter(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<SecretaryFilterBody>,
) -> Result<Json<SecretaryFilterView>, ApiError> {
    let filter = secretary::SecretaryFilterInput::from(body).into_filter(&number);
    secretary::set(&state, &session.ctx, &number, Some(filter))
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionSecretaryFilter,
        &number,
    )
    .await;
    Ok(Json(filter_view(&state, &session, &number).await?))
}

/// Attiva o disattiva il filtro segretaria (AstDB): 404 senza filtro, 503
/// con Asterisk non raggiungibile.
#[utoipa::path(
    patch, path = "/api/v1/extensions/{number}/secretary-filter", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = ActiveBody,
    responses(
        (status = 200, body = SecretaryFilterView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_secretary_filter(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<ActiveBody>,
) -> Result<Json<SecretaryFilterView>, ApiError> {
    filter_view(&state, &session, &number).await?;
    secretary::toggle(&state, &session.ctx, &number, body.active)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionSecretaryFilterActive,
        &on_off(&number, body.active),
    )
    .await;
    Ok(Json(filter_view(&state, &session, &number).await?))
}

/// Toglie il filtro segretaria; 404 se non c'è.
#[utoipa::path(
    delete, path = "/api/v1/extensions/{number}/secretary-filter", tag = "extensions",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 204, description = "Filtro tolto"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_secretary_filter(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    filter_view(&state, &session, &number).await?;
    secretary::set(&state, &session.ctx, &number, None)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ExtensionSecretaryFilterDelete,
        &number,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

// --- Postazioni ---

async fn desk(state: &AppState, ctx: &TenantContext, desk: &str) -> Result<HotDesk, ApiError> {
    hotdesk::status(state, ctx)
        .await?
        .into_iter()
        .find(|status| status.desk == desk)
        .map(HotDesk::from)
        .ok_or_else(|| not_found("La postazione non esiste."))
}

/// Gli errori di `hotdesk::login` sul campo del corpo v1 (`extension`, non
/// `user` del form di oggi).
fn login_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::Malformed {
            field: "user",
            message,
        } => ServiceError::Malformed {
            field: "extension",
            message,
        }
        .into(),
        ServiceError::ReferenceMissing {
            field: "user",
            message,
        } => ServiceError::ReferenceMissing {
            field: "extension",
            message,
        }
        .into(),
        ServiceError::NotFound => not_found("La postazione non esiste."),
        error => error.into(),
    }
}

/// Postazioni condivise, per numero.
#[utoipa::path(
    get, path = "/api/v1/hot-desks", tag = "hot-desks",
    params(DeskListQuery),
    responses(
        (status = 200, body = ListResponse<HotDesk>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_desks(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<DeskListQuery>,
) -> Result<Json<ListResponse<HotDesk>>, ApiError> {
    let occupied = bool_filter("occupied", query.occupied.as_deref())?;
    let mut items: Vec<HotDesk> = hotdesk::status(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|status| occupied.is_none_or(|wanted| status.occupant.is_some() == wanted))
        .map(HotDesk::from)
        .collect();
    items.sort_by(|a, b| a.desk.cmp(&b.desk));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.desk.clone(), page)?))
}

/// Una postazione; 404 se il numero non è una postazione.
#[utoipa::path(
    get, path = "/api/v1/hot-desks/{desk}", tag = "hot-desks",
    params(("desk" = String, Path, description = "Numero della postazione")),
    responses(
        (status = 200, body = HotDesk),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_desk(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<HotDesk>, ApiError> {
    Ok(Json(desk(&state, &session.ctx, &number).await?))
}

/// Fa entrare un interno nella postazione, come dal pannello (senza PIN).
#[utoipa::path(
    put, path = "/api/v1/hot-desks/{desk}/occupant", tag = "hot-desks",
    params(("desk" = String, Path, description = "Numero della postazione")),
    request_body = OccupantBody,
    responses(
        (status = 200, body = HotDesk),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_occupant(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<OccupantBody>,
) -> Result<Json<HotDesk>, ApiError> {
    hotdesk::login(&state, &session.ctx, &number, &body.extension)
        .await
        .map_err(login_error)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::HotDeskLogin,
        &format!("{number} ← {}", body.extension),
    )
    .await;
    Ok(Json(desk(&state, &session.ctx, &number).await?))
}

/// Libera la postazione; 204 anche se era già libera.
#[utoipa::path(
    delete, path = "/api/v1/hot-desks/{desk}/occupant", tag = "hot-desks",
    params(("desk" = String, Path, description = "Numero della postazione")),
    responses(
        (status = 204, description = "Postazione libera"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn free_desk(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    hotdesk::logout(&state, &session.ctx, &number)
        .await
        .map_err(login_error)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::HotDeskLogout,
        &number,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_secrets() {
        let pin = PinBody {
            pin: "4711".to_string(),
        };
        assert!(!format!("{pin:?}").contains("4711"));
        let password = SipPassword {
            sip_password: "segreto-sip".to_string(),
        };
        assert!(!format!("{password:?}").contains("segreto-sip"));
    }
}
