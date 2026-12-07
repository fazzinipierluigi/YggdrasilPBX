# TFTP integrato e guida DHCP (Fase 3, pezzo 5) — spec

Data: 2026-12-07. Catalogo: §1, riga «EndPoint Manager» (`docs/feature-catalog.md`: «server
HTTP/TFTP integrato nel binario `yggdrasil`»); roadmap Fase 3, pezzo 5 (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`, «Pezzo 5», e i suoi Ruling 6 e 7).
Parte da `develop` a `794d0bf` (pezzo 3 unito), branch `feat/phase3-tftp-pnp`. Dipende dai pezzi
1, 2 e 4: il pezzo 4 (SIP su TLS e SRTP, branch `feat/phase3-sip-tls`) non è ancora in `develop`
e va unito prima dell'esecuzione del piano (§18).

L'utente ha chiesto di procedere in autonomia. Tutte le scelte che le fonti non fissano sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`, perché l'utente possa rivederle. Vale il
principio fissato nel pezzo 4 della Fase 2: ogni comportamento che varia da un'installazione
all'altra è un'opzione, con un valore predefinito sensato.

Le prove preliminari del Task 1 sono in `docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`: i suoi
«Vincoli per i task successivi» sono già applicati qui. I valori DHCP che la documentazione dei
produttori non conferma restano segnati **[ASSUNZIONE]**.

## 1. Decisione dell'utente: Plug-and-Play rinviato

**Decisione dell'utente del 2026-12-07**: il Plug-and-Play SIP multicast (SUBSCRIBE `ua-profile`
su 224.0.1.75:5060) passa al backlog della Fase 11. Il pezzo 5 contiene solo il TFTP integrato e
la guida DHCP. Asterisk non cambia.

Motivo (prova del Task 1, §2):
- Asterisk 22.11 tiene `0.0.0.0:5060` senza `SO_REUSEADDR` né `SO_REUSEPORT`, e `res_pjsip` non
  ha un'opzione per attivarli: il bind di un secondo socket su `224.0.1.75:5060` fallisce con
  `EADDRINUSE` con ogni combinazione di opzioni, con lo stesso utente, con un utente diverso e
  anche da root.
- Quando un socket dell'host si unisce al gruppo, Asterisk riceve il SUBSCRIBE `ua-profile` sul
  suo socket `0.0.0.0:5060` e risponde `401 Unauthorized` in 1 ms, con le righe
  `InvalidAccountID` e `ChallengeSent` in `security.log`: un nostro 200 arriverebbe dopo una
  risposta finale già consegnata al telefono.

**Unica strada senza patch per riprenderlo**: legare i trasporti SIP di Asterisk agli indirizzi
unicast di ogni interfaccia invece che a `0.0.0.0`. Contro un indirizzo specifico, il bind su
`224.0.1.75:5060` riesce anche senza opzioni e senza capability (prova del Task 1, §2.2). La
strada tocca la configurazione SIP di tutti i telefoni e si valuta nella Fase 11.

## 2. Perché

