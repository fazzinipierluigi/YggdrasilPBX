# Prove preliminari della directory per i telefoni (Fase 3, pezzo 8, Task 1)

Stato: **chiusa** (ricerca sulla documentazione, nessun hardware, nessun container).
Data: 2026-12-07. Spec: `docs/superpowers/specs/2026-12-07-phase3-phone-directory-design.md`
§7 e §20. Esempi: `crates/yggdrasil-telephony/tests/fixtures/directory/` (scritti a mano,
ognuno dice fonte e assunzioni in un commento in testa; `python3 -c 'import
xml.etree.ElementTree as E,sys; [E.parse(f) for f in sys.argv[1:]]' *.xml`: nessun errore,
e `json.json` si legge con `json.load`).

Metodo: ricerca web e lettura delle pagine con `WebFetch`; i PDF Fanvil scaricati
sono stati letti con `pdftotext`. Dove la pagina ufficiale non era raggiungibile
(`wiki.snom.com` e `service.snom.com` in parte in timeout, `teamwork.gigaset.com` dietro
login, `h30434.www3.hp.com` 403) si è usato uno **specchio o una fonte secondaria**, e lo
si dice di volta in volta: manualslib per le guide Yealink, i forum 3CX e Poly per gli
esempi di campo. Nessun dato dell'utente è stato mandato a servizi esterni (solo
interrogazioni su nomi di prodotto e chiavi di configurazione).

Esito generale: **nessun produttore esce dal pezzo**: tutti e cinque documentano una
rubrica remota o un file di rubrica caricabile da URL. Due punti della spec però cadono:
il segnaposto `#SEARCH` di Yealink (nessuna fonte) e `QueryStringParam` di Snom (la
pagina corrente usa `InputToken`). Il Fanvil perde le chiavi del `<sysConf>` (nessuna
fonte pubblica), vedi Vincoli.

## 1. Yealink (T-series e W-series)

| Domanda | Risposta | Fonte e citazione |
|---|---|---|
| Radice ed elementi | `YealinkIPPhoneDirectory` con `DirectoryEntry`, `Name`, `Telephone`, `Title` opzionale | Blog b.j4.lc/?p=1740 (secondaria): «"MenuItem" becomes "DirectoryEntry", "Prompt" becomes "Name", "URI" becomes "Telephone"», la doc Yealink con `MenuItem` è errata e il telefono non mostra nulla; manuale T54S p.283 (manualslib): «`<DirectoryEntry>`, `<Name>`, `<Telephone>` … We recommend you do not edit these elements» |
| Più `Telephone` e `label` | più `Telephone` per `DirectoryEntry` documentato come formato Yealink-compatibile; `label` **[ASSUNZIONE]** | Guida Yeastar «How to Configure Yealink Remote Phone Books»: un contatto con più `Telephone` e `label` «Office Number», «Mobile Number», «Other Number», ma con radice `YeastarIPPhoneDirectory`; 3CX: «the Mobile label is the one most often displayed». Nessuna pagina Yealink che definisca `label` |
| Chiavi | `remote_phonebook.data.X.url` (fino a 511 caratteri), `remote_phonebook.data.X.name` (fino a 99); X da 1 a 5 (T-series); `remote_phonebook.display_name` (fino a 99, predefinito «Remote Phone Book») | T54S p.285, 286 (manualslib): «X is the phone book ID, from 1 to 5»; esempio p.287 `remote_phonebook.data.1.url = http://192.168.10.25/Menu.xml` / `.name = Yealink` |
| Basi W-series | **valido**; X da 1 a **8** | Guida W60P p.316 (manualslib): «`remote_phonebook.data.X.url` (X ranges from 1 to 8)» |
| `features.remote_phonebook.enable` | 0 = spento, 1 = ricerca del nome per chiamate in ingresso e in uscita; predefinito **0** | T54S p.286: «Specifies whether to query the entry name from the remote phone book for outgoing/incoming calls … Default: 0» |
| `flash_time` | chiave `features.remote_phonebook.flash_time`, **secondi**; permessi 0 (spento) o da **3600 a 1296000**; predefinito 21600 | T54S p.286: «in seconds. For example, 3600 means every hour … Permitted values: 0, or an integer from 3600 to 1296000»; CP860 p.36: «from 3600 to 1296000» |
| `#SEARCH` e ricerca vuota | **non documentato**: nessuna pagina ufficiale né secondaria; la ricerca Yealink sul telefono è sulla cache locale della rubrica | Ricerche «#SEARCH» senza risultati; Yeastar: la ricerca si fa sul telefono (`flash_time`: cache locale). **[ASSUNZIONE]** nessuna ricerca remota |
| Tetto | fino a **5** rubriche remote (T), **8** (W); consigliati meno di 3000 contatti (T40P/G, T23P/G, T21 E2, T19 E2) o 5000 (altri); file sotto 750 KB (T19/T21/T23/T40) o 1,5 MB (T27, T41, T42, T46, T48) | T54S p.283: «we recommend you to download less than 3000» / «5000»; p.285 «under 750K … 1.5M» |
| `linekey.N.type` | **22** = «XML Group» (rubrica remota), indice con `linekey.N.xml_phonebook` (0-4 nel file, 1-5 nella pagina web), **non** `value`; 61 = «Directory» (rubrica locale/elenco) | Tabella tipi su yay.com/faq/voip-phones/yealink-line-key-values (secondaria); forum FreePBX (EPM, 58547): «the setting goes in the `xml_phonebook` field rather than `value`», esempio `linekey.11.type = 22`; Ringlogix: `programablekey.2.type="22"` apre la rubrica remota. **[ASSUNZIONE]** vale per T4x/T5x, da verificare |
| Duplicati | più voci con lo stesso nome: solo la prima vale (importazione locale) | Generatore Yealink citato nei risultati 3CX; **[ASSUNZIONE]** vale anche per la remota |

