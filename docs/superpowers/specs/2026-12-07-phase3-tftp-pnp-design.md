# TFTP integrato e Plug-and-Play (Fase 3, pezzo 5) — spec

Data: 2026-12-07. Catalogo: §1, riga «EndPoint Manager» (`docs/feature-catalog.md`: «server
HTTP/TFTP integrato nel binario `yggdrasil`»); roadmap Fase 3, pezzo 5 (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`, «Pezzo 5», e i suoi Ruling 6 e 7).
Parte da `develop` a `794d0bf` (pezzo 3 unito), branch `feat/phase3-tftp-pnp`. Dipende dai pezzi
1, 2 e 4: il pezzo 4 (SIP su TLS e SRTP, branch `feat/phase3-sip-tls`) non è ancora in `develop`
e va unito prima dell'esecuzione di questo piano (§5).

L'utente ha chiesto di procedere in autonomia. Tutte le scelte che le fonti non fissano sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`, perché l'utente possa rivederle. Vale il
principio fissato nel pezzo 4 della Fase 2: ogni comportamento che varia da un'installazione
all'altra è un'opzione, con un valore predefinito sensato.

I formati dei produttori per il Plug-and-Play SIP e per le opzioni DHCP vengono dalla
documentazione pubblica nota al progettista e non sono ancora confermati: sono segnati
**[ASSUNZIONE]** e il Task 1 del piano li verifica (§21) prima di costruire, con un esempio
registrato per produttore. Lo stesso vale per i comportamenti del kernel e di Asterisk che la
documentazione non chiarisce (porta 5060 condivisa, consegna del multicast, risposta di Asterisk
a un SUBSCRIBE `ua-profile`).

## 1. Perché

Il provisioning dei pezzi 1-4 funziona solo se il telefono conosce già l'URL HTTPS con il token:
qualcuno lo scrive a mano nel telefono o nell'opzione 66 del DHCP. Due casi restano scoperti:
- **telefoni che al primo avvio cercano solo un server TFTP** (modelli vecchi, firmware di
  fabbrica di alcune basi, reti dove il DHCP passa solo un indirizzo IP nell'opzione 66);
- **reti dove il DHCP non si può toccare** (router dell'operatore, DHCP gestito da altri): qui i
  telefoni Yealink, Snom e Poly chiedono la configurazione in multicast con un SUBSCRIBE SIP
  `ua-profile` su 224.0.1.75, e un centralino in ascolto risponde con l'URL.

Kalliope e FreePBX (EndPoint Manager) offrono entrambi TFTP e PnP. Qui sono due canali **in
chiaro** dentro la rete locale: devono rispettare tutte le regole già fissate (token, reti
fidate, firewall, nessuna configurazione cifrata in chiaro) senza aprire porte laterali.

## 2. Obiettivi

1. **Server TFTP nel binario**, in sola lettura (solo RRQ), spento di default, su UDP
   `0.0.0.0:6969` di default e porta configurabile dalla piattaforma; la porta 69 con un
   reindirizzamento del firewall dell'host documentato, mai con una capability.
2. Il TFTP **risponde solo alle reti fidate**, **solo con il token nel percorso**
   (`<token>/<file>`) e **mai** con una configurazione cifrata (pezzo 4: una linea `tls` o con
   SRTP, quindi anche ogni interno con cifratura `obbligatoria`).
3. **Stessa decisione dell'HTTP**: il TFTP serve esattamente i file che `/_prov/` servirebbe in
   HTTPS (file dei telefoni, file comuni, firmware, stato del firmware Snom, file
   personalizzati), con le stesse regole di token, tenant, reti del tenant, inventario e
   segreti.
4. **Plug-and-Play SIP multicast**: ascolto del SUBSCRIBE `Event: ua-profile` su
   224.0.1.75:5060 accanto ad Asterisk, solo dalle reti fidate; risposta 200 e NOTIFY con l'URL
   HTTPS di provisioning del tenant che la piattaforma ha associato alla rete del telefono.
5. **Guida DHCP** nel pannello del tenant e nei documenti: valori delle opzioni 66, 160 e 43 per
   produttore, con gli URL HTTPS e TFTP del tenant.
6. **Nessun privilegio in più**: `packaging/yggdrasil.service`, lo script OpenRC e `install.sh`
   non cambiano; nessuna capability, nessun socket grezzo.
7. **Gestione completa** da REST, pannello web (solo componenti rust-ui) e TUI, con audit e
   controllo 17 di `check-security`.
8. **Prova end-to-end** (sezione 16s) su debian-12 e alpine-3.22.

## 3. Non obiettivi (questo pezzo)

- **Scrittura TFTP (WRQ)**, elenco dei file, TFTP su IPv6: rifiutati o assenti **[scelta mia]**.
- **Server DHCP nel prodotto**: il prodotto dà solo la guida; il DHCP resta del router o del
  server dell'ufficio.
- **PnP Unicast, PnP su TCP o TLS, DHCP opzione 120**: solo il multicast UDP su 224.0.1.75.
- **Servizi di reindirizzamento dei produttori** (Yealink RPS, Snom SRAPS, GDMS): backlog della
  Fase 11 (scomposizione, «Fuori»).
- **FTP**: citato dal catalogo per Kalliope, nessun telefono del catalogo lo richiede; backlog.
- **Estensione `windowsize` (RFC 7440)**: ignorata, la finestra resta 1 **[scelta mia]**.

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Un file con password a un IP non fidato** via TFTP, per qualunque via (porta reindirizzata,
  IP fidato implicito di un trunk, blocco scaduto).
- **Una configurazione cifrata in chiaro**: il file di un telefono con una linea `tls` o con
  SRTP servito via TFTP.
- **Un TFTP che scrive**: un WRQ che crea o cambia un file, un percorso che esce dall'insieme
  dei file di `/_prov/` (`..`, percorsi assoluti, nomi fuori dai modelli riconosciuti).
- **Un oracolo o un amplificatore**: un IP non fidato che riceve una risposta qualsiasi (anche un
  errore) dal TFTP o dal PnP; una risposta PnP inviata a un indirizzo diverso da quello da cui è
  arrivato il SUBSCRIBE; più byte in uscita verso un IP non fidato di quanti ne sono entrati.
- **Asterisk disturbato**: una registrazione o una chiamata su 5060 che cade o non arriva perché
  il PnP ascolta sulla stessa porta; un riavvio di Asterisk causato dal PnP.
- **Il token nei log**: un percorso TFTP o un URL PnP scritto in chiaro in log, eventi o audit.
- **Una capability o un utente diverso**: il servizio che deve girare come root o con
  `CAP_NET_BIND_SERVICE`/`CAP_NET_RAW` per TFTP o PnP.
- **Un tenant che riceve i telefoni di un altro**: un PnP che risponde con l'URL di un tenant per
  una rete che la piattaforma non gli ha associato, o per un tenant sospeso.

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-07: `develop` a `794d0bf` più il branch `feat/phase3-sip-tls` a
`d18feaa` (pezzo 4, Task 1-7 chiusi, web e TUI in corso).

- **Rotta di provisioning** (`crates/yggdrasil-server/src/provisioning/http.rs`).
  - `decide(state, &Asked) -> Decision`: una funzione unica con i passi documentati nel commento
    del modulo (schema, forma di token e nome, indice dei token, tenant attivo, token attuale o
    in grazia, provisioning effettivo, reti del tenant, nome riconosciuto, firmware, stato del
    firmware Snom, file comune, file con MAC, configurazione cifrata, file personalizzato).
  - `Asked { ip, trusted, scheme: ClientScheme, token, file, user_agent }`; `Decision::{Serve,
    Firmware, Refuse, SecureRefused, Busy}`; `Refusal` con evento `ProvScanNote` ed `Effect`
    (sconosciuto, rifiutato); `refuse()` applica eventi, limitatore e `last_refused`.
  - Passo 13 del pezzo 4: schema `Http` e `PhoneProfile::needs_secure_channel()` → 403
    `SECURE_CONFIG_REFUSED`, `record_refused(…, RefusedReason::SecureConfigOverHttp, …)`.
  - `masked_path()` per i log; `PublicRoute` dichiarata con `inventory::submit!`.
- **Stato condiviso**: `ProvisioningShared` (indice dei token, `PlatformProvisioning` in memoria,
  `Guard` con limitatore da 60/minuto per IP e contatore dei MAC sconosciuti, semaforo dei
  firmware da 16, semaforo dei rendering) in `AppState.provisioning`; `run_index_refresh` avviato
  in `main.rs` accanto a `sip_tls::watch::spawn`.
- **Dominio del provisioning** (`crates/yggdrasil-telephony/src/provisioning/`):
  `FetchScheme { Http, Https }` (`catalog.rs`), `RefusedReason { PlainHttp, SecureConfigOverHttp }`
  e `RefusedFetch.reason` (`model.rs`), `PlatformProvisioning { public_url, sip_host,
  allow_plain_http }`, `effective()`, `parse_file_name()`, `is_valid_token()`,
  `is_valid_file_name()`, `provisioning_url()`.
- **Sicurezza** (Fase 2, pezzo 7): `security::verdict(ip, networks, implicit_trusted, banned)`
  con `Verdict::{Trusted, Blocked, Neutral}` (loopback sempre fidato); `FirewallSnapshot` in
  `SecurityShared`; `Service::{Sip, WebTenant, WebPlatform, Provisioning}`; detector con
  `Observation::ProvScan` e `spawn_prov_scan`. Le reti fidate non si bloccano mai.
- **Pezzo 4** (`feat/phase3-sip-tls`): `Encryption::{Nessuna, Preferita, Obbligatoria}`,
  `Transport::Tls`, `PhoneProfile::needs_secure_channel()`, `services::extensions::tls_available`,
  controllo 16 «SIP cifrato» di `check-security`, migrazione del tenant 16, `platform_config`
  `sip_tls`. La sezione 16r della prova non è ancora scritta.
- **Asterisk**: `[transport-udp]` e `[transport-tcp]` su `0.0.0.0:5060`, processo figlio del
  supervisore con lo stesso utente `yggdrasil` (`packaging/yggdrasil.service`, `User=yggdrasil`).
  Se il socket UDP di pjproject usa `SO_REUSEADDR` non è documentato **[ASSUNZIONE]**.
- **Dipendenze**: `libc` 0.2 è già diretta nel server; `socket2` 0.6.5 è nel `Cargo.lock` solo
  come dipendenza indiretta (tokio); nessun crate TFTP.
- **Audit di piattaforma**: costanti in `services/platform_audit.rs`
  (`provisioning.settings.set`, `firmware.*`, `security.*`).
- **Backup**: `platform_config` è incluso tranne `PLATFORM_CONFIG_NEVER = ["security_runtime"]`
  (`backup/catalog.rs`).
- **Prova**: sezioni 16o, 16p, 16q in `packaging/test/in-container-test.sh`, con la 16o che
  prepara `direct_tls` e la CA locale; container SIPp (`SIPP_PHONE_IP`, `SIPP_ALT_IP`,
  `SIPP_PROVIDER_IP`) sulla stessa rete Docker del sistema in prova.

## 6. Approcci considerati

### 6.1 Server TFTP

1. **Crate esterno** (`async-tftp` o simili): serve file da una cartella o da un trait di
   lettura; non conosce la decisione di `/_prov/`, gli IP fidati né il limite dei trasferimenti;
   manutenzione incerta.
2. **Processo esterno** (`tftpd-hpa`, `dnsmasq`): un servizio in più da installare e da tenere in
   sincronia, contro il vincolo «tutto nel binario».
3. **Implementazione propria, solo RRQ**, sopra `tokio::net::UdpSocket`: il protocollo in sola
   lettura con le opzioni RFC 2347/2348/2349 è piccolo (parser e macchina a stati pure, testabili
   senza rete), e la decisione è la stessa funzione della rotta HTTP.

**Scelta: 3 [scelta mia]**. Il Task 1 verifica i client reali (tftp-hpa, busybox, curl, uno
script python3) contro un prototipo.

### 6.2 Come il TFTP decide che cosa servire

1. **Copia della logica di `decide`** per il TFTP: due percorsi da tenere allineati a ogni pezzo
   futuro (rubrica del pezzo 8 compresa).
2. **`decide` indipendente dal canale**: la funzione si sposta in un modulo comune e riceve un
   `Channel` (`Https`, `Http`, `Tftp`) al posto di `ClientScheme`; HTTP e TFTP traducono la
   `Decision` nella propria risposta.

**Scelta: 2 [scelta mia]**. Lo spostamento è un refactor senza cambi di comportamento: le suite
esistenti di `provisioning_http` restano verdi senza modifiche.

### 6.3 PnP accanto ad Asterisk sulla porta 5060

Il SUBSCRIBE arriva a 224.0.1.75:5060/UDP. Asterisk ascolta su `0.0.0.0:5060`.
1. **Socket su `224.0.1.75:5060` con `SO_REUSEADDR`** (e `SO_REUSEPORT`, stesso utente), unito
   al gruppo sulle interfacce delle reti fidate. Linux permette il secondo bind solo se anche il
   socket di pjproject ha `SO_REUSEADDR` **[ASSUNZIONE]**. Il kernel consegna il datagramma
   multicast a tutti i socket della porta 5060, quindi anche ad Asterisk, che può rispondere
   qualcosa (401, 404, 489) **[ASSUNZIONE]**.
2. **Asterisk legato agli indirizzi unicast** invece che a `0.0.0.0`, così `224.0.1.75:5060`
   resta libero: tocca tutti i trasporti SIP, il loopback e gli host con più indirizzi.
3. **Socket grezzo o cattura dei pacchetti**: richiede `CAP_NET_RAW`, escluso.
4. **Modulo o dialplan di Asterisk** che risponde al SUBSCRIBE: Asterisk non ha un gestore
   `ua-profile`, servirebbe un modulo C nella build firmata.

**Scelta: 1 [scelta mia]**, se il Task 1 conferma che il bind riesce accanto ad Asterisk 22.11
senza privilegi e che la risposta eventuale di Asterisk non impedisce al client della prova di
ricevere e usare il nostro NOTIFY. Se il bind non riesce, o se la risposta di Asterisk rompe il
PnP, ci si ferma e si chiede: l'alternativa 2 cambia il SIP di tutti i telefoni.

## 7. Modello dati

### 7.1 `platform_config`, documento nuovo `_id: "tftp"` (DB di controllo)

| Campo | Tipo | Regole |
|---|---|---|
| `enabled` | bool | assente = spento |
| `port` | intero | predefinito 6969; da 1024 a 65535, diverso da 5060 e 5061 **[scelta mia]** |
| `updated_at`, `updated_by` | data, stringa | ultimo salvataggio |

### 7.2 `platform_config`, documento nuovo `_id: "pnp"` (DB di controllo)

| Campo | Tipo | Regole |
|---|---|---|
| `enabled` | bool | assente = spento |
| `mappings` | elenco | al massimo 50 voci `{network, tenant}` |
| `updated_at`, `updated_by` | data, stringa | ultimo salvataggio |

- `network`: CIDR IPv4 (formato `Cidr` del pezzo 7), senza duplicati; al salvataggio deve stare
  tutto dentro una rete della zona fidata (422 «La rete … non è fra le reti fidate»).
- `tenant`: slug di un tenant esistente (422 altrimenti). Più reti possono puntare allo stesso
  tenant; una rete punta a un solo tenant.
- **Scelta della rete**: vince il prefisso più lungo che contiene l'IP del telefono, come nel
  `verdict` del pezzo 7 **[scelta mia]**.
- Alla lettura, le voci rimaste orfane (rete non più fidata, tenant cancellato, sospeso o senza
  provisioning HTTPS) restano salvate ma non rispondono e producono un avviso nel pannello e nel
  controllo 17.

### 7.3 Telefoni (DB del tenant)

- `FetchScheme` guadagna `Tftp` (`"tftp"`): `last_fetch.scheme` di uno scaricamento TFTP.
- `RefusedReason` guadagna `SecureConfigOverTftp` (`"secure_config_over_tftp"`). L'avviso del
  telefono `cifrato_rifiutato_in_chiaro` del pezzo 4 vale anche con questo motivo.

### 7.4 Migrazioni e backup

- **Tenant, migrazione 17** **[scelta mia]**: `up` non cambia documenti (i valori nuovi arrivano
  solo con gli scaricamenti); `down` riscrive `last_fetch.scheme: "tftp"` in `"http"` e
  `last_refused.reason: "secure_config_over_tftp"` in `"secure_config_over_http"`, così un
  binario precedente legge ancora i telefoni. Nessun indice.
- **Controllo**: nessuna migrazione (documenti assenti = spenti).
- **Backup**: nessuna collezione nuova; i documenti `tftp` e `pnp` di `platform_config` entrano
  nel backup con il resto. Il test `every_collection_is_classified_exactly_once` resta verde
  senza modifiche. Un ripristino completo su un'altra macchina riporta le associazioni PnP: le
  reti che non sono fidate lì diventano orfane (§7.2), mai attive.
- **Stato in memoria** (mai nel DB): stato dei listener, contatori, ultime 100 richieste PnP.

## 8. Server TFTP

### 8.1 Ascolto e ciclo di vita

- Socket UDP su `0.0.0.0:<port>` (solo IPv4), aperto da un task del server quando `enabled` è
  vero; il cambio di porta o lo spegnimento chiude il socket e i trasferimenti in corso; non si
  avvia in modalità setup.
- Un errore di bind (porta occupata, porta privilegiata) non ferma il servizio: lo stato del
  listener porta l'errore (pannello, REST, controllo 17) e il task riprova ogni 60 secondi.
- Ogni trasferimento usa un socket nuovo su porta effimera (il TID del server, RFC 1350).

### 8.2 Filtro d'ingresso

Per ogni datagramma sulla porta d'ascolto, nell'ordine:
1. IP sorgente non fidato secondo `verdict(ip, reti, &[], banned)` (zona fidata o loopback; gli
   host dei trunk **non** contano come fidati per il TFTP) → **nessuna risposta**, contatore
   `refused_untrusted` e un `debug` nel log; nessun evento del rilevamento **[scelta mia]**;
2. datagramma oltre 512 byte, opcode diverso da RRQ/WRQ o pacchetto malformato → nessuna
   risposta;
3. WRQ → ERROR 2 «Access violation»;
4. oltre 64 trasferimenti in corso, o oltre 4 dallo stesso IP → ERROR 0 «Server busy, retry»;
5. altrimenti il trasferimento parte (§8.4).

### 8.3 Richiesta (RRQ)

- **Nome**: `<token>/<file>`; un `/` iniziale si toglie. Nessun altro separatore: il nome deve
  dividersi in esattamente due parti con `is_valid_token` e `is_valid_file_name` del pezzo 1,
  altrimenti ERROR 1 «File not found» (con l'evento del pezzo 1 per un token malformato).
- **Modo**: `octet`; `netascii` si serve come `octet`, senza conversione **[scelta mia]**; ogni
  altro modo (`mail`) → ERROR 0 «Unsupported mode».
- **Opzioni** (RFC 2347), solo se il client le chiede, con OACK:
  - `blksize` (RFC 2348): accettata fra 8 e 65464, risposta `min(richiesta, 1428)` **[scelta mia]**;
  - `tsize` (RFC 2349): risposta con la dimensione del file;
  - `timeout` (RFC 2349): accettata fra 1 e 10 secondi, altrimenti ignorata;
  - ogni altra opzione (`windowsize` compresa) si ignora.
- **Decisione**: `decide` comune (§6.2) con `Channel::Tftp`, `trusted = true`, `user_agent`
  vuoto. Traduzione:

| Decisione | Risposta TFTP |
|---|---|
| `Serve` | i byte del file |
| `Firmware` | il file dal disco in streaming, con il permesso dei firmware (16 insieme, condiviso con l'HTTP) tenuto fino alla fine |
| `Refuse` (ogni 404 del pezzo 1) | ERROR 1 «File not found», con gli stessi effetti (eventi, sconosciuti, `last_refused`) |
| `SecureRefused` | ERROR 2 «Access violation», `record_refused(…, SecureConfigOverTftp, …)`, `warn` con tenant e MAC |
| `Busy` (rendering o firmware occupati) | ERROR 0 «Server busy, retry» |
| errore interno | ERROR 0 «Server error» e un `error` nel log |

- **Configurazione cifrata**: nel passo 13 di `decide` la condizione diventa «canale in chiaro»
  (`Http` o `Tftp`) e `needs_secure_channel()`. Con `Channel::Tftp` vale sempre, anche senza
  `allow_plain_http`: copre gli interni `obbligatoria` e anche quelli `preferita` (la loro linea è
  `tls`, pezzo 4 §10.1) **[scelta mia]**.
- **Schema HTTP**: il passo 1 di `decide` (HTTP senza permesso) non tocca il TFTP: il TFTP ha il
  suo interruttore e il suo filtro d'ingresso.
- **Scaricamento riuscito**: `last_fetch` con `scheme = "tftp"`, `ip`, `file`, `user_agent`
  vuoto, scritto all'ACK dell'ultimo blocco (non alla richiesta) **[scelta mia]**.

### 8.4 Trasferimento

- Blocchi della dimensione negoziata (512 senza opzione); l'ultimo è più corto (anche vuoto se
  il file è un multiplo esatto).
- Ritrasmissione dopo il `timeout` negoziato (predefinito 2 secondi), al massimo 5 volte, poi
  abbandono silenzioso. Un ACK duplicato non provoca ritrasmissioni (niente «Sorcerer's
  Apprentice»). Un pacchetto da un TID diverso riceve ERROR 5 «Unknown transfer ID» e non tocca
  il trasferimento.
- Numero di blocco a 16 bit con **rollover a 0** dopo 65535, così un firmware oltre 32 MiB passa
  anche a 512 byte **[scelta mia]**.
- Durata massima di un trasferimento 30 minuti; file con MAC e file comuni al massimo 1 MiB in
  memoria, firmware in streaming dal disco.
- I file si generano una volta alla richiesta: un cambio dell'interno durante il trasferimento
  vale al trasferimento successivo.

### 8.5 Porta 69

Il servizio non apre mai la 69. La documentazione spiega il reindirizzamento con nftables
(`udp dport 69 redirect to :6969` nella catena `prerouting` della tabella `nat`) e con iptables
(`-t nat -A PREROUTING -p udp --dport 69 -j REDIRECT --to-ports 6969`); il server risponde dalla
sua porta effimera, quindi non serve il modulo `nf_conntrack_tftp` **[ASSUNZIONE]**, verificata
dal Task 1 se il container della prova lo permette. Il pannello mostra la stessa guida.

## 9. Plug-and-Play SIP multicast

### 9.1 Ascolto

- Socket UDP su `224.0.1.75:5060` con `SO_REUSEADDR` e `SO_REUSEPORT` (`socket2`), con
  `IP_MULTICAST_ALL` a 0 sul nostro socket, aperto solo con `enabled` **[scelta mia]**.
- **Interfacce**: il socket si unisce al gruppo (`IP_ADD_MEMBERSHIP`) su ogni indirizzo IPv4
  locale (letto con `getifaddrs` di `libc`) che sta dentro una rete fidata; l'elenco si ricalcola
  ogni 60 secondi e a ogni cambio delle reti fidate **[scelta mia]**. Senza interfacce fidate il
  listener resta aperto senza gruppi e lo stato lo dice.
- **Invio**: un secondo socket UDP su `0.0.0.0` con porta effimera manda 200 e NOTIFY.
- Errore di bind o di unione: stato del listener con l'errore, nuovo tentativo ogni 60 secondi,
  Asterisk mai toccato.

### 9.2 Richiesta accettata

Un datagramma riceve risposta solo se, nell'ordine (al primo «no», **nessuna risposta**, mai un
errore SIP: il 4xx lo potrebbe già mandare Asterisk):
1. IP sorgente fidato (stessa regola del TFTP, §8.2.1);
2. al massimo 4096 byte, testo UTF-8, metodo `SUBSCRIBE`, versione `SIP/2.0`;
3. intestazione `Event` (o la forma breve `o`) con il pacchetto `ua-profile` e
   `profile-type` uguale a `device` (o assente) **[ASSUNZIONE]**;
4. `Call-ID`, `CSeq`, `From` con tag, `To`, almeno un `Via` presenti;
5. MAC leggibile dall'utente del Request-URI o del `From` (`MAC%3a<12 cifre>` o `MAC:<…>`, in
   minuscolo o maiuscolo) **[ASSUNZIONE]**;
6. produttore riconosciuto dal parametro `vendor` dell'`Event` o dallo `User-Agent` fra quelli
   della tabella §9.4;
7. rete associata nel documento `pnp` (prefisso più lungo) a un tenant attivo con provisioning
   effettivo e `public_url` della piattaforma in `https://` (con un `public_url` in `http://`
   il PnP non risponde: l'URL che diamo è sempre HTTPS) **[scelta mia]**;
8. limiti: al massimo 1 risposta per MAC ogni 30 secondi, 10 al minuto per IP, 120 al minuto in
   tutto; una ritrasmissione dello stesso `Call-ID` e `CSeq` entro 32 secondi riceve di nuovo il
   200, non un secondo NOTIFY.

Ogni richiesta, accettata o no, entra nel registro in memoria delle ultime 100 (ora, IP, MAC,
produttore, modello, tenant scelto o motivo del silenzio), senza URL né token.

### 9.3 Risposta

- **200 OK** all'indirizzo e alla porta **da cui è arrivato il datagramma**, mai a `Via`,
  `Contact` o `received` diversi (nessuna riflessione verso terzi) **[scelta mia]**: `Via`,
  `From`, `Call-ID`, `CSeq` copiati, `To` con un tag nuovo, `Expires: 0`, `Contact` con il nostro
  IP e la porta del socket d'invio, `Content-Length: 0`.
- **NOTIFY** subito dopo, allo stesso indirizzo e porta: Request-URI dal `Contact` del SUBSCRIBE
  (o dal `From` se manca), `From` = `To` del 200 con il nostro tag, `To` = `From` del SUBSCRIBE,
  stesso `Call-ID`, `CSeq` nuovo, `Event` copiato, `Subscription-State: terminated;reason=timeout`
  **[ASSUNZIONE]**, `Content-Type: application/url`, corpo = URL della §9.4. Una
  ritrasmissione del NOTIFY dopo 1, 2 e 4 secondi se non arriva un 200, poi stop.
- Formato esatto (intestazioni attese da ciascun produttore, `Subscription-State`, tipo del
  corpo) fissato dal Task 1 con un esempio per produttore in
  `crates/yggdrasil-telephony/tests/fixtures/pnp/`.

### 9.4 URL per produttore

`<base>` = `provisioning_url(public_url effettivo, token attuale)` del tenant
(`https://host[:porta]/_prov/<token>/`). Tutte **[ASSUNZIONE]**, da confermare nel Task 1:

| Produttore | Riconosciuto da | Corpo del NOTIFY |
|---|---|---|
| Yealink | `vendor="Yealink"` | `<base>` (il telefono aggiunge `y0000000000xx.cfg` e `<mac>.cfg`) |
| Snom | `vendor="snom"` | `<base>snom<modello>.htm` con il modello dell'`Event`; senza modello `<base><mac>.xml` |
| Poly | `vendor="Polycom"` o `"Poly"` | `<base>` |
| Fanvil | `vendor="Fanvil"` | `<base>` se il Task 1 trova il PnP documentato, altrimenti non supportato |
| Grandstream | `vendor="Grandstream"` | `<base>` se il Task 1 trova il PnP documentato, altrimenti non supportato |
| Gigaset | — | non supportato (le basi DECT non usano il PnP SIP) |

Un produttore non supportato non riceve risposta (motivo nel registro in memoria).

### 9.5 Telefono sconosciuto

Il PnP risponde anche per un MAC che non è nell'inventario del tenant: è il suo scopo. Il
telefono scarica poi da `/_prov/` in HTTPS, riceve il file comune e, per il file con MAC, entra
nell'elenco «Sconosciuti» del pezzo 1, da cui l'amministratore lo aggiunge con un clic.

## 10. Sicurezza

- **Solo reti fidate** per TFTP e PnP, sempre: nessuna opzione per allargarle. L'accesso per
  servizio del pezzo 7 non cambia (nessun `Service` nuovo): TFTP e PnP sono «solo fidate» per
  costruzione **[scelta mia]**.
- **Token in chiaro nella LAN**: il percorso TFTP e il corpo del NOTIFY portano il token del
  tenant in chiaro sulla rete fidata, come l'opzione 66 del DHCP. Il MAC registrato resta
  necessario per un file con password, e il pannello lo dice accanto agli interruttori; chi teme
  la LAN lascia spenti TFTP e PnP e usa l'HTTPS **[scelta mia]**.
- **Rilevamento**: dalle reti fidate i 404 del TFTP producono gli eventi `prov_scan` del pezzo 1
  con l'esito «ignorato perché fidato» (stessa funzione `refuse`); il PnP non produce eventi. Il
  limitatore da 60/minuto del pezzo 1 non tocca il TFTP: gli IP fidati ne sono esenti.
- **Segreti**: nei log il percorso TFTP è `***/<file>` (stessa `masked_path`), l'URL PnP non
  compare mai (solo tenant, produttore e MAC); nessuna password SIP in log, eventi o audit; test
  dedicati con il log catturato.
- **Nessun privilegio**: 6969 e 5060 non sono porte privilegiate; `IP_ADD_MEMBERSHIP`,
  `SO_REUSEADDR` e `SO_REUSEPORT` non richiedono capability **[ASSUNZIONE]**, verificate dal
  Task 1 con un utente senza capability. Unità systemd, script OpenRC e `install.sh` invariati;
  la documentazione dice di aprire nel firewall dell'host la porta TFTP e il multicast
  224.0.1.75:5060 solo verso la LAN.
- **Risorse**: tetti dei trasferimenti (64, 4 per IP), della durata, dei limiti PnP e del
  registro in memoria; un datagramma non fidato non alloca stato.

## 11. REST

### 11.1 Piattaforma

Sessione di piattaforma (`authenticate_platform_admin`) e `require_client_addr`, come
`/platform/provisioning`.

| Metodo e percorso | Note |
|---|---|
| `GET /platform/tftp` | `{enabled, port, status: {listening, error, transfers, refused_untrusted}}` |
| `PUT /platform/tftp` | `{enabled, port?}`; 200, 422 (porta fuori intervallo, 5060/5061) |
| `GET /platform/pnp` | `{enabled, mappings: [{network, tenant, problem}], status: {listening, groups: [ip], error}, recent: [...]}` |
| `PUT /platform/pnp` | `{enabled, mappings}`; 200, 422 (rete non fidata, tenant inesistente, duplicato, oltre 50) |

`problem` vale `null`, `"rete_non_fidata"`, `"tenant_assente"`, `"tenant_sospeso"`,
`"provisioning_spento"` o `"url_non_https"`.

### 11.2 Tenant

`GET /{slug}/provisioning` (`Phones: Lettura`) guadagna **[scelta mia]**:
- `tftp_url`: `tftp://<sip_host effettivo>:<porta>/<token>/`, con il token mascherato senza
  `Phones: Scrittura` (come `url`), `null` con il TFTP spento;
- `pnp_networks`: le reti che la piattaforma ha associato al tenant (solo le reti, nessun altro
  tenant);
- `dhcp`: la guida (§13), un elenco `{option, vendors, value, note}` con gli stessi URL
  (mascherati senza `Scrittura`).

Nessuna rotta nuova per il tenant, nessuna scrittura: TFTP e PnP sono della piattaforma.

## 12. ACL

Nessun modulo nuovo e seed invariato (versione 7) **[scelta mia]**: le impostazioni sono della
sola piattaforma; i campi nuovi del tenant stanno nella vista del provisioning, sotto `Phones`.

## 13. Guida DHCP

Funzione pura `dhcp_guide(https_url, tftp_url: Option) -> Vec<DhcpHint>` nel dominio, usata da
REST, web e TUI. Valori **[ASSUNZIONE]**, da confermare nel Task 1:

| Opzione | Produttori | Valore |
|---|---|---|
| 66 | tutti | URL HTTPS del tenant; in alternativa `tftp://host:porta/<token>/` (con la 69 reindirizzata, solo l'host per i telefoni che accettano un IP) |
| 160 | Poly, Yealink | URL HTTPS del tenant (stringa) |
| 43 | Fanvil, Grandstream, Snom (dove documentato) | sotto-opzioni in esadecimale (TLV) costruite dalla funzione, con l'URL HTTPS |

- La guida avvisa che l'opzione 66 vince sul PnP per i telefoni che le usano entrambe
  **[ASSUNZIONE]** e che il token nell'opzione è visibile a tutta la LAN.
- `packaging/README.md` riporta esempi per ISC dhcpd, Kea, dnsmasq e MikroTik.

## 14. Web (solo componenti rust-ui, a tutta larghezza)

- **Piattaforma, pagina «Provisioning»** (`/platform/admin/provisioning`): Tabs nuove «TFTP» e
  «Plug-and-Play» accanto alle impostazioni di oggi **[scelta mia]**.
  - «TFTP»: Card con Switch, Input della porta, Badge dello stato («In ascolto», «Spento»,
    «Errore»), Alert con l'errore del bind, contatori, Alert con la guida al reindirizzamento
    della 69, nota sul token in chiaro nella LAN; Button «Salva»; toast Sonner.
  - «Plug-and-Play»: Card con Switch, Data Grid delle associazioni (rete, tenant con Select,
    problema con Badge), Button per aggiungere e togliere righe, gruppi uniti, Alert con l'errore;
    Data Grid delle ultime richieste; AlertDialog prima di salvare un'associazione che punta un
    tenant diverso per una rete già associata.
- **Tenant, pagina «Telefoni», scheda «Impostazioni»**: Card «Rete locale» con l'URL TFTP (o la
  nota «Il TFTP è spento dalla piattaforma»), le reti PnP del tenant e la guida DHCP in una Table
  con Button «Copia».
- Testi in `crates/yggdrasil-ui/src/phones.rs` (sezioni «TFTP», «Plug-and-Play», «Guida DHCP»);
  ogni messaggio che arriva al browser in `MANAGE_MESSAGES`.
- Screenshot chiaro e scuro, a 1440 e a 390.

## 15. TUI

- Vista di piattaforma «Provisioning»: sezioni TFTP (stato, accensione, porta) e Plug-and-Play
  (stato, associazioni con aggiunta e rimozione, ultime richieste).
- Vista del provisioning del tenant: URL TFTP, reti PnP e guida DHCP.
- Operazioni nuove del canale, solo con la sessione di piattaforma: `tftp_get`, `tftp_set`,
  `pnp_get`, `pnp_set`; i campi nuovi del tenant passano dall'operazione esistente del
  provisioning del tenant. Stessi servizi, codici e messaggi della REST.

## 16. Audit

- Piattaforma: `tftp.settings.set` (oggetto `acceso, porta 6969` o `spento`) e
  `pnp.settings.set` (oggetto `acceso, 3 reti` o `spento`), mai token né URL.
- Tenant: nessuna azione nuova. Gli scaricamenti TFTP e le risposte PnP non vanno nell'audit
  (`last_fetch`, `last_refused` e il registro in memoria bastano) **[scelta mia]**.

## 17. `check-security`: controllo 17 «TFTP e Plug-and-Play»

- `ok` con entrambi spenti, oppure accesi e in ordine.
- **Errore**: TFTP o PnP accesi con il listener in errore (bind o unione falliti).
- **Avviso**:
  - TFTP o PnP accesi senza reti fidate (rispondono solo al loopback);
  - PnP acceso senza gruppi uniti;
  - un'associazione PnP con un `problem` (§11.1);
  - TFTP acceso mentre telefoni di un tenant hanno linee cifrate (riceveranno ERROR 2 se lo
    usano), con i conteggi per tenant.

## 18. Documenti

- `README.md` e `packaging/README.md`: «TFTP e Plug-and-Play» (accensione, porta 6969 e
  reindirizzamento della 69 con nftables e iptables, firewall dell'host verso la LAN, solo reti
  fidate, token in chiaro nella LAN, nessuna configurazione cifrata in TFTP, associazioni PnP,
  produttori supportati, guida DHCP con esempi, limiti).
- `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

## 19. Prova end-to-end: sezione 16s

Nuova sezione `16s` in `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, dopo la 16r e prima della «16p (seguito)», dentro la configurazione
`direct_tls` della 16o (CA, certificato per `PBX_IP`, `prov-ca`, `prov-get`). Interni nuovi 188
(`nessuna`) e 189 (`obbligatoria`), telefoni nuovi Yealink T54W (188), Snom D785 (189) e Poly
VVX450 (188, seconda linea assente), con MAC propri; il Task 8 verifica che numeri e MAC siano
liberi rispetto a 16o-16r **[scelta mia]**. Client: `tftp-hpa` e `curl` nel container SIPp, il
`tftp` di busybox dove c'è, uno script python3 per opzioni, WRQ, TID sbagliati e PnP; la rete
del container SIPp è fidata come nella 16o, quella di `SIPP_ALT_IP` no.

**Casi.**
1. **Spento di default.** Nessun socket su 6969 né su 224.0.1.75:5060 (`ss -lun`); un RRQ va in
   timeout; un SUBSCRIBE PnP non riceve risposta; controllo 17 `ok`.
2. **Accensione TFTP.** `PUT /platform/tftp {"enabled": true}`: 200, audit `tftp.settings.set`,
   `ss` mostra 6969 del processo `yggdrasil`; `CapEff` del processo a zero; unità e script
   invariati.
3. **File del telefono.** `tftp-hpa` da un IP fidato scarica `<token>/<mac>.cfg` del Yealink di
   188: SHA-256 uguale al file scaricato in HTTPS; `last_fetch.scheme = "tftp"`; le credenziali
   registrano 188 su UDP.
4. **Client e opzioni.** Lo stesso file con `curl tftp://` (`--tftp-blksize 1428`), con busybox e
   con lo script python3 (`blksize` 1428 e 65464, `tsize`, `timeout`): stessi byte, OACK con 1428
   e la dimensione giusta; un client senza opzioni riceve blocchi da 512.
5. **File comune e Poly.** `y0000000000xx.cfg` e i due file del Poly via TFTP uguali all'HTTPS.
6. **Non fidato.** Da `SIPP_ALT_IP`: RRQ con il token giusto senza alcuna risposta (timeout),
   `refused_untrusted` cresce, nessun evento, nessun file.
7. **Token e nomi.** Da un IP fidato: token sconosciuto → ERROR 1 ed evento `prov_scan`
   «ignorato perché fidato»; `../etc/passwd`, `/etc/passwd`, `<token>/../x` → ERROR 1; MAC
   sconosciuto con il token giusto → ERROR 1 e il MAC fra gli «Sconosciuti».
8. **Configurazione cifrata.** Con il TLS di piattaforma acceso, il file dello Snom di 189
   (`obbligatoria`) via TFTP → ERROR 2, `last_refused.reason = "secure_config_over_tftp"`,
   avviso `cifrato_rifiutato_in_chiaro` nel dettaglio; 188 portato a `preferita` → ERROR 2;
   riportato a `nessuna` → di nuovo servito.
9. **Sola lettura.** WRQ → ERROR 2 e nessun file creato sul sistema; un pacchetto da un TID
   sbagliato durante un trasferimento → ERROR 5 e il trasferimento finisce bene.
10. **Firmware.** Un firmware finto da 3 MiB caricato per il T54W e scelto dal tenant si scarica
    via TFTP con `blksize` 512 e 1428: SHA-256 uguale; il semaforo dei firmware è condiviso
    (17 scaricamenti insieme: almeno uno riceve ERROR 0).
11. **Reti del tenant.** `networks` del tenant senza la rete del container SIPp → ERROR 1 e
    `last_refused`; ripristinate, servito.
12. **Porta.** `PUT` con `port` 6970: 6969 chiusa, 6970 risponde; `port` 69 e 5060 → 422; ritorno
    a 6969. Reindirizzamento 69 → 6969 con nftables nel container del sistema, se il Task 1 lo
    ha trovato possibile: `tftp-hpa` sulla 69 scarica lo stesso file; altrimenti limite
    dichiarato.
13. **Accensione PnP.** `PUT /platform/pnp` con la rete del container SIPp verso il tenant: 200,
    audit `pnp.settings.set`, stato con il gruppo unito sull'interfaccia del sistema.
14. **PnP Yealink e Snom.** Lo script python3 manda il SUBSCRIBE registrato dal Task 1 per
    Yealink a 224.0.1.75:5060: riceve 200 e NOTIFY con `https://PBX_IP/_prov/<token>/`; con
    quell'URL `prov-get` scarica il file comune; il SUBSCRIBE Snom riceve
    `<base>snom785.htm`. La richiesta compare fra le ultime con il tenant scelto.
15. **PnP silenzioso.** Nessuna risposta: da `SIPP_ALT_IP`; da una rete fidata non associata;
    con `vendor` sconosciuto; con il tenant sospeso; con il `public_url` della piattaforma in
    `http://` (con `allow_plain_http`, come nella 16o), poi ripristinato; seconda richiesta dello stesso MAC entro 30 secondi (solo il 200
    della ritrasmissione).
16. **Convivenza con Asterisk.** Durante i casi 14-15 un interno registrato su UDP 5060 si
    registra di nuovo e una chiamata SIPp riesce; la risposta di Asterisk al SUBSCRIBE è quella
    annotata dal Task 1; `asterisk -rx "pjsip show transports"` invariato; nessun riavvio di
    Asterisk.
17. **Validazioni PnP.** Rete fuori dalla zona fidata → 422; tenant inesistente → 422; rete
    duplicata → 422; tolta la rete fidata dopo il salvataggio, l'associazione mostra
    `rete_non_fidata` e il PnP tace.
18. **Permessi.** Un utente del tenant su `/platform/tftp` e `/platform/pnp` riceve 401 o 403;
    `Phones: Lettura` vede `tftp_url` e la guida con il token mascherato, `Scrittura` in chiaro.
19. **Pannello e TUI.** La pagina di piattaforma con le schede «TFTP» e «Plug-and-Play» e la
    scheda «Impostazioni» del tenant rispondono 200 con i testi attesi; `yggdrasil tui --raw`
    con `tftp_get` e `pnp_get` dà il JSON atteso.
20. **`check-security`.** Controllo 17 `ok`; con la 6970 occupata da un processo di prova e il
    TFTP spostato lì, errore; con un'associazione orfana, avviso; ripristinato, `ok`.
21. **Backup.** Un backup manuale contiene `platform_config` `tftp` e `pnp`; nessuna collezione
    nuova.
22. **Segreti e spegnimento.** Nel log del servizio, negli eventi e nell'audit non compaiono il
    token né le password di 188 e 189 (il percorso TFTP appare come `***/<file>`); spenti TFTP e
    PnP, i socket si chiudono; pulizia di interni, telefoni, firmware, associazioni e TLS.

Limite dichiarato: nessun telefono fisico; il PnP si prova con i SUBSCRIBE registrati dal Task 1,
non con un firmware vero.

## 20. Esecuzione: prerequisito

Il piano si esegue con il pezzo 4 già unito in `develop`: il branch `feat/phase3-tftp-pnp` si
riallinea (rebase su `develop` aggiornato) prima del Task 2. Spec e piano non dipendono da
codice del pezzo 4 non ancora scritto: usano solo `needs_secure_channel()`, `RefusedReason`,
`Encryption` e `tls_available`, già sul branch del pezzo 4.

## 21. Task 1: verifiche prima di costruire

Su container con l'Asterisk 22.11 della release (come `packaging/test/sipp/spike-tls`), con una
cartella nuova `packaging/test/sipp/spike-tftp-pnp/`, e dalla documentazione ufficiale dei
produttori. Ogni risposta con l'evidenza (fonte, comando, uscita) nel documento
`docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`; dove la documentazione tace,
**[ASSUNZIONE]**.

1. **Client TFTP**: con un prototipo python3 che registra i pacchetti, che cosa mandano
   `tftp-hpa` (Debian 12), il `tftp` di busybox (Alpine 3.22), `curl` e uno script python3: forma
   del nome (con o senza `/`), modo predefinito, opzioni mandate, reazione a OACK, a ERROR, a un
   blocco vuoto finale e al rollover. Reindirizzamento 69 → 6969 con nftables nel container del
   sistema in prova (permesso? risposta dalla porta effimera accettata?).
2. **Porta 5060 condivisa**: con Asterisk su `0.0.0.0:5060`, un socket python3 come utente senza
   capability (`capsh --print`, `CapEff` 0) riesce il bind su `224.0.1.75:5060` con
   `SO_REUSEADDR`, con `SO_REUSEPORT`, con entrambi? Anche con l'utente di Asterisk diverso?
   `IP_ADD_MEMBERSHIP` senza capability?
3. **Consegna e risposta di Asterisk**: un SUBSCRIBE `ua-profile` in multicast da un altro
   container della stessa rete Docker arriva al nostro socket (e il bridge Docker inoltra il
   multicast)? Arriva anche ad Asterisk? Che cosa risponde Asterisk (codice, tempo) e che cosa
   scrive in `security.log`? Il client riceve il nostro 200 e il NOTIFY? Registrazioni e chiamate
   su 5060 continuano?
4. **Produttori PnP**: per Yealink, Snom, Poly, Fanvil e Grandstream, dal manuale: SUBSCRIBE
   d'esempio (Request-URI, `From`, `Event` con i parametri, `Accept`), NOTIFY atteso
   (`Subscription-State`, `Content-Type`, forma dell'URL, segnaposto come `{mac}`), porta da cui
   il telefono accetta il NOTIFY; fixture in `crates/yggdrasil-telephony/tests/fixtures/pnp/`.
5. **Produttori TFTP e DHCP**: nomi chiesti in TFTP al primo avvio per ogni produttore (gli
   stessi di `parse_file_name`?), opzione 66 con URL `tftp://host:porta/percorso`, opzioni 160 e
   43 (codifica delle sotto-opzioni), precedenza fra DHCP e PnP.
6. **Rust**: `socket2` 0.6 come dipendenza diretta (`set_reuse_port`, `join_multicast_v4`,
   `IP_MULTICAST_ALL` tramite `libc`), `getifaddrs` di `libc` per gli indirizzi locali;
   `tokio::net::UdpSocket::from_std`.

Una risposta che contraddice questa spec va scritta in fondo al documento sotto «Vincoli per i
task successivi», con la correzione e il task che la applica. Se il bind su 5060 accanto ad
Asterisk non riesce senza privilegi, o se la risposta di Asterisk impedisce al client di usare il
NOTIFY, ci si ferma e si chiede (§6.3).

## 22. Lasciato a chi costruisce

- La forma esatta dei tipi Rust, purché rispetti i nomi e i valori JSON delle §7 e §11.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano, senza segreti e in `MANAGE_MESSAGES` quelli del web;
  i testi degli ERROR TFTP restano in inglese ASCII (li legge il firmware).
- Le intestazioni esatte di 200 e NOTIFY e la codifica dell'opzione 43, secondo il Task 1.

## 23. Scelte prese in autonomia

1. Ruling: server TFTP scritto nel binario, solo RRQ, senza crate esterni — il protocollo in
   sola lettura è piccolo e deve chiamare la stessa decisione di `/_prov/` — costo: bug di
   protocollo nostri, coperti da test puri e da quattro client nella prova.
2. Ruling: `decide` diventa indipendente dal canale (`Channel::{Https, Http, Tftp}`) e si sposta
   in un modulo comune — un solo posto per token, reti, inventario e regola del canale sicuro —
   costo: un refactor della rotta pubblica, protetto dalle suite esistenti invariate.
3. Ruling: TFTP e PnP rispondono solo alla zona fidata e al loopback, gli host dei trunk esclusi
   — è la regola della scomposizione e un trunk non è un telefono — costo: un telefono in una
   rete non fidata deve usare l'HTTPS.
4. Ruling: a un IP non fidato nessuna risposta (né ERROR TFTP né SIP), nessun evento — niente
   oracolo né amplificazione; senza risposta non c'è nulla da bloccare — costo: uno scanner non
   finisce nel rilevamento, solo in un contatore.
5. Ruling: via TFTP nessuna configurazione con linee `tls` o SRTP, quindi né `obbligatoria` né
   `preferita` — la regola del pezzo 4 («niente configurazione cifrata in chiaro») è più larga
   della scomposizione e la contiene — costo: un telefono con una linea `preferita` deve usare
   l'HTTPS.
6. Ruling: motivo nuovo `secure_config_over_tftp` e schema `tftp` nei telefoni, con la
   migrazione 17 che li riporta ai valori vecchi nel `down` — il pannello dice da dove arrivava
   il telefono e un ritorno indietro legge ancora i documenti — costo: una migrazione quasi
   vuota.
7. Ruling: porta 6969 predefinita, configurabile da 1024 a 65535 (non 5060 né 5061), la 69 solo
   con il reindirizzamento dell'host — servizio senza capability (pezzo 7 della Fase 2) — costo:
   una regola di firewall per i telefoni che accettano solo la 69.
8. Ruling: porta e accensione in `platform_config`, non in `config.toml`, con il listener che si
   riapre a caldo — l'amministratore di piattaforma lo gestisce dal pannello come il resto del
   provisioning — costo: un task che segue i cambi di configurazione.
9. Ruling: `netascii` servito come `octet`, `windowsize` ignorata, `blksize` al massimo 1428 —
   i telefoni chiedono `octet` e 1428 sta in un'MTU Ethernet senza frammenti — costo: un client
   `netascii` riceve i fine riga Unix.
10. Ruling: rollover del numero di blocco a 0 — un firmware oltre 32 MiB passa anche a 512 byte —
    costo: un client che non accetta il rollover si ferma su file grandi senza `blksize`.
11. Ruling: firmware serviti anche via TFTP, con lo stesso semaforo da 16 dell'HTTP — chi
    provisiona in TFTP aggiorna il firmware dallo stesso server — costo: trasferimenti lunghi
    occupano permessi anche per l'HTTPS.
12. Ruling: tetti di 64 trasferimenti, 4 per IP, 5 ritrasmissioni, 30 minuti — l'avvio di cento
    telefoni insieme passa a ondate senza esaurire la memoria — costo: oltre i 64 i telefoni
    riprovano.
13. Ruling: `last_fetch` scritto all'ACK dell'ultimo blocco — un trasferimento interrotto non è
    uno scaricamento — costo: un telefono che perde l'ultimo ACK non risulta aggiornato.
14. Ruling: PnP con un socket su 224.0.1.75:5060 con `SO_REUSEADDR`/`SO_REUSEPORT` accanto ad
    Asterisk; se il Task 1 lo smentisce ci si ferma e si chiede — l'alternativa (Asterisk legato
    agli indirizzi unicast) tocca tutto il SIP — costo: il pezzo può fermarsi al Task 1 per il
    PnP.
15. Ruling: unione al gruppo solo sulle interfacce con un indirizzo dentro una rete fidata,
    ricalcolata ogni 60 secondi — il PnP non ascolta mai su un'interfaccia verso Internet —
    costo: un'interfaccia nuova aspetta fino a 60 secondi.
16. Ruling: 200 e NOTIFY sempre all'indirizzo da cui è arrivato il datagramma — nessuna
    riflessione verso un terzo scritto in `Via` o `Contact` — costo: un telefono dietro un
    traduttore strano non riceve il NOTIFY.
17. Ruling: associazione rete → tenant della sola piattaforma, prefisso più lungo, al massimo 50
    voci, rete dentro la zona fidata al salvataggio — è la piattaforma che conosce le reti degli
    uffici e un tenant non deve poter attirare i telefoni di un altro — costo: ogni ufficio nuovo
    passa dall'amministratore di piattaforma.
18. Ruling: il PnP dà solo URL HTTPS; con `public_url` in `http://` tace — il PnP è il primo
    contatto, e un primo contatto in chiaro insegnerebbe al telefono l'HTTP — costo: chi usa
    l'HTTP in chiaro configura i telefoni a mano o con il DHCP.
19. Ruling: il PnP risponde anche ai MAC fuori inventario — è il modo di scoprirli; il file con
    password resta legato all'inventario — costo: il token del tenant arriva a ogni telefono
    della rete associata.
20. Ruling: token in chiaro nella LAN per TFTP e PnP accettato e dichiarato — è la stessa
    esposizione dell'opzione 66 e il MAC resta necessario — costo: chi sniffa la LAN fidata
    conosce il token; la difesa resta inventario, rotazione e rilevamento.
21. Ruling: il PnP non produce eventi né audit; registro in memoria delle ultime 100 richieste —
    arriva solo da reti fidate e il registro basta per capire un telefono che non parte — costo:
    la storia si perde al riavvio.
22. Ruling: nessun `Service` nuovo nell'accesso per servizio — TFTP e PnP sono «solo fidate» per
    costruzione e un interruttore «tutti» sarebbe un errore da evitare — costo: nessuno.
23. Ruling: nessun modulo ACL nuovo; vista del tenant in sola lettura sotto `Phones` — TFTP e PnP
    sono infrastruttura della piattaforma — costo: un tenant non può accendere il TFTP da solo.
24. Ruling: schede «TFTP» e «Plug-and-Play» nella pagina di piattaforma «Provisioning» invece di
    pagine nuove — stesso dominio e stesse impostazioni di base (`public_url`, `sip_host`) —
    costo: una pagina con più schede.
25. Ruling: guida DHCP come funzione pura condivisa da REST, web e TUI — un solo posto per i
    valori dei produttori — costo: i valori **[ASSUNZIONE]** non confermati dal Task 1 restano
    marcati nel pannello.
26. Ruling: controllo 17 con errori sui listener in errore e avvisi su reti, gruppi,
    associazioni orfane e telefoni cifrati — un TFTP acceso che non ascolta è un guasto
    silenzioso — costo nullo.
27. Ruling: audit solo per i salvataggi della piattaforma (`tftp.settings.set`,
    `pnp.settings.set`) — gli scaricamenti hanno già `last_fetch` — costo: nessun registro
    storico degli scaricamenti TFTP.
28. Ruling: prova 16s dentro la `direct_tls` della 16o con interni e telefoni propri (188, 189)
    — riusa CA, certificato e strumenti senza toccare i telefoni di 16o-16r — costo: la 16s
    dipende dalla 16o e dal TLS del pezzo 4.
29. Ruling: nessuna ADR nuova — TFTP e PnP stanno nelle ADR esistenti (binario unico, nessun
    container, servizio senza privilegi) — costo: se il Task 1 trova che serve una capability o
    un cambio del bind di Asterisk, ci si ferma e si chiede (kickoff §16).
