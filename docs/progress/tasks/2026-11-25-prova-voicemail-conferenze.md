# Prova di voicemail e conferenze (Fase 2, pezzo 5, Task 1)

Data: 2026-11-25. Spec: `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`.
Piano: `docs/superpowers/plans/2026-11-25-phase2-voicemail-conferences.md`, Task 1.

## Esito in breve

| Caso | Comportamento | Verdetto |
|---|---|---|
| 1 | `pollmailboxes=yes`, `pollfreq=15`: la spia si spegne dopo una cancellazione fatta sui file | **FUNZIONA**: `NOTIFY` con `Messages-Waiting: no` 8,1 s dopo la cancellazione |
| 2 | `externpassnotify` al cambio del PIN da `VoiceMailMain` | **FUNZIONA MA SCARTATO**: chiamato con `<context> <casella> <PIN nuovo>`, con il PIN in chiaro nella riga di comando (`ps`). Resta il percorso dell'osservatore: `app_voicemail` riscrive da sé `voicemail.conf` |
| 3 | Formato del `.txt` di un messaggio in Asterisk 22.11 | **REGISTRATO**: `origtime`, `callerid`, `duration` e `msg_id` presenti |
| 4 | In Stasis: PIN via `ChannelDtmfReceived`, bridge di attesa con musica, spostamento in un bridge mixing | **FUNZIONA CON AVVERTENZA**: il bridge della sala va creato `mixing,dtmf_events`, altrimenti con due soli canali i DTMF non arrivano all'app |

Nessuna riserva della spec è servita. Il caso 2 cambia il design: `externpassnotify` è tolto e
il PIN cambiato dal telefono arriva al database solo dall'osservatore di `voicemail.conf`. La
decisione è del coordinatore, Ruling 5, ed è scritta nella spec, sezione «Scostamenti decisi in
esecuzione». Il Task 2 può partire. Le avvertenze sono vincoli di realizzazione per i Task 3, 4,
5, 6, 7 e 11, elencati in fondo.
Verifiche: 54 PASS, 0 FAIL.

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
- `passnotify.sh` prende il posto di un comando di `yggdrasil`. Scrive in `out/passnotify.log`:
  - il numero e il valore di ogni argomento ricevuto;
  - la propria riga di comando, letta da `/proc/$$/cmdline` come la vede `ps`.
- `externpassnotify` resta nella prova solo come prova dell'esposizione del PIN. Il
  `voicemail.conf` generato da `yggdrasil` non lo avrà (scostamento 1 della spec).
- Asterisk gira come **root** nel container.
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
Non servono reload né AMI. Dal sorgente di `app_voicemail`, il polling copre le caselle che
hanno un abbonato MWI. Con `res_pjsip_mwi` lo è ogni casella in `mailboxes=` di un endpoint.
Questa parte è stata vista nel codice e non provata a parte.

