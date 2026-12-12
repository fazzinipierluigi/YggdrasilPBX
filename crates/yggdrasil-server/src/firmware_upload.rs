//! Codice comune del caricamento dei firmware (spec 8a §17 e §24): la query
//! del caricamento e del controllo preventivo, il passaggio a
//! [`UploadParams`] e la lettura di `Content-Length`. Lo usano la rotta
//! interna del pannello (`provisioning::rest`, poi `panel_files`) e la v1
//! (`api_v1::platform_provisioning`): le regole restano nel servizio
//! (`services::firmware`), qui solo la traduzione dalla richiesta.

use crate::services::ServiceError;
use crate::services::firmware::UploadParams;
use axum::http::{HeaderMap, header};
use serde::Deserialize;
use utoipa::IntoParams;

/// Query di `POST …/firmware`: tutto facoltativo qui, la validazione (422)
/// è del servizio.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FirmwareUploadQuery {
    /// Produttore del firmware.
    pub vendor: Option<String>,
    /// Versione del firmware.
    pub version: Option<String>,
    /// Modelli ai quali serve, separati da virgole.
    pub models: Option<String>,
    /// Nome del file come lo scarica il telefono.
    pub file_name: Option<String>,
    /// SHA-256 atteso del file (esadecimale).
    pub sha256: Option<String>,
    /// Nota libera.
    pub note: Option<String>,
}

/// Query di `POST …/firmware/check`: quella del caricamento più la
/// dimensione del file. I campi sono ripetuti (non c'è `flatten`): `IntoParams`
/// non lo sopporta; [`FirmwareCheckQuery::into_upload`] torna alla query del
/// caricamento.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FirmwareCheckQuery {
    /// Produttore del firmware.
    pub vendor: Option<String>,
    /// Versione del firmware.
    pub version: Option<String>,
    /// Modelli ai quali serve, separati da virgole.
    pub models: Option<String>,
    /// Nome del file come lo scarica il telefono.
    pub file_name: Option<String>,
    /// SHA-256 atteso del file (esadecimale).
    pub sha256: Option<String>,
    /// Nota libera.
    pub note: Option<String>,
    /// Dimensione del file in byte.
    pub size: Option<String>,
}

impl FirmwareCheckQuery {
    /// La parte della query che è anche del caricamento.
    pub fn into_upload(self) -> FirmwareUploadQuery {
        FirmwareUploadQuery {
            vendor: self.vendor,
            version: self.version,
            models: self.models,
            file_name: self.file_name,
            sha256: self.sha256,
            note: self.note,
        }
    }
}

/// Dalla query ai parametri del servizio: i modelli si separano alle virgole.
pub fn upload_params(query: FirmwareUploadQuery) -> UploadParams {
    UploadParams {
        vendor: query.vendor.unwrap_or_default(),
        version: query.version.unwrap_or_default(),
        models: query
            .models
            .unwrap_or_default()
            .split(',')
            .map(str::to_string)
            .collect(),
        file_name: query.file_name.unwrap_or_default(),
        sha256: query.sha256,
        note: query.note,
    }
}

/// Dimensione dichiarata dal controllo preventivo: `Invalid` su `size` se
/// manca o non è un numero di byte.
pub fn check_size(query: &FirmwareCheckQuery) -> Result<u64, ServiceError> {
    query
        .size
        .as_deref()
        .and_then(|size| size.trim().parse::<u64>().ok())
        .ok_or_else(|| ServiceError::Invalid {
            field: "size",
            message: "serve la dimensione del file in byte".to_string(),
        })
}

/// `Content-Length` dichiarato dalla richiesta, se c'è e si legge.
pub fn declared_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn upload_params_splits_models() {
        let params = upload_params(FirmwareUploadQuery {
            vendor: Some("yealink".to_string()),
            version: Some("96.86.0.20".to_string()),
            models: Some("T54W,T46U".to_string()),
            file_name: Some("T54W.rom".to_string()),
            sha256: None,
            note: Some("prova".to_string()),
        });
        assert_eq!(params.models, vec!["T54W", "T46U"]);
        assert_eq!(params.vendor, "yealink");
        assert_eq!(params.note.as_deref(), Some("prova"));
        let empty = upload_params(FirmwareUploadQuery::default());
        assert_eq!(empty.vendor, "");
        assert_eq!(empty.models, vec![String::new()]);
    }

    #[test]
    fn check_size_needs_bytes() {
        let query = |size: Option<&str>| FirmwareCheckQuery {
            size: size.map(str::to_string),
            ..FirmwareCheckQuery::default()
        };
        assert_eq!(check_size(&query(Some(" 1048576 "))).ok(), Some(1_048_576));
        for bad in [None, Some("abc"), Some("-1"), Some("")] {
            match check_size(&query(bad)) {
                Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "size"),
                other => panic!("atteso Invalid su size per {bad:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn declared_length_reads_content_length() {
        let mut headers = HeaderMap::new();
        assert_eq!(declared_length(&headers), None);
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("42"));
        assert_eq!(declared_length(&headers), Some(42));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("x"));
        assert_eq!(declared_length(&headers), None);
    }
}
