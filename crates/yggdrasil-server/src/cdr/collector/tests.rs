//! Prove del collettore: i flussi registrati (fixture JSONL) e i casi
//! sintetici per servizi di chiamata, Stasis e comandi.

use super::*;

#[cfg(test)]
mod app_leg_tests {
    use super::{is_app_leg, is_external_leg, local_app_context};

    /// Context accorciato da `context_name`: prefisso, `-`, 20 cifre di SHA-1.
    const HASH: &str = "0123456789abcdef0123";

    #[test]
    fn a_shortened_context_is_still_an_app_leg() {
        for app in ["rg_vendite_con_un_nome_molto_lungo", "fm_1000000000000000"] {
            let leg = format!("Local/m1@tenant-acme2-{app}-{HASH}-00000001;1");
            assert_eq!(local_app_context(&leg), Some(app));
            assert!(is_app_leg(&leg), "{leg}");
            assert!(!is_external_leg(&leg), "{leg}");
        }
    }

    #[test]
    fn a_full_context_and_a_slug_with_hyphens_keep_working() {
        let leg = "Local/m1@tenant-acme-due-rg_vendite-00000001;1";
        assert_eq!(local_app_context(leg), Some("rg_vendite"));
        assert!(is_app_leg(leg));
        assert!(is_external_leg("Local/1@tenant-acme-ext_out-00000001;2"));
        assert!(!is_app_leg("Local/1@tenant-acme-mob_100-00000001;2"));
        // Il ritorno a chi ha parcheggiato squilla con un `Local`.
        assert!(is_app_leg("Local/101@tenant-acme-sys_svcring-00000001;1"));
    }

    /// Le segretarie del filtro squillano con un `Local` verso il context
    /// del filtro (`m{n}`): visto come squillo «1» su Asterisk reale (16j).
    #[test]
    fn a_secretary_leg_is_an_app_leg() {
        assert!(is_app_leg("Local/m1@tenant-acme-sf_126-00000003;1"));
        assert!(is_app_leg("Local/m2@tenant-acme-sf_126-00000004;2"));
    }
}

#[cfg(test)]
mod flows {
    use std::collections::HashMap;

