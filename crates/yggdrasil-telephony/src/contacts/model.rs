//! Tipi della rubrica: campi modificabili, documento salvato, impostazioni.

use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde::{Deserialize, Serialize};

/// Tipo di un numero del contatto (valori serde in italiano).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NumberType {
    Ufficio,
    Cellulare,
    Casa,
    Fax,
    Altro,
}

/// Numero come arriva dall'utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactNumber {
    pub r#type: NumberType,
    pub number: String,
}

/// Numero come è salvato: `key` è la chiave di ricerca (`number_key`),
/// `digits` le sole cifre (ricerca per sottostringa).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredNumber {
    pub r#type: NumberType,
    pub number: String,
    pub key: String,
    pub digits: String,
}

/// Campi modificabili di un contatto, indipendenti dalla collezione.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactFields {
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub email: String,
    pub notes: String,
    pub numbers: Vec<ContactNumber>,
}

/// Modifica parziale: campo assente = resta com'è; testo vuoto o elenco
/// vuoto = svuota.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactPatch {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub company: Option<String>,
    pub email: Option<String>,
    pub notes: Option<String>,
    pub numbers: Option<Vec<ContactNumber>>,
}

impl ContactPatch {
    /// Applica ai `fields` solo i campi presenti.
    pub fn apply(self, fields: &mut ContactFields) {
        if let Some(value) = self.first_name {
            fields.first_name = value;
        }
        if let Some(value) = self.last_name {
            fields.last_name = value;
        }
        if let Some(value) = self.company {
            fields.company = value;
        }
        if let Some(value) = self.email {
            fields.email = value;
        }
        if let Some(value) = self.notes {
            fields.notes = value;
        }
        if let Some(value) = self.numbers {
            fields.numbers = value;
        }
    }
}

/// Documento della collezione `contacts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub email: String,
    pub notes: String,
    pub numbers: Vec<StoredNumber>,
    /// `fold(cognome nome azienda)`: ordine dell'elenco.
    pub sort_key: String,
    /// `fold` di nome, cognome, azienda ed email: ricerca per sottostringa.
    pub search: String,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    /// Id dell'utente che ha scritto per ultimo (mai il nome).
    pub updated_by: String,
}

impl Contact {
    /// I campi modificabili del documento, per un nuovo calcolo o un CSV.
    pub fn fields(&self) -> ContactFields {
        ContactFields {
            first_name: self.first_name.clone(),
            last_name: self.last_name.clone(),
            company: self.company.clone(),
            email: self.email.clone(),
            notes: self.notes.clone(),
            numbers: self
                .numbers
                .iter()
                .map(|n| ContactNumber {
                    r#type: n.r#type,
                    number: n.number.clone(),
                })
                .collect(),
        }
    }
}

/// Contatto trovato da un numero: basta per il nome e per i duplicati.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactMatch {
    pub id: ObjectId,
    pub label: String,
    pub company: String,
    pub created_at: DateTime,
}

/// Una pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactPage {
    pub items: Vec<Contact>,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
}

/// Quando il nome della rubrica sostituisce quello del provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerNameMode {
    /// Se il numero è in rubrica vince la rubrica.
    #[default]
    Sempre,
    /// Solo se il provider non manda un nome.
    SeManca,
    /// Nessuna ricerca al momento della chiamata.
    Mai,
}

/// Impostazioni della rubrica del tenant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactsSettings {
    pub caller_name: CallerNameMode,
}

/// Modo dell'importazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    Aggiungi,
    Sostituisci,
}

/// Errore di validazione di un campo: il messaggio cita il campo, mai il
/// valore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: &'static str,
    pub message: String,
}

/// Errore di una riga del file importato (`row` conta dalla riga 1 del file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowError {
    pub row: usize,
    pub column: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{Bson, from_bson, to_bson};

    #[test]
    fn number_type_and_modes_serde() {
        for (value, name) in [
            (NumberType::Ufficio, "ufficio"),
            (NumberType::Cellulare, "cellulare"),
            (NumberType::Casa, "casa"),
            (NumberType::Fax, "fax"),
            (NumberType::Altro, "altro"),
        ] {
            assert_eq!(to_bson(&value).unwrap(), Bson::String(name.to_string()));
            assert_eq!(
                from_bson::<NumberType>(Bson::String(name.into())).unwrap(),
                value
            );
        }
        for (value, name) in [
            (CallerNameMode::Sempre, "sempre"),
            (CallerNameMode::SeManca, "se_manca"),
            (CallerNameMode::Mai, "mai"),
        ] {
            assert_eq!(to_bson(&value).unwrap(), Bson::String(name.to_string()));
            assert_eq!(
                from_bson::<CallerNameMode>(Bson::String(name.into())).unwrap(),
                value
            );
        }
        for (value, name) in [
            (ImportMode::Aggiungi, "aggiungi"),
            (ImportMode::Sostituisci, "sostituisci"),
        ] {
            assert_eq!(to_bson(&value).unwrap(), Bson::String(name.to_string()));
        }
        assert_eq!(CallerNameMode::default(), CallerNameMode::Sempre);
        assert_eq!(
            ContactsSettings::default().caller_name,
            CallerNameMode::Sempre
        );
        let empty: ContactsSettings = from_bson(Bson::Document(Default::default())).unwrap();
        assert_eq!(empty.caller_name, CallerNameMode::Sempre);
    }

    #[test]
    fn patch_applies_only_present_fields() {
        let mut fields = ContactFields {
            first_name: "Mario".into(),
            last_name: "Rossi".into(),
            company: "ACME".into(),
            email: "m@acme.it".into(),
            notes: "x".into(),
            numbers: vec![ContactNumber {
                r#type: NumberType::Ufficio,
                number: "0212345678".into(),
            }],
        };
        ContactPatch {
            company: Some(String::new()),
            numbers: Some(vec![]),
            ..Default::default()
        }
        .apply(&mut fields);
        assert_eq!(fields.first_name, "Mario");
        assert_eq!(fields.company, "");
        assert!(fields.numbers.is_empty());
        assert_eq!(fields.email, "m@acme.it");
    }
}
