# Chiamate base end-to-end (Fase 1, pezzo 1) — design

Data: 2026-10-17. Stato: approvato in conversazione dall'utente (divisione della Fase 1 in tre
pezzi; scenari "interni + trunk"; percorso deciso dal dialplan generato).

## Obiettivo

Prima parte della Fase 1 (`docs/kickoff.md` §15, "chiamate base funzionanti end-to-end";
`docs/roadmap.md`). Comprende la verifica end-to-end di una chiamata su un Asterisk reale
(kickoff §8), rinviata dalla Fase 0 con conferma dell'utente del 2026-10-16.

La Fase 1 ha tre pezzi:

1. **Chiamate end-to-end** (questa spec): interni, trunk, rotte, reload senza interruzioni,
   chiamate attive via ARI, test con SIPp contro l'Asterisk installato.
2. Pagine della UI per interni, trunk e rotte (spec separata).
3. TUI `ratatui` con canale locale verso il processo (spec separata).

## Stato di partenza (verificato sul codice il 2026-10-17)

- CRUD API di interni, trunk e code (`crates/yggdrasil-server/src/{extensions,trunks,queues}.rs`),
  RBAC con `Module::{Extensions, Trunks, Queues}`.
- `yggdrasil-telephony::config_gen::generate_config` scrive `pjsip.conf`, `extensions.conf`,
  `queues.conf`: endpoint degli interni (solo `ulaw`, solo UDP), chiamate fra interni dello
  stesso tenant (`[tenant-{slug}]`), code; trunk solo con registrazione; **nessuna rotta in
  uscita né in entrata**.
- Dopo ogni modifica CRUD `AppState::asterisk_reload` notifica il supervisor, che **termina e
  riavvia Asterisk** (`supervisor.rs`, ramo `reload.notified()`): ogni chiamata in corso cade.
- `yggdrasil-ari` fa solo `GET /ari/asterisk/info` (health check).

## Decisioni

- **Il percorso delle chiamate è deciso dal dialplan generato** (`extensions.conf`), non da
  un'applicazione Stasis. Le chiamate restano in piedi se `yggdrasil` si riavvia: coerente con
  il self-update con drenaggio (ADR-0004). ARI serve solo in osservazione. L'instradamento
  dinamico (Fase 5) aggiungerà salti `Stasis()` solo dove serve.
- **Scenari**: interno↔interno nello stesso tenant; uscita verso un trunk con rotta a pattern;
  entrata da trunk con DID verso interno o coda. Tenant isolati.
- **Fuori ambito**: voicemail, IVR, orari, trasferimenti, CDR e registro chiamate (Fase 2);
  TLS/SRTP e protezione da scansioni SIP (backlog, Fase 11 salvo decisione diversa); pagine UI
  (pezzo 2); TUI (pezzo 3).

## Modello dati (database del tenant)

- **Interni** (`extensions`, esistente): nuovo campo facoltativo `outbound_caller_id`
  (numero presentato sulle chiamate in uscita; assente → quello della rotta o del trunk).
  Lo username SIP resta `{slug}-{numero}`, quindi unico sulla piattaforma.
