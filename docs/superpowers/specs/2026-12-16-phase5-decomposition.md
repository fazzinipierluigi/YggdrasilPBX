# Fase 5 — Instradamento dinamico e Attuatori: scomposizione in pezzi

Data: 2026-12-16. Fonte: `docs/kickoff.md` §0.1, §4.1, §6.1-§6.2 e §15 («Fase 5 — Instradamento
dinamico e Attuatori: mantenendo rigorosamente la distinzione di §0.1»), catalogo
`docs/feature-catalog.md` §12, ADR-0002 (sandbox), ADR-0005 (chiamate degli interni in Stasis),
roadmap `docs/roadmap.md`.

## Perché

Un centralino che sa solo eseguire una configurazione fissa non parla con il resto dell'azienda.
Due esempi dell'utente danno la misura:

- **Instradamento dinamico**: «controlla sul CRM se il chiamante è un cattivo pagatore; se sì
  dirottalo all'amministrazione, altrimenti lascialo proseguire verso l'interno desiderato».
- **Attuatore**: «un interno 600 che, quando chiamato, apre un cancello tramite una chiamata API».

Successo: l'amministratore del tenant, senza scrivere codice Rust né toccare il dialplan, compone
dal pannello una sequenza di passi (chiamate HTTP, condizioni, script, audio, cifre, trasferimenti)
e la aggancia al percorso di una chiamata (instradamento dinamico) o a un numero chiamabile
(attuatore). Se il CRM è lento o giù, la chiamata non resta mai appesa.

Anti-obiettivi (fallimento anche se funziona):
- **instradamento dinamico e attuatori fusi in un'unica entità** (§0.1, punto su cui l'utente ha
  già corretto una versione precedente): due collezioni, due pagine, due moduli di permesso, due
  capitoli della documentazione;
- una chiamata ferma in silenzio perché un'API esterna non risponde;
- segreti (chiavi API, password) in chiaro nella configurazione dei passi, nei log, nell'audit, nel
  registro delle esecuzioni o visibili allo script;
- uno script che, senza un permesso esplicito, legge file, apre reti o lancia programmi;
- un comportamento diverso fra debian-12 e alpine-3.22.

## Decisioni dell'utente (2026-12-16)

1. **Tutto in Fase 5, sandbox compresa**: il passo «esegui script» e `muspell` si costruiscono
   adesso, non in Fase 6.
2. **Vincolo di sola lettura dell'instradamento dinamico: per convenzione (approccio B)**.
   Instradamento dinamico e attuatori usano lo **stesso repertorio di passi**; il sistema non
   impedisce le scritture nell'instradamento dinamico. La distinzione resta nel modello dati,
   nella UI e nella documentazione: l'instradamento dinamico è una **destinazione** e finisce
   sempre con «vai a destinazione X»; l'attuatore è un **interno** con un numero e può finire con
   un riaggancio. La UI avverte che l'instradamento dinamico non deve produrre effetti esterni.
3. **Editor dei passi: lista con rami (approccio A)**: passi in colonna, con un passo
   «Se … allora … altrimenti …» che contiene sotto-liste; solo componenti rust-ui; stessa forma
   in JSON nella v1 e in TUI.
4. **Linguaggi degli script: JavaScript e Python, niente bash** (conferma del kickoff §6.2 dopo
   discussione): interpreti incorporati in `muspell`, rete e segreti mediati dal server, `exec`
   solo con un permesso esplicito. Ordine: prima JavaScript, poi Python, poi i driver dei
   database.
5. **Ordine dei pezzi: prima il valore (approccio 1)**: portafoglio, motore e attuatori,
   instradamento dinamico, poi la sandbox a scalini.
6. **Portafoglio credenziali in Fase 5** (proposta del progettista non contestata): le chiavi
   delle API dei passi HTTP e degli script stanno nel portafoglio fin dal primo giorno; la Fase 6
   aggiunge i provider AI.
