//! Spool delle caselle vocali: elenco, spostamento, cancellazione,
//! rinumerazione e archiviazione, su uno spool finto in una cartella
//! temporanea (stesso layout e stessi file di Asterisk 22.11).

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use std::fs;
use std::path::{Path, PathBuf};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::voicemail::spool::{self, Folder, Mailbox};
use yggdrasil_telephony::voicemail::message_key;

fn txt(origtime: i64, caller: &str, duration: u32) -> String {
    format!(
        ";\n; Message Information file\n;\n[message]\norigmailbox=100\ncontext=tenant-acme\nexten=100\nrdnis=unknown\npriority=1\ncallerchan=PJSIP/200-00000000\ncallerid=\"{caller}\" <200>\norigdate=Wed Nov 25 06:17:55 AM UTC 2026\norigtime={origtime}\ncategory=\nmsg_id={origtime}-00000000\nflag=\nduration={duration}\n"
    )
}

/// Scrive `msgNNNN.txt` e `.wav` come `app_voicemail`; il contenuto del
/// `.wav` è il nome del chiamante, per riconoscere i file dopo le rinumerazioni.
fn put(dir: &Path, index: u32, origtime: i64, caller: &str, duration: u32) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join(format!("msg{index:04}.txt")),
        txt(origtime, caller, duration),
    )
    .unwrap();
    fs::write(dir.join(format!("msg{index:04}.wav")), caller).unwrap();
}

fn mailbox(root: &Path) -> Mailbox {
    Mailbox::new(root, "acme", "100").unwrap()
}

fn inbox(root: &Path) -> PathBuf {
    root.join("tenant-acme/100/INBOX")
}

fn old(root: &Path) -> PathBuf {
    root.join("tenant-acme/100/Old")
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("msg"))
        .collect();
    names.sort();
    names
}

fn id_of(caller: &str, origtime: i64, duration: u32) -> String {
    message_key("100", origtime, &format!("\"{caller}\" <200>"), duration)
}

#[test]
fn lists_inbox_and_old_with_metadata() {
    let root = tempfile::tempdir().unwrap();
    put(&inbox(root.path()), 0, 1_795_587_475, "B", 4);
    put(&inbox(root.path()), 1, 1_795_587_500, "C", 12);
    put(&old(root.path()), 0, 1_795_500_000, "D", 7);
    // Un file di blocco e uno estraneo non sono messaggi.
    fs::write(inbox(root.path()).join(".lock"), "").unwrap();
    fs::write(inbox(root.path()).join("README"), "").unwrap();

    let messages = spool::list(&mailbox(root.path())).unwrap();

    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].folder, Folder::Inbox);
    assert_eq!(messages[0].index, 0);
    assert_eq!(messages[0].caller, "\"B\" <200>");
    assert_eq!(messages[0].duration_s, 4);
    assert_eq!(
        messages[0].origtime,
        mongodb::bson::DateTime::from_millis(1_795_587_475_000)
    );
    assert_eq!(messages[0].id, id_of("B", 1_795_587_475, 4));
    assert_eq!((messages[1].folder, messages[1].index), (Folder::Inbox, 1));
    assert_eq!((messages[2].folder, messages[2].index), (Folder::Old, 0));
    // Casella senza cartelle: nessun messaggio, nessun errore.
    let empty = Mailbox::new(root.path(), "acme", "999").unwrap();
    assert!(spool::list(&empty).unwrap().is_empty());
}

#[test]
fn delete_renumbers_without_gaps() {
    let root = tempfile::tempdir().unwrap();
    for (index, caller) in ["A", "B", "C"].iter().enumerate() {
        put(
            &inbox(root.path()),
            index as u32,
            100 + index as i64,
            caller,
            3,
        );
    }
    let mailbox = mailbox(root.path());

    assert!(spool::delete(&mailbox, &id_of("A", 100, 3)).unwrap());

    assert_eq!(
        names(&inbox(root.path())),
        ["msg0000.txt", "msg0000.wav", "msg0001.txt", "msg0001.wav"]
    );
    assert_eq!(
        fs::read_to_string(inbox(root.path()).join("msg0000.wav")).unwrap(),
        "B"
    );
    assert_eq!(
        fs::read_to_string(inbox(root.path()).join("msg0001.wav")).unwrap(),
        "C"
    );
    assert!(!spool::delete(&mailbox, &id_of("A", 100, 3)).unwrap());
}

