//! Database degli script nel protocollo 2 (Fase 5, pezzo 6, spec
//! `2026-12-19-phase5-db-design.md` §15). Il Task 2 fissa la versione: un
//! `init` della versione 1 si rifiuta con l'errore `sandbox`, e una cornice
//! `db_reply` che nessuno ha chiesto è un errore di protocollo. La libreria
//! `db` dei due linguaggi arriva con il Task 3.

use std::io::Write;

use yggdrasil_sandbox::frame;
use yggdrasil_sandbox::proto::{ChildMsg, DbReplyError, ErrorKind, Mode, ServerMsg};

use crate::{Child, init, show, spawn};

/// Codice d'uscita di `muspell` per un protocollo violato.
const EXIT_PROTOCOL: i32 = 4;

/// Manda una cornice qualunque (anche di un'altra versione del protocollo).
fn send_raw(child: &mut Child, value: &serde_json::Value) {
    let bytes = frame::encode(value).expect("cornice");
    let stdin = child.stdin.as_mut().expect("stdin aperto");
    stdin.write_all(&bytes).expect("scrittura");
    stdin.flush().expect("flush");
}

fn assert_sandbox_error(msgs: &[ChildMsg]) {
    assert!(
        matches!(
            msgs,
            [ChildMsg::Error {
                kind: ErrorKind::Sandbox,
                ..
            }]
        ),
        "{}",
        show(msgs)
    );
}

#[test]
fn init_v1_is_rejected() {
    // Forma della versione 2 con `v` 1.
    let mut old = init(Mode::Run, "function main() { return {}; }");
    old.v = 1;
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(old.clone()));
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_sandbox_error(&msgs);
    assert_eq!(exit.code, Some(EXIT_PROTOCOL), "{exit:?}");

    // `init` come lo manda un server della versione 1: senza `db_grants` né
    // `limits.max_db`.
    let mut value = serde_json::to_value(ServerMsg::Init(old)).expect("json");
    value.as_object_mut().expect("oggetto").remove("db_grants");
    value["limits"]
        .as_object_mut()
        .expect("oggetto")
        .remove("max_db");
    let mut child = spawn(&["run"]);
    send_raw(&mut child, &value);
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_sandbox_error(&msgs);
    assert_eq!(exit.code, Some(EXIT_PROTOCOL), "{exit:?}");
}

/// Fino alla libreria `db` (Task 3) nessuna richiesta aspetta un
/// `db_reply`: una cornice `db_reply` al posto della risposta `http` è un
/// protocollo violato.
#[test]
fn unexpected_db_reply_is_protocol_error() {
    let code = r#"function main() {
      http.request({ url: "https://crm.example.com/" });
      return {};
    }"#;
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init(Mode::Run, code)));
    crate::assert_ready(child.recv().as_ref());
    let Some(ChildMsg::Http { id, .. }) = child.recv() else {
        panic!("atteso http");
    };
    child.send(&ServerMsg::DbReply {
        id,
        ok: None,
        err: Some(DbReplyError {
            code: "not_granted".to_owned(),
            message: None,
            sqlstate: None,
            index: None,
        }),
    });
    let msgs = child.recv_all();
    let exit = child.finish();
    assert!(msgs.is_empty(), "{}", show(&msgs));
    assert_eq!(exit.code, Some(EXIT_PROTOCOL), "{exit:?}");
}