7. **Script e permessi forti: solo `ExecGrant` in Fase 5** (approccio B fra tre: tutto, solo
   programmi, nessuno). Uno script può lanciare programmi del sistema se il tenant lo chiede e
   l'amministratore della piattaforma lo approva. Le API del centralino per gli script
   (`PbxApiGrant`) arrivano in Fase 6 con gli agenti: fino ad allora il tipo esiste ed è sempre
   rifiutato. Trasferimento e riaggancio restano passi del motore.

## Approcci considerati

### Vincolo di sola lettura dell'instradamento dinamico

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | Imposto dal sistema: HTTP solo `GET`/`HEAD`, script senza `exec` né API di scrittura, niente trasferimento o riaggancio nei passi | §0.1 garantita dal codice | un CRM che vuole una `POST` anche per cercare non si usa |
| **B** | Per convenzione: stessi passi, l'instradamento finisce con una destinazione, la responsabilità è dell'amministratore | massima flessibilità, un solo repertorio | la distinzione è nel modello e nella UI, non nell'esecuzione |
| C | Come A, con `POST` ammessa se marcata «di sola lettura» | via di mezzo | una marcatura in più da spiegare |

Scelta dell'utente: **B**.

### Editor dei passi

| | Cosa | Contro |
|---|---|---|
| **A** | Lista con rami annidati | un flusso molto ramificato diventa profondo |
| B | Grafo su tela | rust-ui non ha una tela: andrebbe scritta a mano (regola «rust-ui alla lettera»); nessun equivalente in TUI |
| C | Solo script con libreria di passi | esclude chi non programma |

Scelta dell'utente: **A**.

### Linguaggio degli script

| | Cosa | Contro |
|---|---|---|
| bash | script di sistema con `curl`/`jq` | richiede `execve` (cade il pilastro di ADR-0002), niente controllo per host, segreti in argv/env, alpine non ha bash, JSON fragile |
| **JS + Python incorporati** | QuickJS (rquickjs) e RustPython in `muspell` | RustPython pesante e incompleto; driver dei database da esporre dal lato Rust |

Scelta dell'utente: **JS + Python**, JS per primo.

### Ordine dei pezzi

| | Ordine | Contro |
|---|---|---|
| **1** | portafoglio → motore e attuatori → instradamento dinamico → muspell e JS → Python → database | un problema serio della sandbox emerge al pezzo 4-5 (tocca solo lo script) |
| 2 | muspell → JS e Python → portafoglio → motore → instradamento | tre pezzi senza niente di usabile; motore progettato senza un flusso vero |
| 3 | sandbox in parallelo al motore | due worktree con build e container Mongo insieme: vietato dalle regole di sviluppo |

Scelta dell'utente: **1**.

## Perimetro della fase

Dentro:
- **Portafoglio credenziali del tenant** (`yggdrasil-vault`): segreti cifrati a riposo, usati per
  riferimento (id), mai mostrati dopo la creazione.
- **Motore dei passi** condiviso (`yggdrasil-heimdall`): modello dei passi, variabili, esecuzione
  dentro Stasis, limiti, registro delle esecuzioni.
- **Attuatori**: interni chiamabili con numero proprio che eseguono una sequenza di passi.
- **Instradamento dinamico**: destinazione nuova, usabile ovunque si sceglie una destinazione.
- **`muspell`** e `yggdrasil-sandbox`: isolamento (Landlock, seccomp, rlimit) e permessi
  (ADR-0002); JavaScript, Python, driver dei database.
- Tutto da **API v1** (con OpenAPI e audit), **pannello** e **TUI**, con le convenzioni della
  Fase 4.

Fuori:
- Agenti AI, provider AI nel portafoglio, Tool MCP/API/Script degli agenti, tool di sistema
  (Fase 6). `muspell` e il portafoglio sono fatti in modo che la Fase 6 li riusi senza rifarli.