    use serde_json::{Value, json};
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};
    use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};

    use super::*;

    const INTERNAL: &str = include_str!("../../../tests/fixtures/cdr/internal_answered.jsonl");
    const INBOUND_QUEUE: &str = include_str!(
        "../../../tests/fixtures/cdr/inbound_queue_first_member_no_answer_second_answers.jsonl"
    );
    const OUTBOUND_BUSY: &str = include_str!("../../../tests/fixtures/cdr/outbound_busy.jsonl");
    const LOST_HANGUP: &str =
        include_str!("../../../tests/fixtures/cdr/lost_in_queue_caller_hangup.jsonl");
    const LOST_TIMEOUT: &str =
        include_str!("../../../tests/fixtures/cdr/lost_in_queue_timeout.jsonl");
    const BLIND: &str = include_str!("../../../tests/fixtures/cdr/blind_transfer.jsonl");
    const ATTENDED: &str = include_str!("../../../tests/fixtures/cdr/attended_transfer.jsonl");
    const INTERLEAVED: &str = include_str!("../../../tests/fixtures/cdr/interleaved_calls.jsonl");
    const NO_ANSWER: &str = include_str!("../../../tests/fixtures/cdr/internal_no_answer.jsonl");
    const NO_ROUTE: &str = include_str!("../../../tests/fixtures/cdr/inbound_no_route.jsonl");
    // Eventi registrati da Asterisk 22.11 nel test di installazione (sezione
    // 16f), filtrati ai tipi che il collettore legge; numeri solo interni.
    const REAL_BLIND: &str =
        include_str!("../../../tests/fixtures/cdr/blind_transfer_asterisk22.jsonl");
    const REAL_CANCEL: &str =
        include_str!("../../../tests/fixtures/cdr/caller_cancel_asterisk22.jsonl");
    const REAL_LOST: &str =
        include_str!("../../../tests/fixtures/cdr/lost_in_queue_cancel_asterisk22.jsonl");
    // Postazioni condivise e cellulare (Fase 2): eventi sintetici con i
    // marcatori del dialplan generato (`config_gen.rs`) e i nomi dei canali
    // `Local` di Asterisk 22.
    const DESK: &str = include_str!("../../../tests/fixtures/cdr/hotdesk_occupied_call.jsonl");
    const DESK_OUT: &str = include_str!("../../../tests/fixtures/cdr/hotdesk_outbound_call.jsonl");
    const MOBILE: &str = include_str!("../../../tests/fixtures/cdr/mobile_answers.jsonl");
    const MOBILE_INBOUND: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_answers_inbound.jsonl");
    const MOBILE_MISSED: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_no_answer_phone_answers.jsonl");
    // Registrati da Asterisk 22.11 con il dialplan generato (prova del Task 4,
    // `shots/task4-real`): due istanze nello stesso container, una fa da
    // PBX, l'altra da telefoni, cellulari e provider. Numeri finti.
    const REAL_MOBILE_ANSWERS: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_answers_asterisk22.jsonl");
    const REAL_TWO_PHONES_ANSWER: &str =
        include_str!("../../../tests/fixtures/cdr/two_phones_second_answers_asterisk22.jsonl");
    const REAL_TWO_PHONES_NOBODY: &str =
        include_str!("../../../tests/fixtures/cdr/two_phones_nobody_answers_asterisk22.jsonl");
    const REAL_MOBILE_PHONE: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_phone_answers_asterisk22.jsonl");
    const REAL_MOBILE_BUSY: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_busy_nobody_answers_asterisk22.jsonl");
    const REAL_MOBILE_UNREACHABLE: &str = include_str!(
        "../../../tests/fixtures/cdr/mobile_unreachable_phone_answers_asterisk22.jsonl"
    );
    const REAL_MOBILE_NOBODY: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_nobody_answers_asterisk22.jsonl");
    const REAL_MOBILE_DELAY: &str = include_str!(
        "../../../tests/fixtures/cdr/mobile_caller_gives_up_in_delay_asterisk22.jsonl"
    );
    const REAL_MOBILE_TOGETHER: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_together_asterisk22.jsonl");
    const REAL_MOBILE_INBOUND: &str =
        include_str!("../../../tests/fixtures/cdr/mobile_inbound_answers_asterisk22.jsonl");
    const REAL_DESK_TRANSFER_OLD: &str = include_str!(
        "../../../tests/fixtures/cdr/desk_blind_transfer_old_dialplan_asterisk22.jsonl"
    );
    const REAL_DESK_TRANSFER: &str =
        include_str!("../../../tests/fixtures/cdr/desk_blind_transfer_asterisk22.jsonl");
    const REAL_DESK_TRANSFER_EXTERNAL: &str =
        include_str!("../../../tests/fixtures/cdr/desk_blind_transfer_external_asterisk22.jsonl");
    const REAL_DESK_CALL: &str =
        include_str!("../../../tests/fixtures/cdr/desk_occupied_call_asterisk22.jsonl");
    // Fase 2, instradamento: registrazioni vere da Asterisk 22.11.
    const REAL_SCHEDULE_QUEUE: &str =
        include_str!("../../../tests/fixtures/cdr/schedule_matches_queue_asterisk22.jsonl");
    const REAL_SCHEDULE_OTHERWISE: &str =
        include_str!("../../../tests/fixtures/cdr/schedule_otherwise_extension_asterisk22.jsonl");
    const REAL_FAILOVER: &str =
        include_str!("../../../tests/fixtures/cdr/failover_answered_asterisk22.jsonl");
    const REAL_FAILOVER_BUSY: &str =
        include_str!("../../../tests/fixtures/cdr/failover_busy_asterisk22.jsonl");
    const REAL_FAILOVER_CONGESTED: &str =
        include_str!("../../../tests/fixtures/cdr/failover_all_congested_asterisk22.jsonl");
    const REAL_TRUNK_LIMIT: &str =
        include_str!("../../../tests/fixtures/cdr/trunk_limit_asterisk22.jsonl");

    // Fase 2, applicazioni di chiamata: registrazioni vere da Asterisk 22.11.
    const REAL_IVR_QUEUE: &str =
        include_str!("../../../tests/fixtures/cdr/ivr_choice_queue_asterisk22.jsonl");
    const REAL_RING_GROUP: &str =
        include_str!("../../../tests/fixtures/cdr/ring_group_second_member_asterisk22.jsonl");
    const REAL_QUEUE_WAIT: &str =
        include_str!("../../../tests/fixtures/cdr/queue_wait_answered_asterisk22.jsonl");
    const REAL_QUEUE_TIMEOUT: &str =
        include_str!("../../../tests/fixtures/cdr/queue_timeout_asterisk22.jsonl");
    const REAL_FOLLOW_ME: &str =
        include_str!("../../../tests/fixtures/cdr/follow_me_external_asterisk22.jsonl");
    const REAL_FOLLOW_ME_REFUSED: &str =
        include_str!("../../../tests/fixtures/cdr/follow_me_confirm_refused_asterisk22.jsonl");
    const REAL_RING_GROUP_REFUSED: &str =
        include_str!("../../../tests/fixtures/cdr/ring_group_confirm_refused_asterisk22.jsonl");

    /// 2026-11-09T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_794_214_800_000;

    /// 2026-10-30T09:00:00+0100 in millisecondi Unix.
    const NINE: i64 = 1_793_347_200_000;

    type StepView<'a> = (
        i64,
        &'a str,
        &'a str,
        bool,
        Option<&'a str>,
        Option<i64>,
        Option<&'a str>,
    );

    fn lines(fixture: &str) -> Vec<&str> {
        fixture.lines().filter(|l| !l.trim().is_empty()).collect()
    }

    fn event(line: &str) -> CallEvent {
        parse_call_event(line).unwrap_or_else(|| panic!("riga non valida: {line}"))
    }

    fn feed(collector: &mut Collector, lines: &[&str]) -> Vec<CompletedCall> {
        lines
            .iter()
            .flat_map(|line| collector.apply(event(line)))
            .collect()
    }

    fn run(fixture: &str) -> Vec<CompletedCall> {
        let mut collector = Collector::new();
        let calls = feed(&mut collector, &lines(fixture));
        assert!(collector.shutdown().is_empty(), "chiamate rimaste aperte");
        calls
    }

    fn one(fixture: &str) -> CompletedCall {
        let mut calls = run(fixture);
        assert_eq!(calls.len(), 1, "{calls:#?}");
        calls.remove(0)
    }

    fn steps(call: &CompletedCall) -> Vec<StepView<'_>> {
        for step in &call.steps {
            assert!(
                step.kind == "transfer" || step.from.is_none(),
                "from solo nei trasferimenti: {step:?}"
            );
        }
        call.steps
            .iter()
            .map(|s| {
                (
                    s.at_ms - call.started_ms,
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.subject_external,
                    s.outcome_text(),
                    s.duration_ms,
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    /// Indice della prima riga che contiene `needle`.
    fn index_of(lines: &[&str], needle: &str) -> usize {
        lines
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("nessuna riga con {needle}"))
    }

    /// Ultimo stato noto di ogni canale negli eventi `lines`.
    fn live_channels(lines: &[&str]) -> Vec<AriChannel> {
        let mut channels: HashMap<String, AriChannel> = HashMap::new();
        let mut destroyed = Vec::new();
        for line in lines {
            let v: Value = serde_json::from_str(line).unwrap();
            for key in ["channel", "caller", "peer"] {
                if let Some(c) = v.get(key).filter(|c| c.is_object()) {
                    let c: AriChannel = serde_json::from_value(c.clone()).unwrap();
                    channels.insert(c.id.clone(), c);
                }
            }
            if let CallEvent::Event {
                event: AriCallEvent::ChannelDestroyed { channel, .. },
                ..
            } = event(line)
            {
                destroyed.push(channel.id);
            }
        }
        let mut live: Vec<AriChannel> = channels
            .into_values()
            .filter(|c| !destroyed.contains(&c.id))
            .collect();
        live.sort_by(|a, b| a.id.cmp(&b.id));
        live
    }

    /// Gli eventi di `fixture` con il telefono dell'interno `number`
    /// sostituito dal suo browser (`PJSIP/acme-{n}.web-…`, `Dial` verso
    /// `acme-{n}.web`).
    fn from_browser(fixture: &str, number: &str) -> String {
        fixture
            .replace(
                &format!("\"PJSIP/acme-{number}-"),
                &format!("\"PJSIP/acme-{number}.web-"),
            )
            .replace(
                &format!("\"dialstring\":\"acme-{number}\""),
                &format!("\"dialstring\":\"acme-{number}.web\""),
            )
    }

    /// Il browser è l'interno nel registro: una chiamata fatta, risposta o
    /// trasferita dal browser dà lo stesso record di quella del telefono
    /// (chiamante, chiamato, chi risponde, squilli e `from` dei
    /// trasferimenti, da cui `search_extensions`).
    #[test]
    fn cdr_browser_is_extension() {
        for (fixture, name) in [
            (INTERNAL, "interna"),
            (BLIND, "cieco"),
            (ATTENDED, "consultazione"),
        ] {
            let phone = one(fixture);
            for number in ["100", "101", "102"] {
                let browser = from_browser(fixture, number);
                if browser == fixture {
                    continue;
                }
                let web = one(&browser);
                let what = format!("{name}, browser di {number}");
                assert!(
                    web.channels.iter().any(|c| c.endpoint.ends_with(".web")),
                    "{what}"
                );
                assert_eq!(web.direction, phone.direction, "{what}");
                assert_eq!(web.caller_number, phone.caller_number, "{what}");
                assert_eq!(web.callee_number, phone.callee_number, "{what}");
                assert_eq!(web.answered_by, phone.answered_by, "{what}");
                assert_eq!(web.outcome, phone.outcome, "{what}");
                assert_eq!(steps(&web), steps(&phone), "{what}");
                let from = |call: &CompletedCall| -> Vec<Option<String>> {
                    call.steps.iter().map(|s| s.from.clone()).collect()
                };
                assert_eq!(from(&web), from(&phone), "{what}");
            }
        }
        // Squillo del browser: un passo `ring` dell'interno.
        let call = one(&from_browser(INTERNAL, "101"));
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(
            call.steps
                .iter()
                .any(|s| s.kind == "ring" && s.subject == "101" && !s.subject_external)
        );
    }

    #[test]
    fn internal_answered() {
        let call = one(INTERNAL);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.started_ms, NINE + 600_000);
        assert_eq!(call.answered_ms, Some(NINE + 605_030));
        assert_eq!(call.ended_ms, NINE + 665_070);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.caller_name, "Mario");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(!call.incomplete);
        assert_eq!(call.channels.len(), 2);
        assert_eq!(call.channels[0].name, "PJSIP/acme-100-00000001");
        assert_eq!(call.channels[0].endpoint, "acme-100");
        assert_eq!(call.channels[0].context, "tenant-acme");
        assert_eq!(call.channels[1].endpoint, "acme-101");
        assert_eq!(
            steps(&call),
            [
                (30, "ring", "101", false, Some("risposto"), Some(5000), None),
                (
                    65_030,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// I passaggi nell'ordine della bozza della spec.
    #[test]
    fn inbound_queue_first_member_no_answer_second_answers() {
        let call = one(INBOUND_QUEUE);
        assert_eq!(call.linkedid, "1793348042.10");
        assert_eq!(call.started_ms, 1_793_348_042_000);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393331234567");
        assert_eq!(call.caller_name, "Rossi");
        assert_eq!(call.callee_number, "0612345678");
        assert_eq!(call.callee_name, "Centralino");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("202"));
        assert_eq!(call.answered_ms, Some(call.started_ms + 51_110));
        assert_eq!(call.ended_ms, call.started_ms + 272_040);
        assert!(!call.incomplete);
        assert_eq!(call.channels[0].context, "from-trunk-acme-Telecom");
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0612345678")
                ),
                (10, "inbound_route", "Centralino", false, None, None, None),
                (9_000, "queue_enter", "600", false, None, None, None),
                (
                    9_060,
                    "ring",
                    "201",
                    false,
                    Some("nessuna risposta"),
                    Some(20_000),
                    None
                ),
                (
                    29_110,
                    "ring",
                    "202",
                    false,
                    Some("risposto"),
                    Some(22_000),
                    None
                ),
                (
                    51_110,
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some(42_110),
                    None
                ),
                (
                    272_000,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn outbound_busy() {
        let call = one(OUTBOUND_BUSY);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.caller_number, "201");
        assert_eq!(call.caller_name, "Mario");
        assert_eq!(call.callee_number, "00442071234912");
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(call.answered_ms, None);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            steps(&call),
            [
                (
                    10,
                    "outbound_route",
                    "Internazionali",
                    false,
                    None,
                    None,
                    None
                ),
                (10, "outbound_trunk", "Telecom", false, None, None, None),
                (
                    40,
                    "ring",
                    "00442071234912",
                    true,
                    Some("occupato"),
                    Some(2_010),
                    None
                ),
                (
                    2_040,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("17 User busy")
                ),
            ]
        );
    }

    #[test]
    fn lost_in_queue() {
        // Il chiamante chiude mentre è in coda.
        let call = one(LOST_HANGUP);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "0612345679");
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(call.answered_ms, None);
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0612345679")
                ),
                (10, "inbound_route", "Assistenza", false, None, None, None),
                (20, "queue_enter", "600", false, None, None, None),
                (
                    60,
                    "ring",
                    "201",
                    false,
                    Some("nessuna risposta"),
                    Some(29_970),
                    None
                ),
                (
                    30_020,
                    "queue_leave",
                    "600",
                    false,
                    Some("persa"),
                    Some(30_000),
                    None
                ),
                (
                    30_020,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );

        // La coda scade (`QUEUESTATUS`) e il dialplan chiude.
        let call = one(LOST_TIMEOUT);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        let view = steps(&call);
        assert_eq!(
            view[3],
            (
                60,
                "ring",
                "201",
                false,
                Some("nessuna risposta"),
                Some(15_000),
                None
            )
        );
        assert_eq!(
            view[4],
            (
                60_020,
                "queue_leave",
                "600",
                false,
                Some("persa"),
                Some(60_000),
                None
            )
        );
        assert_eq!(view[5].1, "hangup");
        assert_eq!(view.len(), 6);
    }

    #[test]
    fn blind_transfer_is_one_record() {
        let call = one(BLIND);
        assert_eq!(call.linkedid, "1793348800.70");
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.channels.len(), 3);
        assert_eq!(call.ended_ms, call.started_ms + 83_100);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("risposto"),
                    Some(4_000),
                    None
                ),
                (
                    20_000,
                    "transfer",
                    "102",
                    false,
                    Some("Success"),
                    None,
                    Some("cieco")
                ),
                (
                    20_060,
                    "ring",
                    "102",
                    false,
                    Some("risposto"),
                    Some(3_000),
                    None
                ),
                (
                    83_060,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn blind_transfer_records_the_transferer() {
        let call = one(BLIND);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.from.as_deref(), Some("101"));
    }

    /// Il trasferimento verso un numero esterno passa da una rotta in
    /// uscita, ma la direzione resta quella di prima del trasferimento.
    #[test]
    fn blind_transfer_to_external_number_is_external() {
        let fixture = BLIND.replace("\"exten\":\"102\"", "\"exten\":\"0612345000\"");
        let all = lines(&fixture);
        let split = index_of(&all, "BridgeBlindTransfer") + 1;
        let transferee = live_channels(&all[..split])
            .into_iter()
            .find(|c| c.id == "1793348800.70")
            .unwrap();
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        let marker = CallEvent::Event {
            at_ms: NINE + 30 * 60_000 + 20_040,
            event: AriCallEvent::ChannelUserevent {
                channel: transferee,
                eventname: "YggStep".to_string(),
                userevent: [
                    ("kind", "outbound_route"),
                    ("route", "nazionali"),
                    ("trunk", "Telecom"),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            },
        };
        assert!(collector.apply(marker).is_empty());
        let mut calls = feed(&mut collector, &all[split..]);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.subject, "0612345000");
        assert!(transfer.subject_external);
        assert!(call.steps.iter().any(|s| s.kind == "outbound_route"));
        assert_eq!(call.direction, Direction::Internal);
    }

    /// Il `Dial` finale arriva dopo la distruzione del peer (Stasis non
    /// garantisce l'ordine fra canali): vince lo stato del `Dial`.
    #[test]
    fn late_final_dial_overrides_destroy_fallback() {
        let mut all = lines(OUTBOUND_BUSY);
        let dial = index_of(&all, "\"BUSY\"");
        let destroyed = index_of(&all, "ChannelDestroyed");
        assert_eq!(destroyed, dial + 1);
        all.swap(dial, destroyed);
        let mut collector = Collector::new();
        let mut calls = feed(&mut collector, &all);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(steps(&call), steps(&one(OUTBOUND_BUSY)));
    }

    /// I canali di `ygg-astdb` (accesso ad AstDB via ARI) non sono chiamate:
    /// nessun record, nessuna chiamata aperta, né dagli eventi né
    /// dall'istantanea di una connessione.
    #[test]
    fn astdb_channels_never_become_calls() {
        let channel = |id: &str, leg: u8, state: &str| -> AriChannel {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": format!("Local/answer@ygg-astdb-00000001;{leg}"),
                "state": state,
                "creationtime": "2026-11-08T10:00:00.000+0100",
                "channelvars": { "CHANNEL(linkedid)": "1800000000.1" },
            }))
            .unwrap()
        };
        let mut collector = Collector::new();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![channel("1800000000.9", 1, "Up")],
                })
                .is_empty()
        );
        let events = vec![
            AriCallEvent::ChannelCreated(channel("1800000000.1", 1, "Down")),
            AriCallEvent::ChannelCreated(channel("1800000000.2", 2, "Down")),
            AriCallEvent::ChannelStateChange(channel("1800000000.2", 2, "Up")),
            AriCallEvent::ChannelUserevent {
                channel: channel("1800000000.1", 1, "Up"),
                eventname: "YggAstDb".to_string(),
                userevent: [("req", "r1"), ("status", "ok")]
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: channel("1800000000.1", 1, "Up"),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: channel("1800000000.2", 2, "Up"),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        ];
        for (n, event) in events.into_iter().enumerate() {
            let at_ms = 1_800_000_000_000 + i64::try_from(n).unwrap();
            assert!(
                collector
                    .apply(CallEvent::Event { at_ms, event })
                    .is_empty()
            );
        }
        assert!(collector.calls.is_empty());
        assert!(collector.shutdown().is_empty());
    }

    /// Eventi tardivi di una chiamata già chiusa non aprono una chiamata
    /// fantasma; quelli di canali davvero sconosciuti sì (inizio a metà).
    #[test]
    fn late_events_of_closed_calls_are_ignored() {
        let all = lines(INTERNAL);
        let mut collector = Collector::new();
        assert_eq!(feed(&mut collector, &all).len(), 1);
        let state = all
            .iter()
            .find(|l| l.contains("ChannelStateChange"))
            .unwrap();
        assert!(feed(&mut collector, &[state]).is_empty());
        assert!(collector.shutdown().is_empty());

        let mut unknown = snapshot_channel();
        unknown.id = "1793347200.99".to_string();
        let calls = collector.apply(CallEvent::Event {
            at_ms: NINE,
            event: AriCallEvent::ChannelStateChange(unknown),
        });
        assert!(calls.is_empty());
        let calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].incomplete);
        assert_eq!(calls[0].outcome, OutcomeKind::Interrupted);
    }

    #[test]
    fn caller_gives_up_is_no_answer() {
        // Forma vista su Asterisk 22.11: il CANCEL di un chiamante PJSIP
        // chiude con la causa 127 ("Interworking, unspecified"), non 16; il
        // `Dial` finale è `CANCEL`. Resta "Non risposta", non "Fallita".
        let call = one(NO_ANSWER);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_ms, None);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("nessuna risposta"),
                    Some(15_010),
                    None
                ),
                (
                    15_030,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("127 Interworking, unspecified")
                ),
            ]
        );
    }

    /// Solo tipo, oggetto, esito e dettaglio: gli istanti reali variano.
    fn kinds(call: &CompletedCall) -> Vec<(&str, &str, Option<&str>, Option<&str>)> {
        call.steps
            .iter()
            .map(|s| {
                (
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.outcome_text(),
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    #[test]
    fn real_blind_transfer_by_refer_is_one_record() {
        // REFER di 101 verso 102: `BridgeBlindTransfer` sul canale di 101
        // (che Asterisk distrugge senza `ChannelHangupRequest`), poi il
        // canale di 100 esegue l'exten 102 e fa un `Dial` nuovo, sempre con
        // lo stesso `linkedid` in `channelvars`.
        let call = one(REAL_BLIND);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.channels.len(), 3);
        assert_eq!(
            kinds(&call),
            [
                ("ring", "101", Some("risposto"), None),
                ("transfer", "102", Some("Success"), Some("cieco")),
                ("ring", "102", Some("risposto"), None),
                ("hangup", "chiamante", None, Some("16 Normal Clearing")),
            ]
        );
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.from.as_deref(), Some("101"));
        assert!(!transfer.subject_external);
    }

    #[test]
    fn real_caller_cancel_is_no_answer() {
        let call = one(REAL_CANCEL);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(
            kinds(&call),
            [
                ("ring", "101", Some("nessuna risposta"), None),
                (
                    "hangup",
                    "chiamante",
                    None,
                    Some("127 Interworking, unspecified")
                ),
            ]
        );
    }

    #[test]
    fn real_caller_leaving_queue_is_lost_in_queue() {
        // app_queue pubblica i `Dial` del membro (dialstring
        // `PJSIP/acme-101`); con il chiamante che rinuncia non c'è
        // `QUEUESTATUS`: l'uscita dalla coda viene dal riaggancio.
        let call = one(REAL_LOST);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            kinds(&call),
            [
                ("queue_enter", "200", None, None),
                ("ring", "101", Some("nessuna risposta"), None),
                ("queue_leave", "200", Some("persa"), None),
                (
                    "hangup",
                    "chiamante",
                    None,
                    Some("127 Interworking, unspecified")
                ),
            ]
        );
    }

    #[test]
    fn inbound_without_number_has_no_callee_number() {
        // Visto su Asterisk 22.11: un provider con registrazione chiama la
        // Request-URI senza numero, il canale entra nell'exten `s` e il
        // marcatore della rotta porta un DID vuoto. Il chiamato resta il
        // nome della rotta, senza il finto numero "s".
        let fixture = INBOUND_QUEUE
            .replace("\"exten\":\"0612345678\"", "\"exten\":\"s\"")
            .replace("\"did\":\"0612345678\"", "\"did\":\"\"");
        let call = one(&fixture);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "");
        assert_eq!(call.callee_name, "Centralino");
        let entry = call
            .steps
            .iter()
            .find(|s| s.kind == "inbound_trunk")
            .unwrap();
        assert_eq!(entry.detail, None);
    }

    #[test]
    fn did_without_route_is_failed() {
        let call = one(NO_ROUTE);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.outcome, OutcomeKind::Failed);
        assert_eq!(call.callee_number, "0699999999");
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0699999999")
                ),
                (
                    10,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("1 Unallocated (unassigned) number")
                ),
            ]
        );
    }

    #[test]
    fn attended_transfer_is_one_record() {
        let call = one(ATTENDED);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.from.as_deref(), Some("101"));
        assert_eq!(call.linkedid, "1793349400.80");
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.channels.len(), 4);
        assert_eq!(call.ended_ms, call.started_ms + 95_040);
        assert!(!call.incomplete);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("risposto"),
                    Some(3_000),
                    None
                ),
                (
                    25_000,
                    "transfer",
                    "102",
                    false,
                    Some("Success"),
                    None,
                    Some("con consultazione")
                ),
                (
                    95_000,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// Dopo ogni ingresso in un bridge: attesa, ripresa e stato
    /// dell'endpoint del canale, allo stesso istante.
    fn with_hold_events(fixture: &str) -> Vec<String> {
        let mut out = Vec::new();
        for line in lines(fixture) {
            out.push(line.to_string());
            if !line.contains("\"ChannelEnteredBridge\"") {
                continue;
            }
            let v: Value = serde_json::from_str(line).unwrap();
            let at = v["timestamp"].clone();
            let channel = v["channel"].clone();
            let resource = endpoint_of(channel["name"].as_str().unwrap());
            out.push(
                json!({"type": "ChannelHold", "timestamp": at, "channel": channel,
                    "musicclass": "default"})
                .to_string(),
            );
            out.push(
                json!({"type": "EndpointStateChange", "timestamp": at,
                    "endpoint": {"technology": "PJSIP", "resource": resource,
                        "state": "online", "channel_ids": []}})
                .to_string(),
            );
            out.push(
                json!({"type": "ChannelUnhold", "timestamp": at, "channel": channel}).to_string(),
            );
        }
        out
    }

    #[test]
    fn new_variants_change_nothing() {
        for fixture in [INTERNAL, ATTENDED, BLIND] {
            let with = with_hold_events(fixture);
            let with: Vec<&str> = with.iter().map(String::as_str).collect();
            assert!(with.len() > lines(fixture).len());
            let mut collector = Collector::new();
            let calls = feed(&mut collector, &with);
            assert!(collector.shutdown().is_empty(), "chiamate rimaste aperte");
            assert_eq!(calls, run(fixture));
        }
    }

    #[test]
    fn peek_is_non_destructive() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ChannelEnteredBridge\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        assert_eq!(collector.peek("nessuna"), None);
        let snapshot = collector.peek("1793347200.1").expect("chiamata aperta");
        assert_eq!(collector.peek("1793347200.1"), Some(snapshot.clone()));
        assert_eq!(snapshot.linkedid, "1793347200.1");
        assert_eq!(snapshot.answered_ms, Some(NINE + 605_030));
        assert_eq!(snapshot.ended_ms, NINE + 605_050);
        assert_eq!(snapshot.answered_by.as_deref(), Some("101"));
        assert_eq!(snapshot.outcome, OutcomeKind::Answered);
        let ring = snapshot.steps.iter().find(|s| s.kind == "ring").unwrap();
        assert_eq!(ring.subject, "101");
        assert_eq!(ring.outcome_text(), Some("risposto"));
        // Lo stesso flusso, dopo il `peek`, chiude la chiamata come senza.
        let mut calls = feed(&mut collector, &all[split..]);
        assert!(collector.shutdown().is_empty());
        assert_eq!(calls.len(), 1);
        assert_eq!(calls.remove(0), one(INTERNAL));
        assert_eq!(collector.peek("1793347200.1"), None);
    }

    #[test]
    fn call_of_channel_follows_merge() {
        let all = lines(ATTENDED);
        let transfer = index_of(&all, "\"BridgeAttendedTransfer\"");
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..transfer]).is_empty());
        assert_eq!(collector.call_of_channel("nessuno"), None);
        assert_eq!(
            collector.call_of_channel("1793349400.81"),
            Some("1793349400.80")
        );
        assert_eq!(
            collector.call_of_channel("1793349410.83"),
            Some("1793349410.82")
        );
        assert!(feed(&mut collector, &all[transfer..=transfer]).is_empty());
        assert_eq!(
            collector.call_of_channel("1793349410.83"),
            Some("1793349400.80")
        );
        assert!(collector.peek("1793349410.82").is_none());
        assert!(collector.peek("1793349400.80").is_some());
    }

    #[test]
    fn interleaved_calls_stay_separate() {
        let calls = run(INTERLEAVED);
        assert_eq!(calls.len(), 2, "{calls:#?}");
        // La chiamata occupata finisce per prima.
        assert_eq!(calls[0].linkedid, "1793347200.60");
        assert_eq!(calls[1].linkedid, "1793347200.50");
        let busy = one(OUTBOUND_BUSY);
        let internal = one(INTERNAL);
        assert_eq!(steps(&calls[0]), steps(&busy));
        assert_eq!(steps(&calls[1]), steps(&internal));
        assert_eq!(calls[0].outcome, OutcomeKind::Busy);
        assert_eq!(calls[1].outcome, OutcomeKind::Answered);
        assert_eq!(calls[0].channels.len(), 2);
        assert_eq!(calls[1].channels.len(), 2);
    }

    #[test]
    fn missing_linkedid_groups_dial_peer_with_caller() {
        let fixture = INTERNAL.replace(
            r#""channelvars":{"CHANNEL(linkedid)":"1793347200.1"}"#,
            r#""channelvars":{}"#,
        );
        assert!(!fixture.contains("CHANNEL(linkedid)"));
        let call = one(&fixture);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.channels.len(), 2);
        assert_eq!(steps(&call), steps(&one(INTERNAL)));
    }

    #[test]
    fn disconnect_marks_open_calls_incomplete() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ANSWER\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        assert!(collector.apply(CallEvent::Disconnected).is_empty());
        let channels = live_channels(&all[..split]);
        assert_eq!(channels.len(), 2);
        assert!(
            collector
                .apply(CallEvent::Connected { channels })
                .is_empty()
        );
        let mut calls = feed(&mut collector, &all[split..]);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert!(call.incomplete);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(steps(&call), steps(&one(INTERNAL)));
    }

    #[test]
    fn reconnect_closes_vanished_calls_as_interrupted() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ANSWER\"") + 1;
        let mut collector = Collector::new();
        feed(&mut collector, &all[..split]);
        assert!(collector.apply(CallEvent::Disconnected).is_empty());
        let mut calls = collector.apply(CallEvent::Connected { channels: vec![] });
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.outcome, OutcomeKind::Interrupted);
        assert!(call.incomplete);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        // Fine = ultimo evento visto (la risposta).
        assert_eq!(call.ended_ms, NINE + 605_030);
        assert!(call.steps.iter().all(|s| s.kind != "hangup"));
        assert!(collector.shutdown().is_empty());
    }

    fn snapshot_channel() -> AriChannel {
        serde_json::from_value(json!({
            "id": "1793347200.9",
            "name": "PJSIP/acme-100-00000009",
            "state": "Up",
            "caller": {"name": "Mario", "number": "100"},
            "connected": {"name": "", "number": "101"},
            "dialplan": {"context": "tenant-acme", "exten": "101", "priority": 1},
            "creationtime": "2026-10-30T09:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.9"}
        }))
        .unwrap()
    }

    #[test]
    fn unknown_channel_in_snapshot_opens_incomplete_call() {
        let mut collector = Collector::new();
        let channel = snapshot_channel();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![channel.clone()]
                })
                .is_empty()
        );
        let mut calls = collector.apply(CallEvent::Event {
            at_ms: NINE + 30_000,
            event: AriCallEvent::ChannelDestroyed {
                channel,
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        });
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.linkedid, "1793347200.9");
        assert!(call.incomplete);
        assert_eq!(call.started_ms, NINE);
        assert_eq!(call.ended_ms, NINE + 30_000);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.channels[0].name, "PJSIP/acme-100-00000009");
        assert!(collector.shutdown().is_empty());
    }

    /// Fix I1 (review finale): i canali sconosciuti dell'istantanea si
    /// aprono nell'ordine di creazione, non in quello di `GET /channels`:
    /// la gamba dal trunk resta il primo canale e la chiamata è in entrata.
    #[test]
    fn snapshot_channels_open_in_creation_order() {
        let trunk: AriChannel = serde_json::from_value(json!({
            "id": "1793347200.30",
            "name": "PJSIP/acme-Telecom-00000030",
            "state": "Up",
            "caller": {"name": "Rossi", "number": "+393331234567"},
            "connected": {"name": "Anna", "number": "201"},
            "dialplan": {"context": "from-trunk-acme-Telecom", "exten": "0612345678", "priority": 3},
            "creationtime": "2026-10-30T09:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.30"}
        }))
        .unwrap();
        let leg: AriChannel = serde_json::from_value(json!({
            "id": "1793347200.31",
            "name": "PJSIP/acme-201-00000031",
            "state": "Up",
            "caller": {"name": "Rossi", "number": "+393331234567"},
            "connected": {"name": "", "number": ""},
            "dialplan": {"context": "tenant-acme", "exten": "201", "priority": 1},
            "creationtime": "2026-10-30T09:00:00.050+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.30"}
        }))
        .unwrap();
        let mut collector = Collector::new();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![leg.clone(), trunk.clone()]
                })
                .is_empty()
        );
        let mut calls = Vec::new();
        for channel in [leg, trunk] {
            calls.extend(collector.apply(CallEvent::Event {
                at_ms: NINE + 30_000,
                event: AriCallEvent::ChannelDestroyed {
                    channel,
                    cause: 16,
                    cause_txt: "Normal Clearing".to_string(),
                },
            }));
        }
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert!(call.incomplete);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.channels[0].name, "PJSIP/acme-Telecom-00000030");
        assert_eq!(call.callee_number, "0612345678");
    }

    /// Fix I1 (review finale): una chiamata vista solo dall'istantanea, con
    /// il primo canale in un context `tenant-{slug}-out_{n}`, è in uscita
    /// anche senza il marcatore della rotta.
    #[test]
    fn snapshot_channel_in_an_outbound_route_context_is_outbound() {
        let mut channel = snapshot_channel();
        if let Some(dialplan) = channel.dialplan.as_mut() {
            dialplan.context = "tenant-acme-out_10".to_string();
            dialplan.exten = "00442071234912".to_string();
        }
        let mut collector = Collector::new();
        collector.apply(CallEvent::Connected {
            channels: vec![channel],
        });
        let mut calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.callee_number, "00442071234912");
    }

    /// Fix I2 (review finale): in uscita il chiamato è il numero mandato
    /// al trunk (dopo `strip` e `prepend` della rotta), non quello composto
    /// con il prefisso d'accesso.
    #[test]
    fn outbound_callee_is_the_number_sent_to_the_trunk() {
        // Rotta `_0X.` con strip=1 e prepend=39: composto 00612345678,
        // al trunk 390612345678.
        let fixture = OUTBOUND_BUSY
            .replace("00442071234912@acme-Telecom", "390612345678@acme-Telecom")
            .replace("00442071234912", "00612345678");
        let call = one(&fixture);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.callee_number, "390612345678");
        let ring = call.steps.iter().find(|s| s.kind == "ring").unwrap();
        assert_eq!(ring.subject, "390612345678");
    }

    #[test]
    fn shutdown_closes_open_calls() {
        let all = lines(INBOUND_QUEUE);
        let split = index_of(&all, "\"RINGING\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        let mut calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Interrupted);
        assert!(call.incomplete);
        assert_eq!(call.direction, Direction::Inbound);
        let kinds: Vec<&str> = call.steps.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["inbound_trunk", "inbound_route", "queue_enter", "ring"]
        );
        assert!(collector.shutdown().is_empty());
    }

    /// Chiamata da una postazione occupata: il chiamante è l'occupante, il
    /// percorso comincia con la postazione.
    #[test]
    fn occupied_desk_calls_as_the_occupant() {
        let call = one(DESK);
        assert_eq!(call.started_ms, TEN);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.caller_name, "");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        // Il canale resta quello della postazione.
        assert_eq!(call.channels[0].endpoint, "acme-200");
        assert_eq!(call.channels[0].caller_number, "200");
        assert_eq!(
            steps(&call),
            [
                (10, "hotdesk", "200", false, None, None, Some("100")),
                (30, "ring", "101", false, Some("risposto"), Some(5000), None),
                (
                    65_030,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn occupied_desk_outbound_call_is_the_occupant() {
        let call = one(DESK_OUT);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "0612345678");
        let kinds: Vec<&str> = call.steps.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "hotdesk",
                "outbound_route",
                "outbound_trunk",
                "ring",
                "hangup"
            ]
        );
    }

    /// Un marcatore `hotdesk` che non viene dal primo canale (per esempio
    /// da una parte trasferita) non cambia il chiamante.
    #[test]
    fn hotdesk_marker_of_another_channel_keeps_the_caller() {
        let all = lines(DESK);
        let marker = index_of(&all, "\"kind\":\"hotdesk\"");
        let moved = all[marker].replace(
            r#""channel":{"id":"1793955600.1","name":"PJSIP/acme-200-00000001""#,
            r#""channel":{"id":"1793955600.2","name":"PJSIP/acme-101-00000002""#,
        );
        assert_ne!(moved, all[marker]);
        let mut events: Vec<&str> = all.clone();
        events.remove(marker);
        let peer_created = index_of(&events, "\"ChannelCreated\"") + 1;
        let peer_created = peer_created
            + events[peer_created..]
                .iter()
                .position(|l| l.contains("\"ChannelCreated\""))
                .unwrap();
        events.insert(peer_created + 1, &moved);
        let mut collector = Collector::new();
        let mut calls = feed(&mut collector, &events);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.caller_number, "200");
        assert!(!call.steps.iter().any(|s| s.kind == "hotdesk"));
    }

    /// Un marcatore `hotdesk` con una postazione diversa dall'endpoint del
    /// primo canale non vale: niente occupante né passaggio.
    #[test]
    fn hotdesk_marker_for_another_desk_is_ignored() {
        let fixture = DESK.replace("\"desk\":\"200\"", "\"desk\":\"201\"");
        assert_ne!(fixture, DESK);
        let call = one(&fixture);
        assert_eq!(call.caller_number, "200");
        assert!(!call.steps.iter().any(|s| s.kind == "hotdesk"));
    }

    /// Chiamata interna all'interno 100 con cellulare: risponde il
    /// cellulare. Un solo record, interno, con lo squillo del cellulare
    /// come passaggio `ring` della stessa chiamata e nessuna rotta in uscita.
    #[test]
    fn mobile_answers_inside_the_same_call() {
        let call = one(MOBILE);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "101");
        assert_eq!(call.callee_number, "100");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_ms, Some(TEN + 12_010));
        // Ha risposto il cellulare dell'interno 100.
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(call.channels.len(), 5);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "100",
                    false,
                    Some("nessuna risposta"),
                    Some(11_990),
                    None
                ),
                (
                    5_040,
                    "ring",
                    "0331234567",
                    true,
                    Some("risposto"),
                    Some(6_970),
                    Some("cellulare")
                ),
                (
                    72_000,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// Da una rotta in entrata la chiamata resta in entrata.
    #[test]
    fn mobile_answers_an_inbound_call() {
        let call = one(MOBILE_INBOUND);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393471112222");
        assert_eq!(call.callee_number, "111");
        assert_eq!(call.callee_name, "Diretta");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        let kinds: Vec<(&str, &str)> = call
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("inbound_trunk", "prov"),
                ("inbound_route", "Diretta"),
                ("ring", "100"),
                ("ring", "0331234567"),
                ("hangup", "chiamato"),
            ]
        );
    }

    /// Il cellulare squilla, ma risponde il telefono dell'interno.
    #[test]
    fn phone_answers_while_the_mobile_rings() {
        let call = one(MOBILE_MISSED);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(call.answered_ms, Some(TEN + 8_000));
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "100",
                    false,
                    Some("risposto"),
                    Some(7_970),
                    None
                ),
                (
                    5_040,
                    "ring",
                    "0331234567",
                    true,
                    Some("nessuna risposta"),
                    Some(2_970),
                    Some("cellulare")
                ),
                (
                    60_000,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// Senza `linkedid` le due gambe del canale `Local` e il trunk del
    /// cellulare restano nella chiamata dell'interno: un solo record.
    #[test]
    fn mobile_without_linkedid_is_one_record() {
        let fixture = MOBILE.replace(
            r#""channelvars":{"CHANNEL(linkedid)":"1793955600.1"}"#,
            r#""channelvars":{}"#,
        );
        assert!(!fixture.contains("CHANNEL(linkedid)"));
        let call = one(&fixture);
        assert_eq!(call.linkedid, "1793955600.1");
        assert_eq!(call.channels.len(), 5);
        assert_eq!(steps(&call), steps(&one(MOBILE)));
    }

    /// La fixture senza `linkedid` in nessun canale.
    fn without_linkedid(fixture: &str) -> String {
        let marker = "\"channelvars\":{\"CHANNEL(linkedid)\":\"";
        let mut out = String::new();
        let mut rest = fixture;
        while let Some(start) = rest.find(marker) {
            out.push_str(&rest[..start]);
            out.push_str("\"channelvars\":{}");
            let after = &rest[start + marker.len()..];
            let end = after.find("\"}").unwrap();
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        assert!(!out.contains("CHANNEL(linkedid)"));
        out
    }

    /// Passaggi senza i tempi: tipo, soggetto, esterno, esito, dettaglio.
    type PathStep<'a> = (&'a str, &'a str, bool, Option<&'a str>, Option<&'a str>);

    fn path(call: &CompletedCall) -> Vec<PathStep<'_>> {
        call.steps
            .iter()
            .map(|s| {
                (
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.subject_external,
                    s.outcome_text(),
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    const NO: Option<&str> = None;

    /// Revisione C1 (sequenza vera, dialplan prima della correzione): la
    /// postazione occupata risponde a una chiamata dal trunk e trasferisce
    /// alla cieca; il trunk passa dal context della postazione e incontra
    /// il marcatore `hotdesk`. Il chiamante resta il numero esterno.
    #[test]
    fn real_desk_blind_transfer_keeps_the_external_caller() {
        let all = lines(REAL_DESK_TRANSFER_OLD);
        let marker = index_of(&all, "\"kind\":\"hotdesk\"");
        assert!(
            all[marker].contains("PJSIP/acme-prov-"),
            "marcatore sul trunk"
        );
        for fixture in [REAL_DESK_TRANSFER_OLD, REAL_DESK_TRANSFER] {
            let call = one(fixture);
            assert_eq!(call.direction, Direction::Inbound);
            assert_eq!(call.caller_number, "+393471112222");
            assert_eq!(call.callee_number, "111");
            assert_eq!(call.outcome, OutcomeKind::Answered);
            // Ha risposto la postazione occupata da 100.
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(
                call.steps
                    .iter()
                    .map(|s| s.kind.as_str())
                    .collect::<Vec<_>>(),
                [
                    "inbound_trunk",
                    "inbound_route",
                    "ring",
                    "ring",
                    "transfer",
                    "ring",
                    "hangup"
                ],
                "{:?}",
                path(&call)
            );
        }
    }

    #[test]
    fn real_occupied_desk_calls_as_the_occupant() {
        let call = one(REAL_DESK_CALL);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            path(&call),
            [
                ("hotdesk", "200", false, NO, Some("100")),
                ("ring", "101", false, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Risponde il cellulare; dopo la risposta Asterisk ottimizza il canale
    /// `Local` (le due gambe spariscono subito): chi chiude è il cellulare.
    #[test]
    fn real_mobile_answers_after_local_optimization() {
        let call = one(REAL_MOBILE_ANSWERS);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "101");
        assert_eq!(call.callee_number, "100");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("risposto"),
                    Some("cellulare")
                ),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
        let mobile = &call.steps[1];
        assert_eq!(mobile.at_ms - call.started_ms, 5_014);
        assert_eq!(mobile.duration_ms, Some(3_009));
    }

    #[test]
    fn real_phone_answers_while_the_mobile_rings() {
        for fixture in [
            REAL_MOBILE_PHONE.to_string(),
            without_linkedid(REAL_MOBILE_PHONE),
        ] {
            let call = one(&fixture);
            assert_eq!(call.direction, Direction::Internal);
            assert_eq!(call.outcome, OutcomeKind::Answered);
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(call.channels.len(), 5);
            assert_eq!(
                path(&call),
                [
                    ("ring", "100", false, Some("risposto"), NO),
                    (
                        "ring",
                        "0331234567",
                        true,
                        Some("nessuna risposta"),
                        Some("cellulare")
                    ),
                    ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
                ]
            );
        }
    }

    /// Revisione I1: il cellulare occupato mentre il telefono squilla non
    /// fa "occupato" la chiamata né chiude al posto del chiamante.
    #[test]
    fn real_busy_mobile_while_the_phone_rings() {
        let call = one(REAL_MOBILE_BUSY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("occupato"),
                    Some("cellulare")
                ),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    #[test]
    fn real_unreachable_mobile_then_the_phone_answers() {
        let call = one(REAL_MOBILE_UNREACHABLE);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("risposto"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("non raggiungibile"),
                    Some("cellulare")
                ),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Il cellulare non raggiungibile e poi nessuna risposta dal telefono:
    /// la chiamata è "nessuna risposta", chiusa dal chiamante.
    #[test]
    fn unreachable_mobile_then_nobody_answers() {
        let all = lines(REAL_MOBILE_UNREACHABLE);
        let answer = index_of(&all, "\"dialstatus\":\"ANSWER\"");
        // Il chiamante rinuncia invece della risposta del telefono: gli
        // eventi di chiusura sono quelli di `REAL_MOBILE_NOBODY` per lo
        // stesso schema di canali, qui ricostruiti a mano.
        let caller = event(all[0]);
        let CallEvent::Event {
            event: AriCallEvent::ChannelCreated(caller),
            at_ms,
        } = caller
        else {
            panic!("primo evento: ChannelCreated");
        };
        let phone_line = all[index_of(&all, "PJSIP/acme-100-")];
        let CallEvent::Event {
            event: AriCallEvent::ChannelCreated(phone),
            ..
        } = event(phone_line)
        else {
            panic!("telefono");
        };
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..answer]).is_empty());
        let end = at_ms + 12_000;
        let mut done = Vec::new();
        for (n, ev) in [
            AriCallEvent::ChannelHangupRequest {
                channel: caller.clone(),
                cause: Some(19),
            },
            AriCallEvent::Dial {
                caller: Some(caller.clone()),
                peer: phone.clone(),
                dialstring: String::new(),
                dialstatus: "CANCEL".to_string(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: phone,
                cause: 19,
                cause_txt: "User alerting, no answer".to_string(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: caller,
                cause: 19,
                cause_txt: "User alerting, no answer".to_string(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            done.extend(collector.apply(CallEvent::Event {
                at_ms: end + i64::try_from(n).unwrap(),
                event: ev,
            }));
        }
        assert_eq!(done.len(), 1);
        let call = &done[0];
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(
            path(call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("non raggiungibile"),
                    Some("cellulare")
                ),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    #[test]
    fn real_nobody_answers_is_no_answer_closed_by_the_caller() {
        let call = one(REAL_MOBILE_NOBODY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("nessuna risposta"),
                    Some("cellulare")
                ),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    /// Il chiamante chiude durante il ritardo: il cellulare non ha mai
    /// squillato e non compare.
    #[test]
    fn real_caller_gives_up_during_the_mobile_delay() {
        let call = one(REAL_MOBILE_DELAY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.channels.len(), 4);
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    /// Modalità "insieme": il marcatore `ring` arriva subito; anche prima
    /// del `Dial` dell'interno (revisione M2) il passaggio è lo stesso.
    #[test]
    fn real_mobile_together_in_both_orders() {
        let all = lines(REAL_MOBILE_TOGETHER);
        let dial = index_of(&all, "\"dialstring\":\"0332222222@tenant-acme-mob_102\"");
        let marker = index_of(&all, "\"kind\":\"ring\"");
        assert!(dial < marker, "nella registrazione il Dial viene prima");
        let mut reordered = all.clone();
        let line = reordered.remove(marker);
        reordered.insert(dial, line);
        let expected = [
            ("ring", "102", false, Some("nessuna risposta"), NO),
            (
                "ring",
                "0332222222",
                true,
                Some("risposto"),
                Some("cellulare"),
            ),
            ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
        ];
        for events in [all, reordered] {
            let mut collector = Collector::new();
            let mut calls = feed(&mut collector, &events);
            assert!(collector.shutdown().is_empty());
            assert_eq!(calls.len(), 1);
            let call = calls.remove(0);
            assert_eq!(call.direction, Direction::Internal);
            assert_eq!(call.answered_by.as_deref(), Some("102"));
            assert_eq!(path(&call), expected);
        }
    }

    #[test]
    fn real_mobile_answers_an_inbound_call_with_and_without_linkedid() {
        for fixture in [
            REAL_MOBILE_INBOUND.to_string(),
            without_linkedid(REAL_MOBILE_INBOUND),
        ] {
            let call = one(&fixture);
            assert_eq!(call.direction, Direction::Inbound);
            assert_eq!(call.caller_number, "+393471112222");
            assert_eq!(call.callee_number, "111");
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(call.channels.len(), 5);
            assert_eq!(
                path(&call),
                [
                    ("inbound_trunk", "prov", false, NO, Some("111")),
                    ("inbound_route", "diretta", false, NO, NO),
                    ("ring", "100", false, Some("nessuna risposta"), NO),
                    (
                        "ring",
                        "0331234567",
                        true,
                        Some("risposto"),
                        Some("cellulare")
                    ),
                    ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
                ]
            );
        }
    }

    /// `answered_by` va all'interno composto solo se nello stesso `Dial`
    /// ha squillato anche quell'interno: senza lo squillo verso 100, chi
    /// risponde (la postazione 200) risponde per sé.
    #[test]
    fn answered_by_needs_a_ring_to_the_dialed_extension() {
        let events: Vec<&str> = lines(REAL_DESK_TRANSFER)
            .into_iter()
            .filter(|l| {
                !(l.contains("\"type\":\"Dial\"") && l.contains("\"name\":\"PJSIP/acme-100-"))
            })
            .collect();
        let mut collector = Collector::new();
        let mut calls = feed(&mut collector, &events);
        assert!(collector.shutdown().is_empty());
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert!(
            !call
                .steps
                .iter()
                .any(|s| s.kind == "ring" && s.subject == "100")
        );
        assert_eq!(call.answered_by.as_deref(), Some("200"));
    }

    /// La postazione occupata da 100 trasferisce alla cieca un esterno
    /// verso un numero esterno: la parte trasferita esce con la classe
    /// dell'occupante e il suo CallerID; il registro resta una chiamata in
    /// entrata dal suo numero, senza passaggio `hotdesk`.
    #[test]
    fn real_desk_blind_transfer_to_an_external_number() {
        let call = one(REAL_DESK_TRANSFER_EXTERNAL);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393471112222");
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        let kinds: Vec<(&str, &str, bool)> = call
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str(), s.subject_external))
            .collect();
        assert_eq!(
            kinds,
            [
                ("inbound_trunk", "prov", false),
                ("inbound_route", "diretta", false),
                ("ring", "100", false),
                ("ring", "200", false),
                ("transfer", "0612345678", true),
                ("outbound_route", "nazionali", false),
                ("outbound_trunk", "prov", false),
                ("ring", "0612345678", true),
                ("hangup", "chiamato", false),
            ]
        );
    }

    /// Due telefoni registrati sullo stesso interno (Asterisk 22.11, un
    /// canale per contatto, `Dial` verso `acme-100/sip:…`): un solo passaggio
    /// `ring` per l'interno, dal primo squillo all'ultima chiusura;
    /// risponde il secondo telefono, `answered_by` resta l'interno.
    #[test]
    fn real_two_phones_are_one_ring_answered_by_the_extension() {
        for fixture in [
            REAL_TWO_PHONES_ANSWER.to_string(),
            // ANSWER prima del CANCEL dell'altro telefono.
            swapped_dials(REAL_TWO_PHONES_ANSWER, "\"CANCEL\"", "\"ANSWER\""),
            without_linkedid(REAL_TWO_PHONES_ANSWER),
        ] {
            let call = one(&fixture);
            assert_eq!(call.direction, Direction::Internal);
            assert_eq!(call.outcome, OutcomeKind::Answered);
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(
                path(&call),
                [
                    ("ring", "100", false, Some("risposto"), NO),
                    ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
                ]
            );
            assert_eq!(call.steps[0].duration_ms, Some(3005));
        }
    }

    /// Due telefoni, nessuno risponde e il chiamante rinuncia: un solo
    /// squillo "nessuna risposta" lungo quanto i due.
    #[test]
    fn real_two_phones_nobody_answers_is_one_ring() {
        let call = one(REAL_TWO_PHONES_NOBODY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            path(&call)[0],
            ("ring", "100", false, Some("nessuna risposta"), NO)
        );
        assert_eq!(path(&call).iter().filter(|s| s.0 == "ring").count(), 1);
        assert_eq!(call.steps[0].duration_ms, Some(6005));
    }

    /// Due telefoni dello stesso interno, uno occupato e uno non
    /// raggiungibile: "non raggiungibile", sempre (l'esito non dipende
    /// dall'ordine in cui la mappa degli squilli restituisce i telefoni).
    #[test]
    fn busy_and_unreachable_phones_are_unreachable() {
        let fixture = REAL_TWO_PHONES_NOBODY
            .lines()
            .map(|l| {
                if l.contains("\"type\":\"Dial\"") && l.contains("\"CANCEL\"") {
                    if l.contains("acme-100-0000000d") {
                        l.replace("\"CANCEL\"", "\"BUSY\"")
                    } else {
                        l.replace("\"CANCEL\"", "\"CHANUNAVAIL\"")
                    }
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        for _ in 0..32 {
            let call = one(&fixture);
            assert_eq!(
                path(&call)[0],
                ("ring", "100", false, Some("non raggiungibile"), NO)
            );
        }
    }

    /// Due squilli allo stesso interno uno dopo l'altro (il secondo comincia
    /// quando il primo è già chiuso, come una coda che riprova lo stesso
    /// membro) restano due passaggi: si uniscono solo squilli aperti insieme
    /// dallo stesso canale. Sequenza vera riordinata: gli eventi del secondo
    /// telefono (`…-0000000e`) prima della chiusura passano dopo quella del
    /// primo.
    #[test]
    fn sequential_rings_to_the_same_extension_stay_separate() {
        let mut rows = lines(REAL_TWO_PHONES_NOBODY);
        let second = |l: &&str| {
            l.contains("\"type\":\"Dial\"")
                && l.contains("acme-100-0000000e")
                && !l.contains("CANCEL")
        };
        let moved: Vec<&str> = rows.iter().copied().filter(second).collect();
        rows.retain(|l| !second(l));
        let closed = rows
            .iter()
            .position(|l| {
                l.contains("\"type\":\"Dial\"")
                    && l.contains("acme-100-0000000d")
                    && l.contains("CANCEL")
            })
            .unwrap();
        for (offset, row) in moved.into_iter().enumerate() {
            rows.insert(closed + 1 + offset, row);
        }
        let call = one(&rows.join("\n"));
        let rings: Vec<_> = path(&call).into_iter().filter(|s| s.0 == "ring").collect();
        assert_eq!(
            rings,
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                ("ring", "100", false, Some("nessuna risposta"), NO),
            ]
        );
    }

    /// La riga del `Dial` finale con `first` viene spostata dopo quella con
    /// `second` (stessa sequenza, ordine inverso delle due risposte).
    fn swapped_dials(fixture: &str, first: &str, second: &str) -> String {
        let mut rows: Vec<&str> = lines(fixture);
        let a = rows
            .iter()
            .position(|l| l.contains("\"type\":\"Dial\"") && l.contains(first))
            .unwrap();
        let b = rows
            .iter()
            .position(|l| l.contains("\"type\":\"Dial\"") && l.contains(second))
            .unwrap();
        let row = rows.remove(a);
        let b = if a < b { b } else { b + 1 };
        rows.insert(b, row);
        rows.join("\n")
    }

    // --- Fase 2, instradamento: orari, failover, limite di canali ----------

    /// Entrata con regole: «Chiuso» non corrisponde, «Ufficio» sì e manda
    /// alla coda 600, dove risponde 101.
    #[test]
    fn real_schedule_decides_the_inbound_destination() {
        let call = one(REAL_SCHEDULE_QUEUE);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "555100");
        assert_eq!(call.callee_name, "centralino");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            path(&call),
            [
                ("inbound_trunk", "prov", false, NO, Some("555100")),
                ("inbound_route", "centralino", false, NO, NO),
                ("schedule", "Chiuso", false, Some("no"), Some("interno 101")),
                ("schedule", "Ufficio", false, Some("sì"), Some("coda 600")),
                ("queue_enter", "600", false, NO, NO),
                ("ring", "101", false, Some("risposto"), NO),
                ("queue_leave", "600", false, Some("risposta"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Nessun orario corrisponde: «altrimenti» (marcatore con `schedule`
    /// vuoto, arrivato da ARI come stringa vuota) verso l'interno 100.
    #[test]
    fn real_otherwise_decides_the_inbound_destination() {
        assert!(REAL_SCHEDULE_OTHERWISE.contains(r#""schedule":"","matched":"1""#));
        let call = one(REAL_SCHEDULE_OTHERWISE);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(
            path(&call),
            [
                ("inbound_trunk", "prov", false, NO, Some("555200")),
                ("inbound_route", "notte", false, NO, NO),
                ("schedule", "Chiuso", false, Some("no"), Some("coda 600")),
                ("schedule", "", false, Some("sì"), Some("interno 100")),
                ("ring", "100", false, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Failover: il trunk `dead` dà congestione, la chiamata esce da `prov`.
    /// Un solo record; il tentativo fallito è un passaggio `trunk_try` con
    /// il trunk successivo, non uno squillo.
    #[test]
    fn real_failover_to_the_second_trunk_is_one_record() {
        let call = one(REAL_FAILOVER);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.callee_number, "0200123");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Dopo il failover il secondo trunk dà occupato: si chiude lì e
    /// l'esito è quello dell'ultimo tentativo.
    #[test]
    fn real_failover_then_busy_is_busy() {
        let call = one(REAL_FAILOVER_BUSY);
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200126", true, Some("occupato"), NO),
                ("hangup", "chiamato", false, NO, Some("17 User busy")),
            ]
        );
    }

    /// Tutti i trunk in congestione: l'ultimo tentativo resta lo squillo
    /// non raggiungibile, la chiamata è fallita.
    #[test]
    fn real_all_trunks_congested_is_failed() {
        let call = one(REAL_FAILOVER_CONGESTED);
        assert_eq!(call.outcome, OutcomeKind::Failed);
        assert_eq!(call.callee_number, "0200125");
        assert_eq!(
            path(&call)[..5],
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                (
                    "trunk_try",
                    "prov",
                    false,
                    Some("congestionato"),
                    Some("prov2")
                ),
                ("outbound_trunk", "prov2", false, NO, NO),
                ("ring", "0200125", true, Some("non raggiungibile"), NO),
            ]
        );
        assert_eq!(call.steps.len(), 6, "{:#?}", call.steps);
        assert_eq!(call.steps[5].kind, "hangup");
    }

    /// Limite di un canale su `prov`, occupato da una chiamata in uscita:
    /// un'entrata su `prov` è rifiutata come occupato, un'uscita salta
    /// `prov` (pieno) ed esce da `prov2`.
    #[test]
    fn real_trunk_limit_refuses_inbound_and_skips_outbound() {
        let calls = run(REAL_TRUNK_LIMIT);
        assert_eq!(calls.len(), 3, "{calls:#?}");
        let by_id = |id: &str| {
            calls
                .iter()
                .find(|c| c.linkedid == id)
                .unwrap_or_else(|| panic!("nessuna chiamata {id}"))
        };
        let holding = by_id("1794712883.14");
        assert_eq!(holding.outcome, OutcomeKind::Answered);
        assert_eq!(
            path(holding)[..3],
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
            ]
        );

        let refused = by_id("1794712888.17");
        assert_eq!(refused.direction, Direction::Inbound);
        assert_eq!(refused.outcome, OutcomeKind::Busy);
        assert_eq!(refused.callee_number, "555100");
        assert_eq!(refused.callee_name, "");
        assert_eq!(
            path(refused),
            [
                ("inbound_trunk", "prov", false, NO, Some("555100")),
                ("trunk_full", "prov", false, NO, NO),
                ("hangup", "chiamante", false, NO, Some("17 User busy")),
            ]
        );

        let skipped = by_id("1794712892.18");
        assert_eq!(skipped.outcome, OutcomeKind::Answered);
        assert_eq!(
            path(skipped),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("trunk_try", "prov", false, Some("pieno"), Some("prov2")),
                ("outbound_trunk", "prov2", false, NO, NO),
                ("ring", "0200125", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Rotta con un solo trunk e il limite (il marcatore della rotta ha il
    /// trunk): pieno, la chiamata finisce in congestione e il percorso lo
    /// dice dopo l'uscita dal trunk della Fase 1.
    #[test]
    fn single_trunk_full_keeps_the_phase1_steps() {
        let mut rows = lines(REAL_FAILOVER_CONGESTED);
        // Solo il chiamante: rotta con `trunk: dead`, poi `dead` pieno.
        rows.retain(|l| l.contains("acme-101-0000000a") && !l.contains("\"type\":\"Dial\""));
        let fixture = rows
            .iter()
            .filter(|l| !l.contains("trunk_try"))
            .map(|l| {
                l.replace(
                    r#""route":"nazionali","trunk":"""#,
                    r#""route":"nazionali","trunk":"dead""#,
                )
            })
            .collect::<Vec<_>>();
        let marker = fixture
            .iter()
            .position(|l| l.contains("outbound_route"))
            .unwrap();
        let mut fixture = fixture;
        let full = fixture[marker].replace(
            r#""kind":"outbound_route","route":"nazionali","trunk":"dead""#,
            r#""kind":"trunk_try","trunk":"dead","status":"FULL""#,
        );
        fixture.insert(marker + 1, full);
        let call = one(&fixture.join("\n"));
        assert_eq!(call.outcome, OutcomeKind::Failed);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                ("outbound_trunk", "dead", false, NO, NO),
                ("trunk_try", "dead", false, Some("pieno"), NO),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("34 Circuit/channel congestion")
                ),
            ]
        );
    }

    /// `CHANUNAVAIL` con una causa di numero rifiutato (1, 3, 28) non fa
    /// failover: nessun passaggio `trunk_try`, resta lo squillo.
    #[test]
    fn refused_number_is_not_a_failover() {
        let fixture = REAL_FAILOVER_BUSY
            .replace(
                r#""status":"BUSY","cause":"17""#,
                r#""status":"CHANUNAVAIL","cause":"28""#,
            )
            .replace(r#""dialstatus":"BUSY""#, r#""dialstatus":"CHANUNAVAIL""#);
        let call = one(&fixture);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200126", true, Some("non raggiungibile"), NO),
                ("hangup", "chiamato", false, NO, Some("17 User busy")),
            ]
        );
        assert_eq!(call.outcome, OutcomeKind::Failed);
    }

    /// `CHANUNAVAIL` con una causa che non è di numero rifiutato fa
    /// failover come la congestione: «non disponibile → prov».
    #[test]
    fn unavailable_trunk_fails_over() {
        let fixture = REAL_FAILOVER
            .replace(
                r#""status":"CONGESTION","cause":"34""#,
                r#""status":"CHANUNAVAIL","cause":"18""#,
            )
            .replace(
                r#""dialstatus":"CONGESTION""#,
                r#""dialstatus":"CHANUNAVAIL""#,
            );
        let call = one(&fixture);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("non disponibile"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Una seconda gamba in uscita nella stessa chiamata (come dopo un
    /// trasferimento) da una rotta con un solo trunk: il marcatore ha il
    /// trunk, il suo `Dial` non aggiunge un'altra uscita. Un'«Uscita dal
    /// trunk» per gamba.
    #[test]
    fn single_trunk_leg_after_a_multi_trunk_leg_has_one_trunk_step() {
        let rows = lines(REAL_FAILOVER);
        let later = |line: &str, at: &str| {
            let mut v: Value = serde_json::from_str(
                &line
                    .replace("1794712868.6", "1794712868.9")
                    .replace("acme-prov-00000006", "acme-prov2-00000009")
                    .replace("@acme-prov\"", "@acme-prov2\""),
            )
            .unwrap();
            v["timestamp"] = json!(format!("2026-11-15T03:21:{at}+0000"));
            v.to_string()
        };
        // Fino ai bridge della prima gamba, poi la seconda: marcatore con
        // `trunk: prov2`, `Dial` e risposta; chiusura dopo la prima.
        let mut fixture: Vec<String> = rows[..17].iter().map(|l| l.to_string()).collect();
        let marker = later(rows[1], "12.000").replace(
            r#""route":"nazionali","trunk":"""#,
            r#""route":"altra","trunk":"prov2""#,
        );
        fixture.push(marker);
        for (row, at) in [(8, "12.001"), (9, "12.002"), (11, "12.003"), (13, "12.500")] {
            fixture.push(later(rows[row], at));
        }
        fixture.extend(rows[17..].iter().map(|l| l.to_string()));
        for (row, at) in [(17, "14.390"), (20, "14.391")] {
            fixture.push(later(rows[row], at));
        }
        let call = one(&fixture.join("\n"));
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("outbound_route", "altra", false, NO, NO),
                ("outbound_trunk", "prov2", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// I passaggi senza entrata e chiusura, già provate altrove.
    fn app_path(call: &CompletedCall) -> Vec<PathStep<'_>> {
        path(call)
            .into_iter()
            .filter(|(kind, ..)| !matches!(*kind, "inbound_trunk" | "inbound_route" | "hangup"))
            .collect()
    }

    fn step_named<'a>(call: &'a CompletedCall, kind: &str) -> &'a RawStep {
        call.steps.iter().find(|s| s.kind == kind).unwrap()
    }

    /// Un marcatore con i campi dati, sul canale del marcatore `line`.
    fn marker_line(line: &str, fields: &[(&str, &str)]) -> String {
        let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
        let mut event = serde_json::Map::new();
        event.insert("eventname".to_string(), "YggStep".into());
        for (key, field) in fields {
            event.insert((*key).to_string(), (*field).into());
        }
        value["userevent"] = serde_json::Value::Object(event);
        value.to_string()
    }

    /// La chiamata vera dell'IVR con i marcatori dati al posto della scelta.
    fn ivr_call_with(markers: &[&[(&str, &str)]]) -> CompletedCall {
        let all = lines(REAL_IVR_QUEUE);
        let at = index_of(&all, "\"result\":\"choice\"");
        let extra: Vec<String> = markers.iter().map(|m| marker_line(all[at], m)).collect();
        let mut fed: Vec<&str> = all[..at].to_vec();
        fed.extend(extra.iter().map(String::as_str));
        fed.extend(
            all[at + 1..]
                .iter()
                .filter(|line| !line.contains("\"kind\":\"queue\"")),
        );
        let mut collector = Collector::new();
        let mut done = feed(&mut collector, &fed);
        assert_eq!(done.len(), 1);
        done.remove(0)
    }

    /// Il marcatore `recording` dà un passo e un tratto da salvare per ogni
    /// segnalazione; senza origine nota o senza fine si ignora.
    #[test]
    fn recording_markers_collect_segments_and_steps() {
        let call = ivr_call_with(&[
            &[
                ("kind", "recording"),
                ("origin", "queue"),
                ("subject", "600"),
                ("file", "/var/ast/recordings/acme/2026/11/30/1.0-5-r.wav"),
                ("start", "5"),
                ("end", "65"),
            ],
            &[
                ("kind", "recording"),
                ("origin", "on_demand"),
                ("subject", "102"),
                ("linkedid", "1.0"),
                ("last", "/var/ast/spool/monitor/1.0-9-od.wav"),
                ("end", "70"),
            ],
            &[
                ("kind", "recording"),
                ("origin", "boh"),
                ("subject", "x"),
                ("end", "1"),
            ],
            &[
                ("kind", "recording"),
                ("origin", "queue"),
                ("subject", "600"),
            ],
        ]);
        assert_eq!(call.recordings.len(), 2);
        assert_eq!(call.recordings[0].origin, "queue");
        assert_eq!(call.recordings[0].start_s, Some(5));
        assert_eq!(call.recordings[0].end_s, 65);
        assert_eq!(call.recordings[1].linkedid.as_deref(), Some("1.0"));
        let steps: Vec<_> = call
            .steps
            .iter()
            .filter(|s| s.kind == "recording")
            .map(|s| (s.subject.as_str(), s.detail.as_deref(), s.name.as_deref()))
            .collect();
        assert_eq!(
            steps,
            [
                ("600", Some("regola"), Some("queue")),
                ("102", Some("tasto"), Some("on_demand")),
            ]
        );
    }

    /// Il marcatore di una sala registrata dà solo il passo: il file lo
    /// raccoglie il runtime delle sale.
    #[test]
    fn conference_recording_marker_is_only_a_step() {
        let call = ivr_call_with(&[&[
            ("kind", "recording"),
            ("origin", "conference"),
            ("subject", "900"),
            ("end", "65"),
        ]]);
        assert!(call.recordings.is_empty());
        let steps: Vec<_> = call
            .steps
            .iter()
            .filter(|s| s.kind == "recording")
            .map(|s| (s.subject.as_str(), s.detail.as_deref(), s.name.as_deref()))
            .collect();
        assert_eq!(steps, [("900", Some("regola"), Some("conference"))]);
    }

    #[test]
    fn real_ivr_choice_then_queue() {
        let call = one(REAL_IVR_QUEUE);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(
            app_path(&call),
            [
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("premuto 2"),
                    Some("coda 600")
                ),
                ("queue_enter", "600", false, NO, NO),
                ("ring", "102", false, Some("risposto"), NO),
                (
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some("interno 102")
                ),
            ]
        );
        assert_eq!(
            step_named(&call, "queue_enter").name.as_deref(),
            Some("Vendite")
        );
    }

    /// Il marcatore `answered` viene dal canale di chi risponde: sta nella
    /// stessa chiamata per `linkedid`.
    #[test]
    fn real_ring_group_second_member_answers() {
        let call = one(REAL_RING_GROUP);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            app_path(&call),
            [
                (
                    "ring_group",
                    "commerciale",
                    false,
                    Some("risposto"),
                    Some("interno 101")
                ),
                ("ring", "100", false, Some("nessuna risposta"), NO),
                ("ring", "101", false, Some("risposto"), NO),
            ]
        );
    }

    #[test]
    fn real_queue_wait_then_answer_has_name_and_wait() {
        let call = one(REAL_QUEUE_WAIT);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(
            app_path(&call),
            [
                ("queue_enter", "600", false, NO, NO),
                ("ring", "102", false, Some("risposto"), NO),
                (
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some("interno 102")
                ),
            ]
        );
        let leave = step_named(&call, "queue_leave");
        assert_eq!(leave.name.as_deref(), Some("Vendite"));
        assert!(
            (2_900..3_200).contains(&leave.duration_ms.unwrap()),
            "{leave:?}"
        );
    }

    #[test]
    fn real_queue_timeout_goes_to_its_exit() {
        let call = one(REAL_QUEUE_TIMEOUT);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(
            app_path(&call),
            [
                ("queue_enter", "601", false, NO, NO),
                ("ring", "102", false, Some("nessuna risposta"), NO),
                (
                    "queue_leave",
                    "601",
                    false,
                    Some("tempo massimo"),
                    Some("riaggancio")
                ),
            ]
        );
        assert_eq!(
            step_named(&call, "queue_leave").name.as_deref(),
            Some("Assistenza")
        );
    }

    /// Il passo esterno risponde: un solo record, il numero resta esterno
    /// (da censurare) e la chiamata non diventa in uscita.
    #[test]
    fn real_follow_me_external_step_answers() {
        let call = one(REAL_FOLLOW_ME);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("103"));
        assert_eq!(
            app_path(&call),
            [
                ("follow_me", "103", false, NO, NO),
                ("ring", "103", false, Some("nessuna risposta"), NO),
                (
                    "follow_me",
                    "103",
                    false,
                    Some("risposto"),
                    Some("numero 0612300000")
                ),
                ("ring", "0612300000", true, Some("risposto"), NO),
            ]
        );
        let passo = call
            .steps
            .iter()
            .filter(|s| s.kind == "follow_me")
            .nth(1)
            .unwrap();
        assert_eq!(passo.name.as_deref(), Some("passo 1"));
    }

    #[test]
    fn ivr_exits_sound_refusal_and_hop_limit_are_steps() {
        let ivr = ("ivr", "benvenuto");
        let call = ivr_call_with(&[
            &[
                ("kind", "ivr"),
                ivr,
                ("result", "no_input"),
                ("destination", "ring_group"),
                ("target", "commerciale"),
            ],
            &[("kind", "ivr"), ivr, ("result", "enter")],
            &[
                ("kind", "ivr"),
                ivr,
                ("result", "invalid"),
                ("destination", "hangup"),
                ("target", ""),
            ],
            &[("kind", "ivr"), ivr, ("result", "enter")],
            &[
                ("kind", "ivr"),
                ivr,
                ("result", "direct"),
                ("key", "101"),
                ("destination", "extension"),
                ("target", "101"),
            ],
            &[("kind", "sound"), ("sound", "chiusura")],
            &[
                ("kind", "external"),
                ("number", "0612345"),
                ("class", "base"),
                ("status", "refused"),
            ],
            &[
                ("kind", "external"),
                ("number", "0612345"),
                ("class", "base"),
                ("route", "r"),
                ("status", "ok"),
            ],
            &[
                ("kind", "hop_limit"),
                ("element", "queue"),
                ("name", "Vendite"),
                ("number", "600"),
                ("hops", "20"),
            ],
            &[("kind", "hangup")],
        ]);
        let found: Vec<PathStep<'_>> = app_path(&call)
            .into_iter()
            .filter(|(kind, ..)| *kind != "ring" && *kind != "queue_leave")
            .collect();
        assert_eq!(
            found,
            [
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("nessuna scelta"),
                    Some("ring group commerciale")
                ),
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("opzione non valida"),
                    Some("riaggancio")
                ),
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("composto 101"),
                    Some("interno 101")
                ),
                ("sound", "chiusura", false, NO, NO),
                ("external_refused", "0612345", true, NO, Some("base")),
                ("hop_limit", "Vendite", false, NO, Some("queue")),
            ]
        );
    }

    /// I marcatori sono dati non fidati: lunghezze limitate, mai un panico,
    /// un marcatore senza i campi necessari non fa passaggi.
    #[test]
    fn malformed_markers_are_bounded_and_never_panic() {
        let long = "è".repeat(5_000);
        let call = ivr_call_with(&[
            &[("kind", "ivr"), ("ivr", &long), ("result", "enter")],
            &[("kind", "ivr"), ("result", "choice")],
            &[("kind", "ivr"), ("ivr", "x"), ("result", "boh")],
            &[("kind", "ring_group"), ("result", "answered")],
            &[("kind", "queue_exit"), ("reason", "boh")],
            &[
                ("kind", "follow_me"),
                ("extension", "100"),
                ("result", "answered"),
                ("step", "molti"),
            ],
            &[("kind", "follow_me"), ("result", "enter")],
            &[("kind", "sound")],
            &[("kind", "external"), ("status", "refused")],
            &[("kind", "hop_limit")],
        ]);
        let long_step = call
            .steps
            .iter()
            .find(|s| s.kind == "ivr" && s.subject.starts_with('è'))
            .unwrap();
        assert_eq!(long_step.subject.chars().count(), MAX_MARKER_FIELD);
        assert!(call.steps.iter().all(|s| !s.subject.contains('\n')));
        for kind in [
            "ring_group",
            "follow_me",
            "sound",
            "external_refused",
            "hop_limit",
        ] {
            assert!(
                call.steps.iter().all(|s| s.kind != kind),
                "{kind}: {:?}",
                call.steps
            );
        }
    }

    /// Chi preme tasti all'infinito non fa crescere il record senza limite.
    #[test]
    fn app_steps_of_a_call_are_bounded() {
        let enter: &[(&str, &str)] = &[("kind", "ivr"), ("ivr", "menu"), ("result", "enter")];
        let markers = vec![enter; MAX_CALL_STEPS + 50];
        let call = ivr_call_with(&markers);
        let count = call.steps.iter().filter(|s| s.kind == "ivr").count();
        assert!(count <= MAX_CALL_STEPS, "{count}");
    }

    /// Risponde una segreteria e nessuno preme 1: il trunk ha risposto, la
    /// chiamata no.
    #[test]
    fn real_refused_confirmation_of_a_follow_me_is_not_an_answer() {
        let call = one(REAL_FOLLOW_ME_REFUSED);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_ms, None);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            app_path(&call),
            [
                ("follow_me", "103", false, Some("nessuna risposta"), NO),
                ("ring", "103", false, Some("nessuna risposta"), NO),
                ("follow_me", "103", false, NO, Some("numero 0612300000")),
                ("ring", "0612300000", true, Some("nessuna risposta"), NO),
            ]
        );
    }

    /// Il membro esterno non conferma, risponde il secondo: la risposta è
    /// la sua, con il suo istante.
    #[test]
    fn real_refused_confirmation_then_another_member_answers() {
        let call = one(REAL_RING_GROUP_REFUSED);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            app_path(&call),
            [
                (
                    "ring_group",
                    "rifiuto",
                    false,
                    Some("risposto"),
                    Some("interno 101")
                ),
                ("ring", "0612300000", true, Some("nessuna risposta"), NO),
                ("ring", "101", false, Some("risposto"), NO),
            ]
        );
        let member = call
            .steps
            .iter()
            .find(|s| s.subject == "101" && s.kind == "ring")
            .unwrap();
        assert!(call.answered_ms.unwrap() >= member.at_ms, "{call:?}");
    }

    /// Senza conferma il trunk che risponde è la risposta, con l'istante
    /// del marcatore.
    #[test]
    fn real_external_step_without_confirmation_is_answered_with_its_ring() {
        let call = one(REAL_FOLLOW_ME);
        assert!(call.answered_ms.is_some());
        let ring = call
            .steps
            .iter()
            .find(|s| s.subject_external && s.kind == "ring")
            .unwrap();
        assert_eq!(ring.outcome_text(), Some("risposto"));
    }

    /// Un nome che il dialplan non può scrivere arriva vuoto: la coda resta
    /// con il motivo e con chi ha risposto.
    #[test]
    fn queue_with_a_name_the_dialplan_cannot_write_keeps_its_details() {
        let answered = REAL_QUEUE_WAIT.replace("\"name\":\"Vendite\"", "\"name\":\"\"");
        let call = one(&answered);
        let leave = step_named(&call, "queue_leave");
        assert_eq!(leave.name, None);
        assert_eq!(leave.detail.as_deref(), Some("interno 102"));
        let timeout = REAL_QUEUE_TIMEOUT.replace("\"name\":\"Assistenza\"", "\"name\":\"\"");
        let call = one(&timeout);
        let leave = step_named(&call, "queue_leave");
        assert_eq!(leave.outcome_text(), Some("tempo massimo"));
        assert_eq!(leave.detail.as_deref(), Some("riaggancio"));
    }

    #[test]
    fn hop_limit_without_a_name_uses_the_number() {
        let call = ivr_call_with(&[&[
            ("kind", "hop_limit"),
            ("element", "queue"),
            ("name", ""),
            ("number", "600"),
            ("hops", "20"),
        ]]);
        let hop = step_named(&call, "hop_limit");
        assert_eq!(
            (hop.subject.as_str(), hop.detail.as_deref()),
            ("600", Some("queue"))
        );
    }

    /// L'operatore 102 risponde dalla postazione 200 che occupa: la frase
    /// dice chi ha risposto come `answered_by`.
    #[test]
    fn queue_answered_from_an_occupied_desk_names_the_occupant() {
        let all = lines(REAL_QUEUE_WAIT);
        let start = index_of(&all, "\"dialstring\":\"acme-102\"");
        let value: serde_json::Value = serde_json::from_str(all[start]).unwrap();
        let phone = value["peer"]["id"].as_str().unwrap().to_string();
        let phone_name = value["peer"]["name"].as_str().unwrap().to_string();
        let desk_name = phone_name.replace("acme-102", "acme-200");
        let mut fed = Vec::new();
        for line in &all {
            if line.contains(&phone)
                && line.contains("\"type\":\"Dial\"")
                && line.contains("\"dialstring\":\"acme-102\"")
            {
                // Il telefono dell'operatore squilla insieme alla postazione.
                fed.push(
                    line.replace(&phone, "phone.102")
                        .replace(&phone_name, "PJSIP/acme-102-99"),
                );
            }
            if line.contains(&phone) && line.contains("\"type\":\"ChannelDestroyed\"") {
                fed.push(
                    line.replace(&phone, "phone.102")
                        .replace(&phone_name, "PJSIP/acme-102-99"),
                );
            }
            fed.push(
                line.replace(&phone_name, &desk_name)
                    .replace("\"dialstring\":\"acme-102\"", "\"dialstring\":\"acme-200\""),
            );
        }
        let refs: Vec<&str> = fed.iter().map(String::as_str).collect();
        let mut collector = Collector::new();
        let mut done = feed(&mut collector, &refs);
        assert_eq!(done.len(), 1);
        let call = done.remove(0);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(
            step_named(&call, "queue_leave").detail.as_deref(),
            Some("interno 102")
        );
    }

    /// Una lunga attesa con tanti tentativi non fa crescere la chiamata:
    /// risposta, uscita dalla coda e chiusura restano, il percorso è
    /// segnato incompleto.
    #[test]
    fn a_call_over_the_limits_keeps_answer_and_closing() {
        let all = lines(REAL_QUEUE_WAIT);
        let start = index_of(&all, "\"dialstring\":\"acme-102\"");
        let dial: serde_json::Value = serde_json::from_str(all[start]).unwrap();
        let phone = dial["peer"]["id"].as_str().unwrap();
        let destroyed = all
            .iter()
            .find(|line| line.contains("\"type\":\"ChannelDestroyed\"") && line.contains(phone))
            .unwrap();
        let destroyed: serde_json::Value = serde_json::from_str(destroyed).unwrap();
        let mut retries = Vec::new();
        for attempt in 0..MAX_CALL_STEPS + 40 {
            let id = format!("retry.{attempt}");
            let name = format!("PJSIP/acme-102-r{attempt}");
            let mut open = dial.clone();
            open["peer"]["id"] = id.clone().into();
            open["peer"]["name"] = name.clone().into();
            let mut close = open.clone();
            close["dialstatus"] = "NOANSWER".into();
            close["dialstring"] = "".into();
            let mut gone = destroyed.clone();
            gone["channel"]["id"] = id.into();
            gone["channel"]["name"] = name.into();
            retries.extend([open.to_string(), close.to_string(), gone.to_string()]);
        }
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..start]).is_empty());
        let refs: Vec<&str> = retries.iter().map(String::as_str).collect();
        assert!(feed(&mut collector, &refs).is_empty());
        let open = collector.calls.values().next().unwrap();
        assert!(
            open.channels.len() <= MAX_CALL_CHANNELS + 1,
            "{}",
            open.channels.len()
        );
        assert!(
            open.rings.len() <= MAX_CALL_CHANNELS + 1,
            "{}",
            open.rings.len()
        );
        assert!(open.ring_order.len() <= MAX_CALL_CHANNELS + 1);
        assert!(collector.channel_call.len() <= MAX_CALL_CHANNELS + 1);

        // Un altro squillo oltre il tetto si chiude dopo la risposta: non
        // deve scrivere sull'uscita dalla coda.
        let mut late = dial.clone();
        late["peer"]["id"] = "late.1".into();
        late["peer"]["name"] = "PJSIP/acme-102-late".into();
        let mut late_close = late.clone();
        late_close["dialstatus"] = "NOANSWER".into();
        late_close["dialstring"] = "".into();
        let mut late_gone = destroyed;
        late_gone["channel"]["id"] = "late.1".into();
        late_gone["channel"]["name"] = "PJSIP/acme-102-late".into();
        let answer = start
            + all[start..]
                .iter()
                .position(|line| {
                    line.contains("\"type\":\"Dial\"")
                        && line.contains("\"dialstatus\":\"ANSWER\"")
                        && line.contains(phone)
                })
                .unwrap();
        let (late, late_close, late_gone) = (
            late.to_string(),
            late_close.to_string(),
            late_gone.to_string(),
        );
        let mut rest: Vec<&str> = vec![late.as_str()];
        rest.extend(&all[start..=answer]);
        rest.extend([late_close.as_str(), late_gone.as_str()]);
        rest.extend(&all[answer + 1..]);
        let mut done = feed(&mut collector, &rest);
        assert_eq!(done.len(), 1);
        let call = done.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert!(call.incomplete);
        assert_eq!(
            step_named(&call, "queue_leave").outcome_text(),
            Some("risposta")
        );
        assert!(
            call.steps.len() <= MAX_CALL_STEPS + 2,
            "{}",
            call.steps.len()
        );
        assert_eq!(call.steps.last().unwrap().kind, "hangup");
        assert_eq!(
            step_named(&call, "queue_leave").detail.as_deref(),
            Some("interno 102")
        );
    }
}

/// Parcheggio, paging e filtro segretaria nel registro chiamate.
#[cfg(test)]
mod call_service_tests {
    use serde_json::json;
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent};
    use yggdrasil_telephony::cdr::record::OutcomeKind;
    use yggdrasil_telephony::config_gen::PARK_STEP_VAR;

    use super::*;

    /// 2026-11-09T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_794_214_800_000;

    fn channel(id: &str, name: &str, linkedid: Option<&str>, app_data: &str) -> AriChannel {
        let mut value = json!({
            "id": id,
            "name": name,
            "state": "Up",
            "caller": {"name": "", "number": ""},
            "connected": {"name": "", "number": ""},
            "dialplan": {
                "context": "tenant-acme-sys_internal",
                "exten": "701",
                "priority": 1,
                "app_name": if app_data.is_empty() { "" } else { "Stasis" },
                "app_data": app_data
            },
            "creationtime": "2026-11-09T10:00:00.000+0100"
        });
        if let Some(linkedid) = linkedid {
            value["channelvars"] = json!({"CHANNEL(linkedid)": linkedid});
        }
        serde_json::from_value(value).expect("canale di prova")
    }

    fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
        CallEvent::Event {
            at_ms: TEN + offset_ms,
            event,
        }
    }

    fn feed(collector: &mut Collector, events: Vec<CallEvent>) -> Vec<CompletedCall> {
        events
            .into_iter()
            .flat_map(|event| collector.apply(event))
            .collect()
    }

    fn created(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(offset_ms, AriCallEvent::ChannelCreated(channel.clone()))
    }

    fn destroyed(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelDestroyed {
                channel: channel.clone(),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        )
    }

    fn hangup(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelHangupRequest {
                channel: channel.clone(),
                cause: Some(16),
            },
        )
    }

    fn dial(
        offset_ms: i64,
        caller: &AriChannel,
        peer: &AriChannel,
        dialstring: &str,
        status: &str,
    ) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::Dial {
                caller: Some(caller.clone()),
                peer: peer.clone(),
                dialstring: dialstring.to_string(),
                dialstatus: status.to_string(),
            },
        )
    }

    fn varset(offset_ms: i64, channel: &AriChannel, variable: &str, value: &str) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelVarset {
                channel: Some(channel.clone()),
                variable: variable.to_string(),
                value: value.to_string(),
            },
        )
    }

    fn bridge(offset_ms: i64, id: &str, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelEnteredBridge {
                bridge_id: id.to_string(),
                channel: channel.clone(),
            },
        )
    }

    fn marker(offset_ms: i64, channel: &AriChannel, fields: &[(&str, &str)]) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelUserevent {
                channel: channel.clone(),
                eventname: "YggStep".to_string(),
                userevent: fields
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            },
        )
    }

    /// Il 100 chiama il 101 e risponde; il 101 trasferisce il 100 allo slot
    /// 701 del lotto `auto`, che lo parcheggia. Il 101 è il canale `b1`.
    fn parked_call(a: &AriChannel, b: &AriChannel) -> Vec<CallEvent> {
        vec![
            created(0, a),
            created(10, b),
            dial(20, a, b, "acme-101", ""),
            dial(1_000, a, b, "acme-101", "ANSWER"),
            at(
                5_000,
                AriCallEvent::BridgeBlindTransfer {
                    channel: b.clone(),
                    transferee: Some(a.clone()),
                    exten: "701".to_string(),
                    result: "Success".to_string(),
                },
            ),
            varset(5_100, a, PARK_STEP_VAR, "parked:auto:701"),
            destroyed(5_200, b),
        ]
    }

    fn kinds(call: &CompletedCall) -> Vec<&str> {
        call.steps.iter().map(|s| s.kind.as_str()).collect()
    }

    fn step<'a>(call: &'a CompletedCall, kind: &str) -> &'a RawStep {
        call.steps
            .iter()
            .find(|s| s.kind == kind)
            .unwrap_or_else(|| panic!("passaggio {kind} mancante: {:?}", kinds(call)))
    }

    #[test]
    fn park_and_retrieve_stay_in_one_record() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let b = channel("b1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let c = channel("c1", "PJSIP/acme-102-00000003", Some("L2"), "");
        let mut events = parked_call(&a, &b);
        events.extend([
            created(8_000, &c),
            bridge(8_100, "ygg-park-abc", &a),
            bridge(8_110, "ygg-park-abc", &c),
            hangup(20_000, &c),
            hangup(20_001, &a),
            destroyed(20_010, &c),
            destroyed(20_011, &a),
        ]);
        let mut collector = Collector::new();
        let done = feed(&mut collector, events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(call.linkedid, "L1");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.channels.len(), 3);
        assert_eq!(
            kinds(call),
            ["ring", "transfer", "parked", "retrieved", "hangup"]
        );
        let parked = step(call, "parked");
        assert_eq!(parked.subject, "701");
        assert_eq!(parked.name.as_deref(), Some("auto"));
        assert_eq!(parked.at_ms, TEN + 5_100);
        let retrieved = step(call, "retrieved");
        assert_eq!(retrieved.subject, "701");
        assert_eq!(retrieved.name.as_deref(), Some("auto"));
        assert_eq!(retrieved.from.as_deref(), Some("102"));
        assert_eq!(retrieved.at_ms, TEN + 8_110);
        // Chi ha riagganciato per primo è chi ha ripreso.
        assert_eq!(step(call, "hangup").subject, "chiamato");
        assert!(collector.shutdown().is_empty());
    }

    #[test]
    fn retrieval_in_the_other_order_is_still_one_record() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let b = channel("b1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let c = channel("c1", "PJSIP/acme-102-00000003", Some("L2"), "");
        let mut events = parked_call(&a, &b);
        events.extend([
            created(8_000, &c),
            bridge(8_100, "ygg-park-abc", &c),
            bridge(8_110, "ygg-park-abc", &a),
            hangup(20_000, &a),
            destroyed(20_010, &c),
            destroyed(20_011, &a),
        ]);
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        assert_eq!(done[0].linkedid, "L1");
        assert_eq!(
            kinds(&done[0]),
            ["ring", "transfer", "parked", "retrieved", "hangup"]
        );
    }

    #[test]
    fn timeout_return_is_recorded() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let b = channel("b1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let leg1 = channel(
            "l1",
            "Local/101@tenant-acme-sys_svcring-00000004;1",
            Some("L1"),
            "",
        );
        let leg2 = channel(
            "l2",
            "Local/101@tenant-acme-sys_svcring-00000004;2",
            Some("L1"),
            "",
        );
        let phone = channel("p1", "PJSIP/acme-101-00000005", Some("L1"), "");
        let mut events = parked_call(&a, &b);
        events.extend([
            varset(130_000, &a, PARK_STEP_VAR, "timeout:auto:701"),
            created(130_010, &leg1),
            created(130_011, &leg2),
            dial(130_020, &a, &leg1, "Local/101@tenant-acme-sys_svcring", ""),
            created(130_030, &phone),
            dial(130_040, &leg2, &phone, "acme-101", ""),
            dial(135_000, &leg2, &phone, "acme-101", "ANSWER"),
            dial(
                135_001,
                &a,
                &leg1,
                "Local/101@tenant-acme-sys_svcring",
                "ANSWER",
            ),
            hangup(150_000, &phone),
            destroyed(150_010, &phone),
            destroyed(150_011, &leg1),
            destroyed(150_012, &leg2),
            destroyed(150_013, &a),
        ]);
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(
            kinds(call),
            [
                "ring",
                "transfer",
                "parked",
                "park_timeout",
                "ring",
                "hangup"
            ]
        );
        let timeout = step(call, "park_timeout");
        assert_eq!(timeout.subject, "701");
        assert_eq!(timeout.name.as_deref(), Some("auto"));
        assert_eq!(timeout.at_ms, TEN + 130_000);
        // Il ritorno è uno squillo del telefono di chi ha parcheggiato, non
        // della gamba `Local` che lo ha chiamato.
        let rings: Vec<(&str, Option<&str>)> = call
            .steps
            .iter()
            .filter(|s| s.kind == "ring")
            .map(|s| (s.subject.as_str(), s.outcome_text()))
            .collect();
        assert_eq!(
            rings,
            [("101", Some("risposto")), ("101", Some("risposto"))]
        );
        assert_eq!(call.outcome, OutcomeKind::Answered);
    }

    #[test]
    fn page_members_are_grouped_under_the_call() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        // Uno con `linkedid`, uno senza: resta con chi chiama dall'id.
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let m2 = channel("ygg-pm-p1-2", "PJSIP/acme-102-00000003", None, "");
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            created(110, &m2),
            bridge(2_000, "ygg-page-p1", &caller),
            bridge(2_010, "ygg-page-p1", &m1),
            bridge(2_020, "ygg-page-p1", &m2),
            hangup(9_000, &caller),
            destroyed(9_010, &m1),
            destroyed(9_011, &m2),
            destroyed(9_012, &caller),
        ];
        let mut collector = Collector::new();
        let done = feed(&mut collector, events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(call.linkedid, "L1");
        assert_eq!(kinds(call), ["paging", "hangup"]);
        let paging = step(call, "paging");
        assert_eq!(paging.subject, "tutti");
        assert_eq!(paging.at_ms, TEN + 2_000);
        assert_eq!(call.answered_ms, Some(TEN + 2_000));
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by, None);
        assert!(collector.shutdown().is_empty());
    }

    #[test]
    fn a_page_member_in_the_bridge_is_not_the_caller() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        // Un telefono che entra nel bridge di un altro canale non è chi
        // chiama: nessun passaggio.
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            bridge(1_000, "ygg-page-p1", &m1),
            hangup(3_000, &caller),
            destroyed(3_010, &m1),
            destroyed(3_011, &caller),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1);
        assert_eq!(kinds(&done[0]), ["hangup"]);
        assert_eq!(done[0].answered_ms, None);
    }

    #[test]
    fn filter_steps_are_recorded() {
        let x = channel("x1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let secretary = channel("s1", "PJSIP/acme-103-00000002", Some("L1"), "");
        let y = channel("y1", "PJSIP/acme-104-00000003", Some("L2"), "");
        let events = vec![
            created(0, &x),
            marker(10, &x, &[("kind", "screened"), ("extension", "102")]),
            created(20, &secretary),
            dial(30, &x, &secretary, "acme-103", ""),
            dial(2_000, &x, &secretary, "acme-103", "ANSWER"),
            hangup(8_000, &x),
            destroyed(8_010, &secretary),
            destroyed(8_011, &x),
            // Chiamata passata dalla segretaria 103 all'interno 102; un
            // marcatore senza interno si ignora.
            created(10_000, &y),
            marker(
                10_010,
                &y,
                &[
                    ("kind", "passed_by_secretary"),
                    ("extension", "102"),
                    ("secretary", "103"),
                ],
            ),
            marker(10_020, &y, &[("kind", "screened")]),
            hangup(12_000, &y),
            destroyed(12_010, &y),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 2, "{done:#?}");
        let screened = &done[0];
        assert_eq!(kinds(screened), ["screened", "ring", "hangup"]);
        assert_eq!(step(screened, "screened").subject, "102");
        assert_eq!(screened.answered_by.as_deref(), Some("103"));
        let passed = &done[1];
        assert_eq!(kinds(passed), ["passed_by_secretary", "hangup"]);
        let passed_step = step(passed, "passed_by_secretary");
        assert_eq!(passed_step.subject, "102");
        assert_eq!(passed_step.from.as_deref(), Some("103"));
    }

    /// Il marcatore `dnd` dell'exten dell'interno apre il passo `dnd`
    /// (subject l'interno, esito `Success`); senza interno si ignora.
    #[test]
    fn dnd_marker_opens_step() {
        let x = channel("x1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let events = vec![
            created(0, &x),
            marker(10, &x, &[("kind", "dnd"), ("extension", "101")]),
            marker(20, &x, &[("kind", "dnd")]),
            hangup(30, &x),
            destroyed(40, &x),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        assert_eq!(kinds(&done[0]), ["dnd", "hangup"]);
        let dnd = step(&done[0], "dnd");
        assert_eq!(dnd.subject, "101");
        assert!(!dnd.subject_external);
        assert_eq!(dnd.outcome_text(), Some("Success"));
        assert_eq!(dnd.at_ms, TEN + 10);
    }

    #[test]
    fn service_channels_are_not_legs() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            bridge(2_000, "ygg-page-p1", &caller),
            bridge(2_010, "ygg-page-p1", &m1),
            // Il telefono riaggancia per primo: non chiude lui la chiamata.
            hangup(5_000, &m1),
            destroyed(5_010, &m1),
            hangup(9_000, &caller),
            destroyed(9_010, &caller),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(call.channels.len(), 1);
        assert_eq!(call.channels[0].id, "p1");
        let closing = step(call, "hangup");
        assert_eq!(closing.subject, "chiamante");
        assert_eq!(closing.at_ms, TEN + 9_000);
        assert!(!call.steps.iter().any(|s| s.kind == "ring"));
    }

    /// Su Asterisk reale l'originate dei telefoni del paging produce anche
    /// gli eventi `Dial` (senza caller) verso il canale `ygg-pm-…`: nessuno
    /// squillo e nessuna risposta per loro (test di installazione, 16j).
    #[test]
    fn page_member_dials_are_not_rings() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let originate = |offset_ms: i64, status: &str| {
            at(
                offset_ms,
                AriCallEvent::Dial {
                    caller: None,
                    peer: m1.clone(),
                    dialstring: "acme-101/sip:101@192.0.2.1:5060".to_string(),
                    dialstatus: status.to_string(),
                },
            )
        };
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            originate(110, ""),
            originate(1_900, "ANSWER"),
            bridge(2_000, "ygg-page-p1", &caller),
            bridge(2_010, "ygg-page-p1", &m1),
            hangup(9_000, &caller),
            destroyed(9_010, &caller),
            hangup(9_020, &m1),
            destroyed(9_030, &m1),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(kinds(call), ["paging", "hangup"]);
        assert_eq!(call.answered_by, None);
        assert_eq!(call.outcome, OutcomeKind::Answered);
    }

    #[test]
    fn park_step_values_are_validated() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let events = vec![
            created(0, &a),
            varset(10, &a, PARK_STEP_VAR, "parked:auto"),
            varset(20, &a, PARK_STEP_VAR, "parked:auto:70x"),
            varset(30, &a, PARK_STEP_VAR, "altro:auto:701"),
            varset(40, &a, PARK_STEP_VAR, ""),
            destroyed(50, &a),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1);
        assert!(!kinds(&done[0]).contains(&"parked"));
        assert!(!kinds(&done[0]).contains(&"park_timeout"));
    }
}

