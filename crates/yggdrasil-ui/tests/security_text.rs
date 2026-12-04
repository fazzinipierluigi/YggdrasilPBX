//! Testi e validazioni condivisi della sicurezza (Fase 2, pezzo 7, Task 8).

use yggdrasil_ui::security::{
    ACCESS, BAN_TRUSTED_REFUSED, CHECK_LEVELS, CHECK_TEXTS, CONFIRM_TRUSTED_ONLY, INVALID_NETWORK,
    NETWORK_FORBIDDEN, OUTCOMES, RULES, SERVICES, ZONES, duration_label, label_of, lockout_message,
    parse_ban_duration, parse_ip, parse_network, parse_networks_lines,
};

#[test]
fn texts_keep_the_values_of_the_server() {
    assert_eq!(NETWORK_FORBIDDEN, "Accesso non consentito da questa rete");
    assert_eq!(
        BAN_TRUSTED_REFUSED,
        "Questo IP è fidato: non si può bloccare"
    );
    assert_eq!(
        lockout_message("203.0.113.9"),
        "questa modifica bloccherebbe il tuo accesso da 203.0.113.9; aggiungi prima la tua rete alle fidate"
    );
    assert!(CONFIRM_TRUSTED_ONLY.contains("solo fidate"));
}

#[test]
fn check_texts_have_fourteen_numbered_entries() {
    let ids: Vec<u8> = CHECK_TEXTS.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(ids, (1..=14).collect::<Vec<u8>>());
    assert!(
        CHECK_TEXTS
            .iter()
            .all(|(_, t, r)| !t.is_empty() && !r.is_empty())
    );
}

#[test]
fn labels_cover_every_wire_value() {
    assert_eq!(label_of(&ZONES, "fidata"), "Fidata");
    assert_eq!(
        label_of(&SERVICES, "web_piattaforma"),
        "Pannello e REST della piattaforma"
    );
    assert_eq!(label_of(&ACCESS, "solo_fidate"), "Solo reti fidate");
    assert_eq!(label_of(&RULES, "manuale"), "Blocco manuale");
    assert_eq!(label_of(&OUTCOMES, "blocco"), "Blocco");
    assert_eq!(label_of(&CHECK_LEVELS, "errore"), "Errore");
    assert_eq!(label_of(&ZONES, "altro"), "altro");
}

#[test]
fn parse_network_normalizes() {
    assert_eq!(
        parse_network("192.168.1.77/24").as_deref(),
        Ok("192.168.1.0/24")
    );
    assert_eq!(parse_network(" 10.0.0.1 ").as_deref(), Ok("10.0.0.1/32"));
    assert_eq!(
        parse_network("2001:db8::1").as_deref(),
        Ok("2001:db8::1/128")
    );
    assert_eq!(
        parse_network("::ffff:10.1.2.3/120").as_deref(),
        Ok("10.1.2.0/24")
    );
    assert_eq!(parse_network("0.0.0.0/0").as_deref(), Ok("0.0.0.0/0"));
    for bad in [
        "",
        "abc",
        "1.2.3.4/33",
        "1.2.3.4/",
        "1.2.3.4/-1",
        "1.2.3.4/+8",
        "::1/129",
        "1.2.3/24",
    ] {
        assert_eq!(parse_network(bad), Err(INVALID_NETWORK), "{bad}");
    }
}

#[test]
fn parse_networks_lines_dedups_and_limits() {
    assert_eq!(
        parse_networks_lines("10.0.0.0/8\n\n192.168.1.5, 10.1.1.1/8").unwrap(),
        vec!["10.0.0.0/8", "192.168.1.5/32"]
    );
    assert_eq!(parse_networks_lines("  \n").unwrap(), Vec::<String>::new());
    assert_eq!(
        parse_networks_lines("10.0.0.0/8\nnope"),
        Err(INVALID_NETWORK)
    );
    let twenty: String = (1..=20).map(|n| format!("10.0.{n}.0/24\n")).collect();
    assert_eq!(parse_networks_lines(&twenty).unwrap().len(), 20);
    let twenty_one = format!("{twenty}10.0.99.0/24");
    assert!(parse_networks_lines(&twenty_one).is_err());
}

#[test]
fn parse_ip_and_ban_duration() {
    assert_eq!(parse_ip(" 203.0.113.9 ").as_deref(), Ok("203.0.113.9"));
    assert_eq!(parse_ip("::ffff:1.2.3.4").as_deref(), Ok("1.2.3.4"));
    assert!(parse_ip("1.2.3.0/24").is_err());
    assert_eq!(parse_ban_duration("60"), Ok(60));
    assert_eq!(parse_ban_duration("2592000"), Ok(2_592_000));
    assert!(parse_ban_duration("59").is_err());
    assert!(parse_ban_duration("2592001").is_err());
    assert!(parse_ban_duration("x").is_err());
}

#[test]
fn duration_label_uses_the_largest_exact_unit() {
    assert_eq!(duration_label(45), "45 s");
    assert_eq!(duration_label(60), "1 min");
    assert_eq!(duration_label(5400), "90 min");
    assert_eq!(duration_label(3600), "1 h");
    assert_eq!(duration_label(7200), "2 h");
    assert_eq!(duration_label(86_400), "1 giorno");
    assert_eq!(duration_label(172_800), "2 giorni");
    assert_eq!(duration_label(90_000), "25 h");
    assert_eq!(duration_label(0), "0 s");
}
