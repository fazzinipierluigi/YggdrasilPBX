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
