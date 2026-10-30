# TUI di amministrazione (Fase 1, pezzo 3) — design

Stato: approvato dall'utente il 2026-10-29; implementato sul branch `feat/phase1-tui` (merge in `develop` non ancora eseguito). Scostamenti nell'ultima sezione.

## Intento

L'operatore che ha solo SSH sulla macchina del centralino deve poter fare dal terminale quello che
fa dalla UI web, anche quando la UI web non è raggiungibile: accendere e spegnere il centralino,
modificare la configurazione, vedere le chiamate attive e i log di Asterisk in tempo reale. Parole
dell'utente: "La TUI deve essere una copia della web ui [...] e deve funzionare in ssh anche con il
servizio web fermo".

La TUI non è un secondo prodotto: è un'altra vista sullo stesso processo e sulle stesse regole
(kickoff §4.5). Nessuna regola di dominio va riscritta nella TUI.

## Decisioni dell'utente

1. **Copia della UI web.** La TUI copre tutto ciò che la UI web offre oggi (Fase 1, pezzi 1 e 2):
   dashboard con i conteggi, interni, code, trunk, rotte in uscita, rotte in entrata, chiamate
   attive del tenant; per la piattaforma: approvazione dei trunk IP e chiamate attive di tutti i
   tenant. In più, cose che la UI web non ha: log di Asterisk in tempo reale, avvio e arresto.
2. **Due situazioni, entrambe da gestire.**
   - Servizio `yggdrasil` acceso: la TUI si collega al processo in esecuzione attraverso un canale
     locale, non HTTP, e lavora attraverso di lui. Funziona anche se la parte web non è
     raggiungibile (firewall, certificato, porta).
   - Servizio fermo: la TUI lo dice chiaramente e permette di avviarlo; poi si collega.
3. **Accendere e spegnere** sono due comandi distinti: avvio/arresto di Asterisk (le chiamate),
   lasciando acceso `yggdrasil`; avvio/arresto del servizio `yggdrasil` intero.
4. **Accesso.** Il canale locale è accessibile solo all'utente di sistema del servizio
   (`yggdrasil`) e a root. All'avvio la TUI chiede utente e password, gli stessi della UI web:
   amministratore della piattaforma (vede tutto, compresi avvio/arresto e trunk IP) oppure utente di
   un tenant (vede solo il suo tenant, con i suoi permessi `Modulo`/`Livello`, come nella web).
5. **CDR e log delle chiamate fuori da questo pezzo.** Diventano il pezzo 4 della Fase 1 (CDR in
   MongoDB per tenant, ricerca, visibile in web e TUI). La TUI di questo pezzo lascia il posto per la
   sezione, ma non la implementa.
6. **Aspetto** (approvato su bozza): menu delle sezioni a sinistra, contenuto a destra, barra in
   alto con identità e stato di Asterisk e MongoDB, barra in basso con i tasti. Moduli di modifica in
   un riquadro con i campi uno sotto l'altro e gli errori accanto al campo. Conferma prima di ogni
   azione distruttiva o di avvio/arresto. Log che scorre in tempo reale, con pausa e filtro.
7. **Log senza login, solo dal disco** (approvato il 2026-10-29). Quando il login non è possibile
   (servizio fermo, in crash continuo, MongoDB irraggiungibile, setup mode senza amministratore),
   la TUI che gira come root o come utente `yggdrasil` legge i file di log direttamente dal disco,
   in sola lettura e senza login: sono file che quegli utenti leggono già con `tail`. Tutto il
   resto (configurazione, chiamate, avvio/arresto di Asterisk) richiede sempre il login sul canale.

```
┌ Yggdrasil PBX ─ piattaforma (admin) ───────────── Asterisk ● attivo  Mongo ● ok ┐
│ Stato        │ Tenant: acme ▾                                                  │
│ Chiamate     │ Interni                                         / cerca   n nuovo│
│ Interni      │ ───────────────────────────────────────────────────────────────  │
│ Code         │  100  Mario Rossi        ● registrato   in chiamata              │
│ Trunk        │  101  Ufficio            ○ non registrato                        │
│ Rotte uscita │  102  Magazzino          ● registrato                            │
│ Rotte entrata│                                                                  │
│ Trunk IP     │                                                                  │
│ Log Asterisk │                                                                  │
├──────────────┴──────────────────────────────────────────────────────────────────┤
│ ↑↓ muovi  Invio apri  n nuovo  e modifica  d elimina  Tab sezione  ? aiuto  q esci│
└────────────────────────────────────────────────────────────────────────────────┘
```

