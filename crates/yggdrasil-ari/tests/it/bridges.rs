//! Bridge, controllo dei canali e originate verso l'applicazione: ogni
//! chiamata del client colpisce il percorso, la query e il corpo attesi.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{Method, StatusCode, Uri},
    response::IntoResponse,
};
use tokio::net::TcpListener;
use yggdrasil_ari::{AppOriginate, AriClient, AriError, MuteDirection};

#[derive(Default)]
struct Fake {
    /// `metodo percorso?query` così come arriva sul filo.
    seen: Mutex<Vec<String>>,
    bodies: Mutex<Vec<String>>,
}

async fn handler(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> impl IntoResponse {
    let path = uri.path().to_string();
    fake.seen.lock().unwrap().push(format!(
        "{method} {path}{}",
        uri.query().map(|q| format!("?{q}")).unwrap_or_default()
    ));
    fake.bodies
        .lock()
        .unwrap()
        .push(String::from_utf8_lossy(&body).into_owned());
    match (method.as_str(), path.as_str()) {
        ("GET", "/ari/bridges") => axum::Json(serde_json::json!([
            {"id": "b1", "technology": "simple_bridge", "channels": ["c1", "c2"]},
            {"id": "b2", "channels": []}
        ]))
        .into_response(),
        ("POST", "/ari/channels") => {
            axum::Json(serde_json::json!({"id": "chan-new", "name": "PJSIP/x"})).into_response()
        }
        ("GET", "/ari/channels/set/variable") => {
            axum::Json(serde_json::json!({"value": "42"})).into_response()
        }
        ("POST", "/ari/events/user/YggStep") => {
            if uri
                .query()
                .is_some_and(|q| q.contains("source=channel%3Agone"))
            {
                StatusCode::UNPROCESSABLE_ENTITY.into_response()
            } else {
                StatusCode::NO_CONTENT.into_response()
            }
        }
        ("GET", "/ari/channels/missing/variable") => StatusCode::NOT_FOUND.into_response(),
        ("DELETE", "/ari/bridges/gone") => StatusCode::NOT_FOUND.into_response(),
        ("DELETE", "/ari/channels/gone/mute") => StatusCode::NOT_FOUND.into_response(),
        ("DELETE", "/ari/bridges/gone/moh") => StatusCode::NOT_FOUND.into_response(),
        ("DELETE", "/ari/channels/gone/moh") => StatusCode::NOT_FOUND.into_response(),
        ("POST", "/ari/channels/gone/continue") => StatusCode::NOT_FOUND.into_response(),
        ("POST", "/ari/recordings/live/gone/stop") => StatusCode::NOT_FOUND.into_response(),
        ("GET", "/ari/recordings/live/acme%2F2026%2F11%2F30%2Fconf-900-1") => {
            axum::Json(serde_json::json!({"name": "x", "state": "recording"})).into_response()
        }
        ("GET", "/ari/recordings/stored/acme%2F2026%2F11%2F30%2Fconf-900-1") => {
            axum::Json(serde_json::json!({"name": "x", "format": "wav"})).into_response()
        }
        ("GET", "/ari/recordings/live/gone" | "/ari/recordings/stored/gone") => {
            StatusCode::NOT_FOUND.into_response()
        }
        _ => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn start() -> (AriClient, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let app = Router::new().fallback(handler).with_state(fake.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (AriClient::new(format!("http://{addr}/ari"), "u", "p"), fake)
}

fn seen(fake: &Fake) -> Vec<String> {
    fake.seen.lock().unwrap().clone()
}

#[tokio::test]
async fn bridge_calls_hit_the_expected_paths() {
    let (client, fake) = start().await;

    client.create_bridge("b1", "mixing").await.unwrap();
    client
        .add_to_bridge("b1", "c1", Some("announcer"), true)
        .await
        .unwrap();
    client.add_to_bridge("b1", "c2", None, false).await.unwrap();
    client.remove_from_bridge("b1", "c1").await.unwrap();
    client.destroy_bridge("b1").await.unwrap();
    // Un bridge già sparito non è un errore.
    client.destroy_bridge("gone").await.unwrap();

    let bridges = client.bridges().await.unwrap();
    assert_eq!(bridges.len(), 2);
    assert_eq!(bridges[0].id, "b1");
    assert_eq!(bridges[0].channels, ["c1", "c2"]);
    assert!(bridges[1].channels.is_empty());

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/bridges?type=mixing&bridgeId=b1",
            "POST /ari/bridges/b1/addChannel?channel=c1&role=announcer&mute=true",
            "POST /ari/bridges/b1/addChannel?channel=c2&mute=false",
            "POST /ari/bridges/b1/removeChannel?channel=c1",
            "DELETE /ari/bridges/b1",
            "DELETE /ari/bridges/gone",
            "GET /ari/bridges",
        ]
    );
}

#[tokio::test]
async fn channel_control_calls_hit_the_expected_paths() {
    let (client, fake) = start().await;

    client.start_moh("c1", Some("lotto")).await.unwrap();
    client.start_moh("c1", None).await.unwrap();
    client.stop_moh("c1").await.unwrap();
    client.stop_moh("gone").await.unwrap();
    client.ring("c1").await.unwrap();
    client.stop_ring("c1").await.unwrap();
    client
        .continue_in_dialplan("c1", "tenant-acme", "s", 1)
        .await
        .unwrap();
    assert!(matches!(
        client.continue_in_dialplan("gone", "x", "s", 1).await,
        Err(AriError::UnexpectedStatus(404))
    ));
    client
        .set_variable("c1", "TIMEOUT(absolute)", "0")
        .await
        .unwrap();
    client
        .set_device_state("Stasis:park:a b", "INUSE")
        .await
        .unwrap();

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/channels/c1/moh?mohClass=lotto",
            "POST /ari/channels/c1/moh",
            "DELETE /ari/channels/c1/moh",
            "DELETE /ari/channels/gone/moh",
            "POST /ari/channels/c1/ring",
            "DELETE /ari/channels/c1/ring",
            "POST /ari/channels/c1/continue?context=tenant-acme&extension=s&priority=1",
            "POST /ari/channels/gone/continue?context=x&extension=s&priority=1",
            "POST /ari/channels/c1/variable?variable=TIMEOUT%28absolute%29&value=0",
            "PUT /ari/deviceStates/Stasis:park:a%20b?deviceState=INUSE",
        ]
    );
}

