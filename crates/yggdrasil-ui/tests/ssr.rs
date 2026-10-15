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
