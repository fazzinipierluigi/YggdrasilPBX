use std::collections::BTreeMap;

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

/// Canale di Asterisk (modello `Channel` di `rest-api/channels.json`), come
/// lo restituisce `GET /ari/channels` e come compare negli eventi `Channel*`.
/// Si leggono solo i campi usati.
#[derive(Debug, Clone, Deserialize)]
pub struct AriChannel {
    pub id: String,
    /// Nome del canale, per esempio `PJSIP/acme-100-00000001`.
    pub name: String,
    /// Stato del canale (`Down`, `Ring`, `Ringing`, `Up`, ...).
    pub state: String,
    #[serde(default)]
    pub caller: CallerId,
    #[serde(default)]
    pub connected: CallerId,
    #[serde(default)]
    pub dialplan: Option<DialplanCep>,
    /// Istante di creazione, nel formato di Asterisk
    /// (`2026-10-17T10:00:00.000+0200`).
    #[serde(default)]
    pub creationtime: String,
    /// Variabili di canale richieste con `channelvars` di `ari.conf`
    /// (per esempio `CHANNEL(linkedid)`). I valori nulli si trattano come
    /// assenti.
    #[serde(default, deserialize_with = "deserialize_channelvars")]
    pub channelvars: BTreeMap<String, String>,
}

impl AriChannel {
    /// `linkedid` del canale (`channelvars["CHANNEL(linkedid)"]`), se non vuoto.
    pub fn linkedid(&self) -> Option<&str> {
        self.channelvars
            .get("CHANNEL(linkedid)")
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
}

/// Mappa `nome -> valore` che accetta `null` (mappa o singoli valori) e
/// converte in stringa i valori non stringa.
fn deserialize_channelvars<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<BTreeMap<String, Option<serde_json::Value>>>::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| match v? {
            serde_json::Value::Null => None,
            serde_json::Value::String(s) => Some((k, s)),
            other => Some((k, other.to_string())),
        })
        .collect())
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CallerId {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub number: String,
}

/// Posizione del canale nel dialplan (modello `DialplanCEP`).
#[derive(Debug, Clone, Deserialize)]
pub struct DialplanCep {
    pub context: String,
    pub exten: String,
    pub priority: i64,
    /// Applicazione in esecuzione (`Dial`, `Queue`, …); vuota se assente.
    #[serde(default)]
    pub app_name: String,
}

/// Endpoint PJSIP (modello `Endpoint` di `rest-api/endpoints.json`), come lo
/// restituisce `GET /ari/endpoints/PJSIP`. Si leggono solo i campi usati.
#[derive(Debug, Clone, Deserialize)]
pub struct AriEndpoint {
    pub technology: String,
    /// Nome dell'endpoint, per esempio `acme-100`.
    pub resource: String,
    /// `online`, `offline` o `unknown`; assente o `null` se Asterisk non lo
    /// riporta.
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Clone)]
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

    /// Elenco dei canali attivi (`GET /ari/channels`).
    pub async fn channels(&self) -> Result<Vec<AriChannel>, AriError> {
        let url = format!("{}/channels", self.base_url);
        let response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;

        match response.status() {
            reqwest::StatusCode::OK => Ok(response.json::<Vec<AriChannel>>().await?),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Endpoint PJSIP con il loro stato di registrazione
    /// (`GET /ari/endpoints/PJSIP`).
    pub async fn endpoints(&self) -> Result<Vec<AriEndpoint>, AriError> {
        let url = format!("{}/endpoints/PJSIP", self.base_url);
        let response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;

        match response.status() {
            reqwest::StatusCode::OK => Ok(response.json::<Vec<AriEndpoint>>().await?),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Crea un canale (`POST /ari/channels`) verso `endpoint` che, una volta
    /// risposto, esegue `extension@context` priorità 1 con le variabili di
    /// canale `variables`. Serve all'accesso ad AstDB
    /// ([`crate::AstDbClient`]): nessuna chiamata verso telefoni o trunk.
    pub async fn originate(
        &self,
        endpoint: &str,
        context: &str,
        extension: &str,
        variables: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), AriError> {
        let url = format!("{}/channels", self.base_url);
        let response = self
            .http
            .post(&url)
            .basic_auth(&self.username, Some(&self.password))
            .query(&[
                ("endpoint", endpoint),
                ("context", context),
                ("extension", extension),
                ("priority", "1"),
                ("timeout", "5"),
            ])
            .json(&serde_json::json!({ "variables": variables }))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;

        match response.status() {
            reqwest::StatusCode::OK => Ok(()),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Valore dell'header `Authorization` (basic) per la connessione
    /// WebSocket degli eventi, che non passa da `reqwest`.
    pub(crate) fn basic_auth_header(&self) -> String {
        use base64::Engine;
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD
                .encode(format!("{}:{}", self.username, self.password))
        )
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
