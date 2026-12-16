//! Pagina «Sicurezza» della piattaforma (Fase 2, pezzo 7, Task 8): le quattro
//! schede e il campo «Reti ammesse» dell'interno, renderizzati con dati già
//! pronti, senza MongoDB.

use leptos::prelude::*;
use yggdrasil_ui::pages::extensions::ExtensionEditor;
use yggdrasil_ui::pages::manage::polled;
use yggdrasil_ui::pages::security::{SecurityTabs, security_notice, tab_of};
use yggdrasil_ui::security::{CHECK_TEXTS, CONFIRM_TRUSTED_ONLY, lockout_message};
use yggdrasil_ui::server::{
    AccessLevel, AccessView, BanRow, BansView, CallsAvailability, CheckRow, DetectionSettings,
    EventView, ExtensionChoices, ExtensionDetail, ExtensionDevices, ExtensionUsage, ImplicitRow,
    ManageError, NetworkRow, NetworksView, Permissions, RegistrationState, RuleSettings,
};

fn ssr(render: impl FnOnce() -> String + Send + 'static) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(render)
}

fn networks(sip: &str) -> NetworksView {
    NetworksView {
        entries: vec![
            NetworkRow {
                network: "192.168.1.0/24".into(),
                zone: "fidata".into(),
                note: "Ufficio".into(),
            },
            NetworkRow {
                network: "198.51.100.0/24".into(),
                zone: "bloccata".into(),
                note: String::new(),
            },
        ],
        implicit: vec![
            ImplicitRow {
                network: "127.0.0.0/8".into(),
                reason: "Loopback: sempre fidato".into(),
            },
            ImplicitRow {
                network: "203.0.113.50/32".into(),
                reason: "Host del trunk «provider» (acme)".into(),
            },
        ],
        access: AccessView {
            sip: sip.into(),
            web_tenant: "tutti".into(),
            web_piattaforma: "tutti".into(),
            provisioning: "tutti".into(),
        },
    }
}

fn rule(enabled: bool, threshold: u32) -> RuleSettings {
    RuleSettings {
        enabled,
        threshold,
        window_min: 10,
    }
}

fn bans() -> BansView {
    let ban = |id: &str, ip: &str, rule: &str, by: Option<&str>| BanRow {
        id: id.into(),
        ip: ip.into(),
        rule: rule.into(),
        scope: "sip".into(),
        start_unix: 1_700_000_000,
        end_unix: 1_700_003_600,
        recidive: 1,
        by: by.map(str::to_string),
    };
    BansView {
        active: vec![ban("a1", "203.0.113.9", "sip_scan", None)],
        history: vec![
            ban("a1", "203.0.113.9", "sip_scan", None),
            ban("b2", "203.0.113.77", "manuale", Some("root")),
        ],
        settings: DetectionSettings {
            sip_password: rule(true, 10),
            sip_scan: rule(true, 5),
            web_login: rule(false, 8),
            prov_scan: rule(true, 10),
            ban_base_s: 900,
            ban_max_s: 86_400,
            recidive_s: 86_400,
        },
    }
}

fn events() -> Vec<EventView> {
    let event = |ip: &str, outcome: &str, rule: Option<&str>| EventView {
        at_unix: 1_700_000_000,
        source: "sip".into(),
        rule: rule.map(str::to_string),
        ip: ip.into(),
        outcome: outcome.into(),
        detail: None,
    };
    vec![
        event("203.0.113.9", "contato", Some("sip_password")),
        event("203.0.113.9", "blocco", Some("sip_password")),
        event("192.168.1.5", "ignorato_fidato", Some("sip_scan")),
        event("192.168.1.6", "ricordato", None),
    ]
}

fn checks() -> Vec<CheckRow> {
    let (id, title, remedy) = CHECK_TEXTS[0];
    vec![
        CheckRow {
            id,
            level: "errore".into(),
            title: title.into(),
            remedy: remedy.into(),
        },
        CheckRow {
            id: 2,
            level: "avviso".into(),
            title: "ARI raggiungibile solo dal loopback".into(),
            remedy: "Imposta bindaddr".into(),
        },
        CheckRow {
            id: 3,
            level: "ok".into(),
            title: "AMI spento".into(),
            remedy: String::new(),
        },
    ]
}

fn tabs(sip: &'static str) -> String {
    ssr(move || {
        view! {
            <SecurityTabs
                tab="reti"
                networks=Ok(networks(sip))
                bans=Ok(bans())
                events=Ok(events())
                check=Ok(checks())
            />
        }
        .to_html()
    })
}

