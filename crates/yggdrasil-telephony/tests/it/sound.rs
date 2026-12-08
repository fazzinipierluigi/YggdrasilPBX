use crate::common;

use std::f64::consts::PI;
use std::fs;
use std::path::Path;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::sound::{
    SoundOrigin, create_sound, delete_sound, find_sound, list_sounds, sound_dir, store_sound_files,
    update_sound,
};
use yggdrasil_telephony::sound_convert::{Converted, MAX_SOUND_BYTES, MAX_SOUND_MS, convert};
use yggdrasil_telephony::validation::validate_identifier;

const MP3_44K_STEREO_1S: &[u8] = include_bytes!("../fixtures/sounds/tone-44k-stereo-1s.mp3");

/// Formato di un WAV di prova: `format_tag` 1 = PCM intero, 3 = virgola mobile.
struct WavSpec {
    format_tag: u16,
    channels: u16,
    rate: u32,
    bits: u16,
}

/// File WAV con header canonico di 44 byte e i dati già codificati.
fn wav(spec: &WavSpec, data: &[u8]) -> Vec<u8> {
    let block_align = spec.channels * spec.bits / 8;
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&spec.format_tag.to_le_bytes());
    out.extend_from_slice(&spec.channels.to_le_bytes());
    out.extend_from_slice(&spec.rate.to_le_bytes());
    out.extend_from_slice(&(spec.rate * u32::from(block_align)).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&spec.bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// Tono sinusoidale a 16 bit: un campione per canale e per fotogramma.
fn sine_16(rate: u32, channels: u16, frames: usize) -> Vec<u8> {
    let mut data = Vec::new();
    for i in 0..frames {
        let value = (12_000.0 * (2.0 * PI * 440.0 * i as f64 / f64::from(rate)).sin()) as i16;
        for _ in 0..channels {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    data
}

fn pcm16(rate: u32, channels: u16) -> WavSpec {
    WavSpec {
        format_tag: 1,
        channels,
        rate,
        bits: 16,
    }
}

fn le_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn le_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect()
}

/// Controlla l'header RIFF PCM 8000 Hz mono 16 bit di `wav8k` e restituisce i
/// campioni.
fn wav8k_samples(converted: &Converted) -> Vec<i16> {
    let wav = &converted.wav8k;
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(le_u32(wav, 4) as usize, wav.len() - 8);
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(le_u32(wav, 16), 16);
    assert_eq!(le_u16(wav, 20), 1, "PCM");
    assert_eq!(le_u16(wav, 22), 1, "mono");
    assert_eq!(le_u32(wav, 24), 8000, "frequenza");
    assert_eq!(le_u32(wav, 28), 16_000, "byte al secondo");
    assert_eq!(le_u16(wav, 32), 2, "allineamento del blocco");
    assert_eq!(le_u16(wav, 34), 16, "bit per campione");
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(le_u32(wav, 40) as usize, wav.len() - 44);
    samples(&wav[44..])
}

fn rms(samples: &[i16]) -> f64 {
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt()
}

/// Durata di un secondo, convertita a 8 e 16 kHz, con tolleranza di 20 ms.
fn assert_one_second(converted: &Converted) {
    assert!(
        converted.duration_ms.abs_diff(1000) <= 20,
        "durata {} ms",
        converted.duration_ms
    );
    let wav8k = wav8k_samples(converted);
    assert!(
        wav8k.len().abs_diff(8000) <= 160,
        "{} campioni a 8 kHz",
        wav8k.len()
    );
    let sln16 = samples(&converted.sln16);
    assert_eq!(converted.sln16.len() % 2, 0);
    assert!(
        sln16.len().abs_diff(16_000) <= 320,
        "{} campioni a 16 kHz",
        sln16.len()
    );
    // Il tono resta: né silenzio né saturazione.
    assert!(rms(&wav8k) > 3000.0, "rms 8 kHz {}", rms(&wav8k));
    assert!(rms(&sln16) > 3000.0, "rms 16 kHz {}", rms(&sln16));
}

fn assert_invalid(result: Result<Converted, TelephonyError>, what: &str) -> String {
    match result {
        Err(TelephonyError::InvalidValue(message)) => message,
        Err(other) => panic!("{what}: errore inatteso {other:?}"),
        Ok(converted) => panic!("{what}: accettato ({} ms)", converted.duration_ms),
    }
}

#[test]
fn wav_44k_stereo_16bit_becomes_8k_wav_and_16k_sln() {
    let input = wav(&pcm16(44_100, 2), &sine_16(44_100, 2, 44_100));
    assert_one_second(&convert(&input).unwrap());
}

#[test]
fn mp3_44k_becomes_8k_wav_and_16k_sln() {
    assert_one_second(&convert(MP3_44K_STEREO_1S).unwrap());
}

#[test]
fn wav_already_8k_mono_keeps_samples_unchanged() {
    let data = sine_16(8000, 1, 4000);
    let converted = convert(&wav(&pcm16(8000, 1), &data)).unwrap();
    assert_eq!(wav8k_samples(&converted), samples(&data));
    assert_eq!(converted.duration_ms, 500);
    assert!(samples(&converted.sln16).len().abs_diff(8000) <= 160);
}

#[test]
fn stereo_is_mixed_by_averaging_channels() {
    let mut data = Vec::new();
    for _ in 0..800 {
        data.extend_from_slice(&1000i16.to_le_bytes());
        data.extend_from_slice(&3000i16.to_le_bytes());
    }
    let converted = convert(&wav(&pcm16(8000, 2), &data)).unwrap();
    assert_eq!(wav8k_samples(&converted), vec![2000i16; 800]);
}

#[test]
fn wav_24bit_and_8bit_are_accepted() {
    let mut data24 = Vec::new();
    for i in 0..48_000usize {
        let value = (4_000_000.0 * (2.0 * PI * 440.0 * i as f64 / 48_000.0).sin()) as i32;
        data24.extend_from_slice(&value.to_le_bytes()[..3]);
    }
    let spec24 = WavSpec {
        format_tag: 1,
        channels: 1,
        rate: 48_000,
        bits: 24,
    };
    assert_one_second(&convert(&wav(&spec24, &data24)).unwrap());

    let data8: Vec<u8> = (0..22_050usize)
        .map(|i| (128.0 + 100.0 * (2.0 * PI * 440.0 * i as f64 / 22_050.0).sin()) as u8)
        .collect();
    let spec8 = WavSpec {
        format_tag: 1,
        channels: 1,
        rate: 22_050,
        bits: 8,
    };
    assert_one_second(&convert(&wav(&spec8, &data8)).unwrap());
}

#[test]
fn non_audio_and_truncated_mp3_are_rejected() {
    let text = "questo non è un file audio, è testo semplice\n".repeat(200);
    assert_invalid(convert(text.as_bytes()), "testo");
    assert_invalid(convert(&[]), "vuoto");
    let half = &MP3_44K_STEREO_1S[..MP3_44K_STEREO_1S.len() / 2];
    assert_invalid(convert(half), "MP3 troncato a metà");
    let wav_header = &wav(&pcm16(8000, 1), &sine_16(8000, 1, 8000))[..30];
    assert_invalid(convert(wav_header), "header WAV troncato");
}

#[test]
fn unsupported_wav_formats_are_rejected() {
    let float: Vec<u8> = (0..8000)
        .flat_map(|i| ((i as f32 / 8000.0).sin() * 0.5).to_le_bytes())
        .collect();
    let float_spec = WavSpec {
        format_tag: 3,
        channels: 1,
        rate: 8000,
        bits: 32,
    };
    assert_invalid(convert(&wav(&float_spec, &float)), "WAV float 32 bit");

    let int32: Vec<u8> = (0..8000i32).flat_map(|i| (i << 12).to_le_bytes()).collect();
    let int32_spec = WavSpec {
        format_tag: 1,
        channels: 1,
        rate: 8000,
        bits: 32,
    };
    assert_invalid(convert(&wav(&int32_spec, &int32)), "WAV intero 32 bit");

    assert_invalid(
        convert(&wav(&pcm16(8000, 6), &sine_16(8000, 6, 8000))),
        "WAV a 6 canali",
    );
    assert_invalid(
        convert(&wav(&pcm16(8000, 3), &sine_16(8000, 3, 8000))),
        "WAV a 3 canali",
    );
}

#[test]
fn empty_and_too_long_audio_are_rejected() {
    assert_invalid(convert(&wav(&pcm16(8000, 1), &[])), "0 campioni");

    // 8 bit a 8 kHz: 10 minuti e 1 secondo in meno di 5 MB.
    let seconds = MAX_SOUND_MS as usize / 1000 + 1;
    let spec8 = WavSpec {
        format_tag: 1,
        channels: 1,
        rate: 8000,
        bits: 8,
    };
    let long = wav(&spec8, &vec![128u8; 8000 * seconds]);
    assert!(long.len() < MAX_SOUND_BYTES);
    let message = assert_invalid(convert(&long), "oltre 10 minuti");
    assert!(message.contains("10 minuti"), "{message}");

    // Esattamente 10 minuti: accettato.
    let limit = wav(&spec8, &vec![128u8; 8000 * (MAX_SOUND_MS as usize / 1000)]);
    assert_eq!(convert(&limit).unwrap().duration_ms, MAX_SOUND_MS);
}

#[test]
fn audio_over_max_bytes_is_rejected_before_decoding() {
    let mut big = wav(&pcm16(8000, 1), &[]);
    big.resize(MAX_SOUND_BYTES + 1, 0);
    let message = assert_invalid(convert(&big), "oltre 20 MB");
    assert!(message.contains("20 MB"), "{message}");
}

fn converted(seed: u8) -> Converted {
    Converted {
        wav8k: vec![seed; 64],
        sln16: vec![seed.wrapping_add(1); 128],
        duration_ms: 4,
    }
}

/// Nomi dei file nella cartella, in ordine.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn sound_dir_is_under_sounds_and_tenant() {
    assert_eq!(
        sound_dir(Path::new("/var/lib/yggdrasil"), "acme"),
        Path::new("/var/lib/yggdrasil/sounds/acme")
    );
}

#[test]
fn store_sound_files_writes_and_replaces_both_files() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("sounds").join("acme");
    store_sound_files(&dir, "benvenuto", &converted(1)).unwrap();
    assert_eq!(entries(&dir), ["benvenuto.sln16", "benvenuto.wav"]);
    assert_eq!(fs::read(dir.join("benvenuto.wav")).unwrap(), vec![1; 64]);
    assert_eq!(fs::read(dir.join("benvenuto.sln16")).unwrap(), vec![2; 128]);

    store_sound_files(&dir, "benvenuto", &converted(7)).unwrap();
    assert_eq!(entries(&dir), ["benvenuto.sln16", "benvenuto.wav"]);
    assert_eq!(fs::read(dir.join("benvenuto.wav")).unwrap(), vec![7; 64]);
    assert_eq!(fs::read(dir.join("benvenuto.sln16")).unwrap(), vec![8; 128]);
}

