//! Pannello delle registrazioni (Fase 2, pezzo 6, Task 8): l'elenco, la
//! conservazione con conferma, l'avviso del bip, la nota del tasto `*1`,
//! l'esportazione del registro e il lettore nel dettaglio. Si renderizzano i
//! componenti con i dati già censurati dal server, senza MongoDB.

use leptos::prelude::*;
use yggdrasil_ui::pages::cdr::{CdrPanel, CdrRecordingList, CdrRecordings};
use yggdrasil_ui::pages::record_option::{RecordKind, RecordOptionBody, beep_warning_applies};
use yggdrasil_ui::pages::recordings::{RecordingSettingsCard, RecordingsPanel, RetentionConfirm};
use yggdrasil_ui::recordings::{
    ANNOUNCE_BEEP_WARNING, DELETED_NOTE, FILE_MISSING, ON_DEMAND_NOTE, retention_confirmation,
};
use yggdrasil_ui::server::{
    CdrPage, CdrQuery, CdrRecordingRef, PathViewChoice, RecordOptionForm, RecordOptionView,
    RecordingRow, RecordingSettingsView, RecordingsQuery, RecordingsView,
};

fn render(body: impl FnOnce() -> String + Send + 'static) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(body)
}

fn cdr_page() -> CdrPage {
    CdrPage {
        rows: Vec::new(),
        page: 0,
        has_more: false,
        view: PathViewChoice::Timeline,
        numbers_visible: true,
    }
}

fn recording(id: &str, missing: bool) -> RecordingRow {
    RecordingRow {
        id: id.to_string(),
        linkedid: "1700000000.1".to_string(),
        origin: "Coda Vendite".to_string(),
        started: "2026-11-30 10:42:07".to_string(),
        duration_s: 95,
        size_bytes: 12_300_000,
        caller: "+39065678XXXX".to_string(),
        called: "201".to_string(),
        missing,
    }
}

fn settings(sound: &str) -> RecordingSettingsView {
    RecordingSettingsView {
        retention_days: 30,
        announce_sound: sound.to_string(),
        sounds: Some(vec!["avviso".to_string(), "saluto".to_string()]),
    }
}

#[test]
fn export_button_links_the_current_filters() {
    let query = CdrQuery {
        number: "0612".to_string(),
        from: "2026-11-01".to_string(),
        to: "2026-11-30".to_string(),
        direction: "inbound".to_string(),
        outcome: "answered".to_string(),
        // La pagina non entra nell'esportazione: esporta tutta la ricerca.
        page: 3,
    };
    let html = render(move || {
        view! { <CdrPanel page=cdr_page() query=query tenant="acme".to_string() /> }.to_html()
    });
    assert!(html.contains("data-name=\"CdrExport\""), "{html}");
    assert!(html.contains(">Esporta<"), "{html}");
    assert!(
        html.contains(
            "href=\"/acme/cdr/export?number=0612&amp;from=2026-11-01&amp;to=2026-11-30&amp;direction=inbound&amp;outcome=answered\""
        ),
        "{html}"
    );
    assert!(
        !html.contains("page=3\" rel=\"external\" download"),
        "{html}"
    );
    // Senza filtri: l'esportazione dell'intero registro.
    let all = render(|| {
        view! { <CdrPanel page=cdr_page() query=CdrQuery::default() tenant="acme".to_string() /> }
            .to_html()
    });
    assert!(all.contains("href=\"/acme/cdr/export\""), "{all}");
    // Un numero con caratteri speciali viaggia codificato.
    let encoded = render(|| {
        let query = CdrQuery {
            number: "+39 06&x=1".to_string(),
            ..CdrQuery::default()
        };
        view! { <CdrPanel page=cdr_page() query=query tenant="acme".to_string() /> }.to_html()
    });
    assert!(
        encoded.contains("href=\"/acme/cdr/export?number=%2B39%2006%26x%3D1\""),
        "{encoded}"
    );
}

