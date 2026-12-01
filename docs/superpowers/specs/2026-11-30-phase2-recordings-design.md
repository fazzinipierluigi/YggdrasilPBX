# Registrazioni ed esportazione del registro chiamate (Fase 2, pezzo 6) — spec

Data: 2026-11-30. Catalogo: §5 (`docs/feature-catalog.md`), roadmap Fase 2 pezzo 6.

Le scelte approvate dall'utente nella conversazione del 2026-11-30 sono segnate «(utente)». Le
altre sono del progettista e sono segnate «(mia scelta)». Vale il principio fissato nel pezzo 4:
ogni comportamento che varia da un'azienda all'altra è un'opzione, con un valore predefinito
sensato.

## Perché

Il §5 del catalogo chiede due cose che la Fase 1 ha rimandato:
- la registrazione delle chiamate, facoltativa e con un ruolo dedicato per l'accesso, per la
  privacy;
- l'esportazione del registro chiamate, per chi deve lavorare sui dati fuori dal pannello.

Il pezzo 5 ha rimandato a questo pezzo anche la registrazione delle conferenze.

## Obiettivi

- Registrazione automatica per regola: rotta in entrata, rotta in uscita, coda, interno, sala di
  conferenza.
- Registrazione a richiesta con un tasto durante la chiamata, per gli interni autorizzati
  (utente: «facciamo subito B»).
- Avviso a chi viene registrato.
- Conservazione separata dal registro chiamate, con cancellazione automatica.
- Elenco, ascolto, download e cancellazione dal pannello e via REST, con audit; elenco e
  cancellazione dalla TUI.
- Esportazione CSV del registro chiamate, dal pannello e via REST.
- Prova end-to-end con SIPp su Asterisk reale.

## Non obiettivi (questo pezzo)

- Trascrizione o analisi del parlato.
- Quote di spazio per tenant: vanno nel backlog della Fase 11 (mia scelta). Questo pezzo mostra
  solo lo spazio usato.
- Report d'uso della casella vocale, rimandato qui dal pezzo 5: va nel backlog della Fase 11
  insieme alle altre statistiche (mia scelta). La reportistica delle code resta nella Fase 7.
- Esportazione delle registrazioni in blocco (archivio zip) e cifratura dei file a riposo: backlog
  della Fase 11 (mia scelta).
- Esportazione dalla TUI (utente): la TUI gira spesso via SSH e scaricare un file lì non ha senso.
- Ascolto dalla TUI (mia scelta, come per la casella vocale del pezzo 5).

## Anti-obiettivi (sarebbe un fallimento anche se funziona)

- Una registrazione ascoltabile o scaricabile da chi non ha `CallRecordings: Lettura`, o da un
  altro tenant.
- Un numero o un nome esterno completo che arriva, nell'elenco delle registrazioni o nel CSV, a
  chi non può vederlo nel registro chiamate.
- Una chiamata registrata per regola senza avviso (audio o bip), quando l'avviso è acceso.
- Un file che resta sul disco dopo la scadenza della conservazione, o un record che punta a un
  file che non c'è più senza dirlo.
- Un CSV che, aperto in un foglio di calcolo, esegue formule arrivate dal nome di un chiamante
  esterno.
- Il pannello che si blocca o il server che esaurisce la memoria per un'esportazione grande.

## Stato attuale (da cui si parte)

- Il tarball di Asterisk 22.11 contiene già `app_mixmonitor`, `func_periodic_hook`,
  `res_stasis_recording` e `res_ari_recordings`. Le funzioni in chiamata (`features.conf`,
  `automixmon`) sono nel core.
- I permessi hanno già il modulo `CallRecordings`. Il ruolo di sistema `privacy-admin` ha
  `CallRecordings` e `PersonalData` in scrittura; `tenant-admin` ha `CallRecordings: Nessuno`.
  Il seed non cambia.
