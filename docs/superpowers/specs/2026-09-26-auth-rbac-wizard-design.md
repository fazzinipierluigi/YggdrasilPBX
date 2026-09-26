# Autenticazione utente + wiring RBAC + wizard di primo avvio

Stato: approvato dall'utente (brainstorming 2026-09-26), pronto per writing-plans.

## Contesto

`yggdrasil-acl` implementa già un RBAC esplicito completo (moduli/livelli, ruoli
built-in `tenant-admin`/`privacy-admin`, `RoleAssignment` per-tenant, estrattore
Axum `Authorized`/`EffectiveRoles`/`RequiredPermission`) ma non è mai collegato a
nessuna richiesta reale: non esiste alcun meccanismo per sapere CHI sta facendo
una richiesta, perché non esiste autenticazione. `yggdrasil-server` risolve già
il tenant dalla path (`resolve_tenant`, popola `TenantContext` come estensione
di richiesta) e avvia/supervisiona sia il layer HTTP/TLS sia Asterisk insieme
(`run_with_asterisk`), ma il documento Mongo `platform_config` da cui legge la
configurazione Asterisk non esiste in nessuna installazione reale — va inserito
a mano, perché il wizard che dovrebbe crearlo non esiste ancora.

Questo pezzo costruisce, in un'unica spec (per scelta esplicita dell'utente,
che ha preferito non decomporre in 3 cicli separati): autenticazione utente
basata su sessione con cookie firmato, il wiring che collega quell'identità
autenticata al RBAC già esistente, e un wizard di primo avvio (rotta HTTP
`/setup`) che crea il primo tenant, un account amministratore di piattaforma,
un account amministratore per il tenant di default, e scrive il documento
`platform_config` con valori stub.

## Decisioni di design

### Due tipi di account, due database

- **Utenti tenant-scoped** (`User`): vivono nel database del proprio tenant
  (`tenant_{slug}.users`), coerentemente con `RoleAssignment`/`Role`, già
  scoped per-tenant in `yggdrasil-acl` (`ctx.tenant(tenant).collection(...)`,
  chiave `user_id` opaca). Autorizzati tramite il RBAC granulare esistente
  (moduli/livelli).
- **Account di gestione piattaforma** (`PlatformAdmin`): vivono nel database
  di controllo condiviso (`yggdrasil_control.platform_admins`), per operazioni
  a livello globale (creazione di altri tenant in futuro). Autorizzazione a
  **flag semplice**: possedere una sessione valida come `PlatformAdmin` =
  autorizzato a tutte le operazioni di piattaforma. Nessun modulo/livello
  granulare a questo livello — quel modello resta specifico del singolo
  tenant, duplicarlo per un solo tipo di operazione (gestione tenant) non ha
  senso ora (YAGNI).
- Sono **due identità del tutto separate**, create in due step distinti del
  wizard, con credenziali proprie: nessuna identità unica a doppio ruolo.

### Modello dati

`crates/yggdrasil-auth/src/user.rs` — collezione `users`, DB del tenant:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(rename = "_id")]
    pub user_id: String,       // opaco, generato (UUID v4 come stringa)
    pub display_name: String,
    pub username: String,      // univoco nel tenant (indice unico Mongo)
    pub email: Option<String>,
    pub password_hash: String, // stringa PHC (argon2id)
    pub created_at: bson::DateTime,
}
```

`crates/yggdrasil-auth/src/platform_admin.rs` — collezione `platform_admins`,
DB di controllo (`yggdrasil_control`):

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformAdmin {
    #[serde(rename = "_id")]
    pub admin_id: String,      // opaco, generato (UUID v4 come stringa)
    pub display_name: String,
    pub username: String,      // univoco a livello piattaforma (indice unico)
    pub email: Option<String>,
    pub password_hash: String,
    pub created_at: bson::DateTime,
}
```

