# File personalizzati e firmware dei telefoni (Fase 3, pezzo 3) — spec

Data: 2026-12-05. Catalogo: §1, riga «EndPoint Manager» (`docs/feature-catalog.md`); roadmap
Fase 3, pezzo 3 (scomposizione in `docs/superpowers/specs/2026-12-04-phase3-decomposition.md`,
«Pezzo 3»). Parte dal pezzo 2 unito in `develop` (`2a08606`).

L'utente ha chiesto di procedere in autonomia. Tutte le scelte di questa spec sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`Ruling N: <cosa> — <perché> — <costo se sbagliato>`, perché l'utente possa rivederle. Vale il
principio fissato nel pezzo 4 della Fase 2: ogni comportamento che varia da un'installazione
all'altra è un'opzione, con un valore predefinito sensato.

Le chiavi dei produttori per il firmware vengono dalla documentazione pubblica e dalle prove
dei pezzi 1 e 2 (`docs/progress/tasks/2026-12-04-prova-provisioning.md`,
`docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md`). Quello che la documentazione non
conferma è segnato **[da verificare]** e il Task 1 del piano lo verifica prima di costruire.

Il motore dei template è stato verificato su crates.io il 2026-12-05: `minijinja` 3.1.0
(pubblicato il 2026-11-07, licenza Apache-2.0, MSRV 1.70). Funzioni predefinite: `builtins`,
`debug`, `macros`, `multi_template`, `adjacent_loop_items`, `std_collections`; facoltative fra
le altre `fuel`, `json`, `urlencode`. `Environment::set_fuel(Option<u64>)`,
`set_recursion_limit`, `set_formatter`, `set_undefined_behavior` e `set_loader` esistono con
queste firme. Nessun accesso a file senza un `set_loader`. Il resto (funzioni globali come
`debug()`, comportamento di `include` senza `multi_template`, consumo di memoria) è
**[da verificare]** nel Task 1.

## 1. Perché

I pezzi 1 e 2 generano un file completo per sei produttori, ma solo con le chiavi che
YggdrasilPBX conosce. Un installatore vero vuole di più:
- **chiavi in più** che il prodotto non gestisce: la password dell'interfaccia web del
  telefono, il server NTP dell'ufficio, il codec preferito, il volume, la retroilluminazione, lo
  sfondo. Oggi deve configurarle a mano su ogni telefono, e il provisioning seguente non le
  rimette se il telefono si azzera;
- **il file intero sotto controllo**, per i casi rari che il generatore non copre (un firmware
  vecchio con chiavi diverse);
- **il firmware**: un parco di trenta Yealink con tre versioni diverse dà problemi diversi
  (BLF, TLS, certificati). Il firmware si aggiorna dal sito del produttore, a mano, telefono per
  telefono, oppure da un servizio esterno del produttore con un account.

FreePBX (EndPoint Manager: «basefile edits» e «firmware management») e Kalliope (modelli di
configurazione e firmware per modello) offrono entrambe le cose: è il riferimento del pezzo.

## 2. Obiettivi

1. **File personalizzati** per tenant e per modello di telefono, scritti con un motore di
   template sandboxato:
   - nessun accesso a file, rete o ambiente;
   - limiti di tempo, di memoria e di dimensione dell'uscita;
   - variabili documentate (§8.3);
   - escape automatico secondo il formato del produttore (righe `chiave = valore` o XML).
2. **Due modi** per ogni file personalizzato: **«Aggiunte»** (un frammento aggiunto al file
   generato, nel punto giusto del formato) e **«File intero»** (il template sostituisce il file,
   con il file generato disponibile come variabile).
3. **Anteprima** con le password e il token mascherati, per un telefono di esempio o per un
   telefono vero del tenant; **validazione** al salvataggio (sintassi, variabili, limiti, forma
   del file); **ritorno al predefinito** con una cancellazione.
4. **Libreria dei firmware** della piattaforma: file caricati dall'amministratore di
   piattaforma, salvati nel `data_dir` con SHA-256, versione, produttore e modelli compatibili;
   caricamento in streaming con limite di dimensione.
5. **Versione desiderata** per modello: predefinita dalla piattaforma, con la scelta del tenant
   («come la piattaforma», «non gestire», una versione della libreria).
6. **Firmware serviti** dallo stesso server di provisioning, con lo stesso token, e citati dai
   file generati di ogni produttore che lo supporta.
7. **Stato del firmware** sul telefono: versione attuale letta dallo User-Agent dell'ultimo
   scaricamento, confrontata con quella desiderata.
8. **Gestione completa** da REST, pannello web e TUI (con i limiti della §14), con audit.
9. **Prova end-to-end** (sezione 16q) su debian-12 e alpine-3.22.

## 3. Non obiettivi (questo pezzo)

- **Template di piattaforma** condivisi fra tenant: ogni tenant scrive i suoi. Backlog della
  Fase 11 **[scelta mia]**.
- **File personalizzati per singolo telefono**: il template è per modello; il singolo telefono
  si distingue dentro il template con `phone.mac` o `phone.label`. Backlog della Fase 11
  **[scelta mia]**.
- **Firmware per singolo telefono** (per provare una versione su un telefono prima di tutto il
  parco): si ottiene con un tenant di prova. Backlog della Fase 11 **[scelta mia]**.
- **Scaricamento dei firmware dal sito dei produttori**: il server non va su Internet a cercare
  file; l'amministratore li scarica e li carica.
- **Verifica della firma del firmware**: la fa il telefono. Il server calcola lo SHA-256 e, se
  l'amministratore lo fornisce, lo confronta con quello pubblicato dal produttore.
- **Richieste `Range`** e ripresa di uno scaricamento interrotto, salvo che il Task 1 trovi un
  produttore che le richiede.
- **CA proprie da caricare sui telefoni** (citate nella §9.2 del pezzo 1): restano per il pezzo
  4 (TLS), che le userà per il SIP cifrato.
- **TFTP** per firmware e file: pezzo 5.
- **Caricamento dei firmware dalla TUI** e **modifica del testo dei template dalla TUI**: §14.

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Un template che blocca la piattaforma**: un ciclo infinito, una stringa che raddoppia
  quaranta volte o una ricorsione profonda non devono fermare, rallentare oltre i limiti né
  far uccidere dal kernel il processo `yggdrasil`, che serve tutti i tenant.
- **Un template che legge fuori dal suo contesto**: un file del server, una variabile
  d'ambiente, la rete, i dati di un altro tenant, la password di un interno che non è sul
  telefono.
- **Un segreto nell'anteprima**: la password di una linea o il token nel testo dell'anteprima,
  anche quando il template li stampa in modo indiretto (`lines[0].password|upper`,
  `generated`).
- **Un segreto in un messaggio d'errore**: un errore del motore che cita il valore di una
  variabile (`impossibile convertire 's3cr3t' in numero`) e finisce nei log, nell'audit o nella
  pagina.
- **Un template rotto che spegne i telefoni**: un errore che compare solo per un telefono
  (per esempio con una linea sola) non deve diventare un 500 a ogni risincronizzazione.
- **Un nome ostile che inietta una chiave** attraverso il template: un nome di interno con
  `\naccount.1.password = x` o `" attr="x` dentro `{{ lines[0].display_name }}`.
- **Un firmware servito a chi non ha il token**, o servito a un tenant che non lo usa.
- **Un caricamento che riempie il disco** o tiene in memoria il file intero.
- **Un file di firmware cancellato mentre è in uso**, o una voce della libreria senza file che
  dà un 500.
- **Cento telefoni che scaricano 60 MB insieme** e saturano la banda o i descrittori del
  servizio.
- **I file dei pezzi 1 e 2 che cambiano** per un telefono senza file personalizzato e senza
  firmware: gli snapshot dei pezzi 1 e 2 restano identici byte per byte.
- **Un `PUT /{slug}/provisioning`** che cancella le scelte dei firmware perché il client non
  le conosce (la lezione del pezzo 1).

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-05, branch `develop` a `2a08606`.

