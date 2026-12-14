//! Pagina «Il mio telefono» (Fase 4, pezzo 12a, spec §13.10): la riga
//! «Telefono» di «Il mio interno» legge `devices.phone`, non `registered`.
//! Si renderizza il corpo della pagina con la panoramica già pronta, senza
//! server.

use leptos::prelude::*;
use yggdrasil_ui::cti::{PHONE_LABEL, PHONE_NOT_REGISTERED, PHONE_REGISTERED};
use yggdrasil_ui::pages::cti::CtiBody;
use yggdrasil_ui::server::{
    CtiDevicesView, CtiExtensionView, CtiOverviewView, CtiPresenceView, CtiStateView,
    WebPhoneConfigView, WebPhoneUnavailable,
};

fn overview(phone: bool, browser: bool) -> CtiOverviewView {
    CtiOverviewView {
        extension: Some(CtiExtensionView {
            number: "166".to_string(),
            name: "Mario".to_string(),
        }),
        state: Some(CtiStateView {
            status: "idle".to_string(),
            registered: phone || browser,
            devices: CtiDevicesView { phone, browser },
            ringing: false,
            desk: None,
        }),
        available: true,
        presence: Some(CtiPresenceView {
            status: "available".to_string(),
            ..CtiPresenceView::default()
        }),
        calls: Vec::new(),
        voicemail_new: 0,
        browser_enabled: browser,
    }
}

/// Il testo della riga «Telefono» nella pagina renderizzata.
fn phone_row(view: CtiOverviewView) -> String {
    let _ = any_spawner::Executor::init_tokio();
    let html = yggdrasil_ui::render_ssr(move || {
        let phone = WebPhoneConfigView::Unavailable {
            reason: WebPhoneUnavailable::NotEnabled,
        };
        view! { <CtiBody initial=view tenant="acme".to_string() phone=phone /> }.to_html()
    });
    // `<span …>Telefono<!>: </span>Registrato</p>` nella card dell'interno.
    let card = &html[html
        .find("data-name=\"MyExtensionCard\"")
        .unwrap_or_else(|| panic!("nessuna card dell'interno: {html}"))..];
    let label = &card[card
        .find(&format!(">{PHONE_LABEL}<"))
        .unwrap_or_else(|| panic!("nessuna riga «Telefono»: {card}"))..];
    let start = label.find("</span>").unwrap() + "</span>".len();
    let rest = &label[start..];
    rest[..rest.find("</p>").unwrap()]
        .replace("<!>", "")
        .trim()
        .to_string()
}

#[tokio::test]
async fn phone_row_reads_devices_phone() {
    // Solo il browser: l'interno è registrato, il telefono no.
    assert_eq!(phone_row(overview(false, true)), PHONE_NOT_REGISTERED);
    assert_eq!(phone_row(overview(true, false)), PHONE_REGISTERED);
    assert_eq!(phone_row(overview(true, true)), PHONE_REGISTERED);
    assert_eq!(phone_row(overview(false, false)), PHONE_NOT_REGISTERED);
}
