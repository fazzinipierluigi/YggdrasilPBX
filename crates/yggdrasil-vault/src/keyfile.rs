//! File della chiave maestra (spec §9.2): `<data_dir>/vault/master.key`,
//! cartella 0700, file 0600, una riga
//! `yggdrasil-vault-key v1 <key_version> <base64 standard di 32 byte>`.

use crate::crypto::{KEY_LEN, KEY_VERSION, MasterKey};
use crate::error::VaultError;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const PREFIX: &str = "yggdrasil-vault-key";
const FORMAT: &str = "v1";

/// Percorso del file della chiave sotto la cartella dati.
pub fn key_path(data_dir: &Path) -> PathBuf {
    data_dir.join("vault").join("master.key")
}

/// Legge la chiave: `None` se il file non c'è; una riga malformata, di un
/// formato o di una versione sconosciuti è [`VaultError::KeyFileInvalid`].
pub fn read_key(path: &Path) -> Result<Option<MasterKey>, VaultError> {
    let text = match fs::read(path) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(VaultError::Io(error)),
    };
    parse_key(&text).map(Some)
}

/// Legge la chiave dal contenuto di un file (ad esempio il membro di un
/// archivio di backup, che non passa dal disco). Formato malformato o
/// sconosciuto: [`VaultError::KeyFileInvalid`].
pub fn parse_key(content: &[u8]) -> Result<MasterKey, VaultError> {
    let text = std::str::from_utf8(content).map_err(|_| VaultError::KeyFileInvalid)?;
    let mut parts = text.split_whitespace();
    let (Some(prefix), Some(format), Some(version), Some(encoded), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(VaultError::KeyFileInvalid);
    };
    if prefix != PREFIX || format != FORMAT || version != KEY_VERSION.to_string() {
        return Err(VaultError::KeyFileInvalid);
    }
    let raw = Zeroizing::new(
        STANDARD
            .decode(encoded)
            .map_err(|_| VaultError::KeyFileInvalid)?,
    );
    let bytes: [u8; KEY_LEN] = raw
        .as_slice()
        .try_into()
        .map_err(|_| VaultError::KeyFileInvalid)?;
    Ok(MasterKey::from_bytes(bytes))
}

/// Scrive la chiave: cartella 0700, file temporaneo 0600 accanto alla
/// destinazione, `fsync`, `rename`, `fsync` della cartella. Sostituisce un
/// file già presente.
pub fn write_key(path: &Path, key: &MasterKey) -> Result<(), VaultError> {
    let dir = path.parent().ok_or_else(|| {
        VaultError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "percorso della chiave senza cartella",
        ))
    })?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;

    let line = Zeroizing::new(format!(
        "{PREFIX} {FORMAT} {KEY_VERSION} {}\n",
        STANDARD.encode(key.as_bytes())
    ));
    let tmp = dir.join("master.key.tmp");
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(VaultError::Io(error)),
    }
    let written = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(line.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(written?)
}

/// Il file ha permessi esattamente 0600 e appartiene all'utente che esegue il
/// processo (euid).
pub fn key_file_mode_ok(path: &Path) -> io::Result<bool> {
    let meta = fs::metadata(path)?;
    let euid = rustix::process::geteuid().as_raw();
    Ok(meta.permissions().mode() & 0o777 == 0o600 && meta.uid() == euid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{KEY_LEN, MasterKey};
    use crate::error::VaultError;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keyfile_roundtrip_and_modes() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(dir.path());
        assert_eq!(path, dir.path().join("vault").join("master.key"));
        let key = MasterKey::from_bytes([9u8; KEY_LEN]);
        write_key(&path, &key).unwrap();

        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
        assert!(key_file_mode_ok(&path).unwrap());

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("yggdrasil-vault-key v1 1 "), "{text}");
        assert!(text.ends_with('\n'));
        assert_eq!(text.lines().count(), 1);

        let back = read_key(&path).unwrap().unwrap();
        assert_eq!(back.as_bytes(), key.as_bytes());

        // Nessun file temporaneo resta accanto alla chiave.
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("master.key")]);
    }

    #[test]
    fn write_key_replaces_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(dir.path());
        write_key(&path, &MasterKey::from_bytes([1u8; KEY_LEN])).unwrap();
        write_key(&path, &MasterKey::from_bytes([2u8; KEY_LEN])).unwrap();
        assert_eq!(
            read_key(&path).unwrap().unwrap().as_bytes(),
            &[2u8; KEY_LEN]
        );
    }

    #[test]
    fn key_file_mode_ok_rejects_wider_modes() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(dir.path());
        write_key(&path, &MasterKey::from_bytes([1u8; KEY_LEN])).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(!key_file_mode_ok(&path).unwrap());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
        assert!(!key_file_mode_ok(&path).unwrap());
    }

    #[test]
    fn keyfile_invalid_lines() {
        use base64::Engine;
        use base64::engine::general_purpose::STANDARD;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("master.key");
        let good = STANDARD.encode([3u8; KEY_LEN]);
        let short = STANDARD.encode([3u8; 31]);
        let cases = [
            "yggdrasil-vault-key v1 1 %%%non-base64%%%\n".to_string(),
            format!("yggdrasil-vault-key v1 1 {short}\n"),
            format!("yggdrasil-vault-key v2 1 {good}\n"),
            format!("yggdrasil-vault-key v1 2 {good}\n"),
            format!("altro-formato v1 1 {good}\n"),
            format!("yggdrasil-vault-key v1 1 {good} extra\n"),
            String::new(),
        ];
        for text in cases {
            std::fs::write(&path, &text).unwrap();
            assert!(
                matches!(read_key(&path), Err(VaultError::KeyFileInvalid)),
                "{text:?}"
            );
        }
        // La riga corretta, invece, si legge (anche senza il `\n` finale).
        std::fs::write(&path, format!("yggdrasil-vault-key v1 1 {good}")).unwrap();
        assert!(read_key(&path).unwrap().is_some());
    }

    #[test]
    fn missing_keyfile_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_key(&key_path(dir.path())).unwrap().is_none());
    }
}
