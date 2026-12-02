//! Tipi serde del manifesto e del riepilogo dei backup.

use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

/// Versione del formato dell'archivio.
pub const FORMAT: u32 = 1;

/// Origine di un backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupKind {
    #[serde(rename = "pianificato")]
    Scheduled,
    #[serde(rename = "manuale")]
    Manual,
    #[serde(rename = "prima_del_ripristino")]
    PreRestore,
}

/// Contenuto di `manifest.json`, ultimo membro dell'archivio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub formato: u32,
    pub versione: String,
    pub creato: jiff::Timestamp,
    pub tipo: BackupKind,
    pub segreterie: bool,
    pub databases: Vec<DbEntry>,
    pub members: Vec<MemberEntry>,
}

/// Un database salvato.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DbEntry {
    pub name: String,
    pub tenant: Option<String>,
    /// Migrazioni applicate, nella forma `owner:version`.
    pub migrations: Vec<String>,
    pub collections: Vec<CollectionEntry>,
}

/// Una collezione salvata, con i suoi indici.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionEntry {
    pub name: String,
    pub documents: u64,
    pub indexes: Vec<Document>,
}

/// Un membro dell'archivio con la sua impronta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// Riepilogo `.yggbak.json` accanto all'archivio, senza segreti.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub tipo: BackupKind,
    pub creato: jiff::Timestamp,
    pub versione: String,
    pub dimensione: u64,
    pub tenants: Vec<String>,
    pub segreterie: bool,
}
