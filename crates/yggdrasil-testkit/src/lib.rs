//! MongoDB per i test del workspace.
//!
//! Prima ogni test avviava il proprio container con testcontainers: oltre 700
//! avvii per una suite completa, dockerd saturo e container orfani. Ora i test
//! prendono in prestito un'istanza da un pool persistente, avviato una volta
//! sola da `packaging/dev/mongo-pool.sh start`:
//!
//! - ogni istanza ha un file di lucchetto; il test la tiene con un `flock`
//!   esclusivo finché vive il [`MongoLease`] (anche fra processi diversi:
//!   nextest, agenti in parallelo, worktree);
//! - all'acquisizione tutti i database dell'istanza, tranne quelli di sistema,
//!   vengono cancellati: il test parte da un server vuoto, come con un
//!   container nuovo;
//! - il numero di istanze fa da tetto ai MongoDB attivi, qualunque sia il
//!   numero di test in parallelo.
//!
//! Senza pool (file `slots` assente) o con `YGG_TEST_MONGO=container` si torna
//! a un container testcontainers per test.

/// Database dei test degli script (PostgreSQL, MySQL, MariaDB, SQL Server,
/// MongoDB in replica set): pool `packaging/dev/db-pool.sh`.
pub mod db;

/// Per i test che hanno bisogno di un container con una configurazione
/// propria (per esempio MongoDB con autenticazione).
pub use testcontainers_modules;

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, flock};
use testcontainers_modules::mongo::Mongo;
use testcontainers_modules::testcontainers::{ContainerAsync, runners::AsyncRunner};

/// Cartella del pool predefinita; `YGG_TEST_MONGO_POOL` la sostituisce. Deve
/// coincidere con `POOL_DIR` di `packaging/dev/mongo-pool.sh`.
pub const DEFAULT_POOL_DIR: &str = "/tmp/yggdrasil-mongo-pool";

/// Attesa massima di un'istanza libera prima di arrendersi.
const LEASE_WAIT: Duration = Duration::from_secs(600);

/// Database che MongoDB crea da sé e che la pulizia non tocca.
const SYSTEM_DATABASES: [&str; 3] = ["admin", "config", "local"];

/// Un MongoDB vuoto, riservato al test finché il valore vive.
pub struct MongoLease {
    uri: String,
    _hold: Hold,
}

