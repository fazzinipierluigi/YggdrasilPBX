//! Server function delle pagine dei trunk (`/{t}/admin/trunks`).
//!
//! Come per interni e code, il tenant è un argomento e il backend
//! (`yggdrasil_server::ui_trunks`) controlla il permesso su quel tenant
//! prima di leggere qualunque dato.
//!
//! La password di un trunk con registrazione entra solo dai moduli
//! ([`trunk_create`], [`trunk_update`]) e non esce mai: elenchi e dettagli
//! dicono solo se è impostata ([`TrunkDetail::password_set`]); vuota in
//! modifica vuol dire "invariata".

use super::extensions::RegistrationState;
use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

fn default_transport() -> String {
    "udp".to_string()
}

fn default_encryption() -> String {
    "nessuna".to_string()
}

/// Porta SIP proposta per un nuovo trunk.
pub const DEFAULT_TRUNK_PORT: u16 = 5060;

/// Come il provider riconosce il centralino, come
/// `yggdrasil_telephony::trunk::TrunkAuthMode` (che non si compila per il
/// browser). Il valore dei moduli è quello delle API REST.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum TrunkMode {
    Registration,
    Ip,
}

impl TrunkMode {
    /// Tutti, nell'ordine in cui la pagina li propone.
    pub const ALL: [TrunkMode; 2] = [TrunkMode::Registration, TrunkMode::Ip];

    /// Valore nel modulo e nelle API REST.
    pub fn value(self) -> &'static str {
        match self {
            TrunkMode::Registration => "registration",
            TrunkMode::Ip => "ip",
        }
    }

    /// Inverso di [`TrunkMode::value`].
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.value() == value)
    }

    /// Nome breve mostrato nella pagina.
    pub fn label(self) -> &'static str {
        match self {
            TrunkMode::Registration => "Con registrazione",
            TrunkMode::Ip => "Per indirizzo IP",
        }
    }

    /// Spiegazione per chi sceglie.
    pub fn description(self) -> &'static str {
        match self {
            TrunkMode::Registration => {
                "Il centralino si registra presso il provider con il nome utente e la password che il provider ti ha dato. È il caso più comune per i provider VoIP."
            }
            TrunkMode::Ip => {
                "Il provider riconosce il centralino dal suo indirizzo IP, senza credenziali. Serve l'approvazione dell'amministratore della piattaforma prima che funzioni."
            }
        }
    }
}

/// Stato di un trunk: per quelli con registrazione lo stato dell'endpoint
/// letto da Asterisk; per quelli per indirizzo IP l'approvazione della
/// piattaforma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum TrunkStatus {
    Registration(RegistrationState),
    /// Per IP, in attesa dell'approvazione.
    Pending,
    /// Per IP, approvato: è nella configurazione.
    Approved,
    /// Per IP, rifiutato o revocato dalla piattaforma.
    Rejected,
}

impl TrunkStatus {
    /// Testo mostrato nella pagina.
    pub fn label(self) -> &'static str {
        match self {
            TrunkStatus::Registration(state) => state.label(),
            TrunkStatus::Pending => "In attesa di approvazione",
            TrunkStatus::Approved => "Approvato",
            TrunkStatus::Rejected => "Rifiutato",
        }
    }

    /// Il trunk è nella configurazione generata (con registrazione sempre,
    /// per IP solo se approvato): le rotte che lo usano instradano.
    pub fn is_active(self) -> bool {
        matches!(self, TrunkStatus::Registration(_) | TrunkStatus::Approved)
    }
}

/// Riga dell'elenco dei trunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct TrunkRow {
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub auth_mode: TrunkMode,
    pub caller_id: Option<String>,
    pub status: TrunkStatus,
}

/// Risposta di [`trunks_list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkList {
    pub rows: Vec<TrunkRow>,
    /// Asterisk ha risposto alla lettura degli stati di registrazione.
    pub registration_available: bool,
}

/// Rotte che usano un trunk, per verso. I nomi solo a chi ha
/// `Routes: Elenco`; agli altri quante sono (`hidden_routes`, con gli
/// elenchi vuoti).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkUsage {
    pub outbound: Vec<String>,
    pub inbound: Vec<String>,
    pub hidden_routes: u32,
}

