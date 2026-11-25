# Prova di voicemail e conferenze (Fase 2, pezzo 5, Task 1)

Data: 2026-11-25. Spec: `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`.
Piano: `docs/superpowers/plans/2026-11-25-phase2-voicemail-conferences.md`, Task 1.

## Esito in breve

| Caso | Comportamento | Verdetto |
|---|---|---|
| 1 | `pollmailboxes=yes`, `pollfreq=15`: la spia si spegne dopo una cancellazione fatta sui file | **FUNZIONA**: `NOTIFY` con `Messages-Waiting: no` 8,1 s dopo la cancellazione |
| 2 | `externpassnotify` al cambio del PIN da `VoiceMailMain` | **FUNZIONA**: chiamato con `<context> <casella> <PIN nuovo>`; `voicemail.conf` è anche riscritto |
| 3 | Formato del `.txt` di un messaggio in Asterisk 22.11 | **REGISTRATO**: `origtime`, `callerid`, `duration` e `msg_id` presenti |
| 4 | In Stasis: PIN via `ChannelDtmfReceived`, bridge di attesa con musica, spostamento in un bridge mixing | **FUNZIONA CON AVVERTENZA**: il bridge della sala va creato `mixing,dtmf_events`, altrimenti con due soli canali i DTMF non arrivano all'app |

Nessuna riserva della spec è servita e nessun risultato cambia il design: il Task 2 può partire.
Le avvertenze sono vincoli di realizzazione per i Task 3, 4, 5, 6 e 7, elencati in fondo.
Verifiche: 37 PASS, 0 FAIL.

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`, estratto
  in un container Debian 12 (`DEBIAN_IMAGE` di `asterisk-build/versions.env`) senza rete.
  Configurazione minima come `asterisk_config.rs` (directory, `autoload = yes`, `http.conf`,
  `ari.conf`, `musiconhold.conf`) più `pjsip.conf`, `extensions.conf` e `voicemail.conf` della
  prova.
- `voicemail.conf` ha la forma che genererà `yggdrasil`, installato con permessi `0640`:
  - `[general]`: `format = wav`, `maxlogins = 3`, `pollmailboxes = yes`, `pollfreq = 15`,
    `externpassnotify = /spike/passnotify.sh`;
  - niente `email=` né `mailcmd`;
  - context `[tenant-acme-1]` con `100 => 1234,Interno 100`.
- `passnotify.sh` prende il posto del comando di `yggdrasil`: scrive in `out/passnotify.log` il
  numero e il valore di ogni argomento ricevuto.
- Tre telefoni senza autenticazione, con `language = it` e `dtmf_mode = rfc4733`:
  - A = 100 (porta 5071): si registra (`max_contacts = 1`) e ha `mailboxes = 100@tenant-acme-1`;
  - B = 200 (5072) e C = 300 (5073): contatto statico.
- Dialplan (context `tenant-acme-1`):
  - **100** = `VoiceMail(100@tenant-acme-1,s)` (solo il bip);
  - **\*97** = `VoiceMailMain(${CALLERID(num)}@tenant-acme-1)`;
  - **900** = `Stasis(spike,conf)`;
  - **901** = `Stasis(spike,mix)`.
- Riproduzione: `packaging/test/sipp/spike-voicemail/run.sh [mwi txt pin stasis]`. Ogni prova
  verifica i fatti chiave con una riga `PASS` o `FAIL`; `run.sh` esce con codice 1 se c'è almeno
  un `FAIL` o un'eccezione. Il `docker build` dell'immagine `yggdrasil-spike-voicemail:latest`
  scarica i pacchetti Debian, oppure usa la cache della prova del pezzo 4 (stesso `Dockerfile`).
  La prova vera e propria gira con `--network none` e il container ha `--rm`.
- Gli esiti completi finiscono in `packaging/test/sipp/spike-voicemail/out/`, ignorata da git:
  - `spike.log`;
  - `events.jsonl` con ogni evento ARI;
  - `asterisk-full.log` con il traffico SIP e i prompt riprodotti;
  - `voicemail.conf.before` e `.after`, con il loro `stat`;
  - `passnotify.log` e `spool-tree.txt`.

**Scostamento dal piano: i telefoni non sono scenari SIPp**, come nel pezzo 4. Servono una
registrazione, la ricezione di `NOTIFY` fuori dialogo, un flusso RTP continuo e i DTMF RFC 4733
su quello stesso flusso, inviati a tempo in mezzo ai prompt. `spike.py` è un UA SIP minimo in
Python (solo libreria standard più `python3-websocket` per gli eventi ARI):
- manda un pacchetto PCMA ogni 20 ms, tono a 440 Hz o silenzio;
- mette i DTMF sullo stesso SSRC e sulla stessa numerazione: 160 ms di evento, poi tre pacchetti
  di fine. Lo strict RTP di Asterisk impara così la sorgente prima delle cifre.

## 1. MWI con `pollmailboxes` dopo una cancellazione sui file — FUNZIONA

Sequenza (`spike.log`, secondi dall'avvio):

1. `0,51` A si registra: `REGISTER -> 200`. Subito un `NOTIFY` `message-summary` **fuori
   dialogo** (MWI non sollecitata):
   `Messages-Waiting: no` / `Voice-Message: 0/0 (0/0)`.
2. B chiama 100, manda 5 s di tono e chiude. A `5,52`, nello stesso istante del BYE:
   `Messages-Waiting: yes` / `Voice-Message: 1/0 (0/0)`.
   `voicemail show users` riporta `NewMsg 1`; nell'INBOX ci sono `msg0000.txt` e `msg0000.wav`.
3. `6,58`: la prova cancella a mano i due file (`os.remove`, nessun comando ad Asterisk).
4. `14,72`, cioè **8,1 s dopo**: `Messages-Waiting: no` / `Voice-Message: 0/0 (0/0)`.
   `voicemail show users` riporta `NewMsg 0`.

Controllo, eseguito una volta a mano e non incluso nella prova: con `pollmailboxes = no` e lo
stesso scenario, nessun `NOTIFY` arriva nei 25 s dopo la cancellazione (`FAIL` atteso). Lo
spegnimento della spia è quindi opera del polling e non di un altro meccanismo.

Il ritardo massimo atteso è `pollfreq` (15 s) più l'invio: dentro i 20 s della spec.
Non servono reload né AMI. Il polling copre le caselle che hanno un abbonato MWI: con
`res_pjsip_mwi` lo è ogni casella in `mailboxes=` di un endpoint.

## 2. `externpassnotify` al cambio del PIN dal telefono — FUNZIONA

A chiama `*97` e manda, con pause di 3 s, `1234#` (login), `0` (opzioni della casella), `5`
(cambio PIN), `5678#` e di nuovo `5678#`. Prompt riprodotti, in ordine (`asterisk-full.log`):