- Il registro chiamate (Fase 1) cerca per numero, intervallo di date, direzione ed esito, più
  recenti in alto. Maschera numeri e nomi esterni sul server. Si cancella da solo dopo 3 mesi
  (indice TTL, configurabile per tenant). I passi arrivano dal dialplan con i marker
  `UserEvent(YggStep, …)`.
- Le conferenze del pezzo 5 sono bridge ARI nell'applicazione `yggdrasil-services`.
- Il pezzo 5 ha già lo schema per i file audio letti da Rust (spool, ascolto e download con
  audit, pagina con lettore audio) e per i passi del registro.
- Codici già usati: `*11`, `*12`, `*21`, `*45`, `*46`, `*47`, `*48`, `_*77X!`, più quelli del
  pezzo 5.

## Approcci considerati

- **A. Dialplan e funzioni native (scelto, mia scelta).**
  - Le regole diventano `MixMonitor` nel dialplan generato.
  - Il tasto in chiamata è `automixmon` di `features.conf`, acceso con le opzioni `X`/`x` di
    `Dial` e `Queue` solo per gli interni autorizzati.
  - Le sale di conferenza, che sono già bridge ARI, si registrano con la registrazione dei bridge
    di ARI.

  La registrazione delle chiamate non dipende da `yggdrasil` vivo durante la chiamata, come il
  resto della telefonia.
- **B. Tutto via ARI, con canali snoop.** Ogni chiamata registrata dovrebbe passare da Stasis o
  avere un canale spia comandato da Rust. Se l'applicazione ARI non è connessa, la registrazione
  salta. Anche il tasto in chiamata andrebbe riscritto. Il costo è alto e il guadagno nullo.
- **C. Registrazione lato trunk o SBC esterno.** Non copre le chiamate interne e porta fuori dal
  centralino un dato riservato.

## Decisioni

### 1. Regole di registrazione (utente)

- Un'opzione «Registra» su:
  - **rotta in entrata** (per rotta, non per singola regola oraria; mia scelta);
  - **rotta in uscita** (per rotta; mia scelta);
  - **coda**;
  - **interno**, con quattro valori: nessuna, in entrata, in uscita, tutte (mia scelta). Vale
    anche per le chiamate fra interni;
  - **sala di conferenza** (vedi §4).
- Spenta di base ovunque.
- **Una sola registrazione per chiamata.** Se più regole valgono per la stessa chiamata, la prima
  che scatta avvia la registrazione e le altre la trovano già attiva (variabile di canale
  ereditata). Il passo del registro dice quale regola l'ha avviata.
- **Cosa si registra (mia scelta).** Solo l'audio con le due parti collegate (opzione `b` di
  `MixMonitor`): niente musica d'attesa, menu IVR o squilli. Una coda registrata registra quindi
  la conversazione con l'operatore, non l'attesa.
- La registrazione segue la chiamata fino al riaggancio, anche dopo un trasferimento.

### 2. Registrazione a richiesta (utente)

- Opzione nuova dell'interno: «Può registrare a richiesta», spenta di base.
- Durante la chiamata `*1` avvia la registrazione e un secondo `*1` la ferma. Funziona solo sulle
  chiamate in cui l'interno autorizzato è una delle due parti.
- Un bip a entrambe le parti all'inizio e alla fine (utente). Un annuncio parlato a metà chiamata
  non è affidabile.
- Se la chiamata è già registrata per regola, `*1` non la ferma e non ne avvia una seconda (mia
  scelta): la regola vince, e l'utente sente un bip d'errore.
- Una chiamata con più avvii e arresti produce un file per tratto, tutti legati alla stessa
  chiamata.
- **Limite noto.** Con il tasto acceso, chi digita `*1` verso un risponditore esterno (per esempio
  un menu bancario) avvia la registrazione invece di mandare le cifre. Il pannello lo scrive
  accanto all'opzione.

### 3. Avviso (utente)

