//! Tipi delle pagine dei telefoni (`/{t}/admin/phones`) e del provisioning
//! di piattaforma (`/platform/admin/provisioning`), Fase 3, pezzi 1 e 2
//! (catalogo dei modelli, tasti, modelli dei tasti, linee in più e
//! impostazioni dei telefoni).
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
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
    /// Ultimo scaricamento della rubrica (pezzo 8).
    #[serde(default)]
    pub last_directory_unix: Option<i64>,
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
    /// Motivo (`crate::phones::REFUSED_REASONS`), se il servizio lo dà.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Linea con un interno come la scrive il file del telefono: trasporto,
/// porta e SRTP effettivi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct EffectiveLineRow {
    pub line: u8,
    pub extension: String,
    /// `udp`, `tcp` o `tls`.
    pub transport: String,
    pub port: u16,
    /// `off`, `optional` o `mandatory` (`crate::phones::SRTP_LEVELS`).
    pub srtp: String,
}

/// Pagina del telefono: mai la password SIP né il token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDetailView {
    pub phone: PhoneRow,
    /// `udp` o `tcp`.
    pub transport: String,
    pub last_fetch: Option<FetchRow>,
    pub last_refused: Option<RefusedRow>,
    /// Valori di `crate::phones::WARNINGS`, nell'ordine del servizio
    /// (anche quelli dei tasti, col dettaglio in `key_warnings`).
    pub warnings: Vec<String>,
    /// Linee con un interno, con trasporto, porta e SRTP effettivi.
    #[serde(default)]
    pub lines: Vec<EffectiveLineRow>,
    /// Anteprima della configurazione, mascherata (password `********`,
    /// token `<token>`).
    pub preview: String,
    /// Linee oltre la prima, con il loro interno (mai la password).
    #[serde(default)]
    pub extra_lines: Vec<ExtraLineRow>,
    /// Moduli di espansione montati.
    #[serde(default)]
    pub expansion_modules: u8,
    /// Impostazioni proprie del telefono; vuoto: «Come il tenant».
    #[serde(default)]
    pub overrides: OverridesForm,
    /// Impostazioni che il file scrive.
    #[serde(default)]
    pub effective: EffectiveSettingsView,
    /// `template`, `custom` o `none` (`crate::phones::KEYS_SOURCES`).
    #[serde(default)]
    pub keys_source: String,
    /// Avvisi dei tasti con la posizione.
    #[serde(default)]
    pub key_warnings: Vec<KeyWarningRow>,
    /// File personalizzato del modello: `none`, `extra` o `replace`.
    #[serde(default = "no_file_template")]
    pub file_template: String,
    /// L'anteprima è il file generato senza il file personalizzato attivo
    /// del modello (chi ha solo `Lettura`, Ruling 14): la pagina lo dice con
    /// `crate::phones::PREVIEW_WITHOUT_TEMPLATE`.
    #[serde(default)]
    pub preview_without_template: bool,
    /// Firmware desiderato, attuale e stato.
    #[serde(default)]
    pub firmware: PhoneFirmwareView,
    /// Versione desiderata che non è nella libreria (avviso
    /// `firmware_mancante`, testo con `crate::phones::firmware_missing_text`).
    #[serde(default)]
    pub missing_firmware: Option<String>,
    /// Ultimo scaricamento della rubrica (pezzo 8): mai nomi, numeri, testo
    /// cercato né contatti personali.
    #[serde(default)]
    pub last_directory: Option<DirectoryFetchRow>,
    /// URL della rubrica serviti al telefono, con il token `<token>`;
    /// `None` con la rubrica spenta o un modello senza rubrica remota.
    #[serde(default)]
    pub directory_urls: Option<Vec<DirectoryUrlRow>>,
}

/// Ultimo scaricamento della rubrica di un telefono (pezzo 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryFetchRow {
    pub at_unix: i64,
    pub ip: String,
    /// Valore di `crate::phones::DIRECTORY_FORMAT_NAMES`.
    pub format: String,
    /// `http` o `https`.
    pub scheme: String,
    /// Voci degli elenchi interni e rubrica.
    pub entries: u32,
    pub truncated: bool,
    /// La richiesta era una ricerca (mai il testo).
    pub search: bool,
    /// Risposta 304: la rubrica sul telefono era già quella.
    pub unchanged: bool,
}

/// Un URL della rubrica servito al telefono (token `<token>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryUrlRow {
    /// Nome del file (`yealink-rubrica.xml`, `directory.json`…).
    pub name: String,
    pub url: String,
}

fn no_file_template() -> String {
    "none".to_string()
}

/// Linea in più del telefono: `line` da 2; `extension` vuoto nel modulo
/// vuol dire nessuna linea.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ExtraLineRow {
    pub line: u8,
    pub extension: String,
}

