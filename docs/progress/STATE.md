Aggiornato: 2026-12-20 (**Fase 5 completa: pezzo 6 — database negli script chiuso** sul branch
`feat/phase5-db`: gli script leggono e scrivono su PostgreSQL, MySQL/MariaDB, SQL Server e MongoDB con un
permesso `databases` legato a un segreto `database` del portafoglio; i driver girano nel server
(`tokio-postgres` 0.7.19, `mysql_async` 0.37.1, `tiberius` 0.13.0, `mongodb` 3.9.1 con
`fast-socks5` 0.10.0), il processo dello script resta senza rete; ogni connessione va solo a un
indirizzo controllato, TLS obbligatorio verso i pubblici, reti interne, loopback e link-local solo
con l'ammissione della piattaforma, MongoDB del centralino mai raggiungibile; `query` in sola
lettura con `ROLLBACK`, scritture nell'audit prima di eseguirle; protocollo di `muspell` alla
versione 2; pannello, TUI, v1; prova f5f. Tarball 102 522 998 B (budget 107 207 991). Suite `--all`
6233 passati, 2 saltati (prima dell'ondata di correzioni); f5f debian-12 569 OK, alpine-3.22 571 OK,
f5e+f5f 763 OK, 0 FALLITO. Giro completo e2e dopo le correzioni: debian-12 5862 OK, alpine-3.22
5864 OK, 0 FALLITO (f4j rifatta dopo la correzione del suo controllo).
**Prossima azione: pausa con l'utente** per un difetto estetico che ha segnalato, poi **Fase 6 (AI
Agents v1)**. Prima: pezzi 1-3 chiusi il 2026-12-17, 4a il 2026-12-18, 4b, 5 e 6 il 2026-12-19/20)

## Fase corrente
Fase 5 — Instradamento dinamico e Attuatori: **completa** (pausa con l'utente prima della Fase 6) (scomposizione in
`docs/superpowers/specs/2026-12-16-phase5-decomposition.md`, sei pezzi). Pezzo 1 (portafoglio
credenziali; spec `docs/superpowers/specs/2026-12-16-phase5-vault-design.md`, piano
`docs/superpowers/plans/2026-12-16-phase5-vault.md`) chiuso e in `develop` (JOURNAL del 2026-12-17). Pezzo 2
(motore dei passi e attuatori; spec `docs/superpowers/specs/2026-12-17-phase5-engine-actuators-design.md`,
piano `docs/superpowers/plans/2026-12-17-phase5-engine-actuators.md`) chiuso e in `develop` (JOURNAL
del 2026-12-17, «Fase 5, pezzo 2»). Pezzo 3 (instradamento dinamico; spec
`docs/superpowers/specs/2026-12-17-phase5-dynamic-routes-design.md`, piano
`docs/superpowers/plans/2026-12-17-phase5-dynamic-routes.md`) chiuso e in `develop` (JOURNAL del
2026-12-17, «Fase 5, pezzo 3»). Pezzo 4a (`muspell`, isolamento e JavaScript; spec
`docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md`, piano
`docs/superpowers/plans/2026-12-17-phase5-muspell-js.md`, ADR-0008) chiuso e in `develop` (JOURNAL
del 2026-12-18, «Fase 5, pezzo 4a»). Pezzo 4b (`ExecGrant`; spec
`docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md`, §16 e §31, piano
`docs/superpowers/plans/2026-12-18-phase5-exec-grant.md`, addendum «Pezzo 4b» dell'ADR-0008) chiuso
sul branch `feat/phase5-exec-grant` (JOURNAL del 2026-12-19, «Fase 5, pezzo 4b»). Pezzo 5 (Python;
spec `docs/superpowers/specs/2026-12-19-phase5-python-design.md`, piano
`docs/superpowers/plans/2026-12-19-phase5-python.md`, addendum «Pezzo 5» dell'ADR-0008) chiuso sul
branch `feat/phase5-python` (JOURNAL del 2026-12-19, «Fase 5, pezzo 5»). Pezzo 6 (database negli
script; spec `docs/superpowers/specs/2026-12-19-phase5-db-design.md`, piano
`docs/superpowers/plans/2026-12-19-phase5-db.md`, addendum «Pezzo 6» dell'ADR-0008) chiuso sul
branch `feat/phase5-db` (JOURNAL del 2026-12-20, «Fase 5, pezzo 6»). **Fase 5 completa**; pausa con
l'utente, poi Fase 6.

Fase 4 — API/WebSocket/Web CTI: **in corso** (scomposizione in
`docs/superpowers/specs/2026-12-08-phase4-decomposition.md`). Pezzo 7a (configurazione del
tenant nella v1: interni e postazioni, trunk, rotte in uscita e in entrata, classi di servizio,
orari, impostazioni del tenant con SMTP e modello dell'email; 66 rotte in sei moduli `api_v1/*`
uniti da `all_routes()`, con guardia `v1_permission`, OpenAPI, audit `config_audit` con
l'utente o `applicazione:<id>`; `PATCH` sui campi presenti validati prima della prima scrittura,
al più una rigenerazione per richiesta, sotto-risorse `PUT` per liste e oggetti annidati;
password SIP solo alla creazione e alla rigenerazione, legame utente-interno solo con la
sessione, impostazioni sotto `Cdr`; mappatura della v1 cambiata: `Malformed` 422 e
`Unavailable` 503 `unavailable`; feature `openapi` di `yggdrasil-telephony`; 71 rotte vecchie
tolte con i sei moduli, 14 file di test, 26 parti delle sezioni end-to-end e la demo convertiti;
pannello e TUI invariati; nessuna ADR né migrazione; spec
`docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`, piano
`docs/superpowers/plans/2026-12-10-phase4-tenant-config-a.md`) completato e in `develop` con
il merge `1397838` (dettaglio nel JOURNAL del 2026-12-12, «Fase 4, pezzo 7a»). Prova end-to-end f4g verde su debian-12 e alpine-3.22, giri
completi verdi senza la 16s (5318 verifiche su debian-12 e 5319 su alpine-3.22); suite della workspace 4349 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL, con
l'anteprima degli orari a 366 giorni sul thread del runtime da chiudere prima del primo
rilascio. Pezzo 7b (audio, IVR, ring group, paging, parcheggio, conferenze, caselle vocali,
registrazioni e code nella v1: 64 rotte in nove moduli `api_v1/*`, 60 rotte vecchie tolte, sei
rotte che il browser del pannello apre passate a `panel_files.rs` come rotte interne, file come
corpo grezzo, comandi 204, registrazioni a cursore, messaggi vocali indicati per `id` con il
secondo permesso `PersonalData` per l'audio, REST di configurazione del tenant chiusa; pannello
e TUI invariati; nessuna ADR né migrazione; spec
`docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`, piano
`docs/superpowers/plans/2026-12-12-phase4-tenant-config-b.md`) completato sul branch
`feat/phase4-tenant-config-b`, merge in `develop` a seguire (dettaglio nel JOURNAL del
2026-12-12, «Fase 4, pezzo 7b»). Prova end-to-end f4h (148 verifiche) verde su debian-12 e
alpine-3.22; giri completi verdi senza la 16s (5466 e 5467 verifiche); suite della workspace
4444 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL. La 16s va rifatta dopo il
riavvio sul kernel dei moduli installati (7.3.8). Pezzo 8 (migrazione della piattaforma e del
provisioning) diviso in due spec. **8a** (telefoni, catalogo, modelli dei tasti, impostazioni del
provisioning e token, directory, sconosciuti, file personalizzati, firmware del tenant,
provisioning di piattaforma, TFTP e libreria dei firmware: 40 rotte v1, 27 del tenant con
`Phones` e 13 della piattaforma con la sola sessione della piattaforma; 36 rotte vecchie tolte e
2 rotte interne del pannello per il caricamento dei firmware; `PATCH` al posto dei `PUT` che
sostituivano, MAC nel percorso, firmware come corpo grezzo con controllo preventivo, `rows` per
tasti e file, 507 `insufficient_storage`, 503 con `Retry-After`; REST del tenant chiusa; pannello
e TUI invariati; nessuna ADR né migrazione; spec
`docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md`, piano
`docs/superpowers/plans/2026-12-12-phase4-platform-a.md`) è completato sul branch
`feat/phase4-platform-a`, con revisione finale e ondata di correzione (`4316a72`); dettaglio nel
JOURNAL del 2026-12-13, «Fase 4, pezzo 8a». Prova end-to-end f4i (155 verifiche) verde su
debian-12 e alpine-3.22; giri completi verdi senza la 16s (5621 e 5622 verifiche); suite della
workspace 4534 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL, con l'approvazione dei
trunk per IP e la gestione dei tenant della piattaforma oggi senza REST (Ruling 3 della spec). La
16s non è provata sul codice di 7b e di 8a: da rifare dopo il riavvio sul kernel dei moduli
installati (7.3.8). **8b** (sicurezza, backup, SIP TLS e pagina `/api/v1/docs`: 26 rotte v1
della piattaforma con la sola sessione della piattaforma, ora nel «web della piattaforma» del
firewall, e 2 rotte pubbliche della documentazione con Scalar 1.88.0 self-hosted; 20 rotte
vecchie tolte e una rotta interna del pannello per il download dei backup; `PATCH` al posto dei
`PUT` che sostituivano, reti con CIDR `%2F`, cursore degli eventi sul `seq`, codici nuovi
`operation_failed` e `restart_required`; **router vecchio cancellato**, la REST di prima non
c'è più; pannello e TUI invariati salvo il link alla documentazione; nessuna ADR né migrazione;
spec `docs/superpowers/specs/2026-12-13-phase4-platform-b-design.md`, piano
`docs/superpowers/plans/2026-12-13-phase4-platform-b.md`) è completato sul branch
`feat/phase4-platform-b`, con revisione finale e ondata di correzioni (`d9e49cb`); dettaglio
nel JOURNAL del 2026-12-13, «Fase 4, pezzo 8b». Prova end-to-end f4j (168 verifiche) verde su
debian-12 e alpine-3.22; giri completi verdi senza la 16s (5789 e 5790 verifiche); suite
della workspace 4592 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL. La 16s non è provata
sul codice di 7b, 8a e 8b (kernel 7.3.5, moduli 7.3.8): da rifare dopo il riavvio. `shellcheck`
non è installato e MongoDB irraggiungibile durante il backup non è provato (JOURNAL).
**Pezzo 9** (webhook: ogni applicazione ha fino a 5 webhook, 50 per tenant, che ricevono gli
eventi del pezzo 3 con una `POST` firmata Standard Webhooks, segreto `whsec_…` mostrato una volta
e ruotabile con 24 ore di segreto precedente; 10 rotte v1 del tenant e 2 della piattaforma
(`/api/v1/platform/webhook-networks`, reti interne aperte per tenant), con OpenAPI e audit;
consegna almeno una volta e senza ordine, otto tentativi in circa 20 h 36 min, sospensione dopo 10
consegne fallite di fila, prova `webhook.ping`, registro di 7 giorni con nuovo tentativo a mano e
corpo nascosto senza `PersonalData`; solo HTTPS verso indirizzi pubblici, controllo a ogni
connessione contro SSRF, nessun redirect né proxy; migrazione 5 del tenant, `reqwest` e `hmac`
nelle dipendenze del server, pannello e TUI sugli stessi servizi, nessuna ADR nuova; spec
`docs/superpowers/specs/2026-12-13-phase4-webhooks-design.md`, piano
`docs/superpowers/plans/2026-12-13-phase4-webhooks.md`) è completato sul branch
`feat/phase4-webhooks`, con revisione finale e ondata di correzioni (`f045973`); dettaglio nel
JOURNAL del 2026-12-13, «Fase 4, pezzo 9». Prova end-to-end f4k (197 verifiche) verde su
debian-12 e alpine-3.22; giri completi verdi senza la 16s (5986 e 5987 verifiche); suite della
workspace 4751 test verdi. Backlog della Fase 11 nel JOURNAL, con la gestione dei webhook col
token dell'applicazione, le intestazioni personalizzate e il mTLS, il proxy in uscita e l'avviso
per email della sospensione. La 16s non è provata sul codice di 7b, 8a, 8b e 9 (kernel 7.3.5,
moduli 7.3.8): da rifare dopo il riavvio. `shellcheck` non è installato. **La prova visiva del
pannello dei webhook non è stata fatta** (manca il target `wasm32` e la demo non si tocca):
resta all'utente (scheda dell'applicazione, dialogo del segreto, pagina del webhook con lo
`Sheet` dei tentativi, reti nella pagina della sicurezza, in chiaro e in scuro). Sospensione e
ripresa all'avvio sono provate solo dai test Rust. Il pezzo 10 l'ha seguito (sotto).
**Pezzo 10** (token personali: ogni persona con il permesso `PersonalTokens` (modulo nuovo, seed 13,
solo `Scrittura` propria; mai il breakglass) crea token `yggp_<slug>_<id>_<segreto>` per sé, con
scadenza obbligatoria entro 366 giorni, per «tutti i miei permessi» o per un sottoinsieme, e con
`me_access` per i propri dati; il valore si vede una volta sola; livello effettivo = minimo fra le
voci del token e i livelli **correnti** dei ruoli dell'utente, `Users`, `Applications` e
`PersonalTokens` mai concessi e identità e token solo con la sessione (`session_required`); comandi
sulle chiamate e scritture della presenza solo sul **proprio interno** (403 `extension_required` senza
legame, 403 `extension_not_allowed` con un interno altrui; sui comandi a chiamate registrate di
altri 409 `not_a_party`, Ruling T4-a); disattivazione e perdita del permesso sospendono, la
reimpostazione della password revoca (un errore della revoca è 500 e si ripete), la cancellazione
cancella; 7 rotte v1 (4 `me`, 3 dell'amministratore con `Users`), ingresso `V1Caller::Personal` e
WebSocket con chiusura 4401, attore d'audit `personale:<utente>:<token>`, pannello («I miei
token», «Token personali») e TUI sugli stessi servizi; migrazione 6 dell'utente e collezione
`personal_tokens` nel backup; nessuna ADR; spec
`docs/superpowers/specs/2026-12-13-phase4-personal-tokens-design.md`, piano
`docs/superpowers/plans/2026-12-13-phase4-personal-tokens.md`) è completato sul branch
`feat/phase4-personal-tokens`, con revisione finale e ondata di correzioni (`de0e7d3`); dettaglio
nel JOURNAL del 2026-12-13, «Fase 4, pezzo 10». Prova end-to-end f4l (197 verifiche) verde su
debian-12 e alpine-3.22; giri completi verdi senza la 16s (6183 e 6184 verifiche); suite della
workspace 4862 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL, con la gestione degli utenti con un token,
la revoca del token corrente da sé, il rinnovo e l'avviso di scadenza. La 16s non è provata sul
codice di 7b, 8a, 8b, 9 e 10 (kernel 7.3.5, moduli 7.3.8): da rifare dopo il riavvio.
`shellcheck` non è installato e la seconda f4l di fila non è eseguibile (`e2e_on` è una mappa).
**La prova visiva del pannello dei token personali non è stata fatta** (manca il target `wasm32`
e la demo non si tocca): resta all'utente («I miei token» con il dialogo «Nuovo token», l'editor
dei permessi e il dialogo del valore, «Token personali» con lo `Sheet` del dettaglio, in chiaro e
in scuro). Il pezzo 11 l'ha seguito (sotto).
**Pezzo 11** (Web CTI dell'utente: pagina «Il mio telefono» (`/{tenant}/admin/me/phone`, in cima a
«Personale», atterraggio dopo il login per chi non ha la dashboard) per chi ha il modulo nuovo
`WebCti: Scrittura` (24 moduli, seed 14, a `tenant-admin`; nessun ruolo di sistema nuovo); tutto
solo sul proprio interno (legato all'utente, letto a ogni richiesta): stato dell'interno, presenza
e non disturbare, chiamate in corso con riaggancio, attesa, ripresa e trasferimento, chiamata con un
clic, contatti (rubrica con `Contacts ≥ Elenco` o con la directory dei telefoni accesa, personali),
storico personale dal momento del legame (`extensions.user_linked_at`), segreteria con ascolto,
numeri in chiaro sulle proprie chiamate; tempo reale con un WebSocket di avvisi senza dati
(`/{tenant}/cti/events`, al più 5 per utente, 4401/4403/1008/429) e l'audio da
`/{tenant}/cti/voicemail/{id}/audio`; 0 rotte v1 nuove, 2 rotte interne, 15 server function;
`WebCti: Scrittura` apre anche ai token personali comandi e presenza sul proprio interno
(`OwnExtensionRoute`, nota datata nella spec del pezzo 10, §32); correzione fuori piano: chi ha
trasferito una chiamata non ne è più parte e chi la riceve lo diventa (`transferred_out` e
`transferred_in` in `data.call`, solo passi `Success`; vale anche per `CallScope::Only` della v1);
nessuna ADR; spec `docs/superpowers/specs/2026-12-13-phase4-web-cti-design.md`, piano
`docs/superpowers/plans/2026-12-13-phase4-web-cti.md`) è completato sul branch
`feat/phase4-web-cti`, con revisione finale e fix wave (`c575b5f`); dettaglio nel JOURNAL del
2026-12-14, «Fase 4, pezzo 11». Prova end-to-end f4m (218 verifiche) verde su debian-12 e
alpine-3.22; giri completi verdi senza la 16s (6401 e 6402 verifiche); suite della workspace 4955
test verdi (1 saltato). Backlog nel JOURNAL (postazioni condivise, storico di chi ha trasferito,
interno entrato per trasferimento senza nome, record vecchi senza esito, «Trasferisci» disabilitato
senza test). La 16s non è provata sul codice di 7b, 8a, 8b, 9, 10 e 11 (kernel 7.3.5, moduli
7.3.8): da rifare dopo il riavvio. `shellcheck` non è installato; il giro doppio della f4m non è
eseguibile (`e2e_on` è una mappa) e la f4m va lanciata con la f4a (`f4a,f4m`). **La prova visiva
della pagina «Il mio telefono» non è stata fatta** (manca il target `wasm32` e la demo non si
tocca): resta all'utente (elenco nel JOURNAL: pagina con e senza interno, voce di menu, «Il mio
interno» e «Presenza», chiamate in corso e composizione, dialogo di trasferimento, le tre schede
con il menu ⋮ della segreteria, `Alert` di riconnessione, nessuna connessione aperta dopo l'uscita,
in chiaro e in scuro). Il pezzo 11 è in `develop`.

