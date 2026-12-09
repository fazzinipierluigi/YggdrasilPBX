<p align="center">
  <img src="docs/assets/yggdrasil-logo.svg" alt="Yggdrasil PBX" width="160">
</p>

<h1 align="center">Yggdrasil PBX</h1>

<p align="center">
  Centralino VoIP multi-tenant in Rust basato su Asterisk, con pannello web e TUI da terminale.
</p>

---

> **Stato: in sviluppo.** Le Fasi 0 (fondamenta), 1 (MVP telefonico), 2 (applicazioni core) e 3
> (provisioning e rubriche) sono chiuse; la Fase 4 (API e CTI) è in corso, con il pezzo 1
> (utenti e ruoli, scheletro della v1) completato. Il primo rilascio stabile arriva dopo la Fase 11
> (`docs/roadmap.md`). Esistono prerelease canary (`X.Y.Z-canary.N`) costruite da `develop`, non
> adatte alla produzione.

## Cosa fa oggi

- **Multi-tenant**: ogni tenant ha il suo database MongoDB, i suoi utenti e ruoli (RBAC per
  risorsa con livelli Nessuno / Elenco / Lettura / Scrittura); la piattaforma gestisce i tenant
  e approva i trunk per indirizzo IP.
- **Telefonia**: interni SIP con credenziali generate, code con strategie e membri, trunk
  (con registrazione o per indirizzo IP), rotte in uscita e in entrata con anteprima,
  chiamate attive in tempo reale. Asterisk è scaricato, verificato (firma ed25519) e
  supervisionato dal servizio; la configurazione si ricarica via ARI.
- **SIP cifrato** (Fase 3, pezzo 4): trasporto TLS sulla porta 5061 e SRTP (SDES) con un solo
  certificato della piattaforma, per interni (cifratura `nessuna`, `preferita`, `obbligatoria`),
  telefoni (trasporto `tls`) e trunk. Un interno «obbligatoria» passa dalla guardia del
  contesto `tenant-{slug}-sys_secure`, che risponde 488 a chi chiama senza un canale cifrato;
  il rinnovo del certificato è una ricarica, lo spegnimento riavvia Asterisk. Prova end-to-end
  16r (306 verifiche) con un telefono python che parla TLS e SRTP veri. Limiti: nessun telefono
  fisico; le parti **[ASSUNZIONE]** delle prove preliminari vanno confermate su hardware.
- **TFTP integrato e guida DHCP** (Fase 3, pezzo 5): un server TFTP in sola lettura dentro il
  servizio (spento di default, porta 6969, solo reti fidate) per i telefoni che scaricano la
  configurazione dall'opzione 66 del DHCP, con gli stessi file del provisioning HTTPS, e una
  guida DHCP (opzioni 66, 160 e 43) nel pannello e nella TUI. Il servizio non apre mai la 69:
  il reindirizzamento (nftables o iptables) lo scrive l'amministratore dell'host. Il token
  viaggia in chiaro nella LAN e la configurazione cifrata (TLS o SRTP) non si serve in TFTP.
  Il Plug-and-Play SIP (multicast) è nel backlog della Fase 11: Asterisk tiene la 5060 su
  `0.0.0.0` senza `SO_REUSEADDR` e non c'è modo di entrare nel gruppo senza una patch.
  Dettagli e limiti: `packaging/README.md`, «TFTP e guida DHCP». Prova end-to-end 16s.
