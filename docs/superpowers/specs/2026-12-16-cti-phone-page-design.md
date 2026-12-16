# «Il mio telefono» come un telefono — design breve

Data: 2026-12-16. Parte da `develop` (HEAD `2e09cad`). Base: spec del pezzo 11
(`2026-12-13-phase4-web-cti-design.md`, §8) e del pezzo 12 (`2026-12-14-phase4-webrtc-design.md`, §15-16).

## Perché

L'utente vuole che la Web CTI funzioni «come un telefono per usare il tuo interno».
Oggi le cose che non vanno sono tre:

- Per comporre un numero c'è solo il campo di testo «Numero o interno», in testa a
  «Chiamate in corso».
- Il tastierino del telefono nel browser compare solo durante una chiamata e solo per i
  toni: con quello non si avvia una chiamata.
- La pagina è dentro il pannello, con il menu laterale.

## Obiettivi

- **Tastierino sempre visibile**: display del numero e 12 tasti grandi (`1`-`9`, `*`,
  `0`, `#`).
  - Accanto al display c'è un tasto per cancellare l'ultima cifra.
  - Sotto c'è un «Chiama» largo.
  - Il numero si può anche scrivere o incollare nel display; Invio chiama.
- **I toni durante la chiamata**: durante una chiamata del telefono nel browser gli
  stessi tasti mandano i toni (DTMF) e non scrivono nel display. Il tastierino a comparsa
  «Tastiera» sparisce dalla `Card` del telefono nel browser, ma resta nella barra delle
  altre pagine.
- **Pagina a sé, senza menu laterale**.
  - In alto c'è una barra sottile con il link «Pannello», che riporta alla prima pagina
    del pannello che l'utente può aprire (senza pagine, niente link), e il menu utente
    (password, uscita).
  - Nella pagina resta l'intestazione «Il mio telefono · Interno 101 · Mario Rossi».
- **Due colonne su schermo largo**.
  - A sinistra, larga circa 22rem, c'è il telefono: il tastierino e, sotto, la `Card`
    «Telefono nel browser», con risposta, muto, riaggancio e microfono.
  - A destra ci sono «Il mio interno» e «Presenza» affiancate, poi «Chiamate in corso»
    con attesa, trasferimento e riaggancio, poi le schede Contatti, Storico e Segreteria.
- **Una colonna su schermo stretto**: prima il telefono, poi il resto.

## Cosa resta com'è

- L'instradamento di «Chiama»: con il telefono nel browser pronto la chiamata parte dal
  browser, altrimenti c'è il click-to-call del centralino (`Cti::place_call`).
- L'indirizzo resta `/:tenant/admin/me/phone`. Non cambiano l'atterraggio dopo il login,
  la voce «Il mio telefono» del menu, il link della barra del telefono e le prove f4m/f4n.
- I permessi restano `WebCti: Scrittura`, come prima.

## Non obiettivi

- Toni durante una chiamata del telefono fisso: il fisso ha la sua tastiera.
- Finestra a comparsa o app installabile.
- Cambi lato server.

## Anti-obiettivi

- Un errore di idratazione nella pagina, cioè markup del server diverso da quello del
  browser.
- Controlli fatti a mano fuori da rust-ui.
- Una regressione dell'instradamento delle chiamate.

## Approcci considerati

1. **Indirizzo nuovo (`/:tenant/phone`) con guscio nuovo.** Va aggiornato tutto ciò che
   punta alla pagina: atterraggio, voce del menu, barra, rotte protette, prove e2e. Il
   lavoro cresce senza un guadagno per l'utente. Scartato.
2. **Stesso indirizzo, guscio nuovo senza menu laterale (scelto).** Cambia solo la vista.
3. **Nascondere il menu laterale con le classi CSS dentro `AppShell`.** È fragile: il
   guscio resta quello del pannello, con breadcrumb e `Sheet` per lo schermo stretto.
   Scartato.

## Come (scelte nostre)

- **`PhoneShell` in `layout.rs`**: è il guscio senza `Sidenav`.
  - Contiene l'intestazione `h-12` con il link «Pannello» (un `<a rel="external">` con lo
    stile di un `Button` ghost e l'icona `ArrowLeft`) e `UserMenu`.
  - Il `<main>` è centrato, con `max-w-7xl`.
  - Contiene anche il contenitore di sonner, che si estrae da `AppShell` in un componente
    comune.
- **`TenantPhoneShell` in `pages/mod.rs`**: fornisce il telefono nel browser
  (`provide_web_phone`), come `TenantShell`, ma senza `PhoneBar`.
  - Il link «Pannello» porta alla prima voce del menu del tenant diversa da questa pagina.
  - A calcolarla è la funzione pura `panel_href(tenant, permissions) -> Option<String>`.
- **`DialPad` in `cti.rs`** (`data-name="CtiDialPad"`): ingloba la composizione che oggi
  sta in `CallsCard`, compresi lo svuotamento dopo la chiamata e l'errore di `ui_cti_dial`.
  - I tasti sono `Button` outline alti, con `data-key`.
  - Durante una chiamata del browser un tasto chiama `WebPhone::dtmf` e aggiunge la cifra
    alla riga «Toni inviati: …».
  - La riga si svuota quando la chiamata finisce.
- **`WebPhoneCard`**: riceve la prop `keypad: bool`, `false` nella pagina; la `PhoneBar`
  la tiene accesa.

## Prove

- Test SSR (`tests/it`):
  - `CtiDialPad` ha display, 12 tasti in ordine e «Chiama».
  - La disposizione ha la colonna del telefono prima dell'altra.
  - Il guscio della pagina non ha `Sidenav` né `PhoneBar`.
  - `panel_href` copre i casi con e senza altre pagine.
  - La `Card` della pagina non ha più il popover «Tastiera», la barra sì.
- Controlli finali: clippy, test della UI e prova sulla demo. La prova controlla che non ci
  siano eccezioni, che il tastierino scriva nel display e che a 390 px la pagina stia in una
  colonna.
