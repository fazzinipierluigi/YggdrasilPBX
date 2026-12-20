# Roadmap

Aggiornato: 2026-12-13

Fonte: `docs/kickoff.md` §15 (dodici fasi), con il catalogo funzionale in
`docs/feature-catalog.md` come dettaglio delle fasi 2-8. Stato reale verificato sul codice
il 2026-10-16.

## Regole decise dall'utente

- **2026-10-16**: si procede spediti con lo sviluppo, fase dopo fase, fino alla fine. Il
  backlog (minori di review, voci "a backlog" di STATE e JOURNAL) **non** si chiude fase per
  fase: si chiude tutto nella Fase 11 (Rifinitura), prima del primo rilascio. Il primo
  rilascio avviene solo dopo la Fase 11.
- Ogni fase (o pezzo di fase): brainstorming, spec, piano, esecuzione con sub-agent, review,
  merge fast-forward locale in `develop` dopo conferma dell'utente.

## Dove le decisioni successive correggono il kickoff

Le ADR in `docs/progress/DECISIONS.md` prevalgono su `docs/kickoff.md`:

- solo Linux x86_64 (systemd oppure OpenRC); nessun supporto macOS, nemmeno dev-only
  (ADR-0001, ADR-0002); ARM64 non supportato per ora;
- tag SEMVER senza prefisso `v` (ADR-0001);
- firma zipsign ed25519 obbligatoria su ogni artefatto (ADR-0001, correzione 2026-10-05);
- installazione con `install.sh` portabile; MongoDB a carico dell'utente
  (`docs/mongodb.md`; ADR-0001, correzione 2026-10-06);
- Docker usato solo come strumento di test (container MongoDB della suite, test di
  installazione su matrice di distribuzioni); il prodotto non usa container.

## Fase 4, pezzo 7a: configurazione del tenant nella v1 (branch `feat/phase4-tenant-config-a`, chiuso)