- **Dominio del provisioning** (`crates/yggdrasil-telephony/src/provisioning/`).
  - `mod.rs`: `generate(&PhoneProfile)`, `generate_secondary` (solo Poly, il file
    `<mac>-yggdrasil.cfg`), `generate_common(model, &CommonProfile)`, `preview` (password di ogni
    linea a `********` e token a `<token>` nel profilo, prima di generare), `mask_url`,
    `is_valid_file_name` (`^[A-Za-z0-9._-]{1,64}$`, senza `..`).
  - `catalog.rs`: `RequestedFile::{MacFile { candidates, part, mac }, Common { model }}`,
    `parse_file_name`. `snom<modello>-firmware.htm` oggi è `None` (404 senza evento).
  - `model.rs`: `PhoneProfile { mac, model, accounts, sip_host, sip_port, provisioning_url,
    settings, resync_min, keys, expansion_modules }` e `CommonProfile`, con `Debug` a mano.
  - Generatori: `yealink.rs`, `snom.rs` (scrive sempre `update_policy = settings_only`),
    `grandstream.rs` (scrive sempre `P238 = 2`, «salta il controllo del firmware», deviazione 6
    del Task 1 del pezzo 2), `fanvil.rs` (XML `sysConf`), `poly.rs` (master con
    `APP_FILE_PATH=""`), `gigaset.rs`.
  - Collezioni del tenant: `phones`, `provisioning` (documento `settings`),
    `provisioning_unknown`, `phone_key_templates`. Migrazioni del tenant fino alla 14.
  - `quick-xml` 0.41.0 e `insta` 1.49.0 sono solo dipendenze di sviluppo.
- **Server** (`crates/yggdrasil-server/src/provisioning/`).
  - `http.rs`: rotta pubblica unica `GET|HEAD /_prov/{token}/{file}` (una sola `PublicRoute`),
    decisioni in ordine (schema, forma, indice dei token, tenant attivo, impostazioni,
    provisioning configurato, reti del tenant, nome riconosciuto, file comune o con MAC);
    `with_safe_headers` (`no-store`, `nosniff`); limitatore e `prov_scan` solo sulle risposte
    negative.
  - `profile.rs`: `build_profile` unico per rotta pubblica e anteprima (Ruling 3 del piano del
    pezzo 2).
  - `rest.rs`: rotte del tenant sotto il modulo `Phones`, rotta di piattaforma
    `/platform/provisioning` con `authenticate_platform_admin` e `require_client_addr`.
  - `ProvisioningShared` (indice, impostazioni di piattaforma, `Guard`, `refresh_lock`) dentro
    `AppState`, con `#[derive(Default)]`.
- **Caricamenti e scaricamenti esistenti.**
  - Audio dei tenant (`sounds.rs`): `Multipart` con `DefaultBodyLimit` (20 MB, in memoria);
    la pagina (`pages/sounds.rs`) usa `Input` di tipo file di rust-ui e un `XmlHttpRequest` con
    `Progress`.
  - Backup e registrazioni: scaricamento in streaming con `tokio_util::io::ReaderStream`.
  - Spazio libero: `backup/ops.rs::free_space` (con `free_space_override` per i test).
  - Cartella dei backup `/var/lib/yggdrasil/backups`, creata dal servizio. Il servizio può
    scrivere in tutta `/var/lib/yggdrasil` (`ReadWritePaths` di `packaging/yggdrasil.service`).
- **Migrazioni del database di controllo**: `SECURITY_MIGRATIONS` (owner `yggdrasil-security`,
  versione 1), applicata all'avvio in `main.rs` e elencata in `backup/mongo.rs::known_migrations`
  (5 insiemi).
- **Backup**: catalogo in `backup/catalog.rs` (`CONTROL_INCLUDED`, `CONTROL_EXCLUDED`,
  `TENANT_INCLUDED`, `TENANT_EXCLUDED`); una collezione non classificata fa fallire
  `every_collection_is_classified_exactly_once`.
- **`check-security`**: controllo 14 «Provisioning» (`check_provisioning`).
- **Dipendenze presenti**: `sha2` 0.10.9, `tokio-util` 0.7.19 (`io`), `rustix` 1.1.5
  (`process`, `fs`), `tempfile`, `axum` 0.8.9 con `multipart`. `minijinja` non c'è.

## 6. Approcci considerati

### 6.1 Motore dei template

1. **`minijinja`** **[scelta mia]**.
   - Sintassi Jinja2, nota a chi viene da FreePBX, Ansible o Home Assistant.
   - Nessun accesso a file senza un caricatore; `fuel` per limitare il lavoro di un rendering;
     `set_formatter` per l'escape per formato; `UndefinedBehavior::Strict` per gli errori di
     battitura; funzioni disattivabili con le feature di Cargo.
   - Una dipendenza, senza dipendenze obbligatorie in più (`serde` è facoltativo).
2. **`tera`**: simile, ma porta con sé dipendenze pesanti (date, glob, regex, slug) e non ha un
   limite di lavoro.
3. **`handlebars`**: senza logica (niente `if` su confronti), con helper da scrivere per tutto;
   nessun limite di lavoro.
4. **Sostituzione di segnaposto fatta in casa** (`${line1.number}`): nessun ciclo e nessuna
   condizione, quindi niente tasti né linee variabili; sicura ma troppo povera per il «file
   intero».

### 6.2 Che cosa sostituisce il template

1. **Solo il file intero.** Potente ma fragile: chi vuole una chiave in più deve copiare un file
   di 200 righe e perde gli aggiornamenti futuri del generatore.
2. **Solo aggiunte.** Copre il caso comune; non copre il firmware vecchio con chiavi diverse.
3. **Entrambi, scelti per template** **[scelta mia]**: «Aggiunte» predefinito, «File intero»
   per gli esperti, con il file generato nella variabile `generated` (il «File intero» parte da
   `{{ generated }}` e lo modifica).

### 6.3 Dove gira il rendering

1. **Nel processo del servizio**, con `fuel` e un'uscita limitata. Il `fuel` conta le istruzioni,
   non la memoria: `{% set a = a ~ a %}` ripetuto quaranta volte in poche centinaia di byte di
   sorgente costruisce una stringa da centinaia di GB con pochissimo lavoro. Un amministratore di
   tenant farebbe uccidere dal kernel il processo di tutti i tenant.
2. **In un processo figlio** **[scelta mia]**: lo stesso binario, con un sottocomando nascosto
   `yggdrasil render-template`, che si mette da solo un tetto di memoria (`RLIMIT_AS`) e di CPU
   (`RLIMIT_CPU`) prima di leggere l'ingresso; il servizio lo uccide dopo 3 secondi. Un
   template cattivo uccide solo il figlio. Costo: qualche millisecondo per rendering, solo per i
   telefoni con un file personalizzato.
3. **Analisi dell'albero sintattico** per vietare i costrutti pericolosi: richiede l'API
   instabile di `minijinja` (`unstable_machinery`) e resta una lista nera, sempre incompleta.

### 6.4 Indirizzo dei firmware

1. **Una rotta pubblica nuova** (`/_prov/{token}/fw/{file}`): una seconda `PublicRoute` e un
   secondo percorso da tenere allineato a firewall, limitatore e log.
2. **La stessa rotta**, con un nome di file riservato `fw-<id>-<nome>` **[scelta mia]**: `id` sono
   le prime 16 cifre esadecimali dello SHA-256. Il nome passa già la regola dei file
   (`^[A-Za-z0-9._-]{1,64}$`). Grandstream, che aggiunge al percorso un nome fisso suo
   (`grp2600fw.bin`), riceve `fw-<id>-` come prefisso (`P232`): chiede
   `fw-<id>-grp2600fw.bin`, e il server ignora tutto quello che segue l'`id`.

## 7. Modello dati

### 7.1 Collezione `phone_file_templates` (DB del tenant)

| Campo | Tipo | Regole |
|---|---|---|
| `_id` | `"<vendor>/<modello>"` | modello del catalogo (fisso o base DECT) |
| `mode` | `extra` \| `replace` | `extra` = «Aggiunte», `replace` = «File intero» |
| `source` | stringa | UTF-8 senza `\0`, al massimo 64 KiB |
| `updated_at` | data | |
| `updated_by` | id dell'utente | |
| `last_error` | `{at, mac, message}` facoltativo | ultimo errore di rendering su un telefono vero (§8.7); il messaggio è già ripulito dai segreti |

- Un documento per modello; assente: il file è quello generato.
- Il template vale per il file con MAC che porta le password: `<mac>.cfg` (Yealink, Fanvil),
  `<mac>.xml` (Snom, Gigaset), `cfg<mac>.xml` (Grandstream), `<mac>-yggdrasil.cfg` (Poly). I file
  comuni, il master Poly e il file di stato del firmware Snom non sono personalizzabili
  **[scelta mia]**.
- Per Snom il nome `snom<modello>-<MAC>.htm` serve lo stesso contenuto di `<mac>.xml`, quindi
  anche il file personalizzato.

### 7.2 Collezione `provisioning` (DB del tenant): documento nuovo `_id: "firmware"`

```json
{ "_id": "firmware", "choices": { "yealink/T54W": { "type": "version", "version": "96.86.0.70" },
                                  "snom/D785":   { "type": "off" } } }
```

- Una chiave per modello del catalogo; chiave assente: «come la piattaforma».
- `{"type": "off"}`: il tenant non gestisce il firmware di quel modello, anche se la
  piattaforma ha un predefinito.
