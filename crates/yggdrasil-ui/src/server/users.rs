//! Tipi e server function di utenti, ruoli e cambio della password (Fase 4,
//! pezzo 1): pagine `/{t}/admin/users`, `/{t}/admin/roles`, `/{t}/password`
//! e `/platform/admin/tenants`, e operazioni della TUI (che passano dalle
//! stesse funzioni di [`UsersBackend`]).
//!
//! Le regole (spec §6) stanno tutte nei servizi del server
//! (`services::users`, `services::roles`): qui e nel backend solo la
//! guardia di rotta, la conversione dei campi e le viste. Le azioni
//! permesse su ogni riga ([`UserActionsView`], [`RoleRow::editable`],
//! [`RoleChoice::assignable`], [`ModuleView::max_level`]) le calcola il
//! servizio, così la pagina mostra solo ciò che il servizio accetterebbe.
//!
//! Le password (scelte, generate, attuali, nuove) non compaiono mai nel
//! `Debug` dei tipi.

use super::manage::{AccessLevel, ManageError};
use super::secret::SecretString;
use crate::users as texts;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

// ------------------------------------------------------------- utenti ----

/// Azioni che chi guarda può fare su un utente (calcolate dal servizio con
/// le regole di §6.3-§6.6): le altre non compaiono.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct UserActionsView {
    /// Nome ed email.
    pub edit: bool,
    /// Disattivazione o riattivazione.
    pub toggle_active: bool,
    pub delete: bool,
    pub reset_password: bool,
    pub set_roles: bool,
}

/// Un utente del tenant come lo mostrano elenco e TUI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct UserRow {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub active: bool,
    pub must_change_password: bool,
    /// `auth_source` è `local` (password gestita dal centralino).
    pub local: bool,
    /// Slug dei ruoli assegnati.
    pub roles: Vec<String>,
    /// Numero dell'interno legato.
    pub extension: Option<String>,
    /// Ultimo accesso (secondi Unix).
    pub last_login_unix: Option<i64>,
    pub actions: UserActionsView,
}

/// Un ruolo fra cui scegliere nell'assegnazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleChoice {
    pub slug: String,
    pub name: String,
    pub is_system: bool,
    /// Chi guarda può concederlo o toglierlo (§6.2; la piattaforma sempre).
    pub assignable: bool,
}

/// Pagina dell'elenco degli utenti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsersView {
    pub users: Vec<UserRow>,
    /// Cursore della pagina successiva (`after` di [`ui_users_list`]).
    pub next_cursor: Option<String>,
    /// Ruoli del tenant, per la creazione e l'assegnazione.
    pub roles: Vec<RoleChoice>,
    /// Chi guarda ha `Users: Scrittura` propria (crea utenti).
    pub can_write: bool,
    /// Id dell'utente della sessione.
    pub self_id: String,
}

/// Dati di un utente nuovo.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserInput {
    pub username: String,
    pub display_name: String,
    /// Vuota: nessuna email.
    pub email: String,
    /// Password temporanea scelta; vuota: la genera il server.
    pub password: String,
    /// Slug dei ruoli.
    pub roles: Vec<String>,
}

impl std::fmt::Debug for UserInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserInput")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("password", &"<nascosta>")
            .field("roles", &self.roles)
            .finish()
    }
}

/// Nome, email e stato di un utente (tutti e tre, come si vogliono dopo la
/// modifica).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserUpdateInput {
    pub display_name: String,
    /// Vuota: nessuna email.
    pub email: String,
    pub active: bool,
}

/// Utente appena creato e, se generata, la password temporanea: esce solo
/// in questa risposta.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedUserView {
    pub user: UserRow,
    pub generated_password: Option<String>,
}

impl std::fmt::Debug for CreatedUserView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedUserView")
            .field("user", &self.user)
            .field(
                "generated_password",
                &self.generated_password.as_ref().map(|_| "<nascosta>"),
            )
            .finish()
    }
}

/// Esito della reimpostazione: la password generata (solo in questa
/// risposta) o `None` se l'ha scelta chi agisce.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordResetView {
    pub username: String,
    pub generated_password: Option<String>,
}

