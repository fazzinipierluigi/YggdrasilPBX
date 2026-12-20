# DECISIONS (ADR)

## ADR-0003 — Multi-tenancy MongoDB

- **Stato**: Decisa e confermata dall'utente. Non in discussione, solo documentata.
- **Decisione**: pattern database-per-tenant. Un database di controllo `yggdrasil_control`
  (tenant, utenti globali, licenze, versioni) più un database `tenant_{slug}` per ciascun
  tenant (configurazioni, CDR, log, agenti, credenziali, tutto il resto).
- **Motivazione**: elimina strutturalmente la classe di bug da "tenant leak" della versione
  PHP precedente (singolo DB + `tenant_id`), dove ogni query doveva ricordarsi il filtro.
- **Conseguenze**:
  - Connection pool per tenant (o gestione dinamica delle connessioni Mongo per database).
  - Provisioning di un nuovo tenant = creazione di un nuovo database + set di collezioni.
  - Migrazioni di schema vanno applicate per-tenant, non una volta sola.
- **Da definire in Fase 0** (dettagli di implementazione, non la scelta del pattern):
  - Uso di collezioni time-series MongoDB per il CDR.
  - Se il vector search per le Knowledge Base degli agenti richieda MongoDB Atlas o sia
    disponibile in modo sufficiente su MongoDB Community self-hosted (da verificare, non
    assumere Atlas come target di deploy).

## ADR-0001 — Build e distribuzione di Asterisk

