//! Servizio della Web CTI (Fase 4, pezzo 11, Task 2, spec §9, §13 e §14):
//! interno dell'utente e momento del legame, panoramica, chiamate proprie,
//! storico personale dal legame, segreteria e rubriche. MongoDB è reale
//! (sotto `flock`), lo spool delle caselle è una cartella temporanea.

use crate::call_control_service::{extensions, handle, register};
use crate::users_service::{Fx, add_user, fixture};

use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::path::Path;
use yggdrasil_acl::Level;
use yggdrasil_server::calls::CallOrigin;
use yggdrasil_server::events::bus::SnapshotChange;
use yggdrasil_server::services::cti::{
    self, ContactSource, CtiCallState, CtiDirection, HistoryQuery, Period,
};
use yggdrasil_server::services::{ServiceError, voicemail};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::contacts::{
    ContactFields, ContactNumber, ContactStore, NumberType, link_user,
};
use yggdrasil_telephony::extension::EXTENSIONS_COLLECTION;
use yggdrasil_telephony::provisioning::directory::{DirectorySettings, store};
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};

const HOUR_MS: i64 = 3_600_000;

/// Interni dati e un utente legato al primo; restituisce l'id dell'utente.
async fn linked_user(fx: &Fx, numbers: &[&str]) -> String {
    extensions(fx, numbers).await;
    let user = add_user(fx, "mario", &[]).await;
    link_user(&fx.tenant.db, numbers[0], Some(&user))
        .await
        .unwrap();
    user
}

async fn own(fx: &Fx, user: &str) -> cti::OwnExtension {
    cti::own_extension(&fx.tenant, user)
        .await
        .unwrap()
        .expect("interno legato")
}

async fn raw_extension(fx: &Fx, number: &str) -> Document {
    fx.tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .find_one(doc! {"_id": number})
        .await
        .unwrap()
        .unwrap()
}

fn party(kind: PartyKind, number: &str) -> Party {
    Party {
        kind,
        number: number.to_string(),
        name: None,
        e164: None,
        country: None,
        contact: None,
    }
}

/// Record con le parti e gli interni coinvolti dati.
fn record(
    id: &str,
    started_ms: i64,
    caller: Party,
    callee: Party,
    direction: Direction,
    involved: &[&str],
) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: None,
        ended_at: DateTime::from_millis(started_ms + 10_000),
        total_ms: 10_000,
        talk_ms: 4_000,
        direction,
        caller,
        callee,
        outcome: OutcomeKind::Answered,
        answered_by: None,
        incomplete: false,
        steps: vec![],
        search_numbers: vec![],
        search_extensions: involved.iter().map(ToString::to_string).collect(),
    }
}

fn internal(id: &str, started_ms: i64, from: &str, to: &str) -> CdrRecord {
    record(
        id,
        started_ms,
        party(PartyKind::Extension, from),
        party(PartyKind::Extension, to),
        Direction::Internal,
        &[from, to],
    )
}

fn external_in(id: &str, started_ms: i64, number: &str, to: &str) -> CdrRecord {
    let mut external = party(PartyKind::External, number);
    external.e164 = Some(number.to_string());
    let mut r = record(
        id,
        started_ms,
        external,
        party(PartyKind::Extension, to),
        Direction::Inbound,
        &[to],
    );
    r.search_numbers = vec![number.to_string()];
    r
}

fn query() -> HistoryQuery {
    HistoryQuery {
        period: Period::All,
        direction: None,
        outcome: None,
        search: String::new(),
        after: None,
    }
}

fn ids(page: &yggdrasil_server::services::page::Page<cti::CtiHistoryRow>) -> Vec<&str> {
    page.items.iter().map(|row| row.id.as_str()).collect()
}

fn now_ms() -> i64 {
    DateTime::now().timestamp_millis()
}

