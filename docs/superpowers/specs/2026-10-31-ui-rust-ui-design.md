# Rifacimento della UI web con rust-ui — design

## Perché

Il 2026-10-30 l'utente ha aperto la demo (`packaging/dev/run-demo.sh`) e ha bocciato la UI:
esteticamente inaccettabile, direttive non seguite, libreria usata male. Le direttive sono
quelle del kickoff: §2 "Componenti UI: `rust-ui` … **Non reinventare a mano componenti che
rust-ui già offre**", §3 tema dell'utente (fatto con il generatore del sito rust-ui) invariato.

Verifica fatta in Chrome e sul codice (2026-10-30/31):

- I 15 componenti installati (`crates/yggdrasil-ui/src/components/ui/`) coincidono con il
  registro attuale a meno del newline finale: il problema non è il codice copiato, è come lo
  usiamo e quanto poco ne usiamo (15 su ~90 del registro).
- La shell usa `Sidenav` con `SidenavCollapsible::None`: un `<aside class="h-full">` senza il
  contenitore `fixed h-svh` delle altre varianti, per cui la sidebar finisce dopo l'ultima voce
  (riquadro grigio a metà schermo). Niente icone, niente gruppi, niente footer, marchio
  minuscolo; `SidenavWrapper`/`SidenavTrigger` vietati in `clippy.toml`; menu mobile scritto a
  mano con `<details>`.
- Nelle pagine ~57 elementi HTML grezzi: `<select>` nativi con classi copiate
  (`NATIVE_SELECT_CLASS`), `<input type=date>`, tabelle e stati vuoti fatti a mano; contenuto
  stirato su tutta la larghezza (2560px), nessun breadcrumb, gerarchia debole.
- Il tema è integrato correttamente: `crates/yggdrasil-ui/style/main.css` coincide con il
  template di `ui init` (ui-cli 0.3.16) e importa `style/theme.css` invariato.
- Il divieto di `SidenavWrapper` nasceva da un panic nei test: `window_event_listener` di
  `leptos_dom` 0.8.8 non fa nulla quando `is_server()` è vero, ma `is_server()` è vero solo
  con un contesto condiviso SSR (quello che `leptos_axum` crea sempre), mentre i test
  renderizzavano senza. Il server reale non va in panic.
- `ui-cli` 0.3.16 (anche il `main` su GitHub) scarica da `https://www.rust-ui.com/registry`, che
  oggi risponde 404 per ogni componente Leptos; il registro Leptos è su
  `https://leptos.rust-ui.com/registry` (`tree.md` e `styles/default/<nome>.md`).

## Obiettivo

Una UI web che sembri un prodotto rust-ui: shell da blocco Sidenav ufficiale, ogni controllo
e ogni struttura (select, date, tabelle, paginazione, stati vuoti, campi, notifiche, menu) presi
dal registro, tema dell'utente invariato, verificata a occhio pagina per pagina in chiaro e
scuro, desktop e mobile.

