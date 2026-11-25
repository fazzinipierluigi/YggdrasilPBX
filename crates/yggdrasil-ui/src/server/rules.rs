//! Server function delle regole delle rotte: in entrata (orario →
//! destinazione) e in uscita (condizioni → gruppo di trunk), più il gruppo
//! «altrimenti» delle rotte in uscita. Le regole si vedono con
//! `Routes: Elenco` e si modificano con `Routes: Scrittura` (spec,
//! decisione 6); il backend è `yggdrasil_server::ui_rules`.
//!
//! I tipi ricalcano `yggdrasil_telephony::route` con la stessa forma JSON:
//! le regole viaggiano come JSON nel campo `rules` e il server le legge
//! direttamente nei tipi del dominio. Un riordino manda le regole intere nel
//! nuovo ordine: il dominio lo accetta solo se sono esattamente quelle
//! salvate, così due riordini concorrenti non si mescolano.

use super::manage::ManageError;
use super::routes::DestinationType;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Come un gruppo sceglie l'ordine dei suoi trunk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrunkStrategy {
    /// Nell'ordine dell'elenco.
    #[default]
    Ordered,
    /// Dal più economico per il numero, secondo i listini dei trunk.
    Cost,
}

impl TrunkStrategy {
    pub const ALL: [TrunkStrategy; 2] = [TrunkStrategy::Ordered, TrunkStrategy::Cost];

    /// Valore nel modulo e nelle API REST (`ordered`, `cost`).
    pub fn value(self) -> &'static str {
        match self {
            TrunkStrategy::Ordered => "ordered",
            TrunkStrategy::Cost => "cost",
        }
    }

    /// Inverso di [`TrunkStrategy::value`].
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|strategy| strategy.value() == value)
    }
}

/// Trunk da provare in ordine, con il passaggio al successivo se il trunk
/// non può portare la chiamata.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkGroup {
    pub trunks: Vec<String>,
    pub strategy: TrunkStrategy,
}

/// Destinazione di una regola in entrata: `kind` è il valore di
/// [`DestinationType::value`] (`extension`, `queue`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleDestination {
    pub kind: String,
    pub number: String,
    /// Priorità in coda (solo `queue`), come
    /// `yggdrasil_telephony::route::Destination::priority`: viaggia intatta
    /// fra lettura e salvataggio anche se il pannello non la mostra ancora.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Saluto (solo `voicemail`): `unavailable`, `busy`, `none`; assente
    /// vale «non disponibile».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greeting: Option<String>,
}

impl RuleDestination {
    pub fn new(kind: DestinationType, number: &str) -> Self {
        Self {
            kind: kind.value().to_string(),
            number: number.to_string(),
            priority: None,
            greeting: None,
        }
    }

    /// Il tipo, se è uno di quelli noti.
    pub fn kind(&self) -> Option<DestinationType> {
        DestinationType::from_value(&self.kind)
    }
}

/// Regola di una rotta in entrata: se l'orario corrisponde, la chiamata va
/// alla destinazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundRule {
    pub schedule: String,
    pub destination: RuleDestination,
}

/// Condizioni di una regola in uscita, tutte in AND; un campo vuoto non
/// limita.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutboundConditions {
    pub schedule: Option<String>,
    pub classes: Vec<String>,
    pub extensions: Vec<String>,
    pub prefixes: Vec<String>,
}

/// Regola di una rotta in uscita: se le condizioni corrispondono, la
/// chiamata esce dal gruppo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRule {
    #[serde(default)]
    pub conditions: OutboundConditions,
    pub group: TrunkGroup,
}

/// Regole di una rotta in entrata (risposta di [`inbound_route_rules`]):
/// le regole in ordine, la destinazione «altrimenti» e gli orari citati che
/// non esistono più (la generazione salta quelle regole).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundRulesView {
    pub rules: Vec<InboundRule>,
    pub fallback: RuleDestination,
    pub missing_schedules: Vec<String>,
}

/// Regole di una rotta in uscita (risposta di [`outbound_route_rules`]): le
/// regole in ordine, il gruppo «altrimenti» e i riferimenti spariti (orari
/// e trunk che non esistono più: la generazione salta regole e trunk).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRulesView {
    pub rules: Vec<OutboundRule>,
    pub fallback: TrunkGroup,
    pub missing_schedules: Vec<String>,
    pub missing_trunks: Vec<String>,
}

/// Regole della rotta in entrata `name`; `None` se la rotta non esiste.
/// Accesso dichiarato: `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "inbound_route_rules")]
pub async fn inbound_route_rules(
    tenant: String,
    name: String,
) -> Result<Option<InboundRulesView>, ManageError> {
    (super::manage::manage_backend()?.inbound_route_rules)(tenant, name).await
}

/// Sostituisce le regole della rotta in entrata (`rules`: JSON di
/// `Vec<InboundRule>`) e ricarica la pagina. Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "inbound_rules_set")]
pub async fn inbound_rules_set(
    tenant: String,
    name: String,
    rules: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.inbound_rules_set)(tenant, name, rules).await
}

/// Riordina le regole della rotta in entrata: `rules` (JSON) sono le regole
/// salvate nel nuovo ordine. Riuscito, ricarica la pagina. Accesso
/// dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "inbound_rules_reorder")]
pub async fn inbound_rules_reorder(
    tenant: String,
    name: String,
    rules: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.inbound_rules_reorder)(tenant, name, rules).await
}

/// Regole della rotta in uscita `name`; `None` se la rotta non esiste.
/// Accesso dichiarato: `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "outbound_route_rules")]
pub async fn outbound_route_rules(
    tenant: String,
    name: String,
) -> Result<Option<OutboundRulesView>, ManageError> {
    (super::manage::manage_backend()?.outbound_route_rules)(tenant, name).await
}

/// Sostituisce le regole della rotta in uscita (`rules`: JSON di
/// `Vec<OutboundRule>`) e ricarica la pagina. Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "outbound_rules_set")]
pub async fn outbound_rules_set(
    tenant: String,
    name: String,
    rules: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_rules_set)(tenant, name, rules).await
}

/// Riordina le regole della rotta in uscita, come
/// [`inbound_rules_reorder`]. Accesso dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "outbound_rules_reorder")]
pub async fn outbound_rules_reorder(
    tenant: String,
    name: String,
    rules: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_rules_reorder)(tenant, name, rules).await
}

/// Sostituisce il gruppo «altrimenti» intero della rotta in uscita:
/// `trunks` sono i nomi in ordine separati da virgole, `strategy` il valore
/// di [`TrunkStrategy::value`]. Riuscito, ricarica la pagina. Accesso
/// dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "outbound_fallback_set")]
pub async fn outbound_fallback_set(
    tenant: String,
    name: String,
    trunks: String,
    strategy: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.outbound_fallback_set)(tenant, name, trunks, strategy).await
}
