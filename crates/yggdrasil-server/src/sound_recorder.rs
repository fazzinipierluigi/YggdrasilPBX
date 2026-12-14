//! Applicazione ARI `yggdrasil-record`: la registrazione di un audio dal
//! telefono (`*77` + codice). È l'unica funzione di chiamata che dipende da
//! `yggdrasil` acceso: se l'applicazione non è connessa, `Stasis()` fallisce e
//! il dialplan riaggancia.
//!
//! Giro di una sessione: risposta, registrazione (bip, chiusura con `#`),
//! riascolto, poi `1` salva (conversione, file, `origin: Recorded`) e `2`
//! ripete. Un codice che non corrisponde a nessun audio sente un messaggio e
//! viene chiuso. Un riaggancio in qualunque momento scarta la registrazione.

use crate::services::sounds::replace_content;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use yggdrasil_ari::{AriClient, AriError, StasisEvent, StasisMessage};
use yggdrasil_db::{MongoContext, TenantSlug, TenantStatus};
use yggdrasil_telephony::config_gen::RECORD_APP;
use yggdrasil_telephony::sound::{self, Sound, SoundOrigin, validate_phone_code};
use yggdrasil_telephony::sound_convert::{MAX_SOUND_BYTES, MAX_SOUND_MS};

/// Futuro di un'operazione ARI del registratore.
pub type AriFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AriError>> + Send + 'a>>;

/// Operazioni ARI usate dal registratore; nei test un finto.
pub trait RecorderAri: Send + Sync {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
    /// Riproduce `media` in ordine, con l'id `id`.
    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()>;
    fn stop_playback<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()>;
    fn record<'a>(&'a self, channel: &'a str, name: &'a str) -> AriFuture<'a, ()>;
    fn recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, Vec<u8>>;
    fn delete_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, ()>;
    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
}

impl RecorderAri for AriClient {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::answer(self, channel))
    }

    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()> {
        Box::pin(AriClient::play(self, channel, id, media))
    }

    fn stop_playback<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::stop_playback(self, id))
    }

    fn record<'a>(&'a self, channel: &'a str, name: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::record(self, channel, name, MAX_RECORD_S))
    }

    fn recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, Vec<u8>> {
        Box::pin(AriClient::stored_recording(self, name, MAX_SOUND_BYTES))
    }

    fn delete_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::delete_stored_recording(self, name))
    }

    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::hangup(self, channel))
    }
}

/// Quello che serve a una sessione oltre ad ARI.
#[derive(Clone)]
pub struct RecorderContext {
    pub mongo: Arc<MongoContext>,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub reload: Arc<tokio::sync::Notify>,
}

/// Durata massima di una registrazione: Asterisk taglia solo dopo questo
/// tempo, e [`yggdrasil_telephony::sound_convert::convert`] rifiuta ciò che
/// supera [`MAX_SOUND_MS`]. Il margine evita di perdere una registrazione
/// arrivata al limite.
const MAX_RECORD_S: u32 = MAX_SOUND_MS / 1000 - 2;

/// Messaggio per un codice senza audio.
const NO_SOUND: &str = "sound:ss-noservice";
/// Conferma del salvataggio.
const SAVED: &str = "sound:vm-msgsaved";
/// Attesa della fine di una registrazione: la durata massima più un margine.
const RECORD_WAIT: Duration = Duration::from_secs(MAX_SOUND_MS as u64 / 1000 + 15);
/// Attesa della fine di un messaggio breve.
const MESSAGE_WAIT: Duration = Duration::from_secs(20);
/// Limite del riascolto con le istruzioni (l'audio dura fino a 10 minuti).
const REVIEW_WAIT: Duration = Duration::from_secs(MAX_SOUND_MS as u64 / 1000 + 30);
/// Attesa di una scelta dopo la fine del riascolto.
const CHOICE_WAIT: Duration = Duration::from_secs(15);
/// Registrazioni al massimo in una chiamata.
const MAX_ATTEMPTS: usize = 5;

/// «Premi 1 per salvare, premi 2 per registrare di nuovo», con i suoni di
/// sistema presenti in `it` ed `en`.
fn review_media(recording: &str) -> Vec<String> {
    [
        format!("recording:{recording}"),
        "sound:vm-press".to_string(),
        "sound:digits/1".to_string(),
        "sound:vm-savemessage".to_string(),
        "sound:vm-press".to_string(),
        "sound:digits/2".to_string(),
        "sound:to-rerecord-it".to_string(),
    ]
    .to_vec()
}

/// Nome univoco della registrazione temporanea: solo lettere, cifre e `-`,
/// è anche un nome di file di Asterisk.
fn temporary_name() -> String {
    format!("ygg-rec-{}", uuid::Uuid::new_v4().simple())
}

