<p align="center">
  <img src="docs/assets/yggdrasil-logo.svg" alt="Yggdrasil PBX" width="160">
</p>

<h1 align="center">Yggdrasil PBX</h1>

<p align="center">
  Centralino VoIP multi-tenant in Rust basato su Asterisk, con pannello web e TUI da terminale.
</p>

---

> **Stato: in sviluppo.** Le Fasi 0 (fondamenta), 1 (MVP telefonico), 2 (applicazioni core) e 3
> (provisioning e rubriche) sono chiuse; la Fase 4 (API e CTI) è in corso, con i pezzi 1
> (utenti e ruoli, scheletro della v1), 2 (applicazioni, token e prime risorse della v1) e 3
> (eventi in tempo reale, WebSocket) completati, e con i seguenti fino al pezzo 11 (Web CTI dell'utente). Il primo rilascio stabile arriva dopo la Fase 11
> (`docs/roadmap.md`). Esistono prerelease canary (`X.Y.Z-canary.N`) costruite da `develop`, non
> adatte alla produzione.

## Cosa fa oggi

- **Multi-tenant**: ogni tenant ha il suo database MongoDB, i suoi utenti e ruoli (RBAC per
  risorsa con livelli Nessuno / Elenco / Lettura / Scrittura); la piattaforma gestisce i tenant
  e approva i trunk per indirizzo IP.
- **Telefonia**: interni SIP con credenziali generate, code con strategie e membri, trunk
  (con registrazione o per indirizzo IP), rotte in uscita e in entrata con anteprima,
  chiamate attive in tempo reale. Asterisk è scaricato, verificato (firma ed25519) e
  supervisionato dal servizio; la configurazione si ricarica via ARI.
- **SIP cifrato** (Fase 3, pezzo 4): trasporto TLS sulla porta 5061 e SRTP (SDES) con un solo
  certificato della piattaforma, per interni (cifratura `nessuna`, `preferita`, `obbligatoria`),
  telefoni (trasporto `tls`) e trunk. Un interno «obbligatoria» passa dalla guardia del
  contesto `tenant-{slug}-sys_secure`, che risponde 488 a chi chiama senza un canale cifrato;
  il rinnovo del certificato è una ricarica, lo spegnimento riavvia Asterisk. Prova end-to-end
  16r (306 verifiche) con un telefono python che parla TLS e SRTP veri. Limiti: nessun telefono
  fisico; le parti **[ASSUNZIONE]** delle prove preliminari vanno confermate su hardware.
- **TFTP integrato e guida DHCP** (Fase 3, pezzo 5): un server TFTP in sola lettura dentro il
  servizio (spento di default, porta 6969, solo reti fidate) per i telefoni che scaricano la
  configurazione dall'opzione 66 del DHCP, con gli stessi file del provisioning HTTPS, e una
  guida DHCP (opzioni 66, 160 e 43) nel pannello e nella TUI. Il servizio non apre mai la 69:
  il reindirizzamento (nftables o iptables) lo scrive l'amministratore dell'host. Il token
  viaggia in chiaro nella LAN e la configurazione cifrata (TLS o SRTP) non si serve in TFTP.
  Il Plug-and-Play SIP (multicast) è nel backlog della Fase 11: Asterisk tiene la 5060 su
  `0.0.0.0` senza `SO_REUSEADDR` e non c'è modo di entrare nel gruppo senza una patch.
  Dettagli e limiti: `packaging/README.md`, «TFTP e guida DHCP». Prova end-to-end 16s.
- **Rubrica condivisa e nome del chiamante** (Fase 3, pezzo 6): una rubrica per tenant (nome,
  cognome, azienda, email, note e fino a 8 numeri) con ricerca, importazione ed esportazione CSV
  (UTF-8 e Windows-1252, anteprima, «aggiungi» o «sostituisci»), pannello, API v1 e TUI. In entrata
  Asterisk chiede al servizio il nome di chi chiama (`CURL()` verso un listener su 127.0.0.1 con una
  chiave solo nell'intestazione, timeout di 1 s) e lo scrive nel `From`; il nome compare anche nel
  registro chiamate, in entrata e in uscita. Opzioni: sempre, se manca, mai. Prova end-to-end 16t
  (280 verifiche della 16t su debian-12). Limiti: nessun telefono fisico; vCard, Google e Outlook
  nel backlog; il nome si cerca solo in entrata; la verbosità di Asterisk non va alzata a 3 o più
  in produzione (mostra la chiave). L'esportazione dalla TUI scrive in
  `/var/lib/yggdrasil/exports/<tenant>/` (file `0600`, cancellato dopo 7 giorni); l'importazione
  legge da `/srv/yggdrasil-import/<tenant>/`. Dettagli: `packaging/README.md`, sezione 16t.
- **Contatti personali e legame utente-interno** (Fase 3, pezzo 7): ogni utente del pannello,
  anche senza alcun modulo, ha la pagina «I miei contatti» (`/{t}/admin/me/contacts`, API v1
  `/api/v1/me/contacts…`, solo con la sessione) con gli stessi campi, ricerca e CSV della rubrica condivisa, fino a 2000
  contatti, e «Cancella tutti i miei contatti». Li vede solo lui: nessun permesso, nemmeno di
  `tenant-admin`, apre i contatti altrui; audit e log non ne riportano mai i contenuti.
  L'amministratore con `Extensions: Scrittura` lega un utente a un interno (uno a uno, anche
  dalla TUI): sulle chiamate in entrata dirette a quell'interno il nome viene prima dai contatti
  personali dell'utente, poi dalla rubrica condivisa, poi dal provider, con una sola richiesta
  per chiamata; l'utente può spegnere la scelta. I dati di un utente rimosso si cancellano
  all'avvio e ogni notte; contatti e legame sono nel backup del tenant. Prova end-to-end 16u.
  Limiti: il nome personale si cerca solo quando la destinazione della rotta è un interno (ring
  group, code e IVR usano la rubrica condivisa); il nome segue la chiamata (cellulare, follow-me,
  trasferimenti, segreteria); chi gestisce server, database o backup legge tutto. Dettagli:
  `packaging/README.md`, «Contatti personali».
- **Utenti e ruoli** (Fase 4, pezzo 1): l'amministratore crea, modifica, disattiva e cancella gli
  utenti del tenant e i ruoli personalizzati dal pannello (`/{t}/admin/users`,
  `/{t}/admin/roles`), dalla TUI e dall'API v1, con il modulo nuovo «Utenti e ruoli» (`Users`).
  Nome utente immutabile, email facoltativa, password temporanea scelta o generata (20
  caratteri, mostrata una volta) con il cambio obbligatorio al primo accesso: fino al cambio la
  sessione apre solo la pagina `/{t}/password` (e `POST /api/v1/me/password`), su ogni
  superficie. Regole di concessione: nessuno crea, modifica, assegna o cancella un ruolo con
  livelli sopra i propri, né agisce su un utente con permessi più alti (così il responsabile
  della privacy resta fuori dalla portata dell'amministratore); nessuno disattiva, cancella o
  cambia i ruoli di se stesso; il tenant non resta mai senza un utente attivo con `Users:
  Scrittura` (409 `last_user_manager`); il breakglass non conta per concedere. Disattivazione e
  reimpostazione chiudono le sessioni; la cancellazione toglie anche ruoli, contatti personali e
  legame all'interno. Recupero dalla piattaforma (pagina «Tenant», `/platform/admin/tenants`, e
  `/api/v1/platform/tenants/{slug}/…`): l'amministratore della piattaforma crea utenti, assegna
  qualunque ruolo (anche `privacy-admin`) e reimposta le password, sempre con l'ultimo gestore
  protetto; non legge né modifica i ruoli del tenant e non cancella utenti. Tutto finisce
  nell'audit del tenant (e della piattaforma), mai le password. Prova end-to-end f4a.
- **API v1** (Fase 4, pezzi 1 e 2): `/api/v1` con la sessione del pannello (cookie
  `ygg_session`, `<slug>.<token>`) oppure con il token di un'applicazione
  (`Authorization: Bearer yggt_…`); il tenant viene dalla credenziale, `Yggdrasil-Tenant` è
  facoltativa e verificata. Errore unico `{"error": {"code", "message", "field"}}` con codici
  stabili, collezioni con `limit` (50, massimo 200) e `cursor` opaco, 404 e 405 in JSON.
  Risorse: utenti, ruoli, catalogo dei moduli, `me` e piattaforma (pezzo 1); applicazioni e
  token, credenziale corrente, rubrica condivisa con import ed export CSV, contatti e scelte
  personali (solo sessione), storico chiamate con esportazione, chiamate attive del tenant e
  della piattaforma (pezzo 2). Le vecchie REST di rubrica, personali, storico e chiamate attive
  non esistono più, salvo cinque rotte interne del pannello. Descrizione OpenAPI 3.1 pubblica in
  `/api/v1/openapi.json`. Dettagli ed esempi `curl`: «API v1 e applicazioni», sotto.
- **Applicazioni e token** (Fase 4, pezzo 2): ogni programma che parla con il centralino è
  un'applicazione del tenant (pannello `/{t}/admin/applications`, TUI e API v1), con il modulo
  nuovo «Applicazioni» (`Applications`), permessi propri per modulo, attiva o sospesa, e fino a
  5 token attivi con etichetta e scadenza facoltativa, mostrati una volta sola (nel DB solo lo
  SHA-256 del segreto). Nessuna scalata: un'applicazione non riceve mai più dei livelli di chi la
  crea, e mai `Users` né `Applications`. Limite di frequenza per token (429), token sbagliati
  contati dal rilevamento delle intrusioni fino al blocco dell'IP, audit di ogni scrittura con
  attore `applicazione:<id>`; nelle chiamate attive i numeri esterni sono mascherati senza
  `PersonalData: Lettura`, come nello storico. Prova end-to-end f4b (187 verifiche).
- **Eventi in tempo reale** (Fase 4, pezzo 3): `GET /api/v1/events` in WebSocket manda in
  diretta il ciclo di vita delle chiamate (`call.started`, `ringing`, `answered`, `held`,
  `resumed`, `transferred`, `ended`, con gli stessi campi e mascheramenti dello storico) e lo
  stato degli interni (`extension.state`: registrato, libero, squilla, occupato), solo del
  tenant della credenziale e solo per i tipi permessi. Credenziale con il Bearer, con la
  sessione del pannello (controllo dell'origine) o con un primo messaggio `auth` per il
  browser; sottoscrizione per tipo, istantanea iniziale, ripresa dopo una disconnessione breve,
  heartbeat, chiusura immediata alla revoca del token o alla sospensione dell'applicazione.
  Catalogo leggibile in `GET /api/v1/events/types`. Prova end-to-end f4c (117 verifiche). Dettagli ed esempi in
  Python e JavaScript: «Eventi in tempo reale (WebSocket)», sotto.
- **Chiamate degli interni in Stasis** (Fase 4, pezzo 4, ADR-0005): ogni `Dial()` del dialplan
  di un tenant eseguito da un canale vero passa dall'applicazione Stasis `yggdrasil-calls` del
  server, che crea il bridge della chiamata (`ygg-call-…`) e chiama i destinatari con una gamba
  `Local`; il dialplan decide ancora chi chiamare, con quali opzioni e cosa fare dopo. È la base
  dei comandi sulle chiamate (pezzo 5) e della Web CTI (pezzo 11).
  Telefoni e chiamanti non vedono differenze (squilli, 183 e audio prima della risposta, BLF,
  CallerID, registrazioni, codici di risposta), e storico ed eventi `call.*` sono gli stessi.
  Con il server fermo o non connesso le chiamate passano dal `Dial()` classico di prima, entro
  3 s. Code fuori. Nessuna impostazione, pagina o rotta nuova. Prova end-to-end f4d. Dettagli e
  limiti: «Flusso di una chiamata», sotto.
- **Comandi sulle chiamate** (Fase 4, pezzo 5, ADR-0006): dalla v1 un'applicazione con il
  permesso nuovo `CallControl` («Controllo delle chiamate») fa click-to-call (squilla prima
  l'interno, poi parte la chiamata al numero con la classe, il CallerID in uscita e le regole
  delle rotte dell'interno), riaggancia (anche mentre squilla), mette in attesa e riprende,
  trasferisce alla cieca o con consultazione (completamento e annullamento), su ogni chiamata
  nel bridge del server, fatta dal telefono o dal click-to-call. I comandi agiscono solo sui
  canali del bridge del server, mai sui telefoni; compaiono negli eventi `call.*` del pezzo 3
  (nessun tipo nuovo) e nello storico (passi `click_to_call` e `transfer`), con audit senza
  numeri. Prova end-to-end f4e. Dettagli e limiti: «Comandi sulle chiamate», sotto.
- **Presenza e non disturbare** (Fase 4, pezzo 6): un solo non disturbare per interno, quello
  del centralino (chiave in AstDB, copia in MongoDB), che si accende dal telefono (`*76`
  inverte, `*78` attiva, `*79` disattiva, tasto «Non disturbare» con la spia), dal pannello,
  dalla TUI e dalla v1 (`/api/v1/presence…`, permesso nuovo `Presence`). In non disturbare
  nessun telefono, postazione o cellulare dell'interno squilla: la chiamata diretta va
  all'uscita di «nessuna risposta» (passo finale del follow-me, casella, occupato); ring group,
  follow-me di altri, segretarie e code saltano l'interno. Il provisioning spegne il non
  disturbare locale dei telefoni dove il produttore lo permette. Stato manuale informativo
  (disponibile, assente, in riunione, in pausa, fuori ufficio), evento nuovo `presence.changed`
  ed `extension.state` con `dnd` e `desk` (la postazione occupata conta per l'interno). Prova
  end-to-end f4f. Dettagli e limiti: «Presenza e non disturbare», sotto.
- **Configurazione del tenant nella v1** (Fase 4, pezzo 7a): interni e postazioni, trunk, rotte
  in uscita e in entrata, classi di servizio, orari e impostazioni del tenant (SMTP e modello
  dell'email compresi) in 66 rotte JSON con OpenAPI, sessione o token di un'applicazione, `PATCH`
  sui soli campi presenti validati prima di scrivere, sotto-risorse `PUT` per liste e oggetti
  annidati, al più una rigenerazione per richiesta e audit di ogni scrittura. La password SIP
  esce solo alla creazione e alla rigenerazione; il legame utente-interno solo con la sessione.
  Le 71 rotte della REST di prima per queste risorse sono tolte; pannello e TUI invariati. Prova
  end-to-end f4g. Dettagli: «Configurazione del tenant (API v1)», sotto.
- **Applicazioni di chiamata e code nella v1** (Fase 4, pezzo 7b): audio, IVR, ring group,
  paging, parcheggio, conferenze, caselle e messaggi vocali, registrazioni e code in 64 rotte
  JSON con OpenAPI, sessione o token di un'applicazione. I file audio si mandano e si scaricano
  come corpo grezzo (niente multipart), i comandi su conferenze e operatori delle code
  rispondono 204, le registrazioni si elencano a cursore e i messaggi vocali si indicano per
  `id`; l'audio dei messaggi vuole anche `PersonalData: Lettura`. Le 60 rotte della REST di
  prima per queste risorse sono tolte; sei rotte che il browser del pannello apre restano
  rotte interne; pannello e TUI invariati. Con il 7b la REST di configurazione del tenant è
  chiusa. Prova end-to-end f4h. Dettagli: «Applicazioni di chiamata e code (API v1)», sotto.
- **Sicurezza, backup, SIP TLS e documentazione nella v1** (Fase 4, pezzo 8b): reti, accesso,
  blocchi, eventi del rilevamento, regole e controllo della sicurezza, backup e ripristino e SIP
  TLS in 26 rotte JSON sotto `/api/v1/platform` (solo la sessione della piattaforma, ora anche
  nel «web della piattaforma» del firewall), con OpenAPI e audit; `PATCH` al posto dei `PUT` che
  sostituivano, reti con il CIDR codificato `%2F` nel percorso, cursore degli eventi sul `seq`,
  download dei backup in streaming, codici nuovi `operation_failed` e `restart_required`. Pagina
  interattiva `/api/v1/docs` con Scalar self-hosted (MIT, nessuna richiesta fuori origine, prove
  senza cookie). Le 20 rotte della REST di prima sono tolte e il router vecchio è cancellato:
  la REST non c'è più. Il pannello e la TUI non cambiano, salvo il link alla documentazione.
  Prova end-to-end f4j. Dettagli: «Sicurezza, backup e SIP TLS (API v1)» e «Documentazione
  dell'API», sotto.
- **Webhook** (Fase 4, pezzo 9): ogni applicazione può avere fino a 5 webhook (50 per tenant) che
  ricevono gli eventi del WebSocket con una `POST` firmata (HMAC-SHA256, formato Standard
  Webhooks, segreto `whsec_…` mostrato una sola volta e ruotabile con 24 ore di segreto
  precedente), in 10 rotte JSON per il tenant e 2 per la piattaforma con OpenAPI e audit, pannello e
  TUI. Almeno una volta e senza ordine, otto tentativi in circa 20 h 36 min, sospensione dopo 10
  consegne fallite di fila, prova con `webhook.ping`, registro di 7 giorni con nuovo tentativo a
  mano e corpo nascosto a chi non ha `PersonalData`. Solo HTTPS verso indirizzi pubblici: le reti
  interne le apre la piattaforma per tenant, nessun proxy, nessun redirect, controllo a ogni
  connessione contro SSRF e *DNS rebinding*. Prova end-to-end f4k. Dettagli, verifica della firma
  in Python e limiti: «Webhook», sotto.
- **Token personali** (Fase 4, pezzo 10): ogni persona con il permesso `PersonalTokens` crea
  token `yggp_…` per sé, con scadenza obbligatoria entro 366 giorni, per «tutti i miei
  permessi» o per un sottoinsieme (sempre entro i permessi di quel momento, mai il breakglass,
  mai `Users`, `Applications` e `PersonalTokens`) e con l'accesso ai propri dati a scelta; il
  valore si vede una volta sola. Il token agisce come l'utente sulla v1 e sul WebSocket, e i
  comandi sulle chiamate e la presenza valgono solo sul suo interno. Disattivare l'utente li
  sospende, reimpostare la password li revoca, cancellarlo li cancella; l'amministratore li vede
  e li revoca con `Users`. 7 rotte JSON con OpenAPI e audit, pannello («I miei token», «Token
  personali») e TUI; modulo RBAC nuovo (seed 13), migrazione 6 dell'utente. Prova end-to-end f4l.
  Dettagli e limiti: «Token personali», sotto.
- **Web CTI** (Fase 4, pezzo 11): pagina «Il mio telefono» (`/{tenant}/admin/me/phone`) per chi ha
  il permesso `WebCti: Scrittura` e un interno collegato al proprio utente. Mostra lo stato del
  proprio interno, la presenza e il non disturbare, le chiamate in corso con riaggancio, attesa,
  ripresa e trasferimento, la chiamata con un clic, i contatti, lo storico personale e la
  segreteria con ascolto, tutto **solo sul proprio interno** e in tempo reale. Nessuna rotta v1
  nuova; modulo RBAC nuovo (seed 14). Prova end-to-end f4m. Dettagli e limiti: «Web CTI», sotto.
- **Rubrica sui telefoni** (Fase 3, pezzo 8): i telefoni scaricano interni, rubrica condivisa
  e contatti personali dallo stesso server di provisioning, con lo stesso token e lo stesso MAC
  della configurazione, nei formati Yealink (un URL per elenco), Snom (tbook e minibrowser con
  ricerca e pagine), Grandstream, Fanvil, Poly e in un JSON generico per tutti; gli URL entrano
  da soli nei file generati (Fanvil a mano), con un tasto «Rubrica» e le variabili `directory`
  nei template. Spenta di default; limite di voci, numeri già pronti da comporre con il prefisso
  per l'esterno, `ETag` e 304, ultimo scaricamento registrato sul telefono. I contatti personali
  arrivano solo con il consenso dell'utente («Mostra i miei contatti sul telefono»), solo in
  HTTPS, solo al telefono del suo interno e mai alle postazioni condivise; l'utente vede da quale
  IP sono stati scaricati l'ultima volta. Prova end-to-end 16v. Limiti: nessun telefono fisico
  (le parti **[ASSUNZIONE]** dei formati vanno confermate su hardware); chi ha token e MAC di un
  telefono legge quello che legge il telefono. URL, schema e dettagli sotto e in
  `packaging/README.md`, «Rubrica sui telefoni».
- **Provisioning dei telefoni** (Fase 3): inventario per tenant e configurazione
  scaricata in HTTPS da un URL con token per 47 modelli di Yealink (anche le basi DECT W60B,
  W70B, W80B), Snom, Grandstream, Fanvil, Poly e Gigaset (basi DECT N610, N670, N870); più
  linee per telefono, tasti programmabili (linea, BLF, parcheggio, chiamata rapida, codici di
  servizio) con modelli dei tasti per tenant e BLF sugli hint di Asterisk; fuso, lingua,
  formato dell'ora e suoneria ereditati dal tenant o propri del telefono; **file
  personalizzati** per modello (template minijinja in una sandbox, «Aggiunte» al file generato
  o «File intero», con anteprima mascherata e ripiego sul file generato) e **firmware** da una
  libreria della piattaforma, con un predefinito per modello e la scelta di ogni tenant
  (Yealink, Snom, Grandstream, Poly e Gigaset; Fanvil si aggiorna dalla pagina web del
  telefono). Variabili, limiti, caricamento con `curl` e reverse proxy: `packaging/README.md`,
  «File personalizzati e firmware».
- **Registro chiamate (CDR)**: ricerca per numero, date, direzione ed esito; percorso di ogni
  chiamata passo per passo, come linea del tempo con diagramma di Gantt o come tabella;
  conservazione configurabile per tenant; numeri e nomi esterni censurati per chi non ha il
  permesso sui dati personali.
- **Pannello web**: Leptos (SSR + idratazione) con i componenti del registro
  [rust-ui](https://leptos.rust-ui.com), tema chiaro e scuro, servito dal binario stesso.
- **TUI di amministrazione** (`yggdrasil tui`, ratatui): le stesse pagine del pannello web via
  terminale/SSH, più i log in tempo reale e l'avvio e l'arresto di Asterisk e del servizio;
  funziona anche quando il pannello web non è raggiungibile.
- **Installazione**: un solo `install.sh` portabile, binario statico, servizio systemd oppure
  OpenRC; artefatti firmati. Provato su una matrice di distribuzioni (fra cui Debian 12 e
  Alpine 3.22).

Le fasi successive (API e CTI, instradamento dinamico, AI agents, contact center, …) sono
descritte in `docs/roadmap.md` e `docs/feature-catalog.md`.

## API v1 e applicazioni

Base `https://pbx.example/api/v1`; descrizione completa in `/api/v1/openapi.json` (OpenAPI 3.1,
pubblica). Due credenziali:

- **sessione del pannello**: il cookie `ygg_session` del login (`<slug>.<token>`); è l'unica
  accettata da `/api/v1/me…`, da utenti e ruoli e dalle rotte `/api/v1/platform/…` (sessione
  della piattaforma);
- **token di un'applicazione**: `Authorization: Bearer yggt_<slug>_<id>_<segreto>`. Il prefisso
  `yggt_<slug>_<id>` è pubblico (compare negli elenchi), il segreto (43 caratteri) si vede solo
  nella risposta di creazione. Un token non si legge mai dalla query string.
- **token personale** (pezzo 10): `Authorization: Bearer yggp_<slug>_<id>_<segreto>`, stessa forma
  e stesse regole, ma è la chiave di una persona: agisce come l'utente e solo entro i suoi
  permessi. Accettato dalle rotte di risorse e di `me`, mai da quelle della sola sessione
  («Token personali», sotto).

### Applicazioni e token

L'amministratore (`Applications: Scrittura` dai propri ruoli, non dal breakglass) crea
l'applicazione dal pannello («Utenti e ruoli» → «Applicazioni»), dalla TUI o dalla v1, con una
voce `{module, level}` per ogni modulo concesso; `Users` e `Applications` non si concedono mai
(422 `validation` su `grants`), e nessun livello può superare quelli di chi crea (403
`forbidden`). Chi non ha i livelli di un'applicazione non la modifica, non la sospende, non la
cancella e non ne crea né revoca token. I permessi valgono da soli (non seguono chi l'ha creata)
e si rileggono a ogni richiesta: modifiche, sospensioni e revoche valgono dalla richiesta dopo.
Massimo 100 applicazioni per tenant e 5 token attivi per applicazione (409 `limit_reached`).

```sh
# Crea l'applicazione (con la sessione dell'amministratore)
curl -b 'ygg_session=acme.…' -H 'Content-Type: application/json' \
  -d '{"name":"Gestionale","grants":[{"module":"Contacts","level":"Scrittura"},
       {"module":"Cdr","level":"Lettura"},{"module":"ActiveCalls","level":"Elenco"}]}' \
  https://pbx.example/api/v1/applications
# Crea un token: "value" compare solo in questa risposta
curl -b 'ygg_session=acme.…' -H 'Content-Type: application/json' \
  -d '{"label":"server di produzione","expires_at":"2027-12-31T00:00:00Z"}' \
  https://pbx.example/api/v1/applications/<id>/tokens
# Revoca un token: 204, il token resta nell'elenco come "revoked"
curl -b 'ygg_session=acme.…' -X DELETE \
  https://pbx.example/api/v1/applications/<id>/tokens/<token_id>
```

**Rotazione:** si crea il token nuovo, si aggiorna l'integrazione, si revoca il vecchio; i due
funzionano insieme finché il vecchio non è revocato. Il dettaglio dell'applicazione mostra per
ogni token prefisso, stato (`active`, `expired`, `revoked`), scadenza e ultimo uso (aggiornato al
più una volta al minuto). La cancellazione dell'applicazione cancella tutti i suoi token.

**Verificare un token:** `GET /api/v1/credential` risponde a ogni credenziale del tenant con
`kind` (`session` o `application`), applicazione e token (id, prefisso, scadenza) e i permessi
effettivi:

```sh
curl -H @intestazioni https://pbx.example/api/v1/credential
# "intestazioni" contiene la riga: Authorization: Bearer yggt_acme_…
```

Meglio passare il token con `-H @file` (file `0600`) che sulla riga di comando, dove finisce
nella cronologia e nell'elenco dei processi.

### Errori dell'ingresso, limiti e blocco

| Caso | Risposta |
|---|---|
| nessuna credenziale; Bearer malformato, sconosciuto, con segreto sbagliato o di un tenant inesistente o sospeso; applicazione cancellata | 401 `unauthenticated` |
| token scaduto | 401 `token_expired` |
| token revocato | 401 `token_revoked` |
| applicazione sospesa | 401 `application_disabled` |
| `Authorization` con uno schema diverso da `Bearer` | 401 `unauthenticated` |
| Bearer su `/api/v1/me…` | 403 `user_required` |
| Bearer su utenti, ruoli o applicazioni | 403 `forbidden` (moduli mai concessi) |
| Bearer sulle rotte della piattaforma o sulle rotte interne del pannello | 401 |
| `Yggdrasil-Tenant` diverso dal tenant del token | 403 `tenant_mismatch` |
| oltre la frequenza | 429 `rate_limited` con `Retry-After` (secondi, ≥ 1) |
| `cursor` illeggibile | 400 `validation` su `cursor` |

Ogni 401 ha `WWW-Authenticate: Bearer`. I tre codici specifici (`token_expired`,
`token_revoked`, `application_disabled`) escono solo se il segreto è giusto: chi indovina vede
sempre `unauthenticated`. Se c'è un `Authorization` vale solo lui: un token sbagliato dà 401
anche con un cookie valido.

Il token personale (`yggp_…`) segue la stessa tabella, con i codici in più `user_disabled` e
`token_not_allowed` (401) e `session_required`, `extension_required` e `password_change_required`
(403): «Token personali», sotto. Anche i suoi rifiuti dopo il segreto non contano per il blocco
dell'IP e consumano il secchiello del token (chiave `personal:<id>`).

**Frequenza:** per ogni token un secchiello da 60 richieste che si riempie di 10 al secondo
(600 al minuto a regime), in memoria (si azzera al riavvio). Vale per ogni token riconosciuto
dal segreto, anche se poi rifiutato; un client che riceve 429 aspetta `Retry-After` secondi. La
sessione del pannello non ha questo limite.

**Token sbagliati:** ogni 401 `unauthenticated` dovuto a un Bearer (malformato, sconosciuto,
segreto sbagliato, tenant inesistente) conta come un login web fallito per la regola `web_login`
del rilevamento delle intrusioni: stessa soglia, stessa finestra, stesso blocco `web`
dell'IP, con sorgente «API» fra gli eventi della pagina «Sicurezza» della piattaforma. Non
contano un token scaduto, revocato o di un'applicazione sospesa (un'integrazione dimenticata non
fa bloccare l'ufficio), un `Authorization` di schema diverso da `Bearer`, i 429 e le reti
fidate. L'IP si sblocca come ogni altro blocco, dalla pagina «Sicurezza» della piattaforma.

### Risorse

| Risorsa | Rotte | Permesso |
|---|---|---|
| Rubrica condivisa | `GET/POST /contacts`, `GET/PATCH/DELETE /contacts/{id}`, `POST /contacts/bulk-delete`, `GET /contacts/lookup?number=`, `GET /contacts/export`, `POST /contacts/import?mode=&dry_run=` (corpo `text/csv`, ≤ 5 MiB), `GET/PUT /contacts/settings` | `Contacts` |
| Contatti e scelte personali | `GET/POST /me/contacts`, `GET/PATCH/DELETE /me/contacts/{id}`, `POST /me/contacts/bulk-delete`, `POST /me/contacts/delete-all`, `GET /me/contacts/lookup`, `GET /me/contacts/export`, `POST /me/contacts/import` (≤ 1 MiB), `GET/PATCH /me/settings` | solo sessione |
| Storico chiamate | `GET /cdr?number=&from=&to=&direction=&outcome=`, `GET /cdr/{id}` (con `steps`), `GET /cdr/export` (CSV, ≤ 100.000 righe) | `Cdr: Lettura` |
| Chiamate attive | `GET /calls/active`; `GET /platform/calls/active` (tutti i tenant) | `ActiveCalls: Elenco`; sessione della piattaforma |
| Comandi sulle chiamate | `POST /calls`, `GET /calls`, `GET/DELETE /calls/{id}`, `POST /calls/{id}/hold`, `POST /calls/{id}/resume`, `POST /calls/{id}/transfer`, `POST /calls/{id}/transfer/complete`, `POST /calls/{id}/transfer/cancel` | `CallControl` («Comandi sulle chiamate», sotto) |
| Presenza e non disturbare | `GET /presence?dnd=&status=`, `GET/PATCH /presence/{extension}` | `Presence` («Presenza e non disturbare», sotto) |
| Configurazione del tenant | `/extensions…`, `/hot-desks…`, `/trunks…`, `/outbound-routes…`, `/inbound-routes…`, `/classes-of-service…`, `/schedules…`, `/settings…` (66 rotte) | `Extensions`, `Trunks`, `Routes`, `Cdr` («Configurazione del tenant (API v1)», sotto) |
| Applicazioni di chiamata e code | `/sounds…`, `/ivrs…`, `/ring-groups…`, `/page-groups…`, `/parking-lots…`, `/conference-rooms…`, `/voicemail-boxes…`, `/extensions/{number}/voicemail`, `/recordings…`, `/settings/recordings…`, `/queues…` (64 rotte) | `Sounds`, `Ivr`, `RingGroups`, `Paging`, `Parking`, `Conferences`, `Voicemail`, `Extensions`, `CallRecordings`, `PersonalData`, `Queues` («Applicazioni di chiamata e code (API v1)», sotto) |
| Applicazioni | `GET/POST /applications`, `GET/PATCH/DELETE /applications/{id}`, `POST /applications/{id}/tokens`, `DELETE /applications/{id}/tokens/{token_id}` | `Applications` (solo sessione) |
| Credenziale | `GET /credential` | qualunque credenziale del tenant |
| Eventi in tempo reale | `GET /events` (WebSocket), `GET /events/types` | qualunque credenziale del tenant; i permessi valgono per tipo di evento («Eventi in tempo reale», sotto) |

Lo storico usa istanti RFC 3339 (`from` compreso, `to` escluso) e va dal più recente; un import
con errori non applica nulla e risponde 422 `import_rejected` con le righe in `error.rows`.
Senza `PersonalData: Lettura` i numeri esterni (7 o più cifre) escono mascherati nello storico,
nel suo CSV e nelle chiamate attive. Esempi con un token (`-H @intestazioni` come sopra):

```sh
# Un contatto nuovo
curl -H @intestazioni -H 'Content-Type: application/json' \
  -d '{"first_name":"Mario","last_name":"Rossi","numbers":[{"type":"cellulare","number":"3331234567"}]}' \
  https://pbx.example/api/v1/contacts
# Ricerca nella rubrica, 50 per pagina; la pagina dopo con ?cursor=<next_cursor>
curl -H @intestazioni 'https://pbx.example/api/v1/contacts?q=rossi&limit=50'
# Import di prova di un CSV (nessuna scrittura), poi export
curl -H @intestazioni -H 'Content-Type: text/csv' --data-binary @rubrica.csv \
  'https://pbx.example/api/v1/contacts/import?mode=aggiungi&dry_run=true'
curl -H @intestazioni -o rubrica.csv https://pbx.example/api/v1/contacts/export
# Storico di un giorno (ora italiana d'inverno) e sua esportazione
curl -H @intestazioni \
  'https://pbx.example/api/v1/cdr?from=2026-12-08T23:00:00Z&to=2026-12-09T23:00:00Z&direction=inbound'
curl -H @intestazioni -o storico.csv \
  'https://pbx.example/api/v1/cdr/export?from=2026-12-08T23:00:00Z&to=2026-12-09T23:00:00Z'
# Chiamate attive: {"available": true, "items": [...], "next_cursor": null}
curl -H @intestazioni https://pbx.example/api/v1/calls/active
```

### Eventi in tempo reale (WebSocket)

`GET /api/v1/events` con `Upgrade: websocket` (`wss://pbx.example/api/v1/events`) manda in
diretta gli eventi delle chiamate e lo stato degli interni del tenant della credenziale. Nasce
dagli eventi ARI che il server riceve già: gli eventi delle chiamate hanno gli stessi campi e
mascheramenti dello storico. Non c'è niente da configurare: la sottoscrizione la fa il client.
Lo stesso modello di eventi lo usano i webhook (sotto); la Web CTI (pezzo 11) usa un WebSocket suo di avvisi senza dati («Web CTI», sotto).

**La credenziale**, in uno di tre modi:

1. **Bearer nell'intestazione** (`Authorization: Bearer yggt_…`), per i programmi. L'ingresso
   è quello della v1: i 401, 403 `tenant_mismatch` e 429 della tabella sopra arrivano come
   risposta HTTP all'apertura, e l'apertura consuma un gettone del secchiello del token.
2. **Sessione del pannello** (cookie `ygg_session`), per una pagina servita dallo stesso
   centralino. In più c'è il controllo dell'origine anche sul `GET`: un'apertura da un altro
   sito riceve 403 `forbidden`, contro il *cross-site WebSocket hijacking*.
3. **Primo messaggio**, per il browser senza sessione (non può mandare intestazioni):
   l'apertura riesce senza credenziale, e il primo messaggio deve essere
   `{"type": "auth", "token": "yggt_…"}` entro 10 secondi. Se il token è valido la risposta è
   `{"type": "authenticated", "credential": {…}}`, con la forma di `GET /api/v1/credential`.
   Altrimenti la connessione si chiude con 4401 e lo stesso codice del 401 HTTP; un token
   sbagliato conta per il rilevamento delle intrusioni come un 401. Senza messaggi in tempo la
   chiusura è 4408 `auth_timeout`; un altro messaggio prima di `auth` dà 4401.

Se c'è un'intestazione `Authorization` vale solo lei. Un token nella query string (`?token=`,
`?access_token=`) non si legge mai: la connessione resta senza credenziale. Le connessioni in
attesa del primo messaggio sono al più 256 in tutto il server: oltre, l'apertura riceve 503
`unavailable`. Ogni credenziale (token, o utente della sessione) apre al più 10 connessioni, e
ogni tenant al più 200: oltre, l'apertura riceve 429 `too_many_connections` (nel modo 3, chiusura
4429 dopo `auth`).

**Catalogo e permessi.** `GET /api/v1/events/types` risponde a ogni credenziale del tenant con
`{"items": [{"type", "description", "module", "level", "allowed"}]}`: `allowed` dice che cosa
può sottoscrivere la credenziale che chiama. Ogni tipo chiede il modulo che protegge già lo
stesso dato; `presence.changed` (pezzo 6) chiede il modulo `Presence`.

| Tipo | Quando | Permesso |
|---|---|---|
| `call.started` | prima apparizione di una chiamata, anche senza squilli (IVR, coda, voicemail) | `ActiveCalls: Elenco` |
| `call.ringing` | inizia uno squillo; `data.step` dice chi squilla | `ActiveCalls: Elenco` |
| `call.answered` | la chiamata è risposta per la prima volta | `ActiveCalls: Elenco` |
| `call.held`, `call.resumed` | un canale va in attesa o ne torna; `data.party` dice chi | `ActiveCalls: Elenco` |
| `call.transferred` | trasferimento dal telefono; `data.step`, e `data.transfer` = `blind` o `attended` | `ActiveCalls: Elenco` |
| `call.ended` | la chiamata si chiude, anche interrotta: `data.call` è il record dello storico | `ActiveCalls: Elenco` |
| `extension.state` | cambia registrazione, attività, non disturbare o postazione occupata di un interno | `Extensions: Elenco` |
| `presence.changed` | cambia il non disturbare o lo stato manuale di un interno | `Presence: Elenco` |

Ogni evento è una busta `{"id", "type", "at", "tenant", "data"}`. `id` è opaco e crescente,
`at` è un istante RFC 3339 in UTC, `tenant` è lo slug. Gli eventi `call.*` hanno in `data.call`
la chiamata come la vede lo storico in quell'istante: `id` (è l'`id` di `GET /api/v1/cdr/{id}` a
chiamata finita), `direction`, `started_at`, `answered_at`, `caller`, `callee`, `answered_by`.
Gli altri campi del record (`ended_at`, `total_ms`, `talk_ms`, `outcome`, `incomplete`) si
riempiono solo in `call.ended`. Il percorso completo (`steps`) si legge dallo storico a chiamata
finita. Dal pezzo 11 `data.call` ha anche `transferred_out` (gli interni che hanno lasciato la
chiamata trasferendola, con un trasferimento riuscito) e `transferred_in` (gli interni che l'hanno
ricevuta per un trasferimento riuscito e non l'hanno ceduta a loro volta): `caller`, `callee` e
`answered_by` restano quelli dello storico, e chi è in `transferred_out` non è più una parte
della chiamata in corso. Senza `PersonalData: Lettura` i numeri esterni escono mascherati, come
nello storico.
`extension.state` ha in `data` `extension`, `name`, `registered`, `devices` (`{phone, browser}`: quali
dispositivi sono online; `registered` è `phone || browser`, vero anche con il solo telefono nel browser,
pezzo 12a), `status` (`offline`, `idle`,
`ringing`, `busy`) e `ringing`; `ringing` vale anche con `busy` (una seconda chiamata che
squilla). Dal pezzo 6 ha anche `dnd` (il non disturbare: non cambia `status`, un interno in non
disturbare e libero è `idle` con `dnd: true`) e `desk` (la postazione che l'interno occupa,
`null` senza): finché l'interno occupa una postazione, registrazione e attività contano anche il
telefono della postazione. Le postazioni non hanno un `extension.state` proprio.
`presence.changed` ha in `data` `extension`, `name`, `dnd`, `status` (stato manuale), `changed`
(`["dnd"]` o `["status"]`) e `source` (`phone`, `api`, `panel`, `tui`, `sync`). Dentro la v1 si
aggiungono solo campi nuovi.

**Messaggi del client** (testo JSON, al più 4 KiB l'uno e 20 in 10 secondi, ping del protocollo
compresi):

| Messaggio | Effetto |
|---|---|
| `{"type": "auth", "token": "…"}` | credenziale, modo 3 |
| `{"type": "subscribe", "events": ["call.*", "extension.state"], "resume_after": "…"}` | aggiunge i tipi alla sottoscrizione; `resume_after` è facoltativo |
| `{"type": "unsubscribe", "events": ["extension.state"]}` | toglie i tipi |
| `{"type": "ping"}` | il server risponde `{"type": "pong"}`; serve ai browser, che non mandano i ping del protocollo |

Un nome è un tipo esatto, una famiglia (`call.*`, `extension.*`, `presence.*`) oppure `*`, cioè tutti i tipi
che la credenziale ha il permesso di ricevere. Un nome che non esiste chiude con 4400
`invalid_message`.

**Messaggi del server:**

| Messaggio | Quando |
|---|---|
| `{"type": "authenticated", "credential": {…}}` | dopo un `auth` riuscito |
| `{"type": "subscribed", "events": [...], "denied": [{"type": "…", "code": "forbidden"}], "resumed": true\|false}` | dopo ogni `subscribe`; in `denied` i tipi senza permesso |
| `{"type": "snapshot", "available": bool, "calls": [...], "extensions": [...], "presence": [...]}` | dopo un `subscribe` senza ripresa: le chiamate aperte (`data.call`), lo stato degli interni e, solo con `presence.changed` sottoscritto, la presenza di tutti gli interni (la forma di `data` senza `changed` e `source`), solo per i tipi sottoscritti e con la vista dei numeri della connessione; `available` è `false` finché ARI non risponde |
| `{"type": "event", "event": {busta}}` | ogni evento sottoscritto, in ordine di `id` |
| `{"type": "pong"}` | risposta a `ping` |

Un client non riceve mai un evento di un tipo che non ha sottoscritto, né prima di `subscribed`.

**Ripresa.** Il server tiene per ogni tenant gli ultimi 1000 eventi, al più degli ultimi 120
secondi. Un client che si riconnette manda nel primo `subscribe` `resume_after` con l'`id`
dell'ultimo evento ricevuto. Se l'id è ancora nella finestra, arrivano gli eventi persi e poi
quelli nuovi, senza buchi né doppioni, e `resumed` è `true`. Sottoscrizione, permessi e vista dei
numeri sono quelli di adesso. Se l'id non c'è più (troppo vecchio, server riavviato, id di un
altro tenant), `resumed` è `false` e arriva l'istantanea: il client riparte da lì. Su un
`subscribe` dopo il primo della connessione `resume_after` non vale, e la risposta è come senza
ripresa.

**Heartbeat.** Il server manda un ping del protocollo ogni 30 secondi. Se dal client non arriva
nessun frame per 75 secondi (pong compreso), chiude con 4408 `heartbeat_timeout`.

**Credenziale che cambia.** Il server rilegge la credenziale ogni 30 secondi: permessi e vista
dei numeri si aggiornano, e i tipi non più permessi smettono di arrivare senza messaggi. Su
revoca del token, sospensione, cancellazione o modifica dei permessi dell'applicazione la
rilettura è immediata. Una credenziale non più valida chiude con 4401 e il codice
(`token_revoked`, `token_expired`, `application_disabled`, `unauthenticated`); un token che
scade chiude all'istante di `expires_at`. Una sessione chiusa o scaduta chiude alla rilettura
successiva, entro 30 secondi.

**Client lento.** Ogni connessione legge da una coda di 4096 eventi. Un client rimasto indietro
oltre la coda viene chiuso con 4410 `lagged` e può riprendere con `resume_after`. Se una
scrittura verso il client non riesce entro 10 secondi, il server abbandona la connessione senza
chiusura. Il server non accumula mai eventi per un client fermo.

| Codice | Motivi |
|---|---|
| 1001 | `shutting_down` (spegnimento del server) |
| 1009 | messaggio più grande di 4 KiB |
| 1011 | `internal` |
| 4400 | `invalid_message` |
| 4401 | `unauthenticated`, `token_expired`, `token_revoked`, `application_disabled` |
| 4408 | `auth_timeout`, `heartbeat_timeout` |
| 4410 | `lagged` |
| 4429 | `rate_limited`, `too_many_connections` |

Il motivo della chiusura è sempre e solo il codice in inglese: mai token, numeri o nomi.

**Limiti noti:**

- Due chiamate escono dall'istantanea senza `call.ended`: la consultazione assorbita da un
  trasferimento assistito, e una chiamata il cui `call.ended` non si risolve entro 2 secondi.
  Il client si riallinea con l'istantanea alla riconnessione o al `subscribe` successivo.
- La coda di 4096 eventi (`broadcast`) è una sola per tutti i tenant. Un tenant molto rumoroso
  può quindi far chiudere con 4410 `lagged` i client lenti degli altri tenant.
- `*` vale per i tipi permessi al momento del `subscribe`. Un tipo che diventa permesso dopo
  non entra da solo: va sottoscritto di nuovo.
- Il server rilegge l'elenco degli interni ogni 60 secondi. Un tenant appena creato diventa
  visibile agli eventi `extension.state` entro 60 secondi. Un interno nuovo di un tenant già
  noto entra al primo evento del suo endpoint, o alla rilettura: fino ad allora manca
  dall'istantanea.
- L'attesa arriva quando Asterisk pubblica `ChannelHold`/`ChannelUnhold`: un telefono che mette
  in attesa con un re-INVITE `sendonly` o `inactive`. L'attesa fatta dal server arriva con i
  pezzi 4 e 5.

Esempio in Python, con il token nell'intestazione (pacchetto `websockets` 14 o successivo, che
risponde da solo ai ping del server):

```python
import asyncio, json, os
import websockets

async def main():
    headers = {"Authorization": f"Bearer {os.environ['YGG_TOKEN']}"}
    last_id = None
    # Ogni giro del ciclo è una riconnessione, che riprende da last_id.
    async for ws in websockets.connect("wss://pbx.example/api/v1/events",
                                       additional_headers=headers):
        sub = {"type": "subscribe", "events": ["call.*", "extension.state"]}
        if last_id:
            sub["resume_after"] = last_id
        try:
            await ws.send(json.dumps(sub))
            async for raw in ws:
                msg = json.loads(raw)
                if msg["type"] == "event":
                    last_id = msg["event"]["id"]
                    print(msg["event"]["type"], msg["event"]["data"])
                elif msg["type"] == "snapshot":
                    print("chiamate aperte:", len(msg["calls"]))
        except websockets.ConnectionClosed as e:
            if e.rcvd and e.rcvd.code == 4401:
                raise  # credenziale non più valida: inutile riprovare

asyncio.run(main())
```

Esempio in JavaScript del browser, con il messaggio `auth` (mai il token nell'URL):

```js
const ws = new WebSocket("wss://pbx.example/api/v1/events");
let lastId = null;
ws.onopen = () => ws.send(JSON.stringify({ type: "auth", token: tokenDellApplicazione }));
ws.onmessage = (e) => {
  const msg = JSON.parse(e.data);
  if (msg.type === "authenticated") {
    ws.send(JSON.stringify({ type: "subscribe", events: ["*"],
                             ...(lastId && { resume_after: lastId }) }));
  } else if (msg.type === "event") {
    lastId = msg.event.id;
    console.log(msg.event.type, msg.event.data);
  }
};
setInterval(() => ws.readyState === WebSocket.OPEN && ws.send('{"type":"ping"}'), 25000);
ws.onclose = (e) => console.log("chiusa", e.code, e.reason);
```

Una pagina servita dallo stesso centralino, con la sessione del pannello, salta `auth` e manda
subito `subscribe`.

### Webhook

Un'applicazione può ricevere gli eventi del §«Eventi in tempo reale» anche senza tenere aperto
un WebSocket: il centralino li spedisce con una `POST` all'URL che indichi, firmata. Dal pezzo 9
della Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-webhooks-design.md`, nessuna ADR
nuova) i webhook stanno in 10 rotte JSON sotto `/api/v1/applications/{id}/webhooks` e in 2 della
piattaforma (`/api/v1/platform/webhook-networks`, sotto), con OpenAPI e audit; il pannello (scheda
dell'applicazione e pagina del webhook) e la TUI usano gli stessi servizi. Ogni applicazione ha al
più 5 webhook e ogni tenant 50 (409 `limit_reached`).

**Chi li gestisce.** Le persone con `Applications: Scrittura` (la lettura vuole `Applications:
Lettura`), con la sessione del pannello: un token di applicazione su queste rotte è 403
`forbidden`, perché `Applications` non si concede a un'applicazione. Il webhook non usa i token
dell'applicazione e funziona anche se non ne ha. Gli eventi che riceve seguono i permessi
dell'**applicazione** (gli stessi del WebSocket), non quelli di chi l'ha configurato: i numeri
arrivano in chiaro solo se l'applicazione ha `PersonalData: Lettura`, altrimenti sono
mascherati, come sul WebSocket.

**Creazione.**

```sh
curl -b cookie -X POST -H 'Content-Type: application/json' \
  -d '{"url": "https://crm.example.com/hooks/yggdrasil",
       "description": "CRM", "events": ["call.*", "extension.state"]}' \
  https://pbx.example/api/v1/applications/<id>/webhooks
# 201, intestazione Location, e nel corpo "secret": "whsec_…" (solo qui)
```

- `url`: assoluto, al più 2048 caratteri, `https` (o `http` solo verso una rete interna aperta,
  sotto), senza credenziali (`utente:password@`) né frammento, mai `localhost` né un IP
  letterale vietato. Un nome non si risolve alla scrittura: il controllo vero è quello di ogni
  connessione. L'URL si salva com'è, query compresa (un token nella query dell'URL funziona), ma
  **il percorso compare nell'elenco del pannello**: non metterci segreti se l'elenco lo vedono
  altri. Nei log, nell'audit e nei messaggi d'errore esce solo l'origine (schema, host e porta).
- `events`: da 1 a 20 nomi del WebSocket (un tipo, `<gruppo>.*` o `*`); ognuno deve indicare
  almeno un tipo che i permessi attuali dell'applicazione concedono (422 su `events` altrimenti).
  `effective_events` mostra i tipi che davvero arrivano. Un tipo che il catalogo aggiungerà entra
  da solo in `*` e nella sua famiglia.
- `enabled` (predefinito `true`) e `description` (facoltativa, al più 200 caratteri).

**Il segreto** è `whsec_` seguito dal base64 standard di 32 byte casuali (forma Standard
Webhooks). Lo genera il server ed esce **una sola volta**, nella risposta di creazione (e in
quella della rotazione): non si può leggere di nuovo, solo ruotare. Il pannello e la TUI lo
mostrano una volta, come il valore di un token. È in chiaro nel database (serve a firmare) ed è
nel backup cifrato con `age`; mai nei log, nell'audit né nelle altre risposte.
`POST …/webhooks/{webhook_id}/secret` con `{"keep_previous": true}` (predefinito) cambia il
segreto e tiene valido anche quello di prima per **24 ore**
(`previous_secret_expires_at`): per quel periodo ogni consegna porta due firme e il destinatario
passa al nuovo senza perdere eventi. Con `{"keep_previous": false}` il precedente sparisce subito.

**La richiesta.** `POST` all'URL con `Content-Type: application/json` e per corpo la **busta**
del WebSocket, la stessa stringa (`{id, type, at, tenant, data}`; per i tipi, i campi di `data` e
i mascheramenti, «Eventi in tempo reale»), senza altre trasformazioni. Intestazioni:

| Intestazione | Valore |
|---|---|
| `webhook-id` | id della consegna: lo stesso in ogni tentativo della stessa consegna |
| `webhook-timestamp` | secondi Unix dell'invio **di questo tentativo** |
| `webhook-signature` | `v1,<firma>`; due voci separate da uno spazio durante la rotazione (prima quella del segreto nuovo) |
| `content-type` | `application/json` |
| `user-agent` | `Yggdrasil-Webhooks/<versione>` |
| `yggdrasil-event` | il `type` della busta |
| `yggdrasil-attempt` | numero del tentativo, da 1 |

Nessun'altra intestazione, nessun cookie, nessuna credenziale.

**La firma** è come Standard Webhooks: `base64(HMAC-SHA256(chiave, "<webhook-id>.<webhook-timestamp>.<corpo>"))`,
con la chiave uguale ai 32 byte decodificati del segreto (dopo `whsec_`) e il corpo preso **così
com'è arrivato**, prima di leggerlo come JSON. La firma si ricalcola a ogni tentativo. Per
verificarla: controlla che la marca temporale sia entro **±5 minuti** dall'ora del destinatario,
ricalcola la firma, confrontala **a tempo costante** con ogni voce `v1,…` dell'intestazione e
ricorda i `webhook-id` già visti per scartare i doppioni. Un destinatario completo in Python con
la sola libreria standard:

```python
import base64, hashlib, hmac, json, time
from http.server import BaseHTTPRequestHandler, HTTPServer

SECRETS = ["whsec_..."]          # il segreto; durante la rotazione anche il precedente
SEEN = set()                     # in produzione: un archivio con scadenza

def verify(headers, body: bytes) -> bool:
    msg_id = headers.get("webhook-id", "")
    stamp = headers.get("webhook-timestamp", "")
    try:
        if abs(time.time() - int(stamp)) > 300:       # finestra di ±5 minuti
            return False
    except ValueError:
        return False
    signed = f"{msg_id}.{stamp}.".encode() + body
    candidates = headers.get("webhook-signature", "").split()
    for secret in SECRETS:
        key = base64.b64decode(secret.removeprefix("whsec_"))
        expected = base64.b64encode(hmac.new(key, signed, hashlib.sha256).digest()).decode()
        for entry in candidates:
            version, _, value = entry.partition(",")
            if version == "v1" and hmac.compare_digest(value, expected):   # tempo costante
                return True
    return False

class Hook(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        if not verify(self.headers, body):
            self.send_response(401); self.end_headers(); return
        msg_id = self.headers["webhook-id"]
        if msg_id not in SEEN:                          # deduplicazione su webhook-id
            SEEN.add(msg_id)
            event = json.loads(body)
            print(event["type"], event["id"], event["at"])
        self.send_response(200); self.end_headers()

HTTPServer(("", 8080), Hook).serve_forever()
```

Le librerie di Standard Webhooks (<https://www.standardwebhooks.com>) verificano lo stesso
formato in vari linguaggi; il segreto si passa com'è, con il prefisso `whsec_`.

**Esito e nuovi tentativi.** Una risposta con stato 2xx entro 10 secondi (5 per la connessione)
è una consegna riuscita; il corpo della risposta si legge al più per 4 KiB e si scarta. Qualunque
altro esito (altri stati, 3xx compresi: i redirect **non** si seguono; tempo scaduto; errore di
connessione, DNS o TLS) si ritenta, fino a otto tentativi in tutto, con queste attese (±10% a caso)
dopo il tentativo *n*:

| Dopo il tentativo | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
|---|---|---|---|---|---|---|---|
| Attesa | 10 s | 1 min | 5 min | 30 min | 2 h | 6 h | 12 h |

L'ultimo tentativo cade circa **20 h 36 min** dopo il primo. Con una risposta 429 o 503 che porta
`Retry-After` (secondi interi) l'attesa è il maggiore fra quella della tabella e `Retry-After`,
con un tetto di 1 ora. Un indirizzo vietato (`blocked_address`) o un URL in chiaro verso un
indirizzo non aperto (`insecure_url`) non si ritenta: è configurazione. Un riavvio del servizio non
perde le consegne: i tentativi in volo si rifanno con lo stesso `webhook-id`.

**Almeno una volta, senza ordine.** Ogni evento sottoscritto crea una consegna, salvata prima del
primo tentativo. Può arrivare **più di una volta** e **fuori ordine** (le consegne di un webhook
viaggiano in parallelo, fino a 4 insieme: il nuovo tentativo di un evento vecchio può seguire uno
nuovo). Il destinatario deduplica su `webhook-id` e ordina con `at` e con il numero dopo il
trattino dell'`id` della busta (crescente nel processo). Se un webhook ha già 1000 consegne
in attesa, le nuove si registrano `dropped` senza tentativi (si possono ritentare a mano). Se il
bus interno resta indietro, gli eventi persi non producono consegne.

**Sospensione e riattivazione.** Dopo **10** consegne fallite di fila (le prove non contano) il
webhook si **sospende**: `status: "suspended"`, le consegne in attesa si chiudono
`cancelled` con `webhook_suspended`, l'audit scrive `webhook.suspend` con attore `sistema`. Con
l'attesa della tabella un destinatario morto con traffico continuo si sospende dopo circa 21 ore.
Si riattiva con `PATCH {"enabled": true}` (anche se `enabled` era già vero: toglie la sospensione e
azzera il contatore; nel pannello il pulsante «Riattiva»). `{"enabled": false}` spegne (nessuna
consegna nuova, quelle in attesa si cancellano); un'applicazione sospesa ferma i suoi webhook, che
ripartono con gli eventi nuovi quando la riattivi. Le consegne cancellate o fallite si ritentano a
mano. Non c'è un avviso per email della sospensione (backlog): si vede dallo stato nel pannello,
nella TUI e nella v1.

**Prova.** `POST …/webhooks/{webhook_id}/ping` manda subito, in modo sincrono, un evento
`webhook.ping` (busta con `data: {webhook_id, application_id}`) e risponde 200 con la consegna
dopo il tentativo, riuscito o no. Un tentativo solo, stessa firma, stessa rete, registrata nel
registro (`kind: "ping"`), non conta per la sospensione e si può fare anche con il webhook
spento o sospeso, per verificare prima di riaccendere. Una seconda prova mentre la prima è in
corso è 409 `conflict`. `webhook.ping` non si sottoscrive.

**Registro delle consegne.** `GET …/webhooks/{webhook_id}/deliveries` elenca dal più recente, a
cursore (`limit` 1-200, predefinito 50), con i filtri `status` (`pending`, `delivered`, `failed`,
`dropped`, `cancelled`) e `type`. Ogni voce ha `kind` (`event` o `ping`), `event_id`, `view`
(`full` o `masked`), `attempts_count` e `last_attempt`; il dettaglio (`…/deliveries/{delivery_id}`)
aggiunge i tentativi (data, durata, stato HTTP, codice d'errore: `timeout`, `connect`, `dns`,
`tls`, `redirect`, `http_status`, `blocked_address`, `insecure_url`, `internal`), il motivo della
chiusura e il **corpo** (`payload`), che si vede solo se la consegna è mascherata o se chi legge
ha `PersonalData: Lettura`; altrimenti `payload: null` e `payload_hidden: true`. Mai le
intestazioni, la firma né la risposta del destinatario. Le consegne si tengono **7 giorni**
(indice TTL; si cancellano con il webhook) e **non sono nel backup**: portano il corpo, con i
numeri se la vista è completa. `POST …/deliveries/{delivery_id}/retry` rimette in coda una
consegna `failed`, `dropped` o `cancelled` (202, ripartendo dal primo gradino; anche una prova);
una `pending` o `delivered`, o con il webhook spento o sospeso o l'applicazione sospesa, è 409
`conflict`. Il permesso del tipo e la vista si ricontrollano al tentativo: mai un corpo con i
numeri a chi non può più vederli.

**Reti interne e la regola `http://`.** Per evitare che un webhook faccia chiamare al
centralino i servizi della sua rete (SSRF), di base si chiama solo **HTTPS verso indirizzi
pubblici**. A ogni connessione il risolutore classifica **tutti** gli indirizzi del nome (anche
via `/etc/hosts`): se uno solo non è ammesso la consegna fallisce con `blocked_address`, e la
connessione usa gli indirizzi già controllati (nessun *DNS rebinding*). Gli indirizzi
`127.0.0.0/8`, `169.254.0.0/16`, multicast, `0.0.0.0/8` e i loro equivalenti IPv6 (anche quando
contengono un IPv4, come `::ffff:127.0.0.1`) **non si aprono mai**, nemmeno alla piattaforma. Le
reti private (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`, le reti di
documentazione e `fc00::/7`, fra le altre) si raggiungono solo se la piattaforma le ha aperte per
quel tenant (sotto). `http://` è ammesso solo se **tutti** gli indirizzi sono reti interne aperte
per il tenant: un URL in chiaro verso Internet è rifiutato (422 alla scrittura con un IP
letterale, `insecure_url` alla consegna con un nome). Se un indirizzo non è ammesso né
interno-aperto, vince `blocked_address`. Nessun redirect, **nessun proxy** (`HTTPS_PROXY` e simili
sono ignorati: un proxy farebbe uscire le richieste senza questi controlli), TLS sempre
verificato con l'archivio dei certificati del sistema, senza opzioni per spegnerlo (un
destinatario con una CA privata la installa sul server). Chiudere una rete svuota subito il
pool delle connessioni: nessun riuso di quelle già aperte verso di essa.

**Pannello e TUI.** Nella scheda di un'applicazione la sezione «Webhook» elenca i webhook
(origine e percorso, mai la query), il loro stato («Attivo», «Spento», «Sospeso») e l'ultima
consegna, e apre il dialogo «Nuovo webhook»; la pagina del webhook ha le impostazioni, «Prova»,
«Riattiva», «Ruota il segreto» (con la scelta di tenere il precedente per 24 ore) e il registro
con il dettaglio dei tentativi e «Ritenta». La TUI ha le stesse funzioni nella schermata
«Applicazioni». Il segreto si mostra una sola volta anche lì.

**Audit.** `webhook.create`, `update`, `enable`, `disable`, `delete`, `secret_rotate`, `ping`,
`delivery_retry` e `suspend` (attore `sistema`); il soggetto è `<applicazione>: <id del
webhook> (<origine>)`, mai l'URL intero, il segreto o un corpo. Le letture e le consegne
automatiche non scrivono.

```sh
# elenco, registro e prova (sessione del pannello nel cookie)
curl -b cookie https://pbx.example/api/v1/applications/<id>/webhooks
curl -b cookie 'https://pbx.example/api/v1/applications/<id>/webhooks/<webhook_id>/deliveries?status=failed'
curl -b cookie -X POST https://pbx.example/api/v1/applications/<id>/webhooks/<webhook_id>/ping
# rotazione tenendo il segreto di prima per 24 ore, poi riattivazione di un sospeso
curl -b cookie -X POST -H 'Content-Type: application/json' -d '{"keep_previous": true}' \
  https://pbx.example/api/v1/applications/<id>/webhooks/<webhook_id>/secret
curl -b cookie -X PATCH -H 'Content-Type: application/json' -d '{"enabled": true}' \
  https://pbx.example/api/v1/applications/<id>/webhooks/<webhook_id>
```

Limiti: più istanze del servizio sullo stesso database non sono previste (la coda è in memoria,
un solo processo, come il resto); la gestione dei webhook da parte dell'applicazione stessa, le
intestazioni personalizzate o il certificato client (mTLS) e un proxy in uscita non ci sono
(backlog); chi vede l'elenco dei webhook di un'applicazione vede l'origine e il percorso degli
URL.

### Token personali

Una persona può dare una chiave API **a sé stessa**: il suo CRM, uno script o un client
WebSocket agiscono «come lei», mai oltre i suoi permessi **di quel momento**. Dal pezzo 10 della
Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-personal-tokens-design.md`, nessuna ADR
nuova) i token personali stanno in 7 rotte JSON (4 sotto `/api/v1/me/tokens`, 3 sotto
`/api/v1/personal-tokens` per l'amministratore), con OpenAPI e audit; il pannello («I miei
token» e «Token personali») e la TUI usano gli stessi servizi. Il valore è
`yggp_<slug>_<id>_<segreto>` (il prefisso `yggp_`, al posto di `yggt_` delle applicazioni,
dice a chi trova un segreto in un repository che è la chiave di una **persona**): `yggp_<slug>_<id>`
è pubblico e compare negli elenchi, il segreto (43 caratteri) esce **una sola volta**, nella
risposta di creazione, ed è in database solo come hash.

**Chi li crea.** Il permesso `PersonalTokens` (modulo nuovo, 23 in tutto): conta solo
**`Scrittura`**, propria (dai ruoli assegnati, mai dal breakglass); `Nessuno`, `Elenco` e `Lettura`
valgono «nessun token», per creare e per usare. Il seed lo dà a `tenant-admin` (`Nessuno` a
`privacy-admin`): un utente normale lo ottiene da un ruolo personalizzato. Chi l'ha perso non
crea né usa più token, ma vede e revoca ancora **i propri** senza permessi. I token personali si
creano **solo con la sessione**: un token personale su `POST /api/v1/me/tokens` è 403 `forbidden`.

```sh
# Crea un token (con la sessione dell'utente): "value" compare solo in questa risposta
curl -b 'ygg_session=acme.…' -H 'Content-Type: application/json' \
  -d '{"label":"CRM","expires_at":"2027-03-13T10:00:00Z",
       "grants":[{"module":"CallControl","level":"Scrittura"},{"module":"Contacts","level":"Elenco"}]}' \
  https://pbx.example/api/v1/me/tokens
# 201, intestazione Location, "value": "yggp_acme_…"

# Uso: click-to-call dal proprio interno, senza indicare "extension"
curl -H @intestazioni -H 'Content-Type: application/json' \
  -d '{"to":"0699887756"}' https://pbx.example/api/v1/calls
# "intestazioni" contiene la riga: Authorization: Bearer yggp_acme_…

# Elenco dei propri token e revoca (204; il token resta nell'elenco come "revoked")
curl -b 'ygg_session=acme.…' https://pbx.example/api/v1/me/tokens
curl -b 'ygg_session=acme.…' -X DELETE https://pbx.example/api/v1/me/tokens/<id>
```

Meglio passare il token con `-H @file` (file `0600`) che sulla riga di comando.

**Creazione.** Corpo `{label?, expires_at, grants?, me_access?}`, campi sconosciuti rifiutati.

- `expires_at` è **obbligatoria**, RFC 3339, nel futuro e al più **366 giorni** dopo la richiesta
  (422 `validation` su `expires_at`): la chiave di una persona non vive oltre il suo rapporto col
  tenant senza che qualcuno la rinnovi. Il pannello offre 7, 30, 90, 180 e 365 giorni.
- `label`: 1-60 caratteri dopo il `trim`, facoltativa, non unica. Vuota è 422 su `label`.
- `grants` assente o `null` vuol dire **«tutti i miei permessi»**: il token segue l'utente e vale
  quello che i suoi ruoli danno **a ogni richiesta**. Una lista `[{module, level}, …]` è un
  **sottoinsieme**: un modulo al più una volta, livelli `Elenco`, `Lettura`, `Scrittura`
  (`Nessuno` si accetta e non si salva), ogni voce entro il livello **proprio** alla creazione
  (422 su `grants` con il modulo nel messaggio).
- **Moduli mai concessi:** `Users`, `Applications` e `PersonalTokens` (una voce è 422 su `grants`;
  anche con «tutti i miei permessi» il livello effettivo è `Nessuno`). Utenti, ruoli,
  applicazioni, webhook, legame utente-interno, password e gli stessi token personali si gestiscono
  solo con la sessione: un token personale ci riceve 403 `session_required` (o `forbidden` dove la
  guardia del modulo viene prima), le rotte interne del pannello e della piattaforma 401.
  `GET /api/v1/permissions/modules` dice quali moduli si concedono con `grantable_to_personal_tokens`.
- `me_access` (predefinito `true`): il token entra nei dati dell'utente (`GET /api/v1/me`,
  `/api/v1/me/contacts…`, `/api/v1/me/settings`); con `false`, 403 `forbidden`. Un token con
  `grants: []` e `me_access: false` non servirebbe a niente: 422 su `grants`.
- Ordine dei controlli: permesso proprio (403), corpo (422), limiti (409), scrittura. Al più
  **10** token attivi per utente e **500** per tenant (409 `limit_reached`).
- Nessun `PATCH`: un token non cambia permessi alle spalle di chi lo usa, si crea e si revoca.

**Livello effettivo**, a ogni richiesta e per ogni modulo: `Nessuno` se il modulo è fra i tre mai
concessi; il livello proprio dai ruoli **di quel momento** se `grants` è `null`; il minimo fra la
voce e il livello proprio se `grants` è una lista (voce assente = `Nessuno`). Un utente che perde
un ruolo vede i token ridursi dalla richiesta dopo; uno che ne guadagna uno lo vede solo nei token
«tutti i miei permessi». Lo stesso livello decide la guardia delle rotte, i numeri in chiaro
(`PersonalData: Lettura`) e i tipi del WebSocket. Il costo sono quattro letture del database per
richiesta, nessuna cache.

**Proprio interno.** I comandi sulle chiamate e le scritture della presenza valgono solo
sull'interno **legato all'utente** (`user_id` dell'interno, al più uno; le postazioni condivise non
contano), letto a ogni richiesta, e chiedono comunque `CallControl` (anche `Elenco` e `Lettura`
per elenco e dettaglio) o `Presence` nel livello effettivo:

- click-to-call, attesa, ripresa e trasferimenti senza `extension` partono dal proprio interno;
  con `extension` diverso, 403 `extension_not_allowed`. Elenco e dettaglio di `GET /api/v1/calls`
  mostrano solo le chiamate di cui l'interno è parte.
- una chiamata di un altro interno non presente nell'istantanea o il riaggancio: 404; gli altri
  comandi su una chiamata **registrata** di un altro interno: 409 `not_a_party`, la semantica del
  pezzo 5 (§9.2). Un token personale può così sapere, per tentativi, che una chiamata registrata di
  un altro interno esiste, senza vederne parti né numeri e senza eseguire il comando: non vede più
  di quello che l'utente vede con la sessione.
- `PATCH /api/v1/presence/{extension}`: solo il proprio interno (un altro è 404). La lettura della
  presenza di tutti segue `Presence: Elenco`/`Lettura`: il CRM che mostra chi è libero.
- senza interno legato, 403 `extension_required` («Nessun interno legato all'utente.»), dopo il
  403 del livello.
- Chiamate attive, storico, rubrica, interni ed eventi seguono solo il livello effettivo, senza
  restrizione all'interno.

**Ciclo di vita con l'utente.**

| Evento | Effetto sui token personali | Codice al Bearer |
|---|---|---|
| Utente disattivato | sospesi, non revocati: tornano validi se l'utente è riattivato | 401 `user_disabled` |
| Utente riattivato | di nuovo validi (se non scaduti né revocati) | — |
| Password reimpostata dall'amministratore | **tutti revocati**, voce `personal_token.revoke_all` | 401 `token_revoked` |
| Password cambiata dall'utente | nessun effetto | — |
| Utente cancellato | **cancellati** | 401 `unauthenticated` |
| Ruolo tolto o cambiato, ruolo modificato | permessi ridotti dalla richiesta dopo | 403 `forbidden` dove il livello non basta |
| `PersonalTokens: Scrittura` propria persa | sospesi finché non torna | 401 `token_not_allowed` |
| Interno slegato | comandi e scritture della presenza rifiutati | 403 `extension_required` |
| Tenant sospeso | come ogni credenziale del tenant | 401 `unauthenticated` |

Disattivazione e permesso perso **sospendono** (decisione reversibile); la reimpostazione della
password, il gesto «account compromesso», chiude sessioni **e** token. La revoca dei token fa
parte della reimpostazione: se non riesce, la richiesta risponde **500** (dopo aver comunque
chiuso le sessioni e avvisato le connessioni aperte) e si **ripete**, perché è idempotente sui
token. Una creazione concorrente alla reimpostazione non sopravvive: il servizio rilegge l'utente
sotto lo stesso blocco e rifiuta (403) chi ha l'obbligo di cambio password, è disattivato o non
c'è più. Un utente con `must_change_password` riceve comunque 403 `password_change_required` dal
Bearer, come difesa in più. Revoca, `revoke_all`, disattivazione, cancellazione, cambio dei ruoli
dell'utente e modifica o cancellazione di un ruolo avvisano all'istante le connessioni WebSocket
del tenant, che rileggono la credenziale.

**Errori dell'ingresso.** Si aggiungono a quelli di «Errori dell'ingresso, limiti e blocco»:

| Caso | Stato e codice |
|---|---|
| Bearer malformato, tenant inesistente o sospeso, token inesistente, segreto sbagliato, utente cancellato | 401 `unauthenticated` |
| Token scaduto | 401 `token_expired` |
| Token revocato | 401 `token_revoked` |
| Utente disattivato | 401 `user_disabled` |
| Utente senza `PersonalTokens: Scrittura` propria | 401 `token_not_allowed` |
| Utente con l'obbligo di cambio password | 403 `password_change_required` |
| Token personale su una rotta della sola sessione | 403 `session_required` |
| Token personale con `me_access: false` su una rotta `me` | 403 `forbidden` |
| Comando o scrittura della presenza senza interno legato | 403 `extension_required` |
| Token di un altro utente, inesistente o malformato (rotte `me`) | 404 `not_found` |
| `expires_at`, `label` o `grants` non validi, filtro `status` sconosciuto | 422 `validation` |
| Oltre 10 token attivi per utente o 500 per tenant | 409 `limit_reached` |

I codici dopo il segreto (`token_expired`, `token_revoked`, `user_disabled`, `token_not_allowed`,
`password_change_required`) si danno **solo** con il segreto giusto e non contano per il blocco
dell'IP: chi indovina vede `unauthenticated`. Ogni 401 porta `WWW-Authenticate: Bearer`. I rifiuti
consumano il secchiello del token (60 richieste, 10 al secondo, chiave `personal:<id>`); l'ultimo
uso si aggiorna alla prima richiesta e poi al più una volta al minuto.

**Credenziale ed eventi.** `GET /api/v1/credential` con un token personale risponde `kind:
"personal"`, `user_id`, `username`, `token` (id, prefisso, scadenza), `me_access`, `extension`
(il proprio interno o `null`) e i permessi effettivi di adesso. Il WebSocket `GET /api/v1/events`
si apre nei tre modi di sempre (intestazione, primo messaggio `auth`, mai la query): chiude con
4401 alla scadenza e rilegge la credenziale ogni 30 secondi e a ogni avviso; i codici di chiusura
sono quelli della tabella. Gli eventi non hanno restrizioni all'interno.

**L'amministratore.** Con `Users: Elenco` vede i token del tenant (`GET /api/v1/personal-tokens`,
filtri `user_id` e `status`), con `Users: Lettura` il dettaglio, con `Users: Scrittura` **propria**
(senza breakglass) li revoca, e solo se i livelli dell'utente proprietario sono entro i suoi
(stessa regola della disattivazione e della reimpostazione della password: chi non può
disattivare un utente non ne revoca i token). Non crea token per altri e non vede mai un valore.
Il dettaglio aggiunge `usable` con `unusable_reason` (`expired`, `revoked`, `user_disabled`,
`not_allowed`, `password_change_required` o `null`) e i permessi effettivi adesso; per un token
orfano (utente sparito dopo una pulizia non riuscita) l'elenco e il dettaglio lo mostrano non
utilizzabile con motivo `user_disabled`. `revoked_by` è il nome dell'attore: l'id dell'utente o
`piattaforma:<id>`.

```sh
# I token del tenant di un utente, poi la revoca dell'amministratore (204)
curl -b 'ygg_session=acme.…' 'https://pbx.example/api/v1/personal-tokens?user_id=<utente>&status=active'
curl -b 'ygg_session=acme.…' -X DELETE https://pbx.example/api/v1/personal-tokens/<id>
```

**Pannello e TUI.** «I miei token» (gruppo «Personale», per ogni sessione del tenant) elenca i
token dell'utente, permette di crearli («Nuovo token» solo con `PersonalTokens: Scrittura`
propria: scadenza fra le scelte fisse, «Tutti i miei permessi» o l'editor dei permessi con i
livelli sopra i propri disabilitati, accesso ai propri dati) e di revocarli; il valore si mostra
una volta, con copia. «Token personali» (in «Utenti e ruoli», con `Users: Elenco`) ha i filtri per
utente e stato, lo `Sheet` del dettaglio e «Revoca» dove permessa. I dialoghi di reimpostazione
della password e di disattivazione dicono cosa succede ai token. La TUI ha le stesse due
schermate (elenco con «Carica altri» e filtri, dettaglio, creazione, revoca).

**Audit.** `personal_token.create` (con i permessi, `me_access` e la scadenza),
`personal_token.revoke` (attore il proprietario o l'amministratore) e `personal_token.revoke_all`
(`<utente>: <n> token`, solo se la reimpostazione ne ha revocato almeno uno: l'assenza della voce
vuol dire «nessun token attivo»); mai il valore, il segreto né l'hash. Le scritture fatte **con**
un token personale hanno attore `personale:<user_id>:<token_id>` (anche quelle dei contatti
personali). Le letture e le cancellazioni a cascata con l'utente non scrivono.

**Backup.** `personal_tokens` è nel backup del tenant con il solo hash: un ripristino rimette in
funzione i token **attivi al momento del backup**, così le integrazioni ripartono senza
riconfigurazione. Un token revocato dopo il backup torna valido dopo il ripristino e va
**revocato di nuovo** (come una password cambiata dopo il backup).

Limiti: nessun rinnovo, avviso di scadenza né revoca del token corrente da sé; la gestione degli
utenti con un token (integrazione HR) non c'è (backlog); con `WebCti: Scrittura` (pezzo 11) un token personale apre comandi e presenza sul proprio interno
anche senza `CallControl` e `Presence` («Web CTI», sotto).

### Web CTI

Dalla Fase 4, pezzo 11 (spec `docs/superpowers/specs/2026-12-13-phase4-web-cti-design.md`, nessuna
ADR) l'utente ha una pagina per telefonare e controllare le proprie chiamate dal browser, sul
proprio interno. Non ha rotte v1 nuove: usa 15 server function e due rotte interne del pannello.

**Chi entra.** Il permesso è il modulo RBAC `WebCti` (24 moduli, seed 14); conta solo
`Scrittura`: `Nessuno`, `Elenco` e `Lettura` valgono «nessun accesso». Il modulo è per i ruoli
e per i token personali, mai per le applicazioni (422). Il seed lo dà a `tenant-admin`; non c'è un
ruolo di sistema nuovo, l'amministratore crea un ruolo, per esempio «Scrivania», con il solo
`WebCti: Scrittura`. Chi non ha la dashboard atterra dopo il login su «Il mio telefono»; la voce è
in cima al gruppo «Personale».

**Proprio interno.** L'interno è quello legato all'utente (`extensions.user_id`), letto a ogni
richiesta; senza interno la pagina mostra «Nessun interno collegato». Anche con `CallControl` o
`Presence` sul tenant la pagina agisce solo sul proprio interno, e un comando su una chiamata che
non è sua risponde «La chiamata è già terminata.». Una sessione con il solo `WebCti` non apre
nessuna rotta v1.

**Cosa si vede.** «Il mio interno» (registrato o no, stato non aggiornato), «Presenza» (non
disturbare e stato manuale), «Chiamate in corso» (durata, controllo con riaggancio, attesa,
ripresa e trasferimento cieco o dopo la consultazione, la composizione con «Chiama») e tre
schede: contatti (rubrica aziendale e personali), storico personale e segreteria (ascolto, segna
letto o nuovo, cancella). Una chiamata servita dal ripiego `Dial()` compare «Non comandabile».
Numeri e nomi delle proprie chiamate, dello storico e della segreteria sono in chiaro senza
`PersonalData` (sono i dati del telefono dell'utente); l'ascolto della propria casella non
richiede `PersonalData`.

**Storico.** Parte dal momento del legame utente-interno (`extensions.user_linked_at`, scritto
da `set_user_link` e non rinnovato da un salvataggio con lo stesso utente); per i legami già
esistenti prima dell'aggiornamento è completo. Chi eredita un interno non legge le chiamate del
collega.

**Rubrica.** La rubrica aziendale si legge con `Contacts ≥ Elenco` **oppure** con la directory
dei telefoni accesa (`enabled && shared`); altrimenti la scheda dice che la rubrica non è
pubblicata. I contatti personali sono sempre quelli dell'utente.

**Tempo reale.** `GET /{tenant}/cti/events` è un WebSocket del pannello (cookie di sessione,
controllo d'origine, al più 5 per utente) che manda solo avvisi senza dati (`hello`, `changed`,
`resync`, `heartbeat`); la pagina rilegge lo stato con una server function. Chiusure: 4401
sessione persa, 4403 permesso tolto, 1008 messaggi dal client, 429 oltre il tetto. Senza
WebSocket la pagina rilegge ogni 10 s (60 s con il WebSocket aperto). L'audio della segreteria
passa da `GET /{tenant}/cti/voicemail/{id}/audio` (`no-store`, voce d'audit `voicemail.listen`).

**Token personali.** Un token personale con `WebCti: Scrittura` apre, sul solo proprio interno,
le 9 rotte dei comandi sulle chiamate e `PATCH /api/v1/presence/{extension}` anche senza
`CallControl` e `Presence`; le letture della presenza altrui e ogni altra rotta restano chiuse.
Chi ha trasferito una chiamata non ne è più parte e non può comandarla (campi `transferred_out` e
`transferred_in` in `data.call`, «Eventi in tempo reale», sopra); chi la riceve ne diventa parte.

**Telefono nel browser.** Con il campo `webrtc` acceso sull'interno, «Il mio telefono» può
chiamare e rispondere dal browser (sezione seguente); con il browser spento «Chiama» fa come
prima e squilla prima il telefono fisico. **Cosa manca.** Backlog nel JOURNAL del 2026-12-14:
postazioni condivise, nome dell'interno entrato per trasferimento, storico di chi ha trasferito.

### Telefono nel browser

Dalla Fase 4, pezzi 12a e 12b (spec `docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md`,
nessuna ADR) un utente può telefonare dal browser: Asterisk accetta un dispositivo WebRTC in più
sullo **stesso numero** dell'interno, il server fa da proxy SIP su WebSocket e il pannello porta
la libreria SIP (JsSIP) e l'interfaccia. Solo audio, nessun video.

**Chi lo accende.** Chi ha `Extensions: Scrittura` mette `webrtc` a `true` sull'interno
(`POST /api/v1/extensions`, `PATCH /api/v1/extensions/{numero}`; `Switch` «Telefono nel browser»
nel pannello; casella nella TUI). `webrtc` è in lettura nella risorsa `Extension`. Solo interni con
numero di sole cifre e non postazioni: altrimenti 422 sul campo, anche accendendo `hot_desk` su un
interno con il browser acceso. All'accensione il server genera una password di 32 caratteri
`[A-Za-z0-9]`, la mette nella sezione `auth` dell'endpoint `{slug}-{n}.web` di `pjsip.conf` e in
MongoDB; **non esce mai** dal server (né v1, né pannello, né TUI, né log, audit, eventi) e il browser
non la conosce: il proxy firma lui la sfida digest. La password si rigenera all'accensione, a ogni
cambio del legame utente-interno e con «Rigenera password SIP» (che rigenera anche quella del
telefono); allo spegnimento sparisce la sezione.

**Il proxy.** `GET /{tenant}/cti/sip` è un WebSocket (sottoprotocollo `sip`, RFC 7118) con la sola
sessione del pannello e `WebCti: Scrittura`: stessi controlli del WebSocket degli avvisi (sessione,
origine, 429 oltre i 5 per utente) più l'interno legato con `webrtc` acceso, le «Reti ammesse»
dell'interno e il trasporto sicuro. **Requisiti di rete:**

- pannello in **HTTPS** (`direct_tls`, o `behind_proxy` con `X-Forwarded-Proto: https` da un proxy
  fidato) oppure raggiunto da `localhost`/loopback; altrimenti 403 «Serve il pannello in HTTPS.»;
- in `behind_proxy` il reverse proxy deve inoltrare `Upgrade` e `Connection` anche per
  `/{tenant}/cti/sip` (e per `/api/v1/events` e `/{tenant}/cti/events`), per esempio in nginx
  (esempio completo, con l'avviso sul proxy fidato, in `packaging/README.md`):
  `location = /api/v1/events` e `location ~ ^/[^/]+/cti/(events|sip)$` con
  `proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade";`;
- le porte RTP di Asterisk (quelle dei telefoni) raggiungibili dal browser; nessun STUN né TURN
  (`iceServers: []`): browser e centralino sulla stessa LAN, in VPN o con il centralino su un
  indirizzo pubblico; centralino dietro NAT con il browser fuori è backlog.

**Cosa succede.** L'endpoint `{slug}-{n}.web` squilla insieme ai telefoni dell'interno (anche in
ring group, code, follow-me) e un'accettazione del browser fa cadere gli altri squilli; con
non disturbare attivo non squilla. Il proxy accetta solo `REGISTER`, `INVITE`, `ACK`, `BYE`
e `CANCEL` (niente `INFO`, `UPDATE`, `OPTIONS`, `MESSAGE`, `NOTIFY`): ogni messaggio che non ha l'identità, il bersaglio o il metodo attesi
chiude la connessione con 1008 e un audit `webrtc.refused` col motivo. Una sola connessione per
utente e interno: una seconda apre e la prima chiude con **4409**. Chiusure del proxy: 4401
sessione persa, 4403 permesso tolto, **4410** campo spento, interno scollegato o cambiato, 1008
regola violata, 1009 frame oltre 16 KiB, 429 oltre i tetti. Audit: `webrtc.connect` e
`webrtc.refused`, mai la password né il `nonce`.

**Media.** Il dispositivo negozia SDP WebRTC (DTLS-SRTP, ICE, `rtcp-mux`, solo PCMA/PCMU, nessun
video); `[transport-ws]` è sempre in `pjsip.conf` e `res_pjsip_transport_websocket` è fra i moduli
richiesti. Gli interni senza browser hanno lo stesso testo di prima.

**Eventi.** `extension.state` ha un oggetto `devices` con `phone` e `browser` (booleani), e
`registered` vale `devices.phone || devices.browser` («Eventi in tempo reale», sopra); la riga
«Telefono» di «Il mio telefono» legge `devices.phone`.

**Usarlo (pezzo 12b).** Dopo che l'amministratore ha acceso `webrtc` sull'interno:

- **Attivazione.** Da «Il mio telefono», `Card` «Telefono nel browser», «Attiva il telefono nel
  browser»: serve un clic (il browser chiede il microfono e permette l'audio). Se non è
  disponibile la `Card` dice perché (non è attivo per l'interno, nessun interno, pannello non in
  HTTPS, rete non ammessa). Il `Select` «Microfono» sceglie il dispositivo, il `Popover`
  «Tastiera» manda i DTMF (RFC 2833: il proxy non lascia passare `INFO`).
- **Avvio automatico.** La scelta resta nel browser (`localStorage`, solo «acceso» e il
  microfono, mai una password) e il telefono si riaccende da solo a ogni pagina, se il permesso
  del microfono è già concesso (o il browser non sa dirlo). Firefox, che può non ricordare il
  permesso, lo richiede a ogni pagina. La suoneria resta muta fino al primo clic sulla pagina,
  e la pagina lo dice.
- **Una scheda attiva per utente.** Il telefono vive in una sola scheda (Web Locks); le altre
  schede del pannello mostrano lo stesso stato **in specchio** (barra in basso a destra con
  «Rispondi», «Rifiuta», muto, tastiera, «Riaggancia») e mandano i comandi a quella scheda.
  «Il telefono nel browser è attivo in un'altra finestra.»: «Usa questa finestra» lo porta qui
  senza rimpalli; se la scheda che lo tiene si chiude, un'altra lo prende. Fuori da una
  chiamata, un cambio di pagina ricarica e il telefono si riaccende da solo; **con il telefono
  in squillo o in chiamata** i collegamenti interni del pannello si aprono in **una nuova
  scheda** (lì il telefono è in specchio) e **F5 chiede conferma**, perché il pannello naviga
  ricaricando le pagine e una ricarica chiuderebbe chiamata e audio. Ogni cambio di pagina senza
  chiamata riapre il SIP (una voce `webrtc.connect` e un'apertura del tetto di 10 al minuto).
- **Chiamare.** «Chiama» dalla composizione, dai contatti, dallo storico e dalla segreteria usa
  il browser quando è pronto e libero; con una chiamata in corso risponde «Sei già in chiamata nel
  browser: riaggancia prima.». Con il telefono spento chiama come prima. Attesa, ripresa e
  trasferimenti dalla riga di «Chiamate in corso» usano i comandi del pezzo 5.
- **Sicurezza.** La password SIP non arriva mai al browser (il proxy firma la sfida digest); la
  risposta di `ui_webrtc_config` non ha né password né realm; nessuna richiesta a host esterni;
  `/webphone/` è servito dalla stessa origine con `X-Content-Type-Options: nosniff` e carica solo
  dopo l'attivazione. `webphone` è uno **slug riservato** (non si può usare come tenant).
- **Limiti.** Un solo dispositivo WebRTC per utente alla volta (4409 alla presa in carico); se la
  scheda che tiene il telefono si chiude senza `pagehide` (arresto del browser) le altre restano
  su «Pronto» finché non cambia lo stato; la prova su un browser vero (audio, microfono, schede)
  è alla prova visiva nel JOURNAL del 2026-12-14, «Fase 4, pezzo 12b».

**Licenze.** JsSIP **3.10.10** (MIT, `crates/yggdrasil-ui/assets/webphone/jssip-3.10.10.min.js`,
testo in `LICENSE-jssip`, SHA-256 in `SHA256SUMS`) è il bundle UMD `dist/jssip.min.js` del tag git
`3.10.10` di `versatica/JsSIP`: nessun tarball npm da 3.9.4 a 3.14.2 contiene un bundle per il
browser valido, e il 3.10.10 è l'ultimo tag con un UMD già costruito (nessun Node né bundler nella
build). Le dipendenze incluse nel bundle sono quelle dichiarate nel suo `package.json` (`debug`,
`events`, `sdp-transform`, tutte MIT; i `@types/*` non finiscono nel bundle); le versioni esatte
sono quelle del bundle del tag, non verificate una per una. Gli host che compaiono come testo nel
bundle sono elencati con il motivo in `EXTERNAL_HOSTS` e nessuno viene aperto. Il repository non ha
un file `NOTICE`: questa riga è l'elenco.

### Rotte interne del pannello

Il pannello non passa per la v1 (usa le sue server function), salvo le rotte della tabella, che il browser
apre direttamente e che restano dove sono, con la sola sessione e i permessi di sempre; un
Bearer lì è 401:

| Rotta | Chi la usa |
|---|---|
| `GET /{tenant}/contacts/export` | link «Esporta» della rubrica |
| `POST /{tenant}/contacts/import` | caricamento del file della rubrica |
| `GET /{tenant}/me/contacts/export` | link «Esporta» dei contatti personali |
| `POST /{tenant}/me/contacts/import` | caricamento del file dei personali |
| `GET /{tenant}/cdr/export` | link «Esporta in CSV» dello storico (date `AAAA-MM-GG` nel fuso del tenant) |
| `POST /platform/firmware` | caricamento dei firmware della pagina della piattaforma (solo la sessione della piattaforma e l'indirizzo del client) |
| `POST /platform/firmware/check` | controllo preventivo dello stesso caricamento |
| `GET /platform/backup/file/{nome}` | link «Scarica» della pagina dei backup (solo la sessione della piattaforma; stesso streaming del download della v1) |
| `GET /{tenant}/cti/events` | WebSocket della Web CTI (avvisi senza dati, cookie di sessione, `WebCti: Scrittura`) |
| `GET /{tenant}/cti/voicemail/{id}/audio` | ascolto della propria segreteria dalla Web CTI |

Non sono un'API: un'integrazione usa le rotte della v1.

### Audit, backup e ripristino

Ogni operazione sulle applicazioni finisce nell'audit del tenant (`application.create`,
`update`, `disable`, `enable`, `delete`, `token_create`, `token_revoke`), con il nome
dell'applicazione e l'id del token, mai il valore, il segreto né l'hash; le scritture fatte con
un token (rubrica, import, export della rubrica e dello storico) hanno attore
`applicazione:<id>`. Applicazioni e token (solo l'hash) sono nel backup del tenant: un
ripristino rimette in funzione i token **attivi al momento del backup**, così le integrazioni
ripartono senza riconfigurazione. Un token revocato dopo il backup torna valido dopo il
ripristino e va **revocato di nuovo** (come una password cambiata dopo il backup).

I backup della piattaforma (pagina «Backup», TUI e v1) si scaricano dalla pagina con il link
«Scarica» (`GET /platform/backup/file/{nome}`, solo sessione della piattaforma) e dalla v1 con
`GET /api/v1/platform/backup/files/{name}/file`: stesso file cifrato con age, stesso streaming,
stessa voce `backup.download` nell'audit di piattaforma. La chiave di recupero non passa mai
dalla v1 (la risposta dello stato dice solo se è stata salvata): si legge dalla pagina o dalla
riga di comando. Dettagli: «Sicurezza, backup e SIP TLS (API v1)», sotto.

## Flusso di una chiamata (Stasis `yggdrasil-calls`)

Dalla Fase 4, pezzo 4 (ADR-0005 in `docs/progress/DECISIONS.md`, spec
`docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`) il collegamento delle
chiamate degli interni lo fa il server, in un'applicazione Stasis di ARI; il dialplan generato
resta per instradamento, classi di servizio, orari, servizi, postazioni, cellulare, contatti
multipli, registrazioni e casella vocale.

Strada normale, per una chiamata fra interni, in entrata verso un interno (da DID, rotta, IVR,
orario, «nessuna risposta») o in uscita verso un trunk, e per ring group, follow-me, filtro
segretaria e ritorno dal parcheggio:

1. il dialplan di chi chiama calcola destinazioni, timeout e opzioni come prima, ma al posto di
   `Dial(D,T,O)` scrive `Gosub(tenant-{slug}-sys_dial,s,1(D,T,O,${CONTEXT},${EXTEN}))`;
2. la subroutine `sys_dial` salva i tre argomenti nel canale, arma una guardia di 3 s
   (`TIMEOUT(absolute)=3`) ed entra in `Stasis(yggdrasil-calls,dial,{slug})`. Un canale `Local`
   (gamba di ring group, cellulare, uscita esterna, gamba del server) salta Stasis e fa il
   `Dial()` classico: ogni chiamata ha un solo bridge del server, sul canale vero;
3. il server spegne la guardia, controlla che il tenant sia attivo e sia quello del canale,
   crea il bridge `mixing` `ygg-call-{uniqueid}` e vi mette chi chiama, ancora senza risposta;
4. crea la gamba `Local/{uniqueid}@tenant-{slug}-sys_dleg/n` (`ygg-leg-{uniqueid}`, con il
   `linkedid` di chi chiama), la aggiunge al bridge e la chiama. Il suo `;2` importa CallerID e
   variabili ereditate di chi chiama ed esegue lo **stesso** `Dial(D,T,O)`: squilli, 180, 183 e
   audio prima della risposta arrivano a chi chiama attraverso il bridge;
5. alla risposta la conversazione resta nel bridge del server, che alla fine chiude l'altra
   parte e distrugge il bridge. Senza risposta il `;2` scrive l'esito (`DIALSTATUS` e causa) sul
   canale di chi chiama; il server lo copia in `DIALSTATUS` e `YGG_DIALCAUSE` e lo riporta nel
   dialplan, che prosegue come dopo un `Dial()`: voicemail, `Busy()`, trunk successivo,
   `Hangup(${YGG_DIALCAUSE})`.

Trasferimenti e attesa dal telefono funzionano come prima: se trasferisce il chiamato, il
trasferito è il `;2` e la nuova destinazione fa il `Dial()` classico dietro la gamba; se
trasferisce chi chiama, Asterisk mette un `Local` al suo posto nel bridge del server e il server
chiude il canale di chi ha trasferito, come fa il `Dial()` classico. Le chiamate restano
controllabili da `CallRegistry` del server (bridge, chi chiama, gamba), che i pezzi 5 e 11
useranno per attesa, trasferimento e riaggancio dall'API.

**Ripiego e guardia.** Mai un rifiuto: se il server non serve la chiamata, la subroutine fa il
`Dial()` classico di prima, sul canale di chi chiama.

| Situazione | Cosa succede |
|---|---|
| applicazione non connessa (server spento, WebSocket chiuso, aggiornamento) | `Stasis()` torna subito con `STASISSTATUS=FAILED`: `Dial()` classico |
| server connesso ma fermo | dopo 3 s scade la guardia e l'estensione `T` di `sys_dial` fa il `Dial()` classico |
| server che rifiuta (tenant non attivo o diverso dal canale, errore prima della gamba) | `continue` senza esito: `Dial()` classico |
| server che cade con la gamba già creata | bridge e conversazione restano in Asterisk; alla riconnessione la riconciliazione chiude chi è rimasto solo e riporta nel dialplan chi aspetta un esito |
| `continue` di chi chiama fallito due volte | il server riarma la guardia a 1 s (`Dial()` classico); solo se anche questo fallisce chiude il canale |

**Code fuori.** `Queue()`, voicemail, IVR, codici di servizio e i servizi già in Stasis
(`yggdrasil-services`: parcheggio, paging, filtro, conferenze; `yggdrasil-record`) non passano da
`yggdrasil-calls`: una chiamata in coda si controlla dal telefono come prima. Il `Dial()` degli
operatori resta di `app_queue`.

Storico ed eventi: lo stesso record dello storico e gli stessi eventi `call.*` per le due
strade; le gambe `sys_dleg` sono gambe interne come quelle di ring group e follow-me, e il
bridge del server non è un passo. Le chiamate attive del tenant (pannello e
`GET /api/v1/calls/active`) non mostrano le gambe, quelle della piattaforma sì. Il server
consuma per chiamata due canali `Local`, un bridge e, sul suo WebSocket ARI in più, gli eventi
dell'applicazione; nei log scrive solo id di canali, `linkedid`, slug, stati e codici.

**Limiti.**
- Una chiamata servita dal ripiego non si controlla dall'API per tutta la sua durata (attesa e
  trasferimento solo dal telefono). Con il server fermo ma connesso la chiamata parte 3 s dopo.
- Se Asterisk annuncia in ritardo la gamba appena creata (`addChannel` con 422), il server
  riprova per al più 1 s prima del ripiego.
- Due differenze dello storico vengono da Asterisk e non si correggono: dopo un `Dial()` senza
  risposta verso la voicemail la causa di chiusura di chi chiama è `16 Normal Clearing` invece
  di `0 Unknown`; un rifiuto per occupato squilla 0 ms invece di 2 ms.
- Tasto `*1` attraverso la gamba: il tratto registrato parte sul chiamato e il marcatore
  `on_demand` arriva con `last` vuoto; i tratti si trovano dal `linkedid` come prima.
- Se chi chiama ha acceso il tasto `*1` e trasferisce alla cieca verso una destinazione che
  registra (per esempio una coda con una regola), il tratto a richiesta resta aperto fino alla
  fine della chiamata, accanto alla registrazione della regola, e dopo il trasferimento il `*1`
  del chiamato non dà il bip d'errore. Con il `Dial()` classico il tratto si chiudeva al
  trasferimento. Nessuno strumento lo ferma oggi su un altro canale (AMI spento, ARI senza
  comando). Il pezzo 5 l'ha riesaminata e la differenza resta accettata: i trasferimenti dal
  telefono restano di Asterisk («Comandi sulle chiamate», limiti, sotto).

## Comandi sulle chiamate (API v1, `CallControl`)

Dalla Fase 4, pezzo 5 (ADR-0006 in `docs/progress/DECISIONS.md`, spec
`docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`) un'applicazione comanda le
chiamate degli interni dal bridge del server del pezzo 4. Le stesse funzioni serviranno ai token
personali (pezzo 10) e alla Web CTI (pezzo 11).

**Modello a due lati.** Ogni chiamata controllabile ha un bridge `mixing` del server
(`ygg-call-…`) con due lati. Un lato è il canale vero di chi chiama (fermo in `sys_dial`) oppure
il `;1` di una gamba `Local` del server: la gamba del pezzo 4 (`ygg-leg-…`), la gamba d'anello
del click-to-call (`ygg-c2c-…`) o una gamba di consultazione (`ygg-cns-…`). Dietro il `;1` il
`;2` esegue un `Dial()` del dialplan, e chi risponde è la **parte** di quel lato. I comandi
spostano, chiudono o aggiungono solo canali del bridge del server, mai i canali dei telefoni:
così il controllo è lo stesso per una chiamata fatta dal telefono, arrivata dal provider o nata
da un click-to-call. Ogni comando arriva **per conto di un interno** (`extension`): il server
trova il suo lato al momento del comando, anche dopo un trasferimento fatto dal telefono
(postazioni con l'occupante, cellulare con l'interno, ring group seguendo `BRIDGEPEER`).

**Permesso.** Modulo nuovo `CallControl` (seed 11 delle ACL: `Scrittura` a `tenant-admin`,
`Nessuno` a `privacy-admin`): `Elenco` per l'elenco delle chiamate controllabili, `Lettura` per
il dettaglio, `Scrittura` per i comandi. Si concede alle applicazioni come gli altri moduli; con
`CallControl: Scrittura` un'applicazione agisce su tutti gli interni del tenant.

| Rotta | Corpo | Risposta |
|---|---|---|
| `POST /api/v1/calls` | `{"extension", "to"}` | 202 `ControlledCall` e `Location` |
| `GET /api/v1/calls` | cursore (`limit`, `cursor`) | 200 pagina di `ControlledCall` |
| `GET /api/v1/calls/{id}` | — | 200 `ControlledCall` |
| `DELETE /api/v1/calls/{id}` | — | 204 |
| `POST /api/v1/calls/{id}/hold` e `/resume` | `{"extension"}` | 200 `ControlledCall` |
| `POST /api/v1/calls/{id}/transfer` | `{"extension", "to", "mode": "blind" \| "attended"}` | 202 `ControlledCall` |
| `POST /api/v1/calls/{id}/transfer/complete` e `/cancel` | — | 200 `ControlledCall` |

`{id}` è il `linkedid`, cioè l'`id` degli eventi e dello storico; `GET /api/v1/calls/active`
resta com'era. `ControlledCall` ha `id`, `origin` (`phone` o `click_to_call`), `state`
(`ringing`, `talking`, `consulting`, `transferring`), `held_by` (interno che ha messo in attesa),
`consultation` (`to` e `answered`, solo in `consulting`) e `call` (la chiamata come la vede
l'istantanea degli eventi, con gli stessi mascheramenti). `to` è quello che compone un telefono
(`^\+?[0-9*#]{1,32}$`). Errori: 404 `not_found` anche per un `id` di un altro tenant; 409
`call_not_controllable`, `call_not_answered`, `not_a_party`, `already_held`, `not_held`,
`transfer_in_progress`, `no_transfer`, `click_to_call_pending`, `too_many_pending`; 422
`validation` con `field`; 503 `call_control_unavailable` se `yggdrasil-calls` non è connessa o
la sessione non risponde entro 5 s. Ogni richiesta scade dopo 5 s e un comando scaduto si scarta
senza eseguirlo: un 503 vuol dire sempre «non fatto», e chi riprova non trasferisce due volte.

- **Click-to-call**: squillano i telefoni dell'interno (e la postazione che occupa) con il
  numero da chiamare come CallerID; alla risposta parte la chiamata come se la componesse
  l'interno, nel context `sys_cmdas_{interno}` con la sua classe di servizio, il suo CallerID in
  uscita e le sue regole di registrazione. Mentre la destinazione squilla l'interno sente il
  tono di chiamata del server, poi l'audio del 183 del provider. Un numero che la classe non
  permette non fa squillare l'interno: la v1 risponde 202 e la chiamata finisce con `failed`.
  Al più un click-to-call in avvio per interno e 10 per tenant.
- **Riaggancio**: chiude tutti i canali del server della chiamata e i suoi bridge, anche mentre
  squilla; interrompe anche un ring group in ordine o un trunk di riserva.
- **Attesa e ripresa**: il lato opposto a chi agisce passa in un bridge `holding`
  (`ygg-hold-…`) con la musica d'attesa predefinita; le due parti non si sentono. Una sola
  attesa per chiamata (dallo stesso interno 200 senza cambiamenti, dall'altro 409
  `already_held`). L'attesa fatta dal telefono resta indipendente.
- **Trasferimento cieco**: il lato di chi agisce si chiude e una gamba di consultazione nel
  context `sys_cmdtr_{interno}` chiama la destinazione; l'altra parte sente il tono e poi parla
  con la destinazione. Se la destinazione non risponde, si chiude anche l'altra parte, come un
  trasferimento cieco fallito dal telefono.
- **Trasferimento assistito**: l'altra parte va in attesa; chi agisce parla con la destinazione
  (che vede il suo numero); `complete` (anche mentre squilla) lo toglie e collega l'altra parte
  alla destinazione; `cancel`, oppure la destinazione che rifiuta o riaggancia, riporta l'altra
  parte. Se chi agisce riaggancia durante la consultazione il trasferimento si completa da solo.

Eventi e storico: `call.held`, `call.resumed` (`party` = l'interno che agisce),
`call.transferred` (`blind` o `attended`, `step.from` e `step.subject`) e `call.ended`, con lo
stesso `id`; un click-to-call ha `call.started` con `caller` = l'interno, `call.ringing` per la
destinazione e `call.answered`. Nello storico il passo `click_to_call` («Click-to-call
dall'interno …», con l'esito dello squillo dell'interno) e il passo `transfer` (`cieco` o `con
consultazione`). Audit `calls.click_to_call`, `calls.hangup`, `calls.hold`, `calls.resume`,
`calls.transfer`, `calls.transfer_complete`, `calls.transfer_cancel`, senza numeri di
destinazione. Pannello e TUI mostrano solo il modulo nuovo nei ruoli e nelle applicazioni; i
comandi per l'utente arrivano con la Web CTI (pezzo 11). Con un token personale (pezzo 10) gli
stessi comandi valgono solo sul proprio interno: «Token personali», sopra.

```sh
# Click-to-call: squilla 156, poi chiama 0699887756
curl -H @intestazioni -H 'Content-Type: application/json' \
  -d '{"extension":"156","to":"0699887756"}' https://pbx.example/api/v1/calls
# Attesa e ripresa per conto di 156
curl -H @intestazioni -H 'Content-Type: application/json' -d '{"extension":"156"}' \
  https://pbx.example/api/v1/calls/ygg-c2c-0123456789abcdef/hold
# Trasferimento cieco a 157, poi riaggancio
curl -H @intestazioni -H 'Content-Type: application/json' \
  -d '{"extension":"156","to":"157","mode":"blind"}' \
  https://pbx.example/api/v1/calls/ygg-c2c-0123456789abcdef/transfer
curl -H @intestazioni -X DELETE https://pbx.example/api/v1/calls/ygg-c2c-0123456789abcdef
```

**Chiamate non controllabili** (409 `call_not_controllable`): quelle servite dal ripiego del
pezzo 4 (`Dial()` classico, con il server fermo o non connesso), le code (`Queue()`) e i servizi
(`yggdrasil-services`, `yggdrasil-record`). Fuori da questo pezzo anche conferenza a tre,
parcheggio dall'API, risposta automatica del telefono e restrizione di un'applicazione a una
parte degli interni.

**Limiti.**
- Un interno con un numero non di sole cifre (per esempio `mario`) non fa click-to-call e non
  si nomina in un trasferimento (422 su `extension`); non risulta mai una parte della chiamata.
- Dopo un riavvio del server la riconciliazione riporta in linea chi era in attesa e annulla
  una consultazione in corso, ma il client degli eventi non riceve `call.resumed` per quella
  ripresa.
- 16l caso 11 resta com'è: se chi chiama ha acceso il tasto `*1` e trasferisce verso una
  destinazione che registra, il tratto a richiesta resta aperto fino alla fine; vale anche per
  un trasferimento cieco dall'API fatto da chi chiama (il `MixMonitor` è sul telefono del
  chiamato, fuori dalla portata del server; ARI non lo ferma e l'AMI è spento).
- Le registrazioni seguono la gamba: le regole di registrazione in uscita dell'interno nel
  click-to-call e nella consultazione girano sul `;2` della gamba e, dopo un trasferimento,
  continuano sulla conversazione fra il trasferito e la destinazione, senza l'interno che le ha
  avviate (come oggi la registrazione della rotta dopo un trasferimento dal telefono). Restano
  legate alla chiamata (stesso `linkedid`, visibili nello storico).
- Il tasto `*1` non c'è nel click-to-call: lo squillo dell'interno non ha opzioni del `Dial`.
- Ripieghi della prova su Asterisk (Task 1): Asterisk non manda il tono di chiamata a un canale
  già risposto, quindi lo suona il server (`425/1000,0/4000`, lo squillo italiano, per ogni
  tenant) fino al primo 183 o alla risposta; nel click-to-call verso un numero senza strada il
  marcatore `click_to_call` non arriva ad Asterisk (il canale è già chiuso) e lo storico lo
  riconosce dalla gamba d'anello; dopo un trasferimento fatto dal telefono, finché la nuova
  destinazione squilla, quel lato non ha un interno e un comando per suo conto dà
  `not_a_party`.
- Una postazione occupata mette in attesa dal telefono con il numero della postazione, l'API
  con quello dell'occupante: fra le due strade un `call.resumed` può mancare o un `call.held`
  ripetersi.

## Presenza e non disturbare (API v1, `Presence`)

Dalla Fase 4, pezzo 6 (spec `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`,
nessuna ADR nuova) ogni interno ha un **non disturbare** e uno **stato manuale**. Le stesse
funzioni serviranno ai token personali (pezzo 10) e alla Web CTI (pezzo 11).

**Un solo non disturbare, quello del centralino.** Lo stato che decide l'instradamento è la
chiave AstDB `ygg/{slug}/dnd/{n}` (`1` attivo, `0` o assente spento), scritta solo dal dialplan:
dai codici del telefono e dal control context `ygg-dnd`, che il server usa via ARI. Nello stesso
passo il dialplan scrive la spia del telefono (lo stato di device `Custom:ygg-dnd-{slug}-{n}`,
`INUSE` acceso, `NOT_INUSE` spento) e manda un evento `YggDnd`. MongoDB tiene una copia
(collezione `presence`, `_id` = numero dell'interno) che leggono v1, pannello, TUI ed eventi.
La copia segue gli eventi del dialplan e un riallineamento a ogni connessione ad ARI e ogni
300 s: a chiave presente vince la chiave; a chiave assente e copia accesa (per esempio dopo un
ripristino su un Asterisk nuovo) il riallineamento riscrive la chiave dalla copia; una chiave
di un interno che non c'è più si cancella dopo due giri. Lo stato della spia resta dopo un
riavvio di Asterisk. Cancellare un interno (o farlo diventare postazione) cancella chiave, spia
e copia. La collezione `presence` è nel backup del tenant.

**Dal telefono.** Nel context interno del tenant:

| Codice | Effetto |
|---|---|
| `*76` | inverte il non disturbare di chi chiama |
| `*78` | lo attiva |
| `*79` | lo spegne |
| `*76{n}` | inverte quello dell'interno `n`, solo se chiama `n` stesso: è il tasto con la spia |

Un tono conferma (`do-not-disturb` e `activated` o `de-activated`, nella lingua del tenant). Da
un altro interno, da un trunk o da una postazione libera il codice è rifiutato
(`ss-noservice`). Da una postazione occupata i codici agiscono sull'occupante. Un
**trasferimento cieco** verso `*76`, `*78` o `*79` (dal telefono o con il comando della v1)
cambia il non disturbare di **chi trasferisce**, non del trasferito: è lo stesso comportamento
di `*21` e degli altri codici di servizio.

**Tasto «Non disturbare».** Nei tasti programmabili del telefono c'è il codice di servizio
«Non disturbare» (`dnd`): diventa un BLF su `*76{n}`, dove `n` è il numero della linea 1 del
telefono (un interno o una postazione). La spia è accesa quando il non disturbare è attivo, e
premerla lo inverte. Senza un interno sulla linea 1 il tasto è orfano («nessun interno sulla
linea 1») e non si scrive. Chi non ha tasti usa i codici. Un collega può mettere `*76{n}` su un
suo BLF per vedere il non disturbare di `n`, come oggi vede l'occupato del suo interno; la spia
del BLF dell'interno resta quella delle chiamate.

**Effetto sulle chiamate.**

| Strada | Con il non disturbare attivo |
|---|---|
| Chiamata diretta all'interno (da un interno, da una rotta in entrata, da un IVR, da un trasferimento, da una consultazione) | nessun telefono, postazione occupata o cellulare «insieme» squilla; la chiamata va all'uscita di «nessuna risposta»: il passo finale (ring group o coda) del follow-me se è attivo, senza i passi intermedi; altrimenti la casella con il saluto «non disponibile», se esiste ed è accesa «casella se non risponde»; altrimenti occupato (486 al trunk, causa 17) |
| Membro di un ring group, passo «interno» del follow-me di un altro interno | il membro non squilla, gli altri sì; con tutti i membri in non disturbare il ring group finisce subito con «occupato» |
| Operatore di una coda | la coda lo salta come un operatore occupato e non lo mette in pausa; con tutti gli operatori in non disturbare chi chiama aspetta fino all'uscita a tempo della coda (se c'è), non prende l'uscita «nessun operatore». Chi non vuole squillare per niente esce dalla coda con `*45` |
| Segretaria di un filtro | non squilla; se sono tutte in non disturbare la chiamata filtrata va all'uscita «nessuna risposta» del filtro |
| Chiamata passata dalla segretaria con `*48{n}` | arriva all'exten dell'interno e trova il non disturbare |
| Paging e intercom, click-to-call del pezzo 5, ritorno dal parcheggio a chi ha parcheggiato, risposta per assente, conferenze, chiamate in uscita | invariati: squillano o passano anche in non disturbare |

Il filtro segretaria viene prima del non disturbare: la chiamata filtrata va alla segretaria come
sempre. Lo storico ha il passo `dnd` («L'interno {n} era in non disturbare») quando una chiamata
diretta trova l'interno in non disturbare; i membri dei ring group e gli operatori saltati non
hanno un passo.

**Postazioni condivise.** Una postazione non ha un non disturbare proprio: chi la occupa porta il
suo. I codici dal telefono della postazione agiscono sull'occupante; il tasto della postazione è
un BLF su `*76{p}` (il numero della postazione) che copia la spia dell'occupante: si accende o
spegne all'accesso (`*11` o pannello), all'uscita (`*12`, spenta) e a ogni cambio. Una chiamata
all'interno in non disturbare non fa squillare la postazione che occupa. In `extension.state`
l'interno ha `desk` = la postazione, e registrazione e attività contano anche il telefono della
postazione.

**Telefoni: allineamento per produttore.** Asterisk 22 non gestisce la «feature key
synchronization» dei telefoni (il pacchetto SIP `as-feature-event` di BroadWorks: risponde 489
Bad Event), quindi il non disturbare locale del telefono e quello del centralino non si possono
sincronizzare. Il provisioning lo **spegne** dove il produttore lo permette con un parametro
documentato, così ne esiste uno solo; la sincronizzazione resta spenta in tutti i file generati.
La riga va nel file del telefono (`<mac>`), prima delle righe aggiuntive dei template, che la
possono cambiare.

| Produttore e modelli | Non disturbare locale spento | Tasto «Non disturbare» | Esito |
|---|---|---|---|
| Yealink fissi | `features.dnd.allow = 0` | BLF (tipo 16) su `*76{n}` | allineato |
| Poly | `feature.doNotDisturb.enable = 0` (il telefono si riavvia al cambio) | BLF (`attendant.resourceList`) | allineato |
| Snom | `no_dnd` = `on` («Block DND») | `blf sip:*76{n}@…` | allineato |
| Grandstream GRP2612-2616 e GXP21xx | `P8446 = 0` («Enable DND Feature») | BLF (VPK/MPK) | allineato |
| Grandstream GRP2602 e GXP16xx | nessun parametro confermato: resta acceso | BLF (VPK/MPK) | solo con il tasto |
| Fanvil | nessun parametro confermato: resta acceso | BLF `*76{n}@1/bc` | solo con il tasto |
| Yealink basi DECT (W60B, W70B, W80B) | nessun parametro confermato: resta acceso | nessun tasto | solo i codici |
| Gigaset (basi DECT N610, N670, N870) | nessun parametro: il non disturbare è del portatile | nessun tasto | solo i codici |

«Solo con il tasto» e «solo i codici» vogliono dire che il non disturbare del centralino
funziona, ma il non disturbare **locale** del telefono resta disponibile e non è allineato: se
l'utente lo accende dal menu o dal tasto DND del telefono, il telefono rifiuta le chiamate da sé
e il centralino non lo sa (né la spia, né gli eventi, né la v1). Su questi modelli conviene
spiegare agli utenti di usare solo il tasto «Non disturbare» o i codici. Nessun parametro è
scritto senza la conferma della guida del produttore (fonti nel resoconto
`docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`).

**Stato manuale.** `available` («Disponibile», predefinito), `away` («Assente»), `meeting` («In
riunione»), `break` («In pausa»), `out_of_office` («Fuori ufficio»). È solo informativo: non
cambia l'instradamento. Niente testo libero né scadenza.

**Permesso.** Modulo nuovo `Presence` («Presenza», seed 12 delle ACL: `Scrittura` a
`tenant-admin`, `Nessuno` a `privacy-admin`): `Elenco` per l'elenco e per `presence.changed`,
`Lettura` per il dettaglio, `Scrittura` per cambiare non disturbare e stato. Si concede alle
applicazioni. `dnd` e `desk` di `extension.state` si vedono con `Extensions: Elenco`, come
registrazione e attività; lo stato manuale e l'origine dei cambi solo con `Presence`.

| Rotta | Permesso | Corpo | Risposta |
|---|---|---|---|
| `GET /api/v1/presence` | `Presence: Elenco` | query `limit`, `cursor`, `dnd` (`true`/`false`), `status` | 200 pagina di `Presence` |
| `GET /api/v1/presence/{extension}` | `Presence: Lettura` | — | 200 `Presence` |
| `PATCH /api/v1/presence/{extension}` | `Presence: Scrittura` | `{"dnd"?: bool, "status"?: "…"}` | 200 `Presence` |

`Presence` ha `extension`, `name`, `dnd`, `dnd_changed_at`, `status`, `status_changed_at` e
`state` (i campi di `extension.state` senza `extension`, `name` e `dnd`; `null` se il
tracciatore degli eventi non è disponibile). L'elenco comprende tutti gli interni del tenant che
non sono postazioni, anche quelli mai toccati (valori predefiniti). `{extension}` è il numero di
un interno del tenant; una postazione, un interno di un altro tenant o inesistente danno 404.
Un `PATCH` con `dnd` va **sempre** ad Asterisk, anche con lo stesso valore della copia, e
risponde dopo che la chiave è scritta e la copia aggiornata: un 200 vuol dire «la chiave vale
così», e una `GET` subito dopo vede il valore nuovo. Con i due campi si applica prima `dnd` e poi
`status`, e un 503 lascia tutto com'era. Errori: 400 `validation` per un corpo non JSON (anche un
`status` numerico); 404 `not_found`; 422 `validation` per un corpo vuoto, un campo sconosciuto,
uno `status` sconosciuto, un `dnd` non booleano, un filtro non valido; 503 `presence_unavailable`
se ARI non è connesso o `ygg-dnd` non risponde entro 5 s (più a lungo se altre richieste dello
stesso tenant aspettano davanti). Dopo un 503 per tempo scaduto la chiave può essere stata
scritta lo stesso: la copia la segue dall'evento o dal riallineamento.

```sh
# Non disturbare per 166, poi «in riunione»
curl -H @intestazioni -H 'Content-Type: application/json' -X PATCH \
  -d '{"dnd":true}' https://pbx.example/api/v1/presence/166
curl -H @intestazioni -H 'Content-Type: application/json' -X PATCH \
  -d '{"status":"meeting"}' https://pbx.example/api/v1/presence/166
# Chi è in non disturbare
curl -H @intestazioni 'https://pbx.example/api/v1/presence?dnd=true'
```

**Eventi e audit.** `presence.changed` esce quando cambia la copia, una volta sola per cambio:
un `PATCH` con i due campi dà due eventi (`changed: ["dnd"]`, poi `["status"]`), ognuno solo se
cambia. `source` dice da dove: `phone`, `api`, `panel`, `tui`, oppure `sync` quando la copia si
riallinea alla chiave (per esempio se il riallineamento legge la chiave prima che arrivi
l'evento del telefono). L'istantanea della connessione porta la presenza di tutti gli interni
(«Eventi in tempo reale», sopra). Audit `presence.dnd` e `presence.status` con l'attore, solo
per i cambi veri dalla v1, dal pannello e dalla TUI; i cambi dal telefono li raccontano gli
eventi con `source: phone`.

**Pannello e TUI.** Nella pagina dell'interno la scheda «Presenza» (sotto il follow-me) mostra
il non disturbare, lo stato manuale, il momento e l'origine dell'ultimo cambio e la spiegazione
dei codici e del tasto; con `Presence: Scrittura` ha l'interruttore «Non disturbare» e la scelta
dello stato, con `Presence: Lettura` è in sola lettura, senza non c'è; per una postazione non
c'è. Con Asterisk non raggiungibile l'interruttore risponde «Asterisk non raggiungibile: il non
disturbare non è cambiato». L'elenco degli interni ha il distintivo «Non disturbare» (con
`Presence: Elenco`). Nella TUI il dettaglio dell'interno ha le righe «Non disturbare» e
«Stato»; con `Presence: Scrittura` `d` inverte il non disturbare e `p` sceglie lo stato (il PIN
della postazione passa allora sul tasto `i`, e l'interno si elimina con `d` dall'elenco);
l'elenco ha la colonna «DND».

**Limiti.**
- Una **postazione membro di un ring group** squilla anche se il suo occupante è in non
  disturbare: il controllo della gamba usa il numero del membro (la postazione), non quello
  dell'occupante. L'occupante è protetto solo sulle chiamate al proprio interno.
- Nessuna sincronizzazione nativa con il tasto DND del telefono (sopra); su GRP2602, GXP16xx,
  Fanvil, basi DECT Yealink e Gigaset il non disturbare locale resta acceso.
- Con tutti gli operatori di una coda in non disturbare la coda tiene chi chiama fino all'uscita
  a tempo: una coda senza attesa massima lo tiene finché qualcuno esce dal non disturbare.
- Il ripiego della v1 quando gli eventi restano indietro più di 1 s scrive la copia da sé; un
  evento del telefono ancora in coda può riportarla indietro fino al riallineamento (al più
  300 s).
- Nessuna eccezione al non disturbare (chi passa comunque, orari), nessun messaggio libero né
  scadenza dello stato, nessuna presenza per gli utenti senza interno: backlog.

## Configurazione del tenant (API v1)

Dalla Fase 4, pezzo 7a (spec `docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`,
nessuna ADR nuova) la configurazione telefonica del tenant sta nella v1: interni e postazioni,
trunk, rotte in uscita e in entrata, classi di servizio, orari, impostazioni del tenant. Sono 66
rotte in JSON, con l'OpenAPI in `/api/v1/openapi.json`, la sessione del pannello o il token di
un'applicazione e l'audit con l'utente o `applicazione:<id>` come attore. Pannello e TUI non
cambiano: usano gli stessi servizi di prima.

| Risorsa | Rotte (sotto `/api/v1`) | Permesso |
|---|---|---|
| Interni | `GET/POST /extensions?q=&hot_desk=&class_of_service=`, `GET/PATCH/DELETE /extensions/{number}`, `PUT/DELETE /extensions/{number}/pin`, `POST /extensions/{number}/sip-password` | `Extensions` (Elenco, Lettura per il dettaglio, Scrittura) |
| Legame utente-interno | `GET /extensions/linkable-users`, `PUT /extensions/{number}/user` | `Extensions: Scrittura`, **solo sessione** |
| Follow-me e filtro segretaria | `GET/PUT/PATCH/DELETE /extensions/{number}/follow-me`, `GET/PUT/PATCH/DELETE /extensions/{number}/secretary-filter` | `Extensions` (Elenco, Scrittura) |
| Postazioni condivise | `GET /hot-desks?occupied=`, `GET /hot-desks/{desk}`, `PUT/DELETE /hot-desks/{desk}/occupant` | `Extensions` (Elenco, Scrittura) |
| Trunk | `GET/POST /trunks?q=&auth_mode=`, `GET/PATCH/DELETE /trunks/{name}`, `PUT /trunks/{name}/tariff` | `Trunks` |
| Rotte in uscita | `GET/POST /outbound-routes?trunk=`, `GET/PATCH/DELETE /outbound-routes/{name}`, `PUT /outbound-routes/{name}/rules`, `…/rules/order`, `…/fallback`, `…/record`, `GET /outbound-routes/refused-identity` | `Routes` |
| Rotte in entrata | `GET/POST /inbound-routes?trunk=&did=`, `GET/PATCH/DELETE /inbound-routes/{name}`, `PUT /inbound-routes/{name}/rules`, `…/rules/order`, `…/record` | `Routes` |
| Classi di servizio | `GET/POST /classes-of-service?q=`, `GET/PATCH/DELETE /classes-of-service/{name}` | `Routes` |
| Orari | `GET/POST /schedules?q=`, `POST /schedules/italian-holidays`, `GET/PATCH/DELETE /schedules/{name}`, `GET /schedules/{name}/preview?from=&days=` | `Routes` |
| Impostazioni del tenant | `GET/PATCH /settings`, `GET/PUT/DELETE /settings/smtp`, `POST /settings/smtp/test`, `GET/PUT /settings/email-template` | `Cdr` (Lettura, Scrittura) |

**Regole comuni.**
- L'identificatore nel percorso è il numero (interni, postazioni) o il nome (il resto) e non
  cambia mai. I valori dei campi sono quelli del dominio (`encryption` =
  `nessuna`/`preferita`/`obbligatoria`, `record_mode` = `none`/`inbound`/`outbound`/`all`).
- `POST` crea con i campi della creazione e risponde 201 con la risorsa. Le opzioni (classe,
  dispositivi, cellulare, postazione, regole, listino…) si impostano dopo, con `PATCH` o con le
  sotto-risorse.
- `PATCH` cambia **solo i campi presenti**: un campo assente resta com'è, `null` toglie un campo
  facoltativo, `{}` è 422. Tutti i campi si validano prima della prima scrittura: un errore su un
  campo lascia la risorsa invariata. Risposta 200 con la risorsa.
- Le liste e gli oggetti annidati che si sostituiscono interi sono **sotto-risorse** con `PUT` e
  la forma JSON di prima: regole, ordine delle regole, gruppo «altrimenti» (`fallback`),
  registrazione (`record`), listino (`tariff`), follow-me, filtro segretaria, PIN, occupante
  della postazione. `DELETE` risponde sempre 204.
- Elenchi `{"items": [...], "next_cursor": ...}` con `limit` 1-200 (50) e cursore opaco. Ordine:
  interni per `number`, postazioni per `desk`, rotte in uscita per `(priority, name)`, il resto
  per `name`. Un filtro con un valore non valido è 422 sul suo campo;
  `?class_of_service=` vuoto dà gli interni senza classe.
- Corpi con campi sconosciuti: 422 `validation`, solo al primo livello del corpo. Nei tipi
  annidati del dominio (destinazione, regole, condizioni, righe del listino) un campo sconosciuto
  è ignorato.

**Errori.** Valgono quelli dell'ingresso (sopra) più questi:

| Caso | Risposta |
|---|---|
| risorsa o sotto-risorsa inesistente, risorsa di un altro tenant | 404 `not_found` |
| JSON rotto, `cursor` illeggibile, `limit` fuori | 400 `validation` |
| campo non valido o sconosciuto, `{}` nel `PATCH`, riferimento mancante, filtro non valido | 422 `validation` con `field` |
| identificatore, priorità o `(trunk, did)` già usati | 409 `duplicate` con `field` |
| elemento usato da altri (classe, orario, interno, trunk) | 409 `in_use` con `error.users` |
| regole cambiate nel frattempo, host di un trunk già usato, utente o interno già legati | 409 `conflict` |
| legame utente-interno con un token | 403 `user_required` |
| Asterisk non raggiungibile per un'operazione su AstDB (follow-me, filtro, postazioni) | 503 `unavailable`, nulla cambia |
| rigenerazione dei file fallita, errore del database | 500 `internal` |

Dal pezzo 7a, in tutta la v1, un dato malformato è 422 (prima 400) e un Asterisk non
raggiungibile è 503 `unavailable` (prima 500 `internal`).

**Password SIP.** Esce solo due volte: nella risposta di `POST /extensions` (campo
`sip_password`) e in quella di `POST /extensions/{number}/sip-password`, che ne genera una nuova
(`{"sip_password": "…"}`, 200; dopo il reload la vecchia non registra più). Mai nel dettaglio, negli
elenchi, nell'audit o nei log. Lo stesso vale per il PIN (`has_pin` dice solo se c'è) e per le
password del trunk e dell'SMTP. Un `PATCH` del trunk senza `password` tiene quella salvata.

**Legame utente-interno solo con la sessione.** Legare un interno a una persona decide quali
chiamate quella persona controlla e che cosa vede: è una decisione sull'identità, come utenti e
ruoli. `GET /extensions/linkable-users` e `PUT /extensions/{number}/user` (`{"user_id": "…" |
null}`) vogliono `Extensions: Scrittura` **e** la sessione del pannello; un token riceve 403
`user_required`.

**Impostazioni sotto `Cdr`.** `GET/PATCH /settings` ha `timezone`, `language`,
`default_country`, `cdr_retention_months`, `mask_external_names` e `cdr_default_path_view`;
le impostazioni delle registrazioni stanno a `/settings/recordings` (pezzo 7b). SMTP: `GET` dà `password_set`, mai
la password (404 se non configurato); `PUT` senza `password` tiene quella salvata solo se host,
porta, utente e sicurezza non cambiano. `POST /settings/smtp/test` risponde 200 con `{"sent",
"error"}`; se l'invio non riesce, `error` è sempre lo stesso messaggio generico (il dettaglio va
nel log del servizio), perché la prova non diventi una sonda della rete interna.
Un'applicazione con `Cdr: Lettura` vede host, utente e mittente dell'SMTP.

**Reload asincrono.** Ogni scrittura che cambia la configurazione di Asterisk rigenera i file
**prima** di rispondere, al più una volta per richiesta (anche un `PATCH` con più campi). Il
reload via ARI arriva dopo, accorpato in 500 ms: la risposta non lo aspetta, e una chiamata
partita subito dopo può trovare per un istante la configurazione vecchia. Non rigenerano lo stato
«attivo» di follow-me e filtro, l'occupante di una postazione, SMTP, modello dell'email e un
`PATCH /settings` senza fuso né lingua. Se la rigenerazione fallisce la risposta è 500, ma il
documento è già scritto: la scrittura successiva o il riavvio rigenerano.

**Anteprima di un orario.** `GET /schedules/{name}/preview?from=AAAA-MM-GG&days=N`: `from` è un
giorno civile nel fuso del tenant (predefinito oggi), `days` da 1 a 366 (predefinito 7).
Risposta `{"days": [{"date", "times": [{"start", "end"}]}]}`.

```sh
# Un interno nuovo: sip_password compare solo qui
curl -H @intestazioni -H 'Content-Type: application/json' \
  -d '{"number":"173","display_name":"Magazzino"}' https://pbx.example/api/v1/extensions
# Classe e dispositivi in un solo PATCH (una rigenerazione); null toglie il cellulare
curl -H @intestazioni -H 'Content-Type: application/json' -X PATCH \
  -d '{"class_of_service":"italia","max_devices":2,"mobile_number":null}' \
  https://pbx.example/api/v1/extensions/173
# Password SIP nuova per riconfigurare il telefono
curl -H @intestazioni -X POST https://pbx.example/api/v1/extensions/173/sip-password
# Limite di canali e CLI estraneo del trunk, senza rimandare la password
curl -H @intestazioni -H 'Content-Type: application/json' -X PATCH \
  -d '{"max_channels":4,"accepts_foreign_cli":true}' https://pbx.example/api/v1/trunks/provider
# Regole di una rotta in entrata: la lista intera
curl -H @intestazioni -H 'Content-Type: application/json' -X PUT \
  -d '{"rules":[]}' https://pbx.example/api/v1/inbound-routes/centralino/rules
# Legame utente-interno: solo con la sessione
curl -b 'ygg_session=acme.…' -H 'Content-Type: application/json' -X PUT \
  -d '{"user_id":"<id>"}' https://pbx.example/api/v1/extensions/173/user
```

**Rotte vecchie tolte.** Le 71 rotte della REST di prima per queste risorse non esistono più
(chiederle dà la pagina del pannello, mai un 2xx né JSON), e con loro le loro dichiarazioni dei
permessi:
- `/{tenant}/extensions…` (elenco, creazione, dettaglio, modifica, `options`, `pin`,
  `linkable-users`, `user`, `follow-me` e `follow-me/active`, `secretary-filter` e
  `secretary-filter/active`);
- `/{tenant}/hot-desks…`;
- `/{tenant}/trunks…` (con `limit`, `foreign-cli` e `tariff`);
- `/{tenant}/outbound-routes…` (con `rules`, `rules/order`, `fallback`, `record`) e
  `/{tenant}/outbound-routes-refused-identity`;
- `/{tenant}/inbound-routes…` (con `external-class`, `rules`, `rules/order`, `record`);
- `/{tenant}/classes-of-service…`;
- `/{tenant}/schedules…` (con `italian-holidays` e `preview`);
- `/{tenant}/settings/timezone`, `…/language`, `…/smtp`, `…/smtp/test` e `…/email-template`.

La casella vocale dell'interno e le impostazioni delle registrazioni, che il pezzo 7a lasciava sulla
REST di prima, sono passate alla v1 con il pezzo 7b («Applicazioni di chiamata e code (API v1)»).

**Limiti.**
- Un `PATCH` legge, unisce e scrive senza condizione (niente `ETag`/`If-Match`): due `PATCH`
  insieme sulla stessa risorsa possono perdere un campo dell'altro.
- Gli elenchi si filtrano e si paginano in memoria: ogni pagina legge l'elenco intero.
- Le scritture fatte dal pannello e dalla TUI non vanno nell'audit, come prima.
- Cellulari e numeri del follow-me si vedono con `Extensions: Elenco`, senza mascheramento.

## Applicazioni di chiamata e code (API v1)

Dal pezzo 7b della Fase 4 (spec `docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`,
nessuna ADR nuova) audio, IVR, ring group, paging, parcheggio, conferenze, caselle e messaggi
vocali, registrazioni e code stanno nella v1: 64 rotte in nove moduli, con l'OpenAPI in
`/api/v1/openapi.json`, la sessione del pannello o il token di un'applicazione e l'audit con
l'utente o `applicazione:<id>` come attore. Valgono le regole della sezione precedente
(`PATCH` sui soli campi presenti, validati prima di scrivere, al più una rigenerazione per
richiesta, elenchi con `limit` e cursore, errori). Pannello e TUI non cambiano.

| Risorsa | Rotte (sotto `/api/v1`) | Permesso |
|---|---|---|
| Audio | `GET/POST /sounds?q=&origin=`, `GET/PATCH/DELETE /sounds/{name}`, `GET/PUT /sounds/{name}/file` | `Sounds` |
| IVR | `GET/POST /ivrs?q=`, `GET/PATCH/DELETE /ivrs/{name}` | `Ivr` |
| Ring group | `GET/POST /ring-groups?q=&member=`, `GET/PATCH/DELETE /ring-groups/{name}` | `RingGroups` |
| Paging | `GET/POST /page-groups?q=&member=`, `GET/PATCH/DELETE /page-groups/{name}` | `Paging` |
| Parcheggio | `GET/POST /parking-lots?q=`, `GET/PATCH/DELETE /parking-lots/{name}`, `GET /parking-lots/{name}/live` | `Parking` |
| Conferenze | `GET/POST /conference-rooms?q=`, `GET/PATCH/DELETE /conference-rooms/{number}`, `GET …/live`, `POST …/lock`, `…/unlock`, `…/end`, `POST …/participants/{channel}/mute`, `…/unmute`, `…/kick` | `Conferences` |
| Casella dell'interno | `GET/PATCH /extensions/{number}/voicemail` | `Extensions` (Lettura, Scrittura) |
| Caselle e messaggi | `GET /voicemail-boxes?enabled=`, `GET /voicemail-boxes/{number}/messages?folder=`, `GET …/messages/{id}/audio`, `PATCH/DELETE …/messages/{id}` | `Voicemail`; l'audio anche `PersonalData: Lettura` |
| Registrazioni | `GET /recordings?from=&to=&number=&extension=&origin=`, `GET/DELETE /recordings/{id}`, `GET /recordings/{id}/audio` | `CallRecordings` (Lettura; `DELETE` Scrittura) |
| Impostazioni delle registrazioni | `GET/PATCH /settings/recordings`, `GET /settings/recordings/retention-preview?retention_days=` | `CallRecordings` |
| Code | `GET/POST /queues?q=&member=`, `GET/PATCH/DELETE /queues/{number}`, `GET /queues/{number}/live`, `POST /queues/{number}/agents/{extension}/login`, `…/logout`, `…/pause`, `…/resume` | `Queues` (Elenco per elenco e `live`, Lettura per il dettaglio, Scrittura) |

**Forma delle risorse.**
- Ogni risposta ha un tipo v1 proprio (`SoundView`, `IvrView`, `RingGroupView`, `PageGroupView`,
  `ParkingLotView`, `ConferenceRoomView`, `VoicemailBoxView`, `VoicemailMessage`,
  `RecordingView`, `QueueView`), senza gli `_id` dell'archivio. Le date sono RFC 3339 in UTC.
- `PATCH` prende **tutti** i campi della risorsa, liste e oggetti annidati compresi (`options`
  dell'IVR, `members`, `allowed_classes`…): una lista si manda
  intera. Un campo assente resta, `null` toglie un campo facoltativo, `{}` è 422. Non ci sono
  sotto-risorse `PUT`: le impostazioni di una coda sono la coda stessa e stanno nel suo `PATCH`.
- `POST /queues` vuole `number`, `display_name`, `strategy` e `members` come lista JSON (non più
  la stringa con le virgole); le altre opzioni si cambiano con `PATCH`. Elenco e dettaglio della
  coda danno tutti i campi.
- I PIN delle conferenze (`user_pin`, `admin_pin`) e della casella (`pin`) sono stringhe nel
  `PATCH`: assente resta, `null` toglie, una stringa sostituisce. Le risposte hanno solo
  `user_pin_set`, `admin_pin_set` e `pin_set`, mai il valore, né nell'audit né nei log.

**File come corpo grezzo.** Nella v1 non c'è il multipart. Un suono nasce con `POST /sounds`
(JSON: `name`, `description`, `phone_code`), in attesa del file, che arriva con `PUT
/sounds/{name}/file`: il corpo è il file con il suo `Content-Type`, `audio/wav` o `audio/mpeg`
(un altro tipo è 422 su `file`), al più 20 MiB (oltre: 413 `validation` su `file`). Il file si
converte come prima; se non si decodifica la risposta è 422 su `file` con un testo nostro, mai
quello della libreria. `GET /sounds/{name}/file` dà un `audio/wav` (404 se la voce è ancora in
attesa).

```sh
curl -H @intestazioni -H 'Content-Type: application/json' \
  -d '{"name":"benvenuto"}' https://pbx.example/api/v1/sounds
curl -H @intestazioni -H 'Content-Type: audio/wav' -X PUT \
  --data-binary @benvenuto.wav https://pbx.example/api/v1/sounds/benvenuto/file
# Coda con un solo PATCH: audio di benvenuto e attesa massima, una rigenerazione
curl -H @intestazioni -H 'Content-Type: application/json' -X PATCH \
  -d '{"join_sound":"benvenuto","max_wait_s":120}' https://pbx.example/api/v1/queues/800
```

**Comandi: 204.** I sei comandi sulle conferenze (`lock`, `unlock`, `end`, `mute`, `unmute`,
`kick`) e i quattro sugli operatori delle code (`login`, `logout`, `pause`, `resume`) sono
`POST` senza corpo e rispondono 204; lo stato si legge da `…/live`. Non rigenerano la
configurazione. Senza l'applicazione ARI collegata o con AstDB non raggiungibile la risposta è
503 `unavailable`; un canale che non è in quella sala è 404; un interno che non è operatore
della coda è 422 su `extension`.

**Registrazioni a cursore.** `GET /recordings` dà `{"items": [...], "next_cursor": ...}` dal
più recente (`started_at`, poi `id`), con la ricerca fatta nel database: le registrazioni
crescono senza limite e non si paginano in memoria. I filtri `from` e `to` sono istanti RFC 3339;
un valore non valido è 422 sul campo. `GET …/audio` serve il file con `Range` (206, 416 fuori dal
file) e `Content-Disposition: attachment`, e scrive la voce `recording.download` con l'attore.
`GET /settings/recordings` dà `retention_days`, `announce_sound` (`null` = il bip) e
`used_bytes`; l'anteprima della conservazione è una lettura a parte, non un `dry_run`.

**Messaggi vocali per `id`.** Un messaggio si indica solo con il suo `id` (stabile fra
rinumerazioni e spostamenti), mai con l'indice `msgNNNN` né con la cartella. Un `id` che non c'è
è 404; una riga cambiata fra la lettura e l'azione è 409 `conflict`. L'elenco va dal più recente
e ha `folder` (`inbox` o `old`). Il `PATCH` di un messaggio cambia solo la cartella.

**Due permessi per l'audio dei messaggi.** `GET …/messages/{id}/audio` vuole `Voicemail: Elenco`
**e** `PersonalData: Lettura`; senza il secondo permesso la risposta è 403 `forbidden`. Scrive la
voce `voicemail.download` con la casella come soggetto e l'attore della credenziale, mai il
chiamante. Numeri e nomi esterni, nei messaggi e nelle viste `live`, sono completi solo con
`PersonalData: Lettura`, censurati senza. `CallRecordings` e `PersonalData` li concede solo
l'amministratore della piattaforma: un'applicazione legge registrazioni e audio dei messaggi
solo se la piattaforma lo ha deciso. L'audio delle registrazioni vuole solo `CallRecordings:
Lettura`, come nel pannello.

**Errori.** Valgono quelli della sezione precedente più questi:

| Caso | Risposta |
|---|---|
| audio dei messaggi senza `PersonalData: Lettura` | 403 `forbidden` |
| file oltre il limite | 413 `validation` su `file` |
| file di tipo diverso o che non si decodifica | 422 `validation` su `file` |
| audio, IVR, ring group, coda o lotto usati; slot occupati che si vorrebbero togliere | 409 `in_use` con `error.users` |
| riga del messaggio cambiata nel frattempo | 409 `conflict` |
| `Range` fuori dal file | 416 |
| ARI o AstDB non raggiungibili (comandi, operatori, viste `live`) | 503 `unavailable` |

**Rotte interne del pannello.** Sei rotte che il browser apre restano dove stanno, con la sola
sessione e i permessi di prima (con un token danno 401): `GET` e `PUT /{tenant}/sounds/{name}/file`
(lettore e caricamento della libreria), `GET /{tenant}/recordings/{id}/audio` e `…/download`, e
`GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio` e `…/download`. Non
fanno parte della v1 né dell'OpenAPI.

**Rotte vecchie tolte.** Le 60 rotte della REST di prima per queste risorse non esistono più
(chiederle dà la pagina del pannello, mai un 2xx né JSON), con le loro dichiarazioni dei
permessi:
- `/{tenant}/sounds…` (elenco, creazione, dettaglio, modifica);
- `/{tenant}/ivrs…`, `/{tenant}/ring-groups…`, `/{tenant}/page-groups…`;
- `/{tenant}/parking-lots…` (con `live`);
- `/{tenant}/conference-rooms…` (con `live` e i comandi);
- `/{tenant}/extensions/{number}/voicemail`, `/{tenant}/voicemail-boxes`,
  `…/messages` e le rotte di spostamento e cancellazione dei messaggi;
- `/{tenant}/recordings`, `/{tenant}/recordings/{id}`, la cancellazione e
  `/{tenant}/settings/recordings`;
- `/{tenant}/queues…` (con `settings`, `live` e gli operatori).

Con il 7b la REST di configurazione del tenant è chiusa: la configurazione telefonica si fa solo
dalla v1 (e dal pannello e dalla TUI, che usano gli stessi servizi).

**Limiti.**
- Un `PATCH` legge, unisce e scrive senza condizione (niente `ETag`/`If-Match`).
- `null` su un campo obbligatorio vale come assente (come nella v1 di 7a).
- Il `PATCH` della casella vocale scrive in due tempi (casella, poi ripieghi dell'interno): se
  l'interno sparisce nel frattempo la risposta è 404 ma la casella è già scritta.
- Se la rilettura dopo la creazione di una coda fallisce, la risposta è 500 con la coda creata.

## Telefoni e provisioning (API v1)

Dal pezzo 8a della Fase 4 (spec `docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md`,
nessuna ADR nuova) telefoni, catalogo e modelli dei tasti, impostazioni del provisioning e
token, directory per i telefoni, sconosciuti, file personalizzati, firmware del tenant,
provisioning di piattaforma, TFTP e libreria dei firmware stanno nella v1: 40 rotte (27 del
tenant e 13 della piattaforma), con l'OpenAPI in `/api/v1/openapi.json`, la sessione del
pannello o il token di un'applicazione (solo le rotte del tenant) e l'audit con l'utente o
`applicazione:<id>` come attore. Valgono le regole delle sezioni precedenti (`PATCH` sui soli
campi presenti, validati prima di scrivere, una sola voce d'audit, elenchi con `limit` e
cursore, errori). Pannello e TUI non cambiano.

Rotte del tenant (sotto `/api/v1`, permesso `Phones`):

| Risorsa | Rotte | Livello |
|---|---|---|
| Telefoni | `GET/POST /phones?q=&vendor=&model=&extension=`, `GET/PATCH/DELETE /phones/{mac}` | Elenco, Lettura, Scrittura |
| Anteprima | `GET /phones/{mac}/preview` (`text/plain`) | Lettura; il file personalizzato entra solo con Scrittura |
| Tasti del telefono | `GET/PUT /phones/{mac}/keys` | Lettura, Scrittura |
| Catalogo | `GET /phone-models?vendor=&kind=` | Elenco |
| Modelli dei tasti | `GET /phone-templates`, `GET/PUT/DELETE /phone-templates/{vendor}/{model}` | Lettura, Scrittura |
| Impostazioni e token | `GET/PATCH /provisioning`, `POST /provisioning/token` | Lettura (l'URL col token solo con Scrittura), Scrittura |
| Directory | `GET/PATCH /provisioning/directory` | Lettura (token negli esempi solo con Scrittura), Scrittura |
| Sconosciuti | `GET /provisioning/unknown?vendor=`, `DELETE /provisioning/unknown/{mac}` | Lettura, Scrittura |
| File personalizzati | `GET /phone-files?vendor=`, `GET/PUT/DELETE /phone-files/{vendor}/{model}`, `POST …/preview` | Lettura per l'elenco; il resto Scrittura |
| Firmware del tenant | `GET /firmware?vendor=&outdated=`, `PUT /firmware/{vendor}/{model}` | Lettura, Scrittura |

Rotte della piattaforma (sotto `/api/v1/platform`), solo con la **sessione della piattaforma**:
un Bearer o la sessione di un tenant danno 401 `unauthenticated`, e le scritture senza
l'indirizzo del client 403:

| Risorsa | Rotte |
|---|---|
| Provisioning | `GET/PATCH /platform/provisioning` (`public_url`, `sip_host`, `allow_plain_http`) |
| TFTP | `GET/PATCH /platform/tftp` (`enabled`, `port`; la risposta porta lo stato riletto) |
| Libreria dei firmware | `GET /platform/firmware?vendor=&model=`, `GET/PATCH/DELETE /platform/firmware/{id}`, `POST /platform/firmware`, `POST /platform/firmware/check`, `GET /platform/firmware-storage` |
| Predefiniti | `GET /platform/firmware-defaults`, `PUT /platform/firmware-defaults/{vendor}/{model}` (la chiave `version` è obbligatoria, anche `null`) |

**Forma delle risorse.**
- `PATCH` al posto del `PUT` che sostituiva: telefono, impostazioni, directory, provisioning
  di piattaforma, TFTP e voce della libreria. Un campo assente resta, `null` toglie un campo
  facoltativo (compreso `time_format`, che il file dei telefoni allora non scrive), `{}` è 422.
  Il `mac` si indica **nel percorso** (`80:5e:c0:aa:f4:01` o senza due punti) e non si
  cambia: un `mac` nel corpo è 422. Un MAC illeggibile nel percorso è 404.
- Un telefono ha un tipo piatto (`PhoneView`); la voce della libreria usa `id` al posto dello
  `short_id` di prima. Il MAC è unico **per tenant**: lo stesso MAC in un altro tenant è
  permesso, un doppione nello stesso è 409 `conflict`.
- L'anteprima e le risposte con token o sorgenti hanno `Cache-Control: no-store`; password,
  token e testo del file non finiscono mai in log né nell'audit.

**Firmware come corpo grezzo.** `POST /platform/firmware?vendor=&version=&models=&file_name=`
(più `sha256` e `note` facoltativi) prende il file come corpo `application/octet-stream`, letto
in streaming e senza il limite di corpo delle altre rotte: il tetto è quello del servizio
(`Content-Length` oltre il limite: 413 `validation` su `file`). Risponde 201 con la voce.
`POST /platform/firmware/check` accetta la stessa query più `size` e nessun corpo: 204, oppure
lo stesso stato e lo stesso codice che il caricamento darebbe, prima di mandare centinaia di MiB.
Il controllo non scrive e non vuole l'indirizzo del client.

```sh
curl -b cookie-piattaforma -X POST \
  'https://pbx.example/api/v1/platform/firmware/check?vendor=yealink&version=96.86.0.150&models=T54W&file_name=T54W.rom&size=104857600'
curl -b cookie-piattaforma -H 'Content-Type: application/octet-stream' \
  --data-binary @T54W.rom -X POST \
  'https://pbx.example/api/v1/platform/firmware?vendor=yealink&version=96.86.0.150&models=T54W&file_name=T54W.rom'
curl -H @intestazioni -H 'Content-Type: application/json' -X PATCH \
  -d '{"label":"Reception","overrides":{"ringtone":"Ring2"}}' https://pbx.example/api/v1/phones/80:5e:c0:aa:f4:01
```

**Errori.** Valgono quelli delle sezioni precedenti più questi:

| Caso | Risposta |
|---|---|
| tasti non validi (`PUT …/keys`, modello dei tasti) | 422 `validation` con `error.rows` = `[{"module","index","message"}]` |
| file personalizzato non valido | 422 `validation` con `error.rows` = `[{"line","message"}]` |
| MAC già nell'inventario, interno pieno, caricamento in corso, libreria piena | 409 `conflict` (la libreria piena senza `field`) |
| firmware usato da telefoni o scelte | 409 `in_use` con `error.users` |
| versione già presente nella libreria | 422 `validation` su `version` |
| firmware oltre il limite | 413 `validation` su `file` |
| spazio della libreria insufficiente | 507 `insufficient_storage` con il messaggio del servizio |
| render del file occupato (anteprima) | 503 `unavailable` con `Retry-After: 5` |
| query illeggibile | 400 `validation` su `query` |
| valore sconosciuto di un filtro (`vendor`, `kind`, `outdated`) | 422 `validation` sul campo |

**Rotte interne del pannello.** Il browser della pagina dei firmware apre due rotte della
piattaforma che restano dove sono (non fanno parte della v1 né dell'OpenAPI): `POST
/platform/firmware` (caricamento con `XmlHttpRequest`) e `POST /platform/firmware/check`. Vogliono
la sola sessione della piattaforma e l'indirizzo del client; un Bearer dà 401.

**Rotte vecchie tolte.** Le 36 rotte della REST di prima non esistono più (chiederle dà la
pagina del pannello o 404, mai un 2xx né JSON), con le loro dichiarazioni dei permessi:
- tenant (27): `/{tenant}/phones` (elenco, creazione), `/phones/models`, `/phones/{mac}`
  (lettura, `PUT`, `DELETE`), `…/preview`, `…/keys` (lettura e `PUT`);
  `/{tenant}/phone-templates` (elenco e `GET/PUT/DELETE …/{vendor}/{model}`);
  `/{tenant}/provisioning` (`GET`, `PUT`), `…/token`, `…/directory` (`GET`, `PUT`),
  `…/unknown` e `…/unknown/{mac}`; `/{tenant}/phone-files` (elenco, `GET/PUT/DELETE
  …/{vendor}/{model}`, `…/preview`); `/{tenant}/firmware` e `PUT …/{vendor}/{model}`;
- piattaforma (9): `GET/PUT /platform/provisioning`, `GET/PUT /platform/tftp`, `GET
  /platform/firmware`, `GET /platform/firmware/defaults`, `PUT
  /platform/firmware/defaults/{vendor}/{model}`, `PUT` e `DELETE /platform/firmware/{short_id}`.

Con l'8a la REST del tenant è chiusa: la configurazione telefonica e del provisioning si fa
solo dalla v1 (e dal pannello e dalla TUI, che usano gli stessi servizi). Restano senza REST
l'approvazione dei trunk per IP e la gestione dei tenant dalla piattaforma.

**Limiti.**
- Un `PATCH` legge, unisce e scrive senza condizione (niente `ETag`/`If-Match`): due `PATCH`
  concorrenti su campi diversi possono sovrascriversi.
- `null` su `vendor`, `model`, `transport` ed `expansion_modules` del `PATCH` di un telefono
  vale come assente.
- Il cursore degli elenchi di sconosciuti, file e firmware è la posizione: un elemento
  aggiunto o tolto fra due pagine può spostarla di uno.
- `PATCH` delle impostazioni con `time_format: null`: se la rimozione fallisce dopo il
  salvataggio il client riceve 500 con gli altri campi già scritti; un nuovo tentativo converge.
- La sezione 16s (TFTP) è convertita ma non provata sul codice di 8a: va rifatta dopo un
  riavvio sul kernel dei moduli installati.

## Sicurezza, backup e SIP TLS (API v1)

Dal pezzo 8b della Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-platform-b-design.md`,
nessuna ADR nuova) reti fidate e bloccate, accesso ai servizi, blocchi, eventi del rilevamento,
regole, controllo dell'hardening, backup e ripristino e SIP TLS stanno nella v1: 26 rotte JSON
sotto `/api/v1/platform`, più la pagina della documentazione (sotto). Solo la **sessione della
piattaforma**: un Bearer o la sessione di un tenant danno 401 `unauthenticated`, una scrittura
senza l'indirizzo del client 403 `forbidden`. L'OpenAPI è in `/api/v1/openapi.json` (tag
`platform`), l'audit è quello di sempre (le stesse voci di `platform_audit`, con
l'amministratore della sessione e l'IP). Valgono le regole delle sezioni precedenti (`PATCH`
sui soli campi presenti, validati prima di scrivere, `{}` e `null` 422, elenchi con `limit` e
cursore, errore unico). Pannello e TUI non cambiano; con l'8b **la REST di prima non esiste
più**: le 20 rotte `/platform/security/…`, `/platform/backup/…` e `/platform/sip-tls/…` sono
tolte (chiederle dà la pagina del pannello o 404, mai un 2xx né JSON) e il router vecchio è
cancellato (187 rotte tolte nella Fase 4).

**Firewall.** `/api/v1/platform/…` conta come «web della piattaforma», come `/platform/…`: con
`web_piattaforma: solo_fidate` queste rotte sono chiuse (403) a chi il pannello della
piattaforma rifiuta. Uno script che oggi gestisce la piattaforma dalla v1 da una rete non fidata
smette di funzionare: è voluto. `/api/v1/docs` resta «web del tenant».

| Risorsa | Rotte (sotto `/api/v1/platform/security`) |
|---|---|
| Reti | `GET/POST /networks?zone=&implicit=`, `GET/DELETE /networks/{network}` |
| Accesso | `GET/PATCH /access` (`sip`, `web_tenant`, `web_platform`, `provisioning`: `tutti` o `solo_fidate`) |
| Blocchi | `GET/POST /bans?history=&scope=`, `GET/DELETE /bans/{id}` |
| Eventi | `GET /events?source=&outcome=&ip=` |
| Regole | `GET/PATCH /rules` (`sip_password`, `sip_scan`, `web_login`, `prov_scan`, `ban_base_s`, `ban_max_s`, `repeat_memory_s`) |
| Controllo | `GET /check` (la checklist dell'hardening: `id`, `level`, `title`, `remedy`) |

| Risorsa | Rotte (sotto `/api/v1/platform/backup`) |
|---|---|
| Stato | `GET /backup` (`recovery_key_saved`, `last_run`, `next_run_at`, `disabled`) |
| Impostazioni | `GET/PATCH /settings` (`scheduled`, `time` `HH:MM`, `keep` 1-90, `include_voicemail`) |
| Esecuzione | `POST /run` |
| File | `GET /files?kind=`, `GET/DELETE /files/{name}`, `GET /files/{name}/file` (download) |
| Ripristino | `POST /files/{name}/restore` con `{"tenant": "slug"}` |

| Risorsa | Rotte (sotto `/api/v1/platform/sip-tls`) |
|---|---|
| Stato e accensione | `GET /sip-tls`, `PATCH /sip-tls` con `{"enabled": bool, "confirm_restart"?: bool}` |
| Ricarica | `POST /sip-tls/reload` |

**Forma delle risorse.**
- `PATCH` al posto dei `PUT` che sostituivano (accesso, regole, impostazioni dei backup, SIP
  TLS). Il `PATCH` dell'accesso non rimette più a `tutti` i campi assenti: restano com'erano. Le
  regole annidate (`sip_password`, …) si sostituiscono intere. `PATCH /sip-tls` vuole `enabled`
  (`{}` o il solo `confirm_restart` è 422 su `enabled`); `confirm_restart` è la conferma del
  riavvio di Asterisk che lo spegnimento chiede, non un campo della risorsa.
- Nomi in inglese per percorsi e campi, valori del dominio come sono (`fidata`, `bloccata`,
  `tutti`, `solo_fidate`, `sip`, `web`, `contato`, `ignorato_fidato`, `pianificato`, `manuale`,
  `prima_del_ripristino`, …); date RFC 3339 in UTC. Un valore del dominio sconosciuto in un
  corpo o in un filtro è 422 sul campo.
- Le reti hanno una sola collezione: prima le salvate (`implicit: false`), poi le zone
  implicite (loopback, host dei trunk approvati: `implicit: true`, `reason`), che si leggono ma
  non si tolgono (`DELETE` 404). Il CIDR sta nel percorso con la barra codificata, per esempio
  `…/networks/198.51.100.0%2F24`; una rete illeggibile è 404. Nessun `PATCH` della rete: per
  cambiare zona o nota si toglie e si rimette.
- Un blocco ha `id` (esadecimale), `ip`, `rule`, `scope`, `started_at`, `ends_at`,
  `repeat_count`, `created_by` (`null` per il rilevamento) e `active`. `POST /bans` vuole `ip` e
  `duration_s` (60 s - 30 giorni); un IP fidato è 422 su `ip`. `GET /bans/{id}` legge anche un
  blocco finito negli ultimi 30 giorni; `DELETE` toglie solo un blocco attivo.
- Gli eventi hanno `seq` crescente (riparte con il processo), e il **cursore** è il `seq`
  dell'ultimo evento della pagina: la pagina dopo ha gli eventi con `seq` minore, anche mentre
  ne arrivano di nuovi. Un cursore uscito dall'anello (al più 500 eventi) dà la pagina vuota.
  Mai un AccountID né un token.
- **Anti-chiusura**: una rete, un `PATCH` dell'accesso o un blocco che escluderebbe l'indirizzo
  della richiesta dal pannello della piattaforma è 409 `conflict` con l'IP nel messaggio.
- **Backup**: `POST /run` non vuole un corpo e risponde 202 con `{"name"}` e `Location:
  /api/v1/platform/backup/files/{name}`; il file compare quando è scritto. Un backup o un
  ripristino già in corso è 409 `conflict` (anche per `DELETE`). Il **download** è un corpo in
  streaming `application/octet-stream` con `Content-Length`, `Content-Disposition: attachment`
  e `Cache-Control: no-store`; scrive `backup.download` nell'audit. Il **ripristino** di un
  tenant resta aperto per tutto il ripristino e risponde 200 con `{tenant, name,
  safety_backup, warnings}`; tenant non valido o assente dal backup 422 su `tenant`, migrazioni
  sconosciute 422 su `migrations`, backup illeggibile (archivio o chiave) 422 su `name` con un
  testo fisso, spazio insufficiente 507 `insufficient_storage`. Un nome di backup non valido è
  422 su `name`. La risposta non porta mai la chiave di recupero (solo `recovery_key_saved`),
  né un testo della libreria di cifratura o di MongoDB.
- **SIP TLS**: la risorsa non porta mai la chiave né il PEM. Spegnere con tenant che usano il
  TLS è 409 `in_use` (`users` = slug, `rows` = `[{tenant, extensions, phones, trunks}]`);
  spegnere senza `confirm_restart: true` è 409 `restart_required`; nessuna fonte del
  certificato 422; riavvio non confermato in tempo 503 `unavailable`; rigenerazione o
  installazione non riuscita 500 `operation_failed` con un messaggio fisso.

**Codici nuovi.** `operation_failed` (500: un'operazione lunga non riuscita, con un messaggio
nostro che dice cosa è successo e cosa resta da fare) e `restart_required` (409). Sono aggiunte
compatibili, elencate nell'OpenAPI; chi ignora i codici nuovi li tratta come `internal` e
`conflict`. Vale in tutta la v1, e `LockOut` ha ora un messaggio con l'IP in ogni risposta.

```sh
# elenco delle reti, poi una rete fidata nuova (la barra del CIDR va codificata nel percorso)
curl -b cookie-piattaforma 'https://pbx.example/api/v1/platform/security/networks'
curl -b cookie-piattaforma -X POST -H 'Content-Type: application/json' \
  -d '{"network": "198.51.100.0/24", "zone": "fidata", "note": "sede"}' \
  'https://pbx.example/api/v1/platform/security/networks'
curl -b cookie-piattaforma -X DELETE \
  'https://pbx.example/api/v1/platform/security/networks/198.51.100.0%2F24'

# un backup a richiesta e il suo download
curl -b cookie-piattaforma -X POST -i 'https://pbx.example/api/v1/platform/backup/run'
curl -b cookie-piattaforma -o backup.yggbak \
  'https://pbx.example/api/v1/platform/backup/files/yggdrasil-20261213-020000-manuale.yggbak/file'
```

**Rotta interna del pannello.** Il link «Scarica» della pagina dei backup apre
`GET /platform/backup/file/{nome}` con la sola sessione della piattaforma (un Bearer è 401, le
risposte d'errore restano testo semplice per il browser): resta dove sta, accanto alle due dei
firmware, e fa lo stesso streaming della v1.

**Rotte vecchie tolte.** Le 20 rotte della REST di prima non esistono più:
- sicurezza (12): `GET/POST /platform/security/networks`, `DELETE …/networks/{network}`,
  `GET/PUT …/access`, `GET/POST …/bans`, `DELETE …/bans/{id}`, `GET …/events`, `GET/PUT
  …/settings`, `GET …/check`;
- backup (5): `GET /platform/backup`, `PUT …/impostazioni`, `POST …/esegui`, `DELETE
  …/file/{nome}`, `POST …/file/{nome}/ripristina` (il `GET …/file/{nome}` resta, come rotta
  del pannello);
- SIP TLS (3): `GET/PUT /platform/sip-tls`, `POST …/reload`.

Con l'8b la REST è chiusa del tutto: tenant e piattaforma si gestiscono dalla v1 (e dal
pannello e dalla TUI, che usano gli stessi servizi). Restano senza v1 l'approvazione dei trunk
per IP e la gestione dei tenant dalla piattaforma.

**Limiti.**
- Il cursore delle reti è la posizione: se una rete sparisce fra due pagine se ne può saltare
  una.
- Due `PATCH` concorrenti delle impostazioni dei backup possono perdere una modifica (nessun
  `ETag`; un solo amministratore, nessun danno ai dati).
- `"note": null` nella creazione di una rete vale assente, mentre `"scope": null` in un blocco
  è 422.
- La sezione 16s (TFTP) è convertita ma non provata: va rifatta dopo un riavvio sul kernel dei
  moduli installati.

**Reti dei webhook.** Dal pezzo 9 la piattaforma decide quali reti interne i webhook dei tenant
possono raggiungere (le loro consegne escono solo verso indirizzi pubblici in HTTPS, vedi
«Webhook»): `GET` e `PUT /api/v1/platform/webhook-networks`, con la sola sessione della
piattaforma (il `PUT` vuole anche l'indirizzo del client), nel pannello la scheda «Reti interne
raggiungibili dai webhook» della pagina della sicurezza e nella TUI la schermata della sicurezza.
Il `PUT` sostituisce l'elenco intero (al più 50 voci, vuoto = tutte chiuse, che è il predefinito):
`{"networks": [{"network": "192.168.10.0/24", "tenants": ["acme"]}]}`, dove `tenants` è `null` per
tutti i tenant o un elenco non vuoto di slug esistenti. Ogni rete deve stare **tutta** nelle
classi interne (`10.0.0.0/8`, `192.168.0.0/16`, `100.64.0.0/10`, …): una rete pubblica o che tocca
loopback, link-local o multicast è 422 su `networks` («una rete pubblica è già raggiungibile» o
«questa rete non si apre mai»), come i doppioni e gli slug sconosciuti; i bit dell'host del CIDR
si azzerano come per le reti della sicurezza. Vale dalla connessione successiva, e togliere una
rete svuota anche il pool delle connessioni già aperte: i tentativi verso di essa falliscono con
`blocked_address`. L'elenco è nel documento `webhooks` di `platform_config` (nel backup della
piattaforma) e ogni cambio scrive `webhooks.networks.set` nell'audit della piattaforma con le
reti e i tenant.

```sh
curl -b cookie-piattaforma https://pbx.example/api/v1/platform/webhook-networks
curl -b cookie-piattaforma -X PUT -H 'Content-Type: application/json' \
  -d '{"networks": [{"network": "192.168.10.0/24", "tenants": ["acme"]}]}' \
  https://pbx.example/api/v1/platform/webhook-networks
```

## Documentazione dell'API (`/api/v1/docs`)

`GET /api/v1/docs` serve la pagina interattiva dell'OpenAPI, con il tema del pannello (chiaro e
scuro). È pubblica come `/api/v1/openapi.json` (nessun dato della richiesta nella pagina) e sta
nel pannello, nell'intestazione della pagina «Applicazioni», con il link «Documentazione
dell'API». La pagina è [Scalar](https://github.com/scalar/scalar) `@scalar/api-reference` 1.88.0,
**self-hosted**: il bundle (4,8 MB) sta nel binario, in `crates/yggdrasil-server/vendor/scalar/`,
e non si carica nulla da fuori (nessun CDN, nessun font esterno, nessun proxy di Scalar, nessuna
telemetria). Si aggiorna con `packaging/dev/vendor-scalar.sh <versione> <sha256 del tarball>`
sulla macchina di sviluppo.

Per provare una rotta: «Authentication» → Bearer, incollare il token di un'applicazione e
«Send». Il token resta solo nella memoria della pagina (mai in `localStorage`) e le richieste
partono sempre **senza cookie**, anche con la sessione del pannello aperta nello stesso
browser: la pagina prova ciò che vedrebbe un'integrazione. Le richieste vanno solo all'origine
della pagina. La CSP è `default-src 'none'; script-src 'self'; style-src 'self'
'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors
'none'; base-uri 'none'; form-action 'none'`: nessuno script in linea e nessun `unsafe-eval`.

La pagina serve tre file con nome fisso (`scalar-<versione>.js` con cache lunga immutabile,
`docs-<versione>.js` e `docs-<versione>.css` con `no-cache`); ogni altro nome è 404 `not_found`.

**Licenze di terze parti.** Scalar è MIT (copyright Scalar): il testo è in
`crates/yggdrasil-server/vendor/scalar/LICENSE`, con le note delle dipendenze incluse nel bundle
in `THIRD_PARTY_NOTICES`, e `SHA256SUMS` e `VERSION` fissano ciò che è nel repository. Il
repository non ha un file `NOTICE`: questa riga è l'elenco.

## Rubrica sui telefoni: URL e JSON

Base `{public_url}/_prov/{token}` (l'URL di provisioning del tenant), `{mac}` di 12 cifre
esadecimali, `{elenco}` fra `interni`, `rubrica` e `personali`. Ogni formato si serve solo ai
telefoni del suo produttore; il JSON a ogni telefono in inventario.

| Produttore | URL |
|---|---|
| Yealink | `…/dir/{mac}/yealink-{elenco}.xml` (un URL per elenco) |
| Snom | `…/dir/{mac}/snom-tbook.xml` (rubrica locale, sostituita); `…/dir/{mac}/snom-menu.xml`, `…/dir/{mac}/snom-dir-{elenco}.xml?q=&page=`, `…/dir/{mac}/snom-search-{elenco}.xml` (minibrowser) |
| Grandstream | `…/dir/{mac}/phonebook.xml` |
| Fanvil | `…/dir/{mac}/fanvil.xml` (da inserire a mano nel telefono) |
| Poly | `…/{mac}-directory.xml` |
| tutti | `…/dir/{mac}/directory.json?list=interni\|rubrica\|personali\|tutte&q=&page=` |

Schema del JSON (pagine di 200 voci; `version` cresce solo con modifiche incompatibili;
nessuna email, nota o id):

```json
{
  "version": 1,
  "list": "tutte",
  "page": 0,
  "page_size": 200,
  "total": 1,
  "truncated": false,
  "entries": [
    {
      "list": "rubrica",
      "name": "Studio Bianchi",
      "first_name": "",
      "last_name": "Bianchi",
      "company": "Studio Bianchi",
      "numbers": [
        {"type": "ufficio", "dial": "027654321"},
        {"type": "cellulare", "dial": "3331234567"}
      ]
    }
  ]
}
```

`type` vale `interno`, `ufficio`, `cellulare`, `casa`, `fax` o `altro`; `dial` è il numero da
comporre (nazionale per il Paese del tenant, `00…` per gli altri, più il prefisso per l'esterno
del tenant sui numeri esterni). `total` conta le voci dopo il limite e la ricerca; `truncated`
dice se il limite ha tagliato qualcosa. Impostazioni, ricerca, limiti, chiavi per produttore,
contatti personali e template: `packaging/README.md`, «Rubrica sui telefoni».

## Requisiti

- Linux x86_64 con systemd oppure OpenRC (nessun supporto macOS né ARM64 per ora).
- Un MongoDB raggiungibile, con autenticazione e un utente dedicato: `docs/mongodb.md`.
- Per la build: Rust (edizione 2024) e Docker (la build del sito della UI e i test di
  installazione girano in container; il prodotto non usa container).

## Installazione

Dalla pagina della release si scarica `install.sh`, lo si **legge**, poi lo si esegue da root
con l'URI di MongoDB nell'ambiente (mai `curl … | bash`):

```bash
IFS= read -rs MONGODB_URI
export MONGODB_URI
./install.sh
unset MONGODB_URI
```

Requisiti di dettaglio, parametri, aggiornamento, primo avvio e verifica delle firme:
`packaging/README.md`.

## Sviluppo

```bash
# Sito della UI (WASM + CSS) in container: va rifatto dopo ogni modifica a crates/yggdrasil-ui,
# prima di cargo test/clippy (il server lo incorpora nel binario).
packaging/ui/build-site.sh

cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Demo locale in Docker con dati d'esempio (pannello su `http://localhost:8090`):

```bash
packaging/dev/run-demo.sh build
packaging/dev/run-demo.sh start
packaging/dev/run-demo.sh seed
packaging/dev/run-demo.sh tui    # TUI nel container
```

Credenziali della demo: tenant `demo`, utente `mrossi`; piattaforma `admin`; password
`password123` (solo sviluppo).

## Struttura

| Percorso | Contenuto |
|---|---|
| `crates/yggdrasil-server` | servizio `yggdrasil`: HTTP/TLS, pannello web, API, canale della TUI |
| `crates/yggdrasil-ui` | pannello web Leptos e componenti rust-ui |
| `crates/yggdrasil-tui` | TUI di amministrazione (ratatui) |
| `crates/yggdrasil-telephony` | dominio telefonico, generazione della configurazione, CDR |
| `crates/yggdrasil-asterisk-supervisor`, `crates/yggdrasil-ari` | ciclo di vita di Asterisk e client ARI |
| `crates/yggdrasil-auth`, `crates/yggdrasil-acl`, `crates/yggdrasil-db` | utenti, permessi, MongoDB e migrazioni |
| `crates/yggdrasil-updater`, `crates/yggdrasil-tools` | aggiornamento e firma degli artefatti |
| `asterisk-build/` | build riproducibile e firmata di Asterisk |
| `packaging/` | build di release, `install.sh`, test di installazione, demo |
| `docs/` | kickoff, roadmap, decisioni (ADR), spec e piani, stato del lavoro |

## Documentazione

- `docs/roadmap.md`: fasi e stato.
- `docs/progress/STATE.md`, `docs/progress/JOURNAL.md`: stato corrente e diario delle decisioni.
- `docs/progress/DECISIONS.md`: ADR.
- `packaging/README.md`: build, installazione, servizio, TUI, rilascio, sicurezza.

## Ringraziamenti e crediti

Yggdrasil PBX esiste grazie al lavoro di molti progetti aperti. Grazie a tutti loro e a chi li
mantiene.

| Progetto | A cosa serve qui | Licenza |
|---|---|---|
| [Asterisk](https://www.asterisk.org/) | il motore telefonico, supervisionato dal servizio e pilotato via ARI | GPL-2.0 (con eccezioni) |
| [RustPython](https://github.com/RustPython/RustPython) | l'interprete Python degli script, in `muspell` | MIT |
| [CPython](https://www.python.org/) (libreria standard) | i sorgenti Python congelati dentro `muspell` | PSF License 2.0 |
| [QuickJS-NG](https://github.com/quickjs-ng/quickjs) e [rquickjs](https://github.com/DelSkayn/rquickjs) | l'interprete JavaScript degli script | MIT |
| [malachite](https://github.com/mhogrefe/malachite) | numeri grandi di RustPython, collegato staticamente in `muspell` | LGPL-3.0 |
| [mt19937](https://github.com/RustPython/mt19937) | generatore di numeri casuali di RustPython | BSD a tre clausole |
| [Landlock](https://landlock.io/) e seccomp (kernel Linux), con i crate [landlock](https://github.com/landlock-lsm/rust-landlock) e [seccompiler](https://github.com/rust-vmm/seccompiler) | l'isolamento dei processi `muspell` | GPL-2.0 (kernel); MIT o Apache-2.0 (crate) |
| [Leptos](https://leptos.dev/) | il pannello web | MIT |
| [rust-ui](https://rust-ui.com/) | i componenti del pannello | MIT |
| [ratatui](https://ratatui.rs/) e crossterm | la TUI di amministrazione | MIT |
| [axum](https://github.com/tokio-rs/axum) e [tokio](https://tokio.rs/) | server HTTP e runtime asincrono | MIT |
| [MongoDB](https://www.mongodb.com/) e il suo [driver Rust](https://github.com/mongodb/mongo-rust-driver) | i dati di piattaforma e dei tenant | SSPL (server); Apache-2.0 (driver) |
| [tokio-postgres](https://github.com/rust-postgres/rust-postgres) | il driver PostgreSQL dei database degli script | MIT o Apache-2.0 |
| [mysql_async](https://github.com/blackbeam/mysql_async) | il driver MySQL e MariaDB dei database degli script | MIT o Apache-2.0 |
| [tiberius](https://github.com/prisma/tiberius) | il driver SQL Server dei database degli script | MIT o Apache-2.0 |
| [fast-socks5](https://github.com/dizda/fast-socks5) | il client SOCKS5 del driver MongoDB, verso il ponte controllato dei database degli script | MIT |
| [utoipa](https://github.com/juhaku/utoipa) | la specifica OpenAPI della v1 | MIT o Apache-2.0 |
| [Scalar](https://github.com/scalar/scalar) | la documentazione interattiva dell'API (`/api/v1/docs`) | MIT |
| [JsSIP](https://jssip.net/) | il telefono nel browser | MIT |
| [SIPp](https://sipp.sourceforge.net/) | i test end-to-end di telefonia | GPL-2.0 |
| [Symphonia](https://github.com/pdeljanov/Symphonia) | decodifica degli audio WAV e MP3 | MPL-2.0 |
| [rubato](https://github.com/HEnquist/rubato) | ricampionamento degli audio | MIT |
| [age](https://github.com/str4d/rage) | cifratura dei backup | MIT o Apache-2.0 |
| [rustls](https://github.com/rustls/rustls), [reqwest](https://github.com/seanmonstar/reqwest) e [lettre](https://lettre.rs/) | TLS, client HTTP e invio delle email | Apache-2.0 o MIT |
| [serde](https://serde.rs/), [jiff](https://github.com/BurntSushi/jiff), [minijinja](https://github.com/mitsuhiko/minijinja), [regex](https://github.com/rust-lang/regex) e [argon2](https://github.com/RustCrypto/password-hashes) | serializzazione, date, template, espressioni regolari e hash delle password | MIT o Apache-2.0 |

L'elenco non è completo: ogni crate del grafo di dipendenze ha la sua licenza, riportata nel
`Cargo.lock` e nei suoi sorgenti. Le licenze e gli avvisi dei componenti che richiedono di
essere riprodotti nelle distribuzioni binarie (`malachite`, `mt19937`, la libreria standard di
Python) sono in `licenses/THIRD-PARTY.md`, insieme ai testi `LGPL-3.0`, `GPL-3.0` e `PSF-LICENSE`,
dentro ogni tarball di release e nella cartella di ogni versione installata (sorgenti in
[`packaging/licenses/`](packaging/licenses/)).

**malachite (LGPL-3.0).** È collegato staticamente in `muspell`. Il sorgente completo di Yggdrasil,
con `Cargo.lock`, è pubblico: chi vuole sostituire `malachite` con una versione modificata può
ricostruire `muspell` e il tarball con `packaging/build-release.sh`.

## Licenza

[MIT](LICENSE).

### Componenti di terze parti

Il binario `yggdrasil` include **Symphonia 0.6.1** (crate `symphonia`, `symphonia-core`,
`symphonia-bundle-mp3`, `symphonia-codec-pcm`, `symphonia-format-riff`, `symphonia-metadata`),
usato senza modifiche per decodificare WAV e MP3, distribuito con licenza
[Mozilla Public License 2.0](https://www.mozilla.org/MPL/2.0/). Come chiede la sezione 3.2(a)
della licenza, il codice sorgente di questi componenti si può ottenere da
<https://github.com/pdeljanov/Symphonia> e dai pacchetti pubblicati su
<https://crates.io/crates/symphonia/0.6.1>. Il resto di Yggdrasil resta sotto licenza MIT.

Il pannello serve **JsSIP 3.10.10** (MIT, copyright Versatica) per il telefono nel browser; i
dettagli e le dipendenze del bundle sono nella sezione «Telefono nel browser».

Suoni di sistema e musica d'attesa nel tarball di Asterisk: CC BY-SA 3.0, autori e file di
licenza in [`asterisk-build/README.md`](asterisk-build/README.md).
