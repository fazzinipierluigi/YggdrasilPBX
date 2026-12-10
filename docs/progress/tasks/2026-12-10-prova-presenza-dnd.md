# Prova della presenza e del non disturbare (Fase 4, pezzo 6, Task 1)

Data: 2026-12-10. Spec: `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md` (§8.3,
§17). Piano: `docs/superpowers/plans/2026-12-10-phase4-presence-dnd.md`, Task 1. Modello: la
prova del pezzo 5, `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`.

## Esito in breve

| | Comportamento | Verdetto |
|---|---|---|
| V1 | SUBSCRIBE `Event: as-feature-event` (SIPp) | **REALIZZABILE**: 489 Bad Event, nessuna sottoscrizione, un avviso per SUBSCRIBE. Conferma il §8.1 |
| V2 | Hint `*76{n}` su `Custom:ygg-dnd-…`, NOTIFY, riavvio | **REALIZZABILE**: `confirmed`/`terminated`; lo stato resta dopo `core restart now`. Nessun `light` |
| V3 | Control context `ygg-dnd` via ARI (`on`, `off`, `seed`, `desk`, `clear`) | **REALIZZABILE CON AVVERTENZA**: risposte dal `;1` di `Local/answer@ygg-dnd-…`, con due nomi d'evento |
| V4 | Chiamata a un interno in non disturbare (casella, occupato, follow-me con passo finale) | **REALIZZABILE** |
| V5 | Operatore di coda in non disturbare (hint combinato) | **REALIZZABILE**: la coda non lo prova, non lo mette in pausa |
| V6 | Membro di ring group in non disturbare | **REALIZZABILE CON AVVERTENZA**: con tutti i membri in DND il ring group finisce subito con «occupato» |
| V7 | Postazione: `*11`, `*12`, `*76`, `*76{p}` e le due spie | **REALIZZABILE** |
| V8 | Suoni `do-not-disturb`, `activated`, `de-activated` (`it`, `en`) | **REALIZZABILE**: presenti in wav e g722 |
| V9 | Sequenze ARI delle sei scene | **REALIZZABILE**: fixture registrate |

Nessuna voce è **IRREALIZZABILE**: nessun ripiego del §17 si applica. V1 conferma il 489, quindi
la scelta del §8.2 resta. Le avvertenze di V3 e V6 sono vincoli di realizzazione, scritti come
note datate nella spec (§6.4, §8.3, §17) e nei Task 2, 4, 5, 6, 7 e 11 del piano. Produttori:
Yealink, Poly, Snom e Grandstream confermati; **Fanvil non confermato**, quindi si applica il
ripiego del §8.3.

Il giro completo dello script (`run.sh` senza argomenti) chiude con **122 PASS, 0 FAIL**.

## Codici liberi (Step 1)

- Grep sui file `crates/` (sorgenti, test, snapshot): `*76`, `*78` e `*79` non compaiono.
  `SERVICE_CODES` (`config_gen.rs:2359`) ha `*11 *12 *21 *45 *46 *47 *97 *98`. I pattern del
  context interno sono `_*77X!` (`SOUND_RECORD_PATTERN`) e `_*48X!` (`FILTER_PASS_PATTERN`):
  nessuno dei due copre `*76{n}`, `*78` o `*79`.
