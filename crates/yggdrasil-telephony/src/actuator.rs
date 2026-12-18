//! Attuatori: interni che eseguono una sequenza di passi (spec
//! `2026-12-17-phase5-engine-actuators-design.md`, §13-§16). Il documento
//! della collezione `actuators` del tenant, i controlli prima della
//! scrittura (P3: struttura dei passi di heimdall, audio, destinazioni,
//! classe esterna, interni ammessi, numero libero, limite, giri) e il CRUD.
//!
//! Il numero sta nello spazio dei numeri interni
//! ([`crate::references::number_taken`]) e non cambia dopo la creazione (le
//! destinazioni lo citano). I passi non validi escono tutti insieme in
//! [`TelephonyError::InvalidSteps`], una riga per errore col percorso
//! (`steps.2.then.0.destination`).

use crate::error::TelephonyError;
use crate::references::{CallStep, Ref, StepKind, check_call_graph, ensure_number_free};
use crate::route::{Destination, DestinationKind, ensure_destination_exists, validate_destination};
use crate::validation::{validate_identifier, validate_name};
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{collect_sorted, is_duplicate_key_error};
use yggdrasil_heimdall::compile::{Mode, compile};
use yggdrasil_heimdall::error::StepIssue;
use yggdrasil_heimdall::limits::{MAX_ACTUATORS_PER_TENANT, TOTAL_S};
use yggdrasil_wire::flow::{Step, walk_steps};

pub use yggdrasil_wire::actuators::ActuatorLimits;

pub const ACTUATORS_COLLECTION: &str = "actuators";

/// Lunghezza massima del nome e della descrizione, in caratteri.
const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 500;

fn actuators(db: &Database) -> mongodb::Collection<Actuator> {
    db.collection::<Actuator>(ACTUATORS_COLLECTION)
}

/// L'attuatore con `_id` uguale a `id`, se c'è.
pub async fn find_actuator(
    db: &Database,
    id: &ObjectId,
) -> Result<Option<Actuator>, TelephonyError> {
    Ok(actuators(db).find_one(doc! { "_id": id }).await?)
}

/// L'attuatore di numero `number`, se c'è.
pub async fn find_actuator_by_number(
    db: &Database,
    number: &str,
) -> Result<Option<Actuator>, TelephonyError> {
    Ok(actuators(db).find_one(doc! { "number": number }).await?)
}

/// Attuatori per numero.
pub async fn list_actuators(db: &Database) -> Result<Vec<Actuator>, TelephonyError> {
    Ok(collect_sorted(&actuators(db), doc! {}, doc! { "number": 1 }).await?)
}

/// Quanti attuatori ha il tenant.
pub async fn count_actuators(db: &Database) -> Result<u64, TelephonyError> {
    Ok(actuators(db).count_documents(doc! {}).await?)
}

/// Un attuatore. `number` non si modifica; `name_lower` serve all'unicità
/// del nome senza distinzione di maiuscole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actuator {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub number: String,
    pub name: String,
    pub name_lower: String,
    #[serde(default)]
    pub description: String,
    pub enabled: bool,
    /// Vuota = ogni interno; vale solo per la chiamata diretta al numero.
    #[serde(default)]
    pub allowed_extensions: Vec<String>,
    /// Obbligatoria se un `goto` porta a `external`.
    #[serde(default)]
    pub external_class: Option<String>,
    /// Audio di `err`; `None` = `ss-noservice`.
    #[serde(default)]
    pub error_sound: Option<String>,
    pub limits: ActuatorLimits,
    pub steps: Vec<Step>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// Destinazione di ogni `goto` e di ogni passo `script` (le sue
/// `destinations`), rami e `on_error` compresi, in ordine di visita: tutte
/// hanno un exten `g…` e sono passi automatici del grafo (spec degli
/// script, §14.2).
pub(crate) fn flow_destinations(steps: &[Step]) -> Vec<&Destination> {
    let mut found = Vec::new();
    walk_steps(steps, &mut |_, step| match step {
        Step::Goto(goto) => found.push(&goto.destination),
        Step::Script(script) => {
            found.extend(script.destinations.iter().map(|choice| &choice.destination))
        }
        _ => {}
    });
    found
}

