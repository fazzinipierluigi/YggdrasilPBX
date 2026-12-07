# Prove preliminari del nome del chiamante dalla rubrica (Fase 3, pezzo 6, Task 1)

Cancello del piano `docs/superpowers/plans/2026-12-07-phase3-contacts.md`, domande della spec
§20. Esito: **il cancello passa** (`CURL()` rispetta il tempo massimo di 2 s e la chiave si tiene
fuori dai log con la configurazione di release), con le correzioni in «Vincoli per i task
successivi» e due riserve (verbosità ≥ 3, corpo parziale).

## Come si riproduce

```
packaging/test/sipp/spike-contacts/run.sh [TARBALL]
```

Un solo container Debian 12 (`ygg-spike-p6-ast`, immagine `ygg-spike-p6:latest`) con l'Asterisk
22.11.0 della release (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`, estratto come
`spike-security`), Asterisk avviato come utente `yggdrasil` con umask 0022. Dentro: server HTTP di
prova `httpd.py` (127.0.0.1:8090, modi `ok`, `empty`, `403`, `500`, `403b`/`500b` con corpo,
`slow:N`, `mute`, `drip`, `long:N`; registra ogni richiesta con tutte le intestazioni), due
telefoni SIPp UAS (101 su 5070, 102 su 5071; 103 su una porta chiusa), il «provider» SIPp UAC
(`uac.xml`, dati da CSV) e un collettore ARI finto (`listen.py`, `subscribeAll=true`). Rete Docker
bridge predefinita (serve un indirizzo che non risponde). `extensions.conf` ha la subroutine
`cnam` secondo la spec §9.2 più due varianti (`cnam-path` con la chiave nel percorso,
`cnam-execif`); il tempo di `CURL()` si legge da `Log(NOTICE,CNAMT us=…)` con
`STRFTIME(,,%s%6q)`. L'evidenza completa è `out/run.log` (ignorata da git); gli estratti qui
sotto vengono da lì. A fine prova il container si rimuove; l'immagine `ygg-spike-p6:latest` resta
(la riusa solo una rilettura della prova, nessun task successivo).

La subroutine provata:

```
[cnam]
exten => s,1,GotoIf($["${YGG_LOOKUP}" = ""]?out)
 same => n,Set(T0=${STRFTIME(,,%s%6q)})
 same => n,Set(CURLOPT(conntimeout)=1)
 same => n,Set(CURLOPT(httptimeout)=1)
 same => n,Set(CURLOPT(httpheader)=X-Ygg-Key: ${YGG_LOOKUP_KEY})
 same => n,Set(R=${CURL(${YGG_LOOKUP}/cnam/prova?n=${URIENCODE(${CALLERID(num)})}&c=${URIENCODE(${CALLERID(name)})}&d=${URIENCODE(${ARG1})})})
 same => n,GotoIf($[${LEN(${R})} = 0]?out)
 same => n,Set(CALLERID(name)=${R})
 same => n(out),Return()
```

(nella prova ci sono in più `T0`, il `Log` dei tempi e le variabili `YGG_CT`, `YGG_HT`, `YGG_FC`
per variare i timeout; il `Gosub` è `Gosub(cnam,s,1(extension:101))`).

## 1. Moduli e tempi (spec §20.1 e §20.2)

```
$ asterisk -rx "module show like curl"
func_curl.so        Load external URL            1  Running  core
res_config_curl.so  Realtime Curl configuration  0  Running  core
res_curl.so         cURL Resource Module         3  Running  core
$ asterisk -rx "module show like func_uri"
func_uri.so         URI encode/decode dialplan functions  1  Running  core
$ asterisk -rx "module show like app_queue"   -> app_queue.so Running
$ asterisk -rx "dialplan eval function URIENCODE(Rossi&Figli/é(+39))"
Result: Rossi%26Figli%2F%C3%A9(%2B39)
```

`func_curl`, `res_curl`, `func_uri` sono nell'artefatto: nessun ripiego sul dialplan generato.
`URIENCODE` lascia `(` e `)` e codifica `+` come `%2B`: il server deve decodificare la query
(l'estrattore `Query` di axum lo fa).

Latenza (SIPp: 100 chiamate al DID, 5 al secondo; poi 100 a 20 al secondo con fino a 30
contemporanee; server sempre 200 immediato con 11 byte):

| Misura | mediana | 95° percentile | massimo |
|---|---|---|---|
| `CURL()` nel dialplan, 5/s (µs, da `STRFTIME %6q`) | 2 008 | 2 458 | 5 075 |
| `CURL()` nel dialplan, 20/s, 30 contemporanee (µs) | 1 854 | 2 092 | 4 006 |
| INVITE → 180 del provider, globale vuota (ms) | 3,0 | 6,0 | 21 |
| INVITE → 180 del provider, con `CURL()` (ms) | 5,5 | 9,0 | 9 |

Latenza aggiunta: circa 2 ms alla mediana, 2,5 ms al 95° percentile. Il server ha ricevuto
100 richieste su 100 chiamate. Con server muto, 10 chiamate contemporanee finiscono tutte dopo
1,001-1,003 s: `CURL()` blocca solo il proprio canale, non si serializzano.

## 2. Timeout e risposte (spec §20.3 e §20.4)

Opzioni di `CURLOPT` (da `core show function CURLOPT`): `conntimeout` (secondi per la
connessione), `dnstimeout` (secondi per la risoluzione), `httptimeout` (secondi per la risposta
HTTP), `httpheader` (aggiunge un'intestazione, chiamate multiple ne aggiungono più d'una),
`failurecodes` (elenco di codici HTTP da trattare come errore). **Non esiste `failonerror`.**
Unità: secondi, anche frazionari.

| Caso (httptimeout 1, conntimeout 1) | tempo di `CURL()` | valore |
|---|---|---|
| 200 immediato | 2,0 ms | corpo |
| 200 a corpo vuoto | 1,8 ms | vuoto |
| 403 / 500 senza corpo | 2,1 ms | vuoto |
| 403 / 500 **con corpo** (`ERRORE-DEL-SERVER`) | 2,0 ms | **il corpo**: diventava il nome nel `From` |
| 403 / 500 con corpo, `failurecodes=403,500` | 2,0-2,5 ms | vuoto |
| server muto (accetta, non risponde) | 1,002 s | vuoto |
| risposta lenta (3 s) | 1,003 s | vuoto |
| corpo a goccia (1 byte ogni 0,4 s, 4 s) | 1,001 s | **3 byte parziali** (`xxx`) |
| porta chiusa (127.0.0.1:9) | 1,3 ms | vuoto |
| indirizzo che non risponde (10.255.255.1), conntimeout 1 / 2 con httptimeout 1 | 1,002 s / 1,003 s | vuoto |
| lo stesso con httptimeout 5, conntimeout 1 / 2 | 1,002 s / 2,001 s | vuoto |
| nome host che non si risolve | 2,7 ms | vuoto |
| server muto, httptimeout 1 / 2 / 0,5 / 1500 | 1,002 s / 2,003 s / 0,501 s / 60,003 s | vuoto |

Quindi: l'unità è il secondo (1500 non è millisecondi: la chiamata aspetta finché lo ferma SIPp
a 60 s); `httptimeout` è un tempo totale della richiesta, connessione compresa (il caso a goccia
si interrompe a 1 s con il corpo già arrivato; l'indirizzo che non risponde con conntimeout 2 e
httptimeout 1 si ferma a 1 s). Con 1/1 il caso peggiore è 1,003 s, sotto il limite di 2 s della
spec. Ogni errore lascia la chiamata viva: la subroutine ritorna, il nome resta quello del
provider e la chiamata squilla (verificato: `Successful call` in tutti i casi).

`CURLOPT(httpheader)` esiste in 22.11: il server riceve `X-Ygg-Key: <chiave>` accanto a `Host`,
`User-Agent: asterisk-libcurl-agent/1.0` e `Accept: */*`. Le chiamate a `CURLOPT(httpheader)`
**si sommano nello stesso canale**: con due `Gosub` nella stessa chiamata il server riceve
due intestazioni `X-Ygg-Key` (prova del DID `...108`). Un canale nuovo (nuova chiamata) parte
pulito.

**Log di Asterisk** (`logger.conf` della release: `notice,warning,error,verbose`, verbosità
predefinita):

- Un errore di `CURL()` **scrive l'URL completo nel log** come `WARNING`, query compresa:
  `func_curl.c: Operation timed out after 1000 milliseconds with 0 bytes received
  ('http://127.0.0.1:8090/cnam/prova?n=%2B390212345678&c=Chiamante&d=extension%3A101')`. Con la
  chiave nel percorso (variante `cnam-path`, server muto) la riga contiene la chiave in chiaro
  (`.../cnam/0123456789abcdef0123456789abcdef/prova?...`): la **chiave nel percorso è esclusa**.
- Con la chiave nell'intestazione: zero occorrenze della chiave in `asterisk.log` e in
  `stdout.log` dopo tutte le prove (`conteggio nel log: asterisk.log=0 stdout.log=0`), anche con
  403, server muto e porta chiusa. Un 403 senza errore di trasporto non scrive nulla.
- **Riserva**: con `verbose(5)` nel `logger.conf` (verbosità 3 o più) la riga
  `Executing [s@cnam:6] Set("PJSIP/prov-…", "CURLOPT(httpheader)=X-Ygg-Key: 0123…")` mostra la
  chiave. Il supervisore non alza la verbosità; resta una scelta dell'operatore (alle stesse
  verbosità il log mostra già numeri e nomi di ogni chiamata). Non c'è modo di nascondere
  l'argomento di `Set`. Ripiego provato e scartato: `CURLOPT(httpheader)` globale scritto da ARI
  (`POST /asterisk/variable?variable=CURLOPT(httpheader)`) funziona su tutti i canali ma
  **accumula** un'intestazione a ogni scrittura (due `POST`, due `X-Glob`), incompatibile con la
  riscrittura ogni 30 s.
- L'URL dell'avviso contiene `n` (numero chiamante), `c` (nome del provider) e `d`: nessun dato
  del contatto (il nome della rubrica non è mai nell'URL, solo nella risposta).

## 3. Globali e nome (spec §20.5 e §20.6)

Variabili scritte con `POST /ari/asterisk/variable?variable=…&value=…` (204; la lettura con `GET`
restituisce `{"value":…}`; il percorso `/ari/variable` dà 404):

- `module reload pbx_config.so` da CLI: `YGG_LOOKUP` e `YGG_LOOKUP_KEY` **restano**.
- `dialplan reload`: restano.
- Sequenza del supervisore (`PUT /ari/asterisk/modules/{m}` per `res_pjsip.so`, `pbx_config.so`,
  `res_musiconhold.so`, `app_queue.so`, `app_voicemail.so`, tutti 204): restano; la chiamata
  successiva trova il nome (`CNAMT … len=13`).
- Riavvio di Asterisk (SIGTERM, nuovo processo): **spariscono** (`{"value":""}`), e anche la
  connessione WebSocket di ARI cade. La chiamata subito dopo parte lo stesso (il `Gosub` ritorna
  subito con `YGG_LOOKUP` vuota, nome del provider). Riscritte le due variabili, il nome torna
  alla chiamata successiva. `extensions.conf` generato non ha `[general]`: nessun
  `clearglobalvars`.
- Una `POST` con `value` vuoto azzera la variabile (`{"value":""}`).

Nome verso l'interno (risposta del server → `Set(CALLERID(name)=${R})` → `From` dell'INVITE al
101, letto dal log di SIPp UAS):

| Risposta del server | `From` ricevuto dall'interno |
|---|---|
| `José Müller-Łukasz Ñandú` | identico |
| `L'Oréal S.p.A.` | identico |
| `Rossi & Figli` | identico |
| `A/B (Srl) +39 - 3.5` | identico |
| `Smith, John "JJ"; $x ${EXTEN} \ \| } {` | `"Smith, John \"JJ\"; $x ${EXTEN} \\ \| } {"` (virgolette e barra rovesciata con escape, `${EXTEN}` resta letterale: nessuna riespansione) |
| `Mario,Rossi)` | identico |
| `日本語 Тест` | identico |

Lunghezza: nessun limite pratico di Asterisk fra 50 e 2 000 byte (la riga `From` cresce di
conseguenza; oltre 4 096 byte SIPp tronca la lettura). Il limite di 50 caratteri è tutto del
server (`dialplan_safe_name`). Variante `cnam-execif` (`ExecIf(...?Set(CALLERID(name)=${R}))`):
con `Rossi, Mario (Srl)` ha funzionato, ma non è stata provata con virgolette: la forma sicura
è `GotoIf($[${LEN(${R})} = 0]?out)` seguita da un `Set` semplice (provata con tutti i casi
sopra, ostili compresi).

Nome del provider (`From` dell'INVITE, `trust_id_inbound` assente come nei trunk generati, che
hanno solo `send_pai`): il server vede `c=<nome del From>` **prima** del `Gosub`, con `n` il
numero (`+390212345678`) e `d=extension:101`. Con un `P-Asserted-Identity` presente nell'INVITE il
nome visto è ancora quello del `From` (`Provider Ñame`, non `PAI Name`): il PAI è ignorato.
`From` senza nome: `c` vuoto. Nome del provider con apostrofo, `&` e parentesi arriva intatto
nell'URL (codificato). Un nome di 200 caratteri arriva troncato a 79 (limite di Asterisk sul
display name del `From` del provider).

## 4. Destinazioni e registro (spec §20.7)

Il nome impostato dalla subroutine prima della destinazione arriva ai membri:

- ring group `Dial(PJSIP/101&PJSIP/102)`: 101 e 102 ricevono `From: "Rossi Mario"`.
- `Queue(q1)` con membri statici 101 e 102: entrambi ricevono `"Rossi Mario"`.
- follow-me come `Dial` in sequenza (prima gamba 103 irraggiungibile, poi 102): 102 riceve
  `"Rossi Mario"` (la seconda gamba; la prima prova con 101 diretta l'aveva già mostrato).
- Nota: `app_queue` si carica solo con un `queues.conf` presente (nella prova ce n'è uno; nel
  prodotto lo scrive la generazione).

Collettore ARI (`subscribeAll=true`, come il collettore del registro), una chiamata con il
nome del provider `Chiamante` e il nome della rubrica `Rossi Mario`:

```
ChannelCreated   nome='Chiamante' x1
ChannelDialplan  nome='Chiamante' x12
ChannelCallerId  nome='Rossi Mario' x1      <- evento nuovo dopo il Set
ChannelVarset    nome='Rossi Mario' x37
Dial             nome='Rossi Mario' x3      <- caller del Dial
ChannelConnectedLine nome='Rossi Mario' x1  <- gamba verso l'interno
```

Il collettore **vede** il nome cambiato (evento `ChannelCallerId` e snapshot dei canali
successivi). Poiché il registro risolve comunque da sé (spec §11), il Task 5 deve evitare che il
nome del provider nel record si sovrapponga a quello della rubrica o viceversa: il nome dal
registro viene dal contatto, non dall'evento.

## 5. Rust (spec §20.8)

Da crates.io (API, 2026-12-07):

| Crate | Versione | Pubblicata | Licenza | Note |
|---|---|---|---|---|
| `csv` | **1.4.0** (1.x più recente) | 2025-10-17 (più vecchia di due settimane) | Unlicense OR MIT | dipende da `csv-core` 0.1.13 (2025-10-17), `itoa` 1.0.18, `ryu` 1.0.23, `serde` 1.0.229, tutti già in `Cargo.lock` tranne `csv`/`csv-core`; rust 1.73 |
| `encoding_rs` | **0.8.42** nel `Cargo.lock` | 2026-09-24 | (Apache-2.0 OR MIT) AND BSD-3-Clause | già transitiva (via `reqwest`); esistono la 0.8.43 e la 0.8.44 (2026-10-30), ma si resta alla versione del `Cargo.lock` come chiede la spec |
| `unicode-normalization` | **0.1.25** nel `Cargo.lock` | 2025-10-30 | MIT OR Apache-2.0 | già transitiva (via `idna`); esiste la 0.1.26 (2026-10-16), ma si resta alla versione del `Cargo.lock` |

`rustc` è 1.100.0, sopra tutti i `rust-version`. Il workspace non ha `deny.toml` e non risulta
un controllo di licenze: l'unica voce da annotare è `csv-core`/`csv` Unlicense OR MIT e la
licenza composta di `encoding_rs` (già in uso).

## Vincoli per i task successivi

Ogni voce: contraddizione o precisazione rispetto a spec e piano, correzione, task che la applica.

1. **Forma della subroutine (spec §9.2, Task 5, `config_gen_contacts.rs`).** Usare la forma
   provata, senza `ExecIf` per l'impostazione del nome:
   `GotoIf($["${YGG_LOOKUP}" = ""]?out)` → `Set(CURLOPT(conntimeout)=1)` →
   `Set(CURLOPT(httptimeout)=1)` → `Set(CURLOPT(failurecodes)=…)` →
   `Set(CURLOPT(httpheader)=X-Ygg-Key: ${YGG_LOOKUP_KEY})` →
   `Set(R=${CURL(${YGG_LOOKUP}/cnam/{slug}?n=${URIENCODE(${CALLERID(num)})}&c=${URIENCODE(${CALLERID(name)})}&d=${URIENCODE(${ARG1})})})` →
   `GotoIf($[${LEN(${R})} = 0]?out)` → `Set(CALLERID(name)=${R})` → `out: Return()`.
   Il `Gosub` esce sempre con `Return`, in ogni ramo.
2. **Opzioni di `CURLOPT` (spec §9.2, Task 5).** Nomi esatti: `conntimeout` e `httptimeout`, in
   **secondi**, valore 1 per 1 s; `httptimeout` copre l'intera richiesta (connessione compresa),
   quindi il caso peggiore è 1 s (misurato 1,003 s). `dnstimeout` non serve (URL con IP
   letterale). Non esiste `failonerror`: usare `failurecodes` (vedi 3).
3. **Risposte di errore (spec §9.1, Task 5 e Task 4).** `CURL()` restituisce il **corpo anche con
   403 e 500**: un corpo sbagliato diventerebbe il nome. Il listener risponde 403 sempre a corpo
   vuoto (come la spec), e la subroutine aggiunge `Set(CURLOPT(failurecodes)=400,401,403,404,500,502,503)`
   **[ASSUNZIONE]**: provata con `403,500`; la lista estesa è la stessa sintassi (elenco separato
   da virgole), da riprovare nella prova end-to-end 16t.
4. **Chiave nell'intestazione, mai nel percorso (spec §9.1 «o nel percorso», Task 2 e 5).**
   Intestazione `X-Ygg-Key`; la chiave nel percorso finirebbe in chiaro nel `WARNING` di
   `func_curl` a ogni errore. Il server non deve mai mettere il nome del contatto nell'URL
   (solo nella risposta): l'URL compare nei log di Asterisk a ogni errore di `CURL()`.
5. **Un solo `CURL()` per chiamata (Task 5; Task del pezzo 7).** `CURLOPT(httpheader)` si somma
   nello stesso canale: un secondo `Gosub` nella stessa chiamata duplica `X-Ygg-Key`. Nel
   pezzo 7 (contatti personali) il secondo lookup deve riusare il canale con una guardia (una
   variabile di canale «già impostato») oppure passare da un solo `Gosub` che cerca entrambi.
6. **Chiave e verbosità (Task 8, documenti).** Il file di log non contiene la chiave con la
   verbosità predefinita; a verbosità 3 o più la riga `Executing … Set(CURLOPT(httpheader)=…)`
   la mostra. Scriverlo nei documenti operativi (non alzare la verbosità in produzione; la
   chiave è comunque rigenerata a ogni avvio del servizio e vale solo su 127.0.0.1). Nessun
   ripiego con `CURLOPT` globale (accumula le intestazioni a ogni riscrittura).
7. **Globali (spec §9.3/§22.4, Task 2 `lifecycle.rs`).** `POST /ari/asterisk/variable` (non
   `/ari/variable`, 404). Sopravvivono a `module reload pbx_config`, `dialplan reload` e alla
   sequenza del supervisore; spariscono al riavvio di Asterisk, insieme al WebSocket di ARI. La
   riscrittura ogni 30 s (variabili che si sostituiscono, nessun accumulo) più quella a ogni
   connessione di ARI è confermata e sufficiente; fino alla riscrittura il `Gosub` ritorna subito
   senza ritardo né errore. Scrivere prima `YGG_LOOKUP_KEY` e poi `YGG_LOOKUP` così una
   chiamata non trova l'indirizzo senza la chiave (**[ASSUNZIONE]**: la chiave vuota produce un
   403 innocuo, non provato).
8. **Frequenza della riscrittura delle globali (Task 2).** Confermati i 30 s; nessun motivo per
   scendere. Con la riscrittura tutte le variabili sono scritte come stringhe: `YGG_LOOKUP` è
   `http://127.0.0.1:<porta>` senza barra finale.
9. **Il nome nel `From` (Task 5, `dialplan_safe_name`).** Asterisk lascia passare ogni
   carattere UTF-8 e mette l'escape a `"` e `\` nel `From`; `${...}` nel valore non si
   riespande. Nessun limite di Asterisk sotto i 2 000 byte. Il filtro lato server
   (lettere/cifre Unicode, spazio, `. - ' & / ( ) +`, 50 caratteri) resta quello della spec §7.4
   e resta obbligatorio: è la sola difesa contro nomi con virgolette o `$`.
10. **Nome del provider (spec §5, Task 5 `se_manca`).** Il nome del `From` del provider è già in
    `CALLERID(name)` prima del `Gosub` e arriva al server come `c`; il `P-Asserted-Identity`
    è ignorato con la configurazione dei trunk generati (`send_pai` soltanto). L'opzione
    `se_manca` si decide sul server: `c` vuoto o uguale al numero = manca. **[ASSUNZIONE]**:
    non provato il caso di un provider che manda il numero come nome del `From`.
11. **Corpo parziale (Task 4, listener).** Se la risposta arriva a metà allo scadere di
    `httptimeout` il nome parziale viene usato. Il listener risponde con `Content-Length` e il
    corpo in una sola scrittura (≤ 50 caratteri): con 500 ms lato server contro 1 s di `httptimeout`
    il caso non si presenta; non aggiungere risposte a blocchi.
12. **Percent-encoding (Task 4).** `URIENCODE` codifica `+` come `%2B`: il listener decodifica
    la query (`Query` di axum). `n` arriva con il `+` iniziale se il provider lo manda.
13. **Registro (spec §11, Task 5 `cdr/writer.rs`).** Il collettore ARI vede il nome della
    rubrica (`ChannelCallerId` e `Dial.caller`) dopo il `Gosub`. Il record resta corretto solo se
    il nome della parte `External` viene sempre dal contatto cercato dal registro (anche con
    `mai`) e il nome dell'evento non lo sovrascrive; vale come caso da provare nei test del Task 5.
14. **`queues.conf` (Task 5, prova 16t).** `app_queue` si carica solo con un `queues.conf`
    presente, e anche `app_followme` avrebbe bisogno di `followme.conf`: il follow-me del
    prodotto è un `Dial` in sequenza, quindi non serve; nessuna azione, ma la prova 16t non
    deve caricare moduli assenti.
15. **Crate (Task 3).** `csv = "1.4"` (1.4.0, 2025-10-17, Unlicense OR MIT), `encoding_rs`
    alla 0.8.42 e `unicode-normalization` alla 0.1.25 come dipendenze dirette, senza alzare le
    versioni del `Cargo.lock` (nessun aggiornamento, quindi nessun cambio nell'albero se non
    `csv` e `csv-core`, nuovi).