- Il numero di un interno è un identificatore (`validate_identifier`, `validation.rs:9`: solo
  `[A-Za-z0-9_]`, da 1 a 64 caratteri). Quindi nessun interno può cominciare con `*`, né con
  `*76`, `*78` o `*79`. Come da ruling del preflight, il test di questa regola è nel Task 2
  (`dnd_codes_are_service_codes`).

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`. Gira
  in un container Debian 12 (`DEBIAN_IMAGE`) senza rete, chiamato
  `yggdrasil-spike-presence-dnd-<PID>` e tolto alla fine (`--rm`). La configurazione è quella
  della prova del pezzo 5: directory, `autoload = yes`, ARI con `channelvars =
  CHANNEL(linkedid)`, `features.conf` del prodotto, musica d'attesa `default`, casella `101`.
  In più c'è `queues.conf` con la coda `acme-500` come la scrive `config_gen_apps.rs`:
  operatori `Local/{n}@tenant-acme-sys_agent/n` con `state_interface`
  `hint:{n}@tenant-acme-sys_agent`, `ringinuse = no`,
  `joinempty`/`leavewhenempty = paused,unavailable,invalid`.
- SIPp 3.6.1 (`sip-tester=1:3.6.1-1+b2`, la versione dell'immagine di `packaging/test/sipp`)
  esegue lo scenario `subscribe-feature.xml` della V1.
- Telefoni del tenant `acme`, UA SIP minimo in Python come nei pezzi 4 e 5:
  - A = `acme-100` (5071);
  - B = `acme-101` (5072), con casella; può occupare la postazione;
  - C = `acme-102` (5073);
  - D = `acme-103` (5074), con follow-me;
  - E = `acme-104` (5075);
  - P = `acme-190` (5076), postazione, context `tenant-acme-desk_190`;
  - trunk `acme-prov` su `127.0.0.2:5080`.

  Ogni endpoint ha `subscribe_context = tenant-acme-sys_internal`, come `config_gen.rs`.
- Dialplan scritto a mano (`extensions.conf`) con i passi e l'ordine della spec:
  - §6.2: controllo prima del follow-me e di `desk_steps`, uscita «nessuna risposta»;
  - §6.3: codici, `*76{n}`, hint, `sys_dnd`, `sys_dndset`;
  - §6.4: `ygg-dnd`;
  - §7: `*76{p}`, `desk_190`, `as_101`, `sys_hotdesk` ridotto, senza PIN, con i due passi nuovi;
  - ring group `600` (102 e 104, «tutti», 8 s), con il controllo nelle gambe `m1`/`m2`;
  - coda `500` con attesa massima 8 s;
  - `sys_agent` con l'hint combinato e il `GotoIf` di difesa;
  - `sys_dial` e `sys_dleg` del pezzo 4.
- Driver `spike.py`:
  - fa la parte dell'app `yggdrasil-calls`: sessioni del pezzo 4, copiate dalla prova del
    pezzo 5. Annota ogni `StasisStart` con `YGG_SC_DIAL` e `YGG_SC_ORIGIN`;
  - fa la parte del server: richieste a `ygg-dnd` come farà `AstDbClient::dnd`;
  - registra su `app=yggdrasil&subscribeAll=true` gli eventi delle fixture;
  - legge AstDB e gli stati dalla CLI (`database get`, `queue show`) e da
    `GET /deviceStates`.
- Uso: `packaging/test/sipp/spike-presence-dnd/run.sh [v1 … v8 fx]`. Gli esiti vanno in `out/`
  (ignorata da git): `spike.log`, `asterisk-full.log` con il traffico SIP, i file di SIPp,
  `fixtures/`.

## V1 — `as-feature-event` — REALIZZABILE

SIPp (`acme-105`) manda due SUBSCRIBE `Event: as-feature-event` al proprio AOR:
- CSeq 1: `Accept: application/x-as-feature-event+xml`;
- CSeq 2: con un corpo `SetDoNotDisturb` (`doNotDisturbOn` = `true`).

Esiti:
- **489 Bad Event** a tutti e due i SUBSCRIBE;
- nessuna risposta 2xx;
- `pjsip show subscriptions inbound` vuoto (0 sottoscrizioni attive);
- nel log, un avviso per SUBSCRIBE:
  `WARNING … res_pjsip_pubsub.c: No registered subscribe handler for event as-feature-event from acme-105`.

Asterisk 22.11 non ha un gestore per il pacchetto. Il §8.1 è confermato e la scelta del §8.2
resta. Avvertenza per l'esercizio: un telefono con la «feature key synchronization» accesa
riprova il SUBSCRIBE e scrive questo avviso a ogni tentativo. È un'altra ragione per tenerla
spenta nei file generati (§8.3).

## V2 — hint su `Custom:` e riavvio — REALIZZABILE

Sequenza della prova:
1. B fa SUBSCRIBE `Event: dialog` su `*76101`: risposta 200. Il primo NOTIFY, con la chiave a 0,
   ha `<state>terminated</state>`.
2. Con `on` da `ygg-dnd`, arriva un NOTIFY `confirmed` e `GET /deviceStates` dà `INUSE`.
3. `*79` dal telefono: risposta 200, NOTIFY `terminated`, chiave `0`.
4. `*78`: NOTIFY `confirmed`.
5. Corpo del NOTIFY: `<dialog-info … entity="sip:*76101@127.0.0.1:5060"><dialog
   id="*76101"><state>confirmed</state></dialog></dialog-info>`.

Riavvio con `core restart now`: Asterisk torna (nuovo `startup_time`) e il driver riapre i due
WebSocket. Dopo il riavvio:
- la chiave `ygg/acme/dnd/101` resta `1`;
- lo stato `Custom:ygg-dnd-acme-101` resta `INUSE`, perché Asterisk lo tiene in AstDB sotto
  `CustomDevstate/ygg-dnd-acme-101`;
- un nuovo SUBSCRIBE riceve subito `confirmed`, e un `off` successivo dà `terminated`.

Lo stato sopravvive al riavvio: **il ripiego `light` non serve**. `ygg-dnd` non ha
l'operazione `light`, e il Task 4 non ha `DndOp::Light`.

## V3 — control context `ygg-dnd` — REALIZZABILE CON AVVERTENZA

`POST /channels?endpoint=Local/answer@ygg-dnd&context=ygg-dnd&extension=run&priority=1&timeout=5`
con le variabili `YGG_REQ`, `YGG_SLUG`, `YGG_EXT`, `YGG_OP`, `YGG_SRC` risponde 200. La
risposta arriva come `ChannelUserevent` sul WebSocket dell'app degli eventi (`subscribeAll`),
dal canale **`Local/answer@ygg-dnd-XXXXXXXX;1`**. Fatti verificati (interno 103):

| Operazione | Risposta | Chiave / spia |
|---|---|---|
| `clear` | `YggDndDesk` `status: ok` | assente / `NOT_INUSE` |
| `seed` a chiave assente | `YggDnd` `dnd: 1, prev: 0, source: sync`, con `slug` ed `extension` | `1` / `INUSE` |
| `seed` a chiave presente (`0`) | `YggDnd` `dnd: 0, prev: 0, source: sync` | resta `0` |
| `off` (`panel`) | `YggDnd` `dnd: 0, prev: 1, source: panel` | `0` / `NOT_INUSE` |
| `on` (`tui`) | `YggDnd` `dnd: 1, prev: 0, source: tui` | `1` / `INUSE` |
| `on` a valore uguale | `YggDnd` `dnd: 1, prev: 1` (scritto lo stesso) | `1` / `INUSE` |
| `desk 190` libera | `YggDndDesk` `status: ok` | spia della postazione `NOT_INUSE` |
| `desk 190` occupata da 101 in DND (`hotdesk/190` = 101, `at/101` = 190) | `YggDndDesk` `status: ok` | `INUSE` |
| `desk 190` con `at/101` diverso (non confermata) | `YggDndDesk` `status: ok` | `NOT_INUSE` |
| `desk 101` (non è una postazione) | `YggDnd` `status: error` | — |
| `on 999` (interno inesistente) | `YggDnd` `status: error` | nessuna chiave |
| operazione sconosciuta, slug `acme;x` (filtrato in `acmex`) | `YggDnd` `status: error` | — |
| `clear 999` | `YggDndDesk` `status: ok` (pulizia senza controllo) | — |

Un secondo dopo l'ultima richiesta non resta alcun canale.

Avvertenze, già previste dai ruling del preflight:
1. Il client riconosce le risposte solo se:
   - `ygg-dnd` è in `CONTROL_CONTEXTS`;
   - `YggDnd` e `YggDndDesk` sono fra gli eventi di `deliver`.

   Il canale ha lo stesso formato degli altri control context.
2. Per qualunque operazione, gli errori arrivano come `YggDnd` `status: error`: anche per
   `desk` e `clear`, che a buon fine rispondono `YggDndDesk`. Il client accetta tutti e due i
   nomi d'evento per ogni operazione.
3. Un `YggDnd` di successo non porta `status`: si riconosce da `dnd` e `prev`.

## V4 — chiamata a un interno in non disturbare — REALIZZABILE

L'app `yggdrasil-calls` è connessa e il finto server annota ogni `StasisStart`.

| Caso | Fatti |
|---|---|
| 101 in DND, con casella, postazione 190 occupata da 101 | Nessun INVITE né a B né a P. A riceve 200 dalla casella. Marcatori nell'ordine: `YggStep kind: dnd, extension: 101`, poi `kind: voicemail, mailbox: 101`. Nessun `StasisStart` |
| 102 in DND, senza casella | A riceve **486**; il canale di A chiude con la causa 17. Nessun INVITE a C, nessun `StasisStart`. Dal trunk (rotta in entrata verso 102) il trunk riceve 486 |
| 103 in DND, follow-me attivo, passo finale ring group 600 | Nessun INVITE a D (telefoni di 103) né a B (passo intermedio verso 101). C ed E squillano, E risponde e A è connesso. Marcatori: `dnd` (103), poi `ring_group … result: enter`; nessun `follow_me`. L'unico `StasisStart` è quello del ring group: `YGG_SC_ORIGIN` = `tenant-acme-rg_commerciale,s`, mai `PJSIP/acme-103` |

## V5 — operatore di coda — REALIZZABILE

Hint di `sys_agent`: `exten => 102,hint,PJSIP/acme-102&Custom:ygg-dnd-acme-102`.

Con 102 in DND:
- `queue show acme-500` dà per 102 `(ringinuse disabled) (In use)`, non in pausa;
- A chiama 500: la coda non crea alcun canale `Local/102@tenant-acme-sys_agent` e non manda
  INVITE a C;
- E (104) squilla e risponde;
- dopo la chiamata, 102 resta non in pausa.

Con tutti gli operatori in DND:
- chi chiama entra in coda: `INUSE` non è in `joinempty`;
- aspetta fino all'attesa massima: `queue_exit … reason: timeout` dopo circa 8 s;
- nessun operatore è provato, nessuno va in pausa.

È il comportamento della nota del builder check (§6.2). Il `GotoIf` di difesa in `sys_agent`
non entra mai in gioco: la coda non prova l'operatore.

Nota del 2026-12-10 (Task 2, fix round 1): l'hint sopra con la spia era sbagliato per gli
operatori non registrati; ora l'hint usa `Custom:ygg-dndq-acme-102` (sezione «Fix round 1»).
La V5 ripassa identica con il nuovo hint.

## V6 — membro di ring group — REALIZZABILE CON AVVERTENZA

Con 102 in DND ed E che non risponde:
- nessun INVITE a C, E squilla;
- la gamba `Local/m1@tenant-acme-rg_commerciale-…` (`;1` e `;2`) chiude con la causa 17;
- il ring group **non finisce prima**: la risposta finale ad A arriva dopo 8,0 s, cioè lo
  squillo intero.

Con E che risponde, A è connesso.

Avvertenza: chi chiama, a fine squillo, riceve **486**. `Hangup(${YGG_DIALCAUSE})` prende la
causa 17 della gamba in DND, come accadrebbe con un membro occupato: non è un comportamento
nuovo. Con **tutti** i membri in DND, il `Dial` finisce subito (0,0 s) con `BUSY` e chi chiama
riceve 486 senza squillo. Il marcatore `ring_group … result: no_answer` arriva quindi subito, e
il Task 6 non deve presumere un'attesa.

## V7 — postazione — REALIZZABILE

P sottoscrive `*76190` (la sua spia) e B sottoscrive `*76101`; 101 è in DND.

1. Con la postazione libera, `*76` da P è rifiutato: nessun `YggDnd`, la chiave resta.
2. `*11` da P, con il numero `101#` in INFO: 101 accede. Il `DEVICE_STATE` scritto dentro
   `sys_hotdesk` copia la spia (NOTIFY `confirmed` su `*76190`, `INUSE`).