impl std::fmt::Debug for PasswordResetView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordResetView")
            .field("username", &self.username)
            .field(
                "generated_password",
                &self.generated_password.as_ref().map(|_| "<nascosta>"),
            )
            .finish()
    }
}

// -------------------------------------------------------------- ruoli ----

/// Livello di un modulo in un ruolo (`module` come nell'API: `Users`,
/// `Extensions`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct GrantView {
    pub module: String,
    pub level: AccessLevel,
}

/// Un modulo del catalogo, con nome e descrizione italiani (da
/// `Module::label_it` e `Module::description_it`) e il livello più alto che
/// chi guarda può concedere (i suoi livelli propri; `Nessuno` per la
/// piattaforma, che non modifica i ruoli del tenant).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleView {
    pub module: String,
    pub label: String,
    pub description: String,
    pub max_level: AccessLevel,
}

/// Un ruolo del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct RoleRow {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub priority: u8,
    pub is_system: bool,
    /// Utenti che lo hanno.
    pub users: u64,
    /// Un livello per ogni modulo del catalogo.
    pub grants: Vec<GrantView>,
    /// Chi guarda può modificarlo (§6.2).
    pub editable: bool,
    /// Chi guarda può eliminarlo (resta il controllo degli utenti che lo
    /// hanno, fatto dal servizio).
    pub deletable: bool,
}

/// Pagina dei ruoli.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolesView {
    pub roles: Vec<RoleRow>,
    pub modules: Vec<ModuleView>,
    /// Priorità più alta che chi guarda può dare a un ruolo (la propria).
    pub max_priority: u8,
    /// Chi guarda ha `Users: Scrittura` propria (crea ruoli).
    pub can_write: bool,
}

/// Dati di un ruolo da creare o modificare (lo slug non cambia).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleInput {
    pub slug: String,
    pub name: String,
    /// Vuota: nessuna descrizione.
    pub description: String,
    pub priority: u8,
    /// I moduli assenti valgono `Nessuno`.
    pub grants: Vec<GrantView>,
}

// --------------------------------------------------------- piattaforma ----

/// Un tenant visto dalla piattaforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct PlatformTenantRow {
    pub slug: String,
    pub display_name: String,
    pub active: bool,
}

/// Utenti di un tenant visti dalla piattaforma, con i ruoli assegnabili.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformTenantUsersView {
    pub tenant: String,
    pub users: Vec<UserRow>,
    pub roles: Vec<RoleChoice>,
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::UsersBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome. Il primo
    /// argomento delle funzioni del tenant è il tenant; quello delle
    /// funzioni `ui_platform_tenant_users_*` lo slug del tenant su cui agisce
    /// la piattaforma.
    #[derive(Debug, Clone, Copy)]
    pub struct UsersBackend {
        /// Ricerca `q`, pagina dopo il cursore `after` (vuoto: la prima).
        pub ui_users_list: fn(String, String, String) -> ManageFuture<UsersView>,
        pub ui_users_get: fn(String, String) -> ManageFuture<UserRow>,
        pub ui_users_create: fn(String, UserInput) -> ManageFuture<CreatedUserView>,
        pub ui_users_update: fn(String, String, UserUpdateInput) -> ManageFuture<UserRow>,
        pub ui_users_delete: fn(String, String) -> ManageFuture<()>,
        pub ui_users_set_roles: fn(String, String, Vec<String>) -> ManageFuture<UserRow>,
        /// Password scelta; vuota: la genera il server.
        pub ui_users_reset_password: fn(String, String, String) -> ManageFuture<PasswordResetView>,
        pub ui_roles_list: fn(String) -> ManageFuture<RolesView>,
        pub ui_roles_get: fn(String, String) -> ManageFuture<RoleRow>,
        pub ui_roles_create: fn(String, RoleInput) -> ManageFuture<RoleRow>,
        pub ui_roles_update: fn(String, RoleInput) -> ManageFuture<RoleRow>,
        pub ui_roles_delete: fn(String, String) -> ManageFuture<()>,
        pub ui_roles_modules: fn(String) -> ManageFuture<Vec<ModuleView>>,
        /// Password attuale e nuova.
        pub ui_change_password: fn(String, String, String) -> ManageFuture<()>,
        pub ui_platform_tenants_list: fn() -> ManageFuture<Vec<PlatformTenantRow>>,
        pub ui_platform_tenant_users_list: fn(String) -> ManageFuture<PlatformTenantUsersView>,
        pub ui_platform_tenant_users_create: fn(String, UserInput) -> ManageFuture<CreatedUserView>,
        pub ui_platform_tenant_users_set_roles:
            fn(String, String, Vec<String>) -> ManageFuture<UserRow>,
        pub ui_platform_tenant_users_reset_password:
            fn(String, String, String) -> ManageFuture<PasswordResetView>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<UsersBackend, ManageError> {
    Ok(super::manage::manage_backend()?.users)
}

/// Priorità dal campo del modulo; non un intero da 0 a 255: l'errore del
/// campo (il limite 99 lo controlla il servizio).
pub fn parse_priority(value: &str) -> Result<u8, ManageError> {
    value
        .trim()
        .parse::<u8>()
        .map_err(|_| ManageError::at("priority", texts::INVALID_ROLE_PRIORITY))
}

/// Voci dei permessi dal campo del modulo (vedi [`texts::parse_grants`]).
pub fn grants_of(value: &str) -> Result<Vec<GrantView>, ManageError> {
    texts::parse_grants(value).ok_or_else(|| ManageError::at("grants", texts::INVALID_GRANTS))
}

// ------------------------------------------------ server function: utenti ----

/// Stato della password della sessione del tenant, messo nel contesto
/// dalla guardia delle pagine: `required` con la sessione limitata (la
/// password va cambiata prima di tutto il resto).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordChange {
    pub required: bool,
}

