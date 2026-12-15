//! Server function delle pagine delle code (`/{t}/admin/queues`).
//!
//! Come per gli interni, il tenant è un argomento e il backend
//! (`yggdrasil_server::ui_queues`) controlla il permesso su quel tenant prima
//! di leggere qualunque dato.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Strategia di distribuzione delle chiamate fra i membri della coda, come
/// `yggdrasil_telephony::queue::QueueStrategy` (che non si compila per il
/// browser). Il valore dei moduli è quello delle API REST (`ring_all`, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum Strategy {
    RingAll,
    LeastRecent,
    Random,
    RrMemory,
    Linear,
    FewestCalls,
    WRandom,
}

impl Strategy {
    /// Tutte, nell'ordine in cui la pagina le propone.
    pub const ALL: [Strategy; 7] = [
        Strategy::RingAll,
        Strategy::LeastRecent,
        Strategy::Random,
        Strategy::RrMemory,
        Strategy::Linear,
        Strategy::FewestCalls,
        Strategy::WRandom,
    ];

    /// Valore nel modulo e nelle API REST.
    pub fn value(self) -> &'static str {
        match self {
            Strategy::RingAll => "ring_all",
            Strategy::LeastRecent => "least_recent",
            Strategy::Random => "random",
            Strategy::RrMemory => "rr_memory",
            Strategy::Linear => "linear",
            Strategy::FewestCalls => "fewest_calls",
            Strategy::WRandom => "w_random",
        }
    }

    /// Inverso di [`Strategy::value`].
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|strategy| strategy.value() == value)
    }

    /// Nome breve mostrato nella pagina.
    pub fn label(self) -> &'static str {
        match self {
            Strategy::RingAll => "Squillano tutti",
            Strategy::LeastRecent => "Il meno recente",
            Strategy::Random => "Casuale",
            Strategy::RrMemory => "A turno",
            Strategy::Linear => "In ordine",
            Strategy::FewestCalls => "Meno chiamate",
            Strategy::WRandom => "Casuale pesata",
        }
    }

    /// Spiegazione per chi sceglie.
    pub fn description(self) -> &'static str {
        match self {
            Strategy::RingAll => {
                "Tutti i membri squillano insieme: risponde il primo che alza la cornetta. Adatta a gruppi piccoli in cui conta rispondere subito."
            }
            Strategy::LeastRecent => {
                "Squilla per primo il membro che ha concluso una chiamata di questa coda da più tempo: il lavoro si distribuisce in modo equo."
            }
            Strategy::Random => {
                "Squilla un membro scelto a caso: nel tempo le chiamate si dividono in modo simile fra tutti."
            }
            Strategy::RrMemory => {
                "Squilla un membro alla volta, a turno: ogni chiamata riparte dal membro dopo quello che ha risposto l'ultima volta."
            }
            Strategy::Linear => {
                "Squilla un membro alla volta, sempre nello stesso ordine dell'elenco: risponde per primo chi è in cima."
            }
            Strategy::FewestCalls => {
                "Squilla per primo il membro che ha risposto a meno chiamate di questa coda."
            }
            Strategy::WRandom => {
                "Squilla un membro scelto a caso. Asterisk sceglierebbe in base alla penalità dei membri, ma le code di Yggdrasil non hanno penalità: per ora si comporta esattamente come «Casuale»."
            }
        }
    }
}

/// Riga dell'elenco delle code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct QueueRow {
    pub number: String,
    pub display_name: String,
    pub strategy: Strategy,
    /// Numeri degli interni membri.
    pub members: Vec<String>,
}

/// Membro di una coda nel dettaglio: il numero e il nome dell'interno,
/// `None` se l'interno non esiste (più) o se i nomi non sono visibili
/// ([`QueueDetail::names_visible`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueMember {
    pub number: String,
    pub display_name: Option<String>,
}

/// Dettaglio di una coda (risposta di [`queue_get`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDetail {
    pub number: String,
    pub display_name: String,
    pub strategy: Strategy,
    pub members: Vec<QueueMember>,
    /// L'utente vede gli interni (`Extensions: Elenco`): i nomi dei membri
    /// sono letti e `None` vuol dire "interno inesistente". Altrimenti
    /// nessun nome.
    pub names_visible: bool,
}

/// Interno che si può scegliere come membro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberOption {
    pub number: String,
    pub display_name: String,
}