#[test]
fn move_to_old_keeps_the_id() {
    let root = tempfile::tempdir().unwrap();
    put(&inbox(root.path()), 0, 100, "A", 3);
    put(&inbox(root.path()), 1, 101, "B", 3);
    put(&old(root.path()), 0, 50, "Z", 3);
    let mailbox = mailbox(root.path());
    let id = id_of("A", 100, 3);

    assert!(spool::move_to(&mailbox, &id, Folder::Old).unwrap());

    let messages = spool::list(&mailbox).unwrap();
    let moved = messages.iter().find(|m| m.id == id).unwrap();
    assert_eq!((moved.folder, moved.index), (Folder::Old, 1));
    // La cartella di partenza è stata rinumerata.
    let remaining = messages
        .iter()
        .find(|m| m.id == id_of("B", 101, 3))
        .unwrap();
    assert_eq!((remaining.folder, remaining.index), (Folder::Inbox, 0));
    let audio = spool::audio_path(&mailbox, &id).unwrap().unwrap();
    assert_eq!(audio, old(root.path()).join("msg0001.wav"));
    assert_eq!(fs::read_to_string(audio).unwrap(), "A");
    // Già nella cartella richiesta: nessun cambiamento.
    assert!(spool::move_to(&mailbox, &id, Folder::Old).unwrap());
    assert!(spool::move_to(&mailbox, &id, Folder::Inbox).unwrap());
    assert_eq!(spool::audio_path(&mailbox, "inesistente").unwrap(), None);
}

#[test]
fn id_survives_renumbering() {
    let root = tempfile::tempdir().unwrap();
    for (index, caller) in ["A", "B", "C"].iter().enumerate() {
        put(
            &inbox(root.path()),
            index as u32,
            100 + index as i64,
            caller,
            3,
        );
    }
    let mailbox = mailbox(root.path());
    let id_c = id_of("C", 102, 3);
    let before = spool::list(&mailbox).unwrap();
    assert_eq!(before.iter().find(|m| m.id == id_c).unwrap().index, 2);

    spool::delete(&mailbox, &id_of("A", 100, 3)).unwrap();

    let after = spool::list(&mailbox).unwrap();
    assert_eq!(after.iter().find(|m| m.id == id_c).unwrap().index, 1);
    let audio = spool::audio_path(&mailbox, &id_c).unwrap().unwrap();
    assert_eq!(fs::read_to_string(audio).unwrap(), "C");
}

/// `app_voicemail` che salva un messaggio: blocco `.lock` come `ast_lock_path`
/// (collegamento fisso di un file univoco), primo indice libero, file scritti,
/// sblocco. Riprodotto qui con il protocollo, senza il codice del server.
fn asterisk_saves(dir: &Path, caller: &str, origtime: i64) {
    let unique = dir.join(format!(".lock-sim-{caller}"));
    fs::write(&unique, "").unwrap();
    let lock = dir.join(".lock");
    while fs::hard_link(&unique, &lock).is_err() {
        std::thread::yield_now();
    }
    fs::remove_file(&unique).unwrap();
    let mut index = 0;
    while dir.join(format!("msg{index:04}.txt")).exists()
        || dir.join(format!("msg{index:04}.wav")).exists()
    {
        index += 1;
    }
    // Il `.wav` per primo e il `.txt` per ultimo, come lascia Asterisk.
    fs::write(dir.join(format!("msg{index:04}.wav")), caller).unwrap();
    std::thread::yield_now();
    fs::write(
        dir.join(format!("msg{index:04}.txt")),
        txt(origtime, caller, 3),
    )
    .unwrap();
    fs::remove_file(&lock).unwrap();
}

