# Ricognizione del portafoglio credenziali (Fase 5, pezzo 1, Task 1)

Data: 2026-12-16. Spec: `docs/superpowers/specs/2026-12-16-phase5-vault-design.md`. Piano:
`docs/superpowers/plans/2026-12-16-phase5-vault.md`, Task 1. Le ricerche strutturali sono fatte
con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`), i letterali con
grep.

## 1. Codice del server

| Cosa | Dove | Nota per i Task successivi |
|---|---|---|
| Stato condiviso | `crates/yggdrasil-server/src/tenant.rs`, `struct AppState` (campi `mongo`, `security`, `backup`, `tftp`, `regeneration`, ...) | Il `Vault` (chiave caricata, `Arc`) va aggiunto qui come ultimo campo e al `Default` di prova; la chiave si carica all'avvio da `keyfile::read_key(key_path(data_dir))`, mai generata all'avvio. |
| Migrazioni dei tenant | `src/tenant_migrations.rs`, `TENANT_MIGRATIONS` (ora 4 insiemi); usata da `setup.rs:380` (provisioning del wizard), `backup/ops.rs:906` (ripristino) e `migrate_tenants` | Fatto nel Task 1: `VAULT_MIGRATIONS` in coda. |
| Manifesto del backup | `src/backup/manifest.rs`, `Manifest { formato, versione, creato, tipo, segreterie, databases, members }`; i file di un tenant entrano come membri `files/sounds/<slug>/...` e `files/voicemail/<slug>/...` (`backup/ops.rs:616-619`) | La chiave va come membro `vault/master.key` (solo se il file esiste): il Task del backup aggiunge il membro e un campo `#[serde(default)]` se serve un'indicazione nel manifesto. |
| Collocazione dei file al ripristino a freddo | `backup/cli.rs`: `place_files` (riga 589) sposta `staging/sounds/<slug>` e `staging/voicemail/<slug>` sotto `data_dir`; `effective_data_dir` (riga 542) legge `platform_config` `asterisk.data_dir` e ripiega su `ctx.data_dir`; l'estrazione dei membri è a righe 424-436 (`files/sounds/`, `files/voicemail/`, filtrati sugli slug del manifesto) | La chiave si estrae in `staging/vault/master.key` e `place_files` la colloca in `key_path(effective_data_dir)`; la ricifratura dei segreti dei tenant ripristinati sta fra la scrittura dei database e `place_files`. |
| Ripristino di un solo tenant (a caldo) | `backup/ops.rs`, `restore_tenant` (riga 1322) con prefissi `files/sounds/<slug>/` e `files/voicemail/<slug>/` (righe 1031-1032) e cartelle `.ripristino`/`.aside` | La scelta dei tenant è `tenants_of(manifest)` per il completo (`cli.rs:385`) e lo slug dato per il singolo. Per il singolo tenant la chiave dell'archivio serve per ricifrare, ma non si scrive mai sul file locale se la macchina ne ha già una. |
| Controlli di `check-security` | `src/security/check.rs`: `check_backup` (riga 585; `result(13, livello, dettaglio)`), `check_tftp` (riga 740). Ogni controllo è una funzione su `CheckInput` che dà un `CheckResult` numerato | Il controllo 18 «Portafoglio credenziali» ha bisogno di un ingresso nuovo in `CheckInput` (chiave presente, modo del file, conteggi per tenant), raccolto dove si costruisce `CheckInput`, sia dal server sia dalla riga di comando (che legge il file della chiave). |
| Pannello e TUI | `yggdrasil_ui::server::ManageBackend` (struct dei backend), compilato in `src/ui_manage.rs` come `MANAGE_BACKEND` (riga 25, un campo per area: `webhooks: crate::ui_webhooks::BACKEND`, ecc.); la TUI lo usa in `tui_channel/dispatch.rs` (`provide_context(MANAGE_BACKEND)`, riga 39) e per area in `tui_channel/<area>.rs` (per esempio `webhooks.rs: let b = MANAGE_BACKEND.webhooks`) | Il pezzo 9 (webhook) è il modello: un `ui_vault::BACKEND` con le funzioni, un campo `vault` in `ManageBackend` e `MANAGE_BACKEND`, un `tui_channel/vault.rs`. Il Task 1 non tocca `yggdrasil-ui` né `tui_channel/`. |
| Gruppo di navigazione | `crates/yggdrasil-ui/src/layout.rs`: `TENANT_GROUPS = ["Panoramica", "Telefonia", "Sistema"]` (riga 430), `tenant_nav_groups` (riga 505), il gruppo di una voce viene da `icon.group()` (riga 161); «Utenti e ruoli» e «Personale» sono gruppi aggiunti a mano in coda | «Automazioni» è un gruppo nuovo (Ruling 10): va fra «Telefonia» e «Sistema» o in coda, deciso dal Task 4; il test `flat_tenant_nav_keeps_its_order` (`yggdrasil-ui/tests/it/manage.rs:221`) fissa l'ordine piatto di `tenant_nav`. |
| Cattura dei log nei test | `tests/it/common/config_v1.rs:198`, `capture_logs() -> LogCapture`: subscriber globale `tracing_subscriber::fmt` a livello `TRACE`, installato una sola volta per processo; si chiama all'inizio del test che cerca un segreto nel log | Il test dei log del portafoglio (spec §16.1) lo usa: crea e risolve un segreto, poi cerca il valore nel testo catturato. |

