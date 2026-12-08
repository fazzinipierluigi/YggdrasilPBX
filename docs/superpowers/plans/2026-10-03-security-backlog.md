# Pulizia backlog sicurezza Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Risolvere le 4 voci di backlog taggate sicurezza (elevazione breakglass mai consultata, `import_permissions` senza guardia su inventario vuoto, `ari_password` stampabile in chiaro, `pjsip.conf`/`queues.conf` senza permessi restrittivi) e documentare il meccanismo breakglass.

**Architecture:** Un nuovo estrattore `Elevated` in `yggdrasil-acl`, popolato da un'unica query Mongo aggiuntiva nel middleware `authenticate_tenant_user` già esistente, consultato da `Authorized` con un fallback sicuro (mai elevare se il contesto manca). Tre fix isolati e indipendenti (guardia su `import_permissions`, redazione `Debug`, permessi file) che riusano pattern già presenti nel codice. Un file di documentazione nuovo.

**Tech Stack:** Rust, `axum` (estrattori), `mongodb` (query breakglass esistente, nessuna nuova collezione), `std::os::unix::fs::PermissionsExt` (già in uso altrove nel progetto).

**Spec:** `docs/superpowers/specs/2026-10-03-security-backlog-design.md`

## Global Constraints

- `Elevated` (nuovo tipo in `yggdrasil-acl`): se `Extension<Elevated>` manca dalla request, `Authorized` tratta l'utente come NON elevato (`false`) — mai un hard error, a differenza di `EffectiveRoles`/`RequiredPermission` (quelli restano `AclRejection::MissingContext`).
- Quando elevato, il livello effettivo è `Level::Scrittura` su QUALUNQUE modulo richiesto — `BreakglassGrant` non ha (e non guadagna) un campo `module`, l'elevazione è per costruzione globale-ai-moduli.
- La guardia su `import_permissions` controlla ESCLUSIVAMENTE `inventory::iter::<PermissionDeclaration>().count()` — il parametro `additional` non entra nel controllo, anche se non vuoto.
- La redazione `Debug` copre SOLO `ari_password`, mai `ari_username`, su entrambi `SupervisorConfig` e `RawSupervisorConfig`.
- Permessi `0o600` SOLO su `pjsip.conf` e `queues.conf` — `extensions.conf` resta senza restrizione.
- `docs/breakglass.md`: esattamente 6 sezioni (cos'è, come attivarlo oggi, cosa succede quando attivo, come verificarlo, rischi e mitigazioni, fuori scope).
- Zero `unwrap()`/`expect()`/`panic!()` in `src/`.
- `cargo test --workspace -- --test-threads=1` verde con l'exit code verificato esplicitamente (senza pipe/troncamento — problema reale capitato più volte nel pezzo precedente), `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` verdi.
- Nessun `Co-Authored-By`/riferimento Claude/Anthropic in nessun commit.

## Review Focus

- **Un breakglass tenant-scoped non deve elevare in un tenant diverso** — `is_elevated` già lo garantisce a livello di libreria, ma la nuova integrazione nel middleware deve esporlo correttamente end-to-end. Test nel Task 2.
- **Un breakglass già scaduto non deve elevare** — stesso motivo, va ripinnato al livello della nuova integrazione, non solo a livello di libreria (dove è già testato). Test nel Task 2.
- **La guardia su `import_permissions` deve bloccare SIA la creazione SIA la cancellazione** — un inventario vuoto in un redeploy con un bug (binario che perde il link a un crate che dichiara permessi) non deve svuotare silenziosamente la collezione esistente. Test nel Task 3 (verificato: zero scritture di ogni tipo).
- **La redazione `Debug` deve valere anche sull'uso realistico** (`{:?}` sull'intero struct passato a un logger, non solo su un metodo dedicato) — altrimenti un futuro `tracing::debug!("{config:?}")` tornerebbe a esporre la password. Test nel Task 4.
- **I permessi su `pjsip.conf` devono essere corretti anche alla RIGENERAZIONE, non solo alla prima scrittura** — `generate_config` viene richiamata ad ogni scrittura CRUD nel pezzo Extensions/Trunks/Queues; se il file esiste già con permessi sbagliati (es. creato da un processo precedente con umask diverso), la rigenerazione deve comunque riportarlo a 0600. Test nel Task 5 (permessi scorretti pre-impostati a mano prima di chiamare `generate_config`).

---

## File Structure

