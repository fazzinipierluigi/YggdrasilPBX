# MongoDB per Yggdrasil PBX

Yggdrasil PBX conserva tutti i suoi dati in MongoDB. `install.sh` non installa MongoDB e non
lo configura: riceve un URI, lo scrive in `/etc/yggdrasil/yggdrasil.env` e non contatta il
database. Questa guida dice come preparare MongoDB per `yggdrasil` e cosa è stato provato.
Installazione e servizio: `packaging/README.md`.

I collegamenti alla documentazione ufficiale di MongoDB sono stati verificati il 2026-10-15
con `curl -fsSIL` (risposta 200 dopo gli eventuali redirect).

## Perché `install.sh` non installa MongoDB

Decisione dell'utente del 2026-10-06 (spec `docs/superpowers/specs/2026-10-06-portable-install-design.md`):

- in un'installazione ad alta affidabilità MongoDB sta su un'altra macchina, o su più
  macchine, e chi lo amministra ne sceglie versione, configurazione, backup e
  aggiornamenti: non è compito dello script di installazione del centralino;
- lo script deve funzionare su qualunque distribuzione Linux x86_64 con systemd oppure
  OpenRC, senza usare il gestore di pacchetti del sistema; MongoDB non è disponibile allo
  stesso modo dappertutto (per esempio non esiste un pacchetto ufficiale per Alpine).

Fino al pezzo 3 del packaging lo script installava MongoDB 8.0 dal repository apt di MongoDB,
senza autenticazione, quando non riceveva un URI. Quel comportamento non esiste più: senza
URI `install.sh` esce con codice 2 prima di qualunque modifica e rimanda a questa guida.

## Installazione

Solo dalla documentazione ufficiale di MongoDB:

- sistemi supportati e procedura per ciascuno:
  https://www.mongodb.com/docs/manual/installation/
- in un container Docker:
  https://www.mongodb.com/docs/manual/administration/install-community-docker/
  (l'indirizzo `…/tutorial/install-mongodb-community-with-docker/` porta qui con un redirect).

Requisiti di MongoDB sull'hardware (per esempio le istruzioni AVX richieste dalle versioni
recenti sui processori x86_64) e sistemi supportati sono quelli indicati da MongoDB per la
versione scelta.

## Versione provata

| Dove | Versione | Da dove viene |
|---|---|---|
| Test di installazione (`packaging/install-test.sh`), su tutti i quattordici sistemi della matrice, 28 esecuzioni | MongoDB **8.3.11** (immagine `mongo:8`, `mongo@sha256:d731d77bfd7afd66bd487bdf627b5bf7ce4c3602ec461d635977021db529ebbc`) | riga `MongoDB pronto (db version v8.3.11)` di ogni log della matrice (`mongod --version` nel container); digest da `docker image inspect mongo:8 --format '{{index .RepoDigests 0}}'` |
| Suite di test del progetto (`cargo test --workspace`) | MongoDB **5.0.6** | `const TAG: &str = "5.0.6";` in `testcontainers-modules` 0.15.0 (`src/mongo/mod.rs`; versione da `Cargo.lock`) |

La 8.3.11 è la versione della matrice eseguita in locale il 2026-10-15. Nel workflow di
release le immagini dei sistemi (`packaging/test/systems.txt`) e `mongo:8`
(`packaging/install-test.sh`) sono indicate per tag mobile, non per digest: un job può
trovare un MongoDB 8 diverso dalla 8.3.11. Il log di ogni job stampa la versione usata, nella
riga `MongoDB pronto (db version v…)`.

Driver usato da `yggdrasil`: crate `mongodb` 3.9.1 (`Cargo.lock`), con le funzioni di
default (TLS con rustls, risoluzione DNS per `mongodb+srv`).

La serie 5.0 è usata solo dalla suite e non è più supportata da MongoDB: per un'installazione
si usa una versione supportata. Altre versioni non sono state provate.

## Autenticazione e utente dedicato

L'autenticazione va attivata. Senza, chiunque raggiunga la porta di MongoDB può riscrivere
`download_url` e `public_keys` nel documento `platform_config` e far scaricare ed eseguire
al servizio un Asterisk a sua scelta al riavvio successivo.

Come attivarla (utente amministratore, `security.authorization`):
https://www.mongodb.com/docs/manual/tutorial/configure-scram-client-authentication/

Poi si crea un utente per `yggdrasil`, nel database `admin`, con il ruolo
`readWriteAnyDatabase`. Da `mongosh`, collegati come amministratore:

```javascript
db.getSiblingDB("admin").createUser({
  user: "yggdrasil",
  pwd: passwordPrompt(),
  roles: [{ role: "readWriteAnyDatabase", db: "admin" }]
})
```

È la stessa chiamata `createUser` (utente in `admin`, ruolo `readWriteAnyDatabase` su
`admin`) con cui il test di installazione crea l'utente applicativo su ogni sistema della
matrice, e con quell'utente il servizio completa il wizard, crea il tenant e avvia Asterisk.
`passwordPrompt()` (la password chiesta da `mongosh` invece di scriverla nel comando) non è
usata dal test: lì la password arriva da una variabile d'ambiente. Ruoli predefiniti di
MongoDB: https://www.mongodb.com/docs/manual/reference/built-in-roles/

Perché `readWriteAnyDatabase` e non un ruolo su un solo database: Yggdrasil usa un database
di controllo `yggdrasil_control` più un database `tenant_SLUG` per ogni tenant (ADR-0003 in
`docs/progress/DECISIONS.md`), e i database dei tenant sono creati a runtime, quando si crea
un tenant. Un ruolo limitato a database elencati in anticipo non basterebbe.

Conseguenza: l'utente `yggdrasil` legge e scrive OGNI database dell'istanza. Secondo la
pagina dei ruoli predefiniti (letta il 2026-10-15), `readWriteAnyDatabase` "provides the same
privileges as `readWrite` on all databases except `local` and `config`", più
`listDatabases`; `readWrite` esclude le collezioni di sistema. Quindi anche il database
`admin` è compreso, salvo le sue collezioni `system.*` (utenti e ruoli). Per questo l'istanza (o il replica set) va dedicata
a Yggdrasil: dati di altre applicazioni sulla stessa istanza sarebbero leggibili e
modificabili dal servizio, e da chiunque ne ottenga le credenziali.

## URI

Forma, con un solo server:

```text
mongodb://yggdrasil:PASSWORD@db.esempio.org:27017/?authSource=admin
```

- `authSource=admin`: l'utente è definito nel database `admin`. Senza l'opzione il driver
  autentica sul database del percorso dell'URI (qui nessuno, quindi `admin` lo stesso); con un
  percorso diverso (per esempio `/yggdrasil_control`) l'autenticazione fallirebbe. Indicarla
  sempre evita l'ambiguità.
- Il nome dei database non va indicato: `yggdrasil` usa sempre `yggdrasil_control` e
  `tenant_SLUG`.
- Caratteri speciali in utente e password (`@ : / ? # [ ] %` e simili, spazio compreso) vanno
  scritti con il percent-encoding. Per esempio `p@ss:w/rd` diventa `p%40ss%3Aw%2Frd`. Il
  modo consigliato è in "Passarlo a `install.sh`", sotto: costruisce l'URI direttamente in una
  variabile, senza stamparlo e senza mettere la password negli argomenti di un comando. Il
  test usa una password con `@ : / ? # % & = + $ !` e lo spazio, e il servizio si collega con
  quell'URI su tutti i sistemi della matrice.

Riferimento della forma e delle opzioni:
https://www.mongodb.com/docs/manual/reference/connection-string/ e
https://www.mongodb.com/docs/manual/reference/connection-string-options/

### Passarlo a `install.sh`

L'URI si passa con la variabile d'ambiente `MONGODB_URI`: un argomento come `--mongodb-uri`
è visibile in `ps` a ogni utente della macchina, l'ambiente di un processo no (lo leggono solo
root e lo stesso utente). Da una shell di root, con la password chiesta senza eco (`IFS= read -rs`),
codificata e inserita nell'URI senza mai stamparla né metterla in un argomento:

```bash
unset MONGODB_URI
IFS= read -rs PASSWORD_MONGODB
if ! command -v python3 > /dev/null 2>&1; then
    echo "python3 non trovato: URI non costruito" >&2
elif PASSWORD_CODIFICATA=$(printf '%s' "$PASSWORD_MONGODB" | python3 -I -c 'import sys, urllib.parse; sys.stdout.write(urllib.parse.quote(sys.stdin.read(), safe=""))') &&
    [ -n "$PASSWORD_CODIFICATA" ]; then
    MONGODB_URI="mongodb://yggdrasil:$PASSWORD_CODIFICATA@db.esempio.org:27017/?authSource=admin"
    export MONGODB_URI
else
    echo "password vuota o codifica non riuscita: URI non costruito" >&2
fi
unset PASSWORD_MONGODB PASSWORD_CODIFICATA
if [ -n "${MONGODB_URI:-}" ]; then ./install.sh; fi
unset MONGODB_URI
```

