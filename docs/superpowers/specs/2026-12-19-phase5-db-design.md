# Database negli script (Fase 5, pezzo 6) — spec

Data: 2026-12-19. Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`,
«Decisioni dell'utente» (4, 7), «Regole comuni» (rete in uscita, segreti, registro), «Uscita
della fase» (punto 5), «Pezzo 6 — Database negli script». Pezzo 1:
`2026-12-16-phase5-vault-design.md` (§7.1 tipo `database`: «`value` = URI di connessione
(`postgres://…`, `mysql://…`, `mssql://…`, `mongodb://…`) con le credenziali dentro; usato dal
pezzo 6»). Pezzo 4: `2026-12-17-phase5-muspell-js-design.md` (§9 protocollo, §12 API, §13.2
permessi, §15 rete e segreti, §18 limiti, §19 registro, §31 decisioni di sicurezza). Pezzo 5:
`2026-12-19-phase5-python-design.md` (§12 API Python, §16). ADR-0002 e ADR-0008 con gli addendum
«Pezzo 4b» e «Pezzo 5» (`docs/progress/DECISIONS.md`).

Le tre decisioni dell'utente di questo pezzo sono nella §6 e sono vincolanti. Le altre scelte che
le fonti non fissano sono del redattore, segnate **[scelta nostra]** e raccolte nella §32 nel
formato `N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

Il pezzo **non** cambia l'isolamento di `muspell` (Landlock, filtro seccomp `run`, `rlimit`),
non dà rete al processo dello script e non rende leggibile nessun segreto: i driver girano nel
server, come la rete HTTP degli script. Riepilogo:

| | Pezzo 6 |
|---|---|
| Branch | `feat/phase5-db` |
| ADR | addendum «Pezzo 6» ad ADR-0008 (§9) |
| Migrazioni | nessuna (`databases` è un campo nuovo facoltativo di `scripts`; la lista della piattaforma è un documento nuovo di `platform_config`) |
| Moduli RBAC | nessuno (28 moduli, 24 concedibili, seed 18 invariati) |
| `check-security` | controllo 19 invariato |
| Protocollo `muspell` | versione **2** (messaggi `db` e `db_reply`, §15) |
| Rotte v1 | **2** nuove della piattaforma (§25); `databases` nelle 7 del tenant |
| Prova | sezione nuova **f5f** (§30.2) |
| Task | ~10, il primo è la prova dei driver nel repository (§30.3) |

## 1. Perché

Il kickoff (§6.2) e l'uscita della fase (punto 5) chiedono che uno script interroghi un database
dell'azienda con le credenziali del portafoglio: «il chiamante è un cliente con un contratto
attivo?», «scrivi nel gestionale l'ora della chiamata», «leggi da MongoDB l'operatore assegnato a
questo numero». Oggi lo script raggiunge solo API HTTP; molti gestionali di piccole aziende
espongono solo il database. Il pezzo aggiunge una libreria `db` ai due linguaggi, mediata dal
server con le stesse regole della rete HTTP: il processo dello script non apre un socket e non
vede mai la stringa di connessione.

## 2. Obiettivi

1. Driver per **PostgreSQL**, **MySQL/MariaDB**, **SQL Server** e **MongoDB** nel processo del
   server, scelti per licenza (MIT/Apache), build statica musl, TLS con rustls e dimensione (§10).
2. Una libreria `db` uguale in JavaScript e in Python: `query`, `execute`, `batch` per SQL con
   **soli parametri posizionali**; `find`, `count`, `insert`, `update`, `delete` per MongoDB con
   filtri JSON (§16).
3. Credenziali dal portafoglio: un segreto di tipo `database` (stringa di connessione) citato da
   un permesso dello script; il valore resta nel server (§12, §13).
4. Rete verso il database solo con un permesso di rete esatto (schema del motore, host, porta) e
   la protezione SSRF del passo HTTP; reti private e locali chiuse finché la piattaforma non le
   ammette (§11, §14).
5. Limiti di righe, byte, tempo per operazione e per corsa, connessioni per corsa; nessun pool
   fra corse (§19).
6. Errori come eccezione `DbError` con un codice, senza stringa di connessione né credenziali
   (§20).
7. Ogni scrittura nell'audit del tenant; ogni operazione nel registro delle esecuzioni (§21,
   §22).
8. v1, pannello e TUI per i permessi dello script e per gli indirizzi ammessi dalla piattaforma
   (§25-§27); prova end-to-end f5f con i quattro motori (§30.2).
9. Una forma che i Tool Script della Fase 6 riusano senza cambiarla (§29).

## 3. Non obiettivi (questo pezzo)

- Transazioni interattive (`begin`/`commit` attraverso il codice dello script): c'è solo il
  `batch` atomico (§16.5).
- Aggregazioni MongoDB (`aggregate`), `findOneAndUpdate`, sostituzione di documenti, indici,
  comandi amministrativi; `mongodb+srv://` (§12.3).
- Procedure con più insiemi di risultati, cursori lato server, `LISTEN/NOTIFY`, `COPY`, flussi di
  righe oltre i limiti.
- Parametri binari (blob in ingresso); tipi geometrici e di intervallo resi come tipi propri
  (diventano testo, §17.1).
- Autenticazione integrata (Kerberos, NTLM, Azure AD), certificati client, connessione per socket
  Unix o istanza nominata di SQL Server (SQL Browser).
- Pool di connessioni fra corse diverse (decisione della scomposizione e dell'utente: una corsa,
  le sue connessioni).
- SQLite, Oracle, Redis e altri motori.
- Driver nel processo dello script o in un processo isolato a parte (§7, approcci scartati).

## 4. Anti-obiettivi

- Uno script che legge la stringa di connessione, la password o l'utente del database, anche
  attraverso un database che li rimanda in una riga o in un messaggio d'errore.
- Uno script che raggiunge il MongoDB del centralino, il loopback o una rete privata non ammessa
  dalla piattaforma, anche con un nome DNS che cambia risposta fra controllo e connessione o con
  un membro di replica set annunciato dal server remoto.
- Una scrittura nel database che non lascia traccia nell'audit del tenant.
- Una password che viaggia in chiaro verso un indirizzo pubblico.
- Una query che tiene il chiamante oltre il tempo del passo, o che porta in memoria del server
  più dei limiti dichiarati.
- Il testo di un errore del driver Rust (che può contenere host, utente od opzioni) nel registro,
  nel log o nello script.
- Un comportamento diverso fra debian-12 e alpine-3.22.

## 5. Stato attuale

- **Protocollo** (`crates/yggdrasil-sandbox/src/proto.rs`): `PROTOCOL_VERSION = 1`; `ServerMsg`
  (`Init`, `HttpReply`, `ExecReply`), `ChildMsg` (`Ready`, `Http`, `Exec`, `Log`, `Result`,
  `Error`, `Checked`), tutti con `deny_unknown_fields` e `Debug` scritto a mano senza dati;
  `ChildLimits { heap_mb, stack_kb, max_http, max_exec, max_log_lines }`; `ReplyError { code }`.
  Cornici di 4 byte di lunghezza (`u32` big-endian) più JSON, al più 1 MiB.
- **`muspell`**: `api.rs` (`Api` con `http`/`exchange`, `exec`/`exec_exchange`, `log` e i
  conteggi), `lib_api.rs` (prelude JavaScript), `py_api.rs` e `pylib/_muspell_prelude.py`
  (prelude Python). Nessuna rete: `socket` vietato da seccomp.
- **Server**: `flows/script_port.rs` (`ServerScripts::attempt`, `converse`: `init`, `ready`, poi
  un ciclo sui messaggi del figlio); `scripts/mediate.rs` (`Mediator`: §15.1 del pezzo 4, URL
  normalizzato, `NetworkGrant` esatto, credenziale, `send_script`, `mask_secrets` con ogni
  credenziale risolta nella corsa); `scripts/sandbox.rs` (`child_limits`); `scripts/limiter.rs`.
- **SSRF** (`webhooks/net.rs`): `classify` (classi `Forbidden`, `Internal`, `Public`;
  `V4_FORBIDDEN` con `0/8`, `127/8`, `169.254/16`, multicast, broadcast; `V4_INTERNAL` con RFC 1918,
  `100.64/10` e le reti di documentazione; IPv6 corrispondenti, IPv4 incorporati);
  `check_addresses` (tutti gli indirizzi ammessi, `insecure` se in chiaro verso un pubblico);
  `TenantResolver` (risolve e controlla dentro il risolutore di `reqwest`: niente *rebinding*);
  `OpenNetwork { network: Cidr, tenants }`: reti **solo** di classe `Internal` aperte dalla
  piattaforma (`set_webhook_networks` in `services/webhooks.rs`, documento `_id: "webhooks"` di
  `platform_config`, rotte `GET/PUT /api/v1/platform/webhook-networks`, audit
  `webhooks.networks.set`, scheda della pagina Sicurezza della piattaforma e della TUI). Il
  loopback e il link-local sono `Forbidden`: **oggi nessuna via li apre**.
- **Portafoglio** (`yggdrasil-vault`): `SecretKind::{Token, Basic, Database}` esiste già
  (`store.rs`, codice `database`, etichetta «Database»); `Vault::resolve` restituisce
  `SecretValue { kind, username, value: Zeroizing<String> }`. Per `database` il servizio
  (`services/vault.rs::validate_value`) controlla solo lunghezza (1-8192 byte) e caratteri di
  controllo, **non** la forma dell'URI. `services/scripts.rs` rifiuta oggi un segreto `database`
  in un `CredentialGrant` («una credenziale di tipo «database» non si usa in uno script»).
- **Permessi** (`yggdrasil-wire/src/scripts.rs`): `Scheme::{Https, Http}`, `NetworkGrant { host,
  scheme, port }`, `CredentialGrant { name, secret_id, mode, hosts }`. `heimdall::scripts::Script`
  con `network`, `credentials`, `exec`.
- **Registro** (`heimdall/src/runs.rs`): `ScriptRecord { id, name, revision, language, sha,
  http, exec, logs, error }`, conservazione 7 giorni (`RETENTION`).
