//! Strumenti di sviluppo e rilascio di Yggdrasil. Oggi: generazione di chiavi
//! ed25519 e firma dei tarball nel formato zipsign per tar, lo stesso che
//! `yggdrasil-updater` verifica prima di installare.

mod token;

pub use token::{hex, random_bytes, random_token};

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use thiserror::Error;
use zipsign_api::{SigningKey, VerifyingKey};

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("errore di I/O su {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },

    #[error("il file {0} esiste già: non viene sovrascritto")]
    AlreadyExists(String),

    #[error("chiave non valida in {path}: attesi 32 byte, trovati {found}")]
    InvalidKeyLength { path: String, found: usize },

    #[error("chiave pubblica non valida in {0}")]
    InvalidPublicKey(String),

    #[error("firma del tarball fallita: {0}")]
    Sign(String),

    #[error("verifica della firma fallita: {0}")]
    Verify(String),
}

fn io_error(path: &Path, source: std::io::Error) -> ToolError {
    ToolError::Io {
        path: path.display().to_string(),
        source,
    }
}

fn read_key_bytes(path: &Path) -> Result<[u8; 32], ToolError> {
    let bytes = std::fs::read(path).map_err(|source| io_error(path, source))?;
    let found = bytes.len();
    bytes.try_into().map_err(|_| ToolError::InvalidKeyLength {
        path: path.display().to_string(),
        found,
    })
}

/// Scrive `bytes` in un file nuovo con i permessi indicati. Fallisce se il
/// file esiste già: una chiave non viene mai sovrascritta.
fn write_new_file(path: &Path, bytes: &[u8], mode: u32) -> Result<(), ToolError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                ToolError::AlreadyExists(path.display().to_string())
            } else {
                io_error(path, source)
            }
        })?;
    file.write_all(bytes)
        .map_err(|source| io_error(path, source))
}

fn encode_public_key(public: &[u8; 32]) -> String {
    use base64::Engine;

    base64::engine::general_purpose::STANDARD.encode(public)
}

/// Genera una coppia di chiavi ed25519. Scrive la privata (32 byte, `0600`)
/// e la pubblica (32 byte, `0644`) e ritorna la pubblica in base64 standard,
/// il formato di `platform_config.public_keys`.
pub fn generate_key_pair(private_path: &Path, public_path: &Path) -> Result<String, ToolError> {
    if public_path.exists() {
        return Err(ToolError::AlreadyExists(public_path.display().to_string()));
    }

    let secret: [u8; 32] = random_bytes();
    let signing_key = SigningKey::from_bytes(&secret);
    let public = signing_key.verifying_key().to_bytes();

    write_new_file(private_path, &secret, 0o600)?;
    // La privata l'ha creata questa chiamata: se la pubblica non si scrive,
    // la privata non deve restare orfana. Un errore di rimozione si ignora.
    if let Err(error) = write_new_file(public_path, &public, 0o644) {
        let _ = std::fs::remove_file(private_path);
        // La pubblica si rimuove solo se non esisteva già (AlreadyExists
        // significa file preesistente, da non toccare).
        if !matches!(error, ToolError::AlreadyExists(_)) {
            let _ = std::fs::remove_file(public_path);
        }
        return Err(error);
    }

    Ok(encode_public_key(&public))
}

/// Deriva dalla chiave privata in `private_path` la chiave pubblica in base64
/// standard, il formato di `platform_config.public_keys` e dei default di
/// `install.sh`. Non scrive nulla.
pub fn public_key_base64(private_path: &Path) -> Result<String, ToolError> {
    let signing_key = SigningKey::from_bytes(&read_key_bytes(private_path)?);
    Ok(encode_public_key(&signing_key.verifying_key().to_bytes()))
}

/// Firma `tarball` sul posto. Scrive la versione firmata in un file
/// temporaneo accanto all'originale e lo rinomina: un errore a metà lascia
/// intatto il tarball non firmato.
pub fn sign_tarball(private_path: &Path, tarball: &Path) -> Result<(), ToolError> {
    let signing_key = SigningKey::from_bytes(&read_key_bytes(private_path)?);

    let mut input = std::fs::File::open(tarball).map_err(|source| io_error(tarball, source))?;
    let mut tmp_name = tarball.as_os_str().to_os_string();
    tmp_name.push(".signing.tmp");
    let tmp_path = std::path::PathBuf::from(tmp_name);

    let mut sign = || -> Result<(), ToolError> {
        // Un residuo (anche un symlink) si rimuove, poi si crea un file
        // nuovo: `create_new` non segue symlink e non riusa file esistenti.
        match std::fs::remove_file(&tmp_path) {
            Ok(()) => {}
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(io_error(&tmp_path, source)),
        }
        let mut output = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|source| io_error(&tmp_path, source))?;
        zipsign_api::sign::copy_and_sign_tar(
            &mut input,
            &mut output,
            std::slice::from_ref(&signing_key),
            None,
        )
        .map_err(|error| ToolError::Sign(error.to_string()))?;
        output
            .sync_all()
            .map_err(|source| io_error(&tmp_path, source))?;
        let permissions = input
            .metadata()
            .map_err(|source| io_error(tarball, source))?
            .permissions();
        std::fs::set_permissions(&tmp_path, permissions)
            .map_err(|source| io_error(&tmp_path, source))?;
        std::fs::rename(&tmp_path, tarball).map_err(|source| io_error(tarball, source))
    };

    let result = sign();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Verifica la firma di `tarball` con la chiave pubblica in `public_path`,
/// con la stessa funzione usata dall'updater.
pub fn verify_tarball(public_path: &Path, tarball: &Path) -> Result<(), ToolError> {
    let verifying_key = VerifyingKey::from_bytes(&read_key_bytes(public_path)?)
        .map_err(|_| ToolError::InvalidPublicKey(public_path.display().to_string()))?;
    let mut file = std::fs::File::open(tarball).map_err(|source| io_error(tarball, source))?;
    zipsign_api::verify::verify_tar(&mut file, &[verifying_key], None)
        .map(|_| ())
        .map_err(|error| ToolError::Verify(error.to_string()))
}
