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

/// Cifratura predefinita (`nessuna`), per le risposte di prima del SIP
/// cifrato.
fn no_encryption() -> String {
    "nessuna".to_string()
}

/// Porta SIP dei telefoni (trasporti UDP e TCP della configurazione
/// generata, `pjsip.conf`).
pub const SIP_PORT: u16 = 5060;

/// Stato di registrazione di un telefono, letto da Asterisk (ARI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ExtensionRow {
    pub number: String,
    pub display_name: String,
    pub outbound_caller_id: Option<String>,
    pub registration: RegistrationState,
    /// Chiamate in corso dell'interno; `None` se non note o non visibili
    /// (vedi [`ExtensionList::calls`]).
    pub active_calls: Option<u32>,
    /// Cifratura: `nessuna`, `preferita` o `obbligatoria`
    /// (`crate::security::ENCRYPTION_CHOICES`).
    #[serde(default = "no_encryption")]
    pub encryption: String,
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
    /// Classe di servizio, dispositivi, cellulare e postazione condivisa
    /// (Fase 2). Assente nelle risposte di prima: i valori predefiniti.
    #[serde(default)]
    pub devices: ExtensionDevices,
    /// Cifratura dell'interno (SIP cifrato, Fase 3 pezzo 4).
    #[serde(default = "no_encryption")]
    pub encryption: String,
    /// Utente collegato all'interno (Fase 3, pezzo 7): solo i campi minimi.
    #[serde(default)]
    pub user: Option<LinkedUserView>,
    /// Telefono nel browser acceso (Fase 4, pezzo 12a, spec 12 §8.4): mai la
    /// sua password.
    #[serde(default)]
    pub webrtc: bool,
}

/// Lo stato di un interno che la pagina rilegge periodicamente (risposta di
/// [`extension_status`]): registrazione, chiamate in corso e dispositivi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionStatus {
    pub registration: RegistrationState,
    pub calls: CallsAvailability,
    pub active_calls: Option<u32>,
    pub devices: ExtensionDevices,
}

impl From<ExtensionDetail> for ExtensionStatus {
    fn from(detail: ExtensionDetail) -> Self {
        Self {
            registration: detail.registration,
            calls: detail.calls,
            active_calls: detail.active_calls,
            devices: detail.devices,
        }
    }
}

/// L'utente collegato a un interno: mai email, ruoli o password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedUserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

/// Un utente che si può collegare a un interno; `extension` è l'interno a
/// cui è già collegato (la voce non è selezionabile).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkableUserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub extension: Option<String>,
}

/// Dispositivi e reperibilità di un interno (sezione della pagina
/// dell'interno): mai il PIN né il suo hash, solo se è impostato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionDevices {
    /// Assente: tutte le rotte in uscita.
    pub class_of_service: Option<String>,
    /// Telefoni registrabili insieme (1-5).
    pub max_devices: u8,
    /// Cellulare (numero unico); assente: nessuno.
    pub mobile_number: Option<String>,
    /// Secondi prima che squilli il cellulare; assente: insieme ai telefoni.
    pub mobile_delay: Option<u8>,
    /// Il cellulare non squilla: nessuna rotta in uscita permessa
    /// all'interno (dalla sua classe) raggiunge quel numero, oppure il
    /// numero è di un interno o di una coda.
    pub mobile_unreachable: bool,
    /// Il cellulare non squilla perché è il numero di un interno, di una
    /// coda o di un codice di servizio (con `mobile_unreachable`).
    #[serde(default)]
    pub mobile_internal: bool,
    /// Postazione condivisa.
    pub hot_desk: bool,
    /// Può registrare gli audio dal telefono (`*77`).
    #[serde(default)]
    pub can_record_sounds: bool,
    /// Il PIN di accesso alle postazioni è impostato.
    pub has_pin: bool,
    /// Solo per le postazioni: l'interno che la occupa e il suo nome.
    pub occupant: Option<String>,
    pub occupant_name: Option<String>,
    /// Solo per gli altri interni: la postazione in cui l'interno è entrato.
    pub located_at: Option<String>,
    /// Reti da cui l'interno può registrarsi (CIDR normalizzati); vuoto: da
    /// qualsiasi indirizzo.
    #[serde(default)]
    pub allowed_networks: Vec<String>,
}

