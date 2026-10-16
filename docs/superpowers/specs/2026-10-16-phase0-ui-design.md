# UI web di Fase 0 (Leptos + rust-ui) — design

Data: 2026-10-16. Stato: approvato in conversazione dall'utente (approccio A, ambito "guscio +
login + stato", font Inter); implementato il 2026-10-16 sul branch `feat/phase0-ui` (piano
`docs/superpowers/plans/2026-10-16-phase0-ui.md`, otto task), con gli scostamenti elencati in
fondo, "Scostamenti decisi in esecuzione". Merge in `develop` dopo la review finale e la
conferma dell'utente.

## Obiettivo

Chiudere la Fase 0 (`docs/kickoff.md` §15, `docs/roadmap.md`): su una macchina pulita
`yggdrasil` si auto-bootstrappa con Asterisk, **la UI temata risponde**, un accesso senza
permesso riceve 403. Oggi `crates/yggdrasil-ui` è vuoto e l'unico HTML è quello scritto a mano
del wizard di setup (`crates/yggdrasil-server/src/setup.rs`).

## Decisioni

- **Stack** (kickoff §2): Leptos 0.8 (SSR + hydration WASM), `leptos_axum` sul router Axum 0.8
  esistente, componenti `rust-ui` installati con la CLI `ui-cli` (`ui init`, `ui add`): il
  sorgente dei componenti viene copiato nel crate, non riscritto a mano. Build con
  `cargo-leptos`. Tailwind 4 solo a build time. Versioni esatte e procedura di `ui init` /
  integrazione di Tailwind con `cargo-leptos` vanno verificate sulla documentazione ufficiale e
  con i comandi, nel piano, prima di scrivere codice (kickoff §3); niente Node a runtime.
- **Asset incorporati nel binario**: WASM, JS, CSS e font sono inclusi nell'eseguibile
  `yggdrasil` e serviti da lì. Il binario resta un solo file statico musl (controllo `readelf`
  invariato); tarball di `yggdrasil` (cinque file), `install.sh` e test di installazione non
  cambiano struttura.
