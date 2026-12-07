//! CSV della rubrica (spec §14): esportazione, lettura e piano
//! dell'importazione. Funzioni pure, indipendenti dalla collezione.

use super::model::{
    Contact, ContactFields, ContactNumber, FieldError, ImportMode, NumberType, RowError,
};
use super::rules::{
    NUMBER_TYPES, clean_fields, compact_number, fold, number_is_valid, validate_contact,
};
use super::{MAX_CONTACTS, MAX_IMPORT_BYTES, MAX_IMPORT_ROWS, MAX_REPORTED_ERRORS};
use crate::cdr::export::csv_field;
use mongodb::bson::oid::ObjectId;
use std::collections::HashSet;

const SEPARATOR: &str = ";";
const LINE_END: &str = "\r\n";
const BOM: char = '\u{feff}';
const COLUMNS: [&str; 11] = [
    "ID",
    "Nome",
    "Cognome",
    "Azienda",
    "Email",
    "Ufficio",
    "Cellulare",
    "Casa",
    "Fax",
    "Altro",
    "Note",
];

/// Riga letta dal file: `line` conta dalla riga 1 del file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRow {
    pub line: usize,
    pub id: Option<ObjectId>,
    pub fields: ContactFields,
}

/// File letto e riconosciuto. `errors` porta le righe che non si sono
/// potute leggere (ID non valido, troppe colonne).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFile {
    pub rows: Vec<ParsedRow>,
    pub warnings: Vec<String>,
    pub errors: Vec<RowError>,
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
    /// Errori oltre i primi `MAX_REPORTED_ERRORS` elencati.
    pub more: u64,
}

/// Contatti creati, aggiornati e tolti da un'importazione.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
}

/// Riga di intestazione del CSV esportato (con BOM e fine riga).
pub fn export_header() -> String {
    format!("{BOM}{}{LINE_END}", COLUMNS.join(SEPARATOR))
}