- **Rubrica condivisa e nome del chiamante** (Fase 3, pezzo 6): una rubrica per tenant (nome,
  cognome, azienda, email, note e fino a 8 numeri) con ricerca, importazione ed esportazione CSV
  (UTF-8 e Windows-1252, anteprima, «aggiungi» o «sostituisci»), pannello, REST e TUI. In entrata
  Asterisk chiede al servizio il nome di chi chiama (`CURL()` verso un listener su 127.0.0.1 con una
  chiave solo nell'intestazione, timeout di 1 s) e lo scrive nel `From`; il nome compare anche nel
  registro chiamate, in entrata e in uscita. Opzioni: sempre, se manca, mai. Prova end-to-end 16t
  (280 verifiche della 16t su debian-12). Limiti: nessun telefono fisico; vCard, Google e Outlook
  nel backlog; il nome si cerca solo in entrata; la verbosità di Asterisk non va alzata a 3 o più
  in produzione (mostra la chiave). L'esportazione dalla TUI scrive in
  `/var/lib/yggdrasil/exports/<tenant>/` (file `0600`, cancellato dopo 7 giorni); l'importazione
  legge da `/srv/yggdrasil-import/<tenant>/`. Dettagli: `packaging/README.md`, sezione 16t.
- **Contatti personali e legame utente-interno** (Fase 3, pezzo 7): ogni utente del pannello,
  anche senza alcun modulo, ha la pagina «I miei contatti» (`/{t}/admin/me/contacts`, REST
  `/{t}/me/contacts…`) con gli stessi campi, ricerca e CSV della rubrica condivisa, fino a 2000
  contatti, e «Cancella tutti i miei contatti». Li vede solo lui: nessun permesso, nemmeno di
  `tenant-admin`, apre i contatti altrui; audit e log non ne riportano mai i contenuti.
  L'amministratore con `Extensions: Scrittura` lega un utente a un interno (uno a uno, anche
  dalla TUI): sulle chiamate in entrata dirette a quell'interno il nome viene prima dai contatti
  personali dell'utente, poi dalla rubrica condivisa, poi dal provider, con una sola richiesta
  per chiamata; l'utente può spegnere la scelta. I dati di un utente rimosso si cancellano
  all'avvio e ogni notte; contatti e legame sono nel backup del tenant. Prova end-to-end 16u.
  Limiti: il nome personale si cerca solo quando la destinazione della rotta è un interno (ring
  group, code e IVR usano la rubrica condivisa); il nome segue la chiamata (cellulare, follow-me,
  trasferimenti, segreteria); chi gestisce server, database o backup legge tutto. Dettagli:
  `packaging/README.md`, «Contatti personali».
- **Utenti e ruoli** (Fase 4, pezzo 1): l'amministratore crea, modifica, disattiva e cancella gli
  utenti del tenant e i ruoli personalizzati dal pannello (`/{t}/admin/users`,
  `/{t}/admin/roles`), dalla TUI e dall'API v1, con il modulo nuovo «Utenti e ruoli» (`Users`).
  Nome utente immutabile, email facoltativa, password temporanea scelta o generata (20
  caratteri, mostrata una volta) con il cambio obbligatorio al primo accesso: fino al cambio la
  sessione apre solo la pagina `/{t}/password` (e `POST /api/v1/me/password`), su ogni
  superficie. Regole di concessione: nessuno crea, modifica, assegna o cancella un ruolo con
  livelli sopra i propri, né agisce su un utente con permessi più alti (così il responsabile
  della privacy resta fuori dalla portata dell'amministratore); nessuno disattiva, cancella o
  cambia i ruoli di se stesso; il tenant non resta mai senza un utente attivo con `Users:
  Scrittura` (409 `last_user_manager`); il breakglass non conta per concedere. Disattivazione e
  reimpostazione chiudono le sessioni; la cancellazione toglie anche ruoli, contatti personali e
  legame all'interno. Recupero dalla piattaforma (pagina «Tenant», `/platform/admin/tenants`, e
  `/api/v1/platform/tenants/{slug}/…`): l'amministratore della piattaforma crea utenti, assegna
  qualunque ruolo (anche `privacy-admin`) e reimposta le password, sempre con l'ultimo gestore
  protetto; non legge né modifica i ruoli del tenant e non cancella utenti. Tutto finisce
  nell'audit del tenant (e della piattaforma), mai le password. Prova end-to-end f4a.
- **API v1** (Fase 4, pezzo 1, scheletro): `/api/v1` con la sessione del pannello (cookie
  `ygg_session`, oggi `<slug>.<token>`: il tenant viene dalla credenziale, `Yggdrasil-Tenant`
  facoltativa e verificata), errore unico `{"error": {"code", "message", "field"}}` con codici
  stabili, collezioni con `limit` (50, massimo 200) e `cursor` opaco, 404 e 405 in JSON. Rotte
  di utenti, ruoli, catalogo dei moduli (`/api/v1/permissions/modules`), `me` e piattaforma;
  descrizione OpenAPI 3.1 pubblica in `/api/v1/openapi.json`. Il Bearer per le applicazioni
  arriva nel pezzo 2. Esempio:
  `curl -b 'ygg_session=…' https://pbx.example/api/v1/users?limit=50`.