3. `*76` da P agisce sull'occupante: `YggDnd extension: 101, source: phone`, chiave `0`, NOTIFY
   `terminated` su tutte e due le spie.
4. `*76190`, il tasto della postazione, riaccende 101: `confirmed` su tutte e due.
5. Un `off` dal server (`ygg-dnd`) con 101 alla postazione spegne tutte e due le spie
   (`sys_dndset` copia sulla postazione).
6. `*12`: uscita. La spia della postazione va a `terminated`, quella di 101 resta `confirmed`.

Il ripiego della V7 non serve.

## V8 — suoni — REALIZZABILE

Nel tarball, cioè nei pacchetti installati dall'installatore, ci sono:
- `data/sounds/it/{do-not-disturb,activated,de-activated}.{wav,g722}`;
- `data/sounds/en/…`, gli stessi file.

`*78`/`*79` da A (lingua `it`) e da E (lingua `en`) riproducono
`do-not-disturb`, `activated` e `de-activated` in tutte e due le lingue, senza alcun «does not
exist» nel log. Il ripiego della V8 non serve.

## V9 — fixture — REALIZZABILE

Sei scene registrate dal WebSocket `app=yggdrasil&subscribeAll=true` in
`crates/yggdrasil-server/tests/fixtures/cdr/dnd/<scena>.jsonl`, un evento ARI per riga come
arriva. Come nel pezzo 5, sono tolte le `ChannelVarset` di `RTPAUDIOQOS*` e di `SIPDOMAIN`.
`SIPDOMAIN` era l'unico indirizzo IP della rete di prova (`127.0.0.1`): nelle fixture non c'è
alcun indirizzo IP. Lo stato (chiave, follow-me) si prepara prima della registrazione, quindi
nelle fixture non ci sono i canali di controllo.

