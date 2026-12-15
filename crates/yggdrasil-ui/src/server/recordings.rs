//! Server function delle registrazioni delle chiamate (Fase 2, pezzo 6): la
//! pagina Registrazioni, la conservazione e l'audio dell'avviso, l'ascolto
//! nel dettaglio del registro e l'opzione «Registra» di rotte, code,
//! interni e sale. Il backend (`yggdrasil_server::ui_recordings`) controlla
//! il permesso sul tenant dell'argomento e chiama i servizi delle API REST.
//!
//! L'audio non passa da qui: il lettore e il download usano le rotte REST
//! `/{tenant}/recordings/{id}/audio` e `…/download`, che controllano
//! `CallRecordings: Lettura` e scrivono l'audit. I numeri esterni arrivano
//! già censurati come nel registro chiamate (`PersonalData`).

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Filtri dell'elenco. Stringa vuota: nessun filtro. Date `AAAA-MM-GG`
/// (giorni interi, `to` compreso); `origin` è un valore di
/// [`crate::recordings::ORIGINS`]; `page` parte da 0.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecordingsQuery {
    pub number: String,
    pub from: String,
    pub to: String,
    pub extension: String,
    pub origin: String,
    pub page: u32,
}

/// Una registrazione nell'elenco. `caller` e `called` sono già nella forma
/// che l'utente può vedere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct RecordingRow {
    pub id: String,
    /// Chiamata del registro a cui appartiene.
    pub linkedid: String,
    /// Origine già in italiano (`Coda Vendite`).
    pub origin: String,
    /// Inizio nell'ora locale del server, `AAAA-MM-GG hh:mm:ss`.
    pub started: String,
    pub duration_s: u32,
    pub size_bytes: u64,
    pub caller: String,
    pub called: String,
    /// Il file non c'è più sul disco.
    pub missing: bool,
}

/// Conservazione e audio dell'avviso del tenant. `sounds`: gli audio della
/// libreria, solo con `Sounds: Elenco` (altrimenti il nome si scrive).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingSettingsView {
    pub retention_days: u32,
    /// Vuoto: un bip.
    pub announce_sound: String,
    pub sounds: Option<Vec<String>>,
}

/// Una pagina dell'elenco con lo spazio usato e le impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingsView {
    pub rows: Vec<RecordingRow>,
    pub page: u32,
    pub has_more: bool,
    /// Spazio occupato da tutte le registrazioni del tenant.
    pub used_bytes: u64,
    /// L'utente ha `PersonalData: Lettura`: ricerca anche per numero
    /// esterno.
    pub numbers_visible: bool,
    pub settings: RecordingSettingsView,
}

/// Un tratto registrato di una chiamata, nel dettaglio del registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdrRecordingRef {
    pub id: String,
    /// Origine già in italiano.
    pub origin: String,
    pub duration_s: u32,
    pub missing: bool,
}

/// L'opzione «Registra» di una rotta, una coda, un interno o una sala.
/// `announce` e `announce_sound` valgono per rotte e code; `mode` e
/// `on_demand` per gli interni; per le sale `announce_sound` è l'audio
/// detto a chi entra. `tenant_sound_set`: il tenant ha scelto l'audio
/// dell'avviso (altrimenti un bip). `sounds`: libreria, solo con
/// `Sounds: Elenco`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordOptionView {
    pub form: RecordOptionForm,
    pub tenant_sound_set: bool,
    pub sounds: Option<Vec<String>>,
}

/// Modulo dell'opzione «Registra» (viaggia come JSON nel campo `payload`).
/// `mode`: `none`, `inbound`, `outbound`, `all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordOptionForm {
    pub enabled: bool,
    pub announce: bool,
    pub announce_sound: String,
    pub mode: String,
    pub on_demand: bool,
}

impl Default for RecordOptionForm {
    fn default() -> Self {
        Self {
            enabled: false,
            announce: true,
            announce_sound: String::new(),
            mode: "none".to_string(),
            on_demand: false,
        }
    }
}

