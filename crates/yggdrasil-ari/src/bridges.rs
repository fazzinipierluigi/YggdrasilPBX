//! Bridge, controllo dei canali e originate verso un'applicazione Stasis:
//! le chiamate ARI dei servizi di chiamata (parcheggio, paging, filtro
//! segretaria, sale di conferenza e la loro registrazione) e delle chiamate
//! in Stasis (gamba `Local` creata e chiamata, chiusura con un motivo). Gli id
//! di canale e di bridge sono codificati nel percorso.
//! Nessun log riporta numeri di telefono.

use std::collections::BTreeMap;

use reqwest::{Method, StatusCode};
use serde::Deserialize;

use crate::client::AriClient;
use crate::error::AriError;

/// Bridge di Asterisk (modello `Bridge` di `rest-api/bridges.json`); si
/// leggono solo i campi usati.
#[derive(Debug, Clone, Deserialize)]
pub struct AriBridge {
    pub id: String,
    /// Id dei canali presenti nel bridge.
    #[serde(default)]
    pub channels: Vec<String>,
}

/// Direzione del mute di un canale (`direction` di
/// `POST /channels/{id}/mute`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteDirection {
    /// Zittisce ciò che il canale invia al bridge.
    In,
    /// Zittisce ciò che il canale riceve.
    Out,
    Both,
}

impl MuteDirection {
    fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
            Self::Both => "both",
        }
    }
}

/// Richiesta di un canale in uscita che entra subito nell'applicazione
/// Stasis `app` (`POST /ari/channels`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppOriginate {
    /// Endpoint da chiamare, per esempio `PJSIP/acme-101`.
    pub endpoint: String,
    /// Applicazione Stasis che riceve il canale.
    pub app: String,
    /// Argomenti dello `StasisStart`, uniti da virgole nella richiesta.
    pub app_args: Vec<String>,
    /// Id del canale nuovo, scelto da chi chiama (`channelId`): chi lo
    /// conosce prima della risposta di `POST /channels` può legarlo e non
    /// perde gli eventi che Asterisk manda mentre la richiesta è in corso.
    pub channel_id: Option<String>,
    /// Id della seconda metà di un `Local` (`otherChannelId`).
    pub other_channel_id: Option<String>,
    /// Canale di cui il nuovo è figlio (eredita il `linkedid`).
    pub originator: Option<String>,
    pub caller_id: Option<String>,
    /// Formati ammessi (`formats`, per esempio `alaw,ulaw`): senza, un
    /// `Local` nasce in `slin192` e la voce passa attenuata.
    pub formats: Option<String>,
    /// Secondi di squillo prima di rinunciare.
    pub timeout_s: u32,
    /// Variabili di canale; gli header SIP passano come
    /// `PJSIP_HEADER(add,Nome)`.
    pub variables: BTreeMap<String, String>,
}

/// Richiesta di un canale creato senza chiamarlo, che entra subito
/// nell'applicazione Stasis `app` (`POST /ari/channels/create`): la gamba
/// `Local` delle chiamate in Stasis, chiamata dopo con [`AriClient::dial`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppCreate {
    /// Endpoint, per esempio `Local/{uniqueid}@tenant-acme-sys_dleg/n`.
    pub endpoint: String,
    /// Applicazione Stasis che riceve il canale.
    pub app: String,
    /// Argomenti dello `StasisStart`, uniti da virgole nella richiesta.
    pub app_args: Vec<String>,
    /// Id del canale (`channelId`), scelto da chi lo crea.
    pub channel_id: String,
    /// Id della seconda metà di un `Local` (`otherChannelId`).
    pub other_channel_id: String,
    /// Canale di cui il nuovo è figlio (eredita il `linkedid`).
    pub originator: Option<String>,
    /// Formati ammessi (`formats`, per esempio `alaw,ulaw`).
    pub formats: Option<String>,
}

/// Corpo di `POST /channels`: l'unico campo letto è l'id.
#[derive(Deserialize)]
struct CreatedChannel {
    id: String,
}

/// Corpo di `GET /channels/{id}/variable`.
#[derive(Deserialize)]
struct VariableValue {
    #[serde(default)]
    value: Option<String>,
}

