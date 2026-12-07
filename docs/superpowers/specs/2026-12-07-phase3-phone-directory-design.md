# Directory per i telefoni (Fase 3, pezzo 8) — spec

Data: 2026-12-07. Catalogo: §7, riga «Directory provisioning verso i telefoni»
(`docs/feature-catalog.md`); roadmap Fase 3, pezzo 8 (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`, «Pezzo 8 — Directory per i
telefoni»). Parte da `develop` a `794d0bf`, branch `feat/phase3-phone-directory`. Questo pezzo
**chiude la Fase 3**.

I pezzi precedenti non ancora in `develop` vanno uniti prima di questo, nell'ordine:
- pezzo 4, `feat/phase3-sip-tls` (spec `2026-12-05-phase3-sip-tls-design.md`): migrazione del
  tenant 16, controllo 16, `PhoneProfile::needs_secure_channel()`, 403 `SECURE_CONFIG_REFUSED`
  per una configurazione cifrata richiesta in chiaro, sezione 16r;
- pezzo 5, `feat/phase3-tftp-pnp` (spec `2026-12-07-phase3-tftp-pnp-design.md`): migrazione 17,
  controllo 17, `decide` spostata in `crates/yggdrasil-server/src/provisioning/fetch.rs` con
  `Channel::{Https, Http, Tftp}`, `FetchScheme::Tftp`, sezione 16s; il Plug-and-Play è passato
  alla Fase 11 per decisione dell'utente;
- pezzo 6, `feat/phase3-contacts` (spec `2026-12-07-phase3-contacts-design.md`, prova
  `docs/progress/tasks/2026-12-07-prova-rubrica.md`): migrazione 18, seed delle ACL 8, modulo
  `Contacts`, `ContactStore`, `fold`, ricerca, `number_key`, sezione 16t;
- pezzo 7, `feat/phase3-personal-contacts` (spec `2026-12-07-phase3-personal-contacts-design.md`):
  migrazione 19, `Extension.user_id`, `personal::linked_user`, `ContactStore::personal(db,
  owner).directory(limit, q)`, `personal_settings`, `SelfRoute`, pagina «I miei contatti»,
  sezione 16u.

Questo pezzo usa la migrazione del tenant **20** e la sezione **16v** della prova. **Non cambia
il seed delle ACL** (resta alla versione 8: tutto sta nel modulo `Phones`) e **non aggiunge
controlli a `check-security`**.

L'utente ha chiesto di procedere in autonomia. Le scelte che le fonti non fissano sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`. I formati dei produttori vengono dalla
sola documentazione, senza hardware: ogni dettaglio non confermato da una fonte è segnato
**[ASSUNZIONE]** e il Task 1 (§20) lo verifica sulla documentazione ufficiale prima di
costruire.

## 1. Perché

I pezzi 6 e 7 hanno dato al tenant una rubrica condivisa e a ogni utente i suoi contatti, ma
solo nel pannello e nel nome del chiamante. Chi sta al telefono vuole cercare «Bianchi» e
chiamarlo dal telefono, senza ricopiare il numero dal browser. Kalliope e FreePBX (modulo
«Phonebook» ed EndPoint Manager) servono ai telefoni una rubrica remota nei formati dei
produttori; senza, la rubrica del centralino resta lontana dal posto dove serve. Con questo
pezzo la Fase 3 è completa: il telefono si configura da solo, si registra cifrato e mostra
interni, rubrica e contatti personali.

## 2. Obiettivi

1. **Directory servita dal server di provisioning**, con lo stesso token del tenant e lo stesso
   MAC in inventario della configurazione, sulle stesse regole di canale (HTTPS, HTTP in chiaro
   solo dalle reti fidate, reti del tenant, firewall, `prov_scan`, limitatore).
2. **Formati**: Yealink (rubrica remota XML), Snom (tbook e minibrowser), Grandstream (rubrica
   XML), Fanvil (rubrica remota XML), Poly (rubrica locale `<mac>-directory.xml`) e un **JSON
   generico documentato**.
3. **Contenuto** in tre elenchi: **interni** del tenant, **rubrica** condivisa, **contatti
   personali** dell'utente legato all'interno della linea 1 del telefono, con le regole di
   riservatezza di §8.
4. **Ricerca remota** dove il telefono la supporta (Yealink, Snom, JSON), **limite di voci**
   per tenant e per formato, **paginazione** dove serve (minibrowser Snom, JSON).
5. **Tasto «Rubrica»** nel catalogo dei tasti del pezzo 2 e **variabili** `directory` nei
   template personalizzati del pezzo 3; i file generati scrivono gli URL della directory.
6. **Accesso registrato sul telefono**: ultimo scaricamento della directory sul documento del
   telefono, visibile nel pannello e nella TUI; ultimo scaricamento dei propri contatti visibile
   al solo utente.
7. **Impostazioni del tenant** («Rubrica sui telefoni») da REST, pannello e TUI; scelta
   personale «Mostra i miei contatti sul telefono» nella pagina «I miei contatti».
8. **Prova end-to-end 16v** su debian-12 e alpine-3.22, e la verifica dei criteri d'uscita
   della Fase 3 (§23).

## 3. Non obiettivi (questo pezzo)

- **Gigaset** (basi DECT N-series): la rubrica online Gigaset ha un formato e un protocollo suoi
  non richiesti dalla scomposizione; backlog della Fase 11 **[scelta mia]**. I modelli DECT
  Yealink (W-series) usano invece il formato Yealink.
- **LDAP**: molti telefoni cercano in LDAP; un server LDAP nel binario è fuori dalla fase.
- **Ricerca del nome del chiamante fatta dal telefono** nella rubrica remota: il nome arriva già
  da Asterisk (pezzi 6 e 7); la ricerca del telefono a ogni chiamata raddoppierebbe le
  richieste e darebbe nomi diversi da quelli del registro **[scelta mia]**.
- **Modifiche dal telefono**: la directory è in sola lettura; un `PUT` di Poly o una modifica
  locale non tornano al centralino.
- **Contatti personali sulle postazioni condivise** (§8.4): backlog.
- **Presenza e BLF nella directory** (stato dell'interno accanto al nome): Web CTI, Fase 4.
- **Directory via TFTP**: mai (§7.6).
- **Telefoni fisici**: nessuno nella prova; la prova legge i file come li leggerebbe il
  telefono e li valida contro gli esempi del Task 1.

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Contatti personali su un canale in chiaro** (HTTP o TFTP), anche dalle reti fidate.
- **Contatti personali di un utente che non li ha concessi**: la scelta è dell'utente, spenta
  di predefinito (§8.2).
- **Contatti personali del vicino**: l'elenco «personali» di un telefono contiene solo i
  contatti dell'utente legato all'interno della **linea 1** di **quel** telefono, letti con
  `ContactStore::personal(db, owner)` e mai con un filtro scritto a mano.
- **La directory senza il MAC**: nessun file di directory si serve con il solo token (niente
  directory «comune» per modello), perché contiene dati delle persone.
- **Token nei log o nelle anteprime**: ogni URL della directory nei file generati passa dal
  mascheramento dell'anteprima (`masked_profile`) e dei log (`masked_path`).
- **Il testo cercato nei log, nell'audit o nel documento del telefono**: la query è un dato
  personale.
- **File di configurazione cambiati per chi non usa la directory**: con la directory spenta
  (predefinito) ogni file generato resta identico byte per byte a quello del pezzo 7.
- **XML rotto da un nome ostile**: virgolette, `<`, `&`, ritorni a capo e Unicode passano
  dall'escape del formato; un nome non può aggiungere elementi o attributi.
- **Un telefono che rallenta il centralino**: la directory ha un tetto di costruzioni
  contemporanee e un limite per telefono (§9.5); una rubrica di 20 000 contatti non si
  serializza mai intera.

## 5. Stato attuale (da cui si parte)

Verificato sul codice di `develop` a `794d0bf` e sui documenti dei pezzi 4-7.

- **Rotta pubblica** (`crates/yggdrasil-server/src/provisioning/http.rs`, dopo il pezzo 5
  `fetch.rs`): `GET|HEAD /_prov/{token}/{file}`; `decide` nell'ordine: schema (HTTP solo con
  `allow_plain_http` e IP fidato, altrimenti 403 «Provisioning solo in HTTPS»), forma di token
  e nome, indice dei token, tenant attivo, token attuale o in grazia, provisioning effettivo,
  reti del tenant (404 e `last_refused`), nome riconosciuto (`parse_file_name`), firmware, stato
  del firmware Snom, file comune, file con MAC (telefono in inventario e produttore fra i
  candidati del nome), configurazione cifrata in chiaro (pezzo 4: 403
  `SECURE_CONFIG_REFUSED`), file personalizzato. Le risposte negative passano da `refuse`
  (limitatore 60/minuto per IP non fidato, eventi `prov_scan`, telefoni sconosciuti). Le
  risposte positive non sono limitate. Intestazioni `Cache-Control: no-store`,
  `X-Content-Type-Options: nosniff`. `masked_path` nei log. `PublicRoute` dichiarata con
  `inventory::submit!`; il test `public_routes` ne fissa l'insieme.
- **Nomi dei file** (`provisioning/catalog.rs::parse_file_name`): `<mac>-directory.xml` di Poly
  è oggi riconosciuto come `None` (404 senza evento; prova del pezzo 2, vincolo 2): il telefono
  Poly lo chiede già a ogni avvio. `is_valid_file_name`: `^[A-Za-z0-9._-]{1,64}$` senza `..`,
  quindi niente `/` nel segmento `{file}`.
- **Telefono** (`provisioning/model.rs::Phone`): `extension` (linea 1), `extra_lines`,
  `last_fetch {at, ip, file, user_agent, scheme}` scritto al più una volta al minuto
  (`record_fetch`), `last_refused`, `keys`. `PhoneProfile` porta `provisioning_url` con il
  token; `masked_profile` lo maschera per l'anteprima.
- **Generatori** (`yealink.rs`, `snom.rs`, `grandstream.rs`, `fanvil.rs`, `poly.rs`,
  `gigaset.rs`): funzioni pure con snapshot `insta`; Yealink a chiavi, Snom XML `<settings>`,
  Grandstream XML con P-value (`P237` percorso senza schema), Fanvil XML `<sysConf>`, Poly master
  più `<mac>-yggdrasil.cfg`.
- **Tasti** (`provisioning/keys.rs`): `KeyKind::{Line, Blf, Park, SpeedDial, Service}`,
  `KeyAction::{Line, Blf, SpeedDial}`, `KeyWarning::Orphan` per i tasti saltati.
- **Template personalizzati** (pezzo 3, spec §8.3): variabili in sola lettura (`phone`,
  `lines`, `sip`, `provisioning.url`, `keys`, `firmware`, `tenant`, `generated`), escape per
  formato.
- **Interni** (`extension.rs`): `display_name`, `hot_desk`, `occupant`; pezzo 7: `user_id`.
- **Rubrica condivisa** (pezzo 6): `contacts` con `sort_key`, `search`, `numbers[]{type, number,
  key, digits}`, indice `{sort_key: 1, _id: 1}` dichiarato per la directory; ricerca per parole
  in AND su `search` e cifre; `MAX_CONTACTS = 20000`.
- **Contatti personali** (pezzo 7): `ContactStore::personal(db, owner).directory(limit, q)`,
  `personal::linked_user(db, extension)` (solo utenti esistenti), `personal_settings` con
  `caller_name` e spazio per altre scelte; test d'origine `no_raw_personal_collection_access`.
- **Backup**: `phones` e `provisioning` in `TENANT_INCLUDED`.

## 6. Approcci considerati

### 6.1 Forma degli URL

1. **Nomi nel segmento `{file}` esistente** (`dir-<mac>-yealink.xml`): nessuna rotta nuova, ma
   Grandstream compone l'URL della rubrica aggiungendo un nome fisso a un **percorso**
   (`P331`), quindi il MAC deve stare nel percorso; e la directory si confonderebbe con i nomi
   dei file di configurazione.
2. **Rotta nuova** `GET|HEAD /_prov/{token}/dir/{mac}/{name}` con l'eccezione di Poly, che
   chiede la rubrica per nome accanto alla configurazione (`/_prov/{token}/<mac>-directory.xml`).
3. **Rotta con sessione o credenziali per utente**: il telefono non ha una sessione del
   pannello, e le credenziali per utente nel telefono sono lo stesso segreto del token in un
   altro posto (spec del pezzo 1, §6).

**Scelta: 2 [scelta mia]**. Il segmento `dir` non può essere un token (32 caratteri), quindi
la rotta nuova non si sovrappone a `/{token}/{file}`; `firewall::service_of` assegna già tutto
`/_prov/` al servizio `provisioning`.

### 6.2 Un file unico o un elenco per fonte

1. **Un file unico** con interni, personali e rubrica uno dopo l'altro: l'unica forma per i
   produttori che accettano un solo URL (Grandstream, Poly, tbook Snom, Fanvil **[ASSUNZIONE]**).
2. **Un URL per elenco** dove il telefono ne accetta più d'uno (Yealink fino a 5 rubriche remote
   con nome; minibrowser Snom con un menu): il telefono mostra «Interni», «Rubrica» e «I miei
   contatti» separati, il limite vale per elenco e la ricerca su una rubrica grande non scorre
   gli interni.