#[test]
fn retention_change_asks_confirmation_with_count() {
    let html = render(|| {
        view! {
            <RetentionConfirm
                count=3
                on_confirm=Callback::new(|()| ())
                on_cancel=Callback::new(|()| ())
            />
        }
        .to_html()
    });
    assert!(html.contains("data-name=\"RetentionConfirm\""), "{html}");
    assert!(
        html.contains("verranno cancellate 3 registrazioni"),
        "{html}"
    );
    assert!(html.contains("Conferma e salva"), "{html}");
    assert!(html.contains(">Annulla<"), "{html}");
    // Una registrazione sola, al singolare; nessuna: niente domanda.
    let one = retention_confirmation(1).unwrap_or_default();
    assert!(one.contains("verrà cancellata 1 registrazione,"), "{one}");
    let none = render(|| {
        view! {
            <RetentionConfirm
                count=0
                on_confirm=Callback::new(|()| ())
                on_cancel=Callback::new(|()| ())
            />
        }
        .to_html()
    });
    assert!(!none.contains("RetentionConfirm"), "{none}");
    // La scheda ha il campo dei giorni e il pulsante che apre la domanda.
    let card = render(|| {
        view! { <RecordingSettingsCard tenant="acme".to_string() settings=settings("avviso") can_write=true /> }
            .to_html()
    });
    assert!(card.contains("id=\"field-retention-days\""), "{card}");
    assert!(card.contains("Salva conservazione e avviso"), "{card}");
    assert!(!card.contains("RetentionConfirm"), "{card}");
}

#[test]
fn missing_announce_sound_warning_shows() {
    let without = render(|| {
        view! { <RecordingSettingsCard tenant="acme".to_string() settings=settings("") can_write=true /> }
            .to_html()
    });
    assert!(without.contains(ANNOUNCE_BEEP_WARNING), "{without}");
    let with = render(|| {
        view! { <RecordingSettingsCard tenant="acme".to_string() settings=settings("avviso") can_write=true /> }
            .to_html()
    });
    assert!(!with.contains(ANNOUNCE_BEEP_WARNING), "{with}");
    // Anche in sola lettura.
    let read_only = render(|| {
        view! { <RecordingSettingsCard tenant="acme".to_string() settings=settings("") can_write=false /> }
            .to_html()
    });
    assert!(read_only.contains(ANNOUNCE_BEEP_WARNING), "{read_only}");
    // Accanto a una regola con l'avviso acceso e nessun audio, né suo né del
    // tenant.
    let option = |tenant_sound_set| RecordOptionView {
        form: RecordOptionForm {
            enabled: true,
            announce: true,
            ..RecordOptionForm::default()
        },
        tenant_sound_set,
        sounds: Some(vec!["avviso".to_string()]),
    };
    let rule = |tenant_sound_set| {
        render(move || {
            view! {
                <RecordOptionBody
                    kind=RecordKind::Queue
                    view=option(tenant_sound_set)
                    tenant="acme".to_string()
                    name="800".to_string()
                    can_write=true
                />
            }
            .to_html()
        })
    };
    assert!(rule(false).contains(ANNOUNCE_BEEP_WARNING));
    assert!(!rule(true).contains(ANNOUNCE_BEEP_WARNING));
    // Le regole dei vari oggetti.
    assert!(beep_warning_applies(
        RecordKind::InboundRoute,
        true,
        true,
        "",
        "none",
        false
    ));
    assert!(!beep_warning_applies(
        RecordKind::InboundRoute,
        true,
        false,
        "",
        "none",
        false
    ));
    assert!(!beep_warning_applies(
        RecordKind::OutboundRoute,
        true,
        true,
        "mio",
        "none",
        false
    ));
    assert!(!beep_warning_applies(
        RecordKind::Queue,
        false,
        true,
        "",
        "none",
        false
    ));
    assert!(beep_warning_applies(
        RecordKind::Extension,
        false,
        true,
        "",
        "all",
        false
    ));
    assert!(!beep_warning_applies(
        RecordKind::Extension,
        false,
        true,
        "",
        "none",
        false
    ));
    assert!(!beep_warning_applies(
        RecordKind::Room,
        true,
        true,
        "",
        "none",
        false
    ));
}