## 2. Snom

| Domanda | Risposta | Fonte e citazione |
|---|---|---|
| tbook, `complete` | `<tbook complete="true">`: il tbook fornito è completo e sostituisce il precedente (unico modo di cancellare voci via provisioning) | Manuale snom M9 DECT p.42 (manualslib): «tbook complete … defines whether previous address book entries are deleted before new entries load»; wiki Gigaset/Vtech ET685 p.42 (stessa sintassi, secondaria): «When complete="true" is provisioned, the phones know that the provided tbook is complete» |
| Campi di `item` | attributi `context`, `type`, `fav`, `mod`, `index`; figli `name` (M9) o `first_name`/`last_name` (D-series, esempio in forum 3CX), `number`, `number_type` | M9 p.42: «Each contact must sit within its own `<item>` … item context, type, name, number»; `index` 0-99 e «the maximum is 500»; forum 3CX 138484 post 667494 (secondaria): `<item context="" type="none" fav="false" mod="false" index="1"><first_name>…</first_name><last_name>…</last_name><number>…</number><number_type>mobile</number_type>` |
| Più numeri per contatto | l'esempio 3CX usa **MASTER/member** (`type="MASTER"` e un item `member` per numero); la fonte Snom non è raggiunta | forum 3CX: «MASTER/member as described in the Snom wiki». **[ASSUNZIONE]**: il pezzo scrive una voce per numero con il tipo nel nome |
| `number_type` | `mobile` (non `cell`), `business`/`work`, `home`, `sip`, `fax`; i valori esatti dei desk phone non sono in una pagina Snom | 3CX 66804: «Snom changed the numbertype "cell" to "mobile" in newer Firmwares»; Gigaset: `sip`, `home`, `mobile`, `business`; esempio DECT 3CX: `work`, `mobile`. **[ASSUNZIONE]**: `business` per interno e ufficio, `mobile`, `home`, `fax` |
| Tetto | **1000** voci nella rubrica del D785; 500 nell'M9 DECT | Manuale D785 (manualslib p.41/48): «the built-in directory of the phone can hold 1000 entries» |
| Caricamento da URL | `<setting-files>` è «the first XML file provided to the phone» e elenca gli URL degli altri file; la directory può stare nel file delle impostazioni o in un file proprio | Manuale mass deployment Snom serie 3 (manualmachine, secondaria) e guide terze. **[ASSUNZIONE]**: `<settings><tbook complete="true">…</tbook></settings>` in un file referenziato da `<setting-files><file url="…"/>` (la forma `<file url>` non è letta su una pagina Snom) |
| `SnomIPPhoneMenu` | `MenuItem` con attributo **obbligatorio `name`** e sottotag `URL`; attributi `has_scrollbar`, `speedselect`… | service.snom.com, pagina SnomIPPhoneMenu: «Describes a menu entry that targets to either an URL, a key event or an internal callback. Required attribute: name» |
| `SnomIPPhoneDirectory` | «Show a phone book»; `DirectoryEntry` con `Name` e `Telephone`; `Title` | service.snom.com, panoramica XML Minibrowser; forum ip-phone-forum.de. Dimensione massima per pagina non documentata: **[ASSUNZIONE]** 20 voci |
| `SoftKeyItem` | elencato fra i sottotag di `Menu`, non definito sulla pagina letta; forma storica `Name` (F1-F4), `Label`, `URL` | service.snom.com (SnomIPPhoneMenu): «SoftKeyItem … links to the Main Subtags article». **[ASSUNZIONE]** sui figli |
| `SnomIPPhoneInput`, composizione della query | **CORREZIONE**: non `QueryStringParam` ma `Url` con un segnaposto e `InputItem/InputToken`: «All occurrences of the string defined in the InputToken element will be replaced by the entered value» | service.snom.com, pagina SnomIPPhoneInput: esempio `Url … myvar=__X__`, `InputToken __X__`, `InputFlags a`. Il valore non è dichiarato codificato: **[ASSUNZIONE]** nessun escape, quindi il server decodifica `q` come arriva e tollera `+`, `%` e caratteri non ASCII |
| `dkey_directory` e `fkey` `url` | `fkey` ha la forma `<fkey idx="n" context="active" label="…" perm="">argomento</fkey>`; un tasto «Directory» si imposta come «Action URL» con l'URL nel campo numero; il nome `dkey_directory` e il tipo `url …` come argomento **[ASSUNZIONE]** | Manuale D7 p.20 (manualslib): formato `fkey` e esempi `dest`, `speed`, `redirect`, `transfer`; dial9 (secondaria): «Edit the Directory key … change its Type to "Action URL"» e URL nel campo Number; forum Vodia: URL con `auth=basic` sul tasto Directory |

