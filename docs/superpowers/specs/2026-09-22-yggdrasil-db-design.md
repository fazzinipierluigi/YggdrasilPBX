# yggdrasil-db — connection manager MongoDB multi-tenant

Stato: approvato dall'utente (brainstorming 2026-09-22), pronto per writing-plans.

## Contesto

ADR-0003 (`docs/progress/DECISIONS.md`) ha deciso il pattern database-per-tenant:
un database di controllo `yggdrasil_control` più un database `tenant_{slug}` per
ciascun tenant, sullo stesso cluster MongoDB dell'installazione. Questo documento
disegna il crate `yggdrasil-db` che implementa quel pattern: come si gestiscono le
connessioni, come si registra/provisiona un tenant, come si applicano le migrazioni
di schema.

Non in scope qui: lo schema applicativo dei singoli domini (RBAC, telefonia, CDR,
ecc.) — ogni crate di dominio possiede il proprio schema e le proprie migrazioni,
`yggdrasil-db` fornisce solo il meccanismo condiviso.

## Decisioni di design

### Topologia

Un solo cluster/server MongoDB per installazione `yggdrasil`. Un solo
`mongodb::Client` condiviso per processo (il driver mantiene già un pool di
connessioni interno); ogni tenant è un `Database` diverso ottenuto dallo stesso
`Client` (`client.database("tenant_{slug}")`), operazione economica che non apre
nuove connessioni. Se in futuro servirà instradare tenant enterprise verso cluster
Mongo dedicati, si estenderà `TenantRegistry` con un campo URI per tenant senza
rompere l'interfaccia pubblica di `MongoContext` — non implementato ora (YAGNI).

### Tipi principali

```rust
pub struct MongoContext {
    client: mongodb::Client,
}

impl MongoContext {
    pub async fn connect(uri: &str) -> Result<Self, DbError>;
    pub fn control(&self) -> mongodb::Database;                    // yggdrasil_control
    pub fn tenant(&self, slug: &TenantSlug) -> mongodb::Database;  // tenant_{slug}
}

pub struct TenantSlug(String);

impl TenantSlug {
    pub fn parse(raw: &str) -> Result<Self, DbError>;
    pub fn as_str(&self) -> &str;
}
```

`TenantSlug::parse` è l'unico modo di ottenere uno slug valido: regex
`^[a-z0-9][a-z0-9-]{1,30}[a-z0-9]$`, scelta per restare ampiamente sotto il limite
di 64 byte per nome database Mongo anche col prefisso `tenant_` e per evitare
caratteri non ammessi (`/ \ . " $ * < > : | ?`). Nessuna funzione del crate accetta
una stringa di tenant grezza per costruire un nome di database: elimina per
costruzione la classe di bug "tenant leak" che ADR-0003 cita come motivazione del
pattern database-per-tenant.

### Registry tenant e provisioning

Collezione `yggdrasil_control.tenants`, un documento per tenant:

```
{ _id: <slug>, display_name: <string>, status: "provisioning"|"active"|"suspended",
  created_at: <datetime> }
```

```rust
pub enum TenantStatus { Provisioning, Active, Suspended }

pub async fn provision_tenant(
    ctx: &MongoContext,
    slug: TenantSlug,
    display_name: &str,
) -> Result<(), DbError>;
```

Idempotente:
- tenant assente → crea doc con `status: Provisioning`, applica migrazioni control
  se mancanti, applica migrazioni tenant sul nuovo `tenant_{slug}`, poi flip a
  `Active`.
- tenant presente con `status: Active` → no-op.
- tenant presente con `status: Provisioning` (provisioning precedente interrotto
  da crash/riavvio) → riprende da dove interrotto: rilancia `apply_pending` sia su
  control sia sul db tenant (idempotente per costruzione, vedi sotto), poi flip a
  `Active`.

`yggdrasil setup` (bootstrap prima installazione, §8 kickoff) chiama
`provision_tenant` per il tenant di default richiesto interattivamente
all'operatore, cosa che soddisfa il criterio di uscita di Fase 0 ("produce un
sistema in grado di effettuare una chiamata" richiede almeno un tenant pronto).

