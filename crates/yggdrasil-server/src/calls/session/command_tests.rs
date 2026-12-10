//! Prove della macchina a stati dei comandi (spec §7, §8 e §11.2): una per
//! riga della tabella del §11.2, più quelle del piano (Task 6).

use super::*;

const UID: &str = "1795506737.1";
const LEG: &str = "ygg-leg-1795506737.1";
const CNS: &str = "ygg-cns-1795506737.1-1";
const CNS2: &str = "ygg-cns-1795506737.1-2";
const C2C: &str = "ygg-c2c-0123456789abcdef";
const C2C_LEG: &str = "ygg-leg-ygg-c2c-0123456789abcdef";
const TO: &str = "0699887756";

fn hangup(channel: &str) -> Action {
    Action::Hangup {
        channel: channel.to_string(),
    }
}

fn close(actions: Vec<Action>) -> Action {
    Action::Close(actions)
}

fn to_hold(channel: &str) -> Action {
    Action::MoveToHold {
        channel: channel.to_string(),
    }
}

fn to_main(channel: &str) -> Action {
    Action::MoveToMain {
        channel: channel.to_string(),
    }
}

fn add(channel: &str) -> Action {
    Action::AddToBridge {
        channel: channel.to_string(),
    }
}

fn tone(channel: &str, ringing: &str) -> Action {
    Action::StartRingTone {
        channel: channel.to_string(),
        ringing: ringing.to_string(),
    }
}

fn dial_consult(caller: &str) -> Action {
    Action::DialConsult {
        caller: caller.to_string(),
    }
}

fn marker(kind: &'static str, vars: &[(&'static str, &str)]) -> Action {
    Action::Marker {
        kind,
        vars: vars.iter().map(|(k, v)| (*k, v.to_string())).collect(),
    }
}

/// Marcatori dei comandi: in un lotto, un loro errore non disfa nulla.
fn hold_marker() -> Action {
    close(vec![marker("api_hold", &[("party", "")])])
}

fn resume_marker() -> Action {
    close(vec![marker("api_resume", &[("party", "")])])
}

fn transfer_marker(mode: &str) -> Action {
    close(vec![marker(
        "api_transfer",
        &[("from", ""), ("mode", mode)],
    )])
}

fn ok() -> Action {
    Action::Reply(Ok(()))
}

fn err(error: CommandError) -> Action {
    Action::Reply(Err(error))
}

fn command(command: Command, side: Option<Side>) -> Input {
    Input::Command { command, side }
}

fn transfer(to: &str, mode: TransferMode) -> Command {
    Command::Transfer {
        to: to.to_string(),
        mode,
    }
}

fn gone(channel: &str) -> Input {
    Input::PartyGone {
        channel: channel.to_string(),
    }
}

fn progress(channel: &str) -> Input {
    Input::LegProgress {
        channel: channel.to_string(),
    }
}

/// Azioni semplici, con quelle dei lotti di chiusura in fila.
fn flat(actions: &[Action]) -> Vec<Action> {
    actions
        .iter()
        .flat_map(|a| match a {
            Action::Close(lot) => lot.clone(),
            other => vec![other.clone()],
        })
        .collect()
}

/// Runner di prova del contratto del modulo: i passi si fermano al primo
/// che fallisce e mandano `AriFailed`; i lotti girano per intero.
/// Restituisce le azioni tentate, in ordine.
fn drive(session: &mut CallSession, input: Input, fails: impl Fn(&Action) -> bool) -> Vec<Action> {
    let mut attempted = Vec::new();
    let mut next = Some(input);
    while let Some(input) = next.take() {
        for action in session.on(input) {
            match action {
                Action::Close(lot) => attempted.extend(lot),
                step => {
                    attempted.push(step.clone());
                    if fails(&step) {
                        next = Some(Input::AriFailed);
                        break;
                    }
                    if step == Action::Proceed {
                        next = Some(Input::Proceed);
                    }
                }
            }
        }
    }
    attempted
}

/// `on` più il resto di un comando chiesto con `Proceed`, come il runner
/// quando il primo passo riesce.
fn run(session: &mut CallSession, input: Input) -> Vec<Action> {
    let mut actions = session.on(input);
    if actions.last() == Some(&Action::Proceed) {
        actions.extend(session.on(Input::Proceed));
    }
    actions
}

fn replies(actions: &[Action]) -> Vec<Action> {
    flat(actions)
        .into_iter()
        .filter(|a| matches!(a, Action::Reply(_)))
        .collect()
}

// --- Sessioni di partenza ------------------------------------------------

fn ringing() -> CallSession {
    let mut session = CallSession::new();
    session.on(Input::Start {
        caller: UID.to_string(),
        uniqueid: UID.to_string(),
        args: vec!["dial".to_string(), "acme".to_string()],
    });
    session.on(Input::GuardCleared);
    session.on(Input::TenantChecked { active: true });
    session
}

/// Chi chiama (`UID`, lato `Caller`) parla con la gamba (`LEG`, lato `Leg`).
fn talking() -> CallSession {
    let mut session = ringing();
    session.on(Input::LegAnswered);
    session
}

/// `Caller` ha messo in attesa `Leg`.
fn held() -> CallSession {
    let mut session = talking();
    run(&mut session, command(Command::Hold, Some(Side::Caller)));
    session
}

/// `Caller` consulta `TO`; `Leg` in attesa; la consultazione squilla.
fn consulting() -> CallSession {
    let mut session = talking();
    run(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
    );
    session
}

/// Come [`consulting`], con la consultazione che ha risposto.
fn consulting_answered() -> CallSession {
    let mut session = consulting();
    session.on(Input::ConsultAnswered);
    session
}

/// `Caller` ha trasferito alla cieca `Leg` verso `TO`, che squilla.
fn transferring() -> CallSession {
    let mut session = talking();
    run(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
    );
    session
}

fn originate_input() -> Input {
    Input::Originate {
        slug: "acme".to_string(),
        extension: "101".to_string(),
        to: TO.to_string(),
        id: C2C.to_string(),
    }
}

fn c2c_originating() -> CallSession {
    let mut session = CallSession::new();
    session.on(originate_input());
    session
}