- **Audit** (`services/audit.rs`): `AuditEntry { at, user, action, subject }`, `record` (errore →
  l'azione non va fatta), attori speciali `applicazione:<id>`, `personale:<…>`.
- **Driver e TLS nel grafo**: `mongodb` **3.9.1** (feature predefinite: `rustls-tls` con `ring`,
  `dns-resolver` con hickory; ha la feature `socks5-proxy`, spenta); `rustls` 0.23.45 con
  `aws-lc-rs` (provider installato in `tls.rs`) e `ring`; `rust_decimal` 1.43 nella cache.
  Nessun crate per PostgreSQL, MySQL o SQL Server.
- **Dimensioni**: tarball del 19 dicembre con Python 100 462 705 byte (spec del pezzo 5, §25);
  `yggdrasil` non ridotto con `strip` 323 595 320 byte (tarball delle 09:14); `muspell` col suo
  budget di 36 MiB (`container-build-release.sh`).
- **Prove**: `install-test.sh` avvia sulla rete del test i container SIPp e un MongoDB
  (`--network-alias mongodb`); sezioni fino a f5e; prima lettera libera **f5f**.

## 6. Decisioni dell'utente (2026-12-19)

Raccolte con domande a scelta durante la stesura; l'utente ha scelto ogni volta l'opzione
raccomandata.

1. **Lettura e scrittura.** Gli script leggono e scrivono: `INSERT`, `UPDATE`, `DELETE` in SQL,
   inserimenti, aggiornamenti e cancellazioni in MongoDB. **Ogni scrittura va nell'audit** del
   tenant (§21).
2. **Basta la configurazione del tenant.** Nessun permesso della piattaforma come `ExecGrant`:
   lo script cita un segreto del portafoglio di tipo «stringa di connessione a database»
   (`database`) con un permesso di database, deciso da chi ha `Scripts: Scrittura` e
   `Vault: Scrittura` (§13.3).
3. **Reti private e locali chiuse per impostazione.** RFC 1918, loopback, link-local e il MongoDB
   del centralino non si raggiungono, con le stesse regole SSRF del passo HTTP.
   **L'amministratore della piattaforma ammette host o reti precise** (§14). Il MongoDB del
   centralino resta escluso anche da un'ammissione (§11.5).

Decisioni precedenti che restano vincolanti:

- **Senza Landlock e seccomp gli script non girano** (ADR-0008, conferma 2026-12-18): nessuna
  operazione `db` senza un `muspell` isolato (la libreria esiste solo dentro una corsa).
- **Uno script non legge mai il valore di un segreto** (ADR-0008, conferma 2026-12-18): la stringa
  di connessione resta nel server, e il server **media** la connessione al database; `muspell` non
  ha rete. Ne seguono l'architettura (§7) e la maschera dei risultati (§20.3).

## 7. Dove girano i driver

Tre approcci, valutati contro i vincoli della §6.

**A. Driver nel server, operazione mediata per messaggio (raccomandato).** `muspell` manda una
cornice `db` con nome del permesso, SQL e parametri; il server apre (alla prima operazione della
corsa) la connessione con la stringa del portafoglio, esegue, converte e maschera il risultato e
risponde con `db_reply`. È la forma della rete HTTP degli script (ADR-0008, §15 del pezzo 4).
- Pro: nessun cambio dell'isolamento; il segreto non esce dal server; SSRF, maschera, registro e
  audit in un punto solo; i driver async stanno nel runtime tokio che c'è già; i Tool Script della
  Fase 6 lo riusano.
- Contro: i driver e i loro parser girano nel processo del server, che ha la chiave maestra; un
  server di database ostile parla con codice del server (difesa: limiti di byte sul flusso dove
  il flusso è nostro, tempi, §11.4, §19).

**B. Driver in un processo isolato a parte (`muspell db`), con la connessione aperta dal
server.** Il server controlla gli indirizzi, apre il socket TCP e lo passa al figlio, che fa TLS
e protocollo senza `socket`/`connect`.
- Pro: un errore di memoria in un driver resta in un processo senza file né rete.
- Contro: il figlio riceve la stringa di connessione (non lo script, ma un processo dello stesso
  utente); il driver MongoDB non accetta un flusso già aperto e scopre da sé i membri del replica
  set; i driver async vogliono tokio nel figlio e il filtro seccomp andrebbe riscritto per un
  terzo profilo; i driver finirebbero in `muspell` (budget di 36 MiB, avvio). Nel backlog (§33)
  come irrobustimento.

**C. Rete diretta per lo script verso l'host del database.** Scartato: contro ADR-0008 (seccomp
vieta `socket`, Landlock filtra solo porte e non su debian-12) e contro la decisione sui segreti
(lo script dovrebbe conoscere la password).

**Scelta: A** **[scelta nostra]** (Ruling 1).

## 8. Dove sta il codice