- **Modify** `crates/yggdrasil-acl/src/extractor.rs` — nuovo tipo `Elevated`, `Authorized` lo consulta.
- **Modify** `crates/yggdrasil-acl/src/lib.rs` — esporta `Elevated`.
- **Modify** `crates/yggdrasil-server/src/auth.rs` — `authenticate_tenant_user` chiama `is_elevated` e inietta `Elevated`.
- **Modify** `crates/yggdrasil-acl/src/permission.rs` — guardia su inventario vuoto in `import_permissions`.
- **Modify** `crates/yggdrasil-acl/src/error.rs` — nuova variante `AclError::EmptyPermissionInventory`.
- **Modify** `crates/yggdrasil-asterisk-supervisor/src/config.rs` — `impl Debug` a mano per `SupervisorConfig`.
- **Modify** `crates/yggdrasil-asterisk-supervisor/src/platform_config.rs` — `impl Debug` a mano per `RawSupervisorConfig`.
- **Modify** `crates/yggdrasil-telephony/src/config_gen.rs` — permessi `0600` su `pjsip.conf`/`queues.conf`.
- **Create** `docs/breakglass.md` — documentazione del meccanismo.
- **Modify** `crates/yggdrasil-acl/tests/extractor.rs`, `crates/yggdrasil-server/tests/auth.rs`, `crates/yggdrasil-telephony/tests/config_gen.rs` — nuovi test.
- **Create** `crates/yggdrasil-acl/tests/permission_empty_inventory.rs` — nuovo file di test (binario separato, inventario naturalmente vuoto).

---

### Task 1: `Elevated` — nuovo estrattore consultato da `Authorized`

**Files:**
- Modify: `crates/yggdrasil-acl/src/extractor.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs:28` (riga `pub use extractor::{...}`)
- Test: `crates/yggdrasil-acl/tests/extractor.rs`

**Interfaces:**
- Consuma: nessuna interfaccia da task precedenti (primo task del piano).
- Produce: `pub struct Elevated(pub bool)` in `yggdrasil-acl`, re-esportato dal crate. `Authorized::from_request_parts` modificato per consultarlo. Consumato da Task 2 (`yggdrasil-server`).

- [x] **Step 1: Scrivi i test falliti**

In `crates/yggdrasil-acl/tests/extractor.rs`, aggiungi `Elevated` all'import esistente (riga 8-10, diventa `use yggdrasil_acl::{Authorized, EffectiveRoles, Elevated, GrantEntry, Level, Module, RequiredPermission, Role};`), poi aggiungi questo helper dopo la funzione `app` esistente:

```rust
fn app_elevated(roles: Vec<Role>, required: RequiredPermission, elevated: bool) -> Router {
    Router::new()
        .route("/protected", get(handler))
        .route_layer(Extension(required))
        .layer(Extension(EffectiveRoles(roles)))
        .layer(Extension(Elevated(elevated)))
}
```

E questi due test in fondo al file:

```rust
#[tokio::test]
async fn returns_200_when_elevated_regardless_of_role_level() {
    let required = RequiredPermission {
        module: Module::Extensions,
        level: Level::Scrittura,
    };
    // Nessun ruolo concede nulla su Extensions: senza elevazione sarebbe 403.
    let app = app_elevated(vec![], required, true);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn returns_403_when_explicitly_not_elevated_and_role_insufficient() {
    let required = RequiredPermission {
        module: Module::Extensions,
        level: Level::Scrittura,
    };
    let app = app_elevated(
        vec![role_with(Module::Extensions, Level::Lettura)],
        required,
        false,
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
```

- [x] **Step 2: Esegui i test, verifica che falliscano**

Run: `cargo test -p yggdrasil-acl --test extractor -- --test-threads=1`
Expected: FAIL — errore di compilazione, `Elevated` non esiste ancora in `yggdrasil_acl`.

- [x] **Step 3: Implementa `Elevated` e aggiorna `Authorized`**

In `crates/yggdrasil-acl/src/extractor.rs`, aggiungi dopo `pub struct EffectiveRoles(pub Vec<Role>);`:

```rust
/// Esito della consultazione di un grant breakglass attivo (vedi
/// `yggdrasil_acl::is_elevated`) per l'utente/tenant della request corrente.
/// A differenza di [`EffectiveRoles`], la sua assenza NON è un errore: un
/// contesto senza questa `Extension` è semplicemente "non elevato" — il
/// breakglass è un bonus opzionale, non un prerequisito per determinare un
/// permesso di base.
#[derive(Debug, Clone, Copy)]
pub struct Elevated(pub bool);
```

Sostituisci il corpo di `from_request_parts`:

```rust
async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
    let Extension(required) = Extension::<RequiredPermission>::from_request_parts(parts, state)
        .await
        .map_err(|_| AclRejection::MissingContext)?;
    let Extension(EffectiveRoles(roles)) =
        Extension::<EffectiveRoles>::from_request_parts(parts, state)
            .await
            .map_err(|_| AclRejection::MissingContext)?;
    let elevated = Extension::<Elevated>::from_request_parts(parts, state)
        .await
        .map(|Extension(Elevated(value))| value)
        .unwrap_or(false);

    let actual = if elevated {
        Level::Scrittura
    } else {
        effective_level(&roles, required.module)
    };
    if actual >= required.level {
        Ok(Authorized)
    } else {
        Err(AclRejection::Forbidden {
            module: required.module,
            required: required.level,
            actual,
        })
    }
}
```

In `crates/yggdrasil-acl/src/lib.rs`, cambia la riga:
```rust
pub use extractor::{AclRejection, Authorized, EffectiveRoles, RequiredPermission};
```
in:
```rust
pub use extractor::{AclRejection, Authorized, EffectiveRoles, Elevated, RequiredPermission};
```

