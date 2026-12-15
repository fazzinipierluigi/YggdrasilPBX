//! Servizio dei token personali (pezzo 10, Task 2) con MongoDB: creazione
//! (valore una volta sola, hash a riposo), limiti anche in concorrenza,
//! elenchi a cursore, dettaglio, revoca, `authenticate` in ogni ramo, ciclo
//! di vita con l'utente, avvisi sulle credenziali, ultimo uso e audit senza
//! segreti.

use crate::users_service::{Fx, actor, add_role, add_user, add_user_with, fixture};

use mongodb::bson::{DateTime, Document, doc};
use std::time::{Duration, SystemTime};
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_auth::app_token::hash_secret;
use yggdrasil_auth::personal_token::{PERSONAL_TOKENS_COLLECTION, PersonalTokenDoc};
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::applications::TokenStatus;
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::personal_tokens::{
    self, CreatedPersonalToken, NewPersonalToken, PersonalTokenRejection, UnusableReason,
};
use yggdrasil_server::services::{ServiceError, audit, roles, users};

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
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

const DAY: i64 = 86_400;

fn new_token(label: Option<&str>, grants: Option<Vec<GrantEntry>>) -> NewPersonalToken {
    NewPersonalToken {
        label: label.map(str::to_string),
        expires_at: in_secs(30 * DAY),
        grants,
        me_access: true,
    }
}

/// Ruolo personalizzato che apre i token personali, e un utente che lo ha.
async fn token_user(fx: &Fx, username: &str) -> (String, Actor) {
    if fx
        .tenant
        .db
        .collection::<Document>("roles")
        .find_one(doc! { "_id": "tokens" })
        .await
        .unwrap()
        .is_none()
    {
        add_role(
            fx,
            "tokens",
            10,
            &[
                (Module::PersonalTokens, Level::Scrittura),
                (Module::Contacts, Level::Scrittura),
                (Module::Cdr, Level::Lettura),
            ],
        )
        .await;
    }
    let id = add_user(fx, username, &["tokens"]).await;
    let actor = actor(fx, &id).await;
    (id, actor)
}

/// Amministratore dei tenant: `Users: Scrittura` e tutto il resto.
async fn admin(fx: &Fx) -> (String, Actor) {
    let id = add_user(fx, "admin", &["tenant-admin", "privacy-admin"]).await;
    let actor = actor(fx, &id).await;
    (id, actor)
}

async fn create(
    fx: &Fx,
    actor: &Actor,
    label: Option<&str>,
    grants: Option<Vec<GrantEntry>>,
) -> CreatedPersonalToken {
    personal_tokens::create_token(&fx.state, &fx.tenant, actor, new_token(label, grants))
        .await
        .unwrap()
}

fn secret_of(value: &str) -> &str {
    value.rsplit('_').next().unwrap()
}

fn tokens(fx: &Fx) -> mongodb::Collection<PersonalTokenDoc> {
    fx.tenant.db.collection(PERSONAL_TOKENS_COLLECTION)
}

async fn token_doc(fx: &Fx, id: &str) -> Option<PersonalTokenDoc> {
    tokens(fx).find_one(doc! { "_id": id }).await.unwrap()
}

async fn set_token(fx: &Fx, id: &str, update: Document) {
    fx.tenant
        .db
        .collection::<Document>(PERSONAL_TOKENS_COLLECTION)
        .update_one(doc! { "_id": id }, update)
        .await
        .unwrap();
}

async fn set_user(fx: &Fx, id: &str, update: Document) {
    fx.tenant
        .db
        .collection::<Document>("users")
        .update_one(doc! { "_id": id }, update)
        .await
        .unwrap();
}

/// Token scritto direttamente nel DB, fuori dalle regole.
async fn insert_doc(
    fx: &Fx,
    n: u32,
    user_id: &str,
    created_at: DateTime,
    expires_at: DateTime,
    revoked_at: Option<DateTime>,
) -> String {
    let id = format!("{n:016x}");
    tokens(fx)
        .insert_one(PersonalTokenDoc {
            id: id.clone(),
            user_id: user_id.to_string(),
            label: None,
            secret_hash: hash_secret("x"),
            grants: None,
            me_access: true,
            created_at,
            expires_at,
            last_used_at: None,
            revoked_at,
            revoked_by: revoked_at.map(|_| "altro".to_string()),
        })
        .await
        .unwrap();
    id
}

async fn audit_entries(fx: &Fx, action: &str) -> Vec<audit::AuditEntry> {
    audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == action)
        .collect()
}

fn reason_of(detail: &personal_tokens::PersonalTokenDetail) -> Option<UnusableReason> {
    detail.unusable_reason
}

fn level_in(detail: &personal_tokens::PersonalTokenDetail, module: Module) -> Level {
    detail
        .permissions
        .iter()
        .find(|(m, _)| *m == module)
        .map(|(_, level)| *level)
        .unwrap()
}

// ---------------------------------------------------------------------------
// Creazione
// ---------------------------------------------------------------------------

#[tokio::test]
async fn create_returns_value_once() {
    let fx = fixture().await;
    let (user_id, mario) = token_user(&fx, "mario").await;
    let created = create(
        &fx,
        &mario,
        Some("CRM"),
        Some(vec![grant(Module::Contacts, Level::Lettura)]),
    )
    .await;
    let parts: Vec<&str> = created.value.split('_').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0], "yggp");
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
        format!("yggp_acme_{}", created.token.id)
    );
    assert_eq!(created.token.user.id, user_id);
    assert_eq!(created.token.user.username, "mario");
    assert_eq!(created.token.status, TokenStatus::Active);
    assert_eq!(created.token.label.as_deref(), Some("CRM"));
    assert!(created.token.me_access);

    // Nel DB c'è l'hash, mai il valore né il segreto.
    let secret = secret_of(&created.value);
    let stored = token_doc(&fx, &created.token.id).await.unwrap();
    assert_eq!(stored.secret_hash, hash_secret(secret));
    let raw = fx
        .tenant
        .db
        .collection::<Document>(PERSONAL_TOKENS_COLLECTION)
        .find_one(doc! { "_id": &created.token.id })
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{raw:?}").contains(secret));
    assert!(!format!("{raw:?}").contains(&created.value));
    assert_eq!(stored.user_id, user_id);

    // Il dettaglio non ha il valore.
    let detail = personal_tokens::get_own(&fx.state, &fx.tenant, &user_id, &created.token.id)
        .await
        .unwrap();
    assert_eq!(detail.token, created.token);
    assert!(!format!("{detail:?}").contains(secret));

    // Audit senza segreto.
    let entries = audit_entries(&fx, audit::PERSONAL_TOKEN_CREATE).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, user_id);
    assert!(
        entries[0]
            .subject
            .starts_with(&format!("mario: {} (CRM)", created.token.id))
    );
    assert!(entries[0].subject.contains("Contacts: Lettura"));
    assert!(!entries[0].subject.contains(secret));
}

