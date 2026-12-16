# «Il mio telefono» come un telefono — piano

> **Per chi esegue:** superpowers:executing-plans (eseguito in sessione), caselle `- [ ]`.

**Obiettivo:** la pagina `/:tenant/admin/me/phone` diventa un telefono. Ha un tastierino
sempre visibile, è una pagina a sé senza menu laterale e ha due colonne.

**Architettura:**

- Nuovo guscio `PhoneShell`, senza `Sidenav`.
- Nuovo componente `DialPad`, che prende il posto della composizione di `CallsCard`.
- `CtiContent` è ridisposto su due colonne.
- Niente cambi lato server.

**Tecnologie:** Leptos 0.8, componenti rust-ui vendorizzati (bloccati), icone `icons` 0.19.

**Spec:** `docs/superpowers/specs/2026-12-16-cti-phone-page-design.md`

## Vincoli globali

- Solo componenti rust-ui. Non toccare `components/ui/`.
- I test si lanciano solo con `flock target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-ui <filtri>`.
- Ogni commit è senza attribuzione AI.
- Il markup del server deve coincidere con quello del browser. Nessun blocco dentro
  `AlertDescription`: c'è il test di guardia.
- L'indirizzo, i permessi e l'instradamento delle chiamate (`Cti::place_call`) restano
  invariati.

## Punti da guardare in revisione

- Pagina con il telefono nel browser `Unavailable` o `Off`: i tasti scrivono nel display, non
  mandano toni.
- Display pieno (40 caratteri): un tasto in più non aggiunge cifre.
- Utente con il solo `WebCti`: `panel_href` dà `/acme/admin/me/contacts` se ha Contacts,
  altrimenti `None`.
- Larghezza 390 px: una colonna, senza scorrimento orizzontale.
- Chiamata partita dal tastierino: il display si svuota, come prima.

---

### Task 1: guscio senza menu laterale

**File:** `crates/yggdrasil-ui/src/layout.rs`, `crates/yggdrasil-ui/src/pages/mod.rs`,
`crates/yggdrasil-ui/tests/it/webphone_page.rs`.

- [x] In `layout.rs` estrarre da `AppShell` lo script di sonner e il contenitore, in
      `fn ToastHost(path_view: Option<PathViewMenuState>)`. `AppShell` lo usa.
- [x] Aggiungere `pub fn panel_href(tenant: &str, permissions: &Permissions) -> Option<String>`.
      Restituisce la prima voce di `tenant_nav` con `href` diverso da `/{tenant}/admin/me/phone`.
      Il test unitario in `nav_tests` copre due casi:
      - tutti i permessi: `Some("/acme/")`;
      - solo `web_cti` e `contacts` in Scrittura: `Some("/acme/admin/me/contacts")`.
- [x] Aggiungere `#[component] pub fn PhoneShell(panel_href: Option<String>, logout: ViewFn, password_href: Option<String>, children: Children)`.
      - L'`header` ha il link «Pannello» con `ArrowLeft`, se c'è, e `UserMenu` a destra.
      - Il `main` è `mx-auto w-full max-w-7xl p-3 md:p-4`.
      - Poi c'è `ToastHost`.
      - Il guscio porta `data-name="PhoneShell"`.
- [x] In `pages/mod.rs` aggiungere `TenantPhoneShell(children)`. Fornisce il telefono nel
      browser come `TenantShell`, senza `PhoneBar`.
- [x] Il test `phone_page_shell_without_sidenav` usa `shell("/acme/admin/me/phone", all)`.
      Verifica:
      - `data-name="PhoneShell"` presente;
      - nessun `data-name="PhoneBar"`;
      - nessun `data-sidenav`, l'attributo che usa il Sidenav (da verificare).
- [x] Commit.

### Task 2: tastierino

**File:** `crates/yggdrasil-ui/src/pages/cti.rs`, `crates/yggdrasil-ui/src/cti.rs` (testi),
`crates/yggdrasil-ui/tests/it/webphone_page.rs`.

- [x] Aggiungere i testi:
      - `CARD_DIAL` «Tastierino»
      - `DIAL_DELETE` «Cancella l'ultima cifra»
      - `DTMF_SENT` «Toni inviati: {}»
      - `PANEL_LINK` «Pannello»
- [x] Aggiungere `fn DialPad(cti: Cti)`. Ci si sposta da `CallsCard` il form di composizione,
      insieme a `from_dial_box`, all'effetto su `cti.dial.value()` e all'errore.
      - Display: `InputGroup` con `Input` `id="cti-dial"` e `text-lg font-mono`, e un tasto
        ghost con l'icona `Delete` per cancellare l'ultima cifra.
      - Tasti: griglia `grid-cols-3 gap-2` di 12 `Button` outline `h-12 text-lg font-mono`,
        con `data-key`.
      - «Chiama»: `Button` largo `w-full`.
- [x] Il clic su un tasto fa due cose diverse:
      - telefono nel browser in `InCall`: `phone.dtmf(key)` e la cifra in coda a `tones`;
      - altrimenti: la cifra in coda al numero, se il numero è sotto i 40 caratteri.
- [x] Un `Effect` svuota `tones` quando lo stato del telefono esce da `InCall`.
- [x] Il test `dial_pad_keys_and_call` usa `body(overview(true,false), setup())` e verifica
      che `CtiDialPad` abbia:
      - `id="cti-dial"`;
      - i tasti `data-key` in ordine `1…9 * 0 #`;
      - `DIAL_BUTTON`.
- [x] Commit.

### Task 3: disposizione e pagina

**File:** `crates/yggdrasil-ui/src/pages/cti.rs`, `crates/yggdrasil-ui/src/pages/webphone.rs`,
`crates/yggdrasil-ui/tests/it/webphone_page.rs`.

- [x] `CtiPage` usa `TenantPhoneShell`.
- [x] Nuova disposizione di `CtiContent` (`data-name="CtiLayout"`), con la griglia
      `lg:grid-cols-[22rem_minmax(0,1fr)]`:
      - colonna `CtiPhoneColumn`: `DialPad` e `WebPhoneCard keypad=false`;
      - colonna `CtiSideColumn`: la griglia `md:grid-cols-2` con Interno e Presenza, poi
        `CallsCard`, poi `CtiTabs`.
- [x] `WebPhoneCard` riceve `#[prop(default = true)] keypad: bool`, passato a `CallControls`.
      La `PhoneBar` resta con il tastierino.
- [x] Aggiornare i test:
      - `first_row_three_cards` diventa `layout_phone_column_first`;
      - `keypad_server_rendered`: la `Card` della pagina non ha `WebPhoneKeypad`, la barra sì.
- [x] Commit.

### Task 4: verifica

- [x] Clippy `-D warnings` sulla UI. Test `-p yggdrasil-ui`.
- [x] Build release, binario nella demo. Sulla pagina `/demo/admin/me/phone` controllare:
      - nessuna eccezione;
      - i tasti scrivono nel display e «⌫» cancella;
      - a 1440 px due colonne, a 390 px una sola.
- [x] Merge `--no-ff` su develop.
