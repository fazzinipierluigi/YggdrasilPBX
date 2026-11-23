# Servizi di chiamata: parcheggio, paging e filtro segretaria (Fase 2, pezzo 4) — spec

Data: 2026-11-24. Catalogo: §3 (`docs/feature-catalog.md`), roadmap Fase 2 pezzo 4.
Conversazione di progettazione con l'utente del 2026-11-24. Le scelte segnate **(mia scelta)**
sono del progettista e l'utente le può rivedere leggendo; tutto il resto è deciso dall'utente.

## Perché

Il pezzo 3 ha coperto il giro di una chiamata in entrata. Restano tre servizi del §3 che un
centralino deve offrire durante e attorno a una chiamata: mettere una chiamata su uno slot e
riprenderla da un altro telefono, fare un annuncio a un gruppo di interni, far passare le
chiamate di una persona da chi le filtra.

L'utente non progetta per un tipo di cliente: il software deve adattarsi a tutti ed è compito di
chi lo configura usarlo bene. Quindi **ogni comportamento che varia da un'azienda all'altra è
un'opzione per tenant, con un valore predefinito sensato**.

## Obiettivi

- Parcheggio con uno o più lotti per tenant, slot numerati, timeout e destinazione al timeout.
- Paging a gruppi di interni, solo ascolto o bidirezionale, compatibile con marche diverse.
- Filtro segretaria per interno, attivabile da telefono e pannello, con eccezioni e uscite.
- Stato dal vivo dei servizi, gestione da REST, web e TUI.
- Prova end-to-end con SIPp su Asterisk reale.

## Non obiettivi (questo pezzo)

- Voicemail e conferenze (pezzo 5). L'uscita «voicemail» del filtro arriverà con il pezzo 5.
- Registrazione degli annunci di paging; annunci programmati.
- Paging multicast RTP verso altoparlanti di rete.
- Provisioning dei telefoni e dei tasti BLF: il pannello mostra quale numero assegnare al tasto.
- Parcheggio e paging come destinazioni di rotte in entrata o IVR **(mia scelta)**: da fuori non
  si deve poter occupare uno slot né parlare negli altoparlanti.
