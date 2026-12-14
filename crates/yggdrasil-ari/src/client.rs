use std::collections::BTreeMap;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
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

/// Timeout dello scaricamento di una registrazione (fino a 10 minuti a
/// 8 kHz, circa 10 MB, in loopback).
const RECORDING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Caratteri lasciati intatti in un segmento di percorso: quelli non
/// riservati (`-._~`) e i due punti, che compaiono nei nomi dei device state.
const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b':');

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
    /// Argomenti dell'applicazione in esecuzione; per un canale in Stasis
    /// sono `nome-app,arg1,arg2,…`. Vuoti se assenti.
    #[serde(default)]
    pub app_data: String,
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

    /// Indirizzo del trasporto WebSocket di PJSIP (`/ws` del server HTTP di
    /// Asterisk, lo stesso di ARI): `http://H:P/ari` → `ws://H:P/ws`
    /// (`https` → `wss`). Lo usa il proxy SIP del telefono nel browser.
    pub fn sip_ws_url(&self) -> String {
        let (scheme, rest) = self
            .base_url
            .split_once("://")
            .unwrap_or(("http", self.base_url.as_str()));
        let authority = rest.split('/').next().unwrap_or(rest);
        let scheme = if scheme.eq_ignore_ascii_case("https") {
            "wss"
        } else {
            "ws"
        };
        format!("{scheme}://{authority}/ws")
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

    /// Esito di una richiesta di controllo su un canale o una registrazione.
    pub(crate) async fn expect_success(
        response: Result<reqwest::Response, reqwest::Error>,
    ) -> Result<(), AriError> {
        let response = response?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else if status == reqwest::StatusCode::UNAUTHORIZED {
            Err(AriError::Unauthorized)
        } else {
            Err(AriError::UnexpectedStatus(status.as_u16()))
        }
    }

    /// URL di una risorsa ARI: ogni segmento è codificato (percent-encoding),
    /// così un id con `/`, spazi o `%` non cambia il percorso richiesto.
    pub(crate) fn url(&self, segments: &[&str]) -> String {
        let mut url = self.base_url.clone();
        for segment in segments {
            url.push('/');
            url.extend(utf8_percent_encode(segment, PATH_SEGMENT));
        }
        url
    }

    /// Richiesta ARI autenticata e con il timeout standard.
    pub(crate) fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
    }

    /// Risponde al canale (`POST /channels/{id}/answer`).
    pub async fn answer(&self, channel: &str) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "answer"]);
        let response = self
            .http
            .post(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Riproduce `media` in ordine sul canale, con l'id `playback`
    /// (`POST /channels/{id}/play/{playbackId}`).
    pub async fn play(
        &self,
        channel: &str,
        playback: &str,
        media: &[String],
    ) -> Result<(), AriError> {
        let url = format!("{}/channels/{channel}/play/{playback}", self.base_url);
        // Un solo `media` con le voci separate da virgole: ripetuto, ARI
        // terrebbe solo l'ultimo.
        let media = media.join(",");
        let query = [("media", media.as_str())];
        let response = self
            .http
            .post(&url)
            .basic_auth(&self.username, Some(&self.password))
            .query(&query)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Ferma una riproduzione; una già finita (404) non è un errore.
    pub async fn stop_playback(&self, playback: &str) -> Result<(), AriError> {
        let url = format!("{}/playbacks/{playback}", self.base_url);
        let response = self
            .http
            .delete(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::expect_success(Ok(response)).await
    }

    /// Registra il canale in `{name}.wav`: bip iniziale, chiusura con `#`,
    /// al massimo `max_seconds`.
    pub async fn record(
        &self,
        channel: &str,
        name: &str,
        max_seconds: u32,
    ) -> Result<(), AriError> {
        let url = format!("{}/channels/{channel}/record", self.base_url);
        let max_seconds = max_seconds.to_string();
        let response = self
            .http
            .post(&url)
            .basic_auth(&self.username, Some(&self.password))
            .query(&[
                ("name", name),
                ("format", "wav"),
                ("maxDurationSeconds", max_seconds.as_str()),
                ("beep", "true"),
                ("terminateOn", "#"),
                ("ifExists", "overwrite"),
            ])
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Contenuto della registrazione salvata, al massimo `max_bytes`
    /// (`GET /recordings/stored/{name}/file`).
    pub async fn stored_recording(
        &self,
        name: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, AriError> {
        let url = format!("{}/recordings/stored/{name}/file", self.base_url);
        let mut response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(RECORDING_TIMEOUT)
            .send()
            .await?;
        match response.status() {
            reqwest::StatusCode::OK => {}
            reqwest::StatusCode::UNAUTHORIZED => return Err(AriError::Unauthorized),
            other => return Err(AriError::UnexpectedStatus(other.as_u16())),
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if bytes.len() + chunk.len() > max_bytes {
                return Err(AriError::UnexpectedStatus(
                    reqwest::StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    /// Cancella la registrazione salvata; una già sparita (404) non è un
    /// errore.
    pub async fn delete_stored_recording(&self, name: &str) -> Result<(), AriError> {
        let url = format!("{}/recordings/stored/{name}", self.base_url);
        let response = self
            .http
            .delete(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::expect_success(Ok(response)).await
    }

    /// Chiude il canale; uno già chiuso (404) non è un errore.
    pub async fn hangup(&self, channel: &str) -> Result<(), AriError> {
        let url = format!("{}/channels/{channel}", self.base_url);
        let response = self
            .http
            .delete(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::expect_success(Ok(response)).await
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

    /// Il modulo è caricato? (`GET /ari/asterisk/modules/{name}`): 200 sì,
    /// 404 no.
    pub async fn module_loaded(&self, name: &str) -> Result<bool, AriError> {
        let url = format!("{}/asterisk/modules/{name}", self.base_url);
        let response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;
        match response.status() {
            status if status.is_success() => Ok(true),
            reqwest::StatusCode::NOT_FOUND => Ok(false),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_reads_the_stasis_app_data() {
        let channel: AriChannel = serde_json::from_str(
            r#"{"id":"c1","name":"PJSIP/acme-100-1","state":"Up",
                "dialplan":{"context":"tenant-acme-park_auto","exten":"park","priority":9,
                "app_name":"Stasis","app_data":"yggdrasil-services,park,acme,auto,,direct"}}"#,
        )
        .unwrap();
        let dialplan = channel.dialplan.unwrap();
        assert_eq!(dialplan.app_name, "Stasis");
        assert_eq!(
            dialplan.app_data,
            "yggdrasil-services,park,acme,auto,,direct"
        );
        // Senza `app_data` il campo è vuoto.
        let channel: AriChannel = serde_json::from_str(
            r#"{"id":"c2","name":"x","state":"Up",
                "dialplan":{"context":"c","exten":"s","priority":1}}"#,
        )
        .unwrap();
        assert_eq!(channel.dialplan.unwrap().app_data, "");
    }

    #[test]
    fn sip_ws_url_from_base() {
        let client = AriClient::new("http://127.0.0.1:8088/ari", "u", "p");
        assert_eq!(client.sip_ws_url(), "ws://127.0.0.1:8088/ws");
        let client = AriClient::new("http://127.0.0.1:18088/ari/", "u", "p");
        assert_eq!(client.sip_ws_url(), "ws://127.0.0.1:18088/ws");
        let client = AriClient::new("https://pbx.example:8089/ari", "u", "p");
        assert_eq!(client.sip_ws_url(), "wss://pbx.example:8089/ws");
    }
}
