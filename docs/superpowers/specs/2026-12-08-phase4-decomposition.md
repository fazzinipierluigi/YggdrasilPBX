# Fase 4 — API, WebSocket e Web CTI: scomposizione in pezzi

Data: 2026-12-08. Fonte: `docs/kickoff.md` §15 («Fase 4 — API/WebSocket/Web CTI»), catalogo
`docs/feature-catalog.md` §6 (Web CTI, API REST/WebSocket) e §1 (riga «Presence / BLF»), roadmap
`docs/roadmap.md`, spec di scomposizione della Fase 3 (Ruling «WebRTC fuori, in Fase 4» e
«legame utente-interno nel pezzo 7»).

## Perché

Le applicazioni di un centralino aperto sono infinite: leggere e scrivere la rubrica da un
gestionale, avviare una chiamata dal CRM con un clic, leggere le chiamate attive o lo storico,
reagire in tempo reale a uno squillo. La Fase 4 deve dare agli sviluppatori e agli utenti gli
**strumenti** per costruirle da soli, senza chiedere niente a chi sviluppa Yggdrasil: un'API
pubblica completa, documentata e stabile, eventi in tempo reale e comandi sulle chiamate. La Web
CTI per l'utente alla scrivania è il primo prodotto costruito sopra la piattaforma.

Successo: uno sviluppatore che non conosce il codice prende l'OpenAPI pubblicata, genera il
client nel suo linguaggio, si fa creare un'applicazione con i permessi che gli servono, e in un
pomeriggio fa click-to-call dal suo CRM, mette in attesa e trasferisce, e riceve gli eventi della
chiamata.

Anti-obiettivi (fallimento anche se funziona):
- un'API che cambia forma da un endpoint all'altro (form qui, JSON là; errori diversi);
- un'API che si rompe a ogni ritocco del pannello;
- **un'applicazione che può fare tutto**: fragile e non sicura. Ogni applicazione vive in un
  tenant e ha solo i permessi che le servono;
- un token che vede più di quello che i suoi permessi concedono, o un evento che porta dati di
  un altro tenant o numeri che i permessi non lasciano vedere;
- segreti (token, password SIP, PIN) nei log, nell'audit o nelle risposte dopo la creazione.

## Decisioni dell'utente (2026-12-08)

1. **Chi entra con una chiave**: lo stesso meccanismo per due proprietari — un token appartiene a
   un'**applicazione del tenant** o a un **utente** (token personale). Si parte dalle
   applicazioni.
2. **API pubblica: approccio C** — una nuova API versionata `v1` **sostituisce subito** la REST
   di oggi. Ogni pezzo migra le sue risorse, toglie le rotte vecchie e converte le verifiche
   (test Rust e prove end-to-end) che le usavano. «Facciamo subito le cose giuste e ordinate.»
3. **Web CTI**: usa l'autenticazione interna (la sessione del pannello) e si fonda sui servizi e
   sugli endpoint interni che già esistono, che possono fare da scorciatoia. Non passa per i
   token delle applicazioni.
4. **Storico chiamate**: ha un'API dedicata completa nella v1 (ricerca, dettaglio, esportazione),
   non resta solo un download del pannello.
5. **Applicazioni**: sempre agganciate a **un** tenant, con **permessi granulari** scelti uno per
   uno. Nessuna applicazione della piattaforma, nessuna applicazione che fa tutto.
6. **Attesa e trasferimento: controllo completo su ogni chiamata** — tutte le chiamate degli
   interni passano per un'applicazione Stasis, con una ADR nuova (pezzo 4).
7. **Utenti e ruoli del tenant**: un pezzo dedicato, prima delle applicazioni.
8. **Presenza e non disturbare: tutto** — stato ricavato dal centralino, non disturbare lato
   centralino che cambia l'instradamento, stato manuale dell'utente e sincronizzazione con il non
   disturbare dei telefoni.
9. **Privacy**: i permessi che l'amministratore del tenant non ha (dati personali, registrazioni)
   li assegna solo l'amministratore della piattaforma.
10. **Web CTI con un permesso proprio**; **LDAP e OIDC** in fasi successive: il modello degli
    utenti porta già la fonte di autenticazione.

## Approcci considerati per l'API

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | Promuovere la REST di oggi (`/{tenant}/...`) aggiungendo il Bearer | poco lavoro, già provata dalle 16x | nata per pannello e test: endpoint a dati form (`POST /extensions` con `number=...`), errori e paginazione diversi, nessuna versione; ogni ritocco rompe gli integratori |
| B | `v1` nuova accanto alla REST di oggi, ritirata in Fase 11 | contratto pulito subito, migrazione dei test diluita | due superfici per mesi |
| **C** | `v1` nuova che **sostituisce** la REST di oggi pezzo per pezzo | una sola superficie, ordinata, a fine fase | va migrata la REST di oggi con le sue prove (≈200 rotte in 24 moduli, ≈530 righe di chiamate nello script end-to-end) |