Utente, indirizzo e opzioni dell'URI vanno adattati. `IFS=` conserva gli spazi iniziali e
finali della password (senza, `read` li toglie), `-r` le barre rovesciate. La password passa
a `python3` dallo standard input (`printf` è un comando interno della shell, quindi non
compare in `ps`), e l'URI resta solo nella variabile. Se `python3` manca, se la codifica non
riesce o se la password è vuota, l'URI non viene costruito, `install.sh` non parte e un
messaggio lo dice, senza mostrare la password; in quel caso si scrive a mano la password
codificata. Se la password non ha caratteri speciali basta `IFS= read -rs MONGODB_URI` con
l'URI intero. Con lo script del repository vanno aggiunti gli altri parametri (vedi
`packaging/README.md`).

Provato il 2026-10-15, non dal test di installazione, eseguendo il blocco qui sopra così com'è
con bash (AlmaLinux 9) e con la `sh` di BusyBox (Alpine 3.22): con una password di prova
(`p@ss:abc/w?rd#%&=+$! xyz~._-`, anche con uno spazio iniziale e uno finale) l'URI è identico
a quello che produce la funzione `percent_encode` del test, e senza `IFS=` no (gli spazi
vanno persi); con password vuota, senza `python3` o con un `python3` che fallisce
`install.sh` non parte, il messaggio compare e né la password né la sua forma codificata
vengono stampate; dopo il blocco nessuna delle tre variabili resta impostata. `read -rs`
funziona con entrambe le shell: su un terminale l'input non viene mostrato, senza `-s` sì. Il
test di installazione passa l'URI a `install.sh` dall'ambiente, come qui. Se ci sono sia la variabile sia `--mongodb-uri` vince l'argomento; un valore
vuoto è rifiutato (uscita 2), come un URI con caratteri di controllo.

### Dove finisce

In `/etc/yggdrasil/yggdrasil.env` (`root:yggdrasil`, modo 0640: lo legge solo il servizio),
come riga `MONGODB_URI="…"`, con `\` e `"` preceduti da `\`. `$` e `%` restano letterali.
Systemd lo passa al servizio con `EnvironmentFile=`; su OpenRC lo legge lo script
`/etc/init.d/yggdrasil` (come testo, senza eseguirlo) e lo passa con l'ambiente di
`supervise-daemon`. L'URI non compare nei log di `install.sh` né, con la password, negli
argomenti dei processi (verificato dal test su ogni sistema). `yggdrasil` scrive l'URI nel
proprio log solo se non riesce nemmeno a interpretarlo (URI malformato, oppure un record
`mongodb+srv` non risolto), e allora senza credenziali (`redact_mongo_uri`,
`crates/yggdrasil-server/src/main.rs`).

`install.sh` non modifica un `yggdrasil.env` esistente: rieseguito con un URI diverso, non lo
applica e lo dice con un avviso.

### Cambiarlo dopo l'installazione

