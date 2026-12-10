//! Servizio dei comandi sulle chiamate (Fase 4, pezzo 5, Task 8, spec §7.2,
//! §9.2, §9.5 e §9.6): ambito, validazione di `to` e dell'interno, limiti
//! del click-to-call, chiamate non controllabili, audit senza numeri e
//! audit dopo una risposta tardiva. La coda dei comandi va a un dispatcher
//! finto che registra le chiamate nel `CallRegistry` vero e risponde come
//! gli si chiede; MongoDB è reale (sotto `flock`).

use crate::users_service::{Fx, fixture};

use mongodb::bson::doc;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;
use yggdrasil_server::calls::{
    CallControlLink, CallHandle, CallOrigin, Command, CommandError, ControlMessage, ControlState,
};
use yggdrasil_server::events::bus::SnapshotChange;
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::audit;
use yggdrasil_server::services::call_control::{self as service, CallScope, valid_target};
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_telephony::extension::{EXTENSIONS_COLLECTION, create_extension};

/// Id di una chiamata del pezzo 4.
pub(crate) const CALL: &str = "1795506737.1";
/// Numero esterno: mai nell'audit.
pub(crate) const EXTERNAL: &str = "0699887756";
const ACTOR: &str = "applicazione:crm";

/// Un comando ricevuto dal dispatcher finto.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Received {
    pub call_id: String,
    pub extension: Option<String>,
    pub command: Command,
}

/// Dispatcher finto: registra i click-to-call, risponde ai comandi con
/// `next_error` (una volta) o con il successo, dopo `delay`.
#[derive(Clone, Default)]
pub(crate) struct FakeDispatcher {
    pub received: Arc<Mutex<Vec<Received>>>,
    pub originated: Arc<Mutex<Vec<(String, String)>>>,
    pub next_error: Arc<Mutex<Option<CommandError>>>,
    pub delay: Arc<Mutex<Duration>>,
}

impl FakeDispatcher {
    pub fn fail_next(&self, error: CommandError) {
        *self.next_error.lock().unwrap() = Some(error);
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

/// Collega la coda dei comandi di `fx` a un dispatcher finto.
pub(crate) fn attach(fx: &Fx) -> FakeDispatcher {
    let (sender, mut receiver) = unbounded_channel();
    fx.state
        .services
        .attach_call_control(Some(CallControlLink::new(sender)));
    let fake = FakeDispatcher::default();
    let registry = fx.state.services.calls().clone();
    let shared = fake.clone();
    tokio::spawn(async move {
        let mut n = 0u64;
        while let Some(message) = receiver.recv().await {
            let delay = *shared.delay.lock().unwrap();
            let error = shared.next_error.lock().unwrap().take();
            let registry = registry.clone();
            let shared = shared.clone();
            n += 1;
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                match message {
                    ControlMessage::Originate(request) => {
                        let id = format!("ygg-c2c-{n:016x}");
                        shared
                            .originated
                            .lock()
                            .unwrap()
                            .push((request.extension.clone(), id.clone()));
                        if let Some(error) = error {
                            let _ = request.reply.send(Err(error));
                            return;
                        }
                        registry.register(handle(&request.tenant, &id, CallOrigin::ClickToCall));
                        let _ = request.reply.send(Ok(id));
                    }
                    ControlMessage::Command(request) => {
                        shared.received.lock().unwrap().push(Received {
                            call_id: request.call_id.clone(),
                            extension: request.extension.clone(),
                            command: request.command.clone(),
                        });
                        if let Some(error) = error {
                            let _ = request.reply.send(Err(error));
                            return;
                        }
                        if request.command == Command::Hangup
                            && let Some(call) = registry.find(&request.tenant, &request.call_id)
                        {
                            registry.unregister(&call.bridge_id);
                        }
                        let _ = request.reply.send(Ok(()));
                    }
                }
            });
        }
    });
    fake
}

