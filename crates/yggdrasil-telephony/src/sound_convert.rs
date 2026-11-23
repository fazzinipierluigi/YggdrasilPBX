//! Conversione degli audio caricati nei formati che Asterisk riproduce senza
//! transcodifica: WAV 8 kHz 16 bit mono (`{nome}.wav`) e PCM lineare grezzo a
//! 16 kHz (`{nome}.sln16`).
//!
//! Ingressi ammessi: WAV PCM intero a 8, 16 o 24 bit, a qualsiasi frequenza,
//! mono o stereo, e MP3. Decodifica con `symphonia` e ricampionamento con
//! `rubato`, tutto in Rust: nessun programma esterno.
//!
//! La decodifica procede un pacchetto alla volta e si ferma appena i campioni
//! superano la durata massima, prima di aver decodificato tutto il file; i
//! canali si mescolano in mono per media man mano che arrivano, così in memoria
//! resta solo il segnale mono.

use crate::error::TelephonyError;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use std::io::Cursor;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_MP3, CODEC_ID_PCM_S16LE, CODEC_ID_PCM_S24LE, CODEC_ID_PCM_U8,
};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// Dimensione massima di un file caricato: 20 MB.
pub const MAX_SOUND_BYTES: usize = 20 * 1024 * 1024;
/// Durata massima di un audio: 10 minuti.
pub const MAX_SOUND_MS: u32 = 600_000;
/// Frequenza del WAV prodotto.
pub const WAV_RATE: u32 = 8000;
/// Frequenza del file `.sln16` prodotto.
pub const SLN16_RATE: u32 = 16_000;

/// Frequenze di ingresso ammesse: fuori da qui il file non è un audio
/// ragionevole e il ricampionamento costerebbe troppo.
const MIN_INPUT_RATE: u32 = 1000;
const MAX_INPUT_RATE: u32 = 384_000;
/// Fotogrammi per blocco del ricampionatore.
const RESAMPLE_CHUNK: usize = 1024;
/// Ammanco tollerato rispetto ai fotogrammi dichiarati dal file (header WAV,
/// tag Xing/Info o stima dell'MP3) prima di considerarlo troncato: 100 ms.
const TRUNCATION_TOLERANCE_MS: u64 = 100;

/// Audio convertito, pronto per [`crate::sound::store_sound_files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// File WAV completo (header RIFF PCM 8000 Hz mono 16 bit).
    pub wav8k: Vec<u8>,
    /// Campioni a 16 bit little endian, 16 kHz mono, senza header.
    pub sln16: Vec<u8>,
    /// Durata dell'audio di ingresso.
    pub duration_ms: u32,
}

fn invalid(message: impl Into<String>) -> TelephonyError {
    TelephonyError::InvalidValue(message.into())
}

fn unreadable(error: &DecodeError) -> TelephonyError {
    invalid(format!(
        "file audio non leggibile ({error}): sono ammessi WAV PCM 8/16/24 bit e MP3"
    ))
}

fn too_long() -> TelephonyError {
    invalid(format!(
        "audio troppo lungo: al massimo {} minuti",
        MAX_SOUND_MS / 60_000
    ))
}

/// Fotogrammi massimi a `rate` Hz per [`MAX_SOUND_MS`].
fn max_frames(rate: u32) -> u64 {
    u64::from(MAX_SOUND_MS) * u64::from(rate) / 1000
}

/// Spazio iniziale per i campioni: la durata dichiarata, mai oltre il limite
/// né oltre la dimensione del file. L'header non è verificato: un file di
/// pochi byte non deve far riservare un gigabyte. Per un MP3 è solo un punto
/// di partenza, il vettore cresce con i dati decodificati.
fn initial_capacity(declared_frames: Option<u64>, limit: u64, input_len: usize) -> usize {
    let frames = declared_frames.map_or(0, |frames| frames.min(limit));
    usize::try_from(frames).map_or(0, |frames| frames.min(input_len))
}

/// Segnale mono decodificato, campioni in `[-1, 1]`.
struct Mono {
    samples: Vec<f32>,
    rate: u32,
}

