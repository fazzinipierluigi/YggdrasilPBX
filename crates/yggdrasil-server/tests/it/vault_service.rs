//! Servizio del portafoglio credenziali (Fase 5, pezzo 1, Task 2) con
//! MongoDB: creazione, elenco, modifica, sostituzione del valore,
//! cancellazione, chiave maestra e cifratura per tenant (spec §7-§9, §12).

use crate::config_v1::capture_logs;
use crate::users_service::{Fx, actor, add_user, fixture};

use futures::future::BoxFuture;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::vault::{self, NewVaultSecret, VaultSecretPatch};
use yggdrasil_server::services::{ServiceError, audit};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_vault::crypto::{MasterKey, seal};
use yggdrasil_vault::store::StoredValue;
use yggdrasil_vault::{
    Reference, SecretDoc, SecretKind, SecretReferences, VAULT_MIGRATIONS, VAULT_SECRETS_COLLECTION,
    Vault, VaultError, keyfile,
};
use zeroize::Zeroizing;

const LONG: &str = "abcdefghij0123456789";

struct Vx {
    fx: Fx,
    state: AppState,
    admin: Actor,
    data: tempfile::TempDir,
}

/// Tenant `acme` con gli indici del portafoglio, un amministratore e un
/// portafoglio senza chiave in una cartella dati temporanea.
async fn vfx() -> Vx {
    let fx = fixture().await;
    yggdrasil_db::apply_pending(&fx.tenant.db, &VAULT_MIGRATIONS)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        ..fx.state.clone()
    };
    let id = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &id).await;
    Vx {
        fx,
        state,
        admin,
        data,
    }
}

impl Vx {
    fn tenant(&self) -> &TenantContext {
        &self.fx.tenant
    }

    /// Secondo tenant `beta`, con gli indici del portafoglio.
    async fn beta(&self) -> TenantContext {
        self.state
            .mongo
            .control()
            .collection::<TenantDocument>("tenants")
            .insert_one(TenantDocument {
                slug: "beta".to_string(),
                display_name: "beta".to_string(),
                status: TenantStatus::Active,
                created_at: DateTime::now(),
            })
            .await
            .unwrap();
        let beta = TenantContext::new(&self.state, TenantSlug::parse("beta").unwrap());
        yggdrasil_db::apply_pending(&beta.db, &VAULT_MIGRATIONS)
            .await
            .unwrap();
        beta
    }

    async fn create(&self, name: &str, kind: SecretKind, value: &str) -> vault::VaultSecretView {
        self.try_create(name, kind, None, value).await.unwrap()
    }

    async fn try_create(
        &self,
        name: &str,
        kind: SecretKind,
        username: Option<&str>,
        value: &str,
    ) -> Result<vault::VaultSecretView, ServiceError> {
        vault::create(
            &self.state,
            self.tenant(),
            &self.admin,
            NewVaultSecret {
                name: name.to_string(),
                description: String::new(),
                kind,
                username: username.map(str::to_string),
                value: Zeroizing::new(value.to_string()),
            },
        )
        .await
    }

    fn raw(&self, db: &mongodb::Database) -> mongodb::Collection<Document> {
        db.collection::<Document>(VAULT_SECRETS_COLLECTION)
    }

    fn key_file(&self) -> std::path::PathBuf {
        keyfile::key_path(self.data.path())
    }
}

fn page(limit: u32, after: Option<String>) -> PageRequest {
    PageRequest { limit, after }
}