/// Il primo elemento con `data-name="{name}"`, fino alla fine dell'HTML.
fn from_marker<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("data-name=\"{name}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("{marker}: {html}"));
    &html[html[..at].rfind('<').unwrap_or(0)..]
}

#[test]
fn page_has_the_four_tabs_and_defaults_to_networks() {
    let html = tabs("tutti");
    for label in ["Reti", "Blocchi", "Eventi", "Controllo"] {
        assert!(
            html.contains(&format!(">{label}</button>")),
            "{label}: {html}"
        );
    }
    assert_eq!(tab_of(None), "reti");
    assert_eq!(tab_of(Some("blocchi".into())), "blocchi");
    assert_eq!(tab_of(Some("<script>".into())), "reti");
}

#[test]
fn networks_tab_shows_implicit_zones_read_only() {
    let html = tabs("tutti");
    let implicit = from_marker(&html, "ImplicitZones");
    let section_end = implicit.find("</section>").expect("fine sezione");
    let section = &implicit[..section_end];
    for expected in ["127.0.0.0/8", "203.0.113.50/32", "Loopback: sempre fidato"] {
        assert!(section.contains(expected), "{expected}: {section}");
    }
    // Nessuna azione sulle zone implicite.
    assert!(!section.contains("Togli"), "{section}");
    assert!(!section.contains("<form"), "{section}");
    // Le voci modificabili sì.
    assert!(html.contains("192.168.1.0/24"), "{html}");
    assert!(html.contains("Togli"), "{html}");
    assert!(html.contains("name=\"network\""), "{html}");
}

#[test]
fn trusted_only_asks_confirmation() {
    let open = tabs("tutti");
    assert!(open.contains(CONFIRM_TRUSTED_ONLY), "{open}");
    assert!(open.contains("Limita alle reti fidate"), "{open}");
    assert!(open.contains("value=\"solo_fidate\""), "{open}");
    assert!(open.contains("data-name=\"AlertDialogContent\""), "{open}");
    // Chi è già «solo fidate» riapre con un clic, senza avviso.
    let limited = tabs("solo_fidate");
    assert!(limited.contains("Apri a tutti"), "{limited}");
}

#[test]
fn bans_tab_unbans_with_one_click() {
    let html = tabs("tutti");
    let active = from_marker(&html, "BansTab");
    assert!(active.contains("203.0.113.9"), "{active}");
    assert!(active.contains("Sblocca"), "{active}");
    // L'azione porta l'id del blocco in un campo nascosto.
    assert!(active.contains("name=\"id\""), "{active}");
    assert!(active.contains("value=\"a1\""), "{active}");
    // Storico e impostazioni nella stessa scheda.
    assert!(active.contains("Storico dei 30 giorni"), "{active}");
    assert!(
        active.contains("name=\"sip_password_threshold\""),
        "{active}"
    );
    assert!(active.contains("name=\"ban_base_min\""), "{active}");
}

