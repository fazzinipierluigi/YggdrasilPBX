# Prova della sicurezza (Fase 2, pezzo 7, Task 1)

Data: 2026-12-01. Spec: `docs/superpowers/specs/2026-12-01-phase2-security-design.md`.
Piano: `docs/superpowers/plans/2026-12-01-phase2-security.md`, Task 1 (cancello del piano).
Prova: `packaging/test/sipp/spike-security/run.sh` (esiti in `out/`, ignorata da git).

## Esito in breve

| Caso | Comportamento | Verdetto |
|---|---|---|
| 1 | ACL globale `[ygg-firewall] type = acl` con `deny` sull'IP di un telefono | **FUNZIONA**: REGISTER e INVITE, UDP e TCP, ricevono **403** subito, senza sfida; un altro IP riceve la sfida 401 e si registra |
| 2 | Ordine delle regole, IPv4 e IPv6 | **FUNZIONA**: vince l'ultima regola che combacia; generare in ordine di prefisso crescente è corretto |
| 3 | Reload di `res_pjsip.so` via ARI con una chiamata collegata | **FUNZIONA**: la chiamata resta su, il terzo IP è rifiutato subito dopo |
| 4 | ACL con 2000 `deny` di `/32` | **FUNZIONA**: reload in 7–15 ms (criterio: meno di 1 s), nessuna chiamata caduta |
| 5 | ACL per endpoint (`deny`/`permit` nella sezione dell'endpoint) | **FUNZIONA CON AVVERTENZA**: risposta **401**, non 403, anche con la password giusta; evento `FailedACL` con `ACLName="not_match_endpoint_acl"`, due per tentativo |
| 6 | Log di sicurezza `security.log => security` | **FUNZIONA CON AVVERTENZA**: eventi `SuccessfulAuth`, `ChallengeResponseFailed`, `InvalidAccountID`, `FailedACL` (solo dell'endpoint), mai `InvalidPassword`; l'**ACL globale non scrive nessun evento**; file creato **0644**, non 0600 |
| 7 | Rotazione copia-e-svuota | **FUNZIONA**: file aperto in `O_APPEND`, stesso inode, riprende da offset 0 senza buchi |
| 8 | Iniezione nel log (2026-12-02, revisione finale I1) | **INIEZIONE CONFERMATA** nel formato semplice: pjsip decodifica i `%XX` dell'utente del From e `res_security_log` li scrive senza escape (virgolette, `=`, `,`, ritorni a capo veri). **Corretta** con il formato `[json]` del canale e l'ultima `RemoteAddress` |

Nessun caso è fallito senza riserva. Tre punti cambiano il design e sono scritti nella spec,
sezione «Scostamenti decisi in esecuzione»: classificazione degli eventi (§10.8 e §10.10), modo
del file (§10.7) e assenza di eventi per l'ACL globale.
Verifiche: 68 PASS, 0 FAIL (ultima esecuzione completa di `run.sh`).

Nota (2026-12-02): dopo la prova 8 il canale `security` si scrive nel formato `[json]`; le
righe del formato semplice citate qui sotto restano come documentazione della prova del
2026-12-01. La fixture `asterisk22-security.log` è stata rifatta in JSON con `run.sh seclog`.

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`, estratto
  in un container Debian 12 (`DEBIAN_IMAGE`), con la stessa immagine delle prove dei pezzi 4, 5 e 6
  (etichetta `ygg-spike-sec:latest`). Configurazione minima come `asterisk_config.rs`
  (`autoload = yes`, ARI su `127.0.0.1:8088`, AMI spento).
- **Asterisk gira come utente `yggdrasil`** (`runuser`, umask `0022` come il servizio systemd).
- Due reti Docker interne, IPv4 e IPv6, con un container per telefono, così ogni telefono ha il
  suo IP:

  | Container | Ruolo | Indirizzi |
  |---|---|---|
  | `ygg-spike-sec-ast` | Asterisk | `10.1.2.10`, `fd00:5ec::10`, `192.168.77.10`, `2001:db8:77::10` |
  | `ygg-spike-sec-c3` | telefono (l'IP da bloccare) | `10.1.2.3`, `fd00:5ec::3` |
  | `ygg-spike-sec-c4` | telefono | `10.1.2.4`, `fd00:5ec::4` |
  | `ygg-spike-sec-c5` | telefono | `10.1.2.5`, `fd00:5ec::5` |
  | `ygg-spike-sec-x` | telefono fuori da `10.0.0.0/8` | `192.168.77.20`, `2001:db8:77::20` |

- Trasporti UDP e TCP su `0.0.0.0:5060` e `[::]:5060`. Interni 100, 200 e 300 con autenticazione
  `userpass`, come quelli generati, e AOR con `max_contacts = 1`, `remove_existing = yes`.
- `spike.py` è un UA SIP minimo (ripreso dal pezzo 6): REGISTER e INVITE con digest MD5, UDP e
  TCP, IPv4 e IPv6, chiamata tenuta per N secondi, risposta alle chiamate. Con `--noauth` non
  risponde alla sfida e stampa la prima risposta di Asterisk.
- Ogni prova scrive `pjsip.conf` (base più l'endpoint 300 e le sezioni ACL della prova) e ricarica
  con `PUT /ari/asterisk/modules/res_pjsip.so`, come farà la rigenerazione.

## 1. ACL globale — FUNZIONA

```ini
[ygg-firewall]
type = acl
deny = 10.1.2.3/32
```

- Da `10.1.2.3`: REGISTER UDP, REGISTER TCP e INVITE UDP ricevono **403 Forbidden** come prima
  risposta, senza sfida. Con la password giusta l'esito non cambia: non c'è mai una sfida.
- Da `10.1.2.4`: sfida 401, poi 200 sia per REGISTER sia per INVITE.
- Lo stesso IP via IPv6 (`fd00:5ec::3`) non è toccato da un `deny` IPv4: si registra.
- Asterisk scrive solo in `asterisk.log`, mai in `security.log`:

  ```
  NOTICE[73] acl.c: SIP ACL: Rejecting '10.1.2.3' due to a failure to pass ACL '(BASELINE)'
  WARNING[73] res_pjsip_acl.c: Incoming SIP message from 10.1.2.3:52751 did not pass ACL test
  ```

  Il nome dell'ACL nel log è `(BASELINE)`, non il nome della sezione.

## 2. Ordine delle regole — FUNZIONA

Con `deny = 0.0.0.0/0`, `permit = 10.0.0.0/8`, `deny = 10.1.2.3/32` e le analoghe IPv6
(`deny = ::/0`, `permit = fd00::/8`, `deny = fd00:5ec::3/128`) nella stessa sezione:

| Origine | Atteso | Osservato |
|---|---|---|
| `10.1.2.3` | rifiutato (deny /32, ultimo) | 403 |
| `10.1.2.4` | ammesso (permit /8) | 401 (sfida) |
| `192.168.77.20` | rifiutato (solo deny /0) | 403 |
| `fd00:5ec::3` | rifiutato (deny /128, ultimo) | 403 |
| `fd00:5ec::4` | ammesso (permit /8) | 401 |
| `2001:db8:77::20` | rifiutato (solo deny ::/0) | 403 |

Controprova: con il `/32` scritto **prima** del `/8`, `10.1.2.3` e `fd00:5ec::3` passano (401).
Vince quindi l'ultima regola che combacia, non la più specifica: la generazione in ordine di
prefisso crescente della spec (§10.4) è corretta. IPv4 e IPv6 convivono nella stessa sezione.

Due sezioni `type = acl` (`[ygg-firewall]` con `permit = 0.0.0.0/0` e `[ygg-firewall-2]` con
`deny = 10.1.2.3/32`) si applicano tutte e due: `10.1.2.3` è rifiutato.

## 3. Reload senza cadute — FUNZIONA

- Chiamata collegata 100 (`10.1.2.5`) → 200 (`10.1.2.4`) via `Dial`: due canali ARI.
- Durante la chiamata si scrive il `deny` di `10.1.2.3` e si ricarica: `PUT
  /ari/asterisk/modules/res_pjsip.so` risponde **204** in 1–2 ms.
- Subito dopo ci sono ancora due canali, `10.1.2.3` riceve 403 e `10.1.2.4` riceve 401.
- La chiamata resta su per tutti i 20 s; il BYE del chiamante riceve 200 e il chiamato riceve il
  BYE solo alla fine.

## 4. 2000 voci — FUNZIONA

ACL con 1999 `deny` di `/32` in `10.200.0.0/16` più `deny = 10.1.2.3/32`, con la stessa chiamata
in corso del caso 3.

| Reload (`PUT` ARI, `time_total` di curl dentro il container) | Tempo |
|---|---|
| da 0 a 2000 voci, con la chiamata in corso | 6,7–14,4 ms (due esecuzioni) |
| da 2000 a 2000 voci, una cambiata (5 volte) | 6,4–15,2 ms |
| da 2000 a 0 voci | 1,2–2,0 ms |
| via CLI `module reload res_pjsip.so`, compreso il client `asterisk -rx` | 13–16 ms |

- Il reload via ARI è sincrono (`res_pjsip` aspetta la fine del suo task): quando arriva il 204
  l'ACL nuova è già attiva.
- Nessuna chiamata caduta; con 2000 voci `10.1.2.3`, l'ultima voce, è rifiutato e `10.1.2.4`
  ammesso. 20 REGISTER con l'ACL piena: 1,57 s, quasi tutto `docker exec`.
- Il criterio della spec (§10.5: meno di 1 s) è rispettato con un margine di due ordini di
  grandezza.

## 5. ACL per endpoint — FUNZIONA CON AVVERTENZA

```ini
[300](phone)
aors = 300
auth = 300
deny = 0.0.0.0/0.0.0.0
deny = ::/0
permit = 192.168.77.0/24
```

- **`deny`/`permit` vanno nella sezione dell'endpoint.** Una seconda sezione `[300](phone)` più in
  basso, con le sole regole, non ha effetto: `pjsip show endpoint 300` mostra `acl :` vuoto. Con
  le regole nella sezione mostra `acl : deny/permit`.
- Da `10.1.2.4` e da `fd00:5ec::4` (rete non ammessa), REGISTER e INVITE ricevono **401**, sia la
  prima volta sia con la password giusta: Asterisk risponde con la sfida dell'endpoint
  artificiale, come per un account inesistente. Un attaccante non distingue il rifiuto da una
  password errata.
- Da `192.168.77.20` (rete ammessa) l'interno 300 si registra (200). Da `2001:db8:77::20` no: le
  regole IPv4 non ammettono IPv6.
- L'interno 100, senza regole, si registra da `10.1.2.4`.
- L'ACL globale viene prima: da `10.1.2.3` l'interno 300 riceve 403, senza eventi.
- Ogni richiesta rifiutata scrive un `FailedACL` con `AccountID` dell'interno e
  `ACLName="not_match_endpoint_acl"`, seguito dalla sfida e dal fallimento dell'endpoint
  artificiale (`AccountID="<unknown>"`). Un tentativo normale (richiesta, sfida, richiesta con la
  password) dà quindi **due** `FailedACL`:

  ```
  SecurityEvent="FailedACL",…,AccountID="300",SessionID="wdl6olxns97gkgi1",…,RemoteAddress="IPV4/UDP/10.1.2.4/32958",ACLName="not_match_endpoint_acl"
  SecurityEvent="ChallengeSent",…,AccountID="<unknown>",SessionID="wdl6olxns97gkgi1",…
  SecurityEvent="FailedACL",…,AccountID="300",SessionID="wdl6olxns97gkgi1",…,ACLName="not_match_endpoint_acl"
  SecurityEvent="ChallengeResponseFailed",…,AccountID="<unknown>",SessionID="wdl6olxns97gkgi1",…
  ```

- **`ACLName` per l'ACL globale: non c'è**, perché l'ACL globale non scrive nessun evento di
  sicurezza (caso 1).

## 6. Log di sicurezza — FUNZIONA CON AVVERTENZA

`logger.conf` (come quello generato, con percorso assoluto):

```ini
[logfiles]
/var/ast/log/asterisk.log => notice,warning,error,verbose
/var/ast/log/security.log => security
```

- `res_security_log.so` si carica da solo con `autoload = yes`. Via ARI
  `GET /ari/asterisk/modules/res_security_log.so` risponde 200 con
  `{"name":"res_security_log.so","description":"Security Event Logging","use_count":0,"status":"Running","support_level":"core"}`;
  un modulo non caricato risponde 404.
- Il file inizia con una riga d'intestazione senza evento:
  `[2026-12-01 07:33:24.866] Asterisk 22.11.0 built by root @ … on 2026-11-16 08:33:46 UTC`.
- Forma di una riga: `[<data> <ora>] SECURITY[<thread>] res_security_log.c: ` seguito da coppie
  `Chiave="valore"` separate da virgole.

**Eventi osservati con PJSIP su Asterisk 22.11** (righe intere in
`crates/yggdrasil-server/tests/fixtures/security/asterisk22-security.log`):

| Caso | Eventi (in ordine) | `AccountID` |
|---|---|---|
| Autenticazione riuscita | `ChallengeSent`, `SuccessfulAuth` (`UsingPassword="1"`) | l'interno |
| Password errata (REGISTER o INVITE) | `ChallengeSent`, `ChallengeResponseFailed` | l'interno |
| Account inesistente | `InvalidAccountID`, `ChallengeSent`, `InvalidAccountID`, `ChallengeResponseFailed` | `999`, poi `<unknown>` per sfida e fallimento |
| ACL dell'endpoint | `FailedACL`, `ChallengeSent`, `FailedACL`, `ChallengeResponseFailed` | l'interno, poi `<unknown>` |
| ACL globale | nessuno | — |

- **`InvalidPassword` non compare mai**: la password errata è `ChallengeResponseFailed`
  (conferma della spec, §10.10).
- `ChallengeResponseFailed` con `AccountID="<unknown>"` arriva **anche** per gli account
  inesistenti e per l'ACL dell'endpoint, sempre dopo un `InvalidAccountID` o un `FailedACL` con lo
  stesso `SessionID`.
- `SessionID` è il Call-ID della richiesta: lo sceglie il client, quindi non serve per contare i
  tentativi.

**Formato di `RemoteAddress`** (e `LocalAddress`): `IPV4/UDP/10.1.2.4/57884`,
`IPV4/TCP/10.1.2.4/56197`, `IPV6/UDP/fd00:5ec::4/41141`, `IPV6/TCP/fd00:5ec::4/35867`. IPv6 senza
parentesi quadre; l'IP è il terzo campo separato da `/`, la porta l'ultimo.

**Modo del file:** Asterisk crea `security.log` con **0644** (`-rw-r--r-- yggdrasil`), cioè
`0666 & ~umask`, non 0600 come si aspettava la spec (§10.7). Se il file esiste già con 0600,
Asterisk lo apre in append e lo lascia 0600, anche dopo `logger reload` (verificato). Se il file
viene cancellato, Asterisk non lo ricrea finché non c'è un `logger reload`, e lo ricrea 0644.

## 7. Rotazione — FUNZIONA

- `/proc/<pid>/fdinfo` del processo `asterisk.bin`: `flags: 0102001`, cioè `O_WRONLY | O_APPEND`.
- Copia in `security.log.1` e `truncate -s 0` come utente `yggdrasil`, come `log_file.rs`. Dopo
  un evento il file ha lo stesso inode, 755 byte, il primo byte è `[` e non ci sono NUL: Asterisk
  scrive da offset 0 senza riaprire il file.

## Scostamenti e riserve

1. **L'ACL globale non scrive eventi di sicurezza.** Osservato: solo 403 e due righe in
   `asterisk.log`. Effetto: la distinzione di §10.8 fra `FailedACL` globale e dell'endpoint non
   serve; ogni `FailedACL` in `security.log` viene dalle «Reti ammesse» di un interno esistente e
   porta `ACLName="not_match_endpoint_acl"`. Un IP bloccato non si riblocca da solo, perché non
   genera eventi. Le richieste respinte dall'ACL globale non compaiono nella pagina «Eventi».
2. **Classificazione degli eventi.** Riserva più vicina alla spec:
   - `sip_password` conta `ChallengeResponseFailed` **solo con `AccountID` diverso da
     `<unknown>`**, più ogni `FailedACL` (tutti dell'endpoint, punto 1). `InvalidPassword` resta
     nell'elenco, anche se con PJSIP non arriva;
   - `sip_scan` conta `InvalidAccountID`;
   - `ChallengeResponseFailed` con `<unknown>` si ignora: segue sempre un `InvalidAccountID` o un
     `FailedACL` della stessa richiesta, e contarlo farebbe salire `sip_password` per gli account
     inesistenti;
   - si conta ogni evento, senza raggruppare per `SessionID` (lo sceglie il client). Un tentativo
     normale vale due eventi per `InvalidAccountID` e per `FailedACL`, uno per
     `ChallengeResponseFailed`. Le soglie della spec restano in eventi; la prova end-to-end (§9)
     ne tiene conto.
3. **Modo di `security.log`.** Osservato: 0644 con umask 0022. Riserva: il supervisore crea il file
   vuoto con modo 0600 prima di avviare Asterisk, se manca; Asterisk lo conserva. La cartella dei
   log (`/var/log/yggdrasil`, 0750 di `yggdrasil`) chiude comunque l'accesso agli altri.
4. **ACL dell'endpoint: 401, non 403.** Non cambia il design (§5): il rifiuto vale anche con la
   password giusta. Le regole vanno scritte nella sezione dell'endpoint generata, non in una
   sezione aggiunta.

## 8. Iniezione nel log di sicurezza (2026-12-02) — CONFERMATA, CORRETTA

Prova `run.sh inject`: richieste da 10.1.2.4 (attaccante), la «vittima» 10.1.2.5 non manda
niente. Utenti del From (e del To) percent-encoded, per REGISTER senza e con risposta alla
sfida e per INVITE su TCP. Esiti con il formato semplice (`security.log => security`):

- **`%22`, `%2C`, `%3D` si decodificano e si scrivono così come sono.** Utente
  `%22%2CRemoteAddress%3D%22IPV4%2FUDP%2F10.1.2.5%2F5060%22`:

  ```
  [2026-12-02 11:22:35.006] SECURITY[98] res_security_log.c: SecurityEvent="InvalidAccountID",EventTV="2026-12-02T11:22:35.006+0000",Severity="Error",Service="PJSIP",EventVersion="1",AccountID="",RemoteAddress="IPV4/UDP/10.1.2.5/5",SessionID="ocf84ztjjud4m02c",LocalAddress="IPV4/UDP/10.1.2.10/5060",RemoteAddress="IPV4/UDP/10.1.2.4/36503"
  ```

  Il vecchio parser prendeva la **prima** `RemoteAddress`: l'evento finiva su 10.1.2.5.
- **`AccountID` è tagliato a 36 caratteri** (utente di 72 caratteri → i primi 36). Bastano per
  qualunque IPv4: `",RemoteAddress="IPV4//198.51.100.9/` è lungo 36 (trasporto e porta vuoti
  passano il vecchio parser).
- **`%0A` diventa un ritorno a capo vero**, `%0D` e `%09` restano byte di controllo, `%5C` una
  barra. Utente `x%0Ay`: `AccountID="x` chiude la riga fisica, la successiva comincia con
  `y",SessionID="…",LocalAddress="…",RemoteAddress="IPV4/UDP/10.1.2.4/59059"`. Con un utente
  `%0ASecurityEvent%3D%22SuccessfulAuth%22` (31 caratteri) la riga fisica successiva comincia
  con `SecurityEvent="SuccessfulAuth"` e finisce con la `RemoteAddress` dell'attaccante: il
  vecchio parser la contava come autenticazione riuscita (soglia ×4 sul proprio IP).
- **`Response` del digest** (dopo `RemoteAddress`, per un account che esiste): è una stringa fra
  virgolette nel SIP e Asterisk la scrive con le barre:
  `Response="x\",RemoteAddress=\"IPV4//10.1.2.5/"`; chiudere le virgolette prima fa solo
  ignorare il resto (`Response="x"`). Non può produrre `RemoteAddress="`.

Con `security.log => [json]security` (Asterisk 22.11 lo supporta per il canale `security`)
ogni evento è un oggetto JSON su una riga, con il testo in `logmsg.message` e virgolette e
ritorni a capo sotto escape (16 righe su 16 valide):

```
{"hostname":"","timestamp":"2026-12-02 11:25:06.173","identifiers":{"lwp":92,"callid":""},"logmsg":{"location":{"filename":"res_security_log.c","function":"security_event_stasis_cb","line":114},"level":"SECURITY","message":"SecurityEvent=\"InvalidAccountID\",…,AccountID=\"x\ny\",SessionID=\"21u4wnb044zdkxzi\",LocalAddress=\"IPV4/UDP/10.1.2.10/5060\",RemoteAddress=\"IPV4/UDP/10.1.2.4/33761\"\n"}}
```

Digest e Call-ID (giro I1-bis, stessa prova, formato `[json]`, account 100 che esiste):

- `response=` e `nonce=` **senza virgolette** con `x%22%2CRemoteAddress%3D%22IPV4%2FUDP%2F10.1.2.5%2F5060`:
  Asterisk **non** li decodifica, scrive `Response="x%22%2CRemoteAddress%3D…"` e
  `Challenge="x%22%2CRemoteAddress%3D…"`, dopo la `RemoteAddress` vera e senza iniezione.
- `response=` o `nonce=` senza virgolette con un `"` nudo: pjsip scarta la richiesta (nessuna
  risposta alla seconda REGISTER, nessun evento).
- **Call-ID** `a",RemoteAddress="IPV4/UDP/10.1.2.5/5060`: scritto così com'è in `SessionID`,
  senza limite di 36 caratteri, **prima** della `RemoteAddress` vera:
  `…,AccountID="100",SessionID="a",RemoteAddress="IPV4/UDP/10.1.2.5/5060",LocalAddress="IPV4/UDP/10.1.2.10/5060",RemoteAddress="IPV4/UDP/10.1.2.4/43484",Challenge="…",Response="…",ExpectedResponse=""`.
  Un Call-ID percent-encoded resta com'è.

Quindi tutto ciò che il client può scrivere con `"` sta prima della `RemoteAddress` vera, che
resta l'ultima. Righe vere in `asterisk22-injection-digest.log`.

Correzione: `logger.conf` generato con `[json]security`; il parser accetta solo righe JSON,
legge il tipo dal primo campo del messaggio (scritto da Asterisk prima di `AccountID`) e l'IP
dall'**ultima** `RemoteAddress` (dopo `AccountID` scrive solo Asterisk, salvo `Response` che non
può contenere `="`). Gli eventi con virgolette, `=`, `,` o ritorni a capo nell'`AccountID`
contano per l'IP vero del mittente. Righe vere in
`crates/yggdrasil-server/tests/fixtures/security/asterisk22-injection.log`; la sezione 16m
della prova end-to-end ha il caso 12 con SIPp.

## Vincoli per i Task successivi

- **Task 3 (generazione):** `[ygg-firewall]` `type = acl` con voci `deny`/`permit` in ordine di
  prefisso crescente; IPv4 e IPv6 nella stessa sezione (`::/0`, `/128`). Per «Reti ammesse»:
  `deny = 0.0.0.0/0.0.0.0`, `deny = ::/0` e un `permit` per rete **dentro la sezione endpoint**
  dell'interno. `logger.conf`: `<cartella del log>/security.log => [json]security`, percorso
  assoluto (formato JSON dal 2026-12-02, caso 8).
  Il supervisore crea `security.log` 0600 se manca (scostamento 3).
- **Task 5 (lettore e regole):** classificazione dello scostamento 2; IP dal terzo campo di
  `RemoteAddress`; la riga d'intestazione senza `SecurityEvent` si salta; `SuccessfulAuth` per il
  moltiplicatore ×4 (§10.6). Rotazione: file accorciato sullo stesso inode, poi lettura da 0.
  Il file può mancare (cancellato e non ricreato fino al `logger reload`).
- **Reload:** il `PUT` ARI di `res_pjsip.so` basta e non fa cadere le chiamate; 5 s di
  accorpamento fra reload (§10.5) sono larghi rispetto ai 15 ms misurati.

## Come rifarla

```sh
packaging/test/sipp/spike-security/run.sh            # tutte le prove
packaging/test/sipp/spike-security/run.sh big        # una sola: acl order reload big endpoint seclog rotation inject
```

Serve il tarball di Asterisk in `asterisk-build/dist/`. Container e reti `ygg-spike-sec-*` si
rimuovono da soli alla fine; il tag `ygg-spike-sec:latest` va tolto a mano.
