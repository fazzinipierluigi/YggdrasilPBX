# Instradamento: orari, regole in entrata e in uscita, failover e costi (Fase 2, pezzo 2) — spec

Data: 2026-11-09. Catalogo: §2 (`docs/feature-catalog.md`), roadmap Fase 2 pezzo 2.
Conversazione di progettazione con l'utente del 2026-11-09. Le scelte segnate **(mia scelta)**
sono del progettista e l'utente le può rivedere leggendo; tutto il resto è deciso dall'utente.

## Perché

Oggi (Fase 1) una rotta in entrata manda un DID sempre alla stessa destinazione e una rotta in
uscita usa sempre un solo trunk. Un centralino vero deve rispondere in modo diverso secondo il
momento (orario d'ufficio, sera, festività, chiusura estiva) e non deve smettere di chiamare
fuori quando un operatore è giù; con più operatori conviene anche scegliere il più economico.
L'utente vuole **flessibilità assoluta**: regole orarie ispirate alle RRULE (non solo giorni della
settimana: mesi, intervalli di date, date singole, «il secondo lunedì»), e scelta del trunk
configurabile (in ordine, per costo, per orario o altra condizione utile).

## Obiettivi

1. **Orari** con nome, per tenant, riusabili ovunque, composti da regole ispirate alle RRULE,
   con eccezioni, festività italiane già pronte (date mobili calcolate) e anteprima.
2. **Rotte in entrata con regole ordinate**: elenco di (orario → destinazione), vince la prima
   che corrisponde, più una destinazione «altrimenti» sempre presente.
3. **Rotte in uscita con regole ordinate**: ogni regola ha condizioni e un gruppo di trunk con
   strategia (in ordine oppure per costo); failover sul trunk successivo.
4. **Listini dei trunk** inseriti a mano e **limite di chiamate contemporanee** per trunk.
5. Tutto dalla REST, dalla UI web e dalla TUI, con il percorso visibile nel registro chiamate.

## Non obiettivi (questo pezzo)

- Recupero automatico dei listini dagli operatori (rinviato: l'utente vuole vedere più avanti se
  è possibile).
- IVR, ring group, follow-me, segreteria come destinazioni: arrivano nei pezzi 3-4; il modello
  delle destinazioni deve accoglierle senza migrazione dei documenti.
- Riscrittura del numero diversa per trunk (formati diversi fra operatori): **(mia scelta)** resta
  per rotta (`strip`/`prepend` della Fase 1); va nel backlog della Fase 11 se serve.
- Instradamento dinamico (§12): riuserà gli orari, ma non è in questo pezzo.

## Anti-obiettivi

- Una chiamata non deve mai dipendere da `yggdrasil` acceso nel momento in cui arriva: la
  decisione resta nel dialplan generato (decisione della Fase 1, confermata dall'utente per gli
  orari). Se `yggdrasil` è fermo, gli orari devono restare corretti per un periodo lungo.
- Un errore di configurazione (orario cancellato, trunk sparito, listino incompleto) non deve
  lasciare una chiamata senza instradamento: c'è sempre una destinazione «altrimenti» in entrata
  e un comportamento definito in uscita.
- Nessuna fuga fra tenant (nomi dei context, dati del chiamante, AstDB), come nei pezzi precedenti.

## Stato attuale (da cui si parte)

- `crates/yggdrasil-telephony/src/route.rs`: `OutboundRoute {name, priority, pattern, strip,
  prepend, trunk, caller_id}` (un solo trunk); `InboundRoute {name, trunk, did, destination}`
  con `Destination {kind: Extension|Queue, number}`; indice unico `(trunk, did)`.
- `crates/yggdrasil-telephony/src/trunk.rs`: `Trunk` senza listino né limite di canali.
- `config_gen.rs`: context `tenant-{slug}-out_{n}` per rotta, classi di servizio (pezzo 1) che
  includono solo le rotte permesse; rotte in entrata in `from-trunk-…`.