/// Mette una chiamata nell'istantanea di `acme` con i campi che la pagina
/// legge (`started_at` e `answered_at` in RFC 3339).
fn snapshot(fx: &Fx, call: Value) {
    let id = call["id"].as_str().unwrap().to_string();
    fx.state.services.events().update_snapshot(
        "acme",
        SnapshotChange::OpenCall {
            id,
            full: call.clone(),
            masked: call,
        },
    );
}

fn rfc3339(ms: i64) -> String {
    DateTime::from_millis(ms).try_to_rfc3339_string().unwrap()
}

fn live_call(id: &str, caller: (&str, &str), callee: (&str, &str), started_ms: i64) -> Value {
    json!({
        "id": id,
        "caller": {"kind": caller.0, "number": caller.1, "name": null},
        "callee": {"kind": callee.0, "number": callee.1, "name": "Anna"},
        "answered_by": null,
        "started_at": rfc3339(started_ms),
        "answered_at": null,
    })
}

// ------------------------------------------------ interno e legame ----

#[tokio::test]
async fn own_extension_and_link_time() {
    let fx = fixture().await;
    extensions(&fx, &["100", "101"]).await;
    let user = add_user(&fx, "mario", &[]).await;
    // Senza legame: nessun interno.
    assert!(
        cti::own_extension(&fx.tenant, &user)
            .await
            .unwrap()
            .is_none()
    );

    link_user(&fx.tenant.db, "100", Some(&user)).await.unwrap();
    let first = own(&fx, &user).await;
    assert_eq!(first.number, "100");
    assert_eq!(first.name, "Interno 100");
    let linked = first.linked_at.expect("user_linked_at scritto");
    assert!(now_ms() - linked.timestamp_millis() < 60_000);

    // Rifare lo stesso legame non lo rinnova (Ruling P6).
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    link_user(&fx.tenant.db, "100", Some(&user)).await.unwrap();
    assert_eq!(own(&fx, &user).await.linked_at, Some(linked));

    // Slegare lo toglie, anche dal documento.
    link_user(&fx.tenant.db, "100", None).await.unwrap();
    assert!(
        cti::own_extension(&fx.tenant, &user)
            .await
            .unwrap()
            .is_none()
    );
    let raw = raw_extension(&fx, "100").await;
    assert!(!raw.contains_key("user_id"));
    assert!(!raw.contains_key("user_linked_at"));

    // Rilegare lo rinnova.
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    link_user(&fx.tenant.db, "100", Some(&user)).await.unwrap();
    let again = own(&fx, &user).await.linked_at.unwrap();
    assert!(again > linked);

    // Un altro utente sullo stesso interno resta rifiutato e il legame non cambia.
    let other = add_user(&fx, "anna", &[]).await;
    assert!(link_user(&fx.tenant.db, "100", Some(&other)).await.is_err());
    assert_eq!(own(&fx, &user).await.linked_at, Some(again));
}

#[tokio::test]
async fn overview_with_and_without_extension() {
    let fx = fixture().await;
    extensions(&fx, &["100", "101"]).await;
    let user = add_user(&fx, "mario", &[]).await;

    let empty = cti::overview(&fx.state, &fx.tenant, &user).await.unwrap();
    assert!(empty.extension.is_none());
    assert!(empty.state.is_none());
    assert!(!empty.available);
    assert!(empty.presence.is_none());
    assert!(empty.calls.is_empty());
    assert_eq!(empty.voicemail_new, 0);

    link_user(&fx.tenant.db, "100", Some(&user)).await.unwrap();
    register(&fx, handle("acme", "c-own", CallOrigin::Phone));
    snapshot(
        &fx,
        live_call(
            "c-own",
            ("extension", "100"),
            ("extension", "101"),
            now_ms(),
        ),
    );
    let full = cti::overview(&fx.state, &fx.tenant, &user).await.unwrap();
    assert_eq!(full.extension.as_ref().unwrap().number, "100");
    let presence = full.presence.expect("presenza del proprio interno");
    assert_eq!(presence.extension, "100");
    assert_eq!(full.calls.len(), 1);
    // Senza casella: nessun messaggio nuovo.
    assert_eq!(full.voicemail_new, 0);
}