**Pezzo 12a (WebRTC lato centralino, branch `feat/phase4-webrtc-a`, chiuso):** spec
`docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md` (pezzo diviso in 12a e 12b), piano
`docs/superpowers/plans/2026-12-14-phase4-webrtc-a.md`. Interno con `webrtc` acceso (v1, pannello,
TUI): endpoint `{slug}-{n}.web` con ACL solo loopback, password di 32 caratteri solo in `pjsip.conf` e
MongoDB e mai fuori dal server (il proxy firma la sfida digest), squilla dove squilla il telefono,
`extension.state.devices` e `registered = phone || browser`; proxy SIP con presa in carico (4409),
chiusure 4401/4403/4410 e audit `webrtc.connect`/`webrtc.refused`; solo `REGISTER`, `INVITE`, `ACK`,
`BYE`, `CANCEL`. Nessuna ADR, nessuna migrazione, seed 14. Prova f4n verde (204 verifiche),
suite 5034 test. **Fino a 12b nessuna pagina usa il campo.** Backlog e avvertenze per 12b nel
JOURNAL del 2026-12-14, «Fase 4, pezzo 12a» (ritentativo del client dopo un `REGISTER` fallito, DTMF
RFC 2833 e timer spenti in JsSIP, `Contact` con l'utente `{slug}-{n}.web`, slug riservati). La 16s non
è provata sul codice di 12a (kernel 7.3.5, moduli 7.3.8); `shellcheck` non è installato; la f4n va
lanciata con la f4a (`f4a,f4n`) e non si rilancia di fila.

**Pezzo 12b (telefono nel browser, branch `feat/phase4-webrtc-b`, chiuso):** piano
`docs/superpowers/plans/2026-12-14-phase4-webrtc-b.md`. JsSIP **3.10.10** dal tag git (non da npm:
nessun tarball ha un bundle valido), vendorizzata con `packaging/dev/vendor-jssip.sh` e servita da
`/webphone/` con `nosniff` su ogni asset; strato `webphone.js` (config, DTMF RFC 2833, nuovi tentativi
del `REGISTER` per 30 s, mai una password nel browser); «Il mio telefono» con `Card` e barra del
telefono; il telefono vive in **una scheda** (Web Locks) e le altre sono in specchio
(`BroadcastChannel`); con squillo o chiamata i collegamenti si aprono in una nuova scheda e F5 chiede
conferma. Nessuna ADR, nessuna migrazione, seed 14. `webphone` è uno slug riservato. Verifica del
contratto JS con `node packaging/dev/webphone-check.mjs` (`OK 11/11`, solo sviluppo). Revisione finale
e correzioni (`0c2bee9`) fatte. La 16s non è provata (kernel 7.3.5-arch1-1, moduli 7.3.8-arch1-1);
`shellcheck` non è installato. Minor rimandati e limiti (M-4, N-1, N-2, scheda chiusa senza
`pagehide`, microfono guasto) nel JOURNAL del 2026-12-14, «Fase 4, pezzo 12b».

**Prossima azione dell'utente: la prova visiva** (§26 della spec, con le modifiche del piano; demo
locale `packaging/dev/run-demo.sh` su 127.0.0.1:8090 o `yggdrasil.local` in HTTPS, un interno con
«Telefono nel browser» acceso e un telefono o un secondo browser):
1. `Card` in chiaro e scuro (non disponibile, spento, collegamento, pronto); barra non sovrapposta alla
   navigazione, anche su mobile.
2. Attivazione con richiesta del microfono; permesso negato o assente → «Riprova»; `AudioContext` e
   suoneria muta fino al primo clic.
3. Chiamata in entrata: suoneria, titolo della scheda, «Rispondi» nella `Card` e sulla riga, «Rifiuta»,
   audio nei due versi con l'impronta in maiuscolo.
4. In chiamata: muto, tastiera DTMF verso `*97`, attesa e trasferimenti, «Riaggancia», una chiamata di
   oltre 30 minuti senza chiusura 1008.
5. Chiamate in uscita da composizione, rubrica, storico e segreteria; occupato e inesistente;
   «Chiama» durante una chiamata.
6. **Cambio di pagina durante una chiamata → nuova scheda con la barra in specchio e comandi che
   funzionano**; chiamata in arrivo su un'altra pagina; **F5 con conferma** (`beforeunload`).
7. Ricarica senza chiamata: il telefono si riaccende; prima registrazione subito dopo l'accensione del
   campo (nuovi tentativi).
8. **«Attiva» nella seconda scheda e «Usa questa finestra» senza rimpallo; chiusura della scheda che
   tiene il telefono → un'altra lo prende.**
9. Server fermato e ripartito; logout da un'altra scheda; 4409 anche durante lo squillo e `halt()` in
   squillo senza nuova connessione.
10. `Select` «Microfono» con due dispositivi, `Popover` «Tastiera».
11. Firefox con il permesso del microfono non ricordato (J5), Chrome o Edge, Safari se c'è; bfcache.
12. Scheda Rete: nessuna richiesta a host esterni, nessuna password nei frame `cti/sip` e in
    `localStorage`.

