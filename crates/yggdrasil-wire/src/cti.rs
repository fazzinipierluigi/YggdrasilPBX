//! Web CTI: l'altra parte di una chiamata e la consultazione, come le
//! mandano il servizio e il pannello.

use serde::{Deserialize, Serialize};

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
