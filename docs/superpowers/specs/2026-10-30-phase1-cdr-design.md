# Registro chiamate (CDR) (Fase 1, pezzo 4) — design

Stato: approvato dall'utente il 2026-10-30; implementato sul branch `feat/phase1-cdr`, merge in `develop` eseguito il 2026-10-30 (HEAD `11c01ff`). Scostamenti nell'ultima sezione.

## Intento

Chi amministra un tenant deve poter ricostruire cosa è successo a una chiamata e in che ordine:
da dove è entrata, che giro ha fatto, chi ha squillato, chi ha risposto, chi ha chiuso e perché.
Parole dell'utente: "dobbiamo ricostruire tutto il percorso di una chiamata per capire cosa è
successo e in che ordine".

Il registro è la stessa vista sulla web e sulla TUI (la TUI ha già la voce "CDR" segnaposto dal
pezzo 3). Chiude la Fase 1.

## Decisioni dell'utente

1. **Lista delle chiamate**, una riga per chiamata, con: data e ora di inizio, chi chiama, chi
   riceve, Paese del numero esterno, durata, esito.
2. **Numeri esterni censurati** per chi non ha almeno `Lettura` sul modulo `PersonalData`
   ("Dati personali"); chi ce l'ha li vede completi. Gli interni restano sempre in chiaro.
3. **Riga espandibile con il percorso** completo della chiamata, passaggio per passaggio, in
   ordine: trunk e numero chiamato in entrata, rotta, coda e attesa, ogni interno fatto squillare con
   il suo esito, chiusura con chi ha chiuso e la causa restituita dall'endpoint. Controlli orari e
   scelte dinamiche (IVR) non esistono ancora (Fase 2): il percorso deve accoglierli come nuovi tipi
   di passaggio senza cambiare il formato dei record già salvati.
