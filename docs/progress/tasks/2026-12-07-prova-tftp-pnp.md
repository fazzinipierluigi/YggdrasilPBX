# Prove preliminari del TFTP e del Plug-and-Play (Fase 3, pezzo 5, Task 1)

Stato: **chiusa con decisione dell'utente**: il Plug-and-Play SIP (multicast)
passa al backlog della Fase 11 per l'evidenza del §2; il pezzo 5 tiene solo il
TFTP integrato e la guida DHCP (opzioni 66/160/43). Nessuna modifica ad Asterisk.
Il §2 resta come motivo del rinvio e la prova è riproducibile con `run.sh`; non
si è provato altro del PnP (nessun fixture SUBSCRIBE/NOTIFY).

Ambiente: `packaging/test/sipp/spike-tftp-pnp/run.sh` (rete Docker interna
10.1.5.0/24; Asterisk 22.11.0 del tarball della release, utente `yggdrasil` uid
999; Debian 12 con `tftp-hpa` 5.2+20150808-1.4 e curl 7.88.1; Alpine 3.22 con
busybox 1.37.0 e `busybox-extras`). Uscita completa in `out/run.log` (ignorata da git).

## 1. Client TFTP (Step 1, completo)

Prototipo `tftpd.py` (registra ogni pacchetto, risponde da una porta effimera nuova).