| Crate | Contenuto |
|---|---|
| `yggdrasil-sandbox` | `proto.rs`: `PROTOCOL_VERSION = 2`; `ChildMsg::Db`, `ServerMsg::DbReply`, `DbRequest` (per operazione), `DbResponse`, `DbReplyError`; `Init.db_grants`; `ChildLimits.max_db`. |
| `muspell` | `api.rs`: `Api::db` con conteggio e attesa sincrona della risposta (come `http`); `lib_api.rs`: oggetto `db` e classe `DbError` nel prelude JavaScript; `py_api.rs` e `pylib/_muspell_prelude.py`: `db` e `DbError` in Python. Nessuna dipendenza nuova. |
| `yggdrasil-wire` | `scripts.rs`: `Scheme::{Postgres, Mysql, Mssql, Mongodb}`, `DatabaseGrant`, `Script.databases`; `security.rs`: `ScriptDbNetworkRow`. |
| `yggdrasil-heimdall` | `scripts.rs`: campo `databases`; `limits.rs`: costanti della §19; `runs.rs`: `ScriptDbRecord`, `ScriptRecord.db`; `ports.rs`: `ScriptRun.origin` (§21.2). |
| `yggdrasil-vault` | nessun cambio di forma; `SecretKind::Database` esiste. |
| `yggdrasil-server` | `scripts/db/` nuovo: `mod.rs` (`DbMediator`, una per corsa), `uri.rs` (stringhe di connessione, §12), `connect.rs` (connettore controllato e ponte SOCKS5 locale, §11), `pg.rs`, `mysql.rs`, `mssql.rs`, `mongo.rs` (un modulo per motore), `value.rs` (tipi, §17), `audit.rs` (§21); `flows/script_port.rs` (ramo `Db` in `converse`, `init.db_grants`); `services/scripts.rs` (validazione di `databases`, `problems`); `services/vault.rs` (forma dell'URI per `database`); `services/script_db_networks.rs` nuovo (lista della piattaforma, §14); `api_v1/scripts.rs`, `api_v1/platform_scripts.rs`, `ui_scripts.rs`, `ui_security.rs`, `tui_channel/`; `FlowSecretReferences` legge anche `databases`. |
| `yggdrasil-ui`, `yggdrasil-tui` | scheda «Permessi» con la riga «Database»; schemi dei motori nella rete; riquadro «Libreria» con `db`; registro con le voci `db`; scheda della piattaforma «Database degli script». |
| `packaging` | budget del tarball, licenze dei crate nuovi in `THIRD-PARTY.md`, container dei database in `install-test.sh`, sezione f5f. |

## 9. ADR-0008, addendum «Pezzo 6 — Database negli script»

Testo da aggiungere a `docs/progress/DECISIONS.md` nel primo task del piano.

- **Stato**: DECISA (2026-12-19, Fase 5, pezzo 6; decisioni dell'utente del 2026-12-19: lettura e
  scrittura con audit, basta il tenant, reti private e locali chiuse salvo ammissione della
  piattaforma; il resto sono scelte del progettista).
- **Contesto**: la scomposizione chiede driver per quattro motori ai due linguaggi, con le
  credenziali del portafoglio e un permesso di rete. ADR-0008 vieta la rete nel processo dello
  script e la lettura dei segreti.
- **Decisione**:
  - **Driver nel server**: `tokio-postgres` (PostgreSQL), `mysql_async` (MySQL/MariaDB),
    `tiberius` (SQL Server), `mongodb` già nel grafo (MongoDB). Lo script manda un messaggio
    `db`, il server esegue e risponde; il processo dello script resta senza rete.
  - **Connessione controllata**: ogni connessione verso il database passa per lo stesso
    controllo degli indirizzi dei webhook e del passo HTTP (`classify`, `check_addresses`) e va
    solo agli indirizzi controllati (nessuna seconda risoluzione del nome): flusso consegnato al
    driver (PostgreSQL, SQL Server), indirizzo letterale con nome TLS imposto (MySQL), ponte
    SOCKS5 locale per ogni connessione del driver MongoDB, membri del replica set compresi.
  - **TLS obbligatorio verso gli indirizzi pubblici** con verifica del certificato e del nome;
    in chiaro solo verso indirizzi interni o locali ammessi.
  - **MongoDB del centralino sempre escluso**, anche quando la sua rete è ammessa.
  - **Ammissione della piattaforma** per indirizzi interni, loopback e link-local, solo per i
    database, con porte esplicite e tenant.
  - **`query` in sola lettura** applicata dal motore; le scritture passano da `execute`, `batch`
    e dalle scritture MongoDB, e ognuna è nell'audit **prima** di eseguirla.
  - **Nessun pool fra corse**: al più una connessione per permesso, chiusa a fine corsa.
- **Conseguenze**: i parser di quattro protocolli girano nel processo del server; il tarball
  cresce (budget nella §28); `mongodb` attiva `socks5-proxy`; il protocollo di `muspell` passa
  alla versione 2.
- **Scartate**: driver in `muspell` o in un processo `muspell db` (§7, B: segreto in un figlio,
  MongoDB senza flusso iniettabile, terzo profilo seccomp); rete diretta per lo script (§7, C);
  `sqlx` per PostgreSQL e MySQL (§10.2: nessun modo di consegnargli il flusso né di separare
  indirizzo e nome TLS); un permesso della piattaforma per ogni database (decisione 2 dell'utente);
  transazioni interattive (§16.5).

## 10. Crate per motore

### 10.1 Criteri

1. **Licenza** MIT o Apache-2.0 (o equivalenti permissive: BSD, ISC, Zlib) per il crate e per il
   suo grafo nuovo; nessuna copyleft nuova (le LGPL di `malachite` restano l'unica eccezione,
   decisa nel pezzo 5).
2. **musl statico**: nessuna libreria C nuova oltre `aws-lc-sys` e `ring`, già compilati; niente
   OpenSSL, niente `native-tls`, niente `zlib` di sistema.
3. **TLS con rustls** 0.23 e possibilmente lo stesso albero già presente (nessuna seconda major di
   `rustls` o `tokio-rustls`).
4. **Controllo della connessione** (§11): il driver accetta un flusso già aperto, oppure un
   indirizzo separato dal nome TLS, oppure un proxy.
5. **Dimensione**: crescita del tarball entro il budget della §28.
6. **Manutenzione** e diffusione.

### 10.2 Confronto

| Motore | Candidato | Licenza | Controllo della connessione | Note |
|---|---|---|---|---|
| PostgreSQL | **`tokio-postgres`** (+ `postgres-types`) | MIT o Apache-2.0 | `Config::connect_raw(stream, tls)`: flusso nostro; `CancelToken::cancel_query_raw` con un flusso nostro | Maturo; TLS con un adattatore `MakeTlsConnect` scritto da noi sopra `tokio-rustls` (~100 righe), così niente crate di TLS in più |
| PostgreSQL, MySQL | `sqlx` (`postgres`, `mysql`) | MIT o Apache-2.0 | nessuno: risolve e si connette da sé, `host` vale sia per la connessione sia per il nome TLS | Un crate per due motori, ma senza il controllo della §11 la regola anti-*rebinding* cade; grafo più grande (`sqlx-core`, macro); **scartato** |
| MySQL/MariaDB | **`mysql_async`** (+ `mysql_common`) | MIT o Apache-2.0 | indirizzo IP letterale più `SslOpts::with_danger_tls_hostname_override(nome)` (0.37.1): nessuna risoluzione del driver, verifica TLS sul nome vero | Feature da ridurre (niente `flate2/zlib` C, solo rustls): il Task 1 fissa l'insieme |
| SQL Server | **`tiberius`** 0.13 | MIT o Apache-2.0 | `Client::connect(config, stream)`: flusso nostro (con `compat_write()`); il reindirizzamento (`Routing`) lo decide chi chiama | Unico driver puro Rust maturo; feature `rustls` senza le predefinite (`native-tls`); manutenzione lenta: rischio annotato (§33) |
| MongoDB | **`mongodb`** 3.9.1 (già nel grafo) | Apache-2.0 | feature **`socks5-proxy`**: ogni connessione del driver (anche ai membri scoperti) passa da un proxy; il nome TLS resta quello vero | Feature nuova sulla dipendenza del workspace, innocua per `yggdrasil-db` che non la usa; porta `fast-socks5` (MIT) |

**Scelta**: `tokio-postgres`, `mysql_async`, `tiberius`, `mongodb` con `socks5-proxy`
**[scelta nostra]** (Ruling 2). Versioni fissate dal Task 1 con `cargo info`, con
`default-features = false` e le sole feature necessarie; il Task 1 controlla licenze (anche
transitive), compilazione musl nel container della release, numero di major di `rustls` e
`tokio-rustls` nel grafo, dimensione.

### 10.3 TLS

- Un solo `CryptoProvider`: quello installato dal server (`aws_lc_rs` in `tls.rs`). Dove il
  driver prende un `rustls::ClientConfig` (adattatore PostgreSQL, `tiberius` se lo consente)
  si costruisce con le radici della piattaforma usate dai webhook; `mysql_async` e `mongodb`
  costruiscono la propria configurazione: il Task 1 verifica che usino le radici del sistema (o
  le radici integrate di `webpki-roots`) e annota la differenza.
- Una seconda major di `rustls` portata da `tiberius` si accetta solo se il Task 1 la misura
  entro il budget; altrimenti si apre la decisione nel piano (unico punto che può cambiare il
  driver di SQL Server).

### 10.4 Dimensione

I driver vanno in `yggdrasil`, non in `muspell`: il budget di 36 MiB di `muspell` non cambia
(la libreria `db` aggiunge poche centinaia di righe). Il Task 1 misura la crescita di `yggdrasil`
e del tarball; il budget è nella §28.

## 11. Connessione controllata

### 11.1 Regola

Ogni connessione TCP verso un database:

1. nasce da un host e una porta presi dalla stringa di connessione (§12) e coperti da un
   permesso di rete dello script con lo schema del motore (§13.1) e dal permesso di database
   (§13.2); altrimenti `not_granted`;
2. risolve il nome **una volta**, nel server, e controlla **tutti** gli indirizzi con
   `classify` e la lista d'ammissione (§11.2); uno solo non ammesso → `blocked`;
3. si apre solo verso un indirizzo controllato, con il tempo di connessione (3 s, dentro il tempo
   dell'operazione);
4. passa al driver in una delle forme della §11.3, mai come nome da risolvere di nuovo.

### 11.2 Ammissione di un indirizzo per un database

`db_admission(ip, port, tenant)`, accanto ad `admission` di `webhooks/net.rs`:

| Classe (`classify`) | Ammesso se | In chiaro |
|---|---|---|
| `Public` | sempre | no: TLS obbligatorio (`insecure`) |
| `Internal` | in una rete aperta per il tenant dai webhook (`OpenNetwork`, stesse regole del passo HTTP) **oppure** in una voce della lista dei database (§14) che comprende `ip` e `port` | sì |
| `Forbidden` di loopback (`127.0.0.0/8`, `::1`) o link-local (`169.254.0.0/16`, `fe80::/10`) | solo in una voce della lista dei database che comprende `ip` e `port` | sì |
| ogni altro `Forbidden` (`0.0.0.0/8`, `::`, multicast, broadcast, Teredo, NAT64 locale) | mai | — |
| un indirizzo e una porta del MongoDB del centralino (§11.5) | **mai** | — |

Le reti aperte dei webhook valgono anche per i database (decisione 3: «le stesse regole SSRF del
passo HTTP») **[scelta nostra]** (Ruling 5); la lista dei database aggiunge ammissioni **solo**
per i database e sempre con le porte, così aprire il loopback a MySQL non apre il loopback a
HTTP.

### 11.3 Forme per motore

| Motore | Forma | Dettaglio |
|---|---|---|
| PostgreSQL | **flusso nostro** | `TcpStream` aperto verso l'indirizzo controllato, avvolto in un contatore di byte (§11.4), consegnato a `Config::connect_raw`; il nome per TLS (SNI e verifica) è l'host della stringa. L'annullamento allo scadere del tempo usa `cancel_query_raw` con un secondo flusso aperto allo stesso modo. Più host nella stringa (`host=a,b`): rifiutato (§12.2). |
| SQL Server | **flusso nostro** | Come PostgreSQL, consegnato a `tiberius::Client::connect`. Un `Routing { host, port }` (reindirizzamento di Azure SQL) si segue **una volta** solo se il nuovo host è coperto dal permesso e passa il controllo; altrimenti `not_granted`/`blocked`. |
| MySQL/MariaDB | **indirizzo letterale** | `OptsBuilder::ip_or_hostname(<ip controllato>)` e `SslOpts::with_danger_tls_hostname_override(Some(<host>))`: il driver non risolve nulla e verifica il certificato sul nome vero. Il contatore di byte non è possibile (il driver apre il socket): limite dichiarato (§11.4). |
| MongoDB | **ponte SOCKS5 locale** | Il server tiene un ascoltatore su `127.0.0.1` (porta effimera) che parla SOCKS5 con utente e password **casuali per corsa** (32 byte); `ClientOptions::socks5_proxy` li usa. Per ogni richiesta `CONNECT host:porta` del driver il ponte controlla host e porta contro il permesso della corsa e la §11.2, risolve, apre verso l'indirizzo controllato e copia i byte contando (§11.4). **Nessuna scoperta del replica set**: un client del driver per ogni host della stringa, in connessione diretta (topologia `Single`, il driver non aggiunge mai i membri annunciati). Nessun membro annunciato viene contattato; si raggiungono solo gli host della stringa. Il driver aprirebbe un membro annunciato `….sock` come socket Unix, **fuori** dal ponte, e migliaia di membri annunciati come migliaia di monitor: con la connessione diretta nessuno dei due casi apre nulla. Scritture, e letture con la `readPreference` predefinita, vanno al primo host elencato che si dichiara primario scrivibile (`hello`); nessun primario fra gli host della stringa → `network` con il motivo. Una `readPreference` che ammette i secondari, senza primario, legge dal primo host che risponde. Il TLS resta fra driver e database, con il nome vero. |

Il ponte non dà privilegi a un processo locale che lo trovasse: senza le credenziali della corsa
rifiuta, e con esse ammetterebbe solo ciò che il permesso del tenant già ammette **[scelta
nostra]** (Ruling 4). È un ascoltatore unico per il server, creato al primo uso; le credenziali
scadono a fine corsa. Il ponte tiene al più 64 saluti in corso insieme. Il mediatore risolve gli
host della stringa una volta, **solo per il controllo** (l'errore anticipato e il piano TLS);
la connessione che si apre la risolve e la controlla il ponte, a ogni `CONNECT`. Il Task 1 prova le quattro forme; se una non regge, il piano lo dice
prima del Task 2 e la spec si corregge.

### 11.4 Contatore di byte

Sui flussi nostri (PostgreSQL, SQL Server, ponte MongoDB) un involucro conta i byte ricevuti
**per operazione** e chiude la connessione oltre **4 MiB** (`MAX_DB_WIRE_BYTES`): un server ostile
non porta in memoria del server una riga da 1 GiB prima del controllo delle righe e dei byte
della risposta (§19). Per MySQL il limite viene da `mysql_async` se espone un tetto della
dimensione dei pacchetti (il Task 1 lo cerca); altrimenti resta un limite noto (§33, approccio B).

Per MongoDB il conto dei byte non basta da solo a limitare la memoria. Il driver riserva il buffer
di ogni messaggio dalla lunghezza dell'header (`vec![0u8; length]`), prima di leggerlo, con un
tetto che dichiara il server remoto (`maxMessageSizeBytes` dell'`hello`, fino a 2³¹−1; 48 MB se
assente). Per questo:

- **in chiaro** il ponte legge l'header di ogni risposta e chiude il conto dell'operazione (e
  ogni tunnel della corsa, `network`) prima che arrivi al driver se il messaggio supera 48 MiB
  o quanto resta del conto. La memoria di un'operazione resta sotto il conto: nessun messaggio
  più grande di quanto l'operazione può ancora ricevere;
- **con il TLS** il ponte non vede gli header. **Rischio residuo**, senza patch al driver:
  - Un server ostile dichiara 2 GiB e manda un header da 2 GiB. Il driver riserva 2 GiB di
    memoria virtuale azzerata, mai toccata, e il contatore chiude dopo 4 MiB. Le pagine si
    impegnano solo al tocco (misura: `vec![0u8; 2 GiB]`, RSS invariato con glibc e con musl).
  - La riserva fallisce, e Rust chiude l'intero processo (`abort`), solo dove il kernel rifiuta
    lo spazio virtuale. Succede con `vm.overcommit_memory=2`, con la modalità predefinita 0 su
    un host con RAM più swap sotto i 2 GiB, e con un `RLIMIT_AS` basso. Misura: con
    `ulimit -v` a 1 GiB il programma di prova termina con `memory allocation … failed`, codice
    134.
  - Un database configurato da un tenant può quindi spegnere il centralino solo su host con
    overcommit stretto. Rimedio nel backlog (§33).

### 11.5 MongoDB del centralino

All'avvio (e quando cambia la configurazione) il server ricava dall'URI di MongoDB
(`MONGODB_URI` o `config.toml`, come `check::mongodb_uri` in `main.rs`) gli host e le porte,
risolve i nomi e tiene l'insieme `own_mongo: Vec<(IpAddr, u16)>`, ricalcolato ogni 5 minuti. Ogni
connessione di database verso una coppia dell'insieme è `blocked`, **qualunque** ammissione ci
sia; la lista della piattaforma rifiuta al salvataggio una voce che comprende una di quelle
coppie (§14).

Il MongoDB del centralino sul loopback, su `0.0.0.0` o su un indirizzo di questo host chiude la
sua porta su **ogni** indirizzo dell'host (tutto `127.0.0.0/8`, `::1`, gli IP delle interfacce
e le rotte locali): `mongod` in ascolto su `0.0.0.0` risponde da ognuno. Un MongoDB del
centralino per socket Unix **non** è al sicuro per il solo fatto che gli script non aprono
socket Unix (§3): `mongod` ascolta di norma anche su TCP sul loopback. Un URI per socket conta
quindi come `127.0.0.1` sulla porta predefinita 27017, con la stessa regola: la 27017 è chiusa
su ogni indirizzo dell'host, alla connessione e al salvataggio della lista (§14), che rifiuta
una voce che comprende un indirizzo dell'host su quella porta **[correzione del Task 6]**.

Limiti dichiarati (revisione finale): i membri del replica set del centralino che l'URI non
elenca non sono in `own_mongo`, quindi l'URI del centralino deve elencarli tutti (un'ammissione
dell'amministratore che copre un membro non elencato lo raggiunge, senza credenziali); un MongoDB
del centralino per socket Unix con una porta TCP diversa dalla 27017 e le rotte locali IPv6 più
larghe di un host non sono coperti.

## 12. Stringa di connessione

### 12.1 Forma

Valore di un segreto `database` (pezzo 1, §7.1). Il server la legge **solo** con un parser suo
(`scripts/db/uri.rs`, parser scritto sopra `percent-encoding`, già dipendenza del server: `url`
non è una dipendenza diretta del server e non legge la lista di host di MongoDB) e costruisce la
configurazione del driver campo per campo: la stringa non arriva mai al driver così com'è
**[scelta nostra]** (Ruling 6). Un host che `inet_aton` leggerebbe come IPv4 (`127.1`,
`2130706433`, `0x7f.0.0.1`, `0177.0.0.1`) è rifiutato, qui e nei permessi di rete.

| Motore | Schema | Porta predefinita | Esempio |
|---|---|---|---|
| PostgreSQL | `postgres://`, `postgresql://` | 5432 | `postgres://crm:pw@db.example.com/crm?sslmode=verify-full` |
| MySQL/MariaDB | `mysql://`, `mariadb://` | 3306 | `mysql://crm:pw@10.0.0.5/gestionale` |
| SQL Server | `mssql://`, `sqlserver://` | 1433 | `mssql://sa:pw@sql.example.com/vendite?encrypt=true` |
| MongoDB | `mongodb://` | 27017 | `mongodb://app:pw@m1.example.com,m2.example.com/crm?replicaSet=rs0&tls=true` |

- Utente e password percent-encoded nell'URI; il database è il percorso (obbligatorio per
  MongoDB, facoltativo altrove).
- Un solo host, salvo MongoDB (al più 10). IPv6 tra parentesi quadre.

### 12.2 Opzioni ammesse

Ogni opzione non in tabella, o con un valore non in tabella, rende la stringa **non valida**
(`invalid_secret`); niente opzioni ignorate in silenzio.

| Motore | Opzioni |
|---|---|
| PostgreSQL | `sslmode` (`disable`, `prefer`, `require`, `verify-ca`, `verify-full`), `application_name` |
| MySQL/MariaDB | `ssl-mode` (`disabled`, `preferred`, `required`, `verify_ca`, `verify_identity`) |
| SQL Server | `encrypt` (`true`, `false`), `trust_server_certificate` (`true`, `false`) |
| MongoDB | `tls` (`true`, `false`), `tlsAllowInvalidCertificates` (`true`, `false`), `authSource`, `authMechanism` (`SCRAM-SHA-1`, `SCRAM-SHA-256`), `replicaSet`, `directConnection`, `readPreference`, `appName` |

Rifiutati in particolare: `mongodb+srv://` (la risoluzione SRV e TXT porta host e opzioni scelti
dal DNS; nel backlog), `host` multipli e `hostaddr` di PostgreSQL, `instance` di SQL Server,
socket Unix, certificati client e file di radici (nessun file), opzioni di proxy.

### 12.3 TLS in pratica

Il server decide la modalità effettiva dalla stringa **e** dalla classe dell'indirizzo:

- verso un indirizzo **pubblico**: TLS con verifica di certificato e nome, sempre. Una stringa
  che chiede meno (`sslmode=disable|prefer|require|verify-ca`, `ssl-mode` sotto
  `verify_identity`, `encrypt=false`, `trust_server_certificate=true`, `tls=false`,
  `tlsAllowInvalidCertificates=true`) → `insecure` a tempo di esecuzione, prima di mandare un
  byte (le credenziali non partono mai in chiaro né verso un certificato non verificato);
- verso un indirizzo **interno o locale ammesso**: vale la stringa (un database in LAN con
  certificato autofirmato o senza TLS è la norma). `prefer`/`preferred` diventano «TLS se il
  server lo offre», come nei driver.
- **SQL Server** (Ruling del Task 9): tiberius non sa verificare la catena senza verificare anche
  il nome, e `trust_cert()` (nessuna verifica) è vietato. Con TLS la verifica è quindi sempre
  completa, catena e nome dell'host vero: `trust_server_certificate=true` diventa verifica
  completa anche verso un interno (la stringa di SQL Server non sa chiedere la sola catena, alla
  `verify-ca`: ammette solo `encrypt` e `trust_server_certificate`, §12.2). Un SQL Server in
  LAN con certificato autofirmato si raggiunge solo con `encrypt=false` (in chiaro), ammesso solo
  verso un indirizzo interno o locale. La guida dell'operatore lo dirà accanto agli esempi di
  stringa. Poiché oggi non esiste una guida dell'operatore, la nota (con il limite di `money`,
  §17.1, e quello di §11.5 sui membri del replica set) è nel backlog del sito docsify della Fase
  11 (§33): `VerifyCa` e `trust_server_certificate` danno verifica completa; autofirmato in LAN
  solo con `encrypt=false` verso indirizzi interni; `money` esatto fino a ±2⁵⁰/10⁴.

### 12.4 Validazione nel portafoglio

`services/vault.rs::validate_value` per `SecretKind::Database` aggiunge il parser della §12.1:
creazione e sostituzione di un valore non valido → 422 `field: "value"` con un messaggio che
**non** ripete il valore («schema non supportato», «opzione non ammessa: `sslmode`»: il nome
dell'opzione sì, il valore no) **[scelta nostra]** (Ruling 7). I segreti `database` già salvati
e non validi restano; uno script che li usa ha il problema `db_secret_invalid:<nome>` e a tempo
di esecuzione riceve `invalid_secret`.

`value_hint` di un segreto `database` **[scelta nostra]**: mai dalla stringa grezza (gli ultimi 4
caratteri possono essere la password o l'utente quando l'host è corto). Si costruisce dalla
stringa letta: schema canonico del motore, `…@` se c'è un utente, primo host (al più gli ultimi 40
caratteri), `,…` se ce ne sono altri: `postgres://…@db.example`. Mai utente, password, porta,
database né opzioni; vuoto se la stringa non si legge. Un indizio salvato nella forma di prima non
si mostra (vuoto nelle risposte).

## 13. Permessi dello script

### 13.1 Rete

`NetworkGrant.scheme` aggiunge **`postgres`**, **`mysql`**, **`mssql`**, **`mongodb`** (MariaDB
usa `mysql`); `port` predefinita per schema (§12.1). Stesse regole: host esatto in minuscolo, IP
letterale non in una classe vietata (al salvataggio un loopback o link-local è ammesso solo se la
lista dei database lo ammette per il tenant con quella porta), al più 10 permessi di rete in
tutto. `scripts/mediate.rs` non cambia: una richiesta `http` verso un permesso di schema diverso
da `https`/`http` non trova corrispondenza (`not_granted`).

### 13.2 Database

```json
{ "network": [ { "host": "db.example.com", "scheme": "postgres", "port": 5432 } ],
  "databases": [ { "name": "crm", "secret_id": "6760…", "hosts": ["db.example.com"] } ] }
```

- **`DatabaseGrant`**: `name` (identificatore con cui lo script lo cita, unico fra i permessi di
  database dello script), `secret_id` (segreto del tenant di tipo `database`), `hosts` (1-10 host,
  ognuno presente in `network` con lo schema del motore della stringa).
- Al più **4** permessi di database per script.
- Lo script cita **il nome del permesso**, mai l'id del segreto (come `credential` di `http`).
- Il motore lo dice lo schema della stringa: non è un campo del permesso.

### 13.3 Chi cambia cosa

Come le credenziali (§13.3 del pezzo 4), per la decisione 2 dell'utente:

- aggiungere, togliere o cambiare un permesso di database (`secret_id`, `hosts`) e togliere un
  host di `network` citato da un permesso di database: **`Scripts: Scrittura` e
  `Vault: Scrittura`**; senza: 403 in v1, pannello e TUI;
- cambiare il codice non lo chiede (il codice non vede la stringa e non sceglie l'host);
- `Vault: Elenco` per vedere i segreti `database` nel selettore.

Nessun permesso della piattaforma per il database in sé (decisione 2); la piattaforma decide solo
gli indirizzi non pubblici (§14).

### 13.4 Validazione al salvataggio

- Forma e limiti → 422 con `field`/`rows` (`databases.0.hosts`).
- `secret_id` esistente, di tipo `database`, con stringa valida (§12): il servizio la risolve con
  `Vault::resolve` (valore in `Zeroizing`, mai nel log) e controlla che **ogni** host della
  stringa con la sua porta sia in `hosts` e in `network` con lo schema giusto. Altrimenti 422
  `field: "databases.N.hosts"` «un host della stringa di connessione non è fra gli host del
  permesso» (senza dire quale: l'host fa parte del valore del segreto) **[scelta nostra]**
  (Ruling 8).
- MongoDB non scopre i membri del replica set (§11.3): un membro annunciato dal server ma assente
  dalla stringa non si contatta mai, quindi nessun rifiuto da registrare. Le scritture vogliono il
  primario fra gli host della stringa; la UI consiglia di elencare tutti i membri.
- Una sostituzione del valore del segreto dopo il salvataggio non tocca lo script: il dettaglio
  mostra `db_host_not_granted:<nome>` se un host non è più coperto, e la corsa riceve
  `not_granted`.

### 13.5 Problemi del dettaglio

Nuovi valori di `problems`: `db_secret_missing:<nome>`, `db_secret_invalid:<nome>`,
`db_host_not_granted:<nome>`.

## 14. Indirizzi ammessi dalla piattaforma

### 14.1 Forma

Una lista di piattaforma, **solo per i database degli script**, nel documento
`_id: "script_db_networks"` di `platform_config` (accanto a `_id: "webhooks"`):

```json
{ "networks": [ { "network": "127.0.0.1/32", "ports": [3306], "tenants": ["acme"] },
                { "network": "10.20.0.0/24", "ports": [5432, 1433], "tenants": null } ] }
```

- `network`: `Cidr` (lo stesso tipo di `OpenNetwork`) tutto in classe `Internal`, oppure tutto
  nel loopback o nel link-local; mai pubblico (già raggiungibile), mai gli altri `Forbidden`.
- `ports`: 1-10 porte, **obbligatorie** (un'ammissione locale senza porta aprirebbe ARI, AMI,
  il pannello) **[scelta nostra]** (Ruling 5).
- `tenants`: slug esistenti o `null` per tutti (come `OpenNetwork`).
- Al più 50 voci; una voce che comprende una coppia di `own_mongo` (§11.5) → 422
  «comprende il MongoDB del centralino». Vale anche per una voce che comprende un indirizzo di
  questo host sulla porta del MongoDB del centralino (regola di §11.5, correzione del Task 6),
  e, finché `own_mongo` non è mai stato risolto, per ogni voce (chiuso per difetto: «il MongoDB
  del centralino non è ancora noto»).

### 14.2 Servizio, audit, cache

`services/script_db_networks.rs` come `set_webhook_networks`: sostituzione della lista intera,
lucchetto delle scritture, validazione, cache in memoria nello stato condiviso, effetto dalla
connessione successiva, audit di piattaforma `script_db.networks.set` con soggetto
`rete porte tenant; …`. Lettura e scrittura solo per la sessione della piattaforma.

## 15. Protocollo (versione 2)

### 15.1 Versione

`PROTOCOL_VERSION` passa a **2** **[scelta nostra]** (Ruling 9): `init` cambia forma (campi
nuovi `db_grants` e `limits.max_db`), quindi un `muspell` e un server di versioni diverse non
eseguono script. Le due direzioni non sono simmetriche:

- server v1 e `muspell` v2: i campi nuovi hanno un predefinito (`serde(default)`: nessun
  permesso, 0 operazioni), l'`init` si legge e la versione lo rifiuta con l'errore di protocollo
  chiaro (`sandbox`), uscita 4;
- server v2 e `muspell` v1: l'`init` della v1 ha `deny_unknown_fields` e non legge i campi
  nuovi; `muspell` esce con 4 **senza** cornice `error` (il binario v1 non si può cambiare). Il
  server vede un figlio uscito prima di `ready`: la sonda fallisce e gli script restano non
  disponibili (fail closed).

Server e `muspell` stanno nella stessa cartella di versione: nessuna compatibilità all'indietro.

### 15.2 Campi nuovi

- `init.db_grants`: nomi dei permessi di database (senza segreti, senza host).
- `init.limits.max_db`: operazioni per corsa (20).

### 15.3 Messaggi

Da `muspell`:

| `t` | Campi |
|---|---|
| `db` | `id`, `grant` (nome), `timeout_ms`, `req` (oggetto con `op` e i campi dell'operazione, §15.4) |

Dal server:

| `t` | Campi |
|---|---|
| `db_reply` | `id`, `ok` (risultato dell'operazione, §16) oppure `err` { `code`, `message`?, `sqlstate`? } |

- Sincroni come `http`: un solo messaggio in volo; `muspell` attende la risposta con lo stesso
  `id`.
- `muspell` conta le operazioni (`max_db`) e non manda la cornice oltre (`DbError("limit")`); il
  server conta di nuovo e risponde `limit` (come `exec`, P17 del pezzo 4b).
- Risposta oltre 1 MiB serializzata: `err` `too_large` (come `HttpReply`); il limite della §19
  la tiene comunque sotto.
- `Debug` scritto a mano: mai SQL, parametri, filtri, documenti, righe.

### 15.4 `req` per operazione

Ogni variante con `deny_unknown_fields`:

| `op` | Campi |
|---|---|
| `query` | `sql`, `params` (lista JSON), `max_rows`? |
| `execute` | `sql`, `params` |
| `batch` | `statements` (lista di { `sql`, `params` }) |
| `find` | `collection`, `filter`, `projection`?, `sort`?, `skip`?, `limit`? |
| `count` | `collection`, `filter` |
| `insert` | `collection`, `documents` (lista) |
| `update` | `collection`, `filter`, `update`, `many`, `upsert` |
| `delete` | `collection`, `filter`, `many` |

## 16. API dello script

### 16.1 Forma comune

Un oggetto globale `db` e una classe `DbError` nei due linguaggi, accanto a `log`, `http`,
`exec`, definiti dal prelude come gli altri (il prelude non è una barriera: conteggi e forma in
Rust e nel server). Il primo argomento di ogni funzione è il **nome del permesso** di database.
Le funzioni sono sincrone.

### 16.2 SQL

JavaScript:

```js
function main(vars) {
  const r = db.query("crm",
    "SELECT id, nome, scaduto FROM clienti WHERE telefono = $1",
    [vars["caller.number"]], { max_rows: 1 });
  if (r.rows.length === 0) return { vars: { cliente: "no" } };
  const c = r.rows[0];
  db.execute("crm", "INSERT INTO chiamate (cliente_id, ora) VALUES ($1, now())", [c.id]);
  return { vars: { cliente: c.nome, moroso: c.scaduto ? "si" : "no" } };
}
```

Python:

```python
def main(vars):
    r = db.query("crm",
                 "SELECT id, nome, scaduto FROM clienti WHERE telefono = $1",
                 [vars["caller.number"]], max_rows=1)
    if not r.rows:
        return {"vars": {"cliente": "no"}}
    c = r.rows[0]
    db.execute("crm", "INSERT INTO chiamate (cliente_id, ora) VALUES ($1, now())", [c["id"]])
    return {"vars": {"cliente": c["nome"], "moroso": "si" if c["scaduto"] else "no"}}
```

| Funzione | JavaScript | Python | Risultato |
|---|---|---|---|
| lettura | `db.query(nome, sql, params, { max_rows, timeout_ms })` | `db.query(nome, sql, params=None, *, max_rows=None, timeout_ms=None)` | `{ columns: [{ name, type }], rows: [ { colonna: valore } ], truncated }` |
| scrittura | `db.execute(nome, sql, params, { timeout_ms })` | `db.execute(nome, sql, params=None, *, timeout_ms=None)` | `{ affected }` |
| scritture atomiche | `db.batch(nome, [{ sql, params }], { timeout_ms })` | `db.batch(nome, statements, *, timeout_ms=None)` | `{ affected: [n, …] }` |

- **Solo parametri posizionali**, nella sintassi nativa del motore **[scelta nostra]**
  (Ruling 10): `$1, $2` (PostgreSQL), `?` (MySQL/MariaDB), `@P1, @P2` (SQL Server). Nessuna
  riscrittura del testo SQL nel server (riscrivere i segnaposto vuol dire analizzare stringhe e
  commenti di quattro dialetti). La libreria non offre interpolazione; uno script che concatena
  testo nell'SQL resta possibile e la UI lo sconsiglia accanto all'esempio.
- `params`: lista di `null`, booleani, numeri, testi, oggetti o liste (§17.3). Al più 100.
- `rows`: lista di oggetti con le colonne per nome; una colonna senza nome (per esempio
  `SELECT COUNT(*)` in SQL Server) si chiama `col<N>` con N la posizione da 1; due colonne con lo
  stesso nome → `DbError("invalid_request")` «colonne con lo stesso nome: usa un alias»
  **[scelta nostra]** (Ruling 11).
- In Python il risultato è un oggetto di sola lettura con attributi (`r.rows`, `r.columns`,
  `r.truncated`, `r.affected`), le righe sono `dict`; in JavaScript oggetti congelati.
- `max_rows`: predefinito 100, al più 1000; `truncated: true` se ce n'erano di più (il server
  legge una riga in più e si ferma).
- Un solo enunciato per chiamata: PostgreSQL e MySQL lo impongono nei prepared statement; in SQL
  Server un lotto con più enunciati è accettato dal motore, `query` restituisce il primo insieme
  di risultati e dà `invalid_request` se ne arriva un secondo (dentro la transazione annullata,
  §18.1), `execute` somma le righe toccate.

### 16.3 MongoDB

```js
const r = db.find("crm", "clienti", { telefono: vars["caller.number"] },
                  { projection: { nome: 1, operatore: 1 }, limit: 1 });
db.update("crm", "clienti", { _id: r.docs[0]._id },
          { $set: { ultima_chiamata: { $date: new Date().toISOString() } } });
```

| Funzione | Firma (JavaScript; in Python gli stessi nomi come argomenti per nome) | Risultato |
|---|---|---|
| `find` | `db.find(nome, collezione, filtro, { projection, sort, skip, limit, timeout_ms })` | `{ docs: [...], truncated }` |
| `count` | `db.count(nome, collezione, filtro, { timeout_ms })` | `{ count }` |
| `insert` | `db.insert(nome, collezione, documento_o_lista, { timeout_ms })` | `{ inserted_ids: [...] }` |
| `update` | `db.update(nome, collezione, filtro, modifica, { many, upsert, timeout_ms })` | `{ matched, modified, upserted_id }` |
| `delete` | `db.delete(nome, collezione, filtro, { many, timeout_ms })` | `{ deleted }` |

- Database: quello della stringa (§12.1); nessun altro.
- Filtri, proiezioni, ordinamenti, documenti e modifiche sono JSON in **Extended JSON v2**
  (forma rilassata o canonica: `{"$oid": …}`, `{"$date": …}`, `{"$numberDecimal": …}`), letti dal
  server con il convertitore di `bson`.
- **Operatori rifiutati** in filtri e modifiche (`invalid_request`): `$where`, `$function`,
  `$accumulator` (codice JavaScript eseguito dal server MongoDB) a qualunque profondità
  **[scelta nostra]** (Ruling 12).
- `update` vuole operatori (`$set`, `$inc`, …): un documento senza operatori è una sostituzione,
  fuori da questo pezzo (`invalid_request`). `many` e `upsert` predefiniti `false`: per toccare
  più documenti lo script lo dice.
- Collezione: nome non vuoto, senza `$` né NUL, non `system.*`.
- `find` con `limit` assente usa `max_rows` 100; al più 1000; `truncated` come in SQL.

### 16.4 Nomi in Python

`db` è un nome globale come `http` ed `exec`; `db.delete` e `db.update` non collidono con
parole chiave. Le opzioni sono argomenti per nome (come `http.request`), il resto posizionale.

### 16.5 Transazioni

**Nessuna transazione interattiva** **[scelta nostra]** (Ruling 13): niente `begin`/`commit`
attraverso il codice dello script, perché una transazione aperta mentre lo script calcola terrebbe
lock nel database del cliente fino alla fine del passo (fino a 30 s) e oltre in caso di uccisione.
Al suo posto `db.batch`: fino a **16** enunciati SQL eseguiti nel server **in una transazione**
(`BEGIN … COMMIT`, `ROLLBACK` al primo errore), in un solo messaggio; l'errore indica l'indice
dell'enunciato fallito (`DbError.index`). MongoDB: niente transazioni (richiedono un replica set
e sessioni); ogni scrittura è atomica sul singolo documento.

PostgreSQL, come la §18.1: in `execute` e in ogni enunciato di `batch` il controllo delle
transazioni (`BEGIN`, `START`, `COMMIT`, `END`, `ROLLBACK`, `ABORT`, `SAVEPOINT`, `RELEASE`,
`PREPARE TRANSACTION`, `COMMIT`/`ROLLBACK PREPARED`, `SET TRANSACTION`, `SET SESSION
CHARACTERISTICS`; dopo spazi, `;` vuoti, commenti `--` chiusi da `\n` o `\r`, commenti a
blocco annidati e parentesi, maiuscole o minuscole) →
`invalid_request` prima di aprire la connessione e dell'audit; un enunciato per chiamata (il
protocollo esteso rifiuta il resto); dopo ogni scrittura, se la sessione resta in un blocco di
transazione, `ROLLBACK`, connessione chiusa e `invalid_request`. Il `batch` fissa la sua
transazione (`txid_current()` e un segno `set_config(…, true)` dopo ogni enunciato): un id o un
segno cambiati (`COMMIT`, `ROLLBACK`, `ROLLBACK TO` sfuggiti al controllo) → `ROLLBACK`,
connessione chiusa, `invalid_request` per tutto il `batch`.

## 17. Tipi

### 17.1 Da SQL a JSON

Stessa tabella per i due linguaggi (lo script riceve JSON e il prelude lo converte nei tipi del
linguaggio) **[scelta nostra]** (Ruling 14):

| Tipo nel database | JSON | `columns[].type` |
|---|---|---|
| `NULL` (qualunque tipo) | `null` | quello della colonna |
| booleano (`boolean`, `bit`, `tinyint(1)` di MySQL resta intero) | `true`/`false` | `bool` |
| intero fino a ±(2⁵³−1) | numero | `int` |
| intero oltre ±(2⁵³−1) (`bigint`, `unsigned bigint`) | testo decimale | `int` |
| `real`, `double`, `float` finito | numero | `float` |
| `NaN`, `±Infinity` | testo `"NaN"`, `"Infinity"`, `"-Infinity"` | `float` |
| `numeric`, `decimal`, `money` | testo decimale esatto (`"12.30"`); `money` di PostgreSQL con 2 decimali (limite noto con un `lc_monetary` a 0 o 3 decimali: leggere `money::numeric`); `money` e `smallmoney` di SQL Server con 4 decimali, esatti fino a ±2⁵⁰/10⁴ (circa 112 miliardi: il driver li dà come `f64`), oltre `DbError("unsupported_type")` con il nome della colonna (leggere `CAST(col AS decimal(19,4))`) | `decimal` |
| testo, `char`, `enum`, `xml` | testo | `text` |
| `uuid`, `uniqueidentifier` | testo minuscolo con trattini | `uuid` |
| `date` | `"YYYY-MM-DD"`; `±infinity` di PostgreSQL come testo `"infinity"`, `"-infinity"` (anche per `timestamp` e `timestamptz`) | `date` |
| `time` | `"HH:MM:SS[.ffffff]"` | `time` |
| `timestamp`, `datetime`, `datetime2` (senza fuso) | `"YYYY-MM-DDTHH:MM:SS[.ffffff]"` | `datetime` |
| `timestamptz`, `datetimeoffset`, `TIMESTAMP` di MySQL | RFC 3339 in UTC con `Z` | `datetime_tz` |
| `json`, `jsonb`, `JSON` di MySQL | valore JSON già letto | `json` |
| `bytea`, `blob`, `binary`, `varbinary` | base64 standard | `binary` |
| array di PostgreSQL | lista dei valori convertiti | `array` |
| ogni altro tipo (`interval`, geometrie, `inet`, `hstore`, …) | testo del server se il driver lo dà, altrimenti `DbError("unsupported_type")` con il nome della colonna | `other` |

- Gli interi grandi come testo evitano la perdita silenziosa di precisione in JavaScript; Python
  riceve lo stesso testo (una sola documentazione). La UI lo dice accanto all'elenco dei tipi.
- La sessione si apre in UTC (`SET TIME ZONE 'UTC'`, `SET time_zone = '+00:00'`): i valori con
  fuso arrivano in UTC; l'ora del tenant resta nelle variabili `now.*`.

### 17.2 Da MongoDB a JSON

Extended JSON v2 **rilassato**: numeri come numeri (un `Int64` oltre 2⁵³ come
`{"$numberLong": "…"}`), `ObjectId` come `{"$oid": "…"}`, date come `{"$date": "…"}`,
`Decimal128` come `{"$numberDecimal": "…"}`, binari come `{"$binary": …}`. È la forma che lo
script rimanda nei filtri senza conversioni.

### 17.3 Parametri SQL

- PostgreSQL: il server prepara l'enunciato (`prepare`), legge i tipi dei parametri e converte
  ogni valore JSON nel tipo atteso (testo `"2026-12-19"` verso `date`, numero verso `numeric`,
  oggetto verso `jsonb`); una conversione impossibile → `invalid_request` con l'indice.
- MySQL/MariaDB e SQL Server: `null`, booleano, intero (numero senza parte frazionaria entro
  ±(2⁵³−1)) → intero a 64 bit, altro numero → `double`, testo → testo, oggetto o lista → testo
  JSON; il motore converte verso il tipo della colonna.
- Nessun parametro binario (backlog); un testo oltre 64 KiB o parametri oltre 64 KiB in tutto →
  `limit`.

## 18. Sola lettura e scritture

### 18.1 `query` non scrive

**[scelta nostra]** (Ruling 15). Così l'audit delle scritture (decisione 1) non dipende da
un'analisi del testo SQL:

Per i tre motori SQL: l'enunciato comincia con una parola di lettura (dopo spazi, `;`,
commenti e parentesi), altrimenti `invalid_request` prima di aprire la connessione e prima
dell'audit; poi transazione in sola lettura e **sempre `ROLLBACK`, mai `COMMIT`** (Ruling del
Task 8 I1).

