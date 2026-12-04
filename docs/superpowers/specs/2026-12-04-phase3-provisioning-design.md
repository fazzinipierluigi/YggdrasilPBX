# Telefoni e provisioning HTTPS (Fase 3, pezzo 1) — spec

Data: 2026-12-04. Catalogo: §1, riga «EndPoint Manager» (`docs/feature-catalog.md`); roadmap
Fase 3, pezzo 1 (scomposizione in `docs/superpowers/specs/2026-12-04-phase3-decomposition.md`).

L'utente ha chiesto di procedere in autonomia. Tutte le scelte di questa spec sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`Ruling: <cosa> — <perché> — <costo se sbagliato>`, perché l'utente possa rivederle. Vale il
principio fissato nel pezzo 4 della Fase 2: ogni comportamento che varia da un'installazione
all'altra è un'opzione, con un valore predefinito sensato.

## 1. Perché

Oggi un telefono si configura a mano: chi installa legge nome utente e password SIP dalla
risposta della creazione dell'interno, l'unico momento in cui la REST li mostra, e li digita
nell'interfaccia web del telefono. Con dieci telefoni è lento; con cento è un progetto. Per
questo FreePBX ha l'EndPoint Manager e Kalliope il provisioning centralizzato.

Il provisioning, però, porta un rischio che prima non c'era: un file che contiene la password
SIP diventa **scaricabile dalla rete**. Sul web circolano strumenti che enumerano gli URL di
provisioning dei centralini (`/<mac>.cfg` con i MAC dei produttori) e una password SIP rubata
vuol dire chiamate internazionali a carico del cliente. Il pezzo riesce solo se scaricare la
configurazione di un telefono altrui è difficile quanto indovinare la sua password SIP.

## 2. Obiettivi

1. **Inventario dei telefoni per tenant.**
   - Ogni telefono ha MAC, produttore, modello, interno assegnato (anche una postazione
     condivisa), trasporto SIP, nota e ultimo scaricamento.
   - Il numero di telefoni assegnati a un interno non supera il suo `max_devices`.
2. **Server di provisioning nel binario** `yggdrasil`, sullo stesso listener del pannello
   (HTTPS), con percorso `/_prov/<token>/<file>`.
3. **Generatori dei file** per Yealink (T3x, T4x, T5x) e Snom (D7xx, D8xx): account SIP,
   indirizzo del server, trasporto, nome, fuso orario, lingua, risincronizzazione periodica e
   URL di provisioning.
