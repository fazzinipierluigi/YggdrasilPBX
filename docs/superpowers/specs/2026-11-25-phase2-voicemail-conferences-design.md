# Voicemail e conferenze (Fase 2, pezzo 5) — spec

Data: 2026-11-25. Catalogo: §4 (`docs/feature-catalog.md`), roadmap Fase 2 pezzo 5.

Questa spec è stata scritta **in autonomia**, nella notte fra il 24 e il 25 novembre 2026, su
mandato dell'utente: «prendi le decisioni al mio posto e domani mattina mi farai un report con
tutte le scelte che hai preso al posto mio». Le scelte sono tutte del progettista. Ognuna è
elencata anche in `.superpowers/decisioni-notte-2026-11-25.md`, con il modo di tornare indietro.

Vale il principio fissato dall'utente nel pezzo 4: il software deve adattarsi a tutti ed è
compito di chi lo configura usarlo bene. Quindi **ogni comportamento che varia da un'azienda
all'altra è un'opzione, con un valore predefinito sensato**.

## Perché

Il §4 del catalogo è l'ultima famiglia di servizi che un centralino offre a ogni utente:
- lasciare un messaggio a chi non risponde e avvisarlo;
- riunire più persone sulla stessa chiamata.

Il pezzo 4 ha lasciato l'uscita «voicemail» del filtro segretaria in sospeso per questo pezzo.

## Obiettivi

- Casella vocale per interno: PIN, saluti, avviso per email con l'audio allegato, spia MWI sui
  telefoni.
- Uscita «voicemail» per interni, follow-me, ring group, code, IVR, rotte in entrata e filtro
  segretaria.
- Accesso alla casella dal telefono e consultazione dei messaggi dal pannello e dalla TUI.
- Sale di conferenza con PIN, moderatori e comportamenti configurabili, più vista dal vivo con
  i comandi silenzia ed espelli.
- Server SMTP per tenant, con una configurazione di riserva della piattaforma.
- Prova end-to-end con SIPp su Asterisk reale.

## Non obiettivi (questo pezzo)

- Portale self-service per l'utente finale (la Fase 6 è Web CTI).
- Trascrizione dei messaggi.
- Report di utilizzo della casella vocale: va nel pezzo 6 (registro e reportistica, §5).
- Registrazione delle conferenze: va nel pezzo 6, insieme alle registrazioni delle chiamate.
- WebRTC e video nelle conferenze.
- Caselle di gruppo condivise fra più interni e caselle senza interno.
- Messaggi salvati in MongoDB GridFS: restano file su disco, e il backup arriva nel §11.

## Anti-obiettivi

- Un tenant che ascolta o elenca i messaggi di un altro tenant.
- Un messaggio vocale che si perde perché l'email fallisce.
- Un chiamante esterno che entra in una conferenza senza PIN, quando la sala ne ha uno.
- Un PIN della casella o della sala che compare nei log.
- Un avviso email che parte verso un indirizzo non configurato dal tenant.

## Stato attuale (da cui si parte)

- Il tarball di Asterisk 22.11 contiene già:
  - `app_voicemail`, `res_pjsip_mwi`, `res_pjsip_mwi_body_generator`, `res_mwi_devstate`;
  - `app_confbridge`, `bridge_softmix`;
  - i prompt `vm-*` in italiano.
- Il tarball **non** contiene `res_mwi_external` né `res_ari_mailboxes`. Senza `app_voicemail`
  non c'è modo di pilotare la MWI.
- AMI è disattivato per scelta del progetto (`manager.conf` spento): le conferenze native non
  si possono comandare dal pannello.
- L'applicazione Stasis `yggdrasil-services` del pezzo 4 ha già:
  - bridge di mixaggio, membri muti, eventi DTMF (`StasisEvent::Dtmf`);
  - `play`, la riconciliazione alla riconnessione, il ramo di riserva.
- `DestinationKind` è pensato per aggiungere tipi nuovi (per esempio `voicemail`) senza
  migrare i documenti.
- `yggdrasil-vault` è ancora uno scheletro vuoto: i segreti, come le password SIP degli interni e dei trunk, stanno nel database del tenant e non escono mai da REST, pannello o TUI.
- Codici già usati: `*11`, `*12`, `*21`, `*45`, `*46`, `*47`, `*48`, `_*77X!`.

## Approcci considerati