- Editor a grafo, bash, PHP, librerie Python con estensioni C (ADR-0002).
- Code (`Queue()`) come luogo in cui eseguire passi a metà attesa: Fase 7.
- Minori e backlog dei pezzi: Fase 11.

## Uscita della fase

Su un'installazione pulita, su debian-12 e alpine-3.22:
1. l'amministratore del tenant salva nel portafoglio una chiave API; il valore non compare più in
   nessuna risposta, log, audit o registro;
2. crea l'attuatore 600 con un passo HTTP che usa quella chiave; un telefono chiama il 600, il
   server esterno di prova riceve la richiesta con la chiave, il chiamante sente l'audio di
   conferma e la chiamata si chiude;
3. crea un instradamento dinamico che interroga un CRM di prova e, secondo la risposta, manda la
   chiamata all'interno A o alla coda B; lo usa come destinazione di una rotta in entrata; con il
   CRM spento o lento la chiamata va alla destinazione di ripiego entro il tempo massimo;
4. un passo script in JavaScript e uno in Python leggono la risposta del CRM e decidono la
   destinazione; senza permesso lo script non apre reti, non legge file, non lancia programmi;
   con il permesso di rete verso un host lo raggiunge e solo quello; con un `ExecGrant` approvato
   dalla piattaforma lancia quel programma e solo quello;
5. uno script interroga un database (PostgreSQL, MySQL/MariaDB, SQL Server e MongoDB, come
   chiede il kickoff §6.2) con le credenziali del portafoglio;
6. ogni esecuzione compare nel registro con i passi, i tempi e l'esito;
7. tutto si gestisce da API v1, pannello e TUI, con le prove end-to-end nelle sezioni nuove.

## Regole comuni (valgono per tutti i pezzi)

- **Due domini separati** (§0.1): collezioni `dynamic_routes` e `actuators`, pagine diverse,
  moduli di permesso diversi (`DynamicRoutes`, `Actuators`), sezioni della v1 diverse
  (`/api/v1/dynamic-routes`, `/api/v1/actuators`). Condividono solo il tipo dei passi e il motore,
  in `yggdrasil-heimdall`.
- **Repertorio dei passi** (decisione 2: uguale per i due domini):
  HTTP (qualunque metodo, intestazioni, corpo, credenziale dal portafoglio, estrazione di valori
  dalla risposta JSON in variabili), Se/altrimenti (condizioni su variabili: uguale, diverso,
  contiene, maggiore/minore, esiste, regex; combinate con «tutte»/«almeno una»), Imposta
  variabile, Attesa, Script (dal pezzo 4), Riproduci audio (libreria del tenant), Leggi cifre
  (in una variabile, con tempo e numero massimo di cifre), Vai a destinazione (qualunque
  `Destination`, compreso un altro instradamento dinamico), Riaggancia.
  Proposta del progettista: nessun passo «salta a» né cicli; la sola struttura è la lista con
  rami, quindi ogni esecuzione termina.
- **Fine di una sequenza**: un instradamento dinamico deve finire su ogni ramo con «Vai a
  destinazione»; un ramo che finisce senza porta alla destinazione di ripiego. Un attuatore che
  arriva in fondo riaggancia.
- **Variabili** (proposta): in partenza numero e nome del chiamante (nome dalla rubrica), numero
  chiamato, tenant, data e ora nel fuso del tenant, id della chiamata; nei campi di testo dei
  passi con una sintassi di modello (per esempio `{{caller.number}}`), scelta nel pezzo 2.
- **Esecuzione**: dentro un'applicazione Stasis del server, sul canale della chiamata, nello stile
  di ADR-0005; il dialplan resta responsabile di instradamento e destinazioni. Una ADR nuova
  (ADR-0007) nel pezzo 2 decide applicazione, ingresso dal dialplan, ritorno al dialplan per «Vai
  a destinazione» e ripiego.