fn c2c_ringing() -> CallSession {
    let mut session = c2c_originating();
    session.on(Input::C2cAnswered);
    session
}

fn c2c_talking() -> CallSession {
    let mut session = c2c_ringing();
    session.on(Input::LegAnswered);
    session
}

// --- Valori ---------------------------------------------------------------

#[test]
fn c2c_request_values() {
    let request = c2c_request("acme", "101", TO, "0123456789abcdef");
    assert_eq!(request.endpoint, "Local/101@tenant-acme-sys_c2cring/n");
    assert_eq!(request.app, "yggdrasil-calls");
    assert_eq!(request.app_args, ["c2c", "acme"]);
    assert_eq!(request.channel_id.as_deref(), Some(C2C));
    assert_eq!(
        request.other_channel_id.as_deref(),
        Some("ygg-c2c-0123456789abcdef-2")
    );
    assert_eq!(request.caller_id.as_deref(), Some(TO));
    assert_eq!(request.originator, None);
    assert_eq!(request.formats.as_deref(), Some("alaw,ulaw"));
    assert_eq!(request.timeout_s, 30);
    assert_eq!(
        request.variables.into_iter().collect::<Vec<_>>(),
        [("_YGG_C2C_TO".to_string(), TO.to_string())]
    );
}

#[test]
fn no_request_has_originator_and_formats() {
    // Asterisk 22: 400 «Originator and formats can't both be specified».
    let creates = [
        leg_request("acme", LEG, UID),
        c2c_leg_request("acme", "101", TO, C2C),
        consult_request("acme", "101", TO, UID, 1, TransferMode::Blind, LEG),
        consult_request("acme", "101", TO, UID, 2, TransferMode::Attended, UID),
    ];
    for create in creates {
        assert!(
            create.originator.is_none() || create.formats.is_none(),
            "{create:?}"
        );
    }
    let ring = c2c_request("acme", "101", TO, "0123456789abcdef");
    assert!(ring.originator.is_none() || ring.formats.is_none());
}

#[test]
fn c2c_leg_request_values() {
    assert_eq!(
        c2c_leg_request("acme", "101", TO, C2C),
        AppCreate {
            endpoint: "Local/0699887756@tenant-acme-sys_cmdas_101/n".to_string(),
            app: "yggdrasil-calls".to_string(),
            app_args: vec!["leg".to_string(), "acme".to_string()],
            channel_id: C2C_LEG.to_string(),
            other_channel_id: format!("{C2C_LEG}-2"),
            originator: Some(C2C.to_string()),
            formats: None,
        }
    );
}

#[test]
fn consult_request_values() {
    assert_eq!(
        consult_request("acme", "101", TO, UID, 1, TransferMode::Blind, LEG),
        AppCreate {
            endpoint: "Local/0699887756@tenant-acme-sys_cmdtr_101/n".to_string(),
            app: "yggdrasil-calls".to_string(),
            app_args: vec!["leg".to_string(), "acme".to_string()],
            channel_id: CNS.to_string(),
            other_channel_id: format!("{CNS}-2"),
            originator: Some(LEG.to_string()),
            formats: None,
        }
    );
    let attended = consult_request("acme", "101", TO, UID, 2, TransferMode::Attended, UID);
    assert_eq!(
        attended.endpoint,
        "Local/0699887756@tenant-acme-sys_cmdas_101/n"
    );
    assert_eq!(attended.channel_id, CNS2);
    assert_eq!(hold_bridge_id(UID), "ygg-hold-1795506737.1");
    assert_eq!(hold_bridge_id(C2C), "ygg-hold-ygg-c2c-0123456789abcdef");
}

#[test]
fn with_actor_fills_party_and_consult() {
    // La sessione non conosce gli interni: il runner mette quello risolto.
    let request = consult_request("acme", "", TO, UID, 1, TransferMode::Blind, LEG);
    assert_eq!(
        Action::CreateConsult(request).with_actor("101"),
        Action::CreateConsult(consult_request(
            "acme",
            "101",
            TO,
            UID,
            1,
            TransferMode::Blind,
            LEG
        ))
    );
    assert_eq!(
        hold_marker().with_actor("101"),
        close(vec![marker("api_hold", &[("party", "101")])])
    );
    assert_eq!(
        transfer_marker("blind").with_actor("101"),
        close(vec![marker(
            "api_transfer",
            &[("from", "101"), ("mode", "blind")]
        )])
    );
    assert_eq!(Action::DialLeg.with_actor("101"), Action::DialLeg);
}

#[test]
fn error_codes() {
    let codes = [
        (CommandError::NotAnswered, "call_not_answered"),
        (CommandError::NotAParty, "not_a_party"),
        (CommandError::AlreadyHeld, "already_held"),
        (CommandError::NotHeld, "not_held"),
        (CommandError::TransferInProgress, "transfer_in_progress"),
        (CommandError::NoTransfer, "no_transfer"),
        (CommandError::Unavailable, "call_control_unavailable"),
    ];
    for (error, code) in codes {
        assert_eq!(error.code(), code);
    }
}

// --- Click-to-call (§7, righe 1-7 del §11.2) ------------------------------