- **A. Tutto nativo** (`app_voicemail`, `ConfBridge`). È robusto e non dipende da `yggdrasil`
  durante la chiamata. Le conferenze però non si potrebbero comandare dal pannello, perché AMI
  è spento e ARI comanda solo i canali in Stasis.
- **B. Tutto in Rust via ARI.** La casella vocale andrebbe riscritta tutta: menu, saluti e
  cartelle. In più la MWI richiede `res_mwi_external`, cioè ricompilare e rifirmare il tarball.
  Il costo è molto alto per un comportamento che `app_voicemail` offre già, con i prompt
  italiani.
- **C. Misto (scelto, mia scelta).**
  - **Voicemail nativa**: `voicemail.conf` è generato da `yggdrasil`, i file restano nello
    spool di Asterisk, e Rust si occupa di email, pannello e AstDB.
  - **Conferenze via ARI** nell'applicazione `yggdrasil-services`: comandi dal vivo e
    configurazione libera, sulla stessa base del paging.

## Decisioni

### 1. Casella vocale (entità `voicemail_box`, una per interno)

- **Campi e valori predefiniti:**

  | Campo | Valore predefinito |
  |---|---|
  | attiva | no |
  | PIN | 4-10 cifre, obbligatorio se la casella è attiva |
  | email per l'avviso | vuota |
  | allega l'audio | sì |
  | cancella dopo l'invio email | no |
  | lingua dei prompt | quella del tenant |
  | durata massima del messaggio | 180 s, da 10 a 600 |
  | numero massimo di messaggi | 100, da 1 a 1000 |
  | chiedi il PIN dal proprio telefono | sì |
  | saluto | «non disponibile», «occupato» o «nome» |

  Il saluto si registra dal telefono, come in `app_voicemail`.
- **Il PIN è un segreto:**
  - si salva nel database del tenant come le password SIP, campo mai restituito;
  - si scrive in chiaro solo in `voicemail.conf`, generato con permessi `0640`;
  - non compare mai in log, REST, pannello o TUI.

  Il pannello permette solo di impostarlo o reimpostarlo. Il proprietario lo cambia anche dal
  telefono: `app_voicemail` riscrive `voicemail.conf` e un osservatore di quel file riporta il
  nuovo valore nel database (§3, scostamento 1).
- **Contesti:** una casella vive nel contesto `tenant-{slug}` di `voicemail.conf` (scostamento
  3). Lo spool di un tenant è separato per costruzione.
- **Quando squilla la casella, per l'interno:**
  - nessuna risposta: sì, predefinito con casella attiva;
  - occupato: sì;
  - non disponibile, cioè non registrato: sì.

  Ognuna è un'opzione dell'interno. Il saluto dipende dal caso: «occupato» oppure «non
  disponibile». Con «nessuna risposta» l'interno squilla per un tempo scelto, anche questo
  opzione dell'interno: da 5 a 120 secondi, predefinito 20. REST e pannello le espongono con la
  casella (`GET`/`PUT /{tenant}/extensions/{n}/voicemail`: `on_no_answer`, `on_busy`,
  `on_unavailable`, `ring_seconds`); la TUI non modifica le caselle.
- **Nuovo tipo di destinazione `voicemail`** (numero = interno della casella), con opzione del
  saluto da usare. Vale ovunque si sceglie una destinazione del pezzo 3, compresa l'uscita
  «nessuna risposta» del filtro segretaria. Una destinazione verso una casella non attiva è
  rifiutata in scrittura, come gli altri riferimenti non validi.
- **Codici di accesso:**
  - `*97`: la propria casella, dal telefono dell'interno;
  - `*98`: qualunque casella del tenant, chiede numero e PIN.

  Mai raggiungibili da trunk. Una rotta in entrata può avere come destinazione l'accesso alle
  caselle (tipo `voicemail_main`), che chiede sempre il PIN.
- **MWI:** `mailboxes=` sull'endpoint PJSIP dell'interno, generato. La spia si accende da sola
  con `app_voicemail`.
- **Cambiare o spegnere una casella:**
  - spegnere una casella attiva non cancella i messaggi;
  - cancellare l'interno sposta la cartella della casella in `deleted/` dello spool del tenant;
  - un messaggio non si perde mai per una modifica del pannello.

### 2. Avviso per email

