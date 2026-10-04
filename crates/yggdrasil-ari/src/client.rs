use serde::Deserialize;

use crate::error::AriError;

/// Timeout di una singola richiesta ARI. ARI gira in loopback: 2 s sono
/// ampi per una risposta normale e tengono limitato il tempo in cui un
/// Asterisk bloccato trattiene il chiamante (l'health check del supervisor).
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Deserialize)]
pub struct AsteriskInfo {
    pub build: BuildInfo,
}

#[derive(Debug, Deserialize)]
pub struct BuildInfo {
    pub version: String,
}

pub struct AriClient {
    base_url: String,
    username: String,
    password: String,
    http: reqwest::Client,
}

impl AriClient {
    pub fn new(
        base_url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            username: username.into(),
            password: password.into(),
            http: reqwest::Client::new(),
        }
    }

    pub async fn ping(&self) -> Result<AsteriskInfo, AriError> {
        let url = format!("{}/asterisk/info", self.base_url);
        let response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;

        match response.status() {
            reqwest::StatusCode::OK => Ok(response.json::<AsteriskInfo>().await?),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }
}
