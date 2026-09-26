# yggdrasil-server — layer di avvio HTTP/TLS

Stato: approvato dall'utente (brainstorming 2026-09-26), pronto per writing-plans.

## Contesto

`yggdrasil-server` è il crate del binario applicativo principale `yggdrasil` (l'altro
binario del progetto è `asterisk`, già coperto da `yggdrasil-asterisk-supervisor`). Oggi
esiste solo come stub (`Cargo.toml` + `main.rs` vuoto), già dipendente via
`[workspace.dependencies]` da tutti i crate di dominio Fase 0 completati
(`yggdrasil-db`, `yggdrasil-acl`, `yggdrasil-ari`, `yggdrasil-asterisk-supervisor`,
`yggdrasil-updater`, ecc.).

Questo pezzo costruisce solo il layer di avvio HTTP/TLS: lettura della configurazione,
bind delle porte, terminazione TLS opzionale, redirect HTTP→HTTPS, supporto per stare
dietro un reverse proxy. Non costruisce ancora nessuna rotta applicativa reale, nessun
routing/risoluzione del tenant, nessuna integrazione con `yggdrasil-acl`/`yggdrasil-db` a
livello di richiesta — quello è il prossimo pezzo, deliberatamente lasciato fuori da
questa spec (vedi "Fuori scope").

Stack deciso con l'utente: Axum (già lo stack di progetto, deciso al kickoff, non
rimesso in discussione qui) + crate `axum-server` (feature `tls-rustls`) per la
terminazione TLS — si aggancia direttamente a un `axum::Router` esistente, supporta
graceful shutdown e bind multipli, senza dover gestire `hyper`/`tokio-rustls` a mano.

## Decisioni di design

### Identificazione del tenant: fuori scope qui, ma vincola la forma di questa spec

Deciso con l'utente: un'unica installazione `yggdrasil` serve tutti i tenant sotto un
**solo dominio**; il tenant è identificato da un segmento nel path URL (es.
`/acme/...`), obbligatorio in ogni rotta applicativa; se assente si usa il tenant di
default (il primo creato — stessa convenzione già in uso per il breakglass in
`yggdrasil-acl`). Questo implica che, per ora, **un solo certificato/dominio è
sufficiente** per l'intera installazione: nessun SNI multi-dominio.

Il campo `tenant_routing` nella configurazione (sotto) **riserva** un secondo valore
`"domain"` per un futuro modello alternativo (un dominio/certificato per tenant,
configurato via interfaccia web alla creazione del tenant) — quel modello richiederebbe
un resolver TLS dinamico per SNI, uno storage per certificati per-tenant, e
`yggdrasil-ui` (oggi ancora uno stub vuoto). Nessuno di questi tre pezzi viene costruito
qui. Il valore è solo riservato nello schema di configurazione così il formato del file
non cambierà quando quel lavoro verrà fatto. Se un utente scrive oggi
`tenant_routing = "domain"` nel file, l'avvio fallisce con un errore esplicito
("modalità non ancora implementata"), non un fallback silenzioso su `"segment"`.

L'estrazione vera e propria del segmento tenant dal path, e la sua risoluzione a un
database Mongo tramite `yggdrasil-db`, sono un pezzo di lavoro separato (vedi "Fuori
scope").

### Configurazione

Formato: TOML (`serde` + crate `toml`). Percorso di default:
`/etc/yggdrasil/config.toml`, coerente con il layout filesystem già in uso per Asterisk
(`/etc/yggdrasil/asterisk/`). Override per sviluppo/test via flag CLI `--config <path>`.

```toml
[server]
mode = "direct_tls"          # "direct_http" | "direct_tls" | "behind_proxy"
bind_addr = "0.0.0.0"
http_port = 8080
https_port = 8443            # ignorato se mode != "direct_tls"
cert_path = "/etc/yggdrasil/tls/fullchain.pem"   # richiesto solo se mode = "direct_tls"
key_path  = "/etc/yggdrasil/tls/privkey.pem"     # richiesto solo se mode = "direct_tls"
domain = "pbx.azienda.com"   # informativo/logging, non usato per selezione cert

tenant_routing = "segment"   # "segment" (implementato) | "domain" (riservato, futuro)
```

`mode` è un enum invece di due flag booleani indipendenti (`tls.enabled` +
`behind_proxy`), per eliminare combinazioni prive di senso (es. TLS diretto E dietro
proxy insieme) invece di doverle rifiutare a runtime con una validazione incrociata
separata:

- **`direct_http`**: solo HTTP in chiaro. Nessun redirect. Nessuna fiducia in
  `X-Forwarded-*`. Uso: sviluppo locale, o un proxy davanti che non passa quegli header
  (sconsigliato ma non impedito).
- **`direct_tls`**: `yggdrasil` termina TLS lui stesso via `axum-server`
  (`RustlsConfig` costruito da `cert_path`/`key_path`). Porta HTTPS con l'app reale;
  porta HTTP aperta solo per rispondere con un redirect 301 verso
  `https://{Host header in arrivo}{path e query string originali}` — usa l'header
  `Host` della richiesta, non il campo `domain` della config, così funziona anche con
  più nomi DNS che puntano allo stesso IP.
- **`behind_proxy`**: solo HTTP. Un middleware legge `X-Forwarded-For`/
  `X-Forwarded-Proto` e popola un'estensione di richiesta dedicata (tipo `ClientAddr`/
  `ClientScheme`) con l'IP/schema reali del client, per gli handler successivi. Nessun
  redirect: il proxy a monte gestisce TLS.