#[tokio::test]
async fn create_all_permissions_is_stored_as_null() {
    let fx = fixture().await;
    let (_, mario) = token_user(&fx, "mario").await;
    let created = create(&fx, &mario, None, None).await;
    assert_eq!(created.token.grants, None);
    assert_eq!(created.token.label, None);
    let raw = fx
        .tenant
        .db
        .collection::<Document>(PERSONAL_TOKENS_COLLECTION)
        .find_one(doc! { "_id": &created.token.id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.get("grants"), Some(&mongodb::bson::Bson::Null));
    let entries = audit_entries(&fx, audit::PERSONAL_TOKEN_CREATE).await;
    assert!(entries[0].subject.contains("tutti"));
    assert!(!entries[0].subject.contains('('));
}

#[tokio::test]
async fn create_validates_body_after_permission() {
    let fx = fixture().await;
    let (_, mario) = token_user(&fx, "mario").await;
    let bad = |label: Option<&str>, expires_at: DateTime, grants| NewPersonalToken {
        label: label.map(str::to_string),
        expires_at,
        grants,
        me_access: true,
    };
    let field = |result: Result<CreatedPersonalToken, ServiceError>| match result {
        Err(ServiceError::Invalid { field, .. }) => field,
        other => panic!("atteso Invalid, trovato {other:?}"),
    };
    let long = "x".repeat(61);
    let results = [
        personal_tokens::create_token(
            &fx.state,
            &fx.tenant,
            &mario,
            bad(Some(&long), in_secs(DAY), None),
        )
        .await,
        personal_tokens::create_token(
            &fx.state,
            &fx.tenant,
            &mario,
            bad(Some("  "), in_secs(DAY), None),
        )
        .await,
        personal_tokens::create_token(&fx.state, &fx.tenant, &mario, bad(None, in_secs(-5), None))
            .await,
        personal_tokens::create_token(
            &fx.state,
            &fx.tenant,
            &mario,
            bad(None, in_secs(367 * DAY), None),
        )
        .await,
        personal_tokens::create_token(
            &fx.state,
            &fx.tenant,
            &mario,
            bad(
                None,
                in_secs(DAY),
                Some(vec![grant(Module::Cdr, Level::Scrittura)]),
            ),
        )
        .await,
    ];
    let fields: Vec<&str> = results.into_iter().map(field).collect();
    assert_eq!(
        fields,
        ["label", "label", "expires_at", "expires_at", "grants"]
    );
    // Il `trim` vale: l'etichetta si salva senza spazi.
    let created = create(&fx, &mario, Some("  CRM  "), None).await;
    assert_eq!(created.token.label.as_deref(), Some("CRM"));
}

#[tokio::test]
async fn create_requires_own_permission() {
    let fx = fixture().await;
    // Nessun ruolo: solo il breakglass.
    let id = add_user(&fx, "senza", &[]).await;
    let senza = actor(&fx, &id).await;
    // Permesso sotto `Scrittura`.
    add_role(
        &fx,
        "lettore",
        5,
        &[(Module::PersonalTokens, Level::Lettura)],
    )
    .await;
    let id = add_user(&fx, "lettore", &["lettore"]).await;
    let lettore = actor(&fx, &id).await;
    let platform = Actor::Platform {
        admin_id: "pa1".to_string(),
    };
    for who in [&senza, &lettore, &platform] {
        // Permesso prima del corpo: 403 anche con la scadenza sbagliata.
        let wrong = NewPersonalToken {
            label: None,
            expires_at: in_secs(-DAY),
            grants: None,
            me_access: true,
        };
        assert!(matches!(
            personal_tokens::create_token(&fx.state, &fx.tenant, who, wrong).await,
            Err(ServiceError::Forbidden)
        ));
        assert!(matches!(
            personal_tokens::create_token(&fx.state, &fx.tenant, who, new_token(None, None)).await,
            Err(ServiceError::Forbidden)
        ));
    }
    assert_eq!(
        tokens(&fx).count_documents(doc! {}).await.unwrap(),
        0,
        "nessun token scritto"
    );
}

/// La creazione rilegge l'utente nel blocco del tenant: con l'obbligo di
/// cambio password (scritto da una reimpostazione), disattivato o cancellato
/// è `Forbidden` e nessun token si scrive, anche se l'`Actor` è valido.
#[tokio::test]
async fn create_rereads_user_in_lock() {
    let fx = fixture().await;
    let (id, mario) = token_user(&fx, "mario").await;
    set_user(&fx, &id, doc! { "$set": { "must_change_password": true } }).await;
    assert!(matches!(
        personal_tokens::create_token(&fx.state, &fx.tenant, &mario, new_token(None, None)).await,
        Err(ServiceError::Forbidden)
    ));
    set_user(
        &fx,
        &id,
        doc! { "$set": { "must_change_password": false, "active": false } },
    )
    .await;
    assert!(matches!(
        personal_tokens::create_token(&fx.state, &fx.tenant, &mario, new_token(None, None)).await,
        Err(ServiceError::Forbidden)
    ));
    fx.tenant
        .db
        .collection::<Document>("users")
        .delete_one(doc! { "_id": &id })
        .await
        .unwrap();
    assert!(matches!(
        personal_tokens::create_token(&fx.state, &fx.tenant, &mario, new_token(None, None)).await,
        Err(ServiceError::Forbidden)
    ));
    assert_eq!(
        tokens(&fx).count_documents(doc! {}).await.unwrap(),
        0,
        "nessun token scritto"
    );
}

#[tokio::test]
async fn limits() {
    let fx = fixture().await;
    let (id, mario) = token_user(&fx, "mario").await;
    // Un revocato e uno scaduto non contano.
    insert_doc(
        &fx,
        1,
        &id,
        in_secs(-3 * DAY),
        in_secs(DAY),
        Some(in_secs(-DAY)),
    )
    .await;
    insert_doc(&fx, 2, &id, in_secs(-3 * DAY), in_secs(-DAY), None).await;
    let mut created = Vec::new();
    for _ in 0..10 {
        created.push(create(&fx, &mario, None, None).await);
    }
    match personal_tokens::create_token(&fx.state, &fx.tenant, &mario, new_token(None, None)).await
    {
        Err(ServiceError::TokenLimit {
            per_tenant: false,
            message,
        }) => {
            assert_eq!(
                message,
                "al massimo 10 token personali attivi: revocarne uno"
            );
        }
        other => panic!("atteso TokenLimit, trovato {other:?}"),
    }
    // Revocandone uno si può crearne un altro.
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &created[0].token.id)
        .await
        .unwrap();
    create(&fx, &mario, None, None).await;
    // Un altro utente non è toccato dal limite del primo.
    let (_, luigi) = token_user(&fx, "luigi").await;
    create(&fx, &luigi, None, None).await;
}