- Un documento separato da `settings` **[scelta mia]**: `PUT /{slug}/provisioning` riscrive
  `settings` e non può toccare le scelte dei firmware, nemmeno con un client vecchio.

### 7.3 Collezione `firmware` (DB di controllo)

| Campo | Tipo | Regole |
|---|---|---|
| `_id` | SHA-256 | 64 cifre esadecimali minuscole |
| `short_id` | stringa | prime 16 cifre dello SHA-256; indice unico |
| `vendor` | `Vendor` | |
| `models` | elenco di modelli | almeno uno, tutti del catalogo e del produttore, senza ripetizioni |
| `version` | stringa | `^[0-9A-Za-z._-]{1,40}$` |
| `file_name` | stringa | nome originale ripulito: i caratteri fuori da `[A-Za-z0-9._-]` diventano `_`, al massimo 44 caratteri (così `fw-<id>-<nome>` sta nei 64 del pezzo 1) |
| `size` | intero | byte |
| `uploaded_at`, `uploaded_by` | data, id dell'amministratore | |
| `note` | stringa facoltativa | al massimo 200 caratteri, senza caratteri di controllo |

- **Unicità.** Due voci non possono avere lo stesso produttore, un modello in comune e la stessa
  versione: la versione desiderata di un modello indica sempre una sola voce.
- **File.** `<firmware_dir>/<sha256>.bin`, permessi `0600`, cartella `0700`; `firmware_dir` è
  `/var/lib/yggdrasil/firmware`, creata dal servizio al primo caricamento.
- **Stesso file due volte**: lo SHA-256 è la chiave; il secondo caricamento riceve 409 «Questo
  file è già nella libreria (versione …)».

### 7.4 `platform_config`, documento nuovo `_id: "firmware"` (DB di controllo)

```json
{ "_id": "firmware", "defaults": { "yealink/T54W": "96.86.0.70", "grandstream/GRP2614": "1.0.13.21" } }
```

Versione predefinita per modello. Il riferimento è per **versione**, non per SHA-256
**[scelta mia]**: dopo un ripristino senza i file, ricaricare la stessa versione rimette tutto
a posto.

### 7.5 Firmware effettivo

Per un tenant e un modello `M`:
1. scelta del tenant `off` → nessun firmware;
2. scelta del tenant `version v` → la voce con il produttore di `M`, `M` fra i `models` e
   versione `v`;
3. nessuna scelta → il predefinito di piattaforma per `M`, se c'è, con la stessa ricerca;
4. altrimenti nessun firmware.

Se la versione scelta non è nella libreria (cancellata prima del controllo dei riferimenti,
oppure dopo un ripristino), il firmware effettivo è «nessuno» e il dettaglio mostra l'avviso
`firmware_mancante`. Mai un 500.

### 7.6 Backup e migrazioni

- **Backup.**
  - `phone_file_templates` fra le collezioni incluse del tenant.
  - `firmware` fra le collezioni escluse del controllo; i file della cartella dei firmware non
    entrano nel backup **[scelta mia]**: sono file pubblici dei produttori, grandi, che si
    riscaricano. Il documento `firmware` di `platform_config` e quello di `provisioning` del
    tenant si salvano (sono nelle collezioni già incluse).
  - La documentazione del backup avvisa che dopo un ripristino completo i firmware vanno
    ricaricati; fino ad allora i telefoni non ricevono firmware (avviso `firmware_mancante`).
- **Migrazione del tenant 15** «file personalizzati e scelte dei firmware: nessun indice (down:
  cancella `phone_file_templates` e il documento `firmware` di `provisioning`)».
- **Migrazioni del controllo**, insieme nuovo `FIRMWARE_MIGRATIONS` (owner `yggdrasil-firmware`)
  versione 1: indice unico su `short_id`, indice su `vendor`; down: cancella la collezione
  `firmware` e il documento `firmware` di `platform_config` (i file restano sul disco, la
  documentazione lo dice). Applicato all'avvio dopo `SECURITY_MIGRATIONS` e aggiunto a
  `known_migrations`.

## 8. File personalizzati

### 8.1 Motore