/// Decodifica `bytes` in mono, rifiutando formati non ammessi, file troncati,
/// audio vuoti o più lunghi di [`MAX_SOUND_MS`].
fn decode(bytes: &[u8]) -> Result<Mono, TelephonyError> {
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes)),
        MediaSourceStreamOptions::default(),
    );
    let mut format = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| unreadable(&error))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| invalid("il file non contiene audio"))?;
    let track_id = track.id;
    let declared_frames = track.num_frames;
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else {
        return Err(invalid("il file non contiene audio"));
    };
    if ![
        CODEC_ID_PCM_U8,
        CODEC_ID_PCM_S16LE,
        CODEC_ID_PCM_S24LE,
        CODEC_ID_MP3,
    ]
    .contains(&params.codec)
    {
        return Err(invalid(
            "formato audio non ammesso: sono ammessi WAV PCM 8/16/24 bit (non in virgola mobile) e MP3",
        ));
    }
    let rate = params
        .sample_rate
        .filter(|rate| (MIN_INPUT_RATE..=MAX_INPUT_RATE).contains(rate))
        .ok_or_else(|| {
            invalid(format!(
                "frequenza di campionamento non ammessa: da {MIN_INPUT_RATE} a {MAX_INPUT_RATE} Hz"
            ))
        })?;
    let channels = params.channels.as_ref().map_or(0, |c| c.count());
    if !(1..=2).contains(&channels) {
        return Err(invalid(format!(
            "audio con {channels} canali: sono ammessi mono e stereo"
        )));
    }
    let limit = max_frames(rate);
    if declared_frames.is_some_and(|frames| frames > limit) {
        return Err(too_long());
    }

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|error| unreadable(&error))?;
    let mut samples: Vec<f32> =
        Vec::with_capacity(initial_capacity(declared_frames, limit, bytes.len()));
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(error) => return Err(unreadable(&error)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // Un pacchetto danneggiato (per esempio un fotogramma MP3 rovinato)
            // si salta, come fanno i lettori: se ne mancano troppi il file
            // risulta troncato o vuoto più sotto.
            Err(DecodeError::DecodeError(reason)) => {
                tracing::debug!(reason, "audio: pacchetto non decodificabile saltato");
                continue;
            }
            Err(error) => return Err(unreadable(&error)),
        };
        let packet_channels = decoded.spec().channels().count();
        if packet_channels != channels {
            return Err(invalid("numero di canali che cambia nel file"));
        }
        decoded.copy_to_vec_interleaved(&mut interleaved);
        if (samples.len() + interleaved.len() / channels) as u64 > limit {
            return Err(too_long());
        }
        samples.extend(
            interleaved
                .chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        );
    }
    if samples.is_empty() {
        return Err(invalid("l'audio è vuoto: nessun campione"));
    }
    if let Some(frames) = declared_frames {
        let tolerance = TRUNCATION_TOLERANCE_MS * u64::from(rate) / 1000;
        if (samples.len() as u64).saturating_add(tolerance) < frames {
            return Err(invalid("file audio troncato: manca una parte dell'audio"));
        }
    }
    Ok(Mono { samples, rate })
}

/// Segnale mono a `target` Hz: senza ricampionamento se la frequenza è già
/// quella, così i campioni restano identici.
fn resample(mono: &Mono, target: u32) -> Result<Vec<f32>, TelephonyError> {
    if mono.rate == target {
        return Ok(mono.samples.clone());
    }
    let failed =
        |error: &dyn std::fmt::Display| invalid(format!("ricampionamento non riuscito: {error}"));
    let mut resampler = Fft::<f32>::new(
        mono.rate as usize,
        target as usize,
        RESAMPLE_CHUNK,
        1,
        FixedSync::Input,
    )
    .map_err(|error| failed(&error))?;
    let input = InterleavedSlice::new(&mono.samples[..], 1, mono.samples.len())
        .map_err(|error| failed(&error))?;
    let output = resampler
        .process_all(&input, mono.samples.len(), None)
        .map_err(|error| failed(&error))?;
    Ok(output.take_data())
}

/// Campioni a 16 bit little endian, saturati in `[-32768, 32767]`.
fn to_pcm16(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|&sample| {
            let value = (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
            value.to_le_bytes()
        })
        .collect()
}

/// WAV PCM mono 16 bit a `rate` Hz con header canonico di 44 byte.
fn wav_file(pcm: &[u8], rate: u32) -> Result<Vec<u8>, TelephonyError> {
    let data_len = u32::try_from(pcm.len()).map_err(|_| too_long())?;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes()); // byte al secondo
    wav.extend_from_slice(&2u16.to_le_bytes()); // allineamento del blocco
    wav.extend_from_slice(&16u16.to_le_bytes()); // bit per campione
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    Ok(wav)
}

/// Converte un file caricato (WAV o MP3) in WAV 8 kHz e `.sln16` a 16 kHz.
/// `InvalidValue` con il motivo per un file oltre [`MAX_SOUND_BYTES`], non
/// audio, troncato, in un formato non ammesso, vuoto o più lungo di
/// [`MAX_SOUND_MS`].
pub fn convert(bytes: &[u8]) -> Result<Converted, TelephonyError> {
    if bytes.len() > MAX_SOUND_BYTES {
        return Err(invalid(format!(
            "file troppo grande: al massimo {} MB",
            MAX_SOUND_BYTES / (1024 * 1024)
        )));
    }
    let mono = decode(bytes)?;
    let duration_ms = u32::try_from(mono.samples.len() as u64 * 1000 / u64::from(mono.rate))
        .map_err(|_| too_long())?;
    let wav8k = wav_file(&to_pcm16(&resample(&mono, WAV_RATE)?), WAV_RATE)?;
    let sln16 = to_pcm16(&resample(&mono, SLN16_RATE)?);
    Ok(Converted {
        wav8k,
        sln16,
        duration_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::initial_capacity;

    #[test]
    fn a_forged_header_does_not_reserve_more_than_the_input() {
        assert_eq!(initial_capacity(Some(230_400_000), 230_400_000, 64), 64);
    }

    #[test]
    fn the_capacity_follows_the_declared_frames_within_the_limits() {
        assert_eq!(initial_capacity(Some(100), 1000, 5000), 100);
        assert_eq!(initial_capacity(Some(9000), 1000, 5000), 1000);
        assert_eq!(initial_capacity(None, 1000, 5000), 0);
    }
}
