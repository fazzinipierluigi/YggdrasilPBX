# DECISIONS (ADR)

## ADR-0003 — Multi-tenancy MongoDB

- **Stato**: Decisa e confermata dall'utente. Non in discussione, solo documentata.
- **Decisione**: pattern database-per-tenant. Un database di controllo `yggdrasil_control`
  (tenant, utenti globali, licenze, versioni) più un database `tenant_{slug}` per ciascun
  tenant (configurazioni, CDR, log, agenti, credenziali, tutto il resto).
- **Motivazione**: elimina strutturalmente la classe di bug da "tenant leak" della versione
  PHP precedente (singolo DB + `tenant_id`), dove ogni query doveva ricordarsi il filtro.
- **Conseguenze**:
  - Connection pool per tenant (o gestione dinamica delle connessioni Mongo per database).
  - Provisioning di un nuovo tenant = creazione di un nuovo database + set di collezioni.
  - Migrazioni di schema vanno applicate per-tenant, non una volta sola.
- **Da definire in Fase 0** (dettagli di implementazione, non la scelta del pattern):
  - Uso di collezioni time-series MongoDB per il CDR.
  - Se il vector search per le Knowledge Base degli agenti richieda MongoDB Atlas o sia
    disponibile in modo sufficiente su MongoDB Community self-hosted (da verificare, non
    assumere Atlas come target di deploy).

## ADR-0001 — Build e distribuzione di Asterisk