#[test]
fn click_to_call_flow() {
    let mut session = CallSession::new();
    let actions = session.on(originate_input());
    assert_eq!(
        actions,
        [
            Action::Originate(c2c_request("acme", "101", TO, "0123456789abcdef")),
            close(vec![marker("click_to_call", &[("extension", "101")])]),
            Action::Register,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Originating);
    assert_eq!(session.control_state(), ControlState::Ringing);
    assert_eq!(session.caller(), C2C);
    assert_eq!(session.uniqueid(), C2C);
    assert_eq!(session.click_to_call(), Some("101"));
    assert_eq!(session.channels(), [C2C]);

    let actions = session.on(Input::C2cAnswered);
    assert_eq!(
        actions,
        [
            Action::CreateBridge {
                id: "ygg-call-ygg-c2c-0123456789abcdef".to_string()
            },
            add(C2C),
            Action::CreateLeg(c2c_leg_request("acme", "101", TO, C2C)),
            add(C2C_LEG),
            close(vec![tone(C2C, C2C_LEG)]),
            Action::DialLeg,
        ]
    );
    assert_eq!(session.state(), State::Ringing);
    assert_eq!(session.leg(), C2C_LEG);
    assert_eq!(session.channels(), [C2C_LEG, C2C]);

    // Risposta di D: nessun `Answer`, nessun esito su `;1`, nessun secondo
    // `Register`.
    let actions = session.on(Input::LegAnswered);
    assert_eq!(
        actions,
        [close(vec![Action::StopRingTone]), Action::UpdateRegistry]
    );
    assert_eq!(session.control_state(), ControlState::Talking);
}

#[test]
fn c2c_marker_failure_keeps_the_call() {
    // V4: il marcatore trova il `;1` già sparito (422); la chiamata resta
    // avviata e la risposta è positiva.
    let mut session = CallSession::new();
    let attempted = drive(&mut session, originate_input(), |a| {
        matches!(a, Action::Marker { .. })
    });
    assert_eq!(attempted.last(), Some(&ok()));
    assert_eq!(session.state(), State::Originating);
}

#[test]
fn originate_failed_unregisters() {
    for input in [Input::OriginateFailed, Input::AriFailed] {
        let mut session = c2c_originating();
        let actions = session.on(input);
        assert_eq!(
            actions,
            [
                close(vec![hangup(C2C), Action::Unregister]),
                err(CommandError::Unavailable)
            ]
        );
        assert!(session.is_finished());
    }
    // Con il runner: l'originate fallisce, niente marcatore né `Reply(Ok)`.
    let mut session = CallSession::new();
    let attempted = drive(&mut session, originate_input(), |a| {
        matches!(a, Action::Originate(_))
    });
    assert_eq!(replies(&attempted), [err(CommandError::Unavailable)]);
    assert!(!attempted.contains(&Action::Register));
}

#[test]
fn c2c_extension_no_answer() {
    let mut session = c2c_originating();
    let actions = session.on(gone(C2C));
    assert_eq!(actions, [close(vec![Action::Unregister])]);
    assert!(
        !flat(&actions)
            .iter()
            .any(|a| matches!(a, Action::Hangup { .. }))
    );
    assert!(session.is_finished());
    // Anche come fine di chi chiama.
    let mut session = c2c_originating();
    assert_eq!(session.end_of(C2C), Some(Input::CallerDestroyed));
    assert_eq!(
        session.on(Input::CallerDestroyed),
        [close(vec![Action::Unregister])]
    );
}

#[test]
fn c2c_destination_busy_closes_extension() {
    let mut session = c2c_ringing();
    let actions = session.on(Input::LegDestroyed);
    assert_eq!(
        actions,
        [close(vec![
            Action::StopRingTone,
            hangup(C2C),
            Action::DestroyBridge,
            Action::Unregister,
        ])]
    );
    let all = flat(&actions);
    assert!(!all.contains(&Action::ReadResult));
    assert!(!all.contains(&Action::Continue));
    assert!(session.is_finished());

    // Con il tono già fermato dal `PROGRESS`.
    let mut session = c2c_ringing();
    session.on(progress(C2C_LEG));
    assert_eq!(
        session.on(gone(C2C_LEG)),
        [close(vec![
            hangup(C2C),
            Action::DestroyBridge,
            Action::Unregister
        ])]
    );
}

#[test]
fn c2c_extension_hangs_up_while_destination_rings() {
    let mut session = c2c_ringing();
    let actions = session.on(Input::CallerDestroyed);
    assert_eq!(
        actions,
        [close(vec![
            Action::StopRingTone,
            hangup(C2C_LEG),
            Action::DestroyBridge,
            Action::Unregister,
        ])]
    );
    assert!(!flat(&actions).contains(&Action::Continue));
    assert!(session.is_finished());
}

#[test]
fn c2c_leg_failure_closes_without_continue() {
    let mut session = c2c_originating();
    let attempted = drive(&mut session, Input::C2cAnswered, |a| {
        matches!(a, Action::CreateLeg(_))
    });
    assert_eq!(
        attempted[attempted.len() - 5..],
        [
            Action::StopRingTone,
            hangup(C2C_LEG),
            hangup(C2C),
            Action::DestroyBridge,
            Action::Unregister,
        ]
    );
    assert!(!attempted.contains(&Action::DialLeg));
    assert!(!attempted.contains(&Action::Continue));
    assert!(session.is_finished());
}

#[test]
fn c2c_commands_while_originating() {
    let mut session = c2c_originating();
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Caller))),
        [err(CommandError::NotAnswered)]
    );
    assert_eq!(
        run(&mut session, command(Command::Hangup, None)),
        [close(vec![hangup(C2C), Action::Unregister]), ok()]
    );
    assert!(session.is_finished());
}

#[test]
fn ring_tone_before_dial() {
    // Click-to-call: sul `;1` d'anello, prima di `DialLeg`.
    let mut session = c2c_originating();
    let actions = flat(&session.on(Input::C2cAnswered));
    let start = actions.iter().position(|a| *a == tone(C2C, C2C_LEG));
    let dial = actions.iter().position(|a| *a == Action::DialLeg);
    assert!(start.is_some() && start < dial, "{actions:?}");
    assert_eq!(
        session.on(progress(C2C_LEG)),
        [close(vec![Action::StopRingTone])]
    );

    // Cieco: su `T`, dopo il ritorno dall'attesa, prima di `DialConsult`.
    let mut session = held();
    let actions = flat(&run(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
    ));
    let back = actions.iter().position(|a| *a == to_main(LEG));
    let start = actions.iter().position(|a| *a == tone(LEG, CNS));
    let dial = actions.iter().position(|a| *a == dial_consult(LEG));
    assert!(
        back.is_some() && back < start && start < dial,
        "{actions:?}"
    );
    assert_eq!(
        session.on(progress(CNS)),
        [close(vec![Action::StopRingTone])]
    );

    // Assistito: sul lato di chi agisce, prima di `DialConsult`.
    let mut session = talking();
    let actions = flat(&run(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
    ));
    let start = actions.iter().position(|a| *a == tone(UID, CNS));
    let dial = actions.iter().position(|a| *a == dial_consult(UID));
    assert!(start.is_some() && start < dial, "{actions:?}");
    assert_eq!(
        session.on(progress(CNS)),
        [close(vec![Action::StopRingTone])]
    );
}

