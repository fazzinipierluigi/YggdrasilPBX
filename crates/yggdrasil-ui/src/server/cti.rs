//! Tipi e server function della Web CTI, la pagina «Il mio telefono»
//! dell'utente (Fase 4, pezzo 11, spec §9, §17). Il backend
//! (`yggdrasil_server::ui_cti`) controlla `WebCti: Scrittura` sul tenant
//! dell'argomento e ricava l'interno dalla sessione in ogni richiesta:
//! nessuna di queste funzioni ha un argomento con il numero dell'interno.
//!
//! Le viste portano solo stringhe, numeri e date in RFC 3339; gli errori sono
//! i testi chiusi del §19 (`crate::cti`).

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Interno dell'utente della sessione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiExtensionView {
    pub number: String,
    pub name: String,
}

/// Stato dell'interno dal bus degli eventi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiStateView {
    /// `idle`, `ringing`, `busy` o `offline`.
    pub status: String,
    /// Almeno un dispositivo è registrato (`devices.phone || devices.browser`).
    pub registered: bool,
    /// Quali dispositivi sono registrati.
    pub devices: CtiDevicesView,
    /// Un canale dell'interno squilla (anche mentre è occupato).
    pub ringing: bool,
    /// Postazione condivisa occupata dall'interno.
    pub desk: Option<String>,
}

/// Dispositivi registrati dell'interno (`ExtensionDevices` del server; il
/// nome è diverso perché `extensions` ha già un `ExtensionDevices`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiDevicesView {
    /// Telefono o postazione occupata.
    pub phone: bool,
    /// Telefono nel browser.
    pub browser: bool,
}

/// Presenza dell'interno: i campi di [`super::presence::PresenceView`]
/// senza `extension` (la pagina conosce già il proprio interno).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiPresenceView {
    pub dnd: bool,
    /// Ultimo cambio del non disturbare, RFC 3339.
    pub dnd_changed_at: Option<String>,
    /// `phone`, `api`, `panel`, `tui` o `sync`.
    pub dnd_source: Option<String>,
    /// `available`, `away`, `meeting`, `break` o `out_of_office`.
    pub status: String,
    /// Ultimo cambio dello stato manuale, RFC 3339.
    pub status_changed_at: Option<String>,
}

/// L'altra parte di una chiamata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiPartyView {
    /// `extension`, `external` o `tenant_number`.
    pub kind: String,
    pub number: Option<String>,
    pub name: Option<String>,
}

/// Consultazione aperta dal proprio interno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiConsultationView {
    pub to: String,
    pub answered: bool,
}

/// Una chiamata in corso del proprio interno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiCallView {
    pub id: String,
    /// `in` o `out`, rispetto al proprio interno.
    pub direction: String,
    pub other: CtiPartyView,
    /// `ringing`, `talking`, `held`, `consulting` o `transferring`.
    pub state: String,
    pub held_by_me: bool,
    pub consultation: Option<CtiConsultationView>,
    /// RFC 3339.
    pub started_at: String,
    /// RFC 3339; `None` prima della risposta.
    pub answered_at: Option<String>,
    /// `false`: la chiamata non passa dal controllo del centralino.
    pub controllable: bool,
}

/// Dati iniziali della pagina.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiOverviewView {
    /// `None`: nessun interno collegato all'utente.
    pub extension: Option<CtiExtensionView>,
    pub state: Option<CtiStateView>,
    /// `false`: il bus degli eventi non è raggiungibile e lo stato può
    /// essere vecchio.
    pub available: bool,
    pub presence: Option<CtiPresenceView>,
    pub calls: Vec<CtiCallView>,
    /// Messaggi nuovi in segreteria; 0 senza casella.
    pub voicemail_new: u32,
    /// Il telefono nel browser dell'interno è acceso e utilizzabile.
    pub browser_enabled: bool,
}

/// Un numero di un contatto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiNumberView {
    pub label: String,
    pub number: String,
    /// Il numero pulito per il click-to-call; `None`: non componibile.
    pub dialable: Option<String>,
}

/// Un contatto della rubrica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiContactRow {
    pub name: String,
    pub company: String,
    pub numbers: Vec<CtiNumberView>,
}

/// Una pagina di contatti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiContactsView {
    /// `false`: la rubrica aziendale non è pubblicata sui telefoni.
    pub available: bool,
    pub items: Vec<CtiContactRow>,
    /// Cursore della pagina successiva (`after`).
    pub next_after: Option<String>,
}

/// Una chiamata dello storico personale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiHistoryRowView {
    pub id: String,
    /// RFC 3339.
    pub started_at: String,
    /// `in` o `out`, rispetto al proprio interno.
    pub direction_for_me: String,
    pub other: CtiPartyView,
    /// `answered`, `no_answer`, `busy`, `lost_in_queue`, `failed` o
    /// `interrupted`.
    pub outcome: String,
    pub talk_s: u32,
    /// Il numero per «Richiama»; `None`: non componibile.
    pub dialable: Option<String>,
}

