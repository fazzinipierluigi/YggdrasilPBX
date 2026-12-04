//! Tipi delle pagine dei telefoni (`/{t}/admin/phones`) e del provisioning
//! di piattaforma (`/platform/admin/provisioning`), Fase 3, pezzo 1.
//! Li usano anche la TUI e il suo canale (`yggdrasil_server::tui_channel`).
//!
//! Il backend (`yggdrasil_server::ui_phones`) chiama il servizio
//! `services::phones`, lo stesso della REST. La password SIP e il token non
//! arrivano mai qui, salvo l'URL con il token per chi ha `Phones:
//! Scrittura` ([`ProvisioningSettingsView::url`]). Le date viaggiano in
//! secondi Unix; produttore, trasporto, lingua, schema e avvisi come i
//! valori serde del dominio (le etichette in `crate::phones`). I valori dei
//! moduli sono testo, convalidato dal server con `crate::phones`.

use serde::{Deserialize, Serialize};

/// Riga dell'elenco dei telefoni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    /// `yealink` o `snom`.
    pub vendor: String,
    pub model: String,
    pub extension: Option<String>,
    pub label: Option<String>,
    pub last_fetch_unix: Option<i64>,
    pub last_fetch_ip: Option<String>,
    /// `http` o `https`.
    pub last_fetch_scheme: Option<String>,
}

/// La scheda «Telefoni»: righe e stato del provisioning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhonesView {
    pub rows: Vec<PhoneRow>,
    /// La piattaforma ha configurato il provisioning (altrimenti
    /// `crate::phones::NOT_CONFIGURED`).
    pub enabled: bool,
}

/// Ultimo scaricamento completo della configurazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchRow {
    pub at_unix: i64,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    /// `http` o `https`.
    pub scheme: String,
}

/// Ultima richiesta rifiutata perché fuori dalle reti del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedRow {
    pub at_unix: i64,
    pub ip: String,
}

/// Pagina del telefono: mai la password SIP né il token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDetailView {
    pub phone: PhoneRow,
    /// `udp` o `tcp`.
    pub transport: String,
    pub last_fetch: Option<FetchRow>,
    pub last_refused: Option<RefusedRow>,
    /// Valori di `crate::phones::WARNINGS`, nell'ordine del servizio.
    pub warnings: Vec<String>,
    /// Anteprima della configurazione, mascherata (password `********`,
    /// token `<token>`).
    pub preview: String,
}

/// Interno proponibile nel select del modulo del telefono: solo quelli con
/// almeno un posto libero (più quello già assegnato al telefono).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSlot {
    pub number: String,
    pub display_name: String,
    /// Telefoni già assegnati.
    pub used: u8,
    /// «Telefoni registrabili» dell'interno.
    pub max: u8,
    /// Interno con postazione (hot desk): `crate::phones::DESK_MARK`.
    pub desk: bool,
}

/// Dati del modulo del telefono: interni con posti liberi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneFormOptions {
    pub extensions: Vec<ExtensionSlot>,
}

/// Telefono da creare o modificare (campi del modulo). Nella modifica il
/// MAC è quello del percorso. Interno ed etichetta vuoti: nessuno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PhoneForm {
    pub mac: String,
    pub vendor: String,
    pub model: String,
    #[serde(default)]
    pub extension: String,
    /// `udp` o `tcp`; vuoto: `udp`.
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub label: String,
}

/// Telefono sconosciuto (scheda «Sconosciuti»), con i suggerimenti per
/// precompilare «Aggiungi».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownPhoneRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub vendor_hint: Option<String>,
    pub model_hint: Option<String>,
    pub ip: String,
    pub user_agent: String,
    pub first_seen_unix: Option<i64>,
    pub last_seen_unix: Option<i64>,
    pub count: u32,
}

/// La scheda «Impostazioni» del provisioning del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvisioningSettingsView {
    /// `<public_url>/_prov/<token>/`; il token mascherato senza `Phones:
    /// Scrittura`; `None` con il provisioning spento.
    pub url: Option<String>,
    pub url_masked: bool,
    pub enabled: bool,
    /// Fine della validità del vecchio URL, se vale ancora.
    pub previous_until_unix: Option<i64>,
    /// Host SIP del tenant; vuoto: quello della piattaforma.
    pub sip_host: String,
    pub resync_min: u32,
    /// `it` o `en`.
    pub language: String,
    pub networks: Vec<String>,
}

/// Impostazioni del provisioning del tenant (campi del modulo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ProvisioningForm {
    #[serde(default)]
    pub sip_host: String,
    pub resync_min: String,
    pub language: String,
    /// Una rete per riga.
    #[serde(default)]
    pub networks: String,
}

/// Provisioning della piattaforma: la pagina e il modulo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PlatformProvisioningView {
    /// Vuoto: provisioning spento.
    pub public_url: String,
    pub sip_host: String,
    pub allow_plain_http: bool,
}

/// Provisioning della piattaforma (campi del modulo): `allow_plain_http`
/// è `true` o `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PlatformProvisioningForm {
    #[serde(default)]
    pub public_url: String,
    #[serde(default)]
    pub sip_host: String,
    #[serde(default)]
    pub allow_plain_http: String,
}
