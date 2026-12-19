//! Database dei test degli script (Fase 5, pezzo 6, Ruling P1 del piano).
//!
//! Una istanza persistente per motore, gestita da `packaging/dev/db-pool.sh`
//! (prefisso `yggdrasil-test-db-`, dati su tmpfs, solo `127.0.0.1`). Ogni test
//! chiede il proprio motore con [`DbServer::get`]: se l'istanza manca la
//! avvia con `db-pool.sh ensure <motore>` (lo script prende un `flock`, così
//! due test non la creano insieme), poi crea un database (o, per MongoDB, ne
//! sceglie il nome) a nome casuale che cancella quando il valore cade.
//!
//! Senza docker o senza l'immagine i test **falliscono**: non si saltano.
//! La creazione e la cancellazione passano da `docker exec` con un comando
//! `sh -c` POSIX dentro il container: la password viene dalle variabili
//! d'ambiente del container, ma `sqlcmd -P` e `mongo -p` la espandono negli
//! argomenti del processo, visibili con `ps` sull'host (password solo di
//! prova).

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Cartella del pool predefinita; `YGG_TEST_DB_POOL` la sostituisce. Deve
/// coincidere con `POOL_DIR` di `packaging/dev/db-pool.sh`.
pub const DEFAULT_DB_POOL_DIR: &str = "/tmp/yggdrasil-db-pool";

/// Nome per cui vale il certificato di prova del pool (SAN del certificato
/// generato da `db-pool.sh`, usato oggi da MySQL).
pub const TLS_NAME: &str = "db.yggdrasil.test";

/// Motori del pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestEngine {
    Postgres,
    Mysql,
    Mariadb,
    Mssql,
    Mongo,
}

impl TestEngine {
    /// Nome del motore in `db-pool.sh` e nel file `slots`.
    pub fn name(self) -> &'static str {
        match self {
            TestEngine::Postgres => "postgres",
            TestEngine::Mysql => "mysql",
            TestEngine::Mariadb => "mariadb",
            TestEngine::Mssql => "mssql",
            TestEngine::Mongo => "mongo",
        }
    }

    fn container(self) -> String {
        format!("yggdrasil-test-db-{}", self.name())
    }
}

/// Un database vuoto in un'istanza del pool, cancellato quando il valore cade.
pub struct DbServer {
    engine: TestEngine,
    host: String,
    port: u16,
    user: String,
    password: String,
    database: String,
    admin_uri: String,
}

/// Campi dell'URI di amministrazione scritto da `db-pool.sh` nel file `slots`
/// (`<schema>://<utente>:<password>@<host>:<porta>/…`).
struct SlotUri {
    user: String,
    password: String,
    host: String,
    port: u16,
}

fn parse_slot_uri(uri: &str) -> Option<SlotUri> {
    let (_, rest) = uri.split_once("://")?;
    let (auth, rest) = rest.split_once('@')?;
    let (user, password) = auth.split_once(':')?;
    let authority = rest.split(['/', '?']).next()?;
    let (host, port) = authority.rsplit_once(':')?;
    Some(SlotUri {
        user: user.to_owned(),
        password: password.to_owned(),
        host: host.to_owned(),
        port: port.parse().ok()?,
    })
}

fn pool_dir() -> PathBuf {
    std::env::var_os("YGG_TEST_DB_POOL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DB_POOL_DIR))
}

fn pool_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packaging/dev/db-pool.sh")
}

