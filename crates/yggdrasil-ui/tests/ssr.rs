use leptos::prelude::*;

#[test]
fn shell_renders_themed_document() {
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    // Nel server `RequestUrl` lo fornisce leptos_axum a ogni richiesta; qui la
    // shell è renderizzata fuori da una richiesta e il contesto va dato a mano.
    let html = Owner::new().with(|| {
        provide_context(leptos_router::location::RequestUrl::new("/"));
        yggdrasil_ui::shell(options).to_html()
    });
    assert!(html.contains("<html"), "{html}");
    assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
    assert!(html.contains("Yggdrasil PBX"), "{html}");
    assert!(
        !html.contains("http://") && !html.contains("https://"),
        "risorsa esterna: {html}"
    );
}

fn render_at(url: &str) -> String {
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    Owner::new().with(move || {
        provide_context(leptos_router::location::RequestUrl::new(&url));
        yggdrasil_ui::shell(options).to_html()
    })
}

#[test]
fn route_skeleton_renders_each_page() {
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
    // `/platform/` non è letta come dashboard di un tenant `platform`.
    assert!(!render_at("/platform/").contains(">Dashboard<"));
}

#[test]
fn forbidden_document_is_themed_without_hydration() {
    let html = Owner::new().with(|| yggdrasil_ui::forbidden_document().to_html());
    assert!(html.contains("<html"), "{html}");
    assert!(html.contains("Accesso negato"), "{html}");
    assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
    assert!(!html.contains("yggdrasil.wasm"), "{html}");
    assert!(
        !html.contains("http://") && !html.contains("https://"),
        "risorsa esterna: {html}"
    );
}

#[test]
fn error_documents_are_themed_without_hydration() {
    for (html, text) in [
        (
            Owner::new().with(|| yggdrasil_ui::not_found_document().to_html()),
            "Pagina non trovata",
        ),
        (
            Owner::new().with(|| yggdrasil_ui::unavailable_document().to_html()),
            "Servizio non disponibile",
        ),
    ] {
        assert!(html.contains("<html"), "{html}");
        assert!(html.contains(text), "{html}");
        assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
        assert!(!html.contains("yggdrasil.wasm"), "{html}");
        assert!(
            !html.contains("http://") && !html.contains("https://"),
            "risorsa esterna: {html}"
        );
    }
}

/// Nessuna risorsa esterna nell'HTML (rete chiusa).
fn assert_no_external_resources(html: &str) {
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

/// Nome mostrato nella barra superiore (`<span data-name="CurrentUser">`).
fn current_user(html: &str) -> Option<&str> {
    let rest = &html[html.find("data-name=\"CurrentUser\"")?..];
    let open = rest.find('>')?;
    let close = rest.find("</span>")?;
    rest.get(open + 1..close)
}

fn render_as(url: &str, user: &str) -> String {
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    let user = user.to_string();
    Owner::new().with(move || {
        provide_context(leptos_router::location::RequestUrl::new(&url));
        provide_context(yggdrasil_ui::server::CurrentUser { name: user });
        yggdrasil_ui::shell(options).to_html()
    })
}

#[test]
fn tenant_shell_has_sidebar_user_theme_toggle_and_logout() {
    let html = render_as("/acme/", "mrossi");
    assert!(html.contains("data-name=\"Sidenav\""), "{html}");
    assert!(html.contains(">Dashboard<"), "{html}");
    assert!(html.contains("href=\"/acme/\""), "{html}");
    assert_eq!(current_user(&html), Some("mrossi"), "{html}");
    // Interruttore del tema: alterna `.dark` su <html> e salva la scelta.
    assert!(html.contains("aria-label=\"Cambia tema\""), "{html}");
    assert!(html.contains("classList.toggle"), "{html}");
    assert!(html.contains("localStorage.setItem"), "{html}");
    // Logout: form verso la server function, con il tenant.
    assert!(html.contains("action=\"/api/tenant_logout\""), "{html}");
    assert!(html.contains(">Esci<"), "{html}");
    assert_theme_script_in_head(&html);
    assert_no_external_resources(&html);
}

#[test]
fn platform_shell_has_sidebar_user_and_logout() {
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

/// Le pagine d'errore servite dal server sono documenti statici con lo
/// stesso guscio visivo (head con CSS e script del tema, componenti
/// rust-ui), senza idratazione.
#[test]
fn error_documents_use_the_theme_and_rust_ui_components() {
    for (html, text) in [
        (
            Owner::new().with(|| yggdrasil_ui::forbidden_document().to_html()),
            "Accesso negato",
        ),
        (
            Owner::new().with(|| yggdrasil_ui::not_found_document().to_html()),
            "Pagina non trovata",
        ),
        (
            Owner::new().with(|| yggdrasil_ui::unavailable_document().to_html()),
            "Servizio non disponibile",
        ),
    ] {
        assert!(html.contains(text), "{html}");
        assert!(html.contains("data-name=\"Card\""), "{html}");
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