// ------------------------------------------------------- chiamate ----

#[tokio::test]
async fn own_calls_only_own() {
    let fx = fixture().await;
    linked_user(&fx, &["100", "101", "102"]).await;
    let t = now_ms();

    // Registrata e di A (100 -> 101).
    register(&fx, handle("acme", "c-a", CallOrigin::Phone));
    snapshot(
        &fx,
        live_call("c-a", ("extension", "100"), ("extension", "101"), t - 3_000),
    );
    // Fra B e C: né registrata né di A.
    snapshot(
        &fx,
        live_call(
            "c-bc",
            ("extension", "101"),
            ("extension", "102"),
            t - 2_000,
        ),
    );
    // Ripiego `Dial()` di A: nell'istantanea, non nel controllo.
    snapshot(
        &fx,
        live_call(
            "c-fb",
            ("external", "0699887756"),
            ("extension", "100"),
            t - 1_000,
        ),
    );
    // Registrata fra B e C, ma messa in attesa da A: di A per il registro.
    let mut held = handle("acme", "c-held", CallOrigin::Phone);
    held.held_by = Some("100".to_string());
    register(&fx, held);
    snapshot(
        &fx,
        live_call(
            "c-held",
            ("extension", "101"),
            ("extension", "102"),
            t - 500,
        ),
    );
    // Registrata fra B e C, non di A.
    register(&fx, handle("acme", "c-bc2", CallOrigin::Phone));
    snapshot(
        &fx,
        live_call("c-bc2", ("extension", "102"), ("extension", "101"), t),
    );

    let calls = cti::own_calls(&fx.state, &fx.tenant, "100").await.unwrap();
    let seen: Vec<(&str, bool)> = calls
        .iter()
        .map(|call| (call.id.as_str(), call.controllable))
        .collect();
    assert_eq!(
        seen,
        [("c-a", true), ("c-fb", false), ("c-held", true)],
        "ordine per inizio"
    );
    assert_eq!(calls[0].direction, CtiDirection::Out);
    assert_eq!(calls[0].other.number.as_deref(), Some("101"));
    assert_eq!(calls[1].direction, CtiDirection::In);
    assert_eq!(calls[1].other.number.as_deref(), Some("0699887756"));
    assert_eq!(calls[1].state, CtiCallState::Ringing);
    assert!(calls[2].held_by_me);
    assert_eq!(calls[2].state, CtiCallState::Held);
    // Il chiamante degli altri non vede nulla di A.
    assert!(
        cti::own_calls(&fx.state, &fx.tenant, "105")
            .await
            .unwrap()
            .is_empty()
    );
}

// --------------------------------------------------------- storico ----