4. **Due viste del percorso**, approvate su bozza: linea del tempo (una frase per passaggio con il
   tempo dall'inizio) e tabella dei passaggi (Tempo, Passaggio, Oggetto, Esito, Durata).
   **Default: linea del tempo**; ogni utente sceglie la sua vista e la scelta resta salvata.
5. **Conservazione configurabile per tenant, default 3 mesi**; dopo, i record si cancellano da
   soli.
6. **Nessun ruolo predefinito vede i numeri completi** (risposta al builder check, 2026-10-30): i
   ruoli del seed restano come sono (`tenant-admin` ha `Cdr: Scrittura` e `PersonalData: Nessuno`).
   I numeri completi si vedono solo se un amministratore assegna esplicitamente un ruolo con
   `PersonalData: Lettura` a chi ha anche `Cdr: Lettura`. Motivo dell'utente: evitare problemi
   legislativi. Nessuna modifica al seed né migrazione dei ruoli.
7. **Trasferimenti nel percorso, una sola riga** (risposta al builder check): un trasferimento
   (cieco o con consultazione) è un passaggio del percorso, per esempio "Trasferita da 201 a 203",
   e la chiamata resta un'unica riga che segue chi ha chiamato fino all'ultimo riaggancio. Parole
   dell'utente: "mi piace di più e dà l'idea di continuità".
8. **Nome del chiamante esterno censurato, con un'impostazione indipendente dal numero**
   (risposta al builder check): per sicurezza il nome che arriva dall'esterno (CallerID name) si
   censura come il numero, ma la censura del nome si accende e si spegne da sola, slegata da quella
   del numero. *Mia lettura:* è un'impostazione del tenant "Censura il nome dei chiamanti esterni",
   default accesa; accesa, il nome si vede solo con `PersonalData: Lettura`; spenta, il nome si vede
   a chiunque abbia `Cdr: Lettura`. La censura del numero non ha interruttore (decisione 2).
   Quando il nome è censurato, non si cerca per nome.

Bozza approvata (web, riga espansa con linea del tempo):

```
Inizio               Da                 A                        Paese        Durata  Esito
▾ 2026-10-30 09:14:02 +39 333 ••• •567  Centralino (0612345678)  Italia       3:41    Risposta (202)
   +0s   Entrata dal trunk Telecom, DID 0612345678
   +0s   Rotta in entrata Centralino
   +9s   Coda Supporto: in attesa
   +9s   Squilla interno 201 → nessuna risposta dopo 20s
   +29s  Squilla interno 202 → risposto
   +51s  Uscita dalla coda: attesa totale 42s
   +4:32 Chiusa dal chiamante · causa 16 "Normal clearing"
▸ 2026-10-30 08:57:40 201 Mario         +44 20 ••• •912          Regno Unito  0:00    Occupato
▸ 2026-10-30 08:50:11 +1 415 ••• •033   Supporto                 Stati Uniti  0:00    Persa in coda
```

## Obiettivi

- Ogni chiamata conclusa che tocca un tenant produce un record CDR nel database del tenant
  (`tenant_{slug}`), con l'elenco ordinato dei passaggi.
- Pagina web `/{t}/admin/cdr` (voce "Registro chiamate" nella barra laterale) e sezione "CDR"
  della TUI, con lista, ricerca, paginazione, riga espandibile e scelta della vista.
- Ricerca per: numero (chiamante o chiamato), intervallo di date, direzione (entrata, uscita,
  interna), esito. Più recenti in alto.
- Censura dei numeri esterni (decisione 2) e dei nomi esterni (decisione 8), applicata dal
  server (il dato completo non arriva mai al browser o alla TUI di chi non può vederlo).
- Impostazioni del tenant: "Conservazione del registro chiamate" (mesi), default 3; "Censura il
  nome dei chiamanti esterni", default accesa; "Paese predefinito", default Italia.
- Preferenza dell'utente "Vista del percorso" (linea del tempo / tabella), default linea del tempo,
  condivisa fra web e TUI.

## Non obiettivi

- Esportazione (CSV o altro), statistiche, report per coda: Fase 2 o successive
  (`docs/feature-catalog.md` §5).
- Registrazioni delle chiamate (`CallRecordings`).
- Controlli orari e scelte dinamiche: arrivano con la Fase 2, che aggiungerà i loro passaggi.
- Chiamate in corso nel registro: restano nella pagina "Chiamate attive"; il record nasce alla
  fine della chiamata.
- Modifica o cancellazione manuale dei record.
- Modifiche ai ruoli del seed (decisione 6).
- La pagina "Chiamate attive", che oggi mostra numeri e nomi esterni completi a chi ha
  `ActiveCalls: Elenco`, resta invariata in questo pezzo (*mia scelta*, domanda non risolta
  dall'utente): l'incoerenza con la censura del registro va nel backlog della Fase 11.

## Anti-obiettivi (sarebbe un fallimento anche se funziona)

- Un numero esterno completo (o un nome esterno, con la censura del nome accesa) che arriva al client di chi non ha `PersonalData: Lettura`, in
  qualunque forma: HTML, JSON della TUI, attributi, tooltip, log del servizio.
- Una ricerca per numero esterno che permette a chi vede i numeri censurati di scoprire chi ha
  chiamato provando numeri (oracolo): senza il permesso si cerca solo per interno. Lo stesso per
  il nome, quando è censurato.
- Record di un tenant visibili da un altro tenant, o passaggi di un tenant nel record di un altro
  (una chiamata interna fra tenant non esiste; una chiamata che passa dai trunk resta del tenant
  che la origina o la riceve).
- Un percorso fuori ordine o con buchi silenziosi: se il servizio perde gli eventi (riavvio,
  connessione ARI persa), il record lo dice ("percorso incompleto") invece di sembrare completo.
- Il registro che rallenta o blocca la gestione delle chiamate: la scrittura del CDR non sta mai
  sul percorso della chiamata.

## Vincoli

- MongoDB è l'unico datastore (kickoff §4.3, ADR-0003): un database per tenant, nessun file
  intermedio come archivio.
- Vincoli del progetto: Rust 2024, nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione;
  suite `cargo test --workspace -- --test-threads=1`, fmt, clippy `-D warnings`; nulla installato
  sull'host (test solo in Docker); testi in italiano con accenti corretti.
- Le regole stanno nello strato di servizio (`crates/yggdrasil-server/src/services/`) e la TUI le
  usa attraverso il canale locale, come per le altre sezioni (anti-obiettivo della spec della TUI).
- Permessi: lista e dettaglio richiedono `Cdr: Lettura` (il seed dà `Scrittura` all'amministratore
  del tenant). Numeri completi e ricerca per numero esterno richiedono `PersonalData: Lettura`.
  Modificare la conservazione richiede `Cdr: Scrittura`.
- Risposte REST e pagine esistenti invariate.

## Come funziona (deciso)

- **Fonte degli eventi** (*mia scelta*): il flusso ARI che il servizio già riceve
  (`crates/yggdrasil-ari/src/events.rs`, `subscribeAll=true`), più segnaposto nel dialplan generato
  (`crates/yggdrasil-telephony/src/config_gen.rs`), per esempio `UserEvent` all'ingresso di una rotta
  e attorno a `Queue()`, per i passaggi che ARI non vede da solo. Asterisk è figlio del servizio:
  se il servizio si ferma, si fermano anche le chiamate, quindi non serve un archivio intermedio su
  disco. Gli eventi alimentano un accumulatore in memoria per chiamata; a fine chiamata il record
  si scrive su MongoDB in un task separato. Alla riconnessione ARI (o all'avvio) le chiamate rimaste
  aperte nell'accumulatore e non più presenti in Asterisk si chiudono con esito "Interrotta" e il
  segno "percorso incompleto".
- **Una chiamata** = l'insieme dei canali legati da chi chiama fino all'ultimo riaggancio (il
  `linkedid` di Asterisk). Un record per chiamata e per tenant. Con un trasferimento con
  consultazione Asterisk unisce due chiamate: il record segue la chiamata del chiamante originale,
  vi aggiunge il passaggio "trasferimento" e i passaggi successivi; la chiamata di consultazione
  (l'interno che telefona al destinatario prima di passarlo) non diventa una riga a sé ma un
  passaggio dentro il trasferimento. Il builder verifica gli eventi reali (`BridgeAttendedTransfer`,
  `BridgeBlindTransfer`) contro Asterisk.
- **Passaggi** come elenco ordinato di elementi con: tempo dall'inizio, tipo, oggetto, esito,
  durata opzionale. Tipi di questo pezzo: trasferimento (cieco o con consultazione, da chi a chi), entrata dal trunk (con DID), rotta in entrata, rotta in
  uscita, uscita dal trunk, coda (ingresso, uscita con attesa ed esito), squillo verso un interno o
  un numero esterno (con esito: risposto, nessuna risposta, occupato, rifiutato, non raggiungibile),
  chiusura (chi ha chiuso, causa Q.850 con codice e testo). Il tipo è un valore aperto: un tipo
  sconosciuto letto da un record (Fase 2) si mostra con il suo nome invece di rompere la pagina.
- **Campi del record** (oltre ai passaggi): inizio, risposta (se c'è), fine, durata totale, durata
  di conversazione, direzione (entrata / uscita / interna), chiamante e chiamato (numero e nome:
  per gli interni il nome dell'interno, per gli esterni il CallerID name ricevuto, se c'è), Paese del numero esterno, esito, segno "percorso incompleto".
- **Esiti** della lista: Risposta (con l'interno che ha risposto), Non risposta, Occupato, Persa in
  coda, Fallita (nessuna rotta, trunk non raggiungibile, congestione), Interrotta.
- **Durata nella lista** = conversazione; nella riga espansa anche la durata totale.
- **Paese** (*mia scelta*): ricavato dal prefisso internazionale del numero esterno (tabella dei
  prefissi E.164; il builder sceglie se crate o tabella propria). I numeri senza prefisso
  internazionale si attribuiscono al Paese predefinito del tenant, nuova impostazione accanto
  alla conservazione, default Italia. Nessun Paese per gli interni.
- **Censura** (*mia scelta per il formato*): restano visibili il prefisso internazionale, le prime
  3 cifre nazionali e le ultime 3; il resto diventa `•`. Numeri con meno di 7 cifre: visibili solo le
  ultime 2. Il nome censurato diventa `•••` (non se ne mostrano lunghezza né iniziali). Si
  censura solo la parte remota: DID e CallerID del tenant restano in chiaro. Applicata nello strato
  di servizio, prima di costruire la risposta.
- **Conservazione** (*mia scelta*): collezione `cdr` normale (non time-series: il record si scrive
  una volta a fine chiamata e serve un indice per numero e data) con indice TTL sulla data di fine;
  cambiare i mesi aggiorna l'indice (`collMod`); un mese vale 30 giorni. Valori ammessi 1–60 mesi.
  Le tre impostazioni del tenant (conservazione, censura del nome, Paese predefinito) stanno in una
  nuova pagina `/{t}/admin/settings` ("Impostazioni") e nella TUI; si modificano con
  `Cdr: Scrittura`.
- **Vista del percorso**: preferenza salvata sul documento dell'utente nel database del tenant;
  sulla web un interruttore nella riga espansa, sulla TUI il tasto `v`. Cambiarla da una parte vale
  anche per l'altra al prossimo caricamento.
- **Paginazione**: 50 righe per pagina, più recenti in alto.
- **TUI**: la sezione CDR sostituisce il segnaposto; filtri in un riquadro come i moduli
  esistenti, `Invio` espande e chiude la riga, `v` cambia vista, pagine con `PgSu`/`PgGiù`; righe
  entro 80 colonne (Paese come codice di due lettere).

## Lasciato al builder

- Quali eventi ARI e quali `UserEvent` usare per ogni tipo di passaggio, verificandoli contro un
  Asterisk reale (il test di installazione ha già SIPp e chiamate vere).
- Struttura dell'accumulatore, indici MongoDB oltre al TTL, nomi dei campi.
- Testi esatti delle cause Q.850 mostrate (lista chiusa in italiano per le più comuni, codice
  numerico per le altre).
- Layout della pagina web entro lo stile esistente.

## Verifica

- Test unitari: costruzione del record da sequenze di eventi registrate (chiamata interna risposta,
  entrata via trunk in coda con un interno che non risponde e uno che risponde, uscita occupata,
  chiamata persa in coda, eventi persi a metà → "percorso incompleto"); censura; Paese; TTL.
- Test del servizio: permessi (`Cdr` assente → 403; senza `PersonalData` niente numeri completi e
  niente ricerca per numero esterno; censura del nome accesa e spenta), isolamento fra tenant,
  paginazione e filtri; seed invariato (nessun ruolo predefinito ha `Cdr` e `PersonalData` insieme).
- Test di installazione (`packaging/test/in-container-test.sh`): dopo le chiamate SIPp già
  presenti, il registro del tenant contiene i record attesi con i passaggi nell'ordine giusto, letti
  sia dall'API web sia da `yggdrasil tui --raw`: censurati con l'amministratore del seed, completi
  con un ruolo creato nel test con `Cdr: Lettura` e `PersonalData: Lettura`. Almeno un trasferimento
  cieco se SIPp lo permette (altrimenti il trasferimento è provato dai test unitari con eventi
  registrati da un Asterisk reale).

## Scostamenti decisi in esecuzione

Piano `docs/superpowers/plans/2026-10-30-phase1-cdr.md`, eseguito sul branch `feat/phase1-cdr`
(base `19580ee`) con subagent-driven-development; ledger
`.superpowers/sdd/2026-10-30-phase1-cdr/progress.md`.

Decisioni del piano (non nella spec):

- Il `linkedid` non è nel modello `Channel` di ARI in Asterisk 22: `ari.conf` riceve
  `channelvars = CHANNEL(linkedid)` e ogni canale degli eventi lo porta in
  `channelvars["CHANNEL(linkedid)"]`. Il test di installazione lo verifica su Asterisk 22.11.
- I passaggi che ARI non vede da solo vengono da `UserEvent(YggStep,kind: <tipo>,…)` nel dialplan
  generato (rotta in entrata, rotta in uscita, ingresso in coda), con valori solo identificatori
  già validati o `${FILTER(...)}`.
- Il collettore sta in `yggdrasil-server`, tipi del record e archiviazione in
  `yggdrasil-telephony::cdr`. Nessun registro per la sessione di piattaforma: la voce "CDR" esce
  dal menu di piattaforma della TUI.
- Ora mostrata e filtri per data nel fuso orario di sistema del server, formato
  `AAAA-MM-GG hh:mm:ss`. Nessuna ricerca per nome (non è fra i filtri della spec).
- Sessione ARI persa a metà: le chiamate aperte diventano incomplete; alla sessione successiva
  quelle i cui canali non ci sono più si chiudono come "Interrotta". Allo spegnimento le chiamate
  aperte si chiudono come "Interrotta" e lo scrittore svuota la coda entro 5 s. Gli eventi
  arrivano al collettore su un canale senza limite (il ciclo ARI non aspetta mai), le chiamate
  concluse allo scrittore su un canale da 1024.

Decisioni prese durante l'esecuzione (le righe "Ruling" del ledger):

1. Censura: anche un numero con prefisso internazionale e meno di 7 cifre nazionali mostra solo
   il prefisso e le ultime 2 cifre; la regola "meno di 7 cifre" della spec vale per ogni numero,
   non solo per quelli senza prefisso.
2. Un numero senza prefisso si attribuisce al Paese predefinito solo se ha almeno 6 cifre
   nazionali, per non attribuire all'Italia un numero breve come "12345".
3. Il collettore stima se l'oggetto di un trasferimento è un numero esterno; chi scrive il
   record la corregge con l'elenco vero degli interni del tenant, perché il collettore non legge
   il database.
4. Senza `linkedid` il collettore raggruppa per `Dial`: il canale chiamato si unisce alla
   chiamata di chi chiama, ogni altro canale fa chiamata a sé.
5. Il passaggio di trasferimento registra anche chi ha trasferito (campo `from` del passaggio,
   facoltativo nei record), per la frase "Trasferita da 201 a 203" della decisione 7.
6. La direzione si decide da come è nata la chiamata, prima di ogni trasferimento: una chiamata
   interna trasferita verso un numero esterno resta "Interna", e il trasferimento si vede nel
   percorso.
7. "Chi ha chiuso" si sceglie fra il chiamante, i canali che hanno risposto e chi ha rifiutato
   l'ultimo squillo (occupato o non raggiungibile), esclusi i canali che hanno trasferito: la
   regola letterale ("il primo che riaggancia") sbagliava con i membri di coda che non rispondono
   e con chi trasferisce.
8. Il record conserva solo il numero dell'interno che ha risposto, non il suo nome, come nella
   bozza approvata ("Risposta (202)").
9. L'avvio della telefonia riceve anche il contesto di MongoDB, che serve allo scrittore del
   registro (firma interna al binario).
10. La riga di un passaggio nella UI porta anche chi ha trasferito, e la frase del trasferimento
    è "Trasferita da {da} a {a}" (cieco o con consultazione nel dettaglio).
11. La riga di un passaggio nella UI dice anche se l'oggetto è un numero esterno, per scegliere
    la frase giusta.
12. Le server function del registro hanno argomenti piatti, come le altre del progetto; il
    backend della TUI riceve gli stessi tipi dei filtri e delle impostazioni.
13. I filtri di direzione ed esito usano i valori salvati (`inbound`, `busy`…); un valore o una
    data non validi danno 400 sul campo.
14. La pagina "Impostazioni" si apre anche con `Cdr: Lettura`, in sola lettura; la voce nella
    barra laterale compare solo con `Cdr: Scrittura`, e il salvataggio resta bloccato dal server
    senza `Scrittura`. La TUI fa lo stesso (fix-wave della review finale): voce "Impostazioni" nel
    menu solo con `Cdr: Scrittura`, sezione in sola lettura per chi ha solo `Lettura`.
15. Nella TUI, nelle colonne "Da" e "A", un numero censurato troppo lungo si tronca da sinistra
    ("…••• •567"): le ultime cifre sono l'unica parte che distingue un numero censurato; il
    prefisso del Paese resta nella colonna Paese e nella riga espansa.

Verifica su Asterisk 22.11 reale (Task 10, test di installazione con SIPp, sezione 16f):

- `channelvars = CHANNEL(linkedid)` funziona: tutti i canali di tutti gli eventi osservati portano
  il `linkedid`, e il raggruppamento di ripiego per `Dial` non è mai servito. Il trasferimento cieco
  via `REFER` produce un solo record con il passaggio `transfer` (da 101 a 102): Asterisk manda
  `BridgeBlindTransfer` sul canale di chi trasferisce, lo distrugge senza `ChannelHangupRequest`,
  e il canale del chiamante esegue l'exten di destinazione con un `Dial` nuovo e lo stesso
  `linkedid`. Asterisk non manda il BYE a chi trasferisce: lo scenario SIPp lo manda dopo la
  NOTIFY finale, come chiede RFC 5589.
- Il CANCEL di un chiamante PJSIP mentre squilla chiude con la causa 127 ("Interworking,
  unspecified"), con `Dial` finale `CANCEL`: il collettore classificava la chiamata come "Fallita";
  ora un ultimo squillo `CANCEL` vale "Non risposta" (la causa 127 resta nella chiusura del
  percorso).
- app_queue pubblica i `Dial` dei membri (dialstring `PJSIP/{slug}-{interno}`); a fine attesa di un
  membro manda due `Dial` finali (`NOANSWER` e poi `CANCEL`) e riprova con un canale nuovo, che
  diventa un altro squillo nel percorso. Quando il chiamante rinuncia non c'è `QUEUESTATUS`:
  l'uscita "persa" viene dal riaggancio. `QUEUESTATUS` (per esempio `TIMEOUT`) non è stato
  osservato dal vivo, perché le code generate non hanno un tempo massimo: resta coperto dai test
  unitari.
- Dialplan: nel context `from-trunk-…` l'exten `h` con un solo `NoOp()` faceva eseguire ad Asterisk
  la priorità 2 del ramo finale (`Hangup(1)`), e ogni chiamata in entrata finiva con la causa 1
  "Unallocated" al posto di quella vera; ora `h` è `Hangup()`, che chiude lasciando la causa.
- Una chiamata in entrata sulla Request-URI senza numero (trunk con registrazione) entra nell'exten
  `s` con DID vuoto: il chiamato non mostra più "s" come numero ma solo il nome della rotta.

Fix-wave della review finale (`final-review.md` del ledger):

- **Natura delle parti dagli interni veri del tenant, non dalla direzione.** Lo scrittore legge
  interni, code, rotte e trunk del tenant: un numero fuori dagli interni non è mai `Extension` e
  non entra in `search_extensions` (né come `answered_by` né come `from` di un trasferimento); un
  numero che non è un interno né un numero del tenant (coda, DID di una rotta in entrata,
  CallerID di rotte, trunk e interni, confrontati anche in E.164) è `External`. In entrata il
  chiamante resta sempre esterno e il chiamato il DID; in uscita il chiamato è sempre esterno.
  Chiude la fuga delle chiamate viste solo dall'istantanea ARI (chiamato in uscita salvato come
  numero del tenant, chiamante esterno salvato come interno e cercabile senza `PersonalData`).
  Nel collettore i canali sconosciuti dell'istantanea si aprono in ordine di `creationtime`, e un
  primo canale nel context `tenant-{slug}-out_{n}` rende la chiamata in uscita anche senza il
  marcatore della rotta.
- **Chiamato in uscita:** il numero mandato al trunk (soggetto del primo squillo esterno, dopo
  `strip` e `prepend` della rotta), non quello composto con il prefisso d'accesso; il numero
  composto resta solo come ripiego se lo squillo manca.
- **Nome che porta il numero:** per chi non ha `PersonalData: Lettura` un nome esterno con 7 o più
  cifre, o con le cifre del numero nazionale della parte, è censurato anche con la censura del
  nome spenta.
- **Forma mostrata dall'E.164 salvato:** numeri e Paese delle parti si mostrano e si censurano
  dall'E.164 e dal Paese calcolati alla scrittura; si normalizza con il Paese predefinito di oggi
  solo se l'E.164 manca.
- **Scrittore che non muore:** ogni record è elaborato in un task a sé (un panico perde solo quel
  record, con un `error!` che riporta il solo `linkedid`); uno scrittore terminato è segnalato con
  `error!` e riavviato. Allo spegnimento eventi rimasti, chiusura delle chiamate aperte, invii e
  svuotamento stanno tutti dentro i 5 s.
- Test di allineamento fra `as_storage_str` e i valori serde di `Direction` e `OutcomeKind`.
- Test di installazione 16f: il controllo dei numeri nel log richiede un log non vuoto, tratta un
  errore di `grep` come fallimento e cerca anche le forme E.164 ricavate dal registro.