| Scena | Cosa | Righe | Marcatori e fatti |
|---|---|---|---|
| `dnd_voicemail` | A → 101 in DND con casella; risposta della casella, 3 s, A riaggancia | 26 | `dnd` (101), `voicemail` (101), `voicemail_end` |
| `dnd_busy` | A → 102 in DND senza casella | 9 | `dnd` (102); `ChannelDestroyed` di `PJSIP/acme-100-…` con `cause: 17` |
| `dnd_follow_me_final` | A → 103 in DND, follow-me attivo, passo finale ring group 600; E risponde | 288 | `dnd` (103), `ring_group … result: enter`, `ring_group … result: answered, member: 104`; nessun `follow_me` |
| `dnd_ring_group_member` | A → 600 con 102 in DND; E risponde | 242 | `ring_group` `enter` e `answered` (104); **nessun marcatore `dnd`**: la gamba `Local/m1@tenant-acme-rg_commerciale-…;1`/`;2` chiude con `cause: 17` |
| `dnd_queue_agent` | A → 500 con 102 in DND; E risponde | 129 | `queue` (500); **nessun marcatore `dnd`** e nessun canale per 102: la coda non lo prova |
| `dnd_toggle_code` | A compone `*76` (100 da spento ad acceso) | 44 | nessun `YggStep`; `ChannelUserevent` `YggDnd` dal canale `PJSIP/acme-100-…`: `slug: acme, extension: 100, dnd: 1, prev: 0, source: phone, req:` (vuoto) |

