//! Tipo ed esito dei passaggi del percorso ([`super::RawStep`]). Il testo
//! salvato nel registro chiamate nasce solo da [`StepKind::as_str`] e
//! [`StepOutcome::to_text`], nello scrittore (`to_step`).

/// Tipo di un passaggio: il testo è il `kind` dello `Step` salvato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepKind {
    InboundTrunk,
    InboundRoute,
    TrunkFull,
    Schedule,
    OutboundRoute,
    OutboundTrunk,
    TrunkTry,
    Ring,
    Transfer,
    Retrieved,
    Parked,
    ParkTimeout,
    Paging,
    ClickToCall,
    Recording,
    Hangup,
    Ivr,
    RingGroup,
    QueueEnter,
    QueueLeave,
    FollowMe,
    Sound,
    ExternalRefused,
    Voicemail,
    VoicemailAccess,
    Conference,
    /// Il marcatore `dnd` del dialplan (`MARKER_DND`).
    Dnd,
    Screened,
    PassedBySecretary,
    HopLimit,
    Hotdesk,
}

impl StepKind {
    /// Tutti i tipi, per le prove.
    #[cfg(test)]
    pub const ALL: [StepKind; 31] = [
        StepKind::InboundTrunk,
        StepKind::InboundRoute,
        StepKind::TrunkFull,
        StepKind::Schedule,
        StepKind::OutboundRoute,
        StepKind::OutboundTrunk,
        StepKind::TrunkTry,
        StepKind::Ring,
        StepKind::Transfer,
        StepKind::Retrieved,
        StepKind::Parked,
        StepKind::ParkTimeout,
        StepKind::Paging,
        StepKind::ClickToCall,
        StepKind::Recording,
        StepKind::Hangup,
        StepKind::Ivr,
        StepKind::RingGroup,
        StepKind::QueueEnter,
        StepKind::QueueLeave,
        StepKind::FollowMe,
        StepKind::Sound,
        StepKind::ExternalRefused,
        StepKind::Voicemail,
        StepKind::VoicemailAccess,
        StepKind::Conference,
        StepKind::Dnd,
        StepKind::Screened,
        StepKind::PassedBySecretary,
        StepKind::HopLimit,
        StepKind::Hotdesk,
    ];

    /// Il `kind` del passaggio salvato.
    pub fn as_str(self) -> &'static str {
        match self {
            StepKind::InboundTrunk => "inbound_trunk",
            StepKind::InboundRoute => "inbound_route",
            StepKind::TrunkFull => "trunk_full",
            StepKind::Schedule => "schedule",
            StepKind::OutboundRoute => "outbound_route",
            StepKind::OutboundTrunk => "outbound_trunk",
            StepKind::TrunkTry => "trunk_try",
            StepKind::Ring => "ring",
            StepKind::Transfer => "transfer",
            StepKind::Retrieved => "retrieved",
            StepKind::Parked => "parked",
            StepKind::ParkTimeout => "park_timeout",
            StepKind::Paging => "paging",
            StepKind::ClickToCall => "click_to_call",
            StepKind::Recording => "recording",
            StepKind::Hangup => "hangup",
            StepKind::Ivr => "ivr",
            StepKind::RingGroup => "ring_group",
            StepKind::QueueEnter => "queue_enter",
            StepKind::QueueLeave => "queue_leave",
            StepKind::FollowMe => "follow_me",
            StepKind::Sound => "sound",
            StepKind::ExternalRefused => "external_refused",
            StepKind::Voicemail => "voicemail",
            StepKind::VoicemailAccess => "voicemail_access",
            StepKind::Conference => "conference",
            StepKind::Dnd => "dnd",
            StepKind::Screened => "screened",
            StepKind::PassedBySecretary => "passed_by_secretary",
            StepKind::HopLimit => "hop_limit",
            StepKind::Hotdesk => "hotdesk",
        }
    }
}

