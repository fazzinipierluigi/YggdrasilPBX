# Osservabilità: layer di logging strutturato

Stato: approvato dall'utente (brainstorming 2026-09-28), pronto per writing-plans.

## Contesto

Questo è il primo di cinque sotto-pezzi in cui è stato scomposto il backlog accumulato
nei quattro pezzi precedenti (~70 voci, triage completo eseguito e verificato contro il
codice reale prima di questo brainstorm). Oggi non esiste alcun layer di logging nel
workspace: `yggdrasil-server` usa `eprintln!` grezzo su stderr (55 occorrenze, tutte in
quel crate — gli altri sette crate restituiscono `Result` e lasciano al chiamante la
responsabilità di loggare, convenzione già di fatto stabilita). Nessuna dipendenza di
logging è presente in nessun `Cargo.toml`. Nessuna ADR/decisione precedente tratta il
tema (verificato in `docs/progress/DECISIONS.md`).

Questo pezzo introduce quel layer da zero e chiude, come effetto diretto, quattro voci
di backlog specifiche (log di avviso mancante su `behind_proxy` con cert/key settati,
crash-loop di Asterisk senza alcun log, 500 senza log quando `TenantContext` manca,
nessun log strutturato in generale) — non solo quelle quattro: **tutti e 55 gli
`eprintln!` esistenti vengono migrati a `tracing` nello stesso pezzo**, per non lasciare
un'incoerenza tra output grezzo su stderr e log strutturato su file.

**Fuori scope, deliberatamente rimandato**: log aggregation esterna (Loki/Grafana o
simili — nessun sistema del genere è mai stato menzionato nel progetto), formato JSON
strutturato (scelto testo semplice, coerente con l'assenza di un aggregatore), logging
applicativo nei crate di dominio diversi da `yggdrasil-server` (nessuno di loro usa
`eprintln!` oggi — se in futuro vorranno loggare, useranno `tracing` direttamente senza
bisogno di questo pezzo), packaging del file `logrotate` vero e proprio e della riga
`ExecReload=` nell'unit systemd (arriveranno col pezzo 3, packaging/deploy — questo pezzo
implementa e testa il meccanismo di reopen-su-SIGHUP che quel packaging consumerà, ma non
scrive i file di configurazione di sistema).

## Decisioni di design

### Architettura: tracing + writer riapribile custom

Dipendenze nuove: `tracing`, `tracing-subscriber` (feature `fmt`, formato testo semplice
— non `tracing-appender`, la cui rotazione interna è stata esplicitamente esclusa in
favore di logrotate esterno). Nessuna feature `json`.

Rotazione delegata a logrotate esterno in modalità `create` (non `copytruncate`): dopo
che logrotate rinomina il file corrente e ne crea uno nuovo vuoto allo stesso path, il
processo deve riaprire quel path per continuare a scrivere nel file nuovo — altrimenti
scriverebbe indefinitamente nel file ormai rinominato (rimosso dalla directory ma ancora
valido tramite il file descriptor aperto, fino a un riavvio). Per questo la sink di
`tracing_subscriber::fmt` non è un `std::fs::File` diretto ma un writer custom:

```rust
#[derive(Clone)]
pub struct ReopenableFileWriter {
    inner: std::sync::Arc<std::sync::Mutex<std::fs::File>>,
    path: std::path::PathBuf,
}

impl ReopenableFileWriter {
    pub fn open(path: &Path) -> std::io::Result<Self>;
    pub fn reopen(&self) -> std::io::Result<()>;
}

impl std::io::Write for &ReopenableFileWriter { /* scrive tramite il Mutex */ }
```

`open` crea la directory del path se mancante (`create_dir_all`) e apre il file in
append. `reopen` riapre lo stesso path in append e sostituisce il `File` interno dietro
il `Mutex` — le scritture in corso aspettano il lock, nessuna scrittura viene persa o
interlacciata tra vecchio e nuovo file. `tracing_subscriber::fmt().with_writer(...)`
accetta `ReopenableFileWriter` tramite una `impl MakeWriter` che clona l'`Arc` (clone
economico, stesso file descriptor condiviso).

Inizializzazione a due fasi in `main.rs`, PRIMA di qualunque altra cosa:
1. Un subscriber di bootstrap su stderr (`tracing_subscriber::fmt().init()` di default),
   cosicché anche un errore di parsing di `config.toml` (che oggi arriva prima che il
   path del file di log sia noto) venga loggato invece di sparire.
2. Non appena `config.toml` è letto con successo, il subscriber viene sostituito da uno
   scritto sul file reale (`tracing::subscriber::set_global_default` non è richiamabile
   due volte — si usa `tracing_subscriber::reload::Layer` per permettere lo swap, oppure,
   più semplicemente, si registra fin da subito un `Layer` dietro un
   `reload::Handle` e lo si aggiorna dopo aver letto la config; verificare l'API esatta di
   `tracing-subscriber::reload` contro la versione effettivamente scelta in fase di
   piano, non assumerla qui).

Se l'apertura del file reale fallisce (permessi negati anche dopo `create_dir_all`, path
non valido), il servizio si rifiuta di avviarsi: l'errore viene loggato sul subscriber di
bootstrap (stderr) prima di `std::process::exit(1)` — stesso stile fail-closed già in uso
per `MONGODB_URI`/`YGGDRASIL_SESSION_KEY`.

