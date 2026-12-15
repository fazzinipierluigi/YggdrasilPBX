//! SIP su TLS e SRTP (Fase 3, pezzo 4): tipi condivisi, documento di
//! piattaforma `_id: "sip_tls"` in `platform_config` (database di controllo)
//! e nomi dei file installati per Asterisk. Mai la chiave né il PEM nel
//! documento.

use std::path::{Path, PathBuf};

use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

use crate::TelephonyError;
use crate::settings::PLATFORM_CONFIG_COLLECTION;

/// Porta del trasporto TLS (fissa, solo IPv4).
pub const SIP_TLS_PORT: u16 = 5061;
/// Database di controllo (lo stesso di `MongoContext::control`).
const CONTROL_DATABASE: &str = "yggdrasil_control";
/// `_id` del documento in `platform_config`.
pub const PLATFORM_SIP_TLS_ID: &str = "sip_tls";
/// Cartella dei file installati, sotto `<config_dir>`.
pub const TLS_DIR: &str = "tls";
/// Archivi delle CA di sistema, nell'ordine in cui si cercano.
pub const CA_BUNDLES: [&str; 4] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/cert.pem",
    "/etc/ssl/ca-bundle.pem",
];

/// Cifratura di un interno o di un trunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum Encryption {
    #[default]
    Nessuna,
    Preferita,
    Obbligatoria,
}

impl Encryption {
    /// `preferita` e `obbligatoria` chiedono il TLS della piattaforma.
    pub fn requires_tls(self) -> bool {
        self != Encryption::Nessuna
    }
}

/// Livello SRTP (SDES) sulla linea di un telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Srtp {
    #[default]
    Off,
    Optional,
    Mandatory,
}

/// SRTP di una linea come nel JSON del dettaglio del telefono.
impl From<Srtp> for yggdrasil_wire::phones::SrtpView {
    fn from(srtp: Srtp) -> Self {
        match srtp {
            Srtp::Off => Self::Off,
            Srtp::Optional => Self::Optional,
            Srtp::Mandatory => Self::Mandatory,
        }
    }
}

impl From<Encryption> for Srtp {
    fn from(value: Encryption) -> Self {
        match value {
            Encryption::Nessuna => Srtp::Off,
            Encryption::Preferita => Srtp::Optional,
            Encryption::Obbligatoria => Srtp::Mandatory,
        }
    }
}

/// Trasporto di un trunk: niente TCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum TrunkTransport {
    #[default]
    Udp,
    Tls,
}

crate::wire_name::wire_names!(TrunkTransport {
    Udp => "udp",
    Tls => "tls",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum CertSource {
    Panel,
    Dedicated,
}

/// Certificato installato per Asterisk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveCert {
    /// SHA-256 del DER, esadecimale.
    pub fingerprint: String,
    /// Prime 16 cifre dell'impronta.
    pub short: String,
    pub source: CertSource,
    pub subject: String,
    pub issuer: String,
    pub sans: Vec<String>,
    pub not_before: DateTime,
    pub not_after: DateTime,
    pub installed_at: DateTime,
}

/// Ultimo tentativo fallito, senza contenuto dei file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SipTlsError {
    pub at: DateTime,
    pub message: String,
}

/// Stato del SIP su TLS; il documento assente è `Default` (spento).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SipTlsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub updated_at: Option<DateTime>,
    #[serde(default)]
    pub updated_by: Option<String>,
    #[serde(default)]
    pub active: Option<ActiveCert>,
    #[serde(default)]
    pub last_error: Option<SipTlsError>,
}

#[derive(Serialize, Deserialize)]
struct StoredSipTls {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    config: SipTlsConfig,
}

/// Stato salvato; [`SipTlsConfig::default`] se il documento manca.
pub async fn load_sip_tls(control: &Database) -> Result<SipTlsConfig, TelephonyError> {
    let stored = control
        .collection::<StoredSipTls>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": PLATFORM_SIP_TLS_ID })
        .await?;
    Ok(stored.map(|s| s.config).unwrap_or_default())
}

pub async fn save_sip_tls(control: &Database, config: &SipTlsConfig) -> Result<(), TelephonyError> {
    let stored = StoredSipTls {
        id: PLATFORM_SIP_TLS_ID.to_string(),
        config: config.clone(),
    };
    control
        .collection::<StoredSipTls>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": PLATFORM_SIP_TLS_ID }, &stored)
        .upsert(true)
        .await?;
    Ok(())
}

/// Nomi dei file installati (certificato, chiave) per l'impronta corta.
pub fn cert_file_names(short: &str) -> (String, String) {
    (format!("sip-{short}.crt"), format!("sip-{short}.key"))
}

/// Primo archivio di CA che esiste sotto `root` (`/` in produzione).
pub fn find_ca_bundle(root: &Path) -> Option<PathBuf> {
    CA_BUNDLES
        .iter()
        .map(|p| root.join(p.trim_start_matches('/')))
        .find(|p| p.is_file())
}

