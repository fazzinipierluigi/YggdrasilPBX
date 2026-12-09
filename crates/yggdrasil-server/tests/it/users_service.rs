//! Servizio degli utenti del tenant (Fase 4, pezzo 1, Task 2) con MongoDB:
//! regole di spec §6-§7 sulle firme di `services::users` (livelli propri
//! senza breakglass, pari e inferiori, se stessi, ultimo gestore anche in
//! concorrenza, password, cancellazione completa, paginazione, filtri,
//! piattaforma, audit senza segreti).

use crate::common;

use mongodb::bson::{Document, doc};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles, resolve_effective_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::users::{self, NewUser, PageRequest, UserFilter, UserPatch};
use yggdrasil_server::services::{ServiceError, audit, platform_audit, roles};
use yggdrasil_server::{AppState, TenantContext};

pub(crate) const ALPHABET: &str = "abcdefghjkmnpqrstuvwxyzABCDEFGHJKMNPQRSTUVWXYZ23456789";

pub(crate) struct Fx {
    _mongo: common::TestMongo,
    _config: tempfile::TempDir,
    pub state: AppState,
    pub tenant: TenantContext,
}

pub(crate) async fn fixture() -> Fx {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let config = tempfile::tempdir().unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config.path().to_path_buf(),
        asterisk_data_dir: config.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &yggdrasil_auth::user::USER_MIGRATIONS)
        .await
        .unwrap();
    Fx {
        _mongo: mongo,
        _config: config,
        state,
        tenant: TenantContext { slug, db },
    }
}

/// Utente scritto direttamente (hash fittizio, niente argon2) con i ruoli
/// `roles`; restituisce l'id.
pub(crate) async fn add_user(fx: &Fx, username: &str, roles: &[&str]) -> String {
    add_user_with(fx, username, roles, true, "-").await
}

pub(crate) async fn add_user_with(
    fx: &Fx,
    username: &str,
    roles: &[&str],
    active: bool,
    password_hash: &str,
) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    fx.tenant
        .db
        .collection::<Document>("users")
        .insert_one(doc! {
            "_id": &id,
            "username": username,
            "display_name": format!("Nome {username}"),
            "email": null,
            "password_hash": password_hash,
            "created_at": mongodb::bson::DateTime::now(),
            "active": active,
            "auth_source": { "kind": "local" },
            "must_change_password": false,
        })
        .await
        .unwrap();
    assign_roles(
        &fx.state.mongo,
        &fx.tenant.slug,
        &id,
        roles.iter().map(|role| role.to_string()).collect(),
    )
    .await
    .unwrap();
    id
}

/// Ruolo personalizzato scritto direttamente.
pub(crate) async fn add_role(fx: &Fx, slug: &str, priority: u8, grants: &[(Module, Level)]) {
    fx.tenant
        .db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: slug.to_string(),
            name: format!("Ruolo {slug}"),
            description: None,
            priority,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
        .await
        .unwrap();
}

/// Chi agisce: l'utente `id` con i suoi ruoli assegnati.
pub(crate) async fn actor(fx: &Fx, id: &str) -> Actor {
    let roles = resolve_effective_roles(&fx.state.mongo, &fx.tenant.slug, id)
        .await
        .unwrap();
    Actor::tenant(id, &roles)
}

pub(crate) fn platform() -> Actor {
    Actor::Platform {
        admin_id: "pa1".to_string(),
    }
}

fn new_user(username: &str, password: Option<&str>, roles: &[&str]) -> NewUser {
    NewUser {
        username: username.to_string(),
        display_name: format!("Nome {username}"),
        email: None,
        password: password.map(str::to_string),
        roles: roles.iter().map(|role| role.to_string()).collect(),
    }
}

fn disable() -> UserPatch {
    UserPatch {
        active: Some(false),
        ..Default::default()
    }
}

fn rename(name: &str) -> UserPatch {
    UserPatch {
        display_name: Some(name.to_string()),
        ..Default::default()
    }
}

async fn sessions_of(fx: &Fx, id: &str) -> Vec<String> {
    let mut cursor = fx
        .tenant
        .db
        .collection::<Document>(TENANT_SESSIONS_COLLECTION)
        .find(doc! { "subject_id": id })
        .await
        .unwrap();
    let mut tokens = Vec::new();
    while cursor.advance().await.unwrap() {
        let document = cursor.deserialize_current().unwrap();
        tokens.push(document.get_str("_id").unwrap().to_string());
    }
    tokens
}

