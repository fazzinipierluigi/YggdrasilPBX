//! Telefono nel browser nella pagina «Il mio telefono» e barra del telefono
//! (Fase 4, pezzo 12b, spec §16): markup del server per ogni stato che il
//! server conosce. Il telefono acceso (pronto, squillo, chiamata) vive solo
//! nel browser e resta alla prova visiva.

use leptos::prelude::*;
use yggdrasil_ui::cti::{
    DIAL_BUTTON, PANEL_LINK, PHONE_LABEL, PHONE_NOT_REGISTERED, PHONE_REGISTERED,
};
use yggdrasil_ui::layout::PhoneShell;
use yggdrasil_ui::pages::cti::CtiBody;
use yggdrasil_ui::pages::webphone::WebPhoneCard;
use yggdrasil_ui::server::{
    AccessLevel, CtiDevicesView, CtiExtensionView, CtiOverviewView, CtiPresenceView, CtiStateView,
    Permissions, WebPhoneConfigView, WebPhoneSetup, WebPhoneUnavailable,
};
use yggdrasil_ui::webphone::{
    ACTIVATE, BROWSER_ROW, CARD_DESCRIPTION, CARD_TITLE, KEYPAD, provide_web_phone,
    unavailable_text,
};

const REASONS: [WebPhoneUnavailable; 6] = [
    WebPhoneUnavailable::NoExtension,
    WebPhoneUnavailable::Desk,
    WebPhoneUnavailable::NotNumeric,
    WebPhoneUnavailable::NotEnabled,
    WebPhoneUnavailable::NotSecure,
    WebPhoneUnavailable::Network,
];

fn setup() -> WebPhoneConfigView {
    WebPhoneConfigView::Ok(WebPhoneSetup {
        ws_path: "/acme/cti/sip".to_string(),
        user: "acme-166.web".to_string(),
        extension: "166".to_string(),
        display_name: "Mario".to_string(),
        register_expires: 120,
        user_id: "u1".to_string(),
    })
}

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

fn card(view: WebPhoneConfigView) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(move || view! { <WebPhoneCard phone=view /> }.to_html())
}

fn body(initial: CtiOverviewView, phone: WebPhoneConfigView) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(move || {
        view! { <CtiBody initial=initial tenant="acme".to_string() phone=phone /> }.to_html()
    })
}

/// Backend dello stato che non risponde mai (la dashboard resta in attesa).
fn pending_status_backend() -> yggdrasil_ui::server::StatusBackend {
    yggdrasil_ui::server::StatusBackend {
        tenant_system_status: |_| Box::pin(std::future::pending()),
        platform_system_status: || Box::pin(std::future::pending()),
    }
}

/// La pagina `url` del tenant `acme` dentro la shell, con `permissions`.
fn shell(url: &str, permissions: Permissions) -> String {
    let _ = any_spawner::Executor::init_tokio();
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    yggdrasil_ui::render_ssr(move || {
        provide_context(pending_status_backend());
        provide_context(leptos_router::location::RequestUrl::new(&url));
        provide_context(yggdrasil_ui::server::CurrentUser {
            name: "mrossi".to_string(),
        });
        provide_context(permissions);
        yggdrasil_ui::shell(options).to_html()
    })
}

/// Il testo com'è nell'HTML (l'apostrofo può arrivare come entità).
fn has_text(html: &str, text: &str) -> bool {
    html.contains(text)
        || html.contains(&text.replace('\'', "&#x27;"))
        || html.contains(&text.replace('\'', "&#39;"))
}

/// Il frammento dell'elemento con `data-name="{name}"`, dal tag di apertura
/// alla chiusura corrispondente.
fn element<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("data-name=\"{name}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("{name}: {html}"));
    let start = html[..at].rfind('<').expect("<");
    let tag: String = html[start + 1..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut depth = 0usize;
    let mut i = start;
    loop {
        let next_open = html[i + 1..].find(&open).map(|p| p + i + 1);
        let next_close = html[i..].find(&close).map(|p| p + i).expect("chiusura");
        match next_open {
            Some(o) if o < next_close => {
                depth += 1;
                i = o;
            }
            _ => {
                if depth == 0 {
                    return &html[start..next_close + close.len()];
                }
                depth -= 1;
                i = next_close + 1;
            }
        }
    }
}

/// Il tag di apertura dell'elemento con `data-name="{name}"`.
fn open_tag<'a>(html: &'a str, name: &str) -> &'a str {
    let fragment = element(html, name);
    &fragment[..fragment.find('>').expect(">") + 1]
}

/// Il testo della riga `label` di «Il mio interno».
fn row(html: &str, label: &str) -> String {
    let card = element(html, "MyExtensionCard");
    let at = card
        .find(&format!(">{label}<"))
        .unwrap_or_else(|| panic!("nessuna riga «{label}»: {card}"));
    let label = &card[at..];
    let start = label.find("</span>").unwrap() + "</span>".len();
    let rest = &label[start..];
    rest[..rest.find("</p>").unwrap()]
        .replace("<!>", "")
        .trim()
        .to_string()
}

