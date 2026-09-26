//! Layer di avvio HTTP/TLS di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`.
//!
//! Non contiene ancora nessuna rotta applicativa reale: `run()` accetta un
//! `axum::Router` costruito dal chiamante e lo tratta come contenuto opaco.

mod config;
mod proxy;
mod redirect;
mod serve;
mod tls;

// Le seguenti pub use vengono abilitate mano a mano che i Task 2-6 le
// implementano.
// pub use config::{Config, Mode, ServerConfigError, load_config};
// pub use proxy::{ClientAddr, ClientScheme, trust_forwarded_headers};
// pub use redirect::redirect_router;
// pub use serve::run;
// pub use tls::load_tls_config;
