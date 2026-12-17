//! Porta della chiamata del motore sul canale ARI (spec §8.2, prova del
//! Task 1): risposta, audio della libreria con `POST /channels/{id}/play`,
//! cifre da `ChannelDtmfReceived`, riaggancio da `StasisEnd`. Un audio si
//! ferma con `DELETE /playbacks/{id}` (ARI non lo ferma da sé alla prima
//! cifra), anche quando il futuro di `play` viene lasciato cadere
//! (riaggancio, tempo complessivo scaduto).

use crate::call_services::ServicesAri;
use futures::future::BoxFuture;
use mongodb::Database;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Mutex, watch};
use yggdrasil_ari::StasisEvent;
use yggdrasil_heimdall::ports::{CallError, CallPort};
use yggdrasil_telephony::sound::{SoundOrigin, find_sound, sound_dir};
use yggdrasil_telephony::validation::validate_identifier;

/// Lo stato del canale visto dagli eventi: riaggancio, riproduzioni finite,
/// cifre in coda. Lo aggiorna un piccolo task che legge la coda della
/// sessione ([`Inbox::start`]).
pub struct Inbox {
    hung_up: watch::Sender<bool>,
    finished: watch::Sender<HashSet<String>>,
    digit_sender: UnboundedSender<char>,
    digits: Mutex<UnboundedReceiver<char>>,
    pump: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Inbox {
    /// Inbox che riceve gli eventi da `events`.
    pub fn start(mut events: UnboundedReceiver<StasisEvent>) -> Arc<Inbox> {
        let (digit_sender, digits) = unbounded_channel();
        let inbox = Arc::new(Inbox {
            hung_up: watch::Sender::new(false),
            finished: watch::Sender::new(HashSet::new()),
            digit_sender,
            digits: Mutex::new(digits),
            pump: std::sync::Mutex::new(None),
        });
        let target = Arc::downgrade(&inbox);
        let pump = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(inbox) = target.upgrade() else {
                    return;
                };
                inbox.deliver(event);
            }
        });
        *crate::util::lock_unpoisoned(&inbox.pump) = Some(pump);
        inbox
    }

    fn deliver(&self, event: StasisEvent) {
        match event {
            StasisEvent::End { .. } | StasisEvent::Destroyed { .. } => {
                self.hung_up.send_replace(true);
            }
            StasisEvent::Dtmf { digit, .. } => {
                if let Some(digit) = digit.chars().next() {
                    let _ = self.digit_sender.send(digit);
                }
            }
            StasisEvent::PlaybackFinished { id } => {
                self.finished.send_modify(|set| {
                    set.insert(id);
                });
            }
            _ => {}
        }
    }

    /// Il chiamante ha già riagganciato.
    pub fn is_hung_up(&self) -> bool {
        *self.hung_up.borrow()
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        if let Some(pump) = crate::util::lock_unpoisoned(&self.pump).take() {
            pump.abort();
        }
    }
}

/// Ferma la riproduzione alla caduta, salvo [`PlaybackGuard::disarm`].
struct PlaybackGuard {
    ari: Arc<dyn ServicesAri>,
    id: String,
    armed: bool,
}

impl PlaybackGuard {
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for PlaybackGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let ari = self.ari.clone();
        let id = std::mem::take(&mut self.id);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = ari.stop_playback(&id).await {
                    tracing::debug!("attuatori: audio non fermato: {}", error.without_url());
                }
            });
        }
    }
}

/// Attesa, dopo un audio finito troppo presto, della caduta del canale che
/// l'ha interrotto (vedi [`AriCallPort::play`]).
const HANGUP_GRACE: Duration = Duration::from_millis(1500);

/// Scarto sulla durata dell'audio oltre il quale una fine anticipata si
/// attribuisce a una caduta.
const EARLY_END_MARGIN: Duration = Duration::from_millis(400);

/// La porta della chiamata su un canale.
pub struct AriCallPort {
    pub ari: Arc<dyn ServicesAri>,
    pub channel: String,
    pub inbox: Arc<Inbox>,
    /// Database e slug del tenant, per gli audio della libreria.
    pub db: Database,
    pub slug: String,
    pub data_dir: Option<PathBuf>,
}

