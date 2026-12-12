//! Risposte con un file audio da disco, comuni alle rotte delle
//! registrazioni del pannello e della v1 (Fase 4, pezzo 7b, spec §14 e §16):
//! `audio/wav`, `Accept-Ranges: bytes`, `Cache-Control: no-store`,
//! `Content-Disposition` facoltativa e un solo intervallo `Range` (206, o 416
//! fuori dal file). Il lettore del browser usa `Range` per spostarsi.
//!
//! Spostato dal vecchio modulo REST delle registrazioni senza cambiarne il
//! comportamento; lo usano `panel_files` e `api_v1::recordings`.

use crate::services::ServiceError;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

/// Intervallo richiesto con `Range`.
#[derive(Debug, PartialEq, Eq)]
pub enum ByteRange {
    /// Tutto il file (nessun `Range`, o uno che non si capisce).
    Full,
    /// Da `start` a `end`, entrambi compresi.
    Part { start: u64, end: u64 },
    /// Fuori dal file: 416.
    Unsatisfiable,
}

/// Un solo intervallo `bytes=a-b`, `bytes=a-` o `bytes=-n`; più intervalli
/// o un'unità diversa si servono come file intero.
pub fn parse_range(value: Option<&HeaderValue>, len: u64) -> ByteRange {
    let Some(text) = value.and_then(|value| value.to_str().ok()) else {
        return ByteRange::Full;
    };
    let Some(spec) = text.trim().strip_prefix("bytes=") else {
        return ByteRange::Full;
    };
    if spec.contains(',') || len == 0 {
        return ByteRange::Full;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return ByteRange::Full;
    };
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        // Gli ultimi `n` byte.
        return match last.parse::<u64>() {
            Ok(0) => ByteRange::Unsatisfiable,
            Ok(count) => ByteRange::Part {
                start: len.saturating_sub(count),
                end: len - 1,
            },
            Err(_) => ByteRange::Full,
        };
    }
    let Ok(start) = first.parse::<u64>() else {
        return ByteRange::Full;
    };
    let end = if last.is_empty() {
        len - 1
    } else {
        match last.parse::<u64>() {
            Ok(end) => end.min(len - 1),
            Err(_) => return ByteRange::Full,
        }
    };
    if start >= len || start > end {
        ByteRange::Unsatisfiable
    } else {
        ByteRange::Part { start, end }
    }
}

/// Risposta `audio/wav` con il file `file` lungo `len` byte, servito intero
/// (200), in parte secondo `range` (206, con `Content-Range`) o rifiutato
/// (416 senza corpo, con `Content-Range: bytes */len`). Con `attachment`
/// aggiunge `Content-Disposition: attachment; filename="…"`.
pub async fn wav_response(
    mut file: tokio::fs::File,
    len: u64,
    range: Option<&HeaderValue>,
    attachment: Option<&str>,
) -> Result<Response, ServiceError> {
    let range = parse_range(range, len);
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Some(filename) = attachment {
        let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .map_err(ServiceError::internal)?;
        response_headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    let (status, body, sent) = match range {
        ByteRange::Unsatisfiable => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{len}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return Ok(response);
        }
        ByteRange::Full => (
            StatusCode::OK,
            Body::from_stream(ReaderStream::new(file)),
            len,
        ),
        ByteRange::Part { start, end } => {
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(ServiceError::internal)?;
            let count = end - start + 1;
            let content_range = HeaderValue::from_str(&format!("bytes {start}-{end}/{len}"))
                .map_err(ServiceError::internal)?;
            response_headers.insert(header::CONTENT_RANGE, content_range);
            (
                StatusCode::PARTIAL_CONTENT,
                Body::from_stream(ReaderStream::new(file.take(count))),
                count,
            )
        }
    };
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(sent));
    Ok((status, response_headers, body).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(text: &str, len: u64) -> ByteRange {
        parse_range(Some(&HeaderValue::from_str(text).unwrap()), len)
    }

    #[test]
    fn byte_ranges_follow_the_http_forms() {
        assert_eq!(parse_range(None, 100), ByteRange::Full);
        assert_eq!(
            range("bytes=0-", 100),
            ByteRange::Part { start: 0, end: 99 }
        );
        assert_eq!(
            range("bytes=10-19", 100),
            ByteRange::Part { start: 10, end: 19 }
        );
        assert_eq!(
            range("bytes=90-500", 100),
            ByteRange::Part { start: 90, end: 99 }
        );
        assert_eq!(
            range("bytes=-10", 100),
            ByteRange::Part { start: 90, end: 99 }
        );
        assert_eq!(range("bytes=100-", 100), ByteRange::Unsatisfiable);
        assert_eq!(range("bytes=20-10", 100), ByteRange::Unsatisfiable);
        assert_eq!(range("bytes=0-1,5-6", 100), ByteRange::Full);
        assert_eq!(range("items=0-1", 100), ByteRange::Full);
    }

    async fn served(range: Option<&str>, attachment: Option<&str>) -> (Response, Vec<u8>) {
        let mut temp = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut temp, b"0123456789").unwrap();
        let file = tokio::fs::File::open(temp.path()).await.unwrap();
        let value = range.map(|text| HeaderValue::from_str(text).unwrap());
        let response = wav_response(file, 10, value.as_ref(), attachment)
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, 1024).await.unwrap().to_vec();
        (Response::from_parts(parts, Body::empty()), bytes)
    }

    #[tokio::test]
    async fn wav_response_serves_whole_part_or_416() {
        let (response, body) = served(None, None).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body, b"0123456789");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/wav");
        assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
        assert!(
            response
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .is_none()
        );

        let (response, body) = served(Some("bytes=2-4"), Some("a.wav")).await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(body, b"234");
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 2-4/10");
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"a.wav\""
        );

        let (response, body) = served(Some("bytes=10-"), None).await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert!(body.is_empty());
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes */10");
    }
}
