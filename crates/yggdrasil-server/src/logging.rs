//! Layer di logging strutturato di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-28-observability-logging-design.md`.
//!
//! [`ReopenableFileWriter`] è il writer condiviso dietro il subscriber
//! `tracing`: un `Arc<Mutex<File>>` che [`ReopenableFileWriter::reopen`] può
//! sostituire a runtime (chiamato dal task `SIGHUP`, vedi
//! `spawn_sighup_reopen_task`), così che logrotate in modalità `create`
//! (rinomina il file corrente, ne crea uno vuoto allo stesso path) non lasci
//! il processo a scrivere indefinitamente nel file ormai rinominato.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

// Serve per `.with_filter(...)` su `fmt::Layer`, che è un metodo del trait
// `Layer` (non inerente al tipo): senza questo import in scope, il
// compilatore non lo trova (vedi anche `tracing_subscriber::layer::SubscriberExt`,
// importato localmente nel test che costruisce il subscriber di prova).
use tracing_subscriber::Layer as _;

#[derive(Clone)]
pub struct ReopenableFileWriter {
    inner: Arc<Mutex<File>>,
    path: PathBuf,
}

impl ReopenableFileWriter {
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            // Solo se la directory non esiste ancora: se esiste già, i suoi
            // permessi sono una scelta deliberata di chi l'ha creata (un
            // pacchetto, un amministratore, o — nei test — un fixture che
            // verifica il percorso fail-closed rendendola deliberatamente
            // non scrivibile) e non vanno sovrascritti qui. Restringere solo
            // la directory che stiamo creando noi ora basta a risolvere il
            // problema originale (permessi di default dell'umask su una
            // directory nuova), senza rischiare di allargare i permessi di
            // una directory preesistente più restrittiva.
            let parent_already_existed = parent.exists();
            std::fs::create_dir_all(parent)?;
            if !parent_already_existed {
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))?;
            }
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o640))?;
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
        // Riporta il file a 0640 anche se è stato ricreato da un terzo
        // (es. logrotate in modalità `create`, che potrebbe crearlo con
        // permessi diversi prima che questo processo lo riapra).
        std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o640))?;
        // Il mutex può essere "avvelenato" solo se un writer precedente ha
        // panicato mentre lo teneva — non può accadere qui (nessun codice
        // fallibile viene eseguito mentre il lock è tenuto), ma recuperare
        // invece di propagare il panico è comunque l'idioma standard: non
        // panica mai, a differenza di `.unwrap()`.
        let mut guard = crate::util::lock_unpoisoned(&self.inner);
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

type FmtWriterLayer = tracing_subscriber::fmt::Layer<
    tracing_subscriber::Registry,
    tracing_subscriber::fmt::format::DefaultFields,
    tracing_subscriber::fmt::format::Format,
    tracing_subscriber::fmt::writer::BoxMakeWriter,
>;

type ReloadableLayer = tracing_subscriber::filter::Filtered<
    FmtWriterLayer,
    tracing::level_filters::LevelFilter,
    tracing_subscriber::Registry,
>;

/// Handle per sostituire, a runtime e dopo il primo `set_global_default`,
/// sia il writer sia il livello minimo del subscriber reale. Usa
/// `Handle::modify`, non `Handle::reload`: quest'ultimo non supporta un
/// layer `Filtered` (il tipo prodotto da `.with_filter(...)`) — vedi la
/// nota nella documentazione di `tracing_subscriber::reload::Handle::reload`,
/// verificata contro la sorgente di `tracing-subscriber` 0.3.23.
pub struct LoggingHandle {
    handle: tracing_subscriber::reload::Handle<ReloadableLayer, tracing_subscriber::Registry>,
}