Pezzo 6 (presenza e non
disturbare: un solo non disturbare per interno, quello del centralino, con la chiave AstDB
`ygg/{slug}/dnd/{n}` che fa fede, la spia `Custom:ygg-dnd-{slug}-{n}` scritta nello stesso passo
del dialplan e la copia nella collezione `presence`; codici `*76`, `*78`, `*79` e `*76{n}`, tasto
«Non disturbare» come BLF su `*76{linea 1}`, non disturbare locale dei telefoni spento dove il
produttore lo documenta; uscita di «nessuna risposta» per la chiamata diretta, ring group,
follow-me di altri, segretarie e code che saltano l'interno, device delle code
`Custom:ygg-dndq-…`; postazioni che portano il non disturbare dell'occupante; stato manuale
informativo; permesso nuovo `Presence` con il seed 12, `Module::ALL` a 22; tre rotte
`/api/v1/presence…`; evento `presence.changed`, `extension.state` con `dnd` e `desk`; scheda del
pannello e TUI; passo `dnd` nello storico; `PresenceScope::Only` per i pezzi 10 e 11 solo nel
servizio; nessuna ADR né migrazione; spec
`docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`, piano
`docs/superpowers/plans/2026-12-10-phase4-presence-dnd.md`) completato sul branch
`feat/phase4-presence-dnd`, merge in `develop` a seguire (dettaglio nel JOURNAL del 2026-12-10,
«Fase 4, pezzo 6»). Prova end-to-end f4f verde su debian-12 e alpine-3.22, giri completi
verdi (5401 e 5402 verifiche); suite della workspace 4238 test verdi (1 saltato). Comportamenti di Asterisk 22.11 trovati: 489 su
`as-feature-event`, `NOT_INUSE` che batte `UNAVAILABLE` nell'unione di un hint (da cui il device
delle code), device `Custom:` mai scritto che vale `UNKNOWN`, stato `Custom:` che resta dopo il
riavvio. Controllo visivo della scheda del pannello rimasto all'utente. Prossima azione: pezzo 7
della scomposizione, migrazione della configurazione del tenant.
Pezzo 5 (comandi sulle chiamate,
ADR-0006: click-to-call, riaggancio, attesa e ripresa, trasferimento cieco e assistito con
completamento e annullamento dalla v1, sulle chiamate nel bridge del server del pezzo 4 con il
modello a due lati; permesso nuovo `CallControl` con il seed 11, `Module::ALL` a 21; nove rotte
`/api/v1/calls…`; context `sys_c2cring`, `sys_cmd_`, `sys_cmdtr_`, `sys_cmdas_`; marcatori
`YggStep` da ARI negli eventi `call.*` e nello storico (passi `click_to_call` e `transfer`);
audit senza numeri; `CallScope::Only` per i pezzi 10 e 11 solo nel servizio; nessuna migrazione,
collezione o vista nuova; spec `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`,
piano `docs/superpowers/plans/2026-12-10-phase4-call-commands.md`) completato sul branch
`feat/phase4-call-commands`, merge in `develop` a seguire (dettaglio nel JOURNAL del 2026-12-10,
«Fase 4, pezzo 5»). Prova end-to-end f4e verde su debian-12 e alpine-3.22, giri completi verdi (5221 e 5222 verifiche); suite della
workspace 4108 test verdi (1 saltato). Comportamenti di Asterisk 22.11 trovati: 400 con `originator` e `formats`
insieme, `Local` in `slin192` (−6 dB) senza `formats`, `!` nei pattern che vale qualunque
carattere, nessun tono verso un canale già risposto (lo suona il server). Differenze accettate:
16l caso 11 e registrazioni che seguono la gamba dopo un trasferimento. Prossima azione: pezzo 6
della scomposizione, presenza e non disturbare.
Pezzo 4 (chiamate degli interni
in Stasis, ADR-0005: ogni `Dial()` del dialplan di un tenant eseguito da un canale vero diventa
un `Gosub` della subroutine `tenant-{slug}-sys_dial`, che entra nell'applicazione Stasis
`yggdrasil-calls` del server; il server crea il bridge `ygg-call-{uniqueid}` e una gamba `Local`
verso `tenant-{slug}-sys_dleg`, che esegue lo stesso `Dial()`; ripiego sul `Dial()` classico con
l'applicazione non connessa, con la guardia di 3 s o con un rifiuto del server; riconciliazione
alla riconnessione; `CallRegistry` per i pezzi 5 e 11; code fuori; storico ed eventi `call.*`
uguali per le due strade; nessuna impostazione, migrazione, rotta o vista nuova; spec
`docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`, piano
`docs/superpowers/plans/2026-12-10-phase4-stasis-calls.md`) completato sul branch
`feat/phase4-stasis`, unito in `develop` il 2026-12-10 (dettaglio nel JOURNAL del 2026-12-10, «Fase
4, pezzo 4»). Prova end-to-end f4d (169 verifiche su ciascuno) verde su debian-12 e
alpine-3.22, con le 16x invariate nei giri completi (5055 e 5056 verifiche); suite
della workspace 3951 test verdi (1 saltato). Due comportamenti di Asterisk 22.11 corretti nel server (422 su
`addChannel` della gamba appena creata, chi trasferisce resta in Stasis senza `StasisEnd`); una
differenza accettata sulle registrazioni (tratto a richiesta aperto dopo il trasferimento cieco di
chi chiama verso una destinazione che registra, 16l caso 11).
Pezzo 3 (eventi in tempo reale:
`GET /api/v1/events` in WebSocket con credenziale Bearer, sessione con controllo dell'origine o
primo messaggio `auth`; catalogo di otto tipi, `call.*` con gli stessi campi e mascheramenti
dello storico ed `extension.state`, con i permessi dei moduli che già proteggono gli stessi dati;
istantanea, ripresa, heartbeat, limiti e chiusura immediata alla revoca;
`GET /api/v1/events/types`; nessun dato nel database e nessuna vista nuova; spec
`docs/superpowers/specs/2026-12-10-phase4-events-design.md`, piano
`docs/superpowers/plans/2026-12-10-phase4-events.md`) completato sul branch
`feat/phase4-events`, unito in `develop` il 2026-12-09 (dettaglio nel JOURNAL del 2026-12-09,
«Fase 4, pezzo 3»). Prova end-to-end f4c (117 verifiche) verde su
debian-12 e alpine-3.22, nei giri completi (4889 e 4890 verifiche); suite
della workspace 3842 test verdi (1 saltato). Due comportamenti di Asterisk 22.11 corretti nel server
(`PeerStatusChange`/`ContactStatusChange` invece di `EndpointStateChange`, `ChannelUnhold`
spurio dopo il REFER); l'attesa resta nel pezzo 3.
Pezzo 2 (applicazioni del tenant
con permessi propri e token mostrati una volta, nel DB solo lo SHA-256 del segreto; modulo
`Applications` con il seed 10, migrazione 4; ingresso Bearer della v1 con limite di frequenza per
token (429) e token sbagliati contati dalla regola `web_login` fino al blocco; rubrica, contatti e
scelte personali, storico e chiamate attive nella v1 con la REST vecchia tolta, salvo cinque
rotte interne del pannello; numeri esterni mascherati anche nelle chiamate attive; pannello e
TUI; spec `docs/superpowers/specs/2026-12-09-phase4-apps-tokens-design.md`, piano
`docs/superpowers/plans/2026-12-09-phase4-apps-tokens.md`) completato sul branch
`feat/phase4-apps-tokens`, unito in `develop` il 2026-12-09 (dettaglio nel JOURNAL del
2026-12-09, «Fase 4, pezzo 2»). Prova end-to-end f4b (187 verifiche) verde su debian-12 e alpine-3.22, da
sola e nei giri completi (4772 e 4773 verifiche); suite della workspace 3728 test verdi (1 saltato).
Pezzo 1 (utenti e ruoli del
tenant con le regole di concessione nei servizi, ultimo gestore, sessione limitata con il cambio
obbligatorio della password su ogni superficie, cookie `<slug>.<token>`, modulo `Users` con il
seed 9, migrazione 3; scheletro della v1 con errore unico, cursore, OpenAPI 3.1 e rotte di
utenti, ruoli, `me` e piattaforma; pannello, TUI e pagina «Tenant» della piattaforma; spec
`docs/superpowers/specs/2026-12-08-phase4-users-roles-design.md`, piano
`docs/superpowers/plans/2026-12-08-phase4-users-roles.md`) completato sul branch
`feat/phase4-users-roles`, unito in `develop` il 2026-12-09 (dettaglio nel JOURNAL del
2026-12-09, «Fase 4, pezzo 1»). Prova end-to-end f4a (135 verifiche) verde su debian-12 e
alpine-3.22, da sola e nei giri completi (4584 e 4585 verifiche); suite della workspace 3600
test verdi. Chiude l'eccezione «utenti oltre al primo in MongoDB» della Fase 3.

