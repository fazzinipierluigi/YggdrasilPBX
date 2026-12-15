//! Chiamate attive, conteggi della dashboard e trunk IP della piattaforma
//! (Fase 1, pezzo 2, Task 7): stato dei canali in italiano, durata che
//! avanza, ricerca e ordine dei canali, descrizione dell'endpoint, tabella
//! e riquadri renderizzati (non disponibile, colonna del tenant solo per la
//! piattaforma, riquadri solo con il permesso), avvisi dall'URL della
//! pagina dei trunk IP solo con parametri validi, messaggio del trunk
//! modificato dal tenant nell'elenco chiuso.

use leptos::prelude::*;
use yggdrasil_ui::pages::calls::{
    CALLS_POLL_SECONDS, CallsView, call_duration, call_state_label, endpoint_label,
    format_duration, visible_calls,
};
use yggdrasil_ui::pages::dashboard::{PlatformTiles, StatusView, TenantTiles};
use yggdrasil_ui::pages::platform_trunks::{platform_notice, visible_platform_trunks};
use yggdrasil_ui::server::{
    AsteriskState, AsteriskStatus, CallRow, CallsSnapshot, Counted, EndpointKind, ExtensionCounts,
    IpApproval, MANAGE_MESSAGES, MODIFIED, PlatformCounts, PlatformTrunkCounts, PlatformTrunkRow,
    RouteCounts, SystemStatus, TRUNK_MODIFIED, TenantCounts, TrunkCounts, is_manage_message,
};

#[test]
fn every_ari_state_has_an_italian_label() {
    for (state, label) in [
        ("Down", "Inattivo"),
        ("Rsrvd", "Riservato"),
        ("OffHook", "Ricevitore sollevato"),
        ("Dialing", "In composizione"),
        ("Ring", "In attesa di risposta"),
        ("Ringing", "Squilla"),
        ("Up", "In conversazione"),
        ("Busy", "Occupato"),
        ("Dialing Offhook", "In composizione"),
        ("Pre-ring", "Prima dello squillo"),
        ("Unknown", "Sconosciuto"),
        ("qualcosa di nuovo", "Sconosciuto"),
        ("", "Sconosciuto"),
    ] {
        assert_eq!(call_state_label(state), label, "{state}");
    }
}

#[test]
fn durations_are_minutes_and_seconds_then_hours() {
    for (seconds, text) in [
        (0, "0:00"),
        (5, "0:05"),
        (59, "0:59"),
        (60, "1:00"),
        (754, "12:34"),
        (3599, "59:59"),
        (3600, "1:00:00"),
        (3661, "1:01:01"),
        (90_061, "25:01:01"),
        // Un orologio indietro non dà mai una durata negativa.
        (-7, "0:00"),
    ] {
        assert_eq!(format_duration(seconds), text, "{seconds}");
    }
    // La durata avanza con l'ora: dall'inizio del canale a "adesso".
    assert_eq!(call_duration(1_000, 1_065), 65);
    assert_eq!(call_duration(1_000, 990), 0);
    assert_eq!(CALLS_POLL_SECONDS, 2);
}

fn row(name: &str, endpoint: &str, kind: EndpointKind, since: i64) -> CallRow {
    CallRow {
        channel_id: format!("id-{name}"),
        channel: name.to_string(),
        endpoint: endpoint.to_string(),
        endpoint_kind: kind,
        tenant: None,
        caller: "100".to_string(),
        connected: "0212345678".to_string(),
        state: "Up".to_string(),
        since_unix: since,
    }
}

#[test]
fn endpoints_say_what_they_are() {
    assert_eq!(
        endpoint_label(&row("PJSIP/acme-100-1", "100", EndpointKind::Extension, 0)),
        "Interno 100"
    );
    assert_eq!(
        endpoint_label(&row("PJSIP/acme-sede-1", "sede", EndpointKind::Trunk, 0)),
        "Trunk sede"
    );
    assert_eq!(
        endpoint_label(&row("Local/x", "x", EndpointKind::Other, 0)),
        "x"
    );
    assert_eq!(
        endpoint_label(&row("Local/x", "", EndpointKind::Other, 0)),
        "—"
    );
}

