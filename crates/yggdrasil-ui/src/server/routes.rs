//! Server function delle pagine delle rotte in uscita
//! (`/{t}/admin/outbound-routes`) e in entrata (`/{t}/admin/inbound-routes`).
//!
//! Il tenant è un argomento e il backend (`yggdrasil_server::ui_routes`)
//! controlla il permesso su quel tenant prima di leggere qualunque dato. I
//! dati di altri moduli (elenchi di trunk, interni e code da scegliere,
//! numeri di interni e code) arrivano solo a chi ha almeno `Elenco` su quel
//! modulo: altrimenti vuoti o `None`, e la pagina chiede di scrivere il
//! valore. Lo stato del trunk di una rotta (se la rotta instrada) arriva
//! sempre: riguarda la rotta stessa, nel proprio tenant.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Il trunk di una rotta visto dalla rotta: se la rotta instrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum RouteTrunkState {
    /// Con registrazione, o per IP approvato: la rotta instrada.
    Active,
    /// Per IP in attesa di approvazione.
    Pending,
    /// Per IP rifiutato o revocato.
    Rejected,
    /// Il trunk non esiste (più).
    Missing,
}

impl RouteTrunkState {
    /// Testo breve accanto al nome del trunk ("in attesa di approvazione").
    pub fn label(self) -> &'static str {
        match self {
            RouteTrunkState::Active => "attivo",
            RouteTrunkState::Pending => "in attesa di approvazione",
            RouteTrunkState::Rejected => "rifiutato",
            RouteTrunkState::Missing => "non esiste",
        }
    }

    /// Avviso per una rotta che usa il trunk `trunk`; `None` se la rotta
    /// instrada.
    pub fn warning(self, trunk: &str) -> Option<String> {
        let reason = match self {
            RouteTrunkState::Active => return None,
            RouteTrunkState::Pending => "è in attesa di approvazione",
            RouteTrunkState::Rejected => "è stato rifiutato dalla piattaforma",
            RouteTrunkState::Missing => "non esiste",
        };
        Some(format!(
            "Il trunk {trunk} {reason}: la rotta non instrada chiamate."
        ))
    }
}

/// Trunk da scegliere in una rotta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkOption {
    pub name: String,
    pub display_name: String,
    pub state: RouteTrunkState,
}

impl TrunkOption {
    /// Testo dell'opzione: "sede · Sede (in attesa di approvazione)".
    pub fn label(&self) -> String {
        let mut label = self.name.clone();
        if !self.display_name.is_empty() {
            label.push_str(" · ");
            label.push_str(&self.display_name);
        }
        if self.state != RouteTrunkState::Active {
            label.push_str(&format!(" ({})", self.state.label()));
        }
        label
    }
}

// --- Rotte in uscita -------------------------------------------------------

/// Rotta in uscita (riga dell'elenco e dati del dettaglio).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct OutboundRouteRow {
    pub name: String,
    pub priority: u32,
    pub pattern: String,
    pub strip: u8,
    pub prepend: String,
    pub trunk: String,
    pub caller_id: Option<String>,
    /// Stato del trunk (riguarda la rotta: sempre presente nelle risposte
    /// del server; `None` solo per righe costruite altrove).
    pub trunk_state: Option<RouteTrunkState>,
}

/// Risposta di [`outbound_routes_list`]: le rotte in ordine di
/// valutazione (priorità crescente).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRouteList {
    pub rows: Vec<OutboundRouteRow>,
    /// L'utente vede i trunk (`Trunks: Elenco`): collegamenti e scelta.
    pub trunks_visible: bool,
    /// Numeri degli interni del tenant, che hanno la precedenza sulle
    /// rotte: solo a chi vede gli interni (`Extensions: Elenco`).
    pub extension_numbers: Vec<String>,
    /// Numeri delle code: solo a chi vede le code (`Queues: Elenco`).
    pub queue_numbers: Vec<String>,
}

/// Risposta di [`outbound_route_get`]: la rotta e la sua posizione
/// nell'ordine di valutazione (da 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRouteDetail {
    pub route: OutboundRouteRow,
    pub position: usize,
    pub total: usize,
}

/// Dati per il modulo di una rotta in uscita.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundFormOptions {
    /// Trunk del tenant: solo a chi vede i trunk.
    pub trunks: Option<Vec<TrunkOption>>,
    /// Priorità proposta per una nuova rotta: dopo l'ultima.
    pub next_priority: u32,
}