#[tokio::test]
async fn card_unavailable_each_reason() {
    for reason in REASONS {
        let html = card(WebPhoneConfigView::Unavailable { reason });
        let card = element(&html, "WebPhoneCard");
        assert!(
            has_text(card, unavailable_text(reason)),
            "{reason:?}: {card}"
        );
        assert!(!card.contains(ACTIVATE), "{reason:?}: {card}");
    }
}

#[tokio::test]
async fn card_off_has_activate_button() {
    let html = card(setup());
    let card = element(&html, "WebPhoneCard");
    assert!(has_text(card, CARD_DESCRIPTION), "{card}");
    let activate = element(card, "WebPhoneActivate");
    assert!(activate.contains("<button"), "{activate}");
    assert!(activate.contains(ACTIVATE), "{activate}");
}

/// «Il mio telefono» come un telefono: la colonna del telefono (tastierino
/// e telefono nel browser) prima di quella con interno, presenza, chiamate e
/// schede.
#[tokio::test]
async fn layout_phone_column_first() {
    let html = body(overview(true, false), setup());
    let layout = element(&html, "CtiLayout");
    let phone = element(layout, "CtiPhoneColumn");
    let side = element(layout, "CtiSideColumn");
    for name in ["CtiDialPad", "WebPhoneCard"] {
        assert!(
            phone.contains(&format!("data-name=\"{name}\"")),
            "{name}: {phone}"
        );
    }
    for name in ["MyExtensionCard", "PresenceCard", "CallsCard"] {
        assert!(
            side.contains(&format!("data-name=\"{name}\"")),
            "{name}: {side}"
        );
    }
    assert!(layout.find("CtiPhoneColumn") < layout.find("CtiSideColumn"));
}

/// Il tastierino è sempre nella pagina: display, 12 tasti in ordine e
/// «Chiama».
#[tokio::test]
async fn dial_pad_keys_and_call() {
    let html = body(overview(true, false), setup());
    let pad = element(&html, "CtiDialPad");
    assert!(pad.starts_with("<form"), "{pad}");
    assert!(pad.contains("id=\"cti-dial\""), "{pad}");
    assert!(pad.contains("inputmode=\"tel\""), "{pad}");
    assert!(pad.contains("data-name=\"CtiDialDelete\""), "{pad}");
    let keys: Vec<&str> = pad
        .match_indices("data-key=\"")
        .map(|(at, m)| &pad[at + m.len()..at + m.len() + 1])
        .collect();
    assert_eq!(
        keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"],
        "{pad}"
    );
    assert!(pad.contains(DIAL_BUTTON), "{pad}");
    assert!(pad.contains("type=\"submit\""), "{pad}");
    // Nessun tono mandato prima di una chiamata.
    assert!(!pad.contains("data-name=\"CtiTones\""), "{pad}");
    // La composizione non è più in «Chiamate in corso».
    let calls = element(&html, "CallsCard");
    assert!(!calls.contains("cti-dial"), "{calls}");
}

/// Il guscio della pagina del telefono: niente sidebar, «Pannello» solo se
/// c'è una pagina dove tornare.
#[tokio::test]
async fn phone_shell_without_sidenav() {
    for href in [Some("/acme/".to_string()), None] {
        let _ = any_spawner::Executor::init_tokio();
        let expected = href.clone();
        let html = yggdrasil_ui::render_ssr(move || {
            view! {
                <PhoneShell panel_href=href logout=|| () password_href=None>
                    <p>"contenuto"</p>
                </PhoneShell>
            }
            .to_html()
        });
        let shell = element(&html, "PhoneShell");
        assert!(shell.contains("contenuto"), "{shell}");
        assert!(!shell.contains("data-name=\"Sidenav"), "{shell}");
        assert!(!shell.contains("data-name=\"PhoneBar\""), "{shell}");
        match expected {
            Some(href) => {
                let link = open_tag(shell, "PhonePanelLink");
                assert!(link.contains(&format!("href=\"{href}\"")), "{link}");
                assert!(has_text(shell, PANEL_LINK), "{shell}");
            }
            None => assert!(!shell.contains("PhonePanelLink"), "{shell}"),
        }
    }
}

#[tokio::test]
async fn browser_row_reads_devices_browser() {
    for (phone, browser) in [(false, false), (true, false), (false, true), (true, true)] {
        let html = body(overview(phone, browser), setup());
        let expected = |on: bool| {
            if on {
                PHONE_REGISTERED
            } else {
                PHONE_NOT_REGISTERED
            }
        };
        assert_eq!(
            row(&html, BROWSER_ROW),
            expected(browser),
            "{phone} {browser}"
        );
        assert_eq!(
            row(&html, PHONE_LABEL),
            expected(phone),
            "{phone} {browser}"
        );
    }
}

