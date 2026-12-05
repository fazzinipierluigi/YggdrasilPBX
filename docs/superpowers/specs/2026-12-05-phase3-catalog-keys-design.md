# Catalogo dei modelli e tasti programmabili (Fase 3, pezzo 2) — spec

Data: 2026-12-05. Catalogo: §1, riga «EndPoint Manager» (`docs/feature-catalog.md`); roadmap
Fase 3, pezzo 2 (scomposizione in `docs/superpowers/specs/2026-12-04-phase3-decomposition.md`,
«Pezzo 2»). Parte dal pezzo 1 unito in `develop` (`a80fbb7`).

L'utente ha chiesto di procedere in autonomia. Tutte le scelte di questa spec sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`Ruling: <cosa> — <perché> — <costo se sbagliato>`, perché l'utente possa rivederle. Vale il
principio fissato nel pezzo 4 della Fase 2: ogni comportamento che varia da un'installazione
all'altra è un'opzione, con un valore predefinito sensato.

I formati dei produttori nuovi vengono dalla documentazione pubblica letta il 2026-12-05. Quello
che la documentazione non conferma è segnato **[da verificare]** e il Task 1 del piano lo
verifica prima di costruire, come il Task 1 del pezzo 1 ha fatto per Yealink e Snom.

## 1. Perché

Il pezzo 1 provisiona due famiglie (Yealink e Snom) e scrive solo l'account e le impostazioni
di base. Un ufficio vero ha altri telefoni e vuole di più:
- un parco misto, spesso con Grandstream o Fanvil per i posti economici, Poly nelle sale e una
  base DECT (Gigaset o Yealink) per magazzino e reparti;
- i **tasti programmabili**: la lampada di un collega (BLF), lo slot di parcheggio, il tasto
  «Segreteria», l'accesso alla postazione condivisa. Oggi si configurano a mano su ogni
  telefono, e un cambio di organico vuol dire girare per l'ufficio;
- le impostazioni comuni (formato dell'ora, suoneria) decise una volta per il tenant, con
  l'eccezione del singolo telefono.

FreePBX (EndPoint Manager) e Kalliope offrono tutto questo con i modelli dei tasti per gruppo e
l'override per telefono: è il riferimento del pezzo.

## 2. Obiettivi

1. **Quattro produttori nuovi**, con generatori puri e snapshot:
   - Grandstream, famiglie GRP (GRP26xx) e GXP (GXP16xx, GXP21xx);
   - Fanvil, serie X;
   - Poly, VVX ed Edge E;
   - Gigaset, basi DECT N-series (N610, N670, N870 IP PRO);
   - più le basi DECT Yealink W-series (W60B, W70B, W80B) nel generatore Yealink.
2. **Catalogo dei modelli** con numero di linee, numero di tasti programmabili, moduli di
   espansione (nome, tasti, quantità massima) e tipo di apparecchio (fisso o base DECT).
3. **Linee in più per telefono**: un telefono con più account (o una base DECT con più
   portatili) riceve, oltre all'interno della linea 1, altri interni sulle linee 2…N, fino al
   numero di linee del modello.
4. **Tasti programmabili** per telefono e per **modello predefinito del tenant** (uno per
   modello del catalogo). Tipi:
   - linea;
   - BLF di un interno, sui `hint` già generati;
   - slot di parcheggio, sui `hint` degli slot già generati;
   - chiamata rapida;
   - codici di servizio: postazione `*11`/`*12`, operatore di coda `*45`/`*46`, segreteria
     `*97`.
5. **Impostazioni del telefono ereditate dal tenant** (lingua, fuso, formato dell'ora,
   suoneria), con override per telefono.
6. **Gestione completa** da REST, pannello web e TUI, con audit.
7. **Prova end-to-end** (sezione 16p) su debian-12 e alpine-3.22: i file dei produttori nuovi si
   scaricano in HTTPS, un telefono SIPp si registra con le credenziali di un Grandstream e di
   una seconda linea DECT, e un `SUBSCRIBE` BLF riceve lo stato di un interno e di uno slot.

## 3. Non obiettivi (questo pezzo)

- Template personalizzati dal tenant e firmware: pezzo 3. Qui il tenant sceglie i tasti e le
  impostazioni, non scrive chiavi libere.
- SIP su TLS e SRTP: pezzo 4. I generatori nuovi scrivono solo `udp` e `tcp`, ma il trasporto
  resta un campo per account, pronto per il TLS.
- TFTP e Plug-and-Play: pezzo 5. Nessun generatore nuovo dipende dal TFTP.
- Rubrica sul telefono e tasto «Rubrica»: pezzo 8.
- **Risposta per assente dal tasto BLF** (directed pickup): il dialplan non ha un codice di
  risposta per assente; premere il tasto BLF chiama l'interno **[scelta mia]**.
- Stato sul tasto dei codici di servizio (per esempio la lampada «in pausa» di `*46`): non
  esistono `hint` per quei codici; i tasti di servizio sono chiamate rapide con un'etichetta.
- Moduli di espansione Fanvil e Poly e tasti dei portatili DECT: backlog della Fase 11
  **[scelta mia]**.
- Registrazione dei portatili DECT sulla base (accoppiamento): si fa sulla base o sul
  portatile, come vuole il produttore. Il provisioning assegna solo account e nomi alle
  posizioni dei portatili.
- Lingue diverse da italiano e inglese.

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Il file di un produttore servito a un telefono di un altro**: `<mac>.cfg` lo chiedono
  Yealink, Fanvil e Poly; `<mac>.xml` Snom e Gigaset. Un nome ambiguo non deve far uscire un
  file con la password nel formato sbagliato, né un file di un telefono diverso.
- **Una password nel file «master» Poly** o in un file comune di qualunque produttore.
- **Un tasto che rivela dati di altri tenant** o di interni che il tenant non ha.
- **Un tasto con un'etichetta ostile** che inietta una chiave (`account.1.password = …` in un
  `.cfg`, un attributo in un XML).
- **Un interno cancellato che rompe i file**: un 500 sul provisioning perché un tasto BLF cita
  un interno che non c'è più.
- **Un `PUT` che azzera** linee, tasti o override di un telefono perché il client (una TUI
  vecchia, uno script) non conosce i campi nuovi. È lo stesso errore corretto nel pezzo 1
  (`PUT /platform/security/access` senza `provisioning`).
- **Un segreto nel `Debug`**: il pezzo 1 ha dovuto correggere a posteriori i `Debug` derivati
  di `ProvisioningView` e `ProvisioningSettingsView`. Qui ogni tipo nuovo che porta una
  password o un token ha il `Debug` scritto a mano dal primo commit.
- **I file del pezzo 1 che cambiano** per un telefono senza tasti, senza linee in più e senza
  override: gli snapshot del pezzo 1 restano identici byte per byte.

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-05, branch `develop` a `a80fbb7`.

