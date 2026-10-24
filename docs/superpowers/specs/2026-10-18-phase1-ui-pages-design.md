# Pagine di gestione della UI e trunk IP dalla piattaforma (Fase 1, pezzo 2) — design

Data: 2026-10-18. Stato: richiesto dall'utente senza mockup né revisione ("creale senza
revisione, nel modo più completo ed esaustivo possibile, senza dimenticare l'aspetto user
friendly; se non vanno le modificheremo a posteriori"). Le scelte di dettaglio sono del
progettista e sono marcate "(scelta)". Implementata dal 2026-10-18 al 2026-10-24 sul branch
`feat/phase1-ui-pages` (otto task, piano `docs/superpowers/plans/2026-10-18-phase1-ui-pages.md`):
suite 724 passati, 0 falliti; test di installazione con l'approvazione del trunk `ip` e le
pagine nuove verde sulla matrice ridotta (debian-12 e alpine-3.22, explicit e rendered). Merge
in `develop` in attesa (fix-wave finale e conferma dell'utente). Gli scostamenti decisi in
esecuzione sono nell'ultima sezione e prevalgono sul testo sopra.

## Obiettivo

Portare nella UI web tutto ciò che il pezzo 1 ha esposto solo come API REST, per l'amministratore
del tenant e per la piattaforma:

- interni, code, trunk, rotte in uscita, rotte in entrata: elenco, creazione, modifica,
  eliminazione;
- chiamate attive in tempo quasi reale;
- trunk autenticati per IP creati o approvati solo dalla piattaforma (decisione dell'utente del
  2026-10-18).

Decisioni dell'utente: controlli orari, log chiamate e CDR restano in Fase 2 come da roadmap;
la pagina delle code entra qui perché le API esistono già.

Fuori ambito: controlli orari, CDR e registro chiamate, voicemail, IVR (Fase 2); TUI (pezzo 3);
WebSocket verso il browser (Fase 4: le pagine aggiornano con interrogazioni periodiche).

## Principi

- **Stessa logica delle API.** Le server function non duplicano le regole degli handler REST:
  validazione, integrità, unicità dell'host, rigenerazione della configurazione e reload passano
  da un unico strato di servizio in `yggdrasil-server` (scelta), usato sia dagli handler REST sia
  dai backend delle server function. Le risposte REST esistenti non cambiano.
- **Permessi espliciti** (kickoff §4.4): ogni pagina e ogni server function hanno una voce in
  `UI_PAGES`/`UI_SERVER_FNS` con `(Module, Level)`: elenco = `Elenco`, dettaglio = `Lettura`,
  modifiche = `Scrittura`. La sonda generica esistente le prova tutte. La sidebar mostra solo le
  voci per cui l'utente ha almeno `Elenco`; pulsanti e moduli di modifica compaiono solo con
  `Scrittura` (la server function rifiuta comunque con 403).
- **Navigazione come oggi**: link `rel="external"` (ogni pagina passa dalla guardia);
  idratazione per le azioni (moduli, conferme, aggiornamenti periodici).
- **Errori leggibili**: ogni rifiuto del dominio arriva all'utente con un messaggio italiano
  preciso accanto al campo o in un avviso (per esempio "Il numero 100 è già usato da un
  interno", "Il trunk è usato dalle rotte: uscita-mobile, entrata-sede"); mai dettagli interni.
  I messaggi stanno in un elenco chiuso come `KNOWN_ERROR_MESSAGES` (eventualmente con
  parametri sanificati, scelta del piano).
- **Componenti rust-ui** copiati byte per byte dal registro Leptos come nella Fase 0 (sorgente e
  sha256 registrati): quelli che servono e mancano (per esempio tabella, dialogo di conferma,
  select, badge, tabs, textarea, toast). Niente componenti riscritti a mano se il registro li ha.
- **Tema invariato** (`style/theme.css`), chiaro e scuro, nessuna risorsa esterna.
- Nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione.

## Navigazione

Sidebar del tenant (voci filtrate per permesso): Dashboard, Interni, Code, Trunk, Rotte in
uscita, Rotte in entrata, Chiamate attive. Sidebar della piattaforma: Dashboard, Trunk IP
(richieste e approvati), Chiamate attive. Voce corrente evidenziata. Su schermi stretti la
sidebar oggi è nascosta: il pezzo aggiunge un menu apribile dalla barra superiore (scelta;
chiude anche il minor T6 della Fase 0 sul mobile senza menu).

Percorsi (scelta): `/{t}/extensions`, `/{t}/extensions/new`, `/{t}/extensions/{numero}`,
analoghi per `queues`, `trunks`, `outbound-routes`, `inbound-routes`; `/{t}/calls`;
`/platform/trunks`, `/platform/calls`. Le API REST esistenti condividono i prefissi
`/{t}/extensions` ecc.: il piano decide come distinguere pagina HTML e API senza rompere i client
REST (per esempio pagine sotto un prefisso proprio come `/{t}/ui/...` oppure in base a
`Accept`), senza cambiare le risposte REST esistenti.

## Pagine del tenant

Comune a ogni elenco: tabella con ricerca testuale, ordinamento per la colonna principale,
stato vuoto con spiegazione e pulsante "Nuovo …", conteggio. Comune a ogni modulo: etichette e
suggerimenti in italiano, validazione lato client per formato (gli stessi limiti dei validatori
del dominio, ripetuti solo come aiuto) e lato server come autorità, errori accanto al campo,
pulsante disabilitato durante l'invio, conferma prima di eliminare con l'elenco di ciò che
blocca l'eliminazione (riferimenti da rotte).

- **Interni**: elenco con numero, nome, CallerID in uscita, stato di registrazione (registrato /
  non registrato / sconosciuto, letto da ARI `GET /endpoints`: nuovo metodo del client) e
  chiamate in corso. Creazione: numero, nome, CallerID in uscita. Dopo la creazione la pagina
  mostra **una sola volta** le credenziali SIP (username, password, server e porte) con pulsante
  di copia e l'avviso che non verranno più mostrate. Dettaglio: modifica di nome e CallerID,
  **rigenera password SIP** (nuova operazione del dominio, conferma, mostra la nuova password una
  volta), elimina (bloccata se è destinazione di una rotta in entrata, con elenco delle rotte).
- **Code**: elenco con numero, nome, strategia, numero di membri. Modulo: numero, nome,
  strategia (select con descrizione di ciascuna), membri scelti da un elenco degli interni
  (multi-selezione con ricerca). Elimina con conferma (bloccata se destinazione di una rotta).
- **Trunk**: elenco con nome, host:porta, modo di autenticazione, stato (per `registration`:
  registrato o no, da ARI se disponibile, altrimenti "sconosciuto"; per `ip`: "in attesa di
  approvazione" / "approvato" / "rifiutato"), CallerID. Modulo: nome, host, porta, modo
  (`registration` con username e password, la password mai mostrata dopo il salvataggio e
  lasciata vuota per non cambiarla; `ip` con la spiegazione che serve l'approvazione della
  piattaforma), CallerID. Elimina bloccata se usato da rotte, con elenco.
- **Rotte in uscita**: elenco **ordinato per priorità** con pulsanti "su"/"giù" per riordinare
  (nuova operazione del dominio che scambia le priorità in sicurezza nonostante l'indice unico:
  chiude il limite T1-M6), pattern, trasformazione mostrata in chiaro ("toglie 1 cifra,
  aggiunge 39"), trunk, CallerID. Modulo: nome, pattern con aiuto sulla sintassi (`X`, `Z`, `N`,
  `.`, `!`, `[…]`) ed esempi, cifre da togliere, prefisso, trunk (select dei trunk), CallerID;
  **anteprima**: campo "numero di prova" che mostra se il pattern lo prende e quale numero
  uscirebbe sul trunk (calcolo lato client con la stessa regola del dialplan, scelta).
- **Rotte in entrata**: elenco con nome, trunk, DID ("qualsiasi" per `any`), destinazione.
  Modulo: nome, trunk (select), DID o casella "qualsiasi numero", destinazione (tipo interno o
  coda, poi select dei numeri esistenti).
- **Chiamate attive**: tabella con canale, endpoint, chiamante, chiamato, stato in italiano,
  durata che avanza; aggiornamento ogni 2 s (scelta) con arresto su 401/403 come la dashboard;
  messaggio "Chiamate attive non disponibili" quando `available: false`.
- **Dashboard**: oltre allo stato di oggi, riquadri con conteggi (interni, interni registrati,
  trunk, chiamate in corso) che portano alle pagine (scelta).

## Trunk IP approvati dalla piattaforma

- Nuovo stato del trunk `ip`: `approval` = `pending` | `approved` | `rejected` (con motivo
  facoltativo). I trunk `registration` non hanno approvazione.
- Un tenant che crea un trunk `ip` (UI o API) lo crea `pending`. Cambiare host, porta o modo di
  un trunk `ip` approvato lo riporta a `pending`. Gli altri campi non toccano l'approvazione.
- Solo i trunk `ip` `approved` entrano nella configurazione generata (identify, endpoint); i
  `pending`/`rejected` sono saltati in generazione e non sono riconosciuti. Le rotte che li usano
  restano salvabili ma non instradano (avviso nella UI).
- Il controllo di unicità dell'host vale all'**approvazione** (409 se un altro trunk della
  piattaforma usa lo stesso host) e resta in creazione come oggi. Il messaggio verso il tenant non
  rivela quale tenant usa l'host (chiude l'oracolo M2 del pezzo 1: "Host non disponibile").
- Pagina di piattaforma "Trunk IP": richieste in attesa (tenant, nome, host, porta, data) con
  "Approva" e "Rifiuta" (motivo), elenco degli approvati con "Revoca" (torna `rejected`) e
  dettaglio. Server function con accesso `PlatformSession`.
- Migrazione del tenant: i trunk `ip` esistenti diventano `approved` (nessuna installazione
  reale esiste, ma il comportamento delle installazioni di sviluppo non cambia); con `down`.
- API REST dei trunk: il campo `approval` compare in lettura; non è scrivibile dal tenant.

## Errori

- Elenco chiuso di messaggi verso il browser; 401 → redirect al login; 403 → messaggio "Accesso
  negato" nella pagina; 503 → pagina di servizio non disponibile come oggi.
- MongoDB o ARI non raggiungibili: la pagina risponde e mostra "non disponibile" nelle parti che
  ne dipendono (stato di registrazione, chiamate), non un errore della pagina intera.

## Test

- Strato di servizio: test che REST e server function producono gli stessi esiti e codici sugli
  stessi casi (valido, invalido, duplicato, riferimento mancante, conflitto, host non disponibile,
  trunk `ip` in attesa), compresi rigenera password e riordino delle priorità.
- Server function: la sonda generica copre tutte quelle nuove (senza sessione, utente senza il
  permesso, livello appena inferiore); test d'isolamento fra tenant per ogni elenco.
- Pagine: rendering SSR con i testi attesi, stati vuoti, elementi di modifica assenti senza
  `Scrittura`, voci di sidebar filtrate per permesso, credenziali SIP mostrate solo nella
  risposta di creazione/rigenerazione.
- Approvazione dei trunk: `pending` non generato, `approved` generato, revoca, cambio host che
  riporta a `pending`, conflitto d'host all'approvazione, messaggio senza nome di altri tenant,
  migrazione.
- Test di installazione: le nuove pagine rispondono 200 con il tema per l'amministratore,
  403 per un utente senza permesso; il flusso end-to-end del pezzo 1 crea il trunk `ip` e lo fa
  approvare dalla piattaforma prima delle chiamate. Matrice ridotta (debian-12, alpine-3.22).
- Nessun browser automatico (vincolo della Fase 0): l'interattività lato client (anteprima della
  rotta, riordino, aggiornamento periodico) è provata con test unitari delle funzioni pure e con
  le server function, non eseguendo il WASM.

## Rischi

- Dimensione del binario e del WASM con molte pagine: misurata e riportata.
- Collisione fra percorsi delle pagine e API REST esistenti: deciso nel piano, con test che le
  risposte REST esistenti restano identiche.
- Componenti rust-ui mancanti nel registro per Leptos: in quel caso componenti minimi scritti a
  mano, dichiarati nel report.

## Scostamenti decisi in esecuzione

Decisioni prese durante l'esecuzione del piano (righe `Ruling:` del ledger
`.superpowers/sdd/2026-10-18-phase1-ui-pages/progress.md`, task 1-8, più le correzioni della
fix-wave finale). Prevalgono sul testo sopra. Le voci minori rinviate ("minor (deferred)" del
ledger) non prese dalla fix-wave finale restano aperte (elenco in `docs/progress/JOURNAL.md`).

