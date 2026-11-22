# Applicazioni di chiamata: audio, IVR, ring group, code e follow-me (Fase 2, pezzo 3) — spec

Data: 2026-11-16. Catalogo: §3 (`docs/feature-catalog.md`), roadmap Fase 2 pezzo 3.
Conversazione di progettazione con l'utente del 2026-11-16. Le scelte segnate **(mia scelta)**
sono del progettista e l'utente le può rivedere leggendo; tutto il resto è deciso dall'utente.

## Perché

Dopo i pezzi 1 e 2 una chiamata in entrata arriva a un interno o a una coda semplice, secondo
l'orario. Un centralino vero accoglie chi chiama con un messaggio e un menu («premi 1 per le
vendite»), fa squillare un gruppo di persone, mette in coda con musica e annunci, e segue
l'utente quando non è alla scrivania. Quasi tutte queste funzioni hanno bisogno di **messaggi
vocali**: l'utente ha chiesto di portare il caricamento degli audio dentro questo pezzo, perché
senza di esso IVR, code e annunci non si possono usare.

L'utente ha diviso il §3 in due pezzi (scelta B): questo pezzo copre il **giro di una chiamata
in entrata** (audio, IVR, ring group, code complete, follow-me); parcheggio, paging e filtro
segretaria passano al pezzo 4; voicemail e conferenze diventano il pezzo 5. La Fase 2 passa da
sette a otto pezzi.

## Obiettivi