/// Override del telefono (campi del modulo e della pagina): ogni valore
/// vuoto vuol dire «Come il tenant» (`crate::phones::INHERIT_FROM_TENANT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OverridesForm {
    /// `it`, `en` o vuoto.
    #[serde(default)]
    pub language: String,
    /// Fuso IANA o vuoto.
    #[serde(default)]
    pub timezone: String,
    /// `h24`, `h12` o vuoto.
    #[serde(default)]
    pub time_format: String,
    /// `default`, `ring1`…`ring5` o vuoto.
    #[serde(default)]
    pub ringtone: String,
}

/// Impostazioni effettive del telefono: override, poi tenant, poi
/// predefinito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EffectiveSettingsView {
    /// `it` o `en`.
    pub language: String,
    pub timezone: String,
    /// `h24`, `h12` o vuoto: non gestito (`crate::phones::NOT_MANAGED`).
    pub time_format: String,
    /// `default`, `ring1`…`ring5`.
    pub ringtone: String,
}

/// Avviso dei tasti (`type` serde di `KeyWarning` e i suoi campi): il
/// testo con `crate::phones::key_warning_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyWarningRow {
    /// `tasto_orfano`, `linea_senza_interno`, `modulo_non_montato` o
    /// `codice_coda_senza_code`.
    pub kind: String,
    pub module: Option<u8>,
    pub index: Option<u16>,
    pub line: Option<u8>,
    pub reason: Option<String>,
}

/// Modulo di espansione di un modello del catalogo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpansionView {
    pub name: String,
    pub keys: u16,
    pub max_modules: u8,
}

/// Modello del catalogo (dal server: la UI non ne tiene una copia).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelView {
    /// Valore serde del produttore (`crate::phones::VENDORS`).
    pub vendor: String,
    pub model: String,
    /// Base DECT: linee «Portatile N», nessun tasto.
    pub dect: bool,
    pub lines: u8,
    pub keys: u16,
    /// Posizioni (1…`line_keys`) del telefono che accettano un tasto «linea».
    pub line_keys: u16,
    pub expansion: Option<ExpansionView>,
}

/// Tasto salvato, come riga dell'editor. `kind` è un valore di
/// `crate::phones::KEY_KINDS`; `value` dipende dal tipo: numero della linea,
/// numero dell'interno, slot, numero della chiamata rapida o valore di
/// `crate::phones::SERVICE_CODES`. `label` vuota: l'etichetta predefinita.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KeyRow {
    /// 0: il telefono; 1…: i moduli di espansione.
    pub module: u8,
    /// Da 1.
    pub index: u16,
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub label: String,
}

/// Tasto che il file scrive: `action` è un valore di
/// `crate::phones::KEY_ACTIONS`, `value` il numero della linea o il numero
/// da comporre o osservare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct EffectiveKeyRow {
    pub module: u8,
    pub index: u16,
    pub action: String,
    pub value: String,
    pub label: String,
}

/// Errore di una riga dell'editor dei tasti: il messaggio è uno di
/// `crate::phones::MESSAGES`, mai il testo del dominio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyErrorRow {
    pub module: u8,
    pub index: u16,
    pub message: String,
}

/// Interno proponibile in un tasto BLF.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyExtension {
    pub number: String,
    pub display_name: String,
}

/// Valori dei Select dell'editor dei tasti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KeyChoices {
    pub extensions: Vec<KeyExtension>,
    /// Slot di tutti i lotti di parcheggio, in ordine.
    pub park_slots: Vec<u32>,
    /// Il tenant ha code (altrimenti i codici `*45`/`*46` hanno un avviso).
    pub has_queues: bool,
}

/// La scheda «Tasti» del telefono.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneKeysView {
    /// `inherit` o `custom` (`crate::phones::KEYS_MODES`).
    pub mode: String,
    /// Tasti salvati: quelli del modello del tenant con `inherit`, propri
    /// con `custom`.
    pub keys: Vec<KeyRow>,
    /// Tasti del modello del tenant (per «Personalizza partendo dal
    /// modello»); vuoto se il tenant non ne ha.
    pub template: Vec<KeyRow>,
    pub effective: Vec<EffectiveKeyRow>,
    pub warnings: Vec<KeyWarningRow>,
    pub model: ModelView,
    /// Moduli montati sul telefono.
    pub modules: u8,
    pub choices: KeyChoices,
}

/// Tasti del telefono da salvare: `mode` `inherit` (i tasti si ignorano) o
/// `custom`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KeysForm {
    pub mode: String,
    #[serde(default)]
    pub keys: Vec<KeyRow>,
}

/// Riga della scheda «Modelli dei tasti»: ogni modello fisso del catalogo,
/// con i tasti configurati (0 se il tenant non ne ha) e i telefoni che lo
/// seguono.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct KeyTemplateRow {
    pub vendor: String,
    pub model: String,
    pub keys: u32,
    pub phones: u32,
}

