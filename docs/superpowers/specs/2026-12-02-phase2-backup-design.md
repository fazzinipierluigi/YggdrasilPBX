# Backup e ripristino — Fase 2, pezzo 8 (catalogo §11)

Stato: bozza scritta in autonomia il 2026-12-02. L'utente ha chiesto di procedere a oltranza
e di prendere le decisioni al suo posto, elencandole nel report del mattino. Ogni scelta fatta
senza di lui è marcata **[scelta mia]**.

## 1. Perché

Il catalogo (§11) chiede un backup e un ripristino della configurazione, cioè MongoDB per
tenant più la configurazione di Asterisk, pianificabile da `yggdrasil` e senza strumenti
esterni (niente `mongodump`). Oggi `docs/mongodb.md` dice che il backup è a carico di chi
amministra MongoDB: un'installazione piccola, senza un DBA, non ha nessun backup.

Successo vuol dire due cose:
- un amministratore che rompe la configurazione di un tenant la riporta allo stato di ieri
  con due clic, senza toccare gli altri tenant;
- chi perde la macchina installa Yggdrasil su una nuova, esegue un comando con il file di
  backup e la chiave, e riparte con interni, rotte, trunk, audio e segreterie.

Gli aggiornamenti del sistema (seconda riga del §11) sono della Fase 9 (ADR-0004,
`yggdrasil-updater`). L'alta affidabilità (terza riga) è fuori perimetro.

## 2. Obiettivi, non obiettivi, anti-obiettivi

**Obiettivi**
1. Backup completo di MongoDB (DB di controllo e tutti i DB dei tenant, esclusi i dati di
   esercizio elencati al §4) e dei file sorgente su disco: audio caricati e, a scelta,
   messaggi di segreteria.
2. Backup pianificato, ogni giorno a un'ora scelta, con conservazione degli ultimi N, più un
   backup manuale da pannello, TUI, REST e riga di comando.
3. Ripristino di un solo tenant a caldo, dal pannello, dalla TUI e dalla REST di piattaforma.
4. Ripristino completo a freddo da riga di comando (`yggdrasil restore`), per il disaster
   recovery su una macchina nuova.