/// Riga di un contatto nel CSV esportato (con fine riga).
pub fn export_row(contact: &Contact) -> String {
    let mut cells = vec![
        contact.id.to_hex(),
        contact.first_name.clone(),
        contact.last_name.clone(),
        contact.company.clone(),
        contact.email.clone(),
    ];
    for kind in NUMBER_TYPES {
        let joined = contact
            .numbers
            .iter()
            .filter(|n| n.r#type == kind)
            .map(|n| n.number.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        cells.push(joined);
    }
    cells.push(contact.notes.clone());
    let line = cells
        .iter()
        .map(|cell| csv_field(cell))
        .collect::<Vec<_>>()
        .join(SEPARATOR);
    format!("{line}{LINE_END}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Id,
    FirstName,
    LastName,
    Company,
    Email,
    Number(NumberType),
    Notes,
}

fn column_of(name: &str) -> Option<Column> {
    Some(match fold(name).as_str() {
        "id" => Column::Id,
        "nome" | "first name" => Column::FirstName,
        "cognome" | "last name" => Column::LastName,
        "azienda" | "societa" | "company" => Column::Company,
        "email" | "e-mail" => Column::Email,
        "ufficio" | "telefono" | "lavoro" | "work" => Column::Number(NumberType::Ufficio),
        "cellulare" | "mobile" => Column::Number(NumberType::Cellulare),
        "casa" | "home" => Column::Number(NumberType::Casa),
        "fax" => Column::Number(NumberType::Fax),
        "altro" | "other" => Column::Number(NumberType::Altro),
        "note" | "notes" => Column::Notes,
        _ => return None,
    })
}

fn column_label(column: Column) -> &'static str {
    match column {
        Column::Id => "ID",
        Column::FirstName => "Nome",
        Column::LastName => "Cognome",
        Column::Company => "Azienda",
        Column::Email => "Email",
        Column::Number(NumberType::Ufficio) => "Ufficio",
        Column::Number(NumberType::Cellulare) => "Cellulare",
        Column::Number(NumberType::Casa) => "Casa",
        Column::Number(NumberType::Fax) => "Fax",
        Column::Number(NumberType::Altro) => "Altro",
        Column::Notes => "Note",
    }
}

/// Toglie l'apostrofo davanti a `=`, `+`, `-`, `@`, tabulazione, ritorno a
/// capo (l'inverso dell'esportazione).
fn strip_apostrophe(cell: &str) -> &str {
    match cell.strip_prefix('\'') {
        Some(rest) if rest.starts_with(['=', '+', '-', '@', '\t', '\r']) => rest,
        _ => cell,
    }
}

fn reject(message: &str) -> ImportReject {
    ImportReject {
        message: message.to_string(),
    }
}

/// Separatore: quello che compare più volte nella riga d'intestazione.
fn detect_separator(text: &str) -> u8 {
    let header = text.lines().next().unwrap_or("");
    let count = |c: char| header.matches(c).count();
    let (semicolon, comma, tab) = (count(';'), count(','), count('\t'));
    if semicolon >= comma && semicolon >= tab {
        b';'
    } else if comma >= tab {
        b','
    } else {
        b'\t'
    }
}

/// Legge e riconosce un file CSV.
pub fn parse_import(bytes: &[u8]) -> Result<ParsedFile, ImportReject> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(reject("Il file supera i 5 MiB"));
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut file = ParsedFile::default();
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => {
            file.warnings
                .push("Il file non è UTF-8: letto come Windows-1252".to_string());
            encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned()
        }
    };
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(detect_separator(&text))
        .from_reader(text.as_bytes());
    let mut records = reader.records();
    let header = match records.next() {
        Some(Ok(record)) => record,
        Some(Err(_)) => return Err(reject("Il file non è un CSV leggibile")),
        None => return Err(reject("Il file non contiene contatti")),
    };
    let mut columns: Vec<Option<Column>> = Vec::new();
    let mut known: Vec<Column> = Vec::new();
    for name in header.iter() {
        match column_of(name) {
            Some(column) => {
                if known.contains(&column) {
                    return Err(reject(&format!(
                        "La colonna {} è ripetuta nell'intestazione",
                        column_label(column)
                    )));
                }
                known.push(column);
                columns.push(Some(column));
            }
            None => {
                file.warnings
                    .push(format!("Colonna sconosciuta ignorata: {}", name.trim()));
                columns.push(None);
            }
        }
    }
    if known.is_empty() {
        return Err(reject("L'intestazione non ha colonne riconosciute"));
    }
    let mut data_rows = 0usize;
    // (byte, riga) dell'ultimo record letto; l'intestazione è la riga 1.
    let mut cursor = (0usize, 1usize);
    for record in records {
        let record = record.map_err(|_| reject("Il file non è un CSV leggibile"))?;
        if record.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        data_rows += 1;
        if data_rows > MAX_IMPORT_ROWS {
            return Err(reject(&format!(
                "Il file supera le {MAX_IMPORT_ROWS} righe di contatti"
            )));
        }
        let byte = record.position().map_or(cursor.0, |p| p.byte() as usize);
        // Riga del file: si contano gli a capo, anche quelli dentro le
        // virgolette (il lettore conta male il fine riga CRLF).
        // Con CRLF il lettore dà l'offset del `\n`, non della riga che segue.
        let mut byte = byte.max(cursor.0);
        while text
            .as_bytes()
            .get(byte)
            .is_some_and(|b| matches!(b, b'\r' | b'\n'))
        {
            byte += 1;
        }
        cursor.1 += text.as_bytes()[cursor.0..byte]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        cursor.0 = byte;
        let line = cursor.1;
        if record.len() > columns.len() {
            file.errors.push(RowError {
                row: line,
                column: String::new(),
                message: "La riga ha più colonne dell'intestazione".to_string(),
            });
            continue;
        }
        let mut id = None;
        let mut fields = ContactFields::default();
        let mut bad_id = false;
        for (cell, column) in record.iter().zip(&columns) {
            let Some(column) = column else { continue };
            let cell = strip_apostrophe(cell);
            match column {
                Column::Id => {
                    let cell = cell.trim();
                    if !cell.is_empty() {
                        match ObjectId::parse_str(cell) {
                            Ok(parsed) => id = Some(parsed),
                            Err(_) => {
                                bad_id = true;
                                file.errors.push(RowError {
                                    row: line,
                                    column: "ID".to_string(),
                                    message: "L'ID non è valido".to_string(),
                                });
                            }
                        }
                    }
                }
                Column::FirstName => fields.first_name = cell.to_string(),
                Column::LastName => fields.last_name = cell.to_string(),
                Column::Company => fields.company = cell.to_string(),
                Column::Email => fields.email = cell.to_string(),
                Column::Notes => fields.notes = cell.to_string(),
                Column::Number(kind) => {
                    for part in cell.split([',', ';']) {
                        let part = part.trim();
                        if !part.is_empty() {
                            fields.numbers.push(ContactNumber {
                                r#type: *kind,
                                number: part.to_string(),
                            });
                        }
                    }
                }
            }
        }
        if bad_id {
            continue;
        }
        file.rows.push(ParsedRow {
            line,
            id,
            fields: clean_fields(&fields),
        });
    }
    if data_rows == 0 {
        return Err(reject("Il file non contiene contatti"));
    }
    Ok(file)
}

