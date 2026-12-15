//! Servizio delle applicazioni del tenant e dei loro token (Fase 4, pezzo 2,
//! Task 2) con MongoDB: regole di concessione di spec §6, campi di §7,
//! token di §8 (valore una volta sola, solo l'hash nel DB, stato,
//! autenticazione del Bearer), limiti, paginazione, audit e log senza
//! segreti.

use crate::users_service::{Fx, actor, add_user, fixture, platform};

use mongodb::bson::{DateTime, Document, doc};
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_auth::app_token::{
    APP_TOKENS_COLLECTION, APPLICATIONS_COLLECTION, AppTokenDoc, ApplicationDoc, hash_secret,
};
use yggdrasil_db::{TenantDocument, TenantStatus};
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::applications::{
    self, ApplicationFilter, ApplicationPatch, NewApplication, NewToken, TokenRejection,
    TokenStatus,
};
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::personal_tokens::{self, NewPersonalToken};
use yggdrasil_server::services::{ServiceError, audit};

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

fn new_app(name: &str, grants: Vec<GrantEntry>) -> NewApplication {
    NewApplication {
        name: name.to_string(),
        description: None,
        grants,
    }
}

fn page(limit: u32, after: Option<String>) -> PageRequest {
    PageRequest { limit, after }
}

fn in_secs(secs: i64) -> DateTime {
    let now = SystemTime::now();
    let at = if secs >= 0 {
        now + Duration::from_secs(secs.unsigned_abs())
    } else {
        now - Duration::from_secs(secs.unsigned_abs())
    };
    DateTime::from_system_time(at)
}

/// Amministratore del tenant (`tenant-admin`).
async fn admin(fx: &Fx) -> Actor {
    let id = add_user(fx, "admin", &["tenant-admin"]).await;
    actor(fx, &id).await
}

/// Amministratore con anche `privacy-admin` (dati personali e
/// registrazioni).
async fn privacy_admin(fx: &Fx) -> Actor {
    let id = add_user(fx, "privacy", &["tenant-admin", "privacy-admin"]).await;
    actor(fx, &id).await
}

/// Applicazione scritta direttamente nel DB, fuori dalle regole.
async fn insert_app(fx: &Fx, name: &str, grants: &[(Module, Level)], active: bool) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    fx.tenant
        .db
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .insert_one(ApplicationDoc {
            id: id.clone(),
            name: name.to_string(),
            description: None,
            grants: grants.iter().map(|(m, l)| grant(*m, *l)).collect(),
            active,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
            created_by: "altro".to_string(),
        })
        .await
        .unwrap();
    id
}

async fn token_doc(fx: &Fx, id: &str) -> Option<AppTokenDoc> {
    fx.tenant
        .db
        .collection::<AppTokenDoc>(APP_TOKENS_COLLECTION)
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
}

async fn set_token_field(fx: &Fx, id: &str, field: &str, value: DateTime) {
    fx.tenant
        .db
        .collection::<Document>(APP_TOKENS_COLLECTION)
        .update_one(doc! { "_id": id }, doc! { "$set": { field: value } })
        .await
        .unwrap();
}

/// Token nuovo senza etichetta né scadenza.
async fn new_token(fx: &Fx, actor: &Actor, app_id: &str) -> applications::CreatedToken {
    applications::create_token(&fx.state, &fx.tenant, actor, app_id, NewToken::default())
        .await
        .unwrap()
}

/// Nomi delle applicazioni trovate con `q` e `active`.
async fn found(fx: &Fx, q: &str, active: Option<bool>) -> Vec<String> {
    let filter = ApplicationFilter {
        q: Some(q.to_string()),
        active,
    };
    applications::list_applications(&fx.state, &fx.tenant, filter, page(50, None))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|app| app.name)
        .collect()
}