/// Gli script citati dai passi `script` (`on_error` compresi), come
/// [`Ref::Script`]; un identificatore non valido non cita nulla (la
/// scrittura lo rifiuta, vedi [`step_issues`]).
pub(crate) fn flow_scripts(steps: &[Step]) -> Vec<Ref> {
    let mut found = Vec::new();
    walk_steps(steps, &mut |_, step| {
        if let Step::Script(script) = step
            && let Ok(id) = ObjectId::parse_str(&script.script_id)
        {
            found.push(Ref::Script(id));
        }
    });
    found
}

impl Actuator {
    /// Destinazione di ogni `goto` e di ogni passo `script`, rami compresi,
    /// in ordine di visita ([`flow_destinations`]).
    pub fn destinations(&self) -> Vec<&Destination> {
        flow_destinations(&self.steps)
    }

    /// Audio citati dai passi (`play`, `read_digits.prompt`) e da `err`.
    pub fn sounds(&self) -> Vec<&str> {
        let mut found = Vec::new();
        walk_steps(&self.steps, &mut |_, step| match step {
            Step::Play(play) => found.push(play.sound.as_str()),
            Step::ReadDigits(digits) => found.extend(digits.prompt.as_deref()),
            _ => {}
        });
        found.extend(self.error_sound.as_deref());
        found
    }

    /// Passi verso le destinazioni: tutti automatici, in qualunque ramo
    /// (Ruling 26).
    pub fn steps(&self) -> impl Iterator<Item = CallStep<'_>> {
        self.destinations()
            .into_iter()
            .map(|destination| (StepKind::Automatic, destination))
    }

    /// Elementi citati che ne bloccano la cancellazione: audio,
    /// destinazioni dei `goto` e degli script, classe esterna e script. Gli
    /// interni ammessi no: si cancellano come i membri di un ring group.
    pub fn references(&self) -> Vec<Ref> {
        self.sounds()
            .into_iter()
            .map(|name| Ref::Sound(name.to_string()))
            .chain(
                self.destinations()
                    .into_iter()
                    .filter_map(crate::references::target_of),
            )
            .chain(self.external_class.iter().cloned().map(Ref::Class))
            .chain(flow_scripts(&self.steps))
            .collect()
    }
}

pub(crate) fn issue(path: impl Into<String>, message: impl Into<String>) -> StepIssue {
    StepIssue {
        path: path.into(),
        message: message.into(),
    }
}

/// Il testo di un errore di formato o di esistenza di una voce, o l'errore
/// stesso se non è di questo tipo (database).
pub(crate) fn text_of(error: TelephonyError) -> Result<String, TelephonyError> {
    match error {
        TelephonyError::NotFound(message)
        | TelephonyError::InvalidValue(message)
        | TelephonyError::InvalidIdentifier(message) => Ok(message),
        other => Err(other),
    }
}