#[test]
fn ring_tone_until_progress() {
    // Il tono resta acceso finché la gamba non dà `PROGRESS`/`ANSWER`:
    // il progresso di un altro canale non lo ferma, un secondo progresso
    // non fa nulla.
    let mut session = c2c_ringing();
    assert!(session.on(progress(C2C)).is_empty());
    assert!(session.on(progress("altro")).is_empty());
    assert_eq!(
        session.on(progress(C2C_LEG)),
        [close(vec![Action::StopRingTone])]
    );
    assert!(session.on(progress(C2C_LEG)).is_empty());
    // Fermato dal progresso: la risposta non lo ferma di nuovo.
    assert_eq!(session.on(Input::LegAnswered), [Action::UpdateRegistry]);

    // Senza progresso, la risposta della consultazione lo ferma.
    let mut session = consulting();
    assert_eq!(
        session.on(Input::ConsultAnswered),
        [close(vec![Action::StopRingTone]), Action::UpdateRegistry]
    );
    // Una chiamata del pezzo 4 non ha tono.
    let mut session = ringing();
    assert!(session.on(progress(LEG)).is_empty());
}

#[test]
fn c2c_commands_after_answer() {
    // Il lato `Caller` è il `;1` d'anello (l'interno A), `Leg` la gamba
    // verso D.
    let mut session = c2c_talking();
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Caller))),
        [
            to_hold(C2C_LEG),
            Action::StartHoldMusic,
            hold_marker(),
            Action::UpdateRegistry,
            ok()
        ]
    );
    assert_eq!(session.hold_bridge(), "ygg-hold-ygg-c2c-0123456789abcdef");
}

// --- Registro delle chiamate del pezzo 4 (righe 4, 7 e 8) ------------------

#[test]
fn phone_call_registered_while_ringing() {
    let mut session = CallSession::new();
    session.on(Input::Start {
        caller: UID.to_string(),
        uniqueid: UID.to_string(),
        args: vec!["dial".to_string(), "acme".to_string()],
    });
    session.on(Input::GuardCleared);
    let actions = session.on(Input::TenantChecked { active: true });
    let dial = actions.iter().position(|a| *a == Action::DialLeg);
    let register = actions.iter().position(|a| *a == Action::Register);
    assert!(dial.is_some() && dial < register, "{actions:?}");
    assert_eq!(session.control_state(), ControlState::Ringing);

    let mut answered = session.clone();
    let actions = answered.on(Input::LegAnswered);
    assert_eq!(
        actions,
        [Action::Answer, Action::UpdateRegistry, answered_result()]
    );
    assert!(!flat(&actions).contains(&Action::Register));
    assert_eq!(answered.control_state(), ControlState::Talking);

    let actions = session.clone().on(Input::LegDestroyed);
    assert_eq!(
        actions,
        [
            close(vec![Action::DestroyBridge, Action::Unregister]),
            Action::ReadResult
        ]
    );
    assert_eq!(
        session.on(Input::CallerDestroyed),
        [close(vec![
            hangup(LEG),
            Action::DestroyBridge,
            Action::Unregister
        ])]
    );
}

#[test]
fn hangup_while_ringing_closes_caller_without_continue() {
    let mut session = ringing();
    let actions = run(&mut session, command(Command::Hangup, None));
    assert_eq!(
        actions,
        [
            close(vec![
                hangup(LEG),
                hangup(UID),
                Action::DestroyBridge,
                Action::Unregister
            ]),
            ok()
        ]
    );
    let all = flat(&actions);
    assert!(!all.contains(&Action::Continue));
    assert!(!all.contains(&Action::ReadResult));
    assert!(session.is_finished());
    // La fine della gamba dopo il riaggancio non legge l'esito.
    assert!(session.on(Input::LegDestroyed).is_empty());
}

#[test]
fn command_while_ringing_conflict() {
    for side in [Some(Side::Caller), Some(Side::Leg), None] {
        for cmd in [
            Command::Hold,
            Command::Resume,
            transfer(TO, TransferMode::Blind),
            transfer(TO, TransferMode::Attended),
        ] {
            let mut session = ringing();
            assert_eq!(
                run(&mut session, command(cmd.clone(), side)),
                [err(CommandError::NotAnswered)],
                "{cmd:?}"
            );
            assert_eq!(session.state(), State::Ringing);
        }
    }
    for cmd in [Command::Complete, Command::Cancel] {
        let mut session = ringing();
        assert_eq!(
            run(&mut session, command(cmd, None)),
            [err(CommandError::NoTransfer)]
        );
    }
    let mut session = ringing();
    assert_eq!(
        replies(&run(&mut session, command(Command::Hangup, None))),
        [ok()]
    );
}

#[test]
fn command_on_a_finished_session_is_unavailable() {
    let mut session = talking();
    session.on(Input::LegDestroyed);
    assert!(session.is_finished());
    assert_eq!(
        run(&mut session, command(Command::Hangup, None)),
        [err(CommandError::Unavailable)]
    );
    let mut session = CallSession::new();
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Caller))),
        [err(CommandError::Unavailable)]
    );
}

// --- Attesa e ripresa (§8.2, righe 9 e 10) ---------------------------------

#[test]
fn hold_moves_other_side() {
    let mut session = talking();
    let actions = run(&mut session, command(Command::Hold, Some(Side::Caller)));
    assert_eq!(
        actions,
        [
            to_hold(LEG),
            Action::StartHoldMusic,
            hold_marker(),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), Some(Side::Caller));
    assert_eq!(session.hold_bridge(), "ygg-hold-1795506737.1");

    // Dall'altro lato: chi chiama va in attesa.
    let mut session = talking();
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Leg)))[0],
        to_hold(UID)
    );
    assert_eq!(session.held_by(), Some(Side::Leg));
}

#[test]
fn hold_twice_same_side_is_noop() {
    let mut session = held();
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Caller))),
        [ok()]
    );
    assert_eq!(session.held_by(), Some(Side::Caller));
}