fn playback_id() -> String {
    format!("ygg-play-{}", uuid::Uuid::new_v4().simple())
}

/// Il canale è stato chiuso o gli eventi sono finiti.
struct Gone;

/// Aspetta la fine della riproduzione `id`; i tasti sono ignorati.
async fn wait_playback(
    events: &mut UnboundedReceiver<StasisEvent>,
    id: &str,
    wait: Duration,
) -> Result<(), Gone> {
    let finished = async {
        loop {
            match events.recv().await {
                Some(StasisEvent::PlaybackFinished { id: done }) if done == id => return Ok(()),
                Some(StasisEvent::End { .. }) | None => return Err(Gone),
                Some(_) => {}
            }
        }
    };
    // Scaduto il tempo si prosegue: la chiusura del canale resta possibile.
    tokio::time::timeout(wait, finished).await.unwrap_or(Ok(()))
}

/// Esito di una registrazione.
enum Recorded {
    Finished,
    Failed,
}

async fn wait_recording(
    events: &mut UnboundedReceiver<StasisEvent>,
    name: &str,
) -> Result<Recorded, Gone> {
    let finished = async {
        loop {
            match events.recv().await {
                Some(StasisEvent::RecordingFinished { name: done }) if done == name => {
                    return Ok(Recorded::Finished);
                }
                Some(StasisEvent::RecordingFailed { name: done }) if done == name => {
                    return Ok(Recorded::Failed);
                }
                Some(StasisEvent::End { .. }) | None => return Err(Gone),
                Some(_) => {}
            }
        }
    };
    tokio::time::timeout(RECORD_WAIT, finished)
        .await
        .unwrap_or(Ok(Recorded::Failed))
}

/// Primo `1` o `9` (salva) o `2` (ripete) premuto, anche durante il riascolto `playback`; `None`
/// se non arriva entro [`CHOICE_WAIT`] dalla sua fine.
async fn wait_choice(
    events: &mut UnboundedReceiver<StasisEvent>,
    playback: &str,
) -> Result<Option<char>, Gone> {
    let mut deadline = tokio::time::Instant::now() + REVIEW_WAIT;
    loop {
        let event = match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(event) => event,
            Err(_) => return Ok(None),
        };
        match event {
            // `vm-savemessage` annuncia «o 9 per salvare»: `9` vale come `1`.
            Some(StasisEvent::Dtmf { digit, .. }) if digit == "1" || digit == "9" => {
                return Ok(Some('1'));
            }
            Some(StasisEvent::Dtmf { digit, .. }) if digit == "2" => return Ok(Some('2')),
            Some(StasisEvent::PlaybackFinished { id }) if id == playback => {
                deadline = tokio::time::Instant::now() + CHOICE_WAIT;
            }
            Some(StasisEvent::End { .. }) | None => return Err(Gone),
            Some(_) => {}
        }
    }
}

/// Audio del tenant attivo con quel codice.
async fn find_target(context: &RecorderContext, args: &[String]) -> Option<(TenantSlug, Sound)> {
    let [slug, code] = args else {
        return None;
    };
    let slug = TenantSlug::parse(slug).ok()?;
    validate_phone_code(code).ok()?;
    let tenant = yggdrasil_db::get_tenant(&context.mongo, &slug)
        .await
        .ok()??;
    if tenant.status != TenantStatus::Active {
        return None;
    }
    let db = context.mongo.tenant(&slug);
    let sounds = sound::list_sounds(&db).await.ok()?;
    let sound = sounds
        .into_iter()
        .find(|sound| sound.phone_code.as_deref() == Some(code.as_str()))?;
    Some((slug, sound))
}

/// Scarica la registrazione, la converte e aggiorna l'audio.
async fn save(
    context: &RecorderContext,
    ari: &dyn RecorderAri,
    slug: &TenantSlug,
    target: &str,
    recording: &str,
) -> Result<(), String> {
    let bytes = ari
        .recording(recording)
        .await
        .map_err(|error| format!("registrazione non scaricata: {error}"))?;
    let db = context.mongo.tenant(slug);
    replace_content(
        &db,
        &context.data_dir,
        slug,
        target,
        bytes,
        SoundOrigin::Recorded,
    )
    .await
    .map_err(|error| format!("audio non salvato: {error:?}"))?;
    let changed = yggdrasil_telephony::config_gen::generate_config(
        &context.mongo,
        &context.config_dir,
        &context.data_dir,
    )
    .await
    .map_err(|error| format!("configurazione non rigenerata: {error}"))?;
    if changed {
        context.reload.notify_one();
    }
    Ok(())
}

async fn discard(ari: &dyn RecorderAri, name: &str) {
    if let Err(error) = ari.delete_recording(name).await {
        tracing::warn!("registrazione temporanea {name} non cancellata: {error}");
    }
}