enum Hold {
    /// Lucchetto dell'istanza del pool: si libera alla chiusura del file.
    Pool(#[allow(dead_code)] File),
    /// Container proprio del test, rimosso al drop.
    Container(#[allow(dead_code)] Box<ContainerAsync<Mongo>>),
}

impl MongoLease {
    /// URI dell'istanza, con `/` finale (`mongodb://host:porta/`).
    pub fn uri(&self) -> &str {
        &self.uri
    }

    /// `true` se l'istanza viene dal pool persistente.
    pub fn is_pooled(&self) -> bool {
        matches!(self._hold, Hold::Pool(_))
    }
}

fn pool_dir() -> PathBuf {
    std::env::var_os("YGG_TEST_MONGO_POOL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_POOL_DIR))
}

/// URI delle istanze del pool, una per riga del file `slots`; `None` se il
/// pool non è avviato o se `YGG_TEST_MONGO=container`.
fn pool_slots() -> Option<(PathBuf, Vec<String>)> {
    if std::env::var("YGG_TEST_MONGO").as_deref() == Ok("container") {
        return None;
    }
    let dir = pool_dir();
    let text = std::fs::read_to_string(dir.join("slots")).ok()?;
    let slots: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    (!slots.is_empty()).then_some((dir, slots))
}

/// Prende il lucchetto di un'istanza libera, aspettando se sono tutte
/// occupate. Bloccante: va chiamata fuori dal runtime (`spawn_blocking`).
fn acquire_slot(dir: PathBuf, slots: Vec<String>) -> (File, String) {
    let deadline = Instant::now() + LEASE_WAIT;
    // Partenza diversa per ogni processo: meno contesa sulle prime istanze.
    let start = std::process::id() as usize;
    loop {
        for offset in 0..slots.len() {
            let index = (start + offset) % slots.len();
            let path = dir.join(format!("slot-{index}.lock"));
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
                .unwrap_or_else(|e| panic!("lucchetto del pool {}: {e}", path.display()));
            if flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok() {
                return (file, slots[index].clone());
            }
        }
        assert!(
            Instant::now() < deadline,
            "nessuna istanza libera nel pool MongoDB dopo {LEASE_WAIT:?} ({} istanze)",
            slots.len()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Cancella tutti i database non di sistema: il test trova un server vuoto.
async fn wipe(uri: &str) {
    let options = format!("{uri}?serverSelectionTimeoutMS=5000");
    let client = mongodb::Client::with_uri_str(&options)
        .await
        .unwrap_or_else(|e| panic!("client del pool MongoDB {uri}: {e}"));
    let names = client.list_database_names().await.unwrap_or_else(|e| {
        panic!(
            "il pool MongoDB non risponde su {uri} ({e}): \
             riavviarlo con packaging/dev/mongo-pool.sh start"
        )
    });
    for name in names {
        if !SYSTEM_DATABASES.contains(&name.as_str()) {
            client
                .database(&name)
                .drop()
                .await
                .unwrap_or_else(|e| panic!("cancellazione del database {name}: {e}"));
        }
    }
}

/// Un MongoDB vuoto per il test: dal pool se avviato, altrimenti un container.
pub async fn mongo() -> MongoLease {
    if let Some((dir, slots)) = pool_slots() {
        let (file, uri) = tokio::task::spawn_blocking(move || acquire_slot(dir, slots))
            .await
            .expect("attesa di un'istanza del pool MongoDB");
        wipe(&uri).await;
        return MongoLease {
            uri,
            _hold: Hold::Pool(file),
        };
    }
    let container = Mongo::default()
        .start()
        .await
        .expect("avvio container MongoDB per i test");
    let host = container
        .get_host()
        .await
        .expect("host del container MongoDB");
    let port = container
        .get_host_port_ipv4(27017)
        .await
        .expect("porta del container MongoDB");
    MongoLease {
        uri: format!("mongodb://{host}:{port}/"),
        _hold: Hold::Container(Box::new(container)),
    }
}

/// Porta TCP libera su `127.0.0.1`. Il sistema operativo può riassegnare una
/// porta appena rilasciata: il registro evita che due test dello stesso
/// processo ricevano la stessa porta (`BTreeSet` perché `HashSet::new` non è
/// `const`).
pub fn free_port() -> u16 {
    static HANDED_OUT: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("porta libera per il test")
            .local_addr()
            .expect("indirizzo del listener di prova")
            .port();
        if HANDED_OUT
            .lock()
            .expect("registro delle porte")
            .insert(port)
        {
            return port;
        }
    }
}

/// Con `autotests = false` cargo ignora in silenzio un file `tests/<nome>.rs`
/// che non sia dichiarato in `Cargo.toml`: ogni file di test va aggiunto come
/// modulo del binario `tests/it/main.rs` (`main_rs` ne è il testo) o, solo per
/// ragioni precise, come `[[test]]` (`separate`). Fa fallire il test con
/// l'elenco dei file che nessun binario compila.
pub fn assert_all_test_files_compiled(manifest_dir: &Path, main_rs: &str, separate: &[&str]) {
    let tests = manifest_dir.join("tests");
    let mut missing = Vec::new();
    for (dir, allowed) in [(tests.clone(), separate), (tests.join("it"), &["main"][..])] {
        for entry in std::fs::read_dir(&dir).expect("cartella dei test") {
            let path = entry.expect("voce della cartella dei test").path();
            if path.extension().is_some_and(|e| e == "rs") {
                let stem = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .expect("nome del file di test")
                    .to_owned();
                let declared = dir != tests && main_rs.contains(&format!("mod {stem};"));
                if !allowed.contains(&stem.as_str()) && !declared {
                    missing.push(path.display().to_string());
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "file di test non compilati: {missing:?}"
    );
}