/// Avvia (se manca) l'istanza del motore e ne restituisce l'URI di
/// amministrazione dal file `slots`.
fn ensure(engine: TestEngine) -> String {
    let status = Command::new(pool_script())
        .args(["ensure", engine.name()])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap_or_else(|e| panic!("db-pool.sh ensure {}: {e}", engine.name()));
    assert!(
        status.success(),
        "db-pool.sh ensure {} non riuscito ({status}): serve docker con l'immagine del motore",
        engine.name()
    );
    let slots = std::fs::read_to_string(pool_dir().join("slots"))
        .unwrap_or_else(|e| panic!("file slots del pool dei database: {e}"));
    slots
        .lines()
        .find_map(|line| {
            let (name, uri) = line.split_once(' ')?;
            (name == engine.name()).then(|| uri.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("nessuna istanza {} nel pool", engine.name()))
}

/// Nome casuale di un database di prova: minuscole, cifre e `_`, valido nei
/// cinque motori senza virgolette.
fn random_name() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    format!(
        "t_{}_{}_{nanos}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Esegue `script` con `sh -c` nel container del motore; `name` arriva come
/// `$1`. Restituisce l'esito e l'errore standard.
fn exec(engine: TestEngine, script: &str, name: &str) -> (bool, String) {
    let output = Command::new("docker")
        .args(["exec", &engine.container(), "sh", "-c", script, "sh", name])
        .output()
        .unwrap_or_else(|e| panic!("docker exec nel container {}: {e}", engine.container()));
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Comando `sh -c` che crea il database `$1` (nessuno per MongoDB: il
/// database nasce alla prima scrittura).
fn create_script(engine: TestEngine) -> Option<&'static str> {
    match engine {
        TestEngine::Postgres => {
            Some(r#"psql -v ON_ERROR_STOP=1 -q -U postgres -c "CREATE DATABASE \"$1\"""#)
        }
        TestEngine::Mysql => {
            Some(r#"MYSQL_PWD="$MYSQL_ROOT_PASSWORD" mysql -uroot -e "CREATE DATABASE \`$1\`""#)
        }
        TestEngine::Mariadb => {
            Some(r#"MYSQL_PWD="$MARIADB_ROOT_PASSWORD" mariadb -uroot -e "CREATE DATABASE \`$1\`""#)
        }
        TestEngine::Mssql => Some(
            r#"/opt/mssql-tools18/bin/sqlcmd -C -b -S 127.0.0.1 -U sa -P "$MSSQL_SA_PASSWORD" -Q "CREATE DATABASE [$1]""#,
        ),
        TestEngine::Mongo => None,
    }
}

/// Comando `sh -c` che cancella il database `$1`.
fn drop_script(engine: TestEngine) -> &'static str {
    match engine {
        TestEngine::Postgres => {
            r#"psql -q -U postgres -c "DROP DATABASE IF EXISTS \"$1\" WITH (FORCE)""#
        }
        TestEngine::Mysql => {
            r#"MYSQL_PWD="$MYSQL_ROOT_PASSWORD" mysql -uroot -e "DROP DATABASE IF EXISTS \`$1\`""#
        }
        TestEngine::Mariadb => {
            r#"MYSQL_PWD="$MARIADB_ROOT_PASSWORD" mariadb -uroot -e "DROP DATABASE IF EXISTS \`$1\`""#
        }
        TestEngine::Mssql => {
            r#"/opt/mssql-tools18/bin/sqlcmd -C -S 127.0.0.1 -U sa -P "$MSSQL_SA_PASSWORD" -Q "IF DB_ID('$1') IS NOT NULL BEGIN ALTER DATABASE [$1] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE [$1]; END""#
        }
        TestEngine::Mongo => {
            r#"mongo --quiet --port "$YGG_MONGO_PORT" -u root -p "$YGG_DB_PASSWORD" --authenticationDatabase admin --eval "db.getSiblingDB('$1').dropDatabase()" >/dev/null"#
        }
    }
}

impl DbServer {
    /// Un database nuovo, vuoto e a nome casuale, nell'istanza del motore
    /// (avviata se manca). Bloccante: pochi `docker exec`.
    pub fn get(engine: TestEngine) -> DbServer {
        let admin = ensure(engine);
        let slot = parse_slot_uri(&admin)
            .unwrap_or_else(|| panic!("URI dell'istanza {} non leggibile", engine.name()));
        let database = random_name();
        if let Some(script) = create_script(engine) {
            let (ok, stderr) = exec(engine, script, &database);
            assert!(
                ok,
                "creazione del database di prova in {} non riuscita: {stderr}",
                engine.name()
            );
        }
        let admin_uri = match engine {
            TestEngine::Postgres => format!(
                "postgres://{}:{}@{}:{}/{database}",
                slot.user, slot.password, slot.host, slot.port
            ),
            TestEngine::Mysql | TestEngine::Mariadb => format!(
                "mysql://{}:{}@{}:{}/{database}",
                slot.user, slot.password, slot.host, slot.port
            ),
            TestEngine::Mssql => format!(
                "mssql://{}:{}@{}:{}/{database}",
                slot.user, slot.password, slot.host, slot.port
            ),
            TestEngine::Mongo => format!(
                "mongodb://{}:{}@{}:{}/{database}?authSource=admin&replicaSet=rs0",
                slot.user, slot.password, slot.host, slot.port
            ),
        };
        DbServer {
            engine,
            host: slot.host,
            port: slot.port,
            user: slot.user,
            password: slot.password,
            database,
            admin_uri,
        }
    }

    /// Motore dell'istanza.
    pub fn engine(&self) -> TestEngine {
        self.engine
    }

    /// Host dell'istanza (sempre `127.0.0.1`).
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Porta dell'istanza su `127.0.0.1`.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Utente amministratore (`postgres`, `root`, `sa`).
    pub fn user(&self) -> &str {
        &self.user
    }

    /// Password di prova dell'amministratore (solo per i test, mai in un
    /// messaggio).
    pub fn password(&self) -> &str {
        &self.password
    }

    /// URI di amministrazione verso il database di prova
    /// (`postgres://…/<database>`, `mysql://…`, `mssql://…`,
    /// `mongodb://…/<database>?authSource=admin&replicaSet=rs0`).
    pub fn admin_uri(&self) -> &str {
        &self.admin_uri
    }

    /// Nome del database di prova.
    pub fn database(&self) -> &str {
        &self.database
    }

    /// Certificato (PEM) della CA di prova del pool, che firma il
    /// certificato del server valido per [`TLS_NAME`].
    pub fn ca_pem(&self) -> Vec<u8> {
        let path = pool_dir().join("tls/ca.pem");
        std::fs::read(&path).unwrap_or_else(|e| panic!("CA di prova {}: {e}", path.display()))
    }
}

impl Drop for DbServer {
    fn drop(&mut self) {
        // Errore ignorato: l'istanza sta su tmpfs e si ricrea da `db-pool.sh`;
        // un database rimasto non cambia gli altri test (nomi casuali).
        let _ = exec(self.engine, drop_script(self.engine), &self.database);
    }
}
