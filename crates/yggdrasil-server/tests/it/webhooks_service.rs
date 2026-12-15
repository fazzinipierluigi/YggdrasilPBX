//! Servizio dei webhook: regole di scrittura, limiti, rotazione,
//! registro, cascata, reti della piattaforma, cache e log senza segreti.

use crate::config_v1::capture_logs;
use crate::users_service::{Fx, actor, add_user, fixture};

use mongodb::bson::{DateTime, Document, doc};
use std::time::{Duration, SystemTime};
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_auth::app_token::{APPLICATIONS_COLLECTION, ApplicationDoc};
use yggdrasil_auth::webhook::{
    DeliveryDoc, DeliveryKind, DeliveryStatus, EnvelopeView, WEBHOOK_DELIVERIES_COLLECTION,
    WEBHOOKS_COLLECTION, WebhookDoc,
};
use yggdrasil_server::platform_auth::PlatformAdminId;
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::applications::{self, ApplicationPatch};
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::security::PlatformCtx;
use yggdrasil_server::services::webhooks::{
    self, NewWebhook, WebhookNetworkRow, WebhookPatch, WebhookStatus,
};
use yggdrasil_server::services::{ServiceError, audit, platform_audit};

const URL: &str = "https://crm.example.com/hooks/pbx?k=f4kquery";

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| name.to_string()).collect()
}

fn new_webhook(url: &str, events: &[&str]) -> NewWebhook {
    NewWebhook {
        url: url.to_string(),
        description: None,
        events: names(events),
        enabled: None,
    }
}

fn page(limit: u32, after: Option<String>) -> PageRequest {
    PageRequest { limit, after }
}

fn at(offset_ms: i64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + offset_ms)
}

/// Amministratore del tenant (`tenant-admin`).
async fn admin(fx: &Fx) -> Actor {
    let id = add_user(fx, "admin", &["tenant-admin"]).await;
    actor(fx, &id).await
}

/// Applicazione scritta direttamente nel DB, fuori dalle regole.
async fn insert_app(fx: &Fx, name: &str, grants: &[(Module, Level)]) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    fx.tenant
        .db
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .insert_one(ApplicationDoc {
            id: id.clone(),
            name: name.to_string(),
            description: None,
            grants: grants.iter().map(|(m, l)| grant(*m, *l)).collect(),
            active: true,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
            created_by: "altro".to_string(),
        })
        .await
        .unwrap();
    id
}

/// Applicazione che riceve le chiamate, entro i livelli dell'amministratore.
async fn calls_app(fx: &Fx, name: &str) -> String {
    insert_app(fx, name, &[(Module::ActiveCalls, Level::Elenco)]).await
}

async fn create(fx: &Fx, admin: &Actor, app_id: &str, url: &str) -> webhooks::CreatedWebhook {
    webhooks::create_webhook(
        &fx.state,
        &fx.tenant,
        admin,
        app_id,
        new_webhook(url, &["call.*"]),
    )
    .await
    .unwrap()
}

async fn webhook_doc(fx: &Fx, id: &str) -> Option<WebhookDoc> {
    fx.tenant
        .db
        .collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
}

async fn delivery_doc(fx: &Fx, id: &str) -> Option<DeliveryDoc> {
    fx.tenant
        .db
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
}

async fn set_webhook_fields(fx: &Fx, id: &str, set: Document) {
    fx.tenant
        .db
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
        .unwrap();
}

/// Consegna scritta a mano.
#[allow(clippy::too_many_arguments)]
async fn insert_delivery(
    fx: &Fx,
    webhook_id: &str,
    app_id: &str,
    event_type: &str,
    status: DeliveryStatus,
    view: EnvelopeView,
    created_at: DateTime,
) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let ping = event_type == "webhook.ping";
    fx.tenant
        .db
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .insert_one(DeliveryDoc {
            id: id.clone(),
            webhook_id: webhook_id.to_string(),
            app_id: app_id.to_string(),
            kind: if ping {
                DeliveryKind::Ping
            } else {
                DeliveryKind::Event
            },
            event_id: (!ping).then(|| "boot-1".to_string()),
            event_type: event_type.to_string(),
            view,
            body: format!(
                r#"{{"id":"boot-1","type":"{event_type}","data":{{"from":"+393331234567"}}}}"#
            ),
            status,
            error: None,
            attempts: Vec::new(),
            schedule_step: 0,
            next_attempt_at: (status == DeliveryStatus::Pending).then(|| at(0)),
            created_at,
            completed_at: None,
        })
        .await
        .unwrap();
    id
}

async fn audit_entries(fx: &Fx, action: &str) -> Vec<String> {
    audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == action)
        .map(|entry| entry.subject)
        .collect()
}

fn ctx() -> PlatformCtx {
    PlatformCtx {
        admin: PlatformAdminId("pa1".to_string()),
        ip: Some("192.0.2.10".parse().unwrap()),
    }
}

fn net(network: &str, tenants: Option<&[&str]>) -> WebhookNetworkRow {
    WebhookNetworkRow {
        network: network.to_string(),
        tenants: tenants.map(names),
    }
}