impl TrunkUsage {
    pub fn is_empty(&self) -> bool {
        self.outbound.is_empty() && self.inbound.is_empty() && self.hidden_routes == 0
    }
}

/// Dettaglio di un trunk (risposta di [`trunk_get`]): mai la password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkDetail {
    /// «Accetta numeri non miei»: sulle uscite rinviate fuori passa il
    /// numero di chi chiama davvero.
    #[serde(default)]
    pub accepts_foreign_cli: bool,
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub auth_mode: TrunkMode,
    /// Vuoto per i trunk per IP.
    pub username: String,
    pub caller_id: Option<String>,
    pub status: TrunkStatus,
    /// Motivo del rifiuto, se la piattaforma l'ha dato.
    pub rejection_reason: Option<String>,
    /// Il trunk ha una password salvata (non mostrata).
    pub password_set: bool,
    /// Rotte che lo usano: solo a chi vede le rotte (`Routes: Elenco`).
    pub used_by: Option<TrunkUsage>,
    /// Trasporto verso l'operatore: `udp` o `tls`
    /// (`crate::security::TRUNK_TRANSPORTS`).
    #[serde(default = "default_transport")]
    pub transport: String,
    /// Cifratura verso l'operatore (`crate::security::ENCRYPTION_CHOICES`).
    #[serde(default = "default_encryption")]
    pub encryption: String,
}

/// Scelte del modulo del trunk (risposta di [`trunk_form_options`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkFormChoices {
    /// Il SIP cifrato è acceso sulla piattaforma: trasporto TLS e
    /// cifratura si possono scegliere.
    pub tls_available: bool,
}

/// Dati del modulo di un trunk. `port` è il testo del campo (il server lo
/// valida); `auth_mode` il valore di [`TrunkMode::value`]; `password` vuota
/// in modifica lascia quella salvata. `Debug` oscura la password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkInput {
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: String,
    pub auth_mode: String,
    pub username: String,
    pub password: String,
    pub caller_id: String,
    /// `udp` o `tls`; vuoto: resta il salvato (`udp` per un trunk nuovo).
    #[serde(default)]
    pub transport: String,
    /// `nessuna`, `preferita` o `obbligatoria`; vuoto: resta la salvata.
    #[serde(default)]
    pub encryption: String,
}

impl std::fmt::Debug for TrunkInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrunkInput")
            .field("name", &self.name)
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("auth_mode", &self.auth_mode)
            .field("username", &self.username)
            .field("password", &"<oscurata>")
            .field("caller_id", &self.caller_id)
            .field("transport", &self.transport)
            .field("encryption", &self.encryption)
            .finish()
    }
}

/// Password di un trunk come argomento delle server function: le struct
/// generate da `#[server]` derivano sempre `Debug`, questo campo lo oscura.
/// Nel modulo e in JSON è una stringa (`transparent`).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TrunkPassword(pub String);

impl From<String> for TrunkPassword {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl std::fmt::Debug for TrunkPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("\"<oscurata>\"")
    }
}

/// Elenco dei trunk del tenant con il loro stato. Accesso dichiarato:
/// `Trunks: Elenco`.
#[server(prefix = "/api", endpoint = "trunks_list")]
pub async fn trunks_list(tenant: String) -> Result<TrunkList, ManageError> {
    (super::manage::manage_backend()?.trunks_list)(tenant).await
}

/// Dettaglio di un trunk; `None` se non esiste. Accesso dichiarato:
/// `Trunks: Lettura`.
#[server(prefix = "/api", endpoint = "trunk_get")]
pub async fn trunk_get(tenant: String, name: String) -> Result<Option<TrunkDetail>, ManageError> {
    (super::manage::manage_backend()?.trunk_get)(tenant, name).await
}

/// Rotte che usano il trunk (e ne bloccano l'eliminazione). Accesso
/// dichiarato: `Trunks: Scrittura` (serve solo alla conferma).
#[server(prefix = "/api", endpoint = "trunk_blockers")]
pub async fn trunk_blockers(tenant: String, name: String) -> Result<TrunkUsage, ManageError> {
    (super::manage::manage_backend()?.trunk_blockers)(tenant, name).await
}

