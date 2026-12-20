//! Unico binario dei test d'integrazione del crate: ogni file è un modulo.
//! Un binario per file voleva dire un link dell'intero crate per ciascuno
//! (nel server 94 link da ~4 GB). Lanciare con `packaging/dev/test.sh`
//! (nextest: un processo per test, quindi segnali, variabili d'ambiente e
//! stato globale restano isolati come prima).

mod actuators_backup;
mod actuators_service;
mod api_v1_actuators;
mod api_v1_applications;
mod api_v1_bearer;
mod api_v1_call_apps_inventory;
mod api_v1_call_commands;
mod api_v1_call_routes;
mod api_v1_calls;
mod api_v1_cdr;
mod api_v1_classes_schedules;
mod api_v1_config_inventory;
mod api_v1_contacts;
mod api_v1_core;
mod api_v1_docs;
mod api_v1_dynamic_routes;
mod api_v1_events;
mod api_v1_events_conn;
mod api_v1_extensions;
mod api_v1_inventory;
mod api_v1_legacy_inventory;
mod api_v1_parking_conferences;
mod api_v1_personal;
mod api_v1_personal_bearer;
mod api_v1_personal_tokens;
mod api_v1_phones;
mod api_v1_platform;
mod api_v1_platform_provisioning;
mod api_v1_platform_scripts;
mod api_v1_presence;
mod api_v1_provisioning;
mod api_v1_provisioning_inventory;
mod api_v1_queues;
mod api_v1_scripts;
mod api_v1_settings;
mod api_v1_sounds_apps;
mod api_v1_trunks;
mod api_v1_users;
mod api_v1_vault;
mod api_v1_voicemail_recordings;
mod api_v1_webhooks;
mod app_router;
mod applications_service;
mod auth;
mod backup_api;
mod backup_archive;
mod backup_cli;
mod backup_mongo;
mod backup_ops;
mod backup_vault;
mod build_site_check;
mod call_apps_api;
mod call_control_service;
mod call_routes;
mod call_services_api;
mod call_services_conference;
mod call_services_filter;
mod call_services_paging;
mod call_services_parking;
mod calls_app;
mod calls_commands;
mod cdr_commands;
mod cdr_dnd;
mod cdr_stasis;
mod cdr_writer;
mod check_security_vault;
mod classes;
mod common;
mod conferences_api;
mod config;
// Fixture comune dei test v1 della configurazione (pezzo 7a): sta in
// `common/`, ma `common/mod.rs` è incluso anche da `ui_server_fn_access`.
#[path = "common/config_v1.rs"]
mod config_v1;
mod contacts_exports;
mod contacts_lookup;
mod cti_routes;
mod cti_service;
mod directory_http;
mod dynamic_routes_backup;
mod dynamic_routes_service;
mod end_to_end_auth;
mod events_calls;
mod events_extensions;
mod events_presence;
mod extensions;
mod extensions_webrtc;
mod firmware_api;
mod flows_app;
mod flows_http;
mod flows_logs;
mod health;
mod hotdesk;
mod lifecycle;
mod logging_sighup;
mod login;
mod personal_tokens_service;
mod phones_api;
mod platform_auth;
mod platform_trunks;
mod presence_service;
mod provisioning_http;
mod provisioning_routing;
mod proxy;
mod public_routes;
mod queues;
mod recordings_api;
mod recordings_purge;
mod redirect;
mod registration;
mod resource_pages;
mod roles_service;
mod routing_rules;
mod schedules;
mod script_approvals_service;
mod script_db_connect;
mod script_db_forms;
mod script_db_mongo;
mod script_db_mssql;
mod script_db_mysql;
mod script_db_networks;
mod script_db_pg;
mod script_db_service;
mod script_exec;
mod script_port;
mod script_program;
mod script_python;
mod scripts_backup;
mod scripts_logs;
mod scripts_service;
mod security_api;
mod security_bans;
mod security_check;
mod security_detection;
mod security_firewall;
mod self_routes;
mod serve;
mod services;
mod services_fake;
mod services_regenerate;
mod setup_host;
mod setup_redirect;
mod setup_wizard;
mod shutdown_signals;
mod sip_tls_api;
mod telephony_end_to_end;
mod template_render;
mod tenant_migrations_startup;
mod tenant_resolution;
mod tftp_api;
mod tftp_server;
mod tls;
mod trunks;
mod tui_channel;
mod tui_contract;
mod ui_actuators;
mod ui_applications;
mod ui_assets;
mod ui_auth;
mod ui_auth_reads;
mod ui_backup;
mod ui_call_apps;
mod ui_call_services;
mod ui_calls_platform;
mod ui_cdr;
mod ui_classes_devices;
mod ui_contacts;
mod ui_cti;
mod ui_dashboard;
mod ui_dashboard_multi_thread;
mod ui_dynamic_routes;
mod ui_extensions_queues;
mod ui_firmware;
mod ui_login;
mod ui_manage_pages;
mod ui_personal_contacts;
mod ui_personal_tokens;
mod ui_phones;
mod ui_platform_scripts;
mod ui_presence;
mod ui_recordings;
mod ui_route_list_concurrency;
mod ui_routes_declared;
mod ui_routing;
mod ui_scripts;
mod ui_scripts_db;
mod ui_security;
mod ui_server_fns_match_declarations;
mod ui_setup;
mod ui_sip_tls;
mod ui_split_manifest;
mod ui_tftp;
mod ui_trunks_routes;
mod ui_users;
mod ui_vault;
mod ui_voicemail;
mod ui_webhooks;
mod users_service;
mod vault_service;
mod voicemail_api;
mod voicemail_notify;
mod voicemail_spool;
mod webhooks_delivery;
mod webhooks_net;
mod webhooks_service;
mod webrtc_proxy;
mod wire_invariance;

/// File di `tests/` compilati come binari separati (`[[test]]` in Cargo.toml).
const SEPARATE_BINARIES: &[&str] = &["ui_server_fn_access", "ui_server_fn_undeclared"];

/// Con `autotests = false` cargo ignora in silenzio un file `tests/<nome>.rs`
/// che non sia dichiarato in `Cargo.toml`: ogni file di test va aggiunto qui
/// come modulo di questo binario (o, solo per ragioni precise, come `[[test]]`).
#[test]
fn every_test_file_is_compiled() {
    yggdrasil_testkit::assert_all_test_files_compiled(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        include_str!("main.rs"),
        SEPARATE_BINARIES,
    );
}