Fuori: TUI (l'utente la controlla per conto suo), comportamento delle server function, testi
(salvo dove la nuova struttura li sposta, per esempio la descrizione sotto il titolo), REST,
backend.

Anti-obiettivo: un'altra UI "con le classi di rust-ui" scritta a mano. Se il registro ha il
componente, si usa quello.

## Decisioni

### 1. Installazione dei componenti

- Strumento di sviluppo `packaging/ui/rust-ui-add.sh <nome>...`: fa ciò che fa `ui add` ma dal
  registro Leptos funzionante. Scarica `styles/default/<nome>.md` da
  `https://leptos.rust-ui.com/registry`, estrae il primo blocco ```` ```rust ```` (come
  `extract_rust_code_from_markdown` di ui-cli), lo scrive in
  `crates/yggdrasil-ui/src/components/ui/<nome>.rs` (gli hook in `components/hooks/`), segue le
  dipendenze di registro del `tree.md` e aggiorna i `mod.rs`. Registra nome, URL e sha256 di ogni
  file in `crates/yggdrasil-ui/rust-ui.lock`. Le dipendenze cargo dichiarate (per esempio `time`)
  si aggiungono a mano al `Cargo.toml`, verificandone la versione.
- Modalità `--check`: confronta i file installati con il registro e con il lock (come `ui diff`),
  esce con errore se qualcosa diverge senza essere dichiarato.
- I componenti già presenti si reinstallano con lo strumento (allineamento del newline e lock).
- **Modifiche locali** a un componente del registro: solo se indispensabili, marcate nel
  sorgente con un commento `// yggdrasil:` che dice perché, e dichiarate nel lock (il sha256
  registrato è quello del file modificato, con il sha256 del registro accanto). Prevista una
  sola: `SelectNative` riceve un attributo `name` (oggi non c'è modo di darlo al `<select>`,
  perché `attr:` finisce sul `<div>` esterno), così il valore arriva nei form senza JavaScript.
- `ui-cli` non si usa finché punta al registro sbagliato; scritto in `packaging/README.md`.

### 2. Tema

`style/theme.css` resta byte per byte invariato. `main.css` resta il template di `ui init` più
le aggiunte già documentate (font Inter servito dal binario, `--destructive`, token della
sidenav). I token della sidenav continuano a derivare dai token del tema; in più
`--sidenav-primary`/`--sidenav-primary-foreground` mappati su `--sidebar-primary` e
`--sidebar-primary-foreground` del tema (oggi definiti e non usati). Nessun colore nuovo.

### 3. Shell (layout autenticato)

- Base: blocco ufficiale **sidenav07 "Collapsible Sidenav with Icons"**
  (`/registry/blocks/sidenav07.md`), adattato ai nostri dati e senza i contenuti dimostrativi.
- `SidenavWrapper` con `Sidenav` collassabile a icone (`SidenavCollapsible::Icon`), a tutta
  altezza; `SidenavTrigger` nella barra superiore. Il divieto in `clippy.toml` si toglie; i
  test di rendering forniscono il contesto SSR condiviso come fa `leptos_axum`, e un test
  rende la shell senza panic.
- `SidenavHeader`: marchio (icona + "Yggdrasil PBX" + nome del tenant o "Piattaforma").
- Voci con icona del crate `icons` (già dipendenza), raggruppate con `SidenavGroupLabel`:
  - tenant: **Panoramica** (Dashboard, Chiamate attive, Registro chiamate), **Telefonia**
    (Interni, Code, Trunk, Rotte in uscita, Rotte in entrata), **Sistema** (Impostazioni).
    Filtro per permesso invariato (`tenant_nav`); un gruppo senza voci non compare.
  - piattaforma: Dashboard, Trunk IP, Chiamate attive.
- `SidenavFooter`: menu utente con **Dropdown Menu** (nome utente, cambio tema, Esci con il form
  di logout esistente).
- Barra superiore della `SidenavInset`: `SidenavTrigger`, separatore, **Breadcrumb**
  (Sezione › Pagina, più "Nuovo"/"Modifica" sulle pagine figlie).
- Mobile (sotto `md`): **Sheet** da sinistra con lo stesso contenuto della sidebar, come nel
  blocco. Il `<details>` scritto a mano sparisce.
- Contenuto in un contenitore centrato a larghezza massima (`max-w-7xl`), padding coerente.
- Navigazione invariata: link `rel="external"`, ogni pagina passa dalla guardia.
- Login, wizard di setup e pagine d'errore: blocco **login** del registro più vicino
  (`/registry/blocks/login*.md`) adattato, `ThemeToggle` del registro.

### 4. Pagine

Regola: nessun elemento di interfaccia scritto a mano se il registro ha il componente.
Corrispondenze:

| Oggi | Con rust-ui |
|---|---|
| `<select>` + `NATIVE_SELECT_CLASS` | `SelectNative` (con `name`, vedi §1) |
| `<input type=date>` | **Date Picker** in un **Popover**, valore in un `<input type=hidden>` (formato invariato, `AAAA-MM-GG`) |
| tabelle | **Data Table** (alias di `table`), intestazioni ordinabili dove oggi c'è l'ordinamento |
| "Pagina N" e link avanti/indietro | **Pagination** |
| `EmptyState` a mano | **Empty** (icona, titolo, descrizione, azione) |
| etichetta + campo + errore | **Field** (`FieldLabel`, `FieldDescription`, `FieldError`) |
| checkbox nei form | `Checkbox` o **Switch** del registro, valore in `<input type=hidden>` |
| stato con pallino colorato | **Status** / `Badge` |
| `Loading` a mano | **Skeleton** o **Spinner** |
| esito di un salvataggio | **Sonner** (toast), oltre all'esito in pagina dove già c'è |
| azioni di riga | **Dropdown Menu** (Modifica, Elimina, …) |
| riga espandibile del registro chiamate | **Collapsible** |
| titolo pagina | intestazione con titolo, descrizione e azioni a destra |

- Dashboard: card del registro con icona per metrica e **Status** per Asterisk/MongoDB.
- Registro chiamate: filtri in una barra (`Field` + `SelectNative` + date picker + pulsante),
  tabella, riga espandibile con il percorso (timeline e tabella restano, con i componenti del
  registro), paginazione.
- Comportamento invariato: stessi parametri GET, stesse server function, stessi messaggi
  d'errore, stessi permessi. I dialoghi restano nell'albero renderizzato dal server.
- Con JavaScript spento restano funzionanti come oggi i link, la ricerca testuale, i filtri con
  `SelectNative`; il date picker e i comandi che già oggi richiedono l'idratazione la
  richiedono.

### 5. Guardie automatiche

- Test che scorre i sorgenti di `src/pages/`, `layout.rs`, `app.rs` e fallisce su elementi
  grezzi che il registro copre: `<select`, `<table`, `<details`, `<input` non `type="hidden"`,
  `NATIVE_SELECT_CLASS`. Eccezioni solo con commento `// rust-ui: assente nel registro (…)`
  sulla stessa riga.
- `rust-ui-add.sh --check` gira nei test della UI (offline: confronta con il lock) e, con rete,
  a mano contro il registro.
- I test SSR esistenti si aggiornano ai nuovi `data-name` dei componenti; asserzioni di
  sostanza (permessi, voci di menu, messaggi) invariate.

### 6. Verifica visiva

- Strumento `packaging/dev/ui-screenshots.mjs` (Node, solo librerie standard, chromium headless
  via CDP): accede alla demo, fotografa ogni pagina in chiaro e scuro, 1440×900 e 390×844.
- `demo-provision.sh seed`: dati d'esempio nella demo (interni, una coda, un trunk, rotte,
  qualche chiamata nel registro scritta direttamente in MongoDB) così le pagine non sono vuote.
- Prima del merge: screenshot di tutte le pagine guardati uno per uno, più un giro in Chrome
  sulla demo aggiornata. Nessuna pagina con sidebar tagliata, controlli nativi del browser,
  testo che deborda, contrasto illeggibile nel tema scuro.

## Vincoli

- Tema invariato, nessuna risorsa esterna (CDN), font Inter dal binario.
- Nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione (i componenti del registro restano
  come sono).
- Suite verde, clippy pulito, test di installazione (che cerca nel CSS il primario
  `oklch(50.8% .118 165.612)`) verde su debian-12 e alpine-3.22.
- Commit in italiano, nessuna attribuzione; merge locale in `develop`.

## Lasciato a chi costruisce