## Produttori: DND locale e feature key synchronization (Step 6)

Solo fonti del produttore: documentazione di supporto, guide dell'amministratore,
riferimenti dei parametri, modelli di configurazione e note di rilascio ufficiali.

| Produttore | DND locale spento | Fonte (versione) | Feature key sync |
|---|---|---|---|
| Yealink | `features.dnd.allow = 0`: «0-Disabled, DND cannot be activated, and users are not allowed to configure DND on the phone» (predefinito 1) | Yealink Support, «Do Not Disturb (DND)», https://support.yealink.com/docs/t74lte/do-not-disturb-dnd/b6b94541f6b84a58b8d89f19b3ae2656 (firmware non indicato nella pagina). Note di rilascio V84: il parametro (0/1, predefinito 1) ha la precedenza su `features.dnd.feature_key_sync.enable`, https://support-cdn.yealink.com/attachment/upload/attachment/2020-3-16/6/cf676fee-8e9e-4873-b0e1-4b207d8246bd/Yealink_Android_Based_IP_Phones_Release_Notes_Of_Version_V84.pdf | `features.feature_key_sync.enable` (globale) e `account.X.feature_key_sync.enable` (per account, prevale), predefinito **0**: con 1 il telefono manda il SUBSCRIBE `as-feature-event`. `features.dnd.feature_key_sync.enable` vale 1, ma conta solo con la sincronizzazione accesa (stessa pagina) |
| Poly | `feature.doNotDisturb.enable = 0` (predefinito 1; «Change causes system to restart or reboot») | Poly UC Software 6.4.0 Administrator Guide (settembre 2021, 3725-42644-012A), «Do Not Disturb Parameters», p. 263, https://kaas.hpcloud.hp.com/pdf-public/pdf_9122088_en-US-1.pdf; uguale in Poly Edge E Series Parameter Reference Guide PVOS 8.2.1, https://kaas.hpcloud.hp.com/pdf-public/pdf_10488574_en-US-1.pdf | `voIpProt.SIP.serverFeatureControl.dnd`, predefinito **0** («Disable server-based DND»; con 1 «Server and local phone DND are synchronized»). Stesse fonti |
| Snom | `no_dnd` = `on` (interfaccia web «Block DND»; valori `on`/`off`, predefinito `off`; forma XML `<no_dnd perm="…">on</no_dnd>`) | Snom Service Hub, pagina dell'impostazione `no_dnd`, https://service.snom.com/spaces/wiki/pages/234342517/no_dnd (serie D; nessuna versione indicata) | non richiesta |
| Grandstream | `P8446 = 0` («Enable DND Feature. 0 - No, 1 - Yes. Default is 1»). Con «No» l'utente non può accendere il DND dal tasto MUTE, da un MPK o dal menu | Modelli di configurazione ufficiali, `config-template-12022026.zip` da https://www.grandstream.com/support/tools: `grp261x_2x_3x_5x_7x_config_1.0.13.127.txt`, `grp26xx_config_1.0.15.23.txt`, `gxp2130_40_60_70_35_config_1.0.11.106.txt`. Note di rilascio GXP21xx 1.0.9.63 («DISABLE DND FEATURE», P8446), http://firmware.grandstream.com/Release_Note_GXP21xxColor_1.0.9.63.pdf. Guida GRP261x 1.0.5.93, opzione web «Enable DND Feature» | non richiesta |
| Fanvil | **non confermato**. La documentazione ufficiale trovata descrive solo lo stato del DND, cioè l'interfaccia web «DND Mode»/«Enable DND» per telefono o per linea. Non descrive un parametro che impedisca di accenderlo, né il suo nome nel formato `sysConf` | — | non richiesta |
| Gigaset (DECT) | nessun parametro (spec §8.3) | — | — |