Fase 3 — Provisioning e rubriche: **chiusa** il 2026-12-08 con il pezzo 8 (criteri d'uscita,
eccezioni dichiarate e prove a mano su hardware in `docs/roadmap.md`, «Fase 3 chiusa»). Pezzo 8
(directory per i telefoni: interni, rubrica condivisa e contatti personali serviti dal
provisioning con lo stesso token e MAC della configurazione nei formati Yealink, Snom tbook e
minibrowser, Grandstream, Fanvil, Poly e JSON; personali solo con il consenso dell'utente, solo
in HTTPS, solo alla linea 1 e mai sulle postazioni; tasto «Rubrica» e variabili `directory`;
migrazione 20; spec `docs/superpowers/specs/2026-12-07-phase3-phone-directory-design.md`)
completato sul branch `feat/phase3-phone-directory`, merge non ancora eseguito (dettaglio nel
JOURNAL del 2026-12-08, «Fase 3, pezzo 8»). Giro completo della prova (sezione 16v) verde su
debian-12 con 4448 verifiche e su alpine-3.22 con 4450; suite della workspace 3477 test verdi.
Limiti: nessun telefono fisico, parti **[ASSUNZIONE]** dei formati da confermare su hardware;
chi ha token e MAC legge quello che legge il telefono. Ruling del piano: Task 1 come ricerca
sulla documentazione con esempi oracolo (1), Task 2 dopo i merge dei pezzi 4-7 (2), dominio e
formati in parallelo (3), un solo task server (4), nessuno snapshot esistente cambiato (5), suite
nuove (6), chiusura della fase nel Task 8 (7), nessuna ondata finale pianificata (8).
Storia della Fase 3, in pezzi (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`). Pezzo 1 (telefoni e provisioning
HTTPS: inventario per tenant, generatori Yealink e Snom, rotta pubblica `/_prov/` solo in HTTPS,
token con rotazione, telefoni sconosciuti, servizio `provisioning`, regola `prov_scan`, limite
di frequenza, controllo 14 di `check-security`; REST, web e TUI; spec
`docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`) completato e unito in
`develop` il 2026-12-05 (dettaglio nel JOURNAL del 2026-12-04, «Fase 3, pezzo 1»).
Pezzo 2 (catalogo dei modelli e tasti programmabili: 47 modelli di Yealink, Snom, Grandstream,
Fanvil, Poly e Gigaset, basi DECT, linee in più, tasti con modelli dei tasti per tenant, BLF
con hint e `subscribe_context`, fuso, lingua, ora e suoneria con override per telefono; REST,
web e TUI; spec `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`) completato
e unito in `develop` il 2026-12-05 (dettaglio nel JOURNAL del 2026-12-05, «Fase 3, pezzo 2»).
Pezzo 3 (file personalizzati per modello con template `minijinja` in un processo figlio
limitato, libreria dei firmware della piattaforma con predefinito per modello e scelta del
tenant, stato del firmware dallo User-Agent, controllo 15 di `check-security`; REST, web e TUI;
spec `docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md`) completato sul
branch `feat/phase3-templates-firmware`: sezione 16q verde su debian-12 (2935 verifiche dopo
l'ondata finale della revisione) e alpine-3.22 (2914 verifiche, prima dell'ondata); ora in `develop` (dettaglio nel JOURNAL
del 2026-12-05, «Fase 3, pezzo 3»). Limiti: nessun telefono fisico né firmware vero; le parti
**[ASSUNZIONE]** delle prove preliminari vanno confermate su hardware.
Pezzo 7 (contatti personali per ogni utente del pannello, anche senza moduli, con la pagina «I miei
contatti» e la REST `/{t}/me`; legame uno a uno utente-interno impostato dall'amministratore, web
e TUI; nome del chiamante dai contatti personali dell'utente dell'interno chiamato, poi dalla
rubrica condivisa, poi dal provider, con una sola `CURL()` per chiamata; pulizia dei dati degli
utenti rimossi; migrazione 19; spec `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md`)
completato sul branch `feat/phase3-personal-contacts` e unito in `develop` il 2026-12-08 (dettaglio nel
JOURNAL del 2026-12-08, «Fase 3, pezzo 7»). Giro completo della prova (sezione 16u) verde su
debian-12 con 4051 verifiche e su alpine-3.22 con 4053; suite della workspace 3393 test verdi.
Limiti: nome personale solo quando la destinazione della rotta è un interno; il nome segue la
chiamata; chi gestisce server, database e backup legge tutto; gestione utenti ancora in MongoDB.
Pezzo 6 (rubrica condivisa del tenant con CSV, REST, pannello e TUI, e nome del chiamante in entrata
dal listener su 127.0.0.1; spec `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`)
completato sul branch `feat/phase3-contacts` e unito in `develop` il 2026-12-08 (dettaglio nel JOURNAL del
2026-12-08, «Fase 3, pezzo 6»). Limiti: nessun telefono fisico; vCard, Google e Outlook nel backlog;
nome solo in entrata; verbosità di Asterisk da non alzare a 3 o più in produzione (mostra la chiave).
L'esportazione dalla TUI scrive in `/var/lib/yggdrasil/exports/<tenant>/` (Task 10 del piano).
Pezzo 5 (TFTP integrato in sola lettura e guida DHCP con le opzioni 66, 160 e 43; spec
`docs/superpowers/specs/2026-12-07-phase3-tftp-pnp-design.md`) completato sul branch
`feat/phase3-tftp-pnp`, ora in `develop` (dettaglio nel JOURNAL del 2026-12-07, «Fase 3,
pezzo 5»). Il Plug-and-Play SIP (multicast) è nel backlog della Fase 11: Asterisk lega
`0.0.0.0:5060` senza `SO_REUSEADDR` e non c'è modo di unirsi al gruppo senza una patch o senza
legare Asterisk a un indirizzo unicast per interfaccia (prove del Task 1, §2). Limiti: nessun
telefono fisico, valori DHCP con `assumption` da confermare su hardware, host con più indirizzi.

Pezzo 4 (SIP su TLS e SRTP: trasporto TLS su 5061 con un certificato della piattaforma, SDES,
cifratura `nessuna`, `preferita` o `obbligatoria` per interno, trasporto `tls` per telefono e
trunk, guardia `tenant-{slug}-sys_secure` che risponde 488, rinnovo come ricarica, spegnimento
con riavvio di Asterisk, controllo 16 di `check-security`; REST, web e TUI) completato sul
branch `feat/phase3-sip-tls`: sezione 16r verde su debian-12 (3241 verifiche, 306 della 16r);
alpine-3.22 verde nei giri completi di fine fase; ora in `develop`. Limiti: nessun telefono fisico;
SRTP provato come deciso dal Task 1 (python con `pylibsrtp`); le parti **[ASSUNZIONE]** del
Task 1 vanno confermate su hardware. Ruling del piano: la 16r gira dentro la `direct_tls` della
16o con interni e telefoni propri (Ruling 7), suite nuove per i blocchi nuovi (3), contratti
tutti nel Task 2 (1), nessuna ondata finale pianificata (8).

Fase 2 (chiusa):
Fase 2 — Applicazioni core, in sette pezzi nell'ordine del catalogo (spec del pezzo 1,
`docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`). Pezzo 1 (interni avanzati:
classi di servizio, più telefoni e cellulare, postazioni condivise; REST, web e TUI) completato
sul branch `feat/phase2-extensions` e chiuso con il merge fast-forward in `develop` il 2026-11-09
(HEAD `3163c8d`; dettaglio
nel JOURNAL del 2026-11-09). Pezzo 2 (instradamento: orari e fuso del tenant, regole delle
rotte in entrata e in uscita, gruppi di trunk con failover e costo, listini e limite di canali;
REST, web e TUI; spec `docs/superpowers/specs/2026-11-09-phase2-routing-design.md`) completato
sul branch `feat/phase2-routing` e chiuso con il merge fast-forward in `develop` il 2026-11-16
(HEAD `c1bba41`; dettaglio
nel JOURNAL del 2026-11-16).
Pezzo 3 (applicazioni di chiamata: audio, suoni di sistema, IVR, ring group, code complete con
operatori dinamici, follow-me, classe per le uscite esterne; REST, web e TUI; spec
`docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`) completato sul branch
`feat/phase2-call-apps` e chiuso con il merge fast-forward in `develop` il 2026-11-23 (dettaglio
nel JOURNAL del 2026-11-22 e del 2026-11-23; test di installazione verde dopo la fix-wave su
debian-12 e alpine-3.22).
Fuori fase, chiesto dall'utente dopo aver visto la demo il 2026-10-30: rifacimento della UI web
con i componenti e i blocchi del registro rust-ui (spec
`docs/superpowers/specs/2026-10-31-ui-rust-ui-design.md`), completato sul branch
`feature/ui-rust-ui` e chiuso con il merge fast-forward in `develop` il 2026-11-01 (HEAD
`702def0`, nessun push).
Fase 1 — MVP telefonico, in quattro pezzi (spec `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`):
pezzo 1 (chiamate end-to-end) chiuso: merge fast-forward di `feat/phase1-calls` in `develop`
eseguito il 2026-10-18 dopo conferma dell'utente (HEAD `8284150`, nessun push); pezzo 2 (pagine
UI di gestione, più i trunk `ip` approvati dalla piattaforma; spec
`docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`) completato sul branch
`feat/phase1-ui-pages` il 2026-10-24 e chiuso con il merge fast-forward in `develop` il
2026-10-29 (HEAD `4a53ea8`, nessun push); pezzo 3 (TUI; spec
`docs/superpowers/specs/2026-10-29-phase1-tui-design.md`) completato sul branch `feat/phase1-tui`
il 2026-10-29 e chiuso con il merge fast-forward in `develop` il 2026-10-30 (HEAD `aeac8db`,
nessun push); pezzo 4 (registro chiamate; spec `docs/superpowers/specs/2026-10-30-phase1-cdr-design.md`)
completato sul branch `feat/phase1-cdr` e chiuso con il merge fast-forward in `develop` il
2026-10-30 (HEAD `11c01ff`, nessun push). Con il pezzo 4 la Fase 1 è chiusa.
Fase 0 — Fondamenta: chiusa il 2026-10-16, merge fast-forward di `feat/phase0-ui` in `develop`
eseguito dopo conferma dell'utente (HEAD `06b0254`, nessun push).
Storico: Scaffolding iniziale completato (workspace Cargo, docs/progress,
CI scaffold, git con branch master/develop).

## Fatto
- Repo git inizializzato, branch `master` e `develop` creati.
- Workspace Cargo con tutti i crate previsti da §4.2 (kickoff prompt), tutti stub vuoti.
- `muspell/` come binario separato nel workspace, stub.
- `.github/workflows/release.yml` era uno scaffold non funzionante: sostituito dal pezzo 3 (vedi "CI e release"), mai eseguito su GitHub.
- `docs/progress/` creata (STATE, JOURNAL, DECISIONS, BLOCKERS, plans/, tasks/).

## ADR validate 2026-09-22 (con correzioni utente)
- Nessun supporto macOS, in nessuna forma (corregge §2 kickoff: solo Linux, tier-1 unico).
- Tag SEMVER senza prefisso `v` (corregge §8.1 kickoff).
- Repo pubblico. Licenza MIT (`LICENSE` aggiunto, copyright "Yggdrasil PBX contributors" —
  da correggere se l'utente vuole un nome/organizzazione diverso).
- ADR-0001/0002/0004 marcate DECISA in DECISIONS.md.

## Completato
- **yggdrasil-db**: Crate connection manager MongoDB multi-tenant (ADR-0003, pattern
  database-per-tenant, 8 plan tasks completati con subagent-driven-development).
  Fornisce: `MongoContext`, `TenantSlug`, tenant registry (`provision_tenant`,
  `get_tenant`, `list_active_tenants`), migration engine (`MigrationSet`,
  `apply_pending`, `rollback_to`), `DbError`. Testato: 31 test passati (unit + integrazione
  multi-tenant isolamento). Migrazioni namespacate per-owner (evita collisioni tra crate di
  dominio diversi), `provision_tenant` rifiuta la riattivazione di tenant `Suspended`
  (trovato dalla review finale whole-branch, corretto prima del merge). Pronto per riuso
  da parte di altri crate (yggdrasil-acl, yggdrasil-pbx, ecc.).

- **yggdrasil-acl**: RBAC esplicito (modulo+livello 4-tier: Nessuno < Elenco < Lettura < Scrittura).
  Crate di dominio indipendente (11 plan tasks completati con subagent-driven-development).
  Fornisce: `Module`, `Level`, `Role`, permission inventory engine (`import_permissions`),
  extractor Axum per autorizzazione decentralizzata, `BreakglassGrant` per override
  config-level, `resolve_effective_roles` per composizione ruoli multi-tenant.
  Testato: 47 test passati (11 unit + 6 assignment + 11 breakglass + 4 extractor +
  3 lock + 3 permission + 7 role + 2 seed). Dipende da yggdrasil-db per tenant isolation
  e registry. Review finale whole-branch: risoluzione grant sempre per massimo (mai per
  ordine array), audit breakglass con `activated_at` + limite 24h su `expires_at`
  verificato prima di ogni scrittura. Backlog non bloccante (wiring breakglass→risoluzione
  permessi, lettura audit log, macro `declare_permission!`, ecc.) in JOURNAL.md, da
  affrontare quando `yggdrasil-server` diventerà il primo consumer reale.

- **yggdrasil-updater**: Primitiva riusabile di download, verifica firma (ed25519 via
  `zipsign-api`) e installazione versionata (directory `versions/<component>/<version>/` +
  symlink `current`, rename atomico). Pensata per riuso dal provisioning iniziale di
  Asterisk e dal futuro self-update di `yggdrasil` stesso (ADR-0004). Fornisce:
  `install_from_url`, `current_version`, `InstalledVersion`, `VersionedInstall`,
  `UpdaterError`. Testato: 6 test passati (download, verifica firma ed25519, installazione,
  idempotenza, symlink resolution).

- **yggdrasil-ari**: Client REST minimo verso Asterisk ARI, limitato a `GET /ari/asterisk/info`
  per l'health check di `yggdrasil-asterisk-supervisor`. Un client ARI completo
  (WebSocket, eventi, channels, bridges) è fuori scope qui — arriverà come progetto a sé
  per Fase 5 (instradamento dinamico e attuatori). Fornisce: `AriClient`, `AsteriskInfo`,
  `BuildInfo`, `SystemInfo`, `AriError`. Testato: 5 test passati (2 unit error tests + 3 client
  integration tests: invalid credentials, malformed body, valid ping).

- **yggdrasil-asterisk-supervisor**: Orchestrazione del ciclo di vita di Asterisk come
  sottoprocesso: assicura l'installazione (via `yggdrasil-updater`), genera una configurazione
  Asterisk minima e fissa, avvia il processo e lo supervisiona con health check periodico
  via `yggdrasil-ari` e restart con backoff esponenziale. L'arresto usa arresto immediato
  via SIGKILL (nessun drenaggio delle chiamate attive); lo stop "gracefully" con drenaggio
  chiamate arriverà col self-update reale del binario Asterisk (ADR-0004). Fornisce:
  `ensure_installed`, `generate_minimal_config`, `run`, `SupervisorConfig`, `BackoffConfig`,
  `next_delay`, `SupervisorError`. Testato: 12 test passati (2 config + 5 asterisk_config +
  3 install + 2 lifecycle, dopo il fix finale su versionamento e permessi file). Nota
  operativa: dal 2026-10-04 i test in `tests/lifecycle.rs` non usano più variabili
  d'ambiente e non richiedono `--test-threads=1` (vedi "Robustezza dei test lifecycle").

- **yggdrasil-server** (layer di avvio HTTP/TLS): Layer di startup del binario `yggdrasil`:
  carica `config.toml`, valida cert/key TLS quando richiesti, avvia listener TCP giusti per
  la modalità configurata (`direct_http`, `direct_tls` con redirect HTTP→HTTPS, `behind_proxy`
  con trust di X-Forwarded-* headers). Accetta un `axum::Router` opaco dal caller e lo serve
  senza modifiche — nessuna rotta applicativa reale, nessuna estrazione tenant dal path, nessuna
  integrazione con ACL/db/asterisk-supervisor (tutti deferred pezzi di lavoro successivi).
  `main.rs` wiring: parsing `--config`, uso di `tokio::signal::ctrl_c()` per graceful shutdown,
  error handling con `eprintln!`/`std::process::exit(1)`. Fornisce: `Config`, `Mode`,
  `ServerConfigError`, `ClientAddr`, `ClientScheme`, `load_config`, `load_tls_config`, `run`,
  `redirect_router`, `trust_forwarded_headers`. Testato: 18 test passati (8 config + 3 tls +
  1 redirect + 2 proxy + 4 serve).
  Workspace totale: 119 test (101 precedenti crate + 18 yggdrasil-server).

- **yggdrasil-server — risoluzione tenant da path** (5 plan tasks completati): estende
  `yggdrasil-db` con `default_tenant` (query deterministica, primo tenant `Active` ordinato
  per `created_at` crescente), aggiunge la dipendenza `mongodb` e l'harness di test contro
  Mongo reale (`testcontainers-modules`) al crate `yggdrasil-server`, introduce
  `TenantResolutionError` (404 slug sconosciuto/non valido, 403 tenant non `Active`, 503
  nessun tenant di default disponibile, 500 errore db), `TenantContext`/`AppState`/
  `resolve_tenant` (middleware Axum: estrae `{tenant}` dal path se presente, altrimenti
  risolve il default tenant, inietta `TenantContext` come `Extension` sulla request), e
  `mount_with_tenant_prefix` (monta le stesse rotte sia sotto `/{tenant}` sia alla radice).
  `main.rs` ora si connette davvero a MongoDB (variabile d'ambiente `MONGODB_URI`, fallback
  `mongodb://localhost:27017/`, nessuna sezione `[mongo]` in `config.toml` — fuori scope
  estendere lo schema di configurazione in questo piano) e monta `resolve_tenant` +
  `mount_with_tenant_prefix` sopra `/healthz`. Nessuna cache in memoria per la risoluzione
  tenant (YAGNI, come da spec). Testato: 28 test nel crate (8 config + 3 tls + 1 redirect +
  2 proxy + 4 serve + 3 tenant unit + 7 tenant_resolution). Workspace totale: 132 test.

