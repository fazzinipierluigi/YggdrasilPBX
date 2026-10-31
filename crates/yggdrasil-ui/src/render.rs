//! Rendering sul server fuori da una richiesta HTTP (documenti d'errore e
//! test), con lo stesso contesto di `leptos_axum`.

use hydration_context::SsrSharedContext;
use leptos::prelude::*;
use std::sync::Arc;

/// Esegue `render` (che produce l'HTML, di solito con `to_html()`) in un
/// proprietario radice con il contesto condiviso SSR, come fa `leptos_axum`
/// per ogni richiesta. Con quel contesto `is_server()` è vero e le API del
/// browser (per esempio `window_event_listener` di `SidenavWrapper`) non
/// fanno nulla; senza, chiamerebbero wasm-bindgen fuori da wasm32 e il
/// processo andrebbe in panic.
pub fn render_ssr(render: impl FnOnce() -> String) -> String {
    Owner::new_root(Some(Arc::new(SsrSharedContext::new()))).with(render)
}