`crates/yggdrasil-auth/src/session.rs` — stessa forma per entrambi i
contesti, in collezioni separate (`sessions` nel DB del tenant,
`platform_sessions` nel DB di controllo):

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    #[serde(rename = "_id")]
    pub token: String,         // 32 byte casuali, base64url — chiave primaria
    pub subject_id: String,    // User::user_id o PlatformAdmin::admin_id
    pub created_at: bson::DateTime,
    pub expires_at: bson::DateTime,
}
```

Indici unici su `username` in entrambe le collezioni utente, creati da una
migration del nuovo crate (stesso meccanismo `MigrationSet`/`apply_pending`
già usato da `yggdrasil-db`/`yggdrasil-acl`). Nessuna pulizia attiva delle
sessioni scadute in questo pezzo (una sessione scaduta viene semplicemente
ignorata/scartata alla lettura, non cancellata); un indice TTL Mongo su
`expires_at` per la pulizia automatica è annotato come possibile step futuro
a costo quasi nullo, non incluso qui.

### Hashing password

Nuova dipendenza workspace: `argon2 = "0.5"` (RustCrypto, Argon2id via
`Argon2::default()` — parametri raccomandati OWASP correnti, m=19456 KiB,
t=2, p=1), con `SaltString::generate` per il sale casuale per hash. API:

```rust
pub fn hash_password(plain: &str) -> Result<String, AuthError>;   // PHC string
pub fn verify_password(plain: &str, hash: &str) -> Result<bool, AuthError>;
```

Unico controllo lato server: lunghezza minima 8 caratteri prima dell'hashing
(`AuthError::WeakPassword` altrimenti). Nessuna policy di complessità
aggiuntiva (YAGNI, mai richiesta).

### Sessione e cookie firmato

Nuova dipendenza: `axum-extra = { version = "0.12", features =
["cookie-signed"] }` (verificata contro il registro crates.io: compatibile
con `axum 0.8.9` già in workspace, offre l'estrattore `SignedCookieJar`).

Chiave di firma HMAC (`cookie::Key`, 64 byte) letta da una variabile
d'ambiente, `YGGDRASIL_SESSION_KEY` (base64), non da `config.toml` né da
Mongo: è materiale di bootstrap necessario anche in setup mode, prima che
esista alcun account — stesso vincolo tecnico già stabilito per la sezione
`[server]` di `config.toml` (serve prima che una connessione Mongo esista).
Assente all'avvio → errore esplicito, stesso stile degli altri errori di
configurazione esistenti.

Due cookie distinti per nome, per evitare ambiguità su quale sessione si
legge per rotta:
- `ygg_session` — sessione utente tenant-scoped.
- `ygg_platform_session` — sessione account di gestione piattaforma.

Entrambi: `httponly`, `secure`, `samesite=Strict`, valore = token opaco (32
byte casuali generati con `rand`, incoraggiato base64url) firmato dalla
`SignedCookieJar`. TTL fisso: 24 ore dalla creazione (nessun refresh
scorrevole/"remember me" — YAGNI).

API in `crates/yggdrasil-auth/src/session.rs`:

```rust
pub fn generate_token() -> String;
pub async fn create_session(db: &mongodb::Database, subject_id: &str, ttl: Duration) -> Result<Session, AuthError>;
pub async fn validate_session(db: &mongodb::Database, token: &str) -> Result<Option<Session>, AuthError>; // None = assente o scaduta
pub async fn delete_session(db: &mongodb::Database, token: &str) -> Result<(), AuthError>;
```

### Middleware di autenticazione e wiring RBAC

**Tenant-side** (`authenticate_tenant_user`), montato DOPO `resolve_tenant`
(richiede `TenantContext` già in extensions) e PRIMA di qualunque handler
protetto:

1. Estrae `SignedCookieJar`, cerca `ygg_session`.
2. Assente o `validate_session` ritorna `None` → `AuthRejection::Unauthenticated`
   (401 per rotte API; il cookie viene rimosso dalla risposta se presente ma
   invalido).
3. Sessione valida → `yggdrasil_acl::resolve_effective_roles(&state.mongo,
   &tenant_ctx.slug, &session.subject_id)` (funzione esistente, invariata;
   richiede l'intero `MongoContext`, non solo il `Database` del tenant, quindi
   il middleware usa `State(AppState)` oltre a `TenantContext`) → inserisce
   `EffectiveRoles` nelle extension di richiesta. Da qui in poi l'estrattore
   `Authorized` di `yggdrasil-acl` (già scritto, non modificato da questo
   pezzo) funziona esattamente come progettato.

**Platform-side** (`authenticate_platform_admin`), simmetrico ma senza
tenant: legge `ygg_platform_session`, valida contro
`yggdrasil_control.platform_sessions`; se valida inserisce un semplice
`PlatformAdminId(String)` nelle extension (nessun `EffectiveRoles`/RBAC
granulare, per la decisione presa sopra).

### Rotte

- `POST /{tenant}/login` — form/JSON `{username, password}`. Verifica contro
  `tenant_db.users`, crea sessione, imposta `ygg_session`.
- `POST /{tenant}/logout` — cancella la sessione (DB + cookie).
- `POST /platform/login`, `POST /platform/logout` — simmetrici su
  `platform_admins`/`platform_sessions`.
- Credenziali errate → 401 generico ("credenziali non valide"), nessuna
  distinzione fra username inesistente e password errata (evita
  enumerazione utenti).

### Setup mode e wizard di primo avvio

Nuova funzione in `yggdrasil-auth`:

```rust
pub async fn is_platform_bootstrapped(mongo: &MongoContext) -> Result<bool, AuthError>;
```

Vero solo se **tutte e quattro** le condizioni sono soddisfatte: esiste
almeno un tenant attivo (`yggdrasil_db::list_active_tenants`), esiste almeno
un `PlatformAdmin`, esiste almeno un `User` nel database del tenant di
default, esiste il documento `platform_config` (verificabile chiamando
`yggdrasil_asterisk_supervisor::load_config` e trattando
`PlatformConfigMissing` come "non esiste", non come errore fatale).

`main.rs`, dopo la connessione Mongo e PRIMA di caricare la configurazione
Asterisk: se `is_platform_bootstrapped` è `false` → **setup mode**: monta
SOLO il router HTTP/TLS (mai `run_with_asterisk`/il supervisore Asterisk),
con un middleware che reindirizza (307) qualunque rotta diversa da
`/setup*` verso `/setup`. Nessuna autenticazione richiesta su `/setup` (per
definizione, nessun account esiste ancora nello stato iniziale). Se `true`
→ percorso attuale invariato (carica config Asterisk, `run_with_asterisk`).

`/setup` è un wizard a 3 passi, ognuno con GET (mostra lo stato/form) e POST
(salva), sotto `/setup/platform-admin`, `/setup/tenant`, `/setup/config`.
Ogni GET ricalcola lo stato reale via query Mongo per decidere quale passo
mostrare — **resumibile**: un riavvio a metà wizard riprende dal passo
mancante, non richiede di ricominciare da capo.

1. **Platform admin** — form `display_name`/`username`/`email` (opzionale)/
   `password` (con opzione "genera casuale" lato client e toggle
   mostra/nascondi). Crea `PlatformAdmin` in `platform_admins`.
2. **Tenant + admin del tenant** — form slug/nome tenant, più gli stessi
   campi utente per l'admin di quel tenant. Chiama
   `yggdrasil_db::provision_tenant(&mongo, slug, display_name,
   &EMPTY_SET, &yggdrasil_acl::SEED_MIGRATIONS)`, dove `EMPTY_SET` è un
   `MigrationSet` vuoto definito localmente (stesso pattern già usato nei
   test esistenti di `yggdrasil-db`, es.
   `crates/yggdrasil-db/tests/provisioning.rs`) perché `yggdrasil-server`
   non possiede ancora migrazioni proprie di controllo. Il secondo set di
   migrazioni semina i ruoli built-in `tenant-admin`/`privacy-admin`
   nel nuovo DB del tenant — necessario perché lo step successivo assegna
   `tenant-admin`. Poi crea lo `User` in `tenant_{slug}.users` e
   `yggdrasil_acl::assign_roles(&mongo, &slug, &user_id,
   vec!["tenant-admin".to_string()])` (funzione esistente, invariata).
3. **Config Asterisk stub** — nessun input dall'operatore, un solo bottone
   "Scrivi configurazione di base". Scrive il documento `platform_config`
   (`_id: "asterisk"`) con: `ari_username`/`ari_password` generati
   casualmente; `health_check_interval`/`max_consecutive_health_check_failures`/
   `restart_backoff` con valori standard ragionevoli (stessi ordini di
   grandezza già usati nei test esistenti di `yggdrasil-asterisk-supervisor`);
   `download_url`, `public_keys`, `version` come **segnaposto chiaramente
   invalidi** (es. stringa vuota per `download_url`, lista vuota per
   `public_keys`) — non hanno un default sensato universale (dipendono dal
   deployment reale: URL di release, chiavi di firma), l'operatore li
   corregge manualmente in Mongo prima di poter avviare Asterisk per
   davvero. Questo è esplicitamente il significato di "configurazione stub"
   nella richiesta originale.

Al completamento dello step 3, l'handler cancella il `CancellationToken` di
shutdown (lo stesso già usato per `ctrl_c()` nel wiring del lifecycle
esistente), il layer HTTP si ferma pulito, `main()` stampa un messaggio
("Setup completato. Riavviare il servizio per attivare tutti i
sottosistemi.") ed esce con codice 0. Nessuna transizione dinamica
live a runtime (avvio di Asterisk nello stesso processo senza restart) —
esplicitamente fuori scope, per tenere la macchina a stati semplice.

### Gestione errori

`AuthError` (thiserror) in `yggdrasil-auth`: `InvalidCredentials`,
`WeakPassword`, `UsernameTaken`, `SessionExpired`,
`Db(#[from] mongodb::error::Error)`, `Acl(#[from] yggdrasil_acl::AclError)`.
Mapping HTTP: `InvalidCredentials` → 401; `WeakPassword`/`UsernameTaken` →
400; `SessionExpired` → 401 (cookie invalidato in risposta); `Db`/`Acl` →
500, loggati su stderr, mai esposti nel body (stesso stile già in uso nel
progetto). Zero `unwrap()`/`expect()`/`panic!()` in `src/` (incluso
`main.rs`), stesso vincolo di sempre in questo progetto.

## Test

`testcontainers-modules` (Mongo reale, stesso pattern già in uso in
`yggdrasil-db`/`yggdrasil-acl`/`yggdrasil-server`):

- Hashing password: round-trip hash→verify vero; password errata→verify
  falso; password troppo corta→`WeakPassword`.
- Sessione: crea→valida (subject_id corretto)→scaduta (expires_at nel
  passato)→`validate_session` ritorna `None`; logout cancella la sessione,
  tentativo di validazione successivo ritorna `None`.
- Middleware tenant: cookie assente→401; sessione valida→`EffectiveRoles`
  popolate e coerenti con una chiamata diretta a `resolve_effective_roles`
  con lo stesso `user_id`.
- Middleware piattaforma: simmetrico (cookie assente→401; sessione
  valida→richiesta autorizzata).
- Login: credenziali corrette→cookie impostato+200; sbagliate→401 generico
  identico sia per username inesistente sia per password errata; username
  duplicato in fase di creazione utente→400 (`UsernameTaken`, indice unico
  Mongo).
- `is_platform_bootstrapped`: falso su DB vuoto; falso se manca una sola
  delle quattro condizioni; vero solo quando tutte e quattro sono
  soddisfatte.
- Wizard end-to-end: i 3 step in sequenza producono `PlatformAdmin`,
  `TenantDocument`+`User`+`RoleAssignment` (con ruolo `tenant-admin`
  risolvibile in `Role` reali, seminati da `SEED_MIGRATIONS`), e documento
  `platform_config`; un riavvio simulato a metà (es. dopo lo step 1)
  riprende correttamente dallo step 2 mancante.
- Setup-mode redirect: qualunque rotta (inclusa `/{tenant}/login`)
  → redirect 307 verso `/setup` quando `is_platform_bootstrapped` è falso;
  nessun redirect quando è vero.
- Avvio: in setup mode, il processo non chiama mai
  `yggdrasil_asterisk_supervisor::load_config`/`run` (verificabile con lo
  stesso approccio già usato nel piano precedente: bind di una porta nota
  per Asterisk/ARI, verificata libera).

## Fuori scope (rimandato, non bloccante per questo spec)

- Account di gestione piattaforma con RBAC granulare (moduli/livelli) — solo
  flag semplice per ora.
- Creazione di ulteriori tenant dopo il primo (via account di gestione
  piattaforma) — il wizard crea solo il tenant di default; un'interfaccia
  per crearne altri è un pezzo futuro a sé.
- Transizione live (senza restart) da setup mode a modalità normale.
- Pulizia attiva delle sessioni scadute (indice TTL Mongo) — annotata come
  miglioramento futuro a costo quasi nullo.
- Policy di complessità password oltre alla lunghezza minima.
- Recupero password / reset via email.
- Qualunque interfaccia per modificare `download_url`/`public_keys`/
  `version` di `platform_config` dopo la scrittura del wizard — resta un
  intervento manuale su Mongo, come già deciso nel pezzo precedente.
