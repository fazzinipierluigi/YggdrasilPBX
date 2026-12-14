# WebRTC nella Web CTI (Fase 4, pezzo 12) — spec

Data: 2026-12-14. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 12 — WebRTC nella Web CTI», criterio d'uscita 6 («telefona dal browser con WebRTC»),
«Regole comuni a tutti i pezzi». Base diretta: spec del pezzo 11
(`…-web-cti-design.md`), in particolare §10.2 (apertura delle rotte interne), §10.5 (rilettura),
§16 (punto d'aggancio) e le note datate del §34. Altre fonti: spec del pezzo 3 (eventi, catalogo di
`extension.state`), del pezzo 4 (chiamate in Stasis, ADR-0005), del pezzo 5 (comandi, ADR-0006),
del pezzo 6 (presenza e non disturbare), della 8b (pagina `/api/v1/docs` con Scalar vendorizzato:
modello del vendoring), JOURNAL del 2026-12-14 «Fase 4, pezzo 11» (nota per il pezzo 12). Parte da
`develop` (HEAD `f646687`, merge del pezzo 11) dopo il commit di questa spec.

**Il pezzo si divide in due** (Ruling 1): **12a** «WebRTC lato centralino» (dispositivo WebRTC
dell'interno, configurazione di Asterisk, riconoscimento del dispositivo, proxy SIP su WebSocket
sicuro, prova f4n del segnale) e **12b** «Telefono nel browser» (libreria SIP vendorizzata, client
nel pannello, interfaccia, prova visiva). Due piani, due branch (`feat/phase4-webrtc-a`,
`feat/phase4-webrtc-b`), una sola spec. Seed delle ACL **invariato (14)**, nessun modulo RBAC
nuovo, nessuna migrazione, nessuna collezione nuova, nessuna ADR. Sezione di prova nuova **f4n**
(scritta da 12a, estesa da 12b).

Conteggio (§31): **0 rotte v1** nuove (1 campo nuovo nella risorsa degli interni), **1 rotta
interna** del pannello nuova (`GET /{tenant}/cti/sip`, WebSocket), 1 prefisso di file statici
(`/webphone/`), **0 pagine** nuove, **1 server function** nuova, 1 campo nuovo in
`extension.state`. Task: 7 per 12a, 5 per 12b.

*Nota del 2026-12-14 (12a chiuso, 12b da fare):* i cinque Dubbi della §Dubbi sono andati tutti bene
al Task 1 e nessun ripiego è stato scritto (nome con il punto, contatto tolto alla chiusura, sfida
solo MD5, modulo `res_pjsip_transport_websocket`, `ClientScheme` sulla rotta; dettagli in
`docs/progress/tasks/2026-12-14-prova-webrtc.md`). Scostamenti dalla spec, tutti nel JOURNAL del
2026-12-14 «Fase 4, pezzo 12a»: password da `generate_web_password` (§8.1); il proxy impone che
l'utente del `Contact` del `REGISTER` sia `{slug}-{n}.web` (Ruling T5-a, §11.6: il client di 12b deve
registrare quel `Contact`, per JsSIP con `contact_uri`); presa in carico serializzata per utente
(§11.7); `credentials_changed` anche alla cancellazione dell'interno. **Per 12b:** il proxy lascia
passare solo `REGISTER`, `INVITE`, `ACK`, `BYE` e `CANCEL`, quindi JsSIP va configurato con i DTMF
in RFC 2833 (di default manda `INFO`) e con i session timer spenti (altrimenti manda `UPDATE`); e
l'avviso `credentials_changed` parte prima della rigenerazione, per cui un `REGISTER` subito dopo
un'accensione o un cambio di titolare può dare 401/403: il client deve ritentare.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§35) nel formato
`N. Ruling: <scelta> — <perché> — <costo se sbagliata>`.

## 1. Perché

Il pezzo 11 ha dato a chi sta alla scrivania una pagina che comanda il suo telefono fisico. Chi
lavora da casa, da un portatile in sala riunioni o non ha ancora il telefono sul tavolo resta
fuori: la Web CTI fa squillare un apparecchio che non c'è. Il criterio d'uscita 6 della Fase 4
chiede che l'utente **telefoni dal browser**: risponda, chiami, parli e riagganci dalla stessa
pagina, con la sessione del pannello, senza installare nulla e senza che il centralino esponga
porte nuove.

Successo: Mario, interno 166, ha `WebCti: Scrittura`; l'amministratore accende «Telefono nel
browser» sul suo interno. Mario apre «Il mio telefono», preme «Attiva il telefono nel browser», il
browser chiede il microfono, la scheda dice «Pronto». Anna chiama il 166: squillano insieme il
telefono sulla scrivania e il browser; Mario risponde dal browser, il telefono smette di squillare,
la chiamata compare in «Chiamate in corso» con attesa e trasferimento che funzionano come col
telefono. Mario cambia pagina del pannello e la chiamata continua. Compone un numero esterno dalla
rubrica e la chiamata parte dal browser con il suo CallerID, le sue rotte e le sue regole di
registrazione; lo storico la mostra come chiamata del 166. In nessun momento il browser riceve una
password SIP.

## 2. Obiettivi

### 2.1 Pezzo 12a — WebRTC lato centralino

1. **Dispositivo WebRTC dell'interno** (§8): campo nuovo `webrtc` dell'interno, acceso
   dall'amministratore (v1, pannello, TUI), con una credenziale propria che non esce mai dal server.
2. **Configurazione di Asterisk** (§9): trasporto WebSocket in loopback, endpoint `{slug}-{n}.web`
   con DTLS-SRTP e ICE, che squilla e chiama come il telefono dell'interno.
3. **Riconoscimento** (§10): ogni punto che ricava l'interno da un endpoint o da un canale capisce
   `.web`: chiamate in Stasis, eventi, stato degli interni, registro chiamate, chiamate attive.
4. **Proxy SIP su WebSocket sicuro** (§11): rotta interna `GET /{tenant}/cti/sip` sull'HTTPS di
   `yggdrasil` (stessa origine, stesso certificato), con la sessione, i controlli del §10.2 del
   pezzo 11, regole sui messaggi SIP e **firma del digest al posto del browser** (§12).
5. **Stato dei dispositivi** negli eventi (§13.9): `extension.state.devices`.
6. **Prova end-to-end f4n** (§25) del segnale, senza browser.

### 2.2 Pezzo 12b — Telefono nel browser

1. **Libreria SIP** (§14): JsSIP vendorizzata (MIT), servita dalla stessa origine, con uno strato
   JS nostro e i binding dal WASM.
2. **Telefono nel browser** (§15): attivazione, microfono, suoneria, risposta, chiamata, muto,
   tastiera, riconnessione, una sola finestra attiva per utente, vita oltre il cambio di pagina.
3. **Interfaccia** (§16): `Card` «Telefono nel browser» in «Il mio telefono», «Rispondi» sulle righe
   che squillano, barra del telefono nelle altre pagine; solo componenti rust-ui.
4. **Integrazione con la Web CTI** (§15.6): con il telefono nel browser attivo, «Chiama» parte dal
   browser; attesa e trasferimento restano i comandi del pezzo 5.
5. Casi f4n in più e **piano di prova visiva** (§26).

## 3. Non obiettivi (questo pezzo)

- **Video**, condivisione dello schermo, chat SIP (`MESSAGE`), presenza SIP (`SUBSCRIBE`/`PUBLISH`).
- **TURN** e STUN configurabili: il pezzo copre browser e centralino che si raggiungono
  direttamente (LAN, VPN, centralino con indirizzo pubblico); centralino dietro NAT con browser
  remoti: backlog della Fase 11 (Ruling 13).
- **Opus** e G.722 verso il browser: solo G.711 (Ruling 12).
- **Trasferimento e attesa SIP dal browser** (`REFER`, re-INVITE `sendonly`): si fanno con i
  comandi del pezzo 5 dalla Web CTI (Ruling 9).
- **Avviso di chiamata** nel browser (seconda chiamata mentre è in conversazione): una chiamata per
  volta (Ruling 10).
- **Paging e citofono** verso il browser: il browser non risponde da solo (Ruling 16).
- **Postazioni condivise** con il telefono nel browser (Ruling 6).
- **Notifiche del sistema operativo** (Notification API), scelta dell'altoparlante (`setSinkId`),
  misuratore del livello del microfono: backlog.
- **App mobili**, softphone fuori dal pannello, provisioning di softphone di terzi.
- **Distinzione del dispositivo nello storico** (risposto dal browser o dal telefono): backlog
  (Ruling 18).
- **TUI** per il telefono nel browser: nessuna (Ruling 22); la TUI imposta solo il campo
  dell'interno.

## 4. Anti-obiettivi

- Una **password SIP nel browser**: nella memoria della pagina, in `localStorage`, in una risposta di
  server function, in un frame del WebSocket.
- Un browser che si registra, chiama o riceve **come un altro interno** o un altro tenant, con
  qualunque messaggio SIP scritto a mano.
- Un endpoint WebRTC raggiungibile **dalla rete** senza passare dal proxy (UDP/TCP 5060, porta di
  ARI).
- Un **interno sconosciuto** negli eventi, nello storico o nel registro delle chiamate perché il
  canale si chiama `….web-…`; un ricaricamento della configurazione chiesto a ogni registrazione del
  browser.
- Una regola del telefono fisico (non disturbare, classe di servizio, CallerID in uscita,
  registrazioni, casella vocale, ring group, code, follow-me) che il browser **aggira**.
- Un controllo nativo (`<audio controls>`, `<select>`, `<input type=range>`) o markup a mano al posto
  di un componente rust-ui; un file da una CDN o da un host esterno.
- Una connessione SIP che resta aperta dopo il logout, la perdita del permesso, lo spegnimento del
  telefono nel browser o il cambio del legame utente-interno.
- Un messaggio d'errore con il testo di JsSIP, di Asterisk, del browser o di una libreria: solo i
  testi chiusi di §20.

## 5. Stato attuale

Verificato nel codice il 2026-12-14 (HEAD `f646687`):

- **Asterisk** (`asterisk-build/`): 22.11.0 con PJSIP incluso (`--with-pjproject-bundled`);
  `REQUIRED_MODULES` di `container-build.sh` comprende `res_http_websocket`, `res_srtp`,
  `res_rtp_asterisk`, `res_pjsip_sdp_rtp`, ma **non** `res_pjsip_transport_websocket`, che però è
  nel tarball di `asterisk-build/dist/` (costruito da menuselect con le dipendenze soddisfatte) e si
  carica con `autoload = yes`. Nel tarball anche `res_format_attr_opus` (solo attributi: nessun
  `codec_opus`, che è un binario non libero). OpenSSL e libsrtp2 (con i plugin NSS) sono nella
  chiusura delle librerie.
- **Supervisore** (`asterisk_config.rs`): `http.conf` con `enabled = yes`, `bindaddr = 127.0.0.1`,
  `bindport = <ari_port>` (lo stesso server HTTP di ARI, quindi anche del percorso `/ws` del
  trasporto WebSocket di PJSIP); nessun `rtp.conf` (valori predefiniti di Asterisk: porte RTP
  5000-31000, ICE attivo); AMI spento.
- **PJSIP** (`yggdrasil_telephony::config_gen`): `pjsip_header` con `endpoint_identifier_order =
  line,username,ip` e i trasporti `transport-udp` e `transport-tcp` (5060), `transport-tls` se il
  SIP cifrato è acceso; `pjsip_extension` scrive endpoint, auth e aor `{slug}-{n}` (`sip_username` =
  `{slug}-{n}`, `identify_by = username`, `allow = alaw,ulaw`, `direct_media = no`,
  `rtp_timeout = 120`, NAT, `callerid`, `set_var` di `YGG_OUT_CID` e delle registrazioni,
  `mailboxes`, cifratura `EndpointSecurity`, ACL delle «Reti ammesse»); `max_contacts` dal piano
  (`max_devices`, 1 per le postazioni). I numeri degli interni sono identificatori
  (`[A-Za-z0-9_]{1,64}`), mai con `-`; i canali `PJSIP/{slug}-{id}-{8 cifre esadecimali}`.
- **Composizione verso un interno**: `extension_exten` (`PJSIP/{slug}-{n}`, più contatti con
  `contacts_steps`, postazione con `desk_steps`, cellulare con `&Local/…`), `unrecorded_phone_steps`
  (membri dei ring group e operatori delle code, con `extra`), destinazione `Extension` delle rotte
  (`dial_step(… "PJSIP/{slug}-{n}" …)`), hint `exten => {n},hint,PJSIP/{slug}-{n}[&Custom:…]` e
  hint di `sys_agent`. Ogni `Dial` passa da `dial_subroutine` (Stasis del pezzo 4): il server crea
  la gamba `Local/{uniqueid}@…-sys_dleg/n`, che esegue il `Dial` con le stesse destinazioni; il
  server non interpreta le destinazioni.
- **Identità di chi chiama nel dialplan**: `YGG_CALLER` (impostata da `caller_profile` per
  cellulare e postazione) vince su `CHANNEL(endpoint)` nelle regole delle rotte in uscita
  (`YGG_FROM`), nei codici di servizio (`caller_steps`) e nei controlli (`caller_identity`).
- **Riconoscimento lato server** di endpoint e canali, tutti con `rsplit_once('-')`:
  `yggdrasil_ari::calls::{tenant_of, endpoint_identifier, endpoint_of}`,
  `events/extensions.rs` (`extension_of`, `set_endpoints`, `endpoint_changed` che chiede un
  ricaricamento per un interno sconosciuto, `set_calls`), `events/calls.rs::endpoint_of`,
  `calls/runner.rs::pjsip_party` (solo numeri di sole cifre), `cdr/collector.rs`
  (`endpoint_of`, `identifier`), `ui_calls.rs::known_endpoints`.
- **Stato degli interni** (`events/model.rs::ExtensionStateData`): `registered` («l'endpoint è
  `online`»), `status`, `ringing`, `dnd`, `desk`.
