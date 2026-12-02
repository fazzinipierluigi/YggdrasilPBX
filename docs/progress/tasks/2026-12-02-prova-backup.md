# Prova preliminare del backup (Fase 2, pezzo 8, Task 1)

Data: 2026-12-02. Spec: `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`.
Piano: `docs/superpowers/plans/2026-12-02-phase2-backup.md`, Task 1 (cancello del piano).
Branch `feat/phase2-backup`, partito da `151a326`.

## Esito in breve

| Domanda | Risposta | Verdetto |
|---|---|---|
| 1. `age` su musl | `age` 0.13.0 compila nel binario statico; `build-release.sh` esce con 0. Cifra e decifra 1 MiB in streaming con X25519 e con `pq`. **Dalla 0.13 X25519 è deprecato** per la cifratura | **FUNZIONA CON AVVERTENZA** |
| 2. Permessi MongoDB | Con `readWriteAnyDatabase` funzionano `listCollections`, `listIndexes`, `createIndexes` su DB nuovo, `drop` di collezione; il DB sparisce dopo l'ultimo `drop`. **`dropDatabase` è negato** (`Unauthorized`). `renameCollection` fra DB invece **è permesso** | **FUNZIONA**, la spec sbaglia su `renameCollection` |
| 3. PIN di segreteria | Senza hash in `voicemail_written_pins` l'import **non** cambia nulla, con o senza file. Basta svuotare gli hash del tenant; un parametro per saltare l'import di **tutti** i tenant farebbe perdere i PIN cambiati dal telefono negli altri | **FUNZIONA**, il parametro non serve |
| 4. Stato del tenant | `Suspended` blocca login, pannello, REST, TUI e servizi ARI, ma con risposte generiche (non «ripristino in corso»). Toglie anche il tenant dalla **generazione della configurazione di Asterisk** e, a un riavvio, dal controllo di bootstrap. Manca `set_tenant_status`; manca una cancellazione di tutte le sessioni | **FUNZIONA CON AVVERTENZE**, tre vincoli |

Le correzioni alla spec e al piano sono in fondo, sotto «Vincoli per i task successivi».

## 1. `age` nel binario statico — FUNZIONA CON AVVERTENZA

### Versione, feature e licenze

```
$ cargo info age
age #rage #encryption
version: 0.13.0
license: MIT OR Apache-2.0
rust-version: 1.87
features:
 +default        = [legacy]
  legacy         = [legacy-decrypt]
  legacy-decrypt = []
  armor          = []
  async          = [dep:futures, dep:memchr]
  cli-common     = [dep:console, dep:is-terminal, dep:pinentry, dep:rpassword]
  plugin         = [age-core/plugin, dep:which, dep:wsl]
  ssh            = [dep:aes, dep:aes-gcm, … dep:rsa]
```

Versioni pubblicate (API di crates.io):

```
0.13.0 2026-12-01 False MIT OR Apache-2.0
0.12.1 2026-07-14 False MIT OR Apache-2.0
0.12.0 2026-07-13 False MIT OR Apache-2.0
```

La 0.13.0 è uscita **ieri** (2026-12-01). Il suo `CHANGELOG.md` dice:

- `legacy-decrypt` e `legacy` sono feature nuove; «gate the non-post-quantum APIs:
  `legacy-decrypt` exposes just decryption, while `legacy` also enables encryption.
  Default-enabled in this release, but expect these to be disabled by default in a future
  release.»
- Con `legacy`: `age::x25519::Identity::generate` e l'impl `age::Recipient` per
  `age::x25519::Recipient`.
- Nuovo tipo nativo `age::pq::{Identity, Recipient}` (stanza `mlkem768x25519`, ibrido
  ML-KEM-768 + X25519, identità `AGE-SECRET-KEY-PQ-1…` da 32 byte), non dietro feature.

In `src/native/x25519.rs`:

```rust
    #[cfg(feature = "legacy")]
    #[deprecated(
        since = "0.13.0",
        note = "This identity is not safe against future cryptographically-relevant quantum computers. Use age::pq::Identity::generate() instead."
```

