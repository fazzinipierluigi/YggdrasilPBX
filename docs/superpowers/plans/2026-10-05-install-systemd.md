# Installazione e servizio systemd — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Su Debian 12 x86_64 pulita un solo comando installa `yggdrasil` come servizio systemd; dopo wizard e riavvio, senza modifiche manuali a MongoDB, `yggdrasil` scarica Asterisk, lo avvia con la configurazione di telephony e ARI risponde.

**Architecture:** Una sezione `[asterisk]` nel TOML che il wizard copia in `platform_config`; una unit systemd; uno script che compila il tarball di release in un container `debian:12`; uno script di installazione; un test di installazione in un container Debian 12 con systemd che esegue l'intero percorso con artefatti locali.

**Tech Stack:** Rust edition 2024, axum 0.8, serde/toml, Bash, Docker, systemd, MongoDB Community, `yggdrasil-sign` (zipsign).

**Spec:** `docs/superpowers/specs/2026-10-05-install-systemd-design.md`

## Global Constraints

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione (nei test sono ammessi).
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la modifica: prima il test, registrare il rosso, poi il fix.
- Tutti i comandi `cargo test` usano `--no-fail-fast`.
- Nessun binario, tarball o chiave nel repository. Artefatti in `packaging/dist/` (git-ignored). Chiavi fuori dal repo, mai stampate, mai nei log.
- Nessun valore inventato: versioni, hash, digest, nomi di pacchetti e URL di repository si ottengono con comandi e si riportano con il comando d'origine.
- Build di release e test di installazione non entrano nella suite `cargo test`.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?`. Nessuna pipe nei comandi `cargo`. Log in `/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-05-install-systemd/logs/` (percorso assoluto, repo principale). Non usare `/tmp` dell'host: i temporanei degli script stanno sotto `packaging/dist/`.
- Ricerche strutturali: strumenti `codebase-memory-mcp` prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- Unico sistema supportato: Debian 12 x86_64. Nulla viene installato sull'host: `apt`, `systemctl`, `useradd` girano solo dentro container.
- Script bash: `set -euo pipefail`, quoting, container con `--name` univoco, `--init` dove non c'è systemd, `timeout`, rimozione garantita su EXIT/INT/TERM.

## Review Focus

1. `install.sh` con firma non valida: deve fermarsi prima di qualunque modifica al sistema (nessun utente, nessuna directory, nessun pacchetto installato).
2. Seconda esecuzione di `install.sh`: la chiave di sessione non cambia (altrimenti tutte le sessioni decadono) e `config.toml` modificato dall'operatore non viene sovrascritto.
3. Segreti: `YGGDRASIL_SESSION_KEY` e `MONGODB_URI` mai su stdout/stderr né nei log del test; `yggdrasil.env` non leggibile da "other".
4. `systemctl stop yggdrasil`: nessun processo `asterisk` orfano.
5. TOML con sezione `[asterisk]` incompleta o chiave non valida: errore all'avvio, non un wizard che scrive valori a metà.

---

### Task 1: Sezione `[asterisk]` nel TOML e wizard (componente A)

**Files:**
- Modify: `crates/yggdrasil-server/src/config.rs`
- Modify: `crates/yggdrasil-server/src/setup.rs`
- Modify: `crates/yggdrasil-server/src/main.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`
- Test: `crates/yggdrasil-server/tests/config.rs`, `crates/yggdrasil-server/tests/setup_wizard.rs`
- Modify (solo il nuovo campo): `crates/yggdrasil-server/tests/serve.rs`, `crates/yggdrasil-server/tests/lifecycle.rs`

**Interfaces:**
- Produces (usato dai Task 3 e 4):
  - `yggdrasil_server::AsteriskRelease { pub download_url: String, pub version: String, pub public_keys: Vec<String> }` (`Debug, Clone, PartialEq, Eq`);
  - `Config.asterisk_release: Option<AsteriskRelease>`;
  - `yggdrasil_server::setup::wizard_router_with_release(state: AppState, release: Option<AsteriskRelease>) -> Router`; `wizard_router(state)` resta e equivale a `release = None`;
  - `ServerConfigError::InvalidAsteriskRelease { reason: String }`;
  - formato TOML:

    ```toml
    [asterisk]
    download_url = "https://esempio/asterisk-22.11.0-linux-x86_64.tar.gz"
    version = "22.11.0"
    public_keys = ["<base64 di 32 byte>"]
    ```

- [x] **Step 1: Test di configurazione che falliscono**

In fondo a `crates/yggdrasil-server/tests/config.rs`:

```rust
const BASE_CONFIG: &str = r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#;

/// Base64 standard di 32 byte a zero: forma valida di una chiave pubblica.
const VALID_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

#[test]
fn config_without_asterisk_section_has_no_release() {
    let path = write_temp_config(BASE_CONFIG);

    let config = load_config(&path).unwrap();

    assert!(config.asterisk_release.is_none());
}

#[test]
fn config_with_asterisk_section_exposes_the_release() {
    let path = write_temp_config(&format!(
        "{BASE_CONFIG}\n[asterisk]\ndownload_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"{VALID_KEY}\"]\n"
    ));

    let release = load_config(&path).unwrap().asterisk_release.unwrap();

    assert_eq!(release.download_url, "https://esempio/a.tar.gz");
    assert_eq!(release.version, "22.11.0");
    assert_eq!(release.public_keys, vec![VALID_KEY.to_string()]);
}

#[test]
fn asterisk_section_missing_a_field_fails_to_parse() {
    let path = write_temp_config(&format!(
        "{BASE_CONFIG}\n[asterisk]\ndownload_url = \"https://esempio/a.tar.gz\"\npublic_keys = [\"{VALID_KEY}\"]\n"
    ));

    assert!(matches!(
        load_config(&path),
        Err(ServerConfigError::TomlParse { .. })
    ));
}