Altri punti toccati dal Task 1 (letti, non solo cercati):
- `api_v1/mod.rs`: `all_routes()` concatena i `ROUTES` dei moduli (in coda `personal_tokens`, poi
  `docs`), `openapi()` fonde i `Doc`; `api_v1/extract.rs`: `BODY_FIELDS` attribuisce un corpo
  illeggibile a un campo (`kind`, `username` c'erano già; mancava `value`).
- `api_v1/error.rs`: il 409 `in_use` esiste già con `ServiceError::InUse { by }` (messaggio fisso
  «L'elemento è in uso.» e campo `users`); per il portafoglio serve un messaggio con l'elenco, da
  qui `ApiError::in_use(msg)`. Il 503 `unavailable` generico non va bene: `vault_unavailable` ha
  il suo codice.
- `backup/catalog.rs`: `TENANT_INCLUDED` è la lista delle collezioni salvate; una collezione non
  classificata si salva comunque con un avviso, quindi la voce è obbligatoria.
- Test d'inventario che contano le rotte (`api_v1_inventory.rs`): elencano a mano i `ROUTES` dei
  moduli, aggiunto `vault::ROUTES`.
- `async_trait` non c'è nel workspace; `MigrationStep` usa `BoxFuture`: `SecretReferences` usa lo
  stesso schema (metodo che restituisce `BoxFuture`), resta oggetto-sicuro.

## 2. Prova end-to-end (`packaging/test/in-container-test.sh`, 25645 righe)

- **Dichiarazione di una sezione.** In testa (righe 18-19) l'elenco degli id per `E2E_SECTIONS` e
  l'intestazione descrittiva per sezione (righe 46-112: `f4a: 16c (...)`, `f4n: 16c (...)`); riga
  524 `local -A deps=([f4n]=16c ...)` con il prerequisito di ogni sezione; riga 526 `known=" 16c ...
  f4n 17 18 ... "`. Per la `f5a`: aggiungere `[f5a]=f4a` a `deps`, `f5a` a `known` fra `f4n` e `17` e
  alla riga 19, l'intestazione e un blocco `if want f5a; then ... else skip_section f5a; fi` fra
  quello della `f4n` (riga 23518, che finisce con `skip_section f4n`, riga ~25100) e `if want 17`
  (riga 25109). Il prerequisito `f4a` non è una sezione di dati: la `f4a` fornisce utenti e sessioni
  con login propri, la `f5a` ne apre di nuovi con prefisso `f5a`.
- **Utente `tenant-admin` e richieste v1 con la sessione (`f4a`).** Righe 13967-14070: variabili
  `f4a_*` (porte, interni, password), aiuti `f4a_show`, `f4a_code`, `f4a_json`, `f4a_str`,
  `f4a_tui`; le richieste v1 passano da `v_v1 f4a <nome> <metodo> <percorso> <cookie> <corpo>` (per
  esempio riga 14180) e le letture da `v_get f4a <nome> '<espressione Python su d>'`. L'amministratore
  del tenant `mrossi` (ruolo `tenant-admin`, creato dal wizard, riga 2269) è l'utente con cui si
  fanno le richieste della sezione.
- **Log del servizio.** `systemd`: `journalctl -u yggdrasil --no-pager -n N` (riga 226); OpenRC e
  file: `/var/log/yggdrasil/yggdrasil.log` (riga 434, deve esistere e non essere vuoto, riga 649).
  La `f5a` cerca il marcatore con `grep -c` su entrambe le fonti.
- **Backup e ripristino da riga di comando (sezione 16n).** `bk_cli <nome> "$tui_bin" backup
  --config "$config_file" --uscita <cartella>` (riga 7524: file `yggdrasil-*-manuale.yggbak` 0600 di
  `yggdrasil:yggdrasil`, copiato nella cartella di uscita) e il ripristino a freddo a righe
  7625-7690: servizio fermo, database del tenant svuotato, `yggdrasil restore --si <file>` come
  utente `yggdrasil` (codice 0). Gli esiti di controllo sono `check "<descrizione>" <comando>`; le
  identità dei backup stanno in `$bk_keys`. Il caso della chiave del portafoglio (cancellare
  `master.key` e il segreto, ripristinare) segue lo stesso schema.

## 3. Scostamenti dalla spec e scelte del Task 1

- `SecretReferences` non usa `#[async_trait]` (il crate non c'è nel workspace): metodo che
  restituisce `BoxFuture<'a, Result<Vec<Reference>, VaultError>>`, lo stesso schema di
  `MigrationStep`.
- Dipendenze scelte: `chacha20poly1305 0.10.1` e `hkdf 0.12.4` (con `sha2 0.10`, già nel
  workspace) invece delle 0.11 e 0.13 che il `Cargo.lock` ha già via `age`: la 0.13 di `hkdf`
  vuole `sha2 0.11`, non quella del workspace; la 0.10 usa lo stesso `rand_core` 0.6 di `rand 0.8`.
  Costo: due copie delle famiglie RustCrypto nel `Cargo.lock`.
- `seal` restituisce `Sealed` (non `Result`, come da brief): l'unico errore possibile di
  XChaCha20-Poly1305 è un messaggio di ~256 GB, impossibile con 8192 byte; in quel caso il testo
  cifrato è vuoto e `open` lo rifiuta.
- Seed 15: solo `tenant-admin` `Scrittura`, nessuna riga per `privacy-admin` (a differenza dei
  seed 2-14, che scrivono anche `Nessuno`): la spec dice «nessun altro ruolo di sistema»,
  `level_for` dà comunque `Nessuno`.
- `Sealed` ha un `Debug` a mano (versioni, mai nonce e testo cifrato) e `StoredValue` è il tipo
  BSON del campo `value` (con `Binary`), convertibile in `Sealed`.