#[tokio::test]
async fn get_variable_reads_the_value_and_maps_404_to_none() {
    let (client, fake) = start().await;

    assert_eq!(
        client
            .get_variable("set", "TIMEOUT(absolute)")
            .await
            .unwrap(),
        Some("42".to_string())
    );
    assert_eq!(client.get_variable("missing", "X").await.unwrap(), None);
    assert_eq!(
        seen(&fake)[0],
        "GET /ari/channels/set/variable?variable=TIMEOUT%28absolute%29"
    );
}

#[tokio::test]
async fn ids_are_percent_encoded_in_the_path() {
    let (client, fake) = start().await;

    client.answer("a/b c").await.unwrap();
    client.create_bridge("x/y", "mixing").await.unwrap();
    client.remove_from_bridge("x/y", "a%b").await.unwrap();
    client.ring("1700.1/../x").await.unwrap();

    let seen = seen(&fake);
    assert_eq!(seen[0], "POST /ari/channels/a%2Fb%20c/answer");
    assert_eq!(seen[1], "POST /ari/bridges?type=mixing&bridgeId=x%2Fy");
    assert_eq!(
        seen[2],
        "POST /ari/bridges/x%2Fy/removeChannel?channel=a%25b"
    );
    assert_eq!(seen[3], "POST /ari/channels/1700.1%2F..%2Fx/ring");
}

#[tokio::test]
async fn originate_to_app_sends_app_args_and_variables() {
    let (client, fake) = start().await;

    let mut variables = BTreeMap::new();
    variables.insert(
        "PJSIP_HEADER(add,Alert-Info)".to_string(),
        "info=alert-autoanswer".to_string(),
    );
    let id = client
        .originate_to_app(&AppOriginate {
            endpoint: "PJSIP/acme-101".to_string(),
            app: "yggdrasil-services".to_string(),
            app_args: vec!["page".to_string(), "acme".to_string(), "g1".to_string()],
            channel_id: Some("ygg-pm-c1-1".to_string()),
            other_channel_id: None,
            originator: Some("c1".to_string()),
            caller_id: Some("Ufficio".to_string()),
            formats: None,
            timeout_s: 30,
            variables,
        })
        .await
        .unwrap();

    assert_eq!(id, "chan-new");
    let request = seen(&fake)[0].clone();
    let (head, query) = request.split_once('?').unwrap();
    assert_eq!(head, "POST /ari/channels");
    let query: Vec<(String, String)> = reqwest::Url::parse(&format!("http://x/?{query}"))
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let get = |name: &str| {
        query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("endpoint"), Some("PJSIP/acme-101"));
    assert_eq!(get("app"), Some("yggdrasil-services"));
    assert_eq!(get("appArgs"), Some("page,acme,g1"));
    assert_eq!(get("channelId"), Some("ygg-pm-c1-1"));
    assert_eq!(get("originator"), Some("c1"));
    assert_eq!(get("callerId"), Some("Ufficio"));
    assert_eq!(get("timeout"), Some("30"));
    let body: serde_json::Value = serde_json::from_str(&fake.bodies.lock().unwrap()[0]).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"variables": {
            "PJSIP_HEADER(add,Alert-Info)": "info=alert-autoanswer"
        }})
    );
}