#[test]
fn hold_other_side_conflict() {
    let mut session = held();
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Leg))),
        [err(CommandError::AlreadyHeld)]
    );
    assert_eq!(session.held_by(), Some(Side::Caller));
}

#[test]
fn resume_without_hold_conflict() {
    let mut session = talking();
    assert_eq!(
        run(&mut session, command(Command::Resume, Some(Side::Caller))),
        [err(CommandError::NotHeld)]
    );
}

#[test]
fn command_without_party() {
    for cmd in [
        Command::Hold,
        Command::Resume,
        transfer(TO, TransferMode::Blind),
    ] {
        let mut session = held();
        assert_eq!(
            run(&mut session, command(cmd, None)),
            [err(CommandError::NotAParty)]
        );
        assert_eq!(session.held_by(), Some(Side::Caller));
    }
}

#[test]
fn resume_stops_music_first() {
    // V3: la musica si ferma prima di togliere `T` dal bridge d'attesa.
    let mut session = held();
    let actions = run(&mut session, command(Command::Resume, Some(Side::Caller)));
    assert_eq!(
        actions,
        [
            close(vec![Action::StopHoldMusic]),
            to_main(LEG),
            resume_marker(),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.held_by(), None);
    // Anche la parte in attesa può riprendere.
    let mut session = held();
    assert_eq!(
        replies(&run(
            &mut session,
            command(Command::Resume, Some(Side::Leg))
        )),
        [ok()]
    );
    assert_eq!(session.held_by(), None);
}

#[test]
fn second_hold_reuses_the_bridge() {
    let mut session = held();
    run(&mut session, command(Command::Resume, Some(Side::Caller)));
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Leg)))[0],
        to_hold(UID)
    );
}

#[test]
fn failed_move_rolls_back() {
    let mut session = talking();
    let attempted = drive(
        &mut session,
        command(Command::Hold, Some(Side::Caller)),
        |a| matches!(a, Action::MoveToHold { .. }),
    );
    assert_eq!(
        attempted,
        [
            to_hold(LEG),
            Action::StopHoldMusic,
            to_main(LEG),
            Action::UpdateRegistry,
            err(CommandError::Unavailable),
        ]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), None);
    // La sessione accetta altri comandi.
    assert_eq!(
        replies(&run(
            &mut session,
            command(Command::Hold, Some(Side::Caller))
        )),
        [ok()]
    );
}

#[test]
fn failed_hold_marker_rolls_back() {
    // Un marcatore fallito (V4: 422) non disfa l'attesa riuscita: è in un
    // lotto, e un'azione di un lotto che fallisce non manda `AriFailed`.
    let mut session = talking();
    let attempted = drive(
        &mut session,
        command(Command::Hold, Some(Side::Caller)),
        |a| matches!(a, Action::Marker { .. }),
    );
    assert_eq!(
        attempted,
        [
            to_hold(LEG),
            Action::StartHoldMusic,
            marker("api_hold", &[("party", "")]),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.held_by(), Some(Side::Caller));
    assert_eq!(session.state(), State::Talking);
}

#[test]
fn failed_resume_marker_keeps_resume() {
    let mut session = held();
    let attempted = drive(
        &mut session,
        command(Command::Resume, Some(Side::Caller)),
        |a| matches!(a, Action::Marker { .. }),
    );
    assert_eq!(replies(&attempted), [ok()]);
    assert_eq!(attempted.iter().filter(|a| **a == to_main(LEG)).count(), 1);
    assert_eq!(session.held_by(), None);
    assert_eq!(session.state(), State::Talking);
}

#[test]
fn failed_blind_marker_keeps_transfer() {
    let mut session = talking();
    let attempted = drive(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
        |a| matches!(a, Action::Marker { .. }),
    );
    assert_eq!(replies(&attempted), [ok()]);
    assert!(!attempted.contains(&hangup(LEG)), "{attempted:?}");
    assert!(attempted.contains(&dial_consult(LEG)));
    assert_eq!(session.state(), State::Transferring);
    assert_eq!(session.channels(), [LEG, CNS]);
}

#[test]
fn failed_complete_marker_keeps_transfer() {
    let mut session = consulting_answered();
    let attempted = drive(&mut session, command(Command::Complete, None), |a| {
        matches!(a, Action::Marker { .. })
    });
    assert_eq!(replies(&attempted), [ok()]);
    assert!(!attempted.contains(&hangup(LEG)));
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.channels(), [LEG, CNS]);
}

#[test]
fn blind_actor_hangup_failure_changes_nothing() {
    let mut session = held();
    let attempted = drive(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
        |a| *a == hangup(UID),
    );
    assert_eq!(attempted, [hangup(UID), err(CommandError::Unavailable)]);
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), Some(Side::Caller));
    assert_eq!(session.channels(), [LEG, UID]);
    // La fine di chi doveva uscire chiude ancora la chiamata come prima.
    assert_eq!(session.end_of(UID), Some(Input::CallerDestroyed));
    // Un secondo tentativo usa la prima consultazione.
    let actions = run(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
    );
    assert!(flat(&actions).contains(&add(CNS)), "{actions:?}");
}

#[test]
fn complete_actor_hangup_failure_changes_nothing() {
    let mut session = consulting_answered();
    let attempted = drive(&mut session, command(Command::Complete, None), |a| {
        *a == hangup(UID)
    });
    assert_eq!(attempted, [hangup(UID), err(CommandError::Unavailable)]);
    assert_eq!(session.state(), State::Consulting);
    assert_eq!(session.held_by(), Some(Side::Caller));
    assert_eq!(session.channels(), [LEG, UID, CNS]);
}

#[test]
fn attended_from_hold_failure_keeps_hold() {
    // Partito da un'attesa già in corso: il ritorno lascia `T` in attesa.
    let mut session = held();
    let attempted = drive(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
        |a| matches!(a, Action::DialConsult { .. }),
    );
    assert_eq!(
        attempted[attempted.len() - 4..],
        [
            Action::StopRingTone,
            hangup(CNS),
            Action::UpdateRegistry,
            err(CommandError::Unavailable),
        ]
    );
    assert!(!attempted.contains(&to_main(LEG)), "{attempted:?}");
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), Some(Side::Caller));
    assert_eq!(session.channels(), [LEG, UID]);
    assert_eq!(session.end_of(CNS), None);
}