1. Modificare la riga `MONGODB_URI="…"` in `/etc/yggdrasil/yggdrasil.env`, da root,
   lasciando proprietario e modo (`root:yggdrasil`, 0640). Dentro le virgolette, `\` e `"`
   vanno preceduti da `\`.
2. Riavviare il servizio:

   ```bash
   systemctl restart yggdrasil      # systemd
   rc-service yggdrasil restart     # OpenRC
   ```

Su OpenRC il file è letto dallo script di init, che accetta solo la forma scritta da
`install.sh`: una variabile per riga, `NOME="valore"` (oppure `NOME=valore` senza
virgolette, preso alla lettera), righe vuote e righe che iniziano con `#`. Nomi ammessi:
maiuscole, cifre e `_`, non una cifra all'inizio; `PATH`, `IFS`, `ENV`, `HOME`, `LC_ALL`,
`GLIBC_TUNABLES`, `GCONV_PATH`, `LOCPATH`, `NLSPATH`, `HOSTALIASES`, `RES_OPTIONS` e i nomi
che iniziano con `LD_`, `RC_`, `SSD_` o `MALLOC_` sono rifiutati. Una riga non valida impedisce
l'avvio, con un messaggio che non stampa il valore. Altre forme che `EnvironmentFile=` di
systemd accetta (virgolette semplici, righe continuate con `\`, commenti in fondo alla riga,
spazi attorno a `=`) possono essere lette in modo diverso su OpenRC: non usarle.

## MongoDB su un'altra macchina

È il caso provato: nel test di installazione MongoDB gira in un container separato,
raggiunto per nome sulla rete Docker, con autenticazione attiva.

- Indirizzo di ascolto: di default `mongod` ascolta solo su `127.0.0.1`. Per accettare
  connessioni da `yggdrasil` va aggiunto l'indirizzo dell'interfaccia giusta in
  `net.bindIp` (opzione `--bind_ip`), mai `0.0.0.0` senza autenticazione e firewall.
  https://www.mongodb.com/docs/manual/core/security-mongodb-configuration/ e
  https://www.mongodb.com/docs/manual/reference/configuration-options/
- Firewall: la porta di MongoDB (27017 di default) va aperta solo verso la macchina di
  Yggdrasil. https://www.mongodb.com/docs/manual/core/security-hardening/
- Lista di controllo di sicurezza di MongoDB:
  https://www.mongodb.com/docs/manual/administration/security-checklist/
- TLS: configurazione del server in
  https://www.mongodb.com/docs/manual/tutorial/configure-ssl/; dal lato di `yggdrasil` si
  attiva con le opzioni dell'URI, per esempio
  `mongodb://yggdrasil:PASSWORD@db.esempio.org:27017/?authSource=admin&tls=true`.
  Letto nel codice del driver (`mongodb` 3.9.1, `src/runtime/tls_rustls.rs`) e NON provato:
  senza `tlsCAFile` il certificato del server è verificato solo contro le autorità di
  certificazione pubbliche incluse nel binario (`webpki-roots`), NON contro l'archivio CA del
  sistema; con una CA privata serve `tlsCAFile=/percorso/ca.pem`, e allora vale solo quella
  CA. Il file deve essere leggibile dall'utente `yggdrasil` (per esempio
  `/etc/yggdrasil/mongodb-ca.pem`, `root:yggdrasil` 0640; con systemd `/home` e `/root` non
  sono visibili al servizio).

## Replica set

Non richiesto: il codice non usa transazioni né change stream (nessuna chiamata a
`start_session`, `start_transaction`, `with_transaction` o `watch` nei crate). Un replica set
si usa indicando i membri e il nome nell'URI, per esempio:

```text
mongodb://yggdrasil:PASSWORD@db1.esempio.org:27017,db2.esempio.org:27017,db3.esempio.org:27017/?authSource=admin&replicaSet=rs0
```

oppure con un record DNS `mongodb+srv://`. https://www.mongodb.com/docs/manual/replication/
Nessuna delle due forme è stata provata.

## Se MongoDB non è raggiungibile

`install.sh` non contatta MongoDB: un URI sbagliato si vede al primo avvio del servizio.
La connessione del driver è pigra: la prima operazione vera (la verifica dello stato di
bootstrap della piattaforma) aspetta MongoDB per circa 30 s, poi `yggdrasil` esce con codice 1
e scrive in `/var/log/yggdrasil/yggdrasil.log` `errore nella verifica dello stato di bootstrap
della piattaforma: …` con il messaggio del driver, senza l'URI. Così si presentano sia un
MongoDB irraggiungibile sia credenziali sbagliate. Solo un URI che il driver non riesce a
interpretare dà subito `errore di connessione MongoDB (URI senza credenziali): …`
(`crates/yggdrasil-server/src/main.rs`, `crates/yggdrasil-db/src/context.rs`). systemd lo riavvia dopo 2 s, all'infinito
(il ciclo di circa 32 s non fa scattare il limite di avvii); su OpenRC `supervise-daemon` fa
lo stesso (`respawn_delay=2`, `respawn_max=0`). Il servizio torna sano da solo quando MongoDB
diventa raggiungibile. Provato a mano con systemd su Debian 12 (pezzo 2 del packaging); su
OpenRC è provato il riavvio illimitato, non il caso di MongoDB irraggiungibile.

## Backup

Yggdrasil ha dei backup interni (Fase 2, pezzo 8), ma sono **opzionali e spenti di default**:
chi ha già un sistema di backup suo, o un DBA, non ne ha bisogno. Vedi «Backup e ripristino»
in `packaging/README.md`.

