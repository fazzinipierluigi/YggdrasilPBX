//! Rotte in uscita (pattern composto → trunk) e in entrata (DID di un trunk
//! → interno o coda) del tenant. Vedi
//! `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`, "Modello dati".
//!
//! Gli indici unici (`outbound_routes.priority`, `inbound_routes.{trunk,did}`)
//! vengono da [`crate::TELEPHONY_MIGRATIONS`]; i riferimenti a trunk e
//! destinazioni sono controllati qui, prima della scrittura (controllo e
//! scrittura non sono atomici: due richieste concorrenti che creano una
//! rotta e cancellano il trunk possono ancora intrecciarsi).

use crate::error::TelephonyError;
use crate::recording::RecordOption;
use crate::references::Ref;
use crate::validation::{
    validate_caller_id, validate_did, validate_external_number, validate_identifier, validate_name,
    validate_number_prefix, validate_pattern, validate_prepend,
};
use crate::voicemail::Greeting;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const OUTBOUND_ROUTES_COLLECTION: &str = "outbound_routes";
pub const INBOUND_ROUTES_COLLECTION: &str = "inbound_routes";

/// Massimo di cifre tolte in testa al numero composto.
const MAX_STRIP: u8 = 20;

/// Massimo di regole di una rotta (in entrata o in uscita).
pub const MAX_RULES: usize = 100;
/// Massimo di trunk di un gruppo.
pub const MAX_GROUP_TRUNKS: usize = 20;

/// Messaggio di un riordino con un elenco che non è una permutazione esatta
/// delle regole salvate.
pub const NOT_A_PERMUTATION: &str =
    "l'elenco non contiene esattamente le regole della rotta: rileggi la rotta e riprova";

/// Come un gruppo sceglie l'ordine dei suoi trunk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum TrunkStrategy {
    /// Nell'ordine dell'elenco.
    #[default]
    Ordered,
    /// Dal più economico per il numero (prezzo al minuto, poi scatto, poi
    /// ordine dell'elenco), vedi [`crate::trunk::order_by_cost`].
    Cost,
}

impl TrunkStrategy {
    /// Valore memorizzato su MongoDB, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            TrunkStrategy::Ordered => "ordered",
            TrunkStrategy::Cost => "cost",
        }
    }
}

/// Trunk da provare in ordine, con failover sul successivo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TrunkGroup {
    pub trunks: Vec<String>,
    pub strategy: TrunkStrategy,
}

impl TrunkGroup {
    /// Gruppo di un solo trunk, in ordine: quello di una rotta della Fase 1.
    pub fn single(trunk: &str) -> Self {
        Self {
            trunks: vec![trunk.to_string()],
            strategy: TrunkStrategy::Ordered,
        }
    }

    /// Lo stesso gruppo con `trunk` al primo posto: sostituisce il primo e
    /// sparisce dal resto dell'elenco se c'era; la strategia resta. Serve a
    /// chi modifica solo il primo trunk (servizi, REST, pannello e TUI della
    /// Fase 1).
    pub fn with_first(&self, trunk: &str) -> Self {
        let mut trunks = vec![trunk.to_string()];
        trunks.extend(
            self.trunks
                .iter()
                .skip(1)
                .filter(|name| *name != trunk)
                .cloned(),
        );
        Self {
            trunks,
            strategy: self.strategy,
        }
    }
}

/// Condizioni di una regola in uscita, tutte in AND; un campo vuoto non
/// limita.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct OutboundConditions {
    /// Orario che deve corrispondere.
    pub schedule: Option<String>,
    /// Classi di servizio del chiamante (una qualunque).
    pub classes: Vec<String>,
    /// Interni del chiamante (uno qualunque).
    pub extensions: Vec<String>,
    /// Prefissi del numero composto (uno qualunque), solo cifre.
    pub prefixes: Vec<String>,
}

/// Regola di una rotta in uscita: se le condizioni corrispondono, la
/// chiamata esce dal gruppo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OutboundRule {
    #[serde(default)]
    pub conditions: OutboundConditions,
    pub group: TrunkGroup,
}

/// Regola di una rotta in entrata: se l'orario corrisponde, la chiamata va
/// alla destinazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InboundRule {
    pub schedule: String,
    pub destination: Destination,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredOutboundRoute")]
pub struct OutboundRoute {
    #[serde(rename = "_id")]
    pub name: String,
    /// Ordine di valutazione (più bassa = prima), unico nel tenant.
    pub priority: u32,
    pub pattern: String,
    /// Cifre tolte in testa al numero composto, 0-20.
    pub strip: u8,
    /// Cifre aggiunte in testa alle cifre rimaste.
    pub prepend: String,
    /// Regole in ordine: vince la prima le cui condizioni corrispondono.
    pub rules: Vec<OutboundRule>,
    /// Gruppo «altrimenti», se nessuna regola corrisponde.
    pub fallback: TrunkGroup,
    pub caller_id: Option<String>,
    /// Registrazione delle chiamate della rotta. Assente nei documenti
    /// precedenti: spenta.
    pub record: RecordOption,
    pub created_at: DateTime,
}

impl OutboundRoute {
    /// Vero se il trunk è nel gruppo «altrimenti» o in quello di una regola.
    pub fn uses_trunk(&self, trunk: &str) -> bool {
        self.fallback.trunks.iter().any(|name| name == trunk)
            || self
                .rules
                .iter()
                .any(|rule| rule.group.trunks.iter().any(|name| name == trunk))
    }
}

/// Forma letta da MongoDB: un documento della Fase 1 non ancora migrato
/// (migrazione v5) ha `trunk` al posto di `fallback` e nessuna regola.
#[derive(Deserialize)]
struct StoredOutboundRoute {
    #[serde(rename = "_id")]
    name: String,
    priority: u32,
    pattern: String,
    strip: u8,
    prepend: String,
    #[serde(default)]
    rules: Vec<OutboundRule>,
    #[serde(default)]
    fallback: Option<TrunkGroup>,
    #[serde(default)]
    trunk: Option<String>,
    #[serde(default)]
    caller_id: Option<String>,
    #[serde(default)]
    record: RecordOption,
    created_at: DateTime,
}

impl TryFrom<StoredOutboundRoute> for OutboundRoute {
    type Error = String;

