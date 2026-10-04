# Backlog residuo, tema 2 — correttezza runtime

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-04).

## Contesto

Tema 2 di 3 del backlog residuo (tema 1, robustezza dei test `lifecycle`, mergiato in `develop`
a `bf1cd15`; tema 3, file e persistenza, avrà spec e piano propri). Triage fatto sul codice a
HEAD `c377688`; i riferimenti `file:riga` qui sotto sono stati riletti su `develop`.

Scope scelto dall'utente: voci d, e, f1, f2, SIGTERM, i, più il timeout su `AriClient::ping`
emerso dalla review finale del tema 1.

Obiettivo: correggere sette difetti di runtime nel server, nel supervisor e nel client ARI.
Nessun refactor: ogni modifica toglie un difetto osservabile.

## Vincoli

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Ogni fix ha almeno un test che fallisce senza il fix. Dove non è possibile, la spec lo dice.
- Nessuna rinomina e nessuna modifica a codice non elencato.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.

## Voci incluse

**D — Cookie rimosso sul 401** (`crates/yggdrasil-server/src/auth.rs`,
`crates/yggdrasil-server/src/platform_auth.rs`)
- Oggi: `authenticate_tenant_user` (`auth.rs:33-35,47-49`) e `authenticate_platform_admin`
  (`platform_auth.rs:28-30,41-43`) rispondono 401 senza toccare il cookie. La spec di
  autenticazione lo richiede (`2026-09-26-auth-rbac-wizard-design.md:157-159,258`).
- Fix: quando la richiesta porta un cookie con il nome della sessione (`ygg_session` per il
  tenant, `ygg_platform_session` per la piattaforma) e l'esito è 401, la risposta include un
  `Set-Cookie` di rimozione con `Path=/`, come già fa il logout (`login.rs:86`,
  `platform_auth.rs:124`). Vale per sessione scaduta, token sconosciuto e cookie manomesso.
- Il cookie manomesso non è visibile dal `SignedCookieJar` (firma non valida equivale ad
  assente). La presenza del cookie si legge dal jar non firmato (`CookieJar`).
- Richiesta senza cookie: 401 senza `Set-Cookie`, come oggi.
- Gli errori interni (500) non toccano il cookie.
- Test (`tests/auth.rs`, `tests/platform_auth.rs`): sessione scaduta, cookie manomesso e
  cookie assente, per ciascuno dei due middleware. I primi due verificano la presenza di un
  `Set-Cookie` di rimozione per il nome giusto; il terzo ne verifica l'assenza.

**E — Collisione tra Extension e Queue** (`crates/yggdrasil-telephony/src/extension.rs`,
`src/queue.rs`, `src/config_gen.rs`)
- Oggi: `create_extension` (`extension.rs:29`) e `create_queue` (`queue.rs:52`) controllano
  l'unicità solo nella propria collection. `generate_config` scrive `exten => {number}` per
  entrambe nello stesso context `tenant-{slug}` (`config_gen.rs:78-81,123-126`): Asterisk tiene
  il primo e scarta il secondo.
- Fix alla creazione: `create_extension` rifiuta un numero già usato da una coda dello stesso
  tenant; `create_queue` rifiuta un numero già usato da un interno. Errore:
  `TelephonyError::AlreadyExists`, già mappato a 409 dagli handler (`extensions.rs:158`,
  `queues.rs:145`).
- Guardia in `generate_config`: se un numero è sia interno sia coda (dati preesistenti o due
  creazioni simultanee), viene scritto solo l'`exten` dell'interno e viene emesso un
  `tracing::warn!` con tenant e numero. La sezione della coda in `queues.conf` resta.
- Rischio residuo dichiarato: due creazioni simultanee possono passare entrambe il controllo.
  La guardia rende il risultato deterministico e visibile nei log.
- Test: nel crate telephony, collisione nei due versi (`AlreadyExists`); guardia con doppione
  inserito direttamente in Mongo (un solo `exten`, quello con `Dial`). In `yggdrasil-server`,
  `POST` di una coda con il numero di un interno esistente e viceversa: 409 e configurazione
  non rigenerata.

**F1 + SIGTERM — Segnali di shutdown** (`crates/yggdrasil-server/src/`, `src/main.rs`)
- Oggi: `main.rs` ascolta solo `tokio::signal::ctrl_c()` (SIGINT). Se l'ascolto fallisce il
  future si completa subito e il server si spegne (`main.rs:193-196`, `:243-247`). SIGTERM,
  il segnale di `systemctl stop`, non è gestito: il processo muore senza shutdown ordinato e
  senza il kill di Asterisk (`supervisor.rs:94-98`).