Ripiego del §8.3 per Fanvil: nessuna riga del DND locale nel file generato, solo il tasto e i
codici. Il README elenca Fanvil fra gli «allineati solo con il tasto». Nessun parametro
inventato.

## Vincoli per i task successivi

Le stesse note, datate 2026-12-10, sono nella spec e nei task del piano.

- **Task 2 (dialplan)**:
  - `ygg-dnd` senza `light`;
  - errori sempre `UserEvent(YggDnd,req: …,status: error)`, anche per `desk` su un numero che
    non è una postazione;
  - `clear` senza controllo d'esistenza;
  - `seed` a chiave presente: `YggDnd` con `dnd` = `prev` = valore e `source: sync`;
  - `YGG_SRC` filtrato con `FILTER(a-z,…)`.

  I due passi di `sys_hotdesk` funzionano (V7): all'accesso, `DEVICE_STATE` della spia della
  postazione dalla chiave dell'occupante; all'uscita, `NOT_INUSE`. Per i codici da una
  postazione basta il `YGG_CALLER` che il context `as_` imposta già. Nessun ripiego per suoni,
  spia o code.
- **Task 4 (ARI)**:
  - la risposta arriva dal `;1` di `Local/answer@ygg-dnd-XXXXXXXX`;
  - `ygg-dnd` va in `CONTROL_CONTEXTS`, `YggDnd` e `YggDndDesk` in `deliver` (ruling del
    preflight, confermato);
  - per ogni operazione il client accetta i due nomi d'evento: `status: error` è sempre
    `YggDnd`;
  - nessun `DndOp::Light`.
- **Task 5 (provisioning)**:
  - righe del DND locale per Yealink `features.dnd.allow = 0`, Poly
    `feature.doNotDisturb.enable = 0`, Snom `no_dnd` = `on`, Grandstream `P8446 = 0`;
  - Fanvil senza riga (ripiego del §8.3).

  Il test `feature_key_sync_never_enabled` controlla i nomi ufficiali, assenti o `0`:
  - Yealink: `features.feature_key_sync.enable` e `account.X.feature_key_sync.enable`, e non
    `account.X.feature_key_sync`;
  - Poly: `voIpProt.SIP.serverFeatureControl.dnd`.
- **Task 6 (storico)**:
  - `dnd_ring_group_member` e `dnd_queue_agent` non hanno il marcatore `dnd`. Il membro in DND
    si vede solo dalla gamba `Local/m{i}` chiusa con `cause: 17`; l'operatore in coda non si
    vede affatto;
  - le frasi dello storico per queste due scene restano quelle di oggi (ring group risposto da
    104, coda risposta), e i test lo controllano;
  - in `dnd_follow_me_final` il passo finale è il **ring group 600**, non una coda. Il test
    aspetta `dnd` e poi i passi del ring group, al posto dei «passi della coda» dello Step 1;
  - in `dnd_busy` il canale di chi chiama chiude con la causa 17;
  - con tutti i membri di un ring group in DND, il `no_answer` del ring group arriva subito.