- **Stato**: DECISA (validata dall'utente 2026-09-22, con correzioni).
- **Build**: Asterisk 22 LTS da sorgente, pjproject bundled di default (nessun flag speciale
  oltre `--with-jansson-bundled`), chan_sip già assente dal sorgente dalla 21 in poi (nessuna
  azione richiesta), selezione moduli non interattiva via `menuselect/menuselect --enable`
  mirata su `res_ari_*`/`res_pjsip_*`/`chan_pjsip`, dipendenze di sistema installate via
  `contrib/scripts/install_prereq install` invece di lista manuale.
- **Repo**: pubblico. Firma tramite `actions/attest-build-provenance` (nativo GitHub,
  gratuito su repo pubblico, zero gestione chiavi) per entrambi i binari `yggdrasil` e
  `asterisk`, oltre a `SHA256SUMS` come base di integrità.
- **Licenza**: MIT (vedi `LICENSE`).
- **Target**: **solo Linux**, nessun supporto macOS (nemmeno best-effort/dev-only — corregge
  §2 del kickoff, deciso dall'utente 2026-09-22). x86_64 tier-1; ARM64 da valutare
  (runner nativo GitHub vs `cross`), non bloccante per Fase 0.
- **Tag**: SEMVER **senza prefisso `v`** (es. `1.4.0`, corregge §8.1 del kickoff che
  proponeva `v*`). Stabili da `master` (`[0-9]+.[0-9]+.[0-9]+`), prerelease/canary da
  `develop` (`[0-9]+.[0-9]+.[0-9]+-canary.*`).
- **CI/CD**: matrice `{yggdrasil, asterisk}` × `{linux-x86_64}` (ARM64 da aggiungere in
  seguito). Gate bloccante `cargo fmt --check` + `cargo clippy -D warnings` +
  `cargo test --workspace` prima di pubblicare. Pubblicazione con
  `softprops/action-gh-release`. Scaffold in `.github/workflows/release.yml`.
- **Aperto** (non bloccante per Fase 0): whitelist esatta moduli menuselect, da definire
  quando si implementa `asterisk-build/`.
- **Correzione 2026-10-05** (packaging, pezzo 3): la firma è zipsign (ed25519), obbligatoria,
  ed è l'unica verificata dal codice (l'updater e `install.sh`). `actions/attest-build-provenance`
  resta come informazione supplementare, che nessun codice verifica. `SHA256SUMS` è un
  controllo di trasporto. La chiave privata è il secret dell'environment `release`; la
  pubblica sta in `packaging/release-signing.pub.b64`. Il gate della release è
  `cargo test --workspace -- --test-threads=1`. Il supporto dichiarato è Debian 12 x86_64: il
  tarball di Asterisk dipende dai soname di Debian 12. Motivo della correzione: ADR-0004 e il
  codice usavano già zipsign, e il testo originale ("zero gestione chiavi", solo
  attestazione) non corrispondeva a ciò che il codice verifica.
- **Correzione 2026-10-06** (packaging, pezzo 4): il supporto dichiarato è Linux x86_64 con
  systemd oppure OpenRC, non più solo Debian 12. I binari sono autonomi: `yggdrasil` e
  `yggdrasil-sign` sono statici (musl, `x86_64-unknown-linux-musl`); il tarball di Asterisk
  include glibc 2.36, il loader e tutte le librerie (93 pacchetti Debian 12, elencati in
  `LIBRARIES.txt`) e `asterisk` è un wrapper `sh` che avvia il binario con il loader incluso.
  `runtime-deps.txt` non esiste più e la release ha sei file. `install.sh` non installa
  pacchetti; MongoDB è un prerequisito esterno, indicato con un URI obbligatorio
  (`docs/mongodb.md`). Il test di installazione gira su una matrice di quattordici sistemi
  (`packaging/test/systems.txt`), anche nel workflow di release, che pubblica solo se tutti
  passano. Motivo: decisione dell'utente del 2026-10-06, per l'alta affidabilità (MongoDB su
  altre macchine, amministrato a parte) e per l'installazione su qualsiasi distribuzione.
  Conseguenze: le correzioni di sicurezza delle librerie incluse in Asterisk arrivano solo con
  una nuova release; su OpenRC il servizio non ha l'isolamento della unit systemd. Spec:
  `docs/superpowers/specs/2026-10-06-portable-install-design.md`.

## ADR-0002 — Sandboxing multi-linguaggio senza container

- **Stato**: DECISA (validata dall'utente 2026-09-22, con correzioni).
- **Target**: solo Linux, nessun supporto macOS (nemmeno dev-only/ridotto — corregge §2 del
  kickoff). La sezione macOS più sotto è storia della proposta, non più applicabile: nessun
  fallback macOS da implementare.
- **Python**: RustPython come default. Limite accettato consapevolmente: nessun supporto
  a estensioni C (niente numpy/pandas/librerie compilate) — scelto perché privo di FFI verso
  libc arbitraria, riduce superficie di sandboxing OS. Scartato pyo3/CPython embedded per
  script non fidati (subinterpreter non maturi come confine di sicurezza).
- **JavaScript**: rquickjs (bindings QuickJS-NG) come default, maturo e ampiamente adottato.
  `boa` (motore Rust puro) resta alternativa futura, oggi dichiarato "young" dagli stessi
  maintainer.
- **Sandboxing Linux (tier-1)**: composizione di tre primitive indipendenti per ogni
  esecuzione `muspell`: `landlock` (crate ufficiale, filesystem + rete per-porta TCP,
  unprivileged), `seccomp` (`seccompiler` o `extrasafe`, vieta `execve` di default,
  whitelist solo se grant concesso), `rlimit` (CPU/memoria/tempo/fd). Opzionale user
  namespace per isolamento mount/pid aggiuntivo. **Gap noto**: Landlock filtra rete solo
  per porta, non per host — grant "rete verso host X" richiede mediazione applicativa
  aggiuntiva (proxy/allowlist a livello di libreria HTTP dell'host).
- **macOS (dev-only)**: nessuna garanzia forte equivalente. Solo rlimit + permessi
  filesystem POSIX, eventualmente `sandbox-exec` come attenuazione best-effort non garantita
  nel tempo (deprecato da Apple) — segnalato esplicitamente, non silenziato.
- **Grant**: enum tipizzate esplicite risolte a default-deny prima dello spawn (pattern
  Deno): `NetworkGrant`, `FsGrant`, `ExecGrant`, `PbxApiGrant`, `SecretsGrant`,
  `ResourceLimits`. Chiamate telefoniche/binari esterni restano possibili come `ExecGrant`
  esplicito, non in conflitto col default-deny.
- **Scartate** come dipendenza diretta di sicurezza (troppo giovani/non verificate,
  solo riferimento di design): `hakoniwa`, `sandbox-rs`.

## ADR-0004 — Self-update sicuro

- **Stato**: DECISA (validata dall'utente 2026-09-22).
- **Composizione crate** (nessun crate end-to-end copre l'intero flusso): `self_update`
  (solo layer download/verify, backend GitHub, feature `checksums` + `signatures` via
  zipsign) + `self-replace` (rename atomico del binario `yggdrasil`) + `sd-notify`
  (ri-emissione READY=1/watchdog a systemd dopo re-exec).
- **Firma**: ogni release (`yggdrasil` e `asterisk`) firmata con zipsign (ed25519), chiave
  privata come secret CI, chiave pubblica compilata nel binario. Digest SHA-256 di GitHub
  usato solo come controllo di trasporto, mai come unica prova di autenticità. Update
  rifiutato sempre se la firma non verifica.
- **Rename atomico + re-exec**: staging in `/var/lib/yggdrasil/versions/<ver>/`, `fsync`,
  `rename()` intra-filesystem, poi symlink `current` ripuntato con un secondo `rename()`
  atomico. Per `yggdrasil`: `execve` di se stesso (`CommandExt::exec`) mantenendo lo stesso
  PID — evita che `systemd` (`KillMode=control-group`) uccida il sottoprocesso Asterisk ed
  evita di far scattare `Restart=`.
- **Draining**: update `yggdrasil` → drain applicativo (stop nuovo traffico, attesa fine
  chiamate/richieste in corso o timeout), Asterisk non toccato durante l'exec. Update
  `asterisk` → `core stop gracefully` via AMI/ARI, attesa uscita subprocess, swap symlink,
  respawn sulla nuova versione.
- **Rollback**: directory versionate + symlink `current`, mantenute ultime 2-3 versioni,
  rollback = repoint symlink + re-exec/respawn, nessun ri-download.
- **Rischi dichiarati**: orchestrazione drain→verify→rename→exec→rollback interamente
  custom (nessuna crate la fornisce); gestione/rotazione chiavi ed25519 a carico del
  progetto; locking anti-race per update concorrenti da implementare a mano; comportamento
  `rename()` su binario in esecuzione da validare con test su ext4/xfs/overlayfs.
- **Nota 2026-10-05**: nel codice la chiave pubblica di Asterisk sta in `platform_config`
  (scritta dal wizard dalla sezione `[asterisk]` del TOML) e quella di `yggdrasil` nei default
  di `install.sh`; "chiave pubblica compilata nel binario" resta l'opzione prevista per il
  self-update, non realizzata. Decisione dell'utente del 2026-10-05: il servizio può scrivere
  in `/var/lib/yggdrasil` per il self-update diretto, e `install.sh` vi opera solo come
  utente di servizio.