/// Chiamate degli interni in Stasis (Fase 4, pezzo 4, spec §9): le gambe
/// `sys_dleg` del server, il bridge `ygg-call-*` e `YGG_SC_ORIGIN`.
#[cfg(test)]
mod stasis_tests {
    use serde_json::json;
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};
    use yggdrasil_telephony::config_gen::SC_ORIGIN_VAR;

    use super::*;

    /// Context accorciato da `context_name`: prefisso, `-`, 20 cifre di SHA-1.
    const HASH: &str = "0123456789abcdef0123";

    /// 2026-11-09T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_794_214_800_000;

    const INTERNAL_STASIS: &str =
        include_str!("../../../tests/fixtures/cdr/stasis/internal_answered-stasis.jsonl");

    fn channel(id: &str, name: &str, context: &str, exten: &str, app: &str) -> AriChannel {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "state": "Up",
            "caller": {"name": "", "number": ""},
            "connected": {"name": "", "number": ""},
            "dialplan": {
                "context": context,
                "exten": exten,
                "priority": 1,
                "app_name": app,
                "app_data": ""
            },
            "creationtime": "2026-11-09T10:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "10.1"}
        }))
        .expect("canale di prova")
    }

    fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
        CallEvent::Event {
            at_ms: TEN + offset_ms,
            event,
        }
    }

    fn dial(
        offset_ms: i64,
        caller: Option<&AriChannel>,
        peer: &AriChannel,
        dialstring: &str,
        status: &str,
    ) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::Dial {
                caller: caller.cloned(),
                peer: peer.clone(),
                dialstring: dialstring.to_string(),
                dialstatus: status.to_string(),
            },
        )
    }

    fn destroyed(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelDestroyed {
                channel: channel.clone(),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        )
    }

    fn feed(events: Vec<CallEvent>) -> Vec<CompletedCall> {
        let mut collector = Collector::new();
        let mut done: Vec<CompletedCall> = events
            .into_iter()
            .flat_map(|event| collector.apply(event))
            .collect();
        done.extend(collector.shutdown());
        done
    }

    /// Il 200 compone il 153 (context `sys_internal`): la gamba del server
    /// chiama il telefono del 153 e la postazione 160 da lui occupata, e
    /// risponde la postazione. `origin_on`: il canale con `YGG_SC_ORIGIN`.
    fn desk_answers(origin_on: &str) -> CompletedCall {
        let caller = channel(
            "10.1",
            "PJSIP/acme-200-00000001",
            "tenant-acme-sys_dial",
            "s",
            "Stasis",
        );
        let leg1 = channel(
            "ygg-leg-10.1",
            "Local/10.1@tenant-acme-sys_dleg-00000001;1",
            "tenant-acme-sys_dleg",
            "10.1",
            "Stasis",
        );
        let leg2 = channel(
            "ygg-leg-10.1-2",
            "Local/10.1@tenant-acme-sys_dleg-00000001;2",
            "tenant-acme-sys_dleg",
            "10.1",
            "Dial",
        );
        let phone = channel(
            "10.4",
            "PJSIP/acme-153-00000002",
            "tenant-acme",
            "10.1",
            "AppDial",
        );
        let desk = channel(
            "10.5",
            "PJSIP/acme-160-00000003",
            "tenant-acme",
            "10.1",
            "AppDial",
        );
        let origin = [&caller, &phone]
            .into_iter()
            .find(|c| c.id == origin_on)
            .expect("canale dell'origine");
        // L'origine arriva quando tutti i canali sono già nella chiamata: se
        // non conta, non è perché il canale è ancora sconosciuto.
        let events = vec![
            at(0, AriCallEvent::ChannelCreated(caller.clone())),
            at(2, AriCallEvent::ChannelCreated(leg1.clone())),
            at(2, AriCallEvent::ChannelCreated(leg2.clone())),
            dial(3, None, &leg1, "10.1@tenant-acme-sys_dleg/n", ""),
            at(4, AriCallEvent::ChannelCreated(phone.clone())),
            at(4, AriCallEvent::ChannelCreated(desk.clone())),
            at(
                4,
                AriCallEvent::ChannelVarset {
                    channel: Some(origin.clone()),
                    variable: SC_ORIGIN_VAR.to_string(),
                    value: "tenant-acme-sys_internal,153".to_string(),
                },
            ),
            dial(5, Some(&leg2), &phone, "acme-153", ""),
            dial(5, Some(&leg2), &desk, "acme-160", ""),
            dial(2000, Some(&leg2), &desk, "", "ANSWER"),
            dial(2000, Some(&leg2), &phone, "", "CANCEL"),
            dial(2000, None, &leg1, "", "ANSWER"),
            destroyed(2001, &phone),
            destroyed(9000, &caller),
            destroyed(9001, &leg1),
            destroyed(9001, &leg2),
            destroyed(9002, &desk),
        ];
        let mut done = feed(events);
        assert_eq!(done.len(), 1, "{done:#?}");
        done.remove(0)
    }

    #[test]
    fn dleg_is_app_leg() {
        let hashed = |n: u8| format!("Local/1796835110.0@tenant-acme-sys_dleg-{HASH}-00000001;{n}");
        let (hashed1, hashed2) = (hashed(1), hashed(2));
        for leg in [
            "Local/1796835110.0@tenant-acme-sys_dleg-00000000;1",
            "Local/1796835110.0@tenant-acme-sys_dleg-00000000;2",
            "Local/1796835110.0@tenant-acme-due-sys_dleg-00000000;2",
            hashed1.as_str(),
            hashed2.as_str(),
        ] {
            assert!(is_app_leg(leg), "{leg}");
            assert!(!is_external_leg(leg), "{leg}");
            assert!(!is_mobile_leg(leg), "{leg}");
        }
    }

    /// Il bridge `ygg-call-*` del server non è un trasferimento né un
    /// parcheggio, e le gambe non sono squilli né parti della chiamata.
    #[test]
    fn server_bridge_not_a_step() {
        let done = feed(
            INTERNAL_STASIS
                .lines()
                .filter(|line| !line.trim().is_empty())
                .filter_map(parse_call_event)
                .collect(),
        );
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        let kinds: Vec<(&str, &str)> = call
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str()))
            .collect();
        assert_eq!(kinds, [("ring", "101"), ("hangup", "chiamante")]);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(
            call.channels.iter().all(|c| !c.name.contains("sys_dleg")),
            "{:?}",
            call.channels
        );
    }

    #[test]
    fn origin_slug_must_match_leg() {
        let leg = "Local/10.1@tenant-acme-sys_dleg-00000001;2";
        let hashed = format!("Local/10.1@tenant-acme-sys_dleg-{HASH}-00000001;2");
        let leg_due = "Local/10.1@tenant-acme-due-sys_dleg-00000001;2";
        let hashed_origin = format!("tenant-acme-rg_vendite-{HASH},153");
        for (value, leg, expected) in [
            ("tenant-acme-sys_internal,153", leg, Some("153")),
            ("tenant-acme,101", leg, Some("101")),
            ("tenant-acme-sys_internal,153", hashed.as_str(), Some("153")),
            (hashed_origin.as_str(), leg, Some("153")),
            ("tenant-acme-due-sys_internal,153", leg, None),
            ("tenant-acme-due,153", leg, None),
            ("tenant-acme2,153", leg, None),
            ("tenant-altro,153", leg, None),
            ("tenant-acme-due-sys_internal,153", leg_due, Some("153")),
            ("tenant-acme-sys_internal,153", leg_due, None),
            ("tenant-acme-sys_internal,s", leg, None),
            ("tenant-acme-sys_internal", leg, None),
            ("tenant-acme,153", "PJSIP/acme-100-00000001", None),
        ] {
            assert_eq!(
                origin_extension(value, leg).as_deref(),
                expected,
                "{value} {leg}"
            );
        }
    }

    /// Uno slug che finisce in `-cnam` è valido: `tenant-studio-cnam` è il
    /// context degli interni di `studio-cnam`, non il `cnam` di `studio`.
    #[test]
    fn origin_with_cnam_suffixed_slug() {
        let leg_cnam = "Local/10.1@tenant-studio-cnam-sys_dleg-00000001;2";
        let leg_studio = "Local/10.1@tenant-studio-sys_dleg-00000001;2";
        for (value, leg, expected) in [
            ("tenant-studio-cnam,101", leg_cnam, Some("101")),
            ("tenant-studio-cnam-sys_internal,153", leg_cnam, Some("153")),
            ("tenant-studio-cnam,101", leg_studio, None),
            ("tenant-studio,101", leg_studio, Some("101")),
            ("tenant-studio,101", leg_cnam, None),
        ] {
            assert_eq!(
                origin_extension(value, leg).as_deref(),
                expected,
                "{value} {leg}"
            );
        }
    }

    /// Le origini passano con i canali quando due chiamate si uniscono.
    #[test]
    fn merge_keeps_origins() {
        let phone = |id: &str, name: &str| -> AriChannel {
            serde_json::from_value(json!({
                "id": id,
                "name": name,
                "state": "Up",
                "caller": {"name": "", "number": ""},
                "connected": {"name": "", "number": ""},
                "dialplan": {
                    "context": "tenant-acme-sys_dial",
                    "exten": "s",
                    "priority": 1,
                    "app_name": "Stasis",
                    "app_data": ""
                },
                "creationtime": "2026-11-09T10:00:00.000+0100",
                "channelvars": {"CHANNEL(linkedid)": id}
            }))
            .expect("canale di prova")
        };
        let caller = phone("20.1", "PJSIP/acme-200-00000001");
        let other = phone("30.1", "PJSIP/acme-201-00000002");
        let mut collector = Collector::new();
        for event in [
            at(0, AriCallEvent::ChannelCreated(other)),
            at(1, AriCallEvent::ChannelCreated(caller.clone())),
            at(
                2,
                AriCallEvent::ChannelVarset {
                    channel: Some(caller),
                    variable: SC_ORIGIN_VAR.to_string(),
                    value: "tenant-acme-sys_internal,153".to_string(),
                },
            ),
        ] {
            assert!(collector.apply(event).is_empty());
        }
        collector.merge("30.1", "20.1", false);
        assert_eq!(collector.call_of_channel("20.1"), Some("30.1"));
        assert_eq!(
            collector.calls["30.1"]
                .origins
                .get("20.1")
                .map(String::as_str),
            Some("tenant-acme-sys_internal,153")
        );
    }

    /// Un `Dial` classico dietro la subroutine `sys_dial` (ripiego,
    /// `Local` che salta a `plain`), come lo produce il dialplan del Task 2:
    /// chi chiama nasce in `origin` (`context`, `exten`), il `Gosub` scrive
    /// `LOCAL(ARG4)` e `LOCAL(ARG5)` con il canale già in `sys_dial`, e il
    /// `Dial` parte da `sys_dial`, exten `s`. Chiama i telefoni dell'interno
    /// `exten` (con il cellulare, se `mobile`) e la postazione 160 da lui
    /// occupata, che risponde. `subroutine = false`: lo stesso `Dial` prima
    /// del pezzo 4, dal context d'origine.
    fn desk_behind_subroutine(
        caller_name: &str,
        origin: (&str, &str),
        mobile: bool,
        subroutine: bool,
    ) -> CompletedCall {
        let (context, exten) = origin;
        let created = channel("20.1", caller_name, context, exten, "");
        let at_gosub = channel("20.1", caller_name, "tenant-acme-sys_dial", "s", "Gosub");
        let dialing = if subroutine {
            channel("20.1", caller_name, "tenant-acme-sys_dial", "s", "Dial")
        } else {
            channel("20.1", caller_name, context, exten, "Dial")
        };
        let phone = channel(
            "20.4",
            &format!("PJSIP/acme-{exten}-00000002"),
            "tenant-acme",
            "s",
            "AppDial",
        );
        let desk = channel(
            "20.5",
            "PJSIP/acme-160-00000003",
            "tenant-acme",
            "s",
            "AppDial",
        );
        let cell = channel(
            "20.6",
            &format!("Local/3331234567@tenant-acme-mob_{exten}-00000004;1"),
            &format!("tenant-acme-mob_{exten}"),
            "3331234567",
            "",
        );
        let arg = |n: u8, value: &str| {
            at(
                1,
                AriCallEvent::ChannelVarset {
                    channel: Some(at_gosub.clone()),
                    variable: format!("LOCAL(ARG{n})"),
                    value: value.to_string(),
                },
            )
        };
        let mut events = vec![at(0, AriCallEvent::ChannelCreated(created.clone()))];
        if subroutine {
            events.extend([
                arg(1, &format!("PJSIP/acme-{exten}&PJSIP/acme-160")),
                arg(2, "20"),
                arg(3, ""),
                arg(4, context),
                arg(5, exten),
            ]);
        }
        events.extend([
            at(2, AriCallEvent::ChannelCreated(phone.clone())),
            at(2, AriCallEvent::ChannelCreated(desk.clone())),
            dial(3, Some(&dialing), &phone, &format!("acme-{exten}"), ""),
            dial(3, Some(&dialing), &desk, "acme-160", ""),
        ]);
        if mobile {
            events.extend([
                at(2, AriCallEvent::ChannelCreated(cell.clone())),
                dial(
                    3,
                    Some(&dialing),
                    &cell,
                    &format!("3331234567@tenant-acme-mob_{exten}"),
                    "",
                ),
                dial(2000, Some(&dialing), &cell, "", "CANCEL"),
                destroyed(2001, &cell),
            ]);
        }
        events.extend([
            dial(2000, Some(&dialing), &desk, "", "ANSWER"),
            dial(2000, Some(&dialing), &phone, "", "CANCEL"),
            destroyed(2001, &phone),
            destroyed(9000, &created),
            destroyed(9001, &desk),
        ]);
        let mut done = feed(events);
        assert_eq!(done.len(), 1, "{done:#?}");
        done.remove(0)
    }

    /// (a) Ripiego classico verso un interno: `sys_dial` salta a `plain`.
    #[test]
    fn classic_fallback_behind_subroutine_keeps_dialed_extension() {
        for subroutine in [false, true] {
            let call = desk_behind_subroutine(
                "PJSIP/acme-200-00000001",
                ("tenant-acme", "101"),
                false,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("101"), "{subroutine}");
        }
    }

    /// (b) Operatore di coda: il `Local/{interno}@…-sys_agent` passa da
    /// `sys_dial` e va a `plain` senza `YGG_SC_ORIGIN`.
    #[test]
    fn queue_agent_behind_subroutine_keeps_dialed_extension() {
        for subroutine in [false, true] {
            let call = desk_behind_subroutine(
                "Local/100@tenant-acme-sys_agent-00000001;2",
                ("tenant-acme-sys_agent", "100"),
                false,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("100"), "{subroutine}");
        }
    }

    /// (c) Interno con il cellulare nello stesso `Dial`, e ritorno a chi ha
    /// parcheggiato (`Local/{interno}@…-sys_svcring`).
    #[test]
    fn mobile_and_park_return_behind_subroutine_keep_dialed_extension() {
        for subroutine in [false, true] {
            let call = desk_behind_subroutine(
                "PJSIP/acme-200-00000001",
                ("tenant-acme-sys_internal", "101"),
                true,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("101"), "{subroutine}");
            let call = desk_behind_subroutine(
                "Local/101@tenant-acme-sys_svcring-00000001;2",
                ("tenant-acme-sys_svcring", "101"),
                false,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("101"), "{subroutine}");
        }
    }

    /// Gli argomenti di un altro `Gosub` (non `sys_dial`) non contano.
    #[test]
    fn args_of_other_subroutines_ignored() {
        let caller = channel(
            "30.1",
            "PJSIP/acme-200-00000001",
            "tenant-acme-rec_sub",
            "s",
            "Gosub",
        );
        let mut collector = Collector::new();
        collector.apply(at(0, AriCallEvent::ChannelCreated(caller.clone())));
        for (n, value) in [(4, "tenant-acme"), (5, "101")] {
            collector.apply(at(
                1,
                AriCallEvent::ChannelVarset {
                    channel: Some(caller.clone()),
                    variable: format!("LOCAL(ARG{n})"),
                    value: value.to_string(),
                },
            ));
        }
        let key = collector
            .call_of_channel("30.1")
            .expect("chiamata")
            .to_string();
        assert!(collector.calls[&key].gosub_origins.is_empty());
    }

    #[test]
    fn dialed_extension_from_origin() {
        assert_eq!(desk_answers("10.1").answered_by.as_deref(), Some("153"));
    }

    /// `YGG_SC_ORIGIN` di un canale che non è chi chiama della gamba (l'exten
    /// della gamba è l'`uniqueid` di chi chiama) non conta.
    #[test]
    fn origin_of_other_channel_ignored() {
        assert_eq!(desk_answers("10.4").answered_by.as_deref(), Some("160"));
    }
}