## 3. Grandstream (GRP e GXP)

| Domanda | Risposta | Fonte e citazione |
|---|---|---|
| Formato | `AddressBook` radice (obbligatoria), `version`, `pbgroup{id, name}`, `Contact{FirstName, LastName (almeno uno), Frequent, Phone, Department, Group, Job, Company}`, `Phone{type, phonenumber, accountindex}`; i nomi sono maiuscole-minuscole | XML Phonebook Guide (documentation.grandstream.com/knowledge-base/xml-phonebook-guide/): «the element name is case-sensitive»; «UTF-8 is recommended» |
| Tipi dei numeri | `Work`, `Home`, `Mobile` (la tabella aggiunge `Fax`, `Other`) | stessa guida: «The guide's note lists only "Work", "Home" and "Mobile"»; **CORREZIONE**: `Mobile`, non `Cell` della spec |
| `accountindex` | numero da 0 a 5: **0 = account 1**, 5 = account 6; obbligatorio | stessa guida: «0 = account 1 through 5 = account 6»; **CORREZIONE**: la spec scriveva 1 (= account 2) |
| P-value | `P330` 0 spento, **1 = HTTP, 2 = TFTP, 3 = HTTPS**; `P331` percorso «MUST be in the host/path format» (senza schema); `P332` minuti **da 5 a 720**, 0 = spento (predefinito 0); `P6713`/`P6714` utente e password | GXP Series XML Phonebook Guide (documentation.grandstream.com/knowledge-base/gxp-series-xml-phonebook-guide/). Un documento GVC32XX inverte 1 e 2 (TFTP e HTTP); 3 = HTTPS coincide. **[ASSUNZIONE]** gli stessi P-value per i GRP: la guida avverte che «possono cambiare fra le versioni» |
| Nome del file | «The device will always look for the phonebook file **phonebook.xml** … if no file name is specified in the server path» | stessa guida: il percorso `host/_prov/<token>/dir/<mac>` produce `…/phonebook.xml`; la spec era corretta |
| «Sostituisci» | `P8462` Import Group Method, 0 = **Replace** (predefinito), Append; `P333` «Remove Manually-edited Entries on Download», 0/1, predefinito **1** | GXP guida, tabella P-value |
| Tasto VPK/MPK | **nessuna modalità VPK/MPK «rubrica» documentata**; esiste `P1526` Phonebook Key Function (0 spento, 1 LDAP, 2 rubrica locale, 3 gruppo locale, 4 Broadsoft) che assegna il tasto fisico «Rubrica» alla rubrica locale | stessa guida. **[ASSUNZIONE]**: nessun tasto programmabile per Grandstream |
| Tetto | **GRP2614/2615/2616: 2000**; GRP2610-2613: 1000; GXP16xx: 1000; GXP17xx/21xx: 2000; WP810/822/825: 500 | tabella «Maximum contacts per model» della guida |

