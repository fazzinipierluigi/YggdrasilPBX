//! Server function delle pagine degli interni (`/{t}/admin/extensions`).
//!
//! Ogni funzione riceve il tenant come argomento: il backend
//! (`yggdrasil_server::ui_extensions`) controlla il permesso dichiarato in
//! `UI_SERVER_FNS` su quel tenant prima di leggere qualunque dato, e lavora
//! solo sul database di quel tenant.
//!
//! La password SIP esce dal server solo nella risposta di
//! [`extension_create`] e di [`extension_regenerate_password`]
//! ([`SipCredentials`]): mai negli elenchi, nei dettagli o nell'HTML delle
//! pagine.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Porta SIP dei telefoni (trasporti UDP e TCP della configurazione
/// generata, `pjsip.conf`).
pub const SIP_PORT: u16 = 5060;

/// Stato di registrazione di un telefono, letto da Asterisk (ARI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegistrationState {
    /// Il telefono è registrato (endpoint `online`).
    Registered,
    /// Nessun telefono registrato (endpoint `offline`).
    NotRegistered,
    /// Asterisk risponde ma non sa dire lo stato (o l'endpoint non è ancora
    /// caricato).
    Unknown,
    /// Asterisk non risponde: lo stato non si può leggere.
    Unavailable,
}

impl RegistrationState {
    /// Testo mostrato nella pagina.
    pub fn label(self) -> &'static str {
        match self {
            RegistrationState::Registered => "Registrato",
            RegistrationState::NotRegistered => "Non registrato",
            RegistrationState::Unknown => "Sconosciuto",
            RegistrationState::Unavailable => "Non disponibile",
        }
    }
}

/// Se e come la pagina mostra le chiamate in corso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallsAvailability {
    /// L'utente non ha il permesso sulle chiamate attive: niente colonna.
    Hidden,
    /// Asterisk non risponde: "non disponibile".
    Unavailable,
    /// Conteggi noti.
    Known,
}

/// Riga dell'elenco degli interni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionRow {
    pub number: String,
    pub display_name: String,
    pub outbound_caller_id: Option<String>,
    pub registration: RegistrationState,
    /// Chiamate in corso dell'interno; `None` se non note o non visibili
    /// (vedi [`ExtensionList::calls`]).
    pub active_calls: Option<u32>,
}

/// Risposta di [`extensions_list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionList {
    pub rows: Vec<ExtensionRow>,
    /// Asterisk ha risposto alla lettura degli stati di registrazione.
    pub registration_available: bool,
    pub calls: CallsAvailability,
}

/// Dettaglio di un interno (risposta di [`extension_get`]): mai la
/// password SIP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionDetail {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub outbound_caller_id: Option<String>,
    pub registration: RegistrationState,
    pub active_calls: Option<u32>,
    pub calls: CallsAvailability,
    /// Indirizzo del server SIP per i telefoni (l'host con cui il browser
    /// raggiunge la UI), se noto.
    pub sip_server: Option<String>,
    pub sip_port: u16,
}

/// Credenziali SIP di un interno appena creato o con la password appena
/// rigenerata: l'unica occasione in cui la password esce dal server.
/// `Debug` la oscura, così non finisce nei log per sbaglio.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SipCredentials {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
    pub sip_server: Option<String>,
    pub sip_port: u16,
}

impl std::fmt::Debug for SipCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SipCredentials")
            .field("number", &self.number)
            .field("display_name", &self.display_name)
            .field("sip_username", &self.sip_username)
            .field("sip_password", &"<oscurata>")
            .field("sip_server", &self.sip_server)
            .field("sip_port", &self.sip_port)
            .finish()
    }
}

/// Ciò che riguarda l'eliminazione di un interno (risposta di
/// [`extension_blockers`]): le rotte in entrata che la bloccano e le code
/// di cui è membro (che non la bloccano). I nomi delle rotte solo a chi ha
/// `Routes: Elenco`, i numeri delle code solo a chi ha `Queues: Elenco`;
/// agli altri quante sono (`hidden_*`, con l'elenco vuoto).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionUsage {
    pub routes: Vec<String>,
    pub queues: Vec<String>,
    pub hidden_routes: u32,
    pub hidden_queues: u32,
}

/// Dati del modulo di un interno (creazione e modifica). CallerID vuoto:
/// nessuno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionInput {
    pub number: String,
    pub display_name: String,
    pub outbound_caller_id: String,
}

/// Elenco degli interni del tenant con stato di registrazione e chiamate in
/// corso. Accesso dichiarato: `Extensions: Elenco`.
#[server(prefix = "/api", endpoint = "extensions_list")]
pub async fn extensions_list(tenant: String) -> Result<ExtensionList, ManageError> {
    (super::manage::manage_backend()?.extensions_list)(tenant).await
}

/// Dettaglio di un interno; `None` se non esiste. Accesso dichiarato:
/// `Extensions: Lettura`.
#[server(prefix = "/api", endpoint = "extension_get")]
pub async fn extension_get(
    tenant: String,
    number: String,
) -> Result<Option<ExtensionDetail>, ManageError> {
    (super::manage::manage_backend()?.extension_get)(tenant, number).await
}

/// Rotte in entrata che hanno l'interno come destinazione (e ne bloccano
/// l'eliminazione) e code di cui è membro. Accesso dichiarato:
/// `Extensions: Scrittura` (serve solo alla conferma di eliminazione).
#[server(prefix = "/api", endpoint = "extension_blockers")]
pub async fn extension_blockers(
    tenant: String,
    number: String,
) -> Result<ExtensionUsage, ManageError> {
    (super::manage::manage_backend()?.extension_blockers)(tenant, number).await
}

/// Crea l'interno e restituisce le credenziali SIP (una sola volta).
/// Accesso dichiarato: `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_create")]
pub async fn extension_create(
    tenant: String,
    number: String,
    display_name: String,
    outbound_caller_id: String,
) -> Result<SipCredentials, ManageError> {
    (super::manage::manage_backend()?.extension_create)(
        tenant,
        ExtensionInput {
            number,
            display_name,
            outbound_caller_id,
        },
    )
    .await
}

/// Modifica nome e CallerID dell'interno `number` (il numero non cambia).
/// Accesso dichiarato: `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_update")]
pub async fn extension_update(
    tenant: String,
    number: String,
    display_name: String,
    outbound_caller_id: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.extension_update)(
        tenant,
        ExtensionInput {
            number,
            display_name,
            outbound_caller_id,
        },
    )
    .await
}

/// Elimina l'interno e torna all'elenco. Accesso dichiarato:
/// `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_delete")]
pub async fn extension_delete(tenant: String, number: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.extension_delete)(tenant, number).await
}

/// Nuova password SIP dell'interno, restituita una sola volta. Accesso
/// dichiarato: `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_regenerate_password")]
pub async fn extension_regenerate_password(
    tenant: String,
    number: String,
) -> Result<SipCredentials, ManageError> {
    (super::manage::manage_backend()?.extension_regenerate_password)(tenant, number).await
}