Icona per ogni voce; quale blocco login; disposizione fine dei filtri e delle card; quali
colonne sono ordinabili (solo dove oggi c'è ordinamento); dimensione e WASM misurati e riportati.

## Revisione del 2026-10-31 (dopo aver visto la shell nuova)

L'utente ha visto la demo con la shell nuova: "molto meglio ma lungi da essere perfetta". Le
decisioni qui sotto prevalgono sulle sezioni precedenti dove le contraddicono.

1. **Spazio.** Niente contenitore centrato `max-w-7xl`: contenuto a tutta larghezza, padding
   compatto (`p-4`, `p-3` su mobile), barra superiore `h-12`, intestazione di pagina compatta
   (titolo `text-xl`, descrizione accanto o sotto in piccolo, azioni a destra). Card e righe
   dense: nessun riquadro vuoto o margine decorativo.
2. **Liste con Data Grid.** Le liste (interni, code, trunk, trunk IP, rotte in uscita e in
   entrata, registro chiamate, chiamate attive) usano **Data Grid** del registro
   (`data_grid`: ordinamento, colonne nascondibili e fissabili, selezione) al posto di
   `data_table`. L'ordinamento resta quello del server dove oggi c'è (parametri GET invariati).
3. **Modifica chiara, pagina dedicata** (scelta dell'utente). Ogni riga ha un'azione visibile
   "Modifica" (pulsante con icona matita nella riga; nessun menu per riga, l'eliminazione sta nella pagina di modifica — deciso dopo la review del Task 5 per il peso degli script dei menu) e
   il clic sulla riga (o sul nome) apre la pagina di modifica. La pagina di modifica ha in alto
   il breadcrumb, il titolo "Modifica <oggetto>", i pulsanti Salva (primario) e Annulla sempre
   visibili; "Nuovo <oggetto>" è un pulsante primario in alto a destra di ogni lista.
4. **Vista del percorso nel registro chiamate: niente tab.** La riga espansa mostra **solo** la
   vista scelta. La scelta: l'amministratore imposta il **default del tenant** in Impostazioni
   (con `Cdr: Scrittura`, default linea del tempo); ogni utente può **sostituirlo per sé** dal
   menu utente (Predefinita del tenant / Linea del tempo / Tabella). Vale per tutte le righe.
   Dati: il campo dell'utente diventa facoltativo (assente = segue il tenant); il default del
   tenant è una nuova impostazione salvata con le altre del registro. La vista effettiva la
   calcola il server e arriva in `CdrPage.view` come oggi, quindi la TUI continua a funzionare
   senza modifiche (il tasto `v` imposta la scelta personale). L'impostazione del tenant si
   espone alla web con una server function a parte, così `TenantSettingsForm` (usata dalla TUI)
   non cambia; la TUI la mostrerà quando l'utente l'avrà rivista.
5. **Linea del tempo ricca, verticale** (scelta dell'utente, bozza in Chrome). Intestazione della
   chiamata (chi → chi, esito come Badge, direzione, data, durata totale e di conversazione);
   poi un passaggio per riga: tempo dall'inizio, icona in un cerchio colorato per tipo ed esito
   (verde riuscito, rosso fallito, neutro altrimenti, quadrato pieno per la chiusura) su una
   linea verticale continua, frase con l'oggetto in grassetto, sotto i dettagli (DID, causa,
   esito come Badge, "dopo Ns"); a destra un **diagramma di Gantt**: un unico pannello con lo
   stesso sfondo per tutte le righe, griglia verticale ogni 5 s (più marcata ogni 10 s, etichette
   in alto), una corsia per passaggio separata da una riga tratteggiata, il segmento del
   passaggio (attesa, squillo, squillo senza risposta, conversazione, durata totale) posizionato
   sulla scala comune della chiamata, marcatori per i passaggi istantanei (rombo per la rotta,
   quadrato per la chiusura), legenda sotto. Passo della griglia adattato alla durata (5/10 s,
   1 min, 5 min…). Bozza approvata dall'utente:
   `docs/superpowers/specs/2026-10-31-cdr-timeline-bozza.html` (riferimento visivo).
   **Proporzioni a tutta pagina** (precisazione dell'utente): la colonna dei passaggi ha
   larghezza fissa (~340 px di testo più tempo e icona, quanto basta alle frasi) e il Gantt prende
   **tutto il resto** della larghezza, attaccato al testo; non due metà, altrimenti il testo lascia
   spazio vuoto e l'occhio non collega la barra al suo passaggio. Ogni passaggio è una riga unica
   che attraversa testo e Gantt: separatore tratteggiato a tutta riga, evidenziazione al passaggio
   del mouse su testo e segmento insieme. Solo dati già registrati nel CDR; colori solo dai token del tema
   (`--primary`, `--chart-*`, `--destructive`, `--muted*`). Su mobile la barra va sotto il
   testo. La tabella dei passaggi resta come seconda vista, in Data Grid.

## Scostamenti decisi in esecuzione

Piano `docs/superpowers/plans/2026-10-31-ui-rust-ui.md`, eseguito sul branch `feature/ui-rust-ui`
(base `b9ea5b9`, merge-base con `develop` `91f0e7f`) con subagent-driven-development; ledger
`.superpowers/sdd/2026-10-31-ui-rust-ui/progress.md`. Le decisioni della "Revisione del
2026-10-31" sopra (spazio, Data Grid, pagina di modifica, vista del percorso, Gantt) hanno
riscritto i Task 5-9 del piano in corsa: 5 kit, 6 dashboard/impostazioni/vista predefinita, 7
registro chiamate, 8 interni/code/trunk/trunk IP, 9 rotte e guardia, 10 verifica.

Decisioni prese durante l'esecuzione (le righe "Ruling" del ledger e le scelte dei task):

1. Ogni task può installare con `rust-ui-add.sh` altri componenti del registro che gli servono
   (lock e `Cargo.toml` aggiornati): la lista del Task 1 era minima, il registro è la fonte.
   Installati così `data_grid` (Task 5), `input_group` e `radio_button`.
2. `pagination`: il registro Leptos serve un file di costanti, non il componente; preso dal
   commit `34c3013` di `rust-ui/ui` su GitHub (l'ultimo con il sito Leptos), con la riga
   `// yggdrasil:` e la nota nel lock.
3. Sonner: `sonner.css` e `lazy_load_sonner.js` presi dal sito ufficiale
   `leptos.rust-ui.com` (come `tw-animate`, licenza annotata) e serviti dal binario; solo la
   variante di toast predefinita (le varianti colorate usano token che il tema non definisce).
   Il toast parte da un effetto nel browser che carica Sonner con `LazySonner.load()` e simula il
   clic su un `SonnerTrigger` nascosto con il testo come dato (`data-toast-title`): nessuno
   script inline, nessun codice costruito a runtime.
4. Niente menu azioni per riga (la tabella delle corrispondenze in §4 diceva **Dropdown Menu**):
   ogni `DropdownMenu` del registro porta ~10 KB di script inline, inerti nelle righe create dal
   client. La riga ha il pulsante "Modifica" (matita) visibile; l'eliminazione sta nella pagina
   di modifica (`DeleteCard` con `AlertDialog`). Restano i menu delle intestazioni e "Colonne"
   dove servono (numero fisso, resi dal server).
5. Modifiche locali ai componenti del registro, ognuna con `// yggdrasil:` e nota nel lock:
   `select_native` (`name`), `use_pagination` (Memo chiamato con `.get()`, senza nightly),
   `sidenav` (`data-collapsible` scritto da chiusa e aside non nascosto con `Icon`, altrimenti
   il trigger faceva sparire la sidebar), `theme_toggle` (tema di `crate::theme_toggle`, chiave
   `yggdrasil-tema`, perché le pagine d'errore non sono idratate), `data_grid` (`Show` con una
   chiusura, `aria_sort` per l'ordinamento del server, `label`), `use_virtual_scroll` (costante
   copiata nel file) e `pagination` (collegamenti `rel=external` senza `use_navigate`).
6. Le utilità `dark:` di Tailwind 4 seguivano `prefers-color-scheme` e non la classe `.dark`:
   `@custom-variant dark (&:where(.dark, .dark *));` in `style/main.css` (assente anche nel
   template di `ui init` 0.3.16); `style/theme.css` invariato.
7. Blocco intermittente dello streaming SSR nei test (Task 3b): un flag globale di
   `leptos_server` (`SuppressResourceLoad`) veniva toccato a ogni costruzione della lista delle
   rotte. `ui::route_list()` la genera una volta per processo (`OnceLock`); produzione non
   colpita (il router si costruisce una volta prima di servire).
8. Shell: niente contenitore `max-w-7xl` già dal Task 3 (poi confermato dalla revisione); la
   TUI non si tocca (`tenant_nav` resta piatta, gruppi in una funzione separata); login, setup ed
   errori dal blocco `login03` (card centrata con marchio sopra, sfondo `muted`).
9. Vista del percorso: default del tenant nelle impostazioni del registro, esposto alla web con
   server function a parte (`TenantSettingsForm` invariata); le due copie del menu utente
   (sidebar e Sheet) condividono uno stato per pagina e nessun segnale si scrive durante il
   rendering (la prima versione mandava il WASM in `unreachable`); la pagina del registro aperta
   segue la scelta senza ricaricare. L'invariante "il primo effetto non salva" è scritto nel
   codice e verificato nel browser (zero salvataggi spuri).
10. Registro chiamate: il percorso si costruisce solo all'apertura della riga (le righe chiuse
    pesano ~1 KB); senza JavaScript le righe non si aprono (prima `<details>` sì). La barra della
    conversazione è ricavata da `talk_ms`/`answered_by` del record. Su mobile le corsie del Gantt
    stanno sotto l'elenco dei passaggi (tecnica `contents`, niente HTML duplicato).
11. Pagine di modifica: intestazione in `Suspense` (il titolo dipende da permessi e dati), Salva
    sempre "Salva"; `auth_mode` dei trunk in un campo nascosto (il `RadioGroup` del registro è
    fatto di pulsanti): membri e strategia delle code, tipo di autenticazione, `Switch` e
    selettori delle rotte richiedono JavaScript per essere cambiati.
12. Guardia dei controlli grezzi: confronto sensibile alle maiuscole (i componenti Leptos sono
    PascalCase), righe di solo commento escluse, scansione ricorsiva di `src/pages/` (Task 10).
13. Verifica visiva (Task 10): il marchio resta `TreePine` ma a 20 px (`size-5`): a 16 px
    sembrava una campanella, e `TreeDeciduous` anche a 20 px; il menu utente chiuso è
    `data-[state=closed]:hidden` (nello Sheet, il cui `translate` fa da riferimento al `fixed`
    del menu, allungava lo Sheet sotto il trigger, e lo script del registro misurava il menu a
    metà dell'animazione di apertura, coprendo il trigger); le card di stato della dashboard
    usano `DetailItem` del kit; le Impostazioni mostravano già il toast (`SuccessNotice` del kit
    lo include dal Task 5), verificato nel browser. Il "menu ~230 px sopra il trigger" del Task 6
    era un effetto dello screenshot a pagina intera (la viewport si allunga, lo Sheet `h-full`
    con lei, il menu già posizionato no), non visibile nell'uso.
14. Test di installazione: la sezione 16d cercava i titoli delle pagine di un elemento ("Interno
    100", "Trunk prov", …); dal Task 8, con `Scrittura`, sono "Modifica <oggetto>":
    `in-container-test.sh` aggiornato (Task 10).