/// Crea il trunk e porta al suo dettaglio. Accesso dichiarato:
/// `Trunks: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "trunk_create")]
pub async fn trunk_create(
    tenant: String,
    name: String,
    display_name: String,
    host: String,
    port: String,
    auth_mode: String,
    username: String,
    password: TrunkPassword,
    caller_id: String,
    #[server(default)] transport: String,
    #[server(default)] encryption: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.trunk_create)(
        tenant,
        TrunkInput {
            name,
            display_name,
            host,
            port,
            auth_mode,
            username,
            password: password.0,
            caller_id,
            transport,
            encryption,
        },
    )
    .await
}

/// Modifica il trunk `name` (il nome non cambia; password vuota =
/// invariata) e ricarica il dettaglio. Accesso dichiarato:
/// `Trunks: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "trunk_update")]
pub async fn trunk_update(
    tenant: String,
    name: String,
    display_name: String,
    host: String,
    port: String,
    auth_mode: String,
    username: String,
    password: TrunkPassword,
    caller_id: String,
    #[server(default)] transport: String,
    #[server(default)] encryption: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.trunk_update)(
        tenant,
        TrunkInput {
            name,
            display_name,
            host,
            port,
            auth_mode,
            username,
            password: password.0,
            caller_id,
            transport,
            encryption,
        },
    )
    .await
}

/// Scelte del modulo del trunk (se il SIP cifrato è acceso). Accesso
/// dichiarato: `Trunks: Scrittura`.
#[server(prefix = "/api", endpoint = "trunk_form_options")]
pub async fn trunk_form_options(tenant: String) -> Result<TrunkFormChoices, ManageError> {
    (super::manage::manage_backend()?.trunk_form_options)(tenant).await
}

/// Elimina il trunk e torna all'elenco. Accesso dichiarato:
/// `Trunks: Scrittura`.
#[server(prefix = "/api", endpoint = "trunk_delete")]
pub async fn trunk_delete(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.trunk_delete)(tenant, name).await
}

/// Chiede di nuovo l'approvazione di un trunk per IP rifiutato (torna in
/// attesa). Accesso dichiarato: `Trunks: Scrittura`.
#[server(prefix = "/api", endpoint = "trunk_request_approval")]
pub async fn trunk_request_approval(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.trunk_request_approval)(tenant, name).await
}

// --- Listino e limite di canali (Fase 2) ------------------------------------

/// Riga del listino di un trunk, come `yggdrasil_telephony::trunk::TariffLine`
/// (stessa forma JSON): importi interi in decimillesimi della valuta (vedi
/// [`crate::routing::format_amount`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TariffLine {
    /// Solo cifre, confrontato col numero come esce verso il trunk.
    pub prefix: String,
    /// Prezzo al minuto.
    pub per_minute: u32,
    /// Scatto alla risposta.
    pub setup: u32,
}

/// Listino e limite di chiamate contemporanee di un trunk (risposta di
/// [`trunk_pricing`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkPricingView {
    pub tariff: Vec<TariffLine>,
    /// `None`: nessun limite.
    pub max_channels: Option<u32>,
}

/// Listino e limite del trunk `name`; `None` se non esiste. Accesso
/// dichiarato: `Trunks: Lettura`.
#[server(prefix = "/api", endpoint = "trunk_pricing")]
pub async fn trunk_pricing(
    tenant: String,
    name: String,
) -> Result<Option<TrunkPricingView>, ManageError> {
    (super::manage::manage_backend()?.trunk_pricing)(tenant, name).await
}

/// Sostituisce il listino del trunk (`tariff`: JSON di `Vec<TariffLine>`,
/// vuoto: nessun listino) e ricarica la pagina. Accesso dichiarato:
/// `Trunks: Scrittura`.
#[server(prefix = "/api", endpoint = "trunk_tariff_set")]
pub async fn trunk_tariff_set(
    tenant: String,
    name: String,
    tariff: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.trunk_tariff_set)(tenant, name, tariff).await
}

/// Imposta il limite di chiamate contemporanee del trunk (`max_channels`:
/// da 1 a 1000, vuoto: nessun limite) e ricarica la pagina. Accesso
/// dichiarato: `Trunks: Scrittura`.
#[server(prefix = "/api", endpoint = "trunk_limit_set")]
pub async fn trunk_limit_set(
    tenant: String,
    name: String,
    max_channels: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.trunk_limit_set)(tenant, name, max_channels).await
}