// ---------------------------------------------------------------------------
// Regole (Step 1)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn create_above_own_is_forbidden() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    assert_eq!(
        applications::create_application(
            &fx.state,
            &fx.tenant,
            &admin,
            new_app("Privacy", vec![grant(Module::PersonalData, Level::Lettura)]),
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    let page = applications::list_applications(
        &fx.state,
        &fx.tenant,
        ApplicationFilter::default(),
        page(10, None),
    )
    .await
    .unwrap();
    assert!(page.items.is_empty());
    // Entro i propri livelli si crea; i grants escono per tutti i moduli
    // concedibili, nell'ordine di `Module::ALL`.
    let view = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app(
            "Gestionale",
            vec![
                grant(Module::Contacts, Level::Scrittura),
                grant(Module::PersonalData, Level::Nessuno),
            ],
        ),
    )
    .await
    .unwrap();
    assert!(view.active);
    assert_eq!(view.active_tokens, 0);
    assert!(view.tokens.is_empty());
    let expected: Vec<Module> = Module::ALL
        .into_iter()
        .filter(|m| {
            !matches!(
                m,
                Module::Users | Module::Applications | Module::PersonalTokens | Module::WebCti
            )
        })
        .collect();
    assert_eq!(
        view.grants.iter().map(|g| g.module).collect::<Vec<_>>(),
        expected
    );
    assert!(
        view.grants
            .contains(&grant(Module::Contacts, Level::Scrittura))
    );
    assert!(
        view.grants
            .contains(&grant(Module::Extensions, Level::Nessuno))
    );
    // Chi ha i dati personali li concede.
    let privacy = privacy_admin(&fx).await;
    applications::create_application(
        &fx.state,
        &fx.tenant,
        &privacy,
        new_app("Privacy", vec![grant(Module::PersonalData, Level::Lettura)]),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn users_and_applications_not_grantable() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    for module in [Module::Users, Module::Applications] {
        for level in [Level::Elenco, Level::Nessuno] {
            match applications::create_application(
                &fx.state,
                &fx.tenant,
                &admin,
                new_app("Gestionale", vec![grant(module, level)]),
            )
            .await
            {
                Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "grants"),
                other => panic!("{module:?} {level:?}: {other:?}"),
            }
        }
    }
    let view = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    match applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &view.id,
        ApplicationPatch {
            grants: Some(vec![grant(Module::Users, Level::Lettura)]),
            ..Default::default()
        },
    )
    .await
    {
        Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "grants"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn duplicate_module_in_grants_invalid() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    match applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app(
            "Gestionale",
            vec![
                grant(Module::Contacts, Level::Lettura),
                grant(Module::Contacts, Level::Elenco),
            ],
        ),
    )
    .await
    {
        Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "grants"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn edit_checks_old_and_new_grants() {
    let fx = fixture().await;
    let id = insert_app(
        &fx,
        "Registratore",
        &[(Module::CallRecordings, Level::Scrittura)],
        true,
    )
    .await;
    let admin = admin(&fx).await;
    // Nemmeno abbassandola.
    assert_eq!(
        applications::update_application(
            &fx.state,
            &fx.tenant,
            &admin,
            &id,
            ApplicationPatch {
                grants: Some(vec![grant(Module::CallRecordings, Level::Nessuno)]),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    // Un'applicazione entro i livelli si modifica, ma non oltre.
    let view = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![grant(Module::Contacts, Level::Lettura)]),
    )
    .await
    .unwrap();
    assert_eq!(
        applications::update_application(
            &fx.state,
            &fx.tenant,
            &admin,
            &view.id,
            ApplicationPatch {
                grants: Some(vec![grant(Module::PersonalData, Level::Lettura)]),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    let updated = applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &view.id,
        ApplicationPatch {
            grants: Some(vec![grant(Module::Contacts, Level::Scrittura)]),
            description: Some(Some("Integrazione".into())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        updated
            .grants
            .contains(&grant(Module::Contacts, Level::Scrittura))
    );
    assert_eq!(updated.description.as_deref(), Some("Integrazione"));
    // Chi ha anche le registrazioni la modifica.
    let privacy = privacy_admin(&fx).await;
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &privacy,
        &id,
        ApplicationPatch {
            grants: Some(vec![grant(Module::CallRecordings, Level::Lettura)]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn token_on_stronger_app_forbidden() {
    let fx = fixture().await;
    let id = insert_app(
        &fx,
        "Registratore",
        &[(Module::CallRecordings, Level::Scrittura)],
        true,
    )
    .await;
    // Un token creato da chi può, per provare la revoca.
    let privacy = privacy_admin(&fx).await;
    let created =
        applications::create_token(&fx.state, &fx.tenant, &privacy, &id, NewToken::default())
            .await
            .unwrap();
    let admin = admin(&fx).await;
    assert_eq!(
        applications::create_token(&fx.state, &fx.tenant, &admin, &id, NewToken::default())
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::revoke_token(&fx.state, &fx.tenant, &admin, &id, &created.token.id).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::update_application(
            &fx.state,
            &fx.tenant,
            &admin,
            &id,
            ApplicationPatch {
                active: Some(false),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::delete_application(&fx.state, &fx.tenant, &admin, &id).await,
        Err(ServiceError::Forbidden)
    );
    let view = applications::get_application(&fx.state, &fx.tenant, &id)
        .await
        .unwrap();
    assert!(view.active);
    assert_eq!(view.active_tokens, 1);
}

/// Scritture con `actor`: tutte `Forbidden`.
async fn assert_every_write_forbidden(fx: &Fx, actor: &Actor) {
    let id = insert_app(fx, "Esistente", &[], true).await;
    let created = applications::create_token(
        &fx.state,
        &fx.tenant,
        &admin_of(fx).await,
        &id,
        NewToken::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        applications::create_application(&fx.state, &fx.tenant, actor, new_app("Nuova", vec![]))
            .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::update_application(
            &fx.state,
            &fx.tenant,
            actor,
            &id,
            ApplicationPatch {
                name: Some("Altro".into()),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::create_token(&fx.state, &fx.tenant, actor, &id, NewToken::default())
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::revoke_token(&fx.state, &fx.tenant, actor, &id, &created.token.id).await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        applications::delete_application(&fx.state, &fx.tenant, actor, &id).await,
        Err(ServiceError::Forbidden)
    );
}

/// Un secondo amministratore, per preparare i dati.
async fn admin_of(fx: &Fx) -> Actor {
    let id = add_user(
        fx,
        &format!("prep-{}", uuid::Uuid::new_v4()),
        &["tenant-admin"],
    )
    .await;
    actor(fx, &id).await
}

#[tokio::test]
async fn breakglass_does_not_grant() {
    let fx = fixture().await;
    // Utente senza ruoli propri (dentro solo per breakglass).
    let id = add_user(&fx, "breakglass", &[]).await;
    assert_every_write_forbidden(&fx, &Actor::tenant(&id, &[])).await;
}

#[tokio::test]
async fn platform_actor_forbidden() {
    let fx = fixture().await;
    assert_every_write_forbidden(&fx, &platform()).await;
}

#[tokio::test]
async fn name_rules_and_duplicate() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    for name in ["", "   ", &"a".repeat(61)] {
        match applications::create_application(&fx.state, &fx.tenant, &admin, new_app(name, vec![]))
            .await
        {
            Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "name"),
            other => panic!("{name:?}: {other:?}"),
        }
    }
    let mut long = new_app("Descrizione lunga", vec![]);
    long.description = Some("d".repeat(201));
    match applications::create_application(&fx.state, &fx.tenant, &admin, long).await {
        Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "description"),
        other => panic!("{other:?}"),
    }
    let sixty = "è".repeat(60);
    applications::create_application(&fx.state, &fx.tenant, &admin, new_app(&sixty, vec![]))
        .await
        .unwrap();
    let first = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    assert_eq!(
        applications::create_application(
            &fx.state,
            &fx.tenant,
            &admin,
            new_app("Gestionale", vec![]),
        )
        .await,
        Err(ServiceError::Duplicate { field: "name" })
    );
    // Rinominare con il nome di un'altra è un duplicato; con il proprio no.
    let second =
        applications::create_application(&fx.state, &fx.tenant, &admin, new_app("CRM", vec![]))
            .await
            .unwrap();
    assert_eq!(
        applications::update_application(
            &fx.state,
            &fx.tenant,
            &admin,
            &second.id,
            ApplicationPatch {
                name: Some("Gestionale".into()),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Duplicate { field: "name" })
    );
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &first.id,
        ApplicationPatch {
            name: Some("Gestionale".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn limits() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    let mut ids = Vec::new();
    for _ in 0..5 {
        let created =
            applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
                .await
                .unwrap();
        ids.push(created.token.id);
    }
    assert!(matches!(
        applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
            .await,
        Err(ServiceError::LimitReached { .. })
    ));
    // Un token revocato non conta.
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &ids[0])
        .await
        .unwrap();
    applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
        .await
        .unwrap();
    assert!(matches!(
        applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
            .await,
        Err(ServiceError::LimitReached { .. })
    ));
    // Neanche uno scaduto.
    set_token_field(&fx, &ids[1], "expires_at", in_secs(-10)).await;
    applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
        .await
        .unwrap();
    assert!(matches!(
        applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
            .await,
        Err(ServiceError::LimitReached { .. })
    ));
    // Cento applicazioni per tenant: 98 scritte direttamente, la centesima
    // con il servizio, la centunesima no.
    for index in 0..98 {
        insert_app(&fx, &format!("App {index:03}"), &[], true).await;
    }
    applications::create_application(&fx.state, &fx.tenant, &admin, new_app("Centesima", vec![]))
        .await
        .unwrap();
    assert!(matches!(
        applications::create_application(
            &fx.state,
            &fx.tenant,
            &admin,
            new_app("Centunesima", vec![]),
        )
        .await,
        Err(ServiceError::LimitReached { .. })
    ));
}

#[tokio::test]
async fn expires_at_in_past_invalid() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    for expires_at in [in_secs(-60), in_secs(-1)] {
        match applications::create_token(
            &fx.state,
            &fx.tenant,
            &admin,
            &app.id,
            NewToken {
                label: None,
                expires_at: Some(expires_at),
            },
        )
        .await
        {
            Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "expires_at"),
            other => panic!("{other:?}"),
        }
    }
    match applications::create_token(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        NewToken {
            label: Some("x".repeat(61)),
            expires_at: None,
        },
    )
    .await
    {
        Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "label"),
        other => panic!("{other:?}"),
    }
    let created = applications::create_token(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        NewToken {
            label: Some("gestionale".into()),
            expires_at: Some(in_secs(3600)),
        },
    )
    .await
    .unwrap();
    assert_eq!(created.token.status, TokenStatus::Active);
    assert_eq!(created.token.label.as_deref(), Some("gestionale"));
    assert!(created.token.expires_at.is_some());
    // Applicazione inesistente.
    assert_eq!(
        applications::create_token(
            &fx.state,
            &fx.tenant,
            &admin,
            "nessuna",
            NewToken::default()
        )
        .await
        .map(|_| ()),
        Err(ServiceError::NotFound)
    );
}

// ---------------------------------------------------------------------------
// Token e registro (Step 2)
// ---------------------------------------------------------------------------

/// Segreto del token (ultima parte).
fn secret_of(value: &str) -> &str {
    value.rsplit('_').next().unwrap()
}

#[tokio::test]
async fn value_only_on_creation() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![grant(Module::Contacts, Level::Lettura)]),
    )
    .await
    .unwrap();
    let created =
        applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
            .await
            .unwrap();
    let parts: Vec<&str> = created.value.split('_').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0], "yggt");
    assert_eq!(parts[1], "acme");
    assert_eq!(parts[2], created.token.id);
    assert_eq!(created.token.id.len(), 16);
    assert!(
        created
            .token
            .id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(parts[3].len(), 43);
    assert!(parts[3].bytes().all(|b| b.is_ascii_alphanumeric()));
    assert_eq!(
        created.token.prefix,
        format!("yggt_acme_{}", created.token.id)
    );
    let secret = secret_of(&created.value);
    let doc = token_doc(&fx, &created.token.id).await.unwrap();
    assert_eq!(doc.secret_hash, hash_secret(secret));
    assert_eq!(doc.app_id, app.id);
    // Il documento salvato non ha il valore né il segreto.
    let raw = fx
        .tenant
        .db
        .collection::<Document>(APP_TOKENS_COLLECTION)
        .find_one(doc! { "_id": &created.token.id })
        .await
        .unwrap()
        .unwrap();
    let raw = raw.to_string();
    assert!(!raw.contains(secret), "{raw}");
    assert!(!format!("{created:?}").contains(secret));
    let detail = applications::get_application(&fx.state, &fx.tenant, &app.id)
        .await
        .unwrap();
    assert_eq!(detail.tokens.len(), 1);
    assert_eq!(detail.tokens[0], created.token);
    let list = applications::list_applications(
        &fx.state,
        &fx.tenant,
        ApplicationFilter::default(),
        page(10, None),
    )
    .await
    .unwrap();
    for text in [format!("{detail:?}"), format!("{list:?}")] {
        assert!(!text.contains(secret), "{text}");
        assert!(!text.contains(&created.value), "{text}");
        assert!(!text.contains(&doc.secret_hash), "{text}");
    }
    assert!(list.items[0].tokens.is_empty());
    assert_eq!(list.items[0].active_tokens, 1);
}

#[tokio::test]
async fn authenticate_token_cases() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app(
            "Gestionale",
            vec![grant(Module::Contacts, Level::Scrittura)],
        ),
    )
    .await
    .unwrap();
    let good = new_token(&fx, &admin, &app.id).await;
    let (tenant, principal) = applications::authenticate_token(&fx.state, &good.value)
        .await
        .unwrap();
    assert_eq!(tenant.slug.as_str(), "acme");
    assert_eq!(principal.app_id, app.id);
    assert_eq!(principal.app_name, "Gestionale");
    assert_eq!(principal.token_id, good.token.id);
    assert_eq!(principal.prefix, good.token.prefix);
    assert_eq!(principal.expires_at, None);
    assert_eq!(
        principal.grants,
        vec![grant(Module::Contacts, Level::Scrittura)]
    );

    // Segreto sbagliato, id sconosciuto, forma sbagliata.
    let wrong_secret = format!("{}_{}", good.token.prefix, "A".repeat(43));
    let unknown_id = format!("yggt_acme_0123456789abcdef_{}", secret_of(&good.value));
    for raw in [
        wrong_secret.as_str(),
        unknown_id.as_str(),
        "yggt_acme_x",
        "",
    ] {
        assert_eq!(
            applications::authenticate_token(&fx.state, raw)
                .await
                .map(|_| ()),
            Err(TokenRejection::Unknown),
            "{raw}"
        );
    }
    // Slug di un altro tenant (attivo, ma il token non è suo).
    fx.state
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
    let other_tenant = good.value.replacen("yggt_acme_", "yggt_beta_", 1);
    let missing_tenant = good.value.replacen("yggt_acme_", "yggt_gamma_", 1);
    for raw in [&other_tenant, &missing_tenant] {
        assert_eq!(
            applications::authenticate_token(&fx.state, raw)
                .await
                .map(|_| ()),
            Err(TokenRejection::Unknown)
        );
    }

    // Scaduto: `Expired` solo con il segreto giusto.
    let expired = new_token(&fx, &admin, &app.id).await;
    set_token_field(&fx, &expired.token.id, "expires_at", in_secs(-1)).await;
    assert_eq!(
        applications::authenticate_token(&fx.state, &expired.value)
            .await
            .map(|_| ()),
        Err(TokenRejection::Expired {
            token_id: expired.token.id.clone()
        })
    );
    let expired_wrong = format!("{}_{}", expired.token.prefix, "B".repeat(43));
    assert_eq!(
        applications::authenticate_token(&fx.state, &expired_wrong)
            .await
            .map(|_| ()),
        Err(TokenRejection::Unknown)
    );

    // Revocato.
    let revoked = new_token(&fx, &admin, &app.id).await;
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &revoked.token.id)
        .await
        .unwrap();
    assert_eq!(
        applications::authenticate_token(&fx.state, &revoked.value)
            .await
            .map(|_| ()),
        Err(TokenRejection::Revoked {
            token_id: revoked.token.id.clone()
        })
    );
    let revoked_wrong = format!("{}_{}", revoked.token.prefix, "C".repeat(43));
    assert_eq!(
        applications::authenticate_token(&fx.state, &revoked_wrong)
            .await
            .map(|_| ()),
        Err(TokenRejection::Unknown)
    );

    // Applicazione sospesa, poi riattivata.
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        ApplicationPatch {
            active: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        applications::authenticate_token(&fx.state, &good.value)
            .await
            .map(|_| ()),
        Err(TokenRejection::Disabled {
            token_id: good.token.id.clone()
        })
    );
    assert_eq!(
        applications::authenticate_token(&fx.state, &wrong_secret)
            .await
            .map(|_| ()),
        Err(TokenRejection::Unknown)
    );
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        ApplicationPatch {
            active: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        applications::authenticate_token(&fx.state, &good.value)
            .await
            .is_ok()
    );

    // Tenant sospeso.
    fx.state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    assert_eq!(
        applications::authenticate_token(&fx.state, &good.value)
            .await
            .map(|_| ()),
        Err(TokenRejection::Unknown)
    );
    fx.state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "active" } },
        )
        .await
        .unwrap();
    assert!(
        applications::authenticate_token(&fx.state, &good.value)
            .await
            .is_ok()
    );

    // Applicazione cancellata.
    applications::delete_application(&fx.state, &fx.tenant, &admin, &app.id)
        .await
        .unwrap();
    assert_eq!(
        applications::authenticate_token(&fx.state, &good.value)
            .await
            .map(|_| ()),
        Err(TokenRejection::Unknown)
    );
}

