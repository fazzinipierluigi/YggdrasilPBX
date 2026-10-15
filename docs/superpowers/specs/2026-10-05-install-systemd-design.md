# Packaging, pezzo 2 — installazione e servizio systemd

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-05).

## Contesto

Il pezzo 1 (`develop` a `bae6174`) produce il tarball firmato di Asterisk 22.11.0 e ne prova
l'avvio in un container Debian 12 pulito. Manca tutto ciò che porta `yggdrasil` su una
macchina: nessuna unit systemd, nessuno script di installazione, nessun tarball di
`yggdrasil`.

Fatti letti sul codice:
- Il binario si chiama `yggdrasil` (`crates/yggdrasil-server/Cargo.toml`), legge il file
  indicato da `--config` (default `/etc/yggdrasil/config.toml`, `main.rs:8-18`), più
  `MONGODB_URI` e `YGGDRASIL_SESSION_KEY` dall'ambiente (`main.rs:125`, `:148`).
- Il TOML ha oggi due sezioni, `[server]` e `[logging]` (`config.rs`).
- Il wizard di setup scrive in `platform_config` (`_id: "asterisk"`) `data_dir`
  `/var/lib/yggdrasil/asterisk`, `config_dir` `/etc/yggdrasil/asterisk`, e lascia vuoti
  `download_url`, `public_keys`, `version` (`setup.rs:426-432`); un messaggio chiede di
  correggerli a mano in MongoDB (`setup.rs:463`, `main.rs:218`).
- A regime `main.rs` chiama `generate_minimal_config` e poi `generate_config` di telephony
  nella stessa directory: `pjsip.conf`, `extensions.conf`, `queues.conf` esistono sempre.
  Questa combinazione con un Asterisk reale non è mai stata avviata (voce rinviata dal
  pezzo 1).
- Asterisk richiede sull'host i pacchetti Debian 12 elencati in `runtime-deps.txt` (93).
- ADR-0004: layout `/var/lib/yggdrasil/versions/<ver>/` più symlink `current`.

## Obiettivo

Su Debian 12 x86_64 pulita un solo comando installa `yggdrasil` come servizio systemd. Dopo
il wizard di setup e un riavvio del servizio, senza modifiche manuali a MongoDB, `yggdrasil`
scarica Asterisk, lo avvia con la configurazione generata da telephony e ARI risponde.

## Vincoli

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la
  modifica.