**Con i backup interni spenti** il backup è a carico di chi amministra MongoDB: `install.sh` e
`yggdrasil` non lo fanno. Vanno salvati `yggdrasil_control` e ogni `tenant_SLUG` (in pratica:
l'intera istanza, dedicata a Yggdrasil). Metodi: https://www.mongodb.com/docs/manual/core/backups/
Oltre a MongoDB vanno salvati i file che MongoDB non contiene: gli audio caricati
(`/var/lib/yggdrasil/asterisk/sounds/`) e i messaggi delle segreterie
(`/var/lib/yggdrasil/asterisk/asterisk-var/spool/voicemail/`).

**Con i backup interni accesi** (pagina «Backup» del pannello di piattaforma, scheda
«Pianificazione») il servizio scrive ogni giorno un file cifrato in
`/var/lib/yggdrasil/backups` con le collezioni di `yggdrasil_control` e dei tenant (indici
compresi), gli audio e, a scelta, le segreterie; escluse sessioni, audit, registro chiamate,
registrazioni e stato delle chiamate. Sono cifrati con una chiave di recupero che va salvata
fuori dalla macchina (`yggdrasil backup chiave`): senza, non si aprono altrove. Il servizio
legge e scrive MongoDB con l'utente dell'applicazione, senza `mongodump`; il ripristino di un
tenant scambia le sue collezioni con `renameCollection` (basta il ruolo `readWriteAnyDatabase`
che questo documento già prescrive; `dropDatabase` non serve). Su un
MongoDB senza replica set le collezioni non sono lette nello stesso istante: una modifica fatta
durante il backup può comparire in una collezione e non in un'altra. Un MongoDB gestito che
negasse `renameCollection` fra database farebbe fallire il ripristino di un tenant prima di
toccarlo.

Il portafoglio credenziali (Fase 5) tiene i valori cifrati in `vault_secrets` di ogni tenant e
la chiave maestra fuori da MongoDB, in `/var/lib/yggdrasil/vault/master.key`. Un `mongodump` o
uno snapshot del solo database **non** contiene la chiave: senza, le credenziali non si
leggono. I backup interni la includono nell'archivio: chi ha l'archivio e la chiave di
recupero ha anche i segreti. Con un backup esterno copia anche quel file (modo 0600).

In ogni caso `/etc/yggdrasil/yggdrasil.env` e `/etc/yggdrasil/config.toml` vanno salvati a
parte, in un luogo protetto: non stanno nei backup interni, e `yggdrasil.env` contiene l'URI
con la password e la chiave di sessione.

## SELinux

Su Fedora e AlmaLinux SELinux può bloccare le connessioni di rete del servizio o
l'esecuzione del binario sotto `/var/lib/yggdrasil`. I container del test non lo applicano:
non è provato. Se il servizio non si collega su un sistema con SELinux attivo,
`getenforce` dice se è in modalità `Enforcing` e `ausearch -m avc` mostra i rifiuti
registrati (vedi `packaging/README.md`).

## Dati dei database degli script

Dal pezzo 6 della Fase 5 gli script possono interrogare database esterni. Nessuna migrazione:
i campi sono facoltativi e i documenti precedenti si leggono ancora.

- `scripts` (database del tenant): campo `databases`, lista di permessi
  `{ name, secret_id, hosts }` (`name` è il nome con cui lo script cita il permesso, `secret_id`
  il segreto `database` del portafoglio, `hosts` da 1 a 10 host presenti nei permessi di
  `network`). Assente se vuota. Un binario precedente legge ancora lo script ma perde il campo
  alla prima scrittura.
- `flow_runs` (database del tenant): campo `script.db`, lista di al più 20 operazioni
  `{ grant, engine, op, verb, sha, sql, params, rows, affected, count, truncated, bytes,
  duration_ms, error, message }`. Mai i valori dei parametri né righe o documenti; `sql` (testo
  o filtro mascherato) e `message` solo con `PersonalData: Lettura`.
- `platform_config` (database di controllo): documento `_id: "script_db_networks"`,
  `{ networks: [ { network, ports, tenants } ] }` con `network` in notazione CIDR tutta interna,
  tutta loopback o tutta link-local, da 1 a 10 `ports`, `tenants` con gli slug o `null` per tutti,
  al più 50 voci. È la lista degli indirizzi locali e privati che la piattaforma apre ai database
  degli script; va nel backup di controllo insieme a `platform_config`.

Il MongoDB del centralino non è mai raggiungibile da uno script, qualunque lista sia salvata: se
il suo URI elenca più host, vanno elencati tutti i membri del replica set.

## Cosa non è stato provato

- Replica set e URI `mongodb+srv://`.
- TLS verso MongoDB (con CA pubblica o con `tlsCAFile`).
- Versioni di MongoDB diverse dalla 8.3.11 (test di installazione) e dalla 5.0.6 (suite).
- MongoDB Atlas.
- MongoDB irraggiungibile o con credenziali sbagliate su OpenRC; credenziali sbagliate su
  systemd.
- Un'istanza MongoDB su una macchina vera (nel test è un container sulla stessa macchina,
  raggiunto attraverso una rete Docker).