## 2. Cambio del PIN dal telefono: `externpassnotify` e `voicemail.conf` — FUNZIONA, `externpassnotify` SCARTATO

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
cmdline=[/bin/sh /spike/passnotify.sh tenant-acme-1 100 5678 ]
uid=0
```

- **Argomenti:** `<context> <casella> <PIN nuovo>`, tre argomenti separati. Asterisk compone la
  riga di comando e la passa alla shell (`ast_safe_system`).
- **Esposizione del PIN.** Il PIN nuovo è in chiaro negli argomenti del processo.
  - Lo legge da `/proc/<pid>/cmdline`, cioè da `ps`, qualunque utente locale, finché il comando
    gira.
  - Verifica: `il PIN nuovo è in chiaro nella riga di comando del processo`.
  - Questo viola la regola della spec «il PIN non compare mai». Per questo
    **`externpassnotify` è tolto dal design**: Ruling 5 del coordinatore, scostamento 1 della
    spec.
- **Nessun PIN nel log di Asterisk.** In `asterisk-full.log` (verbose 4, con il logger PJSIP
  acceso) non compaiono né `1234` né `5678` nelle righe scritte durante il cambio. Verifiche:
  `PIN 1234 assente…` e `PIN 5678 assente…`.
- **`voicemail.conf` è riscritto** da `app_voicemail`. È il percorso dell'osservatore che resta
  nel design. Differenza fra prima e dopo il primo cambio, con `externpassnotify` attivo:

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

  - Il file resta lo stesso: stesso inode e permessi `0640`. Il proprietario resta lo stesso,
    ma qui è root (vedi sotto).
  - I commenti e le altre righe restano.
  - In testa compaiono sei righe `;!`.
  - La prova legge il file come lo leggerà l'osservatore: sezione del tenant, riga
    `100 => <PIN>,…`. Trova il PIN 5678; il vecchio `1234` non c'è più.
  - Nessun `secret.conf` nello spool (`passwordlocation` predefinito, `voicemailconf`).
- Una seconda chiamata a `*97` con `5678#` entra nella casella (`vm-password vm-no vm-message
  vm-opts`, nessun `vm-incorrect`).
- **Configurazione del design, senza `externpassnotify`.** La prova toglie la riga da
  `voicemail.conf` e ricarica il modulo via ARI: `PUT /asterisk/modules/app_voicemail.so`
  → 204, la stessa chiamata di `reload_module` di `AriClient`. Poi cambia di nuovo il PIN da
  `*97`, da 5678 a 2468.
  - `voicemail.conf` è riscritto lo stesso con il PIN 2468, sul posto: stesso inode, `0640`.
  - Nessun comando esterno è chiamato: `passnotify.log` non esiste.

L'osservatore di `voicemail.conf` basta quindi da solo a riportare nel database il PIN cambiato
dal telefono. Resta un punto aperto per il Task 11: qui Asterisk gira come root. Non è ancora
provato che, con l'utente non privilegiato di Asterisk del pacchetto, `app_voicemail` riesca a
riscrivere un `voicemail.conf` con permessi `0640`. La riscrittura avviene sul posto (stesso
inode), quindi serve che quell'utente possa scrivere il file.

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
- `msg_id`: forma `<origtime>-<contatore a 8 cifre>`, presente in Asterisk 22.11. Il sorgente
  dice che `app_voicemail` lo conserva quando sposta o rinumera un messaggio. Questo non è
  provato qui.
- `origdate`: testo localizzato, da non interpretare.

La chiave degli avvisi del §8.8 (SHA-256 di casella + `origtime` + `callerid` + `duration`) si
calcola con questi campi.

## 4. Stasis: PIN, attesa con musica, spostamento — FUNZIONA CON AVVERTENZA

1. **PIN via DTMF.** B chiama 900. L'app risponde e riproduce `sound:conf-getpin`. B manda
   `1234#`.
   - Arrivano cinque `ChannelDtmfReceived` (`digit` 1, 2, 3, 4, `#`, `duration_ms=160`). La
     raccolta fino a `#` dà `1234`.
   - Le cifre arrivano **durante** la riproduzione: nell'ultima esecuzione la prima a 78,41 s,
     `PlaybackFinished` a 79,77 s.
   - La riproduzione **non si interrompe da sola**: finisce per conto suo, e `4` e `#` arrivano
     dopo la fine. Per interrompere il prompt alla prima cifra, il runtime deve chiamare
     `stop_playback`.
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
   `type=mixing`, la tecnologia diventa `native_rtp`. `asterisk-full.log` riporta «switching
   from simple_bridge technology to native_rtp» e «Locally RTP bridged». I pacchetti RFC 4733
   vanno direttamente all'altro telefono e **l'app non riceve alcun `ChannelDtmfReceived` in
   3 s**: il tasto «1» di B si perde.
   - Con il bridge creato `type=mixing,dtmf_events`, la tecnologia resta `simple_bridge`.
   - I tasti `1`, `*` e `#` di B arrivano all'app in ordine e l'audio passa (100 pacchetti in 2 s).
   - Con tre o più canali `bridge_softmix` dovrebbe leggere sempre i frame: è un'attesa non
     provata qui. La sala parte comunque con due canali.
5. **Silenzia.** `POST /channels/<B>/mute?direction=in` → 204, e C riceve 0 pacchetti in 2 s.
   `DELETE /channels/<B>/mute?direction=in` → 204, e C riceve di nuovo 101 pacchetti in 2 s.

Le tecnologie, la perdita del DTMF, l'arrivo delle cifre durante la riproduzione e l'effetto di
silenzia e riattiva sono tutte verifiche `check()` della prova.

## Vincoli per i task successivi

- **Task 3 (generazione e osservatore):**
  - `voicemail.conf` ha **due scrittori**. La generazione lo sostituisce con una rinomina
    atomica. `app_voicemail` lo riscrive sul posto (stesso inode) a ogni cambio di PIN dal
    telefono e aggiunge in testa righe `;!`.
  - L'osservatore deve osservare la **cartella** del file, non l'inode: dopo una generazione
    l'inode cambia. In alternativa può confrontare a intervalli il contenuto.
  - Il parser deve tollerare le righe `;!` e trovare il PIN in `<casella> => <PIN>,<nome>…`
    nella sezione del context del tenant.
  - Una generazione che corre insieme a una riscrittura dal telefono può perdere il PIN nuovo.
    Per questo la generazione rilegge il file e importa i PIN cambiati subito prima della
    rinomina (spec, scostamento 1). Rischio residuo accettato: un cambio nei millisecondi fra
    la rilettura e la rinomina va perso, e l'utente lo rifà.
  - Niente `externpassnotify` nel `voicemail.conf` generato. Il PIN passato come argomento
    sarebbe visibile in `ps`. Non servono il sottocomando `yggdrasil voicemail-pin-changed`
    né l'operazione `VoicemailPinChanged`.