5. File cifrati: un backup scaricato non espone password SIP, password dei trunk e PIN.
6. `yggdrasil check-security` avvisa se i backup pianificati non riescono.
7. **I backup interni sono opzionali e disattivati di default** (richiesta dell'utente): chi
   usa un sistema di backup esterno non li attiva e non riceve avvisi, chiavi o cartelle che
   non ha chiesto.

**Non obiettivi**
- Copia verso destinazioni remote (SFTP, S3, condivisioni): il file si scarica o si copia a
  mano. Va alla Fase 9 o alla Fase 11 **[scelta mia]**.
- Backup delle registrazioni delle chiamate, del registro chiamate (CDR) e dei log di audit:
  sono storico di esercizio, grandi, con una conservazione loro (pezzo 6) **[scelta mia]**.
- Backup incrementali o differenziali.
- Caricamento di un file di backup dal pannello web (il ripristino completo è a riga di
  comando; per il ripristino di un tenant il file deve essere già nella cartella dei backup).
- Backup di `config.toml`, `yggdrasil.env` e certificati TLS: stanno in `/etc/yggdrasil`, che
  il servizio non può scrivere; la documentazione dice di salvarli a parte.

**Anti-obiettivi** (fallimenti anche se «funziona»)
- Un ripristino che lascia un tenant a metà senza dirlo: MongoDB standalone non ha
  transazioni, quindi durante la fase distruttiva il tenant è sospeso e, se qualcosa fallisce,
  si torna da soli al backup «prima del ripristino» (vedi §7.2).
- Un ripristino di un tenant che tocca altri tenant o la piattaforma.
- Un backup in chiaro con le password SIP in una cartella leggibile da altri utenti, o un
  segreto (chiave, password) in log, audit o risposte REST.
- Un backup che sembra riuscito ma non si può ripristinare: ogni backup si verifica dopo la
  scrittura (§5.4).
- Un ripristino di un backup fatto da una versione più nuova del programma, con migrazioni
  che il binario non conosce.

## 3. Approcci considerati

1. **Dump nativo via driver (scelto).** Il servizio legge ogni collezione con il driver
   `mongodb` e scrive i documenti BSON così come sono in un archivio `tar`, compresso e
   cifrato, insieme alle definizioni degli indici (come il `metadata.json` di `mongodump`).
   Ripristino simmetrico. Senza perdite (tipi BSON e indici intatti), indipendente dal modello
   di dominio.
2. **`mongodump`/`mongorestore`.** Escluso dal catalogo (strumento esterno) e assente sulle
   macchine con MongoDB remoto.
3. **Esportazione «di dominio» in JSON/YAML leggibile** (interni, rotte, trunk…). Portabile e
   leggibile, ma ogni tipo nuovo va aggiunto a mano e si rischia di dimenticarne uno: una
   perdita di dati silenziosa. Utile per un futuro «esporta tenant», non per il backup.

## 4. Cosa contiene un backup

### 4.1 MongoDB

Le collezioni di `yggdrasil_control` e di ogni `tenant_SLUG` registrato in `tenants` stanno
in **due elenchi espliciti**, uno di inclusione e uno di esclusione, in una sola costante del
codice **[scelta mia]**. Un test crea un DB di controllo e uno di tenant con tutte le
migrazioni e fallisce se una collezione non è in esattamente uno dei due elenchi: chi aggiunge
una collezione deve decidere. Se a runtime compare una collezione in nessuno dei due elenchi,
si include (nel dubbio si salva) e si scrive un avviso nel log.

| DB | Collezioni escluse | Perché |
|---|---|---|
| controllo | `platform_sessions`, `platform_audit`, `security_bans` | sessioni, storico, blocchi temporanei |
| tenant | `sessions`, `audit_log`, `cdr`, `recordings`, `parked_calls`, `conference_sessions`, `breakglass_grants`, `voicemail_notifications`, `voicemail_written_pins` | sessioni, storico, stato di chiamate in corso, coda delle notifiche; per `voicemail_written_pins` vedi §7.4 |

**Delle collezioni escluse si salvano solo gli indici** (unici e TTL compresi), mai i
documenti: il manifesto ha una voce con `only_indexes: true` e `documents: 0`, senza membro
nell'archivio; i ripristini li ricreano con `createIndexes` senza toccare i dati.

Tutte le altre collezioni note sono incluse, compresa `queue_agents` (chi fa parte di una coda
è configurazione) e `_schema_migrations` (dice a che versione è ogni DB).

**Documenti di `platform_config`** (regola per `_id`, nel ripristino completo):
- `security`: si ripristina;
- `security_runtime`: non si salva (stato in esecuzione);
- `backup`: si ripristinano le impostazioni del §6.1, ma `ultimo_esito` e `chiave_salvata`
  restano quelli della macchina di destinazione;
- `asterisk`: è legato alla macchina (versione di Asterisk installata, percorsi, utente ARI).
  Si salva ma non si ripristina se la destinazione ne ha già uno; se non ce l'ha, si usa
  quello del backup.

**Indici.** Per ogni collezione inclusa il backup salva le definizioni degli indici
(`listIndexes`, tranne `_id_`). Il ripristino crea la collezione e i suoi indici prima di
scrivere i documenti: le migrazioni già segnate come applicate in `_schema_migrations` non
ripartono, quindi senza questo passo un DB nuovo resterebbe senza indici unici e TTL.

### 4.2 File

| Contenuto | Percorso sorgente | Nel backup |
|---|---|---|
| audio caricati | `<data_dir>/sounds/<slug>/` | sempre |
| messaggi di segreteria | `<data_dir>/asterisk-var/spool/voicemail/tenant-<slug>/` | se l'impostazione «includi le segreterie» è attiva (predefinito sì) **[scelta mia]** |

Non entrano: configurazione generata di Asterisk (si rigenera da MongoDB), AstDB (stato di
esercizio con copie in MongoDB), musica d'attesa (statica nel pacchetto di Asterisk),
registrazioni, binari.

### 4.3 Manifesto

`manifest.json` nell'archivio, **ultimo** membro (gli SHA-256 si conoscono solo alla fine):
- formato (`1`), versione del programma che l'ha scritto, data UTC, tipo (`pianificato`,
  `manuale`, `prima_del_ripristino`);
