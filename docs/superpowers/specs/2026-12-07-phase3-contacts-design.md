# Rubrica condivisa del tenant (Fase 3, pezzo 6) — spec

Data: 2026-12-07. Catalogo: §7, riga «Rubrica aziendale condivisa, contatti personali UCP»
(`docs/feature-catalog.md`); roadmap Fase 3, pezzo 6 (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`, «Pezzo 6», e il suo Ruling sul nome
del chiamante). Parte da `develop` a `794d0bf`, branch `feat/phase3-contacts`. I pezzi 4
(`feat/phase3-sip-tls`) e 5 (`feat/phase3-tftp-pnp`) non sono ancora in `develop` e vanno uniti
prima di questo: il pezzo 4 usa la migrazione del tenant 16 e il controllo 16 di
`check-security`, il pezzo 5 la migrazione 17 e il controllo 17. Questo pezzo usa la migrazione
del tenant **18**, la versione **8** del seed delle ACL e la sezione **16t** della prova; non
aggiunge controlli a `check-security` (§16).

L'utente ha chiesto di procedere in autonomia. Le scelte che le fonti non fissano sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`. Vale il principio del pezzo 4 della
Fase 2: un comportamento che varia da un'installazione all'altra è un'opzione con un valore
predefinito sensato. I comportamenti di Asterisk 22.11 che la documentazione non chiarisce sono
segnati **[ASSUNZIONE]** e il Task 1 del piano li verifica (§20) prima di costruire.

## 1. Perché

Oggi un tenant non ha una rubrica: chi riceve una chiamata vede solo il numero o il nome che il
provider manda (spesso vuoto o uguale al numero), e il registro chiamate riporta lo stesso. Ogni
centralino di riferimento (Kalliope, FreePBX con il modulo Contact Manager) offre una rubrica
aziendale che dà il nome al chiamante sul telefono e nel registro. È anche la base dei due pezzi
che chiudono la fase: i contatti personali (pezzo 7) riusano il modello, le validazioni e il CSV;
la directory per i telefoni (pezzo 8) serve gli stessi contatti in XML.

## 2. Obiettivi

1. **Contatti del tenant**: nome, cognome, azienda, fino a 8 numeri con tipo, email e note, nel
   database del tenant (ADR-0003).
2. **Gestione**: CRUD, ricerca senza maiuscole né accenti anche per cifre del numero, paginazione,
   cancellazione di più contatti.
3. **CSV**: esportazione con la protezione dalle formule del pezzo 6 della Fase 2; importazione
   «tutto o niente» con anteprima, errori per riga, modo «aggiungi» o «sostituisci», UTF-8 o
   Windows-1252.
4. **Nome del chiamante** sulle chiamate in entrata dai trunk: il nome del contatto arriva al
   telefono chiamato (e a code, ring group, IVR, segreteria) prima che squilli, secondo
   l'opzione del tenant `sempre` / `se_manca` / `mai`.
5. **Nome nel registro chiamate**: le parti esterne di ogni chiamata (chiamante in entrata,
   chiamato in uscita) portano il nome e l'id del contatto, con la censura di oggi.
6. **Modulo ACL nuovo `Contacts`** («Rubrica»), seed versione 8.
7. **REST, pannello web, TUI, audit**, backup.
8. **Prova end-to-end 16t** su debian-12 e alpine-3.22.
9. **Riuso**: tipi, validazioni, normalizzazione, ricerca e CSV pensati perché il pezzo 7 li usi
   per i contatti personali e il pezzo 8 per la directory, senza riscriverli (§6.6).

## 3. Non obiettivi (questo pezzo)

- **Contatti personali** e legame utente-interno: pezzo 7.
- **Directory XML/JSON per i telefoni** e tasto «Rubrica»: pezzo 8.
- **Formati diversi dal CSV del prodotto**: vCard, CSV di Google o di Outlook con le loro colonne
  (`Phone 1 - Value`…), LDAP, sincronizzazione con CRM: backlog della Fase 11 o Fasi 5-6
  (instradamento dinamico) **[scelta mia]**.
- **Ricerca del nome nei CRM esterni o in servizi CNAM a pagamento**: Fasi 5-6 (scomposizione).
- **Nome del chiamante sulle chiamate interne** (fra interni vale già il nome dell'interno) e
  **sulle chiamate in uscita** sul telefono di chi chiama (il telefono mostra quello che ha
  composto): qui solo nel registro **[scelta mia]**.
- **Aggiornamento dei record storici del registro**: il nome si fissa alla scrittura del record
  (Ruling 12).
- **Foto, indirizzi postali, campi personalizzati, gruppi o etichette, preferiti**: backlog
  **[scelta mia]**.
- **Click-to-call dalla rubrica**: Web CTI (Fase 4).

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Una chiamata rallentata o persa per la rubrica**: il server fermo, lento, il listener non
  avviato o la rubrica vuota non devono mai far cadere una chiamata né ritardarla oltre il
  tempo massimo della ricerca (1 s, §9.4).
- **Un tenant senza rubrica che cambia**: con zero contatti, o con l'opzione `mai`,
  `extensions.conf` resta identico byte per byte a oggi e gli snapshot esistenti non cambiano.
- **Un nome che diventa codice**: un nome con `${…}`, `"`, `;`, a capo o caratteri di controllo
  eseguito dal dialplan, iniettato in un'intestazione SIP o in un campo del CSV aperto da un
  foglio di calcolo.
- **Una rubrica che passa fra tenant**: il contatto di `acme` che dà il nome a una chiamata di
  `beta`, o una ricerca del listener interno che risponde per un tenant diverso da quello del
  dialplan che chiama.
- **Dati personali dove non devono stare**: nomi, numeri, email o note dei contatti nel log del
  servizio, nell'audit o in un messaggio d'errore; la chiave del listener interno in un log; il
  nome di un contatto nel registro a chi non vede i nomi esterni.
- **Un'importazione a metà**: un file con una riga sbagliata che scrive le righe giuste, o un
  «sostituisci» che cancella la rubrica e poi fallisce.
- **Un `PUT` che cancella i numeri** perché il client ha mandato solo il nome (lezione del pezzo
  1).
- **Due regole di normalizzazione**: il numero salvato, quello cercato dal telefono, quello del
  registro e quello della ricerca normalizzati in modi diversi, così che lo stesso numero trovi
  il contatto in un punto e non in un altro.

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-07, branch `develop` a `794d0bf`.

- **ACL** (`crates/yggdrasil-acl`): `Module` con 17 varianti fino a `Phones`, salvate col nome
  della variante; seed dei ruoli built-in `tenant-admin` e `privacy-admin` alla versione 7
  (`grant_phones_to_builtin_roles`), con le grant aggiunte da passi idempotenti. `Permissions`
  della UI (`crates/yggdrasil-ui/src/server/manage.rs`) con un campo per modulo; barra di
  navigazione in `crates/yggdrasil-ui/src/layout.rs::tenant_nav` (20 voci).
- **Numeri**: `yggdrasil_telephony::cdr::number::normalize(raw, default_country)` con
  `phonenumber`: E.164 e Paese, `00` letto come `+`, sotto 6 cifre nazionali nessun E.164;
  `TenantSettings.default_country` (ISO alpha-2, predefinito `IT`) e `mask_external_names`.
- **Registro chiamate**: il collettore (`crates/yggdrasil-server/src/cdr/collector.rs`) legge
  gli eventi ARI; `cdr/writer.rs::to_record` legge i dati del tenant a ogni chiamata e costruisce
  `Party { kind, number, name, e164, country }` (`cdr/record.rs`); il nome esterno viene dal
  canale. `services/cdr.rs::censor_party` maschera numeri e nomi esterni secondo `PersonalData`
  e `mask_external_names`.
- **CSV**: `cdr/export.rs::csv_field` (apostrofo davanti a `=`, `+`, `-`, `@`, tabulazione e
  ritorno a capo; virgolette RFC 4180), BOM, `;`, CRLF. Nessun lettore CSV nel progetto: il crate
  `csv` non è nel `Cargo.lock`; `encoding_rs` 0.8.42 e `unicode-normalization` 0.1.25 ci sono
  come dipendenze indirette.
- **Dialplan in entrata** (`crates/yggdrasil-telephony/src/config_gen.rs::inbound_trunk_context`):
  per ogni rotta, controllo del limite di canali, `UserEvent(YggStep,kind: inbound_route,…)`,
  passi della registrazione, regole d'orario, destinazione; nessun passo sul nome del chiamante.
  `generate_config_at` carica ogni tenant con `load_tenant`; nessuna sezione `[globals]`.
- **Asterisk**: l'artefatto della release carica `res_curl` e `func_curl` (lo smoke test di
  `asterisk-build/container-smoke.sh` chiama `CURL()` dal dialplan, con DNS e TLS) e `func_db`;
  ARI accetta in `POST /asterisk/variable` anche una funzione (`CURLOPT(...)`), e
  `AriClient::set_global_variable` esiste. AstDB si raggiunge solo con un canale `Local` per
  operazione (`yggdrasil-ari/src/astdb.rs`, `tree` limitato a circa 800 chiavi).
- **Importazione dalla TUI**: cartella `/srv/yggdrasil-import/<slug>/`
  (`yggdrasil_ui::call_apps::SOUND_IMPORT_DIR`, `ui_call_apps::read_import_file`); il file non
  viaggia nel canale.
- **Backup**: `crates/yggdrasil-server/src/backup/catalog.rs`, test
  `every_collection_is_classified_exactly_once`.
- **Audit del tenant** (`services/audit.rs`): azione e oggetto, «mai il contenuto: niente
  chiamante né numeri esterni».
- **Migrazioni del tenant** in `crates/yggdrasil-telephony/src/migrations.rs` fino alla 15 in
  `develop`; 16 e 17 arrivano con i pezzi 4 e 5.

## 6. Approcci considerati

### 6.1 Come il nome arriva alla chiamata

1. **Dialplan generato con i numeri**: un context per tenant con un'estensione per chiave di
   numero (`exten => 390212345678,1,Return(Mario Rossi)`), letto con `Gosub`. Nessuna
   dipendenza a runtime, ma ogni modifica di un contatto rigenera e ricarica tutta la
   configurazione di tutti i tenant (oggi la generazione è globale e ricarica anche PJSIP), e
   con 20 000 contatti per tenant e più tenant il dialplan cresce di centinaia di migliaia di
   righe. Il pezzo 7 (contatti dell'utente dell'interno chiamato) moltiplicherebbe i dati.
2. **AstDB sincronizzato dal server**: lettura veloce con `DB()`, ma ogni scrittura passa da un
   canale `Local` (§5), `tree` legge al massimo circa 800 chiavi e una riconciliazione di 20 000
   contatti costerebbe decine di migliaia di canali. Fragile e lento.
3. **Ricerca al momento della chiamata con `CURL()`** verso un listener HTTP del servizio solo su
   `127.0.0.1`: il server normalizza con la stessa funzione del registro, legge MongoDB con un
   indice e risponde con il nome già ripulito; nessuna sincronizzazione, nome sempre attuale, e
   il pezzo 7 aggiunge i contatti personali nello stesso punto. Costo: una richiesta locale per
   chiamata in entrata, un listener nuovo con una chiave, una dipendenza del percorso di
   chiamata dal servizio (che non deve diventare un guasto: §9.4).
4. **ARI (Stasis) sul canale in entrata**: il server imposta il nome sul canale; ma ogni
   chiamata in entrata dovrebbe passare da Stasis e tornare al dialplan, con un rischio di
   chiamate ferme se ARI cade.

**Scelta: 3 [scelta mia]**, con il Task 1 che verifica sull'Asterisk 22.11 della release i
tempi, i timeout, le intestazioni e il comportamento a server fermo (§20). **Esito: il cancello è
passato** (`docs/progress/tasks/2026-12-07-prova-rubrica.md`, i suoi «Vincoli» sono applicati in
questa spec). Se il Task 1 avesse trovato che
`CURL()` non rispetta il tempo massimo o non si può proteggere la chiave, ci si ferma e si chiede:
il ripiego è l'approccio 1 limitato a 5 000 contatti per tenant.

### 6.2 Normalizzazione dei numeri

Una sola funzione, nel dominio, usata ovunque (salvataggio, ricerca del nome, registro,
ricerca testuale): `number_key(raw, country)` = l'E.164 di `normalize(raw, country)` se esiste,
altrimenti `#` seguito dalle sole cifre (numeri brevi o non riconosciuti). In ricerca,
`lookup_keys(raw, country)` prova in ordine: la chiave del numero così com'è; se il numero non
ha `+` né `00` e ha almeno 8 cifre, la chiave di `+<cifre>` (provider che mandano `3902…` senza
`+`). La prima chiave che trova un contatto vince **[scelta mia]**.

Le chiavi dipendono dal Paese del tenant: quando `default_country` cambia, il servizio delle
impostazioni ricalcola le chiavi di tutti i contatti prima di rispondere (§7.5).

### 6.3 Numero in più contatti

Lo stesso numero può stare in più contatti (il centralino di un'azienda su più persone): il
salvataggio lo permette e restituisce un avviso con i contatti che lo hanno già. Per il nome:
- un contatto: il suo nome (§7.4);
- più contatti con la stessa azienda non vuota: il nome dell'azienda;
- altrimenti il contatto creato per primo (`created_at`, poi `_id`): stabile, non cambia se
  qualcuno modifica un altro contatto **[scelta mia]**.

### 6.4 Nome del provider contro nome della rubrica

Opzione del tenant `caller_name` (Ruling 5):
- `sempre` (predefinito): se il numero è in rubrica, vince il nome della rubrica;
- `se_manca`: il nome della rubrica solo se il provider non ne manda uno (vuoto, uguale al
  numero nelle sole cifre, o `anonymous`/`unknown` senza maiuscole);
- `mai`: nessuna ricerca al momento della chiamata (il registro usa comunque la rubrica, §11).

### 6.5 Importazione

1. **Riga per riga**: le righe buone si scrivono, le cattive si elencano. Lascia la rubrica in
   uno stato a metà e un secondo tentativo duplica le righe già entrate.
2. **Tutto o niente**: si legge e si valida tutto il file in memoria; con un solo errore non si
   scrive nulla e si restituiscono gli errori per riga; con zero errori si scrive tutto.
   L'anteprima (`dry_run`) fa la stessa validazione e conta creati, aggiornati e tolti.

**Scelta: 2 [scelta mia]**. MongoDB non è garantito in replica set (nessuna transazione):
«tutto o niente» vale per la validazione; la scrittura usa inserimenti e aggiornamenti in blocco
e, per «sostituisci», toglie i contatti non presenti nel file solo dopo aver scritto gli altri,
così un errore di scrittura a metà lascia al più contatti in più, mai una rubrica vuota.

### 6.6 Una collezione per la rubrica condivisa, una per i personali

Il pezzo 7 potrebbe mettere i contatti personali nella stessa collezione con un campo
`owner`; un filtro dimenticato mostrerebbe però i contatti personali all'amministratore, contro
la regola di riservatezza della scomposizione. **Scelta [scelta mia]**: la rubrica condivisa
sta in `contacts`; il pezzo 7 userà una collezione sua (`personal_contacts`) con lo stesso
documento più `owner`. Per questo il dominio separa:
- `ContactFields` (campi modificabili) con `validate_contact`, `number_key`, `lookup_keys`,
  `fold` e `caller_label`, funzioni pure;
- `ContactStore { collection, owner }` per CRUD, ricerca, conteggio e `find_by_keys`, con
  `owner` sempre `None` in questo pezzo;
- CSV (lettura e scrittura) su `ContactFields`, indipendente dalla collezione.

## 7. Modello dati

### 7.1 Collezione `contacts` (database del tenant)

| Campo | Tipo | Note |
|---|---|---|
| `_id` | ObjectId | in JSON `id`, 24 cifre esadecimali |
| `first_name`, `last_name` | stringa | fino a 100 caratteri ciascuno, possono essere vuoti |
| `company` | stringa | fino a 150 caratteri |
| `email` | stringa | vuota o un indirizzo (§7.3), fino a 254 caratteri |
| `notes` | stringa | fino a 2000 caratteri, a capo ammessi |
| `numbers` | elenco | da 0 a 8 voci `{type, number, key, digits}` |
| `sort_key` | stringa | `fold(last_name + " " + first_name + " " + company)` |
| `search` | stringa | `fold` di nome, cognome, azienda ed email, separati da spazi |
| `created_at`, `updated_at` | data | |
| `updated_by` | stringa | id dell'utente (mai il nome) |

- `numbers[].type`: `ufficio` \| `cellulare` \| `casa` \| `fax` \| `altro` (valori serde in
  italiano, come la cifratura del pezzo 4) **[scelta mia]**.
- `numbers[].number`: come l'ha scritto l'utente, senza spazi ai lati e con gli spazi interni
  ridotti a uno; `key` = `number_key` (§6.2); `digits` = sole cifre, per la ricerca.
- `key`, `digits`, `sort_key` e `search` si calcolano a ogni scrittura e non arrivano mai dalla
  REST.

### 7.2 Indici (migrazione 18)

- `{ "numbers.key": 1 }` (multichiave): ricerca del nome e duplicati.
- `{ "sort_key": 1, "_id": 1 }`: elenco ordinato e paginato, directory del pezzo 8.

Nessun indice di testo: la ricerca è per sottostringa su `search` e `numbers.digits` (§8.2).

### 7.3 Validazione

- Testi: spazi ai lati tolti; nessun carattere di controllo (a capo solo nelle note); limiti di
  lunghezza in caratteri.
- Almeno uno fra nome, cognome e azienda non vuoto: «Serve un nome, un cognome o un'azienda».
- Numero: tolti spazi, `-`, `.`, `/`, `(`, `)`, deve essere `+` facoltativo seguito da 2-20
  cifre; nient'altro (`*`, `#`, lettere) **[scelta mia]**. Lo stesso numero (stessa `key`) due
  volte nello stesso contatto: 422.
- Email: vuota, oppure una sola `@`, parte locale e dominio non vuoti, dominio con un punto,
  nessuno spazio.
- Limite di 20 000 contatti per tenant (`MAX_CONTACTS`): 422 «Rubrica piena: al massimo 20000
  contatti» su creazione e importazione. Il controllo legge il conteggio prima della scrittura;
  due scritture concorrenti possono superarlo di poco (Ruling 9).
- I messaggi sono in italiano, citano il campo e mai il valore.

### 7.4 Nome mostrato (`caller_label`)

`nome cognome` se almeno uno dei due c'è, altrimenti l'azienda. Per il telefono il nome passa
anche da `dialplan_safe_name`: restano lettere e cifre Unicode, spazio e `. - ' & / ( ) +`,
gli spazi ripetuti diventano uno, al massimo 50 caratteri **[scelta mia]**; se non resta nulla,
nessun nome.

### 7.5 Impostazioni: documento `_id: "contacts"` in `tenant_settings`

`{ "caller_name": "sempre" | "se_manca" | "mai" }`; documento assente = `sempre`. Sta nella
collezione delle impostazioni già inclusa nel backup e non tocca `TenantSettings` (un `PUT` delle
impostazioni generali non lo può azzerare).

Al cambio di `TenantSettings.default_country` il servizio delle impostazioni chiama
`rekey_contacts(db, country)`, che riscrive `numbers[].key` di tutti i contatti in blocchi da
500, prima di rispondere.

### 7.6 Registro chiamate

`Party` guadagna `contact: Option<String>` (id del contatto), con `serde(default)` e assente se
`None`: i record esistenti si leggono come prima. Nessun campo nuovo negli indici del registro.

### 7.7 Migrazioni e backup

- **Tenant, migrazione 18**: crea i due indici di §7.2. Down: cancella la collezione
  `contacts`, il documento `contacts` di `tenant_settings` e toglie `caller.contact` e
  `callee.contact` dai record di `cdr`, come le migrazioni 13-15 cancellano i dati che hanno
  creato.
- **Seed delle ACL, versione 8**: `Contacts` a `Scrittura` per `tenant-admin`, `Nessuno` per
  `privacy-admin`, con il passo idempotente sul modello della versione 7; down: toglie la grant
  da tutti i ruoli.
- **Backup**: `contacts` in `TENANT_INCLUDED`; nessuna collezione nuova nel database di
  controllo. Un ripristino porta contatti e impostazioni insieme, con le chiavi coerenti con il
  Paese ripristinato; dopo un ripristino il server rigenera la configurazione come oggi, e il
  context del nome (§9.2) segue i contatti ripristinati.

## 8. Ricerca ed elenco

### 8.1 Elenco

`page` da 0, 50 contatti per pagina, ordine `sort_key` poi `_id`; risposta
`{items, total, page, page_size}`.

### 8.2 Ricerca

- `q` fino a 100 caratteri; diviso in parole; ogni parola deve comparire (AND).
- Una parola si confronta con `fold(parola)` come sottostringa di `search`; se ha almeno 3
  cifre, anche le sue sole cifre come sottostringa di un `numbers[].digits` (OR).
- `fold`: minuscole, decomposizione NFD con i segni diacritici tolti (`unicode-normalization`),
  spazi ridotti: «nicolo» trova «Nicolò», «damico» non trova «D'Amico» (l'apostrofo resta),
  «d'amico» sì.
- Le parole entrano nel `$regex` di MongoDB solo dopo l'escape di tutti i metacaratteri, con
  una funzione del dominio testata (nessuna query del progetto usa ancora `$regex`). Con 20 000 contatti la
  scansione della collezione resta sotto i 50 ms (misura nel Task 3), quindi nessun indice di
  testo **[scelta mia]**.

## 9. Nome del chiamante al momento della chiamata

### 9.1 Listener interno

- Il servizio apre all'avvio un listener HTTP solo su `127.0.0.1`, porta scelta dal sistema
  (`127.0.0.1:0`), con un router a sé (nessuna rotta del pannello, nessuna sessione).
- Rotta unica: `GET /cnam/{slug}?n=<numero>&c=<nome attuale>&d=<destinazione>`, con la chiave
  **solo** nell'intestazione `X-Ygg-Key`, mai nel percorso né nella query: `func_curl` scrive
  l'URL nel `WARNING` a ogni errore (prova del Task 1, vincolo 4). Per la stessa ragione il
  server non mette mai un nome di contatto in un URL: il nome sta solo nella risposta.
- La query arriva con il percent-encoding di `URIENCODE` (`+` come `%2B`): il listener la
  decodifica con `Query` di axum; `n` conserva il `+` iniziale se il provider lo manda (vincolo
  12).
- La chiave: 32 byte casuali in esadecimale, generati all'avvio, solo in memoria, mai nel log.
  Chiave sbagliata o assente: 403 con corpo vuoto, contatore `refused`, nessun log sopra
  `debug`. Il corpo vuoto conta: `CURL()` restituisce il corpo anche con 403 e 500, e la
  subroutine lo scarta comunque con `failurecodes` (§9.2).
- Risposta: sempre 200 `text/plain; charset=utf-8`, con `Content-Length` e il corpo in una sola
  scrittura (mai a blocchi: un corpo parziale allo scadere di `httptimeout` diventerebbe il nome,
  vincolo 11), con il nome già passato da `dialplan_safe_name` oppure vuota (nessun contatto,
  opzione `mai`, `se_manca` con un nome del provider, tenant non attivo, numero senza cifre, slug
  non valido, errore di MongoDB).
- Tempo massimo lato server 500 ms (`tokio::time::timeout`): oltre, risposta vuota.
- `d` (`<tipo>:<numero>` della destinazione **effettiva** del ramo, per esempio
  `extension:101`, §9.2) è validato e ignorato in questo pezzo: la risposta viene solo dalla
  rubrica condivisa. Il pezzo 7 lo usa per i contatti personali dell'utente dell'interno
  chiamato, senza cambiare il dialplan di questo pezzo.
- Statistiche in memoria (`hits`, `misses`, `refused`, `errors`, ultima ricerca riuscita),
  mostrate nella scheda «Impostazioni» della rubrica (§13).

### 9.2 Dialplan

Solo per un tenant con almeno un contatto e `caller_name` diverso da `mai` **[scelta mia]**.

**Subroutine** `tenant-{slug}-cnam`, estensione `s`, nella forma provata dal Task 1 (vincoli 1-3
e 5), senza `ExecIf`:
1. `GotoIf($["${YGG_CNAM}" != ""]?out)` e `Set(YGG_CNAM=1)`: guardia di canale, al più una
   ricerca per chiamata (variabile senza `_`/`__`, non passa ai canali del `Dial`);
2. `GotoIf($["${YGG_LOOKUP}" = ""]?out)`;
3. `Set(CURLOPT(conntimeout)=1)`, `Set(CURLOPT(httptimeout)=1)` (secondi; `httptimeout` copre
   tutta la richiesta: caso peggiore 1 s);
4. `Set(CURLOPT(failurecodes)=400,401,403,404,500,502,503)`;
5. `Set(CURLOPT(httpheader)=X-Ygg-Key: ${YGG_LOOKUP_KEY})` — dopo la guardia, perché
   `httpheader` si accumula sul canale e un secondo passaggio duplicherebbe l'intestazione;
6. `Set(R=${CURL(${YGG_LOOKUP}/cnam/{slug}?n=${URIENCODE(${CALLERID(num)})}&c=${URIENCODE(${CALLERID(name)})}&d=${URIENCODE(${ARG1})})})`;
7. `GotoIf($[${LEN(${R})} = 0]?out)`, `Set(CALLERID(name)=${R})`;
8. `out`: `Return()` — ogni ramo esce con `Return`.

**Posizione: un `Gosub` per ramo di destinazione**, con la destinazione vera come argomento
(decisione condivisa con il pezzo 7, spec del pezzo 7 §7.3) **[scelta mia]**:
- nella rotta, dopo i passi della registrazione e dopo i `GotoIf` delle regole d'orario, subito
  prima dei passi della destinazione predefinita:
  `Gosub(tenant-{slug}-cnam,s,1(<tipo>:<numero>))` con la destinazione predefinita;
- in ogni estensione `{posizione}` del context `tenant-{slug}-in_{rotta}`, come primo passo, con
  la destinazione di quella regola;
- `<tipo>` è il valore di `DestinationKind::as_storage_str()` e `<numero>` quello della
  destinazione, già validati dal generatore.

Ogni chiamata percorre un solo ramo, quindi esegue un solo `Gosub`; la guardia `YGG_CNAM` copre
comunque un percorso che la chiamasse due volte. Il nome arriva sul canale prima che la
destinazione squilli; registrazione e regole d'orario non usano il nome. Il pezzo 7 non sposta
questi `Gosub` e non riscrive gli snapshot di questo pezzo: cambia solo la condizione per cui il
context esiste e la risposta del listener.

Un tenant senza contatti o con `mai` non ha né il context né i `Gosub`.

La generazione è globale (§5): il servizio dei contatti chiama `regenerate_and_reload` solo
quando un tenant passa da zero a almeno un contatto o viceversa (creazione, cancellazione,
importazione) e quando `caller_name` passa da o verso `mai`; una modifica di un contatto non
rigenera nulla.

### 9.3 Variabili globali

`YGG_LOOKUP_KEY` e poi `YGG_LOOKUP` (`http://127.0.0.1:<porta>`, senza barra finale), in
quest'ordine così una chiamata non trova l'indirizzo senza la chiave, si scrivono con
`AriClient::set_global_variable` (`POST /ari/asterisk/variable`) all'avvio, a ogni connessione di
ARI e ogni 30 s **[scelta mia]**. Il Task 1 ha verificato che sopravvivono a
`module reload pbx_config`, `dialplan reload` e alla ricarica del supervisore e spariscono al
riavvio di Asterisk (insieme al WebSocket di ARI); fino alla riscrittura il `Gosub` ritorna
subito. Mai in un file di configurazione e mai con `CURLOPT` globale (accumulerebbe le
intestazioni a ogni riscrittura).

La chiave compare nel log di Asterisk solo con la verbosità 3 o più (riga `Executing … Set(CURLOPT(httpheader)=…)`):
i documenti operativi dicono di non alzarla in produzione; la chiave cambia a ogni avvio del
servizio e vale solo su `127.0.0.1`.

### 9.4 Guasti

| Caso | Effetto sulla chiamata |
|---|---|
| `YGG_LOOKUP` vuota (Asterisk appena avviato, server senza listener) | nessuna ricerca, nome del provider |
| listener chiuso (server fermo) | connessione rifiutata subito, nome del provider |
| server lento | al massimo il timeout di `CURLOPT` (1 s), poi nome del provider |
| MongoDB lento o fermo | risposta vuota dopo 500 ms |
| chiave sbagliata | 403 a corpo vuoto, nome del provider |
| risposta 4xx/5xx con un corpo (listener sbagliato sulla porta) | scartata da `failurecodes`, nome del provider |
| corpo che arriva a metà | non succede: `Content-Length` e una sola scrittura entro 500 ms contro 1 s |

In nessun caso la chiamata cade o cambia destinazione.

## 10. Chiamate e tenant

- La ricerca usa solo lo `slug` scritto dal generatore nel context del tenant; il listener legge
  solo il database di quel tenant (`mongo.tenant(&slug)`) e solo se il tenant è attivo.
- I trunk della piattaforma condivisi fra tenant passano dalle rotte in entrata del tenant
  (come oggi): vale la rubrica del tenant della rotta.
- Code, ring group, IVR, follow-me, segreteria e chiamate attive vedono il nome perché è sul
  canale prima della destinazione.

## 11. Registro chiamate

- `to_record` cerca con `find_by_keys(lookup_keys(numero, Paese))` ogni parte `External`
  (chiamante in entrata, chiamato in uscita, parti esterne delle chiamate classificate); con un
  contatto, `name = caller_label` (regola dei duplicati di §6.3) e `contact = id`.
- Vale anche con `caller_name = mai` e quando la ricerca al momento della chiamata è fallita: il
  registro è un'altra superficie **[scelta mia]**.
- **Il nome viene dalla ricerca del registro, mai dagli eventi successivi.** Il collettore ARI
  vede il nome impostato dalla subroutine (`ChannelCallerId`, `Dial.caller`: Task 1, vincolo 13).
  Senza contatto, il nome di una parte `External` è quello del canale alla prima apparizione
  (`ChannelCreated`, cioè il nome del provider), non quello cambiato dopo il `Gosub`: così il
  registro non dipende da che cosa ha risposto il listener (e nel pezzo 7 non riceve mai un nome
  personale).
- Il nome si fissa alla scrittura del record: rinominare o cancellare il contatto non cambia i
  record già scritti (Ruling 12).
- Censura: il nome del contatto segue `censor_party` come ogni nome esterno; quando il nome è
  censurato o il numero è nascosto, anche `contact` si toglie. Il link al contatto nel pannello
  compare solo con `Contacts: Lettura`.
- L'esportazione CSV del registro porta il nome nella colonna «Nome chiamante»/«Nome chiamato»
  di oggi; nessuna colonna nuova.

## 12. REST

Tutte con il prefisso del tenant e `RequiredPermission` sul modulo `Contacts`.

| Metodo e percorso | Permesso | Note |
|---|---|---|
| `GET /{t}/contacts?q=&page=` | `Elenco` | voci con `id`, `label`, nomi, azienda, numeri (`type`, `number`) |
| `GET /{t}/contacts/{id}` | `Lettura` | tutto, con `numbers[].e164` calcolato, `created_at`, `updated_at` |
| `POST /{t}/contacts` | `Scrittura` | 201 con il contatto e `duplicates: [{id, label, number}]` |
| `PUT /{t}/contacts/{id}` | `Scrittura` | campo assente = resta; `""` o `[]` = svuota; 200 con `duplicates` |
| `DELETE /{t}/contacts/{id}` | `Scrittura` | 204, 404 |
| `POST /{t}/contacts/delete` | `Scrittura` | `{"ids": […]}` fino a 1000; 200 `{deleted}` |
| `GET /{t}/contacts/lookup?number=` | `Elenco` | `{keys, match: {id, label} \| null, name}`: che nome avrebbe il numero |
| `GET /{t}/contacts/export?q=` | `Lettura` | CSV (§14.1), `Content-Disposition: attachment; filename="rubrica-<slug>-<AAAAMMGG>.csv"` |
| `POST /{t}/contacts/import?mode=aggiungi\|sostituisci&dry_run=true\|false` | `Scrittura` | corpo: il file CSV (`text/csv`, al massimo 5 MiB, 413 oltre) |
| `GET /{t}/contacts/settings` | `Lettura` | `{caller_name, lookup: {active, hits, misses, refused, errors, last_hit}}` |
| `PUT /{t}/contacts/settings` | `Scrittura` | `{caller_name}` |

- Errori di validazione: 422 con `field` e messaggio; un id non valido: 404.
- `lookup` serve al pannello («Prova un numero») e alla prova end-to-end; non scrive l'audit.
- Importazione: 200 `{created, updated, deleted, warnings, errors: []}` con `dry_run` o senza
  errori; 422 con `errors: [{row, column, message}]` (al massimo 100, più `more: N`) se c'è un
  errore, e allora nulla è scritto.
- Il listener interno (§9.1) non è una rotta REST del pannello e non compare nelle dichiarazioni
  dei permessi.

## 13. Pannello web (solo componenti rust-ui, a tutta larghezza)

- **Voce «Rubrica»** nella barra del tenant, dopo «Telefoni», con `Contacts: Elenco`.
- **Pagina «Rubrica»** (`/{t}/admin/contacts`), Tabs:
  - «Contatti»: Input di ricerca (con attesa di 300 ms), Data Grid (Nome, Azienda, Numeri con
    Badge del tipo, Email solo con `Lettura`), paginazione, selezione multipla con Button
    «Cancella selezionati» e AlertDialog; Button «Nuovo contatto».
  - «Importa ed esporta»: scelta del file (lo stesso schema dell'audio: richiesta XHR alla REST),
    RadioGroup «Aggiungi» / «Sostituisci la rubrica», Button «Anteprima» con il riepilogo e la
    Table degli errori per riga (Alert), Button «Importa» (con AlertDialog per «Sostituisci»
    che dice quanti contatti saranno tolti); Button «Esporta» (link alla REST, con la ricerca
    corrente se c'è).
  - «Impostazioni»: RadioGroup «Nome del chiamante» (Sempre dalla rubrica, Solo se il provider
    non lo manda, Mai) con la spiegazione; Card con lo stato della ricerca (attiva o no,
    contatori, ultima ricerca); Input e Button «Prova un numero» con il nome risultante e il
    contatto trovato.
- **Form del contatto** (`/{t}/admin/contacts/new`, `/{t}/admin/contacts/{id}`): Input per nome,
  cognome, azienda, email; Textarea per le note; righe dei numeri con Select del tipo, Input del
  numero e Button «Togli», Button «Aggiungi numero» (fino a 8); dopo il salvataggio, Alert con i
  duplicati e il link ai contatti; Button «Cancella» con AlertDialog.
- **Registro chiamate**: il nome esterno con un link al contatto quando c'è `contact` e
  l'utente ha `Contacts: Lettura`.
- Testi in `crates/yggdrasil-ui/src/contacts.rs` (modulo nuovo); ogni messaggio che arriva al
  browser in `MANAGE_MESSAGES`. Screenshot chiaro e scuro, a 1440 e a 390.

## 14. CSV

### 14.1 Esportazione

- UTF-8 con BOM, separatore `;`, fine riga CRLF, `csv_field` del registro (stessa protezione
  dalle formule), ordine `sort_key`.
- Colonne: `ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note`. Più numeri
  dello stesso tipo nella stessa cella separati da `, ` (un numero valido non contiene la
  virgola). Le note mantengono gli a capo (fra virgolette).
- Con `q` si esportano i contatti della ricerca.

### 14.2 Importazione

- **Codifica**: UTF-8 (BOM facoltativo, tolto); se il file non è UTF-8 valido si legge come
  Windows-1252 (`encoding_rs`), con un avviso **[scelta mia]**.
- **Separatore**: `;`, `,` o tabulazione, quello che compare più volte nella riga
  d'intestazione.
- **Intestazione obbligatoria**, colonne in qualunque ordine, nomi senza maiuscole né accenti,
  con sinonimi: `ID`; `Nome`/`First name`; `Cognome`/`Last name`; `Azienda`/`Società`/
  `Company`; `Email`/`E-mail`; `Ufficio`/`Telefono`/`Lavoro`/`Work`; `Cellulare`/`Mobile`;
  `Casa`/`Home`; `Fax`; `Altro`/`Other`; `Note`/`Notes`. Una colonna sconosciuta è un avviso,
  una colonna ripetuta un errore.
- **Apostrofo**: una cella che comincia con `'` seguito da `=`, `+`, `-`, `@`, tabulazione o
  ritorno a capo perde l'apostrofo (l'inverso dell'esportazione, così `'+39…` torna `+39…`).
- **Righe**: le righe vuote si saltano; ogni riga è validata come un contatto (§7.3); i numeri
  di una cella si separano su `,` e `;` già tolti dal lettore; un errore porta la riga del file
  (l'intestazione è la riga 1), la colonna e il messaggio, mai il valore.
- **ID**: in «aggiungi», una riga con l'ID di un contatto esistente lo aggiorna (tutti i campi
  dal file), senza ID crea, un ID sconosciuto o ripetuto nel file è un errore. In «sostituisci»,
  gli ID esistenti si aggiornano, le righe senza ID si creano e i contatti non presenti nel file
  si tolgono. Anche in «sostituisci» un ID sconosciuto o ripetuto nel file è un errore di riga.
- **Limiti**: 5 MiB, 20 000 righe di dati, e il totale dopo l'importazione entro `MAX_CONTACTS`.
- **Lettore**: crate `csv` 1.4 (1.4.0, Unlicense OR MIT) (virgolette, a capo nelle celle), con `flexible(true)` e il
  controllo del numero di colonne fatto da noi per dare l'errore di riga **[scelta mia]**.
- Un file con la sola intestazione: 422 «Il file non contiene contatti».

## 15. TUI

- Vista «Rubrica» nella barra del tenant con `Contacts: Elenco`: elenco con ricerca e pagine,
  dettaglio e form (numeri con tipo), cancellazione con conferma.
- «Importa»: nome del file nella cartella `/srv/yggdrasil-import/<slug>/` (come l'audio), modo,
  anteprima con gli errori per riga, conferma; «Esporta»: scrive
  `rubrica-<AAAAMMGG-hhmmss>.csv` in `/var/lib/yggdrasil/exports/<slug>/` (cartella `0700` dell'utente di servizio, l'unica scrivibile anche con `ProtectSystem=strict`) con permessi `0600` e mostra il percorso completo
  **[scelta mia]**.
- «Impostazioni»: nome del chiamante e stato della ricerca; «Prova un numero».
- Operazioni nuove del canale: `contacts_list`, `contact_get`, `contact_save`,
  `contact_delete`, `contacts_delete`, `contact_lookup`, `contacts_import_path`,
  `contacts_export_path`, `contacts_settings_get`, `contacts_settings_set`; stessi servizi,
  permessi e messaggi della REST.

## 16. Audit e `check-security`

- Tenant: `contact.create`, `contact.update`, `contact.delete` (oggetto: l'id),
  `contacts.delete` (oggetto: il numero di contatti), `contacts.import` (oggetto: modo e
  conteggi, per esempio `aggiungi: 120 nuovi, 3 aggiornati`), `contacts.export` (oggetto: righe
  e `con filtro`/`tutta`), `contacts.settings` (oggetto: il valore di `caller_name`). Mai nomi,
  numeri, email o note. L'anteprima e `lookup` non scrivono l'audit.
- **Nessun controllo nuovo in `check-security`** **[scelta mia]**: il listener è su loopback per
  costruzione e la sua chiave vive solo in memoria; lo stato della ricerca si vede nella scheda
  «Impostazioni» della rubrica. Il numero 18 resta libero.

## 17. Sicurezza e riservatezza

- Log: il servizio e il listener non scrivono mai nomi, numeri, email o note dei contatti; gli
  errori citano tenant e id.
- Dialplan: lo slug e la destinazione nel `Gosub` sono già validati dal generatore; il numero e
  il nome del canale entrano nella URL solo con `URIENCODE`; il nome che torna è già ripulito
  dal server e si usa solo in `Set(CALLERID(name)=…)`.
- CSV: esportazione con `csv_field`; importazione senza esecuzione di nulla.
- Listener: solo `127.0.0.1`, chiave, nessun dato oltre al nome mostrato, risposta uguale per
  «nessun contatto» e «tenant inesistente».
- ACL: `Elenco` vede nomi, azienda e numeri (serve a chi telefona); `Lettura` aggiunge email,
  note, dettaglio ed esportazione; `Scrittura` modifica, importa e cambia le impostazioni.

## 18. Documenti

- `README.md` e `packaging/README.md`: «Rubrica» (campi, limiti, CSV con colonne e codifiche,
  importazione dalla TUI, nome del chiamante e opzioni, normalizzazione e Paese del tenant,
  listener interno su loopback e cosa succede se il servizio è fermo, verbosità di Asterisk da
  non alzare a 3 o più in produzione perché mostrerebbe la chiave).
- `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

## 19. Prova end-to-end: sezione 16t

Nuova sezione `16t` di `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, dopo la «16o (fine)» e prima dei controlli finali sui permessi dei file:
indipendente dal provisioning. Usa il container SIPp del provider (chiamate in entrata dal
trunk) e un UAS SIPp per gli interni nuovi **176** e **177**, con le rotte in entrata
`ct16t` (DID `0612000176` → 176) e `ct16t2` (DID `0612000177` → 177); il Task 9 verifica che
numeri, DID e nomi siano liberi. L'UAS registra la riga `From` dell'INVITE ricevuto.

**Casi.**
1. **Seed e permessi.** Dopo l'avvio sul database dei pezzi precedenti `tenant-admin` ha
   `Contacts: Scrittura`, `privacy-admin` `Nessuno`, versione del seed 8. Utente con
   `Contacts: Elenco`: elenco 200 senza `email` e `notes`, dettaglio 403, `POST` 403; senza il
   modulo: 403 anche sull'elenco.
2. **CRUD.** Creazione di «Mario Rossi» con `ufficio 02 1234567` e `cellulare +39 333 1234567`:
   201, `e164` calcolati; `PUT` con il solo `notes`: i numeri restano; 422 senza nome né
   azienda, con un numero `12a`, con 9 numeri, con un'email senza `@`, con un carattere di
   controllo; `DELETE` 204 poi 404.
3. **Ricerca.** «nicolo» trova «Nicolò D'Amico»; «acme rossi» (AND) trova solo Rossi di Acme;
   «1234567» trova per cifre; `total` e pagine corrette con 120 contatti importati.
4. **Anteprima e tutto o niente.** File con BOM e `;` con una riga senza nome e una con un
   numero non valido: 422 con le righe 3 e 7 e le colonne, nessun contatto scritto; lo stesso
   file con `dry_run`: stessi errori.
5. **Importazione «aggiungi».** File Windows-1252 con `,` e accenti: 120 creati, avviso di
   codifica, nomi accentati corretti nel dettaglio; una riga con l'ID di un contatto esistente lo
   aggiorna; un ID sconosciuto è un errore.
6. **Esportazione e ritorno.** CSV con BOM, `;`, `'+39…` nei numeri, `'=…` per un'azienda
   `=HYPERLINK(…)`; importato in «sostituisci» con `dry_run`: 0 creati, 0 tolti, 0 errori; i
   contatti restano identici dopo l'importazione vera.
7. **«Sostituisci».** Un file con 10 contatti (3 con ID esistenti): 3 aggiornati, 7 creati, gli
   altri tolti; audit `contacts.import` con i conteggi.
8. **Limiti.** File oltre 5 MiB: 413; file con la sola intestazione: 422.
9. **Nome in entrata, forma nazionale.** Il provider chiama `0612000176` da `021234567` senza
   nome: l'INVITE a 176 ha `From: "Mario Rossi"`; il tempo fra l'INVITE al PBX e quello a 176
   resta sotto 1 s. Con una regola d'orario attiva che porta `0612000176` a 177, il nome arriva a
   177, il listener riceve una sola richiesta con `d=extension:177` (non `extension:176`) e una
   sola intestazione `X-Ygg-Key`.
10. **Forme internazionali.** Da `+39021234567`, `0039021234567` e `39021234567`: stesso nome.
11. **Opzione.** Il provider manda `"Centralino ACME"`: con `sempre` arriva «Mario Rossi», con
    `se_manca` «Centralino ACME», con `mai` «Centralino ACME» e `extensions.conf` senza
    `tenant-<slug>-cnam`.
12. **Numero sconosciuto.** Da un numero non in rubrica arriva il nome del provider (o nessuno).
13. **Duplicati.** Due contatti di «Acme Spa» con lo stesso numero: arriva «Acme Spa»; due
    contatti di aziende diverse: arriva quello creato per primo; il `POST` del secondo ha
    `duplicates`.
14. **Caratteri.** Un contatto «Nicolò D'Amico» arriva intatto in UTF-8; un contatto
    `${SHELL(id)}"; <x>` arriva ripulito e nessun comando gira (nessun file creato dal comando
    di prova).
15. **Guasto.** `YGG_LOOKUP` impostata via ARI su una porta chiusa: la chiamata arriva a 176
    entro 2 s con il nome del provider; entro 30 s il servizio la riscrive e il nome torna.
16. **Listener.** `ss -ltn` mostra il listener solo su `127.0.0.1`; una richiesta senza chiave o
    con la chiave sbagliata riceve 403 a corpo vuoto.
17. **Configurazione invariata.** Prima del primo contatto del tenant, dopo il primo e dopo
    l'ultimo cancellato: `extensions.conf` ha il context e il `Gosub` solo nel secondo stato; il
    terzo ha lo stesso SHA-256 del primo.
18. **Registro chiamate.** Il record del caso 9 ha `caller.name = "Mario Rossi"` e
    `caller.contact`; una chiamata in uscita verso il cellulare di Rossi ha `callee.name`; per
    l'utente del registro senza `PersonalData` nome e `contact` sono censurati; l'esportazione
    CSV del registro ha il nome.
19. **Paese del tenant.** Con `default_country` portato a `CH` il numero d'ufficio di Rossi
    (scritto `02 1234567`) cambia chiave: `lookup` di `+39021234567` non trova più Rossi, quello
    di `+4121234567` sì; riportato a `IT`, `+39021234567` lo trova di nuovo.
20. **Isolamento.** Lo stesso chiamante verso un DID del tenant `beta` non riceve il nome di
    `acme`; `lookup` del tenant `beta` non vede i contatti di `acme`.
21. **Pannello e TUI.** `/{t}/admin/contacts` e il form 200 con i testi attesi, 403 senza modulo;
    `yggdrasil tui --raw` con `contacts_list` e `contacts_import_path` (anteprima dalla
    cartella di importazione) dà il JSON atteso; `contacts_export_path` scrive un file `0600`.
22. **Backup.** Un backup manuale contiene `contacts` e il documento `contacts` di
    `tenant_settings`; il ripristino del tenant riporta i contatti e il caso 9 dà ancora il nome.
23. **Riservatezza.** Nel log del servizio, in `audit_log` e nel log di Asterisk (verbosità
    predefinita) non compaiono i nomi, i numeri e le email dei contatti di prova né la chiave del
    listener; nessun URL del listener nel log di Asterisk contiene un nome; l'audit ha le azioni
    di §16.

Limite dichiarato: nessun telefono fisico; il nome si legge nell'INVITE ricevuto dall'UAS.

## 20. Task 1: verifiche prima di costruire

**Chiuso**: esito e vincoli in `docs/progress/tasks/2026-12-07-prova-rubrica.md`; i vincoli che
cambiano questa spec sono già scritti nelle sezioni 9, 11, 14 e 22. Il testo sotto resta quello
delle domande.

Su un container con l'Asterisk 22.11 della release (come `packaging/test/sipp/spike-security`),
cartella nuova `packaging/test/sipp/spike-contacts/` con un server HTTP di prova in python3 (che
registra le richieste e può rispondere subito, lento o mai). Ogni risposta con l'evidenza
(comando, uscita) in `docs/progress/tasks/2026-12-07-prova-rubrica.md`.

1. **Moduli**: `func_curl`, `res_curl` e `func_uri` (`URIENCODE`) caricati nell'artefatto
   (`module show like curl`, `like uri`).
2. **Tempi**: con 100 chiamate SIPp verso un DID con il `Gosub` di prova, latenza aggiunta di
   `CURL()` verso `127.0.0.1` (mediana e 95° percentile).
3. **Timeout**: nomi e unità delle opzioni di `CURLOPT` per il tempo di connessione e totale
   (secondi o millisecondi); comportamento con la porta chiusa, con un server che non risponde
   mai e con un 403 o un 500 (che cosa restituisce `CURL()`, serve `failonerror`?).
4. **Chiave**: `CURLOPT(httpheader)` esiste in 22.11? Un errore di `CURL()` scrive l'URL nel log
   di Asterisk (quindi una chiave nel percorso finirebbe nel log)?
5. **Globali**: una variabile scritta con `POST /asterisk/variable` sopravvive a
   `module reload pbx_config` e alla ricarica fatta dal supervisore? Che cosa succede al riavvio
   di Asterisk?
6. **Nome**: `Set(CALLERID(name)=…)` con accenti UTF-8, apostrofo, `&`, `/`, parentesi arriva
   intatto nel `From` dell'INVITE verso l'interno; lunghezza massima; il nome mandato dal provider
   (`From` e `P-Asserted-Identity`) si legge in `CALLERID(name)` prima del `Gosub`.
7. **Destinazioni**: il nome impostato prima di `Queue()`, del ring group e del follow-me arriva
   ai telefoni dei membri; il collettore del registro vede il nome cambiato (informativo: il
   registro risolve comunque da sé, §11).
8. **Rust**: crate `csv` 1.x (data di pubblicazione più vecchia di due settimane, licenza);
   `encoding_rs` e `unicode-normalization` come dipendenze dirette alle versioni del
   `Cargo.lock`.

Una risposta che contraddice questa spec va scritta in fondo al documento sotto «Vincoli per i
task successivi», con la correzione e il task che la applica. Se `CURL()` non rispetta un tempo
massimo di 2 s o non c'è modo di tenere la chiave fuori dai log, ci si ferma e si chiede (§6.1).

## 21. Lasciato a chi costruisce

- La forma esatta dei tipi Rust, purché rispetti i nomi e i valori JSON di §7 e §12.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano, senza dati del contatto e in `MANAGE_MESSAGES`
  quelli del web.
- Nulla della subroutine `tenant-{slug}-cnam`: la forma è fissata in §9.2 dalle prove del Task 1.

## 22. Scelte prese in autonomia

1. Ruling: nome del chiamante cercato al momento della chiamata con `CURL()` verso un listener
   del servizio su `127.0.0.1`, non dialplan generato né AstDB — normalizzazione unica in Rust,
   nome sempre attuale, nessuna rigenerazione per contatto e spazio per i contatti personali del
   pezzo 7 — costo: un listener nuovo e una richiesta locale per chiamata in entrata. Il Task 1
   l'ha confermato (latenza, timeout, chiave fuori dai log), quindi il ripiego sul dialplan
   generato non serve.
2. Ruling: la ricerca non blocca mai la chiamata: variabile globale vuota, porta chiusa, timeout
   di 1 s, risposta vuota dopo 500 ms lato server — una rubrica non vale una chiamata persa —
   costo: con il servizio lento il telefono squilla fino a 1 s più tardi.
3. Ruling: context `tenant-{slug}-cnam` e `Gosub` solo per i tenant con almeno un contatto e
   l'opzione diversa da `mai`; rigenerazione solo al passaggio da zero a uno e viceversa — gli
   snapshot e i tenant di oggi restano identici e le modifiche ai contatti non ricaricano
   Asterisk — costo: due stati della generazione da provare.
4. Ruling: indirizzo e chiave del listener come variabili globali scritte via ARI all'avvio, a
   ogni connessione e ogni 30 s (prima la chiave, poi l'indirizzo), porta scelta dal sistema,
   chiave solo in memoria e solo nell'intestazione `X-Ygg-Key` — niente segreti su disco, in un
   URL o in un `WARNING` di `func_curl` — costo: fino a 30 s senza nomi dopo un riavvio di
   Asterisk se l'evento di connessione arriva tardi; con la verbosità 3 o più la chiave compare
   nel log di Asterisk.
5. Ruling: opzione `caller_name` del tenant con `sempre` (predefinito), `se_manca`, `mai` — il
   nome del provider è spesso vuoto o il numero, ma alcuni lo vogliono tenere — costo: un'opzione
   in più da spiegare.
6. Ruling: normalizzazione unica `number_key` (E.164 o `#`+cifre) con il Paese del tenant, e
   `lookup_keys` che prova anche `+<cifre>` per i numeri di 8+ cifre senza prefisso — stessa
   regola per salvataggio, telefono, registro e ricerca — costo: al cambio del Paese tutte le
   chiavi si ricalcolano.
7. Ruling: numeri duplicati ammessi con un avviso; con più contatti vince l'azienda comune,
   altrimenti il contatto più vecchio — il centralino aziendale su più persone è il caso
   normale — costo: un duplicato fra aziende diverse mostra un nome solo.
8. Ruling: nome mostrato `nome cognome`, altrimenti l'azienda, ripulito e lungo al massimo 50
   caratteri — è quello che un telefono riesce a mostrare e che il dialplan accetta senza rischi —
   costo: niente azienda accanto alla persona.
9. Ruling: 20 000 contatti per tenant, 8 numeri per contatto, controllo del limite non atomico —
   coprono un'azienda media e restano piccoli per la ricerca per sottostringa e per la
   directory dei telefoni — costo: due scritture concorrenti possono superare il limite di poco.
10. Ruling: ricerca per sottostringa su testi ripiegati (minuscole, senza accenti) e sulle cifre
    dei numeri, nessun indice di testo — gli indici di testo di MongoDB lavorano per parole e
    radici, non trovano «ross» in «Rossi» — costo: scansione della collezione (sotto i 50 ms a
    20 000 contatti).
11. Ruling: valori serde in italiano per tipi di numero, opzione e modo d'importazione — come la
    cifratura del pezzo 4 — costo: valori italiani accanto a nomi di campo inglesi nel JSON.
12. Ruling: il nome nel registro si fissa alla scrittura del record e usa la rubrica anche con
    `mai` — il registro è una prova storica; rinominare un contatto non riscrive il passato —
    costo: i record precedenti alla rubrica restano senza nome.
13. Ruling: `Party.contact` con l'id del contatto, tolto quando il nome è censurato — collega il
    registro al contatto senza rivelare a chi non vede i nomi — costo: un campo in più nei record.
14. Ruling: importazione tutto o niente con anteprima, «aggiungi» o «sostituisci», ID per gli
    aggiornamenti — niente rubriche a metà e un file esportato si può reimportare — costo: un file
    con un solo errore va corretto prima di entrare.
15. Ruling: «sostituisci» toglie i contatti mancanti solo dopo aver scritto gli altri — senza
    transazioni un guasto a metà lascia contatti in più, mai una rubrica vuota — costo: per un
    momento i lettori vedono vecchi e nuovi insieme.
16. Ruling: CSV con colonne per tipo e più numeri dello stesso tipo separati da virgola, UTF-8 o
    Windows-1252, separatore riconosciuto dall'intestazione, sinonimi inglesi — si apre e si
    salva con Excel in italiano senza passaggi — costo: i formati di Google, Outlook e vCard
    aspettano il backlog.
17. Ruling: l'importazione toglie l'apostrofo davanti a `=`, `+`, `-`, `@` — è l'inverso della
    protezione dell'esportazione, e senza i numeri `+39` tornerebbero con l'apostrofo — costo:
    un nome che comincia davvero con `'=` perde l'apostrofo.
18. Ruling: crate `csv` 1.4 per la lettura, `encoding_rs` e `unicode-normalization` come
    dipendenze dirette — un lettore RFC 4180 scritto a mano sbaglia le virgolette e gli a capo;
    gli altri due sono già nel `Cargo.lock` — costo: una dipendenza nuova.
19. Ruling: collezione `contacts` per la rubrica condivisa e, nel pezzo 7, una collezione propria
    per i personali, con tipi e funzioni comuni — un filtro dimenticato non può mostrare i
    contatti personali — costo: due collezioni da classificare nel backup.
20. Ruling: impostazioni della rubrica in un documento a sé di `tenant_settings` — un `PUT` delle
    impostazioni generali non le può azzerare e il backup le copre già — costo: due letture per
    chi le vuole entrambe.
21. Ruling: modulo `Contacts` con `Elenco` = nomi, azienda e numeri; `Lettura` = email, note,
    dettaglio ed esportazione; `Scrittura` = modifiche, importazione e impostazioni; seed 8 con
    `Scrittura` a `tenant-admin` e `Nessuno` a `privacy-admin` — come i moduli precedenti, e chi
    deve solo telefonare non vede le note — costo: i ruoli personalizzati vanno aggiornati a mano.
22. Ruling: la rubrica non richiede `PersonalData`; il registro continua a censurare i nomi
    secondo `PersonalData` — chi ha la rubrica l'ha avuta in modo esplicito — costo: un utente
    può vedere nella rubrica un nome che nel registro vede censurato.
23. Ruling: nessun nome sulle chiamate interne né sul telefono di chi chiama in uscita; solo il
    registro per le uscite — fra interni c'è già il nome dell'interno, e il telefono mostra quello
    che ha composto — costo: chi chiama un contatto non vede il nome sul display.
24. Ruling: nessun controllo nuovo in `check-security` — il listener su loopback con chiave in
    memoria è sicuro per costruzione; lo stato si vede nella rubrica — costo: un listener che non
    parte si nota solo nella scheda «Impostazioni» e nel log.
25. Ruling: dalla TUI importazione ed esportazione nella cartella `/srv/yggdrasil-import/<slug>/`
    — è il canale già usato per l'audio, il file non viaggia nel socket — costo: serve la shell
    sul server per mettere o prendere il file.
26. Ruling: rekey dei contatti dentro il salvataggio delle impostazioni del tenant, prima della
    risposta — l'utente non vede mai chiavi del Paese vecchio — costo: il salvataggio delle
    impostazioni può durare un paio di secondi con una rubrica piena.
27. Ruling: prova 16t indipendente dal provisioning, dopo la «16o (fine)», con interni 176-177 e
    DID propri — la rubrica non usa né TLS né telefoni provisionati — costo: numeri da verificare
    liberi rispetto alle sezioni precedenti.
28. Ruling: nessuna ADR nuova — il listener interno sta nel binario unico, senza container né
    servizi esterni — costo: se il Task 1 trova che serve un modulo di Asterisk nuovo, ci si ferma
    e si chiede (kickoff §16).
29. Ruling: un `Gosub` per ramo di destinazione (predefinita e ogni regola d'orario) con la
    destinazione vera come argomento, e la guardia di canale `YGG_CNAM` in testa alla subroutine
    — ogni chiamata fa una sola `CURL()` (`CURLOPT(httpheader)` si accumula sul canale) e il
    pezzo 7 riceve la destinazione giusta senza spostare i `Gosub` né riscrivere gli snapshot di
    questo pezzo — costo: un `Gosub` per ramo invece di uno per rotta nel testo generato.
30. Ruling: `CURLOPT(failurecodes)` per 4xx e 5xx, 403 a corpo vuoto e risposta con
    `Content-Length` in una sola scrittura — `CURL()` restituisce il corpo anche negli errori e
    usa un corpo parziale allo scadere del tempo — costo: la lista dei codici è un'**[ASSUNZIONE]**
    oltre `403,500`, da confermare nella 16t.
31. Ruling: il nome di una parte esterna nel registro viene solo dalla ricerca del registro o
    dal canale alla prima apparizione, mai dagli eventi dopo il `Gosub` — il registro non dipende
    dal listener e, nel pezzo 7, non riceve nomi personali — costo: senza contatto condiviso il
    registro mostra il nome del provider anche se il telefono ne ha visto un altro.