/// Modello dei tasti di un modello di telefono, per l'editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyTemplateView {
    pub model: ModelView,
    pub keys: Vec<KeyRow>,
    /// `None`: il tenant non l'ha ancora salvato.
    pub updated_at_unix: Option<i64>,
    pub choices: KeyChoices,
}

// ------------------------------------- file personalizzati e firmware ----

/// Riga della scheda «File personalizzati»: i modelli in uso nel tenant o
/// con un file personalizzato. Mai la sorgente (la vede anche `Lettura`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct FileTemplateRowView {
    /// Valore serde del produttore (`crate::phones::VENDORS`).
    pub vendor: String,
    pub model: String,
    /// `extra` o `replace` (`crate::phones::FILE_MODES`); `None`: il file
    /// generato (`crate::phones::MODE_GENERATED`).
    pub mode: Option<String>,
    pub updated_at_unix: Option<i64>,
    /// C'è un errore di rendering su un telefono vero (Badge «Errore»).
    pub error: bool,
    /// Telefoni del tenant di quel modello.
    pub phones: u32,
}

/// Ultimo errore del template su un telefono vero, già ripulito da
/// password e token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFailureRow {
    pub at_unix: Option<i64>,
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub message: String,
}

/// Errore della sorgente con la riga (messaggio del motore già ripulito).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateErrorRow {
    pub line: Option<u32>,
    pub message: String,
}

/// L'editor del file personalizzato (solo con `Phones: Scrittura`).
/// `Debug` scritto a mano: la sorgente può contenere segreti scritti a mano.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTemplateEditorView {
    pub model: ModelView,
    /// Il tenant ha salvato un file personalizzato per il modello.
    pub saved: bool,
    /// `extra` o `replace`; `extra` per un file non ancora salvato.
    pub mode: String,
    pub source: String,
    pub updated_at_unix: Option<i64>,
    pub last_error: Option<TemplateFailureRow>,
    /// MAC dei telefoni del modello (Select «Anteprima per»).
    pub phones: Vec<String>,
}

impl std::fmt::Debug for FileTemplateEditorView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileTemplateEditorView")
            .field("model", &self.model)
            .field("saved", &self.saved)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("updated_at_unix", &self.updated_at_unix)
            .field("last_error", &self.last_error)
            .field("phones", &self.phones)
            .finish()
    }
}

/// Esito del salvataggio: errori per riga (nulla salvato) oppure avvisi
/// (salvato: telefoni veri per cui non funziona, «Aggiunte» di Fanvil e
/// Poly). Vuoto: salvato senza avvisi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TemplateSaveOutcome {
    pub errors: Vec<TemplateErrorRow>,
    pub warnings: Vec<String>,
}

/// Anteprima di un template non salvato: il file come lo riceverebbe il
/// telefono, con password e token mascherati; con un errore il file
/// generato e gli errori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TemplatePreviewView {
    pub text: String,
    pub errors: Vec<TemplateErrorRow>,
    pub warnings: Vec<String>,
}

/// Riga della scheda «Firmware»: un modello con firmware nella libreria,
/// un predefinito o una scelta del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct FirmwareRowView {
    pub vendor: String,
    pub model: String,
    pub platform_default: Option<String>,
    /// `platform`, `off` o `version` (con `choice_version`).
    pub choice: String,
    pub choice_version: Option<String>,
    /// Versione effettiva; `None`: nessun firmware.
    pub effective: Option<String>,
    /// `platform`, `tenant`, `off` o `none` (`crate::phones::FIRMWARE_SOURCES`).
    pub source: String,
    /// Versione desiderata che non è nella libreria (`firmware_mancante`).
    pub missing: Option<String>,
    /// Versioni della libreria per il modello.
    pub available: Vec<String>,
    pub phones: u32,
    /// Telefoni con una versione letta diversa da quella effettiva.
    pub outdated: u32,
}

/// Firmware del telefono nella sua pagina (spec §9.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneFirmwareView {
    pub desired: Option<String>,
    /// `platform`, `tenant`, `off` o `none`.
    pub source: String,
    /// Versione letta dallo User-Agent dell'ultimo scaricamento.
    pub current: Option<String>,
    /// `aggiornato`, `da_aggiornare` o `sconosciuto`
    /// (`crate::phones::FIRMWARE_STATUS`).
    pub status: String,
}

impl Default for PhoneFirmwareView {
    fn default() -> Self {
        Self {
            desired: None,
            source: "none".to_string(),
            current: None,
            status: "sconosciuto".to_string(),
        }
    }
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
    /// `None`: tiene le linee salvate (nessuna per un telefono nuovo).
    #[serde(default)]
    pub extra_lines: Option<Vec<ExtraLineRow>>,
    /// Numero di moduli; `None`: tiene il valore salvato (0 per uno nuovo).
    #[serde(default)]
    pub expansion_modules: Option<String>,
    /// `None`: tiene gli override salvati (nessuno per un telefono nuovo).
    /// In una `Box`: tiene piccole le operazioni della TUI che portano il
    /// modulo.
    #[serde(default)]
    pub overrides: Option<Box<OverridesForm>>,
}

