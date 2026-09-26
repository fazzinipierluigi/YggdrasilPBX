# yggdrasil-server — risoluzione tenant da path

Stato: approvato dall'utente (brainstorming 2026-09-26), pronto per writing-plans.

## Contesto

Il layer di avvio HTTP/TLS di `yggdrasil-server` (spec/piano precedenti, già mergiati
in `develop`) costruisce solo il bind di porte/TLS: `run()` accetta un `axum::Router`
opaco dal chiamante e lo serve senza modifiche, senza nessuna rotta applicativa reale,
nessuna estrazione tenant dal path, nessuna integrazione con `yggdrasil-db`/
`yggdrasil-acl`. Questo pezzo costruisce il primo livello di quel wiring: come una
richiesta HTTP in arrivo si lega a un tenant specifico e al suo database Mongo
dedicato (pattern database-per-tenant, ADR-0003, già implementato in `yggdrasil-db`).

Deciso con l'utente in una conversazione precedente (kickoff di questo pezzo): una
sola installazione `yggdrasil` serve tutti i tenant sotto un solo dominio; il tenant è
identificato da un segmento nel path URL (es. `/acme/...`), non dal dominio
(`tenant_routing = "domain"` resta riservato/non implementato nel layer HTTP/TLS).

**Fuori scope per questo pezzo, deliberatamente rimandato** (per scelta esplicita
dell'utente, per non bloccare questo lavoro su una decisione più grande non ancora
presa): il wiring dell'autorizzazione RBAC vera e propria (l'extractor `Authorized` di
`yggdrasil-acl` richiede un utente autenticato di cui risolvere i ruoli — nessun
meccanismo di autenticazione esiste ancora nel progetto, sarà l'oggetto di un
brainstorm separato) e l'aggancio del ciclo di vita di `yggdrasil-asterisk-supervisor`
al servizio `yggdrasil` (indipendente da questo pezzo, altro brainstorm separato).
Questo pezzo produce solo la risoluzione tenant-da-path e il contesto Mongo associato,
disponibile ai due pezzi successivi tramite un'estensione di richiesta.

## Decisioni di design

### Nuova funzione in `yggdrasil-db`

`list_active_tenants` (già esistente) non garantisce un ordine deterministico — non
basta prendere il suo primo elemento per determinare "il tenant creato per primo".
Aggiunta una funzione dedicata in `crates/yggdrasil-db/src/tenant.rs`, accanto a
`get_tenant`/`list_active_tenants`:

```rust
pub async fn default_tenant(ctx: &MongoContext) -> Result<Option<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    coll.find_one(doc! { "status": "active" })
        .sort(doc! { "created_at": 1 })
        .await
        .map_err(DbError::from)
}
```

(la firma esatta del builder `find_one().sort()` del driver `mongodb` va verificata
contro la versione reale in uso, `3.9.1`, prima di scrivere il piano — non assunta qui).

### Struttura delle rotte

Le rotte applicative (costruite da `main.rs`/dal futuro modulo di routing, non da
questo pezzo) vengono montate DUE volte sullo stesso `Router`: una sotto
`/{tenant}/...`, una identica alla radice `/...`. Questo pezzo fornisce la funzione
che, data una qualunque route già costruita, la monta in entrambe le posizioni:

```rust
pub fn mount_with_tenant_prefix(routes: Router<AppState>) -> Router<AppState> {
    Router::new()
        .nest("/{tenant}", routes.clone())
        .merge(routes)
}
```

### Risoluzione: middleware condiviso

Un middleware (`axum::middleware::from_fn_with_state`) gira prima di ogni handler
applicativo, con `MongoContext` come stato condiviso (`AppState`, il primo stato
condiviso di questo crate — finora `run()` non ne aveva bisogno):

1. Legge il path param `tenant` tramite `Path<HashMap<String, String>>` (extractor
   infallibile: una route senza quel capture group produce semplicemente una mappa
   senza quella chiave, non un errore).
2. Se presente: `TenantSlug::parse(&raw)` (già esistente in `yggdrasil-db`) poi
   `get_tenant`. Slug non valido come `TenantSlug` o non trovato in Mongo → 404.
   Trovato ma `status` diverso da `Active` (`Suspended`/`Provisioning`) → 403.
3. Se assente (richiesta alla radice, nessun prefisso tenant nel path): `default_tenant`.
   Nessun tenant attivo esiste ancora nel sistema (installazione appena fatta, prima
   che qualunque tenant sia stato provisionato) → 503, non un errore del client.
4. In caso di successo, inserisce un'estensione di richiesta
   `TenantContext { slug: TenantSlug, db: mongodb::Database }` (il database Mongo
   specifico di quel tenant, già risolto da `MongoContext::tenant(&slug)` — gli
   handler a valle e il futuro wiring RBAC lo leggono da lì, senza dover rifare la
   risoluzione).

Nessuna cache in memoria: ogni richiesta esegue una query Mongo (`get_tenant` o
`default_tenant`), per scelta esplicita YAGNI — una cache si aggiunge solo se e quando
misurata come reale collo di bottiglia.

### Errori

Un unico tipo `TenantResolutionError` (thiserror) nel nuovo modulo, con un
`IntoResponse` dedicato:

```rust
#[derive(Debug, Error)]
pub enum TenantResolutionError {
    #[error("tenant non trovato")]
    NotFound,

    #[error("tenant non attivo (stato: {0:?})")]
    NotActive(TenantStatus),

    #[error("nessun tenant di default disponibile (nessun tenant attivo nel sistema)")]
    NoDefaultTenant,

    #[error("errore database: {0}")]
    Db(#[from] DbError),
}
```

Mappatura: `NotFound` → 404, `NotActive` → 403, `NoDefaultTenant` → 503, `Db` → 500
(corpo generico, nessun dettaglio interno esposto — l'errore reale va solo loggato,
ma questo crate non ha ancora un layer di logging: per ora un `eprintln!`, coerente
con `main.rs` esistente, in attesa di un pezzo futuro che introduca `tracing`).

## Test

`testcontainers-modules` con Mongo reale (stesso pattern già in uso in
`yggdrasil-db`/`yggdrasil-acl`) per i casi che toccano davvero il database:

- Path param `tenant` presente e valido → `TenantContext` popolato con lo slug giusto
  e il database Mongo corretto.
- Path param assente → risolve il tenant di default (verificato con due tenant creati
  in ordine noto, il più vecchio vince).
- Slug sconosciuto (non presente in Mongo) → 404.
- Slug esistente ma `Suspended` → 403. Slug esistente ma `Provisioning` → 403.
- Nessun tenant attivo nel sistema e richiesta alla radice → 503.
- Le stesse identiche rotte applicative rispondono sia sotto `/{tenant}/...` sia alla
  radice (stessa richiesta di test, path diverso, stesso body/status atteso in caso
  di successo).

## Fuori scope (rimandato, non bloccante per questo spec)

- Autenticazione utente e wiring dell'extractor RBAC di `yggdrasil-acl` — richiede
  prima di decidere un meccanismo di autenticazione, non esistente nel progetto;
  brainstorm separato.
- Aggancio del ciclo di vita di `yggdrasil-asterisk-supervisor` al servizio
  `yggdrasil` — indipendente da questo pezzo, brainstorm separato.
- Cache in memoria della risoluzione tenant — YAGNI per ora.
- Qualunque rotta applicativa reale oltre al placeholder `/healthz` esistente — questo
  pezzo fornisce solo il meccanismo di montaggio/risoluzione, non nuove rotte di
  dominio.
- `tenant_routing = "domain"` — resta riservato/non implementato, deciso nel layer
  HTTP/TLS precedente.