- **Rotte interne della Web CTI** (`cti_routes.rs`): `authorize` fa i punti 1-5 del §10.2 del pezzo
  11 (404, 401, 403, 401, 403), poi `try_connect_limited` (al più 5 per utente, 429); rilettura ogni
  30 s e su `credential_notices`; chiusure 4401, 4403, 1008. `cross_site_headers` in `ui_auth`.
- **Modalità del server** (`config.rs::Mode`): `direct_http`, `direct_tls` (HTTPS di `yggdrasil`
  con il suo certificato), `behind_proxy` (`X-Forwarded-For`/`-Proto` dai `trusted_proxies`). La
  prova d'installazione gira in `direct_http` su 127.0.0.1.
- **Firewall HTTP** (`security/firewall.rs::service_of`): i prefissi statici `/pkg/`, `/fonts/`,
  `/app_components/`, `/brand/` sono sempre raggiungibili; il loopback è sempre fidato
  (`security::verdict`), quindi mai bloccato.
- **Pannello**: «Il mio telefono» (`pages/cti.rs`) fatta di sezioni-componente (`MyExtensionCard`,
  `PresenceCard`, `CallsCard`, …), client WebSocket con `web_sys::WebSocket` (feature già attive:
  `WebSocket`, `MessageEvent`, `CloseEvent`, `HtmlAudioElement`, `HtmlMediaElement`, `Storage`);
  nessuna CSP né `Permissions-Policy` sulle pagine del pannello (solo la pagina della
  documentazione ha una CSP). Nota del pezzo 11: gli script di `Dialog`, `AlertDialog`, `Select` e
  `DropdownMenu` non partono se il componente nasce nel client.
- **Vendoring di JS**: precedente di Scalar (8b) con `packaging/dev/vendor-scalar.sh` (tarball di
  npm con SHA-256 fissato, estrazione dei soli file in elenco, controllo della licenza, `VERSION`,
  `SHA256SUMS`); file statici vendorizzati del pannello in `crates/yggdrasil-ui/assets/` (font) e
  `style/vendor/`, elencati in `packaging/ui/versions.env`.
- **Librerie nel lock**: `tokio-tungstenite` 0.29 (client WebSocket, già usato per ARI), `md-5`
  0.11 (transitiva), `sha2`.
- **End-to-end**: ultima sezione `f4m` (`[f4m]=16c` in `e2e_select`), da lanciare con la f4a
  (`E2E_SECTIONS=f4a,f4m`); client WebSocket a sola libreria standard (`/root/f4c-ws.py`);
  telefoni `vmphone.py` nel container SIPp.

## 6. Divisione del pezzo

| Pezzo | Contenuto | Prova | Branch |
|---|---|---|---|
| **12a** | §8-§13, §17.1, §19, §21 lato server, f4n casi 1-14 | tutto in container, senza browser | `feat/phase4-webrtc-a` |
| **12b** | §14-§16, §17.2, f4n casi 15-17, §26 | asset e server function in container; audio e interfaccia solo con la prova visiva | `feat/phase4-webrtc-b` |

12b parte da `develop` dopo il merge di 12a. Fra i due merge `develop` ha il dispositivo WebRTC e il
proxy senza client: l'amministratore può accendere il campo, ma nessuna pagina lo usa (detto nel
README di 12a). Motivo e costo: Ruling 1.

## 7. Architettura

```text
browser (pannello, WASM + JsSIP)                       yggdrasil                         Asterisk 22.11
  │  wss://pbx/{t}/cti/sip   (sottoprotocollo "sip") ┌─────────────────────┐  ws://127.0.0.1:<ari_port>/ws
  ├──────────────────────────────────────────────────▶ proxy SIP (§11)     ├──────────────▶ res_pjsip_transport_websocket
  │  cookie di sessione, Origin                       │ - controlli §11.2  │                endpoint {slug}-{n}.web
  │                                                   │ - regole SIP §11.5 │                (webrtc = yes, ACL loopback)
  │                                                   │ - firma digest §12 │
  │                                                   └─────────────────────┘
  │  media: DTLS-SRTP + ICE (UDP, porte RTP di Asterisk) ─────────────────────────────────▶ res_rtp_asterisk
  │
  └─ server function e WebSocket degli avvisi del pezzo 11 (invariati)
```

- Il **segnale** passa solo dall'HTTPS di `yggdrasil`: stessa origine e stesso certificato del
  pannello (o del proxy inverso in `behind_proxy`). Asterisk non apre porte nuove: il suo server
  HTTP resta su 127.0.0.1.
- I **media** vanno diretti fra browser e Asterisk (DTLS-SRTP su UDP), come l'RTP dei telefoni:
  `yggdrasil` non tocca l'audio.

## 8. Dispositivo WebRTC dell'interno

### 8.1 Modello

Campo nuovo dell'interno in `yggdrasil_telephony::extension::Extension`:

```text
webrtc: Option<WebRtcDevice>      // serde(default); assente = spento
WebRtcDevice { password: String } // 32 caratteri [A-Za-z0-9], generata dal server
```

- Presente = **acceso**. Nessuna migrazione: i documenti di oggi non hanno il campo (spento).
- `password` generata con lo stesso generatore di `sip_password` (`generate_sip_password`), mai
  scelta da chi chiama l'API; `Debug` la oscura come `sip_password`; mai nella v1, nel pannello,
  nella TUI, nei log, nell'audit, negli eventi, nelle server function. Nel backup come
  `sip_password` (stessa collezione, stesso trattamento cifrato).
- Il numero del dispositivo è quello dell'interno: **stesso numero, più dispositivi**.
- *Nota del 2026-12-14 (Task 1 di 12a, Ruling P1):* la password viene da `generate_web_password`
  (32 caratteri da `Alphanumeric`), non da `generate_sip_password`, che dà base64 URL-safe con `-`
  e `_` e non passerebbe il controllo `[A-Za-z0-9]{32}`.

### 8.2 Regole

- Solo per interni con un numero **di sole cifre** (`is_numeric_number`) e **non postazioni**
  (`hot_desk = false`) **[scelta nostra]** (Ruling 6): altrimenti 422 sul campo `webrtc`. Accendere
  `hot_desk` su un interno con `webrtc` acceso: 422 sul campo `webrtc` con lo stesso testo.
- Indipendente da `max_devices` (non occupa un posto dei telefoni) e da `encryption`
  (il browser è sempre cifrato: segnale su HTTPS, media DTLS-SRTP) **[scelta nostra]** (Ruling 7).
- Indipendente dal legame utente-interno: un interno acceso senza utente legato non ha chi lo usa
  (il proxy vuole la sessione dell'utente legato, §11.2).

### 8.3 Rotazione della credenziale

La password si **rigenera**:
- all'accensione (`webrtc` da spento ad acceso);
- a ogni cambio del legame utente-interno (`link_user`, scollegamento, `purge_one` dell'utente), così
  una configurazione letta prima del cambio non vale per il nuovo titolare;
- con «Rigenera password SIP» dell'interno (`POST /api/v1/extensions/{n}/sip-password`, pannello,
  TUI): rigenera **entrambe** le password, telefono e browser;
- allo spegnimento il campo sparisce (e con lui la password).

Il browser non la conosce (§12): la rotazione non chiede nulla al client; la connessione aperta
viene chiusa (4410, §11.8) solo se cambia il legame o il campo si spegne.

### 8.4 API v1, pannello, TUI

- **v1**: la risorsa `Extension` di `api_v1/extensions.rs` impara `webrtc: bool` (lettura),
  `POST /api/v1/extensions` e `PATCH /api/v1/extensions/{number}` il campo facoltativo
  `webrtc: bool`; stessa guardia (`Extensions: Scrittura`), stesso audit della configurazione
  (`config_audit`), stessa rigenerazione. OpenAPI con la descrizione «Telefono nel browser (WebRTC)
  dell'interno: lo usa l'utente legato dalla pagina «Il mio telefono». La credenziale non è mai
  esposta.» Nessuna rotta nuova.
- **Pannello**: nella scheda dell'interno, `Switch` «Telefono nel browser» con la descrizione
  «L'utente collegato a questo interno può telefonare dal browser, dalla pagina «Il mio telefono».
  Squilla insieme ai telefoni dell'interno.»; disabilitato con `Tooltip` per le postazioni e i
  numeri non di sole cifre. Nell'elenco degli interni nessuna colonna nuova.
- **TUI**: casella «Telefono nel browser» nel modulo dell'interno, stesse regole.

## 9. Configurazione di Asterisk

### 9.1 Moduli

`res_pjsip_transport_websocket` entra in `REQUIRED_MODULES` di `asterisk-build/container-build.sh` e
nell'elenco di `asterisk-build/README.md`. Il modulo è già nel tarball di oggi: **nessuna nuova
build di Asterisk** è richiesta dal pezzo; la prossima build lo garantisce (Ruling 4). `res_srtp`,
`res_rtp_asterisk` (ICE di pjnath, DTLS di OpenSSL) ci sono già. Il Task 1 di 12a verifica sul
tarball di oggi DTLS e ICE (§32.1).

### 9.2 Trasporto

In `pjsip_header`, dopo `transport-tcp`:

```text
[transport-ws]
type = transport
protocol = ws
bind = 127.0.0.1
```

Il trasporto WebSocket di PJSIP usa il server HTTP di Asterisk (`http.conf`, 127.0.0.1:`ari_port`,
percorso `/ws`): `bind` non apre porte. Nessun `wss` in Asterisk: il TLS lo fa `yggdrasil`
(Ruling 3). `http.conf` non cambia (il controllo 2 di `check-security` resta verde).

### 9.3 Endpoint, auth e aor del browser

Per ogni interno con `webrtc` acceso che passa le regole di §8.2, `pjsip_extension` scrive dopo le
sezioni del telefono (nome `{slug}-{n}.web`, §10.1):

```text
[{slug}-{n}.web]
type = endpoint
context = <stesso context d'uscita del telefono (ExtensionPlan::outgoing)>
disallow = all
allow = alaw,ulaw
webrtc = yes
direct_media = no
rtp_timeout = 30
rtp_timeout_hold = 600
identify_by = username
callerid = <come il telefono>
set_var = YGG_CALLER={n}
set_var = YGG_OUT_CID=…                (se il telefono ce l'ha)
<set_var delle registrazioni, come il telefono>
deny = 0.0.0.0/0.0.0.0
deny = ::/0
permit = 127.0.0.1/32
permit = ::1/128
auth = {slug}-{n}.web
aors = {slug}-{n}.web

[{slug}-{n}.web]
type = auth
auth_type = userpass
username = {slug}-{n}.web
password = <WebRtcDevice.password>

[{slug}-{n}.web]
type = aor
max_contacts = 1
remove_existing = yes
minimum_expiration = 60
maximum_expiration = 300
default_expiration = 120
qualify_frequency = 0
```

- `webrtc = yes` accende in Asterisk 22 `use_avpf`, `media_encryption = dtls`, `dtls_verify =
  fingerprint`, `dtls_setup = actpass`, `ice_support`, `media_use_received_transport`, `rtcp_mux`,
  `dtls_auto_generate_cert`: **certificato DTLS autogenerato** da Asterisk, verificato dal browser
  con l'impronta dell'SDP; nessun certificato da gestire (Ruling 11).
- **ACL solo loopback** (Ruling 5): il dispositivo si registra e chiama solo attraverso il proxy;
  con la password trapelata nessuno lo usa da UDP/TCP 5060. Le «Reti ammesse» dell'interno valgono
  sull'IP del browser, nel proxy (§11.2 punto 9).
- **Nessun** `mailboxes` (la spia MWI non serve: la pagina ha la segreteria), **nessun**
  `subscribe_context`, **nessuna** guardia `secure_context` (il canale arriva in `ws` in loopback e
  `CHANNEL(pjsip,secure)` sarebbe 0; la cifratura è garantita da HTTPS e DTLS), nessun
  `TRANSFER_CONTEXT` (il browser non manda `REFER`, §11.5).
- `rtp_timeout = 30` (Ruling 15): un browser chiuso senza `BYE` libera il canale in 30 s.
- `max_contacts = 1`, `remove_existing = yes`: un solo browser registrato per interno (il proxy ne
  tiene uno per utente, §11.7).
- `ExtensionPlan` impara `web: bool` (acceso, regole di §8.2 rispettate, password valida
  `[A-Za-z0-9]{32}`, interno non chiuso per numero non valido); un valore non valido letto da
  MongoDB → nessuna sezione `.web` e un `warn` senza la password.

### 9.4 Squillo: il browser accanto al telefono

Ovunque oggi si compone l'interno, si aggiunge il browser **solo se registrato**, così un browser
spento non scrive avvisi nel log e non cambia l'esito del `Dial`:

```text
Set(YGG_WEB=${IF($[${LEN(${PJSIP_AOR({slug}-{n}.web,contact)})} > 0]?&PJSIP/{slug}-{n}.web:)})
… Dial(PJSIP/{slug}-{n}${YGG_WEB}{&Local/… del cellulare}, …)
```

Siti (lista chiusa da confermare con la ricognizione del Task 1 di 12a, che cerca ogni
`PJSIP/{slug}-{` e ogni uso di `contacts_steps`/`desk_steps`):
1. `extension_exten` (chiamata diretta, con o senza più contatti, postazione occupata, cellulare,
   follow-me che passa dall'exten dell'interno);
2. `unrecorded_phone_steps` (membri dei ring group, operatori delle code nel context `sys_agent`,
   tramite `extra`);
3. destinazione `Extension` delle rotte e delle applicazioni (`dial_step(… "PJSIP/{slug}-{n}" …)`);
4. lo squillo del click-to-call (`sys_c2cring`) se compone l'endpoint direttamente (altrimenti passa
   già dall'exten dell'interno).

Il passo è un aiuto unico (`web_dial_steps(slug, number)` in `config_gen`) usato dai quattro siti;
un test di generazione fissa per ogni sito il testo con e senza browser.