- **Ripiego** (proposta): se il server non risponde o non è connesso, l'instradamento dinamico va
  subito alla sua destinazione di ripiego (obbligatoria) con lo schema `TIMEOUT(absolute)` di
  ADR-0005; l'attuatore riproduce un audio di servizio non disponibile e riaggancia. Lo schema
  `TIMEOUT(absolute)` copre solo l'ingresso in Stasis (il server lo annulla appena prende il
  canale), non la durata della sequenza.
- **Tempi** (scelta del progettista dopo la revisione): due limiti distinti. (a) Ogni passo che
  aspetta un sistema esterno (HTTP, Script) ha un proprio tempo massimo (predefinito 5 s, massimo
  30 s); scaduto, il passo fallisce e il suo errore si gestisce come gli altri (nell'instradamento
  dinamico: ripiego, salvo un ramo «in caso di errore» deciso nel pezzo 2). (b) Ogni sequenza ha
  un tempo massimo complessivo più largo (predefinito 120 s, massimo 15 min), che comprende i
  passi col chiamante (audio, cifre, attesa); scaduto, l'instradamento dinamico va al ripiego e
  l'attuatore riaggancia. Così messaggio più codice cliente resta possibile anche
  nell'instradamento dinamico (decisione 2) e il CRM lento non tiene il chiamante oltre il limite
  del passo. Il motore tiene i due orologi.
- **Rete in uscita**: il passo HTTP e la rete degli script riusano la protezione SSRF dei webhook
  (pezzo 9 della Fase 4, `webhooks/net.rs`) e le reti interne aperte dalla piattaforma per il
  tenant; proposta del progettista: HTTP in chiaro solo verso le reti interne aperte (il cancello
  sulla LAN), HTTPS ovunque altrove.
- **Segreti**: dal portafoglio per id; il valore entra solo nella richiesta in uscita (o nella
  libreria dello script, senza diventare leggibile dal codice dello script quando il permesso è
  solo «usa come intestazione»: dettaglio del pezzo 4); mascherato nel registro.
- **Registro delle esecuzioni** (proposta): collezione per tenant con passi, durate, esiti ed
  errori, conservazione breve (come i 7 giorni dei webhook), corpi e numeri nascosti senza
  `PersonalData`; visibile nel pannello sulla pagina del singolo instradamento o attuatore.
- **Limiti** (proposta): profondità dei rami, numero di passi per sequenza, numero di
  esecuzioni contemporanee per tenant; valori nel pezzo 2.
- **Permessi**: tre moduli nuovi (`Vault`, `DynamicRoutes`, `Actuators`) con i livelli di oggi.
  I permessi degli script per rete, segreti e risorse li decide chi ha il modulo. `ExecGrant`
  (decisione 7): il tenant **chiede** il permesso per un programma preciso (percorso assoluto,
  argomenti ammessi) su uno script; l'amministratore della piattaforma lo **approva o rifiuta**
  da una lista delle richieste in attesa (pannello, TUI, v1 della piattaforma); una modifica
  dello script o della richiesta torna in attesa; audit di richiesta, approvazione e rifiuto.
  `PbxApiGrant` sempre rifiutato in Fase 5.
- **Convenzioni della v1, audit, pannello e TUI** come la Fase 4; prove end-to-end in sezioni
  nuove `f5a`, `f5b`, … di `packaging/test/in-container-test.sh`.

## I pezzi

Ogni pezzo segue il ciclo delle fasi precedenti: brainstorming, spec, piano, esecuzione con
sub-agent, revisione, prova end-to-end, merge locale in `develop`.

### Pezzo 1 — Portafoglio credenziali

`yggdrasil-vault`: segreti del tenant (nome, tipo — chiave API, utente e password, token Bearer,
stringa di connessione a database —, valore cifrato, note), creazione, sostituzione del valore,
cancellazione con controllo d'uso (un segreto usato da un passo non si cancella senza
conferma). Valore mai restituito dopo la creazione. Cifratura a riposo; la **strategia della
chiave maestra** (kickoff §6.1, mai decisa) si decide nella spec del pezzo, compreso il rapporto
con il backup (cosa contiene il backup e cosa serve per ripristinare i segreti). Modulo `Vault`,
v1, pannello, TUI, audit.