#[tokio::test]
async fn tenant_limit_is_500() {
    let fx = fixture().await;
    let (_, mario) = token_user(&fx, "mario").await;
    let docs: Vec<PersonalTokenDoc> = (0..500_u32)
        .map(|n| PersonalTokenDoc {
            id: format!("{:016x}", n + 1),
            user_id: format!("altro-{}", n % 100),
            label: None,
            secret_hash: hash_secret("x"),
            grants: None,
            me_access: true,
            created_at: in_secs(-DAY),
            expires_at: in_secs(DAY),
            last_used_at: None,
            revoked_at: None,
            revoked_by: None,
        })
        .collect();
    tokens(&fx).insert_many(docs).await.unwrap();
    assert!(matches!(
        personal_tokens::create_token(&fx.state, &fx.tenant, &mario, new_token(None, None)).await,
        Err(ServiceError::TokenLimit {
            per_tenant: true,
            ..
        })
    ));
    // Revocandone uno del tenant, torna possibile.
    set_token(
        &fx,
        &format!("{:016x}", 1),
        doc! { "$set": { "revoked_at": DateTime::now() } },
    )
    .await;
    create(&fx, &mario, None, None).await;
}

#[tokio::test]
async fn concurrent_creations_respect_limit() {
    let fx = fixture().await;
    let (id, mario) = token_user(&fx, "mario").await;
    let results = futures::future::join_all((0..12).map(|_| {
        personal_tokens::create_token(&fx.state, &fx.tenant, &mario, new_token(None, None))
    }))
    .await;
    let ok = results.iter().filter(|result| result.is_ok()).count();
    let limited = results
        .iter()
        .filter(|result| matches!(result, Err(ServiceError::TokenLimit { .. })))
        .count();
    assert_eq!((ok, limited), (10, 2), "{results:?}");
    assert_eq!(
        tokens(&fx)
            .count_documents(doc! { "user_id": &id })
            .await
            .unwrap(),
        10
    );
}

// ---------------------------------------------------------------------------
// Elenchi
// ---------------------------------------------------------------------------