### Configurazione: nuova sezione `[logging]`

In `config.toml`, accanto a `[server]`:

```toml
[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
level = "info"  # opzionale, default "info" se omesso
```

`level` accetta `trace`/`debug`/`info`/`warn`/`error` (mappati su
`tracing::level_filters::LevelFilter`); un valore diverso è un errore di parsing/validazione
gestito con lo stesso stile delle altre validazioni di `config.rs` (nuova variante di
`ServerConfigError`, non un `unwrap`). `path` è obbligatorio. La directory di `path` viene
creata (`create_dir_all`) se mancante, sia alla prima apertura sia — non essendo più
necessaria dopo — mai più in seguito.

### Reload su SIGHUP

Nuovo signal handler in `main.rs`, unix-only (`tokio::signal::unix::signal(SignalKind::hangup())`
— coerente con l'assenza di supporto macOS in questo progetto, ADR validata), avviato
come task separato che vive per tutta la durata del processo, indipendente dal
`CancellationToken` di shutdown già esistente (nessuna interazione con `ctrl_c`/graceful
shutdown). Ad ogni SIGHUP ricevuto, chiama `ReopenableFileWriter::reopen()` sul writer
condiviso. Se `reopen()` fallisce, l'errore viene loggato (`tracing::error!`) sul file
descriptor corrente (che resta valido e aperto, quindi il logging continua senza
interruzione) invece di terminare il processo — un fallimento di reopen non deve
interrompere un servizio telefonico in corso.

Il task SIGHUP viene avviato sia nel ramo "setup mode" sia nel ramo bootstrapped di
`main.rs` (il logging deve funzionare identicamente in entrambi), subito dopo
l'inizializzazione del subscriber reale su file.

### Migrazione dei 55 `eprintln!`

Mappatura per severità, applicata leggendo il contesto di ciascuna chiamata (non un
find-and-replace meccanico):
- `eprintln!` che precede un `std::process::exit(1)` o la costruzione di uno
  `StatusCode::INTERNAL_SERVER_ERROR` (500) → `tracing::error!`.
- `eprintln!` per una condizione degradata ma non fatale (es. un futuro reload di
  configurazione fallito che non impedisce al servizio di continuare) → `tracing::warn!`.
- `eprintln!` per un evento di ciclo di vita normale già annunciato oggi (avvio riuscito,
  messaggio finale del wizard di setup) → `tracing::info!`.

Nessun nuovo evento di log viene introdotto oltre a quelli già impliciti negli
`eprintln!` esistenti — questo pezzo migra la severità/destinazione, non aggiunge nuova
osservabilità applicativa (che resta scope di un pezzo futuro, se richiesto).

Dopo la migrazione, zero occorrenze di `eprintln!`/`println!` devono restare in
`crates/yggdrasil-server/src` (grep vuoto), ad eccezione del subscriber di bootstrap
descritto sopra, che non conta come `eprintln!` applicativo.

### Testing

Il subscriber globale di `tracing` è un singleton per processo (`set_global_default` può
essere chiamato una sola volta) — i test unitari di formato/livello non possono quindi
appoggiarsi al subscriber reale inizializzato da `main.rs`. `ReopenableFileWriter` viene
testato in isolamento: si scrive attraverso di esso (non attraverso un subscriber
globale), si legge il file risultante da disco, si chiama `reopen()` dopo aver
rinominato/ricreato il file esternamente (simulando esattamente cosa fa logrotate in
modalità `create`) e si verifica che le scritture successive vadano nel file nuovo.

Il comportamento end-to-end (un vero processo `yggdrasil`, un vero segnale SIGHUP, un
vero file rinominato da un test) viene testato avviando realmente il binario compilato
(`env!("CARGO_BIN_EXE_yggdrasil")`, stesso pattern già usato da
`setup_mode_never_reaches_asterisk_ari_port` in `tests/end_to_end_auth.rs` e da
`reload_signal_restarts_immediately_without_backoff` in
`yggdrasil-asterisk-supervisor`): scrive una riga di log, rinomina il file, invia SIGHUP
al processo figlio, verifica che le righe successive appaiano nel nuovo file al path
originale e non nel file rinominato.

## Interazione con il resto del sistema

Nessuna modifica a `yggdrasil-asterisk-supervisor`, `yggdrasil-telephony`,
`yggdrasil-acl`, `yggdrasil-auth`, `yggdrasil-db`: restano crate-libreria che ritornano
`Result`, non iniziano a loggare direttamente in questo pezzo (resterebbe un
accoppiamento implicito a un subscriber globale inizializzato altrove, fuori scope).
`main.rs` continua ad essere l'unico punto che osserva gli errori e decide come
riportarli — semplicemente ora lo fa con `tracing` invece di `eprintln!`.

Il messaggio di errore di avvio quando `YGGDRASIL_SESSION_KEY`/`MONGODB_URI` mancano
resta identico nel contenuto, cambia solo il canale (file invece di stderr non appena il
subscriber reale è attivo; resta su stderr, via il subscriber di bootstrap, se l'errore
avviene prima che `config.toml` sia stato letto).