Il provisioning dei pezzi 1-4 funziona solo se il telefono riceve un URL HTTPS con il token:
qualcuno lo scrive a mano nel telefono o nell'opzione 66 del DHCP. Restano scoperti i telefoni
che al primo avvio cercano solo un server TFTP (modelli vecchi, firmware di fabbrica, reti dove il
DHCP passa solo un indirizzo IP nell'opzione 66), e gli amministratori che non sanno quali
opzioni DHCP impostare per ogni produttore.

Kalliope e FreePBX (EndPoint Manager) offrono un server TFTP. Qui il TFTP è un canale **in chiaro**
dentro la rete locale: deve rispettare tutte le regole già fissate (token, reti fidate, nessuna
configurazione cifrata in chiaro) senza aprire porte laterali.

## 3. Obiettivi

1. **Server TFTP nel binario**, in sola lettura (solo RRQ), spento di default, su UDP
   `0.0.0.0:6969` di default e porta configurabile dalla piattaforma; la porta 69 con un
   reindirizzamento del firewall dell'host documentato, mai con una capability.
2. Il TFTP **risponde solo alle reti fidate**, **solo con il token nel percorso**
   (`<token>/<file>`) e **mai** con una configurazione cifrata (pezzo 4: una linea `tls` o con
   SRTP, quindi anche ogni interno con cifratura `obbligatoria`).
3. **Stessa decisione dell'HTTP**: il TFTP serve esattamente i file che `/_prov/` servirebbe in
   HTTPS (file dei telefoni, file comuni, firmware, stato del firmware Snom, file
   personalizzati), con le stesse regole di token, tenant, reti del tenant, inventario e segreti.
4. **Guida DHCP** nel pannello del tenant e nei documenti: valori delle opzioni 66 e 160 per
   produttore, con gli URL HTTPS e TFTP del tenant, e l'opzione 43 come esempio.
5. **Nessun privilegio in più**: `packaging/yggdrasil.service`, lo script OpenRC e `install.sh`
   non cambiano; nessuna capability; nessuna dipendenza nuova (`tokio::net::UdpSocket` basta).
6. **Gestione completa** da REST, pannello web (solo componenti rust-ui) e TUI, con audit e
   controllo 17 di `check-security`.
7. **Prova end-to-end** (sezione 16s) su debian-12 e alpine-3.22.

## 4. Non obiettivi (questo pezzo)

- **Plug-and-Play SIP multicast**: rinviato alla Fase 11 (§1).
- **Scrittura TFTP (WRQ)**, elenco dei file, TFTP su IPv6: rifiutati o assenti **[scelta mia]**.
- **Server DHCP nel prodotto**: il prodotto dà solo la guida; il DHCP resta del router o del
  server dell'ufficio.
- **Opzione 43 costruita per un produttore**: il formato delle sotto-opzioni di provisioning non
  è documentato (Task 1, §3.2); la guida la mostra solo come esempio TLV.
- **Servizi di reindirizzamento dei produttori** (Yealink RPS, Snom SRAPS, GDMS): backlog della
  Fase 11 (scomposizione, «Fuori»).
- **FTP**: citato dal catalogo per Kalliope, nessun telefono del catalogo lo richiede; backlog.
- **Estensione `windowsize` (RFC 7440)** e **risposta dall'indirizzo locale del datagramma**
  (`IP_PKTINFO`) sugli host con più indirizzi: fuori **[scelta mia]** (§8.5).

## 5. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Un file con password a un IP non fidato** via TFTP, per qualunque via (porta reindirizzata,
  IP fidato implicito di un trunk, blocco scaduto).
- **Una configurazione cifrata in chiaro**: il file di un telefono con una linea `tls` o con
  SRTP servito via TFTP.
- **Un TFTP che scrive**: un WRQ che crea o cambia un file, un percorso che esce dall'insieme
  dei file di `/_prov/` (`..`, percorsi assoluti, nomi fuori dai modelli riconosciuti).
- **Un oracolo o un amplificatore**: un IP non fidato che riceve una risposta qualsiasi (anche un
  errore) dal TFTP.
- **Il token nei log**: un percorso TFTP scritto in chiaro in log, eventi o audit.
- **Una capability, un utente diverso o un Asterisk toccato**: il servizio che deve girare come
  root o con `CAP_NET_BIND_SERVICE`; un cambio di `pjsip.conf` per questo pezzo.