- PostgreSQL: parole di lettura `SELECT`, `WITH`, `TABLE`, `VALUES`, `SHOW`, `EXPLAIN` (fuori
  `CALL`, `DO`, `NOTIFY`, `LISTEN`, `SET`, `RESET`, `DISCARD`, `COPY`, `LOCK`, `PREPARE`,
  `EXECUTE` e ogni altra); `BEGIN READ ONLY` → enunciato → `ROLLBACK`. Una scrittura (anche
  dentro una funzione, una `WITH` che inserisce o un `EXPLAIN ANALYZE`, che esegue l'enunciato
  spiegato) dà l'errore del motore 25006 → `DbError("read_only")`. Ciò che la sola lettura
  ammette (`NOTIFY` da `pg_notify`, `set_config`, `SET ROLE` dentro una funzione) si annulla
  con il `ROLLBACK`: nessun effetto esce dalla transazione.
- MySQL/MariaDB: parole di lettura `SELECT`, `WITH`, `SHOW`, `DESCRIBE`, `DESC`, `EXPLAIN`,
  `TABLE`, `VALUES`, niente commenti eseguibili; `START TRANSACTION READ ONLY` con un segnaposto
  → enunciato → `ROLLBACK` (il motore ammette solo scritture su tabelle temporanee della
  sessione, che spariscono con la connessione).