- **Dominio del provisioning** (`crates/yggdrasil-telephony/src/provisioning/`).
  - `catalog.rs`: `Vendor { Yealink, Snom }`; `ModelInfo { vendor, model, family, common_file }`;
    `MODELS` con 17 modelli; `parse_file_name` torna `RequestedFile::MacFile { vendor, mac }` o
    `Common { model }`: il produttore si decide dal nome, perché i due formati non si
    sovrappongono.
  - `model.rs`: `Phone { mac, vendor, model, extension, transport, label, created_at,
    last_fetch, last_refused }`; `PhoneProfile { mac, model, account: Option<Account>, sip_host,
    sip_port, transport, provisioning_url, timezone, language, resync_min }`; `Account`,
    `PhoneProfile`, `ProvisioningSettings` e `GeneratedFile` hanno già il `Debug` a mano.
  - `yealink.rs` e `snom.rs`: scrittura diretta di righe e di XML, tabelle dei fusi, nessun
    tasto, una sola linea.
  - `store.rs`: `phones_of_extension` cerca solo `{extension: numero}`.
  - Migrazioni del tenant fino alla versione 13.
- **Server** (`crates/yggdrasil-server/src/provisioning/` e `services/phones.rs`).
  - Il profilo del telefono si costruisce **due volte**: in `http.rs` (`decide`, passi 9-10) e in
    `services/phones.rs` (`preview`). Le due copie vanno già tenute allineate a mano.
  - Il fuso viene da `TenantSettings.timezone` (`settings.rs`), la lingua da
    `ProvisioningSettings.language` (`it`|`en`).
- **Hint e BLF.**
  - Ogni interno ha `exten => {numero},hint,PJSIP/{slug}-{numero}` (con la postazione occupata,
    anche il dispositivo della postazione) nel context interno del tenant
    (`config_gen_apps.rs:1584`).
  - Ogni slot di parcheggio ha `exten => {slot},hint,{slot_device}` nel context interno
    (`config_gen_services.rs:651`); lo stato lo scrive l'ARI (`call_services/parking.rs`,
    `set_blf`). La 16 della Fase 2 ha provato il BLF degli slot su Asterisk reale (JOURNAL,
    riga «BLF degli slot con `DEVICE_STATE`…»).
  - Gli endpoint PJSIP hanno `context` = classe di servizio o postazione e nessun
    `subscribe_context`: un `SUBSCRIBE` cerca l'hint nel `context` dell'endpoint e nei context
    inclusi. Che quel percorso arrivi al context interno va verificato (Task 1).
- **Codici di servizio** (`config_gen.rs:1742`, `SERVICE_CODES`): `*11` e `*12` (postazione),
  `*21` (follow-me), `*45` e `*46` (operatori delle code, generati solo se il tenant ha code,
  `config_gen_apps.rs:1390-1434`), `*47`, `*97` (la propria casella), `*98`.
- **Riferimenti** (`references.rs`): `Ref::Phone` blocca la cancellazione dell'interno della
  linea 1. I membri dei ring group e gli operatori delle code **non** bloccano: la generazione
  li salta (commento in testa al file).
- **Debug con segreti**: `Extension` (`extension.rs:110`) ha ancora `#[derive(Debug)]` con
  `sip_password`.
- **UI e TUI.** `yggdrasil-ui/src/phones.rs` ha una copia del catalogo (`VENDORS`, `MODELS:
  [(&str, &str); 17]`) verificata da un test contro il dominio; pagine
  `pages/phones.rs` e `pages/provisioning.rs`; TUI `ui/phones.rs` e `ui/provisioning.rs`.

## 6. Approcci considerati per i tasti

1. **Solo tasti per telefono.**
   - Semplice, ma trenta telefoni uguali vanno configurati trenta volte; è il problema da
     risolvere.
2. **Modello del tenant per modello di telefono, con override completo per telefono**
   **[scelta mia]**.
   - Ogni modello del catalogo ha al più un modello dei tasti del tenant. Un telefono usa il
     modello del suo tipo (`inherit`), oppure un elenco suo (`custom`) che lo sostituisce per
     intero.
   - Si capisce in un colpo d'occhio cosa ha un telefono: o «come il modello», o il suo
     elenco. Nessuna fusione tasto per tasto da spiegare.
   - Costo: per cambiare un solo tasto di un telefono si copia il modello e si modifica la
     copia. La pagina offre «Personalizza partendo dal modello».
3. **Fusione per posizione** (il telefono sovrascrive solo alcune posizioni del modello).
   - Più potente, ma un cambio del modello del tenant tocca in modo poco prevedibile i telefoni
     personalizzati, e «togliere» un tasto del modello su un telefono richiede un tipo
     «vuoto» esplicito. Si può aggiungere dopo senza migrazione (`mode: "merge"`).
4. **Gruppi di telefoni** con modelli dei tasti per gruppo (FreePBX).
   - Utile con centinaia di telefoni; per un tenant tipico (10-50 telefoni) è un concetto in
     più. Backlog della Fase 11.

## 7. Modello dati

### 7.1 Catalogo (costante nel codice)

`ModelInfo` cresce **[scelta mia]**:

| Campo | Tipo | Note |
|---|---|---|
| `vendor` | `Vendor` | `yealink`, `snom`, `grandstream`, `fanvil`, `poly`, `gigaset` |
| `model` | `&str` | come lo mostra il produttore, senza spazi (`GRP2614`, `VVX450`, `EdgeE450`, `N870`) |
| `family` | `&str` | come oggi |
| `kind` | `DeviceKind` | `desk` (telefono fisso) o `dect_base` (base DECT) |
| `lines` | `u8` | account SIP del modello; per una base DECT, i portatili che il provisioning può configurare |
| `keys` | `u16` | tasti programmabili del telefono, pagine comprese, numerati da 1; 0 per le basi DECT |
| `expansion` | `Option<&ExpansionInfo>` | modulo di espansione: `name`, `keys` (pagine comprese), `max_modules` |
| `common_file` | `Option<&str>` | file comune del modello; `None` se il produttore non ne chiede uno |

I tasti si numerano **in modo lineare** (1…`keys`), senza il concetto di pagina: Yealink
(`linekey.N`), Snom (`fkey idx`), Grandstream (VPK/MPK), Fanvil (DSS) e Poly (`lineKey.N`)
numerano così i tasti delle pagine successive **[scelta mia]**.

Modelli del catalogo. I numeri di linee e tasti sono valori di partenza: il Task 1 li confronta
con le schede tecniche dei produttori e li corregge **[da verificare]**.

