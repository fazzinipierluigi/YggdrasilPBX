//! Server function di parcheggio, paging e filtro segretaria. Il backend
//! (`yggdrasil_server::ui_call_services`) controlla il permesso sul tenant
//! dell'argomento e chiama i servizi delle API REST. I moduli viaggiano come
//! JSON nel campo `payload`.

use super::call_apps::{CallAppRow, DestinationChoices};
use super::manage::ManageError;
use super::routes::DestinationOption;
use super::rules::RuleDestination;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Modulo di un lotto di parcheggio. Senza `return_to_parker` la chiamata
/// al timeout va a `on_timeout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParkingLotForm {
    pub name: String,
    pub number: String,
    pub first_slot: u32,
    pub slot_count: u32,
    pub timeout_s: u32,
    pub return_to_parker: bool,
    pub on_timeout: RuleDestination,
    pub fallback: RuleDestination,
    pub music_class: String,
    pub announce_slot: bool,
}

/// Uno slot nella vista dal vivo, liberi compresi. `state`: `free`,
/// `reserved`, `parked`, `connected`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ParkingSlotRow {
    pub slot: u32,
    pub state: String,
    /// Chi chiama, censurato come nel registro chiamate senza
    /// `PersonalData: Lettura`.
    pub caller: Option<String>,
    pub parked_by: Option<String>,
    pub parked_s: u64,
    /// Secondi alla scadenza, solo per una chiamata in attesa.
    pub remaining_s: Option<u64>,
}

/// Tutti gli slot di un lotto, in ordine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParkingLiveView {
    pub timeout_s: u32,
    pub slots: Vec<ParkingSlotRow>,
}

/// Modulo di un gruppo di paging; `mode`: `one_way`, `two_way`;
/// `auto_answer`: `auto`, `call_info`, `alert_info`, `intercom`, `none`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageGroupForm {
    pub name: String,
    pub number: String,
    pub members: Vec<String>,
    pub mode: String,
    pub skip_busy: bool,
    pub auto_answer: String,
    pub max_seconds: u32,
    pub allowed_classes: Vec<String>,
}

/// Scelte del modulo di paging: gli interni solo con `Extensions: Elenco`
/// (altrimenti si scrivono), le classi di servizio sempre.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageGroupChoices {
    pub extensions: Option<Vec<DestinationOption>>,
    pub classes: Vec<String>,
}

/// Modulo del filtro segretaria; `strategy`: `ring_all`, `ordered`;
/// `no_answer`: `ring_target`, `destination` (allora `destination`),
/// `hangup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretaryFilterForm {
    pub secretaries: Vec<String>,
    pub strategy: String,
    pub ring_seconds: u32,
    pub pass_numbers: Vec<String>,
    pub pass_extensions: Vec<String>,
    pub no_answer: String,
    pub destination: RuleDestination,
}

/// Filtro segretaria di un interno.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretaryFilterView {
    pub form: Option<SecretaryFilterForm>,
    pub active: bool,
    /// L'utente ha `PersonalData: Lettura`: i numeri che passano sono
    /// completi e si modificano; altrimenti sono censurati e il salvataggio
    /// li lascia com'erano.
    pub numbers_visible: bool,
}

