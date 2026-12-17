//! Destinazione di una chiamata: dove manda una rotta, un IVR, un ring
//! group, una coda, un attuatore o un instradamento dinamico. Il tipo sta
//! qui (e non in `yggdrasil-telephony`) perché lo citano anche i passi di un
//! attuatore (`goto`, vedi [`crate::flow`]); `yggdrasil-telephony` lo riesporta dai
//! percorsi di prima (`route`, `voicemail`).
//!
//! Qui solo i metodi puri. Quelli che dipendono da telephony (il
//! riferimento a cui porta una destinazione) sono funzioni libere di
//! `yggdrasil_telephony::references`.

use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Tipo di destinazione. `number` di [`Destination`] porta il numero o il
/// nome dell'elemento; i valori su MongoDB sono quelli di serde, in
/// snake_case, e un tipo nuovo (per esempio `voicemail`) si aggiunge senza
/// migrare i documenti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Extension,
    Queue,
    Ivr,
    RingGroup,
    /// Riproduce l'audio della libreria e riaggancia.
    Sound,
    /// Riaggancia; `number` vuoto.
    Hangup,
    /// Numero esterno, chiamato con la classe per le uscite esterne
    /// dell'elemento.
    External,
    /// Casella vocale dell'interno `number`, con `greeting` a scelta.
    Voicemail,
    /// Accesso alle caselle (chiede casella e PIN); `number` vuoto.
    VoicemailMain,
    /// Sala di conferenza di numero `number`.
    Conference,
    /// Attuatore di numero `number`.
    Actuator,
    /// Instradamento dinamico di nome `number`.
    DynamicRoute,
}

impl DestinationKind {
    /// Valore memorizzato su MongoDB, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            DestinationKind::Extension => "extension",
            DestinationKind::Queue => "queue",
            DestinationKind::Ivr => "ivr",
            DestinationKind::RingGroup => "ring_group",
            DestinationKind::Sound => "sound",
            DestinationKind::Hangup => "hangup",
            DestinationKind::External => "external",
            DestinationKind::Voicemail => "voicemail",
            DestinationKind::VoicemailMain => "voicemail_main",
            DestinationKind::Conference => "conference",
            DestinationKind::Actuator => "actuator",
            DestinationKind::DynamicRoute => "dynamic_route",
        }
    }
}

/// Saluto della destinazione `voicemail`: i comandi `u`, `b` e `s` di
/// `VoiceMail()`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Greeting {
    /// «Non disponibile» (`u`).
    #[default]
    Unavailable,
    /// «Occupato» (`b`).
    Busy,
    /// Nessun saluto, solo il bip (`s`).
    None,
}

impl Greeting {
    /// Il comando di `VoiceMail(casella@context,comando)`.
    pub fn flag(self) -> &'static str {
        match self {
            Greeting::Unavailable => "u",
            Greeting::Busy => "b",
            Greeting::None => "s",
        }
    }
}

/// Priorità di chi entra in coda da una destinazione `queue`: più alta passa
/// avanti.
pub const QUEUE_PRIORITY_RANGE: RangeInclusive<u8> = 0..=10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Destination {
    pub kind: DestinationKind,
    pub number: String,
    /// Solo per `queue` ([`QUEUE_PRIORITY_RANGE`]). Assente nei documenti
    /// del pezzo 2 e non scritto quando manca: il documento resta uguale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Solo per `voicemail`: quale saluto. Assente nei documenti precedenti
    /// e non scritto quando manca (vale «non disponibile»).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greeting: Option<Greeting>,
}

impl Destination {
    /// Destinazione senza priorità né saluto.
    pub fn new(kind: DestinationKind, number: &str) -> Self {
        Self {
            kind,
            number: number.to_string(),
            priority: None,
            greeting: None,
        }
    }

    /// Il saluto di una destinazione `voicemail`: «non disponibile» se non è
    /// scelto.
    pub fn voicemail_greeting(&self) -> Greeting {
        self.greeting.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// I documenti di ogni tipo, con e senza `priority` e `greeting`, si
    /// scrivono byte per byte come prima dello spostamento (i valori attesi
    /// sono quelli scritti dal tipo di `yggdrasil-telephony`).
    #[test]
    fn destination_json_unchanged() {
        let plain = [
            (DestinationKind::Extension, "extension", "101"),
            (DestinationKind::Queue, "queue", "sales"),
            (DestinationKind::Ivr, "ivr", "menu"),
            (DestinationKind::RingGroup, "ring_group", "vendite"),
            (DestinationKind::Sound, "sound", "benvenuto"),
            (DestinationKind::Hangup, "hangup", ""),
            (DestinationKind::External, "external", "+39061234567"),
            (DestinationKind::Voicemail, "voicemail", "101"),
            (DestinationKind::VoicemailMain, "voicemail_main", ""),
            (DestinationKind::Conference, "conference", "800"),
            (DestinationKind::Actuator, "actuator", "600"),
            (
                DestinationKind::DynamicRoute,
                "dynamic_route",
                "cattivi_pagatori",
            ),
        ];
        for (kind, name, number) in plain {
            let destination = Destination::new(kind, number);
            let text = format!(r#"{{"kind":"{name}","number":"{number}"}}"#);
            assert_eq!(serde_json::to_string(&destination).unwrap(), text, "{name}");
            assert_eq!(
                serde_json::from_str::<Destination>(&text).unwrap(),
                destination,
                "{name}"
            );
            assert_eq!(kind.as_storage_str(), name);
        }
        let mut queue = Destination::new(DestinationKind::Queue, "sales");
        queue.priority = Some(3);
        assert_eq!(
            serde_json::to_string(&queue).unwrap(),
            r#"{"kind":"queue","number":"sales","priority":3}"#
        );
        for (greeting, name) in [
            (Greeting::Unavailable, "unavailable"),
            (Greeting::Busy, "busy"),
            (Greeting::None, "none"),
        ] {
            let mut voicemail = Destination::new(DestinationKind::Voicemail, "101");
            voicemail.greeting = Some(greeting);
            let text = format!(r#"{{"kind":"voicemail","number":"101","greeting":"{name}"}}"#);
            assert_eq!(serde_json::to_string(&voicemail).unwrap(), text);
            assert_eq!(
                serde_json::from_str::<Destination>(&text).unwrap(),
                voicemail
            );
        }
        let mut both = Destination::new(DestinationKind::Queue, "sales");
        both.priority = Some(10);
        both.greeting = Some(Greeting::Busy);
        assert_eq!(
            serde_json::to_string(&both).unwrap(),
            r#"{"kind":"queue","number":"sales","priority":10,"greeting":"busy"}"#
        );
    }

    #[test]
    fn pure_methods() {
        assert_eq!(*QUEUE_PRIORITY_RANGE.start(), 0);
        assert_eq!(*QUEUE_PRIORITY_RANGE.end(), 10);
        let mut destination = Destination::new(DestinationKind::Voicemail, "101");
        assert_eq!(destination.voicemail_greeting(), Greeting::Unavailable);
        destination.greeting = Some(Greeting::None);
        assert_eq!(destination.voicemail_greeting(), Greeting::None);
        assert_eq!(Greeting::Unavailable.flag(), "u");
        assert_eq!(Greeting::Busy.flag(), "b");
        assert_eq!(Greeting::None.flag(), "s");
    }
}