Scelta dell'utente: **C**. Nessun integratore esterno esiste ancora (nessun rilascio
pubblicato), quindi la REST di oggi si toglie senza periodo di compatibilità.

## Approcci considerati per attesa e trasferimento

Oggi le chiamate fra interni e verso l'esterno passano per `Dial()` nel dialplan; `Stasis()` si
usa solo per i servizi (conferenze, code, registrazioni). L'AMI è spento per scelta di sicurezza
(`asterisk_config.rs`, controllo 13 di `check-security`). Con ARI, fuori da Stasis, si può solo
riagganciare e originare.

| | Cosa | Contro |
|---|---|---|
| a | click-to-call e riaggancio ovunque; attesa e trasferimento solo sulle chiamate nate da click-to-call | le chiamate fatte dal telefono non si controllano |
| **b** | tutte le chiamate degli interni passano per un'applicazione Stasis che fa i bridge | si rifà il flusso di chiamata: rischio di regressione su tutte le 16x, ADR nuova |
| c | AMI limitato a localhost | riapre una superficie chiusa apposta |

Scelta dell'utente: **b**.

## Perimetro della fase

Dentro:
- **Utenti e ruoli del tenant**: creazione, modifica, disattivazione di utenti; ruoli
  personalizzati con permessi per modulo; da API, pannello e TUI.
- **API pubblica v1** per tenant e piattaforma: tutte le entità di configurazione e di esercizio
  oggi esposte dalla REST, storico chiamate con API dedicata, applicazioni e token; JSON,
  convenzioni uniformi, OpenAPI.
- **Applicazioni e token**: applicazioni del tenant con permessi granulari; token personali.
- **Eventi in tempo reale**: WebSocket v1 (chiamate, stato degli interni, presenza) e webhook
  firmati con gli stessi eventi.
- **Controllo delle chiamate**: chiamate degli interni in Stasis; click-to-call, riaggancio,
  attesa e ripresa, trasferimento cieco e assistito su ogni chiamata.
- **Presenza e non disturbare**: stato dal centralino, non disturbare lato centralino, stato
  manuale, sincronizzazione con i telefoni.
- **Web CTI dell'utente** e **WebRTC** (softphone nel browser, Ruling della Fase 3).

Fuori:
- **Console operatore e wallboard** (catalogo §6 e §8: `[F2]`/`[F7]`): Fase 7, contact center.
  Useranno gli stessi eventi e comandi di questa fase.
- **Screen-pop e arricchimento da CRM esterni**: tool degli agenti AI (Fase 6) o instradamento
  dinamico (Fase 5). Qui si danno gli strumenti; le integrazioni le scrive chi le vuole.
- **GraphQL** (catalogo §6, «dove utile, GraphQL-like query»): non serve per i casi d'uso
  dichiarati; backlog della Fase 11 se emerge una richiesta.
- **Applicazioni e token della piattaforma**: decisione 5. La gestione della piattaforma nella v1
  si usa con la sessione dell'amministratore della piattaforma.
- **Server function del pannello e canale della TUI**: restano interni e invariati. Pannello e
  TUI non passano per la v1.
- **Minori e backlog** dei pezzi: si chiudono in Fase 11 (regola dell'utente del 2026-10-16).

## Uscita della fase

Su un'installazione pulita:
1. l'amministratore del tenant crea utenti e ruoli dal pannello, senza `mongosh`;
2. registra un'applicazione con i soli permessi che le servono (per esempio Rubrica: Scrittura e
   Chiamate: Controllo) e ottiene un token; con quel token, da `curl` o da un client generato
   dall'OpenAPI pubblicata, legge e scrive la rubrica, cerca ed esporta lo storico, legge le
   chiamate attive, con 403 su tutto il resto;
3. la REST di oggi non esiste più: ogni rotta di gestione sta sotto `/api/v1/`, compare
   nell'OpenAPI ed è coperta da un test che la confronta con la descrizione;
4. un'applicazione avvia una chiamata click-to-call fra un interno e un numero esterno, la mette
   in attesa e la trasferisce a un altro interno; anche una chiamata fatta dal telefono si mette in
   attesa e si trasferisce dall'API; un client WebSocket e un webhook ricevono squillo, risposta,
   attesa, trasferimento e fine, solo per il tenant e con i dati che i permessi lasciano vedere;
5. un utente attiva il non disturbare dalla Web CTI (o dal telefono, che resta allineato), le
   chiamate vanno alla destinazione di «nessuna risposta» del suo interno, e il suo stato
   compare negli eventi;