/// [`PasswordChange`] della pagina corrente (anche nel client, dal valore
/// del server).
pub fn current_password_change() -> PasswordChange {
    leptos::prelude::SharedValue::new(|| {
        leptos::prelude::use_context::<PasswordChange>().unwrap_or_default()
    })
    .into_inner()
}

/// Utenti del tenant (ricerca `q`, pagina dopo `after`). `Users: Elenco`.
#[server(prefix = "/api", endpoint = "ui_users_list")]
pub async fn ui_users_list(
    tenant: String,
    #[server(default)] q: String,
    #[server(default)] after: String,
) -> Result<UsersView, ManageError> {
    (backend()?.ui_users_list)(tenant, q, after).await
}

/// Un utente. `Users: Lettura`.
#[server(prefix = "/api", endpoint = "ui_users_get")]
pub async fn ui_users_get(tenant: String, id: String) -> Result<UserRow, ManageError> {
    (backend()?.ui_users_get)(tenant, id).await
}

/// Crea un utente; `roles` separati da virgole, `password` vuota per farla
/// generare. `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_users_create")]
pub async fn ui_users_create(
    tenant: String,
    username: String,
    display_name: String,
    #[server(default)] email: String,
    #[server(default)] password: SecretString,
    #[server(default)] roles: String,
) -> Result<CreatedUserView, ManageError> {
    let input = UserInput {
        username,
        display_name,
        email,
        password: password.into_inner(),
        roles: texts::parse_roles(&roles),
    };
    (backend()?.ui_users_create)(tenant, input).await
}

/// Nome, email e stato di un utente. `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_users_update")]
pub async fn ui_users_update(
    tenant: String,
    id: String,
    display_name: String,
    #[server(default)] email: String,
    active: bool,
) -> Result<UserRow, ManageError> {
    let input = UserUpdateInput {
        display_name,
        email,
        active,
    };
    (backend()?.ui_users_update)(tenant, id, input).await
}

/// Elimina un utente. `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_users_delete")]
pub async fn ui_users_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_users_delete)(tenant, id).await
}

/// Ruoli di un utente (`roles` separati da virgole, tutti quelli voluti).
/// `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_users_set_roles")]
pub async fn ui_users_set_roles(
    tenant: String,
    id: String,
    #[server(default)] roles: String,
) -> Result<UserRow, ManageError> {
    (backend()?.ui_users_set_roles)(tenant, id, texts::parse_roles(&roles)).await
}