- SQL Server, che non ha transazioni di sola lettura: parole di lettura `SELECT` e `WITH`, senza
  parole con effetti fuori transazione; `SET XACT_ABORT ON; BEGIN TRANSACTION` →
  enunciato → **`ROLLBACK` sempre**. Ogni effetto transazionale si annulla; restano solo effetti
  fuori transazione (sequenze, procedure estese), dichiarati nella UI. Un enunciato che chiude da
  sé la transazione → `invalid_request`.
- MongoDB: `find` e `count` leggono per costruzione.

Limite noto: la sola lettura vale per la sessione. Un'estensione che apre un'altra connessione
(`dblink_exec` di PostgreSQL, i server collegati di SQL Server) scrive da `query` senza audit.
Difesa: l'utente del database con i soli permessi necessari (§18.2), detto nella UI.

### 18.2 Cosa è una scrittura

Per i motori SQL il database della stringa è quello predefinito della sessione, non un confine:
nomi a tre parti (`altro.dbo.t`, `altro.t` di MySQL) e `USE` dentro l'enunciato raggiungono ogni
database che i permessi del login ammettono. Il `subject` dell'audit (§21.2) riporta il database
della stringa anche quando l'enunciato scrive altrove; il confine è il login con i soli permessi
necessari (lo dice anche la UI).