Strato di servizio ed errori:

- **`ServiceError` più ricco** (Task 1): varianti `Malformed{field,message}` (400),
  `ReferenceMissing{field,message}` e `HostUnavailable{message}`, poi `HostHeld{by}` (409, solo
  verso la piattaforma) e `Modified` (409, "trunk modificato, ricaricare"). Servono a non
  cambiare codici e corpi delle API REST esistenti.
- **Riordino delle rotte in uscita** in tre scritture non atomiche con ripristino; la priorità
  temporanea è `max+1` (la rotta bloccata a metà è valutata per ultima, non per prima), con
  ripiego sulla più piccola libera solo se `u32::MAX` è occupato.
- **Messaggio d'errore della password** che contiene il valore: la UI non lo mostra né lo
  registra; l'elenco chiuso dei messaggi è imposto in serializzazione (`ser()` di
  `ManageError` sanitizza ogni messaggio fuori elenco), non solo per convenzione.

Trunk IP approvati dalla piattaforma (correggono "resta in creazione come oggi" e "409 se un
altro trunk della piattaforma usa lo stesso host"):

- **Contano solo i trunk vivi** (`ip` approvati e `registration`). In creazione e modifica dal
  tenant: stesso tenant come oggi (ogni altro trunk, in qualunque stato); fra tenant, per un
  trunk `ip` nessun controllo (il conflitto si vede all'approvazione, il che chiude l'oracolo
  M2); per un trunk `registration` conflitto solo con i trunk `ip` approvati. All'approvazione:
  conflitto con ogni trunk vivo di qualunque tenant, escluso il trunk stesso; i trunk in
  attesa o rifiutati non contano. Un tenant può quindi creare un trunk `ip` in attesa su un
  host già occupato: verrà bloccato all'approvazione. La generazione non cambia.
- **Conflitto all'approvazione con tenant e nome** dei trunk che occupano l'host, solo verso
  la piattaforma (`HostHeld`); verso il tenant il messaggio resta quello di prima, senza nomi.
- **Modifica condizionata a ciò che è stato letto** (host, porta, modo): una modifica da una
  lettura vecchia risponde `Modified` invece di approvare un host non controllato; lo stesso
  per l'approvazione di un trunk cambiato o sparito dopo la lettura.
- **"Richiedi di nuovo l'approvazione"**: un trunk rifiutato torna in attesa, solo su azione
  del tenant (nella pagina del trunk; nessuna API REST nuova).
- **`created_at` in secondi Unix** nel tipo della piattaforma.
- **Migrazione**: `down` seguito da `up` rende approvati anche i trunk in attesa o rifiutati
  (documentato nello step).
- **Rifiuto e revoca con motivo facoltativo** (al massimo 500 caratteri); la revoca porta il
  trunk a `rejected` con il motivo. Le azioni della piattaforma portano host e porta mostrati
  dalla pagina (`*_as_seen`): se il tenant li ha cambiati, l'esito è "Il trunk è stato
  modificato dal tenant, ricaricare la pagina" e di regola il trunk non viene toccato. Solo
  l'approvazione è condizionata nel database; un rifiuto o una revoca in corsa con una modifica
  del tenant lo lascia rifiutato (direzione sicura: il tenant chiede di nuovo l'approvazione).
- **Nessuna pagina di dettaglio** per i trunk IP della piattaforma (la spec dice "e
  dettaglio"): ogni riga mostra già descrizione, host e porta, data, motivo e trunk in
  conflitto, e il piano non dichiarava un percorso di dettaglio.
- **Avviso "rotta con trunk non approvato"** mostrato a chi vede la rotta anche senza
  `Trunks: Elenco`: riguarda il proprio tenant e chi gestisce le rotte deve sapere che la rotta
  non instrada; si mostra solo lo stato, nessun dettaglio del trunk. Lo stesso vale per "Prova
  un numero".

Pagine:

- **Form con controlli nativi**: `<select>` e `<input type=checkbox>` nativi (o campi nascosti)
  dove serve l'invio, perché `select` e `checkbox` del registro rust-ui non sono controlli di
  form.
- **Dialoghi e select solo nell'albero renderizzato dal server**: nessun dialogo creato solo
  dal client (gli id di `use_random` differiscono fra SSR e client e il dialogo non si
  aprirebbe). Per questo le pagine di gestione usano `SsrMode::Async` (i dialoghi devono stare
  nell'HTML del server).
- **Modifiche solo con JavaScript** (avviso `noscript`): senza JavaScript la password SIP
  generata non sarebbe mostrabile; ricerca e ordinamento funzionano anche senza (`?q=`).
- **Nome `new` rifiutato** come identificatore di trunk e rotte (collide con `/new`): le API
  REST rispondono 400/422 a un trunk o una rotta di nome `new`. Dalla fix-wave finale anche
  come numero di interni e code (dominio e strato di servizio, stesso validatore
  `validate_name`): le API REST rispondono 400, come a un numero non valido; messaggio e
  suggerimento del campo lo dicono.
- **Porta 0 rifiutata dalla UI** e ricarica con redirect dopo il salvataggio di trunk e rotte.
- **Anteprima della rotta** (`route_preview`) nell'ordine reale del dialplan generato (strip,
  poi `FILTER`), non in quello del piano: il dialplan generato è l'autorità.
- **"Server SIP" proposto dall'host della richiesta**: dietro un proxy inverso che riscrive
  `Host` il valore mostrato può essere quello interno; la correzione è rinviata alla Fase 11
  (il pannello lo avvisa già). Gli altri minori di usabilità delle review sono stati corretti
  nei fix round.
- **Blocchi dell'eliminazione e permessi degli altri moduli** (fix-wave finale): i nomi delle
  rotte (in `extension_blockers`, `queue_blockers`, `trunk_blockers`) solo con
  `Routes: Elenco`, i numeri delle code (in `extension_blockers`) solo con `Queues: Elenco`;
  agli altri il conteggio ("2 rotte che non puoi vedere"). Lo stesso per il messaggio
  dell'eliminazione rifiutata (`InUse`): "Il trunk è usato da 2 rotte che non puoi vedere".
  Le API REST non cambiano (409 con corpo vuoto).
- **Collegamenti al dettaglio solo con `Lettura`** (fix-wave finale): negli elenchi di
  interni, code, trunk e rotte il numero o il nome è un collegamento solo con `Lettura` sul
  modulo (con solo `Elenco` il dettaglio risponderebbe "Accesso negato"); lo stesso per il
  membro di una coda, che porta all'interno solo con `Extensions: Lettura` (il nome resta con
  `Elenco`).
- **Password del trunk oscurata in `Debug`** (fix-wave finale) anche in `NewTrunk`,
  `TrunkChanges`, nei moduli REST e negli argomenti di `trunk_create`/`trunk_update` (tipo
  `TrunkPassword`, stringa nel modulo).
- **Destinazione mancante** di una rotta in entrata segnata "102 (non esiste)", come il trunk
  mancante di una rotta in uscita (fix-wave finale).
- **Dimensione del WASM** misurata e rinviata alla Fase 11 (ottimizzazione di profilo,
  `wasm-opt`, suddivisione): la spec chiede solo di misurarla. Il primo caricamento scarica
  circa 3,2 MB non compressi.

Test di installazione (Task 8):

- **Approvazione con la server function della pagina**, non con un'API REST di piattaforma
  (non ne è stata creata nessuna): `POST /api/platform_trunk_approve` con la sessione di
  piattaforma, `Origin` uguale all'host e host e porta come li mostra la pagina. Prima
  dell'approvazione il test verifica che il provider non sia riconosciuto (INVITE senza
  credenziali al DID → 401 o 403, nessun INVITE all'interno), oltre all'assenza di `match` e
  dell'endpoint.
- **Utente senza il modulo**: un ruolo `solo-stato` (le sole grant del modulo `Stato`) creato
  in MongoDB come il ruolo `senza-stato` della Fase 0, perché `senzastato` ha tutti i moduli
  di gestione.
- **Dimensioni misurate** (build del 2026-10-24): binario di release 72537744 byte (38945608
  il 2026-10-16), tarball 22160285, WASM 3243408 (1143782 con `gzip -9`), JS 28257, CSS 56562.
  Dopo la fix-wave finale: WASM 3256692 (1148761 con `gzip -9`), font 740216 (due `.woff2`).
- **Dimensione del binario** quasi raddoppiata (SSR di Leptos e pagine): misurata e rinviata
  alla Fase 11 insieme al WASM (profilo di release, `strip`, LTO); la spec chiede solo di
  misurarla.
- **Due commit** (test e documenti) al posto del messaggio unico del piano per il Task 8: il
  contratto chiede commit man mano, il contenuto è lo stesso.
- **Matrice ridotta del Task 8** (debian-12 e alpine-3.22, explicit e rendered) eseguita sul
  codice di `182d5c9`; la fix-wave finale non l'ha rieseguita (cambiano solo pagine, server
  function e validazione di `new`; il test di installazione non crea interni o code di nome
  `new` né usa i blocchi dell'eliminazione).