/// Le righe dei passi: struttura (heimdall, in `mode`), script citati,
/// audio e destinazioni dei `goto` e degli script (formato ed esistenza),
/// ognuna col percorso del campo. Uno `script_id` vuoto lo segnala già
/// heimdall. Una
/// destinazione verso `own` (l'elemento che si scrive, magari non ancora
/// salvato) non si cerca: è un giro, che il controllo dei giri rifiuta.
pub(crate) async fn step_issues(
    db: &Database,
    steps: &[Step],
    mode: Mode,
    own: Option<&Ref>,
) -> Result<Vec<StepIssue>, TelephonyError> {
    let mut issues = match compile(steps, mode) {
        Ok(_) => Vec::new(),
        Err(issues) => issues,
    };
    let mut scripts: Vec<(String, &str)> = Vec::new();
    let mut sounds: Vec<(String, &str)> = Vec::new();
    let mut destinations: Vec<(String, &Destination)> = Vec::new();
    walk_steps(steps, &mut |path, step| match step {
        Step::Play(play) => sounds.push((format!("steps.{path}.sound"), play.sound.as_str())),
        Step::ReadDigits(digits) => {
            if let Some(prompt) = &digits.prompt {
                sounds.push((format!("steps.{path}.prompt"), prompt.as_str()));
            }
        }
        Step::Goto(goto) => {
            destinations.push((format!("steps.{path}.destination"), &goto.destination));
        }
        Step::Script(script) => {
            scripts.push((format!("steps.{path}.script_id"), script.script_id.as_str()));
            for (index, choice) in script.destinations.iter().enumerate() {
                destinations.push((
                    format!("steps.{path}.destinations.{index}.destination"),
                    &choice.destination,
                ));
            }
        }
        _ => {}
    });
    for (path, id) in scripts {
        if id.trim().is_empty() {
            continue;
        }
        let Ok(oid) = ObjectId::parse_str(id) else {
            issues.push(issue(path, "identificatore dello script non valido"));
            continue;
        };
        let found = yggdrasil_heimdall::scripts::find_script(db, &oid)
            .await
            .map_err(|error| match error {
                yggdrasil_db::DbError::Connection(error) => TelephonyError::Db(error),
                other => TelephonyError::Migration(other),
            })?;
        if found.is_none() {
            issues.push(issue(path, format!("lo script '{oid}' non esiste")));
        }
    }
    for (path, name) in sounds {
        if let Err(error) = validate_identifier(name) {
            issues.push(issue(path, text_of(error)?));
            continue;
        }
        if crate::sound::find_sound(db, name).await?.is_none() {
            issues.push(issue(path, format!("l'audio '{name}' non esiste")));
        }
    }
    for (path, destination) in destinations {
        let checked = match validate_destination(destination) {
            Ok(())
                if own.is_some() && crate::references::target_of(destination).as_ref() == own =>
            {
                Ok(())
            }
            Ok(()) => ensure_destination_exists(db, destination).await,
            Err(error) => Err(error),
        };
        if let Err(error) = checked {
            issues.push(issue(path, text_of(error)?));
        }
    }
    // Una riga ripetuta (heimdall e telephony dicono la stessa cosa) resta
    // una sola, nell'ordine di arrivo.
    let mut seen = std::collections::HashSet::new();
    issues.retain(|row| seen.insert((row.path.clone(), row.message.clone())));
    Ok(issues)
}