- **Aggancio lifecycle Asterisk al servizio `yggdrasil`** (4 plan tasks completati): il
  binario `yggdrasil` ora avvia e supervisiona Asterisk insieme al server HTTP invece di
  trattarli come due processi indipendenti. `yggdrasil-asterisk-supervisor` guadagna
  `load_config` (legge il documento `platform_config` da Mongo — collection `platform_config`,
  `_id: "asterisk"` — e lo converte in `SupervisorConfig`, con `SupervisorError` esteso per
  base64 non valida, lunghezza chiave errata, documento assente). `yggdrasil-server` guadagna
  `run_with_asterisk` (orchestrazione condivisa: un `CancellationToken` unico via
  `tokio::try_join!` tra il future del server HTTP e quello del supervisore Asterisk, cosicché
  il fallimento fatale di uno ferma anche l'altro, e uno shutdown esterno ferma entrambi
  puliti). `main.rs` collega tutto: connette a Mongo, chiama
  `yggdrasil_asterisk_supervisor::load_config(&mongo.control())` per ottenere la config
  Asterisk, poi `run_with_asterisk(...)` al posto del precedente `run(...)` — stesso stile di
  error handling (`eprintln!` + `std::process::exit(1)`, zero `unwrap`/`panic!`/`expect`).
  Testato: 16 test in yggdrasil-asterisk-supervisor (12 preesistenti + 4 platform_config),
  30 test in yggdrasil-server (28 preesistenti + 2 lifecycle). Workspace totale: 138 test.
  Nota non bloccante: il wizard di setup che scrive davvero il documento `platform_config` in
  produzione non esiste ancora — oggi l'unico modo di popolarlo è un inserimento manuale in
  Mongo.

- **Autenticazione utente + wiring RBAC + wizard primo avvio** (13 plan tasks completati):
  nuovo crate `yggdrasil-auth` (modelli `User` tenant-scoped e `PlatformAdmin` control-scoped,
  hashing password Argon2id, `Session`+CRUD con TTL fisso 24h, `is_platform_bootstrapped` a
  4 condizioni). `yggdrasil-server` guadagna `AppState.key`/`AppState.shutdown`, i middleware
  `authenticate_tenant_user` (popola `Extension<EffectiveRoles>` via
  `yggdrasil_acl::resolve_effective_roles`, mai toccato) e `authenticate_platform_admin` (flag
  sessione valida, nessun RBAC granulare per design), rotte login/logout tenant e piattaforma
  (cookie firmati `ygg_session`/`ygg_platform_session`, `HttpOnly`+`Secure`+`SameSite=Strict`
  +`Path=/`), e un wizard HTTP a 3 step con vere form HTML (`/setup/platform-admin`,
  `/setup/tenant`, `/setup/config`) protetto da una guardia di step fail-closed (rifiuta
  slug/tenant già esistenti in qualunque stato). `main.rs` guadagna il "setup mode": se
  `is_platform_bootstrapped` ritorna `Ok(false)`, monta SOLO il layer HTTP/TLS (mai il
  supervisore Asterisk) con redirect verso `/setup`; a wizard completato il processo termina
  chiedendo un riavvio. Variabile d'ambiente `YGGDRASIL_SESSION_KEY` OBBLIGATORIA (accanto a
  `MONGODB_URI`) — base64 di almeno 64 byte casuali, `openssl rand -base64 64` per generarla;
  il servizio si rifiuta di avviarsi se assente/non valida. Testato: 186 test nel workspace
  (138 precedenti + nuovi in `yggdrasil-auth` e `yggdrasil-server`), `cargo fmt`/`clippy -D
  warnings` puliti. Review finale whole-branch: 3 Critical + 7 Important trovati e risolti
  (cookie senza attributi di sicurezza, wizard senza guardia di step, wizard senza form HTML,
  tra gli altri) in un unico fix-wave; il fix-wave stesso ha introdotto una regressione
  bloccante (step 2 del wizard irrecuperabile su errore prevedibile dopo `provision_tenant`),
  corretta e riverificata in un giro dedicato.

- **Rotte di dominio Extensions/Trunks/Queues** (13 plan tasks + 1 fix round Task13 + 1 fix
  wave finale, completati con subagent-driven-development): nuovo crate `yggdrasil-telephony`
  (modelli `Extension`/`Trunk`/`Queue` tenant-scoped, CRUD, `config_gen::generate_config` che
  genera dinamicamente `pjsip.conf`/`extensions.conf`/`queues.conf` da dati Mongo con
  isolamento multi-tenant su un SINGOLO Asterisk condiviso: ogni sezione PJSIP/dialplan/coda
  è qualificata `{tenant_slug}-{identificatore}`, ogni context dialplan `tenant-{slug}`).
  `yggdrasil-asterisk-supervisor` perde la scrittura statica di `pjsip.conf` (ora esclusiva di
  `yggdrasil-telephony`) e guadagna un canale di reload volontario (`Arc<Notify>`) nel loop di
  supervisione, distinto dal crash/health-check-fallito (nessun backoff sul reload volontario,
  backoff pieno riservato ai crash reali). `yggdrasil-server` guadagna `AppState.asterisk_reload`/
  `AppState.asterisk_config_dir` e 15 rotte CRUD (5 per ciascuna delle 3 entità) protette dal
  RBAC esistente (`yggdrasil-acl`, mai modificato), ognuna delle quali rigenera la
  configurazione e notifica il reload solo dopo una scrittura riuscita. Review finale
  whole-branch: 2 Critical + 2 Important trovati e risolti in un unico fix-wave — mancava
  completamente la sezione `type = transport` in `pjsip.conf` (nessuna socket SIP, nessuna
  chiamata possibile nonostante i test asserissero solo stringhe), gli identificatori erano
  scritti grezzi nel file condiviso (injection di config da un utente con Scrittura su un solo
  tenant, e collisione deliberata di nome qualificato tra tenant tramite slug con trattino +
  id non validato); risolti con una sezione transport fissa e un validatore di charset
  (`[a-zA-Z0-9_]`, niente trattino — dimostrato iniettivo per la qualificazione
  `{slug}-{id}` indipendentemente da cosa contiene lo slug) applicato a tutti gli
  identificatori/valori scritti in configurazione, più `sip_username` ora qualificato per
  tenant e `sip_password` esposta una sola volta nella risposta di creazione (prima non era
  mai recuperabile da un operatore). Backlog non bloccante (identificatori duplicati,
  concorrenza non serializzata su `generate_config`, nessun rollback su Mongo-ok-ma-config-
  fallita, nessuna migrazione live delle chiamate in corso al reload, tra gli altri) in
  JOURNAL.md. Testato: 237 test nel workspace (234 precedenti + nuovi del fix-wave finale),
  `cargo fmt`/`clippy -D warnings` puliti.

- **Layer di logging strutturato in `yggdrasil-server`** (7 plan task + 1 fix mirato,
  completati con subagent-driven-development — sotto-pezzo 1 di 5 della pulizia backlog):
  dipendenze `tracing`/`tracing-subscriber` + sezione `[logging]` in `config.toml` (`path`
  obbligatorio, `level` opzionale default "info"). `ReopenableFileWriter`
  (`Arc<Mutex<File>>`, `open`/`reopen`/`Clone`/`impl MakeWriter`) riapribile su rotazione
  esterna via logrotate (modalità `create`). `LoggingHandle`/`build_bootstrap_layer`: reload
  atomico di writer+livello dietro un subscriber `tracing` già inizializzato, via
  `tracing_subscriber::reload::Handle::modify` su un layer `Filtered` (non `Handle::reload`,
  verificato a sorgente reale che non funziona su quel tipo). `spawn_sighup_reopen_task`:
  task che ad ogni SIGHUP chiama `reopen()`, indipendente dal `CancellationToken` di
  shutdown, non fatale su fallimento. `main.rs` guadagna un'inizializzazione a due fasi
  (bootstrap su stderr, poi swap sul file reale), apertura fail-closed, avvio del task
  SIGHUP. Fix mirato emerso dalla review del Task 5: il layer `fmt` scriveva codici ANSI
  anche su un file reale (non un terminale) — `.with_ansi(false)` aggiunto in entrambi i
  punti che costruiscono `fmt::layer()`. Migrati tutti i 55 `eprintln!`/`println!`
  preesistenti nel crate (12 in `main.rs` + 43 nel resto: login/trunks/queues/setup/auth/
  extensions/platform_auth/tenant) a `tracing`: **zero `eprintln!`/`println!` rimasti in
  `crates/yggdrasil-server/src`**. Tutte le review dedicate pulite, nessun fix loop
  necessario su nessun task (solo il fix ANSI, con la propria scoped re-review, anch'essa
  pulita). Testato: 14 test nuovi (4 parsing `[logging]` + 8 unit
  `ReopenableFileWriter`/`LoggingHandle`/SIGHUP + 2 end-to-end su binario `yggdrasil` reale:
  SIGHUP+reopen col file rinominato che resta congelato, fail-closed su directory di log non
  scrivibile). Workspace totale: 263 test, 0 falliti; `cargo fmt`/`clippy -D warnings`
  puliti.

- **Pulizia backlog sicurezza** (6 plan task + 1 fix, completati con subagent-driven-development
  — sotto-pezzo 2 di 5 della pulizia backlog): l'elevazione breakglass è ora realmente
  consultata da `Authorized` tramite il nuovo estrattore `Elevated` (fallback a non elevato
  se assente), `authenticate_tenant_user` la popola da `is_elevated`. `import_permissions`
  rifiuta un inventario binario vuoto (`AclError::EmptyPermissionInventory`) senza scritture
  né cancellazioni. `ari_password` è redatta dal `Debug` di `SupervisorConfig`/
  `RawSupervisorConfig`. `pjsip.conf` e `queues.conf` sono scritti a permessi `0600` tramite
  l'helper `write_secret_file`, che chiude la finestra in cui il file avrebbe avuto i permessi
  di default con segreti in chiaro (emersa dalla review del Task 5, risolta con fix dedicato e
  scoped re-review pulita). Nuova documentazione `docs/breakglass.md` (attivazione manuale,
  rischi, fuori scope). Workspace totale: 281 test, 0 falliti; `cargo fmt`/`clippy -D
  warnings` puliti. Backlog minor da review in JOURNAL.md.

- **Pulizia backlog stile-debito-tecnico** (7 task incluso la verifica finale, completati con
  subagent-driven-development — sotto-pezzo 3 di 5 della pulizia backlog): duplicazioni rimosse
  (`is_duplicate_key_error` ora una sola definizione in `yggdrasil-db`, usata da auth e
  telephony; `DUMMY_PASSWORD_HASH` pubblica in `yggdrasil-auth`, condivisa da login e
  platform_auth). Varianti di errore mai costruite rimosse (`AclError::Forbidden`/
  `RoleNotFound`, `AuthError::InvalidCredentials`, `SupervisorError::ProcessExitedUnexpectedly`)
  e `allow(dead_code)` stantio su `AriClient`. Versioni centralizzate in
  `[workspace.dependencies]` (`base64` allineata a 0.23.1, `serde_json`, `inventory`,
  `tempfile`); 8 dipendenze spurie rimosse da `yggdrasil-server`. Binari fake
  (`fake_asterisk`, `fake_asterisk_lifecycle_test`) dietro la feature non-default
  `test-fixtures`: `cargo build --release` non li produce più. Import di `tenant.rs` riordinati
  e alias `DbTenantStatus` rimosso. Testato: 279 test passati, 0 falliti (81 blocchi
  `test result: ok`, 2 test in meno rispetto ai 281 del pezzo precedente per le due varianti
  di messaggio rimosse insieme a `Forbidden`/`RoleNotFound`); `cargo fmt --check` e
  `cargo clippy -D warnings` puliti. Backlog minor in JOURNAL.md.