`execute`, `batch`, `insert`, `update`, `delete`. Ognuna va nell'audit (§21) e nel registro.
Il consiglio nella UI resta: un utente del database con i soli permessi necessari (il centralino
non sostituisce i permessi del database).

## 19. Limiti e tempi

| Limite | Valore | Costante |
|---|---|---|
| Permessi di database per script | 4 | `MAX_SCRIPT_DB_GRANTS` |
| Host di un permesso di database | 10 | `MAX_DB_GRANT_HOSTS` |
| Operazioni `db` per corsa | 20 | `MAX_SCRIPT_DB_OPS` |
| Aperture di connessione per corsa (una per permesso, più le riaperture dopo un tempo scaduto) | 4 | `MAX_SCRIPT_DB_CONNECTS` |
| Righe per operazione | predefinite 100, al più 1000 | `DEFAULT_DB_ROWS`, `MAX_DB_ROWS` |
| Byte della risposta allo script per operazione (JSON mascherato) | 256 KiB (come HTTP) | `MAX_DB_RESPONSE_BYTES` |
| Byte di risposta allo script per corsa | 1 MiB | `MAX_DB_RUN_BYTES` |
| Byte ricevuti dal database per operazione (flussi nostri, §11.4) | 4 MiB | `MAX_DB_WIRE_BYTES` |
| Testo SQL | 16 KiB | `MAX_DB_SQL_BYTES` |
| Parametri | 100, in tutto 64 KiB | `MAX_DB_PARAMS`, `MAX_DB_PARAMS_BYTES` |
| Enunciati di un `batch` | 16 | `MAX_DB_BATCH` |
| Documenti di un `insert`; filtro, modifica o documento | 100; 64 KiB | `MAX_DB_INSERT_DOCS`, `MAX_DB_DOC_BYTES` |
| Tempo di un'operazione | `timeout_ms` predefinito 5000, al più il tempo rimasto del passo meno 100 ms | `DEFAULT_DB_TIMEOUT_MS` |
| Tempo di connessione | 3 s, dentro il tempo dell'operazione | `DB_CONNECT_TIMEOUT_S` |
| Tempo del passo | invariato: 1-30 s, predefinito 5 (comprende avvio, rete, database) | — |

- **Oltre il limite di righe** non è un errore: `truncated: true`. Oltre i byte della risposta:
  `too_large` (lo script restringe la query).
- **Tempo**: il server applica `min(timeout_ms, tempo rimasto − 100 ms)` all'operazione intera
  (connessione compresa). Allo scadere: PostgreSQL manda l'annullamento (`cancel_query_raw`) e
  chiude; MySQL imposta per la sessione `max_execution_time` (solo `SELECT`) e chiude; SQL
  Server e MongoDB chiudono la connessione (MongoDB passa anche `maxTimeMS`). La riapertura alla
  prossima operazione conta fra le aperture. Una scrittura scaduta ha **esito sconosciuto**: il
  codice è `timeout` e l'audit l'ha già registrata (§21).
- **Nessun pool fra corse** (decisione della scomposizione): connessioni aperte alla prima
  operazione di ogni permesso, tenute per la corsa, chiuse alla fine (anche per uccisione del
  passo: la caduta del `DbMediator` le chiude).
- Conto del server: 32 corse contemporanee × 4 connessioni = 128 connessioni al più; 8 corse per
  tenant (limitatore del pezzo 4) × 4 = 32 per tenant. Memoria: righe e documenti stanno nei
  limiti per operazione; il JSON della risposta al più 256 KiB per corsa in volo.
- Costanti in `heimdall::limits` con il test `script_db_limits_are_the_documented_ones`.

## 20. Errori

### 20.1 `DbError`

Eccezione nello script (come `HttpError`), catturabile; non catturata → passo `script`. Campi:
`code`, `message` (solo per `database`, `invalid_request`, `unsupported_type`), `sqlstate`
(solo `database`, se il motore lo dà: SQLSTATE di PostgreSQL e MySQL, numero d'errore di SQL
Server e codice di MongoDB come testo), `index` (solo `batch`). `str(e)`/`e.message` =
«operazione sul database non riuscita: <code>» più il messaggio, se c'è.

| `code` | Quando |
|---|---|
| `not_granted` | nome del permesso sconosciuto; host della stringa non coperto da `hosts`/`network`; operazione SQL su un permesso MongoDB o il contrario; membro di replica set non elencato |
| `invalid_request` | argomenti di tipo sbagliato; parametro non convertibile; operatore MongoDB vietato; colonne con lo stesso nome; più insiemi di risultati in `query`; più enunciati in un'operazione (PostgreSQL) |
| `limit` | operazioni, aperture, parametri, enunciati, documenti oltre i limiti |
| `timeout` | tempo dell'operazione o del passo |
| `blocked` | indirizzo non ammesso (§11.2), MongoDB del centralino |
| `insecure` | TLS non verificato o in chiaro verso un indirizzo pubblico (§12.3) |
| `tls` | handshake o certificato non validi |
| `network` | nome non risolto, connessione rifiutata o caduta, limite di byte ricevuti superato |
| `auth` | autenticazione rifiutata (SQLSTATE 28xxx, MySQL 1045, SQL Server 18456, MongoDB 18) |
| `read_only` | scrittura tentata in `query` (§18.1) |
| `database` | errore del motore: sintassi, vincolo, permesso sull'oggetto, deadlock |
| `unsupported_type` | colonna di un tipo non convertibile (§17.1) |
| `too_large` | risposta oltre i limiti di byte |
| `secret_unavailable` | segreto sparito o non decifrabile |
| `invalid_secret` | stringa di connessione non valida (§12.2) |
| `audit` | la voce d'audit della scrittura non si scrive: la scrittura **non** parte (§21) |

### 20.2 Testi

- **Mai il testo d'errore del driver Rust**: può contenere host, utente, opzioni. Per ogni codice
  tranne `database`, `invalid_request` e `unsupported_type` il messaggio è assente (lo script ha
  il codice; il registro ha codice e durata).
- Per `database` passa **solo il messaggio del server di database** (il campo del protocollo:
  `message` di PostgreSQL, testo dell'errore di MySQL, messaggio di SQL Server, `errmsg` di
  MongoDB), al più 512 caratteri, dopo la maschera della §20.3. Può contenere dati
  (`Key (email)=(x@y.it) already exists`): va nel registro solo con `PersonalData: Lettura`, come
  i messaggi d'errore degli script.

### 20.3 Maschera