- **Chi spedisce (mia scelta).** `app_voicemail` non manda email: in `voicemail.conf` niente
  `email=` e niente `mailcmd`. `yggdrasil` osserva lo spool: osservatore di file (`notify`) più
  una scansione ogni 60 s di sicurezza. A ogni messaggio nuovo:
  - legge il file `.txt` dei metadati;
  - compone l'email con il modello del tenant;
  - la spedisce con `lettre` (SMTP con STARTTLS o TLS) dal server del tenant.

  Così le credenziali SMTP restano nel database del tenant e si evita un MTA sulla macchina.
- **Coda persistente:** gli avvisi stanno nella collezione `voicemail_notifications` per tenant.
  - Ritentativi: 1 min, 5 min, 30 min, 2 h, poi stato «fallito», visibile nel pannello.
  - Il messaggio resta nella casella.
  - «Cancella dopo l'invio» agisce solo a invio riuscito con l'audio allegato: senza allegato il messaggio resta.
  - Un riavvio non ripete gli avvisi già spediti.
- **Server SMTP:**
  - Per tenant: host, porta, sicurezza (`starttls` predefinito, `tls` o `none`), utente,
    password (campo segreto, mai restituito), mittente.
  - Un salvataggio senza password tiene quella salvata solo se host, porta, utente e sicurezza
    restano gli stessi; altrimenti si rifiuta (422) e chiede di scriverla di nuovo.
  - Se il tenant non ne ha uno, si usa quello della piattaforma, se c'è.
  - Se non c'è nessun server, l'avviso resta «non configurato» senza ritentativi.
  - Pulsante «Invia una email di prova» nel pannello.
- **Modello dell'email**, per tenant:
  - oggetto e corpo con segnaposti `{mailbox}`, `{caller}`, `{duration}`, `{date}`;
  - il predefinito è in italiano;
  - nei log il chiamante non compare mai.

### 3. Spool e AstDB

- Lo spool resta quello di `app_voicemail`, in formato file (`wav`), sotto la cartella dati di
  Asterisk gestita dal supervisore.
- Il pannello legge elenco, metadati e audio dai file. Le operazioni sono ascolta, scarica,
  sposta fra «nuovi» e «vecchi» e cancella. Lo spostamento rinumera i file come fa
  `app_voicemail`.
- **MWI dopo una modifica dal pannello (mia scelta).** `voicemail.conf` generato con
  `pollmailboxes=yes` e `pollfreq=15`: `app_voicemail` si accorge da solo delle modifiche fatte
  ai file da fuori e aggiorna la spia entro 15 s. Non servono AMI né reload.
- **PIN cambiato dal telefono** (rivisto in esecuzione, scostamento 1).
  - `app_voicemail` riscrive da sé `voicemail.conf` con il PIN nuovo.
  - Un osservatore di `voicemail.conf` lo riporta nel database. Osserva la cartella, non
    l'inode.
  - La rigenerazione rilegge il file e importa i PIN cambiati subito prima della sua
    sostituzione atomica. Così non ripristina il vecchio PIN.
  - Niente `externpassnotify`.

### 4. Conferenze (entità `conference_room`)

- **Campi e valori predefiniti:**

  | Campo | Valore predefinito |
  |---|---|
  | nome, numero | — (il numero sta nello spazio comune dei numeri) |
  | PIN partecipante | facoltativo, 4-10 cifre |
  | PIN moderatore | facoltativo |
  | numero massimo di partecipanti | 50, da 2 a 200 |
  | attendi il moderatore | no |
  | chiudi la sala quando esce l'ultimo moderatore | no |
  | entra silenziato (partecipanti) | no |
  | annuncia il numero dei presenti all'ingresso | sì |
  | suono di ingresso e uscita | no |
  | musica quando si è soli o si attende | classe predefinita |
  | raggiungibile da trunk | no |

  Se la sala è raggiungibile da trunk, il PIN partecipante diventa obbligatorio.
- **PIN:**
  - la sala chiede il PIN con il prompt nativo e tre tentativi, poi chiude;
  - se entrambi i PIN sono vuoti si entra subito come partecipante;
  - con il PIN moderatore si entra come moderatore;
  - i PIN sono campi segreti, mai restituiti, mai nei log.