#[test]
fn calls_are_searched_and_the_longest_comes_first() {
    let mut beta = row("PJSIP/beta-200-3", "beta-200", EndpointKind::Other, 300);
    beta.tenant = Some("beta".to_string());
    beta.caller = "200".to_string();
    beta.connected = "0499999".to_string();
    let rows = vec![
        row("PJSIP/acme-100-1", "100", EndpointKind::Extension, 200),
        row("PJSIP/acme-sede-2", "sede", EndpointKind::Trunk, 100),
        beta,
    ];
    let order: Vec<String> = visible_calls(&rows, "")
        .into_iter()
        .map(|call| call.channel)
        .collect();
    assert_eq!(
        order,
        ["PJSIP/acme-sede-2", "PJSIP/acme-100-1", "PJSIP/beta-200-3"]
    );
    // Chiamante, chiamato, endpoint (anche come "Interno 100"), stato in
    // italiano e tenant.
    for (query, expected) in [
        ("0499", vec!["PJSIP/beta-200-3"]),
        ("interno 100", vec!["PJSIP/acme-100-1"]),
        ("trunk", vec!["PJSIP/acme-sede-2"]),
        ("beta", vec!["PJSIP/beta-200-3"]),
        ("conversazione 200", vec!["PJSIP/beta-200-3"]),
        ("nessuno", vec![]),
    ] {
        let found: Vec<String> = visible_calls(&rows, query)
            .into_iter()
            .map(|call| call.channel)
            .collect();
        assert_eq!(found, expected, "{query}");
    }
}

fn render(view: impl FnOnce() -> AnyView + 'static) -> String {
    Owner::new().with(move || view().to_html())
}

#[test]
fn unavailable_calls_are_not_an_empty_list() {
    let html = render(|| {
        view! {
            <CallsView
                snapshot=CallsSnapshot { available: false, now_unix: 0, calls: Vec::new() }
                search=RwSignal::new(String::new())
                elapsed=Signal::stored(0)
                platform=false
            />
        }
        .into_any()
    });
    assert!(html.contains("Chiamate attive non disponibili"), "{html}");
    assert!(!html.contains("Nessuna chiamata in corso"), "{html}");

    let html = render(|| {
        view! {
            <CallsView
                snapshot=CallsSnapshot { available: true, now_unix: 0, calls: Vec::new() }
                search=RwSignal::new(String::new())
                elapsed=Signal::stored(0)
                platform=false
            />
        }
        .into_any()
    });
    assert!(html.contains("Nessuna chiamata in corso"), "{html}");
    assert!(!html.contains("non disponibili"), "{html}");
}

#[test]
fn the_calls_table_shows_state_duration_and_the_tenant_only_to_the_platform() {
    let calls = vec![
        row(
            "PJSIP/acme-100-00000001",
            "100",
            EndpointKind::Extension,
            1_000,
        ),
        CallRow {
            state: "Ringing".to_string(),
            ..row(
                "PJSIP/acme-sede-00000002",
                "sede",
                EndpointKind::Trunk,
                1_050,
            )
        },
    ];
    let snapshot = CallsSnapshot {
        available: true,
        now_unix: 1_065,
        calls: calls.clone(),
    };
    let html = render(move || {
        view! {
            <CallsView
                snapshot=snapshot
                search=RwSignal::new(String::new())
                elapsed=Signal::stored(10)
                platform=false
            />
        }
        .into_any()
    });
    for expected in [
        "2 canali attivi",
        "In conversazione",
        "Squilla",
        "Interno 100",
        "Trunk sede",
        "PJSIP/acme-100-00000001",
        "0212345678",
        // 1 065 + 10 s dall'ultimo aggiornamento: 75 s e 25 s.
        "1:15",
        "0:25",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains(">Tenant<"), "{html}");

    let mut platform_calls = calls;
    platform_calls[0].tenant = Some("acme".to_string());
    let snapshot = CallsSnapshot {
        available: true,
        now_unix: 1_065,
        calls: platform_calls,
    };
    let html = render(move || {
        view! {
            <CallsView
                snapshot=snapshot
                search=RwSignal::new(String::new())
                elapsed=Signal::stored(0)
                platform=true
            />
        }
        .into_any()
    });
    assert!(html.contains(">Tenant<"), "{html}");
    assert!(html.contains(">acme<"), "{html}");
    // Canale senza tenant riconoscibile.
    assert!(html.contains(">—<"), "{html}");
}

fn all_tenant_counts() -> TenantCounts {
    TenantCounts {
        extensions: Some(Counted::Known(ExtensionCounts {
            total: 3,
            registered: Some(2),
        })),
        queues: Some(Counted::Known(1)),
        trunks: Some(Counted::Known(TrunkCounts {
            total: 2,
            pending: 1,
            rejected: 0,
        })),
        routes: Some(Counted::Known(RouteCounts {
            outbound: 4,
            inbound: 1,
        })),
        calls: Some(Counted::Known(2)),
    }
}