// ---------------------------------------------------------------------------
// Creazione, limiti, regola di scrittura
// ---------------------------------------------------------------------------

#[tokio::test]
async fn create_returns_secret_once() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let created = create(&fx, &admin, &app, URL).await;

    assert!(created.secret.starts_with("whsec_"));
    assert_eq!(created.secret.len(), "whsec_".len() + 44);
    let view = &created.webhook;
    assert_eq!(view.status, WebhookStatus::Active);
    assert_eq!(view.application_id, app);
    assert_eq!(view.url, URL);
    assert_eq!(view.events, ["call.*"]);
    assert_eq!(view.effective_events.len(), 7);
    assert_eq!(view.pending, 0);
    assert_eq!(view.consecutive_failures, 0);
    assert!(view.previous_secret_expires_at.is_none());
    // Il segreto sta nel documento e solo lì: né il `Debug` né le viste lo
    // portano.
    let stored = webhook_doc(&fx, &view.id).await.unwrap();
    assert_eq!(stored.secret, created.secret);
    for text in [format!("{created:?}"), format!("{view:?}")] {
        assert!(!text.contains(&created.secret), "{text}");
        assert!(!text.contains("f4kquery"), "{text}");
    }
    let read = webhooks::get_webhook(&fx.state, &fx.tenant, &app, &view.id)
        .await
        .unwrap();
    assert_eq!(&read, view);
    let listed = webhooks::list_webhooks(&fx.state, &fx.tenant, &app)
        .await
        .unwrap();
    assert_eq!(listed, vec![read]);
    // Audit: origine, mai percorso né query.
    assert_eq!(
        audit_entries(&fx, audit::WEBHOOK_CREATE).await,
        [format!("Gestionale: {} (https://crm.example.com)", view.id)]
    );
    // Spento alla creazione.
    let off = webhooks::create_webhook(
        &fx.state,
        &fx.tenant,
        &admin,
        &app,
        NewWebhook {
            enabled: Some(false),
            description: Some("  prova  ".to_string()),
            ..new_webhook("https://b.example.com/", &["*"])
        },
    )
    .await
    .unwrap();
    assert_eq!(off.webhook.status, WebhookStatus::Disabled);
    assert_eq!(off.webhook.description.as_deref(), Some("prova"));
    // Errori di validazione: nessuna scrittura.
    for (bad, field) in [
        (new_webhook("http://crm.example.com/", &["*"]), "url"),
        (new_webhook("https://127.0.0.1/", &["*"]), "url"),
        (
            new_webhook("https://b.example.com/", &["presence.changed"]),
            "events",
        ),
        (new_webhook("https://b.example.com/", &[]), "events"),
        (
            NewWebhook {
                description: Some("x".repeat(201)),
                ..new_webhook("https://b.example.com/", &["*"])
            },
            "description",
        ),
    ] {
        let result = webhooks::create_webhook(&fx.state, &fx.tenant, &admin, &app, bad).await;
        assert!(
            matches!(&result, Err(ServiceError::Invalid { field: f, .. }) if *f == field),
            "{field}: {result:?}"
        );
    }
    assert_eq!(
        webhooks::list_webhooks(&fx.state, &fx.tenant, &app)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn limits() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Uno").await;
    for n in 0..5 {
        create(&fx, &admin, &app, &format!("https://h{n}.example.com/")).await;
    }
    let sixth = webhooks::create_webhook(
        &fx.state,
        &fx.tenant,
        &admin,
        &app,
        new_webhook("https://h6.example.com/", &["call.*"]),
    )
    .await;
    assert!(
        matches!(sixth, Err(ServiceError::LimitReached { .. })),
        "{sixth:?}"
    );

    // Cinquanta nel tenant (45 più i 5 di prima): il cinquantunesimo no.
    for n in 0..9 {
        let other = calls_app(&fx, &format!("Altra {n}")).await;
        for k in 0..5 {
            // Se il tenant ne ha già 50 l'ultimo inserimento è rifiutato.
            let result = webhooks::create_webhook(
                &fx.state,
                &fx.tenant,
                &admin,
                &other,
                new_webhook(&format!("https://t{n}-{k}.example.com/"), &["call.*"]),
            )
            .await;
            assert!(result.is_ok(), "{n}/{k}: {result:?}");
        }
    }
    let last = calls_app(&fx, "Ultima").await;
    let fifty_first = webhooks::create_webhook(
        &fx.state,
        &fx.tenant,
        &admin,
        &last,
        new_webhook("https://ultimo.example.com/", &["call.*"]),
    )
    .await;
    assert!(
        matches!(&fifty_first, Err(ServiceError::LimitReached { message }) if message.contains("tenant")),
        "{fifty_first:?}"
    );
}