- **Rubrica sui telefoni** (Fase 3, pezzo 8): i telefoni scaricano interni, rubrica condivisa
  e contatti personali dallo stesso server di provisioning, con lo stesso token e lo stesso MAC
  della configurazione, nei formati Yealink (un URL per elenco), Snom (tbook e minibrowser con
  ricerca e pagine), Grandstream, Fanvil, Poly e in un JSON generico per tutti; gli URL entrano
  da soli nei file generati (Fanvil a mano), con un tasto «Rubrica» e le variabili `directory`
  nei template. Spenta di default; limite di voci, numeri già pronti da comporre con il prefisso
  per l'esterno, `ETag` e 304, ultimo scaricamento registrato sul telefono. I contatti personali
  arrivano solo con il consenso dell'utente («Mostra i miei contatti sul telefono»), solo in
  HTTPS, solo al telefono del suo interno e mai alle postazioni condivise; l'utente vede da quale
  IP sono stati scaricati l'ultima volta. Prova end-to-end 16v. Limiti: nessun telefono fisico
  (le parti **[ASSUNZIONE]** dei formati vanno confermate su hardware); chi ha token e MAC di un
  telefono legge quello che legge il telefono. URL, schema e dettagli sotto e in
  `packaging/README.md`, «Rubrica sui telefoni».
- **Provisioning dei telefoni** (Fase 3): inventario per tenant e configurazione
  scaricata in HTTPS da un URL con token per 47 modelli di Yealink (anche le basi DECT W60B,
  W70B, W80B), Snom, Grandstream, Fanvil, Poly e Gigaset (basi DECT N610, N670, N870); più
  linee per telefono, tasti programmabili (linea, BLF, parcheggio, chiamata rapida, codici di
  servizio) con modelli dei tasti per tenant e BLF sugli hint di Asterisk; fuso, lingua,
  formato dell'ora e suoneria ereditati dal tenant o propri del telefono; **file
  personalizzati** per modello (template minijinja in una sandbox, «Aggiunte» al file generato
  o «File intero», con anteprima mascherata e ripiego sul file generato) e **firmware** da una
  libreria della piattaforma, con un predefinito per modello e la scelta di ogni tenant
  (Yealink, Snom, Grandstream, Poly e Gigaset; Fanvil si aggiorna dalla pagina web del
  telefono). Variabili, limiti, caricamento con `curl` e reverse proxy: `packaging/README.md`,
  «File personalizzati e firmware».
- **Registro chiamate (CDR)**: ricerca per numero, date, direzione ed esito; percorso di ogni
  chiamata passo per passo, come linea del tempo con diagramma di Gantt o come tabella;
  conservazione configurabile per tenant; numeri e nomi esterni censurati per chi non ha il
  permesso sui dati personali.