- [x] **Step 4: Esegui i test, verifica che passino**

Run: `cargo test -p yggdrasil-acl --test extractor -- --test-threads=1`
Expected: PASS, 6 test (4 esistenti + 2 nuovi). I 4 test esistenti (che non applicano nessun layer `Elevated`) devono continuare a passare esattamente come prima — sono la prova che il fallback a `false` in assenza del contesto funziona.

- [x] **Step 5: Verifica l'intero crate**

Run: `cargo test -p yggdrasil-acl -- --test-threads=1`
Expected: PASS, nessuna regressione negli altri file di test del crate.

- [x] **Step 6: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-acl/src/extractor.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/extractor.rs
git commit -m "feat(yggdrasil-acl): Elevated consultato da Authorized per l'elevazione breakglass"
```

---

### Task 2: `authenticate_tenant_user` popola `Elevated`

**Files:**
- Modify: `crates/yggdrasil-server/src/auth.rs`
- Test: `crates/yggdrasil-server/tests/auth.rs`

**Interfaces:**
- Consuma: `yggdrasil_acl::{Elevated, is_elevated}` (Task 1 + libreria preesistente, firma: `is_elevated(ctx: &MongoContext, user_id: &str, tenant: &TenantSlug) -> Result<bool, AclError>`).
- Produce: `Extension<Elevated>` iniettata sulla request da `authenticate_tenant_user`, consumata da `Authorized` (Task 1) in produzione reale.

- [x] **Step 1: Scrivi i test falliti**

In `crates/yggdrasil-server/tests/auth.rs`, aggiungi `Elevated` all'import esistente (riga 12, diventa `use yggdrasil_acl::{EffectiveRoles, Elevated};`), poi aggiungi questo handler accanto a `echo_roles`:

```rust
async fn echo_elevated(Extension(Elevated(elevated)): Extension<Elevated>) -> impl IntoResponse {
    elevated.to_string()
}
```

Aggiungi la rotta nel `test_router` esistente:
```rust
fn test_router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/whoami", get(echo_roles))
        .route("/elevated-status", get(echo_elevated));
    // ... resto invariato
}
```

Aggiungi questi due test in fondo al file:

```rust
#[tokio::test]
async fn request_with_active_global_breakglass_grant_reports_elevated() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();

    yggdrasil_acl::activate_breakglass(
        &state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "root-admin".to_string(),
            elevated_user: "user-1".to_string(),
            scope: yggdrasil_acl::BreakglassScope::Global,
            reason: "test".to_string(),
            expires_at: mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() + Duration::from_secs(1800),
            ),
        },
        true,
    )
    .await
    .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "true".as_bytes());
}

#[tokio::test]
async fn request_without_any_breakglass_grant_reports_not_elevated() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "false".as_bytes());
}

#[tokio::test]
async fn tenant_scoped_breakglass_grant_does_not_elevate_in_a_different_tenant() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    insert_active_tenant(&state, "other").await;
    let other_db = state.mongo.tenant(&TenantSlug::parse("other").unwrap());
    let session = create_session(
        &other_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();

    // Grant valido ma scoped solo su "acme" — la request arriva su "other".
    yggdrasil_acl::activate_breakglass(
        &state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "root-admin".to_string(),
            elevated_user: "user-1".to_string(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(TenantSlug::parse("acme").unwrap()),
            reason: "test".to_string(),
            expires_at: mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() + Duration::from_secs(1800),
            ),
        },
        false,
    )
    .await
    .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/other/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "false".as_bytes());
}

#[tokio::test]
async fn expired_breakglass_grant_does_not_elevate() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();

    // `activate_breakglass` rifiuta expires_at nel passato (validate_expiry) —
    // per simulare un grant scaduto bisogna scrivere il documento grezzo
    // direttamente, bypassando la validazione applicativa (esattamente come
    // farebbe un inserimento manuale, lo scenario che la spec descrive come
    // unico modo di attivazione reale oggi).
    state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("breakglass_grants")
        .insert_one(mongodb::bson::doc! {
            "activated_by": "root-admin",
            "elevated_user": "user-1",
            "tenant_scope": mongodb::bson::Bson::Null,
            "reason": "test",
            "activated_at": mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() - Duration::from_secs(120),
            ),
            "expires_at": mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() - Duration::from_secs(60),
            ),
        })
        .await
        .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "false".as_bytes());
}
```

- [x] **Step 2: Esegui i test, verifica che falliscano**

Run: `cargo test -p yggdrasil-server --test auth -- --test-threads=1`
Expected: FAIL — errore di compilazione (`echo_elevated`/rotta non esistono ancora) o, se compila, 404/altro status diverso da quello atteso.

- [x] **Step 3: Implementa il wiring**

In `crates/yggdrasil-server/src/auth.rs`, cambia l'import:
```rust
use yggdrasil_acl::{EffectiveRoles, resolve_effective_roles};
```
in:
```rust
use yggdrasil_acl::{EffectiveRoles, Elevated, is_elevated, resolve_effective_roles};
```

Sostituisci le ultime righe di `authenticate_tenant_user` (dal `let roles = ...` in poi):
```rust
    let roles = resolve_effective_roles(&state.mongo, &tenant_ctx.slug, &session.subject_id)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let elevated = is_elevated(&state.mongo, &session.subject_id, &tenant_ctx.slug)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    request.extensions_mut().insert(EffectiveRoles(roles));
    request.extensions_mut().insert(Elevated(elevated));

    Ok(next.run(request).await)
}
```

- [x] **Step 4: Esegui i test, verifica che passino**

Run: `cargo test -p yggdrasil-server --test auth -- --test-threads=1`
Expected: PASS, tutti i test (5 preesistenti + 4 nuovi).

- [x] **Step 5: Esegui l'intera suite**

Run: `cargo test --workspace -- --test-threads=1 > /tmp/task2-test.log 2>&1; echo "EXIT_CODE=$?"`
Expected: `EXIT_CODE=0`, nessuna regressione.

- [x] **Step 6: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/auth.rs crates/yggdrasil-server/tests/auth.rs
git commit -m "feat(yggdrasil-server): authenticate_tenant_user popola Elevated da is_elevated"
```