### Pezzo 2 — Motore dei passi e attuatori (senza script)

`yggdrasil-heimdall`: tipo dei passi, validazione, variabili e modelli, esecuzione in Stasis
(ADR-0007), limiti, registro delle esecuzioni. Attuatori: numero nel piano di numerazione degli
interni (controllo dei conflitti con interni, code, servizi), nome, passi; chiamabili da interni e
da destinazione. Editor a lista con rami nel pannello (rust-ui) e in TUI. Modulo `Actuators`.
Esempio del cancello verificato end-to-end con un server HTTP di prova.

### Pezzo 3 — Instradamento dinamico

Collezione `dynamic_routes`, `DestinationKind::DynamicRoute`, scelta come destinazione da rotte
in entrata, IVR, orari, ring group, nessuna risposta degli interni e ovunque oggi si sceglie una
destinazione. Destinazione di ripiego obbligatoria, tempo massimo complessivo, controllo dei
riferimenti (un instradamento usato non si cancella; catene fra instradamenti senza cicli).
Avviso nella UI sulla sola lettura (decisione 2). Modulo `DynamicRoutes`. Esempio del cattivo
pagatore verificato end-to-end con un CRM di prova.

### Pezzo 4 — `muspell`, isolamento e JavaScript

Binario `muspell` (una istanza per esecuzione), lato client `yggdrasil-sandbox`, permessi
tipizzati di ADR-0002 risolti a default-deny prima dell'avvio; Landlock, seccomp, rlimit, verifica
del supporto del kernel con comportamento dichiarato se manca. JavaScript con rquickjs; libreria
di base: HTTP mediato dal server (controllo per host, segreti, SSRF), JSON, accesso alle variabili
della chiamata, ritorno di variabili o di una destinazione. Passo Script nei due domini.
`ExecGrant` con il flusso di richiesta e approvazione della piattaforma (decisione 7): seccomp
ammette `execve` solo per i programmi approvati, con Landlock che ne limita l'esecuzione a quei
percorsi.
Distribuzione del secondo binario nel tarball e in `install.sh`; prove di fuga (file, rete,
`exec`, tempo, memoria) nella prova end-to-end.

### Pezzo 5 — Python

RustPython in `muspell` con la stessa libreria del pezzo 4 e lo stesso contratto di ingresso e
uscita. Limiti dichiarati nella UI (niente estensioni C). Scelta del progettista sul costo: si
accetta, nello stesso binario `muspell`, sempre una istanza per esecuzione (ADR-0002, niente
istanze tenute pronte); la spec del pezzo misura avvio e dimensione e, se l'avvio con la libreria
supera circa 1 s, carica solo i moduli della libreria standard che servono e alza per Python il
tempo predefinito del passo. Un binario separato solo se la dimensione del tarball raddoppia.

### Pezzo 6 — Database negli script

Driver per MySQL/MariaDB, PostgreSQL, SQL Server e MongoDB esposti dal lato Rust ai due
linguaggi, con credenziali dal portafoglio e permesso di rete verso l'host del database; limiti di
righe e di tempo. Pensato anche per i Tool Script della Fase 6.

## Lasciato alle spec dei pezzi

- Chiave maestra del portafoglio e backup (pezzo 1).
- Sintassi dei modelli di variabile, linguaggio delle condizioni, valori dei limiti, forma del
  registro delle esecuzioni, ADR-0007 (pezzo 2).
- Elenco preciso dei punti in cui l'instradamento dinamico si sceglie come destinazione
  (pezzo 3).
- Forma esatta dei permessi degli script, comportamento senza Landlock o seccomp nel kernel,
  esposizione dei segreti allo script (pezzo 4).