impl Default for ExtensionDevices {
    fn default() -> Self {
        Self {
            class_of_service: None,
            max_devices: 1,
            mobile_number: None,
            mobile_delay: None,
            mobile_unreachable: false,
            mobile_internal: false,
            hot_desk: false,
            can_record_sounds: false,
            has_pin: false,
            occupant: None,
            occupant_name: None,
            located_at: None,
            allowed_networks: Vec::new(),
        }
    }
}

/// Scelte del modulo dell'interno (risposta di [`extension_form_options`]):
/// i nomi delle classi di servizio e gli interni che possono entrare in una
/// postazione (non postazioni, numero di sole cifre).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionChoices {
    pub classes: Vec<String>,
    pub desk_users: Vec<super::MemberOption>,
    /// Il SIP cifrato è acceso sulla piattaforma: la «Cifratura» si può
    /// scegliere.
    #[serde(default)]
    pub tls_available: bool,
}

/// Modalità del cellulare nel modulo (`mobile_mode`): insieme ai telefoni.
pub const MOBILE_TOGETHER: &str = "together";
/// Modalità del cellulare nel modulo (`mobile_mode`): dopo `mobile_delay`
/// secondi.
pub const MOBILE_AFTER: &str = "after";

/// Dati del modulo completo della pagina dell'interno ([`extension_save`]):
/// nome e CallerID come [`ExtensionInput`], più classe (vuota: nessuna),
/// dispositivi, cellulare (numero vuoto: nessuno; `mobile_mode`
/// [`MOBILE_TOGETHER`] o [`MOBILE_AFTER`] con `mobile_delay` secondi) e
/// postazione condivisa (`true`/`false`). I numeri arrivano come testo: il
/// server li controlla con il loro campo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSettingsInput {
    pub number: String,
    pub display_name: String,
    pub outbound_caller_id: String,
    pub class_of_service: String,
    pub max_devices: String,
    pub mobile_number: String,
    pub mobile_mode: String,
    pub mobile_delay: String,
    pub hot_desk: String,
    /// `true` o `false`; vuoto: il permesso `*77` resta com'è.
    #[serde(default)]
    pub can_record_sounds: String,
    /// Reti ammesse (una per riga, o separate da virgole): `None` lascia
    /// le salvate, il testo vuoto le toglie.
    #[serde(default)]
    pub allowed_networks: Option<String>,
    /// `nessuna`, `preferita` o `obbligatoria`; vuoto: resta la salvata.
    #[serde(default)]
    pub encryption: String,
    /// Telefono nel browser (spec 12 §8.4): `None` resta com'è (lo `Switch`
    /// disattivato non manda il campo), altrimenti acceso o spento.
    #[serde(default)]
    pub webrtc: Option<bool>,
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
    /// IVR, ring group, code e interni che lo usano come destinazione.
    #[serde(default)]
    pub apps: Vec<String>,
    #[serde(default)]
    pub hidden_apps: u32,
}

/// Dati del modulo di un interno (creazione e modifica). CallerID vuoto:
/// nessuno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionInput {
    pub number: String,
    pub display_name: String,
    pub outbound_caller_id: String,
    /// `nessuna`, `preferita` o `obbligatoria`; vuoto: resta la salvata
    /// (`nessuna` per un interno nuovo).
    #[serde(default)]
    pub encryption: String,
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