## 6. Stato attuale (da cui si parte)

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
  allow_plain_http }`, `effective()`, `parse_file_name()` (i `.boot` di Yealink, `-phone.cfg` di
  Poly e `cfg.xml` di Grandstream danno `None`), `is_valid_token()`, `is_valid_file_name()`,
  `provisioning_url()`.
- **Sicurezza** (Fase 2, pezzo 7): `security::verdict(ip, networks, implicit_trusted, banned)`
  con `Verdict::{Trusted, Blocked, Neutral}` (loopback sempre fidato); `FirewallSnapshot` in
  `SecurityShared`; detector con `Observation::ProvScan`. Le reti fidate non si bloccano mai.
- **Pezzo 4** (`feat/phase3-sip-tls`): `Encryption`, `Transport::Tls`,
  `PhoneProfile::needs_secure_channel()`, `services::extensions::tls_available`, controllo 16
  «SIP cifrato», migrazione del tenant 16. La sezione 16r della prova non è ancora scritta.
- **Audit di piattaforma**: costanti in `services/platform_audit.rs`
  (`provisioning.settings.set`, `firmware.*`, `security.*`).
- **Backup**: `platform_config` è incluso tranne `PLATFORM_CONFIG_NEVER = ["security_runtime"]`
  (`backup/catalog.rs`).
- **Prova**: sezioni 16o, 16p, 16q in `packaging/test/in-container-test.sh`, con la 16o che
  prepara `direct_tls` e la CA locale; container SIPp (`SIPP_PHONE_IP`, `SIPP_ALT_IP`,
  `SIPP_PROVIDER_IP`) sulla stessa rete Docker del sistema in prova.

## 7. Approcci considerati

### 7.1 Server TFTP

1. **Crate esterno** (`async-tftp` o simili): serve file da una cartella o da un trait di
   lettura; non conosce la decisione di `/_prov/`, gli IP fidati né il limite dei trasferimenti.
2. **Processo esterno** (`tftpd-hpa`, `dnsmasq`): un servizio in più da installare e da tenere in
   sincronia, contro il vincolo «tutto nel binario».
3. **Implementazione propria, solo RRQ**, sopra `tokio::net::UdpSocket`: il protocollo in sola
   lettura con le opzioni RFC 2347/2348/2349 è piccolo (parser e macchina a stati pure, testabili
   senza rete), e la decisione è la stessa funzione della rotta HTTP.

**Scelta: 3 [scelta mia]**. Il prototipo del Task 1 ha già provato i quattro client (tftp-hpa,
busybox, curl, python3).

### 7.2 Come il TFTP decide che cosa servire

1. **Copia della logica di `decide`** per il TFTP: due percorsi da tenere allineati a ogni pezzo
   futuro (rubrica del pezzo 8 compresa).
2. **`decide` indipendente dal canale**: la funzione si sposta in un modulo comune e riceve un
   `Channel` (`Https`, `Http`, `Tftp`) al posto di `ClientScheme`; HTTP e TFTP traducono la
   `Decision` nella propria risposta.

**Scelta: 2 [scelta mia]**. Lo spostamento è un refactor senza cambi di comportamento: le suite
esistenti di `provisioning_http` restano verdi senza modifiche.

## 8. Server TFTP

### 8.1 Ascolto e ciclo di vita

- `tokio::net::UdpSocket::bind("0.0.0.0:<port>")` (solo IPv4), aperto da un task del server
  quando `enabled` è vero; nessuna opzione di socket speciale. Il cambio di porta o lo
  spegnimento chiude il socket e i trasferimenti in corso; non si avvia in modalità setup.
- Un errore di bind (porta occupata) non ferma il servizio: lo stato del listener porta l'errore
  (pannello, REST, controllo 17) e il task riprova ogni 60 secondi.
- Ogni trasferimento usa un socket nuovo `0.0.0.0:0` (il TID del server, RFC 1350).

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

- **Nome** (Task 1, §1 e §3.1): si accettano `<token>/<file>` e `/<token>/<file>` (il `/`
  iniziale si toglie). Unica forma con un segmento in più: `<token>/snom<tipo>/snom<tipo>-firmware.htm`
  con lo stesso `<tipo>` nei due segmenti, letta come `snom<tipo>-firmware.htm` **[scelta mia]**.
  Il token deve passare `is_valid_token` e il file `is_valid_file_name` del pezzo 1; ogni altra
  forma (`..`, più separatori, percorso assoluto dopo il token) → ERROR 1 «File not found»,
  con l'evento del pezzo 1 solo per un token malformato.
- **Nomi sconosciuti** (i `.boot` di Yealink, `-phone.cfg` di Poly, `cfg.xml` di Grandstream e
  ogni nome per cui `parse_file_name` dà `None`) → ERROR 1, senza evento (come il 404 del pezzo
  1 per un nome non riconosciuto): il telefono prosegue con il nome successivo.
- **Modo**: `octet`; `netascii` si serve come `octet`, senza conversione. È **obbligatorio**:
  `tftp-hpa` chiede `netascii` di default e senza questa regola non scarica nulla (Task 1, §1).
  Ogni altro modo (`mail`) → ERROR 0 «Unsupported mode».
- **Opzioni** (RFC 2347): l'OACK si manda **solo se il RRQ ha opzioni riconosciute**, e contiene
  **solo quelle ricevute** (Task 1, §1):
  - `blksize` (RFC 2348): accettata fra 8 e 65464, risposta `min(richiesta, 1428)` **[scelta mia]**;
  - `tsize` (RFC 2349): il `tsize=0` della richiesta si riempie con la dimensione del file;
  - `timeout` (RFC 2349): accettata fra 1 e 10 secondi, altrimenti tolta dall'OACK;
  - ogni altra opzione (`windowsize` compresa) si ignora e non compare nell'OACK.
  Senza opzioni (tftp-hpa) il server manda subito il DATA 1 da 512 byte. Comportamenti misurati:
  busybox manda solo `tsize` (più `blksize` con `-b`), curl sempre `tsize`, `blksize` e
  `timeout`; tutti rispondono all'OACK con ACK 0.
- **Decisione**: `decide` comune (§7.2) con `Channel::Tftp`, `trusted = true`, `user_agent`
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

- Blocchi della dimensione negoziata (512 senza opzione); l'ultimo è più corto, **vuoto** se il
  file è un multiplo esatto o vuoto (confermato con i quattro client).
- Ritrasmissione dopo il `timeout` negoziato (predefinito 2 secondi), al massimo 5 volte, poi
  abbandono silenzioso. Un ACK duplicato non provoca ritrasmissioni (niente «Sorcerer's
  Apprentice»). Un pacchetto da un TID diverso riceve ERROR 5 «Unknown transfer ID» e non tocca
  il trasferimento.
- Numero di blocco a 16 bit con **rollover a 0** dopo 65535 (confermato con tftp-hpa, busybox,
  curl e python3 su 33,6 MB a 512 byte).
- Durata massima di un trasferimento 30 minuti; file con MAC e file comuni al massimo 1 MiB in
  memoria, firmware in streaming dal disco.
- I file si generano una volta alla richiesta: un cambio dell'interno durante il trasferimento
  vale al trasferimento successivo.

### 8.5 Porta 69 e host con più indirizzi

- Il servizio non apre mai la 69. La documentazione spiega il reindirizzamento con una tabella
  nftables propria (`table inet ygg_tftp`, catena `prerouting` di tipo `nat` con priority
  `dstnat`, regola `udp dport 69 redirect to :6969`) e con iptables (`-t nat -A PREROUTING -p udp
  --dport 69 -j REDIRECT --to-ports 6969`). Il server risponde dalla sua porta effimera e i
  client la accettano: `nf_conntrack_tftp` non serve (verificato nel Task 1). La regola la scrive
  l'amministratore dell'host; il servizio non ha la capability per farlo. Il pannello mostra la
  stessa guida.
- Su un host con più indirizzi la risposta esce dall'indirizzo scelto dal routing: se è diverso
  da quello a cui il telefono ha scritto, il telefono la scarta. Limite dichiarato nella
  documentazione **[ASSUNZIONE]**: la correzione (`IP_PKTINFO`) va nel backlog.

## 9. Modello dati

### 9.1 `platform_config`, documento nuovo `_id: "tftp"` (DB di controllo)

| Campo | Tipo | Regole |
|---|---|---|
| `enabled` | bool | assente = spento |
| `port` | intero | predefinito 6969; da 1024 a 65535, diverso da 5060 e 5061 **[scelta mia]** |
| `updated_at`, `updated_by` | data, stringa | ultimo salvataggio |

### 9.2 Telefoni (DB del tenant)

- `FetchScheme` guadagna `Tftp` (`"tftp"`): `last_fetch.scheme` di uno scaricamento TFTP.
- `RefusedReason` guadagna `SecureConfigOverTftp` (`"secure_config_over_tftp"`). L'avviso del
  telefono `cifrato_rifiutato_in_chiaro` del pezzo 4 vale anche con questo motivo.

### 9.3 Migrazioni e backup

- **Tenant, migrazione 17** **[scelta mia]**: `up` non cambia documenti (i valori nuovi arrivano
  solo con gli scaricamenti); `down` riscrive `last_fetch.scheme: "tftp"` in `"http"` e
  `last_refused.reason: "secure_config_over_tftp"` in `"secure_config_over_http"`, così un
  binario precedente legge ancora i telefoni. Nessun indice.
- **Controllo**: nessuna migrazione (documento assente = spento).
- **Backup**: nessuna collezione nuova; il documento `tftp` di `platform_config` entra nel backup
  con il resto. Il test `every_collection_is_classified_exactly_once` resta verde senza modifiche.
- **Stato in memoria** (mai nel DB): stato del listener, contatori, trasferimenti in corso.

## 10. Sicurezza

- **Solo reti fidate**, sempre: nessuna opzione per allargarle. L'accesso per servizio del pezzo
  7 non cambia (nessun `Service` nuovo): il TFTP è «solo fidate» per costruzione **[scelta mia]**.
- **Token in chiaro nella LAN**: il percorso TFTP porta il token del tenant in chiaro sulla rete
  fidata, come l'opzione 66 del DHCP. Il MAC registrato resta necessario per un file con
  password, e il pannello lo dice accanto all'interruttore; chi teme la LAN lascia spento il TFTP
  e usa l'HTTPS **[scelta mia]**.
- **Rilevamento**: dalle reti fidate gli ERROR 1 per token sconosciuto o MAC sconosciuti
  producono gli eventi `prov_scan` del pezzo 1 con l'esito «ignorato perché fidato» (stessa
  funzione di rifiuto). Il limitatore da 60/minuto del pezzo 1 non tocca il TFTP: gli IP fidati
  ne sono esenti.
- **Segreti**: nei log il percorso TFTP è `***/<file>` (stessa `masked_path`); nessuna password
  SIP in log, eventi o audit; test dedicati con il log catturato.
- **Nessun privilegio**: 6969 non è una porta privilegiata e il bind è quello semplice di tokio
  (Task 1, §3.3). Unità systemd, script OpenRC e `install.sh` invariati; la documentazione dice
  di aprire nel firewall dell'host la porta TFTP solo verso la LAN.
- **Risorse**: tetti dei trasferimenti (64, 4 per IP) e della durata; un datagramma non fidato
  non alloca stato.

## 11. Guida DHCP

Funzione pura `dhcp_guide(https_url: &str, tftp: Option<&TftpTarget>) -> Vec<DhcpHint>` nel
dominio, usata da REST, web e TUI. `DhcpHint { option, vendors, value, note, assumption }`, dove
`assumption` segna i valori che la documentazione non conferma. Valori (Task 1, §3.2):

| Opzione | Produttori | Valore | `assumption` |
|---|---|---|---|
| 66 | Snom | URL HTTPS del tenant (`https://…/_prov/<token>/`) | no |
| 66 | Yealink, Poly, Fanvil | URL HTTPS del tenant | sì |
| 66 (con TFTP acceso) | Yealink, Snom, Poly, Fanvil | `tftp://host:porta/<token>/` | sì |
| 66 (con TFTP acceso) | Grandstream | `host/<token>` (senza schema = TFTP), con la 69 reindirizzata | sì (che la 66 accetti un percorso) |
| 160 | Poly (e Grandstream in alternativa) | URL HTTPS del tenant | no per Poly, sì per Grandstream |
| 43 | — | solo un esempio della forma TLV (`codice(1) lunghezza(1) valore`), mai costruito per un produttore | sì |