e `#[deprecated(since = "0.13.0", note = "Classic X25519 recipients are not safe against
future cryptographically-relevant quantum computers. Use age::pq::Recipient for new
recipients; keep existing recipients for compatibility.")]` su `x25519::Recipient`.

Dipendenza aggiunta (`Cargo.toml` della workspace e `crates/yggdrasil-server/Cargo.toml`):

```toml
age = { version = "0.13.0", default-features = false, features = ["legacy"] }
```

Senza `ssh`, `plugin`, `armor`, `async`, `cli-common` (nessuna è predefinita). `legacy` è
tenuta esplicita perché la spec chiede X25519 e il crate annuncia che smetterà di essere
predefinita; `age::pq` e `IdentityFile` per righe `AGE-SECRET-KEY-PQ-1…` non la richiedono.

Crate nuovi nel `Cargo.lock`: 64. Licenze (da `cargo metadata`), tutte permissive:

| Licenza | Crate |
|---|---|
| MIT OR Apache-2.0 (in tutte le grafie) | `age`, `age-core`, `aead`, `chacha20poly1305`, `hpke`, `ml-kem`, `x-wing`, `p256`/`p384`/`p521`, `scrypt`, `secrecy`, `fluent*`, `unic-langid*`, … |
| MIT | `bech32`, `cookie-factory`, `i18n-config`, `i18n-embed`, `i18n-embed-fl`, `i18n-embed-impl` |
| BSD-3-Clause | `curve25519-dalek` 4.1.3 e 5.1.0, `x25519-dalek` 3.0.0 |
| MIT OR Apache-2.0 OR BSD-1-Clause | `fiat-crypto` 0.2.9 e 0.3.0 |
| Apache-2.0 OR GPL-2.0-only | `self_cell` 1.3.0 (si usa sotto Apache-2.0) |

Nessun crate con `ring`, `openssl` o codice C: `age` è Rust puro.

### Test minimo

`crates/yggdrasil-server/tests/age_smoke.rs` (il Task 2 lo sostituisce): 1 MiB scritto a
pezzi da 64 KiB in `Encryptor::wrap_output`, riletto a pezzi da 64 KiB da
`Decryptor::decrypt`; intestazione `age-encryption.org/v1`; identità riletta dalla sua
stringa segreta (la riga del file delle chiavi); un'identità estranea non apre il file e
l'elenco «estranea + giusta» sì (si provano tutte). Due casi: X25519 (con
`#[allow(deprecated)]`) e `pq`.

```
$ TMPDIR=$PWD/target/tmp cargo test -p yggdrasil-server --test age_smoke
running 2 tests
test pq_cifra_e_decifra_un_mib_in_streaming ... ok
test x25519_cifra_e_decifra_un_mib_in_streaming ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.47s
```

Senza `#[allow(deprecated)]` la prima versione del test dava:

```
warning: use of deprecated associated function `age::x25519::Identity::generate`: This identity is not safe against future cryptographically-relevant quantum computers. Use age::pq::Identity::generate() instead.
```

che con `cargo clippy … -D warnings` è un errore.

### Build di release (musl, statico)

```
$ YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh
   Compiling ml-kem v0.3.4
   Compiling hpke v0.15.2
   Compiling age-core v0.13.0
   Compiling age v0.13.0
…
tarball firmato: …/packaging/dist/yggdrasil-0.1.0-linux-x86_64.tar.gz
strumento di verifica: …/packaging/dist/yggdrasil-sign-linux-x86_64
… 6:52,86 total
[exit 0]

$ file yggdrasil
yggdrasil: ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, … not stripped
```

### Dimensione del binario

| Build | `yggdrasil` (byte) |
|---|---|
| Tarball delle 17.46 di oggi, senza `age` (codice di qualche commit prima di `151a326`) | 184 502 272 |
| `age` nelle dipendenze ma non usato (stato di questo commit) | 184 422 464 |
| `age` usato davvero (sonda temporanea in `main.rs`, non committata: cifra e decifra con X25519 e `pq`, legge un `IdentityFile`) | 184 972 304 |