/// Formati, poi passi, classe esterna, interni ammessi, numero, giri e
/// riferimenti. `create`: limite degli attuatori del tenant. Pubblica perché
/// il server unisce le righe dei passi a quelle dei segreti (P3) senza
/// scrivere.
pub async fn check_actuator(
    db: &Database,
    actuator: &Actuator,
    create: bool,
) -> Result<(), TelephonyError> {
    validate_name(&actuator.number)?;
    if actuator.name.trim().is_empty()
        || actuator.name.chars().count() > MAX_NAME_CHARS
        || actuator.name.chars().any(char::is_control)
    {
        return Err(TelephonyError::InvalidValue(format!(
            "nome dell'attuatore: da 1 a {MAX_NAME_CHARS} caratteri, senza caratteri di controllo"
        )));
    }
    if actuator.description.chars().count() > MAX_DESCRIPTION_CHARS
        || actuator
            .description
            .chars()
            .any(|c| c.is_control() && c != '\n')
    {
        return Err(TelephonyError::InvalidValue(format!(
            "descrizione dell'attuatore: al massimo {MAX_DESCRIPTION_CHARS} caratteri"
        )));
    }
    if !TOTAL_S.contains(&actuator.limits.total_s) {
        return Err(TelephonyError::InvalidValue(format!(
            "tempo complessivo di {} secondi: da {} a {}",
            actuator.limits.total_s,
            TOTAL_S.start(),
            TOTAL_S.end()
        )));
    }
    for (index, number) in actuator.allowed_extensions.iter().enumerate() {
        validate_identifier(number)?;
        if actuator.allowed_extensions[..index].contains(number) {
            return Err(TelephonyError::InvalidValue(
                "un interno è ripetuto fra quelli ammessi".to_string(),
            ));
        }
    }
    if let Some(sound) = &actuator.error_sound {
        validate_identifier(sound)?;
    }

    let own = Ref::Actuator(actuator.number.clone());
    let mut issues = step_issues(db, &actuator.steps, Mode::Actuator, None).await?;
    if let Some(sound) = &actuator.error_sound
        && crate::sound::find_sound(db, sound).await?.is_none()
    {
        issues.push(issue(
            "error_sound",
            format!("l'audio '{sound}' non esiste"),
        ));
    }
    if !issues.is_empty() {
        return Err(TelephonyError::InvalidSteps(issues));
    }

    let external = actuator
        .destinations()
        .into_iter()
        .any(|destination| destination.kind == DestinationKind::External);
    crate::class_of_service::check_external_class(db, actuator.external_class.as_deref(), external)
        .await?;
    for number in &actuator.allowed_extensions {
        if crate::extension::find_extension(db, number)
            .await?
            .is_none()
        {
            return Err(TelephonyError::NotFound(format!(
                "l'interno '{number}' non esiste"
            )));
        }
    }
    ensure_number_free(db, &actuator.number, &own).await?;
    if create && count_actuators(db).await? >= MAX_ACTUATORS_PER_TENANT as u64 {
        return Err(TelephonyError::LimitReached(
            MAX_ACTUATORS_PER_TENANT as u32,
        ));
    }
    let steps: Vec<CallStep<'_>> = actuator.steps().collect();
    check_call_graph(db, own.clone(), &steps).await?;
    crate::conference::check_exposure_of(db, &own, actuator.references()).await
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea l'attuatore (`id`, `name_lower` e le date sono quelli del momento).
/// `AlreadyExists` se il numero è di un altro elemento o il nome c'è già;
/// `InvalidSteps` con una riga per ogni passo non valido; `NotFound`,
/// `ExternalClassRequired`, `Cycle`.
pub async fn create_actuator(
    db: &Database,
    actuator: &Actuator,
) -> Result<ObjectId, TelephonyError> {
    check_actuator(db, actuator, true).await?;
    let now = DateTime::now();
    let stored = Actuator {
        id: ObjectId::new(),
        name_lower: actuator.name.to_lowercase(),
        created_at: now,
        updated_at: now,
        ..actuator.clone()
    };
    actuators(db)
        .insert_one(&stored)
        .await
        .map_err(map_duplicate)?;
    Ok(stored.id)
}

/// Sostituisce tutti i campi dell'attuatore `actuator.id` tranne `number` e
/// `created_at`, con i controlli di [`create_actuator`]. `false` se non
/// esiste. Un `number` diverso da quello salvato è un errore.
pub async fn update_actuator(db: &Database, actuator: &Actuator) -> Result<bool, TelephonyError> {
    let Some(current) = find_actuator(db, &actuator.id).await? else {
        return Ok(false);
    };
    if current.number != actuator.number {
        return Err(TelephonyError::InvalidValue(
            "il numero dell'attuatore non si modifica".to_string(),
        ));
    }
    check_actuator(db, actuator, false).await?;
    let replacement = Actuator {
        name_lower: actuator.name.to_lowercase(),
        created_at: current.created_at,
        updated_at: DateTime::now(),
        ..actuator.clone()
    };
    let result = actuators(db)
        .replace_one(doc! { "_id": &actuator.id }, &replacement)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella l'attuatore. `InUse` con chi lo cita (rotte in entrata, IVR,
/// ring group, code…); `false` se non esiste.
pub async fn delete_actuator(db: &Database, id: &ObjectId) -> Result<bool, TelephonyError> {
    let Some(current) = find_actuator(db, id).await? else {
        return Ok(false);
    };
    let users = crate::references::uses(db, &Ref::Actuator(current.number.clone())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = actuators(db).delete_one(doc! { "_id": id }).await?;
    Ok(result.deleted_count > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson;
    use yggdrasil_wire::destination::{Destination, DestinationKind};
    use yggdrasil_wire::flow::GotoStep;

    #[test]
    fn actuator_document_roundtrip() {
        let actuator = Actuator {
            id: ObjectId::new(),
            number: "600".into(),
            name: "Cancello".into(),
            name_lower: "cancello".into(),
            description: String::new(),
            enabled: true,
            allowed_extensions: vec!["201".into()],
            external_class: None,
            error_sound: Some("ko".into()),
            limits: ActuatorLimits { total_s: 120 },
            steps: vec![
                Step::Goto(GotoStep {
                    destination: Destination::new(DestinationKind::Extension, "201"),
                }),
                Step::Hangup,
            ],
            created_at: DateTime::from_millis(1_700_000_000_000),
            updated_at: DateTime::from_millis(1_700_000_000_000),
        };
        let document = bson::to_document(&actuator).unwrap();
        let steps = document.get_array("steps").unwrap();
        assert_eq!(
            steps[1].as_document().unwrap().get_str("type"),
            Ok("hangup")
        );
        let back: Actuator = bson::from_document(document).unwrap();
        assert_eq!(back, actuator);
    }
}