#[test]
fn manual_ban_form_has_ip_duration_and_scope() {
    let html = tabs("tutti");
    for expected in [
        "name=\"ip\"",
        "name=\"duration_s\"",
        "<option value=\"3600\"",
        "1 h",
        "<option value=\"2592000\"",
        "30 giorni",
        "name=\"scope\"",
        "Blocca",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn events_tab_shows_outcomes_without_accounts() {
    let html = tabs("tutti");
    let events = from_marker(&html, "EventsTab");
    for expected in [
        "Contato",
        "Blocco",
        "Ignorato: rete fidata",
        "Ricordato",
        "203.0.113.9",
        "Password SIP sbagliate",
    ] {
        assert!(events.contains(expected), "{expected}: {events}");
    }
    assert!(!events.contains("AccountID"), "{events}");
    assert!(!events.contains("<unknown>"), "{events}");
    assert!(events.contains("non riportano mai gli account"), "{events}");
}

#[test]
fn check_tab_lists_levels_and_recheck_button() {
    let html = tabs("tutti");
    let check = from_marker(&html, "CheckTab");
    for expected in [
        "Errore",
        "Avviso",
        "Ok",
        CHECK_TEXTS[0].1,
        "Ricontrolla",
        "href=\"/platform/admin/security?scheda=controllo\"",
        "1 errore, 1 avviso.",
    ] {
        assert!(check.contains(expected), "{expected}: {check}");
    }
    // Il rimedio c'è per gli esiti da correggere, non per quelli ok.
    assert!(check.contains("Imposta bindaddr"), "{check}");
}

#[test]
fn read_errors_show_in_their_tab() {
    let html = ssr(|| {
        view! {
            <SecurityTabs
                tab="reti"
                networks=Err(ManageError::general("Accesso negato"))
                bans=Ok(bans())
                events=Ok(events())
                check=Err(ManageError::general("Servizio non disponibile, riprovare"))
            />
        }
        .to_html()
    });
    assert!(html.contains("Accesso negato"), "{html}");
    assert!(
        html.contains("Servizio non disponibile, riprovare"),
        "{html}"
    );
}

#[test]
fn notices_are_fixed_texts() {
    assert_eq!(
        security_notice(Some("blocco_tolto".into())),
        Some("Blocco tolto: l'IP può di nuovo accedere.")
    );
    assert_eq!(security_notice(Some("<b>x</b>".into())), None);
    assert_eq!(security_notice(None), None);
}

#[test]
fn lockout_error_survives_the_closed_message_list() {
    let error = ManageError::with_params(
        None,
        yggdrasil_ui::security::LOCKOUT_TEMPLATE,
        &["203.0.113.9"],
    );
    assert_eq!(error.sanitized().message, lockout_message("203.0.113.9"));
    let v6 = ManageError::with_params(
        None,
        yggdrasil_ui::security::LOCKOUT_TEMPLATE,
        &["2001:db8::1"],
    );
    assert_eq!(v6.sanitized().message, lockout_message("2001:db8::1"));
    // Un testo libero con lo stesso inizio non passa.
    let forged = ManageError::general(&lockout_message("1.2.3.4 e un altro testo"));
    assert_ne!(forged.sanitized().message, forged.message);
}

fn detail(networks: Vec<String>) -> ExtensionDetail {
    ExtensionDetail {
        user: None,
        encryption: "nessuna".into(),
        number: "100".into(),
        display_name: "Reception".into(),
        sip_username: "acme-100".into(),
        outbound_caller_id: None,
        registration: RegistrationState::Registered,
        active_calls: None,
        calls: CallsAvailability::Hidden,
        sip_server: Some("pbx.example.it".into()),
        sip_port: 5060,
        devices: ExtensionDevices {
            allowed_networks: networks,
            ..ExtensionDevices::default()
        },
        webrtc: false,
    }
}

fn editor(level: AccessLevel, networks: Vec<String>) -> String {
    ssr(move || {
        provide_context(Permissions::all(level));
        let can_write = level >= AccessLevel::Scrittura;
        let status = polled(|| async {
            Ok::<Option<yggdrasil_ui::server::ExtensionStatus>, ManageError>(None)
        });
        view! {
            <ExtensionEditor
                detail=detail(networks)
                blockers=can_write.then(|| Ok(ExtensionUsage::default()))
                tenant="acme".to_string()
                can_write=can_write
                status=status
                form_options=can_write.then(|| Ok(ExtensionChoices::default()))
            />
        }
        .to_html()
    })
}

#[tokio::test]
async fn extension_form_has_the_allowed_networks_field() {
    let html = editor(
        AccessLevel::Scrittura,
        vec!["192.168.1.0/24".into(), "10.0.0.5/32".into()],
    );
    let card = from_marker(&html, "AllowedNetworksCard");
    for expected in [
        "Reti ammesse",
        "id=\"field-allowed_networks\"",
        "Salvate: ",
        "192.168.1.0/24, 10.0.0.5/32",
        "Una rete per riga",
    ] {
        assert!(card.contains(expected), "{expected}: {card}");
    }
    // Nello stesso modulo che salva l'interno; senza idratazione il campo non
    // ha nome, quindi non viaggia (un salvataggio senza JavaScript non
    // svuota le reti).
    let form_at = html.find("<form").expect("modulo");
    assert!(form_at < html.find("field-allowed_networks").unwrap());
    assert!(!card.contains("name=\"allowed_networks\""), "{card}");
    // In sola lettura si vede l'elenco, non il campo.
    let read = editor(AccessLevel::Lettura, vec!["192.168.1.0/24".into()]);
    assert!(!read.contains("name=\"allowed_networks\""), "{read}");
    assert!(read.contains("192.168.1.0/24"), "{read}");
    let none = editor(AccessLevel::Lettura, Vec::new());
    assert!(none.contains("Qualsiasi indirizzo"), "{none}");
}
