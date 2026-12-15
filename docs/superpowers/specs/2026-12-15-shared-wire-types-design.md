# Tipi condivisi fra server, UI e TUI (`yggdrasil-wire`)

Data: 2026-12-15. Origine: report `docs/audit-codice-2026-12-14.md`,
finding V-01 e U-13, decisioni 7 e 8 della §6; Task 11 del piano
`docs/superpowers/plans/2026-12-14-audit-cleanup.md`. Censimento di
partenza: `.superpowers/sdd/2026-12-14-audit-cleanup/task-11-census.md`.

## Intento

Le strutture dati che viaggiano fra server, UI e TUI sono in buona parte
copiate a mano. Una copia che diverge passa in silenzio: `PhoneItem` della
TUI ha già perso `last_directory_at` (V-01). L'utente vuole un'unica
definizione per ogni struttura che oggi è davvero doppia, in un crate
separato, così che una divergenza diventi un errore di compilazione.

## Cosa dice il censimento

- `tui_channel/` non definisce strutture proprie: serializza tipi di
  `services::*`, di `yggdrasil-telephony`, di `yggdrasil_ui::server` o del
  protocollo della TUI (già unici, il server importa `yggdrasil-tui`).
- La TUI ha **41 copie a mano** di tipi del server che non stanno in
  `yggdrasil_ui`: 8 in `protocol.rs` (segreteria, registrazioni,
  conferenze, `Role`) e 33 `*Item` in `ui/phones.rs`, `phone_files.rs`,
  `phone_keys.rs`, `firmware.rs`, `provisioning.rs`. L'unico controllo è un
  `debug_assert!` in `tui_channel/recordings.rs:139`.
- La UI ha 321 tipi in `src/server/`: circa **34 gemelli campo per campo**
  di un tipo del server, circa 80 involucri, circa 111 con conversione vera
  (enum in testo, date in secondi Unix, segreti nascosti), circa 54
  moduli di input, 21 tabelle `*Backend`.
- Circa metà dei tipi del server coinvolti derivano `ToSchema` e sono corpi
  della REST pubblica: il loro JSON e il loro schema OpenAPI non devono
  cambiare.
- Grafo: server → {tui, ui}, tui → ui, ui → nessun crate del workspace. Un
  crate foglia solo serde si importa da tutti e tre senza cicli.

## Obiettivi

1. Crate nuovo `crates/yggdrasil-wire`, foglia (nessuna dipendenza del
   workspace), con `serde` e `time` (già nel WASM della UI, nessun peso
   nuovo; serve per le date, decisione 11), compilabile in
   `wasm32-unknown-unknown`. Feature opzionale `openapi` che aggiunge
   `utoipa::ToSchema`, come fa già `yggdrasil-telephony`.
2. Le 41 copie della TUI spariscono: la TUI decodifica il tipo di
   `yggdrasil-wire`, lo stesso che il server serializza.
3. I gemelli campo per campo fra UI e server (circa 34) diventano un tipo
   solo in `yggdrasil-wire`.
4. Gli involucri i cui figli sono tutti diventati tipi di `yggdrasil-wire`
   si uniscono anch'essi; gli altri restano.
5. Un test di contratto per ogni `Op` della TUI la cui risposta non è un
   tipo di `yggdrasil-wire` (per esempio una `json!` composta a mano):
   decodifica la risposta reale del canale nel tipo della TUI. Il
   `debug_assert!` di `recordings.rs` diventa un tipo vero o un test.
6. `parse_mac`: UI e server con la stessa regola (U-13), una sola funzione.

## Non obiettivi

- L'opzione B: i circa 111 tipi con conversione vera restano separati. Lo
  stesso vale per i tipi **della UI** con valori segreti nascosti
  (`*_set`, `url_masked`): restano dal lato UI per scelta. Le copie della
  TUI di tipi del server con campi segreti (`SettingsItem` di
  `ProvisioningView`, `ConferenceRoomRow`, `DetailItem`) invece si uniscono
  come le altre (decisione 12).
- Spostare le server function (`#[server]`) o separare i file della UI fra
  tipi e funzioni oltre il necessario.
