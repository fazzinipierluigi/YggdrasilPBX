use leptos::prelude::*;

#[test]
fn shell_renders_themed_document() {
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    // Nel server `RequestUrl` lo fornisce leptos_axum a ogni richiesta; qui la
    // shell è renderizzata fuori da una richiesta e il contesto va dato a mano.
    let html = yggdrasil_ui::render_ssr(|| {
        provide_context(leptos_router::location::RequestUrl::new("/"));
        yggdrasil_ui::shell(options).to_html()
    });
    assert!(html.contains("<html"), "{html}");
    assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
    assert!(html.contains("Yggdrasil PBX"), "{html}");
    assert_no_external_resources(&html);
}

/// Backend dello stato che non risponde mai: le pagine con la dashboard
/// avviano la `Resource` di `system_status`, che per il rendering sincrono
/// resta in attesa (l'HTML contiene il segnaposto di caricamento).
fn pending_status_backend() -> yggdrasil_ui::server::StatusBackend {
    yggdrasil_ui::server::StatusBackend {
        tenant_system_status: |_| Box::pin(std::future::pending()),
        platform_system_status: || Box::pin(std::future::pending()),
    }
}

fn render_at(url: &str) -> String {
    // La `Resource` della dashboard avvia un future: serve un esecutore
    // (quindi un runtime tokio nei test che renderizzano la dashboard).
    let _ = any_spawner::Executor::init_tokio();
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    yggdrasil_ui::render_ssr(move || {
        provide_context(pending_status_backend());
        provide_context(leptos_router::location::RequestUrl::new(&url));
        yggdrasil_ui::shell(options).to_html()
    })
}

#[tokio::test]
async fn route_skeleton_renders_each_page() {
    for (url, text) in [
        ("/acme/", "Dashboard"),
        ("/acme/login", "Accedi"),
        ("/platform/", "Piattaforma"),
        ("/platform/login", "Accesso alla piattaforma"),
        ("/acme/sconosciuta", "Pagina non trovata"),
    ] {
        let html = render_at(url);
        assert!(html.contains(text), "{url}: {html}");
    }
    // `/platform/` non è letta come dashboard di un tenant `platform`: la
    // voce "Dashboard" ora c'è anche nella navigazione della piattaforma, il
    // segno della pagina del tenant è il suo logout.
    assert!(!render_at("/platform/").contains("tenant_logout"));
}

#[test]
fn forbidden_document_is_themed_without_hydration() {
    let html = yggdrasil_ui::render_ssr(|| yggdrasil_ui::forbidden_document().to_html());
    assert!(html.contains("<html"), "{html}");
    assert!(html.contains("Accesso negato"), "{html}");
    assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
    assert!(!html.contains("yggdrasil.wasm"), "{html}");
    assert_no_external_resources(&html);
}

#[test]
fn error_documents_are_themed_without_hydration() {
    for (html, text) in [
        (
            yggdrasil_ui::render_ssr(|| yggdrasil_ui::not_found_document().to_html()),
            "Pagina non trovata",
        ),
        (
            yggdrasil_ui::render_ssr(|| yggdrasil_ui::unavailable_document().to_html()),
            "Servizio non disponibile",
        ),
    ] {
        assert!(html.contains("<html"), "{html}");
        assert!(html.contains(text), "{html}");
        assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
        assert!(!html.contains("yggdrasil.wasm"), "{html}");
        assert_no_external_resources(&html);
    }
}

/// Spazio dei nomi delle icone SVG del crate `icons`: un identificatore, non
/// una risorsa da scaricare.
const SVG_NAMESPACE: &str = "xmlns=\"http://www.w3.org/2000/svg\"";

/// Nessuna risorsa esterna nell'HTML (rete chiusa).
fn assert_no_external_resources(html: &str) {
    let html = html.replace(SVG_NAMESPACE, "");
    assert!(
        !html.contains("http://") && !html.contains("https://") && !html.contains("src=\"//"),
        "risorsa esterna: {html}"
    );
}

/// Script del tema nell'`<head>`: `.dark` da `localStorage`, altrimenti da
/// `prefers-color-scheme`, prima del primo disegno.
fn assert_theme_script_in_head(html: &str) {
    let head_end = html.find("</head>").expect("</head>");
    let head = &html[..head_end];
    assert!(head.contains("<script"), "{head}");
    assert!(head.contains("localStorage"), "{head}");
    assert!(head.contains("prefers-color-scheme: dark"), "{head}");
    assert!(head.contains("\"dark\""), "{head}");
}

#[test]
fn tenant_login_page_has_the_form_of_the_server_function() {
    let html = render_at("/acme/login");
    assert!(html.contains("Nome utente"), "{html}");
    assert!(html.contains("Password"), "{html}");
    assert!(html.contains(">Accedi<"), "{html}");
    // ActionForm: POST verso la server function, funziona anche senza JS.
    assert!(html.contains("action=\"/api/tenant_login\""), "{html}");
    assert!(html.contains("method=\"post\""), "{html}");
    assert!(html.contains("name=\"tenant\""), "{html}");
    assert!(html.contains("value=\"acme\""), "{html}");
    assert!(html.contains("name=\"username\""), "{html}");
    assert!(html.contains("name=\"password\""), "{html}");
    assert!(html.contains("type=\"password\""), "{html}");
    // Componenti rust-ui (Card, Input, Button).
    assert!(html.contains("data-name=\"Card\""), "{html}");
    assert!(html.contains("data-name=\"Input\""), "{html}");
    assert!(html.contains("data-name=\"Button\""), "{html}");
    assert_theme_script_in_head(&html);
    assert_no_external_resources(&html);
}

