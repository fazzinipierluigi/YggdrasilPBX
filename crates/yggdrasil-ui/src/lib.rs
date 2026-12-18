//! UI web di Yggdrasil PBX (Leptos: SSR nel binario `yggdrasil`, idratazione
//! nel browser con il WASM costruito da cargo-leptos).

// I tipi delle viste delle pagine di gestione (idratazione asincrona dei
// `Suspense`) superano la profondità predefinita del compilatore.
#![recursion_limit = "256"]

/// Testi, etichette e regole dell'editor dei passi degli attuatori (Fase 5,
/// pezzo 2), condivisi con la TUI.
pub mod actuators;
pub mod app;
/// Testi delle applicazioni del tenant e dei loro token (Fase 4, pezzo 2),
/// condivisi con la TUI.
pub mod applications;
/// Testi, etichette e validazioni dei backup, condivisi con la TUI.
pub mod backup;
/// Testi e validazioni di audio, IVR, ring group, code e follow-me,
/// condivisi con la TUI.
pub mod call_apps;
/// Testi, etichette e tipi della rubrica del tenant, condivisi con la TUI.
pub mod contacts;
/// Testi e conversioni della Web CTI, la pagina «Il mio telefono» (Fase 4,
/// pezzo 11).
pub mod cti;
/// Testi e regole pure degli instradamenti dinamici (Fase 5, pezzo 3):
/// avviso, rami aperti, messaggi; condivisi con la TUI.
pub mod dynamic_routes;
/// Testi del legame utente-interno (Fase 3, pezzo 7), condivisi con la TUI.
pub mod extensions;
/// Componenti rust-ui copiati dal registro (`ui add`): sorgente generato, non
/// modificato a mano né formattato, così resta uguale byte per byte a quello
/// del registro.
#[rustfmt::skip]
pub mod components;
pub mod layout;
pub mod pages;
/// Testi e limiti dei contatti personali dell'utente (Fase 3, pezzo 7).
pub mod personal_contacts;
/// Testi e conversioni dei token personali (Fase 4, pezzo 10), condivisi
/// con la TUI.
pub mod personal_tokens;
/// Testi, etichette e validazioni dei telefoni e del provisioning,
/// condivisi con la TUI e con il server.
pub mod phones;
/// Testi e regole pure delle approvazioni degli script della piattaforma
/// (Fase 5, pezzo 4b), condivisi con la TUI.
pub mod platform_scripts;
/// Testi e validazioni delle registrazioni, condivisi con la TUI.
pub mod recordings;
#[cfg(feature = "ssr")]
pub mod render;
pub mod route_preview;
/// Testi e conversioni di orari, regole delle rotte e listini, condivisi
/// con la TUI.
pub mod routing;
/// Testi e regole pure degli script (Fase 5, pezzo 4a): libreria in breve,
/// avviso dell'isolamento, messaggi, passo dell'editor; condivisi con la
/// TUI.
pub mod scripts;
/// Testi, etichette e validazioni della sicurezza (reti, blocchi, controllo),
/// condivisi con la TUI e con il server.
pub mod security;
pub mod server;
pub mod theme_toggle;
/// Testi di utenti, ruoli e cambio della password (Fase 4, pezzo 1),
/// condivisi con la TUI.
pub mod users;
/// Testi e conversioni del portafoglio credenziali (Fase 5, pezzo 1),
/// condivisi con la TUI.
pub mod vault;
/// Testi e conversioni dei webhook delle applicazioni (Fase 4, pezzo 9),
/// condivisi con la TUI.
pub mod webhooks;
/// Costanti e testi del telefono nel browser (Fase 4, pezzo 12b).
pub mod webphone;
/// Utilità rust-ui (`query`, richiesta da `use_pagination`) copiate dal
/// registro: sorgente generato, come i componenti.
#[rustfmt::skip]
pub mod utils;

pub use app::{App, shell};
pub use pages::errors::{forbidden_document, not_found_document, unavailable_document};
#[cfg(feature = "ssr")]
pub use render::render_ssr;

/// Punto d'ingresso del WASM: idrata il documento prodotto dall'SSR.
///
/// Prima dell'idratazione registra il redirect delle server function (login
/// e logout) come navigazione completa del browser, non come navigazione nel
/// client: così la pagina di destinazione passa dalla guardia del server.
/// L'hook si registra una sola volta e il primo vince, quindi deve precedere
/// il `Router`, che altrimenti registrerebbe il proprio.
///
/// Registra anche `window.ScrollLock`, che gli script dei componenti rust-ui
/// `dialog` e `select` chiamano all'apertura e alla chiusura, al posto dello
/// stub messo nell'`<head>` (`layout::HeadCommon`).
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    let _ = leptos::server_fn::redirect::set_redirect_hook(|location: &str| {
        let _ = leptos::prelude::window().location().set_href(location);
    });
    remove_scroll_lock_stub();
    components::hooks::use_scroll_lock::init();
    leptos::mount::hydrate_body(App);
}

/// Toglie lo stub di `window.ScrollLock` dell'`<head>` (segnato `__stub`):
/// `use_scroll_lock::init` registra il proprio solo se non ne trova uno.
#[cfg(feature = "hydrate")]
fn remove_scroll_lock_stub() {
    let window: wasm_bindgen::JsValue = leptos::prelude::window().into();
    let key = wasm_bindgen::JsValue::from_str("ScrollLock");
    let is_stub = js_sys::Reflect::get(&window, &key)
        .ok()
        .filter(|lock| lock.is_object())
        .and_then(|lock| js_sys::Reflect::get(&lock, &"__stub".into()).ok())
        .is_some_and(|stub| stub.is_truthy());
    if is_stub {
        use wasm_bindgen::JsCast;
        let _ = js_sys::Reflect::delete_property(window.unchecked_ref::<js_sys::Object>(), &key);
    }
}
