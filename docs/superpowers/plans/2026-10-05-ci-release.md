# CI e release — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Un tag SEMVER pubblica una release GitHub con artefatti firmati e un `install.sh` che installa senza parametri; ogni push e pull request verso `develop` e `master` passa per un gate di test.

**Architecture:** La logica sta in script di `packaging/` provabili in locale (controllo del tag, controllo della chiave, assemblaggio della release, generazione di `install.sh`); i due workflow GitHub sono involucri sottili che li chiamano. Un sottocomando nuovo di `yggdrasil-sign` deriva la chiave pubblica dalla privata.

**Tech Stack:** Rust edition 2024, `zipsign-api` 0.2, Bash, Docker, GitHub Actions, `actionlint`.

**Spec:** `docs/superpowers/specs/2026-10-05-ci-release-design.md`

## Global Constraints

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione (nei test sono ammessi).
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la modifica.
- Tutti i comandi `cargo test` usano `--no-fail-fast`.
- Nessun binario, tarball o chiave privata nel repository. La chiave privata non compare mai nei log, negli argomenti di comando, negli artefatti. Mai leggere `~/.config/yggdrasil-dev/asterisk-signing.priv`: solo passarne il percorso.
- Nessun valore inventato: commit SHA delle azioni, versioni, hash e digest vengono da comandi, riportati con il comando d'origine.
- Il comando della suite resta `cargo test --workspace -- --test-threads=1`.
- Nessun remote aggiunto, nessun push, nessun tag creato nel repository reale, nessuna chiave di produzione generata, nessun file `packaging/release-signing.pub.b64` committato: sono azioni dell'utente.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?` per ogni comando di verifica. Nessuna pipe nei comandi `cargo`. Log in `/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-05-ci-release/logs/` (assoluto, repo principale). Temporanei degli script sotto `packaging/dist/`.
- Ricerche strutturali: strumenti `codebase-memory-mcp` prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- Unico sistema supportato: Debian 12 x86_64. Nulla installato sull'host: `apt`, `systemctl`, `useradd`, `install.sh` come root solo dentro container. `--privileged` solo per il container di test con systemd.
- Script bash: `set -euo pipefail`, quoting, pulizia su EXIT/INT/TERM, nessun segreto su stdout/stderr né in argomenti visibili in `ps`.

## Review Focus

1. Chiave privata nel workflow: scritta da una variabile d'ambiente del passo (mai interpolata con `${{ }}` dentro uno script), in un file `0600` fuori dall'area di lavoro, rimossa con `if: always()`, mai in un artefatto caricato, mai in un log.
2. Iniezione nei workflow: nessun `${{ github.* }}` controllabile dall'esterno (nome del tag, del ramo, titolo di PR) interpolato dentro `run:`; i valori passano da `env:`.
3. `render-install.sh` con valori ostili (apice, `$`, backtick, a-capo): rifiutati, mai scritti nello script generato.
4. Tag stabile creato su un commit che non è in `master`, o versione del tag diversa da quella del crate: release rifiutata prima di qualunque build.
5. `packaging/release-signing.pub.b64` assente o non corrispondente alla chiave privata: release rifiutata, con un messaggio che dice cosa fare.

---

### Task 1: Sottocomando `public-key` (componente C)

**Files:**
- Modify: `crates/yggdrasil-tools/src/lib.rs`
- Modify: `crates/yggdrasil-tools/src/bin/yggdrasil-sign.rs`
- Test: `crates/yggdrasil-tools/tests/sign.rs`

**Interfaces:**
- Produces (usato dal Task 2):
  - `yggdrasil_tools::public_key_base64(private_path: &Path) -> Result<String, ToolError>`;
  - `yggdrasil-sign public-key <file-privata>`: stampa su stdout la chiave pubblica in base64 standard seguita da a-capo, uscita 0; errore → uscita 1; uso errato → uscita 2. Gli altri sottocomandi restano invariati.

- [x] **Step 1: Test che falliscono**

