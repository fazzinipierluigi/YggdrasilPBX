//! Tipi e server function dei token personali (Fase 4, pezzo 10, spec §19):
//! «I miei token» (`/{t}/admin/me/tokens`, ogni utente del tenant sui propri
//! token) e «Token personali» (`/{t}/admin/personal-tokens`, l'elenco del
//! tenant con `Users: Elenco`), più le operazioni della TUI, che passano
//! dalle stesse funzioni di [`PersonalTokensBackend`].
//!
//! Le regole (spec §7-§8) stanno tutte in `services::personal_tokens` del
//! server: qui e nel backend solo la guardia di rotta, la conversione dei
//! campi e le viste. Quello che chi guarda può fare
//! ([`PersonalTokenRow::can_revoke`], [`MyTokensPage::can_create`],
//! [`TokenGrantChoice::max_level`]) lo calcola il servizio, così la pagina
//! mostra solo ciò che il servizio accetterebbe.
//!
//! Il valore di un token esce una volta sola, in
//! [`CreatedPersonalTokenView::value`] della risposta di
//! [`ui_my_token_create`], e non compare mai nel `Debug`; nessun argomento
//! delle server function porta segreti.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Un token come lo mostrano elenchi, scheda e TUI: mai il valore né
/// l'hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct PersonalTokenRow {
    pub id: String,
    pub label: Option<String>,
    /// `yggp_<slug>_<id>`: la parte pubblica, per riconoscerlo.
    pub prefix: String,
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    /// «Tutti i miei permessi» o «N moduli» ([`crate::personal_tokens::grants_label`]).
    pub grants_label: String,
    pub me_access: bool,
    /// Scadenza (secondi Unix).
    pub expires_at: i64,
    /// Ultimo uso (secondi Unix), indietro al più di un minuto.
    pub last_used_at: Option<i64>,
    /// `active`, `expired` o `revoked`.
    pub status: String,
    /// Chi guarda può revocarlo: il proprio token sempre, quello di un altro
    /// con `Users: Scrittura` e proprietario entro i propri livelli.
    pub can_revoke: bool,
}

/// Scheda di un token: se funzionerebbe adesso e che cosa potrebbe fare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalTokenDetailView {
    pub row: PersonalTokenRow,
    pub usable: bool,
    /// `expired`, `revoked`, `user_disabled`, `not_allowed` o
    /// `password_change_required` ([`crate::personal_tokens::unusable_label`]).
    pub unusable_reason: Option<String>,
    /// Livelli effettivi (nome italiano del modulo, nome del livello), senza
    /// i moduli a `Nessuno`.
    pub permissions: Vec<(String, String)>,
}

/// Un modulo che l'utente può concedere a un token suo: i soli moduli con un
/// livello proprio, mai `Users`, `Applications` e `PersonalTokens`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenGrantChoice {
    /// Nome come nell'API (`Cdr`).
    pub module: String,
    /// Nome italiano.
    pub label: String,
    /// Il livello proprio (`Lettura`): il massimo concedibile.
    pub max_level: String,
}

/// Pagina di «I miei token».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyTokensPage {
    pub items: Vec<PersonalTokenRow>,
    /// Cursore della pagina successiva (`after` di [`ui_my_tokens`]).
    pub next_after: Option<String>,
    /// Chi guarda ha `PersonalTokens: Scrittura` dai propri ruoli (il
    /// breakglass non conta).
    pub can_create: bool,
    pub choices: Vec<TokenGrantChoice>,
}

/// Dati di un token personale nuovo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPersonalTokenInput {
    /// Vuota: nessuna etichetta.
    pub label: String,
    /// Durata in giorni: solo 7, 30, 90, 180 o 365.
    pub days: u32,
    /// Tutti i permessi dell'utente (`grants` ignorato).
    pub all_permissions: bool,
    /// Modulo e livello (`Cdr`, `Lettura`); i moduli assenti valgono
    /// `Nessuno`.
    pub grants: Vec<(String, String)>,
    pub me_access: bool,
}

/// Token appena creato con il suo valore: esce solo in questa risposta.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedPersonalTokenView {
    pub token: PersonalTokenRow,
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for CreatedPersonalTokenView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedPersonalTokenView")
            .field("token", &self.token)
            .field("value", &"<nascosto>")
            .finish()
    }
}

/// Pagina di «Token personali».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalTokensPage {
    pub items: Vec<PersonalTokenRow>,
    /// Cursore della pagina successiva (`after` di [`ui_personal_tokens`]).
    pub next_after: Option<String>,
    /// Utenti del tenant per il filtro: id e «Nome (utente)».
    pub users: Vec<(String, String)>,
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::PersonalTokensBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant. Le «mie» ricavano il proprietario dalla
    /// sessione, mai da un argomento.
    #[derive(Debug, Clone, Copy)]
    pub struct PersonalTokensBackend {
        /// Tenant e cursore (vuoto: la prima pagina).
        pub ui_my_tokens: fn(String, String) -> ManageFuture<MyTokensPage>,
        /// Tenant e id del token.
        pub ui_my_token_get: fn(String, String) -> ManageFuture<PersonalTokenDetailView>,
        /// Il valore solo qui.
        pub ui_my_token_create:
            fn(String, NewPersonalTokenInput) -> ManageFuture<CreatedPersonalTokenView>,
        pub ui_my_token_revoke: fn(String, String) -> ManageFuture<()>,
        /// Tenant, utente (vuoto: tutti), stato (vuoto: tutti) e cursore.
        pub ui_personal_tokens:
            fn(String, String, String, String) -> ManageFuture<PersonalTokensPage>,
        pub ui_personal_token_get: fn(String, String) -> ManageFuture<PersonalTokenDetailView>,
        pub ui_personal_token_revoke: fn(String, String) -> ManageFuture<()>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<PersonalTokensBackend, ManageError> {
    Ok(super::manage::manage_backend()?.personal_tokens)
}

/// Voci dei permessi dal campo del modulo (`Cdr:Lettura,…`): modulo e
/// livello come stringhe, senza giudicarle: nome e livello li convalida il
/// server (422 sul campo `grants`), non questo passaggio, che senza il
/// codice di stato darebbe un errore generico.
#[cfg(any(feature = "ssr", test))]
fn grant_pairs(value: &str) -> Vec<(String, String)> {
    value
        .split(crate::users::LIST_SEPARATOR)
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let (module, level) = entry.split_once(':').unwrap_or((entry, ""));
            (module.trim().to_string(), level.trim().to_string())
        })
        .collect()
}