**Scelta: entrambi, secondo il produttore [scelta mia]** (tabella di §7.2).

### 6.3 Costruire a ogni richiesta o tenere una cache

Un telefono scarica la directory all'avvio, alla risincronizzazione e (Yealink) all'apertura o
ogni `refresh_min`; con il limite di voci e gli indici dei pezzi 6 e 7 una costruzione è una
lettura indicizzata con `limit`. **Scelta: costruzione a ogni richiesta, nessuna cache lato
server [scelta mia]**, con `ETag` sul corpo e `304` per i telefoni che mandano `If-None-Match`
(§9.4). Una cache dovrebbe sapere quando cambiano interni, rubrica e contatti personali di
ciascuno: più codice e un rischio di riservatezza (contatti di un utente rimasti in memoria
dopo che ha spento la scelta).

## 7. Formati, URL e contenuto

### 7.1 Elenchi e voci

Tre elenchi, ciascuno ordinato:
- **`interni`**: ogni interno del tenant, `display_name` e numero; ordine per numero (come le
  pagine degli interni). Le postazioni (`hot_desk`) ci sono: si chiamano come gli altri.
- **`rubrica`**: la rubrica condivisa, in ordine `sort_key, _id`, con `caller_label` come nome
  e fino a 8 numeri con il loro tipo.
- **`personali`**: i contatti personali dell'utente, alle condizioni di §8, stesso ordine e
  stessi campi.

Voce del dominio (`DirectoryEntry`): `list`, `name` (fino a 64 caratteri, senza caratteri di
controllo), `first_name`, `last_name`, `company` (per i formati che li separano),
`numbers: Vec<{type, dial}>` con `type` ∈ `interno`, `ufficio`, `cellulare`, `casa`, `fax`,
`altro`. Una voce senza alcun numero componibile non esce.

**Numero da comporre (`dial`)** **[scelta mia]**, funzione pura
`dial_form(number, country, outside_prefix)`:
- interni: il numero dell'interno, senza prefisso;
- numero con `number_key` E.164 del Paese del tenant: il numero nazionale in sole cifre
  (`+39 02 7654321` → `027654321`);
- altro E.164: `00` seguito dalle cifre (`+33 1 23456789` → `0033123456789`);
- numero breve o non riconosciuto (`#…` nel pezzo 6): le sue cifre;
- poi, solo per i numeri esterni, il `outside_prefix` del tenant (§10.1), per i centralini in
  cui si compone `0` per uscire.
Il motivo: le rotte in uscita della Fase 2 accettano pattern con `_` che non ammettono `+`
(`validation.rs::validate_pattern`); un `+39…` composto dal telefono non troverebbe la rotta.

### 7.2 Tabella degli URL per produttore

Base: `{public_url}/_prov/{token}` (l'URL di provisioning del pezzo 1, quindi il token attuale;
durante la grazia anche il precedente). `{mac}` = 12 cifre minuscole.