| Produttore | Modello | Tipo | Linee | Tasti | Espansione | File comune |
|---|---|---|---|---|---|---|
| Yealink | T31P, T31G | fisso | 2 | 2 | — | `y000000000123.cfg` |
| Yealink | T33G | fisso | 4 | 4 | — | `y000000000124.cfg` |
| Yealink | T43U | fisso | 12 | 21 | EXP43, 60 tasti, 3 moduli | `y000000000107.cfg` |
| Yealink | T44U | fisso | 12 | 21 | EXP43, 60 tasti, 3 moduli | `y000000000173.cfg` |
| Yealink | T46U | fisso | 16 | 27 | EXP43, 60 tasti, 3 moduli | `y000000000108.cfg` |
| Yealink | T48U | fisso | 16 | 29 | EXP43, 60 tasti, 3 moduli | `y000000000109.cfg` |
| Yealink | T53, T53W | fisso | 12 | 21 | EXP50, 60 tasti, 3 moduli | `y000000000095.cfg` |
| Yealink | T54W | fisso | 16 | 27 | EXP50, 60 tasti, 3 moduli | `y000000000096.cfg` |
| Yealink | T57W | fisso | 16 | 29 | EXP50, 60 tasti, 3 moduli | `y000000000097.cfg` |
| Yealink | W60B | base DECT | 8 | 0 | — | `y000000000077.cfg` |
| Yealink | W70B | base DECT | 10 | 0 | — | `y000000000146.cfg` |
| Yealink | W80B | base DECT | 100 | 0 | — | `y000000000103.cfg` |
| Snom | D713 | fisso | 4 | 4 | — | `snomD713.htm` |
| Snom | D717 | fisso | 6 | 18 | D7, 48 tasti, 3 moduli | `snomD717.htm` |
| Snom | D735 | fisso | 12 | 32 | D7, 48 tasti, 3 moduli | `snomD735.htm` |
| Snom | D785 | fisso | 12 | 24 | D7, 48 tasti, 3 moduli | `snomD785.htm` |
| Snom | D862 | fisso | 12 | 32 | D7, 48 tasti, 3 moduli | `snomD862.htm` |
| Snom | D865 | fisso | 12 | 40 | D7, 48 tasti, 3 moduli | `snomD865.htm` |
| Grandstream | GRP2602 | fisso | 4 | 4 | — | `cfggrp2602.xml` |
| Grandstream | GRP2612 | fisso | 2 | 16 | — | `cfggrp2612.xml` |
| Grandstream | GRP2613 | fisso | 3 | 24 | — | `cfggrp2613.xml` |
| Grandstream | GRP2614 | fisso | 4 | 24 | GBX20, 40 tasti, 2 moduli | `cfggrp2614.xml` |
| Grandstream | GRP2615 | fisso | 5 | 40 | GBX20, 40 tasti, 2 moduli | `cfggrp2615.xml` |
| Grandstream | GRP2616 | fisso | 6 | 24 | GBX20, 40 tasti, 2 moduli | `cfggrp2616.xml` |
| Grandstream | GXP1628 | fisso | 2 | 8 | — | `cfggxp1628.xml` |
| Grandstream | GXP1630 | fisso | 3 | 8 | — | `cfggxp1630.xml` |
| Grandstream | GXP2135 | fisso | 8 | 32 | — | `cfggxp2135.xml` |
| Grandstream | GXP2160 | fisso | 6 | 24 | GXP2200EXT, 40 tasti, 4 moduli | `cfggxp2160.xml` |
| Grandstream | GXP2170 | fisso | 6 | 48 | GXP2200EXT, 40 tasti, 4 moduli | `cfggxp2170.xml` |
| Fanvil | X3U | fisso | 6 | 3 | — | nessuno |
| Fanvil | X4U | fisso | 12 | 30 | — | nessuno |
| Fanvil | X5U | fisso | 16 | 30 | — | nessuno |
| Fanvil | X6U | fisso | 20 | 60 | — | nessuno |
| Fanvil | X210 | fisso | 20 | 106 | — | nessuno |
| Poly | VVX150 | fisso | 2 | 2 | — | `000000000000.cfg` |
| Poly | VVX250 | fisso | 4 | 4 | — | `000000000000.cfg` |
| Poly | VVX350 | fisso | 6 | 6 | — | `000000000000.cfg` |
| Poly | VVX450 | fisso | 12 | 12 | — | `000000000000.cfg` |
| Poly | EdgeE220 | fisso | 4 | 4 | — | `000000000000.cfg` |
| Poly | EdgeE350 | fisso | 8 | 8 | — | `000000000000.cfg` |
| Poly | EdgeE450 | fisso | 12 | 12 | — | `000000000000.cfg` |
| Poly | EdgeE550 | fisso | 16 | 16 | — | `000000000000.cfg` |
| Gigaset | N610 | base DECT | 8 | 0 | — | nessuno |
| Gigaset | N670 | base DECT | 20 | 0 | — | nessuno |
| Gigaset | N870 | base DECT | 20 | 0 | — | nessuno |

Note:
- I modelli e i codici dei file comuni Yealink e Snom del pezzo 1 restano quelli verificati
  allora; i numeri di linee e tasti sono nuovi.
- Il W80B è configurato come base singola con il gestore DECT integrato; il multicella con più
  W80B è fuori dal pezzo (§3).
- L'N870 in multicella (più basi) si provisiona come una sola base: è il gestore DECT a
  distribuire gli account. Il limite di 20 linee vale per il provisioning di questo pezzo
  **[scelta mia]**.

### 7.2 Collezione `phones` (DB del tenant): campi nuovi

| Campo | Tipo | Regole |
|---|---|---|
| `extra_lines` | elenco di `{line, extension}` | `line` da 2 a `lines` del modello, senza ripetizioni; `extension` interno esistente, diverso da quello della linea 1 e dalle altre linee; assente nei documenti salvati: vuoto |
| `expansion_modules` | `u8` | da 0 a `max_modules` del modello; 0 se il modello non ha espansione; assente: 0 |
| `overrides` | `{language?, timezone?, time_format?, ringtone?}` | ogni campo assente vuol dire «come il tenant»; assente: tutti ereditati |
| `keys` | `null` oppure elenco di tasti | `null` (o assente): usa il modello del tenant per quel modello di telefono; elenco (anche vuoto): tasti propri |

- **Limite per interno.** Il conteggio dei telefoni di un interno, usato per `max_devices`,
  conta sia la linea 1 sia le linee in più. Lo stesso interno non può comparire due volte sullo
  stesso telefono.
- **Riferimenti.** Un interno su una linea in più blocca la sua cancellazione con
  `Ref::Phone(mac)`, come la linea 1.
- **Cambio di modello.** Se il modello nuovo ha meno linee, meno tasti o niente espansione, la
  modifica è rifiutata con 422 e l'elenco di quello che non ci sta («La linea 3 non esiste sul
  T31G (2 linee)»). Niente tagli silenziosi **[scelta mia]**.
- **Base DECT.** La linea N va al portatile N. Una base DECT non ha tasti: `keys` deve essere
  `null` o vuoto, e il modello dei tasti del tenant non esiste per i modelli `dect_base`.

### 7.3 Tasto

| Campo | Tipo | Regole |
|---|---|---|
| `module` | `u8` | 0 = telefono; 1…`expansion_modules` = modulo di espansione |
| `index` | `u16` | da 1 a `keys` del modello (con `module` 0) o a `expansion.keys` |
| `kind` | uno dei tipi sotto | |
| `label` | stringa facoltativa | al massimo 20 caratteri, senza caratteri di controllo; vuota: etichetta predefinita |

Tipi (`kind`, JSON con `type` e i campi del tipo):

| `type` | Campi | Validazione al salvataggio | Etichetta predefinita |
|---|---|---|---|
| `line` | `line` (1…linee del modello) | linea del modello | «Linea N» |
| `blf` | `extension` | interno esistente nel tenant | nome dell'interno, tagliato a 20 caratteri |
| `park` | `slot` | slot di un lotto di parcheggio esistente | «Parcheggio N» |
| `speed_dial` | `number` | `^[0-9*#+]{1,32}$` | il numero |
| `service` | `code`: `hotdesk_login` (`*11`), `hotdesk_logout` (`*12`), `queue_toggle` (`*45`), `queue_pause` (`*46`), `voicemail` (`*97`) | uno dei cinque | «Accedi postazione», «Esci postazione», «Code», «Pausa code», «Segreteria» |

- Due tasti nella stessa posizione (`module`, `index`): 422.
- Un tasto su un modulo oltre `expansion_modules`: 422 per il telefono; nel modello del tenant
  vale il massimo del modello, e il telefono con meno moduli salta quei tasti (avviso).