/// Dati del modulo di una coda. `strategy` è il valore di
/// [`Strategy::value`]; `members` i numeri separati da virgole (vedi
/// [`parse_members`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueInput {
    pub number: String,
    pub display_name: String,
    pub strategy: String,
    pub members: String,
}

/// Separatore dei membri nel campo `members` del modulo. I numeri degli
/// interni sono identificatori (lettere, cifre e `_`): la virgola non può
/// farne parte.
pub const MEMBER_SEPARATOR: char = ',';

/// Numeri dei membri dal campo del modulo: separati da virgole, spazi
/// attorno tolti, vuoti scartati, ripetizioni tolte (resta la prima).
pub fn parse_members(value: &str) -> Vec<String> {
    let mut members: Vec<String> = Vec::new();
    for member in value.split(MEMBER_SEPARATOR).map(str::trim) {
        if !member.is_empty() && !members.iter().any(|known| known == member) {
            members.push(member.to_string());
        }
    }
    members
}

/// Campo del modulo da un elenco di membri (inverso di [`parse_members`]).
pub fn join_members(members: &[String]) -> String {
    members.join(&MEMBER_SEPARATOR.to_string())
}

/// Elenco delle code del tenant. Accesso dichiarato: `Queues: Elenco`.
#[server(prefix = "/api", endpoint = "queues_list")]
pub async fn queues_list(tenant: String) -> Result<Vec<QueueRow>, ManageError> {
    (super::manage::manage_backend()?.queues_list)(tenant).await
}

/// Dettaglio di una coda con i nomi dei membri; `None` se non esiste.
/// Accesso dichiarato: `Queues: Lettura`.
#[server(prefix = "/api", endpoint = "queue_get")]
pub async fn queue_get(tenant: String, number: String) -> Result<Option<QueueDetail>, ManageError> {
    (super::manage::manage_backend()?.queue_get)(tenant, number).await
}

/// Rotte in entrata che hanno la coda come destinazione (risposta di
/// [`queue_blockers`]): i nomi solo a chi ha `Routes: Elenco`; agli altri
/// quante sono (`hidden_routes`, con l'elenco vuoto).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueUsage {
    pub routes: Vec<String>,
    pub hidden_routes: u32,
    /// IVR, ring group, code e interni che la usano, in italiano.
    #[serde(default)]
    pub apps: Vec<String>,
    /// Di quelli, quanti l'utente non vede.
    #[serde(default)]
    pub hidden_apps: u32,
}

/// Rotte in entrata che hanno la coda come destinazione. Accesso
/// dichiarato: `Queues: Scrittura`.
#[server(prefix = "/api", endpoint = "queue_blockers")]
pub async fn queue_blockers(tenant: String, number: String) -> Result<QueueUsage, ManageError> {
    (super::manage::manage_backend()?.queue_blockers)(tenant, number).await
}

/// Interni del tenant da scegliere come membri. Accesso dichiarato:
/// `Queues: Scrittura` (serve solo ai moduli).
#[server(prefix = "/api", endpoint = "queue_member_options")]
pub async fn queue_member_options(tenant: String) -> Result<Vec<MemberOption>, ManageError> {
    (super::manage::manage_backend()?.queue_member_options)(tenant).await
}

/// Crea la coda e porta al suo dettaglio. Accesso dichiarato:
/// `Queues: Scrittura`.
#[server(prefix = "/api", endpoint = "queue_create")]
pub async fn queue_create(
    tenant: String,
    number: String,
    display_name: String,
    strategy: String,
    members: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.queue_create)(
        tenant,
        QueueInput {
            number,
            display_name,
            strategy,
            members,
        },
    )
    .await
}

/// Modifica nome, strategia e membri della coda `number`. Accesso
/// dichiarato: `Queues: Scrittura`.
#[server(prefix = "/api", endpoint = "queue_update")]
pub async fn queue_update(
    tenant: String,
    number: String,
    display_name: String,
    strategy: String,
    members: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.queue_update)(
        tenant,
        QueueInput {
            number,
            display_name,
            strategy,
            members,
        },
    )
    .await
}

/// Elimina la coda e torna all'elenco. Accesso dichiarato:
/// `Queues: Scrittura`.
#[server(prefix = "/api", endpoint = "queue_delete")]
pub async fn queue_delete(tenant: String, number: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.queue_delete)(tenant, number).await
}