#[tokio::test]
async fn lists_cursor_and_filters() {
    let fx = fixture().await;
    let (a, mario) = token_user(&fx, "mario").await;
    let (b, _) = token_user(&fx, "luigi").await;
    let t = |n: i64| in_secs(-100 * DAY + n * 60);
    // t4 e t5 con lo stesso `created_at`: decide `_id`.
    let t1 = insert_doc(&fx, 1, &a, t(1), in_secs(DAY), None).await;
    let t2 = insert_doc(&fx, 2, &a, t(2), in_secs(DAY), Some(in_secs(-DAY))).await;
    let t3 = insert_doc(&fx, 3, &a, t(3), in_secs(-DAY), None).await;
    let t4 = insert_doc(&fx, 4, &a, t(4), in_secs(DAY), None).await;
    let t5 = insert_doc(&fx, 5, &a, t(4), in_secs(DAY), None).await;
    let other = insert_doc(&fx, 6, &b, t(2), in_secs(DAY), None).await;
    let ids = |page: &yggdrasil_server::services::page::Page<
        personal_tokens::PersonalTokenView,
    >| { page.items.iter().map(|v| v.id.clone()).collect::<Vec<_>>() };
    let want = |xs: &[&String]| -> Vec<String> { xs.iter().map(|x| (*x).clone()).collect() };
    let own = |status: Option<&str>, request| {
        personal_tokens::list_own(
            &fx.state,
            &fx.tenant,
            &a,
            status.map(str::to_string),
            request,
        )
    };

    let all = own(None, page(50, None)).await.unwrap();
    assert_eq!(ids(&all), want(&[&t5, &t4, &t3, &t2, &t1]));
    assert_eq!(all.next_after, None);
    assert_eq!(all.items[0].user.username, "mario");
    assert_eq!(all.items[2].status, TokenStatus::Expired);
    assert_eq!(all.items[3].status, TokenStatus::Revoked);
    assert_eq!(all.items[3].revoked_by.as_deref(), Some("altro"));

    // Pagine da 2.
    let first = own(None, page(2, None)).await.unwrap();
    assert_eq!(ids(&first), want(&[&t5, &t4]));
    assert!(first.next_after.is_some());
    let second = own(None, page(2, first.next_after)).await.unwrap();
    assert_eq!(ids(&second), want(&[&t3, &t2]));
    let third = own(None, page(2, second.next_after)).await.unwrap();
    assert_eq!(ids(&third), want(&[&t1]));
    assert_eq!(third.next_after, None);

    // Pagine da 1: l'ordine a pari `created_at` regge fra le pagine.
    let mut walked = Vec::new();
    let mut after = None;
    loop {
        let one = own(None, page(1, after)).await.unwrap();
        walked.extend(ids(&one));
        after = one.next_after;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(walked, want(&[&t5, &t4, &t3, &t2, &t1]));

    // Filtri di stato.
    assert_eq!(
        ids(&own(Some("active"), page(50, None)).await.unwrap()),
        want(&[&t5, &t4, &t1])
    );
    assert_eq!(
        ids(&own(Some("expired"), page(50, None)).await.unwrap()),
        want(&[&t3])
    );
    assert_eq!(
        ids(&own(Some("revoked"), page(50, None)).await.unwrap()),
        want(&[&t2])
    );
    assert!(matches!(
        own(Some("boh"), page(50, None)).await,
        Err(ServiceError::Invalid {
            field: "status",
            ..
        })
    ));
    assert!(matches!(
        own(None, page(50, Some("rotto".to_string()))).await,
        Err(ServiceError::Invalid {
            field: "cursor",
            ..
        })
    ));

    // Elenco del tenant: tutti, per utente, utente sconosciuto vuoto.
    let tenant = |user: Option<&str>, status: Option<&str>| {
        personal_tokens::list_tenant(
            &fx.state,
            &fx.tenant,
            user.map(str::to_string),
            status.map(str::to_string),
            page(50, None),
        )
    };
    assert_eq!(
        ids(&tenant(None, None).await.unwrap()),
        want(&[&t5, &t4, &t3, &other, &t2, &t1])
    );
    let of_b = tenant(Some(&b), None).await.unwrap();
    assert_eq!(ids(&of_b), want(&[&other]));
    assert_eq!(of_b.items[0].user.username, "luigi");
    assert_eq!(of_b.items[0].user.display_name, "Nome luigi");
    assert_eq!(
        ids(&tenant(Some(&a), Some("revoked")).await.unwrap()),
        want(&[&t2])
    );
    assert!(
        tenant(Some("sconosciuto"), None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(matches!(
        tenant(None, Some("boh")).await,
        Err(ServiceError::Invalid {
            field: "status",
            ..
        })
    ));
    let _ = mario;
}

// ---------------------------------------------------------------------------
// Dettaglio
// ---------------------------------------------------------------------------

#[tokio::test]
async fn detail_usable_and_permissions() {
    let fx = fixture().await;
    let (id, mario) = token_user(&fx, "mario").await;
    let all = create(&fx, &mario, None, None).await;
    let subset = create(
        &fx,
        &mario,
        None,
        Some(vec![
            grant(Module::Contacts, Level::Scrittura),
            grant(Module::Cdr, Level::Lettura),
        ]),
    )
    .await;
    let get = |token_id: String| {
        let (fx, id) = (&fx, id.clone());
        async move {
            personal_tokens::get_own(&fx.state, &fx.tenant, &id, &token_id)
                .await
                .unwrap()
        }
    };

    let detail = get(all.token.id.clone()).await;
    assert!(detail.usable);
    assert_eq!(reason_of(&detail), None);
    assert_eq!(detail.permissions.len(), Module::ALL.len());
    assert_eq!(
        detail
            .permissions
            .iter()
            .map(|(m, _)| *m)
            .collect::<Vec<_>>(),
        Module::ALL
    );
    assert_eq!(level_in(&detail, Module::Contacts), Level::Scrittura);
    assert_eq!(level_in(&detail, Module::Cdr), Level::Lettura);
    assert_eq!(level_in(&detail, Module::Trunks), Level::Nessuno);
    assert_eq!(level_in(&detail, Module::PersonalTokens), Level::Nessuno);
    assert_eq!(level_in(&detail, Module::Users), Level::Nessuno);
    let detail = get(subset.token.id.clone()).await;
    assert_eq!(level_in(&detail, Module::Contacts), Level::Scrittura);
    assert_eq!(level_in(&detail, Module::Cdr), Level::Lettura);

    // Cambio di ruolo: permessi ridotti, il token resta usabile.
    fx.tenant
        .db
        .collection::<Document>("roles")
        .update_one(
            doc! { "_id": "tokens" },
            doc! { "$set": { "grants": [
                { "module": "PersonalTokens", "level": "Scrittura" },
                { "module": "Contacts", "level": "Lettura" },
            ] } },
        )
        .await
        .unwrap();
    let detail = get(all.token.id.clone()).await;
    assert!(detail.usable);
    assert_eq!(level_in(&detail, Module::Contacts), Level::Lettura);
    assert_eq!(level_in(&detail, Module::Cdr), Level::Nessuno);
    let detail = get(subset.token.id.clone()).await;
    assert_eq!(level_in(&detail, Module::Contacts), Level::Lettura);
    assert_eq!(level_in(&detail, Module::Cdr), Level::Nessuno);

    // `PersonalTokens` tolto: `not_allowed`.
    fx.tenant
        .db
        .collection::<Document>("roles")
        .update_one(
            doc! { "_id": "tokens" },
            doc! { "$set": { "grants": [ { "module": "Contacts", "level": "Lettura" } ] } },
        )
        .await
        .unwrap();
    let detail = get(all.token.id.clone()).await;
    assert!(!detail.usable);
    assert_eq!(reason_of(&detail), Some(UnusableReason::NotAllowed));
    fx.tenant
        .db
        .collection::<Document>("roles")
        .update_one(
            doc! { "_id": "tokens" },
            doc! { "$set": { "grants": [
                { "module": "PersonalTokens", "level": "Scrittura" },
            ] } },
        )
        .await
        .unwrap();
    assert!(get(all.token.id.clone()).await.usable);

    // Utente disattivato, poi con l'obbligo di cambio password.
    set_user(&fx, &id, doc! { "$set": { "active": false } }).await;
    let detail = get(all.token.id.clone()).await;
    assert!(!detail.usable);
    assert_eq!(reason_of(&detail), Some(UnusableReason::UserDisabled));
    set_user(
        &fx,
        &id,
        doc! { "$set": { "active": true, "must_change_password": true } },
    )
    .await;
    assert_eq!(
        reason_of(&get(all.token.id.clone()).await),
        Some(UnusableReason::PasswordChangeRequired)
    );
    set_user(&fx, &id, doc! { "$set": { "must_change_password": false } }).await;

    // Scaduto e revocato (revocato vince).
    set_token(
        &fx,
        &subset.token.id,
        doc! { "$set": { "expires_at": in_secs(-10) } },
    )
    .await;
    assert_eq!(
        reason_of(&get(subset.token.id.clone()).await),
        Some(UnusableReason::Expired)
    );
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &subset.token.id)
        .await
        .unwrap();
    let detail = get(subset.token.id.clone()).await;
    assert_eq!(reason_of(&detail), Some(UnusableReason::Revoked));
    assert_eq!(detail.token.status, TokenStatus::Revoked);

    // Token di altri, inesistente: `NotFound`; `get_any` lo vede.
    let (other_id, _) = token_user(&fx, "luigi").await;
    assert!(matches!(
        personal_tokens::get_own(&fx.state, &fx.tenant, &other_id, &all.token.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        personal_tokens::get_own(&fx.state, &fx.tenant, &id, "0000000000000000").await,
        Err(ServiceError::NotFound)
    ));
    let any = personal_tokens::get_any(&fx.state, &fx.tenant, &all.token.id)
        .await
        .unwrap();
    assert_eq!(any.token.user.id, id);
    assert!(any.usable);
    assert!(matches!(
        personal_tokens::get_any(&fx.state, &fx.tenant, "0000000000000000").await,
        Err(ServiceError::NotFound)
    ));

    // Token orfano (pulizia di `delete_user` non riuscita): il dettaglio
    // c'è, come nell'elenco, con il solo id come proprietario; non usabile
    // come per un utente disattivato, nessun permesso.
    let orphan = insert_doc(&fx, 99, "sparito", in_secs(-10), in_secs(DAY), None).await;
    let detail = personal_tokens::get_any(&fx.state, &fx.tenant, &orphan)
        .await
        .unwrap();
    assert_eq!(detail.token.user.id, "sparito");
    assert_eq!(detail.token.user.username, "sparito");
    assert!(!detail.usable);
    assert_eq!(reason_of(&detail), Some(UnusableReason::UserDisabled));
    assert!(
        detail
            .permissions
            .iter()
            .all(|(_, level)| *level == Level::Nessuno)
    );
    let detail = personal_tokens::get_own(&fx.state, &fx.tenant, "sparito", &orphan)
        .await
        .unwrap();
    assert_eq!(reason_of(&detail), Some(UnusableReason::UserDisabled));
}

// ---------------------------------------------------------------------------
// Revoca
// ---------------------------------------------------------------------------

#[tokio::test]
async fn revoke_rules() {
    let fx = fixture().await;
    let (mario_id, mario) = token_user(&fx, "mario").await;
    let (_, luigi) = token_user(&fx, "luigi").await;
    let (admin_id, admin) = admin(&fx).await;
    let first = create(&fx, &mario, Some("CRM"), None).await;

    // Token di altri e inesistente: 404.
    assert!(matches!(
        personal_tokens::revoke_own(&fx.state, &fx.tenant, &luigi, &first.token.id).await,
        Err(ServiceError::NotFound)
    ));
    assert!(matches!(
        personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, "0000000000000000").await,
        Err(ServiceError::NotFound)
    ));
    assert!(
        token_doc(&fx, &first.token.id)
            .await
            .unwrap()
            .revoked_at
            .is_none()
    );

    // Revoca del proprietario, due volte: una voce d'audit.
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &first.token.id)
        .await
        .unwrap();
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &first.token.id)
        .await
        .unwrap();
    let stored = token_doc(&fx, &first.token.id).await.unwrap();
    assert!(stored.revoked_at.is_some());
    assert_eq!(stored.revoked_by.as_deref(), Some(mario_id.as_str()));
    let entries = audit_entries(&fx, audit::PERSONAL_TOKEN_REVOKE).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, mario_id);
    assert_eq!(
        entries[0].subject,
        format!("mario: {} (CRM)", first.token.id)
    );

    // Scaduto: si revoca comunque.
    let expired = insert_doc(&fx, 9, &mario_id, in_secs(-9 * DAY), in_secs(-DAY), None).await;
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &expired)
        .await
        .unwrap();
    assert!(token_doc(&fx, &expired).await.unwrap().revoked_at.is_some());

    // Amministratore: `revoked_by` è lui.
    let second = create(&fx, &mario, None, None).await;
    personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &admin, &second.token.id)
        .await
        .unwrap();
    let stored = token_doc(&fx, &second.token.id).await.unwrap();
    assert_eq!(stored.revoked_by.as_deref(), Some(admin_id.as_str()));
    assert_eq!(
        audit_entries(&fx, audit::PERSONAL_TOKEN_REVOKE).await.len(),
        3,
        "una per il primo, una per lo scaduto, una dell'amministratore"
    );

    // Senza `Users: Scrittura` propria: `Forbidden`; inesistente: `NotFound`
    // prima del `Forbidden`.
    let third = create(&fx, &mario, None, None).await;
    assert!(matches!(
        personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &luigi, &third.token.id).await,
        Err(ServiceError::Forbidden)
    ));
    assert!(matches!(
        personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &luigi, "0000000000000000").await,
        Err(ServiceError::NotFound)
    ));
    // Proprietario più forte dell'amministratore: `Forbidden`.
    add_role(&fx, "gestore", 20, &[(Module::Users, Level::Scrittura)]).await;
    let weak_id = add_user(&fx, "debole", &["gestore"]).await;
    let weak = actor(&fx, &weak_id).await;
    assert!(matches!(
        personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &weak, &third.token.id).await,
        Err(ServiceError::Forbidden)
    ));
    assert!(
        token_doc(&fx, &third.token.id)
            .await
            .unwrap()
            .revoked_at
            .is_none()
    );
    // Un proprietario entro i livelli dell'amministratore debole.
    let small_id = add_user(&fx, "piccolo", &[]).await;
    let small_token = insert_doc(&fx, 10, &small_id, in_secs(-DAY), in_secs(DAY), None).await;

    // `admin_revoke_allowed` applica la stessa regola, per proprietario.
    let views = personal_tokens::list_tenant(&fx.state, &fx.tenant, None, None, page(50, None))
        .await
        .unwrap()
        .items;
    let allowed = personal_tokens::admin_revoke_allowed(&fx.tenant, &weak, &views).await;
    let expected: Vec<bool> = views.iter().map(|v| v.user.id == small_id).collect();
    assert_eq!(allowed, expected);
    assert!(allowed.iter().any(|a| *a));
    assert!(
        personal_tokens::admin_revoke_allowed(&fx.tenant, &admin, &views)
            .await
            .iter()
            .all(|a| *a)
    );
    assert!(
        personal_tokens::admin_revoke_allowed(&fx.tenant, &luigi, &views)
            .await
            .iter()
            .all(|a| !*a)
    );
    personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &weak, &small_token)
        .await
        .unwrap();
}

