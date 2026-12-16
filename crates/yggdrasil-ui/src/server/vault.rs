//! Tipi e server function del portafoglio credenziali (Fase 5, pezzo 1, spec
//! §14): la pagina «Credenziali» (`/{t}/admin/vault`, `Vault: Elenco`) e le
//! operazioni della TUI, che passano dalle stesse funzioni di
//! [`VaultBackend`].
//!
//! Le regole (spec §7-§9) stanno tutte in `services::vault` del server: qui e
//! nel backend solo la guardia di rotta, la conversione dei campi e le viste.
//!
//! Il valore di un segreto entra solo come argomento di
//! [`ui_vault_create`] e [`ui_vault_set_value`] e non esce mai: nessuna vista
//! ha un campo per il valore, solo `value_set` e l'indizio; nessun `Debug`
//! lo scrive.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Un segreto come lo mostrano elenco, dettaglio e TUI: mai il valore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct SecretRow {
    pub id: String,
    pub name: String,
    pub description: String,
    /// `token`, `basic` o `database`.
    pub kind: String,
    /// Solo per `basic`.
    pub username: Option<String>,
    /// Sempre vero dopo la creazione.
    pub value_set: bool,
    /// Ultimi 4 caratteri se il valore ha almeno 16 caratteri, altrimenti
    /// vuoto ([`crate::vault::hint_display`]).
    pub value_hint: String,
    /// Aggiornamento del valore (secondi Unix).
    pub value_updated_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
    /// Il valore si decifra con la chiave corrente.
    pub decryptable: bool,
}

/// Chi usa un segreto (vuoto fino al pezzo 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretUsage {
    pub kind: String,
    pub name: String,
}

/// Dettaglio di un segreto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretDetailView {
    pub row: SecretRow,
    pub used_by: Vec<SecretUsage>,
    /// Chi guarda può scrivere (`Vault: Scrittura`).
    pub can_write: bool,
}

/// Pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultPage {
    pub items: Vec<SecretRow>,
    /// Cursore della pagina successiva (`after` di [`ui_vault_list`]).
    pub next_after: Option<String>,
    /// Chi guarda ha `Vault: Scrittura`.
    pub can_write: bool,
    /// Almeno un segreto della pagina non si decifra (o il portafoglio è
    /// senza chiave): l'avviso in cima.
    pub undecryptable: bool,
}

/// Dati di un segreto nuovo. Il valore non compare nel `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSecretInput {
    pub name: String,
    /// Vuota: nessuna descrizione.
    pub description: String,
    /// `token`, `basic` o `database`.
    pub kind: String,
    /// Vuoto: nessun utente.
    pub username: String,
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for NewSecretInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewSecretInput")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value", &"***")
            .finish_non_exhaustive()
    }
}

/// Modifica di nome, descrizione e utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretUpdateInput {
    pub name: String,
    pub description: String,
    /// Vuoto: nessun utente.
    pub username: String,
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::VaultBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant.
    #[derive(Debug, Clone, Copy)]
    pub struct VaultBackend {
        /// Tenant e cursore (vuoto: la prima pagina).
        pub ui_vault_list: fn(String, String) -> ManageFuture<VaultPage>,
        /// Tenant e id.
        pub ui_vault_get: fn(String, String) -> ManageFuture<SecretDetailView>,
        pub ui_vault_create: fn(String, NewSecretInput) -> ManageFuture<SecretRow>,
        /// Tenant, id e campi.
        pub ui_vault_update: fn(String, String, SecretUpdateInput) -> ManageFuture<SecretRow>,
        /// Tenant, id e nuovo valore.
        pub ui_vault_set_value: fn(String, String, String) -> ManageFuture<SecretRow>,
        pub ui_vault_delete: fn(String, String) -> ManageFuture<()>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<VaultBackend, ManageError> {
    Ok(super::manage::manage_backend()?.vault)
}

// --------------------------------------------------- server function ----

/// Segreti del tenant, dal più recente, senza valori. `Vault: Elenco`.
#[server(prefix = "/api", endpoint = "ui_vault_list")]
pub async fn ui_vault_list(
    tenant: String,
    #[server(default)] after: String,
) -> Result<VaultPage, ManageError> {
    (backend()?.ui_vault_list)(tenant, after).await
}

/// Dettaglio di un segreto, senza valore. `Vault: Lettura`.
#[server(prefix = "/api", endpoint = "ui_vault_get")]
pub async fn ui_vault_get(tenant: String, id: String) -> Result<SecretDetailView, ManageError> {
    (backend()?.ui_vault_get)(tenant, id).await
}

/// Crea un segreto: `kind` è `token`, `basic` o `database`, `username` vuoto
/// per nessuno. `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_vault_create")]
pub async fn ui_vault_create(
    tenant: String,
    name: String,
    #[server(default)] description: String,
    kind: String,
    #[server(default)] username: String,
    value: String,
) -> Result<SecretRow, ManageError> {
    let input = NewSecretInput {
        name,
        description,
        kind,
        username,
        value,
    };
    (backend()?.ui_vault_create)(tenant, input).await
}

/// Cambia nome, descrizione e utente. `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_vault_update")]
pub async fn ui_vault_update(
    tenant: String,
    id: String,
    name: String,
    #[server(default)] description: String,
    #[server(default)] username: String,
) -> Result<SecretRow, ManageError> {
    let input = SecretUpdateInput {
        name,
        description,
        username,
    };
    (backend()?.ui_vault_update)(tenant, id, input).await
}

/// Sostituisce il valore (anche per riparare un segreto non decifrabile).
/// `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_vault_set_value")]
pub async fn ui_vault_set_value(
    tenant: String,
    id: String,
    value: String,
) -> Result<SecretRow, ManageError> {
    (backend()?.ui_vault_set_value)(tenant, id, value).await
}

/// Cancella un segreto non usato. `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_vault_delete")]
pub async fn ui_vault_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_vault_delete)(tenant, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_secret_debug_hides_the_value() {
        let input = NewSecretInput {
            name: "crm".to_string(),
            description: String::new(),
            kind: "token".to_string(),
            username: String::new(),
            value: "marcatore-segretissimo".to_string(),
        };
        let debug = format!("{input:?}");
        assert!(!debug.contains("segretissimo"), "{debug}");
        assert!(debug.contains("***"), "{debug}");
    }
}