- Toccare `yggdrasil-shared` (decisione 1: resta com'è).
- Togliere la dipendenza della TUI da `yggdrasil-ui` (oggi porta leptos nel
  binario della TUI): problema reale, fuori da questo lavoro.
- Tipi solo della TUI (stato degli schermi) e moduli di input della UI.

## Anti-obiettivi (fallimento anche se compila)

- Qualsiasi cambio del JSON in uscita: REST v1, server function della UI,
  canale della TUI. Byte per byte.
- Qualsiasi cambio dello schema OpenAPI, compresi i nomi dei componenti.
- Dipendenze pesanti nel WASM: niente `chrono`, `bson`, `mongodb`, `tokio`
  in `yggdrasil-wire`. Un tipo che ne ha bisogno non si sposta.
- Un **valore** segreto che arriva a chi oggi non lo riceve (al WASM, o a
  un utente della TUI senza il permesso di scrittura). La definizione di
  un tipo con un campo segreto può stare in `yggdrasil-wire`: conta chi
  riceve il valore, e quello non cambia.

## Vincoli

- Le regole globali del piano della revisione valgono tutte (worktree con
  `target` proprio, commit senza attribuzione AI, test solo con
  `packaging/dev/test.sh`, `cargo check --workspace --bins` a fine task).
- La decisione dell'utente: crate separato, non `yggdrasil-shared`.
- L'utente potrebbe in futuro passare all'opzione B: l'organizzazione di
  `yggdrasil-wire` deve permettere di aggiungere tipi senza rifarla.

## Approcci considerati

- **A, scelto dall'utente (2026-12-15):** unire solo i doppioni veri (le 41
  copie della TUI, i gemelli campo per campo, gli involucri banali), con un
  test di contratto per il resto. Nessun JSON cambia. L'utente ha detto
  «per ora A ma non escludo di cambiare idea».
- **B:** far usare a UI e TUI la forma del server anche per i tipi con
  conversione (date RFC 3339, enum veri) e spostare la conversione nel
  client. Circa 100 tipi in più tolti, ma cambia il JSON interno della UI,
  servono le date nel WASM e i tipi con segreti restano comunque separati.
- **Solo test di contratto, nessun tipo condiviso** (il «minimo» di V-01):
  scartato dalla decisione 7, l'utente vuole tipi condivisi.

## Decisioni di progetto (proposte da me, correggibili)

1. **Moduli per dominio** in `yggdrasil-wire`: `phones`, `phone_files`,
   `phone_keys`, `firmware`, `provisioning`, `voicemail`, `recordings`,
   `conferences`, `classes`, `queues`, `security`, `sip_tls`, …: gli stessi
   nomi di `yggdrasil-ui/src/server/`, così un passaggio futuro a B trova
   il posto già pronto.
2. **Chi possiede il tipo:** il tipo vive in `yggdrasil-wire`; il crate di
   origine (`yggdrasil-server` `services::*`, `yggdrasil-telephony`,
   `yggdrasil-ui::server`) lo ri-esporta con `pub use` dal percorso di
   prima, per non toccare centinaia di import. Metodi e `impl` che
   dipendono da tipi del crate di origine diventano funzioni libere o
   trait nel crate di origine.
3. **Nome del tipo unito:** se il tipo deriva `ToSchema` vince il nome del
   server, perché è il nome del componente OpenAPI. Altrimenti vince il
   nome della UI, che è quello che la TUI già usa di più. Nessun `type`
   alias di comodo per il nome perdente: si rinominano gli usi.
4. **Regola per unire due tipi:** si uniscono solo se, per gli stessi dati,
   la serializzazione è identica sui due percorsi (attributi serde
   compresi: `default`, `skip_serializing_if`, `rename`). Un tipo che
   differisce anche solo in un attributo resta separato o si allinea
   *dal lato che non è pubblico*, mai cambiando la REST.
5. **Prova di invarianza:** prima di spostare un dominio si scrive un test
   che serializza un esempio di ogni tipo coinvolto e confronta con il
   JSON atteso scritto nel test (snapshot a mano). Lo stesso test passa
   prima e dopo. Lo schema OpenAPI si confronta per intero prima e dopo
   (dump in un file temporaneo e `cmp`, come fatto nel Task 10).
6. **Telephony:** i tipi di telephony che la TUI copia (`ExtraLine`,
   `PhoneOverrides`, `EffectiveSettings`, `TemplateError`,
   `FirmwareWarning`, `KeyWarning`, `FirmwareReference`, tipi dei tasti)
   si spostano in `yggdrasil-wire` se sono solo dati serde senza
   dipendenze pesanti; telephony dipende da `yggdrasil-wire` e li
   ri-esporta. Se un tipo porta logica che serve alla generazione della
   configurazione, la logica resta in telephony come funzione o trait.
