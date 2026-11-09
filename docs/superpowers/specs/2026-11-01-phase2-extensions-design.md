# Interni avanzati (Fase 2, pezzo 1) — design

Data: 2026-11-01. Stato: bozza con le risposte dell'utente (TUI subito, hot desking anche dal
pannello), da approvare.

## Perché

Fase 2, "applicazioni core" (`docs/kickoff.md` §15, `docs/roadmap.md`), divisa in sette pezzi
nell'ordine del catalogo funzionale (`docs/feature-catalog.md`), deciso dall'utente il
2026-11-01 ("segui la tabella di marcia e procedi in ordine"):

1. **Interni avanzati** (catalogo §1) — questa spec.
2. Instradamento: condizioni orarie e festività, failover multi-trunk, scelta del trunk (§2).
3. Applicazioni di chiamata: IVR, ring group, follow-me, parcheggio, paging, segretaria (§3).
4. Voicemail e conferenze (§4).
5. Registrazioni e esportazione del registro chiamate (§5).
6. Sicurezza: firewall applicativo e intrusion detection (§9).
7. Backup e ripristino (§11).

Dal §1 del catalogo restano fuori, per decisione della roadmap: il provisioning dei telefoni
(Fase 3) e presenza/BLF via WebSocket (Fase 4).

## Obiettivo

Tre funzioni sugli interni di un tenant, gestibili dalla UI web e dalla TUI (risposta
dell'utente del 2026-11-01: la TUI le riceve in questo pezzo), con il percorso delle chiamate sempre deciso dal dialplan generato:

1. **Classi di servizio** (Class of Service / ACR): quali rotte in uscita può usare un interno.
2. **Più dispositivi e numero unico** (forking / Single Number Reach): un interno squilla su
   più telefoni registrati e, se configurato, anche su un numero esterno (cellulare).
3. **Hot desking**: su un telefono condiviso un utente entra con il suo numero di interno e un
   PIN, e da quel momento il telefono si comporta come il suo interno.

## Stato di partenza (verificato sul codice il 2026-11-01)

- `Extension` (`crates/yggdrasil-telephony/src/extension.rs`): numero, nome, credenziali SIP,
  CallerID in uscita facoltativo. Un endpoint PJSIP per interno, `max_contacts = 1`,
  `context = tenant-{slug}`.
- `config_gen.rs`: `[tenant-{slug}]` contiene `exten` per ogni interno e coda e un `include`
  per ogni rotta in uscita (`tenant-{slug}-out_{priorità}`): **ogni interno può usare ogni
  rotta**.
- Decisione della Fase 1 (spec `2026-10-17-phase1-calls-design.md`): il percorso è deciso dal
  dialplan generato, ARI serve in osservazione (registro chiamate, chiamate attive). Il reload
  della configurazione non fa cadere le chiamate.
- Registro chiamate: i passaggi arrivano da `UserEvent(YggStep,…)` nel dialplan
  (`crates/yggdrasil-server/src/cdr/collector.rs`); il formato accoglie nuovi tipi di passaggio.
- RBAC: `Module::{Extensions, Trunks, Queues, Routes, Cdr, …}` con livelli
  Nessuno/Elenco/Lettura/Scrittura (`crates/yggdrasil-acl`).
- Nessun file audio di Asterisk installato (i prompt arriveranno con la voicemail, pezzo 4).

## Decisioni

### 1. Classi di servizio

- Nuova entità per tenant **classe di servizio**: nome (identificatore come gli altri),
  descrizione facoltativa, elenco delle rotte in uscita permesse (per nome).
- L'interno ha un campo facoltativo `class_of_service`. **Assente = tutte le rotte**, come
  oggi: nessuna migrazione, nessun cambiamento per gli interni esistenti.
- Dialplan: un context per classe, `tenant-{slug}-cos_{classe}`, che include il context
  interno del tenant (interni, code, codici di servizio) e solo le rotte permesse; l'endpoint
  dell'interno usa quel context. Gli interni senza classe restano su `tenant-{slug}` con tutte
  le rotte. I nomi generati seguono le regole anti-collisione esistenti (identificatori senza
  `-`, slug senza `_`).
- Una rotta cancellata o rinominata sparisce dalle classi che la citavano (come le rotte
  orfane di oggi: saltata con un `warn` in generazione, e la UI mostra la classe senza quella
  rotta). Una classe usata da interni non si cancella: errore con l'elenco degli interni (come
  il trunk usato da rotte).