#[test]
fn failed_rollback_closes_the_call() {
    // Meglio una chiamata chiusa che una parte isolata per sempre.
    let mut session = talking();
    let attempted = drive(
        &mut session,
        command(Command::Hold, Some(Side::Caller)),
        |a| matches!(a, Action::MoveToHold { .. } | Action::MoveToMain { .. }),
    );
    assert_eq!(
        attempted[attempted.len() - 6..],
        [
            hangup(LEG),
            hangup(UID),
            Action::DestroyBridge,
            Action::DestroyHoldBridge,
            Action::Unregister,
            err(CommandError::Unavailable),
        ]
    );
    assert_eq!(replies(&attempted), [err(CommandError::Unavailable)]);
    assert!(session.is_finished());
}

#[test]
fn ari_failure_without_command_is_ignored() {
    // Un `AriFailed` che non segue i passi di un comando non fa nulla in
    // `Talking` (come nel pezzo 4).
    let mut session = held();
    session.on(Input::LegAnswered);
    assert!(session.on(Input::AriFailed).is_empty());
    assert_eq!(session.held_by(), Some(Side::Caller));
}

// --- Trasferimento cieco (§8.3, righe 11, 16, 17 e 18) ---------------------

#[test]
fn blind_hangs_up_actor_and_dials() {
    let mut session = talking();
    let actions = run(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
    );
    assert_eq!(
        actions,
        [
            hangup(UID),
            Action::Proceed,
            Action::CreateConsult(consult_request(
                "acme",
                "",
                TO,
                UID,
                1,
                TransferMode::Blind,
                LEG
            )),
            add(CNS),
            transfer_marker("blind"),
            close(vec![tone(LEG, CNS)]),
            dial_consult(LEG),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Transferring);
    assert_eq!(session.control_state(), ControlState::Transferring);
    assert_eq!(session.consultation(), CNS);
    // La consultazione prende il posto di chi ha trasferito.
    assert_eq!(session.caller(), CNS);
    assert_eq!(session.channels(), [LEG, CNS]);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::CreateConsult(r) if r.endpoint.contains("sys_cmdtr_")))
    );
}

#[test]
fn blind_from_hold_returns_transferee_first() {
    let mut session = held();
    let actions = run(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
    );
    assert_eq!(
        actions[..4],
        [
            hangup(UID),
            Action::Proceed,
            close(vec![Action::StopHoldMusic]),
            to_main(LEG)
        ]
    );
    assert_eq!(session.held_by(), None);
    // Chi è in attesa non trasferisce.
    let mut session = held();
    assert_eq!(
        run(
            &mut session,
            command(transfer(TO, TransferMode::Blind), Some(Side::Leg))
        ),
        [err(CommandError::AlreadyHeld)]
    );
}

#[test]
fn blind_answered_talks() {
    let mut session = transferring();
    assert_eq!(
        session.on(Input::ConsultAnswered),
        [close(vec![Action::StopRingTone]), Action::UpdateRegistry]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.consultation(), "");
    assert_eq!(session.channels(), [LEG, CNS]);
    // La conversazione continua come ogni altra: la fine di un lato chiude
    // l'altro.
    assert_eq!(
        session.on(gone(CNS)),
        [close(vec![
            hangup(LEG),
            Action::DestroyBridge,
            Action::Unregister
        ])]
    );
}

#[test]
fn blind_failed_closes_transferee() {
    let mut session = transferring();
    assert_eq!(
        session.on(gone(CNS)),
        [close(vec![
            Action::StopRingTone,
            hangup(LEG),
            Action::DestroyBridge,
            Action::Unregister,
        ])]
    );
    assert!(session.is_finished());
}

#[test]
fn transferee_gone_during_blind() {
    let mut session = transferring();
    assert_eq!(session.end_of(LEG), Some(Input::LegDestroyed));
    assert_eq!(
        session.on(Input::LegDestroyed),
        [close(vec![
            Action::StopRingTone,
            hangup(CNS),
            Action::DestroyBridge,
            Action::Unregister,
        ])]
    );
    assert!(session.is_finished());
}

#[test]
fn leaving_channel_does_not_close_call() {
    let mut session = transferring();
    assert_eq!(
        session.end_of(UID),
        Some(Input::PartyGone {
            channel: UID.to_string()
        })
    );
    assert!(session.on(gone(UID)).is_empty());
    assert_eq!(session.state(), State::Transferring);
    // Una seconda volta il canale non è più della sessione.
    assert_eq!(session.end_of(UID), None);

    let mut session = consulting_answered();
    run(&mut session, command(Command::Complete, None));
    assert!(session.on(gone(UID)).is_empty());
    assert_eq!(session.state(), State::Talking);
}

#[test]
fn blind_failure_closes_the_call() {
    let mut session = talking();
    let attempted = drive(
        &mut session,
        command(transfer(TO, TransferMode::Blind), Some(Side::Caller)),
        |a| matches!(a, Action::DialConsult { .. }),
    );
    let tail = attempted[attempted.len() - 7..].to_vec();
    assert_eq!(
        tail,
        [
            Action::StopRingTone,
            hangup(LEG),
            hangup(CNS),
            hangup(UID),
            Action::DestroyBridge,
            Action::Unregister,
            err(CommandError::Unavailable),
        ]
    );
    assert!(session.is_finished());
}

#[test]
fn commands_during_blind() {
    let mut session = transferring();
    assert_eq!(
        run(
            &mut session,
            command(transfer(TO, TransferMode::Blind), Some(Side::Leg))
        ),
        [err(CommandError::TransferInProgress)]
    );
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Leg))),
        [err(CommandError::TransferInProgress)]
    );
    assert_eq!(
        run(&mut session, command(Command::Complete, None)),
        [err(CommandError::NoTransfer)]
    );
}

// --- Trasferimento assistito (§8.4, righe 12-15) ---------------------------

