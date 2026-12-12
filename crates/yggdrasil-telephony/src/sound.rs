//! Libreria di audio del tenant: messaggi riusabili da IVR, code, «audio e
//! riaggancio» e follow-me. I metadati stanno nella collezione `sounds`; i
//! file convertiti ([`crate::sound_convert::convert`]) in una cartella per
//! tenant ([`sound_dir`]), come `{nome}.wav` e `{nome}.sln16`, scritti da
//! [`store_sound_files`]. Il nome è un identificatore validato: è l'unica
//! parte del percorso che viene dall'utente.
//!
//! Un audio può avere un codice telefono di 1-4 cifre, unico nel tenant, per
//! registrarlo componendo `*77` + codice.

use crate::error::TelephonyError;
use crate::sound_convert::{Converted, MAX_SOUND_MS};
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use yggdrasil_db::is_duplicate_key_error;

pub const SOUNDS_COLLECTION: &str = "sounds";
/// Nome dell'indice unico parziale sul codice telefono (migrazione 6).
pub const PHONE_CODE_INDEX: &str = "phone_code_1";

/// Da dove viene il contenuto dell'audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SoundOrigin {
    /// Caricato dal pannello, dalla REST o dalla TUI.
    Uploaded,
    /// Registrato dal telefono con `*77`.
    Recorded,
    /// Voce creata nel pannello, ancora da registrare: nessun file.
    Pending,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    #[serde(rename = "_id")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub duration_ms: u32,
    pub origin: SoundOrigin,
    /// Assente nel documento quando manca: l'indice unico vale solo dove c'è.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_code: Option<String>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// Codice telefono di un audio: 1-4 cifre ASCII.
pub fn validate_phone_code(value: &str) -> Result<(), TelephonyError> {
    if (1..=4).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "codice telefono '{}': da 1 a 4 cifre",
            value.escape_debug()
        )))
    }
}

/// `Conflict` con il nome dell'audio che ha già `code`, se c'è.
async fn check_phone_code_free(
    db: &Database,
    name: &str,
    code: &str,
) -> Result<(), TelephonyError> {
    let owner = db
        .collection::<Sound>(SOUNDS_COLLECTION)
        .find_one(doc! { "phone_code": code, "_id": { "$ne": name } })
        .await?;
    match owner {
        Some(owner) => Err(phone_code_taken(code, Some(&owner.name))),
        None => Ok(()),
    }
}

fn phone_code_taken(code: &str, owner: Option<&str>) -> TelephonyError {
    match owner {
        Some(owner) => TelephonyError::Conflict(format!(
            "il codice telefono {code} è già usato dall'audio '{owner}'"
        )),
        None => TelephonyError::Conflict(format!(
            "il codice telefono {code} è già usato da un altro audio"
        )),
    }
}

/// Errore di chiave duplicata: sul codice telefono (scrittura concorrente
/// passata dal controllo) o sul nome.
fn duplicate_error(error: mongodb::error::Error, code: Option<&str>) -> TelephonyError {
    if !is_duplicate_key_error(&error) {
        return TelephonyError::Db(error);
    }
    match code {
        Some(code) if error.to_string().contains(PHONE_CODE_INDEX) => phone_code_taken(code, None),
        _ => TelephonyError::AlreadyExists,
    }
}

/// Crea la voce dell'audio. Il nome segue [`validate_name`]; `AlreadyExists`
/// se c'è già, `Conflict` se il codice telefono è di un altro audio.
pub async fn create_sound(
    db: &Database,
    name: &str,
    description: Option<&str>,
    origin: SoundOrigin,
    duration_ms: u32,
    phone_code: Option<&str>,
) -> Result<Sound, TelephonyError> {
    validate_name(name)?;
    if let Some(code) = phone_code {
        validate_phone_code(code)?;
    }
    if duration_ms > MAX_SOUND_MS {
        return Err(TelephonyError::InvalidValue(format!(
            "durata {duration_ms} ms oltre il massimo di {MAX_SOUND_MS} ms"
        )));
    }
    if let Some(code) = phone_code {
        check_phone_code_free(db, name, code).await?;
    }
    let now = DateTime::now();
    let sound = Sound {
        name: name.to_string(),
        description: description.map(str::to_string),
        duration_ms,
        origin,
        phone_code: phone_code.map(str::to_string),
        created_at: now,
        updated_at: now,
    };
    db.collection::<Sound>(SOUNDS_COLLECTION)
        .insert_one(sound.clone())
        .await
        .map_err(|error| duplicate_error(error, phone_code))?;
    Ok(sound)
}