```
vm-password vm-no vm-message vm-opts vm-options vm-newpassword vm-reenterpassword
vm-passchanged vm-options
```

`passnotify.log`:

```
argc=3
arg1=[tenant-acme-1]
arg2=[100]
arg3=[5678]
uid=0
```

- **Argomenti:** `<context> <casella> <PIN nuovo>`, tre argomenti separati. Asterisk compone la
  riga di comando e la passa alla shell (`ast_safe_system`), quindi il PIN, fatto solo di cifre,
  arriva come argomento.
- **`voicemail.conf` è riscritto** da `app_voicemail` (`externpassnotify` vale «interno più
  esterno»). Differenza fra prima e dopo:

  ```
  > ;!
  > ;! Automatically generated configuration file
  > ;! Filename: voicemail.conf (/etc/ast/voicemail.conf)
  > ;! Generator: app_voicemail
  > ;! Creation Date: Wed Nov 25 06:18:30 2026
  > ;!
  < 100 => 1234,Interno 100
  ---
  > 100 => 5678,Interno 100
  ```

  - Il file resta lo stesso: stesso inode, permessi `0640`, proprietario invariato.
  - I commenti e le altre righe restano.
  - In testa compaiono sei righe `;!`.
  - Nessun `secret.conf` nello spool (`passwordlocation` predefinito, `voicemailconf`).
- Una seconda chiamata a `*97` con `5678#` entra nella casella (`vm-password vm-no vm-message
  vm-opts`, nessun `vm-incorrect`).

Quindi la scelta della spec regge così com'è: `externpassnotify` consegna il PIN al servizio. Il
PIN riscritto in `voicemail.conf` è la base dell'osservatore del §8.4, che lo trova anche se il
comando fallisce.

