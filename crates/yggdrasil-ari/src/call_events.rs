//! Eventi ARI delle chiamate, tipizzati per il registro chiamate (CDR).
//!
//! [`run_events`](crate::run_events) inoltra a un collettore un
//! [`CallEvent`] per ogni sessione riuscita (`Connected`), per ogni evento
//! ARI di interesse (`Event`) e alla chiusura della sessione
//! (`Disconnected`). Nessun log di questo modulo riporta numeri o nomi dei
//! chiamanti.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::{
    calls::parse_ari_time_ms,
    client::{AriChannel, AriEndpoint},
};

/// Messaggio inoltrato al collettore delle chiamate.
// Vedi `AriCallEvent`: nessun boxing, il collettore consuma un messaggio per volta.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum CallEvent {
    /// Nuova sessione ARI riuscita: istantanea dei canali esistenti.
    Connected { channels: Vec<AriChannel> },
    /// Sessione chiusa: gli eventi successivi possono mancare.
    Disconnected,
    /// Evento ARI, con l'istante in millisecondi Unix.
    Event { at_ms: i64, event: AriCallEvent },
}

/// Eventi ARI usati per ricostruire le chiamate.
// Gli eventi sono creati e consumati uno alla volta: il boxing dei canali
// non porta nulla e complicherebbe l'interfaccia verso il collettore.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum AriCallEvent {
    ChannelCreated(AriChannel),
    ChannelStateChange(AriChannel),
    ChannelHangupRequest {
        channel: AriChannel,
        cause: Option<i32>,
    },
    ChannelDestroyed {
        channel: AriChannel,
        cause: i32,
        cause_txt: String,
    },
    Dial {
        caller: Option<AriChannel>,
        peer: AriChannel,
        dialstring: String,
        dialstatus: String,
    },
    ChannelUserevent {
        channel: AriChannel,
        eventname: String,
        userevent: BTreeMap<String, String>,
    },
    ChannelVarset {
        channel: Option<AriChannel>,
        variable: String,
        value: String,
    },
    ChannelEnteredBridge {
        bridge_id: String,
        channel: AriChannel,
    },
    ChannelLeftBridge {
        bridge_id: String,
        channel: AriChannel,
    },
    BridgeBlindTransfer {
        channel: AriChannel,
        transferee: Option<AriChannel>,
        exten: String,
        result: String,
    },
    BridgeAttendedTransfer {
        transferer_first_leg: AriChannel,
        transferer_second_leg: AriChannel,
        transferee: Option<AriChannel>,
        transfer_target: Option<AriChannel>,
        result: String,
    },
    /// Un canale va in attesa (re-INVITE `sendonly`/`inactive` del
    /// telefono, o attesa chiesta da Asterisk). Il registro chiamate lo
    /// ignora.
    ChannelHold(AriChannel),
    /// Il canale torna dall'attesa. Il registro chiamate lo ignora.
    ChannelUnhold(AriChannel),
    /// Cambia lo stato di un endpoint (`online`, `offline`, ...): da
    /// `EndpointStateChange`, `PeerStatusChange` o `ContactStatusChange`.
    /// Il registro chiamate lo ignora.
    EndpointStateChange(AriEndpoint),
}

#[derive(Deserialize)]
struct Bridge {
    id: String,
}