- Note della guida: per Snom una 66 dentro la 43 vince sulla 66 diretta; per Poly la 160 vince
  sulla 66; il token nell'opzione è visibile a tutta la LAN; i valori segnati vanno confermati
  sul telefono.
- `host` = `sip_host` effettivo del tenant; `porta` = porta TFTP della piattaforma.
- `packaging/README.md` riporta esempi per ISC dhcpd, Kea, dnsmasq e MikroTik.

## 12. REST

### 12.1 Piattaforma

Sessione di piattaforma (`authenticate_platform_admin`) e `require_client_addr`, come
`/platform/provisioning`.

| Metodo e percorso | Note |
|---|---|
| `GET /platform/tftp` | `{enabled, port, status: {listening, error, since, transfers, refused_untrusted}}` |
| `PUT /platform/tftp` | `{enabled, port?}`; 200, 422 (porta fuori intervallo, 5060 o 5061) |

### 12.2 Tenant

`GET /{slug}/provisioning` (`Phones: Lettura`) guadagna **[scelta mia]**:
- `tftp_url`: `tftp://<sip_host effettivo>:<porta>/<token>/`, con il token mascherato senza
  `Phones: Scrittura` (come `url`), `null` con il TFTP spento;
- `dhcp`: la guida (§11), con gli stessi URL (mascherati senza `Scrittura`).