/// Riproduce un messaggio, ne aspetta la fine e riaggancia.
async fn say_and_hang_up(
    ari: &dyn RecorderAri,
    channel: &str,
    media: &str,
    events: &mut UnboundedReceiver<StasisEvent>,
) {
    let id = playback_id();
    let media = [media.to_string()];
    match ari.play(channel, &id, &media).await {
        Ok(()) => {
            if wait_playback(events, &id, MESSAGE_WAIT).await.is_err() {
                return;
            }
        }
        Err(error) => tracing::warn!("messaggio non riprodotto: {error}"),
    }
    if let Err(error) = ari.hangup(channel).await {
        tracing::debug!("riaggancio: {error}");
    }
}

/// Una chiamata dentro l'applicazione, dall'inizio al riaggancio. `args`
/// sono gli argomenti di `Stasis()`: slug del tenant e codice.
pub async fn record_session(
    context: &RecorderContext,
    ari: &dyn RecorderAri,
    channel: &str,
    args: &[String],
    mut events: UnboundedReceiver<StasisEvent>,
) {
    if let Err(error) = ari.answer(channel).await {
        tracing::warn!("registrazione: risposta non riuscita: {error}");
        return;
    }
    let Some((slug, target)) = find_target(context, args).await else {
        say_and_hang_up(ari, channel, NO_SOUND, &mut events).await;
        return;
    };

    for _ in 0..MAX_ATTEMPTS {
        let name = temporary_name();
        if let Err(error) = ari.record(channel, &name).await {
            tracing::warn!("registrazione non avviata: {error}");
            break;
        }
        match wait_recording(&mut events, &name).await {
            Ok(Recorded::Finished) => {}
            Ok(Recorded::Failed) => {
                discard(ari, &name).await;
                break;
            }
            Err(Gone) => {
                // La registrazione si chiude con il canale: il file resta.
                discard(ari, &name).await;
                return;
            }
        }

        let playback = playback_id();
        if let Err(error) = ari.play(channel, &playback, &review_media(&name)).await {
            tracing::warn!("riascolto non riprodotto: {error}");
            discard(ari, &name).await;
            break;
        }
        let choice = wait_choice(&mut events, &playback).await;
        if let Err(error) = ari.stop_playback(&playback).await {
            tracing::debug!("riproduzione non fermata: {error}");
        }
        match choice {
            Ok(Some('1')) => {
                let saved = save(context, ari, &slug, &target.name, &name).await;
                discard(ari, &name).await;
                match saved {
                    Ok(()) => say_and_hang_up(ari, channel, SAVED, &mut events).await,
                    Err(message) => {
                        tracing::error!("audio {} non salvato: {message}", target.name);
                        say_and_hang_up(ari, channel, NO_SOUND, &mut events).await;
                    }
                }
                return;
            }
            Ok(Some(_)) => discard(ari, &name).await,
            Ok(None) => {
                discard(ari, &name).await;
                break;
            }
            Err(Gone) => {
                discard(ari, &name).await;
                return;
            }
        }
    }
    if let Err(error) = ari.hangup(channel).await {
        tracing::debug!("riaggancio: {error}");
    }
}

/// Tiene connessa l'applicazione e avvia una sessione per ogni canale che
/// entra, fino a `shutdown`.
pub async fn run_recorder(
    ari: AriClient,
    ws_url: String,
    context: RecorderContext,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let (sender, mut receiver) = unbounded_channel::<StasisMessage>();
    let stasis = yggdrasil_ari::run_stasis_app(
        ari.clone(),
        ws_url,
        RECORD_APP.to_string(),
        sender,
        shutdown,
    );
    let dispatch = async {
        let mut sessions: HashMap<String, UnboundedSender<StasisEvent>> = HashMap::new();
        while let Some(StasisMessage { channel, event }) = receiver.recv().await {
            sessions.retain(|_, session| !session.is_closed());
            match event {
                StasisEvent::Start { args, .. } => {
                    let (to_session, events) = unbounded_channel();
                    sessions.insert(channel.clone(), to_session);
                    let ari = ari.clone();
                    let context = context.clone();
                    tokio::spawn(async move {
                        record_session(&context, &ari, &channel, &args, events).await;
                    });
                }
                StasisEvent::End { .. } => {
                    if let Some(session) = sessions.remove(&channel) {
                        let _ = session.send(event);
                    }
                }
                event => {
                    if let Some(session) = sessions.get(&channel) {
                        let _ = session.send(event);
                    }
                }
            }
        }
    };
    // Finita l'applicazione (spegnimento) il mittente cade e `dispatch` esce.
    tokio::join!(stasis, dispatch);
}
