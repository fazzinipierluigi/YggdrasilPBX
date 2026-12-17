//! Testi e validazioni condivisi di audio, IVR, ring group e follow-me.

use yggdrasil_ui::call_apps::{
    DestinationContext, destination_kinds, duration_label, in_use_label, ivr_digit_overlaps,
    phone_record_instructions, sound_file_error,
};
use yggdrasil_ui::server::DestinationType;

#[test]
fn every_context_offers_only_the_kinds_that_make_sense_there() {
    assert_eq!(
        destination_kinds(DestinationContext::Route),
        DestinationType::ALL.to_vec()
    );
    assert_eq!(
        destination_kinds(DestinationContext::Ivr),
        DestinationType::ALL.to_vec()
    );
    assert!(
        !destination_kinds(DestinationContext::QueueExit).contains(&DestinationType::External),
        "Ruling 6"
    );
    assert_eq!(destination_kinds(DestinationContext::QueueExit).len(), 10);
    // Casella vocale, accesso alle caselle e conferenza ovunque si sceglie
    // una destinazione del pezzo 3, compresa l'uscita del filtro segretaria.
    for context in [
        DestinationContext::Route,
        DestinationContext::Ivr,
        DestinationContext::RingGroup,
        DestinationContext::QueueExit,
        DestinationContext::Parking,
        DestinationContext::SecretaryFilter,
    ] {
        for kind in [
            DestinationType::Voicemail,
            DestinationType::VoicemailMain,
            DestinationType::Conference,
        ] {
            assert!(
                destination_kinds(context).contains(&kind),
                "{context:?} {kind:?}"
            );
        }
    }
    assert_eq!(
        destination_kinds(DestinationContext::FollowMeStep),
        vec![
            DestinationType::Extension,
            DestinationType::External,
            DestinationType::RingGroup,
            DestinationType::Queue,
        ]
    );
}

#[test]
fn in_use_names_are_readable() {
    assert_eq!(in_use_label("ivr menu"), "IVR menu");
    assert_eq!(in_use_label("ring_group vendite"), "Ring group vendite");
    assert_eq!(in_use_label("queue 600"), "Coda 600");
    assert_eq!(in_use_label("extension 100"), "Interno 100");
    assert_eq!(in_use_label("sound benvenuto"), "Audio benvenuto");
    assert_eq!(in_use_label("inbound_route sede"), "Rotta in entrata sede");
    assert_eq!(in_use_label("conference 850"), "Conferenza 850");
    assert_eq!(in_use_label("voicemail 101"), "Casella vocale 101");
    assert_eq!(in_use_label("centralino"), "centralino");
}

#[test]
fn an_option_that_starts_an_extension_is_flagged_only_with_direct_dial() {
    let keys = vec!["1".to_string(), "9".to_string()];
    let extensions = vec!["101".to_string(), "200".to_string()];
    assert_eq!(
        ivr_digit_overlaps(&keys, &extensions, true),
        vec!["l'opzione 1 è l'inizio dell'interno 101".to_string()]
    );
    assert!(ivr_digit_overlaps(&keys, &extensions, false).is_empty());
}

#[test]
fn durations_read_as_minutes_and_seconds() {
    assert_eq!(duration_label(0), "0:00");
    assert_eq!(duration_label(65_400), "1:05");
    assert_eq!(duration_label(600_000), "10:00");
}

#[test]
fn a_file_is_refused_before_sending_when_type_or_size_are_wrong() {
    assert_eq!(sound_file_error("saluto.mp3", 1024), None);
    assert_eq!(sound_file_error("SALUTO.WAV", 1024), None);
    assert!(sound_file_error("saluto.ogg", 1024).is_some());
    assert!(sound_file_error("saluto.mp3", 20 * 1024 * 1024 + 1).is_some());
}

#[test]
fn phone_instructions_name_the_code() {
    let text = phone_record_instructions("12");
    assert!(text.contains("*7712"), "{text}");
    assert!(text.contains('#'), "{text}");
}