Nessuna rotta nuova per il tenant, nessuna scrittura: il TFTP è della piattaforma.

## 13. ACL

Nessun modulo nuovo e seed invariato (versione 7) **[scelta mia]**: l'impostazione è della sola
piattaforma; i campi nuovi del tenant stanno nella vista del provisioning, sotto `Phones`.

## 14. Web (solo componenti rust-ui, a tutta larghezza)

- **Piattaforma, pagina «Provisioning»** (`/platform/admin/provisioning`): scheda nuova «TFTP»
  accanto alle impostazioni di oggi (Tabs) **[scelta mia]**: Card con Switch, Input della porta,
  Badge dello stato («In ascolto», «Spento», «Errore»), Alert con l'errore del bind, contatori,
  Alert con la guida al reindirizzamento della 69, nota sul token in chiaro nella LAN e sul
  limite degli host con più indirizzi; Button «Salva»; toast Sonner.
- **Tenant, pagina «Telefoni», scheda «Impostazioni»**: Card «Rete locale» con l'URL TFTP (o la
  nota «Il TFTP è spento dalla piattaforma») e la guida DHCP in una Table con Badge
  «Da verificare» sulle righe con `assumption` e Button «Copia».
- Testi in `crates/yggdrasil-ui/src/phones.rs` (sezioni «TFTP» e «Guida DHCP»); ogni messaggio
  che arriva al browser in `MANAGE_MESSAGES`.