/// Reimposta la password di un utente (`password` vuota: generata).
/// `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_users_reset_password")]
pub async fn ui_users_reset_password(
    tenant: String,
    id: String,
    #[server(default)] password: SecretString,
) -> Result<PasswordResetView, ManageError> {
    (backend()?.ui_users_reset_password)(tenant, id, password.into_inner()).await
}

// ------------------------------------------------- server function: ruoli ----

/// Ruoli del tenant con il catalogo dei moduli. `Users: Elenco`.
#[server(prefix = "/api", endpoint = "ui_roles_list")]
pub async fn ui_roles_list(tenant: String) -> Result<RolesView, ManageError> {
    (backend()?.ui_roles_list)(tenant).await
}

/// Un ruolo. `Users: Lettura`.
#[server(prefix = "/api", endpoint = "ui_roles_get")]
pub async fn ui_roles_get(tenant: String, slug: String) -> Result<RoleRow, ManageError> {
    (backend()?.ui_roles_get)(tenant, slug).await
}

/// Crea un ruolo; `grants` come `Extensions:Scrittura,Users:Elenco`.
/// `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_roles_create")]
pub async fn ui_roles_create(
    tenant: String,
    slug: String,
    name: String,
    #[server(default)] description: String,
    priority: String,
    #[server(default)] grants: String,
) -> Result<RoleRow, ManageError> {
    let input = RoleInput {
        slug,
        name,
        description,
        priority: parse_priority(&priority)?,
        grants: grants_of(&grants)?,
    };
    (backend()?.ui_roles_create)(tenant, input).await
}

/// Modifica un ruolo personalizzato (tutti i campi, come si vogliono dopo).
/// `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_roles_update")]
pub async fn ui_roles_update(
    tenant: String,
    slug: String,
    name: String,
    #[server(default)] description: String,
    priority: String,
    #[server(default)] grants: String,
) -> Result<RoleRow, ManageError> {
    let input = RoleInput {
        slug,
        name,
        description,
        priority: parse_priority(&priority)?,
        grants: grants_of(&grants)?,
    };
    (backend()?.ui_roles_update)(tenant, input).await
}

/// Elimina un ruolo personalizzato senza utenti. `Users: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_roles_delete")]
pub async fn ui_roles_delete(tenant: String, slug: String) -> Result<(), ManageError> {
    (backend()?.ui_roles_delete)(tenant, slug).await
}

/// Catalogo dei moduli con il livello più alto concedibile da chi chiede.
/// `Users: Elenco`.
#[server(prefix = "/api", endpoint = "ui_roles_modules")]
pub async fn ui_roles_modules(tenant: String) -> Result<Vec<ModuleView>, ManageError> {
    (backend()?.ui_roles_modules)(tenant).await
}

// ------------------------------------------- server function: password ----

/// Cambia la password dell'utente della sessione (`TenantSelf`, ammessa
/// anche con la sessione limitata): toglie l'obbligo del cambio e chiude
/// le altre sessioni.
#[server(prefix = "/api", endpoint = "ui_change_password")]
pub async fn ui_change_password(
    tenant: String,
    current_password: SecretString,
    new_password: SecretString,
) -> Result<(), ManageError> {
    (backend()?.ui_change_password)(
        tenant,
        current_password.into_inner(),
        new_password.into_inner(),
    )
    .await
}

// ------------------------------------------ server function: piattaforma ----

/// Tenant del centralino. Sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_platform_tenants_list")]
pub async fn ui_platform_tenants_list() -> Result<Vec<PlatformTenantRow>, ManageError> {
    (backend()?.ui_platform_tenants_list)().await
}

/// Utenti del tenant `slug` con i suoi ruoli. Sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_platform_tenant_users_list")]
pub async fn ui_platform_tenant_users_list(
    slug: String,
) -> Result<PlatformTenantUsersView, ManageError> {
    (backend()?.ui_platform_tenant_users_list)(slug).await
}

/// Crea un utente nel tenant `slug`. Sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_platform_tenant_users_create")]
pub async fn ui_platform_tenant_users_create(
    slug: String,
    username: String,
    display_name: String,
    #[server(default)] email: String,
    #[server(default)] password: SecretString,
    #[server(default)] roles: String,
) -> Result<CreatedUserView, ManageError> {
    let input = UserInput {
        username,
        display_name,
        email,
        password: password.into_inner(),
        roles: texts::parse_roles(&roles),
    };
    (backend()?.ui_platform_tenant_users_create)(slug, input).await
}