---

### Task 3: Guardia su inventario vuoto in `import_permissions`

**Files:**
- Modify: `crates/yggdrasil-acl/src/error.rs`
- Modify: `crates/yggdrasil-acl/src/permission.rs`
- Create: `crates/yggdrasil-acl/tests/permission_empty_inventory.rs`

**Interfaces:**
- Consuma: nessuna interfaccia da task precedenti (indipendente da Task 1/2).
- Produce: `AclError::EmptyPermissionInventory`, guardia in testa a `import_permissions`. Nessun consumer successivo in questo piano.

- [x] **Step 1: Scrivi il test fallito per il messaggio d'errore**

In `crates/yggdrasil-acl/src/error.rs`, nel modulo `#[cfg(test)] mod tests` esistente, aggiungi:

```rust
#[test]
fn empty_permission_inventory_has_fixed_message() {
    let err = AclError::EmptyPermissionInventory;
    assert_eq!(
        err.to_string(),
        "inventario permessi vuoto: nessuna PermissionDeclaration linkata nel binario corrente"
    );
}
```

- [x] **Step 2: Esegui il test, verifica che fallisca**

Run: `cargo test -p yggdrasil-acl --lib error:: -- --test-threads=1`
Expected: FAIL — `AclError::EmptyPermissionInventory` non esiste ancora (errore di compilazione).

- [x] **Step 3: Aggiungi la variante di errore**

In `crates/yggdrasil-acl/src/error.rs`, dentro `enum AclError`, aggiungi (dopo `BreakglassInvalidDuration`):

```rust
    #[error("inventario permessi vuoto: nessuna PermissionDeclaration linkata nel binario corrente")]
    EmptyPermissionInventory,
```

- [x] **Step 4: Esegui il test, verifica che passi**

Run: `cargo test -p yggdrasil-acl --lib error:: -- --test-threads=1`
Expected: PASS.

- [x] **Step 5: Scrivi i test falliti per la guardia**

Crea `crates/yggdrasil-acl/tests/permission_empty_inventory.rs` (file NUOVO, deliberatamente senza nessun `inventory::submit!` — compila come binario separato, quindi il suo inventario di `PermissionDeclaration` è vuoto per costruzione, a differenza di `tests/permission.rs` che ne dichiara 2):

```rust
mod common;

use mongodb::bson::doc;
use yggdrasil_acl::{AclError, Level, Module, PermissionDeclaration, import_permissions};
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn rejects_empty_inventory_and_writes_nothing() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let result = import_permissions(&mongo.ctx, &slug, &[]).await;

    assert!(matches!(result, Err(AclError::EmptyPermissionInventory)));

    let count = mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 0,
        "un inventario vuoto non deve scrivere né cancellare nulla"
    );
}

#[tokio::test]
async fn rejects_empty_inventory_even_with_non_empty_additional() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("beta").unwrap();

    let additional = [PermissionDeclaration {
        module: Module::Cdr,
        level: Level::Lettura,
        operation: "reports.export",
        route: "static",
    }];

    let result = import_permissions(&mongo.ctx, &slug, &additional).await;

    assert!(
        matches!(result, Err(AclError::EmptyPermissionInventory)),
        "la guardia controlla solo l'inventario del binario, non `additional`"
    );
}

#[tokio::test]
async fn does_not_wipe_permissions_created_by_a_previous_non_empty_import() {
    // Scenario esatto del backlog: un binario che in passato linkava i crate
    // giusti ha già popolato la collezione; un redeploy con un bug (questo
    // binario di test, il cui inventario è vuoto per costruzione) non deve
    // cancellare silenziosamente quanto già presente.
    let mongo = common::start().await;
    let slug = TenantSlug::parse("gamma").unwrap();
    mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .insert_one(doc! {
            "_id": "preexisting.operation",
            "module": "Cdr",
            "level": "Lettura",
            "route": "static",
        })
        .await
        .unwrap();

    let result = import_permissions(&mongo.ctx, &slug, &[]).await;

    assert!(matches!(result, Err(AclError::EmptyPermissionInventory)));
    let count = mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "il permesso preesistente non deve essere cancellato dalla guardia"
    );
}
```