- Al massimo `keys + max_modules × expansion.keys` tasti.
- I codici `*45`/`*46` si accettano anche se il tenant non ha code; la pagina mostra un avviso
  «il tenant non ha code: il tasto risponderà con il numero inesistente» **[scelta mia]**.

### 7.4 Collezione `phone_key_templates` (DB del tenant)

- Documento per modello: `{_id: "<vendor>/<modello>", keys: [...], updated_at}`.
- Assente: il modello non ha tasti del tenant.
- Il modello deve essere nel catalogo e di tipo `desk`.
- I tasti `line` del modello non possono superare le linee del modello; un telefono con meno
  linee configurate li salta (avviso).

### 7.5 Collezione `provisioning`, documento `settings`: campi nuovi

| Campo | Predefinito | Regole |
|---|---|---|
| `timezone` | assente | fuso IANA per i telefoni; assente: `TenantSettings.timezone` (oggi l'unica fonte) |
| `time_format` | assente | `h24` \| `h12`; assente: il file non scrive il formato dell'ora e il telefono tiene il suo |
| `ringtone` | `default` | `default` (il file non scrive la suoneria) \| `ring1` … `ring5` |

`language` (già presente, `it`|`en`) resta dov'è: è la lingua predefinita dei telefoni.

### 7.6 Impostazioni effettive

Per ogni campo: override del telefono, altrimenti impostazione del tenant, altrimenti
predefinito. Il fuso del tenant è `provisioning.timezone`, altrimenti `TenantSettings.timezone`.

### 7.7 Backup e migrazioni

- **Backup.** `phone_key_templates` va fra le collezioni incluse.
- **Migrazione del tenant 14** «linee in più dei telefoni: indice di `extra_lines.extension`
  (down: toglie l'indice e cancella `phone_key_templates`)». Nessun documento esistente cambia:
  i campi nuovi hanno tutti un predefinito con `#[serde(default)]`.

## 8. Generazione dei file

### 8.1 Principi (in aggiunta al pezzo 1)

- Ogni produttore nuovo ha un modulo puro (`grandstream.rs`, `fanvil.rs`, `poly.rs`,
  `gigaset.rs`) con snapshot `insta`, test avversari e un esempio registrato del Task 1.
- `PhoneProfile` cambia **[scelta mia]**:
  - `account: Option<Account>` diventa `accounts: Vec<LineAccount>` con
    `LineAccount { line: u8, account: Account, transport: Transport }` (la linea 1 per prima);
  - campi nuovi `keys: Option<Vec<ResolvedKey>>` (`None`: il telefono non ha tasti gestiti),
    `expansion_modules: u8`, `time_format`, `ringtone`;
  - `Debug` scritto a mano: la password di ogni linea è `********`.
- **Tasti risolti.** Una funzione pura `resolve_keys` trasforma i tasti salvati in
  `ResolvedKey { module, index, action, label }` con tre sole azioni per i generatori:
  - `Line { line }`;
  - `Blf { number }` (interni e slot di parcheggio: lo slot è un numero con il suo `hint`);
  - `SpeedDial { number }` (chiamate rapide e codici di servizio).
  Gli scarti (interno cancellato, slot non più in un lotto, linea non configurata, modulo non
  montato) tornano come avvisi, non come errori.
- **Tasti gestiti.** Quando un telefono ha tasti (propri o dal modello del tenant), il file
  scrive **tutte** le posizioni del modello e dei moduli montati: quelle senza tasto come «nessuna
  funzione». Così un tasto tolto sparisce anche dal telefono. Senza tasti gestiti il file non
  scrive nessun tasto e il telefono tiene i suoi **[scelta mia]**.
- **Escape per formato.**
  - Righe `chiave = valore` (Yealink) e `Chiave :valore` (Fanvil): via `\r`, `\n` e i
    caratteri di controllo, lunghezza limitata (`yealink_value`, e una gemella per Fanvil).
  - XML (Snom, Grandstream, Poly, Gigaset): via i caratteri di controllo, poi `xml_escape`,
    negli attributi e nel testo.
- **Compatibilità.** Con una sola linea, nessun tasto e nessun override, i file Yealink e Snom
  sono identici byte per byte a quelli del pezzo 1: gli snapshot del pezzo 1 non cambiano.
- **Nessun dato di altri tenant.** I tasti BLF scrivono solo il numero (che il telefono
  completa con il suo registrar), mai `sip_username` o dati di altri interni.

### 8.2 Nomi dei file

| Produttore | File con MAC (contiene la password) | File con MAC senza segreti | File comuni (senza segreti) |
|---|---|---|---|
| Yealink (fissi e DECT) | `<mac>.cfg` | — | `y000000000<xxx>.cfg` (§7.1) |
| Snom | `<mac>.xml`, `snom<modello>-<MAC>.htm` | — | `snom<modello>.htm` |
| Grandstream | `cfg<mac>.xml` | — | `cfg<modello minuscolo>.xml` |
| Fanvil | `<mac>.cfg` | — | nessuno [da verificare] |
| Poly | `<mac>-yggdrasil.cfg` | `<mac>.cfg` (master) | `000000000000.cfg` (master) |
| Gigaset | `<MAC>.xml` | — | nessuno |

Regole:
- **Nomi ambigui** **[scelta mia]**. Il nome indica un insieme di produttori possibili:
  - `<mac>.cfg` → Yealink, Fanvil o Poly;
  - `<mac>.xml` → Snom o Gigaset.
  Il server serve il file nel formato del produttore **del telefono in inventario** solo se
  quel produttore è nell'insieme. Altrimenti 404, come oggi per un nome Snom chiesto da un MAC
  Yealink.
- **Poly.** `<mac>.cfg` e `000000000000.cfg` sono file «master» senza segreti:
  `CONFIG_FILES="[PHONE_MAC_ADDRESS]-yggdrasil.cfg"`. Il file con la password è
  `<mac>-yggdrasil.cfg`, servito solo a un telefono Poly in inventario. Le altre richieste Poly
  (`<mac>-phone.cfg`, `<mac>-web.cfg`, i registri in `PUT`) ricevono 404 o 405 e non sono
  eventi.
- **Grandstream** chiede anche `cfg<mac>` senza estensione (formato binario) e `cfg.xml`:
  404, non eventi.
- **Gigaset** chiede `provisioning.xml` prima del file con MAC **[da verificare]**: 404, non
  evento.
- I file comuni Poly e Grandstream si servono a chiunque abbia il token, come oggi.

### 8.3 Contenuto per produttore

Le chiavi esatte si verificano nel Task 1; qui c'è quello che ogni file deve contenere.

**Yealink (fissi).** In aggiunta al pezzo 1:
- `account.N.*` per ogni linea in più, con lo stesso schema della linea 1;
- tasti: `linekey.N.type` (15 linea, 16 BLF, 13 chiamata rapida, 0 nessuna), `linekey.N.value`,
  `linekey.N.label`, `linekey.N.line`; moduli: `expansion_module.M.key.N.*` con gli stessi tipi;
- formato dell'ora `local_time.time_format` (1 = 24 ore, 0 = 12 ore) **[da verificare]**;
- suoneria `phone_setting.ring_type = RingN.wav` **[da verificare]**.

**Yealink (DECT W-series).** Stesso formato `.cfg`:
- `account.N.*` per ogni linea;
- `handset.N.incoming_lines = N`, `handset.N.dial_out_lines = N`,
  `handset.N.dial_out_default_line = N`, `handset.N.name` (nome dell'interno) **[da
  verificare sui W70B e W80B: la guida trovata è del W60B]**;
- nessun tasto, nessuna suoneria (si sceglie sul portatile).

**Snom.** In aggiunta al pezzo 1:
- `user_*` con `idx` = linea per ogni linea in più;
- tasti: `<fkey idx="…">` con `line`, `blf <sip:NUMERO@HOST>`, `speed NUMERO`, oppure vuoto;
  etichetta `fkey_label` **[da verificare]**; i tasti del modulo D7 continuano la numerazione
  dopo quelli del telefono **[da verificare]**;
- `time_24_format` `on`/`off`, suoneria `user_ringer` con `RingerN` **[da verificare]**.

**Grandstream (GRP e GXP).** XML `<gs_provision version="1"><mac>…</mac><config version="1">`
con un elemento per P-value:
- account 1: `P271` attivo, `P270` nome, `P47` server SIP, `P35` utente, `P36` autenticazione,
  `P34` password, `P3` nome visualizzato, `P130` trasporto (0 UDP, 1 TCP); gli account 2…N
  hanno blocchi di P-value propri **[da verificare]**;
- provisioning: `P212` = 2 (HTTPS), `P237` = URL del provisioning, `P194` = 1, `P193` = minuti
  di risincronizzazione **[da verificare]**;
- fuso `P64`, lingua `P1362`, formato dell'ora `P122`, suoneria `P104` **[da verificare]**;
- tasti: VPK/MPK con modalità (linea, BLF, chiamata rapida), account, nome e valore; i P-value
  dei tasti differiscono fra GRP e GXP **[da verificare: il Task 1 li prende dai template
  ufficiali di configurazione]**; i tasti del modulo di espansione con i loro P-value.
- File comune `cfg<modello>.xml`: solo provisioning, fuso, lingua e formato dell'ora.

**Fanvil (X).** File di testo `<<VOIP CONFIG FILE>>Version:2.0002`, a sezioni
(`<SIP CONFIG MODULE>`, `<AUTOUPDATE CONFIG MODULE>`, `<DSS CONFIG MODULE>`, …), una riga
`Chiave :valore` per impostazione **[da verificare: alcune versioni del firmware usano un XML
«sysconf»; il Task 1 sceglie il formato accettato dai firmware X-U correnti]**:
- per ogni linea: numero, nome visualizzato, indirizzo e porta del registrar, utente,
  password, abilitazione, trasporto;
- provisioning: protocollo HTTPS, URL, intervallo;
- tasti DSS: tipo (linea, BLF, chiamata rapida), valore (`NUMERO@LINEA/b` per il BLF
  **[da verificare]**), etichetta.

**Poly (VVX ed Edge E).**
- Master (`000000000000.cfg` e `<mac>.cfg`): `<APPLICATION APP_FILE_PATH="" CONFIG_FILES="[PHONE_MAC_ADDRESS]-yggdrasil.cfg" …/>`,
  senza segreti; il firmware si gestirà nel pezzo 3.
- File del telefono (`<mac>-yggdrasil.cfg`): XML `<polycomConfig>` con attributi:
  - `reg.N.address`, `reg.N.auth.userId`, `reg.N.auth.password`, `reg.N.displayName`,
    `reg.N.label`, `reg.N.server.1.address`, `reg.N.server.1.port`,
    `reg.N.server.1.transport` (`UDPOnly`, `TCPOnly`) **[da verificare]**;
  - provisioning: `prov.polling.enabled = 1`, `prov.polling.mode = rel`,
    `prov.polling.period` in secondi; URL con `device.prov.serverName` e `device.set = 1`
    **[da verificare: un `device.*` può riavviare il telefono; il Task 1 decide se scriverlo]**;
  - fuso `tcpIpApp.sntp.gmtOffset` e ora legale, lingua `lcl.ml.lang`, formato dell'ora
    `lcl.datetime.time.24HourClock`, suoneria `np.normal.ringing.calls.tonePattern`
    **[da verificare]**;
  - tasti: `lineKey.reassignment.enabled = 1` e `lineKey.N.category` (`Line`, `BLF`,
    `SpeedDial`, `Unassigned`) con `lineKey.N.index`; i BLF in
    `attendant.resourceList.K.address`/`.label`/`.type = normal`; le chiamate rapide come voci
    della rubrica locale con `speedDial` oppure come `efk` **[da verificare: il Task 1 sceglie
    il meccanismo più semplice che funziona su VVX e su Edge E]**.

**Gigaset (N610, N670, N870).** XML `<provisioning version="1.1" productID="…"><nvm>` con
`<param name="…" value="…"/>` **[da verificare: nomi dei parametri, `productID` di ogni base,
assegnazione dell'account N al portatile N, risincronizzazione periodica]**:
- per ogni linea: server, utente, autenticazione, password, nome visualizzato, trasporto,
  account assegnato al portatile N in entrata e in uscita;
- provisioning: URL e intervallo;
- fuso e lingua della base; formato dell'ora se la base lo prevede; nessun tasto, nessuna
  suoneria.
- Se il Task 1 non trova il formato per assegnare l'account a un portatile, il file assegna
  solo gli account e la documentazione spiega l'assegnazione dalla pagina web della base
  (ripiego dichiarato nei vincoli del Task 1).

### 8.4 Impostazioni comuni

- **Lingua** `it`|`en` → valore del produttore (tabella del Task 1).
- **Fuso** IANA → valore del produttore. I fusi fuori tabella seguono la regola del pezzo 1:
  lo scarto da UTC dove il produttore lo accetta, altrimenti nessun valore.
- **Formato dell'ora** `h24`|`h12` → valore del produttore; non impostato (né sul telefono né
  sul tenant), oppure senza una chiave del produttore: nessun valore.
- **Suoneria** `default` → nessuna chiave; `ring1`…`ring5` → la suoneria N del produttore
  (tabella del Task 1). Le basi DECT ignorano la suoneria.

### 8.5 Anteprima

L'anteprima (§9.7 del pezzo 1) vale per tutti i produttori: password di **ogni** linea a
`********` e token a `<token>`, sostituiti nel profilo prima della generazione. Per Poly
l'anteprima mostra il file `<mac>-yggdrasil.cfg`, che è quello con la password.

## 9. Sicurezza

Valgono tutte le regole del pezzo 1 (token, MAC in inventario, solo HTTPS, `prov_scan`,
limite di frequenza, segreti mai nei log). In più:

- **Nomi ambigui** (§8.2): il file nel formato sbagliato non esce mai. Un nome che il
  produttore del telefono non chiede riceve 404 e non è un evento (nome non riconosciuto con
  un MAC noto, §9.4 del pezzo 1).
- **Master Poly senza segreti**: un test controlla che nessun file master contenga password,
  nome utente o nome dell'interno.
- **Etichette dei tasti**: pulite all'ingresso (niente caratteri di controllo, 20 caratteri) e
  di nuovo all'uscita con l'escape del formato. Test avversari per ogni produttore.
- **Tasti BLF e parcheggio**: solo interni e slot del tenant del telefono, verificati al
  salvataggio; in generazione un riferimento orfano si salta.
- **`Debug` a mano** su `LineAccount`, `PhoneProfile` e `Extension`: la password non compare
  mai; un test per tipo.
- **Nessuna rotta pubblica nuova**: i file nuovi passano dalla rotta `/_prov/{token}/{file}`
  del pezzo 1, e l'insieme di `PublicRoute` resta di due voci.

## 10. REST

### 10.1 Tenant

Tutte le rotte richiedono la sessione del tenant e dichiarano il permesso del modulo `Phones`.

| Metodo e percorso | Permesso | Note |
|---|---|---|
| `GET /{slug}/phones/models` | `Elenco` | catalogo: produttore, modello, tipo, linee, tasti, espansione |
| `POST /{slug}/phones`, `PUT /{slug}/phones/{mac}` | `Scrittura` | campi nuovi `extra_lines`, `expansion_modules`, `overrides`; in `PUT` un campo assente tiene il valore salvato, un campo presente (anche vuoto) lo sostituisce |
| `GET /{slug}/phones/{mac}` | `Lettura` | in più: linee, espansione, override, impostazioni effettive, origine dei tasti (`template`, `custom`, `none`), avvisi nuovi |
| `GET /{slug}/phones/{mac}/keys` | `Lettura` | `{mode: "inherit"\|"custom", keys, effective: [tasti risolti], warnings}` |
| `PUT /{slug}/phones/{mac}/keys` | `Scrittura` | `{mode: "inherit"}` oppure `{mode: "custom", keys: [...]}` |
| `GET /{slug}/phone-templates` | `Lettura` | modelli dei tasti del tenant: modello, numero di tasti, telefoni che lo usano |
| `GET /{slug}/phone-templates/{vendor}/{model}` | `Lettura` | 404 se il tenant non ne ha uno |
| `PUT /{slug}/phone-templates/{vendor}/{model}` | `Scrittura` | crea o sostituisce; 422 per un modello DECT o fuori catalogo |
| `DELETE /{slug}/phone-templates/{vendor}/{model}` | `Scrittura` | 204; i telefoni `inherit` di quel modello tornano senza tasti gestiti |
| `GET`/`PUT /{slug}/provisioning` | come oggi | campi nuovi `timezone`, `time_format`, `ringtone`; in `PUT` un campo assente tiene il valore salvato |

Avvisi nuovi del dettaglio (`PhoneWarning`): `tasto_orfano` (con posizione e motivo),
`linea_senza_interno` (un tasto `line` su una linea non configurata),
`modulo_non_montato`, `codice_coda_senza_code`.

### 10.2 Piattaforma

Nessuna rotta nuova: le impostazioni di piattaforma del pezzo 1 non cambiano.

## 11. ACL

Nessun modulo nuovo: tasti, modelli dei tasti e impostazioni del telefono stanno nel modulo
`Phones` **[scelta mia]**. `Lettura` legge tasti e modelli; `Scrittura` li cambia. Il seed resta
alla versione 7.

## 12. Web (solo componenti rust-ui, a tutta larghezza)

- **Pagina «Telefoni»**, scheda nuova **«Modelli dei tasti»**: Data Grid dei modelli di
  telefono fissi con il numero di tasti configurati e i telefoni che li usano; «Modifica» apre
  l'editor dei tasti del modello.
- **Editor dei tasti** (componente unico per modello e telefono):
  - una Data Grid con una riga per posizione del telefono e dei moduli (colonna «Posizione»:
    «Tasto 5» o «Modulo 1, tasto 12»);
  - per riga: Select del tipo, campo del valore che cambia col tipo (Select degli interni, Select
    degli slot di parcheggio, Input del numero, Select dei codici di servizio, Select della
    linea), Input dell'etichetta;
  - righe vuote compresse dietro un pulsante «Mostra tutte le posizioni»;
  - salvataggio unico, errori di validazione sulla riga, toast Sonner per l'esito.
- **Pagina del telefono**:
  - campi nuovi nella modifica: linee in più (una riga per linea con il Select dell'interno;
    per una base DECT l'etichetta è «Portatile N»), moduli di espansione (Select da 0 al
    massimo), override (Select «Come il tenant» più i valori);
  - scheda **«Tasti»**: Radio Group «Come il modello del tenant» / «Tasti propri», con
    «Personalizza partendo dal modello»; l'editor; la tabella dei tasti effettivi con gli
    avvisi;
  - l'anteprima mascherata mostra già i tasti.
- **Scheda «Impostazioni»**: in più fuso dei telefoni (Select dei fusi, con «Come il tenant»),
  formato dell'ora, suoneria.
- **Testi condivisi** con la TUI in `yggdrasil-ui/src/phones.rs` (etichette dei tipi, dei
  codici di servizio, delle impostazioni, avvisi). Il catalogo della UI non è più una copia: la
  UI riceve i modelli dal server (`GET /{slug}/phones/models` o la server function
  corrispondente) **[scelta mia]**.
- Nessun controllo nativo (guardia `no_raw_controls`); screenshot chiaro e scuro a 1440 e
  a 390.

## 13. TUI

- **Sezione «Telefoni»**:
  - nel form del telefono, linee in più, moduli e override;
  - nel dettaglio, la vista «Tasti» con l'elenco effettivo e gli avvisi, e la modifica tasto per
    tasto (tipo, valore, etichetta) o il ritorno a «come il modello»;
  - vista «Modelli dei tasti» con elenco, modifica e cancellazione (conferma).
- **Impostazioni** del provisioning con fuso, formato dell'ora e suoneria.
- **`--raw`**: le operazioni `phone_keys_get` e `phone_templates_list` danno JSON per la prova.
- Stessi permessi, testi e messaggi della web.

## 14. Audit

- **Tenant** (`audit_log`):
  - `phone.create`, `phone.update` come oggi (soggetto: MAC);
  - `phone.keys` (soggetto: MAC, più `modello` o `propri`);
  - `phone_template.set`, `phone_template.delete` (soggetto: `yealink/T54W`);
  - `provisioning.settings` come oggi, anche per i campi nuovi.
- Nessun segreto nei soggetti: i tasti non ne hanno, e le linee in più compaiono solo per
  numero di interno.

## 15. `check-security`

Nessun controllo nuovo: il pezzo non apre canali né cambia la superficie di rete
**[scelta mia]**. Il controllo 14 del pezzo 1 resta com'è.

## 16. Prova end-to-end: sezione 16p

Nuova sezione `16p` in `packaging/test/in-container-test.sh`, eseguita su **debian-12** e
**alpine-3.22**, dopo la 16o. Riusa la preparazione della 16o: configurazione `direct_tls` di
breve durata, CA locale, `prov-ca`, `prov-get`, provisioning acceso con `public_url` e
`sip_host`.

**Preparazione.**
- Interni nuovi in acme: `192`, `193`, `194`, `195`, `196`; un lotto di parcheggio `p16p` con
  numero `7160` e slot `7161`-`7163`.
- Telefoni (MAC inventati, prefissi dei produttori **[da verificare]** non necessari):
  - Grandstream GRP2614 `00:0B:82:AA:16:11` → 192;
  - Fanvil X4U `0C:38:3E:AA:16:12` → 193;
  - Poly VVX450 `64:16:7F:AA:16:13` → 194;
  - Poly EdgeE450 `48:25:67:AA:16:14` → 194 su un secondo dispositivo (con `max_devices = 2`);
  - Yealink W70B `80:5E:C0:AA:16:15` → 195, linea 2 → 196;
  - Gigaset N870 `7C:2F:80:AA:16:16` → 196 su un secondo dispositivo (con `max_devices = 2`),
    linea 2 → 192 (con `max_devices = 2` anche su 192).
- Un sottocomando nuovo di `packaging/test/sipp/run.sh`, `sipp-subscribe`, con uno scenario
  `subscribe.xml` (SUBSCRIBE `Event: dialog` con autenticazione digest, attesa del `NOTIFY`).

**Casi.**
1. **Catalogo.** `GET /acme/phones/models` contiene i sei produttori, con linee e tasti; un
   modello DECT ha `keys = 0`.
2. **Grandstream.** `cfg000b82aa1611.xml` in HTTPS: 200, XML ben formato, contiene `acme-192` e
   la password di 192. `cfggrp2614.xml` non contiene nessuna password. SIPp si registra come
   192 con utente e password estratti dal file e riceve 200 OK.
3. **Fanvil.** `0c383eaa1612.cfg` contiene la password di 193 su una riga sola per chiave; una
   seconda registrazione SIPp con le credenziali estratte riceve 200 OK.
4. **Poly.** `64167faa1613.cfg` (master) e `000000000000.cfg` non contengono password e citano
   `-yggdrasil.cfg`; `64167faa1613-yggdrasil.cfg` è XML ben formato e contiene la password di
   194; anche per l'Edge E450.
5. **Nomi ambigui.** `805ec0aa1615-yggdrasil.cfg` (MAC Yealink) → 404; `7c2f80aa1616.cfg`
   (MAC Gigaset, nome Yealink/Fanvil/Poly) → 404; nessun evento `prov_scan`.
6. **DECT Yealink.** `805ec0aa1615.cfg` contiene `account.1` di 195 e `account.2` di 196, con
   `handset.2.incoming_lines = 2`. SIPp si registra come 196 con le credenziali della linea 2.
7. **DECT Gigaset.** `7C2F80AA1616.xml` è XML ben formato e contiene le password di 196 e 192.
8. **Modello dei tasti.** Il modello del tenant per il T54W della 16o (telefono di 190) con: BLF
   191, parcheggio 7161, chiamata rapida `0612345678`, servizio `voicemail`, linea 1. Il file
   di 190 contiene `linekey` per i cinque tasti e «nessuna funzione» per le altre posizioni.
9. **Tasti propri.** Il telefono di 190 passa a `custom` con un solo BLF 192: il file ha solo
   quel tasto. Il ritorno a `inherit` rimette i cinque tasti.
10. **BLF su Asterisk.** SIPp come 190 manda `SUBSCRIBE` per `191` con `Event: dialog`: 200 OK e
    un `NOTIFY` con lo stato. Lo stesso per lo slot `7161`.
11. **Validazione.** BLF a un interno inesistente: 422. Slot `7170`, fuori dai lotti: 422.
    Tasto 30 su un T54W: 422. Linea 3 su un T31G: 422. Una linea in più verso un interno pieno:
    409 con il testo del limite. Tasti su un W70B: 422.
12. **Orfani.** Cancellare l'interno 192 è rifiutato (linea del Grandstream e linea 2 del
    Gigaset: 409 con i riferimenti). Un BLF verso un interno cancellato (un interno di prova
    `197` creato e poi cancellato) non blocca: dopo la cancellazione il file del telefono non ha
    più quel tasto e il dettaglio ha l'avviso `tasto_orfano`.
13. **Impostazioni ereditate.** Con `time_format = h12` nel tenant, i file di Yealink,
    Grandstream e Poly cambiano il formato dell'ora; con l'override `h24` sul Grandstream solo il
    suo file torna a 24 ore. `ringtone = ring2` cambia la suoneria nei file dei fissi e non nei
    file DECT.
14. **`PUT` parziale.** Un `PUT /acme/phones/{mac}` senza `extra_lines` sul W70B tiene la linea
    2.
15. **Pezzo 1 intatto.** Prima del caso 8 (nessun modello dei tasti, nessuna impostazione nuova),
    il file Snom del telefono di 191 della 16o non contiene `fkey`, `time_24_format` né
    `user_ringer`, e il file Yealink di 190 non contiene `linekey`. L'identità byte per byte
    la provano gli snapshot del pezzo 1.
16. **Pannello e permessi.** `/acme/admin/phones` con la scheda «Modelli dei tasti» risponde 200
    all'amministratore e 403 senza `Phones`; un ruolo `Phones: Lettura` riceve 403 su
    `PUT /acme/phones/{mac}/keys`. L'HTML della pagina del telefono W70B non contiene le
    password di 195 e 196.
17. **TUI.** `yggdrasil tui --raw` con `phone_keys_get` sul telefono di 190 dà i tasti effettivi.
18. **Segreti e audit.** Nel log del servizio, in `audit_log` e in `platform_audit` non compaiono
    le password di 192-196; compaiono `phone.keys`, `phone_template.set` e
    `phone_template.delete`.

Limite dichiarato: nessun telefono fisico, come nel pezzo 1. Se l'utente ha uno dei modelli, la
prova a mano (tasti, BLF, DECT) va nel report del mattino.

## 17. Task 1: verifiche prima di costruire

1. **Formati dei produttori nuovi**, dalla documentazione ufficiale, con un esempio registrato
   per ognuno:
   - Grandstream: nomi dei file e ordine, P-value degli account 1…N, del provisioning, di fuso,
     lingua, formato dell'ora e suoneria, dei VPK (GRP) e MPK/VPK (GXP), dei moduli GBX20 e
     GXP2200EXT;
   - Fanvil: formato accettato dai firmware X-U (testo o XML), nome del file con MAC, file
     comune se esiste, chiavi di linea, provisioning e DSS;
   - Poly: master e `CONFIG_FILES`, parametri `reg.*`, `prov.polling.*`, `device.prov.*`,
     `lineKey.*`, `attendant.resourceList.*`, chiamate rapide, fuso, lingua, formato dell'ora
     e suoneria, identici o no fra VVX ed Edge E;
   - Gigaset: nome del file, `productID` di N610/N670/N870, parametri degli account, del
     portatile, del provisioning, del fuso e della lingua;
   - Yealink W-series: codici dei file comuni W60B/W70B/W80B e parametri `handset.N.*`;
   - Yealink e Snom fissi: chiavi dei tasti, dei moduli, del formato dell'ora e della suoneria.
2. **Catalogo**: linee, tasti (pagine comprese) e moduli di espansione di ogni modello, dalle
   schede tecniche; correzione della tabella §7.1.
3. **User-Agent** dei produttori nuovi per la scheda «Sconosciuti».
4. **BLF**: dai test di `config_gen`, il `context` di un endpoint (classe, postazione, nessuna
   classe) include il context interno dove stanno gli `hint`? Se no, il piano aggiunge
   `subscribe_context` agli endpoint.
5. **Snapshot del pezzo 1**: un test che rigenera i file Yealink e Snom del pezzo 1 e li
   confronta con gli snapshot, da tenere verde a ogni task.

## 18. Lasciato a chi costruisce

- La forma esatta degli enum dei tasti e del JSON, purché rispetti i nomi della §7.3.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano e senza segreti.
- La scelta fra P-value e nomi «alias» per Grandstream, se il Task 1 trova che gli alias sono
  documentati meglio; il piano parte dai P-value.

## 19. Scelte prese in autonomia

1. Ruling: modello dei tasti del tenant per modello di telefono, con override completo per
   telefono (`inherit`/`custom`), non fusione per posizione — si capisce subito cosa ha un
   telefono e un cambio del modello non tocca i telefoni personalizzati — costo: per cambiare
   un tasto si copia il modello; la fusione si aggiunge dopo con `mode: "merge"` senza
   migrazione.
2. Ruling: niente gruppi di telefoni — per 10-50 telefoni il modello per tipo di telefono basta
   — costo: un tenant con due reparti e lo stesso modello usa `custom` su uno dei due fino alla
   Fase 11.
3. Ruling: tasti numerati in modo lineare, senza pagine — i produttori del catalogo numerano
   così i tasti delle pagine — costo: la pagina mostra «Tasto 14» invece di «Pagina 2, tasto
   4».
4. Ruling: tre azioni per i generatori (linea, BLF, chiamata rapida); lo slot di parcheggio è un
   BLF sul numero dello slot e i codici di servizio sono chiamate rapide — gli `hint` degli slot
   esistono già e i codici non hanno stato — costo: nessuna lampada sui tasti di servizio.
5. Ruling: premere un tasto BLF chiama l'interno; nessuna risposta per assente — il dialplan non
   ha un codice di pickup — costo: per rispondere al posto di un collega serve un pezzo futuro
   (codice di pickup più chiave del produttore).
6. Ruling: BLF e parcheggio non bloccano la cancellazione di interni e lotti; la generazione li
   salta con un avviso — è la regola dei membri dei ring group e degli operatori delle code —
   costo: un tasto può restare «morto» finché qualcuno guarda gli avvisi.
7. Ruling: le linee in più bloccano la cancellazione dell'interno (`Ref::Phone`) e contano per
   `max_devices` — una linea è un account registrato, come la linea 1 — costo: un passo in più
   per chi cancella un interno su una base DECT.
8. Ruling: quando i tasti sono gestiti, il file scrive tutte le posizioni (le vuote come
   «nessuna funzione»); senza tasti gestiti non ne scrive nessuna — così un tasto tolto sparisce
   dal telefono, e i telefoni del pezzo 1 non cambiano — costo: passare da «gestiti» a «non
   gestiti» (cancellare il modello del tenant) lascia sul telefono gli ultimi tasti scritti.
9. Ruling: nomi ambigui (`<mac>.cfg`, `<mac>.xml`) risolti dal produttore del telefono in
   inventario — il MAC è già la chiave e il produttore è un dato dell'inventario — costo: un
   telefono inserito col produttore sbagliato riceve 404 invece di un file nel formato
   sbagliato, ed è voluto.
10. Ruling: Poly con master senza segreti e file `<mac>-yggdrasil.cfg` con la password — è lo
    schema documentato da Poly (`CONFIG_FILES`) e tiene la password fuori dal file comune —
    costo: un file in più da servire.
11. Ruling: Grandstream con i P-value e non con gli alias — i P-value valgono su GRP e GXP e sono
    nei template ufficiali — costo: file meno leggibili; se il Task 1 trova alias documentati per
    entrambe le famiglie, si passa agli alias senza cambiare l'interfaccia.
12. Ruling: Fanvil nel formato testo `<<VOIP CONFIG FILE>>`, salvo smentita del Task 1 — è il
    formato storico documentato per la serie X — costo: se il firmware X-U corrente vuole l'XML,
    il generatore Fanvil si riscrive (task piccolo e isolato).
13. Ruling: Fanvil e Gigaset senza file comune, salvo che il Task 1 ne trovi uno — senza
    documentazione un nome inventato sarebbe un 404 in più — costo: nessuno, il file con MAC
    basta.
14. Ruling: base DECT come un telefono con più linee, linea N al portatile N — è il modello dei
    produttori (account per portatile) e riusa linee e `max_devices` — costo: un portatile
    accoppiato in una posizione diversa riceve l'account di quella posizione.
15. Ruling: niente tasti per i portatili DECT e niente moduli di espansione Fanvil e Poly —
    formati poco documentati e poco usati negli uffici tipici — costo: backlog della Fase 11.
16. Ruling: W80B come base singola e N870 come un'unica base anche in multicella, con al più 20
    linee per Gigaset — il multicella si gestisce sul gestore DECT — costo: un multicella con più
    di 20 portatili si completa a mano fino alla Fase 11.
17. Ruling: cambio di modello rifiutato con 422 se linee, tasti o moduli non ci stanno, niente
    tagli silenziosi — un tasto che sparisce senza avviso è peggio di un errore — costo: un
    passo in più (togliere i tasti) per chi cambia modello.
18. Ruling: in `PUT` un campo nuovo assente tiene il valore salvato — è la lezione del pezzo 1
    (`PUT /platform/security/access`) — costo: per svuotare un campo bisogna mandarlo vuoto.
19. Ruling: formato dell'ora e suoneria «non gestiti» finché qualcuno li imposta (`time_format`
    assente, `ringtone = default`), e allora il file non li scrive — i file del pezzo 1 restano
    identici e un telefono tiene le scelte fatte a mano — costo: per tornare a 24 ore dopo le 12
    bisogna scegliere «24 ore», non «non gestito».