// --------------------------------------------------- server function ----

/// Token dell'utente della sessione, dal più recente. Ogni utente del
/// tenant.
#[server(prefix = "/api", endpoint = "ui_my_tokens")]
pub async fn ui_my_tokens(
    tenant: String,
    #[server(default)] after: String,
) -> Result<MyTokensPage, ManageError> {
    (backend()?.ui_my_tokens)(tenant, after).await
}

/// Scheda di un token proprio (mai il valore); uno altrui risponde come uno
/// inesistente.
#[server(prefix = "/api", endpoint = "ui_my_token_get")]
pub async fn ui_my_token_get(
    tenant: String,
    id: String,
) -> Result<PersonalTokenDetailView, ManageError> {
    (backend()?.ui_my_token_get)(tenant, id).await
}

/// Crea un token proprio: `label` vuota per nessuna, `days` una delle durate
/// ammesse, `grants` come `Extensions:Scrittura,Cdr:Lettura` (ignorato con
/// `all_permissions`). L'unica risposta con il valore. Serve
/// `PersonalTokens: Scrittura` dai propri ruoli.
#[server(prefix = "/api", endpoint = "ui_my_token_create")]
pub async fn ui_my_token_create(
    tenant: String,
    #[server(default)] label: String,
    days: u32,
    all_permissions: bool,
    #[server(default)] grants: String,
    me_access: bool,
) -> Result<CreatedPersonalTokenView, ManageError> {
    let input = NewPersonalTokenInput {
        label,
        days,
        all_permissions,
        grants: grant_pairs(&grants),
        me_access,
    };
    (backend()?.ui_my_token_create)(tenant, input).await
}

/// Revoca un token proprio.
#[server(prefix = "/api", endpoint = "ui_my_token_revoke")]
pub async fn ui_my_token_revoke(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_my_token_revoke)(tenant, id).await
}

/// Token personali del tenant (`user_id` e `status` vuoti: tutti), dal più
/// recente. `Users: Elenco`.
#[server(prefix = "/api", endpoint = "ui_personal_tokens")]
pub async fn ui_personal_tokens(
    tenant: String,
    #[server(default)] user_id: String,
    #[server(default)] status: String,
    #[server(default)] after: String,
) -> Result<PersonalTokensPage, ManageError> {
    (backend()?.ui_personal_tokens)(tenant, user_id, status, after).await
}

/// Scheda di un token qualunque del tenant. `Users: Lettura`.
#[server(prefix = "/api", endpoint = "ui_personal_token_get")]
pub async fn ui_personal_token_get(
    tenant: String,
    id: String,
) -> Result<PersonalTokenDetailView, ManageError> {
    (backend()?.ui_personal_token_get)(tenant, id).await
}

/// Revoca il token di un altro utente. `Users: Scrittura` e proprietario
/// entro i propri livelli.
#[server(prefix = "/api", endpoint = "ui_personal_token_revoke")]
pub async fn ui_personal_token_revoke(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_personal_token_revoke)(tenant, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> PersonalTokenRow {
        PersonalTokenRow {
            id: "0123456789abcdef".to_string(),
            label: None,
            prefix: "yggp_acme_0123456789abcdef".to_string(),
            user_id: "u1".to_string(),
            username: "mrossi".to_string(),
            display_name: "Mario Rossi".to_string(),
            grants_label: "Tutti i miei permessi".to_string(),
            me_access: true,
            expires_at: 0,
            last_used_at: None,
            status: "active".to_string(),
            can_revoke: true,
        }
    }

    #[test]
    fn created_view_debug_hides_value() {
        let created = CreatedPersonalTokenView {
            token: row(),
            value: "yggp_acme_0123456789abcdef_segretissimo".to_string(),
        };
        let debug = format!("{created:?}");
        assert!(!debug.contains("segretissimo"), "{debug}");
        assert!(debug.contains("<nascosto>"), "{debug}");
    }

    #[test]
    fn grants_field_becomes_pairs_without_judging_them() {
        assert_eq!(
            grant_pairs("Cdr:Lettura, Extensions:Scrittura"),
            vec![
                ("Cdr".to_string(), "Lettura".to_string()),
                ("Extensions".to_string(), "Scrittura".to_string()),
            ]
        );
        assert!(grant_pairs("").is_empty());
        assert_eq!(
            grant_pairs("Cdr:Tutto,Boh"),
            vec![
                ("Cdr".to_string(), "Tutto".to_string()),
                ("Boh".to_string(), String::new()),
            ]
        );
    }
}