Una dipendenza non usata non entra nel binario (il linker la scarta): la seconda riga è
uguale alla prima a meno delle differenze di codice fra i due commit. L'aumento vero è la
differenza fra la terza e la seconda riga: **549 840 byte (537 KiB, +0,30 %)**. Nella
terza build `strings yggdrasil | grep -c age-encryption.org` → 5.
Dopo la sonda `main.rs` è tornato com'era e una quarta build (exit 0) ha rifatto il tarball
in `packaging/dist/` senza la sonda: 184 422 464 byte, identico alla seconda riga.

## 2. Permessi MongoDB con `readWriteAnyDatabase` — FUNZIONA, `dropDatabase` NO

Prova con le immagini ufficiali `mongo:8` (8.3.17, la serie della matrice di
installazione) e `mongo:5.0.6` (la versione dei testcontainers), autenticazione attiva
(`MONGO_INITDB_ROOT_USERNAME`), utente creato come in `docs/mongodb.md`:

```javascript
db.getSiblingDB("admin").createUser({user:"ygg", pwd:"…", roles:[{role:"readWriteAnyDatabase", db:"admin"}]})
```

Script `prova.js` eseguito con `mongosh` (8) e `mongo` (5.0.6) come utente `ygg`; ogni
operazione stampa `OK` o `NO` con l'errore. Container chiamati `ygg-prova-backup-*`,
cancellati alla fine (`docker ps -a | grep -c ygg-prova-backup` → 0).

```
=== mongo:8 (db version v8.3.17), shell mongosh
ruoli: [{"role":"readWriteAnyDatabase","db":"admin"}]
OK   insert nel DB del tenant -> true
OK   createIndex nel DB del tenant -> "username_1"
OK   listDatabases (nameOnly) -> ["admin","config","local","tenant_acme"]
OK   listCollections -> ["users"]
OK   listIndexes -> ["_id_","username_1"]
OK   createIndexes su DB nuovo (crea DB e collezione) -> 1
OK   insert nel DB temporaneo -> true
OK   createCollection esplicita -> 1
OK   DB temporaneo elencato -> true
OK   deleteMany sulla collezione vera -> 1
OK   drop di una collezione (users) -> 1
OK   drop dell'ultima collezione (extensions) -> 1
OK   DB temporaneo sparito dopo l'ultimo drop -> true
OK   ricrea il DB temporaneo -> 1
NO   dropDatabase -> Unauthorized not authorized on tenant_acme__ripristino to execute command { dropDatabase: 1, … $db: "tenant_acme__ripristino" }
OK   DB temporaneo sparito dopo dropDatabase -> false
```

Con `mongo:5.0.6` le stesse righe `OK`, e `dropDatabase` risponde
`{"ok":0, … "code":13, "codeName":"Unauthorized"}`; il DB resta elencato.

`renameCollection` fra due DB (comando su `admin`, destinazione inesistente), su tutte e due
le versioni:

```
renameCollection fra DB: {"ok":1}
tenant_altro: ["users"] docs 1
tenant_acme: []
```

**Risposte.**

- `listCollections`, `listIndexes`, `createIndexes` su un DB nuovo (crea DB e collezione),
  `insert`, `deleteMany`, `drop` di una collezione: permessi.