- [x] **Step 6: Esegui i test, verifica che falliscano**

Run: `cargo test -p yggdrasil-acl --test permission_empty_inventory -- --test-threads=1`
Expected: FAIL — la guardia non esiste ancora: `import_permissions` procede comunque, quindi nessuno dei tre `assert!`/`assert_eq!` sull'errore o sul conteggio trova quanto previsto (il terzo test in particolare troverebbe il permesso preesistente CANCELLATO, count 0 invece di 1).

- [x] **Step 7: Implementa la guardia**

In `crates/yggdrasil-acl/src/permission.rs`, come primissima riga del corpo di `import_permissions` (prima di `let db = ctx.tenant(tenant);`):

```rust
    if inventory::iter::<PermissionDeclaration>().count() == 0 {
        return Err(AclError::EmptyPermissionInventory);
    }
```

- [x] **Step 8: Esegui i test, verifica che passino**

Run: `cargo test -p yggdrasil-acl --test permission_empty_inventory -- --test-threads=1`
Expected: PASS, 3 test.

- [x] **Step 9: Esegui l'intero crate (il test preesistente `tests/permission.rs` ha un inventario NON vuoto — 2 declaration — e non deve regredire)**

Run: `cargo test -p yggdrasil-acl -- --test-threads=1`
Expected: PASS, nessuna regressione.

- [x] **Step 10: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 11: Commit**

```bash
git add crates/yggdrasil-acl/src/error.rs crates/yggdrasil-acl/src/permission.rs crates/yggdrasil-acl/tests/permission_empty_inventory.rs
git commit -m "feat(yggdrasil-acl): import_permissions rifiuta un inventario vuoto"
```

---

### Task 4: Redazione di `ari_password` dal `Debug`

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/config.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/platform_config.rs`

**Interfaces:**
- Consuma: nessuna interfaccia da task precedenti (indipendente).
- Produce: `impl std::fmt::Debug for SupervisorConfig`, `impl std::fmt::Debug for RawSupervisorConfig` (quest'ultima privata al modulo). Nessun consumer successivo in questo piano.

- [x] **Step 1: Scrivi il test fallito per `SupervisorConfig`**

In `crates/yggdrasil-asterisk-supervisor/src/config.rs`, nel modulo `#[cfg(test)] mod tests` esistente, aggiungi:

```rust
    fn sample_config() -> SupervisorConfig {
        SupervisorConfig {
            data_dir: std::path::PathBuf::from("/var/lib/yggdrasil"),
            config_dir: std::path::PathBuf::from("/etc/yggdrasil/asterisk"),
            download_url: "https://example.invalid/asterisk".to_string(),
            public_keys: vec![],
            version: "22.0.1".to_string(),
            ari_port: 8088,
            ari_username: "yggdrasil".to_string(),
            ari_password: "super-segreta".to_string(),
            health_check_interval: Duration::from_secs(5),
            max_consecutive_health_check_failures: 3,
            restart_backoff: backoff(),
        }
    }

    #[test]
    fn debug_format_redacts_ari_password_but_keeps_other_fields() {
        let formatted = format!("{:?}", sample_config());

        assert!(
            !formatted.contains("super-segreta"),
            "la password non deve apparire nel Debug: {formatted}"
        );
        assert!(formatted.contains("yggdrasil"), "ari_username deve restare visibile");
        assert!(formatted.contains("8088"), "ari_port deve restare visibile");
    }
```

- [x] **Step 2: Esegui il test, verifica che fallisca**

Run: `cargo test -p yggdrasil-asterisk-supervisor --lib config:: -- --test-threads=1`
Expected: FAIL — il derive `Debug` attuale stampa `ari_password` per intero, l'assert `!formatted.contains("super-segreta")` fallisce.

- [x] **Step 3: Implementa il `Debug` a mano per `SupervisorConfig`**

Cambia:
```rust
#[derive(Debug)]
pub struct SupervisorConfig {
```
in:
```rust
pub struct SupervisorConfig {
```

Aggiungi, dopo la chiusura dello struct (prima di `#[cfg(test)] mod tests`):

```rust
impl std::fmt::Debug for SupervisorConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupervisorConfig")
            .field("data_dir", &self.data_dir)
            .field("config_dir", &self.config_dir)
            .field("download_url", &self.download_url)
            .field("public_keys", &self.public_keys)
            .field("version", &self.version)
            .field("ari_port", &self.ari_port)
            .field("ari_username", &self.ari_username)
            .field("ari_password", &"***REDATTO***")
            .field("health_check_interval", &self.health_check_interval)
            .field(
                "max_consecutive_health_check_failures",
                &self.max_consecutive_health_check_failures,
            )
            .field("restart_backoff", &self.restart_backoff)
            .finish()
    }
}
```

- [x] **Step 4: Esegui il test, verifica che passi**