impl LoggingHandle {
    /// Sostituisce ATOMICAMENTE writer e livello. In pratica, nel percorso
    /// di produzione, questo fallisce solo se lo stato del layer avvolto da
    /// `reload::Layer` non esiste più (subscriber droppato) — non può
    /// accadere qui, perché il subscriber globale registrato in `main.rs`
    /// vive per tutta la durata del processo.
    pub fn switch_to_file(
        &self,
        writer: ReopenableFileWriter,
        level: tracing::level_filters::LevelFilter,
    ) -> Result<(), tracing_subscriber::reload::Error> {
        self.handle.modify(|filtered| {
            *filtered.inner_mut() = tracing_subscriber::fmt::layer()
                .with_writer(tracing_subscriber::fmt::writer::BoxMakeWriter::new(writer))
                .with_ansi(false);
            *filtered.filter_mut() = level;
        })
    }
}

fn build_bootstrap_layer_with_writer<W>(
    writer: W,
    level: tracing::level_filters::LevelFilter,
) -> (
    tracing_subscriber::reload::Layer<ReloadableLayer, tracing_subscriber::Registry>,
    LoggingHandle,
)
where
    W: for<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> + Send + Sync + 'static,
{
    let bootstrap = tracing_subscriber::fmt::layer()
        .with_writer(tracing_subscriber::fmt::writer::BoxMakeWriter::new(writer))
        .with_ansi(false)
        .with_filter(level);
    let (layer, handle) = tracing_subscriber::reload::Layer::new(bootstrap);
    (layer, LoggingHandle { handle })
}

