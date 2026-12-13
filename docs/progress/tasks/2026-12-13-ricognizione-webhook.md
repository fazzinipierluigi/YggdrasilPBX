# Ricognizione dei webhook (Fase 4, pezzo 9, Task 1)

Data: 2026-12-13. Spec: `docs/superpowers/specs/2026-12-13-phase4-webhooks-design.md` (§7-§11, §18-§19,
§22, §25). Piano: `docs/superpowers/plans/2026-12-13-phase4-webhooks.md`, Task 1, con le ruling P1-P14 del
ledger di pre-flight. Base: `18097fd`.

Metodo: tipi e servizi con codebase-memory e lettura dei sorgenti; letterali, script e sorgenti
di `reqwest` con grep e lettura.

## Esito in breve

| Voce | Esito |
|---|---|
| `V1Caller::level` | per un'applicazione: `Nessuno` se `!grantable_to_applications(module)`, altrimenti il **massimo** dei livelli delle `grants` di quel modulo, `Nessuno` se assenti; i webhook replicano la regola sulle `grants` di `CachedApp` |
| Regola dei tipi e della vista | `events::subscription` (tipo → `caller.permits(modulo, livello)`, catalogo in `events::catalog::CATALOG`); `numbers_visible` = `PersonalData: Lettura`; stessa regola per `CachedApp.grants` |
| Cursore del registro | `services::page::{PageRequest{limit,after}, Page{items,next_after}, join_key, split_key}` (separatore `\u{1f}`), `ListResponse::from_page(Page<T>)` codifica `next_after` come `Cursor`; `invalid_cursor()` (pub(crate)) dà l'errore `cursor` |
| `AppState` nei test | costruito a mano con `services: Default::default()` (es. `tests/it/api_v1_inventory.rs:44`): `ServicesShared` ha `Default`, quindi il campo `webhooks` non cambia nessun test |
| `reqwest` | 0.13.5, già nel `Cargo.lock` (dev-dependency del server e dipendenza di altri crate): **nessun crate nuovo**, `git diff Cargo.lock` = una riga (`hmac 0.12.1` in `yggdrasil-server`) |
| `test-fixtures` nel rilascio | **non entra**: `cargo tree -p yggdrasil-server -e normal,build -f '{p} {f}'` non lo mostra; nessun uso in `packaging/` né in `.github`; la build di rilascio è `cargo build --release --locked -p yggdrasil-server --bin yggdrasil` (`packaging/container-build-release.sh:32`), resolver 2, e l'autodipendenza con la feature è una dev-dependency |
| Porte 18100 e 18101 | **libere** (nessun riscontro nel repository); il container alt (`SIPP_ALT_IP`) dopo la 16c serve solo le sezioni 16f-16s (REGISTER, UAS su 5090/5091, provisioning, operatore TLS su 5071) e non ha processi `pystart` che durino oltre la sezione che li avvia |
| Interno, DID, aiuti | vedi sotto |
| CA e `/etc/hosts` | vedi sotto |
| Riavvio e cookie | sessioni e token sopravvivono a `svc_restart` |
| Filtro della f4a | `/api/v1/applications` è già escluso per prefisso (copre le 10 rotte del tenant); serve solo il prefisso `/api/v1/platform/webhook-networks` |
| Nomi | `f4k`, `f4k-ricevitore.test`, `f4k-interno.test`, `f4k-app`, `f4k-full`, `f4k-privacy`: nessun riscontro in `in-container-test.sh` e `install-test.sh` |
| Scostamenti | tre, in fondo |

## Chiamate di `reqwest` 0.13.5 per il Task 2 (spec §11.5)

Tutto già disponibile con le feature predefinite (`default-tls` = rustls + `rustls-platform-verifier`,
`http2`, `charset`, `system-proxy`); per leggere il corpo a pezzi basta `Response::chunk()`
(`stream` non serve).

```rust
let client = reqwest::Client::builder()
    .dns_resolver(Arc::new(TenantResolver { .. }))        // Arc<R: Resolve> (IntoResolve); anche R direttamente
    .redirect(reqwest::redirect::Policy::none())
    .no_proxy()                                           // vince su system-proxy e HTTPS_PROXY
    .pool_max_idle_per_host(2)
    .pool_idle_timeout(Duration::from_secs(30))
    .connect_timeout(timings.connect)                     // 5 s
    .timeout(timings.request)                             // 10 s, dall'inizio della connessione alla fine del corpo
    // solo con la politica dei test:
    .tls_certs_merge([reqwest::Certificate::from_pem(&pem)?])
    .build()?;
```

- `Resolve::resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving`, dove `Resolving =
  Pin<Box<dyn Future<Output = Result<Addrs, BoxError>> + Send>>` e `Addrs = Box<dyn Iterator<Item =
  SocketAddr> + Send>`; `Name::as_str()` dà il nome. La porta dell'URL **sostituisce** quella degli
  `SocketAddr` restituiti (porta 0 → quella dello schema). Un host che è un IP letterale non passa
  dal risolutore (come dice il §11.3): il controllo va fatto prima della richiesta.
- **La radice di prova convive** col verificatore della piattaforma: `tls_certs_merge` (e
  `add_root_certificate`) con radici non vuote costruiscono `Verifier::new_with_extra_roots(...)` su
  unix non-Android, cioè radici di sistema **più** le nostre; `tls_certs_only` le sostituirebbe. Il
  ripiego «solo la radice di prova» del §11.5 quindi non serve.
- **Le radici di sistema si leggono alla costruzione del client**, non alla singola connessione
  (`rustls-platform-verifier` 0.7.1, `others.rs`: «one set of certificates per-verifier»):
  un client già costruito non vede una CA aggiunta dopo. È per questo che la f4k riavvia il servizio
  dopo aver messo la CA (la cache dei client riparte vuota). Se l'archivio di sistema è vuoto e non ci
  sono radici extra, `Client::build` fallisce («No CA certificates were loaded from the system»):
  l'errore va gestito (codice `internal`/`tls`, mai il testo del crate).
