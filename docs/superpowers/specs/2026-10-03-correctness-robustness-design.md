# Pulizia backlog — correttezza e robustezza (locali)

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-03).

## Contesto

Pezzo 4 di 5 della pulizia backlog (logging, sicurezza e debito tecnico mergiati in
`develop`). Il triage è stato rifatto contro il codice reale, voce per voce, con
riferimenti file:riga. Lo scope scelto dall'utente: fix locali in questo pezzo, i
problemi architetturali in piani separati.

Obiettivo: chiudere le voci di correttezza che hanno un fix piccolo, isolato e
testabile. Nessun refactor di shutdown, di provisioning o di generazione config.

## Voci incluse

**C1 — Ctrl-C ignorato** (`crates/yggdrasil-server/src/main.rs:193`, `:242`)
- Oggi: `let _ = tokio::signal::ctrl_c().await;`. Un errore del signal handler sparisce.
- Fix: `if let Err(e) = ...await { tracing::warn!(...) }`. Il comportamento (cancel del
  token) resta invariato.

**C2 — Backoff non cancellabile** (`crates/yggdrasil-asterisk-supervisor/src/supervisor.rs:128-130`)
- Oggi: `tokio::time::sleep(backoff).await;` fuori da qualunque `select!`. Uno shutdown
  durante il backoff aspetta fino a `backoff` (fino al cap).
- Fix: `tokio::select!` tra `sleep(backoff)` e il token/future di shutdown già presente
  nel loop (vedi `shutdown` pinnato a riga 43). Se lo shutdown vince, il loop esce senza
  riavviare.
- Fuori scope: drain e graceful stop complessivo (piano dedicato).

**C3 — Host assente nel redirect** (`crates/yggdrasil-server/src/redirect.rs:13-17`)
- Oggi: `unwrap_or("")` produce `Location: https:///path`, un redirect rotto.
- Decisione: risposta `400 Bad Request` senza `Location` quando manca `Host`. Un redirect
  senza host non ha destinazione valida, e un fallback su host arbitrario sarebbe peggio.

**C4 — Prefisso `/setup` non esatto** (`crates/yggdrasil-server/src/setup.rs:24`)
- Oggi: `starts_with("/setup")` accetta `/setupx`, che passa come se fosse setup.
- Fix: match se path è `/setup` oppure inizia con `/setup/`.

**C5 — Lunghezza password in byte** (`crates/yggdrasil-auth/src/password.rs:14`)
- Oggi: `plain.len() < MIN_PASSWORD_LEN` conta byte UTF-8, non caratteri. Una password
  con caratteri multibyte raggiunge il minimo con meno caratteri del previsto.
- Fix: `plain.chars().count()`. Effetto: solo alla creazione/cambio password; gli hash
  esistenti non cambiano. Documentare nel commit che la validazione diventa più stretta
  per password multibyte.

**C6 — Fallback silenzioso su TenantContext** (`crates/yggdrasil-server/src/auth.rs:36-37`)
- Oggi: `TenantContext` mancante ritorna `AuthRejection::Internal` (500) senza log.
- Fix: `tracing::warn!` prima del return. Stato HTTP invariato: il caso indica un
  middleware mal montato, quindi 500 è corretto.

**C7 — N+1 sui ruoli** (`crates/yggdrasil-acl/src/assignment.rs:53-55`)
- Oggi: un `find_one` per ogni `role_slug` in `assignment.role_slugs`.
- Fix: una query `find` con `{ "_id": { "$in": slugs } }`, ricostruendo l'ordine di
  `role_slugs`. Ruolo mancante: saltato, come oggi (`if let Some`). Nessun errore nuovo.
  Lista vuota: nessuna query.
- Correzione rispetto alla prima bozza: la prima bozza diceva "errore se manca un ruolo",
  ma il codice attuale salta i ruoli mancanti. Il contratto resta quello attuale.

**C8 — Updater senza timeout né cap** (`crates/yggdrasil-updater/src/install.rs:112-116`)
- Oggi: `client.get(url).send().await?.error_for_status()?` senza timeout sul client e
  senza limite sulla dimensione del body. Nel crate non esiste nessun `timeout`, `limit`
  o `take(` (verificato).
- Fix: timeout di connessione e di richiesta sul `reqwest::Client` costruito una volta;
  cap di dimensione sul body in streaming, con errore esplicito oltre il limite.
  Valori: timeout 300 s, cap 512 MiB. Costanti nominate nel modulo, non config nuova.
  Correzione rispetto alla prima bozza (30 s): `RequestBuilder::timeout` in reqwest copre
  anche la lettura del body; 30 s ucciderebbe download legittimi di tarball grandi.

## Voci fuori scope (piani separati)

- Drain e graceful shutdown complessivo (oltre al backoff di C2).
- `provision_tenant` (`crates/yggdrasil-db/src/tenant.rs:84-104`): find→insert non
  atomico; il secondo insert fallisce con duplicate key, quindi errore pulito. Ma due resume
  concorrenti di `Provisioning` applicano le migrazioni in parallelo senza lock. Serve lease.
- `generate_config` (`crates/yggdrasil-telephony/src/config_gen.rs:133`): `extensions.conf`
  scritto con `fs::write` non atomico; rollback multi-file. Piano dedicato.
- Healthz (`crates/yggdrasil-server/src/main.rs:32`): `resolve_tenant` copre anche
  `health.merge(tenant_public)` sul path non prefissato. Da verificare in
  `tenant.rs:84` prima di decidere se è un bug: se `/healthz` senza tenant risponde 404,
  i probe falliscono. Voce aperta, non in questo pezzo.
- Collisione cross-entità: non verificata, non inclusa.

## Testing

Ogni voce ha un test mirato dove il comportamento è osservabile:
- C2: test che lo shutdown durante il backoff esce entro un tempo basso, non dopo `backoff`.
- C3: test che `Host` assente dia 400 senza `Location`.
- C4: test che `/setupx` non entri nel setup e `/setup/...` sì.
- C5: test password di 8 caratteri multibyte accettata solo se almeno 8 caratteri.
- C7: test che un ruolo mancante dia errore come prima e che la lista vuota non interroghi.
- C8: test che un body oltre il cap dia errore esplicito (server di test locale, nessuna rete).
- C1, C6: nessun test nuovo; verifica con il codice e con `cargo test` verde.

Definition of Done: `cargo test --workspace -- --test-threads=1` exit 0 verificato senza
pipe, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`.
Zero `unwrap`, `expect`, `panic!` introdotti in `src/`.

## Fuori scope di questo pezzo

- Copertura test in generale (pezzo 5).
- I piani separati elencati sopra.