#[test]
fn attended_holds_and_dials() {
    let mut session = talking();
    let actions = run(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
    );
    assert_eq!(
        actions,
        [
            to_hold(LEG),
            Action::StartHoldMusic,
            hold_marker(),
            Action::CreateConsult(consult_request(
                "acme",
                "",
                TO,
                UID,
                1,
                TransferMode::Attended,
                UID
            )),
            add(CNS),
            close(vec![tone(UID, CNS)]),
            dial_consult(UID),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Consulting);
    assert_eq!(session.control_state(), ControlState::Consulting);
    assert_eq!(session.held_by(), Some(Side::Caller));
    assert_eq!(session.channels(), [LEG, UID, CNS]);
}

#[test]
fn attended_from_hold_skips_the_move() {
    let mut session = held();
    let actions = run(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
    );
    assert!(
        matches!(actions[0], Action::CreateConsult(_)),
        "{actions:?}"
    );
    assert!(!flat(&actions).contains(&to_hold(LEG)));
    assert_eq!(session.state(), State::Consulting);
}

#[test]
fn attended_complete() {
    let mut session = consulting_answered();
    let actions = run(&mut session, command(Command::Complete, None));
    assert_eq!(
        actions,
        [
            hangup(UID),
            Action::Proceed,
            close(vec![Action::StopHoldMusic]),
            to_main(LEG),
            resume_marker(),
            transfer_marker("attended"),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), None);
    assert_eq!(session.channels(), [LEG, CNS]);
    assert_eq!(session.consultation(), "");
}

#[test]
fn complete_while_ringing_moves_tone() {
    let mut session = consulting();
    let actions = run(&mut session, command(Command::Complete, None));
    assert_eq!(
        actions,
        [
            hangup(UID),
            Action::Proceed,
            close(vec![Action::StopRingTone]),
            close(vec![Action::StopHoldMusic]),
            to_main(LEG),
            close(vec![tone(LEG, CNS)]),
            resume_marker(),
            transfer_marker("attended"),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Transferring);
    // La consultazione che esce senza risposta chiude il trasferito.
    assert_eq!(
        session.on(gone(CNS)),
        [close(vec![
            Action::StopRingTone,
            hangup(LEG),
            Action::DestroyBridge,
            Action::DestroyHoldBridge,
            Action::Unregister,
        ])]
    );
}

#[test]
fn attended_cancel() {
    let mut session = consulting_answered();
    let actions = run(&mut session, command(Command::Cancel, None));
    assert_eq!(
        actions,
        [
            close(vec![hangup(CNS)]),
            close(vec![Action::StopHoldMusic]),
            to_main(LEG),
            resume_marker(),
            Action::UpdateRegistry,
            ok(),
        ]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), None);
    assert_eq!(session.channels(), [LEG, UID]);
    // La fine della consultazione chiusa non tocca la chiamata.
    assert!(session.on(gone(CNS)).is_empty());
    assert_eq!(session.state(), State::Talking);
}

#[test]
fn consult_gone_cancels() {
    let mut session = consulting();
    assert_eq!(
        session.end_of(CNS),
        Some(Input::PartyGone {
            channel: CNS.to_string()
        })
    );
    let actions = session.on(gone(CNS));
    assert_eq!(
        actions,
        [
            close(vec![Action::StopRingTone, hangup(CNS)]),
            close(vec![Action::StopHoldMusic]),
            to_main(LEG),
            resume_marker(),
            Action::UpdateRegistry,
        ]
    );
    assert!(replies(&actions).is_empty());
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), None);
}

#[test]
fn actor_gone_completes() {
    let mut session = consulting_answered();
    let actions = session.on(Input::CallerDestroyed);
    assert_eq!(
        actions,
        [
            close(vec![Action::StopHoldMusic]),
            to_main(LEG),
            resume_marker(),
            transfer_marker("attended"),
            Action::UpdateRegistry,
        ]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.channels(), [LEG, CNS]);
    // Mai la chiusura del trasferito.
    assert!(!flat(&actions).contains(&hangup(LEG)));

    // Con la consultazione che squilla: il tono passa a `T`.
    let mut session = consulting();
    let actions = session.on(gone(UID));
    assert!(flat(&actions).contains(&tone(LEG, CNS)), "{actions:?}");
    assert_eq!(session.state(), State::Transferring);
}

#[test]
fn transferee_gone_keeps_consult() {
    let mut session = consulting_answered();
    let actions = session.on(Input::LegDestroyed);
    assert_eq!(
        actions,
        [close(vec![Action::StopHoldMusic]), Action::UpdateRegistry]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), None);
    assert_eq!(session.channels(), [CNS, UID]);
    // A e la consultazione parlano: la fine di uno chiude l'altro.
    assert_eq!(
        session.on(gone(UID)),
        [close(vec![
            hangup(CNS),
            Action::DestroyBridge,
            Action::DestroyHoldBridge,
            Action::Unregister,
        ])]
    );

    // Con la consultazione che squilla: A aspetta la risposta.
    let mut session = consulting();
    session.on(gone(LEG));
    assert_eq!(session.state(), State::Transferring);
    assert_eq!(
        session.on(Input::ConsultAnswered),
        [close(vec![Action::StopRingTone]), Action::UpdateRegistry]
    );
    assert_eq!(session.state(), State::Talking);
}

#[test]
fn commands_during_consultation() {
    let mut session = consulting();
    assert_eq!(
        run(
            &mut session,
            command(transfer(TO, TransferMode::Attended), Some(Side::Caller))
        ),
        [err(CommandError::TransferInProgress)]
    );
    assert_eq!(
        run(&mut session, command(Command::Resume, Some(Side::Caller))),
        [err(CommandError::TransferInProgress)]
    );
    let mut session = talking();
    for cmd in [Command::Complete, Command::Cancel] {
        assert_eq!(
            run(&mut session, command(cmd, None)),
            [err(CommandError::NoTransfer)]
        );
    }
}