## 4. Fanvil (X-U)

| Domanda | Risposta | Fonte e citazione |
|---|---|---|
| Formato | **CORREZIONE**: radice `FanvilIPPhoneDirectory` (anche `IPPhoneDirectory` con un prefisso libero), `Title`, `DirectoryEntry` con `Name`, `Telephone`, `Mobile`, `Other` (e `Ring`, `Group` nell'esempio); compatibile con i file Cisco e Yealink | Fanvil XML Operation Guide v1.1 (fanvil.com, 2018-08-11), «Push DIRECTORY» e §2: «Fanvil telephone sets are compatible with Cisco, Yealink, and Voismart XML files in TEXT, MENU, PHONE DIRECTORY, or EXECUTE format. Users can flexibly add prefixes to the body name»; guida «XML Remote Phonebook» 2014: «The Cisco can be replaced as FanvilIPPhoneDirectory, but the IPPhoneDirectory is fixed», UTF-8 obbligatorio |
| Limite del file | per il push: «a maximum of 8 KB memory to each XML file and discards files larger than 8 KB»; per la rubrica remota nessun limite scritto; segnalato un tetto di 500 voci sull'agenda locale X3G/X4G | stessa guida; forum 3CX 65309 (secondaria). **[ASSUNZIONE]** tetto 500 voci e file piccolo |
| Uno o più URL | più rubriche remote con nome e URL (pagina PHONE, REMOTE CONTACT, Remote Phonebook Settings: «Phonebook Name», «Server URL», «SIP Line», utente e password); X-series: «cloud phonebook» con nome e URL | guida 2014 §5; manuale X4 p.66 (manualslib): «Phonebook name: must; Phonebook URL: must; Access username/password: optional»; X3: l'URL può essere HTTP, HTTPS o FTP e la rubrica è riscaricata a ogni apertura. **[ASSUNZIONE]** un URL per elenco come Yealink |
| Chiavi del `<sysConf>` | **non trovate** su fonti pubbliche; `Auto Pbook Url` esiste ma importa la rubrica **locale** (xml, vcf, csv) | Auto Provision Description v1.1 (fanvil.com, 2018-05-11) §4.4: «Auto Pbook Url :tftp://123:123@172.16.6.70/500.vcf», «The phone book supports three formats: xml, vcf, and csv»; thread 3CX 80500: il telefono non applica il valore. Vodia: nuovi modelli usano `prov/fanvil-sysconf.xml` senza chiavi di rubrica. **[ASSUNZIONE]** nessun tag della rubrica remota |
| Tipo DSS della rubrica | un tasto DSS di tipo «Key Event» con funzione «Phonebook» (rubrica locale); un tasto URL con l'indirizzo di una rubrica XML apre la remota; codici di provisioning non trovati | Manuale X4 (manualslib p.14, 40); manuale C58 p.21 (secondaria): «for a URL key you need to match a XML Phonebook address» |

## 5. Poly (VVX ed Edge E)

| Domanda | Risposta | Fonte e citazione |
|---|---|---|
| File | `<MAC>-directory.xml` sul boot server, globale `000000000000-directory.xml`; il telefono lo cerca e lo carica al boot | Guida CX5500 p.79 (manualslib): «`<MACaddress>-directory.xml` … `000000000000-directory.xml`»; forum Poly: «Upon bootup, each phone looks for the directory file on its boot server» |
| Campi di `item` | `directory/item_list/item` con `ln`, `fn`, **`ct` (contatto, obbligatorio e unico)**, `sd`, `rt`, `dc`, `ad`, `ar`, `bw`, `bb`, `up`; solo UTF-8 | Modulo CPAN `Polycom::Contact::Directory` 0.06 (readme, secondaria) e forum Poly (secondaria): «The contact field is the only required field; without a unique contact field, the phone will not load the contact». Significato di `sd`…`up` non dichiarato dalle fonti |
| Parametri | `feature.directory.enabled`, `dir.local.readonly`, `dir.local.contacts.maxNum`, `dir.search.field` esistono nella guida | Guida CX5500 p.79: «`dir.local.readonly`: specifies whether the local contact directory is read-only»; forum Poly: con `dir.local.readonly="1"` l'utente non può cambiare la rubrica locale (solo le chiamate rapide) |
| `PUT` rifiutato | **non documentato**; i telefoni scrivono le modifiche locali sul boot server, e con la sola lettura non ci sono modifiche da salvare. **[ASSUNZIONE]** un 405 non rompe nulla | forum Poly: «user edits from the phone get uploaded to the provisioning server» |
| Tetto | CX5500: **999** contatti; `dir.local.contacts.maxNum` per modello (esempio: 500 per un VVX500); un thread riporta solo 15 voci caricate per caratteri non validi. VVX moderni ed Edge E: **[ASSUNZIONE]** 500 | Guida CX5500: «The CX5500 system supports up to 999 contacts»; forum Poly |
| Tasto | **nessun tasto della rubrica documentato** per il provisioning; il tasto fisico Directory apre la rubrica locale | assenza di fonti; la spec già saltava il tasto su Poly |

## 6. Comune

- **`If-None-Match`**: **nessun produttore lo documenta** per i file di directory né di configurazione. Documentati altrove: Yealink calcola l'MD5 dei file scaricati (controllo lato telefono) e AudioCodes manda `If-Modified-Since` (non fra i nostri). **[ASSUNZIONE]** nessuno dei cinque manda `If-None-Match`: il 304 della §9.4 non si esercita sul telefono, resta valido per `curl` e JSON.
- **`Cache-Control: private, no-cache`** e `ETag` sul 200: nessuna fonte dice che un produttore rifiuti un 200 con quelle intestazioni; i telefoni documentati scaricano e basta. **[ASSUNZIONE]** accettato da tutti.

## 7. Tabella finale: chiave o elemento → valore confermato

| Voce | Valore | Stato |
|---|---|---|
| Yealink radice | `YealinkIPPhoneDirectory`, `Title`, `DirectoryEntry/Name/Telephone` | fonte secondaria, concorde col manuale |
| Yealink `label` | attributo di `Telephone` | **[ASSUNZIONE]** |
| Yealink URL e nome | `remote_phonebook.data.N.url` / `.name`, N 1-5 (W 1-8) | confermato |
| Yealink ricerca | nessuna; niente `#SEARCH` | **spec corretta** |
| Yealink `features.remote_phonebook.enable` | 0, predefinito 0 | confermato |
| Yealink `flash_time` | secondi, 0 o 3600-1296000, predefinito 21600 | confermato; **spec corretta** (`refresh_min`) |
| Yealink tasto | `linekey.N.type = 22`, `linekey.N.xml_phonebook = <indice 0-4>` | fonte secondaria **[ASSUNZIONE]**; **spec corretta** (non `value`) |
| Snom tbook | `<tbook complete="true">`, `item` (`context`, `type`, `fav`, `mod`, `index`), `first_name`/`last_name`, `number`, `number_type` | parziale |
| Snom `number_type` | `business`, `mobile`, `home`, `fax` | **[ASSUNZIONE]** |
| Snom tetto | 1000 voci (D785) | confermato dal manuale |
| Snom caricamento | `<setting-files><file url=…/>` | **[ASSUNZIONE]** |
| Snom menu | `SnomIPPhoneMenu`, `MenuItem name=` + `URL` | confermato |
| Snom directory | `SnomIPPhoneDirectory`, `DirectoryEntry/Name/Telephone`, `SoftKeyItem{Name, Label, URL}` | parziale, `SoftKeyItem` **[ASSUNZIONE]** |
| Snom input | `SnomIPPhoneInput`, `Url` con token, `InputItem{DisplayName, InputToken, InputFlags, DefaultValue}` | confermato; **spec corretta** (no `QueryStringParam`) |
| Snom tasto | `dkey_directory` = `url <URL>` e `fkey` con argomento `url <URL>` | **[ASSUNZIONE]** |
| Grandstream formato | `AddressBook/Contact/Phone{type, phonenumber, accountindex}` | confermato |
| Grandstream tipi | `Work`, `Home`, `Mobile` (+ `Fax`, `Other`) | confermato; **spec corretta** |
| Grandstream `accountindex` | 0 = account 1 | confermato; **spec corretta** |
| Grandstream `P330/P331/P332` | HTTP 1, HTTPS 3; host/path; minuti 5-720 | confermato su GXP; **spec corretta** (`refresh_min`) |
| Grandstream file | `phonebook.xml` | confermato |
| Grandstream sostituzione | `P8462` = 0 (Replace), `P333` = 1 | confermato su GXP |
| Grandstream tasto | nessuno | **spec corretta** |
| Fanvil radice | `FanvilIPPhoneDirectory`, `Name`, `Telephone`, `Mobile`, `Other` | confermato (push); **spec corretta** |
| Fanvil chiavi sysConf | nessuna | **spec corretta** |
| Fanvil tasto | nessuno | **spec corretta** |
| Poly campi | `ln`, `fn`, `ct` unico e obbligatorio | confermato (secondaria) |
| Poly chiavi | `feature.directory.enabled`, `dir.local.readonly` | confermato per nome |
| Poly `PUT` | 405 | **[ASSUNZIONE]** |
| Poly tasto | nessuno | confermato |

Tetti di voci finali: Yealink 1000 per elenco; Snom tbook 1000; Grandstream 1000 (2000 sui GRP26xx, ma
1000 vale per tutti); Fanvil **500**; Poly 500; JSON pagine di 200; Snom minibrowser 20; ricerca 50.

## Vincoli per i task successivi

Formato: contraddizione o precisazione, correzione, task che la applica.

1. **Yealink, nessun `#SEARCH` e nessuna ricerca remota** (spec §7.2, §7.3, §7.9; Task 4 e 5): la riga della rubrica non ha `?q=#SEARCH`; `q` su `yealink-*.xml` si ignora (resta valido per Snom e JSON). Nella tabella di §7.2 la ricerca Yealink diventa «no (locale al telefono)».
2. **Yealink `flash_time`** (spec §7.3, §10.1; Task 3 e 4): `features.remote_phonebook.flash_time = max(3600, refresh_min × 60)` (permessi 0 o 3600-1296000); `refresh_min` ammette 15-1440 ma sotto 60 la chiave scrive 3600. Il pannello dice che per Yealink il minimo è un'ora. Oppure alzare il minimo di `refresh_min` a 60: scelta del Task 3, il fissato qui è `max(3600, …)`.
3. **Yealink `label`** (Task 4): scrivere `<Telephone label="Ufficio">` come negli esempi; **[ASSUNZIONE]** da confermare sul telefono. Il tipo `interno` ha label «Interno»; `altro` «Altro».
4. **Yealink, tasto** (spec §12.3; Task 4): `linekey.N.type = 22` e `linekey.N.xml_phonebook = <indice dell'elenco «Rubrica» − 1>` (non `value`); fonte secondaria **[ASSUNZIONE]**. Un tasto per elenco non serve: il tasto apre l'elenco indicato, preferibilmente «Rubrica». Sulle W-series il tasto non esiste (già orfano).
5. **Yealink, indici e dimensioni** (Task 4): al massimo 5 righe `remote_phonebook.data.N` sui fissi (tre elenchi al massimo: sempre dentro) e 8 sulle W-series; ogni file sotto 750 KB (T19/T21/T23/T40): con 1000 voci e quattro numeri sono circa 150 KB, quindi `min(max_entries, 1000)` regge, ma il test del Task 4 stampa la dimensione del caso peggiore (nomi di 64 caratteri, 8 numeri).
6. **Snom, `SnomIPPhoneInput` con `InputToken`** (spec §7.4; Task 4): `snom-search-{elenco}.xml` scrive `<Url>…/snom-dir-{elenco}.xml?q=__X__</Url>` e `InputItem` con `InputToken` `__X__`, non `QueryStringParam`. Il server decodifica `q` sia percent-encoded sia grezzo.
7. **Snom, `MenuItem name=`** (Task 4): il menu usa l'attributo `name`; l'esempio è `snom-menu.xml`.
8. **Snom tbook, una voce per numero con il tipo nel nome** (spec §7.4; Task 4): `item` per numero, `last_name` = nome (`Nome (Tipo)` quando il contatto ha più numeri), `first_name` vuoto o il campo del contatto, `number_type` `business`/`mobile`/`home`/`fax`; avvolto in `<settings>`. L'assunzione MASTER/member non si usa.
9. **Snom, caricamento e tasto** (spec §7.4; Task 4): `setting-files` per il tbook e `dkey_directory` = `url <menu>`: **[ASSUNZIONE]**, nessuna fonte Snom raggiunta. Se sul telefono non funziona, il Task 8 lo registra nel backlog; la rubrica Snom resta comunque servita ai due URL.
10. **Snom, tetto** (Task 3): tbook 1000 voci (D785). Gli item sono uno per numero: il taglio conta **voci `item`**, non contatti.
11. **Grandstream** (spec §7.5; Task 4): numeri `Work`, `Mobile`, `Home`, `Fax`, `Other` (mai `Cell`); `accountindex` **0**; `P330` 1 o 3, `P331` host/path senza schema (nome `phonebook.xml` aggiunto dal telefono: la rotta serve `phonebook.xml` come previsto), `P332` = `min(720, max(5, refresh_min))`; `P8462` = 0 (Replace) e `P333` = 1 per sostituire alla ricarica. P-value verificati sui GXP: sui GRP **[ASSUNZIONE]**.
12. **Grandstream, nessun tasto** (spec §12.3; Task 4): il tasto «Rubrica» salta con `tasto_orfano`, motivo «tasto non disponibile su questo modello», come Poly.
13. **Fanvil, radice e chiavi** (spec §7.6; Task 4 e 5): radice `FanvilIPPhoneDirectory` e `Name`/`Telephone`/`Mobile`/`Other` (il file fanvil.xml); **nessuna chiave del `<sysConf>`**: il file di configurazione Fanvil non cambia con la directory accesa; l'URL della directory si mostra nel pannello (tabella dei formati, §15) perché l'amministratore lo digiti in «Remote Phonebook». `directory_none_keeps_files_identical` vale anche con la directory accesa per Fanvil; `directory.url` nei template resta disponibile. Il tasto DSS salta con `tasto_orfano` («tasto non disponibile su questo modello»).
14. **Fanvil, tetto** (Task 3): 500 voci per file, con un solo URL unito; un file Fanvil resta piccolo (il push ha 8 KB).
15. **Poly** (spec §7.7; Task 4): `ct` è obbligatorio e unico: una `item` per numero, con `ct` = numero; **un numero già visto non si ripete** (la seconda `item` con lo stesso `ct` viene scartata dal servitore, il telefono non la caricherebbe). `sd` vuoto, `rt` 0 e gli altri campi a 0 come nell'esempio. Nel `<mac>-yggdrasil.cfg`: `feature.directory.enabled="1"` e `dir.local.readonly="1"`, più `dir.local.contacts.maxNum` = min(`max_entries`, 500) **[ASSUNZIONE]**; un `PUT` riceve 405, comportamento del telefono non documentato.
16. **Poly, tasto** (Task 4): nessun tasto; `tasto_orfano` come previsto.
17. **Poly, tetto** (Task 3): 500 (CX5500 999, VVX a configurazione): **[ASSUNZIONE]**.
18. **`If-None-Match` e `Cache-Control: no-cache`** (spec §9.3, §9.4; Task 5): nessun produttore documentato manda `If-None-Match`: il 304 si implementa lo stesso (costo basso), ma i test lo esercitano con un client HTTP e il Task 8 non lo cerca sul telefono. Il 200 con `ETag` e `private, no-cache` resta.
19. **Spec**: nessun produttore tolto, perimetro invariato; le correzioni dei punti 1, 2, 4, 6, 11, 12, 13 sono per il coordinatore nel testo di §7 e §12.3 (la spec non è riscritta qui). Valori del piano aggiornati nel commit (tetti, Fanvil 500, Snom).