In fondo a `crates/yggdrasil-tools/tests/sign.rs` (aggiungere `public_key_base64` all'import di `yggdrasil_tools`):

```rust
#[test]
fn derived_public_key_matches_the_generated_one() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let printed = generate_key_pair(&private, &public).unwrap();

    assert_eq!(public_key_base64(&private).unwrap(), printed);
}

#[test]
fn deriving_the_public_key_does_not_touch_the_private_file() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    generate_key_pair(&private, &public).unwrap();
    let before = std::fs::read(&private).unwrap();

    public_key_base64(&private).unwrap();

    assert_eq!(std::fs::read(&private).unwrap(), before);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        2,
        "nessun file nuovo deve comparire accanto alle chiavi"
    );
}

#[test]
fn deriving_from_a_wrong_length_private_key_fails() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("corta.priv");
    std::fs::write(&private, [0u8; 31]).unwrap();

    assert!(public_key_base64(&private).is_err());
}

#[test]
fn deriving_from_a_missing_private_key_fails() {
    let dir = tempfile::tempdir().unwrap();

    assert!(public_key_base64(&dir.path().join("assente.priv")).is_err());
}
```

- [x] **Step 2: Rosso**

```bash
L=/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-05-ci-release/logs; mkdir -p $L
cargo test --no-fail-fast -p yggdrasil-tools --test sign > $L/t1-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`, errore di compilazione (`public_key_base64` non esiste).

- [x] **Step 3: Libreria**

In `crates/yggdrasil-tools/src/lib.rs`, accanto a `generate_key_pair`:

```rust
/// Deriva dalla chiave privata in `private_path` la chiave pubblica in base64
/// standard, il formato di `platform_config.public_keys` e dei default di
/// `install.sh`. Non scrive nulla.
pub fn public_key_base64(private_path: &Path) -> Result<String, ToolError> {
    use base64::Engine;

    let signing_key = SigningKey::from_bytes(&read_key_bytes(private_path)?);
    Ok(base64::engine::general_purpose::STANDARD.encode(signing_key.verifying_key().to_bytes()))
}
```

Se `generate_key_pair` contiene la stessa codifica, riusarla senza duplicare la riga (estrarre una funzione privata solo se la duplicazione è reale).

- [x] **Step 4: Binario**

In `crates/yggdrasil-tools/src/bin/yggdrasil-sign.rs`: aggiornare il commento di testa e `USAGE` con la riga `yggdrasil-sign public-key <file-privata>`; il parsing oggi accetta solo tre argomenti. Sostituire l'inizio di `main` con:

```rust
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.as_slice() {
        [command, private] if command == "public-key" => {
            yggdrasil_tools::public_key_base64(Path::new(private)).map(|public_base64| {
                println!("{public_base64}");
            })
        }
        [command, first, second] => {
            let (first, second) = (Path::new(first), Path::new(second));
            match command.as_str() {
                "gen-key" => {
                    yggdrasil_tools::generate_key_pair(first, second).map(|public_base64| {
                        println!("{public_base64}");
                    })
                }
                "sign" => yggdrasil_tools::sign_tarball(first, second),
                "verify" => yggdrasil_tools::verify_tarball(first, second),
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
```

Il `match outcome` finale resta invariato.

- [x] **Step 5: Verde, binario, lint**

```bash
cargo test --no-fail-fast -p yggdrasil-tools > $L/t1-green.log 2>&1; echo EXIT_CODE=$?
mkdir -p packaging/dist/t1 && cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- gen-key packaging/dist/t1/prova.priv packaging/dist/t1/prova.pub > packaging/dist/t1/gen.out 2> $L/t1-gen.err; echo EXIT_CODE=$?
cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- public-key packaging/dist/t1/prova.priv > packaging/dist/t1/pub.out 2> $L/t1-pub.err; echo EXIT_CODE=$?
cmp packaging/dist/t1/gen.out packaging/dist/t1/pub.out; echo EXIT_CODE=$?
cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- public-key > $L/t1-usage.log 2>&1; echo EXIT_CODE=$?
rm -rf packaging/dist/t1
cargo clippy -p yggdrasil-tools --all-targets -- -D warnings > $L/t1-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > $L/t1-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: `0`, `0`, `0`, `0` (i due output coincidono), `2`, poi `0`, `0`. La coppia di prova è usa-e-getta e sta sotto `packaging/dist/` (git-ignored): viene cancellata. Sensibilità: mutare `public_key_base64` perché ritorni una stringa fissa (`CARGO_TARGET_DIR=$PWD/target-mut`, da cancellare) → `derived_public_key_matches_the_generated_one` fallisce; log `$L/t1-mut.log`.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-tools
git commit -m "feat: yggdrasil-sign public-key, chiave pubblica derivata dalla privata"
```

---

### Task 2: Script di release provabili in locale (componenti D, E e logica di B)

**Files:**
- Modify: `packaging/build-release.sh`
- Create: `packaging/render-install.sh`
- Create: `packaging/check-release-tag.sh`
- Create: `packaging/check-release-key.sh`
- Create: `packaging/assemble-release.sh`
- Modify: `packaging/install-test.sh`, `packaging/test/in-container-test.sh`

**Interfaces:**
- Consumes: `yggdrasil-sign public-key` (Task 1); artefatti in `packaging/dist/` e `asterisk-build/dist/`; `packaging/install.sh` (righe `DEFAULT_TARBALL=""`, `DEFAULT_VERIFY_TOOL=""`, `DEFAULT_VERIFY_TOOL_SHA256=""`, `DEFAULT_PUBLIC_KEY=""`, `DEFAULT_ASTERISK_URL=""`, `DEFAULT_ASTERISK_VERSION=""`, `DEFAULT_ASTERISK_PUBLIC_KEY=""`).
- Produces (usato dal Task 3):
  - `YGGDRASIL_RELEASE_VERSION=<v> packaging/build-release.sh`: sostituisce la versione nel nome del tarball e in `VERSION`;
  - `packaging/check-release-tag.sh <tag>`: uscita 0 se il tag è ammesso per il commit `HEAD` del repository corrente, 1 con messaggio altrimenti, 2 su uso errato. Variabili opzionali `RELEASE_STABLE_BRANCH` (default `origin/master`) e `RELEASE_CANARY_BRANCH` (default `origin/develop`);
  - `packaging/check-release-key.sh <file-privata>`: uscita 0 se la pubblica derivata coincide con il contenuto di `packaging/release-signing.pub.b64`; 1 con messaggio altrimenti. Variabile opzionale `RELEASE_PUBLIC_KEY_FILE` per indicare un altro file (usata nei test);
  - `packaging/render-install.sh --base-url <URL> --version <v> --verify-tool-sha256 <hex> --public-key <b64> --asterisk-version <v> --output <file>`;
  - `packaging/assemble-release.sh --tag <tag> --base-url <URL> --public-key-file <file .b64> --output <dir>`: copia gli artefatti in `<dir>`, genera `install.sh` e `SHA256SUMS`;
  - `YGGDRASIL_INSTALL_TEST_MODE=rendered packaging/install-test.sh`: usa lo script generato, senza parametri.
  - Nomi degli artefatti della release: `yggdrasil-<v>-linux-x86_64.tar.gz`, `asterisk-<av>-linux-x86_64.tar.gz`, `asterisk-<av>-linux-x86_64.runtime-deps.txt`, `yggdrasil-sign-linux-x86_64`, `yggdrasil-sign-linux-x86_64.sha256`, `install.sh`, `SHA256SUMS`.

Leggere prima `packaging/build-release.sh`, `packaging/install.sh` (testa e `parse_args`), `packaging/install-test.sh`, `packaging/test/in-container-test.sh`, `asterisk-build/build.sh`: i nuovi script seguono lo stesso stile.

- [x] **Step 1: `YGGDRASIL_RELEASE_VERSION` in `build-release.sh`**

Dopo il calcolo di `version` da `Cargo.toml`: se `YGGDRASIL_RELEASE_VERSION` è impostata e non vuota, validarla con `^[0-9A-Za-z+-][0-9A-Za-z.+-]*$` (la stessa regola che `install.sh` applica a `VERSION`: verificare l'espressione reale in `install.sh` e usare quella) e usarla al posto di `version`; valore non valido → messaggio e uscita 1, prima di qualunque `docker run`.

- [x] **Step 2: `check-release-tag.sh`**

Regole, nell'ordine, ciascuna con un messaggio d'errore proprio:
1. il tag corrisponde a `^[0-9]+\.[0-9]+\.[0-9]+$` (stabile) oppure a `^[0-9]+\.[0-9]+\.[0-9]+-canary\.[0-9]+$` (canary); altrimenti errore;
2. la parte `MAJOR.MINOR.PATCH` è uguale alla versione del crate `yggdrasil-server` (stessa estrazione di `build-release.sh`, sezione `[package]`); altrimenti errore che cita le due versioni;
3. stabile: `git merge-base --is-ancestor HEAD "$RELEASE_STABLE_BRANCH"`; canary: lo stesso con `$RELEASE_CANARY_BRANCH`; ramo inesistente o commit non raggiungibile → errore che nomina il ramo.

Il tag è un argomento: non viene mai valutato dalla shell (niente `eval`, niente espansione non quotata).

- [x] **Step 3: `check-release-key.sh`**

- file della chiave pubblica (`${RELEASE_PUBLIC_KEY_FILE:-<repo>/packaging/release-signing.pub.b64}`) assente → errore: `manca <percorso>: generare la coppia di chiavi di release e committare la chiave pubblica (vedi packaging/README.md)`;
- contenuto: una riga, base64 di 32 byte, altrimenti errore;
- chiave pubblica derivata con `cargo run --quiet --locked -p yggdrasil-tools --bin yggdrasil-sign -- public-key "$1"` e confrontata; diversa → errore `la chiave privata non corrisponde a <percorso>`, senza stampare né l'una né l'altra chiave privata (la pubblica può comparire).

- [x] **Step 4: `render-install.sh`**

- tutti i parametri sono obbligatori; uso errato → uscita 2;
- validazione: `--base-url` deve iniziare con `https://` o `http://` e contenere solo `[A-Za-z0-9._~:/?#@!&=+,;%-]` (niente apici, `$`, backtick, spazi, a-capo); versioni con la regola di `VERSION`; SHA-256 `^[0-9a-f]{64}$`; chiave pubblica `^[A-Za-z0-9+/]{43}=$`; qualunque altro valore → uscita 2 con il nome del parametro;
- valori derivati: `DEFAULT_TARBALL=<base>/yggdrasil-<v>-linux-x86_64.tar.gz`, `DEFAULT_VERIFY_TOOL=<base>/yggdrasil-sign-linux-x86_64`, `DEFAULT_VERIFY_TOOL_SHA256`, `DEFAULT_PUBLIC_KEY`, `DEFAULT_ASTERISK_URL=<base>/asterisk-<av>-linux-x86_64.tar.gz`, `DEFAULT_ASTERISK_VERSION`, `DEFAULT_ASTERISK_PUBLIC_KEY` (uguale a `DEFAULT_PUBLIC_KEY`);
- sostituzione: per ciascuna delle sette variabili la riga `NOME=""` deve comparire ESATTAMENTE una volta in `packaging/install.sh`; altrimenti errore che nomina la variabile. La sostituzione avviene riga per riga senza passare i valori a `sed` come espressione (usare un ciclo `while IFS= read -r` oppure `awk -v`, con i valori già validati);
- output scritto in un file temporaneo accanto alla destinazione e rinominato; modo `0755`;
- dopo la scrittura: `bash -n` sul file generato; fallimento → errore e file rimosso.

- [x] **Step 5: `assemble-release.sh`**

- controlla che esistano in `packaging/dist/` e `asterisk-build/dist/` i file attesi per `--tag` e per `ASTERISK_VERSION` di `asterisk-build/versions.env`; messaggio chiaro su cosa manca;
- copia in `--output` (directory nuova o vuota, altrimenti errore) i due tarball, `runtime-deps.txt`, lo strumento di verifica e il suo `.sha256`;
- legge la chiave pubblica da `--public-key-file` e lo SHA-256 dello strumento dal `.sha256`; chiama `render-install.sh` con `--version <tag>`;
- `SHA256SUMS`: `sha256sum` di tutti i file della directory (escluso `SHA256SUMS`), in ordine alfabetico, eseguito dentro la directory (nomi senza percorso);
- verifica finale: `sha256sum -c SHA256SUMS` dentro la directory.

- [x] **Step 6: Modalità `rendered` del test di installazione**

`YGGDRASIL_INSTALL_TEST_MODE` = `explicit` (default, comportamento attuale) oppure `rendered`; altro valore → errore. In modalità `rendered`:
- sull'host `install-test.sh` NON può conoscere l'URL del server HTTPS interno al container prima di avviarlo: lo script generato va prodotto dentro il container, dopo che il server HTTPS locale è in ascolto, chiamando `render-install.sh` (montato o copiato negli artefatti del test insieme al sorgente `install.sh`) con `--base-url https://localhost:<porta>`; in alternativa fissare la porta e generarlo sull'host. Scegliere la via più semplice che lascia invariate le verifiche esistenti e riportarla;
- l'installazione reale (quella su cui girano tutte le verifiche successive) esegue lo script generato SENZA alcun parametro; le prove negative e le altre fasi che oggi passano parametri espliciti restano come sono;
- verifiche in più, solo in questa modalità: lo script generato contiene i sette `DEFAULT_*` non vuoti; `config.toml` contiene l'URL, la versione e la chiave di Asterisk attesi;
- la versione di `yggdrasil` nello script generato è quella del file `VERSION` del tarball in uso.

- [x] **Step 7: Prove locali**

Tutte con output su file ed exit code registrato (`$L/t2-*.log`):

```bash
bash -n packaging/render-install.sh packaging/check-release-tag.sh packaging/check-release-key.sh packaging/assemble-release.sh; echo EXIT_CODE=$?
```

shellcheck in container (`koalaman/shellcheck:stable`, già presente in locale; `--rm --init`, script montati in sola lettura) su tutti gli script di `packaging/` toccati.

`check-release-tag.sh` in un repository git usa-e-getta sotto `packaging/dist/t2-repo` (`git init`, copia di `crates/yggdrasil-server/Cargo.toml` nel percorso atteso oppure variabile che indica la radice: scegliere e riportare; rami `master` e `develop` locali indicati con `RELEASE_STABLE_BRANCH=master`, `RELEASE_CANARY_BRANCH=develop`). Casi, ciascuno con exit code atteso: tag stabile su commit di `master` → 0; tag stabile su commit solo di `develop` → 1; canary su `develop` → 0; canary su commit fuori da `develop` → 1; versione diversa dal crate → 1; tag malformati (`v0.1.0`, `0.1`, `0.1.0-rc.1`, `0.1.0-canary.x`, `0.1.0; rm -rf x`) → 1. Nessun file `x` né effetto collaterale dopo il caso con `;`. Cancellare `t2-repo` alla fine. NON creare tag né rami nel repository reale.

`check-release-key.sh` con `RELEASE_PUBLIC_KEY_FILE` che punta a un file sotto `packaging/dist/`: file assente → 1; file con la pubblica di sviluppo (`base64 -w0 < ~/.config/yggdrasil-dev/asterisk-signing.pub`) e chiave privata di sviluppo passata per percorso → 0; file con un'altra chiave pubblica valida (coppia usa-e-getta generata sotto `packaging/dist/`, poi cancellata) → 1; contenuto non base64 → 1. Verificare che nei log non compaia materiale della chiave privata. `packaging/release-signing.pub.b64` NON va creato.

`render-install.sh`: caso valido → file generato, `bash -n` 0, shellcheck pulito, le sette righe compilate (`grep -c '^DEFAULT_.*=""$'` = 0), `diff` con il sorgente limitato a quelle sette righe; valori ostili, uno per parametro (`'`, `"`, `$(id)`, `` `id` ``, spazio, a-capo, `;`) → uscita 2, nessun file di output; sorgente con una variabile duplicata o mancante (copia modificata sotto `packaging/dist/`, passata tramite un parametro o variabile `INSTALL_SOURCE`: aggiungerla se serve e riportarlo) → errore.

`build-release.sh`: `YGGDRASIL_RELEASE_VERSION='0.1.0-canary.1'` → tarball `yggdrasil-0.1.0-canary.1-linux-x86_64.tar.gz` con `VERSION` = `0.1.0-canary.1`; `YGGDRASIL_RELEASE_VERSION='../x'` → uscita 1 senza avviare container. Alla fine rifare la build SENZA la variabile, così `packaging/dist/` torna allo stato di default (`0.1.0`).

`assemble-release.sh --tag 0.1.0 --base-url https://esempio.invalid/releases/download/0.1.0 --public-key-file <file di prova> --output packaging/dist/release-prova` → 0; elenco dei file = quello di "Produces"; `sha256sum -c` 0; directory cancellata alla fine.

Test di installazione, entrambe le modalità:

```bash
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test.sh > $L/t2-install-explicit.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_INSTALL_TEST_MODE=rendered YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test.sh > $L/t2-install-rendered.log 2>&1; echo EXIT_CODE=$?
docker ps -a --format '{{.Names}} {{.Status}}'
```

Expected: entrambi `0`; la modalità `explicit` mantiene le 192 verifiche; riportare il numero della modalità `rendered`. Nessun container residuo (i tre preesistenti `sad_carson`, `gifted_moore`, `eloquent_yalow` non sono tuoi). Mutazione di controllo: uno script generato con `DEFAULT_ASTERISK_VERSION` sbagliata fa fallire la modalità `rendered`; log.

- [x] **Step 8: Commit**

```bash
git add packaging/build-release.sh packaging/render-install.sh packaging/check-release-tag.sh packaging/check-release-key.sh packaging/assemble-release.sh packaging/install-test.sh packaging/test/in-container-test.sh
git commit -m "feat: script di release, controllo di tag e chiave, install.sh generato con i default"
```

---

### Task 3: Workflow GitHub (componenti A e B)

**Files:**
- Create: `.github/workflows/ci.yml`
- Modify: `.github/workflows/release.yml` (sostituzione del placeholder)

**Interfaces:**
- Consumes: tutti gli script del Task 2; `asterisk-build/build.sh`, `asterisk-build/smoke-test.sh`, `packaging/build-release.sh`, `packaging/install-test.sh`; `packaging/versions.env` (`RUST_TOOLCHAIN`).
- Produces: i due workflow. Nomi fissati: environment `release`; secret `YGGDRASIL_SIGNING_KEY_B64` (base64 standard dei 32 byte della chiave privata); artefatto intermedio `release-assets`.

I workflow non sono eseguibili in questo lavoro: il repository GitHub non esiste. Verifica: `actionlint` in container e lettura critica. Ogni passo `run:` chiama uno script già provato nel Task 2 o un comando banale.

- [x] **Step 1: Commit SHA delle azioni**

Per ciascuna azione usata ricavare il commit del tag di versione maggiore corrente, senza inventarlo:

```bash
for repo in actions/checkout actions/upload-artifact actions/download-artifact actions/attest-build-provenance softprops/action-gh-release; do
  echo "== $repo"; git ls-remote --tags "https://github.com/$repo" | grep -v '\^{}' | sort -t/ -k3 -V | tail -n 5
done > $L/t3-actions.log 2>&1; echo EXIT_CODE=$?
```

Per i tag annotati usare lo SHA del commit puntato (riga `^{}`): rilanciare `git ls-remote` senza il filtro per il tag scelto e riportare entrambe le righe. Scegliere per ogni azione l'ultimo tag stabile `vN.x.y`. Nei workflow: `uses: owner/repo@<sha completo> # vN.x.y`. Se la rete non è raggiungibile: BLOCKED.

- [x] **Step 2: `ci.yml`**

```yaml
name: ci

on:
  push:
    branches: [develop, master]
  pull_request:
    branches: [develop, master]
  workflow_call:

permissions:
  contents: read

concurrency:
  group: ci-${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: true

jobs:
  gate:
    runs-on: ubuntu-24.04
    timeout-minutes: 60
    steps:
      - uses: actions/checkout@<sha> # vN
        with:
          persist-credentials: false
      - name: Toolchain Rust
        run: |
          set -euo pipefail
          . packaging/versions.env
          rustup toolchain install "$RUST_TOOLCHAIN" --profile minimal --component rustfmt --component clippy
          rustup default "$RUST_TOOLCHAIN"
      - name: Formattazione
        run: cargo fmt --all --check
      - name: Clippy
        run: cargo clippy --workspace --all-targets --locked -- -D warnings
      - name: Test
        run: cargo test --workspace --locked -- --test-threads=1
```

Nota sul `concurrency` con `workflow_call`: quando il workflow è richiamato da `release.yml` il gruppo non deve cancellare la release in corso; se `actionlint` o la lettura mostrano un problema, spostare `concurrency` in modo che valga solo per gli eventi `push`/`pull_request` e riportarlo.

- [x] **Step 3: `release.yml`**

Sostituire il contenuto mantenendo il commento di testa aggiornato e i due filtri di tag. Struttura obbligatoria:

```yaml
name: release

on:
  push:
    tags:
      - "[0-9]+.[0-9]+.[0-9]+"
      - "[0-9]+.[0-9]+.[0-9]+-canary.*"

permissions: {}

concurrency:
  group: release-${{ github.ref }}
  cancel-in-progress: false

jobs:
  gate:
    permissions:
      contents: read
    uses: ./.github/workflows/ci.yml

  build:
    needs: gate
    runs-on: ubuntu-24.04
    timeout-minutes: 120
    environment: release
    permissions:
      contents: read
    env:
      RELEASE_TAG: ${{ github.ref_name }}
      RELEASE_REPOSITORY: ${{ github.repository }}
    steps:
      - checkout con `fetch-depth: 0` e `persist-credentials: false`
      - Controllo del tag: `packaging/check-release-tag.sh "$RELEASE_TAG"`
      - Toolchain Rust (come in ci.yml)
      - Chiave di firma: scrive il secret in "$RUNNER_TEMP/release-signing.priv"
      - Controllo della chiave: `packaging/check-release-key.sh "$RUNNER_TEMP/release-signing.priv"`
      - Chiave pubblica su file: base64 -d di packaging/release-signing.pub.b64 in "$RUNNER_TEMP/release-signing.pub"
      - Build di Asterisk: YGGDRASIL_SIGNING_KEY=… asterisk-build/build.sh
      - Smoke test di Asterisk: YGGDRASIL_VERIFY_KEY=… asterisk-build/smoke-test.sh
      - Build di yggdrasil: YGGDRASIL_SIGNING_KEY=… YGGDRASIL_RELEASE_VERSION="$RELEASE_TAG" packaging/build-release.sh
      - Test di installazione: YGGDRASIL_INSTALL_TEST_MODE=rendered YGGDRASIL_VERIFY_KEY=… packaging/install-test.sh
      - Assemblaggio: packaging/assemble-release.sh --tag "$RELEASE_TAG" --base-url "https://github.com/$RELEASE_REPOSITORY/releases/download/$RELEASE_TAG" --public-key-file packaging/release-signing.pub.b64 --output "$RUNNER_TEMP/release-assets"
      - Rimozione della chiave: `if: always()`, `rm -f "$RUNNER_TEMP/release-signing.priv"`
      - upload-artifact `release-assets` da "$RUNNER_TEMP/release-assets", `if-no-files-found: error`, `retention-days: 7`

  publish:
    needs: build
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: write
      id-token: write
      attestations: write
    steps:
      - download-artifact `release-assets` in `release-assets/`
      - Verifica: `cd release-assets && sha256sum -c SHA256SUMS`
      - attest-build-provenance con `subject-path` = i due tarball e lo strumento di verifica
      - action-gh-release: `files: release-assets/*`, `prerelease: ${{ contains(github.ref_name, '-canary.') }}`, `fail_on_unmatched_files: true`, `generate_release_notes: true`
```

Regole per il passo della chiave (Review Focus 1):

```yaml
      - name: Chiave di firma
        env:
          SIGNING_KEY_B64: ${{ secrets.YGGDRASIL_SIGNING_KEY_B64 }}
        run: |
          set -euo pipefail
          if [ -z "$SIGNING_KEY_B64" ]; then
            echo "secret YGGDRASIL_SIGNING_KEY_B64 assente nell'environment release" >&2
            exit 1
          fi
          umask 077
          printf '%s' "$SIGNING_KEY_B64" | base64 -d > "$RUNNER_TEMP/release-signing.priv"
          if [ "$(wc -c < "$RUNNER_TEMP/release-signing.priv")" -ne 32 ]; then
            echo "YGGDRASIL_SIGNING_KEY_B64 non decodifica in 32 byte" >&2
            rm -f "$RUNNER_TEMP/release-signing.priv"
            exit 1
          fi
```

Regole generali (Review Focus 2): nessuna espressione `${{ … }}` dentro `run:`; i valori di `github.*` passano da `env:`. Nessun `set -x`. `GITHUB_TOKEN` usato solo dal job `publish`. Il job `build` non ha permessi di scrittura.

- [x] **Step 4: Analisi statica**

```bash
docker pull rhysd/actionlint:latest > $L/t3-pull.log 2>&1; echo EXIT_CODE=$?
docker run --rm --init -v "$PWD:/repo:ro" -w /repo rhysd/actionlint:latest -color=false > $L/t3-actionlint.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=0` e log vuoto. Riportare la versione dell'immagine (`docker run --rm rhysd/actionlint:latest -version`) e il digest (`docker inspect --format '{{index .RepoDigests 0}}'`). Correggere ogni avviso reale. Controlli a mano, da riportare nel report con esito:
- `grep -n '\${{' .github/workflows/*.yml`: nessuna occorrenza dentro un blocco `run:`;
- ogni `uses:` di terze parti ha uno SHA di 40 caratteri e un commento con il tag;
- `permissions` a livello di workflow e di job come nella struttura;
- i passi di `build` nell'ordine indicato; la rimozione della chiave ha `if: always()`;
- nessun percorso della chiave privata dentro `$GITHUB_WORKSPACE` o dentro la directory caricata come artefatto.

- [x] **Step 5: Simulazione locale della sequenza del job `build`**

Senza GitHub: eseguire in locale, nell'ordine, gli stessi comandi dei passi di `build` che non dipendono dal runner, con la chiave di sviluppo e un file pubblico di prova (`RELEASE_PUBLIC_KEY_FILE` sotto `packaging/dist/`), e un tag fittizio passato come argomento (nessun tag creato): `check-release-key.sh`, `asterisk-build/build.sh`, `asterisk-build/smoke-test.sh`, `packaging/build-release.sh` con `YGGDRASIL_RELEASE_VERSION=0.1.0-canary.1`, `install-test.sh` in modalità `rendered`, `assemble-release.sh` con `--tag 0.1.0-canary.1`. Log `$L/t3-sim-*.log` con exit code. `check-release-tag.sh` è già provato nel Task 2 in un repository usa-e-getta: non rieseguirlo sul repository reale. Alla fine rifare `packaging/build-release.sh` senza variabile (stato di default) e cancellare le directory di prova. `docker ps -a` senza container tuoi.

- [x] **Step 6: Commit**

```bash
git add .github/workflows/ci.yml .github/workflows/release.yml
git commit -m "feat: workflow di CI e di release (gate, build firmate, test di installazione, pubblicazione)"
```

---

### Task 4: ADR, documentazione e verifica finale (componenti F e G)

**Files:**
- Modify: `docs/progress/DECISIONS.md`
- Modify: `packaging/README.md`
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: commit dei Task 1–3 e i report `task-N-report.md` in `/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-05-ci-release/`.
- Produces: niente.

- [x] **Step 1: Suite completa**

```bash
cargo test --workspace -- --test-threads=1 > $L/t4-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > $L/t4-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > $L/t4-fmt.log 2>&1; echo EXIT_CODE=$?
git diff $(git merge-base develop HEAD)..HEAD -- ':(glob)crates/*/src/**' > $L/t4-src.diff; echo EXIT_CODE=$?
grep -n '^+.*\(\.unwrap()\|\.expect(\|panic!(\)' $L/t4-src.diff; echo EXIT_CODE=$?
```

Expected: i primi quattro `0`; il `grep` non stampa righe (`EXIT_CODE=1`). Totale = somma dei `N passed`: superiore a 350 (almeno +4 dal Task 1); numero esatto nel report. Se qualcosa fallisce: BLOCKED, senza toccare i documenti.

- [x] **Step 2: ADR**

In `docs/progress/DECISIONS.md`, senza cancellare il testo originale:
- ADR-0001: aggiungere in fondo alla sezione un blocco `- **Correzione 2026-10-05** (packaging, pezzo 3):` con: firma = zipsign (ed25519), obbligatoria, l'unica verificata dal codice (updater e `install.sh`); `actions/attest-build-provenance` come informazione supplementare che nessun codice verifica; `SHA256SUMS` come controllo di trasporto; chiave privata come secret dell'environment `release`, pubblica in `packaging/release-signing.pub.b64`; gate `cargo test --workspace -- --test-threads=1`; supporto dichiarato Debian 12 x86_64 (il tarball di Asterisk dipende dai soname di Debian 12); motivo: ADR-0004 e il codice usavano già zipsign.
- ADR-0004: blocco `- **Nota 2026-10-05**:` — nel codice la chiave pubblica di Asterisk sta in `platform_config` (scritta dal wizard dalla sezione `[asterisk]` del TOML) e quella di `yggdrasil` nei default di `install.sh`; "chiave pubblica compilata nel binario" resta l'opzione prevista per il self-update, non realizzato; decisione dell'utente del 2026-10-05: il servizio può scrivere in `/var/lib/yggdrasil` per il self-update diretto, e `install.sh` vi opera solo come utente di servizio.

- [x] **Step 3: `packaging/README.md`**

Sezione nuova "Rilascio", in italiano, con valori reali:
- cosa fanno `ci.yml` e `release.yml`, job per job, e quali script chiamano;
- procedura di primo rilascio per chi gestisce il progetto, a passi numerati: creare il repository GitHub pubblico; generare la coppia di chiavi di release su una macchina fidata con `yggdrasil-sign gen-key`, custodire la privata fuori dal repository; scrivere la riga base64 stampata in `packaging/release-signing.pub.b64` e committarla; creare l'environment `release` (con revisori richiesti, se si vuole un'approvazione manuale) e il secret `YGGDRASIL_SIGNING_KEY_B64` con `base64 -w0` del file della privata; aggiungere il remote e fare il push di `master` e `develop`; creare il tag (`0.1.0` da `master`, `0.1.0-canary.1` da `develop`) e farne il push;
- regole dei tag e relazione con la versione del crate;
- cosa contiene la release e come installare: scaricare `install.sh` dalla release, leggerlo, eseguirlo come root senza parametri; `SHA256SUMS` e attestazione come controlli aggiuntivi; `gh attestation verify` citato solo come possibilità, non provata;
- rotazione o compromissione della chiave: nuova coppia, nuovo file pubblico, nuovo secret; le installazioni esistenti hanno la vecchia chiave in `platform_config` e nel proprio `install.sh`: procedura manuale, dichiarata come limite;
- **cosa non è stato provato**, elenco esplicito: i workflow non sono mai stati eseguiti su GitHub (accettazione dei file, permessi, environment, container `--privileged` con systemd sui runner, tempi, spazio su disco, attestazione, pubblicazione, regole sui rami); la modalità `rendered` del test usa URL locali, non quelli di GitHub; elenco di ciò che va controllato al primo rilascio;
- aggiornare le parti del README che dicevano "i default arrivano con il pezzo 3".

Nessun percorso della home, nessun materiale di chiave, nessuna parentesi angolare nei comandi.

- [x] **Step 4: `STATE.md` e `JOURNAL.md`**

`docs/progress/STATE.md`: riga `Aggiornato:` a `2026-10-05 (packaging, pezzo 3: CI e release)`; voce `- **CI e release** (packaging, pezzo 3; branch `feat/ci-release`): …` prima di `## PROSSIMA AZIONE CONCRETA`; in quella sezione: pezzo 3 completato sul branch, merge NON ancora eseguito (solo dopo conferma dell'utente, nessun push); packaging concluso salvo il primo rilascio reale, che richiede le azioni dell'utente elencate nel README; togliere dal backlog le voci chiuse (default di release vuoti, gate dell'ADR senza `--test-threads=1`, riconciliazione ADR-0001/ADR-0004); aggiungere quelle nuove (workflow mai eseguiti; rotazione della chiave manuale; ARM64); le altre restano invariate.

`docs/progress/JOURNAL.md`: voce `## 2026-10-05 — Packaging, pezzo 3: CI e release` con riferimenti a spec e piano, componenti, decisioni dell'utente (repository non ancora esistente, zipsign più attestazione, una chiave con pubblica nel repository), SHA delle azioni con il comando d'origine, scoperte dei task, verifiche con numeri reali, ciò che resta non provato.

- [x] **Step 5: Commit**

```bash
git add docs/progress/DECISIONS.md packaging/README.md docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: CI e release, ADR corretti, procedura di primo rilascio (packaging, pezzo 3)"
```
