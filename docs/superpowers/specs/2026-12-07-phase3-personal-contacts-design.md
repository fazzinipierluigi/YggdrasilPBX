# Contatti personali e legame utente-interno (Fase 3, pezzo 7) — spec

Data: 2026-12-07. Catalogo: §7, riga «Rubrica aziendale condivisa, contatti personali UCP»
(`docs/feature-catalog.md`); roadmap Fase 3, pezzo 7 (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`, «Pezzo 7 — Contatti personali e
legame utente-interno»). Parte da `develop` a `794d0bf`, branch `feat/phase3-personal-contacts`.
I pezzi 4 (`feat/phase3-sip-tls`, migrazione del tenant 16, controllo 16), 5
(`feat/phase3-tftp-pnp`, migrazione 17, controllo 17) e 6 (`feat/phase3-contacts`, migrazione
18, seed delle ACL 8, modulo `Contacts`, sezione 16t) non sono ancora in `develop` e vanno uniti
prima di questo. Questo pezzo usa la migrazione del tenant **19** e la sezione **16u** della
prova; **non cambia il seed delle ACL** (resta alla versione 8) e non aggiunge controlli a
`check-security`.

Riferimenti obbligatori del pezzo 6, che questo pezzo riusa e non riscrive:
- spec `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md` (in seguito «spec 6»);
- piano `docs/superpowers/plans/2026-12-07-phase3-contacts.md` («piano 6»);
- prove del Task 1 `docs/progress/tasks/2026-12-07-prova-rubrica.md` («prova 6»), in
  particolare i «Vincoli per i task successivi» 1-5, 7, 9 e 13.

L'utente ha chiesto di procedere in autonomia. Le scelte che le fonti non fissano sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Il pezzo 6 dà al tenant una rubrica condivisa. Ma una parte dei numeri che una persona riceve
sono suoi: il commercialista, un cliente seguito solo da lei, il medico. Metterli nella rubrica
condivisa li mostra a tutti; non metterli lascia il telefono senza nome. Kalliope (WebCTI) e
FreePBX (UCP con Contact Manager) danno a ogni utente una rubrica personale che dà il nome alle
chiamate verso il suo interno. Serve anche un legame fra l'utente del pannello e il suo interno:
oggi i due mondi non si conoscono, e senza legame il centralino non sa di chi sono i contatti da
usare quando squilla l'interno 101. Il pezzo 8 (directory dei telefoni) userà lo stesso legame
per mostrare sul telefono i contatti personali di chi lo usa.

## 2. Obiettivi

1. **Legame facoltativo utente-interno**: un utente del pannello è legato al più a un interno e
   un interno al più a un utente; lo imposta l'amministratore dell'interno.
2. **Contatti personali**: per ogni utente autenticato del tenant, gli stessi campi, regole,
   ricerca e CSV della rubrica condivisa, in una collezione separata e solo sui propri dati.
3. **Pagina «I miei contatti»** nel pannello per ogni utente autenticato, anche senza alcun
   modulo, e REST `/{slug}/me` e `/{slug}/me/contacts…`.
4. **Riservatezza**: nessuna rotta, server function, operazione della TUI, esportazione,
   strumento di supporto o log permette a un altro utente (amministratori compresi) di leggere i
   contatti personali di qualcuno.
5. **Nome del chiamante**: sulle chiamate in entrata che arrivano a un interno legato, il nome
   viene prima dai contatti personali dell'utente legato, poi dalla rubrica condivisa, poi dal
   provider, con l'opzione del tenant del pezzo 6 e una scelta personale dell'utente.
6. **Cancellazione**: i contatti di un utente che non esiste più spariscono da soli; l'utente
   può cancellarli tutti in un colpo.
7. **Audit, backup, TUI** (solo il legame), **prova end-to-end 16u** su debian-12 e alpine-3.22.
8. **Interfacce per il pezzo 8** definite qui (§15), senza costruire la directory.

## 3. Non obiettivi (questo pezzo)

- **Pannello personale completo** (stato, segreteria, chiamate, inoltri): Web CTI della Fase 4.
  Qui entra solo la pagina dei contatti e un riquadro con l'interno legato.
- **Gestione degli utenti del tenant** (creazione, cancellazione, password, ruoli): oggi non
  esiste né nella web né nella TUI (spec TUI della Fase 1, «Gestione utenti, ruoli e tenant:
  non esiste neanche nella web di oggi»); gli utenti oltre al primo si creano in MongoDB. Questo
  pezzo non la aggiunge **[scelta mia]**; espone solo l'elenco minimo degli utenti per scegliere
  il legame (§9.2) e prepara `purge_user_data` per quando arriverà (§8.3).
- **Contatti personali nella TUI**: la TUI è la console dell'amministratore sul server (solo
  root o l'utente del servizio, `tui_channel/mod.rs`); i contatti personali sono un servizio
  per la persona, nel pannello web (§12) **[scelta mia]**.
- **Nome personale quando l'interno non è noto alla rotta**: ring group, code, IVR, paging,
  sale, segreteria come destinazione diretta. Il nome resta quello della rubrica condivisa
  (§7.5).
- **Nome personale su chiamate interne o in uscita**: come nel pezzo 6, solo chiamate in entrata
  dai trunk.
- **Contatti personali nel registro chiamate**: mai (§6.4).
- **Condivisione di un contatto personale con un collega o «promozione» nella rubrica
  condivisa**: backlog.
- **Directory dei telefoni**: pezzo 8 (qui solo le interfacce, §15).

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Un contatto personale letto da un altro**: un amministratore che lo vede nel pannello, nella
  REST, nella TUI, nell'esportazione della rubrica condivisa, nel registro chiamate, nell'audit,
  nel log o in una risposta d'errore; un utente che indovina l'id di un contatto altrui e
  riceve qualcosa di diverso da «non trovato».
- **Una query senza proprietario**: un accesso alla collezione `personal_contacts` che non
  filtra per `owner` (un filtro dimenticato è proprio il rischio che il Ruling 19 della spec 6
  ha evitato separando le collezioni).
- **Due `CURL()` nella stessa chiamata**: `CURLOPT(httpheader)` si somma nel canale (prova 6,
  vincolo 5); il nome personale non deve aggiungere una seconda ricerca.
- **Il nome sbagliato al telefono sbagliato**: i contatti dell'utente di 101 che danno il nome a
  una chiamata che, per una regola d'orario o un IVR, squilla un altro interno.
- **Un tenant senza legami che cambia**: con zero contatti condivisi e zero interni legati,
  `extensions.conf` resta identico byte per byte a quello del pezzo 6.
- **Una chiamata rallentata o persa** per i contatti personali: valgono i tempi e i guasti della
  spec 6 §9.4, con una sola richiesta per chiamata.
- **Dati di un utente cancellato che restano**: contatti personali e legame di un utente che
  non esiste più ancora presenti dopo il passaggio di pulizia.

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-07 (`develop` a `794d0bf`) e sui documenti del pezzo 6.

- **Utenti** (`crates/yggdrasil-auth/src/user.rs`): collezione `users` del database del tenant,
  `_id` = UUID in stringa (`User.user_id`), `username` unico, `display_name`, `email`,
  `cdr_path_view` facoltativo (precedente di una scelta personale salvata dall'utente:
  `ui_cdr::cdr_set_view`). Migrazioni proprie (`USER_MIGRATIONS`, owner `yggdrasil-auth-users`).
  Si creano dal wizard (`setup.rs`) e, nella prova, con `mongosh`.
- **Sessioni e identità**: `auth::authenticate_tenant_user` mette nella richiesta
  `EffectiveRoles`, `Elevated` e `TenantUser(user_id)`; `ui_auth::tenant_principal` e
  `require_tenant_session` fanno lo stesso per le server function. `UiAccess::TenantSession`
  esiste solo per il logout («non espone dati»).
- **ACL** (`crates/yggdrasil-acl`): `PermissionDeclaration` (modulo e livello),
  `PublicRoute` con il test `public_routes` che fissa l'insieme esatto. Nessuna dichiarazione per
  rotte «solo l'utente stesso».
- **Interni** (`crates/yggdrasil-telephony/src/extension.rs`): `_id` = numero; campi aggiornati
  con `$set` mirati (`update_extension`, `set_options`, `set_outbound_caller_id`), quindi un
  campo nuovo non viene azzerato dalle modifiche esistenti; `hot_desk` e `occupant` per le
  postazioni.
- **Login web** (`login.rs::ui_tenant_login`): redirect sempre a `/{t}/`, che richiede
  `Stato: Lettura`; un utente senza ruoli oggi atterra su «Accesso negato».
- **Barra del tenant** (`yggdrasil-ui/src/layout.rs`): `tenant_nav` (usata anche dalla TUI) e
  `tenant_nav_groups` con i gruppi «Panoramica», «Telefonia», «Sistema».
- **Rotte in entrata** (`config_gen.rs::inbound_trunk_context`): passi della rotta, poi per ogni
  regola d'orario un `GotoIf` verso `tenant-{slug}-in_{rotta},{posizione},1` con i passi della
  destinazione della regola; la destinazione predefinita alla fine.
- **Pezzo 6 (da spec e piano)**: `ContactStore { db, collection, owner: Option<String> }` con
  `owner` sempre `None`; `ContactFields`, `validate_contact`, `number_key`, `lookup_keys`, `fold`,
  `caller_label`, `dialplan_safe_name`; CSV in `contacts/csv.rs`; listener `GET /cnam/{slug}?n=&c=&d=`
  con `d` = `<tipo>:<numero>` della destinazione, «validato e ignorato» per il pezzo 7; un solo
  `Gosub(tenant-{slug}-cnam,s,1(<d>))` per rotta, dopo il marcatore `inbound_route` e prima di
  registrazione e regole; context presente solo con almeno un contatto e `caller_name` diverso
  da `mai`; registro chiamate con nome dal contatto condiviso, altrimenti il nome del canale
  alla prima apparizione (`CompletedCall.caller_name`, da `ChannelCreated`: è il nome del
  provider, prova 6 §4).
- **Chiamate attive** (`yggdrasil-ari/src/calls.rs::ActiveCall`): `caller` è il numero, il nome
  solo se il numero manca. Un nome personale (che esiste solo per un numero noto) non vi compare.
- **Backup** (`backup/catalog.rs`): solo la piattaforma lo crea, lo scarica e lo ripristina
  (`UiAccess::PlatformSession`); file cifrati.
- **Lavoro notturno** (`nightly.rs`): alle 03:00 rigenera la configurazione.

## 6. Modello di riservatezza

### 6.1 Principio

I contatti personali sono dati della persona, non del tenant. **Nessun livello di nessun modulo
li apre** **[scelta mia]**: non esiste un permesso «leggi i contatti personali altrui», nemmeno
per `tenant-admin`, `privacy-admin` o un utente con breakglass. Non è un controllo che nega: è
l'assenza di qualsiasi percorso che prenda in ingresso un utente diverso da quello della
sessione.

### 6.2 Come si garantisce

1. **Collezione separata** `personal_contacts` (Ruling 19 della spec 6); la rubrica condivisa,
   la sua ricerca, la sua esportazione e il suo `lookup` non la toccano.
2. **Proprietario solo dalla sessione**: ogni rotta e server function `/me` ricava `owner` da
   `TenantUser` (REST) o da `require_tenant_self` (web); nessun parametro, campo del corpo o
   colonna del CSV può indicare un altro proprietario.
3. **Archivio che non sa lavorare senza proprietario**: `ContactStore::personal(db, owner)` è
   l'unico costruttore che apre `personal_contacts`, e ogni metodo aggiunge `owner` al filtro e
   al documento; `ContactStore::shared` apre solo `contacts`. Un test fa girare ogni metodo con
   due proprietari e verifica che nessuno veda, modifichi o cancelli i dati dell'altro.
4. **«Non trovato» uguale per tutti**: un id di un contatto altrui, inesistente o malformato dà
   lo stesso 404 con lo stesso corpo; un ID altrui in un CSV dà lo stesso errore di riga di un
   ID sconosciuto.
5. **Dichiarazione esplicita delle rotte personali**: un inventario nuovo `SelfRoute` in
   `yggdrasil-acl` (sul modello di `PublicRoute`, con il motivo) e un test che ne fissa
   l'insieme esatto; nella web una variante nuova `UiAccess::TenantSelf`, distinta da
   `TenantSession` (che resta del solo logout).

### 6.3 Dove i contatti personali non arrivano mai

| Superficie | Regola |
|---|---|
| Rubrica condivisa (elenco, ricerca, dettaglio, esportazione, `lookup`, duplicati) | non la leggono |
| Registro chiamate | nome e `contact` solo dalla rubrica condivisa (§7.6) |
| Chiamate attive | mostrano il numero (§5) |
| Audit | azioni e id, mai nomi, numeri, email o note (§13) |
| Log del servizio e del listener | mai contenuti; errori con tenant e id |
| Statistiche della ricerca (pagina «Rubrica») | solo contatori aggregati del tenant |
| TUI | nessuna operazione sui contatti personali |
| Backup | dentro il file cifrato della piattaforma, mai mostrati (§14) |

### 6.4 Limiti dichiarati (non sono fughe del sistema)

- **Chi gestisce il server o MongoDB** (root, l'utente del servizio, chi ha le credenziali del
  database o la chiave dei backup) può leggere tutto, come per ogni dato del tenant. La regola
  vale per gli utenti del pannello, non per l'operatore della macchina.
- **Il nome segue la chiamata**: una volta impostato sul canale, il nome personale arriva a
  tutti i telefoni che squillano per quella chiamata dall'interno legato: telefoni e postazione
  dell'utente, il suo cellulare, la catena del follow-me, il filtro segretaria, e chi la riceve
  per trasferimento o risposta per assente. Arriva anche nel `.txt` del messaggio in segreteria
  dell'interno (visibile nel pannello a chi ha `Voicemail` e `PersonalData`) e nel `From`
  dell'eventuale gamba in uscita verso il cellulare. È il comportamento di ogni centralino; chi
  non lo vuole spegne la propria scelta «Usa i miei contatti per il nome del chiamante» (§7.4)
  **[scelta mia]**.

## 7. Nome del chiamante

### 7.1 Ordine

Per una chiamata in entrata la cui destinazione è l'interno `N`:
1. se `N` è legato a un utente esistente, con la scelta personale attiva, e il numero è nei suoi
   contatti personali: il nome del contatto personale;
2. altrimenti, se il numero è nella rubrica condivisa: il nome condiviso;
3. altrimenti: il nome del provider.

L'opzione del tenant `caller_name` del pezzo 6 vale per entrambe le fonti **[scelta mia]**:
`sempre` applica l'ordine; `se_manca` lo applica solo se il provider non manda un nome; `mai`
spegne la ricerca e il `Gosub` per tutto il tenant. Fra più contatti personali con lo stesso
numero vale la regola dei duplicati della spec 6 §6.3, dentro i soli contatti dell'utente.

### 7.2 Come il listener sa chi è l'utente

Il listener del pezzo 6 riceve già `d=<tipo>:<numero>`. Con `d=extension:N`:
1. legge `extensions/_id: N` e il suo `user_id`;
2. verifica che l'utente esista in `users` (un legame rimasto da un utente cancellato fra due
   pulizie non vale) e legge la sua scelta (`personal_settings`, assente = attiva);
3. cerca `find_by_keys(lookup_keys(n, Paese))` in `ContactStore::personal(db, user_id)`;
4. se non trova, prosegue con la rubrica condivisa come nel pezzo 6.

Con qualunque altro tipo di `d`, solo la rubrica condivisa. Tutto dentro il tempo massimo del
pezzo 6 (500 ms lato server); le letture sono per `_id` o su indici. La risposta resta un solo
nome in testo, già passato da `dialplan_safe_name`: il dialplan non sa da quale fonte arriva.
Statistiche: un contatore in più, `personal_hits`, aggregato per tenant.

### 7.3 Una sola ricerca per chiamata, con la destinazione esatta

Nel pezzo 6 il `Gosub` sta prima delle regole d'orario e riceve la destinazione predefinita
della rotta: con una regola d'orario che porta la chiamata altrove, `d` sarebbe sbagliato e il
nome personale dell'utente di 101 arriverebbe a chi riceve la chiamata di notte (anti-obiettivo).
Questo pezzo **sposta il `Gosub` dentro ogni ramo di destinazione** **[scelta mia]**:
- nella rotta, dopo i passi della registrazione e dopo i `GotoIf` delle regole, subito prima
  dei passi della destinazione predefinita, con `d` = la destinazione predefinita;
- in ogni estensione `{posizione}` del context `tenant-{slug}-in_{rotta}`, come primo passo, con
  `d` = la destinazione di quella regola.

Ogni chiamata percorre un solo ramo, quindi esegue un solo `Gosub` e una sola `CURL()`. In più la
subroutine `tenant-{slug}-cnam` comincia con una guardia: `GotoIf($["${YGG_CNAM}" != ""]?out)` e
`Set(YGG_CNAM=1)` prima di `CURLOPT(httpheader)`, così anche un percorso futuro che la chiamasse
due volte non duplicherebbe `X-Ygg-Key` (prova 6, vincolo 5). Il resto della subroutine è quella
della prova 6, vincolo 1, invariata. La guardia è una variabile di canale senza `_`/`__`: non
passa ai canali creati dal `Dial`.

Il nome arriva prima che la destinazione squilli in entrambi i casi; registrazione e regole non
usano il nome. Gli snapshot del pezzo 6 che mostrano il `Gosub` cambiano di
posizione: è un cambiamento voluto, elencato nel piano.

### 7.4 Scelta personale

Documento `personal_settings/_id: <user_id>` `{ "caller_name": true | false }`; assente = `true`.
L'utente la cambia dalla sua pagina (§12). Spenta: le chiamate verso il suo interno usano solo la
rubrica condivisa.

### 7.5 Destinazioni senza interno

`d` di tipo `ring_group`, `queue`, `ivr`, `voicemail`, `conference`, `paging`, `sound`,
`hangup` o simili: solo la rubrica condivisa. Ring group e code fanno squillare più interni con
un solo canale chiamante: non c'è un nome per ciascuno senza un gestore per ogni gamba
(`Dial(b())`) e una `CURL()` per gamba, che rimandiamo a quando servirà davvero **[scelta mia]**.
Un IVR che trasferisce a un interno non ripete la ricerca (sarebbe la seconda `CURL()`).

### 7.6 Registro chiamate

Il nome di una parte `External` nel registro resta quello del pezzo 6: il contatto condiviso
se c'è, altrimenti il nome del canale **alla prima apparizione** (`ChannelCreated`, il nome del
provider: prova 6 §4), mai il nome impostato dalla subroutine. `Party.contact` porta solo id
della rubrica condivisa. Il Task 4 aggiunge il test che una chiamata con il nome personale
impostato produce un record con il nome del provider (o quello condiviso) e senza id personali.

### 7.7 Quando il context esiste

Il pezzo 6 genera `tenant-{slug}-cnam` e i `Gosub` solo con almeno un contatto condiviso e
`caller_name` diverso da `mai`. Questo pezzo estende la condizione: **almeno un contatto
condiviso oppure almeno un interno legato a un utente**, e `caller_name` diverso da `mai`
**[scelta mia]**. Il numero di contatti personali non entra nella condizione: così un utente che
crea o cancella il suo primo contatto non provoca mai una rigenerazione della configurazione di
Asterisk (che è globale), e la rigenerazione resta legata ad azioni dell'amministratore
(legame, scollegamento, cancellazione dell'interno). Costo: un interno legato a un utente senza
contatti fa una ricerca vuota (circa 2 ms) per chiamata.

## 8. Legame utente-interno

### 8.1 Dove e come

- Campo `user_id: Option<String>` nel documento dell'interno (`extensions`), con
  `serde(default, skip_serializing_if = "Option::is_none")` **[scelta mia]**.
- **Uno a uno**: indice unico parziale `{ user_id: 1 }` con
  `partialFilterExpression: { user_id: { $type: "string" } }` (migrazione 19): un utente su al
  più un interno; un interno ha al più un utente per costruzione (un solo campo).
- Il legame sta sull'interno perché chi lo legge è il percorso di chiamata e la directory del
  pezzo 8, che partono dal numero dell'interno: una lettura per `_id`. La pagina «I miei
  contatti» trova l'interno con l'indice su `user_id`.
- Nessuna modifica esistente lo tocca: `update_extension`, `set_options`, i PIN e la postazione
  scrivono campi mirati con `$set`. Un test lo fissa per ciascuna.

### 8.2 Chi lo imposta

- L'amministratore con `Extensions: Scrittura`, con un'operazione a sé (non nel `PUT`
  dell'interno, che non deve poterlo azzerare per omissione): `PUT /{t}/extensions/{n}/user`
  `{"user_id": "<id>" | null}`.
- Per scegliere l'utente: `GET /{t}/extensions/linkable-users` (`Extensions: Scrittura`) con
  `[{id, username, display_name, extension}]`, ordinati per `username`. Non espone email,
  ruoli, password né altro.
- Rifiuti: utente inesistente 422 (`field: user_id`); utente già legato a un altro interno 409
  con il numero di quell'interno (va scollegato prima: niente spostamenti impliciti)
  **[scelta mia]**; interno già legato a un altro utente 409 «Interno già legato a un altro
  utente» (`field: user_id`): il legame esistente resta, senza audit né rigenerazione; va
  scollegato prima, come per l'utente (rifare lo stesso legame è un 200 innocuo); interno
  postazione (`hot_desk: true`) 422 («Una postazione condivisa non si lega a un utente»: è di
  chi la occupa, §15); interno inesistente 404.
- L'utente **non** può legarsi da solo **[scelta mia]**: si darebbe i nomi delle chiamate di un
  interno altrui.
- Il dettaglio dell'interno (`Extensions: Lettura`) mostra l'utente legato (`username` e
  `display_name`).
- Ogni legame e scollegamento rigenera e ricarica la configurazione (§7.7) e scrive l'audit.

### 8.3 Cancellazioni

- **Interno cancellato**: il legame sparisce con il documento; i contatti personali
  dell'utente restano (sono suoi, non dell'interno).
- **Utente rimosso** (oggi solo da MongoDB o da un ripristino; domani dalla gestione utenti):
  `purge_user_data(db, user_id)` cancella i suoi `personal_contacts` e `personal_settings` e
  toglie `user_id` dall'interno legato. La chiama il passaggio di pulizia
  `purge_orphans(db)`, che trova i proprietari e i legami che non esistono più in `users`:
  - all'avvio del servizio, dopo le migrazioni, per ogni tenant;
  - ogni notte, nel lavoro di `nightly.rs`, prima della rigenerazione.
  Fra una pulizia e l'altra un legame orfano non dà nomi (§7.2) e i contatti orfani non sono
  raggiungibili da nessuna sessione (l'utente non può più entrare). Se la pulizia toglie un
  legame, rigenera la configurazione. Audit `personal_contacts.purge` con l'id dell'utente e il
  numero di contatti cancellati, attore `sistema`.
- **Diritto alla cancellazione** per l'utente: «Cancella tutti i miei contatti» (§10, §12).

## 9. Modello dati

### 9.1 Collezione `personal_contacts` (database del tenant)

Lo stesso documento di `contacts` (spec 6 §7.1, `Contact`) più `owner: String` (l'`_id`
dell'utente). Gli stessi campi calcolati (`numbers[].key`, `numbers[].digits`, `sort_key`,
`search`), le stesse validazioni (spec 6 §7.3), lo stesso `ContactPatch`. `updated_by` è sempre
uguale a `owner`.

### 9.2 Collezione `personal_settings`

`{ _id: <user_id>, caller_name: bool }` **[scelta mia]**: una collezione a sé, non un campo di
`users` (che appartiene a `yggdrasil-auth` e alle sue migrazioni), pronta per le altre scelte
personali della Web CTI (Fase 4).

### 9.3 Indici (migrazione 19)

- `personal_contacts`: `{ owner: 1, "numbers.key": 1 }` (nome del chiamante, duplicati),
  `{ owner: 1, sort_key: 1, _id: 1 }` (elenco, directory del pezzo 8).
- `extensions`: `{ user_id: 1 }` unico parziale (§8.1).

### 9.4 Limiti

- `MAX_PERSONAL_CONTACTS = 2000` per utente **[scelta mia]**: 422 «Contatti personali pieni: al
  massimo 2000 contatti» su creazione e importazione; controllo non atomico come nel pezzo 6.
- Importazione: 1 MiB (413 oltre) e 2000 righe.
- Pagina di 50, `q` fino a 100 caratteri, cancellazione multipla fino a 1000 id, 100 errori
  riportati: come nel pezzo 6.

### 9.5 Rekey al cambio del Paese

Il rekey della spec 6 §7.5 (`rekey(country)`) si estende a `personal_contacts` con lo stesso
passo a blocchi di 500, nello stesso salvataggio delle impostazioni del tenant. È un'operazione
di sistema su tutti i proprietari: l'unica che apre `personal_contacts` senza un `owner`, con un
costruttore a sé (`PersonalRekey`) che non legge e non restituisce contenuti, solo chiavi.

## 10. REST

Tutte con il prefisso del tenant, dietro `authenticate_tenant_user`, senza `RequiredPermission`,
ciascuna dichiarata come `SelfRoute` con il motivo. `owner` è sempre l'utente della sessione.

| Metodo e percorso | Note |
|---|---|
| `GET /{t}/me` | `{id, username, display_name, extension: {number, display_name} \| null, settings: {caller_name}}` |
| `PUT /{t}/me/settings` | `{caller_name: bool}` |
| `GET /{t}/me/contacts?q=&page=` | elenco con tutti i campi (sono dati propri) |
| `GET /{t}/me/contacts/{id}` | dettaglio con `numbers[].e164`; 404 per un id non proprio |
| `POST /{t}/me/contacts` | 201 con `duplicates` (solo fra i propri) |
| `PUT /{t}/me/contacts/{id}` | campo assente = resta |
| `DELETE /{t}/me/contacts/{id}` | 204, 404 |
| `POST /{t}/me/contacts/delete` | `{"ids": […]}` fino a 1000; gli id non propri contano come non trovati; 200 `{deleted}` |
| `POST /{t}/me/contacts/delete-all` | `{"confirm": true}`; 200 `{deleted}` |
| `GET /{t}/me/contacts/lookup?number=` | `{keys, match: {id, label} \| null, name}` solo fra i propri |
| `GET /{t}/me/contacts/export?q=` | CSV della spec 6 §14.1, `filename="contatti-personali-<AAAAMMGG>.csv"` |
| `POST /{t}/me/contacts/import?mode=&dry_run=` | CSV della spec 6 §14.2, 1 MiB e 2000 righe |

Rotte dell'amministratore (con `RequiredPermission` su `Extensions`):

| Metodo e percorso | Permesso | Note |
|---|---|---|
| `GET /{t}/extensions/linkable-users` | `Scrittura` | §8.2 |
| `PUT /{t}/extensions/{n}/user` | `Scrittura` | `{user_id \| null}`; 200 con il legame, 404, 409, 422 |
| `GET /{t}/extensions/{n}` | `Lettura` | in più `user: {id, username, display_name} \| null` |

- `lookup` personale non guarda la rubrica condivisa: un utente senza il modulo `Contacts` non
  deve poterla interrogare numero per numero **[scelta mia]**.
- Sessione di un altro tenant: 401 come oggi (il cookie è per tenant).
- Errori di validazione: 422 con `field`, messaggi della spec 6.

## 11. Pagine di accesso e barra

- **Percorsi delle pagine**: sotto `/{t}/admin/me/contacts…`, come ogni pagina del pannello;
  la REST resta `/{t}/me/contacts…` (§10). Stessi percorsi per pagina e REST mandavano axum in
  panic all'unione dei router (`Overlapping method route`).
- **Atterraggio dopo il login**: `/{t}/` se l'utente ha `Stato: Lettura`, altrimenti
  `/{t}/admin/me/contacts` **[scelta mia]**: un utente senza ruoli oggi atterra su «Accesso negato».
- **Barra**: un gruppo nuovo «Personale» in fondo a `tenant_nav_groups`, con «I miei contatti»
  per ogni sessione del tenant. `tenant_nav` (condivisa con la TUI) non cambia.

## 12. Pannello web (solo componenti rust-ui, a tutta larghezza)

- **Pagina «I miei contatti»** (`/{t}/admin/me/contacts`, `UiAccess::TenantSelf`):
  - Card in alto «Il tuo interno»: numero e nome dell'interno legato, oppure «Nessun interno
    collegato: chiedi all'amministratore»; Switch «Usa i miei contatti per il nome del
    chiamante» (disattivato e spiegato se non c'è interno) e una riga che dice che vale solo per
    le chiamate dirette al proprio interno.
  - Tabs «Contatti» (Input di ricerca, Data Grid con Nome, Azienda, Numeri con Badge del tipo,
    Email; paginazione; selezione multipla con «Cancella selezionati»; Button «Nuovo contatto»;
    Button «Cancella tutti i miei contatti» con AlertDialog che dice quanti) e «Importa ed
    esporta» (come la rubrica condivisa, con i limiti personali).
  - Nota fissa sulla riservatezza: «Questi contatti li vedi solo tu. Il nome di un contatto può
    comparire sui telefoni che ricevono la chiamata dal tuo interno.»
- **Form** (`/{t}/admin/me/contacts/new`, `/{t}/admin/me/contacts/{id}`): lo stesso componente del form
  della rubrica condivisa, con il percorso di salvataggio personale.
- **Form dell'interno** (amministratore): Select (o Combobox, se il catalogo rust-ui del
  progetto lo offre) «Utente collegato» con «Nessuno» e gli utenti di `linkable-users` (quelli
  già legati altrove mostrati come non selezionabili con il loro interno); Alert per 409 e 422.
- Testi in `crates/yggdrasil-ui/src/personal_contacts.rs` (modulo nuovo) che riusa quelli di
  `contacts.rs` del pezzo 6 per campi, tipi e CSV; ogni messaggio al browser in
  `MANAGE_MESSAGES`. Screenshot chiaro e scuro, a 1440 e a 390.

## 13. Audit

- **Amministratore** (tenant): `extension.user_link` (oggetto: `<interno> → <id utente>`),
  `extension.user_unlink` (oggetto: l'interno).
- **Utente** (attore: l'utente stesso): `personal_contact.create`, `.update`, `.delete`
  (oggetto: l'id del contatto), `personal_contacts.delete` (numero), `personal_contacts.delete_all`
  (numero), `personal_contacts.import` (modo e conteggi), `personal_contacts.export` (righe e
  `con filtro`/`tutti`), `personal_settings.update` (valore).
- **Sistema**: `personal_contacts.purge` (id dell'utente e numero).
- Mai nomi, numeri, email o note. Chi legge l'audit vede che un utente ha attività sui propri
  contatti e quante, non quali **[scelta mia]**. Anteprima e `lookup` non scrivono l'audit.

## 14. Backup e ripristino

- `personal_contacts` e `personal_settings` in `TENANT_INCLUDED` **[scelta mia]**: senza, un
  ripristino cancellerebbe la rubrica di ogni persona. Il backup è della piattaforma, cifrato, e
  nessuna interfaccia ne mostra i contenuti.
- Il ripristino di un tenant riporta utenti, interni (con il legame) e contatti personali allo
  stesso istante: lo stato è coerente. Contatti cancellati dopo il backup tornano (come ogni
  dato); `purge_orphans` gira comunque all'avvio successivo.
- Il ripristino completo a freddo segue la stessa regola.

## 15. Interfacce per il pezzo 8 (solo progetto)

- `personal::linked_user(db, extension) -> Option<String>`: l'utente legato all'interno, solo se
  esiste in `users`.
- `ContactStore::personal(db, owner).directory(limit, q)`: contatti in ordine `sort_key` con
  `label` e numeri, limitati, per la directory XML; stessa funzione per la ricerca remota.
- Postazione condivisa: il pezzo 8 risolve il telefono della postazione con l'`occupant` (un
  interno personale) e da quello all'utente legato; una postazione libera non ha contatti
  personali. Per questo una postazione non si lega (§8.2).
- Il pezzo 8 decide se offrire all'utente una scelta «mostra i miei contatti sul telefono»
  (in `personal_settings`, già pronta per altri campi).

## 16. TUI

- Nel form dell'interno: campo «Utente collegato» con l'elenco di `linkable-users`; nel
  dettaglio l'utente legato. Operazioni nuove del canale: `extension_linkable_users`,
  `extension_link_set { number, user_id }`, con gli stessi permessi e messaggi della REST.
- Nessuna operazione sui contatti personali (§3); un nome di operazione sconosciuto riceve
  l'errore di oggi.

## 17. Migrazione 19

- **Up**: gli indici di §9.3.
- **Down**: cancella `personal_contacts` e `personal_settings`, toglie l'indice `user_id_1` e
  `$unset` di `user_id` da `extensions`, come le migrazioni 13-15 e 18 cancellano i dati che
  hanno creato.
- **Seed delle ACL**: invariato (versione 8); nessun modulo nuovo.
- **`check-security`**: nessun controllo nuovo.

## 18. Prova end-to-end: sezione 16u

Nuova sezione `16u` di `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, subito dopo la 16t, prima dei controlli finali sui permessi. Usa il provider
SIPp, un UAS che registra il `From` e gli interni nuovi **178**, **179**, **180** (postazione) e
**181** (senza rotte), il ring group `rg16u` con 178 e 179, le rotte `ct16u` (DID `0612000178` → 178),
`ct16u2` (DID `0612000179` → 179, con una regola d'orario sempre vera verso 178 attivabile) e
`ct16u3` (DID `0612000180` → `rg16u`). Utenti creati con `mongosh` come nelle sezioni
precedenti: `pc178` e `pc179` senza ruoli, più l'amministratore del wizard. Il Task 7 verifica
che numeri, DID, nomi e utenti siano liberi.

**Casi.**
1. **Migrazione.** Dopo l'avvio sul database dei pezzi precedenti: migrazione 19 applicata,
   indici di §9.3 presenti, seed delle ACL ancora alla versione 8.
2. **Accesso dell'utente senza moduli.** `pc178` entra: il login porta a `/{t}/admin/me/contacts`
   (200, testi attesi); `GET /{t}/me` 200 con `extension: null`; `/{t}/me/contacts` 200 vuoto;
   `/{t}/contacts` e `/{t}/extensions` 403; senza sessione 401 su ogni rotta `/me`.
3. **Legame.** L'amministratore lega `pc178` a 178: 200, `GET /{t}/me` di `pc178` mostra 178,
   il dettaglio di 178 mostra `pc178`; legare `pc178` a 179: 409 con `178`; legare `pc179` a
   178: 409; legare a 180 (postazione): 422; utente inesistente: 422; `pc179` (senza
   `Extensions`) che prova a legarsi: 403. Una modifica del nome di 178 e delle sue opzioni non
   tocca il legame.
4. **CRUD personale.** `pc178` crea «Studio Bianchi» con `+39 02 7654321`: 201; `PUT` con le sole
   note: i numeri restano; 422 come nella 16t (nome mancante, `12a`, 9 numeri, email, controllo).
5. **Isolamento fra utenti.** `pc179` con l'id del contatto di `pc178`: `GET`, `PUT`, `DELETE`
   404 con lo stesso corpo di un id inesistente; cancellazione multipla con quell'id: `deleted:
   0`; il suo elenco e la sua esportazione non lo contengono; un CSV con quell'ID: errore di riga
   «ID sconosciuto».
6. **L'amministratore non legge.** Con la sessione dell'amministratore: `/{t}/me/contacts` mostra
   solo i suoi (vuoti); `/{t}/contacts` (elenco, ricerca per cifre `7654321`, esportazione,
   `lookup` di `+39027654321`) non trova «Studio Bianchi»; nessuna rotta accetta un utente come
   parametro (le rotte `/me` ignorano `owner` nel corpo o nella query: il contatto creato con
   `owner` di un altro appartiene comunque a chi lo crea).
7. **Nome personale prima di quello condiviso.** Lo stesso numero è nella rubrica condivisa
   come «Centralino Bianchi» e nei contatti di `pc178` come «Studio Bianchi»: il provider chiama
   `0612000178` → l'INVITE a 178 ha `From: "Studio Bianchi"`; chiama `0612000179` → l'INVITE a
   179 ha «Centralino Bianchi».
8. **Solo personale.** Un numero solo nei contatti di `pc178`: verso 178 arriva il nome
   personale, verso 179 quello del provider.
9. **Scelta personale spenta.** `pc178` spegne «Usa i miei contatti»: verso 178 arriva
   «Centralino Bianchi»; riaccesa, di nuovo «Studio Bianchi».
10. **Ring group.** `0612000180` → `rg16u` (178 e 179): entrambi ricevono «Centralino Bianchi».
11. **Regola d'orario.** `0612000179` con la regola verso 178 attiva: 178 riceve «Studio
    Bianchi»; con la regola spenta 179 riceve «Centralino Bianchi». I contatori della ricerca
    (`hits` + `misses` di `GET /{t}/contacts/settings`) crescono di uno per chiamata: una sola
    richiesta `cnam`.
12. **Opzioni del tenant.** Con `se_manca` e il provider che manda «Provider SRL» arriva
    «Provider SRL» anche verso 178; con `mai` nessun `tenant-<slug>-cnam` e nessun nome
    personale.
13. **Configurazione invariata.** Senza contatti condivisi: SHA-256 di `extensions.conf` prima
    del legame; dopo il legame il context e i `Gosub` ci sono; dopo lo scollegamento lo SHA-256 è
    di nuovo il primo. La creazione e la cancellazione dei contatti personali non cambiano lo
    SHA-256.
14. **Registro chiamate.** Il record del caso 7 ha `caller.name = "Centralino Bianchi"`
    (condiviso) e quello del caso 8 il nome del provider; nessun record contiene «Studio Bianchi»
    né l'id di un contatto personale; le chiamate attive durante il caso 7 non mostrano il nome
    personale.
15. **Limiti.** Importazione oltre 1 MiB: 413; un file che porterebbe `pc178` oltre 2000
    contatti: 422 e nulla scritto.
16. **CSV.** Esportazione personale con BOM, `;`, `'+39…`; reimportata in «sostituisci» con
    `dry_run`: 0 creati, 0 tolti, 0 errori.
17. **Cancella tutti.** `pc179` crea 3 contatti e li cancella con `delete-all`: `deleted: 3`; i
    contatti di `pc178` restano.
18. **Interno cancellato.** `pc179` crea un contatto; 181 legato a `pc179` e poi cancellato: `GET /{t}/me` di `pc179` ha
    `extension: null`, i suoi contatti personali restano e `pc179` si può legare di nuovo.
19. **Utente rimosso.** `pc179` crea altri 2 contatti, spegne e riaccende la scelta personale (così
    `personal_settings` esiste) e viene legato a 179; il suo documento è tolto da `users` con
    `mongosh`. Prima del riavvio le chiamate verso 179 non usano i suoi contatti (legame
    orfano); dopo il riavvio del servizio i suoi contatti e `personal_settings` non ci sono più,
    179 non ha più `user_id` e l'audit ha `personal_contacts.purge` con il numero 3.
20. **Backup.** Un backup manuale contiene `personal_contacts` e `personal_settings`; il
    ripristino del tenant riporta i contatti di `pc178` e il legame, e il caso 7 dà ancora
    «Studio Bianchi».
21. **Pannello e TUI.** La barra di `pc178` ha solo il gruppo «Personale»; il form di 178 ha
    «Utente collegato»; `yggdrasil tui --raw` con `extension_linkable_users` e
    `extension_link_set` dà il JSON atteso; un'operazione `personal_contacts_list` non esiste
    (errore di operazione sconosciuta).
22. **Isolamento fra tenant.** La sessione di `pc178` su `/beta/me/contacts`: 401; lo stesso
    chiamante verso un DID di `beta` non riceve nomi personali di `acme`.
23. **Riservatezza nei log.** Nel log del servizio, in `audit_log` e nel log di Asterisk non
    compaiono nomi, numeri ed email dei contatti personali di prova; l'audit ha le azioni di §13.

Limite dichiarato: nessun telefono fisico; il nome si legge nell'INVITE ricevuto dall'UAS.

## 19. Prove preliminari

Nessun Task 1 di prova **[scelta mia]**. Ogni comportamento di Asterisk che questo pezzo usa è
già provato dalla prova 6 sull'Asterisk 22.11 della release: `CURL()` con `CURLOPT` e la chiave
in `X-Ygg-Key` (§2), accumulo delle intestazioni nello stesso canale e canale nuovo pulito
(vincolo 5), nome impostato prima del `Dial`, della coda e del ring group (§4), nome del
provider visto dal collettore alla prima apparizione (§4), variabili globali (vincolo 7).
Spostare il `Gosub` nei rami di destinazione usa solo `Gosub` e `GotoIf` già generati dal
progetto; la guardia `YGG_CNAM` è una variabile di canale semplice. Le domande aperte sono di
codice, non di Asterisk, e le chiudono i test dei Task 2-4; la 16u le ripete sull'Asterisk vero
(casi 7-11).

## 20. Documenti

- `README.md` e `packaging/README.md`: «Contatti personali» (chi li vede, legame con l'interno,
  ordine dei nomi, scelta personale, cosa vede l'amministratore e cosa no, limiti del §6.4,
  cancellazione e pulizia, backup).
- `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

## 21. Lasciato a chi costruisce

- La forma esatta dei tipi Rust, purché rispetti i nomi JSON di §9 e §10.
- La disposizione della pagina, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano, senza dati dei contatti e in `MANAGE_MESSAGES`.

## 22. Scelte prese in autonomia

1. Ruling: legame sull'interno (`extensions.user_id`), uno a uno con indice unico parziale — il
   percorso di chiamata e la directory partono dal numero dell'interno, e un nome per interno è
   l'unico che il telefono può mostrare — costo: chi ha due interni ne lega uno solo; passare a
   uno a molti vorrebbe un campo e un indice nuovi.
2. Ruling: il legame lo imposta solo chi ha `Extensions: Scrittura`, con un'operazione a sé e
   409 se l'utente è già legato altrove — un utente che si lega da solo prenderebbe i nomi
   dell'interno di un collega, e un `PUT` dell'interno non deve azzerarlo per omissione — costo:
   l'amministratore scollega prima di spostare.
3. Ruling: nessun modulo ACL per i contatti personali; accesso «utente autenticato, solo sui
   propri dati» con l'inventario `SelfRoute` e `UiAccess::TenantSelf` — un permesso che li apre
   sarebbe il buco che la regola di riservatezza vieta — costo: un tipo di dichiarazione in più
   da tenere nei test.
4. Ruling: nessun percorso per leggere i contatti altrui, neanche per `privacy-admin` o con
   breakglass; 404 identico per id altrui e inesistenti — la riservatezza è per costruzione, non
   per controllo — costo: un amministratore non può aiutare un utente guardando i suoi dati.
5. Ruling: il proprietario arriva solo dalla sessione e `ContactStore::personal` filtra sempre
   per `owner`; il rekey del Paese è l'unica eccezione, con un tipo a sé che tocca solo le chiavi
   — un filtro dimenticato è il rischio principale — costo: un costruttore in più.
6. Ruling: ordine personale → condiviso → provider, con l'opzione `caller_name` del tenant che
   vale per entrambe — il contatto personale è il più specifico; un tenant che sceglie `mai`
   non vuole ricerche — costo: un tenant non può avere i soli nomi personali con `mai`.
7. Ruling: scelta personale «Usa i miei contatti per il nome del chiamante», attiva di
   predefinito, in `personal_settings` — il nome segue la chiamata (trasferimenti, segretaria,
   segreteria) e chi non lo vuole deve poterlo spegnere — costo: un interruttore in più.
8. Ruling: il listener del pezzo 6 fa le due ricerche nella stessa richiesta usando
   `d=extension:N`; nessuna seconda `CURL()` — le intestazioni si sommano nel canale — costo:
   nessun nome personale dove la destinazione non è un interno.
9. Ruling: il `Gosub` del pezzo 6 si sposta dentro ogni ramo di destinazione (predefinita e
   regole d'orario), con una guardia `YGG_CNAM` nella subroutine — `d` deve essere la
   destinazione vera, o il nome personale arriva all'interno sbagliato — costo: cambiano gli
   snapshot del pezzo 6 che mostrano il `Gosub`.
10. Ruling: ring group, code e IVR usano solo la rubrica condivisa — un nome per gamba vorrebbe
    un gestore e una `CURL()` per ogni telefono — costo: chi riceve dal ring group non vede i
    propri nomi personali.
11. Ruling: il context del nome esiste con almeno un contatto condiviso o almeno un interno
    legato; i contatti personali non entrano nella condizione — un utente non deve poter
    provocare ricariche della configurazione globale — costo: una ricerca vuota di circa 2 ms
    per chiamata verso un interno legato senza contatti.
12. Ruling: il registro chiamate non usa mai i contatti personali e resta al nome del provider
    alla prima apparizione — il registro lo leggono gli amministratori — costo: l'utente non
    trova i propri nomi nel registro (arriveranno con la Web CTI, filtrati per lui).
13. Ruling: limiti del nome seguono la chiamata dichiarati, non chiusi — impedire che il nome
    arrivi a segretaria, trasferimenti e segreteria cambierebbe il comportamento di tutte le
    destinazioni — costo: chi riceve una chiamata dall'interno di un collega ne vede il nome
    personale.
14. Ruling: 2000 contatti per utente, importazione di 1 MiB e 2000 righe — una rubrica
    personale è piccola e il totale del tenant resta sotto controllo — costo: chi ha di più usa
    la rubrica condivisa.
15. Ruling: `personal_settings` collezione a sé, non un campo di `users` — `users` è di
    `yggdrasil-auth` e delle sue migrazioni, e la Web CTI aggiungerà altre scelte — costo: una
    collezione in più nel backup.
16. Ruling: pulizia degli orfani (`purge_orphans`) all'avvio e ogni notte, con
    `purge_user_data` pronta per la futura gestione utenti — oggi un utente si rimuove solo da
    MongoDB, senza un evento a cui agganciarsi — costo: fino a una notte di contatti orfani
    irraggiungibili.
17. Ruling: un interno postazione non si lega — appartiene a chi la occupa, e il pezzo 8 passa
    dall'occupante — costo: una postazione fissa di una sola persona va configurata come interno
    normale per avere i contatti personali.
18. Ruling: `lookup` personale cerca solo fra i propri contatti — altrimenti un utente senza il
    modulo `Contacts` potrebbe interrogare la rubrica condivisa numero per numero — costo: «Prova
    un numero» non dice quale nome condiviso arriverebbe.
19. Ruling: backup con `personal_contacts` e `personal_settings`, ripristino che li riporta —
    il backup è della piattaforma e cifrato; perderli a ogni ripristino sarebbe peggio — costo:
    chi ha la chiave dei backup può leggerli (limite dichiarato).
20. Ruling: audit con azioni, id e conteggi delle operazioni personali — serve alla sicurezza e
    non rivela contenuti — costo: chi legge l'audit vede quanto un utente usa la rubrica.
21. Ruling: atterraggio del login su «I miei contatti» per chi non ha `Stato: Lettura`, e gruppo
    «Personale» nella barra web — un utente senza ruoli oggi vede solo «Accesso negato» —
    costo: due comportamenti del login da provare.
22. Ruling: nessun contatto personale nella TUI, solo il legame nel form dell'interno — la TUI
    è la console dell'amministratore sul server — costo: chi usa solo la TUI non gestisce i
    propri contatti.
23. Ruling: nessuna gestione utenti in questo pezzo, solo l'elenco minimo per il legame — è
    un'area grande (password, ruoli, sessioni) fuori dalla scomposizione — costo: gli utenti
    oltre al primo si creano ancora in MongoDB.
24. Ruling: nessun Task 1 di prova — ogni comportamento di Asterisk usato è già provato dalla
    prova 6 — costo: se la 16u trova una differenza, si corregge nel Task 7 invece che prima.
25. Ruling: seed delle ACL invariato e nessun controllo nuovo in `check-security` — non c'è un
    modulo nuovo né un servizio esposto nuovo — costo nullo.
26. Ruling: 16u subito dopo la 16t, interni 178-180 e DID propri — dipende dalla rubrica
    condivisa della 16t ma non da TLS o provisioning — costo: numeri da verificare liberi.