#[tokio::test]
async fn writer_rule() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let created = create(&fx, &admin, &app, URL).await;
    let id = created.webhook.id.clone();

    // Senza `Applications: Scrittura` propria: tutte le scritture `Forbidden`.
    let reader_id = add_user(&fx, "privacy", &["privacy-admin"]).await;
    let reader = actor(&fx, &reader_id).await;
    let (s, t) = (&fx.state, &fx.tenant);
    assert_eq!(
        webhooks::create_webhook(s, t, &reader, &app, new_webhook(URL, &["call.*"]))
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        webhooks::update_webhook(s, t, &reader, &app, &id, WebhookPatch::default())
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        webhooks::rotate_secret(s, t, &reader, &app, &id, true)
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        webhooks::delete_webhook(s, t, &reader, &app, &id).await,
        Err(ServiceError::Forbidden)
    );
    // La piattaforma non gestisce i webhook del tenant.
    let platform = Actor::Platform {
        admin_id: "pa1".to_string(),
    };
    assert_eq!(
        webhooks::delete_webhook(s, t, &platform, &app, &id).await,
        Err(ServiceError::Forbidden)
    );
    // Il webhook c'è ancora.
    assert!(webhook_doc(&fx, &id).await.is_some());

    // Applicazione più forte di chi scrive (`CallRecordings: Scrittura`).
    let strong = insert_app(
        &fx,
        "Registratore",
        &[(Module::CallRecordings, Level::Scrittura)],
    )
    .await;
    assert_eq!(
        webhooks::create_webhook(s, t, &admin, &strong, new_webhook(URL, &["*"]))
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    // Un webhook già presente su di essa non si tocca.
    let on_strong = WebhookDoc {
        id: uuid::Uuid::new_v4().to_string(),
        app_id: strong.clone(),
        ..webhook_doc(&fx, &id).await.unwrap()
    };
    t.db.collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
        .insert_one(&on_strong)
        .await
        .unwrap();
    let sid = on_strong.id.clone();
    assert_eq!(
        webhooks::update_webhook(s, t, &admin, &strong, &sid, WebhookPatch::default())
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        webhooks::rotate_secret(s, t, &admin, &strong, &sid, false)
            .await
            .map(|_| ()),
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        webhooks::delete_webhook(s, t, &admin, &strong, &sid).await,
        Err(ServiceError::Forbidden)
    );
    assert!(webhook_doc(&fx, &sid).await.is_some());

    // Un webhook di un'altra applicazione, o che non c'è: `NotFound`.
    let other = calls_app(&fx, "Altra").await;
    assert_eq!(
        webhooks::get_webhook(s, t, &other, &id).await.map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::update_webhook(s, t, &admin, &other, &id, WebhookPatch::default())
            .await
            .map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::rotate_secret(s, t, &admin, &other, &id, true)
            .await
            .map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::delete_webhook(s, t, &admin, &other, &id).await,
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::list_deliveries(s, t, &other, &id, None, None, page(10, None))
            .await
            .map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::get_webhook(s, t, &app, "nope").await.map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::list_webhooks(s, t, "nope").await.map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert!(webhook_doc(&fx, &id).await.is_some());
}

// ---------------------------------------------------------------------------
// Modifica e rotazione
// ---------------------------------------------------------------------------

#[tokio::test]
async fn patch_semantics() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let (s, t) = (&fx.state, &fx.tenant);
    let created = webhooks::create_webhook(
        s,
        t,
        &admin,
        &app,
        NewWebhook {
            description: Some("uno".to_string()),
            ..new_webhook("https://a.example.com/x?k=f4kquery", &["call.*"])
        },
    )
    .await
    .unwrap();
    let id = created.webhook.id.clone();
    let patch = |patch: WebhookPatch| {
        let (admin, app, id) = (&admin, &app, &id);
        async move { webhooks::update_webhook(s, t, admin, app, id, patch).await }
    };

    // `description: Some(None)` la toglie, anche dal documento.
    let view = patch(WebhookPatch {
        description: Some(None),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(view.description, None);
    assert!(!webhook_doc(&fx, &id).await.unwrap().description.is_some());
    assert_eq!(audit_entries(&fx, audit::WEBHOOK_UPDATE).await.len(), 1);

    // `events` sostituito intero.
    let view = patch(WebhookPatch {
        events: Some(names(&["call.started", "call.ended"])),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(view.events, ["call.started", "call.ended"]);
    assert_eq!(view.effective_events, ["call.started", "call.ended"]);
    // Un tipo non permesso o sconosciuto: 422, nulla cambia.
    for bad in ["presence.changed", "call.nope"] {
        let result = patch(WebhookPatch {
            events: Some(names(&[bad])),
            ..Default::default()
        })
        .await;
        assert!(
            matches!(
                result,
                Err(ServiceError::Invalid {
                    field: "events",
                    ..
                })
            ),
            "{bad}"
        );
    }
    assert_eq!(
        webhook_doc(&fx, &id).await.unwrap().events,
        ["call.started", "call.ended"]
    );

    // Cambio d'URL: audit con i nomi dei campi e `origine prima → dopo`.
    patch(WebhookPatch {
        url: Some("https://b.example.com:8443/y?k=f4kquery2".to_string()),
        events: Some(names(&["call.*"])),
        ..Default::default()
    })
    .await
    .unwrap();
    let updates = audit_entries(&fx, audit::WEBHOOK_UPDATE).await;
    assert_eq!(updates.len(), 3);
    assert_eq!(
        updates[2],
        format!(
            "Gestionale: {id} (https://b.example.com:8443); url, events; https://a.example.com → https://b.example.com:8443"
        )
    );
    // Un valore uguale a quello di prima non scrive audit.
    patch(WebhookPatch {
        events: Some(names(&["call.*"])),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(audit_entries(&fx, audit::WEBHOOK_UPDATE).await.len(), 3);
    assert!(audit_entries(&fx, audit::WEBHOOK_ENABLE).await.is_empty());

    // Spento: le `pending` diventano `cancelled` `webhook_disabled`.
    let pending_a = insert_delivery(
        &fx,
        &id,
        &app,
        "call.started",
        DeliveryStatus::Pending,
        EnvelopeView::Masked,
        at(-3000),
    )
    .await;
    let pending_b = insert_delivery(
        &fx,
        &id,
        &app,
        "call.ended",
        DeliveryStatus::Pending,
        EnvelopeView::Masked,
        at(-2000),
    )
    .await;
    let done = insert_delivery(
        &fx,
        &id,
        &app,
        "call.ended",
        DeliveryStatus::Delivered,
        EnvelopeView::Masked,
        at(-1000),
    )
    .await;
    let view = patch(WebhookPatch {
        enabled: Some(false),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(view.status, WebhookStatus::Disabled);
    assert!(!view.enabled);
    assert_eq!(view.pending, 0);
    for pending in [&pending_a, &pending_b] {
        let delivery = delivery_doc(&fx, pending).await.unwrap();
        assert_eq!(delivery.status, DeliveryStatus::Cancelled);
        assert_eq!(delivery.error.as_deref(), Some("webhook_disabled"));
        assert!(delivery.completed_at.is_some());
        assert!(delivery.next_attempt_at.is_none());
    }
    assert_eq!(
        delivery_doc(&fx, &done).await.unwrap().status,
        DeliveryStatus::Delivered
    );
    assert_eq!(audit_entries(&fx, audit::WEBHOOK_DISABLE).await.len(), 1);
    // Spegnerlo di nuovo non scrive altro.
    patch(WebhookPatch {
        enabled: Some(false),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(audit_entries(&fx, audit::WEBHOOK_DISABLE).await.len(), 1);

    // Sospeso: salvare un altro campo non lo riattiva (P13)…
    set_webhook_fields(
        &fx,
        &id,
        doc! { "enabled": true, "suspended_at": DateTime::now(), "consecutive_failures": 7 },
    )
    .await;
    let view = patch(WebhookPatch {
        description: Some(Some("nuova".to_string())),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(view.status, WebhookStatus::Suspended);
    assert_eq!(view.consecutive_failures, 7);
    assert!(audit_entries(&fx, audit::WEBHOOK_ENABLE).await.is_empty());
    // …lo fa `enabled: Some(true)`, anche con il webhook già acceso.
    let view = patch(WebhookPatch {
        enabled: Some(true),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(view.status, WebhookStatus::Active);
    assert_eq!(view.suspended_at, None);
    assert_eq!(view.consecutive_failures, 0);
    let stored = webhook_doc(&fx, &id).await.unwrap();
    assert!(stored.suspended_at.is_none() && stored.enabled);
    assert_eq!(audit_entries(&fx, audit::WEBHOOK_ENABLE).await.len(), 1);
    // Il webhook riacceso e già attivo: nessuna voce in più.
    patch(WebhookPatch {
        enabled: Some(true),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(audit_entries(&fx, audit::WEBHOOK_ENABLE).await.len(), 1);
}

#[tokio::test]
async fn rotate_keeps_previous_24h() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let (s, t) = (&fx.state, &fx.tenant);
    let created = create(&fx, &admin, &app, URL).await;
    let id = created.webhook.id.clone();
    let day = Duration::from_secs(24 * 3600);
    let near = |stamp: DateTime| {
        let target = DateTime::from_system_time(SystemTime::now() + day);
        (stamp.timestamp_millis() - target.timestamp_millis()).abs() < 30_000
    };

    let first = webhooks::rotate_secret(s, t, &admin, &app, &id, true)
        .await
        .unwrap();
    assert_ne!(first.secret, created.secret);
    assert!(first.secret.starts_with("whsec_"));
    let stored = webhook_doc(&fx, &id).await.unwrap();
    assert_eq!(stored.secret, first.secret);
    assert_eq!(
        stored.previous_secret.as_deref(),
        Some(created.secret.as_str())
    );
    assert!(near(stored.previous_secret_expires_at.unwrap()));
    assert_eq!(
        first.webhook.previous_secret_expires_at,
        stored.previous_secret_expires_at
    );
    let text = format!("{first:?}");
    assert!(!text.contains(&first.secret) && !text.contains(&created.secret));

    // Seconda rotazione: il precedente è il segreto corrente di quel momento.
    let second = webhooks::rotate_secret(s, t, &admin, &app, &id, true)
        .await
        .unwrap();
    let stored = webhook_doc(&fx, &id).await.unwrap();
    assert_eq!(stored.secret, second.secret);
    assert_eq!(
        stored.previous_secret.as_deref(),
        Some(first.secret.as_str())
    );

    // `keep_previous: false`: nessun precedente, nel documento e nella vista.
    let third = webhooks::rotate_secret(s, t, &admin, &app, &id, false)
        .await
        .unwrap();
    let stored = webhook_doc(&fx, &id).await.unwrap();
    assert_eq!(stored.secret, third.secret);
    assert!(stored.previous_secret.is_none() && stored.previous_secret_expires_at.is_none());
    assert!(third.webhook.previous_secret_expires_at.is_none());

    // Audit con `keep_previous`.
    let rotations = audit_entries(&fx, audit::WEBHOOK_SECRET_ROTATE).await;
    assert_eq!(rotations.len(), 3);
    assert!(
        rotations[0].ends_with("keep_previous: true"),
        "{rotations:?}"
    );
    assert!(
        rotations[2].ends_with("keep_previous: false"),
        "{rotations:?}"
    );

    // La durata viene dai tempi condivisi.
    let mut timings = s.services.webhooks().timings();
    timings.previous_secret = Duration::from_secs(60);
    s.services.webhooks().set_timings(timings);
    let short = webhooks::rotate_secret(s, t, &admin, &app, &id, true)
        .await
        .unwrap();
    let left = short
        .webhook
        .previous_secret_expires_at
        .unwrap()
        .timestamp_millis()
        - DateTime::now().timestamp_millis();
    assert!((1_000..=61_000).contains(&left), "{left}");

    // Una rotazione scaduta non si vede più: la rilettura della cache la toglie.
    set_webhook_fields(&fx, &id, doc! { "previous_secret_expires_at": at(-1000) }).await;
    let view = webhooks::get_webhook(s, t, &app, &id).await.unwrap();
    assert!(view.previous_secret_expires_at.is_none());
    s.services
        .webhooks()
        .registry()
        .reload(s, "acme")
        .await
        .unwrap();
    let stored = webhook_doc(&fx, &id).await.unwrap();
    assert!(stored.previous_secret.is_none() && stored.previous_secret_expires_at.is_none());
}

// ---------------------------------------------------------------------------
// Registro
// ---------------------------------------------------------------------------

#[tokio::test]
async fn deliveries_cursor_and_filters() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let (s, t) = (&fx.state, &fx.tenant);
    let id = create(&fx, &admin, &app, URL).await.webhook.id;
    let other = create(&fx, &admin, &app, "https://b.example.com/")
        .await
        .webhook
        .id;
    let mut ids = Vec::new();
    for (n, (kind, status)) in [
        ("call.started", DeliveryStatus::Delivered),
        ("call.ended", DeliveryStatus::Failed),
        ("webhook.ping", DeliveryStatus::Delivered),
        ("call.started", DeliveryStatus::Pending),
        ("call.ringing", DeliveryStatus::Failed),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i64::try_from(n).unwrap();
        ids.push(
            insert_delivery(
                &fx,
                &id,
                &app,
                kind,
                status,
                EnvelopeView::Masked,
                at(-10_000 + n * 1000),
            )
            .await,
        );
    }
    // Una consegna di un altro webhook non compare.
    insert_delivery(
        &fx,
        &other,
        &app,
        "call.ended",
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
        at(0),
    )
    .await;
    // Stesso istante di una già scritta: l'ordine passa dall'id.
    let tie_at = webhooks::get_delivery(s, t, true, &app, &id, &ids[4])
        .await
        .unwrap()
        .summary
        .created_at;
    let tie = insert_delivery(
        &fx,
        &id,
        &app,
        "call.ended",
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
        tie_at,
    )
    .await;

    let list = |status: Option<&str>, kind: Option<&str>, limit: u32, after: Option<String>| {
        let (app, id) = (&app, &id);
        let (status, kind) = (status.map(str::to_string), kind.map(str::to_string));
        async move { webhooks::list_deliveries(s, t, app, id, status, kind, page(limit, after)).await }
    };
    let all = list(None, None, 50, None).await.unwrap();
    assert!(all.next_after.is_none());
    assert_eq!(all.items.len(), 6);
    let times: Vec<i64> = all
        .items
        .iter()
        .map(|item| item.created_at.timestamp_millis())
        .collect();
    assert!(times.windows(2).all(|w| w[0] >= w[1]), "{times:?}");
    assert!(all.items.iter().all(|item| item.webhook_id == id));
    // Il pareggio sull'istante: l'id più grande prima.
    let mut tied = [ids[4].clone(), tie];
    tied.sort();
    assert_eq!(
        [all.items[0].id.clone(), all.items[1].id.clone()],
        [tied[1].clone(), tied[0].clone()]
    );

    // Cursore: `limit` 2 e le pagine dopo, senza doppioni né buchi.
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = list(None, None, 2, after.clone()).await.unwrap();
        assert!(page.items.len() <= 2);
        seen.extend(page.items.iter().map(|item| item.id.clone()));
        match page.next_after {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen,
        all.items
            .iter()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>()
    );
    assert!(matches!(
        list(None, None, 2, Some("senza separatore".to_string())).await,
        Err(ServiceError::Invalid {
            field: "cursor",
            ..
        })
    ));

    // Filtri.
    let failed = list(Some("failed"), None, 50, None).await.unwrap();
    assert_eq!(failed.items.len(), 3);
    assert!(
        failed
            .items
            .iter()
            .all(|item| item.status == DeliveryStatus::Failed)
    );
    let started = list(None, Some("call.started"), 50, None).await.unwrap();
    assert_eq!(started.items.len(), 2);
    let both = list(Some("pending"), Some("call.started"), 50, None)
        .await
        .unwrap();
    assert_eq!(both.items.len(), 1);
    let ping = list(None, Some("webhook.ping"), 50, None).await.unwrap();
    assert_eq!(ping.items.len(), 1);
    assert_eq!(ping.items[0].kind, DeliveryKind::Ping);
    assert_eq!(ping.items[0].event_id, None);
    assert!(matches!(
        list(Some("boh"), None, 50, None).await,
        Err(ServiceError::Invalid {
            field: "status",
            ..
        })
    ));
    assert!(matches!(
        list(None, Some("call.nope"), 50, None).await,
        Err(ServiceError::Invalid { field: "type", .. })
    ));
    assert!(matches!(
        list(None, Some("call.*"), 50, None).await,
        Err(ServiceError::Invalid { field: "type", .. })
    ));
}

#[tokio::test]
async fn payload_hidden_without_personal_data() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let (s, t) = (&fx.state, &fx.tenant);
    let id = create(&fx, &admin, &app, URL).await.webhook.id;
    let full = insert_delivery(
        &fx,
        &id,
        &app,
        "call.started",
        DeliveryStatus::Failed,
        EnvelopeView::Full,
        at(-2000),
    )
    .await;
    let masked = insert_delivery(
        &fx,
        &id,
        &app,
        "call.started",
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
        at(-1000),
    )
    .await;

    let hidden = webhooks::get_delivery(s, t, false, &app, &id, &full)
        .await
        .unwrap();
    assert_eq!(hidden.payload, None);
    assert!(hidden.payload_hidden);
    assert_eq!(hidden.summary.view, EnvelopeView::Full);
    let text = format!("{hidden:?}");
    assert!(!text.contains("393331234567"), "{text}");

    let shown = webhooks::get_delivery(s, t, true, &app, &id, &full)
        .await
        .unwrap();
    assert!(!shown.payload_hidden);
    assert_eq!(
        shown.payload.as_ref().unwrap()["data"]["from"],
        "+393331234567"
    );
    assert!(!format!("{shown:?}").contains("393331234567"));

    for visible in [false, true] {
        let detail = webhooks::get_delivery(s, t, visible, &app, &id, &masked)
            .await
            .unwrap();
        assert!(!detail.payload_hidden);
        assert_eq!(detail.payload.unwrap()["type"], "call.started");
    }

    // Una consegna di un altro webhook, o che non c'è: `NotFound`.
    let other = create(&fx, &admin, &app, "https://b.example.com/")
        .await
        .webhook
        .id;
    assert_eq!(
        webhooks::get_delivery(s, t, true, &app, &other, &full)
            .await
            .map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::get_delivery(s, t, true, &app, &id, "nope")
            .await
            .map(|_| ()),
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn delete_cascades() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let (s, t) = (&fx.state, &fx.tenant);
    let app = calls_app(&fx, "Gestionale").await;
    let keep_app = calls_app(&fx, "Altra").await;
    let first = create(&fx, &admin, &app, URL).await.webhook.id;
    let second = create(&fx, &admin, &app, "https://b.example.com/")
        .await
        .webhook
        .id;
    let kept = create(&fx, &admin, &keep_app, "https://c.example.com/")
        .await
        .webhook
        .id;
    let mut deliveries = Vec::new();
    for (webhook, owner) in [(&first, &app), (&second, &app), (&kept, &keep_app)] {
        for status in [DeliveryStatus::Pending, DeliveryStatus::Delivered] {
            deliveries.push(
                insert_delivery(
                    &fx,
                    webhook,
                    owner,
                    "call.started",
                    status,
                    EnvelopeView::Masked,
                    at(0),
                )
                .await,
            );
        }
    }

    // `delete_webhook` toglie il webhook e le sue consegne, anche `pending`.
    webhooks::delete_webhook(s, t, &admin, &app, &first)
        .await
        .unwrap();
    assert!(webhook_doc(&fx, &first).await.is_none());
    assert!(delivery_doc(&fx, &deliveries[0]).await.is_none());
    assert!(delivery_doc(&fx, &deliveries[1]).await.is_none());
    assert!(delivery_doc(&fx, &deliveries[2]).await.is_some());
    assert_eq!(
        webhooks::get_webhook(s, t, &app, &first).await.map(|_| ()),
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        webhooks::delete_webhook(s, t, &admin, &app, &first).await,
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        audit_entries(&fx, audit::WEBHOOK_DELETE).await,
        [format!("Gestionale: {first} (https://crm.example.com)")]
    );

    // `delete_application` toglie webhook e consegne dell'applicazione e la
    // sua voce nella cache; le altre restano.
    s.services
        .webhooks()
        .registry()
        .ensure(s, "acme")
        .await
        .unwrap();
    applications::delete_application(s, t, &admin, &app)
        .await
        .unwrap();
    assert!(s.services.webhooks().registry().tenant("acme").is_none());
    assert!(webhook_doc(&fx, &second).await.is_none());
    assert!(delivery_doc(&fx, &deliveries[2]).await.is_none());
    assert!(delivery_doc(&fx, &deliveries[3]).await.is_none());
    assert!(webhook_doc(&fx, &kept).await.is_some());
    assert!(delivery_doc(&fx, &deliveries[4]).await.is_some());
    assert!(delivery_doc(&fx, &deliveries[5]).await.is_some());
}

// ---------------------------------------------------------------------------
// Reti della piattaforma
// ---------------------------------------------------------------------------

async fn network_error(fx: &Fx, networks: Vec<WebhookNetworkRow>) -> String {
    match webhooks::set_webhook_networks(&fx.state, &ctx(), networks).await {
        Err(ServiceError::Invalid { field, message }) => {
            assert_eq!(field, "networks");
            message
        }
        other => panic!("atteso Invalid su networks, trovato {other:?}"),
    }
}

#[tokio::test]
async fn networks_validation() {
    let fx = fixture().await;
    let s = &fx.state;
    assert!(webhooks::webhook_networks(s).await.unwrap().is_empty());

    assert!(
        network_error(&fx, vec![net("127.0.0.0/8", None)])
            .await
            .contains("127.0.0.0/8")
    );
    assert!(
        network_error(&fx, vec![net("169.254.0.0/16", None)])
            .await
            .contains("169.254.0.0/16")
    );
    assert!(
        network_error(&fx, vec![net("8.8.8.0/24", None)])
            .await
            .contains("8.8.8.0/24")
    );
    assert!(
        network_error(&fx, vec![net("10.0.0.0/7", None)])
            .await
            .contains("10.0.0.0/7")
    );
    assert!(
        network_error(&fx, vec![net("0.0.0.0/0", None)])
            .await
            .contains("0.0.0.0/0")
    );
    assert!(
        network_error(&fx, vec![net("non una rete", None)])
            .await
            .contains("non una rete")
    );
    assert!(
        network_error(
            &fx,
            vec![net("10.0.0.0/8", None), net("10.0.0.0/8", Some(&["acme"]))]
        )
        .await
        .contains("10.0.0.0/8")
    );
    assert!(
        network_error(&fx, vec![net("10.0.0.0/8", Some(&[]))])
            .await
            .contains("10.0.0.0/8")
    );
    assert!(
        network_error(&fx, vec![net("10.0.0.0/8", Some(&["acme", "nope"]))])
            .await
            .contains("nope")
    );
    // I bit dell'host si azzerano e il doppione si controlla dopo (P5).
    assert!(
        network_error(&fx, vec![net("10.1.2.3/8", None), net("10.9.9.9/8", None)])
            .await
            .contains("10.0.0.0/8")
    );
    let many: Vec<WebhookNetworkRow> = (0..51)
        .map(|n| net(&format!("10.0.{n}.0/24"), None))
        .collect();
    assert!(network_error(&fx, many).await.contains("50"));
    // Nulla è stato salvato né aperto, nessun audit.
    assert!(webhooks::webhook_networks(s).await.unwrap().is_empty());
    assert!(s.services.webhooks().networks().is_empty());
    assert!(
        platform_audit::list(&s.mongo.control())
            .await
            .unwrap()
            .is_empty()
    );

    // Elenco valido: salvato, riletto, aperto per il risolutore, con l'audit.
    let saved = webhooks::set_webhook_networks(
        s,
        &ctx(),
        vec![
            net("10.1.2.3/8", Some(&["acme", "acme"])),
            net(" 192.168.10.0/24 ", None),
            net("fd00::/8", None),
        ],
    )
    .await
    .unwrap();
    assert_eq!(
        saved,
        vec![
            net("10.0.0.0/8", Some(&["acme"])),
            net("192.168.10.0/24", None),
            net("fd00::/8", None),
        ]
    );
    assert_eq!(webhooks::webhook_networks(s).await.unwrap(), saved);
    assert_eq!(s.services.webhooks().networks().len(), 3);
    let entries = platform_audit::list(&s.mongo.control()).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "webhooks.networks.set");
    assert_eq!(entries[0].user, "pa1");
    assert_eq!(entries[0].ip.as_deref(), Some("192.0.2.10"));
    assert_eq!(
        entries[0].subject,
        "10.0.0.0/8 [acme]; 192.168.10.0/24 [tutti]; fd00::/8 [tutti]"
    );

    // Con una rete aperta per il tenant, un `http://` e un IP interno vanno.
    let admin = admin(&fx).await;
    let app = calls_app(&fx, "Gestionale").await;
    let created = webhooks::create_webhook(
        s,
        &fx.tenant,
        &admin,
        &app,
        new_webhook("http://10.2.3.4:8080/hook", &["call.*"]),
    )
    .await
    .unwrap();
    // L'elenco vuoto chiude tutto: l'URL di prima non si può più scrivere.
    assert!(
        webhooks::set_webhook_networks(s, &ctx(), Vec::new())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(webhooks::webhook_networks(s).await.unwrap().is_empty());
    assert!(s.services.webhooks().networks().is_empty());
    let result = webhooks::update_webhook(
        s,
        &fx.tenant,
        &admin,
        &app,
        &created.webhook.id,
        WebhookPatch {
            url: Some("http://10.2.3.4:8080/hook".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert!(
        matches!(result, Err(ServiceError::Invalid { field: "url", .. })),
        "{result:?}"
    );
    let entries = platform_audit::list(&s.mongo.control()).await.unwrap();
    assert_eq!(entries.last().unwrap().subject, "nessuna");
}

// ---------------------------------------------------------------------------
// Cache e log
// ---------------------------------------------------------------------------

#[tokio::test]
async fn registry_follows_credentials_changed() {
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let (s, t) = (&fx.state, &fx.tenant);
    let registry = s.services.webhooks().registry();
    let app = applications::create_application(
        s,
        t,
        &admin,
        applications::NewApplication {
            name: "Gestionale".to_string(),
            description: None,
            grants: vec![grant(Module::ActiveCalls, Level::Elenco)],
        },
    )
    .await
    .unwrap();
    let created = create(&fx, &admin, &app.id, URL).await;

    // La scrittura ha invalidato: `ensure` rilegge.
    assert!(registry.tenant("acme").is_none());
    let cache = registry.ensure(s, "acme").await.unwrap();
    let targets = cache.targets("call.started");
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].0.id, created.webhook.id);
    assert_eq!(targets[0].0.secret, created.secret);
    assert_eq!(targets[0].1.name, "Gestionale");
    assert!(cache.targets("presence.changed").is_empty());
    // Con il permesso tolto il tipo non è più un bersaglio, ma la cache resta
    // com'è finché non si invalida.
    applications::update_application(
        s,
        t,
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
        registry
            .tenant("acme")
            .unwrap()
            .targets("call.started")
            .len(),
        1
    );
    registry.invalidate("acme");
    assert!(registry.tenant("acme").is_none());
    let cache = registry.ensure(s, "acme").await.unwrap();
    assert!(cache.targets("call.started").is_empty());
    let (webhook, app_entry) = cache.webhook(&created.webhook.id).unwrap();
    assert!(!app_entry.unwrap().active);
    assert_eq!(webhook.url.as_str(), URL);

    // Riattivata e poi senza i permessi: nessun tipo permesso.
    applications::update_application(
        s,
        t,
        &admin,
        &app.id,
        ApplicationPatch {
            active: Some(true),
            grants: Some(vec![grant(Module::Presence, Level::Elenco)]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    registry.invalidate("acme");
    let cache = registry.ensure(s, "acme").await.unwrap();
    assert!(cache.targets("call.started").is_empty());
    // Un tenant che non esiste non si legge.
    assert!(registry.ensure(s, "Non Valido!").await.is_none());
}

#[tokio::test]
async fn never_logs_secret_or_query() {
    let capture = capture_logs();
    let fx = fixture().await;
    let admin = admin(&fx).await;
    let (s, t) = (&fx.state, &fx.tenant);
    let app = calls_app(&fx, "Gestionale").await;
    let created = create(&fx, &admin, &app, URL).await;
    let id = created.webhook.id.clone();
    let rotated = webhooks::rotate_secret(s, t, &admin, &app, &id, true)
        .await
        .unwrap();
    webhooks::update_webhook(
        s,
        t,
        &admin,
        &app,
        &id,
        WebhookPatch {
            url: Some("https://crm.example.com/altro?token=f4kquery2".to_string()),
            description: Some(Some("nuova".to_string())),
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // Un errore di validazione e una lettura della cache.
    let _ = webhooks::create_webhook(
        s,
        t,
        &admin,
        &app,
        new_webhook("https://u:p@crm.example.com/?k=f4kquery3", &["call.*"]),
    )
    .await;
    s.services
        .webhooks()
        .registry()
        .ensure(s, "acme")
        .await
        .unwrap();
    webhooks::delete_webhook(s, t, &admin, &app, &id)
        .await
        .unwrap();

    // La cattura non è vuota: le scritture lasciano una riga con l'azione e
    // l'origine (e solo quella).
    let logs = capture.text();
    assert!(
        logs.contains(audit::WEBHOOK_CREATE),
        "nessuna riga catturata"
    );
    assert!(logs.contains(audit::WEBHOOK_SECRET_ROTATE));
    assert!(logs.contains("https://crm.example.com"));
    assert!(logs.contains(&id), "id del webhook nel log");
    // Il nome dell'applicazione (testo libero) sta nell'audit, non nel log.
    assert!(
        !logs.contains("Gestionale"),
        "nome dell'applicazione nel log"
    );
    let mut texts = vec![logs];
    for action in [
        audit::WEBHOOK_CREATE,
        audit::WEBHOOK_UPDATE,
        audit::WEBHOOK_DISABLE,
        audit::WEBHOOK_SECRET_ROTATE,
        audit::WEBHOOK_DELETE,
    ] {
        texts.extend(audit_entries(&fx, action).await);
    }
    assert!(texts.len() > 5);
    for text in texts {
        for hidden in [
            "whsec_",
            created.secret.as_str(),
            rotated.secret.as_str(),
            "f4kquery",
            "k=",
            "token=",
        ] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
    }
}