- Una chiamata a un numero non permesso dalla classe finisce come oggi un numero senza rotta
  (nessuna rotta corrisponde); nel registro chiamate compare come chiamata fallita.
- Permessi: le classi si gestiscono con `Routes: Scrittura` e si vedono con `Routes: Elenco`;
  assegnare la classe a un interno richiede `Extensions: Scrittura` (la pagina dell'interno
  mostra i nomi delle classi a chi può scrivere l'interno).

### 2. Più dispositivi e numero unico

- **Più telefoni sullo stesso interno**: campo `max_devices` (1–5, default 1) che diventa
  `max_contacts` dell'aor; i telefoni si registrano con le stesse credenziali e squillano
  insieme per le chiamate dirette all'interno. Le chiamate attive e il registro chiamate
  continuano a riferirsi all'interno. Correzione del Task 7 (vedi "Scostamenti decisi in
  esecuzione"): `Dial(PJSIP/{slug}-{numero})` raggiunge un solo contatto, quindi il dialplan
  chiama un canale per contatto; le code restano su un solo telefono per membro.
- **Numero unico** (squillo anche sul cellulare): campo facoltativo `mobile` con numero
  esterno (stesse regole di validazione dei numeri composti) e modalità: `insieme`
  (squilla subito con i telefoni) oppure `dopo N secondi` (5–60). La chiamata al cellulare
  esce come se la componesse l'interno stesso: dal context della sua classe di servizio (se
  la classe non permette una rotta per quel numero, il cellulare non squilla e un `warn`
  compare in generazione e nella pagina dell'interno), con il CallerID dell'interno.
- Il cellulare squilla solo per le chiamate rivolte all'interno (dirette, da rotta in entrata,
  non dalle code: una coda che fa squillare il cellulare di un agente occuperebbe una linea
  esterna per ogni chiamata in coda).
- Registro chiamate: lo squillo del cellulare è un passaggio `ring` con il numero esterno
  (censurato come gli altri numeri esterni per chi non ha `PersonalData`), così si vede chi ha
  risposto.

### 3. Hot desking

- Un interno può essere segnato **postazione condivisa** (`hot_desk = true`): è il telefono
  fisico condiviso. Ogni interno che può accedere ha un **PIN di accesso** (4–8 cifre),
  impostato da chi ha `Extensions: Scrittura`; senza PIN l'interno non può accedere.
- Dal telefono condiviso: `*11` → numero di interno → PIN → accesso; `*12` → uscita. Senza
  file audio i passaggi sono guidati da toni (`Playtones`/`Read` con indicazioni) — scelta
  provvisoria, i prompt vocali arrivano con il pezzo 4.
- Mentre l'utente X è dentro la postazione P:
  - le chiamate a X squillano anche su P (insieme ai telefoni di X e al suo cellulare, se
    configurati);
  - le chiamate fatte da P escono come X: CallerID di X, classe di servizio di X, e nel
    registro chiamate il chiamante è X (con la postazione indicata nel percorso).
