//! Asterisk finto dietro `ServicesAri`, condiviso dai test dei servizi di
//! chiamata (`call_services_parking.rs`, `call_services_paging.rs`,
//! `call_services_conference.rs`).
//!
//! Ogni file in `tests/` è un binario a sé con la sua copia di questo
//! modulo: ciò che usa un binario e non l'altro darebbe un falso `dead_code`.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{
    AppCreate, AppOriginate, AriBridge, AriChannel, AriError, MuteDirection, StasisEvent,
    StasisMessage,
};
use yggdrasil_server::call_services::ServicesAri;
use yggdrasil_server::sound_recorder::AriFuture;

/// Un evento utente mandato: nome, applicazione, canale sorgente, variabili.
pub type UserEventCall = (String, String, String, BTreeMap<String, String>);

/// Asterisk finto: registra le azioni, tiene variabili, canali e bridge.
#[derive(Default)]
pub struct FakeAri {
    actions: Mutex<Vec<String>>,
    vars: Mutex<HashMap<(String, String), String>>,
    /// Letture di variabili (`get_variable`): canale e nome, in ordine.
    reads: Mutex<Vec<(String, String)>>,
    channels: Mutex<Vec<AriChannel>>,
    pub bridges: Mutex<Vec<AriBridge>>,
    /// Stati scritti, per device, in ordine.
    devices: Mutex<HashMap<String, Vec<String>>>,
    /// Metodi che falliscono, con quante volte ancora.
    failing: Mutex<HashMap<&'static str, usize>>,
    /// Variabili la cui lettura fallisce sempre (`fail_var`).
    failing_vars: Mutex<HashSet<String>>,
    /// Ritardo di ogni `add_to_bridge`.
    pub add_delay: Mutex<Duration>,
    /// Ritardo di ogni `set_variable`.
    pub set_variable_delay: Mutex<Duration>,
    /// Ritardo di ogni `get_variable`.
    pub get_variable_delay: Mutex<Duration>,
    /// Ritardo di ogni `GET /bridges`.
    pub bridges_delay: Mutex<Duration>,
    /// Richieste di originate, in ordine; il canale creato è il
    /// `channel_id` della richiesta o, senza, `orig-{n}` per la `n`-esima
    /// (da 1).
    originated: Mutex<Vec<AppOriginate>>,
    /// Richieste di `POST /channels/create`, in ordine; il canale creato è
    /// il `channel_id` della richiesta.
    created: Mutex<Vec<AppCreate>>,
    /// Eventi utente mandati: nome, applicazione, canale sorgente e
    /// variabili, in ordine. `fail("user_event", n)` li fa fallire.
    user_events: Mutex<Vec<UserEventCall>>,
    /// Se c'è, ogni originate manda subito `Destroyed` del canale nuovo su
    /// questa coda e risponde solo dopo: un telefono che fallisce prima della
    /// risposta di `POST /channels`.
    pub destroy_on_originate: Mutex<Option<UnboundedSender<StasisMessage>>>,
    /// Registrazioni dei bridge avviate e non ancora fermate
    /// (`GET /recordings/live/{nome}` risponde `200`).
    pub live_recordings: Mutex<HashSet<String>>,
    /// Registrazioni salvate (`GET /recordings/stored/{nome}` risponde
    /// `200`): una fermata passa qui.
    pub stored_recordings: Mutex<HashSet<String>>,
}

impl FakeAri {
    pub fn log(&self, action: String) {
        self.actions.lock().unwrap().push(action);
    }

    pub fn actions(&self) -> Vec<String> {
        self.actions.lock().unwrap().clone()
    }

    pub fn has(&self, action: &str) -> bool {
        self.actions().iter().any(|a| a == action)
    }

    pub fn count(&self, prefix: &str) -> usize {
        self.actions()
            .iter()
            .filter(|a| a.starts_with(prefix))
            .count()
    }