- **Con le regole:** prima di collegare la chiamata parte un audio, una sola volta per chiamata
  anche se più regole valgono.
  - Acceso di base, si può spegnere per ogni regola.
  - **Nessun audio predefinito (utente).** Fra i suoni di sistema di Asterisk non c'è un avviso
    adatto. Il tenant sceglie l'audio dell'avviso dalla sua libreria (pezzo 3), in
    un'impostazione del tenant; ogni regola può usarne un altro.
  - Finché l'audio non è scelto, al suo posto parte un bip. Il pannello e la TUI lo segnalano
    accanto a ogni regola con l'avviso acceso e nella pagina Registrazioni. Il pacchetto non
    contiene suoni nuovi.
  - Su una rotta in uscita l'avviso lo sente il chiamato appena risponde (opzione `A` di `Dial`),
    e il chiamante interno sente il bip.
- **Con il tasto:** solo i bip del §2.
- Il meccanismo esatto per ogni punto (rotta, coda, interno) lo fissa la prova del Task 1.

### 4. Registrazione delle conferenze (mia scelta)

- Opzione della sala: «Registra», spenta di base. A ognuno che entra la sala dice il suono di
  sistema `conf-now-recording` («la conferenza è ora registrata»), già nel tarball in italiano e
  in inglese; la sala può usare un audio della libreria al suo posto.
- La registrazione parte con il primo partecipante e finisce quando la sala si svuota. Usa la
  registrazione dei bridge di ARI. Una sala che si riapre crea un file nuovo.
- Se l'applicazione ARI si riconnette durante una sala registrata, la riconciliazione del pezzo 4
  riprende la registrazione in un file nuovo.

### 5. File e conservazione

- **Formato (utente):** WAV mono, 8 kHz, 16 bit. Circa 1 MB al minuto, leggibile da ogni browser.
- **Posizione (mia scelta):** sotto la cartella dati di Asterisk gestita dal supervisore,
  `recordings/<tenant>/<AAAA>/<MM>/<GG>/<nome>.wav`. Il nome non contiene numeri di telefono.
- **Metadati (mia scelta):** collezione `recordings` del tenant, con `linkedid` della chiamata,
  inizio, durata, dimensione, origine (regola e oggetto, oppure tasto e interno), parti della
  chiamata, percorso del file. Una copia di chiamante e chiamato sta nei metadati, perché la
  registrazione può sopravvivere al record del registro.
- **Conservazione (utente):** separata dal registro chiamate, 30 giorni di base, da 1 a 3650.
  Impostazione del tenant, cambiabile con `CallRecordings: Scrittura`. Un lavoro periodico di
  `yggdrasil` cancella file e metadati scaduti. Un file sparito dal disco resta nell'elenco come
  «file mancante», finché scade.
- **Spazio:** la pagina mostra lo spazio usato dal tenant. Le quote sono fuori da questo pezzo.

### 6. Accesso e privacy (utente)

- `CallRecordings: Lettura`: elenco, ascolto e download. Ogni ascolto e ogni download scrivono una
  voce di audit con utente e registrazione, mai con il numero del chiamante.
- `CallRecordings: Scrittura`: cancellazione e conservazione.
- Numeri e nomi esterni nell'elenco seguono le stesse regole di mascheramento del registro
  chiamate (`PersonalData`).
- Il seed non cambia: di base accede solo `privacy-admin`.
- Le opzioni di registrazione su rotte, code, interni e sale le cambia chi può modificare
  quell'oggetto (mia scelta): decidere di registrare non dà accesso ai file.

### 7. Registro chiamate