- **Pulizia backlog correttezza e robustezza** (8 voci chiuse + fmt fix, completato come
  sotto-pezzo 4 di 5 della pulizia backlog; branch `feat/correctness-robustness`, 10 commit
  sopra `4e69ce3` spec+piano, elenco in `git log --oneline 4e69ce3..HEAD`): C1 errore di
  ascolto `ctrl_c` ora loggato invece di ignorato (`316aa5d`); C2 il backoff del supervisor
  è interrotto dallo shutdown (`7c7fc3d`); C3 redirect HTTPS senza header `Host` risponde
  400 (`ee2fc42`); C4 il setup mode ammette come path esenti solo `/setup` e `/setup/*`
  (`7d2c6e5`); C5 la lunghezza minima della password conta caratteri, non byte (`31a9fcb`);
  C6 log su `TenantContext` assente prima del 500 (`4503b2b`); C7 risoluzione dei ruoli in
  una sola query `$in`, ordine preservato (`792cf91`); C8 download dell'updater con timeout
  300 s e cap cumulativo 512 MiB (`900056d`, test in `e7180fb`); style fix `cargo fmt` su
  `b142df0`. Correzioni rispetto alla spec: C7 mantiene il contratto di skip dei ruoli
  mancanti; C8 timeout di 300 s e non di 30 s come da spec.
  Testato: `cargo test --workspace -- --test-threads=1` 287 passati, 0 falliti;
  `cargo clippy --workspace --all-targets -- -D warnings` pulito; `cargo fmt --all --check`
  pulito; zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.

- **Pulizia backlog copertura test** (5 task, sotto-pezzo 5 di 5 della pulizia backlog; branch
  `feat/test-coverage`, elenco in `git log --oneline develop..HEAD`): sola copertura, nessuna
  modifica a codice sorgente. T1 anti-enumerazione platform con 401 (`9c8fc31`); T2 PUT e 404
  senza rigenerazione config per extensions e trunks (`f824106`); T3 asserzioni `ari_username`
  strette (`4c8613b`); T4 password multibyte positiva (`9c8fc31`); T5 lista ruoli vuota e slug
  duplicati in `resolve_effective_roles` (`e47fec1`); T6 header `Host` non UTF-8 (`9c8fc31`); T7
  shutdown verificato con probe HTTP e ARI prima di fermarsi (`8c84c63`). Guardie di
  comportamento già corretto (passano subito, dichiarate come da spec): T1, T4, T6.
  Deviazioni dalla spec: (1) T3, il brief parlava di riga `username = ...` in `ari.conf`, ma il
  codice scrive `[<username>]` come header di sezione: asserito `[svc-ari]`; (2) T2,
  `display_name` non compare nei file generati: usata sentinella nel file; (3) T7, probe ARI su
  `/ari/asterisk/info` invece di `/ari/asterisk/ping`, perché il fake serve solo `/info`
  (ruling del coordinatore, nessun fake modificato).
  Testato: suite completa 298 test passati, 0 falliti (prima 287); clippy e `cargo fmt` puliti.

- **Robustezza dei test `lifecycle`** (backlog residuo, tema 1 di 3; branch
  `feat/lifecycle-test-robustness`, elenco in `git log --oneline develop..HEAD`): solo test e
  fixture, nessuna modifica al comportamento di produzione. I due binari fake leggono porta e
  credenziali da `http.conf` e `ari.conf` nella directory passata con `-C`, non più da
  variabili d'ambiente di processo; spariti `set_var` e blocchi `unsafe`. `free_port()` non
  consegna due volte la stessa porta nello stesso binario di test. Tre attese a tempo fisso
  del supervisor sostituite da polling con scadenza di 5 s. Probe HTTP `/ping` con retry e
  timeout di 1 s; il messaggio ARI riporta l'ultimo esito. Updater: import ridondante
  rimosso, timeout del test body-stall a 1 s. Causa della race verificata su HEAD `c377688`
  prima del fix: supervisor 6 run paralleli falliti su 6 (`AddrInUse`), server 1 su 6.
  Testato: 10 run paralleli consecutivi verdi per ciascuno dei due `lifecycle`; suite completa
  298 test passati, 0 falliti; clippy e `cargo fmt` puliti.

- **Correttezza runtime** (backlog residuo, tema 2 di 3; branch `feat/runtime-correctness`,
  elenco in `git log --oneline cad2250..feat/runtime-correctness`): otto fix. Ogni fix ha un
  test che fallisce senza di esso, con due eccezioni dichiarate: il test SIGINT era già verde
  prima (guardia) e il ramo "registrazione dei segnali fallita" non è testabile.
  `AriClient::ping` ha un timeout di 2 s: un Asterisk che accetta la connessione
  e non risponde non blocca più health check, shutdown e reload. Un reload notificato durante
  il backoff del supervisor lo interrompe e fa ripartire il processo una sola volta.
  `create_extension` e `create_queue` rifiutano un numero già usato dall'altra entità
  (`AlreadyExists`, 409); `generate_config` scrive un solo `exten` se trova comunque un
  doppione e lo segnala con un `warn`. Il 401 dei middleware di autenticazione tenant e
  platform rimuove il cookie di sessione scaduto, sconosciuto o manomesso. `/healthz` è alla
  radice, fuori da `resolve_tenant`, e risponde anche in setup mode; `/{tenant}/healthz` non
  esiste più. `shutdown_signal()` registra SIGINT e SIGTERM all'avvio (fail-closed) e
  sostituisce i due blocchi `ctrl_c` di `main.rs`: `systemctl stop` produce ora uno shutdown
  ordinato. Lo shutdown interrompe anche l'installazione iniziale di Asterisk nel supervisor
  (download fino a 300 s), emerso dalla review finale. Rischio residuo dichiarato: due creazioni simultanee di interno e coda con lo
  stesso numero possono passare entrambe il controllo; interviene la guardia di
  `generate_config`.
  Testato: suite completa 313 test passati, 0 falliti (prima 298); clippy e `cargo fmt`
  puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.