- Nessun binario, tarball o chiave nel repository; artefatti in directory git-ignored;
  chiavi fuori dal repo, mai stampate nei log.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`; build
  di release e test di installazione NON entrano nella suite (rete, Docker, minuti).
- Unico sistema supportato: Debian 12 x86_64.
- Nessun valore inventato: versioni, hash e digest vengono da comandi, riportati.

## Decisioni dell'utente

- Installazione: script scaricabile da GitHub, che scarica gli artefatti della release.
- MongoDB: lo script installa MongoDB Community dal repository ufficiale, salvo indicazione
  di un'istanza esistente.
- Verifica: container Debian 12 con systemd.
- I valori di Asterisk (URL, versione, chiavi pubbliche) arrivano al wizard da una sezione
  del file TOML scritta dallo script di installazione.

## Componenti

**A — Sezione `[asterisk]` nel TOML e wizard**
(`crates/yggdrasil-server/src/config.rs`, `setup.rs`, `main.rs`)
- Sezione opzionale `[asterisk]` con `download_url` (stringa), `version` (stringa),
  `public_keys` (lista di stringhe base64, 32 byte ciascuna). Sezione presente ma
  incompleta o con chiavi non decodificabili: errore di configurazione all'avvio.
- Lo step di configurazione del wizard copia questi tre valori in `platform_config` al posto
  dei valori vuoti. Sezione assente: comportamento di oggi (valori vuoti).
- Il messaggio "Setup completato… aggiorna manualmente in MongoDB" compare solo quando la
  sezione è assente; con la sezione presente il messaggio dice solo di riavviare il servizio.
- Dopo il setup la fonte di verità resta `platform_config`: la sezione del TOML serve solo
  al wizard. Lo si dichiara nel doc comment e nel README.
- Test: wizard con sezione presente → documento con i tre valori; sezione assente →
  valori vuoti come oggi; TOML con sezione incompleta o chiave non valida → errore.

**B — Unit systemd** (`packaging/yggdrasil.service`)
- `User=yggdrasil`, `Group=yggdrasil`, `EnvironmentFile=/etc/yggdrasil/yggdrasil.env`,
  `ExecStart=/var/lib/yggdrasil/current/yggdrasil --config /etc/yggdrasil/config.toml`,
  `Type=simple`, `Restart=on-failure`, `After=network-online.target mongod.service`,
  `Wants=network-online.target`.
- `KillMode=control-group` (default): allo stop Asterisk termina con il servizio.
- Hardening di base: `NoNewPrivileges=yes`, `ProtectSystem=strict`, `ProtectHome=yes`,
  `PrivateTmp=yes`, `ReadWritePaths=/var/lib/yggdrasil /etc/yggdrasil/asterisk
  /var/log/yggdrasil`. Ogni allentamento reso necessario dal test va motivato nel report e
  nel README.
- `sd-notify` e re-exec appartengono al self-update: fuori scope.

**C — Tarball di release di `yggdrasil`** (`packaging/build-release.sh`)
- `cargo build --release` del binario `yggdrasil` e di `yggdrasil-sign` dentro il container
  `debian:12` fissato per digest in `asterisk-build/versions.env` (glibc compatibile con la
  destinazione).
- Artefatti in `packaging/dist/` (git-ignored):
  - `yggdrasil-<versione>-linux-x86_64.tar.gz` con `yggdrasil`, `yggdrasil.service`,
    `runtime-deps.txt` (copiato dalla build di Asterisk); firmato con `yggdrasil-sign`;
  - `yggdrasil-sign-linux-x86_64` (binario di verifica, non firmato) e il suo SHA-256.
- `<versione>` è quella del crate `yggdrasil-server`.
- Richiede `YGGDRASIL_SIGNING_KEY`, come `asterisk-build/build.sh`; fallisce subito se manca.

**D — Script di installazione** (`packaging/install.sh`)
- Rifiuta: esecuzione non root; sistema diverso da Debian 12; architettura diversa da x86_64.
- Parametri (con i default di release in variabili in testa allo script, vuoti finché il
  pezzo 3 non li compila; senza default il parametro è obbligatorio):
  `--tarball <percorso|URL>`, `--verify-tool <percorso|URL>`, `--verify-tool-sha256 <hex>`,
  `--public-key <base64>`, `--asterisk-url <URL>`, `--asterisk-version <v>`,
  `--asterisk-public-key <base64>`, `--mongodb-uri <URI>`.
- Passi, in ordine:
  1. scarica lo strumento di verifica, ne controlla lo SHA-256;
  2. scarica il tarball di `yggdrasil`, ne verifica la firma: se fallisce si ferma senza
     aver modificato il sistema oltre ai file temporanei, che rimuove;
  3. installa con `apt-get` i pacchetti di `runtime-deps.txt`;
  4. senza `--mongodb-uri`: aggiunge il repository ufficiale MongoDB Community per Debian 12
     con la sua chiave, installa `mongodb-org`, abilita e avvia `mongod`; l'URI diventa
     `mongodb://localhost:27017/`;
  5. crea l'utente di sistema `yggdrasil` (senza shell, senza home);
  6. crea `/var/lib/yggdrasil/versions/<ver>/` con il binario, symlink `current` sostituito
     in modo atomico, `/var/lib/yggdrasil/asterisk`, `/etc/yggdrasil` (`0750`,
     `root:yggdrasil`), `/etc/yggdrasil/asterisk` (`0700`, `yggdrasil`), `/var/log/yggdrasil`;
  7. scrive `/etc/yggdrasil/yggdrasil.env` (`0640`, `root:yggdrasil`) con `MONGODB_URI` e una
     `YGGDRASIL_SESSION_KEY` casuale (64 byte, base64);
  8. scrive `/etc/yggdrasil/config.toml` con `[server]` (`mode = "direct_http"`,
     `bind_addr = "127.0.0.1"`, `http_port = 8080`, `tenant_routing = "segment"`),
     `[logging]` (`/var/log/yggdrasil/yggdrasil.log`) e `[asterisk]`;
  9. installa la unit, `systemctl daemon-reload`, `systemctl enable yggdrasil`. Non avvia il
     servizio: stampa i passi successivi (avvio, wizard, riavvio).
- Idempotenza: una seconda esecuzione non rigenera `YGGDRASIL_SESSION_KEY`, non sovrascrive
  `config.toml` né `yggdrasil.env` esistenti, aggiorna binario, symlink e unit.
- La chiave di sessione e l'URI di MongoDB non vengono mai stampati.
- TLS: lasciato all'operatore, che modifica `[server]` (`direct_tls` o `behind_proxy`).