/// Due salvataggi insieme: alla fine i due file vengono dallo stesso
/// salvataggio e non resta nessun temporaneo.
#[test]
fn concurrent_saves_of_a_sound_keep_its_two_files_paired() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("sounds");
    let large = |byte: u8| Converted {
        wav8k: vec![byte; 256 * 1024],
        sln16: vec![byte; 256 * 1024],
        duration_ms: 1000,
    };
    for _ in 0..40 {
        std::thread::scope(|scope| {
            let saves: Vec<_> = [1u8, 2]
                .map(|byte| {
                    let (dir, content) = (&dir, large(byte));
                    scope.spawn(move || store_sound_files(dir, "gara", &content))
                })
                .into_iter()
                .collect();
            for save in saves {
                save.join().unwrap().unwrap();
            }
        });
        let wav = fs::read(dir.join("gara.wav")).unwrap();
        let sln16 = fs::read(dir.join("gara.sln16")).unwrap();
        assert_eq!(wav.len(), 256 * 1024);
        assert!(wav.iter().all(|byte| *byte == wav[0]), "WAV mescolato");
        assert_eq!(wav, sln16, "i due file vengono da salvataggi diversi");
        let left: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().starts_with('.'))
            .collect();
        assert!(left.is_empty(), "temporanei rimasti: {left:?}");
    }
}