#[cfg(feature = "ssr")]
pub use backend::CallServicesBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    #[derive(Debug, Clone, Copy)]
    pub struct CallServicesBackend {
        pub parking_lots_list: fn(String) -> ManageFuture<Vec<CallAppRow>>,
        pub parking_lot_get: fn(String, String) -> ManageFuture<Option<ParkingLotForm>>,
        pub parking_lot_options: fn(String) -> ManageFuture<DestinationChoices>,
        pub parking_lot_save: fn(String, bool, String) -> ManageFuture<()>,
        pub parking_lot_delete: fn(String, String) -> ManageFuture<()>,
        pub parking_live: fn(String, String) -> ManageFuture<ParkingLiveView>,
        pub page_groups_list: fn(String) -> ManageFuture<Vec<CallAppRow>>,
        pub page_group_get: fn(String, String) -> ManageFuture<Option<PageGroupForm>>,
        pub page_group_options: fn(String) -> ManageFuture<PageGroupChoices>,
        pub page_group_save: fn(String, bool, String) -> ManageFuture<()>,
        pub page_group_delete: fn(String, String) -> ManageFuture<()>,
        pub secretary_filter_get: fn(String, String) -> ManageFuture<SecretaryFilterView>,
        pub secretary_filter_save: fn(String, String, String) -> ManageFuture<()>,
        pub secretary_filter_clear: fn(String, String) -> ManageFuture<()>,
        pub secretary_filter_set_active: fn(String, String, bool) -> ManageFuture<()>,
    }
}

/// Backend dal contesto.
#[cfg(feature = "ssr")]
fn services() -> Result<CallServicesBackend, ManageError> {
    Ok(super::manage::manage_backend()?.call_services)
}

macro_rules! call_service_fn {
    ($(#[$doc:meta])* $endpoint:literal, $name:ident ( $($arg:ident : $ty:ty),* ) -> $out:ty) => {
        $(#[$doc])*
        #[server(prefix = "/api", endpoint = $endpoint)]
        pub async fn $name(tenant: String, $($arg: $ty),*) -> Result<$out, ManageError> {
            (services()?.$name)(tenant, $($arg),*).await
        }
    };
}

call_service_fn!(/// `Parking: Elenco`.
    "parking_lots_list", parking_lots_list() -> Vec<CallAppRow>);
call_service_fn!(
    /// `Parking: Elenco`.
    "parking_lot_get",
    parking_lot_get(name: String) -> Option<ParkingLotForm>
);
call_service_fn!(/// `Parking: Scrittura`.
    "parking_lot_options", parking_lot_options() -> DestinationChoices);
call_service_fn!(
    /// Crea (`creating`) o modifica. `Parking: Scrittura`.
    "parking_lot_save",
    parking_lot_save(creating: bool, payload: String) -> ()
);
call_service_fn!(
    /// `Parking: Scrittura`.
    "parking_lot_delete",
    parking_lot_delete(name: String) -> ()
);
call_service_fn!(
    /// Slot dal vivo; il chiamante completo solo con `PersonalData:
    /// Lettura`. `Parking: Elenco`.
    "parking_live",
    parking_live(name: String) -> ParkingLiveView
);
call_service_fn!(/// `Paging: Elenco`.
    "page_groups_list", page_groups_list() -> Vec<CallAppRow>);
call_service_fn!(
    /// `Paging: Elenco`.
    "page_group_get",
    page_group_get(name: String) -> Option<PageGroupForm>
);
call_service_fn!(/// `Paging: Scrittura`.
    "page_group_options", page_group_options() -> PageGroupChoices);
call_service_fn!(
    /// Crea (`creating`) o modifica. `Paging: Scrittura`.
    "page_group_save",
    page_group_save(creating: bool, payload: String) -> ()
);
call_service_fn!(
    /// `Paging: Scrittura`.
    "page_group_delete",
    page_group_delete(name: String) -> ()
);
call_service_fn!(
    /// `Extensions: Elenco`, come il follow-me.
    "secretary_filter_get",
    secretary_filter_get(number: String) -> SecretaryFilterView
);
call_service_fn!(
    /// `Extensions: Scrittura`.
    "secretary_filter_save",
    secretary_filter_save(number: String, payload: String) -> ()
);
call_service_fn!(
    /// `Extensions: Scrittura`.
    "secretary_filter_clear",
    secretary_filter_clear(number: String) -> ()
);
call_service_fn!(
    /// Come *47 dal telefono. `Extensions: Scrittura`.
    "secretary_filter_set_active",
    secretary_filter_set_active(number: String, active: bool) -> ()
);