- I tenant non hanno un fuso orario.
- Registro chiamate: passaggi da `UserEvent(YggStep,…)`; il formato accoglie tipi nuovi.
- Permessi: `Module::{Extensions, Trunks, Queues, Routes, Cdr, …}`.
- Kit UI: `ListGrid`, `EditPageHeader`, `Toast`…; il registro rust-ui ha `drag_and_drop`
  (`https://leptos.rust-ui.com/registry/styles/default/drag_and_drop.md`), da installare con
  `packaging/ui/rust-ui-add.sh` (regola: solo componenti del registro).

## Decisioni

### 1. Orari (entità `schedule`)

- Per tenant, con nome (identificatore, stesse regole degli altri nomi) e descrizione.
- Un orario è un elenco di **regole**; l'orario «corrisponde» in un istante se corrisponde almeno
  una regola di inclusione e nessuna di esclusione.
- Ogni regola combina (tutti i campi facoltativi; un campo assente non limita):
  - **fasce orarie**: una o più `HH:MM–HH:MM` nel giorno (una fascia che passa la mezzanotte si
    spezza sui due giorni) **(mia scelta)**;
  - **giorni della settimana**, anche con ordinale come BYDAY delle RRULE («2MO» = secondo
    lunedì del mese, «-1FR» = ultimo venerdì);
  - **giorni del mese** (anche negativi: −1 = ultimo giorno);
  - **mesi**;
  - **intervallo di date** (dal–al, con o senza anno: «dal 1° luglio al 31 agosto» ogni anno,
    oppure «dal 10 al 20 agosto 2027»);
  - **date singole**, con o senza anno (ripetute ogni anno o solo in quell'anno);
  - **distanza dalla Pasqua** in giorni (come BYEASTER di `dateutil`: 0 = Pasqua, 1 = Pasquetta),
    per le festività mobili;
  - **riferimento a un altro orario** («Ufficio, tranne Festività» = regola di esclusione che
    rimanda all'orario «Festività»); i riferimenti circolari sono rifiutati in scrittura.
- **Festività nazionali italiane** pronte: il pannello crea (su richiesta) un orario con le date
  fisse nazionali secondo la legge in vigore (compreso il 4 ottobre, festa nazionale dal 2026)
  **(mia scelta)** e Pasqua/Pasquetta calcolate; il patrono e le festività particolari si
  aggiungono a mano come date (decisione dell'utente).
- **Fuso orario per tenant**: campo nuovo del tenant (IANA, per esempio `Europe/Rome`), con l'ora
  legale gestita; default `Europe/Rome` **(mia scelta)** per i tenant esistenti e nuovi, modificabile
  nelle impostazioni del tenant.
- **Anteprima**: la pagina dell'orario mostra quando corrisponde nei prossimi giorni (calendario
  o lista; forma lasciata a chi costruisce, con i componenti del registro).
- **Valutazione nel dialplan, senza dipendere da `yggdrasil`** (anti-obiettivo):
  - quello che Asterisk sa valutare da solo (`GotoIfTime`: fasce, giorni della settimana, giorni
    del mese, mesi, con fuso orario) si genera così com'è;
  - quello che non sa valutare (ordinali, anni, intervalli di date, Pasqua, date singole) si
    espande in date concrete per un **orizzonte di almeno 400 giorni** **(mia scelta)**;
  - `yggdrasil` rigenera la configurazione ogni notte (e all'avvio, e a ogni modifica) per
    spostare l'orizzonte; se resta fermo, gli orari restano giusti fino alla fine dell'orizzonte.
  - Ogni orario diventa una subroutine `tenant-{slug}-sch_{nome}` che imposta una variabile
    vero/falso; chi lo usa fa `Gosub` e decide **(mia scelta)**. La meccanica esatta (anno via
    `STRFTIME` con il fuso del tenant, ordine dei controlli) è di chi costruisce, ma va provata su
    Asterisk 22 con un test che fissa l'ora (per esempio con un orario in un fuso diverso).
- La **stessa funzione Rust** decide se un orario corrisponde in un istante e produce le righe del
  dialplan: l'anteprima e i test usano la prima, la generazione la seconda, e un test confronta le
  due su molti istanti (stessa lezione del pezzo 1 con `mobile_reach`).

### 2. Rotte in entrata con regole ordinate

- La rotta in entrata (trunk + DID come oggi) ha un **elenco ordinato** di regole `(orario →
  destinazione)` e la **destinazione «altrimenti»** (il campo `destination` di oggi). Senza
  regole si comporta come oggi.
- Vince la prima regola il cui orario corrisponde, valutando in ordine crescente (decisione
  dell'utente). Una regola che rimanda a un orario cancellato viene saltata con un `warn` in
  generazione; la pagina lo segnala.
- **Destinazioni**: oggi interno o coda. Il tipo resta un enum estendibile (IVR, ring group,
  segreteria nei pezzi successivi) **(mia scelta)**.
- L'ordine si cambia nel pannello **trascinando** le regole (componente `drag_and_drop` del
  registro rust-ui, decisione dell'utente) e nella TUI con due tasti (per esempio Shift+↑/↓)
  **(mia scelta)**.
- Il meccanismo «elenco ordinato di (condizione → esito), vince la prima» è un blocco riusabile
  (dominio, UI e TUI), non legato solo alle rotte in entrata **(mia scelta)**: lo riuseranno code
  fuori orario e instradamento dinamico.

### 3. Rotte in uscita con regole e gruppi di trunk

- Il pattern, `strip`, `prepend` e il CallerID restano della rotta (Fase 1). Al posto del trunk
  unico la rotta ha un **elenco ordinato di regole** più un **gruppo «altrimenti»**; vince la
  prima regola le cui condizioni corrispondono tutte (decisione dell'utente: in ordine, per costo,
  per orario o altra condizione utile).
- **Condizioni** di una regola (tutte facoltative, in AND):
  - un **orario**;
  - **chi chiama**: classi di servizio e/o interni **(mia scelta)**;
  - **prefissi** del numero composto, più specifici del pattern («cellulari», «estero»)
    **(mia scelta)**.
- **Gruppo di trunk** di una regola: elenco ordinato di trunk e **strategia**:
  - **in ordine**: prova i trunk nell'ordine dell'elenco;
  - **per costo**: ordina i trunk dal più economico per quel numero (prezzo al minuto, poi scatto
    alla risposta, poi ordine dell'elenco).
- **Failover** **(mia scelta)**: si passa al trunk successivo solo se il trunk non ha potuto
  portare la chiamata (non disponibile, congestione, non registrato, limite di canali raggiunto);
  non se il chiamato è occupato, non risponde o la chiamata è stata annullata. Esauriti i trunk,
  la chiamata termina con l'esito dell'ultimo tentativo.
- **Compatibilità**: una rotta esistente diventa una rotta senza regole con gruppo «altrimenti» =
  `[trunk di prima]`, strategia in ordine (migrazione dei documenti, versione nuova in
  `TELEPHONY_MIGRATIONS`).
- Un trunk cancellato o non utilizzabile (trunk IP non approvato) viene tolto dal gruppo in
  generazione con un `warn`, come oggi per le rotte; una regola rimasta senza trunk viene saltata.
- Il gruppo «altrimenti» è obbligatorio in scrittura (almeno un trunk); se in generazione resta
  vuoto (trunk cancellati), la chiamata termina in congestione con un `warn` **(mia scelta)**.
- Le cause di failover si ricavano da `DIALSTATUS` e `HANGUPCAUSE` secondo le categorie sopra
  **(mia scelta)**.
- Le classi di servizio (pezzo 1) continuano a decidere **quali rotte** usa un interno; le regole
  decidono **quale trunk** dentro la rotta.
- `mobile_reach` del pezzo 1 (cellulare raggiungibile con la classe) deve continuare a funzionare:
  una rotta è utilizzabile se almeno un trunk del suo gruppo «altrimenti» o di una regola lo è.

### 4. Listini e limite di canali dei trunk

- **Listino** del trunk, inserito a mano (decisione dell'utente): righe `prefisso → prezzo al
  minuto, scatto alla risposta`. Importi come interi in decimillesimi della valuta per evitare i
  numeri a virgola mobile **(mia scelta)**; la valuta non si gestisce (i prezzi si confrontano
  solo fra loro).
- Si usa il **prefisso più lungo** che corrisponde al numero **così come esce verso il trunk**
  (dopo `strip`/`prepend`) **(mia scelta)**.
- **Senza listino**, o con un numero che non corrisponde a nessuna riga, il costo vale 0
  (decisione dell'utente); a parità di costo vale l'ordine dell'elenco.
- La scelta per costo si calcola in generazione (il dialplan riceve, per ogni prefisso
  rilevante, l'ordine dei trunk già calcolato): nessuna dipendenza da `yggdrasil` a runtime.
- **Limite di chiamate contemporanee** per trunk (facoltativo) **(mia scelta)**: raggiunto il
  limite, il trunk conta come non disponibile e si passa al successivo; vale per entrata e uscita
  insieme **(mia scelta)**.
- **In entrata**, a limite raggiunto, la chiamata nuova viene **rifiutata come occupato** e il
  registro chiamate lo indica (risposta dell'utente del 2026-11-09: «il trunk una volta saturo
  non permette di prendere nuove chiamate»). Senza limite impostato (il default) nulla cambia
  rispetto a oggi; di solito è anche l'operatore a rifiutare oltre i canali del contratto.

### 5. Registro chiamate

- Passaggi nuovi **(mia scelta)**: per l'entrata, quale regola oraria ha deciso («Orario Ufficio
  → coda vendite» oppure «altrimenti»); per l'uscita, i trunk tentati con l'esito di ciascuno e
  quello usato. Formato dei passaggi esistenti invariato, come nei pezzi precedenti.

### 6. Pannello web, TUI, REST

- Pagine nuove: **Orari** (elenco, crea, modifica con l'editor delle regole, anteprima,
  «Crea festività italiane»); **listino e limite di canali** nella pagina del trunk; **regole**
  nelle pagine delle rotte in entrata e in uscita, con il trascinamento.
- Le stesse funzioni nella TUI (riordino con i tasti) e nella REST, sopra gli stessi servizi.
- Permessi **(mia scelta)**: orari e regole delle rotte con il modulo `Routes` (Elenco per
  vedere, Scrittura per modificare); listini e limite di canali con `Trunks`; il fuso orario
  nelle impostazioni del tenant con il permesso che oggi le governa.
- Regole UI di sempre: solo componenti del registro rust-ui, `ListGrid` senza menu per riga,
  `EditPageHeader`, `Toast`, layout a tutta larghezza, screenshot chiaro/scuro a 1440 e 390
  guardati prima di chiudere.

### 7. Prova end-to-end

- Test di installazione (debian-12, alpine-3.22) con SIPp:
  - una chiamata in entrata cambia destinazione secondo l'orario (orario costruito sull'ora
    corrente del container, oppure fuso del tenant scelto per far cadere l'istante dentro o fuori);
  - failover: primo trunk non disponibile → la chiamata esce dal secondo;
  - costo: con due listini la chiamata esce dal trunk più economico per quel prefisso;
  - limite di canali: superato il limite la chiamata in uscita passa al trunk successivo e una
    chiamata in entrata viene rifiutata come occupato.
- Registro chiamate verificato su ognuno.

## Lasciato a chi costruisce

- Forma dell'editor delle regole e dell'anteprima (con i componenti del registro).
- Meccanica precisa del dialplan per orari, failover e costo, purché decisa nel dialplan,
  provata su Asterisk 22 e coperta da test.
- Nomi dei context di supporto, con le regole anti-collisione di `config_gen.rs`.
- Forma dei documenti MongoDB, purché i documenti esistenti restino validi o siano migrati.
- Divisione in task del piano.

## Scostamenti decisi in esecuzione

Raccolti alla chiusura del pezzo (Task 9, 2026-11-16); il dettaglio è nei report dei task
(`.superpowers/sdd/2026-11-09-phase2-routing/`) e nel JOURNAL.

- **«Chi chiama» = classi di servizio OPPURE interni dentro la condizione, AND fra le
  condizioni** (Task 4, decisione 3): una regola con classi e interni si applica a chi ha una di
  quelle classi o è uno di quegli interni, e insieme deve valere l'orario e il prefisso.
- **Nessun failover su `CHANUNAVAIL` con `HANGUPCAUSE` 1, 3 o 28** (Task 4, decisione 3: la
  spec chiede `DIALSTATUS` e `HANGUPCAUSE`): numero inesistente, nessuna via o formato non
  valido sono un rifiuto del numero, che un altro trunk non porterebbe.
- **Gruppo «altrimenti» intero modificabile via REST** con `PUT
  /{tenant}/outbound-routes/{name}/fallback` (servizio `routes::set_outbound_fallback`, `Routes:
  Scrittura`; Task 5): il piano lo ometteva, la decisione 6 chiede le stesse funzioni nella
  REST. `PUT /{tenant}/outbound-routes/{name}` con `trunk` cambia ancora solo il primo trunk.
- **Nel registro la coda compare col numero** («coda 600»), non col nome (Task 6): il
  marcatore del dialplan porta solo il numero.
- **Riordino nella TUI: una scrittura alla volta, fino alla rilettura** (Task 8): la TUI non ha
  bozze, ogni Maiusc+↑/↓ scrive subito; finché la risposta non arriva e dettaglio ed elenco non
  sono riletti, i tasti che scrivono sono ignorati. Nel pannello web, oltre al trascinamento,
  pulsanti su/giù per riordinare senza mouse (Task 7).
- **jiff con tzdb incorporato** (`tzdb-bundle-always`, Task 1): validazione dei fusi e anteprima
  non dipendono da `/usr/share/zoneinfo`. Asterisk invece sì: senza tzdata `GotoIfTime` usa UTC
  senza dirlo (provato su Asterisk 22.11, Task 3), quindi `install.sh` pretende
  `/usr/share/zoneinfo/Europe/Rome` (Task 9) e `yggdrasil` scrive un `warn` se manca il fuso
  di un tenant (`zoneinfo_missing`, Task 3).
- **Fasce e `GotoIfTime`**: le fasce sono semiaperte (`09:00–13:00` comprende 12:59, non
  13:00); `GotoIfTime` include il minuto finale, quindi il dialplan scrive fine−1 (23:59 per una
  fine alle 00:00). Una fascia che passa la mezzanotte usa il calendario del giorno di inizio.
  Inizio uguale alla fine è rifiutato (Task 1 e 3).
- **Oltre l'orizzonte** (Task 3): un orario che usa un'espansione, direttamente o tramite un
  orario richiamato, smette di corrispondere tutto, anche nelle sue regole native, comprese le
  esclusioni. È voluto (Task 3, I1): «Ufficio tranne Festività» dà 0 invece di riaprire a
  Natale perché le festività espanse non corrispondono più. I nomi di context più lunghi del limite di Asterisk si accorciano con un hash;
  il `warn` dell'orizzonte all'avvio usa il minimo fra i tenant.
- **Riordino come permutazione esatta** (Task 2 e 5): un riordino con un elenco che non contiene
  esattamente le regole salvate è un valore non valido (422); la scrittura vale solo se le
  regole sono ancora quelle lette, altrimenti 409 (mai un ordine misto). Tetti: 100 regole per rotta, 20 trunk per
  gruppo.
- **Anteprima** dell'orario anche da una data scelta (`preview_from`, Task 5).
- **Limite di canali non atomico** (Task 4): `GROUP_COUNT` e `GROUP` non sono una sola
  operazione, con chiamate quasi simultanee il limite può essere superato di una.
- **Prova end-to-end** (Task 9, decisione 7): l'orario si prova con il fuso del tenant
  (Asia/Tokyo dentro la fascia, Pacific/Honolulu fuori; in UTC l'istante è fuori, quindi senza
  tzdata la prova fallisce); il trunk «non disponibile» del failover è un provider che risponde
  503 (`CONGESTION`), perché un trunk UDP irraggiungibile passa al successivo solo dopo circa 32
  s; il secondo trunk è un terzo container SIPp, perché due trunk dello stesso tenant non
  possono condividere l'host.