    fn try_from(stored: StoredOutboundRoute) -> Result<Self, Self::Error> {
        let fallback = match (stored.fallback, stored.trunk) {
            (Some(fallback), _) => fallback,
            (None, Some(trunk)) => TrunkGroup::single(&trunk),
            (None, None) => return Err("rotta in uscita senza `fallback`".to_string()),
        };
        Ok(Self {
            name: stored.name,
            priority: stored.priority,
            pattern: stored.pattern,
            strip: stored.strip,
            prepend: stored.prepend,
            rules: stored.rules,
            fallback,
            caller_id: stored.caller_id,
            record: stored.record,
            created_at: stored.created_at,
        })
    }
}

/// Tipo di destinazione. `number` di [`Destination`] porta il numero o il
/// nome dell'elemento; i valori su MongoDB sono quelli di serde, in
/// snake_case, e un tipo nuovo (per esempio `voicemail`) si aggiunge senza
/// migrare i documenti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Extension,
    Queue,
    Ivr,
    RingGroup,
    /// Riproduce l'audio della libreria e riaggancia.
    Sound,
    /// Riaggancia; `number` vuoto.
    Hangup,
    /// Numero esterno, chiamato con la classe per le uscite esterne
    /// dell'elemento.
    External,
    /// Casella vocale dell'interno `number`, con `greeting` a scelta.
    Voicemail,
    /// Accesso alle caselle (chiede casella e PIN); `number` vuoto.
    VoicemailMain,
    /// Sala di conferenza di numero `number`.
    Conference,
}

impl DestinationKind {
    /// Valore memorizzato su MongoDB, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            DestinationKind::Extension => "extension",
            DestinationKind::Queue => "queue",
            DestinationKind::Ivr => "ivr",
            DestinationKind::RingGroup => "ring_group",
            DestinationKind::Sound => "sound",
            DestinationKind::Hangup => "hangup",
            DestinationKind::External => "external",
            DestinationKind::Voicemail => "voicemail",
            DestinationKind::VoicemailMain => "voicemail_main",
            DestinationKind::Conference => "conference",
        }
    }
}

/// Priorità di chi entra in coda da una destinazione `queue`: più alta passa
/// avanti.
pub const QUEUE_PRIORITY_RANGE: RangeInclusive<u8> = 0..=10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Destination {
    pub kind: DestinationKind,
    pub number: String,
    /// Solo per `queue` ([`QUEUE_PRIORITY_RANGE`]). Assente nei documenti
    /// del pezzo 2 e non scritto quando manca: il documento resta uguale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Solo per `voicemail`: quale saluto. Assente nei documenti precedenti
    /// e non scritto quando manca (vale «non disponibile»).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greeting: Option<Greeting>,
}

impl Destination {
    /// Destinazione senza priorità né saluto.
    pub fn new(kind: DestinationKind, number: &str) -> Self {
        Self {
            kind,
            number: number.to_string(),
            priority: None,
            greeting: None,
        }
    }

    /// Il saluto di una destinazione `voicemail`: «non disponibile» se non è
    /// scelto.
    pub fn voicemail_greeting(&self) -> Greeting {
        self.greeting.unwrap_or_default()
    }

    /// L'elemento a cui porta, se è un elemento del tenant (non per
    /// `hangup` ed `external`).
    pub fn target(&self) -> Option<Ref> {
        let name = self.number.clone();
        match self.kind {
            DestinationKind::Extension => Some(Ref::Extension(name)),
            DestinationKind::Queue => Some(Ref::Queue(name)),
            DestinationKind::Ivr => Some(Ref::Ivr(name)),
            DestinationKind::RingGroup => Some(Ref::RingGroup(name)),
            DestinationKind::Sound => Some(Ref::Sound(name)),
            DestinationKind::Voicemail => Some(Ref::Voicemail(name)),
            DestinationKind::Conference => Some(Ref::Conference(name)),
            DestinationKind::Hangup
            | DestinationKind::External
            | DestinationKind::VoicemailMain => None,
        }
    }
}

/// Formato della destinazione, senza guardare il database: `hangup` e
/// `voicemail_main` con `number` vuoto, `external` con un numero esatto (come
/// il cellulare), gli altri tipi con un identificatore; la priorità solo per
/// `queue` e in [`QUEUE_PRIORITY_RANGE`]; il saluto solo per `voicemail`.
pub fn validate_destination(destination: &Destination) -> Result<(), TelephonyError> {
    match destination.kind {
        DestinationKind::Hangup if !destination.number.is_empty() => {
            return Err(TelephonyError::InvalidValue(
                "la destinazione «riaggancia» non ha un numero".to_string(),
            ));
        }
        DestinationKind::VoicemailMain if !destination.number.is_empty() => {
            return Err(TelephonyError::InvalidValue(
                "la destinazione «accesso alle caselle» non ha un numero".to_string(),
            ));
        }
        DestinationKind::Hangup | DestinationKind::VoicemailMain => {}
        DestinationKind::External => validate_external_number(&destination.number)?,
        _ => validate_identifier(&destination.number)?,
    }
    if destination.greeting.is_some() && destination.kind != DestinationKind::Voicemail {
        return Err(TelephonyError::InvalidValue(
            "il saluto vale solo per una destinazione casella vocale".to_string(),
        ));
    }
    match destination.priority {
        Some(_) if destination.kind != DestinationKind::Queue => Err(TelephonyError::InvalidValue(
            "la priorità vale solo per una destinazione coda".to_string(),
        )),
        Some(priority) if !QUEUE_PRIORITY_RANGE.contains(&priority) => {
            Err(TelephonyError::InvalidValue(format!(
                "priorità {priority}: da {} a {}",
                QUEUE_PRIORITY_RANGE.start(),
                QUEUE_PRIORITY_RANGE.end()
            )))
        }
        _ => Ok(()),
    }
}