- **File e persistenza** (backlog residuo, tema 3 di 3; branch `feat/files-persistence`): tre
  fix (elenco in `git log --oneline 0256201..feat/files-persistence`). `provision_tenant` è serializzata da un lock di processo: due provisioning concorrenti
  dello stesso tenant si comportano come due chiamate in sequenza (chiusi il TOCTOU
  sull'inserimento e le migrazioni applicate in parallelo). `install_from_url` rimuove i
  temporanei `.download-*.tmp` e `.extract-*.tmp` quando l'installazione non si completa:
  errore, timeout, limite superato, archivio non estraibile e cancellazione del future (lo
  shutdown che interrompe il download). `generate_config` sostituisce `pjsip.conf`,
  `extensions.conf` e `queues.conf` in modo atomico (temporaneo, `sync_all`, rename) ed è
  serializzata nel processo, lettura da MongoDB compresa. Rischi dichiarati: nessun rollback
  tra i tre file di configurazione; il lock di `provision_tenant` non copre due istanze
  `yggdrasil` sullo stesso MongoDB.
  Testato: suite completa 322 test passati, 0 falliti (prima 313); clippy e `cargo fmt`
  puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.

- **Build di Asterisk** (packaging, pezzo 1; branch `feat/asterisk-build`): pipeline in
  `asterisk-build/` che produce un tarball firmato di Asterisk 22.11.0 (x86_64). Nuovo binario
  `yggdrasil-sign` (`gen-key`, `sign`, `verify`, ed25519) in `yggdrasil-tools`. `build.sh`
  compila in un container Debian 12 con versione, SHA-256 del sorgente e digest delle immagini
  fissati in `versions.env`. Layout del tarball: `asterisk`, `lib/`, `modules/`, `data/`;
  rilocabile (rpath `$ORIGIN`, verificato con `ldd` file per file senza `LD_LIBRARY_PATH`);
  83013376 byte; `runtime-deps.txt` con 93 pacchetti. Provato solo su Debian 12: su altre
  distribuzioni con glibc ≥ 2.36 i soname delle librerie di sistema differiscono (su Arch
  mancano `libxml2.so.2`, `libcrypt.so.1`, `libedit.so.2`, `liburiparser.so.1`), oggi non
  supportate. `generate_minimal_config` ora scrive la sezione
  `[directories]` non template, imposta `astdatadir` nella versione installata e crea le
  directory di lavoro a 0700 anche se preesistenti. `smoke-test.sh` verifica firma,
  estrazione, configurazione generata dal codice reale e avvio in un container
  `debian:12-slim` pulito: ARI risponde 200 con le credenziali giuste e 401 con quelle
  sbagliate (avvio ARI in 1-2 s) e il client reale (`AriClient::ping`, tramite il nuovo bin
  `yggdrasil-ari-ping`) legge la versione dalla risposta. Correzioni dopo la review finale:
  il client ARI leggeva `build.version`, che un Asterisk reale non ha (la versione è
  `system.version`): ogni health check sarebbe fallito e il supervisor avrebbe riavviato
  Asterisk all'infinito; corretti client, i due fake Asterisk e i test. Aggiunto un test che
  installa con l'updater reale (`install_from_url`) un tarball firmato da `sign_tarball`.
  Script: `ldd` file per file, `dpkg -S` con più pacchetti, tarball con nome provvisorio fino
  alla firma, `chown` anche su errore, smoke test con container nominato, `--init`, timeout
  e pulizia su INT/TERM; 21 moduli richiesti (ARI, PJSIP, RTP), tutti presenti in 22.11.0.
  Testato: suite completa 341 test passati, 0 falliti (prima 322; 339 prima delle
  correzioni della review finale); clippy e `cargo fmt` puliti; nessun
  `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione. Backlog aperto (pezzo 2):
  (a) CHIUSA dal pezzo 2 (test di installazione, con il limite zero interni/code/trunk, vedi
  la voce "Installazione e servizio systemd"): smoke test con la configurazione completa
  generata da telephony. In produzione `pjsip.conf`, `extensions.conf` e `queues.conf` esistono sempre
  (`yggdrasil-server` chiama `generate_minimal_config` e poi `generate_config` di telephony
  nella stessa directory); lo smoke test non li include, quindi la combinazione reale
  (autoload + file generati da telephony) non è mai stata avviata. Nello smoke test 38
  moduli non si caricano per configurazione assente, tra cui `pbx_config` e `app_queue`;
  (b) `version`, `ari_username`, `ari_password` non validati in `generate_minimal_config`
  (separatori di percorso, a-capo); (c) `yggdrasil-asterisk-config` accetta opzioni
  sconosciute o duplicate; (d) `runtime-deps.txt` con 93 pacchetti perché `install_prereq`
  abilita molti moduli opzionali, si riduce con la whitelist dei moduli (punto aperto di
  ADR-0001); (e) tarball da circa 83 MB contro il timeout di download di 300 s dell'updater
  (`crates/yggdrasil-updater/src/install.rs`), e `data/` copiata per intero nel tarball;
  (f) `logger.conf` assente (solo log su console; `logger.conf` chiuso dalla Fase 1 pezzo 3, log in `/var/log/yggdrasil/asterisk.log`) e `astcachedir` non impostato;
  (g) `decode_public_key` non coperta da un test condiviso con `gen-key`.

- **Installazione e servizio systemd** (packaging, pezzo 2; branch `feat/install-systemd`;
  spec `docs/superpowers/specs/2026-10-05-install-systemd-design.md`, piano
  `docs/superpowers/plans/2026-10-05-install-systemd.md`): cinque task con
  subagent-driven-development. (1) `7a6ad97`, `e56ea8e`: sezione facoltativa `[asterisk]` di
  `config.toml` (`download_url`, `version`, `public_keys`, validata in `load_config`) e wizard
  (`wizard_router_with_release`): con la sezione il passo 3 scrive i valori reali in
  `platform_config` e chiede un semplice riavvio; la chiave pubblica è validata con la stessa
  funzione del supervisor (`validate_public_key`), non con un controllo duplicato. (2) `727c802`
  e (3) `a51ed17`: `packaging/yggdrasil.service` (hardening: `NoNewPrivileges`,
  `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`; `ReadWritePaths` su tre directory),
  `build-release.sh` (tarball firmato con `VERSION`, `runtime-deps.txt`, binario e unit,
  proprietario 0/0; 107 s la prima build, 31 s con cache calda) e `install.sh` (Debian 12
  x86_64, verifica della firma prima di ogni modifica salvo `curl` e `ca-certificates`,
  MongoDB 8.0 locale oppure `MONGODB_URI`/`--mongodb-uri`, utente `yggdrasil`, `env` e `config.toml` creati solo se assenti). (4)
  `f5b71bf`: `packaging/install-test.sh`, test in un container Debian 12 con systemd
  (`--privileged`, solo per quel container): 57 verifiche in 81 s prima della review finale,
  142 in 87 s dopo le correzioni, 192 in 94 s con il modello di permessi per il self-update
  (vedi sotto). Percorso provato: chiave sbagliata e tarball
  con un byte alterato rifiutati, installazione, avvio, wizard in tre POST, riavvio, download e avvio di
  Asterisk 22.11.0 come utente `yggdrasil`, ARI 200 con le credenziali di `platform_config`,
  `pbx_config`, `app_queue` e `res_pjsip` in esecuzione con i file generati da telephony,
  UDP 5060, seconda `install.sh` idempotente. Il test non ha trovato difetti nel codice Rust
  né nella unit (nessun allentamento dell'hardening); ha fatto correggere sette punti di
  `install.sh` emersi dalla review del Task 3 (permessi del keyring di MongoDB con umask 077,
  validazione dello SHA-256, `cp --`, timeout di `curl`, messaggio per `noexec`, file
  parziali, `--mongodb-uri` vuoto). Guida: `packaging/README.md`.
  Correzioni dopo la review finale whole-branch (cinque finding importanti, nessun critico):
  (I1) `/var/lib/yggdrasil` era dell'utente di servizio ed era in `ReadWritePaths`: il
  servizio poteva sostituire `versions`, `current` o `asterisk` con symlink e far scrivere
  root altrove alla successiva `install.sh`. Soluzione finale, dopo la decisione dell'utente
  del 2026-10-05 (il servizio deve poter scrivere `versions/` e ripuntare `current` per il
  self-update di ADR-0004): `/var/lib/yggdrasil` resta dell'utente di servizio
  (`yggdrasil:yggdrasil` 0750, tutto il contenuto suo) e in `ReadWritePaths`
  (`/var/lib/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil`), ma `install.sh` non
  scrive da root sotto `/var/lib/yggdrasil`: root crea la directory o ne corregge
  proprietario e modo (la voce sta in `/var/lib`, di root), e `versions/`, il binario,
  `current` e `asterisk/` sono creati come utente `yggdrasil` con `runuser` (binario sullo
  stdin); alla fine root controlla in sola lettura che `current/yggdrasil` sia un file
  eseguibile dentro `versions/`. Conseguenza accettata dall'utente: un servizio compromesso
  può sostituire il proprio binario, che gira come `yggdrasil`, mai come root. Scostamento
  dalla spec annotato nella spec. Il test lo prova: l'utente di servizio sostituisce con
  symlink `versions`, `versions/VERSIONE`, `asterisk`, `current`, root esegue `install.sh`
  e una directory di root bersaglio resta intatta. (I2) `curl` e `ca-certificates`
  installati con apt prima della verifica della firma: eccezione mantenuta, dichiarata nei
  documenti e nel messaggio `==>`, ed eseguita davvero dal test (tolti dall'immagine). (I3)
  `ca-certificates` sempre installato (serve all'updater a runtime) e download di Asterisk
  provato in HTTPS sotto la unit, con una CA locale nello store di sistema. (I4) wizard solo
  su `127.0.0.1:8080`: tunnel SSH e avviso su `bind_addr` nel messaggio finale e nel README.
  (I5) aggiornamento: se `config.toml` esisteva, il messaggio finale chiede `systemctl
  restart yggdrasil` (nessun riavvio automatico) e avvisa che `--asterisk-*` sono ignorati.
  In più: `MONGODB_URI` accettato dall'ambiente (l'argomento vince, vuoto rifiutato); test
  con tarball alterato di un byte, hardening verificato dentro il mount namespace del
  servizio, file di telephony e contesto `[tenant-acme]`, UDP 5060 attribuita ad `asterisk`,
  processo legato al binario scaricato, `system.version` di ARI, segreti mai negli argomenti
  dei comandi; mutazioni di controllo fanno fallire il test (fra queste: `install.sh` che
  opera da root sotto `/var/lib/yggdrasil` fa fallire la prova di sicurezza; `install.sh`
  che lascia ereditare i propri descrittori al comando dell'utente di servizio fa fallire
  la verifica dei descrittori). Il comando eseguito come `yggdrasil` non riceve descrittori
  di root: stdin dal binario in sola lettura, stdout e stderr su un file nella directory
  temporanea di root, ristampato filtrato; descrittori da 3 in su chiusi.
  Testato: suite completa 350 test passati, 0 falliti (prima 341: +6 nel server per la
  sezione `[asterisk]` e il wizard, +2 nel supervisor per `validate_public_key`, +1 per le
  chiavi sconosciute nella sezione `[asterisk]`); clippy e `cargo fmt --all --check` puliti;
  nessun `unwrap`/`expect`/`panic!` nuovo nei `src/`.
  Backlog aperto (pezzo 3 o successivi): (a) `logger.conf` e directory `keys` non generati:
  un ERROR di Asterisk a ogni avvio e log di Asterisk solo nel journal; (b) 36 moduli di
  Asterisk non caricati per configurazione assente (fra gli altri `res_parking`,
  `app_confbridge`, `res_pjsip_notify`; elenco nel report del Task 4); (c) gli errori di
  avvio di `yggdrasil` finiscono in `yggdrasil.log`, non nel journal; (d) con MongoDB non
  raggiungibile il servizio riprova all'infinito: il ciclo è di circa 32 s e il limite di
  default di systemd (5 avvii in 10 s), che vale per gli altri errori di avvio, non scatta:
  da decidere; (e) il test copre zero interni, zero code, zero trunk: `pjsip.conf` con entità
  reali non provato contro Asterisk reale, nessuna chiamata SIP end-to-end; (f) rustup-init
  non fissato per versione/hash nella build di release, pacchetti apt non fissati, build non
  identica bit a bit; (g) default di release vuoti in `install.sh` (URL, hash, chiavi): chiusa dal pezzo 3
  (`render-install.sh`); (h) chiave del repository MongoDB non verificata per fingerprint: chiusa dal pezzo 4
  (`install.sh` non installa più MongoDB); (i)
  `install.sh`: gruppo `yggdrasil` esistente senza utente non gestito (chiusa dal pezzo 4:
  errore dichiarato fra i requisiti), rimozione dei file
  parziali e timeout di `curl` non provati con guasti indotti; (j) nessuna disinstallazione;
  l'aggiornamento è provato solo rieseguendo `install.sh` con la stessa versione, non da una
  versione a un'altra; (k) rotazione dei log assente: `yggdrasil.log` cresce senza limite, il
  SIGHUP di riapertura esiste nel codice ma manca la configurazione di logrotate; (l) MongoDB
  locale senza autenticazione: chi ha accesso locale può riscrivere `download_url` e
  `public_keys` in `platform_config` (chiusa dal pezzo 4: MongoDB è esterno, la guida
  `docs/mongodb.md` prescrive autenticazione e un'istanza dedicata); (m) nuova release di Asterisk dopo il setup: solo
  modificando `platform_config` a mano; (n) self-update di ADR-0004 non ancora scritto (i
  permessi lo consentono); `install.sh` non corregge voci non di `yggdrasil` dentro
  `/var/lib/yggdrasil`, le nomina ed esce con 1; (o) HTTPS provato solo con una CA locale e un
  server su `localhost`; (p) URL pubblico di `install.sh` e raccomandazione "scarica, leggi,
  poi esegui": chiusa dal pezzo 3 (l'URL è quello della release, ancora da pubblicare).

- **CI e release** (packaging, pezzo 3; branch `feat/ci-release`; spec
  `docs/superpowers/specs/2026-10-05-ci-release-design.md`, piano
  `docs/superpowers/plans/2026-10-05-ci-release.md`): quattro task con subagent-driven-development.
  (1) `c183a03`: `yggdrasil-sign public-key FILE-PRIVATA` stampa la chiave pubblica derivata
  (funzione `public_key_base64` con 4 test). (2) `88ec713`, `53d695b`, `49c40fd`: script
  `check-release-tag.sh`, `check-release-key.sh`, `render-install.sh` (i sette `DEFAULT_*`),
  `assemble-release.sh`, `YGGDRASIL_RELEASE_VERSION` in `build-release.sh`, modalità
  `explicit`/`rendered` di `install-test.sh` (192 e 201 verifiche). (3) `914ae7a`:
  `.github/workflows/ci.yml` (gate: fmt, clippy, test) e `release.yml` (gate, build firmata
  nell'environment `release`, publish con attestazione e release). (4) ADR-0001 e ADR-0004
  corretti con note datate, `packaging/README.md` con la sezione "Rilascio", questo stato.
  La firma è zipsign, l'unica verificata dal codice; l'attestazione è informativa;
  `SHA256SUMS` è un controllo di trasporto. Una sola chiave di release: privata come secret
  `YGGDRASIL_SIGNING_KEY_B64` dell'environment `release`, pubblica in
  `packaging/release-signing.pub.b64` (non esiste: la crea l'utente). La review dei task ha
  fatto correggere: `check-release-tag.sh` usa riferimenti completi `refs/remotes/origin/...`
  (un tag chiamato `origin/master` aggirava il controllo del ramo); la sonda dei descrittori
  del test di installazione era non atomica e falliva 2 volte su 5 (ora una lettura confermata
  da una seconda, 10 su 10 verdi); la validazione dei valori dipendeva dalla lingua
  (`LC_ALL=C`); `assemble-release.sh` verifica le firme e `VERSION` della release assemblata.
  Testato: suite completa 354 test passati, 0 falliti (350 più 4 di `public-key`); clippy
  `-D warnings` e `cargo fmt --all --check` puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei
  `src/`; `actionlint` 1.7.12 senza segnalazioni; simulazione locale del job `build` con un tag
  canary fittizio. Merge in `develop` eseguito il 2026-10-06 (fast-forward, HEAD `0edd58d`,
  nessun push). Non provato: i workflow non sono mai
  stati eseguiti su GitHub (elenco in `packaging/README.md`, "Cosa non è stato provato").
  Backlog nuovo: workflow mai eseguiti; rotazione della chiave manuale per le installazioni
  esistenti; ARM64. Review finale del branch e fix-wave (W1-W4 sui workflow, D1-D13 sui
  documenti): la chiave privata è rimossa subito dopo la build di `yggdrasil`, prima del test
  di installazione (container privilegiato con rete); `install.sh` e `SHA256SUMS` sono nei
  soggetti dell'attestazione; nuovo job `preflight` (senza environment, in parallelo al gate)
  con elenco dei ref remoti a log, controllo del tag e del file pubblico prima
  dell'approvazione; `build` ripete il controllo del tag; la procedura di "Primo rilascio" in
  `packaging/README.md` porta `develop` in `master` prima del tag stabile (`master` è 239
  commit indietro), dichiara che una release pubblicata non si riesegue e aggiunge limiti non
  provati. Backlog nuovo dalla review finale: `--locked` mancante in `asterisk-build/build.sh`
  e `asterisk-build/smoke-test.sh`; `render-install.sh` accetta anche `http://`; il binario
  potrebbe non esporre la versione canary (da verificare); passo della toolchain duplicato
  fra i due workflow; `cancel-in-progress: true` anche sui push a `master` e `develop`;
  finestra teorica della sonda dei descrittori; prova negativa di `assemble-release.sh` solo
  su yggdrasil; `install-test.sh` in modalità `explicit` senza confronto di `VERSION`; minori
  del Task 1. Limite: `check-release-tag.sh` e i workflow sono letti dal
  commit taggato e non proteggono da chi può modificarli nel commit che tagga; la protezione
  della chiave è la configurazione dell'environment `release`.

- **Installazione portabile** (packaging, pezzo 4; branch `feat/portable-install`; spec
  `docs/superpowers/specs/2026-10-06-portable-install-design.md`, piano
  `docs/superpowers/plans/2026-10-06-portable-install.md`): sei task con
  subagent-driven-development, base `aa2359e`. Decisione dell'utente del 2026-10-06:
  `install.sh` non installa MongoDB e funziona su qualsiasi distribuzione. (1) `01f7be8`:
  `yggdrasil`, `yggdrasil-sign` e gli strumenti dello smoke test statici (musl), controllo
  `readelf` nella build. (2) `de234da`, `8f3b921`, `0222407`: tarball di Asterisk autonomo
  (glibc 2.36, loader, 93 pacchetti Debian in `LIBRARIES.txt`, plugin NSS di Mozilla, gconv con
  `GCONV_PATH`), wrapper `sh` con `--inhibit-cache`, `DF_1_NODEFLIB` su ogni ELF tranne il
  loader e le quattro librerie firmate di NSS, `check-closure.sh`; smoke test verde su Debian
  12, Alpine 3.22, AlmaLinux 8, Debian 13, Ubuntu 24.04 con 359 moduli identici; 133 MB.
  (3) `bbcd5d8`, `f8acd79`: `install.sh` senza gestori di pacchetti né MongoDB, requisiti
  controllati tutti insieme, URI obbligatorio, utente con `useradd` o `adduser` di BusyBox,
  servizio OpenRC con lanciatore che termina gli Asterisk orfani; test con MongoDB 8 in un
  container separato con autenticazione. (4) `3a03460`..`57a6378`: matrice di quattordici
  sistemi (`packaging/test/systems.txt`), 28 esecuzioni su 28 verdi (350/359 verifiche su
  systemd, 340/349 su OpenRC, 351/360 su Arch), `install-test-matrix.sh`. (5) `067151a`:
  release a sei file (`SHA256SUMS` con cinque voci), `release.yml` a sei job con
  `matrix-setup` e `install-test` per sistema senza secret. (6) guida `docs/mongodb.md`,
  README, ADR-0001 (correzione 2026-10-06), note di superamento nelle spec dei pezzi 1-3,
  questo stato. Testato: suite 354 test passati, 0 falliti; clippy e fmt puliti (nessun `src/`
  cambiato). Non provato: SELinux, macchine vere, OpenRC fuori da Alpine, TLS di Asterisk senza
  CA esplicita fuori dallo smoke, MongoDB con TLS o replica set, workflow su GitHub (elenchi in
  `packaging/README.md`, `asterisk-build/README.md`, `docs/mongodb.md`).

- **UI web di Fase 0** (branch `feat/phase0-ui`, base `c0158e0`; spec
  `docs/superpowers/specs/2026-10-16-phase0-ui-design.md`, piano
  `docs/superpowers/plans/2026-10-16-phase0-ui.md`): otto task con subagent-driven-development
  (dettaglio in JOURNAL, 2026-10-16). `yggdrasil-ui` in Leptos 0.8 con componenti rust-ui, tema
  invariato, Inter; sito costruito in container e incorporato nel binario musl; guscio, login
  e logout di tenant e piattaforma, dashboard (Asterisk e MongoDB), 403/404/503, wizard in
  Leptos; modulo ACL `Stato`, guardia con inventario e sonda delle server function, controllo
  d'origine sui POST. Test di installazione con la UI (sezione 16b) sulla matrice ridotta.
  Suite 478 test passati, 0 falliti; fmt e clippy puliti; matrice ridotta 4 esecuzioni su 4 verdi
  (debian-12 378/387, alpine-3.22 379/388; la prima debian-12 `explicit` fallita nella sonda
  della sezione 20 con l'host carico, ripetuta verde). Corretto nel Task 8 (`3c5bebf`): la
  dashboard servita dal binario si interrompeva in streaming (panic in `on_cleanup` sul runtime
  multi-thread). Scostamenti dalla spec nella sua ultima sezione. Dopo la review finale e la
  fix-wave finale (2026-10-16, 13 commit): suite 487 test passati, 0 falliti; fmt e clippy
  puliti; `build-site.sh` verde; test di installazione non rieseguito (script di installazione
  e test invariati).

- **Fase 1, pezzo 1: chiamate end-to-end** (branch `feat/phase1-calls`, base `60c866e`; piano
  `docs/superpowers/plans/2026-10-17-phase1-calls.md`): sette task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-17). Rotte in uscita e in entrata
  (modello, migrazioni, API REST, modulo RBAC `Routes`), trunk `ip` accanto a `registration`,
  CallerID in uscita; configurazione con identificazione `line,username,ip`, UDP e TCP,
  `alaw,ulaw`, `direct_media = no`; reload via ARI senza riavvio; chiamate attive da eventi ARI
  (`/{tenant}/calls/active`, `/platform/calls/active`, modulo `ActiveCalls`). Test di
  installazione con chiamate reali SIPp (sezione 16c, 86 verifiche): matrice ridotta 4 su 4
  verde. Scostamenti dalla spec nella sua ultima sezione.

- **Fase 1, pezzo 2: pagine di gestione e trunk IP dalla piattaforma** (branch
  `feat/phase1-ui-pages`, base `5977e7b`; piano
  `docs/superpowers/plans/2026-10-18-phase1-ui-pages.md`): otto task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-24). Strato di servizio condiviso
  fra REST e server function (risposte REST invariate salvo i campi d'approvazione `approval`/`rejection_reason` in
  lettura, il nome riservato `new` (ora anche per interni e code) e il 409 `Modified` su un PUT
  in corsa); pagine `/{tenant}/admin/{extensions,queues,trunks,
  outbound-routes,inbound-routes}` (elenco, `/new`, dettaglio), `/{tenant}/admin/calls`,
  dashboard con conteggi; `/platform/admin/trunks` (approva, rifiuta, revoca) e
  `/platform/admin/calls`. Trunk `ip` in attesa finché la piattaforma non li approva (non
  instradano). Review finale e fix-wave finale fatte (2026-10-24: collegamenti al dettaglio solo
  con `Lettura`, `new` riservato anche per interni e code, blocchi dell'eliminazione e
  messaggio `InUse` filtrati per permesso, password del trunk oscurata in `Debug`). Suite
  733 passati, 0 falliti; fmt e clippy puliti; test di installazione (16c con
  l'approvazione, 16d nuova) verde su debian-12 e alpine-3.22, explicit e rendered, sul codice
  di `182d5c9` (non rieseguito dopo la fix-wave). Merge fast-forward in `develop` eseguito il
  2026-10-29 (HEAD `4a53ea8`).

- **Fase 1, pezzo 3: TUI di amministrazione** (branch `feat/phase1-tui`, base `bc54901`; piano
  `docs/superpowers/plans/2026-10-29-phase1-tui.md`): sette task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-29). Arresto e avvio di Asterisk
  su comando dell'operatore (`StoppedByOperator`), log di Asterisk su file con rotazione a 10
  MiB; protocollo e canale locale su socket Unix (`/run/yggdrasil/tui.sock`, solo root e
  `yggdrasil`) che riusa le funzioni della web; client, gestione del servizio, sottocomando
  `yggdrasil tui` con `--raw` e `--logs`; interfaccia ratatui con tutte le sezioni della web,
  log in tempo reale, avvio e arresto. Packaging: `RuntimeDirectory=` e `checkpath`. Test di
  installazione con la sezione 16e (TUI) e controlli a servizio riavviato e fermo. Fix-wave della
  review finale applicata. Suite 912
  passati, 0 falliti; fmt, clippy e shellcheck puliti; test di installazione verde su debian-12 (617 / 626) e alpine-3.22 (618 / 627), explicit e rendered. Scostamenti dalla spec
  nella sua ultima sezione. Merge fast-forward in `develop` eseguito il 2026-10-30 (HEAD `aeac8db`).