#[tokio::test]
async fn originate_to_app_without_optionals_omits_them() {
    let (client, fake) = start().await;
    client
        .originate_to_app(&AppOriginate {
            endpoint: "PJSIP/acme-101".to_string(),
            app: "app".to_string(),
            app_args: vec![],
            channel_id: None,
            other_channel_id: None,
            originator: None,
            caller_id: None,
            formats: None,
            timeout_s: 20,
            variables: BTreeMap::new(),
        })
        .await
        .unwrap();
    assert_eq!(
        seen(&fake)[0],
        "POST /ari/channels?endpoint=PJSIP%2Facme-101&app=app&timeout=20"
    );
}

fn local_ring_request() -> AppOriginate {
    AppOriginate {
        endpoint: "Local/101@tenant-acme-sys_c2cring/n".to_string(),
        app: "yggdrasil".to_string(),
        app_args: vec!["c2c".to_string(), "acme".to_string()],
        channel_id: Some("ygg-c2c-0123456789abcdef".to_string()),
        other_channel_id: Some("ygg-c2c-0123456789abcdef-2".to_string()),
        originator: None,
        caller_id: Some("0212345678".to_string()),
        formats: Some("alaw,ulaw".to_string()),
        timeout_s: 30,
        variables: BTreeMap::new(),
    }
}

fn query_of(request: &str) -> Vec<(String, String)> {
    let (_, query) = request.split_once('?').unwrap();
    reqwest::Url::parse(&format!("http://x/?{query}"))
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

#[tokio::test]
async fn originate_other_channel_id() {
    let (client, fake) = start().await;
    client
        .originate_to_app(&local_ring_request())
        .await
        .unwrap();
    let query = query_of(&seen(&fake)[0]);
    let get = |name: &str| {
        query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("otherChannelId"), Some("ygg-c2c-0123456789abcdef-2"));

    let mut request = local_ring_request();
    request.other_channel_id = None;
    client.originate_to_app(&request).await.unwrap();
    let query = query_of(&seen(&fake)[1]);
    assert!(query.iter().all(|(k, _)| k != "otherChannelId"));
}

#[tokio::test]
async fn originate_formats() {
    let (client, fake) = start().await;
    client
        .originate_to_app(&local_ring_request())
        .await
        .unwrap();
    let query = query_of(&seen(&fake)[0]);
    let get = |name: &str| {
        query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("formats"), Some("alaw,ulaw"));

    let mut request = local_ring_request();
    request.formats = None;
    client.originate_to_app(&request).await.unwrap();
    let query = query_of(&seen(&fake)[1]);
    assert!(query.iter().all(|(k, _)| k != "formats"));
}

#[tokio::test]
async fn user_event_request() {
    let (client, fake) = start().await;
    let mut variables = BTreeMap::new();
    variables.insert("kind".to_string(), "api_hold".to_string());
    variables.insert("party".to_string(), "101".to_string());
    client
        .user_event("YggStep", "yggdrasil", "1795506737.1", &variables)
        .await
        .unwrap();
    let request = seen(&fake)[0].clone();
    let (head, _) = request.split_once('?').unwrap();
    assert_eq!(head, "POST /ari/events/user/YggStep");
    let query = query_of(&request);
    let get = |name: &str| {
        query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("application"), Some("yggdrasil"));
    assert_eq!(get("source"), Some("channel:1795506737.1"));
    let body: serde_json::Value = serde_json::from_str(&fake.bodies.lock().unwrap()[0]).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"variables": {"kind": "api_hold", "party": "101"}})
    );
}

#[tokio::test]
async fn user_event_missing_source_is_an_error() {
    let (client, _fake) = start().await;
    let error = client
        .user_event("YggStep", "yggdrasil", "gone", &BTreeMap::new())
        .await
        .unwrap_err();
    assert!(matches!(error, AriError::UnexpectedStatus(422)));
}

#[tokio::test]
async fn set_global_variable_hits_the_asterisk_variable_path() {
    let (client, fake) = start().await;
    // Lo stato di un device `Custom:` si scrive con la funzione
    // `DEVICE_STATE`: `PUT /deviceStates` controlla solo i device `Stasis:`.
    client
        .set_global_variable("DEVICE_STATE(Custom:ygg-acme-park-701)", "INUSE")
        .await
        .unwrap();
    assert_eq!(
        seen(&fake),
        [
            "POST /ari/asterisk/variable?variable=DEVICE_STATE%28Custom%3Aygg-acme-park-701%29&value=INUSE"
        ]
    );
}