// ---------------------------------------------------------------------------
// Autenticazione
// ---------------------------------------------------------------------------

async fn auth(
    fx: &Fx,
    raw: &str,
) -> Result<personal_tokens::PersonalPrincipal, PersonalTokenRejection> {
    personal_tokens::authenticate(&fx.state, raw)
        .await
        .map(|(tenant, principal)| {
            assert_eq!(tenant.slug.as_str(), "acme");
            principal
        })
}

#[tokio::test]
async fn authenticate_every_branch() {
    let fx = fixture().await;
    let (id, mario) = token_user(&fx, "mario").await;
    let created = create(
        &fx,
        &mario,
        None,
        Some(vec![grant(Module::Contacts, Level::Lettura)]),
    )
    .await;
    let value = created.value.clone();
    let token_id = created.token.id.clone();

    // Valido.
    let principal = auth(&fx, &value).await.unwrap();
    assert_eq!(principal.user_id, id);
    assert_eq!(principal.username, "mario");
    assert_eq!(principal.token_id, token_id);
    assert_eq!(principal.prefix, created.token.prefix);
    assert_eq!(
        principal.grants,
        Some(vec![grant(Module::Contacts, Level::Lettura)])
    );
    assert!(principal.me_access);
    assert_eq!(principal.extension, None);
    assert_eq!(
        principal.own.get(&Module::Contacts),
        Some(&Level::Scrittura)
    );
    assert_eq!(principal.level(Module::Contacts), Level::Lettura);
    assert_eq!(principal.level(Module::Cdr), Level::Nessuno);
    assert_eq!(principal.level(Module::PersonalTokens), Level::Nessuno);

    // Forma, tipo, slug, id e segreto: sempre `Unknown`.
    let unknown = PersonalTokenRejection::Unknown;
    for raw in [
        "".to_string(),
        "Bearer".to_string(),
        "yggp_acme_x".to_string(),
        value.replacen("yggp_", "yggt_", 1),
        value.replacen("_acme_", "_altro_", 1),
        value.replacen(&token_id, "0000000000000000", 1),
        format!("{}_{}", created.token.prefix, "Z".repeat(43)),
        format!("{value}_extra"),
    ] {
        assert_eq!(auth(&fx, &raw).await.unwrap_err(), unknown, "{raw}");
    }

    // Tenant sospeso.
    let tenants = fx.state.mongo.control().collection::<Document>("tenants");
    tenants
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    assert_eq!(auth(&fx, &value).await.unwrap_err(), unknown);
    tenants
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "active" } },
        )
        .await
        .unwrap();
    auth(&fx, &value).await.unwrap();

    // Interno legato (`extensions.user_id`).
    fx.tenant
        .db
        .collection::<Document>("extensions")
        .insert_one(doc! { "_id": "201", "user_id": &id })
        .await
        .unwrap();
    assert_eq!(
        auth(&fx, &value).await.unwrap().extension.as_deref(),
        Some("201")
    );
    fx.tenant
        .db
        .collection::<Document>("extensions")
        .delete_one(doc! { "_id": "201" })
        .await
        .unwrap();
    assert_eq!(auth(&fx, &value).await.unwrap().extension, None);

    // Utente disattivato; l'obbligo di cambio password viene dopo.
    set_user(
        &fx,
        &id,
        doc! { "$set": { "active": false, "must_change_password": true } },
    )
    .await;
    assert_eq!(
        auth(&fx, &value).await.unwrap_err(),
        PersonalTokenRejection::UserDisabled {
            token_id: token_id.clone()
        }
    );
    // Segreto sbagliato: mai il codice del token.
    assert_eq!(
        auth(&fx, &format!("{}_{}", created.token.prefix, "Z".repeat(43)))
            .await
            .unwrap_err(),
        unknown
    );
    set_user(&fx, &id, doc! { "$set": { "active": true } }).await;
    assert_eq!(
        auth(&fx, &value).await.unwrap_err(),
        PersonalTokenRejection::PasswordChangeRequired {
            token_id: token_id.clone()
        }
    );
    set_user(&fx, &id, doc! { "$set": { "must_change_password": false } }).await;
    auth(&fx, &value).await.unwrap();

    // `PersonalTokens` perso.
    let roles_coll = fx.tenant.db.collection::<Document>("roles");
    roles_coll
        .update_one(
            doc! { "_id": "tokens" },
            doc! { "$set": { "grants": [ { "module": "Contacts", "level": "Scrittura" } ] } },
        )
        .await
        .unwrap();
    assert_eq!(
        auth(&fx, &value).await.unwrap_err(),
        PersonalTokenRejection::NotAllowed {
            token_id: token_id.clone()
        }
    );
    roles_coll
        .update_one(
            doc! { "_id": "tokens" },
            doc! { "$set": { "grants": [
                { "module": "PersonalTokens", "level": "Lettura" },
            ] } },
        )
        .await
        .unwrap();
    // `Lettura` non basta.
    assert_eq!(
        auth(&fx, &value).await.unwrap_err(),
        PersonalTokenRejection::NotAllowed {
            token_id: token_id.clone()
        }
    );
    roles_coll
        .update_one(
            doc! { "_id": "tokens" },
            doc! { "$set": { "grants": [
                { "module": "PersonalTokens", "level": "Scrittura" },
                { "module": "Contacts", "level": "Scrittura" },
            ] } },
        )
        .await
        .unwrap();
    auth(&fx, &value).await.unwrap();

    // Scaduto, poi revocato (revocato vince su scaduto).
    set_token(
        &fx,
        &token_id,
        doc! { "$set": { "expires_at": in_secs(-5) } },
    )
    .await;
    assert_eq!(
        auth(&fx, &value).await.unwrap_err(),
        PersonalTokenRejection::Expired {
            token_id: token_id.clone()
        }
    );
    assert_eq!(
        auth(&fx, &format!("{}_{}", created.token.prefix, "Z".repeat(43)))
            .await
            .unwrap_err(),
        unknown
    );
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &token_id)
        .await
        .unwrap();
    assert_eq!(
        auth(&fx, &value).await.unwrap_err(),
        PersonalTokenRejection::Revoked {
            token_id: token_id.clone()
        }
    );
    assert_eq!(
        auth(&fx, &format!("{}_{}", created.token.prefix, "Z".repeat(43)))
            .await
            .unwrap_err(),
        unknown
    );

    // Utente cancellato: `Unknown`.
    let fresh = create(&fx, &mario, None, None).await;
    auth(&fx, &fresh.value).await.unwrap();
    fx.tenant
        .db
        .collection::<Document>("users")
        .delete_one(doc! { "_id": &id })
        .await
        .unwrap();
    assert_eq!(auth(&fx, &fresh.value).await.unwrap_err(), unknown);
}