- Fix: nuova funzione pubblica `shutdown_signal()` nel crate `yggdrasil-server`. Registra
  SIGINT e SIGTERM e restituisce un future che si completa alla prima ricezione di uno dei
  due, con un log `info` che nomina il segnale. Firma:
  `pub fn shutdown_signal() -> std::io::Result<impl Future<Output = ()> + Send + 'static>`.
- `main.rs` la chiama una volta, prima di servire, in setup mode e in modalità normale. Se la
  registrazione fallisce: `tracing::error!` ed `exit(1)` (fail-closed, come per il file di
  log non apribile).
- Test (`tests/`, binario reale in setup mode, stesso harness di `logging_sighup.rs`):
  SIGTERM → il processo esce con codice 0 entro 5 s; stesso test con SIGINT.
- Non testabile in modo deterministico: il ramo di registrazione fallita. Resta verifica a
  lettura.

**F2 — Reload durante il backoff** (`crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`)
- Oggi: durante il backoff il `select!` ascolta solo shutdown e timer (`:129-135`). Un
  `notify_one()` lascia un permesso, consumato a `:99` appena il processo riparte: Asterisk
  viene riavviato una seconda volta senza motivo.
- Fix: il `select!` del backoff ascolta anche `reload.notified()`. Alla notifica il backoff
  termina subito e il processo riparte, leggendo la configurazione già rigenerata. Il permesso
  è consumato, quindi non c'è un secondo riavvio.
- L'escalation del backoff (`next_delay`, `:136`) resta: il crash è avvenuto.
- Decisione dell'utente: il reload interrompe il backoff (non lo attende).
- Test (`tests/lifecycle.rs`): fake che va in crash una volta, backoff di 30 s, reload
  notificato durante il backoff. Atteso: secondo avvio entro 5 s, e gli avvii restano
  esattamente 2 dopo un'attesa di assestamento.

**P — Timeout su `AriClient::ping`** (`crates/yggdrasil-ari/src/client.rs`)
- Oggi: `ping` (`:36-50`) non ha timeout. L'health check lo attende dentro un ramo del
  `select!` (`supervisor.rs:111`): un Asterisk che accetta la connessione e non risponde
  blocca health check, shutdown e reload.
- Fix: timeout di 2 s sulla richiesta. Alla scadenza `ping` restituisce l'errore HTTP già
  esistente, contato come health check fallito. Nessun cambio di firma pubblica.
- Test (`crates/yggdrasil-ari/tests/`): server che accetta la connessione e non risponde →
  `ping` restituisce errore in meno di 4 s.

**I — `/healthz` fuori da `resolve_tenant`** (`crates/yggdrasil-server/src/main.rs`,
`src/setup.rs`)
- Oggi: `/healthz` è montato sotto `resolve_tenant` (`main.rs:21,31-34`). Senza prefisso
  tenant passa dal ramo `None` di `tenant.rs:102-105`: fa una query Mongo, risponde 503 senza
  tenant attivo e 500 con Mongo non raggiungibile. In setup mode viene rediretto a `/setup`
  (`setup.rs:23-29`).
- Fix: `GET /healthz` alla radice, fuori da `resolve_tenant`: risponde 200 con body `ok`
  senza toccare Mongo né tenant. La variante `/{tenant}/healthz` sparisce.
- In setup mode `/healthz` (match esatto del path) è esente dal redirect ed è servito.
- Una sola funzione pubblica `health_router()` nel crate, usata da entrambe le modalità e
  dai test.
- Test: 200 senza alcun tenant nel database (oggi 503); 200 in setup mode; `/healthzx` in
  setup mode resta rediretto. `tests/telephony_end_to_end.rs:235-241`, che oggi verifica
  `/acme/healthz`, passa a `/healthz`.

## Fuori scope

- Drain delle chiamate attive allo shutdown (ADR-0004).
- Unicità atomica dei numeri tramite registro dedicato (scartata: richiede migrazione).
- Tema 3 del backlog residuo.
- Packaging e unit systemd: questo tema rende solo corretto il comportamento su SIGTERM.

## Documentazione

- `docs/progress/STATE.md`: voce di completamento e sezione "PROSSIMA AZIONE CONCRETA"
  aggiornata (tema 2 chiuso, resta il tema 3, poi packaging).
- `docs/progress/JOURNAL.md`: voce di chiusura con decisioni e rischio residuo della voce E.

## Verifica

- `cargo test --workspace -- --test-threads=1`: tutti i test passano. Il totale sale rispetto
  a 298; il numero esatto va riportato nei documenti di stato.
- `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --all --check` puliti.
- Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
- Per ogni voce: evidenza che il test nuovo fallisce senza il fix (mutazione con
  `CARGO_TARGET_DIR` separato, oppure esecuzione del test prima del fix).
- Output di build e test su file, con `echo EXIT_CODE=$?`.