/// Comandi sulle chiamate (Fase 4, pezzo 5, spec §10.3): gambe del
/// click-to-call e dei comandi, squillo dell'interno del click-to-call e
/// bridge d'attesa.
#[cfg(test)]
mod command_tests {
    use serde_json::json;
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};

    use super::*;

    /// Context accorciato da `context_name`: prefisso, `-`, 20 cifre di SHA-1.
    const HASH: &str = "0123456789abcdef0123";

    /// 2026-12-10T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_796_893_200_000;

    const C2C_INTERNAL: &str =
        include_str!("../../../tests/fixtures/cdr/commands/c2c_internal_answered.jsonl");
    const HOLD_RESUME: &str =
        include_str!("../../../tests/fixtures/cdr/commands/api_hold_resume.jsonl");
    const BLIND_BY_CALLEE: &str =
        include_str!("../../../tests/fixtures/cdr/commands/api_blind_by_callee.jsonl");
    const BLIND_BY_CALLER: &str =
        include_str!("../../../tests/fixtures/cdr/commands/api_blind_by_caller.jsonl");
    const ATTENDED_COMPLETE: &str =
        include_str!("../../../tests/fixtures/cdr/commands/api_attended_complete.jsonl");

    fn channel(id: &str, name: &str, context: &str, exten: &str, app: &str) -> AriChannel {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "state": "Up",
            "caller": {"name": "", "number": ""},
            "connected": {"name": "", "number": ""},
            "dialplan": {
                "context": context,
                "exten": exten,
                "priority": 1,
                "app_name": app,
                "app_data": ""
            },
            "creationtime": "2026-12-10T10:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "20.1"}
        }))
        .expect("canale di prova")
    }

    fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
        CallEvent::Event {
            at_ms: TEN + offset_ms,
            event,
        }
    }

    fn dial(
        offset_ms: i64,
        caller: Option<&AriChannel>,
        peer: &AriChannel,
        status: &str,
    ) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::Dial {
                caller: caller.cloned(),
                peer: peer.clone(),
                dialstring: String::new(),
                dialstatus: status.to_string(),
            },
        )
    }

    fn varset(offset_ms: i64, channel: &AriChannel, variable: &str, value: &str) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelVarset {
                channel: Some(channel.clone()),
                variable: variable.to_string(),
                value: value.to_string(),
            },
        )
    }

    fn destroyed(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelDestroyed {
                channel: channel.clone(),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        )
    }

    fn feed(events: Vec<CallEvent>) -> CompletedCall {
        let mut collector = Collector::new();
        let mut done: Vec<CompletedCall> = events
            .into_iter()
            .flat_map(|event| collector.apply(event))
            .collect();
        done.extend(collector.shutdown());
        assert_eq!(done.len(), 1, "{done:#?}");
        done.remove(0)
    }

    fn fixture(text: &str) -> CompletedCall {
        feed(
            text.lines()
                .filter(|line| !line.trim().is_empty())
                .filter_map(parse_call_event)
                .collect(),
        )
    }

    fn path(call: &CompletedCall) -> Vec<(&str, &str)> {
        call.steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str()))
            .collect()
    }

    #[test]
    fn c2c_legs_are_app_legs() {
        let mut legs = Vec::new();
        for app in [
            "sys_c2cring",
            "sys_cmd_101",
            "sys_cmdtr_101",
            "sys_cmdas_101",
        ] {
            for n in [1, 2] {
                legs.push(format!("Local/102@tenant-acme-{app}-00000001;{n}"));
                legs.push(format!("Local/102@tenant-acme-due-{app}-00000001;{n}"));
                legs.push(format!("Local/102@tenant-acme-{app}-{HASH}-00000001;{n}"));
            }
        }
        for leg in &legs {
            assert!(is_app_leg(leg), "{leg}");
            assert!(!is_external_leg(leg), "{leg}");
            assert!(!is_mobile_leg(leg), "{leg}");
            assert!(!is_server_leg(leg), "{leg}");
        }
        // Le gambe dei comandi sono canali di servizio; quella d'anello no:
        // il suo `;1` è il primo canale, al posto del telefono di `A`.
        assert!(is_command_leg(
            "Local/102@tenant-acme-sys_cmdas_101-00000001;1"
        ));
        assert!(!is_command_leg(
            "Local/100@tenant-acme-sys_c2cring-00000001;1"
        ));
        assert!(is_c2c_ring_leg(&format!(
            "Local/100@tenant-acme-sys_c2cring-{HASH}-00000001;2"
        )));
        // Senza interno nel context non è una gamba dei comandi.
        for name in [
            "Local/102@tenant-acme-sys_cmd_-00000001;1",
            "Local/102@tenant-acme-sys_cmdtr_-00000001;1",
            "PJSIP/acme-sys_cmd_101-00000001",
        ] {
            assert!(!is_command_leg(name), "{name}");
        }
        assert_eq!(
            c2c_extension("Local/100@tenant-acme-sys_c2cring-00000001;1"),
            Some("100")
        );
        assert_eq!(
            c2c_extension("Local/100@tenant-acme-sys_cmdas_100-00000001;1"),
            None
        );
    }

    /// Il `Dial` del `;2` di una gamba dei comandi è uno squillo della
    /// chiamata, con chi risponde; la gamba non è un canale del record.
    #[test]
    fn cmd_leg_dial_is_call_dial() {
        let caller = channel(
            "20.1",
            "PJSIP/acme-100-00000001",
            "tenant-acme-sys_dial",
            "s",
            "Stasis",
        );
        let leg1 = channel(
            "ygg-cns-20.1-1",
            "Local/102@tenant-acme-sys_cmdtr_101-00000001;1",
            "tenant-acme-sys_cmdtr_101",
            "102",
            "Stasis",
        );
        let leg2 = channel(
            "ygg-cns-20.1-1-2",
            "Local/102@tenant-acme-sys_cmdtr_101-00000001;2",
            "tenant-acme-sys_dial",
            "s",
            "Dial",
        );
        let phone = channel(
            "20.4",
            "PJSIP/acme-102-00000002",
            "tenant-acme",
            "s",
            "AppDial",
        );
        let call = feed(vec![
            at(0, AriCallEvent::ChannelCreated(caller.clone())),
            at(2, AriCallEvent::ChannelCreated(leg1.clone())),
            at(2, AriCallEvent::ChannelCreated(leg2.clone())),
            dial(3, None, &leg1, ""),
            varset(3, &leg2, "LOCAL(ARG4)", "tenant-acme-sys_cmd_101"),
            varset(3, &leg2, "LOCAL(ARG5)", "102"),
            at(4, AriCallEvent::ChannelCreated(phone.clone())),
            dial(4, Some(&leg2), &phone, ""),
            dial(1000, Some(&leg2), &phone, "ANSWER"),
            dial(1000, None, &leg1, "ANSWER"),
            destroyed(5000, &caller),
            destroyed(5001, &leg1),
            destroyed(5001, &leg2),
            destroyed(5002, &phone),
        ]);
        assert_eq!(path(&call), [("ring", "102"), ("hangup", "chiamante")]);
        assert_eq!(call.steps[0].outcome_text(), Some("risposto"));
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert!(
            call.channels.iter().all(|c| !c.name.contains("sys_cmd")),
            "{:?}",
            call.channels
        );
    }

    /// Lo squillo di `A` dalla gamba d'anello è il passo `click_to_call`:
    /// né un `ring` né una risposta; `A` chiama `D`.
    #[test]
    fn c2c_ring_is_not_a_ring_step() {
        let call = fixture(C2C_INTERNAL);
        assert_eq!(
            path(&call),
            [
                ("click_to_call", "100"),
                ("ring", "101"),
                ("hangup", "chiamante")
            ]
        );
        assert_eq!(call.steps[0].outcome_text(), Some("risposto"));
        assert!(!call.steps[0].subject_external);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.direction, Direction::Internal);
        // Risposta della chiamata alla risposta di `D`, non di `A`.
        let ring = &call.steps[1];
        assert_eq!(
            call.answered_ms,
            Some(ring.at_ms + ring.duration_ms.unwrap_or(0))
        );
    }

    /// Il bridge d'attesa `ygg-hold-*` e i marcatori `api_hold`/`api_resume`
    /// non sono passi: il record è quello della chiamata senza attesa.
    #[test]
    fn hold_bridge_not_a_step() {
        let call = fixture(HOLD_RESUME);
        assert_eq!(path(&call), [("ring", "101"), ("hangup", "chiamante")]);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert!(HOLD_RESUME.contains("ygg-hold-"));
        assert!(HOLD_RESUME.contains("api_hold"));
    }

    /// Eventi della fixture con il marcatore `api_transfer` spostato subito
    /// prima del `dial` di ARI verso la gamba di consultazione, con il suo
    /// istante: l'ordine del server (marcatore dopo la creazione della
    /// consultazione, prima del `dial`).
    fn marker_before_consult(text: &str) -> Vec<CallEvent> {
        let mut lines: Vec<serde_json::Value> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("riga della fixture"))
            .collect();
        let marker = lines
            .iter()
            .position(|e| e["userevent"]["kind"] == "api_transfer")
            .expect("marcatore api_transfer");
        let mut marker = lines.remove(marker);
        let consult = lines
            .iter()
            .position(|e| {
                e["type"] == "Dial"
                    && e["caller"].is_null()
                    && e["peer"]["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("ygg-cns-"))
            })
            .expect("dial della consultazione");
        marker["timestamp"] = lines[consult]["timestamp"].clone();
        lines.insert(consult, marker);
        lines
            .iter()
            .filter_map(|e| parse_call_event(&e.to_string()))
            .collect()
    }

    /// Il marcatore `api_transfer` prima del `Dial` della consultazione: il
    /// passo `transfer` precede lo squillo della destinazione, come dal
    /// telefono, e il record non cambia altrimenti.
    #[test]
    fn api_transfer_before_consult_dial() {
        for (text, from, detail) in [
            (BLIND_BY_CALLEE, "101", "cieco"),
            (BLIND_BY_CALLER, "100", "cieco"),
            (ATTENDED_COMPLETE, "101", "con consultazione"),
        ] {
            let moved = feed(marker_before_consult(text));
            let order: Vec<(&str, &str)> = path(&moved)
                .into_iter()
                .filter(|(kind, _)| *kind != "hangup")
                .collect();
            assert_eq!(
                order,
                [("ring", "101"), ("transfer", "102"), ("ring", "102")],
                "{from} {detail}"
            );
            let transfer = &moved.steps[1];
            assert_eq!(transfer.from.as_deref(), Some(from));
            assert_eq!(transfer.detail.as_deref(), Some(detail));
            let original = fixture(text);
            let transfer_of = |call: &CompletedCall| {
                call.steps.iter().find(|s| s.kind == "transfer").map(|s| {
                    (
                        s.subject.clone(),
                        s.from.clone(),
                        s.detail.clone(),
                        s.outcome.clone(),
                    )
                })
            };
            assert_eq!(transfer_of(&moved), transfer_of(&original));
            assert_eq!(
                (
                    moved.caller_number.as_str(),
                    moved.callee_number.as_str(),
                    moved.outcome
                ),
                (
                    original.caller_number.as_str(),
                    original.callee_number.as_str(),
                    original.outcome
                )
            );
            assert_eq!(moved.answered_by, original.answered_by);
            assert_eq!(path(&moved).last(), path(&original).last());
        }
    }
}
