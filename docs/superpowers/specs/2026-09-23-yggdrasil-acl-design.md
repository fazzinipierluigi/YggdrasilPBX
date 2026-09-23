# yggdrasil-acl — RBAC esplicito

Stato: approvato dall'utente (brainstorming 2026-09-23), pronto per writing-plans.

## Contesto

Il kickoff (§4.4) vieta esplicitamente di derivare i permessi dal nome di
route/modulo/funzione — la versione Laravel precedente lo faceva (tramite il
pacchetto `just-a-gate`, citato esplicitamente in §0 tra le scelte abbandonate)
ed è il pattern che ha causato il problema che questa regola vuole evitare:
un rename silenzioso di una funzione orfana un permesso senza che nessuno se
ne accorga. Il modello logico voluto (§4.4) è invece quello di Kalliope: 4
livelli (`nessuno|elenco|lettura|scrittura`) per modulo, priorità di ruolo
0-99 per i config-lock, `privacy-admin` separato da `tenant-admin`, e un solo
meccanismo di bypass totale (`platform-breakglass`) accessibile solo da CLI,
a tempo limitato, sempre auditato.

Durante il brainstorming l'utente ha chiesto di replicare l'ergonomia di
`just-a-gate` (un "importer" che genera l'inventario permessi scansionando le
route protette, granularità per singola operazione, permessi statici
aggiuntivi da config) — cosa che sulla carta confligge con il divieto del
kickoff, perché in `just-a-gate` la chiave del permesso **è** derivata dal
nome (`PostController@index` → `post.index`). La riconciliazione, discussa e
approvata con l'utente: la chiave/grant resta esplicita e a livello di
modulo (mai derivata da un nome), ma ogni singola route dichiara comunque
esplicitamente il proprio `(Module, Level)` richiesto — quindi la
granularità per-operazione di `just-a-gate` si ottiene lo stesso, e un
registro compile-time + un importer sincronizzano l'inventario su Mongo per
audit, senza mai inferire nulla da un nome.

Questo crate dipende da `yggdrasil-db` (già in `develop`): `MongoContext`,
`TenantSlug`, il motore di migrazioni (`MigrationSet`/`apply_pending`/
`rollback_to`, namespacato per owner), il registry tenant.

## Decisioni di design