/// Una chiamata registrata, che parla.
pub(crate) fn handle(tenant: &str, id: &str, origin: CallOrigin) -> CallHandle {
    let ringing = origin == CallOrigin::ClickToCall;
    CallHandle {
        tenant: tenant.to_string(),
        linkedid: id.to_string(),
        bridge_id: format!("ygg-call-{tenant}-{id}"),
        caller_channel: id.to_string(),
        leg_channel: format!("ygg-leg-{id}"),
        answered: !ringing,
        origin,
        state: if ringing {
            ControlState::Ringing
        } else {
            ControlState::Talking
        },
        held_by: None,
        consultation: None,
    }
}

pub(crate) fn register(fx: &Fx, call: CallHandle) {
    fx.state.services.calls().register(call);
}

/// Mette `id` nell'istantanea degli eventi di `acme` con le parti date
/// (`(kind, number)`).
pub(crate) fn snapshot(fx: &Fx, id: &str, caller: (&str, &str), callee: (&str, &str)) {
    let party = |(kind, number): (&str, &str)| json!({"kind": kind, "number": number});
    let full = json!({"id": id, "caller": party(caller), "callee": party(callee)});
    let masked = json!({"id": id, "caller": party(caller), "callee": {"kind": callee.0, "number": "06 ••• ••• 756"}});
    fx.state.services.events().update_snapshot(
        "acme",
        SnapshotChange::OpenCall {
            id: id.to_string(),
            full,
            masked,
        },
    );
}

/// Interni di `acme`.
pub(crate) async fn extensions(fx: &Fx, numbers: &[&str]) {
    for number in numbers {
        create_extension(&fx.tenant.db, number, &format!("Interno {number}"), "acme")
            .await
            .unwrap();
    }
}

async fn set_extension(fx: &Fx, number: &str, set: mongodb::bson::Document) {
    fx.tenant
        .db
        .collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": number}, doc! {"$set": set})
        .await
        .unwrap();
}

fn code(error: &ServiceError) -> &str {
    match error {
        ServiceError::CallRefused { code, .. } => code,
        ServiceError::NotFound => "not_found",
        ServiceError::Invalid { field, .. } => field,
        _ => "altro",
    }
}

async fn audits(fx: &Fx) -> Vec<audit::AuditEntry> {
    audit::list(&fx.tenant.db).await.unwrap()
}

