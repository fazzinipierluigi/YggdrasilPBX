use leptos::prelude::*;

#[test]
fn shell_renders_themed_document() {
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let html = Owner::new().with(|| yggdrasil_ui::shell(options).to_html());
    assert!(html.contains("<html"), "{html}");
    assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
    assert!(html.contains("Yggdrasil PBX"), "{html}");
    assert!(
        !html.contains("http://") && !html.contains("https://"),
        "risorsa esterna: {html}"
    );
}
