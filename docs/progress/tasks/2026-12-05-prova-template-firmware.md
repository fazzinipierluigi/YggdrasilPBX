# Prova preliminare dei template e dei firmware (Fase 3, pezzo 3, Task 1)

Data: 2026-12-05. Spec: `docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md`.
Piano: `docs/superpowers/plans/2026-12-05-phase3-templates-firmware.md`, Task 1 (cancello del piano).
Branch `feat/phase3-templates-firmware`, partito da `583d116`.

Nessun telefono vero era disponibile. Le risposte sul motore vengono da test eseguiti
(`crates/yggdrasil-telephony/tests/template_sandbox.rs`) e dal sorgente di `minijinja` 3.1.0;
quelle sul processo figlio da prove sul binario di release in container; quelle sui firmware
dalla documentazione dei produttori e, dove manca o non è raggiungibile, da template di
provisioning pubblici e mantenuti (template ufficiali Grandstream, wazo-provd-plugins,
FusionPBX): in quel caso la risposta è marcata **[ASSUNZIONE]** con la fonte. I fixture in
`crates/yggdrasil-telephony/tests/fixtures/provisioning/firmware/` sono **composti a mano**: il
commento in testa a ogni file lo dice e cita la fonte.

## Deviazioni dalla spec e dal piano (da leggere per prime)

Ognuna ha la correzione e il task che la applica nei «Vincoli per i task successivi» in fondo
(il numero fra parentesi è quello del vincolo).

1. **Serve la feature `serde` di `minijinja`.** In 3.1.0 `Value::from(Serde(x))` (che sostituisce
   `Value::from_serialize`) esiste solo con `serde`; senza, il contesto si costruisce a mano con
   `Value::from(BTreeMap)`. Il processo figlio riceve le variabili in JSON: `serde` è la strada
   naturale. Aggiunta in `Cargo.toml` (V1).
2. **`debug()` esiste anche senza la feature `debug`**: è una globale di `builtins` e, senza
   argomenti, stampa tutto lo stato del rendering, password comprese (verificato). Va tolta con
   `remove_global("debug")`, come la spec prevedeva in condizionale (V1).
3. **I booleani si stampano `True`/`False`** (stile Python): il formatter deve scrivere
   `true`/`false` a mano, come vuole la §8.4 (V1).
4. **`fuel` 100 000 non basta per la regola del 10%**: il template realistico (298 righe, 209
   tasti di un T57W con tre EXP50) ne consuma 12 402, cioè il 12,4%. **`fuel` = 150 000**
   (8,3%); il raddoppio di stringhe resta sotto ~10 MiB (V2).
5. **`render_to_write` non esiste**: l'equivalente è `Template::render_captured_to(ctx, w)`, che
   restituisce anche lo stato (da cui `fuel_levels()`); un `Write` che rifiuta oltre 1 MiB
   ferma il rendering con `ErrorKind::WriteFailure` (V2).
6. **`main.rs` avvia tokio prima di leggere gli argomenti** (`#[tokio::main] async fn main`):
   `render-template` va riconosciuto in un `fn main` sincrono, prima di costruire il runtime,
   altrimenti il figlio avvia i thread di tokio (spec §8.2 punto 4) (V3).
7. **`RLIMIT_AS` fisso a 256 MiB è fragile**: il binario di release (musl statico, 207 MB su
   disco, `text` 134 MB per la UI incorporata) ha bisogno di **~134 MiB di spazio virtuale solo per
   partire**; 256 MiB lasciano ~120 MiB, ma ogni crescita della UI li erode. Proposta:
   `RLIMIT_AS` = `VmSize` letto da `/proc/self/status` all'ingresso del sottocomando + 128 MiB
   (V3).
8. **Grandstream: il protocollo del firmware è `P6767`, non `P212`** («Firmware Upgrade Via»
   in tutti i template correnti: GRP26xx 1.0.15.23, GRP260x 1.0.7.74, GXP16xx 1.0.9.1,
   GXP21xx 1.0.11.106; `P212` è solo «Config Upgrade Via») (V5).
9. **Fanvil: nessuna chiave documentata nel formato XML `sysConf`** che usiamo. La chiave
   esiste nel formato testo e nell'XML `VOIP_CONFIG_FILE` (`Auto Image Url` /
   `<Auto_Image_URL>`), non in `sysConf`; il blocco `<fwCheck>` mostra solo un avviso
   all'utente. Fanvil passa al ripiego del Ruling 30 (V6). La spec si aspettava il firmware
   per Fanvil e il ripiego per Gigaset.
10. **Gigaset: un meccanismo c'è** (blocco `<firmware><file version="…" url="…"/></firmware>`
    prima di `<nvm>`, dal template di wazo per la famiglia Nx70): Gigaset **riceve** il
    firmware, **[ASSUNZIONE]** (V6). Il Ruling 30 non si applica a Gigaset.
11. **Poly: «Aggiunte» non affidabili.** La guida Poly dice che i duplicati si applicano
    nell'ordine dei file (il primo file vince); dentro lo stesso file il comportamento non è
    documentato. Per Poly la documentazione dice di usare il «File intero» (V7).

## Esito in breve