#[test]
fn asterisk_section_with_invalid_values_is_rejected() {
    for section in [
        format!("download_url = \"\"\nversion = \"22.11.0\"\npublic_keys = [\"{VALID_KEY}\"]"),
        format!("download_url = \"https://esempio/a.tar.gz\"\nversion = \"\"\npublic_keys = [\"{VALID_KEY}\"]"),
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = []".to_string(),
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"non-base64!\"]".to_string(),
        "download_url = \"https://esempio/a.tar.gz\"\nversion = \"22.11.0\"\npublic_keys = [\"AAAA\"]".to_string(),
    ] {
        let path = write_temp_config(&format!("{BASE_CONFIG}\n[asterisk]\n{section}\n"));

        assert!(
            matches!(
                load_config(&path),
                Err(ServerConfigError::InvalidAsteriskRelease { .. })
            ),
            "sezione accettata per errore:\n{section}"
        );
    }
}
```

Se `write_temp_config` accetta `&str` va bene così (`&format!(…)` è `&String`, deref a `&str`).

- [x] **Step 2: Test del wizard che falliscono**

In `crates/yggdrasil-server/tests/setup_wizard.rs`, dopo `step3_writes_placeholder_platform_config_and_cancels_shutdown_token`, aggiungere (importare `wizard_router_with_release` e `yggdrasil_server::AsteriskRelease` accanto agli import esistenti):

```rust
#[tokio::test]
async fn step3_with_release_writes_real_values_and_plain_restart_message() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let release = AsteriskRelease {
        download_url: "https://esempio/asterisk.tar.gz".to_string(),
        version: "22.11.0".to_string(),
        public_keys: vec!["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string()],
    };
    let router = wizard_router_with_release(state.clone(), Some(release));
    complete_step1_and_step2(&router).await;

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_text(response).await;
    assert!(
        !body.contains("aggiorna manualmente"),
        "con la release configurata non va chiesta alcuna modifica manuale: {body}"
    );
    assert!(body.contains("riavvia"), "il messaggio deve chiedere il riavvio: {body}");
    let doc = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(doc.get_str("download_url").unwrap(), "https://esempio/asterisk.tar.gz");
    assert_eq!(doc.get_str("version").unwrap(), "22.11.0");
    let keys: Vec<&str> = doc
        .get_array("public_keys")
        .unwrap()
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert_eq!(keys, vec!["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="]);
}

#[tokio::test]
async fn step3_without_release_still_asks_for_the_manual_update() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let router = wizard_router_with_release(state, None);
    complete_step1_and_step2(&router).await;

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_text(response).await.contains("aggiorna manualmente"));
}
```

- [x] **Step 3: Rosso**

```bash
L=/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-05-install-systemd/logs; mkdir -p $L
cargo test --no-fail-fast -p yggdrasil-server --test config --test setup_wizard > $L/t1-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101` per errore di compilazione (`asterisk_release`, `AsteriskRelease`, `wizard_router_with_release`, `InvalidAsteriskRelease` non esistono). Poiché un errore di compilazione non distingue i test, dopo l'implementazione dimostrare la sensibilità per mutazione (Step 6).

- [x] **Step 4: Implementare la configurazione**

In `crates/yggdrasil-server/src/config.rs`:

```rust
/// Valori della release di Asterisk che il wizard di setup copia in
/// `platform_config`. Servono solo al wizard: a regime la fonte di verità è
/// `platform_config` su MongoDB, e modificare questa sezione dopo il setup non
/// ha effetto.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AsteriskRelease {
    pub download_url: String,
    pub version: String,
    pub public_keys: Vec<String>,
}
```

`RawConfig` guadagna `asterisk: Option<AsteriskRelease>`; `Config` guadagna `pub asterisk_release: Option<AsteriskRelease>`. Nuova variante:

```rust
    #[error("sezione [asterisk] non valida: {reason}")]
    InvalidAsteriskRelease { reason: String },
```

Validazione, chiamata da `load_config` prima di costruire `Config`:

```rust
fn validate_asterisk_release(release: &AsteriskRelease) -> Result<(), ServerConfigError> {
    use base64::Engine;

    let invalid = |reason: String| ServerConfigError::InvalidAsteriskRelease { reason };
    if release.download_url.trim().is_empty() {
        return Err(invalid("download_url è vuoto".to_string()));
    }
    if release.version.trim().is_empty() {
        return Err(invalid("version è vuoto".to_string()));
    }
    if release.public_keys.is_empty() {
        return Err(invalid("public_keys è vuoto".to_string()));
    }
    for (index, encoded) in release.public_keys.iter().enumerate() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| invalid(format!("public_keys[{index}] non è base64 valido: {error}")))?;
        if bytes.len() != 32 {
            return Err(invalid(format!(
                "public_keys[{index}]: attesi 32 byte, trovati {}",
                bytes.len()
            )));
        }
    }
    Ok(())
}
```

In `load_config`: `if let Some(release) = &raw.asterisk { validate_asterisk_release(release)?; }` e `asterisk_release: raw.asterisk` nel `Config`. `base64` è già una dipendenza del crate (usata in `main.rs`): se non è in `[dependencies]` di `crates/yggdrasil-server/Cargo.toml`, riportarlo. In `lib.rs` aggiungere `AsteriskRelease` al `pub use config::{…}`. Nei letterali `Config { … }` di `tests/serve.rs` e `tests/lifecycle.rs` aggiungere `asterisk_release: None`.

- [x] **Step 5: Implementare il wizard**

In `crates/yggdrasil-server/src/setup.rs`:

- `config_step` diventa `async fn config_step(state: AppState, release: Option<crate::AsteriskRelease>) -> Response` (non più estrattore). Nel documento:

```rust
    let (download_url, version, public_keys) = match &release {
        Some(release) => (
            release.download_url.clone(),
            release.version.clone(),
            release.public_keys.clone(),
        ),
        None => (String::new(), String::new(), Vec::new()),
    };
```

  e nel `doc!`: `"download_url": download_url, "public_keys": public_keys, "version": version`.

- Messaggio di risposta: con `release` presente

```rust
            "Setup completato. Riavvia il servizio per attivare tutti i sottosistemi."
```

  altrimenti il testo attuale, invariato.

- Router:

```rust
pub fn wizard_router(state: AppState) -> Router {
    wizard_router_with_release(state, None)
}