### Validazione all'avvio

Tutta la validazione avviene **prima** di aprire qualunque porta, con un unico tipo
`ServerConfigError` (`thiserror`), messaggio sempre con il path del file coinvolto:

1. Lettura + deserializzazione di `config.toml`. Errore di parsing → messaggio chiaro,
   `std::process::exit` con codice non-zero (non un `panic!`).
2. Se `mode = "direct_tls"`: costruzione reale del `RustlsConfig` di `axum-server` da
   `cert_path`/`key_path` in questa fase — non un controllo di esistenza file separato
   che poi potrebbe divergere dal comportamento reale di caricamento. Catena non valida,
   chiave non corrispondente, file illeggibile → errore, `yggdrasil` non parte. Nessuno
   stato di avvio "parziale" o degradato.
3. Se `tenant_routing = "domain"` → errore esplicito, non implementato.
4. Se `mode = "behind_proxy"` e sono presenti `cert_path`/`key_path` (ignorati in questa
   modalità) → solo un log di avviso, non un errore fatale.

Zero `unwrap()`/`panic!()` nel codice di libreria, coerente con il resto del progetto.

### Bind e shutdown

- `direct_http`: un solo `axum::serve` su `bind_addr:http_port` col Router applicativo.
- `direct_tls`: due listener paralleli (`tokio::join!` o due task spawnati) —
  `axum_server::bind_rustls(bind_addr:https_port, rustls_config)` col Router
  applicativo, e `axum::serve(bind_addr:http_port, redirect_router)` dove
  `redirect_router` è un unico handler fallback che risponde sempre con un redirect 301.
- `behind_proxy`: un solo listener HTTP come `direct_http`, con in più il middleware di
  fiducia sugli header `X-Forwarded-*`.
- Shutdown: entrambi i listener (in `direct_tls`) condividono lo stesso segnale di
  shutdown esterno — stesso pattern già usato in
  `yggdrasil_asterisk_supervisor::run()` (un `Future` passato dall'esterno, non un
  `Ctrl+C` gestito internamente).

## Test

Nessun Asterisk/Mongo reale richiesto per questo pezzo. Copertura minima:

- Parsing valido per ciascun valore di `mode`, incluso il rifiuto esplicito di
  `tenant_routing = "domain"`.
- Rifiuto di configurazione con `cert_path`/`key_path` mancante o corrotto — cert/key
  autofirmati generati al volo nel test (es. via crate `rcgen`), nessun fixture
  committato nel repository.
- Redirect 301: server axum locale nel test, verifica che l'header `Location` della
  risposta rifletta correttamente l'header `Host` in arrivo nella richiesta di test.
- `behind_proxy`: richiesta di test con header `X-Forwarded-For`/`X-Forwarded-Proto`,
  verifica che l'handler veda davvero l'IP/schema popolati nell'estensione dedicata.

## Fuori scope (rimandato, non bloccante per questo spec)

- Estrazione del segmento tenant dal path URL e sua risoluzione a un database Mongo
  tramite `yggdrasil-db` — pezzo di lavoro separato, prossimo dopo questo.
- Qualunque rotta applicativa reale, integrazione con l'extractor `Authorized` di
  `yggdrasil-acl`, o wiring di `yggdrasil-asterisk-supervisor::run()` nel ciclo di vita
  del servizio — tutti pezzi successivi di wiring in `yggdrasil-server`.
- `tenant_routing = "domain"` (un dominio/certificato per tenant): richiede un resolver
  TLS dinamico per SNI, uno storage di certificati per-tenant, e `yggdrasil-ui` (oggi
  ancora uno stub vuoto) per la configurazione alla creazione del tenant. Il valore è
  solo riservato nello schema di configurazione; verrà implementato dopo `yggdrasil-ui`.
- ACME/rinnovo automatico dei certificati: i cert/key sono forniti dall'utente
  (ottenuti con strumenti esterni come certbot, o passati da un proxy a monte se si
  usa `behind_proxy`); nessuna automazione di rinnovo in questa fase.