| Domanda | Risposta | Verdetto |
|---|---|---|
| 1. `minijinja` 3.1.0 | Feature compilano (con `serde` in più). `include`/`import`/`extends`/`block`/`macro`/`call`/`break` sono errori di sintassi. Globali: `range`, `dict`, `namespace`, `debug` (da togliere). `fuel` ferma cicli e raddoppi in ~25 ms; uscita limitata con `render_captured_to`. Gli errori non citano valori | **FUNZIONA CON CORREZIONI** (V1, V2) |
| 2. Processo figlio | Binario di release: ~134 MiB di spazio virtuale all'avvio, ~3 ms per esecuzione completa, uguale su debian-12 e alpine-3.22 (binario musl statico). `setrlimit` funziona sotto l'hardening di `yggdrasil.service` (nessun filtro seccomp, nessun `MemoryDenyWriteExecute`) | **FUNZIONA**, `RLIMIT_AS` dinamico (V3) |
| 3. Firmware per produttore | Yealink, Snom, Grandstream, Poly confermati dalla documentazione; Gigaset da wazo; Fanvil senza chiave XML | **CORREZIONI** (V4-V6) |
| 4. «Aggiunte» | Yealink sì (documentato altrove: vince l'ultima riga); Snom, Grandstream, Gigaset **[ASSUNZIONE]** sì; Fanvil e Poly no | **[ASSUNZIONE]**, Poly e Fanvil con il «File intero» (V7) |
| 5. `Range` e dimensioni | Nessun produttore documenta richieste `Range`; 200 con il corpo intero è HTTP valido. Firmware fra ~30 e ~300 MB | **512 MiB confermati**, `Range` ignorato (V8) |

## 1. `minijinja` 3.1.0 nella sandbox

### Feature

`cargo info minijinja@3.1.0`:

```
features:
 +default                  = [builtins, debug, macros, multi_template, adjacent_loop_items, std_collections]
  adjacent_loop_items      = []
  builtins                 = []
  debug                    = []
  macros                   = []
  multi_template           = []
  std_collections          = []
  fuel                     = []
  json                     = []
  loop_controls            = []
  serde                    = [dep:serde]
  urlencode                = [percent-encoding]
  ...
```

Dipendenza scritta (`Cargo.toml` della workspace):

```toml
minijinja = { version = "3.1.0", default-features = false, features = ["builtins", "fuel", "adjacent_loop_items", "std_collections", "serde"] }
```

- `serde` in più rispetto alla spec: senza, `minijinja::value::Serde` non esiste (errore
  `no associated function or constant named from_serialize` al primo tentativo; in 3.x la
  conversione è `Value::from(Serde(x))`). `serde` è già nel `Cargo.lock`.
- Senza `debug`: niente `render_with_spans`, `set_debug`, `OutputSpan`; gli errori non portano il
  contesto (nessun «referenced variables»). **Ma la funzione globale `debug()` resta** (vedi sotto).
- Senza `macros`: `{% macro %}` e `{% call %}` non si analizzano. Senza `multi_template`:
  `include`, `import`, `from`, `extends`, `block`. Senza `loop_controls`: `break`, `continue`.
  Tutti **errori di sintassi alla compilazione** (`unknown statement …`), non al rendering:
  la validazione al salvataggio li vede.
- Senza `json` e `urlencode`: i filtri `tojson` e `urlencode` non esistono (errore
  `UnknownFilter` **al rendering**, non alla compilazione: un filtro sconosciuto si scopre solo
  eseguendo il template, come ogni filtro).
- `quick-xml` 0.41.0 passa da dipendenza di sviluppo a normale in `yggdrasil-telephony`
  (controllo dell'XML in uscita, Task 3).

### Globali, filtri e test con `builtins`

Da `src/defaults.rs` e dai test (`no_global_reads_state`):
- **Globali**: `range`, `dict`, `namespace`, `debug`.
  - `debug()` senza argomenti fa `format!("{state:#?}")`: **stampa il contesto intero, password
    comprese** (test: «debug() senza sandbox cita la password = true»). Si toglie con
    `env.remove_global("debug")`; dopo, `{{ debug() }}` → `UnknownFunction`.
  - `range` rifiuta più di 100 000 elementi (`range has too many elements`).
  - `namespace()` e `dict()` creano oggetti nuovi; non leggono lo stato.
  - `self` non esiste senza `multi_template`: `{{ self }}` → `UndefinedError` (strict). `loop`
    esiste solo dentro un ciclo.
  - Nessun metodo Python (`.items()`, `.upper()`): sono di `minijinja-contrib`, non del core.
- **Filtri**: `safe`, `escape`/`e`, `lower`, `upper`, `title`, `capitalize`, `replace`,
  `length`/`count`, `dictsort`, `items`, `reverse`, `trim`, `join`, `split`, `lines`,
  `default`/`d`, `round`, `abs`, `int`, `float`, `attr`, `first`, `last`, `min`, `max`, `sort`,
  `list`, `string`, `bool`, `batch`, `slice`, `sum`, `indent`, `select`, `reject`,
  `selectattr`, `rejectattr`, `map`, `groupby`, `unique`, `chain`, `zip`, `pprint`, `format`.
  Nessuno legge lo stato o l'ambiente: lavorano sul valore che ricevono. `pprint`, `attr`,
  `format` e `~` mostrano una password se il template la chiede esplicitamente: è previsto
  (il template è del tenant), ed è il motivo per cui l'anteprima maschera il profilo **prima**.
- **Test**: `undefined`, `defined`, `none`, `safe`, `escaped`, `boolean`, `odd`, `even`,
  `divisibleby`, `number`, `integer`, `int`, `float`, `string`, `sequence`, `iterable`,
  `mapping`, `startingwith`, `endingwith`, `lower`, `upper`, `sameas`, `eq`/`equalto`/`==`,
  `ne`/`!=`, `lt`/`lessthan`/`<`, `le`/`<=`, `gt`/`greaterthan`/`>`, `ge`/`>=`, `in`, `true`,
  `false`, `filter`, `test`. Assente `callable`.

### Strict, formatter, uscita limitata

- `UndefinedBehavior::Strict`: `{{ phone.mca }}`, `{{ lines[1].number }}` con una linea,
  `{% if phone.nope %}` → `UndefinedError` con `line()` corretta (riga 2 nel test). `is defined`
  e `|default` continuano a funzionare. `{{ firmware }}` con `none` → stringa vuota (formatter).
- `set_formatter` riceve **ogni** `{{ … }}`, sicuri compresi: il formatter distingue con
  `value.is_safe()` e scrive `as_str()` senza escape. `generated` va passato come
  `Value::from_safe_string(..)` (non come stringa nel JSON: diventerebbe insicuro) e si
  compone con `context! { generated => …, ..base }`. Una stringa costruita nel template
  (`'<' ~ 'x'`) non è sicura e passa dall'escape (`&lt;x`).
- **Booleani**: il `Display` di `Value` scrive `True`/`False`; il formatter della prova li scrive
  `true`/`false` con `value.kind() == ValueKind::Bool`.
- **Uscita limitata**: `render_to_write` non esiste; `Template::render_captured_to(ctx, w)`
  scrive su un `io::Write`. Un `Write` che rifiuta oltre 1 MiB ferma il rendering con
  `ErrorKind::WriteFailure` («failed to write output: I/O error during rendering») dopo
  1 048 515 byte. `Environment::render_str` non ha la variante con `Write`: serve
  `template_from_str` + `render_captured_to`.

### `fuel` e memoria

- `fuel` conta un'unità per istruzione e circa una ogni 64 byte creati (documentazione di
  `set_fuel`); `"x" * n` si rifiuta prima di allocare se il `fuel` non basta.
- Cicli annidati `range(100000)` × `range(100000)`, ciclo singolo con uscita, `'x' * 100000000`,
  `range(1000)` × `range(1000)`: tutti `OutOfFuel` in 0,1-26 ms (build di debug).
- **Raddoppio** (`{% set a = a ~ a %}` quaranta volte, stringa iniziale di 16 byte; picco
  misurato con un allocatore che conta per thread):

  | `fuel` | esito | picco |
  |---|---|---|
  | 10 000 | `OutOfFuel` | 655 KiB |
  | 100 000 | `OutOfFuel` | 5 135 KiB |
  | 150 000 | `OutOfFuel` | 10 255 KiB |
  | 200 000 | `OutOfFuel` | 10 255 KiB |
  | 1 000 000 | `OutOfFuel` | 40 975 KiB |
  | nessuno, 16 raddoppi | 1 MiB di stringa | 2 575 KiB |
  | nessuno, 20 raddoppi | 16 MiB | 40 975 KiB |
  | nessuno, 22 raddoppi | 64 MiB | 163 855 KiB |

  Senza `fuel` quaranta raddoppi chiederebbero 16 TiB: il `fuel` è il vero limite della
  memoria, `RLIMIT_AS` la rete di sicurezza.
- **Taratura**: template di 298 righe (260 righe di chiavi con tre variabili, un ciclo sui 209
  tasti di un T57W con tre EXP50 con `if`, `upper` e tre righe per tasto, 30 righe finali),
  uscita 36 988 byte: **12 402 di `fuel`**. Con 100 000 è il 12,4% (oltre il 10% della spec);
  con **150 000** è l'8,3%. Il consumo si legge da `Captured::state().fuel_levels()`.

### Messaggi d'errore

Nessun messaggio cita il valore di una variabile (`[valore citato = false]` su quindici casi,
fra cui `password|int`, `password + 1`, `range(password)`, `{password: 1}[2]`,
`provisioning.url|int`). I messaggi citano tipi, operatori, nomi di filtri e la posizione
(`(in <string>:1)`; il nome del template compare al posto di `<string>`). La ripulitura
`custom::redact` resta come difesa: non è dimostrato che nessun filtro, in nessuna versione,
citi il valore.

### Uscita del test

```
$ TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test template_sandbox -- --nocapture
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.13s
     Running tests/template_sandbox.rs (target/debug/build/yggdrasil-telephony/f40e053edb2a0933/out/template_sandbox-f40e053edb2a0933)
running 10 tests
features_compile: rendering ok = "1:193"
error_messages_and_values: {{ lines[0].password|int }}                              -> InvalidOperation: invalid operation: invalid float literal (in <string>:1) [valore citato = false]
error_messages_and_values: {{ lines[0].password|float }}                            -> InvalidOperation: invalid operation: invalid float literal (in <string>:1) [valore citato = false]
test features_compile ... ok
error_messages_and_values: {{ lines[0].password + 1 }}                              -> InvalidOperation: invalid operation: tried to use + operator on unsupported types string and number (in <string>:1) [valore citato = false]
error_messages_and_values: {{ lines[0].password[100] }}                             -> UndefinedError: undefined value (in <string>:1) [valore citato = false]
error_messages_and_values: {{ provisioning.url|int }}                               -> InvalidOperation: invalid operation: invalid float literal (in <string>:1) [valore citato = false]
formatter_escapes_unsafe_values_only: xml = "<a>Luca &lt;Verdi&gt; &amp; C.</a><b>#!version:1.0.0.1\n1truexy"
error_messages_and_values: {{ lines[0].password.nope }}                             -> UndefinedError: undefined value (in <string>:1) [valore citato = false]
formatter_escapes_unsafe_values_only: cfg = "k = ab.c = 1"
error_messages_and_values: {{ lines[0].password() }}                                -> InvalidOperation: invalid operation: value of type string is not callable (in <string>:1) [valore citato = false]
error_messages_and_values: {{ lines[0].password|batch('x') }}                       -> InvalidOperation: invalid operation: cannot convert string to usize (in <string>:1) [valore citato = false]
error_messages_and_values: {{ range(lines[0].password) }}                           -> InvalidOperation: invalid operation: cannot convert string to isize (in <string>:1) [valore citato = false]
error_messages_and_values: {{ lines[0].password is divisibleby 0 }}                 -> Ok (password nell'uscita = false)
error_messages_and_values: {{ 1 / 0 }}                                              -> InvalidOperation: invalid operation: unable to calculate 1 / 0 (in <string>:1) [valore citato = false]
test formatter_escapes_unsafe_values_only ... ok
error_messages_and_values: {% for x in lines[0].password %}{{ x|int }}{% endfor %}  -> InvalidOperation: invalid operation: invalid float literal (in <string>:1) [valore citato = false]
error_messages_and_values: {{ lines[0].password|nonexistent }}                      -> UnknownFilter: unknown filter: filter nonexistent is unknown (in <string>:1) [valore citato = false]
error_messages_and_values: {{ lines[0] ~ 1 }}                                       -> Ok (password nell'uscita = true)
error_messages_and_values: {{ {lines[0].password: 1}[2] }}                          -> UndefinedError: undefined value (in <string>:1) [valore citato = false]
test error_messages_and_values ... ok
include_import_extends_are_errors: {% include 'a' %}                             -> SyntaxError / syntax error: unknown statement include (in <string>:1)
include_import_extends_are_errors: {% import 'a' as m %}                         -> SyntaxError / syntax error: unknown statement import (in <string>:1)
include_import_extends_are_errors: {% from 'a' import x %}                       -> SyntaxError / syntax error: unknown statement from (in <string>:1)
include_import_extends_are_errors: {% extends 'a' %}                             -> SyntaxError / syntax error: unknown statement extends (in <string>:1)
include_import_extends_are_errors: {% block b %}x{% endblock %}                  -> SyntaxError / syntax error: unknown statement block (in <string>:1)
include_import_extends_are_errors: {% macro m() %}x{% endmacro %}                -> SyntaxError / syntax error: unknown statement macro (in <string>:1)
include_import_extends_are_errors: {% call m() %}x{% endcall %}                  -> SyntaxError / syntax error: unknown statement call (in <string>:1)
include_import_extends_are_errors: {% for x in [1] %}{% break %}{% endfor %}     -> SyntaxError / syntax error: unknown statement break (in <string>:1)
test include_import_extends_are_errors ... ok
no_global_reads_state: globali con `builtins` = ["debug", "dict", "namespace", "range"]
no_global_reads_state: debug() senza sandbox cita la password = true
no_global_reads_state: globali nella sandbox = ["dict", "namespace", "range"]
no_global_reads_state: {{ debug() }}                            -> Err(UnknownFunction: unknown function: debug is unknown (in <string>:1))
no_global_reads_state: {{ self }}                               -> Err(UndefinedError: undefined value (in <string>:1))
no_global_reads_state: {{ self.x }}                             -> Err(UndefinedError: undefined value (in <string>:1))
no_global_reads_state: {{ namespace() }}                        -> Ok(2 byte, password=false)
no_global_reads_state: {{ range(100001)|length }}               -> Err(InvalidOperation: invalid operation: range has too many elements (in <string>:1))
no_global_reads_state: {{ range(100000)|length }}               -> Ok(6 byte, password=false)
no_global_reads_state: {{ dict(a=1) }}                          -> Ok(8 byte, password=false)
no_global_reads_state: {{ lines|pprint }}                       -> Ok(190 byte, password=true)
no_global_reads_state: {{ lines[0]|attr('password') }}          -> Ok(15 byte, password=true)
no_global_reads_state: {{ lines[0].password|reverse }}          -> Ok(15 byte, password=false)
no_global_reads_state: {{ '%s'|format(lines[0].password) }}     -> Ok(15 byte, password=true)
no_global_reads_state: {{ lines[0].items() }}                   -> Err(UnknownMethod: unknown method: map has no method named items (in <string>:1))
no_global_reads_state: {{ loop }}                               -> Err(UndefinedError: undefined value (in <string>:1))
no_global_reads_state: filtri presenti = ["safe", "escape", "e", "lower", "upper", "title", "capitalize", "replace", "length", "count", "dictsort", "items", "reverse", "trim", "join", "split", "lines", "default", "d", "round", "abs", "int", "float", "attr", "first", "last", "min", "max", "sort", "list", "string", "bool", "batch", "slice", "sum", "indent", "select", "reject", "selectattr", "rejectattr", "map", "groupby", "unique", "chain", "zip", "pprint", "format"]
no_global_reads_state: filtri assenti = ["tojson", "urlencode"]
doubling_memory_is_measured: fuel 150000, 40 raddoppi -> Err(OutOfFuel), picco 10256 KiB
no_global_reads_state: test presenti = ["undefined", "defined", "none", "safe", "escaped", "boolean", "odd", "even", "divisibleby", "number", "integer", "int", "float", "string", "sequence", "iterable", "mapping", "startingwith", "endingwith", "lower", "upper", "sameas", "eq", "ne", "lt", "le", "gt", "ge", "in", "true", "false", "filter", "test"]
no_global_reads_state: test assenti = ["callable"]
test no_global_reads_state ... ok
doubling_memory_is_measured: senza fuel, 16 raddoppi -> Ok("1048576"), picco 2575 KiB
realistic_template_fuel: 298 righe di sorgente, 209 tasti, uscita 36988 byte, fuel consumato 12402, rimasto 137598 (8.3% di 150000)
test realistic_template_fuel ... ok
strict_undefined: {{ phone.mca }}                      -> Err(UndefinedError, riga Some(1): undefined value (in <string>:1))
strict_undefined: {{ lines[1].number }}                -> Err(UndefinedError, riga Some(1): undefined value (in <string>:1))
strict_undefined: {% if phone.nope %}x{% endif %}      -> Err(UndefinedError, riga Some(1): undefined value (in <string>:1))
strict_undefined: {{ phone.nope is defined }}          -> Ok("false")
strict_undefined: {{ phone.nope|default('d') }}        -> Ok("d")
strict_undefined: {{ firmware }}                       -> Ok("")
test strict_undefined ... ok
doubling_memory_is_measured: senza fuel, 20 raddoppi -> Ok("16777216"), picco 40975 KiB
fuel_stops_nested_loops: {% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %} -> OutOfFuel in 26.424804ms
capped_writer_stops_output: WriteFailure / failed to write output: I/O error during rendering / scritti 1048515 byte
test capped_writer_stops_output ... ok
fuel_stops_nested_loops: {% for i in range(100000) %}x{% endfor %}                                        -> OutOfFuel in 22.13876ms
fuel_stops_nested_loops: {{ 'x' * 100000000 }}                                                            -> OutOfFuel in 94.15µs
doubling_memory_is_measured: senza fuel, 22 raddoppi -> Ok("67108864"), picco 163855 KiB
doubling_memory_is_measured: fuel 10000, 40 raddoppi -> Err(OutOfFuel), picco 655 KiB
doubling_memory_is_measured: fuel 100000, 40 raddoppi -> Err(OutOfFuel), picco 5135 KiB
doubling_memory_is_measured: fuel 150000, 40 raddoppi -> Err(OutOfFuel), picco 10255 KiB
doubling_memory_is_measured: fuel 200000, 40 raddoppi -> Err(OutOfFuel), picco 10255 KiB
doubling_memory_is_measured: fuel 1000000, 40 raddoppi -> Err(OutOfFuel), picco 40975 KiB
test doubling_memory_is_measured ... ok
fuel_stops_nested_loops: {% for i in range(1000) %}{% for j in range(1000) %}{{ i }}{% endfor %}{% endfor %} -> OutOfFuel in 20.584991ms
test fuel_stops_nested_loops ... ok
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.07s
```

(Righe di avviso di Cargo sulle dipendenze di workspace inutilizzate omesse; l'ordine delle
righe dipende dai thread.)

## 2. Processo figlio

Il sottocomando `render-template` non esiste ancora (lo scrive il Task 3). La prova usa il
binario di release più recente, `packaging/dist/yggdrasil-0.1.0-linux-x86_64.tar.gz` del
2026-12-05 (pezzo 2), estratto in una cartella temporanea:

```
$ file yggdrasil
ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, ... not stripped
$ size yggdrasil
   text	   data	    bss	    dec	    hex	filename
133903046	2756256	  31824	136691126	825bdb6	yggdrasil
```

Il binario è **musl statico** (`packaging/container-build-release.sh`,
`--target x86_64-unknown-linux-musl`): è lo stesso file su debian-12 e su alpine-3.22, senza
differenze di libc. Il percorso più corto che lo fa partire e uscire è
`yggdrasil check-security --config /nonexistent` (uscita 2, «Errore di configurazione»): avvia
anche il runtime di tokio, quindi misura **per eccesso** il figlio, che tokio non lo avvierà.

### Spazio virtuale minimo

Dieci esecuzioni per valore, `ulimit -v` in una sotto-shell, conteggio delle uscite normali (2):

```
$ docker run --rm -v <rel>:/rel:ro debian:12 /probe2.sh
sistema: Debian GNU/Linux 12 (bookworm)
RLIMIT_AS 64 MiB: 0/10 uscite normali
RLIMIT_AS 96 MiB: 0/10 uscite normali
RLIMIT_AS 112 MiB: 0/10 uscite normali
RLIMIT_AS 128 MiB: 0/10 uscite normali
RLIMIT_AS 136 MiB: 10/10 uscite normali
...
RLIMIT_AS 256 MiB: 10/10 uscite normali
$ docker run --rm -v <rel>:/rel:ro alpine:3.22 /probe2.sh
sistema: Alpine Linux v3.22
(stessi valori)
$ (debian:12, passo di 2 MiB)
128 MiB: 0/10
130 MiB: 0/10
132 MiB: 0/10
134 MiB: 10/10
136 MiB: 10/10
```

Sotto la soglia il processo muore con `SIGSEGV` (uscita 139) o `SIGABRT`: lo spazio dei segmenti
(134 MB di `text`, quasi tutto il sito della UI incorporato) non entra. Sopra la soglia,
`RLIMIT_AS` 256 MiB lascia ~120 MiB a heap e stack del figlio. Il fabbisogno del figlio
**[ASSUNZIONE]**, dalla misura della §1: ingresso al massimo 4 MiB (più il `serde_json::Value`
che ne deriva, stimato sotto 10× = 40 MiB), rendering sotto ~10 MiB con `fuel` 150 000, uscita
al massimo 1 MiB: ~60 MiB. Basta oggi, ma ogni MB in più della UI incorporata sposta la soglia:
la correzione è nel V3.

### Tempo d'avvio

```
$ docker run --rm -v <rel>:/rel:ro debian:12 bash -c 'time (for i in $(seq 50); do /rel/yggdrasil check-security --config /nonexistent >/dev/null 2>&1; done)'
real	0m0.152s
user	0m0.030s
sys	0m0.179s
$ docker run --rm -v <rel>:/rel:ro alpine:3.22 sh -c 'time -p sh -c "…50 volte…"'
real 0.15
user 0.03
sys 0.17
```

**~3 ms** per avvio e uscita (file nella cache delle pagine), su entrambi i sistemi. Il limite
di 3 secondi del servizio è largo per l'avvio; conta solo il rendering.

### `RLIMIT_CPU`

```
$ sh -c 'ulimit -t 2; while :; do :; done'   (debian-12 e alpine-3.22)
Killed
  uscita 137 (128+segnale) dopo 2 s
```

Con limite morbido uguale al duro il kernel manda `SIGKILL` al limite (prima `SIGXCPU`); in
entrambi i casi il servizio vede una morte per segnale e risponde «limiti di tempo o di
memoria». `RLIMIT_CPU` conta il tempo di CPU, non il tempo reale: un figlio bloccato lo ferma
solo l'uccisione dopo 3 secondi del servizio.

### Hardening di systemd

`packaging/yggdrasil.service` ha `NoNewPrivileges=yes`, `ProtectSystem=strict`,
`ProtectHome=yes`, `PrivateTmp=yes`, `KillMode=control-group`, `ReadWritePaths`,
`RuntimeDirectory`; **nessun** `SystemCallFilter`, `MemoryDenyWriteExecute`, `LimitAS`,
`LimitCPU`, `RestrictNamespaces`. Abbassare i propri limiti con `setrlimit` non richiede
privilegi e non è filtrato. Prova con le stesse proprietà, come utente:

```
$ systemd-run --user --wait --pipe --quiet -p NoNewPrivileges=yes -p ProtectSystem=strict \
    -p ProtectHome=read-only -p PrivateTmp=yes -p KillMode=control-group -- target/tmp/task1-rel/run.sh
NoNewPrivs:	1
Seccomp:	0
binario sotto prlimit AS 256 MiB, CPU 2 s: uscita 2 (2 = errore di configurazione, normale)
… Errore di segmentazione    prlimit --as=67108864 $B check-security --config /nonexistent
binario sotto AS 64 MiB: uscita 139
… Ucciso                     ( ulimit -t 2; while :; do :; done )
ciclo con ulimit -t 2: uscita 137
sh: riga 1: ulimit: virtual memory: impossibile modificare il limite: Operazione non permessa
rialzare il limite dopo averlo abbassato: uscita 1
```

(`ProtectHome=read-only` al posto di `yes` solo per raggiungere il binario nella cartella del
repository; sotto `/var/lib/yggdrasil` non serve.) **Nessun conflitto** con l'hardening (Ruling 34
confermato): i limiti valgono, e un figlio non può rialzarli. OpenRC non ha hardening. Su
Alpine (musl) `setrlimit` è la stessa chiamata di sistema: le prove in container sopra lo
confermano con `ulimit`.

