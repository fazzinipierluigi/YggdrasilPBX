# Pagine di gestione della UI e trunk IP dalla piattaforma (Fase 1, pezzo 2) — design

Data: 2026-10-18. Stato: richiesto dall'utente senza mockup né revisione ("creale senza
revisione, nel modo più completo ed esaustivo possibile, senza dimenticare l'aspetto user
friendly; se non vanno le modificheremo a posteriori"). Le scelte di dettaglio sono del
progettista e sono marcate "(scelta)".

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
