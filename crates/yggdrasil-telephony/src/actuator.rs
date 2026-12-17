//! Attuatori: interni che eseguono una sequenza di passi (spec
//! `2026-12-17-phase5-engine-actuators-design.md`, §13-§16). Qui il
//! documento della collezione `actuators` del tenant; scrittura, controlli e
//! riferimenti arrivano con il Task 4.

use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde::{Deserialize, Serialize};
use yggdrasil_wire::flow::Step;

pub use yggdrasil_wire::actuators::ActuatorLimits;

pub const ACTUATORS_COLLECTION: &str = "actuators";

/// L'attuatore di numero `number`, se c'è.
pub async fn find_actuator(
    db: &mongodb::Database,
    number: &str,
) -> Result<Option<Actuator>, crate::error::TelephonyError> {
    Ok(db
        .collection::<Actuator>(ACTUATORS_COLLECTION)
        .find_one(mongodb::bson::doc! { "number": number })
        .await?)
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