- **Funzionamento:**
  - Il dialplan fa il passaggio `Stasis(yggdrasil-services,conf,{slug},{id})`.
  - Rust raccoglie il PIN via DTMF e mette il canale nel bridge `ygg-conf-{slug}-{id}`, con le
    regole della sala.
  - Mentre si attende il moderatore, il canale resta in un bridge di attesa con la musica.
- **Comandi dal telefono** (DTMF in conferenza):

  | Tasto | Chi | Azione |
  |---|---|---|
  | `1` | tutti | silenzia o riattiva sé stessi |
  | `*` | moderatore | blocca o sblocca la sala |
  | `#` | tutti | esce |
- **Pannello dal vivo:**
  - partecipanti con numero mascherato senza PersonalData, ruolo, durata e silenziato sì/no;
  - comandi silenzia, riattiva, espelli, blocca e chiudi la sala;
  - servono permesso `Conferences` in scrittura.
- **Guasti**, con le regole del pezzo 4:
  - App non connessa: un messaggio, poi chiusura. Niente `ConfBridge` di riserva, perché
    aggirerebbe PIN e regole della sala.
  - Connessione ARI caduta: bridge e canali restano. Alla riconnessione la sala si ricostruisce
    da `GET /bridges` e dal record della sessione.
  - Limite `TIMEOUT(absolute)` per canale: 12 h, opzione della piattaforma.

### 5. Registro chiamate