#[test]
fn platform_login_page_has_the_form_of_the_server_function() {
    let html = render_at("/platform/login");
    assert!(html.contains("Accesso alla piattaforma"), "{html}");
    assert!(html.contains("Nome utente"), "{html}");
    assert!(html.contains(">Accedi<"), "{html}");
    assert!(html.contains("action=\"/api/platform_login\""), "{html}");
    assert!(!html.contains("name=\"tenant\""), "{html}");
    assert_theme_script_in_head(&html);
    assert_no_external_resources(&html);
}

/// Errore di una server function chiamata da un form senza JavaScript:
/// server_fn rimanda alla pagina del form con l'errore nell'URL
/// (`__path`, `__err`) e la pagina lo mostra.
#[test]
fn login_page_shows_the_error_of_a_form_post_without_javascript() {
    use leptos::server_fn::error::ServerFnUrlError;
    let error: ServerFnError =
        ServerFnError::ServerError("Nome utente o password non validi".to_string());
    let url = ServerFnUrlError::new("/api/tenant_login", error)
        .to_url("http://localhost/acme/login")
        .unwrap();
    let path = format!("{}?{}", url.path(), url.query().unwrap());
    let html = render_at(&path);
    assert!(html.contains("Nome utente o password non validi"), "{html}");
    assert!(html.contains("data-name=\"Alert\""), "{html}");
    assert!(!html.contains("error running server function"), "{html}");
}

/// Nome mostrato nel menu utente della sidebar (`<span data-name="CurrentUser">`).
fn current_user(html: &str) -> Option<&str> {
    let rest = &html[html.find("data-name=\"CurrentUser\"")?..];
    let open = rest.find('>')?;
    let close = rest.find("</span>")?;
    rest.get(open + 1..close)
}

fn render_as(url: &str, user: &str) -> String {
    let _ = any_spawner::Executor::init_tokio();
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    let user = user.to_string();
    yggdrasil_ui::render_ssr(move || {
        provide_context(pending_status_backend());
        provide_context(leptos_router::location::RequestUrl::new(&url));
        provide_context(yggdrasil_ui::server::CurrentUser { name: user });
        // Permessi messi dalla guardia: con tutti, ogni voce del tenant.
        provide_context(yggdrasil_ui::server::Permissions::all(
            yggdrasil_ui::server::AccessLevel::Scrittura,
        ));
        yggdrasil_ui::shell(options).to_html()
    })
}

#[tokio::test]
async fn tenant_shell_has_sidebar_user_theme_toggle_and_logout() {
    let html = render_as("/acme/", "mrossi");
    assert!(html.contains("data-name=\"Sidenav\""), "{html}");
    assert!(html.contains(">Dashboard<"), "{html}");
    assert!(html.contains("href=\"/acme/\""), "{html}");
    assert_eq!(current_user(&html), Some("mrossi"), "{html}");
    // Cambio del tema nel menu utente: alterna `.dark` su <html> e salva la
    // scelta.
    assert!(html.contains(">Tema scuro<"), "{html}");
    assert!(html.contains("classList.toggle"), "{html}");
    assert!(html.contains("localStorage.setItem"), "{html}");
    // Logout: form verso la server function, con il tenant.
    assert!(html.contains("action=\"/api/tenant_logout\""), "{html}");
    assert!(html.contains(">Esci<"), "{html}");
    assert_theme_script_in_head(&html);
    assert_no_external_resources(&html);
}

#[tokio::test]
async fn platform_shell_has_sidebar_user_and_logout() {
    let html = render_as("/platform/", "root");
    assert!(html.contains("data-name=\"Sidenav\""), "{html}");
    assert!(html.contains("href=\"/platform/\""), "{html}");
    // "root" compare anche negli script di idratazione: si cerca il nome
    // nella barra superiore.
    assert_eq!(current_user(&html), Some("root"), "{html}");
    assert!(html.contains("action=\"/api/platform_logout\""), "{html}");
    assert!(!html.contains("tenant_logout"), "{html}");
    assert_no_external_resources(&html);
}

// --- Shell dal blocco sidenav07 --------------------------------------------