**E — Test di installazione** (`packaging/install-test.sh`)
- Container Debian 12 con systemd come PID 1 (`--privileged`, solo per il test), immagine
  fissata per digest, nome univoco, timeout complessivo, rimozione garantita in uscita e su
  SIGINT/SIGTERM.
- Gli artefatti (tarball di `yggdrasil`, strumento di verifica, tarball di Asterisk del
  pezzo 1) sono serviti via HTTP dentro il container; `install.sh` riceve quegli URL e la
  chiave pubblica di sviluppo.
- Sequenza: `install.sh` → `systemctl start yggdrasil` → `/healthz` 200 → wizard di setup
  percorso via HTTP fino allo step di configurazione → `systemctl restart yggdrasil` →
  verifiche.
- Verifiche (tutte necessarie per il codice di uscita 0):
  - `/healthz` 200 a regime;
  - Asterisk scaricato e installato in `/var/lib/yggdrasil/asterisk/versions/asterisk/<v>/`;
  - ARI risponde 200 con le credenziali di `platform_config` e il supervisor non riavvia
    Asterisk per almeno tre intervalli di health check;
  - `pbx_config`, `app_queue`, `res_pjsip` caricati con i file generati da telephony;
  - trasporto SIP in ascolto su UDP 5060;
  - il servizio gira come utente `yggdrasil`; `yggdrasil.env` non è leggibile da altri;
  - seconda esecuzione di `install.sh`: stessa `YGGDRASIL_SESSION_KEY`, `config.toml`
    invariato, servizio ancora funzionante;
  - `systemctl stop yggdrasil`: nessun processo `asterisk` residuo.
- Prova negativa: `install.sh` con una chiave pubblica sbagliata termina con errore e non
  crea `/var/lib/yggdrasil/current`.
- In caso di fallimento stampa `journalctl -u yggdrasil` e i log di Asterisk.

## Incertezza dichiarata

Nessuno di questi pezzi è mai stato eseguito. Non sono noti a priori: se `ProtectSystem=strict`
è compatibile con Asterisk e con l'updater; se Asterisk carica senza errori i file generati
da telephony con zero interni e zero code; se la configurazione minima richiede altro
(`logger.conf`, `astcachedir`, directory `keys`); se il timeout di download di 300 s
dell'updater basta per il tarball da 83 MB servito in locale. Il piano prevede un ciclo
"esegui, leggi l'errore, correggi" nel task del test di installazione; ogni scoperta che
tocca codice di produzione diventa un test nel crate interessato, poi la modifica.

## Fuori scope

- Workflow di release CI, pubblicazione degli artefatti e compilazione dei default di
  `install.sh` (pezzo 3); riconciliazione ADR-0001/ADR-0004.
- Self-update, `sd-notify`, re-exec, rollback.
- Chiamata SIP end-to-end; registrazione di un telefono reale.
- Disinstallazione; TLS automatico; ARM64; distribuzioni diverse da Debian 12.
- Whitelist dei moduli di Asterisk e riduzione dei pacchetti di runtime.

## Documentazione

- `packaging/README.md`: build di release, installazione, parametri di `install.sh`, file e
  directory creati con proprietari e permessi, primo avvio e wizard, test di installazione,
  limiti noti.
- `docs/progress/STATE.md` e `JOURNAL.md`: voce di completamento con le scoperte del test.

## Verifica

- `packaging/build-release.sh` termina con codice 0 e produce gli artefatti firmati.
- `packaging/install-test.sh` termina con codice 0; la prova negativa fallisce come atteso.
- `cargo test --workspace -- --test-threads=1`: tutti i test passano; il totale sale rispetto
  a 341 e va riportato.
- `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --all --check` puliti.
- Output di build e test su file, con `echo EXIT_CODE=$?`.

## Scostamenti decisi in esecuzione

Decisi dopo la review finale del branch; il resto della spec è lasciato com'era.