/// Dati del modulo di una rotta in uscita: `priority` e `strip` sono il
/// testo dei campi (il server li valida); CallerID vuoto: nessuno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRouteInput {
    pub name: String,
    pub priority: String,
    pub pattern: String,
    pub strip: String,
    pub prepend: String,
    pub trunk: String,
    pub caller_id: String,
}

/// Verso di uno spostamento nell'ordine di valutazione (valore del modulo).
pub const MOVE_UP: &str = "up";
pub const MOVE_DOWN: &str = "down";

/// Rotte in uscita del tenant in ordine di valutazione. Accesso
/// dichiarato: `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "outbound_routes_list")]
pub async fn outbound_routes_list(tenant: String) -> Result<OutboundRouteList, ManageError> {
    (super::manage::manage_backend()?.outbound_routes_list)(tenant).await
}

/// Dettaglio di una rotta in uscita; `None` se non esiste. Accesso
/// dichiarato: `Routes: Lettura`.
#[server(prefix = "/api", endpoint = "outbound_route_get")]
pub async fn outbound_route_get(
    tenant: String,
    name: String,
) -> Result<Option<OutboundRouteDetail>, ManageError> {
    (super::manage::manage_backend()?.outbound_route_get)(tenant, name).await
}

/// Trunk da scegliere e priorità proposta. Accesso dichiarato:
/// `Routes: Scrittura` (serve solo ai moduli).
#[server(prefix = "/api", endpoint = "outbound_route_options")]
pub async fn outbound_route_options(tenant: String) -> Result<OutboundFormOptions, ManageError> {
    (super::manage::manage_backend()?.outbound_route_options)(tenant).await
}

/// Crea la rotta e porta al suo dettaglio. Accesso dichiarato:
/// `Routes: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "outbound_route_create")]
pub async fn outbound_route_create(
    tenant: String,
    name: String,
    priority: String,
    pattern: String,
    strip: String,
    prepend: String,
    trunk: String,
    caller_id: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_route_create)(
        tenant,
        OutboundRouteInput {
            name,
            priority,
            pattern,
            strip,
            prepend,
            trunk,
            caller_id,
        },
    )
    .await
}

/// Modifica la rotta `name` (il nome non cambia). Accesso dichiarato:
/// `Routes: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "outbound_route_update")]
pub async fn outbound_route_update(
    tenant: String,
    name: String,
    priority: String,
    pattern: String,
    strip: String,
    prepend: String,
    trunk: String,
    caller_id: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_route_update)(
        tenant,
        OutboundRouteInput {
            name,
            priority,
            pattern,
            strip,
            prepend,
            trunk,
            caller_id,
        },
    )
    .await
}

/// Elimina la rotta e torna all'elenco. Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "outbound_route_delete")]
pub async fn outbound_route_delete(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_route_delete)(tenant, name).await
}

/// Sposta la rotta di un posto nell'ordine di valutazione
/// (`direction`: [`MOVE_UP`] o [`MOVE_DOWN`]). Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "outbound_route_move")]
pub async fn outbound_route_move(
    tenant: String,
    name: String,
    direction: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_route_move)(tenant, name, direction).await
}

// --- Rotte in entrata ------------------------------------------------------

/// Tipo di destinazione di una rotta in entrata, come
/// `yggdrasil_telephony::route::DestinationKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum DestinationType {
    Extension,
    Queue,
    Ivr,
    RingGroup,
    /// Audio della libreria, poi riaggancio.
    Sound,
    /// Riaggancia: nessun elemento.
    Hangup,
    /// Numero esterno, con la classe per le uscite esterne dell'elemento.
    External,
    /// Casella vocale di un interno, con il saluto.
    Voicemail,
    /// Accesso alle caselle (chiede casella e PIN): nessun elemento.
    VoicemailMain,
    /// Sala di conferenza.
    Conference,
    /// Attuatore (sequenza di passi), con l'elenco degli attuatori.
    Actuator,
    /// Instradamento dinamico (sequenza di passi con ripiego), per nome.
    DynamicRoute,
    /// Destinazione che il pannello non sa leggere: mostrata come tale, mai
    /// fra le scelte ([`DestinationType::ALL`]) né riscritta.
    Unsupported,
}