- Passi nuovi:

  | Passo | Etichetta UI |
  |---|---|
  | `voicemail` | «Casella vocale» (con l'esito: messaggio lasciato sì/no e durata) |
  | `voicemail_access` | «Accesso alla casella» |
  | `conference` | «Conferenza» (con la sala) |
- Un canale entrato in conferenza resta nel suo `linkedid`.

### 6. Pannello web, TUI, REST

- **Interno:** sezione «Casella vocale» nella pagina dell'interno, dopo il filtro segretaria.
  Contiene campi, stato dei saluti e numero dei messaggi nuovi e vecchi.
- **Pagina nuova «Caselle vocali»** nel gruppo Telefonia:
  - elenco delle caselle con i contatori;
  - per casella, l'elenco dei messaggi con data, chiamante, durata e cartella;
  - comandi ascolta (lettore rust-ui), scarica, segna letto e cancella.
- **Privacy dei messaggi (mia scelta):**

  | Azione | Permesso |
  |---|---|
  | vedere l'elenco | `Voicemail: Elenco`; il chiamante è mascherato senza PersonalData |
  | ascoltare e scaricare | `Voicemail: Elenco` più `PersonalData` |
  | cancellare | `Voicemail: Scrittura` |

  Ogni ascolto e ogni download finiscono nel registro di audit con l'utente e la casella.
- **Pagina nuova «Conferenze»** nel gruppo Telefonia: sale, più la vista dal vivo.
- **Impostazioni del tenant:** sezione «Email» con il server SMTP, il modello e la prova.
- **Permessi:** moduli nuovi `Voicemail` e `Conferences`. La sezione della casella nella pagina
  dell'interno usa `Extensions`.
- **TUI e REST:** stesse funzioni, sopra gli stessi servizi. Testi e validazioni sono
  condivisi in `yggdrasil_ui`. La TUI non riproduce audio: mostra solo l'elenco e la cancella.
- Regole UI di sempre:
  - solo componenti rust-ui, `ListGrid`, `EditPageHeader`, `Toast`;
  - tutta larghezza;
  - screenshot chiaro e scuro, a 1440 e a 390, guardati.

### 7. Prova end-to-end

Nuova sezione del test di installazione (debian-12, alpine-3.22) con SIPp e un server SMTP
finto nel container (`python3 -m smtpd` o simile):

- casella: un messaggio lasciato su nessuna risposta e su occupato, MWI `NOTIFY` ricevuto,
  email con allegato arrivata al server finto, accesso `*97` con PIN, `*98` con numero e PIN;
- SMTP giù: il messaggio resta nella casella e l'avviso si ritenta;
- destinazione `voicemail` da IVR, ring group, filtro segretaria e rotta in entrata;
- conferenza:
  - due partecipanti più un moderatore;
  - PIN sbagliato tre volte;
  - attesa del moderatore;
  - silenzia ed espelli dalla REST;
  - sala piena;
  - riconnessione ARI con la sala viva;
- trunk verso `*97`, `*98` e una sala non raggiungibile da trunk: rifiutato;
- isolamento fra due tenant; registro chiamate verificato.

### 8. Punti chiariti dopo il controllo del costruttore (tutti mia scelta)

1. **Dove scatta la casella.**
   - **Ramo nel dialplan generato:**
     - dopo il `Dial` dell'interno, un ramo su `DIALSTATUS`:
       - `NOANSWER` va al saluto «non disponibile»;
       - `BUSY` va al saluto «occupato»;
       - `CHANUNAVAIL` e `CONGESTION` vanno a «non disponibile», se l'opzione è attiva;
     - poi `VoiceMail(box@ctx,u|b)`;
     - nessun passo in Stasis.
   - **Precedenza delle uscite:**
     - Se l'interno ha un follow-me, la casella è l'uscita finale della catena del follow-me, solo
       se l'opzione «nessuna risposta» dell'interno è attiva.
     - Ring group, code e il ramo «nessuna risposta» del filtro non portano mai da soli alla
       casella di un membro: ci arrivano solo se la loro uscita è una destinazione `voicemail`
       esplicita. Così una chiamata a un gruppo non finisce nella casella di uno a caso.
2. **Saluti della destinazione `voicemail`:**

   | Valore | Comando |
   |---|---|
   | `unavailable` | `u` |
   | `busy` | `b` |
   | `none` | `s`, salta il saluto e lascia solo il bip |

   «nome» non è un saluto della destinazione: il nome registrato si usa solo nella directory.
   Il campo del saluto ha quindi questi tre valori, con predefinito `unavailable`.
3. **Chi scrive `voicemail.conf`:** due scrittori (rivisto in esecuzione, scostamento 1).
   - La generazione della configurazione, come gli altri file, con sostituzione atomica.
   - `app_voicemail`, al cambio del PIN dal telefono: riscrive il file sul posto, con lo stesso
     inode e gli stessi permessi, e aggiunge in testa righe di commento `;!`.
   - Una modifica alle caselle fa `reload_module("app_voicemail.so")` via ARI, già presente in
     `AriClient`, nello stesso giro di reload dei pezzi precedenti.
   - Le generazioni sono serializzate dal meccanismo esistente.
   - Un PIN cambiato trovato dall'osservatore aggiorna il database e chiede una rigenerazione in
     coda.
4. **PIN reimpostato dal pannello mentre si cambia dal telefono:** vince l'ultima scrittura in
   ordine di arrivo al servizio.
   - L'osservatore di `voicemail.conf` è l'unico canale dal telefono al database.
   - La rigenerazione rilegge il file e importa i PIN cambiati subito prima della
     sostituzione. Non ripristina mai in silenzio un PIN cambiato dal telefono. Un test lo
     prova.
   - Rischio residuo accettato: un cambio dal telefono che cade nei millisecondi fra la rilettura
     e la sostituzione va perso. L'utente lo rifà.
5. **Accessi da trunk:** stesso meccanismo del pezzo 4, cioè i codici esistono solo nei context
   interni.
   - `voicemail_main` è raggiungibile solo come destinazione esplicita di una rotta in entrata o
     di un IVR, e chiede sempre numero e PIN.
   - Dopo 3 PIN sbagliati la chiamata si chiude (`maxlogins=3`).
6. **Sale e destinazioni:** nuovo tipo di destinazione `conference`, con numero = numero della
   sala, utilizzabile da IVR e rotte in entrata.
   - Verso una sala con «raggiungibile da trunk» spento, la destinazione è rifiutata in
     scrittura se la usa una rotta in entrata o un IVR raggiungibile da trunk.
   - Dagli interni si compone il numero della sala.
7. **Sessioni di conferenza:** collezione nuova `conference_sessions`, per tenant.
   - Una voce per canale con sala, ruolo, silenziato e ingresso.
   - Indice su sala.
   - All'avvio si svuota come `parked_calls`.
8. **Chiave degli avvisi email:** casella + `origtime` + `callerid` + `duration` del file `.txt`
   (hash SHA-256), non il nome `msgNNNN`, che cambia con le rinumerazioni.
   - Il formato del `.txt` si conferma nel Task 1.
9. **Lingua:** il tenant non ha oggi una lingua. Si aggiunge l'impostazione `language` al tenant,
   predefinita `it`, valori `it` ed `en`, cioè i suoni presenti nel tarball. La casella può
   cambiarla.

## Lasciato a chi costruisce

- Nomi interni dei moduli e dei tipi, numero della migrazione e forma dei documenti.
- **Da provare per primo su Asterisk reale (Task 1, cancello):**
  - `pollmailboxes` che aggiorna la MWI (`NOTIFY` a SIPp) dopo una cancellazione fatta sui file;
  - `externpassnotify` chiamato al cambio PIN dal telefono, con i suoi argomenti (provato e poi tolto, scostamento 1);
  - il formato dei file `.txt` dei metadati in Asterisk 22;
  - in Stasis: raccolta DTMF del PIN, bridge di attesa con musica, spostamento da un bridge
    all'altro.

  Se uno non è realizzabile, si sceglie la riserva scritta qui (reload del modulo, osservatore
  di file) e la si annota nel ledger. Ci si ferma solo se manca anche la riserva.

## Scostamenti decisi in esecuzione

Esiti della prova del Task 1: `docs/progress/tasks/2026-11-25-prova-voicemail-conferenze.md`.

1. **`externpassnotify` tolto dal design** (decisione del coordinatore, Ruling 5 del ledger).
   - **Perché.** Asterisk compone la riga `<comando> <context> <casella> <PIN>` e la esegue con
     la shell. La prova ha letto da `/proc/<pid>/cmdline` del comando
     `/bin/sh /spike/passnotify.sh tenant-acme-1 100 5678`. Il PIN nuovo è quindi in chiaro
     negli argomenti del processo, visibile con `ps` a ogni utente locale finché il comando
     gira. Viola la regola «il PIN non compare mai» del §1.
   - **Cosa cambia:**
     - niente `externpassnotify` in `voicemail.conf`;
     - niente sottocomando `yggdrasil voicemail-pin-changed`;
     - niente operazione `VoicemailPinChanged` sul socket locale della TUI.
   - **Cosa resta.** Il PIN cambiato dal telefono arriva al database solo dall'osservatore di
     `voicemail.conf`. La prova mostra che `app_voicemail` riscrive da sé il file:
     - PIN nuovo al posto del vecchio;
     - stesso inode, permessi `0640` conservati;
     - righe `;!` aggiunte in testa.
   - **Regole dell'osservatore:**
     - osserva la cartella del file, non l'inode, perché la generazione sostituisce il file con
       una rinomina atomica;
     - confronta i PIN prima di ogni generazione;
     - la generazione rilegge il file e importa i PIN cambiati subito prima della rinomina.
   - **Rischio residuo accettato.** Un cambio dal telefono che cade nei millisecondi fra la
     rilettura e la rinomina va perso, e l'utente lo rifà.
   - §1, §3 e §8.3-8.4 sono aggiornati di conseguenza.
2. **Bridge della sala `mixing,dtmf_events`** (vincolo di realizzazione, il design non cambia).
   - Con due soli canali, un bridge `mixing` passa al bridge RTP nativo locale.
   - In quel caso i DTMF non arrivano all'applicazione e si perdono i comandi del §4.
   - Il bridge `ygg-conf-{slug}-{id}` si crea quindi con `type=mixing,dtmf_events`.
3. **Context delle caselle e argomenti della sala** (Ruling 6 del ledger).
   - I tenant non hanno un id distinto dallo slug (`_id` del tenant = slug).
   - Il context di `voicemail.conf` è `tenant-{slug}`. Lo spazio dei nomi di `voicemail.conf` è
     separato da quello del dialplan, quindi il nome è unico per tenant.
   - La casella in `mailboxes=` è `{interno}@tenant-{slug}`.
   - Il passaggio della sala è `Stasis(yggdrasil-services,conf,{slug},{numero della sala})`,
     come `park,{slug},{lotto}`.
4. **Lunghezza del PIN cambiato dal telefono** (Ruling 7 del ledger).
   - `voicemail.conf` ha `minpassword = 4` in `[general]`: dal telefono non si sceglie un PIN di
     meno di 4 cifre.
   - Un PIN cambiato dal telefono più lungo di 10 cifre, di sole cifre, si importa lo stesso.
     Il controllo dei PIN dal telefono è: solo cifre, almeno 4.
   - La regola delle 4-10 cifre resta per pannello, REST e TUI.
   - Salvare una casella lasciando il PIN com'è non lo controlla di nuovo.