- Screenshot chiaro e scuro, a 1440 e a 390.

## 15. TUI

- Vista di piattaforma «Provisioning»: sezione TFTP (stato, accensione, porta).
- Vista del provisioning del tenant: URL TFTP e guida DHCP.
- Operazioni nuove del canale, solo con la sessione di piattaforma: `tftp_get`, `tftp_set`; i
  campi nuovi del tenant passano dall'operazione esistente del provisioning del tenant. Stessi
  servizi, codici e messaggi della REST.

## 16. Audit

- Piattaforma: `tftp.settings.set` (oggetto `acceso, porta 6969` o `spento`), mai token né URL.
- Tenant: nessuna azione nuova. Gli scaricamenti TFTP non vanno nell'audit (`last_fetch` e
  `last_refused` bastano) **[scelta mia]**.

## 17. `check-security`: controllo 17 «TFTP»

- `ok` con il TFTP spento, oppure acceso e in ordine.
- **Errore**: TFTP acceso con il listener in errore (bind fallito).
- **Avviso**:
  - TFTP acceso senza reti fidate (risponde solo al loopback);
  - TFTP acceso mentre telefoni di un tenant hanno linee cifrate (riceveranno ERROR 2 se lo
    usano), con i conteggi per tenant.

## 18. Esecuzione: prerequisito

Il piano si esegue con il pezzo 4 già unito in `develop`: il branch `feat/phase3-tftp-pnp` si
riallinea (rebase su `develop` aggiornato) prima del Task 2. Il pezzo usa del pezzo 4 solo
`needs_secure_channel()`, `RefusedReason`, `Encryption` e `tls_available`.

## 19. Documenti

- `README.md` e `packaging/README.md`: «TFTP e guida DHCP» (accensione, porta 6969 e
  reindirizzamento della 69 con nftables e iptables, firewall dell'host verso la LAN, solo reti
  fidate, token in chiaro nella LAN, nessuna configurazione cifrata in TFTP, host con più
  indirizzi, guida DHCP con esempi, Plug-and-Play rinviato e perché).
- `docs/roadmap.md` (PnP nel backlog della Fase 11 con la strada del §1),
  `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

## 20. Prova end-to-end: sezione 16s

Nuova sezione `16s` in `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, dopo la 16r e prima della «16p (seguito)», dentro la configurazione
`direct_tls` della 16o (CA, certificato per `PBX_IP`, `prov-ca`, `prov-get`). Interni nuovi 188
(`nessuna`) e 189 (`obbligatoria`), telefoni nuovi Yealink T54W (188), Snom D785 (189) e Poly
VVX450 (188), con MAC propri; il piano verifica che numeri e MAC siano liberi rispetto a
16o-16r **[scelta mia]**. Client: `tftp-hpa` e `curl` nel container SIPp (Debian 12), il `tftp`
di busybox da `busybox-extras` su Alpine, uno script python3 per opzioni, WRQ e TID sbagliati;
la rete del container SIPp è fidata come nella 16o, quella di `SIPP_ALT_IP` no. Il container del
sistema in prova riceve `NET_ADMIN` solo per la regola nftables del caso 12: il servizio
`yggdrasil` resta senza capability.

**Casi.**
1. **Spento di default.** Nessun socket su 6969 (`ss -lun`); un RRQ va in timeout; controllo 17
   `ok`.