impl DestinationType {
    pub const ALL: [DestinationType; 12] = [
        DestinationType::Extension,
        DestinationType::Queue,
        DestinationType::Ivr,
        DestinationType::RingGroup,
        DestinationType::Sound,
        DestinationType::Hangup,
        DestinationType::External,
        DestinationType::Voicemail,
        DestinationType::VoicemailMain,
        DestinationType::Conference,
        DestinationType::Actuator,
        DestinationType::DynamicRoute,
    ];

    /// Valore nel modulo e nelle API REST.
    pub fn value(self) -> &'static str {
        match self {
            DestinationType::Extension => "extension",
            DestinationType::Queue => "queue",
            DestinationType::Ivr => "ivr",
            DestinationType::RingGroup => "ring_group",
            DestinationType::Sound => "sound",
            DestinationType::Hangup => "hangup",
            DestinationType::External => "external",
            DestinationType::Voicemail => "voicemail",
            DestinationType::VoicemailMain => "voicemail_main",
            DestinationType::Conference => "conference",
            DestinationType::Actuator => "actuator",
            DestinationType::DynamicRoute => "dynamic_route",
            DestinationType::Unsupported => "unsupported",
        }
    }

    /// Inverso di [`DestinationType::value`].
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.value() == value)
    }

    /// "Interno", "Coda".
    pub fn label(self) -> &'static str {
        match self {
            DestinationType::Extension => "Interno",
            DestinationType::Queue => "Coda",
            DestinationType::Ivr => "IVR",
            DestinationType::RingGroup => "Ring group",
            DestinationType::Sound => "Audio e riaggancio",
            DestinationType::Hangup => "Riaggancia",
            DestinationType::External => "Numero esterno",
            DestinationType::Voicemail => "Casella vocale",
            DestinationType::VoicemailMain => "Accesso alla casella",
            DestinationType::Conference => "Conferenza",
            DestinationType::Actuator => "Attuatore",
            DestinationType::DynamicRoute => "Instradamento dinamico",
            DestinationType::Unsupported => "Non gestita dal pannello",
        }
    }

    /// Percorso della pagina della destinazione nel tenant.
    pub fn href(self, tenant: &str, number: &str) -> String {
        match self {
            DestinationType::Extension => format!("/{tenant}/admin/extensions/{number}"),
            DestinationType::Queue => format!("/{tenant}/admin/queues/{number}"),
            DestinationType::Ivr => format!("/{tenant}/admin/ivrs/{number}"),
            DestinationType::RingGroup => format!("/{tenant}/admin/ring-groups/{number}"),
            DestinationType::Sound => format!("/{tenant}/admin/sounds/{number}"),
            DestinationType::Voicemail => format!("/{tenant}/admin/voicemail/{number}"),
            DestinationType::Conference => format!("/{tenant}/admin/conferences/{number}"),
            DestinationType::Actuator => format!("/{tenant}/admin/actuators/{number}"),
            DestinationType::DynamicRoute => format!("/{tenant}/admin/dynamic-routes/{number}"),
            DestinationType::Hangup
            | DestinationType::External
            | DestinationType::VoicemailMain
            | DestinationType::Unsupported => {
                format!("/{tenant}/admin/inbound-routes")
            }
        }
    }
}

/// Valore del DID che prende qualsiasi numero chiamato.
pub const ANY_DID: &str = "any";

/// Rotta in entrata (riga dell'elenco e dati del dettaglio).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct InboundRouteRow {
    pub name: String,
    pub trunk: String,
    /// Numero esatto oppure [`ANY_DID`].
    pub did: String,
    pub destination_type: DestinationType,
    pub destination_number: String,
    /// Priorità in coda della destinazione.
    #[serde(default)]
    pub destination_priority: Option<u8>,
    /// Classe per le uscite esterne.
    #[serde(default)]
    pub external_class: Option<String>,
    /// Stato del trunk (sempre presente nelle risposte del server).
    pub trunk_state: Option<RouteTrunkState>,
}

/// Risposta di [`inbound_routes_list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundRouteList {
    pub rows: Vec<InboundRouteRow>,
    pub trunks_visible: bool,
}

/// Interno o coda da scegliere come destinazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationOption {
    pub number: String,
    pub display_name: String,
}