/// Forma comune: ogni campo facoltativo, il tipo decide quali servono.
#[derive(Deserialize)]
struct Raw {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    channel: Option<AriChannel>,
    #[serde(default)]
    cause: Option<i32>,
    #[serde(default)]
    cause_txt: Option<String>,
    #[serde(default)]
    caller: Option<AriChannel>,
    /// Canale in `Dial`; in `PeerStatusChange` è un altro oggetto (lo stato
    /// del peer): si interpreta solo per `Dial`.
    #[serde(default)]
    peer: Option<Value>,
    #[serde(default)]
    dialstring: Option<String>,
    #[serde(default)]
    dialstatus: Option<String>,
    #[serde(default)]
    eventname: Option<String>,
    #[serde(default)]
    userevent: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    variable: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    bridge: Option<Bridge>,
    #[serde(default)]
    transferee: Option<AriChannel>,
    #[serde(default)]
    exten: Option<String>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    transferer_first_leg: Option<AriChannel>,
    #[serde(default)]
    transferer_second_leg: Option<AriChannel>,
    #[serde(default)]
    transfer_target: Option<AriChannel>,
    #[serde(default)]
    endpoint: Option<AriEndpoint>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn value_to_string(value: Value) -> String {
    match value {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Interpreta un messaggio del WebSocket ARI. `None` per i tipi non
/// elencati, per JSON non valido o per eventi privi dei campi necessari.
pub fn parse_call_event(text: &str) -> Option<CallEvent> {
    let raw: Raw = serde_json::from_str(text).ok()?;
    let at_ms = raw
        .timestamp
        .as_deref()
        .and_then(parse_ari_time_ms)
        .unwrap_or_else(now_ms);
    let event = match raw.kind.as_str() {
        "ChannelCreated" => AriCallEvent::ChannelCreated(raw.channel?),
        "ChannelStateChange" => AriCallEvent::ChannelStateChange(raw.channel?),
        "ChannelHangupRequest" => AriCallEvent::ChannelHangupRequest {
            channel: raw.channel?,
            cause: raw.cause,
        },
        "ChannelDestroyed" => AriCallEvent::ChannelDestroyed {
            channel: raw.channel?,
            cause: raw.cause.unwrap_or(0),
            cause_txt: raw.cause_txt.unwrap_or_default(),
        },
        "Dial" => AriCallEvent::Dial {
            caller: raw.caller,
            peer: serde_json::from_value(raw.peer?).ok()?,
            dialstring: raw.dialstring.unwrap_or_default(),
            dialstatus: raw.dialstatus.unwrap_or_default(),
        },
        "ChannelUserevent" => AriCallEvent::ChannelUserevent {
            channel: raw.channel?,
            eventname: raw.eventname.unwrap_or_default(),
            userevent: raw
                .userevent
                .unwrap_or_default()
                .into_iter()
                .map(|(k, v)| (k, value_to_string(v)))
                .collect(),
        },
        "ChannelVarset" => AriCallEvent::ChannelVarset {
            channel: raw.channel,
            variable: raw.variable?,
            value: raw.value.unwrap_or_default(),
        },
        "ChannelEnteredBridge" => AriCallEvent::ChannelEnteredBridge {
            bridge_id: raw.bridge?.id,
            channel: raw.channel?,
        },
        "ChannelLeftBridge" => AriCallEvent::ChannelLeftBridge {
            bridge_id: raw.bridge?.id,
            channel: raw.channel?,
        },
        "BridgeBlindTransfer" => AriCallEvent::BridgeBlindTransfer {
            channel: raw.channel?,
            transferee: raw.transferee,
            exten: raw.exten.unwrap_or_default(),
            result: raw.result.unwrap_or_default(),
        },
        "BridgeAttendedTransfer" => AriCallEvent::BridgeAttendedTransfer {
            transferer_first_leg: raw.transferer_first_leg?,
            transferer_second_leg: raw.transferer_second_leg?,
            transferee: raw.transferee,
            transfer_target: raw.transfer_target,
            result: raw.result.unwrap_or_default(),
        },
        "ChannelHold" => AriCallEvent::ChannelHold(raw.channel?),
        "ChannelUnhold" => AriCallEvent::ChannelUnhold(raw.channel?),
        // Asterisk 22 alla REGISTER (e alla scadenza) di un telefono
        // pubblica solo PeerStatusChange e ContactStatusChange, con lo stato
        // dell'endpoint nel campo `endpoint`: valgono come
        // EndpointStateChange.
        "EndpointStateChange" | "PeerStatusChange" | "ContactStatusChange" => {
            AriCallEvent::EndpointStateChange(raw.endpoint?)
        }
        _ => return None,
    };
    Some(CallEvent::Event { at_ms, event })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn chan(id: &str) -> Value {
        json!({
            "id": id,
            "name": format!("PJSIP/acme-100-{id}"),
            "state": "Up",
            "caller": {"name": "", "number": "100"},
            "connected": {"name": "", "number": ""},
            "creationtime": "2026-10-30T09:14:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "1.1"}
        })
    }

    fn parse(mut v: Value) -> (i64, AriCallEvent) {
        v["timestamp"] = json!("2026-10-30T09:14:02.123+0100");
        v["application"] = json!("yggdrasil");
        v["extra"] = json!({"ignored": true});
        match parse_call_event(&v.to_string()).expect("evento atteso") {
            CallEvent::Event { at_ms, event } => (at_ms, event),
            other => panic!("atteso Event, trovato {other:?}"),
        }
    }

    #[test]
    fn channel_created_and_state_change() {
        let (at, e) = parse(json!({"type": "ChannelCreated", "channel": chan("1.1")}));
        assert_eq!(at, 1_793_348_042_123);
        assert!(matches!(e, AriCallEvent::ChannelCreated(c) if c.id == "1.1"));
        let (_, e) = parse(json!({"type": "ChannelStateChange", "channel": chan("1.1")}));
        assert!(matches!(e, AriCallEvent::ChannelStateChange(c) if c.state == "Up"));
    }

    #[test]
    fn hangup_request_with_and_without_cause() {
        let (_, e) = parse(
            json!({"type": "ChannelHangupRequest", "channel": chan("1.1"), "cause": 16, "soft": true}),
        );
        assert!(matches!(
            e,
            AriCallEvent::ChannelHangupRequest {
                cause: Some(16),
                ..
            }
        ));
        let (_, e) = parse(json!({"type": "ChannelHangupRequest", "channel": chan("1.1")}));
        assert!(matches!(
            e,
            AriCallEvent::ChannelHangupRequest { cause: None, .. }
        ));
    }

    #[test]
    fn channel_destroyed() {
        let (_, e) = parse(json!({
            "type": "ChannelDestroyed", "channel": chan("1.1"),
            "cause": 17, "cause_txt": "User busy"
        }));
        match e {
            AriCallEvent::ChannelDestroyed {
                cause, cause_txt, ..
            } => {
                assert_eq!(cause, 17);
                assert_eq!(cause_txt, "User busy");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn dial_with_and_without_caller() {
        let (_, e) = parse(json!({
            "type": "Dial", "caller": chan("1.1"), "peer": chan("1.2"),
            "dialstring": "PJSIP/101", "dialstatus": "RINGING", "forward": "x"
        }));
        match e {
            AriCallEvent::Dial {
                caller,
                peer,
                dialstring,
                dialstatus,
            } => {
                assert_eq!(caller.unwrap().id, "1.1");
                assert_eq!(peer.id, "1.2");
                assert_eq!(dialstring, "PJSIP/101");
                assert_eq!(dialstatus, "RINGING");
            }
            other => panic!("{other:?}"),
        }
        let (_, e) = parse(json!({
            "type": "Dial", "peer": chan("1.2"), "dialstring": "", "dialstatus": "ANSWER"
        }));
        assert!(matches!(e, AriCallEvent::Dial { caller: None, .. }));
    }

    #[test]
    fn userevent_accepts_non_string_values() {
        let (_, e) = parse(json!({
            "type": "ChannelUserevent", "channel": chan("1.1"), "eventname": "ygg",
            "userevent": {"a": "x", "n": 5, "b": true, "z": null}
        }));
        match e {
            AriCallEvent::ChannelUserevent {
                eventname,
                userevent,
                ..
            } => {
                assert_eq!(eventname, "ygg");
                assert_eq!(userevent["a"], "x");
                assert_eq!(userevent["n"], "5");
                assert_eq!(userevent["b"], "true");
                assert_eq!(userevent["z"], "");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn userevent_without_channel_is_skipped() {
        let v = json!({"type": "ChannelUserevent", "eventname": "ygg", "userevent": {}});
        assert!(parse_call_event(&v.to_string()).is_none());
    }

    #[test]
    fn varset_with_optional_channel() {
        let (_, e) = parse(json!({
            "type": "ChannelVarset", "variable": "FOO", "value": "bar", "channel": chan("1.1")
        }));
        assert!(
            matches!(e, AriCallEvent::ChannelVarset { channel: Some(_), ref variable, ref value }
            if variable == "FOO" && value == "bar")
        );
        let (_, e) = parse(json!({"type": "ChannelVarset", "variable": "G", "value": "1"}));
        assert!(matches!(
            e,
            AriCallEvent::ChannelVarset { channel: None, .. }
        ));
    }

    #[test]
    fn bridge_enter_and_leave() {
        let (_, e) = parse(json!({
            "type": "ChannelEnteredBridge", "bridge": {"id": "b1", "technology": "simple_bridge"},
            "channel": chan("1.1")
        }));
        assert!(
            matches!(e, AriCallEvent::ChannelEnteredBridge { ref bridge_id, .. } if bridge_id == "b1")
        );
        let (_, e) = parse(json!({
            "type": "ChannelLeftBridge", "bridge": {"id": "b1"}, "channel": chan("1.1")
        }));
        assert!(
            matches!(e, AriCallEvent::ChannelLeftBridge { ref bridge_id, .. } if bridge_id == "b1")
        );
    }

    #[test]
    fn blind_transfer() {
        let (_, e) = parse(json!({
            "type": "BridgeBlindTransfer", "channel": chan("1.1"), "transferee": chan("1.2"),
            "exten": "102", "context": "from-internal", "result": "Success",
            "is_external": false, "bridge": {"id": "b1"}
        }));
        match e {
            AriCallEvent::BridgeBlindTransfer {
                channel,
                transferee,
                exten,
                result,
            } => {
                assert_eq!(channel.id, "1.1");
                assert_eq!(transferee.unwrap().id, "1.2");
                assert_eq!(exten, "102");
                assert_eq!(result, "Success");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn attended_transfer() {
        let (_, e) = parse(json!({
            "type": "BridgeAttendedTransfer",
            "transferer_first_leg": chan("1.1"), "transferer_second_leg": chan("1.3"),
            "transfer_target": chan("1.4"), "result": "Success",
            "destination_type": "bridge"
        }));
        match e {
            AriCallEvent::BridgeAttendedTransfer {
                transferer_first_leg,
                transferer_second_leg,
                transferee,
                transfer_target,
                result,
            } => {
                assert_eq!(transferer_first_leg.id, "1.1");
                assert_eq!(transferer_second_leg.id, "1.3");
                assert!(transferee.is_none());
                assert_eq!(transfer_target.unwrap().id, "1.4");
                assert_eq!(result, "Success");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_hold_unhold_and_endpoint_state() {
        // Forme di un Asterisk 22 reale (`rest-api/events.json`).
        let (_, e) = parse(json!({
            "type": "ChannelHold", "channel": chan("1.1"), "musicclass": "default",
            "asterisk_id": "02:42:ac:11:00:02"
        }));
        assert!(matches!(e, AriCallEvent::ChannelHold(c) if c.id == "1.1"));
        let (_, e) = parse(json!({
            "type": "ChannelUnhold", "channel": chan("1.1"),
            "asterisk_id": "02:42:ac:11:00:02"
        }));
        assert!(matches!(e, AriCallEvent::ChannelUnhold(c) if c.id == "1.1"));
        let (at, e) = parse(json!({
            "type": "EndpointStateChange",
            "endpoint": {
                "technology": "PJSIP", "resource": "acme-100", "state": "online",
                "channel_ids": []
            },
            "asterisk_id": "02:42:ac:11:00:02"
        }));
        assert_eq!(at, 1_793_348_042_123);
        match e {
            AriCallEvent::EndpointStateChange(endpoint) => {
                assert_eq!(endpoint.technology, "PJSIP");
                assert_eq!(endpoint.resource, "acme-100");
                assert_eq!(endpoint.state.as_deref(), Some("online"));
            }
            other => panic!("{other:?}"),
        }
        // Senza i campi necessari: nessun evento.
        for kind in ["ChannelHold", "ChannelUnhold", "EndpointStateChange"] {
            let v = json!({"type": kind});
            assert!(parse_call_event(&v.to_string()).is_none(), "{kind}");
        }
    }

    #[test]
    fn peer_and_contact_status_carry_endpoint_state() {
        // Asterisk 22.11 alla REGISTER di un telefono (qualify spento): solo
        // PeerStatusChange e ContactStatusChange, nessun EndpointStateChange
        // (eventi grezzi della prova f4c). Lo stato dell'endpoint è nel
        // campo `endpoint` di entrambi.
        let endpoint = json!({
            "technology": "PJSIP", "resource": "acme-149", "state": "online",
            "channel_ids": []
        });
        let peer = json!({
            "type": "PeerStatusChange", "endpoint": endpoint,
            "peer": {"peer_status": "Reachable"},
            "asterisk_id": "02:42:ac:11:00:02"
        });
        let contact = json!({
            "type": "ContactStatusChange", "endpoint": endpoint,
            "contact_info": {
                "uri": "sip:acme-149@172.19.0.3:5099", "contact_status": "NonQualified",
                "aor": "acme-149", "roundtrip_usec": "0"
            },
            "asterisk_id": "02:42:ac:11:00:02"
        });
        for event in [peer, contact] {
            let (_, e) = parse(event);
            match e {
                AriCallEvent::EndpointStateChange(endpoint) => {
                    assert_eq!(endpoint.technology, "PJSIP");
                    assert_eq!(endpoint.resource, "acme-149");
                    assert_eq!(endpoint.state.as_deref(), Some("online"));
                }
                other => panic!("{other:?}"),
            }
        }
        for kind in ["PeerStatusChange", "ContactStatusChange"] {
            let v = json!({"type": kind});
            assert!(parse_call_event(&v.to_string()).is_none(), "{kind}");
        }
    }

    #[test]
    fn unknown_type_is_none() {
        let v = json!({"type": "StasisStart", "channel": chan("1.1")});
        assert!(parse_call_event(&v.to_string()).is_none());
        assert!(parse_call_event("non json").is_none());
    }

    #[test]
    fn linkedid_from_channelvars() {
        let c: AriChannel = serde_json::from_value(chan("1.1")).unwrap();
        assert_eq!(c.linkedid(), Some("1.1"));
        let mut v = chan("1.1");
        v["channelvars"] = json!({"CHANNEL(linkedid)": ""});
        let c: AriChannel = serde_json::from_value(v).unwrap();
        assert_eq!(c.linkedid(), None);
        let mut v = chan("1.1");
        v["channelvars"] = json!({"CHANNEL(linkedid)": null});
        let c: AriChannel = serde_json::from_value(v).unwrap();
        assert_eq!(c.linkedid(), None);
        let mut v = chan("1.1");
        v.as_object_mut().unwrap().remove("channelvars");
        let c: AriChannel = serde_json::from_value(v).unwrap();
        assert_eq!(c.linkedid(), None);
    }

    #[test]
    fn timestamp_with_milliseconds() {
        let v = json!({"type": "ChannelCreated", "channel": chan("1.1"),
            "timestamp": "1970-01-01T00:00:01.5+0000"});
        match parse_call_event(&v.to_string()).unwrap() {
            CallEvent::Event { at_ms, .. } => assert_eq!(at_ms, 1500),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn missing_timestamp_uses_now() {
        let v = json!({"type": "ChannelCreated", "channel": chan("1.1")});
        let before = now_ms();
        match parse_call_event(&v.to_string()).unwrap() {
            CallEvent::Event { at_ms, .. } => assert!(at_ms >= before),
            other => panic!("{other:?}"),
        }
    }
}