pub async fn find_sound(db: &Database, name: &str) -> Result<Option<Sound>, TelephonyError> {
    Ok(db
        .collection::<Sound>(SOUNDS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Audio in ordine alfabetico di nome.
pub async fn list_sounds(db: &Database) -> Result<Vec<Sound>, TelephonyError> {
    let mut cursor = db
        .collection::<Sound>(SOUNDS_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(sound) = cursor.try_next().await? {
        result.push(sound);
    }
    Ok(result)
}

/// Sostituisce descrizione e codice telefono (`None` li toglie); nome,
/// durata e origine non cambiano. `false` se l'audio non esiste.
pub async fn update_sound(
    db: &Database,
    name: &str,
    description: Option<&str>,
    phone_code: Option<&str>,
) -> Result<bool, TelephonyError> {
    let update = match phone_code {
        Some(code) => {
            validate_phone_code(code)?;
            check_phone_code_free(db, name, code).await?;
            doc! { "$set": {
                "description": description,
                "phone_code": code,
                "updated_at": DateTime::now(),
            } }
        }
        None => doc! {
            "$set": { "description": description, "updated_at": DateTime::now() },
            "$unset": { "phone_code": "" },
        },
    };
    let result = db
        .collection::<Sound>(SOUNDS_COLLECTION)
        .update_one(doc! { "_id": name }, update)
        .await
        .map_err(|error| duplicate_error(error, phone_code))?;
    Ok(result.matched_count > 0)
}

/// Registra il contenuto nuovo dell'audio (file già scritti): durata e
/// origine. Nome, descrizione e codice restano. `false` se non esiste.
pub async fn set_sound_content(
    db: &Database,
    name: &str,
    duration_ms: u32,
    origin: SoundOrigin,
) -> Result<bool, TelephonyError> {
    if duration_ms > MAX_SOUND_MS {
        return Err(TelephonyError::InvalidValue(format!(
            "durata {duration_ms} ms oltre il massimo di {MAX_SOUND_MS} ms"
        )));
    }
    let origin = mongodb::bson::to_bson(&origin)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let result = db
        .collection::<Sound>(SOUNDS_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "duration_ms": i64::from(duration_ms),
                "origin": origin,
                "updated_at": DateTime::now(),
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Toglie i due file dell'audio; quelli già assenti non sono un errore.
pub fn remove_sound_files(dir: &Path, name: &str) -> Result<(), TelephonyError> {
    validate_identifier(name)?;
    for extension in [WAV_EXTENSION, SLN16_EXTENSION] {
        remove_if_present(&dir.join(format!("{name}.{extension}")))?;
    }
    Ok(())
}

/// Chi usa l'audio (IVR, ring group, rotte in entrata), in ordine.
pub async fn sounds_using(db: &Database, name: &str) -> Result<Vec<String>, TelephonyError> {
    let users =
        crate::references::uses(db, &crate::references::Ref::Sound(name.to_string())).await?;
    Ok(users.iter().map(ToString::to_string).collect())
}

/// Cancella la voce dell'audio (non i file). `InUse` con chi lo usa
/// ([`sounds_using`]); `false` se non esiste.
pub async fn delete_sound(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users = sounds_using(db, name).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(users));
    }
    let result = db
        .collection::<Sound>(SOUNDS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Cartella dei file audio del tenant: `{base}/sounds/{slug}`. `base` è la
/// cartella dei dati di Yggdrasil (fuori da quella della versione di
/// Asterisk, che sparisce a ogni aggiornamento); `slug` deve venire da un
/// `TenantSlug` validato.
pub fn sound_dir(base: &Path, slug: &str) -> PathBuf {
    base.join("sounds").join(slug)
}

/// Estensioni dei due file di un audio.
const WAV_EXTENSION: &str = "wav";
const SLN16_EXTENSION: &str = "sln16";

/// File temporaneo nella stessa cartella del definitivo, così `rename` è
/// atomico. Il punto iniziale lo distingue da ogni file definitivo: un nome
/// valido non contiene punti. `save` è diverso per ogni salvataggio: due
/// salvataggi insieme non si scrivono sui temporanei a vicenda.
fn temporary(dir: &Path, name: &str, extension: &str, suffix: &str, save: u64) -> PathBuf {
    let pid = std::process::id();
    dir.join(format!(".{name}.{extension}.{pid}-{save}.{suffix}"))
}

/// Numera i salvataggi per [`temporary`].
static NEXT_SAVE: AtomicU64 = AtomicU64::new(0);
/// Serializza la sostituzione dei definitivi: la coppia WAV e `.sln16` di un
/// salvataggio non si mescola con quella di un altro. La scrittura dei
/// temporanei, che è la parte lunga, resta fuori.
static REPLACING: Mutex<()> = Mutex::new(());

fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(data)?;
    file.sync_all()
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Scrive `{nome}.wav` e `{nome}.sln16` in `dir` (creata se manca), al posto
/// di quelli esistenti. I due file cambiano insieme o per niente: prima si
/// scrivono entrambi i temporanei, poi si sostituiscono i definitivi con
/// `rename`; se la seconda sostituzione fallisce, la prima viene annullata
/// rimettendo il file precedente (tenuto con un collegamento fisico) o
/// togliendo quello nuovo. In caso di errore non resta nessun temporaneo.
pub fn store_sound_files(
    dir: &Path,
    name: &str,
    converted: &Converted,
) -> Result<(), TelephonyError> {
    validate_identifier(name)?;
    fs::create_dir_all(dir)?;
    let wav = dir.join(format!("{name}.{WAV_EXTENSION}"));
    let sln16 = dir.join(format!("{name}.{SLN16_EXTENSION}"));
    let save = NEXT_SAVE.fetch_add(1, Ordering::Relaxed);
    let wav_tmp = temporary(dir, name, WAV_EXTENSION, "tmp", save);
    let sln16_tmp = temporary(dir, name, SLN16_EXTENSION, "tmp", save);
    let sln16_old = temporary(dir, name, SLN16_EXTENSION, "old", save);

    let cleanup = |paths: &[&Path]| {
        for path in paths {
            if let Err(error) = remove_if_present(path) {
                tracing::warn!(path = %path.display(), %error, "file temporaneo dell'audio non tolto");
            }
        }
    };

    let written = write_synced(&wav_tmp, &converted.wav8k)
        .and_then(|()| write_synced(&sln16_tmp, &converted.sln16));
    if let Err(error) = written {
        cleanup(&[&wav_tmp, &sln16_tmp]);
        return Err(error.into());
    }

    let _replacing = REPLACING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Copia del `.sln16` precedente, per rimetterlo se il WAV non si sostituisce.
    let kept_old =
        remove_if_present(&sln16_old).and_then(|()| match fs::hard_link(&sln16, &sln16_old) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        });
    let kept_old = match kept_old {
        Ok(kept) => kept,
        Err(error) => {
            cleanup(&[&wav_tmp, &sln16_tmp, &sln16_old]);
            return Err(error.into());
        }
    };

    if let Err(error) = fs::rename(&sln16_tmp, &sln16) {
        cleanup(&[&wav_tmp, &sln16_tmp, &sln16_old]);
        return Err(error.into());
    }
    if let Err(error) = fs::rename(&wav_tmp, &wav) {
        let restored = if kept_old {
            fs::rename(&sln16_old, &sln16)
        } else {
            remove_if_present(&sln16)
        };
        if let Err(restore_error) = restored {
            tracing::error!(
                path = %sln16.display(),
                error = %restore_error,
                "audio: file .sln16 nuovo rimasto accanto al WAV precedente"
            );
        }
        cleanup(&[&wav_tmp, &sln16_old]);
        return Err(error.into());
    }
    cleanup(&[&sln16_old]);
    // La cartella su disco: senza, i `rename` potrebbero perdersi in un crash.
    if let Err(error) = File::open(dir).and_then(|directory| directory.sync_all()) {
        tracing::warn!(path = %dir.display(), %error, "sincronizzazione della cartella degli audio");
    }
    Ok(())
}
