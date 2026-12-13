//! Segreto, firma Standard Webhooks e intestazioni (spec §9.2-§9.3), puro.
//!
//! La firma è `base64(HMAC-SHA256(chiave, "<webhook-id>.<webhook-timestamp>.<corpo>"))`;
//! il segreto ha la forma `whsec_<base64>` e la chiave sono i byte decodificati.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use rand::RngCore;
use rand::rngs::OsRng;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use sha2::Sha256;

const SECRET_PREFIX: &str = "whsec_";
const SIGNATURE_HEADER: &str = "webhook-signature";

/// Nuovo segreto: `whsec_` e il base64 standard di 32 byte del generatore
/// crittografico del sistema.
pub fn generate_secret() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    format!("{SECRET_PREFIX}{}", STANDARD.encode(bytes))
}

/// Chiave dell'HMAC di un segreto: i byte del base64 dopo `whsec_`. Accetta
/// qualunque base64 non vuoto (il vettore della specifica ha 24 byte); i 32
/// byte valgono solo per [`generate_secret`].
pub fn secret_key(secret: &str) -> Option<Vec<u8>> {
    let encoded = secret.strip_prefix(SECRET_PREFIX)?;
    let key = STANDARD.decode(encoded).ok()?;
    (!key.is_empty()).then_some(key)
}

/// Firma di un tentativo (base64 standard con riempimento).
pub fn sign(key: &[u8], webhook_id: &str, timestamp: i64, body: &str) -> String {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key) else {
        return String::new();
    };
    mac.update(webhook_id.as_bytes());
    mac.update(b".");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body.as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

/// Valore di `webhook-signature`: `v1,<firma>` per ogni segreto, separate da
/// uno spazio, nell'ordine dato (il nuovo prima). Un segreto malformato non
/// produce alcuna voce.
pub fn signature_header(secrets: &[&str], webhook_id: &str, timestamp: i64, body: &str) -> String {
    secrets
        .iter()
        .filter_map(|secret| secret_key(secret))
        .map(|key| format!("v1,{}", sign(&key, webhook_id, timestamp, body)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Le sette intestazioni di un tentativo (§9.2), nient'altro.
#[derive(Clone)]
pub struct SignedRequest {
    pub headers: HeaderMap,
}

impl SignedRequest {
    /// Intestazioni di un tentativo: `attempt` da 1, `timestamp` in secondi
    /// Unix dell'invio.
    pub fn build(
        webhook_id: &str,
        event_type: &str,
        attempt: u32,
        timestamp: i64,
        body: &str,
        secrets: &[&str],
    ) -> SignedRequest {
        let mut headers = HeaderMap::with_capacity(7);
        let mut put = |name: HeaderName, value: &str| {
            let value =
                HeaderValue::from_str(value).unwrap_or_else(|_| HeaderValue::from_static(""));
            headers.insert(name, value);
        };
        put(HeaderName::from_static("webhook-id"), webhook_id);
        put(
            HeaderName::from_static("webhook-timestamp"),
            &timestamp.to_string(),
        );
        put(
            HeaderName::from_static(SIGNATURE_HEADER),
            &signature_header(secrets, webhook_id, timestamp, body),
        );
        put(CONTENT_TYPE, "application/json");
        put(
            USER_AGENT,
            concat!("Yggdrasil-Webhooks/", env!("CARGO_PKG_VERSION")),
        );
        put(HeaderName::from_static("yggdrasil-event"), event_type);
        put(
            HeaderName::from_static("yggdrasil-attempt"),
            &attempt.to_string(),
        );
        SignedRequest { headers }
    }
}

impl fmt::Debug for SignedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (name, value) in &self.headers {
            if name.as_str() == SIGNATURE_HEADER {
                map.entry(&name.as_str(), &"***");
            } else {
                map.entry(&name.as_str(), &value);
            }
        }
        map.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    const WEBHOOK_ID: &str = "msg_p5jXN8AQM9LWM0D4loKWxJek";
    const BODY: &str = r#"{"test": 2432232314}"#;

    /// Vettore pubblicato nella specifica Standard Webhooks
    /// (https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md).
    /// Il segreto decodifica in 24 byte, non 32: `secret_key` accetta
    /// qualunque base64 non vuoto (ruling P3).
    #[test]
    fn standard_webhooks_vector() {
        let key = secret_key("whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").unwrap();
        assert_eq!(key.len(), 24);
        assert_eq!(
            sign(&key, WEBHOOK_ID, 1_614_265_330, BODY),
            "g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="
        );
        assert_eq!(
            signature_header(
                &["whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"],
                WEBHOOK_ID,
                1_614_265_330,
                BODY
            ),
            "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="
        );
    }

    #[test]
    fn secret_key_rejects_malformed_secrets() {
        assert!(secret_key("MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").is_none());
        assert!(secret_key("whsec_").is_none());
        assert!(secret_key("whsec_%%%").is_none());
    }

    #[test]
    fn two_secrets_two_signatures() {
        let new = generate_secret();
        let old = generate_secret();
        let header = signature_header(&[&new, &old], WEBHOOK_ID, 1_700_000_000, BODY);
        let parts: Vec<&str> = header.split(' ').collect();
        assert_eq!(parts.len(), 2);
        for (part, secret) in parts.iter().zip([&new, &old]) {
            let expected = sign(
                &secret_key(secret).unwrap(),
                WEBHOOK_ID,
                1_700_000_000,
                BODY,
            );
            assert_eq!(*part, format!("v1,{expected}"));
        }
        assert_ne!(parts[0], parts[1]);
    }

    #[test]
    fn secret_shape() {
        let first = generate_secret();
        let second = generate_secret();
        assert_ne!(first, second);
        for secret in [&first, &second] {
            let encoded = secret.strip_prefix("whsec_").unwrap();
            assert_eq!(encoded.len(), 44);
            assert_eq!(STANDARD.decode(encoded).unwrap().len(), 32);
            assert_eq!(secret_key(secret).unwrap().len(), 32);
        }
    }

    #[test]
    fn headers_are_exactly_seven() {
        let secret = generate_secret();
        let request = SignedRequest::build(
            WEBHOOK_ID,
            "call.started",
            3,
            1_700_000_000,
            BODY,
            &[&secret],
        );
        let headers = &request.headers;
        assert_eq!(headers.len(), 7);
        let value = |name: &str| headers.get(name).unwrap().to_str().unwrap().to_string();
        assert_eq!(value("webhook-id"), WEBHOOK_ID);
        assert_eq!(value("webhook-timestamp"), "1700000000");
        assert_eq!(
            value("webhook-signature"),
            signature_header(&[&secret], WEBHOOK_ID, 1_700_000_000, BODY)
        );
        assert_eq!(value("content-type"), "application/json");
        assert_eq!(
            value("user-agent"),
            format!("Yggdrasil-Webhooks/{}", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(value("yggdrasil-event"), "call.started");
        assert_eq!(value("yggdrasil-attempt"), "3");
        assert!(headers.get("cookie").is_none());
        assert!(headers.get("authorization").is_none());
    }

    #[test]
    fn debug_hides_signature() {
        let secret = generate_secret();
        let request = SignedRequest::build(
            WEBHOOK_ID,
            "call.started",
            1,
            1_700_000_000,
            BODY,
            &[&secret],
        );
        let signature = request
            .headers
            .get("webhook-signature")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let text = format!("{request:?}");
        assert!(!text.contains(&signature));
        assert!(!text.contains("v1,"));
        assert!(text.contains(WEBHOOK_ID));
    }
}