/// Uso del TLS di un tenant: conteggi per il rifiuto dello spegnimento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantTlsUse {
    pub tenant: String,
    pub extensions: u32,
    pub phones: u32,
    pub trunks: u32,
}

/// Tenant attivi o sospesi che usano il TLS: interni con cifratura diversa
/// da `nessuna`, telefoni con trasporto `tls` e trunk con trasporto `tls`
/// o cifratura. Solo i tenant con almeno un uso, in ordine di slug.
pub async fn tls_references(mongo: &mongodb::Client) -> Result<Vec<TenantTlsUse>, TelephonyError> {
    use futures::TryStreamExt;
    use mongodb::bson::Document;

    let mut slugs: Vec<String> = mongo
        .database(CONTROL_DATABASE)
        .collection::<Document>("tenants")
        .find(doc! { "status": { "$in": ["active", "suspended"] } })
        .projection(doc! { "_id": 1 })
        .await?
        .try_collect::<Vec<Document>>()
        .await?
        .iter()
        .filter_map(|d| d.get_str("_id").ok().map(str::to_string))
        .collect();
    slugs.sort();
    let mut out = Vec::new();
    for slug in slugs {
        let db = mongo.database(&format!("tenant_{slug}"));
        let count = |collection: &'static str, filter: Document| {
            let db = db.clone();
            async move {
                let n = db
                    .collection::<Document>(collection)
                    .count_documents(filter)
                    .await?;
                Ok::<u32, TelephonyError>(u32::try_from(n).unwrap_or(u32::MAX))
            }
        };
        let extensions = count(
            crate::extension::EXTENSIONS_COLLECTION,
            doc! { "encryption": { "$in": ["preferita", "obbligatoria"] } },
        )
        .await?;
        let phones = count(
            crate::provisioning::PHONES_COLLECTION,
            doc! { "transport": "tls" },
        )
        .await?;
        let trunks = count(
            crate::trunk::TRUNKS_COLLECTION,
            doc! { "$or": [
                { "transport": "tls" },
                { "encryption": { "$in": ["preferita", "obbligatoria"] } },
            ] },
        )
        .await?;
        if extensions + phones + trunks > 0 {
            out.push(TenantTlsUse {
                tenant: slug,
                extensions,
                phones,
                trunks,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Holder {
        #[serde(default)]
        e: Encryption,
    }

    #[test]
    fn encryption_serde_values() {
        for (v, s) in [
            (Encryption::Nessuna, "\"nessuna\""),
            (Encryption::Preferita, "\"preferita\""),
            (Encryption::Obbligatoria, "\"obbligatoria\""),
        ] {
            assert_eq!(serde_json::to_string(&v).unwrap(), s);
            assert_eq!(serde_json::from_str::<Encryption>(s).unwrap(), v);
        }
        let h: Holder = serde_json::from_str("{}").unwrap();
        assert_eq!(h.e, Encryption::Nessuna);
        assert!(!Encryption::Nessuna.requires_tls());
        assert!(Encryption::Preferita.requires_tls());
        assert!(Encryption::Obbligatoria.requires_tls());
    }

    #[test]
    fn srtp_from_encryption() {
        assert_eq!(Srtp::from(Encryption::Nessuna), Srtp::Off);
        assert_eq!(Srtp::from(Encryption::Preferita), Srtp::Optional);
        assert_eq!(Srtp::from(Encryption::Obbligatoria), Srtp::Mandatory);
    }

    #[test]
    fn trunk_transport_serde() {
        assert_eq!(
            serde_json::to_string(&TrunkTransport::Udp).unwrap(),
            "\"udp\""
        );
        assert_eq!(
            serde_json::to_string(&TrunkTransport::Tls).unwrap(),
            "\"tls\""
        );
        assert_eq!(TrunkTransport::default(), TrunkTransport::Udp);
        assert!(serde_json::from_str::<TrunkTransport>("\"tcp\"").is_err());
    }

    #[test]
    fn cert_file_names_rules() {
        let (c, k) = cert_file_names("0123456789abcdef");
        assert_eq!(c, "sip-0123456789abcdef.crt");
        assert_eq!(k, "sip-0123456789abcdef.key");
    }

    #[test]
    fn find_ca_bundle_order() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(find_ca_bundle(root.path()), None);
        for rel in [CA_BUNDLES[2], CA_BUNDLES[1]] {
            let p = root.path().join(rel.trim_start_matches('/'));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
        }
        assert_eq!(
            find_ca_bundle(root.path()),
            Some(root.path().join("etc/pki/tls/certs/ca-bundle.crt"))
        );
        let first = root.path().join("etc/ssl/certs/ca-certificates.crt");
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, "x").unwrap();
        assert_eq!(find_ca_bundle(root.path()), Some(first));
    }

    #[test]
    fn sip_tls_config_absent_is_disabled() {
        let c = SipTlsConfig::default();
        assert!(!c.enabled && c.active.is_none() && c.last_error.is_none());
        let parsed: SipTlsConfig = mongodb::bson::from_document(doc! {}).unwrap();
        assert_eq!(parsed, c);
    }
}
