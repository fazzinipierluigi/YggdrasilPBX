//! Layer di avvio HTTP/TLS di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`.
//!
//! Carica `config.toml` ([`load_config`]), valida cert/key TLS quando
//! richiesti ([`load_tls_config`]), e avvia i listener giusti per la
//! modalità configurata ([`run`]): `direct_http` (un solo listener in
//! chiaro), `direct_tls` (HTTPS con l'app reale + HTTP che risponde solo con
//! un redirect 301, [`redirect_router`]), `behind_proxy` (un solo listener
//! in chiaro che si fida di `X-Forwarded-For`/`X-Forwarded-Proto` tramite
//! [`trust_forwarded_headers`], con fallback sul peer address reale quando
//! quegli header sono assenti).
//!
//! Non contiene ancora nessuna rotta applicativa reale, nessuna estrazione
//! del tenant dal path, e nessuna integrazione con `yggdrasil-acl`/
//! `yggdrasil-db`/`yggdrasil-asterisk-supervisor`: `run()` accetta un
//! `axum::Router` costruito dal chiamante e lo tratta come contenuto opaco —
//! tutti pezzi di lavoro successivi (vedi la sezione "Fuori scope" della
//! spec).

mod config;
mod proxy;
mod redirect;
mod serve;
mod tenant;
mod tls;

pub use config::{Config, Mode, ServerConfigError, load_config};
pub use proxy::{ClientAddr, ClientScheme, trust_forwarded_headers};
pub use redirect::redirect_router;
pub use serve::run;
pub use tenant::{
    AppState, TenantContext, TenantResolutionError, mount_with_tenant_prefix, resolve_tenant,
};
pub use tls::load_tls_config;