#[test]
fn store_sound_files_rejects_names_outside_the_folder() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("acme");
    fs::create_dir(&dir).unwrap();
    for name in ["../fuori", "a/b", "/assoluto", "..", "", "con spazio"] {
        assert!(
            matches!(
                validate_identifier(name),
                Err(TelephonyError::InvalidIdentifier(_))
            ),
            "{name}"
        );
        assert!(
            matches!(
                store_sound_files(&dir, name, &converted(1)),
                Err(TelephonyError::InvalidIdentifier(_))
            ),
            "{name}"
        );
    }
    assert!(entries(&dir).is_empty());
    assert_eq!(entries(base.path()), ["acme"]);
}

#[cfg(unix)]
#[test]
fn store_sound_files_write_error_leaves_previous_files_and_no_tmp() {
    use std::os::unix::fs::PermissionsExt;

    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("acme");
    store_sound_files(&dir, "benvenuto", &converted(1)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    // Da root i permessi non fermano la scrittura: la prova non vale.
    let writable = fs::write(dir.join("prova"), b"x").is_ok();
    let result = store_sound_files(&dir, "benvenuto", &converted(7));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if writable {
        eprintln!("cartella scrivibile anche senza permessi (root): prova saltata");
        return;
    }
    assert!(matches!(result, Err(TelephonyError::Io(_))), "{result:?}");
    assert_eq!(entries(&dir), ["benvenuto.sln16", "benvenuto.wav"]);
    assert_eq!(fs::read(dir.join("benvenuto.wav")).unwrap(), vec![1; 64]);
    assert_eq!(fs::read(dir.join("benvenuto.sln16")).unwrap(), vec![2; 128]);
}

#[test]
fn store_sound_files_failed_second_rename_restores_the_first_file() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("acme");
    store_sound_files(&dir, "benvenuto", &converted(1)).unwrap();
    // Il WAV al suo posto diventa una cartella non vuota: la scrittura dei
    // file temporanei riesce, la sostituzione del WAV no.
    fs::remove_file(dir.join("benvenuto.wav")).unwrap();
    fs::create_dir(dir.join("benvenuto.wav")).unwrap();
    fs::write(dir.join("benvenuto.wav").join("dentro"), b"x").unwrap();

    let result = store_sound_files(&dir, "benvenuto", &converted(7));
    assert!(matches!(result, Err(TelephonyError::Io(_))), "{result:?}");
    assert_eq!(entries(&dir), ["benvenuto.sln16", "benvenuto.wav"]);
    assert_eq!(fs::read(dir.join("benvenuto.sln16")).unwrap(), vec![2; 128]);
    assert!(dir.join("benvenuto.wav").is_dir());
}