- per ogni DB: nome, slug del tenant, versioni di `_schema_migrations` per owner, numero di
  documenti e definizioni degli indici per collezione (per le collezioni escluse, dal
  catalogo §4.1, solo gli indici: `only_indexes: true`, `documents: 0`, nessun membro; il
  campo manca nei backup vecchi e vale `false`);
- per ogni membro dell'archivio: percorso, dimensione, SHA-256;
- se le segreterie sono incluse.

Nessun segreto nel manifesto. Il manifesto è dentro la parte cifrata.

Accanto a ogni backup, un riepilogo in chiaro `<nome>.yggbak.json` (0600) con tipo, data,
versione, dimensione, slug dei tenant e «segreterie sì/no»: serve all'elenco del pannello
senza decifrare il file. Un backup senza riepilogo (copiato a mano) si elenca decifrandolo
**[scelta mia]**.

## 5. Formato e cifratura

### 5.1 Archivio
`tar` (crate `tar`, già nella workspace) compresso con gzip (`flate2`, già presente), poi
cifrato. Dentro: `manifest.json`, `mongo/<db>/<collezione>.bson` (documenti BSON concatenati,
come `mongodump`), `files/sounds/<slug>/…`, `files/voicemail/<slug>/…`.

Nome del file: `yggdrasil-AAAAMMGG-HHMMSS-<tipo>.yggbak` (ora UTC). Cartella:
`/var/lib/yggdrasil/backups`, modo 0700, file 0600, proprietario `yggdrasil`.

