//! CSV della rubrica (spec §14). Contratti del Task 2 (firme); la lettura e
//! la scrittura arrivano nel Task 3.

use super::model::{Contact, ContactFields, ImportMode, RowError};
use mongodb::bson::oid::ObjectId;
use std::collections::HashSet;

/// Riga letta dal file: `line` conta dalla riga 1 del file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRow {
    pub line: usize,
    pub id: Option<ObjectId>,
    pub fields: ContactFields,
}

/// File letto e riconosciuto.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFile {
    pub rows: Vec<ParsedRow>,
    pub warnings: Vec<String>,
}

/// File rifiutato per intero (dimensione, codifica, intestazione).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReject {
    pub message: String,
}

/// Che cosa scriverebbe un'importazione.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportPlan {
    pub create: Vec<ContactFields>,
    pub update: Vec<(ObjectId, ContactFields)>,
    pub delete: Vec<ObjectId>,
    pub warnings: Vec<String>,
    pub errors: Vec<RowError>,
}

/// Contatti creati, aggiornati e tolti da un'importazione.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
}

/// Riga di intestazione del CSV esportato.
pub fn export_header() -> String {
    String::new()
}

/// Riga di un contatto nel CSV esportato.
pub fn export_row(_contact: &Contact) -> String {
    String::new()
}

/// Legge e riconosce un file CSV.
pub fn parse_import(_bytes: &[u8]) -> Result<ParsedFile, ImportReject> {
    Err(ImportReject {
        message: "importazione non ancora disponibile".to_string(),
    })
}

/// Confronta il file con la rubrica e dice che cosa scrivere.
pub fn plan_import(
    _existing_ids: &HashSet<ObjectId>,
    _count: u64,
    file: ParsedFile,
    _mode: ImportMode,
) -> ImportPlan {
    ImportPlan {
        warnings: file.warnings,
        ..ImportPlan::default()
    }
}
