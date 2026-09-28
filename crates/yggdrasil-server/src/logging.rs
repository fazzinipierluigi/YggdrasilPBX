//! Layer di logging strutturato di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-28-observability-logging-design.md`.
//!
//! [`ReopenableFileWriter`] è il writer condiviso dietro il subscriber
//! `tracing`: un `Arc<Mutex<File>>` che [`ReopenableFileWriter::reopen`] può
//! sostituire a runtime (chiamato dal task `SIGHUP`, vedi
//! `spawn_sighup_reopen_task`), così che logrotate in modalità `create`
//! (rinomina il file corrente, ne crea uno vuoto allo stesso path) non lasci
//! il processo a scrivere indefinitamente nel file ormai rinominato.

// `mod logging;` è ancora privato (Task 5 lo renderà `pub`), quindi nulla
// fuori da questo file può ancora costruire `ReopenableFileWriter`: finché
// il Task 3 non lo collega al subscriber, clippy lo segnalerebbe come dead
// code. Rimuovere questo allow quando `logging` diventa `pub`.
#![allow(dead_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct ReopenableFileWriter {
    inner: Arc<Mutex<File>>,
    path: PathBuf,
}

impl ReopenableFileWriter {
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(file)),
            path: path.to_path_buf(),
        })
    }

    pub fn reopen(&self) -> io::Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        // Il mutex può essere "avvelenato" solo se un writer precedente ha
        // panicato mentre lo teneva — non può accadere qui (nessun codice
        // fallibile viene eseguito mentre il lock è tenuto), ma recuperare
        // invece di propagare il panico è comunque l'idioma standard: non
        // panica mai, a differenza di `.unwrap()`.
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = file;
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for ReopenableFileWriter {
    // `tracing-subscriber` non implementa `MakeWriter` per `Arc<Mutex<W>>`
    // direttamente, solo per `Mutex<W>` (e per `Arc<W>` quando `&W:
    // io::Write`, che non è il caso di `Mutex<File>`). `Arc::deref`
    // porta la resolution del metodo fino a `Mutex<File>`, che implementa
    // `MakeWriter`.
    type Writer = <Mutex<File> as tracing_subscriber::fmt::writer::MakeWriter<'a>>::Writer;

    fn make_writer(&'a self) -> Self::Writer {
        self.inner.make_writer()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write as _};

    #[test]
    fn open_creates_missing_nested_parent_directories() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("a").join("b").join("yggdrasil.log");

        let writer = ReopenableFileWriter::open(&path).unwrap();
        drop(writer);

        assert!(path.exists());
    }

    #[test]
    fn writes_land_in_the_file() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        writeln!(writer.inner.lock().unwrap(), "riga di prova").unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "riga di prova\n");
    }

    #[test]
    fn reopen_after_external_rename_targets_a_fresh_file_at_the_same_path() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();
        writeln!(writer.inner.lock().unwrap(), "prima della rotazione").unwrap();

        let rotated_path = base.path().join("yggdrasil.log.1");
        std::fs::rename(&path, &rotated_path).unwrap();

        writer.reopen().unwrap();
        writeln!(writer.inner.lock().unwrap(), "dopo la rotazione").unwrap();

        let rotated_content = std::fs::read_to_string(&rotated_path).unwrap();
        assert_eq!(rotated_content, "prima della rotazione\n");
        let new_content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(new_content, "dopo la rotazione\n");
    }

    #[test]
    fn reopen_fails_cleanly_when_the_whole_directory_is_gone() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        std::fs::remove_dir_all(base.path()).unwrap();

        let result = writer.reopen();
        assert!(result.is_err());
    }

    #[test]
    fn concurrent_writes_survive_a_concurrent_reopen_without_corrupting_lines() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        let writer_handles: Vec<_> = (0..4)
            .map(|thread_id| {
                let writer = writer.clone();
                std::thread::spawn(move || {
                    for line in 0..50 {
                        let mut guard = writer.inner.lock().unwrap();
                        writeln!(guard, "thread-{thread_id}-riga-{line}").unwrap();
                    }
                })
            })
            .collect();

        let reopen_writer = writer.clone();
        let reopen_handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            reopen_writer.reopen().unwrap();
        });

        for handle in writer_handles {
            handle.join().unwrap();
        }
        reopen_handle.join().unwrap();

        let mut content = String::new();
        File::open(&path)
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        // Ogni riga scritta DOPO il reopen è in questo file; quelle PRIMA
        // sono finite nel file (mai rinominato in questo test, il reopen
        // riapre semplicemente lo stesso path) — la proprietà che conta è
        // che ogni riga presente sia completa e ben formata, mai troncata
        // o interlacciata con un'altra.
        for line in content.lines() {
            assert!(
                line.starts_with("thread-") && line.contains("-riga-"),
                "riga corrotta o interlacciata: {line:?}"
            );
        }
    }
}