- Linux: `rustls-native-certs` 0.8.4 con `openssl-probe` 0.2.1 legge `SSL_CERT_FILE`/`SSL_CERT_DIR`,
  poi `/etc/ssl/certs/ca-certificates.crt` (Debian), `/etc/pki/tls/certs/ca-bundle.crt`
  (Fedora/RHEL), `/etc/ssl/cert.pem` (Alpine) e le cartelle `/etc/ssl/certs`, `/etc/pki/tls/certs`.

## Step 2: prova end-to-end `f4k`

- **Valori del piano confermati**: sezione `f4k` con `[f4k]=16c`, dopo la `f4j` (che è l'ultima prima
  dei controlli finali, `if want f4j` a riga 20300); destinatario `whreceiver.py` nel container alt;
  porte **18100** (HTTP) e **18101** (HTTPS). `run.sh pystart <nome> <script.py> …` lancia
  `python3 -I /sipp/<script>` (la cartella è un bind mount in sola lettura; il nome dello script è di
  lettere, cifre, punti e trattini) e `run.sh put-file <nome> <base64>` scrive `/work/<nome>`
  (stessa regola sul nome): il file di comando e il segreto passano di lì.
- **Chiamata con risposta** (modello: f4c, righe 15223-15900): il provider chiama un DID con
  `sipp_relay prov start … -sf /sipp/call-noauth.xml -s "$did" -d 6000 -m 1 "$pbx"`; il telefono
  dell'interno risponde con `sipp_relay tel start … -sf /sipp/uas.xml -p "$porta" -m 1` dopo il
  `REGISTER` (`register.xml` con `-key contact_port`). Occupati: interni 100-101, 147-149, 151-158,
  160, 166-168, 173-174, 182, 184-188, 190-191, 290; porte telefono fino a 5127; DID `06120000xx`
  fino a `0612000182` e 0612345678. **Proposta per la f4k**: interno `201`, porta `5128`, DID
  `0612000201`, chiamante `0699887766` (usato anche dalla f4c: va bene, le sezioni non si
  sovrappongono); i soli riscontri di «201» nello script sono codici HTTP e 5126-5130 non compaiono.
  Il Task 8 li ricontrolla sull'intero script prima di usarli.
- **Riga in `/etc/hosts`**: nessuna sezione lo fa oggi. Nel container del prodotto è un bind mount di
  Docker: `echo "$ip nome" >>/etc/hosts` funziona, `sed -i` **no** (rinomina un file montato:
  «Device or resource busy»). Per togliere le righe: `grep -v nome /etc/hosts >/tmp/h; cat /tmp/h
  >/etc/hosts`. Il nome è risolto da `getaddrinfo` (musl compreso), quindi il risolutore nostro lo
  vede.
- **CA di prova**: si genera nel **container del prodotto** (`openssl` c'è in tutte le immagini
  `test/Dockerfile.*`, come già fa la sezione 4 a riga 1370-1400 per `https://localhost`) e si manda
  al container alt con `put-file` (il container alt, Debian 12 con `python3`, ha il modulo `ssl` ma
  non serve che abbia `openssl`).
- **CA nell'archivio di sistema**: debian-12 e alpine-3.22 allo stesso modo, come già la sezione 4
  (righe 1413-1418, famiglie `deb | apk`): `install -m 0644 ca.crt /usr/local/share/ca-certificates/<nome>.crt`
  e `update-ca-certificates`; il pacchetto `ca-certificates` è nelle immagini (`Dockerfile.deb`
  riga 15, `Dockerfile.apk` riga 18). Il risultato sta in `/etc/ssl/certs/ca-certificates.crt`, dove
  lo cerca il verificatore. Per toglierla: rimuovere il file e rilanciare `update-ca-certificates
  --fresh`. Poi `svc_restart` (il client già costruito non la vede).
- **Cookie e token dopo `svc_restart`**: restano validi. Le sessioni sono token casuali salvati in
  MongoDB (`sessions`, `platform_sessions`; il cookie è `<slug>.<token>` senza chiave di firma nel
  processo) e i token delle applicazioni hanno l'hash in `app_tokens`; le sezioni f4b e f4f usano
  già lo stesso token dopo un riavvio (righe 15060-15130 e 18478). Servono solo le attese dei
  riavvii già usate (`wait_for 60 restarted_and_healthy`, ARI, `yggdrasil-calls`).
- **Filtro dei prefissi della f4a** (riga 14061): aggiungere solo `"/api/v1/platform/webhook-networks"`
  alla tupla di `startswith`.

## Scostamenti dalla spec

1. **`tenant_migrations_startup::user_migration_4_creates_app_indexes`**: asseriva
   `USER_MIGRATIONS.steps.len() == 4`; con la migrazione 5 diventa 5 (una cifra, nessun'altra logica
   cambia). È l'unico test esistente toccato.
2. **Nomi degli indici** (§18): il piano dà quelli dei Valori; il registro usa il nome predefinito di
   MongoDB per `{webhook_id: 1, created_at: -1, _id: -1}`, `webhook_id_1_created_at_-1__id_-1`
   (`yggdrasil_auth::webhook::DELIVERY_REGISTRY_INDEX`).
3. **`reqwest` fra le `[dependencies]`** senza feature in più rispetto alle predefinite (la
   dev-dependency con `json` resta): nessun crate nuovo, ma il server ora compila `reqwest` con
   `system-proxy` e `http2` anche in produzione (già nel binario tramite `yggdrasil-ari`).