6. un utente entra nella Web CTI con il login del pannello, vede presenza e chiamate, chiama con
   un clic dai contatti e dallo storico, controlla la chiamata in corso, ascolta la voicemail, e
   telefona dal browser con WebRTC;
7. tutto si gestisce da API, pannello web e TUI, con la prova end-to-end su debian-12 e
   alpine-3.22.

## Convenzioni della v1 (valgono per tutti i pezzi)

- **Percorsi senza tenant**: `/api/v1/<risorsa>` per il tenant, `/api/v1/platform/...` per la
  piattaforma. Le server function del pannello restano su `/api/<nome>` (mai un segmento `v1`).
- **Tenant dalla credenziale**: un token d'applicazione o personale e una sessione appartengono a
  un solo tenant, che decide il tenant della richiesta. L'header `Yggdrasil-Tenant: <slug>` è
  facoltativo: se c'è e non coincide, 403. Si usa lo slug, mai l'id interno del database.
- **Ingresso**: `Authorization: Bearer <token>` di un'applicazione o di un utente; in più la
  sessione del pannello (cookie), con il controllo d'origine sui metodi che scrivono, così le
  prove e `curl` dopo il login funzionano senza token. Le rotte `/api/v1/platform/...` accettano
  solo la sessione dell'amministratore della piattaforma.
- **WebSocket dal browser**: il browser non manda header sul WebSocket; la credenziale arriva nel
  primo messaggio dopo la connessione (o con la sessione), mai nella query.
- **Permessi**: lo stesso RBAC di oggi (`Module` e `Level`), dichiarato su ogni rotta. Un'
  applicazione ha **permessi granulari** propri (una lista di modulo e livello), non un ruolo che
  concede tutto; chi la crea non può darle più dei propri permessi. Un token personale ha al
  massimo i permessi dell'utente. Mascheramento di numeri e nomi come oggi (`PersonalData`).
- **Formato**: solo JSON in entrata e in uscita (import ed export CSV restano file, ma le
  risposte che li descrivono sono JSON); date RFC 3339 in UTC; identificatori come stringhe.
- **Errori**: un solo corpo per tutti, `{"error": {"code": "...", "message": "...", "field": "..."}}`,
  con `code` stabile in inglese e `message` in italiano; 400, 401, 403, 404, 409, 413, 422, 429.
- **Collezioni**: paginazione uniforme (`limit` e cursore opaco), filtri come query.
- **Scrittura**: `POST` crea, `PUT` sostituisce, `PATCH` cambia solo i campi presenti, `DELETE`
  toglie; risposte con la risorsa.
- **Versione**: dentro `v1` solo aggiunte compatibili (campi nuovi, endpoint nuovi); una
  modifica incompatibile apre `v2`.
- **OpenAPI 3.1** generata dal codice (`utoipa`, libreria nuova dentro lo stack axum/serde),
  servita a `/api/v1/openapi.json`; un test d'inventario come `ui_routes_declared` fallisce se una
  rotta v1 manca dalla descrizione o se la descrizione ha una rotta che non esiste.
- **Limiti**: limitazione di frequenza per token (429), legata al firewall del pezzo 7 della
  Fase 2 per i token sbagliati.
- **Segreti**: il token si mostra una volta sola alla creazione; nel DB solo l'hash; mai nei log
  né nell'audit; audit di ogni scrittura con l'applicazione o l'utente come attore.
- **Rotte interne del pannello** (non v1): login e logout, i download che il browser apre da un
  link (export della rubrica e dei personali, registrazioni, audio, voicemail, backup) e gli
  upload del pannello. Restano con la sola sessione e sono elencate come eccezione dichiarata nel
  test d'inventario. Le stesse funzioni esistono anche nella v1 per i programmi (per esempio
  l'esportazione dello storico, decisione 4).

## I pezzi

Ogni pezzo segue il ciclo delle fasi precedenti: brainstorming, spec, piano, esecuzione con
sub-agent, review, prova end-to-end in una sezione nuova di `packaging/test/in-container-test.sh`
(`f4a`, `f4b`, …: le sezioni 17-21 esistono già), merge locale in `develop`. I pezzi di migrazione convertono anche le sezioni
esistenti (16a-16v) che chiamano le rotte che spostano.

### Pezzo 1 — Utenti e ruoli del tenant