| Formato | URL | Contenuto | Ricerca | Paginazione |
|---|---|---|---|---|
| Yealink | `…/dir/{mac}/yealink-{elenco}.xml` (un URL per elenco) | un elenco | `?q=` **[ASSUNZIONE: segnaposto `#SEARCH` nell'URL configurato]** | no |
| Snom tbook | `…/dir/{mac}/snom-tbook.xml` | i tre elenchi uniti | no (locale al telefono) | no |
| Snom minibrowser | `…/dir/{mac}/snom-menu.xml`, `…/dir/{mac}/snom-dir-{elenco}.xml?q=&page=`, `…/dir/{mac}/snom-search-{elenco}.xml` | menu, un elenco, maschera di ricerca | `?q=` | `?page=` |
| Grandstream | `…/dir/{mac}/phonebook.xml` (il telefono aggiunge il nome a `P331`) **[ASSUNZIONE sul nome]** | i tre elenchi uniti, con gruppi | no | no |
| Fanvil | `…/dir/{mac}/fanvil.xml` | i tre elenchi uniti | no | no |
| Poly | `…/<mac>-directory.xml` (nome chiesto dal telefono, rotta esistente) | i tre elenchi uniti | no (locale al telefono) | no |
| JSON | `…/dir/{mac}/directory.json?list=&q=&page=` | un elenco o `tutte` | `?q=` | `?page=` |

- `{elenco}` ∈ `interni`, `rubrica`, `personali`; `list` del JSON ∈ `interni`, `rubrica`,
  `personali`, `tutte` (predefinito).
- Nomi validi: un insieme fisso (`DirectoryFormat::parse(name)`); ogni altro nome sotto `dir/`
  → 404 senza evento (come un nome non riconosciuto).
- **Produttore**: un formato si serve solo al telefono di quel produttore (come il file di
  configurazione: «il file nel formato sbagliato non esce mai»); il JSON a qualunque telefono
  in inventario **[scelta mia]**. Mancata corrispondenza → 404 senza evento.
- `000000000000-directory.xml` (Poly comune) → 404 senza evento: nessuna directory senza MAC
  (anti-obiettivo).
- Parametri: `q` fino a 100 caratteri (oltre: elenco vuoto, 200), `page` da 0 a 999 (oltre o
  malformato: 404 senza evento), parametri sconosciuti ignorati.

### 7.3 Yealink (fissi e DECT W-series)

Elenco **[ASSUNZIONE: formato `YealinkIPPhoneDirectory` con più `Telephone`; attributo `label`
dei firmware recenti]**:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<YealinkIPPhoneDirectory>
  <DirectoryEntry>
    <Name>Studio Bianchi</Name>
    <Telephone label="Ufficio">027654321</Telephone>
    <Telephone label="Cellulare">3331234567</Telephone>
  </DirectoryEntry>
</YealinkIPPhoneDirectory>
```

Chiavi nel `<mac>.cfg`, solo con la directory attiva **[ASSUNZIONE sui nomi, Task 1]**:

```
remote_phonebook.data.1.url = https://pbx.example.it/_prov/<token>/dir/805ec0aa1601/yealink-interni.xml
remote_phonebook.data.1.name = Interni
remote_phonebook.data.2.url = https://pbx.example.it/_prov/<token>/dir/805ec0aa1601/yealink-rubrica.xml?q=#SEARCH
remote_phonebook.data.2.name = Rubrica
remote_phonebook.data.3.url = https://pbx.example.it/_prov/<token>/dir/805ec0aa1601/yealink-personali.xml
remote_phonebook.data.3.name = I miei contatti
features.remote_phonebook.enable = 0
features.remote_phonebook.flash_time = 3600
```

- Un elenco spento dal tenant (§10.1) non ha la sua riga; le righe restano nell'ordine
  interni, rubrica, personali con indici consecutivi da 1.
- La riga «I miei contatti» c'è se la linea 1 del telefono è legata a un utente e il tenant
  ammette i personali, **indipendentemente dalla scelta dell'utente**: così accendere o spegnere
  la scelta non cambia il file di configurazione; con la scelta spenta l'elenco arriva vuoto
  **[scelta mia]**.
- `features.remote_phonebook.enable = 0`: nessuna ricerca del nome a ogni chiamata (§3).
- `flash_time` = `refresh_min × 60` (§10.1) **[ASSUNZIONE sull'unità]**.
- Limite per elenco: `min(max_entries, 1000)` **[ASSUNZIONE sul tetto del telefono]**; con `q`
  al massimo 50 risultati.

### 7.4 Snom

**tbook** (rubrica locale del telefono, sostituita a ogni caricamento) **[ASSUNZIONE: elemento
`<tbook complete="true">` in un file caricato con `<setting-files>`]**:

```xml
<?xml version="1.0" encoding="utf-8"?>
<tbook complete="true">
  <item context="active" type="none" fav="false" mod="false" index="0">
    <name>Studio Bianchi</name>
    <number>027654321</number>
    <number_type>business</number_type>
  </item>
</tbook>
```

- Una voce `item` per **numero** (il tbook ha un numero per voce **[ASSUNZIONE]**), con lo
  stesso nome; `number_type`: `interno` e `ufficio` → `business`, `cellulare` → `mobile`, `casa`
  → `home`, `fax` → `fax`, `altro` → `business` **[ASSUNZIONE sui valori]**; `index` da 0.
- Tetto `min(max_entries, 1000)` voci `item` **[ASSUNZIONE]**, riempite nell'ordine interni,
  personali, rubrica (§7.9).

**Minibrowser**: `snom-menu.xml` è un `SnomIPPhoneMenu` con «Interni», «Rubrica», «I miei
contatti» (solo se l'elenco esiste, come per Yealink) e «Cerca nella rubrica»;
`snom-dir-{elenco}.xml` è un `SnomIPPhoneDirectory` di 20 voci per pagina con un `SoftKeyItem`
«Avanti» verso `?page=N+1` (e `q` ripetuto) se ci sono altre voci; `snom-search-{elenco}.xml` è
un `SnomIPPhoneInput` con `QueryStringParam` `q` verso `snom-dir-{elenco}.xml`
**[ASSUNZIONE: il telefono aggiunge `?q=…` all'URL senza query]**:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<SnomIPPhoneDirectory>
  <Title>Rubrica</Title>
  <DirectoryEntry><Name>Studio Bianchi (Ufficio)</Name><Telephone>027654321</Telephone></DirectoryEntry>
  <SoftKeyItem><Name>F4</Name><Label>Avanti</Label><URL>https://pbx.example.it/_prov/&lt;token&gt;/dir/000413a1b2c3/snom-dir-rubrica.xml?page=1</URL></SoftKeyItem>
</SnomIPPhoneDirectory>
```

Una voce per numero, con il tipo fra parentesi. Nel `<mac>.xml`, con la directory attiva
**[ASSUNZIONE sui nomi, Task 1]**: `<setting-files><file url="…/snom-tbook.xml"/></setting-files>`
e `dkey_directory` = `url …/snom-menu.xml` (il tasto «Rubrica» del telefono apre il menu).

### 7.5 Grandstream (GRP e GXP)

```xml
<?xml version="1.0" encoding="UTF-8"?>
<AddressBook>
  <version>1</version>
  <pbgroup><id>1</id><name>Interni</name></pbgroup>
  <pbgroup><id>2</id><name>I miei contatti</name></pbgroup>
  <pbgroup><id>3</id><name>Rubrica</name></pbgroup>
  <Contact>
    <FirstName>Studio Bianchi</FirstName>
    <LastName></LastName>
    <Phone type="Work"><phonenumber>027654321</phonenumber><accountindex>1</accountindex></Phone>
    <Phone type="Cell"><phonenumber>3331234567</phonenumber><accountindex>1</accountindex></Phone>
    <Group>3</Group>
  </Contact>
</AddressBook>
```

**[ASSUNZIONE: elementi, gruppi e tipi; Task 1]**. Nel `cfg<mac>.xml`: `P330` = 3 (HTTPS) o 1
(HTTP se `public_url` è `http://`), `P331` = `pbx.example.it/_prov/<token>/dir/<mac>` (senza
schema, come `P237`), `P332` = `refresh_min`, più le chiavi di «sostituisci all'importazione»
che il Task 1 trova **[ASSUNZIONE]**. Tetto `min(max_entries, 1000)` **[ASSUNZIONE]**.

### 7.6 Fanvil (X)

```xml
<?xml version="1.0" encoding="UTF-8"?>
<PhoneDirectory>
  <DirectoryEntry>
    <Name>Studio Bianchi</Name>
    <Telephone>027654321</Telephone>
    <Mobile>3331234567</Mobile>
  </DirectoryEntry>
</PhoneDirectory>
```

**[ASSUNZIONE: radice, elementi dei numeri e chiavi della rubrica remota nel `<sysConf>`; il
Task 1 sceglie il formato documentato per i firmware X-U correnti, e se Fanvil accetta più URL
con nome il formato passa a un URL per elenco come Yealink]**. Tetto `min(max_entries, 1000)`.

### 7.7 Poly (VVX ed Edge E)

```xml
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<directory>
  <item_list>
    <item><ln>Bianchi</ln><fn>Studio</fn><ct>027654321</ct></item>
  </item_list>
</directory>
```

- Una `item` per numero; `fn`/`ln` dai campi del contatto, per gli interni `fn` = nome
  visualizzato e `ln` vuoto **[ASSUNZIONE sui campi; Task 1]**.
- Il nome resta quello che il telefono chiede (`<mac>-directory.xml`, rotta esistente): niente
  chiave nel file di configurazione per l'URL. Nel `<mac>-yggdrasil.cfg`, con la directory
  attiva: `feature.directory.enabled="1"` e la sola lettura della rubrica locale
  (`dir.local.readonly="1"`) **[ASSUNZIONE sui nomi]**; un `PUT` del telefono riceve 405.
- Il telefono la riscarica alla risincronizzazione (non ha un intervallo proprio).
- Tetto `min(max_entries, 500)` **[ASSUNZIONE]**.

### 7.8 JSON generico (documentato in `README.md`)

`GET …/dir/{mac}/directory.json?list=tutte&q=&page=0`, `application/json; charset=utf-8`:

```json
{
  "version": 1,
  "list": "tutte",
  "page": 0,
  "page_size": 200,
  "total": 3,
  "truncated": false,
  "entries": [
    {
      "list": "interni",
      "name": "Mario Rossi",
      "first_name": "",
      "last_name": "",
      "company": "",
      "numbers": [{"type": "interno", "dial": "101"}]
    }
  ]
}
```

- `total` = voci dopo il limite e la ricerca; `truncated` = il limite ha tagliato qualcosa;
  pagine di 200 voci; `version` cresce solo con modifiche incompatibili.
- Nessun campo `email`, `notes` o id: il telefono non ne ha bisogno e il JSON segue la stessa
  regola dei formati XML **[scelta mia]**.

### 7.9 Limite, ordine e taglio

- `max_entries` del tenant (predefinito 1000, da 50 a 5000) e il tetto del formato: vale il
  minore. Per i formati a un elenco il limite è **per elenco**; per i formati uniti è sul
  **totale**, riempito nell'ordine **interni, personali, rubrica** (gli interni sono pochi e
  servono a tutti; i personali sono i più specifici) **[scelta mia]**.