- `minijinja` 3.1.0 senza le funzioni predefinite, con `builtins`, `fuel`,
  `adjacent_loop_items`, `std_collections` e `serde` (quest'ultima aggiunta dal Task 1, V1:
  il contesto arriva in JSON e si converte con `Value::from(Serde(..))`) **[scelta mia]**:
  - niente `debug` (gli errori non devono citare il contesto) e niente `multi_template`
    (`include`, `import`, `extends`); niente `macros` (ricorsione); niente `json`, `urlencode`;
  - nessun caricatore (`set_loader` mai chiamato): un `{% include %}` è un errore;
  - `UndefinedBehavior::Strict`: una variabile scritta male è un errore alla validazione;
  - `set_recursion_limit(16)`;
  - `fuel` 150 000 (tarato nel Task 1, V2: un template realistico di 298 righe con un ciclo sui
    209 tasti di un T57W con tre moduli ne usa 12 402, l'8,3%; con 100 000 sarebbe il 12,4%);
    `fuel` esaurito → «Il template ha superato i limiti di tempo o di memoria»;
  - la globale `debug()` delle `builtins` (stampa tutto lo stato, password comprese: Task 1)
    tolta con `remove_global("debug")`; restano `range`, `dict`, `namespace`, che non leggono
    lo stato.
- **Uscita** scritta con `render_captured_to` in un `Write` che si ferma oltre 1 MiB (il motore
  si ferma con `WriteFailure`: errore «file troppo grande»).
- **Validazione**: un filtro sconosciuto si scopre solo al rendering, quindi la validazione
  rende sempre con il profilo d'esempio, non si limita a compilare.
- **Sorgente** al massimo 64 KiB.
- **Formati.** `Cfg` (Yealink) e `Xml` (Snom, Grandstream, Fanvil, Poly, Gigaset), dal
  produttore del modello.

### 8.2 Processo figlio

- Sottocomando nascosto `yggdrasil render-template` dello stesso binario **[scelta mia]**:
  1. `setrlimit(RLIMIT_AS, VmSize + 128 MiB)` (`VmSize` letto da `/proc/self/status`
     all'ingresso del sottocomando; 256 MiB se `/proc` non si legge) e `setrlimit(RLIMIT_CPU,
     2 s)` (morbido e duro uguali) su sé stesso, con `rustix`, prima di leggere l'ingresso
     (tarati nel Task 1, V3: il binario di release usa ~134 MiB di spazio virtuale solo per
     partire). `main` è un `fn main` sincrono che riconosce `render-template` prima di
     costruire il runtime di tokio;
  2. legge da stdin un JSON `{format, mode, source, vars, generated}` (al massimo 4 MiB);
  3. scrive su stdout un JSON `{ok: text}` oppure `{error: {line, message}}`;
  4. non avvia tokio, non apre MongoDB, non legge la configurazione.
- Il servizio lo lancia con `env_clear()`, cartella `/`, stdin e stdout a pipe, stderr a
  `/dev/null`, e lo uccide dopo 3 secondi (`kill_on_drop`). Al massimo 4 rendering insieme
  (semaforo): gli altri aspettano fino a 3 secondi, poi errore «troppi rendering in corso».
- Uscita anomala, segnale (memoria o CPU) o tempo scaduto → errore «Il template ha superato i
  limiti di tempo o di memoria».
- Nei test di integrazione il binario è `env!("CARGO_BIN_EXE_yggdrasil")`; nei test del dominio
  il rendering si chiama in processo (stessa funzione pura).

### 8.3 Variabili

Tutte in sola lettura; i nomi sono parte dell'interfaccia e la documentazione (README e
pannello) li elenca così:

| Variabile | Contenuto |
|---|---|
| `phone.mac` | MAC in 12 cifre minuscole (`805ec0aa1601`) |
| `phone.mac_colon` | MAC con i due punti, minuscolo |
| `phone.vendor`, `phone.model`, `phone.family` | dal catalogo |
| `phone.label` | etichetta del telefono, o stringa vuota |
| `phone.expansion_modules` | moduli di espansione montati |
| `lines` | elenco ordinato per linea: `line`, `number`, `display_name`, `username`, `password`, `transport` (`udp`, `tcp`) |
| `sip.host`, `sip.port` | registrar dei telefoni |
| `provisioning.url` | URL di provisioning del tenant, con il token |
| `provisioning.resync_min` | minuti fra due risincronizzazioni |
| `settings.language`, `settings.timezone`, `settings.time_format`, `settings.ringtone` | impostazioni effettive (§7.6 del pezzo 2); `time_format` può essere `none` |
| `keys` | tasti risolti: `module`, `index`, `action` (`line`, `blf`, `speed_dial`), `value` (numero o linea), `label`; elenco vuoto senza tasti gestiti |
| `firmware` | `none`, oppure `version`, `url`, `sha256`, `file_name` |
| `tenant.slug`, `tenant.name` | |
| `generated` | il file generato da YggdrasilPBX, come testo; non passa dall'escape |

- Nessuna variabile con l'ora corrente: lo stesso telefono riceve lo stesso file, e le
  anteprime sono stabili **[scelta mia]**.
- Nessun dato di altri telefoni o interni oltre a quelli del telefono (le linee) e ai numeri
  dei tasti (che sono già nel file generato).

### 8.4 Escape per formato

- Ogni `{{ … }}` passa dal formatter, salvo i valori segnati come sicuri (`generated` e il
  filtro `safe`): sono **gli unici** modi di saltare l'escape. L'escape automatico del motore è
  quello del formato (`AutoEscape::Custom`), quindi `|e`/`|escape`, `{% filter e %}`, `replace`,
  `join` e `format` con operandi sicuri escapano per il formato, non in HTML (revisione del
  Task 3). I blocchi `{% autoescape %}` sono rifiutati alla validazione.
- `Cfg`: via `\r`, `\n` e i caratteri di controllo, **senza limite di lunghezza**
  (`firmware.url` e `provisioning.url` passano interi; Ruling della revisione del Task 3).
- `Xml`: via i caratteri di controllo, poi `xml_escape` (`&`, `<`, `>`, `"`, `'`).
- `none` diventa una stringa vuota; i numeri e i booleani come testo (`true`/`false`).
- Chi scrive `|safe` sceglie di non avere l'escape: il template è suo e il tenant è suo
  **[scelta mia]**; la documentazione lo dice.

### 8.5 Modi

- **«Aggiunte» (`extra`)**: il template produce un frammento inserito nel file generato:
  - Yealink: in fondo al file (nei `.cfg` vince l'ultima riga di una chiave);
  - Snom: prima di `</phone-settings>`;
  - Grandstream: prima di `</config>`;
  - Fanvil: prima di `</sysConf>`;
  - Poly (`<mac>-yggdrasil.cfg`): prima di `</polycomConfig>`;
  - Gigaset: prima di `</nvm>`.
  Il punto si cerca come ultima occorrenza del tag di chiusura; il Task 1 conferma che un
  elemento ripetuto più avanti vince sul precedente per Snom, Grandstream, Fanvil, Poly e
  Gigaset **[da verificare]**; dove non è così, la documentazione dice di usare il «File
  intero».
- **«File intero» (`replace`)**: l'uscita del template è il file.

### 8.6 Validazione al salvataggio

1. Sorgente: lunghezza, UTF-8, nessun `\0`.
2. Compilazione (errori con il numero di riga).
3. Rendering nel processo figlio con un **profilo di esempio** del modello: due linee (o una, se
   il modello ne ha una), un tasto per azione se il modello ha tasti, un firmware d'esempio,
   le impostazioni del tenant; password `campione-1`, `campione-2`.
4. Forma dell'uscita:
   - `Cfg`, «Aggiunte»: ogni riga non vuota è un commento (`#…`) o `chiave = valore` con
     `chiave` in `^[A-Za-z0-9_.\[\]-]+$`;
   - `Cfg`, «File intero»: in più la prima riga è `#!version:1.0.0.1`;
   - `Xml`, «Aggiunte»: il frammento, chiuso in un elemento fittizio, è XML ben formato
     (`quick-xml`, che passa fra le dipendenze normali di `yggdrasil-telephony`);
   - `Xml`, «File intero»: XML ben formato con l'elemento radice del produttore (`settings`,
     `gs_provision`, `sysConf`, `polycomConfig`, `provisioning`).
5. Rendering con i **telefoni veri** del tenant di quel modello (al massimo 50): un fallimento
   non blocca il salvataggio ma torna come avviso «Il template non funziona per il telefono
   80:5e:c0:aa:16:01: …». È il caso di un template che usa `lines[1]` con telefoni a una
   linea **[scelta mia]**.

Errori: 422 con `{"errors": [{"line": 3, "message": "…"}]}`, messaggi in italiano dove il
motore lo permette (il testo del motore resta, tradotto il contesto: «Riga 3: …»).

### 8.7 Rendering sul telefono e ripiego

- `build_profile` (server) costruisce il profilo; la rotta pubblica genera il file come oggi;
  se il tenant ha un template per il modello, lo applica (processo figlio) e controlla la forma
  dell'uscita come al salvataggio.
- **Ripiego** **[scelta mia]**: se il rendering o il controllo falliscono, il telefono riceve il
  file generato (200), il log scrive un `warn` con tenant, modello e MAC (mai sorgente né
  valori) e il template salva `last_error` (al massimo una scrittura al minuto per template,
  salvo che cambi il messaggio). Il dettaglio del telefono mostra l'avviso
  `file_personalizzato_non_valido`.
- **Ripulitura dei messaggi**: prima di salvarli, mostrarli o scriverli nel log, ogni password
  delle linee del profilo e il token diventano `********` nel testo del messaggio.

### 8.8 Anteprima

- Il profilo si maschera **prima** del rendering, come nel pezzo 2: password `********`, token
  `<token>`. Il template vede solo i valori mascherati, quindi nessuna trasformazione
  (`|upper`, `|reverse`, `generated`) può rivelare il segreto.
- `GET /{slug}/phones/{mac}/preview` mostra il file con il template applicato; l'anteprima di
  un template non salvato si chiede con `POST …/preview` (§11.1) per il profilo di esempio o per
  un telefono scelto.

### 8.9 Ritorno al predefinito

`DELETE` del template: dalla richiesta successiva il telefono riceve il file generato, identico
a quello di prima del template (la 16q lo prova con lo SHA-256 del file).

## 9. Firmware

### 9.1 Caricamento

- `POST /platform/firmware` con il corpo grezzo (`application/octet-stream`) e i dati nella
  query: `vendor`, `version`, `models` (separati da virgola), `file_name`, `sha256`
  (facoltativo), `note` (facoltativo) **[scelta mia]**.
- Prima di leggere il corpo: validazione dei parametri (422), `Content-Length` oltre il
  limite (413), libreria piena (409), spazio libero (507).
- **Limiti.**
  - 512 MiB per file (`MAX_FIRMWARE_BYTES`);
  - 8 GiB per tutta la libreria (somma di `size`);
  - spazio libero dopo il caricamento almeno 1 GiB (`free_space` del backup, reso comune);
  - un caricamento alla volta (409 «Un caricamento è già in corso»).
  I valori sono costanti in `ProvisioningShared`, sostituibili nei test.
- **Streaming.** Il corpo si scrive in `<firmware_dir>/.upload-<casuale>.part` (`0600`) a
  pezzi, calcolando lo SHA-256 e contando i byte; oltre il limite il caricamento si interrompe
  con 413 e il file parziale si cancella; una connessione chiusa cancella il parziale. Il
  `DefaultBodyLimit` è disattivato solo su questa rotta.
- **Fine.** SHA-256 diverso da quello dichiarato → 422 «Lo SHA-256 non corrisponde»; file già
  presente → 409; collisione di `short_id` con un file diverso → 409 (praticamente
  impossibile, ma controllata); versione già presente per un modello → 422. Altrimenti `fsync`,
  `rename` in `<sha256>.bin`, inserimento del documento (se fallisce, il file si cancella).
  Risposta 201 con la voce.
- **All'avvio** i `.part` rimasti si cancellano.
- Dietro un reverse proxy serve un limite del corpo adeguato (`client_max_body_size 600m` per
  nginx): la documentazione lo dice.

### 9.2 Modifica e cancellazione

- `PUT /platform/firmware/{short_id}`: `models` e `note`. Togliere un modello che un predefinito
  o un tenant usa con quella versione → 409 con i riferimenti.
- `DELETE /platform/firmware/{short_id}`: 409 se un predefinito di piattaforma o la scelta di un
  tenant usa la versione per uno dei modelli («Usato da: piattaforma yealink/T54W; tenant acme
  (yealink/T54W)»). Altrimenti cancella documento e file, 204.
- I riferimenti si cercano nel documento `firmware` di `platform_config` e nel documento
  `firmware` di `provisioning` di ogni tenant registrato **[scelta mia]**.

### 9.3 Scaricamento dai telefoni

- Nome riconosciuto da `parse_file_name`: `fw-<16 cifre esadecimali minuscole>-<resto>` →
  `RequestedFile::Firmware { short_id }`; `snom<modello>-firmware.htm` →
  `RequestedFile::FirmwareStatus { model }` (Snom, §9.4).
- **Decisioni**: i passi 1-7 della rotta pubblica restano identici (schema, token, tenant,
  provisioning configurato, reti del tenant). Poi:
  - voce assente, oppure non effettiva per nessun modello del tenant → 404 **senza evento**
    (come un nome non riconosciuto con il token giusto) **[scelta mia]**;
  - file assente dal disco → 404 e un `error` nel log (la voce è rotta, §16);
  - più di 16 scaricamenti di firmware in corso nel processo → 503 con `Retry-After: 120`, senza
    evento e senza contare nel limitatore **[scelta mia]**;
  - altrimenti 200, `Content-Type: application/octet-stream`, `Content-Length`,
    `ETag: "<sha256>"`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, corpo in
    streaming (`ReaderStream`), con il permesso del semaforo tenuto fino alla fine del corpo.
  - `HEAD`: le stesse intestazioni, senza aprire il corpo né prendere il permesso.
- Il limitatore e `prov_scan` contano solo le risposte negative, come oggi.
- Nel log: `info` «firmware <produttore> <versione> scaricato da <IP>» (mai il token). Nessuna
  scrittura su MongoDB: il nome del firmware non porta il MAC.

### 9.4 Firmware nei file generati

`PhoneProfile` riceve `firmware: Option<FirmwareRef>` e `CommonProfile`
`firmware: Vec<ModelFirmware>` (il modello del file comune; per il master Poly comune tutti i
modelli Poly). Con `None` o vuoto i file restano identici byte per byte a quelli dei pezzi 1 e
2. `FirmwareRef { short_id, sha256, version, file_name, url }` con
`url = <public_url>/_prov/<token>/fw-<short_id>-<file_name>`.

Chiavi per produttore (tutte **[da verificare]** nel Task 1):

| Produttore | File | Con firmware |
|---|---|---|
| Yealink | `<mac>.cfg` | `static.firmware.url = <url>` |
| Snom | `<mac>.xml` | `update_policy` = `auto_update` al posto di `settings_only`; `firmware_status` = `<base>/snom<modello>-firmware.htm` |
| Snom | `snom<modello>-firmware.htm` | `<firmware-settings><firmware perm="">URL</firmware></firmware-settings>`; 404 senza firmware effettivo |
| Grandstream | `cfg<mac>.xml` e `cfg<modello>.xml` | `P192` = percorso `host/_prov/<token>`, `P232` = `fw-<short_id>-`, `P233` vuoto, `P238` = 1 («controlla quando cambia il prefisso») al posto di 2; protocollo del firmware `P6767` = 2 con `public_url` `https`, 1 con `http` (`P212` resta il protocollo della configurazione, Task 1 V5). Il telefono chiede `fw-<short_id>-<nome fisso del modello>`: la rotta riconosce il firmware dal solo `short_id` |
| Fanvil | `<mac>.cfg` (XML `sysConf`) | nessuna chiave documentata nel formato `sysConf`: ripiego del Ruling 30, file identico (Task 1, V6) |
| Poly | `<mac>.cfg` (master del telefono) | `APP_FILE_PATH="fw-<short_id>-<file_name>"`, relativo al percorso di provisioning (così il master non porta il token) |
| Poly | `000000000000.cfg` (master comune) | `APP_FILE_PATH_<modello>` per ogni modello Poly con firmware effettivo |
| Gigaset | `<MAC>.xml` | blocco `<firmware><file version="<versione>" url="<url>"/></firmware>` subito dopo `<provisioning …>` e prima di `<nvm>` (**[ASSUNZIONE]** dal template wazo Nx70, Task 1 V6) |

- Ripiego dichiarato: un produttore per cui il Task 1 non trova un meccanismo documentato
  (**Fanvil**, Task 1 V6) non riceve firmware dal provisioning; la pagina del tenant lo dice
  («Fanvil: aggiornamento dalla pagina web del telefono»), e la libreria rifiuta i firmware di
  quel produttore con 422.
- Yealink potrebbe confrontare il nome del file con la versione installata per decidere se
  scaricare **[da verificare]**: il nome originale resta dopo `fw-<id>-` apposta. Se il Task 1
  trova che Yealink scarica il file a ogni risincronizzazione, il generatore scrive anche
  l'eventuale chiave di confronto documentata, oppure la documentazione lo dichiara come limite.

### 9.5 Stato sul telefono

- `firmware_from_user_agent(vendor, ua) -> Option<String>`: versione dallo User-Agent
  dell'ultimo scaricamento (`Yealink SIP-T54W 96.86.0.70 …`, `snomD785/10.1.…`,
  `Grandstream GRP2614 1.0.13.21`, …), formati raccolti nel Task 1.