/// Una pagina dello storico.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiHistoryView {
    pub items: Vec<CtiHistoryRowView>,
    /// Cursore della pagina successiva (`after`).
    pub next: Option<String>,
}

/// Un messaggio della propria segreteria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiMessageView {
    pub id: String,
    pub new: bool,
    pub caller: Option<CtiPartyView>,
    /// RFC 3339.
    pub received_at: String,
    pub duration_s: u32,
    pub dialable: Option<String>,
}

/// La propria segreteria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtiVoicemailView {
    /// `false`: casella assente o spenta.
    pub enabled: bool,
    pub messages: Vec<CtiMessageView>,
}

/// Perché il telefono nel browser non c'è (spec 12 §17.2), nell'ordine dei
/// controlli del server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebPhoneUnavailable {
    /// Nessun interno collegato all'utente.
    NoExtension,
    /// L'interno è una postazione condivisa.
    Desk,
    /// Il numero dell'interno non è di sole cifre.
    NotNumeric,
    /// Il campo `webrtc` dell'interno manca o non è valido.
    NotEnabled,
    /// La richiesta non arriva in HTTPS né dal loopback (§11.2 punto 7).
    NotSecure,
    /// L'IP del client non è nelle «Reti ammesse» (§11.2 punto 9).
    Network,
}

/// Dati del telefono nel browser: mai la password del dispositivo, il realm
/// o l'indirizzo di Asterisk (spec 12 §17.2, Ruling 4 del piano per
/// `user_id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPhoneSetup {
    /// `/{tenant}/cti/sip`, il proxy SIP su WebSocket.
    pub ws_path: String,
    /// Utente SIP del dispositivo, `{slug}-{n}.web`.
    pub user: String,
    /// Numero dell'interno.
    pub extension: String,
    pub display_name: String,
    /// Durata della registrazione in secondi.
    pub register_expires: u32,
    /// Id dell'utente della sessione, per la chiave del browser (§15.2).
    pub user_id: String,
}

/// Risposta di [`ui_webrtc_config`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebPhoneConfigView {
    Ok(WebPhoneSetup),
    Unavailable { reason: WebPhoneUnavailable },
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::CtiBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant. L'interno viene dalla sessione, mai da un
    /// argomento.
    #[derive(Debug, Clone, Copy)]
    pub struct CtiBackend {
        pub ui_cti_overview: fn(String) -> ManageFuture<CtiOverviewView>,
        /// Tenant e non disturbare.
        pub ui_cti_set_dnd: fn(String, bool) -> ManageFuture<CtiPresenceView>,
        /// Tenant e stato manuale.
        pub ui_cti_set_status: fn(String, String) -> ManageFuture<CtiPresenceView>,
        /// Tenant e numero da chiamare.
        pub ui_cti_dial: fn(String, String) -> ManageFuture<()>,
        /// Tenant e id della chiamata.
        pub ui_cti_hangup: fn(String, String) -> ManageFuture<()>,
        pub ui_cti_hold: fn(String, String) -> ManageFuture<()>,
        pub ui_cti_resume: fn(String, String) -> ManageFuture<()>,
        /// Tenant, id della chiamata, destinazione e modo (`blind` o
        /// `attended`).
        pub ui_cti_transfer: fn(String, String, String, String) -> ManageFuture<()>,
        pub ui_cti_transfer_complete: fn(String, String) -> ManageFuture<()>,
        pub ui_cti_transfer_cancel: fn(String, String) -> ManageFuture<()>,
        /// Tenant, fonte (`shared` o `personal`), ricerca e cursore.
        pub ui_cti_contacts: fn(String, String, String, String) -> ManageFuture<CtiContactsView>,
        /// Tenant, periodo, direzione, esito, ricerca e cursore.
        pub ui_cti_history:
            fn(String, String, String, String, String, String) -> ManageFuture<CtiHistoryView>,
        pub ui_cti_voicemail: fn(String) -> ManageFuture<CtiVoicemailView>,
        /// Tenant, id del messaggio e «ascoltato».
        pub ui_cti_voicemail_mark: fn(String, String, bool) -> ManageFuture<()>,
        pub ui_cti_voicemail_delete: fn(String, String) -> ManageFuture<()>,
        /// Tenant: il telefono nel browser dell'interno (pezzo 12b).
        pub ui_webrtc_config: fn(String) -> ManageFuture<WebPhoneConfigView>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<CtiBackend, ManageError> {
    Ok(super::manage::manage_backend()?.cti)
}

// --------------------------------------------------- server function ----

/// Panoramica dell'interno dell'utente: stato, presenza, chiamate in corso e
/// messaggi nuovi. `WebCti: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_cti_overview")]
pub async fn ui_cti_overview(tenant: String) -> Result<CtiOverviewView, ManageError> {
    (backend()?.ui_cti_overview)(tenant).await
}

/// Attiva o disattiva il non disturbare del proprio interno.
#[server(prefix = "/api", endpoint = "ui_cti_set_dnd")]
pub async fn ui_cti_set_dnd(tenant: String, dnd: bool) -> Result<CtiPresenceView, ManageError> {
    (backend()?.ui_cti_set_dnd)(tenant, dnd).await
}

/// Cambia lo stato manuale del proprio interno.
#[server(prefix = "/api", endpoint = "ui_cti_set_status")]
pub async fn ui_cti_set_status(
    tenant: String,
    status: String,
) -> Result<CtiPresenceView, ManageError> {
    (backend()?.ui_cti_set_status)(tenant, status).await
}

/// Click-to-call: squilla prima il proprio telefono, poi parte la chiamata
/// verso `to`.
#[server(prefix = "/api", endpoint = "ui_cti_dial")]
pub async fn ui_cti_dial(tenant: String, to: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_dial)(tenant, to).await
}