pub fn wizard_router_with_release(
    state: AppState,
    release: Option<crate::AsteriskRelease>,
) -> Router {
    // corpo attuale di `wizard_router`, con la sola rotta di configurazione cambiata:
    //   .route(
    //       "/setup/config",
    //       get(config_step_form).post(move |State(state): State<AppState>| {
    //           config_step(state, release.clone())
    //       }),
    //   )
}
```

In `crates/yggdrasil-server/src/main.rs`, ramo di setup mode: `config.asterisk_release.clone()` va letto PRIMA che `config` venga spostato in `run`; usare `wizard_router_with_release(state.clone(), release)`. Il `tracing::info!` finale del ramo di setup mode dipende dalla presenza della release: con release presente `"Setup completato. Riavvia il servizio per attivare tutti i sottosistemi."`, altrimenti il testo attuale. (Il fatto che questo messaggio venga loggato a ogni stop in setup mode è una voce di backlog nota: non correggerla qui.)

- [x] **Step 6: Verde, mutazione, lint**

```bash
cargo test --no-fail-fast -p yggdrasil-server --test config --test setup_wizard > $L/t1-green.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=0`. Poi sensibilità per mutazione, con `CARGO_TARGET_DIR=$PWD/target-mut` (da cancellare alla fine, mai committato), una mutazione alla volta, ripristinando ogni volta:
1. in `load_config` togliere la chiamata a `validate_asterisk_release` → fallisce `asterisk_section_with_invalid_values_is_rejected`;
2. in `config_step` forzare il ramo `None` → fallisce `step3_with_release_writes_real_values_and_plain_restart_message`;
3. in `config_step` usare sempre il messaggio breve → fallisce `step3_without_release_still_asks_for_the_manual_update`.

Log: `$L/t1-mut-1.log`, `-2`, `-3`. Poi:

```bash
cargo test --no-fail-fast -p yggdrasil-server -- --test-threads=1 > $L/t1-crate.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-server --all-targets -- -D warnings > $L/t1-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > $L/t1-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`. Se `fmt` fallisce: `cargo fmt -p yggdrasil-server` e nient'altro.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat: sezione [asterisk] nel TOML, il wizard scrive la release in platform_config"
```

---

### Task 2: Unit systemd e tarball di release (componenti B e C)

**Files:**
- Modify: `.gitignore`
- Create: `packaging/yggdrasil.service`
- Create: `packaging/versions.env`
- Create: `packaging/build-release.sh`
- Create: `packaging/container-build-release.sh`

**Interfaces:**
- Consumes: `asterisk-build/versions.env` (`DEBIAN_IMAGE`), `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.runtime-deps.txt` (se assente: `YGGDRASIL_SIGNING_KEY=… asterisk-build/build.sh` lo rigenera, ~3 minuti), binario `yggdrasil-sign`.
- Produces (usato dai Task 3 e 4), in `packaging/dist/`:
  - `yggdrasil-<VERSIONE>-linux-x86_64.tar.gz`, firmato, contenuto alla radice: `yggdrasil` (0755), `yggdrasil.service`, `runtime-deps.txt`;
  - `yggdrasil-sign-linux-x86_64` (0755) e `yggdrasil-sign-linux-x86_64.sha256` (formato `sha256sum`);
  - `<VERSIONE>` = campo `version` di `crates/yggdrasil-server/Cargo.toml`;
  - `packaging/versions.env` con `RUST_TOOLCHAIN` (versione di Rust usata nel container).

Task esplorativo: il binario non è mai stato compilato in un container Debian 12. Gli script sono un punto di partenza; correggere con la modifica minima e registrare ogni correzione con l'errore che l'ha motivata. Limite indicativo: 5 build fallite, poi BLOCKED.

- [x] **Step 1: Ignorare gli artefatti**

Aggiungere in fondo a `.gitignore`:

```
/packaging/dist
```

- [x] **Step 2: Unit**

Creare `packaging/yggdrasil.service`:

```ini
[Unit]
Description=Yggdrasil PBX
Documentation=https://github.com/
Wants=network-online.target
After=network-online.target mongod.service

[Service]
Type=simple
User=yggdrasil
Group=yggdrasil
EnvironmentFile=/etc/yggdrasil/yggdrasil.env
ExecStart=/var/lib/yggdrasil/current/yggdrasil --config /etc/yggdrasil/config.toml
Restart=on-failure
RestartSec=2
# Asterisk è un sottoprocesso: allo stop termina con il servizio.
KillMode=control-group
TimeoutStopSec=30

NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadWritePaths=/var/lib/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil

[Install]
WantedBy=multi-user.target
```

La riga `Documentation=` va tolta se non si conosce l'URL reale del repository (`git remote -v`): nessun URL inventato.

- [x] **Step 3: Versione della toolchain**

```bash
rustc --version
```

Creare `packaging/versions.env` con il numero di versione stampato (solo `MAJOR.MINOR.PATCH`):

```bash
# Toolchain Rust usata per compilare il tarball di release dentro il container.
# Valore: `rustc --version` della macchina di sviluppo al momento della build.
RUST_TOOLCHAIN=<versione ottenuta>
```

Il file committato non contiene parentesi angolari.

- [x] **Step 4: Script dentro il container**

Creare `packaging/container-build-release.sh` (eseguibile):

```bash
#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: RUST_TOOLCHAIN, HOST_UID, HOST_GID. Sorgenti in /src
# (sola lettura), output in /out, cache di cargo in /out/cache.
set -euo pipefail

trap 'chown -R "$HOST_UID:$HOST_GID" /out' EXIT

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config

export RUSTUP_HOME=/out/cache/rustup CARGO_HOME=/out/cache/cargo
export PATH="$CARGO_HOME/bin:$PATH"
if [ ! -x "$CARGO_HOME/bin/cargo" ]; then
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain "$RUST_TOOLCHAIN"
fi
rustup default "$RUST_TOOLCHAIN"

cd /src
CARGO_TARGET_DIR=/out/cache/target cargo build --release --locked \
    -p yggdrasil-server --bin yggdrasil \
    -p yggdrasil-tools --bin yggdrasil-sign

cp /out/cache/target/release/yggdrasil /out/yggdrasil
cp /out/cache/target/release/yggdrasil-sign /out/yggdrasil-sign-linux-x86_64

# Il binario non deve richiedere una glibc più recente di quella di Debian 12.
if ldd /out/yggdrasil | grep -q 'not found'; then
    echo "librerie mancanti per il binario yggdrasil" >&2
    ldd /out/yggdrasil >&2
    exit 1
fi
```