#[tokio::test]
async fn history_only_own_since_link() {
    let fx = fixture().await;
    let user = linked_user(&fx, &["100", "101", "102"]).await;
    let a = own(&fx, &user).await;
    let t = now_ms();
    let db = &fx.tenant.db;
    // Prima del legame: di A, ma di chi aveva l'interno prima.
    insert_record(db, &internal("a-before", t - 3 * HOUR_MS, "100", "101"))
        .await
        .unwrap();
    // Dopo il legame: di A, di B e C, e di un gruppo che ha fatto squillare A.
    insert_record(db, &internal("a-after", t + 60_000, "101", "100"))
        .await
        .unwrap();
    insert_record(db, &internal("b-after", t + 61_000, "101", "102"))
        .await
        .unwrap();
    let mut group = external_in("group", t + 62_000, "+390612345678", "600");
    group.search_extensions = vec!["600".to_string(), "100".to_string(), "101".to_string()];
    group.outcome = OutcomeKind::NoAnswer;
    insert_record(db, &group).await.unwrap();

    let page = cti::history(&fx.state, &fx.tenant, &a, query())
        .await
        .unwrap();
    assert_eq!(ids(&page), ["group", "a-after"]);
    // Il gruppo: chiamata in ingresso dall'esterno, richiamabile.
    assert_eq!(page.items[0].direction_for_me, CtiDirection::In);
    assert_eq!(page.items[0].dialable.as_deref(), Some("+390612345678"));
    assert_eq!(page.items[0].talk_s, 4);
    // a-after: chi chiama è B, l'altra parte è 101.
    assert_eq!(page.items[1].other.number.as_deref(), Some("101"));
    assert_eq!(page.items[1].dialable.as_deref(), Some("101"));

    // Filtri.
    let outcome = cti::history(
        &fx.state,
        &fx.tenant,
        &a,
        HistoryQuery {
            outcome: Some(OutcomeKind::NoAnswer),
            ..query()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&outcome), ["group"]);
    let direction = cti::history(
        &fx.state,
        &fx.tenant,
        &a,
        HistoryQuery {
            direction: Some(Direction::Internal),
            ..query()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&direction), ["a-after"]);

    // Il periodo non allarga oltre il legame.
    let week = cti::history(
        &fx.state,
        &fx.tenant,
        &a,
        HistoryQuery {
            period: Period::Days7,
            ..query()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&week), ["group", "a-after"]);

    // 26 record: 25 e `next`, poi 1. Aggiunti a quelli di A dopo il legame:
    // 24 più i 2 di prima.
    for i in 0..24 {
        insert_record(
            db,
            &internal(
                &format!("p{i:02}"),
                t + 70_000 + i64::from(i) * 1_000,
                "100",
                "101",
            ),
        )
        .await
        .unwrap();
    }
    let first = cti::history(&fx.state, &fx.tenant, &a, query())
        .await
        .unwrap();
    assert_eq!(first.items.len(), 25);
    let next = first.next_after.clone().expect("c'è un'altra pagina");
    let second = cti::history(
        &fx.state,
        &fx.tenant,
        &a,
        HistoryQuery {
            after: Some(next),
            ..query()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&second), ["a-after"]);
    assert!(second.next_after.is_none());
}

#[tokio::test]
async fn history_search_stays_on_own_extension() {
    let fx = fixture().await;
    let user = linked_user(&fx, &["100", "101", "102", "103"]).await;
    let a = own(&fx, &user).await;
    let t = now_ms() + 60_000;
    let db = &fx.tenant.db;
    insert_record(db, &internal("a-b", t, "100", "101"))
        .await
        .unwrap();
    // Fra B e C: mai di A, qualunque cosa si cerchi.
    insert_record(db, &internal("b-c", t + 1_000, "101", "102"))
        .await
        .unwrap();
    // Un esterno che chiama C.
    insert_record(db, &external_in("x-c", t + 2_000, "+390612345678", "102"))
        .await
        .unwrap();
    // Un esterno che chiama A.
    insert_record(db, &external_in("x-a", t + 3_000, "+390698765432", "100"))
        .await
        .unwrap();

    let search = |text: &str| HistoryQuery {
        search: text.to_string(),
        ..query()
    };
    // Il numero di B: solo la chiamata di A con B, non quella fra B e C.
    let by_b = cti::history(&fx.state, &fx.tenant, &a, search("101"))
        .await
        .unwrap();
    assert_eq!(ids(&by_b), ["a-b"]);
    // Il numero di C: A non ha mai parlato con C.
    let by_c = cti::history(&fx.state, &fx.tenant, &a, search("102"))
        .await
        .unwrap();
    assert!(by_c.items.is_empty());
    // Il numero esterno di una chiamata di C.
    let by_external = cti::history(&fx.state, &fx.tenant, &a, search("+390612345678"))
        .await
        .unwrap();
    assert!(by_external.items.is_empty());
    // Il numero esterno di una chiamata di A si trova.
    let own_external = cti::history(&fx.state, &fx.tenant, &a, search("+390698765432"))
        .await
        .unwrap();
    assert_eq!(ids(&own_external), ["x-a"]);
    // Senza ricerca: solo le due di A.
    let all = cti::history(&fx.state, &fx.tenant, &a, query())
        .await
        .unwrap();
    assert_eq!(ids(&all), ["x-a", "a-b"]);
}