- Con `q`: al massimo 50 risultati per elenco (minibrowser e Yealink), 200 per pagina (JSON).
- Il taglio è segnato (`truncated`) nel `last_directory` del telefono e la pagina del telefono
  lo mostra («Rubrica tagliata a 1000 voci: usa la ricerca del telefono o alza il limite»).

### 7.10 Ricerca

Stessa semantica della spec 6 §8.2 per tutti gli elenchi **[scelta mia]**: `q` diviso in
parole, ogni parola deve comparire (AND), confronto con `fold` per sottostringa sul testo, e per
le parole con almeno 3 cifre anche sulle cifre dei numeri (OR). Per gli interni il testo è
`fold(display_name)` e le cifre sono il numero. Rubrica e personali usano le funzioni dei pezzi
6 e 7 (`ContactStore::shared(db).directory(limit, q)` e `ContactStore::personal(db,
owner).directory(limit, q)`), con l'escape dei metacaratteri già testato.

## 8. Riservatezza dei contatti personali

### 8.1 Chi riceve l'elenco «personali»

L'elenco contiene i contatti di un utente `U` solo se **tutte** le condizioni valgono:
1. il tenant ammette i personali sui telefoni (`directory.personal`, §10.1);
2. il telefono ha la linea 1 (`phone.extension`) e quell'interno **non** è una postazione
   (`hot_desk`);
3. l'interno è legato a `U` e `U` esiste (`personal::linked_user`, pezzo 7);
4. `U` ha acceso «Mostra i miei contatti sul telefono» (`personal_settings.phone_directory`,
   §8.2);
5. il canale è **HTTPS** (§8.3).

Senza la condizione 1 l'elenco non esiste (404, §9.2, e nessuna riga nei file generati); se
manca un'altra condizione l'elenco è vuoto (stessa forma, zero voci), senza errore e senza dire
quale condizione manca. Le linee 2…N del telefono non portano mai contatti personali: un
telefono ha un solo proprietario per la directory **[scelta mia]**.

### 8.2 Scelta personale, spenta di predefinito

`personal_settings.phone_directory: bool`, assente = `false` **[scelta mia]**. L'utente la
accende dalla pagina «I miei contatti» con il testo: «I tuoi contatti compaiono sui telefoni
del tuo interno. Chi gestisce i telefoni del centralino può tecnicamente scaricare la rubrica
di un telefono: accendi solo se ti va bene». La ragione è il limite di §8.5: l'opt-in rende il
consenso esplicito.

### 8.3 Canali

| Canale | Interni e rubrica | Personali |
|---|---|---|
| HTTPS | sì | sì, alle condizioni di §8.1 |
| HTTP in chiaro (solo IP fidati con `allow_plain_http`, come la configurazione) | sì | **mai**: elenco vuoto |
| TFTP | **mai**: ERROR 1 «File not found», senza evento | mai |

- La regola del pezzo 4 vale anche per la directory: un telefono il cui profilo richiede il
  canale sicuro (`needs_secure_channel()`) che chiede la directory in HTTP riceve 403
  `SECURE_CONFIG_REFUSED`, con `last_refused` come per la configurazione **[scelta mia]**: il
  telefono cifrato è stato configurato in HTTPS e una richiesta in chiaro è un'anomalia.
- Con un `public_url` `http://` (piattaforma con HTTP in chiaro) i file generati scrivono URL
  HTTP: la pagina della «Rubrica sui telefoni» avvisa che i contatti personali non arriveranno.

### 8.4 Postazioni condivise

Un telefono assegnato a una postazione non riceve mai contatti personali, anche con un occupante
legato a un utente **[scelta mia]**: il telefono tiene la rubrica in memoria (tbook Snom,
rubrica locale Poly, cache Yealink) fino al caricamento successivo, quindi l'occupante seguente
vedrebbe i contatti del precedente; e l'occupante è uno specchio dell'AstDB che può essere in
ritardo. Il pezzo 7 (§15) lo aveva lasciato a questo pezzo; il costo è che chi usa una
postazione non vede i propri contatti sul telefono (backlog: elenco personale solo con la
ricerca remota, senza copia locale).

### 8.5 Limite dichiarato