/// Applicazione cancellata ma con un token rimasto (per esempio scritto a
/// metà): `Unknown`, mai `Disabled`.
#[tokio::test]
async fn orphan_token_is_unknown() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    let created =
        applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
            .await
            .unwrap();
    fx.tenant
        .db
        .collection::<Document>(APPLICATIONS_COLLECTION)
        .delete_one(doc! { "_id": &app.id })
        .await
        .unwrap();
    assert_eq!(
        applications::authenticate_token(&fx.state, &created.value)
            .await
            .map(|_| ()),
        Err(TokenRejection::Unknown)
    );
}

#[tokio::test]
async fn revoke_is_idempotent() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    let created =
        applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
            .await
            .unwrap();
    for _ in 0..2 {
        applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &created.token.id)
            .await
            .unwrap();
    }
    let entries = audit::list(&fx.tenant.db).await.unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|e| e.action == audit::APPLICATION_TOKEN_REVOKE)
            .count(),
        1
    );
    let doc = token_doc(&fx, &created.token.id).await.unwrap();
    assert!(doc.revoked_at.is_some());
    assert_eq!(doc.revoked_by.as_deref(), Some(admin.audit_name().as_str()));
    let detail = applications::get_application(&fx.state, &fx.tenant, &app.id)
        .await
        .unwrap();
    assert_eq!(detail.tokens[0].status, TokenStatus::Revoked);
    assert!(detail.tokens[0].revoked_at.is_some());
    // Token sconosciuto o di un'altra applicazione: `NotFound`.
    let other =
        applications::create_application(&fx.state, &fx.tenant, &admin, new_app("CRM", vec![]))
            .await
            .unwrap();
    assert_eq!(
        applications::revoke_token(&fx.state, &fx.tenant, &admin, &other.id, &created.token.id)
            .await,
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, "0123456789abcdef")
            .await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn delete_removes_all_tokens() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    let other =
        applications::create_application(&fx.state, &fx.tenant, &admin, new_app("CRM", vec![]))
            .await
            .unwrap();
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(
            applications::create_token(&fx.state, &fx.tenant, &admin, &app.id, NewToken::default())
                .await
                .unwrap()
                .token
                .id,
        );
    }
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &ids[0])
        .await
        .unwrap();
    let kept = applications::create_token(
        &fx.state,
        &fx.tenant,
        &admin,
        &other.id,
        NewToken::default(),
    )
    .await
    .unwrap();
    applications::delete_application(&fx.state, &fx.tenant, &admin, &app.id)
        .await
        .unwrap();
    for id in &ids {
        assert!(token_doc(&fx, id).await.is_none());
    }
    assert!(token_doc(&fx, &kept.token.id).await.is_some());
    assert_eq!(
        applications::get_application(&fx.state, &fx.tenant, &app.id).await,
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        applications::delete_application(&fx.state, &fx.tenant, &admin, &app.id).await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn list_paginates_by_name() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let names = ["Gamma", "Alfa", "Eta", "Beta", "Zeta", "Delta", "Epsilon"];
    let mut ids = std::collections::HashMap::new();
    for name in names {
        let mut new = new_app(name, vec![]);
        if name == "Eta" {
            new.description = Some("Centralino in cloud".into());
        }
        let view = applications::create_application(&fx.state, &fx.tenant, &admin, new)
            .await
            .unwrap();
        ids.insert(name, view.id);
    }
    let mut seen = Vec::new();
    let mut sizes = Vec::new();
    let mut after = None;
    loop {
        let page = applications::list_applications(
            &fx.state,
            &fx.tenant,
            ApplicationFilter::default(),
            page(3, after),
        )
        .await
        .unwrap();
        sizes.push(page.items.len());
        seen.extend(page.items.into_iter().map(|app| app.name));
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(sizes, vec![3, 3, 1]);
    let mut sorted = names.to_vec();
    sorted.sort_unstable();
    assert_eq!(seen, sorted);

    // `q` nel nome (senza maiuscole) e nella descrizione.
    assert_eq!(found(&fx, "eta", None).await, vec!["Beta", "Eta", "Zeta"]);
    assert_eq!(found(&fx, "cloud", None).await, vec!["Eta"]);
    assert_eq!(found(&fx, ".*", None).await, Vec::<String>::new());
    // `active`.
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &ids["Beta"],
        ApplicationPatch {
            active: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(found(&fx, "eta", Some(true)).await, vec!["Eta", "Zeta"]);
    assert_eq!(found(&fx, "", Some(false)).await, vec!["Beta"]);
}

#[tokio::test]
async fn status_and_counts() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    let mut created = Vec::new();
    for _ in 0..3 {
        created.push(
            applications::create_token(
                &fx.state,
                &fx.tenant,
                &admin,
                &app.id,
                NewToken {
                    label: None,
                    expires_at: Some(in_secs(3600)),
                },
            )
            .await
            .unwrap(),
        );
    }
    let detail = applications::get_application(&fx.state, &fx.tenant, &app.id)
        .await
        .unwrap();
    assert_eq!(detail.active_tokens, 3);
    assert_eq!(detail.last_used_at, None);
    assert!(
        detail
            .tokens
            .iter()
            .all(|t| t.status == TokenStatus::Active)
    );
    // Uno scade, uno si revoca, uno si usa.
    set_token_field(&fx, &created[0].token.id, "expires_at", in_secs(-1)).await;
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &created[1].token.id)
        .await
        .unwrap();
    applications::touch_last_used(&fx.state, &fx.tenant, &created[2].token.id).await;
    let used = token_doc(&fx, &created[2].token.id)
        .await
        .unwrap()
        .last_used_at
        .unwrap();
    // Il secondo uso entro un minuto non riscrive.
    set_token_field(&fx, &created[2].token.id, "last_used_at", in_secs(-30)).await;
    applications::touch_last_used(&fx.state, &fx.tenant, &created[2].token.id).await;
    let rewritten = token_doc(&fx, &created[2].token.id)
        .await
        .unwrap()
        .last_used_at
        .unwrap();
    assert!(rewritten < used);

    let detail = applications::get_application(&fx.state, &fx.tenant, &app.id)
        .await
        .unwrap();
    assert_eq!(detail.active_tokens, 1);
    assert_eq!(detail.last_used_at, Some(rewritten));
    let status = |id: &str| {
        detail
            .tokens
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.status)
            .unwrap()
    };
    assert_eq!(status(&created[0].token.id), TokenStatus::Expired);
    assert_eq!(status(&created[1].token.id), TokenStatus::Revoked);
    assert_eq!(status(&created[2].token.id), TokenStatus::Active);
    assert_eq!(
        serde_json::to_value(TokenStatus::Expired).unwrap(),
        serde_json::json!("expired")
    );
    // L'elenco ha gli stessi conteggi (aggregazione).
    let list = applications::list_applications(
        &fx.state,
        &fx.tenant,
        ApplicationFilter::default(),
        page(10, None),
    )
    .await
    .unwrap();
    assert_eq!(list.items[0].active_tokens, 1);
    assert_eq!(list.items[0].last_used_at, Some(rewritten));
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Sottoscrittore globale del processo (nextest: un processo per test).
fn capture() -> Capture {
    static CAPTURE: std::sync::OnceLock<Capture> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = Capture::default();
            let writer = capture.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_global_default(subscriber).unwrap();
            capture
        })
        .clone()
}

