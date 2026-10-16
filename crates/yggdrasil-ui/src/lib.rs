//! UI web di Yggdrasil PBX (Leptos: SSR nel binario `yggdrasil`, idratazione
//! nel browser con il WASM costruito da cargo-leptos).

pub mod app;
pub use app::{App, forbidden_document, not_found_document, shell, unavailable_document};

/// Punto d'ingresso del WASM: idrata il documento prodotto dall'SSR.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    leptos::mount::hydrate_body(App);
}