Run: `cargo test -p yggdrasil-asterisk-supervisor --lib config:: -- --test-threads=1`
Expected: PASS.

- [x] **Step 5: Scrivi il test fallito per `RawSupervisorConfig`**

In `crates/yggdrasil-asterisk-supervisor/src/platform_config.rs`, aggiungi in fondo al file un modulo di test (non esiste ancora):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn sample_raw_config() -> RawSupervisorConfig {
        RawSupervisorConfig {
            data_dir: "/var/lib/yggdrasil".to_string(),
            config_dir: "/etc/yggdrasil/asterisk".to_string(),
            download_url: "https://example.invalid/asterisk".to_string(),
            public_keys: vec![],
            version: "22.0.1".to_string(),
            ari_port: 8088,
            ari_username: "yggdrasil".to_string(),
            ari_password: "super-segreta".to_string(),
            health_check_interval_secs: 5,
            max_consecutive_health_check_failures: 3,
            restart_backoff: RawBackoffConfig {
                initial_delay_secs: 1,
                max_delay_secs: 30,
                multiplier: 2.0,
            },
        }
    }

    #[test]
    fn debug_format_redacts_ari_password_but_keeps_other_fields() {
        let formatted = format!("{:?}", sample_raw_config());

        assert!(
            !formatted.contains("super-segreta"),
            "la password non deve apparire nel Debug: {formatted}"
        );
        assert!(formatted.contains("yggdrasil"), "ari_username deve restare visibile");
    }
}
```

- [x] **Step 6: Esegui il test, verifica che fallisca**

Run: `cargo test -p yggdrasil-asterisk-supervisor --lib platform_config:: -- --test-threads=1`
Expected: FAIL — stesso motivo del Task 4 Step 2.

- [x] **Step 7: Implementa il `Debug` a mano per `RawSupervisorConfig`**

Cambia:
```rust
#[derive(Debug, Deserialize)]
struct RawSupervisorConfig {
```
in:
```rust
#[derive(Deserialize)]
struct RawSupervisorConfig {
```

Aggiungi, dopo la chiusura dello struct (prima di `fn decode_public_key`):

```rust
impl std::fmt::Debug for RawSupervisorConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawSupervisorConfig")
            .field("data_dir", &self.data_dir)
            .field("config_dir", &self.config_dir)
            .field("download_url", &self.download_url)
            .field("public_keys", &self.public_keys)
            .field("version", &self.version)
            .field("ari_port", &self.ari_port)
            .field("ari_username", &self.ari_username)
            .field("ari_password", &"***REDATTO***")
            .field("health_check_interval_secs", &self.health_check_interval_secs)
            .field(
                "max_consecutive_health_check_failures",
                &self.max_consecutive_health_check_failures,
            )
            .field("restart_backoff", &self.restart_backoff)
            .finish()
    }
}
```

- [x] **Step 8: Esegui il test, verifica che passi**

Run: `cargo test -p yggdrasil-asterisk-supervisor --lib platform_config:: -- --test-threads=1`
Expected: PASS.

- [x] **Step 9: Esegui l'intero crate**

Run: `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1`
Expected: PASS, nessuna regressione (verifica in particolare che nessun test preesistente confrontasse una stringa `Debug` completa di `SupervisorConfig`/`RawSupervisorConfig` aspettandosi la password in chiaro — nessuno dovrebbe farlo, ma controlla).

- [x] **Step 10: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 11: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/config.rs crates/yggdrasil-asterisk-supervisor/src/platform_config.rs
git commit -m "fix(yggdrasil-asterisk-supervisor): redigi ari_password dal Debug"
```

---