/// Pagina `url` del tenant `acme` con i permessi `permissions` e l'utente
/// "mrossi", renderizzata con il contesto SSR condiviso di `leptos_axum`.
fn render_with(url: &str, permissions: yggdrasil_ui::server::Permissions) -> String {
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

fn all_permissions() -> yggdrasil_ui::server::Permissions {
    yggdrasil_ui::server::Permissions::all(yggdrasil_ui::server::AccessLevel::Scrittura)
}

/// Il frammento dell'elemento con `data-name="{name}"`: dal suo tag di
/// apertura alla chiusura corrispondente (`</{tag}>`), contando gli
/// annidamenti dello stesso tag.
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

#[tokio::test]
async fn shell_uses_sidenav_wrapper() {
    let html = render_with("/acme/", all_permissions());
    assert!(html.contains("data-name=\"SidenavWrapper\""), "{html}");
    assert!(html.contains("data-name=\"SidenavTrigger\""), "{html}");
    assert!(html.contains("data-name=\"SidenavInset\""), "{html}");
    // Marchio: il logo di Yggdrasil (`/brand/yggdrasil.svg`) come maschera
    // colorata con `--sidebar-primary` del tema.
    let header = element(&html, "SidenavHeader");
    assert!(header.contains("data-name=\"BrandMark\""), "{header}");
    assert!(header.contains("url(/brand/yggdrasil.svg)"), "{header}");
    assert!(header.contains("bg-sidenav-primary"), "{header}");
    // Icona della scheda del browser: lo stesso logo.
    assert!(
        html.contains("<link rel=\"icon\" type=\"image/svg+xml\" href=\"/brand/yggdrasil.svg\""),
        "{html}"
    );
    // Sidebar a tutta altezza (contenitore `fixed h-svh`), aperta: con il
    // trigger si riduce alle icone (`data-collapsible="Icon"`, vedi
    // `sidenav_collapses_to_icons`).
    assert!(html.contains("data-name=\"SidenavContainer\""), "{html}");
    let sidenav = element(&html, "Sidenav");
    assert!(sidenav.contains("data-state=\"Expanded\""), "{sidenav}");
    assert!(sidenav.contains("data-collapsible=\"\""), "{sidenav}");
    assert!(html.contains("h-svh"), "{html}");
    // Icone del crate `icons` nelle voci e nel trigger.
    assert!(html.contains("data-name=\"LayoutDashboard\""), "{html}");
    assert!(html.contains("data-name=\"PanelLeft\""), "{html}");
    // Niente più menu scritto a mano.
    assert!(!html.contains("data-name=\"MobileNav\""), "{html}");
    assert!(!html.contains("<details"), "{html}");
}

/// Ridotta (`default_open=false`, come dopo un clic sul trigger) la sidebar
/// collassabile a icone dichiara `data-collapsible="Icon"` e non sparisce:
/// le classes `group-data-[collapsible=Icon]` dei componenti la stringono
/// alla colonna delle icone.
#[test]
fn sidenav_collapses_to_icons() {
    use yggdrasil_ui::components::ui::sidenav::{
        Sidenav, SidenavCollapsible, SidenavContent, SidenavWrapper,
    };
    let html = yggdrasil_ui::render_ssr(|| {
        provide_context(leptos_router::location::RequestUrl::new("/acme/"));
        view! {
            <leptos_router::components::Router>
                <SidenavWrapper default_open=false>
                    <Sidenav data_collapsible=SidenavCollapsible::Icon>
                        <SidenavContent>"voci"</SidenavContent>
                    </Sidenav>
                </SidenavWrapper>
            </leptos_router::components::Router>
        }
        .to_html()
    });
    let sidenav = element(&html, "Sidenav");
    assert!(sidenav.contains("data-state=\"Collapsed\""), "{sidenav}");
    assert!(sidenav.contains("data-collapsible=\"Icon\""), "{sidenav}");
    let aside_tag = &sidenav[..sidenav.find('>').unwrap()];
    assert!(
        !aside_tag.contains("data-[state=Collapsed]:hidden"),
        "{aside_tag}"
    );
}

/// Testi dei `SidenavGroupLabel` della sidebar (la prima, non lo Sheet).
fn group_labels(html: &str) -> Vec<String> {
    let sidenav = element(html, "Sidenav");
    let mut labels = Vec::new();
    let mut rest = sidenav;
    while let Some(at) = rest.find("data-name=\"SidenavGroupLabel\"") {
        let after = &rest[at..];
        let open = after.find('>').unwrap() + 1;
        let close = after.find("</div>").unwrap();
        labels.push(after[open..close].replace("<!>", "").trim().to_string());
        rest = &after[close..];
    }
    labels
}

#[tokio::test]
async fn nav_groups_follow_permissions() {
    use yggdrasil_ui::server::{AccessLevel, Permissions};
    let only_status = Permissions {
        stato: AccessLevel::Lettura,
        ..Permissions::default()
    };
    let html = render_with("/acme/", only_status);
    assert_eq!(
        group_labels(&html),
        vec!["Panoramica", "Personale"],
        "{html}"
    );
    let html = render_with("/acme/", all_permissions());
    assert_eq!(
        group_labels(&html),
        vec![
            "Panoramica",
            "Telefonia",
            "Sistema",
            "Automazioni",
            "Utenti e ruoli",
            "Personale"
        ],
        "{html}"
    );
}

/// Il gruppo «Personale» è in fondo per ogni sessione del tenant, anche
/// senza alcun ruolo: è l'unico che un utente senza permessi vede.
#[tokio::test]
async fn personal_group_is_for_every_session() {
    let none = yggdrasil_ui::server::Permissions::default();
    let html = render_with("/acme/admin/me/contacts", none);
    assert_eq!(group_labels(&html), vec!["Personale"], "{html}");
    let sidenav = element(&html, "Sidenav");
    assert!(
        sidenav.contains("href=\"/acme/admin/me/contacts\""),
        "{sidenav}"
    );
    assert!(sidenav.contains("I miei contatti"), "{sidenav}");
    assert!(sidenav.contains("I miei token"), "{sidenav}");
    assert_eq!(
        sidenav.matches("data-name=\"SidenavLink\"").count(),
        2,
        "{sidenav}"
    );
    // La voce è quella della pagina: attiva, e nel breadcrumb.
    assert_eq!(
        breadcrumb(&html),
        vec!["Personale", "I miei contatti"],
        "{html}"
    );
    let html = render_with("/acme/", all_permissions());
    let sidenav = element(&html, "Sidenav");
    assert!(
        sidenav.contains("href=\"/acme/admin/me/contacts\""),
        "{sidenav}"
    );
}

#[tokio::test]
async fn shell_without_permissions_renders() {
    let html = render_with(
        "/acme/admin/extensions",
        yggdrasil_ui::server::Permissions::default(),
    );
    assert!(html.contains("Yggdrasil PBX"), "{html}");
    // Senza permessi resta solo il gruppo «Personale».
    assert_eq!(group_labels(&html), vec!["Personale"], "{html}");
    // Nessun percorso del pannello fuori da «I miei contatti».
    assert_eq!(
        html.matches("/acme/admin/").count(),
        html.matches("/acme/admin/me/").count(),
        "{html}"
    );
}

#[tokio::test]
async fn mobile_sheet_contains_nav() {
    let html = render_with("/acme/", all_permissions());
    let sheet = element(&html, "SheetContent");
    assert!(sheet.contains(">Interni<"), "{sheet}");
    assert!(sheet.contains("data-name=\"SidenavLink\""), "{sheet}");
    // Lo Sheet si apre da sinistra con il suo trigger, solo sotto `md`.
    assert!(sheet.contains("data-direction=\"Left\""), "{sheet}");
    assert!(html.contains("data-sheet-trigger="), "{html}");
}

#[tokio::test]
async fn user_menu_in_footer() {
    let html = render_with("/acme/", all_permissions());
    let footer = element(&html, "SidenavFooter");
    assert!(footer.contains("data-name=\"DropdownMenu\""), "{footer}");
    assert_eq!(current_user(footer), Some("mrossi"), "{footer}");
    assert!(footer.contains(">Esci<"), "{footer}");
    assert!(footer.contains("action=\"/api/tenant_logout\""), "{footer}");
    assert!(footer.contains("name=\"tenant\""), "{footer}");
    assert!(footer.contains("value=\"acme\""), "{footer}");
    assert!(footer.contains("yggdrasil-tema"), "{footer}");
}

/// Il menu utente chiuso non occupa spazio (`data-[state=closed]:hidden`):
/// nello Sheet, il cui `translate` fa da riferimento al `fixed` del menu, il
/// contenuto chiuso sotto il trigger allungava lo Sheet di ~240 px, e il
/// menu misurato a metà della sua animazione di apertura (`scale-95`)
/// copriva il trigger. Vale per entrambe le copie (sidebar e Sheet).
#[tokio::test]
async fn closed_user_menu_takes_no_space() {
    let html = render_with("/acme/", all_permissions());
    let marker = "data-name=\"DropdownMenuContent\"";
    let mut tags = Vec::new();
    let mut rest = html.as_str();
    while let Some(at) = rest.find(marker) {
        let start = rest[..at].rfind('<').expect("<");
        let end = at + rest[at..].find('>').expect(">");
        tags.push(&rest[start..=end]);
        rest = &rest[end..];
    }
    assert_eq!(tags.len(), 2, "{html}");
    for tag in tags {
        assert!(tag.contains("data-[state=closed]:hidden"), "{tag}");
    }
}

/// Voci del `Breadcrumb` (testo di ogni `<li>` non separatore).
fn breadcrumb(html: &str) -> Vec<String> {
    let nav = element(html, "Breadcrumb");
    let mut items = Vec::new();
    let mut rest = nav;
    while let Some(at) = rest.find("<li") {
        let after = &rest[at..];
        let close = after.find("</li>").unwrap();
        let item = &after[..close];
        if !item.contains("role=\"presentation\"") {
            let mut text = String::new();
            let mut inside = false;
            for c in item.chars() {
                match c {
                    '<' => inside = true,
                    '>' => inside = false,
                    c if !inside => text.push(c),
                    _ => {}
                }
            }
            items.push(text.trim().to_string());
        }
        rest = &after[close..];
    }
    items
}

#[tokio::test]
async fn breadcrumb_for_child_page() {
    let html = render_with("/acme/admin/extensions/new", all_permissions());
    assert_eq!(
        breadcrumb(&html),
        vec!["Telefonia", "Interni", "Nuovo"],
        "{html}"
    );
    let html = render_with("/acme/admin/extensions/100", all_permissions());
    assert_eq!(
        breadcrumb(&html),
        vec!["Telefonia", "Interni", "Modifica"],
        "{html}"
    );
    let html = render_with("/acme/", all_permissions());
    assert_eq!(breadcrumb(&html), vec!["Panoramica", "Dashboard"], "{html}");
}

/// Contenuto a tutta larghezza con padding compatto e barra superiore
/// bassa: l'utente vuole lo spazio dello schermo usato (nessun contenitore
/// centrato a larghezza massima).
#[tokio::test]
async fn content_uses_the_full_width() {
    let html = render_with("/acme/", all_permissions());
    let main = &html[html.find("<main").expect("<main")..];
    let tag = &main[..main.find('>').unwrap()];
    assert!(!tag.contains("max-w-"), "{tag}");
    assert!(!tag.contains("mx-auto"), "{tag}");
    assert!(tag.contains("p-3") && tag.contains("md:p-4"), "{tag}");
    let header = &html[html.find("<header").expect("<header")..];
    let tag = &header[..header.find('>').unwrap()];
    assert!(tag.contains("h-12"), "{tag}");
    // Intestazione della pagina compatta.
    assert!(html.contains("<h1 class=\"text-xl"), "{html}");
}

/// Le pagine d'errore servite dal server sono documenti statici con lo
/// stesso guscio visivo (head con CSS e script del tema, componenti
/// rust-ui), senza idratazione.
#[test]
fn error_documents_use_the_theme_and_rust_ui_components() {
    for (html, text) in [
        (
            yggdrasil_ui::render_ssr(|| yggdrasil_ui::forbidden_document().to_html()),
            "Accesso negato",
        ),
        (
            yggdrasil_ui::render_ssr(|| yggdrasil_ui::not_found_document().to_html()),
            "Pagina non trovata",
        ),
        (
            yggdrasil_ui::render_ssr(|| yggdrasil_ui::unavailable_document().to_html()),
            "Servizio non disponibile",
        ),
    ] {
        assert!(html.contains(text), "{html}");
        assert!(html.contains("data-name=\"Empty\""), "{html}");
        assert_theme_script_in_head(&html);
        assert!(!html.contains("yggdrasil.wasm"), "{html}");
        assert_no_external_resources(&html);
    }
}

/// Un link con `__path`/`__err` forgiati non fa comparire nella pagina un
/// testo scelto da chi l'ha costruito: si mostrano solo i messaggi noti,
/// tutto il resto diventa il messaggio generico.
#[test]
fn login_page_ignores_forged_error_messages() {
    use leptos::server_fn::error::ServerFnUrlError;
    let forged = "Account sospeso: chiama subito il 555 0100";
    for page in ["/acme/login", "/platform/login"] {
        let function = if page == "/acme/login" {
            "/api/tenant_login"
        } else {
            "/api/platform_login"
        };
        let error: ServerFnError = ServerFnError::ServerError(forged.to_string());
        let url = ServerFnUrlError::new(function, error)
            .to_url(&format!("http://localhost{page}"))
            .unwrap();
        let html = render_at(&format!("{}?{}", url.path(), url.query().unwrap()));
        assert!(!html.contains("555 0100"), "{page}: {html}");
        assert!(html.contains("data-name=\"Alert\""), "{page}: {html}");
        assert!(
            html.contains("Servizio non disponibile, riprovare"),
            "{page}: {html}"
        );
    }
}

// --- Dashboard (Task 6) ---------------------------------------------------

use yggdrasil_ui::pages::dashboard::{StatusView, format_restart};
use yggdrasil_ui::server::{AsteriskState, AsteriskStatus, SystemStatus};

/// 2026-10-16 14:03:00 UTC (`date -u -d "2026-10-16 14:03:00" +%s`).
const RESTART_AT: i64 = 1_792_159_380;

fn status(
    state: AsteriskState,
    health: Option<bool>,
    restart: Option<i64>,
    mongo_ok: bool,
) -> SystemStatus {
    SystemStatus {
        asterisk: AsteriskStatus {
            state,
            restarts: if restart.is_some() { 2 } else { 0 },
            last_restart_unix: restart,
            last_health_ok: health,
            reloads: 0,
            last_reload: None,
            last_regeneration: None,
        },
        mongo_ok,
    }
}

fn render_status(status: SystemStatus) -> String {
    yggdrasil_ui::render_ssr(move || view! { <StatusView status=status /> }.to_html())
}

#[test]
fn dashboard_shows_a_running_asterisk_and_a_reachable_mongo() {
    let html = render_status(status(
        AsteriskState::Running,
        Some(true),
        Some(RESTART_AT),
        true,
    ));
    assert!(html.contains(">Asterisk<"), "{html}");
    assert!(html.contains(">In esecuzione<"), "{html}");
    assert!(html.contains(">MongoDB<"), "{html}");
    assert!(html.contains(">Raggiungibile<"), "{html}");
    assert!(!html.contains("Non raggiungibile"), "{html}");
    assert!(html.contains("16 ottobre 2026, 14:03 UTC"), "{html}");
    // Esito dell'health check, solo con Asterisk in esecuzione.
    assert!(html.contains("Verifica ARI"), "{html}");
    assert!(html.contains(">Superato<"), "{html}");
    assert!(html.contains("data-name=\"Card\""), "{html}");
    // Dettagli con `DetailItem` del kit, come le altre schede di sola lettura.
    assert_eq!(
        html.matches("data-name=\"DetailItem\"").count(),
        3,
        "{html}"
    );
}

#[test]
fn dashboard_shows_the_label_of_every_asterisk_state() {
    for (state, text) in [
        (AsteriskState::Installing, ">In installazione<"),
        (AsteriskState::Starting, ">In avvio<"),
        (AsteriskState::Running, ">In esecuzione<"),
        (AsteriskState::Restarting, ">In riavvio<"),
        (AsteriskState::StoppedByOperator, ">Fermato dall'operatore<"),
        (AsteriskState::Stopped, ">Fermo<"),
    ] {
        let html = render_status(status(state.clone(), None, None, true));
        assert!(html.contains(text), "{state:?}: {html}");
    }
}

#[test]
fn dashboard_shows_an_unreachable_mongo() {
    let html = render_status(status(AsteriskState::Running, Some(true), None, false));
    assert!(html.contains(">Non raggiungibile<"), "{html}");
    assert!(!html.contains(">Raggiungibile<"), "{html}");
}

/// `last_health_ok` resta quello del processo precedente dopo un riavvio:
/// fuori da `Running` l'esito non si mostra, né positivo né negativo.
#[test]
fn dashboard_hides_the_health_check_unless_asterisk_is_running() {
    for health in [Some(true), Some(false)] {
        for state in [
            AsteriskState::Installing,
            AsteriskState::Starting,
            AsteriskState::Restarting,
            AsteriskState::StoppedByOperator,
            AsteriskState::Stopped,
        ] {
            let html = render_status(status(state.clone(), health, Some(RESTART_AT), true));
            assert!(!html.contains("Verifica ARI"), "{state:?}: {html}");
            assert!(!html.contains("Superato"), "{state:?}: {html}");
            assert!(!html.contains("Non superato"), "{state:?}: {html}");
        }
    }
    let html = render_status(status(AsteriskState::Running, Some(false), None, true));
    assert!(html.contains(">Non superato<"), "{html}");
    let html = render_status(status(AsteriskState::Running, None, None, true));
    assert!(html.contains(">Non ancora eseguito<"), "{html}");
}

#[test]
fn dashboard_says_when_asterisk_was_never_restarted() {
    let html = render_status(status(AsteriskState::Running, None, None, true));
    assert!(html.contains("Mai riavviato"), "{html}");
}

#[test]
fn restart_dates_are_readable_italian_in_utc() {
    assert_eq!(format_restart(0), "1 gennaio 1970, 00:00 UTC");
    assert_eq!(format_restart(RESTART_AT), "16 ottobre 2026, 14:03 UTC");
    // 2000-02-29 23:59:00 UTC: anno bisestile.
    assert_eq!(format_restart(951_868_740), "29 febbraio 2000, 23:59 UTC");
    // Prima del 1970.
    assert_eq!(format_restart(-1), "31 dicembre 1969, 23:59 UTC");
}

/// Il polling si ferma solo per gli errori che ripetere non risolve.
#[test]
fn only_session_errors_stop_the_polling() {
    use yggdrasil_ui::pages::dashboard::is_session_error;
    use yggdrasil_ui::server::{
        ACCESS_DENIED, INVALID_CREDENTIALS, SERVICE_UNAVAILABLE, SESSION_MISSING,
    };
    let error = |message: &str| ServerFnError::ServerError(message.to_string());
    assert!(is_session_error(&error(SESSION_MISSING)));
    assert!(is_session_error(&error(ACCESS_DENIED)));
    assert!(!is_session_error(&error(SERVICE_UNAVAILABLE)));
    assert!(!is_session_error(&error(INVALID_CREDENTIALS)));
    assert!(!is_session_error(&ServerFnError::Request(
        "rete".to_string()
    )));
}

/// Pagina `/setup` con il passo `step` nel contesto (come lo mette il server).
fn render_setup(url: &str, step: Option<yggdrasil_ui::server::SetupStep>) -> String {
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    yggdrasil_ui::render_ssr(move || {
        if let Some(step) = step {
            provide_context(step);
        }
        provide_context(leptos_router::location::RequestUrl::new(&url));
        yggdrasil_ui::shell(options).to_html()
    })
}

#[test]
fn setup_page_shows_the_form_of_the_current_step() {
    use yggdrasil_ui::server::SetupStep;
    for (step, function, fields, absent) in [
        (
            SetupStep::PlatformAdmin,
            "/setup/api/setup_create_platform_admin",
            &["display_name", "username", "email", "password"][..],
            "tenant_slug",
        ),
        (
            SetupStep::Tenant,
            "/setup/api/setup_create_tenant",
            &[
                "tenant_slug",
                "tenant_name",
                "display_name",
                "username",
                "email",
                "password",
            ][..],
            "setup_create_platform_admin",
        ),
        (
            SetupStep::Config,
            "/setup/api/setup_save_config",
            &[][..],
            "name=\"password\"",
        ),
    ] {
        let html = render_setup("/setup", Some(step));
        assert!(
            html.contains(&format!("action=\"{function}\"")),
            "{step:?}: {html}"
        );
        assert!(html.contains("method=\"post\""), "{step:?}");
        for field in fields {
            assert!(
                html.contains(&format!("name=\"{field}\"")),
                "{step:?} {field}"
            );
        }
        assert!(!html.contains(absent), "{step:?}: {html}");
        assert!(html.contains("data-name=\"Card\""), "{step:?}");
        assert!(html.contains("yggdrasil-tema"), "{step:?}");
        assert_no_external_resources(&html);
    }
    let html = render_setup("/setup", Some(SetupStep::PlatformAdmin));
    assert!(html.contains("Passo 1 di 3"), "{html}");
    assert!(html.contains("Genera password casuale"), "{html}");
    // Password generata con il generatore crittografico del browser, mai
    // con `Math.random()` (non crittografico).
    assert!(html.contains("crypto.getRandomValues"), "{html}");
    assert!(!html.contains("Math.random"), "{html}");
}

/// Messaggio finale del passo 3 dall'URL (`esito`) dopo un form senza
/// JavaScript; un valore sconosciuto non mostra nulla.
#[test]
fn setup_page_shows_the_final_message_from_the_url() {
    use yggdrasil_ui::server::{SETUP_DONE_MANUAL, SETUP_DONE_RESTART, SetupStep};
    let html = render_setup("/setup?esito=riavvio", Some(SetupStep::Config));
    assert!(html.contains(SETUP_DONE_RESTART), "{html}");
    let html = render_setup("/setup?esito=manuale", Some(SetupStep::Config));
    assert!(html.contains("aggiorna manualmente in MongoDB"), "{html}");
    assert!(SETUP_DONE_MANUAL.contains("aggiorna manualmente"));
    let html = render_setup("/setup?esito=altro", Some(SetupStep::Config));
    assert!(!html.contains("Setup completato"), "{html}");
}

/// URL con l'errore di una server function del wizard, come lo costruisce il
/// server per un form senza JavaScript.
fn setup_error_url(function: &str, message: &str) -> String {
    let error: leptos::prelude::ServerFnError =
        leptos::prelude::ServerFnError::ServerError(message.to_string());
    let url = leptos::server_fn::error::ServerFnUrlError::new(function, error)
        .to_url("http://localhost/setup")
        .unwrap();
    format!("/setup?{}", url.query().unwrap())
}

/// Errori del wizard: i messaggi dei passi sono nell'allowlist e compaiono
/// sia per il passo mostrato sia per un passo precedente (già completato);
/// un testo forgiato diventa il messaggio generico.
#[test]
fn setup_page_shows_only_known_wizard_errors() {
    use yggdrasil_ui::server::{
        INVALID_TENANT_SLUG, KNOWN_ERROR_MESSAGES, STEP_COMPLETED, SetupStep, TENANT_EXISTS,
        USERNAME_TAKEN, WEAK_PASSWORD,
    };
    for message in [
        STEP_COMPLETED,
        USERNAME_TAKEN,
        WEAK_PASSWORD,
        INVALID_TENANT_SLUG,
        TENANT_EXISTS,
    ] {
        assert!(KNOWN_ERROR_MESSAGES.contains(&message), "{message}");
    }

    let html = render_setup(
        &setup_error_url("/setup/api/setup_create_tenant", INVALID_TENANT_SLUG),
        Some(SetupStep::Tenant),
    );
    assert!(html.contains(INVALID_TENANT_SLUG), "{html}");

    let html = render_setup(
        &setup_error_url("/setup/api/setup_create_platform_admin", STEP_COMPLETED),
        Some(SetupStep::Tenant),
    );
    assert!(html.contains(STEP_COMPLETED), "{html}");
    assert!(html.contains("role=\"alert\""), "{html}");

    let forged = "Account sospeso: chiama subito il 555 0100";
    for function in [
        "/setup/api/setup_create_tenant",
        "/setup/api/setup_create_platform_admin",
    ] {
        let html = render_setup(&setup_error_url(function, forged), Some(SetupStep::Tenant));
        assert!(!html.contains("555 0100"), "{function}: {html}");
        assert!(
            html.contains("Servizio non disponibile, riprovare"),
            "{function}: {html}"
        );
    }
}

// --- Impostazioni del registro (il registro è in tests/cdr_page.rs) -----------

mod cdr_pages {
    use leptos::prelude::*;
    use yggdrasil_ui::pages::settings::{DefaultViewCard, SettingsCard};
    use yggdrasil_ui::server::{PathViewChoice, TenantSettingsForm};

    #[test]
    fn settings_page_shows_defaults() {
        let _ = any_spawner::Executor::init_tokio();
        let settings = TenantSettingsForm {
            retention_months: 24,
            mask_external_names: true,
            default_country: "IT".to_string(),
            countries: vec![
                ("FR".to_string(), "Francia".to_string()),
                ("IT".to_string(), "Italia".to_string()),
            ],
        };
        let html = yggdrasil_ui::render_ssr(move || {
            view! { <SettingsCard settings=settings tenant="acme".to_string() can_write=true /> }
                .to_html()
        });
        for text in [
            "Conservazione",
            "value=\"24\"",
            "Italia",
            "Francia",
            "name=\"mask_external_names\"",
            "Paese predefinito",
        ] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert!(html.contains("selected"), "{html}");
        let read_only = yggdrasil_ui::render_ssr(|| {
            view! {
                <SettingsCard
                    settings=TenantSettingsForm {
                        retention_months: 12,
                        mask_external_names: false,
                        default_country: "IT".to_string(),
                        countries: vec![("IT".to_string(), "Italia".to_string())],
                    }
                    tenant="acme".to_string()
                    can_write=false
                />
            }
            .to_html()
        });
        assert!(!read_only.contains("Salva"), "{read_only}");
        assert!(read_only.contains("sola lettura"), "{read_only}");
    }

    /// Impostazioni con i componenti del registro: `Field` per la
    /// conservazione, `Switch` per la censura del nome, `SelectNative` per
    /// la vista del percorso predefinita (scheda a parte, propria azione).
    #[test]
    fn settings_has_default_path_view() {
        let _ = any_spawner::Executor::init_tokio();
        let settings = TenantSettingsForm {
            retention_months: 3,
            mask_external_names: true,
            default_country: "IT".to_string(),
            countries: vec![("IT".to_string(), "Italia".to_string())],
        };
        let html = yggdrasil_ui::render_ssr(move || {
            view! {
                <SettingsCard settings=settings tenant="acme".to_string() can_write=true />
                <DefaultViewCard
                    tenant="acme".to_string()
                    tenant_default=PathViewChoice::Table
                    can_write=true
                />
            }
            .to_html()
        });
        for text in [
            "data-name=\"Field\"",
            "data-name=\"Switch\"",
            "data-name=\"SelectNativeRoot\"",
            "Vista del percorso predefinita",
            "name=\"view\"",
            "value=\"Timeline\"",
            "Linea del tempo",
            "Tabella",
            "data-name=\"Card\"",
        ] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert!(html.contains("value=\"Table\" selected"), "{html}");
        assert!(!html.contains("type=\"checkbox\""), "{html}");

        let read_only = yggdrasil_ui::render_ssr(|| {
            view! {
                <DefaultViewCard
                    tenant="acme".to_string()
                    tenant_default=PathViewChoice::Timeline
                    can_write=false
                />
            }
            .to_html()
        });
        assert!(
            read_only.contains("Vista del percorso predefinita"),
            "{read_only}"
        );
        assert!(read_only.contains("Linea del tempo"), "{read_only}");
        assert!(!read_only.contains("<select"), "{read_only}");
        assert!(!read_only.contains("Salva"), "{read_only}");
    }
}

/// Le utilità `dark:` dei componenti seguono la classe `.dark` su `<html>`
/// (quella che il cambio tema alterna), non la preferenza del sistema: senza
/// la variante, Tailwind 4 le lega a `prefers-color-scheme` e il menu utente
/// mostrerebbe "Tema scuro" anche nel tema scuro scelto a mano.
#[test]
fn dark_utilities_follow_the_theme_class() {
    let css = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/style/main.css"))
        .expect("style/main.css");
    assert!(
        css.contains("@custom-variant dark (&:where(.dark, .dark *));"),
        "variante dark mancante"
    );
}

/// Le barre di scorrimento seguono il tema scelto, non quello del sistema:
/// `color-scheme` in `:root` e in `.dark` (barre native del colore giusto
/// anche dove i browser ignorano `scrollbar-color`), barra sottile coi colori
/// del tema ovunque, e `scrollbar__on_hover` del menu laterale (`sidenav`)
/// definita: senza, la barra del menu restava chiara nel tema scuro.
#[test]
fn scrollbars_follow_the_theme() {
    let css = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/style/main.css"))
        .expect("style/main.css");
    assert!(
        css.contains("color-scheme: light;"),
        "color-scheme chiaro mancante"
    );
    assert!(
        css.contains("color-scheme: dark;"),
        "color-scheme scuro mancante"
    );
    assert!(
        css.contains("scrollbar-color: var(--scrollbar-thumb) transparent;"),
        "colore della barra mancante"
    );
    assert_eq!(
        css.matches("--scrollbar-thumb: ").count(),
        2,
        "--scrollbar-thumb: serve un valore in :root e uno in .dark"
    );
    assert!(
        css.contains(".scrollbar__on_hover"),
        "scrollbar__on_hover non definita"
    );
    let sidenav = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/components/ui/sidenav.rs"
    ))
    .expect("sidenav.rs");
    assert!(sidenav.contains("\"scrollbar__on_hover\""), "{sidenav}");
}