/// Formato ed esistenza di ogni destinazione (prima i formati di tutte, poi
/// i riferimenti), poi la classe per le uscite esterne: obbligatoria se una
/// destinazione è `external`, e se c'è deve esistere.
pub(crate) async fn check_destinations(
    db: &Database,
    destinations: &[&Destination],
    external_class: Option<&str>,
) -> Result<(), TelephonyError> {
    for destination in destinations {
        validate_destination(destination)?;
    }
    for destination in destinations {
        ensure_destination_exists(db, destination).await?;
    }
    let external = destinations
        .iter()
        .any(|destination| destination.kind == DestinationKind::External);
    crate::class_of_service::check_external_class(db, external_class, external).await
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundRoute {
    #[serde(rename = "_id")]
    pub name: String,
    pub trunk: String,
    /// Numero esatto oppure `any`.
    pub did: String,
    /// Destinazione «altrimenti», se nessuna regola corrisponde.
    pub destination: Destination,
    /// Regole in ordine: vince la prima il cui orario corrisponde. Assenti
    /// nei documenti della Fase 1.
    #[serde(default)]
    pub rules: Vec<InboundRule>,
    /// Classe di servizio per le uscite esterne: obbligatoria se una
    /// destinazione è `external`, senza predefinito. Assente nei documenti
    /// del pezzo 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_class: Option<String>,
    /// Registrazione delle chiamate della rotta. Assente nei documenti
    /// precedenti: spenta.
    #[serde(default)]
    pub record: RecordOption,
    pub created_at: DateTime,
}

impl InboundRoute {
    /// Destinazione «altrimenti» e quelle delle regole.
    pub fn destinations(&self) -> impl Iterator<Item = &Destination> {
        std::iter::once(&self.destination).chain(self.rules.iter().map(|rule| &rule.destination))
    }
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

async fn ensure_trunk_exists(db: &Database, trunk: &str) -> Result<(), TelephonyError> {
    if crate::trunk::find_trunk(db, trunk).await?.is_none() {
        return Err(TelephonyError::NotFound(format!(
            "il trunk '{trunk}' non esiste"
        )));
    }
    Ok(())
}

async fn ensure_schedule_exists(db: &Database, schedule: &str) -> Result<(), TelephonyError> {
    validate_identifier(schedule)?;
    if crate::schedule::find_schedule(db, schedule)
        .await?
        .is_none()
    {
        return Err(TelephonyError::NotFound(format!(
            "l'orario '{schedule}' non esiste"
        )));
    }
    Ok(())
}

/// Un gruppo di trunk ha almeno un trunk, senza ripetizioni, e ognuno
/// esiste. `label` dice quale gruppo nei messaggi.
async fn check_group(db: &Database, group: &TrunkGroup, label: &str) -> Result<(), TelephonyError> {
    if group.trunks.is_empty() {
        return Err(TelephonyError::InvalidValue(format!(
            "il gruppo di trunk {label} deve avere almeno un trunk"
        )));
    }
    if group.trunks.len() > MAX_GROUP_TRUNKS {
        return Err(TelephonyError::InvalidValue(format!(
            "il gruppo di trunk {label} ha {} trunk: al massimo {MAX_GROUP_TRUNKS}",
            group.trunks.len()
        )));
    }
    for (index, trunk) in group.trunks.iter().enumerate() {
        validate_identifier(trunk)?;
        if group.trunks[..index].contains(trunk) {
            return Err(TelephonyError::InvalidValue(format!(
                "il trunk '{trunk}' è ripetuto nel gruppo {label}"
            )));
        }
    }
    for trunk in &group.trunks {
        ensure_trunk_exists(db, trunk).await?;
    }
    Ok(())
}

fn check_rule_count(count: usize) -> Result<(), TelephonyError> {
    if count > MAX_RULES {
        return Err(TelephonyError::InvalidValue(format!(
            "{count} regole: al massimo {MAX_RULES} per rotta"
        )));
    }
    Ok(())
}

/// Condizioni e gruppo di ogni regola in uscita: prima i formati di tutte
/// le regole, poi i riferimenti (orario, classi, interni, trunk).
async fn check_outbound_rules(db: &Database, rules: &[OutboundRule]) -> Result<(), TelephonyError> {
    check_rule_count(rules.len())?;
    for rule in rules {
        let conditions = &rule.conditions;
        if let Some(schedule) = &conditions.schedule {
            validate_identifier(schedule)?;
        }
        for name in conditions.classes.iter().chain(&conditions.extensions) {
            validate_identifier(name)?;
        }
        for prefix in &conditions.prefixes {
            validate_number_prefix(prefix)?;
        }
    }
    for (index, rule) in rules.iter().enumerate() {
        let conditions = &rule.conditions;
        if let Some(schedule) = &conditions.schedule {
            ensure_schedule_exists(db, schedule).await?;
        }
        for class in &conditions.classes {
            if crate::class_of_service::find_class_of_service(db, class)
                .await?
                .is_none()
            {
                return Err(TelephonyError::NotFound(format!(
                    "la classe di servizio '{class}' non esiste"
                )));
            }
        }
        for number in &conditions.extensions {
            if crate::extension::find_extension(db, number)
                .await?
                .is_none()
            {
                return Err(TelephonyError::NotFound(format!(
                    "l'interno '{number}' non esiste"
                )));
            }
        }
        check_group(db, &rule.group, &format!("della regola {}", index + 1)).await?;
    }
    Ok(())
}

/// Orario di ogni regola in entrata e tutte le destinazioni della rotta
/// («altrimenti» e regole) con la sua classe per le uscite esterne.
async fn check_inbound_rules(
    db: &Database,
    destination: &Destination,
    rules: &[InboundRule],
    external_class: Option<&str>,
) -> Result<(), TelephonyError> {
    check_rule_count(rules.len())?;
    for rule in rules {
        validate_identifier(&rule.schedule)?;
        validate_destination(&rule.destination)?;
    }
    for rule in rules {
        ensure_schedule_exists(db, &rule.schedule).await?;
    }
    let destinations: Vec<&Destination> = std::iter::once(destination)
        .chain(rules.iter().map(|rule| &rule.destination))
        .collect();
    check_destinations(db, &destinations, external_class).await?;
    // Da trunk si arriva solo alle sale che lo ammettono, anche attraverso gli
    // IVR.
    let refs: Vec<Ref> = destinations.iter().filter_map(|d| d.target()).collect();
    crate::conference::check_trunk_exposure(db, refs, None).await
}

fn rules_to_bson<T: Serialize>(rules: &[T]) -> Result<mongodb::bson::Bson, TelephonyError> {
    mongodb::bson::to_bson(rules).map_err(|error| {
        TelephonyError::InvalidValue(format!("regole non serializzabili: {error}"))
    })
}

/// Vero se `proposed` contiene esattamente le regole di `current`, ognuna
/// tante volte quante ci sono, in un ordine qualunque.
fn is_permutation<T: PartialEq>(current: &[T], proposed: &[T]) -> bool {
    if current.len() != proposed.len() {
        return false;
    }
    let mut used = vec![false; current.len()];
    proposed.iter().all(|rule| {
        let found = current
            .iter()
            .enumerate()
            .find(|(index, candidate)| !used[*index] && *candidate == rule);
        match found {
            Some((index, _)) => {
                used[index] = true;
                true
            }
            None => false,
        }
    })
}

/// Sostituisce le regole della rotta `name` di `collection` con `proposed`
/// se è una permutazione esatta di `current` (le regole lette; altrimenti
/// `InvalidValue` con [`NOT_A_PERMUTATION`]), e solo se nel frattempo le
/// regole salvate non sono cambiate: la scrittura vale solo con le regole
/// ancora uguali a `current`, così due riordini concorrenti non si
/// mescolano mai. Altrimenti `Modified`. `between` è atteso prima della
/// scrittura: in produzione non fa nulla, nei test simula una scrittura
/// concorrente.
async fn write_reorder<T: Serialize + PartialEq>(
    db: &Database,
    collection: &str,
    name: &str,
    current: &[T],
    proposed: &[T],
    between: impl std::future::Future<Output = ()>,
) -> Result<(), TelephonyError> {
    if !is_permutation(current, proposed) {
        return Err(TelephonyError::InvalidValue(NOT_A_PERMUTATION.to_string()));
    }
    between.await;
    let result = db
        .collection::<Document>(collection)
        .update_one(
            doc! { "_id": name, "rules": rules_to_bson(current)? },
            doc! { "$set": { "rules": rules_to_bson(proposed)? } },
        )
        .await?;
    if result.matched_count == 0 {
        return Err(TelephonyError::Modified);
    }
    Ok(())
}

/// Cifre da togliere in testa al numero composto: al massimo 20.
pub fn validate_strip(strip: u8) -> Result<(), TelephonyError> {
    if strip > MAX_STRIP {
        return Err(TelephonyError::InvalidValue(format!(
            "cifre da togliere {strip}: al massimo {MAX_STRIP}"
        )));
    }
    Ok(())
}

/// L'ordine dei controlli (pattern, cifre da togliere, prefisso, CallerID,
/// dopo il nome) è ripetuto in `yggdrasil-server/src/services/routes.rs`
/// (`check_outbound`) per attribuire l'errore al campo: va cambiato in
/// entrambi.
fn validate_outbound(
    pattern: &str,
    strip: u8,
    prepend: &str,
    caller_id: Option<&str>,
) -> Result<(), TelephonyError> {
    validate_pattern(pattern)?;
    validate_strip(strip)?;
    validate_prepend(prepend)?;
    if let Some(caller_id) = caller_id {
        validate_caller_id(caller_id)?;
    }
    Ok(())
}

/// Valida i campi di una rotta in entrata e verifica che trunk e
/// destinazioni (quella data e quelle delle regole) esistano, con la classe
/// per le uscite esterne.
///
/// L'ordine dei controlli di formato (DID, destinazione, dopo il nome) è
/// ripetuto in `yggdrasil-server/src/services/routes.rs` (`check_inbound`):
/// va cambiato in entrambi.
async fn check_inbound(
    db: &Database,
    trunk: &str,
    did: &str,
    destination: &Destination,
    rules: &[InboundRule],
    external_class: Option<&str>,
) -> Result<(), TelephonyError> {
    validate_did(did)?;
    validate_destination(destination)?;
    ensure_trunk_exists(db, trunk).await?;
    check_inbound_rules(db, destination, rules, external_class).await
}

/// L'elemento della destinazione esiste (`hangup` ed `external` non ne
/// hanno). Formato già validato.
pub(crate) async fn ensure_destination_exists(
    db: &Database,
    destination: &Destination,
) -> Result<(), TelephonyError> {
    let number = destination.number.as_str();
    let (exists, label) = match destination.kind {
        DestinationKind::Extension => (
            crate::extension::find_extension(db, number)
                .await?
                .is_some(),
            "l'interno",
        ),
        DestinationKind::Queue => (
            crate::queue::find_queue(db, number).await?.is_some(),
            "la coda",
        ),
        DestinationKind::Ivr => (crate::ivr::find_ivr(db, number).await?.is_some(), "l'IVR"),
        DestinationKind::RingGroup => (
            crate::ring_group::find_ring_group(db, number)
                .await?
                .is_some(),
            "il ring group",
        ),
        DestinationKind::Sound => (
            crate::sound::find_sound(db, number).await?.is_some(),
            "l'audio",
        ),
        DestinationKind::Conference => (
            crate::conference::find_room(db, number).await?.is_some(),
            "la sala di conferenza",
        ),
        DestinationKind::Voicemail => {
            // Una casella spenta non registra: la destinazione è rifiutata
            // come un riferimento non valido.
            match crate::voicemail::get_box(db, number).await? {
                Some(mailbox) if mailbox.enabled => (true, ""),
                Some(_) => {
                    return Err(TelephonyError::InvalidValue(format!(
                        "la casella vocale dell'interno '{number}' non è attiva"
                    )));
                }
                None => (false, "la casella vocale dell'interno"),
            }
        }
        DestinationKind::Hangup | DestinationKind::External | DestinationKind::VoicemailMain => {
            (true, "")
        }
    };
    if !exists {
        return Err(TelephonyError::NotFound(format!(
            "{label} '{number}' non esiste"
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn create_outbound_route(
    db: &Database,
    name: &str,
    priority: u32,
    pattern: &str,
    strip: u8,
    prepend: &str,
    fallback: &TrunkGroup,
    caller_id: Option<&str>,
) -> Result<OutboundRoute, TelephonyError> {
    validate_name(name)?;
    validate_outbound(pattern, strip, prepend, caller_id)?;
    check_group(db, fallback, "«altrimenti»").await?;
    let route = OutboundRoute {
        name: name.to_string(),
        priority,
        pattern: pattern.to_string(),
        strip,
        prepend: prepend.to_string(),
        rules: Vec::new(),
        fallback: fallback.clone(),
        caller_id: caller_id.map(str::to_string),
        record: RecordOption::default(),
        created_at: DateTime::now(),
    };
    db.collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .insert_one(route.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(route)
}

pub async fn find_outbound_route(
    db: &Database,
    name: &str,
) -> Result<Option<OutboundRoute>, TelephonyError> {
    Ok(db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Rotte in uscita in ordine di priorità crescente (ordine di valutazione).
pub async fn list_outbound_routes(db: &Database) -> Result<Vec<OutboundRoute>, TelephonyError> {
    let mut cursor = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "priority": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(route) = cursor.try_next().await? {
        result.push(route);
    }
    Ok(result)
}

/// `false` se la rotta non esiste. Priorità già usata da un'altra rotta →
/// `AlreadyExists`.
#[allow(clippy::too_many_arguments)]
pub async fn update_outbound_route(
    db: &Database,
    name: &str,
    priority: u32,
    pattern: &str,
    strip: u8,
    prepend: &str,
    fallback: &TrunkGroup,
    caller_id: Option<&str>,
) -> Result<bool, TelephonyError> {
    validate_outbound(pattern, strip, prepend, caller_id)?;
    check_group(db, fallback, "«altrimenti»").await?;
    // Un documento della Fase 1 non migrato perde `trunk`: il gruppo lo
    // sostituisce.
    let fallback = mongodb::bson::to_bson(fallback).map_err(|error| {
        TelephonyError::InvalidValue(format!("gruppo non serializzabile: {error}"))
    })?;
    let result = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! {
                "$set": {
                    "priority": i64::from(priority),
                    "pattern": pattern,
                    "strip": i32::from(strip),
                    "prepend": prepend,
                    "fallback": fallback,
                    "caller_id": caller_id,
                },
                "$unset": { "trunk": "" },
            },
        )
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Sostituisce le regole della rotta in uscita (l'ultima scrittura vince).
/// Ogni riferimento (orario, classi, interni, trunk) deve esistere, i
/// prefissi sono solo cifre e ogni gruppo ha almeno un trunk. `false` se
/// la rotta non esiste.
pub async fn set_outbound_rules(
    db: &Database,
    name: &str,
    rules: &[OutboundRule],
) -> Result<bool, TelephonyError> {
    check_outbound_rules(db, rules).await?;
    let result = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "rules": rules_to_bson(rules)? } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Sostituisce il gruppo «altrimenti» della rotta in uscita (l'ultima
/// scrittura vince): almeno un trunk, al massimo [`MAX_GROUP_TRUNKS`],
/// senza ripetizioni, ognuno esistente. `false` se la rotta non esiste.
/// Un documento della Fase 1 non migrato perde `trunk`, come in
/// [`update_outbound_route`].
pub async fn set_outbound_fallback(
    db: &Database,
    name: &str,
    fallback: &TrunkGroup,
) -> Result<bool, TelephonyError> {
    check_group(db, fallback, "«altrimenti»").await?;
    let fallback = mongodb::bson::to_bson(fallback).map_err(|error| {
        TelephonyError::InvalidValue(format!("gruppo non serializzabile: {error}"))
    })?;
    let result = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "fallback": fallback }, "$unset": { "trunk": "" } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Riordina le regole della rotta in uscita: `rules` deve contenere
/// esattamente le regole salvate in un altro ordine, altrimenti
/// `InvalidValue` ([`NOT_A_PERMUTATION`]); se cambiano nel frattempo,
/// `Modified`. `false` se la rotta non esiste.
pub async fn reorder_outbound_rules(
    db: &Database,
    name: &str,
    rules: &[OutboundRule],
) -> Result<bool, TelephonyError> {
    let Some(route) = find_outbound_route(db, name).await? else {
        return Ok(false);
    };
    write_reorder(
        db,
        OUTBOUND_ROUTES_COLLECTION,
        name,
        &route.rules,
        rules,
        std::future::ready(()),
    )
    .await?;
    Ok(true)
}

/// Verso dello spostamento di una rotta in uscita nell'ordine di
/// valutazione: `Up` verso le priorità più basse (valutata prima), `Down`
/// verso le più alte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

/// Scambia la priorità della rotta `name` con quella della rotta adiacente
/// nel verso indicato. Già in cima (o in fondo) → nessuna modifica.
/// `NotFound` se la rotta non esiste.
///
/// L'indice unico su `priority` impedisce lo scambio diretto: la rotta passa
/// prima per una priorità temporanea libera (dopo la più alta usata), poi
/// la vicina prende la sua priorità e infine lei quella della vicina (tre
/// aggiornamenti, nessuna violazione dell'indice). Se il secondo o il terzo
/// aggiornamento fallisce, le due rotte tornano alle loro priorità e
/// l'errore va al chiamante.
///
/// Come per gli altri controlli di questo modulo le scritture non sono
/// atomiche: con scritture concorrenti (una rotta creata sulla priorità
/// appena liberata, una cancellata nel frattempo) il ripristino può non
/// riuscire. Allora l'ordine NON è più quello di prima: la rotta resta sulla
/// priorità temporanea, valutata dopo tutte le altre, e il caso finisce nel
/// log come errore. Due rotte con la stessa priorità non ci sono mai.
pub async fn move_outbound_route(
    db: &Database,
    name: &str,
    direction: MoveDirection,
) -> Result<(), TelephonyError> {
    let routes = list_outbound_routes(db).await?;
    let not_found = || TelephonyError::NotFound(format!("la rotta '{name}' non esiste"));
    let index = routes
        .iter()
        .position(|route| route.name == name)
        .ok_or_else(not_found)?;
    let neighbour_index = match direction {
        MoveDirection::Up => index.checked_sub(1),
        MoveDirection::Down => index.checked_add(1),
    };
    let (Some(route), Some(neighbour)) = (
        routes.get(index),
        neighbour_index.and_then(|neighbour| routes.get(neighbour)),
    ) else {
        return Ok(());
    };
    let used: Vec<u32> = routes.iter().map(|route| route.priority).collect();
    let temporary = temporary_priority(&used)
        .ok_or_else(|| TelephonyError::Conflict("nessuna priorità libera".to_string()))?;

    swap_outbound_priorities(
        db,
        (&route.name, route.priority),
        (&neighbour.name, neighbour.priority),
        temporary,
        std::future::ready(()),
    )
    .await
}

/// Priorità temporanea per lo scambio: dopo la più alta usata, così una
/// rotta rimasta lì per un errore è valutata per ultima e non prende le
/// chiamate delle altre; solo se la più alta è `u32::MAX`, la più piccola
/// libera.
fn temporary_priority(used: &[u32]) -> Option<u32> {
    match used.iter().max() {
        None => Some(0),
        Some(&max) => max.checked_add(1).or_else(|| {
            let used: std::collections::HashSet<u32> = used.iter().copied().collect();
            (0..=u32::MAX).find(|priority| !used.contains(priority))
        }),
    }
}

/// Scambio delle priorità di `route` e `neighbour` (nome, priorità attuale)
/// passando per `temporary`, libera. `between` è atteso prima dell'ultima
/// scrittura: in produzione non fa nulla, nei test simula una scrittura
/// concorrente.
async fn swap_outbound_priorities(
    db: &Database,
    route: (&str, u32),
    neighbour: (&str, u32),
    temporary: u32,
    between: impl std::future::Future<Output = ()>,
) -> Result<(), TelephonyError> {
    let (route_name, route_priority) = route;
    let (neighbour_name, neighbour_priority) = neighbour;
    set_outbound_priority(db, route_name, temporary).await?;
    if let Err(error) = set_outbound_priority(db, neighbour_name, route_priority).await {
        if let Err(restore) = set_outbound_priority(db, route_name, route_priority).await {
            tracing::error!(
                "rotta '{route_name}' rimasta sulla priorità temporanea {temporary}: {restore}"
            );
        }
        return Err(error);
    }
    between.await;
    if let Err(error) = set_outbound_priority(db, route_name, neighbour_priority).await {
        // La vicina torna sulla sua priorità (liberando quella della rotta),
        // poi la rotta sulla sua.
        let restored = match set_outbound_priority(db, neighbour_name, neighbour_priority).await {
            Ok(()) => set_outbound_priority(db, route_name, route_priority).await,
            Err(restore) => Err(restore),
        };
        if let Err(restore) = restored {
            tracing::error!(
                "riordino di '{route_name}' e '{neighbour_name}' non ripristinato \
                 ('{route_name}' sulla priorità temporanea {temporary}): {restore}"
            );
        }
        return Err(error);
    }
    Ok(())
}

async fn set_outbound_priority(
    db: &Database,
    name: &str,
    priority: u32,
) -> Result<(), TelephonyError> {
    let result = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "priority": i64::from(priority) } },
        )
        .await
        .map_err(map_duplicate)?;
    if result.matched_count == 0 {
        return Err(TelephonyError::NotFound(format!(
            "la rotta '{name}' non esiste"
        )));
    }
    Ok(())
}

pub async fn delete_outbound_route(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Crea la rotta in entrata senza classe per le uscite esterne: una
/// destinazione `external` è rifiutata con `ExternalClassRequired`.
pub async fn create_inbound_route(
    db: &Database,
    name: &str,
    trunk: &str,
    did: &str,
    destination: &Destination,
) -> Result<InboundRoute, TelephonyError> {
    create_inbound_route_with_class(db, name, trunk, did, destination, None).await
}

/// Come [`create_inbound_route`], con la classe per le uscite esterne.
pub async fn create_inbound_route_with_class(
    db: &Database,
    name: &str,
    trunk: &str,
    did: &str,
    destination: &Destination,
    external_class: Option<&str>,
) -> Result<InboundRoute, TelephonyError> {
    validate_name(name)?;
    check_inbound(db, trunk, did, destination, &[], external_class).await?;
    let route = InboundRoute {
        name: name.to_string(),
        trunk: trunk.to_string(),
        did: did.to_string(),
        destination: destination.clone(),
        rules: Vec::new(),
        external_class: external_class.map(str::to_string),
        record: RecordOption::default(),
        created_at: DateTime::now(),
    };
    db.collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .insert_one(route.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(route)
}

pub async fn find_inbound_route(
    db: &Database,
    name: &str,
) -> Result<Option<InboundRoute>, TelephonyError> {
    Ok(db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Rotte in entrata ordinate per trunk e DID.
pub async fn list_inbound_routes(db: &Database) -> Result<Vec<InboundRoute>, TelephonyError> {
    let mut cursor = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "trunk": 1, "did": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(route) = cursor.try_next().await? {
        result.push(route);
    }
    Ok(result)
}

fn destination_to_bson(destination: &Destination) -> Result<mongodb::bson::Bson, TelephonyError> {
    mongodb::bson::to_bson(destination).map_err(|error| {
        TelephonyError::InvalidValue(format!("destinazione non serializzabile: {error}"))
    })
}

/// `false` se la rotta non esiste. `(trunk, did)` già usati da un'altra
/// rotta → `AlreadyExists`. Regole e classe per le uscite esterne non
/// cambiano e valgono nei controlli.
pub async fn update_inbound_route(
    db: &Database,
    name: &str,
    trunk: &str,
    did: &str,
    destination: &Destination,
) -> Result<bool, TelephonyError> {
    validate_did(did)?;
    validate_destination(destination)?;
    let Some(current) = find_inbound_route(db, name).await? else {
        return Ok(false);
    };
    check_inbound(
        db,
        trunk,
        did,
        destination,
        &current.rules,
        current.external_class.as_deref(),
    )
    .await?;
    let result = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "trunk": trunk,
                "did": did,
                "destination": destination_to_bson(destination)?,
            } },
        )
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Come [`update_inbound_route`], con la classe per le uscite esterne nella
/// stessa scrittura: tutto è controllato insieme (destinazione, regole e
/// classe nuova) e, se qualcosa è rifiutato, la rotta non cambia. `None`
/// toglie la classe.
pub async fn update_inbound_route_with_class(
    db: &Database,
    name: &str,
    trunk: &str,
    did: &str,
    destination: &Destination,
    external_class: Option<&str>,
) -> Result<bool, TelephonyError> {
    validate_did(did)?;
    validate_destination(destination)?;
    let Some(current) = find_inbound_route(db, name).await? else {
        return Ok(false);
    };
    check_inbound(db, trunk, did, destination, &current.rules, external_class).await?;
    let mut set = doc! {
        "trunk": trunk,
        "did": did,
        "destination": destination_to_bson(destination)?,
    };
    let update = match external_class {
        Some(class) => {
            set.insert("external_class", class);
            doc! { "$set": set }
        }
        None => doc! { "$set": set, "$unset": { "external_class": "" } },
    };
    let result = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .update_one(doc! { "_id": name }, update)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Imposta (o toglie, con `None`) la classe per le uscite esterne della
/// rotta in entrata. Toglierla quando una destinazione è `external` è
/// `ExternalClassRequired`; una classe inesistente è `NotFound`. `false` se
/// la rotta non esiste.
pub async fn set_inbound_external_class(
    db: &Database,
    name: &str,
    external_class: Option<&str>,
) -> Result<bool, TelephonyError> {
    let Some(route) = find_inbound_route(db, name).await? else {
        return Ok(false);
    };
    let external = route
        .destinations()
        .any(|destination| destination.kind == DestinationKind::External);
    crate::class_of_service::check_external_class(db, external_class, external).await?;
    // Senza classe il campo sparisce, come nei documenti del pezzo 2.
    let update = match external_class {
        Some(class) => doc! { "$set": { "external_class": class } },
        None => doc! { "$unset": { "external_class": "" } },
    };
    let result = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .update_one(doc! { "_id": name }, update)
        .await?;
    Ok(result.matched_count > 0)
}

/// Cambia l'opzione «Registra» della rotta in entrata. `false` se non esiste.
pub async fn set_inbound_record(
    db: &Database,
    name: &str,
    record: &RecordOption,
) -> Result<bool, TelephonyError> {
    set_record(db, INBOUND_ROUTES_COLLECTION, name, record).await
}

/// Cambia l'opzione «Registra» della rotta in uscita. `false` se non esiste.
pub async fn set_outbound_record(
    db: &Database,
    name: &str,
    record: &RecordOption,
) -> Result<bool, TelephonyError> {
    set_record(db, OUTBOUND_ROUTES_COLLECTION, name, record).await
}

async fn set_record(
    db: &Database,
    collection: &str,
    name: &str,
    record: &RecordOption,
) -> Result<bool, TelephonyError> {
    let value =
        mongodb::bson::to_bson(record).map_err(|e| TelephonyError::InvalidValue(e.to_string()))?;
    let result = db
        .collection::<mongodb::bson::Document>(collection)
        .update_one(doc! { "_id": name }, doc! { "$set": { "record": value } })
        .await?;
    Ok(result.matched_count > 0)
}

/// Sostituisce le regole della rotta in entrata (l'ultima scrittura vince).
/// Ogni orario e ogni destinazione devono esistere, con la classe per le
/// uscite esterne della rotta; la destinazione «altrimenti» non cambia.
/// `false` se la rotta non esiste.
pub async fn set_inbound_rules(
    db: &Database,
    name: &str,
    rules: &[InboundRule],
) -> Result<bool, TelephonyError> {
    check_rule_count(rules.len())?;
    for rule in rules {
        validate_identifier(&rule.schedule)?;
        validate_destination(&rule.destination)?;
    }
    let Some(route) = find_inbound_route(db, name).await? else {
        return Ok(false);
    };
    check_inbound_rules(
        db,
        &route.destination,
        rules,
        route.external_class.as_deref(),
    )
    .await?;
    let result = db
        .collection::<Document>(INBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "rules": rules_to_bson(rules)? } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Riordina le regole della rotta in entrata, come
/// [`reorder_outbound_rules`].
pub async fn reorder_inbound_rules(
    db: &Database,
    name: &str,
    rules: &[InboundRule],
) -> Result<bool, TelephonyError> {
    let Some(route) = find_inbound_route(db, name).await? else {
        return Ok(false);
    };
    write_reorder(
        db,
        INBOUND_ROUTES_COLLECTION,
        name,
        &route.rules,
        rules,
        std::future::ready(()),
    )
    .await?;
    Ok(true)
}

pub async fn delete_inbound_route(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Filtro delle rotte in uscita che usano il trunk: nel gruppo
/// «altrimenti», in quello di una regola o, nei documenti della Fase 1 non
/// migrati, come trunk unico.
fn outbound_trunk_filter(trunk: &str) -> Document {
    doc! { "$or": [
        { "fallback.trunks": trunk },
        { "rules.group.trunks": trunk },
        { "trunk": trunk },
    ] }
}

/// Filtro delle rotte in entrata con l'elemento come destinazione
/// «altrimenti» o di una regola.
fn destination_filter(kind: DestinationKind, number: &str) -> Document {
    doc! { "$or": [
        { "destination.kind": kind.as_storage_str(), "destination.number": number },
        { "rules": { "$elemMatch": {
            "destination.kind": kind.as_storage_str(),
            "destination.number": number,
        } } },
    ] }
}

/// Vero se una rotta in uscita o in entrata usa il trunk.
pub(crate) async fn trunk_in_use(db: &Database, trunk: &str) -> Result<bool, TelephonyError> {
    let outbound = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .count_documents(outbound_trunk_filter(trunk))
        .limit(1)
        .await?;
    if outbound > 0 {
        return Ok(true);
    }
    let inbound = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .count_documents(doc! { "trunk": trunk })
        .limit(1)
        .await?;
    Ok(inbound > 0)
}

/// Vero se una rotta in entrata ha come destinazione l'interno o la coda
/// («altrimenti» o di una regola).
pub(crate) async fn destination_in_use(
    db: &Database,
    kind: DestinationKind,
    number: &str,
) -> Result<bool, TelephonyError> {
    let count = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .count_documents(destination_filter(kind, number))
        .limit(1)
        .await?;
    Ok(count > 0)
}

/// Nomi (ordinati, senza ripetizioni) delle rotte in uscita e in entrata
/// che usano il trunk: sono quelle che ne bloccano la cancellazione.
pub async fn routes_using_trunk(db: &Database, trunk: &str) -> Result<Vec<String>, TelephonyError> {
    let mut names = Vec::new();
    let mut outbound = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find(outbound_trunk_filter(trunk))
        .await?;
    while let Some(route) = outbound.try_next().await? {
        names.push(route.name);
    }
    let mut inbound = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(doc! { "trunk": trunk })
        .await?;
    while let Some(route) = inbound.try_next().await? {
        names.push(route.name);
    }
    names.sort();
    names.dedup();
    Ok(names)
}

/// Nomi (ordinati, senza ripetizioni) delle rotte in uscita e in entrata
/// con una regola che cita l'orario.
pub async fn routes_using_schedule(
    db: &Database,
    schedule: &str,
) -> Result<Vec<String>, TelephonyError> {
    let mut names = Vec::new();
    let mut outbound = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find(doc! { "rules.conditions.schedule": schedule })
        .await?;
    while let Some(route) = outbound.try_next().await? {
        names.push(route.name);
    }
    let mut inbound = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(doc! { "rules.schedule": schedule })
        .await?;
    while let Some(route) = inbound.try_next().await? {
        names.push(route.name);
    }
    names.sort();
    names.dedup();
    Ok(names)
}

/// Nomi (ordinati) delle rotte in entrata che hanno come destinazione
/// («altrimenti» o di una regola) l'interno o la coda: sono quelle che ne bloccano la cancellazione.
pub async fn routes_with_destination(
    db: &Database,
    kind: DestinationKind,
    number: &str,
) -> Result<Vec<String>, TelephonyError> {
    let mut cursor = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(destination_filter(kind, number))
        .sort(doc! { "_id": 1 })
        .await?;
    let mut names = Vec::new();
    while let Some(route) = cursor.try_next().await? {
        names.push(route.name);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_priority_follows_the_highest_used() {
        assert_eq!(temporary_priority(&[]), Some(0));
        assert_eq!(temporary_priority(&[0, 1, 7, 30]), Some(31));
        assert_eq!(temporary_priority(&[u32::MAX, 0, 1]), Some(2));
    }

    async fn swap_fixture() -> (yggdrasil_testkit::MongoLease, Database) {
        let container = yggdrasil_testkit::mongo().await;
        let mongo = yggdrasil_db::MongoContext::connect(container.uri())
            .await
            .unwrap();
        let db = mongo.tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
        yggdrasil_db::apply_pending(&db, &crate::TELEPHONY_MIGRATIONS)
            .await
            .unwrap();
        crate::trunk::create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
            .await
            .unwrap();
        for (name, priority) in [("a", 10), ("b", 20), ("c", 30)] {
            create_outbound_route(
                &db,
                name,
                priority,
                "_0X.",
                0,
                "",
                &TrunkGroup::single("prov"),
                None,
            )
            .await
            .unwrap();
        }
        (container, db)
    }

    async fn priorities(db: &Database) -> Vec<(String, u32)> {
        list_outbound_routes(db)
            .await
            .unwrap()
            .into_iter()
            .map(|route| (route.name, route.priority))
            .collect()
    }

    /// Le regole cambiano fra la lettura e la scrittura del riordino: la
    /// scrittura condizionata non vale, restano le regole dell'altra
    /// scrittura (mai un misto) ed è `Modified`.
    #[tokio::test]
    async fn reorder_after_a_concurrent_change_is_modified() {
        let (_container, db) = swap_fixture().await;
        crate::schedule::create_schedule(
            &db,
            "ufficio",
            None,
            &[crate::schedule::ScheduleRule::default()],
        )
        .await
        .unwrap();
        let rule = |prefix: &str| OutboundRule {
            conditions: OutboundConditions {
                prefixes: vec![prefix.to_string()],
                ..OutboundConditions::default()
            },
            group: TrunkGroup::single("prov"),
        };
        let (x, y, z) = (rule("1"), rule("2"), rule("3"));
        assert!(
            set_outbound_rules(&db, "a", &[x.clone(), y.clone()])
                .await
                .unwrap()
        );
        let current = find_outbound_route(&db, "a").await.unwrap().unwrap().rules;

        let concurrent = async {
            assert!(
                set_outbound_rules(&db, "a", std::slice::from_ref(&z))
                    .await
                    .unwrap()
            );
        };
        let result = write_reorder(
            &db,
            OUTBOUND_ROUTES_COLLECTION,
            "a",
            &current,
            &[y.clone(), x.clone()],
            concurrent,
        )
        .await;

        assert!(
            matches!(result, Err(TelephonyError::Modified)),
            "{result:?}"
        );
        assert_eq!(
            find_outbound_route(&db, "a").await.unwrap().unwrap().rules,
            [z]
        );
    }

    /// L'ultima scrittura fallisce perché la priorità di destinazione è
    /// stata occupata da un'altra rotta dopo la lettura: il ripristino della
    /// vicina non può riuscire, l'errore torna al chiamante.
    #[tokio::test]
    async fn failed_last_swap_write_on_occupied_priority_returns_the_error() {
        let (_container, db) = swap_fixture().await;

        // Fra la seconda e la terza scrittura un'altra richiesta crea una
        // rotta sulla priorità 20, appena liberata da `b`.
        let concurrent = async {
            create_outbound_route(
                &db,
                "d",
                20,
                "_0X.",
                0,
                "",
                &TrunkGroup::single("prov"),
                None,
            )
            .await
            .unwrap();
        };
        let result = swap_outbound_priorities(&db, ("a", 10), ("b", 20), 31, concurrent).await;

        assert!(
            matches!(result, Err(TelephonyError::AlreadyExists)),
            "{result:?}"
        );
        let priorities = priorities(&db).await;
        // `d` tiene la 20: `b` non può tornarci e `a` non può tornare sulla
        // 10 (ora di `b`). `a` resta sulla temporanea, dopo tutte le altre
        // (mai prima: non deve prendere le chiamate di altre rotte).
        assert_eq!(
            priorities,
            [
                ("b".to_string(), 10),
                ("d".to_string(), 20),
                ("c".to_string(), 30),
                ("a".to_string(), 31)
            ]
        );
    }

    /// L'ultima scrittura fallisce perché la rotta è stata cancellata nel
    /// frattempo: la vicina torna sulla sua priorità.
    #[tokio::test]
    async fn failed_last_swap_write_restores_the_neighbour() {
        let (_container, db) = swap_fixture().await;

        let concurrent = async {
            assert!(delete_outbound_route(&db, "a").await.unwrap());
        };
        let result = swap_outbound_priorities(&db, ("a", 10), ("b", 20), 31, concurrent).await;

        assert!(
            matches!(result, Err(TelephonyError::NotFound(_))),
            "{result:?}"
        );
        assert_eq!(
            priorities(&db).await,
            [("b".to_string(), 20), ("c".to_string(), 30)]
        );
    }
}