Se il build richiede pacchetti in più (per esempio `libssl-dev`, `cmake`, `clang`), aggiungerli e riportare l'errore che li ha motivati. Se il binario risulta dipendere da librerie non presenti su Debian 12 minimale (`ldd`), riportare l'elenco: va confrontato con `runtime-deps.txt`.

- [x] **Step 5: Script sull'host**

Creare `packaging/build-release.sh` (eseguibile):

```bash
#!/usr/bin/env bash
# Compila yggdrasil in un container Debian 12 e produce in packaging/dist/ il
# tarball firmato e lo strumento di verifica. Richiede Docker, rete e la
# chiave privata di firma:
#   YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv packaging/build-release.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_SIGNING_KEY:-}" ]; then
    echo "YGGDRASIL_SIGNING_KEY non impostata: indicare il percorso della chiave privata di firma" >&2
    exit 1
fi
if [ ! -f "$YGGDRASIL_SIGNING_KEY" ]; then
    echo "YGGDRASIL_SIGNING_KEY punta a un file inesistente: $YGGDRASIL_SIGNING_KEY" >&2
    exit 1
fi

# shellcheck source=../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"
# shellcheck source=versions.env
. "$here/versions.env"

deps="$repo/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.runtime-deps.txt"
if [ ! -f "$deps" ]; then
    echo "manca $deps: eseguire prima asterisk-build/build.sh" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
if [ -z "$version" ]; then
    echo "versione di yggdrasil-server non trovata in Cargo.toml" >&2
    exit 1
fi

dist="$here/dist"
mkdir -p "$dist/cache"
artifact="yggdrasil-${version}-linux-x86_64"
tarball="$dist/$artifact.tar.gz"
unsigned="$tarball.unsigned"
rm -f "$unsigned" "$tarball" "$dist/yggdrasil" "$dist/yggdrasil-sign-linux-x86_64" "$dist/yggdrasil-sign-linux-x86_64.sha256"

name="yggdrasil-build-release-$$"
trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT INT TERM
timeout -k 10 3600 docker run --rm --init --name "$name" \
    -v "$repo:/src:ro" \
    -v "$here/container-build-release.sh:/container-build-release.sh:ro" \
    -v "$dist:/out" \
    -e RUST_TOOLCHAIN="$RUST_TOOLCHAIN" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    "$DEBIAN_IMAGE" \
    bash /container-build-release.sh

stage="$dist/stage"
rm -rf "$stage"
mkdir -p "$stage"
install -m 0755 "$dist/yggdrasil" "$stage/yggdrasil"
install -m 0644 "$here/yggdrasil.service" "$stage/yggdrasil.service"
install -m 0644 "$deps" "$stage/runtime-deps.txt"
tar -C "$stage" -czf "$unsigned" .
rm -rf "$stage" "$dist/yggdrasil"

cargo run --quiet --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    sign "$YGGDRASIL_SIGNING_KEY" "$unsigned"
mv "$unsigned" "$tarball"
(cd "$dist" && sha256sum yggdrasil-sign-linux-x86_64 > yggdrasil-sign-linux-x86_64.sha256)

echo "tarball firmato: $tarball"
echo "strumento di verifica: $dist/yggdrasil-sign-linux-x86_64"
```

Nota: `/src` è montato in sola lettura e contiene `target/` dell'host; `CARGO_TARGET_DIR` punta altrove, quindi non viene usato. Se `cargo` ha bisogno di scrivere in `/src` (per esempio `Cargo.lock` con `--locked` non dovrebbe), riportarlo.

- [x] **Step 6: Controlli rapidi e build**

```bash
chmod +x packaging/build-release.sh packaging/container-build-release.sh
bash -n packaging/build-release.sh; echo EXIT_CODE=$?
bash -n packaging/container-build-release.sh; echo EXIT_CODE=$?
env -u YGGDRASIL_SIGNING_KEY packaging/build-release.sh > $L/t2-nokey.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_SIGNING_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.priv" packaging/build-release.sh > $L/t2-build.log 2>&1; echo EXIT_CODE=$?
```

Expected: `0`, `0`, `1` (messaggio che nomina la variabile, nessun container avviato), `0`. Misurare la durata della build riuscita.

- [x] **Step 7: Verificare gli artefatti**

```bash
ls -l packaging/dist
cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- verify "$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/dist/yggdrasil-*-linux-x86_64.tar.gz; echo EXIT_CODE=$?
(cd packaging/dist && sha256sum -c yggdrasil-sign-linux-x86_64.sha256); echo EXIT_CODE=$?
gzip -dc packaging/dist/yggdrasil-*-linux-x86_64.tar.gz 2>/dev/null | tar -tv
docker ps --format '{{.Names}} {{.Status}}'
git status --short
```