impl AriCallPort {
    /// `sound:{percorso}` dell'audio `name` della libreria; `SoundMissing`
    /// se non c'è, se è ancora da registrare o se manca la cartella dei
    /// dati.
    async fn media(&self, name: &str) -> Result<(String, Duration), CallError> {
        if validate_identifier(name).is_err() {
            return Err(CallError::SoundMissing);
        }
        let Some(data_dir) = &self.data_dir else {
            return Err(CallError::SoundMissing);
        };
        match find_sound(&self.db, name).await {
            Ok(Some(sound)) if sound.origin != SoundOrigin::Pending => Ok((
                format!(
                    "sound:{}",
                    sound_dir(data_dir, &self.slug).join(name).display()
                ),
                Duration::from_millis(u64::from(sound.duration_ms)),
            )),
            Ok(_) => Err(CallError::SoundMissing),
            Err(error) => {
                tracing::debug!("attuatori: audio non letto: {error}");
                Err(CallError::Call)
            }
        }
    }
}

impl CallPort for AriCallPort {
    fn answer(&self) -> BoxFuture<'_, Result<(), CallError>> {
        Box::pin(async move {
            self.ari.answer(&self.channel).await.map_err(|error| {
                tracing::debug!("attuatori: risposta non riuscita: {}", error.without_url());
                CallError::Call
            })
        })
    }

    fn play(
        &self,
        sound: &str,
        stop_on_digit: bool,
    ) -> BoxFuture<'_, Result<Option<char>, CallError>> {
        let sound = sound.to_string();
        Box::pin(async move {
            let (media, length) = self.media(&sound).await?;
            let started = tokio::time::Instant::now();
            let id = format!("ygg-flow-{}", uuid::Uuid::new_v4().simple());
            let mut finished = self.finished_receiver();
            self.ari
                .play(&self.channel, &id, std::slice::from_ref(&media))
                .await
                .map_err(|error| {
                    tracing::debug!("attuatori: audio non avviato: {}", error.without_url());
                    CallError::Call
                })?;
            let guard = PlaybackGuard {
                ari: self.ari.clone(),
                id: id.clone(),
                armed: true,
            };
            let digit = if stop_on_digit {
                let mut digits = self.inbox.digits.lock().await;
                tokio::select! {
                    _ = finished.wait_for(|set| set.contains(&id)) => None,
                    digit = digits.recv() => digit,
                }
            } else {
                let _ = finished.wait_for(|set| set.contains(&id)).await;
                // Le cifre arrivate durante l'audio si scartano (§7.4, 4).
                let mut digits = self.inbox.digits.lock().await;
                while digits.try_recv().is_ok() {}
                None
            };
            let ended = finished.borrow().contains(&id);
            if ended && started.elapsed() + EARLY_END_MARGIN < length {
                // Un audio finito prima del tempo è stato troncato dalla
                // caduta del canale: Asterisk manda `PlaybackFinished` e solo
                // dopo la fine del canale. Si attende la caduta, così l'esito
                // è `caller_hangup` e non `completed` (il motore la guarda
                // per prima).
                let mut hung_up = self.inbox.hung_up.subscribe();
                let _ = tokio::time::timeout(HANGUP_GRACE, hung_up.wait_for(|value| *value)).await;
            }
            self.inbox.finished.send_modify(|set| {
                set.remove(&id);
            });
            if ended {
                guard.disarm();
            }
            // Fermata da una cifra: il guard ferma l'audio cadendo.
            Ok(digit)
        })
    }

    fn next_digit(&self, timeout: Duration) -> BoxFuture<'_, Result<Option<char>, CallError>> {
        Box::pin(async move {
            let mut digits = self.inbox.digits.lock().await;
            match tokio::time::timeout(timeout, digits.recv()).await {
                Ok(Some(digit)) => Ok(Some(digit)),
                Ok(None) => Err(CallError::Call),
                Err(_) => Ok(None),
            }
        })
    }

    fn hung_up(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let mut hung_up = self.inbox.hung_up.subscribe();
            if hung_up.wait_for(|value| *value).await.is_err() {
                std::future::pending::<()>().await;
            }
        })
    }
}

impl AriCallPort {
    fn finished_receiver(&self) -> watch::Receiver<HashSet<String>> {
        self.inbox.finished.subscribe()
    }
}