/// Sessione che risponde dopo i 5 s: il servizio ha già dato 503, ma la
/// voce d'audit arriva lo stesso.
#[tokio::test]
async fn audit_after_late_reply() {
    let fx = fixture().await;
    extensions(&fx, &["100"]).await;
    let fake = attach(&fx);
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    *fake.delay.lock().unwrap() = Duration::from_secs(6);
    let started = std::time::Instant::now();
    let error = service::hold(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        Some("100"),
        CALL,
        true,
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "call_control_unavailable");
    assert_eq!(error.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert!(started.elapsed() < Duration::from_secs(6));
    assert!(
        audits(&fx).await.is_empty(),
        "nessuna voce prima della risposta"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let entries = audits(&fx).await;
        if let Some(entry) = entries.iter().find(|e| e.action == audit::CALLS_HOLD) {
            assert_eq!(entry.user, ACTOR);
            assert!(entry.subject.contains(CALL), "{}", entry.subject);
            assert!(entry.subject.contains("interno 100"), "{}", entry.subject);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "voce d'audit mancante"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `Only("101")`: l'interno vale 101 anche se assente, `102` è rifiutato, e
/// l'elenco mostra solo le chiamate di 101. Con `All` l'interno è quello
/// del corpo (assente: 422 per l'attesa, `None` per il riaggancio).
#[tokio::test]
async fn scope_all_and_only() {
    let fx = fixture().await;
    extensions(&fx, &["100", "101", "102"]).await;
    let fake = attach(&fx);
    let only = CallScope::Only("101".to_string());
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    register(&fx, handle("acme", "1795506737.9", CallOrigin::Phone));
    snapshot(&fx, CALL, ("extension", "101"), ("external", EXTERNAL));
    snapshot(
        &fx,
        "1795506737.9",
        ("extension", "100"),
        ("extension", "102"),
    );

    service::hold(&fx.state, &fx.tenant, ACTOR, &only, None, CALL, true)
        .await
        .unwrap();
    service::hangup(&fx.state, &fx.tenant, ACTOR, &only, CALL)
        .await
        .unwrap();
    let error = service::hold(&fx.state, &fx.tenant, ACTOR, &only, Some("102"), CALL, true)
        .await
        .unwrap_err();
    assert_eq!(code(&error), "extension_not_allowed");
    assert_eq!(error.status(), axum::http::StatusCode::FORBIDDEN);
    let error = service::click_to_call(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &only,
        Some("102"),
        EXTERNAL,
        true,
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "extension_not_allowed");
    let received = fake.received();
    assert_eq!(received.len(), 2, "il 403 non arriva alla sessione");
    assert!(
        received
            .iter()
            .all(|r| r.extension.as_deref() == Some("101"))
    );

    // Il riaggancio di una chiamata di cui 101 non è parte: 404.
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    fake.fail_next(CommandError::NotAParty);
    let error = service::hangup(&fx.state, &fx.tenant, ACTOR, &only, "1795506737.9")
        .await
        .unwrap_err();
    assert_eq!(error, ServiceError::NotFound);

    let page = PageRequest {
        limit: 50,
        after: None,
    };
    let ids = |page: &yggdrasil_server::services::page::Page<service::ControlledCallView>| {
        page.items.iter().map(|c| c.id.clone()).collect::<Vec<_>>()
    };
    let mine = service::list(&fx.state, &fx.tenant, &only, true, &page)
        .await
        .unwrap();
    assert_eq!(ids(&mine), [CALL]);
    let all = service::list(&fx.state, &fx.tenant, &CallScope::All, true, &page)
        .await
        .unwrap();
    assert_eq!(ids(&all), [CALL, "1795506737.9"]);
    assert_eq!(
        service::get(&fx.state, &fx.tenant, &only, "1795506737.9", true)
            .await
            .unwrap_err(),
        ServiceError::NotFound
    );
    service::get(&fx.state, &fx.tenant, &only, CALL, true)
        .await
        .unwrap();

    // `All`: l'interno è quello del corpo.
    let error = service::hold(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        None,
        CALL,
        true,
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "extension");
    service::hangup(&fx.state, &fx.tenant, ACTOR, &CallScope::All, CALL)
        .await
        .unwrap();
    assert_eq!(fake.received().last().unwrap().extension, None);
}

/// `to`: il formato del §7.2, prima di ogni invio alla sessione.
#[tokio::test]
async fn to_validation() {
    for ok in ["0612345678", "+390612345678", "*97", "#1"] {
        assert!(valid_target(ok), "{ok}");
    }
    let long = "1".repeat(33);
    let rejected = ["", &long, "06 12", "06,12", "06&12", "06(1)", "abc", "06@x"];
    for bad in rejected {
        assert!(!valid_target(bad), "{bad:?}");
    }
    let fx = fixture().await;
    extensions(&fx, &["100"]).await;
    let fake = attach(&fx);
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    for bad in rejected {
        let error = service::click_to_call(
            &fx.state,
            &fx.tenant,
            ACTOR,
            &CallScope::All,
            Some("100"),
            bad,
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(code(&error), "to", "{bad:?}");
        let error = service::transfer(
            &fx.state,
            &fx.tenant,
            ACTOR,
            &CallScope::All,
            Some("100"),
            CALL,
            bad,
            yggdrasil_server::calls::TransferMode::Blind,
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(code(&error), "to", "{bad:?}");
    }
    assert!(fake.received().is_empty());
    assert!(fake.originated.lock().unwrap().is_empty());
}

/// L'interno del click-to-call: inesistente, postazione, chiuso, di un
/// altro tenant o con un numero non di sole cifre (`mario`: non sarebbe una
/// parte della chiamata) è 422 su `extension`, senza alcun invio.
#[tokio::test]
async fn extension_validation() {
    let fx = fixture().await;
    extensions(&fx, &["100", "120", "130", "mario"]).await;
    set_extension(&fx, "120", doc! {"hot_desk": true}).await;
    set_extension(&fx, "130", doc! {"encryption": "obbligatoria"}).await;
    // 200 esiste solo in un altro tenant.
    let beta = fx
        .state
        .mongo
        .tenant(&yggdrasil_db::TenantSlug::parse("beta").unwrap());
    create_extension(&beta, "200", "Interno 200", "beta")
        .await
        .unwrap();
    let fake = attach(&fx);
    for extension in ["999", "120", "130", "200", "1 0", "", "mario"] {
        let error = service::click_to_call(
            &fx.state,
            &fx.tenant,
            ACTOR,
            &CallScope::All,
            Some(extension),
            EXTERNAL,
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(code(&error), "extension", "{extension:?}");
        assert_eq!(error.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
        let ServiceError::Invalid { message, .. } = &error else {
            unreachable!()
        };
        assert_eq!(
            message, "L'interno non esiste o non può avviare un click-to-call.",
            "{extension:?}"
        );
    }
    assert!(fake.originated.lock().unwrap().is_empty());
    service::click_to_call(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        Some("100"),
        EXTERNAL,
        true,
    )
    .await
    .unwrap();
}

/// Cieco o assistito per conto di un interno senza il context dei comandi
/// (postazione, chiuso, numero non di sole cifre): 422 su `extension`
/// prima di ogni invio. Gli altri comandi vogliono solo un interno
/// esistente.
#[tokio::test]
async fn transfer_extension_validation() {
    use yggdrasil_server::calls::TransferMode;
    let fx = fixture().await;
    extensions(&fx, &["100", "120", "130", "mario"]).await;
    set_extension(&fx, "120", doc! {"hot_desk": true}).await;
    set_extension(&fx, "130", doc! {"encryption": "obbligatoria"}).await;
    let fake = attach(&fx);
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    for extension in ["120", "130", "mario", "999"] {
        for mode in [TransferMode::Blind, TransferMode::Attended] {
            let error = service::transfer(
                &fx.state,
                &fx.tenant,
                ACTOR,
                &CallScope::All,
                Some(extension),
                CALL,
                EXTERNAL,
                mode,
                true,
            )
            .await
            .unwrap_err();
            assert_eq!(code(&error), "extension", "{extension:?} {mode:?}");
            assert_eq!(error.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
            let ServiceError::Invalid { message, .. } = &error else {
                unreachable!()
            };
            assert_eq!(
                message,
                "L'interno non esiste o non può trasferire una chiamata."
            );
        }
    }
    assert!(fake.received().is_empty());
    // L'attesa per conto della postazione passa alla sessione: decide lei
    // se è una parte.
    service::hold(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        Some("120"),
        CALL,
        true,
    )
    .await
    .unwrap();
    service::transfer(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        Some("100"),
        CALL,
        EXTERNAL,
        TransferMode::Blind,
        true,
    )
    .await
    .unwrap();
    assert_eq!(fake.received().len(), 2);
}

/// Uno in corso di avvio per interno, dieci per tenant; quando la
/// destinazione risponde il posto si libera.
#[tokio::test]
async fn pending_limits() {
    let fx = fixture().await;
    let numbers: Vec<String> = (100..112).map(|n| n.to_string()).collect();
    let refs: Vec<&str> = numbers.iter().map(String::as_str).collect();
    extensions(&fx, &refs).await;
    let fake = attach(&fx);
    let c2c = |extension: &'static str| {
        let fx = &fx;
        async move {
            service::click_to_call(
                &fx.state,
                &fx.tenant,
                ACTOR,
                &CallScope::All,
                Some(extension),
                EXTERNAL,
                true,
            )
            .await
        }
    };
    let first = c2c("100").await.unwrap();
    assert_eq!(first.origin, CallOrigin::ClickToCall);
    assert_eq!(first.state, ControlState::Ringing);
    let error = c2c("100").await.unwrap_err();
    assert_eq!(code(&error), "click_to_call_pending");
    assert_eq!(error.status(), axum::http::StatusCode::CONFLICT);
    for extension in [
        "101", "102", "103", "104", "105", "106", "107", "108", "109",
    ] {
        c2c(extension).await.unwrap();
    }
    let error = c2c("110").await.unwrap_err();
    assert_eq!(code(&error), "too_many_pending");
    assert_eq!(fake.originated.lock().unwrap().len(), 10);

    // La destinazione del primo risponde: 100 e il tenant hanno di nuovo
    // un posto.
    let mut answered = fx.state.services.calls().find("acme", &first.id).unwrap();
    answered.answered = true;
    answered.state = ControlState::Talking;
    register(&fx, answered);
    c2c("100").await.unwrap();
    // Di nuovo dieci: l'undicesimo è rifiutato.
    let error = c2c("111").await.unwrap_err();
    assert_eq!(code(&error), "too_many_pending");
    // Un avvio rifiutato dalla sessione non tiene il posto.
    let mut second = fx
        .state
        .services
        .calls()
        .calls_of("acme")
        .into_iter()
        .find(|c| c.origin == CallOrigin::ClickToCall && !c.answered)
        .unwrap();
    second.answered = true;
    register(&fx, second);
    fake.fail_next(CommandError::Unavailable);
    let error = c2c("111").await.unwrap_err();
    assert_eq!(code(&error), "call_control_unavailable");
    c2c("111").await.unwrap();
}

/// `id` nell'istantanea degli eventi ma non nel registro: 409
/// `call_not_controllable`; sconosciuto o di un altro tenant: 404.
#[tokio::test]
async fn not_controllable_vs_not_found() {
    let fx = fixture().await;
    extensions(&fx, &["100"]).await;
    let fake = attach(&fx);
    snapshot(
        &fx,
        "1795506737.5",
        ("extension", "100"),
        ("external", EXTERNAL),
    );
    register(&fx, handle("acme-100", CALL, CallOrigin::Phone));
    let hold = |id: &'static str| {
        let fx = &fx;
        async move {
            service::hold(
                &fx.state,
                &fx.tenant,
                ACTOR,
                &CallScope::All,
                Some("100"),
                id,
                true,
            )
            .await
        }
    };
    let error = hold("1795506737.5").await.unwrap_err();
    assert_eq!(code(&error), "call_not_controllable");
    assert_eq!(error.status(), axum::http::StatusCode::CONFLICT);
    assert_eq!(
        hold("1795506737.6").await.unwrap_err(),
        ServiceError::NotFound
    );
    assert_eq!(hold(CALL).await.unwrap_err(), ServiceError::NotFound);
    let error = service::get(&fx.state, &fx.tenant, &CallScope::All, "1795506737.5", true)
        .await
        .unwrap_err();
    assert_eq!(code(&error), "call_not_controllable");
    assert!(fake.received().is_empty());
    // Il dispatcher non la trova più (finita nel frattempo): 404.
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    fake.fail_next(CommandError::NotFound);
    assert_eq!(hold(CALL).await.unwrap_err(), ServiceError::NotFound);
}

/// Voce `calls.click_to_call` con attore, `id` e interno, mai il numero;
/// gli altri comandi con il loro nome e, per il trasferimento, il modo.
#[tokio::test]
async fn audit_without_numbers() {
    let fx = fixture().await;
    extensions(&fx, &["100"]).await;
    let _fake = attach(&fx);
    let call = service::click_to_call(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        Some("100"),
        EXTERNAL,
        true,
    )
    .await
    .unwrap();
    let mut talking = handle("acme", CALL, CallOrigin::Phone);
    talking.held_by = Some("100".to_string());
    register(&fx, talking);
    service::transfer(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &CallScope::All,
        Some("100"),
        CALL,
        EXTERNAL,
        yggdrasil_server::calls::TransferMode::Attended,
        true,
    )
    .await
    .unwrap();
    service::complete(&fx.state, &fx.tenant, ACTOR, &CallScope::All, CALL, true)
        .await
        .unwrap();
    let entries = audits(&fx).await;
    let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            audit::CALLS_CLICK_TO_CALL,
            audit::CALLS_TRANSFER,
            audit::CALLS_TRANSFER_COMPLETE
        ]
    );
    assert_eq!(entries[0].user, ACTOR);
    assert_eq!(entries[0].subject, format!("{} interno 100", call.id));
    assert_eq!(
        entries[1].subject,
        format!("{CALL} interno 100 modo attended")
    );
    // Il completamento è per conto di chi ha aperto la consultazione.
    assert_eq!(entries[2].subject, format!("{CALL} interno 100"));
    let all = serde_json::to_string(
        &entries
            .iter()
            .map(|e| json!({"user": e.user, "action": e.action, "subject": e.subject}))
            .collect::<Vec<Value>>(),
    )
    .unwrap();
    assert!(!all.contains(EXTERNAL), "{all}");
    assert!(!all.contains("0699"), "{all}");
}

/// Con `Only(n)` una chiamata dell'istantanea non registrata è 409 solo se
/// `n` ne è parte; altrimenti 404, così la sua esistenza non trapela.
#[tokio::test]
async fn only_scope_hides_foreign_unregistered_calls() {
    let fx = fixture().await;
    extensions(&fx, &["100", "101"]).await;
    let fake = attach(&fx);
    let only = CallScope::Only("101".to_string());
    snapshot(
        &fx,
        "1795506737.5",
        ("extension", "100"),
        ("external", EXTERNAL),
    );
    snapshot(
        &fx,
        "1795506737.6",
        ("external", EXTERNAL),
        ("extension", "101"),
    );
    for id in ["1795506737.5", "1795506737.6"] {
        let all = service::get(&fx.state, &fx.tenant, &CallScope::All, id, true)
            .await
            .unwrap_err();
        assert_eq!(code(&all), "call_not_controllable", "{id}");
    }
    let foreign = service::get(&fx.state, &fx.tenant, &only, "1795506737.5", true)
        .await
        .unwrap_err();
    assert_eq!(foreign, ServiceError::NotFound);
    let foreign = service::hold(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &only,
        None,
        "1795506737.5",
        true,
    )
    .await
    .unwrap_err();
    assert_eq!(foreign, ServiceError::NotFound);
    let foreign = service::hangup(&fx.state, &fx.tenant, ACTOR, &only, "1795506737.5")
        .await
        .unwrap_err();
    assert_eq!(foreign, ServiceError::NotFound);
    let own = service::hold(
        &fx.state,
        &fx.tenant,
        ACTOR,
        &only,
        None,
        "1795506737.6",
        true,
    )
    .await
    .unwrap_err();
    assert_eq!(code(&own), "call_not_controllable");
    assert!(fake.received().is_empty());
}

/// `consultation.to` come nello storico: un interno del tenant in chiaro,
/// ogni altro numero (anche corto, come `112`) mascherato senza
/// `PersonalData: Lettura`.
#[tokio::test]
async fn consultation_to_masked_like_history() {
    let fx = fixture().await;
    extensions(&fx, &["100", "101"]).await;
    let _fake = attach(&fx);
    for (id, to) in [
        ("1795506737.2", "101"),
        ("1795506737.3", "112"),
        ("1795506737.4", EXTERNAL),
    ] {
        let mut call = handle("acme", id, CallOrigin::Phone);
        call.state = ControlState::Consulting;
        call.held_by = Some("100".to_string());
        call.consultation = Some((to.to_string(), false));
        register(&fx, call);
    }
    let page = PageRequest {
        limit: 50,
        after: None,
    };
    let shown = |visible: bool| {
        let fx = &fx;
        let page = &page;
        async move {
            service::list(&fx.state, &fx.tenant, &CallScope::All, visible, page)
                .await
                .unwrap()
                .items
                .into_iter()
                .map(|c| c.consultation.unwrap().to)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(shown(true).await, ["101", "112", EXTERNAL]);
    let masked = shown(false).await;
    assert_eq!(masked[0], "101");
    assert_ne!(masked[1], "112");
    assert!(!masked[1].contains("112"), "{}", masked[1]);
    assert_ne!(masked[2], EXTERNAL);
    assert!(!masked[2].contains("0699887"), "{}", masked[2]);
    let one = service::get(
        &fx.state,
        &fx.tenant,
        &CallScope::All,
        "1795506737.3",
        false,
    )
    .await
    .unwrap();
    assert_eq!(one.consultation.unwrap().to, masked[1]);
}