#[test]
fn concurrent_delete_and_new_message_do_not_overwrite() {
    const NEW: usize = 40;
    let root = tempfile::tempdir().unwrap();
    let dir = inbox(root.path());
    for index in 0..10 {
        put(
            &dir,
            index,
            1000 + i64::from(index),
            &format!("old{index}"),
            3,
        );
    }
    let mailbox = mailbox(root.path());

    let writer = {
        let dir = dir.clone();
        std::thread::spawn(move || {
            for n in 0..NEW {
                asterisk_saves(&dir, &format!("new{n}"), 2000 + n as i64);
            }
        })
    };
    // Il pannello cancella i messaggi di testa mentre ne arrivano di nuovi.
    let mut deleted = 0;
    for index in 0..10 {
        let id = id_of(&format!("old{index}"), 1000 + i64::from(index), 3);
        assert!(spool::delete(&mailbox, &id).unwrap());
        deleted += 1;
    }
    writer.join().unwrap();

    let messages = spool::list(&mailbox).unwrap();
    assert_eq!(messages.len(), NEW + 10 - deleted);
    // Nessun buco e nessun file perso: gli indici sono 0..n e ogni nuovo
    // messaggio c'è una volta sola, con il suo audio.
    let indexes: Vec<u32> = messages.iter().map(|m| m.index).collect();
    assert_eq!(indexes, (0..messages.len() as u32).collect::<Vec<_>>());
    for n in 0..NEW {
        let id = id_of(&format!("new{n}"), 2000 + n as i64, 3);
        let found: Vec<_> = messages.iter().filter(|m| m.id == id).collect();
        assert_eq!(found.len(), 1, "messaggio new{n}");
        let audio = spool::audio_path(&mailbox, &id).unwrap().unwrap();
        assert_eq!(fs::read_to_string(audio).unwrap(), format!("new{n}"));
    }
    assert!(!dir.join(".lock").exists());
}

#[test]
fn archiving_moves_the_box_to_deleted_and_never_removes_it() {
    let root = tempfile::tempdir().unwrap();
    put(&inbox(root.path()), 0, 100, "A", 3);
    let mailbox = mailbox(root.path());

    let target = spool::archive_box(&mailbox).unwrap().unwrap();

    assert!(!root.path().join("tenant-acme/100").exists());
    assert!(target.starts_with(root.path().join("tenant-acme/deleted")));
    assert!(
        target
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("100-")
    );
    assert_eq!(
        fs::read_to_string(target.join("INBOX/msg0000.wav")).unwrap(),
        "A"
    );
    // Casella assente: niente da fare.
    assert_eq!(spool::archive_box(&mailbox).unwrap(), None);
}

async fn setup_tenant_with_user_role(
    state: &AppState,
    tenant_slug: &str,
    user_id: &str,
    module: Module,
    level: Level,
) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant_slug.to_string(),
            display_name: tenant_slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module, level }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec!["test-role".to_string()])
        .await
        .unwrap();
}

async fn login_session_cookie(state: &AppState, tenant_slug: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    common::ensure_user(&tenant_db, user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &tenant_db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
        ),
    );
    use axum::response::IntoResponse;
    let response = jar.into_response();
    response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn test_router(state: AppState) -> Router {
    yggdrasil_server::api_v1::router(state)
}

#[tokio::test]
async fn deleting_the_extension_archives_the_box() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);
    let spool_root = yggdrasil_asterisk_supervisor::voicemail_spool_dir(tmp.path());
    put(&inbox(&spool_root), 0, 100, "A", 3);
    put(&old(&spool_root), 0, 90, "B", 3);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();
    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(!spool_root.join("tenant-acme/100").exists());
    let archived: Vec<PathBuf> = fs::read_dir(spool_root.join("tenant-acme/deleted"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(archived.len(), 1);
    assert_eq!(
        fs::read_to_string(archived[0].join("INBOX/msg0000.wav")).unwrap(),
        "A"
    );
    assert_eq!(
        fs::read_to_string(archived[0].join("Old/msg0000.wav")).unwrap(),
        "B"
    );
}