impl AriClient {
    /// Invia la richiesta e accetta anche il 404 (risorsa già sparita).
    async fn send_tolerating_missing(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<(), AriError> {
        let response = request.send().await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::expect_success(Ok(response)).await
    }

    /// Crea il bridge `id` di tipo `kind` (`mixing`, `holding`, …;
    /// `POST /bridges`).
    pub async fn create_bridge(&self, id: &str, kind: &str) -> Result<(), AriError> {
        let url = self.url(&["bridges"]);
        let response = self
            .request(Method::POST, &url)
            .query(&[("type", kind), ("bridgeId", id)])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Distrugge il bridge; uno già sparito (404) non è un errore.
    pub async fn destroy_bridge(&self, id: &str) -> Result<(), AriError> {
        let url = self.url(&["bridges", id]);
        self.send_tolerating_missing(self.request(Method::DELETE, &url))
            .await
    }

    /// Aggiunge il canale al bridge, con un ruolo (`announcer`,
    /// `participant`) e, se `mute`, senza che si senta
    /// (`POST /bridges/{id}/addChannel`).
    pub async fn add_to_bridge(
        &self,
        bridge: &str,
        channel: &str,
        role: Option<&str>,
        mute: bool,
    ) -> Result<(), AriError> {
        let url = self.url(&["bridges", bridge, "addChannel"]);
        let mut query = vec![("channel", channel)];
        if let Some(role) = role {
            query.push(("role", role));
        }
        query.push(("mute", if mute { "true" } else { "false" }));
        let response = self.request(Method::POST, &url).query(&query).send().await;
        Self::expect_success(response).await
    }

    /// Toglie il canale dal bridge (`POST /bridges/{id}/removeChannel`).
    pub async fn remove_from_bridge(&self, bridge: &str, channel: &str) -> Result<(), AriError> {
        let url = self.url(&["bridges", bridge, "removeChannel"]);
        let response = self
            .request(Method::POST, &url)
            .query(&[("channel", channel)])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Bridge esistenti con i loro canali (`GET /bridges`).
    pub async fn bridges(&self) -> Result<Vec<AriBridge>, AriError> {
        let url = self.url(&["bridges"]);
        let response = self.request(Method::GET, &url).send().await?;
        match response.status() {
            StatusCode::OK => Ok(response.json::<Vec<AriBridge>>().await?),
            StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Avvia la musica d'attesa sul canale, con la classe `class` se data
    /// (`POST /channels/{id}/moh`).
    pub async fn start_moh(&self, channel: &str, class: Option<&str>) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "moh"]);
        let mut request = self.request(Method::POST, &url);
        if let Some(class) = class {
            request = request.query(&[("mohClass", class)]);
        }
        Self::expect_success(request.send().await).await
    }

    /// Ferma la musica d'attesa; un canale già chiuso (404) non è un errore.
    pub async fn stop_moh(&self, channel: &str) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "moh"]);
        self.send_tolerating_missing(self.request(Method::DELETE, &url))
            .await
    }

    /// Avvia la musica d'attesa sul bridge, con la classe `class` se data
    /// (`POST /bridges/{id}/moh`).
    pub async fn start_bridge_moh(
        &self,
        bridge: &str,
        class: Option<&str>,
    ) -> Result<(), AriError> {
        let url = self.url(&["bridges", bridge, "moh"]);
        let mut request = self.request(Method::POST, &url);
        if let Some(class) = class {
            request = request.query(&[("mohClass", class)]);
        }
        Self::expect_success(request.send().await).await
    }

    /// Ferma la musica d'attesa del bridge; un bridge già sparito (404) non
    /// è un errore.
    pub async fn stop_bridge_moh(&self, bridge: &str) -> Result<(), AriError> {
        let url = self.url(&["bridges", bridge, "moh"]);
        self.send_tolerating_missing(self.request(Method::DELETE, &url))
            .await
    }

    /// Riproduce `media` in ordine su tutto il bridge, con l'id `playback`
    /// (`POST /bridges/{id}/play/{playbackId}`).
    pub async fn play_on_bridge(
        &self,
        bridge: &str,
        media: &[String],
        playback: &str,
    ) -> Result<(), AriError> {
        let url = self.url(&["bridges", bridge, "play", playback]);
        // Come `play`: un solo `media`, voci separate da virgole.
        let media = media.join(",");
        let response = self
            .request(Method::POST, &url)
            .query(&[("media", media.as_str())])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Registra il bridge in `{name}.{format}` sotto `<astspooldir>/recording`
    /// (`POST /bridges/{id}/record`, `ifExists=fail`). `name` è relativo
    /// allo spool: Asterisk crea le cartelle, toglie una `/` iniziale e
    /// rifiuta `..` (prova del pezzo 6, §7).
    pub async fn record_bridge(
        &self,
        bridge: &str,
        name: &str,
        format: &str,
    ) -> Result<(), AriError> {
        let url = self.url(&["bridges", bridge, "record"]);
        let response = self
            .request(Method::POST, &url)
            .query(&[("name", name), ("format", format), ("ifExists", "fail")])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Ferma la registrazione viva `name`; una già finita (404) non è un
    /// errore (`POST /recordings/live/{name}/stop`). Il nome è codificato
    /// per intero nel percorso (`/` diventa `%2F`).
    pub async fn stop_recording(&self, name: &str) -> Result<(), AriError> {
        let url = self.url(&["recordings", "live", name, "stop"]);
        self.send_tolerating_missing(self.request(Method::POST, &url))
            .await
    }

    /// `true` se la registrazione `name` è ancora viva
    /// (`GET /recordings/live/{name}`: `200`), `false` con `404`.
    pub async fn live_recording(&self, name: &str) -> Result<bool, AriError> {
        let url = self.url(&["recordings", "live", name]);
        self.exists(&url).await
    }

    /// `true` se la registrazione `name` è finita e salvata
    /// (`GET /recordings/stored/{name}`: `200`), `false` con `404`.
    pub async fn stored_recording_exists(&self, name: &str) -> Result<bool, AriError> {
        let url = self.url(&["recordings", "stored", name]);
        self.exists(&url).await
    }

    /// `GET` di una risorsa: `true` se c'è, `false` con `404`.
    async fn exists(&self, url: &str) -> Result<bool, AriError> {
        let response = self.request(Method::GET, url).send().await?;
        match response.status() {
            status if status.is_success() => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Zittisce il canale nella direzione data (`POST /channels/{id}/mute`).
    pub async fn mute(&self, channel: &str, direction: MuteDirection) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "mute"]);
        let response = self
            .request(Method::POST, &url)
            .query(&[("direction", direction.as_str())])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Toglie il mute; un canale già chiuso (404) non è un errore.
    pub async fn unmute(&self, channel: &str, direction: MuteDirection) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "mute"]);
        self.send_tolerating_missing(
            self.request(Method::DELETE, &url)
                .query(&[("direction", direction.as_str())]),
        )
        .await
    }

    /// Fa sentire il tono di chiamata al canale (`POST /channels/{id}/ring`).
    pub async fn ring(&self, channel: &str) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "ring"]);
        Self::expect_success(self.request(Method::POST, &url).send().await).await
    }

    /// Ferma il tono di chiamata; un canale già chiuso (404) non è un errore.
    pub async fn stop_ring(&self, channel: &str) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "ring"]);
        self.send_tolerating_missing(self.request(Method::DELETE, &url))
            .await
    }

    /// Riporta il canale nel dialplan, a `context,extension,priority`
    /// (`POST /channels/{id}/continue`); esce dall'applicazione Stasis.
    pub async fn continue_in_dialplan(
        &self,
        channel: &str,
        context: &str,
        extension: &str,
        priority: u32,
    ) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "continue"]);
        let priority = priority.to_string();
        let response = self
            .request(Method::POST, &url)
            .query(&[
                ("context", context),
                ("extension", extension),
                ("priority", priority.as_str()),
            ])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Valore di una variabile di canale (`GET /channels/{id}/variable`);
    /// `None` se non esiste (404 di Asterisk, che vale anche per un canale
    /// già chiuso) o è vuota.
    pub async fn get_variable(
        &self,
        channel: &str,
        name: &str,
    ) -> Result<Option<String>, AriError> {
        let url = self.url(&["channels", channel, "variable"]);
        let response = self
            .request(Method::GET, &url)
            .query(&[("variable", name)])
            .send()
            .await?;
        match response.status() {
            StatusCode::OK => Ok(response.json::<VariableValue>().await?.value),
            StatusCode::NOT_FOUND => Ok(None),
            StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Imposta una variabile di canale (`POST /channels/{id}/variable`).
    pub async fn set_variable(
        &self,
        channel: &str,
        name: &str,
        value: &str,
    ) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "variable"]);
        let response = self
            .request(Method::POST, &url)
            .query(&[("variable", name), ("value", value)])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Imposta una variabile globale (`POST /asterisk/variable`). Come per
    /// [`Self::set_variable`], un nome che finisce con `)` scrive una
    /// funzione: `DEVICE_STATE(Custom:…)` cambia lo stato di un device
    /// `Custom:`, che `PUT /deviceStates` non controlla (solo `Stasis:`).
    pub async fn set_global_variable(&self, name: &str, value: &str) -> Result<(), AriError> {
        let url = self.url(&["asterisk", "variable"]);
        let response = self
            .request(Method::POST, &url)
            .query(&[("variable", name), ("value", value)])
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Crea un canale verso `endpoint` e lo passa all'applicazione Stasis
    /// (`POST /channels`); restituisce l'id del canale.
    pub async fn originate_to_app(&self, request: &AppOriginate) -> Result<String, AriError> {
        let url = self.url(&["channels"]);
        // Asterisk risponde 400 «Originator and formats can't both be
        // specified» se arrivano insieme: l'originator trasmette già il formato.
        debug_assert!(
            request.originator.is_none() || request.formats.is_none(),
            "originator e formats non possono andare insieme (Asterisk: 400)"
        );
        let timeout = request.timeout_s.to_string();
        let mut query = vec![
            ("endpoint", request.endpoint.as_str()),
            ("app", request.app.as_str()),
        ];
        let app_args = request.app_args.join(",");
        if !request.app_args.is_empty() {
            query.push(("appArgs", app_args.as_str()));
        }
        if let Some(channel_id) = &request.channel_id {
            query.push(("channelId", channel_id.as_str()));
        }
        if let Some(other_channel_id) = &request.other_channel_id {
            query.push(("otherChannelId", other_channel_id.as_str()));
        }
        if let Some(originator) = &request.originator {
            query.push(("originator", originator.as_str()));
        }
        if let Some(caller_id) = &request.caller_id {
            query.push(("callerId", caller_id.as_str()));
        }
        if let Some(formats) = &request.formats {
            query.push(("formats", formats.as_str()));
        }
        query.push(("timeout", timeout.as_str()));
        let response = self
            .request(Method::POST, &url)
            .query(&query)
            .json(&serde_json::json!({ "variables": request.variables }))
            .send()
            .await?;
        match response.status() {
            StatusCode::OK => Ok(response.json::<CreatedChannel>().await?.id),
            StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Manda l'evento utente `name` all'applicazione `application`, con
    /// `source_channel` come sorgente (`POST /events/user/{name}`). Asterisk
    /// risponde 204, e 422 se il canale non esiste più.
    pub async fn user_event(
        &self,
        name: &str,
        application: &str,
        source_channel: &str,
        variables: &BTreeMap<String, String>,
    ) -> Result<(), AriError> {
        let url = self.url(&["events", "user", name]);
        let source = format!("channel:{source_channel}");
        let response = self
            .request(Method::POST, &url)
            .query(&[("application", application), ("source", source.as_str())])
            .json(&serde_json::json!({ "variables": variables }))
            .send()
            .await;
        Self::expect_success(response).await
    }

    /// Crea un canale senza chiamarlo e lo passa all'applicazione Stasis
    /// (`POST /channels/create`); restituisce l'id del canale. Con un
    /// `Local` il `;2` parte solo con [`Self::dial`].
    pub async fn create_channel(&self, request: &AppCreate) -> Result<String, AriError> {
        let url = self.url(&["channels", "create"]);
        // Asterisk risponde 400 «Originator and formats can't both be
        // specified» se arrivano insieme: l'originator trasmette già il formato.
        debug_assert!(
            request.originator.is_none() || request.formats.is_none(),
            "originator e formats non possono andare insieme (Asterisk: 400)"
        );
        let app_args = request.app_args.join(",");
        let mut query = vec![
            ("endpoint", request.endpoint.as_str()),
            ("app", request.app.as_str()),
            ("appArgs", app_args.as_str()),
            ("channelId", request.channel_id.as_str()),
            ("otherChannelId", request.other_channel_id.as_str()),
        ];
        if let Some(originator) = &request.originator {
            query.push(("originator", originator.as_str()));
        }
        if let Some(formats) = &request.formats {
            query.push(("formats", formats.as_str()));
        }
        let response = self
            .request(Method::POST, &url)
            .query(&query)
            .send()
            .await?;
        match response.status() {
            StatusCode::OK => Ok(response.json::<CreatedChannel>().await?.id),
            StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }

    /// Chiama un canale creato con [`Self::create_channel`]
    /// (`POST /channels/{id}/dial`), con `caller` come canale che chiama.
    /// Nessun `timeout`: il tempo di squillo è del dialplan.
    pub async fn dial(&self, channel: &str, caller: Option<&str>) -> Result<(), AriError> {
        let url = self.url(&["channels", channel, "dial"]);
        let mut request = self.request(Method::POST, &url);
        if let Some(caller) = caller {
            request = request.query(&[("caller", caller)]);
        }
        Self::expect_success(request.send().await).await
    }

    /// Chiude il canale con il motivo `reason` (`normal`, `busy`, …;
    /// `DELETE /channels/{id}?reason=…`); uno già chiuso (404) non è un
    /// errore.
    pub async fn hangup_with_reason(&self, channel: &str, reason: &str) -> Result<(), AriError> {
        let url = self.url(&["channels", channel]);
        self.send_tolerating_missing(
            self.request(Method::DELETE, &url)
                .query(&[("reason", reason)]),
        )
        .await
    }

    /// Imposta lo stato di un device (`PUT /deviceStates/{name}`), per
    /// esempio `Stasis:park:acme:1` su `INUSE` o `NOT_INUSE`: alimenta i BLF.
    pub async fn set_device_state(&self, device: &str, state: &str) -> Result<(), AriError> {
        let url = self.url(&["deviceStates", device]);
        let response = self
            .request(Method::PUT, &url)
            .query(&[("deviceState", state)])
            .send()
            .await;
        Self::expect_success(response).await
    }
}