impl DestinationOption {
    /// "100 · Reception".
    pub fn label(&self) -> String {
        if self.display_name.is_empty() {
            self.number.clone()
        } else {
            format!("{} · {}", self.number, self.display_name)
        }
    }
}

/// Dati per il modulo di una rotta in entrata: ogni elenco solo a chi vede
/// il modulo relativo (`Trunks`, `Extensions`, `Queues`: `Elenco`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundFormOptions {
    pub trunks: Option<Vec<TrunkOption>>,
    pub extensions: Option<Vec<DestinationOption>>,
    pub queues: Option<Vec<DestinationOption>>,
    /// IVR, ring group, audio (solo a chi vede il modulo).
    #[serde(default)]
    pub ivrs: Option<Vec<DestinationOption>>,
    #[serde(default)]
    pub ring_groups: Option<Vec<DestinationOption>>,
    #[serde(default)]
    pub sounds: Option<Vec<DestinationOption>>,
    /// Classi di servizio per le uscite esterne.
    #[serde(default)]
    pub classes: Vec<String>,
}

/// Dati del modulo di una rotta in entrata: `did` è un numero oppure
/// [`ANY_DID`]; `destination_type` il valore di [`DestinationType::value`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundRouteInput {
    pub name: String,
    pub trunk: String,
    pub did: String,
    pub destination_type: String,
    pub destination_number: String,
    /// Priorità in coda (solo `queue`); `None` se non c'è.
    #[serde(default)]
    pub destination_priority: Option<String>,
    /// Classe per le uscite esterne; `None` se non c'è.
    #[serde(default)]
    pub external_class: Option<String>,
    /// Il modulo gestisce tutti i tipi, priorità e classe (web e TUI). Falso
    /// per chi non li tocca: una destinazione di altro tipo non si riscrive.
    #[serde(default)]
    pub full_editor: bool,
}

/// Rotte in entrata del tenant. Accesso dichiarato: `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "inbound_routes_list")]
pub async fn inbound_routes_list(tenant: String) -> Result<InboundRouteList, ManageError> {
    (super::manage::manage_backend()?.inbound_routes_list)(tenant).await
}

/// Dettaglio di una rotta in entrata; `None` se non esiste. Accesso
/// dichiarato: `Routes: Lettura`.
#[server(prefix = "/api", endpoint = "inbound_route_get")]
pub async fn inbound_route_get(
    tenant: String,
    name: String,
) -> Result<Option<InboundRouteRow>, ManageError> {
    (super::manage::manage_backend()?.inbound_route_get)(tenant, name).await
}

/// Trunk, interni e code da scegliere. Accesso dichiarato:
/// `Routes: Scrittura` (serve solo ai moduli).
#[server(prefix = "/api", endpoint = "inbound_route_options")]
pub async fn inbound_route_options(tenant: String) -> Result<InboundFormOptions, ManageError> {
    (super::manage::manage_backend()?.inbound_route_options)(tenant).await
}

/// Crea la rotta e porta al suo dettaglio. Accesso dichiarato:
/// `Routes: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "inbound_route_create")]
pub async fn inbound_route_create(
    tenant: String,
    name: String,
    trunk: String,
    did: String,
    destination_type: String,
    destination_number: String,
    #[server(default)] destination_priority: Option<String>,
    #[server(default)] external_class: Option<String>,
    #[server(default)] full_editor: bool,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.inbound_route_create)(
        tenant,
        InboundRouteInput {
            name,
            trunk,
            did,
            destination_type,
            destination_number,
            destination_priority,
            external_class,
            full_editor,
        },
    )
    .await
}

/// Modifica la rotta `name` (il nome non cambia). Accesso dichiarato:
/// `Routes: Scrittura`.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "inbound_route_update")]
pub async fn inbound_route_update(
    tenant: String,
    name: String,
    trunk: String,
    did: String,
    destination_type: String,
    destination_number: String,
    #[server(default)] destination_priority: Option<String>,
    #[server(default)] external_class: Option<String>,
    #[server(default)] full_editor: bool,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.inbound_route_update)(
        tenant,
        InboundRouteInput {
            name,
            trunk,
            did,
            destination_type,
            destination_number,
            destination_priority,
            external_class,
            full_editor,
        },
    )
    .await
}

/// Elimina la rotta e torna all'elenco. Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "inbound_route_delete")]
pub async fn inbound_route_delete(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.inbound_route_delete)(tenant, name).await
}
