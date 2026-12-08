//! Installazione della coppia validata in `<config_dir>/tls/` (spec §8.3):
//! cartella `0700`, file `sip-<short>.crt` e `sip-<short>.key` `0600`,
//! scritti in modo atomico (file temporaneo e rinomina). Restano la coppia
//! attiva e la precedente; le altre si cancellano dopo una ricarica riuscita
//! ([`prune`]).
//!
//! Permessi: Asterisk è un processo figlio del servizio
//! (`yggdrasil-asterisk-supervisor`, nessun cambio di utente) e gira con lo
//! stesso utente (`yggdrasil`, `packaging/yggdrasil.service`), come per
//! `pjsip.conf` (`0600`, `config_gen`). Quindi `0600` basta perché Asterisk
//! legga la chiave, e nessun altro utente né gruppo la legge.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use yggdrasil_telephony::sip_tls::{TLS_DIR, cert_file_names};

use super::pair::{ActiveCertInfo, SipTlsPair};

/// Cartella dei file installati.
pub fn tls_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(TLS_DIR)
}

/// `true` se i due file della coppia `short` sono installati.
pub fn is_installed(config_dir: &Path, short: &str) -> bool {
    let (cert, key) = cert_file_names(short);
    let dir = tls_dir(config_dir);
    dir.join(cert).is_file() && dir.join(key).is_file()
}

/// Scrive `contents` in `dir/name` con modo `0600`: file temporaneo nella
/// stessa cartella, `fsync`, rinomina.
fn write_atomic(dir: &Path, name: &str, contents: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let written = file
        .write_all(contents)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    std::fs::rename(&tmp, dir.join(name))
}

/// Scrive i file `sip-<short>.crt/.key`; restituisce l'impronta corta.
pub fn install(
    config_dir: &Path,
    pair: &SipTlsPair,
    info: &ActiveCertInfo,
) -> std::io::Result<String> {
    let dir = tls_dir(config_dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let (cert, key) = cert_file_names(&info.short);
    // La chiave per prima: un certificato senza la sua chiave non serve.
    write_atomic(&dir, &key, pair.key_pem.as_bytes())?;
    write_atomic(&dir, &cert, pair.cert_pem.as_bytes())?;
    Ok(info.short.clone())
}

/// Cancella le coppie installate diverse da `active` e `previous`.
pub fn prune(config_dir: &Path, active: &str, previous: Option<&str>) -> std::io::Result<()> {
    let dir = tls_dir(config_dir);
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(short) = name.strip_prefix("sip-").and_then(|rest| {
            rest.strip_suffix(".crt")
                .or_else(|| rest.strip_suffix(".key"))
        }) else {
            continue;
        };
        if short != active && Some(short) != previous {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::DateTime;

    fn info(short: &str) -> ActiveCertInfo {
        ActiveCertInfo {
            fingerprint: format!("{short}{}", "0".repeat(48)),
            short: short.to_string(),
            subject: "CN=pbx".into(),
            issuer: "CN=pbx".into(),
            sans: vec!["pbx.example".into()],
            not_before: DateTime::now(),
            not_after: DateTime::now(),
        }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn install_writes_private_files_and_prune_keeps_two() {
        let config = tempfile::tempdir().unwrap();
        let pair = SipTlsPair {
            cert_pem: "CERT".into(),
            key_pem: "KEY".into(),
        };
        for short in ["aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb", "cccccccccccccccc"] {
            assert_eq!(install(config.path(), &pair, &info(short)).unwrap(), short);
        }
        let dir = tls_dir(config.path());
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("sip-cccccccccccccccc.key")), 0o600);
        assert_eq!(mode(&dir.join("sip-cccccccccccccccc.crt")), 0o600);
        assert_eq!(
            std::fs::read_to_string(dir.join("sip-cccccccccccccccc.key")).unwrap(),
            "KEY"
        );
        std::fs::write(dir.join("altro.txt"), "x").unwrap();
        prune(config.path(), "cccccccccccccccc", Some("bbbbbbbbbbbbbbbb")).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "altro.txt",
                "sip-bbbbbbbbbbbbbbbb.crt",
                "sip-bbbbbbbbbbbbbbbb.key",
                "sip-cccccccccccccccc.crt",
                "sip-cccccccccccccccc.key",
            ]
        );
        assert!(is_installed(config.path(), "cccccccccccccccc"));
        assert!(!is_installed(config.path(), "aaaaaaaaaaaaaaaa"));
    }
}