/// Telefono sconosciuto (scheda «Sconosciuti»), con i suggerimenti per
/// precompilare «Aggiungi».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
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
    /// Fuso IANA dei telefoni; vuoto: quello del tenant
    /// (`crate::phones::INHERIT_FROM_TENANT`).
    #[serde(default)]
    pub timezone: String,
    /// `h24`, `h12` o vuoto: non gestito.
    #[serde(default)]
    pub time_format: String,
    /// `default`, `ring1`…`ring5`.
    #[serde(default)]
    pub ringtone: String,
    /// `tftp://host:porta/<token>/`, con il token mascherato senza `Phones:
    /// Scrittura`; `None` con il TFTP o il provisioning spenti.
    #[serde(default)]
    pub tftp_url: Option<String>,
    /// Guida DHCP; vuota con il provisioning spento.
    #[serde(default)]
    pub dhcp: Vec<DhcpHintView>,
}

/// Una riga della guida DHCP.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DhcpHintView {
    pub option: u8,
    /// Valori serde dei produttori (`yealink`…, etichette in
    /// `crate::phones::VENDORS`); vuoto: nessun produttore (opzione 43).
    pub vendors: Vec<String>,
    /// Può contenere il token (URL): mai nei log.
    pub value: String,
    pub note: String,
    /// Valore da verificare sul telefono.
    pub assumption: bool,
}

impl std::fmt::Debug for DhcpHintView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DhcpHintView")
            .field("option", &self.option)
            .field("vendors", &self.vendors)
            .field("assumption", &self.assumption)
            .finish_non_exhaustive()
    }
}

/// Stato del listener TFTP (mai nel database).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ListenerStatusView {
    pub listening: bool,
    /// Errore del bind o dell'ascolto caduto.
    pub error: Option<String>,
    pub since_unix: Option<i64>,
    /// Trasferimenti in corso.
    pub transfers: u64,
    /// Datagrammi scartati perché da un IP non fidato.
    pub refused_untrusted: u64,
}

/// TFTP della piattaforma: la scheda e il modulo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TftpSettingsView {
    pub enabled: bool,
    pub port: u16,
    pub status: ListenerStatusView,
}

/// TFTP della piattaforma (campi del modulo): `enabled` è `true` o `false`,
/// `port` un numero (vuoto: tiene la porta corrente).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TftpForm {
    #[serde(default)]
    pub enabled: String,
    #[serde(default)]
    pub port: String,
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
            .field("timezone", &self.timezone)
            .field("time_format", &self.time_format)
            .field("ringtone", &self.ringtone)
            .field("tftp_url", &self.tftp_url.as_deref().map(mask_tftp_url))
            .field("dhcp", &self.dhcp)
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

/// URL TFTP con il token mascherato (`tftp://host:porta/***/`), per i
/// `Debug`.
pub fn mask_tftp_url(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split('/').next().unwrap_or("");
            let tail = rest.splitn(3, '/').nth(2).unwrap_or("");
            format!("{scheme}://{host}/***/{tail}")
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
    /// `None`: tiene il salvato; vuoto: il fuso del tenant.
    #[serde(default)]
    pub timezone: Option<String>,
    /// `h24` o `h12`; `None` o vuoto: tiene il salvato.
    #[serde(default)]
    pub time_format: Option<String>,
    /// `None`: tiene il salvato.
    #[serde(default)]
    pub ringtone: Option<String>,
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

/// Card «Rubrica sui telefoni» della scheda Impostazioni (pezzo 8) e form
/// della TUI. Gli URL d'esempio hanno il token solo per chi ha `Phones:
/// Scrittura` (`url_masked` falso); `Debug` è scritto a mano: mai il token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DirectorySettingsView {
    pub enabled: bool,
    pub extensions: bool,
    pub shared: bool,
    pub personal: bool,
    pub max_entries: u32,
    pub refresh_min: u32,
    pub outside_prefix: String,
    /// Ultimo salvataggio.
    pub updated_unix: Option<i64>,
    pub url_masked: bool,
    /// URL d'esempio per produttore (vuoto con il provisioning spento).
    pub formats: Vec<DirectoryFormatRow>,
    /// URL pubblico in HTTP: i contatti personali non arrivano.
    pub plain_http: bool,
}

/// Un URL d'esempio della rubrica: `vendor` serde del produttore
/// (`crate::phones::VENDORS`), `None` per il JSON servito a tutti.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryFormatRow {
    pub vendor: Option<String>,
    /// Può contenere il token: mai nei log.
    pub url: String,
}