## 3. Formato del `.txt` di un messaggio — REGISTRATO

`INBOX/msg0000.txt` (278 byte, modo `0666` come lo crea Asterisk nel container):

```
;
; Message Information file
;
[message]
origmailbox=100
context=tenant-acme-1
exten=100
rdnis=unknown
priority=1
callerchan=PJSIP/200-00000000
callerid="B" <200>
origdate=Wed Nov 25 06:17:55 AM UTC 2026
origtime=1795587475
category=
msg_id=1795587475-00000000
flag=
duration=4
```

- Formato INI con una sola sezione `[message]` e righe `chiave=valore` senza spazi.
- Tre righe di commento `;` in testa.
- Valori vuoti possibili (`category=`, `flag=`).
- `origtime`: epoch in secondi.
- `callerid`: forma `"Nome" <numero>`.
- `duration`: secondi interi (4 per 5 s di chiamata, il bip compreso).
- `msg_id`: forma `<origtime>-<contatore a 8 cifre>`. È presente in Asterisk 22.11 e
  `app_voicemail` lo conserva quando sposta o rinumera un messaggio.
- `origdate`: testo localizzato, da non interpretare.

La chiave degli avvisi del §8.8 (SHA-256 di casella + `origtime` + `callerid` + `duration`) si
calcola con questi campi.

## 4. Stasis: PIN, attesa con musica, spostamento — FUNZIONA CON AVVERTENZA

1. **PIN via DTMF.** B chiama 900. L'app risponde e riproduce `sound:conf-getpin`. B manda
   `1234#`.
   - Arrivano cinque `ChannelDtmfReceived` (`digit` 1, 2, 3, 4, `#`, `duration_ms=160`).
   - Le cifre interrompono anche la riproduzione in corso; la raccolta fino a `#` dà `1234`.
2. **Bridge di attesa con musica.**
   - `POST /bridges?type=holding&bridgeId=ygg-conf-acme-1-wait` → 200 (`technology=holding_bridge`).
   - `addChannel` di B → 204.
   - Prima della musica B riceve 0 pacchetti RTP in 1,5 s.
   - Dopo `POST /bridges/ygg-conf-acme-1-wait/moh` → 204, B riceve 100 pacchetti in 2 s.
3. **Spostamento nel bridge mixing.** C chiama 901 e l'app lo mette nel bridge `mixing`
   `ygg-conf-acme-1`. Poi `POST /bridges/ygg-conf-acme-1/addChannel?channel=<B>` → **204,
   senza `removeChannel`**.
   - Asterisk toglie B dal bridge holding e lo mette nel mixing nello stesso istante:
     `ChannelLeftBridge` del holding, poi `ChannelEnteredBridge` del mixing.
   - Il holding resta vuoto.
   - B e C si sentono: 100 pacchetti in 2 s in ognuna delle due direzioni.
   - Lo stesso vale fra due bridge mixing: B e C passano a un secondo bridge con un solo
     `addChannel` ciascuno (204).
4. **Avvertenza: i DTMF in un bridge `mixing` con due canali.** Con B e C soli nel bridge
   `type=mixing`, Asterisk passa al bridge RTP nativo locale (`asterisk-full.log`: «switching
   from simple_bridge technology to native_rtp», «Locally RTP bridged»). I pacchetti RFC 4733
   vanno direttamente all'altro telefono e **l'app non riceve alcun `ChannelDtmfReceived`**: il
   tasto «1» di B si perde.
   - Con il bridge creato `type=mixing,dtmf_events`, la tecnologia resta `simple_bridge`.
   - I tasti `1`, `*` e `#` di B arrivano all'app in ordine e l'audio passa (100 pacchetti in 2 s).
   - Con tre o più canali `bridge_softmix` legge sempre i frame, ma la sala parte con due.
5. **Silenzia.** `POST /channels/<B>/mute?direction=in` → 204: C riceve 0 pacchetti in 2 s.
   `DELETE /channels/<B>/mute?direction=in` → 204.

## Vincoli per i task successivi

- **Task 3 (generazione):**
  - `voicemail.conf` va letto tollerando le righe `;!` che `app_voicemail` aggiunge in testa;
  - l'osservatore deve trovare il PIN in `<casella> => <PIN>,<nome>…` del context del tenant;
  - il file è riscritto sul posto: inode, permessi e proprietario restano.
