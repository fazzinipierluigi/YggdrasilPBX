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