- **Task 7 (servizio)**:
  - gli `YggDnd` del telefono arrivano dal canale `PJSIP/…` di chi chiama, con `source: phone` e
    `req` presente ma **vuoto**: si trattano come cambi dal telefono, mai come risposte;
  - le risposte alle richieste hanno `req` pieno e vengono dai canali `Local/answer@ygg-dnd-…`;
  - lo stato della spia sopravvive al riavvio (V2): la riconciliazione non riscrive le spie
    degli interni, e il `desk` delle postazioni resta come da spec.
- **Task 11 (e2e)**: un SUBSCRIBE `as-feature-event` riceve 489 e lascia nel log l'avviso
  `No registered subscribe handler for event as-feature-event from {endpoint}`. La sezione
  `f4f` non lo deve contare come errore.
- **Task 12 (documenti)**: nel README, Fanvil va fra gli «allineati solo con il tasto». La
  nota sulle code resta quella del builder check: tutti in DND vuol dire attesa fino
  all'uscita a tempo.

## Fix round 1 (Task 2) — device delle code — REALIZZABILE

Problema: l'hint di `sys_agent` univa la spia `Custom:ygg-dnd-acme-{n}`, che spenta vale
`NOT_INUSE`. Nell'unione degli stati `NOT_INUSE` batte `UNAVAILABLE`: dopo il primo spegnimento
del DND (o un `clear`) un operatore con il telefono non registrato valeva `Idle` per la coda.

Correzione provata: un device solo per le code, `Custom:ygg-dndq-acme-{n}`, `INUSE` con il DND
acceso e `UNAVAILABLE` spento (come `Custom:yggat-…`). Lo scrivono `sys_dndset` (subito dopo la
spia) e `clear` di `ygg-dnd`. L'hint di `sys_agent` è
`PJSIP/acme-{n}&Custom:ygg-dndq-acme-{n}`; la spia `*76{n}` resta `INUSE`/`NOT_INUSE`.

Ambiente in più: il telefono G = `acme-106` (5091) con un AOR senza contatto (non registrato,
ma chiama: `identify_by = username`); le code `acme-501` (solo 106) e `acme-502` (solo 102),
come la 500 (`ringinuse = no`, `joinempty`/`leavewhenempty = paused,unavailable,invalid`,
attesa massima 8 s); per confronto, l'hint di prima in `spike-oldhint` (`9106`). Prova `r1`
di `spike.py`; giro completo `run.sh`: 149 PASS, 0 FAIL.

Esiti:
- **(a) non registrato, DND spento dopo `*76` acceso e spento** (dal telefono di 106):
  - acceso: `dndq` `INUSE`, hint `InUse`;
  - spento: spia BLF `NOT_INUSE`, `dndq` `UNAVAILABLE`, hint `106@sys_agent` `Unavailable`,
    `queue show acme-501` dà 106 `(Unavailable)`;
  - l'hint di prima (`PJSIP/acme-106&Custom:ygg-dnd-acme-106`) nello stesso momento vale
    `Idle`: è il difetto;
  - A chiama 501: `QUEUESTATUS` `JOINEMPTY` in 0,0 s, nessun canale `Local/106@…sys_agent`.
- **(b) registrato, DND spento** (102, `*76` acceso e spento): `dndq` `UNAVAILABLE`, hint
  `Idle`; A chiama 502: la coda crea `Local/102@tenant-acme-sys_agent`, C squilla e risponde.
- **(c) registrato, DND acceso** (102): `dndq` `INUSE`, hint `InUse`; A chiama 502: nessun
  canale verso `sys_agent`, nessun INVITE a C, uscita a tempo (`TIMEOUT`) dopo 8,0 s; 102 non
  va in pausa (V5 invariata).
- `clear`: `dndq` torna `UNAVAILABLE`, la spia `NOT_INUSE`.
- Device della coda mai scritto (interno nuovo, nessun DND né `clear`): stato `UNKNOWN`; l'hint
  con un PJSIP non registrato resta `Unavailable`. Non serve seminare il device alla
  generazione.
- Prima di ogni DND (dopo il `clear` iniziale) 106 è `Unavailable` e la 501 rifiuta con
  `JOINEMPTY`.

`JOINEMPTY` e non `JOINUNAVAIL`: con un solo operatore irraggiungibile Asterisk 22.11 dà
`JOINEMPTY`; il dialplan della coda tratta i due allo stesso modo (uscita «nessun operatore»).