#[tokio::test]
async fn mute_hits_the_expected_path() {
    let (client, fake) = start().await;

    client.mute("c1", MuteDirection::In).await.unwrap();
    client.mute("c1", MuteDirection::Out).await.unwrap();
    client.unmute("c1", MuteDirection::Both).await.unwrap();
    // Un canale già sparito non è un errore.
    client.unmute("gone", MuteDirection::In).await.unwrap();

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/channels/c1/mute?direction=in",
            "POST /ari/channels/c1/mute?direction=out",
            "DELETE /ari/channels/c1/mute?direction=both",
            "DELETE /ari/channels/gone/mute?direction=in",
        ]
    );
}

#[tokio::test]
async fn bridge_moh_hits_the_expected_path() {
    let (client, fake) = start().await;

    client.start_bridge_moh("b1", Some("lotto")).await.unwrap();
    client.start_bridge_moh("b1", None).await.unwrap();
    client.stop_bridge_moh("b1").await.unwrap();
    // Un bridge già sparito non è un errore.
    client.stop_bridge_moh("gone").await.unwrap();

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/bridges/b1/moh?mohClass=lotto",
            "POST /ari/bridges/b1/moh",
            "DELETE /ari/bridges/b1/moh",
            "DELETE /ari/bridges/gone/moh",
        ]
    );
}

#[tokio::test]
async fn play_on_bridge_hits_the_expected_path() {
    let (client, fake) = start().await;

    client
        .play_on_bridge(
            "b1",
            &["sound:conf-joined".to_string(), "sound:beep".to_string()],
            "pb-1",
        )
        .await
        .unwrap();

    assert_eq!(
        seen(&fake),
        ["POST /ari/bridges/b1/play/pb-1?media=sound%3Aconf-joined%2Csound%3Abeep"]
    );
}

/// ARI legge un solo parametro `media`, con gli elementi separati da
/// virgole: con il parametro ripetuto Asterisk 22 tiene solo l'ultimo (prova
/// end-to-end del Task 11: dell'annuncio dei presenti si sentiva solo
/// `conf-otherinparty`).
#[tokio::test]
async fn play_sends_all_media_in_one_parameter() {
    let (client, fake) = start().await;

    client
        .play(
            "ch1",
            "pb-2",
            &[
                "sound:conf-thereare".to_string(),
                "number:2".to_string(),
                "sound:conf-otherinparty".to_string(),
            ],
        )
        .await
        .unwrap();

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/channels/ch1/play/pb-2?media=sound%3Aconf-thereare%2Cnumber%3A2%2Csound%3Aconf-otherinparty"
        ]
    );
}

#[tokio::test]
async fn create_bridge_passes_a_composite_type_unchanged() {
    let (client, fake) = start().await;

    client
        .create_bridge("b1", "mixing,dtmf_events")
        .await
        .unwrap();

    // La virgola arriva intatta (come `%2C`, che Asterisk decodifica).
    assert_eq!(
        seen(&fake),
        ["POST /ari/bridges?type=mixing%2Cdtmf_events&bridgeId=b1"]
    );
}

#[tokio::test]
async fn record_bridge_hits_the_expected_path() {
    let (client, fake) = start().await;
    let name = "acme/2026/11/30/conf-900-1";

    client
        .record_bridge("ygg-conf-acme-900", name, "wav")
        .await
        .unwrap();
    client.stop_recording(name).await.unwrap();
    // Una registrazione già finita non è un errore.
    client.stop_recording("gone").await.unwrap();
    assert!(client.live_recording(name).await.unwrap());
    assert!(!client.live_recording("gone").await.unwrap());
    assert!(client.stored_recording_exists(name).await.unwrap());
    assert!(!client.stored_recording_exists("gone").await.unwrap());

    // Il nome va nella query della registrazione e, codificato per intero
    // (`/` → `%2F`), nel percorso delle altre chiamate.
    assert_eq!(
        seen(&fake),
        [
            "POST /ari/bridges/ygg-conf-acme-900/record?name=acme%2F2026%2F11%2F30%2Fconf-900-1&format=wav&ifExists=fail",
            "POST /ari/recordings/live/acme%2F2026%2F11%2F30%2Fconf-900-1/stop",
            "POST /ari/recordings/live/gone/stop",
            "GET /ari/recordings/live/acme%2F2026%2F11%2F30%2Fconf-900-1",
            "GET /ari/recordings/live/gone",
            "GET /ari/recordings/stored/acme%2F2026%2F11%2F30%2Fconf-900-1",
            "GET /ari/recordings/stored/gone",
        ]
    );
}