#[cfg(feature = "ssr")]
pub use backend::RecordingsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    #[derive(Debug, Clone, Copy)]
    pub struct RecordingsBackend {
        pub recordings_list: fn(String, RecordingsQuery) -> ManageFuture<RecordingsView>,
        pub recording_delete: fn(String, String) -> ManageFuture<()>,
        pub recording_settings_get: fn(String) -> ManageFuture<RecordingSettingsView>,
        pub recording_retention_preview: fn(String, u32) -> ManageFuture<u64>,
        pub recording_settings_save: fn(String, u32, String) -> ManageFuture<()>,
        pub cdr_call_recordings: fn(String, String) -> ManageFuture<Vec<CdrRecordingRef>>,
        pub record_route_get: fn(String, String, String) -> ManageFuture<RecordOptionView>,
        pub record_route_save: fn(String, String, String, String) -> ManageFuture<()>,
        pub record_queue_get: fn(String, String) -> ManageFuture<RecordOptionView>,
        pub record_queue_save: fn(String, String, String) -> ManageFuture<()>,
        pub record_extension_get: fn(String, String) -> ManageFuture<RecordOptionView>,
        pub record_extension_save: fn(String, String, String) -> ManageFuture<()>,
        pub record_room_get: fn(String, String) -> ManageFuture<RecordOptionView>,
        pub record_room_save: fn(String, String, String) -> ManageFuture<()>,
    }
}

/// Backend dal contesto.
#[cfg(feature = "ssr")]
fn backend() -> Result<RecordingsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.recordings)
}

/// Una pagina delle registrazioni con i filtri dati. `CallRecordings:
/// Lettura`; la ricerca per numero esterno anche con `PersonalData:
/// Lettura`.
#[server(prefix = "/api", endpoint = "recordings_list")]
pub async fn recordings_list(
    tenant: String,
    number: String,
    from: String,
    to: String,
    extension: String,
    origin: String,
    page: u32,
) -> Result<RecordingsView, ManageError> {
    (backend()?.recordings_list)(
        tenant,
        RecordingsQuery {
            number,
            from,
            to,
            extension,
            origin,
            page,
        },
    )
    .await
}

macro_rules! recordings_fn {
    ($(#[$doc:meta])* $endpoint:literal, $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) -> $out:ty) => {
        $(#[$doc])*
        #[server(prefix = "/api", endpoint = $endpoint)]
        pub async fn $name(tenant: String, $($arg: $ty),*) -> Result<$out, ManageError> {
            (backend()?.$name)(tenant, $($arg),*).await
        }
    };
}

recordings_fn!(
    /// Cancella file e metadati; il registro non si tocca. `CallRecordings:
    /// Scrittura`.
    "recording_delete",
    recording_delete(id: String) -> ()
);
recordings_fn!(
    /// Conservazione e audio dell'avviso. `CallRecordings: Lettura`.
    "recording_settings_get",
    recording_settings_get() -> RecordingSettingsView
);
recordings_fn!(
    /// Quante registrazioni cancellerebbe il prossimo giro con quei giorni;
    /// non salva nulla. `CallRecordings: Scrittura`.
    "recording_retention_preview",
    recording_retention_preview(days: u32) -> u64
);
recordings_fn!(
    /// Salva la conservazione e l'audio dell'avviso (vuoto: un bip).
    /// `CallRecordings: Scrittura`.
    "recording_settings_save",
    recording_settings_save(days: u32, announce_sound: String) -> ()
);
recordings_fn!(
    /// I tratti registrati di una chiamata del registro. `CallRecordings:
    /// Lettura`.
    "cdr_call_recordings",
    cdr_call_recordings(call_id: String) -> Vec<CdrRecordingRef>
);
recordings_fn!(
    /// Opzione «Registra» di una rotta (`direction`: `inbound` o
    /// `outbound`). `Routes: Lettura`.
    "record_route_get",
    record_route_get(direction: String, name: String) -> RecordOptionView
);
recordings_fn!(
    /// `Routes: Scrittura`.
    "record_route_save",
    record_route_save(direction: String, name: String, payload: String) -> ()
);
recordings_fn!(
    /// Opzione «Registra» di una coda. `Queues: Lettura`.
    "record_queue_get",
    record_queue_get(number: String) -> RecordOptionView
);
recordings_fn!(
    /// `Queues: Scrittura`.
    "record_queue_save",
    record_queue_save(number: String, payload: String) -> ()
);
recordings_fn!(
    /// Regola e tasto di un interno. `Extensions: Lettura`.
    "record_extension_get",
    record_extension_get(number: String) -> RecordOptionView
);
recordings_fn!(
    /// `Extensions: Scrittura`.
    "record_extension_save",
    record_extension_save(number: String, payload: String) -> ()
);
recordings_fn!(
    /// Opzione «Registra» di una sala. `Conferences: Elenco`.
    "record_room_get",
    record_room_get(number: String) -> RecordOptionView
);
recordings_fn!(
    /// `Conferences: Scrittura`.
    "record_room_save",
    record_room_save(number: String, payload: String) -> ()
);