4. **Sicurezza del provisioning.**
   - Token segreto per tenant.
   - Il MAC deve essere nell'inventario.
   - Solo HTTPS (l'HTTP in chiaro solo dalle reti fidate, se la piattaforma lo abilita).
   - Servizio `provisioning` nell'accesso per servizio del pezzo 7.
   - Regola di rilevamento `prov_scan`.
   - Limite di frequenza per IP.
   - Token e password mai nei log.
5. **Telefoni sconosciuti.** Un MAC che chiede un file con il token giusto e non è
   nell'inventario compare in un elenco, da cui si aggiunge con un clic.
6. **Rotazione del token** con periodo di grazia, oppure immediata se il token è trapelato.
7. **Impostazioni di piattaforma**: URL pubblico, indirizzo SIP, HTTP in chiaro.
8. **Gestione completa** da REST, pannello web, TUI e audit; controllo 14 di
   `yggdrasil check-security`.
9. **Prova end-to-end** (sezione 16o) su debian-12 e alpine-3.22: un telefono SIPp scarica la
   sua configurazione in HTTPS e si registra con le credenziali che ci trova.

## 3. Non obiettivi (questo pezzo)

- Altri produttori, catalogo dei tasti e BLF sui tasti, impostazioni per modello: pezzo 2.
- Template personalizzati dal tenant e distribuzione dei firmware: pezzo 3.
- SIP su TLS e SRTP: pezzo 4. Qui il trasporto è `udp` o `tcp`.
- TFTP, Plug-and-Play multicast e opzioni DHCP: pezzo 5. La documentazione di questo pezzo
  spiega solo come scrivere l'URL nell'opzione 66 o a mano.
- Rubrica sul telefono: pezzo 8.
- Riavvio o risincronizzazione a comando del telefono (SIP `NOTIFY check-sync`): ARI non
  invia `NOTIFY` e AMI resta spento, quindi il telefono si risincronizza da solo (`resync_min`,
  §7.2)
  **[scelta mia]**.
- Servizi di reindirizzamento dei produttori (RPS, SRAPS): Fase 11.
- Credenziali SIP diverse per ogni telefono dello stesso interno: tutti i telefoni di un
  interno condividono l'endpoint dalla Fase 2 (pezzo 1), e il pezzo non cambia il modello.

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Configurazioni enumerabili.** Chi conosce l'indirizzo del centralino e il prefisso MAC di
  un produttore scarica le password degli interni.
- **Password SIP visibile dal pannello.** Oggi la REST mostra la password solo alla creazione e
  alla rigenerazione (`create_response_exposes_sip_password_but_get_does_not`). L'anteprima
  della configurazione non deve diventare una via laterale per leggerla.
- **Token o password nei log**, nell'audit, nei messaggi d'errore o negli eventi di sicurezza.
- **Un tenant che riceve i file di un altro** (token di A con il MAC di B).
- **Un ufficio bloccato** perché trenta telefoni nuovi, non ancora inseriti, chiedono il loro
  file al primo avvio.
- **Un tenant irraggiungibile** perché il percorso del provisioning coincide con il suo slug.
- **Un telefono servito in chiaro su Internet** perché qualcuno ha acceso l'HTTP «per provare».

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-04.

- **Interni** (`yggdrasil-telephony/src/extension.rs`).
  - `sip_username` vale `{slug}-{numero}`; `sip_password` sono 24 byte casuali in base64 URL,
    salvati in chiaro nel documento perché servono a generare `pjsip.conf`.
  - `max_devices` va da 1 a 5 e diventa `max_contacts` dell'aor; `hot_desk` segna la postazione
    condivisa (sempre `max_devices = 1`).
  - `allowed_networks` contiene le «Reti ammesse» del pezzo 7.
  - La REST espone la password solo nella risposta della creazione e della rigenerazione.
- **Configurazione SIP** (`config_gen.rs`).
  - Trasporti `udp` e `tcp` su `0.0.0.0:5060`, condivisi dai tenant.
  - Un endpoint `[{slug}-{numero}]` con `identify_by = username` e un'aor con
    `remove_existing = yes`.
  - Nessun trasporto TLS.
  - Nessuna impostazione dell'indirizzo pubblico del centralino.
- **Riferimenti** (`references.rs`, enum `Ref`): un interno usato altrove non si cancella e
  l'errore elenca chi lo usa.
- **Web.**
  - Tre modi: `direct_http`, `direct_tls` (con l'HTTP che reindirizza all'HTTPS) e
    `behind_proxy` (con `trusted_proxies`).
  - `ClientAddr` e `ClientScheme` sono disponibili in tutti i modi.
  - Il tenant è il primo segmento del percorso. Gli slug sono `[a-z0-9-]`, da 3 a 32
    caratteri, con un elenco riservato in `RESERVED_TENANT_SLUGS`.
- **Sicurezza (pezzo 7).**
  - `security::Service` ha `sip`, `web_tenant` e `web_piattaforma`.
  - `firewall::service_of(path)` assegna ogni percorso che non è di piattaforma a
    `web_tenant`.
  - Regole `sip_password`, `sip_scan`, `web_login`; blocchi con ambito `sip`, `web`, `tutti`;
    istantanea in memoria; `platform_audit`; controlli 1-13 di `check-security` (il 13 è il
    backup).
- **Backup (pezzo 8).** Due elenchi espliciti di collezioni, incluse ed escluse. Un test fallisce
  se una collezione nuova non è in uno dei due.
- **ACL.** `Module` non ha un modulo per i telefoni.
- **Test di installazione.** Il servizio è in `direct_http` su `127.0.0.1:8080`. I container
  SIPp (`SIPP_PHONE_IP`, `SIPP_ALT_IP`, `SIPP_PROVIDER_IP`) si comandano con `sipp_relay`, e
  `PBX_IP` è l'indirizzo del sistema in prova. La 16m usa già una configurazione `config.toml`
  di breve durata.

## 6. Approcci considerati per l'autenticazione del telefono

1. **Solo MAC nel nome del file** (`/<mac>.cfg`), come molti centralini.
   - Scartato: il MAC è pubblico (etichetta del telefono, ARP, CDP/LLDP) e i 24 bit dopo il
     prefisso del produttore si enumerano in poche ore.
2. **Token segreto per tenant nel percorso più MAC nell'inventario** **[scelta mia]**.
   - L'URL `https://<host>/_prov/<token>/` va nell'opzione 66 del DHCP o nel telefono; il
     telefono ci aggiunge il nome del file con il suo MAC.
   - Funziona con tutti i produttori, anche quelli che non gestiscono l'autenticazione HTTP sul
     primo provisioning, e anche con il PnP del pezzo 5.
   - Indovinare il token (192 bit) è impossibile. Chi lo conosce, ad esempio dalla rete
     dell'ufficio, deve ancora indovinare un MAC registrato: il limite di frequenza e
     `prov_scan` (§9.4) rendono l'enumerazione impraticabile.
3. **Autenticazione HTTP Basic o Digest per telefono.**
   - Più forte per il secondo scaricamento, ma il primo richiede comunque di inserire le
     credenziali nel telefono o di passarle nel DHCP: è lo stesso segreto condiviso del token,
     in un altro posto.
   - Non tutti i modelli DECT e i modelli economici la gestiscono sul primo provisioning.
   - Può tornare come opzione nel pezzo 3, insieme ai template.
4. **Certificato client del produttore (mTLS)**, cioè il certificato di fabbrica di
   Yealink, Snom e Poly.
   - È la soluzione più forte, ma servono le CA dei produttori incluse e aggiornate e un
     listener TLS che chieda il certificato client senza disturbare il pannello.
   - Non tutti i modelli ce l'hanno. Va in backlog per la Fase 11.

## 7. Modello dati

### 7.1 Collezione `phones` (DB del tenant)

| Campo | Tipo | Regole |
|---|---|---|
| `_id` | MAC normalizzato | 12 cifre esadecimali minuscole; in ingresso si accettano `:`, `-`, `.` e le maiuscole |
| `vendor` | `yealink` \| `snom` | dal catalogo dei modelli |
| `model` | stringa | uno dei modelli del catalogo per quel produttore (§8.3) |
| `extension` | numero di interno, facoltativo | interno esistente; vuoto: il telefono riceve una configurazione senza account |
| `transport` | `udp` \| `tcp` | predefinito `udp` |
| `label` | stringa facoltativa | al massimo 100 caratteri, senza caratteri di controllo |
| `created_at` | data | |
| `last_fetch` | documento facoltativo | `{at, ip, file, user_agent, scheme}`; `user_agent` tagliato a 200 caratteri e ripulito dai caratteri di controllo |

- **Unicità.** Il MAC è unico **per tenant** (`_id`), non fra tenant: il database per tenant
  (ADR-0003) non permette un indice globale, e il token lega la richiesta a un solo tenant
  **[scelta mia]**.
- **Limite per interno.** Il numero di telefoni con lo stesso `extension` non supera
  `max_devices`, altrimenti 409 «L'interno 101 ha già 1 telefono su 1: aumenta “Telefoni
  registrabili” nella pagina dell'interno».
  - La verifica si fa con un conteggio prima della scrittura. Una gara fra due scritture
    simultanee può superare il limite di uno: Asterisk limita comunque i contatti con
    `max_contacts` **[scelta mia]**.
  - Abbassare `max_devices` sotto il numero di telefoni assegnati è rifiutato con lo stesso
    messaggio.
- **Riferimento.** Un interno con telefoni assegnati non si cancella: nuovo `Ref::Phone(mac)`
  nell'elenco dei riferimenti. Cambiare il numero di un interno resta impossibile come oggi.
- **Postazioni.** Un telefono assegnato a una postazione (`hot_desk`) riceve le credenziali
  della postazione. L'accesso con `*11` funziona come in Fase 2: il provisioning non conosce
  l'occupante.
- **Scrittura di `last_fetch`.** Al massimo una volta al minuto per telefono, salvo che cambino
  IP o file: un telefono che si risincronizza non scrive a ogni richiesta.

### 7.2 Collezione `provisioning` (DB del tenant), documento `_id: "settings"`

| Campo | Predefinito | Regole |
|---|---|---|
| `token` | generato alla prima lettura delle impostazioni | 32 caratteri base64 URL (24 byte casuali, come `generate_sip_password`) |
| `previous_token` | nessuno | il token precedente durante il periodo di grazia |
| `previous_until` | nessuno | fine del periodo di grazia, 7 giorni dopo la rotazione |
| `sip_host` | nessuno | override dell'indirizzo SIP di piattaforma per questo tenant (§7.3) |
| `resync_min` | 60 | minuti fra due risincronizzazioni del telefono, da 15 a 1440 |
| `language` | `it` | `it` \| `en` |
| `networks` | vuoto | CIDR da cui il tenant accetta il provisioning, al massimo 20; vuoto: da qualsiasi rete ammessa dal servizio `provisioning` |

Il token si conserva in chiaro: serve per mostrare l'URL all'amministratore. È nel backup
cifrato del pezzo 8, come le password SIP **[scelta mia]**.

### 7.3 Collezione `provisioning_unknown` (DB del tenant)

- Documento per MAC con `{_id: mac, first_seen, last_seen, ip, file, user_agent, count}`.
- Indice TTL su `last_seen` più 7 giorni.
- Al massimo 200 documenti per tenant: oltre, si cancella il più vecchio.
- Si scrive solo con il token valido del tenant, e mai per un IP che ha già superato la soglia
  dei MAC sconosciuti (§9.4).

### 7.4 `platform_config`, documento `_id: "provisioning"` (DB di controllo)

| Campo | Predefinito | Regole |
|---|---|---|
| `public_url` | nessuno | URL `https://host[:porta]` senza percorso, usato nei file generati e mostrato nelle pagine; `http://` accettato solo se `allow_plain_http` |
| `sip_host` | nessuno | nome DNS o IP che i telefoni usano come registrar e proxy; porta fissa 5060 |
| `allow_plain_http` | `false` | HTTP in chiaro permesso, solo per le reti fidate (§9.2) |

Finché `public_url` o `sip_host` mancano (e il tenant non ha un suo `sip_host`), il
provisioning del tenant è **spento**:
- ogni richiesta riceve 404, senza conteggi;
- le pagine del tenant mostrano «Il provisioning non è ancora configurato dalla piattaforma».

### 7.5 Backup e migrazioni

- **Backup.** `phones` e `provisioning` vanno fra le collezioni incluse del catalogo del
  backup; `provisioning_unknown` fra le escluse (stato di esercizio). Il documento
  `platform_config` `provisioning` si ripristina come `security`.
- **Migrazioni.** Una migrazione del tenant crea `phones` e `provisioning_unknown` (TTL). Nessun
  documento esistente cambia. Rollback: cancellazione delle due collezioni e del documento
  `provisioning`.

## 8. Generazione dei file

### 8.1 Principi

- I generatori sono **funzioni pure** in `yggdrasil-telephony/src/provisioning/`, una per
  produttore (`yealink.rs`, `snom.rs`). L'ingresso è un valore `PhoneProfile`, costruito dal
  servizio: telefono, interno (numero, nome, `sip_username`, `sip_password`), host SIP, porta,
  trasporto, URL di provisioning con token, fuso orario del tenant, lingua e intervallo di
  risincronizzazione. L'uscita sono byte e `Content-Type`.
- **Escape per formato.**
  - Yealink `.cfg`: il valore va a fine riga. Si tolgono `\r`, `\n` e i caratteri di
    controllo, e si limita la lunghezza.
  - Snom XML: escape XML completo degli attributi e del testo.
  - Snapshot `insta` per ogni produttore, con un nome di interno ostile (virgolette, `<`, `&`,
    ritorni a capo, `%`, Unicode), come i test avversari di `config_gen`.
- **Nessun dato di altri interni nel file**, e nessun dato del tenant oltre quanto serve al
  telefono.
- **Telefono senza interno**: il file contiene solo URL di provisioning, risincronizzazione,
  fuso e lingua; nessun account. Serve a «adottare» un telefono prima di assegnarlo.
- **Contenuti minimi.** Il tenant non può aggiungere chiavi in questo pezzo.
  - Yealink: `account.1.*` (abilitato, etichetta, nome visualizzato, `auth_name`, `user_name`,
    `password`, `sip_server.1.address/port/transport_type`), `auto_provision.server.url`,
    `auto_provision.repeat.enable/minutes`, `auto_provision.power_on`, `local_time.*`, `lang.*`.
  - Snom: `user_realname`, `user_name`, `user_pass`, `user_host` (con `;transport=tcp` se
    serve), `setting_server`, `update_policy`, `settings_refresh_timer`, `timezone`,
    `language`.
  - I nomi esatti delle chiavi si verificano sulla documentazione dei produttori nel Task 1
    (§17).

### 8.2 Nomi dei file

Il server riconosce un insieme fisso di modelli di nome per produttore. Dal nome ricava il
MAC, se c'è.

| Produttore | File con MAC (contiene la password) | File comuni (senza segreti) |
|---|---|---|
| Yealink | `<mac>.cfg` | `y0000000000<xx>.cfg` (per modello): risponde con un file comune minimo, senza account |
| Snom | `<mac>.xml`, e `snom<modello>-<MAC>.htm` se la prova del Task 1 lo conferma | `snom<modello>.htm`: rimanda al file con `{mac}` |

Regole:
- Un file con MAC si serve solo se il MAC è nell'inventario del tenant **e** il suo produttore
  è quello del modello di nome. Altrimenti 404.
- Un file comune si serve a chiunque abbia il token valido: non contiene segreti.
- Ogni altro nome riceve 404.

### 8.3 Catalogo dei modelli

Una costante nel codice elenca produttore, modello e famiglia; i modelli si scelgono da un
menu.
- Yealink: T31P, T31G, T33G, T43U, T44U, T46U, T48U, T53, T53W, T54W, T57W.
- Snom: D713, D717, D735, D785, D862, D865.

Il catalogo si allarga nel pezzo 2.

## 9. Sicurezza

### 9.1 Percorso e token

- **Percorso.** `GET` e `HEAD` su `/_prov/<token>/<file>`. Ogni altro metodo riceve 405.
  - Il segmento `_prov` non può coincidere con uno slug, che non ammette `_`: nessuno slug
    nuovo da riservare e nessun tenant esistente reso irraggiungibile **[scelta mia]**.
  - Il token deve rispettare `^[A-Za-z0-9_-]{32}$` e il file
    `^[A-Za-z0-9._-]{1,64}$`. Niente `/` e niente `..` nel file.
- **Indice dei token.** Un indice in memoria `SHA-256(token) → (slug, stato)` si costruisce
  all'avvio dai tenant attivi e si aggiorna a ogni rotazione, sospensione o riattivazione.
  - Il confronto avviene sull'hash, così il tempo di risposta non dipende da quanti caratteri
    del token sono giusti.
  - Un tenant `Suspended` non è nell'indice e riceve 404.
- **Rotazione.** `POST /{slug}/provisioning/token` genera un token nuovo.
  - Il precedente resta valido 7 giorni (`previous_until`), e i file serviti in quel periodo
    contengono già l'URL nuovo: i telefoni migrano da soli alla prima risincronizzazione.
  - Con `{"immediate": true}` il vecchio token smette subito di funzionare: è il caso di un
    token trapelato, e i telefoni vanno ripuntati a mano o con il DHCP.
- **Stesse risposte.** Token sconosciuto, tenant sospeso, provisioning spento, MAC sconosciuto
  e nome non riconosciuto rispondono tutti 404 con lo stesso corpo vuoto: nessun oracolo.
- **Intestazioni delle risposte:** `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`,
  nessun cookie, nessuna sessione.

### 9.2 HTTPS e HTTP in chiaro

- Il file si serve solo se lo schema della richiesta è HTTPS: `direct_tls` sulla porta
  HTTPS, oppure `behind_proxy` con `X-Forwarded-Proto: https` da un proxy fidato
  (`ClientScheme`).
- **Eccezione HTTP in chiaro.** Si serve in HTTP solo se `allow_plain_http` è attivo **e** l'IP
  del client è nella zona fidata (`Verdict::Trusted` del pezzo 7). Pensata per le LAN con
  telefoni vecchi che non validano i certificati.
- **Negli altri casi l'HTTP risponde 403**, con il testo «Provisioning solo in HTTPS».
  - In `direct_tls` le richieste HTTP a `/_prov/` **non** si reindirizzano all'HTTPS: il token è
    già passato in chiaro, quindi un reindirizzamento insegnerebbe al telefono a riprovare,
    senza proteggere niente.
  - La richiesta non si conta come attacco.
- **Certificato.** Il provisioning usa il certificato del pannello. La documentazione
  raccomanda un certificato di una CA pubblica: i firmware recenti di Yealink e Snom rifiutano
  un certificato autofirmato, salvo disattivare il controllo sul telefono. Il pezzo non
  gestisce CA proprie da caricare sui telefoni (pezzo 3, insieme ai template).

### 9.3 Firewall: servizio `provisioning`

- Nuova voce `Service::Provisioning` (`"provisioning"`), con `ServiceAccess.provisioning`
  predefinito `tutti` (campo assente nei documenti salvati: `tutti`).
- `firewall::service_of` assegna `/_prov/` al servizio `provisioning`, non a `web_tenant`. Così
  un pannello del tenant «solo fidate» non ferma i telefoni dei lavoratori remoti, e un
  provisioning «solo fidate» non ferma il pannello.
- **Blocchi.** I blocchi con ambito `web` o `tutti` valgono anche per il provisioning, perché è
  HTTP **[scelta mia]**. Un nuovo ambito `provisioning` non serve: le reti fidate dell'ufficio
  non si bloccano mai.
- **Reti del tenant.** Il tenant può restringere il suo provisioning con `networks` (§7.2):
  - è un controllo in più, dopo quello di piattaforma;
  - una richiesta da fuori riceve 404 e non conta come attacco, perché viene da un telefono del
    tenant spostato e non da un attaccante;
  - nella pagina dell'interno compare come scaricamento rifiutato.
- **Avviso per le «Reti ammesse».** Se un telefono scarica da un IP fuori dalle «Reti
  ammesse» del suo interno, la pagina del telefono avvisa che non potrà registrarsi. Il
  provisioning non lo blocca: i due controlli restano separati.

### 9.4 Rilevamento: regola `prov_scan`

- **Nuova regola** (`RuleId::ProvScan`, `BanRule::ProvScan`, ambito del blocco `web`), con le
  impostazioni nella scheda «Blocchi» della pagina Sicurezza. Predefinito attivo, soglia 10
  eventi, finestra 10 minuti.
- **Eventi.**
  - Ogni richiesta con un token di formato valido ma sconosciuto (anche scaduto) è un evento.
  - Un token di formato non valido è un evento.
  - Con il token giusto, un MAC sconosciuto **non** è un evento finché lo stesso IP non ha
    chiesto più di 50 MAC sconosciuti distinti nella finestra; da lì ogni MAC sconosciuto in
    più è un evento. Trenta telefoni nuovi che si accendono insieme dietro il NAT dell'ufficio
    non bloccano nessuno; un'enumerazione sì.
  - Non sono eventi: HTTP rifiutato per lo schema, reti del tenant, nomi di file non
    riconosciuti con un MAC noto, provisioning spento.
- Le reti fidate non si bloccano mai (regola del pezzo 7): gli eventi compaiono solo nella
  pagina «Eventi», con l'esito «ignorato perché fidato».
- **Testo degli eventi.** Riporta regola, IP ed esito. Il token non compare mai: al suo posto
  c'è `token sconosciuto` oppure `tenant <slug>`.

### 9.5 Limite di frequenza

- Al massimo 60 richieste al minuto per IP su `/_prov/`, con un secchiello di token in
  memoria. Oltre si risponde 429 con `Retry-After`, senza blocco e senza evento.
- Gli IP fidati sono esenti: cento telefoni che ripartono insieme dopo un guasto della corrente
  non devono aspettare.
- L'occupazione di memoria del limitatore ha un tetto di 10 000 IP: oltre, si toglie il meno
  recente.

### 9.6 Segreti nei log

- Né il servizio né i suoi errori scrivono mai il percorso completo di una richiesta a
  `/_prov/`: nei log compare `/_prov/***/<file>`, con il MAC (che non è un segreto).
- La password SIP non compare in nessun log, evento o audit; un test cerca la password e il
  token nell'uscita del log durante uno scaricamento.
- La documentazione avvisa che un reverse proxy davanti (`behind_proxy`) scrive di solito
  l'URL completo nel suo log di accesso, e spiega come escludere `/_prov/` dal log nei proxy
  più comuni.

### 9.7 Anteprima senza password

- La pagina del telefono e la REST mostrano l'anteprima del file generato con la password
  sostituita da `********` e il token da `<token>`.
- Il file vero non si scarica dal pannello né dalla REST autenticata: si ottiene solo da
  `/_prov/` **[scelta mia]**. Chi deve leggere la password la rigenera dall'interno, come
  oggi.

### 9.8 Telefoni sconosciuti

- La pagina «Telefoni» ha una scheda «Sconosciuti»: MAC, produttore dedotto dal nome del file,
  IP, User-Agent, prima e ultima richiesta, conteggio. Il pulsante «Aggiungi» apre il form del
  telefono con MAC, produttore e, se lo User-Agent lo dice, modello già compilati.
- Il produttore dedotto è un suggerimento, non una prova: lo User-Agent lo sceglie il client.

## 10. REST

### 10.1 Tenant

Tutte le rotte richiedono la sessione del tenant e dichiarano il permesso del modulo `Phones`.

| Metodo e percorso | Permesso | Note |
|---|---|---|
| `GET /{slug}/phones` | `Elenco` | MAC, produttore, modello, interno, etichetta, ultimo scaricamento (data) |
| `POST /{slug}/phones` | `Scrittura` | 201; 409 se il MAC esiste o l'interno è pieno; 422 per errori di validazione |
| `GET /{slug}/phones/{mac}` | `Lettura` | con `last_fetch` completo e avvisi (reti ammesse, provisioning spento) |
| `PUT /{slug}/phones/{mac}` | `Scrittura` | sostituzione; MAC immutabile |
| `DELETE /{slug}/phones/{mac}` | `Scrittura` | 204; dalla richiesta successiva il file riceve 404 |
| `GET /{slug}/phones/{mac}/preview` | `Lettura` | testo con password e token mascherati (§9.7) |
| `GET /{slug}/provisioning` | `Lettura` | impostazioni; `url` con il token solo con `Scrittura`, altrimenti mascherato |
| `PUT /{slug}/provisioning` | `Scrittura` | `sip_host`, `resync_min`, `language`, `networks` |
| `POST /{slug}/provisioning/token` | `Scrittura` | rotazione; corpo facoltativo `{"immediate": bool}` |
| `GET /{slug}/provisioning/unknown` | `Lettura` | telefoni sconosciuti |
| `DELETE /{slug}/provisioning/unknown/{mac}` | `Scrittura` | toglie una voce |

### 10.2 Piattaforma

| Metodo e percorso | Note |
|---|---|
| `GET /platform/provisioning` | impostazioni del §7.4 |
| `PUT /platform/provisioning` | con validazione; nessun controllo anti-chiusura, perché non tocca l'accesso al pannello |

L'accesso per servizio `provisioning` si imposta con la REST esistente
`/platform/security/access`.

### 10.3 Rotta pubblica

`GET|HEAD /_prov/{token}/{file}` è l'unica rotta senza sessione. Il test «nessuna rotta nuda»
la deve conoscere come eccezione dichiarata, accanto a `/healthz`, con un marcatore esplicito
nel punto di registrazione (kickoff §4.4: niente inferenza).

## 11. ACL

- **Modulo nuovo** `Phones`, nel pannello «Telefoni».
  - `Elenco`: elenco dei telefoni.
  - `Lettura`: dettaglio, anteprima mascherata, sconosciuti, impostazioni con l'URL mascherato.
  - `Scrittura`: creazione, modifica, cancellazione, impostazioni, URL con il token, rotazione.
- **Ruoli.** Il ruolo `tenant-admin` riceve `Scrittura` con il seme e con una migrazione dei
  ruoli esistenti, come per i moduli aggiunti nei pezzi precedenti. Gli altri ruoli partono
  da `Nessuno`.
- **Pagina dell'interno.** Mostra i telefoni assegnati, in sola lettura, a chi ha anche
  `Phones: Elenco`.

## 12. Web (solo componenti rust-ui, a tutta larghezza)

- **Pagina tenant «Telefoni»** (`/{slug}/admin/phones`), nel gruppo Telefonia, con tre schede.
  - **Telefoni**: Data Grid con MAC (formattato `80:5e:c0:aa:16:01`), produttore e modello,
    interno (collegamento), etichetta, ultimo scaricamento (data, IP, `https`/`http`), azioni.
    Creazione e modifica in una pagina dedicata, come gli altri oggetti: campi MAC, produttore,
    modello (select dipendente dal produttore), interno (select con i soli interni con posti
    liberi, postazioni indicate), trasporto, etichetta.
  - **Sconosciuti**: §9.8.
  - **Impostazioni**:
    - URL di provisioning con il pulsante «Copia» (solo con `Scrittura`);
    - rotazione con un dialogo di conferma, che spiega il periodo di grazia e l'opzione
      «Disattiva subito il vecchio URL»;
    - host SIP del tenant, risincronizzazione, lingua, reti del provisioning.
- **Pagina del telefono**:
  - anteprima mascherata in un blocco di codice;
  - avvisi: provisioning non configurato, scaricamento in HTTP, IP fuori dalle «Reti ammesse»,
    nessun scaricamento ancora;
  - un riquadro «Come collegarlo», con l'URL da scrivere nell'opzione 66 del DHCP o nel
    telefono.
- **Pagina di piattaforma «Provisioning»** (`/platform/admin/provisioning`): i tre campi del
  §7.4. L'HTTP in chiaro ha un avviso rosso e un dialogo di conferma.
- **Pagina di piattaforma «Sicurezza».** Nella scheda Reti compare il servizio
  «Provisioning dei telefoni»; nella scheda Blocchi compare la regola `prov_scan`.
- **Testi condivisi.** Testi, etichette e validazioni comuni stanno in
  `yggdrasil-ui/src/phones.rs`, come `security.rs` e `backup.rs`, e sono condivisi con la TUI.
  Nessun controllo nativo (guardia `no_raw_controls`).

## 13. TUI

- **Sezione del tenant «Telefoni».**
  - Elenco, dettaglio con l'anteprima mascherata, creazione, modifica e cancellazione.
  - Sconosciuti, con «Aggiungi».
  - Impostazioni con l'URL e la rotazione (conferma scrivendo lo slug).
- **Sezione di piattaforma «Provisioning».** Le stesse impostazioni del web; l'HTTP in chiaro
  chiede conferma.
- **`--raw`.** Restituisce la sezione Telefoni in forma testuale per il test: MAC, modello,
  interno, ultimo scaricamento.
- Stessi permessi e messaggi della web.

## 14. Audit

- **Tenant** (`audit_log`):
  - `phone.create`, `phone.update`, `phone.delete` (soggetto: MAC);
  - `provisioning.settings`;
  - `provisioning.token.rotate` (soggetto: `grazia 7 giorni` o `immediata`; mai il token);
  - `provisioning.unknown.delete`.
- **Piattaforma** (`platform_audit`): `provisioning.settings.set` (soggetto: i campi
  cambiati, senza valori sensibili). L'accesso per servizio usa l'azione esistente
  `security.access.set`.
- **Scaricamenti.** Non vanno nell'audit, perché sono troppo frequenti: stanno in `last_fetch`.
  Uno scaricamento dello stesso MAC da un IP diverso dall'ultimo scrive una riga `info` nel log
  (MAC, IP vecchio e nuovo, mai il token).

## 15. Controllo 14 di `check-security`: «Provisioning»

- `ok` se il provisioning è spento oppure acceso solo in HTTPS.
- Avviso:
  - se `allow_plain_http` è attivo («le password SIP viaggiano in chiaro nelle reti fidate»);
  - se il servizio web è in `direct_http` e almeno un tenant ha telefoni («il provisioning è
    possibile solo in HTTP»);
  - se `public_url` è `http://`.
- Errore: se `allow_plain_http` è attivo e c'è una rete fidata più larga di `/8` (IPv4) o `/32`
  (IPv6). L'HTTP in chiaro con una zona fidata così ampia equivale a servirlo a Internet.

## 16. Prova end-to-end: sezione 16o

Nuova sezione `16o` in `packaging/test/in-container-test.sh`, eseguita su **debian-12** e
**alpine-3.22**, dopo la 16n.

**Preparazione.**
- Configurazione `direct_tls` di breve durata sulla rete del test, come il caso 6 della 16m.
  - Certificato firmato dalla CA locale della sezione 4, con l'IP `PBX_IP` fra i nomi
    alternativi.
  - La CA è copiata nel canale `/relay`, così i container SIPp verificano il certificato
    senza `-k`.
  - Il riavvio rimette tutto com'era alla fine.
- Un sottocomando nuovo di `packaging/test/sipp/run.sh`, ad esempio `prov-get URL FILE`, esegue
  la richiesta HTTP(S) dal container scelto e restituisce codice, intestazioni e corpo.
- Interni nuovi `190` e `191` (acme) e `290` (beta); telefoni Yealink T54W
  `80:5E:C0:AA:16:01` → 190 e Snom D785 `00:04:13:AA:16:02` → 191.

**Casi.**
1. **Provisioning spento.** Senza `public_url` e `sip_host`, il token giusto con il MAC giusto
   riceve 404. Poi la piattaforma imposta `public_url = https://$PBX_IP:<porta>` e
   `sip_host = $PBX_IP`.
2. **Yealink in HTTPS** dal container dei telefoni: 200 e `Cache-Control: no-store`. Il file
   contiene `acme-190`, la password dell'interno (letta dalla risposta della creazione) e
   `auto_provision.server.url` con l'URL del token.
3. **Il file funziona.** SIPp, dal container dei telefoni, si registra come 190 con utente e
   password **estratti dal file scaricato** e riceve 200 OK. Una chiamata 190 → 191 squilla.
4. **Snom.** Il file XML è ben formato (Python `xml.etree`) e contiene `user_pass`. Il file
   comune `snomD785.htm` non contiene nessuna password.
5. **Isolamento.** Token di acme con il MAC di un telefono di beta: 404. Token di beta con un
   MAC di acme: 404. Un nome di file Snom per il MAC Yealink: 404.
6. **Sconosciuti.** Il token giusto con un MAC non registrato riceve 404. Il MAC compare in
   `/acme/provisioning/unknown` con lo User-Agent. Il telefono creato da quella voce riceve poi
   200, con un file senza account finché non ha un interno.
7. **`prov_scan`.** Dal container alt (IP non fidato), 10 richieste con un token inventato:
   l'IP finisce in `security_bans` con la regola `prov_scan` e l'ambito `web`. La richiesta
   successiva con il token **giusto** riceve 403. Lo sblocco dalla REST di piattaforma rimette
   200.
8. **Trenta MAC sconosciuti** dallo stesso IP non fidato, con il token giusto, non bloccano:
   30 richieste, sotto la soglia di 50, e nessun blocco in `security_bans`. Il superamento
   della soglia è coperto dai test di unità del rilevatore.
9. **HTTP in chiaro.**
   - Con `allow_plain_http` spento, `http://$PBX_IP:8080/_prov/...` riceve 403 «Provisioning
     solo in HTTPS» e nessun reindirizzamento.
   - Acceso, ma da un IP non fidato: 403.
   - Con l'IP dei telefoni fra le reti fidate: 200.
   - `check-security` dà l'avviso del §15. Poi si spegne di nuovo.
10. **Servizio `provisioning` «solo fidate».** Da un IP non fidato `/_prov/` riceve 403, mentre
    il login al pannello del tenant dallo stesso IP risponde come prima (servizi separati).
    Poi si torna a «tutti».
11. **Reti del tenant.** Con `networks` limitate all'IP alt, dal container dei telefoni si
    riceve 404, senza evento `prov_scan`.
12. **Rotazione con grazia.** Il vecchio token serve ancora il file, che contiene già l'URL
    nuovo. La rotazione `immediate` rende il vecchio token 404 e il nuovo 200.
13. **Password rigenerata.** Dopo la rigenerazione della password SIP dell'interno 190, il file
    contiene quella nuova e non più la vecchia.
14. **Limite di frequenza.** Dal container alt, 61 richieste di un file comune in meno di un
    minuto: almeno una riceve 429, e l'IP non viene bloccato.
15. **Riferimenti e cancellazione.**
    - Cancellare l'interno 190 con il telefono assegnato: 409 con il riferimento.
    - Abbassare `max_devices` sotto i telefoni assegnati: 409.
    - Cancellare il telefono: 204, poi il file riceve 404.
16. **Pannello e permessi.**
    - `/acme/admin/phones` risponde 200 con il tema per l'amministratore e 403 per un utente
      senza `Phones`.
    - L'HTML della pagina del telefono e la risposta di `preview` non contengono la password né
      il token.
    - `GET /acme/provisioning` con un ruolo `Phones: Lettura` ha l'URL mascherato.
17. **TUI.** `yggdrasil tui --raw` elenca i telefoni di acme con MAC e interno.
18. **Segreti.**
    - Nel log del servizio, in `asterisk.log`, in `audit_log` e in `platform_audit` non
      compaiono né la password di 190 né i token, vecchi e nuovi.
    - Compaiono le azioni `phone.create`, `provisioning.token.rotate` e
      `provisioning.settings.set`.
19. **Tenant sospeso.** Il token di un tenant sospeso riceve 404; dopo la riattivazione, 200.

Limite dichiarato, come per il paging della Fase 2: la prova usa `curl` e SIPp, non telefoni
fisici. Se l'utente ha un Yealink o uno Snom, una prova a mano va nel report del mattino.

## 17. Task 1: verifiche prima di costruire

1. Nomi esatti dei file richiesti e chiavi di configurazione di Yealink (firmware 86 e
   successivi) e Snom (firmware 10.x), dalla documentazione ufficiale. Gli esempi registrati
   diventano i test dei generatori.
2. Comportamento di un telefono Yealink e di uno Snom davanti a 404, 403 e 429 (ripetizioni,
   attesa), sulla documentazione o su un telefono vero se disponibile, per evitare tempeste di
   richieste che farebbero scattare il limite.
3. Formato di `user_host` di Snom con TCP, e campo di trasporto Yealink (0 UDP, 1 TCP).
4. Che il router `matchit` instradi `/_prov/{token}/{file}` prima di `/{tenant}/…`, con un
   test.

## 18. Lasciato a chi costruisce

- La struttura dei moduli, sul modello di `security/` e `backup/`: dominio in
  `yggdrasil-telephony`, servizio, REST e rotta pubblica in `yggdrasil-server/src/provisioning/`,
  pagine, TUI.
- La forma esatta dell'indice dei token e del limitatore di frequenza, purché siano in memoria
  e aggiornati a ogni modifica.
- I messaggi d'errore, purché in italiano e senza segreti.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.

## 19. Scelte prese in autonomia

1. Ruling: token segreto per tenant nel percorso più MAC registrato, non autenticazione HTTP
   per telefono — funziona con ogni produttore anche al primo avvio e con DHCP e PnP, e il MAC
   da solo è enumerabile — se un cliente vuole credenziali per telefono, si aggiungono come
   opzione nel pezzo 3 senza cambiare il percorso.
2. Ruling: token da 24 byte casuali (32 caratteri base64 URL), confrontato via SHA-256 in
   memoria — 192 bit non si indovinano e l'hash toglie la dipendenza del tempo dal prefisso
   giusto — costo nullo: si allunga senza migrazione.
3. Ruling: percorso `/_prov/` con il trattino basso — gli slug non ammettono `_`, quindi nessun
   tenant esistente diventa irraggiungibile e non serve riservare uno slug — se un produttore
   rifiutasse `_` negli URL (nessuno noto), basta un alias di percorso.
4. Ruling: provisioning sullo stesso listener e certificato del pannello, non su una porta
   dedicata — un solo certificato, un solo firewall HTTP, nessuna porta in più da aprire —
   costo: chi vuole il pannello solo in LAN e il provisioning su Internet usa l'accesso per
   servizio, non una porta diversa.
5. Ruling: solo HTTPS, con l'HTTP in chiaro solo da reti fidate e solo se la piattaforma lo
   abilita — la password SIP non deve attraversare Internet in chiaro, ma le LAN con telefoni
   vecchi esistono — costo: un telefono che non accetta il certificato richiede di abilitare
   l'HTTP o di cambiare certificato.
6. Ruling: in `direct_tls`, HTTP su `/_prov/` risponde 403 invece di reindirizzare — il token è
   già passato in chiaro e il reindirizzamento lo nasconderebbe — costo: un telefono
   configurato in HTTP non si aggiusta da solo, serve correggere l'URL.
7. Ruling: servizio nuovo `provisioning` nell'accesso per servizio del pezzo 7, predefinito
   `tutti` — i telefoni remoti e il pannello hanno esigenze di rete diverse — costo: una voce in
   più da capire nella pagina Sicurezza.
8. Ruling: i blocchi `web` e `tutti` valgono anche per il provisioning, senza un ambito nuovo —
   è HTTP e un attaccante web non deve poter provare i token — costo: un IP bloccato per login
   sbagliati non scarica configurazioni fino allo sblocco; le reti fidate non sono toccate.
9. Ruling: regola `prov_scan` con soglia 10 in 10 minuti e i MAC sconosciuti contati solo oltre
   50 distinti per IP — distingue un'enumerazione da un ufficio che accende trenta telefoni
   nuovi — se la soglia è troppo bassa per un'installazione grande, si alza dalla pagina
   Sicurezza come le altre.
10. Ruling: limite di 60 richieste al minuto per IP, esenti gli IP fidati, con 429 senza
    blocco — protegge la CPU senza punire un telefono che riprova — costo: un NAT non fidato con
    molti telefoni dopo un blackout aspetta qualche minuto.
11. Ruling: tutte le risposte negative per token, MAC, tenant sospeso e provisioning spento
    sono lo stesso 404 vuoto — nessun oracolo su quale parte è sbagliata — costo: diagnosi più
    lenta, compensata dalla scheda «Sconosciuti» e da `last_fetch`.
12. Ruling: rotazione del token con 7 giorni di grazia e opzione immediata — i telefoni migrano
    da soli perché il file contiene già l'URL nuovo, e un token trapelato si chiude subito —
    costo: per 7 giorni due URL funzionano.
13. Ruling: MAC unico per tenant, non globale — il database per tenant non ha indici globali e
    il token lega già la richiesta a un tenant — costo: lo stesso MAC può comparire in due
    tenant per errore; ognuno riceve solo la propria configurazione.
14. Ruling: telefoni per interno limitati da `max_devices`, con errore esplicito — il limite di
    Asterisk (`max_contacts` con `remove_existing`) scollegherebbe in silenzio il telefono più
    vecchio — costo: un passo in più per chi aggiunge un secondo telefono.
15. Ruling: interno con telefoni assegnati non cancellabile (nuovo `Ref::Phone`) — coerente con
    gli altri riferimenti della Fase 2 — se l'utente preferisce lo sgancio automatico, è una
    modifica locale al servizio degli interni.
16. Ruling: anteprima con password e token mascherati, nessun download del file vero dal
    pannello o dalla REST — la REST non rivela la password dopo la creazione, e il provisioning
    non deve aprire una via laterale — costo: chi vuole controllare la password la rigenera.
17. Ruling: nessuna risincronizzazione a comando (niente `NOTIFY check-sync`), con
    risincronizzazione periodica ogni 60 minuti di default — ARI non invia `NOTIFY` e AMI è
    spento per scelta della Fase 2 — costo: dopo una password rigenerata il telefono resta
    scollegato fino a un'ora, o fino al riavvio.
18. Ruling: telefono senza interno servito con un file senza account — permette di «adottare» il
    telefono e di assegnarlo dopo, senza toccarlo — costo nullo: il file non contiene segreti.
19. Ruling: elenco dei telefoni sconosciuti in una collezione con TTL di 7 giorni e tetto di 200,
    esclusa dal backup — sopravvive ai riavvii, ma resta stato di esercizio — costo: un MAC
    visto più di 7 giorni fa va riletto dal telefono.
20. Ruling: reti del provisioning per tenant, con 404 senza evento fuori rete — il tenant
    restringe il proprio rischio senza dipendere dalla piattaforma, e un suo telefono spostato
    non si blocca — costo: una lista CIDR in più da mantenere.
21. Ruling: impostazioni `public_url` e `sip_host` di piattaforma obbligatorie, con il
    provisioning spento finché mancano, più l'override di `sip_host` per tenant — il servizio non
    conosce il proprio nome pubblico, e indovinarlo dall'intestazione `Host` lo farebbe decidere
    al client — costo: un passo di configurazione in più prima del primo telefono.
22. Ruling: solo Yealink e Snom nel pezzo 1, con il catalogo dei modelli come costante nel codice
    — due formati diversi (chiavi e XML) bastano a provare escape e architettura — costo: gli
    altri produttori aspettano il pezzo 2.
23. Ruling: generatori in Rust puro senza motore di template — escape per formato verificabile
    con snapshot e nessuna dipendenza nuova in un pezzo di sicurezza — costo: il pezzo 3 dovrà
    affiancare un motore per i template del tenant.
24. Ruling: modulo ACL nuovo `Phones` invece di riusare `Extensions` — chi gestisce l'inventario
    fisico (un tecnico) non deve poter cambiare classi di servizio e inoltri — costo: un modulo
    in più da assegnare ai ruoli personalizzati.
25. Ruling: URL con il token visibile solo con `Phones: Scrittura` — il token vale quanto le
    password di tutti gli interni del tenant — costo: chi ha solo `Lettura` non può
    configurare un telefono, ed è voluto.
26. Ruling: gli scaricamenti non vanno nell'audit, ma in `last_fetch`, più una riga di log al
    cambio di IP — un telefono si risincronizza 24 volte al giorno e l'audit diventerebbe rumore
    — costo: niente storico completo degli scaricamenti, solo l'ultimo.
27. Ruling: controllo 14 di `check-security` con errore per HTTP in chiaro e zona fidata più
    larga di `/8` — l'HTTP in chiaro con una zona così ampia equivale a servirlo a Internet —
    costo: un falso positivo per chi ha davvero una rete privata `/8` fidata e HTTP acceso, che
    vede un errore fino a quando restringe la rete.
28. Ruling: prova end-to-end con `direct_tls` di breve durata e CA locale, senza telefoni fisici
    — il test non dispone di hardware e la catena HTTPS va provata davvero — costo: i dettagli
    dei firmware reali (redirect, certificati) si scoprono solo su un telefono vero.