Il `DbMediator` aggiunge alla maschera della corsa (la stessa di `Mediator`, `mask_secrets`) la
stringa di connessione intera e la password (com'è e percent-decodificata) di ogni permesso usato
nella corsa; l'utente va in una maschera **dei soli testi**. Le regole:

- **Testi** (messaggi d'errore, righe di `log`, `sql` e `message` del registro): ogni occorrenza
  di stringa, password **e utente** diventa `***`, in ogni forma di `mask_secrets`.
- **Dati** (valori testuali e chiavi delle righe e dei documenti, prima di `db_reply`): diventa
  `***` solo un valore **uguale per intero** a una credenziale della corsa (stringa, password, una
  credenziale HTTP). Mai sottostringhe: una cella che contiene la password, o l'utente (`app` in
  `whatsapp`, `current_user`), arriva allo script com'è. I dati restituiti allo script non si
  alterano in silenzio: uno script che legge e riscrive non corrompe il database del cliente.
- `vars` restituite: come per HTTP (credenziali, non l'utente).

Un database ostile che rimanda la password da sola in una riga (MySQL e SQL Server la ricevono
durante l'autenticazione) non la consegna allo script. Limite noto, come per HTTP (ADR-0008): la
password dentro un testo più lungo, o un'eco trasformata in altro modo, arriva allo script (ma
non nei messaggi d'errore né nei `log`).

## 21. Audit delle scritture

### 21.1 Regola

Ogni operazione di scrittura (§18.2) scrive **una** voce nell'audit del tenant (`audit::record`,
collezione dell'audit del tenant) **prima** di eseguirla; se la voce non si scrive, l'operazione
non parte e lo script riceve `DbError("audit")` **[scelta nostra]** (Ruling 16). Così nessuna
scrittura manca dall'audit, anche se il server muore a metà. L'esito (righe toccate, errore) è
nel registro della corsa (§22), collegato dall'id.

### 21.2 Forma

- `user`: `script:<id dello script>` (nuovo attore speciale, accanto ad `applicazione:<id>`).
- `action`: **`script.db_write`**.
- `subject`: `<nome script> db <permesso> <motore> <host>:<porta>/<database> <operazione>
  <verbo> sha <12 esadecimali> da <origine>`, dove:
  - `operazione`: `execute`, `batch`, `insert`, `update`, `delete`;
  - `verbo`: prima parola dell'SQL in maiuscolo (al più 16 caratteri, solo lettere: `INSERT`,
    `UPDATE`, `CALL`, …), o la collezione per MongoDB; per `batch` i verbi uniti da `+`;
  - `sha`: impronta del testo SQL (o del filtro e della modifica) per ritrovare l'enunciato nel
    registro, **senza** il testo né i parametri (possono contenere dati personali, e l'audit non è
    filtrato da `PersonalData`);
  - `origine`: `actuator <nome> run <id>`, `dynamic_route <nome> run <id>` (Fase 6:
    `agent_tool …`), dal campo nuovo `ScriptRun.origin` della porta.
- Host e database sono quelli della stringa: sono visibili a chi legge l'audit **[scelta
  nostra]** (Ruling 8: non sono credenziali; utente e password mai).
- Le letture non vanno nell'audit (stanno nel registro), come le corse (pezzo 4, §27).

## 22. Registro delle esecuzioni

`ScriptRecord.db: Vec<ScriptDbRecord>` (campo nuovo facoltativo, nessuna migrazione):

```
db: [ { grant, engine, op, verb, sha: "<12 esadecimali>",
        sql /* testo mascherato, al più 1 KiB, solo con PersonalData: Lettura */,
        params: <numero>, rows | affected | count, truncated, bytes, duration_ms,
        error /* codice */, message /* solo con PersonalData */ } ]
```

- Al più 20 voci (una per operazione). Mai i valori dei parametri, mai righe o documenti.
- Per MongoDB `sql` è il filtro in Extended JSON mascherato (1 KiB).
- Pannello e TUI: nel dettaglio dell'esecuzione, sotto le richieste HTTP, una tabella delle
  operazioni sul database.
- Log del server: a fine passo il numero di operazioni `db` e scritture accanto a richieste ed
  `exec`; `warn` per `blocked` verso il MongoDB del centralino (con tenant e script).

## 23. Chi può

Nessun modulo nuovo: `Scripts` e `Vault` (§13.3). Il registro segue i permessi dei flussi come
oggi. La lista della piattaforma solo con la sessione della piattaforma.

## 24. Modello dati e migrazioni

- `scripts`: campo `databases` (lista, predefinita vuota con `serde(default)`); nessuna migrazione.
- `platform_config`: documento `_id: "script_db_networks"`; nessuna migrazione; già nel backup
  di controllo con `platform_config`.
- `flow_runs`: `script.db` facoltativo; nessuna migrazione.
- `FlowSecretReferences`: un segreto citato da un `DatabaseGrant` non si cancella (409 con
  `script <nome>`), come per le credenziali.
- Ripristino o ritorno a un binario precedente: gli script con `databases` si leggono ancora
  (`heimdall::scripts::Script` non ha `deny_unknown_fields`), ma il campo si perde alla prima
  scrittura dello script. Annotato nel backlog come per Python.

## 25. v1

Tenant:

- `POST/PATCH /api/v1/scripts`: campo `databases` (lista intera); schemi nuovi in `network`;
  403 senza `Vault: Scrittura` (§13.3); 422 della §13.4.
- `GET /api/v1/scripts/{id}`: `databases` e i `problems` nuovi.
- `GET /api/v1/scripts/sandbox`: `limits.db` con i valori della §19, i motori ammessi e le
  regole di TLS.
- `POST /api/v1/vault/secrets` e sostituzione del valore: 422 per una stringa `database` non
  valida (§12.4).

Piattaforma (nuove, dichiarate con `platform!(…)`):

| # | Metodo | Percorso | Audit |
|---|---|---|---|
| 13 | GET | `/api/v1/platform/script-db-networks` | — |
| 14 | PUT | `/api/v1/platform/script-db-networks` (lista intera) | `script_db.networks.set` |

OpenAPI: tag `scripts` esteso con la libreria `db` (§16), la tabella dei tipi (§17), i codici di
`DbError`, i limiti e le regole di rete e TLS; schema `DatabaseGrant`; tag `platform` con la
lista.

## 26. Pannello (solo componenti e blocchi rust-ui)

- **Script, scheda «Permessi»**:
  - card **Rete**: il `Select` dello schema aggiunge «PostgreSQL», «MySQL/MariaDB», «SQL
    Server», «MongoDB» con la porta predefinita proposta;
  - card nuova **Database**: righe con `Input` del nome, `Select` del segreto (solo segreti
    `database`, con `Vault: Elenco`), `Checkbox` degli host fra le righe di rete con schema di
    database; in sola lettura senza `Vault: Scrittura` con una nota; `Alert` con i problemi della
    §13.5.
- **Elenco**: `Badge` «Database N».
- **Libreria** (`Card`, per linguaggio): `db` in breve con l'esempio della §16.2, segnaposto per
  motore, tabella dei tipi, «`query` non scrive», «niente interpolazione: usa i parametri»,
  «elenca tutti i membri del replica set».
- **Dettaglio dell'esecuzione** (attuatori e instradamenti): tabella delle operazioni `db`.
- **Piattaforma, pagina Sicurezza**: scheda nuova **«Database degli script»** accanto alle reti
  dei webhook: `ListGrid` di rete, porte, tenant; modifica con le stesse componenti della scheda
  delle reti dei webhook; `AlertDialog` di conferma che ripete rete e porte; testo che spiega che
  le reti aperte ai webhook valgono già anche per i database e che il MongoDB del centralino non
  si ammette.
- Testi in `yggdrasil-ui/src/scripts.rs` e `yggdrasil-ui/src/webhooks.rs` (o un modulo nuovo
  accanto); server function in `ui_scripts.rs` e `ui_security.rs`.

## 27. TUI

- Schermata «Script»: nel modulo dei permessi una sezione «Database» con righe (nome, segreto,
  host); schemi nuovi nella rete; dettaglio con permessi e problemi; nel dettaglio di
  un'esecuzione le operazioni `db`.
- Sicurezza della piattaforma: scheda «Database degli script» come quella delle reti dei webhook.
- `protocol.rs`: `ScriptDbNetworksGet`, `ScriptDbNetworksSet` (+2 nel conteggio di
  `op_name_is_the_wire_tag_for_every_variant`), solo per la sessione della piattaforma;
  `ScriptCreate`/`ScriptUpdate` portano `databases` con `serde(default)`.

## 28. Distribuzione e licenze

- Nessun binario nuovo; nessun pacchetto nuovo nel container della release se il Task 1 conferma
  che i driver compilano con le sole feature rustls (niente OpenSSL, niente zlib C).
- **Budget** **[scelta nostra]** (Ruling 17): `container-build-release.sh` stampa la dimensione
  del tarball e **fallisce** oltre **110 000 000 byte** (oggi 100 462 705 con Python; il margine
  copre i quattro driver secondo le stime, il Task 1 misura e la soglia si fissa sulla misura più
  il 5 %).
- Licenze: `licenses/THIRD-PARTY.md` elenca i crate nuovi con licenza e versione; nessun testo
  nuovo se tutti sono MIT o Apache-2.0 (i testi ci sono già); il README e la pagina «Crediti»
  aggiungono `tokio-postgres`, `mysql_async`, `tiberius`, `fast-socks5`.
- `install.sh` e il self-update non cambiano.

## 29. Fase 6: Tool Script

I Tool Script degli agenti usano la stessa entità Script (Ruling 9 del pezzo 4). Il pezzo li
prevede senza costruirli:

- il `DbMediator` dipende solo da tenant, script, segreti, scadenza e origine, non dalla
  chiamata: un tool lo crea come lo crea `ServerScripts`;
- `ScriptRun.origin` (§21.2) ha le varianti `actuator`, `dynamic_route`; la Fase 6 aggiunge
  `agent_tool { agent, conversation }` e l'audit la scrive senza altri cambi;
- limiti per corsa, maschera, audit e registro valgono uguali; un tool che vuole tempi più lunghi
  usa il proprio tempo di passo, non limiti diversi della libreria;
- il riuso di connessioni fra chiamate ravvicinate dello stesso tool è nel backlog (§33), non
  in questo pezzo.

## 30. Prove

### 30.1 Test Rust

- **yggdrasil-sandbox**: `db` e `db_reply` per ogni `op` con `deny_unknown_fields`; versione 2;
  `Debug` senza SQL, parametri, righe (`db_debug_hides_sql_params_rows`).
- **muspell** (JavaScript e Python, server finto del test): forma degli argomenti, `max_db`
  (21ª operazione → `limit` senza cornice), `DbError` con `code`, `message`, `sqlstate`,
  `index`; risultati in sola lettura; conversioni JSON del prelude (interi grandi come testo,
  `null`, oggetti annidati).
- **server, unità**: parser delle stringhe (`uri.rs`: ogni schema, porte predefinite, IPv6,
  percent-encoding, ogni opzione ammessa e una rifiutata per motore, `mongodb+srv` rifiutato);
  `db_admission` (tabella della §11.2, `own_mongo`, porte); decisione TLS della §12.3; operatori
  MongoDB vietati a ogni profondità; verbo e impronta dell'audit; maschera di password, utente e
  stringa nei valori delle righe; tabella dei tipi della §17.1 su valori costruiti.
- **server, integrazione** (`tests/it/script_db_*.rs`, testcontainers con le regole del
  repository: mai in parallelo, `--test-threads=4`, container ripuliti), con `muspell` vero e i
  due linguaggi:
  - PostgreSQL 17, MySQL 8.4 (autenticazione `caching_sha2_password`), MariaDB 11, SQL Server
    2022, MongoDB (stessa immagine dei test):
  - lettura e scrittura, `batch` con errore al terzo enunciato (nessuna riga scritta), tipi della
    §17.1 colonna per colonna, `truncated`, `too_large`, `timeout` con `pg_sleep`/`SLEEP`/
    `WAITFOR DELAY`/`$where` rifiutato, annullamento di PostgreSQL (la query non resta attiva
    in `pg_stat_activity`);
  - `query` che scrive → `read_only` (PostgreSQL, MySQL), nessun effetto in SQL Server
    (transazione annullata);
  - audit: una voce per scrittura **prima** dell'esecuzione; audit che fallisce → `audit` e
    nessuna riga scritta;
  - SSRF: loopback senza ammissione → `blocked`; con ammissione e porta giusta → riuscita; porta
    diversa → `blocked`; indirizzo del MongoDB del test come `own_mongo` → `blocked` anche
    ammesso; nome che risolve prima pubblico e poi loopback (risolutore della politica dei test)
    → la connessione va all'indirizzo controllato;
  - replica set MongoDB di un membro che annuncia un secondo host non elencato, un membro
    `….sock` e mille host → nessuno si contatta (il socket non riceve mai un `connect`, il ponte
    vede solo l'host elencato), la lettura dal membro elencato riesce;
  - eco: database che restituisce la propria password in una riga → `***` nello script;
  - errori: messaggio del server per `database`, nessun testo del driver negli altri codici,
    nessuna stringa di connessione nel log catturato a `trace` né nello stderr di `muspell`;
  - limitatore: aperture oltre 4 → `limit`; nessuna connessione aperta dopo la fine della corsa
    (contatore del server di prova).
- **servizio**: `databases` con e senza `Vault: Scrittura`; host della stringa non coperto →
  422 senza l'host nel messaggio; segreto di tipo `token` → 422; `FlowSecretReferences`;
  validazione della lista della piattaforma (pubblico, `0/8`, `own_mongo`, porte mancanti).
- **UI/TUI**: card «Database», schemi nuovi, sola lettura senza `Vault: Scrittura`, scheda della
  piattaforma, tabella `db` nel registro.

### 30.2 Prova end-to-end: sezione f5f

`install-test.sh` avvia sulla rete del test, accanto al MongoDB del centralino, quattro container
di database con versioni fissate dal piano: **PostgreSQL** (con un certificato di una CA di prova
installata nell'archivio di sistema del container del centralino), **MariaDB**, **SQL Server
2022** (~2 GiB di memoria, attesa di avvio fino a 120 s), **un secondo MongoDB** (stessa immagine
del centralino, con autenticazione). `[f5f]=16c`, gira dopo la f5e; nomi `f5f*`.

1. Segreti `database` `f5f-pg`, `f5f-my`, `f5f-ms`, `f5f-mo` con password marcatore; un valore
   non valido (`sslmode=bogus`, `mongodb+srv://`) → 422 senza il valore nel messaggio.
2. Lista della piattaforma vuota: script `f5f_pg` con rete `postgres` verso il container e
   permesso `crm` → 201; chiamata → `DbError` `blocked` (rete privata non ammessa) nel registro.
3. Piattaforma: `PUT /api/v1/platform/script-db-networks` con la rete del test e le quattro
   porte per `acme` → 200, audit `script_db.networks.set`; una voce sulla porta del MongoDB del
   centralino → 422.
4. Instradamento `f5f_route` su un DID: passo `script` che legge da PostgreSQL il cliente del
   numero chiamante (§16.2) e sceglie `amministrazione` se moroso; chiamata dal numero moroso →
   squilla A; dal numero buono → B; registro con le voci `db` (verbo `SELECT`, righe, durata).
5. Scrittura: lo stesso script inserisce una riga in `chiamate`; `psql` nel container conferma la
   riga; audit del tenant con `script.db_write` e il soggetto della §21.2, senza testo SQL né
   numero.
6. MariaDB, SQL Server, MongoDB: un attuatore `f5f_att` con uno script Python che fa una lettura e
   una scrittura per motore (`find`/`update` su MongoDB); verifica nei database e nell'audit.
7. `batch` con errore al secondo enunciato su MariaDB → nessuna riga scritta; `DbError.index` = 1
   in `outputs`.
8. `query` con `INSERT` su PostgreSQL → `read_only`; su SQL Server → nessuna riga nella tabella.
9. **MongoDB del centralino**: permesso `mongodb` verso l'IP del container `mongodb` del
   centralino, con la rete del test ammessa → `blocked`; nel giornale `warn` con tenant e script.
10. **TLS**: PostgreSQL con `sslmode=verify-full` e il nome del certificato → riuscita; con un
    nome che non è nel certificato (alias di rete diverso) → `tls`.
11. **Tempo**: `SELECT pg_sleep(10)` con `timeout_s: 2` → `timeout` e ripiego entro 4 s; nessuna
    query attiva in `pg_stat_activity` dopo 1 s; nessun processo `muspell` residuo.
12. **Limiti**: 1500 righe con `max_rows` 1000 → `truncated` nel registro; 21 operazioni →
    `limit`.
13. **Segreti**: il marcatore non compare in risposte v1, giornale, audit, `mongoexport` di
    `scripts`, `flow_runs` e dell'audit, né negli `outputs` di uno script che legge una tabella
    in cui il test ha scritto la password.
14. Pulizia (script, instradamento, attuatore, segreti, lista della piattaforma; i container li
    ferma `install-test.sh`).

**Insieme ridotto** (alternativa): senza SQL Server nella f5f (immagine di ~1,6 GB e 2 GiB di
memoria), coperto solo dai test Rust. **Scelta: insieme completo** **[scelta nostra]**
(Ruling 18): l'uscita della fase nomina i quattro motori e il percorso del flusso nostro di
`tiberius` va provato col binario musl installato. Se l'immagine non si scarica, i casi di SQL
Server **falliscono** (non si saltano).

### 30.3 Task 1: driver nel repository

Prima del codice: dipendenze con le feature minime, `cargo build --release --locked --target
x86_64-unknown-linux-musl` nel container della release, elenco delle licenze del grafo nuovo
(ogni licenza non permissiva ferma il task), numero di major di `rustls`/`tokio-rustls`,
dimensione di `yggdrasil` e del tarball, e una prova delle quattro forme della §11.3 contro
container veri (flusso nostro per PostgreSQL e SQL Server, indirizzo letterale con nome TLS per
MySQL, ponte SOCKS5 con un replica set per MongoDB), del contatore di byte e dell'annullamento di
PostgreSQL. Esito in `docs/progress/tasks/2026-12-19-prova-db.md`; un'ipotesi smentita cambia la
spec prima del Task 2.

## 31. Review Focus

- **Nessun segreto verso lo script**: stringa, password, utente mai in `db_reply`, nei messaggi,
  nel registro, nel log; maschera sui valori delle righe; testo del driver Rust mai propagato.
- **Una sola risoluzione**: nessun percorso in cui un driver riceve un nome da risolvere; il ponte
  SOCKS5 controlla ogni `CONNECT` (membri del replica set compresi) e rifiuta senza le
  credenziali della corsa; `Routing` di SQL Server controllato.
- **TLS verso i pubblici** verificato, deciso prima di mandare un byte.
- **MongoDB del centralino** escluso anche con la rete ammessa; insieme ricalcolato.
- **Audit prima della scrittura**; `query` davvero in sola lettura per motore; `ROLLBACK` di SQL
  Server su ogni via d'uscita.
- **Limiti** di righe e byte applicati durante la lettura (riga in più, contatore del flusso), non
  dopo aver letto tutto; tempo per operazione dentro quello del passo; connessioni chiuse alla
  caduta del `DbMediator`.
- `Vault: Scrittura` per ogni cambio di `databases` e per la rimozione di un host citato.
- Messaggi del protocollo con `deny_unknown_fields`, `Debug` senza dati, versione 2 controllata.

## 32. Ruling

1. Ruling: driver nel server, operazione mediata da un messaggio `db` — vincoli della §6 (nessuna
   rete in `muspell`, nessun segreto allo script) e stessa forma di HTTP — costo: quattro parser
   di protocollo nel processo che ha la chiave maestra.
2. Ruling: `tokio-postgres`, `mysql_async`, `tiberius`, `mongodb` con `socks5-proxy`; `sqlx`
   scartato — licenze permissive, rustls, e soprattutto il controllo della connessione della
   §11 — costo: quattro API diverse da adattare e `tiberius` a manutenzione lenta.
3. Ruling: ogni connessione verso indirizzi controllati una sola volta, con forma per motore —
   regola anti-*rebinding* dei webhook — costo: codice di connessione per motore e un ponte locale.
4. Ruling: ponte SOCKS5 locale con credenziali per corsa per MongoDB — unico modo di controllare
   anche i membri scoperti del replica set mantenendo il nome TLS — costo: un ascoltatore su
   `127.0.0.1` in più.
5. Ruling: reti aperte dei webhook valide anche per i database, più una lista della piattaforma
   solo per i database con porte obbligatorie (anche loopback e link-local) — decisione 3
   dell'utente con il minimo di superficie — costo: due liste da spiegare nella UI.
6. Ruling: stringa di connessione letta da un parser nostro con opzioni in lista chiusa — nessuna
   opzione pericolosa del driver raggiungibile dal tenant (file, proxy, SRV) — costo: opzioni
   legittime mancanti finché non si aggiungono.
7. Ruling: forma della stringa controllata nel portafoglio al salvataggio, senza ripetere il
   valore — errore subito invece che alla prima chiamata — costo: i segreti vecchi non validi si
   scoprono dal dettaglio dello script.
8. Ruling: host della stringa confrontato col permesso al salvataggio senza nominarlo nell'errore;
   host e database scritti nell'audit delle scritture — l'host non è una credenziale ma fa parte
   del valore — costo: un errore di salvataggio meno parlante.
9. Ruling: protocollo di `muspell` alla versione 2 — `init` cambia forma — costo: nessuno
   (binari nella stessa versione).
10. Ruling: segnaposto nativi di ogni motore, nessuna riscrittura dell'SQL — evita un analizzatore
    di quattro dialetti — costo: gli esempi cambiano da un motore all'altro.
11. Ruling: righe come oggetti per nome di colonna, colonne senza nome `col<N>`, nomi doppi come
    errore — più leggibile nei due linguaggi — costo: chi fa join con colonne omonime usa alias.
12. Ruling: `$where`, `$function`, `$accumulator` rifiutati — niente JavaScript eseguito dal
    server MongoDB su richiesta dello script — costo: filtri rari non esprimibili.
13. Ruling: niente transazioni interattive; `batch` atomico fino a 16 enunciati — nessun lock
    tenuto mentre lo script calcola — costo: niente logica condizionale dentro una transazione.
14. Ruling: tabella dei tipi unica per i due linguaggi, interi oltre 2⁵³ e decimali come testo —
    nessuna perdita silenziosa di precisione — costo: lo script converte da sé.
15. Ruling: `query` in sola lettura applicata dal motore (parole di lettura in testa, transazione
    `READ ONLY` in PostgreSQL e MySQL/MariaDB, sempre `ROLLBACK` nei tre motori SQL) — l'audit
    delle scritture non dipende dall'analisi del testo — costo: due andate e ritorno in più per
    lettura; in SQL Server gli effetti fuori transazione restano.
16. Ruling: voce d'audit scritta prima di ogni scrittura, senza testo SQL né parametri; se fallisce
    la scrittura non parte — decisione 1 dell'utente senza buchi — costo: una scrittura in più su
    MongoDB per operazione e l'esito solo nel registro.
17. Ruling: la build fallisce con un tarball oltre 110 000 000 byte (soglia rifissata sulla misura
    del Task 1) — il budget non resta un'annotazione — costo: una soglia da alzare a mano.
18. Ruling: f5f con i quattro motori, SQL Server compreso — l'uscita della fase li nomina — costo:
    un'immagine pesante e ~2 GiB di memoria nella prova.

## 33. Backlog della Fase 11 (nato da questa spec)

- Driver in un processo isolato (`muspell db`, §7 B) se si vuole togliere i parser dal processo
  del server; contatore di byte anche per MySQL.
- `mongodb+srv://` con risoluzione SRV/TXT nel server e controllo di ogni host.
- MongoDB con TLS: tetto della lunghezza dei messaggi indipendente da `maxMessageSizeBytes` del
  server (§11.4, rischio residuo). Strade possibili:
  - una patch al driver (`min(maxMessageSizeBytes, conto)` in `Message::read_from`), da
    proporre anche a monte;
  - un controllo di avvio che avvisi se `vm.overcommit_memory=2`.
- `aggregate` senza `$out`/`$merge`/`$lookup` verso altri database; `replace`; `findOneAndUpdate`.
- Parametri binari; tipi di PostgreSQL resi in forma propria (`interval`, `inet`, intervalli).
- Riepilogo non segreto dei segreti `database` nel dettaglio del portafoglio (motore, host,
  database, utente) per rendere parlanti gli errori della §13.4.
- Riuso di connessioni fra corse ravvicinate dello stesso script (Tool Script della Fase 6), con
  chiusura per inattività e isolamento per tenant.
- Certificati client e radici di una CA privata per tenant; autenticazione integrata di SQL Server.
- Controllo di `check-security` sugli indirizzi locali ammessi (avviso se comprendono servizi del
  sistema).
- `tiberius`: alternativa se la manutenzione si ferma; seconda major di `rustls` se il Task 1 la
  trova.
- Statistiche di piattaforma delle operazioni `db` per tenant.
- Ripristino o ritorno a un binario senza `databases`: il campo si perde alla prima scrittura
  dello script.
- Nota per il sito docsify della Fase 11 (nessuna guida dell'operatore esiste oggi): TLS di SQL
  Server (§12.3), `money` (§17.1), rischio residuo del TLS di MongoDB, «elenca tutti i membri nell'URI»
  (anche per il MongoDB del centralino, §11.5), limiti noti della `query` (§18.1: `SET GLOBAL` da
  una funzione, `INTO OUTFILE`, `dblink`, effetti fuori transazione di SQL Server) e di MySQL
  (contatore di byte).
- Dalla revisione finale, rimandati: M5 (membri dell'`hello` del centralino in `own_mongo`), M6
  (`needs_vault_write` con `same_host`), R1 (messaggio senza «indirizzo di questo host»), R3, R4,
  T11 M2-M5, T12 M3, T14 M2-M5, falsi positivi di `query` su SQL Server (un suggerimento «usa @P1»
  nel messaggio), un tetto per `hello` di un host muto di MongoDB, `secondary` che legge dal
  primario se elencato (§11.3).

## 34. Punti aperti

Nessuno. Le tre decisioni dell'utente (§6) coprono le scelte che toccano sicurezza e permessi; il
resto è nei Ruling, e l'unico punto che può cambiare un driver (una seconda major di `rustls`
portata da `tiberius`, §10.3) si decide sulla misura del Task 1.

## 35. Lasciato al piano

- Versioni esatte e feature dei crate dopo il Task 1; elenco delle licenze del grafo nuovo.
- Soglia finale del budget del tarball (§28) sulla misura.
- Nomi interni dei moduli di `scripts/db/`, dei tipi del protocollo e delle costanti; forma
  esatta dei messaggi in italiano.
- Forma della classe dei risultati in Python e JavaScript (attributi, `__repr__`, congelamento).
- Esempi esatti del riquadro «Libreria» per motore.
- Immagini e versioni dei container della f5f e dei test Rust; schema delle tabelle di prova;
  certificato della CA di prova.
- Posizione della scheda «Database degli script» nella pagina Sicurezza e nella TUI.
- Suddivisione in task (attesi ~10: prova dei driver, protocollo e `muspell`, permessi e
  portafoglio, connettore e ponte, PostgreSQL, MySQL, SQL Server, MongoDB, piattaforma e UI/TUI,
  f5f).
