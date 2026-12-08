# SIP su TLS e SRTP (Fase 3, pezzo 4) — spec

Data: 2026-12-05. Catalogo: §1, riga «EndPoint Manager», e §9, riga «Firewall module»
(`docs/feature-catalog.md`; il catalogo non ha una riga propria per TLS e SRTP); roadmap Fase 3, pezzo 4 (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`, «Pezzo 4», e i suoi Ruling 2 e 6).
Parte da `develop` a `794d0bf` (pezzo 3 unito), branch `feat/phase3-sip-tls`.

L'utente ha chiesto di procedere in autonomia. Tutte le scelte che le fonti non fissano sono del
progettista: sono segnate **[scelta mia]** nel testo e raccolte nell'ultima sezione nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`, perché l'utente possa rivederle. Vale il
principio fissato nel pezzo 4 della Fase 2: ogni comportamento che varia da un'installazione
all'altra è un'opzione, con un valore predefinito sensato.

Le chiavi dei produttori per TLS e SRTP vengono dalla documentazione pubblica nota al
progettista e non sono ancora confermate: sono segnate **[ASSUNZIONE]** e il Task 1 del piano
le verifica (§22) prima di costruire, con un esempio registrato per produttore. Lo stesso vale
per i comportamenti di Asterisk 22.11 e di pjproject che la documentazione non chiarisce
(ricarica del certificato, obbligo del trasporto, formato del `security.log` su TLS).

## 1. Perché

Il provisioning dei pezzi 1-3 porta la password SIP al telefono in HTTPS, ma poi il telefono la
usa su UDP o TCP in chiaro: chi ascolta la rete vede il digest a ogni REGISTER (attaccabile a
dizionario), i numeri chiamati e, nell'RTP, le conversazioni. Per un telefono di un lavoratore
remoto su Internet, o per un trunk verso un operatore che offre TLS, il canale cifrato è un
requisito, non un'opzione. La spec del pezzo 7 della Fase 2 ha rinviato TLS e SRTP alla Fase 3
(«appartengono alla Fase 3, cioè provisioning e telefoni»), e la scomposizione li mette qui,
prima del TFTP e del Plug-and-Play, perché i canali in chiaro del pezzo 5 devono già sapere che
una configurazione cifrata non si serve in chiaro.

Kalliope e FreePBX offrono entrambi SIP su TLS con SRTP (SDES) per interno e per trunk: è il
riferimento del pezzo.

## 2. Obiettivi

1. **Trasporto SIP TLS** su `0.0.0.0:5061`, acceso e spento dalla piattaforma, con il
   certificato del pannello (`direct_tls`) o con uno dedicato indicato in `config.toml`.
2. **Ricarica del certificato al rinnovo**, senza riavviare il servizio: controllo periodico dei
   file sorgente, validazione, installazione per Asterisk e ricarica; ricarica manuale dal
   pannello. Lo stesso controllo ricarica il certificato del listener HTTPS di `direct_tls`.
3. **Cifratura per interno**, opzione «Cifratura»: `nessuna` (predefinita), `preferita` (TLS e
   SRTP quando il telefono li usa), `obbligatoria` (solo TLS e solo SRTP).
4. **Telefoni**: i generatori dei sei produttori scrivono TLS, porta 5061 e SRTP sulle linee che
   lo richiedono; il trasporto del telefono accetta anche `tls`.
5. **Nessuna configurazione cifrata in chiaro**: un file con linee TLS o SRTP non si serve mai
   in HTTP, nemmeno con l'eccezione `allow_plain_http` della piattaforma; la regola è una
   funzione del dominio che il pezzo 5 (TFTP) riusa.
6. **ACL, «Reti ammesse» e rilevamento** valgono anche per il trasporto TLS, con test.
7. **Trunk su TLS facoltativo**, con verifica del certificato dell'operatore e SRTP facoltativo.
8. **`check-security`** con il controllo 16 «SIP cifrato»: certificato, scadenza, nomi, chiave,
   coerenza.
9. **Gestione completa** da REST, pannello web (solo componenti rust-ui) e TUI, con audit.
10. **Prova end-to-end** (sezione 16r) su debian-12 e alpine-3.22.

## 3. Non obiettivi (questo pezzo)

- **DTLS-SRTP e WebRTC**: Fase 4 (Web CTI), Ruling 3 della scomposizione. Qui solo SDES.
- **Certificato client dei telefoni (mTLS)** e verifica del certificato del telefono: il
  telefono si autentica con la password, come oggi **[scelta mia]**.
- **Caricamento di CA proprie sui telefoni** (citato dal pezzo 3 come compito di questo pezzo):
  i telefoni verificano il certificato con le CA di fabbrica, quindi serve un certificato di una
  CA pubblica, come per il provisioning (pezzo 1). Backlog della Fase 11 **[scelta mia]**.
- **Caricamento della chiave privata dal pannello o dalla REST**: la chiave sta in un file sul
  server, come quella del pannello **[scelta mia]**.
- **ACME (Let's Encrypt) nel prodotto**: il rinnovo resta a certbot o a un altro strumento
  esterno; il prodotto ricarica i file rinnovati. Backlog della Fase 11 **[scelta mia]**.
- **Porta TLS configurabile** e **TLS su IPv6**: 5061 fissa e solo IPv4, come i trasporti
  UDP e TCP di oggi **[scelta mia]**.
- **TCP per i trunk**: il trunk resta UDP o diventa TLS.
- **TFTP e PnP**: pezzo 5 (usa la regola dell'obiettivo 5).

## 4. Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **Una configurazione cifrata servita in chiaro**: un file con la password di una linea TLS o
  SRTP che esce in HTTP, per qualunque eccezione (`allow_plain_http`, rete fidata, anteprima).
- **Un interno «obbligatoria» che telefona in chiaro**: una chiamata da o verso quell'interno
  con il segnale su UDP/TCP o con l'RTP non cifrato tra telefono e PBX.
- **Un rinnovo rotto che spegne il TLS**: un certificato nuovo scaduto, con la chiave sbagliata,
  illeggibile o troncato non sostituisce quello in servizio; Asterisk continua a servire il
  certificato buono e l'errore si vede nel pannello e in `check-security`.
- **La chiave privata fuori posto**: nei log, nell'audit, in una risposta REST, nell'HTML, nel
  backup o in un file leggibile da altri utenti.
- **Il TLS come porta laterale**: un IP bloccato, fuori da «solo fidate» o fuori dalle «Reti
  ammesse» di un interno che si registra su 5061; tentativi di password su TLS che non contano
  per il rilevamento.
- **Configurazione e file che cambiano senza cifratura**: con il TLS spento e nessun interno
  cifrato, `pjsip.conf`, `extensions.conf` e i file dei telefoni restano identici byte per byte
  a quelli di oggi (test e snapshot esistenti invariati).
- **Uno stato incoerente silenzioso**: TLS spento con interni, telefoni o trunk che lo
  richiedono, senza un rifiuto o un errore visibile.
- **Un `PUT` che toglie la cifratura** perché il client non conosce il campo nuovo (la lezione
  del pezzo 1).

## 5. Stato attuale (da cui si parte)

Verificato sul codice il 2026-12-05, branch `develop` a `794d0bf`.

- **Configurazione di Asterisk** (`crates/yggdrasil-telephony/src/config_gen.rs`).
  - `pjsip_header()`: `[global]` con `endpoint_identifier_order = line,username,ip`,
    `[transport-udp]` e `[transport-tcp]` su `0.0.0.0:5060`; nessun TLS.
  - `pjsip_extension()`: endpoint, auth e aor dell'interno; `direct_media = no`,
    `rtp_symmetric`, `force_rport`, `rewrite_contact`, nessuna riga `transport` né
    `media_encryption`; le righe ACL delle «Reti ammesse» da
    `config_gen_security::extension_acl_lines`.
  - `pjsip_trunk()`: registration, auth, aor `contact = sip:host:port`, endpoint con
    `identify_by = ip`; nessun trasporto esplicito.
  - `ExtensionPlan::endpoint_context`: context della classe o della postazione
    (`tenant-{slug}-desk_{numero}`).
  - Scrittura atomica in `config_dir` (`pjsip.conf` `0600`); il supervisore ricarica
    `res_pjsip.so` e gli altri `RELOAD_MODULES` via ARI, con ripiego sul riavvio
    (`crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`).
  - `modules.conf` con `autoload = yes`; la build di Asterisk
    (`asterisk-build/container-build.sh`) usa `install_prereq` e porta libsrtp2 (lo smoke test
    ha già dovuto copiare i plugin NSS perché `res_srtp` si inizializzi). `res_srtp` **non** è
    in `REQUIRED_MODULES`.
- **Sicurezza** (Fase 2, pezzo 7).
  - `config_gen_security.rs`: `[ygg-firewall] type = acl` globale (blocchi, reti bloccate,
    «solo fidate»), righe `deny`/`permit` dentro l'endpoint per le «Reti ammesse».
  - `security/seclog.rs`: legge `security.log` di Asterisk; l'IP viene dall'ultimo
    `RemoteAddress` (`IPV4/UDP/1.2.3.4/5060`), il trasporto è letto e ignorato.
  - `security/detector.rs`: regole `sip_password`, `sip_scan` ecc.; `security/check.rs`:
    controlli fino al 15 «Firmware».
- **Certificato del pannello** (`config.rs`, `serve.rs`, `tls.rs`).
  - `Mode::DirectTls { https_port, cert_path, key_path }` in `config.toml`; il certificato si
    carica una volta all'avvio con `RustlsConfig::from_pem_file`, senza ricarica.
  - In `behind_proxy` il certificato sta nel proxy; in `direct_http` non c'è.
  - Nessun ACME, nessun certificato autofirmato generato dal prodotto.
- **Provisioning** (pezzi 1-3).
  - `Transport { Udp, Tcp }` in `provisioning/catalog.rs`, per telefono (`Phone.transport`);
    `LineAccount.transport` per linea, oggi uguale per tutte; `SIP_PORT = 5060` in
    `server/provisioning/profile.rs`.
  - Generatori: Yealink `account.N.sip_server.1.transport_type` (0/1), Snom `user_host` e
    `user_outbound` con `;transport=tcp`, Grandstream valore di trasporto per account (0/1),
    Fanvil `<Transport>` (0/1), Poly `reg.N.server.1.transport` (`UDPOnly`/`TCPOnly`), Gigaset
    `SipProvider.0.TransportProtocol` (1/2) per tutto il telefono.
  - `http.rs`: passo 1, lo schema `Http` è rifiutato con 403 «Provisioning solo in HTTPS» salvo
    `allow_plain_http` della piattaforma e IP fidato; `RefusedFetch { at, ip }` su `Phone`;
    avvisi del telefono in `services/phones.rs::PhoneWarning`.
  - `PlatformProvisioning { public_url, sip_host, allow_plain_http }` in `platform_config`.
- **Dati.** `Extension` (`allowed_networks`, nessun campo di cifratura); `Trunk` (`host`,
  `port`, `auth_mode`, nessun trasporto). Migrazioni del tenant fino alla 15.
- **UI.** Testi in `crates/yggdrasil-ui/src/*.rs`; i messaggi che arrivano al browser devono
  stare in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Guardia
  `crates/yggdrasil-ui/tests/no_raw_controls.rs`.
- **Prova.** `packaging/test/in-container-test.sh`: la 16o prepara `direct_tls` con una CA
  locale e un certificato per `PBX_IP` (`/etc/yggdrasil/prova-16o`); 16p e 16q girano dentro la
  16o. I container SIPp usano `sip-tester` 3.6.1 di Debian 12 e python3; la CA del test è
  installata nell'archivio di sistema del container del PBX.
- **Dipendenze.** `rustls` 0.23, `axum-server` con `tls-rustls`, `rcgen` (sviluppo);
  `x509-parser` 0.18.1 è nel `Cargo.lock` solo come dipendenza indiretta.

## 6. Approcci considerati

### 6.1 Da dove viene il certificato

1. **Caricato dal pannello** (PEM di certificato e chiave nel DB o nel `data_dir`): comodo, ma la
   chiave passa dal browser e dalla REST, finisce nel backup e il rinnovo richiede un nuovo
   caricamento a mano ogni 60-90 giorni.
2. **Percorsi in `config.toml`**, come il certificato del pannello: la chiave non lascia mai il
   disco del server, certbot (o un altro strumento) la rinnova da solo e il prodotto la
   ricarica. Serve la shell di root per configurarlo.
3. **Generato dal prodotto (autofirmato)**: i firmware recenti di Yealink e Snom rifiutano un
   certificato autofirmato (pezzo 1), e senza caricare CA sui telefoni (§3) non serve.

**Scelta: 2 [scelta mia]**, con la regola: sezione `[sip_tls]` con `cert_path` e `key_path` →
certificato dedicato; altrimenti, in `direct_tls`, il certificato del pannello; altrimenti
nessuno (il TLS non si può accendere). Il pannello mostra la fonte e i dati pubblici.

### 6.2 Come Asterisk prende il certificato nuovo

1. **Riavvio di Asterisk**: sicuro, ma fa cadere le chiamate.
2. **Ricarica di `res_pjsip` con `allow_reload = yes`** sul trasporto TLS: pjsip ricrea il
   trasporto solo se la sua configurazione cambia. Se i file hanno un nome che contiene
   l'impronta del certificato (`sip-<impronta>.crt`), un rinnovo cambia il testo di
   `pjsip.conf` e la ricarica ricrea il trasporto.
3. **Stesso nome dei file e ricarica**: pjsip non vede il cambiamento (configurazione uguale) e
   continua a usare il certificato vecchio **[ASSUNZIONE]**.

**Scelta: 2 [scelta mia]**, se il Task 1 conferma che la ricarica ricrea il trasporto senza far
cadere le chiamate UDP e TCP in corso. Se il Task 1 trova che la ricarica non basta o fa cadere
le chiamate, il certificato nuovo si installa e si applica con il riavvio di Asterisk alla
rigenerazione notturna delle 03:00 (`nightly.rs`) o subito con «Ricarica ora» e una conferma
che avvisa della caduta delle chiamate; il Task 1 scrive quale delle due vale nei «Vincoli».

### 6.3 Come si obbliga il TLS per un interno

Asterisk non ha un'opzione dell'endpoint che rifiuti una REGISTER arrivata su UDP o TCP
**[ASSUNZIONE]**: `transport` dell'endpoint vale per le richieste in uscita, l'ACL non guarda il
trasporto.
1. **Nativo**, se il Task 1 trova un'opzione di Asterisk 22.11 che rifiuta la REGISTER o
   l'INVITE di un endpoint fuori da un trasporto sicuro: la si usa.
2. **Controllo nel dialplan**: l'endpoint di un interno «obbligatoria» entra in un context di
   guardia che rifiuta la chiamata se `CHANNEL(pjsip,secure)` non è 1, poi prosegue nel context
   di sempre; le chiamate verso l'interno escono con `transport = transport-tls` e solo SRTP
   (`media_encryption = sdes`, non ottimistica), quindi un telefono registrato in chiaro non le
   riceve. La REGISTER in chiaro riesce, ma il telefono non chiama né riceve.
3. **Reazione**: il server guarda i contatti registrati e cancella quelli non TLS. Serve una
   lettura dei contatti che oggi non c'è (AMI spento) e lascia una finestra.

**Scelta: 1 se il Task 1 lo trova, altrimenti 2 [scelta mia]**. L'SRTP obbligatorio è nativo
(`media_encryption = sdes` senza `media_encryption_optimistic`): un'offerta senza `a=crypto`
riceve 488 **[ASSUNZIONE]**.

### 6.4 SRTP: SDES o DTLS

SDES (`a=crypto` nell'SDP) è quello che i telefoni fissi dei sei produttori supportano e ha
senso solo su un segnale TLS (le chiavi viaggiano nell'SDP). DTLS-SRTP è WebRTC (Fase 4).
**Scelta: SDES**, e la cifratura `preferita` o `obbligatoria` richiede sempre il TLS sulla linea.

## 7. Modello dati

### 7.1 `config.toml`: sezione nuova `[sip_tls]` (facoltativa)

```toml
[sip_tls]
cert_path = "/etc/yggdrasil/sip/fullchain.pem"
key_path = "/etc/yggdrasil/sip/privkey.pem"
```

Entrambi o nessuno (altrimenti errore di configurazione all'avvio, con il messaggio di
`ServerConfigError`). `deny_unknown_fields`. La sezione non accende il TLS: dice solo da dove
viene il certificato.

### 7.2 `platform_config`, documento nuovo `_id: "sip_tls"` (DB di controllo)

| Campo | Tipo | Note |
|---|---|---|
| `enabled` | bool | assente = spento |
| `updated_at`, `updated_by` | data, stringa | ultima accensione o spegnimento |
| `active` | oggetto o null | certificato installato: `fingerprint` (SHA-256 del DER, esadecimale), `short` (prime 16 cifre), `source` (`panel` \| `dedicated`), `subject`, `issuer`, `sans` (elenco), `not_before`, `not_after`, `installed_at` |
| `last_error` | oggetto o null | `{at, message}` dell'ultimo tentativo fallito (messaggio senza contenuto dei file) |

Mai la chiave né il PEM. Il documento è nel backup del DB di controllo (`platform_config` è già
incluso); dopo un ripristino su un'altra macchina i file mancano e il gestore li reinstalla dalla
fonte all'avvio (§8.3).

### 7.3 Interni: campo nuovo `encryption`

`"nessuna"` (predefinito) \| `"preferita"` \| `"obbligatoria"`, valori serde in italiano come
nella scomposizione **[scelta mia]**. `#[serde(default)]` sul documento; nell'input REST è
facoltativo: assente = tiene il valore salvato.

### 7.4 Trunk: campi nuovi `transport` ed `encryption`

- `transport`: `"udp"` (predefinito) \| `"tls"`.
- `encryption`: come gli interni; `preferita` e `obbligatoria` richiedono `transport = "tls"`.
- Entrambi facoltativi nell'input (assente = tiene il valore salvato). Cambiare il trasporto di
  un trunk `ip` non chiede una nuova approvazione: host e porta, che l'approvazione guarda,
  restano quelli **[scelta mia]**.

### 7.5 Telefoni

- `Transport` guadagna `Tls` (`"tls"`): trasporto scelto per il telefono.
- `RefusedFetch` guadagna `reason: Option<RefusedReason>` con `RefusedReason::PlainHttp` (il 403
  di oggi, `None` nei documenti vecchi) e `RefusedReason::SecureConfigOverHttp` (§11).
- Catalogo: `ModelInfo.secure_sip: bool` (TLS e SRTP supportati), `true` salvo i modelli che il
  Task 1 trova senza supporto.

### 7.6 Migrazioni e backup

- **Tenant, migrazione 16**: scrive `encryption: "nessuna"` sugli interni senza il campo, e
  `transport: "udp"`, `encryption: "nessuna"` sui trunk senza i campi. Down: toglie i tre campi
  e riporta a `"udp"` i telefoni con `transport: "tls"`. Nessun indice.
- **Controllo**: nessuna migrazione (documento assente = spento).
- **Backup**: nessuna collezione nuova; i file installati per Asterisk (`<config_dir>/tls/`)
  non entrano nel backup (si rigenerano dalla fonte). Il test
  `every_collection_is_classified_exactly_once` resta verde senza modifiche.
- **Ripristino di un tenant** con interni, telefoni o trunk cifrati su una piattaforma con il
  TLS spento: il ripristino riesce, il risultato porta l'avviso «Il tenant usa il SIP cifrato ma
  la piattaforma lo ha spento», la generazione degrada (§9.4) e `check-security` dà errore
  **[scelta mia]**.

## 8. Trasporto TLS e certificato

### 8.1 Fonte

`SipTlsSource` risolta all'avvio da `config.toml` (§6.1): `Dedicated { cert_path, key_path }`,
`Panel { cert_path, key_path }` (solo in `direct_tls`) o `None`. Non cambia senza riavvio del
servizio.

### 8.2 Validazione di una coppia

Una coppia si installa solo se:
1. i due file si leggono (al massimo 1 MiB ciascuno) e sono PEM;
2. il primo certificato è il foglio, la catena segue (facoltativa); `x509-parser` legge
   soggetto, emittente, SAN e date;
3. la chiave (PKCS#8, RSA o EC) corrisponde alla chiave pubblica del foglio (metodo scelto dal
   Task 1: `rustls::sign::CertifiedKey::keys_match` o confronto dell'SPKI);
4. `not_before ≤ ora < not_after`;
5. il foglio ha almeno un SAN DNS o IP (i telefoni non guardano il CN) **[scelta mia]**.

Un errore produce un messaggio in italiano senza contenuto dei file (per esempio «La chiave non
corrisponde al certificato», «Certificato scaduto il …»), scritto in `last_error`, nel log
(`warn`) e mostrato dal pannello.

### 8.3 Installazione e ricarica

- Cartella `<config_dir>/tls/` (`0700`), file `sip-<short>.crt` e `sip-<short>.key` (`0600`),
  scritti in modo atomico. Restano la coppia attiva e la precedente; le altre si cancellano dopo
  una ricarica riuscita.
- **Quando si controlla**: all'avvio, ogni 10 minuti (SHA-256 dei due file sorgente, nessuna
  lettura se `mtime` e dimensione non cambiano), all'accensione e con «Ricarica ora»
  **[scelta mia]**.
- **Se la coppia sorgente è cambiata**: validazione (§8.2); se buona, installazione, `active`
  aggiornato, rigenerazione e ricarica con `regenerate_and_reload` (§6.2); audit
  `sip_tls.cert_changed` (attore «sistema» se automatico). Se cattiva, `last_error` e nulla
  cambia per Asterisk.
- **Listener HTTPS di `direct_tls`**: con la fonte `Panel`, la stessa coppia validata ricarica
  anche il `RustlsConfig` del pannello (`reload_from_pem_file`), anche con il TLS SIP spento
  **[scelta mia]**.
- Un solo controllo alla volta (mutex); il controllo non blocca la rotta pubblica né le pagine.
- `SipTlsShared` in `AppState`: fonte, ultimo stato letto, mutex, intervallo (sostituibile nei
  test).

### 8.4 Accensione e spegnimento

- **Accensione** (`PUT /platform/sip-tls {"enabled": true}`): 422 senza fonte («Nessun
  certificato per il SIP cifrato: configura `[sip_tls]` o usa `direct_tls`») o con una coppia non
  valida (messaggio di §8.2). Altrimenti installazione, `enabled = true`, rigenerazione e ricarica.
- **Spegnimento**: 409 se un tenant attivo o sospeso ha interni con cifratura diversa da
  `nessuna`, telefoni con trasporto `tls` o trunk `tls`, con i conteggi per tenant
  (`{"references": [{"tenant": "acme", "extensions": 2, "phones": 1, "trunks": 0}]}`).
  Altrimenti `enabled = false`, rigenerazione senza la sezione TLS e ricarica; la cartella
  `tls/` resta **[scelta mia]**.
- Se il Task 1 trova che aggiungere o togliere un trasporto richiede il riavvio di Asterisk,
  accensione e spegnimento lo chiedono in modo esplicito: la REST vuole `"restart": true` (409
  «Serve il riavvio di Asterisk: le chiamate in corso cadono» senza), il pannello mostra un
  AlertDialog.

### 8.5 Sezione di `pjsip.conf`

Con `enabled` e una coppia installata, dopo `[transport-tcp]`:

```
[transport-tls]
type = transport
protocol = tls
bind = 0.0.0.0:5061
cert_file = <config_dir>/tls/sip-<short>.crt
priv_key_file = <config_dir>/tls/sip-<short>.key
method = <dal Task 1: TLS 1.2 come minimo, 1.3 se disponibile>
verify_client = no
verify_server = yes
ca_list_file = <archivio delle CA di sistema>
allow_reload = yes
```

- `ca_list_file`: il primo che esiste fra `/etc/ssl/certs/ca-certificates.crt`,
  `/etc/pki/tls/certs/ca-bundle.crt`, `/etc/ssl/cert.pem`, `/etc/ssl/ca-bundle.pem` (lo stesso
  elenco del test e della tabella di `asterisk-build/README.md`). Senza archivio la riga manca,
  i trunk TLS si saltano con un `warn` e `check-security` dà errore (§19).
- Senza `enabled` o senza coppia: nessuna sezione, e `pjsip.conf` è identico a oggi.
- `res_srtp` entra in `REQUIRED_MODULES` di `asterisk-build/container-build.sh` come guardia per
  le build future. Se il Task 1 trova che l'artefatto attuale non ha `res_srtp` o il TLS di
  pjproject, ci si ferma e si chiede: serve una build e una firma nuova di Asterisk.

## 9. Cifratura per interno

### 9.1 Valori

| Valore | Segnale | Media | Telefoni |
|---|---|---|---|
| `nessuna` | come il trasporto del telefono | RTP | come oggi |
| `preferita` | il telefono provisionato usa TLS; Asterisk accetta anche UDP/TCP | SRTP se offerto, altrimenti RTP | TLS, SRTP facoltativo |
| `obbligatoria` | solo TLS | solo SRTP | TLS, SRTP obbligatorio |

«Obbligatoria» vale per il tratto fra telefono e PBX: una chiamata verso un interno `nessuna` o
verso un trunk in chiaro è permessa, e l'altro tratto resta in chiaro **[scelta mia]**.

### 9.2 Endpoint

- `nessuna`: righe di oggi, nessuna aggiunta.
- `preferita`: `media_encryption = sdes`, `media_encryption_optimistic = yes`.
- `obbligatoria`: `media_encryption = sdes`, `transport = transport-tls`, e l'obbligo sul segnale
  (§9.3).

### 9.3 Obbligo sul segnale (`obbligatoria`)

Secondo l'esito del Task 1 (§6.3):
- **nativo**: le righe che il Task 1 indica;
- **altrimenti**: `context` dell'endpoint = context di guardia del tenant
  `tenant-{slug}-sys_secure` (`sys_` come gli altri context di sistema: `tenant-{slug}-secure`
  coinciderebbe con il context principale del tenant `{slug}-secure`), con `set_var = YGG_SECURE_CTX=<context di sempre>` (classe o
  postazione); la guardia, per ogni numero composto, chiude con `Hangup(58)` se
  `${CHANNEL(pjsip,secure)}` non è 1 e altrimenti fa `Goto(${YGG_SECURE_CTX},${EXTEN},1)`. Le
  postazioni e le classi di servizio funzionano come prima dietro la guardia (test del Task 3).
  La forma esatta del pattern (che copra `*`, `#` e `+`) la fissa il Task 1.

### 9.4 Regole di coerenza

- Salvare `preferita` o `obbligatoria` con il TLS della piattaforma spento: 422 «Il SIP cifrato
  non è attivo sulla piattaforma».
- Salvare `preferita` o `obbligatoria` su un interno usato da un telefono di un modello senza
  `secure_sip`: 422 con il MAC del telefono.
- **Degrado** (stato incoerente dopo un ripristino o una modifica fuori dal prodotto): con il TLS
  spento la generazione scrive gli interni `preferita` come `nessuna` e chiude gli interni
  `obbligatoria` (endpoint senza `auth` né `aors`, quindi non registrabili: REGISTER e INVITE
  ricevono 401 o 403, mai ammessi), con un `warn` per tenant; mai un interno `obbligatoria` in
  chiaro **[scelta mia]**.

## 10. Telefoni

### 10.1 Linea effettiva

Per ogni linea, in `server/provisioning/profile.rs`:
- trasporto = `tls` se l'interno della linea ha cifratura diversa da `nessuna`, altrimenti il
  trasporto del telefono **[scelta mia]**;
- porta = 5061 con `tls`, 5060 altrimenti (costante `SIP_TLS_PORT`);
- SRTP = `Off` (`nessuna`), `Optional` (`preferita`), `Mandatory` (`obbligatoria`).

`LineAccount` guadagna `port: u16` e `srtp: Srtp`; `PhoneProfile.sip_port` resta per i
produttori con un solo valore di porta. Per i produttori con trasporto o SRTP per telefono
(Gigaset, Poly se il Task 1 lo conferma) vale la linea più stretta: `tls` se una linea è `tls`,
SRTP obbligatorio se una linea lo è, altrimenti facoltativo se una lo è **[scelta mia]**.

Regole al salvataggio del telefono:
- trasporto `tls` con il TLS spento → 422;
- modello senza `secure_sip` con trasporto `tls` o con una linea cifrata → 422 «Questo modello
  non supporta il SIP cifrato».

### 10.2 Chiavi per produttore

Tutte **[ASSUNZIONE]**, da confermare nel Task 1 con un esempio registrato:

| Produttore | Trasporto TLS | Porta | SRTP |
|---|---|---|---|
| Yealink | `account.N.sip_server.1.transport_type = 2` | `account.N.sip_server.1.port = 5061` | `account.N.srtp_encryption` = 0/1/2 (spento/facoltativo/obbligatorio) |
| Snom | `user_host` e `user_outbound` con `host:5061;transport=tls` | nel valore | `user_srtp` on/off, `user_savp` off/optional/mandatory |
| Grandstream | valore di trasporto dell'account = 2 (TLS) | nel server `host:5061` | P-value SRTP dell'account (0/1/2) |
| Fanvil | `<Transport>` del valore TLS (2 o 3) | `<RegisterPort>5061` | elemento SRTP della linea |
| Poly | `reg.N.server.1.transport = TLS` | `reg.N.server.1.port = 5061` | `reg.N.srtp.enable/offer/require` o `sec.srtp.*` per telefono |
| Gigaset | `SipProvider.0.TransportProtocol` del valore TLS | porte del provider 5061 | parametro SRTP del provider |

- **Verifica del certificato del server sul telefono**: i generatori non scrivono mai chiavi che
  disattivano la verifica («accetta qualunque certificato»). Il Task 1 annota il comportamento
  predefinito di ogni produttore e se serve una chiave per attivarla; se serve, si scrive
  **[scelta mia]**.
- Con tutte le linee `nessuna` e il trasporto `udp`/`tcp`, il file di un telefono mai cifrato è
  identico a oggi (snapshot esistenti invariati). Un telefono che ha ricevuto almeno una volta un
  file con TLS o SRTP (`Phone.secure_provisioned`, messo dal provisioning e mai tolto) riceve
  invece i valori espliciti di «spento» (SRTP 0/off, su Snom `user_outbound` con
  `;transport=udp`): il telefono tiene i valori provisionati che il file non riscrive.
- Variabili dei file personalizzati (pezzo 3, §8.3): `lines[i].transport` accetta `tls`; nuove
  `lines[i].port` e `lines[i].srtp` (`off`, `optional`, `mandatory`). Documentate nel pannello.

### 10.3 Nome del server

Il telefono verifica che il certificato copra l'host SIP del file (`sip_host` del tenant o della
piattaforma). Il pannello del telefono e `check-security` avvisano se nessun SAN del certificato
attivo copre l'host (un IP vale solo come SAN IP) **[scelta mia]**.

## 11. Provisioning in chiaro

- Funzione del dominio `PhoneProfile::needs_secure_channel() -> bool`: vero se una linea ha
  trasporto `tls` o SRTP diverso da `Off`.
- In `http.rs`, dopo aver costruito il profilo di un file con MAC (cioè dopo token, tenant,
  reti e telefono): se lo schema è `Http` (quindi è passato per `allow_plain_http` e IP fidato)
  e `needs_secure_channel()`, risposta 403 «Configurazione cifrata: solo in HTTPS»
  (`SECURE_CONFIG_REFUSED`), nessun evento `prov_scan`, nessun limitatore (il telefono è noto),
  `last_refused` con `reason = SecureConfigOverHttp`, `warn` nel log con tenant e MAC
  **[scelta mia]**.
- Vale anche per il secondo file Poly (`<mac>-yggdrasil.cfg`) e per i file personalizzati. I
  file comuni e i firmware restano serviti come oggi (nessuna password).
- Avviso nuovo del telefono `cifrato_rifiutato_in_chiaro` finché `last_refused.reason` è quello
  e non c'è uno scaricamento HTTPS più recente.
- L'anteprima non cambia (è dietro la sessione, in HTTPS o sulla rete locale del pannello).
- Il pezzo 5 usa `needs_secure_channel()` per il TFTP: è la sua unica dipendenza da qui.

## 12. Trunk su TLS

- `transport = "tls"`: registration con `transport = transport-tls` e `server_uri`/`client_uri`
  con `;transport=tls`; aor `contact = sip:host:port;transport=tls`; endpoint con
  `transport = transport-tls`. Porta: quella del trunk (il pannello propone 5061 quando si sceglie
  TLS).
- Verifica del certificato dell'operatore: `verify_server = yes` con l'archivio di sistema; se il
  Task 1 trova che pjsip non controlla il nome dell'host, si documenta come limite.
- `encryption` come per gli interni (§9.2), sull'endpoint del trunk. Con `obbligatoria` vale anche
  l'obbligo sul segnale in entrata (§9.3): `transport` vale solo per l'uscita e l'identificazione è
  per IP, quindi ogni ramo del context `from-trunk-{slug}-{trunk}` (non `h`) comincia con la
  verifica di `${CHANNEL(pjsip,secure)}` e fuori da TLS chiude con `Hangup(58)` (488).
- Regole: `tls` con il TLS spento → 422; `preferita`/`obbligatoria` senza `tls` → 422.
- Identificazione per IP (`identify`) invariata: il provider arriva dallo stesso IP.
- **Degrado**: con il TLS spento o senza archivio delle CA, i trunk `tls` si saltano con un `warn`
  (come un host non risolto) e compaiono in `check-security`.

## 13. Sicurezza

- **ACL**: `[ygg-firewall]` e le righe `deny`/`permit` dell'endpoint valgono per ogni trasporto
  **[ASSUNZIONE]**; il Task 1 lo prova su 5061 (blocco, «solo fidate», «Reti ammesse») e i test
  di generazione lo fissano. Nessuna riga nuova.
- **Rilevamento**: `seclog.rs` già ignora il trasporto; il Task 1 registra una riga vera con
  `IPV4/TLS/…` e diventa un test di `parse_security_line`. Le regole `sip_password` e
  `sip_scan` contano anche i tentativi su TLS.
- **Limite dichiarato**: un handshake TLS fallito (scanner che non arriva al SIP) non è nel
  `security.log` e non conta per il rilevamento **[scelta mia]**.
- **Chiave privata**: letta solo dal gestore del certificato, scritta solo in
  `<config_dir>/tls/` (`0600`), mai in log, audit, REST, HTML, eventi o backup; `Debug` a mano su
  ogni tipo che porta il PEM della chiave (`SipTlsPair`), con test `…_debug_hides_key`.
- **Permessi delle sorgenti**: `check-security` avvisa se il file della chiave sorgente è
  leggibile da altri (`o+r`).
- **Servizio senza privilegi**: 5061 non è una porta privilegiata; `packaging/yggdrasil.service`,
  lo script OpenRC e `install.sh` non cambiano. Il servizio legge le sorgenti con i suoi
  permessi: la documentazione spiega come darglieli (gruppo `yggdrasil`, hook di certbot).

## 14. REST

### 14.1 Tenant

| Metodo e percorso | Permesso | Novità |
|---|---|---|
| `GET /{slug}/extensions[/{n}]` | `Extensions: Lettura` | campo `encryption` |
| `POST`/`PUT /{slug}/extensions[/{n}]` | `Extensions: Scrittura` | `encryption` facoltativo (assente = tiene); 422 di §9.4 |
| `GET /{slug}/trunks[/{nome}]` | come oggi | `transport`, `encryption` |
| `POST`/`PUT /{slug}/trunks[/{nome}]` | come oggi | facoltativi (assente = tiene); 422 di §12 |
| `GET`/`POST`/`PUT /{slug}/phones[/{mac}]` | `Phones` come oggi | `transport` accetta `tls`; 422 di §10.1; dettaglio con `lines[].transport`, `lines[].srtp` effettivi e l'avviso `cifrato_rifiutato_in_chiaro` o `certificato_non_copre_host` |

Nessuna rotta nuova per il tenant: la disponibilità del TLS (`tls_available`) arriva nelle viste
dei form web e TUI e nei messaggi 422 **[scelta mia]**.

### 14.2 Piattaforma

Sessione di piattaforma (`authenticate_platform_admin`) e `require_client_addr`, come
`/platform/provisioning`.

| Metodo e percorso | Note |
|---|---|
| `GET /platform/sip-tls` | `{enabled, source: "panel"\|"dedicated"\|null, active, last_error, next_check, ca_bundle: bool, references}` |
| `PUT /platform/sip-tls` | `{enabled, restart?}`; 200, 409 (riferimenti o riavvio), 422 |
| `POST /platform/sip-tls/reload` | controllo e ricarica subito; 200 con lo stato, 422 con l'errore della coppia |

## 15. ACL

Nessun modulo nuovo: la cifratura dell'interno sta nel modulo dell'interno (`Extensions`), quella
del trunk nel modulo dei trunk, il trasporto del telefono in `Phones` **[scelta mia]**. Il TLS
della piattaforma è solo della piattaforma. Il seed resta alla versione 7.

## 16. Web (solo componenti rust-ui, a tutta larghezza)

- **Piattaforma, pagina nuova «SIP cifrato»** (`/platform/admin/sip-tls`, nella navigazione di
  piattaforma) **[scelta mia]**: Card con lo stato (Badge «Attivo»/«Spento»), fonte, soggetto,
  SAN, emittente, scadenza con i giorni rimasti (Badge di avviso sotto i 21), impronta breve,
  ultimo controllo e ultimo errore (Alert); Switch per accendere e spegnere con AlertDialog
  (riferimenti del 409, avviso di riavvio se serve); Button «Ricarica ora»; toast Sonner con
  l'esito. Senza fonte, Alert con le istruzioni di `config.toml` e lo Switch disabilitato.
- **Interno**: RadioGroup «Cifratura» (Nessuna, Preferita, Obbligatoria) con la spiegazione di
  ognuna; disabilitato con una nota quando il TLS è spento; colonna «Cifratura» con Badge nella
  Data Grid degli interni.
- **Trunk**: Select «Trasporto» (UDP, TLS) e RadioGroup «Cifratura»; la porta passa a 5061 quando
  si sceglie TLS e la porta era 5060.
- **Telefono**: Select «Trasporto» con «TLS»; nel dettaglio, per linea, trasporto, porta e SRTP
  effettivi; gli avvisi nuovi come Alert.
- Testi in `crates/yggdrasil-ui/src/security.rs` (sezione nuova «SIP cifrato») e in
  `crates/yggdrasil-ui/src/phones.rs`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES`.
- Screenshot chiaro e scuro, a 1440 e a 390.

## 17. TUI

- Piattaforma: vista «SIP cifrato» con lo stato, accensione e spegnimento con conferma,
  «Ricarica ora».
- Form dell'interno: campo «Cifratura»; form del trunk: «Trasporto» e «Cifratura»; form del
  telefono: «TLS» fra i trasporti; dettaglio del telefono con i valori effettivi.
- Operazioni nuove del canale: `sip_tls_get`, `sip_tls_set`, `sip_tls_reload` (sessione di
  piattaforma); i campi nuovi passano dalle operazioni esistenti degli interni, dei trunk e dei
  telefoni, con gli stessi servizi, permessi e messaggi della REST.

## 18. Audit

- Piattaforma: `sip_tls.enable`, `sip_tls.disable`, `sip_tls.reload` (manuale),
  `sip_tls.cert_changed` (con impronta breve e scadenza; attore «sistema» se automatico). I
  rinnovi falliti vanno nel log e in `last_error`, non nell'audit **[scelta mia]**.
- Tenant: le azioni esistenti di interni, trunk e telefoni portano i campi nuovi; nessuna azione
  nuova.

## 19. `check-security`: controllo 16 «SIP cifrato»

- `ok` se il TLS è spento e nessun tenant lo usa, oppure se tutto è in ordine.
- **Errore**:
  - TLS acceso con la coppia sorgente illeggibile, non valida o scaduta;
  - TLS acceso con il certificato installato scaduto;
  - un tenant usa la cifratura (interni, telefoni, trunk) con il TLS spento;
  - trunk TLS senza archivio delle CA.
- **Avviso**:
  - scadenza entro 21 giorni;
  - la sorgente è cambiata e la ricarica è fallita (`last_error` più recente di `installed_at`);
  - nessun SAN copre l'host SIP della piattaforma o di un tenant con telefoni TLS;
  - chiave sorgente leggibile da altri (`o+r`) o cartella `tls/` con permessi diversi da `0700`;
  - `allow_plain_http` acceso mentre esistono telefoni con linee cifrate (riceveranno 403 in
    HTTP).

## 20. Documenti

- `README.md` e `packaging/README.md`: «SIP cifrato» (fonte del certificato, `[sip_tls]`,
  permessi delle sorgenti e hook di certbot, ricarica, porta 5061 da aprire nel firewall
  dell'host, cifratura per interno e per trunk, telefoni e verifica del nome, regola
  dell'HTTP in chiaro, limiti: niente CA sui telefoni, niente DTLS, handshake falliti non
  rilevati).
- `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

## 21. Prova end-to-end: sezione 16r

Nuova sezione `16r` in `packaging/test/in-container-test.sh`, su **debian-12** e
**alpine-3.22**, dopo la pulizia della 16q e prima della «16p (seguito)»: riusa la
configurazione `direct_tls` della 16o, la CA locale e il certificato per `PBX_IP`, `prov-ca` e
`prov-get`. Interni nuovi 185 (`obbligatoria`), 186 (`preferita`), 187 (`nessuna`) e tre telefoni
nuovi (Yealink T54W, Snom D785, Grandstream GRP2614) con MAC propri; il Task 10 verifica che
numeri e MAC siano liberi **[scelta mia]**. Lo strumento per REGISTER e INVITE su TLS (SIPp con
`-t l1` o un telefono python3 con `ssl`) e per l'SRTP lo sceglie il Task 1.

**Casi.**
1. **Accensione.** `PUT /platform/sip-tls` senza fonte dedicata usa il certificato del pannello:
   200, `source = "panel"`, `active.fingerprint` uguale a quella di `openssl x509 -fingerprint
   -sha256` del certificato della 16o; file `0600` in `tls/` `0700`; `pjsip.conf` ha
   `[transport-tls]`.
2. **Handshake.** Dal container SIPp `openssl s_client -connect PBX_IP:5061 -verify_return_error`
   con la CA del test riesce e mostra lo stesso certificato; con `-tls1_1` fallisce.
3. **Validazioni.** `encryption: "obbligatoria"` prima dell'accensione: 422 (caso eseguito prima
   del caso 1); telefono con trasporto `tls` e TLS spento: 422; trunk `preferita` su UDP: 422;
   `PUT` dell'interno senza `encryption` tiene il valore.
4. **185 obbligatoria.** REGISTER su TLS: 200. Chiamata da 185 su TLS con `a=crypto`: risposta
   con `RTP/SAVP` e `a=crypto`. Chiamata da 185 su TLS senza `a=crypto`: 488. REGISTER e INVITE da
   185 su UDP: secondo il Task 1 rifiutati, oppure REGISTER accettata e INVITE chiuso dalla
   guardia; una chiamata verso 185 registrato su UDP non arriva al telefono in chiaro.
5. **186 preferita.** Chiamata su UDP senza crypto: riesce in RTP; su TLS con crypto: `RTP/SAVP`.
6. **187 nessuna.** Su TLS senza crypto riesce in `RTP/AVP`; il file del suo telefono non cambia.
7. **File dei telefoni.** Yealink di 185: trasporto 2, porta 5061, SRTP 2; Snom di 186:
   `;transport=tls` e SRTP facoltativo; Grandstream di 187: identico allo SHA-256 della
   preparazione. Le credenziali scaricate registrano su TLS (caso 4).
8. **Niente in chiaro.** Con `allow_plain_http` e l'IP del container SIPp fidato (come nella
   16o): il file del telefono di 185 in `http://` → 403 «Configurazione cifrata: solo in HTTPS»,
   nessun evento `prov_scan`; il file del telefono di 187 → 200; il dettaglio del telefono di 185
   ha `cifrato_rifiutato_in_chiaro`; il secondo file Poly (se c'è un Poly in 16r) segue la stessa
   regola.
9. **ACL e reti.** Blocco manuale `sip` dell'IP SIPp: REGISTER su TLS → 401 o 403, mai ammessa;
   tolto, 200. «Reti ammesse» di 185 senza la rete del test: 401 o 403 su TLS; ripristinate, 200.
10. **Rilevamento.** Cinque REGISTER su TLS con la password sbagliata dal container alternativo:
    evento `sip_password` con l'IP giusto e blocco secondo la regola; tolto il blocco.
11. **Rinnovo.** Un certificato nuovo per `PBX_IP` dalla stessa CA al posto della sorgente;
    `POST /platform/sip-tls/reload`: l'handshake mostra il seriale nuovo, `active` cambia,
    `sip_tls.cert_changed` nell'audit, una chiamata UDP in corso (SIPp) non cade (se il Task 1
    ha scelto la ricarica) e 185 si registra di nuovo su TLS; il pannello HTTPS mostra il
    certificato nuovo.
12. **Rinnovo rotto.** Sorgente con la chiave di un altro certificato, poi con un certificato
    scaduto: `reload` → 422 con il messaggio, l'handshake mostra ancora il certificato buono,
    `last_error` valorizzato, `check-security` con l'errore; ripristinata, `ok`.
13. **Trunk TLS.** Un UAS SIPp su TLS nel container del provider, con un certificato per
    `SIPP_PROVIDER_IP` della CA del test; trunk `ip` approvato con `transport: "tls"`: una
    chiamata in uscita arriva all'UAS su TLS; con un certificato del provider di un'altra CA la
    chiamata fallisce (verifica del server).
14. **Spegnimento.** Con 185, 186, il telefono `tls` e il trunk TLS: 409 con i riferimenti; tolti
    tutti, 200 e 5061 chiusa (handshake fallito), `pjsip.conf` senza `[transport-tls]`. Un interno
    `obbligatoria` chiuso dal degrado (§9.4) riceve 401 o 403 a REGISTER e INVITE, mai ammesso.
15. **Permessi.** `Extensions: Lettura` non cambia la cifratura (403); un utente del tenant su
    `/platform/sip-tls` riceve 401 o 403.
16. **Pannello.** `/platform/admin/sip-tls`, il form dell'interno e del trunk rispondono 200 con i
    testi attesi; l'HTML non contiene la chiave.
17. **TUI.** `yggdrasil tui --raw` con `sip_tls_get` dà il JSON atteso.
18. **`check-security`.** Controllo 16 `ok`; con un certificato che scade fra 10 giorni un
    avviso; ripristinato, `ok`.
19. **Backup.** Un backup manuale contiene `encryption` degli interni e `platform_config/sip_tls`,
    non contiene la cartella `tls/` né la chiave.
20. **Segreti e audit.** Nel log del servizio, in `audit_log`, in `platform_audit`, nelle
    risposte REST e nel backup non compaiono le righe del PEM della chiave né le password di
    185-187; compaiono `sip_tls.enable`, `sip_tls.reload`, `sip_tls.cert_changed`,
    `sip_tls.disable`.

Limite dichiarato: nessun telefono fisico; l'SRTP si prova con lo strumento scelto dal Task 1
(se misura solo la negoziazione SDP, lo dice il documento).

## 22. Task 1: verifiche prima di costruire

Su un container con l'Asterisk 22.11 della release (come `packaging/test/sipp/spike-security`),
con una cartella nuova `packaging/test/sipp/spike-tls/`, e dalla documentazione ufficiale dei
produttori. Ogni risposta con l'evidenza (fonte, comando, uscita) nel documento
`docs/progress/tasks/2026-12-05-prova-sip-tls.md`; dove la documentazione tace, **[ASSUNZIONE]**.

1. **Asterisk e build**: `res_srtp` e il TLS di pjproject ci sono nell'artefatto attuale
   (`module show like srtp`, `pjsip show transports`); valore di `method` per TLS 1.2 minimo con
   1.3 permesso; `verify_server` controlla anche il nome dell'host?
2. **Ricarica**: con `allow_reload = yes` e il nome dei file che cambia, `module reload
   res_pjsip.so` presenta il certificato nuovo? Cadono le chiamate UDP/TCP in corso, le
   registrazioni TLS? Aggiungere e togliere `[transport-tls]` con una ricarica funziona o serve
   il riavvio?
3. **Obbligo del trasporto**: esiste un'opzione nativa che rifiuta REGISTER o INVITE fuori da TLS
   per un endpoint? `CHANNEL(pjsip,secure)` nella guardia; una chiamata verso un endpoint con
   `transport = transport-tls` registrato su UDP; pattern della guardia per `*`, `#`, `+`.
4. **SRTP**: `media_encryption = sdes` non ottimistico rifiuta un'offerta senza crypto con 488?
   Asterisk accetta SDES su UDP? `media_encryption_optimistic = yes` offre crypto in uscita e
   accetta RTP in entrata?
5. **ACL e rilevamento su TLS**: `[ygg-firewall]`, «solo fidate» e le righe dell'endpoint su
   5061; riga vera di `security.log` per password sbagliata su TLS (`RemoteAddress` con `TLS`).
6. **Telefoni**, per ognuno dei sei produttori e con un fixture registrato in
   `crates/yggdrasil-telephony/tests/fixtures/provisioning/tls/`: chiavi del trasporto TLS,
   della porta e dell'SRTP (tabella §10.2); SRTP per linea o per telefono; comportamento
   predefinito della verifica del certificato del server e chiave per attivarla; modelli del
   catalogo senza TLS o SRTP (per `secure_sip`).
7. **Strumenti della prova**: SIPp 3.6.1 di Debian 12 ha il TLS (`-t l1`, `-tls_cert`) e
   l'SRTP? Altrimenti un telefono python3 con `ssl` per REGISTER e INVITE, e per l'SRTP
   `python3-pylibsrtp` o il limite dichiarato.
8. **Rust**: `x509-parser` 0.18.1 (data di pubblicazione più vecchia di due settimane, feature
   minime) e il metodo di confronto fra chiave e certificato; `RustlsConfig::reload_from_pem_file`
   in `axum-server`.

Una risposta che contraddice questa spec va scritta in fondo al documento sotto «Vincoli per i
task successivi», con la correzione e il task che la applica.

## 23. Lasciato a chi costruisce

- La forma esatta dei tipi Rust, purché rispetti i nomi e i valori JSON delle §7 e §14.
- La disposizione delle pagine, nei limiti dei componenti rust-ui.
- I messaggi d'errore, purché in italiano, senza segreti e in `MANAGE_MESSAGES` quelli del web.
- Il pattern della guardia (§9.3) e il valore di `method` (§8.5), secondo il Task 1.

## 24. Scelte prese in autonomia

1. Ruling: certificato da file indicati in `config.toml` (`[sip_tls]`) o, in `direct_tls`, quello
   del pannello; nessun caricamento della chiave dal pannello — la chiave non lascia il disco,
   certbot rinnova da solo e il prodotto ricarica — costo: configurarlo richiede la shell di root
   e in `behind_proxy` serve sempre la sezione `[sip_tls]`.
2. Ruling: la sezione `[sip_tls]` dice solo la fonte; accensione e spegnimento stanno in
   `platform_config/sip_tls` e nel pannello — la fonte è una scelta dell'host, l'uso una scelta
   dell'amministratore di piattaforma — costo: due posti da guardare, spiegati nel pannello.
3. Ruling: ricarica senza riavvio con `allow_reload = yes` e file con l'impronta nel nome; ripiego
   sul riavvio notturno o confermato se il Task 1 lo smentisce — pjsip ricrea il trasporto solo
   se la configurazione cambia — costo: se il Task 1 trova che la ricarica fa cadere le
   chiamate, il rinnovo aspetta la notte.
4. Ruling: controllo delle sorgenti ogni 10 minuti, all'avvio e con «Ricarica ora» — un rinnovo
   di certbot si applica presto senza `inotify` né segnali — costo: fino a 10 minuti con il
   certificato vecchio.
5. Ruling: lo stesso controllo ricarica anche il listener HTTPS di `direct_tls` — è la stessa
   coppia e oggi il pannello tiene il certificato vecchio fino al riavvio — costo: un cambiamento
   in `serve.rs` fuori dal SIP stretto.
6. Ruling: una coppia nuova si installa solo se valida (PEM, chiave corrispondente, date, almeno
   un SAN); altrimenti resta quella in servizio — un rinnovo rotto non deve spegnere i telefoni —
   costo: un certificato senza SAN (solo CN) è rifiutato.
7. Ruling: cifratura per interno con tre valori `nessuna`/`preferita`/`obbligatoria`, valori
   serde in italiano — è il testo della scomposizione — costo: valori italiani accanto a
   `udp`/`tls` inglesi nel JSON.
8. Ruling: SRTP solo SDES, nessun DTLS — è quello dei telefoni fissi; DTLS è WebRTC (Fase 4) —
   costo: nessuno per i telefoni del catalogo.
9. Ruling: `preferita` e `obbligatoria` richiedono il TLS della piattaforma — SDES su UDP
   espone le chiavi nell'SDP — costo: senza certificato nessuna cifratura, nemmeno parziale.
10. Ruling: obbligo del segnale con un'opzione nativa se il Task 1 la trova, altrimenti guardia
    nel dialplan su `CHANNEL(pjsip,secure)` più `transport = transport-tls` e SRTP non
    ottimistico — nessun canale in chiaro arriva a un dialplan o a un telefono — costo: un
    telefono «obbligatoria» registrato su UDP risulta registrato ma non chiama né riceve.
11. Ruling: «obbligatoria» copre il tratto telefono-PBX, non la chiamata intera — l'altro lato
    può essere un interno o un operatore in chiaro e bloccarlo renderebbe l'interno inutile —
    costo: chi si aspetta la cifratura da capo a capo deve rendere cifrati anche gli altri lati.
12. Ruling: la cifratura dell'interno impone TLS sulla linea del telefono, anche se il telefono
    ha `udp` — «i template scelgono TLS e SRTP quando l'interno lo richiede» — costo: il
    trasporto mostrato nel form del telefono non è quello di ogni linea (il dettaglio mostra
    quello effettivo).
13. Ruling: per i produttori con trasporto o SRTP per telefono vale la linea più stretta — una
    linea cifrata non può scendere al livello di un'altra — costo: una linea `nessuna` sullo
    stesso Gigaset o Poly usa TLS e magari SRTP.
14. Ruling: una configurazione con linee cifrate non si serve mai in HTTP, nemmeno con
    `allow_plain_http`; 403 senza evento né limitatore, `last_refused` con il motivo — è la
    regola della scomposizione, e il telefono è noto, non un attacco — costo: un telefono vecchio
    che sa solo HTTP non può avere linee cifrate.
15. Ruling: nessuna CA propria sui telefoni, nessun certificato autofirmato generato — i
    telefoni verificano con le CA di fabbrica, come per il provisioning — costo: serve un
    certificato di una CA pubblica con il nome dell'host SIP.
16. Ruling: i generatori non disattivano mai la verifica del certificato sul telefono — sarebbe
    un TLS senza autenticazione del server — costo: un installatore con un certificato privato
    deve toccare il telefono a mano o usare un file personalizzato.
17. Ruling: porta 5061 fissa e solo IPv4 — come 5060 oggi; una porta configurabile tocca
    telefoni, controlli e prove — costo: chi vuole 443 o IPv6 aspetta la Fase 11.
18. Ruling: spegnere il TLS è rifiutato (409) finché un tenant lo usa; dopo un ripristino
    incoerente la generazione degrada chiudendo gli interni `obbligatoria` — mai un interno
    obbligatorio in chiaro, mai uno stato incoerente silenzioso — costo: un interno
    `obbligatoria` resta fuori servizio finché qualcuno riaccende il TLS o cambia l'interno.
19. Ruling: trunk con `transport` `udp`/`tls` (niente TCP) e la stessa `encryption` degli
    interni; cambiare il trasporto non chiede una nuova approvazione — host e porta non cambiano
    e TCP non è chiesto — costo: un operatore solo TCP aspetta il backlog.
20. Ruling: verifica del certificato dell'operatore sempre attiva con l'archivio delle CA di
    sistema; un trunk TLS senza archivio si salta — un TLS senza verifica protegge poco —
    costo: un operatore con una CA privata non funziona su TLS in questo pezzo.
21. Ruling: un trunk TLS richiede il TLS della piattaforma acceso — pjsip usa lo stesso
    trasporto per uscire e ascoltare — costo: per un trunk TLS serve un certificato anche se
    nessun telefono lo usa.
22. Ruling: nessun modulo ACL nuovo: cifratura nei moduli `Extensions`, `Trunks` e `Phones`; TLS
    di piattaforma solo per la piattaforma — chi gestisce l'interno ne gestisce la sicurezza —
    costo: nessuno.
23. Ruling: nessuna rotta REST nuova per il tenant; `tls_available` nelle viste dei form —
    meno superficie — costo: un client REST scopre lo stato solo dal 422.
24. Ruling: pagina di piattaforma nuova «SIP cifrato» invece di una scheda in «Sicurezza» o
    «Provisioning» — tocca telefoni e trunk insieme e ha un suo ciclo (rinnovo) — costo: una
    voce in più nella navigazione di piattaforma.
25. Ruling: controllo 16 di `check-security` con errori (certificato non valido o scaduto,
    tenant cifrati con il TLS spento, trunk TLS senza CA) e avvisi (scadenza a 21 giorni, nomi,
    permessi, HTTP in chiaro) — un certificato scaduto ferma tutti i telefoni TLS — costo
    nullo.
26. Ruling: i rinnovi falliti vanno nel log e in `last_error`, non nell'audit; i rinnovi
    riusciti sì — l'audit registra i cambiamenti, non i tentativi ripetuti ogni 10 minuti —
    costo: la storia dei fallimenti sta solo nel log.
27. Ruling: handshake TLS falliti fuori dal rilevamento — Asterisk non li scrive nel
    `security.log` — costo: uno scanner TLS che non manda SIP non si blocca.
28. Ruling: migrazione 16 che scrive i valori predefiniti, invece di contare solo su
    `serde(default)` — come la migrazione 7 dei trunk, i documenti diventano espliciti per i
    filtri e il backup — costo: una migrazione in più.
29. Ruling: `res_srtp` in `REQUIRED_MODULES` come guardia; se l'artefatto attuale non ha SRTP o
    TLS ci si ferma e si chiede — una nuova build firmata di Asterisk è un cambiamento grosso —
    costo: il pezzo si ferma al Task 1 in quel caso.
30. Ruling: `x509-parser` 0.18.1 come dipendenza diretta del server — è già nel `Cargo.lock`
    (indiretta) e rustls non espone SAN e date — costo: una dipendenza diretta in più.
31. Ruling: prova 16r con interni e telefoni propri (185-187), dentro la configurazione
    `direct_tls` della 16o — riusa CA e certificato senza toccare i telefoni di 16o-16q — costo:
    la 16r dipende dalla 16o.
32. Ruling: nessuna ADR nuova — TLS e SRTP stanno dentro le ADR esistenti (Asterisk 22 compilato,
    binario unico, servizio senza privilegi) — costo: se il Task 1 trova che serve una nuova
    build di Asterisk, ci si ferma e si chiede (kickoff §16).