- Dettaglio del telefono: `firmware: {desired, source (platform|tenant|off|none), current,
  status (aggiornato|da_aggiornare|sconosciuto)}`, più l'avviso `firmware_mancante`.
- È un'informazione, non una prova: lo User-Agent lo sceglie il client.

## 10. Sicurezza

Valgono tutte le regole dei pezzi 1 e 2 (token, MAC in inventario, solo HTTPS, `prov_scan`,
limite di frequenza, segreti mai nei log, `Debug` a mano). In più:

- **Sandbox del template**: nessun caricatore, nessun `debug`, nessuna variabile d'ambiente,
  nessuna funzione che legge l'ora o lo stato; `fuel`, ricorsione 16, uscita 1 MiB, sorgente
  64 KiB; processo figlio con `RLIMIT_AS` e `RLIMIT_CPU`, ambiente vuoto, ucciso dopo 3 s.
  Test avversari (§17, Review Focus del piano): ciclo infinito, raddoppio di una stringa,
  `range` enorme, `include`, `import`, `extends`, `debug()`, `self`, `namespace`, ricorsione,
  variabili d'ambiente (`{{ env }}`, `{{ HOME }}`), lettura di file.
- **Anteprima mascherata prima del rendering** (§8.8) e messaggi d'errore ripuliti (§8.7).
- **Sorgente dei template**: può contenere segreti scritti a mano (la password di
  amministrazione del telefono). Si legge solo con `Phones: Scrittura`, non va nei log né
  nell'audit, ed è nel backup cifrato come le password SIP **[scelta mia]**.
- **Nessuna scalata di privilegi**: chi ha `Phones: Scrittura` vede già l'URL con il token e può
  scaricare i file veri (pezzo 1, §11). Scrivere `{{ lines[0].password }}` in un template non
  gli dà niente che non abbia.
- **Firmware**: solo con il token del tenant e solo se effettivo per il tenant; caricamento solo
  dall'amministratore di piattaforma, con il `ClientAddr` per l'audit; cartella `0700` e file
  `0600`; nomi sul disco dallo SHA-256, mai dal nome caricato.
- **Nessuna rotta pubblica nuova**: firmware e stato Snom passano da `/_prov/{token}/{file}`;
  l'insieme delle `PublicRoute` resta di due voci.