- **Fase 1, pezzo 4: registro chiamate** (branch `feat/phase1-cdr`, base `19580ee`; piano
  `docs/superpowers/plans/2026-10-30-phase1-cdr.md`): dieci task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-30). Record per chiamata nel database
  del tenant (collezione `cdr`, TTL configurabile, default 3 mesi) dagli eventi ARI raggruppati per
  `linkedid` e dai marcatori `UserEvent` del dialplan, con il percorso dei passaggi; collettore puro
  e scrittore asincrono nel servizio; censura dei numeri esterni senza `PersonalData: Lettura` e
  del nome esterno per impostazione, applicata nello strato di servizio; pagine
  `/{tenant}/admin/cdr` e `/{tenant}/admin/settings`, sezioni "CDR" e "Impostazioni" della TUI.
  Test di installazione con la sezione 16f (coda, trasferimento cieco via `REFER`, chiamate
  annullate, web e TUI, censurati e completi): il primo confronto con Asterisk 22.11 reale ha
  corretto il CANCEL del chiamante (causa 127, ora "Non risposta"), la causa delle chiamate in
  entrata (exten `h` del dialplan) e il chiamato "s" delle chiamate senza numero. Suite 1027
  passati, 0 falliti; fmt, clippy e shellcheck puliti; matrice ridotta verde. Scostamenti dalla
  spec nella sua ultima sezione. Merge in `develop` non ancora eseguito.

- **Rifacimento della UI web con rust-ui** (branch `feature/ui-rust-ui`, base `b9ea5b9`,
  merge-base con `develop` `91f0e7f`; piano `docs/superpowers/plans/2026-10-31-ui-rust-ui.md`):
  undici task con subagent-driven-development (dettaglio in JOURNAL, 2026-11-01), dopo che
  l'utente ha bocciato la UI della demo. Componenti installati dal registro Leptos con
  `packaging/ui/rust-ui-add.sh` e lock con sha256 (modifiche locali dichiarate); shell dal blocco
  `sidenav07` (sidebar a tutta altezza riducibile alle icone, gruppi, menu utente, breadcrumb,
  Sheet su mobile), login/setup/errori dal blocco `login03`; tutte le liste con Data Grid, pagine
  di modifica dedicate con Salva e Annulla in alto, toast Sonner; registro chiamate con linea del
  tempo verticale e diagramma di Gantt (bozza approvata), vista del percorso predefinita del
  tenant e scelta personale dal menu utente; guardia sui controlli grezzi; demo con dati
  d'esempio e screenshot automatici. Tema invariato, TUI intoccata. Verifica visiva di tutte le
  pagine (chiaro/scuro, 1440/390) con correzioni; suite 1125 passati, 0 falliti, 7 ignorati;
  clippy pulito; test di installazione explicit verde su debian-12 (681) e alpine-3.22 (682).
  WASM da 3,48 a 4,34 MB, binario da 85,5 a 100,0 MB. Scostamenti dalla spec nella sua ultima
  sezione. Merge in `develop` non ancora eseguito.

## PROSSIMA AZIONE CONCRETA
Fase 4, pezzo 8a (piattaforma e provisioning nella v1, parte a): spec scritta il 2026-12-12 in
`docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md` (pezzo 8 diviso in 8a e 8b,
nota datata nella scomposizione). Prossima: **piano del pezzo 8a**
(`docs/superpowers/plans/2026-12-12-phase4-platform-a.md`), poi esecuzione sul branch
`feat/phase4-platform-a`, merge locale in `develop`, e spec e piano di 8b (sicurezza, backup,
SIP TLS, `/api/v1/docs` con Scalar, cancellazione del router vecchio; requisiti nel §28 della
spec di 8a). La 16s, che 8a converte, gira solo dopo un riavvio sul kernel dei moduli
installati (oggi 7.3.5 contro 7.3.8).

Prima del pezzo 8a: pezzo 7b (applicazioni di chiamata e code nella v1) unito in `develop` il
2026-12-12 (`6fb5e5c`).

Fase 4, pezzo 7a (configurazione del tenant nella v1): Task 1-10 completati sul branch
`feat/phase4-tenant-config-a` (prova f4g e giri completi verdi su debian-12 e alpine-3.22, suite
4349 test verdi (1 saltato)). Prossima: merge locale in `develop`, poi il **pezzo 7b** della Fase 4: spec e piano
per audio, IVR, ring group, parcheggio, paging, voicemail, conferenze, registrazioni e code nella
v1 (con `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings`, oggi riservati),
rotte vecchie tolte, test e sezioni end-to-end convertiti; scomposizione in
`docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (nota del 2026-12-12 nel pezzo 7).
Prima del primo rilascio: anteprima degli orari a 366 giorni fuori dal thread del runtime
(backlog del JOURNAL del 2026-12-12).

Prima del pezzo 7a: pezzo 6 (presenza e non disturbare) unito in `develop` il 2026-12-10.
Prima del pezzo 6: pezzo 5 (comandi sulle chiamate, ADR-0006) unito in `develop` il 2026-12-10.
Prima del pezzo 5: pezzo 4 (chiamate degli interni in Stasis, ADR-0005) unito in `develop` il
2026-12-10.

Prima del pezzo 4: pezzo 3 (eventi in tempo reale, WebSocket) unito in `develop` il 2026-12-09.

Prima del pezzo 3: pezzo 2 (applicazioni, token e prime risorse della v1) unito in `develop` il
2026-12-09.

Prima del pezzo 2: pezzo 1 (utenti e ruoli, scheletro della v1) unito in `develop` il
2026-12-09.

Prima del pezzo 1:
La Fase 3 (provisioning e rubriche) è chiusa: il pezzo 8 (directory per i telefoni; spec
`docs/superpowers/specs/2026-12-07-phase3-phone-directory-design.md`, piano
`docs/superpowers/plans/2026-12-07-phase3-phone-directory.md`) ha tutti i task completati sul
branch `feat/phase3-phone-directory`, con il giro completo verde su debian-12 (4448 verifiche) e
alpine-3.22 (4450), unito in `develop` il 2026-12-08 senza push. Prossima: la **Fase 4 — API/WebSocket/Web CTI** (roadmap, kickoff §15): brainstorming, scomposizione in
pezzi, spec e piano del primo pezzo. Le prove a mano su hardware della Fase 3 (lista in
`docs/roadmap.md`, «Fase 3 chiusa») vanno nel report del mattino. Processo di test:
`packaging/dev/test.sh` con filtro, nextest e pool MongoDB (piano
`docs/superpowers/plans/2026-12-08-dev-speed.md`).
