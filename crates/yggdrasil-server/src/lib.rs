//! Layer di avvio HTTP/TLS di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`.
//!
//! Carica `config.toml` ([`load_config`]), valida cert/key TLS quando
//! richiesti ([`load_tls_config`]), e avvia i listener giusti per la
//! modalità configurata ([`run`], [`run_with_plain`]): `direct_http` (un solo
//! listener in chiaro), `direct_tls` (HTTPS con l'app reale, schema `Https`;
//! HTTP con le rotte di `plain_app` e un redirect 301 per il resto),
//! `behind_proxy` (un solo listener
//! in chiaro che si fida di `X-Forwarded-For`/`X-Forwarded-Proto` solo dai
//! proxy di `trusted_proxies`). Lo strato [`client_addr_layer`] imposta
//! `ClientAddr` in tutti e tre i modi, con fallback sul peer address reale.
//!
//! Integra la risoluzione tenant dal path (`/{tenant}`) con fallback su tenant di
//! default, tramite il middleware [`resolve_tenant`] e il router wrapper
//! [`mount_with_tenant_prefix`], e si connette a MongoDB via [`yggdrasil_db::MongoContext`]
//! per la query e l'isolamento (vedi
//! `docs/superpowers/specs/2026-09-26-tenant-resolution-design.md` e
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`).
//!
//! Non contiene ancora nessuna rotta applicativa reale di dominio oltre al
//! placeholder `/healthz` ([`health_router`], montato alla radice fuori da
//! [`resolve_tenant`]). L'autorizzazione/RBAC è collegata: il middleware
//! [`auth::authenticate_tenant_user`] (lato tenant) e
//! [`platform_auth::authenticate_platform_admin`] (lato piattaforma) validano
//! la sessione e, per il primo, risolvono anche i ruoli effettivi via
//! `yggdrasil_acl::resolve_effective_roles`, iniettando `Extension<EffectiveRoles>`
//! sulla request. Integra `yggdrasil-asterisk-supervisor`
//! per l'orchestrazione del lifecycle Asterisk tramite `run_with_asterisk` nel
//! modulo `lifecycle`: avvia e supervisiona il processo Asterisk insieme al server
//! HTTP/TLS. `run()` accetta un `axum::Router` dal chiamante e lo tratta come
//! contenuto opaco — altri pezzi di lavoro applicativi arrivano dopo (vedi la
//! sezione "Fuori scope" della spec).

pub mod api_v1;
mod app;
pub mod audio_file;
pub mod auth;
pub mod backup;
pub mod call_services;
pub mod calls;
mod calls_common;
pub mod cdr;
mod config;
pub mod contacts;
pub mod cti_routes;
pub mod events;
pub mod firmware_upload;
pub mod flows;
mod health;
mod lifecycle;
pub mod logging;
pub mod login;
pub mod nightly;
pub mod panel_files;
pub mod personal;
pub mod platform_auth;
pub mod provisioning;
mod proxy;
pub mod recordings;
mod redirect;
pub mod scripts;
pub mod security;
mod serve;
pub mod services;
pub mod setup;
mod shutdown;
pub mod sip_tls;
pub mod sound_recorder;
mod tenant;
mod tenant_migrations;
pub mod tftp;
pub mod tls;
pub mod tui_channel;
pub mod ui;
pub mod ui_actuators;
pub mod ui_applications;
pub mod ui_auth;
pub mod ui_backup;
pub mod ui_call_apps;
pub mod ui_call_services;
pub mod ui_calls;
pub mod ui_cdr;
pub mod ui_classes;
pub mod ui_contacts;
pub mod ui_cti;
pub mod ui_dashboard;
pub mod ui_dynamic_routes;
pub mod ui_extensions;
pub mod ui_firmware;
pub mod ui_manage;
pub mod ui_personal_contacts;
pub mod ui_personal_tokens;
pub mod ui_phones;
pub mod ui_platform;
pub mod ui_platform_scripts;
pub mod ui_presence;
pub mod ui_queues;
pub mod ui_recordings;
pub mod ui_routes;
pub mod ui_rules;
pub mod ui_schedules;
pub mod ui_scripts;
pub mod ui_security;
pub mod ui_sip_tls;
pub mod ui_status;
pub mod ui_trunks;
pub mod ui_users;
pub mod ui_vault;
pub mod ui_voicemail;
pub mod ui_webhooks;
mod util;
pub mod voicemail;
pub mod voicemail_watch;
pub mod webhooks;
pub mod webrtc;

pub use app::app_router;
pub use config::{
    AsteriskRelease, Config, DEFAULT_TUI_SOCKET, LoggingConfig, Mode, ScriptsConfig,
    ServerConfigError, SipTlsSection, asterisk_log_path, load_config,
};
pub use health::{HEALTH_PATH, health_router};
pub use lifecycle::run_with_asterisk;
pub use proxy::{ClientAddr, ClientInfoConfig, ClientScheme, client_addr_layer};
pub use redirect::redirect_router;
pub use serve::{run, run_with_plain, run_with_plain_tls};
pub use shutdown::shutdown_signal;
pub use tenant::{
    AppState, TenantContext, TenantResolutionError, mount_with_tenant_prefix, resolve_tenant,
};
pub use tenant_migrations::{migrate_tenants, reconcile_cdr_retention};
pub use tls::load_tls_config;