**Esclusi**: paging e citofono (`call_services/paging.rs` compone i contatti dell'aor del telefono,
Ruling 16); la postazione condivisa (non ha browser).

### 9.5 Hint e stato per BLF e code

- `extension_hint`: `exten => {n},hint,PJSIP/{slug}-{n}&PJSIP/{slug}-{n}.web[&Custom:yggat-…]`
  quando il browser è acceso; senza browser il testo di oggi.
- Hint di `sys_agent` (state interface degli operatori delle code): stessa unione.
- Un `PJSIP/….web` non registrato vale `UNAVAILABLE`, che nell'unione cede a `NOT_INUSE` del
  telefono (comportamento già provato su 22.11 per il device della postazione): il BLF non cambia
  finché il browser non è in chiamata, poi mostra «occupato».

### 9.6 Chiamate dal browser

Il canale nasce sull'endpoint `.web`, nel context d'uscita dell'interno: classe di servizio,
rotte, `YGG_OUT_CID`, regole di registrazione e codici di servizio come dal telefono. `YGG_CALLER =
{n}` fa sì che le regole «chi chiama» (`YGG_FROM`), i codici (`*76` …) e i controlli
(`caller_identity`) vedano l'interno e non l'endpoint (`FILTER` toglierebbe solo il punto e darebbe
`{n}web`). Il `Dial` passa da `dial_subroutine` e quindi da Stasis come ogni chiamata (pezzo 4):
attesa, ripresa e trasferimento del pezzo 5 valgono anche per le chiamate del browser.

### 9.7 Media, ICE e porte

- Nessun `rtp.conf` nuovo (Ruling 13): porte RTP predefinite di Asterisk (le stesse dei telefoni),
  ICE con i candidati host del centralino. Il browser non usa server STUN o TURN (`iceServers: []`):
  nessun host esterno contattato, nessun dato verso terzi.
- Funziona quando browser e centralino si raggiungono (stessa LAN, VPN, centralino con indirizzo
  pubblico; il browser dietro NAT è coperto dai candidati peer-reflexive che Asterisk impara dai
  controlli ICE in arrivo). Centralino dietro NAT con browser fuori: backlog (indirizzo pubblico dei
  media e TURN).

## 10. Nome del dispositivo e riconoscimento

### 10.1 Nome

Endpoint, auth, aor e utente SIP del browser: **`{slug}-{n}.web`** **[scelta nostra]** (Ruling 2).
Il `.` non è ammesso negli identificatori (`[A-Za-z0-9_]`) né negli slug: nessun interno o trunk
può chiamarsi così, e `rsplit_once('-')` divide come oggi (`PJSIP/acme-166.web-0000001a` →
endpoint `acme-166.web` → identificatore `166.web`). Costante `WEB_DEVICE_SUFFIX = ".web"` in
`yggdrasil_ari::calls` (crate già usato da telefonia e server). Il Task 1 di 12a prova su Asterisk
22.11 un endpoint con il punto nel nome (registrazione, `Dial`, `PJSIP_AOR`, hint, nome del canale,
`GET /ari/endpoints/PJSIP`); se fallisse il ripiego è `~web`, con le stesse regole e un Ruling del
task.

### 10.2 Funzione unica

In `yggdrasil_ari::calls`:

```text
pub enum Device { Phone, Browser }
pub fn device_of(identifier: &str) -> (&str /* numero */, Device)
    // "166.web" → ("166", Browser); "166" → ("166", Phone); il resto invariato (trunk)
```

`endpoint_identifier`, `tenant_of`, `endpoint_of` restano; ogni punto che dall'identificatore
ricava **l'interno** passa da `device_of`. Siti (da confermare con la ricognizione):
- `events/extensions.rs`: `extension_of` → numero; `online` e `activity` tenuti per endpoint e
  uniti per numero in `refresh` (telefono e browser); un `.web` di un interno noto **non** chiede
  ricaricamenti;
- `events/calls.rs::endpoint_of` e le viste delle chiamate (parti, `in_snapshot`, `held_by`,
  `transferred_*`): il numero, mai `166.web`;
- `calls/runner.rs::pjsip_party`: il numero (che resta di sole cifre); la postazione non si applica
  al browser;
- `cdr/collector.rs`: `endpoint_of`/`identifier` e le altre letture del canale → il numero; un
  passo `ring` verso il browser è uno squillo dell'interno come quello del telefono;
- `ui_calls.rs::known_endpoints` e la pagina «Chiamate attive»: il numero;
- ogni altro uso trovato dalla ricognizione (test d'inventario: un test cerca nei sorgenti di
  `yggdrasil-server` `rsplit_once('-')` sui nomi di canale fuori da `device_of` e fallisce con
  l'elenco, come gli inventari delle rotte) **[scelta nostra]**.

## 11. Proxy SIP su WebSocket

### 11.1 Rotta

**`GET /{tenant}/cti/sip`** (WebSocket, sottoprotocollo `sip`, RFC 7118), `PanelRoute` con il
motivo «SIP su WebSocket del telefono nel browser, solo con la sessione», in un modulo nuovo
`crates/yggdrasil-server/src/webrtc/` (`mod.rs` rotta e connessione, `sip.rs` analisi e regole,
`digest.rs` firma: le ultime due pure e testate da sole), montato da `cti_routes::router` accanto
alle due rotte del pezzo 11 (fuori dal middleware che rimanda al login). Il percorso non porta
l'interno. Il SIP **non** passa da `/{tenant}/cti/events` (§16 del pezzo 11).

### 11.2 Apertura

Prima dell'upgrade, in quest'ordine. I punti 1-5 sono **gli stessi** del §10.2 del pezzo 11, con la
stessa funzione (`cti_routes::authorize`, resa `pub(crate)`), gli stessi codici e gli stessi testi;
il punto 10 è il punto 6 del §10.2 (stesso tetto di 5, stessa funzione `try_connect_limited`, con
la chiave `sip:` al posto di `cti:`) e l'11 è il controllo dell'upgrade di oggi; i punti 6-9 sono
del pezzo 12:

1. tenant del percorso esistente e attivo, altrimenti **404**;
2. `Authorization` presente → **401**;
3. `cross_site_headers` vero → **403**;
4. cookie di sessione valido del tenant del percorso, senza cambio password da fare, altrimenti
   **401**;
5. livello effettivo `WebCti` < `Scrittura` → **403**;
6. richiesta senza `Sec-WebSocket-Protocol` che contenga `sip` → **400** «Richiesta non valida.»;
7. **trasporto sicuro**: la richiesta è arrivata in TLS (`direct_tls` sull'HTTPS, o `behind_proxy`
   con `X-Forwarded-Proto: https` da un proxy fidato) **oppure** il client è in loopback (il browser
   su `localhost` è un contesto sicuro, e la prova d'installazione gira in `direct_http` su
   127.0.0.1); altrimenti **403** «Serve il pannello in HTTPS.» (Ruling 14);
8. interno legato all'utente (`services::cti::own_extension`) con `webrtc` acceso e regole di §8.2
   rispettate, altrimenti **403** «Accesso negato.» (non si dice quale condizione manca: lo dice la
   server function di 12b);
9. «Reti ammesse» dell'interno (`allowed_networks`) non vuote e IP del client (`ClientAddr`, che
   tiene conto dei proxy fidati) fuori da tutte → **403** «Accesso negato.»;
10. limiti (§11.7): al più **5** connessioni SIP aperte per utente (chiave `sip:<user_id>` in
    `try_connect_limited`, come il §10.2 punto 6) e il tetto per tenant di oggi → **429**; al più
    **10** aperture al minuto per utente → **429**;
11. richiesta che non è un upgrade WebSocket → **400** «Questa rotta accetta solo connessioni
    WebSocket.» (come la rotta degli eventi del pezzo 11, dopo i limiti).

Corpo delle risposte d'errore: testo semplice breve in italiano (§20), `Cache-Control: no-store`.

### 11.3 Connessione verso Asterisk

Dopo l'upgrade (con `Sec-WebSocket-Protocol: sip` nella risposta): client `tokio-tungstenite`
verso `ws://127.0.0.1:<ari_port>/ws` con `Sec-WebSocket-Protocol: sip`, indirizzo dalla
configurazione di ARI già in `AppState`, attesa massima **5 s**. Fallita o caduta → chiusura del
browser **1011** `upstream_unavailable` (il client ritenta, §15.5). Una connessione verso Asterisk
per connessione del browser; nessun riuso.

### 11.4 Inoltro

- Un frame **di testo** = un messaggio SIP (RFC 7118). Frame binari, frammentati in più di
  16 KiB o più lunghi di **16 KiB** → chiusura **1009** (dimensione) o **1008** (binario).
- Da Asterisk al browser: inoltro **senza modifiche**.
- Dal browser ad Asterisk: analisi (§11.5), riscrittura del digest (§12), inoltro.
- Ping WebSocket del server verso il browser e verso Asterisk ogni **25 s**; nessun frame dal
  browser per **90 s** (né messaggi né pong) → chiusura 1001 `idle`.

### 11.5 Regole sui messaggi dal browser

Analisi minima di riga iniziale e intestazioni (forme compatte comprese: `f`, `t`, `i`, `m`, `l`;
nomi senza distinzione di maiuscole), corpo non toccato. Funzione pura
`webrtc::sip::check(message, own: &DeviceId) -> Result<Rewrite, Violation>`:

- **Risposte** (`SIP/2.0 …`): inoltrate (servono ai `200 OK` di un `INVITE` ricevuto, ai `180`, ai
  `486`, agli `OPTIONS` di Asterisk).
- **Richieste**: metodo fra `REGISTER`, `INVITE`, `ACK`, `BYE`, `CANCEL`; ogni altro metodo
  (`REFER`, `SUBSCRIBE`, `PUBLISH`, `MESSAGE`, `INFO`, `UPDATE`, `NOTIFY`, `OPTIONS`) → violazione
  `method` (Ruling 9).
- **Identità**: l'utente dell'URI di `From` è il proprio dispositivo (`{slug}-{n}.web`); per
  `REGISTER` anche l'utente di `To`; altrimenti violazione `identity`.
- **Destinazione**: un `INVITE` senza tag in `To` (richiesta iniziale) ha la parte utente del
  Request-URI che soddisfa `call_control::valid_target` (`^\+?[0-9*#]{1,32}$`, la stessa regola del
  click-to-call), altrimenti violazione `target`.
- **Autorizzazione**: §12; un `Authorization`/`Proxy-Authorization` non conforme → violazione
  `auth`.
- **Frequenza**: al più **30** richieste ogni 10 s per connessione e al più **10** `INVITE`
  iniziali al minuto → violazione `rate`.
- Messaggio illeggibile (niente riga iniziale, intestazioni senza `:`, più di 100 intestazioni) →
  violazione `malformed`.

Ogni violazione: chiusura **1008** `policy_violation`, voce d'audit `webrtc.refused` con il
motivo (§19), log con id di connessione e motivo (mai il messaggio). Il proxy non risponde mai in
SIP al posto di Asterisk **[scelta nostra]**: il client è il nostro (§14.3) e non manda quei
messaggi; una violazione è un client manomesso.

### 11.6 Identità della connessione

`own` si legge all'apertura (punto 8) e a ogni rilettura (§11.8): numero dell'interno legato e
nome del dispositivo. La password **non** si tiene in memoria fra un messaggio e l'altro: si legge
da MongoDB a ogni richiesta con `Authorization` (una lettura per `REGISTER` o `INVITE`, poche al
minuto), così una rotazione (§8.3) vale subito.

### 11.7 Limiti e presa in carico

- **Una connessione attiva per utente** (Ruling 8): un'apertura riuscita chiude la connessione
  precedente dello stesso utente con **4409** `replaced` (registro in memoria `user_id →
  (connessione, canale di chiusura)` in `AppState`). Asterisk, con `max_contacts = 1` e
  `remove_existing = yes`, tiene la registrazione nuova.
- Il tetto di 5 per utente (punto 10) resta come rete di sicurezza contro aperture simultanee.
- Nessun limite sulle chiamate oltre §11.5 e le regole del dialplan; i limiti del click-to-call del
  pezzo 5 non si applicano alle chiamate dal browser (non sono click-to-call).

### 11.8 Rilettura e chiusura

Come il §10.5 del pezzo 11: ogni **30 s** e subito su `credential_notices` del tenant la connessione
rilegge sessione, livello `WebCti`, interno legato e campo `webrtc`:
- sessione assente o scaduta → **4401** `session_ended`;
- `WebCti` sotto `Scrittura` → **4403** `forbidden`;
- interno legato diverso o assente, `webrtc` spento, interno diventato postazione → **4410**
  `device_gone`;
- presa in carico da un'altra finestra → **4409** `replaced`;
- Asterisk chiude o non risponde → **1011** `upstream_unavailable`;
- spegnimento del server → **1001**.

Le modifiche dell'interno (accensione, spegnimento, legame) mandano anche loro un avviso sul canale
di `credential_notices` (o un canale gemello), perché la chiusura arrivi entro 5 s e non entro 30.
Alla chiusura del browser il proxy chiude la connessione verso Asterisk, che toglie il contatto
legato al trasporto chiuso (da verificare nel Task 1; se Asterisk non lo togliesse, il proxy manda
prima della chiusura un `REGISTER` con `Expires: 0` costruito dall'ultimo `REGISTER` riuscito, firmato
come §12).

### 11.9 Log

Id di connessione, slug, `user_id`, codici di chiusura, numero di messaggi per verso, motivi delle
violazioni. Mai: messaggi SIP, numeri chiamati, `nonce`, `response`, password, SDP, indirizzi ICE.

## 12. Credenziali: la firma del digest nel proxy

Il browser **non riceve mai** la password del dispositivo (Ruling 3). JsSIP è configurato con una
password segnaposto fissa (`-`); quando Asterisk risponde `401` con la sfida, JsSIP calcola una
risposta sbagliata e il proxy la **sostituisce** con quella giusta prima di inoltrare:

- Intestazione `Authorization` (o `Proxy-Authorization`) con schema `Digest`: `username` uguale al
  proprio dispositivo; `algorithm` assente o `MD5`; `qop` assente o `auth` (mai `auth-int`); `realm`,
  `nonce`, `uri` presenti; `nc` e `cnonce` presenti se c'è `qop`. Altrimenti violazione `auth`.
- `HA1 = MD5(username:realm:password)`, `HA2 = MD5(METODO:uri)`; con `qop=auth`
  `response = MD5(HA1:nonce:nc:cnonce:auth:HA2)`, senza `qop` `response = MD5(HA1:nonce:HA2)`
  (RFC 2617/3261, crate `md-5`, già nel lock). Solo il valore di `response` cambia: stessa lunghezza
  (32 cifre esadecimali), corpo e `Content-Length` invariati.
- Il metodo e l'`uri` sono quelli del messaggio e della sua intestazione: il proxy non firma un
  `uri` diverso da quello che inoltra (`uri` del digest uguale al Request-URI, altrimenti violazione
  `auth`).
- Un `REGISTER` o un `INVITE` senza `Authorization` passa com'è: Asterisk sfida.
- Il Task 1 di 12a verifica che Asterisk 22.11 sfidi in MD5 (algoritmi predefiniti di
  `res_pjsip`); se offrisse anche SHA-256, l'auth del dispositivo fissa MD5 (opzione dell'auth da
  confermare nel Task 1).

Conseguenze: la password vive solo in MongoDB e in `pjsip.conf` (modo 0600, come oggi); un client
manomesso può registrarsi solo come il proprio dispositivo e solo attraverso il proxy con la
propria sessione; la rotazione non tocca il browser.

## 13. Interazione con i servizi

### 13.1 Presenza e non disturbare

Il non disturbare è dell'interno (pezzo 6): il controllo nel dialplan sta prima del `Dial`, quindi
vale per telefono e browser insieme. Il browser non ha un non disturbare proprio. Lo stato manuale
non cambia. Il codice `*76` composto dal browser cambia il non disturbare dell'interno
(`YGG_CALLER`).

### 13.2 Ring group, code, follow-me, cellulare

Il browser squilla ovunque squilla il telefono dell'interno (§9.4): ring group (ogni strategia),
operatore di coda (lo state interface unisce i due dispositivi: un operatore in chiamata dal browser
è occupato per la coda), follow-me (il passo dell'interno), cellulare (che squilla insieme o dopo
come oggi). Le chiamate di gruppo e coda compaiono nella Web CTI alla risposta, come nel pezzo 11
(Ruling 9 del pezzo 11).

### 13.3 Postazioni condivise

Escluse (Ruling 6): una postazione non ha browser; l'interno che occupa una postazione continua ad
avere il proprio browser, che squilla insieme alla postazione.

### 13.4 Click-to-call e comandi del pezzo 5

- Click-to-call (v1, Web CTI con il browser spento): «squilla prima il proprio interno» fa
  squillare telefono **e** browser; risponde chi prima.
- Comandi (riaggancio, attesa, ripresa, trasferimento cieco e con consultazione): invariati, sul
  canale del browser come su quello del telefono; nessun comando nuovo.

### 13.5 Stasis e registro delle chiamate

Le chiamate del browser entrano in Stasis come le altre (§9.6); `pjsip_party` dà il numero; la
regola di parte (`in_snapshot`, `held_by`, `transferred_out`/`_in`) vede l'interno. Una chiamata
del ripiego `Dial()` resta «Non comandabile» come oggi.

### 13.6 Storico (CDR)

Le chiamate del browser e quelle risposte dal browser sono chiamate **dell'interno**: stesso numero
in `from`, `to`, `answered_by`, `search_extensions`. Nessun campo che distingua il dispositivo
(Ruling 18).

### 13.7 Registrazioni

Le regole dell'interno (`set_var` delle registrazioni sull'endpoint `.web`) e il tasto `*1` valgono
dal browser. Il browser non ha un tasto proprio per la registrazione in questo pezzo (la tastiera di
§16.4 manda `*1` come DTMF).

### 13.8 Segreteria

La casella è dell'interno: «se non risponde», «se occupato», «se non registrato» guardano l'esito
del `Dial` con entrambi i dispositivi (un browser registrato rende l'interno raggiungibile). Nessuna
MWI verso il browser.

### 13.9 Eventi: `extension.state`

`ExtensionStateData` impara **`devices: { phone: bool, browser: bool }`** (oggetto, sempre
presente) e `registered` diventa **`phone || browser`** (Ruling 17): «l'interno è raggiungibile»,
coerente con `status` (`offline` solo senza alcun dispositivo). `phone` comprende la postazione
occupata come oggi. Il cambio è additivo nel catalogo (WebSocket v1, webhook del pezzo 9,
istantanea); OpenAPI e catalogo aggiornati; nota datata nella spec del pezzo 3. `activity`
(`busy`, `ringing`) unisce i canali dei due dispositivi.

### 13.10 Web CTI del pezzo 11

- `CtiOverview.state` porta `devices`; «Il mio interno» mostra **«Telefono»** da `devices.phone` e
  (12b) la riga del browser (§16.2). In 12a la sola modifica alla pagina è la riga «Telefono» che
  legge `devices.phone` invece di `registered`.
- Gli avvisi del WebSocket `/{tenant}/cti/events` non cambiano: un cambio di `devices` è un
  `extension.state` del proprio interno → `changed` con `extension`.

## 14. Libreria SIP nel browser (12b)

### 14.1 Scelta

**JsSIP** (MIT), vendorizzata (Ruling 19). Motivi: pacchetto npm con un bundle per il browser già
costruito (nessun Node, nessun bundler nella nostra build, come Tailwind standalone e Scalar);
licenza MIT compatibile; usata da anni con Asterisk su WebSocket; API sufficiente (registrazione,
chiamate in entrata e in uscita, DTMF RFC 4733 via `RTCDTMFSender`, riconnessione del trasporto).
Versione: l'ultima **3.x** stabile al Task 1 di 12b (`curl
https://registry.npmjs.org/jssip/latest`), fissata con lo SHA-256 del tarball.

### 14.2 Vendoring

- Script **`packaging/dev/vendor-jssip.sh <versione> <sha256>`** sul modello di
  `vendor-scalar.sh`: scarica `https://registry.npmjs.org/jssip/-/jssip-<versione>.tgz` in una
  cartella temporanea vuota, verifica lo SHA-256 **prima** di estrarre, estrae solo i file in elenco
  senza eseguire nulla del pacchetto, controlla nel `package.json` nome, versione e
  `"license": "MIT"`, scrive la cartella di destinazione con `VERSION` e `SHA256SUMS`.
- File: `package/dist/jssip.min.js` → `jssip-<versione>.min.js`, `package/LICENSE` →
  `LICENSE-jssip`, `package/package.json` → `package.json`. Se il bundle non c'è con quel nome, il
  Task 1 di 12b sceglie il bundle UMD del pacchetto e lo scrive nel registro del task.
- Destinazione: **`crates/yggdrasil-ui/assets/webphone/`** (copiata da cargo-leptos nella radice
  del sito come i font), accanto allo strato nostro `webphone.js` (§14.3).
- Le dipendenze incluse nel bundle (per esempio `debug`, `events`, `sdp-transform`) hanno licenze
  MIT da elencare nel README (sezione delle licenze) e in `packaging/ui/versions.env` («File
  vendorizzati nel repository»), lette nel bundle dal Task 1.
- **Nessuna CDN**, nessun host esterno a runtime: il Task 1 cerca nel bundle URL `http(s)://` e
  importazioni dinamiche, e li elenca con il motivo per cui non si caricano (come
  `EXTERNAL_HOSTS` di Scalar).

Nota (2026-12-14, pezzo 12b, PF10 e Ruling 1 del piano): la versione è **3.10.10**, bundle
`dist/jssip.min.js` del tag git `3.10.10` di `versatica/JsSIP` scaricato da
`raw.githubusercontent.com` con SHA-256 fissato, **non** l'ultima 3.x dal tarball npm: nessun
tarball npm da 3.9.4 a 3.14.2 ha un bundle per il browser e il 3.12.0 ne ha uno che dichiara 3.11.1.
Il §14.2 ammette un altro bundle se quello atteso manca e il fine del §14.1 (bundle pronto, niente
Node né bundler) vale più della lettera «npm». Costo: non è l'ultima 3.x e la fonte non è npm; un
aggiornamento chiede un bundle costruito da noi. Lo script `vendor-jssip.sh` scarica dal tag.

### 14.3 Strato nostro: `webphone.js`

File scritto da noi (licenza del progetto), unico punto che tocca JsSIP e le API WebRTC. Espone
`window.YggWebPhone` con un contratto stretto:

```text
YggWebPhone.supported() -> { secure: bool, webrtc: bool, media: bool }
YggWebPhone.start(config, onEvent) -> handle
  config  = { wsUrl, uri, displayName, registerExpires, micDeviceId? }
  onEvent = funzione chiamata con { type, ... }:
    {type:"state", state:"connecting"|"registered"|"unregistered"|"failed", code?, reason?}
    {type:"incoming", number, name}          // un INVITE da rispondere
    {type:"ringing"}                          // chiamata in uscita che squilla
    {type:"accepted"}  {type:"ended", cause}  // cause: elenco chiuso (§15.4)
    {type:"mic", state:"granted"|"denied"|"missing"}
handle.answer()  handle.reject()  handle.hangup()  handle.call(target)
handle.dtmf(tone)  handle.mute(on)  handle.setMic(deviceId)  handle.devices() -> Promise<[{id,label}]>
handle.stop()
```

- Configurazione di JsSIP: `sockets` con l'URL del proxy, `uri` `sip:{slug}-{n}.web@{host}`,
  `password` segnaposto `-` (§12), `register_expires` 120, `session_timers: false`, nessun
  `iceServers`, `pcConfig` con `bundlePolicy: "max-bundle"` e `rtcpMuxPolicy: "require"`, vincoli
  solo audio, `use_preloaded_route: false`; riconnessione del trasporto di JsSIP con attesa da 2 a
  30 s, **fermata** dallo strato alle chiusure 4401, 4403, 4409, 4410 e 1008 (che passa a
  `onEvent` con il codice).
- Audio remoto in un elemento `Audio` creato dal codice (`new Audio()`, `autoplay`, `srcObject`),
  mai nel markup, mai `controls` (come `ListenButton` del pezzo 11).
- **Suoneria sintetizzata** con Web Audio (due `OscillatorNode`, cadenza 1 s acceso e 4 s spento):
  nessun file audio, nessuna licenza (Ruling 21). L'`AudioContext` nasce al clic di attivazione.
- Una chiamata per volta (Ruling 10): un `INVITE` in arrivo mentre una sessione è aperta riceve
  `486 Busy Here` (il telefono fisico continua a squillare).
- Il codice non legge cookie, non chiama server function, non scrive in `localStorage`: tutto ciò
  che sa arriva da `config`.

Nota (2026-12-14, pezzo 12b, Ruling 3 del piano): il contratto di `webphone.js` è più largo del
§14.3: `contactUri`, `user` e `audioContext` nella config, eventi `ringer` e `media`, `leader` e
`channel`, nuovi tentativi del `REGISTER` (10 × 3 s). Il controllo «browser non adatto» passa al
WASM e `supported()` non c'è; si fa prima di caricare gli script (§14.4). Il contratto è verificato
da `packaging/dev/webphone-check.mjs`.

### 14.4 Binding e caricamento

- Il WASM carica i due script **solo all'attivazione** (o all'avvio automatico, §15.2): crea
  elementi `<script>` per `/webphone/jssip-<versione>.min.js` e `/webphone/webphone.js` (feature
  nuova di `web-sys`: `HtmlScriptElement`) e aspetta `onload`. Le altre pagine del pannello non li
  caricano finché il telefono non è acceso.
- Binding con `wasm_bindgen` verso `YggWebPhone` (o `js_sys::Reflect`, scelta del costruttore) in
  `yggdrasil-ui/src/webphone.rs`, con tipi Rust per `config` ed eventi; nessun altro codice Rust
  tocca JsSIP.
- Feature nuove di `web-sys` (da confermare): `HtmlScriptElement`, `MediaDevices`, `Navigator`,
  `Permissions`, `PermissionStatus` (o lettura con `Reflect` dove la feature manca).

### 14.5 Servire i file

- Prefisso statico nuovo **`/webphone/`** servito come `/fonts/` e `/brand/` (stesso gestore dei file
  del sito, stessi `Content-Type` e cache), aggiunto a `security/firewall.rs::service_of` fra i
  prefissi sempre raggiungibili (file pubblici: codice libero e il nostro strato) e a
  `RESERVED_TENANT_SLUGS` (`webphone`) **[scelta nostra]**: nessun tenant può chiamarsi così.
- `X-Content-Type-Options: nosniff` e `Content-Type: text/javascript; charset=utf-8`.
- Test: il file servito è byte per byte quello vendorizzato (SHA-256 uguale a `SHA256SUMS`),
  `VERSION` uguale alla costante Rust `JSSIP_VERSION`, `package.json` con licenza MIT.

## 15. Telefono nel browser: comportamento (12b)

### 15.1 Dove vive

Il telefono vive nel **layout del tenant**, non nella pagina (Ruling 20): un contesto Leptos
`WebPhone` creato dal layout per chi ha `WebCti: Scrittura` (`Permissions.web_cti`), così la
chiamata continua quando l'utente cambia pagina del pannello. Si accende solo da «Il mio telefono»
(serve un clic per microfono e audio). Una ricarica della pagina (F5) chiude la connessione: il
telefono si riaccende da solo (§15.2).

Nota (2026-12-14, pezzo 12b, PF9 e Ruling 2 del piano): il telefono vive in **una scheda** (lock
Web Locks `ygg-webphone:{tenant}:{user_id}`); le altre schede del pannello lo mostrano in specchio
con `BroadcastChannel`. Con il telefono in squillo o in chiamata i collegamenti interni si aprono in
una nuova scheda e F5 chiede conferma; un cambio di pagina senza chiamata ricarica e riaccende il
telefono da solo (ogni cambio riapre il SIP: una voce `webrtc.connect` e un'apertura del tetto di 10
al minuto). È l'attuazione di questa sezione e del §34.2 punto 3: `AppShell` usa `rel="external"` e
ogni pagina ricarica, quindi la chiamata nella stessa scheda non è possibile.

