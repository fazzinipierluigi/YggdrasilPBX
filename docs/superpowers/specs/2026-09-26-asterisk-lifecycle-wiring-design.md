# Aggancio del lifecycle di Asterisk al servizio yggdrasil

Stato: approvato dall'utente (brainstorming 2026-09-26), pronto per writing-plans.

## Contesto

`yggdrasil-server` (binario `yggdrasil`) oggi avvia solo il proprio layer HTTP/TLS
(`main.rs` legge `config.toml`, si connette a MongoDB, monta la risoluzione tenant, poi
chiama `run()` del layer HTTP/TLS). Non avvia mai Asterisk. `yggdrasil-asterisk-supervisor`
esiste già completo e testato (installazione, generazione config minima, avvio processo,
supervisione con health check e restart a backoff) ma non è collegato a nessun binario
reale — solo ai propri test con un binario fittizio.

Questo pezzo collega i due: `main.rs` avvia ED ENTRAMBI i sottosistemi (server HTTP/TLS
e supervisore Asterisk) nello stesso processo, con un unico segnale di shutdown
condiviso, e con la regola esplicita decisa con l'utente: se uno dei due termina
inaspettatamente, l'intero processo esce con errore (nessuno stato "parzialmente
attivo").

**Fuori scope per questo pezzo, deliberatamente rimandato**: il wizard di setup (primo
tenant + utente admin + configurazione piattaforma di base, coi valori di default) non
esiste ancora e tocca la stessa area di autenticazione/utenti già rimandata a un
brainstorm separato. Questo pezzo presuppone che il documento di configurazione Asterisk
in Mongo esista già (per i test di questo piano viene inserito direttamente, non tramite
un wizard) — se manca, l'avvio fallisce con un errore chiaro, e la sua creazione reale
resta compito del wizard futuro.

## Decisioni di design

### Dove vive la configurazione Asterisk

Un documento singolo in `yggdrasil_control` (lo stesso database Mongo già usato per il
registro tenant), collezione `platform_config`, `_id: "asterisk"`. Non tutta la
configurazione va nei file: la sezione `[server]` di `config.toml` (bind/TLS/URI Mongo)
resta in un file perché serve prima che una connessione Mongo esista — un vincolo
tecnico, non una preferenza. La configurazione di Asterisk, un processo condiviso non
per-tenant, non ha questo vincolo (Mongo è già raggiungibile quando serve), quindi vive
nel database di controllo, coerente con l'idea che la configurazione operativa non
strettamente di bootstrap non debba richiedere di editare file sul server.

Le chiavi pubbliche ed25519 (`SupervisorConfig.public_keys: Vec<zipsign_api::VerifyingKey>`)
sono salvate come stringhe base64 (non c'è una serializzazione BSON diretta disponibile
senza dipendere da feature non verificate di terzi) e decodificate esplicitamente in
fase di lettura con `VerifyingKey::from_bytes(&[u8; 32])` (API reale, verificata contro
il sorgente di `ed25519-dalek` prima di scrivere questa spec).