2. **Accensione.** `PUT /platform/tftp {"enabled": true}`: 200, audit `tftp.settings.set`, `ss`
   mostra 6969 del processo `yggdrasil`; `CapEff` del processo a zero; unità e script invariati;
   `pjsip.conf` invariato.
3. **File del telefono.** `tftp-hpa` (modo `netascii`, nessuna opzione) da un IP fidato scarica
   `<token>/<mac>.cfg` del Yealink di 188: SHA-256 uguale al file scaricato in HTTPS;
   `last_fetch.scheme = "tftp"`; le credenziali registrano 188 su UDP.
4. **Client e opzioni.** Lo stesso file con `curl tftp://` (`--tftp-blksize 1428`), con busybox
   (`-b 1428` e senza) e con lo script python3 (`blksize` 1428 e 65464, `tsize=0`, `timeout`,
   un'opzione sconosciuta): stessi byte; OACK con 1428, `tsize` riempito e solo le opzioni
   ricevute; `/<token>/<file>` uguale a `<token>/<file>`.
5. **File comune e Poly.** `y0000000000xx.cfg` e i due file del Poly via TFTP uguali all'HTTPS.
6. **Non fidato.** Da `SIPP_ALT_IP`: RRQ con il token giusto senza alcuna risposta (timeout),
   `refused_untrusted` cresce, nessun evento, nessun file.
7. **Token e nomi.** Da un IP fidato: token sconosciuto → ERROR 1 ed evento `prov_scan`
   «ignorato perché fidato»; `../etc/passwd`, `/etc/passwd`, `<token>/../x` → ERROR 1;
   `<token>/<mac>.boot` → ERROR 1 senza evento; MAC sconosciuto con il token giusto → ERROR 1 e
   il MAC fra gli «Sconosciuti»; `<token>/snom785/snom785-firmware.htm` dà lo stesso esito di
   `<token>/snom785-firmware.htm`.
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
12. **Porta e reindirizzamento.** `PUT` con `port` 6970: 6969 chiusa, 6970 risponde; `port` 69 e
    5060 → 422; ritorno a 6969. Nel container del sistema la tabella `inet ygg_tftp` con
    `udp dport 69 redirect to :6969`: `tftp-hpa` e busybox sulla 69 scaricano lo stesso file;
    tabella tolta a fine caso.
13. **Permessi.** Un utente del tenant su `/platform/tftp` riceve 401 o 403; `Phones: Lettura`
    vede `tftp_url` e la guida con il token mascherato, `Scrittura` in chiaro.
14. **Pannello e TUI.** La scheda «TFTP» della pagina di piattaforma e la scheda «Impostazioni»
    del tenant (Card «Rete locale» con la guida DHCP) rispondono 200 con i testi attesi;
    `yggdrasil tui --raw` con `tftp_get` dà il JSON atteso.
15. **`check-security`.** Controllo 17 `ok`; con la 6970 occupata da un processo di prova e il
    TFTP spostato lì, errore; con un telefono cifrato e il TFTP acceso, avviso; ripristinato,
    `ok`.
16. **Backup.** Un backup manuale contiene `platform_config` `tftp`; nessuna collezione nuova.
17. **Segreti e spegnimento.** Nel log del servizio, negli eventi e nell'audit non compaiono il
    token né le password di 188 e 189 (il percorso TFTP appare come `***/<file>`); spento il TFTP,
    il socket si chiude; pulizia di interni, telefoni, firmware e TLS.

Limite dichiarato: nessun telefono fisico; i valori DHCP con `assumption` restano da confermare
su hardware.

## 21. Lasciato a chi costruisce

- La forma esatta dei tipi Rust, purché rispetti i nomi e i valori JSON delle §9, §11 e §12.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano, senza segreti e in `MANAGE_MESSAGES` quelli del web;
  i testi degli ERROR TFTP restano in inglese ASCII (li legge il firmware).

## 22. Scelte prese in autonomia

1. Ruling: server TFTP scritto nel binario, solo RRQ, senza crate esterni né dipendenze nuove —
   il protocollo in sola lettura è piccolo e deve chiamare la stessa decisione di `/_prov/` —
   costo: bug di protocollo nostri, coperti da test puri e da quattro client nella prova.
2. Ruling: `decide` diventa indipendente dal canale (`Channel::{Https, Http, Tftp}`) e si sposta
   in un modulo comune — un solo posto per token, reti, inventario e regola del canale sicuro —
   costo: un refactor della rotta pubblica, protetto dalle suite esistenti invariate.
3. Ruling: il TFTP risponde solo alla zona fidata e al loopback, gli host dei trunk esclusi — è
   la regola della scomposizione e un trunk non è un telefono — costo: un telefono in una rete
   non fidata deve usare l'HTTPS.
4. Ruling: a un IP non fidato nessuna risposta (nemmeno un ERROR), nessun evento — niente oracolo
   né amplificazione; senza risposta non c'è nulla da bloccare — costo: uno scanner non finisce
   nel rilevamento, solo in un contatore.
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
9. Ruling: `blksize` al massimo 1428, `windowsize` ignorata, OACK solo con le opzioni ricevute —
   1428 sta in un'MTU Ethernet senza frammenti e i client del Task 1 lo accettano — costo:
   trasferimenti di firmware più lenti che con finestre più larghe.
10. Ruling: la forma Snom `snom<tipo>/snom<tipo>-firmware.htm` si legge come
    `snom<tipo>-firmware.htm`, nessun'altra forma con segmenti in più — è l'unico nome con un `/`
    trovato dal Task 1 — costo: una regola speciale nel parser dei nomi.
11. Ruling: firmware serviti anche via TFTP, con lo stesso semaforo da 16 dell'HTTP — chi
    provisiona in TFTP aggiorna il firmware dallo stesso server — costo: trasferimenti lunghi
    occupano permessi anche per l'HTTPS.
12. Ruling: tetti di 64 trasferimenti, 4 per IP, 5 ritrasmissioni, 30 minuti — l'avvio di cento
    telefoni insieme passa a ondate senza esaurire la memoria — costo: oltre i 64 i telefoni
    riprovano.
13. Ruling: `last_fetch` scritto all'ACK dell'ultimo blocco — un trasferimento interrotto non è
    uno scaricamento — costo: un telefono che perde l'ultimo ACK non risulta aggiornato.
14. Ruling: nessuna risposta dall'indirizzo locale del datagramma (`IP_PKTINFO`) — servirebbero
    `socket2`/`libc` e il caso tipico ha un solo indirizzo nella LAN — costo: su un host con più
    indirizzi nella stessa LAN un telefono può scartare la risposta.
15. Ruling: token in chiaro nella LAN per il TFTP accettato e dichiarato — è la stessa
    esposizione dell'opzione 66 e il MAC resta necessario — costo: chi sniffa la LAN fidata
    conosce il token; la difesa resta inventario, rotazione e rilevamento.
16. Ruling: nessun `Service` nuovo nell'accesso per servizio — il TFTP è «solo fidate» per
    costruzione e un interruttore «tutti» sarebbe un errore da evitare — costo: nessuno.
17. Ruling: nessun modulo ACL nuovo; vista del tenant in sola lettura sotto `Phones` — il TFTP è
    infrastruttura della piattaforma — costo: un tenant non può accendere il TFTP da solo.
18. Ruling: scheda «TFTP» nella pagina di piattaforma «Provisioning» invece di una pagina nuova
    — stesso dominio e stesse impostazioni di base (`public_url`, `sip_host`) — costo: una
    pagina con più schede.
19. Ruling: guida DHCP come funzione pura condivisa da REST, web e TUI, con `assumption` per
    riga e la 43 solo come esempio TLV — un solo posto per i valori dei produttori e nessun
    valore inventato presentato come certo — costo: righe «Da verificare» nel pannello finché
    l'hardware non le conferma.
20. Ruling: controllo 17 con errore sul listener in errore e avvisi su reti fidate assenti e
    telefoni cifrati — un TFTP acceso che non ascolta è un guasto silenzioso — costo nullo.
21. Ruling: audit solo per il salvataggio della piattaforma (`tftp.settings.set`) — gli
    scaricamenti hanno già `last_fetch` — costo: nessun registro storico degli scaricamenti TFTP.
22. Ruling: prova 16s dentro la `direct_tls` della 16o con interni e telefoni propri (188, 189),
    con `NET_ADMIN` solo al container per la regola nftables — riusa CA, certificato e
    strumenti, e prova davvero la 69 — costo: la 16s dipende dalla 16o e dal TLS del pezzo 4, e
    il container di prova ha una capability che il servizio non ha.
23. Ruling: nessuna ADR nuova — il TFTP sta nelle ADR esistenti (binario unico, nessun
    container, servizio senza privilegi) — costo nullo dopo il rinvio del PnP.