- **Task 4 e 5 (spool, avvisi):** il `.txt` ha il formato del caso 3.
  - Parser INI con la sezione `[message]`.
  - `msg_id` c'è sempre in Asterisk 22.11. La chiave della spec (hash dei tre campi) resta
    valida e non serve cambiarla.
- **Task 6 e 7 (conferenze):**
  - il bridge `ygg-conf-{slug}-{id}` va creato con `type=mixing,dtmf_events`;
  - il bridge di attesa è `type=holding` con `POST /bridges/{id}/moh`;
  - l'ingresso nella sala dopo l'attesa è un solo `addChannel` sul bridge della sala;
  - silenzia e riattiva sono `POST`/`DELETE /channels/{id}/mute?direction=in`;
  - il prompt del PIN va fermato con `stop_playback` alla prima cifra, se lo si vuole
    interrompere.
- **Task 11 (prova end-to-end), punto aperto:** provare con l'utente non privilegiato di
  Asterisk che `app_voicemail` riscrive il `voicemail.conf` `0640` generato. Qui Asterisk gira
  come root.

## Estratto delle verifiche

```
PASS mwi: REGISTER di A accettato
PASS mwi: NOTIFY iniziale con Messages-Waiting: no dopo il REGISTER
PASS mwi: NOTIFY con Messages-Waiting: yes dopo il messaggio
PASS mwi: msg0000.txt e msg0000.wav nell'INBOX
PASS mwi: NOTIFY con Messages-Waiting: no entro 20 s dalla cancellazione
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
PASS pin: il PIN nuovo è in chiaro nella riga di comando del processo (/proc/<pid>/cmdline)
PASS pin: PIN 1234 assente da asterisk-full.log (verbose 4) durante il cambio
PASS pin: PIN 5678 assente da asterisk-full.log (verbose 4) durante il cambio
PASS pin: osservatore: in voicemail.conf riscritto la casella 100 ha il PIN 5678
PASS pin: osservatore: il PIN vecchio 1234 non c'è più in voicemail.conf
PASS pin: voicemail.conf riscritto sul posto: stesso inode, modo 0640
PASS pin: app_voicemail aggiunge l'intestazione «;!» in testa
PASS pin: accesso col PIN nuovo 5678 (nessun vm-incorrect)
PASS pin: reload di app_voicemail via ARI senza externpassnotify
PASS pin: senza externpassnotify voicemail.conf è riscritto lo stesso con il PIN nuovo 2468
PASS pin: senza externpassnotify nessun comando esterno chiamato
PASS pin: riscrittura sul posto anche senza externpassnotify (stesso inode, modo 0640)
PASS stasis: bridge mixing creato
PASS stasis: PIN 1234 raccolto da ChannelDtmfReceived fino a #
PASS stasis: le cifre arrivano mentre conf-getpin è ancora in riproduzione
EVENTO BridgeDestroyed bridge=ygg-conf-acme-1-dtmf(mixing)
PASS stasis: la riproduzione non si interrompe da sola con il DTMF (finisce dopo la prima cifra, altre cifre dopo la fine)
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
PASS stasis: bridge «mixing» semplice con due canali passato a native_rtp
PASS stasis: nel bridge native_rtp il DTMF «1» di B NON arriva all'app
PASS stasis: bridge mixing,dtmf_events creato
PASS stasis: addChannel diretto da un mixing all'altro accettato
PASS stasis: addChannel diretto da un mixing all'altro accettato
PASS stasis: B e C nel bridge mixing,dtmf_events, il primo vuoto
PASS stasis: bridge mixing,dtmf_events con due canali resta simple_bridge
PASS stasis: B riceve l'audio di C nel mixing,dtmf_events (> 50 pacchetti RTP in 2 s)
PASS stasis: DTMF «1», «*», «#» nel bridge mixing,dtmf_events consegnati all'app
PASS stasis: POST /channels/{id}/mute?direction=in accettato
PASS stasis: con B silenziato C non riceve audio (< 5 pacchetti RTP in 2 s)
PASS stasis: DELETE /channels/{id}/mute accettato
PASS stasis: dopo la riattivazione C riceve di nuovo l'audio di B (> 50 pacchetti RTP in 2 s)
fine: 54 PASS, 0 FAIL
```