Expected: `verify` e `sha256sum -c` a `0`; il tarball contiene `./yggdrasil` (rwxr-xr-x), `./yggdrasil.service`, `./runtime-deps.txt`; nessun container residuo; `git status` non mostra nulla sotto `packaging/dist`. Verificare inoltre, in un container `debian:12-slim` usa-e-getta (`$DEBIAN_SLIM_IMAGE`, `--rm --init`, `timeout 300`), che `yggdrasil-sign-linux-x86_64` parta (uscita 2 con il messaggio d'uso) e che `ldd` del binario `yggdrasil` estratto non riporti `not found` dopo l'installazione dei pacchetti di `runtime-deps.txt` — oppure senza, se non servono: riportare quale dei due.

- [x] **Step 8: Commit**

```bash
git add .gitignore packaging/yggdrasil.service packaging/versions.env packaging/build-release.sh packaging/container-build-release.sh
git commit -m "feat: unit systemd e build del tarball di release di yggdrasil in container Debian 12"
```

---

### Task 3: Script di installazione (componente D)

**Files:**
- Create: `packaging/install.sh`

**Interfaces:**
- Consumes: artefatti del Task 2; formato TOML del Task 1; `yggdrasil-sign verify <file-pubblica> <tarball>` (la chiave pubblica su file è di 32 byte grezzi: lo script decodifica il base64 ricevuto in un file temporaneo).
- Produces (usato dal Task 4): `packaging/install.sh` con i parametri
  `--tarball <percorso|URL>`, `--verify-tool <percorso|URL>`, `--verify-tool-sha256 <hex>`, `--public-key <base64>`, `--asterisk-url <URL>`, `--asterisk-version <v>`, `--asterisk-public-key <base64>`, `--mongodb-uri <URI>` (opzionale).
  Codici di uscita: 0 successo; 1 errore; 2 uso errato.
  File e directory creati:

  | Percorso | Proprietario | Modo |
  |---|---|---|
  | `/var/lib/yggdrasil` | `yggdrasil:yggdrasil` | 0750 |
  | `/var/lib/yggdrasil/versions/<ver>/yggdrasil` | `root:root` | 0755 |
  | `/var/lib/yggdrasil/current` → `versions/<ver>` | symlink | — |
  | `/var/lib/yggdrasil/asterisk` | `yggdrasil:yggdrasil` | 0750 |
  | `/etc/yggdrasil` | `root:yggdrasil` | 0750 |
  | `/etc/yggdrasil/asterisk` | `yggdrasil:yggdrasil` | 0700 |
  | `/etc/yggdrasil/yggdrasil.env` | `root:yggdrasil` | 0640 |
  | `/etc/yggdrasil/config.toml` | `root:yggdrasil` | 0640 |
  | `/var/log/yggdrasil` | `yggdrasil:yggdrasil` | 0750 |
  | `/etc/systemd/system/yggdrasil.service` | `root:root` | 0644 |

Questo task scrive lo script e ne prova solo ciò che è provabile senza root e senza toccare l'host (sintassi, analisi statica, rifiuti). L'esecuzione reale avviene nel Task 4, dentro il container. NON eseguire `install.sh` come root sull'host.

- [x] **Step 1: Valori reali per MongoDB**

Ottenere, senza inventare, la serie di MongoDB Community disponibile per Debian 12 (bookworm) e l'URL della chiave del repository, dalla documentazione ufficiale di installazione su Debian (`https://www.mongodb.com/docs/manual/tutorial/install-mongodb-on-debian/`) e verificando che l'indice del repository esista:

```bash
curl -fsSI https://repo.mongodb.org/apt/debian/dists/bookworm/mongodb-org/8.0/Release; echo EXIT_CODE=$?
curl -fsSI https://www.mongodb.org/static/pgp/server-8.0.asc; echo EXIT_CODE=$?
```

Se `8.0` non esiste per bookworm, usare la serie più recente che esiste e riportarlo. La serie va in una variabile in testa allo script (`MONGODB_SERIES`).

- [x] **Step 2: Scrivere lo script**

Creare `packaging/install.sh` (eseguibile). Struttura obbligatoria:

```bash
#!/usr/bin/env bash
# Installa Yggdrasil PBX come servizio systemd su Debian 12 x86_64.
# Uso: install.sh [opzioni] — vedi `install.sh --help`.
set -euo pipefail

# Default della release: vuoti finché il workflow di release non li compila.
# Con un default vuoto il parametro corrispondente è obbligatorio.
DEFAULT_TARBALL=""
DEFAULT_VERIFY_TOOL=""
DEFAULT_VERIFY_TOOL_SHA256=""
DEFAULT_PUBLIC_KEY=""
DEFAULT_ASTERISK_URL=""
DEFAULT_ASTERISK_VERSION=""
DEFAULT_ASTERISK_PUBLIC_KEY=""
MONGODB_SERIES="8.0"
```

Funzioni e ordine dei passi (ogni passo stampa una riga `==> …`):

1. `parse_args`: opzioni sconosciute, valore mancante o parametro obbligatorio assente → messaggio d'uso su stderr, uscita 2. `--help` → uso su stdout, uscita 0.
2. `check_platform`: `id -u` ≠ 0 → errore; `/etc/os-release` con `ID=debian` e `VERSION_ID="12"`, altrimenti errore; `uname -m` = `x86_64`, altrimenti errore. Tutti prima di qualunque modifica.
3. Directory temporanea con `mktemp -d` e `trap` di pulizia su EXIT/INT/TERM.
4. `fetch <percorso|URL> <destinazione>`: URL `http://`/`https://` con `curl -fsSL`, altrimenti copia del file locale. Se `curl` manca: `apt-get install -y curl ca-certificates` (unica modifica ammessa prima della verifica della firma).
5. Strumento di verifica: `fetch`, `echo "<sha256>  <file>" | sha256sum -c -`, `chmod +x`.
6. Tarball: `fetch`; chiave pubblica: `printf '%s' "$public_key" | base64 -d > "$tmp/release.pub"`; `"$tmp/yggdrasil-sign" verify "$tmp/release.pub" "$tmp/release.tar.gz"`. Fallimento → errore `verifica della firma del tarball fallita`, uscita 1, nessun'altra modifica.
7. Estrazione nella directory temporanea: `gzip -dc` + `tar -x`, ignorando solo il codice 2 di gzip (dati finali = firma) tramite `PIPESTATUS`; controllo che esistano `yggdrasil`, `yggdrasil.service`, `runtime-deps.txt`.
8. Versione: `"$tmp/extract/yggdrasil" --version` NON esiste oggi nel binario: la versione si ricava dal nome del tarball? No: il nome può essere arbitrario con `--tarball`. Il tarball del Task 2 va esteso con un file `VERSION` (una riga) e questo script lo legge. Modificare `packaging/build-release.sh` di conseguenza (`printf '%s\n' "$version" > "$stage/VERSION"`), rifare la build del Task 2 e riportarlo. `VERSION` deve corrispondere a `^[0-9A-Za-z.+-]+$`, altrimenti errore.
9. Pacchetti: `apt-get update`, poi `apt-get install -y --no-install-recommends` dei pacchetti di `runtime-deps.txt` (righe non `#`).
10. MongoDB, solo senza `--mongodb-uri`: `gnupg` se serve; chiave in `/usr/share/keyrings/mongodb-server-$MONGODB_SERIES.gpg` (`gpg --dearmor`), riga `deb [ signed-by=… ] http://repo.mongodb.org/apt/debian bookworm/mongodb-org/$MONGODB_SERIES main` in `/etc/apt/sources.list.d/mongodb-org-$MONGODB_SERIES.list`, `apt-get update`, `apt-get install -y mongodb-org`, `systemctl enable --now mongod`; `mongodb_uri="mongodb://localhost:27017/"`. Se `mongod` è già installato, non reinstallare.
11. Utente: `getent passwd yggdrasil` assente → `useradd --system --user-group --no-create-home --home-dir /var/lib/yggdrasil --shell /usr/sbin/nologin yggdrasil`.
12. Directory e binario come da tabella (`install -d -o … -g … -m …`); binario con `install -o root -g root -m 0755`; symlink atomico: `ln -sfn "versions/$version" /var/lib/yggdrasil/current.new && mv -T /var/lib/yggdrasil/current.new /var/lib/yggdrasil/current`.
13. `yggdrasil.env`: SOLO se non esiste. Chiave: `head -c 64 /dev/urandom | base64 -w0`. Scrittura con `umask 027` in un file temporaneo nella stessa directory, `chown root:yggdrasil`, `chmod 0640`, `mv`. Il contenuto non passa mai da stdout né da argomenti di comando visibili in `ps` (usare un here-document verso il file). Se esiste: riga `==> /etc/yggdrasil/yggdrasil.env esiste già: non modificato`.
14. `config.toml`: SOLO se non esiste, stesso metodo, con:

    ```toml
    [server]
    mode = "direct_http"
    bind_addr = "127.0.0.1"
    http_port = 8080
    tenant_routing = "segment"

    [logging]
    path = "/var/log/yggdrasil/yggdrasil.log"

    [asterisk]
    download_url = "<asterisk-url>"
    version = "<asterisk-version>"
    public_keys = ["<asterisk-public-key>"]
    ```

    I tre valori vengono dai parametri. Prima di scriverli rifiutare (uscita 2) valori che contengono `"`, `\` o a-capo: finirebbero in un TOML malformato.
15. Unit: `install -o root -g root -m 0644` in `/etc/systemd/system/yggdrasil.service`, `systemctl daemon-reload`, `systemctl enable yggdrasil`.
16. Messaggio finale: passi successivi (`systemctl start yggdrasil`, wizard su `http://127.0.0.1:8080/setup`, poi `systemctl restart yggdrasil`). Nessun segreto.

Vincoli: mai `echo`/`printf` della chiave di sessione o dell'URI di MongoDB su stdout/stderr; mai `set -x`; ogni comando che può fallire in silenzio ha un controllo esplicito.

- [x] **Step 3: Controlli senza root**

```bash
chmod +x packaging/install.sh
bash -n packaging/install.sh; echo EXIT_CODE=$?
command -v shellcheck && shellcheck packaging/install.sh > $L/t3-shellcheck.log 2>&1; echo EXIT_CODE=$?
packaging/install.sh --help > $L/t3-help.log 2>&1; echo EXIT_CODE=$?
packaging/install.sh --opzione-inesistente > $L/t3-unknown.log 2>&1; echo EXIT_CODE=$?
packaging/install.sh > $L/t3-noargs.log 2>&1; echo EXIT_CODE=$?
packaging/install.sh --tarball x --verify-tool x --verify-tool-sha256 x --public-key x --asterisk-url x --asterisk-version x --asterisk-public-key x > $L/t3-nonroot.log 2>&1; echo EXIT_CODE=$?
ls /var/lib/yggdrasil /etc/yggdrasil 2>&1
```

Expected: `bash -n` 0; `shellcheck` 0 se installato (se non lo è, dirlo: non installarlo); `--help` 0; opzione sconosciuta 2; nessun argomento 2 (parametri obbligatori mancanti); ultima esecuzione 1 con un messaggio che dice che serve root (l'host è Arch e non root: si ferma al controllo di piattaforma); `ls` conferma che sull'host non è stato creato nulla.

- [x] **Step 4: Aggiornare la build per `VERSION`**

Modificare `packaging/build-release.sh` (riga `printf '%s\n' "$version" > "$stage/VERSION"` con `chmod 0644`), rieseguire la build (Task 2, Step 6) e verificare che il tarball contenga `./VERSION`.

- [x] **Step 5: Commit**

```bash
git add packaging/install.sh packaging/build-release.sh
git commit -m "feat: install.sh, installazione di yggdrasil come servizio systemd su Debian 12"
```

---

### Task 4: Test di installazione in container con systemd (componente E)

**Files:**
- Create: `packaging/test/Dockerfile`
- Create: `packaging/install-test.sh`
- Create: `packaging/test/in-container-test.sh`
- Modify (solo se il test lo richiede): `packaging/install.sh`, `packaging/yggdrasil.service`, `packaging/build-release.sh`, `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs` e relativo test, altri `src/` con test nel proprio crate.

**Interfaces:**
- Consumes: artefatti dei Task 2–3 in `packaging/dist/`; tarball di Asterisk in `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz` (se assente: `asterisk-build/build.sh`); chiave pubblica di sviluppo `~/.config/yggdrasil-dev/asterisk-signing.pub` (32 byte grezzi → base64 con `base64 -w0`; la chiave PUBBLICA può comparire nei log, la privata mai); `asterisk-build/versions.env`.
- Produces: `packaging/install-test.sh`, codice 0 solo se tutte le verifiche passano. Variabile richiesta: `YGGDRASIL_VERIFY_KEY` (percorso della chiave pubblica).

Task esplorativo: è la prima volta che il servizio parte sotto systemd con un Asterisk reale e i file di telephony. Ciclo "esegui, leggi l'errore, correggi". Ogni scoperta che tocca codice di produzione: prima un test che fallisce nel crate interessato, poi la modifica. Non indebolire le verifiche per farle passare. Ogni allentamento dell'hardening della unit va motivato con il sintomo. Limite indicativo: 10 esecuzioni fallite, poi DONE_WITH_CONCERNS o BLOCKED con lo stato esatto.

- [x] **Step 1: Immagine di test**

Creare `packaging/test/Dockerfile`:

```dockerfile
ARG BASE
FROM ${BASE}
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends systemd systemd-sysv dbus ca-certificates curl python3 procps iproute2 \
    && rm -rf /var/lib/apt/lists/* \
    && systemctl mask getty.target console-getty.service
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
```

`BASE` = `DEBIAN_IMAGE` di `asterisk-build/versions.env`.

- [x] **Step 2: Script sull'host**

Creare `packaging/install-test.sh` (eseguibile). Comportamento obbligatorio:

- controlla `YGGDRASIL_VERIFY_KEY` e la presenza di tutti gli artefatti; messaggi chiari se mancano;
- directory di lavoro `mktemp -d packaging/dist/install-test.XXXXXX` con dentro `artifacts/` (tarball di yggdrasil, strumento di verifica, tarball di Asterisk, `install.sh`, `in-container-test.sh`);
- `docker build -t yggdrasil-install-test --build-arg BASE="$DEBIAN_IMAGE" packaging/test`;
- container con systemd: `docker run -d --name "$name" --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock -v "$work/artifacts:/artifacts:ro" yggdrasil-install-test` (se questa combinazione non avvia systemd sull'host, provare `--cgroupns=private` senza il mount di `/sys/fs/cgroup` e riportare quale funziona);
- attesa che `docker exec "$name" systemctl is-system-running --wait` risponda `running` o `degraded` (timeout 120 s);
- `timeout -k 10 1800 docker exec -e … "$name" bash /artifacts/in-container-test.sh`, passando per variabili d'ambiente: SHA-256 dello strumento di verifica, chiave pubblica in base64, versione di Asterisk;
- `trap` su EXIT/INT/TERM: `docker rm -f "$name"`, rimozione della directory di lavoro;
- in caso di fallimento, prima della pulizia: `docker exec "$name" journalctl -u yggdrasil --no-pager -n 200` e gli ultimi log di Asterisk su stderr;
- il codice di uscita è quello di `in-container-test.sh`.

- [x] **Step 3: Script dentro il container**

Creare `packaging/test/in-container-test.sh` (eseguibile), `set -euo pipefail`, con una funzione `check "<descrizione>" <comando…>` che stampa `OK …` / `FALLITO …` e fa fallire lo script. Sequenza:

1. Server HTTP locale per gli artefatti: `python3 -m http.server 18080 --bind 127.0.0.1 --directory /artifacts &` (terminato in `trap`).
2. **Prova negativa**: genera una chiave pubblica diversa (32 byte casuali in base64), esegue `install.sh` con quella → deve uscire con codice ≠ 0 e messaggio `verifica della firma del tarball fallita`; `check` che NON esistano `/var/lib/yggdrasil/current`, l'utente `yggdrasil`, `/etc/yggdrasil`.
3. **Installazione**: `bash /artifacts/install.sh --tarball http://127.0.0.1:18080/<tarball> --verify-tool http://127.0.0.1:18080/yggdrasil-sign-linux-x86_64 --verify-tool-sha256 … --public-key … --asterisk-url http://127.0.0.1:18080/asterisk-<v>-linux-x86_64.tar.gz --asterisk-version <v> --asterisk-public-key …` con output su `/root/install-1.log`; `check` codice 0; `check` che il log non contenga la chiave di sessione né la stringa `mongodb://`.
4. `check` proprietari e modi della tabella del Task 3 (`stat -c '%U:%G %a'`), `systemctl is-enabled yggdrasil`, `systemctl is-active mongod`.
5. `systemctl start yggdrasil`; attesa di `GET http://127.0.0.1:8080/healthz` = 200 (max 60 s); `check` che il processo giri come utente `yggdrasil`.
6. **Wizard** via `curl`, form `application/x-www-form-urlencoded`:
   - `POST /setup/platform-admin` con `display_name=Ops+Root&username=root&password=password123` → 200;
   - `POST /setup/tenant` con `tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123` → 200;
   - `POST /setup/config` (corpo vuoto) → 200, corpo senza `aggiorna manualmente`.
   Dopo lo step di configurazione il processo termina con codice 0 (il wizard cancella il token di shutdown): attendere `systemctl is-active yggdrasil` ≠ `active` (max 30 s).
7. `systemctl start yggdrasil`; attesa `/healthz` 200 (max 60 s).
8. **Asterisk**: attesa (max 300 s) di `/var/lib/yggdrasil/asterisk/versions/asterisk/<v>/asterisk` e di un processo `asterisk` dell'utente `yggdrasil`.
9. **ARI**: credenziali da MongoDB con `mongosh --quiet --eval` sul database di controllo `yggdrasil_control`, collezione `platform_config`, `_id: "asterisk"` (senza stampare la password: la si assegna a una variabile); `curl -u` su `http://127.0.0.1:8088/ari/asterisk/info` → 200 (max 60 s).
10. **Stabilità**: PID di `asterisk` invariato dopo 35 s (tre intervalli di health check da 10 s più margine) e `systemctl show yggdrasil -p NRestarts` = 0.
11. **Moduli**: per `pbx_config.so`, `app_queue.so`, `res_pjsip.so`: `GET /ari/asterisk/modules/<nome>` → campo `status` = `Running`.
12. **SIP**: `ss -lun` mostra una porta in ascolto su `:5060`.
13. **Idempotenza**: SHA-256 di `yggdrasil.env` e `config.toml` prima; seconda esecuzione di `install.sh` con gli stessi parametri → codice 0; SHA-256 invariati; `systemctl restart yggdrasil` → `/healthz` 200 e ARI 200.
14. **Stop**: `systemctl stop yggdrasil` → entro 35 s nessun processo `asterisk` (`pgrep -x asterisk` vuoto).
15. `check` permessi: `yggdrasil.env` non leggibile da "other" (`stat -c %a` termina con `0`).

Riga finale: `test di installazione superato`.

- [x] **Step 4: Eseguire e iterare**

```bash
chmod +x packaging/install-test.sh packaging/test/in-container-test.sh
bash -n packaging/install-test.sh; echo EXIT_CODE=$?
bash -n packaging/test/in-container-test.sh; echo EXIT_CODE=$?
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test.sh > $L/t4-run-1.log 2>&1; echo EXIT_CODE=$?
docker ps --format '{{.Names}} {{.Status}}'
```

Numerare i log (`t4-run-1.log`, `t4-run-2.log`, …). Per ogni fallimento: sintomo (riga del log) → causa → modifica. Regole:
- difetto in `install.sh`, nella unit o negli script: correggerlo lì;
- difetto nel codice Rust (configurazione minima di Asterisk, supervisor, updater, wizard): test rosso nel crate, modifica, `cargo test --no-fail-fast -p <crate> -- --test-threads=1` su file, poi nuova build di release (Task 2, Step 6);
- Asterisk che rifiuta un file generato da telephony con zero interni e zero code: è un difetto di `crates/yggdrasil-telephony/src/config_gen.rs`, stessa regola (test rosso, modifica);
- se `ProtectSystem=strict` o un'altra opzione di hardening impedisce il funzionamento: allentare solo quell'opzione o aggiungere il percorso a `ReadWritePaths`, con il sintomo nel report;
- dopo ogni esecuzione `docker ps` non deve mostrare container del test.

- [x] **Step 5: Interruzione e verifica finale**

```bash
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test.sh > $L/t4-sigterm.log 2>&1 &
```

Dopo ~20 s inviare SIGTERM al processo; poi `docker ps` deve essere vuoto e `packaging/dist/install-test.*` assente. Infine:

```bash
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test.sh > $L/t4-final.log 2>&1; echo EXIT_CODE=$?
cargo test --no-fail-fast -p yggdrasil-server -p yggdrasil-asterisk-supervisor -p yggdrasil-telephony -- --test-threads=1 > $L/t4-tests.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > $L/t4-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > $L/t4-fmt.log 2>&1; echo EXIT_CODE=$?
git status --short
```

Expected: tutti `EXIT_CODE=0`; `t4-final.log` termina con `test di installazione superato`; nel log non compaiono la chiave di sessione, la password ARI né la chiave privata.

- [x] **Step 6: Commit**

```bash
git add packaging/test packaging/install-test.sh packaging/install.sh packaging/yggdrasil.service packaging/build-release.sh crates
git commit -m "feat: test di installazione in container Debian 12 con systemd, percorso completo fino ad ARI"
```

Aggiungere solo i file realmente modificati. Se ci sono modifiche a codice Rust, committarle separatamente PRIMA, con un messaggio `fix: …` che descrive il difetto.

---

### Task 5: Documentazione e verifica finale

**Files:**
- Create: `packaging/README.md`
- Modify: `asterisk-build/README.md` (solo il rimando al nuovo README, se utile)
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: commit dei Task 1–4 e i report `task-N-report.md` in `/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-05-install-systemd/`.
- Produces: niente.

- [x] **Step 1: Suite completa**

```bash
cargo test --workspace -- --test-threads=1 > $L/t5-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > $L/t5-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > $L/t5-fmt.log 2>&1; echo EXIT_CODE=$?
git diff $(git merge-base develop HEAD)..HEAD -- ':(glob)crates/*/src/**' > $L/t5-src.diff; echo EXIT_CODE=$?
grep -n '^+.*\(\.unwrap()\|\.expect(\|panic!(\)' $L/t5-src.diff; echo EXIT_CODE=$?
```

Expected: i primi quattro `0`; il `grep` non stampa righe (`EXIT_CODE=1`). Totale dei test = somma dei `N passed` delle righe `test result:`; è superiore a 341 (almeno +6 dal Task 1); riportare il numero esatto. Se qualcosa fallisce: BLOCKED, senza toccare i documenti.

- [x] **Step 2: `packaging/README.md`**

Guida in italiano, con valori reali presi da script e report:
- cosa c'è nella directory e cosa produce ciascuno script;
- build di release: prerequisiti (Docker, rete, chiave di firma, artefatti di `asterisk-build/`), comando, artefatti, durata misurata;
- installazione: sistema supportato (solo Debian 12 x86_64), parametri di `install.sh` con un esempio completo a percorsi/URL d'esempio (nessuna parentesi angolare nei comandi), cosa fa passo per passo, tabella di file e directory con proprietari e modi, idempotenza;
- primo avvio: `systemctl start`, wizard, riavvio; dove sono i log; TLS lasciato all'operatore (`[server]`);
- sezione `[asterisk]` del TOML: serve solo al wizard, dopo il setup vale `platform_config`;
- unit: opzioni di hardening attive e ogni allentamento con la sua motivazione;
- test di installazione: comando, cosa verifica, perché `--privileged`, durata;
- sicurezza: dove stanno i segreti, permessi, verifica della firma, default di release ancora vuoti (pezzo 3);
- limiti noti: quelli emersi dai task, più self-update, disinstallazione, ARM64, altre distribuzioni, chiamata SIP end-to-end.

Nessun percorso della home dell'utente, nessun materiale di chiave.

- [x] **Step 3: `STATE.md` e `JOURNAL.md`**

`docs/progress/STATE.md`: riga `Aggiornato:` a `2026-10-05 (packaging, pezzo 2: installazione e servizio systemd)`; voce `- **Installazione e servizio systemd** (packaging, pezzo 2; branch `feat/install-systemd`): …` prima di `## PROSSIMA AZIONE CONCRETA` (sezione `[asterisk]` e wizard, unit, build di release, `install.sh`, test di installazione con cosa verifica, scoperte, totale dei test reale); in `## PROSSIMA AZIONE CONCRETA`: pezzo 2 completato sul branch, merge NON ancora eseguito (solo dopo conferma dell'utente, nessun push), resta il pezzo 3 (workflow di release CI, default di `install.sh`, riconciliazione ADR-0001/ADR-0004); la voce "prima voce del pezzo 2: smoke test con la configurazione completa di telephony" va chiusa se il test di installazione l'ha coperta; le voci di backlog che questo pezzo chiude vanno tolte, quelle nuove aggiunte, le altre restano invariate.

`docs/progress/JOURNAL.md`: voce `## 2026-10-05 — Packaging, pezzo 2: installazione e servizio systemd` con riferimenti a spec e piano, componenti, decisioni dell'utente (script da GitHub, MongoDB installato dallo script, container con systemd, sezione TOML), ogni scoperta dei Task 2–4 (sintomo, causa, modifica), verifiche finali con numeri reali, cosa resta.

Ogni affermazione corrisponde a un commit o a un log.

- [x] **Step 4: Commit**

```bash
git add packaging/README.md asterisk-build/README.md docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: installazione e servizio systemd, guida e stato (packaging, pezzo 2)"
```