### Migrazioni di schema

Approccio scelto (via alternative B "ensure_schema idempotente senza versioning" e
C "versioning esplicito + step idempotenti"): **C**, per rispettare la DoD (§9
kickoff: "Migrazioni di schema Mongo documentate, con percorso di rollback")
mantenendo comunque sicurezza in caso di riavvio a metà applicazione.

```rust
pub struct MigrationStep {
    pub version: u32,
    pub description: &'static str,
    pub up: fn(&mongodb::Database) -> BoxFuture<'_, Result<(), DbError>>,
    pub down: fn(&mongodb::Database) -> BoxFuture<'_, Result<(), DbError>>,
}

pub struct MigrationSet(pub &'static [MigrationStep]);

pub async fn apply_pending(db: &Database, set: &MigrationSet) -> Result<Vec<u32>, DbError>;
pub async fn rollback_to(db: &Database, set: &MigrationSet, target_version: u32) -> Result<(), DbError>;
```

Tracking per-database in `_schema_migrations`: `{ _id: <version>, description,
applied_at }`. `apply_pending` legge la versione massima applicata ed esegue in
ordine gli `up` mancanti. Ogni `up` deve essere scritto in modo idempotente al suo
interno (`create_index`/`create_collection` tollerano "già esistente" senza
errore, nessuna operazione distruttiva non protetta da controllo di stato) — così
un crash a metà di uno step, seguito da un riavvio che rilancia lo stesso step, non
lascia lo schema in stato indefinito.

`yggdrasil-db` conosce solo il meccanismo (runner + tracking), non lo schema dei
domini. Ogni crate di dominio (`yggdrasil-acl`, `yggdrasil-telephony`, ecc.)
dichiara la propria `MigrationSet` costante. All'avvio, `yggdrasil-server`
aggrega le `MigrationSet` di tutti i crate di dominio registrati e le applica,
nell'ordine: migrazioni control una sola volta, poi migrazioni tenant per ciascun
tenant con `status: Active` letto dal registry — **automaticamente a ogni avvio**
del servizio (coerente con l'idempotenza già richiesta per
`yggdrasil-asterisk-supervisor`, §1 kickoff).

### Gestione errori

`DbError` (thiserror) definito in `yggdrasil-db`:

- `InvalidSlug(String)`
- `Connection(#[from] mongodb::error::Error)`
- `MigrationFailed { version: u32, source: Box<DbError> }`
- `TenantNotFound(String)`
- `TenantNotActive(String)`

Nessun `unwrap`/`panic` su errori di rete o driver: propagati al chiamante.
Se MongoDB è irraggiungibile all'avvio, `yggdrasil` fallisce l'avvio con un
messaggio d'errore chiaro invece di partire in uno stato parzialmente inizializzato
— coerente con "connessione MongoDB" come precondizione dell'uscita di Fase 0.

### Testing

`testcontainers-modules::mongodb`: un container `mongod` per modulo di test,
avviato da una fixture comune che ritorna un `MongoContext` già connesso al
container. Copertura minima attesa in fase di implementazione:

- `TenantSlug::parse` rifiuta slug non validi (maiuscole, caratteri vietati,
  lunghezza fuori range).
- `provision_tenant` chiamato due volte sullo stesso slug non duplica né rompe
  nulla (idempotenza).
- una migrazione che fallisce a metà, seguita da `apply_pending` rilanciata, non
  lascia `_schema_migrations` in stato incoerente (verifica esplicita del
  percorso di rollback/ripresa).
- isolamento tenant: una query aperta su `tenant_a` non espone mai documenti di
  `tenant_b` — test diretto del razionale di ADR-0003.

## Fuori scope (rimandato, non bloccante per questo spec)

- Collezioni time-series MongoDB per il CDR (ADR-0003, "da definire in Fase 0" —
  è una decisione del crate `yggdrasil-telephony`, non di `yggdrasil-db`).
- Vector search per le Knowledge Base agenti (Atlas vs Community self-hosted,
  ADR-0003 — riguarda `yggdrasil-bifrost`, non questo crate).
- Multi-cluster per tenant enterprise (YAGNI, vedi sopra).
