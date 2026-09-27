# Extensions, Trunks, Queues — entità di dominio con RBAC e generazione config Asterisk

Stato: approvato dall'utente (brainstorming 2026-09-27), pronto per writing-plans.

## Contesto

Il RBAC esplicito (`yggdrasil-acl`, completo e testato) e l'autenticazione utente
(`yggdrasil-auth`/wiring in `yggdrasil-server`, completato nel pezzo precedente) esistono
ma non sono mai stati usati da un handler HTTP reale con dati di dominio veri — solo nei
test dei rispettivi crate. `yggdrasil-telephony` esiste come crate ma è vuoto ("Fase 0:
scaffolding, nessuna logica applicativa ancora"). `yggdrasil-asterisk-supervisor` genera
oggi una configurazione Asterisk minima e statica (`asterisk.conf`/`http.conf`/`ari.conf`/
`pjsip.conf`), con un unico endpoint PJSIP fittizio ("sufficiente a dimostrare che Asterisk
parte e risponde... la configurazione da interni/trunk reali arriva con
`yggdrasil-telephony`", commento già presente nel codice).

Le funzionalità complete di Extensions/Trunks/Queues (hot-desking, provisioning telefoni,
strategie ACD avanzate, motore di routing dichiarativo) sono esplicitamente `[F2]` nel
catalogo funzionale (`docs/feature-catalog.md`), non Fase 0. Questo pezzo costruisce
**solo il minimo indispensabile** perché il criterio di uscita di Fase 0 in `STATE.md`
("`systemctl start yggdrasil` su macchina pulita produce un sistema in grado di
effettuare una chiamata") sia soddisfacibile: tre entità di dominio (Extension, Trunk,
Queue) con CRUD protetto da RBAC, generazione dinamica della configurazione PJSIP/dialplan/
code da quei dati, e un meccanismo per applicarla ad Asterisk in esecuzione. Il motore di
routing dichiarativo, l'IVR, il provisioning telefoni, l'hot-desking e le strategie ACD
avanzate restano `[F2]`, fuori scope qui.

## Decisioni di design

### Isolamento multi-tenant a livello Asterisk

Asterisk è un **singolo processo condiviso** per l'intera piattaforma (un solo `asterisk`
supervisionato da `yggdrasil`), mentre MongoDB è multi-tenant per database separati
(ADR-0003). Senza un meccanismo di isolamento, due tenant con lo stesso numero di interno
collidono nello stesso `pjsip.conf`/dialplan.

Soluzione: ogni sezione PJSIP generata ha un nome interno **qualificato per tenant**
(`{tenant_slug}-{numero}`, es. `acme-100`), e ogni endpoint ha `context = tenant-{slug}`
nel dialplan. L'operatore digita/vede solo il numero logico ("100"); l'unicità qualificata
per tenant evita collisioni senza richiedere unicità globale dei numeri.

### Modello dati (tenant-scoped, `_id` = identificatore dialabile/scelto)

```rust
// crates/yggdrasil-telephony/src/extension.rs
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Extension {
    #[serde(rename = "_id")]
    pub number: String,        // es. "100", unico nel tenant (Mongo _id)
    pub display_name: String,
    pub sip_username: String,  // default = number
    pub sip_password: String,  // generata random alla creazione, mai scelta dall'operatore
    pub created_at: mongodb::bson::DateTime,
}

// crates/yggdrasil-telephony/src/trunk.rs
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trunk {
    #[serde(rename = "_id")]
    pub name: String,          // slug scelto dall'admin, unico nel tenant
    pub display_name: String,
    pub host: String,
    pub port: u16,             // default 5060
    pub username: String,
    pub password: String,
    pub created_at: mongodb::bson::DateTime,
}

// crates/yggdrasil-telephony/src/queue.rs
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueStrategy {
    RingAll,
    LeastRecent,
    Random,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    #[serde(rename = "_id")]
    pub number: String,        // numero dialabile, unico nel tenant
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,  // numeri di Extension nello stesso tenant (non validati contro
                                // l'esistenza reale in questo pezzo — YAGNI, un membro
                                // inesistente produce solo una riga "member" inutile in
                                // queues.conf, nessun errore Asterisk)
    pub created_at: mongodb::bson::DateTime,
}
```

Nessuna migration/indice aggiuntivo necessario: l'unicità nel tenant è già garantita da
`_id` (indice primario Mongo, sempre unico). Collezioni: `extensions`, `trunks`, `queues`.

### RBAC — mappatura CRUD → `(Module, Level)`

Riuso integrale di `yggdrasil-acl` (`Module::{Extensions, Trunks, Queues}`,
`Level::{Nessuno, Elenco, Lettura, Scrittura}`, estrattore `Authorized`, tutti invariati):

| Operazione | Module | Level |
|---|---|---|
| `GET /{tenant}/extensions` (list) | `Extensions` | `Elenco` |
| `GET /{tenant}/extensions/{number}` | `Extensions` | `Lettura` |
| `POST/PUT/DELETE /{tenant}/extensions/...` | `Extensions` | `Scrittura` |

Stessa tripla per `trunks`/`queues` con il rispettivo `Module`. Wiring per rotta (pattern
già verificato contro il sorgente reale di axum e già in uso nei test di `yggdrasil-acl`):
ogni rotta è un `Router` a sé con `.route_layer(Extension(RequiredPermission { module,
level }))` (axum: `route_layer` avvolge solo le rotte già aggiunte al momento della
chiamata — un `Router` per rotta, poi `.merge()` di tutti), montato sopra
`authenticate_tenant_user` (popola già `EffectiveRoles`, invariato) e `resolve_tenant`.

### Generazione configurazione (`yggdrasil-telephony::generate_config`)

```rust
pub async fn generate_config(
    mongo: &yggdrasil_db::MongoContext,
    config_dir: &std::path::Path,
) -> Result<(), TelephonyError>;
```

Itera `yggdrasil_db::list_active_tenants(mongo)`, per ciascun tenant legge
`Extension`/`Trunk`/`Queue` dal proprio database e scrive, sovrascrivendo per intero ad
ogni chiamata (nessun merge incrementale, nessuno stato intermedio):

- `pjsip.conf`: per ogni `Extension`, sezioni `endpoint`/`auth`/`aor` con nome
  `{tenant_slug}-{number}`, `context = tenant-{slug}`; per ogni `Trunk`, sezioni
  `registration`/`auth`/`aor`/`endpoint` analoghe qualificate per tenant.
- `extensions.conf`: un context `[tenant-{slug}]` per tenant, con
  `exten => {number},1,Dial(PJSIP/{tenant_slug}-{number})` per ogni Extension e
  `exten => {number},1,Queue({tenant_slug}-{number})` per ogni Queue.
- `queues.conf`: una sezione `[{tenant_slug}-{number}]` per Queue, `strategy = ...`,
  `member => PJSIP/{tenant_slug}-{member_number}` per ogni membro.

Questo **sostituisce interamente** l'attuale generazione di `pjsip.conf` in
`crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs::generate_minimal_config`
(che oggi scrive un `test-endpoint` statico) — quella funzione perde la scrittura di
`pjsip.conf` e mantiene solo `asterisk.conf`/`http.conf`/`ari.conf` (bootstrap, invariati
nella logica).

### Chi chiama la generazione, e quando

`supervisor::run()` oggi chiama `generate_minimal_config` internamente come primo passo,
ma non ha (né deve guadagnare) accesso a Mongo. La generazione si sposta interamente in
`main.rs`, che diventa l'unico punto che orchestra: connessione Mongo → (ramo bootstrapped)
`generate_minimal_config(&asterisk_config)` (bootstrap) → `yggdrasil_telephony::
generate_config(&mongo, &asterisk_config.config_dir)` (telefonia) → `run_with_asterisk(...)`.
`supervisor::run()` non genera più nulla: diventa puro gestore del ciclo di vita del
processo (spawn/health-check/restart), assume che i file esistano già in `config_dir`
quando viene invocato.

### Applicare una modifica CRUD ad Asterisk in esecuzione

Nessun reload live (deciso con l'utente): ogni scrittura CRUD riuscita (create/update/
delete su Extension/Trunk/Queue) provoca un **riavvio completo** del processo Asterisk
supervisionato — stesso meccanismo di restart già testato per i crash, senza drenaggio
delle chiamate attive (coerente con ADR-0004, invariato).

Meccanismo: `supervisor::run()` guadagna un nuovo parametro
`reload: std::sync::Arc<tokio::sync::Notify>`. Il `select!` interno guadagna un terzo
ramo: se `reload.notified()` si risolve, il processo corrente viene ucciso e si passa
immediatamente a un nuovo giro del loop esterno **senza applicare il backoff** (non è un
crash, è un cambio di configurazione voluto — il backoff esponenziale resta riservato ai
crash reali). `main.rs` crea questo `Notify`, lo mette in un nuovo campo
`AppState.asterisk_reload: Arc<Notify>` (quarta ondata di aggiunta campo ad `AppState`,
stesso rischio già gestito 3 volte in questo progetto — ogni costruzione va aggiornata) e
lo passa anche a `supervisor::run()`.

Un handler CRUD che scrive con successo fa, in sequenza: scrive su Mongo → chiama
`yggdrasil_telephony::generate_config(&state.mongo, &config_dir)` (il path di
`config_dir` deve essere raggiungibile dall'handler — aggiunto come campo
`AppState.asterisk_config_dir: PathBuf`, quinta informazione portata da `main.rs` dentro
`AppState`) → `state.asterisk_reload.notify_one()`.

### Rotte

Per ciascuna delle tre entità, sotto `/{tenant}/...` (via `mount_with_tenant_prefix`,
invariato), protette da `authenticate_tenant_user` + `Authorized`:

- `GET /{tenant}/extensions` — lista (`Elenco`)
- `GET /{tenant}/extensions/{number}` — dettaglio (`Lettura`), 404 se assente
- `POST /{tenant}/extensions` — crea (`Scrittura`), genera `sip_password` random
  server-side, 409 se il numero esiste già
- `PUT /{tenant}/extensions/{number}` — sostituzione completa dei campi mutabili
  (`Scrittura`, semantica REST standard: stesso body di `POST` meno l'identificatore,
  `replace_one` senza upsert), 404 se assente. Per `Extension`, `sip_password` fa
  eccezione: NON è nel body di `PUT` (resta quello generato alla creazione, invariato) —
  rigenerarla è esplicitamente fuori scope per questo pezzo (vedi sezione Fuori scope).
- `DELETE /{tenant}/extensions/{number}` — elimina (`Scrittura`), 404 se assente

Stesse cinque rotte, stessa semantica, per `trunks` e `queues` (il body cambia coi campi
propri di ciascuna entità).

### Gestione errori

`TelephonyError` (thiserror, nuovo, in `yggdrasil-telephony`): `Db(#[from]
mongodb::error::Error)`, `Migration(#[from] yggdrasil_db::DbError)`, `Io(#[from]
std::io::Error)` (scrittura file config). Handler HTTP: errore di dominio (numero
duplicato) → 409; entità assente → 404; errore DB/IO → 500 con `eprintln!` (stesso stile
già stabilito nel pezzo precedente). Zero `unwrap()`/`expect()`/`panic!()` in `src/`.

## Test

`testcontainers-modules` (Mongo reale, stesso pattern già in uso in tutto il progetto):

- `yggdrasil-telephony`: CRUD di base per le tre entità (create/read/list/update/delete,
  duplicato → errore dedicato); `generate_config` con 1-2 tenant e dati noti, verifica
  contenuto esatto di `pjsip.conf`/`extensions.conf`/`queues.conf` (nomi di sezione
  qualificati per tenant, context corretto, nessuna collisione tra due tenant con lo stesso
  numero di Extension).
- `yggdrasil-server`: test HTTP reali su ciascuna rotta (200/201 con permesso sufficiente,
  403 con permesso insufficiente — riusa `Authorized`/`EffectiveRoles` già wired,
  404/409 sui casi di dominio), verifica che una scrittura riuscita notifichi
  `asterisk_reload` (un semplice check che `Notify` risulti "in attesa di essere
  consumato" non è osservabile direttamente — verificare invece che
  `generate_config` produca i file attesi su disco dopo la richiesta HTTP).
- `yggdrasil-asterisk-supervisor`: test che il nuovo ramo di reload in `supervisor::run()`
  forza un restart immediato (stesso fixture `fake_asterisk`/`fake_asterisk_lifecycle_test`
  già esistente, con un `Notify` notificato a metà test) **senza** attendere il backoff
  configurato (differenzia dal test di crash-restart già esistente, che invece verifica
  il backoff).
- `main.rs`/wiring: verifica che il ramo bootstrapped chiami `generate_config` prima di
  `run_with_asterisk` (stesso approccio già usato nel pezzo precedente: bind di una porta
  nota per verificare l'ordine di apertura).

## Fuori scope (rimandato, non bloccante per questo spec)

- Motore di routing dichiarativo (IVR, ring group, time conditions, inbound/outbound
  routes con pattern matching) — `[F2]`, pezzo futuro a sé.
- Provisioning telefoni (TFTP/HTTP, template per vendor) — `[F2]`.
- Hot-desking, PIN login — `[F2]`.
- Strategie ACD avanzate oltre a `RingAll`/`LeastRecent`/`Random` (es. `rrmemory`,
  `wanimate`, priorità agenti) — `[F2]`/`[F7]`.
- Validazione che i `members` di una Queue corrispondano a Extension realmente esistenti.
- Reload live senza interruzione delle chiamate attive — deciso di restare con restart
  completo per questo pezzo.
- Rigenerazione di `sip_password` per un'Extension esistente (`PUT` la lascia invariata) —
  richiederebbe un endpoint/azione dedicata, non necessaria per il criterio di uscita di
  Fase 0.
- CDR, registrazione chiamate, reportistica — moduli separati (§5 del catalogo).
