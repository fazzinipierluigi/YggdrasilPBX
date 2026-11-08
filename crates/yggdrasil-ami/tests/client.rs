//! Client AMI contro un server TCP finto che parla come Asterisk 22: banner,
//! `Login`, azioni `DBGet`, `DBPut`, `DBDel`, `DBGetTree` con le risposte e
//! gli eventi di lista che Asterisk invia, `Logoff`.

use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use yggdrasil_ami::{AmiClient, AmiError};

type Message = Vec<(String, String)>;

fn field<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
    message
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Challenge fisso del server finto.
const CHALLENGE: &str = "595791619";

fn expected_key(secret: &str) -> String {
    use md5::Digest;
    md5::Md5::digest(format!("{CHALLENGE}{secret}").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Risposta del server finto a un'azione (dopo il login).
type Handler = Arc<dyn Fn(&Message, &str) -> String + Send + Sync>;

/// Avvia il server finto: per ogni connessione invia il banner, controlla
/// le credenziali (`ygg`/`segreta`) e risponde alle azioni con `handler`.
/// Ogni messaggio ricevuto (login compreso) è registrato in `received`.
async fn start_server(handler: Handler) -> (String, Arc<Mutex<Vec<Message>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = received.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let handler = handler.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                write
                    .write_all(b"Asterisk Call Manager/11.0.0\r\n")
                    .await
                    .unwrap();
                let mut message: Message = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim_end_matches('\r').to_string();
                    if !line.is_empty() {
                        let (key, value) = line.split_once(':').unwrap_or((&line, ""));
                        message.push((key.to_string(), value.trim_start().to_string()));
                        continue;
                    }
                    let current = std::mem::take(&mut message);
                    log.lock().unwrap().push(current.clone());
                    let id = field(&current, "ActionID").unwrap_or("").to_string();
                    let action = field(&current, "Action").unwrap_or("").to_string();
                    let reply = if action.eq_ignore_ascii_case("Challenge") {
                        format!(
                            "Response: Success\r\nActionID: {id}\r\nChallenge: {CHALLENGE}\r\n\r\n"
                        )
                    } else if action.eq_ignore_ascii_case("Login") {
                        // Solo il login MD5 sul challenge, come lo calcola
                        // Asterisk: md5(challenge + secret) in esadecimale.
                        if field(&current, "Username") == Some("ygg")
                            && field(&current, "AuthType") == Some("MD5")
                            && field(&current, "Key") == Some(expected_key("segreta").as_str())
                        {
                            format!(
                                "Response: Success\r\nActionID: {id}\r\nMessage: Authentication accepted\r\n\r\n"
                            )
                        } else {
                            format!(
                                "Response: Error\r\nActionID: {id}\r\nMessage: Authentication failed\r\n\r\n"
                            )
                        }
                    } else if action.eq_ignore_ascii_case("Logoff") {
                        let _ = write
                            .write_all(
                                format!(
                                    "Response: Goodbye\r\nActionID: {id}\r\nMessage: Thanks for all the fish.\r\n\r\n"
                                )
                                .as_bytes(),
                            )
                            .await;
                        return;
                    } else {
                        handler(&current, &id)
                    };
                    if write.write_all(reply.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (addr, received)
}

fn client(addr: &str) -> AmiClient {
    AmiClient::new(addr, "ygg", "segreta")
}

fn not_found(id: &str) -> String {
    format!("Response: Error\r\nActionID: {id}\r\nMessage: Database entry not found\r\n\r\n")
}

/// Server con un AstDB in memoria, risposte come Asterisk 22.
fn astdb_handler(db: Arc<Mutex<Vec<(String, String)>>>) -> Handler {
    Arc::new(move |message, id| {
        let action = field(message, "Action").unwrap_or("");
        let family = field(message, "Family").unwrap_or("");
        let key = field(message, "Key").unwrap_or("");
        let full = format!("/{family}/{key}");
        let mut db = db.lock().unwrap();
        match action {
            "DBGet" => match db.iter().find(|(k, _)| *k == full) {
                Some((_, value)) => format!(
                    "Response: Success\r\nActionID: {id}\r\nEventList: start\r\nMessage: Result will follow\r\n\r\n\
                     Event: DBGetResponse\r\nFamily: {family}\r\nKey: {key}\r\nVal: {value}\r\nActionID: {id}\r\n\r\n\
                     Event: DBGetComplete\r\nActionID: {id}\r\nEventList: Complete\r\nListItems: 1\r\n\r\n"
                ),
                None => not_found(id),
            },
            "DBPut" => {
                let value = field(message, "Val").unwrap_or("").to_string();
                db.retain(|(k, _)| *k != full);
                db.push((full, value));
                format!(
                    "Response: Success\r\nActionID: {id}\r\nMessage: Updated database successfully\r\n\r\n"
                )
            }
            "DBDel" => {
                let before = db.len();
                db.retain(|(k, _)| *k != full);
                if db.len() < before {
                    format!(
                        "Response: Success\r\nActionID: {id}\r\nMessage: Key deleted successfully\r\n\r\n"
                    )
                } else {
                    // Asterisk 22 per una chiave assente in `DBDel`.
                    format!(
                        "Response: Error\r\nActionID: {id}\r\nMessage: Database entry could not be deleted\r\n\r\n"
                    )
                }
            }
            "DBGetTree" => {
                let prefix = format!("/{family}/");
                let items: Vec<_> = db.iter().filter(|(k, _)| k.starts_with(&prefix)).collect();
                if items.is_empty() {
                    return not_found(id);
                }
                let mut reply = format!(
                    "Response: Success\r\nActionID: {id}\r\nEventList: start\r\nMessage: Result will follow\r\n\r\n"
                );
                for (k, v) in &items {
                    reply.push_str(&format!(
                        "Event: DBGetTreeResponse\r\nActionID: {id}\r\nKey: {k}\r\nVal: {v}\r\n\r\n"
                    ));
                }
                reply.push_str(&format!(
                    "Event: DBGetTreeComplete\r\nActionID: {id}\r\nEventList: Complete\r\nListItems: {}\r\n\r\n",
                    items.len()
                ));
                reply
            }
            _ => format!(
                "Response: Error\r\nActionID: {id}\r\nMessage: Invalid/unknown command\r\n\r\n"
            ),
        }
    })
}

#[tokio::test]
async fn db_put_then_get_reads_the_value_back() {
    let db = Arc::new(Mutex::new(Vec::new()));
    let (addr, received) = start_server(astdb_handler(db.clone())).await;
    let client = client(&addr);

    client
        .db_put("ygg/acme/hotdesk", "200", "100")
        .await
        .unwrap();
    assert_eq!(
        client.db_get("ygg/acme/hotdesk", "200").await.unwrap(),
        Some("100".to_string())
    );
    assert_eq!(
        db.lock().unwrap().clone(),
        vec![("/ygg/acme/hotdesk/200".to_string(), "100".to_string())]
    );

    let received = received.lock().unwrap().clone();
    let login = received
        .iter()
        .find(|m| field(m, "Action") == Some("Login"))
        .expect("login inviato");
    assert_eq!(field(login, "Username"), Some("ygg"));
    assert_eq!(field(login, "AuthType"), Some("MD5"));
    assert_eq!(
        field(login, "Secret"),
        None,
        "il secret non viaggia in chiaro"
    );
    assert!(
        !format!("{login:?}").contains("segreta"),
        "il secret non viaggia in chiaro: {login:?}"
    );
    assert_eq!(
        field(login, "Events"),
        Some("off"),
        "nessun evento richiesto: {login:?}"
    );
    let put = received
        .iter()
        .find(|m| field(m, "Action") == Some("DBPut"))
        .expect("DBPut inviato");
    assert_eq!(field(put, "Family"), Some("ygg/acme/hotdesk"));
    assert_eq!(field(put, "Key"), Some("200"));
    assert_eq!(field(put, "Val"), Some("100"));
    assert!(
        received
            .iter()
            .any(|m| field(m, "Action") == Some("Logoff")),
        "ogni sessione si chiude con Logoff: {received:?}"
    );
}

#[tokio::test]
async fn db_get_of_a_missing_key_is_none() {
    let (addr, _) = start_server(astdb_handler(Arc::new(Mutex::new(Vec::new())))).await;
    assert_eq!(
        client(&addr).db_get("ygg/acme/at", "100").await.unwrap(),
        None
    );
}

#[tokio::test]
async fn db_del_reports_whether_the_key_existed() {
    let db = Arc::new(Mutex::new(vec![(
        "/ygg/acme/at/100".to_string(),
        "200".to_string(),
    )]));
    let (addr, _) = start_server(astdb_handler(db.clone())).await;
    let client = client(&addr);

    assert!(client.db_del("ygg/acme/at", "100").await.unwrap());
    assert!(db.lock().unwrap().is_empty());
    assert!(!client.db_del("ygg/acme/at", "100").await.unwrap());
}

#[tokio::test]
async fn db_get_tree_lists_the_keys_under_the_family() {
    let db = Arc::new(Mutex::new(vec![
        ("/ygg/acme/hotdesk/200".to_string(), "100".to_string()),
        ("/ygg/acme/hotdesk/201".to_string(), "101".to_string()),
        ("/ygg/acme/at/100".to_string(), "200".to_string()),
        ("/ygg/acme-two/hotdesk/300".to_string(), "102".to_string()),
    ]));
    let (addr, _) = start_server(astdb_handler(db)).await;

    let tree = client(&addr).db_get_tree("ygg/acme/hotdesk").await.unwrap();
    assert_eq!(
        tree,
        vec![
            ("200".to_string(), "100".to_string()),
            ("201".to_string(), "101".to_string()),
        ]
    );
}

#[tokio::test]
async fn db_get_tree_of_an_empty_family_is_empty() {
    let (addr, _) = start_server(astdb_handler(Arc::new(Mutex::new(Vec::new())))).await;
    assert_eq!(
        client(&addr).db_get_tree("ygg/acme/hotdesk").await.unwrap(),
        Vec::<(String, String)>::new()
    );
}

#[tokio::test]
async fn an_error_response_becomes_an_error() {
    let handler: Handler = Arc::new(|_, id| {
        format!("Response: Error\r\nActionID: {id}\r\nMessage: Permission denied\r\n\r\n")
    });
    let (addr, _) = start_server(handler).await;
    let result = client(&addr).db_put("ygg/acme/at", "100", "200").await;
    match result {
        Err(AmiError::Action { action, message }) => {
            assert_eq!(action, "DBPut");
            assert_eq!(message, "Permission denied");
        }
        other => panic!("atteso AmiError::Action, ottenuto {other:?}"),
    }
}

#[tokio::test]
async fn wrong_credentials_are_unauthorized() {
    let (addr, _) = start_server(astdb_handler(Arc::new(Mutex::new(Vec::new())))).await;
    let result = AmiClient::new(&addr, "ygg", "sbagliata")
        .db_get("ygg/acme/at", "100")
        .await;
    assert!(matches!(result, Err(AmiError::Unauthorized)), "{result:?}");
}

#[tokio::test]
async fn cr_or_lf_in_family_key_or_value_is_refused_before_connecting() {
    let (addr, received) = start_server(astdb_handler(Arc::new(Mutex::new(Vec::new())))).await;
    let client = client(&addr);
    for (family, key, value) in [
        ("ygg/acme/at", "100", "200\r\nAction: DBDelTree"),
        ("ygg/acme/at", "100\n", "200"),
        ("ygg/acme\r/at", "100", "200"),
    ] {
        let result = client.db_put(family, key, value).await;
        assert!(
            matches!(result, Err(AmiError::InvalidInput(_))),
            "{family:?} {key:?} {value:?}: {result:?}"
        );
    }
    assert!(matches!(
        client.db_get("ygg/acme/at", "1\n00").await,
        Err(AmiError::InvalidInput(_))
    ));
    assert!(matches!(
        client.db_del("ygg/acme/at\n", "100").await,
        Err(AmiError::InvalidInput(_))
    ));
    assert!(matches!(
        client.db_get_tree("ygg/acme\r\nhotdesk").await,
        Err(AmiError::InvalidInput(_))
    ));
    assert!(
        received.lock().unwrap().is_empty(),
        "nessuna connessione con valori non ammessi"
    );
}

#[tokio::test]
async fn unreachable_ami_is_an_io_error() {
    // Porta libera subito richiusa: nessuno ascolta.
    let addr = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().to_string()
    };
    let result = client(&addr).db_get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AmiError::Io(_))), "{result:?}");
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("AMI non raggiungibile"),
        "messaggio chiaro"
    );
}