| Client | Nome nel RRQ | Modo | Opzioni mandate | Note |
|---|---|---|---|---|
| `tftp-hpa` (`tftp HOST PORTA -c get tok/f1000 x`) | come scritto: `tok/f1000`; con `/tok/f1000` il `/` iniziale arriva | **netascii** (predefinito; `-m octet` per octet) | **nessuna** | nessuna opzione `blksize`: 512 byte |
| busybox `tftp -g -r tok/f1000` | come scritto | octet | `tsize=0`; con `-b 1400` anche `blksize=1400` | senza OACK ripiega: «falling back to blocksize 512», scarica lo stesso |
| curl 7.88.1 `tftp://h:p/tok/f1000` | senza `/` iniziale (il primo `/` dell'URL è tolto) | octet | `tsize=0`, `blksize=512`, `timeout=6` (sempre); `--tftp-blksize 1400` cambia il blksize | |
| `client.py` (python3) | come scritto | octet | `blksize`, `tsize=0` se chiesto | manda ACK 0 all'OACK |

- **OACK**: tutti rispondono con ACK 0 e proseguono (hpa non ne manda opzioni, quindi non ne riceve). Un server che ignora le opzioni e manda DATA 1 è accettato da busybox.
- **ERROR**: busybox: `tftp: server error: (1) File not found`, uscita 1; curl: uscita 68 (`CURLE_TFTP_NOTFOUND`) con un messaggio `getpeername() failed` poco chiaro; il file non si crea.
- **Blocco finale vuoto**: file da 512 byte (`f512`) → 2 blocchi, l'ultimo di 0 byte; file vuoto (`f0`) → un solo blocco vuoto. Tutti i client li gestiscono, scrivono 512 e 0 byte.
- **Rollover**: file da 33 600 000 byte a 512 (65 626 blocchi), il blocco 65 536 ha numero **0**: `tftp-hpa`, busybox, curl e python3 lo accettano e scrivono tutti i byte (la Ruling 10 della spec regge: rollover a 0).
- **Forma del nome (per `split_name`)**: arrivano `tok/file` e `/tok/file`; le due forme vanno accettate. `tftp-hpa` e curl non mandano mai `..`, ma il server lo rifiuta a prescindere.
- **Conseguenza per la spec §8**: `tftp-hpa` chiede `netascii` e nessuna opzione, quindi la Ruling 9 (`netascii` servito come `octet`) è **necessaria**, non opzionale: senza, `tftp-hpa` non scarica nulla.

### Reindirizzamento 69 → 6969 con nftables (§8.5)

Nel container di Asterisk con `--cap-add NET_ADMIN` (root):
`nft add table inet ygg_tftp; nft add chain inet ygg_tftp prerouting '{ type nat hook prerouting priority dstnat; }'; nft add rule inet ygg_tftp prerouting udp dport 69 redirect to :6969`.
Con la regola, `tftp-hpa`, busybox, curl e python3 da un altro container scaricano 3000 byte dalla porta **69**; il server risponde dalla porta effimera e il client **la accetta** (nessun `nf_conntrack_tftp` servito: la ASSUNZIONE della §8.5 è verificata). Senza `NET_ADMIN`, o da utente senza capability, `nft` fallisce con `Operation not permitted`: il reindirizzamento lo fa l'amministratore dell'host, come dice la spec; per la prova end-to-end il container deve avere `NET_ADMIN` (verificare le opzioni di `packaging/install-test.sh` nel Task 8). Si usa una tabella propria (`inet ygg_tftp`): la tabella `ip nat` di Docker è gestita da iptables-nft.

## 2. Porta 5060 condivisa e multicast (Step 2): BLOCCO

### 2.1 Bind accanto all'Asterisk reale

Asterisk: `UNCONN 0.0.0.0:5060 uid:999`. Processo di prova senza capability
(`setpriv --bounding-set=-all`, `CapEff=0000000000000000`; con `capsh --print`:
`Current: =`), bind su `224.0.1.75:5060`:

| uid | none | `SO_REUSEADDR` | `SO_REUSEPORT` | entrambi |
|---|---|---|---|---|
| 999 (come Asterisk) | EADDRINUSE | EADDRINUSE | EADDRINUSE | EADDRINUSE |
| 1500 (diverso) | EADDRINUSE | EADDRINUSE | EADDRINUSE | EADDRINUSE |
| 0 con capability di Docker | – | – | – | EADDRINUSE |

Anche `0.0.0.0:5060` e `10.1.5.10:5060` falliscono con tutte le opzioni. Il
socket di Asterisk non ha né `SO_REUSEADDR` né `SO_REUSEPORT`, e `res_pjsip`
non ha un'opzione per attivarli (opzioni del trasporto: `async_operations bind
ca_list_file ca_list_path cert_file cipher domain external_media_address
external_signaling_address external_signaling_port external_signaling_hostname
method local_net password priv_key_file protocol require_client_cert tcp_keepalive_*
type verify_client verify_server tos cos websocket_write_timeout allow_reload
allow_wildcard_certs symmetric_transport`). Quindi **la ASSUNZIONE della spec §9.1/§10 («`SO_REUSEADDR` e `SO_REUSEPORT` bastano accanto ad Asterisk») è FALSA** con Asterisk su `0.0.0.0:5060`.

### 2.2 La stessa matrice contro un finto Asterisk (container `dummy`, uid 999)

| Il finto Asterisk tiene | nostro uid 999: addr / port / both | nostro uid 1500: addr / port / both |
|---|---|---|
| `0.0.0.0:5060` nessuna opzione | no / no / no | no / no / no |
| `0.0.0.0:5060` `SO_REUSEADDR` | **sì** / no / **sì** | **sì** / no / **sì** |
| `0.0.0.0:5060` `SO_REUSEPORT` | no / sì / sì | no / no / no (serve lo stesso uid) |
| `0.0.0.0:5060` entrambi | sì / sì / sì | **sì** / no / **sì** |
| `10.1.5.20:5060` (indirizzo specifico) nessuna opzione | **sì** (tutte, anche senza opzioni) | **sì** (tutte) |

`IP_ADD_MEMBERSHIP` riesce sempre senza capability quando il bind riesce
(`CapEff=0`). Quindi: se Asterisk avesse `SO_REUSEADDR`, il nostro `SO_REUSEADDR`
(o entrambi) basterebbe senza capability e anche con un utente diverso; se Asterisk
fosse legato a un **indirizzo unicast specifico** per interfaccia, il bind su
`224.0.1.75:5060` riuscirebbe anche senza opzioni.

### 2.3 Consegna e risposta di Asterisk a un SUBSCRIBE `ua-profile`

`sub.py` (SUBSCRIBE scritto a mano, stile Yealink) dal container `dummy`:

- **unicast** a `10.1.5.10:5060`: Asterisk risponde **`401 Unauthorized`** in **1 ms**, con `WWW-Authenticate: Digest realm="asterisk"`; `security.log`: `SecurityEvent="InvalidAccountID" ... AccountID="MAC:001565aabbcc"` (Severity Error) e `SecurityEvent="ChallengeSent"` (Informational).
- **multicast** a `224.0.1.75`, nessun socket ha unito il gruppo: nessuna risposta, nessuna riga (Asterisk non lo vede).
- **multicast** dopo che un socket sull'host di Asterisk (altra porta, 6999) si è unito al gruppo: il bridge Docker inoltra il multicast fra container; Asterisk lo riceve sul suo socket 0.0.0.0:5060 (`IP_MULTICAST_ALL` predefinito a 1) e risponde **401 in 1 ms** con le stesse due righe di `security.log`. Il nostro 200 dovrebbe arrivare dopo un 401 finale già consegnato al telefono: **corsa persa** (da verificare sul telefono; non testabile qui senza il socket 5060).

Conseguenza: con Asterisk su `0.0.0.0:5060`, anche con un modo di unirsi al gruppo, ogni SUBSCRIBE PnP produce un 401 di Asterisk e due eventi `security.log` (`InvalidAccountID` conta per i rilevamenti di sicurezza del pezzo 1 se qualcuno li legge). Tutta questa parte dipende dalla decisione sul bind e non è stata proseguita (200/NOTIFY al client, REGISTER e chiamata in parallelo non provati).

## Decisione sul PnP

Strade valutate: (1) Asterisk legato a un indirizzo unicast per interfaccia
(cambia `asterisk_config`); (2) patch di Asterisk/pjproject per `SO_REUSEADDR`
(non esiste come opzione); (3) rinviare il PnP. **Scelta dell'utente: la 3**,
PnP nel backlog della Fase 11, bind di Asterisk invariato. Se in futuro si
riprende, la strada 1 è l'unica senza patch (bind multicast riuscito anche senza
opzioni e senza capability contro un indirizzo specifico, sezione 2.2).

## 3. Produttori: nomi TFTP, DHCP e Rust (Step 3 ridotto)

### 3.1 Nomi chiesti al primo avvio contro `parse_file_name`

I nomi sono quelli già confermati dalla prova del pezzo 1
(`docs/progress/tasks/2026-12-04-prova-provisioning.md`, fonti Yealink, Snom e
altri); via TFTP il telefono chiede gli stessi file, con il percorso dell'URL
(opzione 66 `tftp://…/<token>/`, vedi 3.2) come prefisso. Confronto con
`crates/yggdrasil-telephony/src/provisioning/catalog.rs::parse_file_name`:

| Produttore | Nomi chiesti (fonte) | `parse_file_name` |
|---|---|---|
| Yealink | `<mac>.boot`, `y000000000000.boot` (404 normali), poi comune `y0000000000xx.cfg` e `<mac>.cfg`, MAC minuscolo (Admin Guide VP59/T58A su manualslib, pagine 21, 37, 55) | `y…cfg` comune e `<mac>.cfg` sì; i `.boot` → `None` (404 normale, non è una scansione da bloccare) |
| Snom | senza opzione 67: `snom<tipo>.htm`, `snom<tipo>-<MAC>.htm`, **`snom<tipo>/snom<tipo>-firmware.htm`**, `snom<tipo>-firmware.htm` (Service Hub «DHCP options») | comune e MAC (maiuscolo accettato), stato firmware sì; la terza forma ha **un `/` in più**: il percorso TFTP è `<token>/snom715/…`, quindi `split_name` del Task 3 deve gestirla (4 segmenti), altrimenti è un 404 innocuo (il telefono continua con la quarta) |
| Poly | `000000000000.cfg` (comune), `<mac>.cfg`, `<mac>-yggdrasil.cfg` (nostro file di rimando) ; `<mac>-phone.cfg` e altri → 404 | come sopra, `-phone.cfg` → `None` |
| Fanvil | `<mac>.cfg` o nome comune (manuale I10 su manualslib: «$mac.cfg», CFG/TXT/XML, FTP/TFTP/HTTP/HTTPS) | `<mac>.cfg` sì |
| Grandstream | `cfg<mac>.xml`, MAC minuscolo (GS Provisioning Guide, «cfgMAC.xml … via FTP, FTPS, TFTP, or HTTP/HTTPS») | sì; `cfg.xml` → `None` |

Documentazione muta sul percorso: **[ASSUNZIONE]** che un telefono con
`tftp://host:porta/<token>/` anteponga `<token>/` ai nomi (come con l'HTTP); i
telefoni senza porta nell'URL (sotto) usano solo la 69 (reindirizzamento).

### 3.2 DHCP 66, 160 e 43 per produttore

| Produttore | Opzione 66 | 160 | 43 | Fonte |
|---|---|---|---|---|
| Yealink | usata (con `static.auto_provision.dhcp_option.enable`/«DHCP Active» acceso); valore: **[ASSUNZIONE]** URL completo (`https://…`, `tftp://…`); la guida dice solo «TFTP server» | non documentata | letta con l'opzione 60 (stringhe di vendor); formato per il server di provisioning non documentato **[ASSUNZIONE]** non usare | manualslib T46G p.46 |
| Snom | «`<protocol>://<IP o dominio>`», protocollo facoltativo (senza: prova tftp, http, https in sequenza); `tftp://host:porta/percorso`: porta e percorso **[ASSUNZIONE]**, solo gli esempi `http://10.0.0.2` e `https://…` | – | le opzioni 66/67/132/133 possono stare dentro la 43 e **hanno la precedenza** sulle dirette | Snom Service Hub, «DHCP options» |
| Poly | 66 come ripiego | **prima** la 160 (161 per Skype/Lync), poi la 66; stringa URL, con credenziali opzionali `https://utente:password@host` (video); lo schema `tftp://` **[ASSUNZIONE]** | 43 con opzione 60: non per il boot server | community Poly (FAQ «What basic network data…»), Bulletin 54041 |
| Fanvil | **opzione predefinita**: «Option 66 is the default»; nome comune o `$mac.cfg`; formato del valore **[ASSUNZIONE]** URL | scelta personalizzata 128–254 (non per numero fisso) | accettata (Option 43 / 66 / custom) | manuale I10 su manualslib |
| Grandstream | «the IP address or the hostname of a single provisioning server»; **senza `http://` si usa TFTP**: `tftp://` non è documentato, host nudo = TFTP | «Option 160 provides one or more configuration servers» | sotto-opzioni `codice/lunghezza/valore` in esadecimale (esempio: `01 13 <19 byte URL>` per l'ACS CWMP); i codici del provisioning non sono nel manuale | GS DHCP Options (Linux) |

Precedenza fra DHCP e PnP: Yealink prova «opzione personalizzata, 66, 43, poi
flash» (Auto Provision Manual 2.0.4); il PnP non è documentato nella stessa
tabella da altri produttori **[ASSUNZIONE]**: la guida dice di non mescolare e
non c'è più PnP nel pezzo. Per Snom la 43 vince sulle opzioni dirette.

**Conseguenza per `dhcp_guide` (Task 5)**: la 66 contiene l'URL **HTTPS** per
Snom (documentato), Yealink e Poly **[ASSUNZIONE]**; con il TFTP l'opzione 66 per
Grandstream può essere il solo host (TFTP implicito) e per gli altri
`tftp://host:porta/<token>/` con porta e percorso **[ASSUNZIONE]**; la 160 solo
Poly (e come alternativa Grandstream); la 43 non si costruisce per nessuno
(formato del provisioning non documentato tranne la regola generica TLV:
`codice(1) lunghezza(1) valore`, da mostrare solo come esempio **[ASSUNZIONE]**).
Da confermare su hardware.

### 3.3 Rust

- **`socket2` non serve** al TFTP: basta `tokio::net::UdpSocket::bind("0.0.0.0:6969")` per il listener e un `UdpSocket::bind("0.0.0.0:0")` per ogni trasferimento (TID effimero, provato da `tftpd.py` con i quattro client). Niente `SO_REUSEADDR`/`SO_REUSEPORT`, niente multicast, niente `getifaddrs`/`IP_MULTICAST_ALL`: né `socket2` né `libc` come dipendenze nuove (la verifica sul 0.6 è superflua).
- Con un host a più indirizzi la risposta esce dall'indirizzo scelto dal routing: se non coincide con quello a cui il client ha scritto, il client la scarta (TID). **[ASSUNZIONE]** accettabile per il pezzo; se serve, legare il socket del trasferimento all'indirizzo locale del datagramma (`IP_PKTINFO`, richiederebbe `socket2`/`libc`).

## Vincoli per i task successivi

1. **PnP tolto da spec e piano** (rinvio alla Fase 11): il Task 4 (PnP) è eliminato; i Task 2, 5, 6, 7 e 8 perdono ogni parte PnP: `PnpConfig`, `PnpMapping`, associazione rete → tenant (`pnp_tenant_for`, `mapping_problem`, 50 voci), audit `pnp`, REST `/platform/pnp`, schede e Data Grid «Plug-and-Play» (web e TUI), campi `pnp_networks`, controllo 17 sul PnP, casi PnP della prova 16s (caso 16 su 5060), dipendenze `socket2`/`libc`. La spec §6.3, §9 e le Ruling collegate vanno riscritte dal coordinatore.
2. **TFTP, `netascii` servito come `octet` è obbligatorio** (Task 3): `tftp-hpa` chiede `netascii` e non manda opzioni (blocchi da 512, nessun `tsize`).
3. **Opzioni**: rispondere con OACK solo per le opzioni ricevute; `tsize=0` dalla richiesta va riempito con la dimensione; busybox senza `-b` manda solo `tsize`, curl sempre `tsize`, `blksize` e `timeout`; un server senza OACK è tollerato da busybox.
4. **Nomi**: accettare `tok/file` e `/tok/file` (barra iniziale tollerata); Snom può chiedere `snom<tipo>/snom<tipo>-firmware.htm` (4 segmenti); `.boot` di Yealink e gli altri nomi ignoti → ERROR 1.
5. **Rollover a 0** confermato con tftp-hpa, busybox, curl e python3; blocco finale vuoto sui multipli di blksize confermato; curl su ERROR esce con 68.
6. **Prova (Task 8)**: il tftp di busybox su Alpine 3.22 sta in `busybox-extras` (`apk add busybox-extras`); il reindirizzamento 69 → 6969 richiede `NET_ADMIN` nel container e una tabella nftables propria (`inet ygg_tftp`, hook `prerouting`, priority `dstnat`, `udp dport 69 redirect to :6969`); il server risponde dalla porta effimera e il client la accetta (nessun `nf_conntrack_tftp`); senza capability `nft` fallisce.
7. **Nessuna capability** per il servizio TFTP: porta 6969 libera, bind semplice di tokio (nessuna opzione di socket speciale).
8. **DHCP (Task 5)**: valori e codifiche del §3.2 con le [ASSUNZIONE] segnate; la 43 non si genera; l'opzione 66 vince sul PnP non è più da dire (PnP assente).