#[test]
fn failed_consult_dial_restores() {
    let mut session = talking();
    let attempted = drive(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
        |a| matches!(a, Action::CreateConsult(_)),
    );
    // V3: la musica si ferma prima di riportare `T`. L'`api_hold` era già
    // partito: il ritorno manda `api_resume`, nel suo lotto.
    assert!(attempted[..4].contains(&marker("api_hold", &[("party", "")])));
    assert_eq!(
        attempted[4..],
        [
            Action::StopRingTone,
            hangup(CNS),
            Action::StopHoldMusic,
            to_main(LEG),
            marker("api_resume", &[("party", "")]),
            Action::UpdateRegistry,
            err(CommandError::Unavailable),
        ]
    );
    assert_eq!(session.state(), State::Talking);
    assert_eq!(session.held_by(), None);
    assert_eq!(session.channels(), [LEG, UID]);
    // Un secondo tentativo usa una consultazione nuova.
    let actions = run(
        &mut session,
        command(transfer(TO, TransferMode::Attended), Some(Side::Caller)),
    );
    assert!(flat(&actions).contains(&add(CNS2)), "{actions:?}");
}

/// Il ritorno da un'attesa annunciata manda `api_resume` in un lotto;
/// da un'attesa mai annunciata (`failed_move_rolls_back`) no.
#[test]
fn failed_resume_restores_and_announces() {
    let tries = std::cell::Cell::new(0);
    // Il primo `MoveToMain` della ripresa fallisce, il ritorno riesce.
    let mut session = held();
    let attempted = drive(
        &mut session,
        command(Command::Resume, Some(Side::Caller)),
        |a| {
            matches!(a, Action::MoveToMain { .. }) && {
                tries.set(tries.get() + 1);
                tries.get() == 1
            }
        },
    );
    assert_eq!(
        attempted,
        [
            Action::StopHoldMusic,
            to_main(LEG),
            Action::StopHoldMusic,
            to_main(LEG),
            marker("api_resume", &[("party", "")]),
            Action::UpdateRegistry,
            err(CommandError::Unavailable),
        ]
    );
    assert_eq!(session.held_by(), None);
    assert_eq!(session.state(), State::Talking);
}

#[test]
fn failed_complete_closes_the_call() {
    let mut session = consulting_answered();
    let attempted = drive(&mut session, command(Command::Complete, None), |a| {
        matches!(a, Action::MoveToMain { .. })
    });
    assert_eq!(replies(&attempted), [err(CommandError::Unavailable)]);
    assert!(attempted.contains(&hangup(LEG)));
    assert!(attempted.contains(&Action::DestroyHoldBridge));
    assert!(session.is_finished());
}

// --- Chiusure (righe 19-21) ------------------------------------------------

#[test]
fn hangup_closes_everything() {
    let mut session = consulting();
    let channels = session.channels();
    assert_eq!(channels, [LEG, UID, CNS]);
    let actions = run(&mut session, command(Command::Hangup, None));
    assert_eq!(
        actions,
        [
            close(vec![
                Action::StopRingTone,
                hangup(LEG),
                hangup(UID),
                hangup(CNS),
                Action::DestroyBridge,
                Action::DestroyHoldBridge,
                Action::Unregister,
            ]),
            ok(),
        ]
    );
    assert!(session.is_finished());
    // Le fini che seguono non fanno nulla.
    assert!(session.on(gone(CNS)).is_empty());
    assert!(session.on(Input::LegDestroyed).is_empty());

    let mut session = talking();
    assert_eq!(
        run(&mut session, command(Command::Hangup, Some(Side::Leg))),
        [
            close(vec![
                hangup(LEG),
                hangup(UID),
                Action::DestroyBridge,
                Action::Unregister
            ]),
            ok()
        ]
    );
}

#[test]
fn side_gone_closes_hold_bridge() {
    let mut session = held();
    assert_eq!(
        session.on(Input::CallerDestroyed),
        [close(vec![
            hangup(LEG),
            Action::DestroyBridge,
            Action::DestroyHoldBridge,
            Action::Unregister,
        ])]
    );
    assert!(session.is_finished());
    // Anche come `PartyGone`, e per il lato in attesa.
    let mut session = held();
    assert_eq!(
        session.on(gone(LEG)),
        [close(vec![
            hangup(UID),
            Action::DestroyBridge,
            Action::DestroyHoldBridge,
            Action::Unregister,
        ])]
    );
}

// --- Trasferimenti fatti dal telefono (§8.5) -------------------------------

#[test]
fn phone_transfer_replaces_any_side() {
    let mut session = talking();
    let actions = session.on(Input::Transfer {
        channel: "1795506737.9".to_string(),
        replaced: LEG.to_string(),
    });
    assert!(actions.is_empty());
    assert_eq!(session.leg(), "1795506737.9");
    assert_eq!(session.end_of(LEG), None);
    assert_eq!(session.end_of("1795506737.9"), Some(Input::LegDestroyed));
    assert_eq!(
        run(&mut session, command(Command::Hold, Some(Side::Caller)))[0],
        to_hold("1795506737.9")
    );

    // Durante un cieco in squillo il trasferito sostituito resta il lato.
    let mut session = transferring();
    session.on(Input::Transfer {
        channel: "1795506737.9".to_string(),
        replaced: LEG.to_string(),
    });
    assert_eq!(
        session.on(gone(CNS)),
        [close(vec![
            Action::StopRingTone,
            hangup("1795506737.9"),
            Action::DestroyBridge,
            Action::Unregister,
        ])]
    );
}

#[test]
fn refer_during_hold_swaps_in_place() {
    let mut session = held();
    session.on(Input::Transfer {
        channel: "1795506737.9".to_string(),
        replaced: LEG.to_string(),
    });
    assert_eq!(session.held_by(), Some(Side::Caller));
    let actions = run(&mut session, command(Command::Resume, Some(Side::Caller)));
    assert!(
        flat(&actions).contains(&to_main("1795506737.9")),
        "{actions:?}"
    );

    // Consultazione sostituita durante `Consulting`.
    let mut session = consulting();
    session.on(Input::Transfer {
        channel: "1795506737.7".to_string(),
        replaced: CNS.to_string(),
    });
    assert_eq!(session.consultation(), "1795506737.7");
    assert_eq!(session.channels(), [LEG, UID, "1795506737.7"]);
    assert_eq!(
        session.on(progress("1795506737.7")),
        [close(vec![Action::StopRingTone])]
    );
    let actions = run(&mut session, command(Command::Cancel, None));
    assert_eq!(actions[0], close(vec![hangup("1795506737.7")]));
    assert!(session.on(gone(CNS)).is_empty());
}