- **Trunk** (`trunks`, esistente): nuovo campo `auth_mode` = `registration` (comportamento di
  oggi, con username e password) oppure `ip` (nessuna registrazione, nessuna password; il
  provider è riconosciuto dall'indirizzo). Documenti esistenti senza campo → `registration`
  (default di serde + migrazione del tenant). Campo facoltativo `caller_id` di default.
- **Rotte in uscita** (`outbound_routes`, nuova): `name` (identificatore, `_id`),
  `priority` (intero, unico nel tenant), `pattern` (pattern Asterisk validato: inizia con `_`
  o è un numero; solo `0-9 X Z N . ! [ ] -`), `strip` (cifre tolte in testa, 0-20), `prepend`
  (cifre aggiunte, solo `0-9 + * #`), `trunk` (nome di un trunk esistente), `caller_id`
  facoltativo.
- **Rotte in entrata** (`inbound_routes`, nuova): `name` (`_id`), `trunk`, `did` (numero
  esatto oppure `any`), `destination` = `{ kind: extension | queue, number }`. Unicità
  `(trunk, did)`.
- Riferimenti: un trunk usato da una rotta non si cancella (409); una destinazione deve
  esistere alla creazione (422); la cancellazione di un interno o di una coda usati da una
  rotta in entrata → 409.
- Migrazioni del tenant (stesso meccanismo di `tenant_migrations.rs`, applicate a ogni tenant
  all'avvio): indici delle nuove collezioni e `auth_mode` sui trunk esistenti, con `down`.

## Configurazione generata

- `pjsip.conf`
  - `[global]` con `endpoint_identifier_order = ip,username` e nessun endpoint anonimo: le
    richieste non identificate ricevono 401/403 e non entrano in nessun context.
  - Trasporti UDP e TCP su `0.0.0.0:5060`.
  - Interni: `allow = alaw,ulaw` (alaw per primo), `context = tenant-{slug}`,
    `callerid` dal nome e dal numero.
  - Trunk: endpoint con `context = from-trunk-{slug}-{trunk}`, `allow = alaw,ulaw`; con
    `registration` le sezioni di oggi; con `ip` nessuna `registration` né `auth` in uscita.
    In entrambi i casi una sezione `type = identify` con `match = {host}`.
- `extensions.conf`, per ogni tenant:
  - `[tenant-{slug}]`: gli interni e le code di oggi, più `include => tenant-{slug}-out-{n}`
    per ogni rotta in uscita **in ordine di priorità** (un context per rotta: Asterisk
    ordinerebbe i pattern di un solo context per specificità, non per priorità).
  - `[tenant-{slug}-out-{n}]`: `exten => {pattern},1,Set(CALLERID(num)=...)` (CallerID
    dell'interno, poi della rotta, poi del trunk),
    `Dial(PJSIP/{prepend}${EXTEN:{strip}}@{slug}-{trunk})` (prepend prima delle cifre
    rimaste), poi `Hangup()`.
  - `[from-trunk-{slug}-{trunk}]`: un `exten` per DID esatto e `_X.`/`_[+0-9].` per `any`,
    verso `Dial(PJSIP/{slug}-{numero})` o `Queue({slug}-{numero})`; DID senza rotta:
    `exten => _[+0-9a-zA-Z].,1,Log(NOTICE,...)` e `Hangup(1)`.
  - Nessun `include` fra context di tenant diversi.
- Valori scritti nella configurazione validati come oggi (`validate_identifier`,
  `validate_config_value`) più i validatori nuovi di pattern, prefisso e DID: niente
  iniezione di righe o sezioni.

## Reload senza interruzioni

- Dopo la rigenerazione, il supervisor ricarica via ARI `PUT /ari/asterisk/modules/{modulo}`
  per `res_pjsip.so`, `pbx_config.so` e `app_queue.so`, in quest'ordine. Le chiamate in corso
  restano in piedi.
- Se ARI non risponde o un reload fallisce: errore nel log e ripiego sul riavvio di oggi
  (unico caso in cui le chiamate cadono), con un `warn` esplicito.
- Le notifiche ravvicinate si accorpano (un solo reload per raffica), come oggi con `Notify`.
- `AsteriskStatus` registra l'ultimo reload (ora ed esito) accanto all'ultimo riavvio.

## Chiamate attive (osservazione via ARI)

- `yggdrasil-ari` aggiunge un client degli eventi: WebSocket su
  `/ari/events?app=yggdrasil&subscribeAll=true` con autenticazione basic, riconnessione con
  backoff, e all'avvio (e a ogni riconnessione) una lettura completa di `GET /ari/channels`
  per ripartire da uno stato coerente.
- Eventi usati: `ChannelCreated`, `ChannelStateChange`, `ChannelDestroyed`,
  `ChannelConnectedLine`/`Dial` quanto basta per chiamante, chiamato e stato.
- Stato pubblicato su un canale `tokio::sync::watch` (`ActiveCalls`) in `AppState`, come lo
  stato del supervisor; lo useranno anche la UI (pezzo 2) e la TUI (pezzo 3).
- Il tenant di un canale si ricava dal nome dell'endpoint (`PJSIP/{slug}-...`); canali senza
  tenant riconoscibile restano visibili solo alla piattaforma.
- `GET /{tenant}/api/calls/active` (JSON) con permesso esplicito su un nuovo modulo
  `ActiveCalls`, livello `Elenco`; restituisce solo i canali del tenant. Una vista di
  piattaforma (`GET /platform/api/calls/active`) richiede la sessione di piattaforma.
- Nuove dipendenze (WebSocket client): versione esatta verificata con `cargo` e dichiarata
  nel piano; nessuna dipendenza fuori dallo stack di kickoff §2.

## Autorizzazione

- Nuovi moduli RBAC: `Routes` (rotte in uscita e in entrata; nomi inglesi come
  `Extensions`/`Trunks`) e `ActiveCalls`. Migrazione dei permessi (seed ACL v3) con `down`:
  `tenant-admin` ha `Routes: Scrittura` e `ActiveCalls: Lettura`; `privacy-admin` `Nessuno`.
- CRUD delle rotte con la stessa mappatura di interni e trunk (`Elenco`/`Lettura`/`Scrittura`),
  dichiarata per route; nessuna route nuda (il test d'inventario esistente si estende).

## Asterisk

- La build di Asterisk (`asterisk-build/`) deve includere anche
  `res_pjsip_endpoint_identifier_ip`, `codec_alaw`, `codec_ulaw` e i trasporti TCP; il piano
  verifica i moduli presenti nel tarball e, se mancano, li aggiunge a `REQUIRED_MODULES` e
  ricostruisce (rete verso downloads.asterisk.org e apt, solo in container).

## Errori

- Nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Errori di validazione → 422 con messaggio italiano; riferimenti violati → 409; dettagli
  interni solo nel log.
- Perdita della connessione ARI: le chiamate attive risultano "non disponibili" (non una
  lista vuota), la riconnessione riprova con backoff.

## Test

- **Generazione della configurazione** (unitari e integrazione con MongoDB della suite):
  rotte in uscita in ordine di priorità, strip e prepend, CallerID con precedenza, trunk `ip`
  e `registration`, rotte in entrata (DID esatto, `any`, DID sconosciuto), isolamento fra
  tenant (due tenant con stesse rotte e numeri producono context distinti e nessun include
  incrociato), rifiuto dei valori con caratteri di iniezione.
- **CRUD delle rotte**: 201/200/204/409/422, sonda dei permessi (200 con permesso, 403 senza,
  redirect/401 senza sessione).
- **Reload**: con l'Asterisk finto dei test del supervisor, una notifica produce le tre
  chiamate ARI di reload e nessun riavvio; con ARI in errore, ripiego sul riavvio.
- **Eventi ARI**: server WebSocket finto nel test; sequenze di eventi → stato atteso;
  riconnessione e risincronizzazione; filtro per tenant dell'endpoint.
- **End-to-end** nel test di installazione (`packaging/test/in-container-test.sh`), con
  SIPp (pacchetto Debian `sip-tester`, versione fissata) in un container sulla rete del test,
  contro l'Asterisk reale installato:
  1. due interni creati via API si registrano; 100 chiama 101, 101 risponde, la chiamata
     compare in `GET /acme/api/calls/active`, poi riaggancia e sparisce;
  2. una modifica CRUD durante la chiamata non la fa cadere (reload, non riavvio);
  3. uscita: il provider finto (SIPp UAS, trunk `ip`) riceve il numero con strip e prepend
     attesi e il CallerID atteso;
  4. entrata: il provider finto chiama un DID, l'interno destinazione squilla e risponde;
  5. isolamento: un interno di un secondo tenant che compone il numero di un interno di
     `acme` non lo raggiunge;
  6. un INVITE senza autenticazione da un indirizzo non di trunk è rifiutato.
  Matrice ridotta (debian-12, alpine-3.22) nel pezzo; matrice completa in Fase 11.
- Suite: `cargo test --workspace -- --test-threads=1`, `cargo fmt --check`,
  `cargo clippy -- -D warnings`.

## Rischi

- Ricostruzione del tarball di Asterisk se mancano moduli: richiede rete e tempo.
- Rete Docker e RTP nel test end-to-end: SIPp con media disattivato o RTP echo locale; il
  test verifica la segnalazione SIP e lo stato dei canali, non la qualità audio.
- Comportamento di `module reload` di `res_pjsip` sui trasporti: i trasporti non si
  ricaricano a caldo; una modifica dei trasporti (non prevista in questo pezzo) richiederebbe
  il riavvio.
