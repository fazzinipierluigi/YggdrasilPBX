use serde::Deserialize;

use crate::error::AriError;

/// Timeout di una singola richiesta ARI. ARI gira in loopback: 2 s sono
/// ampi per una risposta normale e tengono limitato il tempo in cui un
/// Asterisk bloccato trattiene il chiamante (l'health check del supervisor).
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Timeout di un reload di modulo ([`AriClient::reload_module`]). Asterisk
/// risponde solo a reload finito, e il reload di `res_pjsip.so` può durare
/// secondi (molti endpoint, `identify` su hostname da risolvere via DNS).
/// Scaduto il timeout il supervisor ripiega sul riavvio e le chiamate
/// cadono, anche se il reload stava riuscendo: 10 s lasciano margine a un
/// reload lento e limitano l'attesa con un Asterisk bloccato.
const RELOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Risposta di `GET /ari/asterisk/info`, nella forma di un Asterisk reale
/// (modello `AsteriskInfo` di `rest-api/asterisk.json`). Si leggono solo i
/// campi usati: gli altri (`config`, `status`) vengono ignorati.
#[derive(Debug, Deserialize)]
pub struct AsteriskInfo {
    /// Versione ed entità: è qui che Asterisk riporta la propria versione.
    pub system: SystemInfo,
    /// Dati della compilazione. Non contiene la versione.
    #[serde(default)]
    pub build: Option<BuildInfo>,
}

#[derive(Debug, Deserialize)]
pub struct SystemInfo {
    pub version: String,
    pub entity_id: String,
}

#[derive(Debug, Deserialize)]
pub struct BuildInfo {
    pub os: String,
    pub kernel: String,
    pub options: String,
    pub machine: String,
    pub date: String,
    pub user: String,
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

    /// Ricarica un modulo di Asterisk (`PUT /ari/asterisk/modules/{module}`),
    /// per esempio `res_pjsip.so`, senza toccare le chiamate in corso.
    /// Asterisk risponde 204 a reload riuscito; 404 se il modulo non è
    /// caricato, 409 se il reload non è riuscito.
    pub async fn reload_module(&self, module: &str) -> Result<(), AriError> {
        let url = format!("{}/asterisk/modules/{module}", self.base_url);
        let response = self
            .http
            .put(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(RELOAD_TIMEOUT)
            .send()
            .await?;

        match response.status() {
            reqwest::StatusCode::NO_CONTENT => Ok(()),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }
}