- **Pannello web**: Leptos (SSR + idratazione) con i componenti del registro
  [rust-ui](https://leptos.rust-ui.com), tema chiaro e scuro, servito dal binario stesso.
- **TUI di amministrazione** (`yggdrasil tui`, ratatui): le stesse pagine del pannello web via
  terminale/SSH, più i log in tempo reale e l'avvio e l'arresto di Asterisk e del servizio;
  funziona anche quando il pannello web non è raggiungibile.
- **Installazione**: un solo `install.sh` portabile, binario statico, servizio systemd oppure
  OpenRC; artefatti firmati. Provato su una matrice di distribuzioni (fra cui Debian 12 e
  Alpine 3.22).

Le fasi successive (API e CTI, instradamento dinamico, AI agents, contact center, …) sono
descritte in `docs/roadmap.md` e `docs/feature-catalog.md`.

## Rubrica sui telefoni: URL e JSON

Base `{public_url}/_prov/{token}` (l'URL di provisioning del tenant), `{mac}` di 12 cifre
esadecimali, `{elenco}` fra `interni`, `rubrica` e `personali`. Ogni formato si serve solo ai
telefoni del suo produttore; il JSON a ogni telefono in inventario.

| Produttore | URL |
|---|---|
| Yealink | `…/dir/{mac}/yealink-{elenco}.xml` (un URL per elenco) |
| Snom | `…/dir/{mac}/snom-tbook.xml` (rubrica locale, sostituita); `…/dir/{mac}/snom-menu.xml`, `…/dir/{mac}/snom-dir-{elenco}.xml?q=&page=`, `…/dir/{mac}/snom-search-{elenco}.xml` (minibrowser) |
| Grandstream | `…/dir/{mac}/phonebook.xml` |
| Fanvil | `…/dir/{mac}/fanvil.xml` (da inserire a mano nel telefono) |
| Poly | `…/{mac}-directory.xml` |
| tutti | `…/dir/{mac}/directory.json?list=interni\|rubrica\|personali\|tutte&q=&page=` |

Schema del JSON (pagine di 200 voci; `version` cresce solo con modifiche incompatibili;
nessuna email, nota o id):

```json
{
  "version": 1,
  "list": "tutte",
  "page": 0,
  "page_size": 200,
  "total": 1,
  "truncated": false,
  "entries": [
    {
      "list": "rubrica",
      "name": "Studio Bianchi",
      "first_name": "",
      "last_name": "Bianchi",
      "company": "Studio Bianchi",
      "numbers": [
        {"type": "ufficio", "dial": "027654321"},
        {"type": "cellulare", "dial": "3331234567"}
      ]
    }
  ]
}
```

`type` vale `interno`, `ufficio`, `cellulare`, `casa`, `fax` o `altro`; `dial` è il numero da
comporre (nazionale per il Paese del tenant, `00…` per gli altri, più il prefisso per l'esterno
del tenant sui numeri esterni). `total` conta le voci dopo il limite e la ricerca; `truncated`
dice se il limite ha tagliato qualcosa. Impostazioni, ricerca, limiti, chiavi per produttore,
contatti personali e template: `packaging/README.md`, «Rubrica sui telefoni».

## Requisiti

- Linux x86_64 con systemd oppure OpenRC (nessun supporto macOS né ARM64 per ora).
- Un MongoDB raggiungibile, con autenticazione e un utente dedicato: `docs/mongodb.md`.
- Per la build: Rust (edizione 2024) e Docker (la build del sito della UI e i test di
  installazione girano in container; il prodotto non usa container).

## Installazione

Dalla pagina della release si scarica `install.sh`, lo si **legge**, poi lo si esegue da root
con l'URI di MongoDB nell'ambiente (mai `curl … | bash`):

```bash
IFS= read -rs MONGODB_URI
export MONGODB_URI
./install.sh
unset MONGODB_URI
```

Requisiti di dettaglio, parametri, aggiornamento, primo avvio e verifica delle firme:
`packaging/README.md`.

## Sviluppo

```bash
# Sito della UI (WASM + CSS) in container: va rifatto dopo ogni modifica a crates/yggdrasil-ui,
# prima di cargo test/clippy (il server lo incorpora nel binario).
packaging/ui/build-site.sh

cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Demo locale in Docker con dati d'esempio (pannello su `http://localhost:8090`):

```bash
packaging/dev/run-demo.sh build
packaging/dev/run-demo.sh start
packaging/dev/run-demo.sh seed
packaging/dev/run-demo.sh tui    # TUI nel container
```

Credenziali della demo: tenant `demo`, utente `mrossi`; piattaforma `admin`; password
`password123` (solo sviluppo).

## Struttura

| Percorso | Contenuto |
|---|---|
| `crates/yggdrasil-server` | servizio `yggdrasil`: HTTP/TLS, pannello web, API, canale della TUI |
| `crates/yggdrasil-ui` | pannello web Leptos e componenti rust-ui |
| `crates/yggdrasil-tui` | TUI di amministrazione (ratatui) |
| `crates/yggdrasil-telephony` | dominio telefonico, generazione della configurazione, CDR |
| `crates/yggdrasil-asterisk-supervisor`, `crates/yggdrasil-ari` | ciclo di vita di Asterisk e client ARI |
| `crates/yggdrasil-auth`, `crates/yggdrasil-acl`, `crates/yggdrasil-db` | utenti, permessi, MongoDB e migrazioni |
| `crates/yggdrasil-updater`, `crates/yggdrasil-tools` | aggiornamento e firma degli artefatti |
| `asterisk-build/` | build riproducibile e firmata di Asterisk |
| `packaging/` | build di release, `install.sh`, test di installazione, demo |
| `docs/` | kickoff, roadmap, decisioni (ADR), spec e piani, stato del lavoro |

## Documentazione

- `docs/roadmap.md`: fasi e stato.
- `docs/progress/STATE.md`, `docs/progress/JOURNAL.md`: stato corrente e diario delle decisioni.
- `docs/progress/DECISIONS.md`: ADR.
- `packaging/README.md`: build, installazione, servizio, TUI, rilascio, sicurezza.

## Licenza

[MIT](LICENSE).

### Componenti di terze parti

Il binario `yggdrasil` include **Symphonia 0.6.1** (crate `symphonia`, `symphonia-core`,
`symphonia-bundle-mp3`, `symphonia-codec-pcm`, `symphonia-format-riff`, `symphonia-metadata`),
usato senza modifiche per decodificare WAV e MP3, distribuito con licenza
[Mozilla Public License 2.0](https://www.mozilla.org/MPL/2.0/). Come chiede la sezione 3.2(a)
della licenza, il codice sorgente di questi componenti si può ottenere da
<https://github.com/pdeljanov/Symphonia> e dai pacchetti pubblicati su
<https://crates.io/crates/symphonia/0.6.1>. Il resto di Yggdrasil resta sotto licenza MIT.

Suoni di sistema e musica d'attesa nel tarball di Asterisk: CC BY-SA 3.0, autori e file di
licenza in [`asterisk-build/README.md`](asterisk-build/README.md).