impl std::fmt::Debug for DirectoryFormatRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryFormatRow")
            .field("vendor", &self.vendor)
            .field("url", &mask_prov_url(&self.url))
            .finish()
    }
}

impl std::fmt::Debug for DirectorySettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectorySettingsView")
            .field("enabled", &self.enabled)
            .field("extensions", &self.extensions)
            .field("shared", &self.shared)
            .field("personal", &self.personal)
            .field("max_entries", &self.max_entries)
            .field("refresh_min", &self.refresh_min)
            .field("outside_prefix", &self.outside_prefix)
            .field("updated_unix", &self.updated_unix)
            .field("url_masked", &self.url_masked)
            .field("formats", &self.formats)
            .field("plain_http", &self.plain_http)
            .finish()
    }
}

/// Rubrica sui telefoni (campi del modulo, anche della TUI): i quattro
/// interruttori `true` o `false`, i numeri come testo, convalidati dal
/// server con i testi di `crate::phones`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DirectoryForm {
    #[serde(default)]
    pub enabled: String,
    #[serde(default)]
    pub extensions: String,
    #[serde(default)]
    pub shared: String,
    #[serde(default)]
    pub personal: String,
    #[serde(default)]
    pub max_entries: String,
    #[serde(default)]
    pub refresh_min: String,
    #[serde(default)]
    pub outside_prefix: String,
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
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "phone_create")]
pub async fn phone_create(
    tenant: String,
    mac: String,
    vendor: String,
    model: String,
    #[server(default)] extension: String,
    #[server(default)] transport: String,
    #[server(default)] label: String,
    #[server(default)] extra_lines: Option<String>,
    #[server(default)] expansion_modules: Option<String>,
    #[server(default)] override_language: Option<String>,
    #[server(default)] override_timezone: Option<String>,
    #[server(default)] override_time_format: Option<String>,
    #[server(default)] override_ringtone: Option<String>,
) -> Result<(), ManageError> {
    let extra = PhoneExtras {
        extra_lines,
        expansion_modules,
        language: override_language,
        timezone: override_timezone,
        time_format: override_time_format,
        ringtone: override_ringtone,
    };
    (phones_backend()?.create)(
        tenant,
        extra.into_form(PhoneForm {
            mac,
            vendor,
            model,
            extension,
            transport,
            label,
            ..PhoneForm::default()
        })?,
    )
    .await
}