- **Sopravvivenza di Asterisk al riavvio di `yggdrasil` (deciso dall'utente: non serve).** Asterisk
  resta un processo figlio del servizio: fermare o riavviare `yggdrasil` fa cadere tutte le
  chiamate, come oggi. La supervisione, le unit systemd e OpenRC non cambiano.

## Anti-obiettivi

- Una chiamata in corso che cade perché si è interrotta la sola connessione ARI.
- Un chiamante esterno che raggiunge uno slot, un gruppo di paging o il codice che scavalca il
  filtro.
- Un tenant che vede, riprende o annuncia su risorse di un altro tenant. Il tenant di una sessione
  viene solo dagli argomenti scritti dal dialplan generato, mai da dati del chiamante.
- Un malfunzionamento di `yggdrasil` che lascia una chiamata senza uscita o in silenzio.

## Stato attuale (da cui si parte)

- `yggdrasil-ari` ha già: WebSocket degli eventi, `run_stasis_app` con riconnessione, `originate`
  verso dialplan, `answer`, `play`, `record`, `hangup`, `AstDbClient`. L'applicazione
  `yggdrasil-record` (`sound_recorder.rs`) è il modello da seguire.
- Mancano: bridge, musica d'attesa e squillo su un canale, `continue` nel dialplan, originate
  verso un'applicazione Stasis con variabili e `originator`, stati di dispositivo, elenco dei
  bridge, eventi di bridge, stato del canale e trasferimento.
- Il tarball contiene `res_stasis`, `res_ari_bridges`, `res_ari_channels`,
  `res_ari_device_states`, `res_stasis_device_state`, `res_stasis_playback`.
- Il dialplan è generato da `config_gen.rs` e `config_gen_apps.rs`; i codici usati sono `*11`,
  `*12`, `*21`, `*45`, `*46`, `_*77X!`.
- Interni, code, IVR e ring group condividono uno spazio di numeri controllato in scrittura.

## Approcci considerati

- **A. Moduli nativi** (`res_parking`, `Page`, `ConfBridge`, dialplan generato). Riusa il modello
  del pezzo 3 e non dipende da `yggdrasil` durante la chiamata, ma le opzioni sono limitate a ciò
  che i moduli sanno fare.
- **B. Logica in Rust via ARI (scelto dall'utente).** Il dialplan consegna la chiamata a
  un'applicazione Stasis e `yggdrasil` controlla canali e bridge. Massima libertà di
  comportamento. Il costo è la dipendenza da `yggdrasil`, gestita dalle regole di guasto del §2.

## Decisioni

### 1. Architettura

- Una sola applicazione Stasis nuova, `yggdrasil-services`, avviata accanto a `yggdrasil-record`
  nello stesso ciclo di vita. Modulo server nuovo `call_services`, con un sottomodulo per servizio
  e un dispatcher sul modello di `run_recorder`.
- Il dialplan fa solo il passaggio:
  `Stasis(yggdrasil-services,<servizio>,<slug>,<id>)`, seguito dal ramo di riserva scritto dal
  generatore (§2) per `STASISSTATUS=FAILED`.
- `yggdrasil-ari` si estende con le chiamate e gli eventi elencati in «Stato attuale», ciascuno
  coperto da test sul fake ARI.
- Le logiche di decisione (slot libero, chi può passare, ordine degli squilli, scadenze) sono
  funzioni pure in `yggdrasil-telephony`, testate senza Asterisk.

### 2. Guasti e riavvii

- **Chi possiede una chiamata collegata (mia scelta).** Il filtro decide in Stasis e poi rimanda
  la chiamata al dialplan con `continue`: squilli e conversazione sono un `Dial` nativo. Anche il
  ritorno da parcheggio esce con `continue` verso un `Dial`. Restano in Stasis solo la chiamata
  parcheggiata, la conversazione ripresa da uno slot (bridge con record persistente) e il paging.
- **Applicazione non connessa quando la chiamata arriva** (Stasis fallisce), ramo di riserva nel
  dialplan **(mia scelta)**:
  - parcheggio: la chiamata va alla destinazione di riserva del lotto;
  - ripresa da slot e paging: tono di occupato e chiusura;
  - filtro: il dialplan generato applica le stesse eccezioni (segretarie, interno stesso, interni
    e numeri che passano) e l'autorizzazione di `*48`; chi non passa fa squillare le segretarie
    con un `Dial`, poi l'uscita «nessuna risposta».
- **Connessione ARI caduta con Asterisk vivo**: le chiamate restano. Alla riconnessione
  `yggdrasil` riconcilia con `GET /channels` e `GET /bridges`:
  - chiamata parcheggiata: ritrovata dal record persistente, scadenza ripresa; se già scaduta va
    subito all'uscita di timeout;
  - conversazione ripresa da uno slot: ritrovata dal record, **lasciata intatta**;
  - paging in corso: chiuso, perché è breve e senza stato da salvare;
  - canale dell'applicazione senza record: rimandato al ramo di riserva del suo servizio, letto
    da una variabile di canale impostata dal dialplan.
- **Limite lato Asterisk (mia scelta)**: se la connessione resta giù, nessuno aspetta all'infinito.
  All'ingresso nel parcheggio il dialplan imposta `TIMEOUT(absolute)` a timeout del lotto + 300 s;
  `yggdrasil` lo azzera alla ripresa e lo rinnova alla riconciliazione. Allo scadere la chiamata
  viene chiusa. Il paging ha lo stesso limite, pari alla durata massima + 30 s. L'effetto di
  `TIMEOUT(absolute)` su un canale in Stasis va provato su Asterisk reale nella prima prova.
- **`yggdrasil` o Asterisk si riavviano**: le chiamate sono perse; all'avvio i record dei parcheggi
  e delle conversazioni senza canale vengono rimossi e gli stati BLF azzerati.
- Parcheggi attivi in MongoDB (collezione `parked_calls`, per tenant): canale, lotto, slot, stato
  (`reserved`, `parked`, `connected`), chi ha parcheggiato, ora di ingresso, scadenza, bridge.
  Indice unico su lotto + slot: è ciò che impedisce due chiamate sullo stesso slot.

### 3. Parcheggio (entità `parking_lot`)

- Campi: nome, **numero del lotto**, primo slot, numero di slot (1-100), timeout (predefinito
  120 s, da 10 a 3600), uscita al timeout, classe di musica d'attesa, annuncio dello slot
  (predefinito attivo). I numeri di lotto e slot stanno nello spazio comune e l'unicità è
  controllata su tutti.
- **Uscita al timeout**: «torna a chi ha parcheggiato» (predefinita) oppure una destinazione
  componibile del pezzo 3. Se chi ha parcheggiato non risponde entro 30 s, o non è un interno, la
  chiamata va alla **destinazione di riserva del lotto**, obbligatoria.
- **Parcheggiare**:
  - trasferimento cieco al numero del lotto: primo slot libero, numero visibile su web e TUI;
  - trasferimento cieco a uno slot: quello slot, se libero; se occupato, primo libero del lotto;
  - trasferimento assistito al numero del lotto: chi parcheggia sente il numero dello slot, poi
    completa il trasferimento.
- **Chiamata diretta al numero del lotto (mia scelta)**: è trattata come la consultazione di un
  trasferimento assistito. Lo slot è `reserved` e viene annunciato; se chi chiama riaggancia senza
  trasferire, lo slot torna libero e nessuna chiamata viene parcheggiata.
- **Lotto pieno**: la chiamata va alla destinazione di riserva, mai persa.
- **Riprendere**: un interno del tenant compone il numero dello slot e viene collegato. Slot
  vuoto: messaggio e chiusura. Due riprese simultanee: vince la prima, garantita da un
  aggiornamento atomico del record.
- **Tasti BLF**: stato `Custom:ygg-{slug}-park-{slot}` via ARI e `hint` generato per ogni slot.
- Riduzione o cancellazione di un lotto con chiamate sugli slot toccati: rifiutata con l'elenco
  degli slot occupati **(mia scelta)**.

### 4. Paging (entità `page_group`)

- Campi: nome, numero, interni membri (1-100), modalità `one_way` (predefinita) o `two_way`,
  salta gli occupati (predefinito sì), metodo di risposta automatica, durata massima (predefinita
  120 s), classi autorizzate a chiamare il gruppo.
- **Classi autorizzate (mia scelta)**: elenco vuoto = tutti gli interni del tenant. Mai
  raggiungibile da trunk.
- **Risposta automatica**, per gruppo: `auto` (predefinita, invia `Call-Info: answer-after=0` e
  `Alert-Info: auto answer`), `call_info`, `alert_info`, `intercom` (`Alert-Info: intercom`),
  `none` (il telefono squilla normalmente).
- Funzionamento: bridge di mixaggio, originate verso **tutti i telefoni registrati** di ogni
  membro, escluso chi chiama. In `one_way` i membri sono muti. L'annuncio finisce quando chi
  chiama riaggancia o alla durata massima; i membri possono uscire riagganciando.
- Nessun membro raggiungibile: tono di occupato.

### 5. Filtro segretaria (entità `secretary_filter`, per interno)

- Campi: attivo, **segretarie** (uno o più interni), strategia `ring_all` (predefinita) o
  `ordered`, tempo di squillo per segretaria (predefinito 20 s), **numeri che passano** (numeri o
  pattern), **interni che passano**, uscita se nessuno risponde: `ring_target` (predefinita, fa
  squillare l'interno filtrato), `destination` o `hangup`.
- Stato «attivo» in AstDB con copia in MongoDB, come il follow-me del pezzo 3. Codice `*47` dal
  telefono dell'interno filtrato: attiva e disattiva.
- Passano sempre, senza filtro: le segretarie dell'interno e l'interno stesso **(mia scelta)**.
- Il filtro vale per le chiamate dirette all'interno. Non scatta quando l'interno squilla come
  operatore di coda o membro di un ring group, come il follow-me.
- **Ordine**: prima il filtro, poi il flusso normale. Una chiamata che passa o che la segretaria
  inoltra segue il follow-me dell'interno.
- **Passare la chiamata all'interno filtrato**: la segretaria trasferisce a `*48<numero>`. Il
  codice scavalca il filtro **solo se chi trasferisce è una segretaria di quell'interno**;
  altrimenti segue il filtro normale. Mai raggiungibile da trunk.
- Segretaria che è a sua volta filtrata: la chiamata le arriva direttamente, senza un secondo
  filtro, così non si creano giri.

### 6. Registro chiamate

Ogni canale creato dal servizio usa `originator`, così resta nel `linkedid` della chiamata. Il
registro mostra i passaggi `parcheggiata`, `ripresa`, `timeout parcheggio`, `paging`,
`filtrata` e `passata dalla segretaria`. I canali interni di servizio non compaiono come gambe.

### 7. Pannello web, TUI, REST

- Pagine nuove nel gruppo Telefonia: **Parcheggio** (lotti e vista dal vivo degli slot, con
  chiamante, durata e tempo residuo) e **Paging**. **Filtro segretaria** nella pagina
  dell'interno, accanto al follow-me.
- Stesse funzioni in TUI e REST sopra gli stessi servizi; testi e validazioni condivisi in
  `yggdrasil_ui`.
- **Permessi (mia scelta)**: moduli nuovi `Parking` e `Paging`; il filtro con `Extensions`.
- Regole UI di sempre: solo componenti rust-ui, `ListGrid`, `EditPageHeader`, `Toast`, tutta
  larghezza, screenshot chiaro/scuro a 1440 e 390 guardati.

### 8. Prova end-to-end

Nuova sezione del test di installazione (debian-12, alpine-3.22) con SIPp:

- parcheggio con trasferimento cieco, ripresa da un altro interno, timeout con ritorno, lotto
  pieno, doppia ripresa;
- connessione ARI interrotta con una chiamata parcheggiata e una ripresa: entrambe restano, la
  parcheggiata si riprende e il suo timeout scatta ancora;
- applicazione non connessa: i rami di riserva di parcheggio, paging e filtro, eccezioni comprese;
- consultazione al numero del lotto abbandonata: lo slot torna libero;
- paging `one_way` con gli header attesi, membro occupato saltato, durata massima;
- filtro: segretaria risponde e inoltra con `*48`, numero che passa, nessuna risposta, `*47`;
- chiamata da trunk verso slot, gruppo e `*48`: rifiutata;
- isolamento fra due tenant; registro chiamate verificato su ognuno.

## Lasciato a chi costruisce

- Struttura interna di `call_services` e nomi dei tipi.
- Numero della migrazione e forma esatta dei documenti.
- Testi dei messaggi e suoni di sistema usati per annunci e rifiuti.
- Il modo di rilevare il trasferimento assistito in ARI. Va provato **per primo** con un test
  su Asterisk reale, insieme a `TIMEOUT(absolute)` in Stasis e ai trasferimenti da una
  conversazione in un bridge Stasis; se uno non è realizzabile con ARI, ci si ferma e si torna
  dall'utente.