Chi possiede il token del tenant e il MAC di un telefono può chiedere quello che chiede il
telefono: la configurazione (con la password SIP, pezzo 1) e la directory (con i personali, se
l'utente li ha concessi). Fra questi c'è chi amministra i telefoni del tenant (`Phones:
Scrittura` vede l'URL con il token) e chi è nella LAN fidata se il token passa nel DHCP o nel
TFTP. Non è un percorso del pannello: il pannello, la REST e la TUI non mostrano mai i contatti
personali di un altro (regola del pezzo 7). Le difese: scelta dell'utente spenta di
predefinito, solo HTTPS, scaricamento visibile all'utente (§8.6), rotazione del token del
pezzo 1. L'autenticazione per telefono (mTLS con il certificato del produttore) resta nel
backlog della Fase 11 (spec del pezzo 1, §6).

### 8.6 Cosa vede l'utente

`GET /{t}/me` (pezzo 7) aggiunge `settings.phone_directory` e `phone_directory_last: {at, ip} |
null`: l'ultimo scaricamento dei **suoi** contatti da un telefono del suo interno (§11.2). La
pagina lo mostra sotto la scelta («Ultimo scaricamento sul telefono: 07/12/2026 10:42 da
192.0.2.10»): l'utente vede se qualcuno li ha scaricati da un IP che non conosce.

## 9. Server: rotta, decisione e risposte

### 9.1 Rotta

- `GET|HEAD /_prov/{token}/dir/{mac}/{name}` (nuova) e `GET|HEAD /_prov/{token}/{file}` con
  `<mac>-directory.xml` riconosciuto come directory Poly (nome già chiesto dal telefono). Gli
  altri metodi: 405.
- `PublicRoute` nuova con il motivo «rubrica dei telefoni: autenticata dal token del tenant e
  dal MAC nell'inventario»; il test `public_routes` la aggiunge all'insieme.
- `{mac}`: 12 cifre esadecimali (maiuscole accettate e normalizzate); altrimenti 404 senza
  evento. `{name}`: nell'insieme fisso di §7.2.
- Log: `masked_path` diventa `/_prov/***/dir/<mac>/<name>`, **senza la query** (mai `q`).

### 9.2 Decisione

`decide` (in `fetch.rs` dopo il pezzo 5) riconosce la directory come una richiesta nuova
(`RequestedFile::Directory { mac, format }`, con `q` e `page` a parte) e segue **gli stessi
passi 1-7** della configurazione (schema, forma, indice dei token, tenant attivo, token in
grazia, provisioning effettivo, reti del tenant con `last_refused`), poi:
1. canale TFTP → rifiuto senza evento (ERROR 1);
2. directory spenta per il tenant, o elenco chiesto spento dal tenant (§10.1) → 404 senza
   evento;
3. telefono assente → come un file con MAC sconosciuto (annotato fra gli sconosciuti; oltre i
   50 MAC per IP un evento `prov_scan`);
4. formato non del produttore del telefono (salvo JSON) → 404 senza evento;
5. canale in chiaro e `needs_secure_channel()` → 403 `SECURE_CONFIG_REFUSED` con
   `last_refused`;
6. tetto delle costruzioni contemporanee pieno → 503 `Retry-After: 5`, senza evento né
   limitatore (§9.5);
7. limite per telefono superato → 429 `Retry-After`, senza evento (§9.5);
8. altrimenti costruzione (§7) e 200 (o 304, §9.4) con la scrittura di `last_directory` (§11).

Le risposte negative passano da `refuse` come oggi: limitatore 60/minuto per IP non fidato,
eventi, sconosciuti. Gli stessi corpi vuoti: nessun oracolo fra directory spenta, telefono
assente e nome sbagliato.

### 9.3 Intestazioni

`Content-Type` del formato (`text/xml; charset=utf-8`, `application/json; charset=utf-8`),
`X-Content-Type-Options: nosniff`, `Cache-Control: private, no-cache` (al posto di `no-store`:
il telefono può riconvalidare con l'`ETag`), `ETag`, nessun cookie.

### 9.4 ETag e 304

- `ETag: "<16 cifre esadecimali del SHA-256 del corpo>"` (forte).
- `If-None-Match` uguale → 304 senza corpo. Il 304 conta come scaricamento (§11) con
  `unchanged: true`.
- Nessuna cache lato server (§6.3): il corpo si costruisce sempre, l'ETag risparmia solo la
  trasmissione **[scelta mia]**.

### 9.5 Risorse

- Al massimo **8 costruzioni** di directory contemporanee per processo (semaforo in
  `ProvisioningShared`), atteso fino a 3 s, poi 503 `Retry-After: 5` **[scelta mia]**.
- Al massimo **120 richieste di directory al minuto per telefono** (tenant, MAC), con un
  secchiello in memoria (tetto di 10 000 voci, via la meno recente): 429 senza evento. Protegge
  il database da un telefono che ripete la ricerca o da chi ha token e MAC.
- Tempo di costruzione atteso: sotto 300 ms per 1000 voci con 20 000 contatti nel tenant, sotto
  100 ms per una ricerca (misure nel Task 3).

## 10. Impostazioni

### 10.1 Documento `provisioning/_id: "directory"` (DB del tenant)

| Campo | Predefinito | Regole |
|---|---|---|
| `enabled` | `false` | directory servita e URL nei file generati |
| `extensions` | `true` | elenco «interni» |
| `shared` | `true` | elenco «rubrica» |
| `personal` | `true` | elenco «personali» ammesso (vale solo con la scelta dell'utente, §8) |
| `max_entries` | 1000 | da 50 a 5000 |
| `refresh_min` | 60 | da 15 a 1440: intervallo di riscaricamento per i produttori che lo hanno |
| `outside_prefix` | `""` | da 0 a 4 cifre, prima dei numeri esterni (§7.1) |
| `updated_at`, `updated_by` | | ultimo salvataggio (id utente) |

- **Spenta di predefinito [scelta mia]**: accenderla cambia i file di configurazione di tutti i
  telefoni (e su Snom sostituisce la rubrica locale col tbook), quindi è una scelta
  dell'amministratore; con la directory spenta ogni file resta identico a quello del pezzo 7.
- Documento a sé (come `firmware` del pezzo 3): un `PUT /{t}/provisioning` del pezzo 1 non lo
  azzera.
- Accesa con tutti gli elenchi spenti: 422 «Scegli almeno un elenco».

### 10.2 Scelta personale

`personal_settings.phone_directory` (§8.2), nello stesso documento di `caller_name` del pezzo 7.

## 11. Accesso registrato sul telefono

- **`last_directory`** sul documento del telefono: `{at, ip, format, scheme, entries, truncated,
  search, unchanged}` con `format` = nome del formato (`yealink`, `snom_tbook`,
  `snom_minibrowser`, `grandstream`, `fanvil`, `poly`, `json`), `entries` = voci servite **degli
  elenchi interni e rubrica**, `search` = la richiesta aveva `q` (mai il testo). Scritto al più
  una volta al minuto per telefono, salvo che cambino IP o formato (regola di `last_fetch`).
- **`last_personal`**: `{at, ip, user_id, entries}`, scritto solo quando l'elenco personale è
  stato servito non vuoto, con la stessa frequenza. **Non** esce dalla REST e dalle pagine dei
  telefoni: lo legge solo `GET /{t}/me` dell'utente con quel `user_id` **[scelta mia]**: chi
  amministra i telefoni vede che il telefono scarica la directory, non se e quanti contatti
  personali porta.
- Nessuna voce di audit per gli scaricamenti (sono traffico dei telefoni, anche ogni minuto);
  il registro è sul telefono come per `last_fetch` **[scelta mia]**.
- Avvisi nuovi del telefono (dettaglio REST, pagina, TUI):
  - `rubrica_tagliata` (l'ultimo scaricamento era tagliato dal limite);
  - `rubrica_mai_scaricata` (directory accesa, telefono che ha scaricato la configurazione
    dopo l'accensione ma mai la directory: formato non supportato dal firmware o URL bloccato).

## 12. Integrazione con file generati, tasti e template

### 12.1 Profilo

`PhoneProfile` guadagna `directory: Option<DirectoryLinks>`: `None` con la directory spenta, per
Gigaset e per le basi senza rubrica remota; altrimenti gli URL del produttore (uno per elenco
attivo dove il formato lo prevede, §7.2), l'URL JSON, `refresh_min` e `https: bool`. Lo
costruisce `build_profile` con l'URL di provisioning (stesso token). `masked_profile` sostituisce
il token in **ogni** URL della directory con `<token>`; il `Debug` lo maschera con `mask_url`.

### 12.2 Generatori

Ogni generatore scrive le chiavi del suo produttore solo con `directory: Some(_)` (§7.3-7.7).
Con `None` il file è identico byte per byte a quello di oggi: gli snapshot esistenti non
cambiano; i nuovi snapshot coprono il caso acceso, anche con un URL ostile.

### 12.3 Tasto «Rubrica»

- `KeyKind::Directory` (`{"type": "directory"}`), etichetta predefinita «Rubrica»; risolto in
  `KeyAction::Directory`. Validazione: nessun campo; sulle basi DECT è una posizione inesistente
  come gli altri tasti.
- Con la directory spenta il tasto si salta con l'avviso `tasto_orfano`, motivo «rubrica per i
  telefoni spenta».
- Per produttore **[ASSUNZIONE: codici, Task 1]**: Yealink `linekey.N.type` della rubrica
  remota (`value` = indice della rubrica «Rubrica»); Snom `fkey` `url …/snom-menu.xml`;
  Grandstream modalità VPK/MPK della rubrica; Fanvil tipo DSS della rubrica; Poly: nessun tasto
  documentato → saltato con `tasto_orfano`, motivo «tasto non disponibile su questo modello».

### 12.4 Template personalizzati

Variabili nuove (in sola lettura, nell'elenco documentato del pezzo 3):

| Variabile | Contenuto |
|---|---|
| `directory` | `none` con la directory spenta, altrimenti l'oggetto sotto |
| `directory.urls.interni`, `directory.urls.rubrica`, `directory.urls.personali` | URL del formato del produttore per elenco (`none` se l'elenco non c'è o il formato è unico) |
| `directory.url` | URL del formato unico del produttore, o del menu Snom |
| `directory.json_url` | URL del JSON |
| `directory.refresh_min` | minuti |

`keys[].action` può valere `directory`. Escape per formato come le altre; l'anteprima mostra
`<token>`.

## 13. REST

### 13.1 Tenant

| Metodo e percorso | Permesso | Note |
|---|---|---|
| `GET /{t}/provisioning/directory` | `Phones: Lettura` | impostazioni di §10.1 e `json_url_example` con il token solo per `Scrittura` (altrimenti `<token>`), come l'URL del pezzo 1 |
| `PUT /{t}/provisioning/directory` | `Phones: Scrittura` | sostituzione dei campi di §10.1; 422 con `field`; audit |
| `GET /{t}/phones/{mac}` | `Phones: Lettura` | in più `last_directory`, gli avvisi di §11 e `directory: {formats: [...]}` (formati serviti a quel telefono, URL con `<token>`) |
| `GET /{t}/phones` | `Phones: Elenco` | in più `last_directory_at` |

### 13.2 Personale (pezzo 7, `SelfRoute`)

| Metodo e percorso | Note |
|---|---|
| `GET /{t}/me` | in più `settings.phone_directory` e `phone_directory_last` |
| `PUT /{t}/me/settings` | accetta anche `phone_directory: bool`; campo assente = resta |

### 13.3 Rotta pubblica

`GET|HEAD /_prov/{token}/dir/{mac}/{name}` (§9.1), dichiarata come `PublicRoute`.

## 14. ACL

Nessun modulo nuovo, seed invariato alla versione 8 **[scelta mia]**: le impostazioni della
directory sono impostazioni del provisioning (`Phones`); la scelta personale è dell'utente
(`SelfRoute` del pezzo 7).

## 15. Pannello web (solo componenti rust-ui, a tutta larghezza)

- **Pagina «Provisioning»**: Card nuova «Rubrica sui telefoni» con Switch «Servi la rubrica ai
  telefoni», tre Switch per gli elenchi, Input numerici «Voci al massimo» e «Aggiornamento
  (minuti)», Input «Prefisso per l'esterno», Alert sul tbook Snom («Sui telefoni Snom la rubrica
  locale viene sostituita») e, con un `public_url` `http://`, Alert «I contatti personali
  arrivano solo in HTTPS»; Table dei formati per produttore con l'URL d'esempio (token
  mascherato senza `Scrittura`); Button «Salva» e toast Sonner.
- **Pagina del telefono**: riquadro «Rubrica» con l'ultimo scaricamento (data, IP, formato,
  schema, voci, Badge «tagliata», «ricerca», «invariata») e gli avvisi di §11; nessuna
  informazione sui personali.
- **Pagine dei tasti** (telefono e modello del tenant): tipo «Rubrica» nel Select dei tipi.
- **Pagina «I miei contatti»** (pezzo 7): Switch «Mostra i miei contatti sul telefono» con il
  testo di §8.2, la riga dell'ultimo scaricamento (§8.6), disattivato e spiegato se l'utente non
  ha un interno legato, se l'interno è una postazione o se il tenant non ammette i personali.
- Testi in `crates/yggdrasil-ui/src/phones.rs` (rubrica sui telefoni) e nel modulo dei testi
  personali del pezzo 7; ogni messaggio al browser in `MANAGE_MESSAGES`. Screenshot chiaro e
  scuro, a 1440 e a 390.

## 16. TUI

- Schermata «Provisioning»: form «Rubrica sui telefoni» con gli stessi campi e messaggi.
- Dettaglio del telefono: «Ultimo scaricamento della rubrica» e gli avvisi.
- Tasti: tipo «Rubrica».
- Operazioni nuove del canale: `directory_settings_get`, `directory_settings_set`, con gli stessi
  permessi della REST. Nessuna operazione sulla scelta personale (la TUI è la console
  dell'amministratore, Ruling 22 del pezzo 7).

## 17. Audit e log

- Tenant: `provisioning.directory.set` (oggetto: `attiva`/`spenta` e i campi cambiati, mai
  valori personali); la scelta personale usa `personal_settings.update` del pezzo 7 (oggetto:
  `phone_directory: sì|no`).
- Nessun audit per gli scaricamenti (§11).
- Log: mai nomi, numeri, testo cercato, token; il percorso con `masked_path` senza query; gli
  errori citano tenant e MAC. Un test cattura il log durante gli scaricamenti con ricerca.

## 18. Migrazione 20 e backup

- **Tenant, migrazione 20**: `up` nessuna scrittura (i campi nuovi sono assenti = valori
  predefiniti; nessun indice nuovo: le letture sono per `_id` o sugli indici dei pezzi 6 e 7).
  `down`: `$unset` di `last_directory` e `last_personal` da `phones`; cancella
  `provisioning/_id: "directory"`; `$unset` di `phone_directory` da `personal_settings`; `$pull`
  dei tasti `{kind.type: "directory"}` da `phones.keys` e `phone_key_templates.keys`, così un
  binario precedente legge ancora i tasti.
- **Seed delle ACL**: invariato (8). **Controllo**: nessuna migrazione.
- **Backup**: nessuna collezione nuova (`provisioning`, `phones` e `personal_settings` sono già
  incluse); `every_collection_is_classified_exactly_once` resta verde senza modifiche. Un
  ripristino porta le impostazioni della directory insieme ai telefoni.
- **`check-security`**: nessun controllo nuovo **[scelta mia]**: la directory non apre porte né
  servizi; vale il controllo 14 del provisioning.

## 19. Prova end-to-end: sezione 16v

Nuova sezione `16v` di `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, dopo la 16u e prima dei controlli finali sui permessi. Usa la configurazione
`direct_tls` e la CA locale della 16o, la rubrica della 16t e l'utente `pc178` della 16u (o i
propri, se la 16u li ripulisce: il Task 8 lo verifica). Interni nuovi **161**, **162** e
**163** (postazione), utente `pd161` senza ruoli legato a 161, telefoni Yealink T54W, Snom D785,
Grandstream GRP2614, Fanvil X4U, Poly VVX 450 e un secondo Yealink sulla postazione 163, con MAC
propri; contatti condivisi della 16t più 60 contatti `Prova16v NN` creati per il caso 8. Il
Task 8 verifica che numeri, MAC, nomi e utenti siano liberi. I file XML si validano con
`xmllint --noout` (o `python3 -c` con `xml.etree` se `xmllint` manca su alpine) e si
confrontano con gli esempi del Task 1.

**Casi.**
1. **Migrazione e predefiniti.** Migrazione 20 applicata, seed ancora 8; `GET
   /{t}/provisioning/directory` con i valori di §10.1 e `enabled: false`.
2. **Spenta: nulla cambia.** Con la directory spenta lo SHA-256 dei file di configurazione dei
   sei telefoni è uguale prima e dopo l'aggiornamento al pezzo 8 (salvato all'inizio della
   sezione dal servizio); `…/dir/<mac>/yealink-interni.xml` → 404 senza evento.
3. **Accensione.** `PUT` con `enabled: true`: 200, audit `provisioning.directory.set`; il
   `<mac>.cfg` Yealink ha le righe `remote_phonebook.data.1..2` (161 non ancora legato: niente
   riga 3) e `flash_time = 3600`; il `<mac>.xml` Snom ha `setting-files` e `dkey_directory`; il
   `cfg<mac>.xml` Grandstream ha `P330 = 3` e `P331` con il MAC; il Fanvil e il Poly le chiavi
   del Task 1.
4. **Interni Yealink.** `yealink-interni.xml`: XML valido, l'interno con il nome ostile della
   16o (virgolette, `<`, `&`, Unicode) con l'escape corretto, numeri degli interni.
5. **Rubrica Yealink e numero da comporre.** `yealink-rubrica.xml`: «Centralino Bianchi» con
   `027654321` (non `+39…`); un contatto francese con `0033…`; con `outside_prefix = "0"`:
   `0027654321` per i numeri esterni e gli interni senza prefisso.
6. **Ricerca.** `?q=bianchi` dà solo le voci di Bianchi; `?q=7654321` trova per cifre; `?q=`
   vuoto dà l'elenco; `q` di 101 caratteri: elenco vuoto, 200; il testo cercato non compare in
   nessun log (caso 24).
7. **Personali: consenso.** `pd161` crea «Studio Verdi»; l'amministratore lega 161 a `pd161`:
   il `<mac>.cfg` ha la riga «I miei contatti»; `yealink-personali.xml` è vuoto (scelta
   spenta); `pd161` accende la scelta: l'elenco ha «Studio Verdi»; la configurazione non cambia
   fra prima e dopo la scelta (SHA-256 uguale).
8. **Limite.** `max_entries = 50` con 60 contatti `Prova16v`: la rubrica Yealink ha 50 voci, il
   dettaglio del telefono ha `last_directory.truncated: true` e l'avviso `rubrica_tagliata`; il
   tbook Snom ha 50 `item` con prima gli interni e i personali.
9. **Snom.** `snom-tbook.xml` (valido, `complete="true"`, una voce per numero, tipi mappati);
   `snom-menu.xml` con le voci degli elenchi del telefono e «Cerca nella rubrica»; `snom-dir-rubrica.xml?page=0` con 20 voci e «Avanti» verso
   `page=1`; l'ultima pagina senza «Avanti»; `snom-search-rubrica.xml` con `QueryStringParam q`.
10. **Grandstream e Fanvil.** `…/dir/<mac>/phonebook.xml` del GRP2614 con i gruppi e i numeri;
    `fanvil.xml` del X4U.
11. **Poly.** `/_prov/<token>/<mac>-directory.xml` del VVX 450 valido con `item_list`;
    `000000000000-directory.xml` → 404 senza evento; `PUT` → 405.
12. **JSON.** `directory.json` con lo schema di §7.8; `?list=interni`, `?page=1`, `?q=`;
    `version: 1`; nessuna email né nota.
13. **Produttore sbagliato.** Il telefono Yealink che chiede `snom-tbook.xml` o `phonebook.xml`:
    404 senza evento; lo stesso con un nome inventato sotto `dir/`.
14. **Token e MAC.** Token sconosciuto → 404 ed evento `prov_scan`; MAC non in inventario → 404,
    voce fra gli sconosciuti; token di `beta` con il MAC di un telefono di `acme` → 404.
15. **HTTP in chiaro.** Con `allow_plain_http` e IP fidato: interni e rubrica sì,
    `yealink-personali.xml` vuoto anche con la scelta accesa, `last_directory.scheme = http`;
    da un IP non fidato 403 «Provisioning solo in HTTPS».
16. **Canale sicuro.** 161 con cifratura `obbligatoria`: la directory in HTTP → 403
    `SECURE_CONFIG_REFUSED` e `last_refused`; in HTTPS 200.
17. **TFTP.** Con il TFTP acceso: `<token>/<mac>-directory.xml` → ERROR 1, nessun evento; il
    file di configurazione via TFTP resta servito come nella 16s.
18. **Postazione.** Il telefono della postazione 163, con `pd161` che la occupa da 161 (`*11`):
    l'elenco personale è vuoto; il `<mac>.cfg` non ha la riga «I miei contatti».
19. **Tenant: personali spenti, elenco spento.** `personal: false`: `yealink-personali.xml` 404
    e riga assente dal file; `shared: false`: riga «Rubrica» assente; tutti spenti con `enabled`:
    422.
20. **ETag.** Due richieste uguali danno lo stesso `ETag`; con `If-None-Match` 304 senza corpo e
    `last_directory.unchanged: true`; dopo una modifica della rubrica l'`ETag` cambia.
21. **Tasto «Rubrica» e template.** Modello dei tasti con `directory` in posizione 3: il
    `<mac>.cfg` Yealink ha il tipo del Task 1 su `linekey.3`, lo Snom la `fkey` col menu; il Poly
    ha l'avviso `tasto_orfano`; con la directory spenta il tasto è orfano. Un file personalizzato
    «Aggiunte» con `{{ directory.json_url }}` rende l'URL; l'anteprima del telefono mostra
    `<token>` in ogni URL della directory e mai il token.
22. **Accesso registrato.** Il dettaglio REST e la pagina del telefono hanno `last_directory`
    (formato, IP, voci) e nessun campo personale; `GET /{t}/me` di `pd161` ha
    `phone_directory_last` con l'IP del container; quello dell'amministratore `null`.
23. **Limiti di risorse.** 121 richieste di directory in un minuto dallo stesso telefono: la 121ª
    → 429 senza evento; reti del tenant che escludono l'IP: 404 e `last_refused`.
24. **Riservatezza nei log.** Nel log del servizio e in `audit_log` non compaiono nomi e numeri
    dei contatti personali di prova, il testo cercato (`bianchi`, `7654321`) né il token; non
    c'è audit degli scaricamenti.
25. **Pannello e TUI.** La pagina «Provisioning» ha la card «Rubrica sui telefoni»; la pagina
    del telefono il riquadro «Rubrica»; «I miei contatti» di `pd161` lo Switch e l'ultimo
    scaricamento; `yggdrasil tui --raw` con `directory_settings_get` e `directory_settings_set`
    dà il JSON atteso e rifiuta senza `Phones: Scrittura`.
26. **Backup.** Un backup manuale e il ripristino del tenant riportano le impostazioni della
    directory, il legame e la scelta personale; il caso 7 dà ancora «Studio Verdi».
27. **Spegnimento.** `enabled: false`: i file di configurazione tornano agli SHA-256 del caso 2;
    ogni URL `dir/` → 404.

Limite dichiarato: nessun telefono fisico; la prova legge i file come il telefono e li valida
contro gli esempi del Task 1. La prova a mano su hardware (Yealink, Snom, Grandstream, Fanvil,
Poly) va nel report del mattino.

## 20. Task 1: verifiche prima di costruire (prova sulla documentazione)

Senza hardware, il Task 1 è una ricerca sulla documentazione ufficiale dei produttori (guide di
amministrazione, guide di provisioning, esempi XML pubblicati dai produttori), sul modello dello
Step 3 del pezzo 5 e del Task 1 del pezzo 2. Esce con
`docs/progress/tasks/2026-12-07-prova-directory.md` (fonte e citazione per ogni punto, segno
**[ASSUNZIONE]** dove la fonte manca, «Vincoli per i task successivi») e con i file d'esempio in
`crates/yggdrasil-telephony/tests/fixtures/directory/` (uno per formato, con un commento XML in
testa che dice fonte e assunzioni), che diventano gli oracoli dei test dei formati.

Domande:
1. **Yealink**: radice ed elementi della rubrica remota; più `Telephone` e attributo `label`;
   nomi delle chiavi `remote_phonebook.data.N.url/name`, `features.remote_phonebook.enable`,
   `flash_time` e sua unità; segnaposto della ricerca (`#SEARCH`) e comportamento con la
   ricerca vuota; tetto di voci; codice `linekey.N.type` e `value` della rubrica remota; validità
   sulle basi W-series.
2. **Snom**: formato tbook (`complete`, campi, `number_type`, tetto) e come si carica da URL
   (`setting-files` o altro); `SnomIPPhoneMenu`, `SnomIPPhoneDirectory`, `SnomIPPhoneInput`
   con `QueryStringParam`, `SoftKeyItem`; `dkey_directory` e `fkey` `url`.
3. **Grandstream**: formato `AddressBook` (gruppi, tipi dei numeri, `accountindex`); P-value
   `P330`/`P331`/`P332` e il nome del file che il telefono aggiunge al percorso; opzione
   «sostituisci»; modalità VPK/MPK della rubrica per GRP e GXP; tetto.
4. **Fanvil**: formato della rubrica remota per X-U, chiavi del `<sysConf>`, uno o più URL,
   tipo DSS della rubrica, tetto.
5. **Poly**: campi di `<item>` (`fn`, `ln`, `ct`), `feature.directory.enabled`,
   `dir.local.readonly`, comportamento con un `PUT` rifiutato, tetto di voci per VVX ed Edge E,
   esistenza di un tasto della rubrica.
6. **Comune**: quali telefoni mandano `If-None-Match`; quali accettano `Cache-Control: no-cache`
   (nessun produttore deve rifiutare il 200 con `ETag`).

Esito atteso: ogni punto confermato o sostituito; le differenze diventano vincoli dei Task 3-5.
Se un produttore non documenta un formato di rubrica remota, il suo formato esce dal pezzo (con
la riga nel backlog) e la spec si aggiorna nello stesso commit: è l'unico caso in cui il pezzo
cambia perimetro senza chiedere.

## 21. Documenti

- `README.md` e `packaging/README.md`: «Rubrica sui telefoni» (accensione, elenchi, formati e
  URL per produttore, JSON con lo schema, ricerca, limiti, numero da comporre e prefisso,
  tbook Snom che sostituisce la rubrica locale, contatti personali: consenso, solo HTTPS,
  niente postazioni, limite di §8.5, ultimo scaricamento visibile all'utente; tasto e
  variabili dei template).
- `docs/roadmap.md` con la chiusura della Fase 3 e la tabella dei criteri d'uscita (§23),
  `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

## 22. Lasciato a chi costruisce

- La forma esatta dei tipi Rust, purché rispetti i nomi JSON di §7.8, §10, §11 e §13.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano, senza dati delle persone e in `MANAGE_MESSAGES`.

## 23. Uscita della Fase 3

Criteri della scomposizione e pezzo che li soddisfa, dopo il merge dei pezzi 4-8:

| # | Criterio | Pezzi | Prova | Stato dopo il pezzo 8 |
|---|---|---|---|---|
| 1 | Registrare un telefono per MAC, assegnarlo a un interno; il telefono, puntato all'URL (DHCP 66 o a mano), scarica in HTTPS e si registra | 1, 2, 3, 5 (TFTP e guida DHCP) | 16o, 16p, 16q, 16s | soddisfatto con SIPp e `curl`; **manca la prova su un telefono fisico** (report del mattino) |
| 2 | Un file non si scarica senza il segreto del tenant; chi lo indovina è bloccato dal firewall | 1 (token, `prov_scan`, limitatore), 5 (TFTP solo fidato), 8 (directory con le stesse regole) | 16o, 16s, 16v casi 13-14 e 23 | soddisfatto |
| 3 | Un interno può essere obbligato a SIP su TLS con SRTP | 4 | 16r, 16v caso 16 | soddisfatto (SIPp TLS); telefono fisico nel report |
| 4 | Rubrica condivisa e contatti personali compaiono sul telefono e danno il nome del chiamante in entrata | 6 (nome dalla rubrica), 7 (nome dai personali, legame), 8 (directory) | 16t, 16u, 16v | soddisfatto sul file servito; **sul display di un telefono fisico** solo nel report del mattino; **personali non sulle postazioni** (Ruling 7) |
| 5 | Tutto da REST, pannello e TUI, prova su debian-12 e alpine-3.22 | ogni pezzo | 16o-16v | soddisfatto con due eccezioni dichiarate: i **contatti personali** (e le loro scelte) solo da web e REST, non dalla TUI (Ruling 22 del pezzo 7); **gli utenti del tenant oltre al primo** si creano ancora in MongoDB (Ruling 23 del pezzo 7): su un'installazione pulita l'amministratore può legare se stesso a un interno e provare i personali senza `mongosh` |

Fuori dall'uscita ma nel perimetro scritto della fase: il **Plug-and-Play** SIP multicast è
passato alla Fase 11 per decisione dell'utente (spec del pezzo 5, §1); la scomposizione va
annotata nella roadmap.

## 24. Scelte prese in autonomia

1. Ruling: rotta nuova `GET|HEAD /_prov/{token}/dir/{mac}/{name}` più `<mac>-directory.xml` di
   Poly sulla rotta esistente — Grandstream aggiunge un nome fisso a un percorso e Poly chiede
   un nome accanto alla configurazione; stessi token, MAC, firewall e `decide` della
   configurazione — costo: una `PublicRoute` in più e un ramo in più di `decide`.
2. Ruling: nessuna directory senza MAC (né comune per modello, né `000000000000-directory.xml`)
   — contiene dati delle persone, che il solo token non deve aprire — costo: un telefono non in
   inventario non ha rubrica.
3. Ruling: contatti personali solo con il consenso dell'utente, spento di predefinito
   (`personal_settings.phone_directory`) — token e MAC aprono la directory a chi amministra i
   telefoni, e il pezzo 7 vieta che un amministratore legga i personali senza saperlo — costo:
   ogni utente deve accendere la scelta una volta.
4. Ruling: personali solo in HTTPS; in HTTP in chiaro elenco vuoto; directory mai via TFTP —
   sono dati personali su una rete che può essere osservata — costo: i telefoni vecchi in HTTP
   hanno solo interni e rubrica, quelli solo TFTP nessuna directory.
5. Ruling: la regola del canale sicuro del pezzo 4 vale anche per la directory (403
   `SECURE_CONFIG_REFUSED` in HTTP per un telefono cifrato) — una sola regola per tutto quello
   che il telefono scarica — costo: nessuno per i telefoni configurati in HTTPS.
6. Ruling: personali solo dell'utente legato alla linea 1 — un telefono ha un solo proprietario
   della directory; le linee in più sono di solito condivise — costo: chi ha il proprio interno
   sulla linea 2 non vede i suoi contatti.
7. Ruling: niente personali sulle postazioni condivise — il telefono conserva la rubrica fino al
   caricamento successivo e l'occupante seguente vedrebbe i contatti del precedente — costo: chi
   lavora in postazione non ha i propri contatti sul telefono (backlog).
8. Ruling: limite dichiarato «chi ha token e MAC legge quello che legge il telefono», con
   l'ultimo scaricamento dei personali visibile all'utente — senza mTLS non c'è modo di
   distinguere il telefono da chi lo imita — costo: un amministratore malintenzionato può
   leggere i personali concessi; l'utente lo vede solo dall'IP.
9. Ruling: directory spenta di predefinito — accenderla cambia i file di tutti i telefoni e su
   Snom sostituisce la rubrica locale — costo: un clic dell'amministratore; senza quel clic il
   criterio 4 dell'uscita non si vede sul telefono.
10. Ruling: un URL per elenco per Yealink e minibrowser Snom, un file unito per gli altri — è
    quello che i telefoni accettano, e separare la rubrica grande dagli interni rende utili
    limite e ricerca — costo: due forme di contenuto da testare.
11. Ruling: riga «I miei contatti» nel file di configurazione se l'interno è legato e il tenant
    ammette i personali, indipendente dalla scelta dell'utente — la scelta personale non deve
    cambiare un file globale né far risincronizzare il telefono — costo: un elenco vuoto
    visibile a chi non ha acceso la scelta.
12. Ruling: numero da comporre nazionale per il Paese del tenant, `00` per gli altri, più un
    prefisso per l'esterno del tenant — le rotte con pattern non accettano `+` — costo: un
    tenant fuori dall'Europa con un prefisso internazionale diverso da `00` deve usare un
    template.
13. Ruling: limite del tenant 1000 voci (50-5000) per elenco o sul totale secondo il formato,
    con i tetti dei produttori; taglio nell'ordine interni, personali, rubrica — gli interni
    servono a tutti, i personali sono i più specifici — costo: in un file unito la rubrica
    grande è la prima a perdere voci.
14. Ruling: ricerca con la semantica della spec 6 per tutti gli elenchi, 50 risultati — un solo
    comportamento da documentare e da testare — costo: nessuna ricerca fonetica.
15. Ruling: nessuna cache lato server, `ETag` sul corpo e 304, `Cache-Control: private,
    no-cache` — una cache dovrebbe seguire tre fonti e i consensi personali — costo: ogni
    scaricamento costruisce il corpo.
16. Ruling: 8 costruzioni contemporanee (503) e 120 richieste al minuto per telefono (429), senza
    eventi — i 200 non sono limitati dal pezzo 1, ma ricerca e paginazione moltiplicano le
    richieste — costo: un telefono che pagina molto in fretta aspetta.
17. Ruling: accesso registrato sul telefono (`last_directory`, `last_personal`) e nessun audit
    per gli scaricamenti — sono traffico dei telefoni, come `last_fetch` — costo: lo storico
    degli scaricamenti non esiste, solo l'ultimo.
18. Ruling: `last_personal` visibile solo all'utente, non a chi amministra i telefoni — sapere
    se e quanti contatti personali ha un collega è già un dato personale — costo: chi fa
    assistenza non vede perché un telefono non mostra i personali.
19. Ruling: il formato di un produttore si serve solo ai suoi telefoni, il JSON a tutti — stessa
    regola dei file con MAC — costo: un'integrazione che vuole l'XML Yealink da un Snom non
    può.
20. Ruling: tasto `directory` nel catalogo dei tasti e variabili `directory` nei template —
    riusa i meccanismi dei pezzi 2 e 3 — costo: un valore nuovo nella migrazione 20 (down) per
    i tasti salvati.
21. Ruling: nessuna ricerca del nome fatta dal telefono (`features.remote_phonebook.enable = 0`)
    — il nome arriva già da Asterisk — costo: un telefono che chiama fuori dal centralino non ha
    nomi dalla directory.
22. Ruling: Gigaset e LDAP fuori — formato a sé non richiesto, server LDAP fuori fase — costo:
    le basi Gigaset senza rubrica dal centralino.
23. Ruling: impostazioni in `provisioning/_id: "directory"`, nessun modulo ACL nuovo, seed
    invariato, nessun controllo di `check-security` — è provisioning, già sotto `Phones` e il
    controllo 14 — costo nullo.
24. Ruling: Task 1 come ricerca sulla documentazione con file d'esempio segnati — senza hardware
    è l'unica verifica possibile prima di costruire — costo: le parti **[ASSUNZIONE]** si
    confermano solo sul telefono (report del mattino).
25. Ruling: migrazione 20 con il solo `down` che scrive — i campi nuovi sono facoltativi; il
    `down` toglie i tasti `directory` che un binario precedente non saprebbe leggere — costo:
    una migrazione quasi vuota.
26. Ruling: 16v dopo la 16u con interni 161-163 e un telefono per produttore — copre ogni
    formato con i contatti delle sezioni 16t e 16u — costo: MAC e numeri da verificare liberi.