Nessuna migrazione inserisce un documento di default: se manca, l'avvio fallisce con un
errore esplicito ("nessuna configurazione Asterisk trovata, inseriscila prima di avviare
il servizio") — la sua creazione reale è compito del wizard futuro (fuori scope qui).

### Nuova funzione in `yggdrasil-asterisk-supervisor`

```rust
pub async fn load_config(db: &mongodb::Database) -> Result<SupervisorConfig, SupervisorError>;
```

Nuove dipendenze dirette di questo crate: `mongodb`, `serde` (con derive) — `base64` è
già presente. Tre nuove varianti in `SupervisorError`:
- `PlatformConfigMissing` — nessun documento con quel `_id`.
- `PlatformConfigInvalid(String)` — chiave pubblica non valida (base64 corrotto o byte
  non validi per ed25519), o altro campo malformato.
- `Db(#[from] mongodb::error::Error)` — errore di connessione/query Mongo.

La forma del documento vive vicino al tipo `SupervisorConfig` che descrive (in
`yggdrasil-asterisk-supervisor`), non in `yggdrasil-server` — la logica di "come si
legge la configurazione Asterisk da Mongo" appartiene al crate che possiede
`SupervisorConfig`.

### Coordinamento di avvio/shutdown in `main.rs`

Un solo `tokio_util::sync::CancellationToken` (già dipendenza di `yggdrasil-server`,
stesso pattern usato internamente dal layer HTTP/TLS) creato in `main()`. Un clone
passato come `shutdown` sia a `run()` del layer HTTP/TLS sia a
`yggdrasil_asterisk_supervisor::run()` (nessuno dei due richiede `Unpin` — verificato
sulla firma reale di entrambi). Un task separato aspetta `ctrl_c()` e cancella il token.

`tokio::try_join!` sulle due future (ciascuna con l'errore mappato a un tipo comune,
es. `String`, per poterle unire nello stesso `try_join!`): se una risolve in `Err` prima
dell'altra, `try_join!` ritorna subito quell'errore e droppa l'altra future sul posto —
stesso meccanismo "nessun processo/listener orfano" già verificato nel piano del layer
HTTP/TLS. Il processo Asterisk ha già `kill_on_drop(true)` impostato dal supervisore
(deciso in un piano precedente), quindi anche un drop brusco della sua future lo
termina. Su `ctrl_c()`, il token si cancella ed entrambi i sottosistemi si fermano in
parallelo in modo pulito (non è un errore, `main()` esce con codice 0 in quel caso).

Su qualunque errore (config Asterisk mancante/invalida, o uno dei due `run()` falliti),
`main()` stampa l'errore su stderr ed esce con codice non-zero — stesso stile già in uso
per gli errori di configurazione/connessione Mongo esistenti.

## Test

`testcontainers-modules` (Mongo reale, stesso pattern già in uso in
`yggdrasil-db`/`yggdrasil-acl`/`yggdrasil-server`):

- Documento valido in `platform_config` → `SupervisorConfig` popolata correttamente,
  chiavi pubbliche decodificate e verificate uguali all'originale.
- Documento assente → `SupervisorError::PlatformConfigMissing`, non un panic.
- Chiave pubblica non valida (base64 corrotto) → `SupervisorError::PlatformConfigInvalid`.
- Chiave pubblica di lunghezza errata (non 32 byte decodificati) →
  `SupervisorError::PlatformConfigInvalid`.
- `main.rs`/wiring: se il documento manca, l'intero processo esce con errore prima di
  aprire qualunque porta HTTP e prima di tentare di avviare Asterisk (nessuna porta
  aperta a metà). Verificabile in un test che tenta il bind di una porta nota subito
  dopo il fallimento atteso e trova la porta libera.
- Un sottosistema che termina inaspettatamente (usando un `binary_override` verso un
  binario fittizio che esce subito dopo l'avvio, stesso fixture già esistente nei test
  di `yggdrasil-asterisk-supervisor`) causa la terminazione anche dell'altro
  sottosistema (il listener HTTP smette di rispondere).

## Fuori scope (rimandato, non bloccante per questo spec)

- Il wizard di setup (creazione primo tenant, utente admin, configurazione piattaforma
  di base con valori di default) — pezzo futuro a sé, tocca l'area di
  autenticazione/utenti non ancora decisa.
- Qualunque interfaccia per modificare la configurazione Asterisk dopo l'avvio (hot
  reload) — oggi la configurazione viene letta una sola volta all'avvio del processo.
- Drenaggio "gracefully" delle chiamate attive prima di fermare Asterisk — resta
  arresto immediato via SIGKILL (nessun drenaggio delle chiamate attive) (ADR-0004,
  deciso in un piano precedente), non cambia qui.
- Autenticazione/RBAC reale sulle rotte applicative — brainstorm separato.