async fn open_session(fx: &Fx, id: &str) -> String {
    create_session(
        &fx.tenant.db,
        TENANT_SESSIONS_COLLECTION,
        id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap()
    .token
}

async fn count(fx: &Fx, collection: &str, filter: Document) -> u64 {
    fx.tenant
        .db
        .collection::<Document>(collection)
        .count_documents(filter)
        .await
        .unwrap()
}

#[tokio::test]
async fn create_with_role_above_own_is_forbidden() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let result = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("nuovo", Some("password-lunga"), &["privacy-admin"]),
    )
    .await;
    assert_eq!(result.unwrap_err(), ServiceError::Forbidden);
    assert_eq!(count(&fx, "users", doc! { "username": "nuovo" }).await, 0);
    // Un ruolo che non esiste è un valore non valido.
    let result = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("nuovo", Some("password-lunga"), &["fantasma"]),
    )
    .await;
    assert!(
        matches!(result, Err(ServiceError::Invalid { field: "roles", .. })),
        "{result:?}"
    );
}

#[tokio::test]
async fn generated_password_shape() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let created = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("mario", None, &["tenant-admin"]),
    )
    .await
    .unwrap();
    let password = created.generated_password.clone().unwrap();
    assert_eq!(password.chars().count(), 20);
    assert!(password.chars().all(|c| ALPHABET.contains(c)), "{password}");
    assert!(created.user.must_change_password);
    assert!(created.user.active);
    assert_eq!(created.user.roles, vec!["tenant-admin".to_string()]);
    assert!(!format!("{created:?}").contains(&password));
    let stored = yggdrasil_auth::user::find_user_by_id(&fx.tenant.db, &created.user.id)
        .await
        .unwrap()
        .unwrap();
    assert!(yggdrasil_auth::verify_password(&password, &stored.password_hash).unwrap());
    assert!(stored.must_change_password);
    // Una password scelta non torna indietro.
    let chosen = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("luca", Some("scelta-lunga"), &[]),
    )
    .await
    .unwrap();
    assert_eq!(chosen.generated_password, None);
    assert!(chosen.user.must_change_password);
}

#[tokio::test]
async fn chosen_password_too_short() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let error = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("mario", Some("corta"), &[]),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Invalid {
                field: "password",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!format!("{error:?}").contains("corta\""));
}

#[tokio::test]
async fn username_rules_and_duplicate() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let long = "a".repeat(65);
    for username in [
        "ab",
        "Mario",
        "-mario",
        ".mario",
        "ma rio",
        "mario@x",
        long.as_str(),
        "",
    ] {
        let result = users::create_user(
            &fx.state,
            &fx.tenant,
            &admin,
            new_user(username, Some("password-lunga"), &[]),
        )
        .await;
        assert!(
            matches!(
                result,
                Err(ServiceError::Invalid {
                    field: "username",
                    ..
                })
            ),
            "{username}: {result:?}"
        );
    }
    let mut bad = new_user("mario", Some("password-lunga"), &[]);
    bad.display_name = String::new();
    assert!(matches!(
        users::create_user(&fx.state, &fx.tenant, &admin, bad).await,
        Err(ServiceError::Invalid {
            field: "display_name",
            ..
        })
    ));
    for email in [
        "senza-chiocciola",
        "a@b",
        "@dominio.it",
        "a@.it",
        "a b@c.it",
    ] {
        let mut bad = new_user("mario", Some("password-lunga"), &[]);
        bad.email = Some(email.to_string());
        let result = users::create_user(&fx.state, &fx.tenant, &admin, bad).await;
        assert!(
            matches!(result, Err(ServiceError::Invalid { field: "email", .. })),
            "{email}: {result:?}"
        );
    }
    let long_ok = "m".repeat(64);
    for username in ["mario.rossi", "m_r-1", "007", long_ok.as_str()] {
        users::create_user(
            &fx.state,
            &fx.tenant,
            &admin,
            new_user(username, Some("password-lunga"), &[]),
        )
        .await
        .unwrap();
    }
    let error = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("mario.rossi", Some("password-lunga"), &[]),
    )
    .await
    .unwrap_err();
    assert_eq!(error, ServiceError::Duplicate { field: "username" });
    assert_eq!(error.status(), axum::http::StatusCode::CONFLICT);
}

