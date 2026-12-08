//! Directory per i telefoni (pezzo 8): rotta `GET|HEAD
//! /_prov/{token}/dir/{mac}/{name}`, montata da [`super::http::router`]
//! dentro lo stesso strato di `ClientAddr` e firewall della configurazione,
//! e il secchiello delle richieste per telefono.
//!
//! Task 2: la rotta risponde 404 come un nome non riconosciuto; decisione,
//! costruzione, `ETag`, semaforo e secchiello li usa il Task 5.

use super::http::masked_path_dir;
use crate::tenant::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use yggdrasil_telephony::provisioning::Mac;
use yggdrasil_telephony::provisioning::directory::{PER_PHONE_PER_MIN, PHONE_BUCKET_CAP};

/// Gestore della rotta (stub del Task 2): 404 vuoto con le intestazioni
/// sicure, senza evento.
pub(crate) async fn serve(
    State(state): State<AppState>,
    Path((_token, mac, name)): Path<(String, String, String)>,
) -> Response {
    let _ = state;
    let response = super::http::empty_response(StatusCode::NOT_FOUND);
    tracing::debug!(
        "provisioning {} {}",
        response.status().as_u16(),
        masked_path_dir(&mac, &name)
    );
    response
}

/// Richieste di directory per telefono (tenant, MAC) nel minuto in corso:
/// al massimo [`PER_PHONE_PER_MIN`], poi 429 senza evento (spec §9.5). Al
/// massimo [`PHONE_BUCKET_CAP`] telefoni: oltre, via quello con la finestra
/// più vecchia.
#[derive(Debug, Default)]
pub struct PhoneBucket {
    windows: HashMap<(String, Mac), (Instant, u32)>,
}

const WINDOW: Duration = Duration::from_secs(60);

impl PhoneBucket {
    /// Conta una richiesta; `Err` con l'attesa se il telefono ha finito le
    /// richieste del minuto.
    pub fn check(&mut self, tenant: &str, mac: &Mac, now: Instant) -> Result<(), Duration> {
        let key = (tenant.to_string(), mac.clone());
        if !self.windows.contains_key(&key)
            && self.windows.len() >= PHONE_BUCKET_CAP
            && let Some(oldest) = self
                .windows
                .iter()
                .min_by_key(|(_, (start, _))| *start)
                .map(|(key, _)| key.clone())
        {
            self.windows.remove(&oldest);
        }
        let (start, count) = self.windows.entry(key).or_insert((now, 0));
        if now.duration_since(*start) >= WINDOW {
            *start = now;
            *count = 0;
        }
        if *count >= PER_PHONE_PER_MIN {
            return Err(WINDOW.saturating_sub(now.duration_since(*start)));
        }
        *count += 1;
        Ok(())
    }

    /// Telefoni nel secchiello.
    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(text: &str) -> Mac {
        Mac::parse(text).unwrap()
    }

    #[test]
    fn bucket_limits_each_phone_per_minute() {
        let mut bucket = PhoneBucket::default();
        let start = Instant::now();
        let a = mac("805ec0aa1601");
        for _ in 0..PER_PHONE_PER_MIN {
            assert!(bucket.check("acme", &a, start).is_ok());
        }
        let wait = bucket.check("acme", &a, start).unwrap_err();
        assert!(wait > Duration::ZERO && wait <= WINDOW);
        // Un altro telefono e lo stesso MAC in un altro tenant non sono toccati.
        assert!(bucket.check("acme", &mac("805ec0aa1602"), start).is_ok());
        assert!(bucket.check("beta", &a, start).is_ok());
        // Il minuto dopo si riparte.
        assert!(bucket.check("acme", &a, start + WINDOW).is_ok());
    }

    #[test]
    fn bucket_is_capped() {
        let mut bucket = PhoneBucket::default();
        let start = Instant::now();
        for i in 0..PHONE_BUCKET_CAP {
            let m = mac(&format!("{i:012x}"));
            bucket
                .check("acme", &m, start + Duration::from_millis(i as u64))
                .unwrap();
        }
        assert_eq!(bucket.len(), PHONE_BUCKET_CAP);
        let late = start + Duration::from_secs(30);
        bucket.check("acme", &mac("ffffffffffff"), late).unwrap();
        assert_eq!(bucket.len(), PHONE_BUCKET_CAP);
        // Via il più vecchio (il primo).
        assert!(
            !bucket
                .windows
                .contains_key(&("acme".to_string(), mac("000000000000")))
        );
    }
}