// ---------------------------------------------------------------------------
// Ciclo di vita con l'utente
// ---------------------------------------------------------------------------

#[tokio::test]
async fn lifecycle_follows_user() {
    let fx = fixture().await;
    let (_, admin) = admin(&fx).await;
    let admin_id = admin.audit_name();
    // Il ruolo `tokens` e un secondo ruolo che si toglie dopo.
    add_role(
        &fx,
        "tokens",
        10,
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Contacts, Level::Scrittura),
        ],
    )
    .await;
    add_role(&fx, "extra", 5, &[(Module::Cdr, Level::Lettura)]).await;
    let hash = yggdrasil_auth::hash_password("vecchia-password").unwrap();
    let id = add_user_with(&fx, "mario", &["tokens"], true, &hash).await;
    yggdrasil_acl::assign_roles(
        &fx.state.mongo,
        &fx.tenant.slug,
        &id,
        vec!["tokens".to_string(), "extra".to_string()],
    )
    .await
    .unwrap();
    let mario = actor(&fx, &id).await;
    let one = create(&fx, &mario, None, None).await;
    let two = create(&fx, &mario, None, None).await;
    let three = create(&fx, &mario, None, None).await;
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &three.token.id)
        .await
        .unwrap();
    assert_eq!(
        auth(&fx, &one.value).await.unwrap().level(Module::Cdr),
        Level::Lettura
    );

    // Disattivato e riattivato: sospesi, poi di nuovo validi.
    let patch = |active| users::UserPatch {
        active: Some(active),
        ..Default::default()
    };
    users::update_user(&fx.state, &fx.tenant, &admin, &id, patch(false))
        .await
        .unwrap();
    assert_eq!(
        auth(&fx, &one.value).await.unwrap_err(),
        PersonalTokenRejection::UserDisabled {
            token_id: one.token.id.clone()
        }
    );
    users::update_user(&fx.state, &fx.tenant, &admin, &id, patch(true))
        .await
        .unwrap();
    auth(&fx, &one.value).await.unwrap();

    // Ruolo tolto: `own` ridotto dalla richiesta successiva.
    users::set_user_roles(
        &fx.state,
        &fx.tenant,
        &admin,
        &id,
        vec!["tokens".to_string()],
    )
    .await
    .unwrap();
    let principal = auth(&fx, &one.value).await.unwrap();
    assert_eq!(principal.level(Module::Cdr), Level::Nessuno);
    assert!(!principal.own.contains_key(&Module::Cdr));

    // Cambio della propria password: nessun token toccato.
    users::change_own_password(
        &fx.state,
        &fx.tenant,
        &id,
        "vecchia-password",
        "nuova-password-lunga",
        "nessuna-sessione",
    )
    .await
    .unwrap();
    auth(&fx, &one.value).await.unwrap();
    assert!(
        audit_entries(&fx, audit::PERSONAL_TOKEN_REVOKE_ALL)
            .await
            .is_empty()
    );

    // Password reimpostata dall'amministratore: tutti revocati.
    users::reset_password(&fx.state, &fx.tenant, &admin, &id, None)
        .await
        .unwrap();
    for created in [&one, &two] {
        let stored = token_doc(&fx, &created.token.id).await.unwrap();
        assert!(stored.revoked_at.is_some());
        assert_eq!(stored.revoked_by.as_deref(), Some(admin_id.as_str()));
        assert_eq!(
            auth(&fx, &created.value).await.unwrap_err(),
            PersonalTokenRejection::Revoked {
                token_id: created.token.id.clone()
            }
        );
    }
    // Quello già revocato dall'utente non cambia autore.
    let stored = token_doc(&fx, &three.token.id).await.unwrap();
    assert_eq!(stored.revoked_by.as_deref(), Some(id.as_str()));
    let entries = audit_entries(&fx, audit::PERSONAL_TOKEN_REVOKE_ALL).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, admin_id);
    assert_eq!(entries[0].subject, "mario: 2 token");

    // Una seconda reimpostazione non ha niente da revocare: nessuna voce.
    users::reset_password(&fx.state, &fx.tenant, &admin, &id, None)
        .await
        .unwrap();
    assert_eq!(
        audit_entries(&fx, audit::PERSONAL_TOKEN_REVOKE_ALL)
            .await
            .len(),
        1
    );

    // Utente cancellato: i token vanno con lui.
    assert_eq!(
        tokens(&fx)
            .count_documents(doc! { "user_id": &id })
            .await
            .unwrap(),
        3
    );
    users::delete_user(&fx.state, &fx.tenant, &admin, &id)
        .await
        .unwrap();
    assert_eq!(
        tokens(&fx)
            .count_documents(doc! { "user_id": &id })
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        auth(&fx, &one.value).await.unwrap_err(),
        PersonalTokenRejection::Unknown
    );
}