/// Riaggancia una chiamata del proprio interno.
#[server(prefix = "/api", endpoint = "ui_cti_hangup")]
pub async fn ui_cti_hangup(tenant: String, call_id: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_hangup)(tenant, call_id).await
}

/// Mette in attesa una chiamata del proprio interno.
#[server(prefix = "/api", endpoint = "ui_cti_hold")]
pub async fn ui_cti_hold(tenant: String, call_id: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_hold)(tenant, call_id).await
}

/// Riprende una chiamata messa in attesa dal proprio interno.
#[server(prefix = "/api", endpoint = "ui_cti_resume")]
pub async fn ui_cti_resume(tenant: String, call_id: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_resume)(tenant, call_id).await
}

/// Trasferisce una chiamata: `mode` `blind` (subito) o `attended` (dopo aver
/// parlato).
#[server(prefix = "/api", endpoint = "ui_cti_transfer")]
pub async fn ui_cti_transfer(
    tenant: String,
    call_id: String,
    to: String,
    mode: String,
) -> Result<(), ManageError> {
    (backend()?.ui_cti_transfer)(tenant, call_id, to, mode).await
}

/// Completa un trasferimento con consultazione.
#[server(prefix = "/api", endpoint = "ui_cti_transfer_complete")]
pub async fn ui_cti_transfer_complete(tenant: String, call_id: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_transfer_complete)(tenant, call_id).await
}

/// Annulla un trasferimento con consultazione.
#[server(prefix = "/api", endpoint = "ui_cti_transfer_cancel")]
pub async fn ui_cti_transfer_cancel(tenant: String, call_id: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_transfer_cancel)(tenant, call_id).await
}

/// Contatti: `source` `shared` (rubrica aziendale) o `personal` (i propri),
/// `search` e `after` vuoti per nessun filtro e la prima pagina.
#[server(prefix = "/api", endpoint = "ui_cti_contacts")]
pub async fn ui_cti_contacts(
    tenant: String,
    source: String,
    #[server(default)] search: String,
    #[server(default)] after: String,
) -> Result<CtiContactsView, ManageError> {
    (backend()?.ui_cti_contacts)(tenant, source, search, after).await
}

/// Storico del proprio interno: `period` `7d`, `30d`, `90d` o `all`;
/// `direction` e `outcome` vuoti per tutti.
#[server(prefix = "/api", endpoint = "ui_cti_history")]
pub async fn ui_cti_history(
    tenant: String,
    #[server(default)] period: String,
    #[server(default)] direction: String,
    #[server(default)] outcome: String,
    #[server(default)] search: String,
    #[server(default)] after: String,
) -> Result<CtiHistoryView, ManageError> {
    (backend()?.ui_cti_history)(tenant, period, direction, outcome, search, after).await
}

/// Messaggi della propria segreteria, prima i nuovi.
#[server(prefix = "/api", endpoint = "ui_cti_voicemail")]
pub async fn ui_cti_voicemail(tenant: String) -> Result<CtiVoicemailView, ManageError> {
    (backend()?.ui_cti_voicemail)(tenant).await
}

/// Segna un messaggio come ascoltato (`read`) o come nuovo.
#[server(prefix = "/api", endpoint = "ui_cti_voicemail_mark")]
pub async fn ui_cti_voicemail_mark(
    tenant: String,
    id: String,
    read: bool,
) -> Result<(), ManageError> {
    (backend()?.ui_cti_voicemail_mark)(tenant, id, read).await
}

/// Cancella un messaggio della propria segreteria.
#[server(prefix = "/api", endpoint = "ui_cti_voicemail_delete")]
pub async fn ui_cti_voicemail_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_cti_voicemail_delete)(tenant, id).await
}

/// Il telefono nel browser del proprio interno (spec 12 §17.2): i dati per
/// collegarlo o il motivo per cui non c'è. Mai la password né il realm.
#[server(prefix = "/api", endpoint = "ui_webrtc_config")]
pub async fn ui_webrtc_config(tenant: String) -> Result<WebPhoneConfigView, ManageError> {
    (backend()?.ui_webrtc_config)(tenant).await
}