## Obiettivi

- `yggdrasil tui` (sottocomando dello stesso binario; `--config` come il servizio) apre la TUI.
- Con il servizio acceso: login, poi tutte le sezioni della tabella sotto, con gli stessi permessi,
  gli stessi messaggi d'errore (stessa lista chiusa) e lo stesso effetto delle azioni della UI web
  (stessa rigenerazione della configurazione e stesso reload di Asterisk).
- Con il servizio fermo: schermata che lo dice, con il comando per avviarlo (systemd o OpenRC, come
  installato da `install.sh`); dopo l'avvio la TUI attende che il canale locale risponda e passa al
  login.
- Avvio e arresto di Asterisk dal processo in esecuzione, senza fermare `yggdrasil` né la UI web.
- Log di Asterisk in tempo reale; anche il log di `yggdrasil` (il file di `[logging] path`), perché
  per l'operatore via SSH è la prima cosa da guardare quando qualcosa non va.
- Funziona in un terminale SSH standard (80×24 minimo), senza mouse, con colori ma leggibile anche
  senza (stato mai affidato al solo colore: testo accanto al pallino).

| Sezione TUI | Equivalente web | Permesso |
|---|---|---|
| Stato (dashboard, conteggi, Asterisk, MongoDB, avvio/arresto) | `/{t}/` e dashboard di piattaforma | come la web; avvio/arresto solo piattaforma |
| Chiamate | `/{t}/admin/calls`, `/platform/admin/calls` | `ActiveCalls: Elenco` / piattaforma |
| Interni (elenco, nuovo, dettaglio, modifica, rigenera password, elimina) | `/{t}/admin/extensions` | `Extensions` Elenco/Lettura/Scrittura |
| Code | `/{t}/admin/queues` | `Queues` |
| Trunk (con stato d'approvazione, richiesta di nuova approvazione) | `/{t}/admin/trunks` | `Trunks` |
| Rotte in uscita (con riordino e anteprima del numero) | `/{t}/admin/outbound-routes` | `Routes` |
| Rotte in entrata | `/{t}/admin/inbound-routes` | `Routes` |
| Trunk IP (approva, rifiuta con motivo, revoca) | `/platform/admin/trunks` | piattaforma |
| Log Asterisk / Log Yggdrasil | — (solo TUI) | solo piattaforma |
| CDR | — | pezzo 4 (voce presente, "disponibile in un prossimo aggiornamento") |

L'amministratore della piattaforma sceglie il tenant su cui lavorare (selettore in alto) per le
sezioni del tenant, come farebbe aprendo `/{t}/admin/...`. *Mia scelta:* stesso comportamento della
web per le sue sessioni di piattaforma; se oggi la web non permette alla piattaforma di gestire le
pagine di un tenant, la TUI non lo fa nemmeno — il builder verifica e si allinea alla web.

## Non obiettivi

- CDR e log delle chiamate (pezzo 4).
- Wizard di setup nella TUI: in setup mode la TUI dice che il setup va completato dalla UI web
  (`/setup`) e mostra solo lo stato del servizio e i log letti dal disco (decisione 7).
- Accesso remoto alla TUI senza SSH (il canale è locale per costruzione).
- Gestione utenti, ruoli e tenant: non esiste neanche nella web di oggi.
- Mouse, temi configurabili.

## Anti-obiettivi (sarebbe un fallimento anche se funziona)

- Regole duplicate: validazioni, controlli di permesso o rigenerazione riscritti nella TUI invece di
  usare lo strato di servizio (`crates/yggdrasil-server/src/services/`) e la stessa valutazione dei
  permessi della guardia della UI web.
- Una TUI che apre MongoDB per conto suo e scrive la configurazione mentre il servizio gira: le
  scritture passano sempre dal processo in esecuzione, che rigenera e ricarica.
- Credenziali SIP o password dei trunk visibili fuori dai casi in cui le mostra la web (creazione e
  rigenerazione), o scritte nel log, nella cronologia del terminale o nei file temporanei.
- Un canale locale raggiungibile da utenti di sistema diversi da `yggdrasil` e root, o che accetta
  comandi senza login.
- Una TUI che si blocca quando ARI o MongoDB non rispondono: come la web, le parti dipendenti
  mostrano "non disponibile" e il resto resta usabile.

## Vincoli

- Rust 2024, `ratatui` (kickoff §4.5), crate `yggdrasil-tui` già presente nel workspace (oggi vuoto).
  Il sottocomando vive nel binario `yggdrasil` (`crates/yggdrasil-server/src/main.rs`, oggi legge
  solo `--config`).
- Vincoli del progetto: nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione; suite
  `cargo test --workspace -- --test-threads=1`, fmt, clippy `-D warnings`; nulla installato
  sull'host; testi in italiano con accenti corretti; Linux soltanto.
- Il servizio gira come utente `yggdrasil` (systemd `packaging/yggdrasil.service`, OpenRC
  `packaging/yggdrasil.openrc`). Avviare o fermare il servizio richiede root: se la TUI non è root,
  lo dice e mostra il comando da eseguire con `sudo` (non tenta di elevarsi da sola).
- Risposte REST e comportamento della UI web invariati.
- Il test di installazione (`packaging/test/in-container-test.sh`) deve provare la TUI in modo
  non interattivo (vedi "Verifica").

## Come funziona (deciso)

- **Canale locale** (decisione utente: locale, non HTTP): socket Unix creato dal servizio all'avvio,
  in una directory accessibile solo a `yggdrasil` e root (permessi del file e della directory
  `0660`/`0750` o più stretti, gruppo `yggdrasil`). Il servizio lo apre anche se il listener HTTP non
  serve richieste per motivi di rete; se il socket esiste già e nessuno risponde, lo sostituisce.
- **Login sul canale**: stesse credenziali e stessa verifica della web (`yggdrasil-auth`). Il
  modulo di login ha tre campi: Tenant, Utente, Password. *Mia scelta:* Tenant vuoto significa
  amministratore della piattaforma; altrimenti è lo slug del tenant, come il `{t}` nell'indirizzo
  della web. Nessun tentativo su più tenant in sequenza (eviterebbe di rivelare in quali tenant
  esiste un nome utente). La web oggi non limita i tentativi ripetuti: il canale si allinea (nessun
  limite nuovo in questo pezzo). Dopo il login il canale porta
  l'identità (piattaforma, o utente + tenant) e ogni richiesta è autorizzata con la stessa
  valutazione dei permessi (ruoli, breakglass) della guardia della UI web.
- **Operazioni**: le stesse dei backend della UI web (`ManageBackend` e le funzioni `ui_*`), sopra lo
  strato di servizio. Errori come `ManageError` (campo + messaggio dalla lista chiusa).
- **Aggiornamenti in tempo reale**: chiamate attive, stato di Asterisk e di MongoDB, log. Il
  canale li spinge alla TUI o la TUI li chiede con la stessa cadenza della web (2 s per le chiamate):
  scelta del builder.
- **Avvio/arresto di Asterisk**: nuovo comando del supervisore. "Arresto" porta Asterisk a uno stato
  fermo per scelta dell'operatore, distinto dal crash: il supervisore non lo rilancia finché
  l'operatore non dà "Avvio"; la UI web e la TUI mostrano "fermato dall'operatore". *Mia scelta:*
  una modifica della configurazione mentre Asterisk è fermato dall'operatore rigenera i file ma non
  tenta il reload e non riavvia Asterisk (oggi un reload fallito riavvia): Asterisk carica la nuova
  configurazione al prossimo "Avvio". Lo stato fermo
  dura fino al riavvio del servizio (*mia scelta*: non persistente; al riavvio del servizio Asterisk
  riparte, come oggi). Chiamate in corso: l'arresto chiede conferma mostrando quante chiamate
  verranno interrotte.
- **Avvio/arresto del servizio**: la TUI usa il gestore dei servizi della macchina (`systemctl` o
  `rc-service`, rilevato come fa `install.sh`). *Mia scelta:* l'avvio, a servizio fermo, richiede
  solo root (non c'è nessuno con cui fare login); l'arresto richiede root e, a TUI collegata, una
  sessione di piattaforma, come l'arresto di Asterisk. L'arresto del servizio dalla TUI chiude anche
  la connessione della TUI, che torna alla schermata "servizio fermo".
- **Log**: il servizio legge le ultime righe e segue il file per la TUI. Log di `yggdrasil`: il file
  di `[logging] path`. Log di Asterisk: oggi Asterisk non scrive un log su file nella configurazione
  generata; il builder lo aggiunge (`logger.conf` nella configurazione minima, file in una directory
  del servizio, con rotazione o dimensione limitata) o cattura l'uscita del processo — scelta del
  builder, purché il log sia leggibile anche dopo un riavvio di Asterisk. Il log è visibile solo alla
  piattaforma (contiene dati di tutti i tenant).
- **Log senza servizio** (decisione 7): a servizio fermo, in crash o in setup mode la TUI legge
  direttamente i file di log (log di `yggdrasil` da `[logging] path` del file di configurazione,
  più `openrc.out.log`/`openrc.err.log` su OpenRC; log di Asterisk dalla sua directory) se il
  processo ha i permessi per leggerli; altrimenti dice di rilanciare con `sudo`. Nessuna scrittura,
  nessun comando, nessun dato di MongoDB in questa modalità.
- **Directory del socket**: compatibile con l'indurimento della unit systemd (`ProtectSystem=strict`):
  per esempio `RuntimeDirectory=yggdrasil` (`/run/yggdrasil`, modo `0750`) e l'equivalente nello
  script OpenRC (`checkpath`). Scelta precisa al builder.

## Lasciato al builder

- Protocollo sul socket (formato dei messaggi, versionamento minimo, framing).
- Struttura dei moduli dentro `yggdrasil-tui` e come condividere i tipi con `yggdrasil-ui` /
  `yggdrasil-server` senza dipendenze circolari.
- Tasti precisi (la bozza sopra è l'orientamento), aiuto con `?`.
- Cadenza degli aggiornamenti e dimensione del buffer dei log.
- Directory del socket e del log di Asterisk, nel rispetto dei permessi sopra.

## Verifica

- Test del canale: login giusto/sbagliato, utente di tenant che chiede dati di un altro tenant
  (rifiutato), utente con solo `Elenco` che chiede dettaglio o modifica (rifiutato), operazioni di
  scrittura che rigenerano e ricaricano come la web, password SIP solo nelle risposte di creazione e
  rigenerazione.
- Test del rendering della TUI con il backend di prova di `ratatui` (`TestBackend`): schermate
  principali, stato "non disponibile", servizio fermo, messaggi d'errore per campo.
- Test del supervisore: arresto per scelta dell'operatore non rilanciato, avvio che lo riporta
  `Running`, crash che continua a essere rilanciato.
- Test di installazione: con il servizio acceso, un comando non interattivo della TUI (o uno
  strumento di prova che parla il protocollo del socket) fa login, legge lo stato e crea un interno;
  un utente di sistema diverso da `yggdrasil`/root non riesce ad aprire il socket; arresto e avvio
  di Asterisk dal canale funzionano.

## Scostamenti decisi in esecuzione

Piano `docs/superpowers/plans/2026-10-29-phase1-tui.md`, eseguito sul branch `feat/phase1-tui`
(base `bc54901`) con subagent-driven-development; ledger
`.superpowers/sdd/2026-10-29-phase1-tui/progress.md`.

Decisioni del piano (non nella spec):

- Il canale riusa le funzioni `ui_*` della web con un contesto sintetico: stato, backend e una
  richiesta finta con il cookie di sessione firmato e un percorso `/tui/…`, così che nessuna
  funzione cambi firma e nessuno stato HTTP venga impostato. Nella TUI le credenziali SIP non
  propongono un server SIP (non c'è un host della richiesta).
- La piattaforma non ha sezioni del tenant né un selettore del tenant: la web non lascia usare le
  pagine di un tenant con una sessione di piattaforma, e la TUI fa lo stesso.
- Il socket si legge da `config.toml`, sezione facoltativa `[tui] socket`, predefinito
  `/run/yggdrasil/tui.sock`. Il log di Asterisk è `asterisk.log` nella directory di `[logging]
  path` (nell'installazione `/var/log/yggdrasil/asterisk.log`), con percorso assoluto in
  `logger.conf`: la TUI lo trova dal solo `config.toml`, senza MongoDB.
- Il log di Asterisk occupa al massimo due file da 10 MiB (`asterisk.log` e `asterisk.log.1`).
  Il piano lasciava al builder come farlo riaprire ad Asterisk: la scelta è la rotazione per
  copia e svuotamento sul posto, che non richiede ad Asterisk di riaprire il file.
- Due modalità non interattive, per il test di installazione e per gli script: `yggdrasil tui
  --raw` (righe JSON del protocollo da stdin al socket e ritorno, dopo l'handshake) e `yggdrasil
  tui --logs yggdrasil|asterisk [--lines N]` (ultime N righe, 50 predefinite, dal disco, senza
  login).
- "Servizio fermo" vuol dire socket assente o che rifiuta la connessione; un permesso negato dà
  invece "Serve root o l'utente yggdrasil: sudo yggdrasil tui". In esecuzione il comando dopo
  `sudo` è diventato quello lanciato (vedi le correzioni del Task 7 sotto).

Decisioni prese durante l'esecuzione (le righe "Ruling" del ledger):

1. Il Task 3 aggiunge un messaggio all'elenco chiuso della UI web: anche lì si ricostruisce il
   sito prima dei test del server, perché il binario incorpora il sito e una UI non ricostruita
   può divergere.
2. Il worktree ha un suo `target/`: il primo task costruisce il sito della UI nel worktree prima
   dei test del server, che senza `target/site` non compilano.
3. Il Task 1 non ha mostrato la fase rossa dei test: non si riscrive il task, ma i test nuovi
   delle correzioni vanno mostrati rossi prima dell'implementazione.
4. L'etichetta dello stato nuovo è "Fermato dall'operatore", con la maiuscola come le sorelle
   ("Fermo", "In esecuzione"), invece del testo minuscolo del piano.
5. Nel primo giro di correzioni del Task 1 entrano il percorso relativo di `[logging] path` e il
   permesso di reload rimasto in sospeso dopo l'avvio.
6. I due rilievi sulle credenziali del Task 2 (il `Debug` della risposta con il suo valore e
   l'errore di frame malformato che ripeteva parti dell'input) diventano requisiti del Task 3,
   dove il servizio inizia a scrivere nel log.
7. Il servizio rifiuta in silenzio `SubscribeLog` e `Logout` non permessi: il client della TUI
   non attende una risposta a questi due messaggi e offre i log solo alla piattaforma.
8. Il timeout di una chiamata sul canale (10 s) diventa un errore "servizio non disponibile" con
   la connessione mantenuta, non una disconnessione: con MongoDB fermo il servizio può impiegare
   circa 30 s a rispondere, e la TUI non deve cadere in un ciclo di disconnessioni e login. Si
   disconnette solo quando il canale si chiude.
9. Nel giro di correzioni del Task 5 entrano anche diversi rilievi minori economici; la
   divisione di `app.rs` passa al Task 6; la gestione di SIGTERM e SIGHUP e i tasti di sezione
   attivi con il focus sul menu restano aperti.
10. Nel giro di correzioni del Task 6 entrano la prova a 80 colonne con un'asserzione vera per
    tutte le sezioni, la risposta tardiva del dettaglio, i membri delle code ordinati e "nome non
    visibile" come nella web, i testi dell'anteprima e dello stato di registrazione condivisi
    con la web, il modulo che supera 80×24 (ora scorre) e il riordino disattivato con un filtro
    attivo.
11. La rotazione del log di Asterisk non entra nel test di installazione: è coperta dai test
    unitari del supervisore, e con la copia e lo svuotamento non c'è una riapertura di Asterisk
    da provare. Resta non provato end-to-end il comportamento con l'Asterisk reale oltre i 10
    MiB.

Correzione del Task 7: `yggdrasil tui` lanciato da un utente che non può leggere `config.toml`
(`/etc/yggdrasil` è `0750 root:yggdrasil`) usciva con 1 e "Errore di configurazione (…):
Permission denied", senza dire di usare `sudo` come chiede la spec. Ora esce con 3 e lo stesso
messaggio del socket non accessibile ("Serve root o l'utente yggdrasil: sudo …").
Il test di installazione lo prova con l'utente `nobody`, insieme al caso di una configurazione
leggibile, dove a fermarlo è la directory `/run/yggdrasil` (`0750`).

Seconda correzione del Task 7 (dalla review): il binario installato non è nel `PATH`, quindi
il testo fisso `sudo yggdrasil tui` suggeriva un comando che non funziona. Ogni invito a `sudo`
della TUI (permesso negato su socket o `config.toml`, `--raw` con codice 3, schermata del
servizio fermo senza root, log dal disco non leggibile) ripete ora il comando lanciato:
`argv[0]` così com'è più gli argomenti originali, quotati per la shell quando contengono spazi
o metacaratteri (per esempio `sudo /var/lib/yggdrasil/current/yggdrasil tui --config X`). Il
messaggio di `--raw` dice anche "serve root o l'utente yggdrasil" invece di "il gruppo del
servizio", perché il servizio controlla l'UID e non il gruppo.

Correzioni della review finale (fix-wave unica sul branch):

- Decisione 7 completata: con il servizio acceso ma il login impossibile (MongoDB
  irraggiungibile) la TUI restava sul login senza i log. Ora Ctrl+L dal login (tasto non
  testuale, nella barra dei tasti) apre i log dal disco con le stesse regole della schermata
  del servizio fermo; Esc torna al modulo.
- Una risposta del canale che serializzata supera 1 MiB non chiude più la connessione: il
  servizio risponde allo stesso `id` con "servizio non disponibile" e un `warn!` con il nome
  dell'operazione.
- Un utente che apre il socket ma non è root né l'utente del servizio (per esempio un membro
  del gruppo `yggdrasil`) riceveva una chiusura muta e vedeva "servizio fermo". Ora il servizio
  legge il suo `Hello`, risponde `Bye` "Serve root o l'utente yggdrasil" e chiude; il client lo
  tratta come il permesso negato sul socket (schermata con l'invito a `sudo`, `--raw` con codice
  3). Il testo sta nel protocollo della TUI (`PEER_DENIED`), non nell'elenco chiuso della web: la
  web non lo mostra mai.
- Un login senza risposta entro 10 s chiude la connessione e la riapre (a differenza delle
  chiamate, Ruling 8): una risposta tardiva del login non viene mai letta da un tentativo
  successivo. Il modulo torna con tenant e utente già scritti e "servizio non disponibile".
- Nome e classificazione delle operazioni (`Op::name`, `Op::is_platform`) con `match`
  esaustivi, senza serializzare gli argomenti (la password di un trunk).

Dopo la fix-wave: suite 912 passati, 0 falliti; binario `yggdrasil` 76051896 byte, tarball
23376078, WASM 3259018; sezione 16e con 29 verifiche (2 nuove per il membro del gruppo
`yggdrasil`): debian-12 617 / 626 e alpine-3.22 618 / 627 (explicit / rendered), tutte verdi.

Packaging: `RuntimeDirectory=yggdrasil` e `RuntimeDirectoryMode=0750` nella unit systemd;
`checkpath -d -m 0750 -o yggdrasil:yggdrasil /run/yggdrasil` in `start_pre` dello script OpenRC
(con OpenRC la directory resta fra uno stop e il successivo avvio; il socket lo rimuove il
servizio uscendo).

Misure (build di release del 2026-10-29): binario `yggdrasil` 76081352 byte (72537744 dopo il
pezzo 2: la TUI aggiunge circa 3,5 MB; misura dopo il giro di correzioni del Task 7), tarball 23397402 byte, WASM della UI 3259018 byte. Test
di installazione, sezione 16e nuova (27 verifiche) più 2 verifiche in 17 e 5 in 18: debian-12
615 / 624 e alpine-3.22 616 / 625 (explicit / rendered), tutte verdi. L'interfaccia a schermo
è provata solo con il backend di prova di `ratatui`; la rotazione di `asterisk.log` solo con i
test unitari.