/// Modifica il telefono `mac`. Accesso dichiarato: `Phones: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "phone_update")]
pub async fn phone_update(
    tenant: String,
    mac: String,
    vendor: String,
    model: String,
    #[server(default)] extension: String,
    #[server(default)] transport: String,
    #[server(default)] label: String,
    #[server(default)] extra_lines: Option<String>,
    #[server(default)] expansion_modules: Option<String>,
    #[server(default)] override_language: Option<String>,
    #[server(default)] override_timezone: Option<String>,
    #[server(default)] override_time_format: Option<String>,
    #[server(default)] override_ringtone: Option<String>,
) -> Result<(), ManageError> {
    let extra = PhoneExtras {
        extra_lines,
        expansion_modules,
        language: override_language,
        timezone: override_timezone,
        time_format: override_time_format,
        ringtone: override_ringtone,
    };
    // Un gruppo di override parziale tiene i valori salvati dei campi che
    // non arrivano: si leggono dal telefono.
    let saved = if extra.partial_overrides() {
        (phones_backend()?.get)(tenant.clone(), mac.clone())
            .await?
            .map(|detail| detail.overrides)
    } else {
        None
    };
    (phones_backend()?.update)(
        tenant,
        extra.into_form_keeping(
            saved,
            PhoneForm {
                mac,
                vendor,
                model,
                extension,
                transport,
                label,
                ..PhoneForm::default()
            },
        )?,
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
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "provisioning_settings_save")]
pub async fn provisioning_settings_save(
    tenant: String,
    #[server(default)] sip_host: String,
    resync_min: String,
    language: String,
    #[server(default)] networks: String,
    #[server(default)] timezone: Option<String>,
    #[server(default)] time_format: Option<String>,
    #[server(default)] ringtone: Option<String>,
) -> Result<(), ManageError> {
    (phones_backend()?.settings_save)(
        tenant,
        ProvisioningForm {
            sip_host,
            resync_min,
            language,
            networks,
            timezone,
            time_format,
            ringtone,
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

/// Rubrica sui telefoni (pezzo 8); gli URL d'esempio con il token solo a
/// chi ha `Phones: Scrittura`. Accesso dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "directory_settings")]
pub async fn directory_settings(tenant: String) -> Result<DirectorySettingsView, ManageError> {
    (phones_backend()?.directory)(tenant).await
}

/// Salva la rubrica sui telefoni. Accesso dichiarato: `Phones: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "directory_settings_save")]
pub async fn directory_settings_save(
    tenant: String,
    #[server(default)] enabled: String,
    #[server(default)] extensions: String,
    #[server(default)] shared: String,
    #[server(default)] personal: String,
    #[server(default)] max_entries: String,
    #[server(default)] refresh_min: String,
    #[server(default)] outside_prefix: String,
) -> Result<(), ManageError> {
    (phones_backend()?.directory_save)(
        tenant,
        DirectoryForm {
            enabled,
            extensions,
            shared,
            personal,
            max_entries,
            refresh_min,
            outside_prefix,
        },
    )
    .await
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

/// Catalogo dei modelli (dal dominio: la UI non ne tiene una copia).
/// Accesso dichiarato: `Phones: Elenco`.
#[server(prefix = "/api", endpoint = "phone_models")]
pub async fn phone_models(tenant: String) -> Result<Vec<ModelView>, ManageError> {
    (phones_backend()?.models)(tenant).await
}

/// Scheda «Tasti» del telefono `mac`. Accesso dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_keys")]
pub async fn phone_keys(tenant: String, mac: String) -> Result<PhoneKeysView, ManageError> {
    (phones_backend()?.keys)(tenant, mac).await
}

/// Salva i tasti del telefono: `mode` `inherit`, `custom` (le righe in
/// `payload`, JSON di [`KeyRow`]) o `copy` (tasti propri copiati dal
/// modello del tenant). Gli errori di validazione tornano per riga; senza
/// errori la pagina si ricarica con l'esito. Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_keys_save")]
pub async fn phone_keys_save(
    tenant: String,
    mac: String,
    mode: String,
    #[server(default)] payload: String,
) -> Result<Vec<KeyErrorRow>, ManageError> {
    let keys = key_rows(&payload)?;
    (phones_backend()?.keys_save)(tenant, mac, KeysForm { mode, keys }).await
}

/// Scheda «Modelli dei tasti»: i modelli fissi del catalogo. Accesso
/// dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_key_templates")]
pub async fn phone_key_templates(tenant: String) -> Result<Vec<KeyTemplateRow>, ManageError> {
    (phones_backend()?.templates)(tenant).await
}

/// Modello dei tasti di `vendor`/`model` per l'editor; `None` fuori
/// catalogo o per una base DECT. Accesso dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_key_template")]
pub async fn phone_key_template(
    tenant: String,
    vendor: String,
    model: String,
) -> Result<Option<KeyTemplateView>, ManageError> {
    (phones_backend()?.template)(tenant, vendor, model).await
}

/// Salva il modello dei tasti (righe in `payload`, JSON di [`KeyRow`]):
/// errori per riga, altrimenti la pagina si ricarica con l'esito. Accesso
/// dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_key_template_save")]
pub async fn phone_key_template_save(
    tenant: String,
    vendor: String,
    model: String,
    #[server(default)] payload: String,
) -> Result<Vec<KeyErrorRow>, ManageError> {
    let keys = key_rows(&payload)?;
    (phones_backend()?.template_save)(tenant, vendor, model, keys).await
}

/// Cancella il modello dei tasti e torna alla scheda. Accesso dichiarato:
/// `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_key_template_delete")]
pub async fn phone_key_template_delete(
    tenant: String,
    vendor: String,
    model: String,
) -> Result<(), ManageError> {
    (phones_backend()?.template_delete)(tenant, vendor, model).await
}

/// Scheda «File personalizzati»: i modelli in uso o con un file
/// personalizzato, mai la sorgente. Accesso dichiarato: `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_files")]
pub async fn phone_files(tenant: String) -> Result<Vec<FileTemplateRowView>, ManageError> {
    (phones_backend()?.files)(tenant).await
}

/// L'editor del file personalizzato di `vendor`/`model`, con la sorgente;
/// `None` fuori catalogo. Accesso dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_file")]
pub async fn phone_file(
    tenant: String,
    vendor: String,
    model: String,
) -> Result<Option<FileTemplateEditorView>, ManageError> {
    (phones_backend()?.file)(tenant, vendor, model).await
}

/// Salva il file personalizzato (`mode` `extra` o `replace`): errori per
/// riga (nulla salvato) o avvisi; senza avvisi la pagina si ricarica con
/// l'esito. Accesso dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_file_save")]
pub async fn phone_file_save(
    tenant: String,
    vendor: String,
    model: String,
    mode: String,
    #[server(default)] source: String,
) -> Result<TemplateSaveOutcome, ManageError> {
    (phones_backend()?.file_save)(tenant, vendor, model, mode, source).await
}

/// Anteprima di un template non salvato per il telefono di esempio (`mac`
/// vuoto) o per un telefono del modello, con password e token mascherati.
/// Accesso dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_file_preview")]
pub async fn phone_file_preview(
    tenant: String,
    vendor: String,
    model: String,
    mode: String,
    #[server(default)] source: String,
    #[server(default)] mac: String,
) -> Result<TemplatePreviewView, ManageError> {
    (phones_backend()?.file_preview)(tenant, vendor, model, mode, source, mac).await
}

/// Toglie il file personalizzato («Ripristina il predefinito») e torna
/// alla scheda. Accesso dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_file_delete")]
pub async fn phone_file_delete(
    tenant: String,
    vendor: String,
    model: String,
) -> Result<(), ManageError> {
    (phones_backend()?.file_delete)(tenant, vendor, model).await
}

/// Scheda «Firmware»: i modelli con firmware. Accesso dichiarato:
/// `Phones: Lettura`.
#[server(prefix = "/api", endpoint = "phone_firmware")]
pub async fn phone_firmware(tenant: String) -> Result<Vec<FirmwareRowView>, ManageError> {
    (phones_backend()?.firmware)(tenant).await
}

/// Scelta del firmware di un modello: `platform`, `off` o
/// `version:<versione>` (`crate::phones::choice_value`). Accesso
/// dichiarato: `Phones: Scrittura`.
#[server(prefix = "/api", endpoint = "phone_firmware_choice")]
pub async fn phone_firmware_choice(
    tenant: String,
    vendor: String,
    model: String,
    choice: String,
) -> Result<(), ManageError> {
    (phones_backend()?.firmware_choice)(tenant, vendor, model, choice).await
}

/// Righe dell'editor dal campo `payload` (vuoto: nessuna riga).
// Usati nei corpi delle server function, compilati solo lato server.
#[cfg_attr(not(feature = "ssr"), allow(dead_code))]
fn key_rows(payload: &str) -> Result<Vec<KeyRow>, ManageError> {
    if payload.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(payload).map_err(|_| ManageError::at("keys", crate::phones::INVALID_KEYS))
}

/// Campi nuovi del modulo del telefono come arrivano dal modulo: assenti,
/// il telefono tiene i valori salvati.
// Usati nei corpi delle server function, compilati solo lato server.
#[cfg_attr(not(feature = "ssr"), allow(dead_code))]
struct PhoneExtras {
    /// `2=101,3=102`: linea e interno; interno vuoto, nessuna linea.
    extra_lines: Option<String>,
    expansion_modules: Option<String>,
    language: Option<String>,
    timezone: Option<String>,
    time_format: Option<String>,
    ringtone: Option<String>,
}

// Usati nei corpi delle server function, compilati solo lato server.
#[cfg_attr(not(feature = "ssr"), allow(dead_code))]
impl PhoneExtras {
    /// Override presenti: quanti dei quattro campi sono arrivati.
    fn overrides_sent(&self) -> usize {
        [
            &self.language,
            &self.timezone,
            &self.time_format,
            &self.ringtone,
        ]
        .iter()
        .filter(|field| field.is_some())
        .count()
    }

    /// Arriva solo una parte del gruppo di override.
    fn partial_overrides(&self) -> bool {
        (1..4).contains(&self.overrides_sent())
    }

    fn into_form(self, form: PhoneForm) -> Result<PhoneForm, ManageError> {
        self.into_form_keeping(None, form)
    }

    /// Come `into_form`; i campi di override che non arrivano prendono il
    /// valore di `saved` (gli override salvati), vuoto se manca.
    fn into_form_keeping(
        self,
        saved: Option<OverridesForm>,
        form: PhoneForm,
    ) -> Result<PhoneForm, ManageError> {
        let any_override = self.overrides_sent() > 0;
        let extra_lines = self
            .extra_lines
            .map(|text| parse_extra_lines(&text))
            .transpose()?;
        let saved = saved.unwrap_or_default();
        let overrides = any_override.then(|| {
            Box::new(OverridesForm {
                language: self.language.unwrap_or(saved.language),
                timezone: self.timezone.unwrap_or(saved.timezone),
                time_format: self.time_format.unwrap_or(saved.time_format),
                ringtone: self.ringtone.unwrap_or(saved.ringtone),
            })
        });
        Ok(PhoneForm {
            extra_lines,
            expansion_modules: self.expansion_modules,
            overrides,
            ..form
        })
    }
}

/// Linee in più dal campo `extra_lines` (`2=101,3=102`; vuoto: nessuna).
pub fn parse_extra_lines(text: &str) -> Result<Vec<ExtraLineRow>, ManageError> {
    let invalid = || ManageError::at("extra_lines", crate::phones::INVALID_EXTRA_LINES);
    text.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (line, extension) = part.split_once('=').ok_or_else(invalid)?;
            let line = line.trim().parse::<u8>().map_err(|_| invalid())?;
            Ok(ExtraLineRow {
                line,
                extension: extension.trim().to_string(),
            })
        })
        .collect()
}

/// Il campo `extra_lines` delle righe (l'inverso di [`parse_extra_lines`]).
pub fn format_extra_lines(rows: &[ExtraLineRow]) -> String {
    rows.iter()
        .map(|row| format!("{}={}", row.line, row.extension.trim()))
        .collect::<Vec<_>>()
        .join(",")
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

/// TFTP della piattaforma. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_tftp")]
pub async fn platform_tftp() -> Result<TftpSettingsView, ManageError> {
    (phones_backend()?.tftp)().await
}

/// Salva il TFTP della piattaforma. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_tftp_save")]
pub async fn platform_tftp_save(
    #[server(default)] enabled: String,
    #[server(default)] port: String,
) -> Result<(), ManageError> {
    (phones_backend()?.tftp_save)(TftpForm { enabled, port }).await
}

#[cfg(feature = "ssr")]
pub use backend::{PhonesBackend, phones_backend};

#[cfg(feature = "ssr")]
mod backend {
    use super::{
        DirectoryForm, DirectorySettingsView, FileTemplateEditorView, FileTemplateRowView,
        FirmwareRowView, KeyErrorRow, KeyRow, KeyTemplateRow, KeyTemplateView, KeysForm, ModelView,
        PhoneDetailView, PhoneForm, PhoneFormOptions, PhoneKeysView, PhoneRow, PhonesView,
        PlatformProvisioningForm, PlatformProvisioningView, ProvisioningForm,
        ProvisioningSettingsView, TemplatePreviewView, TemplateSaveOutcome, TftpForm,
        TftpSettingsView, UnknownPhoneRow,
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
        /// TFTP della piattaforma (Fase 3, pezzo 5).
        pub tftp: fn() -> ManageFuture<TftpSettingsView>,
        pub tftp_save: fn(TftpForm) -> ManageFuture<()>,
        pub models: fn(String) -> ManageFuture<Vec<ModelView>>,
        pub keys: fn(String, String) -> ManageFuture<PhoneKeysView>,
        pub keys_save: fn(String, String, KeysForm) -> ManageFuture<Vec<KeyErrorRow>>,
        pub templates: fn(String) -> ManageFuture<Vec<KeyTemplateRow>>,
        pub template: fn(String, String, String) -> ManageFuture<Option<KeyTemplateView>>,
        pub template_save:
            fn(String, String, String, Vec<KeyRow>) -> ManageFuture<Vec<KeyErrorRow>>,
        pub template_delete: fn(String, String, String) -> ManageFuture<()>,
        /// File personalizzati e firmware (Fase 3, pezzo 3).
        pub files: fn(String) -> ManageFuture<Vec<FileTemplateRowView>>,
        pub file: fn(String, String, String) -> ManageFuture<Option<FileTemplateEditorView>>,
        /// Tenant, produttore, modello, modo e sorgente.
        pub file_save:
            fn(String, String, String, String, String) -> ManageFuture<TemplateSaveOutcome>,
        /// Tenant, produttore, modello, modo, sorgente e MAC (vuoto: il
        /// telefono di esempio).
        pub file_preview:
            fn(String, String, String, String, String, String) -> ManageFuture<TemplatePreviewView>,
        pub file_delete: fn(String, String, String) -> ManageFuture<()>,
        pub firmware: fn(String) -> ManageFuture<Vec<FirmwareRowView>>,
        /// Tenant, produttore, modello e valore della scelta.
        pub firmware_choice: fn(String, String, String, String) -> ManageFuture<()>,
        /// Rubrica sui telefoni (Fase 3, pezzo 8).
        pub directory: fn(String) -> ManageFuture<DirectorySettingsView>,
        pub directory_save: fn(String, DirectoryForm) -> ManageFuture<()>,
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
            timezone: "Europe/Rome".to_string(),
            time_format: "h24".to_string(),
            ringtone: "ring2".to_string(),
            tftp_url: Some(format!("tftp://sip.example.com:6969/{TOKEN}/")),
            dhcp: Vec::new(),
        };
        let debug = format!("{view:?}");
        assert!(!debug.contains(TOKEN), "{debug}");
        assert!(
            debug.contains("https://pbx.example.com/_prov/***/"),
            "{debug}"
        );
        assert!(
            debug.contains("tftp://sip.example.com:6969/***/"),
            "{debug}"
        );
    }

    #[test]
    fn extra_lines_round_trip() {
        let rows = parse_extra_lines(" 2=101, 3= ,4=102 ").unwrap();
        assert_eq!(
            rows,
            vec![
                ExtraLineRow {
                    line: 2,
                    extension: "101".into()
                },
                ExtraLineRow {
                    line: 3,
                    extension: String::new()
                },
                ExtraLineRow {
                    line: 4,
                    extension: "102".into()
                },
            ]
        );
        assert_eq!(format_extra_lines(&rows), "2=101,3=,4=102");
        assert_eq!(parse_extra_lines("").unwrap(), Vec::new());
        assert!(parse_extra_lines("x=101").is_err());
        assert!(parse_extra_lines("2").is_err());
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
