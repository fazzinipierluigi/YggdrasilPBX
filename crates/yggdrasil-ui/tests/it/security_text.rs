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
fn check_texts_have_nineteen_numbered_entries() {
    let ids: Vec<u8> = CHECK_TEXTS.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(ids, (1..=19).collect::<Vec<u8>>());
    assert_eq!(CHECK_TEXTS[18].1, "Isolamento degli script");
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

// --- SIP cifrato (Fase 3, pezzo 4) ----------------------------------------

use yggdrasil_ui::security::{
    ENCRYPTION_CHOICES, ENCRYPTION_LABEL, EXPIRY_WARN_DAYS, RELOAD_NOW, SIP_TLS_MESSAGES,
    SIP_TLS_TITLE, encryption_label, expiry_label, phone_no_secure_sip_mac, secure_sip_message,
};
use yggdrasil_ui::server::{MANAGE_MESSAGES, is_manage_message};

#[test]
fn sip_tls_texts_keep_the_values_of_the_spec() {
    assert_eq!(SIP_TLS_TITLE, "SIP cifrato");
    assert_eq!(ENCRYPTION_LABEL, "Cifratura");
    assert_eq!(RELOAD_NOW, "Ricarica ora");
    let values: Vec<&str> = ENCRYPTION_CHOICES.iter().map(|(v, _, _)| *v).collect();
    assert_eq!(values, ["nessuna", "preferita", "obbligatoria"]);
    assert!(
        ENCRYPTION_CHOICES
            .iter()
            .all(|(_, l, e)| !l.is_empty() && !e.is_empty())
    );
    assert_eq!(encryption_label("preferita"), "Preferita");
    assert_eq!(encryption_label("altro"), "altro");
    assert_eq!(EXPIRY_WARN_DAYS, 21);
}

#[test]
fn expiry_is_in_words() {
    assert_eq!(expiry_label(12), "scade fra 12 giorni");
    assert_eq!(expiry_label(1), "scade domani");
    assert_eq!(expiry_label(0), "scade oggi");
    assert_eq!(expiry_label(-1), "scaduto ieri");
    assert_eq!(expiry_label(-9), "scaduto da 9 giorni");
}

#[test]
fn every_sip_tls_message_reaches_the_browser() {
    for message in SIP_TLS_MESSAGES {
        assert!(MANAGE_MESSAGES.contains(&message), "{message}");
        if !message.contains("{}") {
            assert!(is_manage_message(message), "{message}");
        }
    }
    assert!(is_manage_message(
        "Il telefono 00:11:22:33:44:55 non supporta il SIP cifrato"
    ));
}

#[test]
fn domain_refusals_map_to_shared_texts() {
    assert_eq!(
        secure_sip_message("Il SIP cifrato non è attivo sulla piattaforma"),
        Some("Il SIP cifrato non è attivo sulla piattaforma")
    );
    assert_eq!(secure_sip_message("segreto"), None);
    assert_eq!(
        phone_no_secure_sip_mac("Il telefono 00:11:22:33:44:55 non supporta il SIP cifrato"),
        Some("00:11:22:33:44:55")
    );
    assert_eq!(phone_no_secure_sip_mac("altro"), None);
}

// --- Rubrica (Fase 3, pezzo 6) ---------------------------------------------

use yggdrasil_ui::contacts::{
    self as contacts, CallerNameMode, ImportMode, MESSAGES as CONTACT_MESSAGES, NumberType,
    caller_name_label, known_row_message, number_type_label,
};

#[test]
fn every_contacts_message_reaches_the_browser() {
    for message in CONTACT_MESSAGES {
        assert!(MANAGE_MESSAGES.contains(message), "{message}");
        if !message.contains("{}") {
            assert!(is_manage_message(message), "{message}");
        }
    }
    // Ogni testo del dominio, con i suoi parametri.
    for message in [
        "Il campo nome supera i 100 caratteri",
        "Il campo azienda supera i 150 caratteri",
        "Il campo email supera i 254 caratteri",
        "Il campo note supera i 2000 caratteri",
        "Il campo cognome contiene caratteri non ammessi",
        "La colonna Cellulare è ripetuta nell'intestazione",
        "Colonna sconosciuta ignorata: Indirizzo",
    ] {
        assert!(is_manage_message(message), "{message}");
    }
    // Un testo libero (il nome di una colonna con spazi) non passa.
    assert!(!is_manage_message(
        "Colonna sconosciuta ignorata: due parole"
    ));
}

#[test]
fn row_messages_outside_the_list_become_a_fixed_text() {
    let known = |message: &str| is_manage_message(message);
    assert_eq!(
        known_row_message(contacts::ID_REPEATED, known).as_deref(),
        Some(contacts::ID_REPEATED)
    );
    assert_eq!(
        known_row_message("Colonna sconosciuta ignorata: due parole", known).as_deref(),
        Some(contacts::UNKNOWN_COLUMN_ANY)
    );
    assert_eq!(known_row_message("segreto: 3331234567", known), None);
}

#[test]
fn contacts_texts_keep_the_values_of_the_spec() {
    assert_eq!(contacts::PAGE_TITLE, "Rubrica");
    assert_eq!(contacts::TAB_CONTACTS, "Contatti");
    assert_eq!(contacts::TAB_IMPORT_EXPORT, "Importa ed esporta");
    assert_eq!(contacts::TAB_SETTINGS, "Impostazioni");
    assert_eq!(contacts::NEW_CONTACT, "Nuovo contatto");
    assert_eq!(contacts::IMPORT_MODE_ADD, "Aggiungi");
    assert_eq!(contacts::IMPORT_MODE_REPLACE, "Sostituisci la rubrica");
    assert_eq!(number_type_label(NumberType::Cellulare), "Cellulare");
    for kind in NumberType::ALL {
        assert_eq!(NumberType::from_value(kind.value()), Some(kind));
        let serde = serde_json::to_string(&kind).unwrap();
        assert_eq!(serde, format!("\"{}\"", kind.value()));
    }
    for mode in CallerNameMode::ALL {
        assert_eq!(CallerNameMode::from_value(mode.value()), Some(mode));
        let serde = serde_json::to_string(&mode).unwrap();
        assert_eq!(serde, format!("\"{}\"", mode.value()));
        let (label, explanation) = caller_name_label(mode);
        assert!(!label.is_empty() && !explanation.is_empty());
    }
    assert_eq!(
        ImportMode::from_value("sostituisci"),
        Some(ImportMode::Sostituisci)
    );
    assert_eq!(ImportMode::from_value("altro"), None);
    assert_eq!(contacts::report_text(3, 2, 0), "3 nuovi, 2 aggiornati");
    assert_eq!(
        contacts::report_text(3, 2, 5),
        "3 nuovi, 2 aggiornati, 5 tolti"
    );
}

/// I testi del TFTP (Fase 3, pezzo 5) arrivano al browser dall'elenco chiuso
/// e le porte rifiutate hanno i messaggi dei 422.
#[test]
fn tftp_messages_reach_the_browser() {
    use yggdrasil_ui::phones::{
        INVALID_TFTP_PORT, MESSAGES, TFTP_MESSAGES, TFTP_PORT_IS_SIP, parse_tftp_port,
    };
    use yggdrasil_ui::server::{MANAGE_MESSAGES, ManageError};
    for message in TFTP_MESSAGES {
        assert!(MANAGE_MESSAGES.contains(&message), "{message}");
        assert!(MESSAGES.contains(&message), "{message}");
        let error = ManageError::at("port", message);
        assert_eq!(error.sanitized(), error);
    }
    assert_eq!(parse_tftp_port("6969"), Ok(6969));
    assert_eq!(parse_tftp_port(" 1024 "), Ok(1024));
    assert_eq!(parse_tftp_port("1023"), Err(INVALID_TFTP_PORT));
    assert_eq!(parse_tftp_port("65536"), Err(INVALID_TFTP_PORT));
    assert_eq!(parse_tftp_port(""), Err(INVALID_TFTP_PORT));
    assert_eq!(parse_tftp_port("5060"), Err(TFTP_PORT_IS_SIP));
    assert_eq!(parse_tftp_port("5061"), Err(TFTP_PORT_IS_SIP));
}

// --- Contatti personali e legame utente-interno (Fase 3, pezzo 7) ----------

use yggdrasil_ui::extensions::{self as extension_texts, MESSAGES as LINK_MESSAGES};
use yggdrasil_ui::personal_contacts::{self as personal, MESSAGES as PERSONAL_MESSAGES};

#[test]
fn every_personal_and_link_message_reaches_the_browser() {
    for message in PERSONAL_MESSAGES.iter().chain(LINK_MESSAGES) {
        assert!(MANAGE_MESSAGES.contains(message), "{message}");
        if !message.contains("{}") {
            assert!(is_manage_message(message), "{message}");
        }
    }
    // I testi del dominio, con il numero dell'altro interno.
    assert!(is_manage_message("Utente già legato all'interno 101"));
    assert!(!is_manage_message(
        "Utente già legato all'interno due parole"
    ));
    assert!(is_manage_message(
        "Contatti personali pieni: al massimo 2000 contatti"
    ));
    assert!(is_manage_message("Il file supera 1 MiB"));
    assert!(is_manage_message(
        "Il file supera le 2000 righe di contatti"
    ));
    assert!(is_manage_message(
        "Una postazione condivisa non si lega a un utente"
    ));
    assert!(is_manage_message("Utente inesistente"));
    assert!(is_manage_message("Interno già legato a un altro utente"));
}

#[test]
fn link_messages_outside_the_list_are_not_known() {
    assert_eq!(
        extension_texts::known_link_message("Utente già legato all'interno 101").as_deref(),
        Some("Utente già legato all'interno 101")
    );
    assert_eq!(
        extension_texts::known_link_message(extension_texts::LINK_HOT_DESK).as_deref(),
        Some(extension_texts::LINK_HOT_DESK)
    );
    assert_eq!(
        extension_texts::known_link_message("Utente già legato all'interno a b"),
        None
    );
    assert_eq!(
        extension_texts::known_link_message("Interno già legato a un altro utente").as_deref(),
        Some(extension_texts::LINK_EXTENSION_TAKEN)
    );
    assert_eq!(extension_texts::known_link_message("segreto"), None);
}

#[test]
fn personal_texts_keep_the_values_of_the_spec() {
    assert_eq!(personal::PAGE_TITLE, "I miei contatti");
    assert_eq!(personal::NAV_GROUP, "Personale");
    assert_eq!(personal::YOUR_EXTENSION, "Il tuo interno");
    assert_eq!(
        personal::NO_EXTENSION,
        "Nessun interno collegato: chiedi all'amministratore"
    );
    assert_eq!(
        personal::CALLER_NAME_SWITCH,
        "Usa i miei contatti per il nome del chiamante"
    );
    assert_eq!(
        personal::PRIVACY_NOTE,
        "Questi contatti li vedi solo tu. Il nome di un contatto può comparire sui telefoni che ricevono la chiamata dal tuo interno."
    );
    assert_eq!(personal::DELETE_ALL, "Cancella tutti i miei contatti");
    assert_eq!(personal::MAX_PERSONAL_CONTACTS, 2000);
    assert_eq!(personal::MAX_PERSONAL_IMPORT_BYTES, 1024 * 1024);
    assert_eq!(personal::import_file_error(1024 * 1024), None);
    assert_eq!(
        personal::import_file_error(1024 * 1024 + 1),
        Some(personal::UPLOAD_TOO_LARGE)
    );
    assert_eq!(
        personal::delete_all_confirm(1),
        "Cancellare il tuo unico contatto?"
    );
    assert_eq!(
        personal::delete_all_confirm(12),
        "Cancellare tutti i tuoi 12 contatti?"
    );
    assert_eq!(extension_texts::LINKED_USER, "Utente collegato");
    assert_eq!(extension_texts::LINKED_USER_NONE, "Nessuno");
    assert_eq!(
        extension_texts::linked_elsewhere("101"),
        "già all'interno 101"
    );
}

/// Directory per i telefoni (Fase 3, pezzo 8): ogni errore che il server
/// manda al browser è nell'elenco chiuso, con il campo, e i testi del
/// dominio sono gli stessi.
#[test]
fn directory_messages_are_in_the_closed_list() {
    use yggdrasil_ui::phones::{
        DIRECTORY_NO_LISTS, INVALID_DIRECTORY_MAX_ENTRIES, INVALID_DIRECTORY_REFRESH,
        INVALID_OUTSIDE_PREFIX, directory_invalid_message,
    };
    use yggdrasil_ui::server::{MANAGE_FIELDS, is_manage_message};

    for (field, message) in [
        ("enabled", DIRECTORY_NO_LISTS),
        ("max_entries", INVALID_DIRECTORY_MAX_ENTRIES),
        ("refresh_min", INVALID_DIRECTORY_REFRESH),
        ("outside_prefix", INVALID_OUTSIDE_PREFIX),
    ] {
        assert_eq!(directory_invalid_message(field), message);
        assert!(is_manage_message(message), "{message}");
        assert!(MANAGE_FIELDS.contains(&field), "{field}");
    }
    assert_eq!(DIRECTORY_NO_LISTS, "Scegli almeno un elenco");
    assert_eq!(INVALID_DIRECTORY_MAX_ENTRIES, "Le voci vanno da 50 a 5000");
    assert_eq!(
        INVALID_DIRECTORY_REFRESH,
        "L'intervallo va da 15 a 1440 minuti"
    );
    assert_eq!(
        INVALID_OUTSIDE_PREFIX,
        "Il prefisso per l'esterno ha al massimo 4 cifre"
    );
    assert_eq!(
        yggdrasil_ui::personal_contacts::PHONE_DIRECTORY_SWITCH,
        "Mostra i miei contatti sul telefono"
    );
}