#[tokio::test]
async fn phone_bar_ssr_hidden() {
    let html = shell("/acme/", Permissions::all(AccessLevel::Scrittura));
    let tag = open_tag(&html, "PhoneBar");
    let class = &tag[tag.find("class=\"").expect("class") + 7..];
    let class = &class[..class.find('"').unwrap()];
    assert!(class.split_whitespace().any(|c| c == "hidden"), "{tag}");
}

/// Revisione finale, I-4: il titolo della barra è `CardHeader` con
/// `CardTitle` di rust-ui, non un paragrafo fatto a mano.
#[tokio::test]
async fn phone_bar_title_is_card_title() {
    let html = shell("/acme/", Permissions::all(AccessLevel::Scrittura));
    let bar = element(&html, "PhoneBar");
    let title = format!(">{CARD_TITLE}</h2>");
    assert!(bar.contains(&title), "{bar}");
    assert!(!bar.contains(&format!(">{CARD_TITLE}</p>")), "{bar}");
}

/// Revisione finale, minor 5: la `Card` nel guscio del tenant (contesto
/// `WebPhone`), dove il motivo arriva con `set_config` → `Unavailable`.
#[tokio::test]
async fn card_in_shell_context_unavailable() {
    for reason in REASONS {
        let _ = any_spawner::Executor::init_tokio();
        let html = yggdrasil_ui::render_ssr(move || {
            provide_web_phone("acme".to_string());
            view! { <WebPhoneCard phone=WebPhoneConfigView::Unavailable { reason } /> }.to_html()
        });
        let card = element(&html, "WebPhoneCard");
        assert!(
            has_text(card, unavailable_text(reason)),
            "{reason:?}: {card}"
        );
        assert!(!card.contains(ACTIVATE), "{reason:?}: {card}");
        assert!(!has_text(card, CARD_DESCRIPTION), "{reason:?}: {card}");
    }
}

#[tokio::test]
async fn phone_bar_absent_without_web_cti() {
    for level in [AccessLevel::Nessuno, AccessLevel::Lettura] {
        let permissions = Permissions {
            web_cti: level,
            ..Permissions::all(AccessLevel::Scrittura)
        };
        let html = shell("/acme/", permissions);
        assert!(
            !html.contains("data-name=\"PhoneBar\""),
            "{level:?}: {html}"
        );
    }
}

/// PF6 (Dubbio J6): la «Tastiera» è un `Popover` reso dal server con i 12
/// tasti, nascosto fuori dalla chiamata, nella barra del telefono e nella
/// `Card` fuori dalla pagina. In «Il mio telefono» la `Card` non l'ha: i
/// toni li manda il tastierino della pagina.
#[tokio::test]
async fn keypad_server_rendered() {
    let card_html = card(setup());
    let shell_html = shell("/acme/", Permissions::all(AccessLevel::Scrittura));
    for html in [
        element(&card_html, "WebPhoneCard"),
        element(&shell_html, "PhoneBar"),
    ] {
        let controls = open_tag(html, "WebPhoneControls");
        assert!(controls.contains("hidden"), "{controls}");
        let keypad = element(html, "WebPhoneKeypad");
        assert!(keypad.contains("popovertarget="), "{keypad}");
        assert!(keypad.contains("popover=\"auto\""), "{keypad}");
        assert!(keypad.contains(KEYPAD), "{keypad}");
        let keys: Vec<&str> = keypad
            .match_indices("data-dtmf=\"")
            .map(|(at, m)| &keypad[at + m.len()..at + m.len() + 1])
            .collect();
        assert_eq!(
            keys,
            ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"],
            "{keypad}"
        );
    }
    let page = body(overview(true, false), setup());
    let page_card = element(&page, "WebPhoneCard");
    assert!(
        page_card.contains("data-name=\"WebPhoneControls\""),
        "{page_card}"
    );
    assert!(!page_card.contains("WebPhoneKeypad"), "{page_card}");
}

#[tokio::test]
async fn no_native_media_controls() {
    let page = body(overview(true, true), setup());
    let shell_html = shell("/acme/", Permissions::all(AccessLevel::Scrittura));
    for html in [page.as_str(), element(&shell_html, "PhoneBar")] {
        for raw in ["<audio", "<select", "type=\"range\"", "<video"] {
            assert!(!html.contains(raw), "{raw}: {html}");
        }
    }
}

/// Gli script del telefono arrivano solo all'attivazione (o con la chiave
/// «on»), mai con il markup.
#[tokio::test]
async fn no_webphone_script_in_markup() {
    let page = body(overview(true, true), setup());
    let shell_html = shell("/acme/", Permissions::all(AccessLevel::Scrittura));
    for html in [page.as_str(), shell_html.as_str()] {
        assert!(!html.contains("/webphone/"), "{html}");
    }
}
