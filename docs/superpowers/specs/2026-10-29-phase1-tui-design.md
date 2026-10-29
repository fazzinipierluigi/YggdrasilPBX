# TUI di amministrazione (Fase 1, pezzo 3) — design

Stato: approvato dall'utente il 2026-10-29.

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