7. **`RecordingsOverview`:** diventa una struct di `yggdrasil-wire` che il
   server costruisce al posto della `json!` composta a mano; il
   `debug_assert!` sparisce.
8. **`parse_mac`:** un nucleo comune di normalizzazione delle cifre
   (in `yggdrasil-wire`) chiamato sia da `Mac::parse` di telephony sia da
   `parse_mac` della UI; le due funzioni tengono firma ed errori di oggi.
   Il `trim` si applica solo dove il MAC arriva da un utente (moduli della
   UI, corpi della REST e della TUI), non sui percorsi del provisioning e
   del TFTP (nomi di file, user agent), che restano come sono. È l'unico
   cambio di comportamento ammesso, ed è nel senso più permissivo.
9. **Ordine della migrazione:** prima il crate vuoto e i test di
   invarianza; poi telefoni (il gruppo più grande della TUI e il bug di
   V-01), file e tasti dei telefoni, firmware e provisioning; poi
   segreteria, registrazioni, conferenze; infine i gemelli della UI
   dominio per dominio. Un commit per dominio, ogni commit verde.
10. **Test di contratto della TUI:** nuovo modulo in `tests/it` del
    server che, per ogni `Op` del canale TUI, esegue la richiesta reale e
    decodifica la risposta nel tipo che la TUI usa. Così il test resta
    utile anche per le `Op` future.

11. **Date:** i tipi dei telefoni che la TUI copia hanno campi
    `bson::DateTime` serializzati in RFC 3339 dall'helper `date`
    (`try_to_rfc3339_string`). In `yggdrasil-wire` un newtype
    `Timestamp` (millisecondi Unix, come `bson::DateTime`) con serde a
    mano, implementato con `time`, che produce **lo stesso testo** di oggi,
    frazioni di secondo comprese (lo prova il test di invarianza della
    decisione 5, con date con e senza millisecondi). Il server converte con
    `From<bson::DateTime>` e ritorno, nel crate del server. Così il gruppo
    dei telefoni, e con lui il bug di V-01, entra nell'unificazione.
12. **Tipi con segreti nella TUI:** la TUI riceve già oggi l'URL con il
    token solo se ha il permesso di scrittura, ed è il server a decidere.
    Il tipo unito porta il campo come oggi; il `Debug` che maschera resta,
    e la funzione di mascheratura (`prov::mask_url`, solo testo) si sposta
    in `yggdrasil-wire` perché il `Debug` vive col tipo.
13. **Tolleranza della TUI in lettura:** oggi le copie della TUI sono
    tolleranti (campi con `#[serde(default)]`, enum letti come testo,
    avvisi sconosciuti scartati). La TUI e il servizio si aggiornano
    insieme, ma durante un aggiornamento possono girare versioni diverse.
    Si conserva la tolleranza con attributi che agiscono solo in lettura
    (`#[serde(default)]` sui campi, una variante `#[serde(other)]` dove
    la TUI oggi scarta i valori sconosciuti), che non cambiano il JSON in
    uscita. Dove servirebbe cambiare il tipo pubblico per tollerare (per
    esempio una variante in più in un enum con `ToSchema`), il campo resta
    rigido e lo si annota nel log.

## Lasciato a chi costruisce

- L'elenco esatto dei gemelli UI-server: il censimento dà una stima
  (circa 34) con il metodo usato; chi costruisce verifica ognuno con la
  regola 4 e annota quelli scartati con il motivo.
- Quali involucri entrano (obiettivo 4), con lo stesso criterio.
- La divisione fra tipi e `#[server]` fn nei file della UI dove un tipo
  da spostare usa costanti `crate::` (esempio
  `crate::call_apps::VM_DEFAULT_RING` in `server/voicemail.rs:21`): la
  costante si sposta in `yggdrasil-wire` solo se è parte del contratto,
  altrimenti si passa come valore.

## Come si verifica

- Test di invarianza del JSON e confronto dello schema OpenAPI, prima e
  dopo ogni dominio.
- Test di contratto della TUI su tutte le `Op`.
- `cargo check -p yggdrasil-wire --target wasm32-unknown-unknown` (o
  `packaging/ui/build-site.sh`) e la build del sito.
- Le suite `-p yggdrasil-ui`, `-p yggdrasil-tui`, i filtri `ui_`, `tui_`,
  `api_v1` del server; a fine lavoro il giro `--all` del Task 13.
- Il conteggio dei tipi tolti e dei gemelli scartati, nel log del piano.