#[tokio::test]
async fn a_silent_server_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            open.push(stream);
        }
    });
    let result = client(&addr).db_get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AmiError::Timeout)), "{result:?}");
}

#[test]
fn debug_hides_the_password() {
    let debug = format!("{:?}", AmiClient::new("127.0.0.1:5038", "ygg", "segreta"));
    assert!(!debug.contains("segreta"), "{debug}");
    assert!(debug.contains("ygg"), "{debug}");
}

/// Una sessione, più azioni, un solo `Login` (e un solo `Challenge`).
#[tokio::test]
async fn a_session_runs_many_actions_with_one_login() {
    let db = Arc::new(Mutex::new(Vec::new()));
    let (addr, received) = start_server(astdb_handler(db)).await;
    let mut session = client(&addr).connect().await.unwrap();
    session.db_put("ygg/acme/at", "100", "200").await.unwrap();
    session
        .db_put("ygg/acme/hotdesk", "200", "100")
        .await
        .unwrap();
    assert_eq!(
        session.db_get("ygg/acme/at", "100").await.unwrap(),
        Some("200".to_string())
    );
    assert_eq!(
        session.db_get_tree("ygg/acme/hotdesk").await.unwrap(),
        vec![("200".to_string(), "100".to_string())]
    );
    assert!(session.db_del("ygg/acme/at", "100").await.unwrap());
    session.close().await;
    // Il `Logoff` arriva al server dopo il ritorno di `close`.
    for _ in 0..100 {
        let logged_off = received
            .lock()
            .unwrap()
            .iter()
            .any(|m| field(m, "Action") == Some("Logoff"));
        if logged_off {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let received = received.lock().unwrap().clone();
    let count = |action: &str| {
        received
            .iter()
            .filter(|m| field(m, "Action") == Some(action))
            .count()
    };
    assert_eq!(count("Login"), 1, "{received:?}");
    assert_eq!(count("Challenge"), 1, "{received:?}");
    assert_eq!(count("Logoff"), 1, "{received:?}");
}

/// Una riga senza fine non riempie la memoria: errore di protocollo.
#[tokio::test]
async fn an_endless_line_is_a_protocol_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let _ = stream.write_all(b"Asterisk Call Manager/11.0.0\r\n").await;
                let chunk = vec![b'x'; 64 * 1024];
                for _ in 0..64 {
                    if stream.write_all(&chunk).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    let result = client(&addr).db_get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AmiError::Protocol(_))), "{result:?}");
}