### Modello dati

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Module {
    Extensions,
    Trunks,
    Queues,
    Cdr,
    CallRecordings,
    PersonalData,
    // esteso incrementalmente man mano che altri crate di dominio
    // aggiungono funzionalità protette — yggdrasil-acl è il proprietario
    // naturale di questo enum, come nel modello Kalliope originale.
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level { Nessuno = 0, Elenco = 1, Lettura = 2, Scrittura = 3 }

pub struct Role {
    pub slug: String,                  // "tenant-admin", "privacy-admin", o custom
    pub name: String,
    pub priority: u8,                  // 0-99
    pub grants: HashMap<Module, Level>,
    pub is_system: bool,               // built-in, non cancellabile da UI
}

pub struct RoleAssignment {
    pub user_id: String,
    pub role_slugs: Vec<String>,
}
```

`Level` deriva `Ord` con l'ordinamento naturale della dichiarazione
dell'enum (`Nessuno < Elenco < Lettura < Scrittura`), usato sia dalla
risoluzione multi-ruolo sia dal confronto "il livello posseduto soddisfa il
livello richiesto".

### Risoluzione multi-ruolo

Un utente può avere più ruoli assegnati contemporaneamente (confermato
dall'utente). Il livello effettivo per un modulo è il **massimo** tra i
livelli concessi da ciascun ruolo assegnato per quel modulo:

```rust
pub fn effective_level(assigned: &[Role], module: Module) -> Level {
    assigned
        .iter()
        .map(|r| r.grants.get(&module).copied().unwrap_or(Level::Nessuno))
        .max()
        .unwrap_or(Level::Nessuno)
}
```

Questo corrisponde esattamente all'esempio dell'utente (ruolo A: operazioni
1,3,5; ruolo B: operazioni 1,2,7,8 → unione 1,2,3,5,7,8): poiché ogni
operazione richiede un livello minimo su un modulo, e `Scrittura` include
concettualmente `Lettura`/`Elenco`, l'unione delle operazioni permesse da
più ruoli equivale al massimo livello per modulo. La priorità di ruolo
(0-99) **non** entra in questa risoluzione ordinaria — serve solo per i
config-lock (sotto).

### Config-lock

Primitiva riusabile da altri crate di dominio, non una feature auto-conclusa
di `yggdrasil-acl`:

```rust
pub struct Lock {
    pub locked_by_priority: u8,
    pub locked_at: mongodb::bson::DateTime,
}

pub fn can_override(acting_role_priority: u8, lock: &Lock) -> bool {
    acting_role_priority >= lock.locked_by_priority
}
```

`yggdrasil-acl` non possiede i documenti di configurazione che verranno
lockati (vivono nei crate di dominio, es. `yggdrasil-telephony`): fornisce
solo il tipo `Lock` e la funzione di confronto. Un campo di configurazione
lockato da un ruolo di priorità P è modificabile solo da chi agisce con un
ruolo di priorità ≥ P, indipendentemente dal `Level` posseduto sul modulo.

### Ruoli built-in: `tenant-admin` e `privacy-admin`

Due ruoli di sistema (`is_system: true`), seedati per tenant tramite una
`MigrationSet` di questo crate (stesso meccanismo di `yggdrasil-db`,
applicata da chi orchestrerà il provisioning in futuro — vedi "Fuori
scope"):

- `tenant-admin`: `Scrittura` su tutti i moduli operativi, **`Nessuno`** su
  `CallRecordings` e `PersonalData` — non ha accesso implicito a dati
  sensibili.
- `privacy-admin`: `Scrittura` su `CallRecordings` e `PersonalData`,
  `Nessuno` sul resto — separazione dei compiti in stile GDPR tra chi
  amministra il sistema e chi può accedere a dati privacy-rilevanti.

Sono righe di dati nella collezione `roles`, non casi speciali nel codice di
risoluzione: `effective_level` non sa nulla dei due slug, tratta ogni ruolo
allo stesso modo.

### Dichiarazione permesso per route + inventario compile-time

Ogni punto che protegge un handler dichiara esplicitamente `(Module, Level)`
più due stringhe puramente descrittive per l'audit (`operation`, `route`) —
mai derivate dal nome della funzione:

```rust
pub struct PermissionDeclaration {
    pub module: Module,
    pub level: Level,
    pub operation: &'static str,  // es. "extensions.list", solo per leggibilità audit
    pub route: &'static str,      // es. "GET /api/extensions", solo per leggibilità audit
}

inventory::collect!(PermissionDeclaration);
```

Ogni crate che registra route protette usa una macro `declare_permission!`
per dichiarare contestualmente la entry nell'inventario e ottenere il valore
da passare all'estrattore/layer Axum (dettagli di macro-hygiene lasciati al
piano di implementazione). L'inventario collezionato da `inventory` è
globale sul binario finale (raccoglie le dichiarazioni da qualunque crate
di dominio le contenga), non solo da questo crate.

`pub async fn import_permissions(ctx: &MongoContext, tenant: &TenantSlug, additional: &[PermissionDeclaration]) -> Result<ImportReport, AclError>`
sincronizza `tenant_{slug}.permissions` con l'inventario compile-time più
eventuali permessi statici aggiuntivi passati esplicitamente (l'equivalente
di `additional` in `config/acl.php` di `just-a-gate`), producendo un
`ImportReport { created, removed, unchanged }`. Questa funzione è pensata
per essere chiamata da un futuro comando CLI `yggdrasil permissions import`
(fuori scope qui, vive in `yggdrasil-server`).

### Estrattore Axum

`RequirePermission` è un estrattore/layer generico che, dato `(Module,
Level)` richiesti, verifica che l'utente autenticato nella request abbia
`effective_level(...) >= level_richiesto` per quel modulo, altrimenti
risponde `403`. Poiché `yggdrasil-server`/`yggdrasil-ui` sono ancora stub
vuoti, questo crate include una piccola app Axum di test (poche route
giocattolo) per dimostrare e testare il meccanismo end-to-end — 200 quando
il livello è sufficiente, 403 quando non lo è — senza dipendere
dall'esistenza delle route reali del prodotto.

### `platform-breakglass`

```rust
pub enum BreakglassScope { Tenant(TenantSlug), Global }

pub struct BreakglassGrant {
    pub activated_by: String,   // chi ha eseguito il comando CLI (audit)
    pub elevated_user: String,  // utente esistente elevato per la finestra
    pub scope: BreakglassScope,
    pub reason: String,
    pub expires_at: mongodb::bson::DateTime,
}
```

Elevazione di un utente piattaforma **esistente** (mai un token/sessione a
sé stante), specificato esplicitamente al comando. Scope: un singolo tenant
(default: il primo tenant creato dell'installazione, se non specificato
`--tenant`) oppure `--global` su tutti i tenant. `--global` richiede
un'abilitazione esplicita separata dal semplice accesso CLI/shell (che da
solo non basta, per evitare che un `--global` digitato per abitudine abbia
un raggio d'azione enorme): un flag nella configurazione di `yggdrasil`
sulla macchina (`breakglass.allow_global: true`), impostabile solo da chi
ha accesso al file di configurazione. `authorize_activation(scope,
config_allows_global) -> Result<(), AclError>` verifica questa condizione
prima di creare il grant — testabile senza dover simulare un vero accesso
shell. Durante la finestra l'utente opera con le proprie credenziali normali
via UI/API,
elevate a `Scrittura` su tutti i moduli dello scope. Nessuna revoca attiva:
la scadenza è verificata ad ogni controllo di autorizzazione
(`now > expires_at` ⇒ grant inefficace), leggendo `yggdrasil_control` a
ogni check (nessun processo di background). Vive in `yggdrasil_control` (non
nel tenant) per restare un log di audit a livello piattaforma anche con
`--global`, e per non sparire se un singolo tenant venisse sospeso.

Il comando CLI reale (`yggdrasil breakglass activate`) è fuori scope per
questo crate — vive in `yggdrasil-server`; qui si costruisce solo la
libreria: creazione del grant, verifica in fase di autorizzazione, lettura
dell'audit log.

### Persistenza

- `tenant_{slug}.roles` — documenti `Role` (inclusi i due built-in seedati
  da migrazione, e ruoli custom creati in futuro dalla UI/API).
- `tenant_{slug}.role_assignments` — documenti `RoleAssignment`.
- `tenant_{slug}.permissions` — inventario sincronizzato da
  `import_permissions`.
- `yggdrasil_control.breakglass_grants` — audit log, mai cancellato.

### Gestione errori

`AclError` (thiserror), stesso pattern di `DbError`:
- `Db(#[from] yggdrasil_db::DbError)`
- `Forbidden { module: Module, required: Level, actual: Level }`
- `RoleNotFound(String)`
- `BreakglassExpired`
- `BreakglassNotAuthorized` (tentativo di `--global` senza i privilegi)

### Testing

`testcontainers-modules` (stesso pattern di `yggdrasil-db`, riuso di
`MongoContext`) per i test di persistenza/migrazione dei ruoli built-in e
dell'importer. Una piccola app Axum di test per l'estrattore
`RequirePermission` (200/403). Test dedicati: risoluzione multi-ruolo
(unione), `can_override` per il config-lock, scadenza di un
`BreakglassGrant`, distinzione `--global` autorizzato/non autorizzato.

## Fuori scope (rimandato, non bloccante per questo spec)

- Comandi CLI reali (`yggdrasil permissions import`, `yggdrasil breakglass
  activate`) — vivono in `yggdrasil-server`, che oggi è ancora uno stub.
- Route reali protette (extensions, code, trunk, ecc.) — arrivano con la
  Fase 2 ("Applicazioni core"); questo crate fornisce solo il meccanismo.
- UI di amministrazione ruoli/permessi — Fase 2+.
- Wiring reale nel flusso `provision_tenant` di `yggdrasil-db` (che
  richiede l'aggregazione di `MigrationSet` da più crate di dominio in
  `yggdrasil-server`) — per ora la `MigrationSet` di questo crate è
  testata direttamente contro un tenant db nei test di `yggdrasil-acl`.