Interni e postazioni, trunk, rotte in uscita e in entrata, classi di servizio, orari e
impostazioni del tenant (SMTP e modello dell'email compresi) passano alla v1: 66 rotte JSON in
sei moduli `api_v1/*` uniti da `all_routes()`, ognuna con guardia, `PermissionDeclaration`,
OpenAPI e audit (`config_audit`, attore utente o `applicazione:<id>`). `PATCH` sui soli campi
presenti, validati tutti prima della prima scrittura, con al più una rigenerazione per
richiesta; sotto-risorse `PUT` per liste e oggetti annidati; elenchi con `limit` e cursore. La
password SIP esce solo alla creazione e alla rigenerazione, il legame utente-interno vuole la
sessione, le impostazioni stanno sotto `Cdr`. In tutta la v1 `Malformed` diventa 422 e
`Unavailable` 503 `unavailable`. Tolte le 71 rotte della REST di prima con i loro moduli;
convertiti 14 file di test, le sezioni end-to-end e la demo; pannello e TUI invariati. Nessuna
ADR nuova. Prova end-to-end f4g verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (5318 verifiche su debian-12 e 5319 su alpine-3.22); suite
della workspace 4349 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL del 2026-12-12, «Fase 4, pezzo 7a».
Il pezzo 7b l'ha chiuso (sotto).

## Fase 4, pezzo 11: Web CTI dell'utente (branch `feat/phase4-web-cti`, chiuso)

Pagina «Il mio telefono» (`/{tenant}/admin/me/phone`) per chi ha il permesso nuovo `WebCti`
(modulo RBAC, 24 in tutto, seed 14, a `tenant-admin`): stato del proprio interno, presenza e non
disturbare, chiamate in corso con riaggancio, attesa, ripresa e trasferimento, chiamata con un
clic, contatti, storico personale dal legame e segreteria con ascolto, tutto solo sul proprio
interno e in tempo reale (WebSocket di avvisi senza dati, al più 5 per utente). 0 rotte v1 nuove, 2
rotte interne del pannello, 15 server function; `WebCti: Scrittura` apre anche ai token personali
comandi e presenza sul proprio interno. Fuori piano: regola di parte dopo un trasferimento
(`transferred_out`/`transferred_in` in `data.call`). Nessuna ADR. Prova end-to-end f4m (218
verifiche) verde su debian-12 e alpine-3.22; giri completi verdi senza la 16s (6401 verifiche su
debian-12 e 6402 su alpine-3.22); suite della workspace 4955 test verdi (1 saltato). Prova visiva
non fatta (manca `wasm32`): resta all'utente. Backlog nel JOURNAL del 2026-12-14, «Fase 4, pezzo
11». Pezzo 12a (WebRTC lato centralino) chiuso sul branch `feat/phase4-webrtc-a`, prova f4n
verde (204 verifiche); Pezzo 12b (telefono nel browser: JsSIP 3.10.10 vendorizzata e servita da `/webphone/`, `Card` e barra del telefono in «Il mio telefono» e nel guscio, una scheda attiva per utente con le altre in specchio) chiuso sul branch `feat/phase4-webrtc-b`: f4n casi 15-17 verdi, giri completi verdi senza la 16s (6633 verifiche su debian-12 e 6634 su alpine-3.22), suite 5078 test verdi (1 saltato); **il pezzo 12 è chiuso**; prova visiva nel browser all'utente (JOURNAL del 2026-12-14, «Fase 4, pezzo 12b»).

## Fase 4, pezzo 10: token personali (branch `feat/phase4-personal-tokens`, chiuso)

Ogni persona con il permesso nuovo `PersonalTokens` crea token `yggp_…` per sé, con scadenza
obbligatoria entro 366 giorni, per «tutti i miei permessi» o per un sottoinsieme (sempre entro i
permessi **correnti** dei suoi ruoli, mai il breakglass, mai `Users`, `Applications` e
`PersonalTokens`), e con l'accesso ai propri dati a scelta; il valore si vede una volta sola. Il
token agisce come l'utente sulla v1 e sul WebSocket, e i comandi sulle chiamate e la presenza
valgono solo sul suo interno. Disattivare l'utente li sospende, reimpostare la password li revoca,
cancellarlo li cancella; l'amministratore li vede e li revoca con `Users`. 7 rotte v1 con OpenAPI e
audit, pannello («I miei token», «Token personali») e TUI sugli stessi servizi. Nuovi: il modulo
RBAC (23 in tutto, seed 13), la migrazione 6 dell'utente, la collezione `personal_tokens` nel
backup; nessuna ADR. Prova end-to-end f4l (197 verifiche) verde su debian-12 e alpine-3.22; giri
completi verdi senza la 16s (6183 verifiche su debian-12 e 6184 su alpine-3.22); suite della
workspace 4862 test verdi (1 saltato). Prova visiva del pannello non fatta (resta all'utente). Backlog della
Fase 11 nel JOURNAL del 2026-12-13, «Fase 4, pezzo 10». Prossimo: pezzo 11 (Web CTI dell'utente).

## Fase 4, pezzo 9: webhook (branch `feat/phase4-webhooks`, chiuso)

Ogni applicazione può avere fino a 5 webhook (50 per tenant) che ricevono gli eventi del pezzo 3
con una `POST` firmata (HMAC-SHA256, formato Standard Webhooks, segreto `whsec_…` mostrato una
volta e ruotabile con 24 ore di segreto precedente): 10 rotte v1 per il tenant e 2 per la
piattaforma con guardia, OpenAPI e audit, pannello (scheda dell'applicazione e pagina del
webhook) e TUI sugli stessi servizi. Consegna almeno una volta e senza ordine, otto tentativi in
circa 20 h 36 min, sospensione dopo 10 consegne fallite di fila, prova (`webhook.ping`), registro
di 7 giorni con nuovo tentativo a mano e corpo nascosto a chi non ha `PersonalData`. Solo HTTPS
verso indirizzi pubblici: le reti interne le apre la piattaforma per tenant
(`/api/v1/platform/webhook-networks`), controllo a ogni connessione contro SSRF e *DNS
rebinding*, nessun redirect, nessun proxy. Nuove la migrazione 5 del tenant, la dipendenza
`reqwest` fra quelle del server e `hmac`; nessuna ADR nuova. Prova end-to-end f4k (197
verifiche) verde su debian-12 e alpine-3.22; giri completi verdi senza la 16s (5986 verifiche su
debian-12 e 5987 su alpine-3.22); suite della workspace 4751 test verdi. Prova visiva del
pannello non fatta (resta all'utente). Backlog della Fase 11 nel JOURNAL del 2026-12-13,
«Fase 4, pezzo 9». Il pezzo 10 l'ha seguito (sopra).

## Fase 4, pezzo 8b: sicurezza, backup, SIP TLS e documentazione nella v1 (branch `feat/phase4-platform-b`, chiuso)

Reti fidate e bloccate, accesso ai servizi, blocchi, eventi del rilevamento, regole e controllo
della sicurezza, backup e ripristino e SIP TLS passano alla v1: 26 rotte JSON sotto
`/api/v1/platform` con la sola sessione della piattaforma (ora anche nel «web della piattaforma»
del firewall), con guardia, OpenAPI e audit; `PATCH` al posto dei `PUT` che sostituivano, reti
con il CIDR codificato `%2F` nel percorso, cursore degli eventi sul `seq`, download dei backup
in streaming, codici nuovi `operation_failed` e `restart_required`. La pagina interattiva
`/api/v1/docs` (2 rotte pubbliche) usa Scalar 1.88.0 (MIT) self-hosted: nessuna richiesta fuori
origine, prove senza cookie, link nella pagina delle applicazioni. Tolte le 20 rotte della REST
di prima (il download dei backup resta come rotta interna del pannello) e cancellato il router
vecchio: la REST non c'è più, 187 rotte tolte nella Fase 4. Sezioni end-to-end convertite,
pannello e TUI invariati, nessuna ADR nuova. Prova end-to-end f4j (168 verifiche) verde su
debian-12 e alpine-3.22; giri completi verdi senza la 16s (5789 verifiche su debian-12 e
5790 su alpine-3.22); suite della workspace 4592 test verdi (1 saltato). Backlog della Fase 11
nel JOURNAL del 2026-12-13, «Fase 4, pezzo 8b». Il pezzo 8 è chiuso. Il pezzo 9 l'ha seguito
(sopra).

## Fase 4, pezzo 8a: telefoni e provisioning nella v1 (branch `feat/phase4-platform-a`, chiuso)

Telefoni, catalogo e modelli dei tasti, impostazioni del provisioning e token, directory per i
telefoni, sconosciuti, file personalizzati, firmware del tenant, provisioning di piattaforma,
TFTP e libreria dei firmware passano alla v1: 40 rotte JSON (27 del tenant con `Phones`, 13
della piattaforma con la sola sessione della piattaforma), con guardia, OpenAPI e audit. `PATCH`
al posto dei `PUT` che sostituivano, MAC nel percorso, firmware come corpo grezzo con controllo
preventivo, `rows` negli errori di tasti e file, 507 `insufficient_storage`, 503 con
`Retry-After`. Tolte le 36 rotte della REST di prima; le due rotte che il browser della pagina
dei firmware apre restano come rotte interne in `panel_files.rs`. Con l'8a la REST del tenant è
chiusa. Sezioni end-to-end convertite, pannello e TUI invariati, nessuna ADR nuova. Prova
end-to-end f4i (155 verifiche) verde su debian-12 e alpine-3.22; giri completi verdi senza la
16s (5621 verifiche su debian-12 e 5622 su alpine-3.22); suite della workspace 4534 test verdi
(1 saltato). Backlog della Fase 11 nel JOURNAL del 2026-12-13, «Fase 4, pezzo 8a». Il pezzo 8b
l'ha seguito (sopra).

## Fase 4, pezzo 7b: applicazioni di chiamata e code nella v1 (branch `feat/phase4-tenant-config-b`, chiuso)

Audio, IVR, ring group, paging, parcheggio, conferenze, caselle e messaggi vocali, registrazioni
(con le loro impostazioni) e code passano alla v1: 64 rotte JSON in nove moduli `api_v1/*`,
con guardia, `PermissionDeclaration`, OpenAPI e audit. I file audio sono corpo grezzo
(niente multipart), i comandi su conferenze e operatori delle code rispondono 204, le
registrazioni si elencano a cursore, i messaggi vocali si indicano per `id` e il loro audio
vuole anche `PersonalData: Lettura`. Tolte le 60 rotte della REST di prima; sei rotte che il
browser del pannello apre restano come rotte interne in `panel_files.rs`. Con il 7b la REST di
configurazione del tenant è chiusa e il pezzo 7 è finito. Sezioni end-to-end e demo
convertite, pannello e TUI invariati, nessuna ADR nuova. Prova end-to-end f4h (148 verifiche) verde su debian-12 e
alpine-3.22; giri completi verdi senza la 16s (5466 verifiche su debian-12 e 5467 su
alpine-3.22); suite della workspace 4444 test verdi (1 saltato). Backlog della Fase 11 nel
JOURNAL del 2026-12-12, «Fase 4, pezzo 7b». Il pezzo 8a l'ha seguito (sopra).

## Fase 4, pezzo 6: presenza e non disturbare (branch `feat/phase4-presence-dnd`, chiuso)

Un solo non disturbare per interno, quello del centralino: la chiave AstDB `ygg/{slug}/dnd/{n}`
fa fede ed è scritta solo dal dialplan (codici `*76`, `*78`, `*79`, `*76{n}` e control context
`ygg-dnd` via ARI), insieme alla spia `Custom:ygg-dnd-{slug}-{n}` del tasto «Non disturbare» (BLF
su `*76{linea 1}`); MongoDB tiene la copia (`presence`) con un riallineamento a ogni connessione
ad ARI e ogni 300 s. Il provisioning spegne il non disturbare locale dove il produttore lo
documenta (Yealink fissi, Poly, Snom, Grandstream GRP2612-2616 e GXP21xx); GRP2602, GXP16xx e
Fanvil solo con il tasto, basi DECT Yealink e Gigaset solo con i codici. In non disturbare la
chiamata diretta va all'uscita di «nessuna risposta»; ring group, follow-me di altri, segretarie
e code (device `Custom:ygg-dndq-…`) saltano l'interno; paging, intercom e click-to-call no. Le
postazioni portano il non disturbare dell'occupante. Stato manuale informativo, permesso nuovo
`Presence` (seed 12, `Module::ALL` a 22), tre rotte `/api/v1/presence…`, evento
`presence.changed`, `extension.state` con `dnd` e `desk`, scheda del pannello, TUI, passo `dnd`
nello storico. Nessuna ADR nuova: Asterisk 22 risponde 489 a `as-feature-event`, la
sincronizzazione nativa va nel backlog. Prova su Asterisk reale `spike-presence-dnd` (V1-V9 e
fix round delle code, nessun ripiego); prova end-to-end f4f verde su debian-12 e alpine-3.22,
giri completi verdi (5401 e 5402 verifiche); suite della workspace 4238 test verdi (1 saltato). Backlog della Fase 11 nel JOURNAL del
2026-12-10, «Fase 4, pezzo 6». Prossimo: pezzo 7, migrazione della configurazione del tenant.

## Fase 4, pezzo 5: comandi sulle chiamate (branch `feat/phase4-call-commands`, chiuso)

ADR-0006: i comandi agiscono sui due lati del bridge del server del pezzo 4 (canale vero di chi
chiama o `;1` di una gamba `Local` del server) e spostano, chiudono o aggiungono solo canali del
server, mai quelli dei telefoni. Click-to-call con una gamba d'anello verso i telefoni
dell'interno (`sys_c2cring`) e una gamba verso il numero che esce come l'interno
(`sys_cmdas_{n}`); riaggancio anche in squillo; attesa e ripresa con un bridge `holding`
(`ygg-hold-…`) e la musica; trasferimento cieco (`sys_cmdtr_{n}`) e assistito con completamento e
annullamento, come gambe di consultazione (`ygg-cns-…`). Permesso nuovo `CallControl` (seed 11,
`Module::ALL` a 21), nove rotte `/api/v1/calls…` con OpenAPI e audit senza numeri; marcatori
`YggStep` come eventi utente ARI, letti da eventi `call.*` (nessun tipo nuovo) e storico (passi
`click_to_call` e `transfer`); riconciliazione che riprende chi è in attesa e annulla le
consultazioni interrotte; `CallScope::Only` pronto per i pezzi 10 e 11. Prova su Asterisk reale
`spike-call-commands` (V1-V9; ripiego applicato per V2: tono di chiamata suonato dal server);
prova end-to-end f4e verde su debian-12 e alpine-3.22, giri completi verdi (5221 e 5222 verifiche); suite della workspace 4108 test verdi (1 saltato).
Differenze accettate: 16l caso 11 e registrazioni che seguono la gamba dopo un trasferimento.
Backlog della Fase 11 nel JOURNAL del 2026-12-10, «Fase 4, pezzo 5». Prossimo: pezzo 6, presenza
e non disturbare.

## Fase 4, pezzo 4: chiamate degli interni in Stasis (branch `feat/phase4-stasis`, chiuso)

ADR-0005: ogni `Dial()` del dialplan di un tenant eseguito da un canale vero passa
dall'applicazione Stasis `yggdrasil-calls` del server. Il dialplan sostituisce ogni `Dial(D,T,O)`
con `Gosub(tenant-{slug}-sys_dial,s,1(D,T,O,${CONTEXT},${EXTEN}))`; la subroutine arma una guardia
di 3 s ed entra in Stasis; il server crea il bridge `mixing` `ygg-call-{uniqueid}` con chi chiama
e una gamba `Local/{uniqueid}@tenant-{slug}-sys_dleg/n`, il cui `;2` esegue lo stesso `Dial()`
con CallerID e variabili ereditate di chi chiama. Senza risposta l'esito torna nel dialplan
(`DIALSTATUS`, `YGG_DIALCAUSE`), che prosegue come dopo un `Dial()`; `Hangup(${YGG_DIALCAUSE})` al
posto di `Hangup()` dopo il `Gosub`. Ripiego sul `Dial()` classico con l'applicazione non
connessa, alla scadenza della guardia o con un rifiuto del server, mai un rifiuto della chiamata;
riconciliazione alla riconnessione; `CallRegistry` (bridge, chi chiama, gamba) per i pezzi 5 e
11. Fuori: code, voicemail, IVR, codici di servizio, servizi già in Stasis. Storico ed eventi
`call.*` uguali per le due strade (provati su nove coppie di sequenze ARI reali), con due
differenze di Asterisk accettate; nessuna impostazione, migrazione, rotta o vista nuova. Prova su
Asterisk reale `spike-stasis-calls` (V1-V10, nessun ripiego applicato); prova end-to-end f4d
verde su debian-12 e alpine-3.22 con le 16x invariate nei giri completi (5055 e 5056
verifiche); suite della workspace 3951 test verdi (1 saltato). Differenza accettata: il tratto a richiesta resta
aperto dopo il trasferimento cieco di chi chiama verso una destinazione che registra (16l caso
11), da riprendere nel pezzo 5. Backlog della Fase 11 nel JOURNAL del 2026-12-10, «Fase 4, pezzo
4». Prossimo: pezzo 5, comandi sulle chiamate.

## Fase 4, pezzo 3: eventi in tempo reale (branch `feat/phase4-events`, chiuso)

`GET /api/v1/events` in WebSocket con il modello di eventi unico per WebSocket e webhook (busta
`{id, type, at, tenant, data}`, catalogo `events::catalog::CATALOG` di otto tipi: `call.started`,
`ringing`, `answered`, `held`, `resumed`, `transferred`, `ended` con `ActiveCalls: Elenco` ed
`extension.state` con `Extensions: Elenco`; nessun modulo RBAC nuovo). I dati delle chiamate
nascono da un secondo `Collector` uguale a quello del registro chiamate (`peek` non distruttivo)
e dalla stessa `to_record` e `censor` dello storico: stessi campi e mascheramenti per
costruzione, due viste per evento. Lo stato degli interni viene dai canali dell'endpoint e
dalla registrazione (`EndpointStateChange`, `PeerStatusChange`, `ContactStatusChange` e una
rilettura di `GET /ari/endpoints/PJSIP` ogni 60 s), senza hint. Il registro chiamate riceve gli
eventi come prima, da una diramazione (`events::fan_out`). Credenziale in tre modi (Bearer,
sessione con controllo dell'origine, primo messaggio `auth` entro 10 s), sottoscrizione per tipo
con `*` e famiglie, istantanea, ripresa (1000 eventi, 120 s per tenant), heartbeat (30 e 75 s),
rilettura della credenziale ogni 30 s e subito su revoca, sospensione o modifica
dell'applicazione, limiti (10 connessioni per credenziale, 200 per tenant, 256 in attesa di
`auth`, coda di 4096, scrittura a tempo di 10 s), codici di chiusura 1001-4429;
`GET /api/v1/events/types`. Nessun dato nel database, nessuna vista nuova in pannello e TUI.
L'attesa resta nel pezzo 3: Asterisk 22.11 pubblica `ChannelHold`/`ChannelUnhold` anche per i
canali fuori da Stasis (provato dalla f4c). Prova end-to-end f4c verde su debian-12 e
alpine-3.22 nei giri completi (4889 e 4890 verifiche); suite della workspace
3842 test verdi (1 saltato). Backlog della Fase 11: un evento per le chiamate che escono dall'istantanea senza
`call.ended` (consultazione assorbita da un trasferimento assistito, `call.ended` non risolto
entro 2 s) e i minori della revisione (dettaglio nel JOURNAL del 2026-12-09, «Fase 4, pezzo
3»). Prossimo: pezzo 4, chiamate degli interni in Stasis (ADR nuova).

## Fase 4, pezzo 2: applicazioni, token e prime risorse della v1 (branch `feat/phase4-apps-tokens`, chiuso)

Applicazioni del tenant (nome, descrizione, permessi per modulo senza `Users` né
`Applications`, attiva o sospesa) con fino a 5 token attivi per applicazione, etichetta e
scadenza facoltativa, mostrati una volta sola e salvati come SHA-256 del segreto
(`yggt_<slug>_<id>_<segreto>`); nessuna scalata dei livelli (`services::applications`). Modulo
`Applications` (seed 10), migrazione 4 degli utenti. Ingresso Bearer della v1 accanto alla
sessione (`V1Caller`, `V1User`), con `GET /api/v1/credential`, codici `token_expired`,
`token_revoked`, `application_disabled` solo con il segreto giusto, 429 per token
(secchiello da 60, 10 al secondo) e token sbagliati contati dalla regola `web_login` con
sorgente `api`. Rubrica condivisa, contatti e scelte personali (solo sessione), storico chiamate
e chiamate attive migrati nella v1 con cursore; REST vecchia tolta salvo cinque rotte interne del
pannello (`PanelRoute`); numeri esterni mascherati anche nelle chiamate attive. Pannello
(`/{t}/admin/applications`) e TUI. Prova end-to-end f4b (187 verifiche) verde su debian-12 e
alpine-3.22, da sola e nei giri completi (4772 e 4773 verifiche); sezioni 16c, 16r, 16t, 16u,
16v e f4a convertite alla v1; suite della workspace 3728 test verdi (1 saltato). Prossimo: pezzo 3, eventi WebSocket.

## Fase 4, pezzo 1: utenti e ruoli, scheletro della v1 (branch `feat/phase4-users-roles`, merge in `develop`)

Utenti del tenant (creazione con password temporanea scelta o generata e cambio obbligatorio,
modifica, disattivazione, cancellazione con ruoli, sessioni, contatti personali e legame
all'interno) e ruoli personalizzati, con le regole di concessione nei servizi
(`services::users`, `services::roles`): nessuna scalata dei livelli, nessuna azione su chi ha
permessi più alti, niente su se stessi, ultimo gestore protetto, breakglass fuori dal conto.
Modulo nuovo `Users` (seed 9), migrazione 3 degli utenti, cookie `<slug>.<token>`, sessione
limitata uguale su REST, v1, pannello e TUI (`PASSWORD_CHANGE_ROUTES`). API v1: errore unico,
cursore, `Yggdrasil-Tenant`, OpenAPI 3.1 pubblica, rotte di utenti, ruoli, catalogo dei moduli,
`me` e piattaforma da una sola tabella `V1_ROUTES`. Pannello (`/{t}/admin/users`,
`/{t}/admin/roles`, `/{t}/password`, pagina «Tenant» della piattaforma) e TUI con le stesse
regole. Prova end-to-end f4a (135 verifiche) verde su debian-12 e alpine-3.22, da sola e nei
giri completi (4584 e 4585 verifiche); suite della workspace 3600 test verdi. Chiude
l'eccezione «utenti oltre al primo in MongoDB» della Fase 3. Il Bearer per le applicazioni e
le altre risorse della v1 arrivano nei pezzi successivi.

## Fase 3 chiusa (2026-12-08)

Con il pezzo 8 la Fase 3 (provisioning e rubriche, scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`) è chiusa: i pezzi 1-7 sono in
`develop`, il pezzo 8 sul branch `feat/phase3-phone-directory` in attesa del merge. Prova finale
sul codice del pezzo 8 (con i pezzi 1-7 uniti): giro completo dell'install-test verde su
debian-12 (4448 verifiche) e alpine-3.22 (4450 verifiche), sezioni 16a-16v tutte verdi; suite
della workspace 3477 test verdi.

Criteri d'uscita della scomposizione (spec del pezzo 8, §23):

| # | Criterio | Pezzi | Prova (sezioni verdi) | Stato |
|---|---|---|---|---|
| 1 | Registrare un telefono per MAC, assegnarlo a un interno; il telefono, puntato all'URL (DHCP 66 o a mano), scarica in HTTPS e si registra | 1, 2, 3, 5 (TFTP e guida DHCP) | 16o, 16p, 16q, 16s | soddisfatto con SIPp e `curl`; **manca la prova su un telefono fisico** (report del mattino) |
| 2 | Un file non si scarica senza il segreto del tenant; chi lo indovina è bloccato dal firewall | 1 (token, `prov_scan`, limitatore), 5 (TFTP solo fidato), 8 (directory con le stesse regole) | 16o, 16s, 16v casi 13, 14 e 23 | soddisfatto |
| 3 | Un interno può essere obbligato a SIP su TLS con SRTP | 4 | 16r, 16v caso 16 | soddisfatto con SIPp TLS e un telefono python con SRTP vero; telefono fisico nel report del mattino |
| 4 | Rubrica condivisa e contatti personali compaiono sul telefono e danno il nome del chiamante in entrata | 6 (nome dalla rubrica), 7 (nome dai personali, legame), 8 (directory) | 16t, 16u, 16v | soddisfatto sul file servito e sull'INVITE ricevuto; **sul display di un telefono fisico** solo nel report del mattino; **personali non sulle postazioni** condivise (Ruling 7 della spec del pezzo 8) |
| 5 | Tutto da REST, pannello e TUI, prova su debian-12 e alpine-3.22 | ogni pezzo | 16o-16v su entrambi i sistemi | soddisfatto con due eccezioni dichiarate: i **contatti personali** e le loro scelte solo da web e REST, non dalla TUI (Ruling 22 del pezzo 7); **gli utenti del tenant oltre al primo** si creano ancora in MongoDB (Ruling 23 del pezzo 7): su un'installazione pulita l'amministratore può legare se stesso a un interno e provare i personali senza `mongosh` |

Eccezioni e limiti dichiarati della fase:
- **contatti personali non nella TUI** (la TUI è la console dell'amministratore, che non legge i
  contatti altrui);
- **utenti oltre al primo in MongoDB**: la gestione degli utenti del tenant non esiste ancora
  (**chiusa** il 2026-12-09 dal pezzo 1 della Fase 4: utenti e ruoli da pannello, TUI, API v1 e
  piattaforma, prova end-to-end f4a);
- **contatti personali non sulle postazioni**: il telefono tiene la rubrica fino al caricamento
  successivo e l'occupante seguente vedrebbe i contatti del precedente (backlog: elenco
  personale solo con la ricerca remota, senza copia locale);
- **Plug-and-Play SIP multicast nella Fase 11**, per decisione dell'utente (spec del pezzo 5,
  §1): Asterisk lega `0.0.0.0:5060` senza `SO_REUSEADDR` e nessun altro processo entra nel
  gruppo `224.0.1.75`;
- **nessun telefono fisico**: ogni prova legge i file come il telefono, registra telefoni SIPp o
  python e confronta i formati con gli esempi delle prove preliminari; le parti
  **[ASSUNZIONE]** delle prove preliminari dei pezzi 2-5 e 8 restano da confermare su hardware.

Prove a mano su hardware per il report del mattino (Yealink, Snom, Grandstream, Fanvil, Poly,
Gigaset):
1. provisioning: telefono nuovo puntato all'URL con il DHCP (opzione 66, 160 o 43) e a mano,
   scaricamento in HTTPS con la CA della piattaforma, registrazione senza altri interventi, anche
   via TFTP dalla rete fidata con la 69 reindirizzata alla 6969;
2. catalogo e tasti: linee in più, tasti linea, BLF (stato acceso e spento), parcheggio,
   chiamata rapida e codici di servizio; basi DECT (Yealink W60B, W70B, W80B, Gigaset N610,
   N670, N870) con una linea per portatile; fuso, lingua, formato dell'ora e suoneria; chiavi
   Fanvil, parametri Gigaset, file comune del W80B e indici delle lingue Poly;
3. file personalizzati e firmware: «Aggiunte» ripetute, master Poly comune, blocco Gigaset,
   riscaricamento Yealink; aggiornamento con un firmware vero dalla libreria;
4. SIP cifrato: registrazione in TLS sulla 5061 con SRTP, chiamata con media cifrato, rifiuto
   488 di un canale in chiaro verso un interno «obbligatoria», rinnovo del certificato;
5. nome del chiamante: nome dalla rubrica condivisa e dai contatti personali sul display in
   entrata, opzioni «sempre», «se manca», «mai»;
6. rubrica sui telefoni, per produttore: Yealink (tre rubriche remote con i nomi, `label` dei
   numeri, `flash_time`, tasto `linekey` di tipo 22 con `xml_phonebook`, basi W-series); Snom
   (tbook caricato con `setting-files` che sostituisce la rubrica locale, `dkey_directory` e
   `fkey` verso il menu, minibrowser con le pagine e la maschera di ricerca con `InputToken`);
   Grandstream (`P330`-`P332`, `P8462` e `P333` sui GRP, gruppi e tipi dei numeri); Fanvil (URL
   inserito a mano in «Remote Phonebook», radice `FanvilIPPhoneDirectory`); Poly (`fn`, `ln`,
   `ct`, `dir.local.readonly`, tetto di 500 voci, riscaricamento alla risincronizzazione);
   numeri composti dalla rubrica con e senza prefisso per l'esterno; nessun telefono documenta
   `If-None-Match`, da osservare.

## Fase 3, pezzo 8: directory per i telefoni (branch `feat/phase3-phone-directory`, merge non ancora eseguito)

Spec `docs/superpowers/specs/2026-12-07-phase3-phone-directory-design.md`, piano
`docs/superpowers/plans/2026-12-07-phase3-phone-directory.md`, prove preliminari sulla
documentazione dei produttori `docs/progress/tasks/2026-12-07-prova-directory.md` (con gli esempi
in `crates/yggdrasil-telephony/tests/fixtures/directory/`). Rubrica servita ai telefoni dal
server di provisioning con lo stesso token e lo stesso MAC della configurazione, nei formati
Yealink (un URL per elenco), Snom (tbook e minibrowser con ricerca e pagine), Grandstream,
Fanvil (URL da inserire a mano: nessuna chiave nel file), Poly e JSON generico; tre elenchi
(interni, rubrica condivisa, contatti personali dell'utente legato alla linea 1, solo con il suo
consenso, solo in HTTPS, mai sulle postazioni); numero da comporre con il prefisso per
l'esterno, limite di voci con il taglio segnalato, `ETag` e 304, 8 costruzioni contemporanee e
120 richieste al minuto per telefono; URL nei file generati, tasto «Rubrica» e variabili
`directory` nei template; ultimo scaricamento registrato sul telefono e, per i personali, visibile
solo all'utente; impostazioni «Rubrica sui telefoni» da REST, pannello e TUI; migrazione del
tenant 20; seed delle ACL (8) e `check-security` (17) invariati. Prova 16v verde il 2026-12-08:
giro completo su debian-12 con 4448 verifiche e su alpine-3.22 con 4450 verifiche (397 della 16v
su entrambi); suite della workspace 3477 test verdi. Difetti trovati e corretti: il profilo
d'esempio della validazione dei template non aveva gli URL della directory (422 «variabile non
definita» per `{{ directory.json_url }}` nelle «Aggiunte»); i Badge Success, Warning e Info
senza colori in tutti i temi; due attese dello script 16v; il conteggio delle operazioni nel
test del protocollo della TUI (203). Limiti: nessun telefono fisico, le parti **[ASSUNZIONE]**
dei formati vanno confermate su hardware; chi ha token e MAC di un telefono legge quello che
legge il telefono (mTLS per telefono nel backlog della Fase 11).

## Fase 3, pezzo 7: contatti personali e legame utente-interno (branch `feat/phase3-personal-contacts`, merge in `develop` il 2026-12-08)

Spec `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md`, piano
`docs/superpowers/plans/2026-12-07-phase3-personal-contacts.md`. Legame facoltativo uno a uno
fra un utente del pannello e un interno, impostato dall'amministratore (`Extensions:
Scrittura`, web e TUI); contatti personali per ogni utente autenticato, anche senza moduli
(stessi campi, ricerca e CSV della rubrica condivisa, collezione `personal_contacts` separata,
fino a 2000 per utente), pagina «I miei contatti» e REST `/{t}/me`; nome del chiamante dai
contatti personali dell'utente dell'interno chiamato, poi dalla rubrica condivisa, poi dal
provider, con una sola `CURL()` per chiamata (il `Gosub` sta in ogni ramo di destinazione);
pulizia dei dati degli utenti rimossi all'avvio e ogni notte; audit senza contenuti; backup;
migrazione del tenant 19; seed delle ACL (8) e `check-security` (17) invariati. Prova 16u verde
il 2026-12-08: giro completo su debian-12 con 4051 verifiche e su alpine-3.22 con 4053
verifiche; suite della workspace 3393 test verdi. Limiti: nome personale solo quando la
destinazione della rotta è un interno; il nome segue la chiamata (cellulare, follow-me,
trasferimenti, segreteria); chi gestisce server, database e backup legge tutto; gli utenti oltre
al primo si creano ancora in MongoDB.

## Fase 3, pezzo 6: rubrica condivisa e nome del chiamante (branch `feat/phase3-contacts`, merge in `develop` il 2026-12-08)

Spec `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`, piano
`docs/superpowers/plans/2026-12-07-phase3-contacts.md`, prove preliminari
`docs/progress/tasks/2026-12-07-prova-rubrica.md`. Rubrica per tenant con ricerca, CSV
(anteprima, «aggiungi» e «sostituisci»), REST, pannello e TUI; migrazione 18 e seed 8 (Contacts:
Scrittura a `tenant-admin`, Nessuno a `privacy-admin`); nome del chiamante in entrata da un
listener su 127.0.0.1 (chiave solo nell'intestazione, `CURL()` con timeout di 1 s e `Gosub` per
ramo di destinazione) e nome nel registro chiamate. Prova 16t verde su debian-12 (280 verifiche
della 16t, 692 con l'installazione, 4 min 46 s); alpine-3.22 e la suite intera rinviate alla fine
della Fase 3. Limiti: nessun telefono fisico; vCard, Google e Outlook nel backlog; nome solo in
entrata; verbosità di Asterisk da non alzare a 3 o più in produzione (mostra la chiave);
esportazione dalla TUI in `/srv/yggdrasil-import` bloccata da `ProtectSystem=strict`.

## Fase 3, pezzo 5: TFTP integrato e guida DHCP (branch `feat/phase3-tftp-pnp`, in `develop`)

Spec `docs/superpowers/specs/2026-12-07-phase3-tftp-pnp-design.md`, piano
`docs/superpowers/plans/2026-12-07-phase3-tftp-pnp.md`, prove preliminari
`docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`. Server TFTP in sola lettura (RFC 1350, opzioni
`blksize`, `tsize` e `timeout`, `netascii` servito come `octet`) con gli stessi file e le stesse
regole del provisioning HTTPS (decisione comune `decide` con `Channel`), solo reti fidate,
spento di default, porta 6969 e reindirizzamento della 69 a carico dell'amministratore; REST
`/platform/tftp`, scheda e guida DHCP (opzioni 66, 160 e 43) nel pannello e nella TUI,
migrazione 17, controllo 17 di `check-security`, audit `tftp.settings.set`. Prova 16s verde su
debian-12 (212 verifiche della 16s); alpine-3.22 rinviata alla fine della Fase 3. Limiti:
nessun telefono fisico, valori DHCP con `assumption` da confermare su hardware, host con più
indirizzi (la risposta esce dall'indirizzo scelto dal routing).

**Plug-and-Play SIP (multicast) nel backlog della Fase 11.** Motivo (prove preliminari, §2):
Asterisk lega `0.0.0.0:5060` senza `SO_REUSEADDR` né `SO_REUSEPORT` e `res_pjsip` non ha
un'opzione per attivarli, quindi nessun altro processo può unirsi al gruppo `224.0.1.75:5060`;
inoltre Asterisk risponde 401 a ogni SUBSCRIBE `ua-profile`, con due eventi di `security.log`.
L'unica strada senza patch è legare Asterisk a un indirizzo unicast per interfaccia (cambia
`asterisk_config`); le alternative sono una patch di Asterisk o pjproject.

## Fase 3, pezzo 4: SIP su TLS e SRTP (branch `feat/phase3-sip-tls`, in `develop`)

Spec `docs/superpowers/specs/` del pezzo 4, piano
`docs/superpowers/plans/2026-12-05-phase3-sip-tls.md`. Task 1-10 completati: trasporto TLS
5061 con un certificato della piattaforma (fonte pannello o dedicata), SRTP SDES, cifratura per
interno, telefono e trunk, guardia `tenant-{slug}-sys_secure`, controllo 16 di
`check-security`; REST, web e TUI. Prova 16r verde su debian-12 (3241 verifiche, 306 della 16r);
alpine-3.22 rinviata alla fine della Fase 3. Limiti: nessun telefono fisico, SRTP provato con
`pylibsrtp` come deciso dal Task 1; le parti **[ASSUNZIONE]** del Task 1 sui produttori vanno
confermate su hardware.

## Fase 3, pezzo 3: file personalizzati e firmware (branch `feat/phase3-templates-firmware`, in `develop`)

Spec `docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md`, piano
`docs/superpowers/plans/2026-12-05-phase3-templates-firmware.md`, prove preliminari
`docs/progress/tasks/2026-12-05-prova-template-firmware.md`. File personalizzati per tenant e
modello di telefono: template `minijinja` in una sandbox (niente caricatore né `debug()`,
`fuel`, ricorsione, limiti di sorgente e uscita, escape del formato) reso nel sottocomando
`yggdrasil render-template` con `RLIMIT_AS` e `RLIMIT_CPU`; modi «Aggiunte» e «File intero»,
validazione al salvataggio, ripiego sul file generato, anteprima mascherata. Libreria dei
firmware della piattaforma con caricamento in streaming e SHA-256, predefinito per modello e
scelta del tenant; firmware nei file di Yealink, Snom, Grandstream, Poly e Gigaset (Fanvil
dalla pagina web del telefono); scaricamento solo con il token e solo se effettivo per il
tenant; stato del firmware dallo User-Agent. REST, pannello, TUI, audit, controllo 15 di
`check-security`, migrazioni; template nel backup, firmware no. Test di installazione con la
sezione 16q nuova (verde su debian-12, 2913 verifiche, 180 della 16q, e alpine-3.22,
2914 verifiche, 180 della 16q). Limiti: nessun telefono fisico né firmware vero; le parti
**[ASSUNZIONE]** (blocco Gigaset, master Poly comune, «Aggiunte» ripetute, riscaricamento
Yealink) vanno confermate su hardware.

## Fase 3, pezzo 2: catalogo dei modelli e tasti programmabili (branch `feat/phase3-catalog-keys`, merge in `develop` il 2026-12-05)

Spec `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`, piano
`docs/superpowers/plans/2026-12-05-phase3-catalog-keys.md`, prove preliminari
`docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md`. Catalogo di 47 modelli di sei
produttori (Yealink con le basi DECT W60B, W70B, W80B; Snom; Grandstream; Fanvil; Poly VVX ed
Edge E; Gigaset N610, N670, N870) con linee, tasti, posizioni di linea e moduli; generatori puri
nuovi per Grandstream, Fanvil (XML `sysConf`), Poly (master e file del telefono) e Gigaset;
linee in più per telefono (con il limite per interno), basi DECT con una linea per portatile;
tasti programmabili (linea, BLF, parcheggio, chiamata rapida, codici di servizio) con un modello
dei tasti per tenant e modello di telefono o tasti propri del telefono; fuso, lingua, formato
dell'ora e suoneria ereditati dal tenant o sovrascritti sul telefono; BLF su Asterisk con un
`hint` per ogni interno nel context interno e `subscribe_context` sugli endpoint. REST, pannello
(scheda «Modelli dei tasti» e pagina dei tasti) e TUI; audit `phone.keys`,
`phone_template.set`, `phone_template.delete`; migrazione 14 e backup. Test di installazione con
la sezione 16p nuova (verde su debian-12, 2733 verifiche, 161 della 16p, e alpine-3.22, 2734
verifiche, 161 della 16p): il `SUBSCRIBE` di un telefono e di una postazione arriva agli hint di un
interno e di uno slot. Limiti: nessun telefono fisico (prova a mano dei tasti, del BLF e del
DECT nel report del mattino); le parti **[ASSUNZIONE]** delle prove preliminari (chiavi Fanvil,
parametri Gigaset, file comune del W80B, indici delle lingue Poly) vanno confermate su hardware.

## Fase 3, pezzo 1: telefoni e provisioning HTTPS (branch `feat/phase3-provisioning`, merge in `develop` il 2026-12-05)

Spec `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`, piano
`docs/superpowers/plans/2026-12-04-phase3-provisioning.md` (scomposizione della Fase 3 in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`). Inventario dei telefoni per
tenant (Yealink e Snom, 17 modelli) con MAC, modello, interno e trasporto; file generati da
funzioni pure e serviti senza sessione su `/_prov/<token>/<file>`, solo in HTTPS (HTTP in
chiaro solo alle reti fidate e solo se la piattaforma lo permette); token per tenant con
rotazione (7 giorni di grazia o immediata); telefoni sconosciuti; servizio `provisioning` nel
firewall, regola `prov_scan`, limite di frequenza sulle risposte negative; controllo 14 di
`check-security`; audit; pannello, TUI e REST. Test di installazione con la sezione 16o nuova
(verde su debian-12, 2572 verifiche, 194 della 16o, e alpine-3.22, 2573 verifiche,
194 della 16o). La prova ha trovato un difetto, corretto con un test: abbassare i
«Telefoni registrabili» sotto i telefoni assegnati dava 500 invece di 409. Limiti: nessun
telefono fisico provato (prova a mano nel report del mattino), nessun template né CA propria
sui telefoni (pezzi 2 e 3).

## Fase 2, pezzo 8: backup e ripristino (branch `feat/phase2-backup`, merge in `develop` il 2026-12-04)

Spec `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`, piano
`docs/superpowers/plans/2026-12-02-phase2-backup.md`. Backup cifrati con age (destinatario
post-quantistico) di MongoDB (controllo e tenant, indici compresi), audio e, a scelta, segreterie,
senza `mongodump`; scritti in `/var/lib/yggdrasil/backups` (0700, file 0600) con una chiave di
recupero da salvare fuori dalla macchina. **Opzionali e spenti di default** (richiesta
dell'utente): senza `pianificato` e senza backup in cartella il servizio non crea né cartella né
chiave e `check-security` dà `ok`; chi ha un sistema esterno salva MongoDB e i file
(`packaging/README.md`, `docs/mongodb.md`). Ripristino di un tenant a caldo da pannello, TUI e
REST di piattaforma (con backup «prima del ripristino» e scambio delle collezioni per
rinomina), ripristino completo a freddo con `yggdrasil restore`, `yggdrasil backup` e
`yggdrasil backup chiave` (eseguiti come utente `yggdrasil`); controllo 13 di `check-security`;
audit di piattaforma `backup.*`. Test di installazione con la sezione 16n nuova (verde su
debian-12, 2378 verifiche, e alpine-3.22, 2379). Scelte e limiti: `asterisk` di `platform_config` torna quello del backup
solo se la destinazione non ne ha uno; nessuna rotazione della chiave e nessun backup incrementale
(backlog della Fase 11); su MongoDB senza replica set le collezioni non sono lette nello stesso
istante; i DB di tenant assenti dal backup non si cancellano.

## Fasi

| Fase | Contenuto (kickoff §15) | Stato |
|---|---|---|
| 0 | Fondamenta: workspace, 4 ADR, RBAC minimo, Mongo, supervisor di Asterisk. Uscita: su macchina pulita `yggdrasil` si auto-bootstrappa con Asterisk, **la UI temata risponde**, un accesso senza permesso riceve 403 | **Chiusa** il 2026-10-16 (UI web, merge di `feat/phase0-ui` in `develop`). La verifica end-to-end di una chiamata su Asterisk reale passa alla Fase 1 (confermato dall'utente) |
| 1 | MVP telefonico: chiamate base end-to-end; comprende la verifica end-to-end di una chiamata (registrazione SIP su Asterisk reale) lasciata aperta dalla Fase 0 | In corso. Pezzo 1 (chiamate end-to-end: rotte, trunk per IP, reload via ARI, chiamate attive, test SIPp) chiuso (merge in `develop` il 2026-10-18); pezzo 2 (pagine UI, più trunk `ip` approvati dalla piattaforma) chiuso (merge in `develop` il 2026-10-29); pezzo 3 (TUI) chiuso (merge in `develop` il 2026-10-30); pezzo 4 (registro chiamate, CDR) chiuso (merge in `develop` il 2026-10-30): la Fase 1 è chiusa |
| 2 | Applicazioni core (catalogo §1-§5 e parti di §9-§11) | In corso, in otto pezzi nell'ordine del catalogo. Pezzo 1 (interni avanzati: classi di servizio, più telefoni e cellulare, postazioni condivise; web e TUI) chiuso (merge in `develop` il 2026-11-09). Pezzo 2 (instradamento: orari, regole delle rotte, failover, costo, limite di canali; web e TUI) chiuso (merge in `develop` il 2026-11-16). Pezzo 3 (applicazioni di chiamata, §3: audio, IVR, ring group, code e follow-me, spec `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`) chiuso (merge in `develop` il 2026-11-23). Pezzo 4 (parcheggio, paging e filtro segretaria via ARI, spec `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`) chiuso (merge in `develop` il 2026-11-25). Pezzo 5 (segreteria nativa e conferenze via ARI, §4, spec `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`) chiuso (merge in `develop` il 2026-11-30). Pezzo 6 (registrazioni ed esportazione del registro, §5, spec `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`) chiuso (merge in `develop` il 2026-12-01), con la prova end-to-end (sezione 16l) verde su debian-12 e alpine-3.22. Pezzo 7 (sicurezza, §9: firewall applicativo, rilevamento delle intrusioni, controllo dell'hardening, spec `docs/superpowers/specs/2026-12-01-phase2-security-design.md`) chiuso (merge in `develop` il 2026-12-02), con la prova end-to-end (sezione 16m) verde su debian-12 e alpine-3.22. Pezzo 8 (backup e ripristino, §11, spec `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`) chiuso (merge in `develop` il 2026-12-04): backup interni opzionali e spenti di default, ripristino di un tenant a caldo e ripristino completo a freddo, prova end-to-end nella sezione 16n verde su debian-12 e alpine-3.22. La Fase 2 è chiusa |
| 3 | Provisioning e rubriche | **Chiusa** il 2026-12-08, in otto pezzi (spec `docs/superpowers/specs/2026-12-04-phase3-decomposition.md`): telefoni e provisioning HTTPS (16o), catalogo dei modelli e tasti (16p), file personalizzati e firmware (16q), SIP su TLS e SRTP (16r), TFTP integrato e guida DHCP (16s; Plug-and-Play rinviato alla Fase 11), rubrica condivisa e nome del chiamante (16t), contatti personali e legame utente-interno (16u), directory per i telefoni (16v). Pezzi 1-7 in `develop`, pezzo 8 sul branch `feat/phase3-phone-directory` in attesa del merge. Giro completo verde su debian-12 (4448 verifiche) e alpine-3.22 (4450). Criteri d'uscita, eccezioni dichiarate e prove a mano su hardware nella voce «Fase 3 chiusa» |
| 4 | API/WebSocket/Web CTI | In corso, in pezzi (scomposizione in `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`). Pezzo 1 (utenti e ruoli, scheletro della v1 con errore unico, cursore e OpenAPI, recupero dalla piattaforma; spec `docs/superpowers/specs/2026-12-08-phase4-users-roles-design.md`) chiuso (merge in `develop`): prova end-to-end f4a verde su debian-12 e alpine-3.22 nei giri completi (4584 e 4585 verifiche), suite della workspace 3600 test verdi. Pezzo 2 (applicazioni, token e prime risorse della v1: Bearer, limiti, rubrica, personali, storico e chiamate attive; spec `docs/superpowers/specs/2026-12-09-phase4-apps-tokens-design.md`) chiuso (merge in `develop`): prova end-to-end f4b verde su debian-12 e alpine-3.22 nei giri completi (4772 e 4773 verifiche), suite della workspace 3728 test verdi (1 saltato). Pezzo 3 (eventi in tempo reale: `GET /api/v1/events` in WebSocket con catalogo, istantanea, ripresa e heartbeat; spec `docs/superpowers/specs/2026-12-10-phase4-events-design.md`) chiuso (merge in `develop`): prova end-to-end f4c verde su debian-12 e alpine-3.22 nei giri completi (4889 e 4890 verifiche), suite della workspace 3842 test verdi (1 saltato). Pezzo 4 (chiamate degli interni in Stasis, ADR-0005: applicazione `yggdrasil-calls`, bridge del server per ogni chiamata, ripiego sul `Dial()` classico; spec `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`) chiuso (merge in `develop`): prova end-to-end f4d verde su debian-12 e alpine-3.22, 16x invariate nei giri completi (5055 e 5056 verifiche), suite della workspace 3951 test verdi (1 saltato). Pezzo 5 (comandi sulle chiamate, ADR-0006: click-to-call, riaggancio, attesa, trasferimenti dalla v1 con il permesso `CallControl`; spec `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`) chiuso sul branch `feat/phase4-call-commands`: prova end-to-end f4e verde su debian-12 e alpine-3.22, giri completi verdi (5221 e 5222 verifiche), suite della workspace 4108 test verdi (1 saltato); unito in `develop`. Pezzo 6 (presenza e non disturbare: un solo non disturbare del centralino con spia sul telefono, stato manuale, permesso `Presence`, evento `presence.changed`; spec `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`) chiuso sul branch `feat/phase4-presence-dnd`: prova end-to-end f4f verde su debian-12 e alpine-3.22, giri completi verdi (5401 e 5402 verifiche), suite della workspace 4238 test verdi (1 saltato); unito in `develop`. Pezzo 7a (configurazione del tenant nella v1: interni, postazioni, trunk, rotte, classi, orari e impostazioni in 66 rotte, 71 rotte vecchie tolte; spec `docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`) chiuso sul branch `feat/phase4-tenant-config-a`: prova end-to-end f4g verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (5318 verifiche su debian-12 e 5319 su alpine-3.22), suite della workspace 4349 test verdi (1 saltato). Pezzo 7b (applicazioni di chiamata e code nella v1: 64 rotte, 60 rotte vecchie tolte, sei rotte interne del pannello; spec `docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`) chiuso sul branch `feat/phase4-tenant-config-b`: prova end-to-end f4h verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (5466 verifiche su debian-12 e 5467 su alpine-3.22), suite della workspace 4444 test verdi (1 saltato); il pezzo 7 è chiuso. Pezzo 8a (telefoni e provisioning nella v1: 40 rotte, 36 rotte vecchie tolte, due rotte interne del pannello; spec `docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md`) chiuso sul branch `feat/phase4-platform-a`: prova end-to-end f4i verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (5621 verifiche su debian-12 e 5622 su alpine-3.22), suite della workspace 4534 test verdi (1 saltato). Pezzo 8b (sicurezza, backup, SIP TLS e documentazione nella v1: 26 rotte della piattaforma e 2 della pagina `/api/v1/docs` con Scalar self-hosted, 20 rotte vecchie tolte, una rotta interna del pannello per il download dei backup, router vecchio cancellato; spec `docs/superpowers/specs/2026-12-13-phase4-platform-b-design.md`) chiuso sul branch `feat/phase4-platform-b`: prova end-to-end f4j verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (5789 verifiche su debian-12 e 5790 su alpine-3.22), suite della workspace 4592 test verdi (1 saltato); il pezzo 8 è chiuso e la REST di prima non c'è più. Pezzo 9 (webhook: sottoscrizioni per applicazione con consegna firmata Standard Webhooks, motore con tentativi, sospensione e registro, reti interne aperte dalla piattaforma, pannello e TUI; 12 rotte v1; spec `docs/superpowers/specs/2026-12-13-phase4-webhooks-design.md`) chiuso sul branch `feat/phase4-webhooks`: prova end-to-end f4k verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (5986 verifiche su debian-12 e 5987 su alpine-3.22), suite della workspace 4751 test verdi. Pezzo 10 (token personali: modulo `PersonalTokens`, token `yggp_…` con scadenza obbligatoria, permessi mai oltre quelli correnti dell'utente, comandi e presenza solo sul proprio interno, ciclo di vita con l'utente, 7 rotte v1, pannello e TUI; spec `docs/superpowers/specs/2026-12-13-phase4-personal-tokens-design.md`) chiuso sul branch `feat/phase4-personal-tokens`: prova end-to-end f4l verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (6183 verifiche su debian-12 e 6184 su alpine-3.22), suite della workspace 4862 test verdi (1 saltato). Pezzo 11 (Web CTI dell'utente: pagina «Il mio telefono» sul proprio interno con presenza, chiamate e controllo, contatti, storico dal legame e segreteria, avvisi in tempo reale; modulo `WebCti`, seed 14; 0 rotte v1 nuove e 2 rotte interne del pannello; spec `docs/superpowers/specs/2026-12-13-phase4-web-cti-design.md`) chiuso sul branch `feat/phase4-web-cti`: prova end-to-end f4m verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (6401 verifiche su debian-12 e 6402 su alpine-3.22), suite della workspace 4955 test verdi (1 saltato). Pezzo 12a (WebRTC lato centralino: campo `webrtc` dell'interno, endpoint PJSIP `{slug}-{n}.web`, `extension.state.devices` e `registered = phone || browser`, proxy SIP su WebSocket `GET /{tenant}/cti/sip` con la firma del digest nel server, 0 rotte v1 nuove e 1 rotta interna; spec `docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md`) chiuso sul branch `feat/phase4-webrtc-a`: prova end-to-end f4n verde su debian-12 e alpine-3.22, giri completi verdi senza la 16s (6605 verifiche su debian-12 e 6606 su alpine-3.22), suite della workspace 5034 test verdi (1 saltato); Pezzo 12b (telefono nel browser: JsSIP 3.10.10 dal tag git, `/webphone/` con `nosniff`, strato `webphone.js`, `Card` «Telefono nel browser» e barra del telefono, una scheda attiva per utente con le altre in specchio, f4n casi 15-17) chiuso sul branch `feat/phase4-webrtc-b`: giri completi verdi senza la 16s (6633 verifiche su debian-12 e 6634 su alpine-3.22), suite della workspace 5078 test verdi (1 saltato); **il pezzo 12 è chiuso**; la prova visiva nel browser resta all'utente. Prossimo: Fase 5, in attesa dell'utente |
| 5 | Instradamento dinamico e Attuatori (distinzione kickoff §0.1) | **Chiusa** (2026-12-20): pezzo 1 (portafoglio credenziali), pezzo 2 (motore dei passi e attuatori, ADR-0007) e pezzo 3 (instradamento dinamico) chiusi il 2026-12-17, pezzo 4a (`muspell`, isolamento e JavaScript, ADR-0008) chiuso il 2026-12-18, pezzo 4b (`ExecGrant`: programmi esterni approvati dalla piattaforma, addendum dell'ADR-0008) e pezzo 5 (Python con RustPython in `muspell`, addendum «Pezzo 5» dell'ADR-0008) chiusi il 2026-12-19; pezzo 6 (database negli script: PostgreSQL, MySQL/MariaDB, SQL Server, MongoDB; addendum «Pezzo 6» dell'ADR-0008) chiuso il 2026-12-20; pausa con l'utente prima della Fase 6 (scomposizione `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`) |
| 6 | AI Agents v1: vault, tre tipi di tool, tool di sistema, tre fasi, Agent Studio | Da fare; `yggdrasil-bifrost`, `yggdrasil-vault`, `yggdrasil-sandbox`, `muspell` vuoti |
| 7 | Contact center | Da fare |
| 8 | Servizi avanzati equivalenti a Kalliope | Da fare |
| 9 | Enterprise/operatività, self-update completo con drenaggio (ADR-0004) | Da fare; esiste la primitiva `yggdrasil-updater` |
| 10 | AI Agents v2 | Da fare |
| 11 | Rifinitura; **chiusura di tutto il backlog** (fra cui il Plug-and-Play SIP multicast rinviato dal pezzo 5 della Fase 3); poi primo rilascio; **sito di documentazione docsify su GitHub Pages** (requisiti, installazione, aggiornamento, tutte le configurazioni con esempi, feature; richiesta dell'utente del 2026-12-16) | Da fare. Pagina «Crediti» nel sito docsify, con i ringraziamenti e le licenze di ogni progetto su cui si regge (richiesta dell'utente). Backlog del pezzo 6 della Fase 5 (JOURNAL del 2026-12-20, «Fase 5, pezzo 6»): rischio residuo del TLS di MongoDB (2 GiB), guida dell'operatore per TLS di SQL Server, `money` e «elenca tutti i membri», `mongodb+srv://`, driver in un processo isolato, membri dell'`hello` del centralino in `own_mongo`, minori rimandati della revisione finale. Backlog del pezzo 5 della Fase 5 (JOURNAL del 2026-12-19, «Fase 5, pezzo 5»): eccezione in `__del__` che manda in panico `muspell` (`rustpython-vm` 0.6.0), `_testinternalcapi` raggiungibile e moduli nativi da ricontrollare a ogni aggiornamento di RustPython, avvisi di terze parti completi nel tarball, impronta dell'approvazione su linguaggio + codice, stderr letto in parallelo, test P9 dei moduli, minori 1-11 della revisione finale. Backlog del pezzo 4b della Fase 5 (JOURNAL del 2026-12-19): `data_dir` di Asterisk configurabile non vietato ai `read_paths`, voci `exec` del registro non esposte da `ScriptRunRow` nella v1, un cgroup per ogni `exec`, minori m1-m9 della revisione finale |

TUI (`ratatui`, kickoff §4.5): l'MVP comprende le chiamate attive, quindi va dopo la Fase 1;
pianificata come pezzo della Fase 1.

## Fatto finora (Fase 0)

Workspace Cargo; ADR-0001..0004 decise; `yggdrasil-db` (database-per-tenant, migrazioni);
`yggdrasil-acl` (RBAC esplicito, breakglass); `yggdrasil-auth`; `yggdrasil-server` (wizard di
setup, login, tenant, TLS, ciclo di vita, CRUD API di interni/trunk/code);
`yggdrasil-telephony` (generazione configurazione Asterisk); `yggdrasil-asterisk-supervisor`;
`yggdrasil-ari` (solo health check); `yggdrasil-updater` (primitiva firmata); packaging
completo in quattro pezzi (build di Asterisk autonomo, `install.sh` portabile, CI e release,
test su quattordici distribuzioni).

UI web (2026-10-16, branch `feat/phase0-ui`): `yggdrasil-ui` in Leptos 0.8 (SSR con
idratazione) e componenti rust-ui, tema `style/theme.css` invariato, font Inter; sito
incorporato nel binario musl. Guscio, login di tenant e piattaforma, dashboard con lo stato di
Asterisk e MongoDB, pagine 403/404/503, wizard di setup in Leptos; modulo ACL `Stato`, guardia
con inventario delle pagine e delle server function, controllo d'origine sui POST. Test di
installazione con la UI verde su debian-12 e alpine-3.22. Uscita di Fase 0: bootstrap con
Asterisk e UI temata provati dal test di installazione, 403 senza permesso provato; la
chiamata end-to-end è verificata nella Fase 1. Scostamenti dalla spec:
`docs/superpowers/specs/2026-10-16-phase0-ui-design.md`, ultima sezione.

## Fase 1, pezzo 1: chiamate end-to-end (branch `feat/phase1-calls`, merge in `develop` il 2026-10-18)

Spec `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`, piano
`docs/superpowers/plans/2026-10-17-phase1-calls.md`. Rotte in uscita e in entrata (modello,
migrazioni, API REST), trunk per IP accanto a quelli con registrazione, configurazione
generata con context per rotta e per trunk, identificazione `line,username,ip`, trasporti
UDP e TCP, codec `alaw,ulaw`, media sempre su Asterisk; reload via ARI senza riavvio (riavvio
solo se il reload fallisce); chiamate attive da eventi ARI su WebSocket, per tenant e per la
piattaforma. Il test di installazione prova chiamate reali con SIPp contro l'Asterisk
installato (registrazione, interno↔interno, uscita con strip e prepend, entrata da DID, trunk
con registrazione riconosciuto via `line`, isolamento fra tenant, rifiuto senza
autenticazione, modifica durante una chiamata senza riavvio). Scostamenti dalla spec nella
sua ultima sezione. Review finale e fix-wave finale fatte il 2026-10-17; merge fast-forward in
`develop` eseguito il 2026-10-18.

## Fase 1, pezzo 2: pagine di gestione e trunk IP dalla piattaforma (branch `feat/phase1-ui-pages`, merge in `develop` il 2026-10-29)

Spec `docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`, piano
`docs/superpowers/plans/2026-10-18-phase1-ui-pages.md`. Strato di servizio condiviso fra API
REST e server function (risposte REST invariate salvo i campi d'approvazione `approval`/`rejection_reason` in
lettura, il nome riservato `new` (ora anche per interni e code) e il 409 `Modified` su un PUT
in corsa). Pagine del tenant per interni, code, trunk,
rotte in uscita e in entrata (elenco, creazione, dettaglio, modifica, eliminazione, password SIP
rigenerata, riordino delle rotte, anteprima e prova di un numero), chiamate attive e dashboard
con i conteggi; stato di registrazione degli endpoint da ARI. Trunk `ip` creati in attesa e
approvati, rifiutati o revocati dalla piattaforma (`/platform/admin/trunks`): finché non sono
approvati non instradano. Test di installazione: approvazione dalla piattaforma prima delle
chiamate SIPp (provider non riconosciuto prima), pagine 200 con il tema e 403 senza il modulo,
creazione con una server function; matrice ridotta verde (sul codice di `182d5c9`). Review
finale e fix-wave finale fatte il 2026-10-24 (collegamenti al dettaglio solo con `Lettura`,
`new` riservato anche per interni e code, blocchi dell'eliminazione filtrati per permesso).
Suite 733 passati. Scostamenti dalla spec nella sua ultima sezione. Merge fast-forward in
`develop` eseguito il 2026-10-29 (HEAD `4a53ea8`).

## Fase 1, pezzo 3: TUI di amministrazione (branch `feat/phase1-tui`, merge in `develop` il 2026-10-30)

Spec `docs/superpowers/specs/2026-10-29-phase1-tui-design.md`, piano
`docs/superpowers/plans/2026-10-29-phase1-tui.md`. `yggdrasil tui` (ratatui) nello stesso
binario: copia della UI web (dashboard, interni, code, trunk, rotte, chiamate attive; per la
piattaforma trunk IP e chiamate di tutti i tenant) più log in tempo reale, avvio e arresto di
Asterisk (stato nuovo `StoppedByOperator`, "Fermato dall'operatore" anche nella dashboard web) e
del servizio. Parla con il servizio su un socket Unix locale (`/run/yggdrasil/tui.sock`, solo
root e utente `yggdrasil`) riusando le funzioni della web, quindi funziona anche con la parte
web irraggiungibile; a servizio fermo lo dice e legge i log dal disco. Log di Asterisk su file
(`/var/log/yggdrasil/asterisk.log`, al massimo due file da 10 MiB). Modalità non interattive
`--raw` e `--logs`, usate dal test di installazione (sezione 16e nuova): matrice ridotta
debian-12 e alpine-3.22 verde. Scostamenti dalla spec nella sua ultima sezione.

## Fase 1, pezzo 4: registro chiamate (chiuso, merge in `develop` il 2026-10-30)

Spec `docs/superpowers/specs/2026-10-30-phase1-cdr-design.md`, piano
`docs/superpowers/plans/2026-10-30-phase1-cdr.md`. Ogni chiamata conclusa di un tenant diventa un
record nella collezione `cdr` del suo database, costruito dagli eventi ARI (gruppo per `linkedid`)
e da marcatori `UserEvent` del dialplan, con il percorso ordinato dei passaggi (entrata dal trunk,
rotte, coda, squilli con esito, trasferimenti, chiusura con causa). Pagina `/{tenant}/admin/cdr`
("Registro chiamate") e sezione "CDR" della TUI con ricerca, paginazione, riga espandibile e
vista del percorso a scelta (linea del tempo o tabella); numeri esterni censurati senza
`PersonalData: Lettura`, nomi esterni censurati per impostazione; pagina `/{tenant}/admin/settings`
con conservazione (TTL, default 3 mesi), censura del nome e Paese predefinito. Test di
installazione con la sezione 16f nuova (coda, trasferimento cieco via `REFER`, chiamate annullate,
lettura dalla web e dalla TUI, censurata e completa): matrice ridotta debian-12 e alpine-3.22
verde. Il test su Asterisk 22.11 reale ha corretto la classificazione del CANCEL del chiamante e
la causa delle chiamate in entrata (exten `h` del dialplan). Con questo pezzo la Fase 1 è
completa. Scostamenti dalla spec nella sua ultima sezione.

## UI web rifatta con rust-ui (merge fast-forward di `feature/ui-rust-ui` in `develop` il 2026-11-01)

Spec `docs/superpowers/specs/2026-10-31-ui-rust-ui-design.md`, piano
`docs/superpowers/plans/2026-10-31-ui-rust-ui.md`. Chiesto dall'utente dopo aver visto la demo:
la UI web usa davvero i componenti e i blocchi del registro rust-ui (installati con
`packaging/ui/rust-ui-add.sh`, lock con sha256), shell `sidenav07` a tutta altezza con icone e
gruppi, liste con Data Grid, pagine di modifica dedicate, toast, registro chiamate con linea del
tempo e diagramma di Gantt, vista del percorso scelta dal tenant e dal singolo utente. Tema
invariato, TUI intoccata, comportamento delle server function invariato. Scostamenti dalla spec
nella sua ultima sezione.

## Fase 2, pezzo 1: interni avanzati (branch `feat/phase2-extensions`, merge in `develop` il 2026-11-09)

Spec `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`, piano
`docs/superpowers/plans/2026-11-01-phase2-extensions.md`. Classi di servizio (quali rotte in
uscita usa un interno), più telefoni sullo stesso interno e cellulare (insieme o dopo un
ritardo), postazioni condivise con accesso da telefono (`*11`, numero, PIN; `*12` per uscire),
blocco dopo 5 PIN sbagliati e accesso dal pannello; tutto dalla REST, dalla UI web e dalla TUI.
Occupazione delle postazioni in AstDB, letta e scritta via ARI (AMI spento), con uno specchio in
MongoDB; registro chiamate con postazione, cellulare e più telefoni. Test di installazione con la
sezione 16g nuova (SIPp, DTMF RFC 2833). Scostamenti dalla spec nella sua ultima sezione.

## Fase 2, pezzo 2: instradamento (branch `feat/phase2-routing`, merge in `develop` il 2026-11-16)

Spec `docs/superpowers/specs/2026-11-09-phase2-routing-design.md`, piano
`docs/superpowers/plans/2026-11-09-phase2-routing.md`. Orari riusabili ispirati alle RRULE
(fasce, giorni anche con ordinale, giorni del mese, mesi, intervalli, date, Pasqua, riferimenti
ed esclusioni), festività italiane pronte e fuso orario del tenant; rotte in entrata con regole
ordinate orario → destinazione; rotte in uscita con regole (orario, chi chiama, prefissi) e
gruppi di trunk con failover e scelta per costo; listini e limite di canali dei trunk; tutto
dalla REST, dalla UI web (riordino trascinando) e dalla TUI. La decisione resta nel dialplan
generato (`GotoIfTime` più date espanse su 400 giorni, rigenerazione notturna); registro
chiamate con orari, tentativi sui trunk e trunk pieni. Test di installazione con la sezione 16h
nuova (SIPp, terzo container per il secondo provider) e tzdata fra i requisiti di `install.sh`.
Scostamenti dalla spec nella sua ultima sezione.

## Fase 2, pezzo 3: applicazioni di chiamata (branch `feat/phase2-call-apps`, merge in `develop` il 2026-11-23)

Spec `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`, piano
`docs/superpowers/plans/2026-11-16-phase2-call-apps.md`. Libreria audio per tenant (WAV e MP3
convertiti in Rust, registrazione dal telefono con `*77`), suoni di sistema italiani e inglesi nel
tarball di Asterisk, IVR, ring group, code complete con operatori dinamici (`*45`, `*46`),
follow-me con conferma «premi 1» (`*21`), classe obbligatoria per le uscite esterne e consenso del
trunk sul numero del chiamante; tutto dalla REST, dalla UI web e dalla TUI. La decisione resta nel
dialplan e in AstDB, con copia in MongoDB; registro chiamate con i passaggi delle applicazioni.
Test di installazione con la sezione 16i nuova. Scostamenti dalla spec nella sua ultima sezione.

## Fase 2, pezzo 4: servizi di chiamata (branch `feat/phase2-call-services`, merge in `develop` il 2026-11-25)

Spec `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, piano
`docs/superpowers/plans/2026-11-24-phase2-call-services.md`. Parcheggio con lotti e slot
numerati, timeout con ritorno a chi ha parcheggiato e riserva del lotto, BLF degli slot; paging
a gruppi di interni con risposta automatica per intestazioni SIP; filtro segretaria per interno
con eccezioni, `*47` e `*48`. Logica in Rust nell'applicazione Stasis `yggdrasil-services`, con
rami di riserva nel dialplan se l'applicazione non è connessa e riconciliazione alla
riconnessione di ARI; REST, UI web e TUI; registro chiamate con i passaggi dei servizi. Test di
installazione con la sezione 16j nuova (SIPp, più un telefono Python per il trasferimento
assistito), verde su debian-12 e alpine-3.22. Limite: la risposta automatica del paging è
provata sulle intestazioni ricevute dagli UAS, non su telefoni fisici.

## Fase 2, pezzo 5: segreteria e conferenze (branch `feat/phase2-voicemail-conf`, merge in `develop` il 2026-11-30)

Spec `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`, piano
`docs/superpowers/plans/2026-11-25-phase2-voicemail-conferences.md`. Caselle vocali native di
Asterisk con PIN, avviso email con l'audio allegato e MWI, `*97` e `*98`, destinazioni
`voicemail` da IVR, ring group, filtro e rotte; sale di conferenza via ARI con PIN, moderatore,
attesa con la musica, tasti in sala e comandi dalla REST; REST, UI web e TUI. Test di
installazione con la sezione 16k nuova (telefoni Python `sipp/vmphone.py`), verde su
debian-12 e alpine-3.22.

## Fase 2, pezzo 6: registrazioni ed esportazione del registro (branch `feat/phase2-recordings`, merge in `develop` il 2026-12-01)

Spec `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`, piano
`docs/superpowers/plans/2026-11-30-phase2-recordings.md`. Registrazione per regola su rotte in
entrata e in uscita, code, interni e sale, con l'avviso (audio della libreria o bip) e una sola
registrazione per chiamata; registrazione a richiesta con `*1` e bip; file WAV nella cartella
del tenant con metadati in MongoDB, conservazione con pulizia oraria; ascolto, download e
cancellazione con `CallRecordings` e audit; passo `recording` nel registro; esportazione CSV del
registro con mascheramento e protezione dalle formule; REST, UI web e TUI. Test di
installazione con la sezione 16l nuova, verde su debian-12 e alpine-3.22. Limite: lo stop della
registrazione di una sala che si svuota dipende da una gara con Asterisk, che la chiude da sé;
lo stop con il nome codificato è provato con ARI.

## Fase 2, pezzo 7: sicurezza (branch `feat/phase2-security`, merge in `develop` il 2026-12-02)

Spec `docs/superpowers/specs/2026-12-01-phase2-security-design.md`, piano
`docs/superpowers/plans/2026-12-01-phase2-security.md`. Reti fidate e bloccate di
piattaforma, accesso «tutti» o «solo fidate» per SIP, web dei tenant e web di piattaforma;
ACL SIP generata (`[ygg-firewall]`) e firewall HTTP prima dell'autenticazione; IP del client
anche dietro proxy (`trusted_proxies`); rilevamento delle intrusioni dal `security.log` di
Asterisk (password errate, scansioni) e dai login web falliti, con blocchi automatici a
durata crescente e blocchi manuali; «Reti ammesse» per interno; audit di piattaforma;
`yggdrasil check-security` e la stessa checklist nella web e nella TUI. Test di installazione
con la sezione 16m nuova, verde su debian-12 e alpine-3.22. Limiti: le richieste respinte
dall'ACL globale non scrivono eventi; `behind_proxy` è provato con richieste da 127.0.0.1, non
con un proxy vero.