#[test]
fn on_demand_option_shows_the_star1_note() {
    let view_of = |on_demand| RecordOptionView {
        form: RecordOptionForm {
            mode: "inbound".to_string(),
            on_demand,
            ..RecordOptionForm::default()
        },
        tenant_sound_set: true,
        sounds: None,
    };
    for on_demand in [false, true] {
        let html = render(move || {
            view! {
                <RecordOptionBody
                    kind=RecordKind::Extension
                    view=view_of(on_demand)
                    tenant="acme".to_string()
                    name="201".to_string()
                    can_write=true
                />
            }
            .to_html()
        });
        assert!(html.contains("Può registrare a richiesta"), "{html}");
        assert!(html.contains(ON_DEMAND_NOTE), "{html}");
        assert!(html.contains("*1"), "{html}");
        assert!(html.contains("risponditore esterno"), "{html}");
        // La regola dell'interno: le quattro scelte.
        for label in ["Nessuna", "In entrata", "In uscita", "Tutte"] {
            assert!(html.contains(&format!(">{label}<")), "{label}: {html}");
        }
    }
    // Una rotta non ha la nota del tasto.
    let route = render(|| {
        let view = RecordOptionView {
            form: RecordOptionForm::default(),
            tenant_sound_set: true,
            sounds: None,
        };
        view! {
            <RecordOptionBody
                kind=RecordKind::InboundRoute
                view=view
                tenant="acme".to_string()
                name="ufficio".to_string()
                can_write=true
            />
        }
        .to_html()
    });
    assert!(!route.contains("risponditore esterno"), "{route}");
}

#[test]
fn player_only_with_call_recordings_read() {
    let item = |id: &str, missing| CdrRecordingRef {
        id: id.to_string(),
        origin: "Coda Vendite".to_string(),
        duration_s: 95,
        missing,
    };
    // Senza `CallRecordings: Lettura` il componente non scrive nulla e la
    // pagina non chiede nemmeno l'elenco.
    let denied = render(|| {
        view! { <CdrRecordings tenant="acme".to_string() call_id="1.1".to_string() recorded=true allowed=false /> }
            .to_html()
    });
    assert!(!denied.contains("Ascolta"), "{denied}");
    assert!(!denied.contains("RecordingPlayer"), "{denied}");
    // Una chiamata non registrata non ha nulla da ascoltare.
    let plain = render(|| {
        view! { <CdrRecordings tenant="acme".to_string() call_id="1.1".to_string() recorded=false allowed=true /> }
            .to_html()
    });
    assert!(!plain.contains("Ascolta"), "{plain}");
    // Con il permesso: ascolto e download per il tratto che c'è.
    let html = render(move || {
        let items = vec![item("r1", false), item("r2", true)];
        view! { <CdrRecordingList tenant="acme".to_string() items=items /> }.to_html()
    });
    assert!(html.contains("data-name=\"RecordingPlayer\""), "{html}");
    assert!(
        html.contains(">Ascolta<") || html.contains("Ascolta"),
        "{html}"
    );
    assert!(
        html.contains("href=\"/acme/recordings/r1/download\""),
        "{html}"
    );
    assert!(!html.contains("/acme/recordings/r2/download"), "{html}");
    assert!(html.contains(FILE_MISSING), "{html}");
    assert!(html.contains("Coda Vendite"), "{html}");
    // Registrazione cancellata o scaduta: lo dice.
    let gone = render(|| {
        view! { <CdrRecordingList tenant="acme".to_string() items=Vec::new() /> }.to_html()
    });
    assert!(gone.contains(DELETED_NOTE), "{gone}");
    assert!(!gone.contains("Ascolta"), "{gone}");
}

#[test]
fn recordings_panel_lists_rows_with_used_space() {
    let view_data = RecordingsView {
        rows: vec![recording("r1", false), recording("r2", true)],
        page: 0,
        has_more: true,
        used_bytes: 24_600_000,
        numbers_visible: false,
        settings: settings(""),
    };
    let query = RecordingsQuery {
        origin: "queue".to_string(),
        ..RecordingsQuery::default()
    };
    let html = render(move || {
        view! { <RecordingsPanel view=view_data query=query tenant="acme".to_string() /> }.to_html()
    });
    for text in [
        "data-name=\"RecordingsList\"",
        "aria-label=\"Registrazioni\"",
        "data-key=\"r1\"",
        "2026-11-30 10:42:07",
        "+39065678XXXX",
        "Coda Vendite",
        "1:35",
        "12,3 MB",
        // Spazio usato dal tenant: la somma, non la pagina.
        "24,6 MB",
        "File mancante",
        "href=\"/acme/recordings/r1/download\"",
        // Senza `PersonalData: Lettura` si cercano solo gli interni.
        "placeholder=\"Interno\"",
        "name=\"origin\"",
        "value=\"queue\" selected",
        "data-name=\"RecordingSettings\"",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    assert!(!html.contains("/acme/recordings/r2/download"), "{html}");
    // Un'altra pagina: collegamento con gli stessi filtri.
    assert!(
        html.contains("href=\"/acme/admin/recordings?origin=queue&amp;page=1\""),
        "{html}"
    );
}