/// I Badge Success, Warning e Info di rust-ui usano `bg-*-light` e
/// `text-*-dark`: senza i token nei due temi restano testo senza fondo
/// (per esempio «Tagliata» e «Ricerca» nella card «Rubrica» del telefono).
#[test]
fn badge_status_colors_are_defined_in_both_themes() {
    let css = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/style/main.css"))
        .expect("style/main.css");
    for status in ["success", "warning", "info"] {
        for shade in ["light", "dark"] {
            let token = format!("--{status}-{shade}");
            assert!(
                css.contains(&format!("--color-{status}-{shade}: var({token});")),
                "{token}: manca nel @theme"
            );
            assert_eq!(
                css.matches(&format!("{token}: oklch(")).count(),
                2,
                "{token}: serve un valore in :root e uno in .dark"
            );
        }
    }
}

/// Login dal blocco login03 del registro: campi `Field` con etichetta,
/// `Card`, `ThemeToggle` del registro, marchio con l'icona albero.
#[test]
fn login_uses_field_and_card() {
    for (page, scope) in [
        ("/acme/login", "Tenant acme"),
        ("/platform/login", "piattaforma"),
    ] {
        let html = render_at(page);
        assert!(
            html.matches("data-name=\"Field\"").count() >= 2,
            "{page}: {html}"
        );
        assert!(html.contains("data-name=\"Card\""), "{page}: {html}");
        assert!(html.contains("theme__toggle_transition"), "{page}: {html}");
        assert!(html.contains("Accedi"), "{page}: {html}");
        assert!(html.contains(scope), "{page}: {html}");
        // Il logo di Yggdrasil sopra la card.
        assert!(html.contains("data-name=\"BrandMark\""), "{page}: {html}");
        assert!(html.contains("url(/brand/yggdrasil.svg)"), "{page}: {html}");
    }
}

/// Le pagine d'errore usano `Empty` con icona, titolo, descrizione e un
/// pulsante verso la pagina iniziale.
#[test]
fn error_documents_use_empty() {
    for html in [
        yggdrasil_ui::render_ssr(|| yggdrasil_ui::forbidden_document().to_html()),
        yggdrasil_ui::render_ssr(|| yggdrasil_ui::not_found_document().to_html()),
        yggdrasil_ui::render_ssr(|| yggdrasil_ui::unavailable_document().to_html()),
    ] {
        assert!(html.contains("data-name=\"Empty\""), "{html}");
        assert!(html.contains("data-name=\"EmptyMedia\""), "{html}");
        assert!(html.contains("href=\"/\""), "{html}");
    }
}