    pub fn set_var(&self, channel: &str, name: &str, value: &str) {
        self.vars
            .lock()
            .unwrap()
            .insert((channel.to_string(), name.to_string()), value.to_string());
    }

    /// Il valore di una variabile del canale, senza passare da ARI (non è
    /// una lettura registrata in [`FakeAri::reads_of`]).
    pub fn var(&self, channel: &str, name: &str) -> Option<String> {
        self.vars
            .lock()
            .unwrap()
            .get(&(channel.to_string(), name.to_string()))
            .cloned()
    }

    /// Le letture `get_variable` di `channel`: i nomi, in ordine.
    pub fn reads_of(&self, channel: &str) -> Vec<String> {
        self.reads
            .lock()
            .unwrap()
            .iter()
            .filter(|(read, _)| read == channel)
            .map(|(_, name)| name.clone())
            .collect()
    }

    pub fn device(&self, slug: &str, slot: u32) -> Vec<String> {
        self.devices
            .lock()
            .unwrap()
            .get(&format!("Custom:ygg-{slug}-park-{slot}"))
            .cloned()
            .unwrap_or_default()
    }

    pub fn add_channel(&self, channel: AriChannel) {
        self.channels.lock().unwrap().push(channel);
    }

    pub fn originated(&self) -> Vec<AppOriginate> {
        self.originated.lock().unwrap().clone()
    }

    pub fn user_events(&self) -> Vec<UserEventCall> {
        self.user_events.lock().unwrap().clone()
    }

    pub fn created(&self) -> Vec<AppCreate> {
        self.created.lock().unwrap().clone()
    }

    /// `method` fallisce le prossime `times` volte.
    pub fn fail(&self, method: &'static str, times: usize) {
        self.failing.lock().unwrap().insert(method, times);
    }

    /// La lettura della variabile `name` fallisce (ARI non risponde).
    pub fn fail_var(&self, name: &str) {
        self.failing_vars.lock().unwrap().insert(name.to_string());
    }

    /// Esito di `method`: un errore se deve fallire.
    fn outcome(&self, method: &'static str) -> Result<(), AriError> {
        let mut failing = self.failing.lock().unwrap();
        match failing.get_mut(method) {
            Some(left) if *left > 0 => {
                *left -= 1;
                Err(AriError::UnexpectedStatus(500))
            }
            _ => Ok(()),
        }
    }

    fn result<'a>(&self, method: &'static str) -> AriFuture<'a, ()> {
        let outcome = self.outcome(method);
        Box::pin(async move { outcome })
    }
}

fn ok<'a>() -> AriFuture<'a, ()> {
    Box::pin(async { Ok(()) })
}