1. **Audio**: libreria per tenant di messaggi con nome; caricamento di file WAV e MP3 con
   conversione automatica nel formato di Asterisk; registrazione dal telefono; ascolto nel
   pannello; suoni di sistema di Asterisk in italiano (con l'inglese) inclusi nel pacchetto.
2. **Destinazioni componibili**: ovunque oggi si sceglie «interno o coda» si può scegliere anche
   un IVR, un ring group, un audio seguito dal riaggancio, il riaggancio o un numero esterno;
   IVR, ring group, code e follow-me mandano a loro volta verso destinazioni.
3. **IVR**: messaggio, opzioni DTMF, timeout, opzione non valida, composizione diretta
   dell'interno, più livelli.
4. **Ring group**: tutti insieme, uno alla volta, ripartendo dall'ultimo che ha risposto.
5. **Code complete**: più strategie, priorità, musica d'attesa, annunci di posizione e attesa,
   tempo massimo e lunghezza massima con uscita, **operatori che entrano ed escono** (e pausa)
   con un codice dal telefono e dal pannello.
6. **Follow-me** per interno: catena di passi dopo lo squillo dell'interno, conferma sui numeri
   esterni; assorbe il cellulare «dopo N secondi» del pezzo 1.
7. Tutto dalla REST, dal pannello web e dalla TUI, con il percorso nel registro chiamate.

## Non obiettivi (questo pezzo)

- Parcheggio, paging/intercom, filtro segretaria (pezzo 4); voicemail e conferenze (pezzo 5).
  Il modello delle destinazioni deve accogliere la voicemail senza migrazione dei documenti.
- Sintesi vocale (TTS) e riconoscimento vocale (Fase 6, AI Agents).
- Statistiche e wallboard delle code, motivi di pausa, instradamento per competenze, richiamata
  dalla coda (Fase 7, contact center).
- Portale self-service dell'utente (modificare il proprio follow-me dal web): **(mia scelta)**
  il follow-me lo modifica chi ha il permesso sugli interni; dal telefono si attiva e disattiva.

## Anti-obiettivi

- Una chiamata non deve mai dipendere da `yggdrasil` acceso: IVR, ring group, code, follow-me,
  ingresso/uscita/pausa degli operatori con i codici dal telefono e attivazione del follow-me
  sono decisi nel dialplan e nello stato di Asterisk. Unica eccezione voluta: la
  **registrazione di un audio dal telefono** (funzione di amministrazione) passa da `yggdrasil`.
- Niente binari esterni (sox, ffmpeg, lame): la conversione degli audio è in Rust dentro
  `yggdrasil`. Niente installato sull'host oltre ai due eseguibili.
- Niente AMI: la build di Asterisk lo esclude (kickoff §2) e `manager.conf` resta spento. Le
  azioni sulle code dal pannello passano da ARI con lo schema già usato da `ygg-astdb`.
- Mai far suonare ad Asterisk un file non convertito, e mai un file di un altro tenant: i
  percorsi nascono solo da identificatori validati, senza path traversal.
- Mai una chiamata che gira in tondo: i giri chiusi fra IVR, ring group, code e follow-me sono
  rifiutati in scrittura, e il dialplan ha comunque un limite di salti.

## Stato attuale (da cui si parte)

- `crates/yggdrasil-telephony/src/route.rs`: `Destination {kind: Extension|Queue, number}`,
  usata dalle rotte in entrata, dalle regole orarie e da «altrimenti» (pezzo 2).
- `crates/yggdrasil-telephony/src/queue.rs`: `Queue {number, display_name, strategy:
  RingAll|LeastRecent|Random, members: Vec<String>}`; `config_gen.rs` scrive `queues.conf` con
  `member => PJSIP/{slug}-{interno}` (un solo endpoint per membro) e `Queue({slug}-{numero})`
  nel context interno, con il marcatore `queue_marker` per il registro chiamate.
- `crates/yggdrasil-telephony/src/extension.rs`: `mobile: Option<MobileForward {number, mode:
  Together|After{seconds}}>` (pezzo 1), più telefoni per interno, postazioni condivise (hot
  desk, codici `*11`/`*12`).
- `config_gen.rs` ha il context `ygg-astdb`: `yggdrasil` crea via ARI un canale
  `Local/…@ygg-astdb` che esegue l'azione nel dialplan e risponde con un `UserEvent`. È lo
  schema per agire su Asterisk senza AMI.
- `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs` scrive `manager.conf` con
  `enabled = no`.
- La build di Asterisk non include suoni di sistema (nessun `core-sounds`, nessuna musica
  d'attesa).
- Permessi: `Module::{Extensions, Trunks, Queues, Cdr, CallRecordings, PersonalData, Stato,
  Routes, ActiveCalls}`, livelli `Nessuno|Elenco|Lettura|Scrittura`.
- Registro chiamate: passaggi da `UserEvent(YggStep,…)`; frasi in `step_sentence` condivise fra
  web e TUI (pezzo 2).
- Kit UI: solo componenti del registro rust-ui (`no_raw_controls`); il registro ha `input`
  (anche `type="file"`), `attachment`, `progress`, `drag_and_drop`.

## Approcci considerati

Il punto aperto era dove vive lo stato degli **operatori che entrano ed escono** dalle code.

- **A. Stato in Asterisk** (scelto dall'utente): codici dal telefono con `AddQueueMember`,
  `RemoveQueueMember`, `PauseQueueMember` e `persistentmembers`; il pannello legge e cambia lo
  stato via ARI con un context di controllo come `ygg-astdb`. Funziona con `yggdrasil` spento.
  Nella prima stesura serviva AMI; poi si è visto che lo schema di `ygg-astdb` lo evita, quindi
  AMI resta spento.
- **B. Stato in Yggdrasil**: codici verso un'applicazione ARI, stato in MongoDB, rigenerazione
  di `queues.conf`. Scartato: con `yggdrasil` spento nessuno entra né esce, contro l'anti-obiettivo.
- **Divisione del §3**: un pezzo unico (scartato: troppo grande da rivedere) oppure due pezzi
  (scelto: questo pezzo e il pezzo 4 con parcheggio, paging e segretaria).

## Decisioni

### 1. Audio (entità `sound`)

- **Libreria per tenant**: ogni audio ha un nome (identificatore, regole di `validate_identifier`),
  una descrizione, la durata, la data e l'origine (caricato o registrato dal telefono). Riusabile
  ovunque serva un messaggio: IVR, code, «audio e riaggancio», follow-me.
- **Caricamento** dal pannello web e dalla REST (multipart); dalla TUI **(mia scelta)** da un
  percorso di file sul server, perché la TUI gira sul server.
- **Formati accettati**: WAV (PCM 8/16/24 bit, qualsiasi frequenza, mono o stereo) e MP3.
  **(mia scelta)** Limiti: 20 MB per file, 10 minuti di durata; oltre, errore sul campo.
- **Conversione in Rust** dentro `yggdrasil` (decodifica WAV/MP3, mixaggio in mono,
  ricampionamento) verso **WAV 8 kHz 16 bit mono** (`{nome}.wav`) e **16 kHz** (`{nome}.sln16`),
  così Asterisk sceglie il formato migliore per il codec senza transcodifica a runtime.
  **(mia scelta)** L'originale non si conserva; il pannello offre lo scaricamento del WAV
  convertito.
- **File su disco** **(mia scelta)** fuori dalla cartella della versione di Asterisk
  (`<data_dir>/versions/asterisk/<versione>/data` sparisce a ogni aggiornamento): una cartella
  persistente per tenant sotto la cartella dei dati di Yggdrasil (per esempio
  `<data_dir>/sounds/{slug}/`), usata dal dialplan e da `musiconhold.conf` con il percorso
  assoluto; scritti in modo atomico; metadati in
  MongoDB (collezione `sounds`). Sostituire un audio (nuovo caricamento o nuova registrazione)
  rimpiazza i file senza cambiare il nome, quindi chi lo usa non va toccato.
- **Registrazione dal telefono**: **(mia scelta)** ogni audio può avere un **codice numerico**
  (1-4 cifre); un interno autorizzato compone `*77` + codice, sente il bip, parla, chiude con
  `#`, riascolta e conferma (1 salva, 2 ripete). Per un audio nuovo si crea prima la voce nel
  pannello («da registrare»). Passa da un'applicazione ARI di `yggdrasil` (registrazione,
  conversione, salvataggio), che è l'unica eccezione all'anti-obiettivo. **(mia scelta)** Può
  registrare solo un interno con il nuovo flag «può registrare audio».
- **Ascolto nel pannello**: pulsante «Ascolta» (componente `Button` del registro) che riproduce
  il WAV convertito senza controlli audio nativi a vista.
- **Audio in uso non cancellabile** (IVR, code, «audio e riaggancio», follow-me), con l'elenco
  di chi lo usa, come per gli orari del pezzo 2.
- **Suoni di sistema**: il pacchetto include gli Asterisk core sounds ufficiali in **italiano**
  (voce di Carlo Flora, dalla release 1.4.24) e in **inglese**, versione fissata in
  `packaging/versions.env`, formati `wav` e `g722`, licenza verificata nel file scaricato e
  riportata nella documentazione; più la musica d'attesa standard di Asterisk (`moh`) come
  classe predefinita. **(mia scelta)** Stanno **dentro il tarball firmato di Asterisk** (sono
  dati di Asterisk e cambiano con la sua build): nessun artefatto né firma in più, al prezzo di
  un tarball più grande scaricato a ogni versione. **(mia scelta)** Lingua dei messaggi di sistema per tenant, nelle
  impostazioni (`it` predefinita, `en`), applicata al canale nel dialplan.

### 2. Destinazioni componibili

- `Destination.kind` si estende con: `ivr`, `ring_group`, `sound` (audio e poi riaggancio),
  `hangup`, `external` (numero esterno) **(mia scelta per `external`, `hangup` e `sound`)**. `number` porta
  il nome o il numero dell'elemento. I documenti esistenti restano validi senza migrazione.
- **Quali rotte usa una chiamata rinviata fuori** (scelta dell'utente, contro le frodi): IVR,
  ring group e rotta in entrata hanno un campo **«classe per le uscite esterne»** (una classe di
  servizio del pezzo 1), **obbligatorio** se l'elemento ha una destinazione o un membro
  `external`, senza valore predefinito; la chiamata esce solo dalle rotte che quella classe
  permette, con le regole in uscita del pezzo 2 valutate come per un interno di quella classe.
  Il follow-me usa la classe dell'interno. Una classe cancellata o mancante = uscita rifiutata
  con il passaggio nel registro, mai «tutte le rotte».
- **Chi vede chiamare chi riceve la chiamata rinviata** (scelta dell'utente): il **numero di chi
  chiama davvero**. Ogni trunk ha un'opzione nuova **«accetta numeri non miei»** (predefinita
  no, documenti esistenti migrati a no): se il trunk scelto la ha, esce il numero originale;
  altrimenti esce il numero dell'interno (follow-me) o il `caller_id` della rotta in uscita,
  e il nome del chiamante passa dove il trunk lo permette. Vale per `external`, membri esterni
  dei ring group e passi esterni del follow-me, compreso il cellulare migrato.
- Campi facoltativi per tipo **(mia scelta)**: per `queue` una priorità 0-10 (chi entra da quella
  destinazione passa avanti); per `external` nessun campo in più. Il formato deve accogliere
  `voicemail` del pezzo 5 senza migrazione.
- Valgono ovunque si sceglie una destinazione: rotte in entrata, regole orarie e «altrimenti»
  (pezzo 2), opzioni e uscite dell'IVR, uscita del ring group, uscite della coda, passi del
  follow-me (solo i tipi che hanno senso lì, vedi §6).
- **Giri chiusi** (A→B→A fra IVR, ring group, code e follow-me) rifiutati in scrittura con
  l'elemento che chiude il giro; in generazione un riferimento sparito o un giro preesistente è
  saltato con `warn` e la chiamata va alla destinazione di riserva più vicina, mai a nessuna
  destinazione. **(mia scelta)** Limite di 20 salti per chiamata nel dialplan, oltre il quale
  la chiamata è chiusa con il passaggio nel registro.
- **Numerazione**: IVR e ring group possono avere un **numero interno** facoltativo, nello
  stesso spazio di interni e code (unicità controllata su tutti); senza numero sono raggiungibili
  solo come destinazione.

### 3. IVR (entità `ivr`)

- Nome, numero interno facoltativo, **audio d'apertura** obbligatorio.
- **Opzioni** `0`-`9`, `*`, `#`, ciascuna verso una destinazione.
- **Nessuna scelta**: timeout (predefinito 5 s, 1-30); ripete il messaggio fino a N volte
  (predefinito 2) poi va alla destinazione «nessuna scelta».
- **Opzione non valida**: messaggio (audio della libreria o quello di sistema «opzione non
  valida», predefinito) e al massimo N tentativi (predefinito 3), poi destinazione «non valida».
- **Composizione diretta** facoltativa: chi chiama può comporre il numero di un interno del
  tenant. **(mia scelta)** Attesa fra le cifre 2 s; se un'opzione è anche l'inizio di un numero
  di interno, l'IVR aspetta le cifre successive; il pannello segnala questi casi.
- Più livelli: un'opzione verso un altro IVR.

### 4. Ring group (entità `ring_group`)

- Nome, numero interno facoltativo, **strategia**: `all` (tutti insieme), `ordered` (uno alla
  volta nell'ordine), `memory` (uno alla volta ripartendo dal successivo a chi ha risposto
  l'ultima volta; lo stato vive in AstDB, scritto dal dialplan).
- **Membri**: interni del tenant (squillano tutti i telefoni dell'interno) e numeri esterni
  (escono con le rotte in uscita). **(mia scelta)** Il cellulare e il follow-me di un interno
  membro non scattano dentro un ring group.
- Tempo di squillo: per membro in `ordered`/`memory`, totale in `all` (predefinito 20 s).
- **Destinazione se nessuno risponde**.
- **(mia scelta)** Prefisso facoltativo del nome chiamante («Vendite: ») e conferma «premi 1»
  sui membri esterni, come nel follow-me.

### 5. Code (estensione di `queue`)

- **Strategie** in più: `rrmemory`, `linear`, `fewestcalls`, `wrandom`, oltre a quelle attuali.
- **Priorità** della chiamata dalla destinazione (§2).
- **Musica d'attesa**: classe predefinita di sistema oppure uno o più audio della libreria
  (ordine casuale o nell'ordine).
- **Annunci**: messaggio d'ingresso facoltativo (audio); posizione e tempo d'attesa stimato con
  i suoni di sistema, ogni N secondi (predefinito 60, 0 = spenti); messaggio periodico
  facoltativo (audio).
- **Uscite**: tempo massimo d'attesa → destinazione; lunghezza massima della coda → destinazione;
  **(mia scelta)** nessun operatore disponibile (nessuno entrato, o tutti in pausa) →
  destinazione subito, invece di aspettare.
- Squillo per operatore (predefinito 15 s), pausa fra tentativi (5 s), tempo di riordino dopo
  la chiamata (predefinito 0).
- **Operatori fissi** (come oggi) e **operatori che entrano ed escono** (scelta dell'utente):
  - la coda ha l'elenco degli interni **autorizzati** a entrare;
  - **(mia scelta)** codici: `*45` + numero coda entra/esce da quella coda; `*45` da solo
    entra/esce da tutte le code per cui l'interno è autorizzato; `*46` pausa/ripresa su tutte;
    messaggio di conferma con i suoni di sistema;
  - lo stato è di Asterisk (`AddQueueMember`/`RemoveQueueMember`/`PauseQueueMember`,
    `persistentmembers`), sopravvive ai riavvii e alle rigenerazioni di `queues.conf`;
  - pannello e TUI mostrano per ogni coda gli operatori (entrato, in pausa, in chiamata) e le
    chiamate in attesa, letti via ARI (funzioni `QUEUE_MEMBER*`, `QUEUE_WAITING_COUNT`), e con
    `Queues: Scrittura` fanno entrare, uscire, mettere in pausa un operatore attraverso un
    context di controllo creato via ARI come `ygg-astdb`.
- Un operatore (fisso o entrato) fa squillare **tutti i telefoni dell'interno**, e il suo stato
  occupato è rispettato (oggi squilla un solo endpoint).

### 6. Follow-me (per interno)

- Attivo/non attivo, **squillo iniziale** dei telefoni dell'interno (predefinito 15 s), poi una
  **catena di passi** in ordine; ogni passo: destinazione di tipo `extension`, `external`,
  `ring_group` o `queue`, con il suo tempo di squillo.
- **(mia scelta)** Durante i passi `extension` ed `external` continuano a squillare anche i
  telefoni dell'interno. Un passo `queue` o `ring_group` è **finale**: i telefoni dell'interno
  smettono di squillare, la chiamata entra nella coda o nel ring group (con musica o squillo e le
  loro uscite) e la catena finisce lì; il suo tempo di squillo non si applica.
- **Conferma** «premi 1 per accettare» sui passi esterni (predefinita attiva), perché la
  segreteria del cellulare non prenda la chiamata.
- Se nessuno risponde: comportamento attuale dell'interno senza risposta (voicemail arriverà
  nel pezzo 5).
- **(mia scelta)** Vale per le chiamate dirette all'interno (composte o da una destinazione
  `extension`); non scatta quando l'interno squilla come operatore di coda o membro di un ring
  group.
- **Attivazione dal telefono** **(mia scelta)**: `*21` attiva/disattiva il follow-me dell'interno
  da cui si chiama; lo stato «attivo» vive in AstDB (letto dal dialplan, mostrato e cambiato dal
  pannello via ARI), la catena in MongoDB.
- **Stato in AstDB e copia in MongoDB** **(mia scelta)**, per il follow-me attivo e per gli
  operatori entrati e in pausa: AstDB è lo stato che decide le chiamate; MongoDB ne tiene una
  copia, aggiornata da `yggdrasil` quando cambia (pannello, TUI, REST) e riletta periodicamente
  da AstDB (per i cambi fatti dal telefono). Alla generazione `yggdrasil` semina AstDB dalla
  copia solo dove la chiave manca (prima installazione, ripristino, migrazione); chiave assente
  e nessuna copia = follow-me non attivo, operatore fuori. Così backup e ripristino della
  Fase 11 (MongoDB per tenant) non perdono questi stati.
- **Migrazione**: un interno con `mobile.mode = After{seconds}` diventa un follow-me attivo con
  squillo iniziale `seconds` e un passo esterno verso il cellulare (senza conferma, come oggi);
  il cellulare `Together` resta com'è. Versione nuova in `TELEPHONY_MIGRATIONS`; pagine web e TUI
  dell'interno offrono per il cellulare solo «insieme».

### 7. Registro chiamate

- Passaggi nuovi, con frasi condivise web/TUI in `step_sentence`: «IVR Benvenuto: premuto 2 →
  coda Vendite», «IVR Benvenuto: nessuna scelta → …», «IVR Benvenuto: opzione non valida → …»,
  «Ring group Commerciale: risposto da interno 101» / «nessuna risposta → …», «Coda Vendite:
  attesa 45 s → risposto da interno 102» / «tempo massimo → …» / «nessun operatore → …»,
  «Follow-me di 100: passo 2 (cellulare) → risposto», «Audio Chiusura e riaggancio».
- Le code compaiono con il **nome** oltre al numero (oggi «coda 600», scostamento del pezzo 2).
- Formato dei passaggi esistenti invariato.

### 8. Pannello web, TUI, REST

- Pagine nuove nel gruppo Telefonia: **Audio** (elenco con durata e utilizzi, carica, registra
  dal telefono con il codice, ascolta, scarica, elimina), **IVR**, **Ring group**; pagina della
  **coda** estesa (strategie, musica, annunci, uscite, operatori autorizzati) con la vista dal
  vivo degli operatori e delle attese; **follow-me** nella pagina dell'interno; scelta della
  destinazione unica e riusata ovunque (tipo + elemento).
- Le stesse funzioni nella TUI (caricamento da percorso, niente ascolto) e nella REST, sopra gli
  stessi servizi; testi e validazioni condivisi in `yggdrasil_ui` come nel pezzo 2.
- **Permessi (mia scelta)**: moduli nuovi `Sounds`, `Ivr`, `RingGroups` (Elenco vede, Scrittura
  modifica); code e loro operatori con `Queues`; follow-me con `Extensions`; lingua di sistema
  con il permesso attuale delle impostazioni del tenant. Ruoli predefiniti aggiornati come per i
  moduli esistenti.
- Regole UI di sempre: solo componenti del registro rust-ui (caricamento con `input`
  `type="file"`, `attachment`, `progress`), `ListGrid`, `EditPageHeader`, `Toast`, tutta
  larghezza, screenshot chiaro/scuro a 1440 e 390 guardati.

### 9. Prova end-to-end

- Test di installazione (debian-12, alpine-3.22) con SIPp:
  - un audio caricato dalla REST (WAV e MP3) è convertito e suona nell'IVR;
  - IVR: opzione DTMF (RFC 2833) → coda; nessuna scelta → destinazione; composizione diretta;
  - ring group `ordered`: il primo non risponde, risponde il secondo;
  - coda: un operatore entra con `*45`, una chiamata gli arriva; in pausa con `*46` la chiamata
    esce per «nessun operatore»; tempo massimo d'attesa → destinazione;
  - follow-me: l'interno non risponde, risponde il passo esterno (attraverso un trunk SIPp) con
    la conferma «1»;
  - suoni di sistema italiani presenti e usati;
  - registro chiamate verificato su ognuno.

## Lasciato a chi costruisce

- Librerie Rust per decodifica e ricampionamento (licenze compatibili, nessuna dipendenza di
  sistema), e verifica che compilino nella build statica dei rilasci.
- Meccanica del dialplan di IVR, ring group, follow-me, contatore dei salti e stato di AstDB,
  purché decisa nel dialplan, provata su Asterisk 22 e coperta da test.
- Come far squillare tutti i telefoni di un interno operatore di coda (canale `Local` con
  `state_interface` o equivalente), provato su Asterisk 22.
- Percorso esatto della cartella degli audio e modo in cui Asterisk la trova.
- Forma dei documenti MongoDB e della REST multipart, purché i documenti esistenti restino
  validi o siano migrati.
- Forma delle pagine (con i componenti del registro) e della vista dal vivo delle code.
- Divisione in task del piano.

## Scostamenti decisi in esecuzione

- **Giri chiusi (R4).** Un giro è rifiutato solo se fatto di archi automatici (`no_input` dell'IVR,
  `no_answer` del ring group, uscite di coda, passi del follow-me). Le opzioni DTMF e `invalid`
  nascono da tasti premuti e non contano: così «torna al menu principale» è ammesso. Il contatore
  dei 20 salti si azzera su ogni scelta DTMF.
- **Follow-me e classe (R5).** «Usa la classe dell'interno» vale come le rotte che l'interno può
  comporre: un interno senza classe ha tutte le rotte, come per le sue chiamate.
- **Uscite di coda (R6).** Non possono essere `external`, perché la coda non ha `external_class`.
  Per uscire si passa da un ring group con un membro esterno.
- **Identità senza ripiego (R7).** Su un trunk senza `accepts_foreign_cli` e senza un CallerID di
  ripiego l'uscita è chiusa con il passaggio nel registro, un `warn` in generazione e un avviso
  nel pannello: mai il numero di un altro.
- **Postazione nei ring group (R8).** Un interno membro fa squillare anche la postazione condivisa
  che ha occupato.
- **Letture del follow-me (R9).** `GET` del follow-me e di `/active` a livello Elenco: `GET
  /extensions` espone già il cellulare a Elenco.
- **Semina (R10).** `DB_EXISTS` in `ygg-followme` e, a chiave assente, ripiego sulla copia generata
  in `follow_me_check` e `*21`.
- **Tasto 9 in `*77` (R11).** Il riascolto annuncia `vm-savemessage` («1 o 9»): anche 9 salva.
- **Importazione dalla TUI (R12).** Non un percorso qualsiasi sul server, ma solo il nome di un file
  in `/srv/yggdrasil-import/<tenant>/`, fuori da `data_dir`, senza collegamenti, con un unico
  errore per mancante, illeggibile, non file e riservato.
- **Suoni scelti.** `option-is-invalid` non è nei core sounds 1.6.1: l'opzione non valida usa
  `pm-invalid-option`; la conferma dei passi esterni usa `followme/options`.
- **`format_pcm`.** Nei moduli del tarball i file `.g722` li gestisce `format_pcm`: `format_g722`
  non esiste in Asterisk 22.
- **Permesso di registrazione (R13).** Il flag «può registrare audio» sta nelle opzioni
  dell'interno, da REST, web e TUI, con `Extensions: Scrittura`. Il piano l'aveva omesso; lo ha
  fatto emergere la prova end-to-end del Task 11.
- **Identità dopo la risposta (R14).** I trunk con `accepts_foreign_cli = false` generano
  `send_connected_line = no`, così un aggiornamento dopo la risposta non può portare il numero
  di chi chiama.