### 15.2 Attivazione

1. Server function `ui_webrtc_config` (§17.2): se il telefono nel browser non è disponibile, la
   `Card` dice perché (§16.2) e si ferma.
2. `YggWebPhone.supported()`: senza contesto sicuro, `RTCPeerConnection` o `getUserMedia` → testo
   di §20.
3. Al clic su «Attiva il telefono nel browser»: `getUserMedia({audio: true})` (permesso del
   microfono), creazione dell'`AudioContext` della suoneria, caricamento degli script (§14.4),
   `start`.
4. Stati: «Collegamento al centralino…» (`connecting`), «Pronto» (`registered`).
5. **Avvio automatico** dopo una ricarica: la chiave `localStorage`
   `ygg-webphone:{tenant}:{user_id}` = `"on"` (nessun dato SIP) e il permesso del microfono già
   `granted` (Permissions API) → il telefono si riaccende senza clic; la suoneria può restare muta
   finché l'utente non fa clic sulla pagina (politica dell'autoplay): la `Card` lo dice
   (§20). «Spegni» toglie la chiave.

### 15.3 Chiamate in entrata

- `incoming`: suoneria, barra del telefono (§16.3) o `Card` con il numero e il nome del chiamante
  (dall'intestazione `From` della richiesta, quello che il telefono mostra sul display), «Rispondi»
  e «Rifiuta». Il titolo della scheda del browser diventa «Chiamata in arrivo · {numero}» finché
  squilla.
- «Rispondi»: `answer()`; il telefono fisico smette di squillare (Asterisk annulla gli altri rami
  del `Dial`). «Rifiuta»: `486` dal browser; il telefono continua a squillare.
- La chiamata risposta compare in «Chiamate in corso» con i comandi del pezzo 11.

### 15.4 Chiamate in uscita

- Con il telefono nel browser **Pronto e libero**, ogni origine della Web CTI che oggi chiama
  `ui_cti_dial` (composizione, numeri dei contatti, «Richiama» dello storico e della segreteria)
  chiama invece `handle.call(dialable(to))` (stessa pulizia del §11.2 del pezzo 11, nel browser con
  la stessa funzione esposta in `yggdrasil-ui`) **[scelta nostra]** (Ruling 9). Notifica «Chiamata
  avviata dal browser.»
- Con il browser **in chiamata**: «Chiama» mostra «Sei già in chiamata nel browser: riaggancia
  prima.» (una chiamata per volta).
- Con il browser **spento o non pronto**: `ui_cti_dial` come nel pezzo 11 (squilla prima
  l'interno, ora anche il browser se registrato).
- Esito: `ended` con `cause` fra un elenco chiuso (`busy`, `rejected`, `unavailable`,
  `not_found`, `canceled`, `failed`, `bye`) tradotto nei testi di §20.

### 15.5 In chiamata

- **Muto**: `mute(true|false)`, solo locale (traccia disattivata), indicato in `Badge` «Microfono
  spento».
- **Tastiera**: DTMF RFC 4733 (`dtmf(tone)`), 12 tasti più nessun altro.
- **Riaggancia**: `hangup()` (`BYE` o `CANCEL`).
- **Attesa e trasferimento**: i bottoni della riga in «Chiamate in corso» (comandi del pezzo 5, lato
  server); nessun bottone SIP proprio.
- Durata dal `accepted`, aggiornata ogni secondo.

### 15.6 Riconnessione e chiusure

| Chiusura | Comportamento |
|---|---|
| 1006/1011/rete | JsSIP ritenta con attesa crescente (2-30 s); `Alert` «Telefono nel browser scollegato: nuovo tentativo in corso.»; prima di ogni tentativo una `ui_webrtc_config` (che scopre i casi 4401/4403/4410 anche quando l'apertura fallisce prima dell'upgrade, dove il browser non vede lo stato HTTP) |
| 4401 | navigazione al login del tenant |
| 4403 | telefono spento, `Alert` «Non hai più accesso alla Web CTI.» |
| 4409 | telefono spento, `Alert` «Il telefono nel browser è passato a un'altra finestra.» con `Button` «Usa questa finestra»; nessun nuovo tentativo automatico (niente rimpallo fra due finestre) |
| 4410 | telefono spento, testo del caso di `ui_webrtc_config` |
| 1008 | telefono spento, «Il telefono nel browser si è fermato per un errore: ricarica la pagina.» |

Una chiamata in corso cade con la connessione (Asterisk la chiude entro 30 s, `rtp_timeout`).

### 15.7 Microfono

- Permesso negato: `Alert` «Il browser non dà l'accesso al microfono: consentilo nelle impostazioni
  del sito e premi «Riprova».» con `Button` «Riprova».
- Nessun microfono: «Nessun microfono trovato: collegane uno e premi «Riprova».»
- Più microfoni: `Select` «Microfono» (rust-ui) con le etichette di `devices()`; la scelta si
  ricorda nella stessa chiave di `localStorage` (id del dispositivo, nessun dato SIP).

## 16. Interfaccia (12b)

Solo componenti e blocchi rust-ui del progetto (`components/ui`): `Card`, `Button`, `Badge`,
`Status`, `Alert`, `Select`, `Popover`, `Tooltip`, `Spinner`, `sonner`. Nessun `<audio controls>`,
`<select>`, `<input type=range>`, nessun bottone o barra fatti a mano. Testi in
`yggdrasil-ui/src/webphone.rs` (costanti).

### 16.1 Prima riga di «Il mio telefono»

Tre `Card`: «Il mio interno», «Presenza», **«Telefono nel browser»** (`WebPhoneCard`, componente
nuovo in `pages/cti.rs` o modulo proprio), come previsto dal §16 del pezzo 11.

### 16.2 `Card` «Telefono nel browser»

| Stato | Contenuto |
|---|---|
| non disponibile | testo del caso (§20): interno senza telefono nel browser, postazione, nessun interno, serve HTTPS, browser non adatto |
| spento | descrizione «Rispondi e chiama dal browser, con le cuffie o il microfono del computer.» e `Button` «Attiva il telefono nel browser» |
| collegamento | `Spinner` e «Collegamento al centralino…» |
| pronto | `Status` «Pronto», `Select` «Microfono» se più di uno, `Button` «Spegni» (variante `outline`) |
| squilla | numero e nome, `Button` «Rispondi» e «Rifiuta» (variante `destructive`) |
| in uscita | «Chiamata a {numero}…» e «Riaggancia» |
| in chiamata | numero, durata, `Button` «Muto»/«Riattiva microfono», `Popover` «Tastiera» con 12 `Button`, `Button` «Riaggancia» |
| errore | `Alert` del caso (§15.6, §15.7) e l'azione relativa |

Sotto, in «Il mio interno», la riga **«Browser»**: «Registrato» o «Non registrato» da
`devices.browser` (la riga «Telefono» legge `devices.phone`, già in 12a).

### 16.3 Barra del telefono

Componente `PhoneBar` nel layout del tenant, reso dal server sempre (nascosto con una classe finché
non serve, così non dipende dagli script dei dialoghi che non partono se il componente nasce nel
client, nota del pezzo 11): `Card` piccola fissa in basso a destra, visibile **fuori** da «Il mio
telefono» quando il browser squilla o è in chiamata; contenuto: numero, «Rispondi»/«Rifiuta» o
durata, «Muto», «Riaggancia», link «Apri Il mio telefono».

### 16.4 Righe di «Chiamate in corso»

Su una riga `Ringing` in arrivo il cui numero dell'altra parte è quello dell'`incoming` del browser,
`Button` «Rispondi» (chiama `answer()`), come previsto dal §16 del pezzo 11. Senza corrispondenza,
la riga resta com'è e si risponde dalla `Card`.

### 16.5 Notifiche

`sonner`: «Telefono nel browser attivo.», «Telefono nel browser spento.», «Chiamata avviata dal
browser.», e il testo dell'esito di una chiamata in uscita non riuscita.

## 17. Server function e rotte

### 17.1 Pezzo 12a

Nessuna server function nuova. Cambiano:
- la server function di salvataggio dell'interno del pannello (`ui_extensions`) e la sua vista:
  campo `webrtc`;
- `ui_cti_overview`: `state.devices` nella vista (`CtiOverviewView`), campo `browser_enabled: bool`
  (interno con `webrtc` acceso e regole rispettate);
- rotta interna nuova `GET /{tenant}/cti/sip` (§11), `PanelRoute` nell'inventario.

### 17.2 Pezzo 12b

| # | Funzione | Argomenti | Accesso | Operazione |
|---|---|---|---|---|
| 1 | `ui_webrtc_config` | `tenant` | `UiAccess::Tenant(WEB_CTI_SCRITTURA)` | `ui.cti.webrtc_config` |

Risposta `WebPhoneConfigView`:

```text
available: Ok { ws_path: "/{tenant}/cti/sip", user: "{slug}-{n}.web", extension: n,
                display_name, register_expires: 120 }
         | Unavailable(reason: NoExtension | NotEnabled | Desk | NotNumeric | NotSecure | Network)
```

Mai la password, mai il realm, mai l'indirizzo di Asterisk. `NotSecure` e `Network` con le stesse
regole dei punti 7 e 9 di §11.2 applicate alla richiesta della server function. In
`UI_SERVER_FNS` con la sonda `ui_server_fn_access`.

Nota (2026-12-14, pezzo 12b, Ruling 4 del piano): `WebPhoneSetup` ha un campo in più rispetto al
§17.2, `user_id`, nella vista di `ui_webrtc_config`. Il WASM non conosce l'id dell'utente
(`CurrentUser` ha solo il nome) e la chiave del lock (§15.2) lo usa; non è un segreto.

## 18. RBAC

**Nessun modulo nuovo** (Ruling 23): `WebCti: Scrittura` apre il telefono nel browser come apre la
pagina; l'amministratore decide **quali interni** con il campo `webrtc` (`Extensions: Scrittura`).
Due chiavi già esistenti, nessun seed (resta 14), nessuna migrazione. Il breakglass non allarga
nulla (sempre il proprio interno). Token personali e applicazioni: nessun accesso al SIP (la rotta
è solo con la sessione, un Bearer è 401).

## 19. Audit

Azioni nuove (nel catalogo delle azioni d'audit e nel filtro della pagina «Audit»):
- **`webrtc.connect`**: a ogni apertura riuscita del proxy, attore l'utente della sessione, dettagli
  `extension`, IP del client, `replaced: bool` (se ha preso il posto di un'altra finestra);
- **`webrtc.refused`**: a ogni violazione di §11.5, dettagli `extension`, IP, `reason` fra
  `method`, `identity`, `target`, `auth`, `rate`, `malformed`.

Nessuna voce per le chiusure normali, per le registrazioni e per le chiamate (che hanno lo storico e
le voci dei comandi del pezzo 5). Accensione e spegnimento del campo `webrtc` e rotazione: le voci
della configurazione dell'interno di oggi (`config_audit`), senza la password (Ruling 24).

## 20. Testi (elenco chiuso)

In `yggdrasil-ui/src/webphone.rs` (12b) e nelle risposte del proxy (12a):

| Caso | Testo |
|---|---|
| proxy: richiesta senza `sip` | «Richiesta non valida.» |
| proxy: non HTTPS | «Serve il pannello in HTTPS.» |
| proxy: 401/403/404/429 | i testi del pezzo 11: «Accesso non autorizzato.», «Accesso negato.», «Non trovato.», «Troppe connessioni aperte: chiudine una.» |
| proxy: non WebSocket | «Questa rotta accetta solo connessioni WebSocket.» |
| nessun interno | «Nessun interno collegato al tuo utente.» |
| interno senza telefono nel browser | «Il telefono nel browser non è attivo per il tuo interno: lo attiva l'amministratore nella pagina dell'interno.» |
| postazione o numero non di sole cifre | «Il tuo interno non può avere il telefono nel browser.» |
| non HTTPS | «Il telefono nel browser funziona solo con il pannello in HTTPS.» |
| rete non ammessa | «Il tuo interno non accetta telefoni da questa rete.» |
| browser non adatto | «Questo browser non supporta il telefono nel browser: usa una versione recente di Firefox, Chrome, Edge o Safari.» |
| microfono negato | «Il browser non dà l'accesso al microfono: consentilo nelle impostazioni del sito e premi «Riprova».» |
| nessun microfono | «Nessun microfono trovato: collegane uno e premi «Riprova».» |
| suoneria bloccata | «Fai clic in un punto della pagina per sentire la suoneria.» |
| scollegato | «Telefono nel browser scollegato: nuovo tentativo in corso.» |
| 4403 | «Non hai più accesso alla Web CTI.» |
| 4409 | «Il telefono nel browser è passato a un'altra finestra.» |
| 1008 | «Il telefono nel browser si è fermato per un errore: ricarica la pagina.» |
| già in chiamata | «Sei già in chiamata nel browser: riaggancia prima.» |
| esito `busy` | «Il numero è occupato.» |
| esito `rejected` | «La chiamata è stata rifiutata.» |
| esito `unavailable` | «Il numero non è raggiungibile.» |
| esito `not_found` | «Numero inesistente.» |
| esito `failed` | «La chiamata non è partita: riprova fra poco.» |
| audio non avviato | «Il collegamento audio non è riuscito: la rete fra il browser e il centralino potrebbe essere bloccata.» |
| v1 e pannello, 422 `webrtc` | «Una postazione condivisa o un interno con lettere non può avere il telefono nel browser.» |

Nota (2026-12-14, pezzo 12b, Ruling 12 del piano): testo nuovo «Il telefono nel browser è attivo
in un'altra finestra.» per le schede in specchio del Ruling 2. L'elenco chiuso non copre lo specchio
e il §28 ammette testi brevi in italiano non elencati.

## 21. Sicurezza

- **Segnale**: solo `wss` dalla stessa origine (o `ws` da loopback), sessione del pannello,
  controllo dell'origine sull'upgrade, Bearer rifiutato, permesso `WebCti`, interno dalla sessione
  (§11.2).
- **Credenziale**: mai nel browser (§12); in `pjsip.conf` 0600 e in MongoDB come `sip_password`;
  ruotata ai cambi di legame (§8.3).
- **Endpoint chiuso alla rete**: ACL solo loopback (§9.3); server HTTP di Asterisk solo su
  127.0.0.1 (controllo 2 di `check-security`, invariato).
- **Identità SIP imposta dal proxy** (§11.5): `From`, `To`, `username` del digest, `uri` firmato
  uguale a quello inoltrato; metodi ammessi; destinazioni come il click-to-call.
- **Limiti**: 16 KiB per frame, 30 richieste/10 s, 10 `INVITE` al minuto, 1 connessione attiva e al
  più 5 aperte per utente, 10 aperture al minuto, 90 s d'inattività.
- **Loopback fidato**: Asterisk vede ogni browser come 127.0.0.1, che il rilevamento delle intrusioni
  non blocca mai (`verdict`); i tentativi sbagliati non arrivano ad Asterisk perché il proxy firma
  il digest e respinge le identità altrui. Le «Reti ammesse» si applicano all'IP vero nel proxy.
- **Media**: DTLS-SRTP obbligatorio (`webrtc = yes`), impronta verificata; nessun STUN/TURN esterno.
- **Script**: solo dalla stessa origine, file vendorizzati verificati con SHA-256, nessun host
  esterno nel bundle (§14.2).
- **Log e audit**: §11.9 e §19, mai SDP, numeri, nonce, password.
- **Origine dei messaggi lato client**: lo strato JS non accetta configurazioni da `postMessage` o
  dall'URL; riceve tutto dal WASM.

## 22. TUI

Solo il campo «Telefono nel browser» nel modulo dell'interno (§8.4). Nessuna schermata del telefono
(Ruling 22, come il Ruling 16 del pezzo 11).

## 23. Componenti

**12a**
- `yggdrasil_telephony`: `Extension.webrtc` e `WebRtcDevice` (Debug oscurato), validazione di §8.2,
  `ExtensionPlan.web`, `pjsip_header` con `transport-ws`, `pjsip_extension` con le sezioni `.web`,
  `web_dial_steps` nei siti di §9.4, hint di §9.5.
- `yggdrasil_ari::calls`: `WEB_DEVICE_SUFFIX`, `Device`, `device_of`.
- `yggdrasil-server`: `services::extensions` (accensione, spegnimento, rotazione in `link_user`,
  scollegamento, `purge_one`, `regenerate_sip_password`; avviso di chiusura); `api_v1/extensions.rs`
  (campo, OpenAPI); `events/{extensions,calls,model}.rs` (`devices`, unione per numero);
  `calls/runner.rs`; `cdr/collector.rs`; `ui_calls.rs`; `services::cti` (`browser_enabled`);
  `cti_routes.rs` (`authorize` condivisa, montaggio); modulo nuovo `webrtc/` (`mod.rs`, `sip.rs`,
  `digest.rs`); audit (`webrtc.connect`, `webrtc.refused`).
- `yggdrasil-ui`: campo dell'interno nella pagina degli interni; riga «Telefono» da
  `devices.phone`.
- `yggdrasil-tui`: campo dell'interno.
- `asterisk-build`: `REQUIRED_MODULES` e README.

**12b**
- `crates/yggdrasil-ui/assets/webphone/` (JsSIP, licenza, `VERSION`, `SHA256SUMS`, `webphone.js`);
  `packaging/dev/vendor-jssip.sh`.
- `yggdrasil-ui`: `webphone.rs` (testi, binding, contesto `WebPhone`), `pages/cti.rs`
  (`WebPhoneCard`, «Rispondi», instradamento di «Chiama»), `layout.rs` (`PhoneBar`, contesto),
  `server/cti.rs` (`ui_webrtc_config`, viste), `Cargo.toml` (feature di `web-sys`).
- `yggdrasil-server`: `ui_cti.rs` (`ui_webrtc_config`), `ui.rs` (prefisso `/webphone/`),
  `security/firewall.rs`, `yggdrasil-db::slug` (`webphone` riservato).

## 24. Test Rust

**12a**
- **unitari**: `device_of` (telefono, browser, trunk, slug con trattini, `166.web.web`, `.web` da
  solo); `webrtc::sip::check` (ogni metodo ammesso e non, forme compatte, `From`/`To` altrui,
  `INVITE` iniziale con `12ab`, `*76`, `+39…`, 33 cifre, in-dialog con tag, intestazioni ripetute,
  frame senza riga iniziale, 101 intestazioni); `webrtc::digest` (vettori dell'RFC 2617 con e senza
  `qop`, `auth-int` rifiutato, `algorithm=SHA-256` rifiutato, `uri` diverso dal Request-URI,
  `username` altrui, risposta della stessa lunghezza); generazione (`pjsip.conf` con e senza
  browser, ACL, `webrtc = yes`, niente `mailboxes`, password solo nella sezione auth; `web_dial_steps`
  in ognuno dei siti di §9.4; hint e `sys_agent`; postazione e numero con lettere senza `.web`;
  password non valida → nessuna sezione); `ExtensionStateData` con `devices` e `registered =
  phone || browser`; `refresh` che unisce attività e registrazione dei due endpoint; inventario dei
  `rsplit_once('-')` fuori da `device_of`.
- **`extensions` (MongoDB del pool)**: accensione con password generata, spegnimento, 422 per
  postazione e numero con lettere (in entrambi i versi), rotazione a `link_user`, scollegamento,
  `purge_one` e «Rigenera password SIP», nessuna password nelle risposte v1, nel pannello, nell'audit
  e nel `Debug`.
- **eventi e storico**: canale `PJSIP/acme-166.web-…` nelle viste delle chiamate e nel registro come
  interno 166; `endpoint_changed` di `acme-166.web` che non chiede ricaricamenti e accende
  `devices.browser`; `pjsip_party` del browser.
- **proxy** (`webrtc/` con un finto Asterisk WebSocket nel test, server `tokio-tungstenite` in
  loopback): gli 11 punti di §11.2 con i loro codici e nell'ordine (per esempio Bearer + origine
  estranea → 401, non 403); upgrade con `sip`; inoltro nei due versi; riscrittura del digest
  verificata dal finto Asterisk; violazioni → 1008 e `webrtc.refused`; 1009 su 16 KiB + 1; presa in
  carico 4409 con `webrtc.connect` `replaced: true`; 4401 al logout, 4403 al ruolo tolto, 4410 allo
  spegnimento e al cambio di legame entro 5 s; 1011 con Asterisk spento; le password lette a ogni
  richiesta firmata (rotazione nel mezzo); nessuna password o `nonce` nei log catturati.
- **v1**: inventario delle rotte invariato; OpenAPI con `webrtc` e `devices`; test 200/401/403 della
  risorsa degli interni con il campo.

**12b**
- `ui_webrtc_config`: ogni caso di `Unavailable`, `Ok` senza segreti (la vista serializzata non
  contiene la password), sonda in `ui_server_fn_access`, conteggio di `UI_SERVER_FNS`.
- file statici: SHA-256, `VERSION`, licenza, `Content-Type`, `nosniff`, prefisso nel firewall,
  `webphone` riservato.
- pannello (SSR): `WebPhoneCard` nei suoi stati statici (non disponibile per ogni motivo, spento),
  `PhoneBar` resa e nascosta, riga «Browser»; nessun `<audio`, `<select`, `<input type="range"` nel
  markup della pagina.

Regole: quelle del §22 della spec di 7a; test con `packaging/dev/test.sh` e filtro, nextest, pool
MongoDB, mai in background né in parallelo fra agenti.

## 25. Prova end-to-end: sezione f4n

Su debian-12 e alpine-3.22, in `packaging/test/in-container-test.sh` (lanciata da
`packaging/install-test.sh`), dopo la `f4m` e prima della 17, con **`[f4n]=16c`** in `e2e_select`
(`f4n` fra i nomi noti e nell'elenco in testa allo script). **Dipendenze**: come la f4m chiede solo
la 16c (tenant `acme`, telefoni SIPp, amministratore); non usa dati della f4a né della f4m, ma va
lanciata con la f4a (`E2E_SECTIONS=f4a,f4n`) per la stessa lezione della f4m (da sola, subito dopo
il riavvio, il ricaricamento dopo gli interni può correre col riavvio). Riusa gli aiuti globali
dello script (`check`, `ui_request` se globale, `ast_cli`, attese del ricaricamento) e copia dalla
f4m lo schema di ruoli, utenti e login; non usa i file `/root/f4m-*`. Dati con il prefisso `f4n`
(ruoli, utenti, interni, file `/root/f4n-*`, variabili `f4n_`); interni e porte dei telefoni
`vmphone.py` liberi verificati dal Task 1 di 12a con grep (proposta: tre interni A, B, C con
telefono, come la f4m). `umask 077` a inizio sezione; funzione `f4n_restore` in caso di `FALLITO`.

Client: **`/root/f4n-sip.py`**, scritto nella sezione, sola libreria standard di python3 (come
`f4c-ws.py`): WebSocket (`ws://127.0.0.1:<http_port>/acme/cti/sip`, `direct_http` in loopback,
§11.2 punto 7) con `Sec-WebSocket-Protocol: sip`, cookie e `Origin` da file (modo 600); SIP minimo:
`REGISTER` con sfida e digest calcolato con la password segnaposto `-`, attesa di un `INVITE` e
risposta `180`/`200` con un **SDP WebRTC finto** (profilo `UDP/TLS/RTP/SAVPF`, `a=fingerprint`,
`a=setup:active`, `a=ice-ufrag`/`ice-pwd`, `a=rtcp-mux`, PCMA/PCMU), `ACK`, `BYE`, `INVITE` in
uscita con lo stesso SDP, `486`; scrive ogni messaggio (riga iniziale e intestazioni, corpo solo per
gli SDP ricevuti) in JSONL e la chiusura (codice, motivo; per un'apertura rifiutata stato HTTP e
corpo). **Nessun media**: DTLS e audio non si provano in container (Ruling 25).

### 25.1 Casi di 12a

1. **Preparazione**: ruolo `f4n-scrivania` (solo `WebCti: Scrittura`); utenti `f4n-mario` (legato
   ad A), `f4n-anna` (legata a B), `f4n-luca` (con il ruolo, senza interno); login col cambio della
   password; telefoni su A, B, C.
2. **Configurazione**: `PATCH /api/v1/extensions/A {"webrtc": true}` → 200 e `webrtc: true`; nessuna
   password nella risposta, in `GET`, nell'audit; `pjsip.conf` (0600) con `[acme-A.web]`,
   `webrtc = yes`, `permit = 127.0.0.1/32` e nessun altro `permit`; `ast_cli "pjsip show endpoint
   acme-A.web"` esiste; hint di A con `&PJSIP/acme-A.web`; su una postazione → 422 `webrtc`.
3. **Apertura rifiutata**: senza cookie 401; con Bearer 401; `Origin: https://evil.example` 403;
   senza `sip` 400; `f4n-anna` (B senza browser) 403; `f4n-luca` (senza interno) 403; ruolo senza
   `WebCti` 403; tenant inesistente 404; corpo sempre breve e in italiano.
4. **Registrazione**: mario si registra con la password segnaposto → `200 OK`; `GET
   /ari/endpoints/PJSIP/acme-A.web` (con `ast_cli` o ARI) `online`; WebSocket v1 eventi
   (amministratore) con `extension.state` di A con `devices.browser: true` e `registered: true`
   entro 5 s; `ui_cti_overview` di mario con `devices.browser` vero; voce `webrtc.connect`.
5. **Identità**: `REGISTER` con `From` `acme-B.web` → chiusura 1008 e `webrtc.refused` `identity`;
   `Authorization` con `username` altrui → 1008 `auth`; `REFER` → 1008 `method`; `INVITE` verso
   `12ab` → 1008 `target`; frame di 17 KiB → 1009; nessuna registrazione di B ottenuta.
6. **Chiamata in entrata**: C chiama A → il telefono di A e il client ricevono l'`INVITE`; l'SDP
   verso il client ha `UDP/TLS/RTP/SAVPF`, `a=fingerprint:sha-256`, `a=ice-ufrag`, `a=setup:actpass`,
   solo PCMA/PCMU, nessun video (*nota del 2026-12-14, Task 1 di 12a:* Asterisk 22.11 scrive
   `a=fingerprint:SHA-256` in maiuscolo, il confronto è senza distinzione di maiuscole; il
   `telephone-event` dei DTMF c'è ed è ammesso); il client risponde `200` → il telefono di A riceve `CANCEL`;
   `ui_cti_overview` di mario mostra la chiamata `talking` con C, comandabile; `extension.state` di A
   `busy`; `ui_cti_hold` → `held`; riaggancio dal client (`BYE`); storico di mario con la chiamata
   risposta dall'interno A.
7. **Chiamata in uscita**: il client chiama C (sfida, digest firmato dal proxy) → C squilla e risponde;
   panoramica di mario con la chiamata verso C comandabile; CallerID visto da C = A; `ui_cti_hangup`
   → il client riceve `BYE`.
8. **Non disturbare**: `ui_cti_set_dnd(true)` di mario → C chiama A → **nessun** `INVITE` al client
   né al telefono, la chiamata va alla destinazione di «nessuna risposta»; DND spento.
9. **Ring group**: un ring group `f4n` con A e B → C lo chiama → il client riceve l'`INVITE`; il
   client rifiuta con `486` → il telefono di A continua a squillare.
10. **Presa in carico**: seconda connessione di mario → la prima chiude **4409** entro 2 s;
    `webrtc.connect` con `replaced: true`; la registrazione resta (una sola, della connessione
    nuova).
11. **Rotazione**: «Rigenera password SIP» di A → il testo della sezione auth di `acme-A.web` cambia;
    dopo il ricaricamento il client si registra di nuovo **senza** cambiare nulla (password
    segnaposto).
12. **Chiusure**: spegnimento del campo `webrtc` di A → chiusura **4410** entro 5 s, sezione `.web`
    sparita, `devices.browser` falso; riacceso e riaperto: ruolo tolto → **4403** entro 5 s; ruolo
    ripristinato, logout → **4401** entro 35 s; scollegamento di mario da A → **4410**; dopo ogni
    chiusura l'endpoint `acme-A.web` è `offline` entro 5 s (contatto tolto).
13. **Riservatezza**: la password di `acme-A.web` letta da `pjsip.conf` non compare nel log del
    servizio, nell'audit, nelle risposte v1 e delle server function della sezione, nei JSONL del
    client; nessun `nonce` nel log del servizio.
14. **Pulizia** in ordine inverso, ognuna col suo `check`: ring group, campo `webrtc`, legami, utenti,
    ruoli, telefoni fermati, `/root/f4n-*`.

### 25.2 Casi di 12b

15. **File statici**: `GET /webphone/jssip-<versione>.min.js` → 200, `Content-Type`
    `text/javascript`, `nosniff`, SHA-256 uguale a `SHA256SUMS` del repository; `GET
    /webphone/webphone.js` → 200; raggiungibili anche con la rete in «solo fidate» come `/fonts/`.
16. **Configurazione**: `ui_webrtc_config` di mario (browser acceso) → `ws_path` e `user`
    `acme-A.web`, **nessuna** password nella risposta; di anna → `NotEnabled`; di luca →
    `NoExtension`.
17. **Pagina**: `GET /acme/admin/me/phone` di mario → 200 con la `Card` «Telefono nel browser» e il
    bottone «Attiva il telefono nel browser»; nessun `<audio` nel markup.

## 26. Prova visiva (12b)

Il target `wasm32-unknown-unknown` non è installato e la demo non si modifica: la prova resta
all'utente, con la demo locale (`packaging/dev/run-demo.sh`, 127.0.0.1:8090, che è un contesto
sicuro perché è loopback) o con `yggdrasil.local` in HTTPS, un interno con «Telefono nel browser»
acceso dal pannello e un telefono (o un secondo browser) per chiamare. Elenco da scrivere nel
JOURNAL e in STATE:

1. `Card` «Telefono nel browser» in chiaro e in scuro, nei casi non disponibile (interno senza
   browser, senza interno), spento, collegamento, pronto;
2. attivazione: richiesta del microfono del browser, «Pronto»; permesso negato → `Alert` con
   «Riprova»; nessun microfono;
3. chiamata in entrata: suoneria udibile, telefono fisico e browser che squillano insieme, titolo
   della scheda, «Rispondi» nella `Card` e sulla riga di «Chiamate in corso», audio nei due versi,
   il telefono fisico che smette di squillare; «Rifiuta» che lascia squillare il telefono;
4. in chiamata: durata, «Muto» (l'altro non sente), tastiera DTMF (un IVR o la segreteria `*97` che
   risponde ai tasti), «Attesa» e «Riprendi» dalla riga (musica d'attesa all'altro), trasferimento
   cieco e con consultazione dalla riga, «Riaggancia»;
5. chiamata in uscita dalla composizione, dalla rubrica, dallo storico, dalla segreteria; numero
   occupato e inesistente con i testi giusti; «Chiama» durante una chiamata del browser;
6. cambio di pagina del pannello durante una chiamata: la chiamata continua, la barra del telefono
   compare con i suoi bottoni; chiamata in arrivo mentre si è su un'altra pagina;
7. ricarica della pagina: il telefono si riaccende da solo; suoneria muta fino al primo clic con il
   testo che lo dice;
8. seconda finestra: «Attiva» nella seconda → la prima mostra «passato a un'altra finestra» e «Usa
   questa finestra» funziona senza rimpallo;
9. server fermato e ripartito: `Alert` di riconnessione, poi «Pronto» senza ricaricare; logout da
   un'altra scheda → login;
10. scelta del microfono con due dispositivi (cuffie e microfono del portatile);
11. Firefox e Chrome (o Edge) almeno; Safari se disponibile;
12. scheda Rete: nessuna richiesta a host esterni, gli script `/webphone/` caricati solo dopo
    l'attivazione; nessuna password nei frame del WebSocket `cti/sip` (strumenti del browser).

## 27. Documenti

**12a**: README (sezione «Telefono nel browser» dopo «Web CTI»: cosa fa, chi lo accende, campo
`webrtc`, requisiti: pannello in HTTPS o `localhost`, `behind_proxy` con l'inoltro dell'`Upgrade`
WebSocket anche per `/{tenant}/cti/sip` (esempio nginx accanto a quello degli eventi), porte RTP
raggiungibili dal browser, nessun STUN/TURN, limiti di rete di §9.7; credenziale mai nel browser;
cosa manca fino a 12b); `extension.state.devices` nella sezione degli eventi; `packaging/README`
(`f4n`, come lanciarla con la f4a); `asterisk-build/README.md` (`res_pjsip_transport_websocket`);
JOURNAL, STATE (prossima azione: 12b), roadmap, scomposizione (nota datata); **spec del pezzo 3**
(nota datata: `devices` e `registered = phone || browser`); **spec del pezzo 11** (nota datata nel
§16: punto d'aggancio usato, riga «Telefono» da `devices.phone`).

**12b**: README (uso del telefono nel browser, avvio automatico, una finestra attiva, licenze di
JsSIP e delle dipendenze del bundle); `packaging/README` (`vendor-jssip.sh`, casi 15-17 della f4n);
`packaging/ui/versions.env` (JsSIP fra i file vendorizzati); JOURNAL e STATE con l'elenco della
prova visiva (§26), roadmap (Fase 4: pezzo 12 chiuso), scomposizione (nota di chiusura),
`docs/feature-catalog.md` (riga WebRTC: fatto in Fase 4, solo audio).

## 28. Lasciato a chi costruisce

Disposizione interna dei moduli, nomi delle strutture non fissati qui, scelta fra `wasm_bindgen` e
`js_sys::Reflect` per i binding, posizione del registro delle connessioni SIP in `AppState`, forma
esatta del canale d'avviso per le modifiche dell'interno (§11.8), cadenza esatta della suoneria,
icone, posizione della barra del telefono, testi delle notifiche non elencati in §20 purché brevi e
in italiano, nomi dei test non elencati, forma interna di `/root/f4n-sip.py`.

## 29. Rischi

- **Riconoscimento del dispositivo** (§10): i parser dei canali sono sparsi e un sito dimenticato fa
  sparire il browser dagli eventi o dallo storico, o chiede ricaricamenti a ogni registrazione.
  Mitigazione: funzione unica, inventario dei `rsplit_once('-')`, casi 4, 6 e 7 della f4n, giri
  completi con tutte le 16x (nessun cambio per gli interni senza browser).
- **Dialplan**: `web_dial_steps` tocca i passi del `Dial` di interni, ring group e code. Un errore
  rompe le chiamate di tutti. Mitigazione: nessun testo cambia per gli interni **senza** browser
  (test di generazione che confrontano il testo di oggi), giri completi.
- **Nome con il punto** e **contatto tolto alla chiusura del WebSocket**: comportamenti di Asterisk
  22.11 da provare nel Task 1 di 12a, con i ripieghi scritti (§10.1, §11.8).
- **DTLS e ICE** non provati in container (Ruling 25): un difetto dei media si vede solo nella prova
  visiva. Mitigazione: il Task 1 di 12a prova `webrtc = yes` con l'SDP finto (Asterisk accetta e
  risponde con un SDP DTLS); la prova visiva copre l'audio.
- **Bundle di JsSIP**: forma del pacchetto (nome del file UMD, dipendenze incluse) non verificata
  qui; il Task 1 di 12b la verifica prima di tutto.
- **Reti**: browser fuori dalla LAN con il centralino dietro NAT non funziona senza TURN: detto nel
  README, testo «audio non avviato», backlog.
- **Script del pannello nel layout**: la barra del telefono vive nel layout e deve essere resa dal
  server (nota del pezzo 11 sugli script dei componenti nati nel client).
- **Autoplay**: la suoneria dopo l'avvio automatico può restare muta fino a un clic; detto nella
  `Card`.

## 30. Approcci considerati

### 30.1 Dove passa il SIP

| | Cosa | Contro |
|---|---|---|
| A | `wss` di Asterisk esposto (porta 8089) | porta nuova, secondo certificato, nessuna sessione del pannello |
| **B** | proxy in `yggdrasil` verso `ws` in loopback | un modulo nuovo; Asterisk vede 127.0.0.1 |
| C | `yggdrasil` fa da UA SIP e il browser parla JSON | un UA SIP completo in Rust da scrivere e mantenere |

Scelta: **B**.

### 30.2 Credenziali nel browser

| | Cosa | Contro |
|---|---|---|
| A | password del dispositivo data al browser | credenziale riusabile in memoria, nei profili, nei dump |
| B | password effimera per sessione | ricarica di `pjsip.conf` a ogni attivazione |
| **C** | il proxy firma il digest, il browser ha un segnaposto | il proxy deve leggere `Authorization` (lo analizza comunque per l'identità) |

Scelta: **C**.

### 30.3 Dispositivo

| | Cosa | Contro |
|---|---|---|
| A | stesso endpoint del telefono, contatto in più | `webrtc = yes` è dell'endpoint: imporrebbe DTLS e ICE al telefono |
| **B** | endpoint `{slug}-{n}.web` accanto | ogni parser di canali deve capire `.web` |
| C | interno separato (numero diverso) | non è «stesso numero»: storico, presenza, code separati |

Scelta: **B**.

### 30.4 Libreria

| | Cosa | Contro |
|---|---|---|
| **A** | JsSIP (MIT), bundle UMD | JS di terzi da vendorizzare |
| B | SIP.js (MIT) | pacchetto in moduli ESM senza bundle unico: servirebbe un bundler |
| C | UA SIP nostro in Rust/WASM | settimane di lavoro, compatibilità con Asterisk da scoprire |

Scelta: **A**.

### 30.5 Dividere il pezzo

| | Cosa | Contro |
|---|---|---|
| A | un pezzo solo | 12 task, piano lungo; il lato server, provabile in container, aspetta l'interfaccia che si prova solo a mano |
| **B** | 12a (centralino, proxy, f4n) e 12b (browser, interfaccia, prova visiva) | due merge; fra i due il campo c'è ma nessuna pagina lo usa |

Scelta: **B**.

## 31. Conteggio finale

- Rotte v1 nuove: **0**; risorsa `extensions` con il campo `webrtc`; evento `extension.state` con
  `devices`.
- Rotte interne del pannello nuove: **1** (`GET /{tenant}/cti/sip`, 12a). Prefisso statico nuovo:
  `/webphone/` (12b).
- Pagine nuove: **0**. Server function nuove: **1** (`ui_webrtc_config`, 12b).
- Moduli RBAC: 24 (invariati). Seed ACL **14** (invariato). Migrazioni: nessuna. Collezioni nuove:
  nessuna. Campi nuovi: `extensions.webrtc`, `ExtensionStateData.devices`, `CtiOverview.browser_enabled`.
- Azioni d'audit nuove: 2 (`webrtc.connect`, `webrtc.refused`).
- Task: **7** (12a) + **5** (12b).

## 32. Task dei piani (indicativi)

### 32.1 Pezzo 12a

1. **Ricognizione e prova su Asterisk 22.11** (registro in
   `docs/progress/tasks/2026-12-14-prova-webrtc.md`, spike in `packaging/test/sipp/spike-webrtc/`):
   `transport-ws` e `/ws`; endpoint con il punto nel nome (registrazione, `Dial`, `PJSIP_AOR`, hint,
   nome del canale, ARI); `webrtc = yes` con l'SDP finto (risposta DTLS, ICE, `rtcp-mux`, solo
   G.711); contatto tolto alla chiusura del WebSocket; algoritmo del digest; `Dial` con
   `&PJSIP/….web` non registrato (esito e log); elenco chiuso dei siti di §9.4 e §10.2 con grep e
   codebase-memory; interni e porte liberi per la f4n. Contratti comuni: `WEB_DEVICE_SUFFIX`,
   `Device`, `device_of`, tipi `WebRtcDevice`, testi, costanti dei limiti, `PanelRoute` della rotta
   con corpo «non disponibile».
2. **Modello e configurazione dell'interno**: campo, validazione, rotazione (§8), v1 e OpenAPI,
   pannello, TUI, test con MongoDB. Dopo il Task 1.
3. **Generazione di Asterisk**: `transport-ws`, sezioni `.web`, `web_dial_steps` nei siti, hint,
   `REQUIRED_MODULES`; test di generazione (testo invariato senza browser). Dopo il Task 1, in
   parallelo al 2 (file disgiunti, nessun testcontainer in parallelo).
4. **Riconoscimento e stato**: `device_of` in ogni sito, `devices` negli eventi e nell'OpenAPI,
   storico, chiamate attive, riga «Telefono» della Web CTI, inventario dei parser. Dopo il Task 1.
5. **Proxy**: modulo `webrtc/` (rotta, `authorize` condivisa, analisi, digest, limiti, presa in
   carico, rilettura, audit) e test con il finto Asterisk. Dopo i Task 2 e 4.
6. **Sezione f4n** (casi 1-14) e client `/root/f4n-sip.py`. Dopo i Task 3 e 5.
7. **Giri completi** su debian-12 e alpine-3.22, suite della workspace, documenti di 12a (§27).

### 32.2 Pezzo 12b

1. **Vendoring di JsSIP**: `vendor-jssip.sh`, file in `assets/webphone/`, verifica di bundle,
   licenze e host esterni, prefisso `/webphone/` (servizio, firewall, slug riservato) e test dei
   file.
2. **Strato `webphone.js` e binding**: contratto di §14.3, caricamento di §14.4, contesto `WebPhone`
   nel layout, `ui_webrtc_config` e test. Dopo il Task 1.
3. **Interfaccia**: `WebPhoneCard`, `PhoneBar`, «Rispondi» sulle righe, instradamento di «Chiama»,
   tastiera, microfono, testi; test SSR. Dopo il Task 2; worktree.
4. **f4n casi 15-17**. Dopo il Task 2, in parallelo al 3.
5. **Giri completi**, suite, documenti di 12b, elenco della prova visiva (§26) nel JOURNAL e in
   STATE.

Regole delle memorie del progetto: test solo con `packaging/dev/test.sh` e filtro, `--all` solo a
fine pezzo, mai `cargo test` in background o in parallelo fra agenti, worktree con `target`
proprio, `cargo clean` fra i task oltre la soglia, caselle del piano spuntate a ogni task.

## 33. Review Focus

- **Password**: cercare `webrtc.password`/`WebRtcDevice` in ogni serializzazione (v1, viste del
  pannello, eventi, audit, `Debug`, log, `ui_webrtc_config`): deve comparire solo in `pjsip.conf` e
  nella firma del digest.
- **Proxy**: ordine dei controlli (Bearer prima dell'origine, sessione prima del permesso); `From`
  in forma compatta (`f:`), con nome visualizzato fra virgolette che contiene `sip:altro@`, URI con
  parametri, `To` con tag su un `REGISTER`; `Authorization` duplicata; `uri` del digest diverso dal
  Request-URI; richieste in un frame binario; frame frammentati; un messaggio con due messaggi SIP
  concatenati (deve essere `malformed`).
- **Identità del canale**: ogni sito che divide un nome di canale o di endpoint; il browser che
  compare come «interno 166.web» o fa chiedere un ricaricamento.
- **Dialplan**: testo invariato per gli interni senza browser; `YGG_WEB` vuoto senza registrazione;
  `&` che non raddoppia; ring group con strategia in sequenza (il browser squilla con il suo
  interno, non come membro a parte); code (`sys_agent`) e hint.
- **ACL**: nessun `permit` diverso dal loopback sull'endpoint `.web`, anche con «Reti ammesse» o con
  la cifratura «obbligatoria» e il TLS spento.
- **Chiusure**: 4409 senza rimpallo; 4410 al cambio di legame; connessione verso Asterisk chiusa con
  quella del browser (nessun task che resta).
- **Browser** (12b): script caricati solo all'attivazione; nessuna password nei frame; suoneria che
  si ferma a risposta, rifiuto, `CANCEL`, chiusura; un secondo `INVITE` con risposta `486`;
  `localStorage` senza dati SIP; nessun controllo nativo; i timer fermati all'uscita.

## 34. Criteri di accettazione

### 34.1 Pezzo 12a

1. L'amministratore accende «Telefono nel browser» su un interno da v1, pannello e TUI; postazioni e
   numeri con lettere rifiutati con 422; la credenziale non compare mai fuori da `pjsip.conf`.
2. `pjsip.conf` ha il trasporto `ws` in loopback e, per ogni interno acceso, l'endpoint
   `{slug}-{n}.web` con `webrtc = yes`, ACL solo loopback, G.711; gli interni senza browser hanno lo
   stesso testo di prima.
3. Un client WebSocket con la sessione dell'utente legato si registra attraverso `GET
   /{tenant}/cti/sip` con una password segnaposto; ogni identità o metodo non ammesso chiude con
   1008 e scrive `webrtc.refused`.
4. Il dispositivo squilla insieme al telefono (chiamata diretta, ring group, code), chiama con le
   regole dell'interno, rispetta il non disturbare; le sue chiamate sono chiamate dell'interno negli
   eventi, nel registro, nella Web CTI e nello storico, e si comandano con i comandi del pezzo 5.
5. `extension.state` ha `devices` e `registered = phone || browser` su WebSocket v1, webhook e
   istantanea.
6. Apertura con gli stessi codici e lo stesso ordine del §10.2 del pezzo 11 per i punti comuni;
   chiusure 4401, 4403, 4409, 4410 come §11.8; contatto tolto alla chiusura.
7. f4n (casi 1-14) verde su debian-12 e alpine-3.22; giri completi verdi; suite della workspace
   verde; `cargo fmt` e `clippy -D warnings` puliti; documenti di §27 (12a) aggiornati.

### 34.2 Pezzo 12b

1. JsSIP vendorizzata con lo script, licenza MIT verificata, servita da `/webphone/` dalla stessa
   origine, nessun host esterno.
2. Dalla pagina «Il mio telefono» l'utente attiva il telefono nel browser, risponde, rifiuta,
   chiama, mette il muto, manda DTMF e riaggancia; attesa e trasferimento dalla riga della chiamata.
3. Il telefono continua fra le pagine del pannello e si riaccende da solo dopo una ricarica; una
   sola finestra attiva per utente.
4. Solo componenti rust-ui; nessun controllo nativo; testi solo da §20.
5. Nessuna password SIP nel browser (server function, frame, memoria dello strato JS).
6. f4n casi 15-17 verdi; giri completi verdi; suite verde; `cargo fmt` e `clippy` puliti; documenti
   di §27 (12b); prova visiva fatta o lasciata all'utente con l'elenco di §26.

Nota (2026-12-14, pezzo 12b, PF9): il punto 3 si legge come attuazione del Ruling 2 del piano:
la chiamata non cade al cambio di pagina perché la nuova pagina si apre in **un'altra scheda**
(telefono in specchio) e F5 chiede conferma; senza chiamata il telefono si riaccende da solo dopo
il cambio di pagina. Il pannello naviga ricaricando le pagine (`rel="external"`), quindi il §15.1
alla lettera non si può fare senza un routing nel client.

## 35. Scelte prese in autonomia

1. Ruling: il pezzo si divide in 12a (centralino, proxy, f4n) e 12b (browser, interfaccia, prova
   visiva), con una spec sola e due piani — 12 task superano la soglia di ~10; il lato server si
   prova tutto in container e non deve aspettare un'interfaccia che si prova solo a mano — costo: fra
   i due merge il campo `webrtc` esiste senza una pagina che lo usi (detto nel README).
2. Ruling: dispositivo WebRTC come endpoint separato `{slug}-{n}.web`, con `.` come separatore e una
   funzione unica `device_of` per tutti i parser — `webrtc = yes` è un'impostazione dell'endpoint e
   non si può dare al telefono; il punto non esiste negli identificatori né negli slug — costo: tutti
   i siti che dividono nomi di canale cambiano (rischio di regressione sulle 16x), ripiego `~web` se
   Asterisk rifiuta il punto.
3. Ruling: il proxy firma il digest al posto del browser, che ha una password segnaposto — nessuna
   credenziale SIP nel browser, nessuna ricarica di Asterisk per sessione, rotazione trasparente; il
   proxy analizza già i messaggi per imporre l'identità — costo: il proxy capisce il digest (solo MD5,
   `qop=auth`); se Asterisk passasse a un altro algoritmo andrebbe esteso.
4. Ruling: `res_pjsip_transport_websocket` aggiunto a `REQUIRED_MODULES` senza ricostruire Asterisk —
   il modulo è già nel tarball di oggi; l'elenco protegge le build future — costo: il controllo della
   build non gira fino alla prossima build di Asterisk.
5. Ruling: endpoint `.web` con ACL solo loopback e «Reti ammesse» applicate dal proxy sull'IP del
   browser — il dispositivo si usa solo attraverso la sessione del pannello; l'ACL di Asterisk
   vedrebbe sempre 127.0.0.1 — costo: le «Reti ammesse» del browser dipendono da `ClientAddr` (e dai
   `trusted_proxies` in `behind_proxy`).
6. Ruling: niente telefono nel browser per le postazioni condivise e per gli interni con lettere nel
   numero — la postazione è un telefono fisico di più persone; le parti delle chiamate in Stasis sono
   solo numeri di sole cifre — costo: un interno con lettere non avrà il browser (422 chiaro).
7. Ruling: il browser non occupa un posto di `max_devices` e non segue la cifratura dell'interno — ha
   un aor suo ed è sempre cifrato (HTTPS e DTLS) — costo: un interno «obbligatoria» con il TLS spento
   (chiuso per i telefoni) resta raggiungibile dal browser, che però è cifrato.
8. Ruling: una sola connessione SIP attiva per utente, con presa in carico (4409) e senza
   riconnessione automatica dopo la presa — `max_contacts = 1` e una finestra che ruba la
   registrazione in silenzio sarebbero peggio; una finestra dimenticata non blocca — costo: due
   finestre aperte si contendono il telefono, l'utente sceglie con «Usa questa finestra».
9. Ruling: dal browser solo `REGISTER`, `INVITE`, `ACK`, `BYE`, `CANCEL`; attesa e trasferimento con i
   comandi del pezzo 5; con il telefono nel browser pronto, «Chiama» parte dal browser — una sola
   strada per i comandi (quella con le guardie e l'audit), nessun `REFER` da filtrare nel dialplan —
   costo: l'attesa non è un re-INVITE SIP e un client di terzi non potrebbe usare il proxy.
10. Ruling: una chiamata per volta nel browser (`486` alla seconda) — la Web CTI comanda la
    chiamata dalla riga; l'avviso di chiamata chiede un'interfaccia in più — costo: mentre è in
    chiamata dal browser la seconda chiamata squilla solo sul telefono fisico (o va in segreteria).
11. Ruling: certificato DTLS autogenerato da Asterisk (`dtls_auto_generate_cert`) — il browser
    verifica l'impronta dell'SDP, che arriva su HTTPS; nessun certificato da gestire — costo:
    nessuno di sicurezza; un cambio a ogni avvio di Asterisk, invisibile.
12. Ruling: solo G.711 (`alaw,ulaw`) verso il browser — come i telefoni, nessuna transcodifica;
    `codec_opus` non è libero — costo: 64 kbit/s e niente correzione degli errori di Opus su reti
    cattive.
13. Ruling: nessun `rtp.conf`, nessun STUN/TURN in questo pezzo — browser e centralino che si
    raggiungono coprono LAN, VPN e centralino pubblico; nessun host esterno contattato — costo: un
    centralino dietro NAT con browser remoti non ha audio (backlog della Fase 11: indirizzo pubblico
    dei media, TURN).
14. Ruling: il proxy accetta solo richieste arrivate in TLS o da loopback (403 «Serve il pannello in
    HTTPS.») — WebRTC vuole comunque un contesto sicuro; il loopback copre `localhost` e la prova
    d'installazione in `direct_http` — costo: `direct_http` su un indirizzo di rete non ha il
    telefono nel browser.
15. Ruling: `rtp_timeout = 30` sull'endpoint del browser — un browser chiuso senza `BYE` libera il
    canale presto; il browser manda RTP continuo — costo: un'interruzione di rete oltre 30 s chiude la
    chiamata.
16. Ruling: paging e citofono non fanno squillare il browser — risponderebbe da solo con il microfono
    aperto in una scheda del browser — costo: chi ha solo il browser non riceve gli annunci.
17. Ruling: `extension.state.devices { phone, browser }` e `registered = phone || browser` —
    «registrato» resta coerente con `status` (`offline` solo senza dispositivi) e il dettaglio è
    additivo — costo: un integratore che leggeva `registered` come «telefono fisico» vede `true` con
    il solo browser (detto nella nota del pezzo 3 e nel README).
18. Ruling: nessun campo del dispositivo nello storico — il CDR è dell'interno e lo storico personale
    non cambia — costo: non si sa se una chiamata è stata risposta dal browser o dal telefono
    (backlog).
19. Ruling: JsSIP (MIT) vendorizzata con `vendor-jssip.sh`, servita da `/webphone/` — bundle UMD
    pronto senza Node né bundler, come Scalar; nessuna CDN — costo: una libreria JS di terzi da
    aggiornare a mano; uno strato `webphone.js` nostro da mantenere.
20. Ruling: il telefono vive nel layout del tenant con una barra resa dal server, e si accende solo da
    «Il mio telefono» — un softphone che muore al cambio di pagina non serve; la barra resa dal server
    evita il difetto degli script dei componenti nati nel client — costo: il layout carica il contesto
    per chi ha `WebCti` e una ricarica della pagina chiude la connessione (riaccensione automatica).
21. Ruling: suoneria sintetizzata con Web Audio — nessun file audio da vendorizzare né licenza —
    costo: un suono semplice, non personalizzabile.
22. Ruling: nessuna schermata della TUI per il telefono, solo il campo dell'interno — la TUI è la
    console di chi amministra; il campo è configurazione e segue «API, pannello e TUI» — costo:
    nessuno.
23. Ruling: nessun modulo RBAC nuovo: `WebCti: Scrittura` più il campo `webrtc` dell'interno — due
    chiavi esistenti bastano (chi usa la pagina, quali interni); seed e migrazioni invariati — costo:
    non si può dare la Web CTI senza poter usare il browser su un interno acceso (l'amministratore
    spegne il campo).
24. Ruling: due azioni d'audit (`webrtc.connect`, `webrtc.refused`) e nessuna voce per chiusure,
    registrazioni e chiamate — chi ha aperto un telefono nel browser e da dove, e i tentativi di
    manomissione, sono i fatti che servono; le chiamate hanno lo storico — costo: con una rete
    instabile più voci `webrtc.connect` al giorno per utente.
25. Ruling: la f4n prova il segnale (registrazione, squillo, risposta, chiamata, chiusure) con un
    client SIP a sola libreria standard e un SDP WebRTC finto, senza DTLS né audio — nessun pacchetto
    nuovo nelle immagini, nessun browser in container — costo: i media si provano solo nella prova
    visiva dell'utente.
26. Ruling: nessuna ADR — nessun servizio esterno, il proxy è una rotta interna come quelle del
    pezzo 11, la libreria è un file statico come Scalar — costo: se il proxy crescesse verso un UA
    SIP completo, servirebbe un'ADR allora.
