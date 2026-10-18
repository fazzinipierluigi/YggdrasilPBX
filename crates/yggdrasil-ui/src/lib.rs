//! UI web di Yggdrasil PBX (Leptos: SSR nel binario `yggdrasil`, idratazione
//! nel browser con il WASM costruito da cargo-leptos).

pub mod app;
/// Componenti rust-ui copiati dal registro (`ui add`): sorgente generato, non
/// modificato a mano né formattato, così resta uguale byte per byte a quello
/// del registro.
#[rustfmt::skip]
pub mod components;
pub mod layout;
pub mod pages;
pub mod server;
pub mod theme_toggle;

pub use app::{App, shell};
pub use pages::errors::{forbidden_document, not_found_document, unavailable_document};

/// Punto d'ingresso del WASM: idrata il documento prodotto dall'SSR.
///
/// Prima dell'idratazione registra il redirect delle server function (login
/// e logout) come navigazione completa del browser, non come navigazione nel
/// client: così la pagina di destinazione passa dalla guardia del server.
/// L'hook si registra una sola volta e il primo vince, quindi deve precedere
/// il `Router`, che altrimenti registrerebbe il proprio.
///
/// Registra anche `window.ScrollLock`, che gli script dei componenti rust-ui
/// `dialog` e `select` chiamano all'apertura e alla chiusura.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    let _ = leptos::server_fn::redirect::set_redirect_hook(|location: &str| {
        let _ = leptos::prelude::window().location().set_href(location);
    });
    components::hooks::use_scroll_lock::init();
    leptos::mount::hydrate_body(App);
}