### Task 5: Permessi `0600` su `pjsip.conf` e `queues.conf`

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`
- Test: `crates/yggdrasil-telephony/tests/config_gen.rs`

**Interfaces:**
- Consuma: nessuna interfaccia da task precedenti (indipendente).
- Produce: nessuna interfaccia nuova — solo un effetto collaterale (permessi file) sulla funzione pubblica già esistente `generate_config`.

- [x] **Step 1: Scrivi i test falliti**

In `crates/yggdrasil-telephony/tests/config_gen.rs`, aggiungi in fondo al file:

```rust
#[tokio::test]
async fn pjsip_and_queues_conf_are_not_readable_by_group_or_other() {
    use std::os::unix::fs::PermissionsExt;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip_mode = std::fs::metadata(tmp.path().join("pjsip.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        pjsip_mode & 0o077,
        0,
        "pjsip.conf deve essere leggibile solo dal proprietario, mode={pjsip_mode:o}"
    );

    let queues_mode = std::fs::metadata(tmp.path().join("queues.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        queues_mode & 0o077,
        0,
        "queues.conf deve essere leggibile solo dal proprietario, mode={queues_mode:o}"
    );
}

#[tokio::test]
async fn regenerating_corrects_permissions_set_wrong_by_a_previous_process() {
    use std::os::unix::fs::PermissionsExt;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    // Simula un file lasciato da un processo precedente con un umask diverso
    // (es. 0644, leggibile da chiunque) — la rigenerazione deve correggerlo,
    // non limitarsi a impostarlo bene solo alla primissima creazione.
    std::fs::write(tmp.path().join("pjsip.conf"), "placeholder").unwrap();
    std::fs::set_permissions(
        tmp.path().join("pjsip.conf"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip_mode = std::fs::metadata(tmp.path().join("pjsip.conf"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        pjsip_mode & 0o077,
        0,
        "la rigenerazione deve correggere permessi preesistenti troppo permissivi, mode={pjsip_mode:o}"
    );
}
```

- [x] **Step 2: Esegui i test, verifica che falliscano**

Run: `cargo test -p yggdrasil-telephony --test config_gen -- --test-threads=1`
Expected: FAIL — il primo test fallisce (nessuna restrizione di permessi applicata), il secondo pure (il file resta a 0644).

- [x] **Step 3: Implementa i permessi**

In `crates/yggdrasil-telephony/src/config_gen.rs`, aggiungi `use std::os::unix::fs::PermissionsExt;` agli `use` esistenti in testa al file. Sostituisci le tre righe finali della funzione `generate_config`:

```rust
    std::fs::write(config_dir.join("pjsip.conf"), pjsip)?;
    std::fs::write(config_dir.join("extensions.conf"), dialplan)?;
    std::fs::write(config_dir.join("queues.conf"), queues_conf)?;
    Ok(())
}
```

con:

```rust
    std::fs::write(config_dir.join("pjsip.conf"), pjsip)?;
    std::fs::set_permissions(
        config_dir.join("pjsip.conf"),
        std::fs::Permissions::from_mode(0o600),
    )?;
    std::fs::write(config_dir.join("extensions.conf"), dialplan)?;
    std::fs::write(config_dir.join("queues.conf"), queues_conf)?;
    std::fs::set_permissions(
        config_dir.join("queues.conf"),
        std::fs::Permissions::from_mode(0o600),
    )?;
    Ok(())
}
```

- [x] **Step 4: Esegui i test, verifica che passino**

Run: `cargo test -p yggdrasil-telephony --test config_gen -- --test-threads=1`
Expected: PASS, tutti i test (quelli preesistenti + i 2 nuovi).

- [x] **Step 5: Esegui l'intero crate**

Run: `cargo test -p yggdrasil-telephony -- --test-threads=1`
Expected: PASS, nessuna regressione.

- [x] **Step 6: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-telephony/src/config_gen.rs crates/yggdrasil-telephony/tests/config_gen.rs
git commit -m "fix(yggdrasil-telephony): permessi 0600 su pjsip.conf e queues.conf"
```

---

### Task 6: Documentazione `docs/breakglass.md`

**Files:**
- Create: `docs/breakglass.md`

**Interfaces:**
- Consuma: la conoscenza del meccanismo breakglass già presente in `crates/yggdrasil-acl/src/breakglass.rs` (Task 1/2 di questo piano non lo modificano, solo lo collegano) — questo task documenta comportamento esistente + quanto appena cablato.
- Produce: nessuna interfaccia — solo documentazione.

- [x] **Step 1: Crea il file**

Crea `docs/breakglass.md` con questo contenuto esatto:

```markdown
# Breakglass: accesso di emergenza al RBAC

## Cos'è

Un meccanismo di accesso di emergenza per quando il sistema RBAC ordinario
(ruoli + permessi per modulo) è bloccato o insufficiente per risolvere un
incidente. Un breakglass attivo eleva un utente specifico al livello massimo
(`Scrittura`) su qualunque modulo, per una durata limitata e validata
server-side (massimo 24 ore, mai oltre — `yggdrasil_acl::breakglass::validate_expiry`
rifiuta qualunque `expires_at` più lontano nel futuro, impedendo un bypass
RBAC permanente e invisibile).

Non esiste un campo "modulo" su un grant breakglass: l'elevazione è per
costruzione globale a tutti i moduli, mai limitata a uno specifico — l'unico
scoping possibile è per tenant (`BreakglassScope::Tenant`) o globale a tutti
i tenant (`BreakglassScope::Global`, che richiede un flag di configurazione
esplicito per essere autorizzato).

## Come attivarlo oggi

**Non esiste una rotta HTTP per attivarlo.** `yggdrasil_acl::activate_breakglass`
è una funzione di libreria, oggi chiamata solo dai test automatici — un
platform-admin reale deve inserire a mano un documento nella collezione
`breakglass_grants` del database di controllo (`yggdrasil_control`):

```javascript
db.breakglass_grants.insertOne({
  activated_by: "nome-di-chi-attiva",
  elevated_user: "<user_id esatto dell'utente da elevare>",
  tenant_scope: "acme",   // o null per un'elevazione globale a tutti i tenant
  reason: "descrizione dell'incidente",
  activated_at: new Date(),
  expires_at: new Date(Date.now() + 2 * 60 * 60 * 1000), // max 24 ore da ora
});
```

`elevated_user` deve corrispondere esattamente a `session.subject_id` —
nella pratica, lo `user_id` del documento `User` dell'utente da elevare, non
il suo username.

## Cosa succede quando è attivo

Ad ogni richiesta autenticata, il middleware `authenticate_tenant_user`
(in `yggdrasil-server`) consulta `yggdrasil_acl::is_elevated` e popola
`Extension<yggdrasil_acl::Elevated>` sulla richiesta. L'estrattore `Authorized`
(usato da ogni rotta protetta) lo controlla: se elevato, il livello effettivo
diventa `Scrittura` su qualunque modulo la rotta richieda, indipendentemente
dai ruoli normalmente assegnati all'utente. L'elevazione vale per tutta la
durata del grant (fino a `expires_at`), in qualunque tenant che soddisfi
`tenant_scope` (lo stesso tenant, o qualunque se `tenant_scope` è `null`).

## Come verificare che sia attivo

Stessa query usata internamente da `is_elevated`:

```javascript
db.breakglass_grants.findOne({
  elevated_user: "<user_id>",
  expires_at: { $gt: new Date() },
  $or: [{ tenant_scope: "<slug-tenant>" }, { tenant_scope: null }],
});
```

Se il risultato non è `null`, l'utente è elevato in quel tenant in questo
momento.

## Rischi e mitigazioni

Un inserimento manuale in Mongo (l'unico modo di attivazione reale oggi)
bypassa COMPLETAMENTE `authorize_activation`/`validate_expiry` — quei
controlli vivono solo dentro `activate_breakglass`, mai eseguita da uno
scrittura diretta sulla collezione. Chi ha accesso di scrittura al database
di controllo potrebbe quindi creare un grant globale permanente o quasi,
senza nessuna delle garanzie applicative (durata massima, autorizzazione
esplicita per lo scope globale). La protezione reale oggi è puramente
operativa: nessuna rotta HTTP è esposta, e l'accesso diretto a Mongo
richiede già un livello di fiducia equivalente a root sulla macchina — non
una protezione programmatica.

Nessun grant scaduto viene mai pulito automaticamente: non esiste un TTL
index né un job di pulizia sulla collezione `breakglass_grants`. Un
documento scaduto resta nella collezione per sempre, semplicemente inerte
(la scadenza è verificata a query-time da `is_elevated`, mai a scrittura) —
non un rischio di sicurezza (non elevirà più nessuno), ma una collezione
che cresce senza limite nel tempo.

## Fuori scope

Una rotta HTTP di attivazione (che applicherebbe realmente
`authorize_activation`/`validate_expiry`), una funzione di lettura
dell'audit log di `breakglass_grants` (oggi solo scrittura), e un TTL
index/job di pulizia dei grant scaduti — tutti rimandati, nessuno
implementato da questo documento o dal pezzo di lavoro che lo ha prodotto.
```

- [x] **Step 2: Commit**

```bash
git add docs/breakglass.md
git commit -m "docs: documenta il meccanismo breakglass (attivazione manuale, rischi, fuori scope)"
```

---

### Task 7: Verifica finale e aggiornamento documentazione di progetto

**Files:**
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consuma: tutto quanto prodotto dai Task 1-6.
- Produce: nessuna interfaccia — solo documentazione.

- [x] **Step 1: Verifica finale completa**

Run in sequenza:
```bash
cargo test --workspace -- --test-threads=1 > /tmp/task7-final-test.log 2>&1; echo "EXIT_CODE=$?"; tail -20 /tmp/task7-final-test.log
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
grep -rn "unwrap()\|expect(\|panic!(" crates/yggdrasil-acl/src crates/yggdrasil-server/src/auth.rs crates/yggdrasil-asterisk-supervisor/src/config.rs crates/yggdrasil-asterisk-supervisor/src/platform_config.rs crates/yggdrasil-telephony/src/config_gen.rs
```
Expected: `EXIT_CODE=0`, fmt/clippy puliti, il grep non trova occorrenze nuove nei file toccati da questo piano (quelle preesistenti altrove nel workspace sono fuori scope).

- [x] **Step 2: Aggiorna `docs/progress/STATE.md`**

Aggiungi una voce nella sezione "Completato" (stesso stile delle voci precedenti), descrivendo: elevazione breakglass ora realmente consultata da `Authorized` tramite il nuovo estrattore `Elevated`, guardia su inventario vuoto in `import_permissions`, redazione di `ari_password` dal `Debug`, permessi `0600` su `pjsip.conf`/`queues.conf`, nuova documentazione `docs/breakglass.md`. Aggiorna "PROSSIMA AZIONE CONCRETA": questo era il sotto-pezzo 2 di 5 della pulizia backlog — restano 3 sotto-pezzi (correttezza-robustezza, copertura-test, stile-debito-tecnico). Aggiorna la data in cima al file.

- [x] **Step 3: Aggiorna `docs/progress/JOURNAL.md`**

Aggiungi una voce datata per questo pezzo, stesso stile delle voci precedenti (task completati, verifiche finali). NON includere i finding della review finale whole-branch (non ancora eseguita quando questo task viene completato).

- [x] **Step 4: Commit**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: aggiorna STATE/JOURNAL per la pulizia backlog sicurezza"
```