/// Senza `PersonalData: Lettura` i numeri esterni delle altre pagine sono
/// censurati; nella Web CTI quelli del proprio storico sono in chiaro.
#[tokio::test]
async fn numbers_clear_in_own_history() {
    let fx = fixture().await;
    let user = linked_user(&fx, &["100"]).await;
    let a = own(&fx, &user).await;
    let t = now_ms() + 60_000;
    let mut outgoing = record(
        "out",
        t,
        party(PartyKind::Extension, "100"),
        party(PartyKind::External, "0699887756"),
        Direction::Outbound,
        &["100"],
    );
    outgoing.callee.name = Some("Rossi".to_string());
    outgoing.search_numbers = vec!["0699887756".to_string()];
    insert_record(&fx.tenant.db, &outgoing).await.unwrap();

    let page = cti::history(&fx.state, &fx.tenant, &a, query())
        .await
        .unwrap();
    let row = &page.items[0];
    assert_eq!(row.direction_for_me, CtiDirection::Out);
    // Il numero è nella forma mostrata dallo storico (in chiaro, con il prefisso).
    assert_eq!(row.other.number.as_deref(), Some("+39 0699887756"));
    assert_eq!(row.other.name.as_deref(), Some("Rossi"));
    assert_eq!(row.dialable.as_deref(), Some("+390699887756"));
    // La ricerca per il numero esterno funziona senza `PersonalData`.
    let found = cti::history(
        &fx.state,
        &fx.tenant,
        &a,
        HistoryQuery {
            search: "0699887756".to_string(),
            ..query()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&found), ["out"]);
}

// ------------------------------------------------------- segreteria ----

fn spool(fx: &Fx) -> std::path::PathBuf {
    yggdrasil_asterisk_supervisor::voicemail_spool_dir(&fx.state.asterisk_data_dir)
}

fn put_message(spool: &Path, number: &str, folder: &str, index: u32, origtime: i64, caller: &str) {
    let dir = spool.join("tenant-acme").join(number).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncallerid={caller}\norigtime={origtime}\nduration=12\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.wav")),
        b"RIFF0123456789abcdef",
    )
    .unwrap();
}

async fn enable_box(fx: &Fx, number: &str, enabled: bool) {
    let mailbox = VoicemailBox {
        enabled,
        pin: Secret::new("4321"),
        ..VoicemailBox::new(number)
    };
    set_box(&fx.tenant.db, &mailbox).await.unwrap();
}