20. Ruling: impostazioni del telefono in `provisioning.settings` (tenant) e `overrides` nel
    telefono, con il fuso dei telefoni facoltativo che altrimenti segue il fuso del tenant — un
    solo posto per le impostazioni dei telefoni e nessuna migrazione — costo: due fusi
    configurabili (tenant e telefoni) da spiegare nella pagina.
21. Ruling: suoneria astratta `default`, `ring1`…`ring5` — i produttori hanno nomi diversi e
    `default` lascia il telefono com'è — costo: le suonerie oltre la quinta si scelgono sul
    telefono.
22. Ruling: lingue solo `it` ed `en` — sono le lingue del pannello e del pezzo 1 — costo: un
    cliente estero sceglie la lingua sul telefono fino a quando si allarga la tabella.
23. Ruling: nessun modulo ACL nuovo, tutto in `Phones` — tasti e modelli sono parte della
    gestione dei telefoni — costo: chi gestisce i telefoni gestisce anche i tasti.
24. Ruling: il catalogo della UI arriva dal server invece di essere una copia — la copia di 17
    modelli diventerebbe di oltre 40, con linee e tasti, e il test di allineamento non
    basterebbe — costo: una server function in più.
25. Ruling: `PhoneProfile.account` diventa `accounts: Vec<LineAccount>` — più linee servono a
    tutti i produttori e alle basi DECT — costo: il refactor tocca i due generatori del pezzo 1,
    protetto dagli snapshot invariati.
26. Ruling: `Debug` a mano su `Extension` in questo pezzo — il pezzo costruisce profili da
    `Extension` in più punti e un `{:?}` per diagnosi esporrebbe la password — costo: un test
    in più, nessun cambio di comportamento.
27. Ruling: nessun controllo nuovo in `check-security` — il pezzo non cambia la superficie di
    rete — costo nullo.
28. Ruling: `*45`/`*46` accettati anche senza code, con un avviso — un tenant che prepara i
    telefoni prima delle code non deve rifare i tasti — costo: un tasto che risponde «numero
    inesistente» finché le code mancano.
29. Ruling: prova end-to-end con file e registrazioni SIPp, e un `SUBSCRIBE` SIPp per il BLF,
    senza telefoni fisici — il test non ha hardware — costo: tasti e DECT reali si provano solo a
    mano.