#[tokio::test]
async fn create_then_get_never_returns_value() {
    let vx = vfx().await;
    let view = vx.create("crm", SecretKind::Token, LONG).await;
    assert!(view.value_set);
    assert_eq!(view.value_hint, "6789");
    assert_eq!(view.name, "crm");

    let raw = vx
        .raw(&vx.tenant().db)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    let text = format!("{raw:?}");
    assert!(!text.contains(LONG), "{text}");
    let value = raw.get_document("value").unwrap();
    let stored: StoredValue = mongodb::bson::from_document(value.clone()).unwrap();
    assert_eq!((stored.v, stored.key_version), (1, 1));
    assert_eq!(value.get_binary_generic("nonce").unwrap().len(), 24);
    assert!(
        !value
            .get_binary_generic("ciphertext")
            .unwrap()
            .windows(LONG.len())
            .any(|window| window == LONG.as_bytes())
    );

    let detail = vault::get(&vx.state, vx.tenant(), &view.id).await.unwrap();
    assert_eq!(detail.view, view);
    assert!(detail.decryptable);
    assert!(detail.used_by.is_empty());

    let entries = audit::list(&vx.tenant().db).await.unwrap();
    let create = entries
        .iter()
        .find(|entry| entry.action == "vault.secret.create")
        .unwrap();
    assert_eq!(create.subject, "crm (token)");
    assert!(!format!("{entries:?}").contains("6789"));
}

