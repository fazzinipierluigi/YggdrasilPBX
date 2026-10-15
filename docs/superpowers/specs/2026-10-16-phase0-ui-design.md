# UI web di Fase 0 (Leptos + rust-ui) — design

Data: 2026-10-16. Stato: approvato in conversazione dall'utente (approccio A, ambito "guscio +
login + stato", font Inter).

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