#[tokio::test]
async fn cannot_touch_privacy_admin_holder() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let privacy = add_user(&fx, "privacy", &["privacy-admin"]).await;
    let peer = add_user(&fx, "pari", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let (state, tenant) = (&fx.state, &fx.tenant);

    assert_eq!(
        users::update_user(state, tenant, &admin, &privacy, rename("X")).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::update_user(state, tenant, &admin, &privacy, disable()).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::reset_password(state, tenant, &admin, &privacy, None).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::set_user_roles(state, tenant, &admin, &privacy, vec![]).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::delete_user(state, tenant, &admin, &privacy).await,
        Err(ServiceError::Forbidden)
    );
    assert!(
        users::get_user(state, tenant, &privacy)
            .await
            .unwrap()
            .active
    );

    // Su un pari tenant-admin si può tutto.
    let view = users::update_user(state, tenant, &admin, &peer, rename("Pari"))
        .await
        .unwrap();
    assert_eq!(view.display_name, "Pari");
    assert!(
        users::reset_password(state, tenant, &admin, &peer, None)
            .await
            .unwrap()
            .is_some()
    );
    let view = users::set_user_roles(state, tenant, &admin, &peer, vec!["tenant-admin".into()])
        .await
        .unwrap();
    assert_eq!(view.roles, vec!["tenant-admin".to_string()]);
    assert!(
        !users::update_user(state, tenant, &admin, &peer, disable())
            .await
            .unwrap()
            .active
    );
    users::delete_user(state, tenant, &admin, &peer)
        .await
        .unwrap();
    assert_eq!(
        users::get_user(state, tenant, &peer).await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn cannot_act_on_self() {
    let fx = fixture().await;
    let admin_id = add_user(&fx, "admin", &["tenant-admin"]).await;
    add_user(&fx, "altro", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin_id).await;
    let (state, tenant) = (&fx.state, &fx.tenant);
    assert_eq!(
        users::update_user(state, tenant, &admin, &admin_id, disable()).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::delete_user(state, tenant, &admin, &admin_id).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::set_user_roles(state, tenant, &admin, &admin_id, vec![]).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::reset_password(state, tenant, &admin, &admin_id, None).await,
        Err(ServiceError::Forbidden)
    );
    // Il proprio nome si cambia.
    let view = users::update_user(state, tenant, &admin, &admin_id, rename("Io"))
        .await
        .unwrap();
    assert_eq!(view.display_name, "Io");
    assert!(view.active);
}

#[tokio::test]
async fn cannot_remove_stronger_role() {
    let fx = fixture().await;
    add_role(
        &fx,
        "registrazioni",
        10,
        &[(Module::CallRecordings, Level::Lettura)],
    )
    .await;
    add_role(
        &fx,
        "centralino",
        10,
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let ascolto = add_user(&fx, "ascolto", &["registrazioni", "centralino"]).await;
    let semplice = add_user(&fx, "semplice", &["centralino"]).await;
    let admin = actor(&fx, &admin).await;
    let (state, tenant) = (&fx.state, &fx.tenant);
    assert_eq!(
        users::set_user_roles(state, tenant, &admin, &ascolto, vec!["centralino".into()]).await,
        Err(ServiceError::Forbidden)
    );
    // Aggiungere un ruolo più forte a un utente inferiore: vietato.
    assert_eq!(
        users::set_user_roles(
            state,
            tenant,
            &admin,
            &semplice,
            vec!["centralino".into(), "registrazioni".into()]
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::get_user(state, tenant, &ascolto)
            .await
            .unwrap()
            .roles,
        vec!["registrazioni".to_string(), "centralino".to_string()]
    );
}

#[tokio::test]
async fn breakglass_does_not_grant() {
    let fx = fixture().await;
    let target = add_user(&fx, "bersaglio", &[]).await;
    let elevated = add_user(&fx, "elevato", &[]).await;
    add_user(&fx, "admin", &["tenant-admin"]).await;
    yggdrasil_acl::activate_breakglass(
        &fx.state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "operatore".to_string(),
            elevated_user: elevated.clone(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(fx.tenant.slug.clone()),
            reason: "prova".to_string(),
            expires_at: mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
            ),
        },
        false,
    )
    .await
    .unwrap();
    let actor = Actor::tenant(&elevated, &[]);
    let (state, tenant) = (&fx.state, &fx.tenant);
    assert_eq!(
        users::create_user(
            state,
            tenant,
            &actor,
            new_user("nuovo", Some("password-lunga"), &[])
        )
        .await
        .unwrap_err(),
        ServiceError::Forbidden
    );
    assert_eq!(
        users::update_user(state, tenant, &actor, &target, rename("X")).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::update_user(state, tenant, &actor, &target, disable()).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::set_user_roles(state, tenant, &actor, &target, vec![]).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::reset_password(state, tenant, &actor, &target, None).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::delete_user(state, tenant, &actor, &target).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::create_role(
            state,
            tenant,
            &actor,
            roles::NewRole {
                slug: "nuovo".into(),
                name: "Nuovo".into(),
                description: None,
                priority: None,
                grants: vec![],
            }
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    // I permessi effettivi del profilo contano il breakglass.
    let me = users::me(state, tenant, &elevated).await.unwrap();
    assert_eq!(me.permissions.get(&Module::Users), Some(&Level::Scrittura));
    assert_eq!(me.permissions.len(), Module::ALL.len());
}

#[tokio::test]
async fn last_manager_guard_on_every_path() {
    let fx = fixture().await;
    add_role(
        &fx,
        "gestori",
        10,
        &[
            (Module::Users, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let manager = add_user(&fx, "gestore", &["gestori"]).await;
    // Un amministratore disattivato non conta come gestore.
    let inactive = add_user_with(&fx, "spento", &["tenant-admin"], false, "-").await;
    let inactive = actor(&fx, &inactive).await;
    let manager_actor = actor(&fx, &manager).await;
    let (state, tenant) = (&fx.state, &fx.tenant);

    assert_eq!(
        users::update_user(state, tenant, &inactive, &manager, disable()).await,
        Err(ServiceError::LastUserManager)
    );
    assert_eq!(
        users::delete_user(state, tenant, &inactive, &manager).await,
        Err(ServiceError::LastUserManager)
    );
    assert_eq!(
        users::set_user_roles(state, tenant, &platform(), &manager, vec![]).await,
        Err(ServiceError::LastUserManager)
    );
    assert_eq!(
        users::set_user_roles(state, tenant, &inactive, &manager, vec![]).await,
        Err(ServiceError::LastUserManager)
    );
    assert_eq!(
        roles::update_role(
            state,
            tenant,
            &manager_actor,
            "gestori",
            roles::RolePatch {
                grants: Some(vec![
                    GrantEntry {
                        module: Module::Users,
                        level: Level::Lettura
                    },
                    GrantEntry {
                        module: Module::Extensions,
                        level: Level::Scrittura
                    },
                ]),
                ..Default::default()
            }
        )
        .await,
        Err(ServiceError::LastUserManager)
    );
    assert_eq!(
        ServiceError::LastUserManager.status(),
        axum::http::StatusCode::CONFLICT
    );
    // Niente è cambiato.
    let view = users::get_user(state, tenant, &manager).await.unwrap();
    assert!(view.active);
    assert_eq!(view.roles, vec!["gestori".to_string()]);
    let role = roles::get_role(state, tenant, "gestori").await.unwrap();
    assert!(role.grants.contains(&GrantEntry {
        module: Module::Users,
        level: Level::Scrittura
    }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn last_manager_guard_concurrent() {
    let fx = fixture().await;
    let a = add_user(&fx, "anna", &["tenant-admin"]).await;
    let b = add_user(&fx, "bruno", &["tenant-admin"]).await;
    let actor_a = actor(&fx, &a).await;
    let actor_b = actor(&fx, &b).await;
    let (state, tenant) = (&fx.state, &fx.tenant);
    // Più giri: senza il blocco la gara si perde quasi sempre almeno una volta.
    for round in 0..5 {
        let (first, second) = tokio::join!(
            users::update_user(state, tenant, &actor_a, &b, disable()),
            users::update_user(state, tenant, &actor_b, &a, disable()),
        );
        let outcomes = [first.map(|_| ()), second.map(|_| ())];
        assert_eq!(
            outcomes.iter().filter(|outcome| outcome.is_ok()).count(),
            1,
            "giro {round}: {outcomes:?}"
        );
        assert!(
            outcomes.contains(&Err(ServiceError::LastUserManager)),
            "giro {round}: {outcomes:?}"
        );
        assert_eq!(count(&fx, "users", doc! { "active": true }).await, 1);
        fx.tenant
            .db
            .collection::<Document>("users")
            .update_many(doc! {}, doc! { "$set": { "active": true } })
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn reset_closes_all_sessions() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let target = add_user(&fx, "mario", &[]).await;
    open_session(&fx, &target).await;
    open_session(&fx, &target).await;
    let admin = actor(&fx, &admin).await;
    let generated = users::reset_password(&fx.state, &fx.tenant, &admin, &target, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(generated.chars().count(), 20);
    assert!(sessions_of(&fx, &target).await.is_empty());
    let stored = yggdrasil_auth::user::find_user_by_id(&fx.tenant.db, &target)
        .await
        .unwrap()
        .unwrap();
    assert!(stored.must_change_password);
    assert!(yggdrasil_auth::verify_password(&generated, &stored.password_hash).unwrap());

    open_session(&fx, &target).await;
    let chosen = users::reset_password(
        &fx.state,
        &fx.tenant,
        &admin,
        &target,
        Some("scelta-lunga".to_string()),
    )
    .await
    .unwrap();
    assert_eq!(chosen, None);
    assert!(sessions_of(&fx, &target).await.is_empty());
    assert!(matches!(
        users::reset_password(&fx.state, &fx.tenant, &admin, &target, Some("corta".into())).await,
        Err(ServiceError::Invalid {
            field: "password",
            ..
        })
    ));
}

#[tokio::test]
async fn change_own_password_keeps_current_session() {
    let fx = fixture().await;
    let hash = yggdrasil_auth::hash_password("vecchia-password").unwrap();
    let id = add_user_with(&fx, "mario", &[], true, &hash).await;
    fx.tenant
        .db
        .collection::<Document>("users")
        .update_one(
            doc! { "_id": &id },
            doc! { "$set": { "must_change_password": true } },
        )
        .await
        .unwrap();
    let keep = open_session(&fx, &id).await;
    open_session(&fx, &id).await;
    open_session(&fx, &id).await;
    let (state, tenant) = (&fx.state, &fx.tenant);
    assert!(matches!(
        users::change_own_password(state, tenant, &id, "sbagliata!", "nuova-password", &keep).await,
        Err(ServiceError::Invalid {
            field: "current_password",
            ..
        })
    ));
    assert!(matches!(
        users::change_own_password(
            state,
            tenant,
            &id,
            "vecchia-password",
            "vecchia-password",
            &keep
        )
        .await,
        Err(ServiceError::Invalid {
            field: "new_password",
            ..
        })
    ));
    assert!(matches!(
        users::change_own_password(state, tenant, &id, "vecchia-password", "corta", &keep).await,
        Err(ServiceError::Invalid {
            field: "new_password",
            ..
        })
    ));
    assert_eq!(sessions_of(&fx, &id).await.len(), 3);
    users::change_own_password(
        state,
        tenant,
        &id,
        "vecchia-password",
        "nuova-password",
        &keep,
    )
    .await
    .unwrap();
    assert_eq!(sessions_of(&fx, &id).await, vec![keep]);
    let stored = yggdrasil_auth::user::find_user_by_id(&fx.tenant.db, &id)
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.must_change_password);
    assert!(yggdrasil_auth::verify_password("nuova-password", &stored.password_hash).unwrap());
    assert_eq!(
        users::change_own_password(state, tenant, "nessuno", "a", "nuova-password", "x").await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn delete_cleans_everything() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let target = add_user(&fx, "mario", &["tenant-admin"]).await;
    open_session(&fx, &target).await;
    yggdrasil_telephony::extension::create_extension(&fx.tenant.db, "101", "Mario", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::contacts::link_user(&fx.tenant.db, "101", Some(&target))
        .await
        .unwrap();
    fx.tenant
        .db
        .collection::<Document>("personal_contacts")
        .insert_one(doc! { "owner": &target, "first_name": "Zorba" })
        .await
        .unwrap();
    fx.tenant
        .db
        .collection::<Document>("personal_settings")
        .insert_one(doc! { "_id": &target })
        .await
        .unwrap();
    assert_eq!(
        users::get_user(&fx.state, &fx.tenant, &target)
            .await
            .unwrap()
            .extension
            .as_deref(),
        Some("101")
    );
    let admin = actor(&fx, &admin).await;
    users::delete_user(&fx.state, &fx.tenant, &admin, &target)
        .await
        .unwrap();
    assert_eq!(count(&fx, "users", doc! { "_id": &target }).await, 0);
    assert_eq!(
        count(&fx, "role_assignments", doc! { "_id": &target }).await,
        0
    );
    assert!(sessions_of(&fx, &target).await.is_empty());
    assert_eq!(
        count(&fx, "personal_contacts", doc! { "owner": &target }).await,
        0
    );
    assert_eq!(
        count(&fx, "personal_settings", doc! { "_id": &target }).await,
        0
    );
    assert_eq!(
        count(&fx, "extensions", doc! { "user_id": &target }).await,
        0
    );
    assert_eq!(count(&fx, "extensions", doc! { "_id": "101" }).await, 1);
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        fx.state.asterisk_reload.notified(),
    )
    .await
    .expect("configurazione rigenerata e reload notificato");
    let actions: Vec<String> = audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| entry.action)
        .collect();
    assert!(
        actions.contains(&audit::USER_DELETE.to_string()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&audit::EXTENSION_USER_UNLINK.to_string()),
        "{actions:?}"
    );
    assert_eq!(
        users::delete_user(&fx.state, &fx.tenant, &admin, &target).await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn list_paginates_without_repeats() {
    let fx = fixture().await;
    for index in 1..=7 {
        add_user(&fx, &format!("utente{index:02}"), &[]).await;
    }
    let mut seen = Vec::new();
    let mut after = None;
    let mut sizes = Vec::new();
    loop {
        let page = users::list_users(
            &fx.state,
            &fx.tenant,
            UserFilter::default(),
            PageRequest { limit: 3, after },
        )
        .await
        .unwrap();
        sizes.push(page.items.len());
        seen.extend(page.items.into_iter().map(|user| user.username));
        after = page.next_after;
        if after.is_none() {
            break;
        }
        assert!(sizes.len() < 5, "paginazione infinita");
    }
    assert_eq!(sizes, vec![3, 3, 1]);
    let unique: BTreeSet<_> = seen.iter().cloned().collect();
    assert_eq!(unique.len(), 7);
    let mut sorted = seen.clone();
    sorted.sort();
    assert_eq!(seen, sorted);
}

#[tokio::test]
async fn filters_q_active_role() {
    let fx = fixture().await;
    let mario = add_user(&fx, "mario", &["tenant-admin"]).await;
    fx.tenant
        .db
        .collection::<Document>("users")
        .update_one(
            doc! { "_id": &mario },
            doc! { "$set": { "display_name": "Mario Rossi", "email": "m.rossi@esempio.it" } },
        )
        .await
        .unwrap();
    add_user_with(&fx, "anna", &[], false, "-").await;
    add_user(&fx, "luca", &["privacy-admin"]).await;
    let names = |filter: UserFilter| {
        let (state, tenant) = (&fx.state, &fx.tenant);
        async move {
            users::list_users(
                state,
                tenant,
                filter,
                PageRequest {
                    limit: 50,
                    after: None,
                },
            )
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|user| user.username)
            .collect::<Vec<_>>()
        }
    };
    let q = |text: &str| UserFilter {
        q: Some(text.to_string()),
        ..Default::default()
    };
    assert_eq!(names(q("ROSS")).await, vec!["mario"]);
    assert_eq!(names(q("esempio.it")).await, vec!["mario"]);
    assert_eq!(names(q("lu")).await, vec!["luca"]);
    assert_eq!(names(q(".*")).await, Vec::<String>::new());
    assert_eq!(
        names(UserFilter {
            active: Some(false),
            ..Default::default()
        })
        .await,
        vec!["anna"]
    );
    assert_eq!(
        names(UserFilter {
            active: Some(true),
            ..Default::default()
        })
        .await,
        vec!["luca", "mario"]
    );
    assert_eq!(
        names(UserFilter {
            role: Some("tenant-admin".to_string()),
            ..Default::default()
        })
        .await,
        vec!["mario"]
    );
}

#[tokio::test]
async fn create_audits_assigned_roles() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("mario", Some("password-lunga"), &["tenant-admin"]),
    )
    .await
    .unwrap();
    users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("senza", Some("password-lunga"), &[]),
    )
    .await
    .unwrap();
    let entries = audit::list(&fx.tenant.db).await.unwrap();
    let subjects: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.action == audit::USER_CREATE)
        .map(|entry| entry.subject.as_str())
        .collect();
    assert!(
        subjects.contains(&"mario: nessuno → tenant-admin"),
        "{subjects:?}"
    );
    assert!(
        subjects.contains(&"senza: nessuno → nessuno"),
        "{subjects:?}"
    );
}

#[tokio::test]
async fn create_trims_username() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let created = users::create_user(
        &fx.state,
        &fx.tenant,
        &admin,
        new_user("  mario ", Some("password-lunga"), &[]),
    )
    .await
    .unwrap();
    assert_eq!(created.user.username, "mario");
}

#[tokio::test]
async fn platform_assigns_privacy_admin() {
    let fx = fixture().await;
    let id = add_user(&fx, "mario", &["tenant-admin"]).await;
    let view = users::set_user_roles(
        &fx.state,
        &fx.tenant,
        &platform(),
        &id,
        vec!["tenant-admin".into(), "privacy-admin".into()],
    )
    .await
    .unwrap();
    assert_eq!(
        view.roles,
        vec!["tenant-admin".to_string(), "privacy-admin".to_string()]
    );
    // La piattaforma reimposta la password e crea utenti, non cancella.
    assert!(
        users::reset_password(&fx.state, &fx.tenant, &platform(), &id, None)
            .await
            .unwrap()
            .is_some()
    );
    users::create_user(
        &fx.state,
        &fx.tenant,
        &platform(),
        new_user("luca", None, &["privacy-admin"]),
    )
    .await
    .unwrap();
    assert_eq!(
        users::delete_user(&fx.state, &fx.tenant, &platform(), &id).await,
        Err(ServiceError::Forbidden)
    );
    let entries = audit::list(&fx.tenant.db).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == audit::USER_ROLES && entry.user == "piattaforma:pa1"),
        "{entries:?}"
    );
    let control = platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap();
    let pairs: Vec<(String, String)> = control
        .iter()
        .map(|entry| (entry.action.clone(), entry.subject.clone()))
        .collect();
    assert!(
        pairs
            .iter()
            .any(|(action, subject)| action == "tenant_user.roles"
                && subject.starts_with("acme/mario")),
        "{pairs:?}"
    );
    assert!(
        pairs
            .iter()
            .any(|(action, subject)| action == "tenant_user.password_reset"
                && subject == "acme/mario"),
        "{pairs:?}"
    );
    assert!(
        pairs
            .iter()
            .any(|(action, subject)| action == "tenant_user.create"
                && subject == "acme/luca: nessuno → privacy-admin"),
        "{pairs:?}"
    );
    assert!(control.iter().all(|entry| entry.user == "pa1"));
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn audit_has_no_secrets() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");
    let fx = fixture().await;
    let admin_id = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin_id).await;
    let (state, tenant) = (&fx.state, &fx.tenant);
    let mut secrets = vec![
        "Scelta-Segreta-111".to_string(),
        "Reimpostata-Segreta-222".to_string(),
        "Cambiata-Segreta-333".to_string(),
    ];

    let mario = users::create_user(
        state,
        tenant,
        &admin,
        new_user("mario", Some(&secrets[0]), &[]),
    )
    .await
    .unwrap();
    let luca = users::create_user(state, tenant, &admin, new_user("luca", None, &[]))
        .await
        .unwrap();
    secrets.push(luca.generated_password.clone().unwrap());
    let id = mario.user.id.clone();
    users::update_user(state, tenant, &admin, &id, rename("Mario R"))
        .await
        .unwrap();
    users::update_user(state, tenant, &admin, &id, disable())
        .await
        .unwrap();
    users::update_user(
        state,
        tenant,
        &admin,
        &id,
        UserPatch {
            active: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    users::set_user_roles(state, tenant, &admin, &id, vec!["tenant-admin".into()])
        .await
        .unwrap();
    users::reset_password(state, tenant, &admin, &id, Some(secrets[1].clone()))
        .await
        .unwrap();
    let generated = users::reset_password(state, tenant, &admin, &luca.user.id, None)
        .await
        .unwrap()
        .unwrap();
    secrets.push(generated);
    let keep = open_session(&fx, &id).await;
    users::change_own_password(state, tenant, &id, &secrets[1], &secrets[2], &keep)
        .await
        .unwrap();
    // Errori con la password: nemmeno loro la scrivono.
    let _ = users::change_own_password(state, tenant, &id, &secrets[0], &secrets[1], &keep).await;
    roles::create_role(
        state,
        tenant,
        &admin,
        roles::NewRole {
            slug: "centralino".into(),
            name: "Centralino".into(),
            description: None,
            priority: None,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Lettura,
            }],
        },
    )
    .await
    .unwrap();
    roles::update_role(
        state,
        tenant,
        &admin,
        "centralino",
        roles::RolePatch {
            name: Some("Centralino 2".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    roles::delete_role(state, tenant, &admin, "centralino")
        .await
        .unwrap();
    users::delete_user(state, tenant, &admin, &luca.user.id)
        .await
        .unwrap();

    let entries = audit::list(&fx.tenant.db).await.unwrap();
    let actions: BTreeSet<&str> = entries.iter().map(|entry| entry.action.as_str()).collect();
    for expected in [
        audit::USER_CREATE,
        audit::USER_UPDATE,
        audit::USER_DISABLE,
        audit::USER_ENABLE,
        audit::USER_DELETE,
        audit::USER_ROLES,
        audit::USER_PASSWORD_RESET,
        audit::USER_PASSWORD_CHANGE,
        audit::ROLE_CREATE,
        audit::ROLE_UPDATE,
        audit::ROLE_DELETE,
    ] {
        assert!(actions.contains(expected), "{expected}: {actions:?}");
    }
    assert_eq!(audit::USER_CREATE, "user.create");
    assert_eq!(audit::USER_PASSWORD_CHANGE, "user.password_change");
    assert_eq!(audit::ROLE_DELETE, "role.delete");
    let roles_entry = entries
        .iter()
        .find(|entry| entry.action == audit::USER_ROLES)
        .unwrap();
    assert!(roles_entry.subject.contains("mario"), "{roles_entry:?}");
    assert!(
        roles_entry.subject.contains("tenant-admin"),
        "{roles_entry:?}"
    );
    let captured = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    for secret in &secrets {
        for entry in &entries {
            assert!(!entry.subject.contains(secret.as_str()), "{entry:?}");
            assert!(!entry.user.contains(secret.as_str()), "{entry:?}");
        }
        assert!(!captured.contains(secret.as_str()), "segreto nel log");
    }
}

/// La piattaforma non modifica né disattiva utenti (spec §6.6): solo
/// creazione, ruoli e reimpostazione della password.
#[tokio::test]
async fn platform_cannot_update_user() {
    let fx = fixture().await;
    let id = add_user(&fx, "mario", &[]).await;
    add_user(&fx, "admin", &["tenant-admin"]).await;
    let (state, tenant) = (&fx.state, &fx.tenant);
    assert_eq!(
        users::update_user(state, tenant, &platform(), &id, rename("X")).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        users::update_user(state, tenant, &platform(), &id, disable()).await,
        Err(ServiceError::Forbidden)
    );
    let view = users::get_user(state, tenant, &id).await.unwrap();
    assert!(view.active);
    assert_eq!(view.display_name, "Nome mario");
}

/// Gara fra un amministratore che toglie i ruoli a un utente e la
/// piattaforma che gli dà `privacy-admin`: il ruolo più forte non sparisce
/// mai in silenzio (l'amministratore riceve `Forbidden` se arriva dopo).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_roles_race_never_drops_stronger_role() {
    let fx = fixture().await;
    add_role(
        &fx,
        "centralino",
        10,
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let target = add_user(&fx, "mario", &["centralino"]).await;
    let admin = actor(&fx, &admin).await;
    let platform = platform();
    let (state, tenant) = (&fx.state, &fx.tenant);
    for round in 0..10 {
        assign_roles(
            &fx.state.mongo,
            &fx.tenant.slug,
            &target,
            vec!["centralino".into()],
        )
        .await
        .unwrap();
        let (weak, strong) = tokio::join!(
            users::set_user_roles(state, tenant, &admin, &target, vec![]),
            users::set_user_roles(
                state,
                tenant,
                &platform,
                &target,
                vec!["centralino".into(), "privacy-admin".into()]
            ),
        );
        strong.unwrap();
        assert!(
            matches!(weak, Ok(_) | Err(ServiceError::Forbidden)),
            "giro {round}: {weak:?}"
        );
        let roles = users::get_user(state, tenant, &target).await.unwrap().roles;
        assert!(
            roles.contains(&"privacy-admin".to_string()),
            "giro {round}: privacy-admin tolto in silenzio ({roles:?})"
        );
    }
}

/// Se la pulizia dopo la cancellazione non riesce (qui la rigenerazione
/// della configurazione, con la cartella che è un file), l'utente è
/// comunque cancellato, l'audit scritto e il chiamante riceve `Ok`.
#[tokio::test]
async fn delete_audited_even_if_cleanup_fails() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let target = add_user(&fx, "mario", &[]).await;
    yggdrasil_telephony::extension::create_extension(&fx.tenant.db, "101", "Mario", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::contacts::link_user(&fx.tenant.db, "101", Some(&target))
        .await
        .unwrap();
    fx.tenant
        .db
        .collection::<Document>("personal_contacts")
        .insert_one(doc! { "owner": &target, "first_name": "Zorba" })
        .await
        .unwrap();
    let not_a_dir = tempfile::NamedTempFile::new().unwrap();
    let mut state = fx.state.clone();
    state.asterisk_config_dir = not_a_dir.path().join("sotto");
    let admin = actor(&fx, &admin).await;
    users::delete_user(&state, &fx.tenant, &admin, &target)
        .await
        .unwrap();
    assert_eq!(count(&fx, "users", doc! { "_id": &target }).await, 0);
    assert_eq!(
        count(&fx, "extensions", doc! { "user_id": &target }).await,
        0
    );
    assert_eq!(
        count(&fx, "personal_contacts", doc! { "owner": &target }).await,
        0
    );
    let entries = audit::list(&fx.tenant.db).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == audit::USER_DELETE && entry.subject == "mario"),
        "{entries:?}"
    );
}