/// Ruoli di un utente del tenant `slug`, senza le regole di concessione
/// del tenant (§6.6). Sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_platform_tenant_users_set_roles")]
pub async fn ui_platform_tenant_users_set_roles(
    slug: String,
    id: String,
    #[server(default)] roles: String,
) -> Result<UserRow, ManageError> {
    (backend()?.ui_platform_tenant_users_set_roles)(slug, id, texts::parse_roles(&roles)).await
}

/// Reimposta la password di un utente del tenant `slug`. Sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "ui_platform_tenant_users_reset_password")]
pub async fn ui_platform_tenant_users_reset_password(
    slug: String,
    id: String,
    #[server(default)] password: SecretString,
) -> Result<PasswordResetView, ManageError> {
    (backend()?.ui_platform_tenant_users_reset_password)(slug, id, password.into_inner()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_passwords() {
        let input = UserInput {
            username: "mrossi".to_string(),
            display_name: "Mario".to_string(),
            password: "segreta-123".to_string(),
            ..UserInput::default()
        };
        assert!(!format!("{input:?}").contains("segreta-123"));
        let reset = PasswordResetView {
            username: "mrossi".to_string(),
            generated_password: Some("generata-456".to_string()),
        };
        assert!(!format!("{reset:?}").contains("generata-456"));
    }

    /// Gli argomenti delle server function hanno `Debug` derivato da
    /// `#[server]`: le password devono restare nascoste anche lì.
    #[test]
    fn server_fn_args_debug_hides_passwords() {
        use crate::server::{PlatformLogin, SecretString, TenantLogin};
        let secret = || SecretString::from("segreta-789".to_string());
        let debugs = [
            format!(
                "{:?}",
                UiUsersCreate {
                    tenant: "demo".into(),
                    username: "mrossi".into(),
                    display_name: "Mario".into(),
                    email: String::new(),
                    password: secret(),
                    roles: String::new(),
                }
            ),
            format!(
                "{:?}",
                UiPlatformTenantUsersCreate {
                    slug: "demo".into(),
                    username: "mrossi".into(),
                    display_name: "Mario".into(),
                    email: String::new(),
                    password: secret(),
                    roles: String::new(),
                }
            ),
            format!(
                "{:?}",
                UiUsersResetPassword {
                    tenant: "demo".into(),
                    id: "u1".into(),
                    password: secret()
                }
            ),
            format!(
                "{:?}",
                UiPlatformTenantUsersResetPassword {
                    slug: "demo".into(),
                    id: "u1".into(),
                    password: secret(),
                }
            ),
            format!(
                "{:?}",
                UiChangePassword {
                    tenant: "demo".into(),
                    current_password: secret(),
                    new_password: secret(),
                }
            ),
            format!(
                "{:?}",
                TenantLogin {
                    tenant: "demo".into(),
                    username: "mrossi".into(),
                    password: secret()
                }
            ),
            format!(
                "{:?}",
                PlatformLogin {
                    username: "root".into(),
                    password: secret()
                }
            ),
        ];
        for debug in debugs {
            assert!(
                !debug.contains("segreta-789"),
                "password nel Debug: {debug}"
            );
            assert!(debug.contains("<nascosta>"), "{debug}");
        }
    }

    #[test]
    fn secret_string_reads_back_and_deserializes_as_plain_string() {
        let secret: SecretString = serde_json::from_str("\"abc\"").unwrap();
        assert_eq!(secret.expose(), "abc");
        assert_eq!(serde_json::to_string(&secret).unwrap(), "\"abc\"");
    }

    #[test]
    fn priority_and_grants_fields_report_their_field() {
        assert_eq!(parse_priority(" 10 "), Ok(10));
        assert_eq!(
            parse_priority("dieci").unwrap_err().field.as_deref(),
            Some("priority")
        );
        assert_eq!(
            grants_of("Users:Tutto").unwrap_err().field.as_deref(),
            Some("grants")
        );
    }
}