- Passo nuovo `recording`, etichetta «Registrazione», con l'origine: regola (rotta, coda, interno
  o sala, con il nome) oppure tasto (con l'interno). Uno per tratto registrato.
- Colonna o icona «registrata» nel record. Il pulsante di ascolto nel dettaglio compare solo a chi
  ha `CallRecordings: Lettura`.

### 8. Esportazione del registro chiamate (utente)

- Esporta la ricerca corrente, con gli stessi filtri della pagina: numero, date, direzione, esito.
- Limite: 100.000 righe. Se la ricerca ne trova di più, il server risponde subito con un errore
  che chiede di restringere i filtri, prima di generare il file (mia scelta).
- Il file si genera in streaming, senza tenerlo tutto in memoria.
- **Formato:** CSV UTF-8 con BOM, separatore `;`, così Excel in italiano lo apre con un doppio
  clic (BOM e virgolette secondo RFC 4180: mia scelta). Una riga per chiamata.
- **Colonne:** data e ora nel fuso del tenant (`AAAA-MM-GG hh:mm:ss`), chiamante, chiamato,
  direzione, esito, durata in secondi, attesa prima della risposta in secondi, trunk, interno,
  percorso riassunto («IVR Principale → coda Vendite → interno 201»), registrata sì/no.
- **Formule (mia scelta):** un campo che inizia con `=`, `+`, `-`, `@`, tabulazione o ritorno a
  capo riceve un apostrofo davanti.
- **Privacy:** numeri e nomi come nel pannello. Ogni esportazione scrive una voce di audit con
  utente, filtri e numero di righe.
- Permesso: `Cdr: Lettura`.
- Nome del file: `registro-chiamate-<tenant>-<da>-<a>.csv`.
- Pannello: pulsante «Esporta» nella pagina del registro. REST: `GET …/cdr/export` con gli stessi
  parametri della ricerca. TUI: nessuna esportazione; la pagina del registro mostra il comando REST
  equivalente (utente).

### 9. Pannello web, TUI, REST

- Pagina nuova **Registrazioni** nel gruppo del registro chiamate: filtri per data, numero
  (con le regole di mascheramento della ricerca), interno, origine; lettore audio, download,
  cancellazione; spazio usato; conservazione.
- Opzioni nelle pagine esistenti: rotte in entrata e in uscita, code, interni (regola e «può
  registrare a richiesta»), sale.
- TUI: elenco delle registrazioni con i metadati e la cancellazione; le stesse opzioni nelle
  schede esistenti.
- REST: `GET /recordings`, `GET /recordings/{id}`, `GET /recordings/{id}/audio`,
  `DELETE /recordings/{id}`, impostazione della conservazione; opzioni nei documenti esistenti.
  Un tenant diverso risponde 404.
- Testi e validazioni condivisi fra pannello e TUI, dove li mettono i pezzi precedenti.
- Solo componenti rust-ui. Screenshot a 1440 e 390 px, tema chiaro e scuro.

### 10. Prova end-to-end

- **Task 1, prova su Asterisk reale prima del codice:**
  - `MixMonitor` con `b` da regola, con la variabile che evita la seconda registrazione;
  - `automixmon` con `*1` via `X`/`x` in `Dial` e `Queue`, nome e cartella del file
    (`TOUCH_MIXMONITOR*`), bip all'inizio e alla fine;
  - come `yggdrasil` scopre i file della registrazione a richiesta (per esempio un hangup handler
    che emette il passo);
  - avviso con `A` di `Dial` e prima del collegamento in entrata e in coda;
  - registrazione di un bridge ARI e ripresa dopo la riconnessione;
  - permessi dei file con Asterisk non root.
- **Sezione 16l** di `packaging/test/in-container-test.sh`, con SIPp, su debian-12 e alpine-3.22:
  - registrazione per ciascuna regola, avviso, un solo file per chiamata;
  - `*1` avvia e ferma, bip, file legato alla chiamata;
  - conferenza registrata;
  - ascolto e download con e senza permesso, audit, 404 fra tenant;
  - cancellazione per scadenza;
  - esportazione CSV con mascheramento e protezione dalle formule.

### 11. Punti chiariti dopo il controllo del costruttore (tutti mia scelta)

1. **Tasto e regola sulla stessa chiamata.** Se una regola scatta mentre è attiva una
   registrazione a richiesta, la regola chiude quel tratto e avvia la sua; da lì `*1` dà il bip
   d'errore. Una variabile di canale ereditata dice se c'è una registrazione di regola attiva. La
   prova del Task 1 verifica che `MixMonitor` e `automixmon` la rispettino.
2. **Trasferimenti.** La registrazione di regola si attacca al canale che resta nella chiamata
   quando possibile: il chiamante esterno in entrata, il chiamato esterno in uscita. Se quel
   canale esce, il tratto finisce. Un tratto nuovo nasce solo se una regola scatta di nuovo. Tutti
   i tratti si legano al `linkedid` della chiamata originale; ogni tratto ha il suo passo
   `recording`. Il Task 1 prova il trasferimento cieco e quello assistito.
3. **Date dei percorsi.** Le cartelle `AAAA/MM/GG` usano UTC. La scadenza si calcola dai
   metadati, mai dal percorso.
4. **Scadenza.** Si conta dalla fine del tratto. Se la conservazione si riduce, i file già oltre
   il nuovo limite si cancellano al giro successivo del lavoro. Il pannello e la REST lo dicono
   prima di salvare, con il numero di registrazioni che verranno cancellate; il pannello chiede
   conferma.
5. **Cancellazione manuale.** I passi `recording` del registro restano. Il dettaglio mostra
   «registrazione cancellata»; chi e quando sta nell'audit. Il segno «registrata» resta.
6. **Mascheramento.** Si usano i permessi effettivi dell'utente e la funzione di mascheramento
   del registro, riga per riga, anche nello streaming del CSV. Il percorso riassunto contiene solo
   nomi di oggetti del tenant (IVR, code, interni); un nome esterno segue la censura dei nomi.
7. **Limite delle righe.** Prima `count_documents` con i filtri; poi il flusso con gli stessi
   filtri e `limit(100000)`. Le chiamate arrivate fra i due passi possono mancare: va bene.
8. **Avviso in conferenza.** A ogni partecipante che entra in una sala registrata, solo a lui.
9. **Avviso fra interni.** Regola sull'interno: chi è esterno sente sempre l'avviso; fra due
   interni il chiamato sente l'avviso alla risposta e il chiamante il bip.

## Lasciato a chi costruisce

- Il meccanismo dell'avviso in ogni punto, dentro i vincoli del §3, secondo la prova.
- Il nome del file e il modo in cui `yggdrasil` collega i file della registrazione a richiesta
  alla chiamata.
- La frequenza del lavoro di cancellazione.
- Le etichette esatte, dove la spec non le fissa.

## Scostamenti decisi in esecuzione

Esiti della prova del Task 1: `docs/progress/tasks/2026-11-30-prova-registrazioni.md`.

1. **Conferenze: dopo una riconnessione ARI la registrazione non riparte in un file nuovo**
   (cambia il §4, ultimo punto).
   - **Perché.** La registrazione di un bridge appartiene al bridge, non al WebSocket
     dell'applicazione. La prova ha chiuso il WebSocket con un partecipante nella sala: per
     tutto il tempo `GET /recordings/live/{nome}` ha risposto `200` con `state: recording`, e lo
     stesso dopo la riconnessione. Fermarla e aprirne un'altra spezzerebbe la sala in due file
     senza motivo.
   - **Cosa cambia.** La riconciliazione chiede `GET /recordings/live/{nome}` per ogni sala
     registrata con partecipanti:
     - con `200` la registrazione continua nello stesso file;
     - con `404` ne apre una nuova in un file nuovo (il caso di una sala ricreata dopo un
       riavvio di Asterisk).
   - **Cosa si aggiunge.** Se l'ultimo partecipante esce mentre il WebSocket è chiuso,
     `RecordingFinished` va perso: la riconciliazione cerca il file con
     `GET /recordings/stored/{nome}` (la prova ha visto `404` su live e `200` su stored).
2. **I file del tasto e delle sale passano da una cartella di lavoro di Asterisk** (il §5 resta
   vero per la posizione finale).
   - **Perché.**
     - `automixmon` sostituisce ogni `/` di `TOUCH_MIXMONITOR_PREFIX` con `-` e scrive sempre
       in `<astspooldir>/monitor/`;
     - la registrazione ARI scrive sempre sotto `<astspooldir>/recording/`: un nome assoluto
       perde la `/` iniziale e resta lì dentro, `..` è rifiutato.
   - **Cosa cambia.** A chiamata conclusa (tasto) o a `RecordingFinished` (sala) `yggdrasil`
     sposta il file con un `rename` in `recordings/<tenant>/<AAAA>/<MM>/<GG>/`, sullo stesso
     filesystem. Le registrazioni per regola, fatte con `MixMonitor` dal dialplan, nascono già
     lì.
3. **Regola dell'interno che risponde da membro** (coda, ring group, follow-me; Task 3).
   - **Come.** La regola parte sul canale del chiamato dopo la risposta (`U()` del `Dial` dei
     suoi telefoni). Il tasto del chiamante era già acceso con `X` prima del `Dial`: la regola
     mette `ygg_recdeny` e `YGG_REC` anche sul canale principale della chiamata
     (`MASTER_CHANNEL`), che entra nel bridge dopo la `U()`, così il suo `*1` dà il bip
     d'errore. Da provare su Asterisk reale nel Task 10.
   - **Limite.** Un tratto a richiesta già aperto si chiude solo se è sul canale del chiamato.
     Uno sul canale del chiamante (per esempio dopo un trasferimento verso la coda) continua
     accanto alla regola fino alla fine del tratto.
   - **Limite.** Le gambe esterne del follow-me non hanno la regola dell'interno: sono numeri
     esterni, non i suoi telefoni. Valgono le regole già scattate sulla chiamata.
4. **Due avvii di `*1` nello stesso secondo nella stessa chiamata scrivono lo stesso file**
   (limite, dalla revisione finale; si chiude nella Fase 11).
   - **Perché.** Il prefisso del tasto è solo `${CHANNEL(linkedid)}` e `automixmon` nomina il
     file `<prefisso>-<time(NULL)>-od.wav`. Due casi:
     - un arresto e un nuovo avvio nello stesso secondo: `MixMonitor` riapre il file e il
       tratto precedente si perde;
     - chiamante (`X`) e chiamato (`x`), tutti e due autorizzati, avviano nello stesso secondo:
       due `MixMonitor` scrivono lo stesso file.
   - **Perché non ora.** La sovrascrittura avviene in `spool/monitor`, prima dello spostamento:
     il suffisso di `move_into_tenant` non aiuta. `UNIQUEID` nel prefisso risolverebbe solo il
     secondo caso e cambierebbe il parsing dei nomi.
   - **Fase 11.** Una funzione `applicationmap` che avvia `MixMonitor` con un nome per avvio
     (per esempio `${EPOCH}`, `${UNIQUEID}` e un contatore), da provare su Asterisk.
5. **I file rimasti negli spool scadono dopo un giorno** (si aggiunge al §5, dalla revisione
   finale).
   - **Perché.** Un tratto del tasto o una sala che il collettore non raccoglie (riavvio di
     `yggdrasil` durante la chiamata, spostamento fallito, tentativi esauriti) resta in
     `spool/monitor` o `spool/recording` senza metadati: nessuna conservazione lo
     raggiungerebbe mai.
   - **Cosa cambia.** La pulizia oraria cancella i `.wav` dei due spool non modificati da 24 ore
     (una registrazione in corso aggiorna la modifica; un giorno è la conservazione minima).
     Non segue i symlink; ogni file cancellato è un `warn` senza nome né numeri. I nuovi
     tentativi di raccolta delle sale restano come sono.
6. **Audit dell'esportazione: il numero cercato non compare** (cambia il §8, «filtri»).
   - **Perché.** Chi legge l'audit può non avere `PersonalData`, e nessun numero di telefono va
     in log, nomi di file o audit.
   - **Cosa cambia.** L'audit registra righe, date, direzione ed esito; del numero dice solo se
     il filtro c'era (`numero=sì` o `numero=no`).