fn drain(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<String> {
    let mut seen = Vec::new();
    while let Ok(slug) = rx.try_recv() {
        seen.push(slug);
    }
    seen
}

#[tokio::test]
async fn credentials_changed_notices() {
    let fx = fixture().await;
    let (_, admin) = admin(&fx).await;
    let (id, mario) = token_user(&fx, "mario").await;
    let mut rx = fx.state.services.events().credential_notices();
    let expect_notice = |what: &str, rx: &mut tokio::sync::broadcast::Receiver<String>| {
        let seen = drain(rx);
        assert!(!seen.is_empty(), "nessun avviso dopo {what}");
        assert!(seen.iter().all(|slug| slug == "acme"), "{what}: {seen:?}");
    };

    // Creare non avvisa; revocare sì; rivocare lo stesso no.
    let one = create(&fx, &mario, None, None).await;
    assert!(drain(&mut rx).is_empty());
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &one.token.id)
        .await
        .unwrap();
    expect_notice("revoke_own", &mut rx);
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &one.token.id)
        .await
        .unwrap();
    assert!(drain(&mut rx).is_empty());

    let two = create(&fx, &mario, None, None).await;
    personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &admin, &two.token.id)
        .await
        .unwrap();
    expect_notice("revoke_as_admin", &mut rx);

    // `revoke_all` con la reimpostazione della password.
    create(&fx, &mario, None, None).await;
    users::reset_password(&fx.state, &fx.tenant, &admin, &id, None)
        .await
        .unwrap();
    expect_notice("reset_password", &mut rx);

    // Disattivazione, ruoli, cancellazione.
    users::update_user(
        &fx.state,
        &fx.tenant,
        &admin,
        &id,
        users::UserPatch {
            active: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    expect_notice("disattivazione", &mut rx);
    users::set_user_roles(&fx.state, &fx.tenant, &admin, &id, vec![])
        .await
        .unwrap();
    expect_notice("set_user_roles", &mut rx);
    users::delete_user(&fx.state, &fx.tenant, &admin, &id)
        .await
        .unwrap();
    expect_notice("delete_user", &mut rx);

    // Ruoli: modifica e cancellazione.
    roles::create_role(
        &fx.state,
        &fx.tenant,
        &admin,
        roles::NewRole {
            slug: "prova".to_string(),
            name: "Prova".to_string(),
            description: None,
            priority: Some(5),
            grants: vec![grant(Module::Cdr, Level::Lettura)],
        },
    )
    .await
    .unwrap();
    drain(&mut rx);
    roles::update_role(
        &fx.state,
        &fx.tenant,
        &admin,
        "prova",
        roles::RolePatch {
            grants: Some(vec![grant(Module::Cdr, Level::Elenco)]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    expect_notice("update_role", &mut rx);
    roles::delete_role(&fx.state, &fx.tenant, &admin, "prova")
        .await
        .unwrap();
    expect_notice("delete_role", &mut rx);
}

// ---------------------------------------------------------------------------
// Ultimo uso e segreti
// ---------------------------------------------------------------------------

#[tokio::test]
async fn last_used_throttled() {
    let fx = fixture().await;
    let (_, mario) = token_user(&fx, "mario").await;
    let one = create(&fx, &mario, None, None).await;
    let two = create(&fx, &mario, None, None).await;
    assert!(
        token_doc(&fx, &one.token.id)
            .await
            .unwrap()
            .last_used_at
            .is_none()
    );

    personal_tokens::touch_last_used(&fx.state, &fx.tenant, &one.token.id).await;
    assert!(
        token_doc(&fx, &one.token.id)
            .await
            .unwrap()
            .last_used_at
            .is_some()
    );
    // Seconda entro il minuto: non scrive.
    set_token(
        &fx,
        &one.token.id,
        doc! { "$unset": { "last_used_at": "" } },
    )
    .await;
    personal_tokens::touch_last_used(&fx.state, &fx.tenant, &one.token.id).await;
    assert!(
        token_doc(&fx, &one.token.id)
            .await
            .unwrap()
            .last_used_at
            .is_none()
    );
    // Un altro token ha il suo registro.
    personal_tokens::touch_last_used(&fx.state, &fx.tenant, &two.token.id).await;
    assert!(
        token_doc(&fx, &two.token.id)
            .await
            .unwrap()
            .last_used_at
            .is_some()
    );
    // Il registro usa la chiave `personal:<id>`: la chiave nuda è libera.
    let bare_due = fx
        .state
        .security
        .api_limits
        .lock()
        .unwrap()
        .should_touch(&one.token.id, std::time::Instant::now());
    assert!(bare_due);
}

#[tokio::test]
async fn audit_never_carries_secret() {
    let fx = fixture().await;
    let (_, admin) = admin(&fx).await;
    let (id, mario) = token_user(&fx, "mario").await;
    let one = create(&fx, &mario, Some("script"), None).await;
    let two = create(
        &fx,
        &mario,
        None,
        Some(vec![grant(Module::Contacts, Level::Elenco)]),
    )
    .await;
    auth(&fx, &one.value).await.unwrap();
    let _ = auth(&fx, &format!("{}_{}", one.token.prefix, "Z".repeat(43))).await;
    personal_tokens::touch_last_used(&fx.state, &fx.tenant, &one.token.id).await;
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &mario, &one.token.id)
        .await
        .unwrap();
    users::reset_password(&fx.state, &fx.tenant, &admin, &id, None)
        .await
        .unwrap();

    let mut needles = Vec::new();
    for created in [&one, &two] {
        needles.push(secret_of(&created.value).to_string());
        needles.push(created.value.clone());
        needles.push(token_doc(&fx, &created.token.id).await.unwrap().secret_hash);
    }
    let entries = audit::list(&fx.tenant.db).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == audit::PERSONAL_TOKEN_REVOKE_ALL)
    );
    for entry in entries {
        let text = format!("{} {} {}", entry.user, entry.action, entry.subject);
        for needle in &needles {
            assert!(!text.contains(needle.as_str()), "{text}");
        }
    }
    // Neanche il `Debug` dei tipi del servizio.
    for text in [
        format!("{one:?}"),
        format!("{:?}", auth(&fx, &one.value).await),
    ] {
        for needle in &needles {
            assert!(!text.contains(needle.as_str()), "{text}");
        }
    }
}