/// Colonna del file a cui attribuire l'errore di un campo.
fn error_column(error: &FieldError, fields: &ContactFields) -> &'static str {
    match error.field {
        "first_name" => "Nome",
        "last_name" => "Cognome",
        "company" => "Azienda",
        "email" => "Email",
        "notes" => "Note",
        _ => fields
            .numbers
            .iter()
            .find(|n| !number_is_valid(&compact_number(&n.number)))
            .map_or("Numeri", |n| column_label(Column::Number(n.r#type))),
    }
}

/// Confronta il file con la rubrica e dice che cosa scrivere.
pub fn plan_import(
    existing_ids: &HashSet<ObjectId>,
    count: u64,
    file: ParsedFile,
    mode: ImportMode,
) -> ImportPlan {
    plan_import_with_limit(
        existing_ids,
        count,
        file,
        mode,
        MAX_CONTACTS,
        &format!("Rubrica piena: al massimo {MAX_CONTACTS} contatti"),
    )
}

/// Come [`plan_import`], con il massimo di contatti e il messaggio di
/// archivio pieno dell'archivio (la rubrica personale ha un limite suo).
pub fn plan_import_with_limit(
    existing_ids: &HashSet<ObjectId>,
    count: u64,
    file: ParsedFile,
    mode: ImportMode,
    max_contacts: u64,
    full_message: &str,
) -> ImportPlan {
    let mut plan = ImportPlan {
        warnings: file.warnings,
        errors: file.errors,
        ..ImportPlan::default()
    };
    let mut seen: HashSet<ObjectId> = HashSet::new();
    for row in file.rows {
        if let Err(error) = validate_contact(&row.fields) {
            plan.errors.push(RowError {
                row: row.line,
                column: error_column(&error, &row.fields).to_string(),
                message: error.message,
            });
            continue;
        }
        match row.id {
            None => plan.create.push(row.fields),
            Some(id) if !seen.insert(id) => plan.errors.push(RowError {
                row: row.line,
                column: "ID".to_string(),
                message: "L'ID è ripetuto nel file".to_string(),
            }),
            Some(id) if existing_ids.contains(&id) => plan.update.push((id, row.fields)),
            Some(_) => plan.errors.push(RowError {
                row: row.line,
                column: "ID".to_string(),
                message: "L'ID non corrisponde a nessun contatto".to_string(),
            }),
        }
    }
    let kept: HashSet<ObjectId> = plan.update.iter().map(|(id, _)| *id).collect();
    let mut would_delete: Vec<ObjectId> = match mode {
        ImportMode::Aggiungi => Vec::new(),
        ImportMode::Sostituisci => existing_ids.difference(&kept).copied().collect(),
    };
    would_delete.sort();
    let total = (count + plan.create.len() as u64).saturating_sub(would_delete.len() as u64);
    if total > max_contacts {
        plan.errors.push(RowError {
            row: 0,
            column: String::new(),
            message: full_message.to_string(),
        });
    }
    plan.errors.sort_by_key(|e| e.row);
    plan.more = plan.errors.len().saturating_sub(MAX_REPORTED_ERRORS) as u64;
    plan.errors.truncate(MAX_REPORTED_ERRORS);
    if plan.errors.is_empty() {
        plan.delete = would_delete;
    }
    plan
}