#[tokio::test]
async fn voicemail_view_mark_delete() {
    let fx = fixture().await;
    let user = linked_user(&fx, &["100", "101"]).await;
    let spool = spool(&fx);
    enable_box(&fx, "100", true).await;
    enable_box(&fx, "101", true).await;
    // Un vecchio, due nuovi (uno da un esterno, uno da un interno).
    put_message(
        &spool,
        "100",
        "Old",
        0,
        1_700_000_000,
        "\"Rossi\" <+390612345678>",
    );
    put_message(&spool, "100", "INBOX", 0, 1_700_000_100, "<101>");
    put_message(
        &spool,
        "100",
        "INBOX",
        1,
        1_700_000_200,
        "\"Verdi\" <+390611111111>",
    );
    // Un messaggio dell'altra casella.
    put_message(&spool, "101", "INBOX", 0, 1_700_000_300, "<100>");

    let view = cti::voicemail_view(&fx.state, &fx.tenant, "100")
        .await
        .unwrap();
    assert!(view.enabled);
    assert_eq!(view.messages.len(), 3);
    // I nuovi prima.
    let order: Vec<bool> = view.messages.iter().map(|m| m.new).collect();
    assert_eq!(order, [true, true, false]);
    let external = view
        .messages
        .iter()
        .find(|m| m.duration_s == 12 && m.received_ms == 1_700_000_200_000)
        .unwrap();
    let caller = external.caller.as_ref().unwrap();
    assert_eq!(caller.kind, "external");
    assert_eq!(caller.number.as_deref(), Some("+39 0611111111"));
    assert_eq!(caller.name.as_deref(), Some("Verdi"));
    assert_eq!(external.dialable.as_deref(), Some("+390611111111"));
    let from_extension = view
        .messages
        .iter()
        .find(|m| m.received_ms == 1_700_000_100_000)
        .unwrap();
    assert_eq!(from_extension.caller.as_ref().unwrap().kind, "extension");

    // La panoramica conta i nuovi.
    let overview = cti::overview(&fx.state, &fx.tenant, &user).await.unwrap();
    assert_eq!(overview.voicemail_new, 2);

    // Segna letto, poi di nuovo nuovo.
    let id = external.id.clone();
    cti::voicemail_mark(&fx.state, &fx.tenant, "100", &id, true)
        .await
        .unwrap();
    let after = cti::voicemail_view(&fx.state, &fx.tenant, "100")
        .await
        .unwrap();
    assert_eq!(after.messages.iter().filter(|m| m.new).count(), 1);
    assert!(!after.messages.iter().find(|m| m.id == id).unwrap().new);
    cti::voicemail_mark(&fx.state, &fx.tenant, "100", &id, false)
        .await
        .unwrap();
    let back = cti::voicemail_view(&fx.state, &fx.tenant, "100")
        .await
        .unwrap();
    assert!(back.messages.iter().find(|m| m.id == id).unwrap().new);

    // Cancella.
    cti::voicemail_delete(&fx.state, &fx.tenant, "100", &id)
        .await
        .unwrap();
    let left = cti::voicemail_view(&fx.state, &fx.tenant, "100")
        .await
        .unwrap();
    assert_eq!(left.messages.len(), 2);
    assert!(left.messages.iter().all(|m| m.id != id));
    assert!(matches!(
        cti::voicemail_delete(&fx.state, &fx.tenant, "100", &id).await,
        Err(ServiceError::NotFound)
    ));

    // L'id di un'altra casella è come un id assente: nulla cambia.
    let foreign = voicemail::messages(&fx.state, &fx.tenant, "101", true)
        .await
        .unwrap()
        .remove(0)
        .id;
    for result in [
        cti::voicemail_mark(&fx.state, &fx.tenant, "100", &foreign, true).await,
        cti::voicemail_delete(&fx.state, &fx.tenant, "100", &foreign).await,
    ] {
        assert!(matches!(result, Err(ServiceError::NotFound)));
    }
    assert_eq!(
        voicemail::messages(&fx.state, &fx.tenant, "101", true)
            .await
            .unwrap()
            .len(),
        1
    );

    // Id malformati: NotFound senza leggere il disco. Si prova togliendo lo
    // spool: se il servizio lo leggesse, la risposta sarebbe un'altra.
    std::fs::remove_dir_all(&spool).unwrap();
    for bad in ["../x", "", &"a".repeat(10_000), "a/b", "x y"] {
        assert!(matches!(
            cti::voicemail_mark(&fx.state, &fx.tenant, "100", bad, true).await,
            Err(ServiceError::NotFound)
        ));
        assert!(matches!(
            cti::voicemail_delete(&fx.state, &fx.tenant, "100", bad).await,
            Err(ServiceError::NotFound)
        ));
    }
}

#[tokio::test]
async fn voicemail_disabled_or_missing() {
    let fx = fixture().await;
    linked_user(&fx, &["100", "101"]).await;
    // Nessuna casella.
    let missing = cti::voicemail_view(&fx.state, &fx.tenant, "100")
        .await
        .unwrap();
    assert!(!missing.enabled);
    assert!(missing.messages.is_empty());
    // Casella spenta, anche con messaggi nello spool.
    enable_box(&fx, "101", false).await;
    put_message(&spool(&fx), "101", "INBOX", 0, 1_700_000_000, "<100>");
    let off = cti::voicemail_view(&fx.state, &fx.tenant, "101")
        .await
        .unwrap();
    assert!(!off.enabled);
    assert!(off.messages.is_empty());
}