Utenti del tenant (creazione, modifica, disattivazione, reimpostazione della password, legame
all'interno già esistente) e ruoli personalizzati con permessi per modulo, oltre ai due del seed.
Modulo RBAC nuovo per utenti, ruoli e (dal pezzo 2) applicazioni. Regola: nessuno concede più
dei permessi che ha. Da pannello e TUI; nella v1 nasce già con le convenzioni (questo pezzo apre
lo scheletro della v1: corpo d'errore, paginazione, OpenAPI, test d'inventario, ingresso con la
sessione). Chiude l'eccezione dichiarata della Fase 3 («utenti oltre al primo in MongoDB»).

### Pezzo 2 — Applicazioni, token e prime risorse della v1

Applicazioni del tenant (nome, permessi granulari, token con hash, ultimo uso, scadenza
facoltativa, revoca, più token per la rotazione), da API, pannello e TUI. Ingresso Bearer e
limitazione di frequenza. Prime risorse migrate, quelle dei casi d'uso dichiarati: **rubrica
condivisa** (con import ed export), **contatti personali** (solo con la sessione o un token
personale: un'applicazione non legge i personali), **storico chiamate** (ricerca, dettaglio,
esportazione), **chiamate attive**. Le rotte vecchie di queste risorse si tolgono e le sezioni
16t, 16u e quelle che leggono storico e chiamate attive passano alla v1.

### Pezzo 3 — Eventi in tempo reale (WebSocket)

Modello degli eventi, unico per WebSocket e webhook: ciclo di vita della chiamata (squillo,
risposta, attesa, trasferimento, fine, con gli stessi campi e mascheramenti dello storico) e
stato degli interni (registrato, libero, occupato, squilla). `GET /api/v1/events` in WebSocket
con sottoscrizione per tipo, heartbeat e ripresa dopo una disconnessione breve; filtro per tenant
e permessi. Nasce dagli eventi ARI che il server riceve già e dagli hint degli interni; il pezzo 4
lo arricchisce.

### Pezzo 4 — Chiamate degli interni in Stasis (ADR nuova)

ADR: le chiamate degli interni (fra interni, in uscita, in entrata verso un interno) passano per
un'applicazione Stasis del server, che crea i bridge e chiama i destinatari, al posto di `Dial()`
nel dialplan. Il dialplan resta per instradamento, classi di servizio, orari e servizi; la
decisione «chi chiamare» non cambia, cambia chi esegue il collegamento. Comportamento invariato
verso il chiamante e verso i telefoni (squilli, BLF, CallerID, registrazione, nome dalla rubrica,
codici di risposta), dimostrato dalle sezioni 16x che devono restare verdi. Cosa succede se il
server non risponde ad Asterisk (ripiego) lo decide l'ADR. Pezzo a sé perché tocca il cuore del
flusso di chiamata.

### Pezzo 5 — Comandi sulle chiamate

Click-to-call (squilla prima l'interno, poi parte la chiamata al numero, con classe di servizio,
CallerID e regole di uscita dell'interno), riaggancio, attesa e ripresa, trasferimento cieco e
assistito, su ogni chiamata grazie al pezzo 4. Permesso nuovo per il controllo delle chiamate.
Un'applicazione agisce sugli interni del tenant che i suoi permessi concedono; un token personale
solo sul proprio interno.

Nota del 2026-12-10 (esecuzione del pezzo 4): il pezzo riprende la differenza accettata del
tratto a richiesta che resta aperto dopo il trasferimento cieco di chi chiama verso una
destinazione che registra (spec `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`,
§9, 16l caso 11), se i trasferimenti passano dal server; le chiamate servite dal ripiego del
pezzo 4 (`Dial()` classico) restano non controllabili.

### Pezzo 6 — Presenza e non disturbare

Non disturbare lato centralino per interno: le chiamate vanno alla destinazione di «nessuna
risposta» dell'interno (segreteria, follow-me o occupato). Stato manuale dell'utente
(disponibile, assente, in riunione, …) solo informativo. Sincronizzazione con il non disturbare
dei telefoni nei due sensi, per i produttori che la permettono (il brainstorming del pezzo
verifica i meccanismi per produttore, per esempio la sincronizzazione delle funzioni via SIP, e
dichiara chi resta fuori); comportamento sulle postazioni condivise. Stato negli eventi del pezzo
3, da API, pannello e TUI.

### Pezzo 7 — Migrazione della configurazione del tenant

Interni, trunk, rotte in entrata e in uscita, classi di servizio, orari, impostazioni, audio,
IVR, ring group, parcheggio, paging, voicemail, conferenze, registrazioni. Per ogni risorsa: rotte
v1 con le convenzioni, OpenAPI, rotte vecchie tolte, test Rust e sezioni end-to-end convertiti.
Probabilmente in due spec (7a: interni, trunk, rotte, classi, orari, impostazioni; 7b: le
applicazioni di chiamata), decisione del brainstorming del pezzo.

Nota (2026-12-12): il pezzo 7 è diviso in due spec. **7a chiuso** (spec
`docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`): interni e postazioni,
trunk, rotte in entrata e in uscita, classi di servizio, orari, impostazioni del tenant (SMTP e
modello dell'email compresi), 66 rotte v1, 71 rotte vecchie tolte, prova end-to-end f4g. **7b**:
audio, IVR, ring group, parcheggio, paging, voicemail, conferenze, registrazioni e anche le
**code**, che questo elenco non nominava (Ruling 1 della spec di 7a: sono un'applicazione di
chiamata come ring group e IVR). Restano a 7b anche `/{tenant}/extensions/{number}/voicemail` e
`/{tenant}/settings/recordings`, con i percorsi v1 riservati.

Nota (2026-12-12): **7b chiuso** (spec `docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`):
audio, IVR, ring group, paging, parcheggio, conferenze, caselle e messaggi vocali, registrazioni
e code in 64 rotte v1 con il permesso di oggi, 60 rotte vecchie tolte, sei rotte che il browser
del pannello apre rimaste come rotte interne, prova end-to-end f4h. La REST di configurazione del
tenant è chiusa e il pezzo 7 è finito.

### Pezzo 8 — Migrazione della piattaforma e del provisioning

Telefoni, template, firmware, impostazioni di provisioning e della directory, TFTP, SIP TLS,
sicurezza (firewall, ban), backup e ripristino, impostazioni della piattaforma. Alla fine del
pezzo la REST di oggi non ha più rotte di gestione: il router vecchio si cancella. Le rotte
pubbliche dei telefoni (`/_prov/...`), le pagine del pannello e le rotte interne del pannello
(convenzioni, ultimo punto) restano dove sono.

Nota (2026-12-12): il pezzo 8 è diviso in due spec (59 rotte vecchie, circa 65 rotte v1 con la
documentazione). **8a** (spec `docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md`,
prova f4i): tutto `provisioning/rest.rs` e `tftp/rest.rs`, cioè telefoni, catalogo, modelli dei
tasti, impostazioni del provisioning e token, directory, telefoni sconosciuti, file
personalizzati, firmware del tenant, provisioning di piattaforma, TFTP e libreria dei firmware:
38 rotte vecchie (36 tolte, 2 rotte interne del pannello per il caricamento dei firmware), 40
rotte v1. **8b** (dopo il merge di 8a, prova f4j): sicurezza, backup e ripristino, SIP TLS (21
rotte vecchie, il download dei backup resta anche rotta del pannello), pagina `GET /api/v1/docs`
con Scalar self-hosted (requisiti vincolanti nel §28.3 della spec di 8a) e cancellazione del
router vecchio. Approvazione dei trunk per IP e gestione dei tenant, che non hanno rotte REST,
restano fuori dalla v1 (backlog della Fase 11).

Nota (2026-12-13): **8a è chiuso** (branch `feat/phase4-platform-a`, prova f4i): 40 rotte v1 (27
del tenant e 13 della piattaforma), 36 rotte vecchie tolte, 2 rotte interne del pannello per il
caricamento dei firmware (`POST /platform/firmware` e `…/check`), REST del tenant chiusa. Resta
**8b**: sicurezza, backup e ripristino, SIP TLS, pagina `/api/v1/docs` con Scalar e
cancellazione del router vecchio, con il perimetro del §28 della spec di 8a. Dettagli nel
JOURNAL del 2026-12-13, «Fase 4, pezzo 8a».

Nota (2026-12-13): **8b è chiuso** (branch `feat/phase4-platform-b`, prova f4j) e con lui il
pezzo 8: 28 rotte v1 (26 della piattaforma con la sola sessione della piattaforma e 2 pubbliche
della pagina `/api/v1/docs`, Scalar 1.88.0 self-hosted), 20 rotte vecchie tolte, una rotta
interna del pannello (`GET /platform/backup/file/{nome}`), **router vecchio cancellato**: la REST
di prima non esiste più (187 rotte tolte nella Fase 4). Dettagli nel JOURNAL del 2026-12-13,
«Fase 4, pezzo 8b».

### Pezzo 9 — Webhook

Sottoscrizioni per applicazione: URL HTTPS, tipi di evento, segreto. Consegna firmata (HMAC con
marca temporale), tentativi con attesa crescente, sospensione dopo errori ripetuti, registro
delle ultime consegne visibile da API e pannello. Stessi eventi e filtri del pezzo 3.

Nota (2026-12-13): spec `docs/superpowers/specs/2026-12-13-phase4-webhooks-design.md`, pezzo
**non diviso** (12 rotte v1, 8 task, sezione f4k). Due aggiunte rispetto a questo paragrafo: le
**reti interne dei webhook**, che l'amministratore della piattaforma apre per tenant
(`/api/v1/platform/webhook-networks`, unica eccezione alla regola «solo indirizzi pubblici e
HTTPS» contro le SSRF), e la **prova** (`webhook.ping`) con il **nuovo tentativo a mano** dal
registro. Firma nel formato Standard Webhooks; i webhook li gestiscono le persone con
`Applications: Scrittura`, non le applicazioni col loro token.

Nota (2026-12-13): **il pezzo 9 è chiuso** (branch `feat/phase4-webhooks`, prova f4k), con nove
task invece degli otto della nota sopra (il «motore e servizio» diviso in servizio con cache e
motore). 12 rotte v1 (10 del tenant e 2 della piattaforma, `webhook-networks`), pannello e TUI,
migrazione 5 del tenant, nessuna ADR nuova. Dettagli nel JOURNAL del 2026-12-13, «Fase 4, pezzo 9».

### Pezzo 10 — Token personali

L'utente crea e revoca i propri token dal suo profilo (API, pannello, TUI); un token personale ha
al massimo i permessi dell'utente, eventualmente ridotti a un sottoinsieme, e i comandi del pezzo
5 solo sul proprio interno. L'amministratore vede e revoca i token del tenant.

Nota (2026-12-13): spec `docs/superpowers/specs/2026-12-13-phase4-personal-tokens-design.md`,
pezzo **non diviso** (7 rotte v1, 8 task, sezione f4l). Scelte da sapere: modulo RBAC nuovo
`PersonalTokens` (seed 13) per creare e usare i propri token; token `yggp_…` con **scadenza
obbligatoria** entro 366 giorni; livello effettivo = minimo fra le voci del token e i livelli
**correnti** dei ruoli dell'utente (mai il breakglass); `Users`, `Applications` e
`PersonalTokens` mai concessi, e gestione di identità e token solo con la sessione
(`session_required`); comandi sulle chiamate (anche elenco e dettaglio) e scritture della presenza
solo sull'interno legato all'utente, sempre con `CallControl`/`Presence` del suo ruolo (il
permesso della Web CTI del pezzo 11 potrà aprirli senza); utente disattivato o senza
`PersonalTokens` → token sospesi, password reimpostata → revocati, utente cancellato →
cancellati; l'amministratore li vede e revoca con `Users`.

Nota (2026-12-13): **il pezzo 10 è chiuso** (branch `feat/phase4-personal-tokens`, prova f4l), con
nove task invece degli otto della nota sopra (pannello e TUI separati). 7 rotte v1 (4 `me` con la
sola sessione e 3 dell'amministratore), pannello e TUI, migrazione 6 dell'utente e seed 13, nessuna
ADR nuova. Per il pezzo 11: il suo permesso dedicato della Web CTI può aprire comandi e presenza sul
proprio interno anche ai token personali (`scope_of` di `call_control` e `presence`), con una nota
datata nella spec del pezzo 10 (§32). Dettagli nel JOURNAL del 2026-12-13, «Fase 4, pezzo 10».

### Pezzo 11 — Web CTI dell'utente

Pagina dell'utente con la sessione del pannello, sui servizi interni: presenza e non disturbare,
stato del proprio interno, chiamata con un clic da contatti condivisi e personali e dallo
storico, controllo della chiamata in corso (riaggancio, attesa, trasferimento), storico
personale, voicemail con ascolto. Accesso con un permesso RBAC dedicato alla Web CTI (decisione
dell'utente). In tempo reale con gli eventi del pezzo 3 (sullo stesso bus
interno, con la sessione). Solo componenti rust-ui.

Nota (2026-12-14): **chiuso** sul branch `feat/phase4-web-cti`, senza dividere il pezzo (0 rotte v1,
2 rotte interne del pannello, 1 pagina, 15 server function, 8 task, sezione f4m). Pagina «Il mio
telefono» sul solo proprio interno; modulo RBAC `WebCti` (24 moduli, seed 14); `WebCti: Scrittura`
apre anche ai token personali comandi e presenza sul proprio interno (nota datata nella spec del
pezzo 10, §32). Durante il pezzo: correzione fuori piano della regola di parte dopo un
trasferimento (`transferred_out`/`transferred_in` in `data.call`, nota nella spec del pezzo 3) e
una fix wave dopo la revisione finale. Prossimo: pezzo 12 (WebRTC nella Web CTI). Dettagli, Ruling e
backlog nel JOURNAL del 2026-12-14, «Fase 4, pezzo 11».

Nota (2026-12-13): spec `docs/superpowers/specs/2026-12-13-phase4-web-cti-design.md`, pezzo
**non diviso** (0 rotte v1, 2 rotte interne del pannello, 1 pagina, 15 server function, 8 task,
sezione f4m). Scelte da sapere: modulo RBAC nuovo `WebCti` («Web CTI», seed 14, solo `Scrittura`
significativo, a `tenant-admin`; nessun ruolo di sistema nuovo: l'amministratore crea un ruolo
«Scrivania»); pagina «Il mio telefono» (`/:tenant/admin/me/phone`) in cima al gruppo «Personale»,
atterraggio dopo il login per chi non ha la dashboard; tutto **solo sul proprio interno** (quello
legato, mai scelto dal browser), con `Only` anche per chi ha `CallControl`; numeri delle proprie
chiamate, del proprio storico e della propria segreteria in chiaro senza `PersonalData`; tempo reale
da una rotta interna WebSocket con la sessione (`/{tenant}/cti/events`) che manda solo **avvisi**
filtrati sul proprio interno, poi la pagina rilegge con una server function (riconnessione con
attesa crescente e polling di ripiego); chiamate visibili = comandabili (regola di `CallScope::Only`:
quelle di gruppo e coda entrano alla risposta); storico personale dal momento del legame (campo
nuovo `extensions.user_linked_at`); segreteria con ascolto da una rotta interna per id (casella
dalla sessione), segna letto all'ascolto, cancella, niente download; rubrica leggibile con `WebCti`
senza `Contacts`; nessuna TUI, nessuna rotta v1 nuova, nessuna azione d'audit nuova. **Token
personali**: `WebCti: Scrittura` apre i 9 comandi sulle chiamate e il `PATCH` della presenza sul
proprio interno anche senza `CallControl`/`Presence` (guardia alternativa dichiarata con
`OwnExtensionRoute`); la sessione sulla v1 resta com'è. WebRTC: solo il punto d'aggancio (§16 della
spec).

### Pezzo 12 — WebRTC nella Web CTI

Softphone nel browser: SIP su WebSocket sicuro che passa dall'HTTPS di `yggdrasil` (stessa
origine e stesso certificato del pannello) verso Asterisk, media DTLS-SRTP, interno WebRTC accanto
al telefono fisico (stesso numero, più dispositivi). Chiamate in entrata e in uscita dalla Web CTI.

Nota (2026-12-14): spec `docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md`, pezzo **diviso**
in **12a** «WebRTC lato centralino» (7 task, branch `feat/phase4-webrtc-a`) e **12b** «Telefono nel
browser» (5 task, branch `feat/phase4-webrtc-b`, dopo il merge di 12a), una spec sola e due piani; 0
rotte v1 nuove, 1 rotta interna (`GET /{tenant}/cti/sip`), 1 server function (`ui_webrtc_config`),
sezione f4n (casi 1-14 da 12a, 15-17 da 12b). Scelte da sapere: dispositivo come endpoint separato
`{slug}-{n}.web` (`webrtc = yes`, ACL solo loopback, G.711, certificato DTLS autogenerato) acceso
dall'amministratore con il campo nuovo `webrtc` dell'interno (v1, pannello, TUI; niente postazioni né
numeri con lettere), che squilla ovunque squilla il telefono (chiamata diretta, ring group, code,
follow-me; non il paging) e chiama con le regole dell'interno (`YGG_CALLER`); funzione unica
`device_of` per tutti i parser di canali ed endpoint; `extension.state.devices { phone, browser }` con
`registered = phone || browser`; proxy SIP in `yggdrasil` verso il `ws` di Asterisk in loopback, con
i controlli del §10.2 del pezzo 11 (stessi codici e ordine, poi sottoprotocollo `sip`, TLS o
loopback, interno acceso, «Reti ammesse»), regole sui messaggi (solo `REGISTER`, `INVITE`, `ACK`,
`BYE`, `CANCEL`, identità del proprio dispositivo, destinazioni come il click-to-call) e **firma del
digest nel proxy**: il browser non riceve mai la password; una connessione attiva per utente con
presa in carico (4409); chiusure 4401/4403/4410; audit `webrtc.connect` e `webrtc.refused`; JsSIP
(MIT) vendorizzata con `vendor-jssip.sh` e servita da `/webphone/`, telefono nel layout del tenant con
una barra resa dal server, attesa e trasferimento con i comandi del pezzo 5; nessun STUN/TURN (backlog
per il centralino dietro NAT); nessun modulo RBAC nuovo (seed 14), nessuna ADR. Media non provati in
container: restano alla prova visiva dell'utente (§26 della spec).

Nota (2026-12-14): **12a chiuso** sul branch `feat/phase4-webrtc-a` (dispositivo WebRTC dell'interno,
configurazione di Asterisk, riconoscimento del dispositivo in eventi, chiamate e storico, proxy SIP su
WebSocket, sezione f4n casi 1-14); **12b da fare** (libreria SIP nel browser, client, interfaccia,
prova visiva). Dettagli nel JOURNAL del 2026-12-14, «Fase 4, pezzo 12a».

Nota (2026-12-14): **12b chiuso** sul branch `feat/phase4-webrtc-b` e con esso il **pezzo 12**: JsSIP
3.10.10 (dal tag git, non da npm) vendorizzata e servita da `/webphone/`, strato `webphone.js`, contesto
`WebPhone`, `Card` «Telefono nel browser» e barra del telefono, una scheda attiva per utente con le
altre in specchio, f4n casi 15-17; prova visiva nel browser lasciata all'utente. Dettagli nel JOURNAL
del 2026-12-14, «Fase 4, pezzo 12b». Chiusa la scomposizione dei pezzi 1-12 della Fase 4.

## Ordine e grafo delle dipendenze

```
Fase 2 e Fase 3 (servizi, RBAC, ARI, rubriche, legame utente-interno)
   └─ 1 Utenti e ruoli (apre lo scheletro della v1)
        └─ 2 Applicazioni, token, rubrica, storico, attive
             ├─ 3 Eventi WebSocket
             │    ├─ 4 Chiamate degli interni in Stasis (ADR)
             │    │    ├─ 5 Comandi sulle chiamate
             │    │    └─ 6 Presenza e non disturbare
             │    └─ 9 Webhook
             ├─ 7 Migrazione configurazione del tenant
             │    └─ 8 Migrazione piattaforma e provisioning
             └─ 10 Token personali
   11 Web CTI (dopo 5 e 6)
        └─ 12 WebRTC
```

Ordine di esecuzione: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12. Il pezzo 4 viene prima della
migrazione (7-8) perché cambia il flusso di chiamata che le prove migrate devono poi coprire; i
pezzi 7 e 8 chiudono la promessa dell'approccio C prima dei canali nuovi; la Web CTI viene dopo
gli strumenti per gli sviluppatori, perché la fase è per loro.

## Regole comuni a tutti i pezzi

- Solo Linux x86_64; nessun container nel prodotto; tutto nel binario `yggdrasil`.
- Database per tenant (ADR-0003): utenti, ruoli, applicazioni, token, sottoscrizioni, stati di
  presenza nel DB del tenant. Ogni collezione nuova classificata nel catalogo del backup (i token
  si salvano solo come hash).
- La logica sta nei servizi (`crates/yggdrasil-server/src/services`), condivisi da v1, pannello e
  TUI: la v1 non duplica regole.
- Testi dell'interfaccia in italiano nel crate condiviso `yggdrasil-ui`; web solo con
  componenti e blocchi rust-ui; TUI con le stesse regole e permessi.
- Permesso dichiarato su ogni rotta v1, test 200/401/403, test d'inventario dell'OpenAPI.
- Processo di test: `packaging/dev/test.sh` con filtro, nextest, pool MongoDB.

## Scelte prese in autonomia

- Ruling: tenant dalla credenziale, percorsi senza tenant, header `Yggdrasil-Tenant` facoltativo
  e controllato — un token o una sessione appartengono già a un solo tenant; gli stessi URL
  valgono per tutti e un token non può puntare per errore a un altro tenant (proposta discussa
  con l'utente il 2026-12-08) — costo se sbagliato: un rinomina meccanica prima del primo
  rilascio.
- Ruling: la v1 accetta anche la sessione del pannello — le prove end-to-end e `curl` dopo il
  login restano semplici, e la Web CTI può usare un endpoint v1 come scorciatoia — costo: il
  controllo d'origine sui metodi che scrivono, già presente per le server function.
- Ruling: login, logout, download aperti da un link e upload del pannello restano rotte interne
  fuori dalla v1 — il browser non manda un Bearer su un link, e il pannello non passa per la v1
  (decisione 3) — eccezione dichiarata nel test d'inventario; le stesse funzioni per i programmi
  stanno nella v1.
- Ruling: `utoipa` per l'OpenAPI — genera la descrizione dai tipi Rust, così non diverge dal
  codice; resta dentro axum e serde — se non regge un caso, si scrive la descrizione a mano per
  quel caso e il test d'inventario resta.
- Ruling: le applicazioni non leggono i contatti personali — i personali sono riservati
  all'utente (spec del pezzo 7 della Fase 3) — un'integrazione che li vuole usa un token
  personale (pezzo 10).
- Ruling: lo scheletro della v1 nasce nel pezzo 1 — utenti e ruoli sono la prima risorsa nuova,
  e farla subito con le convenzioni evita di migrarla dopo — costo: il pezzo 1 è più grande.
- Ruling: prove end-to-end nuove nelle sezioni `f4a`, `f4b`, … — le 16x restano della Fase 3 e le
  sezioni 17-21 esistono già — costo nullo.
- Ruling: console operatore, wallboard e GraphQL fuori dalla fase — il catalogo li assegna alla
  Fase 7 o non servono ai casi d'uso — si aggiungono come pezzi indipendenti dopo il 12.
- Ruling: ADR nuova solo per il pezzo 4 (chiamate in Stasis); se il pezzo 6 (sincronizzazione del
  non disturbare) o il 12 (WebRTC) scoprono un vincolo non coperto, ci si ferma e si chiede
  (kickoff §16).