### 5.2 Cifratura **[scelta mia]**
Formato [age](https://age-encryption.org/v1) con il crate `age` (Rust puro, MIT/Apache),
destinatario ibrido post-quantistico `age::pq` (ML-KEM-768 + X25519, identità `AGE-SECRET-KEY-PQ-1…`): dalla 0.13 i tipi X25519 classici sono deprecati (prova del Task 1). Motivo: i backup contengono password SIP e dei trunk in chiaro (lo
schema attuale le conserva così) e un file scaricato esce dalla macchina.

- **Chiave del backup.** Al primo uso (primo backup, «Mostra chiave» o `yggdrasil backup chiave`), non all'avvio, il servizio genera un'identità
  age e la salva in `/var/lib/yggdrasil/backups/chiavi.age-identity` (0600). Il file può
  contenere più identità, una per riga: si cifra sempre con la **prima**, si decifra provandole
  tutte. La parte pubblica serve a cifrare, la privata a ripristinare.
- **Chiave di recupero.** L'identità privata (`AGE-SECRET-KEY-PQ-1…`) va salvata fuori dalla
  macchina: senza di lei un backup copiato altrove non si apre. Si legge con
  `yggdrasil backup chiave` (riga di comando, come utente con accesso al file) e dal pannello
  di piattaforma con una conferma esplicita; ogni lettura dal pannello scrive l'audit
  `backup.key.view`. La REST non la espone **[scelta mia]**.
- La pagina mostra un avviso finché un amministratore non conferma di averla salvata
  (flag in `platform_config`, `_id: "backup"`).
- Niente rotazione della chiave in questo pezzo (Fase 11).

### 5.3 Proprietario, cartella e lucchetto
- La cartella `/var/lib/yggdrasil/backups` la crea il servizio al primo uso (0700), non all'avvio, se manca.
  `install.sh` non la crea: sotto `/var/lib/yggdrasil` root non crea né modifica nulla
  (invariante di `install.sh`).
- Tutti i file (backup, chiavi) sono dell'utente `yggdrasil`. I comandi `yggdrasil backup`,
  `yggdrasil backup chiave` e `yggdrasil restore` rifiutano di girare con un utente diverso
  dal proprietario della cartella dei backup e suggeriscono
  `runuser -u yggdrasil -- yggdrasil …` (o `su -s /bin/sh yggdrasil -c …` su Alpine)
  **[scelta mia]**.
- Un lucchetto di file (`backups/.lock`, `flock`) è preso da ogni backup e ripristino, del
  servizio e della riga di comando: due operazioni non si sovrappongono mai, anche fra
  processi diversi. Chi non lo ottiene riceve «backup o ripristino già in corso».

### 5.4 Scrittura atomica
Si scrive in `*.yggbak.part` e si rinomina alla fine; un file `.part` rimasto da un
crash si cancella al successivo backup.

### 5.5 Verifica
Dopo la scrittura il servizio rilegge il file, lo decifra, controlla gli SHA-256 del manifesto
e il conteggio dei documenti. Un backup che non passa la verifica si cancella e conta come
fallito.

## 6. Backup

### 6.1 Impostazioni
Documento `platform_config`, `_id: "backup"`:

| Campo | Predefinito | Limiti |
|---|---|---|
| `pianificato` | **disattivo** (richiesta dell'utente: i backup interni sono opzionali) | |
| `ora` | `02:30` ora locale del server **[scelta mia: prima del giro notturno delle 03:00]** | `HH:MM` |
| `conserva` | 7 backup pianificati | 1-90 |
| `includi_segreterie` | sì | |
| `chiave_salvata` | no | |

**Backup interni disattivati.** Finché `pianificato` è spento e nella cartella non c'è nessun
backup, il servizio non crea la cartella né la chiave, il pianificatore non costruisce il
contesto (rilegge solo le impostazioni a ogni giro), la pagina e la TUI mostrano «Backup
interni disattivati» con il rimando alla scheda «Pianificazione» e nessun avviso sulla chiave,
e `check-security` dà `ok` con la nota «backup interni disattivati». Un «Esegui ora» manuale
resta possibile anche da disattivati: è una scelta esplicita e da quel momento cartella e
chiave esistono **[scelta mia]**. Il ripristino da riga di comando non dipende da questa
impostazione. Il backup di sicurezza prima di un ripristino di tenant si fa sempre, anche da
disattivati (confermato dall'utente).

Solo i backup pianificati ruotano. I manuali e quelli «prima del ripristino» restano finché un
amministratore non li cancella **[scelta mia]**.

### 6.2 Esecuzione
- Un solo backup o ripristino alla volta (lucchetto del §5.3); una seconda richiesta riceve
  «backup o ripristino già in corso» (409 in REST).
- Lettura di ogni collezione in ordine di `_id`, a blocchi; non si blocca la scrittura degli
  amministratori. Su MongoDB senza replica set le collezioni non sono lette nello stesso
  istante: una modifica durante il backup può comparire in una collezione e non in un'altra.
  Limite dichiarato **[scelta mia]**; la configurazione cambia di rado.
- Lo spazio libero si controlla prima: se nella cartella resta meno del doppio della
  dimensione dell'ultimo backup (o meno di 100 MiB se non ce n'è uno), il backup fallisce con
  un messaggio chiaro.
- Esito dell'ultimo backup (ora, durata, dimensione, errore) in `platform_config`
  `_id: "backup"` sotto `ultimo_esito`, letto da pannello, TUI e `check-security`.

### 6.3 Pianificatore
Come `nightly.rs`: un task che dorme fino alla prossima `ora` (con `jiff`, ora locale) e si
sveglia almeno ogni ora per rileggere le impostazioni. Il cambio d'ora va trattato in modo
esplicito, perché le 02:30 non esistono il giorno del passaggio all'ora legale in
Europe/Rome ed esistono due volte il giorno del ritorno: si usa la disambiguazione
`compatible` di `jiff` (ora inesistente → si esegue all'ora corrispondente dopo il salto;
ora doppia → la prima). Un test per ciascuno dei due giorni. Il backup pianificato non riparte
se quello della stessa giornata locale è già riuscito (riavvio del servizio, ora doppia).

## 7. Ripristino

### 7.1 Compatibilità
Per ogni DB del backup, ogni versione di `_schema_migrations` deve essere nota al binario.
Un backup con una migrazione sconosciuta (scritto da una versione più nuova) si rifiuta con
il nome della migrazione. Un backup più vecchio si ripristina e poi si applicano le
migrazioni mancanti, come all'avvio.

### 7.2 Ripristino di un tenant (a caldo)
Da pannello, TUI e REST di piattaforma. Si sceglie un backup dalla cartella e un tenant
presente nel backup.

1. Conferma scrivendo lo slug del tenant (pannello e TUI).
2. Backup automatico di tipo `prima_del_ripristino` dell'intero sistema.
3. Decifratura e verifica completa del file prima di toccare qualsiasi cosa.
4. Le collezioni del backup, con i loro indici, si scrivono in un DB temporaneo
   `tenant_SLUG__ripristino`: errori di lettura, di indice o di inserimento emergono prima di
   toccare il tenant **[scelta mia]**.
5. Si prende il lucchetto della generazione della configurazione (`GENERATE_LOCK`), così
   nessuna rigenerazione gira mentre il tenant è sospeso (una rigenerazione lo toglierebbe
   dalla configurazione di Asterisk), e il tenant passa a `Suspended` (compare-and-set): REST
   403, login «credenziali non valide», pannello aperto rimandato al login, per i pochi secondi
   dello scambio **[scelta mia: niente messaggio dedicato]**. Le chiamate continuano con la
   configurazione di Asterisk in vigore.
6. Per ogni collezione inclusa: `renameCollection` dal DB temporaneo con `dropTarget`
   (permesso al ruolo `readWriteAnyDatabase`, prova del Task 1): ogni collezione si scambia
   in un colpo solo, indici compresi. Il DB temporaneo sparisce quando è vuoto; non si usa mai
   `dropDatabase`, che quel ruolo non ha. Le collezioni escluse (§4.1) restano come sono, dati
   compresi; dopo lo scambio se ne creano gli indici mancanti con `createIndexes`
   (idempotente, mai cancellando la collezione).
7. I file del tenant (audio, e segreterie se nel backup) si estraggono in una cartella
   temporanea accanto alla destinazione e si scambiano con rinomina.
8. Hash dei PIN del tenant svuotati (§7.4), tenant di nuovo `Active`, rilascio del lucchetto
   della generazione; poi migrazioni del tenant, rigenerazione e reload di Asterisk.
9. Le sessioni web del tenant si invalidano (utenti e ruoli possono essere cambiati).
10. Si cancella il DB temporaneo. Audit `backup.restore.tenant` con slug e nome del file.

Se un passo dal 6 al 9 fallisce, si ripristina **da soli** il tenant dal backup «prima del
ripristino» con la stessa procedura, poi si mostra l'errore. Se fallisce anche questo, il
tenant resta `Suspended` e l'errore dice quale file usare a mano. Un tenant che esiste nel
backup ma non nel sistema si crea (documento in `tenants` come `provision_tenant`). Le
chiamate in corso del tenant possono cadere al reload; il pannello lo dice nella conferma.

### 7.3 Ripristino completo (a freddo, riga di comando)
`yggdrasil restore FILE [--chiave FILE_IDENTITÀ] [--config PERCORSO]`, con il servizio
fermo (il comando controlla il socket della TUI e rifiuta se il servizio risponde).

1. Decifratura (identità da `--chiave` o da `/var/lib/yggdrasil/backups/chiavi.age-identity`)
   e verifica completa.
2. Riepilogo (data, versione, tenant, dimensioni) e conferma interattiva; `--si` per gli
   script.
3. Per ogni DB del backup: svuota le collezioni incluse e scrive i documenti. I DB dei tenant
   che non sono nel backup restano ma il loro tenant non è più registrato in `tenants`: il
   comando li elenca in un avviso e non li cancella **[scelta mia: nessuna cancellazione
   irreversibile automatica]**. Delle collezioni escluse (§4.1) si salvano solo gli indici:
   dopo gli scambi il comando li ricrea con `createIndexes` (idempotente), senza cancellare
   la collezione né toccarne i documenti; un indice con lo stesso nome ma definizione diversa
   dà un avviso nel log, non un errore.
4. Estrae i file nelle loro cartelle (proprietario `yggdrasil`).
5. Se l'identità usata non è già nel file delle chiavi, la aggiunge **in cima**: i backup
   successivi si cifrano con la stessa chiave di recupero che l'amministratore ha già salvato,
   e quelli fatti prima con la chiave della macchina nuova restano leggibili **[scelta mia]**.
6. Neutralizza i PIN di segreteria come nel §7.4.

All'avvio successivo il servizio applica le migrazioni e rigenera la configurazione di
Asterisk come sempre. Per `platform_config` `_id: "asterisk"` vale la tabella del §4.1: torna
quello del backup (percorsi e utente ARI) solo se la destinazione non ne ha uno; se ce l'ha
resta il suo, così i percorsi della macchina nuova non si sovrascrivono. La documentazione
dice che la macchina nuova va installata con `install.sh` standard.

### 7.4 PIN delle segreterie
La rigenerazione chiama per prima `import_from_file` (`config_gen.rs`), che confronta il
`voicemail.conf` su disco con gli hash di `voicemail_written_pins` e importa come «cambiati dal
telefono» i PIN diversi. Dopo un ripristino questo riporterebbe i PIN di oggi sopra quelli del
backup. Per questo `voicemail_written_pins` non è nel backup e il ripristino, prima della
prima rigenerazione, svuota gli hash del tenant ripristinato (a caldo e a freddo): la prova
del Task 1 mostra che senza hash l'import non tocca nessun PIN, con o senza file, e gli altri
tenant conservano i PIN cambiati dal telefono **[scelta mia]**. La prova 16n cambia un PIN dopo il backup e controlla che torni quello del backup.

## 8. Interfacce

### 8.1 Riga di comando
- `yggdrasil backup [--config P] [--uscita CARTELLA]`: backup manuale con il servizio acceso o
  spento (legge MongoDB con `MONGODB_URI`, come `check-security`), stampa nome e dimensione.
- `yggdrasil backup chiave [--config P]`: stampa l'identità privata.
- `yggdrasil restore …` (§7.3).
- Uscite: 0 riuscito, 1 errore, 64 uso sbagliato (come `check-security`).

### 8.2 REST di piattaforma (`/platform/backup/…`, autenticazione di piattaforma)
- `GET /platform/backup` → impostazioni, `ultimo_esito`, elenco dei file (nome, tipo, data,
  dimensione, versione, tenant, segreterie sì/no).
- `PUT /platform/backup/impostazioni`.
- `POST /platform/backup/esegui` → 202 con il nome; il backup gira in background.
- `GET /platform/backup/file/{nome}` → download.
- `DELETE /platform/backup/file/{nome}`.
- `POST /platform/backup/file/{nome}/ripristina` con `{"tenant": "slug"}`.
Nomi dei file validati con un'espressione esatta (niente `..`, niente `/`).

### 8.3 Pannello di piattaforma
Pagina «Backup», componenti rust-ui a tutta larghezza come la pagina Sicurezza:
- scheda «Stato»: ultimo esito, prossimo backup, avviso «chiave di recupero non salvata»
  (solo se i backup sono in uso), oppure «Backup interni disattivati» (§6.1),
  pulsanti «Esegui ora» e «Mostra chiave di recupero»;
- scheda «Pianificazione»: i campi del §6.1;
- tabella «Backup»: data, tipo, dimensione, tenant, azioni Scarica / Ripristina un tenant /
  Cancella (dialogo di conferma; per il ripristino scelta del tenant e digitazione dello slug).

Testi, etichette e validazioni condivisi con la TUI nel crate `yggdrasil-ui`
(`src/backup.rs`), come `src/security.rs`.

### 8.4 TUI
Sezione «Backup» della piattaforma: stato, impostazioni, elenco, esegui, ripristina un
tenant, cancella. Niente download e niente chiave di recupero nella TUI **[scelta mia: la
TUI è sulla macchina, c'è `yggdrasil backup chiave`]**.

### 8.5 Audit di piattaforma
`backup.run`, `backup.settings`, `backup.download`, `backup.delete`, `backup.restore.tenant`,
`backup.key.view`. Il ripristino completo, dopo aver scritto i DB, aggiunge
`backup.restore.full` in `platform_audit` (utente `cli`, nome del file), così resta traccia
anche se lo storico dell'audit non è nel backup.

### 8.6 `check-security`
Un controllo nuovo: «backup» — `ok` con la nota «backup interni disattivati» se `pianificato` è
spento e non c'è nessun backup nella cartella (niente avvisi su chiave e cartella); altrimenti
errore se `pianificato` è attivo e l'ultimo backup riuscito è
più vecchio di 48 h; avviso se la chiave di recupero non risulta salvata o se la cartella dei
backup non ha modo 0700.

## 9. Packaging e prove

- La cartella `/var/lib/yggdrasil/backups` la crea il servizio al primo uso (§5.3); è già dentro
  `ReadWritePaths`. Le unit systemd e OpenRC e `install.sh` non cambiano.
- `docs/mongodb.md` e il README del packaging: sezione backup (cosa c'è, cosa no, chiave di
  recupero, `yggdrasil.env` e `config.toml` da salvare a parte, ripristino su macchina nuova).
- Prova end-to-end, sezione **16n** di `packaging/test/in-container-test.sh`, su debian-12 e
  alpine-3.22:
  1. backup manuale da REST; file 0600, cartella 0700, nessuna password SIP leggibile nel file
     (`grep` sulla password di un interno: assente);
  2. modifica di un interno, di una rotta, di un audio e del PIN di una segreteria;
     ripristino del tenant da REST; tornano come prima (PIN compreso); il telefono SIPp si
     registra con la password del backup; gli indici unici del tenant ci sono ancora;
  3. un secondo tenant non cambia;
  4. backup «prima del ripristino» presente;
  5. backup pianificato: ora impostata a un minuto avanti, il file compare;
  6. ripristino completo a freddo: servizio fermo, DB del tenant cancellato (indici
     compresi), `runuser -u yggdrasil -- yggdrasil restore --si`, servizio acceso, interni,
     indici e registrazione SIP di nuovo a posto; da root il comando rifiuta;
  7. file manomesso (un byte cambiato): il ripristino rifiuta senza toccare nulla;
  8. backup con una migrazione inventata nel manifesto: rifiutato con il nome della
     migrazione;
  9. `check-security`: nessun errore dopo il backup; avviso sulla chiave non salvata.
- Privacy: nessun segreto (identità age, password, PIN) nei log del servizio e nell'audit.

## 10. Cosa resta al costruttore
- La struttura dei moduli (sul modello di `security/`: servizio, REST, pagine, TUI).
- La dimensione dei blocchi di lettura e scrittura in MongoDB.
- La forma esatta dei messaggi d'errore, purché in italiano e senza segreti.
- L'eventuale riuso del codice di estrazione `tar` di `yggdrasil-updater`.