// ---------------------------------------------------------- contatti ----

fn contact(first: &str, number: &str, email: &str, notes: &str) -> ContactFields {
    ContactFields {
        first_name: first.to_string(),
        last_name: "Rossi".to_string(),
        email: email.to_string(),
        notes: notes.to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    }
}

async fn directory(fx: &Fx, enabled: bool, shared: bool) {
    store::save_directory_settings(
        &fx.tenant.db,
        &DirectorySettings {
            enabled,
            shared,
            ..DirectorySettings::default()
        },
        "amministratore",
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn contacts_shared_availability() {
    let fx = fixture().await;
    let user = linked_user(&fx, &["100"]).await;
    ContactStore::shared(&fx.tenant.db)
        .create(
            contact("Luca", "0612345678", "luca@example.com", "nota"),
            "admin",
            "IT",
        )
        .await
        .unwrap();
    let read = |level: Level| {
        cti::contacts(
            &fx.state,
            &fx.tenant,
            &user,
            level,
            ContactSource::Shared,
            "",
            None,
        )
    };

    // Senza `Contacts` e con la directory spenta: non disponibile, nulla letto.
    let off = read(Level::Nessuno).await.unwrap();
    assert!(!off.available);
    assert!(off.items.is_empty());
    assert!(off.next_after.is_none());
    // Accesa ma senza `shared`: ancora no.
    directory(&fx, true, false).await;
    assert!(!read(Level::Nessuno).await.unwrap().available);
    // Accesa con `shared`: la rubrica, senza email e note.
    directory(&fx, true, true).await;
    let shared = read(Level::Nessuno).await.unwrap();
    assert!(shared.available);
    assert_eq!(shared.items.len(), 1);
    assert_eq!(shared.items[0].first_name, "Luca");
    assert!(shared.items[0].email.is_empty());
    assert!(shared.items[0].notes.is_empty());
    // `Contacts: Elenco` con la directory spenta: disponibile, ancora senza email.
    directory(&fx, false, false).await;
    let listed = read(Level::Elenco).await.unwrap();
    assert!(listed.available);
    assert_eq!(listed.items.len(), 1);
    assert!(listed.items[0].email.is_empty());
    // `Lettura`: anche email e note.
    let full = read(Level::Lettura).await.unwrap();
    assert_eq!(full.items[0].email, "luca@example.com");
    assert_eq!(full.items[0].notes, "nota");
}

#[tokio::test]
async fn contacts_personal_only_own() {
    let fx = fixture().await;
    let user = linked_user(&fx, &["100"]).await;
    let other = add_user(&fx, "anna", &[]).await;
    ContactStore::personal(&fx.tenant.db, &user)
        .create(contact("Mio", "0611111111", "", ""), &user, "IT")
        .await
        .unwrap();
    ContactStore::personal(&fx.tenant.db, &other)
        .create(contact("Altrui", "0622222222", "", ""), &other, "IT")
        .await
        .unwrap();
    // Anche un contatto della rubrica aziendale non entra fra i personali.
    ContactStore::shared(&fx.tenant.db)
        .create(contact("Azienda", "0633333333", "", ""), "admin", "IT")
        .await
        .unwrap();

    let mine = cti::contacts(
        &fx.state,
        &fx.tenant,
        &user,
        Level::Nessuno,
        ContactSource::Personal,
        "",
        None,
    )
    .await
    .unwrap();
    assert!(mine.available);
    let names: Vec<&str> = mine.items.iter().map(|c| c.first_name.as_str()).collect();
    assert_eq!(names, ["Mio"]);
    // La ricerca non esce dai propri.
    let search = cti::contacts(
        &fx.state,
        &fx.tenant,
        &user,
        Level::Nessuno,
        ContactSource::Personal,
        "Altrui",
        None,
    )
    .await
    .unwrap();
    assert!(search.items.is_empty());
}