/// Filtro dei driver che scrivono nel log testi del database: `tiberius`
/// (SQL Server) registra a `ERROR` il messaggio d'errore del server (che
/// può ripetere valori, utente e password: «Login failed for user», chiave
/// doppia) e a `TRACE` le righe lette; `fast_socks5` (il client SOCKS5 del
/// driver di MongoDB, con `log`, che arriva qui dal ponte di
/// `tracing-log`) scrive a `INFO` e `DEBUG` l'host di ogni `CONNECT` e i
/// pacchetti del saluto, credenziali del ponte comprese; `tokio_postgres`
/// (con `log`, come sopra) scrive a `INFO` ogni NOTICE del server (testo
/// scelto dal database, anche con dati o l'utente) e a `DEBUG` il testo SQL
/// dello script. Nessun loro evento arriva al log (§20.2 e Riservatezza
/// della spec dei database): i codici e i messaggi mascherati li scrive il
/// mediatore. `mysql_async` (feature `tracing`, con il testo d'errore del
/// server) e `mongodb` (feature `log` e `tracing-unstable`, con host e
/// comandi) oggi non scrivono nel log perché quelle feature sono spente:
/// sono filtrati lo stesso, così accenderle per errore non basta.
pub fn without_driver_text()
-> tracing_subscriber::filter::FilterFn<fn(&tracing::Metadata<'_>) -> bool> {
    fn allowed(meta: &tracing::Metadata<'_>) -> bool {
        !is_driver_target(meta.target())
    }
    tracing_subscriber::filter::FilterFn::new(allowed as fn(&tracing::Metadata<'_>) -> bool)
}

/// Il bersaglio di un evento di un driver escluso dal log.
pub fn is_driver_target(target: &str) -> bool {
    [
        "tiberius",
        "fast_socks5",
        "tokio_postgres",
        "mysql_async",
        "mongodb",
    ]
    .iter()
    .any(|driver| target == *driver || target.starts_with(&format!("{driver}::")))
}

/// Costruisce il layer di bootstrap reale (su stderr) usato da `main.rs`
/// prima che `config.toml` sia letto — vedi `spawn_sighup_reopen_task` e
/// `LoggingHandle::switch_to_file` per la fase successiva.
pub fn build_bootstrap_layer() -> (
    tracing_subscriber::reload::Layer<ReloadableLayer, tracing_subscriber::Registry>,
    LoggingHandle,
) {
    build_bootstrap_layer_with_writer(std::io::stderr, tracing::level_filters::LevelFilter::INFO)
}

/// Avvia un task che vive per tutta la durata del processo: ad ogni
/// `SIGHUP` ricevuto, riapre `writer` allo stesso path (vedi
/// `ReopenableFileWriter::reopen`). Indipendente da qualunque
/// `CancellationToken` di shutdown — un `SIGHUP` non termina mai il
/// processo qui, lo fa solo riaprire il file di log.
pub fn spawn_sighup_reopen_task(writer: ReopenableFileWriter) {
    let mut stream = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
        Ok(stream) => stream,
        Err(error) => {
            tracing::error!(
                "impossibile installare il gestore SIGHUP: {error} — il processo terminerà al prossimo SIGHUP reale invece di riaprire il file di log"
            );
            return;
        }
    };
    tokio::spawn(async move {
        loop {
            if stream.recv().await.is_none() {
                break;
            }
            if let Err(error) = writer.reopen() {
                tracing::error!("errore nel riaprire il file di log dopo SIGHUP: {error}");
            }
        }
    });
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
    fn open_creates_file_and_parent_directory_with_restrictive_permissions() {
        let base = tempfile::tempdir().unwrap();
        let parent = base.path().join("logs");
        let path = parent.join("yggdrasil.log");

        let writer = ReopenableFileWriter::open(&path).unwrap();
        drop(writer);

        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let dir_mode = std::fs::metadata(&parent).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o640, "il file di log deve avere permessi 0640");
        assert_eq!(
            dir_mode, 0o750,
            "la directory del file di log deve avere permessi 0750"
        );
    }

    #[test]
    fn reopen_restores_restrictive_permissions_on_the_new_file() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        let rotated_path = base.path().join("yggdrasil.log.1");
        std::fs::rename(&path, &rotated_path).unwrap();

        writer.reopen().unwrap();

        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            file_mode, 0o640,
            "il file ricreato da reopen() deve avere permessi 0640"
        );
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

        let reopen_writer = writer;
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

    #[derive(Clone, Default)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn contents(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl io::Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for SharedBuffer {
        type Writer = Self;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn driver_text_never_reaches_the_log() {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;

        for (target, driver) in [
            ("tiberius", true),
            ("tiberius::tds::stream::token", true),
            ("tiberius_x", false),
            ("tiberiusx", false),
            ("yggdrasil_server::scripts::db::mssql", false),
            ("fast_socks5", true),
            ("fast_socks5::client", true),
            ("fast_socks5x", false),
            ("yggdrasil_server::scripts::db::bridge", false),
            ("tokio_postgres", true),
            ("tokio_postgres::connection", true),
            ("tokio_postgres_x", false),
            ("yggdrasil_server::scripts::db::pg", false),
            ("mysql_async", true),
            ("mysql_async::conn", true),
            ("mongodb", true),
            ("mongodb::connection", true),
            ("mongodbx", false),
        ] {
            assert_eq!(is_driver_target(target), driver, "{target}");
        }
        let buffer = SharedBuffer::default();
        let (layer, handle) = build_bootstrap_layer_with_writer(
            buffer.clone(),
            tracing::level_filters::LevelFilter::TRACE,
        );
        let subscriber =
            tracing_subscriber::registry().with(layer.with_filter(without_driver_text()));
        let _guard = tracing::subscriber::set_default(subscriber);
        tracing::error!(target: "tiberius::tds", "Login failed for user 'segreto'");
        tracing::trace!(target: "tiberius", "riga del driver");
        // Il NOTICE di PostgreSQL arriva da `log` a `INFO` con il bersaglio
        // del modulo del driver.
        tracing::info!(target: "tokio_postgres::connection", "NOTICE: segreto dal server");
        tracing::debug!(target: "tokio_postgres::prepare", "preparing query s0: SELECT 'segreto'");
        tracing::error!(target: "mysql_async::conn", "Access denied for user 'segreto'");
        tracing::debug!(target: "mongodb::connection", "comando con segreto");
        tracing::warn!(target: "yggdrasil_server::scripts::db", "nostro avviso");
        // Il filtro vale anche dopo il passaggio al file (è fuori dal layer
        // ricaricabile).
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let file_writer = ReopenableFileWriter::open(&path).unwrap();
        handle
            .switch_to_file(file_writer, tracing::level_filters::LevelFilter::TRACE)
            .unwrap();
        tracing::error!(target: "tiberius::tds", "Login failed for user 'segreto'");
        tracing::info!(target: "tokio_postgres::connection", "NOTICE: segreto dal server");
        tracing::warn!(target: "yggdrasil_server::scripts::db", "avviso nel file");
        let text = buffer.contents();
        assert!(text.contains("nostro avviso"), "{text}");
        assert!(
            !text.contains("segreto") && !text.contains("riga del driver"),
            "{text}"
        );
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(file.contains("avviso nel file"), "{file}");
        assert!(!file.contains("segreto"), "{file}");
    }

    #[test]
    fn switch_to_file_moves_subsequent_writes_and_applies_the_new_level() {
        use tracing_subscriber::layer::SubscriberExt as _;

        let bootstrap_buffer = SharedBuffer::default();
        let (layer, handle) = build_bootstrap_layer_with_writer(
            bootstrap_buffer.clone(),
            tracing::level_filters::LevelFilter::INFO,
        );
        let subscriber = tracing_subscriber::registry().with(layer);
        let _guard = tracing::subscriber::set_default(subscriber);

        tracing::info!("prima dello switch, va nel buffer di bootstrap");
        assert!(bootstrap_buffer.contents().contains("prima dello switch"));

        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let file_writer = ReopenableFileWriter::open(&path).unwrap();
        handle
            .switch_to_file(file_writer, tracing::level_filters::LevelFilter::WARN)
            .unwrap();

        let buffer_len_before = bootstrap_buffer.contents().len();
        tracing::info!(
            "dopo lo switch, un evento INFO deve essere filtrato dal nuovo livello WARN"
        );
        tracing::error!("dopo lo switch, un evento ERROR deve apparire nel file");

        assert_eq!(
            bootstrap_buffer.contents().len(),
            buffer_len_before,
            "nessuna nuova scrittura deve raggiungere il buffer di bootstrap dopo lo switch"
        );
        let file_content = std::fs::read_to_string(&path).unwrap();
        assert!(!file_content.contains("un evento INFO deve essere filtrato"));
        assert!(file_content.contains("un evento ERROR deve apparire nel file"));
    }

    #[test]
    fn switch_to_file_never_writes_ansi_escape_codes() {
        use tracing_subscriber::layer::SubscriberExt as _;

        let bootstrap_buffer = SharedBuffer::default();
        let (layer, handle) = build_bootstrap_layer_with_writer(
            bootstrap_buffer,
            tracing::level_filters::LevelFilter::INFO,
        );
        let subscriber = tracing_subscriber::registry().with(layer);
        let _guard = tracing::subscriber::set_default(subscriber);

        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let file_writer = ReopenableFileWriter::open(&path).unwrap();
        handle
            .switch_to_file(file_writer, tracing::level_filters::LevelFilter::INFO)
            .unwrap();

        tracing::error!("evento di errore dopo lo switch, non deve contenere escape ANSI");

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(
            !content.contains('\u{1b}'),
            "il file di log non deve mai contenere il byte di escape ANSI: {content:?}"
        );
    }

    #[tokio::test]
    async fn sighup_triggers_a_reopen_of_the_shared_writer() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();
        writeln!(writer.inner.lock().unwrap(), "prima del segnale").unwrap();

        super::spawn_sighup_reopen_task(writer.clone());
        // dà tempo al task di installare l'handler prima di inviare il
        // segnale — un self-signal a un processo che non ha ancora
        // registrato il gestore verrebbe gestito dall'azione di default
        // (terminazione del processo di test), quindi questa attesa non è
        // opzionale.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let rotated_path = base.path().join("yggdrasil.log.1");
        std::fs::rename(&path, &rotated_path).unwrap();

        // SAFETY: invia SIGHUP al processo corrente (getpid()), un segnale
        // standard verso un PID che possediamo — nessuna precondizione di
        // libc violata.
        unsafe {
            libc::kill(std::process::id() as libc::pid_t, libc::SIGHUP);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        writeln!(writer.inner.lock().unwrap(), "dopo il segnale").unwrap();

        let rotated_content = std::fs::read_to_string(&rotated_path).unwrap();
        assert_eq!(rotated_content, "prima del segnale\n");
        let new_content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(new_content, "dopo il segnale\n");
    }
}