impl ServicesAri for FakeAri {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("answer {channel}"));
        ok()
    }

    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("hangup {channel}"));
        ok()
    }

    fn ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("ring {channel}"));
        ok()
    }

    fn stop_ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("stop_ring {channel}"));
        ok()
    }

    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()> {
        self.log(format!("play {channel} {id} {}", media.join(",")));
        // Senza l'id, per contare le riproduzioni.
        self.log(format!("play_media {channel} {}", media.join(",")));
        ok()
    }

    fn stop_playback<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("stop_playback {id}"));
        ok()
    }

    fn mute<'a>(&'a self, channel: &'a str, direction: MuteDirection) -> AriFuture<'a, ()> {
        self.log(format!("mute {channel} {direction:?}"));
        self.result("mute")
    }

    fn unmute<'a>(&'a self, channel: &'a str, direction: MuteDirection) -> AriFuture<'a, ()> {
        self.log(format!("unmute {channel} {direction:?}"));
        ok()
    }

    fn start_bridge_moh<'a>(
        &'a self,
        bridge: &'a str,
        class: Option<&'a str>,
    ) -> AriFuture<'a, ()> {
        self.log(format!("bridge_moh {bridge} {}", class.unwrap_or("-")));
        ok()
    }

    fn stop_bridge_moh<'a>(&'a self, bridge: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("bridge_unmoh {bridge}"));
        ok()
    }

    fn play_on_bridge<'a>(
        &'a self,
        bridge: &'a str,
        media: &'a [String],
        _playback: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("bridge_play {bridge} {}", media.join(",")));
        ok()
    }

    fn start_moh<'a>(&'a self, channel: &'a str, class: Option<&'a str>) -> AriFuture<'a, ()> {
        self.log(format!("moh {channel} {}", class.unwrap_or("-")));
        ok()
    }

    fn stop_moh<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("unmoh {channel}"));
        ok()
    }

    fn create_bridge<'a>(&'a self, id: &'a str, kind: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("bridge {id} {kind}"));
        if let Err(error) = self.outcome("create_bridge") {
            return Box::pin(async move { Err(error) });
        }
        self.bridges.lock().unwrap().push(AriBridge {
            id: id.to_string(),
            channels: Vec::new(),
        });
        ok()
    }

    fn destroy_bridge<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("destroy {id}"));
        self.bridges
            .lock()
            .unwrap()
            .retain(|bridge| bridge.id != id);
        ok()
    }

    fn add_to_bridge<'a>(
        &'a self,
        bridge: &'a str,
        channel: &'a str,
        _role: Option<&'a str>,
        mute: bool,
    ) -> AriFuture<'a, ()> {
        self.log(format!(
            "add {bridge} {channel}{}",
            if mute { " mute" } else { "" }
        ));
        let mut bridges = self.bridges.lock().unwrap();
        // Come Asterisk: un solo `addChannel` sposta il canale dal bridge in
        // cui era.
        if bridges.iter().any(|found| found.id == bridge) {
            for found in bridges.iter_mut() {
                found.channels.retain(|other| other != channel);
            }
        }
        if let Some(found) = bridges.iter_mut().find(|found| found.id == bridge) {
            found.channels.push(channel.to_string());
        }
        drop(bridges);
        let delay = *self.add_delay.lock().unwrap();
        let outcome = self.outcome("add_to_bridge");
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            outcome
        })
    }

    fn continue_in_dialplan<'a>(
        &'a self,
        channel: &'a str,
        context: &'a str,
        extension: &'a str,
        priority: u32,
    ) -> AriFuture<'a, ()> {
        self.log(format!(
            "continue {channel} {context},{extension},{priority}"
        ));
        self.result("continue_in_dialplan")
    }

    fn get_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
    ) -> AriFuture<'a, Option<String>> {
        self.reads
            .lock()
            .unwrap()
            .push((channel.to_string(), name.to_string()));
        if self.failing_vars.lock().unwrap().contains(name) {
            return Box::pin(async { Err(AriError::UnexpectedStatus(500)) });
        }
        let value = self
            .vars
            .lock()
            .unwrap()
            .get(&(channel.to_string(), name.to_string()))
            .cloned();
        let delay = *self.get_variable_delay.lock().unwrap();
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Ok(value)
        })
    }

    fn set_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
        value: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("setvar {channel} {name}={value}"));
        self.set_var(channel, name, value);
        let delay = *self.set_variable_delay.lock().unwrap();
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Ok(())
        })
    }

    fn set_device_state<'a>(&'a self, device: &'a str, state: &'a str) -> AriFuture<'a, ()> {
        self.devices
            .lock()
            .unwrap()
            .entry(device.to_string())
            .or_default()
            .push(state.to_string());
        ok()
    }

    fn channels(&self) -> AriFuture<'_, Vec<AriChannel>> {
        let channels = self.channels.lock().unwrap().clone();
        let outcome = self.outcome("channels");
        Box::pin(async move { outcome.map(|()| channels) })
    }

    fn bridges(&self) -> AriFuture<'_, Vec<AriBridge>> {
        let bridges = self.bridges.lock().unwrap().clone();
        let delay = *self.bridges_delay.lock().unwrap();
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Ok(bridges)
        })
    }

    fn record_bridge<'a>(
        &'a self,
        bridge: &'a str,
        name: &'a str,
        format: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("record {bridge} {name} {format}"));
        if let Err(error) = self.outcome("record_bridge") {
            return Box::pin(async move { Err(error) });
        }
        self.live_recordings
            .lock()
            .unwrap()
            .insert(name.to_string());
        ok()
    }

    fn stop_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("stop_recording {name}"));
        if self.live_recordings.lock().unwrap().remove(name) {
            self.stored_recordings
                .lock()
                .unwrap()
                .insert(name.to_string());
        }
        ok()
    }

    fn live_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, bool> {
        self.log(format!("live_recording {name}"));
        let live = self.live_recordings.lock().unwrap().contains(name);
        Box::pin(async move { Ok(live) })
    }

    fn stored_recording_exists<'a>(&'a self, name: &'a str) -> AriFuture<'a, bool> {
        self.log(format!("stored_recording {name}"));
        let stored = self.stored_recordings.lock().unwrap().contains(name);
        Box::pin(async move { Ok(stored) })
    }

    fn originate_to_app<'a>(&'a self, request: &'a AppOriginate) -> AriFuture<'a, String> {
        self.log(format!("originate {}", request.endpoint));
        let outcome = self.outcome("originate_to_app");
        let mut originated = self.originated.lock().unwrap();
        originated.push(request.clone());
        let id = request
            .channel_id
            .clone()
            .unwrap_or_else(|| format!("orig-{}", originated.len()));
        let destroy = self.destroy_on_originate.lock().unwrap().clone();
        if let Some(events) = &destroy {
            let _ = events.send(StasisMessage {
                channel: id.clone(),
                event: StasisEvent::Destroyed {
                    channel: id.clone(),
                    cause: 38,
                },
            });
        }
        Box::pin(async move {
            if destroy.is_some() {
                // Il dispatcher consegna l'evento prima della risposta.
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            outcome.map(|()| id)
        })
    }

    fn create_channel<'a>(&'a self, request: &'a AppCreate) -> AriFuture<'a, String> {
        self.log(format!("create {}", request.endpoint));
        let outcome = self.outcome("create_channel");
        self.created.lock().unwrap().push(request.clone());
        let id = request.channel_id.clone();
        Box::pin(async move { outcome.map(|()| id) })
    }

    fn dial<'a>(&'a self, channel: &'a str, caller: Option<&'a str>) -> AriFuture<'a, ()> {
        self.log(format!("dial {channel} {}", caller.unwrap_or("-")));
        self.result("dial")
    }

    fn remove_from_bridge<'a>(&'a self, bridge: &'a str, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("remove {bridge} {channel}"));
        if let Err(error) = self.outcome("remove_from_bridge") {
            return Box::pin(async move { Err(error) });
        }
        // Come Asterisk: 404 senza il bridge, 422 se il canale non c'è.
        let mut bridges = self.bridges.lock().unwrap();
        let status = match bridges.iter_mut().find(|found| found.id == bridge) {
            None => Some(404),
            Some(found) if !found.channels.iter().any(|other| other == channel) => Some(422),
            Some(found) => {
                found.channels.retain(|other| other != channel);
                None
            }
        };
        drop(bridges);
        Box::pin(async move { status.map_or(Ok(()), |s| Err(AriError::UnexpectedStatus(s))) })
    }

    fn user_event<'a>(
        &'a self,
        name: &'a str,
        application: &'a str,
        source_channel: &'a str,
        variables: &'a BTreeMap<String, String>,
    ) -> AriFuture<'a, ()> {
        self.log(format!("user_event {name} {source_channel}"));
        self.user_events.lock().unwrap().push((
            name.to_string(),
            application.to_string(),
            source_channel.to_string(),
            variables.clone(),
        ));
        self.result("user_event")
    }
}