- **Proprietari e `ReadWritePaths` (componenti B e D).** Decisione dell'utente
  (2026-10-05): il servizio deve poter scrivere `versions/` e ripuntare `current` per il
  self-update diretto di ADR-0004, quindi `/var/lib/yggdrasil` intera è dell'utente di
  servizio (`yggdrasil:yggdrasil` 0750; `versions/`, `versions/VERSIONE` e il binario 0755;
  `asterisk/` 0750) e la unit ha `ReadWritePaths=/var/lib/yggdrasil /etc/yggdrasil/asterisk
  /var/log/yggdrasil`, come nel componente B. Conseguenza accettata dall'utente: un servizio
  compromesso può sostituire il proprio binario, che gira comunque come `yggdrasil`, mai
  come root. Scostamento rispetto al componente D: `install.sh` non scrive da root sotto
  `/var/lib/yggdrasil`. Una directory scrivibile dall'utente di servizio è ostile per root
  (un controllo "non è un symlink" seguito da una scrittura è una race), quindi root crea
  la directory se manca, oppure ne corregge proprietario e modo (la voce sta in `/var/lib`,
  di root), e tutto il resto (`versions/`, `versions/VERSIONE/`, binario, `current.new`,
  `current`, `asterisk/`) è creato come utente `yggdrasil` con `runuser`; il binario
  verificato passa sullo stdin. Alla fine root controlla in sola lettura che
  `/var/lib/yggdrasil/current/yggdrasil` sia un file regolare eseguibile dentro `versions/`.
  I symlink sono rifiutati solo dove root agisce ancora: `/var/lib/yggdrasil`,
  `/etc/yggdrasil`, `/etc/yggdrasil/asterisk`, `/var/log/yggdrasil`, i cui genitori sono di
  root.
- **Eccezione prima della verifica della firma (componente D, passo 2).** Prima di verificare
  la firma `install.sh` installa con apt, se mancano, `curl` e `ca-certificates` (con le loro
  dipendenze): senza non può scaricare nulla. È l'unica modifica al sistema che precede la
  verifica; `ca-certificates` serve anche a runtime, per il download di Asterisk in HTTPS.
- **Messaggio finale e aggiornamento (componente D, passo 9).** Prima installazione: avvio,
  wizard, riavvio, con il tunnel SSH per raggiungere `127.0.0.1:8080` e l'avviso di non
  cambiare `bind_addr` prima del wizard. Se `config.toml` esisteva già: il binario è
  aggiornato, serve `systemctl restart yggdrasil` (mai automatico), i parametri
  `--asterisk-*` sono ignorati.
- **URI di MongoDB (componente D).** Accettato anche dalla variabile d'ambiente
  `MONGODB_URI`; con entrambi vince `--mongodb-uri`; un valore vuoto è rifiutato.
- **Test (componente E).** Gli artefatti sono serviti in HTTPS su `localhost` con una CA
  locale aggiunta allo store di sistema (in HTTP solo per le due prove negative, che
  precedono l'aggiunta della CA locale allo store); l'immagine non contiene `curl` né
  `ca-certificates`. Seconda prova negativa con un byte del tarball alterato; verifica
  dell'hardening dentro il mount namespace del servizio; prova di sicurezza: l'utente di
  servizio sostituisce con symlink le voci di `/var/lib/yggdrasil`, root esegue `install.sh`
  e la directory di root bersaglio resta intatta.
- **Limite di avvii.** Non configurato: valgono i default di systemd (5 avvii in 10 s). Con
  MongoDB non raggiungibile il ciclo è di circa 32 s e il servizio riprova all'infinito.

## Superato dal pezzo 4 (2026-10-06)

La spec `docs/superpowers/specs/2026-10-06-portable-install-design.md` (installazione
portabile) supera questi punti:

- "Unico sistema supportato: Debian 12 x86_64": il supporto è Linux x86_64 con systemd oppure
  OpenRC; `install.sh` non controlla più la distribuzione.
- Installazione dei pacchetti con `apt-get` (`curl`, `ca-certificates`, i pacchetti di
  `runtime-deps.txt`): `install.sh` non installa nulla e controlla all'inizio i requisiti,
  elencando tutte le mancanze prima di qualunque modifica.
- Installazione di MongoDB Community 8.0 quando manca `--mongodb-uri`: MongoDB è un
  prerequisito esterno, l'URI è obbligatorio (`--mongodb-uri` o `MONGODB_URI`) e
  `docs/mongodb.md` spiega come prepararlo, con autenticazione.
- `After=network-online.target mongod.service`: `mongod.service` è tolto dalla unit.
- Utente creato solo con `useradd`: anche con `adduser` di BusyBox.
- Il tarball di `yggdrasil` non contiene più `runtime-deps.txt`; contiene in più lo script
  OpenRC e il suo lanciatore.
- Il test di installazione non gira solo su Debian 12: gira su quattordici sistemi, con
  MongoDB in un container separato con autenticazione.

Stato attuale e limiti: `packaging/README.md`.