- Il DB temporaneo sparisce da `listDatabases` quando si cancella la sua ultima collezione.
- `dropDatabase` **non** è permesso: `readWriteAnyDatabase` non ha l'azione `dropDatabase`
  (ce l'ha `dbAdminAnyDatabase`). Il driver Rust (`Database::drop`) manda proprio
  `dropDatabase`: fallirebbe in produzione e passerebbe nei testcontainers senza
  autenticazione.
- `renameCollection` fra DB **è** permesso a `readWriteAnyDatabase`, al contrario di quanto
  scrive la spec (§7.2, passo 4). La scelta del DB temporaneo con copia resta valida per
  altri motivi: un rename fra DB è comunque una copia più un `drop` (non atomico), fallisce
  se la destinazione esiste senza `dropTarget`, e la copia controllata dal servizio verifica
  conteggi e indici.

Come il Task 3 cancella il DB temporaneo: vedi il vincolo V2.

## 3. PIN di segreteria — l'import senza hash non tocca nulla

### Codice

`import_from_file` (`crates/yggdrasil-telephony/src/config_gen_voicemail.rs:263-303`):

- file mancante: `Err(error) if error.kind() == NotFound => return Ok(0)` (riga 269);
- altrimenti legge `file` (PIN del `voicemail.conf`), `stored` (PIN delle caselle **attive**
  del database, righe 278-284) e `written` (hash di `voicemail_written_pins`, righe
  286-288) dei tenant citati nel file, e importa `changed_pins(&file, &written, &stored)`
  (riga 289) con `set_box_pin`.

`changed_pins` (stesso file, righe 209-223) tiene un PIN del file solo se

```rust
        .filter(|(_, pin)| phone_pin_valid(pin))
        .filter(|(key, pin)| stored.get(*key).is_some_and(|current| current != *pin))
        .filter(|(key, pin)| {
            written
                .get(*key)
                .is_some_and(|hash| *hash != written_pin_hash(&key.1, pin))
        })
```

`written.get(key)` è `None` senza hash: `is_some_and` è falso e il PIN è scartato. Lo dice
anche il commento (riga 205): «Senza un hash registrato vince il database.»

I chiamanti, tutti con `GENERATE_LOCK`:

| Dove | Riga | Cosa |
|---|---|---|
| `config_gen.rs`, `generate_config_at` | 3074 | `vm::import_from_file(mongo, &voicemail_path).await?;` prima di leggere i tenant |
| `config_gen.rs`, `commit_voicemail_conf` | 3630 | rilettura prima della rinomina; se importa qualcosa rigenera il file con le caselle rilette |
| `config_gen.rs`, `commit_voicemail_conf` | 3660 | `vm::remember_written(mongo, &contents)`: dopo la rinomina riscrive gli hash dei PIN scritti |
| `config_gen_voicemail.rs`, `import_voicemail_pins` | 313-314 | l'osservatore del file (`crates/yggdrasil-server/src/voicemail_watch.rs`) |

### Risposte

- **Senza hash e con il file:** l'import non sovrascrive nessun PIN di MongoDB (0 importati).
- **Senza file:** `Ok(0)`, nessuna lettura del database.
- **Con gli hash di oggi ancora presenti:** il PIN del file viene importato solo se diverso
  dall'hash, cioè solo se il telefono lo ha cambiato dopo l'ultima generazione e
  l'osservatore non lo ha ancora importato. È il caso che il §7.4 vuole evitare, ed è
  raro ma reale (l'osservatore può essere in ritardo o il servizio fermo).
- **Dove saltare l'import:** non serve un parametro. `generate_config_at` rigenera **tutti** i
  tenant attivi e l'import legge tutti i tenant del file: un parametro «salta l'import»
  farebbe perdere i PIN cambiati dal telefono negli **altri** tenant (la generazione
  riscrive il file con i PIN del database e `remember_written` registra i nuovi hash).
  Basta svuotare `voicemail_written_pins` del tenant ripristinato dopo aver copiato le
  caselle e prima della rigenerazione: sia l'osservatore sia le due chiamate della
  generazione restituiscono 0 per quel tenant. Vedi il vincolo V3.

### Prova

Test nuovo `restore_without_written_hashes_keeps_the_database_pin` in
`crates/yggdrasil-telephony/tests/config_gen_voicemail.rs`: genera (PIN 4711), scrive nel
file un PIN 5678 «dal telefono», scrive nel database il PIN del backup 2468.
Controprova: con gli hash presenti l'import riporta 5678 (1 importato). Poi, svuotati gli
hash, l'import restituisce 0, la generazione scrive `100 => 2468,` e registra l'hash di
2468; senza file l'import restituisce 0 e il PIN del database resta.

```
$ TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock cargo test -p yggdrasil-telephony --test config_gen_voicemail
running 15 tests
…
test panel_reset_survives_a_generation_that_never_renames ... ok
test pin_changed_from_phone_survives_regeneration ... ok
test restore_without_written_hashes_keeps_the_database_pin ... ok
…
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.59s
```

## 4. Stato `Suspended`, sessioni — FUNZIONA CON AVVERTENZE

### Dove si legge lo stato

| Dove | Riga | Effetto con `Suspended` |
|---|---|---|
| `yggdrasil-db/src/tenant.rs`, `list_active_tenants` | 36-44 | filtro `status: "active"`: il tenant sparisce da tutti i chiamanti sotto |
| `yggdrasil-db/src/tenant.rs`, `default_tenant` | 69-75 | primo tenant **attivo** per `created_at`: le rotte senza prefisso passano al tenant attivo successivo, o 503 se non ce n'è |
| `yggdrasil-db/src/tenant.rs`, `provision_tenant` | 120-123 | `Err(DbError::TenantNotActive)`, non lo riattiva |
| `server/src/tenant.rs`, `resolve_tenant` | 130-132 | REST `/{tenant}/…`: `TenantResolutionError::NotActive` → **403** senza corpo |
| `server/src/login.rs`, `active_tenant` | 195 | login web e TUI: risponde come un utente inesistente («credenziali non valide», con la verifica fittizia della password) |
| `server/src/ui_auth.rs`, `authenticate_tenant` | 2046 | pannello e server function: `Unauthenticated` → redirect al login (test `suspended_tenant_redirects_to_login`) |
| `server/src/tui_channel/session.rs`, `login_tenant` | 340 | TUI: come il login web; le richieste successive passano da `ui_auth` (sopra) |
| `server/src/call_services/mod.rs`, `tenant_db` | 559 | parcheggio, paging, filtro segretaria, conferenze: il canale va al ramo di riserva |
| `server/src/sound_recorder.rs`, `find_target` | 213 | registrazione degli audio dal telefono rifiutata |
| `telephony/src/config_gen.rs`, `generate_config_at` | 3076 | **il tenant non entra nella configurazione di Asterisk** |
| `telephony/src/config_gen.rs`, `approved_trunk_hosts` | 219 | host dei trunk del tenant esclusi |
| `yggdrasil-auth/src/bootstrap.rs`, `is_platform_bootstrapped` | 8-13 | senza tenant attivi la piattaforma risulta **non inizializzata** |
| `server/src/main.rs` | 354 | `is_platform_bootstrapped` all'avvio sceglie fra servizio normale e procedura guidata |
| `server/src/setup.rs`, `current_step` | 137-145 | senza tenant attivi il passo è `/setup/tenant` |
| altri: `voicemail/notify.rs:444`, `services/queue_agents.rs:487`, `security/check.rs:582` | | il tenant è saltato (avvisi email, agenti delle code, controllo di sicurezza) |

### Cosa vede un utente del tenant

- **Login (web e TUI):** «credenziali non valide», come per un utente inesistente.
- **Pannello già aperto:** alla richiesta successiva torna alla pagina di login.
- **REST:** 403 senza corpo su `/{tenant}/…`; senza prefisso la richiesta va al tenant
  predefinito, che non è più lui (la sessione non vale lì: 401).
- **TUI collegata:** la richiesta successiva non è autenticata.
- **Telefoni:** le chiamate base continuano finché la configurazione di Asterisk non viene
  rigenerata; i servizi via ARI (parcheggio, paging, segretaria, conferenze, registrazione
  degli audio) sono rifiutati subito.

Nessuno vede «ripristino in corso»: la spec (§7.2, passo 5) lo promette, il codice di oggi
no. Vedi il vincolo V4.

### `set_tenant_status`

Non esiste. In `yggdrasil-db/src/tenant.rs` ci sono solo `get_tenant`,
`list_active_tenants`, `list_tenant_slugs`, `default_tenant`, `provision_tenant`; nessun
`update_one` su `tenants` cambia lo stato (l'unico passaggio è `Provisioning → Active`
dentro `provision_tenant`). Serve, vedi il vincolo V5.

### Cancellare tutte le sessioni di un tenant

Non esiste. `yggdrasil-auth/src/session.rs` ha `create_session`, `validate_session` e
`delete_session` (riga 63, `delete_one` per un solo token). Le sessioni del tenant stanno
nella collezione `sessions` (`TENANT_SESSIONS_COLLECTION`, riga 9) del DB del tenant, che è
fra le escluse dal backup: dopo un ripristino le sessioni di oggi resterebbero valide. Serve
un `delete_many({})` su quella collezione (vedi il vincolo V5).

## Vincoli per i task successivi

**V1 — `age` 0.13: X25519 è deprecato (Task 2).** `age::x25519::Identity::generate` e
`age::x25519::Recipient` danno `deprecated` dalla 0.13.0, quindi `clippy -D warnings`
fallisce senza `#[allow(deprecated)]`. Due strade:

- **(a) proposta:** usare `age::pq` (ibrido ML-KEM-768 + X25519, formato age v1, stanza
  `mlkem768x25519`, identità `AGE-SECRET-KEY-PQ-1…`). Nessuna deprecazione, nessuna feature
  da tenere accesa, protezione anche contro il «registra oggi, decifra domani» (un backup
  scaricato contiene password SIP e dei trunk). Prova: test
  `pq_cifra_e_decifra_un_mib_in_streaming`. Nel piano, Task 2: `recipient() ->
  age::pq::Recipient`, `parse_identity(text) -> age::pq::Identity`; nella spec §5.2
  «destinatario `pq` (ML-KEM-768 + X25519)» al posto di «destinatario X25519» e
  `AGE-SECRET-KEY-PQ-1…` al posto di `AGE-SECRET-KEY-1…`. La feature `legacy` si può
  togliere dalla dipendenza. Limiti: il destinatario pubblico è lungo (1216 byte, circa
  2000 caratteri in Bech32), ma non si mostra mai; per aprire un backup a mano serve uno
  strumento `age`/`rage` con il supporto post-quantistico.
- **(b)** restare su X25519 come dice la spec, con `#[allow(deprecated)]` limitato alle due
  funzioni di `KeyRing` e la feature `legacy` esplicita (già così in `Cargo.toml`).

La scelta è dell'utente. Senza una sua risposta il Task 2 segue la spec, cioè (b), e lo
segnala nel suo rapporto.

**V2 — DB temporaneo (Task 3).** `drop_temp_database` non usa `Database::drop`
(`dropDatabase`, negato a `readWriteAnyDatabase`): elenca le collezioni
(`list_collection_names`) e le cancella una per una con `Collection::drop`; il DB sparisce
da solo. Il test `temp_database_is_dropped` controlla che il nome non sia più in
`list_database_names`. I testcontainers non hanno l'autenticazione: un test che usasse
`dropDatabase` passerebbe lo stesso, quindi la regola va rispettata nel codice, non solo nei
test. Nella spec §7.2, passo 4, la frase su `renameCollection` va corretta: il rename fra DB
è permesso, la copia si sceglie per verifica di conteggi e indici e per la non atomicità del
rename fra DB.

**V3 — PIN (Task 4).** Nessun parametro nuovo su `generate_config_at`/`generate_config`. Il
ripristino a caldo, dopo aver scritto `voicemail_boxes` e prima della rigenerazione, svuota
`voicemail_written_pins` del tenant (`delete_many({})`). L'interfaccia `Regenerate` del
piano diventa «rigenera e ricarica» senza «senza import dei PIN». Se si vuole una difesa in
più, il parametro va **per tenant** (`skip_pin_import_for: Option<&TenantSlug>` passato fino
a `import_from_file`, che filtra il tenant in `tenants_of`), mai globale. Nella spec §7.4,
«salta l'import da file per quel giro» diventa «svuota gli hash del tenant: senza hash
l'import non tocca le sue caselle (provato)».

**V4 — Sospensione e configurazione di Asterisk (Task 4).** Con il tenant `Suspended`
qualunque rigenerazione (modifica di un altro tenant, osservatore della segreteria,
pianificatore degli orari) lo toglie da `pjsip.conf`, `extensions.conf` e `voicemail.conf` e
fa il reload: i suoi telefoni si deregistrano e le chiamate nuove falliscono, contro il §7.2
passo 5 («le chiamate continuano con la configurazione di Asterisk in vigore»). Proposta:
durante il ripristino si tiene un lucchetto che le rigenerazioni rispettano (per esempio il
ripristino prende `GENERATE_LOCK` tramite una funzione pubblica di `config_gen` per i passi
6-8, oppure la generazione include i tenant `Suspended`, che `list_active_tenants`
esclude). La scelta più semplice e sicura: la generazione usa i tenant `Active` **e**
`Suspended` (una funzione `list_configured_tenants`), perché un tenant sospeso per
ripristino deve continuare a telefonare; resta però da decidere se un tenant sospeso per
altri motivi debba sparire da Asterisk. Inoltre «ripristino in corso» non esiste: o si
aggiunge (un messaggio per `Suspended` in login, pannello e REST, per esempio 503 con
corpo), o la spec dice «il tenant risponde come sospeso (403 alla REST, login rifiutato)».

**V5 — Funzioni mancanti (Task 4).**

- `yggdrasil_db::set_tenant_status(ctx, slug, from: TenantStatus, to: TenantStatus) ->
  Result<bool, DbError>`, con `update_one({_id, status: from}, {$set: {status: to}})`:
  confronto e scambio, così due ripristini o un provisioning concorrente non si pestano.
- `yggdrasil_auth::session::delete_all_sessions(db, collection) -> Result<u64, AuthError>`
  (`delete_many({})`) per il passo 9.

**V6 — Tenant sospeso e riavvio (Task 4, rischio).** Se il servizio riparte con l'unico
tenant `Suspended` (ripristino interrotto da un crash, o il caso «resta `Suspended`» del
§7.2), `is_platform_bootstrapped` (`bootstrap.rs:8-13`) restituisce falso e il servizio
parte nella procedura guidata. `create_tenant_step` rifiuta lo stesso slug ma permette di
creare un tenant nuovo con un amministratore nuovo. Proposta: `is_platform_bootstrapped`
conta i tenant registrati in qualunque stato (`list_tenant_slugs`) e `default_tenant`
resta sugli attivi; in alternativa all'avvio un tenant `Suspended` con il DB temporaneo
`tenant_<slug>__ripristino` presente si segnala nel log e in `check-security`.

**V7 — Refuso nella spec.** §7.3 passo 1: `chiave.age-identity` va letto
`chiavi.age-identity` (come §5.2 e la tabella dei valori).

## Come rifarla

- Domanda 1: `TMPDIR=$PWD/target/tmp cargo test -p yggdrasil-server --test age_smoke`, poi
  `YGGDRASIL_SIGNING_KEY=… packaging/build-release.sh` e
  `tar xzf packaging/dist/yggdrasil-0.1.0-linux-x86_64.tar.gz yggdrasil && stat -c %s yggdrasil`.
- Domanda 2: il contenitore `docker run -d --name ygg-prova-backup-mongo-8 -e
  MONGO_INITDB_ROOT_USERNAME=root -e MONGO_INITDB_ROOT_PASSWORD=… mongo:8`, l'utente creato
  come in `docs/mongodb.md`, poi le operazioni elencate sopra con `mongosh -u ygg
  --authenticationDatabase admin`; `docker rm -f ygg-prova-backup-mongo-8` alla fine.
- Domanda 3: `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock
  cargo test -p yggdrasil-telephony --test config_gen_voicemail restore_without_written_hashes`.