- **Task 3 e il comando di `externpassnotify`:** riceve tre argomenti
  `<context> <casella> <PIN>`, come il sottocomando `yggdrasil voicemail-pin-changed <context>
  <mailbox> <pin>` del piano. Gira con l'utente di Asterisk.
  - Non deve scrivere il PIN nei log.
  - La riga di comando passa dalla shell: il percorso del binario nel `voicemail.conf` generato
    non deve contenere spazi, oppure va quotato.
- **Task 4 e 5 (spool, avvisi):** il `.txt` ha il formato del caso 3.
  - Parser INI con la sezione `[message]`.
  - `msg_id` c'è sempre in Asterisk 22.11 ed è stabile alle rinumerazioni. La chiave della spec
    (hash dei tre campi) resta valida e non serve cambiarla.
- **Task 6 e 7 (conferenze):**
  - il bridge `ygg-conf-{slug}-{id}` va creato con `type=mixing,dtmf_events`;
  - il bridge di attesa è `type=holding` con `POST /bridges/{id}/moh`;
  - l'ingresso nella sala dopo l'attesa è un solo `addChannel` sul bridge della sala;
  - silenzia e riattiva sono `POST`/`DELETE /channels/{id}/mute?direction=in`.

## Estratto delle verifiche

```
PASS mwi: REGISTER di A accettato
PASS mwi: NOTIFY iniziale con Messages-Waiting: no dopo il REGISTER
PASS mwi: NOTIFY con Messages-Waiting: yes dopo il messaggio
PASS mwi: msg0000.txt e msg0000.wav nell'INBOX
PASS mwi: NOTIFY con Messages-Waiting: no entro 20 s dalla cancellazione (8.1 s)
PASS txt: chiave origtime presente
PASS txt: chiave callerid presente
PASS txt: chiave duration presente
PASS txt: chiave msg_id presente
PASS txt: origtime è un intero (epoch)
PASS txt: duration è un intero di secondi fra 3 e 6
PASS pin: PIN 1234 accettato (nessun vm-incorrect)
PASS pin: vm-newpassword e vm-reenterpassword riprodotti
PASS pin: vm-passchanged riprodotto
PASS pin: externpassnotify chiamato con context, casella e nuovo PIN
PASS pin: voicemail.conf riscritto con il PIN nuovo
PASS pin: accesso col PIN nuovo 5678 (nessun vm-incorrect)
PASS stasis: bridge mixing creato
PASS stasis: PIN 1234 raccolto da ChannelDtmfReceived fino a #
PASS stasis: bridge holding creato
PASS stasis: canale di B nel bridge holding
PASS stasis: POST /bridges/{id}/moh sul bridge holding accettato
PASS stasis: B riceve musica nel bridge holding (> 50 pacchetti RTP in 2 s)
PASS stasis: C nel bridge mixing
PASS stasis: addChannel diretto dal holding al mixing accettato (senza removeChannel)
PASS stasis: eventi ChannelLeftBridge (holding) e ChannelEnteredBridge (mixing)
PASS stasis: B e C nel bridge mixing, holding senza B
PASS stasis: B riceve l'audio di C nel mixing (> 50 pacchetti RTP in 2 s)
PASS stasis: C riceve l'audio di B nel mixing (> 50 pacchetti RTP in 2 s)
PASS stasis: bridge mixing,dtmf_events creato
PASS stasis: addChannel diretto da un mixing all'altro accettato
PASS stasis: addChannel diretto da un mixing all'altro accettato
PASS stasis: B e C nel bridge mixing,dtmf_events, il primo vuoto
PASS stasis: B riceve l'audio di C nel mixing,dtmf_events (> 50 pacchetti RTP in 2 s)
PASS stasis: DTMF «1», «*», «#» nel bridge mixing,dtmf_events consegnati all'app
PASS stasis: POST /channels/{id}/mute?direction=in accettato
PASS stasis: DELETE /channels/{id}/mute accettato
fine: 37 PASS, 0 FAIL
```

Nel bridge `mixing` semplice la prova registra la perdita del DTMF come osservazione e non come
verifica: `osservazione: bridge «mixing» semplice con due canali, tecnologia native_rtp: DTMF
«1» di B NON consegnato all'app`.
