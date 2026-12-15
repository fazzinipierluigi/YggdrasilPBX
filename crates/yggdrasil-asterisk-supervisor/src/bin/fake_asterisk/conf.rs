//! Lettura della configurazione dei fake di Asterisk: directory di `-C`,
//! `http.conf` e `ari.conf`. Condivisa con `#[path]` dal fake di
//! `yggdrasil-server` (`src/bin/fake_asterisk_lifecycle_test.rs`): un
//! `[[bin]]` di test deve vivere nel crate che lo usa con
//! `env!("CARGO_BIN_EXE_...")`, il parsing no.

use std::path::PathBuf;

/// Directory di configurazione: quella che contiene il file passato con `-C`.
/// È stabile tra i riavvii di uno stesso test e univoca tra test diversi
/// (tempdir separate).
pub fn config_dir() -> Option<PathBuf> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "-C" {
            let config_file = PathBuf::from(args.next()?);
            return config_file.parent().map(|dir| dir.to_path_buf());
        }
    }
    None
}

/// Valore della prima riga `chiave = valore`. Divide sulla prima `=`.
pub fn conf_value(contents: &str, key: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let (found_key, value) = line.split_once('=')?;
        (found_key.trim() == key).then(|| value.trim().to_string())
    })
}

/// Utente e password ARI: prima sezione diversa da `[general]` e la sua
/// riga `password = ...`.
pub fn ari_credentials(contents: &str) -> Option<(String, String)> {
    let mut user: Option<String> = None;
    for line in contents.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            if name != "general" && user.is_none() {
                user = Some(name.to_string());
            }
            continue;
        }
        if let Some(user) = &user
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "password"
        {
            return Some((user.clone(), value.trim().to_string()));
        }
    }
    None
}
