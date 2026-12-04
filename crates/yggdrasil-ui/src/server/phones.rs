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

use super::manage::ManageError;
use leptos::prelude::*;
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

/// La scheda «Impostazioni» del provisioning del tenant. `Debug` è scritto
/// a mano: mai il token nei log (spec §4 e §9.6).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl std::fmt::Debug for ProvisioningSettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisioningSettingsView")
            .field("url", &self.url.as_deref().map(mask_prov_url))
            .field("url_masked", &self.url_masked)
            .field("enabled", &self.enabled)
            .field("previous_until_unix", &self.previous_until_unix)
            .field("sip_host", &self.sip_host)
            .field("resync_min", &self.resync_min)
            .field("language", &self.language)
            .field("networks", &self.networks)
            .finish()
    }
}

/// URL di provisioning con il token mascherato (`/_prov/***/`), per i
/// `Debug`; lo stesso formato di `mask_url` di `yggdrasil-telephony`, che
/// questo crate (compilato anche in WebAssembly) non può usare.
pub fn mask_prov_url(url: &str) -> String {
    match url.split_once("/_prov/") {
        Some((head, rest)) => {
            let tail = rest.split_once('/').map_or("", |(_, t)| t);
            format!("{head}/_prov/***/{tail}")
        }
        None => url.to_string(),
    }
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

// ---------------------------------------------------- server function ----

/// Elenco dei telefoni. Accesso dichiarato: `Phones: Elenco`.
#[server(prefix = "/api", endpoint = "phones_list")]
pub async fn phones_list(tenant: String) -> Result<PhonesView, ManageError> {
    (phones_backend()?.list)(tenant).await
}

/// Pagina del telefono con l'anteprima mascherata; `None` se il MAC non è
/// nell'inventario. Accesso dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_get")]
pub async fn phone_get(
    tenant: String,
    mac: String,
) -> Result<Option<PhoneDetailView>, ManageError> {
    (phones_backend()?.get)(tenant, mac).await
}

/// URL del provisioning con il token sempre mascherato, per il riquadro
/// «Come collegarlo»; `None` con il provisioning spento. Accesso
/// dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_connect_url")]
pub async fn phone_connect_url(tenant: String) -> Result<Option<String>, ManageError> {
    (phones_backend()?.connect_url)(tenant).await
}

/// Interni da proporre nel modulo: quelli con posti liberi, più quello del
/// telefono `mac` (vuoto per un telefono nuovo). Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_choices")]
pub async fn phone_choices(tenant: String, mac: String) -> Result<PhoneFormOptions, ManageError> {
    (phones_backend()?.form_options)(tenant, mac).await
}

/// Crea il telefono e porta alla sua pagina. Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_create")]
pub async fn phone_create(
    tenant: String,
    mac: String,
    vendor: String,
    model: String,
    #[server(default)] extension: String,
    #[server(default)] transport: String,
    #[server(default)] label: String,
) -> Result<(), ManageError> {
    (phones_backend()?.create)(
        tenant,
        PhoneForm {
            mac,
            vendor,
            model,
            extension,
            transport,
            label,
        },
    )
    .await
}

/// Modifica il telefono `mac`. Accesso dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_update")]
pub async fn phone_update(
    tenant: String,
    mac: String,
    vendor: String,
    model: String,
    #[server(default)] extension: String,
    #[server(default)] transport: String,
    #[server(default)] label: String,
) -> Result<(), ManageError> {
    (phones_backend()?.update)(
        tenant,
        PhoneForm {
            mac,
            vendor,
            model,
            extension,
            transport,
            label,
        },
    )
    .await
}

/// Elimina il telefono e torna all'elenco. Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_delete")]
pub async fn phone_delete(tenant: String, mac: String) -> Result<(), ManageError> {
    (phones_backend()?.delete)(tenant, mac).await
}

/// Telefoni sconosciuti degli ultimi 7 giorni. Accesso dichiarato:
/// `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phones_unknown")]
pub async fn phones_unknown(tenant: String) -> Result<Vec<UnknownPhoneRow>, ManageError> {
    (phones_backend()?.unknown)(tenant).await
}

/// Toglie un telefono sconosciuto dall'elenco. Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_unknown_delete")]
pub async fn phone_unknown_delete(tenant: String, mac: String) -> Result<(), ManageError> {
    (phones_backend()?.unknown_delete)(tenant, mac).await
}

/// Impostazioni del provisioning; l'URL con il token solo a chi ha
/// `Phones: Scrittura`. Accesso dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "provisioning_settings")]
pub async fn provisioning_settings(
    tenant: String,
) -> Result<ProvisioningSettingsView, ManageError> {
    (phones_backend()?.settings)(tenant).await
}

/// Salva le impostazioni del provisioning. Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "provisioning_settings_save")]
pub async fn provisioning_settings_save(
    tenant: String,
    #[server(default)] sip_host: String,
    resync_min: String,
    language: String,
    #[server(default)] networks: String,
) -> Result<(), ManageError> {
    (phones_backend()?.settings_save)(
        tenant,
        ProvisioningForm {
            sip_host,
            resync_min,
            language,
            networks,
        },
    )
    .await
}

/// Crea un URL nuovo: il vecchio vale ancora 7 giorni, o smette subito con
/// `immediate` a `true`. Accesso dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "provisioning_rotate")]
pub async fn provisioning_rotate(
    tenant: String,
    #[server(default)] immediate: String,
) -> Result<(), ManageError> {
    (phones_backend()?.rotate)(tenant, immediate == "true").await
}

/// Telefoni assegnati all'interno `number` (pagina dell'interno). Accesso
/// dichiarato: `Phones: Elenco`.
#[server(prefix = "/api", endpoint = "extension_phones")]
pub async fn extension_phones(
    tenant: String,
    number: String,
) -> Result<Vec<PhoneRow>, ManageError> {
    (phones_backend()?.of_extension)(tenant, number).await
}

/// Provisioning della piattaforma. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_provisioning")]
pub async fn platform_provisioning() -> Result<PlatformProvisioningView, ManageError> {
    (phones_backend()?.platform)().await
}

/// Salva il provisioning della piattaforma (con l'indirizzo del client).
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_provisioning_save")]
pub async fn platform_provisioning_save(
    #[server(default)] public_url: String,
    #[server(default)] sip_host: String,
    #[server(default)] allow_plain_http: String,
) -> Result<(), ManageError> {
    (phones_backend()?.platform_save)(PlatformProvisioningForm {
        public_url,
        sip_host,
        allow_plain_http,
    })
    .await
}

#[cfg(feature = "ssr")]
pub use backend::{PhonesBackend, phones_backend};

#[cfg(feature = "ssr")]
mod backend {
    use super::{
        PhoneDetailView, PhoneForm, PhoneFormOptions, PhoneRow, PhonesView,
        PlatformProvisioningForm, PlatformProvisioningView, ProvisioningForm,
        ProvisioningSettingsView, UnknownPhoneRow,
    };
    use crate::server::manage::{ManageError, ManageFuture};

    /// Implementazione lato server delle server function dei telefoni e del
    /// provisioning, fornita da `yggdrasil-server` (`ui_phones`) nel campo
    /// `phones` di `ManageBackend`. Il primo argomento delle funzioni del
    /// tenant è il tenant.
    #[derive(Debug, Clone, Copy)]
    pub struct PhonesBackend {
        pub list: fn(String) -> ManageFuture<PhonesView>,
        pub get: fn(String, String) -> ManageFuture<Option<PhoneDetailView>>,
        pub connect_url: fn(String) -> ManageFuture<Option<String>>,
        pub form_options: fn(String, String) -> ManageFuture<PhoneFormOptions>,
        pub create: fn(String, PhoneForm) -> ManageFuture<()>,
        pub update: fn(String, PhoneForm) -> ManageFuture<()>,
        pub delete: fn(String, String) -> ManageFuture<()>,
        pub unknown: fn(String) -> ManageFuture<Vec<UnknownPhoneRow>>,
        pub unknown_delete: fn(String, String) -> ManageFuture<()>,
        pub settings: fn(String) -> ManageFuture<ProvisioningSettingsView>,
        pub settings_save: fn(String, ProvisioningForm) -> ManageFuture<()>,
        pub rotate: fn(String, bool) -> ManageFuture<()>,
        pub of_extension: fn(String, String) -> ManageFuture<Vec<PhoneRow>>,
        pub platform: fn() -> ManageFuture<PlatformProvisioningView>,
        pub platform_save: fn(PlatformProvisioningForm) -> ManageFuture<()>,
    }

    /// Backend di `ManageBackend`; se manca dal contesto, un errore generico.
    pub fn phones_backend() -> Result<PhonesBackend, ManageError> {
        Ok(crate::server::manage::manage_backend()?.phones)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";

    #[test]
    fn settings_view_debug_never_shows_the_token() {
        let view = ProvisioningSettingsView {
            url: Some(format!("https://pbx.example.com/_prov/{TOKEN}/")),
            url_masked: false,
            enabled: true,
            previous_until_unix: None,
            sip_host: "sip.example.com".to_string(),
            resync_min: 60,
            language: "it".to_string(),
            networks: Vec::new(),
        };
        let debug = format!("{view:?}");
        assert!(!debug.contains(TOKEN), "{debug}");
        assert!(
            debug.contains("https://pbx.example.com/_prov/***/"),
            "{debug}"
        );
    }

    #[test]
    fn mask_prov_url_keeps_the_file_and_hides_the_token() {
        assert_eq!(
            mask_prov_url(&format!("https://h/_prov/{TOKEN}/y000000000096.cfg")),
            "https://h/_prov/***/y000000000096.cfg"
        );
        assert_eq!(mask_prov_url("https://h/x"), "https://h/x");
    }
}
