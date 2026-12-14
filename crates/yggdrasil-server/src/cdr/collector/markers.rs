//! Gestori dei marcatori delle applicazioni di chiamata: IVR, ring group,
//! uscita dalla coda e follow-me.

use super::{
    OpenCall, RawStep, StepKind, StepOutcome, app_step, bounded, is_external_leg,
    marker_destination, non_empty,
};

impl OpenCall {
    /// Marcatore `ivr`: l'ingresso apre il passaggio, scelta o uscita lo
    /// chiudono con la destinazione.
    pub(super) fn ivr_marker(&mut self, at_ms: i64, get: &impl Fn(&str) -> String) {
        let ivr = bounded(&get("ivr"));
        if ivr.is_empty() {
            return;
        }
        let key = || {
            bounded(&get("key"))
                .chars()
                .filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#'))
                .collect::<String>()
        };
        let outcome = match get("result").as_str() {
            "enter" => {
                self.push_step(app_step(at_ms, StepKind::Ivr, ivr));
                return;
            }
            "choice" => StepOutcome::IvrPressed(key()),
            "direct" => StepOutcome::IvrDialed(key()),
            "no_input" => StepOutcome::IvrNoChoice,
            "invalid" => StepOutcome::IvrInvalid,
            _ => return,
        };
        let destination = marker_destination(get);
        self.settle_app_step(at_ms, StepKind::Ivr, ivr, outcome, destination);
    }

    /// Marcatore `ring_group`. `answered` arriva dal canale che risponde: un
    /// canale `ext_out` è un membro esterno, ogni altro un interno.
    pub(super) fn ring_group_marker(
        &mut self,
        at_ms: i64,
        channel: &str,
        get: &impl Fn(&str) -> String,
    ) {
        let group = bounded(&get("ring_group"));
        if group.is_empty() {
            return;
        }
        match get("result").as_str() {
            "enter" => self.push_step(app_step(at_ms, StepKind::RingGroup, group)),
            "answered" => {
                let member = bounded(&get("member"));
                if member.is_empty() {
                    return;
                }
                let who = if is_external_leg(channel) {
                    self.external_answered(at_ms, channel);
                    format!("numero {member}")
                } else {
                    format!("interno {member}")
                };
                self.settle_app_step(
                    at_ms,
                    StepKind::RingGroup,
                    group,
                    StepOutcome::Answered,
                    Some(who),
                );
            }
            "no_answer" => {
                let destination = marker_destination(get);
                self.settle_app_step(
                    at_ms,
                    StepKind::RingGroup,
                    group,
                    StepOutcome::NoAnswer,
                    destination,
                );
            }
            _ => {}
        }
    }

    /// Marcatore `queue_exit`: l'uscita dalla coda (già chiusa da
    /// `QUEUESTATUS`) prende il motivo e la destinazione.
    pub(super) fn queue_exit_marker(
        &mut self,
        at_ms: i64,
        channel: &str,
        get: &impl Fn(&str) -> String,
    ) {
        let number = bounded(&get("queue"));
        let reason = match get("reason").as_str() {
            "timeout" => StepOutcome::QueueTimeout,
            "full" => StepOutcome::QueueFull,
            "no_agents" => StepOutcome::NoAgents,
            _ => return,
        };
        if number.is_empty() {
            return;
        }
        self.caller_left_queue(channel, at_ms);
        let destination = marker_destination(get);
        let leave = self.steps.iter_mut().rev().find(|s| {
            s.kind == StepKind::QueueLeave
                && s.subject == number
                && s.detail.is_none()
                && s.outcome == Some(StepOutcome::Lost)
        });
        match leave {
            Some(leave) => {
                leave.outcome = Some(reason);
                leave.detail = destination;
            }
            None => self.push_step(RawStep {
                outcome: Some(reason),
                detail: destination,
                name: non_empty(bounded(&get("name"))),
                ..app_step(at_ms, StepKind::QueueLeave, number)
            }),
        }
    }

    /// Marcatore `follow_me`: un passaggio per l'ingresso (i telefoni
    /// dell'interno, passo 0) e uno per ogni passo. Se risponde un passo
    /// esterno, la chiamata è risposta per l'interno, come con il cellulare.
    pub(super) fn follow_me_marker(
        &mut self,
        at_ms: i64,
        channel: &str,
        get: &impl Fn(&str) -> String,
    ) {
        let extension = bounded(&get("extension"));
        if extension.is_empty() {
            return;
        }
        match get("result").as_str() {
            "enter" => self.push_step(app_step(at_ms, StepKind::FollowMe, extension)),
            "step" => {
                let Ok(position) = get("step").parse::<u16>() else {
                    return;
                };
                self.push_step(RawStep {
                    detail: marker_destination(get),
                    name: Some(format!("passo {position}")),
                    ..app_step(at_ms, StepKind::FollowMe, extension)
                });
            }
            "answered" => {
                let Ok(position) = get("step").parse::<u16>() else {
                    return;
                };
                let label = (position > 0).then(|| format!("passo {position}"));
                if let Some(open) = self.steps.iter_mut().rev().find(|s| {
                    s.kind == StepKind::FollowMe
                        && s.subject == extension
                        && s.outcome.is_none()
                        && s.name == label
                }) {
                    open.outcome = Some(StepOutcome::Answered);
                }
                if is_external_leg(channel) {
                    self.external_answered(at_ms, channel);
                    self.answered_by.get_or_insert(extension);
                }
            }
            "no_answer" => {
                if let Some(open) = self.steps.iter_mut().rev().find(|s| {
                    s.kind == StepKind::FollowMe && s.subject == extension && s.name.is_none()
                }) {
                    open.outcome = Some(StepOutcome::NoAnswer);
                }
            }
            _ => {}
        }
    }
}