#[test]
fn tenant_tiles_lead_to_the_pages() {
    let html =
        render(|| view! { <TenantTiles counts=all_tenant_counts() tenant="acme" /> }.into_any());
    for expected in [
        "href=\"/acme/admin/extensions\"",
        "Interni",
        "2 registrati su 3",
        "href=\"/acme/admin/queues\"",
        "Code",
        "href=\"/acme/admin/trunks\"",
        "1 in attesa di approvazione",
        "href=\"/acme/admin/outbound-routes\"",
        "4 in uscita, 1 in entrata",
        "href=\"/acme/admin/calls\"",
        "Chiamate in corso",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn tenant_tiles_appear_only_with_the_permission_and_say_unavailable() {
    let counts = TenantCounts {
        extensions: Some(Counted::Known(ExtensionCounts {
            total: 3,
            registered: None,
        })),
        queues: None,
        trunks: Some(Counted::Unavailable),
        routes: None,
        calls: Some(Counted::Unavailable),
    };
    let html = render(move || view! { <TenantTiles counts=counts tenant="acme" /> }.into_any());
    assert!(html.contains("href=\"/acme/admin/extensions\""), "{html}");
    assert!(html.contains("Registrazione non disponibile"), "{html}");
    assert!(!html.contains("href=\"/acme/admin/queues\""), "{html}");
    assert!(
        !html.contains("href=\"/acme/admin/outbound-routes\""),
        "{html}"
    );
    assert!(html.contains("href=\"/acme/admin/trunks\""), "{html}");
    assert!(html.contains("href=\"/acme/admin/calls\""), "{html}");
    assert_eq!(html.matches("Non disponibile").count(), 2, "{html}");

    let none = TenantCounts {
        extensions: None,
        queues: None,
        trunks: None,
        routes: None,
        calls: None,
    };
    let html = render(move || view! { <TenantTiles counts=none tenant="acme" /> }.into_any());
    assert!(!html.contains("href=\"/acme/admin"), "{html}");
}

#[test]
fn platform_tiles_count_requests_and_calls() {
    let counts = PlatformCounts {
        ip_trunks: Counted::Known(PlatformTrunkCounts {
            pending: 2,
            approved: 5,
            rejected: 1,
        }),
        calls: Counted::Unavailable,
    };
    let html = render(move || view! { <PlatformTiles counts=counts /> }.into_any());
    for expected in [
        "href=\"/platform/admin/trunks\"",
        "Richieste di trunk IP",
        "5 approvati, 1 rifiutato",
        "href=\"/platform/admin/calls\"",
        "Non disponibile",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

fn ip(tenant: &str, name: &str, host: &str, approval: IpApproval) -> PlatformTrunkRow {
    PlatformTrunkRow {
        tenant: tenant.to_string(),
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: host.to_string(),
        port: 5060,
        approval,
        reason: None,
        created_unix: 0,
        holders: Vec::new(),
    }
}

#[test]
fn platform_trunks_are_searched_within_their_state() {
    let rows = vec![
        ip("beta", "sede", "203.0.113.20", IpApproval::Pending),
        ip("acme", "operatore", "203.0.113.10", IpApproval::Pending),
        ip("acme", "vecchio", "203.0.113.30", IpApproval::Approved),
        ip("gamma", "x", "203.0.113.40", IpApproval::Rejected),
    ];
    let names = |approval, query| -> Vec<String> {
        visible_platform_trunks(&rows, query, approval)
            .into_iter()
            .map(|row| format!("{}/{}", row.tenant, row.name))
            .collect()
    };
    assert_eq!(
        names(IpApproval::Pending, ""),
        ["acme/operatore", "beta/sede"]
    );
    assert_eq!(names(IpApproval::Pending, "203.0.113.20"), ["beta/sede"]);
    assert_eq!(names(IpApproval::Pending, "acme"), ["acme/operatore"]);
    assert_eq!(names(IpApproval::Approved, ""), ["acme/vecchio"]);
    assert_eq!(names(IpApproval::Rejected, "gamma"), ["gamma/x"]);
    assert!(names(IpApproval::Approved, "beta").is_empty());
}

#[test]
fn platform_notices_come_only_from_valid_parameters() {
    let notice = |esito: &str, tenant: &str, trunk: &str| {
        platform_notice(
            Some(esito.to_string()),
            Some(tenant.to_string()),
            Some(trunk.to_string()),
        )
    };
    assert_eq!(
        notice("approvato", "acme-sud", "sede").as_deref(),
        Some(
            "Trunk sede di acme-sud approvato: è nella configurazione e accetta le chiamate dal suo host."
        )
    );
    assert_eq!(
        notice("rifiutato", "acme", "sede").as_deref(),
        Some(
            "Trunk sede di acme rifiutato: il tenant vedrà il rifiuto (e il motivo, se indicato) nella pagina del trunk."
        )
    );
    assert_eq!(
        notice("revocato", "acme", "sede").as_deref(),
        Some(
            "Approvazione del trunk sede di acme revocata: il trunk è uscito dalla configurazione."
        )
    );
    // Testo libero nei parametri: nessun avviso.
    assert_eq!(notice("approvato", "acme sud", "sede"), None);
    assert_eq!(notice("approvato", "acme", "sede<script>"), None);
    assert_eq!(notice("approvato", "Acme", "sede"), None);
    assert_eq!(notice("cancellato", "acme", "sede"), None);
    assert_eq!(platform_notice(None, None, None), None);
}

#[test]
fn the_trunk_modified_by_the_tenant_has_its_own_message() {
    assert_eq!(
        TRUNK_MODIFIED,
        "Il trunk è stato modificato dal tenant, ricaricare la pagina"
    );
    assert!(MANAGE_MESSAGES.contains(&TRUNK_MODIFIED));
    assert!(is_manage_message(TRUNK_MODIFIED));
    assert_ne!(TRUNK_MODIFIED, MODIFIED);
}

// --- Task 6 della UI rust-ui: card della dashboard e griglia delle chiamate ---

/// I pezzi dell'HTML che iniziano con `marker` (fino al prossimo `marker`).
fn chunks<'a>(html: &'a str, marker: &str) -> Vec<&'a str> {
    html.split(marker).skip(1).collect()
}

#[test]
fn dashboard_cards_have_icons_and_status() {
    let html =
        render(|| view! { <TenantTiles counts=all_tenant_counts() tenant="acme" /> }.into_any());
    let tiles = chunks(&html, "data-name=\"CountTile\"");
    assert_eq!(tiles.len(), 5, "{html}");
    for tile in &tiles {
        assert!(tile.contains("<svg"), "card senza icona: {tile}");
        assert!(tile.contains("data-name=\"Card\""), "{tile}");
    }
    // Card compatte: la variante piccola della Card del registro.
    assert!(html.contains("data-size=\"sm\""), "{html}");

    let status = SystemStatus {
        asterisk: AsteriskStatus {
            state: AsteriskState::Running,
            restarts: 2,
            last_restart_unix: None,
            last_health_ok: Some(true),
            reloads: 0,
            last_reload: None,
            last_regeneration: None,
        },
        mongo_ok: false,
    };
    let html = render(move || view! { <StatusView status=status /> }.into_any());
    assert_eq!(html.matches("data-name=\"Status\"").count(), 2, "{html}");
    for expected in [
        "Asterisk",
        "In esecuzione",
        "MongoDB",
        "Non raggiungibile",
        "Superato",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn active_calls_use_data_grid() {
    let calls = vec![
        row(
            "PJSIP/acme-100-00000001",
            "100",
            EndpointKind::Extension,
            1_000,
        ),
        CallRow {
            state: "Ringing".to_string(),
            ..row(
                "PJSIP/acme-sede-00000002",
                "sede",
                EndpointKind::Trunk,
                1_050,
            )
        },
    ];
    let snapshot = CallsSnapshot {
        available: true,
        now_unix: 1_065,
        calls,
    };
    let html = render(move || {
        view! {
            <CallsView
                snapshot=snapshot
                search=RwSignal::new(String::new())
                elapsed=Signal::stored(0)
                platform=false
            />
        }
        .into_any()
    });
    assert!(html.contains("data-name=\"ListGrid\""), "{html}");
    assert!(html.contains("role=\"grid\""), "{html}");
    assert!(html.contains("aria-label=\"Chiamate attive\""), "{html}");
    assert!(!html.contains("<table"), "{html}");
    // Stato del canale come Badge, una riga per canale.
    assert_eq!(html.matches("data-name=\"Badge\"").count(), 2, "{html}");
    assert_eq!(html.matches("data-slot=\"grid-row\"").count(), 2, "{html}");
}