- **Tema**: `style/theme.css` resta byte per byte invariato e viene importato dal CSS di
  Tailwind; i token (`--background`, `--primary`, …, `.dark`) sono mappati sulle utility di
  Tailwind come previsto da rust-ui. Font **Inter** (come dichiarato dal tema; "Nunito Sans" del
  kickoff era un refuso, confermato dall'utente il 2026-10-16), incluso nel binario: nessuna
  risorsa da CDN o da domini esterni, la UI funziona su rete chiusa. Modalità chiara e scura con
  classe `.dark` sull'elemento radice e un interruttore nella barra; la scelta è salvata nel
  browser (localStorage, con fallback alla preferenza di sistema).

## Ambito

Dentro:

1. **Guscio**: layout con sidebar (voci: Dashboard; le voci delle fasi successive non esistono
   ancora), barra superiore con utente corrente, interruttore del tema, logout.
2. **Login**: pagina di login tenant (`/{tenant}/login`) e di login piattaforma
   (`/platform/login`), che riusano la logica di autenticazione esistente (`login.rs`,
   `platform_auth.rs`) senza duplicarla; cookie invariati (`ygg_session`,
   `ygg_platform_session`). Logout. Messaggi d'errore in italiano.
3. **Dashboard**: stato del processo Asterisk supervisionato (in esecuzione / fermo / in
   riavvio, ultimo riavvio, esito dell'ultimo health check ARI) e stato della connessione
   MongoDB. Il supervisor pubblica il proprio stato su un canale osservabile (per esempio
   `tokio::sync::watch`) letto dalla UI; lo stesso canale servirà alla TUI (kickoff §4.5).
   Lettura via server function, aggiornata a intervallo dal client.
4. **Pagina 403** e pagina 404 temate.
5. **Wizard di setup in Leptos**: stessi passi e stesse regole di oggi (`setup.rs`), stessa
   modalità setup (`setup_mode_redirect`); i test esistenti del wizard restano verdi, con
   asserzioni invariate salvo quelle sul markup.

Fuori (fasi successive): pagine di interni, trunk, code e ogni altra gestione (Fase 1-2),
WebSocket e CTI (Fase 4), TUI (pezzo di Fase 1).

## Autorizzazione

- Ogni pagina protetta e ogni server function dichiarano il permesso in modo esplicito
  (kickoff §4.4), con `RequiredPermission { module, level }` e la stessa valutazione di
  `yggdrasil_acl::extractor::Authorized` (ruoli effettivi, breakglass). Nessuna inferenza dal
  nome.
- Nuovo `Module` per la dashboard (nome deciso nel piano, per esempio `Stato`), livello
  `Lettura`; migrazione dei permessi coerente con `import_permissions` e il seed dei ruoli
  esistenti, con percorso di rollback.
- Non autenticato su pagina protetta: redirect al login del tenant (o della piattaforma).
  Autenticato senza permesso: risposta **403** con la pagina 403, sia per la pagina sia per la
  server function. Le pagine di piattaforma richiedono la sessione di piattaforma.
- Le server function sono registrate in un inventario; un test fallisce se una server function
  o una route della UI non dichiara un permesso (DoD §9, "nessuna route nuda"). Le sole
  eccezioni dichiarate e testate sono login, asset statici, `/healthz` e il wizard in modalità
  setup.

## Errori

- Nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Errori delle server function mappati su messaggi in italiano, senza dettagli interni
  (nessun URI, nessuna stringa del driver) verso il browser; dettagli nel log.
- MongoDB non raggiungibile: la dashboard mostra lo stato "non raggiungibile", la pagina
  risponde comunque.

## Test

- Rendering SSR di guscio, login, dashboard, 403, 404, wizard: HTML con i token del tema
  (classe del tema, link al CSS incluso) e testi attesi.
- Inventario: test che fallisce con una server function o una route senza permesso.
- 200/403 per ogni pagina protetta e ogni server function (utente con permesso, utente
  senza, non autenticato → redirect).
- Asset: `/pkg/*` (WASM, JS, CSS) e font serviti dal binario con il content-type corretto;
  il CSS contiene i valori OKLCH di `style/theme.css`.
- Stato del supervisor: transizioni pubblicate sul canale (avvio, crash e riavvio, stop) con
  il binario finto già usato nei test del ciclo di vita.
- Test di installazione (`packaging/test/in-container-test.sh`): dopo l'installazione la
  pagina di login risponde con HTML temato, gli asset si caricano, una pagina protetta senza
  sessione rimanda al login, un utente senza il permesso riceve 403. Matrice ridotta
  (debian-12, alpine-3.22) nel pezzo; matrice completa rinviata alla Fase 11.
- Nessun browser automatico (richiederebbe Node): l'hydration è verificata dalla presenza e
  dal caricamento degli asset, non dall'esecuzione del WASM.
- Suite: `cargo test --workspace -- --test-threads=1`, `cargo fmt --check`,
  `cargo clippy -- -D warnings`.

## Build e release

- `packaging/dist/container-build-release.sh` e `.github/workflows/{ci,release}.yml` aggiungono
  `cargo-leptos`, il target `wasm32-unknown-unknown` e lo strumento Tailwind scelto, con
  versioni fissate. Il binario server resta `x86_64-unknown-linux-musl` statico.
- Il WASM e il CSS prodotti sono parte del binario firmato: nessun nuovo artefatto di release.

## Rischi

- Integrazione `cargo-leptos` con un workspace già esistente e con la build musl statica: da
  provare per prima nel piano (task di fattibilità), prima delle pagine.
- `ui-cli` cambia rapidamente (0.1 → 0.3): versione fissata e file generati committati.
- Dimensione del binario: misurata e riportata.

## Scostamenti decisi in esecuzione

Decisioni prese durante l'esecuzione del piano (ledger del 2026-10-16) che cambiano o
precisano questa spec. Dove è indicato "fix-wave", la voce è aperta e si chiude nella
fix-wave finale del branch, prima del merge.

Build e asset:

- **CSS minificato**: cargo-leptos 0.3.11 minifica sempre il CSS con lightningcss (non si
  disattiva). I valori di `style/theme.css` restano gli stessi ma cambiano forma: il primario
  `oklch(0.508 0.118 165.612)` compare come `oklch(50.8% .118 165.612)`, ed è questa la forma
  cercata dai test degli asset e dal test di installazione.
- **Sito costruito in un container separato**, non in `container-build-release.sh`:
  `packaging/ui/build-site.sh` (immagine con cargo-leptos, wasm-bindgen, wasm-opt, Tailwind
  standalone, versioni in `packaging/ui/versions.env`) produce `target/site/` con
  `--frontend-only`; poi il container musl compila il server, che incorpora il sito
  (`rust-embed`; `build.rs` si ferma se manca). `build-release.sh` e la CI lo eseguono sempre;
  sull'host va rilanciato a mano dopo ogni modifica della UI (`build.rs` vede solo l'assenza
  del sito, non asset vecchi): scritto in `packaging/README.md`, "UI web". Gate della CI con
  `timeout-minutes: 90` (era 60). `LEPTOS_OUTPUT_NAME=yggdrasil` in `.cargo/config.toml`.
- Tailwind con `source("../src")` (CSS riproducibile, indipendente dai file del repository).
- **Foglio di stile con un `<link id="leptos">` scritto a mano** nella shell
  (`yggdrasil_ui::shell`), non con `<Stylesheet>` di `leptos_meta`, che senza il contesto di
  `leptos_axum` non si renderizzava nel test SSR del Task 1 (ruling del Task 1, confermato nel
  Task 2: un solo link al CSS, nessun doppione).
- `build-site.sh` monta il repository **in sola lettura** nel container (come la build musl);
  scrivibili solo `packaging/ui/cache` e la cartella d'uscita `packaging/ui/cache/site`,
  montata su `target/site` nel container e copiata in `target/site` sull'host a build riuscita.
- `build.rs` rifiuta anche gli asset del sito **vuoti**, non solo quelli assenti (stesso
  controllo `-s` di `build-site.sh`).
- `site_root` di Leptos fissato a un percorso assoluto in cui nessun file può esistere
  (`/dev/null/yggdrasil-site`): Leptos 0.8 legge `{site_root}/pkg/__wasm_split_manifest.json`
  e fa `expect` se il file c'è ma non è JSON valido; con il valore predefinito (`.`) dipendeva
  dalla directory corrente del servizio.
- **Componenti rust-ui copiati byte per byte dal registro Leptos** (`button`, `card`, `input`,
  `label`, `separator`, `alert`, `sidenav`) invece che con `ui add`: `ui-cli` 0.3.16 punta al
  registro Dioxus. Sorgente e sha256 registrati; aggiornamenti futuri a mano.
  `SidenavWrapper`/`SidenavTrigger` non si usano (abortiscono il processo in SSR fuori da
  wasm32) e sono vietati in `clippy.toml`; sotto `md` la sidebar è nascosta senza un menu
  alternativo (a backlog).
- `tw-animate-css` 1.4.0 vendorizzato (MIT, da `registry.npmjs.org`, integrity verificata); il
  token `--destructive` è aggiunto in `main.css`, non in `style/theme.css`, che resta invariato.
- Asset serviti con `Cache-Control: no-cache` ed ETag (304); `/pkg` e `/fonts` raggiungibili
  anche in modalità setup.
- Dimensione: binario di release 38945608 byte (era 27,7 MB), tarball 13821261 byte; WASM
  936502 byte (936654 dopo la fix-wave).

Rotte e guardia:

- **Slug riservati**: `TenantSlug::parse` rifiuta 11 slug che collidono con le rotte montate
  (`pkg`, `fonts`, `platform`, `setup`, `healthz`, `api`, `login`, `logout`, `extensions`,
  `trunks`, `queues`).
- `/` → 303 verso `/{tenant di default}/login` se esiste, altrimenti `/platform/login`;
  fallback 404 con un documento statico temato (mai `App`); segmento del tenant con
  percent-encoding o UTF-8 non valido → 404; tenant inesistente o non attivo → 303 al login;
  metodo non ammesso su una pagina → 405 con `Allow: GET, HEAD`.
- **MongoDB fermo: 503** sulle pagine protette (documento temato "Servizio non disponibile",
  senza dettagli), non la dashboard con "non raggiungibile": la sessione sta in MongoDB e
  senza MongoDB non si può autorizzare. "MongoDB non raggiungibile" nella dashboard (200) resta
  per il caso in cui l'autorizzazione riesce e il `ping` fallisce. Il login risponde con un
  errore leggibile.
- **Modulo `Stato`**: `tenant-admin` con `Lettura`, `privacy-admin` con `Nessuno` esplicito
  (versione 2 del seed, `down` con `$pull` di `Stato` da tutti i ruoli). Oltre che in
  `provision_tenant`, all'avvio in modalità normale le migrazioni del seed si applicano a OGNI
  tenant registrato (attivo, sospeso o con provisioning interrotto,
  `yggdrasil_server::migrate_tenants`); se falliscono l'avvio si ferma con l'errore nel log.
  Un downgrade a un binario senza `Stato` richiede prima `rollback_to` alla versione 1 con il
  binario nuovo (da scrivere nel README di packaging, Fase 11).
- **Controllo d'origine contro il login CSRF** (non previsto dalla spec): ogni POST a
  `/api/*`, `/setup/api/*`, agli handler storici `POST /{t}/login`, `POST /platform/login` e
  ai passi del wizard è rifiutato con 403 se `Sec-Fetch-Site` non è `same-origin`/`none` o se
  `Origin` non coincide con `Host`. Dietro un proxy inverso `Host` va conservato
  (`packaging/README.md`). I messaggi d'errore del login mostrati dall'URL passano da una
  allowlist; il form senza JavaScript torna alla pagina di login giusta, non al `Referer`.
- **Inventario e sonda**: oltre al test d'inventario, una sonda generica chiama ogni server
  function non pubblica senza cookie (atteso 401/403), con un utente al livello subito
  inferiore a quello dichiarato (atteso 403), con `Accept: text/html` e con il cookie di un
  altro tenant (anche con permesso pieno sullo stesso modulo nel proprio tenant); per le voci
  di piattaforma anche con la sessione valida di un amministratore cancellato. Ogni voce porta
  un `probe_body`.
- **Sessione di piattaforma**: vale solo se l'amministratore esiste ancora
  (`authorize_platform`, usato da guardia, server function e middleware storico).
- **Accessi dichiarati in più**: `UiAccess::TenantSession` per `tenant_logout` (chiudere la
  propria sessione non è un'operazione su un modulo), `PlatformSession` per le funzioni di
  piattaforma, `SetupMode` per il wizard.
- **`system_status` diviso** in `tenant_system_status(tenant)` (`Tenant(Stato: Lettura)`) e
  `platform_system_status()` (`PlatformSession`), con logica comune: ogni server function ha
  un solo accesso esplicito. Il polling si ferma dopo 401/403 e un errore resta accanto
  all'ultimo stato valido; l'esito dell'health check si mostra solo con Asterisk in
  esecuzione. Sul server il polling non registra nulla: la pulizia (`on_cleanup`) di un valore
  `LocalStorage` girava sul thread che chiude la risposta in streaming e andava in panic su un
  altro thread del runtime multi-thread, interrompendo la pagina prima dello stato (trovato
  dal test di installazione, corretto nel Task 8 con un test su runtime multi-thread).
- **Wizard**: server function sotto `/setup/api/*` (coperte dall'esenzione `/setup/` di
  `setup_mode_redirect`; tutte le altre restano sotto `/api` e in modalità setup rimandano a
  `/setup`). Il backend del wizard rifiuta con 403 fuori dalla modalità setup (marcatore
  `SetupMode`); `/setup` in modalità normale → 303 `/`; errori interni del wizard → 503. Le
  pagine GET storiche dei passi (`/setup/platform-admin`, `/setup/tenant`, `/setup/config`)
  rispondono 303 verso `/setup`: il wizard è solo quello di Leptos. Restano i POST storici
  (usati dal test di installazione); `POST /setup/config` (upsert) esige anch'esso il
  marcatore `SetupMode`; in modalità normale i tre POST rispondono 404.
- **Host in modalità setup** (DNS rebinding): una richiesta con `Host` che è un nome DNS
  diverso da `localhost` riceve 403; passano gli IP letterali (IPv4, IPv6 tra `[]`) e
  `localhost`, con o senza porta. Durante il setup si accede via IP o `localhost`
  (`packaging/README.md`).

Test di installazione: l'utente senza `Stato` della prova del 403 è creato direttamente in
MongoDB da `mongosh` nel container di MongoDB, su richiesta del test (`packaging/install-test.sh`),
con lo stesso hash di password dell'amministratore del tenant; il login è fatto come dal browser
(POST form-urlencoded a `/api/tenant_login`).