#[tokio::test]
async fn audit_and_logs_have_no_secret() {
    let capture = capture();
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![grant(Module::Contacts, Level::Lettura)]),
    )
    .await
    .unwrap();
    let created = applications::create_token(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        NewToken {
            label: Some("ufficio".into()),
            expires_at: None,
        },
    )
    .await
    .unwrap();
    let hash = token_doc(&fx, &created.token.id).await.unwrap().secret_hash;
    // Autenticazioni riuscite e fallite, ultimo uso.
    applications::authenticate_token(&fx.state, &created.value)
        .await
        .unwrap();
    let wrong = format!("{}_{}", created.token.prefix, "Z".repeat(43));
    let _ = applications::authenticate_token(&fx.state, &wrong).await;
    applications::touch_last_used(&fx.state, &fx.tenant, &created.token.id).await;
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        ApplicationPatch {
            grants: Some(vec![grant(Module::Contacts, Level::Scrittura)]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    for active in [false, true] {
        applications::update_application(
            &fx.state,
            &fx.tenant,
            &admin,
            &app.id,
            ApplicationPatch {
                active: Some(active),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &created.token.id)
        .await
        .unwrap();
    applications::delete_application(&fx.state, &fx.tenant, &admin, &app.id)
        .await
        .unwrap();

    let entries = audit::list(&fx.tenant.db).await.unwrap();
    let ours: Vec<_> = entries
        .iter()
        .filter(|e| e.action.starts_with("application."))
        .collect();
    let actions: Vec<&str> = ours.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        vec![
            audit::APPLICATION_CREATE,
            audit::APPLICATION_TOKEN_CREATE,
            audit::APPLICATION_UPDATE,
            audit::APPLICATION_DISABLE,
            audit::APPLICATION_ENABLE,
            audit::APPLICATION_TOKEN_REVOKE,
            audit::APPLICATION_DELETE,
        ]
    );
    let token_subject = format!("Gestionale: {}", created.token.id);
    for entry in &ours {
        assert_eq!(entry.user, admin.audit_name());
        assert!(entry.subject.starts_with("Gestionale"), "{entry:?}");
        if entry.action.starts_with("application.token_") {
            assert!(entry.subject.starts_with(&token_subject), "{entry:?}");
            assert!(entry.subject.contains("ufficio"), "{entry:?}");
        }
    }
    assert!(ours[2].subject.contains("Contacts"), "{:?}", ours[2]);

    let secret = secret_of(&created.value);
    let log = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    for text in entries
        .iter()
        .map(|e| format!("{e:?}"))
        .chain(std::iter::once(log))
    {
        assert!(!text.contains(&created.value), "{text}");
        assert!(!text.contains(secret), "{text}");
        assert!(!text.contains(&hash), "{text}");
    }
}

/// Revoca di un token, modifica e cancellazione di un'applicazione avvisano
/// il bus degli eventi (spec Fase 4, pezzo 3, §10.6): le connessioni del
/// tenant rileggono subito la credenziale. Un token già revocato non avvisa
/// di nuovo.
#[tokio::test]
async fn events_notice_on_revoke_update_delete() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![grant(Module::Contacts, Level::Lettura)]),
    )
    .await
    .unwrap();
    let created = new_token(&fx, &admin, &app.id).await;
    let mut notices = fx.state.services.events().credential_notices();

    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &created.token.id)
        .await
        .unwrap();
    assert_eq!(notices.try_recv().unwrap(), "acme");
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app.id, &created.token.id)
        .await
        .unwrap();
    assert!(notices.try_recv().is_err());

    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app.id,
        ApplicationPatch {
            active: Some(false),
            ..ApplicationPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(notices.try_recv().unwrap(), "acme");

    applications::delete_application(&fx.state, &fx.tenant, &admin, &app.id)
        .await
        .unwrap();
    assert_eq!(notices.try_recv().unwrap(), "acme");
    assert!(notices.try_recv().is_err());
}

/// Una regola sola per l'etichetta dei due tipi di token (decisione 6 della
/// revisione): presente e vuota dopo il `trim` è 422 `validation` su
/// `label`, per le applicazioni come per i token personali.
#[tokio::test]
async fn empty_label_rejected_for_both() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &admin,
        new_app("Gestionale", vec![]),
    )
    .await
    .unwrap();
    for label in ["", "   "] {
        let app_result = applications::create_token(
            &fx.state,
            &fx.tenant,
            &admin,
            &app.id,
            NewToken {
                label: Some(label.to_string()),
                expires_at: None,
            },
        )
        .await;
        match app_result {
            Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "label"),
            other => panic!("applicazione, etichetta {label:?}: {other:?}"),
        }
        let personal_result = personal_tokens::create_token(
            &fx.state,
            &fx.tenant,
            &admin,
            NewPersonalToken {
                label: Some(label.to_string()),
                expires_at: in_secs(30 * 86_400),
                grants: None,
                me_access: true,
            },
        )
        .await;
        match personal_result {
            Err(ServiceError::Invalid { field, .. }) => assert_eq!(field, "label"),
            other => panic!("token personale, etichetta {label:?}: {other:?}"),
        }
    }
}