- **Accesso anche dal pannello** (risposta dell'utente del 2026-11-01): chi ha
  `Extensions: Scrittura` può far entrare un interno in una postazione (e farlo uscire) dalla
  UI web e dalla TUI, senza PIN; `yggdrasil` scrive AstDB via ARI (canale `Local` verso il dialplan) e poi MongoDB, con le stesse
  regole dell'accesso da telefono.
- Un utente può essere dentro una sola postazione: un nuovo accesso altrove sposta l'utente. Un
  nuovo accesso su P di un altro utente fa uscire il precedente. La UI mostra chi occupa ogni
  postazione e permette a chi ha `Extensions: Scrittura` di liberarla.
- **Stato a runtime in Asterisk, specchio in MongoDB** (mia scelta, dopo il builder check):
  - Nessun reload a ogni accesso. Il dialplan di `*11`, verificato il PIN, scrive l'occupazione
    in AstDB (`ygg/{slug}/hotdesk/{postazione}` = interno, `ygg/{slug}/at/{interno}` =
    postazione; AstDB resta su disco anche se Asterisk si riavvia) ed emette
    `UserEvent(YggHotDesk,…)`; `yggdrasil` lo riceve via ARI e aggiorna lo specchio in MongoDB
    (per UI, API e TUI). Così l'accesso funziona anche se `yggdrasil` in quel momento è giù.
  - AstDB fa fede per l'instradamento. All'avvio `yggdrasil` riallinea MongoDB da AstDB;
    "libera postazione" e l'accesso dal pannello scrivono AstDB e poi MongoDB. Lettura e
    scrittura di AstDB passano da **ARI e dal dialplan**: `yggdrasil` crea via ARI un canale
    `Local` verso un context generato `ygg-astdb` (fuori da ogni `tenant-…`, mai incluso dai
    context degli endpoint), che esegue `DB()`/`DB_DELETE()`/`DB_KEYS()` su chiavi forzate
    sotto `ygg/` e filtrate, e restituisce l'esito con un `UserEvent` correlato da un
    identificativo della richiesta; il collettore del registro chiamate ignora questi canali.
    Nessun AMI e nessun `live_dangerously` (le funzioni nel dialplan non sono "pericolose").
    - Perché non `/asterisk/variable` (verifica su Asterisk 22.11 del 2026-11-08):
      `POST` con `DB(…)` risponde 204 ma la scrittura è bloccata (`Dangerous function DB write
      blocked`) senza `live_dangerously = yes`, che toglierebbe la protezione a tutto AMI e
      ARI; `GET` non valuta funzioni (restituisce `""` anche con la chiave presente).
    - Perché non AMI (verifica dello stesso giorno, risposta dell'utente): le azioni DB
      richiedono la classe `system`, che concede anche `GetConfig` (lettura di `pjsip.conf` e
      `ari.conf` con le password), `Hangup`, `ModuleLoad` e `Reload`, senza modo di
      restringere per azione.
  - Dialplan generato, senza dipendere dall'occupante al momento della generazione: nei tenant
    con almeno una postazione, per ogni interno con numero di sole cifre che non è una
    postazione (con o senza PIN: dal pannello si entra senza PIN) un context
    `tenant-{slug}-as_{interno}` che imposta CallerID e
    `YGG_OUT_CID` dell'interno e include il context della sua classe di servizio; l'endpoint
    della postazione ha un context che, se `ygg/{slug}/hotdesk/{postazione}` è valorizzato, fa
    `Goto` nel context `as_` dell'occupante, altrimenti si comporta come la postazione stessa.
    Le chiamate a un interno aggiungono al `Dial` `PJSIP/{slug}-{postazione}` se
    `ygg/{slug}/at/{interno}` è valorizzato.
  - La postazione continua a ricevere le chiamate al proprio numero.
- **PIN**: in `extensions.conf` e in MongoDB c'è solo un hash (`SHA1` di slug, interno e PIN,
  la funzione `SHA1()` di Asterisk): il dialplan confronta l'hash di quanto digitato; il PIN
  in chiaro esiste solo nella richiesta che lo imposta (mia scelta).
  - Eccezione accettata (risposta dell'utente del 2026-11-08): con verbosità di Asterisk ≥ 3
    l'applicazione `Read` scrive nel log le cifre digitate (`User entered '…'`), quindi anche il
    PIN; non esiste un `Read` che non lo faccia. Asterisk gira a verbosità 0 e la cosa è
    documentata (`packaging/README.md`): chi alza la verbosità in console vede i PIN.
- **Tentativi sbagliati**: contatore per postazione in AstDB (`ygg/{slug}/pinfail`,
  `pinfirst`, `pinlock` + `/{postazione}`); dopo 5 PIN sbagliati in 15 minuti la postazione
  rifiuta gli accessi per 15 minuti (tono d'errore) e scrive un `warn` nel log (base per
  l'intrusion detection del pezzo 6) (mia scelta). Stesse soglie anche per interno, per chi
  prova i PIN di un interno cambiando postazione: `ygg/{slug}/pinfail_user`,
  `pinfirst_user`, `pinlock_user` + `/{interno}`, contati solo per gli interni con PIN;
  l'accesso è rifiutato se scatta uno dei due blocchi (revisione del Task 2).
- **Regole** (mia scelta): una postazione ha `max_devices = 1`, nessun PIN, nessun cellulare e
  non può accedere ad altre postazioni; un interno con PIN non può essere postazione. PIN e
  postazione solo per interni con un numero di sole cifre (da telefono si digitano cifre).
- **Registro chiamate**: una chiamata fatta da una postazione occupata ha come chiamante
  l'occupante (il dialplan emette all'inizio un `UserEvent(YggStep,kind: hotdesk, …)` con
  postazione e occupante, e il collettore lo usa); lo squillo del cellulare compare come
  passaggio `ring` della stessa chiamata, senza un secondo record per il canale `Local`
  (mia scelta). Revisione del Task 4:
  - il ramo "occupata" del context della postazione vale solo se `CHANNEL(endpoint)` è la
    postazione stessa: una parte trasferita dalla postazione (REFER) passa dallo stesso
    context e, con la postazione occupata, esce con la classe dell'occupante ma con il
    proprio CallerID, senza marcatore (con la postazione libera esce come la postazione);
  - il collettore accetta il marcatore `hotdesk` solo dal primo canale, se è la postazione,
    prima di ogni `Dial` e di ogni trasferimento;
  - `answered_by`: se risponde la postazione occupata, l'occupante; se risponde il
    cellulare, l'interno proprietario;
  - l'esito considera tutti gli squilli: basta uno squillo senza risposta (CANCEL o
    NOANSWER) per "nessuna risposta", e "occupato" vale solo se tutti erano occupati.
- **Cellulare "dopo N secondi"**: il ritardo vale solo per il cellulare; telefoni
  dell'interno e postazione occupata squillano subito (mia scelta).

### Comune

- Tutto il nuovo stato sta nei documenti del tenant (interni, classi): nessun dato nel database
  di controllo. Campi nuovi facoltativi con default: i documenti esistenti restano validi.
- API REST e server function della UI per le classi e i nuovi campi dell'interno, con gli
  stessi controlli dei permessi e gli stessi messaggi d'errore in italiano delle pagine
  esistenti.
- UI web: pagina "Classi di servizio" nel gruppo Telefonia (lista in Data Grid, pagina di
  modifica come le altre); nella pagina dell'interno una sezione "Dispositivi e reperibilità"
  (telefoni, cellulare, postazione condivisa, PIN) e la classe di servizio. Componenti del
  registro rust-ui, nessun controllo scritto a mano (vale la guardia `no_raw_controls`).
- Test: generazione della configurazione (unità), API/permessi (server), UI (SSR e
  screenshot), più un test end-to-end SIPp contro Asterisk reale per: chiamata bloccata dalla
  classe, due telefoni sullo stesso interno che squillano, accesso e uscita da una postazione.

## Non obiettivi

- Provisioning automatico dei telefoni (Fase 3), presenza e BLF (Fase 4).
- Scelta del trunk per costo e failover (pezzo 2), follow-me con catena di destinazioni e
  conferma (pezzo 3), prompt vocali (pezzo 4).
- Classi di servizio applicate a code, ring group o IVR (arriveranno con quegli oggetti).
- Uscita automatica dalla postazione a orario fisso.

## Anti-obiettivi

- Un interno senza classe che perde rotte: chi non configura nulla non deve accorgersi di
  niente.
- Il cellulare che squilla per le chiamate in coda.
- Un PIN che compare nei log, nella UI dopo il salvataggio o nelle risposte delle API.

## Risposte dell'utente (2026-11-01)

- La TUI riceve queste funzioni in questo pezzo: classi di servizio, campi nuovi dell'interno,
  stato delle postazioni con accesso, uscita e liberazione; stesse regole e permessi della web.
- Hot desking anche dal pannello: vedi la decisione 3.

## Lasciato a chi costruisce

Forma esatta dei documenti e delle API; come il dialplan attende l'esito dell'accesso;
disposizione della pagina dell'interno; ordine dei passaggi nel registro chiamate per il
cellulare; matrice dei test SIPp.

## Scostamenti decisi in esecuzione

Raccolti alla chiusura del pezzo (Task 7, 2026-11-09); il dettaglio è nei report dei task
(`.superpowers/sdd/2026-11-01-phase2-extensions/`) e nel JOURNAL.

- **AstDB via ARI, non AMI né `/asterisk/variable`** (decisione dell'utente del 2026-11-08,
  decisione 3 sopra): canali `Local` verso il context `ygg-astdb`, `manager.conf` con
  `enabled = no`. Il riallineamento cancella una chiave orfana solo se la vede due volte con lo
  stesso valore a distanza di almeno 60 s, e la cancella con `delif` (solo se il valore è
  ancora quello visto).
- **PIN nel log verboso** (decisione dell'utente del 2026-11-08): con verbosità ≥ 3 `Read`
  scrive le cifre; documentato in `packaging/README.md`.
- **Ramo `moved` della postazione** (Task 4): una parte trasferita da una postazione occupata
  esce con la classe dell'occupante e con il proprio CallerID, senza marcatore `hotdesk`.
- **`answered_by`** (Task 4): l'occupante se risponde la postazione occupata, l'interno
  proprietario se risponde il cellulare.
- **Più telefoni** (Task 7, decisione del controllore): la prova SIPp ha mostrato che
  `PJSIP/{slug}-{numero}` chiama solo il primo contatto. Per gli interni con
  `max_devices` > 1 il dialplan legge i contatti con `PJSIP_AOR(…,contact)` e chiama
  `PJSIP/{slug}-{numero}/{uri}` per ciascuno (al massimo 5), anche nel `Dial` con postazione e
  cellulare; senza contatti `PJSIP/{slug}-{numero}`, come per un telefono solo. Gli interni a
  un telefono restano come nella Fase 1. Non si usa `PJSIP_DIAL_CONTACTS`: restituisce l'URI
  del Contact così come lo manda il telefono, e la prova su Asterisk 22.11 ha mostrato che un
  Contact `sip:1003&PJSIP/acme-101@…` aggiunge `PJSIP/acme-101` al `Dial`; l'URI passa da un
  `FILTER` senza `&`, `,`, `/`, parentesi, `$` e virgolette. Le rotte in entrata verso questi
  interni passano dal loro `exten`.
- **Code** (Task 7): restano con un solo telefono per membro; limite documentato, rinviato alla
  Fase 11.
- **Registro chiamate con più telefoni** (Task 7): gli squilli allo stesso interno aperti
  insieme dallo stesso canale sono un solo passaggio `ring`, dal primo squillo all'ultima
  chiusura ("risposto" se uno risponde); `answered_by` resta l'interno. La destinazione
  `{slug}-{interno}/{uri}` del `Dial` è un interno, non un numero esterno.
- **Prova end-to-end** (Task 7): DTMF RFC 2833 con `play_dtmf` di SIPp, che usa il payload 96
  per `telephone-event`.
- **Revisione finale del branch**: la postazione risulta occupata solo se anche
  `ygg/{slug}/at/{occupante}` indica la postazione (la regola del servizio); l'aor di ogni
  interno ha `remove_existing = yes` (con `max_contacts` > 1 Asterisk 22 toglie solo il contatto
  più vecchio, verificato).