- **Stato**: DECISA (validata dall'utente 2026-09-22, con correzioni).
- **Build**: Asterisk 22 LTS da sorgente, pjproject bundled di default (nessun flag speciale
  oltre `--with-jansson-bundled`), chan_sip già assente dal sorgente dalla 21 in poi (nessuna
  azione richiesta), selezione moduli non interattiva via `menuselect/menuselect --enable`
  mirata su `res_ari_*`/`res_pjsip_*`/`chan_pjsip`, dipendenze di sistema installate via
  `contrib/scripts/install_prereq install` invece di lista manuale.
- **Repo**: pubblico. Firma tramite `actions/attest-build-provenance` (nativo GitHub,
  gratuito su repo pubblico, zero gestione chiavi) per entrambi i binari `yggdrasil` e
  `asterisk`, oltre a `SHA256SUMS` come base di integrità.
- **Licenza**: MIT (vedi `LICENSE`).
- **Target**: **solo Linux**, nessun supporto macOS (nemmeno best-effort/dev-only — corregge
  §2 del kickoff, deciso dall'utente 2026-09-22). x86_64 tier-1; ARM64 da valutare
  (runner nativo GitHub vs `cross`), non bloccante per Fase 0.
- **Tag**: SEMVER **senza prefisso `v`** (es. `1.4.0`, corregge §8.1 del kickoff che
  proponeva `v*`). Stabili da `master` (`[0-9]+.[0-9]+.[0-9]+`), prerelease/canary da
  `develop` (`[0-9]+.[0-9]+.[0-9]+-canary.*`).
- **CI/CD**: matrice `{yggdrasil, asterisk}` × `{linux-x86_64}` (ARM64 da aggiungere in
  seguito). Gate bloccante `cargo fmt --check` + `cargo clippy -D warnings` +
  `cargo test --workspace` prima di pubblicare. Pubblicazione con
  `softprops/action-gh-release`. Scaffold in `.github/workflows/release.yml`.
- **Aperto** (non bloccante per Fase 0): whitelist esatta moduli menuselect, da definire
  quando si implementa `asterisk-build/`.
- **Correzione 2026-10-05** (packaging, pezzo 3): la firma è zipsign (ed25519), obbligatoria,
  ed è l'unica verificata dal codice (l'updater e `install.sh`). `actions/attest-build-provenance`
  resta come informazione supplementare, che nessun codice verifica. `SHA256SUMS` è un
  controllo di trasporto. La chiave privata è il secret dell'environment `release`; la
  pubblica sta in `packaging/release-signing.pub.b64`. Il gate della release è
  `cargo test --workspace -- --test-threads=1`. Il supporto dichiarato è Debian 12 x86_64: il
  tarball di Asterisk dipende dai soname di Debian 12. Motivo della correzione: ADR-0004 e il
  codice usavano già zipsign, e il testo originale ("zero gestione chiavi", solo
  attestazione) non corrispondeva a ciò che il codice verifica.
- **Correzione 2026-10-06** (packaging, pezzo 4): il supporto dichiarato è Linux x86_64 con
  systemd oppure OpenRC, non più solo Debian 12. I binari sono autonomi: `yggdrasil` e
  `yggdrasil-sign` sono statici (musl, `x86_64-unknown-linux-musl`); il tarball di Asterisk
  include glibc 2.36, il loader e tutte le librerie (93 pacchetti Debian 12, elencati in
  `LIBRARIES.txt`) e `asterisk` è un wrapper `sh` che avvia il binario con il loader incluso.
  `runtime-deps.txt` non esiste più e la release ha sei file. `install.sh` non installa
  pacchetti; MongoDB è un prerequisito esterno, indicato con un URI obbligatorio
  (`docs/mongodb.md`). Il test di installazione gira su una matrice di quattordici sistemi
  (`packaging/test/systems.txt`), anche nel workflow di release, che pubblica solo se tutti
  passano. Motivo: decisione dell'utente del 2026-10-06, per l'alta affidabilità (MongoDB su
  altre macchine, amministrato a parte) e per l'installazione su qualsiasi distribuzione.
  Conseguenze: le correzioni di sicurezza delle librerie incluse in Asterisk arrivano solo con
  una nuova release; su OpenRC il servizio non ha l'isolamento della unit systemd. Spec:
  `docs/superpowers/specs/2026-10-06-portable-install-design.md`.

## ADR-0002 — Sandboxing multi-linguaggio senza container

- **Stato**: DECISA (validata dall'utente 2026-09-22, con correzioni).
- **Target**: solo Linux, nessun supporto macOS (nemmeno dev-only/ridotto — corregge §2 del
  kickoff). La sezione macOS più sotto è storia della proposta, non più applicabile: nessun
  fallback macOS da implementare.
- **Python**: RustPython come default. Limite accettato consapevolmente: nessun supporto
  a estensioni C (niente numpy/pandas/librerie compilate) — scelto perché privo di FFI verso
  libc arbitraria, riduce superficie di sandboxing OS. Scartato pyo3/CPython embedded per
  script non fidati (subinterpreter non maturi come confine di sicurezza).
- **JavaScript**: rquickjs (bindings QuickJS-NG) come default, maturo e ampiamente adottato.
  `boa` (motore Rust puro) resta alternativa futura, oggi dichiarato "young" dagli stessi
  maintainer.
- **Sandboxing Linux (tier-1)**: composizione di tre primitive indipendenti per ogni
  esecuzione `muspell`: `landlock` (crate ufficiale, filesystem + rete per-porta TCP,
  unprivileged), `seccomp` (`seccompiler` o `extrasafe`, vieta `execve` di default,
  whitelist solo se grant concesso), `rlimit` (CPU/memoria/tempo/fd). Opzionale user
  namespace per isolamento mount/pid aggiuntivo. **Gap noto**: Landlock filtra rete solo
  per porta, non per host — grant "rete verso host X" richiede mediazione applicativa
  aggiuntiva (proxy/allowlist a livello di libreria HTTP dell'host).
- **macOS (dev-only)**: nessuna garanzia forte equivalente. Solo rlimit + permessi
  filesystem POSIX, eventualmente `sandbox-exec` come attenuazione best-effort non garantita
  nel tempo (deprecato da Apple) — segnalato esplicitamente, non silenziato.
- **Grant**: enum tipizzate esplicite risolte a default-deny prima dello spawn (pattern
  Deno): `NetworkGrant`, `FsGrant`, `ExecGrant`, `PbxApiGrant`, `SecretsGrant`,
  `ResourceLimits`. Chiamate telefoniche/binari esterni restano possibili come `ExecGrant`
  esplicito, non in conflitto col default-deny.
- **Scartate** come dipendenza diretta di sicurezza (troppo giovani/non verificate,
  solo riferimento di design): `hakoniwa`, `sandbox-rs`.

## ADR-0004 — Self-update sicuro

- **Stato**: DECISA (validata dall'utente 2026-09-22).
- **Composizione crate** (nessun crate end-to-end copre l'intero flusso): `self_update`
  (solo layer download/verify, backend GitHub, feature `checksums` + `signatures` via
  zipsign) + `self-replace` (rename atomico del binario `yggdrasil`) + `sd-notify`
  (ri-emissione READY=1/watchdog a systemd dopo re-exec).
- **Firma**: ogni release (`yggdrasil` e `asterisk`) firmata con zipsign (ed25519), chiave
  privata come secret CI, chiave pubblica compilata nel binario. Digest SHA-256 di GitHub
  usato solo come controllo di trasporto, mai come unica prova di autenticità. Update
  rifiutato sempre se la firma non verifica.
- **Rename atomico + re-exec**: staging in `/var/lib/yggdrasil/versions/<ver>/`, `fsync`,
  `rename()` intra-filesystem, poi symlink `current` ripuntato con un secondo `rename()`
  atomico. Per `yggdrasil`: `execve` di se stesso (`CommandExt::exec`) mantenendo lo stesso
  PID — evita che `systemd` (`KillMode=control-group`) uccida il sottoprocesso Asterisk ed
  evita di far scattare `Restart=`.
- **Draining**: update `yggdrasil` → drain applicativo (stop nuovo traffico, attesa fine
  chiamate/richieste in corso o timeout), Asterisk non toccato durante l'exec. Update
  `asterisk` → `core stop gracefully` via AMI/ARI, attesa uscita subprocess, swap symlink,
  respawn sulla nuova versione.
- **Rollback**: directory versionate + symlink `current`, mantenute ultime 2-3 versioni,
  rollback = repoint symlink + re-exec/respawn, nessun ri-download.
- **Rischi dichiarati**: orchestrazione drain→verify→rename→exec→rollback interamente
  custom (nessuna crate la fornisce); gestione/rotazione chiavi ed25519 a carico del
  progetto; locking anti-race per update concorrenti da implementare a mano; comportamento
  `rename()` su binario in esecuzione da validare con test su ext4/xfs/overlayfs.
- **Nota 2026-10-05**: nel codice la chiave pubblica di Asterisk sta in `platform_config`
  (scritta dal wizard dalla sezione `[asterisk]` del TOML) e quella di `yggdrasil` nei default
  di `install.sh`; "chiave pubblica compilata nel binario" resta l'opzione prevista per il
  self-update, non realizzata. Decisione dell'utente del 2026-10-05: il servizio può scrivere
  in `/var/lib/yggdrasil` per il self-update diretto, e `install.sh` vi opera solo come
  utente di servizio.

## ADR-0005 — Chiamate degli interni in Stasis

- **Stato**: DECISA (2026-12-10, Fase 4, pezzo 4). Scelta dell'utente del 2026-12-08
  (scomposizione della Fase 4, decisione 6 e approccio **b** per attesa e trasferimento); i
  dettagli sono del progettista, con l'utente che ha chiesto di procedere senza domande. Spec:
  `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`.
- **Contesto**: fino al pezzo 3 ogni chiamata fra interni, in entrata verso un interno e in
  uscita passa per `Dial()` nel dialplan generato, e la conversazione sta in un bridge che crea
  Asterisk. L'AMI è spento per scelta (controllo 13 di `check-security`) e ARI, fuori da Stasis,
  sa solo riagganciare e originare: il server non può mettere in attesa né trasferire una
  chiamata fatta dal telefono. I pezzi 5 (comandi sulle chiamate) e 11 (Web CTI) ne hanno
  bisogno su ogni chiamata.
- **Decisione**: ogni `Dial()` del dialplan di un tenant passa per l'applicazione Stasis
  **`yggdrasil-calls`** del server, che **crea il bridge** della chiamata e **chiama i
  destinatari**. Il collegamento cambia esecutore; la decisione su chi chiamare resta al
  dialplan.
  - **Quali chiamate**: ogni `Dial()` eseguito da un canale vero (non `Local`). Questo
    comprende le chiamate fra interni, quelle in entrata verso un interno (da rotta, IVR, orario o
    DID) e quelle in uscita verso un trunk. Ne fanno parte anche ring group, follow-me, filtro
    segretaria e ritorno dal parcheggio, verso telefoni, cellulari o numeri esterni. Il
    dialplan sostituisce ogni `Dial(D,T,O)` con
    `Gosub(tenant-{slug}-sys_dial,s,1(D,T,O,${CONTEXT},${EXTEN}))`. Un canale `Local` (gamba
    di ring group, cellulare, uscita esterna, gamba del server) esegue nella subroutine il
    `Dial()` classico. Così ogni chiamata ha **un solo** bridge del server, sul canale vero di
    chi chiama, e nessuna ricorsione.
  - **Fuori**: le code (`Queue()` di `app_queue`, contact center della Fase 7), voicemail,
    IVR, codici di servizio, e i servizi già in Stasis (`yggdrasil-services`: parcheggio,
    paging, filtro, conferenze; `yggdrasil-record`). Una chiamata in coda si controlla dal
    telefono come oggi, non dall'API.
  - **Il dialplan resta** per instradamento (rotte in entrata e in uscita, trunk di riserva,
    regole per orario, chi chiama e prefisso), classi di servizio, orari, servizi, postazioni,
    cellulare, contatti multipli, registrazioni e casella vocale. Calcola destinazioni, timeout e
    opzioni come oggi, e i rami dopo il `Dial()` (voicemail, occupato, trunk successivo) leggono
    `DIALSTATUS` come oggi.
  - **Chi crea i bridge**: il server. All'ingresso del canale crea un bridge `mixing`
    (`ygg-call-{uniqueid del chiamante}`) e vi mette subito chi chiama. Poi crea la **gamba**
    `Local/{uniqueid}@tenant-{slug}-sys_dleg/n` (`POST /channels/create` con `originator`, che
    ne eredita il `linkedid`), la aggiunge al bridge prima della risposta e la chiama. Il `;2`
    della gamba esegue lo **stesso** `Dial(D,T,O)`, con le opzioni del dialplan (`U()`, `b()`,
    `A()`, `X`/`x`), il CallerID e le variabili ereditate di chi chiama. Il bridge del server
    tiene le due parti che i pezzi 5 e 11 controllano: chi chiama e la gamba, dietro cui c'è il
    destinatario.
  - **Esito**: se la gamba risponde, la conversazione resta nel bridge del server e alla fine il
    server chiude l'altra parte. Se non risponde, il `;2` scrive
    `SHARED(YGG_SC_RESULT)=<DIALSTATUS>,<HANGUPCAUSE>` sul canale di chi chiama. Il server
    copia i valori in `DIALSTATUS` e `YGG_DIALCAUSE`, scrive `YGG_SC_HANDLED=1` e fa
    `continue`: il dialplan di chi chiama riprende dopo il `Gosub` come dopo un `Dial()`.
- **Ripiego se il server non risponde**: il `Dial()` classico, cioè il comportamento di oggi.
  Mai un rifiuto.
  - Applicazione non connessa (`STASISSTATUS=FAILED`, immediato): `Dial()` classico.
  - Server connesso ma fermo: il dialplan scrive `TIMEOUT(absolute)=3` prima di `Stasis()`, e
    la prima azione del server è annullarlo. Se non lo annulla, dopo 3 secondi l'estensione `T`
    della subroutine esegue il `Dial()` classico.
  - Il server lascia il canale senza `YGG_SC_HANDLED=1` (argomenti non validi, tenant non attivo,
    errore prima di creare la gamba): `Dial()` classico.
  - Server che cade dopo aver creato la gamba: il bridge resta in piedi in Asterisk e la
    conversazione continua. Alla riconnessione la riconciliazione chiude i bridge rimasti con
    una parte sola, applica `YGG_SC_RESULT` ai chiamanti rimasti senza gamba, e manda al
    `Dial()` classico quelli senza esito.
  - Perché non il rifiuto: `yggdrasil` si aggiorna con un re-exec mentre Asterisk resta acceso
    (ADR-0004) e il WebSocket di ARI si riconnette dopo un riavvio di Asterisk. Un rifiuto
    farebbe fallire ogni chiamata in quelle finestre, e un centralino che smette di telefonare
    quando il suo server è lento è peggio di una chiamata non controllabile dall'API.
  - **Coerenza dello storico**: una chiamata servita dal ripiego ha gli eventi ARI di oggi e il
    registro chiamate la ricostruisce come oggi. Una chiamata servita da Stasis dà lo **stesso
    record**, provato con coppie di sequenze ARI reali (stessa chiamata per le due strade). Se
    il server è fermo, il registro perde gli eventi come oggi con ARI non raggiungibile: chiude
    la chiamata come `interrupted` alla riconnessione.
  - Prezzo del ripiego: una chiamata servita dal `Dial()` classico non si controlla dall'API per
    tutta la sua durata (attesa e trasferimento solo dal telefono).
- **Storico chiamate ed eventi del pezzo 3**: il registro chiamate (`cdr::collector`) tratta le
  due gambe `sys_dleg` come gambe interne, come quelle di ring group e follow-me. Il passo
  di squillo è quello del `Dial()` del `;2`. Il chiamante e l'interno chiamato vengono dal
  canale di chi chiama e da `YGG_SC_ORIGIN` (`<context>,<exten>` d'origine, gli argomenti 4 e 5
  della subroutine). Il bridge del server non è un trasferimento, e un trasferimento fatto dal
  telefono con una gamba `Local` al posto di un canale vero dà lo stesso passo `transfer` di
  oggi.
  - Gli eventi del pezzo 3 nascono dallo stesso collettore: `call.*` con lo stesso `data.call`,
    nessun `call.started` per le gambe. `extension.state` non cambia, perché i canali dei
    telefoni sono gli stessi. Nessun tipo nuovo nel catalogo.
  - Le gambe `Local` non hanno tenant per `tenant_of`: non compaiono nelle chiamate attive del
    tenant, ma solo in quelle della piattaforma, come le altre gambe `Local`.
- **Invariato verso telefoni e chiamante**:
  - squilli e tono di chiamata;
  - BLF e hint (i canali `PJSIP/{slug}-{n}` dei telefoni sono gli stessi);
  - CallerID verso il chiamato (lo stesso `CALLERID` di chi chiama, importato dal `;2`) e
    nome dalla rubrica (scritto prima del `Dial()` sul canale di chi chiama);
  - CallerID in uscita e regole delle rotte, valutati prima del `Gosub`;
  - registrazioni (regole, avviso, tasto `*1`);
  - musica d'attesa;
  - codici di risposta (occupato, non raggiungibile, congestione, voicemail: li produce come
    oggi il dialplan di chi chiama dopo il `Gosub`, con lo stesso `DIALSTATUS`).
  - Lo dimostrano le sezioni 16x della prova end-to-end, che restano verdi su debian-12 e
    alpine-3.22, e la sezione nuova `f4d`.
  - Nota del 2026-12-10 (16l caso 11, spec §9): un'eccezione accettata sulle registrazioni. Se
    chi chiama ha acceso il tasto `*1` e trasferisce alla cieca verso una destinazione che
    registra, il tratto a richiesta (che gira sul chiamato, rimasto nel `Dial` del `;2`) resta
    aperto fino a fine chiamata accanto alla registrazione della regola, e il `*1` del chiamato
    dopo il trasferimento non dà il bip d'errore: `StopMixMonitor` e `ygg_recdeny` agiscono sul
    `Local` messo da Asterisk al posto di chi chiama. Nessuno strumento ferma il tratto su un
    altro canale con l'AMI spento; si riapre con il pezzo 5.
- **Conseguenze**:
  - Due canali `Local` e un bridge in più per chiamata, e un WebSocket ARI in più
    (`app=yggdrasil-calls`).
  - Il `Dial()` scompare dal dialplan fuori da `sys_dial` e `sys_dleg` (un test lo garantisce).
  - `${HANGUPCAUSE}` dopo il `Dial()` diventa `${YGG_DIALCAUSE}`: la causa è una proprietà del
    canale che ARI non scrive.
    Per lo stesso motivo (nota del 2026-12-09, prova del Task 1, V10) ogni `Hangup()` senza
    argomento raggiungibile da chi chiama dopo il `Gosub` diventa `Hangup(${YGG_DIALCAUSE})`:
    senza la causa del `Dial` Asterisk risponderebbe 603 invece di 404 o 486. Ripiego e
    perimetro non cambiano.
  - Il server tiene un registro delle chiamate in Stasis per i pezzi 5 e 11.
  - Nota del 2026-12-10: con la gamba il `Dial(…,X)` gira sul `;2`, quindi i tasti di chi
    chiama (`*1`, `DYNAMIC_FEATURES`) valgono lì. Il `;2` scrive `__YGG_DIALER` con il proprio
    nome e `sys_recanswer` porta `YGG_REC` e `DYNAMIC_FEATURES` su quel canale con
    `EXPORT(${YGG_DIALER},…)`. La variabile la scrive solo il `;2`, nessun ingresso non fidato
    la imposta e non passa fra tenant; con il `Dial()` classico è vuota e i passi si saltano.
  - Nota del 2026-12-10: un esito `ANSWER` (conversazione già avvenuta) chiude chi chiama
    invece di riportarlo nel dialplan, nella sessione e nella riconciliazione, come il
    `Dial()` classico senza `g`: un `continue` richiamerebbe il membro successivo di un ring
    group o di un filtro in ordine. Il server scrive `ANSWER,16` in `SHARED(YGG_SC_RESULT)`
    alla risposta, così anche una chiamata finita senza esito del `;2` (trasferimento cieco
    del chiamato con il server giù) non richiama la destinazione.
  - Il registro chiamate è lo stesso per le due strade, con due eccezioni che vengono da Asterisk.
    Nota del 2026-12-09, Task 3 del pezzo 4, spec §9.
    - Dopo un `Dial()` senza risposta verso la voicemail, la causa di chiusura di chi chiama è
      `16 Normal Clearing` in Stasis e `0 Unknown` con il `Dial()` classico. 16 è la causa vera
      del BYE, quindi il collettore non la riscrive.
    - Un rifiuto per occupato dura 0 ms in Stasis contro 2 ms.
  - Comportamenti di Asterisk 22.11 da provare prima del codice: bridge prima della risposta,
    `T` dopo `Stasis()`, `SHARED` e `IMPORT` fra canali, trasferimenti con gamba `Local`, tasto
    `*1` attraverso la gamba. La prova è il Task 1 del piano, e ogni comportamento ha un ripiego
    dichiarato nella spec.
- **Scartate**:
  - il server che chiama direttamente i telefoni (`POST /channels/create` verso `PJSIP/…`) e
    riproduce in ARI le opzioni del `Dial()`: `U()`, `b()`, `A()`, i tasti, cellulare,
    postazioni e contatti multipli andrebbero riscritti, con il rischio di regressione più alto;
  - il passaggio in Stasis dopo la risposta (`Dial(…,G())`): lo squillo resta ad Asterisk, il
    bridge si rompe e si rifà a ogni risposta, e i tasti della conversazione vanno persi;
  - Stasis all'ingresso di ogni chiamata, con un `Local` verso il context di oggi: i servizi
    che riconoscono chi chiama dal canale (`CHANNEL(endpoint)`, codici, postazioni) vedrebbero un
    `Local`, e `Busy()` dentro il `Local` non arriva al chiamante;
  - il rifiuto quando il server non risponde (vedi il ripiego).

## ADR-0006 — Comandi sulle chiamate dal bridge del server

- **Stato**: DECISA (2026-12-10, Fase 4, pezzo 5). Si costruisce su ADR-0005; i dettagli sono
  del progettista, con l'utente che ha chiesto di procedere senza domande. Spec:
  `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`.
- **Contesto**: con ADR-0005 ogni chiamata di un interno servita da Stasis sta in un bridge
  `mixing` del server con due canali del server: il canale vero di chi chiama e il `;1` di una
  gamba `Local` il cui `;2` esegue il `Dial()` del dialplan. I telefoni chiamati stanno dietro il
  `;2`, in un bridge di Asterisk che il server non controlla. L'AMI resta spento. La v1 deve
  offrire click-to-call, riaggancio, attesa e trasferimenti su ogni chiamata controllabile, e i
  pezzi 10 (token personali), 11 (Web CTI) e la console della Fase 7 useranno lo stesso
  meccanismo.
- **Decisione**: i comandi agiscono **solo sui canali e sui bridge del server**, mai sui canali
  dei telefoni dietro un `;2`.
  - **Due lati**: una chiamata controllabile ha due lati nel bridge principale; un lato è il
    canale di chi chiama o il `;1` di una gamba del server. La parte di un lato (l'interno per
    cui si agisce) si ricava al momento del comando dal nome del canale o, per un `;1`, da
    `BRIDGEPEER` del `;2` gemello.
  - **Attesa**: il lato opposto a chi agisce passa in un bridge `holding` del server
    (`ygg-hold-{uniqueid}`) con la musica d'attesa sul bridge; la ripresa lo riporta indietro.
  - **Trasferimenti, cieco e assistito**: il server aggiunge al bridge principale una **gamba di
    consultazione** `Local` (`ygg-cns-…`) verso un context che instrada come l'interno che
    trasferisce, tutti con l'instradamento di `tenant-{slug}-sys_cmd_{n}` (`include` del
    context delle sue rotte): `tenant-{slug}-sys_cmdtr_{n}` per il cieco (`YGG_CALLER` e
    `YGG_OUT_CID` dell'interno, CallerID del trasferito: un interno chiamato vede il trasferito,
    un numero esterno il CallerID in uscita dell'interno) o `tenant-{slug}-sys_cmdas_{n}` per
    l'assistito (identità e registrazioni in uscita dell'interno: la destinazione vede chi
    trasferisce). Il cieco chiude subito il lato di chi trasferisce; l'assistito tiene il
    trasferito in attesa fino al completamento o all'annullamento. La chiamata resta nel bridge
    del server, con lo stesso `linkedid`, e resta controllabile.
  - **Click-to-call**: il server origina una gamba d'anello `Local` verso
    `tenant-{slug}-sys_c2cring`, che controlla con `DIALPLAN_EXISTS` che il numero abbia una
    strada nella classe dell'interno e poi fa squillare i suoi telefoni e la postazione occupata
    (`phone_steps`); alla risposta il server crea il bridge e una gamba verso
    `sys_cmdas_{n}`, che esce come se l'interno avesse composto il numero.
  - **Eventi e storico**: il server scrive i marcatori dei comandi (`click_to_call`, `api_hold`,
    `api_resume`, `api_transfer`) come evento utente ARI `YggStep` verso l'applicazione degli
    eventi, che il registro chiamate e gli eventi del pezzo 3 leggono come i marcatori del
    dialplan. Nessun tipo di evento nuovo.
  - **Permesso**: modulo RBAC `CallControl` (Elenco, Lettura, Scrittura; seed 11). La classe di
    servizio dell'interno decide le destinazioni: l'API non apre strade che il telefono
    dell'interno non ha.
- **Conseguenze**:
  - Le registrazioni avviate sul `;2` di una gamba (click-to-call, consultazione) continuano
    dopo un trasferimento anche senza l'interno che le ha avviate, come quelle di rotta e trunk.
  - Tre context per interno e uno per tenant in più nel dialplan; due `Local` in più per un
    click-to-call e uno per trasferimento.
  - Le chiamate servite dal ripiego di ADR-0005, le code e i servizi non si controllano
    dall'API (409 `call_not_controllable`).
  - I trasferimenti fatti dal telefono (REFER) restano di Asterisk. Il tratto a richiesta aperto
    dopo un trasferimento cieco di chi chiama (nota del 2026-12-10 in ADR-0005, 16l caso 11)
    resta aperto anche con il cieco dall'API: il tratto gira sul telefono del chiamato, dietro il
    `;2`, e né ARI né il dialplan lo fermano su un altro canale con l'AMI spento.
  - Dopo un riavvio del server la riconciliazione riprende chi era in attesa e annulla le
    consultazioni interrotte: lo stato dei comandi è in memoria.
  - Comportamenti di Asterisk 22.11 da provare prima del codice (originate di un `Local` verso
    l'app, tono di chiamata verso un canale già risposto, spostamenti fra bridge `mixing` e
    `holding`, eventi utente ARI, `BRIDGEPEER`, consultazione, `DIALPLAN_EXISTS` con `include`):
    Task 1 del piano, con un ripiego deciso nella spec per ogni voce salvo consultazione e
    chiusura del `;1`.
  - Nota del 2026-12-10 (Task 1, `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`):
    consultazione, chiusura del `;1`, originate, eventi utente, spostamenti fra bridge e
    `DIALPLAN_EXISTS` funzionano come previsto. Due cambi al meccanismo: il **tono di
    chiamata** verso un lato già risposto (click-to-call, cieco, consultazione) lo suona il
    server (`play` di `tone:425/1000,0/4000` sul canale del lato risposto, avviato prima del
    `dial` della gamba e fermato al primo `PROGRESS`/`ANSWER` della gamba: avviato dopo, un 183
    immediato lo lascerebbe acceso sopra l'audio del provider), perché Asterisk non lo genera: il prodotto non ha
    `indications.conf`; l'originate della gamba d'anello porta `formats=alaw,ulaw`, perché senza
    `formats` il `Local` nasce in `slin192` e la voce del click-to-call passa attenuata di 6 dB.
    Avvertenze: `BRIDGEPEER` del `;2` mentre squilla riporta il lato opposto del bridge del
    server (copiato dal `;1`), e il marcatore del click-to-call verso un numero senza strada non
    si scrive (422, il `;1` è già sparito).
- **Scartate**:
  - click-to-call con l'originate del solo endpoint `PJSIP` dell'interno: squilla un solo
    contatto e non la postazione occupata;
  - click-to-call con un `Local` che esegue direttamente le rotte: il chiamante sarebbe un
    `Local`, che `sys_dial` manda al `Dial()` classico, quindi non controllabile senza
    un'eccezione alla regola di ADR-0005;
  - trasferimento con il `continue` del trasferito nel dialplan: vale solo per chi chiama e la
    chiamata esce dal controllo del server;
  - un REFER chiesto al telefono: ARI non lo offre per un canale in un bridge del server;
  - attesa con la musica sul canale e `mute` nel bridge principale (resta il ripiego);
  - tipi di evento nuovi per i comandi.

## ADR-0007 — Sequenze di passi in Stasis

- **Stato**: DECISA (2026-12-17, Fase 5, pezzo 2). Si costruisce su ADR-0005; scelte del
  progettista, con l'utente che ha chiesto di procedere senza domande. Spec:
  `docs/superpowers/specs/2026-12-17-phase5-engine-actuators-design.md` (§7). Prova:
  `docs/progress/tasks/2026-12-17-prova-ari-attuatori.md`.
- **Contesto**: la Fase 5 esegue sequenze di passi (HTTP, condizioni, audio, cifre,
  destinazioni) su una chiamata viva: attuatori (pezzo 2) e instradamento dinamico (pezzo 3). Il
  dialplan non può farlo in modo sicuro: `CURL()` non ha protezione SSRF né mascheramento dei
  segreti né tempi affidabili. ADR-0005 ha già il modello: il server prende il canale in Stasis,
  il dialplan resta responsabile di instradamento e destinazioni, e un ripiego dichiarato copre
  il server assente.
- **Decisione**:
  - **Applicazione** nuova **`yggdrasil-heimdall`** (Ruling 3), con dispatcher, sessioni e
    riconciliazione proprie, nello stile di `call_services`. Argomenti di `Stasis()` scritti
    solo dal dialplan generato, mai da dati del chiamante: `actuator,{slug},{id}` (pezzo 3:
    `route,{slug},{id}`). Il tenant viene solo da qui.
  - **Ingresso**: ogni attuatore ha un context `tenant-{slug}-act_{numero}` (nome lungo con
    `context_name`). L'exten `s` conta il salto (`hop_guard`, come IVR e ring group), azzera
    `YGG_FLOW_HANDLED`, scrive `TIMEOUT(absolute)=3` ed entra in Stasis. L'exten del numero nel
    context interno (`tenant-{slug}-sys_internal`) e ogni destinazione `actuator` fanno
    `Goto(tenant-{slug}-act_{numero},s,1)`.
  - **Presa del canale**: la prima azione del server **sul canale** è sostituire il
    `TIMEOUT(absolute)` con una **rete di sicurezza** pari al limite complessivo della sequenza
    più 15 s (Ruling 5); poi manda `ring` (indicazione di squillo) se il canale non ha risposto.
    Ordine reale dell'ammissione, prima della rete: `CONTEXT` del canale via ARI, tenant e
    attuatore da MongoDB, controllo che il canale stia nel context del suo attuatore (altrimenti
    `err` senza documento), attuatore acceso, permesso di concorrenza; tutto entro i 3 s di `s`,
    con un `warn` oltre 2 s. Se il canale cade in quel tempo (`T` dopo un MongoDB lento), la
    sessione esce senza toccarlo: niente rete, niente `continue`, niente riaggancio, nessun
    documento.
  - **Risposta pigra** (Ruling 15): il server risponde (`answer`) solo al primo passo che usa
    l'audio (Riproduci, Leggi cifre); una sequenza di soli HTTP e destinazioni non risponde mai
    (nessun addebito per chi chiama da un trunk, la destinazione squilla normalmente).
  - **Ritorno al dialplan per «Vai a destinazione»** (Ruling 4): il context dell'attuatore ha un
    exten per ogni destinazione distinta che compare nei suoi passi, di nome `g` + i primi 12
    caratteri esadecimali dello SHA-256 della destinazione serializzata (tipo, numero, priorità,
    saluto). Ogni exten azzera `TIMEOUT(absolute)` e contiene i passi di `AppTargets::steps`
    (classe esterna, priorità della coda, controllo di esistenza): il dialplan resta l'unico a
    sapere come si raggiunge una destinazione. Il server controlla che l'exten esista
    (`DIALPLAN_EXISTS({context},g…,1)` letto via ARI), scrive `YGG_FLOW_HANDLED=1`, azzera
    `TIMEOUT(absolute)` e fa `continue` verso `(tenant-{slug}-act_{numero}, g…, 1)`. Il nome
    dipende dal contenuto: una modifica dei passi durante una chiamata non manda la chiamata in
    corso altrove; se la destinazione è sparita (`DIALPLAN_EXISTS` = `0`) vale l'errore, e
    l'exten **`i`** del context (`Goto(err,1)`) copre la modifica fra il controllo e il
    `continue`, che ARI accetta comunque (nota della prova).
  - **Fine, riaggancio**: il server chiude il canale.
  - **Errore, limite, rifiuto**: il server fa `continue` verso l'exten **`err`** del context,
    che azzera `TIMEOUT(absolute)`, riproduce l'audio d'errore dell'attuatore (`ss-noservice`
    se non scelto) e riaggancia.
- **Ripiego se il server non risponde**:
  - applicazione non connessa (`STASISSTATUS=FAILED`, immediato): la priorità dopo `Stasis()`
    va a `err`;
  - server connesso ma fermo: dopo 3 s l'exten `T` va a `err`;
  - server che lascia il canale senza `continue` né riaggancio (`YGG_FLOW_HANDLED` vuoto dopo
    `Stasis()`): `err`;
  - server che cade a metà sequenza: la rete di sicurezza (`T` dopo limite + 15 s) porta a
    `err`; alla riconnessione la riconciliazione manda a `err` ogni canale dell'applicazione
    senza sessione e segna `interrupted` le esecuzioni rimaste `running`;
  - nessun rifiuto: un attuatore che non risponde dice «servizio non disponibile» e chiude.
- **Comportamenti di Asterisk 22.11 provati** (Task 1, 2026-12-17, 128 PASS e 0 FAIL; nessun
  ripiego del §7.4 della spec serve; una correzione del §7.2: `DIALPLAN_EXISTS` ed exten `i`
  prima del `continue` verso `g…`):
  1. `TIMEOUT(absolute)` riscritto via ARI con il canale in Stasis, anche non risposto:
     **realizzabile**. `T` scatta all'ora nuova (8,02 s su 8 s) con il WebSocket aperto o
     chiuso; la priorità dopo `Stasis()` non gira. Confermati i tre ripieghi del §7.3
     (`FAILED` in 0,05 s, server fermo → `T` a 3 s, `continue` senza destinazione → `err`).
  2. `POST /channels/{id}/ring` su un canale non risposto: **realizzabile**. 180 Ringing al
    telefono e al trunk; prima, solo 100 Trying. Lo stato ARI resta `Ring`.
  3. `continue` verso `g…` con `Gosub(sys_dial…)`: **realizzabile con avvertenza**. `StasisEnd`
    in `yggdrasil-heimdall`, poi `StasisStart` dello stesso canale in `yggdrasil-calls`
    (`dial,{slug}`); la chiamata resta controllabile (attesa e ripresa di ADR-0006) oltre la rete
    di sicurezza. Avvertenza: un `continue` verso un exten che non esiste risponde 204 e
    Asterisk chiude il canale (603 al chiamante, «sent to invalid extension but no invalid
    handler»), senza `err`: da qui il controllo `DIALPLAN_EXISTS` e l'exten `i`, entrambi
    provati.
  4. `ChannelDtmfReceived` durante una riproduzione e durante l'attesa: **realizzabile**, con
    RFC 4733 e SIP INFO, cifre in ordine, `*` e `#` compresi. ARI non ferma la riproduzione:
    il passo che lo chiede fa `DELETE /playbacks/{id}`.
  5. `;2` della consultazione di un cieco dall'API verso un attuatore: **realizzabile**. Arriva
    con gli argomenti del dialplan; `ring` diventa `RINGING` sul `;1`; audio e cifre passano fra
    trasferito e `;2`; il riaggancio del `;2` (o `T` → `err`) chiude il `;1` e la sessione del
    pezzo 4 chiude il trasferito.
- **Conseguenze**:
  - Un WebSocket ARI in più (`app=yggdrasil-heimdall`); un context per attuatore, con `s`,
    `g…`, `err`, `i` e `T`.
  - Il server tiene in memoria le esecuzioni in corso (sessioni, contatori di concorrenza): un
    riavvio le interrompe (riconciliazione, vedi ripiego).
  - Le destinazioni di una sequenza sono note al salvataggio: lo script del pezzo 4 sceglie fra
    destinazioni dichiarate nel passo, mai una qualunque.
  - Il 204 di un `continue` non dice che la destinazione esiste: il server la controlla prima.
  - Un `g…` eseguito dal `;2` di una consultazione passa da `sys_dial` al `Dial()` classico
    (regola dei `Local` di ADR-0005; **non provato**): la chiamata resta controllabile dal bridge
    del server che tiene il `;1`.
  - Un `goto` la cui destinazione non si raggiunge chiude `failed`, codice `call`, sul percorso
    del passo `goto`.
  - **Segreti verso host remoti**: un passo `http` con `auth` manda il valore della credenziale
    all'host scelto da chi scrive il passo, per costruzione. Scrivere o cambiare un `auth` (v1,
    pannello, TUI) richiede quindi `Vault: Scrittura`, non `Vault: Elenco` (Ruling P6 del piano,
    rivisto dalla revisione finale): solo chi gestisce già i valori del portafoglio può indicare
    dove mandarli. `Vault: Elenco` serve a elencare le credenziali nei selettori. La difesa vera
    (segreto legato alle origini ammesse) è nel backlog del pezzo 4.
  - **Registro**: l'URL di un passo `http` si registra sempre senza query né frammento; il
    percorso (che può portare valori di variabili) si mostra solo con `PersonalData: Lettura`,
    come corpi e valori.
  - **`HANGUP_GRACE`**: Asterisk manda `PlaybackFinished` prima della caduta del canale; se un
    audio finisce prima della sua durata nota, la porta aspetta fino a 1,5 s la caduta, così
    un riaggancio durante l'audio chiude `caller_hangup` e non `completed` (`ce4655e`). Un
    `duration_ms` sbagliato nella libreria costa fino a 1,5 s per `play`.
- **Scartate**:
  - passi compilati nel dialplan (`CURL()`, `GotoIf`): niente SSRF, segreti in chiaro nel
    dialplan e nei log di Asterisk, tempi non controllabili;
  - riuso di `yggdrasil-services` con un ramo in più: la sua riconciliazione (parcheggio,
    paging, conferenze) ha regole diverse; un errore in un dominio non deve toccare l'altro;
  - `continue` diretto verso il context della destinazione calcolato dal server: duplica nel
    server la logica di `AppTargets::steps` (classi, priorità, esistenza);
  - AGI/FastAGI: un secondo protocollo da esporre, senza gli eventi di ARI.
- **Pezzo 3 — instradamento dinamico** (2026-12-17, Fase 5, pezzo 3; spec
  `docs/superpowers/specs/2026-12-17-phase5-dynamic-routes-design.md`, §7). Non cambia nessuna
  decisione del pezzo 2: la applica a un secondo tipo di flusso.
  - **Argomenti**: `Stasis(yggdrasil-heimdall,route,{slug},{id})`, con `id` l'`ObjectId`
    dell'instradamento (come scritto nell'ADR). Il registro usa `flow.kind = "dynamic_route"`
    **[scelta nostra]** (Ruling 1): l'argomento corto resta quello dell'ADR, il tipo del registro
    quello delle collezioni e della v1.
  - **Context** `tenant-{slug}-dyn_{nome}` (`context_name` se lungo), con gli stessi exten del
    pezzo 2: `s` (`hop_guard`, azzera `YGG_FLOW_HANDLED`, `TIMEOUT(absolute)=3`, `Stasis()`, i due
    `GotoIf` verso `err`), un `g…` per destinazione distinta dei `goto` (stesso
    `heimdall::exten::goto_exten`), `T` e `i` verso `err`.
  - **`err` è il ripiego** **[scelta nostra]** (Ruling 2): azzera `TIMEOUT(absolute)` e contiene i
    passi di `AppTargets::steps` verso la destinazione di ripiego (classe esterna compresa), invece
    dell'audio d'errore dell'attuatore. Così ogni uscita anomala già prevista da ADR-0007 (server
    non connesso, server fermo 3 s, canale lasciato senza `continue`, rete di sicurezza scaduta,
    `continue` verso un exten sparito, riconciliazione dei canali orfani) porta al ripiego senza una
    riga di codice in più nel server.
  - **Fine della sequenza senza `goto`** (`Mode::DynamicRoute`): il server fa `continue` verso
    `err`, cioè il ripiego. Errore senza `on_error`, `timed_out`, `rejected`: `err`. Passo
    `hangup`: il server chiude il canale (come l'attuatore).
  - **Spento**: `s` contiene solo `Goto(err,1)`: la chiamata va al ripiego senza entrare in Stasis.
  - **Ingresso**: ogni destinazione `dynamic_route` fa `Goto(tenant-{slug}-dyn_{nome},s,1)`.
    Nessun numero interno: l'instradamento dinamico è una destinazione, non un interno.
  - **Ammissione**: il context del canale viene dallo `StasisStart` (spec §10.1) e deve essere
    quello dell'instradamento degli argomenti; altrimenti `leave_in_place` come oggi.

## ADR-0008 — Sandbox degli script in Fase 5

- **Stato**: DECISA (2026-12-17, Fase 5, pezzo 4; scelte del progettista, l'utente ha chiesto
  di procedere senza domande; punti confermati dall'utente il 2026-12-18, nota qui sotto). Si
  costruisce su ADR-0002 (che resta valida: linguaggi, primitive, permessi tipizzati,
  default-deny) e la precisa. Spec: `docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md`
  (§8, §31). Prova: `docs/progress/tasks/2026-12-17-prova-muspell.md`.
- **Contesto**: ADR-0002 compone Landlock, seccomp e `rlimit` per ogni esecuzione e segnala due
  limiti: Landlock filtra la rete per porta e non per host (e solo da Linux 6.7), e `exec` va
  ammesso solo con un permesso. Il server gira come `yggdrasil`, proprietario della cartella dati
  (binari, chiave maestra del portafoglio): ogni processo figlio ha gli stessi diritti finché non
  li perde.
- **Decisione**:
  - **Un processo per esecuzione**: il server avvia `muspell run` per ogni passo `script`; nessun
    pool. Comunicazione su stdin/stdout con cornici JSON prefissate dalla lunghezza (spec §9).
  - **Nessuna rete nel processo dello script**: seccomp vieta `socket` del tutto; ogni richiesta
    HTTP passa al server come messaggio, e il server applica la lista di host dello script, la
    protezione SSRF dei webhook e le reti interne aperte. Il limite di Landlock sugli host non
    serve più.
  - **Nessun file nel processo dello script**: Landlock senza alcuna regola (ogni accesso al file
    system negato), applicato prima di leggere il codice.
  - **Credenziali solo nel server**: lo script nomina un permesso di credenziale; il server
    inserisce il valore nella richiesta e maschera ogni sua eco nella risposta prima di
    restituirla. La maschera cerca il valore com'è, il base64 di `basic` e il testo decodificato carattere
    per carattere come JSON (escape brevi e `\uXXXX` in qualunque caso, anche in parte) e come
    percent-encoding (`%XX` in qualunque caso, `+` per lo spazio) e le due forme combinate, in tempo lineare, con le occorrenze di tutte le credenziali della corsa sostituite in un solo giro (una contenuta in un'altra non scopre il resto); il server
    chiede `Accept-Encoding: identity`, non lascia mandare `TE` e rifiuta una risposta
    compressa. Limite noto: un'eco trasformata in altro modo (valore invertito,
    hash, codifiche non previste) non si riconosce.
  - **`exec` fuori dall'interprete** (pezzo 4b): il processo che esegue JavaScript non ha mai
    `execve`. Lo script chiede al server di lanciare un programma approvato; il server avvia un
    **lanciatore** separato (`muspell exec`) che applica un profilo proprio (Landlock: esecuzione
    solo del programma e del suo interprete, lettura delle sole librerie di sistema; seccomp:
    niente rete né segnali ad altri processi) e fa `execve`.
  - **Senza supporto del kernel, niente script** (fail closed): se la sonda (`muspell probe`) non
    conferma Landlock (ABI ≥ 1), seccomp e `no_new_privs`, ogni passo `script` fallisce con
    `sandbox`, il controllo 19 lo segnala e pannello e TUI lo mostrano. Nessuna opzione per
    eseguire senza isolamento.
  - **Stesso utente, nessun namespace**: il servizio non ha privilegi per cambiare utente; non si
    usano user namespace (non garantiti sui kernel delle due distribuzioni con systemd e OpenRC).
    La separazione fra script dello stesso utente viene da Landlock (niente `/proc`) e seccomp
    (niente `ptrace`, `kill`, `process_vm_*`).
- **Conseguenze**: un processo in più per passo (pochi millisecondi con un binario statico);
  la rete degli script è lenta quanto quella del server (un salto in più); il programma di un
  `ExecGrant` non ha rete; i kernel senza Landlock (prima di 5.13 o con Landlock non attivo fra
  gli LSM) non eseguono script.
- **Scartate**: rete diretta con Landlock ABI 4 (solo porte, non su Debian 12 con 6.1); un
  proxy HTTP locale per gli script (un socket in più da proteggere); pool di processi (stato
  condiviso fra esecuzioni di tenant diversi); `execve` nel processo dell'interprete con seccomp
  (seccomp non legge il percorso: tutto il controllo resterebbe a Landlock nello stesso processo
  che esegue codice non fidato); esecuzione degradata con un avviso (il figlio leggerebbe
  `master.key`).
- **Conferme dell'utente 2026-12-18** (spec §31):
  - **Niente script senza Landlock e seccomp**, senza alcuna opzione per forzarli: l'utente
    `yggdrasil` possiede `master.key`, un ripiego degradato equivale a nessun isolamento.
  - **Nessun permesso fa mai leggere a uno script il valore di una credenziale**: le credenziali
    si usano solo come intestazione, `basic` o parametro verso gli host elencati; niente firme
    HMAC calcolate nello script (`"mode": "read"` è rifiutato). Un permesso di lettura con
    approvazione della piattaforma resta nel backlog della Fase 11.
  - **La piattaforma vede il codice completo** dello script quando approva un `ExecGrant` (serve
    per decidere), come chi ha `Scripts: Lettura` nel tenant.
  - **L'approvazione di un `ExecGrant` non dipende dall'impronta del file del programma** (4b):
    un aggiornamento del pacchetto non ferma lo script; l'impronta all'approvazione resta solo
    come informazione. Un programma sparito o non più eseguibile fa fallire la corsa con
    `exec_missing` (avviso anche nel controllo 19).
  - Confermato anche: il programma di un `ExecGrant` gira senza rete e senza file scrivibili.
- **Esiti della prova (Task 1, 2026-12-18)**: nessuno stop di P1.
  - `rquickjs =0.15.0` senza feature (QuickJS-NG, niente `quickjs-libc`) compila per
    `x86_64-unknown-linux-musl` con le binding pregenerate (niente `bindgen`); serve `musl-gcc`
    (build nel container della release). Il binario è **static-pie** (nessun `INTERP` né
    `NEEDED`): il controllo di `file` del Task 8 accetta «static-pie linked». 2,0 MiB, circa
    0,9 MiB in più nel tarball compresso.
  - `landlock =0.4.8`, `seccompiler =0.5.0` (senza `json`).
  - Kernel di sviluppo 7.3.8: Landlock ABI 11, `no_new_privs` attivo, `open` negata con `EACCES`,
    ogni tentativo vietato (`socket`, `open`, `fork`, `exec`, `kill`, `/proc`) ucciso con SIGSYS.
    Stesso esito nei container debian-12 e alpine-3.22 (`--privileged`, utente non root).
  - Kernel di serie: debian-12 (6.1, ABI 2, niente rete in Landlock: la rete la vieta seccomp) e
    alpine-3.22 (6.12, ABI 6) hanno Landlock compilato e primo in `CONFIG_LSM`: gli script girano
    su un'installazione di serie.
  - Sotto il filtro solo `mmap` (mai `PROT_EXEC`), `munmap`, `mremap`, `write(1)`,
    `exit_group`: tutte già nella lista del §10.3, nessuna aggiunta. musl apre i file con `open`
    (non `openat`).
  - Avvio di `muspell probe` fino alla morte per SIGSYS: mediana circa 1 ms, 95° percentile
    1,6 ms: niente pool (spec §3).

### Pezzo 4b — `ExecGrant` (addendum ad ADR-0008, 2026-12-18)

- **Stato**: DECISA (Fase 5, pezzo 4b). Piano: `docs/superpowers/plans/2026-12-18-phase5-exec-grant.md`
  (Ruling P1-P23); spec §16 e §31.
- **Approvazioni nel database di controllo**: la collezione `script_exec_approvals` sta nel
  database di controllo (incluso nel backup), dove il tenant non ha nessuna via di scrittura:
  non può fabbricarsi un'approvazione. Il tenant crea solo record `pending` e li porta a
  `superseded` o `withdrawn`; solo la sessione della piattaforma li porta a `approved`,
  `refused`, `revoked`. Indice unico su (`tenant`, `script_id`, `exec_name`, `code_sha256`,
  `request_sha256`) e indice su `status`, in `SANDBOX_MIGRATIONS` (proprietario
  `yggdrasil-sandbox`, versione 1; il codice sta in `yggdrasil-heimdall` perché
  `yggdrasil-sandbox` è linkato da `muspell` e non deve dipendere da MongoDB: P1). L'azione
  dell'audit di piattaforma è `script_exec.approve` / `.refuse` / `.revoke`, senza il prefisso
  `platform.` della spec (§16.3), come ogni altra azione di `platform_audit` (P2).
- **Decisione dell'utente (§16.6): nessun blocco sull'impronta del file.** L'approvazione vale
  per percorso, argomenti ammessi, codice e richiesta. Un aggiornamento del pacchetto del
  programma non la ferma; `sha256_at_approval` è solo informativo, mostrato accanto
  all'impronta attuale. Un file sparito o non più conforme ai controlli strutturali fa fallire
  la corsa con `exec_missing` (P4). Questa scelta prevale su ogni riga più vecchia della spec.
- **Lanciatore `muspell exec`**: l'interprete JavaScript non ha mai `execve` (il profilo `run`
  non cambia). Il server avvia un processo separato che apre i file con `O_PATH|O_NOFOLLOW`,
  confronta `dev`/`ino` e proprietario con quelli del controllo (P5, TOCTOU), applica
  `rlimit`, Landlock e seccomp, risponde `ready` ed esegue `execveat` sul descrittore.
- **Profilo seccomp `exec` a lista negata** (P12): azione predefinita `Allow`, `EPERM` per
  `socket`; `socketpair` salvo `AF_UNIX` di tipo `SOCK_STREAM` o `SOCK_SEQPACKET` (un
  datagramma con indirizzo raggiunge `/dev/log`); `connect`, `bind`, `listen`, `accept`,
  `accept4`; `ptrace`, `process_vm_readv`, `process_vm_writev`, `process_madvise`, `kcmp`,
  `pidfd_open`, `pidfd_getfd`, `pidfd_send_signal`; `bpf`, `perf_event_open`, `keyctl`,
  `add_key`, `request_key`; `mount`, `umount2`, `pivot_root`, `chroot`, `unshare`, `setns`,
  `name_to_handle_at`, `open_by_handle_at`; `clone` con `CLONE_PARENT` o un flag `CLONE_NEW*`; `io_uring_setup`,
  `io_uring_enter`, `io_uring_register`, `userfaultfd`, `kexec_load`, `kexec_file_load`,
  `init_module`, `finit_module`, `delete_module`, `setsid`, `setpgid`, `migrate_pages`,
  `move_pages`; `kill` con pid fuori da {proprio, 0, −proprio}; `tkill` con tid ≠ proprio;
  `tgkill`, `rt_sigqueueinfo`, `rt_tgsigqueueinfo` con tgid ≠ proprio; `prlimit64`,
  `sched_setaffinity`, `sched_setparam`, `sched_setscheduler`, `sched_setattr` con pid ≠ 0;
  `setpriority` e `ioprio_set` salvo `which` processo e `who` 0. Un secondo filtro dà `ENOSYS` a
  `clone3` (`seccompiler` ha una sola azione di corrispondenza per filtro) ed `EPERM` a ogni
  chiamata x32 (`nr ≥ 0x40000000`, che sfuggirebbe a una lista per numero).
- **Metadati dei file (revisione finale, 2026-12-19)**: il programma ha l'uid del servizio, che
  possiede `master.key`, i backup e i binari di `versions/`; Landlock non media `chmod`, `chown`,
  gli attributi estesi né i tempi con nessuna ABI, e `truncate` solo dall'ABI 3 (debian-12 ha
  l'ABI 2). `EPERM` quindi anche per `chmod`, `fchmod`, `fchmodat`, `fchmodat2`, `chown`,
  `fchown`, `lchown`, `fchownat`, `setxattr`, `lsetxattr`, `fsetxattr`, `removexattr`,
  `lremovexattr`, `fremovexattr`, `setxattrat` (463) e `removexattrat` (466) con i numeri del
  kernel (assenti da `libc`), `utime`, `utimes`, `futimesat`, `utimensat`, `truncate`,
  `ftruncate` (gli unici descrittori scrivibili sono `/dev/null` e le pipe), e per `ioctl` con
  `FS_IOC_SETFLAGS` (anche a 32 bit), `FS_IOC_FSSETXATTR`, `FS_IOC_SETVERSION`,
  `FS_IOC_ENABLE_VERITY`, `FS_IOC_SET_ENCRYPTION_POLICY` (controllano il proprietario, non il
  modo d'apertura). Restano ammesse, con il motivo nel registro della revisione: `fallocate`,
  `copy_file_range`, `sendfile`, `splice` (vogliono un descrittore scrivibile), `link`,
  `rename`, `unlink`, `mknod` (mediate da Landlock dall'ABI 1-2), `flock` e i lock di `fcntl`
  (solo sui file leggibili per Landlock, nessun effetto sui dati).
- **Segnali via SIGIO (revisione finale, 2026-12-19)**: `fcntl` con `F_SETOWN`, `F_SETOWN_EX` o
  `F_SETSIG` e `ioctl` con `FIOSETOWN` o `SIOCSPGRP` → `EPERM`. Con un proprietario il kernel
  manda il segnale scelto (anche SIGKILL o SIGSTOP) al pid o al gruppo indicato, con il permesso
  dell'uid del servizio, senza passare da `kill`; Landlock lo media solo dall'ABI 6. `F_SETLEASE`
  e `F_NOTIFY` restano ammessi: il segnale va a chi li ha chiesti, mai ad altri.
- **Troncamento all'apertura (revisione finale, secondo giro)**: `open` e `openat` → `EPERM` se
  aprono in sola lettura o con il modo 3 («nessun accesso», per cui Landlock sotto l'ABI 3 non
  chiede diritti) insieme a `O_TRUNC` (`flags & (O_ACCMODE|O_TRUNC)` uguale a `O_TRUNC` o a
  `O_ACCMODE|O_TRUNC`, due `MaskedEq` sui 32 bit bassi): il kernel tronca chiedendo solo il permesso DAC di scrittura, che l'uid del
  servizio ha sui propri file, e Landlock sotto l'ABI 3 vede solo `ReadFile`. Le aperture in
  scrittura con `O_TRUNC` restano (le decide Landlock: solo `/dev/null`, dove `O_TRUNC` non ha
  effetto; `2>/dev/null` delle shell funziona). `openat2`, che porta i flag in memoria, riceve
  `ENOSYS` nel secondo filtro come `clone3`, e la libc ripiega su `openat`. `ioctl` nega anche
  `EXT4_IOC_SETVERSION`. `pidfd_getfd` entra
  nell'elenco perché, con lo stesso utente, ruberebbe i descrittori del server. Costo noto: un
  programma che manda segnali ai propri figli per pid riceve `EPERM`.
- **Landlock `exec`**: `Execute`+`ReadFile` solo per programma, interprete `#!` e caricatore
  (`PT_INTERP`, sotto `/lib`, `/lib64`, `/usr/lib`, `/usr/lib64`: P3); lettura delle librerie di
  sistema e dei pochi file di configurazione di base (`/etc/ld.so.cache`,
  `/etc/ld-musl-x86_64.path`, `/etc/localtime`, …); `read_paths` approvati in sola lettura, mai
  dentro né sopra le cartelle vietate (P6: `/var/lib/yggdrasil`, `/etc/yggdrasil`,
  `/var/log/yggdrasil`, `/run`, `/srv/yggdrasil-import`, `/proc`, `/sys`, `/dev`, `/home`,
  `/root`, `/tmp`, `/var/tmp`; `/srv/yggdrasil-import`, con le importazioni di ogni tenant,
  aggiunta dalla revisione finale del 2026-12-19 dopo il giro su `packaging/`); `/dev/null` in lettura e scrittura; rete negata
  (ABI ≥ 4). Il programma gira senza rete e senza file scrivibili.
- **Conseguenze**: un processo in più per `exec` (il lanciatore); chi cerca il testo letterale
  della spec per l'audit di piattaforma non lo trova (P2); un programma di terze parti che
  manda segnali ai figli per pid non funziona; togliere e rimettere una richiesta chiede una
  nuova approvazione (P9).
- **Scartate**: il blocco sull'impronta del file (scelta dell'utente); un filtro seccomp a
  lista ammessa (ogni programma di sistema richiederebbe un elenco proprio); risolvere i
  percorsi per nome dentro il lanciatore (finestra TOCTOU: P5); scrivere le approvazioni nel
  database del tenant (il tenant potrebbe falsificarle).

### Pezzo 5 — Python (addendum ad ADR-0008, 2026-12-19)

- **Stato**: DECISA (Fase 5, pezzo 5). Spec: `docs/superpowers/specs/2026-12-19-phase5-python-design.md`
  (§8, Ruling 1-16 della §28); piano: `docs/superpowers/plans/2026-12-19-phase5-python.md`. I tre
  punti di sicurezza della §29 sono **confermati dall'utente** (2026-12-19).
- **Contesto**: ADR-0002 prevede Python con RustPython in `muspell`; la scomposizione chiede di
  misurare avvio e dimensione. La prova della §6 della spec (musl, libreria ridotta) dà 7,5 ms
  per l'interprete pronto, 25-27 ms fino a `main(vars)` con `json`, `re`, `datetime`, `hashlib`,
  `base64` importati, +31,8 MB sul binario e +10,1 MB compressi nel tarball (+12,6 %).
- **Decisione**:
  - RustPython 0.6.0 nello **stesso binario** `muspell`, un interprete per processo, nessun pool;
    tempo del passo uguale a JavaScript.
  - Feature minime: `rustpython-vm` con `compiler` e `importlib`, `rustpython-stdlib` con
    `compiler`; **senza** `host_env` (niente `os`, `posix`, `socket`, `_ctypes`, `FileIO`,
    `_signal`), `threading`, `stdio`, `jit`, `freeze-stdlib`, `encodings`, `ssl`, `sqlite`. Il
    `Cargo.lock` segue quello pubblicato di RustPython 0.6.0 (`rustpython-ruff_*` 0.16.5, un solo
    `malachite-*` 0.12.0): una risoluzione fresca non compila.
  - Libreria standard: elenco chiuso di 14 moduli ammessi agli script, sorgenti congelati
    vendorizzati in `muspell/pylib/` con `MANIFEST` e licenza PSF; moduli nativi registrati per
    nome; nessun percorso di ricerca su disco.
  - **Interprete costruito dopo Landlock e prima di seccomp** (decisione dell'utente, punto 2):
    la costruzione fa `getcwd`, `stat` e `open` di file guida, `import time` prova
    `/etc/localtime`; Landlock nega le aperture e `muspell` imposta `TZ=UTC0` prima
    dell'interprete (glibc rileggerebbe `/etc/localtime` a ogni `mktime`), quindi l'ora degli
    script è UTC. Nessuna riga dello script è codice prima del filtro.
    `sys.executable`, `prefix`, `exec_prefix`, `base_prefix` e `_stdlib_dir` restano leggibili.
  - Filtro `run` **invariato**: le funzioni che chiedono altre chiamate (`time.sleep`,
    `get_clock_info`, `clock_getres`, `clock_settime`, `clock_settime_ns`) sono tolte;
    `strptime` dà `ImportError` (`_strptime` non congelato); tolti anche `print`, `input`, `open`, `help`,
    `breakpoint`, `exit`, `quit` (stdout è il protocollo).
  - L'elenco degli `import` è una **comodità, non una barriera** (decisione dell'utente, punto 3):
    per introspezione lo script raggiunge i moduli integrati già caricati, cioè solo codice già
    nel binario. Fra questi `_testinternalcapi`, sempre presente in RustPython 0.6.0 e con
    `type_assign_specific_version_unsafe` (confusione di tipo dentro il processo): rischio
    accettato al punto 1, da ricontrollare a ogni aggiornamento di RustPython.
  - Memoria: allocatore con tetto a `heap_mb` (64 MiB) sopra i byte vivi a `set_cap`, cioè
    interprete compreso (~55,7 MiB allo script), nel solo modo Python; `MemoryError` e
    l'`abort` con «memory allocation of » su una riga qualunque dei primi 16 KiB di stderr
    diventano `memory`. Lo stderr non entra nel log (solo `stderr_bytes`). Tempo: nessuna interruzione interna,
    il server uccide il gruppo allo scadere (`timeout`).
  - Linguaggio scelto alla creazione e immutabile: l'approvazione `exec` resta legata ai byte
    del codice.
- **Decisione dell'utente (punto 1): superficie più grande accettata come per JavaScript.**
  RustPython ha parti `unsafe` ed è meno provato di QuickJS; bytecode costruito a mano
  (`marshal`, `compile`) in un interprete difettoso darebbe codice nativo dentro il processo, che
  resta chiuso da Landlock e seccomp (nessun file, socket, `execve`, memoria eseguibile, `write`
  solo su 0-2) con le cornici validate dal server come da un nemico.
  - Build musl: cartella con la sola `libm.a` vuota e
    `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-L native=…"` (`pymath` collega `-lm`).
  - Licenze nel tarball: `licenses/PSF-LICENSE`, più `LGPL-3.0`, `GPL-3.0` e `THIRD-PARTY.md` per
    `malachite` (LGPL-3.0-only, collegato staticamente) e `mt19937` (BSD); decisione dell'utente
    «avvisi + sorgente pubblico» (il sorgente MIT completo con `Cargo.lock` permette il
    ricollegamento). `install.sh` verifica e installa la cartella `licenses/`.
- **Conseguenze**: `muspell` passa da 2 a 32,17 MiB (33 734 776 B; budget 36 MiB, controllato
  dalla build della release); +~1 minuto di compilazione release; +0,2 ms di caricamento anche per i passi
  JavaScript.
- **Scartate**: binario separato `muspell-py`; libreria standard completa (+6 MB compressi);
  CPython incorporato (estensioni C, libpython); filtro allargato a `nanosleep`, `clock_getres`,
  `getcwd`, `newfstatat` o `open`; interruzione con `SIGALRM` (nessun gancio sicuro in
  RustPython, thread vietati).

### Pezzo 6 — Database negli script (addendum ad ADR-0008, 2026-12-19)

- **Stato**: DECISA e SPEDITA (2026-12-19/20, Fase 5, pezzo 6; decisioni dell'utente del 2026-12-19: lettura e
  scrittura con audit, basta il tenant, reti private e locali chiuse salvo ammissione della
  piattaforma; il resto sono scelte del progettista). Spec:
  `docs/superpowers/specs/2026-12-19-phase5-db-design.md` (§9, Ruling 1-18 della §32); piano:
  `docs/superpowers/plans/2026-12-19-phase5-db.md`; prova del Task 1:
  `docs/progress/tasks/2026-12-19-prova-db.md`.
- **Contesto**: la scomposizione chiede driver per quattro motori ai due linguaggi, con le
  credenziali del portafoglio e un permesso di rete. ADR-0008 vieta la rete nel processo dello
  script e la lettura dei segreti.
- **Decisione**:
  - **Driver nel server**: `tokio-postgres` (PostgreSQL), `mysql_async` (MySQL/MariaDB),
    `tiberius` (SQL Server), `mongodb` già nel grafo (MongoDB). Lo script manda un messaggio
    `db`, il server esegue e risponde; il processo dello script resta senza rete.
  - **Versioni fissate dal Task 1** (`cargo info`, tutte senza le feature predefinite):
    `tokio-postgres` 0.7.19 (nessuna feature: niente `runtime`, solo `connect_raw` e
    `cancel_query_raw` su flussi nostri); `postgres-types` 0.2.15 (`with-serde_json-1`,
    `with-uuid-1`, `with-jiff-0_2`); `mysql_async` 0.37.1 (`minimal-rust`, `rustls-tls`,
    `tls12`; `mysql_common` 0.37.3); `tiberius` 0.13.0 (`tds73`, `rustls`); `mongodb` 3.9.1 con
    `socks5-proxy` (`fast-socks5` 0.10.0). Un solo `rustls` (0.23.45) e un solo `tokio-rustls`
    (0.26.5) nel grafo; niente native-tls, OpenSSL né zlib C; 20 crate nuovi nel grafo Linux,
    tutti MIT, Apache-2.0 o BSL-1.0 in alternativa.
  - **Connessione controllata**: ogni connessione verso il database passa per lo stesso
    controllo degli indirizzi dei webhook e del passo HTTP (`classify`, `check_addresses`) e va
    solo agli indirizzi controllati (nessuna seconda risoluzione del nome): flusso consegnato al
    driver (PostgreSQL, SQL Server), indirizzo letterale con nome TLS imposto (MySQL), ponte
    SOCKS5 locale per ogni connessione del driver MongoDB, membri del replica set compresi.
  - **TLS obbligatorio verso gli indirizzi pubblici** con verifica del certificato e del nome;
    in chiaro solo verso indirizzi interni o locali ammessi.
  - **MongoDB del centralino sempre escluso**, anche quando la sua rete è ammessa.
  - **Ammissione della piattaforma** per indirizzi interni, loopback e link-local, solo per i
    database, con porte esplicite e tenant.
  - **`query` in sola lettura** applicata dal motore; le scritture passano da `execute`, `batch`
    e dalle scritture MongoDB, e ognuna è nell'audit **prima** di eseguirla. Nei tre motori SQL
    (scostamento dalla spec, Ruling del Task 8 e correzione della revisione finale): solo
    parole iniziali di lettura (`SELECT`, `WITH`, `TABLE`, `VALUES`, `SHOW`, `EXPLAIN`, più
    `DESCRIBE`/`DESC` in MySQL), transazione `READ ONLY` e **sempre `ROLLBACK`**, mai `COMMIT`;
    i lexer sono fedeli a ciascun server (commenti `--` di PostgreSQL chiusi a `\n` o `\r`,
    quelli di MySQL solo a `\n`, `/*!` rifiutato, commenti annidati di PostgreSQL e T-SQL).
  - **Nessun pool fra corse**: al più una connessione per permesso, chiusa a fine corsa.
  - **Scostamenti dalla spec** (chiusura del pezzo):
    - MongoDB **senza scoperta** (Ruling del Task 10): un client diretto
      (`direct_connection=true`) per ogni host elencato, il primario cercato fra gli elencati;
      i membri non elencati non si contattano mai. Un replica set il cui primario non è nella
      stringa non funziona finché non lo si aggiunge;
    - SQL Server: `VerifyCa` e `trust_server_certificate` danno **verifica completa** (catena e
      nome), perché `tiberius` non verifica la sola catena e `trust_cert()` è vietato; un
      autofirmato in LAN solo con `encrypt=false` verso indirizzi interni;
    - `money` e `smallmoney` di SQL Server esatti fino a ±2⁵⁰/10⁴, oltre `unsupported_type`;
    - indizio dei segreti `database` (`value_hint`): solo schema canonico del motore, utente
      se c'è, primo host canonico e `,…` se ce ne sono altri, mai ultimi caratteri della
      stringa; gli indizi salvati con la forma vecchia si nascondono alla lettura;
    - filtri del log per `tokio_postgres`, `mysql_async`, `mongodb`, `tiberius` e `fast_socks5`;
    - `own_mongo`: la prima risoluzione parziale non segna «risolto» (nuovo tentativo a 10 s);
    - tetto di `mysql_async` (`max_allowed_packet` 4 MiB) per pacchetto, non per operazione;
      `prefer_socket(false)` sempre;
    - soglia del tarball 107 207 991 B (misura 102 102 848 + 5 %), tarball finale
      102 522 998 B;
    - rischio residuo accettato: MongoDB con TLS, il driver riserva il buffer di un messaggio
      fino a `maxMessageSizeBytes` del server (2 GiB), riserva virtuale mai toccata; abort solo
      se il kernel rifiuta lo spazio virtuale (overcommit 2, `RLIMIT_AS` basso). Rimedio nel
      backlog della Fase 11 (patch al driver o avviso di avvio).
- **Conseguenze**: i parser di quattro protocolli girano nel processo del server; il tarball
  cresce (budget nella §28 della spec, misura nella prova del Task 1); `mongodb` attiva
  `socks5-proxy`; il protocollo di `muspell` passa alla versione 2.
- **Scartate**: driver in `muspell` o in un processo `muspell db` (§7, B: segreto in un figlio,
  MongoDB senza flusso iniettabile, terzo profilo seccomp); rete diretta per lo script (§7, C);
  `sqlx` per PostgreSQL e MySQL (§10.2: nessun modo di consegnargli il flusso né di separare
  indirizzo e nome TLS); un permesso della piattaforma per ogni database (decisione 2 dell'utente);
  transazioni interattive (§16.5).