#[test]
fn store_sound_files_failed_rename_of_a_new_sound_leaves_nothing() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("acme");
    fs::create_dir_all(dir.join("nuovo.wav").join("dentro")).unwrap();

    let result = store_sound_files(&dir, "nuovo", &converted(7));
    assert!(matches!(result, Err(TelephonyError::Io(_))), "{result:?}");
    assert_eq!(entries(&dir), ["nuovo.wav"]);
}

#[tokio::test]
async fn sound_crud_and_phone_codes() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();

    let welcome = create_sound(
        &db,
        "benvenuto",
        Some("Messaggio iniziale"),
        SoundOrigin::Uploaded,
        3200,
        Some("1"),
    )
    .await
    .unwrap();
    assert_eq!(welcome.name, "benvenuto");
    assert_eq!(welcome.description.as_deref(), Some("Messaggio iniziale"));
    assert_eq!(welcome.duration_ms, 3200);
    assert_eq!(welcome.origin, SoundOrigin::Uploaded);
    assert_eq!(welcome.phone_code.as_deref(), Some("1"));
    assert_eq!(welcome.created_at, welcome.updated_at);
    assert_eq!(
        find_sound(&db, "benvenuto").await.unwrap(),
        Some(welcome.clone())
    );
    assert_eq!(find_sound(&db, "manca").await.unwrap(), None);

    assert!(matches!(
        create_sound(&db, "benvenuto", None, SoundOrigin::Uploaded, 10, None).await,
        Err(TelephonyError::AlreadyExists)
    ));
    for name in ["../fuori", "a/b", "new", ""] {
        assert!(
            matches!(
                create_sound(&db, name, None, SoundOrigin::Uploaded, 10, None).await,
                Err(TelephonyError::InvalidIdentifier(_))
            ),
            "{name}"
        );
    }
    // Codice telefono: 1-4 cifre, unico fra gli audio che ce l'hanno.
    for code in ["", "12345", "12a", "*1", " 1", "１"] {
        assert!(
            matches!(
                create_sound(&db, "altro", None, SoundOrigin::Pending, 0, Some(code)).await,
                Err(TelephonyError::InvalidValue(_))
            ),
            "{code:?}"
        );
    }
    match create_sound(&db, "altro", None, SoundOrigin::Pending, 0, Some("1")).await {
        Err(TelephonyError::Conflict(message)) => {
            assert!(message.contains("benvenuto"), "{message}")
        }
        other => panic!("codice duplicato: {other:?}"),
    }
    assert!(matches!(
        create_sound(
            &db,
            "lungo",
            None,
            SoundOrigin::Uploaded,
            MAX_SOUND_MS + 1,
            None
        )
        .await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Più audio senza codice convivono (indice unico solo dove il codice c'è).
    create_sound(&db, "chiusura", None, SoundOrigin::Recorded, 900, None)
        .await
        .unwrap();
    let pending = create_sound(&db, "attesa", None, SoundOrigin::Pending, 0, Some("1234"))
        .await
        .unwrap();
    assert_eq!(pending.origin, SoundOrigin::Pending);

    let names: Vec<String> = list_sounds(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|sound| sound.name)
        .collect();
    assert_eq!(names, ["attesa", "benvenuto", "chiusura"]);

    // Modifica di descrizione e codice.
    assert!(matches!(
        update_sound(&db, "chiusura", None, Some("1234")).await,
        Err(TelephonyError::Conflict(_))
    ));
    assert!(matches!(
        update_sound(&db, "chiusura", None, Some("99999")).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert!(
        update_sound(&db, "benvenuto", Some("Nuovo testo"), None)
            .await
            .unwrap()
    );
    let updated = find_sound(&db, "benvenuto").await.unwrap().unwrap();
    assert_eq!(updated.description.as_deref(), Some("Nuovo testo"));
    assert_eq!(updated.phone_code, None);
    assert_eq!(updated.created_at, welcome.created_at);
    assert!(updated.updated_at >= welcome.updated_at);
    // Il codice liberato si può riusare.
    assert!(
        update_sound(&db, "chiusura", None, Some("1"))
            .await
            .unwrap()
    );
    assert_eq!(
        find_sound(&db, "chiusura")
            .await
            .unwrap()
            .unwrap()
            .phone_code
            .as_deref(),
        Some("1")
    );
    assert!(!update_sound(&db, "manca", None, None).await.unwrap());

    assert!(delete_sound(&db, "chiusura").await.unwrap());
    assert!(!delete_sound(&db, "chiusura").await.unwrap());
    assert_eq!(find_sound(&db, "chiusura").await.unwrap(), None);
}