impl StepKind {
    /// Il tipo con il testo `text`, per le prove.
    #[cfg(test)]
    pub fn from_text(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// Le prove confrontano i tipi con il testo salvato.
#[cfg(test)]
impl PartialEq<&str> for StepKind {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// Esito di un passaggio: il testo è l'`outcome` dello `Step` salvato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    /// Squillo, ring group o follow-me con risposta.
    Answered,
    /// Uscita dalla coda con la risposta di un operatore.
    QueueAnswered,
    NoAnswer,
    Busy,
    Unreachable,
    /// Uscita dalla coda senza risposta (chi chiama se ne va).
    Lost,
    QueueTimeout,
    QueueFull,
    NoAgents,
    TrunkFull,
    TrunkCongested,
    TrunkUnavailable,
    /// Regola oraria che corrisponde.
    ScheduleMatched,
    ScheduleNotMatched,
    /// `Success`: il passo `dnd` e il `transfer` dell'API, come Asterisk per
    /// un trasferimento riuscito.
    Success,
    /// Click-to-call in cui l'interno non ha mai squillato.
    NotStarted,
    VoicemailLeft,
    VoicemailNotLeft,
    /// Tasto premuto nell'IVR.
    IvrPressed(String),
    /// Interno composto nell'IVR.
    IvrDialed(String),
    IvrNoChoice,
    IvrInvalid,
    /// Esito di Asterisk (trasferimento dal telefono), com'è arrivato.
    Asterisk(String),
}

impl StepOutcome {
    /// L'`outcome` del passaggio salvato.
    pub fn to_text(&self) -> String {
        let text = match self {
            StepOutcome::Answered => "risposto",
            StepOutcome::QueueAnswered => "risposta",
            StepOutcome::NoAnswer => "nessuna risposta",
            StepOutcome::Busy => "occupato",
            StepOutcome::Unreachable => "non raggiungibile",
            StepOutcome::Lost => "persa",
            StepOutcome::QueueTimeout => "tempo massimo",
            StepOutcome::QueueFull => "coda piena",
            StepOutcome::NoAgents => "nessun operatore",
            StepOutcome::TrunkFull => "pieno",
            StepOutcome::TrunkCongested => "congestionato",
            StepOutcome::TrunkUnavailable => "non disponibile",
            StepOutcome::ScheduleMatched => "sì",
            StepOutcome::ScheduleNotMatched => "no",
            StepOutcome::Success => "Success",
            StepOutcome::NotStarted => "non riuscito",
            StepOutcome::VoicemailLeft => "messaggio lasciato",
            StepOutcome::VoicemailNotLeft => "nessun messaggio",
            StepOutcome::IvrPressed(key) => return format!("premuto {key}"),
            StepOutcome::IvrDialed(key) => return format!("composto {key}"),
            StepOutcome::IvrNoChoice => "nessuna scelta",
            StepOutcome::IvrInvalid => "opzione non valida",
            StepOutcome::Asterisk(text) => return text.clone(),
        };
        text.to_string()
    }
}

impl super::RawStep {
    /// Il testo dell'esito, per le prove: come `Option<String>::as_deref`
    /// sul testo salvato. Ogni testo diverso resta in memoria una volta sola
    /// per tutto il processo di prova.
    #[cfg(test)]
    pub fn outcome_text(&self) -> Option<&'static str> {
        use std::collections::HashSet;
        use std::sync::{Mutex, OnceLock};
        static TEXTS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        let text = self.outcome.as_ref()?.to_text();
        let mut texts = TEXTS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(known) = texts.get(text.as_str()) {
            return Some(known);
        }
        let leaked: &'static str = Box::leak(text.into_boxed_str());
        texts.insert(leaked);
        Some(leaked)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use yggdrasil_telephony::config_gen::MARKER_DND;

    use super::*;

    #[test]
    fn step_kinds_have_distinct_texts() {
        let texts: HashSet<&str> = StepKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(texts.len(), StepKind::ALL.len());
        assert_eq!(StepKind::Dnd.as_str(), MARKER_DND);
    }

    #[test]
    fn dynamic_outcomes_keep_their_text() {
        assert_eq!(StepOutcome::IvrPressed("1".into()).to_text(), "premuto 1");
        assert_eq!(
            StepOutcome::IvrDialed("101".into()).to_text(),
            "composto 101"
        );
        assert_eq!(
            StepOutcome::Asterisk("Not Permitted".into()).to_text(),
            "Not Permitted"
        );
    }
}