/// Stato di un interno (registrazione, chiamate, dispositivi) per
/// l'aggiornamento periodico della sua pagina; `None` se non esiste.
/// Accesso dichiarato: `Extensions: Lettura`, come [`extension_get`].
#[server(name = ExtensionStatusGet, prefix = "/api", endpoint = "extension_status")]
pub async fn extension_status(
    tenant: String,
    number: String,
) -> Result<Option<ExtensionStatus>, ManageError> {
    let detail = (super::manage::manage_backend()?.extension_get)(tenant, number).await?;
    Ok(detail.map(ExtensionStatus::from))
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
    #[server(default)] encryption: String,
) -> Result<SipCredentials, ManageError> {
    (super::manage::manage_backend()?.extension_create)(
        tenant,
        ExtensionInput {
            number,
            display_name,
            outbound_caller_id,
            encryption,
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
    #[server(default)] encryption: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.extension_update)(
        tenant,
        ExtensionInput {
            number,
            display_name,
            outbound_caller_id,
            encryption,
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

/// Classi di servizio e interni da proporre nel modulo dell'interno.
/// Accesso dichiarato: `Extensions: Scrittura` (i nomi delle classi si
/// mostrano a chi può scrivere l'interno).
#[server(prefix = "/api", endpoint = "extension_form_options")]
pub async fn extension_form_options(tenant: String) -> Result<ExtensionChoices, ManageError> {
    (super::manage::manage_backend()?.extension_form_options)(tenant).await
}

/// Salva tutto il modulo della pagina dell'interno: nome, CallerID, classe
/// di servizio, dispositivi, cellulare, postazione condivisa, reti
/// ammesse (`allowed_networks`, una per riga, solo con
/// `allowed_networks_set=true`: senza lascia il valore salvato, vuota svuota
/// la lista) e telefono nel browser (`webrtc`, `true` o `false`; assente
/// resta com'è). Accesso
/// dichiarato: `Extensions: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "extension_save")]
pub async fn extension_save(
    tenant: String,
    number: String,
    display_name: String,
    outbound_caller_id: String,
    class_of_service: String,
    max_devices: String,
    mobile_number: String,
    mobile_mode: String,
    mobile_delay: String,
    hot_desk: String,
    #[server(default)] can_record_sounds: String,
    #[server(default)] allowed_networks: String,
    #[server(default)] allowed_networks_set: String,
    #[server(default)] encryption: String,
    #[server(default)] webrtc: String,
) -> Result<(), ManageError> {
    // Un campo vuoto di un modulo arriva come assente: `allowed_networks_set`
    // dice se il modulo mandava il campo (vuoto: toglie le reti).
    let allowed_networks = (allowed_networks_set == "true").then_some(allowed_networks);
    let webrtc = match webrtc.as_str() {
        "" => None,
        "true" => Some(true),
        "false" => Some(false),
        _ => {
            return Err(ManageError::at("webrtc", super::manage::INVALID_WEBRTC));
        }
    };
    (super::manage::manage_backend()?.extension_save)(
        tenant,
        ExtensionSettingsInput {
            number,
            display_name,
            outbound_caller_id,
            class_of_service,
            max_devices,
            mobile_number,
            mobile_mode,
            mobile_delay,
            hot_desk,
            can_record_sounds,
            allowed_networks,
            encryption,
            webrtc,
        },
    )
    .await
}

/// PIN di accesso alle postazioni come argomento di
/// [`extension_set_pin`]: le struct generate da `#[server]` derivano sempre
/// `Debug`, questo campo lo oscura. Nel modulo e in JSON è una stringa.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pin(pub String);

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("\"<oscurato>\"")
    }
}

/// Imposta (o cambia) il PIN di accesso alle postazioni: il server conserva
/// solo l'hash e il PIN non torna mai indietro. Accesso dichiarato:
/// `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_set_pin")]
pub async fn extension_set_pin(
    tenant: String,
    number: String,
    pin: Pin,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.extension_set_pin)(tenant, number, pin.0).await
}

/// Toglie il PIN: l'interno non entra più nelle postazioni dal telefono
/// (dal pannello sì). Accesso dichiarato: `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_clear_pin")]
pub async fn extension_clear_pin(tenant: String, number: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.extension_clear_pin)(tenant, number).await
}

/// Fa entrare l'interno `user` nella postazione `desk` dal pannello, senza
/// PIN. Accesso dichiarato: `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "desk_login")]
pub async fn desk_login(tenant: String, desk: String, user: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.desk_login)(tenant, desk, user).await
}

/// Libera la postazione `desk` (l'occupante esce). Accesso dichiarato:
/// `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "desk_logout")]
pub async fn desk_logout(tenant: String, desk: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.desk_logout)(tenant, desk).await
}

/// Utenti che si possono collegare a un interno, per `username`, con
/// l'interno a cui sono già collegati. Accesso dichiarato:
/// `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_linkable_users")]
pub async fn extension_linkable_users(
    tenant: String,
) -> Result<Vec<LinkableUserView>, ManageError> {
    (super::manage::manage_backend()?.extension_linkable_users)(tenant).await
}

/// Collega l'utente `user_id` all'interno `number`; `user_id` vuoto lo
/// scollega. Accesso dichiarato: `Extensions: Scrittura`.
#[server(prefix = "/api", endpoint = "extension_link_set")]
pub async fn extension_link_set(
    tenant: String,
    number: String,
    user_id: String,
) -> Result<(), ManageError> {
    let user = Some(user_id).filter(|id| !id.trim().is_empty());
    (super::manage::manage_backend()?.extension_link_set)(tenant, number, user).await
}