#[tokio::test]
async fn list_cursor_and_filters() {
    let vx = vfx().await;
    for (name, kind) in [
        ("Alfa", SecretKind::Token),
        ("Beta CRM", SecretKind::Basic),
        ("Gamma", SecretKind::Database),
        ("Delta crm", SecretKind::Token),
        ("Epsilon", SecretKind::Basic),
    ] {
        // Un segreto `database` vuole una stringa di connessione valida.
        let value = if kind == SecretKind::Database {
            "postgres://db.example.com/crm"
        } else {
            "valore"
        };
        vx.create(name, kind, value).await;
    }
    let state = &vx.state;
    let tenant = vx.tenant();

    let mut names = Vec::new();
    let mut after = None;
    let mut pages = 0;
    loop {
        let got = vault::list(state, tenant, page(2, after.clone()), None, None)
            .await
            .unwrap();
        pages += 1;
        names.extend(got.items.iter().map(|view| view.name.clone()));
        after = got.next_after;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(pages, 3);
    assert_eq!(names, ["Epsilon", "Delta crm", "Gamma", "Beta CRM", "Alfa"]);

    let basic = vault::list(state, tenant, page(50, None), Some(SecretKind::Basic), None)
        .await
        .unwrap();
    assert_eq!(
        basic
            .items
            .iter()
            .map(|view| view.name.as_str())
            .collect::<Vec<_>>(),
        ["Epsilon", "Beta CRM"]
    );

    let found = vault::list(state, tenant, page(50, None), None, Some("CRM".into()))
        .await
        .unwrap();
    assert_eq!(
        found
            .items
            .iter()
            .map(|view| view.name.as_str())
            .collect::<Vec<_>>(),
        ["Delta crm", "Beta CRM"]
    );

    let both = vault::list(
        state,
        tenant,
        page(50, None),
        Some(SecretKind::Token),
        Some("crm".into()),
    )
    .await
    .unwrap();
    assert_eq!(both.items.len(), 1);

    // I metacaratteri del filtro valgono come testo.
    let dots = vault::list(state, tenant, page(50, None), None, Some(".*".into()))
        .await
        .unwrap();
    assert!(dots.items.is_empty());

    let bad = vault::list(state, tenant, page(2, Some("zzz".into())), None, None).await;
    assert!(matches!(
        bad,
        Err(ServiceError::Invalid {
            field: "cursor",
            ..
        })
    ));
}

#[tokio::test]
async fn concurrent_same_name() {
    let vx = vfx().await;
    let (a, b, c) = tokio::join!(
        vx.try_create("CRM", SecretKind::Token, None, "uno"),
        vx.try_create(" crm ", SecretKind::Token, None, "due"),
        vx.try_create("Crm", SecretKind::Token, None, "tre"),
    );
    let results = [a, b, c];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    for error in results.into_iter().filter_map(Result::err) {
        assert!(
            matches!(&error, ServiceError::Conflict { message, .. }
                if message == "Esiste già una credenziale con questo nome."),
            "{error:?}"
        );
        assert_eq!(error.status(), axum::http::StatusCode::CONFLICT);
    }
    assert_eq!(
        vx.raw(&vx.tenant().db)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn limit_500() {
    let vx = vfx().await;
    let key = MasterKey::from_bytes([3u8; 32]);
    let docs: Vec<SecretDoc> = (0..500)
        .map(|n| {
            let id = ObjectId::new();
            let sealed = seal(&key, "acme", &id.to_hex(), b"x").unwrap();
            SecretDoc {
                id,
                name: format!("s{n}"),
                name_lower: format!("s{n}"),
                description: String::new(),
                kind: SecretKind::Token,
                username: None,
                value: StoredValue::from_sealed(&sealed),
                value_hint: String::new(),
                value_updated_at: DateTime::now(),
                created_at: DateTime::now(),
                updated_at: DateTime::now(),
            }
        })
        .collect();
    vx.tenant()
        .db
        .collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
    let error = vx
        .try_create("uno-di-troppo", SecretKind::Token, None, "valore")
        .await
        .unwrap_err();
    assert!(
        matches!(&error, ServiceError::LimitReached { message }
            if message == "Al massimo 500 credenziali per tenant."),
        "{error:?}"
    );
}

#[tokio::test]
async fn patch_rejects_kind_and_value() {
    let vx = vfx().await;
    let view = vx.create("crm", SecretKind::Token, LONG).await;
    let before = vx
        .raw(&vx.tenant().db)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();

    let patched = vault::update(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &view.id,
        VaultSecretPatch {
            name: Some(" CRM nuovo ".into()),
            description: Some("descrizione".into()),
            username: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(patched.name, "CRM nuovo");
    assert_eq!(patched.description, "descrizione");
    assert_eq!(patched.kind, SecretKind::Token);
    assert_eq!(patched.value_hint, view.value_hint);
    assert_eq!(patched.value_updated_at, view.value_updated_at);

    let after = vx
        .raw(&vx.tenant().db)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.get("value"), after.get("value"));
    assert_eq!(after.get_str("kind").unwrap(), "token");
    assert_eq!(after.get_str("name_lower").unwrap(), "crm nuovo");

    let entries = audit::list(&vx.tenant().db).await.unwrap();
    let update = entries
        .iter()
        .find(|entry| entry.action == "vault.secret.update")
        .unwrap();
    assert!(update.subject.starts_with("CRM nuovo"), "{update:?}");
    assert!(update.subject.contains("name") && update.subject.contains("description"));

    let renamed = vault::update(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        "non-un-id",
        VaultSecretPatch::default(),
    )
    .await;
    assert!(matches!(renamed, Err(ServiceError::NotFound)));
}

#[tokio::test]
async fn update_name_conflicts_with_another() {
    let vx = vfx().await;
    vx.create("uno", SecretKind::Token, "a").await;
    let due = vx.create("due", SecretKind::Token, "b").await;
    let error = vault::update(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &due.id,
        VaultSecretPatch {
            name: Some("UNO".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::Conflict { .. }), "{error:?}");
}

#[tokio::test]
async fn username_only_for_basic() {
    let vx = vfx().await;
    for kind in [SecretKind::Token, SecretKind::Database] {
        let error = vx
            .try_create("x", kind, Some("mario"), "valore")
            .await
            .unwrap_err();
        assert!(
            matches!(
                error,
                ServiceError::Invalid {
                    field: "username",
                    ..
                }
            ),
            "{error:?}"
        );
    }
    let basic = vx
        .try_create("web", SecretKind::Basic, Some("mario"), "valore")
        .await
        .unwrap();
    assert_eq!(basic.username.as_deref(), Some("mario"));

    let token = vx.create("tok", SecretKind::Token, "valore").await;
    let error = vault::update(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &token.id,
        VaultSecretPatch {
            username: Some("mario".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Invalid {
            field: "username",
            ..
        }
    ));

    let cleared = vault::update(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &basic.id,
        VaultSecretPatch {
            username: Some(String::new()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(cleared.username, None);
}

#[tokio::test]
async fn invalid_inputs_are_422() {
    let vx = vfx().await;
    for name in ["", "   ", "a/b", &"x".repeat(65)] {
        let error = vx
            .try_create(name, SecretKind::Token, None, "valore")
            .await
            .unwrap_err();
        assert!(
            matches!(error, ServiceError::Invalid { field: "name", .. }),
            "{name:?}: {error:?}"
        );
    }
    let error = vx
        .try_create("ok", SecretKind::Token, None, "")
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Invalid { field: "value", .. }
    ));
    // Niente è stato scritto, nemmeno la chiave.
    assert!(!vx.key_file().exists());
}

#[tokio::test]
async fn set_value_changes_hint_and_date() {
    let vx = vfx().await;
    let view = vx.create("crm", SecretKind::Token, LONG).await;
    let before = vx
        .raw(&vx.tenant().db)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    let after = vault::set_value(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &view.id,
        Zeroizing::new("breve".to_string()),
    )
    .await
    .unwrap();
    assert_eq!(after.value_hint, "");
    assert!(after.value_updated_at > view.value_updated_at);
    assert_eq!(after.created_at, view.created_at);

    let raw = vx
        .raw(&vx.tenant().db)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert_ne!(before.get("value"), raw.get("value"));
    let resolved = vx
        .state
        .vault
        .resolve(&vx.tenant().db, "acme", &view.id)
        .await
        .unwrap();
    assert_eq!(resolved.value.as_str(), "breve");

    let error = vault::set_value(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &view.id,
        Zeroizing::new("a\u{0}b".to_string()),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Invalid { field: "value", .. }
    ));

    let entries = audit::list(&vx.tenant().db).await.unwrap();
    let value = entries
        .iter()
        .find(|entry| entry.action == "vault.secret.value")
        .unwrap();
    assert_eq!(value.subject, "crm");
}

struct TestRefs(AtomicBool);

impl SecretReferences for TestRefs {
    fn used_by<'a>(
        &'a self,
        _db: &'a mongodb::Database,
        _secret_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Reference>, VaultError>> {
        let used = self.0.load(Ordering::SeqCst);
        Box::pin(async move {
            Ok(if used {
                vec![Reference {
                    kind: "actuator",
                    id: "a1".to_string(),
                    name: "Notifica CRM".to_string(),
                }]
            } else {
                Vec::new()
            })
        })
    }
}

#[tokio::test]
async fn delete_in_use() {
    let vx = vfx().await;
    let refs = Arc::new(TestRefs(AtomicBool::new(true)));
    let state = vx.state.clone().with_secret_references(refs.clone());
    let view = vx.create("crm", SecretKind::Token, LONG).await;

    let detail = vault::get(&state, vx.tenant(), &view.id).await.unwrap();
    assert_eq!(detail.used_by.len(), 1);

    let error = vault::delete(&state, vx.tenant(), &vx.admin, &view.id)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, ServiceError::SecretInUse { references }
            if references.len() == 1
                && references[0].kind == "actuator"
                && references[0].name == "Notifica CRM"),
        "{error:?}"
    );
    assert_eq!(error.status(), axum::http::StatusCode::CONFLICT);
    if let ServiceError::SecretInUse { references } = &error {
        assert_eq!(
            yggdrasil_server::services::secret_in_use_message(references),
            "La credenziale è usata da: Notifica CRM."
        );
        assert_eq!(
            yggdrasil_server::services::secret_in_use_users(references),
            vec!["actuator Notifica CRM".to_string()]
        );
    }
    assert!(vault::get(&state, vx.tenant(), &view.id).await.is_ok());

    refs.0.store(false, Ordering::SeqCst);
    vault::delete(&state, vx.tenant(), &vx.admin, &view.id)
        .await
        .unwrap();
    assert!(matches!(
        vault::get(&state, vx.tenant(), &view.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        vault::delete(&state, vx.tenant(), &vx.admin, &view.id).await,
        Err(ServiceError::NotFound)
    ));
    let entries = audit::list(&vx.tenant().db).await.unwrap();
    let deleted = entries
        .iter()
        .find(|entry| entry.action == "vault.secret.delete")
        .unwrap();
    assert_eq!(deleted.subject, "crm");
}

#[tokio::test]
async fn first_secret_generates_key() {
    let vx = vfx().await;
    assert!(!vx.key_file().exists());
    assert!(!vx.state.vault.has_key());
    vx.create("crm", SecretKind::Token, LONG).await;
    assert!(vx.state.vault.has_key());
    let mode = std::fs::metadata(vx.key_file())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    // Un secondo segreto riusa la stessa chiave.
    let key = std::fs::read(vx.key_file()).unwrap();
    vx.create("altro", SecretKind::Token, LONG).await;
    assert_eq!(std::fs::read(vx.key_file()).unwrap(), key);
    assert!(Vault::load(vx.data.path()).unwrap().has_key());
}

#[tokio::test]
async fn missing_key_never_regenerates() {
    let vx = vfx().await;
    let view = vx.create("crm", SecretKind::Token, LONG).await;
    std::fs::remove_file(vx.key_file()).unwrap();

    let state = AppState {
        vault: Vault::load(vx.data.path()).unwrap(),
        ..vx.state.clone()
    };
    assert!(!state.vault.has_key());

    let error = vault::create(
        &state,
        vx.tenant(),
        &vx.admin,
        NewVaultSecret {
            name: "nuovo".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value: Zeroizing::new("valore".into()),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::VaultUnavailable), "{error:?}");
    assert_eq!(error.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    let error = vault::set_value(
        &state,
        vx.tenant(),
        &vx.admin,
        &view.id,
        Zeroizing::new("valore".into()),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::VaultUnavailable), "{error:?}");
    assert!(!vx.key_file().exists());
    assert!(!state.vault.has_key());

    let list = vault::list(&state, vx.tenant(), page(50, None), None, None)
        .await
        .unwrap();
    assert_eq!(list.items.len(), 1);
    let detail = vault::get(&state, vx.tenant(), &view.id).await.unwrap();
    assert!(!detail.decryptable);
    // L'elenco del pannello calcola `decryptable` dai documenti già letti.
    let listed = vault::list_with_status(&state, vx.tenant(), page(50, None), None, None)
        .await
        .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].view.id, view.id);
    assert!(!listed.items[0].decryptable);
    assert!(
        !vault::decryptable(&state, vx.tenant(), &view.id)
            .await
            .unwrap()
    );
    let healthy = vault::list_with_status(&vx.state, vx.tenant(), page(50, None), None, None)
        .await
        .unwrap();
    assert!(healthy.items[0].decryptable);
    assert!(matches!(
        vault::decryptable(&vx.state, vx.tenant(), "000000000000000000000000").await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        state.vault.resolve(&vx.tenant().db, "acme", &view.id).await,
        Err(VaultError::KeyMissing)
    ));
}

#[tokio::test]
async fn invalid_key_file_does_not_stop_and_is_not_overwritten() {
    let vx = vfx().await;
    std::fs::create_dir_all(vx.key_file().parent().unwrap()).unwrap();
    std::fs::write(vx.key_file(), "spazzatura\n").unwrap();
    assert!(matches!(
        Vault::load(vx.data.path()),
        Err(VaultError::KeyFileInvalid)
    ));
    let state = AppState {
        vault: Vault::without_key(vx.data.path()),
        ..vx.state.clone()
    };
    let error = vault::create(
        &state,
        vx.tenant(),
        &vx.admin,
        NewVaultSecret {
            name: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value: Zeroizing::new("valore".into()),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ServiceError::VaultUnavailable), "{error:?}");
    assert_eq!(std::fs::read(vx.key_file()).unwrap(), b"spazzatura\n");
}

#[tokio::test]
async fn copied_secret_is_undecryptable() {
    let vx = vfx().await;
    let beta = vx.beta().await;
    let view = vx.create("crm", SecretKind::Token, LONG).await;
    let original = vx
        .tenant()
        .db
        .collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();

    // Altro tenant e altro `_id`.
    let in_beta = SecretDoc {
        id: ObjectId::new(),
        ..original.clone()
    };
    beta.db
        .collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
        .insert_one(&in_beta)
        .await
        .unwrap();
    let detail = vault::get(&vx.state, &beta, &in_beta.id.to_hex())
        .await
        .unwrap();
    assert!(!detail.decryptable);
    assert!(matches!(
        vx.state
            .vault
            .resolve(&beta.db, "beta", &in_beta.id.to_hex())
            .await,
        Err(VaultError::Undecryptable)
    ));

    // Stesso tenant, altro `_id`.
    let same_tenant = SecretDoc {
        id: ObjectId::new(),
        name: "copia".into(),
        name_lower: "copia".into(),
        ..original
    };
    vx.tenant()
        .db
        .collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
        .insert_one(&same_tenant)
        .await
        .unwrap();
    assert!(
        !vault::get(&vx.state, vx.tenant(), &same_tenant.id.to_hex())
            .await
            .unwrap()
            .decryptable
    );
    assert!(
        vault::get(&vx.state, vx.tenant(), &view.id)
            .await
            .unwrap()
            .decryptable
    );
}

#[tokio::test]
async fn resolve_roundtrip_and_cross_tenant_not_found() {
    let vx = vfx().await;
    let beta = vx.beta().await;
    let view = vx
        .try_create("web", SecretKind::Basic, Some("mario"), LONG)
        .await
        .unwrap();
    let resolved = vx
        .state
        .vault
        .resolve(&vx.tenant().db, "acme", &view.id)
        .await
        .unwrap();
    assert_eq!(resolved.kind, SecretKind::Basic);
    assert_eq!(resolved.username.as_deref(), Some("mario"));
    assert_eq!(resolved.value.as_str(), LONG);

    assert!(matches!(
        vx.state.vault.resolve(&beta.db, "beta", &view.id).await,
        Err(VaultError::NotFound)
    ));
    assert!(matches!(
        vx.state
            .vault
            .resolve(&vx.tenant().db, "acme", "non-un-id")
            .await,
        Err(VaultError::NotFound)
    ));
    assert!(matches!(
        vault::get(&vx.state, &beta, &view.id).await,
        Err(ServiceError::NotFound)
    ));
}

#[tokio::test]
async fn never_logs_value() {
    let logs = capture_logs();
    let vx = vfx().await;
    let marker = "MARKER-valore-segreto-0123456789-xyz";
    let other = "ALTRO-valore-segreto-9876543210-abc";
    let view = vx.create("crm", SecretKind::Token, marker).await;
    vault::set_value(
        &vx.state,
        vx.tenant(),
        &vx.admin,
        &view.id,
        Zeroizing::new(other.to_string()),
    )
    .await
    .unwrap();
    let resolved = vx
        .state
        .vault
        .resolve(&vx.tenant().db, "acme", &view.id)
        .await
        .unwrap();
    assert_eq!(resolved.value.as_str(), other);
    let text = logs.text();
    assert!(
        text.contains("valore della credenziale sostituito: tenant acme"),
        "la cattura dei log non vede i messaggi del servizio"
    );
    for secret in [marker, other, "-xyz", "-abc"] {
        assert!(!text.contains(secret), "il log contiene il valore");
    }
}