- **`Debug` a mano** su `FirmwareRef` (porta l'URL con il token: `mask_url`), sui tipi che
  portano il profilo verso il figlio (`RenderRequest`) e su `FileTemplate` (la sorgente non
  compare: solo la lunghezza).

## 11. REST

### 11.1 Tenant

Tutte le rotte richiedono la sessione del tenant e dichiarano il permesso del modulo `Phones`.

| Metodo e percorso | Permesso | Note |
|---|---|---|
| `GET /{slug}/phone-files` | `Lettura` | `[{vendor, model, mode, updated_at, error: bool, phones}]`, senza sorgente |
| `GET /{slug}/phone-files/{vendor}/{model}` | `Scrittura` | `{mode, source, updated_at, last_error}`; 404 senza template |
| `PUT /{slug}/phone-files/{vendor}/{model}` | `Scrittura` | `{mode, source}`; 200 `{template, warnings}`; 422 `{errors: [{line, message}]}` |
| `DELETE /{slug}/phone-files/{vendor}/{model}` | `Scrittura` | 204; ritorno al file generato |
| `POST /{slug}/phone-files/{vendor}/{model}/preview` | `Scrittura` | `{mode, source, mac?}` → `{text, errors, warnings}`; senza `mac` il profilo di esempio |
| `GET /{slug}/phones/{mac}/preview` | `Lettura` | come oggi, con il template applicato |
| `GET /{slug}/phones/{mac}` | `Lettura` | in più `file_template` (`none`, `extra`, `replace`), `firmware` (§9.5), avvisi `file_personalizzato_non_valido` e `firmware_mancante` |
| `GET /{slug}/firmware` | `Lettura` | per ogni modello con firmware nella libreria o con una scelta del tenant: `{vendor, model, platform_default, choice, effective, available: [versioni], phones, outdated}` |
| `PUT /{slug}/firmware/{vendor}/{model}` | `Scrittura` | `{"type": "platform"}` (toglie la scelta), `{"type": "off"}`, `{"type": "version", "version": "…"}`; 422 per una versione assente o un produttore senza firmware |

### 11.2 Piattaforma

Sessione di piattaforma (`authenticate_platform_admin`) e `require_client_addr`, come
`/platform/provisioning`.

| Metodo e percorso | Note |
|---|---|
| `GET /platform/firmware` | libreria: `[{short_id, sha256, vendor, models, version, file_name, size, uploaded_at, note, file_present, used_by}]`, più `total_size` e `quota` |
| `POST /platform/firmware?vendor=…&version=…&models=…&file_name=…[&sha256=…][&note=…]` | caricamento in streaming (§9.1); 201 |
| `PUT /platform/firmware/{short_id}` | `{models, note}` |
| `DELETE /platform/firmware/{short_id}` | 204 o 409 con i riferimenti |
| `GET /platform/firmware/defaults` | `{defaults: {"<vendor>/<modello>": versione}}` |
| `PUT /platform/firmware/defaults/{vendor}/{model}` | `{version: "…" \| null}`; 422 se la versione non c'è per quel modello |

## 12. ACL

Nessun modulo nuovo: file personalizzati e scelte dei firmware stanno nel modulo `Phones`
**[scelta mia]**. `Lettura` vede l'elenco dei template (senza sorgente), il firmware effettivo e
le anteprime dei telefoni; `Scrittura` legge e scrive la sorgente, fa le anteprime dei template
e sceglie i firmware. La libreria dei firmware è solo della piattaforma. Il seed resta alla
versione 7.

## 13. Web (solo componenti rust-ui, a tutta larghezza)

- **Pagina «Telefoni»**, scheda nuova **«File personalizzati»** (solo con `Scrittura` il
  pulsante «Modifica»): Data Grid dei modelli in uso nel tenant o con un template, con modo,
  data, numero di telefoni e un Badge «Errore» se c'è `last_error`.
- **Editor** (`/{slug}/admin/phones/files/{vendor}/{model}`):
  - Radio Group del modo («Aggiunte», «File intero»), con la spiegazione del punto
    d'inserimento per quel produttore;
  - Textarea a spaziatura fissa per la sorgente; il pulsante «Parti dal file generato» mette
    `{{ generated }}` in «File intero»;
  - Collapsible «Variabili» con la tabella della §8.3 (testi condivisi);
  - Select «Anteprima per» (telefono di esempio o un telefono del modello), pulsante
    «Anteprima» e blocco di codice con il testo mascherato;
  - errori sotto la Textarea con la riga; avvisi per i telefoni in un Alert;
  - «Salva»; «Ripristina il predefinito» con un AlertDialog; toast Sonner per gli esiti;
  - l'ultimo errore su un telefono vero in un Alert con data e MAC.
- **Pagina «Telefoni»**, scheda nuova **«Firmware»**: Data Grid per modello con predefinito
  della piattaforma, Select della scelta («Come la piattaforma», «Non gestire», le versioni),
  firmware effettivo, telefoni e telefoni da aggiornare; un Alert per i produttori senza
  firmware dal provisioning.
- **Pagina del telefono**: riga «Firmware» (attuale, desiderato, Badge di stato), Badge «File
  personalizzato» e gli avvisi nuovi.
- **Pagina di piattaforma «Firmware»** (`/platform/admin/firmware`):
  - caricamento: Select del produttore, Checkbox dei modelli del produttore, Input della
    versione, Input di tipo file, Input dello SHA-256 facoltativo, Input della nota, Progress
    durante l'invio (`XmlHttpRequest` con il file come corpo, come gli audio);
  - Data Grid della libreria (produttore, versione, modelli, dimensione, SHA-256 abbreviato con
    «Copia», data, usato da, Badge «File mancante»), modifica dei modelli e della nota in un
    Dialog, cancellazione con AlertDialog;
  - Data Grid dei predefiniti per modello con un Select;
  - occupazione della libreria con Progress (somma sul massimo).
- **Testi condivisi** con la TUI in `yggdrasil-ui/src/phones.rs` (modi, variabili, stati del
  firmware, avvisi, messaggi). Nessun controllo nativo (guardia `no_raw_controls`); screenshot
  chiaro e scuro a 1440 e a 390.

## 14. TUI

- **Sezione «Telefoni»**:
  - vista «File personalizzati»: elenco, sorgente in sola lettura (scorrimento), anteprima per
    un telefono, ritorno al predefinito con conferma;
  - vista «Firmware»: elenco per modello e scelta del tenant;
  - nel dettaglio del telefono, firmware e avvisi nuovi.
- **Sezione di piattaforma «Firmware»**: libreria, predefiniti per modello, cancellazione con
  conferma.
- **Non nella TUI** **[scelta mia]**:
  - la **modifica del testo** dei template: un editor di testo a più righe nella TUI sarebbe un
    componente nuovo, e lanciare `$EDITOR` sotto `sudo` è un rischio; si scrive dal pannello o
    con la REST;
  - il **caricamento dei firmware**: il file sta sulla macchina dell'amministratore, non sul
    server; si carica dal pannello o con `curl` (esempio nel README).
- **`--raw`**: `phone_files_list`, `firmware_list`, `firmware_library` danno JSON per la prova.
- Stessi permessi e messaggi della web.

## 15. Audit

- **Tenant** (`audit_log`):
  - `phone_file.set` (soggetto `yealink/T54W extra`), `phone_file.delete`;
  - `firmware.choice` (soggetto `yealink/T54W → 96.86.0.70`, `→ piattaforma`, `→ nessuno`).
- **Piattaforma** (`platform_audit`):
  - `firmware.upload` (soggetto `yealink 96.86.0.70 T54W,T57W sha256:<short_id> <byte> byte`);
  - `firmware.update`, `firmware.delete` (soggetto `yealink 96.86.0.70`);
  - `firmware.default` (soggetto `yealink/T54W → 96.86.0.70` o `→ nessuno`).
- Mai la sorgente di un template né un valore del profilo.

## 16. `check-security`: controllo 15 «Firmware»

- `ok` se la libreria è vuota e la cartella non esiste, oppure se tutto è in ordine.
- Avviso:
  - cartella dei firmware con permessi diversi da `0700` o di un altro proprietario;
  - una voce senza file, o un file `<sha256>.bin` senza voce;
  - libreria oltre l'80% del massimo.
- Nessun errore: un firmware non è un segreto **[scelta mia]**.

## 17. Prova end-to-end: sezione 16q

Nuova sezione `16q` in `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, dopo la 16p. Riusa la preparazione della 16o (configurazione `direct_tls`, CA
locale, `prov-ca`, `prov-get`) e i telefoni delle 16o e 16p (Yealink T54W di 190, Snom D785 di
191, Grandstream GRP2614 di 192, Poly VVX450 di 194).

**Preparazione.**
- SHA-256 dei file con MAC dei quattro telefoni prima di ogni modifica (per il caso 15).
- Quattro file di firmware finti generati con `head -c` da `/dev/urandom` (5, 3, 2 e 1 MiB:
  Yealink, Grandstream, Poly, Snom) e i loro SHA-256 con `sha256sum`.
- Sessione di piattaforma per la REST (come nella 16o).

**Casi.**
1. **Caricamento.** `POST /platform/firmware` del file da 5 MiB per Yealink T54W versione
   `96.86.0.70` con lo SHA-256 giusto: 201, `sha256` uguale a quello di `sha256sum`, file
   `<sha256>.bin` nella cartella con permessi `0600` e cartella `0700`, nessun `.part` rimasto.
   Lo stesso file di nuovo: 409. Con uno SHA-256 sbagliato: 422 e nessun file nuovo. Una
   versione con `/`: 422 prima del corpo. Gli altri tre file: Grandstream GRP2614 `1.0.13.21`,
   Poly VVX450 `6.4.6.2012`, Snom D785 `10.1.175.12`.
2. **Predefinito di piattaforma.** `PUT /platform/firmware/defaults/yealink/T54W` con la
   versione: il file di 190 contiene `static.firmware.url` con `fw-<short_id>-`; lo
   scaricamento di quell'URL con `prov-get` dà 200 e un file con lo stesso SHA-256; `HEAD` dà
   `Content-Length` giusto e `ETag`.
3. **Scelta del tenant.** acme sceglie `off` per T54W: il file di 190 non ha più
   `static.firmware.url` e l'URL del firmware dà 404 (non è effettivo per acme). Poi `platform`:
   torna.
4. **Isolamento.** Con il token di globex (che non ha scelte e per cui vale il predefinito)
   l'URL dà 200; dopo `off` di globex, 404. Con un token inventato: 404 ed evento `prov_scan`.
   Con un `short_id` inventato e il token giusto: 404 senza evento.
5. **Grandstream.** Con la scelta di acme per GRP2614: `cfg000b82aa1611.xml` contiene `P192`,
   `P232` uguale a `fw-<short_id>-` e `P238` uguale a 1; `fw-<short_id>-grp2600fw.bin` dà 200 e
   lo SHA-256 giusto.
6. **Poly.** Con la scelta per VVX450: il master `64167faa1613.cfg` ha `APP_FILE_PATH` con
   `fw-<short_id>-` e nessun token; `000000000000.cfg` ha la chiave per il VVX450.
7. **Snom.** Senza firmware effettivo per D785, `snomD785-firmware.htm` dà 404; con la scelta
   di acme per D785, 200 con l'URL del file Snom, e il file del telefono di 191 ha
   `update_policy` `auto_update` (chiavi secondo il Task 1).
8. **Stato del firmware.** Una richiesta di 190 con User-Agent
   `Yealink SIP-T54W 96.85.0.5 805ec0aa1601`: il dettaglio dice `da_aggiornare`; con
   `96.86.0.70`, `aggiornato`.
9. **Cancellazione.** `DELETE` del firmware T54W in uso: 409 con «piattaforma» e i tenant;
   tolti i riferimenti, 204 e il file sparisce dal disco.
10. **Template «Aggiunte».** Template Yealink T54W `extra` con
    `features.dnd.enable = 1` e `phone.label_extra = {{ lines[0].number }}-{{ phone.mac }}`: il
    file di 190 finisce con le due righe; l'anteprima del telefono non contiene la password di
    190; un template con `{{ lines[0].password }}` mostra `********` nell'anteprima e la
    password vera nel file scaricato con il token.
11. **Escape.** Il nome dell'interno 190 diventa `Ostile\naccount.1.password = x`; con
    `{{ lines[0].display_name }}` nel template il file ha una riga sola per quella chiave e
    nessuna riga `account.1.password = x`. Snom con un template che stampa il nome: XML ben
    formato (`python3 -c 'import xml.etree.ElementTree'`).
12. **Validazione.** 422 per: sintassi rotta (con la riga), `{% include 'x' %}`,
    `{{ debug() }}`, `{{ non_esiste }}`, un ciclo annidato `range(100000)` (fuel), la stringa
    che raddoppia quaranta volte (limiti del processo figlio, risposta entro 5 secondi e servizio
    vivo: `systemctl is-active` o il PID invariato), un XML «File intero» Snom con radice
    sbagliata, un frammento XML Snom malformato, una riga Yealink senza `=`.
13. **File intero.** Template Snom D785 `replace` con `{{ generated }}` più un commento XML: il
    file è XML ben formato e contiene il commento.
14. **Ripiego.** Template Grandstream GRP2614 che usa `lines[1]`: si salva con l'avviso per il
    telefono di 192 (una linea); il file di 192 è quello generato (200), il dettaglio ha
    `file_personalizzato_non_valido` e il log non contiene la password di 192.
15. **Ritorno al predefinito.** Cancellati i template e tolte le scelte dei firmware, gli
    SHA-256 dei quattro file sono quelli della preparazione.
16. **Permessi.** Un ruolo `Phones: Lettura` riceve l'elenco dei template ma 403 sulla
    sorgente, sul `PUT`, sull'anteprima del template e sul `PUT` del firmware; un utente del
    tenant riceve 401 o 403 su `/platform/firmware`.
17. **Pannello.** `/acme/admin/phones` con le schede «File personalizzati» e «Firmware» e
    `/platform/admin/firmware` rispondono 200; l'HTML della pagina dell'editor non contiene la
    password di 190.
18. **TUI.** `yggdrasil tui --raw` con `phone_files_list` e `firmware_library` dà il JSON
    atteso.
19. **Segreti e audit.** Nel log del servizio, in `audit_log` e in `platform_audit` non
    compaiono le password di 190-194, il token né la sorgente dei template; compaiono
    `phone_file.set`, `phone_file.delete`, `firmware.choice`, `firmware.upload`,
    `firmware.default`, `firmware.delete`.
20. **Backup.** Un backup manuale non contiene la cartella dei firmware né la collezione
    `firmware`, e contiene `phone_file_templates`.
21. **`check-security`.** Il controllo 15 è `ok`; dopo un `chmod 0755` della cartella è un
    avviso; ripristinato, `ok`.

Limite dichiarato: nessun telefono fisico e nessun firmware vero (i file sono casuali). Se
l'utente ha uno dei modelli, l'aggiornamento vero va nel report del mattino.

## 18. Task 1: verifiche prima di costruire

1. **`minijinja` 3.1.0 nella sandbox**, con un test che diventa la base dei test avversari:
   - feature minime che compilano (`builtins`, `fuel`, `adjacent_loop_items`,
     `std_collections`) e che cosa manca senza `debug`, `macros`, `multi_template`;
   - funzioni globali, filtri e test disponibili; quali leggono lo stato (`debug`, `self`,
     `namespace`, `range` e i suoi limiti);
   - comportamento di `{% include %}`, `{% import %}`, `{% extends %}` senza caricatore e
     senza `multi_template`;
   - `set_formatter` con l'escape per formato, `UndefinedBehavior::Strict`, `render_to_write`
     (o l'equivalente) con un `Write` limitato;
   - taratura del `fuel` su un template realistico; consumo di memoria del raddoppio di una
     stringa con e senza `fuel`;
   - messaggi d'errore: citano valori? (per la ripulitura della §8.7).
2. **Processo figlio**: memoria virtuale del binario `yggdrasil` all'avvio del sottocomando (per
   tarare `RLIMIT_AS`), tempo di avvio, comportamento di `setrlimit` sotto systemd
   (`MemoryDenyWriteExecute` e simili non interferiscono) e su Alpine (musl).
3. **Firmware per produttore**, dalla documentazione ufficiale, con un esempio registrato:
   - Yealink: `static.firmware.url`; confronto del nome o della versione prima di scaricare;
     formato dello User-Agent;
   - Snom: `firmware_status`, formato del file di stato, `update_policy`, nome
     `snom<modello>-firmware.htm`;
   - Grandstream: `P192`, `P232`, `P233`, `P238`, protocollo del firmware (`P212` o un altro
     P-value), nome fisso del file per GRP26xx, GXP16xx, GXP21xx;
   - Fanvil X-U: chiave dell'URL del firmware nell'XML `sysConf`;
   - Poly: `APP_FILE_PATH` relativo, chiavi per modello nel master comune, nome del file per
     VVX ed Edge E;
   - Gigaset N-series: parametro del firmware o ripiego;
   - per tutti: richieste `Range`? dimensione tipica dei firmware dei modelli del catalogo
     (per confermare 512 MiB);
   - User-Agent con la versione del firmware per ogni produttore.
4. **Punti d'inserimento delle «Aggiunte»**: per Snom, Grandstream, Fanvil, Poly e Gigaset un
   elemento ripetuto dopo vince sul primo?
5. **Snapshot dei pezzi 1 e 2**: un test che rigenera tutti i file con `firmware: None` e
   senza template e li confronta con gli snapshot, da tenere verde a ogni task.

## 19. Lasciato a chi costruisce

- La forma esatta dei tipi Rust e del JSON del processo figlio, purché rispetti i nomi della
  §8.3 e della §11.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano e senza segreti.
- La taratura di `fuel`, `RLIMIT_AS` e `RLIMIT_CPU`, purché il Task 1 la documenti.

## 20. Scelte prese in autonomia

1. Ruling 1: motore `minijinja` 3.1.0 — sintassi Jinja2 nota, nessun accesso a file senza
   caricatore, `fuel`, formatter per l'escape, nessuna dipendenza obbligatoria in più; pubblicato
   il 2026-11-07, quindi più vecchio di due settimane — costo: se il Task 1 trova un difetto di
   sandbox non aggirabile, si passa a una sostituzione di segnaposto fatta in casa (§6.1, punto
   4), perdendo cicli e condizioni.
2. Ruling 2: feature ridotte (`builtins`, `fuel`, `adjacent_loop_items`, `std_collections`;
   niente `debug`, `macros`, `multi_template`) — meno superficie: niente include, niente
   ricorsione con le macro, errori senza contesto — costo: chi scrive template non ha macro né
   include; si ripete il testo.
3. Ruling 3: rendering in un processo figlio dello stesso binario, con `RLIMIT_AS`, `RLIMIT_CPU`
   e uccisione dopo 3 s — il `fuel` non limita la memoria e un raddoppio di stringhe in poche
   righe farebbe uccidere il processo di tutti i tenant — costo: qualche millisecondo per ogni
   file personalizzato servito, e un sottocomando nascosto in più.
4. Ruling 4: due modi, «Aggiunte» (predefinito) e «File intero» con `generated` — copre il caso
   comune senza copiare il file e lascia agli esperti il controllo totale — costo: due
   comportamenti da documentare e da provare.
5. Ruling 5: le «Aggiunte» si inseriscono prima della chiusura del contenitore del produttore
   (in fondo per Yealink) — è dove ogni formato accetta chiavi in più — costo: se il Task 1
   trova un produttore in cui vince il primo elemento, per quel produttore serve il «File
   intero».
6. Ruling 6: un template per tenant e per modello, nessun template per telefono né di
   piattaforma — è la richiesta della scomposizione; il telefono si distingue dentro il
   template con `phone.mac` — costo: un installatore con molti tenant copia lo stesso template
   in ognuno fino alla Fase 11.
7. Ruling 7: solo il file con MAC (quello con le password) è personalizzabile; file comuni,
   master Poly e stato del firmware Snom no — sono i file che il telefono legge per l'account e
   le impostazioni; gli altri sono puntatori — costo: chi vuole cambiare il master Poly aspetta
   la Fase 11.
8. Ruling 8: escape automatico per formato su ogni `{{ }}`, `|safe` permesso — protegge dai dati
   ostili (nomi degli interni) e lascia all'autore la scelta esplicita — costo: un autore che
   usa `|safe` su un nome può rompere il suo file.
9. Ruling 9: `UndefinedBehavior::Strict` — un errore di battitura si vede al salvataggio invece
   di diventare una chiave vuota sul telefono — costo: per le variabili facoltative serve
   `is defined` o `|default`.
10. Ruling 10: nessuna variabile con l'ora corrente — file e anteprime stabili, e un telefono
    non riceve un file diverso a ogni risincronizzazione — costo: un template non può scrivere
    la data di generazione.
11. Ruling 11: validazione con un profilo di esempio (errore) e con i telefoni veri (avviso) —
    il profilo di esempio rende ripetibile la validazione, i telefoni veri mostrano i casi
    particolari senza bloccare — costo: un template salvato può fallire su un telefono, che
    riceve il file generato.
12. Ruling 12: un template che fallisce su un telefono gli serve il file generato (ripiego) e
    registra l'errore — un 500 a ogni risincronizzazione lascerebbe il telefono con una
    configurazione vecchia e senza diagnosi — costo: il telefono perde le aggiunte finché
    qualcuno guarda l'avviso.
13. Ruling 13: messaggi d'errore ripuliti da password e token prima di log, pagina e
    `last_error` — un errore del motore può citare un valore — costo: un messaggio con un valore
    uguale per caso a una password perde quel pezzo.
14. Ruling 14: la sorgente dei template si legge solo con `Phones: Scrittura` e non va in log e
    audit — un template contiene spesso la password di amministrazione del telefono — costo: chi
    ha solo `Lettura` vede che un template esiste ma non che cosa fa.
15. Ruling 15: nessun modulo ACL nuovo, tutto in `Phones` — template e firmware sono parte della
    gestione dei telefoni; chi ha `Scrittura` vede già il token e quindi i file veri — costo: chi
    gestisce i telefoni può anche scrivere template.
16. Ruling 16: firmware sulla stessa rotta pubblica con il nome riservato `fw-<short_id>-<nome>`
    — nessuna rotta pubblica nuova, stesse regole di firewall, token, limitatore e log; il
    prefisso funziona anche con il nome fisso di Grandstream — costo: un file di un produttore
    che cominci per `fw-` e 16 cifre esadecimali non sarebbe più riconoscibile (nessuno del
    catalogo lo fa).
17. Ruling 17: `short_id` di 16 cifre esadecimali dello SHA-256 — 64 bit bastano per una
    libreria di decine di file, e il nome resta nei 64 caratteri — costo: una collisione
    (impossibile in pratica) è rifiutata con 409.
18. Ruling 18: firmware nella libreria della piattaforma, versione desiderata per modello dalla
    piattaforma con la scelta del tenant («come la piattaforma», «non gestire», una versione)
    — l'amministratore di piattaforma controlla quali file girano, il tenant decide quando
    aggiornare — costo: un tenant non può caricare un suo firmware.
19. Ruling 19: riferimenti ai firmware per versione, non per SHA-256 — dopo un ripristino senza
    i file, ricaricare la stessa versione ricollega predefiniti e scelte — costo: due file con
    la stessa versione per lo stesso modello sono vietati.
20. Ruling 20: le scelte del tenant in un documento separato `provisioning/firmware` con una
    rotta per modello — `PUT /{slug}/provisioning` non le può cancellare, e nessun `PUT` parziale
    da progettare — costo: una lettura in più per costruire il profilo.
21. Ruling 21: firmware servito solo se effettivo per il tenant del token, 404 senza evento
    altrimenti — un tenant non scarica i file che non usa, e un `short_id` sbagliato con il token
    giusto non è un attacco — costo: un telefono a metà aggiornamento quando il tenant cambia
    versione riceve 404 e riprova alla risincronizzazione.
22. Ruling 22: al massimo 16 scaricamenti di firmware insieme per processo, oltre 503 con
    `Retry-After: 120` — cento telefoni che ripartono insieme non saturano banda e descrittori;
    i telefoni ritentano — costo: un parco grande si aggiorna a ondate.
23. Ruling 23: niente `Range` — nessun produttore del catalogo lo richiede secondo la
    documentazione nota; il Task 1 lo verifica — costo: uno scaricamento interrotto riparte da
    zero.
24. Ruling 24: caricamento con il corpo grezzo e i dati nella query, in streaming su un file
    `.part` con SHA-256 calcolato mentre arriva — niente `Multipart` in memoria per file da
    centinaia di MB — costo: il pannello usa un `XmlHttpRequest` con il file come corpo, non un
    form.
25. Ruling 25: limiti di 512 MiB per file, 8 GiB di libreria e 1 GiB di spazio libero residuo,
    un caricamento alla volta — i firmware dei telefoni del catalogo stanno sotto i 200 MB e il
    disco del PBX serve anche a registrazioni e backup — costo: un firmware più grande richiede
    di alzare la costante.
26. Ruling 26: nessuna verifica della firma del firmware, SHA-256 dichiarato facoltativo — la
    firma la controlla il telefono, e il server non conosce le chiavi dei produttori — costo: un
    file sbagliato si scopre sul telefono, non al caricamento (salvo con lo SHA-256 dichiarato).
27. Ruling 27: libreria e file dei firmware fuori dal backup — file pubblici, grandi, che si
    riscaricano; i riferimenti per versione sopravvivono — costo: dopo un ripristino completo i
    firmware si ricaricano a mano.
28. Ruling 28: Poly con `APP_FILE_PATH` relativo nel master — il master non porta il token —
    costo: se il Task 1 trova che serve un URL assoluto, il master Poly porterà il token come
    gli altri file di quel telefono.
29. Ruling 29: Snom con `firmware_status` verso `snom<modello>-firmware.htm` servito dal server —
    è il nome che i telefoni Snom chiedono già (404 oggi, prova del pezzo 1) — costo: se il Task
    1 trova che basta la chiave `firmware` nel file del telefono, il file di stato resta 404 e
    sparisce dal piano.
30. Ruling 30: un produttore senza meccanismo documentato (Fanvil, dal Task 1; Gigaset riceve
    il firmware) non riceve firmware e la libreria rifiuta i suoi file — meglio nessuna
    funzione che una chiave inventata — costo: i Fanvil si aggiornano dalla loro pagina web.
31. Ruling 31: stato del firmware dallo User-Agent dell'ultimo scaricamento — informazione già
    registrata, nessuna richiesta in più al telefono — costo: uno User-Agent falso mostra uno
    stato falso, ed è solo un'indicazione.
32. Ruling 32: niente modifica del testo dei template né caricamento dei firmware dalla TUI —
    editor a più righe e file locali sono fuori dalla TUI attuale; `$EDITOR` sotto `sudo` è un
    rischio — costo: per scrivere un template serve il pannello o la REST (`curl`).
33. Ruling 33: controllo 15 di `check-security` solo con avvisi — un firmware non è un segreto,
    ma permessi e file mancanti vanno visti — costo nullo.
34. Ruling 34: nessuna ADR nuova — il processo figlio è lo stesso binario e non cambia
    privilegi, servizio né hardening — costo: se il Task 1 trova che `setrlimit` o il fork
    confliggono con l'hardening di systemd, ci si ferma e si chiede (kickoff §16).