Nota: il figlio si limita **dopo** `exec`, quando i segmenti del binario sono già mappati;
`RLIMIT_AS` più basso dell'uso corrente non uccide, fa fallire le mappature successive (Rust
abortisce con «memory allocation failed»: `SIGABRT`).

## 3. Firmware per produttore

| Produttore | Meccanismo | Fonte | Verdetto |
|---|---|---|---|
| Yealink | `static.firmware.url = <url>` nel `<mac>.cfg` | Guida di Yealink: «It configures the access URL of the firmware file. If you change this parameter, the device will reboot… URL within 511 characters» (citata da più guide, es. help.tbr.edu, KB 20097) | confermato; confronto del nome **[ASSUNZIONE]** |
| Snom | `update_policy` = `auto_update`; `firmware_status` = URL di `snom<modello>-firmware.htm`; file di stato `<firmware-settings><firmware perm="">URL</firmware></firmware-settings>` | service.snom.com, voci `update_policy` («settings_only: … never starts a firmware update»; «auto_update: … installs updates without asking the user»), `firmware_status` («URL of the firmware configuration file», esempio `…/snomXXX-firmware.htm`), `firmware` («URL of the firmware image file», non impostabile dal provisioning prima del 10.1.38) | confermato; formato del file di stato **[ASSUNZIONE]** (documentazione «Mass Deployment», copie di terzi) |
| Grandstream | `P6767` protocollo, `P192` percorso, `P232` prefisso `fw-<short_id>-`, `P233` vuoto, `P238` = 1 | Template ufficiali `config-template-12022026.zip` (sha256 `5c6d5646…f49e`): GRP26xx 1.0.15.23, GRP260x 1.0.7.74, GXP16xx 1.0.9.1, GXP21xx 1.0.11.106; «GRP26XX Firmware Upgrade Guide» | confermato con correzione (`P6767`) |
| Fanvil X-U | nessuna chiave nell'XML `sysConf` | Manuale X3U/X4U/X5U/X6U (§10.7.5: solo `<fwCheck>` con file `vendor_model_hw10.txt` e **avviso all'utente**); «Auto Provision Description» (`Auto Image Url` nel formato testo); wazo (`<Auto_Image_URL>` nel formato `VOIP_CONFIG_FILE`); FusionPBX (`sysConf` senza URL dell'immagine) | **ripiego** (Ruling 30) |
| Poly | `APP_FILE_PATH` relativo nel master del telefono; `APP_FILE_PATH_<modello>` nel master comune | «UC Software Provisioning Guide» (agosto 2019): «APP_FILE_PATH — The path name of the UC software application executable. The default value is sip.ld»; «Poly Edge B Series Administrator Guide»: `APP_FILE_PATH_EdgeB10="<…>.fw"` nel `000000000000.cfg` | confermato (Ruling 28); suffissi VVX ed Edge E **[ASSUNZIONE]** |
| Gigaset N | `<firmware><file version="X" url="URL"/></firmware>` prima di `<nvm>` | Template base di wazo-provd-plugins per Nx70 (firmware 2.48.0) | **[ASSUNZIONE]**, niente ripiego |

### Yealink

- Chiave `static.firmware.url`, nessuna chiave di confronto documentata. Più fonti (3CX)
  mostrano che il nome del file porta la versione (`T28-2.73.0.60.rom`) e che il telefono
  scarica il file indicato; nessuna fonte ufficiale trovata sul confronto. **[ASSUNZIONE]**: il
  telefono confronta la versione nel nome con quella installata e non riscarica lo stesso
  firmware. Il nome servito conserva il nome originale dopo `fw-<short_id>-` (spec §9.4). La
  16q verifica nel log del servizio se un secondo `check-sync` riscarica il file; se sì, la
  documentazione lo dichiara come limite (V4).
- Cambiare il valore riavvia il telefono (documentato): il valore resta stabile finché non
  cambia la versione effettiva.

### Snom

- Ruling 29 confermato: `firmware_status` funziona su tutti i firmware; la chiave diretta
  `firmware` è impostabile dal provisioning solo dal 10.1.38 e, se presente, il telefono ignora
  `firmware_status` (wiki Gigaset sulla stessa sintassi). Il generatore scrive solo
  `firmware_status`.
- Nome `snom<modello>-firmware.htm`: è quello che i telefoni chiedono già da soli (pezzo 1,
  vincolo 10) e quello dell'esempio Snom (`snomXXX-firmware.htm`).

### Grandstream

```
# Upgrade and Provisioning/Firmware/Upgrade via Network
# Firmware Upgrade Via. 0 - TFTP,  1 - HTTP, 2 - HTTPS, 3 - FTP, 4 - FTPS. Default is 1.
P6767 = 1
# Firmware Server Path
P192 = fm.grandstream.com/gs
# Firmware File Prefix
P232 =
# Firmware File Postfix
P233 =
# Config Upgrade Via. 0 - TFTP,  1 - HTTP, 2 - HTTPS, 3 - FTP, 4 - FTPS. Default is 2
P212 = 2
# Firmware Upgrade and Provisioning
# 0 - Always check for new firmware
# 1 - Check new firmware only when F/W pre/suffix changes
# 2 - Always skip the firmware check
P238 = 0
```

(`grp26xx_config_1.0.15.23.txt`; identico in GRP260x, GXP16xx 1.0.9.1, GXP21xx 1.0.11.106.
Solo il vecchio GXP21xx 1.0.8.6 usava `P212` per il firmware.)

- Il telefono chiede `<P192>/<P232><nome fisso><P233>` («If Firmware File Prefix is set to
  1.0.0.31 … requested firmware file will be 1.0.0.31grp2610fw.bin», «GRP26XX Firmware Upgrade
  Guide»). Nomi fissi: `grp2600fw.bin` (GRP26xx, guida GRP26xx), `gxp2170fw.bin` (GXP21xx,
  guida generale), `gxp1600fw.bin` (GXP16xx, tabella di un rivenditore, **[ASSUNZIONE]**),
  GRP260x **[ASSUNZIONE]**. Non servono al server: la rotta riconosce `fw-<short_id>-<resto>` e
  ignora il resto (V5).
- `P192` senza schema, come `P237`: «Make sure to not include leading http://».
- `P238` = 1 al posto di 2: il prefisso `fw-<short_id>-` cambia solo quando cambia il firmware,
  quindi il telefono scarica una volta per versione. Con `P194` = 1 e `P193` = 60 il controllo
  avviene ogni ora.

### Fanvil X-U

- Manuale X3U/X4U/X5U/X6U, §10.7.5 «Firmware Upgrade»: con «Enable Auto Upgrade» il telefono
  chiede `vendor_model_hw10.txt` (`Version=…`, `Firmware=xxx/xxx.z`) e **«phone will show a
  prompt upgrade message»**: l'aggiornamento lo conferma l'utente. Non è un aggiornamento dal
  provisioning.
- «Auto Provision Description», §4.4: «Auto Image Url :ftp://172.16.6.70:8000/x4.z» nel formato
  **testo** (`<<VOIP CONFIG FILE>>`); «a version can be downloaded only once» (confronto del
  digest).
- wazo-provd-plugins (`plugins/wazo_fanvil/common/templates/base.tpl` e `base-new.tpl`):
  `<Auto_Image_URL>` dentro `<AUTOUPDATE_CONFIG_MODULE>`, nel formato XML `VOIP_CONFIG_FILE`,
  non in `sysConf`.
- FusionPBX (X4U, firmware 2.2.10 e successivi, formato `sysConf` come il nostro): nessun URL
  dell'immagine, solo `<fwCheck>`.
- Il generatore del pezzo 2 scrive `sysConf` (Ruling 12 capovolto nel pezzo 2). Mescolare un
  tag di un altro formato sarebbe una chiave inventata: **Fanvil non riceve firmware dal
  provisioning** (Ruling 30), la pagina lo dice e la libreria rifiuta i firmware Fanvil con
  422 (V6).

### Poly

- `APP_FILE_PATH` relativo: il predefinito `sip.ld` è un nome relativo alla cartella di
  provisioning, e un URL assoluto è facoltativo («you can specify a URL»): Ruling 28 confermato,
  il master del telefono non porta il token.
- Master comune: attributi per modello documentati per Edge B
  (`APP_FILE_PATH_EdgeB10="<Edge B10 firmware file name>.fw"`, `CONFIG_FILES_EdgeB10=…`). Per VVX
  ed Edge E il suffisso segue lo stesso schema (`APP_FILE_PATH_VVX450`, `APP_FILE_PATH_EdgeE450`)
  **[ASSUNZIONE]**: il nome usato da `ModelInfo` senza spazi.
- Oggi i master scrivono `APP_FILE_PATH=""`: senza firmware restano identici.
- Edge E, «Use the Background Firmware Update Feature»: con l'aggiornamento in background
  serve l'URL completo del `.fw` («The phone does not append <partnumber>.sip.ld»). Il nostro
  `APP_FILE_PATH` contiene sempre il nome intero del file, quindi vale in entrambi i modi.

### Gigaset

- Il template di wazo per la famiglia Nx70 (N670, N870, N870E; usato nel pezzo 2 per tutto il
  file) apre con:

  ```
  <provisioning version="1.1" productID="e2">
      <firmware>
          <file version="2.48.0" url="{{ XX_server_url }}/Gigaset-Nx70-V2.48.0-build.4fa8a54.bin"/>
      </firmware>
      <nvm>
  ```

  Documentazione Gigaset non raggiungibile senza login: **[ASSUNZIONE]**. La versione
  dichiarata serve alla base per il confronto: è la `version` della libreria. Il Ruling 30 non
  si applica a Gigaset (V6). N610: stessa famiglia «e2» nel pezzo 2, **[ASSUNZIONE]**.

### User-Agent con la versione del firmware

Nessun produttore documenta il formato. Formati dal pezzo 1 e 2 (osservati o dai plugin
wazo), con la regola di estrazione per `firmware_from_user_agent` **[ASSUNZIONE]**:

| Produttore | Esempio | Versione |
|---|---|---|
| Yealink | `Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01` | token dopo `SIP-<modello>` |
| Snom | `Mozilla/4.0 (compatible; snomD785-SIP 10.1.73.16 …)` | token dopo `snom<modello>-SIP` |
| Grandstream | `Grandstream Model HW GRP2614 SW 1.0.15.23 DevId 000b82aa1611` | token dopo `SW` |
| Fanvil | `Fanvil X4U 2.x.x 0c383eaa1612` | terzo token (solo informazione: niente firmware dal provisioning) |
| Poly | `FileTransport PolycomVVX-VVX_450-UA/6.4.x.y`, `FileTransport PolyEdge-Edge_E450-UA/8.x` | dopo `-UA/` fino allo spazio o a `_` |
| Gigaset | `Gigaset N870 IP PRO/83.V2.11.0+build.a546b91;7C2F80E0D605` | dopo `/` fino a `+` o `;` (regex di wazo `common.py`) |

Nota Gigaset: lo User-Agent porta `83.V2.11.0`, la versione del template `2.48.0`: la
numerazione può differire, quindi lo stato per Gigaset è spesso «sconosciuto» (confronto solo
se le stringhe coincidono, V9).

## 4. Punti d'inserimento delle «Aggiunte»

| Produttore | Inserimento | Elemento ripetuto dopo vince? | Fonte |
|---|---|---|---|
| Yealink | in fondo al `.cfg` | sì | spec §8.5 (righe `chiave = valore`, l'ultima vince) |
| Snom | prima di `</phone-settings>` | sì **[ASSUNZIONE]** | le impostazioni sono elementi indipendenti con nome; nessuna fonte sul duplicato |
| Grandstream | prima di `</config>` | sì **[ASSUNZIONE]** | `<Pxxx>` indipendenti; nessuna fonte sul duplicato |
| Fanvil | prima di `</sysConf>` | **no** come regola | `sysConf` è annidato (`<sip><line index="1">…`): un frammento in fondo non sostituisce un campo dentro un blocco esistente, e un blocco ripetuto non è documentato |
| Poly | prima di `</polycomConfig>` | **non affidabile** | «Duplicate settings are applied from the configuration file in the order you list them» (UC Software Provisioning Guide): fra file vince il primo; dentro un file non documentato |
| Gigaset | prima di `</nvm>` | sì **[ASSUNZIONE]** | `<param>` applicati in sequenza come operazioni sulla memoria della base |

La documentazione del pannello (Task 8) dice: per Fanvil e Poly, per cambiare una chiave che il
file generato già scrive, usare il «File intero»; le «Aggiunte» servono per chiavi nuove (V7).
La 16q, senza telefoni veri, non può verificarlo.

## 5. `Range` e dimensioni

- **`Range`**: nessuna delle fonti lette (Yealink, Snom, Grandstream, Fanvil, Poly, wazo) dice
  che i telefoni chiedono intervalli. Rispondere 200 con il corpo intero a una richiesta con
  `Range` è HTTP valido (RFC 9110 §14.2: il server può ignorare `Range`). Proposta: ignorare
  `Range`, non mandare `Accept-Ranges` **[ASSUNZIONE]** (V8).
- **Dimensioni tipiche** (**[ASSUNZIONE]**, dagli archivi pubblici e dai forum; nessun file
  scaricato):
  - Yealink T4xU/T5x: `.rom` da ~60 a ~140 MB;
  - Snom D7xx: `.bin` da ~30 a ~70 MB;
  - Grandstream GRP26xx/GXP: `.bin` da ~30 a ~60 MB;
  - Poly VVX: `sip.ld` combinato ~300 MB, diviso per modello ~40-50 MB (HP Community);
  - Poly Edge E (PVOS 8.x/9.x, Android): file per modello di qualche centinaio di MB; il
    pacchetto PVOS 9 «is larger than a typical» aggiornamento (guida PVOS 8.5);
  - Gigaset Nx70: decine di MB.
- **512 MiB per file confermati**, con un margine stretto solo per Edge E su PVOS 9: se un file
  supera il limite, il caricamento risponde 413 e la costante si alza (Ruling 25).
- Un telefono può chiudere la connessione prima della fine (Poly legge l'intestazione del
  `sip.ld` per confrontare la versione, **[ASSUNZIONE]**): il permesso del semaforo deve
  liberarsi quando il corpo viene scartato, non solo a fine corpo (V8).

## Fixture

In `crates/yggdrasil-telephony/tests/fixtures/provisioning/firmware/`, composti a mano partendo
dagli snapshot dei pezzi 1 e 2 (stessi profili d'esempio: token `AAAA…`, `pbx.example`,
`short_id` `0123456789abcdef`):

| File | Base | Differenza |
|---|---|---|
| `yealink-t54w-firmware.cfg` | `yealink_t54w_udp` | `static.firmware.url` dopo `static.auto_provision.repeat.minutes` |
| `snom-d785-firmware.xml` | `snom_d785_udp` | `update_policy` `auto_update`, `firmware_status` dopo `update_policy` |
| `snom-d785-firmware.htm` | — | file di stato |
| `grandstream-grp2614-firmware.xml` | `grandstream_grp2614_one_line` | `P238` 1, `P6767`, `P192`, `P232`, `P233` dopo `P193`/`P238` |
| `poly-master-firmware.cfg` | `poly_master` | `APP_FILE_PATH` relativo |
| `poly-common-firmware.cfg` | `poly_common_master` | `APP_FILE_PATH_VVX450`, `APP_FILE_PATH_EdgeE450` dopo `APP_FILE_PATH` |
| `gigaset-n870-firmware.xml` | `gigaset_n610_one_handset` | `<firmware>` prima di `<nvm>` |

Nessun `fanvil-x4u-firmware.xml`: Fanvil non riceve firmware (V6). I file XML sono ben formati
(`xml.dom.minidom`). La posizione delle righe nuove è una proposta: il Task 4 può spostarle,
purché i test `matches_task1_examples` confrontino chiavi e valori.

## Vincoli per i task successivi

1. **Motore (Task 3).** Feature `["builtins", "fuel", "adjacent_loop_items",
   "std_collections", "serde"]` (già in `Cargo.toml`). Ambiente: `Environment::new()`,
   `remove_global("debug")`, `set_undefined_behavior(Strict)`, `set_recursion_limit(16)`,
   nessun `set_loader`. Contesto con `Value::from(Serde(vars))` e `generated` come
   `Value::from_safe_string` unito con `context! { generated => …, ..base }`. Formatter:
   sicuri (`is_safe`) scritti così come sono; `none`/`undefined` vuoti; **booleani
   `true`/`false` a mano** (il `Display` dà `True`/`False`); il resto `to_string()` e l'escape
   del formato. Gli errori `UnknownFilter` arrivano al rendering: la validazione al salvataggio
   deve **rendere** con il profilo d'esempio, non solo compilare. Base dei test avversari:
   `tests/template_sandbox.rs`.
2. **Limiti (Task 3).** `fuel` = **150 000** (non 100 000). Uscita con
   `template_from_str(..)?.render_captured_to(ctx, CappedWriter)`; `ErrorKind::WriteFailure` con
   lo scrittore pieno = «file troppo grande». Consumo leggibile da
   `captured.state().fuel_levels()`. Correggere la tabella dei Valori del piano e la §8.1 della
   spec.
3. **Processo figlio (Task 2 e Task 3).** `main` diventa `fn main()` sincrono che riconosce
   `render-template` **prima** di costruire il runtime di tokio (oggi `#[tokio::main] async fn
   main` lo avvia per ogni sottocomando); gli altri rami costruiscono il runtime come oggi.
   `RLIMIT_AS` = `VmSize` di `/proc/self/status` all'ingresso del sottocomando + **128 MiB**
   (256 MiB se `/proc` non si legge); `RLIMIT_CPU` 2 s, morbido e duro uguali. Nessun conflitto
   con `yggdrasil.service`: Ruling 34 confermato, il servizio non cambia. Ogni morte per segnale
   (`SIGKILL`, `SIGXCPU`, `SIGSEGV`, `SIGABRT`) = «limiti di tempo o di memoria».
4. **Yealink (Task 4).** `static.firmware.url = <url>` nel `<mac>.cfg`; nessuna chiave di
   confronto. La 16q (Task 10) registra se due `check-sync` di fila riscaricano il file; se sì,
   README e pannello lo dichiarano come limite.
5. **Grandstream (Task 4 e Task 2).** Con firmware: `P6767` = 2 se `public_url` è `https`,
   1 se `http` (**non** `P212`, che resta il protocollo della configurazione); `P192` =
   `host[:porta]/_prov/<token>` (senza schema, come `P237`); `P232` = `fw-<short_id>-`; `P233`
   vuoto; `P238` = 1 al posto di 2. Il telefono chiede `fw-<short_id>-<nome fisso>`
   (`grp2600fw.bin`, `gxp2170fw.bin`, …): `parse_file_name` riconosce il firmware dal solo
   `short_id` e ignora il resto (come già nel piano, Task 2); la rotta non confronta il resto con
   `file_name`. Correggere la tabella della §9.4 («il protocollo segue `P212`» → `P6767`).
6. **Fanvil e Gigaset (Task 2, 4, 6, 8, 10).** Il ripiego del Ruling 30 vale per **Fanvil**, non
   per Gigaset. Fanvil: nessuna chiave nel file, la libreria rifiuta i firmware Fanvil con 422,
   la pagina dice «Fanvil: aggiornamento dalla pagina web del telefono»; niente snapshot
   `fanvil_x4u_firmware` (al suo posto un test che il file Fanvil con un firmware effettivo
   forzato resta identico). Gigaset: blocco `<firmware><file version="<versione>"
   url="<url>"/></firmware>` subito dopo `<provisioning …>` e prima di `<nvm>` nel `<MAC>.xml`,
   snapshot `gigaset_n870_firmware`. Correggere spec §9.4 (righe Fanvil e Gigaset), Ruling 30 e
   i testi di Task 8 e 10.
7. **«Aggiunte» (Task 3 e Task 8).** Inserimento come §8.5. La documentazione del pannello e del
   README dice: Yealink, Snom, Grandstream e Gigaset ammettono di ripetere una chiave già
   scritta (vince l'ultima, **[ASSUNZIONE]** per Snom, Grandstream e Gigaset); **Fanvil e Poly
   no**: per cambiare una chiave già scritta, «File intero».
8. **Scaricamento (Task 7).** `Range` ignorato: sempre 200 con il corpo intero, nessun
   `Accept-Ranges`. Il permesso del semaforo dei 16 scaricamenti si libera anche quando il
   client chiude prima della fine (permesso dentro lo stream, rilasciato al `Drop`). 512 MiB per
   file confermati.
9. **Stato dallo User-Agent (Task 4).** `firmware_from_user_agent` con le regole della tabella
   della §3 (Yealink token dopo `SIP-<modello>`, Snom dopo `snom<modello>-SIP`, Grandstream
   dopo `SW`, Fanvil terzo token, Poly dopo `-UA/`, Gigaset dopo `/` fino a `+` o `;`); `None`
   se il formato non corrisponde. Lo stato è «aggiornato» solo con stringhe uguali, altrimenti
   «da_aggiornare» se la versione desiderata e quella letta sono entrambe note, «sconosciuto»
   senza User-Agent o senza versione letta.
10. **Poly (Task 4).** Master del telefono: `APP_FILE_PATH="fw-<short_id>-<file_name>"`
    relativo (Ruling 28 confermato, il master non porta il token). Master comune:
    `APP_FILE_PATH_<modello del catalogo senza spazi>` per ogni modello Poly con firmware
    effettivo, dopo `APP_FILE_PATH=""` (**[ASSUNZIONE]** per VVX ed Edge E). Senza firmware i
    due master restano identici byte per byte.
11. **Snom (Task 4 e Task 7).** Ruling 29 confermato: `update_policy` = `auto_update` e
    `firmware_status` = `<base>/snom<modello>-firmware.htm` solo con firmware effettivo; mai la
    chiave `firmware` nel file del telefono. Il file di stato come nel fixture; 404 senza
    firmware effettivo.
